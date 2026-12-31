# OrcaQA Messages → Responses 档位转换复验

实现提交 `8b44f43` 基于 `c0e7600`。基线报告与逐项矩阵显示，旧桥接把 adaptive 的 `xhigh` 变为 `medium`，仅传 `output_config` 时则丢掉 `xhigh`，两种输入的 `max` 都变成 `high`。三种结果均来自桥接层。

## 能力来源与既有调用

- 转换使用本次实际候选的供应商及出站模型 ID 查找已保存的能力。部署方可通过上游的模型目录或明确的供应商文档核对，再使用现有 `provider update --model-catalog` 导入。原 Magpie 目录导入也支持模型级 `efforts`。基线菜单、原生启动器证据与回环 HTTP 矩阵确认了选档和字段送达。它们未确认基线备用模型在真实上游的支持情况、推理预算或语义等价。
- 目标声明相应档位时，`xhigh` 和 `max` 按原值写入 Responses。已有 `low/medium/high` 在缺少档位声明时沿用兼容行为。缺少高档声明返回 `unverified_messages_effort`，目标明确不支持返回 `unsupported_messages_effort`。带显式 effort 的 disabled thinking 也会明确拒绝。没有 effort 时延续 adaptive 默认及旧预算映射，无 thinking 且无 effort 时省略 reasoning。
- 直连拒绝为 HTTP 400。组会跳过不可转换候选并给出原因，仍可尝试后续支持该档位的候选。若主端 429 后无兼容备用，返回主端错误并附跳过诊断。既有未登记能力的备用之前可能以较低档继续，升级后的同类请求会按上述规则跳过该备用。原生 Messages、原生 Responses 和 Messages→Chat 维持既有行为。Responses→Messages 的 Opus ultra 仍明确拒绝。

## 合成回环实测

永久集成测试检查 10 个客户端请求和 10 次上游尝试。模拟端在内存中只保留路径、模型、档位和流式标志用于核对。

| 场景 | 观察结果 |
|---|---|
| Responses 目标直连，只有 `output_config.effort=max` | HTTP 200，备用同款模型收到 `max` |
| 目标模型声明无推理能力，输入也无档 | HTTP 200，上游未收到 effort |
| 直连到无能力声明目标的 `xhigh` 与 `max` | 两次 HTTP 400，`unverified_messages_effort`，零上游请求 |
| 直连到明确不支持 `max` 的模型，以及已声明档位目标收到未知值 | 两次 HTTP 400，`unsupported_messages_effort`，零上游请求 |
| adaptive `xhigh`，流式，组内两次 429 | Messages 主端 429 → Responses 备用 429 → Responses 备用 200。每次收到 `xhigh`，最后输出 `message_stop` |
| 仅 `output_config.effort=max`，组内两次 429 | 同样完成两次切换，三次上游尝试均收到 `max` |
| 组内有未声明与明确不支持的目标 | 两种跳过原因均出现在 `x-magpie-skipped-targets`。无合适备用的对照组返回主端 429，并带 `x-magpie-failover-skipped` |
| 原生 Responses 向目录未列 `max` 的目标发送 `max` | HTTP 200，模拟端收到原值 |

离线锁定依赖验证通过。桥接单元测试 25 项、模型能力单元测试 6 项，回环集成测试 4 项，含上述新回归、既有 Opus 档位与流式工具、跨协议 SSE 和有状态边界。格式与 Git 补丁检查通过。运行使用 Python 3.14.7、固定 Rust 1.101.0 及 Cargo/Rustup 路径、指定共享 Cargo target、清空的继承环境和隔离 HOME/XDG。仅启动本次合成回环测试进程。

未访问生产或真实模型上游，未启动浏览器、原生客户端或 Orca serve。未读取日常配置、凭据或正文，未改账户、凭据和日常配置。

PR 已打开，未合并或发布。CI 与审查状态待 GitHub 后续处理。 https://github.com/wnzai/magpie-rust/pull/251



# 14 项差异复核与 Chat 契约修订

Auk 的独验报告固定基线为 `8b44f4382b28661972addc4580fd97228b47b24e`。254 项复验中 14 项原备用成功变为主路 429，原因是原 PR 对未声明的高档位按“未知”跳过。此次按协议契约复核，不能把菜单档位当作备用能力证明。OpenAI SDK 契约明确列出 `none/minimal/low/medium/high/xhigh/max`，并注明具体模型可能不支持所有值。由此将标准 `xhigh/max` 视为协议可表达的原值，在目标目录没有明确限制时优先透传。目录明确排除时仍返回 `unsupported_messages_effort`，无目录限制不再暗降。未知的非标准值和协议无法表达的值仍明确失败。Responses 路径继续使用相同的目标模型目录判定，Opus ultra 反向转换和通配账本未改。

Messages→Chat 现在也区分协议可表达、目录明确否定与无声明。adaptive 或仅 `output_config` 的标准 `xhigh/max` 会生成原值 `reasoning_effort`。明确 disabled thinking 搭配 effort 会拒绝，明确不支持的目标会被组路由跳过，未传 effort 仍省略字段。历史入口 `request_from_value` 保持无目录参数的兼容行为，常规候选准备路径使用实际供应商和模型目录。

永久回归新增 Chat 的 xhigh/max 原值、disabled、目录否定和无档断言，并扩展 SSE 组故障切换覆盖 xhigh。回环测试只记录脱敏路径、模型、档位、状态和流式标志，没有请求正文、响应正文、认证头或真实凭据。桥接单元 24 项、模型能力单元 6 项、Responses 组回归 1 项、Messages→Chat/Responses SSE 与失败切换回归 1 项全部通过。使用 Python 3.14.7、Rust 1.101.0、锁定离线依赖、隔离 HOME/XDG 和回环上游。

本次未访问生产或真实供应商，未改日常配置、账号、凭据和通配账本，未合并 PR。原 PR 已更新，剩余 CI 与审查待 GitHub 后续处理。



# 9029d1f 独验 14 项复验

根因确认在 `messages_to_responses_effort` 的 `target_caps=None` 分支，它只接受 `low|medium|high`，因此目录未声明的标准 `xhigh/max` 被错误标为 `unverified_messages_effort`。OpenAI SDK 契约源码明确允许 `none,minimal,low,medium,high,xhigh,max`，但具体模型支持仍由模型目录决定。修复后，无目录声明时这些标准值原样写入 Responses `reasoning.effort`，目录明确排除仍返回 `unsupported_messages_effort`，非标准值（包括 `ultra`）明确拒绝；未增加任何目录声明。

使用 Auk 的 9029d1f 原始菜单、原始回环 probe 和原始 14 条差异索引重跑。14/14 均由原先主路 429 恢复为 200，备用均为 `tripo-sub2/gpt-6.2-sol`，xhigh/max 原值分别出站，所有记录均 2 次尝试且响应成功。逐项脱敏记录见 `fourteen.tsv`，只含索引、场景、模型、请求档位、预期、状态、备用模型、出站字段、响应和尝试数。

本次测试实际生成 306 个回环请求和 322 次尝试，未改目录声明。桥接单元、模型能力单元、Responses 回归和 Messages→Chat/Responses SSE 回归均通过，格式与补丁检查通过。未访问生产或真实上游，未读取密钥、正文或完整配置，未改账号、凭据、通配账本或日常配置。PR 251 已推送至远端头 `20e909bd361dc1094fa2a0fee27a6625fdab2d88`，未合并。

清理：删除了 2 个临时目录，约 0.000 G
