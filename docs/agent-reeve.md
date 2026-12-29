# Reeve · 接入与恢复 / Connect and restore

先关闭 Reeve，启动允许本机免密请求的回环网关。将示例地址和模型换成实际监听地址和 Reeve 可见的模型。静态适配器会核验原包内容摘要，仅读取包内声明，接入时无需运行 JavaScript。

Close Reeve while editing its file. Start a loopback gateway that accepts local calls without a mandatory caller key. Substitute the actual listener and a model visible to Reeve. The static adapter checks the reviewed package digest and reads its metadata without executing JavaScript.

~~~sh
magpie-rust plugin add @magpie-community/agent-reeve@0.1.0
magpie-rust agent reeve preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent reeve connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent reeve status
~~~

在 `~/.config/reeve/models.json` 中，`defaultModel` 指向选定的模型，`gateway.baseUrl` 指向 `http://127.0.0.1:8787/agent/reeve/v1`。网关移除本地标记 `magpie-reeve`，向上游发送供应商凭据。下一轮对话生效。运行 `magpie-rust tail -n 10 --json` 检查归属，agent 应为 `reeve`，client 应为 `Reeve`。

In `~/.config/reeve/models.json`, Reeve reads the selected `defaultModel` and the OpenAI-compatible gateway on the next turn. The gateway strips the local marker and uses provider credentials. Check the agent and client in the usage log with the command above.

模型逐项写入 `models`。保留 `source: "reeve"` 及其他自建项。自建键或内部 ID 与网关目录冲突时，预览和接入都会停止。先解决重名，再重新接入。目录、价格或端口变化后重复 connect，过期受管项会移除。若受管项被手动修改，先恢复接入时的值再断开。断开会恢复旧默认值、网关字段，并保留后来新增的本地项。

Each catalog ID owns one model entry. Local Reeve entries and other user models survive refresh and removal. Resolve collisions on either the map key or the embedded ID before connecting. Repeat connect after catalog, pricing or listener changes to remove obsolete managed models. If status reports a conflict, restore edited managed fields to their connected values before disconnecting. Disconnect restores the previous default and gateway fields while retaining new local entries.

~~~sh
magpie-rust agent reeve disconnect
~~~
