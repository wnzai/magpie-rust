# Local Bun provider host

The provider adapter serves one explicitly approved plugin and one provider ID as a foreground daemon. It requires the [local plugin host](plugin-host.md) and separately installed Bun. Bun runs with your OS privileges. Only use reviewed code with trusted local callers.

## Connect a Chat, Responses or Messages provider

Inspect the local source, review its code and dependencies, and approve its digest. Run the daemon with a loopback address. The plugin must declare the provider demo and the model echo for this example.

~~~sh
magpie-rust plugin host inspect /absolute/path/to/provider --json
magpie-rust plugin host trust --name sample /absolute/path/to/provider --sha256 REVIEWED_DIGEST
magpie-rust plugin host enable --name sample
magpie-rust plugin host serve --name sample --provider demo --listen 127.0.0.1:3430
~~~

The daemon reports its gateway origin on stderr after validating the catalog. In another terminal, use the same configuration root to register a route.

~~~sh
magpie-rust plugin discover --gateway http://127.0.0.1:3430
magpie-rust plugin add --gateway http://127.0.0.1:3430 --model demo/echo
magpie-rust serve --listen 127.0.0.1:8787
~~~

Send a POST to /v1/chat/completions on the Rust gateway with model plugin/demo/echo and a messages array. Set stream to true for SSE. A model explicitly declared with `protocol: "responses"` is instead sent natively through POST /v1/responses, preserving its request and response JSON without a conversion layer. Responses requests require `model` and `input`, and streamed Responses use the same event-stream transport. The adapter uses the existing [loopback bridge](plugin-bridge.md) and its route restrictions. Ctrl-C stops the daemon. Disable the plugin to block new calls. Remove the saved route with plugin remove --gateway http://127.0.0.1:3430 --model demo/echo.

## Credentials

The default bearer value magpie is public and intended for anonymous local testing. The daemon does not load an upstream key from configuration, the original Magpie account store or inherited environment variables. To supply an API key explicitly, set two separate environment variables in the daemon process. Use the dedicated gateway variable in the route commands and the Rust gateway process.

~~~sh
magpie-rust plugin host serve --name sample --provider demo --listen 127.0.0.1:3430 \
  --gateway-key-env MAGPIE_PLUGIN_LOCAL_KEY --api-key-env MAGPIE_PLUGIN_API_KEY
magpie-rust plugin add --gateway http://127.0.0.1:3430 --model demo/echo --key-env MAGPIE_PLUGIN_LOCAL_KEY
~~~

The gateway variable follows the bridge's sk-magpie- or local- format. The upstream variable must be a separate MAGPIE_PLUGIN_*_KEY with a nonempty printable ASCII value. The host sends it through a private worker input pipe. The plugin can read the supplied value and decide where to send it. Caller headers and the gateway key are excluded from plugin requests. To rotate either variable, restart the corresponding process.

## Supported hooks

Models using `@ai-sdk/anthropic` default to `messages`. POST to `/v1/messages` with a qualified model ID and a messages array. The adapter appends `/messages` to the configured base (typically ending in `/v1`) or accepts a complete matching endpoint. It preserves tool blocks, JSON message content and SSE events. It defaults to `anthropic-version: 2023-06-01` and uses the supplied upstream key as `x-api-key` unless the plugin supplies authorization or an API key header. The loopback daemon requires the same bearer authentication as Chat.

The catalog accepts @ai-sdk/anthropic, @ai-sdk/openai-compatible, @ai-sdk/openai and models without an SDK declaration. A model's provider.npm or api.npm takes precedence over the provider's npm. An explicit `protocol` field always wins. Without it, `@ai-sdk/openai` follows the upstream convention and defaults to native Responses, while `@ai-sdk/openai-compatible` and models without an SDK default to Chat. A Chat request to a Responses model, or a Responses request to a Chat model, is rejected before the loader or upstream fetch. For mixed catalogs, /v1/models reports the excluded count in diagnostic. Startup fails if all declared models use unsupported SDKs.

