use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::http::{HeaderMap, header};

use crate::{digest, usage::Tokens};

pub const HEADER: &str = "x-magpie-task-id";
const CAPACITY: usize = 4096;
type Key = [u8; 32];

pub type Rejection = (&'static str, u64, u64, &'static str);

/// A task's ledger key (ID scoped by client credentials) and its raw ID.
pub type TaskId = (Key, String);

pub fn label(headers: &HeaderMap) -> Result<Option<String>, ()> {
    let mut values = headers
        .get_all(HEADER)
        .iter()
        .chain(headers.get_all(crate::legacy::LEGACY_TASK_HEADER).iter());
    let Some(id) = values.next() else {
        return Ok(None);
    };
    let id = id.as_bytes();
    if values.next().is_some()
        || !(1..=64).contains(&id.len())
        || !id
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(byte))
    {
        return Err(());
    }
    Ok(Some(String::from_utf8_lossy(id).into_owned()))
}

/// Share the task and duplicate budgets across clients of the same verified
/// caller. Unmanaged clients retain their existing credential scope.
pub fn caller_scope(headers: &HeaderMap, caller: Option<&crate::share::CallerKey>) -> Key {
    if let Some(caller) = caller {
        return digest(&[caller.key_hash.as_bytes()]);
    }
    let field = |name| {
        headers
            .get(name)
            .map_or(&[][..], |value: &axum::http::HeaderValue| value.as_bytes())
    };
    digest(&[field(header::AUTHORIZATION.as_str()), field("x-api-key")])
}

pub fn scoped_id_with_display(scope: &Key, raw: &str, display: String) -> TaskId {
    (digest(&[scope, raw.as_bytes()]), display)
}

#[derive(Default)]
pub struct Ledger {
    next_number: AtomicUsize,
    tasks: Mutex<HashMap<Key, Totals>>,
}

#[derive(Clone, Copy)]
pub struct Ticket {
    debit_bytes: u64,
    key: Key,
    pub number: usize,
    pub requests: u64,
    pub input_bytes: u64,
}

#[derive(Default)]
struct Totals {
    id: String,
    number: usize,
    requests: u64,
    input_bytes: u64,
    output_bytes: u64,
    tokens: Tokens,
    cost_usd: f64,
    cache_saved_usd: f64,
    unpriced_requests: u64,
}

impl Ledger {
    fn check(
        tasks: &HashMap<Key, Totals>,
        key: Key,
        input_bytes: u64,
        max_requests: u64,
        max_bytes: u64,
    ) -> Result<(u64, u64), Rejection> {
        let count = tasks.len();
        let current = tasks.get(&key);
        if current.is_none() && count == CAPACITY {
            return Err((
                "task_tracker_capacity",
                (CAPACITY + 1) as u64,
                CAPACITY as u64,
                "tasks",
            ));
        }
        let requests = current.map_or(1, |task| task.requests + 1);
        if requests > max_requests {
            return Err(("task_requests_exceeded", requests, max_requests, "requests"));
        }
        let input_bytes = current.map_or(input_bytes, |task| task.input_bytes + input_bytes);
        if input_bytes > max_bytes {
            return Err(("task_input_bytes_exceeded", input_bytes, max_bytes, "bytes"));
        }

        Ok((requests, input_bytes))
    }

    // A header-only rejection must never debit the task. Admission checks
    // again under the same lock after reading and transforming the body.
    pub fn preflight(
        &self,
        task: &TaskId,
        input_bytes: u64,
        max_requests: u64,
        max_bytes: u64,
    ) -> Result<(), Rejection> {
        let tasks = self.tasks.lock().expect("task ledger poisoned");
        Self::check(&tasks, task.0, input_bytes, max_requests, max_bytes).map(|_| ())
    }

    pub fn admit(
        &self,
        task: Option<&TaskId>,
        input_bytes: u64,
        max_requests: u64,
        max_bytes: u64,
        check_duplicate: impl FnOnce() -> Result<(), Rejection>,
    ) -> Result<Option<Ticket>, Rejection> {
        let Some((key, id)) = task else {
            check_duplicate()?;
            return Ok(None);
        };
        let key = *key;

        let mut tasks = self.tasks.lock().expect("task ledger poisoned");
        let debit_bytes = input_bytes;
        let (requests, input_bytes) =
            Self::check(&tasks, key, input_bytes, max_requests, max_bytes)?;
        check_duplicate()?;
        let task = tasks.entry(key).or_insert_with(|| Totals {
            id: id.clone(),
            number: self.next_number.fetch_add(1, Ordering::Relaxed) + 1,
            ..Totals::default()
        });
        task.requests = requests;
        task.input_bytes = input_bytes;
        Ok(Some(Ticket {
            debit_bytes,
            key,
            number: task.number,
            requests,
            input_bytes,
        }))
    }

