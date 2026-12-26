## Summary

Describe the problem solved, user-visible change, and scope (CLI/Gateway, Desktop, Companion, or Docs).

## Related Issues

- Closes # (or `Refs #` / `N/A`)

## Verification

List commands run, reproduction notes, and any untested platforms:

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --locked --all-targets -- -D warnings`
- [ ] `cargo test --locked`
- [ ] `python3 scripts/check-metrics.py` (when editing READMEs, banners, or website metrics)
- [ ] Added or updated regression tests covering the change (or N/A for docs-only PR)

## Privacy & Scope

- [ ] No API keys, OAuth tokens, caller keys (`mgp_...`), personal paths, or real prompts in code, logs, fixtures, or screenshots
- [ ] Changes stay within the PR scope with no temporary build artifacts committed
