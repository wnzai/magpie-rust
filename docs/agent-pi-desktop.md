# Pi-Desktop · 原版插件接线

适用于提供 `magpie-rust agent pi-desktop-app --help` 的版本。Pi-Desktop 在自己的模型选择器中选模型，因此不需要 `--model`。先启动本地 Magpie-Rust 网关，所有命令使用同一实际回环地址。

~~~sh
magpie-rust plugin add @magpie-community/agent-pi-desktop@0.2.0
magpie-rust agent pi-desktop-app preview --listen 127.0.0.1:8787
magpie-rust agent pi-desktop-app connect --listen 127.0.0.1:8787
magpie-rust agent pi-desktop-app status
~~~

Rust 适配器先核对已安装包的审阅摘要，再按原版约定写入 `~/.config/magpie-pi-desktop/plugin/manifest.json`。这是一个 Pi-Desktop 插件清单（`local.magpie-gateway` 0.2.0），声明服务卡片 *Magpie*、*Magpie 2*……，每张最多 64 个模型，同一厂商的模型尽量放在一起，并带上上下文窗口、输出上限、图片输入和推理档位。模型列表取自本地注册表，与网关 `/v1/models` 返回的行相同，不访问网络。卡片地址为 `http://<回环地址>/agent/pi-desktop-app/v1`，用量归到 Pi-Desktop。它不运行包内 JavaScript，也不需要 Bun，不会启动 Pi-Desktop。仅支持无需调用方密钥的回环网关。

在 Pi-Desktop 中需要手工操作一次。打开扩展 › 更多操作 › 加载本地插件，选用户文件夹下的 `.config/magpie-pi-desktop/plugin`。再到 设置 › AI 服务 › 添加服务 › *Magpie*（以及每张 *Magpie N* 卡片），填密钥 `magpie-pi-desktop-app`。这是原版固定的公开占位值，本地网关不校验它。Pi-Desktop 只在启动时读取模型清单，因此每次接入后请重启 Pi-Desktop，或在扩展页将 *Magpie Gateway* 禁用后再启用。

模型目录或网关端口变化后，重新运行上面的 `preview` 和 `connect` 即可刷新，再重启 Pi-Desktop 或重新启用扩展。如果模型换了卡片，请在原对话中重新选择。没有后台同步。`status` 对比本地目录，检测到唯一的本地网关时还会核对地址。有变化时会显示 `stale`。有多个网关时请显式指定 `--listen`。

运行 `magpie-rust agent pi-desktop-app disconnect` 可断开。断开时只移除原版写入的顶层键。新建的文件若未新增其他字段会被删除，未改动的文件逐字节还原，其他字段（包括接入后新增的）都会保留。文件里已有这些顶层键之一（例如他人的插件清单）时拒绝接入，不覆盖。托管值被手改时拒绝断开，原文件不变。注释、尾逗号或非 JSON 对象的文件会被拒绝。断开后 Pi-Desktop 保留最后读到的卡片，直到重启。要移除它们，请在 Pi-Desktop 扩展页卸载 *Magpie Gateway*。`~/.magpie-rust-pi-desktop-app.restore.json` 保存原文件，请勿分享。删除插件后仍可断开。

## What changes

The built-in adapter checks the installed `@magpie-community/agent-pi-desktop` 0.2.0 package against its reviewed digest, then writes the original package's Pi-Desktop plugin manifest to `~/.config/magpie-pi-desktop/plugin/manifest.json`. The manifest declares provider cards *Magpie*, *Magpie 2*, … with at most 64 models each, keeping a vendor's models together when they fit, plus each model's context window, output limit, image input and thinking levels. The model rows come from the local registry, the same rows `/v1/models` serves, without any network request. Cards point at `http://<loopback>/agent/pi-desktop-app/v1`, so usage is attributed to Pi-Desktop. It never runs the package or starts Pi-Desktop. Only loopback gateways without mandatory caller keys are supported.

In Pi-Desktop, open Extensions › More actions › Load local plugin, choose `.config/magpie-pi-desktop/plugin` in your user folder, then Settings › AI providers › Add provider › *Magpie* (and each *Magpie N* card) with the key `magpie-pi-desktop-app`. That key is the original's fixed public placeholder; the local gateway does not check it. Pi-Desktop reads the model list only when it starts, so restart it after each connect, or disable and enable *Magpie Gateway* under Extensions.

Run `status` to compare the manifest with the local catalog. It also compares the address when a single local gateway is detected. If the result is `stale`, repeat `preview` and `connect` with the intended address and restart Pi-Desktop. Refresh is manual and preserves unrelated fields. A chat whose model moved to another card needs its model picked again.

Disconnect removes only the top-level keys the original writes, deletes a newly created file if no user fields remain, restores an unchanged file byte for byte and keeps every other field, including ones added after connect. A file that already has one of those keys, such as someone else's plugin manifest, is refused rather than overwritten. Manual changes to a managed key cause a conflict. Files with comments, trailing commas or a non-object root are refused. Pi-Desktop keeps the cards it last read until it restarts; uninstall *Magpie Gateway* under Extensions to remove them.
