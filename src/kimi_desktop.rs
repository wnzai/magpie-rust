//! Offline policy for already resolved desktop roles. The caller owns routing,
//! catalog lookup, and transport. Only a successful preflight returns a payload.
pub(crate) mod agent;
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock, Mutex, Weak};

type Result<T> = std::result::Result<T, &'static str>;
const COUNT: &str = "context_count_unavailable";
const INVALID: &str = "invalid_model_options";
const SAFE: u64 = (1 << 53) - 1;

#[derive(Clone, Copy)]
pub enum Role {
    Primary,
    Secondary,
    Unscoped,
}

#[derive(Debug, PartialEq, Default)]
pub struct Options {
    pub effort: String,
    pub budget: Option<u64>,
}

fn integer(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    (n >= 0. && n <= SAFE as f64 && n.fract() == 0.).then_some(n as u64)
}

pub fn validate(options: &Value, caps: &Value) -> Result<Options> {
    let obj = options.as_object().ok_or(INVALID)?;
    let effort = match obj.get("reasoningEffort") {
        None => "",
        Some(v) => v.as_str().ok_or(INVALID)?,
    };
    if !effort.is_empty()
        && !caps["reasoningEfforts"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == effort))
    {
        return Err("unsupported_reasoning_effort");
    }
    let budget = match &options["contextTokens"] {
        Value::Null => None,
        v => {
            let n = integer(v).filter(|n| *n > 0).ok_or(INVALID)?;
            if !integer(&caps["contextWindow"]).is_some_and(|max| n <= max) {
                return Err("unsupported_context_length");
            }
            Some(n)
        }
    };
    Ok(Options {
        effort: effort.into(),
        budget,
    })
}

pub fn apply(mut payload: Value, options: Option<&Options>) -> Result<Value> {
    if let Some(opts) = options {
        let obj = payload.as_object_mut().ok_or(INVALID)?;
        for key in ["reasoning_effort", "reasoning", "thinking"] {
            obj.remove(key);
        }
        if !opts.effort.is_empty() {
            obj.insert("reasoning_effort".into(), json!(opts.effort));
        }
    }
    Ok(payload)
}

/// Counter supplies HTTP status and bounded response bytes, or None on transport failure.
pub fn preflight(
    payload: Value,
    role: Role,
    bindings: &Value,
    caps: &Value,
    count: impl FnOnce(Value) -> Option<(u16, Vec<u8>)>,
) -> Result<Value> {
    check_budget(payload, role, bindings, caps, |dto| {
        let (status, body) = count(dto)?;
        if !(200..300).contains(&status) || body.len() > 8192 {
            return None;
        }
        let response: Value = serde_json::from_slice(&body).ok()?;
        integer(&response["input_tokens"])
    })
}

fn check_budget(
    mut payload: Value,
    role: Role,
    bindings: &Value,
    caps: &Value,
    count: impl FnOnce(Value) -> Option<u64>,
) -> Result<Value> {
    let model = nonempty(&payload["model"])?;
    let saved = match role {
        Role::Primary => &bindings["primary"],
        Role::Secondary => &bindings["secondary"],
        Role::Unscoped => &Value::Null,
    };
    let options = if saved["model"] == model {
        validate(saved, caps)?
    } else {
        Options::default()
    };
    payload = apply(payload, Some(&options))?;
    if let Some(limit) = options.budget
        && count(build_count_request(&payload)?).ok_or(COUNT)? > limit
    {
        return Err("context_length_exceeded");
    }
    Ok(payload)
}

fn nonempty(v: &Value) -> Result<&str> {
    v.as_str().filter(|s| !s.is_empty()).ok_or(COUNT)
}
fn array(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().ok_or(COUNT)
}

fn image(url: &str) -> Result<Value> {
    static DATA: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^data:image/(jpeg|png|gif|webp);base64,([a-z0-9+/=\s]+)$").unwrap()
    });
    let source = if let Some(parts) = DATA.captures(url) {
        let data: String = parts[2].split_whitespace().collect();
        if data.is_empty() {
            return Err(COUNT);
        }
        json!({"type":"base64","media_type":format!("image/{}",parts[1].to_ascii_lowercase()),"data":data})
    } else {
        let uri = url.parse::<hyper::Uri>().map_err(|_| COUNT)?;
        if !matches!(uri.scheme_str(), Some("http" | "https"))
            || uri.host().unwrap_or_default().is_empty()
        {
            return Err(COUNT);
        }
        json!({"type":"url","url":url})
    };
    Ok(json!({"type":"image","source":source}))
}