The adapter runs config and provider.models with the selected provider's configuration. A model's ID can override its catalog key in the upstream request. A declared API base such as http://127.0.0.1:9000/v1 receives the protocol endpoint under that base. A base that already ends in /chat/completions or /responses is used as-is for the matching protocol and rejected for the other protocol. With an explicitly supplied API key the adapter calls auth.loader with getAuth returning an API account. The loader can supply baseURL, headers, apiKey and fetch. Anonymous use skips the loader. Built-in fetch refuses redirects. A plugin's custom fetch controls its own network behavior.

Each request rechecks approval and runs a new Bun process. Check `protocols` in `plugin discover` or `magpie_protocol` in `GET /v1/models` before sending a request. Use `POST /v1/chat/completions` with `messages` for `chat`, or `POST /v1/responses` with `input` for `responses`. The same paths work via the main gateway with a registered `plugin/demo/model` ID. The daemon returns JSON with a Chat choices array or a Responses object, or streams text/event-stream through a single-use authenticated loopback connection. It suppresses worker diagnostics and upstream error bodies. Input and JSON replies are bounded at 4 MiB. The default timeout of 60 seconds includes the stream and can be set with --timeout. Existing calls may finish after a registration is disabled.

The host terminates and waits for the direct Bun worker on timeout. A disconnected HTTP client releases the response body and signals the worker supervisor to terminate and reap the process. MCP waits for cleanup before reporting timeout. The supervisor sweeps the Unix process group or closes a Windows job on worker exit or cancellation. Processes outside that group or job can survive. This does not restrict filesystem or network access.

The supported subset excludes OAuth, prompts, callbacks, token refresh, account selection, provider migration, usage, check-ins, model catalog downloads, SDK protocol conversion and chat.headers. Gateway middleware and magpie.hooks require their own request and response lifecycle. Plugins that depend on those APIs or an authenticated desktop application need another integration.

## Verification

Set MAGPIE_TEST_BUN to an absolute Bun executable path and run cargo test --locked --test plugin_provider --test plugin_host --test plugin_bridge. The provider tests use temporary homes, a loopback mock and synthetic keys. They cover anonymous requests with no upstream authorization, explicit loader credentials, model discovery and registration, Chat JSON, SSE, error redaction and disablement through the Rust gateway.

The contract was checked against [Magpie's host](https://github.com/yetone/magpie/blob/00a6e1dc651544fe0f7297556e5372739c2d473c/internal/plugin/host.js), [provider ownership](https://github.com/yetone/magpie/blob/00a6e1dc651544fe0f7297556e5372739c2d473c/docs/subsystems/provider-plugins.md) and the [community OpenAI Decisions entry](https://github.com/magpie-community/plugins/blob/3d180bdb8f7b914c62e73e4f6c5d784c27836cfe/packages/openai-decisions/index.mjs). Its System One API is outside this Chat adapter.

## Model picker metadata

`plugin discover` reports available capabilities by model ID. Registering a route snapshots the selected model's hints for the Rust gateway's `/v1/models` response. The Bun host reads declared context and output limits, input modalities and reasoning efforts, including OpenCode variants with `reasoningEffort`. The gateway keeps only recognized fields. A missing limit stays unknown. No model invocation is needed to view these hints.

To refresh a registered snapshot, remove the route and add it again after checking the new catalog. Removing a route removes its saved hints. Older routes continue to work without metadata.

插件注册时会保存该模型声明的能力。原插件更新后，先检查新目录，再移除并重新添加对应路由即可刷新。目录里的模型能力来自插件声明，实际可用额度仍以供应商为准。

### Use a registered Messages model with Claude Code

Check the protocol in `plugin discover` before binding. With the provider host and Rust gateway running, replace `demo/claude` with the exact Messages model you registered.

~~~sh
magpie-rust claude plugin/demo/claude
# Start a fresh Claude Code process. When finished, preview and undo.
magpie-rust reset claude --dry-run
magpie-rust reset claude
~~~

This changes the client's model and local gateway address. Requests with a bare model name use the bound model. Explicit provider and group names keep their routing rules. Reset restores the previous client settings and route. It leaves the registered plugin available. Remove the registration only after clearing any binding and saved profile references.

Choose a matching protocol for each client. The bridge does not translate across plugin protocols. A registered name alone does not guarantee that the backend accepts a particular endpoint. Gemini generateContent is unsupported here.
