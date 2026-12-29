//! Adapt only the reviewed, installed dashboard. Never start its HTTP service.
use super::{BAD, IO, MAX, Result, frame, save, source, state_path};
use crate::plugin::plugin_host::skill_events;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal, Read},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub(in crate::plugin::plugin_host) const DIGEST: &str =
    "4122c04170fe3a1923e27b3764c63779fddcd87f234d8ec82421392490aee4f4";
const INSTALL: &str = "Install the reviewed @magpie-community/page-skill-usage@0.3.1 first";
const DAY: u64 = 86_400_000;

fn summarize(raw: &[u8], agent: &str, today: u64) -> Result<Value> {
    let mut counts = BTreeMap::<String, BTreeMap<u64, [u32; 2]>>::new();
    for (name, time, inferred) in skill_events::collect(raw, agent)? {
        let day = time / DAY;
        if day <= today && today - day < 90 {
            counts
                .entry(name)
                .or_default()
                .entry(day * DAY)
                .or_default()[usize::from(inferred)] += 1;
        }
    }
    let rows: Vec<_> = counts
        .into_iter()
        .map(|(name, days)| json!({"name":name,"days":days}))
        .collect();
    Ok(json!({"agent":agent,"rows":rows,"timeZone":"UTC","generatedAt":today*DAY}))
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Result<&'a str> {
    let tail = &s[s.find(start).ok_or(BAD)?..];
    Ok(&tail[..tail.find(end).ok_or(BAD)?])
}

fn render(root: &Path, data: &Value, lang: &str) -> Result<String> {
    let read = |name: &str| std::fs::read_to_string(root.join(name)).map_err(|_| BAD);
    let html = read("dashboard.html")?;
    let js = read("dashboard.js")?;
    // Only keep display code and local filters. No source editor, reload, parent
    // messaging or network callbacks. This slicing is tied to the tree digest.
    let html = html
        .replace(between(&html, "<div class=\"actions\">", "</header>")?, "")
        .replace(between(&html, "<dialog", "</main>")?, "")
        .replace(
            between(&html, "<label class=\"field\"", "<p id=\"snapshot\"")?,
            "",
        )
        .replace(
            between(
                &html,
                "<label class=\"checkbox\"",
                "<label class=\"search\"",
            )?,
            "",
        )
        .replace(
            "<!-- dashboard styles -->",
            r#"<link rel="stylesheet" href="dashboard.css">"#,
        )
        .replace(
            "<!-- dashboard logic -->",
            r#"<script src="_magpie/bridge.js"></script>"#,
        );
    let mut code = format!(
        r#"(() => {{
const data={data};
const chinese={};
for(const row of data.rows){{
  row.assigned=[];
  row.days=Object.fromEntries(Object.entries(row.days).map(([ms,[invoked,inferred]])=>
    [new Date(+ms).toISOString().slice(0,10),{{[data.agent]:{{manual:0,invoked,inferred,last:+ms}}}}]));
}}
"#,
        lang == "zh"
    );
    code.push_str(between(
        &js,
        "const localize",
        "document.getElementById('refresh')",
    )?);
    code.push_str("}\n");
    code.push_str(between(
        &js,
        "const get =",
        "  async function changeSource",
    )?);
    code.push_str(between(
        &js,
        "for (const button of document.querySelectorAll('[data-days]')",
        "  for (const id of ['origin'",
    )?);
    code.push_str("get('search').addEventListener('input', render);\n");
    code.push_str(between(
        &js,
        "get('agent-all').addEventListener",
        "  get('refresh').addEventListener",
    )?);
    code.push_str(between(
        &js,
        "get('trend-chart').addEventListener",
        "  get('snapshot').textContent",
    )?);
    code.push_str("get('snapshot').textContent=localize('仅本次输入 · UTC · 离线','Provided session only · UTC · Offline');\n");
    code.push_str(js.rsplit_once("  renderSources();").ok_or(BAD)?.1);
    let code = code
        .replace("hour: '2-digit', minute: '2-digit',", "year: 'numeric',")
        .replace(
            "Object.entries(agents).map",
            "Object.entries(agents).filter(([id])=>id===data.agent).map",
        )
        .replace(
            "data.coverage.find((item) => item.agent === id)",
            "{enabled:true,files:1}",
        )
        .replace("get('origin').value", "'all'")
        .replace("get('show-unused').checked", "false");
    frame(&html, root, &code)
}

pub(in crate::plugin::plugin_host) fn export(
    agent: &str,
    output: &Path,
    lang: &str,
) -> Result<Value> {
    if output.extension().is_none_or(|ext| ext != "html") || output.exists() {
        return Err(IO);
    }
    let store = state_path()?.with_file_name("plugin-packages");
    if !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(INSTALL);
    }
    let temp = tempfile::tempdir().map_err(|_| IO)?;
    let root = temp.path().join("source");
    let approval = source::select(&store.join(DIGEST), Some(&root), false).map_err(|_| INSTALL)?;
    if approval.sha256 != DIGEST {
        return Err(INSTALL);
    }
    let mut raw = Vec::new();
    if io::stdin().is_terminal()
        || io::stdin()
            .take(MAX as u64 + 1)
            .read_to_end(&mut raw)
            .is_err()
        || raw.len() > MAX
    {
        return Err("Pipe one JSONL session up to 8 MiB on stdin");
    }
    let today = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "invalid clock")?
        .as_secs()
        / 86400;
    let data = summarize(&raw, agent, today)?;
    save(output, &render(&root.join("page"), &data, lang)?)?;
    Ok(
        json!({"snapshot":true,"agent":agent,"output":output,"skills":data["rows"].as_array().map(Vec::len)}),
    )
}
