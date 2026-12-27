use super::{Result, config::Server};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const FIND: &str = "find_tools";

#[derive(Default)]
pub(super) struct Catalog {
    // Keep the unmodified definitions for a fresh comparison before execution.
    selected: BTreeMap<String, Value>,
    pub revision: u64,
}

impl Catalog {
    pub fn get(&self, name: &str) -> Result<&Value> {
        self.selected.get(name).ok_or("search for this tool first")
    }

    pub fn tools(&self) -> Vec<Value> {
        let mut tools = vec![json!({
            "name": FIND,
            "description": "List visible servers with {}. Search one server by tool name, then refresh tools/list and call the native tool. Each search replaces that server's selection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "server": {"type":"string","description":"Registered server name"},
                    "query": {"type":"string","description":"Substring of the original tool name. Omit to reveal all."},
                    "exact": {"type":"boolean","description":"Match the full original name"}
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint":true,"openWorldHint":true}
        })];
        for (name, definition) in &self.selected {
            let mut item = definition.clone();
            item["name"] = json!(name);
            tools.push(item);
        }
        tools
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let count = self.selected.len();
        self.selected
            .retain(|name, _| keep(name.split_once("__").unwrap().0));
        if count != self.selected.len() {
            self.revision += 1;
        }
    }

    pub fn replace(&mut self, server: &str, items: BTreeMap<String, Value>) -> Value {
        let preview: Vec<_> = items.keys().take(10).collect();
        let result = summary(json!({"matches":items.len(),"names":preview}));
        let current = self
            .selected
            .iter()
            .filter(|(name, _)| name.split_once("__").unwrap().0 == server);
        if !current.eq(items.iter()) {
            self.retain(|name| name != server);
            self.selected.extend(items);
            self.revision += 1;
        }
        result
    }
}

pub(super) fn summary(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}]})
}

pub(super) struct Query<'a> {
    pub server: &'a str,
    term: &'a str,
    exact: bool,
}

impl<'a> Query<'a> {
    pub fn parse(args: &'a Value) -> Result<Option<Self>> {
        if args.is_null() || args.as_object().is_some_and(|obj| obj.is_empty()) {
            return Ok(None);
        }
        if !args.as_object().is_some_and(|obj| {
            obj.keys()
                .all(|key| matches!(key.as_str(), "server" | "query" | "exact"))
        }) {
            return Err("invalid find_tools arguments");
        }
        let server = args["server"]
            .as_str()
            .ok_or("find_tools requires a server")?;
        let term = match args.get("query") {
            None => "",
            Some(value) => value
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 256)
                .ok_or("invalid tool name query")?,
        };
        let exact = match args.get("exact") {
            None => false,
            Some(value) => value.as_bool().ok_or("invalid exact flag")?,
        };
        if exact && term.is_empty() {
            return Err("exact search requires a query");
        }
        Ok(Some(Self {
            server,
            term,
            exact,
        }))
    }

    pub fn select(
        &self,
        items: Vec<Value>,
        server: &Server,
        client: &str,
    ) -> Result<BTreeMap<String, Value>> {
        let mut selected = BTreeMap::new();
        let term = self.term.to_lowercase();
        for item in items {
            let name = item["name"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256)
                .ok_or("invalid MCP tool name")?;
            if !item["inputSchema"].is_object() {
                return Err("invalid MCP tool schema");
            }
            if !server.allowed(client, name)
                || (self.exact && name != self.term)
                || (!self.exact && !name.to_lowercase().contains(&term))
            {
                continue;
            }
            if selected
                .insert(format!("{}__{name}", self.server), item)
                .is_some()
            {
                return Err("duplicate MCP tool name");
            }
        }
        Ok(selected)
    }
}
