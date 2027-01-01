//! Decode HTTP content codings in reverse order, with backpressure at every layer.
use async_compression::tokio::bufread::{BrotliDecoder, DeflateDecoder, GzipDecoder, ZlibDecoder};
use axum::{
    body::Bytes,
    http::{HeaderMap, header},
};
use futures_util::{Stream, StreamExt, TryStreamExt};
use std::{
    io,
    pin::Pin,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, BufReader},
    sync::{OwnedSemaphorePermit, Semaphore},
};
use tokio_util::io::{ReaderStream, StreamReader};

const BLOCK: usize = 16 * 1024;
// Buffer::finish briefly holds both segmented and contiguous copies.
const BUDGET: usize = 2 * crate::MAX_JSON_BODY_BYTES / BLOCK;
const DECODER_BUDGET: usize = 16 * 1024 * 1024 / BLOCK;
static BUFFERS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(BUDGET)));
// Decoder state can grow before a single output byte is produced. Account for
// RFC 7932's maximum window separately from the decoded JSON allocations.
static DECODERS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(DECODER_BUDGET)));

enum Encoding {
    Gzip,
    Deflate,
    Brotli,
}

pub struct Decoding {
    layers: Vec<Encoding>,
    sse: bool,
    _permit: OwnedSemaphorePermit,
}

#[derive(Debug)]
struct BudgetExceeded;

impl std::fmt::Display for BudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(EXHAUSTED)
    }
}

impl std::error::Error for BudgetExceeded {}

#[derive(Debug)]
struct DecompressedLimitExceeded;

impl std::fmt::Display for DecompressedLimitExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(EXHAUSTED)
    }
}

impl std::error::Error for DecompressedLimitExceeded {}

const LARGE: &str = "upstream_json_too_large";
const EXHAUSTED: &str = "upstream_decompression_budget_exceeded";
const TIMEOUT: &str = "upstream_body_timeout";

/// Maximum total decompressed bytes allowed for non-2xx compressed responses.
pub const MAX_ERROR_DECOMPRESSED_BYTES: usize = 4 * 1024 * 1024;
/// Maximum total decompressed bytes allowed for 2xx non-SSE compressed streams.
pub const MAX_STREAM_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;
/// Maximum total decompressed bytes allowed for 2xx compressed SSE streams.
pub const MAX_SSE_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
/// Grace threshold before applying expansion-ratio bomb protection to non-SSE/error streams.
const RATIO_GRACE_BYTES: u64 = 1024 * 1024;
/// Grace threshold before applying expansion-ratio bomb protection to 2xx SSE streams,
/// allowing legitimate long repetitive SSE streams (e.g. 10k-token gzip/brotli SSE)
/// while still aborting gzip/brotli bombs (e.g. 12 KiB -> 100+ MiB) near 3 MiB.
const SSE_RATIO_GRACE_BYTES: u64 = 3 * 1024 * 1024;
/// Maximum decompressed-to-compressed ratio permitted once output exceeds the grace threshold.
const MAX_EXPANSION_RATIO: u64 = 128;

fn ratio_grace_for(max_decoded_bytes: Option<usize>) -> u64 {
    if max_decoded_bytes == Some(MAX_SSE_DECOMPRESSED_BYTES) {
        SSE_RATIO_GRACE_BYTES
    } else {
        RATIO_GRACE_BYTES
    }
}

pub fn error_reason(err: &io::Error) -> &'static str {
    if err.kind() == io::ErrorKind::TimedOut {
        TIMEOUT
    } else if err
        .get_ref()
        .is_some_and(|e| e.is::<BudgetExceeded>() || e.is::<DecompressedLimitExceeded>())
    {
        EXHAUSTED
    } else {
        "upstream_body_error"
    }
}

