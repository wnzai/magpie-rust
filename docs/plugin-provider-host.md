# Local Bun provider host

The main gateway runs trusted, enabled providers on demand with the [local plugin host](plugin-host.md) and a separately installed Bun. Bun runs with your OS privileges. Review the entire package and its dependencies first. A local catalog request can load enabled factories to discover providers, including packages that also expose MCP tools.

## Connect a Chat, Responses or Messages provider

Use the same configuration root for the gateway and all plugin commands. Replace the path and digest below with your reviewed values.

~~~sh
magpie-rust plugin host inspect /absolute/path/to/provider --json
magpie-rust plugin host trust --name sample /absolute/path/to/provider --sha256 REVIEWED_DIGEST
magpie-rust plugin host enable --name sample
# Sign in first if the provider requires it.
magpie-rust serve --listen 127.0.0.1:3431
~~~

On the local gateway with sharing disabled, `GET /v1/models` lists `plugin/sample/demo/echo` for model `echo` of provider `demo`. Use this ID in a request to the model's native endpoint. Chat and Messages accept `messages`, Responses accepts `input`, and all three support `stream: true`. The supervisor reuses each active account's worker and retires idle workers. Disable the plugin to block new requests. Explicitly registered bridge routes take precedence over a direct ID with the same name.

## Sign in and choose an account

~~~sh
magpie-rust plugin host auth-methods --name sample --json
magpie-rust plugin host login --name sample --provider demo --method 0
magpie-rust plugin host login --name sample --provider demo --method 1 --account 'demo#2' \
  --input region=cn --input-file /private/answers.json
magpie-rust plugin host login --name sample --provider demo --account 'demo#3' \
  --import-file /private/cookie.txt
magpie-rust plugin host accounts --name sample --json
magpie-rust group add rotation --strategy round-robin \
  --models 'plugin/sample/demo/echo@demo,plugin/sample/demo/echo@demo#2'
~~~

Each provider now returns method objects with a zero-based `index`, `type`, `label` and `prompts` instead of a list of type strings. Pass the selected method's `index` to `--method`. The desktop plugin center loads these declarations only when you click Sign in on an enabled plugin. It uses private temporary files for credentials and opens validated HTTPS or loopback authorization links in the system browser.

OAuth and API methods can ask for text, passwords and selections in order, including questions conditional on earlier answers. Terminal passwords and callback codes are hidden. For automation, use a private JSON object of string answers such as `{"city":"sh","secret":"REPLACE_LOCALLY"}`. Use `key` for an ordinary API key and `code` for a code callback. Repeated `--input name=value` overrides file answers. Arguments can appear in shell history and process listings. Keep secrets in files with mode 0600. An import passes the file text to the plugin's `auth.import` hook as a one-element array. Use one sign-in per file. Multiple returned accounts are rejected to avoid writing outside the selected slot.

The default sign-in slot is the provider ID. A request without a suffix uses the first saved slot, preferring the provider ID. Append `@demo#2` to select that slot explicitly. Missing explicit accounts require login. Use `--account 'demo#2'` with `status` or `logout` to inspect or remove only that account. The accounts list shows slot names, types, configuration state and expiry. Never use a secret as a slot name.

The first read migrates the old single credential to version 2 at the same path, keeping the original profile, approval digest and plugin fields. Each slot has its own private profile. Unix credential files use mode 0600. Back up the file and profile privately before upgrading if you need to downgrade. Older versions need the original format or a fresh login. Catalog discovery and inference coordinate renewal across processes using a private lock in each login profile. After a 401 the refresh hook sees the rejected access token as expired in memory. The host saves a successful renewal before retrying once. A temporary refresh failure returns 502 and leaves the stored credentials intact. A second refusal or a permanent expiry requires sign-in.

## Provider settings and runtime environment

For example, a local registration named `sample` can expose the provider ID `workbuddy`.

~~~sh
magpie-rust plugin host configure --name sample --idle-timeout-secs 15
magpie-rust plugin host configure --name sample --provider-option workbuddy.timeout=30
magpie-rust plugin host configure --name sample --unset-provider-option workbuddy.timeout
magpie-rust plugin host configure --name sample \
  --env-allow WORKBUDDY_TURING_SHIM_DIR --env-allow MAGPIE_WORKBUDDY_DEVICE_TOKEN
magpie-rust plugin host configure --name sample \
  --unset-env-allow MAGPIE_WORKBUDDY_DEVICE_TOKEN --inherit-path false
~~~

The supervisor retires an idle worker after 300 seconds by default. Use `--idle-timeout-secs` to set a per-plugin timeout of 1 to 86400 seconds. Active streams keep their worker alive.

Provider options are visible in process arguments. Use sign-in for secrets. In Desktop select the provider and enter its ID, which can differ from the local plugin name. Choose MCP to replace or clear only tool settings.

