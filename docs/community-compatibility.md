# Community plugin compatibility · 社区插件兼容性

[中文操作步骤](#中文操作步骤) · [Tool setup](plugin-host.md) · [First Calc connection](calc-quickstart.md)

## Pick the entry first

Use a trusted local package, review its imports, and keep one home directory throughout. Bun runs as your OS user. Neither the manifest report nor the skills grant sandboxes plugin code.

~~~sh
magpie-rust plugin host inspect ./package --json
~~~

The host checks `exports["./server"]`, `main`, `exports["."]`, root `exports`, then index files. It trims surrounding whitespace in these manifest paths and understands string, `import` and `default` targets. If an older release picked a fallback entry, review the newly selected file and digest before trusting it again. For a command-only MCP package, review its command separately and use `magpie-rust mcp add`.

Read the selected entry, declared capabilities, permissions and limitations. A listed host is a possible way to load that file. Only a live call verifies behavior. For packages with a separate page or server, select the middleware explicitly on **both** inspection and approval. Review the new digest before continuing.

~~~sh
magpie-rust plugin host inspect ./package --middleware-entry --json
magpie-rust plugin host trust --name filter ./package --middleware-entry --sha256 REVIEWED_DIGEST
magpie-rust plugin host enable --name filter
~~~

Updates keep that entry selection. Changes anywhere in the package require a fresh review. Choosing a middleware entry does not enable page, account or provider hooks.

## Give one plugin a read-only library

Use a dedicated registration of an audited package declaring `skills:read`, such as community tools-skills. Put only material you intend to share under `./library/<name>/SKILL.md`. Trust the default tool entry as `library` first.

~~~sh
magpie-rust plugin host skills import --name library ./library
magpie-rust plugin host skills sync --name library
magpie-rust plugin host skills publish --name library --clients claude,codex
magpie-rust plugin host skills show --name library
magpie-rust plugin host enable --name library
magpie-rust mcp add handbook --plugin library --client claude
magpie-rust mcp doctor --probe handbook --strict
~~~

Connect the [chosen client](mcp-client.md). Ask it to search with `source=library` and read the returned `library:<name>`. The upstream tool's default search also queries online sources. A snapshot belongs to the registration, so **every client with access to that registration** can use it. The import records its source directory, and `skills sync` refreshes it after local edits while preserving the previous snapshot if the source cannot be read. `skills publish` writes the snapshot into isolated `~/.claude/skills` and `~/.codex/skills` folders. It updates files previously marked by Magpie-Rust and refuses an unmarked local edit. Limits are 256 skills, 1 MiB per file and 4 MiB overall including snapshot overhead.

~~~sh
magpie-rust plugin host skills revoke --name library
~~~

Revoking invalidates existing plugin sessions. It cannot take back text already sent to a client. An update, rollback or fresh trust clears the grant. Before downgrading, revoke grants, clear tool settings and unregister entries created with `--middleware-entry` using the newer CLI. Older versions reject unknown registry fields.

## Allow extra Chat fields

Add only needed flags to the [direct non-streaming Chat request hook](plugin-host.md#gateway-middleware). Repeat `--middleware-scope` to combine scopes. Without them, the plugin sees the original text-only projection.

| Flag | Purpose | Tested example |
| --- | --- | --- |
| `--middleware-scope tools` | Expose tool definitions for schema fixes. The hook cannot add or rename tools. | required-array |
| `--middleware-scope params` | Allow a limited set of generation parameters such as temperature or service tier. | param-override, service-tier |
| `--middleware-scope model-context` | Match the requested model without rewriting it. | system-prompt |

These options do not add provider selection, arbitrary structured conversations, or streaming request hooks. Tool definitions and model names may contain private information.

## 中文操作步骤

1. 先运行本页第一条检查命令，核对包入口、权限声明与限制。能找到文件不代表功能已跑通。Bun 使用当前用户的系统权限，只运行审阅过的代码。
2. 同一个包有页面和中间件时，按上面第二组命令在检查和信任两步都加 `--middleware-entry`，填入这次检查得到的摘要。更新时保留选择。页面服务、账号和路由钩子不会自动启用。
3. 使用社区 tools-skills 时，按普通工具入口信任为 `library`，把允许分享的材料放在 `./library/<名称>/SKILL.md`。按上面技能库命令导入、查看、启用并接入客户端。搜索指定 `source=library`，默认搜索也会查询线上。导入的是静态副本，改动原文件后需重新导入。最多 256 项，单文件 1 MiB，含快照开销共 4 MiB。
4. 同一注册下的客户端都能读取已授权的技能。不同团队请分开注册。使用 `skills revoke` 撤销并重新连接，已发给客户端的文字无法收回。更新、回退和重新信任会清除授权。降级前用新版撤销授权、清除工具配置并注销显式选择中间件入口的注册，以免旧版无法读取。
5. 非流式直连 Chat 请求可按需重复添加上表参数。`tools` 允许修正工具定义，`params` 允许修改部分生成参数，`model-context` 允许读取模型名。工具定义和模型名可能包含私密信息。仍不支持任意结构化消息、多供应商选择或流式请求钩子。