fn content(v: &Value, system: bool) -> Result<Vec<Value>> {
    let parts = if v.is_string() {
        std::slice::from_ref(v)
    } else {
        array(v)?.as_slice()
    };
    let mut blocks = vec![];
    for p in parts {
        let s = match p["type"].as_str() {
            Some("text") => p["text"].as_str().ok_or(COUNT)?,
            Some("image_url") if !system => {
                let raw = &p["image_url"];
                blocks.push(image(
                    raw.as_str().or_else(|| raw["url"].as_str()).ok_or(COUNT)?,
                )?);
                continue;
            }
            _ => p.as_str().ok_or(COUNT)?,
        };
        if !s.is_empty() {
            blocks.push(json!({"type":"text","text":s}));
        }
    }
    Ok(blocks)
}

fn assistant(m: &Value) -> Result<Vec<Value>> {
    let mut blocks = vec![];
    if !m["content"].is_null() {
        blocks = content(&m["content"], false)?;
    }
    if !m["reasoning_content"].is_null() {
        let s = m["reasoning_content"].as_str().ok_or(COUNT)?;
        blocks.extend(content(&json!(s), false)?);
    }
    if !m["tool_calls"].is_null() {
        for call in array(&m["tool_calls"])? {
            if call.get("type").is_some_and(|t| t != "function") {
                return Err(COUNT);
            }
            let f = &call["function"];
            let input: Value =
                serde_json::from_str(nonempty(&f["arguments"])?).map_err(|_| COUNT)?;
            if !input.is_object() {
                return Err(COUNT);
            }
            blocks.push(json!({"type":"tool_use","id":nonempty(&call["id"])?,"name":nonempty(&f["name"])?,"input":input}));
        }
    }
    if blocks.is_empty() {
        return Err(COUNT);
    }
    Ok(blocks)
}

fn tool(t: &Value) -> Result<Value> {
    if t["type"] != "function" {
        return Err(COUNT);
    }
    let f = &t["function"];
    let schema = match f.get("parameters") {
        None => json!({"type":"object","properties":{}}),
        Some(s) if s.is_object() => s.clone(),
        _ => return Err(COUNT),
    };
    let mut out = json!({"name":nonempty(&f["name"])?,"input_schema":schema});
    if let Some(d) = f.get("description") {
        out["description"] = json!(d.as_str().ok_or(COUNT)?);
    }
    Ok(out)
}

pub fn build_count_request(chat: &Value) -> Result<Value> {
    let mut system = vec![];
    let mut messages = vec![];
    for m in array(&chat["messages"])? {
        let role = nonempty(&m["role"])?;
        if !m["function_call"].is_null() || (role != "assistant" && !m["tool_calls"].is_null()) {
            return Err(COUNT);
        }
        let (role, blocks) = match role {
            "system" | "developer" => {
                system.extend(content(&m["content"], true)?);
                continue;
            }
            "user" => (role, content(&m["content"], false)?),
            "assistant" => (role, assistant(m)?),
            "tool" => (
                "user",
                vec![
                    json!({"type":"tool_result","tool_use_id":nonempty(&m["tool_call_id"])?,"content":content(&m["content"],false)?}),
                ],
            ),
            _ => return Err(COUNT),
        };
        messages.push(json!({"role":role,"content":blocks}));
    }
    if messages.is_empty() {
        return Err(COUNT);
    }
    let mut dto = json!({"model":nonempty(&chat["model"])?,"messages":messages});
    if !system.is_empty() {
        dto["system"] = json!(system);
    }
    if let Some(tools) = chat.get("tools") {
        dto["tools"] = Value::Array(array(tools)?.iter().map(tool).collect::<Result<_>>()?);
    }
    Ok(dto)
}

const ENV: &str = "MAGPIE_RUST_KIMI_ROLES";
type CapabilityCache = Mutex<Option<(Weak<crate::registry::Registry>, Value)>>;
pub(crate) struct Roles {
    bindings: Value,
    // At most two rows, invalidated on registry reload. Do not retain the registry.
    cache: [CapabilityCache; 2],
}