Environment grants persist variable names. Trusted code receives their current values during method discovery, login and provider execution. Treat each grant as permission to read and transmit the value. Only use `--inherit-path true` when you trust the host executable search path. Host control variables (`MAGPIE_RUST_*`, `MAGPIE_PLUGIN_*`), proxies and runtime injection variables are reserved. A plugin can still access files and the network as your OS user.

## Optional standalone bridge

For a dedicated listener, use the same inspect, trust and enable steps and then run the foreground daemon.

~~~sh
magpie-rust plugin host serve --name sample --provider demo --listen 127.0.0.1:3430
~~~

The daemon reports its gateway origin on stderr before the first authenticated catalog or generation request. In another terminal, use the same configuration root to register a route.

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

The gateway variable follows the bridge's sk-magpie- or local- format. The upstream variable must be a separate MAGPIE_PLUGIN_*_KEY with a nonempty printable ASCII value. The host sends it through a private worker input pipe. The plugin can read the supplied value and decide where to send it. The gateway bearer, cookies and client API keys stay local. See the caller metadata allowlist below. To rotate either variable, restart the corresponding process.

## Provider options

~~~sh
magpie-rust plugin host configure --name sample --provider-option demo.freeOnly=true --provider-option demo.limit=5
magpie-rust plugin host configure --name sample --unset-provider-option demo.limit
~~~

The last dot separates provider ID and option key. Values parse as JSON when possible. Use `'demo.label="true"'` to store a literal string. Assignments preserve other settings. Removals run last. `--clear` resets only MCP tool settings. Provider settings live in the approved plugin's private registry entry (0600 on Unix). Updating or rolling back the plugin clears them. Keep secrets out of command arguments and shell history. The plugin can read and disclose its own options.

Factories receive `magpie.option(provider, key)` (missing keys return `undefined`) and `magpie.options(provider)` (a read-only copy). `account()` returns the selected provider slot during login and authenticated calls, or `"default"` for anonymous calls. The proxy comes from explicitly allowed proxy environment variables. The reporting methods are no-ops and card actions are disabled. The next request after an option change loads a fresh worker. Active streams can finish on the previous worker.

## Supported hooks

Models using `@ai-sdk/anthropic` default to `messages`. POST to `/v1/messages` with a qualified model ID and a messages array. The adapter appends `/messages` to the configured base (typically ending in `/v1`) or accepts a complete matching endpoint. It preserves tool blocks, JSON message content and SSE events. It defaults to `anthropic-version: 2023-06-01` and uses the supplied upstream key as `x-api-key` unless the plugin supplies authorization or an API key header. The loopback daemon requires the same bearer authentication as Chat.

The catalog accepts @ai-sdk/anthropic, @ai-sdk/openai-compatible, @ai-sdk/openai and models without an SDK declaration. A model's provider.npm or api.npm takes precedence over the provider's npm. An explicit `protocol` field always wins. Without it, `@ai-sdk/openai` follows the upstream convention and defaults to native Responses, while `@ai-sdk/openai-compatible` and models without an SDK default to Chat. A Chat request to a Responses model, or a Responses request to a Chat model, is rejected before the loader or upstream fetch. For mixed catalogs, /v1/models reports the excluded count in diagnostic. Discovery fails if all declared models use unsupported SDKs.

The adapter runs config and provider.models with the selected provider's configuration. A model's ID can override its catalog key in the upstream request. A declared API base such as http://127.0.0.1:9000/v1 receives the protocol endpoint under that base. A base that already ends in /chat/completions or /responses is used as-is for the matching protocol and rejected for the other protocol. With an explicitly supplied API key the adapter calls auth.loader with getAuth returning an API account. The loader can supply baseURL, headers, apiKey and fetch. Anonymous use skips the loader. Built-in fetch refuses redirects. A plugin's custom fetch controls its own network behavior.

For Chat, Responses and Messages the host applies SDK defaults, loader headers, allowed caller headers and then `chat.headers(input, output)` in that order. Names are case-insensitive. Allowed caller headers are `x-magpie-session-id`, `x-magpie-caller-agent`, `x-magpie-caller-name`, `x-magpie-caller-via`, `x-request-id`, `anthropic-beta` and `openai-beta`. The four `x-magpie-*` fields are hook inputs only unless the loader or hook explicitly supplies them. The remaining three may reach the upstream. Non-string hook values are ignored. Hooks receive session, caller, model and provider context and may write `output.headers` or return headers. The host ignores invalid framing and routing headers and discards a failed hook's output.

Each request rechecks approval. Bun starts lazily and the supervisor retires idle workers. Check `protocols` in `plugin discover` or `magpie_protocol` in `GET /v1/models` before sending a request. Use `POST /v1/chat/completions` with `messages` for `chat`, or `POST /v1/responses` with `input` for `responses`. The same paths work via the main gateway with a registered `plugin/demo/model` ID. The daemon returns JSON with a Chat choices array or a Responses object, or streams text/event-stream over a flow-controlled pipe. It suppresses worker diagnostics. For upstream errors the host reads at most 16 KiB for a redacted message and preserves a valid `Retry-After` header. If no safe detail is available, it returns a generic `plugin_upstream_error`. Sign-in failures use `plugin_login_required`. Input and JSON replies are bounded at 4 MiB. The default timeout of 60 seconds includes the stream and can be set with --timeout. Existing calls may finish after a registration is disabled.

