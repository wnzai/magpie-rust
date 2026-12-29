# ChatCut 与 OpenFish / ChatCut and OpenFish

安装已审阅的原包后，先启动本地网关。把示例中的地址和模型换成实际回环地址和该客户端可用的模型。接入只静态核对包摘要并编辑 JSON。只支持无需强制调用密钥的回环网关。

Install the reviewed packages and start the local gateway. Substitute its loopback address and a model available to each client. The adapters verify the installed package digest and edit plain JSON without executing JavaScript. The gateway must allow local requests without a mandatory caller key.

~~~sh
magpie-rust plugin add @magpie-community/agent-chatcut@0.1.0
magpie-rust plugin add @magpie-community/agent-openfish@0.1.0
magpie-rust models
magpie-rust agent chatcut preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent chatcut connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent openfish preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent openfish connect --model demo/alpha --listen 127.0.0.1:8787
~~~

## ChatCut

ChatCut Desktop 0.9.17 及以上版本在 Agent 菜单选择 Magpie，开始新会话。已有会话保留自身模型选择。仅写入 `~/.config/chatcut/magpie.json` 的 `version`（1）、`model`（完整模型 ID）、`contextWindow`（上下文未知时为 null）、`baseUrl` 和 `apiKey`。Codex 登录和会话文件不参与接入。

In ChatCut Desktop 0.9.17 or later, choose Magpie in the Agent menu and start a new session. Existing chats keep their own model selections. Only `~/.config/chatcut/magpie.json` is edited. It stores version 1, the full model ID in `model`, the known context size or null in `contextWindow`, `baseUrl` and `apiKey`. ChatCut uses its own Codex harness.

## OpenFish

重启 OpenFish 后读取 `~/.openfish/config.json`。插件固定使用这个路径，若 `OPENFISH_HOME` 为空或指向其他目录，命令将停止，不写入配置。宠物单独的 `pet.json` 优先。接入将 `provider.id` 设为 `custom`，`model` 和 `utilityModel` 均写完整模型 ID。已知输入能力时同步 `vision`。为避免旧配置覆盖路由或泄露请求头，临时将 `activeProfile`、`utilityProfile`、`headers` 设为 null。除 `baseUrl`、`apiKey` 外，只替换 `provider.keys` 的 `custom@主机:端口` 对应项。HTTP 80 省略端口。更换地址时恢复旧槽，断开时恢复原有自定义服务、密钥、请求头及 profile。

Restart OpenFish to load `~/.openfish/config.json`. An empty or mismatched `OPENFISH_HOME` stops the command before any configuration changes. A per-pet provider in `pet.json` wins. The adapter sets `provider.id` to `custom`, writes the full ID to both `provider.model` and `provider.utilityModel`, and sets `vision` when input modalities are known. It sets `activeProfile`, `utilityProfile` and `headers` to null to prevent overrides or sending old headers. Alongside `baseUrl` and `apiKey`, it updates just one entry in `provider.keys`, named `custom@host:port` with port 80 omitted for HTTP. Changing addresses restores the old slot. Disconnect restores prior custom settings, keys, headers and profiles.

## 刷新与撤销 / Refresh and disconnect

~~~sh
magpie-rust agent chatcut status
magpie-rust agent openfish status
magpie-rust agent chatcut disconnect
magpie-rust agent openfish disconnect
~~~

两者分别使用 `/agent/chatcut/v1` 和 `/agent/openfish/v1` 归属用量，网关会移除公开占位符 `magpie-chatcut` 或 `magpie-openfish`。模型或地址变化后重新执行 connect。若 status 显示 conflict，先恢复手改的托管字段。其他字段的修改会保留。恢复记录 `~/.magpie-rust-{chatcut,openfish}.restore.json` 含原配置，可能含私密信息，请勿分享。

Usage follows the paths `/agent/chatcut/v1` and `/agent/openfish/v1`. The gateway strips the public placeholders `magpie-chatcut` and `magpie-openfish`. Repeat connect to change the model or address. If status reports conflict, put edited managed fields back before refreshing or disconnecting. Unrelated edits survive. Keep the recovery files `~/.magpie-rust-{chatcut,openfish}.restore.json` private because they include the original configuration.

验证覆盖真实原包、配置文件和本地 HTTP 回环。桌面应用操作由测试模拟。 / Tests use original archives, real configuration files and loopback HTTP with simulated clients.

OpenFish 启动时会清理空的配置项。断开时允许它省略已清空的两个配置方案和请求头，若你改填了新值则停止恢复。环境变量可能优先于文件设置，命令只列出变量名。

OpenFish removes empty profile and header fields on startup. Disconnect accepts those omissions and stops if the fields have new values. Environment overrides are reported by name only.