pub fn prepare(
    headers: &mut HeaderMap,
    no_body: bool,
    sse: bool,
) -> Result<Decoding, &'static str> {
    let unsupported = if sse {
        "unsupported_sse_encoding"
    } else {
        "unsupported_content_encoding"
    };
    let mut layers = Vec::new();
    let mut units = 0;
    if !no_body {
        for value in headers.get_all(header::CONTENT_ENCODING) {
            for token in value
                .to_str()
                .map_err(|_| unsupported)?
                .split(',')
                .map(str::trim)
            {
                let layer = match token.to_ascii_lowercase().as_str() {
                    "" | "identity" => continue,
                    "gzip" | "x-gzip" => Encoding::Gzip,
                    "deflate" => Encoding::Deflate,
                    "br" => Encoding::Brotli,
                    _ => return Err(unsupported),
                };
                if layers.len() == 8 {
                    return Err(unsupported);
                }
                units += match layer {
                    Encoding::Brotli => 0,
                    Encoding::Gzip | Encoding::Deflate => 128 * 1024 / BLOCK,
                };
                layers.push(layer);
            }
        }
    }
    let permit = DECODERS
        .clone()
        .try_acquire_many_owned(units as u32)
        .map_err(|_| EXHAUSTED)?;
    if headers.remove(header::CONTENT_ENCODING).is_some() && (no_body || !layers.is_empty()) {
        headers.remove(header::CONTENT_LENGTH);
    }
    Ok(Decoding {
        layers,
        sse,
        _permit: permit,
    })
}

type Reader = Pin<Box<dyn AsyncRead + Send>>;

async fn decoder(
    mut reader: Reader,
    encoding: Encoding,
    permit: &mut OwnedSemaphorePermit,
) -> io::Result<Reader> {
    // A two-byte prefix may span HTTP chunks or the output of another decoder.
    // Only fall back on an invalid RFC 1950 header, never on checksum failure.
    let mut prefix = [0; 2];
    let mut len = 0;
    while len < prefix.len() {
        let n = reader.read(&mut prefix[len..]).await?;
        if n == 0 {
            break;
        }
        len += n;
    }
    if len == 0 {
        return Ok(reader);
    }
    if matches!(encoding, Encoding::Brotli) {
        // RFC 7932 §9.1 encodes WBITS in the first byte, low bits first.
        // Reserve the advertised ring size before the decoder allocates it.
        let window_bits = match prefix[0] & 15 {
            n if n & 1 == 0 => 16,
            1 => match (prefix[0] >> 4) & 7 {
                0 => 17,
                1 => 24, // Reserved bit pattern, charge the maximum.
                n => 8 + n,
            },
            n => 17 + (n >> 1),
        };
        let units = (1usize << window_bits).div_ceil(BLOCK);
        let extra = DECODERS
            .clone()
            .try_acquire_many_owned(units as u32)
            .map_err(|_| io::Error::other(BudgetExceeded))?;
        permit.merge(extra);
    }
    let zlib = len == 2
        && prefix[0] & 15 == 8
        && prefix[0] >> 4 <= 7
        && u16::from_be_bytes(prefix) % 31 == 0;
    let input = BufReader::new(std::io::Cursor::new(prefix).take(len as u64).chain(reader));
    Ok(match encoding {
        Encoding::Gzip => {
            let mut gzip = GzipDecoder::new(input);
            gzip.multiple_members(true);
            Box::pin(gzip)
        }
        Encoding::Deflate if zlib => Box::pin(ZlibDecoder::new(input)),
        Encoding::Deflate => Box::pin(DeflateDecoder::new(input)),
        Encoding::Brotli => Box::pin(BrotliDecoder::new(input)),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Empty,
    Comment,
    Field,
}

struct SseProgressTracker {
    enabled: bool,
    at_stream_start: bool,
    pending_cr: bool,
    line: LineKind,
    has_event_field: bool,
    incomplete_since: Option<tokio::time::Instant>,
}

impl SseProgressTracker {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            at_stream_start: true,
            pending_cr: false,
            line: LineKind::Empty,
            has_event_field: false,
            incomplete_since: None,
        }
    }

    fn finish_line(&mut self) {
        match self.line {
            LineKind::Empty => {
                self.has_event_field = false;
                self.incomplete_since = None;
            }
            LineKind::Comment => {
                // Single-line SSE keepalive comments (`: ping\n`, `: OPENROUTER PROCESSING\r\n`)
                // count as valid progress ONLY when no event field is currently open.
                if !self.has_event_field {
                    self.incomplete_since = None;
                }
            }
            LineKind::Field => {}
        }
        self.line = LineKind::Empty;
    }

    fn observe(&mut self, bytes: &[u8], now: tokio::time::Instant) {
        if !self.enabled || bytes.is_empty() {
            return;
        }
        let bytes = if self.at_stream_start {
            self.at_stream_start = false;
            bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
        } else {
            bytes
        };
        if bytes.is_empty() {
            return;
        }
        // O(1) fast path: normal SSE chunks end on a complete blank-line boundary.
        if !self.pending_cr
            && ((bytes.len() >= 2 && (bytes.ends_with(b"\n\n") || bytes.ends_with(b"\r\r")))
                || (bytes.len() >= 4 && bytes.ends_with(b"\r\n\r\n")))
        {
            self.pending_cr = false;
            self.line = LineKind::Empty;
            self.has_event_field = false;
            self.incomplete_since = None;
            return;
        }
        let mut i = 0;
        if self.pending_cr {
            self.pending_cr = false;
            if bytes[0] == b'\n' {
                i = 1;
            }
        }
        while i < bytes.len() {
            match bytes[i] {
                b'\n' => {
                    self.finish_line();
                    i += 1;
                }
                b'\r' => {
                    self.finish_line();
                    if i + 1 < bytes.len() {
                        if bytes[i + 1] == b'\n' {
                            i += 2;
                        } else {
                            i += 1;
                        }
                    } else {
                        self.pending_cr = true;
                        i += 1;
                    }
                }
                b => {
                    if self.line == LineKind::Empty {
                        if b == b':' {
                            self.line = LineKind::Comment;
                            self.incomplete_since.get_or_insert(now);
                        } else {
                            self.line = LineKind::Field;
                            self.has_event_field = true;
                            self.incomplete_since.get_or_insert(now);
                        }
                    }
                    i += 1;
                }
            }
        }
    }

    fn deadline(
        &self,
        last_activity: tokio::time::Instant,
        idle_timeout: Duration,
    ) -> tokio::time::Instant {
        let idle_deadline = last_activity + idle_timeout;
        match self.incomplete_since {
            Some(started) => idle_deadline.min(started + idle_timeout),
            None => idle_deadline,
        }
    }
}

