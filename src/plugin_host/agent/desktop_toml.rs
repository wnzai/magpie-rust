//! Native loopback Chat settings. Neither client needs credentials for localhost.
use super::{
    Adapter, catalog_rows,
    freefall_toml::{check_key_notes, denormalize, normalize, notes, set_value},
};
use serde_json::{Value, json};
use std::net::SocketAddr;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

const BAD: &str = "Unsupported or conflicting config.toml settings";
const DRIFT: &str =
    "Managed provider, default_model or desktop access changed; restore before retrying";
const NAME: &str = "magpie-agent";
const DEFAULT: &str = "default_model";

fn parse(input: &str) -> Result<DocumentMut, &'static str> {
    input.parse().map_err(|_| BAD)
}

fn access(doc: &DocumentMut) -> Option<&Item> {
    doc.get("desktop")?.get("provider_access")
}

pub(super) fn edit(
    kind: Adapter,
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    catalog_rows::find(rows, model)
        .ok_or("Model unavailable for this client; check magpie-rust models")?;
    let id = kind.package().id;
    let base = format!("http://{addr}/agent/{id}/v1");
    let (mut text, endings) = normalize(input).map_err(|_| BAD)?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let mut doc = parse(&text)?;
    // Refuse layouts toml_edit would silently reformat, including comments.
    if doc.to_string() != text {
        return Err(BAD.into());
    }
    if doc
        .get(DEFAULT)
        .is_some_and(|v| v.as_str().is_none_or(|s| s.starts_with("magpie-agent/")))
        || doc.get("desktop").is_some_and(|v| !v.is_table_like())
    {
        return Err(BAD.into());
    }
    if let Some(list) = access(&doc) {
        let list = list.as_array().ok_or(BAD)?;
        if list.iter().any(|v| v.as_str().is_none_or(|s| s == NAME)) {
            return Err(BAD.into());
        }
        doc["desktop"]["provider_access"]
            .as_array_mut()
            .ok_or(BAD)?
            .push(NAME);
    }
    let selection = format!("{NAME}/{model}");
    set_value(doc.as_table_mut(), DEFAULT, &selection);
    let providers = doc
        .entry("providers")
        .or_insert(Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .ok_or(BAD)?;
    if providers.iter().any(|p| {
        p.get("name")
            .and_then(Item::as_str)
            .is_none_or(|s| s == NAME)
    }) {
        return Err(BAD.into());
    }
    let mut provider = Table::new();
    provider["name"] = value(NAME);
    provider["display_name"] = value("Magpie");
    provider["kind"] = value("openai");
    provider["base_url"] = value(&base);
    let mut models = toml_edit::Array::new();
    let mut overrides = toml_edit::InlineTable::new();
    for row in rows {
        let Some(name) = catalog_rows::id(row) else {
            continue;
        };
        let mut metadata = toml_edit::InlineTable::new();
        if matches!(kind, Adapter::Deepzora) {
            if let Some(display) = catalog_rows::name(row).filter(|s| *s != name) {
                metadata.insert("display_name", display.into());
            }
        } else if name != model {
            continue;
        }
        models.push(name);
        let limits: &mut dyn toml_edit::TableLike = if matches!(kind, Adapter::Deepzora) {
            &mut metadata
        } else {
            &mut provider
        };
        if let Some(n) = catalog_rows::context(row) {
            limits.insert("context_window", value(n as i64));
        }
        if let Some(n) = catalog_rows::output(row) {
            limits.insert("max_output_tokens", value(n as i64));
        }
        metadata.insert("vision", catalog_rows::images(row).into());
        overrides.insert(name, metadata.into());
    }
    provider["models"] = value(models);
    provider["model_overrides"] = value(overrides);
    provider["default"] = value(model);
    providers.push(provider);
    let output = denormalize(doc.to_string(), endings);
    Ok((
        output,
        json!({"default_model":selection,"base_url":base,"restart":"Restart the client and use the global config.toml without project overrides."}),
    ))
}

// Reasonix 1.39.11 migrates old files to schema 13 on first use. It
// realigns TOML, reorders fields and inserts an empty api_key_env.
// Compare only the value types we emit, with exact key sets.
fn equivalent(a: &toml_edit::Value, b: &toml_edit::Value) -> bool {
    match (a, b) {
        (toml_edit::Value::String(x), toml_edit::Value::String(y)) => x.value() == y.value(),
        (toml_edit::Value::Integer(x), toml_edit::Value::Integer(y)) => x.value() == y.value(),
        (toml_edit::Value::Boolean(x), toml_edit::Value::Boolean(y)) => x.value() == y.value(),
        (toml_edit::Value::Array(x), toml_edit::Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| equivalent(a, b))
        }
        (toml_edit::Value::InlineTable(x), toml_edit::Value::InlineTable(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| equivalent(v, w)))
        }
        _ => false,
    }
}

