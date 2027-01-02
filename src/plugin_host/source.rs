use super::{Approval, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

const INVALID: &str = "expected a local JS/TS file or a self-contained package with a valid entry";
const READ: &str = "cannot read plugin source";
pub(super) const LIMIT: usize = 64 * 1024 * 1024;
pub(super) const MAX_ENTRIES: usize = 8192;
pub(super) const MAX_DEPTH: usize = 32;
const MAX_PERMISSIONS: usize = 32;
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const LINKS: &str = "plugin links and special files are refused";

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn open_source(parent: impl rustix::fd::AsFd, path: &Path) -> Result<fs::File> {
    use rustix::fs::{Mode, OFlags, openat};
    openat(
        parent,
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(fs::File::from)
    .map_err(|err| {
        if err == rustix::io::Errno::LOOP {
            LINKS
        } else {
            READ
        }
    })
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn open_selected(path: &Path) -> Result<fs::File> {
    let mut directory = open_source(rustix::fs::CWD, Path::new("/"))?;
    for component in path.components().skip(1) {
        directory = open_source(&directory, Path::new(component.as_os_str()))?;
    }
    Ok(directory)
}

fn selected_absolute_path(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path).map_err(|_| READ)?;
    #[cfg(target_os = "macos")]
    for system in ["var", "tmp", "etc"] {
        let prefix = Path::new("/").join(system);
        if let Ok(tail) = path.strip_prefix(&prefix) {
            let expected = Path::new("private").join(system);
            let absolute = Path::new("/").join(&expected);
            if fs::read_link(prefix).is_ok_and(|target| target == expected || target == absolute) {
                return Ok(absolute.join(tail));
            }
        }
    }
    Ok(path)
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn reject_selected_links(path: &Path) -> Result<()> {
    let mut prefix = PathBuf::new();
    for component in path.components() {
        prefix.push(component);
        if matches!(component, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        let meta = prefix.symlink_metadata().map_err(|_| READ)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(LINKS);
            }
        }
        if meta.is_symlink() {
            return Err(LINKS);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntrySource {
    File,
    ExportsServer,
    Main,
    ExportsDot,
    Exports,
    Index,
    MagpieMiddleware,
    MagpieGateway,
}

impl EntrySource {
    fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::ExportsServer => "exports./server",
            Self::Main => "main",
            Self::ExportsDot => "exports.",
            Self::Exports => "exports",
            Self::Index => "index",
            Self::MagpieMiddleware => "magpie.middleware",
            Self::MagpieGateway => "magpie.gateway",
        }
    }

    fn hosts(self) -> &'static [&'static str] {
        match self {
            Self::MagpieMiddleware | Self::MagpieGateway => &["middleware"],
            _ => &["mcp", "provider", "middleware"],
        }
    }
}

fn entry(
    files: &BTreeSet<PathBuf>,
    pkg: &Value,
    middleware_entry: bool,
) -> Result<(PathBuf, EntrySource)> {
    let exports = &pkg["exports"];
    // Match Magpie's OpenCode resolver. Normalize before checking the
    // selected relative path and hashing it into the approval.
    let path = |s: &str| PathBuf::from(s.trim());
    let pick = |value: &Value| {
        value
            .as_str()
            .or_else(|| value["import"].as_str())
            .or_else(|| value["default"].as_str())
            .map(path)
    };
    let candidates = [
        pick(&exports["./server"]).map(|p| (p, EntrySource::ExportsServer)),
        pkg["main"].as_str().map(|p| (path(p), EntrySource::Main)),
        pick(&exports["."]).map(|p| (p, EntrySource::ExportsDot)),
        pick(exports).map(|p| (p, EntrySource::Exports)),
    ];
    for (candidate, source) in candidates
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
            .into_iter()
            .map(|p| (PathBuf::from(p), EntrySource::Index)),
        )
        // Keep existing approvals stable when a package has both entry styles.
        .chain(
            pkg["magpie"]["middleware"]
                .as_str()
                .map(|p| (PathBuf::from(p), EntrySource::MagpieMiddleware)),
        )
        // Like upstream, magpie.gateway is the module only without magpie.middleware.
        // Only an explicit --middleware-entry selects it, so review-only digests stay put.
        .chain(
            pkg["magpie"]["gateway"]
                .as_str()
                .filter(|p| {
                    middleware_entry
                        && pkg["magpie"].get("middleware").is_none()
                        && pkg["magpie"].get("agent").is_none()
                        && pkg["magpie"].get("hooks").is_none()
                        && [".gateway.js", ".gateway.mjs"]
                            .iter()
                            .any(|s| p.ends_with(s))
                })
                .map(|p| (PathBuf::from(p), EntrySource::MagpieGateway)),
        )
    {
        if middleware_entry
            && !matches!(
                source,
                EntrySource::MagpieMiddleware | EntrySource::MagpieGateway
            )
        {
            continue;
        }
        if candidate
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(INVALID);
        }
        let relative: PathBuf = candidate
            .components()
            .filter(|part| !matches!(part, Component::CurDir))
            .collect();
        if files.contains(&relative) {
            return Ok((candidate, source));
        }
    }
    if pkg["magpie"]["page"]
        .get("service")
        .is_some_and(non_empty_field)
    {
        return Err(
            "the bundled page service is unsupported and no supported module entry was found",
        );
    }
    if !middleware_entry
        && pkg.get("bin").is_some_and(non_empty_field)
        && ["main", "exports", "module"]
            .iter()
            .all(|key| pkg.get(key).is_none())
    {
        return Err(
            "package declares a bin command without a plugin entry. If it is an MCP server, review the command and use magpie-rust mcp add",
        );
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
    directory: bool,
    files: BTreeSet<PathBuf>,
    has_index: bool,
}

impl Snapshot {
    fn visit(
        &mut self,
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))] path: &Path,
        relative: &Path,
        copy: Option<&Path>,
        depth: usize,
        #[cfg(any(target_os = "linux", target_vendor = "apple"))] file: fs::File,
    ) -> Result<()> {
        self.count += 1;
        if depth > MAX_DEPTH || self.count > MAX_ENTRIES {
            return Err("plugin tree too large");
        }
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        let meta = file.metadata().map_err(|_| READ)?;
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        let meta = path.symlink_metadata().map_err(|_| READ)?;
        if depth == 0 && self.directory != meta.is_dir() {
            return Err(READ);
        }
        let name = relative.to_str().ok_or(INVALID)?;
        hash_field(&mut self.hash, name.as_bytes());
        if meta.is_dir() {
            self.hash.update(b"D");
            if let Some(dir) = copy {
                fs::create_dir(dir.join(relative)).map_err(|_| READ)?;
            }
            #[cfg(any(target_os = "linux", target_vendor = "apple"))]
            let children = {
                use std::os::unix::ffi::OsStrExt;
                let dir = rustix::fs::Dir::read_from(&file).map_err(|_| READ)?;
                dir.map(|item| {
                    let item = item.map_err(|_| READ)?;
                    Ok(std::ffi::OsStr::from_bytes(item.file_name().to_bytes()).to_owned())
                })
                .filter(|item| !matches!(item.as_deref(), Ok(name) if name == "." || name == ".."))
            };
            #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
            let children = fs::read_dir(path)
                .map_err(|_| READ)?
                .map(|e| e.map(|child| child.file_name()).map_err(|_| READ));
            let remaining = MAX_ENTRIES - self.count;
            let mut children = children.take(remaining + 1).collect::<Result<Vec<_>>>()?;
            if children.len() > remaining {
                return Err("plugin tree too large");
            }
            children.sort();
            for child in children {
                self.visit(
                    #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
                    &path.join(&child),
                    &relative.join(&child),
                    copy,
                    depth + 1,
                    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
                    open_source(&file, Path::new(&child))?,
                )?;
            }
            return Ok(());
        }
        if !meta.is_file() {
            return Err(LINKS);
        }
        if relative
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("bunfig.toml"))
        {
            return Err("remove bunfig.toml from the local package");
        }
        self.files.insert(relative.to_owned());
        if relative.parent() == Some(Path::new(""))
            && relative
                .file_stem()
                .is_some_and(|v| v.eq_ignore_ascii_case("index"))
            && executable(relative)
        {
            self.has_index = true;
        }
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        let file = fs::File::open(path).map_err(|_| READ)?;
        let is_manifest = relative == Path::new("package.json");
        let mut limit = LIMIT - self.size;
        if is_manifest {
            limit = limit.min(MAX_MANIFEST_BYTES);
        }
        let mut data = Vec::new();
        file.take((limit + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|_| READ)?;
        if is_manifest && data.len() > MAX_MANIFEST_BYTES {
            return Err("plugin package.json exceeds 1 MiB");
        }
        self.size += data.len();
        if self.size > LIMIT {
            return Err("plugin tree exceeds 64 MiB");
        }
        self.hash.update(b"F");
        hash_field(&mut self.hash, &data);
        if is_manifest {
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

#[cfg(test)]
pub(super) fn inspect(path: &Path, copy: Option<&Path>) -> Result<Approval> {
    select(path, copy, false)
}

pub(super) fn select(path: &Path, copy: Option<&Path>, middleware_entry: bool) -> Result<Approval> {
    let (root, tree) = load_tree(path, copy)?;
    approve(root, tree, middleware_entry).map(|(approval, _, _)| approval)
}

pub(super) fn inspect_report(path: &Path, middleware_entry: bool) -> Result<Value> {
    review(path, middleware_entry).map(|(report, _)| report)
}

pub(super) const GATEWAY_SELECTED: &str = "Selected entry comes from magpie.gateway; plugin host check-middleware can run its strategies.json cases offline. magpie-rust routing groups never call plugin strategies. Bun runs it with your OS privileges in a private copy with a cleared environment, not an OS sandbox.";

pub(super) const GATEWAY_NEXT: &str = "Review the gateway file as text. To check its strategies offline, run plugin host inspect PATH --middleware-entry, trust the reviewed digest with --middleware-entry, enable it, then plugin host check-middleware --cases strategies.json. Bun runs it with your OS privileges and is not an OS sandbox. Routing groups never call it.";

/// Next step for a review-only report. A gateway file alone can be checked offline after trust.
pub(super) fn review_next(report: &Value) -> &'static str {
    if report["sha256"] == super::mail_watch::DIGEST {
        return "After installation, preview alerts with plugin host mail-watch --json using JSON on stdin. No hooks or email delivery.";
    }
    let files = &report["review_files"];
    if files.get("gateway").is_some()
        && files.get("agent").is_none()
        && files.get("hooks").is_none()
    {
        GATEWAY_NEXT
    } else {
        REVIEW_NEXT
    }
}

pub(super) const REVIEW_NEXT: &str = "Review these files offline. This package has no Bun host entry and cannot be trusted or enabled.";

pub(super) fn review(path: &Path, middleware_entry: bool) -> Result<(Value, Value)> {
    let (root, tree) = load_tree(path, None)?;
    if !middleware_entry && let Some(file) = tree.static_page() {
        let sha256 = tree.page_digest(file);
        let mut report = json!({
            "path":root, "package":tree.package.get("name").and_then(Value::as_str),
            "version":tree.package.get("version").and_then(Value::as_str),
            "page_only":true, "page_file":file, "sha256":sha256,
            "page_preview_error":super::page::preflight(&root,&sha256).err()
        });
        describe(&mut report, &tree.package, None);
        return Ok((report, tree.package));
    }
    if !middleware_entry && let Some(files) = tree.review_entries()? {
        let mut hash = tree.hash;
        hash_field(&mut hash, b"review_only");
        let mut report = json!({
            "path":root, "package":tree.package.get("name").and_then(Value::as_str),
            "version":tree.package.get("version").and_then(Value::as_str),
            "review_only":true, "review_files":files, "sha256":format!("{:x}",hash.finalize())
        });
        describe(&mut report, &tree.package, None);
        return Ok((report, tree.package));
    }
    let file_count = tree.files.len();
    let (approval, manifest, source) = approve(root, tree, middleware_entry)?;
    let mut report = json!(approval);
    report["file_count"] = json!(file_count);
    describe(&mut report, &manifest, Some((&approval.entry, source)));
    Ok((report, manifest))
}

impl Snapshot {
    // These declarations identify files for review only. Never pass them to entry().
    fn review_entries(&self) -> Result<Option<Value>> {
        let pkg = &self.package;
        let magpie = &pkg["magpie"];
        if !self.directory
            || self.has_index
            || magpie.get("middleware").is_some()
            || magpie["page"].get("service").is_some()
            || ["main", "exports", "module"]
                .iter()
                .any(|key| pkg.get(key).is_some())
        {
            return Ok(None);
        }
        let mut files = serde_json::Map::new();
        for (key, suffixes) in [
            ("agent", &[".agent.js", ".agent.mjs"][..]),
            (
                "hooks",
                &[".hooks.js", ".hooks.mjs", ".hooks.ts", ".hooks.mts"][..],
            ),
            ("gateway", &[".gateway.js", ".gateway.mjs"][..]),
        ] {
            let Some(value) = magpie.get(key) else {
                continue;
            };
            let file = value.as_str().ok_or(INVALID)?;
            let relative = file.strip_prefix("./").unwrap_or(file);
            if !relative.split('/').all(super::unpack::valid_component)
                || !suffixes.iter().any(|suffix| relative.ends_with(suffix))
                || !self.files.contains(Path::new(relative))
            {
                return Err(INVALID);
            }
            files.insert(key.into(), json!(file));
        }
        Ok((!files.is_empty()).then_some(Value::Object(files)))
    }

    fn static_page(&self) -> Option<&str> {
        let pkg = &self.package;
        let magpie = &pkg["magpie"];
        let page = &magpie["page"];
        if !self.directory
            || page.get("service").is_some()
            || magpie.get("middleware").is_some()
            || ["main", "exports", "module"]
                .iter()
                .any(|key| pkg.get(key).is_some())
            || self.has_index
        {
            return None;
        }
        let file = page["file"].as_str()?;
        // Only the exact reviewed Office tree has a native, script-free renderer.
        if pkg.get("bin").is_some() && self.page_digest(file) != super::page::OFFICE {
            return None;
        }
        let relative = file.strip_prefix("./").unwrap_or(file);
        if !relative.split('/').all(super::unpack::valid_component)
            || !relative.ends_with(".html")
            || !self.files.contains(Path::new(relative))
        {
            return None;
        }
        Some(file)
    }

    fn page_digest(&self, file: &str) -> String {
        let mut hash = self.hash.clone();
        hash_field(&mut hash, b"page_only");
        hash_field(&mut hash, file.as_bytes());
        format!("{:x}", hash.finalize())
    }
}

// Callers supply a fresh destination in a private staging directory.
pub(super) fn page_snapshot(path: &Path, copy: &Path) -> Result<(String, Value)> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(INVALID);
    }
    let parent = copy.parent().ok_or(INVALID)?;
    let stage = tempfile::tempdir_in(parent).map_err(|_| READ)?;
    let folder = stage.path().join("page");
    let (_, tree) = load_tree(path, Some(&folder))?;
    let file = tree.static_page().ok_or(INVALID)?;
    let digest = tree.page_digest(file);
    super::unpack::publish(&folder, copy)?;
    Ok((digest, tree.package))
}

