//! Opt-in tool fragment projection, per-choice identity checks and bounded buffering.
use super::{Action, Chunk, INVALID, MAX_EVENT_BYTES, Result, Worker, event_body, replace_data};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

const MAX_TOOL_CHOICES: usize = 64;
const MAX_TOOL_CALLS: usize = 256;
const MAX_TOOL_ID_BYTES: usize = 1024;
const MAX_TOOL_NAME_BYTES: usize = 1024;
const MAX_TOOL_TYPE_BYTES: usize = 64;
const MAX_FINISH_REASON_BYTES: usize = 64;
const MAX_HELD_TOOL_EVENTS: usize = 8192;
const MAX_HELD_TOOL_FRAGMENTS: usize = 32_768;
const MAX_HELD_TOOL_BYTES: usize = MAX_EVENT_BYTES;

#[derive(Clone, Default)]
struct SlotIdentity {
    id: Option<String>,
    name: Option<String>,
    kind: Option<String>,
    substantive: bool,
}

#[derive(Clone)]
struct ObservedFragment {
    index: Option<u32>,
    id: Option<String>,
    name: Option<String>,
    kind: Option<String>,
    arg_bytes: usize,
    raw_projected: Value,
}

impl ObservedFragment {
    fn is_substantive(&self) -> bool {
        self.id.is_some() || self.name.is_some() || self.arg_bytes > 0
    }
}

#[derive(Clone, Default)]
struct ChoiceHold {
    events: usize,
    fragments: usize,
    held_bytes: usize,
    substantive_fragments: usize,
    max_calls: usize,
    by_index: BTreeMap<u32, SlotIdentity>,
    saw_missing_index: bool,
    required_ids: BTreeSet<String>,
    observed_pairs: BTreeSet<(String, String)>,
    ids_without_name: BTreeSet<String>,
    names_without_id: BTreeSet<String>,
    observed_types: BTreeSet<String>,
    saw_fully_anonymous: bool,
}

impl ChoiceHold {
    fn has_substantive(&self) -> bool {
        self.substantive_fragments > 0
    }

