//! usage.lock serializes writers. A single rename of the active file commits
//! both the history pointer and the new tail. The inactive slot is disposable
//! until then. Keep ordered events: rolling cutoffs have millisecond precision
//! and summing prices in a different order changes floating-point totals.
use super::*;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use sha2::{Digest, Sha256};

const PREFIX: &[u8] = b"{\"usage_rollup_v1\":";
#[derive(Serialize, Deserialize)]
struct Header {
    usage_rollup_v1: bool,
    slot: bool,
    digest: String,
    records: usize,
    skipped: usize,
    bytes: usize,
}

// Keep a full-dimensional prefix and the earliest byte offset needed
// for each rolling window. Out-of-order timestamps only enlarge the suffix.
#[derive(Serialize, Deserialize)]
pub(super) struct Summary {
    pub all: LedgerSnapshot,
    // Ordered recent usage remains authoritative once the first sample
    // leaves the hour or UTC day changes. Never extrapolate a cached rate.
    #[serde(default)]
    pub hot: Option<Hot>,
    #[serde(default)]
    pub page_prefix: usize,
    // Only a contiguous, expired prefix can be retired. Preserve the
    // insertion order of the tail and every floating-point addition.
    pub retired: LedgerSnapshot,
    pub daily: BTreeMap<String, LedgerSnapshot>,
    pub cutoffs: [(u128, usize); 3],
}

#[derive(Serialize, Deserialize)]
pub(super) struct Hot {
    pub burn: BurnRateWindow,
    pub today: Bucket,
}

impl Hot {
    fn valid_at(&self, now: u128) -> bool {
        now >= self.burn.now_ms
            && self.burn.day_start == TimeWindow::Today.since_ms(now).unwrap()
            && self
                .burn
                .earliest_recent_ms
                .is_none_or(|ms| ms >= now.saturating_sub(BURN_RATE_WINDOW_MS))
    }
}

pub(super) struct Disk {
    pub page: Vec<u8>,
    pub rows: Vec<u8>,
    pub stats: JsonlReadStats,
    pub summary: Option<Summary>,
    pub tail: usize,
}

pub(super) fn limit() -> u64 {
    std::env::var("MAGPIE_LEDGER_MAX_BYTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|n| (4096..=268_435_456).contains(n))
        .unwrap_or(16 << 20)
}

fn archive(path: &Path, slot: bool, backup: bool) -> PathBuf {
    path.with_file_name(format!(
        "usage-rollup-{}{}.gz",
        u8::from(slot),
        if backup { ".bak" } else { "" }
    ))
}

fn read_regular(path: &Path) -> io::Result<Vec<u8>> {
    read_bounded(path, u64::MAX)
}
fn read_bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(io::Error::other("linked ledger"));
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if meta.len() > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(io::Error::other("invalid ledger"));
    }
    let mut data = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(data)
}