fn timed_wire_stream(
    response: reqwest::Response,
    idle_timeout: Duration,
    wire_counter: Arc<AtomicU64>,
) -> impl Stream<Item = io::Result<Bytes>> + Send {
    async_stream::try_stream! {
        let mut wire = response.bytes_stream().map_err(io::Error::other);
        let mut last_activity = tokio::time::Instant::now();
        let sleep = tokio::time::sleep(idle_timeout);
        tokio::pin!(sleep);
        loop {
            let next: Option<io::Result<Bytes>> = tokio::select! {
                biased;
                item = wire.next() => item,
                () = &mut sleep => {
                    let deadline = last_activity + idle_timeout;
                    if tokio::time::Instant::now() < deadline {
                        sleep.as_mut().reset(deadline);
                        continue;
                    }
                    Some(Err(io::Error::new(io::ErrorKind::TimedOut, TIMEOUT)))
                }
            };
            match next {
                Some(chunk) => {
                    let chunk = chunk?;
                    if !chunk.is_empty() {
                        last_activity = tokio::time::Instant::now();
                        wire_counter.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                        yield chunk;
                    }
                }
                None => break,
            }
        }
    }
}

impl Decoding {
    pub fn is_encoded(&self) -> bool {
        !self.layers.is_empty()
    }

