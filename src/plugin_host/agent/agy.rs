//! Antigravity reads a separate overlay. Never edit the user's settings file.
use super::{Adapter, IO, LIMIT, catalog_rows, json_keys, lorca, read};
use serde_json::{Value, json};
use std::{ffi::OsString, net::SocketAddr, path::Path};
pub(super) const KEYS: &[json_keys::Path] = &[
    &["modelProvider"],
    &["model"],
    &["customModelsConfig", "customModels"],
];

pub(super) fn settings(path: &Path) -> Result<Value, String> {
    let Some(raw) = read(&path.with_file_name("settings.json"), LIMIT, false)? else {
        return Ok(json!({}));
    };
    let base: Value = serde_json::from_str(&raw).map_err(|_| "Invalid AGY settings.json")?;
    if !base.is_object()
        || lorca::has_duplicate_keys(&raw)
        || base
            .get("customModelsConfig")
            .is_some_and(|v| !v.is_object())
    {
        return Err("Invalid AGY settings.json structure".into());
    }
    let mut own = base
        .pointer("/customModelsConfig/customModels")
        .cloned()
        .unwrap_or(json!({}));
    own.as_object_mut()
        .ok_or("Expected customModels object")?
        .retain(|k, _| !k.starts_with("magpie/"));
    Ok(own)
}
pub(super) fn edit(
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
    base: &Value,
) -> Result<(String, Value), String> {
    let mut custom = base.as_object().ok_or(IO)?.clone();
    for row in rows {
        let id = catalog_rows::id(row).ok_or(IO)?;
        let key = format!("magpie/{id}");
        let v = json!({"apiProvider":"API_PROVIDER_GOOGLE_GEMINI","modelName":id});
        if custom.insert(key.clone(), v.clone()).is_some() {
            return Err("Duplicate AGY model".into());
        }
        let efforts = catalog_rows::efforts(row);
        let levels: Vec<_> = ["low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .filter(|l| efforts.iter().any(|e| e.eq_ignore_ascii_case(l)))
            .collect();
        if levels.len() > 1 {
            for level in levels {
                let mut variant = v.clone();
                variant["thinkingLevel"] = json!(level);
                if custom.insert(format!("{key}:{level}"), variant).is_some() {
                    return Err("Ambiguous AGY model and thinking level".into());
                }
            }
        }
    }
    let selected = format!("magpie/{model}");
    if !custom.contains_key(&selected) {
        return Err("Choose a visible AGY model".into());
    }
    let output = json_keys::edit(
        input,
        KEYS,
        &[json!("gemini"), json!(selected), Value::Object(custom)],
    )?;
    Ok((
        output,
        json!({"model":selected,"baseUrl":format!("http://{addr}/agent/agy"),"restart":"Start with magpie-rust agent agy run -- ..."}),
    ))
}

pub(super) fn launch(home: &Path, args: Vec<OsString>) -> Result<(), String> {
    let mut cmd = std::process::Command::new("agy");
    if !args.first().is_some_and(|a| {
        ["remote-control", "--remote-control", "-remote-control"]
            .iter()
            .any(|flag| a == flag)
    }) {
        if args.iter().any(|a| {
            matches!(
                a.to_string_lossy().split('=').next(),
                Some(
                    "--model"
                        | "-model"
                        | "-m"
                        | "--settings"
                        | "-settings"
                        | "--remote-control"
                        | "-remote-control"
                )
            )
        }) {
            return Err("Select settings and model with agent agy connect".into());
        }
        let kind = Adapter::Agy;
        super::verify(kind)?;
        let report = super::execute(kind, super::Action::Status, home)?;
        if report["state"] != "configured" {
            return Err("Run agent agy connect before starting AGY".into());
        }
        let addr = report["listen"].as_str().ok_or(IO)?;
        cmd.env("GEMINI_API_KEY", "magpie-agy")
            .env("GOOGLE_GEMINI_BASE_URL", format!("http://{addr}/agent/agy"))
            .arg("--settings")
            .arg(kind.config(home)?)
            .arg("--model")
            .arg(report["model"].as_str().ok_or(IO)?);
    }
    let status = cmd
        .args(args)
        .status()
        .map_err(|_| "Cannot launch agy from PATH")?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("agy exited with {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levels_require_choices_and_do_not_shadow_models() {
        let a = "127.0.0.1:8787".parse().unwrap();
        let rows = [json!({"id":"p/m","reasoning_levels":["LOW","low","none","HIGH"]})];
        let (out, _) = edit("", a, "p/m:high", &rows, &json!({})).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        let models = &v["customModelsConfig"]["customModels"];
        assert_eq!(models.as_object().unwrap().len(), 3);
        assert_eq!(models["magpie/p/m:high"]["thinkingLevel"], "high");
        assert!(
            edit(
                "",
                a,
                "p/m",
                &[rows[0].clone(), json!({"id":"p/m:high"})],
                &json!({})
            )
            .is_err()
        );
        assert!(
            edit(
                "",
                a,
                "p/m:low",
                &[json!({"id":"p/m","reasoning_levels":["LOW","low"]})],
                &json!({})
            )
            .is_err()
        );
    }
}
