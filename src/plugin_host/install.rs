//! Acquire the original community tarball without executing any package code.
use super::{Result, source, state_path, unpack};
use reqwest::{Client, Url};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path, time::Duration};
const DIST: &str = "https://raw.githubusercontent.com/magpie-community/plugins/dist";
const INDEX_LIMIT: usize = 32 * 1024 * 1024;
const INVALID: &str = "expected an npm package name with optional exact version or latest, or an explicit local path (./package)";
const BAD_INDEX: &str = "invalid plugin catalog entry";
const TRANSPORT: &str = "cannot download plugin metadata or archive";

const PAGE_SERVICE_UNSUPPORTED: &str =
    "The bundled page service is unsupported. Approval applies only to the selected module entry.";

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Unpacked,
    LocalReview,
    Preview,
    Installed,
}

// This is the review-only source digest produced from the exact 0.1.0 archive.
// Keep the native routing hint gated by both package identity and this digest.
const RESERVE_PACKAGE: &str = "@magpie-community/middleware-reserve";
const RESERVE_VERSION: &str = "0.1.0";
const RESERVE_REVIEW_DIGEST: &str =
    "d557dbd548fd22ac7eeb994cd319eb36bfbbaa15907d2d0d58462a5f93a60bda";
const RESERVE_NEXT: &str = concat!(
    "Package JavaScript stays review-only. Replace the example models with configured targets. ",
    "At 80% of a local budget, prefer another target: ",
    "magpie-rust group add work --models team/alpha,backup/beta --strategy reserve/ceiling --ceiling 80\n",
    "  Prefer subscriptions: magpie-rust group add preferred --models team/alpha,backup/beta --strategy reserve/accounts-first\n",
    "  Select group/work or group/preferred. Native strategies use local usage and configured token budgets, ",
    "never run the package JavaScript or query remote balances. API fallback may incur charges."
);

fn reserve_native_hint(report: &Value) -> Option<&'static str> {
    (report["package"] == RESERVE_PACKAGE
        && report["version"] == RESERVE_VERSION
        && report["sha256"] == RESERVE_REVIEW_DIGEST
        && report["review_only"] == true)
        .then_some(RESERVE_NEXT)
}

#[derive(Deserialize)]
struct Index {
    version: u32,
    packages: HashMap<String, Package>,
}
#[derive(Deserialize)]
struct Package {
    latest: String,
    versions: HashMap<String, Release>,
}
#[derive(Deserialize)]
struct Release {
    file: String,
    integrity: String,
}
#[derive(Deserialize)]
struct Npm {
    name: String,
    version: String,
    dist: NpmDist,
}
#[derive(Deserialize)]
struct NpmDist {
    tarball: String,
    integrity: String,
}