    fn observe_event(&mut self, fragments: &[ObservedFragment]) {
        if fragments.is_empty() {
            return;
        }
        self.events = self.events.saturating_add(1);
        for frag in fragments {
            let prior_fragments = self.fragments;
            self.fragments = self.fragments.saturating_add(1);
            self.held_bytes = self
                .held_bytes
                .saturating_add(frag.arg_bytes)
                .saturating_add(frag.id.as_ref().map_or(0, String::len))
                .saturating_add(frag.name.as_ref().map_or(0, String::len))
                .saturating_add(frag.kind.as_ref().map_or(0, String::len));
            if let Some(kind) = &frag.kind {
                self.observed_types.insert(kind.clone());
            }
            if frag.is_substantive() {
                self.substantive_fragments = self.substantive_fragments.saturating_add(1);
            }
            match frag.index {
                Some(idx) => {
                    let is_new_slot = !self.by_index.contains_key(&idx);
                    let slot = self.by_index.entry(idx).or_default();
                    let slot_had_id = slot.id.is_some();
                    let slot_had_name = slot.name.is_some();
                    if !slot_had_id && let Some(id) = &frag.id {
                        slot.id = Some(id.clone());
                        self.required_ids.insert(id.clone());
                    }
                    if !slot_had_name && let Some(name) = &frag.name {
                        slot.name = Some(name.clone());
                    }
                    if slot.kind.is_none()
                        && let Some(kind) = &frag.kind
                    {
                        slot.kind = Some(kind.clone());
                    }
                    if frag.is_substantive() {
                        slot.substantive = true;
                        if slot.id.is_none() && slot.name.is_none() {
                            self.saw_fully_anonymous = true;
                        }
                    }
                    // The provider can send the ID and name in separate frames.
                    // Observe the assembled identity even if later deltas omit the index.
                    match (&slot.id, &slot.name) {
                        (Some(id), Some(name)) => {
                            self.observed_pairs.insert((id.clone(), name.clone()));
                        }
                        (Some(id), None) => {
                            self.ids_without_name.insert(id.clone());
                        }
                        (None, Some(name)) => {
                            self.names_without_id.insert(name.clone());
                        }
                        _ => {}
                    }
                    if is_new_slot || (self.saw_missing_index && frag.is_substantive()) {
                        self.max_calls = self.max_calls.saturating_add(1);
                    }
                }
                None => {
                    self.saw_missing_index = true;
                    match (&frag.id, &frag.name) {
                        (Some(id), Some(name)) => {
                            self.observed_pairs.insert((id.clone(), name.clone()));
                        }
                        (Some(id), None) => {
                            self.ids_without_name.insert(id.clone());
                        }
                        (None, Some(name)) => {
                            self.names_without_id.insert(name.clone());
                        }
                        (None, None) => {}
                    }
                    if let Some(id) = &frag.id {
                        self.required_ids.insert(id.clone());
                        self.max_calls = self.max_calls.saturating_add(1);
                    } else if prior_fragments == 0 {
                        // Only the first fragment on a choice can open a no-index, no-id call;
                        // subsequent no-index, no-id fragments continue the open hold.
                        self.max_calls = self.max_calls.saturating_add(1);
                        if frag.name.is_none() && frag.is_substantive() {
                            self.saw_fully_anonymous = true;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct ToolCallBudget {
    by_choice: BTreeMap<Option<u32>, ChoiceHold>,
}

impl ToolCallBudget {
    pub(super) fn has_unreleased_holds(&self) -> bool {
        self.by_choice.values().any(ChoiceHold::has_substantive)
    }

    fn has_substantive_hold(&self, choice_key: Option<u32>) -> bool {
        self.by_choice
            .get(&choice_key)
            .is_some_and(ChoiceHold::has_substantive)
    }

    fn merged_for(&self, choice_key: Option<u32>, current: &[ObservedFragment]) -> ChoiceHold {
        let mut merged = self.by_choice.get(&choice_key).cloned().unwrap_or_default();
        merged.observe_event(current);
        merged
    }

    fn record_hold(
        &mut self,
        choice_key: Option<u32>,
        fragments: &[ObservedFragment],
    ) -> Result<()> {
        if fragments.is_empty() {
            return Ok(());
        }
        if !self.by_choice.contains_key(&choice_key) && self.by_choice.len() >= MAX_TOOL_CHOICES {
            return Err(INVALID);
        }
        self.by_choice
            .entry(choice_key)
            .or_default()
            .observe_event(fragments);
        let (mut total_events, mut total_fragments, mut total_held_bytes) =
            (0usize, 0usize, 0usize);
        for entry in self.by_choice.values() {
            total_events = total_events.saturating_add(entry.events);
            total_fragments = total_fragments.saturating_add(entry.fragments);
            total_held_bytes = total_held_bytes.saturating_add(entry.held_bytes);
        }
        if total_events > MAX_HELD_TOOL_EVENTS
            || total_fragments > MAX_HELD_TOOL_FRAGMENTS
            || total_held_bytes > MAX_HELD_TOOL_BYTES
        {
            return Err(INVALID);
        }
        Ok(())
    }

    fn clear_choice(&mut self, choice_key: Option<u32>) {
        self.by_choice.remove(&choice_key);
    }
}

struct ChoiceMeta {
    choice_key: Option<u32>,
    had_tool_calls: bool,
    observed_fragments: Vec<ObservedFragment>,
    has_finish: bool,
}

impl Worker {
    pub(super) async fn edit_tool_calls(&mut self, chunk: &mut Chunk) -> Result<Action> {
        let Some(body) = event_body(chunk)? else {
            if is_done_frame(&chunk.bytes) && self.budget.has_unreleased_holds() {
                return Err(INVALID);
            }
            return Ok(Action::Keep);
        };
        if body.get("error").is_some_and(|e| !e.is_null())
            || (body.get("choices").is_none_or(Value::is_null)
                && body.get("usage").is_some_and(Value::is_object))
        {
            return Ok(Action::Keep);
        }
        let choices = body
            .get("choices")
            .and_then(Value::as_array)
            .ok_or(INVALID)?;
        if choices.is_empty() {
            return Ok(Action::Keep);
        }
        let (projected, metas, any_tool_calls, any_finish) = project_tool_call_choices(choices)?;
        if !any_tool_calls && !any_finish {
            return Ok(Action::Keep);
        }
        let result = self.exchange(Some(json!({"choices": projected}))).await?;
        apply_tool_call_reply(
            chunk,
            &mut self.budget,
            projected,
            &metas,
            any_tool_calls,
            any_finish,
            result,
        )
    }
}

fn is_done_frame(raw: &[u8]) -> bool {
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let mut lines = raw
        .split(|b| matches!(b, b'\r' | b'\n'))
        .filter_map(|line| {
            let value = line.strip_prefix(b"data:")?;
            Some(value.strip_prefix(b" ").unwrap_or(value))
        });
    matches!(lines.next(), Some(b"[DONE]")) && lines.next().is_none()
}

fn project_tool_call_choices(
    choices: &[Value],
) -> Result<(Vec<Value>, Vec<ChoiceMeta>, bool, bool)> {
    if choices.len() > MAX_TOOL_CHOICES {
        return Err(INVALID);
    }
    let mut projected = Vec::with_capacity(choices.len());
    let mut metas = Vec::with_capacity(choices.len());
    let mut any_tool_calls = false;
    let mut any_finish = false;

    for choice in choices {
        let ch = choice.as_object().ok_or(INVALID)?;
        let choice_key = match ch.get("index") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_u64()
                    .filter(|n| *n <= u32::MAX as u64)
                    .ok_or(INVALID)? as u32,
            ),
        };
        let finish_reason = match ch.get("finish_reason") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let s = v.as_str().ok_or(INVALID)?;
                if s.is_empty() {
                    None
                } else if valid_identifier(s, MAX_FINISH_REASON_BYTES) {
                    Some(s.to_owned())
                } else {
                    return Err(INVALID);
                }
            }
        };
        let mut proj_choice = Map::new();
        if let Some(index) = choice_key {
            proj_choice.insert("index".into(), json!(index));
        }
        let mut had_tool_calls = false;
        let mut observed_fragments = Vec::new();
        match ch.get("delta") {
            None => {}
            Some(Value::Null) => {
                proj_choice.insert("delta".into(), Value::Null);
            }
            Some(Value::Object(delta)) => {
                let mut proj_delta = Map::new();
                match delta.get("tool_calls") {
                    None | Some(Value::Null) => {}
                    Some(Value::Array(calls)) => {
                        if calls.len() > MAX_TOOL_CALLS {
                            return Err(INVALID);
                        }
                        if !calls.is_empty() {
                            let mut proj_calls = Vec::with_capacity(calls.len());
                            for call in calls {
                                let frag = project_tool_call(call)?;
                                proj_calls.push(frag.raw_projected.clone());
                                observed_fragments.push(frag);
                            }
                            proj_delta.insert("tool_calls".into(), Value::Array(proj_calls));
                            had_tool_calls = true;
                            any_tool_calls = true;
                        }
                    }
                    Some(_) => return Err(INVALID),
                }
                proj_choice.insert("delta".into(), Value::Object(proj_delta));
            }
            Some(_) => return Err(INVALID),
        }
        let has_finish = finish_reason.is_some();
        if let Some(reason) = finish_reason {
            proj_choice.insert("finish_reason".into(), json!(reason));
            any_finish = true;
        }
        projected.push(Value::Object(proj_choice));
        metas.push(ChoiceMeta {
            choice_key,
            had_tool_calls,
            observed_fragments,
            has_finish,
        });
    }

    Ok((projected, metas, any_tool_calls, any_finish))
}

fn apply_tool_call_reply(
    chunk: &mut Chunk,
    budget: &mut ToolCallBudget,
    projected: Vec<Value>,
    metas: &[ChoiceMeta],
    any_tool_calls: bool,
    any_finish: bool,
    result: Value,
) -> Result<Action> {
    if result == json!({"unchanged": true}) {
        for meta in metas {
            if meta.has_finish {
                if budget.has_substantive_hold(meta.choice_key) {
                    return Err(INVALID);
                }
                budget.clear_choice(meta.choice_key);
            }
        }
        return Ok(Action::Keep);
    }
    if result == json!({"drop": true}) {
        if any_finish || !any_tool_calls {
            return Err(INVALID);
        }
        let body = chunk.parsed.as_mut().ok_or(INVALID)?;
        let choices = body
            .get_mut("choices")
            .and_then(Value::as_array_mut)
            .ok_or(INVALID)?;
        for (choice, meta) in choices.iter_mut().zip(metas) {
            if meta.had_tool_calls {
                budget.record_hold(meta.choice_key, &meta.observed_fragments)?;
                if let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut) {
                    delta.remove("tool_calls");
                }
            }
        }
        let body_ref = chunk.parsed.as_ref().ok_or(INVALID)?;
        if !chunk.tokens.is_empty()
            || chunk.completed_response.is_some()
            || has_remaining_payload(body_ref)
        {
            chunk.bytes = replace_data(&chunk.bytes, body_ref)?;
            return Ok(Action::Keep);
        }
        return Ok(Action::Drop);
    }

    let result_obj = result.as_object().filter(|o| o.len() == 1).ok_or(INVALID)?;
    let edited = result_obj.get("body").ok_or(INVALID)?;
    if edited.as_object().is_none_or(|o| o.len() != 1) {
        return Err(INVALID);
    }
    let body = chunk.parsed.as_mut().ok_or(INVALID)?;
    let choices = body
        .get_mut("choices")
        .and_then(Value::as_array_mut)
        .ok_or(INVALID)?;
    let edits = edited["choices"]
        .as_array()
        .filter(|a| a.len() == choices.len())
        .ok_or(INVALID)?;

    let mut changed = false;
    for (((choice, meta), original), edit) in
        choices.iter_mut().zip(metas).zip(projected).zip(edits)
    {
        let prior_substantive = budget.has_substantive_hold(meta.choice_key);
        if edit == &original {
            if meta.has_finish {
                if prior_substantive {
                    return Err(INVALID);
                }
                budget.clear_choice(meta.choice_key);
            }
            continue;
        }
        // Only choices that actually observed tool calls (earlier or in this chunk) may be edited.
        if !meta.had_tool_calls && !budget.by_choice.contains_key(&meta.choice_key) {
            return Err(INVALID);
        }
        let edit_obj = edit.as_object().ok_or(INVALID)?;
        if edit_obj
            .keys()
            .any(|k| !matches!(k.as_str(), "index" | "delta" | "finish_reason"))
        {
            return Err(INVALID);
        }
        if edit_obj.get("index") != original.get("index")
            || edit_obj.get("finish_reason") != original.get("finish_reason")
        {
            return Err(INVALID);
        }
        let edit_delta = edit_obj
            .get("delta")
            .and_then(Value::as_object)
            .ok_or(INVALID)?;
        if edit_delta.keys().any(|k| k != "tool_calls") {
            return Err(INVALID);
        }
        match edit_delta.get("tool_calls") {
            None => {
                if !meta.had_tool_calls {
                    return Err(INVALID);
                }
                if meta.has_finish {
                    if prior_substantive
                        || meta
                            .observed_fragments
                            .iter()
                            .any(ObservedFragment::is_substantive)
                    {
                        return Err(INVALID);
                    }
                    budget.clear_choice(meta.choice_key);
                } else {
                    budget.record_hold(meta.choice_key, &meta.observed_fragments)?;
                }
                if let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut) {
                    delta.remove("tool_calls");
                }
                changed = true;
            }
            Some(Value::Array(new_calls)) => {
                if new_calls.len() > MAX_TOOL_CALLS || !new_calls.iter().all(valid_output_tool_call)
                {
                    return Err(INVALID);
                }
                let non_substantive_passthrough: Vec<&Value> = meta
                    .observed_fragments
                    .iter()
                    .filter(|f| !f.is_substantive())
                    .map(|f| &f.raw_projected)
                    .collect();
                if meta.has_finish {
                    let merged = budget.merged_for(meta.choice_key, &meta.observed_fragments);
                    validate_emitted_calls(&merged, new_calls, &non_substantive_passthrough, true)?;
                    budget.clear_choice(meta.choice_key);
                } else {
                    if !meta.had_tool_calls {
                        return Err(INVALID);
                    }
                    let mut event_only = ChoiceHold::default();
                    event_only.observe_event(&meta.observed_fragments);
                    let remaining_substantive = validate_emitted_calls(
                        &event_only,
                        new_calls,
                        &non_substantive_passthrough,
                        false,
                    )?;
                    if remaining_substantive < event_only.substantive_fragments {
                        let held: Vec<ObservedFragment> = meta
                            .observed_fragments
                            .iter()
                            .filter(|f| f.is_substantive())
                            .cloned()
                            .collect();
                        budget.record_hold(meta.choice_key, &held)?;
                    }
                }
                if let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut) {
                    delta.insert("tool_calls".into(), Value::Array(new_calls.clone()));
                } else if let Some(ch_obj) = choice.as_object_mut() {
                    ch_obj.insert("delta".into(), json!({"tool_calls": new_calls}));
                } else {
                    return Err(INVALID);
                }
                changed = true;
            }
            Some(_) => return Err(INVALID),
        }
    }

