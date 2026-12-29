# Install a Magpie plugin · 安装 Magpie 插件

[中文](#中文) · [Compatibility](community-compatibility.md) · [MCP clients](mcp-client.md)

Use a build that shows `[PACKAGE]` in `magpie-rust plugin add --help`. On older releases follow the [manual Calc guide](calc-quickstart.md).

## Check before installing · 安装前检查

~~~sh
magpie-rust plugin check @magpie-community/tools-calc @magpie-community/agent-aider ./local-plugin
~~~

Check up to 32 names or explicit paths. Registry names download into temporary storage. Local paths must start with `./`, `../` or an absolute root. No plugin, Bun or installation script runs. Add `--json` for permissions, limitations and reviewed digests. Any blocked or unreadable input gives a nonzero exit code after the remaining checks finish.

| Result | What you can do |
|---|---|
| `adapter` | Install the matching release and preview the built-in adapter. |
| `offline_page` | Export a local page. Its asset and permission checks passed without reading your usage. |
| `bun_entry` / `middleware_entry` | Review imports and test the selected host. A detected entry does not prove the plugin works. |
| `review_only` / `platform_mismatch` / `unsupported_page` | Check the reported reason before installing. |
| `error` | Check the package, version, path or network. |

一次最多检查 32 个插件。包名会联网下载到临时目录，本地目录请写成 `./目录`。检查不运行插件、不授权、不读取用量。内置适配需匹配原版包摘要和平台，页面只验证离线导出条件。发现 Bun 入口后还要验证实际功能。含后台服务的页面、登录和钩子可能仍需原版。用 `--json` 查看每个包的限制。

## From a package name to a working tool

~~~sh
magpie-rust plugin add @magpie-community/tools-calc@0.1.1
~~~

This downloads a package for review. The CLI uses the Magpie community dist index for `@magpie-community/` names and the public npm registry for other names. Omit the version for latest. `plugin install` is an alias. Add `--dry-run` to download and validate without installing, or `--integrity sha512-…` to supply a separate trusted pin. The index and package can come from the same publisher. Matching hashes do not certify the publisher or code.

To run Calc, check `magpie-rust plugin host bun --json`. If Bun is missing, run `magpie-rust plugin host setup-bun` and check again. [Runtime lookup and recovery](plugin-host.md#bun-executable-lookup-and-recovery). Static [page snapshots](plugin-pages.md) need no Bun.

Look at `source.path`, review the files and imports and compare `source.sha256`. Only after review, replace DIGEST with those 64 hexadecimal characters. Use one configuration root for every step.

~~~sh
magpie-rust plugin host trust --name calc --sha256 DIGEST
magpie-rust plugin host enable --name calc
magpie-rust mcp add math --plugin calc --client claude
magpie-rust mcp doctor --probe math --strict
~~~

[Connect the client](mcp-client.md) and ask it to calculate `17.50 * 3 - 2` with the tool. Expect 50.50. Discovery alone never proves execution.

To review your own source, pass an explicit local path, e.g. `plugin add ./package`. This inspects the existing directory in place. Include its path in the trust command. For a package with a separate middleware file use [explicit entry selection](community-compatibility.md). For an upgrade, download the new version and pass its path to [plugin host update](plugin-host.md). Uninstalling a registration leaves the downloaded files for inspection and other registrations.

### Review-only packages

For packages without a Bun entry, `plugin add` (alias `install`), `plugin host unpack` and `plugin host inspect` recognize `magpie.agent` (`.agent.js` or `.agent.mjs`), `magpie.hooks` (`.hooks.js`, `.hooks.mjs`, `.hooks.ts`, `.hooks.mts`) and `magpie.gateway` (`.gateway.js` or `.gateway.mjs`). Each declaration must name a regular file inside the package. Check `source.review_only: true`, `source.review_files` and `source.sha256` (top-level fields on inspect). Review these files offline. The host refuses Bun trust and execution for these packages. Static pages retain their separate `page_only` flow.

## Execution boundaries

Installation verifies the archive and manifest before publishing a new directory. It never runs lifecycle scripts, installs dependencies, grants permissions or starts Bun. Pages, agent runtimes, custom sign-in flows and external dependencies may need the original host. An existing model route still uses `plugin add --gateway URL --model provider/model`.

**Bun plugins run with your OS privileges.** A private copy, temporary home, cleared environment and digest checks do not prevent arbitrary file or network access. Do not run untrusted packages. An embedded page's browser sandbox would not isolate a Bun service.

## 中文

先用 `magpie-rust plugin add --help` 确认当前版本有 `[PACKAGE]` 参数。按上面第一条命令安装原版 Calc。省略版本时选最新，社区包从 Magpie 社区的 dist 发布分支获取，其他包从 npm 获取。可加 `--dry-run` 临时下载并校验，或用 `--integrity` 指定独立可信的 SHA-512。摘要一致不能证明代码可信。

运行 Calc 前先用 `magpie-rust plugin host bun --json` 检查 Bun。找不到时，运行 `magpie-rust plugin host setup-bun`，再检查一次。[静态页面](plugin-pages.md)可以直接导出，无需安装 Bun。

查看 `source.path` 下的文件和依赖。审阅通过后，把第二组命令中的 DIGEST 换成 `source.sha256` 的 64 位十六进制值。使用相同配置目录依次授权、启用、登记和检查，再[接入客户端](mcp-client.md)。让客户端使用计算器计算三件 17.50 元商品减去 2 元优惠，预期 50.50 元。

安装时不运行脚本、不安装依赖、不自动授权。Bun 使用当前用户的系统权限，临时目录和清理环境变量不能阻止文件和网络访问。仅运行可信插件。页面、代理程序、特殊登录流程和需要额外依赖的包可能仍需要原版。传入 `./package` 只检查本地目录，授权时需带路径。更新时先下载新版，再把目录传给 `plugin host update`。注销插件不会删除下载的文件，以免影响其他注册。

无 Bun 入口时，`plugin add`（别名 `install`）、`plugin host unpack` 和 `plugin host inspect` 可审阅 `magpie.agent`（`.agent.js` 或 `.agent.mjs`）、`magpie.hooks`（`.hooks.js`、`.hooks.mjs`、`.hooks.ts`、`.hooks.mts`）和 `magpie.gateway`（`.gateway.js` 或 `.gateway.mjs`）声明的包内普通文件。逐项核对 `source.review_only: true`、`source.review_files` 和 `source.sha256`（inspect 直接返回这些字段）。此类包仅供离线审阅，宿主拒绝 Bun 授权和执行。静态页面仍使用 `page_only` 流程。

[Offline plugin pages · 离线插件页面](plugin-pages.md)

[Connect Aider using the reviewed original package · 使用原版 Aider 插件接线](agent-aider.md)

[Connect the Freefall vision planner · 接入 Freefall 视觉规划器](agent-freefall.md)

[Connect Rhino, Type4Me and Open Code Review · JSON 接线](agent-json.md)

[Connect Bub using the reviewed original package · 使用原版 Bub 插件接线](agent-bub.md)

[Connect Eta using the reviewed original package · 使用原版 Eta 插件接线](agent-eta.md)

[Connect Pi-Desktop using the reviewed original package · 使用原版 Pi-Desktop 插件接线](agent-pi-desktop.md)

[Connect MiniMax Design on macOS or Windows using the reviewed original package · 在 macOS 或 Windows 上使用原版 MiniMax Design 插件接线](agent-minimax-design.md)

[Connect Lorca using the reviewed original package · 使用原版 Lorca 插件接线](agent-lorca.md)

[Connect Kilo Code and Wave using the reviewed original packages · 使用原版 Kilo Code 与 Wave 插件接线](agent-kilo-wave.md)

[ChatCut and OpenFish · 原版插件接线与恢复](agent-chatcut-openfish.md)

[Finch · 接入与恢复](agent-finch.md)

[Aemeath · 接入与恢复](agent-aemeath.md)

[Reeve · 逐项合并模型与恢复默认值](agent-reeve.md)

[PiG and Pine · 同时配置模型目录与启动模型](agent-pair.md)

[FreeHand and Best Agent · 独立连接与配置恢复](agent-freehand-best.md)

[Antigravity CLI and MeowCode · 独立配置、启动与恢复](agent-overlays.md)
[Cowork and Junie · 多文件接入与恢复](agent-catalog.md)

[Deepzora and Reasonix Desktop 1.x · 原生 TOML 配置与撤销](agent-deepzora-reasonix.md)

[UOS AI · SQLite model catalog and rollback · 模型库接入与撤销](agent-uos-ai.md)
