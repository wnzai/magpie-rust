use super::Result;
use serde_json::{Map, Value};
use std::{fs, io::Read, path::Path};

const INVALID: &str = "expected a local JSON object file up to 64 KiB for tool options";
const LIMIT: u64 = 64 * 1024;

fn valid_option_value(value: &Value) -> bool {
    match value {
        Value::String(s) => !s.chars().any(char::is_control),
        Value::Array(items) => items.iter().all(valid_option_value),
        Value::Object(map) => map.iter().all(|(key, v)| {
            !key.starts_with('-') && !key.chars().any(char::is_control) && valid_option_value(v)
        }),
        _ => true,
    }
}

pub(super) fn read(path: &Path) -> Result<Map<String, Value>> {
    let meta = path.symlink_metadata().map_err(|_| INVALID)?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(INVALID);
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(|_| INVALID)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| INVALID)?;
    if data.len() as u64 > LIMIT {
        return Err(INVALID);
    }
    let value = serde_json::from_slice(&data).map_err(|_| INVALID)?;
    if !valid_option_value(&value) {
        return Err(INVALID);
    }
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(INVALID),
    }
}

pub(super) type Providers = std::collections::BTreeMap<String, Map<String, Value>>;

const BAD_OPTION: &str = "expected provider.key with a valid provider and non-empty key without whitespace or control characters";

fn option_path(path: &str) -> Result<(&str, &str)> {
    let (provider, key) = path.rsplit_once('.').ok_or(BAD_OPTION)?;
    if !super::super::safe_name(provider)
        || provider.starts_with('-')
        || key.starts_with('-')
        || key.is_empty()
        || key.len() > 128
        || key
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '=')
    {
        return Err(BAD_OPTION);
    }
    Ok((provider, key))
}

pub(super) fn update(options: &mut Providers, set: Vec<String>, unset: Vec<String>) -> Result<()> {
    for item in set {
        let (path, raw) = item.split_once('=').ok_or("expected provider.key=value")?;
        let (provider, key) = option_path(path)?;
        if raw.chars().any(char::is_control) {
            return Err("control characters in provider option");
        }
        let value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.into()));
        if !valid_option_value(&value) {
            return Err("invalid provider option value or object key");
        }
        options
            .entry(provider.into())
            .or_default()
            .insert(key.into(), value);
    }
    for path in unset {
        let (provider, key) = option_path(&path)?;
        if let Some(values) = options.get_mut(provider) {
            values.remove(key);
            if values.is_empty() {
                options.remove(provider);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_options_preserve_json_types_and_scope() {
        let mut options = Providers::new();
        update(
            &mut options,
            [
                "foo.bar.enabled=false",
                "foo.bar.count=2.5",
                r#"foo.bar.label="true""#,
                "foo.bar.empty=null",
                "other.enabled=true",
            ]
            .map(String::from)
            .into(),
            vec!["other.enabled".into()],
        )
        .unwrap();
        assert_eq!(
            json!(options),
            json!({"foo.bar":{"enabled":false,"count":2.5,"label":"true","empty":null}})
        );
        for path in [
            "",
            "missing",
            ".key",
            "foo.",
            "foo. ",
            "foo.key\r",
            "foo.key=secret",
        ] {
            assert!(option_path(path).is_err());
        }
    }
}
