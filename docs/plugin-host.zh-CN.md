# 本地 Bun 中间件

在 package.json 中将 `magpie.maxConcurrency` 设为 1 到 1000 的整数。每个 `plugin host serve` 进程内，模型发现与 Chat、Responses、Messages 生成共享并发额度。流式请求在结束、失败或断开时释放额度。满载时立即返回 HTTP 429 和 `Retry-After: 1`，可在一秒后重试。省略字段时不限制并发，大于 1000 的整数按 1000 处理，非法值会被忽略。不同进程独立计数。

[按包名安装 Magpie 社区插件](plugin-install.md)

[社区包入口、技能授权和 Chat 参数](community-compatibility.md)

[第一次用插件？从下载 Calc 到接入 Claude Code 或 OpenWork，再到撤销](calc-quickstart.md)

[English](plugin-host.md#gateway-middleware)

自包含的社区包可在 `package.json` 的 `magpie.middleware` 指定包内 JS/TS 文件。宿主会优先查找原有的 exports、main 和 index 入口。授权前请核对实际入口和摘要。解包不会执行安装脚本、应用插件选项或自动授权。离线样例通过后，还需要用真实请求验证流式行为。

## Bun 可执行文件查找与恢复

先运行 `magpie-rust plugin host bun --json` 检查版本。找不到时运行 `magpie-rust plugin host setup-bun`，然后再检查。只有安装命令会从 GitHub 下载 Bun 1.5.0。压缩包和可执行文件分别通过固定的 SHA-256 校验后，才会替换当前用户 `~/.magpie-rust-bun` 下的副本。探测和启动按同一顺序选择 Bun 1.5.0 及以上版本：依次检查 PATH 的绝对路径、经校验的私有副本、macOS 标准安装位置。旧版本会被跳过。没有可用版本时，本地命令列出被拒路径和原因。诊断会执行选中的 Bun 获取版本，请确保路径可信。

插件退出或取消时，宿主会清理 Unix 进程组或关闭 Windows 作业。脱离该范围的进程可能继续运行。插件仍能以当前用户权限访问文件和网络，请先审阅代码。

插件宿主始终优先查找 `PATH` 中的绝对路径目录，不会全局修改 `PATH`，也不会向插件工作进程或普通 stdio MCP 子进程披露 `HOME`。

在 macOS 上，从图形界面（LaunchServices）启动的进程通常只有精简系统 `PATH`（例如 `/usr/bin:/bin:/usr/sbin:/sbin`），不包含 Bun。当 `PATH` 包含 `/usr/bin` 和 `/bin` 且 PATH 和私有目录都未找到兼容版本时，宿主仅按顺序回退检查三个标准安装点：

1. 当前系统用户的 `~/.bun/bin/bun`（通过操作系统用户数据库获取账号主目录，不依赖环境变量 `$HOME`，因此经 `mcp serve` 清空子进程 `HOME` 后探测与实际调用均可一致生效）
2. `/opt/homebrew/bin/bun`
3. `/usr/local/bin/bun`

宿主绝不会从项目当前目录、`--home` / `MAGPIE_RUST_HOME`、`MAGPIE_RUST_CONFIG`、相对 `PATH` 项或插件目录声明中查找 Bun。每个 macOS 回退候选都会校验归属与权限：须由当前用户或 `root` 拥有、非全局可写、非 setuid/setgid 的常规可执行文件，且相关目录非全局可写、符号链接不得跳出对应安装前缀（`~/.bun`、`/opt/homebrew` 或 `/usr/local`）。若无法安全确认，宿主不会自动启动，并返回 `bun_unavailable` 提示：请修复对应目录与文件的归属、权限或外部符号链接，或将可信 Bun 目录加入 `PATH` 后重试。

## 给工具插件传配置

以注册名为 `lens` 的 ModelLens 为例。审阅并信任插件后，在插件目录外创建文件。把路径换成监测程序生成的状态文件绝对路径。此例只读取本地缓存，不开启在线探测。

~~~sh
printf '%s\n' '{"allow_probing":false,"status_file":"/path/to/status.json"}' > lens-options.json
magpie-rust plugin host configure --name lens --file lens-options.json
~~~

宿主把不超过 64 KiB 的 JSON 对象复制到本机注册表，作为第二个参数交给 MCP 工具插件初始化函数。每次配置都会整体替换，修改后重新连接客户端。插件能读到配置，也可能把内容返回给客户端，请勿放入密钥。宿主不自动套用清单默认值。`--file` 只配置工具。供应商选项可用 `plugin host configure --name lens --provider-option demo.freeOnly=true` 逐项设置，用 `--unset-provider-option demo.freeOnly` 删除。值按 JSON 解析，无法解析时按字符串保存。更改后下一次供应商请求自动加载新配置，已有流可继续完成。请勿在命令行传递密钥。详见[供应商宿主](plugin-provider-host.md#provider-options)。

用 `magpie-rust plugin host configure --name lens --clear` 清除 MCP 工具设置。禁用会保留设置，更新、回退、重新信任或卸载会清除。降级到不支持该命令的旧版 CLI 前，请先清除各插件的设置，否则旧版无法读取注册表。

## 工具返回值

查不到商品和库存为零是两种结果。查不到时，可返回 `{ isError: true, content: [{ type: "text", text: "无此商品" }] }`，让客户端识别失败。查到时，可同时返回文字和 `structuredContent: { available: 0 }`。只提供结构化对象时，宿主还会生成一份 JSON 文本，供只读文字的客户端使用。普通 JSON 返回值仍按文本传递。

## 网关中间件

默认关闭。先按下文审阅并注册插件，再用同一个隔离目录启动前台网关。将 REVIEWED_DIGEST 换成已批准的完整摘要，示例使用回环假上游。

~~~sh
magpie-rust --home /tmp/check-home serve --listen 127.0.0.1:8787 --upstream http://127.0.0.1:9000 \
  --middleware tags --middleware-sha256 REVIEWED_DIGEST --middleware-model demo --middleware-hook response
~~~

钩子可选 `request`、`response` 或 `both`。使用已审阅的 system-prompt 时可指定 `--middleware-hook request --middleware-options '{"system_prompt":"Be brief."}'`。选项出现在命令行中，请使用非敏感值。绑定仅对当前进程生效。重启时去掉中间件参数即可恢复普通转发。禁用、移除、重新授权或修改源码后，已运行的网关会拒绝审批失效的匹配调用。已启动的调用可以完成。修改后请重新审阅并使用新摘要启动。

只匹配精确的 `POST /v1/chat/completions` 和指定的原始模型名。其他路径和模型按原流程转发。要求回环监听、直接上游，无备用上游和 Anthropic 覆盖。匹配请求若带查询参数、启用隐私模式、使用调用方认证，或注册表含具名路由、提供商或分组，会被拒绝。请求和响应钩子的成功响应须为可缓冲的 JSON。

### 流式 Chat

使用 `--middleware-hook event`、`stream:true` 和已审阅的 `onEvent` 入口，例如默认 strip 模式的 think-tags。成功响应须为 SSE。每流启动一个 Bun 进程，状态独立。每个事件处理前后检查启用状态、摘要和授权代次。禁用后重启用、重新授权、更新或回退都需要重启绑定，即使恢复到相同摘要。空闲流在下一个事件时检查。启动握手和每次事件交互各限时一秒，断开连接时回收进程和临时副本。

流使用工作进程启动时的受审副本。单独修改源码会在下次启动工作进程时检查。改写前后每个 SSE 事件均限 1 MiB，每次进程交互限 4 MiB。钩子只能改写 `choices[].delta.content` 中的字符串，选项索引与结束原因保持原值。中断的响应标记为未完成，缺失的 token 不作估算。网关沿用原有结束原因和 `[DONE]` 判定规则。

原生 SSE 解析器处理 UTF-8 分片、CRLF 和多行数据。钩子仅收到选项索引、文本增量和支持的结束原因，只能改写文本或返回 undefined 保留原内容。工具参数、用量、标识符和请求头留在 Rust 侧。保留结束和用量事件。暂不支持事件筛选、丢弃事件、非文本内容、其他协议以及与请求钩子组合。启动失败时阻断转发，发送响应头后失败则以正文错误终止流并记录未完成状态。网关不重放请求，也不补造结束事件。

回环实测社区 think-tags 0.1.3，首帧在 33 毫秒到达，此时上游尚未发送下一帧。双流状态独立，完成的流记录 12 个输入和 3 个输出 token。断开后 40 毫秒内观察到子进程消失。以上为下述调试环境的单次观测。

**插件与当前用户同权限。** 钩子仅接收指定的消息内容与非敏感选项。文本本身可能含敏感信息。宿主不传递凭据、请求头、继承的环境、模型、路由或账号信息。请求钩子只接收由角色和字符串内容组成的 `messages`，响应钩子只接收 `choices[].message.content` 字符串。Rust 只替换这些字段，保留路由及上游用量，重算响应长度。每个钩子独立启动 Bun，状态独立，执行限时一秒。

非流式绑定在启动时检查指定的导出函数。请求和仅响应模式都要求纯文本消息，只允许角色和字符串内容。该端点在模型匹配前拒绝重复的顶层键。system-prompt 的模型规则缺少模型和提供商上下文。think-tags 可以去除标签，但 to_content 模式缺少推理字段。fix-tool-args 需要的工具参数不在传入范围内。响应内容为 null 或只有工具调用时校验失败。

原生 guard 检查原请求和改写结果。单次请求和任务预算按两者中较大的字节数计。钩子拒绝返回 403，执行或校验失败返回 502，超时返回 504。宿主隐藏插件消息并设置 `x-should-retry: false`。请求钩子失败时停止转发。网关在等待响应钩子前按完整上游原文记账一次，钩子失败或客户端断开也保留用量。意外 SSE 计为失败请求，不推算 token。网关不重放请求。

在 Apple M5、macOS 26.5.1、Bun 1.5.0、Rust 1.100.1 调试构建下，使用回环假上游，每组预热两次后串行测量 20 次完整 HTTP 请求。下文固定社区提交中的 system-prompt 0.2.1 插入系统消息，block-patterns 0.1.1 拦截测试词时上游调用数为零，think-tags 0.1.3 去掉回复开头的思考段。

| 配置 | 中位耗时 ms | p95 ms |
| --- | ---: | ---: |
| 关闭 | 0.83 | 1.70 |
| system-prompt 请求钩子 | 32.52 | 49.27 |
| think-tags 响应钩子 | 23.27 | 33.50 |

### 流式工具参数修复

模型分几次返回文件搜索参数时，偶尔会漏掉通配符两边的引号。客户端拼完参数仍然无法解析，搜索就不会开始。若要使用已审阅的 [fix-tool-args 0.1.7](https://github.com/magpie-community/plugins/tree/3d180bdb8f7b914c62e73e4f6c5d784c27836cfe/packages/fix-tool-args)，按下文流程把它注册为 `repair` 并启用。将示例中的摘要、上游地址和模型名换成实际值。

~~~sh
magpie-rust --home /tmp/check-home serve --listen 127.0.0.1:8787 \
  --upstream http://127.0.0.1:9000 --middleware repair \
  --middleware-sha256 REVIEWED_DIGEST --middleware-model demo \
  --middleware-hook event-tool-calls
~~~

仅用于上述直连 Chat 流式请求。普通 `event` 模式仍只改写文本。新模式允许插件看到工具名称、调用标识和参数，参数可能含有私密数据。插件可暂存分片，在收到结束标记时一次返回修复后的调用，因此客户端可能较晚才显示工具。网关不执行工具。保留客户端的审批步骤，并在批准前核对最终参数。遇到非法流结构或中断，请勿执行残缺的调用。

在 Unix 上用 Python 3.9 或更新版本重放上游样例。最后一个路径指向上面固定版本的源码目录。脚本只运行已核对摘要的插件，检查 49 条流式结果，另有两条必须被拒绝，分别是选项结构非法、工具调用尚未返回就结束的流。无需模型账号。

~~~sh
python3 -IB tests/community_stream.py "$(command -v magpie-rust)" "$(command -v bun)" \
  /path/to/plugins/packages/fix-tool-args
~~~

## 离线检查

先审阅中间件源码、所有导入和依赖。社区包只在 `magpie.middleware` 声明入口时，可直接检查解包后的目录。没有本地依赖时，也可单独注册 `.middleware.js` 文件。以下命令使用同一个隔离目录。核对入口和源码后，将 REVIEWED_DIGEST 换成检查输出的完整 SHA-256。

~~~sh
magpie-rust --home /tmp/check-home plugin host inspect ./think-tags.middleware.js --json
magpie-rust --home /tmp/check-home plugin host trust --name tags ./think-tags.middleware.js --sha256 REVIEWED_DIGEST
magpie-rust --home /tmp/check-home plugin host enable --name tags
magpie-rust --home /tmp/check-home plugin host check-middleware --name tags --cases ./cases.json --json
~~~

宿主只运行已启用且摘要匹配的代码副本。每次检查启动一个新的 Bun 进程，清理继承的环境变量，关闭自动安装和 dotenv 加载，丢弃插件日志。整套用例默认限时 30 秒，可用 `--timeout` 指定 1 到 600 秒，超时后宿主终止并回收 Bun 进程。

**Bun 以当前用户权限执行代码，临时目录和环境清理无法提供沙箱隔离。** 离线检查由 CLI 直接调用钩子，网关无需启动。插件仍能访问文件、网络和子进程，脱离进程组或作业的子进程可能在超时后继续运行。请使用审阅过的代码和假数据。

## 用例和结果

`--cases` 指向普通 JSON 文件，输入和工作进程输出各限 4 MiB。用例是非空数组，每项需要非空名称 `name` 和至少一个请求、事件或响应。单独提供的用例文件作为数据读取。如果把它放进已授权的插件目录，修改用例也会改变目录摘要。

运行器遵循[社区断言脚本](https://github.com/magpie-community/plugins/blob/3d180bdb8f7b914c62e73e4f6c5d784c27836cfe/scripts/middleware.mjs)，优先使用默认导出，其次使用具名导出。模块至少要导出一个受支持的钩子。各例顺序执行，共享模块全局变量，每例都有独立的 `ctx.state`。默认协议为 `anthropic`，`model` 和 `path` 为空字符串，`stream` 为 false。用例的 `ctx` 可覆盖默认值，`options` 默认是空对象。

- `request` 调用 `onRequest`。请求通过且指定了 `provider` 时，继续调用 `onProvider`。首次 `ctx.reject(status, message)` 生效。预期拒绝时匹配 `reject.status`，也可用 `reject.message` 匹配消息子串。
- `events` 按顺序提供带 `data` 和可选 `event` 的对象。对象数据交给 `onEvent`，模块可用 `events` 列表筛选事件名。字符串如 `[DONE]` 原样通过，钩子返回 null 时丢弃该事件。
- `response` 调用 `onResponse`，`status` 默认 200。支持异步钩子。钩子接收 JSON 副本，返回 undefined 时保留原输入，即使已修改副本。提供商钩子返回 null 也保留请求。
- `expect_request`、`expect_events`、`expect_response` 按结构深度比较。省略预期时要求输入原样通过。缺少对应钩子时输入也原样通过。检查范围是已解析的 JSON 和 JS 数值，原始 SSE 分帧、网关路由、moejs、账号、用量和策略钩子均在范围之外。

JSON 报告包含注册名 `name`、摘要 `sha256`、总数 `total`、通过数 `passed`、失败数 `failed` 和按输入顺序排列的 `cases`。每项含名称和失败类别 `failures`。报告会打印用例名，请避免在名称中写入敏感信息。

全部通过时退出码为 0。断言失败或钩子抛出异常时退出码为 1，报告写到标准输出。异常标记为 `hook_error`，后续用例继续执行。配置、导入、超时或进程失败时退出码为 1，JSON 错误写到标准错误。

## 兼容性和开销

固定社区提交 `3d180bdb8f7b914c62e73e4f6c5d784c27836cfe`，三套原始用例共 101 例，逐例与社区脚本一致。每套改错一条预期后，两个运行器都只报告该例失败。

Apple M5、macOS 26.5.1、Rust 1.100.1 调试构建、Bun 1.5.0。每套预热两次后串行测量 20 次。耗时包含 CLI 启动、复制、摘要校验和 Bun 运行。RSS 为 macOS `time -l` 报告的最大常驻内存峰值。

| 插件 | 用例数 | 中位耗时 ms | p95 ms | RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| think-tags 0.1.3 | 10 | 41.34 | 47.14 | 17.62 |
| system-prompt 0.2.1 | 40 | 37.52 | 48.38 | 21.12 |
| fix-tool-args 0.1.7 | 51 | 29.50 | 31.97 | 23.44 |

运行 Rust 回归时，将 `MAGPIE_TEST_BUN` 设为可信 Bun 可执行文件的绝对路径，然后执行 `cargo test --locked --test plugin_host --test mcp --test plugin_bridge`。Ubuntu 的拉取请求和主线任务会校验 Bun 1.5.0，并在运行 Cargo 前设置该变量。未设置时会跳过需要 Bun 的进程测试。

中间件回归覆盖离线断言、请求拦截、guard、扩写后的预算、响应改写和双流隔离。测试在确认账本落盘后核对用量，并在重启网关后再次核对。另有取消、超时和版本回退后旧授权失效的用例。测试使用本地样例，无需 MCP Hub 或外部提供商。

### Nowledge Mem 0.1.2 本地服务适配

用 `magpie-rust plugin add /path/to/agent-nowledge-mem.tgz` 安装已审核的本地原包。Rust 在预览和连接时校验解包摘要。请使用已启用的本地 Nowledge HTTP 服务，并为其指定独占的 127.0.0.1 端口。适配器只接受显式回环地址，不扫描端口，不访问外部服务或真实账号。网关需使用另一个回环端口，允许免密本地访问，且列出指定模型。

```sh
magpie-rust agent nowledge-mem preview --service 127.0.0.1:19191 --model demo/alpha
magpie-rust agent nowledge-mem connect --service 127.0.0.1:19191 --model demo/alpha
magpie-rust agent nowledge-mem status --service 127.0.0.1:19191
magpie-rust agent nowledge-mem disconnect --service 127.0.0.1:19191
```

预览只读远程模型配置。连接仅管理 `magpie:nowledge-agent` 和默认、AI Now、后台三组模型选择，并在撤销时恢复远程模式原值。服务缺少条件写入，请在操作期间暂停其他写入。每次提交前，客户端会把待执行的变化原子写入所选主目录的私有恢复文件。中断后使用同一地址重试原命令。发现冲突时先手动恢复预期值，再重试。断开中断时须先完成断开，才能重新连接。

[Kimi Work 主副角色预算](kimi-work.md) · 可选的双角色 Chat 接入地址和本地输入估算。

## 本地 Agent Office 用量快照

使用原包 0.3.23 的名称和图标，由 Rust 直接生成离线列表。仅统计原包识别的客户端，不含其他客户端或缓存，因此可能与网关总量不同。默认使用 UTC 和英文。将 REVIEWED_DIGEST 替换为安装结果中的 source.sha256。先审阅包和摘要，只有确实需要读取本地账本时才单独传入 `--allow-usage-day`。导出内容按已知 Agent 汇总今日输入和输出 token，并标明所选 UTC 偏移，不嵌入原始事件、路径、提示词、模型、任务、账户或密钥。未传该选项时不会打开账本。不会运行 hooks、包内 bin 或实时轮询。

~~~sh
magpie-rust plugin add @magpie-community/page-agent-office@0.3.23 --json
magpie-rust plugin host page --sha256 REVIEWED_DIGEST --output /absolute/path/office.html \
  --allow-usage-day --day-offset-minutes 480 --lang zh
~~~

生成文件离线且固定，重新导出前不会反映当前活动状态。请妥善保护输出文件，因为其中包含你明确授权的聚合数据。

## Mail Watch 本地预览

先安装已核验的 0.1.0 原包，再预览网关最近一小时的错误。只有显式指定 `--recent-minutes` 才读取本地用量账本，支持 1 到 1440 分钟。命令只读，不会连接邮箱、发送邮件、执行插件脚本或保存提醒状态。

~~~sh
magpie-rust plugin add @magpie-community/hooks-mail-watch@0.1.0
magpie-rust plugin host mail-watch --recent-minutes 60
~~~

也可以从标准输入传入模拟数据，预览额度和错误提醒。下面的例子会显示一次限流和一次低额度提醒。

~~~sh
printf '%s\n' '{"watch":{"quotaLow":true},"scans":[{"now_ms":1800000000000,"usage":[{"provider":"demo","status":429}],"quotas":{"demo/example":{"quota":{"windows":[{"name":"day","used":92}]}}}}]}' | magpie-rust plugin host mail-watch --json
~~~

- 输入最多 8 MiB。按时间先后排列 scans，now_ms 使用毫秒。每轮先处理新增的 usage 记录，再处理 quotas。可用 watch.providers 限定供应商。额度窗口的 resetsAt 可用秒、毫秒或 RFC 3339 时间。
- 已转交其他线路的 handed_on 记录会跳过。错误按供应商与错误类型去重，缺少类型时用状态码。默认冷却 10 分钟。额度按账号、窗口、级别分别冷却 240 分钟，耗尽提醒默认开启。低额度提醒需开启 quotaLow，默认阈值 90%。每个滚动小时最多预览 20 条。
- 可配置 cooldownMinutes.error、cooldownMinutes.quota、maxMailsPerHour 和 watch.quotaLowPct。额外选项 watch.clearOnRecovery 可在同类型的成功记录或额度降到阈值以下后清除对应冷却。冷却与上限只在本次运行内有效。JSON 中 capped 表示超过小时上限的条数。

## Reserve 原生路由

检查或安装原包时，如果名称、版本及源码摘要均与已审阅的 0.1.0 一致，会显示 `native_strategies` 和下方两条原生路由命令。包内 JavaScript 保持 `review_only`。修改入口文件后将恢复普通审阅提示。

~~~sh
magpie-rust plugin check @magpie-community/middleware-reserve@0.1.0
magpie-rust plugin add @magpie-community/middleware-reserve@0.1.0
~~~

直接使用原生策略无需安装插件或 Bun。将 team/alpha、backup/beta 换成已配置的模型，调用时选择 `group/work` 或 `group/preferred`。

~~~sh
magpie-rust group add work --models team/alpha,backup/beta --strategy reserve/ceiling --ceiling 80
magpie-rust group add preferred --models team/alpha,backup/beta --strategy reserve/accounts-first
magpie-rust group list
~~~

- `reserve/ceiling` 达到本地 Token 预算的 80% 时优先尝试其他线路。阈值可设为 1 到 100 的整数，只调整顺序，不能限制消费。
- `reserve/accounts-first` 优先使用 OAuth 订阅，备用 API 可能产生费用。

两种策略均使用本地账本，不查询远程余额。详见[验证方法和策略差异](../tests/registry_reserve.md)。

## 用单次会话生成技能用量看板

安装指定版本后，主动传入一份 Codex 或 Claude Code 的单会话 JSONL。请将新文件放在私有目录。分享前先检查页面，里面有技能名称、客户端类别和每日次数。

```sh
magpie-rust plugin add @magpie-community/page-skill-usage@0.3.1
magpie-rust plugin host skill-usage --agent codex --output skills.html --lang zh < session.jsonl
```

Claude Code 请用 `--agent claude`。输入最大 8 MiB，时间戳使用 UTC。看板覆盖含今天在内的最近 90 个 UTC 日，默认显示 30 天。空输入显示零。安装后可离线导出，无需 Bun。导出前重新核对安装包，只从标准输入读取会话，不扫描目录或启动插件服务。沙箱内仅运行审阅过的本地展示逻辑，无后台刷新和来源编辑。

显式调用包括结构化技能调用、Claude 命令标签和 Codex 技能注入标签。普通文本提及和环境变量不计入。读取 SKILL.md 仅作为推断，同一技能在同一 Codex 轮次内只计一次，缺少轮次时按 UTC 日合并，显式记录优先。已识别的失败调用会被排除。本功能只覆盖原版的部分采集方式，复杂脚本、其他客户端和未识别记录可能漏计。
