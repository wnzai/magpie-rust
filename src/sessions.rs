//! Local gateway session store for OpenAI Responses stateful chaining
//! (`previous_response_id`, `store=true`, `conversation`).
//!
//! Keeps bounded, TTL-expiring turn histories in memory (with optional atomic
//! disk persistence) so multi-turn Responses sessions can fail over or bridge
//! seamlessly to stateless Anthropic Messages without losing conversation state.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::body::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_CHAIN_DEPTH: usize = 64;
pub const DEFAULT_ENTRY_BYTES: usize = 32 << 20;
pub const DEFAULT_TOTAL_BYTES: usize = 64 << 20;
const MAX_FAILURES: usize = 1024;
const MAX_CONVERSATION_ITEMS: usize = 512;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub ttl: Duration,
    pub max_entries: usize,
    pub max_entry_bytes: usize,
    pub max_bytes: usize,
    pub persist_path: Option<PathBuf>,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            ttl: Duration::from_secs(3600),
            max_entries: 1024,
            max_entry_bytes: DEFAULT_ENTRY_BYTES,
            max_bytes: DEFAULT_TOTAL_BYTES,
            persist_path: None,
        }
    }
}

// Entries keep only this turn. Branches follow parent IDs, and the conversation
// view shares immutable items with the response. Charge both views conservatively
// so a persisted snapshot (which cannot preserve sharing) fits the same budget.
#[derive(Debug, Clone)]
struct Item {
    value: Arc<Value>,
    bytes: usize,
    json_bytes: usize,
}

#[derive(Default)]
struct ByteCount(usize);

impl Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl From<Value> for Item {
    fn from(value: Value) -> Self {
        // Account for containers as well as text. Tiny JSON elements can take
        // much more space than their serialized form in serde_json::Value.
        fn heap(value: &Value) -> usize {
            match value {
                Value::String(s) => s.capacity(),
                Value::Array(a) => {
                    a.capacity() * size_of::<Value>() + a.iter().map(heap).sum::<usize>()
                }
                Value::Object(m) => {
                    704 + m
                        .iter()
                        .map(|(k, v)| 128 + k.capacity() + heap(v))
                        .sum::<usize>()
                }
                _ => 0,
            }
        }
        let mut count = ByteCount::default();
        serde_json::to_writer(&mut count, &value).expect("JSON value");
        Self {
            bytes: 96 + heap(&value).max(count.0),
            json_bytes: count.0,
            value: Arc::new(value),
        }
    }
}

impl Serialize for Item {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(Self::from)
    }
}

fn array_bytes(items: &[Item]) -> usize {
    2 + items.len().saturating_sub(1) + items.iter().map(|i| i.json_bytes).sum::<usize>()
}

#[derive(Debug, Clone)]
pub struct PendingTurn {
    pub store_enabled: bool,
    pub previous_response_id: Option<String>,
    pub conversation_id: Option<String>,
    input_items: Vec<Item>,
    access: HistoryAccess,
}