fn migrated_provider(actual: &Table, expected: &Table) -> bool {
    if actual.get("api_key_env").and_then(Item::as_str) != Some("")
        || actual.len() != expected.len() + 1
    {
        return false;
    }
    expected.iter().all(|(k,want)|matches!((actual.get(k).and_then(Item::as_value),want.as_value()),(Some(a),Some(b)) if equivalent(a,b)))
}

pub(super) fn restore(
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    let (source, _) = normalize(original).map_err(|_| BAD)?;
    let old = parse(&source)?;
    let saved = parse(&normalize(applied).map_err(|_| BAD)?.0)?;
    let (mut text, endings) = normalize(current).map_err(|_| BAD)?;
    let open = !text.is_empty() && !text.ends_with('\n');
    if open {
        text.push('\n')
    }
    let mut doc = parse(&text)?;
    let migration = doc.get("config_version").and_then(Item::as_integer) == Some(13)
        && saved.get("config_version").and_then(Item::as_integer) != Some(13)
        && text.starts_with("# Reasonix configuration.");
    let same_access = match (access(&doc), access(&saved)) {
        (Some(a), Some(b)) if migration => {
            matches!((a.as_value(),b.as_value()),(Some(x),Some(y)) if equivalent(x,y))
        }
        (a, b) => a.map(ToString::to_string) == b.map(ToString::to_string),
    };
    let same_default = doc.get(DEFAULT).map(ToString::to_string)
        == saved.get(DEFAULT).map(ToString::to_string)
        || (migration
            && doc.get(DEFAULT).and_then(Item::as_str)
                == saved.get(DEFAULT).and_then(Item::as_str)
            && doc
                .get(DEFAULT)
                .and_then(Item::as_value)
                .is_some_and(|v| notes(v.decor()) == ["", ""]));
    if !same_default || !same_access {
        return Err(DRIFT);
    }
    // The value alone cannot detect comments attached to a removed key.
    if !old.contains_key(DEFAULT) {
        check_key_notes(doc.as_table(), saved.as_table(), DEFAULT).map_err(|_| DRIFT)?;
    }
    let expected = saved
        .get("providers")
        .and_then(Item::as_array_of_tables)
        .and_then(|a| a.iter().last())
        .ok_or(DRIFT)?;
    let list = doc
        .get_mut("providers")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or(DRIFT)?;
    let index = {
        let mut managed = list
            .iter()
            .enumerate()
            .filter(|(_, p)| p.get("name").and_then(Item::as_str) == Some(NAME));
        let (index, entry) = managed.next().ok_or(DRIFT)?;
        if managed.next().is_some()
            || ((entry.to_string() != expected.to_string()
                || notes(entry.decor()) != notes(expected.decor()))
                && !(migration && migrated_provider(entry, expected)))
        {
            return Err(DRIFT);
        }
        index
    };
    if current == applied {
        return Ok(original.to_owned());
    }
    list.remove(index);
    if list.is_empty() {
        doc.remove("providers");
    }
    if let Some(previous) = old.get(DEFAULT) {
        *doc[DEFAULT].as_value_mut().ok_or(DRIFT)? = previous.as_value().ok_or(BAD)?.clone();
    } else {
        doc.remove(DEFAULT);
    }
    if let Some(previous) = access(&old) {
        doc["desktop"]["provider_access"] = previous.clone();
    }
    let mut out = doc.to_string();
    if open
        || (!source.is_empty()
            && !source.ends_with('\n')
            && out
                .strip_suffix('\n')
                .is_some_and(|s| s.ends_with(source.rsplit('\n').next().unwrap_or_default())))
    {
        out.pop();
    }
    Ok(denormalize(out, endings))
}

