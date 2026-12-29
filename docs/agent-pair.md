# PiG and Pine · 接入与恢复

先启动本地网关。以下命令使用示例模型和端口，请替换为该客户端可见的模型和网关的实际地址。首次运行前关闭客户端，避免它同时保存配置。

Start the loopback gateway and close the client before changing settings. Substitute an available model and your gateway address. Each adapter checks the installed package digest without running the agent JavaScript. The gateway must allow local requests without a mandatory caller key.

~~~sh
magpie-rust plugin add @magpie-community/agent-pig@0.1.2
magpie-rust agent pig preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent pig connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent pig status
~~~

~~~sh
magpie-rust plugin add @magpie-community/agent-pine@0.1.0
magpie-rust agent pine preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent pine connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent pine status
~~~

| Client | Provider catalog | Startup selection |
| --- | --- | --- |
| PiG | `~/.pig/agent/models.json` | `~/.pig/agent/settings.json` uses `defaultProvider=magpie` and `defaultModel=demo/alpha` |
| Pine | `~/.pine/models.json` | `~/.pine/pine.json` uses `defaults.model=magpie/demo/alpha` |

Restart the client and open a new session. Both adapters use Responses and a snapshot of the client-specific model catalog. Repeat connect to refresh it. Existing Magpie providers are never claimed. Pine uses its default paths. Skills are not synced. For PiG, a nonempty `PIG_CODING_AGENT_DIR` overrides the agent directory. Otherwise PiG uses `PIG_HOME/agent`, then `XDG_CONFIG_HOME/pig/agent`, then the default. Use the same environment when disconnecting. Shared Pi state and paths outside the selected home are refused.

重启客户端并新建会话。两端使用 Responses 协议，目录随接入更新，模型变化后再次接入即可刷新。不覆盖已有 magpie 供应商，不同步 Pine 技能。PiG 会依次识别 PIG_CODING_AGENT_DIR、PIG_HOME 和 XDG_CONFIG_HOME。断开时请保持相同目录。共享 Pi 目录或主目录之外的路径会被拒绝。

## Disconnect · 断开

~~~sh
magpie-rust agent pig disconnect
magpie-rust agent pine disconnect
~~~

Run only the command for the client you want to restore. Both files are checked before writing. Changes to managed values stop the operation. Unrelated edits are kept. After an interruption, retry disconnect. If either file contains unexpected edits, review both files before retrying. Keep the private recovery record in your home directory safe. It may contain original keys.

按需执行对应的断开命令。两份文件会一起检查，手改托管值会中止操作，其他设置保留。写入中断后可重试断开。若发现意外改动，请先核对两个文件。主目录的恢复记录可能包含原有密钥，请勿分享。
