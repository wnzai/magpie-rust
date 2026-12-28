# Eta · 原版插件接线

适用于提供 `magpie-rust agent eta --help` 的版本。Eta 在自己的模型选择器中选模型，因此不需要 `--model`。先启动本地 Magpie-Rust 网关，所有命令使用同一实际回环地址。

~~~sh
magpie-rust plugin add @magpie-community/agent-eta@0.1.0
magpie-rust agent eta preview --listen 127.0.0.1:8787
magpie-rust agent eta connect --listen 127.0.0.1:8787
magpie-rust agent eta status
~~~

Rust 适配器先核对已安装包的审阅摘要，再按原版约定写入 `~/.config/eta/magpie.json`：`{"version": 1, "baseUrl": "http://127.0.0.1:8787", "apiKey": "magpie-rust-local-eta"}`。它不运行包内 JavaScript，也不需要 Bun，不会启动 Eta。`baseUrl` 只取回环地址，不含 `/v1`，Eta 先通过 `/api/hello` 确认兼容性，再读取 `/v1/models` 并发送 Chat Completions。仅支持无需调用方密钥的回环网关。需要 Eta 0.1.164 或更新版本。连接后请完全退出 Eta 再重新打开，然后在 Magpie 分组中选择模型。`configured` 只表示文件仍与接线一致，请再发一条消息，并在网关用量中确认。

运行 `magpie-rust agent eta disconnect` 后完全退出并重启 Eta。断开时只恢复这三个键。未改动的文件会逐字节还原，原本没有的文件会被删除。其他字段，包括连接后新增的字段，都会保留。文件中已有 `version`、`baseUrl` 或 `apiKey` 时拒绝连接，不覆盖已有的 Eta 连接；其他已有字段保持不变。若托管值被手改，会拒绝断开，原文件保持不变。注释、重复键或非 JSON 对象的文件会被拒绝写入。`~/.magpie-rust-eta.restore.json` 保存原配置，可能含密钥，请勿分享。删除插件后仍可断开。生成的本地占位值用于将用量归到 Eta，不授予访问权限。配置文件最多 64 KiB。若设置过 `XDG_CONFIG_HOME`，断开后 Eta 可能重新读取该目录下的旧配置。

## What changes

The built-in adapter checks the installed `@magpie-community/agent-eta` 0.1.0 package against its reviewed digest, then writes the original package's three keys in `~/.config/eta/magpie.json`. It never runs the package or starts Eta. Eta checks `/api/hello` before it lists models from `{baseUrl}/v1/models` and sends Chat Completions there. Only loopback gateways without mandatory caller keys are supported. Disconnect restores only those keys, keeps other fields and deletes a newly created file if no user fields remain. Manual changes to a managed key cause a conflict.
