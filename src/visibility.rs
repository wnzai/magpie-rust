//! Model picker preferences are not access controls. They do not participate
//! in authentication or route selection.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Picker {
    #[serde(skip_serializing_if = "Option::is_none")]
    providers: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    picked: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    hidden: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    order: BTreeMap<String, usize>,
}
pub type Rules = BTreeMap<String, Picker>;
impl Picker {
    pub fn shows(&self, id: &str) -> bool {
        let Some((owner, model)) = id.split_once('/') else {
            return false;
        };
        let visible = self.providers.as_ref().is_none_or(|names| {
            let selector = if owner == "group" { id } else { owner };
            names.contains(&selector.to_ascii_lowercase())
                || (owner == "group" && names.contains(&model.to_ascii_lowercase()))
        });
        visible
            && self
                .picked
                .as_ref()
                .map_or_else(|| !self.hidden.contains(id), |list| list.contains(id))
    }
    pub fn sort<T>(&self, entries: &mut [T], id: impl Fn(&T) -> &str) {
        if self.order.is_empty() {
            return;
        }
        // Unplaced models follow the last explicitly ordered sibling.
        let mut last = BTreeMap::<String, usize>::new();
        for item in entries.iter() {
            let key = id(item);
            if let Some(pos) = self.order.get(key)
                && let Some((provider, _)) = key.split_once('/')
            {
                let end = last.entry(provider.to_owned()).or_default();
                *end = (*end).max(*pos);
            }
        }
        entries.sort_by_key(|item| {
            let key = id(item);
            if let Some(pos) = self.order.get(key) {
                return (*pos, false);
            }
            (
                key.split_once('/')
                    .and_then(|(p, _)| last.get(p))
                    .copied()
                    .unwrap_or(usize::MAX),
                true,
            )
        });
    }
}

#[derive(Default)]
pub struct Names {
    aliases: BTreeMap<String, String>,
    families: BTreeMap<String, Vec<String>>,
}
impl Names {
    pub fn record(&mut self, raw: &str, name: &str, family: Option<&str>) {
        self.aliases
            .insert(raw.to_ascii_lowercase(), name.to_owned());
        if let Some(f) = family {
            self.families
                .entry(f.to_ascii_lowercase())
                .or_default()
                .push(name.to_ascii_lowercase());
        }
    }
}

pub fn read(path: &Path, names: &Names, skip_picker: bool) -> Result<Rules, String> {
    let mut rules = Rules::new();
    const LIMIT: u64 = 4 * 1024 * 1024;
    const ERR: &str =
        "Cannot read model picker rules in settings.json. Check the file before importing.";
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(rules),
        Ok(m) if m.is_file() && m.len() <= LIMIT => {}
        _ => return Err(ERR.into()),
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut data))
        .map_err(|_| ERR)?;
    if data.len() as u64 > LIMIT {
        return Err(ERR.into());
    }
    let obj: serde_json::Map<String, Value> = serde_json::from_slice(&data).map_err(|_| ERR)?;
    if let Some(blocks) = obj.get("disabledModels").filter(|v| !v.is_null())
        && !blocks.as_array().is_some_and(Vec::is_empty)
    {
        return Err("Migration blocked: global disabledModels requires gateway-wide enforcement; no changes written.".into());
    }
    if skip_picker {
        return Ok(rules);
    }
    for key in ["visible", "hiddenModels", "pickedModels", "orderedModels"] {
        let Some(raw) = obj.get(key).filter(|v| !v.is_null()) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        for (agent, values) in raw.as_object().ok_or(ERR)? {
            let agent = agent.to_ascii_lowercase();
            let global = agent == "*" && key == "hiddenModels";
            if agent.is_empty()
                || agent.len() > 128
                || !global
                    && !agent
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                || !seen.insert(agent.clone())
            {
                return Err(ERR.into());
            }
            let rule = rules.entry(agent).or_default();
            let mut ids = Vec::new();
            // Magpie distinguishes an empty allowlist from an absent one.
            let list = match values {
                Value::Null => &[][..],
                Value::Array(list) => list.as_slice(),
                _ => return Err(ERR.into()),
            };
            for v in list {
                let s = v
                    .as_str()
                    .filter(|s| {
                        !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
                    })
                    .ok_or(ERR)?;
                if key == "visible" {
                    let name = s.to_ascii_lowercase();
                    if let Some(matches) = names.families.get(&name) {
                        ids.extend(matches.iter().cloned());
                    }
                    ids.push(
                        names
                            .aliases
                            .get(&name)
                            .unwrap_or(&name)
                            .to_ascii_lowercase(),
                    );
                } else if let Some((p, m)) = s.split_once('/')
                    && let Some(alias) = names.aliases.get(&p.to_ascii_lowercase())
                {
                    ids.push(format!("{alias}/{m}"));
                } else {
                    ids.push(s.to_owned());
                }
            }
            match key {
                "visible" => rule.providers = Some(ids.into_iter().collect()),
                "hiddenModels" => rule.hidden = ids.into_iter().collect(),
                "pickedModels" => rule.picked = Some(ids.into_iter().collect()),
                _ => {
                    for (i, id) in ids.into_iter().enumerate() {
                        rule.order.entry(id).or_insert(i);
                    }
                }
            }
        }
    }
    Ok(rules)
}

pub fn merge(
    current: &mut Rules,
    incoming: Rules,
    overwrite: bool,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    let mut changed = Vec::new();
    for (agent, rule) in incoming {
        if let Some(old) = current.get(&agent) {
            if old == &rule {
                continue;
            }
            if !overwrite {
                warnings.push(format!(
                    "Kept an existing model picker rule for {agent}. Use --overwrite to replace it."
                ));
                continue;
            }
        }
        changed.push(agent.clone());
        current.insert(agent, rule);
    }
    changed
}
