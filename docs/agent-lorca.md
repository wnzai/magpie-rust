# Lorca · 原版插件接线

适用于提供 `magpie-rust agent lorca --help` 的版本。Lorca 会向服务查询可用模型，并在自己的界面中选择，因此不需要 `--model`。请先启动本地 Magpie-Rust 网关，所有命令使用同一个实际回环地址：

~~~sh
magpie-rust plugin add @magpie-community/agent-lorca@0.1.0
magpie-rust agent lorca preview --listen 127.0.0.1:8787
magpie-rust agent lorca connect --listen 127.0.0.1:8787
magpie-rust agent lorca status
~~~

Lorca 只在本地服务启动时读取一次 `~/.lorca/credentials.json`。接入后请**彻底退出 Lorca 再重新打开**，然后在 *Magpie* 下选模型。

## 它改了什么

Rust 适配器先核对已安装包的审阅摘要，然后按原版约定，在 `~/.lorca/credentials.json` 的 `custom` 下写入 `custom:magpie` 自定义服务：

- `name` 为 `Magpie`，`api` 为 `chat-completions`。
- `base_url` 为 `http://<回环地址>/agent/lorca/v1`，用量归到 Lorca。
- `api_key` 为原版固定的公开占位值 `magpie-lorca`。本地网关不校验它，转发前也会去掉，不会发给上游。
- `models` 列出本地注册表中的模型，与网关 `/v1/models` 返回的相同，不访问网络。每个模型带上 `context_window`、`max_output`、`images` 和 `levels`。档位只保留 Lorca 认识的 off、minimal、low、medium、high、xhigh、max，Magpie 的 `none` 写成 `off`。目录为空时也保留空数组 `models: []`，因为缺少这个键时 Lorca 会丢弃全部自定义服务。
- `created_at` 记录首次接入的时间，刷新时保持不变。

适配器不运行包内 JavaScript，不启动 Lorca，也不改 `~/.lorca/mcp.json`。仅支持无需调用方密钥的回环网关。

## 刷新模型

没有后台同步。模型目录或网关端口变化后，`status` 显示 `stale`。重新运行 `preview` 和 `connect` 即可原地刷新，然后重启 Lorca。刷新只改写 Magpie-Rust 管理的六个字段。你后来加在 `custom:magpie` 里的其他字段、其他服务和 Lorca 设置都会保留。Lorca 把选中的默认模型移到列表首位，不算冲突。

## 断开和安全保证

- 运行 `magpie-rust agent lorca disconnect` 后重启 Lorca。删除插件后仍可断开。
- 断开只移除这六个字段。原本没有的文件会被删除，未改动的文件逐字节还原，其他服务和后来的改动都会保留。
- 文件里已有 `custom:magpie`（例如你自己建的同名服务）时，拒绝接入，不覆盖。
- 托管字段被手改（例如改了密钥或某个模型）时，`status` 显示 `conflict`，断开和刷新都会拒绝，原文件保持不变。
- 带注释、尾逗号或重复键的文件，以及 `custom` 不是对象的文件，都会被拒绝写入。`~/.lorca` 为链接时也拒绝。
- 输出不会显示配置内容或密钥。`~/.magpie-rust-lorca.restore.json` 保存原文件，权限为 0600，可能含其他服务的密钥，请勿分享。

## What changes

Install `@magpie-community/agent-lorca@0.1.0`, then run `preview` and `connect` with the gateway's loopback address. Lorca picks its model in its own UI, so no `--model` is needed. Lorca reads `~/.lorca/credentials.json` once, when its local service starts, so **fully quit and reopen Lorca** after connecting, then pick a model under *Magpie*.

The adapter checks the installed package against its reviewed digest, then writes the original's `custom."custom:magpie"` provider:

- `name` is `Magpie` and `api` is `chat-completions`.
- `base_url` is `http://<loopback>/agent/lorca/v1`, so usage is attributed to Lorca.
- `api_key` is the original's public placeholder `magpie-lorca`. The local gateway does not check it and removes it before forwarding, so it never reaches the provider.
- `models` lists the local registry's models, the same rows `/v1/models` serves, without a network request. Each model carries `context_window`, `max_output`, `images` and `levels`. Only the levels Lorca knows are kept (off, minimal, low, medium, high, xhigh, max), and Magpie's `none` becomes `off`. An empty catalog still writes `models: []`, because Lorca drops every custom provider when that key is missing.
- `created_at` records the first connect and stays the same on refresh.

The adapter never runs the package, starts Lorca, or touches `~/.lorca/mcp.json`. Only loopback gateways without mandatory caller keys are supported.

Refresh is manual. When the catalog or port changes, `status` shows `stale`; run `preview` and `connect` again to refresh in place, then restart Lorca. A refresh rewrites only the six managed members. Members you add to `custom:magpie` later, other providers and Lorca's settings are kept. Lorca moving the chosen default model to the front of the list is not a conflict.

Run `magpie-rust agent lorca disconnect`, then restart Lorca. Disconnect works after the package is removed. It removes only the six members: a file that did not exist is deleted, an unchanged file comes back byte for byte, and other providers and later edits stay. An existing `custom:magpie` provider, such as one you created yourself, is refused rather than overwritten. If a managed member was edited by hand, such as the key or a model, `status` shows `conflict`, and disconnect and refresh are refused with the file unchanged. Files with comments, trailing commas or duplicate keys, or whose `custom` is not an object, are refused, as is a linked `~/.lorca`. Output never shows configuration content or keys. `~/.magpie-rust-lorca.restore.json` holds the original file with mode 0600 and may contain other providers' keys, so do not share it.
