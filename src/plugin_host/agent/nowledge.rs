//! Native implementation of the reviewed Nowledge Mem synchronization contract.
use super::*;
use std::time::Duration;

const ID: &str = "magpie:nowledge-agent";
const PURPOSES: [&str; 3] = ["default", "ai_now", "background"];
const BAD: &str = "Unsupported Nowledge configuration";
const CONFLICT: &str = "Nowledge managed settings changed; resolve the conflict before retrying";
const NETWORK: &str = "Nowledge request failed; retry with the same service";

#[derive(Args)]
pub(crate) struct Options {
    /// Enabled local Nowledge service, e.g. 127.0.0.1:14242.
    #[arg(long, global = true)]
    service: Option<SocketAddr>,
    #[command(subcommand)]
    action: Action,
}

struct Api {
    client: reqwest::Client,
    base: String,
}
impl Api {
    async fn request(&self, route: &str, body: Option<Value>) -> Result<Value, String> {
        let url = format!("{}/remote-llm/{route}", self.base);
        let request = match body {
            Some(v) => self
                .client
                .post(url)
                .header("content-type", "application/json")
                .body(v.to_string()),
            None => self.client.get(url),
        };
        let mut response = request.send().await.map_err(|_| NETWORK)?;
        if !response.status().is_success() {
            return Err(NETWORK.into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
            if bytes.len() + chunk.len() > LIMIT as usize {
                return Err(BAD.into());
            }
            bytes.extend(chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
        if !value.is_object() || value["success"] == false {
            return Err(NETWORK.into());
        }
        Ok(value)
    }
    async fn snapshot(&self) -> Result<Snapshot, String> {
        let result = self.request("config", None).await?;
        let config = result.get("config").unwrap_or(&result);
        let enabled = config["enabled"].as_bool().ok_or(BAD)?;
        let providers = config["providers"].as_object().ok_or(BAD)?;
        let purposes = config["purposes"].as_object().ok_or(BAD)?;
        let mut pairs = [Value::Null, Value::Null, Value::Null];
        for (i, name) in PURPOSES.iter().enumerate() {
            let pair = &config["purposes"][name];
            for key in ["provider", "model"] {
                let v = pair.get(key).ok_or(BAD)?;
                if !v.is_null()
                    && !v.as_str().is_some_and(|s| {
                        !s.trim().is_empty() && s.len() <= 512 && !s.contains(char::is_control)
                    })
                {
                    return Err(BAD.into());
                }
            }
            if pair["provider"].is_null() != pair["model"].is_null() {
                return Err(BAD.into());
            }
            pairs[i] = json!({"provider":pair["provider"],"model":pair["model"]});
        }
        if purposes
            .iter()
            .any(|(k, p)| !PURPOSES.contains(&k.as_str()) && p["provider"] == ID)
        {
            return Err(CONFLICT.into());
        }
        for key in ["active_provider", "provider"] {
            if config[key] == ID && pairs[0]["provider"] != ID {
                return Err(CONFLICT.into());
            }
        }
        if pairs[0]["provider"].is_null()
            && providers.iter().any(|(id, p)| {
                id != ID
                    && (p["model"].as_str().is_some_and(|x| !x.is_empty())
                        || p["has_api_key"] == true
                        || p["api_base"].as_str().is_some_and(|x| !x.is_empty()))
            })
        {
            return Err("Select a default provider in Nowledge before connecting".into());
        }
        // Never journal the response or any returned credentials.
        let provider = providers.get(ID).map(fingerprint).transpose()?;
        Ok(Snapshot {
            enabled,
            provider,
            pairs,
        })
    }
}

fn fingerprint(p: &Value) -> Result<Value, String> {
    let base = p["api_base"].as_str().ok_or(BAD)?.trim_end_matches('/');
    let addr = base
        .strip_prefix("http://")
        .and_then(|s| s.strip_suffix("/v1"))
        .and_then(|s| s.parse::<SocketAddr>().ok())
        .ok_or(BAD)?;
    if p.get("api_format").is_some_and(|v| v != "chat_completions")
        || p.get("context_window")
            .is_some_and(|v| !v.is_null() && v.as_u64().is_none())
    {
        return Err(CONFLICT.into());
    }
    if !addr.ip().is_loopback()
        || addr.port() == 0
        || p["provider_type"] != "magpie"
        || !p["model"].is_string()
    {
        return Err(CONFLICT.into());
    }
    Ok(
        json!({"model":p["model"],"api_base":base,"api_format":"chat_completions","context_window":p["context_window"]}),
    )
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    enabled: bool,
    provider: Option<Value>,
    pairs: [Value; 3],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    service: SocketAddr,
    before: Snapshot,
    applied: Snapshot,
    pending: Option<Snapshot>,
    restoring: bool,
    #[serde(default)]
    released: [bool; 3],
}

// A provider POST may also select the first provider or refresh its default.
// Accept either outcome after a lost reply, but never a third assignment.
fn reconcile(j: &Journal, current: &Snapshot) -> Result<(), String> {
    let next = j.pending.as_ref().unwrap_or(&j.applied);
    if current.provider != j.applied.provider && current.provider != next.provider {
        return Err(CONFLICT.into());
    }
    for i in 0..3 {
        if current.pairs[i] != j.applied.pairs[i] && current.pairs[i] != next.pairs[i] {
            return Err(CONFLICT.into());
        }
    }
    Ok(())
}

fn same_assignments(a: &Snapshot, b: &Snapshot) -> bool {
    a.provider == b.provider && a.pairs == b.pairs
}

fn selection(t: &Target) -> Result<Value, String> {
    verify(Adapter::Nowledge)?;
    let addr = binding_address(t)?;
    let model = t
        .model
        .as_deref()
        .filter(|m| crate::plugin::qualified(m))
        .ok_or("expected --model provider/model")?;
    let reg = crate::registry::load().map_err(|_| IO)?;
    if reg.share.require_key_local
        || std::env::var("MAGPIE_RUST_REQUIRE_KEY_LOCAL")
            .is_ok_and(|s| !matches!(crate::parse_bool_flag(&s), Ok(false)))
    {
        return Err("Requires a gateway without mandatory local keys".into());
    }
    let catalog = Adapter::Nowledge.catalog(&reg)?;
    let row = catalog_rows::find(catalog["data"].as_array().ok_or(IO)?, model)
        .ok_or("Choose a visible gateway model")?;
    let images = catalog_rows::images(row);
    let mut body = json!({"enabled":true,"provider":ID,"provider_type":"magpie","display_name":"Magpie · Nowledge Agent","model":model,"api_key":KEY,"api_base":format!("http://{addr}/v1"),"api_format":"chat_completions","temperature":0.7,"max_tokens":catalog_rows::output(row).unwrap_or(8192).min(8192),"timeout":600,"extra_params":{"no_activate":true,"preserve_enabled":true,"_nmem_provider_capabilities":{"vision":images,"vision_model":{"model":model,"supports_image_input":images}}}});
    if let Some(context) = catalog_rows::context(row) {
        body["context_window"] = context.into()
    }
    Ok(body)
}

pub(super) fn run(options: Options, home: PathBuf) -> Result<(), String> {
    let service = options
        .service
        .filter(|a| a.ip() == std::net::Ipv4Addr::LOCALHOST && a.port() != 0)
        .ok_or("Specify --service 127.0.0.1:PORT")?;
    if !home.is_absolute() || !home.is_dir() {
        return Err(IO.into());
    }
    let desired = match &options.action {
        Action::Preview(t) | Action::Connect(t) => {
            let body = selection(t)?;
            if body["api_base"] == format!("http://{service}/v1") {
                return Err(BAD.into());
            }
            Some(body)
        }
        _ => None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| NETWORK)?;
    let result = runtime.block_on(sync(service, &home, options.action, desired))?;
    println!(
        "{}",
        json!({"agent":"nowledge-mem","status":result,"service":service,"purposes":PURPOSES})
    );
    Ok(())
}

async fn sync(
    service: SocketAddr,
    home: &Path,
    action: Action,
    desired: Option<Value>,
) -> Result<&'static str, String> {
    let path = home.join(".magpie-rust-nowledge-mem.restore.json");
    let _lock = matches!(action, Action::Connect(_) | Action::Disconnect)
        .then(|| lock(home, "nowledge-mem"))
        .transpose()?;
    let mut raw = read(&path, LIMIT, true)?;
    let saved = raw
        .as_ref()
        .map(|s| serde_json::from_str::<Journal>(s).map_err(|_| IO))
        .transpose()?;
    if let Some(j) = &saved {
        for pair in &j.before.pairs {
            if pair.as_object().is_none_or(|o| o.len() != 2)
                || !["provider", "model"]
                    .iter()
                    .all(|key| pair.get(key).is_some_and(|v| v.is_null() || v.is_string()))
            {
                return Err(IO.into());
            }
        }
        if j.service != service
            || j.version != 1
            || j.before.pairs.iter().any(|p| p["provider"] == ID)
        {
            return Err(IO.into());
        }
        if j.restoring && desired.is_some() {
            return Err("Finish disconnect first".into());
        }
    } else if desired.is_none() {
        return Ok("disconnected");
    }
    let api = Api {
        base: format!("http://{service}"),
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| NETWORK)?,
    };
    let mut current = api.snapshot().await?;
    let mut j = if let Some(j) = saved {
        if desired.is_some() {
            if j.applied.enabled && !current.enabled && j.pending.is_none() {
                return Err(CONFLICT.into());
            }
            reconcile(&j, &current)?;
        } else if current.provider != j.applied.provider
            && current.provider != j.pending.as_ref().unwrap_or(&j.applied).provider
        {
            return Err(CONFLICT.into());
        }
        j
    } else {
        if current.provider.is_some() || current.pairs.iter().any(|p| p["provider"] == ID) {
            return Err(CONFLICT.into());
        }
        Journal {
            version: 1,
            service,
            before: current.clone(),
            applied: current.clone(),
            pending: None,
            restoring: false,
            released: [false; 3],
        }
    };
    if matches!(action, Action::Preview(_)) {
        return Ok("preview");
    }
    if matches!(action, Action::Status) {
        return Ok(if j.pending.is_some() || j.restoring {
            "pending"
        } else {
            "connected"
        });
    }
    j.restoring = desired.is_none();
    let mut save = |journal: &Journal| -> Result<(), String> {
        let data = serde_json::to_string(journal).map_err(|_| IO)?;
        if data.len() > LIMIT as usize {
            return Err(IO.into());
        }
        write_config(&path, &raw, Some(&data))?;
        raw = Some(data);
        Ok(())
    };
    // A user may change a managed purpose while the agent is connected. Keep
    // that manual assignment during reconnect and revoke, as the package does.
    for i in 0..3 {
        if !j.released[i]
            && current.pairs[i] != j.applied.pairs[i]
            && current.pairs[i] != j.pending.as_ref().unwrap_or(&j.applied).pairs[i]
        {
            // Removing the provider would leave this manual selection dangling.
            if current.pairs[i]["provider"] == ID {
                return Err(CONFLICT.into());
            }
            j.released[i] = true;
        }
    }
    let mut goal = j.before.clone();
    if let Some(body) = &desired {
        goal.enabled = true;
        goal.provider = Some(fingerprint(body)?);
        for i in 0..3 {
            if !j.released[i] {
                goal.pairs[i] = json!({"provider":ID,"model":body["model"]});
            }
        }
    }
    if j.restoring {
        // Never disable a newly selected default, or undo a manual switch off.
        if j.released[0] || !current.enabled {
            goal.enabled = current.enabled;
        }
        for i in 0..3 {
            if j.released[i] {
                goal.pairs[i] = current.pairs[i].clone();
            }
        }
    }
    loop {
        let mut next = current.clone();
        let (route, body) = if let Some(body) = &desired
            && current.provider != goal.provider
        {
            next.provider = goal.provider.clone();
            if current.pairs[0]["provider"].is_null() || current.pairs[0]["provider"] == ID {
                next.pairs[0] = goal.pairs[0].clone()
            }
            ("config", body.clone())
        } else if let Some(i) = (0..3).find(|&i| {
            !j.released[i] && {
                current.pairs[i] != goal.pairs[i]
                    && !(i == 0 && goal.pairs[i]["provider"].is_null())
            }
        }) {
            next.pairs[i] = goal.pairs[i].clone();
            (
                "purpose",
                json!({"purpose":PURPOSES[i],"provider":next.pairs[i]["provider"],"model":next.pairs[i]["model"]}),
            )
        } else if j.restoring && current.provider.is_some() {
            next = goal.clone();
            next.enabled = current.enabled;
            ("provider/remove", json!({"provider":ID}))
        } else if current.enabled != goal.enabled {
            next.enabled = goal.enabled;
            ("enabled", json!({"enabled":goal.enabled}))
        } else {
            break;
        };
        j.applied = current.clone();
        j.pending = Some(next.clone());
        save(&j)?;
        if api.snapshot().await? != current {
            return Err(CONFLICT.into());
        }
        api.request(route, Some(body)).await?;
        let checked = api.snapshot().await?;
        reconcile(&j, &checked)?;
        if !same_assignments(&checked, &next)
            || (route == "enabled" && checked.enabled != next.enabled)
        {
            return Err(NETWORK.into());
        }
        current = checked;
    }
    if !j.restoring {
        for i in 0..3 {
            if j.released[i] {
                goal.pairs[i] = current.pairs[i].clone();
            }
        }
    }
    if current != goal {
        return Err(CONFLICT.into());
    }
    if j.restoring {
        write_config(&path, &raw, None)?;
        Ok("disconnected")
    } else {
        j.applied = current;
        j.pending = None;
        save(&j)?;
        Ok("connected")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_owned_or_pending_assignments_can_resume() {
        let before = Snapshot {
            enabled: true,
            provider: None,
            pairs: std::array::from_fn(|_| json!({"provider":"old","model":"a"})),
        };
        let mut pending = before.clone();
        pending.pairs[1] = json!({"provider":ID,"model":"demo/b"});
        let journal = Journal {
            version: 1,
            service: "127.0.0.1:19191".parse().unwrap(),
            before: before.clone(),
            applied: before.clone(),
            pending: Some(pending.clone()),
            restoring: false,
            released: [false; 3],
        };
        assert!(reconcile(&journal, &before).is_ok());
        assert!(reconcile(&journal, &pending).is_ok());
        pending.pairs[1]["model"] = "manual".into();
        assert!(reconcile(&journal, &pending).is_err());
        pending = before;
        pending.provider = Some(json!({"model":"foreign"}));
        assert!(reconcile(&journal, &pending).is_err());
    }

    #[test]
    fn provider_snapshot_excludes_private_fields() {
        let mut p = json!({"api_base":"http://127.0.0.1:8787/v1/","model":"demo/a","provider_type":"magpie","api_key":"PRIVATE","extra_params":{"private":"PRIVATE"}});
        let fp = fingerprint(&p).unwrap();
        assert!(!fp.to_string().contains("PRIVATE"));
        assert_eq!(fp["api_base"], "http://127.0.0.1:8787/v1");
        for base in [
            "https://example.invalid/v1",
            "http://user@127.0.0.1:80/v1",
            "http://127.0.0.1:80/v1?q=1",
        ] {
            p["api_base"] = base.into();
            assert!(fingerprint(&p).is_err());
        }
    }
    #[test]
    fn explicit_loopback_service_required() {
        for service in [
            None,
            Some("127.0.0.1:0"),
            Some("127.0.0.2:1234"),
            Some("[::1]:1234"),
            Some("192.0.2.1:1234"),
        ] {
            let options = Options {
                service: service.map(|s| s.parse().unwrap()),
                action: Action::Status,
            };
            assert!(
                run(options, PathBuf::new())
                    .unwrap_err()
                    .contains("--service")
            );
        }
    }
}
