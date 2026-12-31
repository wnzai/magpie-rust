# Agent 状态测试隔离

主线基线为 `8ab964841b231e195a6bdeb01e757cf25b5bc43a`，其中已合入 PR #253。专项分支 `test/agent-lease-isolation` 从该基线创建。

## 复现和根因

在独立 HOME、XDG 和临时目录下从空环境启动 Rust 单测，用 Python 3.14.7 持有合成管理租约的排他文件锁。锁内活动地址为回环地址，和夹具写入的地址不同。四组夹具原有的状态检查会通过当前进程的 XDG 配置发现该租约，误将它纳入夹具期望值的计算。

| 适配器 | 与既有证据逐名一致的失败用例 |
| --- | --- |
| MiniMax Design | `other_models_and_later_user_fields_survive` |
| Kilo / Wave | `kilo_writes_the_original_provider_in_order_and_restores_byte_for_byte`、`reformatted_files_still_restore`、`wave_writes_one_mode_and_removes_it_entirely` |
| Lorca | `client_reserialization_and_user_default_survive_refresh`、`lorca_moving_the_default_model_first_is_not_a_conflict`、`other_providers_and_later_user_changes_survive`、`writes_the_original_provider_and_removes_a_new_file` |
| Pi Desktop | `user_fields_survive_and_foreign_manifests_are_never_claimed`、`writes_the_original_manifest_and_removes_a_new_file` |

十项均为实际 `stale`、预期 `configured`。基线在加入租约前和移除租约后均通过 149 项，持锁时通过 139 项、失败 10 项。也用此前独立验收基线 `c0e7600` 复现了完全相同的失败集合。

## 修复和验证

MiniMax Design、Kilo/Wave、Lorca、Pi Desktop 夹具从各自的临时 home 解析被测路径，并显式提供活动端点查询。常规夹具返回无活动端点，继续用各自绑定中保存的地址。Lorca 的地址回归提供同一端点和不同端点，保持模型目录和文件内容一致，并核对 `state`、`refresh_required` 与文件内容。原有断言全部保留。CLI 在原有状态分支中按需调用现有活动网关查询，继续使用唯一的回环地址。

| 修订版场景 | Rust 测试线程 | 结果 |
| --- | --- | --- |
| 无租约 | 1 | 149/149 |
| 无租约，两个进程并行 | 每个 8 | 各 149/149 |
| 持有合成管理租约 | 1 | 149/149 |
| 持有同一个合成管理租约，两个进程并行 | 每个 8 | 各 149/149 |
| 移除合成租约 | 8 | 149/149 |

编译正式 CLI 后，在空 HOME 中预置合成 Lorca 文件与恢复记录，并绑定两个独立且由系统分配端口的回环监听器。管理租约指向原监听器时是 `configured`，只将监听地址改到另一个监听器即为 `stale` 且 `refresh_required=true`，还原地址后又为 `configured`。加入冲突的前台租约后，管理租约仍优先。释放管理锁后，前台租约生效并再次报告 `stale`。释放两把锁后恢复 `configured`。所有状态检查均保持两个夹具文件逐字节一致。

Rust 固定为 1.101.0，Cargo 离线并使用锁文件，共用指定编译缓存。`cargo fmt --all -- --check` 及 `git diff --check` 均通过。本地范围为定向单测、CLI 合成状态检查和格式检查。整个过程使用已有依赖，未运行完整套件、故意崩溃用例、浏览器、真实客户端或真实上游。没有读取或改动日常配置、帐号凭据与现有网关进程。报告仅留在本地，专项 PR 只包含源码与测试变更。

清理已核实归属本任务的临时目录不存在，临时基线 worktree 已从 Git 注销。一次格式检查误选工具链后，按原路径单独清理了该次目录。指定共享编译缓存按要求复用。

清理：删除了 4 个临时目录，约 0.13 G

