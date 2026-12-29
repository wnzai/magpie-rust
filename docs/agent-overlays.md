# Antigravity CLI and MeowCode

Use a loopback gateway with local caller keys optional. Replace demo/alpha with a visible model. Add --listen 127.0.0.1:PORT to preview and connect when several gateways run. These adapters check the installed package digest and write JSON without running plugin JavaScript.

## Antigravity CLI

Install agy separately and put it on PATH. Start the gateway first.

```sh
magpie-rust plugin add @magpie-community/agent-agy@0.2.1
magpie-rust agent agy preview --model demo/alpha
magpie-rust agent agy connect --model demo/alpha
magpie-rust agent agy status
magpie-rust agent agy run -- -p "Hello"
magpie-rust agent agy disconnect
```

Only the launched process gets the loopback Gemini endpoint and public placeholder. Plain agy and remote-control keep their usual environment. The overlay at ~/.gemini/antigravity-cli/magpie-settings.json includes custom models from settings.json outside the magpie/ namespace. Treat it as private. The original file stays untouched. Select a variant such as demo/alpha:high when the model lists two or more supported effort levels.

## MeowCode 1.3.0+ on Windows

```powershell
magpie-rust plugin add @magpie-community/agent-meowcode@0.1.0
magpie-rust agent meowcode preview --model demo/alpha
magpie-rust agent meowcode connect --model demo/alpha
magpie-rust agent meowcode status
```

Restart MeowCode. To undo, close it, run `magpie-rust agent meowcode disconnect` and restart. The adapter manages only magpie.json under %APPDATA%\MeowCode\agent. Keep APPDATA inside your home and unchanged until disconnect.

For either client, repeat connect to refresh stale settings. If managed values conflict, review the file and restore those values before disconnect. Keep other user edits. Disconnect works without the package.

## 中文说明

先启动仅监听本机回环、允许本地免密调用的网关。将示例中的 demo/alpha 换成客户端可见的模型。多网关时给 preview 和 connect 加上 --listen 指定地址。两个适配器都会核对原包摘要，只写 JSON。

- Antigravity CLI 需单独安装。通过上面的 run 命令启动，网关地址和占位密钥只传给本次进程。直接运行 agy 或使用 remote-control 仍沿用原环境。独立配置会复制原设置中 magpie/ 之外的自定义模型，请妥善保管。原 settings.json 保持不动。模型支持至少两个推理档位时可用 demo/alpha:high 选档。
- Windows 上的 MeowCode 需要 1.3.0 或以上版本。接入后重启。撤销时先退出，执行 `magpie-rust agent meowcode disconnect` 再重启。仅管理上面目录中的 magpie.json。断开前保持 APPDATA 在用户目录内且路径不变。
- status 显示 stale 时重新 connect。遇到冲突先核对并还原手改的托管字段。其他新增设置会保留，删除插件后仍能断开。
