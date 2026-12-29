//! Static, offline page snapshots. The outer document never executes plugin
//! markup, handles messages or serves a local API.
use super::{Result, page_usage, source, state_path};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

const BAD: &str = "expected a self-contained static magpie.page with local scripts and styles";
const IO: &str = "choose a new .html file in a writable private folder";
const MAX: usize = 8 * 1024 * 1024;

fn local(root: &Path, name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    if name.contains(['\\', ':'])
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(BAD);
    }
    Ok(root.join(path))
}

fn bridge(options: &Value, summaries: &Value, lang: Option<&str>) -> String {
    format!(
        "((snapshot) => {{\n{}\nif (snapshot.usage?.daily) {{\n  const rows = snapshot.usage.daily.filter(r => r.date === snapshot.usage.today);\n  const byAgent = {{}}; let turns = 0, tokens = 0;\n  for (const r of rows) {{ const a = byAgent[r.agent] ||= {{agent:r.agent,name:r.agent,turns:0,tokens:0}}; a.turns += r.calls || 0; a.tokens += (r.input || 0) + (r.output || 0); turns += r.calls || 0; tokens += (r.input || 0) + (r.output || 0); }}\n  globalThis.__MagpieOfflineUsage = {{hasUsage: tokens > 0 || turns > 0, turns, tokens, agentCount:Object.keys(byAgent).length, byAgent, projects:[], contexts:[]}};\n}}\n}})(JSON.parse({}));",
        include_str!("page.js"),
        json!(json!({"options":options,"usage":summaries,"lang":lang}).to_string())
    )
}

fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| BAD)?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() > limit {
        return Err(BAD);
    }
    Ok(bytes)
}