    pub fn stream(
        mut self,
        response: reqwest::Response,
        idle_timeout: Duration,
        max_decoded_bytes: Option<usize>,
    ) -> impl Stream<Item = io::Result<Bytes>> + Send {
        async_stream::try_stream! {
            let mut progress = SseProgressTracker::new(self.sse);
            if self.layers.is_empty() {
                let mut wire = response.bytes_stream().map_err(io::Error::other);
                let mut last_activity = tokio::time::Instant::now();
                let sleep = tokio::time::sleep(idle_timeout);
                tokio::pin!(sleep);
                loop {
                    let next: Option<io::Result<Bytes>> = tokio::select! {
                        biased;
                        item = wire.next() => item,
                        () = &mut sleep => {
                            let deadline = progress.deadline(last_activity, idle_timeout);
                            if tokio::time::Instant::now() < deadline {
                                sleep.as_mut().reset(deadline);
                                continue;
                            }
                            Some(Err(io::Error::new(io::ErrorKind::TimedOut, TIMEOUT)))
                        }
                    };
                    match next {
                        Some(chunk) => {
                            let chunk = chunk?;
                            if !chunk.is_empty() {
                                let now = tokio::time::Instant::now();
                                last_activity = now;
                                progress.observe(&chunk, now);
                                yield chunk;
                            }
                        }
                        None => break,
                    }
                }
            } else {
                let wire_bytes = Arc::new(AtomicU64::new(0));
                let timed_wire = timed_wire_stream(response, idle_timeout, Arc::clone(&wire_bytes));
                let mut reader: Reader = Box::pin(StreamReader::new(timed_wire));
                for layer in self.layers.into_iter().rev() {
                    reader = decoder(reader, layer, &mut self._permit).await?;
                }
                let mut decoded = ReaderStream::with_capacity(reader, BLOCK);
                let ratio_grace_bytes = ratio_grace_for(max_decoded_bytes);
                let mut total_decoded: u64 = 0;
                let mut last_activity = tokio::time::Instant::now();
                let sleep = tokio::time::sleep(idle_timeout);
                tokio::pin!(sleep);
                loop {
                    let next: Option<io::Result<Bytes>> = tokio::select! {
                        biased;
                        item = decoded.next() => item,
                        () = &mut sleep => {
                            let deadline = progress.deadline(last_activity, idle_timeout);
                            if tokio::time::Instant::now() < deadline {
                                sleep.as_mut().reset(deadline);
                                continue;
                            }
                            Some(Err(io::Error::new(io::ErrorKind::TimedOut, TIMEOUT)))
                        }
                    };
                    let Some(chunk) = next else { break };
                    let next = chunk?;
                    if next.is_empty() {
                        continue;
                    }
                    let now = tokio::time::Instant::now();
                    last_activity = now;
                    progress.observe(&next, now);
                    total_decoded = total_decoded.saturating_add(next.len() as u64);
                    if max_decoded_bytes.is_some_and(|limit| total_decoded > limit as u64) {
                        Err::<(), io::Error>(io::Error::other(DecompressedLimitExceeded))?;
                    }
                    let wire = wire_bytes.load(Ordering::Relaxed).max(1);
                    if total_decoded > ratio_grace_bytes
                        && total_decoded > wire.saturating_mul(MAX_EXPANSION_RATIO)
                    {
                        Err::<(), io::Error>(io::Error::other(DecompressedLimitExceeded))?;
                    }
                    yield next;
                }
            }
            drop(self._permit);
        }
    }

    pub async fn read(
        self,
        response: reqwest::Response,
        limit: usize,
        idle_timeout: Duration,
    ) -> Result<Bytes, &'static str> {
        if self.layers.is_empty() && response.content_length().is_some_and(|n| n > limit as u64) {
            return Err(LARGE);
        }
        let mut raw = Buffer::new()?;
        let stream = self.stream(response, idle_timeout, None);
        futures_util::pin_mut!(stream);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| error_reason(&err))?;
            raw.extend(&chunk, limit)?;
        }
        raw.finish()
    }
}

pub(crate) const CHUNK: usize = 64 * 1024;

// Keep rejected uploads, incomplete events and rejected JSON out of macOS
// MALLOC_LARGE. Callers check limits and reserve capacity before appending.
// Only flatten after the complete input has passed framing and size checks.
#[derive(Default)]
pub(crate) struct Segments {
    chunks: Vec<Vec<u8>>,
    len: usize,
}