fn component(s: &str) -> bool {
    !s.is_empty()
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
}
fn version_ok(v: &str) -> bool {
    let core = v.split(['-', '+']).next().unwrap_or("");
    v.len() <= 96
        && core.split('.').count() == 3
        && core
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
}
fn spec(input: &str) -> Result<(&str, &str)> {
    let (name, v) = input
        .rsplit_once('@')
        .filter(|(name, _)| !name.is_empty())
        .unwrap_or((input, "latest"));
    let ok = match name.strip_prefix('@') {
        Some(rest) => rest
            .split_once('/')
            .is_some_and(|(a, b)| component(a) && component(b)),
        None => component(name),
    };
    if !ok || name.len() > 214 || !(v == "latest" || version_ok(v)) {
        return Err(INVALID);
    }
    Ok((name, v))
}
async fn fetch(client: &Client, url: &str, max: usize) -> Result<Vec<u8>> {
    let mut r = client.get(url).send().await.map_err(|_| TRANSPORT)?;
    if r.status().as_u16() == 404 {
        return Err("plugin package or version not found");
    }
    if r.status() != 200 {
        return Err(TRANSPORT);
    }
    let mut data = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|_| TRANSPORT)? {
        if data.len().saturating_add(chunk.len()) > max {
            return Err("plugin download exceeds size limit");
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}
#[cfg(test)]
fn community(bytes: &[u8], name: &str, v: &str) -> Result<(String, String, String)> {
    let index: Index = serde_json::from_slice(bytes).map_err(|_| BAD_INDEX)?;
    resolve(&index, name, v)
}
fn resolve(index: &Index, name: &str, v: &str) -> Result<(String, String, String)> {
    if index.version != 1 {
        return Err(BAD_INDEX);
    }
    let pkg = index
        .packages
        .get(name)
        .ok_or("unknown Magpie community package")?;
    let version = if v == "latest" {
        pkg.latest.clone()
    } else {
        v.to_owned()
    };
    let release = pkg
        .versions
        .get(&version)
        .ok_or("unknown Magpie community version")?;
    let f = release
        .file
        .strip_prefix("tgz/")
        .and_then(|v| v.strip_suffix(".tgz"))
        .ok_or(BAD_INDEX)?;
    if !version_ok(&version)
        || f.is_empty()
        || !f
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(BAD_INDEX);
    }
    Ok((version, release.file.clone(), release.integrity.clone()))
}
fn npm(bytes: &[u8], name: &str, v: &str) -> Result<(String, String, String)> {
    let meta: Npm = serde_json::from_slice(bytes).map_err(|_| BAD_INDEX)?;
    let url = Url::parse(&meta.dist.tarball).map_err(|_| BAD_INDEX)?;
    if meta.name != name
        || !version_ok(&meta.version)
        || (v != "latest" && meta.version != v)
        || url.origin().ascii_serialization() != "https://registry.npmjs.org"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().starts_with(&format!("/{name}/-/"))
        || !url.path().ends_with(".tgz")
    {
        return Err(BAD_INDEX);
    }
    Ok((meta.version, url.to_string(), meta.dist.integrity))
}

// Registry lookup must not depend on the contents of the current project.
fn explicit_local(path: &Path) -> bool {
    use std::path::Component;
    path.is_absolute()
        || matches!(
            path.components().next(),
            Some(Component::CurDir | Component::ParentDir)
        )
}

pub(in crate::plugin) async fn run(input: &str, pin: Option<&str>, dry: bool) -> Result<Value> {
    acquire(input, pin, dry, &mut None).await
}

async fn acquire(
    input: &str,
    pin: Option<&str>,
    dry: bool,
    index: &mut Option<Result<Index>>,
) -> Result<Value> {
    let path = Path::new(input);
    if explicit_local(path) {
        if pin.is_some() {
            return Err(
                "--integrity is only for registry packages; use plugin host unpack for local tarballs",
            );
        }
        let report = source::inspect_report(path, false)?;
        let (compatibility, next) = guidance(&report, Stage::LocalReview);
        return Ok(
            json!({"action":"local_review","executed":false,"source":report,"next":next,"compatibility":compatibility}),
        );
    }
    let (name, version) = spec(input)?;
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("magpie-rust/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| TRANSPORT)?;
    let is_community = name.starts_with("@magpie-community/");
    #[cfg(test)]
    let test_dist = std::env::var("MAGPIE_TEST_PAGE_DIST").ok();
    #[cfg(test)]
    let dist = match test_dist.as_deref() {
        Some(base) if is_community => {
            let port = base.strip_prefix("http://127.0.0.1:").ok_or(BAD_INDEX)?;
            if port.parse::<u16>().is_err() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return Err(BAD_INDEX);
            }
            base
        }
        Some(_) => return Err(BAD_INDEX),
        None => DIST,
    };
    #[cfg(not(test))]
    let dist = DIST;
    let (version, url, integrity) = if is_community {
        if index.is_none() {
            *index = Some(
                fetch(&client, &format!("{dist}/index.json"), INDEX_LIMIT)
                    .await
                    .and_then(|raw| serde_json::from_slice(&raw).map_err(|_| BAD_INDEX)),
            );
        }
        let (version, file, integrity) = resolve(
            index.as_ref().ok_or(BAD_INDEX)?.as_ref().map_err(|e| *e)?,
            name,
            version,
        )?;
        (version, format!("{dist}/{file}"), integrity)
    } else {
        npm(
            &fetch(
                &client,
                &format!("https://registry.npmjs.org/{name}/{version}"),
                super::super::LIMIT,
            )
            .await?,
            name,
            version,
        )?
    };
    if pin.is_some_and(|p| p != integrity) {
        return Err("plugin integrity pin differs from catalog");
    }
    let bytes = fetch(&client, &url, source::LIMIT).await?;
    install_bytes(
        &state_path()?.with_file_name("plugin-packages"),
        name,
        &version,
        &integrity,
        bytes,
        dry,
        is_community,
    )
}

