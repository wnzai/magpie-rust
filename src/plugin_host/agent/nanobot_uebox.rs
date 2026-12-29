use super::{Adapter, catalog_rows, json_keys};
use serde_json::{Value, json};
use std::net::SocketAddr;

pub(super) fn edit(
    kind: Adapter,
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    let base = format!("http://{addr}/agent/{}/v1", kind.package().id);
    if catalog_rows::find(rows, model).is_none() {
        return Err("Model unavailable; check magpie-rust models".into());
    }
    let key = format!("magpie-{}", kind.package().id);
    let (values, report) = if matches!(kind, Adapter::Nanobot) {
        let row = catalog_rows::find(rows, model).ok_or("Model unavailable")?;
        let mut info = serde_json::Map::new();
        if let Some(v) = catalog_rows::context(row) { info.insert("context".into(), json!(v)); }
        if let Some(v) = catalog_rows::output(row) { info.insert("output".into(), json!(v.min(catalog_rows::context(row).unwrap_or(v)))); }
        info.insert("images".into(), json!(catalog_rows::images(row)));
        (vec![json!(model), json!(base), json!(key), Value::Object(info)], json!({"baseURL":base,"gatewayKey":key,"model":model}))
    } else {
        let models: Vec<Value> = rows.iter().filter_map(|r| {
            let id = catalog_rows::id(r)?;
            let mut m = json!({"id":id,"name":catalog_rows::name(r).unwrap_or(id),"images":catalog_rows::images(r)});
            if let Some(v) = catalog_rows::context(r) { m["context"] = json!(v); }
            if let Some(v) = catalog_rows::output(r) { m["output"] = json!(v); }
            let efforts = catalog_rows::efforts(r); if !efforts.is_empty() { m["efforts"] = json!(efforts); }
            Some(m)
        }).collect();
        (vec![json!(key), json!(format!("http://{addr}")), json!(base), json!(models)], json!({"models":rows.len(),"baseUrl":base}))
    };
    let paths: Vec<&[&str]> = if matches!(kind, Adapter::Nanobot) {
        vec![&["model"], &["baseURL"], &["gatewayKey"], &["modelInfo"]]
    } else {
        vec![&["magpie_key"], &["magpie_url"], &["magpie_v1"], &["magpie_models"]]
    };
    let updated = json_keys::edit(input, &paths, &values)?;
    Ok((updated, report))
}
