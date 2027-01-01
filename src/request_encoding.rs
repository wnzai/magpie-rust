//! Decode compressed JSON uploads before JSON validation, routing and accounting.
use crate::decompress::Segments;
use axum::{
    body::Bytes,
    http::{HeaderMap, header},
};
use std::{io::Read, sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// One owned reservation per live buffer. Never queue while holding a
/// prefix: competing partial uploads could otherwise deadlock each other.
/// Dropping a guard returns the entire merged permit, including on abort.
pub(crate) struct BodyRoomGuard {
    room: Arc<Semaphore>,
    held: Option<OwnedSemaphorePermit>,
}

impl BodyRoomGuard {
    pub(crate) fn new(room: Arc<Semaphore>, held: Option<OwnedSemaphorePermit>) -> Self {
        Self { room, held }
    }

    pub(crate) fn reserve(&mut self, size: usize) -> bool {
        const BLOCK: usize = 64 * 1024;
        let held = self
            .held
            .as_ref()
            .map_or(0, OwnedSemaphorePermit::num_permits);
        if size < crate::BODY_ROOM_FREE as usize || size <= held {
            return true;
        }
        let extra = size.next_multiple_of(BLOCK) - held;
        let Ok(permit) = self.room.clone().try_acquire_many_owned(extra as u32) else {
            return false;
        };
        match &mut self.held {
            Some(current) => current.merge(permit),
            None => self.held = Some(permit),
        }
        true
    }
    #[cfg(test)]
    fn unlimited() -> Self {
        Self::new(
            Arc::new(Semaphore::new(crate::MAX_REQUEST_BYTES_CEILING as usize)),
            None,
        )
    }
}

// Count active jobs as well as waiters. Even a full queue retains at most
// two maximum-size wire bodies in total. Only active jobs allocate windows
// and output buffers. Never queue work on the blocking pool without a slot.
const PARALLEL: usize = 2;
const ADMISSION_LIMIT: usize = 8;
const QUEUE_TIMEOUT: Duration = Duration::from_millis(500);

pub(crate) struct Decoders {
    slots: Arc<Semaphore>,
    admission: Arc<Semaphore>,
    wire_bytes: Arc<Semaphore>,
    limit: usize,
}

impl Decoders {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(PARALLEL)),
            admission: Arc::new(Semaphore::new(ADMISSION_LIMIT)),
            wire_bytes: Arc::new(Semaphore::new(PARALLEL * limit)),
            limit,
        }
    }

    #[cfg(test)]
    async fn decode(&self, encoding: Encoding, body: Bytes) -> Result<Bytes, DecodeError> {
        self.decode_reserved(encoding, body, BodyRoomGuard::unlimited())
            .await
            .map(|(bytes, _)| bytes)
    }

    pub(crate) async fn decode_reserved(
        &self,
        encoding: Encoding,
        body: Bytes,
        wire_room: BodyRoomGuard,
    ) -> Result<(Bytes, BodyRoomGuard), DecodeError> {
        if body.len() > self.limit {
            return Err(DecodeError::Limit);
        }
        let admitted = self
            .admission
            .clone()
            .try_acquire_owned()
            .map_err(|_| DecodeError::Busy)?;
        let bytes = self
            .wire_bytes
            .clone()
            .try_acquire_many_owned(u32::try_from(body.len()).map_err(|_| DecodeError::Limit)?)
            .map_err(|_| DecodeError::Busy)?;
        // Tokio drops the queued acquisition and both reservations on timeout
        // or cancellation. Ordinary HTTP uploads never enter this queue.
        let slot = tokio::time::timeout(QUEUE_TIMEOUT, self.slots.clone().acquire_owned())
            .await
            .map_err(|_| DecodeError::Busy)?
            .map_err(|_| DecodeError::Busy)?;
        let limit = self.limit;
        let cancel = tokio_util::sync::CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        tokio::task::spawn_blocking(move || {
            // A disconnected client cannot free a running worker's budget
            // until the decoder stops at its next output chunk.
            let mut decoded_room = BodyRoomGuard::new(wire_room.room.clone(), None);
            let _reservations = (admitted, bytes, slot, wire_room);
            let output = decompress(encoding, &body, limit, &cancel, &mut decoded_room)?;
            Ok((output, decoded_room))
        })
        .await
        .map_err(|_| DecodeError::Busy)?
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum DecodeError {
    Room(usize),
    Unsupported,
    Invalid,
    Limit,
    Busy,
}

#[derive(Clone, Copy)]
pub(crate) enum Encoding {
    Gzip,
    Zstd,
}

// Require a single coding. Reject repeated fields and comma-separated stacks.
pub(crate) fn encoding(headers: &HeaderMap) -> Result<Option<Encoding>, DecodeError> {
    let mut values = headers.get_all(header::CONTENT_ENCODING).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    let value = value.to_str().map_err(|_| DecodeError::Unsupported)?.trim();
    if values.next().is_some() {
        return Err(DecodeError::Unsupported);
    }
    if value.eq_ignore_ascii_case("identity") {
        Ok(None)
    } else if value.eq_ignore_ascii_case("zstd") {
        Ok(Some(Encoding::Zstd))
    } else if value.eq_ignore_ascii_case("gzip") || value.eq_ignore_ascii_case("x-gzip") {
        Ok(Some(Encoding::Gzip))
    } else {
        Err(DecodeError::Unsupported)
    }
}

fn decompress(
    encoding: Encoding,
    input: &[u8],
    limit: usize,
    cancel: &tokio_util::sync::CancellationToken,
    room: &mut BodyRoomGuard,
) -> Result<Bytes, DecodeError> {
    // The blocking pool may only start this job after its client has left.
    if cancel.is_cancelled() {
        return Err(DecodeError::Busy);
    }
    if matches!(encoding, Encoding::Gzip) {
        // Read through EOF to validate the CRC and size of every member.
        let out = read_bounded(
            flate2::bufread::MultiGzDecoder::new(input),
            limit,
            cancel,
            room,
        )?;
        return Ok(out.flatten().into());
    }
    // HTTP zstd uses an 8 MiB maximum window (RFC 9659). Only accept one
    // complete standard frame so trailing garbage cannot be silently ignored.
    if !input.starts_with(&zstd::zstd_safe::MAGICNUMBER.to_le_bytes()) {
        return Err(DecodeError::Invalid);
    }
    let mut decoder = zstd::stream::read::Decoder::with_buffer(input)
        .map_err(|_| DecodeError::Invalid)?
        .single_frame();
    decoder
        .window_log_max(23)
        .map_err(|_| DecodeError::Invalid)?;
    let out = read_bounded(&mut decoder, limit, cancel, room)?;
    if !decoder.finish().is_empty() {
        return Err(DecodeError::Invalid);
    }
    Ok(out.flatten().into())
}

fn read_bounded(
    mut decoder: impl Read,
    limit: usize,
    cancel: &tokio_util::sync::CancellationToken,
    room: &mut BodyRoomGuard,
) -> Result<Segments, DecodeError> {
    let mut out = Segments::default();
    let mut chunk = [0; 16384];
    loop {
        if cancel.is_cancelled() {
            return Err(DecodeError::Busy);
        }
        let n = decoder.read(&mut chunk).map_err(|_| DecodeError::Invalid)?;
        if n == 0 {
            break;
        }
        if n > limit - out.len() {
            return Err(DecodeError::Limit);
        }
        let size = out.len() + n;
        if !room.reserve(size) && size > crate::BODY_ROOM_FREE as usize {
            return Err(DecodeError::Room(size));
        }
        out.extend(&chunk[..n]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decompress(input: &[u8], limit: usize) -> Result<Bytes, DecodeError> {
        super::decompress(
            Encoding::Zstd,
            input,
            limit,
            &tokio_util::sync::CancellationToken::new(),
            &mut BodyRoomGuard::unlimited(),
        )
    }

    #[test]
    fn gzip_checks_every_member_and_uses_one_output_budget() {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(b"abcd").unwrap();
        let mut wire = encoder.finish().unwrap().repeat(2);
        let decode = |bytes: &[u8], limit| {
            super::decompress(
                Encoding::Gzip,
                bytes,
                limit,
                &tokio_util::sync::CancellationToken::new(),
                &mut BodyRoomGuard::unlimited(),
            )
        };
        assert_eq!(decode(&wire, 8).unwrap().as_ref(), b"abcdabcd");
        assert_eq!(decode(&wire, 7), Err(DecodeError::Limit));
        wire.push(0);
        assert_eq!(decode(&wire, 8), Err(DecodeError::Invalid));
        wire.pop();
        let crc = wire.len() - 8;
        wire[crc] ^= 1;
        assert_eq!(decode(&wire, 8), Err(DecodeError::Invalid));
    }

    #[test]
    fn bounds_window_and_rejects_corrupt_checksums() {
        // A non-single-segment frame with an empty last block. The window
        // descriptor changes from log 23 to 24 without allocating a large input.
        let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0, 0x68, 1, 0, 0];
        assert!(decompress(&frame, 1).unwrap().is_empty());
        frame[5] = 0x70;
        assert_eq!(decompress(&frame, 1), Err(DecodeError::Invalid));

        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
        encoder.include_checksum(true).unwrap();
        std::io::Write::write_all(&mut encoder, b"{}").unwrap();
        let mut corrupt = encoder.finish().unwrap();
        *corrupt.last_mut().unwrap() ^= 1;
        assert_eq!(decompress(&corrupt, 2), Err(DecodeError::Invalid));
    }

    #[test]
    fn multi_block_output_is_checked_even_without_a_declared_size() {
        let data = vec![b'x'; 1310652];
        let wire = zstd::stream::encode_all(data.as_slice(), 1).unwrap();
        assert_eq!(decompress(&wire, data.len()).unwrap().as_ref(), data);
        assert_eq!(decompress(&wire, data.len() - 1), Err(DecodeError::Limit));
    }

    fn frame() -> Bytes {
        zstd::bulk::compress(b"{}", 1).unwrap().into()
    }

    #[tokio::test]
    async fn bursts_wait_instead_of_failing_when_both_slots_are_in_use() {
        for count in [2, 4, 8] {
            let pool = Decoders::new(1024);
            let held = pool.slots.try_acquire_many(2).unwrap();
            let mut burst = Box::pin(futures_util::future::join_all(
                (0..count).map(|_| pool.decode(Encoding::Zstd, frame())),
            ));
            assert!(futures_util::poll!(&mut burst).is_pending());
            assert_eq!(pool.admission.available_permits(), ADMISSION_LIMIT - count);
            drop(held);
            for result in burst.await {
                assert_eq!(result.unwrap().as_ref(), b"{}");
            }
        }
    }

    #[test]
    fn disconnected_job_stops_before_opening_a_frame() {
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel();
        assert_eq!(
            super::decompress(
                Encoding::Zstd,
                &frame(),
                1024,
                &cancel,
                &mut BodyRoomGuard::unlimited()
            ),
            Err(DecodeError::Busy)
        );
    }

    #[tokio::test]
    async fn queue_limits_wire_bytes_and_releases_weight_on_cancel() {
        let pool = Decoders::new(1024);
        let held = pool.slots.try_acquire_many(2).unwrap();
        let mut first = Box::pin(pool.decode(Encoding::Zstd, Bytes::from(vec![0; 1024])));
        let mut second = Box::pin(pool.decode(Encoding::Zstd, Bytes::from(vec![0; 1024])));
        assert!(futures_util::poll!(&mut first).is_pending());
        assert!(futures_util::poll!(&mut second).is_pending());
        assert_eq!(pool.wire_bytes.available_permits(), 0);
        assert_eq!(
            pool.decode(Encoding::Zstd, frame()).await,
            Err(DecodeError::Busy)
        );
        drop(first);
        drop(second);
        assert_eq!(pool.wire_bytes.available_permits(), 2048);
        assert_eq!(pool.admission.available_permits(), ADMISSION_LIMIT);
        drop(held);
        assert_eq!(
            pool.decode(Encoding::Zstd, frame()).await.unwrap().as_ref(),
            b"{}"
        );
    }

    #[test]
    fn overloaded_response_is_retryable_and_records_a_local_rejection() {
        let response = crate::request_busy("/v1/responses", "request_decoder_busy", 1024);
        assert_eq!(
            response.status(),
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(response.headers()["x-should-retry"], "true");
        assert_eq!(response.headers()[header::RETRY_AFTER], "1");
        assert_eq!(
            response
                .extensions()
                .get::<crate::status::Rejected>()
                .unwrap()
                .0,
            "request_decoder_busy"
        );
    }

    #[tokio::test]
    async fn sustained_overload_is_bounded_and_expires_without_dispatch() {
        let pool = Decoders::new(1024);
        let held = pool.slots.try_acquire_many(2).unwrap();
        let mut pending = Box::pin(futures_util::future::join_all(
            (0..ADMISSION_LIMIT).map(|_| pool.decode(Encoding::Zstd, frame())),
        ));
        assert!(futures_util::poll!(&mut pending).is_pending());
        for _ in 0..100 {
            assert_eq!(
                pool.decode(Encoding::Zstd, frame()).await,
                Err(DecodeError::Busy)
            );
        }
        for result in pending.await {
            assert_eq!(result, Err(DecodeError::Busy));
        }
        assert_eq!(pool.admission.available_permits(), ADMISSION_LIMIT);
        assert_eq!(pool.wire_bytes.available_permits(), 2048);
        drop(held);
        assert_eq!(
            pool.decode(Encoding::Zstd, frame()).await.unwrap().as_ref(),
            b"{}"
        );
    }
}
