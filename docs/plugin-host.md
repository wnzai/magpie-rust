# Local Bun tool plugins

The optional host exposes a single local OpenCode plugin over MCP stdio. It needs a separately installed Bun on an absolute PATH entry. No plugin starts when the gateway starts. The original Magpie inventory and loopback routes remain available under [plugin bridge](plugin-bridge.md).

**Trust the whole package before using it.** Bun runs with your OS privileges. The host clears the inherited environment, sets a temporary home and working directory, and disables automatic package installation and dotenv loading. These measures do not sandbox code. A plugin can access your files, network and subprocesses. Its descendants can outlive it. Review the source, imports and dependencies, and give the resulting MCP server only to callers you trust.

## Review a local npm tarball

Use a local archive and the exact SHA-512 integrity value from a trusted release record. Choose a fresh directory inside an existing parent you control. For the calc release below, substitute your paths and the full integrity string.

~~~sh
magpie-rust plugin host unpack ./tools-calc-0.1.0.tgz --integrity 'sha512-9qTkmGQcckIfnQSXMxAJsL7L2hvBCJ+eBhMCrOqKnR88EPSS8QiiRgCJJAABX78jSnlAXFsbnjXre+vILz5B0w==' --dir /absolute/path/to/calc --json
~~~

Unpack verifies the compressed bytes before reading the archive. It strips the npm `package/` prefix and checks the staged source with the same rules as inspect. It publishes the complete directory in one move that refuses to replace an existing target. A failed unpack cleans up its staging directory. Keep the parent under your control throughout the operation. A forced process termination can leave a temporary directory there.

The command accepts one gzip stream with regular files and directories, a package.json with a name and version, and a supported entry. It rejects links, special files, duplicate paths, traversal, PAX and GNU extension records. Limits are 64 MiB compressed, 80 MiB of tar data, 64 MiB of files, 8192 tree entries including implicit directories and the root, and 32 levels. Archive permissions and ownership are discarded.

The report lists files, total bytes and manifest fields to review. Its `source` matches the inspect result. Integrity verifies the archive against your chosen value. Review every file and import, including bundled dependencies, before deciding whether to run the code. Unpack runs no scripts, installs no dependencies and writes no registration. After review, run inspect and compare the entry and SHA-256 to the report. To update an existing registration, use a fresh directory and follow the version switch instructions below.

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

Strings, output strings, text content arrays and JSON results become MCP text. Calls have a temporary directory, worktree, abort signal and empty identity strings. There is no shared JS session, agent client API, skills library, media attachment conversion or per-agent policy. The host does not run gateway middleware, request/response or sign-in hooks, routing strategies, usage hooks, account login, refresh or credential migration.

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

For the local regression suite, run cargo test --locked --test plugin_host --test mcp. Set MAGPIE_TEST_BUN to the absolute path of a trusted Bun binary to include process execution, timeout, failure recovery, stdout isolation and same-binary routing. The tests do not install dependencies.

For cancellation coverage, run python3 tests/plugin_queue.py target/debug/magpie-rust /absolute/path/to/bun after building. The loopback fixture checks the execution marker directly and through the router.

The upstream reference is [host.js](https://github.com/yetone/magpie/blob/00a6e1dc651544fe0f7297556e5372739c2d473c/internal/plugin/host.js) and [plugin tools](https://github.com/yetone/magpie/blob/00a6e1dc651544fe0f7297556e5372739c2d473c/docs/subsystems/plugin-tools.md).