    if changed {
        chunk.bytes = replace_data(&chunk.bytes, chunk.parsed.as_ref().ok_or(INVALID)?)?;
    }
    Ok(Action::Keep)
}

fn non_empty_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Validates emitted `delta.tool_calls` against the tool calls observed on this exact choice.
/// Returns the count of substantive emitted calls.
fn validate_emitted_calls(
    observed: &ChoiceHold,
    new_calls: &[Value],
    non_substantive_passthrough: &[&Value],
    require_complete_release: bool,
) -> Result<usize> {
    let mut passthrough_remaining: Vec<&Value> = non_substantive_passthrough.to_vec();
    let mut substantive_calls = Vec::new();
    for call in new_calls {
        if let Some(pos) = passthrough_remaining.iter().position(|orig| *orig == call) {
            passthrough_remaining.swap_remove(pos);
            continue;
        }
        substantive_calls.push(call);
    }

    if !observed.has_substantive() {
        return if substantive_calls.is_empty() {
            Ok(0)
        } else {
            Err(INVALID)
        };
    }

    if !observed.saw_missing_index {
        let mut seen_indices = BTreeSet::new();
        for call in &substantive_calls {
            let obj = call.as_object().ok_or(INVALID)?;
            let idx = obj
                .get("index")
                .and_then(Value::as_u64)
                .filter(|n| *n <= u32::MAX as u64)
                .ok_or(INVALID)? as u32;
            if !seen_indices.insert(idx) {
                return Err(INVALID);
            }
            let slot = observed
                .by_index
                .get(&idx)
                .filter(|s| s.substantive)
                .ok_or(INVALID)?;
            let out_id = non_empty_str(obj, "id");
            let out_name = obj
                .get("function")
                .and_then(Value::as_object)
                .and_then(|f| non_empty_str(f, "name"));
            let out_kind = non_empty_str(obj, "type");
            if require_complete_release {
                if out_id != slot.id.as_deref() || out_name != slot.name.as_deref() {
                    return Err(INVALID);
                }
            } else {
                if out_id.is_some() && out_id != slot.id.as_deref() {
                    return Err(INVALID);
                }
                if out_name.is_some() && out_name != slot.name.as_deref() {
                    return Err(INVALID);
                }
            }
            if let Some(kind) = out_kind
                && kind != "function"
                && slot.kind.as_deref() != Some(kind)
            {
                return Err(INVALID);
            }
        }
        if require_complete_release {
            let expected_count = observed.by_index.values().filter(|s| s.substantive).count();
            if seen_indices.len() != expected_count {
                return Err(INVALID);
            }
        }
        return Ok(substantive_calls.len());
    }

    // Choice saw at least one missing-index fragment: enforce strict per-choice identity
    // provenance, cardinality bounds, unique emitted indices, and release of observed ids.
    if substantive_calls.len() > observed.max_calls {
        return Err(INVALID);
    }
    if require_complete_release && substantive_calls.is_empty() {
        return Err(INVALID);
    }
    let mut seen_indices = BTreeSet::new();
    let mut emitted_ids = BTreeSet::new();
    let mut emitted = BTreeMap::new();
    for call in &substantive_calls {
        let obj = call.as_object().ok_or(INVALID)?;
        if let Some(idx) = obj.get("index").and_then(Value::as_u64)
            && (idx > u32::MAX as u64 || !seen_indices.insert(idx as u32))
        {
            return Err(INVALID);
        }
        let out_id = non_empty_str(obj, "id");
        let out_name = obj
            .get("function")
            .and_then(Value::as_object)
            .and_then(|f| non_empty_str(f, "name"));
        let out_kind = non_empty_str(obj, "type");
        if let Some(kind) = out_kind
            && kind != "function"
            && !observed.observed_types.contains(kind)
        {
            return Err(INVALID);
        }
        *emitted.entry((out_id, out_name)).or_insert(0usize) += 1;
        let identity_ok = match (out_id, out_name) {
            (Some(id), Some(name)) => {
                emitted_ids.insert(id);
                observed
                    .observed_pairs
                    .contains(&(id.to_owned(), name.to_owned()))
                    || (observed.ids_without_name.contains(id)
                        && observed.names_without_id.contains(name))
            }
            (Some(id), None) => {
                emitted_ids.insert(id);
                observed.ids_without_name.contains(id)
            }
            (None, Some(name)) => observed.names_without_id.contains(name),
            (None, None) => observed.saw_fully_anonymous,
        };
        if !identity_ok {
            return Err(INVALID);
        }
    }
    if require_complete_release {
        // A named indexed slot represents a call, even without a provider ID.
        // An unnamed slot can be a continuation of an earlier unindexed call.
        // Check its ID below without requiring a second result for that call.
        for slot in observed
            .by_index
            .values()
            .filter(|slot| slot.name.is_some())
        {
            let identity = (slot.id.as_deref(), slot.name.as_deref());
            let remaining = emitted.get_mut(&identity).ok_or(INVALID)?;
            *remaining = remaining.checked_sub(1).ok_or(INVALID)?;
        }
        for required_id in &observed.required_ids {
            if !emitted_ids.contains(required_id.as_str()) {
                return Err(INVALID);
            }
        }
    }
    Ok(substantive_calls.len())
}

