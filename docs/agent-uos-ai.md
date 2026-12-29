# UOS AI · 统信 AI 助手

先启动一次 UOS AI 建立模型库，然后退出应用并停用原版 Magpie 对它的同步。需要系统安装 sqlite3，支持命令行参数 -nofollow 和 VACUUM INTO。先启动允许本机免密调用的回环网关。

```sh
magpie-rust plugin add @magpie-community/agent-uos-ai@0.1.1
magpie-rust agent uos-ai preview
magpie-rust agent uos-ai connect
magpie-rust agent uos-ai status
magpie-rust agent uos-ai disconnect
```

接入后重新打开 UOS AI 的模型页，在 magpie 下选择模型。多个网关同时运行时给 preview 和 connect 加上 `--listen 127.0.0.1:端口`。可见模型变化后重新 connect。退出应用后再断开，插件已卸载也能撤销。

- 直接读写 `$XDG_DATA_HOME/deepin/uos-ai-assistant/db/app`，默认数据目录为 `~/.local/share`。只处理已有的、用户目录内的数据库。先检查预览。数据库结构、托管行或目录出现冲突时停止写入。
- 每次实际改动前，将完整数据库备份到 `~/.magpie-rust-uos-ai-backups/`。成功写入后保留最近十份。备份可能含其他服务商凭据，请勿分享。无需执行插件脚本或常驻同步程序。
- 断开只删除本次托管的行。中断后先检查 status，再重试原操作。请勿用整库备份覆盖后续改动。

## English

Start UOS AI once to create its model database. Close it and stop any other Magpie sync before connecting, refreshing or disconnecting. The native adapter checks the original package digest and uses the system sqlite3 CLI with -nofollow and VACUUM INTO. No JavaScript watcher runs.

Use the commands above with a local loopback gateway that permits keyless clients. Pass an explicit --listen address to preview and connect if necessary. Reopen the model page to select a model under magpie. Run connect again when status reports stale. The database path must stay inside your home. If interrupted, check status and retry. Changes to managed rows stop the operation.

Actual writes save a verified full database copy under ~/.magpie-rust-uos-ai-backups/ and rotate to ten copies after success. These may contain credentials. Keep the directory private. Disconnect removes only the managed rows and works without the package.

Tested against the 0.1.1 package and synthetic SQLite databases matching the documented UOS AI 3.4.2 tables. The graphical client has not been verified.
