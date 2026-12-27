# 本地 MCP Hub

可在启动时添加 `--on-demand` 开启[工具按需发现](mcp-on-demand.md)，客户端须支持刷新工具列表。

`magpie-rust mcp hub` 是独立的前台命令。只有显式启动时才监听 HTTP 和定时回收后端。普通 CLI 与 `mcp serve --client NAME` 继续使用原有入口。Hub 复用 [MCP 登记、策略、工具锁定和后端协议](mcp.md)。

## 启动两个客户端

下面的示例使用新的隔离目录和仓库中的 Python 假服务。先在已安装官方 Python MCP SDK 1.30.0 的环境中运行，使用绝对路径指定 Python 和服务脚本。每个客户端只拿自己的令牌。

```sh
umask 077
demo=$(mktemp -d)
cfg="$demo/.config/magpie-rust"
mkdir -p "$cfg"
for client in codex claude; do
  python3 -c 'import secrets; print(secrets.token_hex(32))' > "$cfg/mcp-hub-$client.token"
done
magpie-rust --home "$demo" mcp add local --client codex --client claude --share-stateless -- "$(command -v python3)" "$PWD/tests/mcp_sdk.py" --backend
magpie-rust --home "$demo" mcp policy local --client codex --allow echo --limit 10
magpie-rust --home "$demo" mcp policy local --client claude --allow echo --allow picture
magpie-rust --home "$demo" mcp hub --client codex --client claude --port 0 --idle 600
```

标准输出给出唯一地址 `http://127.0.0.1:PORT/mcp`。端口 0 由系统分配。每个客户端使用该地址，禁用代理，并在每次请求中发送 `Authorization: Bearer TOKEN`。令牌放在 `mcp.json` 旁的 `mcp-hub-NAME.token`，每个文件包含独立的 32 字节随机值的 64 位十六进制表示。启动时读取一次，轮换令牌后重启 Hub。重复客户端、重复令牌、符号链接和格式错误都会导致启动失败。Unix 要求当前有效用户拥有文件，组和其他用户无权限。Windows 由管理员设置目录和文件 ACL。

身份由启动时启用的令牌映射决定。路径、查询参数、请求正文和 `clientInfo` 都无法授予身份。Host 必须与实际监听地址和端口完全一致。拒绝所有带 Origin 的请求，包括同源浏览器请求。后端只收到核心路由器构造的 MCP 消息和登记项定义的连接配置。Hub 不记录令牌、会话 ID、参数、回复正文或后端 stderr。

## 共享边界与生命周期

- 默认每个 HTTP 会话独立启动 stdio 子进程或建立后端 HTTP 会话。首次发现或调用才连接。注册 HTTP 服务时可沿用 `--bearer-env`，凭据来自服务端登记。不同账户或不同工作目录应分别登记，限制各自的 `--client`，并保留默认隔离。
- `mcp add --share-stateless` 仅用于明确授权的无状态 stdio 服务。要求绝对可执行路径和显式客户端名单，拒绝 HTTP 和含 `plugin` 参数的命令。共享范围限于同一 Hub 内同一份受审批的登记。进程使用 Hub 的工作目录和核心 stdio 环境白名单。客户端无法指定启动参数、环境或目录。
- 操作者负责确认后端可以并发处理互不信任的调用。进程内缓存、账户状态、项目根目录、插件、包装脚本和文件访问权限都需要人工审查。共享标志是信任声明，Hub 无法判断程序实现是否无状态。所有后端以当前用户权限运行，须信任可执行文件及配置目录的写入者。
- 列表、直接调用、pin 和额度都由核心路由器检查。额度按 Hub 进程、客户端和服务名称累计，跨会话和重连保留。失败、取消和超时的已放行调用计入额度。会话拥有自己的分页和并发请求表。同一后端的请求 ID 由核心重新分配，响应和取消按各自请求分流。
- 发现、调用和调用前复核读取受审批的登记。每秒检查在用会话的登记和空闲时间。禁用、删除、策略或 pin 变更会淘汰旧连接，快速禁用再启用也会产生新的登记标识。已发出的调用可以完成。死进程在下一次请求时重新连接，失败请求不重放。
- `--idle` 取值 1 到 86400 秒，默认 600 秒。正在连接或执行请求的后端保留。会话注销后释放私有后端，最后一个持有共享后端的会话退出后释放该后端。空闲会话 30 分钟后过期。
- Ctrl+C 或 Unix SIGTERM 停止接收请求，取消在途请求并回收直接子进程。Unix Hub 为子进程建立独立进程组，在仍持有组长时发送 SIGTERM，等待最多 500 毫秒后强制结束仍在运行的组长及其组。主动脱离进程组的后代、组长提前退出后残留的后代和强制杀死 Hub 的情况超出保证范围。Windows 使用核心直接子进程回收机制。

## Streamable HTTP

支持协议版本 2025-11-25、2025-06-18 和 2025-03-26。POST 使用 `Content-Type: application/json` 和 `Accept: application/json, text/event-stream`，每次一条 JSON-RPC 消息，最大 16 MiB。请求返回 JSON，通知返回空的 202。

1. 发出 `initialize`，读取响应的 `Mcp-Session-Id` 和协商版本。后续请求携带该会话 ID、同一令牌和 `MCP-Protocol-Version`。省略版本头按 2025-03-26 处理。
2. 发送 `notifications/initialized` 后可用 ping、工具、提示词和资源。每个会话最多 64 个并发请求，Hub 最多 64 个会话。请求 ID 在同一会话的在途请求中必须唯一。`notifications/cancelled` 只取消同一会话中的对应请求。取消和超时尽力通知后端，无法撤销已执行的副作用。
3. DELETE 注销会话并取消在途请求，成功返回 204。未知会话、已注销会话和跨令牌使用会话返回 404。默认模式 GET 返回 405。按需模式可通过 GET 接收[工具列表变更通知](mcp-on-demand.md)。没有事件回放、进度转发、资源订阅和 OAuth。

## 复现与实测

Unix 下的 `cargo test --locked --test mcp` 自动运行 [离线回归](../tests/mcp_hub.py)。[SDK 演示](../tests/mcp_hub_sdk.py) 需要官方 Python MCP SDK 1.30.0、`ps` 和 `pgrep`。两份脚本使用临时 HOME、本地假服务和随机令牌。

```sh
cargo +1.88 build --locked --release
cargo +1.88 test --locked --test mcp
python3 -B tests/mcp_hub.py target/release/magpie-rust
python3 -B tests/mcp_hub_sdk.py target/release/magpie-rust
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

实测环境为 macOS 26.5.1 arm64，Rust 1.88.0 release，Python 3.14，MCP SDK 1.30.0。两套独立的 HTTP 客户端和 MCP 会话同时在线。初始化后直接子进程数为 0。完成发现、并发工具调用、权限和额度检查、提示词及资源读取后，以 `pgrep -P` 核对后端返回的 PID，用 `ps -o rss=` 采样。下表为单次运行的进程 RSS，单位 KiB，未计入 SDK 客户端。

| 模式 | 发现前 Hub | 调用后 Hub | 后端数 | 每个后端 RSS |
| --- | ---: | ---: | ---: | --- |
| 默认隔离 | 5824 | 6528 | 2 | 64928、65200 |
| 显式共享 | 5776 | 6480 | 1 | 65376 |

两轮 DELETE 后均确认直接子进程全部退出。RSS 包含共享内存页，数值随后端和运行环境变化。
