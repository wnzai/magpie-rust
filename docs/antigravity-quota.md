# Optional Antigravity account quota

`magpie-rust quota` measures the local gateway ledger. It does not include account quota from Antigravity and never treats missing account data as zero.

Pass `--antigravity-usage` to explicitly run the installed official command `agy usage --json`. The default quota command and `--watch` never start `agy`; `--offline` conflicts with `--antigravity-usage` and therefore cannot accidentally probe an account while offline, so watch cannot cause frequent account probes. The opt-in probe has a five-second total process/output timeout, caps stdout at 1 MiB, and suppresses command stderr, and prints only safe source, scope, status, group names, quota windows, remaining percentages, and UTC reset timestamps. It does not read login files, pass keys, add rows to the ledger, alter totals, or compute cost.

The accepted output is the verified structure `command.name == "usage"`, `command.data.groups[]`, each group `name` and `buckets[]`, and each bucket `window`, `remaining_fraction`, and UTC ISO8601 `reset_time`. Bucket `id`, `name`, `description`, group `description`, `conversation_id`, response payloads, and unknown fields are discarded. Fractions must be finite and within 0..=1, including zero and integer 1. Missing, out-of-range, malformed, or unknown structures return `unsupported_schema` and are discarded.

The probe also reports `unavailable` when `agy` is missing or the account/login method does not support usage, `timeout` after five seconds, and `error` for process failures. Raw output, exception text, account names, credentials, and private descriptions are never shown.

JSON adds an `antigravity` object with `source: "antigravity"`, `scope: "external_account_quota"`, `status`, and either safe `groups` or a safe `message`. These fields are independent from `totals`, `by_provider`, and all gateway token/cost counters. Gemini API-key users should use the official Google AI Studio usage page because `agy usage` is unavailable for that login method.