fn valid_identifier(s: &str, max_len: usize) -> bool {
    !s.is_empty()
        && s.len() <= max_len
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn project_tool_call(call: &Value) -> Result<ObservedFragment> {
    let obj = call.as_object().ok_or(INVALID)?;
    let mut out = Map::new();
    let mut index = None;
    if let Some(raw_index) = obj.get("index").filter(|v| !v.is_null()) {
        let n = raw_index
            .as_u64()
            .filter(|n| *n <= u32::MAX as u64)
            .ok_or(INVALID)?;
        index = Some(n as u32);
        out.insert("index".into(), json!(n));
    }
    let mut id = None;
    if let Some(raw_id) = obj.get("id").filter(|v| !v.is_null()) {
        let s = raw_id
            .as_str()
            .filter(|s| s.len() <= MAX_TOOL_ID_BYTES)
            .ok_or(INVALID)?;
        if !s.is_empty() {
            id = Some(s.to_owned());
        }
        out.insert("id".into(), json!(s));
    }
    let mut kind = None;
    if let Some(raw_kind) = obj.get("type").filter(|v| !v.is_null()) {
        let s = raw_kind
            .as_str()
            .filter(|s| valid_identifier(s, MAX_TOOL_TYPE_BYTES))
            .ok_or(INVALID)?;
        kind = Some(s.to_owned());
        out.insert("type".into(), json!(s));
    }
    let mut name = None;
    let mut arg_bytes = 0usize;
    if let Some(func) = obj.get("function").filter(|v| !v.is_null()) {
        let fobj = func.as_object().ok_or(INVALID)?;
        let mut fout = Map::new();
        if let Some(raw_name) = fobj.get("name").filter(|v| !v.is_null()) {
            let s = raw_name
                .as_str()
                .filter(|s| s.len() <= MAX_TOOL_NAME_BYTES)
                .ok_or(INVALID)?;
            if !s.is_empty() {
                name = Some(s.to_owned());
            }
            fout.insert("name".into(), json!(s));
        }
        if let Some(arguments) = fobj.get("arguments").filter(|v| !v.is_null()) {
            let s = arguments.as_str().ok_or(INVALID)?;
            arg_bytes = s.len();
            fout.insert("arguments".into(), json!(s));
        }
        out.insert("function".into(), Value::Object(fout));
    }
    Ok(ObservedFragment {
        index,
        id,
        name,
        kind,
        arg_bytes,
        raw_projected: Value::Object(out),
    })
}

fn valid_output_tool_call(call: &Value) -> bool {
    let Some(obj) = call.as_object() else {
        return false;
    };
    for (k, v) in obj {
        match k.as_str() {
            "index" => {
                if v.as_u64().is_none_or(|n| n > u32::MAX as u64) {
                    return false;
                }
            }
            "id" => {
                if v.as_str().is_none_or(|s| s.len() > MAX_TOOL_ID_BYTES) {
                    return false;
                }
            }
            "type" => {
                if v.as_str()
                    .is_none_or(|s| !valid_identifier(s, MAX_TOOL_TYPE_BYTES))
                {
                    return false;
                }
            }
            "function" => {
                let Some(fobj) = v.as_object() else {
                    return false;
                };
                for (fk, fv) in fobj {
                    match fk.as_str() {
                        "name" => {
                            if fv.as_str().is_none_or(|s| s.len() > MAX_TOOL_NAME_BYTES) {
                                return false;
                            }
                        }
                        "arguments" => {
                            if !fv.is_string() {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                }
            }
            _ => return false,
        }
    }
    true
}

fn has_remaining_payload(body: &Value) -> bool {
    let Some(obj) = body.as_object() else {
        return true;
    };
    for (k, v) in obj {
        if k == "choices" || v.is_null() {
            continue;
        }
        if v.as_object().is_some_and(Map::is_empty) {
            continue;
        }
        return true;
    }
    if let Some(choices) = obj.get("choices").and_then(Value::as_array) {
        for choice in choices {
            let Some(ch) = choice.as_object() else {
                return true;
            };
            for (k, v) in ch {
                match k.as_str() {
                    "index" | "finish_reason" => {}
                    "delta" => {
                        if v.as_object().is_some_and(|d| !d.is_empty()) {
                            return true;
                        }
                    }
                    _ => {
                        if !v.is_null() {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}