impl Segments {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn extend(&mut self, mut input: &[u8]) {
        while !input.is_empty() {
            if self.len.is_multiple_of(CHUNK) {
                // Small fragmented events should not retain a full 64 KiB.
                let capacity = if self.len == 0 {
                    input.len().min(CHUNK)
                } else {
                    CHUNK
                };
                self.chunks.push(Vec::with_capacity(capacity));
            }
            let chunk = self.chunks.last_mut().unwrap();
            let take = input.len().min(CHUNK - chunk.len());
            let needed = chunk.len() + take;
            if needed > chunk.capacity() {
                // Vec's implicit doubling could exceed CHUNK for uneven reads.
                chunk.reserve_exact(needed.next_power_of_two() - chunk.len());
            }
            chunk.extend_from_slice(&input[..take]);
            input = &input[take..];
            self.len += take;
        }
    }

    pub fn flatten(mut self) -> Vec<u8> {
        if self.chunks.len() <= 1 {
            return self.chunks.pop().unwrap_or_default();
        }
        let mut bytes = Vec::with_capacity(self.len);
        for chunk in self.chunks {
            bytes.extend_from_slice(&chunk);
        }
        bytes
    }

    pub fn reserved(self, permit: OwnedSemaphorePermit) -> Bytes {
        Bytes::from_owner(ReservedBytes {
            bytes: self.flatten(),
            _permit: permit,
        })
    }
}

pub(crate) struct Buffer {
    data: Segments,
    permit: OwnedSemaphorePermit,
}

struct ReservedBytes {
    bytes: Vec<u8>,
    _permit: OwnedSemaphorePermit,
}