fn install_bytes(
    store: &Path,
    name: &str,
    version: &str,
    integrity: &str,
    bytes: Vec<u8>,
    dry: bool,
    is_community: bool,
) -> Result<Value> {
    let tmp = tempfile::tempdir().map_err(|_| "cannot stage archive")?;
    let archive = tmp.path().join("plugin.tgz");
    fs::write(&archive, bytes).map_err(|_| "cannot stage archive")?;

    let stage = if dry {
        tempfile::tempdir()
    } else {
        fs::create_dir_all(store).map_err(|_| "cannot create plugin package directory")?;
        if !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("expected a real plugin package directory");
        }
        tempfile::tempdir_in(store)
    }
    .map_err(|_| "cannot stage plugin package")?;
    let folder = stage.path().join("package");
    let mut result = unpack::run(&archive, integrity, &folder)?;
    let source = &mut result["source"];
    if source["package"] != name || source["version"] != version {
        return Err("archive name or version differs from catalog");
    }
    let dest = store.join(source["sha256"].as_str().ok_or(BAD_INDEX)?);
    if !dry && unpack::publish(&folder, &dest).is_err() {
        let existing = source::inspect_report(&dest, false)?;
        if existing["sha256"] != source["sha256"] {
            return Err("installed package differs from the reviewed archive");
        }
    }
    source["path"] = json!(dest);
    result["action"] = json!(if dry {
        "preview"
    } else {
        "installed_for_review"
    });
    result["registry"] = json!(if is_community {
        "magpie-community"
    } else {
        "npm"
    });
    let (compatibility, next) = guidance(
        &result["source"],
        if dry {
            Stage::Preview
        } else {
            Stage::Installed
        },
    );
    result["compatibility"] = compatibility;
    result["next"] = json!(next);
    Ok(result)
}

fn snapshot_next(report: &Value, status: &str, stage: Stage) -> String {
    let digest = report["sha256"].as_str().unwrap_or("REVIEWED_DIGEST");
    if !matches!(stage, Stage::Installed) {
        let state = match stage {
            Stage::Unpacked => "Unpacking only prepares files for review.",
            Stage::LocalReview => "Reviewing a local path leaves it uninstalled.",
            _ => "A dry run leaves the package uninstalled.",
        };
        return match (report["package"].as_str(), report["version"].as_str()) {
            (Some(name), Some(version))
                if spec(name) == Ok((name, "latest")) && version_ok(version) =>
            {
                format!(
                    "{state} Export requires a registry installation. After reviewing the source, run magpie-rust plugin add {name}@{version} --json and verify that source.sha256 matches {digest} before exporting."
                )
            }
            _ => format!(
                "{state} Export requires a matching package installed by exact registry name and version. This source does not supply a usable registry identity."
            ),
        };
    }
    if status == "skill_snapshot" {
        return "Review the installed digest, then pipe one session to magpie-rust plugin host skill-usage --agent codex --output skills.html < session.jsonl (or use --agent claude). The offline HTML includes skill names and daily counts.".into();
    }
    if report["sha256"] == super::page::OFFICE
        || report["manifest"]["permissions"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v == "usage:day"))
    {
        return format!(
            "Review the installed digest. Only if you explicitly agree to share local daily usage totals with this offline snapshot, run magpie-rust plugin host page --sha256 {digest} --output FILE.html --allow-usage-day."
        );
    }
    format!(
        "Review the installed digest and assets, then run magpie-rust plugin host page --sha256 {digest} --output FILE.html."
    )
}

