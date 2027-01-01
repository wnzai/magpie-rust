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

For Codex, choose `openai` for a Chat Completions upstream. The gateway converts `/v1/responses` requests and replies, including SSE, and resolves `previous_response_id` and `conversation` in its local session store. Choose `openai-responses` to send Responses requests natively. New OpenAI preset entries use this protocol. Existing providers keep their saved protocol.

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

## Model capabilities

For an existing provider, save its OpenAI-style `/v1/models` response in a local JSON file. Use the IDs as the provider returns them, including any organization prefix. For example, if `work` already lists `alpha`, save this as `models.json`.

```json
{"data":[{"id":"alpha","context_window":65536,"max_output_tokens":4096,"modalities":{"input":["text","image"]},"reasoning_levels":["low","high"]}]}
```

```sh
magpie-rust provider update work --model-catalog models.json
curl http://127.0.0.1:8787/v1/models
```

The file must be a regular file up to 4 MiB with unique IDs. Only matching model IDs with recognized capability fields replace their previous hints. Other models keep their hints. To replace the list at the same time, add `--models alpha,beta`. A file without a usable match fails before saving. Removing a model drops its hints. Changing the upstream URL or protocol clears prior hints. To remove all saved hints for this provider, run `magpie-rust provider update work --clear-model-catalog`.

`import-magpie` reads model objects and the original provider's `contexts` map. An exact model override takes precedence. A wildcard cannot raise a known limit. Both response formats carry available hints. The gateway limits the advertised output size to the known window and omits unknown limits. A fallback group does not inherit one member's capabilities. These values inform model pickers and do not change request budgets.

已有供应商可用上面的命令导入本地模型目录。请使用上游返回的模型 ID，网关会自行加上供应商前缀。目录只更新匹配的模型，不会添加其他模型或导入密钥。客户端重新读取模型列表后即可看到已声明的上下文、输出上限、输入类型和推理档位。

### Sync a Codex subscription catalog

`provider sync-codex-catalog` uses the saved access token for an existing official Codex OAuth provider. Use its canonical provider ID. List the account's available model IDs, then preview the ones you want to add.

```sh
magpie-rust provider sync-codex-catalog codex-oauth
magpie-rust provider sync-codex-catalog codex-oauth --models MODEL_ID
magpie-rust provider sync-codex-catalog codex-oauth --models MODEL_ID --apply PREVIEW_REVISION
magpie-rust provider sync-codex-catalog codex-oauth --undo APPLIED_RECEIPT
```

The preview prints the additions, proposed reasoning `levels`, a `revision` and `bare_model_conflicts`. Review any listed slugs before applying. Another enabled provider advertises the same name, so an unqualified request could change destination. Use a provider prefix for a fixed destination. Supply the revision with `--apply`, then save the returned `undo` receipt. Apply fetches the account catalog again and checks the revision before saving. Undo is offline and rejects a receipt if the account, scope, model list, or capabilities have changed. A token refresh from another command for the same workspace and user can happen between these steps.

Only explicitly listed rows with `"visibility": "list"` can be added. Existing models keep their order, existing model capabilities are preserved, and any saved import scope still limits the selection. For unqualified requests with no agent binding, adding a model to a provider can affect the gateway's existing automatic provider selection. A provider-qualified request or existing alias selects its configured provider.

For a selected slug with no saved capability row, sync can add the recognized levels explicitly supplied in the account's `supported_reasoning_levels`, including `persistent` when listed. This also works for already listed models. Existing capability rows, even ones containing only a context limit, take precedence. Sync never infers levels from the model name or another account. Review the preview again if the offered levels change. Offline undo removes the rows created by that receipt and refuses to delete edited rows. It does not remove a provider alias or revoke access to unlisted models.

The listing is a read-only request to the official Codex `/models` endpoint. It requires an unexpired saved access token with both workspace and user claims. The command never refreshes credentials, follows redirects, or saves the raw response. The backend can vary results by Codex client version. Pass `--client-version` to query for another released version, using the same value for preview and apply. Existing models remain listed when absent from a response. Actual request support depends on the upstream and the requesting client.

### Reasoning effort when bridging Messages to Responses

When a Messages request reaches an `openai-responses` or OpenAI Chat provider, the gateway uses the saved catalog for the exact provider and upstream model selected for that attempt. Use the target provider's documented model capabilities or its published model catalog as the source. A client picker or a model row from another provider cannot establish support. A declared level such as `xhigh` or `max` is copied verbatim from `output_config.effort` to `reasoning.effort` or `reasoning_effort`, with or without adaptive thinking. Both OpenAI protocols define these standard values, but providers define their own compute and token budgets for each value.

