use super::catalog_rows;
use serde_json::{Value,json};
pub(super) const KEYS: &[&[&str]] = &[&["modelProvider"], &["customModelsConfig","customModels"]];
pub(super) fn edit(input:&str, addr:std::net::SocketAddr, model:&str, rows:&[Value])->Result<(String,Value),String>{
 let mut custom=serde_json::from_str::<Value>(input).ok().and_then(|v|v.pointer("/customModelsConfig/customModels").cloned()).and_then(|v|v.as_object().cloned()).unwrap_or_default();
 for m in rows {if let Some(id)=m["id"].as_str(){custom.insert(format!("magpie/{id}"),json!({"apiProvider":"API_PROVIDER_GOOGLE_GEMINI","modelName":id})); let levels=catalog_rows::efforts(m).into_iter().filter(|e|matches!(e.to_ascii_lowercase().as_str(),"low"|"medium"|"high"|"xhigh"|"max")).collect::<Vec<_>>(); if levels.len()>=2 {for l in levels {custom.insert(format!("magpie/{id}:{}",l.to_ascii_lowercase()),json!({"apiProvider":"API_PROVIDER_GOOGLE_GEMINI","modelName":id,"thinkingLevel":l.to_ascii_lowercase()}));}}}}
 let out=json!({"modelProvider":"gemini","customModelsConfig":{"customModels":custom}}); let base=format!("http://{addr}/agent/agy/v1");
 Ok((serde_json::to_string_pretty(&out).unwrap(),json!({"config":"~/.gemini/antigravity-cli/magpie-settings.json","baseUrl":base,"apiKey":"magpie-agy","model":model,"launch":{"command":"agy","args":["--settings","~/.gemini/antigravity-cli/magpie-settings.json","--model",format!("magpie/{model}")],"env":{"GEMINI_API_KEY":"magpie-agy","GOOGLE_GEMINI_BASE_URL":base}},"remoteControl":"unchanged"})))
}