fn frame(html: &str, root: &Path, bridge: &str) -> Result<String> {
    // Only rewrite the upstream local asset references. Browser-enforced
    // sandbox and CSP apply even to markup outside this supported subset.
    let pattern = Regex::new(r#"(?i)\b(src|href)\s*=\s*["']([^"']+)["']"#).unwrap();
    if html.len() > MAX || bridge.len() > MAX {
        return Err(BAD);
    }
    let mut out = String::new();
    let mut start = 0;
    for (n, cap) in pattern.captures_iter(html).enumerate() {
        if n >= 256 {
            return Err(BAD);
        }
        let m = cap.get(0).unwrap();
        out.push_str(&html[start..m.start()]);
        let requested = &cap[2];
        let name = requested.split(['?', '#']).next().ok_or(BAD)?;
        if name.is_empty() {
            return Err(BAD);
        }
        let mime = if name == "_magpie/bridge.js" {
            "text/javascript"
        } else {
            match name.rsplit('.').next() {
                Some("js") => "text/javascript",
                Some("css") => "text/css",
                Some("svg") => "image/svg+xml",
                Some("png") => "image/png",
                Some("webp") => "image/webp",
                _ => return Err(BAD),
            }
        };
        out.push_str(&format!("{}=\"data:{mime};base64,", &cap[1]));
        let raw_limit = MAX.saturating_sub(out.len() + 1) / 4 * 3;
        if out.len() >= MAX {
            return Err(BAD);
        }
        if name == "_magpie/bridge.js" {
            if bridge.len() > raw_limit {
                return Err(BAD);
            }
            STANDARD.encode_string(bridge, &mut out);
        } else {
            let bytes = read_bounded(&local(root, name)?, raw_limit)?;
            STANDARD.encode_string(bytes, &mut out);
        }
        out.push('"');
        start = m.end();
    }
    out.push_str(&html[start..]);
    if out.len() > MAX {
        return Err(BAD);
    }
    let escaped = out
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Ok(format!(
        r#"<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; frame-src 'self'; script-src data:; style-src data: 'unsafe-inline'; img-src data:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; object-src 'none'; worker-src 'none'">
<meta name="referrer" content="no-referrer"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Magpie-Rust · Local snapshot</title>
<style>body{{margin:0;display:flex;flex-direction:column;height:100dvh;font:14px system-ui;color:#334155}}header{{padding:10px 16px;background:#f8fafc}}iframe{{display:block;border:0;width:100%;flex:1;min-height:0}}</style></head>
<body><header>Magpie-Rust · Offline snapshot · Changes last until reload / 离线快照，设置仅本次有效</header>
<iframe sandbox="allow-scripts" referrerpolicy="no-referrer" title="Plugin" srcdoc="{escaped}"></iframe></body></html>"#
    ))
}

const CODING_DAILY: &str = "ebd3b49a00a509f3f0be000c5eeecf9adbbcbd185918cad48555b5b3fe03b40f";
const AGENT_OFFICE: &str = "93284719a571652f654f2973490bd4aefec16a29c909e6f4f8af5c162dc9b63f";
fn check_permissions(magpie: &Value, digest: &str) -> Result<()> {
    if magpie["permissions"] == json!(["usage:day"]) {
        if digest != CODING_DAILY && magpie.get("hooks").is_some_and(|v| !v.is_null()) {
            return Err(
                "daily page needs background hooks unavailable offline. Try @magpie-community/page-day-card",
            );
        }
        return Ok(());
    }
    if digest == AGENT_OFFICE && magpie["permissions"] == json!([]) {
        return Ok(());
    }
    usage_granted(magpie, false).map(|_| ())
}
fn usage_granted(magpie: &Value, allow: bool) -> Result<bool> {
    let permissions = match magpie.get("permissions") {
        None => &[][..],
        Some(Value::Array(p)) => p.as_slice(),
        _ => return Err("invalid page permissions"),
    };
    if permissions.iter().any(|p| p == "usage:day") {
        return Err("daily pages require --allow-usage-day alone, without other permissions");
    }
    if permissions.iter().any(|p| p != "usage:summary") {
        return Err("page requires permissions unsupported by offline snapshots");
    }
    if allow && permissions.is_empty() {
        return Err("page did not declare usage:summary");
    }
    Ok(allow)
}

const RESPIRE: &str = "54432dacce78cb2f9fcd68bfa9bd5ead018782c57d7f66c2eef3d189f8b28c06";

// Adapt only exact reviewed trees in the disposable copy. Generic asset
// validation, sandbox and CSP still apply to the resulting frame.
fn page_html(entry: &Path, digest: &str) -> Result<String> {
    let html = String::from_utf8(read_bounded(entry, MAX)?).map_err(|_| BAD)?;
    if digest == RESPIRE {
        let script = entry.parent().ok_or(BAD)?.join("settings.js");
        let js = String::from_utf8(read_bounded(&script, MAX)?).map_err(|_| BAD)?;
        // The opaque frame disallows form submission. Run the original
        // validation on a local button click without granting allow-forms.
        let js = js
            .replace("$('form').onsubmit", "$('save').onclick")
            .replace(
                "配置已读取。这里不检测 Runtime 连接状态。",
                "离线预览。仅在本页试填，不会连接记忆服务。",
            )
            .replace(
                "配置已保存，将用于后续请求。",
                "已在本页试用。关闭即失效，未写入配置。",
            );
        fs::write(script, js).map_err(|_| BAD)?;
        let mut html = html
            .replace("保存配置", "仅在本页试用")
            .replace(r#"type="submit""#, r#"type="button""#);
        for suffix in ["", "/releases", "/blob/main/docs/runtime.md"] {
            let link = format!(r#"href="https://github.com/risense-ai/respire-cli{suffix}""#);
            html = html.replace(&link, r#"aria-disabled="true""#);
        }
        return Ok(html);
    }
    if digest == CODING_DAILY {
        let script = entry.parent().ok_or(BAD)?.join("app.js");
        let js = String::from_utf8(read_bounded(&script, MAX)?).map_err(|_| BAD)?;
        let (before, rest) = js.split_once("  function readBundle()").ok_or(BAD)?;
        let (_, after) = rest.split_once("  async function loadCost").ok_or(BAD)?;
        let adapted = format!(
            "{before}{}\n  async function loadCost{after}",
            include_str!("coding_daily.js")
        )
        .replace(
            "if(force||!reports.has(r.id))",
            "if(force||!reports.has(r.id)||reports.get(r.id).partial)",
        )
        .replace(
            "const today=()=>key(new Date())",
            "const today=()=>bridge.snapshotDay",
        )
        .replace(
            "new Date(data.generated).toLocaleTimeString('zh-CN')+' 更新 · 公开版'",
            "'离线快照 · 仅网关统计'",
        )
        .replace("+(g.handoffs||0)+", "+'—'+");
        fs::write(script, adapted).map_err(|_| BAD)?;
    }
    if digest == AGENT_OFFICE {
        let script = entry.parent().ok_or(BAD)?.join("app.js");
        let js = String::from_utf8(read_bounded(&script, MAX)?).map_err(|_| BAD)?;
        let js = js
            .replace(
                "  function load() {\n    if (loading || !looking()) return",
                "  function load() {\n    return",
            )
            .replace("  setInterval(load, 1000)\n", "")
            .replace("  setInterval(() => { if (looking()) refresh() }, 1000)\n", "")
            .replace("live.js", "offline snapshot")
            .replace("const data = M.today(state.list)", "const data = globalThis.__MagpieOfflineUsage || M.today(state.list)");
        fs::write(script, js).map_err(|_| BAD)?;
    }
    if digest != "f310a7279e93d273cd069094f6dce8976598362d74660cc57d76e3e02e916c3c" {
        return Ok(html);
    }
    let assets = ["thumbs", "alpine", "dunes", "lake", "sea"]
        .map(|file| format!(r#"<script src="bg/{file}.js"></script>"#))
        .join("");
    Ok(html.replacen("</head>", &format!("{assets}</head>"), 1))
}

// Render the same asset graph as export, using a private snapshot and no ledger.
pub(super) fn preflight(path: &Path, expected: &str) -> Result<()> {
    let tmp = tempfile::tempdir().map_err(|_| "cannot stage page preview")?;
    let root = tmp.path().join("source");
    let (actual, pkg) = source::page_snapshot(path, &root)?;
    if expected != actual {
        return Err("plugin changed during review");
    }
    let magpie = &pkg["magpie"];
    check_permissions(magpie, &actual)?;
    let entry = local(&root, magpie["page"]["file"].as_str().ok_or(BAD)?)?;
    let html = page_html(&entry, &actual)?;
    frame(
        &html,
        entry.parent().ok_or(BAD)?,
        &bridge(&magpie["options"], &Value::Null, None),
    )
    .map(|_| ())
}

pub(super) fn export(
    sha: &str,
    output: &Path,
    allow: bool,
    day_offset: Option<i32>,
    lang: Option<&str>,
) -> Result<Value> {
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected installed SHA-256");
    }
    if output.extension().is_none_or(|ext| ext != "html") || output.exists() {
        return Err(IO);
    }
    let store = state_path()?.with_file_name("plugin-packages");
    if !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(BAD);
    }
    let temp = tempfile::tempdir().map_err(|_| IO)?;
    let root = temp.path().join("source");
    let (actual, manifest) = source::page_snapshot(&store.join(sha), &root)?;
    if actual != sha {
        return Err("plugin changed, review the package again");
    }
    let magpie = &manifest["magpie"];
    let page = &magpie["page"];
    if page.get("service").is_some() {
        return Err("plugin requires a page service");
    }
    let entry = local(&root, page["file"].as_str().ok_or(BAD)?)?;
    if !matches!(
        entry.extension().and_then(|x| x.to_str()),
        Some("html" | "htm")
    ) {
        return Err(BAD);
    }
    let html = page_html(&entry, &actual)?;
    check_permissions(magpie, &actual)?;
    let usage = if let Some(offset) = day_offset {
        if magpie["permissions"] != json!(["usage:day"]) && actual != AGENT_OFFICE {
            return Err("page did not declare usage:day");
        }
        page_usage::daily(offset)?
    } else if usage_granted(magpie, allow)? {
        page_usage::summaries()?
    } else {
        Value::Null
    };
    let mut doc = frame(
        &html,
        entry.parent().ok_or(BAD)?,
        &bridge(&magpie["options"], &usage, lang),
    )?;
    if let Some(offset) = day_offset {
        let sign = if offset < 0 { "-" } else { "+" };
        let minutes = offset.unsigned_abs();
        doc = doc.replacen(
            "</header>",
            &format!(
                " · UTC{sign}{:02}:{:02} · Daily totals / 每日汇总 · Right-click the card to save / 右键保存卡片</header>",
                minutes / 60,
                minutes % 60
            ),
            1,
        );
    }
    let mut file = tempfile::NamedTempFile::new_in(
        output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
    .map_err(|_| IO)?;
    file.write_all(doc.as_bytes()).map_err(|_| IO)?;
    file.persist_noclobber(output).map_err(|_| IO)?;
    Ok(
        json!({"output":output,"usage_summary":allow,"usage_day":day_offset.is_some(),"day_offset_minutes":day_offset,"snapshot":true,"persistent_options":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_reads_never_produce_a_stalled_page() {
        for scopes in [
            json!(["usage:day"]),
            json!(["usage:summary", "usage:day"]),
            json!(["other"]),
            json!("invalid"),
        ] {
            let plugin = json!({"permissions":scopes});
            assert!(usage_granted(&plugin, false).is_err());
            assert!(usage_granted(&plugin, true).is_err());
        }
        let plugin = json!({"permissions":["usage:summary"]});
        assert_eq!(usage_granted(&plugin, false), Ok(false));
        assert_eq!(usage_granted(&plugin, true), Ok(true));
    }
    #[test]
    fn sandbox_keeps_plugin_markup_inside_the_frame() {
        let dir = tempfile::tempdir().unwrap();
        let page = r#"<script src="_magpie/bridge.js"></script><p>"</iframe><script>alert(1)</script>&lt;</p>"#;
        let doc = frame(page, dir.path(), "const token = 7;").unwrap();
        assert_eq!(doc.matches("<iframe ").count(), 1);
        assert_eq!(doc.matches("</iframe>").count(), 1);
        assert!(!doc.contains("<script"));
        assert!(doc.contains("sandbox=\"allow-scripts\""));
        assert!(doc.contains("connect-src 'none'"));
        assert!(doc.contains("data:text/javascript;base64,"));
        assert!(doc.contains("&amp;lt;"));
    }
    #[test]
    fn asset_references_stay_local() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "../x.js",
            "/x.js",
            "file:///a.js",
            "https://example.org/a.js",
            "..\\x.js",
            "missing.css",
            "x.exe",
        ] {
            assert!(frame(&format!("<script src='{path}'></script>"), dir.path(), "").is_err());
        }
    }
}

#[test]
fn only_reviewed_coding_daily_can_replace_the_background_hook() {
    let daily = json!({"permissions":["usage:day"],"hooks":"./daily.hooks.mjs"});
    assert!(check_permissions(&daily, CODING_DAILY).is_ok());
    assert!(check_permissions(&daily, "different").is_err());
    assert!(usage_granted(&daily, true).is_err());
}

#[test]
fn respire_preview_uses_local_validation_only_on_the_reviewed_copy() {
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("settings.html");
    let script = dir.path().join("settings.js");
    let original = r#"<a href="https://github.com/risense-ai/respire-cli">docs</a><button type="submit">保存配置</button>"#;
    let js = "$('form').onsubmit = () => '配置已保存，将用于后续请求。'";
    fs::write(&entry, original).unwrap();
    fs::write(&script, js).unwrap();
    assert_eq!(page_html(&entry, "different").unwrap(), original);
    assert_eq!(fs::read_to_string(&script).unwrap(), js);
    assert!(frame(original, dir.path(), "").is_err());
    let adapted = page_html(&entry, RESPIRE).unwrap();
    assert!(!adapted.contains("href="));
    assert!(adapted.contains(r#"type="button""#));
    let handler = fs::read_to_string(&script).unwrap();
    assert!(handler.contains("$('save').onclick"));
    assert!(handler.contains("未写入配置"));
    assert!(
        !frame(&adapted, dir.path(), "")
            .unwrap()
            .contains("allow-forms")
    );
}
