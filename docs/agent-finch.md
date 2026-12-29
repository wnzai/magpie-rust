# Finch · 接入与恢复 / Connect and restore

在回环地址启动允许本机调用的 Magpie 网关，将下面的地址和模型换成实际值。静态适配器校验审核过的原包摘要，读取包元数据。原包 JavaScript 仅供审阅。

Start the Magpie gateway on a loopback listener that accepts local requests. Use its actual address and a model visible to Finch. The static adapter verifies the reviewed package digest and reads package metadata. Package JavaScript is review-only.

```sh
magpie-rust plugin add @magpie-community/agent-finch@0.1.3
magpie-rust agent finch preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent finch connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent finch status
magpie-rust tail -n 10 --json
```

Finch 1.8.1 及以后版本监视 `~/.finch/config/integrations/magpie.json`，文件变更后自动同步。仅列出上下文窗口已知的模型。1.8.3 起支持逐模型思考强度。请求使用完整模型 ID 和 `/agent/finch/v1`，用量归属为 `finch`，客户端为 Finch。

Finch 1.8.1 and later watch `~/.finch/config/integrations/magpie.json` and import changes automatically. The integration lists only models with known context windows. Finch 1.8.3 and later expose per-model thinking levels. Requests use the full model ID at `/agent/finch/v1`, with usage attributed to agent `finch` and client Finch.

目录或监听地址变化时，`status` 会报告过期状态。用当前地址和可用模型重新执行 `preview` 和 `connect`。若受管字段有冲突，先将这些字段恢复到接入时的值，再执行断开命令。

When the catalog or active listener changes, status reports a stale binding. Preview and connect again with the current address and an eligible model. If a managed field was edited, restore its connected value before disconnecting.

```sh
magpie-rust agent finch disconnect
```

断开恢复接入前的受管字段，并保留其他设置。若配置文件由接入创建且没有其他字段，则删除该文件。

Disconnect restores the original managed fields and preserves unrelated settings. If connect created the configuration and there are no unrelated fields, disconnect removes the file.
