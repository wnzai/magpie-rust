# Catalog-seeded agents / 目录型 Agent

Magpie-Rust includes reviewed, static Rust adapters for **Cowork**, **Junie**, **nanobot** and **UEBox**.
The adapters never execute a package's JavaScript or its npm scripts. They read the
local gateway catalog and write the native files consumed by each client.

Magpie-Rust 为 **Cowork**、**Junie**、**nanobot** 和 **UEBox** 提供经过审核的纯 Rust 适配器。适配器不会执行
社区包 JavaScript 或 npm 脚本，只读取本地网关模型目录，并写入客户端真正读取的原生文件。

## Cowork

```sh
magpie-rust agent cowork preview --model PROVIDER/MODEL
magpie-rust agent cowork connect --model PROVIDER/MODEL
magpie-rust agent cowork disconnect
```

Connect updates `~/.codely/ide-settings.json` and seeds `~/.codely/settings.json`
with the complete advertised model list and the `magpie` provider. Existing custom
models remain intact. Disconnect restores both files after checking that managed
bytes were not changed.

连接会更新 `~/.codely/ide-settings.json`，并把完整模型目录和 `magpie` provider 写入
`~/.codely/settings.json`，不会删除已有自定义模型。断开前会检查受管理内容未被修改，
然后恢复两个文件。

## Junie

```sh
magpie-rust agent junie preview --model PROVIDER/MODEL
magpie-rust agent junie connect --model PROVIDER/MODEL
magpie-rust agent junie disconnect
```

Connect writes `~/.junie/magpie/connection.json`, one native profile per model in
`~/.junie/magpie/models/`, the discovery path in `~/.junie/config.json`, and the
launch selector in `~/.junie/settings.json`. Generated profiles use stable IDs and
are removed on disconnect only when their contents are unchanged.

连接会写入 `~/.junie/magpie/connection.json`、`~/.junie/magpie/models/` 下的每个原生模型
配置、`~/.junie/config.json` 的发现路径和 `~/.junie/settings.json` 的启动模型。生成的
配置使用稳定 ID，断开时仅在内容未变化的情况下删除。

## nanobot and UEBox

```sh
magpie-rust agent nanobot connect --model PROVIDER/MODEL
magpie-rust agent uebox connect --model PROVIDER/MODEL
magpie-rust agent nanobot disconnect
magpie-rust agent uebox disconnect
```

These adapters write only the reviewed link files at `~/.config/magpie-nanobot/connection.json`
and `~/.config/magpie/uebox-link.json`. The plugin hosts merge those links into each client's
native configuration. Disconnect restores the link file transactionally and refuses a conflict.
The adapters do not run nanobot, UEBox, Node, Bun, Library synchronization, or background polling.

这两个适配器只写审核过的链接文件 `~/.config/magpie-nanobot/connection.json` 和
`~/.config/magpie/uebox-link.json`，插件宿主再把链接合并到客户端原生配置。断开会事务性
恢复链接文件，发现冲突时拒绝写入。适配器不会启动 nanobot、UEBox、Node、Bun，也不会执行
资源库同步或后台轮询。

Both adapters use the isolated `--home` root, owner-only writes, and a lock per
agent. Keep the client closed while connecting or disconnecting.

两个适配器都使用隔离的 `--home` 根目录、仅所有者可读写的文件以及每个 Agent 的锁。
连接或断开时请关闭客户端。

## Before connecting / 接入前

```sh
magpie-rust plugin add @magpie-community/agent-cowork@0.1.1
magpie-rust plugin add @magpie-community/agent-junie@0.1.0
magpie-rust plugin add @magpie-community/agent-nanobot@0.1.2
magpie-rust plugin add @magpie-community/agent-uebox@0.1.3
```

Choose the package for your client. Use the default home paths and a visible model.
Run `magpie-rust agent junie status` or `magpie-rust agent cowork status` to check the files.
After a catalog change, disconnect and reconnect. After an interrupted write, disconnect to recover.
Unrelated preferences survive. Changes to managed lists, launch fields or profiles block recovery
until reconciled. Junie custom profiles do not enable native ECO.

按客户端选择原包，使用默认目录和可见模型。上面的 status 命令可核对文件。
目录变化时请先断开再接入，中断后也可用 disconnect 恢复。其他设置会保留。
手改托管列表、启动字段或生成的配置会阻止恢复，请先核对。Junie 自定义模型不启用原生 ECO。
