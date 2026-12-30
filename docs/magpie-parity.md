# Magpie provider parity · 与原版 Magpie 的差距清单

Scope: [original provider plugins](https://github.com/magpie-community/plugins/tree/5ecd00641d54a20567df5581b16bea2c19ef336f/packages) on macOS with Bun 1.5.0. Each row includes a check. A dash means the category does not apply.

范围为原版供应商插件。每行附验证依据，横线表示该项不适用。模拟成功仅覆盖本地请求路径。

| Aligned 已对齐 | Partial 部分对齐 | Missing 未做 |
| --- | --- | --- |
| Load unmodified OpenCode entries 原包入口加载 · `plugin host inspect PATH --json` + `plugin host auth-methods --name NAME` | — | — |
| API key loader and per-model URLs 密钥加载与按模型选址 · `provider_host_through_existing_plugin_routes` | — | — |
| — | Sign-in method discovery 登录方式识别 · `anonymous_provider_uses_only_the_declared_loopback_api` | — |
| — | — | Interactive OAuth and renewal 交互登录与续期 · compare Trae’s browser methods with `plugin host serve --help` and [host limits](plugin-provider-host.md) |
| — | — | Local desktop session pairing 桌面会话配对 · Kimi Work’s three OAuth methods in `plugin host auth-methods --name kimi-work` have no pairing command in `plugin host --help` |

## Offline checks · 离线实测

Each run used a fresh HOME, the original package directory, a synthetic key and a Bun preload replacing fetch with a local Chat completion (GET returned 503 for catalog fallback). No real sign-in or billing was tested. Counts are snapshots. OAuth-only plugins received a dummy key to exercise the request path.

每次使用独立临时 HOME，直接信任原包目录。Bun 预加载脚本在进程内模拟上游，GET 返回 503 以测试目录回退，POST 返回模拟聊天结果。仅支持 OAuth 的插件也传入假 Key 以尝试请求。未验证真实账号、扣费或桌面登录。模型数为本次快照。

| Package / 原包 | Provider | Methods / 声明 | Models / 模型数 | POST / 请求 |
| --- | --- | --- | ---: | --- |
| WorkBuddy 0.2.98 | workbuddy | OAuth ×3 + API | 19 | Mock OK / 模拟成功 |
| 豆包工作 Doubao Work 0.1.37 | doubao-work | OAuth | 4 | 504 after 7s / 等待超时 |
| Kimi Work 0.1.24 | kimi-work | OAuth ×3 | 2 | 502 before fetch / 未到模拟上游 |
| Trae 0.2.111 | trae-cn | OAuth ×2 | 6 | Mock OK / 模拟成功，未验证登录 |
| 千问 Qwen Token Plan Cookie 0.4.3 | qwen-token-plan-cookie | API ×2 | 16 | Mock OK / 模拟成功 |

After [review, trust and enable](plugin-provider-host.md), run the following with the registration name and provider ID above. The first command initializes plugin code and lists declarations only. Use a dedicated gateway key and a separate test key as described in the host guide. For offline runs, mock fetch before starting Bun. The normal host can contact external services.

按宿主指南审查、信任并启用后，设置注册名和供应商 ID。第一条命令会初始化插件并列出声明。网关和上游使用不同的测试密钥。离线复测需提前模拟 fetch，正常启动会访问外部服务。

~~~sh
magpie-rust plugin host auth-methods --name "$NAME" --json
magpie-rust plugin host serve --name "$NAME" --provider "$ID" --listen 127.0.0.1:3430 \
  --gateway-key-env MAGPIE_PLUGIN_LOCAL_KEY --api-key-env MAGPIE_PLUGIN_API_KEY
# Second terminal / 另开终端
curl -sS -H "Authorization: Bearer $MAGPIE_PLUGIN_LOCAL_KEY" http://127.0.0.1:3430/v1/models
# MODEL = first qualified data[].id / 使用首个完整模型 ID
curl -sS -H "Authorization: Bearer $MAGPIE_PLUGIN_LOCAL_KEY" -H 'Content-Type: application/json' \
  -d "{\"model\":\"$MODEL\",\"messages\":[{\"role\":\"user\",\"content\":\"ping\"}]}" \
  http://127.0.0.1:3430/v1/chat/completions
~~~