    // Ticket.input_bytes is a cumulative snapshot, not this request's debit.
    pub fn release(&self, ticket: Ticket) {
        let mut tasks = self.tasks.lock().expect("task ledger poisoned");
        if let Some(task) = tasks.get_mut(&ticket.key) {
            task.requests = task.requests.saturating_sub(1);
            task.input_bytes = task.input_bytes.saturating_sub(ticket.debit_bytes);
            // A rejected task must not occupy a bounded tracker slot forever.
            if task.requests == 0 {
                tasks.remove(&ticket.key);
            }
        }
    }

    pub fn record_output(&self, ticket: Ticket, bytes: u64, tokens: Tokens) -> (u64, Tokens) {
        self.record_usage(ticket, bytes, tokens, 0.0, 0.0, false)
    }

    pub fn record_usage(
        &self,
        ticket: Ticket,
        bytes: u64,
        tokens: Tokens,
        cost_usd: f64,
        cache_saved_usd: f64,
        unpriced: bool,
    ) -> (u64, Tokens) {
        let mut tasks = self.tasks.lock().expect("task ledger poisoned");
        let task = tasks.get_mut(&ticket.key).expect("admitted task exists");
        task.output_bytes = task.output_bytes.saturating_add(bytes);
        task.tokens.add(tokens);
        task.cost_usd += cost_usd;
        task.cache_saved_usd += cache_saved_usd;
        if unpriced {
            task.unpriced_requests = task.unpriced_requests.saturating_add(1);
        }
        (task.output_bytes, task.tokens)
    }

    /// Per-task usage against the configured limits, oldest task first.
    /// When `privacy` is provided, sensitive task labels are redacted for display
    /// without altering the internal per-task budget keys.
    pub fn snapshot(
        &self,
        max_requests: u64,
        max_bytes: u64,
        privacy: Option<&crate::privacy::PrivacyVault>,
    ) -> Vec<serde_json::Value> {
        let tasks = self.tasks.lock().expect("task ledger poisoned");
        let mut rows: Vec<_> = tasks.values().collect();
        rows.sort_by_key(|task| task.number);
        let budget = |used: u64, limit: u64| {
            serde_json::json!({
                "used": used,
                "limit": limit,
                "remaining": limit.saturating_sub(used),
            })
        };
        let pct = |used: u64, limit: u64| -> f64 {
            if limit > 0 {
                (((used as f64 / limit as f64) * 1000.0).round() / 10.0).clamp(0.0, 100.0)
            } else {
                0.0
            }
        };
        rows.into_iter()
            .map(|task| {
                let in_tok = task.tokens.input().unwrap_or(0);
                let out_tok = task.tokens.output().unwrap_or(0);
                let total_tok = in_tok.saturating_add(out_tok);
                let display_id = privacy
                    .map(|vault| vault.redact_display(&task.id))
                    .unwrap_or_else(|| task.id.clone());
                serde_json::json!({
                    "id": display_id,
                    "number": task.number,
                    "requests": budget(task.requests, max_requests),
                    "requests_used_percent": pct(task.requests, max_requests),
                    "input_bytes": budget(task.input_bytes, max_bytes),
                    "input_bytes_used_percent": pct(task.input_bytes, max_bytes),
                    "output_bytes": task.output_bytes,
                    "model_tokens": task.tokens.json(),
                    "cache_read_tokens": task.tokens.cache_read().unwrap_or(0),
                    "cache_write_tokens": task.tokens.cache_write().unwrap_or(0),
                    "total_tokens": total_tok,
                    "cost_usd": (task.cost_usd * 1_000_000.0).round() / 1_000_000.0,
                    "cache_saved_usd": (task.cache_saved_usd * 1_000_000.0).round() / 1_000_000.0,
                    "unpriced_requests": task.unpriced_requests,
                })
            })
            .collect()
    }
}
