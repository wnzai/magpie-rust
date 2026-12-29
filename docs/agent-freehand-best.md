# FreeHand and Best Agent · 接入与恢复

启动允许本机免密访问的网关。把示例端口和模型换成实际值。先退出客户端，接入后再开新会话。这些命令核验已审阅的插件摘要，不执行插件脚本。

Use a local gateway without mandatory caller keys. Substitute the actual model and address. Close the client before changing settings, then start a new session.

~~~sh
magpie-rust plugin add @magpie-community/agent-freehand@0.1.3
magpie-rust agent freehand preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent freehand connect --model demo/alpha --listen 127.0.0.1:8787
MAGPIE_GATEWAY_KEY=magpie-freehand freehand
~~~

FreeHand uses a dedicated `connections.magpie` profile in `~/.freehand/config.json`. The last line is a POSIX shell example for the public loopback marker, required for Claude models. No login file or shell profile is changed. A custom `FREEHAND_HOME` must match the reviewed directory.

FreeHand 的独立连接不会替换原有连接。Claude 模型需要最后一行的临时环境变量，使用公开的本地占位值即可。不要填入真实密钥。没有修改登录文件，也没有安装启动脚本。

~~~sh
magpie-rust plugin add @magpie-community/agent-best-agent@0.1.0
magpie-rust agent best-agent preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent best-agent connect --model demo/alpha --listen 127.0.0.1:8787
best-agent run --no-workspace Hello
~~~

Best Agent reads `~/.best-agent/provider.json`. Restart after connecting. The adapter temporarily clears conflicting credential references and model limits. The example prompt can incur charges on your selected provider.

Best Agent 接入期间会暂时清空旧凭据引用及冲突的模型限制。示例请求可能产生费用。下列命令按需选择，恢复记录可能包含原始配置中的密钥，请勿分享。

~~~sh
magpie-rust agent freehand status
magpie-rust agent freehand disconnect
magpie-rust agent best-agent status
magpie-rust agent best-agent disconnect
~~~

Disconnect restores the managed settings and retains unrelated edits. Keep recovery records private. Neither command synchronizes MCP servers or skills.
