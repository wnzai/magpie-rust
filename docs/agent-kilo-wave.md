# Kilo Code 与 Wave · 原版插件接线

适用于提供 `magpie-rust agent kilo --help` 和 `magpie-rust agent wave --help` 的版本。请先启动本地 Magpie-Rust 网关，所有命令使用同一个实际回环地址，`--model` 取 `magpie-rust models` 列出的模型：

~~~sh
magpie-rust plugin add @magpie-community/agent-kilo@0.1.0
magpie-rust agent kilo preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent kilo connect --model demo/alpha --listen 127.0.0.1:8787

magpie-rust plugin add @magpie-community/agent-wave@0.1.1
magpie-rust agent wave preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent wave connect --model demo/alpha --listen 127.0.0.1:8787
~~~

两个适配器都先核对已安装包的审阅摘要，不运行包内 JavaScript，不启动 Kilo 或 Wave，不访问网络。仅支持无需调用方密钥的回环网关。模型必须在网关给该客户端的模型列表里。

## Kilo Code

按原版约定写 `~/.config/kilo/kilo.jsonc`：

- `provider.magpie`：`name` 为 `magpie`，`npm` 为 `@ai-sdk/openai-compatible`，`options.baseURL` 为 `http://<回环地址>/agent/kilo/v1`（用量归到 Kilo Code），`options.apiKey` 为原版公开占位值 `magpie-kilo`。本地网关不校验它，转发前会去掉。`models` 列出网关给 Kilo 的全部模型，与 `/agent/kilo/v1/models` 相同，成员顺序与原版一致：`name`、`tool_call`，支持图片时加 `attachment` 和 `modalities`，已知上下文时加 `limit`，`variants` 按由弱到强排列，没有档位时为空对象。
- 顶层 `model` 为 `magpie/<模型 id>`。

注释、尾逗号、其他服务、`mcp` 等设置都保留。Kilo 启动时读取设置，接入后请重启 Kilo。项目里的 `.kilo/` 配置优先于全局配置。`KILO_CONFIG`、`KILO_CONFIG_DIR`、`KILO_CONFIG_CONTENT` 或 `XDG_CONFIG_HOME` 已设置时，输出会在 `check_environment` 里列出变量名。`~/.config/kilo/` 下有 `opencode.json` 或 `opencode.jsonc` 时，会在 `check_files` 里列出，因为 Kilo 会在 `kilo.jsonc` 之后读取它们，后读的设置生效。

## Wave

按原版约定在 `~/.config/waveterm/waveai.json` 写入一个完整模式 `magpie`：`display:name`（`Magpie · <模型名>`）、`display:order`、`display:icon`、`ai:model`、`ai:endpoint` 为 `http://<回环地址>/agent/wave/v1/chat/completions`、`ai:apitype` 为 `openai-chat`、`ai:apitoken` 为公开占位值 `magpie-wave`、`ai:capabilities`，以及模型有 medium、high 或 low 档位时的 `ai:thinkinglevel`。

Wave 用 Go 的严格 JSON 解析器读取这个文件，所以带注释、尾逗号或字节序标记的文件会被拒绝。Wave 实时读取 `waveai.json`，在 Wave AI 的模式下拉中选一次 Magpie 即可，也可以运行 `wsh setconfig waveai:defaultmode=magpie`。设置了 `WAVETERM_CONFIG_HOME`、`WAVETERM_HOME` 或 `XDG_CONFIG_HOME` 时会在 `check_environment` 里提示。存在 `~/.waveterm/wave.lock` 时会在 `check_files` 里提示，因为这种情况下 Wave 改用旧目录 `~/.waveterm/config`。

## 刷新、断开和安全保证

- 没有后台同步。模型目录、模型属性或网关端口变化后，`status` 显示 `stale`。模型已不在列表时还会显示 `model_missing`。用同一或新的 `--model` 重新 `connect` 即可原地刷新或切换模型。刷新只改写托管的键。
- `disconnect` 只移除 `provider.magpie` 和 `model`（Kilo），或 `magpie` 模式（Wave）。原本没有的文件会被删除，未改动的文件逐字节还原，其他改动都会保留。删除插件后仍可断开。
- 文件里已有名为 `magpie` 的服务或模式时拒绝接入，不覆盖。
- 托管值被手改时（例如在 Kilo 里选了别的模型，或改了模式里的字段），`status` 显示 `conflict`，断开和刷新都会拒绝，文件保持不变。改回后即可断开。客户端只是重排了格式、数据没变时，不算冲突。
- 输出不会显示配置内容或密钥。`~/.magpie-rust-kilo.restore.json` 和 `~/.magpie-rust-wave.restore.json` 保存原文件，权限为 0600，可能含其他服务的密钥，请勿分享。

