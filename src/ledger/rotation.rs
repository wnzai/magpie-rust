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
    // Only a contiguous, expired prefix can be retired. Preserve the
    // insertion order of the tail and every floating-point addition.
    pub retired: LedgerSnapshot,
    pub daily: BTreeMap<String, LedgerSnapshot>,
    pub cutoffs: [(u128, usize); 3],
}

pub(super) struct Disk {
    pub rows: Vec<u8>,
    pub stats: JsonlReadStats,
    pub summary: Option<Summary>,
    pub tail: usize,
}

fn limit() -> u64 {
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
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(io::Error::other("linked ledger"));
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("invalid ledger"));
    }
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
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
    use std::io::BufRead;
    // Legacy deployments support explicitly linked targets. Never follow a
    // link to a rollup or rotate through an active link.
    let data = if path.is_symlink() && legacy_link(path) {
        read_regular(&path.canonicalize()?)?
    } else {
        read_regular(path)?
    };
    let mut stats = JsonlReadStats {
        exists: true,
        active_bytes: data.len() as u64,
        ..Default::default()
    };
    if !data.starts_with(PREFIX) {
        return Ok(Disk {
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
    let mut compressed = None;
    for backup in [false, true] {
        let p = archive(path, h.slot, backup);
        if p.is_symlink() {
            return Err(io::Error::other("linked rollup"));
        }
        if let Ok(bytes) = read_regular(&p)
            && format!("{:x}", Sha256::digest(&bytes)) == h.digest
        {
            stats.recovered = backup;
            compressed = Some(bytes);
            break;
        }
    }
    let compressed = compressed.ok_or_else(|| io::Error::other("invalid rollup"))?;
    stats.rollup_records = h.records;
    stats.rollup_bytes = h.bytes as u64;
    stats.skipped = h.skipped;
    stats.slot = h.slot;
    let mut input = io::BufReader::new(GzDecoder::new(compressed.as_slice()));
    let mut line = Vec::new();
    input.read_until(b'\n', &mut line)?;
    let summary: Summary = serde_json::from_slice(&line)?;
    if summary.all.totals.requests != h.records as u64
        || summary.retired.totals.requests > h.records as u64
    {
        return Err(io::Error::other("invalid history count"));
    }
    stats.rollup_days = summary.daily.len();
    let mut history = Vec::new();
    if let Some(earliest) = since {
        let offset = summary
            .cutoffs
            .iter()
            .filter(|(start, _)| *start <= earliest)
            .map(|(_, offset)| *offset)
            .max()
            .unwrap_or(0);
        io::copy(&mut input.by_ref().take(offset as u64), &mut io::sink())?;
        input.read_to_end(&mut history)?;
    }
    let tail = history.len();
    history.extend_from_slice(&data[end + 1..]);
    Ok(Disk {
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
    tmp.persist(path).map_err(|e| e.error)?;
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
        rows: bytes,
        stats,
        summary: previous,
        ..
    } = read(path)?;
    let (retired, daily) = previous.map(|s| (s.retired, s.daily)).unwrap_or_default();
    let now = now_ms();
    let mut summary = Summary {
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
        let Ok(event) = serde_json::from_slice::<UsageEvent>(line) else {
            skipped += 1;
            continue;
        };
        summary.all.apply(&event);
        remaining = remaining.saturating_sub(1);
        prefix &= remaining >= 1000 && event.time_unix_ms < keep_since;
        if prefix {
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
    serde_json::to_writer(&mut encoder, &summary)?;
    encoder.write_all(b"\n")?;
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
