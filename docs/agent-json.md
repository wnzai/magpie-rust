# Rhino、Type4Me、Open Code Review · JSON 接线

先运行 `magpie-rust agent --help` 确认版本支持这些客户端。先启动本地 Magpie-Rust 网关，再安装原版包。把 `demo/alpha` 换成已配置的模型。所有命令使用同一个实际回环地址。

~~~sh
magpie-rust plugin add @magpie-community/agent-opencodereview@0.1.1
magpie-rust agent opencodereview preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent opencodereview connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent opencodereview status
~~~

如果安装了官方 Open Code Review CLI，运行 `ocr llm test`。它会通过网关向所选模型发起测试请求，可能消耗额度。确认模型名和连接结果。工具调用是单独一项检查，模型没有调用测试工具时不能算这项通过。

使用结束后可以单独撤销。

~~~sh
magpie-rust agent opencodereview disconnect
~~~

另外两个包分别为 `@magpie-community/agent-rhino9-ai@0.3.2` 和 `@magpie-community/agent-type4me@0.1.0`，命令名为 `rhino9-ai` 和 `type4me`。Rust 适配器先核对已安装包的审阅摘要，再改写下表中的设置。它不运行包内 JavaScript，也不需要 Bun。它不会启动 Rhino、Type4Me 或 `ocr`，也不会读取账号。

| 命令 | 文件 | 写入 |
| --- | --- | --- |
| `rhino9-ai` | `~/.config/rhino9-magpie/settings.json` | `model`、`baseUrl`（不带 `/v1`）、`apiKey` |
| `type4me` | `~/Library/Application Support/Type4Me/magpie-agent.json` | `model`、`baseURL`（带 `/v1`）、`apiKey` |
| `opencodereview` | `~/.opencodereview/config.json` | `provider: "magpie"`、`model`、整个 `custom_providers.magpie`（`url`、`protocol: "anthropic"`、`api_key`） |

`apiKey` 和 `api_key` 都是本地占位值 `magpie-rust-local`。仅支持无需调用方密钥的回环网关。Rhino 需要自行安装配套 Magpie-Rhino 插件，面板在每轮开始时读取文件。Type4Me 需要在设置中选择 Magpie (Local Gateway)，每次听写前读取文件。`ocr` 在下一次 `ocr review` 或 `ocr scan` 时读取文件。`configured` 只表示文件仍与接线一致，请再做一次实际请求，并在网关用量中确认。

Open Code Review 需要标准 JSON。包含注释、尾逗号或 BOM 的文件会在预览和连接时被拒绝。Type4Me 不接受注释。命令不会替你清理文件，请备份后按客户端要求处理。

断开时只恢复托管键，保留其他字段。Open Code Review 中其他 `custom_providers` 条目及 `effort` 等设置不受影响。若未改动文件，会逐字节还原。原本没有的文件会被删除。只要托管值有任何改动，包括在 `custom_providers.magpie` 内加注释，断开都会被拒绝，原文件保持不变。请先备份，再手动处理冲突。托管路径中的重复键、非对象顶层、混合换行或无法精确还原的布局会被拒绝写入。用户目录中的 `.magpie-rust-<命令名>.restore.json` 保存原配置，可能含密钥，请勿分享。删除插件后仍可断开。

原版插件在连接期间会整体替换已有的 `custom_providers.magpie`。本适配器同样整体替换，但断开时会恢复原文本，包括格式和注释。

## Verify the connection

Install the exact original package and use the matching agent name in the commands above. Review the preview before connecting. The adapter verifies the installed package digest and applies a fixed Rust mapping. It neither runs plugin code nor launches the client. A loopback gateway that accepts local requests without a caller key is required.

Run `ocr llm test` to check a real request. This may consume model quota. Check the tool round trip separately. For Type4Me, select Magpie (Local Gateway). Rhino 9 requires its companion panel. Status checks the local file only.

Open Code Review requires strict JSON without a BOM. Type4Me rejects comments. Back up the file before resolving any conflict. Keep the private recovery record in your home directory until disconnect. It can contain previous credentials. Disconnect restores the previous provider object and refuses to overwrite manual changes inside the managed values.
