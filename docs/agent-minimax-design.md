# MiniMax Design · 原版插件接线

适用于提供 `magpie-rust agent minimax-design --help` 的版本。MiniMax Design 在自己的模型菜单中选模型，因此不需要 `--model`。原版有两个包，agent id 都是 `minimax-design`，按本机系统选用：

| 系统 | 安装的包 | Design 的配置文件 |
| --- | --- | --- |
| macOS | `@magpie-community/agent-minimax-design-mac@0.1.0` | `~/Library/Application Support/@hilo/desktop/hub-config.json` |
| Windows | `@magpie-community/agent-minimax-design@0.1.0` | `%APPDATA%\@hilo\desktop\hub-config.json` |

Linux 没有 MiniMax Design，命令会直接说明并且不改任何文件。装错版本时，`preview` 会说明该装哪个包。

**先完全退出 MiniMax Design。** 它运行时会回写 `hub-config.json`。先启动本地 Magpie-Rust 网关，所有命令使用同一实际回环地址：

~~~sh
magpie-rust plugin add @magpie-community/agent-minimax-design-mac@0.1.0   # Windows 用 agent-minimax-design
magpie-rust agent minimax-design preview --listen 127.0.0.1:8787
magpie-rust agent minimax-design connect --listen 127.0.0.1:8787
magpie-rust agent minimax-design status
~~~

然后重新打开 MiniMax Design，在模型菜单的 *Magpie* 下选模型。

## 它改了什么

Rust 适配器先核对已安装包的审阅摘要，然后按原版写入 `config.customModels.user-custom-magpie`。这是一个完整的自定义模型条目：协议为 `openai-compatible`，地址为 `http://<回环地址>/agent/minimax-design/v1`，密钥为原版固定的公开占位值 `magpie-minimax-design`。本地网关不校验这个占位值，也不会把它转发给上游，用量归到 MiniMax Design。模型列表取自本地注册表，与网关 `/v1/models` 返回的行相同，不访问网络。适配器不运行包内 JavaScript，也不会启动 Design。仅支持无需调用方密钥的回环网关。

- **macOS 版**只写 Design 4.0 校验器接受的模型：上下文窗口和输出上限都必须已知，并且输出不超过窗口。超过 50 个模型时，依次写入 `user-custom-magpie-2`、`-3`……。没有可用模型时拒绝接入。
- **Windows 版**按原版写入全部模型，只写一个条目，上限未知时不写对应字段。
- 推理档位只保留 low、medium、high、xhigh、max。

## 刷新模型

模型目录变化后，`status` 会显示 `stale`。检测到唯一运行的本地网关时还会核对端口。请退出 Design，按上面的命令重新执行 `preview` 和 `connect`，再打开 Design。刷新会移除多余的分组，保留你的其他自定义模型。预览中的 `skipped_models` 表示跳过的数量。若模型缺少上限，可先[导入供应商的模型目录](provider-edit.md#model-capabilities)。没有后台同步。

## 断开和安全保证

- 运行 `magpie-rust agent minimax-design disconnect` 断开，断开前同样请先退出 Design。删除插件后仍可断开。
- 断开只移除本次写入的 `user-custom-magpie`、`-2`……条目。条目名单来自恢复记录，不按当前模型数重新推算。Design 中其他自定义模型、默认模型和你后来改过的设置都会保留。未改动的文件逐字节还原，原本没有的文件会被删除。
- 文件里已有同名条目时拒绝接入，不覆盖。
- 托管条目被改过时拒绝断开，原文件保持不变。
- 带注释或尾逗号的文件，以及 `config` 或 `config.customModels` 不是对象的文件，都会被拒绝。
- Windows 上 `APPDATA` 必须位于用户主目录内。接入后 `APPDATA` 改变时，所有操作都会拒绝并提示先恢复原值，不会写到另一处。
- `~/.magpie-rust-minimax-design.restore.json` 保存原文件，可能含其他服务的密钥，请勿分享。

## What changes

MiniMax Design has two original packages, both with the agent id `minimax-design`; the command picks the one for this computer. On macOS install `@magpie-community/agent-minimax-design-mac@0.1.0`; it edits `~/Library/Application Support/@hilo/desktop/hub-config.json`. On Windows install `@magpie-community/agent-minimax-design@0.1.0`; it edits `%APPDATA%\@hilo\desktop\hub-config.json`. Linux has no MiniMax Design, so the command says so and changes nothing. If the other edition is installed, `preview` names the package to install instead.

**Quit MiniMax Design before connecting or disconnecting**, because it rewrites the file while it runs. Reopen it afterwards and pick a model under *Magpie*.

The adapter checks the installed package against its reviewed digest, then writes the original's whole `config.customModels.user-custom-magpie` entry. The entry uses protocol `openai-compatible`, base URL `http://<loopback>/agent/minimax-design/v1` and the original's public placeholder key `magpie-minimax-design`. The local gateway does not check that key and never sends it upstream, and usage is attributed to MiniMax Design. Models come from the local registry, the same rows `/v1/models` serves, without a network request. The adapter never runs the package or starts Design. Only loopback gateways without mandatory caller keys are supported.

- The macOS edition writes only models Design 4.0 accepts: both limits must be known, and output must not exceed the context window. Past 50 models it adds `user-custom-magpie-2`, `-3` and so on. If no model is usable, connect is refused.
- The Windows edition writes every model in a single entry and leaves out limits that are unknown.
- Only the reasoning levels low, medium, high, xhigh and max are kept.

Refresh is manual. When `status` reports `stale`, quit Design, repeat `preview` and `connect` with your current gateway address and reopen Design. Check `skipped_models` for models omitted from the menu. Use [provider update](provider-edit.md#model-capabilities) to supply known limits. A refresh removes obsolete overflow entries and keeps unrelated custom models.

Disconnect removes only the entries this connect wrote. Their names come from the recovery record, not from today's model count. Design's other custom models, its default model and settings changed later are kept. An unchanged file comes back byte for byte, and a file that did not exist is removed. An existing entry with one of these names is refused rather than overwritten. Changed managed entries cause a conflict. Files with comments or trailing commas, or whose `config` or `config.customModels` is not an object, are refused. On Windows, `APPDATA` must lie inside the home folder; if it changes after connect, every action is refused until it is restored, so nothing is written elsewhere. `~/.magpie-rust-minimax-design.restore.json` holds the original file, which may contain other providers' keys, so do not share it.