With no saved reasoning levels, the standard protocol values `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, and `max` retain their requested wire value. Non-standard values require an affirmative declaration and otherwise produce `unsupported_messages_effort`, because neither OpenAI protocol defines them. A declared list that omits the level, or an explicit `reasoning: false`, produces `unsupported_messages_effort`. The bridge also rejects an explicit effort paired with disabled thinking. With no effort, adaptive thinking still selects `medium` and legacy enabled thinking still maps its token budget to `low`, `medium`, or `high`. An explicitly incompatible target rejects those derived levels as well. Requests without thinking or effort omit the Responses reasoning field.

A direct conversion rejection returns HTTP 400. In a group, each candidate is checked against its own model catalog. The gateway skips an incompatible or unverified candidate and reports the reason in `x-magpie-skipped-targets`. If an upstream returns 429 and no compatible backup can be tried, the gateway returns the upstream failure with `x-magpie-failover-skipped`. These checks apply only to Messages-to-Responses conversion.


## Alternate request prefixes

A provider alias accepts an existing client's qualified model ID without importing another copy of the account. For example, an Orca catalog that already sends `codex/gpt-6.2-sol` can route to the existing `codex-oauth` provider. Set the alias before changing the client's gateway endpoint.

```sh
magpie-rust provider alias add codex codex-oauth
magpie-rust provider alias list
# Roll back the alias
magpie-rust provider alias remove codex
```

The gateway uses the original provider's credentials, protocol, quota state and provider name in diagnostics. The suffix remains the requested model, and explicit IDs such as `tripo-sub2/gpt-6.2-sol` still select their own providers. An actual provider named `codex` takes precedence, even if disabled. Alias targets must be existing providers. A missing target fails without routing to an agent default. Aliases apply to qualified request IDs, including existing Orca catalogs. Use canonical provider names when configuring groups and agent bindings.

In the Codex OpenAI-format picker, an explicit `codex` alias also lists the target's registered models under `codex/` with the same saved capabilities. Both IDs must pass picker preferences. A real provider named `codex` blocks this mirroring even when disabled. Disabled targets, models outside the import scope, and exact model aliases to groups (including stale overrides) are excluded. Group capabilities cannot be inferred from one member. Remove the prefix alias to stop listing its copies.

For Claude Code, the existing `magpie-rust claude 'tripo-claude/*' --no-wire` binding keeps bare model choices while explicit `group/claude-failover` requests still select the group. This changes the shared gateway binding without editing the client file. Review active sessions before changing it. To restore the previous fixed group, run `magpie-rust claude group/claude-failover --no-wire`. An alias does not add protocol or reasoning capabilities to the target.

### Keep an explicit fallback without changing the model

A plain provider alias only selects its provider. To let one old Codex menu entry use a backup, first add the ordinary alias, then configure a separate failover group whose Responses members all use the exact same model. The first member must be the ordinary alias's provider. Each menu model opts in independently.

```sh
magpie-rust group add personal-sol --models codex-oauth/gpt-6.2-sol,tripo-sub2/gpt-6.2-sol
magpie-rust provider alias group codex/gpt-6.2-sol personal-sol
# Restore direct personal routing for this model
magpie-rust provider alias remove codex/gpt-6.2-sol
```

An explicit `tripo-sub2/gpt-6.2-sol` still uses the company account directly. Other `codex/*` entries keep their ordinary alias route unless individually configured. An invalid or removed group fails closed until its model alias is removed. The existing failover conditions apply, including no replay after stream output begins.

For Claude Code, `tripo-claude/*` keeps the selected bare model on a direct provider route. Bare requests through this binding lose the former group's automatic backup. If you need both selection and fallback, keep the agent bound to its existing group and allow individual models on the first Anthropic provider instead:

```sh
magpie-rust group agent-models claude-failover --models claude-opus-5-5,claude-sonnet-4-6,claude-haiku-4-5
# Restore the original fixed-model group behavior
magpie-rust group agent-models claude-failover --clear
```

The first provider must already list all allowed IDs. The option is restricted to a flat failover group with a first Anthropic provider and no classifier rules. A bare Messages model outside the allowlist is rejected before forwarding. This setting applies only when a bare Messages request uses the bound group. An explicit `group/claude-failover` or `provider/model` keeps its original behavior. Backups retain their configured models and accounts.