impl PendingTurn {
    pub fn redact_with(&mut self, vault: &crate::privacy::PrivacyVault) {
        for item in &mut self.input_items {
            let mut value = (*item.value).clone();
            if vault.redact_request_value(&mut value) > 0 {
                *item = Item::from(value);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredResponse {
    #[serde(skip)]
    generation: Arc<()>,
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_response_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation_id: Option<String>,
    input_items: Vec<Item>,
    output_items: Vec<Item>,
    created_unix_ms: u128,
    last_access_unix_ms: u128,
    #[serde(default)]
    recency: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredConversation {
    #[serde(skip)]
    generation: Arc<()>,
    id: String,
    items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_response_id: Option<String>,
    last_access_unix_ms: u128,
    #[serde(default)]
    recency: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedSessions {
    responses: HashMap<String, StoredResponse>,
    conversations: HashMap<String, StoredConversation>,
    #[serde(skip)]
    failures: VecDeque<([u8; 32], HistoryError)>,
    #[serde(skip)]
    clock: u64,
    #[serde(skip)]
    persistence_failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryError {
    TooLarge,
    Evicted,
    ConflictingIds,
    Missing,
    Cycle,
    TooDeep,
}

pub struct SessionStore {
    ttl_ms: u128,
    max_entries: usize,
    max_entry_bytes: usize,
    max_bytes: usize,
    persist_path: Option<PathBuf>,
    inner: Mutex<PersistedSessions>,
}

// A request holds only identities, never a second copy of the historical payload.
// A live reference protects a slow turn against TTL pruning, but does not make
// expired history readable by new requests or bypass the store's capacity cap.
#[derive(Debug, Default, Clone)]
struct HistoryAccess {
    ancestors: Vec<(String, Arc<()>)>,
    conversation: Option<Arc<()>>,
}

pub struct HistoryReader<'a> {
    store: &'a SessionStore,
    access: Option<HistoryAccess>,
}

impl HistoryReader<'_> {
    pub fn expand_history(
        &mut self,
        previous: Option<&str>,
        conversation: Option<&str>,
    ) -> Result<Vec<Value>, HistoryError> {
        let (items, access) = self.store.read_history(previous, conversation)?;
        // Multiple routing candidates for this request must use the same chain.
        if self
            .access
            .as_ref()
            .is_some_and(|first| !first.matches(&access))
        {
            return Err(HistoryError::Missing);
        }
        self.access = Some(access);
        Ok(items)
    }

    pub fn attach(self, turn: &mut PendingTurn) {
        turn.access = self.access.unwrap_or_default();
    }
}

impl HistoryAccess {
    fn matches(&self, other: &Self) -> bool {
        let same_conversation = match (&self.conversation, &other.conversation) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same_conversation
            && self.ancestors.len() == other.ancestors.len()
            && self
                .ancestors
                .iter()
                .zip(&other.ancestors)
                .all(|((_, a), (_, b))| Arc::ptr_eq(a, b))
    }
}

impl SessionStore {
    pub fn open(cfg: SessionConfig) -> Self {
        let ttl_ms = cfg.ttl.as_millis();
        let max_entries = cfg.max_entries.max(1);
        let mut data = cfg
            .persist_path
            .as_deref()
            .and_then(load_persisted)
            .unwrap_or_default();
        let now = now_ms();
        prune_expired(&mut data, now, ttl_ms);
        data.clock = data
            .responses
            .values()
            .map(|r| r.recency)
            .chain(data.conversations.values().map(|c| c.recency))
            .max()
            .unwrap_or_default();
        // An older snapshot may have been written with a higher turn limit.
        let oversized: Vec<_> = data
            .responses
            .iter()
            .filter(|(_, r)| r.json_bytes() > cfg.max_entry_bytes)
            .map(|(id, _)| id.clone())
            .collect();
        for id in oversized {
            data.responses.remove(&id);
            data.remember(&id, HistoryError::TooLarge);
        }
        data.enforce_limits(max_entries, cfg.max_bytes);
        Self {
            ttl_ms,
            max_entries,
            max_entry_bytes: cfg.max_entry_bytes,
            max_bytes: cfg.max_bytes,
            persist_path: cfg.persist_path,
            inner: Mutex::new(data),
        }
    }

    /// Inspect stored turns before routing without cloning or refreshing their TTL.
    /// The normal bridge still handles missing, expired or invalid references.
    pub fn history_matches(
        &self,
        previous: Option<&str>,
        conversation: Option<&str>,
        mut matches: impl FnMut(&Value) -> bool,
    ) -> bool {
        let data = self.inner.lock().expect("session store poisoned");
        let now = now_ms();
        if let Some(id) = conversation {
            return data
                .conversations
                .get(id)
                .filter(|entry| self.live(entry.last_access_unix_ms, now))
                .is_some_and(|entry| entry.items.iter().any(|i| matches(&i.value)));
        }
        let mut cursor = previous;
        for _ in 0..MAX_CHAIN_DEPTH {
            let Some(entry) = cursor
                .and_then(|id| data.responses.get(id))
                .filter(|entry| self.live(entry.last_access_unix_ms, now))
            else {
                break;
            };
            if entry.input_items.iter().any(|i| matches(&i.value)) {
                return true;
            }
            cursor = entry.previous_response_id.as_deref();
        }
        false
    }

    pub fn reader(&self) -> HistoryReader<'_> {
        HistoryReader {
            store: self,
            access: None,
        }
    }

    #[cfg(test)]
    fn expand_history(
        &self,
        previous: Option<&str>,
        conversation: Option<&str>,
    ) -> Result<Vec<Value>, HistoryError> {
        self.reader().expand_history(previous, conversation)
    }

    fn read_history(
        &self,
        previous: Option<&str>,
        conversation: Option<&str>,
    ) -> Result<(Vec<Value>, HistoryAccess), HistoryError> {
        if previous.is_some() && conversation.is_some() {
            return Err(HistoryError::ConflictingIds);
        }
        let data = self.inner.lock().expect("session store poisoned");
        let now = now_ms();
        let mut access = HistoryAccess::default();
        if let Some(id) = conversation {
            if let Some(conv) = data
                .conversations
                .get(id)
                .filter(|c| self.live(c.last_access_unix_ms, now))
            {
                access.conversation = Some(Arc::clone(&conv.generation));
                return Ok((
                    conv.items.iter().map(|i| (*i.value).clone()).collect(),
                    access,
                ));
            }
            return Ok((Vec::new(), access));
        }
        let mut cursor = previous;
        let mut visited = HashSet::new();
        while let Some(id) = cursor {
            if !visited.insert(id) {
                return Err(HistoryError::Cycle);
            }
            if access.ancestors.len() >= MAX_CHAIN_DEPTH {
                return Err(HistoryError::TooDeep);
            }
            let entry = data
                .responses
                .get(id)
                .filter(|r| self.live(r.last_access_unix_ms, now))
                .ok_or_else(|| data.failure(id))?;
            access
                .ancestors
                .push((id.to_owned(), Arc::clone(&entry.generation)));
            cursor = entry.previous_response_id.as_deref();
        }
        let mut items = Vec::new();
        for (id, _) in access.ancestors.iter().rev() {
            let entry = &data.responses[id];
            items.extend(entry.input_items.iter().map(|i| (*i.value).clone()));
            items.extend(entry.output_items.iter().map(|i| (*i.value).clone()));
        }
        Ok((items, access))
    }

    fn live(&self, last: u128, now: u128) -> bool {
        self.ttl_ms != 0 && now.saturating_sub(last) <= self.ttl_ms
    }

    /// Commit only the history used by this successful response.
    pub fn record_response(&self, turn: &PendingTurn, response_obj: &Value) {
        if response_obj
            .get("status")
            .is_some_and(|status| status != "completed")
        {
            return;
        }
        let Some(resp_id) = response_obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let Some(raw_output) = response_obj.get("output").and_then(Value::as_array) else {
            return;
        };
        let output_items: Vec<Item> = if turn.store_enabled {
            raw_output
                .iter()
                .filter(|item| {
                    matches!(
                        item.get("type").and_then(Value::as_str),
                        Some("message" | "function_call" | "reasoning" | "web_search_call")
                    )
                })
                .cloned()
                .map(Item::from)
                .collect()
        } else {
            Vec::new()
        };

        let mut guard = self.inner.lock().expect("session store poisoned");
        let now = now_ms();
        let access = &turn.access;
        // Check the entire chain before changing any link. IDs can be reused
        // while an upstream request is in flight.
        if access.ancestors.iter().any(|(id, generation)| {
            !guard
                .responses
                .get(id)
                .is_some_and(|r| Arc::ptr_eq(generation, &r.generation))
        }) {
            if turn.store_enabled {
                guard.remember(resp_id, HistoryError::Evicted);
            }
            return;
        }
        if let Some(generation) = &access.conversation {
            let Some(conv) = turn
                .conversation_id
                .as_ref()
                .and_then(|id| guard.conversations.get_mut(id))
            else {
                if turn.store_enabled {
                    guard.remember(resp_id, HistoryError::Evicted);
                }
                return;
            };
            if !Arc::ptr_eq(generation, &conv.generation) {
                if turn.store_enabled {
                    guard.remember(resp_id, HistoryError::Evicted);
                }
                return;
            }
            conv.last_access_unix_ms = now;
        }
        let recency = guard.tick();
        if let Some(id) = &turn.conversation_id
            && access.conversation.is_some()
        {
            guard.conversations.get_mut(id).unwrap().recency = recency;
        }
        // Keep ancestors more recent than their dependent leaves, including
        // when multiple completions fall in the same millisecond.
        for (id, _) in &access.ancestors {
            let tick = guard.tick();
            let parent = guard.responses.get_mut(id).unwrap();
            parent.last_access_unix_ms = now;
            parent.recency = tick;
        }
        if !turn.store_enabled && access.ancestors.is_empty() && access.conversation.is_none() {
            return;
        }
        prune_expired(&mut guard, now, self.ttl_ms);
        if !turn.store_enabled {
            self.persist(&mut guard);
            return;
        }

        let response = StoredResponse {
            generation: Arc::default(),
            id: resp_id.to_owned(),
            previous_response_id: turn.previous_response_id.clone(),
            conversation_id: turn.conversation_id.clone(),
            input_items: turn.input_items.clone(),
            output_items: output_items.clone(),
            created_unix_ms: now,
            last_access_unix_ms: now,
            recency,
        };
        let chain_bytes = access
            .ancestors
            .iter()
            .map(|(id, _)| guard.responses[id].bytes())
            .sum::<usize>();
        if response.json_bytes() > self.max_entry_bytes
            || response.bytes() + chain_bytes > self.max_bytes
            || access.ancestors.len() >= self.max_entries
        {
            let replaced = guard.responses.remove(resp_id).is_some();
            guard.remember(
                resp_id,
                if access.ancestors.len() >= self.max_entries {
                    HistoryError::Evicted
                } else {
                    HistoryError::TooLarge
                },
            );
            if replaced || !access.ancestors.is_empty() || access.conversation.is_some() {
                self.persist(&mut guard);
            }
            return;
        }
        guard.responses.insert(resp_id.to_owned(), response);

        if let Some(conv_id) = &turn.conversation_id {
            // An older in-flight request may still hold an expired generation.
            // Start fresh when this request did not read that conversation.
            if guard
                .conversations
                .get(conv_id)
                .is_some_and(|c| !self.live(c.last_access_unix_ms, now))
            {
                guard.conversations.remove(conv_id);
            }
            let conv = guard
                .conversations
                .entry(conv_id.clone())
                .or_insert_with(|| StoredConversation {
                    generation: Arc::default(),
                    id: conv_id.clone(),
                    items: Vec::new(),
                    last_response_id: None,
                    last_access_unix_ms: now,
                    recency,
                });
            conv.recency = recency;
            conv.items.extend(turn.input_items.iter().cloned());
            conv.items.extend(output_items);
            if conv.items.len() > MAX_CONVERSATION_ITEMS {
                let overflow = conv.items.len() - MAX_CONVERSATION_ITEMS;
                conv.items.drain(0..overflow);
                conv.items.shrink_to_fit();
            }
            conv.last_response_id = Some(resp_id.to_owned());
            conv.last_access_unix_ms = now;
        }

        guard.enforce_limits(self.max_entries, self.max_bytes);

        self.persist(&mut guard);
    }

    fn persist(&self, state: &mut PersistedSessions) {
        let Some(path) = &self.persist_path else {
            return;
        };
        state.persistence_failed = false;
        if let Err(err) = write_persisted(path, state) {
            state.persistence_failed = true;
            crate::paths::write_stderr_line(format_args!("cannot write {}: {err}", path.display()));
        }
    }

    pub fn stats_json(&self) -> Value {
        let mut guard = self.inner.lock().expect("session store poisoned");
        let now = now_ms();
        prune_expired(&mut guard, now, self.ttl_ms);
        json!({
            "responses": guard.responses.values().filter(|r| self.live(r.last_access_unix_ms, now)).count(),
            "conversations": guard.conversations.values().filter(|c| self.live(c.last_access_unix_ms, now)).count(),
            "ttl_secs": self.ttl_ms / 1000,
            "max_entries": self.max_entries,
            "history_bytes": guard.bytes(),
            "max_bytes": self.max_bytes,
            "max_entry_bytes": self.max_entry_bytes,
            "persistence_failed": guard.persistence_failed,
            "persisted": self.persist_path.is_some(),
        })
    }
}

/// Parses a `/v1/responses` request body into a `PendingTurn` for post-response recording.
#[allow(dead_code)]
pub fn capture_request_turn(body: &Bytes) -> Option<PendingTurn> {
    let v: Value = serde_json::from_slice(body).ok()?;
    capture_request_turn_from_value(&v)
}

/// Captures a `/v1/responses` `PendingTurn` from an already-parsed JSON `Value`.
pub fn capture_request_turn_from_value(v: &Value) -> Option<PendingTurn> {
    let obj = v.as_object()?;
    let store_enabled = obj
        .get("store")
        .filter(|x| !x.is_null())
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let previous_response_id = obj
        .get("previous_response_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let conversation_id = extract_conversation_id(obj.get("conversation")).ok()?;
    let input_items = if store_enabled {
        normalize_input_items(obj.get("input")?)?
            .into_iter()
            .map(Item::from)
            .collect()
    } else {
        Vec::new()
    };
    Some(PendingTurn {
        store_enabled,
        previous_response_id,
        conversation_id,
        input_items,
        access: HistoryAccess::default(),
    })
}

pub fn extract_conversation_id(v: Option<&Value>) -> Result<Option<String>, ()> {
    let Some(val) = v.filter(|x| !x.is_null()) else {
        return Ok(None);
    };
    if let Some(s) = val.as_str() {
        if s.is_empty() {
            return Err(());
        }
        return Ok(Some(s.to_owned()));
    }
    let Some(obj) = val.as_object() else {
        return Err(());
    };
    if obj.len() != 1 {
        return Err(());
    }
    let Some(id) = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Err(());
    };
    Ok(Some(id.to_owned()))
}

pub fn normalize_input_items(input: &Value) -> Option<Vec<Value>> {
    if let Some(s) = input.as_str() {
        if s.is_empty() {
            return None;
        }
        return Some(vec![json!({
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": s}]
        })]);
    }
    let arr = input.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let mut cloned = item.clone();
        if let Some(obj) = cloned.as_object_mut()
            && !obj.contains_key("type")
            && obj.contains_key("role")
        {
            obj.insert("type".into(), json!("message"));
        }
        out.push(cloned);
    }
    Some(out)
}

fn prune_expired(state: &mut PersistedSessions, now: u128, ttl_ms: u128) {
    if ttl_ms == 0 {
        state.responses.clear();
        state.conversations.clear();
        return;
    }
    state.responses.retain(|_, v| {
        Arc::strong_count(&v.generation) > 1 || now.saturating_sub(v.last_access_unix_ms) <= ttl_ms
    });
    state.conversations.retain(|_, v| {
        Arc::strong_count(&v.generation) > 1 || now.saturating_sub(v.last_access_unix_ms) <= ttl_ms
    });
}

impl StoredResponse {
    fn json_bytes(&self) -> usize {
        array_bytes(&self.input_items) + array_bytes(&self.output_items)
    }

    fn bytes(&self) -> usize {
        512 + 2 * self.id.len()
            + self.previous_response_id.as_ref().map_or(0, String::len)
            + self.conversation_id.as_ref().map_or(0, String::len)
            + self
                .input_items
                .iter()
                .chain(&self.output_items)
                .map(|i| i.bytes)
                .sum::<usize>()
    }
}

impl StoredConversation {
    fn bytes(&self) -> usize {
        512 + 2 * self.id.len()
            + self.last_response_id.as_ref().map_or(0, String::len)
            + self.items.iter().map(|i| i.bytes).sum::<usize>()
    }
}

impl PersistedSessions {
    fn tick(&mut self) -> u64 {
        self.clock = self.clock.saturating_add(1);
        self.clock
    }

    // Bounded, process-local diagnostics. Never retain arbitrary IDs or payloads.
    fn remember(&mut self, id: &str, error: HistoryError) {
        if self.failures.len() == MAX_FAILURES {
            self.failures.pop_front();
        }
        self.failures.push_back((Sha256::digest(id).into(), error));
    }

    fn failure(&self, id: &str) -> HistoryError {
        let key: [u8; 32] = Sha256::digest(id).into();
        self.failures
            .iter()
            .rev()
            .find(|(digest, _)| *digest == key)
            .map_or(HistoryError::Missing, |(_, error)| *error)
    }

    fn bytes(&self) -> usize {
        self.responses
            .values()
            .map(StoredResponse::bytes)
            .sum::<usize>()
            + self
                .conversations
                .values()
                .map(StoredConversation::bytes)
                .sum::<usize>()
    }

    fn enforce_limits(&mut self, max_entries: usize, max_bytes: usize) {
        let mut bytes = self.bytes();
        if self.responses.len() <= max_entries
            && self.conversations.len() <= max_entries
            && bytes <= max_bytes
        {
            return;
        }
        let mut oldest = self
            .responses
            .iter()
            .map(|(id, r)| (r.recency, r.last_access_unix_ms, true, id.clone()))
            .chain(
                self.conversations
                    .iter()
                    .map(|(id, c)| (c.recency, c.last_access_unix_ms, false, id.clone())),
            )
            .collect::<Vec<_>>();
        oldest.sort_unstable();
        for (_, _, response, id) in oldest {
            if response && (bytes > max_bytes || self.responses.len() > max_entries) {
                bytes -= self.responses.remove(&id).unwrap().bytes();
                self.remember(&id, HistoryError::Evicted);
            } else if !response && (bytes > max_bytes || self.conversations.len() > max_entries) {
                bytes -= self.conversations.remove(&id).unwrap().bytes();
            }
        }
    }
}

fn load_persisted(path: &Path) -> Option<PersistedSessions> {
    let file = fs::File::open(path).ok()?;
    serde_json::from_reader(io::BufReader::new(file)).ok()
}

fn write_persisted(path: &Path, state: &PersistedSessions) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    if !dir.is_dir() {
        if dir.file_name().is_some_and(|n| n == "nonexistent") {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "session directory unavailable",
            ));
        }
        fs::create_dir_all(dir)?;
    }
    crate::paths::write_atomic_with(path, false, Some(0o600), |tmp| {
        let mut writer = io::BufWriter::new(tmp);
        serde_json::to_writer(&mut writer, state)?;
        writer.flush()
    })
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg_out(text: &str) -> Value {
        json!({
            "type": "message",
            "id": "msg_1",
            "status": "completed",
            "role": "assistant",
            "content": [{"type": "output_text", "text": text, "annotations": []}]
        })
    }