#[cfg(unix)]
pub(super) fn identity(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ino()
}
#[cfg(not(unix))]
pub(super) fn identity(meta: &fs::Metadata) -> u64 {
    meta.created()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

// Preserve the legacy layout that relocates the entire ledger together.
// An individual active link is never a valid rotation target.
pub(super) fn legacy_link(path: &Path) -> bool {
    if std::env::var_os("MAGPIE_LEDGER_MAX_BYTES").is_some() {
        return false;
    }
    let Ok(target) = path.canonicalize() else {
        return false;
    };
    ["usage.lock", "usage-state.json", "usage-reset.epoch"]
        .iter()
        .all(|name| {
            let other = path.with_file_name(name);
            other.is_symlink()
                && other
                    .canonicalize()
                    .is_ok_and(|p| p.parent() == target.parent())
        })
}

pub(super) fn read(path: &Path) -> io::Result<Disk> {
    read_since(path, Some(0))
}

// None needs only the committed all-time summary and unsealed tail.
pub(super) fn read_since(path: &Path, since: Option<u128>) -> io::Result<Disk> {
    decode(path, since, Reader::Replay)
}

pub(super) fn health(path: &Path) -> io::Result<Disk> {
    decode(path, None, Reader::Health)
}

pub(super) fn quota(path: &Path, since: u128, now: u128, window: TimeWindow) -> io::Result<Disk> {
    let reader = if window == TimeWindow::All {
        Reader::AllQuota(now)
    } else {
        Reader::WindowQuota
    };
    decode(path, Some(since), reader)
}

#[derive(Clone, Copy)]
enum Reader {
    Health,
    WindowQuota,
    Replay,
    AllQuota(u128),
    Compact,
    Page,
}

fn decode(path: &Path, since: Option<u128>, reader: Reader) -> io::Result<Disk> {
    use std::io::BufRead;
    let is_page = matches!(reader, Reader::Page);
    let limit = if is_page { PAGE_BYTES } else { u64::MAX };
    // Legacy deployments support explicitly linked targets. Never follow a
    // link to a rollup or rotate through an active link.
    let data = if !is_page && path.is_symlink() && legacy_link(path) {
        read_regular(&path.canonicalize()?)?
    } else {
        read_bounded(path, limit)?
    };
    let mut stats = JsonlReadStats {
        exists: true,
        active_bytes: data.len() as u64,
        ..Default::default()
    };
    if !data.starts_with(PREFIX) {
        return Ok(Disk {
            page: vec![],
            rows: data,
            stats,
            summary: None,
            tail: 0,
        });
    }
    if path.is_symlink() {
        return Err(io::Error::other("linked rotated ledger"));
    }
    let end = data
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| io::Error::other("short ledger header"))?;
    let h: Header = serde_json::from_slice(&data[..end])?;
    if !h.usage_rollup_v1 {
        return Err(io::Error::other("invalid rollup version"));
    }
    if is_page && h.records > PAGE_EVENTS {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    // Verify both committed copies for health reports only. Ordinary replay
    // stops after the first good copy, including on the append/flush path.
    let check_copies = matches!(
        reader,
        Reader::Health | Reader::WindowQuota | Reader::AllQuota(_)
    );
    let mut compressed = None;
    for backup in [false, true] {
        let p = archive(path, h.slot, backup);
        if let Ok(meta) = fs::symlink_metadata(&p) {
            if meta.is_symlink() {
                return Err(io::Error::other("linked rollup"));
            }
            if meta.is_file() {
                stats.archive_bytes = stats.archive_bytes.saturating_add(meta.len());
            }
        }
        if let Ok(bytes) = read_bounded(&p, limit)
            && format!("{:x}", Sha256::digest(&bytes)) == h.digest
        {
            if compressed.is_none() {
                stats.recovered = backup;
                compressed = Some(bytes);
            }
            if !check_copies {
                break;
            }
        } else if backup {
            stats.backup_degraded = true;
        }
    }
    let compressed = compressed.ok_or_else(|| io::Error::other("invalid rollup"))?;
    stats.rollup_records = h.records;
    stats.rollup_bytes = h.bytes as u64;
    stats.skipped = h.skipped;
    stats.slot = h.slot;
    let mut input = io::BufReader::new(GzDecoder::new(compressed.as_slice()));
    let mut line = Vec::new();
    input
        .by_ref()
        .take(limit.saturating_add(1))
        .read_until(b'\n', &mut line)?;
    if line.len() as u64 > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let summary: Summary = serde_json::from_slice(&line)?;
    if summary.all.totals.requests != h.records as u64
        || summary.retired.totals.requests > h.records as u64
    {
        return Err(io::Error::other("invalid history count"));
    }
    stats.rollup_days = summary.daily.len();
    let mut history = Vec::new();
    let mut page = Vec::new();
    if matches!(reader, Reader::Page | Reader::Compact) {
        if summary.page_prefix as u64 > limit {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        input
            .by_ref()
            .take(summary.page_prefix as u64)
            .read_to_end(&mut page)?;
    }
    let hit = matches!(reader,Reader::AllQuota(now) if summary.hot.as_ref().is_some_and(|h|h.valid_at(now)));
    if let Some(earliest) = since
        && !hit
    {
        let offset = summary
            .cutoffs
            .iter()
            .filter(|(start, _)| *start <= earliest)
            .map(|(_, offset)| *offset)
            .max()
            .unwrap_or(0);
        let skip = offset.saturating_add(summary.page_prefix.saturating_sub(page.len()));
        io::copy(&mut input.by_ref().take(skip as u64), &mut io::sink())?;
        input
            .take(limit.saturating_add(1))
            .read_to_end(&mut history)?;
        if history.len() as u64 > limit {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
    }
    let tail = history.len();
    history.extend_from_slice(&data[end + 1..]);
    Ok(Disk {
        page,
        rows: history,
        stats,
        summary: Some(summary),
        tail,
    })
}

// Persist directly to the directory entry. The general config writer
// resolves symlinks, which is inappropriate for rotation destinations.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && (!meta.is_file() || meta.permissions().readonly())
    {
        return Err(io::Error::other("invalid or read-only rotation target"));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    // Close the staging handle before MoveFileExW replaces the entry.
    // TempPath::persist keeps the same atomic, replace-existing semantics.
    tmp.into_temp_path().persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(unix)]
fn sync_dir(path: &Path) -> io::Result<()> {
    fs::File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()
}
#[cfg(not(unix))]
fn sync_dir(_: &Path) -> io::Result<()> {
    Ok(())
}

pub(super) fn compact(path: &Path) -> io::Result<u64> {
    let Disk {
        mut page,
        rows: bytes,
        stats,
        summary: previous,
        ..
    } = decode(path, Some(0), Reader::Compact)?;
    let (retired, daily) = previous.map(|s| (s.retired, s.daily)).unwrap_or_default();
    let now = now_ms();
    let mut summary = Summary {
        hot: Some(Hot {
            burn: BurnRateWindow::new(now),
            today: Bucket::default(),
        }),
        page_prefix: 0,
        all: retired.clone(),
        retired,
        daily,
        cutoffs: [
            burn_rate_cutoff(now),
            TimeWindow::Days7.since_ms(now).unwrap(),
            TimeWindow::Days30.since_ms(now).unwrap(),
        ]
        .map(|since| (since, usize::MAX)),
    };
    let mut rows = Vec::with_capacity(bytes.len());
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    let mut records = summary.retired.totals.requests as usize;
    let keep_since = now.saturating_sub(35 * 86_400_000);
    let mut remaining = bytes.iter().filter(|b| **b == b'\n').count();
    let mut prefix = true;
    let mut skipped = stats.skipped;
    for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let Ok(event) = serde_json::from_slice::<LedgerEvent>(line) else {
            skipped += 1;
            continue;
        };
        summary.all.apply(&event);
        if let Some(hot) = &mut summary.hot {
            hot.burn.record(&event);
            if event.time_unix_ms >= hot.burn.day_start {
                hot.today.apply_event(&event);
            }
        }
        remaining = remaining.saturating_sub(1);
        prefix &= remaining >= 1000 && event.time_unix_ms < keep_since;
        if prefix {
            // Daily pages project agent/provider/model jointly at an arbitrary
            // timezone offset. Preserve that order only within the page grant.
            if records < PAGE_EVENTS && page.len() + line.len() < PAGE_BYTES as usize {
                page.extend_from_slice(line);
                page.push(b'\n');
            }
            summary.retired.apply(&event);
            summary
                .daily
                .entry((event.time_unix_ms / 86_400_000).to_string())
                .or_default()
                .apply(&event);
            records += 1;
            continue;
        }
        for (since, start) in &mut summary.cutoffs {
            if event.time_unix_ms >= *since {
                *start = (*start).min(rows.len());
            }
        }
        rows.extend_from_slice(line);
        rows.push(b'\n');
        records += 1;
    }
    if records == 0 {
        return Err(io::Error::other("empty history"));
    }
    for (_, start) in &mut summary.cutoffs {
        *start = (*start).min(rows.len());
    }
    if records > PAGE_EVENTS {
        page.clear();
    }
    summary.page_prefix = page.len();
    serde_json::to_writer(&mut encoder, &summary)?;
    encoder.write_all(b"\n")?;
    encoder.write_all(&page)?;
    encoder.write_all(&rows)?;
    let compressed = encoder.finish()?;
    let slot = !stats.slot;
    // Always leave the committed generation intact if staging fails.
    let max_history = std::env::var("MAGPIE_LEDGER_MAX_ARCHIVE_BYTES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| (65536..=1_073_741_824).contains(n))
        .unwrap_or(128 << 20);
    if compressed.len() > max_history / 2 {
        return Err(io::Error::other("exact window data exceeds archive budget"));
    }
    let mut header = serde_json::to_vec(&Header {
        usage_rollup_v1: true,
        slot,
        digest: format!("{:x}", Sha256::digest(&compressed)),
        records,
        skipped,
        bytes: compressed.len(),
    })?;
    header.push(b'\n');
    let staged = (|| -> io::Result<()> {
        for backup in [false, true] {
            replace(&archive(path, slot, backup), &compressed)?;
        }
        sync_dir(path)?;
        replace(path, &header)
    })();
    if let Err(e) = staged {
        // Leave existing obstacles (including links) untouched. A staged
        // generation has no authority until the header points at it.
        for backup in [false, true] {
            let target = archive(path, slot, backup);
            if read_regular(&target).is_ok_and(|v| v == compressed) {
                let _ = fs::remove_file(target);
            }
        }
        return Err(e);
    }
    sync_dir(path)?;
    cleanup(path, stats.slot);
    Ok(header.len() as u64)
}

pub(super) fn cleanup(path: &Path, slot: bool) {
    for backup in [false, true] {
        let _ = fs::remove_file(archive(path, slot, backup));
    }
}

pub(super) fn maintain(path: &Path, len: u64) -> Option<u64> {
    if path.is_symlink() || len <= limit() {
        return None;
    }
    match compact(path) {
        Ok(n) => Some(n),
        Err(e) => {
            eprintln!("usage ledger rotation deferred: {e}");
            None
        }
    }
}

pub(crate) const PAGE_BYTES: u64 = 8 * 1024 * 1024;
pub(crate) const PAGE_EVENTS: usize = 8192;
pub(crate) const PAGE_BAD: &str = "usage ledger could not be read";
pub(crate) const PAGE_LARGE: &str =
    "usage history exceeds the page snapshot limit; refusing to truncate";

// Allow a page to see exactly the same ordered projection as the legacy
// reader. Do not acquire locks, create files, follow links or truncate.
pub(crate) fn page_events(path: &Path) -> Result<Vec<UsageEvent>, &'static str> {
    let disk = match decode(path, Some(0), Reader::Page) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => return Err(PAGE_LARGE),
        Err(_) => return Err(PAGE_BAD),
    };
    if disk.stats.skipped > 0 {
        return Err(PAGE_BAD);
    }
    if disk.stats.rollup_records > PAGE_EVENTS
        || disk.page.len() + disk.rows.len() > PAGE_BYTES as usize
    {
        return Err(PAGE_LARGE);
    }
    let mut bytes = disk.page;
    bytes.extend_from_slice(&disk.rows);
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        return Err("usage ledger contains an incomplete record");
    }
    let mut events = Vec::new();
    for line in std::str::from_utf8(&bytes).map_err(|_| PAGE_BAD)?.lines() {
        if events.len() == PAGE_EVENTS {
            return Err(PAGE_LARGE);
        }
        events.push(serde_json::from_str(line).map_err(|_| "invalid usage record")?);
    }
    if events.len() < disk.stats.rollup_records {
        return Err(PAGE_LARGE);
    }
    Ok(events)
}