pub(super) fn guidance(report: &Value, stage: Stage) -> (Value, String) {
    let adapter = super::agent::install_hint(report);
    let (status, mut hint) = assessment(report, stage, adapter.as_deref());
    let mut next = match status {
        "offline_page" | "skill_snapshot" | "unsupported_page" => hint.clone(),
        _ => match stage {
            Stage::Preview => "Preview only. Run without --dry-run to install.".into(),
            Stage::LocalReview if adapter.is_some() =>
                "This matches a reviewed agent adapter. Install the exact community package by name before using agent preview.".into(),
            Stage::Installed if adapter.is_some() => adapter.unwrap_or_default(),
            _ if report["review_only"] == true => hint.clone(),
            Stage::Unpacked => "Review every file, import and dependency. Run plugin host inspect on source.path and compare the digest. To approve or update, use plugin host trust --name NAME PATH --sha256 REVIEWED_DIGEST, then enable explicitly.".into(),
            Stage::LocalReview => "Review this path, then use plugin host trust and enable.".into(),
            Stage::Installed => "Review source.path and all imports. Use plugin host trust --name NAME --sha256 DIGEST, then plugin host enable --name NAME. No scripts or dependencies were installed.".into(),
        },
    };
    if report["manifest"]["declared"]
        .as_array()
        .is_some_and(|entries| entries.iter().any(|entry| entry == "page_service"))
    {
        next = format!("{PAGE_SERVICE_UNSUPPORTED} {next}");
        hint = format!("{PAGE_SERVICE_UNSUPPORTED} {hint}");
    }
    (json!({"status":status,"hint":hint}), next)
}

// Static inspection only. A module entry is not evidence of a working hook.
fn assessment(report: &Value, stage: Stage, adapter: Option<&str>) -> (&'static str, String) {
    if let Some(hint) = adapter {
        return if super::agent::supported_here(report) {
            (
                "adapter",
                format!("Install this exact community version first. {hint}"),
            )
        } else {
            ("platform_mismatch", hint.into())
        };
    }
    if report["sha256"] == super::page::usage::DIGEST
        && report["package"] == "@magpie-community/page-skill-usage"
        && report["version"] == "0.3.1"
    {
        return (
            "skill_snapshot",
            snapshot_next(report, "skill_snapshot", stage),
        );
    }
    if let Some(hint) = reserve_native_hint(report) {
        return ("native_strategies", hint.into());
    }
    if report["review_only"] == true {
        let status = if report["sha256"] == super::mail_watch::DIGEST {
            "mail_preview"
        } else {
            "review_only"
        };
        return (status, source::review_next(report).into());
    }
    if report["page_only"] == true {
        if let Some(reason) = report["page_preview_error"].as_str() {
            return ("unsupported_page", reason.into());
        }
        return ("offline_page", snapshot_next(report, "offline_page", stage));
    }
    if report["manifest"]["executable"]["entry_source"] == "magpie.middleware" {
        return ("middleware_entry","After review and approval use plugin host check-middleware. This entry does not expose MCP tools.".into());
    }
    ("bun_entry","Review the source and imports first. Check Bun with magpie-rust plugin host bun. An entry alone does not verify working tools or login.".into())
}