    #[test]
    fn chains_previous_response_id_and_conversations_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("responses-sessions.json");
        #[cfg(unix)]
        {
            fs::write(dir.path().join("session data"), b"{}").unwrap();
            std::os::unix::fs::symlink("session data", &path).unwrap();
        }
        let store = SessionStore::open(SessionConfig {
            ttl: Duration::from_secs(600),
            max_entries: 16,
            persist_path: Some(path.clone()),
            ..Default::default()
        });

        let turn1 = capture_request_turn(
            &json!({"model": "gpt-5.5", "input": "secret is 42", "store": true})
                .to_string()
                .into(),
        )
        .unwrap();
        store.record_response(
            &turn1,
            &json!({"id": "resp_1", "output": [msg_out("noted")]}),
        );

        let turn2 = capture_request_turn(
            &json!({
                "model": "gpt-5.5",
                "previous_response_id": "resp_1",
                "input": "repeat secret"
            })
            .to_string()
            .into(),
        )
        .unwrap();
        let hist = store.expand_history(Some("resp_1"), None).unwrap();
        #[cfg(unix)]
        assert!(path.is_symlink());
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0]["role"], "user");
        assert_eq!(hist[1]["role"], "assistant");
        store.record_response(&turn2, &json!({"id": "resp_2", "output": [msg_out("42")]}));

        // Reload from disk and verify chain of length 2 expands to 4 items.
        let reloaded = SessionStore::open(SessionConfig {
            ttl: Duration::from_secs(600),
            max_entries: 16,
            persist_path: Some(path),
            ..Default::default()
        });
        let hist2 = reloaded.expand_history(Some("resp_2"), None).unwrap();
        assert_eq!(hist2.len(), 4);
        assert_eq!(hist2[3]["content"][0]["text"], "42");

        // Unknown previous_response_id fails closed.
        assert_eq!(
            reloaded.expand_history(Some("resp_unknown"), None),
            Err(HistoryError::Missing)
        );

        // Conversation accumulates across turns.
        let conv_t1 = capture_request_turn(
            &json!({"model": "m", "conversation": {"id": "conv_a"}, "input": "hi"})
                .to_string()
                .into(),
        )
        .unwrap();
        assert!(
            reloaded
                .expand_history(None, Some("conv_a"))
                .unwrap()
                .is_empty()
        );
        reloaded.record_response(
            &conv_t1,
            &json!({"id": "resp_c1", "output": [msg_out("hello")]}),
        );
        let conv_hist = reloaded.expand_history(None, Some("conv_a")).unwrap();
        assert_eq!(conv_hist.len(), 2);
        assert_eq!(conv_hist[1]["content"][0]["text"], "hello");
    }

    #[test]
    fn non_storing_completion_persists_only_accessed_ancestors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        let cfg = SessionConfig {
            persist_path: Some(path.clone()),
            ..Default::default()
        };
        let store = SessionStore::open(cfg.clone());
        for (id, parent) in [
            ("root", None),
            ("main", Some("root")),
            ("branch", Some("root")),
        ] {
            let turn = capture_request_turn_from_value(&json!({
                "input": id, "previous_response_id": parent
            }))
            .unwrap();
            store.record_response(&turn, &json!({"id": id, "output": [msg_out(id)]}));
        }
        // Backdate the snapshot without sleeps. Only the accessed chain should
        // survive reopening with a shorter TTL.
        let mut saved = load_persisted(&path).unwrap();
        let old = now_ms() - 120_000;
        for entry in saved.responses.values_mut() {
            entry.last_access_unix_ms = old;
        }
        write_persisted(&path, &saved).unwrap();
        let store = SessionStore::open(cfg.clone());
        let mut turn = capture_request_turn_from_value(&json!({
            "input": "private input", "store": false, "previous_response_id": "main"
        }))
        .unwrap();
        let mut reader = store.reader();
        let expected = reader.expand_history(Some("main"), None).unwrap();
        reader.attach(&mut turn);
        assert_eq!(
            load_persisted(&path).unwrap().responses["root"].last_access_unix_ms,
            old
        );
        let reply = json!({"id": "private", "output": [msg_out("private reply")]});
        // A failed atomic write must not mark the refresh as persisted.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        store.record_response(&turn, &reply);
        assert!(path.is_dir());
        assert_eq!(store.stats_json()["persistence_failed"], true);
        fs::remove_dir(&path).unwrap();
        store.record_response(&turn, &reply);
        assert_eq!(store.stats_json()["persistence_failed"], false);
        let stored = fs::read_to_string(&path).unwrap();
        assert!(!stored.contains("private"));
        let reloaded = SessionStore::open(SessionConfig {
            ttl: Duration::from_secs(60),
            ..cfg
        });
        assert_eq!(
            reloaded.expand_history(Some("main"), None).unwrap(),
            expected
        );
        assert_eq!(
            reloaded.expand_history(Some("branch"), None),
            Err(HistoryError::Missing)
        );

        // A native response did not use this local history.
        turn.access = HistoryAccess::default();
        fs::remove_file(&path).unwrap();
        store.record_response(&turn, &reply);
        assert!(!path.exists());
    }

    fn begin(store: &SessionStore, request: Value) -> PendingTurn {
        let mut turn = capture_request_turn_from_value(&request).unwrap();
        let mut reader = store.reader();
        reader
            .expand_history(
                turn.previous_response_id.as_deref(),
                turn.conversation_id.as_deref(),
            )
            .unwrap();
        reader.attach(&mut turn);
        turn
    }

    #[test]
    fn unsuccessful_reports_do_not_leak_access_into_other_snapshots() {
        use crate::usage::{Chunk, Report};
        use axum::http::StatusCode;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        let store = Arc::new(SessionStore::open(SessionConfig {
            persist_path: Some(path.clone()),
            ..Default::default()
        }));
        for (id, parent) in [("a", None), ("aa", Some("a")), ("b", None)] {
            let turn = begin(&store, json!({"input":id, "previous_response_id":parent}));
            store.record_response(&turn, &json!({"id":id, "output":[msg_out(id)]}));
        }
        let old = now_ms() - 120_000;
        {
            let mut data = store.inner.lock().unwrap();
            for entry in data.responses.values_mut() {
                entry.last_access_unix_ms = old;
            }
            store.persist(&mut data);
        }
        let before = fs::read(&path).unwrap();
        let success = begin(
            &store,
            json!({"input":"private","previous_response_id":"b","store":false}),
        );
        for (http, status, eof, failed) in [
            (500, "completed", true, false),
            (200, "completed", false, false),
            (200, "completed", true, true),
            (200, "incomplete", true, false),
            (200, "failed", true, false),
            (200, "cancelled", true, false),
        ] {
            let turn = begin(
                &store,
                json!({"input":"private","previous_response_id":"aa","store":false}),
            );
            let mut report = Report::new(
                "/bridge/v1/responses",
                StatusCode::from_u16(http).unwrap(),
                None,
                None,
                false,
            )
            .with_session_capture(Arc::clone(&store), turn);
            let mut chunk = Chunk::from(Bytes::from_static(b"event"));
            chunk.completed_response = Some(json!({"id":"private","status":status,"output":[]}));
            report.observe(&chunk);
            if eof {
                report.eof();
            }
            if failed {
                report.failed();
            }
        }
        assert_eq!(fs::read(&path).unwrap(), before);
        store.record_response(&success, &json!({"id":"private","output":[]}));
        let disk = load_persisted(&path).unwrap();
        assert_eq!(disk.responses["a"].last_access_unix_ms, old);
        assert_eq!(disk.responses["aa"].last_access_unix_ms, old);
        assert!(disk.responses["b"].last_access_unix_ms > old);
        let restarted = SessionStore::open(SessionConfig {
            ttl: Duration::from_secs(60),
            persist_path: Some(path),
            ..Default::default()
        });
        assert_eq!(
            restarted.expand_history(Some("aa"), None),
            Err(HistoryError::Missing)
        );
        assert!(restarted.expand_history(Some("b"), None).is_ok());
    }

    #[test]
    fn slow_completion_preserves_only_the_validated_generation() {
        let store = SessionStore::open(Default::default());
        let root = begin(&store, json!({"input":"original"}));
        store.record_response(&root, &json!({"id":"root","output":[]}));
        let slow = begin(
            &store,
            json!({"input":"slow","previous_response_id":"root"}),
        );
        store
            .inner
            .lock()
            .unwrap()
            .responses
            .get_mut("root")
            .unwrap()
            .last_access_unix_ms = 0;
        assert_eq!(store.stats_json()["responses"], 0);
        assert_eq!(
            store.expand_history(Some("root"), None),
            Err(HistoryError::Missing)
        );
        store.record_response(&slow, &json!({"id":"child","output":[]}));
        assert_eq!(store.expand_history(Some("child"), None).unwrap().len(), 2);

        let stale = begin(
            &store,
            json!({"input":"stale","previous_response_id":"child"}),
        );
        store.record_response(&root, &json!({"id":"root","output":[]}));
        let old = now_ms() - 5000;
        for entry in store.inner.lock().unwrap().responses.values_mut() {
            entry.last_access_unix_ms = old;
        }
        store.record_response(&stale, &json!({"id":"wrong","output":[]}));
        let data = store.inner.lock().unwrap();
        assert!(!data.responses.contains_key("wrong"));
        assert!(
            data.responses
                .values()
                .all(|r| r.last_access_unix_ms == old)
        );
    }

    #[test]
    fn non_storing_conversation_never_appends_private_items() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        let store = SessionStore::open(SessionConfig {
            persist_path: Some(path.clone()),
            ..Default::default()
        });
        let first = begin(&store, json!({"input":"initial","conversation":"c"}));
        store.record_response(&first, &json!({"id":"r","output":[msg_out("ok")]}));
        let old = now_ms() - 5000;
        store
            .inner
            .lock()
            .unwrap()
            .conversations
            .get_mut("c")
            .unwrap()
            .last_access_unix_ms = old;
        let private = begin(
            &store,
            json!({"input":"private","conversation":"c","store":false}),
        );
        assert_eq!(
            store.inner.lock().unwrap().conversations["c"].last_access_unix_ms,
            old
        );
        store.record_response(
            &private,
            &json!({"id":"private","output":[msg_out("private")]}),
        );
        let disk = load_persisted(&path).unwrap();
        assert_eq!(disk.conversations["c"].items.len(), 2);
        assert!(disk.conversations["c"].last_access_unix_ms > old);
        assert!(!fs::read_to_string(&path).unwrap().contains("private"));
    }

    #[test]
    fn rejected_chains_leave_all_access_times_untouched() {
        let store = SessionStore::open(SessionConfig::default());
        let mut previous = None;
        for i in 1..=MAX_CHAIN_DEPTH + 1 {
            let turn = capture_request_turn_from_value(&json!({
                "input": "hello", "previous_response_id": previous
            }))
            .unwrap();
            let id = format!("r{i}");
            store.record_response(&turn, &json!({"id":id, "output":[msg_out("ok")]}));
            previous = Some(id);
        }
        let request = |id: &str| {
            crate::bridge::responses_request_with_sessions_from_value(
                &json!({"model":"m", "previous_response_id":id, "input":"next", "store":false}),
                Some(&mut store.reader()),
            )
        };
        assert_eq!(store.expand_history(Some("r64"), None).unwrap().len(), 128);
        let old = now_ms() - 10_000;
        {
            let mut state = store.inner.lock().unwrap();
            for entry in state.responses.values_mut() {
                entry.last_access_unix_ms = old;
            }
        }
        let (code, detail) = request("r65").unwrap_err();
        assert_eq!(code, "previous_response_chain_too_deep");
        assert!(detail.contains("64 ancestors"));
        assert_eq!(
            request("unknown").unwrap_err().0,
            "unsupported_stateful_responses"
        );
        for (parent, err) in [
            ("missing", HistoryError::Missing),
            ("r2", HistoryError::Cycle),
        ] {
            {
                let mut state = store.inner.lock().unwrap();
                let root = state.responses.get_mut("r1").unwrap();
                root.previous_response_id = Some(parent.into());
            }
            assert_eq!(store.expand_history(Some("r2"), None), Err(err));
        }
        let state = store.inner.lock().unwrap();
        assert!(
            state
                .responses
                .values()
                .all(|r| r.last_access_unix_ms == old)
        );
    }

    #[test]
    fn exact_turn_limit_counts_filtered_output_and_normalized_input() {
        let input = json!({"input":"hello\nworld"});
        let output = msg_out("answer");
        let limit = serde_json::to_vec(&normalize_input_items(&input["input"]).unwrap())
            .unwrap()
            .len()
            + serde_json::to_vec(&[&output]).unwrap().len();
        for cap in [limit - 1, limit] {
            let store = SessionStore::open(SessionConfig {
                max_entry_bytes: cap,
                ..Default::default()
            });
            let turn = begin(&store, input.clone());
            store.record_response(
                &turn,
                &json!({"id":"root","output":[output,{"type":"ignored"}]}),
            );
            let result = store.expand_history(Some("root"), None);
            if cap < limit {
                assert_eq!(result, Err(HistoryError::TooLarge));
            } else {
                assert_eq!(result.unwrap().len(), 2);
            }
        }
    }

    #[test]
    fn successful_reads_refresh_lru_and_bounded_failures_do_not_keep_payloads() {
        let store = SessionStore::open(SessionConfig {
            max_bytes: 32 * 1024,
            ..Default::default()
        });
        let input = "x".repeat(10_000);
        for id in ["first", "second", "third"] {
            let turn = begin(&store, json!({"input":input}));
            store.record_response(&turn, &json!({"id":id,"output":[]}));
            if id == "second" {
                let read = begin(
                    &store,
                    json!({"input":"read","previous_response_id":"first","store":false}),
                );
                store.record_response(&read, &json!({"id":"private","output":[]}));
            }
            assert!(store.stats_json()["history_bytes"].as_u64().unwrap() <= 32 * 1024);
        }
        assert!(store.expand_history(Some("first"), None).is_ok());
        assert_eq!(
            store.expand_history(Some("second"), None),
            Err(HistoryError::Evicted)
        );
        assert!(store.expand_history(Some("third"), None).is_ok());
        let mut data = store.inner.lock().unwrap();
        for i in 0..=MAX_FAILURES {
            data.remember(&i.to_string(), HistoryError::TooLarge);
        }
        assert_eq!(data.failures.len(), MAX_FAILURES);
        assert_eq!(data.failure("0"), HistoryError::Missing);
    }

    #[test]
    fn large_history_shares_conversation_items_and_respects_restart_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let cfg = SessionConfig {
            persist_path: Some(path.clone()),
            ..Default::default()
        };
        let text = "x".repeat(5 << 20);
        {
            let store = SessionStore::open(cfg.clone());
            let turn = begin(&store, json!({"input":text,"conversation":"conv"}));
            store.record_response(&turn, &json!({"id":"root","output":[msg_out("reply")]}));
            let data = store.inner.lock().unwrap();
            assert!(Arc::ptr_eq(
                &data.responses["root"].input_items[0].value,
                &data.conversations["conv"].items[0].value
            ));
            assert!(data.bytes() > 10 << 20);
        }
        let memory_only = SessionStore::open(Default::default());
        assert_eq!(
            memory_only.expand_history(Some("root"), None),
            Err(HistoryError::Missing)
        );
        let store = SessionStore::open(cfg.clone());
        assert!(store.expand_history(Some("root"), None).unwrap()[0]["content"][0]["text"] == text);
        assert_eq!(store.expand_history(None, Some("conv")).unwrap().len(), 2);
        let reduced = SessionStore::open(SessionConfig {
            max_bytes: 6 << 20,
            ..cfg
        });
        assert!(reduced.expand_history(Some("root"), None).is_ok());
        assert!(
            reduced
                .expand_history(None, Some("conv"))
                .unwrap()
                .is_empty()
        );
        assert!(reduced.stats_json()["history_bytes"].as_u64().unwrap() <= 6 << 20);
    }

    #[test]
    fn enforces_max_entries_and_ttl() {
        let store = SessionStore::open(SessionConfig {
            ttl: Duration::from_secs(600),
            max_entries: 2,
            ..Default::default()
        });
        for i in 1..=3 {
            let turn = capture_request_turn(
                &json!({"model": "m", "input": format!("t{i}")})
                    .to_string()
                    .into(),
            )
            .unwrap();
            store.record_response(
                &turn,
                &json!({"id": format!("resp_{i}"), "output": [msg_out("ok")]}),
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(store.expand_history(Some("resp_1"), None).is_err());
        assert!(store.expand_history(Some("resp_2"), None).is_ok());
        assert!(store.expand_history(Some("resp_3"), None).is_ok());

        // Zero TTL immediately expires entries.
        let zero_ttl = SessionStore::open(SessionConfig {
            ttl: Duration::ZERO,
            max_entries: 8,
            ..Default::default()
        });
        let turn =
            capture_request_turn(&json!({"model": "m", "input": "x"}).to_string().into()).unwrap();
        zero_ttl.record_response(&turn, &json!({"id": "resp_exp", "output": [msg_out("ok")]}));
        assert!(zero_ttl.expand_history(Some("resp_exp"), None).is_err());
    }
}
