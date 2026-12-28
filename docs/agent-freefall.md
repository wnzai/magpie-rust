# Freefall · 接入视觉规划器

使用前确认 `magpie-rust agent freefall --help` 可用。先安装 Freefall 并启动 Magpie-Rust 本地网关。以下示例使用默认端口和示例模型，请换成支持图片输入的实际模型和网关地址。

**画面和任务文字可能发给上游模型。** 本机地址只代表第一跳。先用合成数据或无敏感内容的窗口，开启 Private 模式并从 Dry-run 开始。地址变更会影响使用 `openai-compatible` 的其他模型。适配器不会启动 Freefall、抓取屏幕或申请系统权限。

~~~sh
magpie-rust plugin add @magpie-community/agent-freefall@0.1.0
magpie-rust agent freefall preview --model demo/vision --listen 127.0.0.1:8787
magpie-rust agent freefall connect --model demo/vision --listen 127.0.0.1:8787
magpie-rust agent freefall status
~~~

检查预览中的模型和地址。接线仅改动 `~/.config/freefall/config.toml` 的两个设置，保留 `[keys]`、语音和其他配置。原包的 JavaScript 不会执行，不需要 Bun。仅用于无需本地调用方密钥的回环网关。

退出 Freefall。在启动规划器的终端检查 `FREEFALL_PROVIDER` 和 `FREEFALL_OPENAI_COMPATIBLE_BASE_URL` 是否覆盖了文件设置。请勿将其他服务的 `OPENAI_COMPATIBLE_API_KEY` 或 `[keys]` 指向的密钥带入本地网关。确认后运行 `freefall serve`，不要传 `--provider`。等服务就绪再打开应用，避免应用自行启动时指定其他模型。`configured` 只说明文件设置匹配。进行一次测试后在网关用量中确认 Freefall 的请求。

~~~sh
magpie-rust agent freefall disconnect
~~~

断开或切换模型后重启规划器。用户目录中的 `.magpie-rust-freefall.restore.json` 可能包含原配置里的隐私数据，请勿分享。插件删除后仍可断开。若托管值被改动，或移除新增的配置项会删掉之后添加的注释，程序会拒绝撤销。请先备份，再检查冲突项或移走相关注释。

## What changes

Run the commands above with your vision model and actual loopback port. The built-in Rust adapter checks the installed package against the reviewed digest. It leaves the package in Bun's `review_only` category. It writes only these two values in the home TOML file.

| Setting | Example |
| --- | --- |
| `provider` | `openai-compatible:demo/vision` |
| `base_urls.openai-compatible` | `http://127.0.0.1:8787/agent/freefall/v1` |

**The gateway can forward screen frames and task text to a remote provider.** The URL applies to all openai-compatible models. Use Private mode, begin with Dry-run and avoid sensitive windows. This adapter targets a loopback gateway without mandatory caller keys. Check the key and override variables listed above in the shell that starts Freefall. The CLI only reports variable names from its own environment.

Quit the app, start `freefall serve` without a provider override, then open the app. Verify a test request in gateway usage. Status checks local settings only. Disconnect before changing models and restart the planner after changes.

Keep the private recovery file in place until disconnect. If you edit an unrelated setting, disconnect retains it. Changes to a managed value or notes that would be deleted cause a conflict. Mixed line endings and unsupported layouts are refused. No change to the TOML file grants screen capture or input permissions.
