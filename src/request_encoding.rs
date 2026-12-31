//! Decode Codex Responses uploads before JSON validation, routing and accounting.
use axum::{
    body::Bytes,
    http::{HeaderMap, header},
};
use std::io::Read;
use tokio::sync::Semaphore;

// Never queue compressed bodies on the blocking pool without a permit.
// Each job holds at most the configured wire and output limits plus an 8 MiB window.
static DECODERS: Semaphore = Semaphore::const_new(2);

#[derive(Debug, PartialEq)]
pub(crate) enum DecodeError {
    Unsupported,
    Invalid,
    Limit,
    Busy,
}

pub(crate) fn is_zstd(headers: &HeaderMap) -> Result<bool, DecodeError> {
    let mut values = headers.get_all(header::CONTENT_ENCODING).iter();
    let Some(value) = values.next() else {
        return Ok(false);
    };
    let value = value.to_str().map_err(|_| DecodeError::Unsupported)?.trim();
    if values.next().is_some() {
        return Err(DecodeError::Unsupported);
    }
    if value.eq_ignore_ascii_case("identity") {
        Ok(false)
    } else if value.eq_ignore_ascii_case("zstd") {
        Ok(true)
    } else {
        Err(DecodeError::Unsupported)
    }
}

pub(crate) async fn decode(body: Bytes, limit: usize) -> Result<Bytes, DecodeError> {
    let permit = DECODERS.try_acquire().map_err(|_| DecodeError::Busy)?;
    tokio::task::spawn_blocking(move || {
        // Keep the permit in the job even if its HTTP client disconnects.
        let _permit = permit;
        decompress(&body, limit)
    })
    .await
    .map_err(|_| DecodeError::Busy)?
}

fn decompress(input: &[u8], limit: usize) -> Result<Bytes, DecodeError> {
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
    let mut out = Vec::new();
    let mut chunk = [0; 16384];
    loop {
        let n = decoder.read(&mut chunk).map_err(|_| DecodeError::Invalid)?;
        if n == 0 {
            break;
        }
        if n > limit - out.len() {
            return Err(DecodeError::Limit);
        }
        out.extend_from_slice(&chunk[..n]);
    }
    if !decoder.finish().is_empty() {
        return Err(DecodeError::Invalid);
    }
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[tokio::test]
    async fn saturation_refuses_work_without_queuing() {
        let permits = DECODERS.try_acquire_many(2).unwrap();
        assert_eq!(decode(Bytes::new(), 1024).await, Err(DecodeError::Busy));
        drop(permits);
        let frame = zstd::bulk::compress(b"{}", 1).unwrap();
        assert_eq!(decode(frame.into(), 2).await.unwrap().as_ref(), b"{}");
    }
}
