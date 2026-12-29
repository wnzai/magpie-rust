# Aemeath · 接入与恢复 / Connect and restore

在回环地址启动允许本机调用的 Magpie 网关，将下面的地址和模型换成实际值。静态适配器校验审核过的原包摘要，读取包元数据。原包 JavaScript 仅供审阅。

Start the Magpie gateway on a loopback listener that accepts local requests. Use its actual address and a model visible to Aemeath. The static adapter verifies the reviewed package digest and reads package metadata. Package JavaScript is review-only.

```sh
magpie-rust plugin add @magpie-community/agent-aemeath@0.1.0
magpie-rust agent aemeath preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent aemeath connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent aemeath status
magpie-rust tail -n 10 --json
```

Aemeath 启动时读取 `~/.agents/aemeath.json`，每次接入、切换或断开后都需重启。只写 `models.default` 和 `models.providers.Magpie` 下的 baseUrl、apiKey、driver、userAgent、models。保留同级自定义设置和全局 `api.user_agent`。默认模型为 `Magpie/demo/alpha`，实际请求在 `/agent/aemeath/v1` 使用 `demo/alpha`，用量归属为 `aemeath`，客户端为 Aemeath。

Restart Aemeath after connecting, changing models or disconnecting. It reads strict JSON at `~/.agents/aemeath.json` on startup. The adapter manages `models.default` and five fields in `models.providers.Magpie` (baseUrl, apiKey, driver, userAgent and models). Other provider settings and the global `api.user_agent` survive. The default `Magpie/demo/alpha` routes as `demo/alpha` at `/agent/aemeath/v1`. Usage appears under agent `aemeath` and client Aemeath. Unknown limits are omitted. The preferred supported reasoning effort is medium, followed by high and low.

目录或监听地址变化时，`status` 会报告过期状态。用当前地址和可用模型重新执行 `preview` 和 `connect`。若受管字段有冲突，先将这些字段恢复到接入时的值，再执行断开命令。

When the catalog or active listener changes, status reports a stale binding. Preview and connect again with the current address and an eligible model. If a managed field was edited, restore its connected value before disconnecting.

```sh
magpie-rust agent aemeath disconnect
```

断开恢复接入前的受管字段，并保留其他设置。若配置文件由接入创建且没有其他字段，则删除该文件。

Disconnect restores the original managed fields and preserves unrelated settings. If connect created the configuration and there are no unrelated fields, disconnect removes the file.
