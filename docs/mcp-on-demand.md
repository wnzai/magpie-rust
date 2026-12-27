# MCP 工具按需发现

`--on-demand` 显式开启按需模式。默认仍列出全部可见工具。该开关只影响工具发现和调用，提示词与资源沿用原路由。

```sh
magpie-rust --home "$demo" mcp serve --client codex --on-demand
magpie-rust --home "$demo" mcp hub --client codex --client claude --on-demand
```

两条命令分别使用 [stdio 登记](mcp.md) 或 [Hub 令牌](mcp-hub.md)。Hub 的开关作用于所有新会话，每个会话独立保存工具选择。

## 客户端调用顺序

1. 初始化后调用 `tools/list`。首屏只有只读的 `find_tools`，无需启动后端。
2. 用 `tools/call` 调用 `find_tools`，传入空对象获取当前客户端可见的服务名。此操作只读本地登记。
3. 使用 `{"server":"local","query":"echo","exact":true}` 查找原名为 `echo` 的工具。省略 `exact` 时按名称做不区分大小写的子串匹配。省略 `query` 时选择该服务的全部可见工具。每次搜索只连接指定服务，返回匹配数和最多 10 个带命名空间的名称。
4. 重新调用 `tools/list`，按 `nextCursor` 逐页读取每页最多 100 个定义。把返回的原生工具及 schema 交给客户端的逐工具审批流程。批准后用标准 `tools/call` 调用 `local__echo`，只传该工具的参数。

`find_tools` 只接受服务名、搜索词和精确匹配标志。它没有执行目标工具的参数。搜索不消耗后端调用额度，也不授予调用许可。客户端仍负责用户确认。未经选择的名称直接调用会失败。路由器执行客户端范围、白名单和额度检查，重新发现目标工具并比对完整定义与已配置的 pin，发送前再检查登记和当前选择。已放行的失败、取消和超时调用计入额度。后端实现仍须可信，定义比对无法约束实现或消除发现与执行之间的时间窗口。

成功搜索替换同一服务之前的选择，零匹配清空该服务的选择。其他服务的选择保留。选择变化使旧工具分页游标失效。搜索取消、超时或失败时不发布部分结果。并发搜索如果遇到目录变化会返回错误，可重新搜索。禁用或修改登记后旧选择失效。后端独立修改定义时，旧列表可能暂时保留，调用检查会拒绝变化的定义。重新搜索后刷新列表。

## 客户端边界

两种传输在初始化声明 `tools.listChanged`。搜索引起目录变化时发送 `notifications/tools/list_changed`。stdio 在处理请求时检查登记变化，Hub 还会每秒检查。HTTP POST 继续返回 JSON。客户端可用同一会话的令牌、会话 ID 和协议版本发起 GET，设置 `Accept: text/event-stream`，通过 SSE 收取列表变更通知。

每个会话限一条 GET 流，重复订阅返回 409。连接只保留最新目录版本，连续变化可以合并。晚到的订阅或重连会在目录曾变化时收到一次刷新提示。流只发送通知和保活注释，忽略 `Last-Event-ID`，没有事件回放或工具执行。DELETE、会话过期或 Hub 停止时结束流。

搜索完成后，若有订阅者，Hub 最多等 250 毫秒让客户端重新请求首屏 `tools/list`，再返回搜索结果。这个窗口减少下一轮模型请求早于目录更新的情况。客户端仍需负责刷新自己的工具表。只用 JSON POST 的客户端可在搜索结果返回后主动刷新。

官方 Python MCP SDK 1.30.0 的自定义消息处理器在 stdio 和两个独立 HTTP 会话中均收到通知。默认处理器不会主动刷新工具列表。显式调用 `list_tools()` 后可使用原生工具。只读取初始列表的宿主应使用默认模式。

OpenWork 0.18.83 的回环假模型实测使用手动审批、默认拒绝、两个工具各批准一次，后端只允许并锁定 `echo`，额度为 1。原始版本在 OpenCode 1.18.33 和 2.4.6 都停在搜索结果。仅加入 GET 通知时，两版均出现过下一轮模型请求仍只有 `find_tools` 的情况。加入有上限的刷新等待后，两版各连续三轮完成搜索和原生工具的独立审批，每轮只执行一次 echo 并收到 `confirmed ping`。慢客户端仍可能错过刷新窗口，遇到这种情况可改用 stdio 按需或默认 Hub。测试覆盖服务端和假模型，未验证桌面界面及真实账户。

## 本地验证

```sh
cargo +1.88 test --locked --test mcp
cargo +1.88 build --locked --release
python3 -B tests/mcp_demand.py target/release/magpie-rust --benchmark
python3 -B tests/mcp_demand_sdk.py target/release/magpie-rust
```

[离线测试](../tests/mcp_demand.py) 使用临时 HOME、回环 Hub 和假 stdio 服务。[SDK 演示](../tests/mcp_demand_sdk.py) 需要官方 Python MCP SDK 1.30.0。基准使用三份各含 106 个工具的登记，每种模式独立启动五次。计时从初始化完成后的首个 `tools/list` 请求开始，到完整读取并解析首屏 JSON 为止。字节数仅计 HTTP 响应正文，进程数由假后端启动记录统计。按需搜索单个服务后，仅该服务启动。

macOS 26.5.1 arm64、Rust 1.88.0 release、Python 3.14 的实测结果如下。假工具只包含名称和最小对象 schema。首次搜索的启动成本未计入首屏时延。

| 模式 | 首屏工具数 | JSON 字节 | 时延中位数 | 启动后端数 |
| --- | ---: | ---: | ---: | ---: |
| 默认 | 100 | 5639 | 78.993 ms | 3 |
| 按需 | 1 | 611 | 0.417 ms | 0 |