## What changes

Install `@magpie-community/agent-kilo@0.1.0` or `@magpie-community/agent-wave@0.1.1`, then run `preview` and `connect` with `--model` (a model from `magpie-rust models`) and the gateway's loopback address. Each adapter checks the installed package against its reviewed digest. It never runs the package, starts the app, or makes a network request. Only loopback gateways without mandatory caller keys are supported, and the model must be in the list the gateway serves that client.

**Kilo Code.** The adapter writes the original's `provider.magpie` and top-level `model` into `~/.config/kilo/kilo.jsonc`. The provider uses `@ai-sdk/openai-compatible` with `options.baseURL` set to `http://<loopback>/agent/kilo/v1`, so usage is attributed to Kilo Code. `options.apiKey` is the original's public placeholder `magpie-kilo`, which the gateway removes before forwarding. `models` lists every model the gateway offers Kilo, in the original's member order. Variants run weakest first and are an empty object when a model has no levels. `model` is `magpie/<id>`. Comments, trailing commas, other providers and `mcp` stay. Restart Kilo after a change. A project's `.kilo/` settings win over the global file. `check_environment` names `KILO_CONFIG`, `KILO_CONFIG_DIR`, `KILO_CONFIG_CONTENT` or `XDG_CONFIG_HOME` if set. `check_files` names `~/.config/kilo/opencode.json(c)` if present, because Kilo reads those after `kilo.jsonc` and their values win.

**Wave.** The adapter writes one whole mode, `magpie`, into `~/.config/waveterm/waveai.json`. The mode has the original's display fields, `ai:model`, `ai:endpoint` at `http://<loopback>/agent/wave/v1/chat/completions`, `ai:apitype` `openai-chat`, the public placeholder token `magpie-wave` and `ai:capabilities`. It also has `ai:thinkinglevel` when the model offers medium, high or low. Wave parses the file with Go's strict JSON reader, so files with comments, trailing commas or a byte order mark are refused. Wave reloads the file live: pick Magpie in Wave AI's mode dropdown, or run `wsh setconfig waveai:defaultmode=magpie`. `check_environment` names `WAVETERM_CONFIG_HOME`, `WAVETERM_HOME` or `XDG_CONFIG_HOME` if set. `check_files` names `~/.waveterm/wave.lock` if present, because Wave then uses the legacy `~/.waveterm/config` folder.

**Refresh and disconnect.** Refresh is manual. When the catalog, a model's details or the port changes, `status` shows `stale`, plus `model_missing` if the model left the list. Run `connect` again, with the same or a new `--model`, to refresh or switch in place. Only the managed keys are rewritten. `disconnect` removes only `provider.magpie` and `model` for Kilo, or the `magpie` mode for Wave. A file that did not exist is deleted, an unchanged file comes back byte for byte, and later edits stay. It also works after the package is removed. An existing provider or mode named `magpie` is refused rather than overwritten. If a managed value was edited by hand, for example by picking another model in Kilo, `status` shows `conflict`, and refresh and disconnect are refused with the file unchanged. Putting the value back allows disconnect. A client rewriting the file with the same data is not a conflict. Output never shows configuration content or keys. The recovery records `~/.magpie-rust-kilo.restore.json` and `~/.magpie-rust-wave.restore.json` hold the original file with mode 0600. They may contain other providers' keys, so do not share them.

### Kilo CLI 7.11.3

首次启动时，Kilo 可能自行补写 `$schema` 和终端权限。请先在 Kilo 中核对权限。断开时会保留客户端新增设置。若需要对照原始文件，请在首次启动 Kilo 前自行留存副本。

On first use, Kilo may add a schema and shell permission settings. Review those settings in Kilo. Disconnect preserves changes made by the client. With an initialized configuration, the CLI completed a streaming request through a loopback test provider and disconnect restored the original file byte for byte. Wave was tested at the configuration and HTTP layers only.