Timeouts and disconnects cancel the individual request. MCP waits for cleanup before reporting timeout. The supervisor sweeps the Unix process group or closes a Windows job on worker exit. Processes outside that group or job can survive. This does not restrict filesystem or network access.

The supported subset excludes provider migration, usage, check-ins, model catalog downloads and SDK protocol conversion. Gateway middleware and magpie.hooks require their own request and response lifecycle. Plugins that depend on those APIs or an authenticated desktop application need another integration.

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

## Local OAuth · 本地登录

The [original package checks](magpie-parity.md) used the public v0.14.13 macOS arm64 CLI with `doubao-work` 0.1.37, `kimi-work` 0.1.24 and `workbuddy` 0.2.98. All three passed simulated login, status, model listing, Chat, SSE and logout. Only WorkBuddy exercised refresh and rejection (401). Desktop apps, vendor accounts and upstream responses were simulated. For managed accounts, unsupported sign-in flows, full hooks or plugin pages, keep [original Magpie](plugin-bridge.md) running.

使用公开 v0.14.13 macOS arm64 CLI 和 `doubao-work`、`kimi-work`、`workbuddy` 三个原包进行[回环复验](magpie-parity.md)。三包均通过模拟登录、状态查询、模型列表、普通及流式聊天和登出。仅 WorkBuddy 验证了续期成功和拒绝续期（401）。桌面应用、供应商授权和上游响应均为模拟。托管账号、宿主不支持的登录流程、完整钩子和插件页面仍需[原版 Magpie](plugin-bridge.md#中文)。

After reviewing and enabling a plugin, choose a zero-based OAuth index from its methods. Use an interactive terminal for the private sign-in link. Only open a link you recognize. For code callbacks, pipe a single line from a private input source into login. The host accepts auto and code callbacks for five minutes. The plugin handles the browser or its own desktop window.

审查并启用插件后，从零开始选择 OAuth 方法编号。CLI 通过交互终端显示授权链接，请确认地址后再打开。桌面端会在系统浏览器打开经过校验的 HTTPS 或本机回环授权地址。授权码可在终端隐式输入，或从受保护的标准输入传入一行。自动回调及授权码的等待时间为五分钟。

Run `plugin host login` first (method 0 by default). Then `plugin host serve --oauth` reads the saved session for the same approved plugin and provider. Set a separate local gateway key with `--gateway-key-env`. The `--oauth` and `--api-key-env` flags are mutually exclusive.

先用 `plugin host login` 登录（默认方法编号为 0），再用 `plugin host serve --oauth` 读取同一已审核插件和供应商的本地会话并启动服务。用 `--gateway-key-env` 指定独立的本机网关密钥变量。`--oauth` 与 `--api-key-env` 互斥。

~~~sh
magpie-rust plugin host auth-methods --name workbuddy --json
magpie-rust plugin host login --name workbuddy --provider workbuddy --method 0
magpie-rust plugin host status --name workbuddy --provider workbuddy
magpie-rust plugin host serve --name workbuddy --provider workbuddy --oauth --gateway-key-env MAGPIE_PLUGIN_LOCAL_KEY --listen 127.0.0.1:3430
# After stopping the host / 停止宿主后
magpie-rust plugin host logout --name workbuddy --provider workbuddy
~~~

Use a separate gateway key as above. The local record is bound to the approved digest, plugin name and provider. It stores plaintext plugin fields next to the host registry (Unix 0600, profile 0700, Windows inherits the user directory ACL). Keep that directory private. Each login gets a new HOME. Plugins execute with your user privileges and may write other files. Logout removes the host record and its profile. Vendor revocation is separate.

请使用独立网关密钥。登录记录按插件名、供应商和审核摘要绑定，明文存放在注册表旁。Unix 文件权限为 0600，目录为 0700，Windows 继承用户目录权限。每次登录使用新 HOME。插件有当前用户的执行权限，可另写文件。登出删除本地记录和对应目录，远程撤销需在供应商处操作。

Status reports local presence and expiry only. On discovery or a request the host checks expiry, invokes the plugin's refresh hook when due and accepts loader updates through client.auth.set. A rejected renewal requires login again. Stop the host before logout. In-flight calls can finish. Real desktop integrations may need a supported app installation or an independent window. The temporary HOME cannot see a normal desktop profile by default.

状态只显示本地记录及过期时间。模型发现和请求时按需调用插件续期钩子，也接受加载器提交的更新。续期被拒时请重新登录。登出前先停止服务，已发出的请求可能继续完成。桌面插件可能需要安装指定应用或独立窗口，隔离目录默认看不到日常桌面配置。
