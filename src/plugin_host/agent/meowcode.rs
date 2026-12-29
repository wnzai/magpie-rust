use super::catalog_rows;
use serde_json::{Value,json};
pub(super) const KEYS: &[&[&str]] = &[&["magpieKey"], &["providerId"], &["providers"]];
pub(super) fn edit(_input:&str, addr:std::net::SocketAddr, model:&str, rows:&[Value])->Result<(String,Value),String>{
 let mut list=rows.to_vec(); if !list.iter().any(|r|r["id"]==model){list.push(json!({"id":model,"name":model}));}
 let base=format!("http://{addr}/agent/meowcode/v1");
 let providers=list.into_iter().filter_map(|m| {let id=m["id"].as_str()?.to_owned(); let mut p=json!({"id":format!("magpie/{id}"),"name":"Magpie","baseUrl":base,"model":id,"protocol":"openai-chat-completions","authStyle":"none","extraHeaders":{"Authorization":"Bearer magpie-meowcode"},"enabled":true,"inputModalities":if m["modalities"].as_array().is_some_and(|a|a.iter().any(|x|x=="image")){json!(["text","image"])}else{json!(["text"])} }); if let Some(n)=catalog_rows::name(&m).filter(|n|*n!=id){p["displayName"]=json!(n);} if let Some(n)=catalog_rows::context(&m){p["contextWindow"]=json!(n);} if let Some(n)=catalog_rows::output(&m){p["maxTokens"]=json!(n);} Some(p)}).collect::<Vec<_>>();
 let out=json!({"magpieKey":"magpie-meowcode","providers":providers});
 Ok((serde_json::to_string_pretty(&out).unwrap(),json!({"config":"%APPDATA%\\MeowCode\\agent\\magpie.json","baseUrl":base,"apiKey":"magpie-meowcode","models":out["providers"].as_array().map_or(0,Vec::len),"restart":"Restart MeowCode to load magpie.json"})))
}