fn non_empty_field(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Number(_) => true,
    }
}

fn valid_permission(token: &str) -> bool {
    let Some((scope, action)) = token.split_once(':') else {
        return false;
    };
    let valid_part = |part: &str| {
        (1..=24).contains(&part.len())
            && part.as_bytes()[0].is_ascii_lowercase()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    };
    valid_part(scope) && valid_part(action)
}

fn same_relative_path(selected: &Path, declared: &Path) -> bool {
    if declared
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return false;
    }
    fn norm(path: &Path) -> Vec<Component<'_>> {
        path.components()
            .filter(|c| !matches!(c, Component::CurDir))
            .collect()
    }
    let a = norm(selected);
    !a.is_empty() && a == norm(declared)
}

fn describe(report: &mut Value, manifest: &Value, selection: Option<(&Path, EntrySource)>) {
    let entry_source = selection.map(|(_, source)| source);
    let mut declared = BTreeSet::new();
    let mut executable_declared = BTreeSet::new();
    let mut non_executable_declared = BTreeSet::new();
    let mut permissions = BTreeSet::new();
    let mut redacted_fields = BTreeSet::new();
    let mut limitations = Vec::new();

    if manifest.is_object() {
        if !matches!(
            entry_source,
            None | Some(
                EntrySource::File | EntrySource::MagpieMiddleware | EntrySource::MagpieGateway
            )
        ) {
            declared.insert("module_entry");
            executable_declared.insert("module_entry");
        }
        if let Some(magpie) = manifest.get("magpie").filter(|v| !v.is_null()) {
            if let Some(map) = magpie.as_object() {
                if let Some(mw) = map.get("middleware").filter(|v| !v.is_null()) {
                    declared.insert("middleware");
                    let matches_entry = mw.as_str().is_some_and(|s| {
                        selection.is_some_and(|(entry, _)| same_relative_path(entry, Path::new(s)))
                    });
                    if matches_entry {
                        executable_declared.insert("middleware");
                        if entry_source == Some(EntrySource::MagpieMiddleware) {
                            limitations.push("Selected entry comes from magpie.middleware; usable with plugin host check-middleware and explicit serve --middleware bindings, not plugin host mcp or serve.");
                        }
                    } else {
                        non_executable_declared.insert("middleware");
                        limitations.push("Declares magpie.middleware separately from the selected entry; use --middleware-entry on both inspect and trust to select the package middleware.");
                    }
                }
                if map.get("agent").is_some_and(non_empty_field) {
                    declared.insert("agent");
                    non_executable_declared.insert("agent");
                    limitations.push("Declares magpie.agent; agent integrations are not executed by magpie-rust plugin host.");
                }
                if map.get("hooks").is_some_and(non_empty_field) {
                    declared.insert("hooks");
                    non_executable_declared.insert("hooks");
                    limitations.push("Declares magpie.hooks; lifecycle hooks are not executed by magpie-rust plugin host.");
                }
                if let Some(page) = map.get("page").filter(|v| non_empty_field(v)) {
                    declared.insert("page");
                    non_executable_declared.insert("page");
                    if page.get("service").is_some_and(non_empty_field) {
                        declared.insert("page_service");
                        non_executable_declared.insert("page_service");
                        redacted_fields.insert("magpie.page.service");
                        limitations.push("Declares magpie.page with a page service; plugin UI pages and page services are not hosted by magpie-rust plugin host.");
                    } else {
                        limitations.push("Declares magpie.page. Only page-only packages support offline snapshots. No live UI service is started.");
                    }
                }
                if map.get("panels").is_some_and(non_empty_field) {
                    declared.insert("panels");
                    non_executable_declared.insert("panels");
                    limitations.push("Declares magpie.panels; embedded UI panels are not hosted by magpie-rust plugin host.");
                }
                if map.get("actions").is_some_and(non_empty_field) {
                    declared.insert("actions");
                    non_executable_declared.insert("actions");
                    limitations.push("Declares magpie.actions; UI menu actions are not hosted by magpie-rust plugin host.");
                }
                if map.get("gateway").is_some_and(non_empty_field) {
                    declared.insert("gateway");
                    if entry_source == Some(EntrySource::MagpieGateway) {
                        executable_declared.insert("gateway");
                        limitations.push(GATEWAY_SELECTED);
                    } else {
                        non_executable_declared.insert("gateway");
                        limitations.push("Declares magpie.gateway; custom gateway extension points are not executed by magpie-rust plugin host. Without magpie.middleware, use --middleware-entry on inspect and trust to check its strategies offline.");
                    }
                }
                if let Some(perms) = map.get("permissions").filter(|v| !v.is_null()) {
                    let empty_list = perms.as_array().is_some_and(Vec::is_empty);
                    if !empty_list {
                        declared.insert("permissions");
                        non_executable_declared.insert("permissions");
                        if let Some(items) = perms.as_array() {
                            let mut saw_redacted = false;
                            for item in items {
                                if let Some(token) = item.as_str().filter(|s| valid_permission(s)) {
                                    if permissions.len() < MAX_PERMISSIONS {
                                        permissions.insert(token.to_owned());
                                    } else {
                                        saw_redacted = true;
                                    }
                                } else {
                                    saw_redacted = true;
                                }
                            }
                            if saw_redacted {
                                redacted_fields.insert("magpie.permissions");
                            }
                        } else {
                            redacted_fields.insert("magpie.permissions");
                        }
                        limitations.push("Declares magpie.permissions; no permissions are granted automatically. Only skills:read can be enabled with plugin host skills import.");
                    }
                }
                if let Some(providers) = map.get("providers").filter(|v| non_empty_field(v)) {
                    declared.insert("providers");
                    non_executable_declared.insert("providers");
                    redacted_fields.insert("magpie.providers");
                    let risk_flagged = providers.as_object().is_some_and(|entries| {
                        entries
                            .values()
                            .any(|entry| entry.get("risk") == Some(&Value::Bool(true)))
                    });
                    if risk_flagged {
                        limitations.push("Declares magpie.providers metadata (including risk-flagged entries); provider metadata is informational only and must be reviewed before running plugin host serve.");
                    } else {
                        limitations.push("Declares magpie.providers metadata; provider metadata is informational only and is not auto-registered by magpie-rust plugin host.");
                    }
                }
                if map.get("options").is_some_and(|v| !v.is_null()) {
                    declared.insert("options");
                    non_executable_declared.insert("options");
                    redacted_fields.insert("magpie.options");
                    limitations.push("Declares magpie.options; option values are redacted and not auto-loaded by magpie-rust plugin host.");
                }
                let mut saw_config = false;
                for (key, field) in [
                    ("config", "magpie.config"),
                    ("settings", "magpie.settings"),
                    ("defaults", "magpie.defaults"),
                ] {
                    if map.get(key).is_some_and(|v| !v.is_null()) {
                        saw_config = true;
                        redacted_fields.insert(field);
                    }
                }
                if saw_config {
                    declared.insert("config");
                    non_executable_declared.insert("config");
                }
                if map.contains_key("maxConcurrency") {
                    declared.insert("max_concurrency");
                    non_executable_declared.insert("max_concurrency");
                    redacted_fields.insert("magpie.maxConcurrency");
                    limitations.push("plugin host serve enforces magpie.maxConcurrency (integer 1–1000) per host across model discovery and generation, including streams. Larger integers are capped at 1000. Invalid values are ignored.");
                }
                let has_unknown = map.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "agent"
                            | "hooks"
                            | "page"
                            | "panels"
                            | "actions"
                            | "gateway"
                            | "middleware"
                            | "permissions"
                            | "providers"
                            | "options"
                            | "config"
                            | "settings"
                            | "defaults"
                            | "maxConcurrency"
                            | "icon"
                            | "name"
                            | "summary"
                    )
                });
                if has_unknown {
                    declared.insert("unknown_magpie_fields");
                    non_executable_declared.insert("unknown_magpie_fields");
                    redacted_fields.insert("magpie.*");
                    limitations.push("Manifest declares unrecognized magpie fields that are not executed or interpreted by magpie-rust plugin host.");
                }
            } else {
                declared.insert("invalid_magpie");
                non_executable_declared.insert("invalid_magpie");
                redacted_fields.insert("magpie");
                limitations.push("Manifest field magpie is not a JSON object and is ignored.");
            }
        }
        if manifest.get("config").is_some_and(|v| !v.is_null()) {
            declared.insert("config");
            non_executable_declared.insert("config");
            redacted_fields.insert("config");
        }
        if declared.contains("config") {
            limitations.push("Declares package/plugin configuration metadata; config values are redacted and not auto-applied by magpie-rust plugin host.");
        }
        if [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "bundledDependencies",
            "bundleDependencies",
        ]
        .iter()
        .any(|field| manifest.get(*field).is_some_and(non_empty_field))
        {
            declared.insert("dependencies");
            non_executable_declared.insert("dependencies");
            limitations.push("Declares package dependencies; Bun runs with --no-install, so runtime dependencies must be self-contained in the reviewed package.");
        }
        if manifest.get("scripts").is_some_and(non_empty_field) {
            declared.insert("scripts");
            non_executable_declared.insert("scripts");
            limitations.push("Declares package scripts; magpie-rust unpack and plugin host never run npm lifecycle scripts.");
        }
        if manifest.get("bin").is_some_and(non_empty_field) {
            declared.insert("bin");
            non_executable_declared.insert("bin");
            limitations.push("Declares package bin commands; magpie-rust plugin host does not install or execute package binaries.");
        }
    }

    let obj = report
        .as_object_mut()
        .expect("Approval serializes as object");
    obj.insert(
        "manifest".into(),
        json!({
            "present": manifest.is_object(),
            "executable": {
                "entry_source": entry_source.map(EntrySource::as_str),
                "hosts": entry_source.map_or(&[][..], EntrySource::hosts),
            },
            "declared": declared,
            "executable_declared": executable_declared,
            "non_executable_declared": non_executable_declared,
            "permissions": permissions,
            "redacted_fields": redacted_fields,
        }),
    );
    obj.insert("limitations".into(), json!(limitations));
}

