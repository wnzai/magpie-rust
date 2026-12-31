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

## v0.14.13 macOS arm64 · Published CLI simulation · 正式包模拟复验

The public CLI archive matched the release SHA-256. We passed its extracted binary (tag `c6545ea`) to [the driver](../scripts/original-oauth/run.py) from `9a8d606`. The driver, [package selection](../scripts/e2e-original-oauth.sh) and host code match the tag. All 37 checks passed using the pinned packages above, isolated homes, the default method, simulated authorization and loopback responses. See [local host commands](plugin-provider-host.md#local-oauth--本地登录).

公开包 SHA-256 与发布元数据一致。将解包后的正式 CLI（标签提交 `c6545ea`）传给 `9a8d606` 的[测试驱动](../scripts/original-oauth/run.py)。驱动、[选包脚本](../scripts/e2e-original-oauth.sh)和宿主代码与发布标签一致。使用上方固定提交的原包、隔离 HOME、默认登录方法、模拟授权和回环响应，37 项检查通过。操作见[本机宿主](plugin-provider-host.md#local-oauth--本地登录)。

| Original package 原包 | Simulated authorization 模拟授权 | Models 模型数 | Refresh 续期 |
| --- | --- | ---: | --- |
| `doubao-work` 0.1.37 | Desktop window / 桌面窗口 | 4 | No expiry, skipped / 无过期时间，未触发 |
| `kimi-work` 0.1.24 | Desktop session and account pairing / 桌面会话与账号配对 | 1 | No expiry, skipped / 无过期时间，未触发 |
| `workbuddy` 0.2.98 | Browser callback / 浏览器回调 | 19 | Saved renewal, then 401 on rejection with a login hint / 续期落盘，再次过期后拒绝续期返回 401 并提示重新登录 |

All three passed simulated login, status, model discovery, Chat JSON/SSE and local logout with profile removal. Only WorkBuddy exercised refresh. We did not test vendor accounts, browser approval, manual codes, desktop apps, live inference, billing, remote revocation or other platforms.

三包均通过模拟登录、状态查询、模型发现、普通及流式聊天、本地登出和会话目录清理。仅 WorkBuddy 验证了续期。未验证真实供应商账号、浏览器授权、手工授权码、桌面应用、线上推理、计费、远程撤销或其他平台。

## Historical API-key baseline and OAuth branch · 历史假 Key 与授权分支对照

The following table compares a synthetic key on `68fe333` (`MAGPIE_BASELINE=1`) with the OAuth branch in #200. The 502 and 504 responses apply only to these fixtures. The script builds from the checkout by default. Set `MAGPIE_BIN` to the absolute path of a verified CLI to test that binary instead.

下表对照 `68fe333` 的假 Key（`MAGPIE_BASELINE=1`）和 #200 的授权分支。502 和 504 仅对应这些模拟场景。脚本默认从源码构建，复验指定二进制时请将 `MAGPIE_BIN` 设为已核验 CLI 的绝对路径。

Run `scripts/e2e-original-oauth.sh` from a checkout with Git, Cargo, Python 3 and Bun ≥1.5.0 on macOS or Linux. The script fetches the pinned community commit above, shares `CARGO_TARGET_DIR` and removes its temporary tree on exit. Use `MAGPIE_PLUGIN_CHECKOUT` for a local Git mirror and `MAGPIE_TEST_BUN` to select a specific executable. All plugin requests use synthetic desktop fixtures or in-process HTTP responses via a Bun preload. No vendor credentials are needed.

在 macOS 或 Linux 上运行 `scripts/e2e-original-oauth.sh`。脚本从固定提交导出原包，复用 Cargo 构建目录，退出时清理独立 HOME。Bun 预加载脚本通过原包测试工厂模拟桌面接口，并在本地回答授权和上游请求。测试不会修改原包文件。

| Package 原包 | `68fe333` · synthetic key 假 Key | #200 OAuth branch 授权分支 |
| --- | --- | --- |
| Doubao Work 0.1.37 | 504 · simulated app waits for a signed-in window / 模拟桌面在等待登录窗口 | 4 models, Chat + SSE 200 · 原回调使模拟窗口就绪 |
| Kimi Work 0.1.24 | 502 · loader requires a desktop source and matching UID / API Key 缺少桌面来源和配对账号 | 1 model, Chat + SSE 200 · 原回调配对模拟账号 |
| WorkBuddy 0.2.98 | 200 · API key control / 密钥对照 | 19 models, Chat + SSE 200 · 原浏览器授权回调、模拟上游、过期续期并落盘，拒绝续期时 401 提示重新登录 |

All three passed login, status, model discovery, chat, streaming, logout and local deletion. Only WorkBuddy has a rotating token in this simulation. The desktop fixtures report zero expiry. Live accounts, desktop applications, vendor billing and live inference remain untested.

三包均完成登录、状态、模型列表、普通及流式聊天、登出和本地清理。本次只验证 WorkBuddy 的续期，两个桌面模拟会话均声明零过期时间。未验证真实账号、桌面程序、计费或线上推理。

## Separate five-package fixtures · 独立五包模拟复测

Bun 1.5.0, same package versions as below. Each run used a separate HOME, the host CLI and a synthetic account. A local test adapter injected desktop doubles through the original factories and replaced two browser authorization flows with simulated callbacks. Plugin sources stayed intact. The mock HTTP transport returned synthetic catalogs, Chat JSON or Trae SSE. No vendor account, browser approval, real desktop, billing or live inference was verified.

以下五个原包分别在临时 HOME 中验证，全部经宿主发出聊天请求并收到模拟回复。测试适配器在运行时替换桌面或浏览器授权和上游网络。未验证真实账号、桌面应用、浏览器授权、计费或真实推理。下方旧表保留为仅传假 Key 的对照。

| Package 原包 | Simulation 模拟范围 | Result 结果 |
| --- | --- | --- |
| Doubao Work | Original auto callback with simulated app selection, sign-in and ask / 原回调 + 模拟应用、登录和提问 | 4 models, 200 · 原请求等待桌面窗口超过 7 秒，模拟窗口就绪后成功 |
| Kimi Work | Original callback with synthetic readSession and model listing / 原回调 + 模拟本地会话和模型 | 1 model, 200 · 原请求缺少 Work 配对和当前账号，模拟配对后成功 |
| WorkBuddy | Simulated browser callback, original loader / 模拟浏览器回调，原加载器 | 19 models, 200 |
| Trae CN | Simulated browser callback, original loader and mock v3 SSE / 模拟浏览器回调和事件流 | 6 models, 200 |
| Qwen Token Plan Cookie | API key control / 密钥对照组 · `plugin host auth-methods --name qwen-token-plan-cookie` | 16 models, 200 · API only / 仅 API |

## Earlier API-key checks · 早期假 Key 对照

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
