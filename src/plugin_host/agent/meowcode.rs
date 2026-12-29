use super::{catalog_rows, json_keys};
use serde_json::{Value, json};
pub(super) const KEYS: &[&[&str]] = &[&["magpieKey"], &["providerId"], &["providers"]];
pub(super) fn edit(
    input: &str,
    addr: std::net::SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    if catalog_rows::find(rows, model).is_none() {
        return Err("Choose a visible MeowCode model".into());
    }
    let base = format!("http://{addr}/agent/meowcode/v1");
    let providers = rows
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_owned();
            let mut p = json!({
                "id":format!("magpie/{id}"),
                "name":"Magpie",
                "baseUrl":base,
                "model":id,
                "protocol":"openai-chat-completions",
                "authStyle":"none",
                "extraHeaders":{"Authorization":"Bearer magpie-meowcode"},
                "enabled":true,
                "inputModalities":if catalog_rows::images(m){json!(["text","image"])}else{json!(["text"])} });
            if let Some(n) = catalog_rows::name(m).filter(|n| *n != id) {
                p["displayName"] = json!(n);
            }
            if let Some(n) = catalog_rows::context(m) {
                p["contextWindow"] = json!(n);
            }
            if let Some(n) = catalog_rows::output(m) {
                p["maxTokens"] = json!(n);
            }
            Some(p)
        })
        .collect::<Vec<_>>();
    let count = providers.len();
    let out = json_keys::edit(
        input,
        KEYS,
        &[
            json!("magpie-meowcode"),
            json!(format!("magpie/{model}")),
            json!(providers),
        ],
    )?;
    Ok((
        out,
        json!({"baseUrl":base,
                "models":count,
                "restart":"Restart MeowCode 1.3.0 or later"}),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_capability_and_limits_follow_catalog() {
        let a = "127.0.0.1:8787".parse().unwrap();
        let rows = [
            json!({"id":"p/m","modalities":{"input":["image"]},"context_window":8192,"max_output_tokens":1024}),
        ];
        let (out, _) = edit("", a, "p/m", &rows).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["inputModalities"], json!(["text", "image"]));
        assert_eq!(p["contextWindow"], 8192);
        assert_eq!(p["maxTokens"], 1024);
        assert!(edit("", a, "p/hidden", &rows).is_err());
    }
}
