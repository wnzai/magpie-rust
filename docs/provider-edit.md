# Edit one provider

In Desktop, open **Dashboard** and select **Edit** beside the provider. The row opens with the latest values from `magpie.json`, including when the gateway is stopped. Change the fields you need and select **Save**. **Cancel** discards the draft. Only one row can be open at a time.

The editor sends only changed fields. Leave the key field blank to keep the current credential. The editor never fills in a stored key, OAuth token, or quota header. A new key goes to the bundled CLI through standard input.

## CLI

Use `provider update` for an existing provider. Each option is independent. For example, changing the priority preserves the models, weight, authentication, and quotas.

```sh
magpie-rust provider update work --priority 5
magpie-rust provider update work --models alpha,beta --weight 2
magpie-rust provider update work --enabled false
magpie-rust provider update work --enabled true
magpie-rust provider update work --quota-limit 1000000 --quota-reset monthly
magpie-rust provider update work --api-key-env WORK_API_KEY
magpie-rust provider show work --json
```

Use `--base-url` for an HTTP or HTTPS endpoint without credentials, a query, a fragment, or a trailing `/v1`. Use `--protocol` with `anthropic`, `openai`, or `openai-responses`. The model list replaces the specified provider's list. Weight ranges from 1 to 100. The reset cadence can be `daily`, `weekly`, or `monthly` when a token allowance is configured.

`--api-key` sets a primary inline key. Literal command-line arguments may appear in shell history and process listings. Use the desktop password field for a new inline key or `--api-key-env` for an environment variable name. An empty or whitespace-only credential leaves the existing value in place. A request without any effective changes reports `No changes` and skips the write.

Switching a single inline key to `--api-key-env` removes the inline field in the same write. If the variable is missing or the upstream rejects its value, the gateway cannot retry with the previous key. Set the variable in the gateway process environment. Restart the gateway if you changed that environment after startup. A provider with additional pool keys or both inline and environment sources rejects this switch. Use a separate provider for the new credential in that case.

## Changing the destination

An origin consists of scheme, host, and effective port. A path change on the same origin can retain the existing key. A different origin requires a distinct new inline key in the same save. The gateway compares parsed origins, including normalized hosts and default ports.

For a key pool or an environment-backed key, use a separate provider for a new origin. The editor keeps OAuth and passthrough endpoints and protocols fixed. You can still change their models, priority, weight, and enabled state. The CLI can also change their quota settings.

## Concurrent saves and activation

Both interfaces acquire `magpie.lock`, read the latest registry, validate the requested changes, and atomically replace `magpie.json`. The patch preserves other providers, unknown fields, OAuth state, additional keys, groups, profiles, and quotas outside the requested fields. The file's JSON formatting may change.

- A desktop save checks the selected provider's revision under the lock. Changes to other rows can proceed independently. If the selected row changed, cancel and reopen it to load the new values. A deleted provider must be added again before it can be edited.
- CLI options apply to the latest values under the same lock. For simultaneous edits to the same field, the last successful writer wins.
- If reading, validation, locking, or writing fails, check the reported problem before retrying. Failed writes leave the previous file in place.
- Named routes use the new registry on subsequent requests. In-flight requests retain their original snapshot. If the change selects a different registry-derived default upstream, restart the gateway to refresh its startup default. An explicit upstream in the environment or command line takes precedence.

For an isolated trial, pass `--home <temporary-directory>` to each CLI command. The registry is stored under that directory in `.config/magpie-rust/magpie.json`.