impl AsRef<[u8]> for ReservedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Buffer {
    pub fn new() -> Result<Self, &'static str> {
        Self::with_budget(&BUFFERS)
    }

    fn with_budget(budget: &Arc<Semaphore>) -> Result<Self, &'static str> {
        Ok(Self {
            data: Segments::default(),
            permit: budget
                .clone()
                .try_acquire_many_owned(0)
                .map_err(|_| EXHAUSTED)?,
        })
    }

    pub fn extend(&mut self, input: &[u8], limit: usize) -> Result<(), &'static str> {
        let size = self.data.len().saturating_add(input.len());
        if size > limit {
            return Err(LARGE);
        }
        let blocks = size.div_ceil(CHUNK) * (CHUNK / BLOCK);
        if blocks > self.permit.num_permits() {
            let extra = self
                .permit
                .semaphore()
                .clone()
                .try_acquire_many_owned((blocks - self.permit.num_permits()) as u32)
                .map_err(|_| EXHAUSTED)?;
            self.permit.merge(extra);
        }
        self.data.extend(input);
        Ok(())
    }

    pub fn finish(self) -> Result<Bytes, &'static str> {
        // Charge the temporary overlap as well as the retained bytes.
        if self.data.is_empty() {
            return Ok(Bytes::new());
        }
        let permit = if self.data.len() <= CHUNK {
            self.permit
        } else {
            self.permit
                .semaphore()
                .clone()
                .try_acquire_many_owned(self.data.len().div_ceil(BLOCK) as u32)
                .map_err(|_| EXHAUSTED)?
        };
        Ok(self.data.reserved(permit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uneven_reads_never_allocate_more_than_one_chunk_per_segment() {
        let mut data = Segments::default();
        data.extend(&vec![1; 40_000]);
        data.extend(&vec![2; 20_000]);
        data.extend(&vec![3; CHUNK]);
        assert_eq!(data.len(), CHUNK + 60_000);
        assert_eq!(data.chunks.len(), 2);
        assert!(data.chunks.iter().all(|c| c.capacity() <= CHUNK));
        let bytes = data.flatten();
        assert_eq!(bytes.capacity(), bytes.len());
        assert_eq!(&bytes[59_999..60_001], &[2, 3]);
    }

    #[test]
    fn chunks_preserve_order_and_charge_the_finished_body_until_drop() {
        let budget = Arc::new(Semaphore::new(16));
        let mut buffer = Buffer::with_budget(&budget).unwrap();
        let input = vec![1; CHUNK - 1];
        let limit = CHUNK + 2;
        buffer.extend(&input, limit).unwrap();
        buffer.extend(&[2, 3, 4], limit).unwrap();
        assert_eq!(buffer.data.chunks.len(), 2);
        assert!(
            buffer
                .data
                .chunks
                .iter()
                .all(|chunk| chunk.capacity() == CHUNK)
        );
        assert_eq!(budget.available_permits(), 8);
        let body = buffer.finish().unwrap();
        assert_eq!(&body[..input.len()], input);
        assert_eq!(&body[input.len()..], &[2, 3, 4]);
        assert_eq!(budget.available_permits(), 11);
        drop(body);
        assert_eq!(budget.available_permits(), 16);
    }

    #[test]
    fn rejected_bodies_release_all_permits_without_flattening() {
        let budget = Arc::new(Semaphore::new(8));
        let collect = |limit| {
            let mut buffer = Buffer::with_budget(&budget)?;
            buffer.extend(&vec![0; CHUNK * 2], limit)?;
            buffer.extend(&[1], limit)?;
            buffer.finish()
        };
        assert_eq!(collect(CHUNK * 2), Err(LARGE));
        assert_eq!(budget.available_permits(), 8);
        assert_eq!(collect(CHUNK * 3), Err(EXHAUSTED));
        assert_eq!(budget.available_permits(), 8);
        let mut buffer = Buffer::with_budget(&budget).unwrap();
        buffer.extend(&vec![0; CHUNK * 2], CHUNK * 2).unwrap();
        assert_eq!(buffer.finish(), Err(EXHAUSTED));
        assert_eq!(budget.available_permits(), 8);
    }

    #[test]
    fn sse_progress_tracker_allows_single_line_comments_but_catches_trickles() {
        let t0 = tokio::time::Instant::now();
        let timeout = Duration::from_secs(2);

        // (a) Single-line keepalive comments (`: ping\n`, `: OPENROUTER PROCESSING\r\n`, `: ok\r`)
        // clear `incomplete_since` when no event field is open, even when split across 1-byte chunks.
        let mut tracker = SseProgressTracker::new(true);
        for (idx, line) in [
            &b": ping\n"[..],
            &b": OPENROUTER PROCESSING\r\n"[..],
            &b": bare-cr\r"[..],
        ]
        .into_iter()
        .enumerate()
        {
            let step = t0 + Duration::from_millis(600 * (idx as u64 + 1));
            for &byte in line {
                tracker.observe(&[byte], step);
            }
            assert_eq!(
                tracker.incomplete_since, None,
                "complete comment line must clear incomplete_since"
            );
            assert_eq!(tracker.deadline(step, timeout), step + timeout);
        }

        // (b) Unterminated 1-byte trickled comment (`: a...b...c` with no newline) stays latched at t0.
        let mut trickled_comment = SseProgressTracker::new(true);
        for (i, &byte) in b": trickle-without-newline".iter().enumerate() {
            trickled_comment.observe(&[byte], t0 + Duration::from_millis(250 * i as u64));
        }
        assert_eq!(trickled_comment.incomplete_since, Some(t0));
        assert_eq!(
            trickled_comment.deadline(t0 + Duration::from_secs(3), timeout),
            t0 + timeout
        );

        // (c) Comment line arriving after an event field started (`data: partial\n: ping\n` without
        // blank-line boundary) must NOT clear `incomplete_since`, even across split CRLF.
        let mut open_field = SseProgressTracker::new(true);
        open_field.observe(b"data: partial\r", t0);
        open_field.observe(b"\n", t0 + Duration::from_millis(100));
        assert_eq!(open_field.incomplete_since, Some(t0));
        open_field.observe(b": ping\n", t0 + Duration::from_millis(500));
        open_field.observe(
            b": OPENROUTER PROCESSING\r\n",
            t0 + Duration::from_millis(1000),
        );
        assert_eq!(
            open_field.incomplete_since,
            Some(t0),
            "comment after open field must not clear incomplete_since"
        );
        assert_eq!(
            open_field.deadline(t0 + Duration::from_secs(3), timeout),
            t0 + timeout
        );

        // A blank line finally completes the open event and clears `incomplete_since`.
        open_field.observe(b"\n", t0 + Duration::from_millis(1200));
        assert_eq!(open_field.incomplete_since, None);
    }
}
