use super::{Result, any_registration, worker};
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
    Order,
    InvalidOrder,
    MissingStrategy,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CaseResult {
    name: String,
    failures: Vec<Failure>,
    /// Seat indexes a strategy returned when they differ from the expected order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<Vec<usize>>,
}

const STRATEGY_NOTE: &str = "Strategy cases ran offline with synthetic seats. magpie-rust routing groups never call plugin strategies. Bun ran the reviewed copy with your OS privileges and a cleared environment, not in an OS sandbox.";

pub(super) async fn check(name: &str, path: &Path, timeout: u64) -> Result<Value> {
    let approval = any_registration(name)?.approval;
    // Keep the original JSON values, including object key order, for Bun.
    let cases = super::super::metadata::<Vec<Box<RawValue>>>(path)
        .map_err(|_| INVALID)?
        .filter(|cases| !cases.is_empty())
        .ok_or(INVALID)?;
    // Do not import a gateway-only module for ordinary or mixed hook cases.
    if approval.strategies_only && cases.iter().any(|case| strategy_seats(case).is_none()) {
        return Err(
            "gateway approval accepts only strategy cases in strategies.json or cases.json",
        );
    }
    let input = serde_json::to_string(&cases).map_err(|_| INVALID)?;
    let result =
        worker::invoke_script(&approval, include_str!("middleware.mjs"), &input, timeout).await?;
    if result == "invalid_cases" {
        return Err(INVALID);
    }
    if result == "missing_hooks" {
        return Err("expected middleware with onRequest, onProvider, onEvent or onResponse");
    }
    if result == "missing_strategies" {
        return Err("expected a strategies object export for strategy cases");
    }
    let rows: Vec<CaseResult> = serde_json::from_value(result).map_err(|_| BAD_RESULT)?;
    if rows.len() != cases.len() {
        return Err(BAD_RESULT);
    }
    if rows.iter().zip(&cases).any(|(row, case)| {
        row.order.as_ref().is_some_and(|order| {
            let seats = strategy_seats(case);
            seats.is_none_or(|n| order.len() != n || !is_permutation(order))
        })
    }) {
        return Err(BAD_RESULT);
    }
    let strategies = cases.iter().any(|case| strategy_seats(case).is_some());
    let failed = rows.iter().filter(|row| !row.failures.is_empty()).count();
    let mut report = json!({
        "name": name,
        "sha256": approval.sha256,
        "total": rows.len(),
        "passed": rows.len() - failed,
        "failed": failed,
        "cases": rows
    });
    if strategies {
        report["limitations"] = json!([STRATEGY_NOTE]);
    }
    Ok(report)
}

/// Seat count of a strategy case, or None for a hook case.
fn strategy_seats(case: &RawValue) -> Option<usize> {
    #[derive(Deserialize)]
    struct Case {
        strategy: Option<serde::de::IgnoredAny>,
        #[serde(default)]
        seats: Vec<serde::de::IgnoredAny>,
    }
    let case: Case = serde_json::from_str(case.get()).ok()?;
    case.strategy.map(|_| case.seats.len())
}

fn is_permutation(order: &[usize]) -> bool {
    let mut seen = vec![false; order.len()];
    order
        .iter()
        .all(|&i| i < seen.len() && !std::mem::replace(&mut seen[i], true))
}
