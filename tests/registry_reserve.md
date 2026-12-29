# Native reserve routing

Use `magpie-rust group add pool models=a/m,b/m routing=reserve/ceiling`
or `--strategy reserve/accounts-first`. Both preserve declaration order on ties.
Run `python3 tests/registry_reserve.py target/debug/magpie-rust` after building.
The test creates a temporary home, synthetic credentials and two loopback servers.

Compared with @magpie-community/middleware-reserve 0.1.0 (reserve.gateway.js):

* Ceiling uses the upstream default 80% inclusive. Group strategy names carry
  no options, so custom thresholds such as 50% are unsupported. Unknown shares
  stay in the initial ordered tier. Above the threshold, lower shares win.
* Only OAuth providers count as subscriptions. Unknown subscription usage
  ties with zero for sorting only. Other targets use descending weight then
  ascending ledger tokens per provider/model, using the local ledger history.
* Shares require a positive local provider token limit and a usage ledger.
  Usage covers all models since the configured reset (daily by default).
  This measures local traffic against a configured budget, not a remote plan.
* The gateway skips cooling key slots after ordering and returns its existing
  retry response when all are cooling. Upstream puts resting seats last.
  Both rankings retain all enabled backups and run entirely in Rust.
