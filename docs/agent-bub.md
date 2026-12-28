# Bub · 原版插件接线

适用于提供 `magpie-rust agent bub --help` 的版本。需要 Bub 0.5.1 或更新版本，已用官方 0.5.1 和 0.6.3 验证。先启动本地 Magpie-Rust 网关，把 `demo/alpha` 换成已配置的模型，所有命令使用同一实际回环地址。

~~~sh
magpie-rust plugin add @magpie-community/agent-bub@0.1.0
magpie-rust agent bub preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent bub connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent bub status
~~~

Rust 适配器先核对已安装包的审阅摘要，再改写 `~/.bub/config.yml`，不运行包内 JavaScript，也不需要 Bun 或启动 Bub。写入内容如下，其他 provider、`fallback_models`、注释和设置保持不变。

~~~yaml
model: "magpie:demo/alpha"
providers:
  magpie:
    type: openai
    api_base: "http://127.0.0.1:8787/agent/bub/v1"
    api_key: "magpie-rust-local"
~~~

`type: openai` 适用于 Bub 0.5 与 0.6。Bub 0.6 会改用 Responses API，请确认上游支持或由网关转换。`/agent/bub/v1` 让网关用量记为 bub。仅支持无需调用方密钥的回环网关。连接后重启 `bub gateway` 并新开 `bub chat` 会话。`configured` 只表示文件仍与接线一致，可运行 `bub run "Reply with OK"` 并在网关用量中确认。该操作会请求你的模型，可能计费。

请同时检查项目的 `.env`。Bub 优先读取 `BUB_*` 环境变量。预览和连接只会列出已设置的变量名，不显示值。四个命令都检查 `BUB_HOME`。未设置时使用默认目录，显式为空或路径不是 `<home>/.bub` 时会拒绝，以免改错文件；如有需要，可去掉该变量，或用 `--home` 指向它的上级目录。已有名为 `magpie` 的 provider、`providers` 为非空内联对象或列表，以及制表符、重复键、多文档等不支持的 YAML 都会被拒绝写入。

要恢复配置，运行以下命令。

~~~sh
magpie-rust agent bub disconnect
~~~

断开时只移除 `providers.magpie` 并恢复 `model`。未改动的文件会逐字节还原，原本没有的文件会被删除。托管内容被手改时会拒绝断开，请先备份再处理冲突。原文件为 `providers: {}` 时会保留行尾注释。如果后来添加了其他供应商，断开后会保留这些供应商和块结构。`~/.magpie-rust-bub.restore.json` 保存原配置，可能含密钥，请勿分享。删除插件后仍可断开。

## Compatibility

Use the reviewed package above with a loopback gateway that requires no client key. Preview is read-only. Connect edits the default Bub config without executing plugin code. Check project environment overrides before testing. The original plugin’s OpenAI mapping works with Bub 0.5.1 (Chat Completions) and 0.6.3 (Responses). The adapter leaves fallback models alone. It does not enable the newer native Magpie session and cache features. Disconnect preserves unrelated edits and stops on conflicts. Keep the recovery file private.
