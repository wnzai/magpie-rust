# Kimi Work role budgets · 主副模型预算

Use two Chat Completions base URLs when a client or bridge can choose a role. Both roles can point at the same model. The gateway applies the selected role’s settings before generation. This opt-in feature does not install or control Kimi Desktop, change login settings or select a role for a task.

客户端或桥接程序能分角色指定 Chat Completions 地址时，可以让主副角色使用同一个模型，分别限制输入长度。网关在生成前执行检查。此功能不操作 Kimi 桌面、不修改登录设置，也不替客户端分配任务。

## Quick start · 使用示例

Choose a visible provider/model from your registry. Replace both occurrences of demo/alpha. The example requires a model advertising a context window of at least 8192 and the low reasoning level. Inspect the role’s model list before adding optional settings.

从模型目录选择可用模型，替换示例中两处 demo/alpha。示例要求模型声明至少 8192 的上下文窗口并支持 low 推理档位。可以先仅填写 model，查询目录后再添加可选设置。

```sh
MAGPIE_RUST_KIMI_ROLES='{"primary":{"model":"demo/alpha","contextTokens":8192,"reasoningEffort":"low"},"secondary":{"model":"demo/alpha","contextTokens":2048}}' \
  magpie-rust serve --listen 127.0.0.1:8787
```

| Role · 角色 | Base URL · 接入地址 |
|---|---|
| Primary · 主 | http://127.0.0.1:8787/agent/kimi-primary/v1 |
| Secondary · 副 | http://127.0.0.1:8787/agent/kimi-secondary/v1 |

```sh
curl http://127.0.0.1:8787/agent/kimi-primary/v1/models
curl http://127.0.0.1:8787/agent/kimi-primary/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"demo/alpha","messages":[{"role":"user","content":"Hello"}]}'
```

The second request generates a real response and may incur costs. Supply your normal gateway authorization if required. Restart after editing the environment. Changes to published model capabilities apply when the registry reloads.

第二个请求会实际调用模型，可能产生费用。网关要求鉴权时需照常提供授权。修改环境变量后重启网关，模型能力在目录重新加载后更新。

- Only the two Chat endpoints enforce this policy. Role URLs are selectable by clients and do not restrict access to other routes. Keep normal caller permissions and spending limits in place.
- The model must match the binding. Omit secondary to disable it. The role replaces incoming reasoning settings. Omit reasoningEffort to use the provider default.
- Omit contextTokens to skip counting. When enabled, the gateway estimates UTF-8 bytes divided by four, rounded down, including supported tools. This is an approximate input budget. No output limit or history trimming is applied. Over-budget or uncountable requests, including images, stop locally.

- 规则只作用于上表两个地址下的 Chat 请求。客户端能自行选地址，其他路径仍按既有规则处理。请保留调用权限和费用限制。
- 请求模型须与绑定一致。省略 secondary 可关闭副角色。角色设置取代请求中的推理选项，省略 reasoningEffort 时使用服务商默认值。
- 省略 contextTokens 跳过计数。启用后按文本和支持的工具内容的 UTF-8 字节数除以四向下取整，结果是估算值。超限或无法计数时在本地停止，包括图片输入。不限制输出，不截断历史。

## Agent tool calls · 子任务分配

An external bridge can use the following two local JSON filters. Give the gateway and both commands the same exported MAGPIE_RUST_KIMI_ROLES value. Use a visible model in place of demo/alpha.

桥接程序可以用下面两个本地命令处理 JSON。网关和两个命令需要相同的 MAGPIE_RUST_KIMI_ROLES 设置。请用目录中实际可见的模型替换 demo/alpha。

```sh
export MAGPIE_RUST_KIMI_ROLES='{"primary":{"model":"demo/alpha"},"secondary":{"model":"demo/alpha"}}'
magpie-rust agent kimi-work prepare < chat-request.json
printf '%s\n' '{"role":"assistant","tool_calls":[{"id":"job1","type":"function","function":{"name":"Agent","arguments":"{\"prompt\":\"Summarize\",\"description\":\"Notes\"}"}}]}' | magpie-rust agent kimi-work route
```

- Before generation, send a Chat request object through prepare. It adds an optional model selector only to Agent definitions requiring string prompt and description. Without a secondary binding both commands leave routing to the host.
- After generation, give route one complete assistant message, e.g. choices[0].message. For streaming responses, pipe the full Chat SSE body into `magpie-rust agent kimi-work route --sse`. Match routes by id. An explicit primary or secondary overrides subagent_type. With neither field, a fresh task uses secondary.
- For each new worker, use the returned path on your own trusted gateway and model in a new Chat request. The bridge owns task execution. For native and existing, keep the client's own handler and binding. Leave unlisted calls untouched. Store the original message in history and pair each tool result with its original tool_call_id.
- Both filters read at most 8 MiB. They do not start agents or contact a service. Output can contain prompt text. Keep it local.

生成前用 prepare 处理 Chat 请求，仅为同时要求字符串 prompt 和 description 的 Agent 工具增加可选模型。未设置副模型时不会改写工具或分配角色。

生成后将完整的 assistant 消息传给 route。流式返回时将完整 Chat SSE 响应体传给 `magpie-rust agent kimi-work route --sse`。按 id 匹配任务。显式指定主副角色会替代原类型，两者都不指定时新任务走副模型。桥接程序用返回的 path 和 model 向自己的网关发起新请求。native 由原客户端处理，existing 保留恢复或分叉前的绑定，未列出的调用保持原样。历史记录保留原消息和原工具编号。

两个命令最多读取 8 MiB，均不会启动任务或联网，输出可能含提示词。这里验证的是网关与桥接程序之间的调用流程，未接管桌面应用。

### Chat SSE / 流式输入

Within the 8 MiB stdin limit, use one choice (index 0). The CLI joins function names and JSON arguments by tool index and returns the same routes as JSON after `finish_reason: "tool_calls"` and `data: [DONE]`. Text-only responses ending in `stop` and `[DONE]` yield empty routes. Errors, truncation, multiple choices and duplicate call IDs fail with empty stdout. The CLI never runs tools.

标准输入上限为 8 MiB，仅接受一个编号为 0 的候选。命令按工具索引拼接函数名和 JSON 参数，收到 `finish_reason: "tool_calls"` 和 `data: [DONE]` 后输出与 JSON 模式一致的路由。纯文本以 `stop` 和 `[DONE]` 结束时返回空路由。错误、截断、多个候选或重复调用 ID 会导致命令失败，标准输出为空。命令不会执行工具。

```sh
magpie-rust agent kimi-work route --sse < chat-response.sse
```

Use the same role settings as for JSON input. Feed the response body without HTTP headers. The command waits for EOF and rejects conflicting response IDs. If the stream breaks, discard the partial input. Never append a retry to a previous response.

沿用 JSON 模式的角色配置。只传响应体，去掉 HTTP 头。命令等到输入结束才输出。不同回复编号不能混用。断流时请丢弃不完整的输入，重新取得完整响应。
