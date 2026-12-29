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
