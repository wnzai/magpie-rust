use super::Result;
use serde_json::{Map, Value};
use std::{fs, io::Read, path::Path};

const INVALID: &str = "expected a local JSON object file up to 64 KiB for tool options";
const LIMIT: u64 = 64 * 1024;

pub(super) fn read(path: &Path) -> Result<Map<String, Value>> {
    let meta = path.symlink_metadata().map_err(|_| INVALID)?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(INVALID);
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(|_| INVALID)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| INVALID)?;
    if data.len() as u64 > LIMIT {
        return Err(INVALID);
    }
    serde_json::from_slice(&data).map_err(|_| INVALID)
}
