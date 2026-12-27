# MCP 路由 / MCP routing

[中文](#中文) · [English](#english) · [Verification](#verification)

## 中文

`magpie-rust mcp serve --client NAME` 通过标准输入输出提供 MCP 服务。初始工具列表为空，启动时无需网关、模型配置或账号。支持 `openwork`、`opencode`、`claude`、`codex`、`gemini` 和 `cursor`。客户端名称由启动参数指定，启动者负责选择身份。

### 注册和管理

以下示例使用独立目录。将可执行文件和端点替换为自己信任的服务。

```sh
magpie-rust --home ./demo mcp add local --client codex --timeout 30 -- /absolute/path/server --stdio
magpie-rust --home ./demo mcp add remote --url http://127.0.0.1:9000/mcp
magpie-rust --home ./demo mcp policy local --client codex --allow search --allow fetch --limit 10
magpie-rust --home ./demo mcp list
magpie-rust --home ./demo mcp doctor
magpie-rust --home ./demo mcp serve --client codex
```

在客户端 MCP 配置中使用 `magpie-rust` 作为命令，参数为 `["--home","/absolute/path/demo","mcp","serve","--client","codex"]`。用 `mcp disable local`、`mcp enable local` 或 `mcp remove local` 管理登记项，保持相同的 `--home`。每次发现或调用时重新读取配置。已在执行的请求可以完成。

- 重复 `--client` 可指定多个客户端。使用外部 stdio 命令或 HTTP 地址时，省略该选项会允许全部六种客户端。本地插件必须明确指定客户端。每次 `policy` 替换该客户端在此服务器上的策略。省略 `--allow` 时允许全部已公布工具。省略 `--limit` 时调用次数不限。额度按服务器和当前 `serve` 进程计数，已放行的失败、取消和超时请求也计入。重启后重新计数。
- 工具和提示词使用 `服务器名__原名`，例如 `local__search`。列表和直接调用都检查权限。工具限制仅适用于工具，提示词和资源按服务器可见性控制。资源 URI 由路由器封装，读取时使用列表返回的完整 URI。
- `mcp.json` 位于 `paths::config_path()` 对应配置文件旁边。使用 `--home` 时为 `DIR/.config/magpie-rust/mcp.json`。通过 CLI 显式登记，`mcp.lock` 协调并发读写，`mcp.approved` 保存登记内容的 SHA-256 摘要。单独复制或手改 JSON 会导致校验失败。摘要用于防止意外导入，拥有该目录写权限的进程应受信任。
- stdio 后端以当前用户权限直接执行 argv。只传递基础运行环境和 Magpie-Rust 配置路径。使用可信的绝对路径，避免在 argv 中放置凭据。HTTP 仅接受 HTTPS 和回环 IP 的 HTTP，禁止代理、重定向、URL 凭据、查询和片段。可用 `--bearer-env VARIABLE` 指定仅向该端点发送的 Bearer 令牌来源。
- `list` 和 `doctor` 仅检查本地登记。诊断只显示注册名称、状态、范围或错误类别，后端 stderr 丢弃。后端在第一次发现或调用时启动。默认超时 50 秒，可用 `--timeout` 设为 1 到 600 秒。

### 注册本地插件

以下示例假设已在同一配置目录中[审阅、信任并启用 calc](plugin-host.md)。`--plugin` 需要至少一个 `--client`，可重复指定。登记时只检查启用状态和源码摘要。探测会加载插件来发现工具。

```sh
magpie-rust --home ./demo mcp add math --plugin calc --client openwork
magpie-rust --home ./demo mcp doctor --probe math --json
magpie-rust --home ./demo mcp-client preview openwork --project ./my-project
```

确认 `clients.openwork` 的工具数量和预览路径。只有在项目路径正确时，才执行连接并在 OpenWork 中选择 **Reload engine**。如果使用 Claude Code，登记、预览、接入和撤销时都把 `openwork` 改为 `claude`。服务可见性不等于工具已获批准。

```sh
magpie-rust --home ./demo mcp-client connect openwork --project ./my-project
magpie-rust --home ./demo mcp-client status openwork --project ./my-project
```

要撤销项目接入并移除这条路由，先关闭测试项目。以下命令保留插件本身。

```sh
magpie-rust --home ./demo mcp-client disconnect openwork --project ./my-project
magpie-rust --home ./demo mcp remove math
```

快捷入口沿用 stdio 格式，自动解析当前程序的绝对路径并保留已验证的安装链接。`--plugin` 与 `--url` 和 `--` 后的命令互斥。同名登记会失败，原策略和锁定记录保留。禁用插件或修改源码后，插件宿主会拒绝调用。

### 主动探测与工具锁定

```sh
magpie-rust --home ./demo mcp doctor --probe --json
magpie-rust --home ./demo mcp doctor --probe --json --strict
magpie-rust --home ./demo mcp doctor --probe local --json
magpie-rust --home ./demo mcp pin local
magpie-rust --home ./demo mcp pin local --accept REVIEW_DIGEST
magpie-rust --home ./demo mcp pin local --revoke
```

普通 `doctor` 仍仅检查本地登记。显式探测连接已登记且启用的后端，每个服务只初始化和发现工具，按协议关闭会话。不会调用工具。JSON 数组逐项报告服务名称、状态、失败类别、协商版本、总耗时 `list_ms`、工具总数和各可见客户端的可用数量。失败的服务独立报告，禁用的服务跳过。

默认探测完成后返回 0，即使某个服务的 `state` 为 `error` 或 `auth`。脚本可加 `--strict`，所有服务都报告完毕后，只要有一项状态非 `ok` 就返回 1。HTTP、stdio 和插件均适用。空列表返回 0。配置错误或指定了未知、禁用的服务器时，命令会提前失败。`--strict` 必须搭配 `--probe`。

对于指向当前二进制的标准 `plugin host mcp` 登记，探测失败后会复查本机插件状态。快捷入口和旧的绝对路径命令都适用。保留原有 `why`，用 `detail` 和 `hint` 补充诊断和处理步骤。其他服务或无法确认原因时，两项均为 `null`。报告省略插件路径、源码和子进程 stderr。

- `plugin_unregistered` 先审阅来源，再执行 `plugin host inspect`、`trust` 和 `enable`。
- `plugin_disabled` 核对批准内容后执行 `plugin host enable --name NAME`。
- `plugin_changed` 检查源码和新摘要，重新审阅后再批准并启用。
- `bun_unavailable` 安装 Bun，将其目录加入运行探测的进程的 PATH。

首次 `pin` 直接锁定完整工具目录。再次执行只显示差异与审阅摘要，最多展示 20 条，`+`、`-`、`~` 分别表示新增、删除和字段变化。确认时用 `--accept` 加上完整摘要。后端目录或登记内容变化会使旧摘要失效。撤销后所有工具被拒绝，直至重新审阅和批准。禁用保留锁定，删除服务同时删除锁定。

锁定保存在受 `mcp.approved` 校验的 `mcp.json` 中。旧登记默认未锁定。每次列出或调用锁定服务的工具时重新获取所有分页，校验字段摘要。忽略 JSON 对象键序，覆盖描述、输入和输出 schema、注解、标题和扩展字段。变化或新增的工具无法调用。分页失败或重名时拒绝整次发现。注解由远端自报，锁定只验证公布的定义，无法保证实现安全或阻止后端在发现与调用之间改变行为。

## English

`magpie-rust mcp serve --client NAME` exposes one MCP server over stdio. It starts with an empty registry and requires no gateway, model or account. Supported names are `openwork`, `opencode`, `claude`, `codex`, `gemini` and `cursor`. The launcher chooses the client identity.

```sh
magpie-rust --home ./demo mcp add local --client codex --timeout 30 -- /absolute/path/server --stdio
magpie-rust --home ./demo mcp add remote --url http://127.0.0.1:9000/mcp
magpie-rust --home ./demo mcp policy local --client codex --allow search --allow fetch --limit 10
magpie-rust --home ./demo mcp list
magpie-rust --home ./demo mcp doctor
magpie-rust --home ./demo mcp serve --client codex
```

Use `magpie-rust` as the client command with arguments `["--home","/absolute/path/demo","mcp","serve","--client","codex"]`. Use `mcp disable local`, `mcp enable local` or `mcp remove local` with the same home. Discovery and calls reload the registry. In-flight requests may finish.

- Repeat `--client` to restrict a server. External commands and HTTP endpoints allow all six clients by default. Local plugin shortcuts require an explicit client. Each `policy` replaces that client's policy for that server. Omitting `--allow` permits all advertised tools. Omitting `--limit` allows unlimited calls. The counter covers admitted attempts, including failures, cancellations and timeouts. It resets on process restart.
- Tools and prompts use `server__name`, for example `local__search`. Tool policy applies to discovery and direct calls. Prompts and resources follow server visibility. Read resources using the exact URI returned by discovery.
- The registry lives beside the main configuration at `DIR/.config/magpie-rust/mcp.json` with `--home DIR`. Register through the CLI. `mcp.lock` coordinates readers and writers. `mcp.approved` records the SHA-256 digest of the registered file. A copied JSON file alone or a manual edit fails validation. This prevents accidental import. Trust writers to the configuration directory.
- Stdio launches argv directly with the user's privileges. Use trusted absolute paths and keep secrets out of argv. Children receive a small runtime environment and Magpie-Rust path settings. HTTP accepts HTTPS or loopback IP addresses over HTTP. Proxies, redirects, URL credentials, queries and fragments are disabled. `--bearer-env VARIABLE` supplies a token only to the configured endpoint.
- `list` and `doctor` inspect local registration. Diagnostics omit payloads and credentials. Backend stderr is discarded. The first discovery or call starts the backend. The default deadline is 50 seconds. Set `--timeout` to 1–600 seconds.

### Register a local plugin

First [review, trust and enable calc](plugin-host.md) under the same configuration root. Supply at least one `--client` with `--plugin`. Repeat it for additional clients. Registration checks the enabled state and source digest without executing code. The probe loads the plugin for discovery.

```sh
magpie-rust --home ./demo mcp add math --plugin calc --client openwork
magpie-rust --home ./demo mcp doctor --probe math --json
magpie-rust --home ./demo mcp-client preview openwork --project ./my-project
```

Check the tool count for `clients.openwork` and the project path. Connect only after reviewing the preview, then select **Reload engine** in OpenWork. For Claude Code, use `claude` consistently when registering, previewing, connecting and disconnecting. The client still controls tool approval.

```sh
magpie-rust --home ./demo mcp-client connect openwork --project ./my-project
magpie-rust --home ./demo mcp-client status openwork --project ./my-project
```

To undo this setup, close the project first. These commands remove the project binding and route while keeping the plugin itself.

```sh
magpie-rust --home ./demo mcp-client disconnect openwork --project ./my-project
magpie-rust --home ./demo mcp remove math
```

The shortcut saves the existing stdio format with the current executable's absolute path, preserving a verified installation symlink. Choose one of `--plugin`, `--url` or a command after `--`. A duplicate name fails and preserves existing policies and pins. The host rejects calls after disabling the plugin or changing its source.

### Active checks and tool pins

```sh
magpie-rust --home ./demo mcp doctor --probe --json
magpie-rust --home ./demo mcp doctor --probe --json --strict
magpie-rust --home ./demo mcp doctor --probe local --json
magpie-rust --home ./demo mcp pin local
magpie-rust --home ./demo mcp pin local --accept REVIEW_DIGEST
magpie-rust --home ./demo mcp pin local --revoke
```

Plain `doctor` stays offline. A probe connects once per enabled registered server, initializes, discovers tools and closes the session. It sends no tool calls. The JSON array reports `name`, `state` (ok, auth or error), `why`, negotiated `protocol`, elapsed `list_ms` including cleanup, total advertised `tools` and visible counts by `clients`. A pinned server also reports `drift` on success. Failures are reported per server. Supplying a disabled or unknown name fails before connecting.

By default a completed probe exits 0 even when individual rows report `error` or `auth`. Use `--strict` with `--probe` to exit 1 after printing all results if any row has a state other than `ok`. This applies to HTTP, stdio and plugins. An empty result exits 0. Registry errors and invalid selections can fail before reporting.

For a standard `plugin host mcp` command pointing to the current executable, a failed probe rechecks local prerequisites. This covers the shortcut and the original absolute-path command. The existing `why` remains available to desktop clients. The CLI adds `detail` and `hint` for the following cases. Both fields are null for other servers and unclassified failures. Reports omit plugin paths, source and subprocess stderr.

- `plugin_unregistered` Review the source, then inspect, trust and enable the plugin.
- `plugin_disabled` Check the approval and run `plugin host enable --name NAME`.
- `plugin_changed` Inspect the source and review its new digest before trusting and enabling it again.
- `bun_unavailable` Install Bun and add its directory to the probe process's PATH.

The first `pin` records the entire catalog. Run it again to review up to 20 additions, removals and changed fields. Pass the full review digest to `--accept`. The CLI discovers again and checks the digest against the registration, prior pin and new catalog. A concurrent update invalidates the review. Revocation denies all tools until a new snapshot is approved. Disabling preserves the pin. Removing the server deletes it.

Pins live in the approved registry. Existing entries remain unpinned. Every pinned list and call fetches all pages and checks field digests, ignoring JSON object key order. Titles, descriptions, schemas, annotations and extensions are covered. New and changed tools are blocked. Duplicate names and incomplete pagination fail discovery. Remote annotations are untrusted. A pin checks advertised definitions only. It cannot establish implementation safety or prevent changes between discovery and execution.

## Protocol and lifecycle

The router negotiates MCP 2025-11-25, 2025-06-18, 2025-03-26 and 2024-11-05 independently on each side. It supports ping, parallel discovery, tools, prompts and resources, with 100 entries per client page. Each backend list is bounded to 128 pages and 10,000 entries. A failed backend is omitted from discovery and reported on stderr. Tool results retain structured content, images and tool errors.

Stdio children and Streamable HTTP sessions are reused within one process. HTTP uses POST with JSON or SSE responses, negotiated version and session headers. A dead subprocess or HTTP 404 on an existing session triggers reconnection on the next request. Failed calls are never replayed. Cancellation and timeouts send a best-effort cancellation notification. On EOF or termination, the router closes child stdin, waits up to 500 ms before killing a lingering direct child, and attempts HTTP session DELETE.

Each `mcp serve` process serves one stdio client. The optional [loopback MCP Hub](mcp-hub.md) supports authenticated HTTP sessions and explicit sharing of stateless stdio backends. [On-demand discovery](mcp-on-demand.md) supports a GET stream for tool list changes. Event replay, progress forwarding, resource subscriptions, resource templates and OAuth are outside this implementation.

## Verification

```sh
cargo test --locked --test mcp
cargo build --locked
python3 tests/mcp_pin.py target/debug/magpie-rust
python3 -m venv /tmp/magpie-mcp-sdk
/tmp/magpie-mcp-sdk/bin/pip install 'mcp==1.30.0'
/tmp/magpie-mcp-sdk/bin/python tests/mcp_sdk.py target/debug/magpie-rust
```

The Rust tests cover concurrent registration, empty startup, pagination, client isolation, HTTP recovery, redirect refusal and credential isolation. The Unix stdio test uses Python 3 for cancellation, timeout and crash recovery. The SDK test uses a temporary home, one stdio server and one loopback HTTP server. It checks two identically named tools, policy enforcement, structured output, image data, prompts, resources, PID reuse and child reaping after EOF.

References

- [MCP lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
- [MCP transports](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)
- [Original Magpie router](https://github.com/yetone/magpie/blob/main/docs/subsystems/mcp-router.md)