pub(super) fn status(
    kind: Adapter,
    original: &str,
    text: &str,
    rows: &[Value],
    report: &mut Value,
) -> Result<(), &'static str> {
    let doc = parse(text)?;
    let provider = doc
        .get("providers")
        .and_then(Item::as_array_of_tables)
        .and_then(|list| {
            list.iter()
                .find(|p| p.get("name").and_then(Item::as_str) == Some(NAME))
        })
        .ok_or(BAD)?;
    let model = provider.get("default").and_then(Item::as_str).ok_or(BAD)?;
    let prior = provider
        .get("base_url")
        .and_then(Item::as_str)
        .and_then(|s| s.strip_prefix("http://"))
        .and_then(|s| s.split_once('/'))
        .and_then(|(host, _)| host.parse::<SocketAddr>().ok())
        .ok_or(BAD)?;
    let addr = match crate::background::detect_active_gateway_listen() {
        crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() => a,
        _ => prior,
    };
    let stale = !edit(kind, original, addr, model, rows)
        .is_ok_and(|(expected, _)| restore(original, &expected, text).is_ok());
    report["refresh_required"] = json!(stale);
    if stale {
        report["state"] = json!("stale");
        report["refresh"] = json!("Run connect again with a visible model");
        if catalog_rows::find(rows, model).is_none() {
            report["model_missing"] = json!(true);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn main_packages_need_the_original_identity() {
        for kind in [Adapter::Deepzora, Adapter::ReasonixDesktop] {
            let pkg = kind.package();
            let report = json!({"package":kind.npm(),"version":pkg.version,"entry":"./index.mjs","sha256":pkg.digest});
            assert_eq!(super::super::adapter(&report), Some(pkg.id));
            for field in ["package", "version", "entry", "sha256"] {
                let mut changed = report.clone();
                changed[field] = json!("changed");
                assert_eq!(super::super::adapter(&changed), None);
            }
        }
    }

    #[test]
    fn reversible_and_conflict_safe() {
        let rows = [
            json!({"id":"demo/a","context_window":8192,"max_output_tokens":256,"modalities":{"input":["image"]}}),
            json!({"id":"demo/b"}),
        ];
        for kind in [Adapter::Deepzora, Adapter::ReasonixDesktop] {
            let wire = |s: &str| {
                edit(kind, s, "127.0.0.1:8787".parse().unwrap(), "demo/a", &rows).map(|x| x.0)
            };
            for original in [
                "",
                "# note",
                "default_model='old' # choice\r\n[desktop]\r\nprovider_access=['old']\r\n",
                "[[providers]]\nname='old'\nmodels=['a'] # local",
            ] {
                let applied = wire(original).unwrap();
                let config = parse(&applied).unwrap();
                let provider = config["providers"]
                    .as_array_of_tables()
                    .unwrap()
                    .iter()
                    .last()
                    .unwrap();
                assert!(provider.get("api_key").is_none());
                assert!(provider.get("api_key_env").is_none());
                assert_eq!(
                    provider["models"].as_array().unwrap().len(),
                    if matches!(kind, Adapter::Deepzora) {
                        2
                    } else {
                        1
                    }
                );
                assert_eq!(
                    provider["model_overrides"]["demo/a"]["vision"].as_bool(),
                    Some(true)
                );
                assert_eq!(restore(original, &applied, &applied).unwrap(), original);
                for drift in [
                    applied.replace("demo/a", "demo/x"),
                    applied.replace("magpie-agent/demo/a", "old"),
                    applied.replace("display_name = ", "# note\ndisplay_name = "),
                ] {
                    assert!(restore(original, &applied, &drift).is_err());
                }
            }
            for bad in [
                "default_model=4",
                "[[providers]]\nname='magpie-agent'",
                "[desktop]\nprovider_access=['magpie-agent']",
                "providers='bad'",
                "default_model='magpie-agent/old'",
            ] {
                assert!(wire(bad).is_err());
            }
        }
    }
}

#[test]
fn reasonix_schema_upgrade_keeps_selection_and_rejects_changes() {
    let old = "default_model='old/m' # original preference\n[desktop]\nprovider_access=['old']\n";
    let rows = [json!({"id":"demo/a"})];
    let wired = edit(
        Adapter::ReasonixDesktop,
        old,
        "127.0.0.1:8787".parse().unwrap(),
        "demo/a",
        &rows,
    )
    .unwrap()
    .0;
    let migrated = r#"# Reasonix configuration.
config_version = 13
default_model = "magpie-agent/demo/a"
[desktop]
theme = "dark"
provider_access = ["old", "magpie-agent"] # desktop settings: providers shown on Settings > Model > Access
[[providers]]
name        = "magpie-agent"
kind        = "openai"
base_url    = "http://127.0.0.1:8787/agent/reasonix-desktop/v1"
models      = ["demo/a"]
default     = "demo/a"
api_key_env = ""
display_name = "Magpie"
model_overrides = { "demo/a" = { vision = false } }
"#;
    let restored = restore(old, &wired, migrated).unwrap();
    assert!(
        restored.contains("# original preference")
            && restored.contains("dark")
            && !restored.contains("magpie-agent")
    );
    for modified in [
        migrated.replace("8787", "8788"),
        migrated.replace("env = \"\"", "env = \"OTHER\""),
        migrated.replace("vision = false", "vision = true"),
        migrated.replace("magpie-agent/demo/a", "other/a"),
        migrated.replace("name        =", "extra = 1\nname ="),
    ] {
        assert!(restore(old, &wired, &modified).is_err())
    }
}
