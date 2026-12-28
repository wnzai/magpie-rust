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
fn community(bytes: &[u8], name: &str, v: &str) -> Result<(String, String, String)> {
    let mut index: Index = serde_json::from_slice(bytes).map_err(|_| BAD_INDEX)?;
    if index.version != 1 {
        return Err(BAD_INDEX);
    }
    let mut pkg = index
        .packages
        .remove(name)
        .ok_or("unknown Magpie community package")?;
    let version = if v == "latest" {
        pkg.latest
    } else {
        v.to_owned()
    };
    let release = pkg
        .versions
        .remove(&version)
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
    Ok((
        version,
        format!("{DIST}/{}", release.file),
        release.integrity,
    ))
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
    let path = Path::new(input);
    if explicit_local(path) {
        if pin.is_some() {
            return Err(
                "--integrity is only for registry packages; use plugin host unpack for local tarballs",
            );
        }
        let report = source::inspect_report(path, false)?;
        let next = if report["page_only"] == true {
            source::PAGE_NEXT
        } else if report["review_only"] == true {
            source::REVIEW_NEXT
        } else {
            "Review this path, then use plugin host trust and enable."
        };
        return Ok(json!({"action":"local_review","source":report,"next":next}));
    }
    let (name, version) = spec(input)?;
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("magpie-rust/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| TRANSPORT)?;
    let is_community = name.starts_with("@magpie-community/");
    let (version, url, integrity) = if is_community {
        community(
            &fetch(&client, &format!("{DIST}/index.json"), INDEX_LIMIT).await?,
            name,
            version,
        )?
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
    result["next"] = if dry {
        json!("Preview only. Run without --dry-run to install.")
    } else if result["source"]["page_only"] == true {
        json!(source::PAGE_NEXT)
    } else if let Some(adapter) = super::agent::adapter(&result["source"]) {
        json!(format!(
            "Review the package, then run magpie-rust agent {adapter} preview --model PROVIDER/MODEL. The built-in adapter does not execute JavaScript."
        ))
    } else if result["source"]["review_only"] == true {
        json!(source::REVIEW_NEXT)
    } else {
        json!(
            "Review source.path and all imports. Use plugin host trust --name NAME --sha256 DIGEST, then plugin host enable --name NAME. No scripts or dependencies were installed."
        )
    };
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use flate2::{Compression, write::GzEncoder};
    use sha2::{Digest, Sha512};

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