impl Roles {
    pub(crate) fn load() -> Result<Option<Self>> {
        match std::env::var(ENV) {
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(_) => Err(INVALID),
            Ok(s) => Self::parse(s.as_bytes()).map(Some),
        }
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let Ok((v, false)) = crate::block_patterns::parse_json_checking_duplicates(bytes) else {
            return Err(INVALID);
        };
        let roles = v.as_object().ok_or(INVALID)?;
        if !roles.contains_key("primary") {
            return Err(INVALID);
        }
        for (name, binding) in roles {
            if !matches!(name.as_str(), "primary" | "secondary")
                || !binding.as_object().is_some_and(|o| {
                    o.keys().all(|key| {
                        matches!(key.as_str(), "model" | "reasoningEffort" | "contextTokens")
                    })
                })
                || !binding["model"]
                    .as_str()
                    .is_some_and(crate::plugin::qualified)
                || binding
                    .get("reasoningEffort")
                    .is_some_and(|e| !e.is_string())
                || (!binding["contextTokens"].is_null()
                    && integer(&binding["contextTokens"]).unwrap_or(0) == 0)
            {
                return Err(INVALID);
            }
        }
        Ok(Self {
            bindings: v,
            cache: Default::default(),
        })
    }

    pub(crate) fn prepare(
        &self,
        role: Role,
        agent: &str,
        body: &[u8],
        reg: &Arc<crate::registry::Registry>,
    ) -> Result<Vec<u8>> {
        let Ok((payload, false)) = crate::block_patterns::parse_json_checking_duplicates(body)
        else {
            return Err("invalid_request_json");
        };
        let name = match role {
            Role::Primary => "primary",
            Role::Secondary => "secondary",
            Role::Unscoped => return Err(INVALID),
        };
        let model = payload["model"].as_str().ok_or(INVALID)?;
        if self.bindings[name]["model"] != model {
            return Err("kimi_role_model_mismatch");
        }
        let cache = &self.cache[usize::from(matches!(role, Role::Secondary))];
        let caps = {
            let mut entry = cache.lock().map_err(|_| INVALID)?;
            if let Some((snapshot, caps)) = entry.as_ref()
                && snapshot.ptr_eq(&Arc::downgrade(reg))
            {
                caps.clone()
            } else {
                // Resolve the visible model from the same snapshot as the request.
                let catalog = crate::model_catalog(reg, Some(agent), false, None);
                let row = catalog["data"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|r| r["id"] == model))
                    .ok_or("kimi_model_unavailable")?;
                let caps = json!({"contextWindow":row["context_window"],"reasoningEfforts":row["reasoning_levels"]});
                *entry = Some((Arc::downgrade(reg), caps.clone()));
                caps
            }
        };
        let out = check_budget(payload, role, &self.bindings, &caps, |dto| {
            crate::count_tokens::estimate(&dto).map(|n| n as u64)
        })?;
        serde_json::to_vec(&out).map_err(|_| INVALID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chat() -> Value {
        json!({"model":"synthetic","messages":[{"role":"user","content":"hi"}],"thinking":true,"reasoning":{},"reasoning_effort":"old"})
    }
    fn caps() -> Value {
        json!({"contextWindow":20,"reasoningEfforts":["low"]})
    }
    fn saved() -> Value {
        json!({"primary":{"model":"synthetic","contextTokens":10,"reasoningEffort":"low"},"secondary":{"model":"synthetic","contextTokens":20}})
    }
    #[test]
    fn strict_role_config() {
        assert!(
            Roles::parse(
                br#"{"primary":{"model":"p/m"},"secondary":{"model":"p/m","contextTokens":20}}"#
            )
            .is_ok()
        );
        for bad in [
            r#"{}"#,
            r#"{"primary":{"model":"p/m","contextToken":2}}"#,
            r#"{"primary":{"model":"p/m","model":"p/n"}}"#,
            r#"{"primary":{"model":"p/m","contextTokens":0}}"#,
        ] {
            assert!(Roles::parse(bad.as_bytes()).is_err());
        }
    }
    #[test]
    fn roles() {
        for (role, max) in [(Role::Primary, 10), (Role::Secondary, 20)] {
            for n in [0, 10, 11, 20, 21] {
                let result = preflight(chat(), role, &saved(), &caps(), |dto| {
                    assert_eq!(
                        dto,
                        json!({"model":"synthetic","messages":[{"role":"user","content":[{"type":"text","text":"hi"}]}]})
                    );
                    Some((200, json!({"input_tokens":n}).to_string().into_bytes()))
                });
                if n > max {
                    assert_eq!(result, Err("context_length_exceeded"));
                    continue;
                }
                let out = result.unwrap();
                assert_eq!(out.get("reasoning_effort").is_some(), max == 10);
                for key in ["reasoning", "thinking", "contextTokens"] {
                    assert!(out.get(key).is_none());
                }
            }
        }
    }
    #[test]
    fn defaults() {
        assert_eq!(apply(chat(), None).unwrap(), chat());
        for (role, binding) in [
            (Role::Unscoped, saved()),
            (
                Role::Primary,
                json!({"primary":{"model":"stale","contextTokens":1}}),
            ),
            (
                Role::Secondary,
                json!({"secondary":{"model":"synthetic","contextTokens":null}}),
            ),
            (Role::Primary, json!({})),
        ] {
            let out = preflight(chat(), role, &binding, &Value::Null, |_| panic!()).unwrap();
            assert_eq!(out, apply(chat(), Some(&Options::default())).unwrap());
        }
    }
    #[test]
    fn capabilities() {
        for v in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!(true),
            json!("1"),
            json!(SAFE + 1),
        ] {
            assert_eq!(validate(&json!({"contextTokens":v}), &caps()), Err(INVALID));
        }
        for v in [Value::Null, json!([]), json!({"reasoningEffort":null})] {
            assert_eq!(validate(&v, &caps()), Err(INVALID));
        }
        for c in [
            Value::Null,
            json!({}),
            json!({"contextWindow":null,"reasoningEfforts":[]}),
        ] {
            assert_eq!(
                validate(&json!({"contextTokens":1}), &c),
                Err("unsupported_context_length")
            );
            assert_eq!(
                validate(&json!({"reasoningEffort":"low"}), &c),
                Err("unsupported_reasoning_effort")
            );
        }
        assert_eq!(
            validate(&json!({"contextTokens":21}), &caps()),
            Err("unsupported_context_length")
        );
    }
    #[test]
    fn unavailable() {
        for response in [
            None,
            Some((500, br#"{"input_tokens":1}"#.to_vec())),
            Some((200, vec![255])),
            Some((200, vec![32; 8193])),
            Some((200, b"{".to_vec())),
        ]
        .into_iter()
        .chain(
            [
                json!({}),
                json!({"input_tokens":-1}),
                json!({"input_tokens":1.2}),
                json!({"input_tokens":"2"}),
                json!({"input_tokens":SAFE+1}),
            ]
            .map(|v| Some((200, v.to_string().into_bytes()))),
        ) {
            assert_eq!(
                preflight(chat(), Role::Primary, &saved(), &caps(), |_| response),
                Err(COUNT)
            );
        }
    }
    #[test]
    fn multimodal() {
        let dto=build_count_request(&json!({"model":"synthetic","messages":[
 {"role":"system","content":"a"},{"role":"developer","content":[{"type":"text","text":"b"}]},
 {"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/PNG;base64,Y Q=="}}]},
 {"role":"assistant","content":null,"reasoning_content":"r","tool_calls":[{"id":"x","function":{"name":"f","arguments":"{}"}}]},
 {"role":"tool","tool_call_id":"x","content":"ok"}],"tools":[{"type":"function","function":{"name":"f"}}]})).unwrap();
        assert_eq!(dto["system"][1]["text"], "b");
        assert_eq!(
            dto["messages"][0]["content"][0]["source"],
            json!({"type":"base64","media_type":"image/png","data":"YQ=="})
        );
        assert_eq!(
            dto["messages"][1]["content"],
            json!([{"type":"text","text":"r"},{"type":"tool_use","name":"f","id":"x","input":{}}])
        );
        assert_eq!(dto["messages"][2]["content"][0]["tool_use_id"], "x");
        assert_eq!(
            dto["tools"][0]["input_schema"],
            json!({"type":"object","properties":{}})
        );
        assert!(image("http://127.0.0.1/a").is_ok());
    }
    #[test]
    fn refuse_lossy() {
        for m in [
            json!({"role":"system","content":"only"}),
            json!({"role":"user","content":[{"type":"audio"}]}),
            json!({"role":"assistant","tool_calls":[{"id":"x","function":{"name":"f","arguments":"[]"}}]}),
            json!({"role":"assistant","content":""}),
            json!({"role":"tool","content":"missing id"}),
            json!({"role":"user","content":"x","tool_calls":[]}),
            json!({"role":"user","content":[{"type":"image_url","image_url":"file:///x"}]}),
        ] {
            let mut payload = chat();
            payload["messages"] = json!([m]);
            assert_eq!(
                preflight(payload, Role::Primary, &saved(), &caps(), |_| panic!()),
                Err(COUNT)
            );
        }
    }
}
