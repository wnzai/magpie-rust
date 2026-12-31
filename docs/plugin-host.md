# Local Bun plugins

Set `magpie.maxConcurrency` in package.json to an integer from 1 to 1000. Each `plugin host serve` process shares that many slots across model discovery and Chat, Responses and Messages generation. Streams hold a slot until completion, failure or disconnect. A full host immediately returns HTTP 429 with `Retry-After: 1`. Omit the field for unlimited concurrency. Larger integers are capped at 1000. Invalid values are ignored. Separate processes have independent limits.

[Install a community package by name](plugin-install.md)

[Community packages, skill grants and Chat scopes](community-compatibility.md)

[Try Calc from download through disconnect](calc-quickstart.md)

[Gateway middleware](#gateway-middleware) · [Offline middleware checks](#offline-middleware-checks) · [中文说明](plugin-host.zh-CN.md)

The optional host exposes a single local OpenCode plugin over MCP stdio. It needs Bun. Use an existing installation or set up the private runtime below. Gateway middleware is off by default. The original Magpie inventory and loopback routes remain available under [plugin bridge](plugin-bridge.md).

### Bun executable lookup and recovery

Check with `magpie-rust plugin host bun --json`. If missing, run `magpie-rust plugin host setup-bun`, then check again. Only setup downloads Bun 1.5.0 from GitHub. It verifies both the archive and executable against pinned SHA-256 values before replacing the managed copy under `~/.magpie-rust-bun`. Both the probe and launch select the first compatible executable (≥ 1.5.0) on absolute PATH entries, then the verified private copy, then standard macOS locations. An old PATH entry is skipped. On failure the local CLI lists rejected paths and reasons. The diagnostic runs the selected executable with `--version`, so use trusted PATH entries.

The host keeps the original PATH and user HOME out of plugin workers.

On macOS, GUI apps launched through LaunchServices inherit a minimal system `PATH` (such as `/usr/bin:/bin:/usr/sbin:/sbin`) that omits Bun. When `PATH` contains `/usr/bin` and `/bin` and has no compatible Bun on PATH or in private storage, the host checks three standard locations in order:

1. `~/.bun/bin/bun` under the current OS user's system account home directory (queried from the OS user database rather than `$HOME`, so probes and `mcp serve` work even though the MCP router clears `HOME` in child processes)
2. `/opt/homebrew/bin/bun`
3. `/usr/local/bin/bun`

The host never searches the project working directory, `--home` / `MAGPIE_RUST_HOME`, `MAGPIE_RUST_CONFIG`, relative `PATH` entries, or plugin files. Every macOS fallback candidate must be a regular, non-setuid/setgid executable owned by the current user or `root`, not world-writable, with non-world-writable directories owned by the current user or `root` and any symlinks staying inside its install prefix (`~/.bun`, `/opt/homebrew`, or `/usr/local`). If no safe binary can be verified, the host refuses to launch it and reports `bun_unavailable`: install Bun in a standard location with safe ownership/permissions or put a trusted Bun directory on `PATH`, then retry.

**Trust the whole package before using it.** Bun runs with your OS privileges. The host clears the inherited environment, sets a temporary home and working directory, and disables automatic package installation and dotenv loading. These measures do not sandbox code. A plugin can access your files, network and subprocesses. The supervisor sweeps the Unix process group or closes a Windows job on worker exit or cancellation. Processes outside that group or job can survive. This does not restrict filesystem or network access. Review the source, imports and dependencies, and give the resulting MCP server only to callers you trust.

A self-contained package may declare a local JS/TS entry in `package.json` under `magpie.middleware`. The host checks existing exports, main and index candidates first. Inspect the selected entry and digest before trusting it. Unpacking never runs install scripts, applies plugin options or grants permission to run. An offline case suite does not verify streaming behavior.

## Review a local npm tarball

Use a local archive and the exact SHA-512 integrity value from a trusted release record. Choose a fresh directory inside an existing parent you control. For the calc release below, substitute your paths and the full integrity string.

~~~sh
magpie-rust plugin host unpack ./tools-calc-0.1.0.tgz --integrity 'sha512-9qTkmGQcckIfnQSXMxAJsL7L2hvBCJ+eBhMCrOqKnR88EPSS8QiiRgCJJAABX78jSnlAXFsbnjXre+vILz5B0w==' --dir /absolute/path/to/calc --json
~~~

Unpack verifies the compressed bytes before reading the archive. It strips the npm `package/` prefix and checks the staged source with the same rules as inspect. It publishes the complete directory in one move that refuses to replace an existing target. A failed unpack cleans up its staging directory. Keep the parent under your control throughout the operation. A forced process termination can leave a temporary directory there.

The command accepts one gzip stream with regular files and directories, a package.json with a name and version, and a supported entry. It rejects links, special files, duplicate paths, traversal, PAX and GNU extension records. Limits are 64 MiB compressed, 80 MiB of tar data, 64 MiB of files, 8192 tree entries including implicit directories and the root, and 32 levels. Archive permissions and ownership are discarded.

The report lists files, total bytes and manifest fields to review. Its `source` matches the inspect result. Integrity verifies the archive against your chosen value. Review every file and import, including bundled dependencies, before deciding whether to run the code. Unpack runs no scripts, installs no dependencies and writes no registration. After review, run inspect and compare the entry and SHA-256 to the report. To update an existing registration, use a fresh directory and follow the version switch instructions below.

The unpack report records `executed: false`. A `bun_entry` with `source.manifest.executable.entry_source: "main"` means a static check found the entry. An `offline_page` passed the snapshot preflight, and a `skill_snapshot` matched the exact reviewed Skill Usage package. Only a separate export verifies HTML generation. A declared `page_service` remains unsupported even when the module entry passes inspection. `unsupported_page` reports the reason snapshot preflight failed.

Unpacking and `plugin add ./package` are review steps. Snapshots require a registry installation in the same configuration root. Use the exact `plugin add NAME@VERSION --json` command when shown, then compare the installed `source.sha256` with the reviewed tree digest before following the installed export instructions. If the exact release is unavailable or the digest differs, stop before exporting.

## Register and serve

Choose a dedicated, self-contained directory or a single JS/TS file. Include all local dependencies in the directory. A single file supports built-ins and bundled code. The host refuses links, special files, bunfig.toml and packages over 64 MiB, 8192 entries or 32 levels. Use a directory containing just the plugin and reviewed dependencies, outside the configuration directory.

~~~sh
magpie-rust plugin host inspect /absolute/path/to/calc --json
magpie-rust plugin host trust --name calc /absolute/path/to/calc --sha256 REVIEWED_DIGEST
magpie-rust plugin host enable --name calc
magpie-rust plugin host list --json
magpie-rust plugin host mcp --name calc
~~~

Inspect reads files without loading JS. Compare the entry, package, version and SHA-256 to the source you reviewed. Replace REVIEWED_DIGEST with the full digest from that inspection. Trust records an approval and leaves it disabled. The local state lives in plugin-host.json beside magpie-rust.env. Use the same global --home DIR for every command and the server if you use an isolated home.

Set the MCP client's stdio command to magpie-rust with arguments plugin host mcp --name calc. The server accepts newline-delimited JSON-RPC and supports initialize, ping, tools/list and tools/call. A client can call calc_eval with arguments {"expression":"0.1+0.2"}. The prefix is the registered name. Names are limited to 24 ASCII letters, digits, underscores or hyphens. Tool names are truncated to 64 characters and collisions fail.

The host runs one request at a time and queues up to 16 more. A notifications/cancelled message removes a queued request before execution or stops and waits for the running Bun child. IDs match by type and value. Cancellation cannot undo effects a tool already produced. Closing stdin discards queued work and stops the active child.

To route the plugin through the [MCP router](mcp.md), use the same configuration root as the trust commands. Substitute the absolute path to your installed binary.

~~~sh
magpie-rust mcp add math --client codex -- /absolute/path/to/magpie-rust plugin host mcp --name calc
magpie-rust mcp serve --client codex
~~~

The router starts the backend on demand and exposes math__calc_eval, math__calc_convert and math__calc_date. For the absolute path to the same executable followed by `plugin host mcp`, the router passes its resolved Magpie-Rust configuration path, including default and XDG locations. It keeps HOME and XDG_CONFIG_HOME out of the child environment. If you used --home DIR, pass it to both router commands before mcp.

Each list or call starts a new Bun process with a private copy of the reviewed files. The digest covers relative paths, contents and the selected entry. Version changes and dependency edits require another inspection, trust and enable. Restart the server after changing an approval. A disabled or removed registration blocks subsequent calls, including in existing sessions. An already running invocation can finish. The default worker timeout is 30 seconds, adjustable with --timeout 1 through 600. Each input line and worker result is limited to 4 MiB. The host discards worker logs and reports generic failures to avoid printing private inputs.

~~~sh
magpie-rust plugin host disable --name calc
magpie-rust plugin host uninstall --name calc
~~~

Uninstall removes the registration, leaving the source under your control.

## Compatibility

The host selects exports["./server"], main, exports["."] or an index file in that order. It accepts server factories exported as functions or as objects with a server function. A factory returns a tool map with description, args and execute. Supported argument forms are JSON Schema objects and common Zod v3/v4 shapes and objects. Zod parses arguments and applies defaults before execute. For plain JSON Schema the host checks required fields and the tool handles further validation.

Strings, output strings, text content arrays and JSON results become MCP text. Calls have a temporary directory, worktree, abort signal and empty identity strings. There is no shared JS session, agent client API, skills library, media attachment conversion or per-agent policy. The MCP host supports tools only.

### Configure a tool plugin

For an inspected and trusted ModelLens registration called `lens`, create a local file outside the plugin directory. Replace the path with an absolute path to your monitor's cached status. This example does not enable live probing.

~~~sh
printf '%s\n' '{"allow_probing":false,"status_file":"/path/to/status.json"}' > lens-options.json
magpie-rust plugin host configure --name lens --file lens-options.json
~~~

The host copies a JSON object (up to 64 KiB) into the local registry and passes it to the MCP tool factory as its second argument. Changes replace all settings. Restart the client connection to pick them up. Settings are visible to the plugin, which can include values in its output. Never put secrets here. No manifest defaults are applied automatically. This does not configure providers, middleware or page services.

Run `magpie-rust plugin host configure --name lens --clear` to reset. Disabling retains the settings. Updating, rolling back, re-trusting or uninstalling removes them. Before downgrading to a CLI that predates this command, clear settings for every configured plugin so the older CLI can read the registry.

### Tool results

For a failed inventory lookup, return `{ isError: true, content: [{ type: "text", text: "Item not found" }] }`. This lets the client distinguish a failed lookup from a successful one with zero stock. For a successful lookup, a plugin can supply both text and an object in `structuredContent`. Without text, the host also renders the object as JSON for text-only clients. Ordinary JSON values keep their text representation.

## Switch versions without updating Magpie-Rust / 单独更新与回退

Keep two separate reviewed copies of the same package. Inspect the new code and dependencies before accepting. A preview computes a review digest over the operation, name, registration and target. It never loads JavaScript. Replace each placeholder with the matching preview's full `review` value. Do not pipe unreviewed output into approval.

保留同一插件的两个独立目录。先审阅代码和依赖，再核对预览中的路径、版本与摘要。预览不执行插件。下列两个占位符分别填写对应预览的 `review` 值。每次切换后都要单独启用，再重启该插件的宿主或重连相应客户端。

~~~sh
magpie-rust plugin host update --name calc /absolute/path/calc-v2 --json
magpie-rust plugin host update --name calc /absolute/path/calc-v2 --accept UPDATE_REVIEW
magpie-rust plugin host enable --name calc

magpie-rust plugin host rollback --name calc --json
magpie-rust plugin host rollback --name calc --accept ROLLBACK_REVIEW
magpie-rust plugin host enable --name calc
~~~

Each switch leaves the plugin disabled. After enabling it, restart the affected host or reconnect the client. An update keeps one previous approval, with no file copies. Rollback still works if the new copy breaks, provided the old files remain unchanged. A further update replaces that history. Rollback, re-trusting or uninstalling clears it. No automatic downloads, version ordering, dependency installation or publisher verification. Already dispatched work can finish.

Disabling, replacing or rolling back an approval invalidates existing MCP plugin sessions and old switch previews, even if you return to the same files.

更新只保留上一次的批准记录，不复制文件。新版损坏时，只要旧目录未变就能回退。再次更新会覆盖记录，回退、重新信任或卸载会清除记录。禁用或更换批准记录后，旧 MCP 插件会话及切换预览失效，即使回退到相同文件也需重新连接和预览。请自行核实来源及版本顺序，命令不会下载插件或安装依赖。已发出的请求仍可能完成。

## Gateway middleware

Review, inspect, trust and enable the entry as below. Start a foreground gateway with one explicit binding. Replace REVIEWED_DIGEST with the complete approved SHA-256. Use the same isolated home as the registration. The example assumes a local test upstream.

~~~sh
magpie-rust --home /tmp/check-home serve --listen 127.0.0.1:8787 --upstream http://127.0.0.1:9000 \
  --middleware tags --middleware-sha256 REVIEWED_DIGEST --middleware-model demo --middleware-hook response
~~~

Choose `request`, `response` or `both`. For a reviewed system-prompt entry use `--middleware-hook request --middleware-options '{"system_prompt":"Be brief."}'`. Options are visible in the command line. Keep them free of secrets. The binding lasts for this process only. Restart without the middleware flags to restore ordinary forwarding. Disabling, removing, re-trusting or changing the source blocks further matching calls until an appropriate approval is restored. An invocation already in progress may finish. Review changes and restart with the new digest.

Only exact `POST /v1/chat/completions` and the specified incoming model match. Other paths and models use normal forwarding. The listener must be loopback, with a direct upstream and no fallback or Anthropic override. Matching requests with a query, privacy mode, caller authentication or a registry containing named routes, providers or groups are rejected. For request and response hooks, successful responses must be buffered JSON.

### Streaming chat

Use `--middleware-hook event` with `stream:true` and a reviewed `onEvent` entry such as think-tags in strip mode. This mode requires successful SSE responses. Each stream starts one Bun process with fresh state. The host checks the enabled approval and its generation before and after each event. Disabling and re-enabling, re-trusting, updating or rolling back requires restarting the binding, even when the digest returns to its original value. An idle stream checks on the next event. Startup and each hook exchange have a one-second timeout. Closing the connection cancels the worker and releases its temporary copy.

The stream uses the reviewed snapshot taken at startup of that worker. Source edits alone are checked on the next launch. The host limits each SSE event to 1 MiB before and after rewriting and each worker exchange to 4 MiB. Only string content in `choices[].delta.content` can change. A hook cannot rewrite the choice index or finish reason. An interrupted response is recorded as incomplete, without estimating missing tokens. The gateway keeps the existing completion rules for finish reasons and `[DONE]`.

The native SSE scanner handles fragmented UTF-8, CRLF and multiline data. The hook receives only choice indices, text deltas and supported finish reasons. It can replace text or return undefined to keep the original. Tool arguments, usage, identifiers and headers stay in Rust. The host preserves termination and usage events. Event filters, dropped events, non-text content, other protocols and combined streaming and request hooks are unsupported. Startup failure blocks forwarding. Failure after HTTP headers closes the stream with a body error and records an incomplete response. No retry or synthetic finish is emitted.

In a loopback run with the reviewed community think-tags 0.1.3, the first frame arrived in 33 ms before the next frame was released. Two overlapping streams kept separate state. The completed stream recorded 12 input and 3 output tokens. The cancelled worker disappeared within 40 ms of disconnect. These are single observations on the debug setup below.

The worker runs with your OS privileges. It receives only the selected message data and non-secret options. Text itself may contain sensitive information. The host supplies no credentials, headers, inherited environment, model, route or account details. The request hook sees plain `messages` with only role and string content. The response hook sees `choices[].message.content` strings only. Reject unsupported shapes rather than passing arbitrary metadata through. The host replaces just the selected fields, keeps routing and upstream usage in Rust, and recalculates response length. Each hook runs in a fresh Bun process with independent state and a one-second execution timeout.

For non-streaming bindings, the gateway checks the selected exports at startup. Both request and response-only modes require plain text messages with just role and string content. Duplicate top-level keys on this endpoint fail before model selection. Model-specific system-prompt rules lack model and provider context. think-tags can strip text but its to_content mode lacks reasoning fields. fix-tool-args requires tool arguments outside this projection. Responses with null content or tool-only choices fail validation.

The native guard checks the original request and any rewrite. Request size and task admission use the larger byte count. A hook rejection returns 403, execution or validation failure returns 502, and timeout returns 504. The host suppresses plugin messages and signals `x-should-retry: false`. Request hook failures stop before forwarding. The gateway records the original buffered response once before awaiting the response hook, including when the hook fails or the client disconnects. An unexpected SSE response counts as a failed call with no invented tokens. The gateway does not replay the request.

On Apple M5, macOS 26.5.1, Bun 1.5.0 and a Rust 1.100.1 debug build, we measured complete loopback HTTP calls to a synthetic upstream, 20 sequential samples after two warmups per setting. The pinned community revision below supplied system-prompt 0.2.1, block-patterns 0.1.1 and think-tags 0.1.3. The first inserted a system message, the second blocked the test phrase with zero upstream calls, and the third stripped a leading thinking block.

| Setting | Median ms | p95 ms |
| --- | ---: | ---: |
| Disabled | 0.83 | 1.70 |
| system-prompt request | 32.52 | 49.27 |
| think-tags response | 23.27 | 33.50 |

### Repair streaming tool arguments

A model can split a file search across chunks and omit quotes around the glob. The client then cannot parse the arguments. Review [fix-tool-args 0.1.7](https://github.com/magpie-community/plugins/tree/3d180bdb8f7b914c62e73e4f6c5d784c27836cfe/packages/fix-tool-args), register it as `repair` using the steps below and enable it. Substitute your digest, upstream URL and model name.

~~~sh
magpie-rust --home /tmp/check-home serve --listen 127.0.0.1:8787 \
  --upstream http://127.0.0.1:9000 --middleware repair \
  --middleware-sha256 REVIEWED_DIGEST --middleware-model demo \
  --middleware-hook event-tool-calls
~~~

The same direct streaming Chat restrictions apply. The original `event` mode still edits text only. This separate opt-in exposes tool names, identifiers and potentially sensitive arguments to the plugin. It may hold fragments until the finish event, delaying display. The gateway never executes tools. Keep client approvals enabled and check the final arguments before approval. Discard incomplete calls on malformed or interrupted streams.

On Unix with Python 3.9+, replay the pinned upstream cases from the source directory linked above. The test checks the file digests before running the plugin, compares 49 streams and requires rejection of malformed choices and a stream ending with a pending call. No model account is needed.

~~~sh
python3 -IB tests/community_stream.py "$(command -v magpie-rust)" "$(command -v bun)" \
  /path/to/plugins/packages/fix-tool-args
~~~

## Offline middleware checks

Review the JS entry and its imports first. For a package declaring only `magpie.middleware`, inspect the unpacked directory. A standalone file also works if it has no local imports. Use an isolated home consistently and replace REVIEWED_DIGEST with the inspected SHA-256 after review.

~~~sh
magpie-rust --home /tmp/check-home plugin host inspect ./think-tags.middleware.js --json
magpie-rust --home /tmp/check-home plugin host trust --name tags ./think-tags.middleware.js --sha256 REVIEWED_DIGEST
magpie-rust --home /tmp/check-home plugin host enable --name tags
magpie-rust --home /tmp/check-home plugin host check-middleware --name tags --cases ./cases.json --json
~~~

The host checks the enabled approval against a private source copy and runs the suite in one fresh Bun process. It clears the environment, disables auto-install and dotenv loading, discards logs and kills the worker on timeout. The default is 30 seconds for the whole suite. Use `--timeout` with 1–600 seconds. **Bun runs with your OS privileges.** Offline means the host makes no gateway calls. Code can still access files, network and subprocesses, and detached processes can survive the timeout. Use reviewed code and synthetic data.

The cases file is a regular JSON file up to 4 MiB. The worker result has the same limit. Use a nonempty array with a nonblank `name` and at least one request, event or response per case. A separate file is data outside the approval digest. A file inside an approved directory participates in its digest.

The runner follows the [community assertions](https://github.com/magpie-community/plugins/blob/3d180bdb8f7b914c62e73e4f6c5d784c27836cfe/scripts/middleware.mjs). It uses the default export or named exports, with at least one supported hook. Cases run in order, sharing module globals. Each case gets a fresh `ctx.state`, defaults for `protocol` (anthropic), `model` and `path` (empty), `stream` (false), then `ctx` overrides and case `options` (default empty object).

- `request` runs `onRequest`. With `provider`, an accepted request continues through `onProvider`. The first `ctx.reject(status, message)` wins. Match `reject.status` and optionally a substring in `reject.message`.
- `events` contains objects with `data` and optional `event`. Object data goes to `onEvent` in order, filtered by the module's optional `events` list. Strings such as `[DONE]` pass through. A null return drops the event.
- `response` runs `onResponse` with `status` defaulting to 200. Hooks can be async. They receive JSON copies. Returning undefined keeps the original input, even if the copy was mutated. A null provider result also preserves the request.
- `expect_request`, `expect_events` and `expect_response` use deep equality. Omitted expectations mean unchanged input. Missing hooks pass inputs through. This covers parsed JSON and JS numbers. Raw SSE framing, gateway routing, moejs, account hooks, usage and strategies are outside the check.

The JSON report lists `name`, `sha256`, `total`, `passed`, `failed` and ordered `cases` with names and failure categories. Exit 0 means all passed. Exit 1 with a report on stdout means a mismatch or hook exception. An exception marks that case `hook_error` and the suite continues. A setup, import, timeout or worker failure returns exit 1 with a JSON error on stderr. Case names are printed, so keep secrets out of them.

Packages that declare only `magpie.gateway` can opt into this same offline runner with `inspect --middleware-entry`. The selected gateway approval is marked `strategies_only`, and `check-middleware` accepts strategy cases with `strategy`, synthetic `seats`, optional `pool` and `options`, and an expected key order. The runner invokes the named strategy on copies, rejects thrown errors and non-permutations, and reports `missing_strategy` when the export is absent. This validates ordering behavior in isolation. It does not call the real gateway, route a request, select an account or group, or make a provider call. The native magpie-rust routing groups never invoke these plugin strategies. A strategies-only approval is rejected by MCP, provider serving and live middleware routes, even after it is enabled.

### Compatibility and cost

We compared the original cases against the pinned community script above with Bun 1.5.0. All 101 matched. Changing one expected value per suite produced the same single failing case in both runners. The table shows whole-command wall time for a debug build on Apple M5, macOS 26.5.1, Rust 1.100.1. Each suite ran 20 times after two warmups. The timings include CLI startup, copy, hashing and Bun. RSS is the largest maximum resident set size reported by macOS `time -l`, in MiB.

| Package | Cases | Median ms | p95 ms | RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| think-tags 0.1.3 | 10 | 41.34 | 47.14 | 17.62 |
| system-prompt 0.2.1 | 40 | 37.52 | 48.38 | 21.12 |
| fix-tool-args 0.1.7 | 51 | 29.50 | 31.97 | 23.44 |

## Reproducing the compatibility check

Reviewed @magpie-community/tools-calc 0.1.0 from the [npm release](https://registry.npmjs.org/@magpie-community/tools-calc/-/tools-calc-0.1.0.tgz), listed in the [community registry](https://github.com/magpie-community/plugins/blob/3d180bdb8f7b914c62e73e4f6c5d784c27836cfe/registry.json). The release contains index.mjs, calc.mjs, package.json and README.md, with no dependencies or lifecycle scripts. The release entry matches the pinned repository. The repository's newer date validation differs from the published implementation. The test used the published files unchanged.

- Archive integrity from the npm manifest, verified before extraction
  sha512-9qTkmGQcckIfnQSXMxAJsL7L2hvBCJ+eBhMCrOqKnR88EPSS8QiiRgCJJAABX78jSnlAXFsbnjXre+vILz5B0w==
- Host digest of the extracted package
  049dfabff3c4243509b7a8d50f17e83ef3a628df0ac8cd1a22aa2e60a5ec9bc5
- Bun 1.5.0, macOS arm64, temporary HOME, isolated PATH, MCP 2025-03-26

| Tool | Arguments | Result |
| --- | --- | --- |
| calc_eval | {"expression":"0.1+0.2"} | {"exact":"3/10","decimal":"0.3"} |
| calc_convert | {"value":"1","from":"GiB","to":"MB"} | {"exact":"16777216/15625","decimal":"1073.741824","unit":"MB"} |
| calc_date | {"date":"2024-01-31","add":"1mo"} | 2024-02-29 |

For the local regression suite, set `MAGPIE_TEST_BUN` to the absolute path of a trusted Bun binary and run `cargo test --locked --test plugin_host --test plugin_bridge --test mcp`. The Ubuntu pull request and main branch jobs verify Bun 1.5.0 and set this variable before running Cargo. Without it, tests that require Bun skip execution.

The middleware tests cover offline assertions, request rejection, guard checks, expanded input budgets, response rewrites, and two independent SSE streams. They check usage after a successful flush and again after restarting the gateway. They also exercise cancellation, timeout and revocation after a version rollback. These checks use local fixtures and require no MCP Hub or external provider.

For cancellation coverage, run python3 tests/plugin_queue.py target/debug/magpie-rust /absolute/path/to/bun after building. The loopback fixture checks the execution marker directly and through the router.

The upstream reference is [host.js](https://github.com/yetone/magpie/blob/00a6e1dc651544fe0f7297556e5372739c2d473c/internal/plugin/host.js) and [plugin tools](https://github.com/yetone/magpie/blob/00a6e1dc651544fe0f7297556e5372739c2d473c/docs/subsystems/plugin-tools.md).

### Native Reserve routing

`plugin check` and `plugin add` recognize the reviewed name, version and source digest of Reserve 0.1.0. The status `native_strategies` points to two built-in policies. The JavaScript package remains `review_only`. Modifying its entry file removes the dedicated hint. Neither Bun nor a plugin installation is required to use the built-in policies.

~~~sh
magpie-rust plugin check @magpie-community/middleware-reserve@0.1.0
magpie-rust plugin add @magpie-community/middleware-reserve@0.1.0
~~~

Replace team/alpha and backup/beta with your configured targets. Select group/work or group/preferred as the request model.

~~~sh
magpie-rust group add work --models team/alpha,backup/beta --strategy reserve/ceiling --ceiling 80
magpie-rust group add preferred --models team/alpha,backup/beta --strategy reserve/accounts-first
magpie-rust group list
~~~

- `reserve/ceiling` prefers other targets at 80% of a configured local token budget. Choose a whole percentage from 1 to 100. This changes the order and does not cap spending.
- `reserve/accounts-first` prefers OAuth subscriptions before API targets. Paid fallback can incur charges.

Both policies use local ledger data without querying remote balances. See [routing checks and differences](../tests/registry_reserve.md).

### Offline Agent Office usage snapshot

Rust renders a script-free list using the names and icons in 0.3.23. Only recognized clients are included, so totals may differ from gateway usage. Cache tokens are excluded. Defaults are UTC and English. Replace REVIEWED_DIGEST with source.sha256 from the installation result. Review the package and digest first, then pass `--allow-usage-day` only when you want the snapshot to read the local ledger. The export aggregates today's input and output tokens by known agent, labels the selected UTC offset, and embeds no events, paths, prompts, models, tasks, accounts or keys. Without that flag the ledger is not opened. Hooks, package binaries and live polling are never run.

~~~sh
magpie-rust plugin add @magpie-community/page-agent-office@0.3.23 --json
magpie-rust plugin host page --sha256 REVIEWED_DIGEST --output /absolute/path/office.html \
  --allow-usage-day --day-offset-minutes 480 --lang en
~~~

The resulting file is offline and fixed until it is regenerated. It cannot report current activity. Keep the output file private because it contains the aggregate you explicitly authorized.

## Mail Watch local preview

Install the reviewed 0.1.0 package, then preview recent gateway errors. Only `--recent-minutes` reads the usage ledger (1–1440 minutes). This command runs locally without executing plugin hooks, contacting a mail service, sending messages or saving a cursor.

~~~sh
magpie-rust plugin add @magpie-community/hooks-mail-watch@0.1.0
magpie-rust plugin host mail-watch --recent-minutes 60
~~~

For a simulation, pipe one JSON object of up to 8 MiB. This example shows one rate limit and one low quota.

~~~sh
printf '%s\n' '{"watch":{"quotaLow":true},"scans":[{"now_ms":1800000000000,"usage":[{"provider":"demo","status":429}],"quotas":{"demo/example":{"quota":{"windows":[{"name":"day","used":92}]}}}}]}' | magpie-rust plugin host mail-watch --json
~~~

Supply chronological scans with now_ms in milliseconds. Each scan processes new usage rows first, then quota snapshots. An optional watch.providers list limits providers. The resetsAt field accepts epoch seconds, milliseconds or RFC 3339 timestamps.

- Handed-on attempts are skipped. Errors cool down by provider and err_type (status if absent). Quotas cool down by account, window and severity. Exhaustion alerts are on by default. Set watch.quotaLow to true for early alerts at watch.quotaLowPct (default 90).
- Default cooldownMinutes.error and cooldownMinutes.quota are 10 and 240. maxMailsPerHour defaults to 20. The optional watch.clearOnRecovery releases a cooldown on a matching successful error type or a quota below the threshold. State lasts one invocation. The capped count reports alerts skipped by the rolling hourly limit.

## Skill Usage from one exported session

Install the reviewed dashboard and pipe **one** Codex or Claude Code JSONL session to it. Use a new file in a private folder. The HTML includes skill names, the client and daily counts, so check it before sharing.

```sh
magpie-rust plugin add @magpie-community/page-skill-usage@0.3.1 --json
magpie-rust plugin host skill-usage --agent codex --output skills.html --lang en < session.jsonl
```

For Claude Code use `--agent claude`. The input limit is 8 MiB. Use UTC timestamps. The dashboard covers the last 90 UTC days through today, initially showing 30. Empty input shows zero. After installation, export works offline without Bun. It checks the installed tree again, reads stdin only for session data and never starts the package service. The sandboxed page runs the reviewed display logic locally. No session discovery, live updates, or source editor.

Explicit counts include structured skill calls, Claude command tags and Codex skill injection tags. Plain text mentions and shell variables are ignored. A recognized read of SKILL.md is an inference, counted once per skill per Codex turn or per UTC day without a turn. Explicit activity takes priority. Recognized failed tool calls are excluded. Complex shell commands, other clients and unrecognized records can be missed. This is a subset of upstream collection.