pub(in crate::plugin) async fn check(inputs: &[String]) -> Result<Value> {
    let mut index = None;
    let mut failed = 0;
    let mut items = Vec::new();
    for (i, input) in inputs.iter().enumerate() {
        match acquire(input, None, true, &mut index).await {
            Ok(result) => {
                let r = &result["source"];
                let status = result["compatibility"]["status"]
                    .as_str()
                    .ok_or(BAD_INDEX)?;
                let next = &result["compatibility"]["hint"];
                if matches!(
                    status,
                    "review_only" | "unsupported_page" | "platform_mismatch"
                ) {
                    failed += 1;
                }
                items.push(json!({"position":i+1,"package":r["package"],"version":r["version"],"sha256":r["sha256"],"status":status,"next":next,"limitations":r["limitations"],"manifest":r["manifest"]}));
            }
            Err(message) => {
                failed += 1;
                items.push(json!({"position":i+1,"status":"error","next":message}));
            }
        }
    }
    Ok(json!({"action":"static_check","executed":false,"failed":failed,"items":items}))
}

pub(in crate::plugin) fn display(value: &Value) {
    println!("Static checks only. No packages installed or executed.");
    for row in value["items"].as_array().into_iter().flatten() {
        let label = row["package"]
            .as_str()
            .filter(|s| spec(s).is_ok())
            .unwrap_or("input");
        let version = row["version"]
            .as_str()
            .filter(|s| version_ok(s))
            .unwrap_or("?");
        println!(
            "#{} {label}@{version}  {}\n  {}",
            row["position"],
            row["status"].as_str().unwrap_or("error"),
            row["next"].as_str().unwrap_or("")
        );
        if let Some(sha) = row["sha256"].as_str() {
            println!("  SHA-256 {sha}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use flate2::{Compression, write::GzEncoder};
    use sha2::{Digest, Sha512};

    #[test]
    #[ignore = "invoked by the loopback registry acceptance script"]
    fn page_registry_cli() {
        use clap::Parser;

        let Ok(raw) = std::env::var("MAGPIE_TEST_PAGE_ARGS") else {
            return;
        };
        assert!(std::env::var_os("MAGPIE_TEST_PAGE_DIST").is_some());
        let args: Vec<String> = serde_json::from_str(&raw).unwrap();
        let cli = crate::Cli::try_parse_from(args).unwrap();
        let crate::Command::Plugin(plugin) = cli.command else {
            panic!("expected a plugin command");
        };
        assert_eq!(
            crate::plugin::run(plugin, cli.home),
            std::process::ExitCode::SUCCESS
        );
    }

    #[test]
    fn page_guidance_uses_the_reviewed_digest_and_the_installed_exporter() {
        let office = json!({
            "package":"@magpie-community/page-agent-office","version":"0.3.23",
            "sha256":super::super::page::OFFICE,"page_only":true
        });
        let skill = json!({
            "package":"@magpie-community/page-skill-usage","version":"0.3.1",
            "sha256":super::super::page::usage::DIGEST,"manifest":{"declared":["page_service"]}
        });
        for (report, spec, command) in [
            (
                &office,
                "@magpie-community/page-agent-office@0.3.23",
                "--allow-usage-day",
            ),
            (
                &skill,
                "@magpie-community/page-skill-usage@0.3.1",
                "plugin host skill-usage",
            ),
        ] {
            for stage in [Stage::Unpacked, Stage::LocalReview, Stage::Preview] {
                let next = guidance(report, stage).1;
                assert!(next.contains(&format!("plugin add {spec} --json")));
                assert!(next.contains(report["sha256"].as_str().unwrap()));
                assert!(!next.contains(command));
            }
            let next = guidance(report, Stage::Installed).1;
            assert!(next.contains(command));
            assert!(!next.contains("plugin host trust"));
            assert!(!next.contains("plugin host enable"));
        }
        let office_next = guidance(&office, Stage::Installed).1;
        assert!(
            office_next.find("explicitly agree").unwrap()
                < office_next.find("--allow-usage-day").unwrap()
        );
        let mut unnamed = office;
        unnamed["package"] = Value::Null;
        let next = guidance(&unnamed, Stage::LocalReview).1;
        assert!(next.contains("does not supply a usable registry identity"));
        assert!(!next.contains("plugin add"));
    }

    #[test]
    fn reserve_guidance_requires_reviewed_identity() {
        let report = json!({"package":RESERVE_PACKAGE,"version":RESERVE_VERSION,"sha256":RESERVE_REVIEW_DIGEST,"review_only":true});
        assert_eq!(
            guidance(&report, Stage::LocalReview).0["status"],
            "native_strategies"
        );
        for (key, value) in [
            ("package", json!("other")),
            ("version", json!("0.1.1")),
            ("sha256", json!("changed")),
            ("review_only", json!(false)),
        ] {
            let mut changed = report.clone();
            changed[key] = value;
            assert!(reserve_native_hint(&changed).is_none());
        }
    }

    #[test]
    fn package_lookup_is_independent_of_local_names() {
        for name in ["src", "tests", "@magpie-community/tools-calc"] {
            assert!(!explicit_local(Path::new(name)));
        }
        for path in ["./src", "../tests", "./@magpie-community/tools-calc"] {
            assert!(explicit_local(Path::new(path)));
        }
    }

    #[test]
    fn registry_specs_and_catalog_are_bounded() {
        assert_eq!(
            spec("@magpie-community/tools-calc@0.1.1").unwrap(),
            ("@magpie-community/tools-calc", "0.1.1")
        );
        assert_eq!(spec("pkg").unwrap(), ("pkg", "latest"));
        for bad in [
            "",
            "@pkg",
            "@a/../name",
            "http://localhost",
            "abc@1",
            "a@v1",
            "a@../../1.2.3",
            "pkg@",
            "--help",
        ] {
            assert!(spec(bad).is_err(), "{bad}");
        }
        let index = |file: &str| {
            json!({"version":1,"packages":{"pkg":{"latest":"1.0.0","versions":{"1.0.0":{"file":file,"integrity":"value"}}}}}).to_string()
        };
        assert!(community(index("tgz/pkg-1.0.0.tgz").as_bytes(), "pkg", "latest").is_ok());
        for bad in [
            "tgz/../bad.tgz",
            "https://elsewhere/example",
            "tgz/name?x.tgz",
        ] {
            assert!(community(index(bad).as_bytes(), "pkg", "latest").is_err());
        }
        let metadata = |url: &str| {
            json!({"name":"pkg","version":"1.0.0","dist":{"integrity":"value","tarball":url}})
                .to_string()
        };
        for url in [
            "http://registry.npmjs.org/pkg/-/pkg.tgz",
            "https://elsewhere/pkg/-/pkg.tgz",
            "https://registry.npmjs.org/other/-/pkg.tgz",
        ] {
            assert!(npm(metadata(url).as_bytes(), "pkg", "latest").is_err());
        }
    }

    #[test]
    fn verified_review_is_repeatable_and_never_overwrites_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join("store");
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (name, contents) in [
            (
                "package/package.json",
                r#"{"name":"pkg","version":"1.0.0","scripts":{"install":"exit 1"}}"#,
            ),
            ("package/index.js", "throw Error('must not run')"),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, contents.as_bytes())
                .unwrap();
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let digest = format!("sha512-{}", STANDARD.encode(Sha512::digest(&bytes)));
        let install = |name: &str, dry| {
            install_bytes(&store, name, "1.0.0", &digest, bytes.clone(), dry, true)
        };
        let plan = install("pkg", true).unwrap();
        assert!(!store.exists());
        assert!(install("other", false).is_err());
        assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
        let installed = install("pkg", false).unwrap();
        assert_eq!(plan["source"], installed["source"]);
        assert_eq!(installed, install("pkg", false).unwrap());
        let file = Path::new(installed["source"]["path"].as_str().unwrap()).join("index.js");
        fs::write(&file, "changed").unwrap();
        assert!(install("pkg", false).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "changed");
    }
}
