use super::{Result, registration, worker};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use std::path::Path;

const INVALID: &str =
    "expected a nonempty community cases.json array in a regular file up to 4 MiB";
const BAD_RESULT: &str = "invalid middleware worker result";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Failure {
    Request,
    Reject,
    Events,
    Response,
    HookError,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CaseResult {
    name: String,
    failures: Vec<Failure>,
}

pub(super) async fn check(name: &str, path: &Path, timeout: u64) -> Result<Value> {
    let approval = registration(name)?.approval;
    // Keep the original JSON values, including object key order, for Bun.
    let cases = super::super::metadata::<Vec<Box<RawValue>>>(path)
        .map_err(|_| INVALID)?
        .filter(|cases| !cases.is_empty())
        .ok_or(INVALID)?;
    let input = serde_json::to_string(&cases).map_err(|_| INVALID)?;
    let result =
        worker::invoke_script(&approval, include_str!("middleware.mjs"), &input, timeout).await?;
    if result == "invalid_cases" {
        return Err(INVALID);
    }
    if result == "missing_hooks" {
        return Err("expected middleware with onRequest, onProvider, onEvent or onResponse");
    }
    let rows: Vec<CaseResult> = serde_json::from_value(result).map_err(|_| BAD_RESULT)?;
    if rows.len() != cases.len() {
        return Err(BAD_RESULT);
    }
    let failed = rows.iter().filter(|row| !row.failures.is_empty()).count();
    Ok(json!({
        "name": name,
        "sha256": approval.sha256,
        "total": rows.len(),
        "passed": rows.len() - failed,
        "failed": failed,
        "cases": rows
    }))
}
