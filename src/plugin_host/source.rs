use super::{Approval, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

const INVALID: &str = "expected a local JS/TS file or a self-contained package with a valid entry";
const READ: &str = "cannot read plugin source";
pub(super) const LIMIT: usize = 64 * 1024 * 1024;
pub(super) const MAX_ENTRIES: usize = 8192;
pub(super) const MAX_DEPTH: usize = 32;

fn entry(root: &Path, pkg: &Value) -> Result<PathBuf> {
    let exports = &pkg["exports"];
    let pick = |value: &Value| {
        value
            .as_str()
            .or_else(|| value["import"].as_str())
            .or_else(|| value["default"].as_str())
            .map(PathBuf::from)
    };
    let candidates = [
        pick(&exports["./server"]),
        pkg["main"].as_str().map(PathBuf::from),
        pick(&exports["."]),
        exports.as_str().map(PathBuf::from),
    ];
    for candidate in candidates
        .into_iter()
        .flatten()
        .chain(
            [
                "index.ts",
                "index.tsx",
                "index.js",
                "index.mjs",
                "index.cjs",
            ]
            .map(PathBuf::from),
        )
        // Keep existing approvals stable when a package has both entry styles.
        .chain(pkg["magpie"]["middleware"].as_str().map(PathBuf::from))
    {
        if candidate
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(INVALID);
        }
        if root.join(&candidate).is_file() {
            return Ok(candidate);
        }
    }
    Err(INVALID)
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

// Copy the exact bytes being hashed. Bun never imports from the mutable source.
#[derive(Default)]
struct Snapshot {
    hash: Sha256,
    size: usize,
    count: usize,
    package: Value,
}

impl Snapshot {
    fn visit(
        &mut self,
        root: &Path,
        relative: &Path,
        copy: Option<&Path>,
        depth: usize,
    ) -> Result<()> {
        self.count += 1;
        if depth > MAX_DEPTH || self.count > MAX_ENTRIES {
            return Err("plugin tree too large");
        }
        let path = root.join(relative);
        let meta = path.symlink_metadata().map_err(|_| READ)?;
        let name = relative.to_str().ok_or(INVALID)?;
        hash_field(&mut self.hash, name.as_bytes());
        if meta.is_dir() {
            self.hash.update(b"D");
            if let Some(dir) = copy {
                fs::create_dir(dir.join(relative)).map_err(|_| READ)?;
            }
            let mut children = fs::read_dir(path)
                .map_err(|_| READ)?
                .map(|e| e.map(|child| child.file_name()))
                .collect::<std::io::Result<Vec<_>>>()
                .map_err(|_| READ)?;
            children.sort();
            for child in children {
                self.visit(root, &relative.join(child), copy, depth + 1)?;
            }
            return Ok(());
        }
        if !meta.is_file() {
            return Err("plugin links and special files are refused");
        }
        if relative
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("bunfig.toml"))
        {
            return Err("remove bunfig.toml from the local package");
        }
        let mut data = Vec::new();
        fs::File::open(path)
            .map_err(|_| READ)?
            .take((LIMIT - self.size + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|_| READ)?;
        self.size += data.len();
        if self.size > LIMIT {
            return Err("plugin tree exceeds 64 MiB");
        }
        self.hash.update(b"F");
        hash_field(&mut self.hash, &data);
        if relative == Path::new("package.json") {
            self.package =
                serde_json::from_slice(&data).map_err(|_| "invalid plugin package.json")?;
            if !self.package.is_object() {
                return Err(INVALID);
            }
        }
        if let Some(dir) = copy {
            fs::write(dir.join(relative), data).map_err(|_| READ)?;
        }
        Ok(())
    }
}

pub(super) fn inspect(path: &Path, copy: Option<&Path>) -> Result<Approval> {
    snapshot(path, copy).map(|(approval, _)| approval)
}

pub(super) fn snapshot(path: &Path, copy: Option<&Path>) -> Result<(Approval, Value)> {
    let meta = path.symlink_metadata().map_err(|_| READ)?;
    if meta.is_symlink() {
        return Err("select the real plugin path, not a symlink");
    }
    let path = path.canonicalize().map_err(|_| READ)?;
    let mut tree = Snapshot::default();
    let entry = if meta.is_dir() {
        tree.visit(&path, Path::new(""), copy, 0)?;
        entry(&path, &tree.package)?
    } else {
        let file = PathBuf::from(path.file_name().ok_or(INVALID)?);
        if let Some(dir) = copy {
            fs::create_dir(dir).map_err(|_| READ)?;
        }
        tree.visit(path.parent().ok_or(INVALID)?, &file, copy, 0)?;
        file
    };
    if !matches!(
        entry.extension().and_then(|s| s.to_str()),
        Some("js" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")
    ) {
        return Err(INVALID);
    }
    hash_field(&mut tree.hash, entry.to_str().ok_or(INVALID)?.as_bytes());
    let approval = Approval {
        path,
        entry,
        package: tree.package["name"].as_str().map(String::from),
        version: tree.package["version"].as_str().map(String::from),
        sha256: format!("{:x}", tree.hash.finalize()),
    };
    Ok((approval, tree.package))
}
