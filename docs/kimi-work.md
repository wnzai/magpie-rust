# Kimi Work role budgets · 主副模型预算

Use two Chat Completions base URLs when a client or bridge can choose a role. Both roles can point at the same model. The gateway applies the selected role’s settings before generation. This opt-in feature does not install or control Kimi Desktop, change login settings or select a role for a task.

客户端或桥接程序能分角色指定 Chat Completions 地址时，可以让主副角色使用同一个模型，分别限制输入长度。网关在生成前执行检查。此功能不操作 Kimi 桌面、不修改登录设置，也不替客户端分配任务。

## Desktop community package · 桌面社区包

`@magpie-community/agent-kimi-desktop@0.1.8` also declares an agent, a settings page and a host module. The package is distinct from the gateway role endpoints and JSON filters described on this page. A package check on magpie-rust 0.14.14 reports `bun_entry` (`./index.mjs`), with `page_service` among its unsupported declarations. There is currently no native desktop connect/disconnect adapter or independently authorized settings service for this release.

The package's README documents installing with `magpie plugin add @magpie-community/agent-kimi-desktop`, selecting Kimi and a model on the original Magpie's Agents page, and using that same page to disconnect. The original Magpie revisions [15e3dc5b](https://github.com/yetone/magpie/tree/15e3dc5b4d9dcdca46f73bcb8a3c8a7ba7d1f873) and [4b1d81b](https://github.com/yetone/magpie/tree/4b1d81bd85e183ebbebe097a52c92f1b849547af) both use the package-level enabled state for agent discovery and host loading. See `internal/agentplug/agentplug.go` (List), `internal/agent/plugged.go` (wiring and restoration), and `internal/plugin/{agent,host,store}.go` (entry selection, host options, installation and SetOff). The agent declaration supplies the enabled flag, gateway URL and gateway key, with the chosen model written by the original agent manager, to the connection document. The default host export starts KimiAdapter, then attempts to start its settings HTTP server. A settings-port error can leave the adapter running. The original host's headless page option substitutes a free port rather than disabling the module.

The connection document alone is insufficient to connect Kimi Work. The adapter owns a loopback inference relay, Kimi's runner control calls, primary selection and model catalog synchronization, secondary runtime configuration and role-plugin registration, and coordinated restoration. The settings service reads and changes that same adapter state. A native implementation could give these capabilities independent permissions by:

- Pinning the unchanged, verified package tree to a dedicated native adapter identity, including the declared agent and main entry. Keep current archive validation and Bun approvals independent of that identity.
- Providing explicit preview, connect, status and disconnect commands for the adapter, backed by a native relay and owned-state journal. Connection must reconcile both files and runner acknowledgements. Disconnect must restore only owned values and retain pending recovery across restarts if the runner is busy or unavailable.
- Offering a separate, opt-in loopback settings service with read and mutation authorization. Revoking the page permission closes that listener while leaving the relay running. Revoking the adapter permission disables reconnection, closes the relay only after safe restoration and prevents the page from reconnecting it.
- Testing both permissions and their revocation order against synthetic Kimi JSON, runtime TOML, role registration and control RPC fixtures, with a loopback upstream. Test stale ownership, concurrent edits, failed reload acknowledgements, interrupted restoration and mutated package bytes.

These are implementation requirements for a native adapter. A package digest or a successful gateway role test is not evidence that the desktop connection and restoration work.

社区包 `@magpie-community/agent-kimi-desktop@0.1.8` 同时声明 Agent、设置页面和宿主模块。当前 Rust 检查结果为 `bun_entry`，入口是 `./index.mjs`，设置页面服务尚未支持。原版两个 revision 均用包级启停管理 Agent 发现和宿主加载。Agent 声明仅写连接意图，真正建立连接、同步模型和恢复配置依赖宿主中的 KimiAdapter。设置服务启动失败时适配器仍可运行，但关闭页面和撤销桌面接线目前没有独立的原生授权接口。

后续原生实现需保持原包整树校验和现有 Bun 授权边界，先实现经显式授权的运行时桥接、逐项恢复及重试，再将设置页面作为独立可撤销的回环服务。当前本文描述的主副角色路径和工具过滤器可供外部桥接程序使用。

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
