# Magpie provider parity · 与原版 Magpie 的差距清单

Scope: [original provider plugins](https://github.com/magpie-community/plugins/tree/5ecd00641d54a20567df5581b16bea2c19ef336f/packages) on macOS with Bun 1.5.0. Each row includes a check. A dash means the category does not apply.

范围为原版供应商插件。每行附验证依据，横线表示该项不适用。模拟成功仅覆盖本地请求路径。

| Aligned 已对齐 | Partial 部分对齐 | Missing 未做 |
| --- | --- | --- |
| Load unmodified OpenCode entries 原包入口加载 · `plugin host inspect PATH --json` + `plugin host auth-methods --name NAME` | — | — |
| API key loader and per-model URLs 密钥加载与按模型选址 · `provider_host_through_existing_plugin_routes` | — | — |
| — | Sign-in method discovery 登录方式识别 · `anonymous_provider_uses_only_the_declared_loopback_api` | — |
| — | OAuth auto/code, plugin renewal, local logout 自动回调、授权码、插件续期和本地登出 · `plugin_oauth_login_refresh_status_and_logout` | — |
| — | Isolated desktop profiles 独立桌面目录 · `plugin_oauth_login_refresh_status_and_logout` checks profile continuity and removal | — |
| — | — | Interactive account prompts 交互账号选择 · `plugin host login --help` offers only a method index |

## OAuth retest · OAuth 复测

Bun 1.5.0, same package versions as below. Each run used a separate HOME, the host CLI and a synthetic account. A local test adapter injected desktop doubles through the original factories and replaced two browser authorization flows with simulated callbacks. Plugin sources stayed intact. The mock HTTP transport returned synthetic catalogs, Chat JSON or Trae SSE. No vendor account, browser approval, real desktop, billing or live inference was verified.

以下五个原包分别在临时 HOME 中验证，全部经宿主发出聊天请求并收到模拟回复。测试适配器在运行时替换桌面或浏览器授权和上游网络。未验证真实桌面、浏览器授权、计费或真实推理。下方旧表保留为仅传假 Key 的对照。

| Package 原包 | Simulation 模拟范围 | Result 结果 |
| --- | --- | --- |
| Doubao Work | Original auto callback with simulated app selection, sign-in and ask / 原回调 + 模拟应用、登录和提问 | 4 models, 200 · 原请求等待桌面窗口超过 7 秒，模拟窗口就绪后成功 |
| Kimi Work | Original callback with synthetic readSession and model listing / 原回调 + 模拟本地会话和模型 | 1 model, 200 · 原请求缺少 Work 配对和当前账号，模拟配对后成功 |
| WorkBuddy | Simulated browser callback, original loader / 模拟浏览器回调，原加载器 | 19 models, 200 |
| Trae CN | Simulated browser callback, original loader and mock v3 SSE / 模拟浏览器回调和事件流 | 6 models, 200 |
| Qwen Token Plan Cookie | API key control / 密钥对照组 · `plugin host auth-methods --name qwen-token-plan-cookie` | 16 models, 200 · API only / 仅 API |

## Earlier API-key checks · 离线实测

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