fn load_tree(path: &Path, copy: Option<&Path>) -> Result<(PathBuf, Snapshot)> {
    let path = selected_absolute_path(path)?;
    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    let source = open_selected(&path)?;
    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    let meta = source.metadata().map_err(|_| READ)?;
    #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
    reject_selected_links(&path)?;
    #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
    let meta = path.symlink_metadata().map_err(|_| READ)?;
    if meta.is_symlink() {
        return Err("select the real plugin path, not a symlink");
    }
    let canonical = path.canonicalize().map_err(|_| READ)?;
    let mut tree = Snapshot {
        directory: meta.is_dir(),
        ..Snapshot::default()
    };
    let relative = if meta.is_dir() {
        Path::new("")
    } else {
        let file = path.file_name().ok_or(INVALID)?;
        if let Some(dir) = copy {
            fs::create_dir(dir).map_err(|_| READ)?;
        }
        Path::new(file)
    };
    tree.visit(
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        &path,
        relative,
        copy,
        0,
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        source,
    )?;
    Ok((canonical, tree))
}

fn executable(entry: &Path) -> bool {
    matches!(
        entry.extension().and_then(|s| s.to_str()),
        Some("js" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")
    )
}

fn approve(
    path: PathBuf,
    mut tree: Snapshot,
    middleware_entry: bool,
) -> Result<(Approval, Value, EntrySource)> {
    if tree.static_page().is_some() {
        return Err("page-only packages cannot be approved for Bun execution");
    }
    let (entry, entry_source) = if tree.directory {
        entry(&tree.files, &tree.package, middleware_entry)?
    } else {
        if middleware_entry {
            return Err(INVALID);
        }
        (
            PathBuf::from(path.file_name().ok_or(INVALID)?),
            EntrySource::File,
        )
    };
    if !executable(&entry) {
        return Err(INVALID);
    }
    hash_field(&mut tree.hash, entry.to_str().ok_or(INVALID)?.as_bytes());
    let approval = Approval {
        middleware_entry,
        strategies_only: entry_source == EntrySource::MagpieGateway,
        path,
        entry,
        package: tree.package["name"].as_str().map(String::from),
        version: tree.package["version"].as_str().map(String::from),
        sha256: format!("{:x}", tree.hash.finalize()),
    };
    Ok((approval, tree.package, entry_source))
}

#[cfg(test)]
#[path = "source_page_tests.rs"]
mod page_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn write_pkg(dir: &Path, manifest: Value, files: &[(&str, &str)]) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        for (rel, body) in files {
            let full = dir.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, body).unwrap();
        }
    }

    #[test]
    fn package_entry_normalizes_paths_before_selection_and_approval() {
        for (manifest, source) in [
            (
                json!({"exports":{"./server":{"import":" ./dist/plugin.js "}},"main":"./index.js"}),
                "exports./server",
            ),
            (json!({"main":" ./dist/plugin.js "}), "main"),
            (
                json!({"exports":{".":{"default":" ./dist/plugin.js "}}}),
                "exports.",
            ),
            (json!({"exports":" ./dist/plugin.js "}), "exports"),
            (
                json!({"exports":{"import":"./dist/plugin.js","default":"./index.js"}}),
                "exports",
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            write_pkg(
                tmp.path(),
                manifest,
                &[("dist/plugin.js", "export default {}"), ("index.js", "")],
            );
            let report = inspect_report(tmp.path(), false).unwrap();
            assert_eq!(report["entry"], "./dist/plugin.js");
            assert_eq!(report["manifest"]["executable"]["entry_source"], source);
            let approval = inspect(tmp.path(), None).unwrap();
            assert_eq!(report["sha256"], approval.sha256);
            approval.check(None).unwrap();
        }
    }

    #[test]
    fn bin_only_package_suggests_mcp_without_selecting_the_command() {
        let tmp = tempfile::tempdir().unwrap();
        write_pkg(
            tmp.path(),
            json!({"bin":{"demo":"./cli.js"}}),
            &[("cli.js", "")],
        );
        let error = inspect_report(tmp.path(), false).unwrap_err();
        assert!(error.contains("mcp add") && !error.contains("cli.js"));
        assert!(inspect(tmp.path(), None).is_err());
    }

    #[test]
    fn manifest_distinguishes_executable_vs_declared_and_redacts_user_values() {
        let tmp = tempfile::tempdir().unwrap();
        let pkg_dir = tmp.path().join("hybrid");
        let manifest = json!({
            "name": "@synthetic/hybrid-plugin",
            "version": "1.2.3",
            "main": "./index.mjs",
            "scripts": { "postinstall": "echo SYNTH_SCRIPT_VAL" },
            "dependencies": { "fake-dep": "1.0.0" },
            "bin": { "fake-cli": "./cli.js" },
            "config": { "token": "SYNTH_TOP_CONFIG_SECRET" },
            "magpie": {
                "name": "SYNTH_DISPLAY_NAME",
                "icon": "data:image/svg+xml;base64,SYNTH_ICON_SECRET",
                "summary": { "en": "SYNTH_SUMMARY_SECRET" },
                "middleware": "./mw.js",
                "agent": "./agent.js",
                "hooks": "./hooks.mjs",
                "page": {
                    "title": "SYNTH_PAGE_TITLE",
                    "file": "page/index.html",
                    "service": { "port": 3999, "token": "SYNTH_SERVICE_SECRET" }
                },
                "panels": [{ "slot": "agents", "file": "page/panel.html", "title": "SYNTH_PANEL_TITLE" }],
                "actions": [{ "id": "act", "menu": "agent", "title": "SYNTH_ACTION_TITLE" }],
                "gateway": "./gw.js",
                "permissions": ["usage:day", "skills:read", "sk-SYNTH_PERM_SECRET", 42],
                "providers": {
                    "demo": { "risk": true, "endpoint": "https://SYNTH_PROVIDER_SECRET.local" }
                },
                "options": {
                    "apiKey": "sk-SYNTH_OPT_SECRET",
                    "endpoint": "https://SYNTH_OPT_URL.local",
                    "nested": { "secret": "SYNTH_OPT_NESTED" }
                },
                "config": { "k": "SYNTH_MAGPIE_CONFIG_SECRET" },
                "settings": { "s": "SYNTH_MAGPIE_SETTINGS_SECRET" },
                "defaults": { "d": "SYNTH_MAGPIE_DEFAULTS_SECRET" },
                "maxConcurrency": 8,
                "SYNTH_UNKNOWN_KEY": "SYNTH_UNKNOWN_VAL"
            }
        });
        write_pkg(
            &pkg_dir,
            manifest,
            &[
                ("index.mjs", "export default {}"),
                ("mw.js", "export default {}"),
            ],
        );

        let report = inspect_report(&pkg_dir, false).unwrap();
        let approval = inspect(&pkg_dir, None).unwrap();
        assert_eq!(report["sha256"], approval.sha256);
        assert_eq!(report["entry"], "./index.mjs");
        assert_eq!(report["package"], "@synthetic/hybrid-plugin");
        assert_eq!(report["version"], "1.2.3");

        let m = &report["manifest"];
        assert_eq!(m["present"], true);
        assert_eq!(m["executable"]["entry_source"], "main");
        assert_eq!(
            m["executable"]["hosts"],
            json!(["mcp", "provider", "middleware"])
        );
        assert_eq!(m["executable_declared"], json!(["module_entry"]));
        for cap in [
            "actions",
            "agent",
            "bin",
            "config",
            "dependencies",
            "gateway",
            "hooks",
            "max_concurrency",
            "middleware",
            "options",
            "page",
            "page_service",
            "panels",
            "permissions",
            "providers",
            "scripts",
            "unknown_magpie_fields",
        ] {
            assert!(
                m["non_executable_declared"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(cap)),
                "missing non_executable_declared capability {cap}: {m}"
            );
        }
        assert_eq!(m["permissions"], json!(["skills:read", "usage:day"]));
        for field in [
            "config",
            "magpie.*",
            "magpie.config",
            "magpie.defaults",
            "magpie.maxConcurrency",
            "magpie.options",
            "magpie.page.service",
            "magpie.permissions",
            "magpie.providers",
            "magpie.settings",
        ] {
            assert!(
                m["redacted_fields"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(field)),
                "missing redacted_fields entry {field}: {m}"
            );
        }

        let serialized = report.to_string();
        for secret in [
            "SYNTH_SCRIPT_VAL",
            "SYNTH_TOP_CONFIG_SECRET",
            "SYNTH_DISPLAY_NAME",
            "SYNTH_ICON_SECRET",
            "SYNTH_SUMMARY_SECRET",
            "SYNTH_PAGE_TITLE",
            "SYNTH_SERVICE_SECRET",
            "SYNTH_PANEL_TITLE",
            "SYNTH_ACTION_TITLE",
            "SYNTH_PERM_SECRET",
            "SYNTH_PROVIDER_SECRET",
            "SYNTH_OPT_SECRET",
            "SYNTH_OPT_URL",
            "SYNTH_OPT_NESTED",
            "SYNTH_MAGPIE_CONFIG_SECRET",
            "SYNTH_MAGPIE_SETTINGS_SECRET",
            "SYNTH_MAGPIE_DEFAULTS_SECRET",
            "SYNTH_UNKNOWN_KEY",
            "SYNTH_UNKNOWN_VAL",
        ] {
            assert!(
                !serialized.contains(secret),
                "leaked synthetic secret {secret} in report: {serialized}"
            );
        }

        let lims = report["limitations"].as_array().unwrap();
        assert!(
            lims.iter()
                .any(|l| l.as_str().unwrap().contains("magpie.middleware separately"))
        );
        assert!(
            lims.iter()
                .any(|l| l.as_str().unwrap().contains("risk-flagged"))
        );
        assert!(
            lims.iter()
                .any(|l| l.as_str().unwrap().contains("magpie.options"))
        );
        assert!(
            lims.iter()
                .any(|l| l.as_str().unwrap().contains("magpie.agent"))
        );
        assert!(
            lims.iter()
                .any(|l| l.as_str().unwrap().contains("magpie.hooks"))
        );
        assert!(lims.iter().any(|l| {
            l.as_str()
                .unwrap()
                .contains("magpie.page with a page service")
        }));
    }

    #[test]
    fn middleware_fallback_and_same_path_distinction() {
        let tmp = tempfile::tempdir().unwrap();
        let mw_only = tmp.path().join("mw-only");
        write_pkg(
            &mw_only,
            json!({
                "name": "@synthetic/mw",
                "version": "0.1.0",
                "magpie": {
                    "middleware": "./filter.middleware.js",
                    "options": { "mode": "SYNTH_PRIVATE_MODE" }
                }
            }),
            &[("filter.middleware.js", "export function onRequest() {}")],
        );
        let report = inspect_report(&mw_only, false).unwrap();
        assert_eq!(report["entry"], "./filter.middleware.js");
        assert_eq!(
            report["manifest"]["executable"]["entry_source"],
            "magpie.middleware"
        );
        assert_eq!(
            report["manifest"]["executable"]["hosts"],
            json!(["middleware"])
        );
        assert_eq!(
            report["manifest"]["executable_declared"],
            json!(["middleware"])
        );
        assert_eq!(
            report["manifest"]["non_executable_declared"],
            json!(["options"])
        );
        assert!(!report.to_string().contains("SYNTH_PRIVATE_MODE"));
        assert!(
            report["limitations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l.as_str().unwrap().contains("not plugin host mcp or serve"))
        );

        let same_entry = tmp.path().join("same-entry");
        write_pkg(
            &same_entry,
            json!({
                "name": "@synthetic/same",
                "version": "0.1.0",
                "main": "./mw.js",
                "magpie": { "middleware": "mw.js" }
            }),
            &[("mw.js", "export default {}")],
        );
        let same_report = inspect_report(&same_entry, false).unwrap();
        assert_eq!(
            same_report["manifest"]["executable"]["entry_source"],
            "main"
        );
        assert_eq!(
            same_report["manifest"]["executable_declared"],
            json!(["middleware", "module_entry"])
        );
        assert_eq!(
            same_report["manifest"]["non_executable_declared"],
            json!([])
        );
        assert_eq!(same_report["limitations"], json!([]));
    }

    #[test]
    fn clean_package_empty_permissions_invalid_magpie_and_single_file() {
        let tmp = tempfile::tempdir().unwrap();
        let clean = tmp.path().join("clean");
        write_pkg(
            &clean,
            json!({
                "name": "@synthetic/clean",
                "version": "0.1.0",
                "main": "./index.mjs",
                "magpie": { "permissions": [], "icon": "data:image/svg+xml;base64,SYNTH_ICON" }
            }),
            &[("index.mjs", "export default {}")],
        );
        let report = inspect_report(&clean, false).unwrap();
        assert_eq!(report["manifest"]["declared"], json!(["module_entry"]));
        assert_eq!(report["manifest"]["non_executable_declared"], json!([]));
        assert_eq!(report["manifest"]["permissions"], json!([]));
        assert_eq!(report["limitations"], json!([]));
        assert!(!report.to_string().contains("SYNTH_ICON"));

        let bad_magpie = tmp.path().join("bad-magpie");
        write_pkg(
            &bad_magpie,
            json!({
                "name": "@synthetic/bad",
                "version": "0.1.0",
                "main": "./index.mjs",
                "magpie": "SYNTH_RAW_MAGPIE"
            }),
            &[("index.mjs", "export default {}")],
        );
        let bad_report = inspect_report(&bad_magpie, false).unwrap();
        assert_eq!(
            bad_report["manifest"]["non_executable_declared"],
            json!(["invalid_magpie"])
        );
        assert_eq!(bad_report["manifest"]["redacted_fields"], json!(["magpie"]));
        assert!(!bad_report.to_string().contains("SYNTH_RAW_MAGPIE"));

        let single = tmp.path().join("single.mjs");
        fs::write(&single, "export default {}").unwrap();
        let single_report = inspect_report(&single, false).unwrap();
        assert_eq!(single_report["manifest"]["present"], false);
        assert_eq!(
            single_report["manifest"]["executable"]["entry_source"],
            "file"
        );
        assert_eq!(single_report["limitations"], json!([]));

        // Approval JSON remains strictly 5 legacy fields.
        let approval = inspect(&clean, None).unwrap();
        let approval_json = json!(approval);
        let keys: BTreeSet<&str> = approval_json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            BTreeSet::from(["entry", "package", "path", "sha256", "version"])
        );
    }
}
