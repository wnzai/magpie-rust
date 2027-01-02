# Calc → MCP → Claude Code / OpenWork

[English](#english) · [中文](#中文)

## 中文

用真实的社区 Calc 0.1.0 测试本机插件。到第 4 步为止不需要模型、API Key、原版 Magpie 或 Claude 账号。第 5 步在客户端里发消息时可能产生模型费用。

## English

Try the community Calc 0.1.0 plugin locally. Steps 1–4 need no model, API key, original Magpie process or Claude account. Sending a message in the client in step 5 may incur model charges.

### 1 · 准备 / Prepare

在 macOS 或 Linux 的同一个终端依次执行。需要 Magpie-Rust v0.14.0 或更新版本、[Bun](https://bun.sh) ≥ 1.5.0 和 curl。以下命令在全新的临时目录里创建独立配置和项目。仅下载固定版本，不运行安装脚本。

Use one macOS or Linux shell with Magpie-Rust v0.14.0 or later, [Bun](https://bun.sh) ≥ 1.5.0 and curl. This creates a fresh workspace and separate configuration. It downloads a pinned archive without running an installer.

```sh
magpie-rust --version
MP="$(command -v magpie-rust)"
DEMO="$(mktemp -d)" && mkdir "$DEMO/state" "$DEMO/project"
printf '%s\n' "$MP" "$DEMO"
```

确认两行都是绝对路径。若命令失败就停下。Check both paths are absolute. Stop if any command fails.

用同一配置检查 Bun。若缺失或低于 1.5.0，执行下方注释中的 `magpie-rust plugin host setup-bun` 安装私有运行时，再检查一次。

Check Bun with the same configuration. If it is missing or older than 1.5.0, uncomment the setup command to install a private runtime, then repeat the check.

```sh
"$MP" --home "$DEMO/state" plugin host bun --json
# "$MP" --home "$DEMO/state" plugin host setup-bun
```

```sh
curl -fLsS https://registry.npmjs.org/@magpie-community/tools-calc/-/tools-calc-0.1.0.tgz \
  -o "$DEMO/calc.tgz"
"$MP" --home "$DEMO/state" plugin host unpack "$DEMO/calc.tgz" \
  --integrity 'sha512-9qTkmGQcckIfnQSXMxAJsL7L2hvBCJ+eBhMCrOqKnR88EPSS8QiiRgCJJAABX78jSnlAXFsbnjXre+vILz5B0w==' \
  --dir "$DEMO/calc"
"$MP" --home "$DEMO/state" plugin host inspect "$DEMO/calc" --json
```

### 2 · 审阅 / Review

打开 `$DEMO/calc`，逐一检查 `package.json`、`README.md`、`index.mjs` 和 `calc.mjs`，确认依赖和导入。Bun 以你的系统权限运行。摘要只核对内容，不代表代码安全。审阅通过后，将 inspect 的完整 sha256 粘贴到下一条命令的提示里。

Read the four files listed above and review their imports. Bun runs with your OS privileges. A matching digest identifies the files but cannot establish that the code is safe. Only after review, paste the full sha256 reported by inspect at the prompt.

```sh
printf 'Reviewed SHA-256: '
read -r REVIEWED
"$MP" --home "$DEMO/state" plugin host trust --name calc "$DEMO/calc" --sha256 "$REVIEWED"
```

### 3 · 启用并限定客户端 / Enable for one client

每次只选一个客户端。本例用 `claude`。要试 OpenWork，请从第 1 步另开一个目录，把下面的 `CLIENT` 设为 `openwork`，其余命令保持一致。仅执行 enable 不会将工具接入客户端。

Pick one client. For OpenWork, start in a fresh directory and change `CLIENT` to `openwork`. Keep that choice through disconnect. Enabling a plugin alone does not route it to a client.

```sh
CLIENT=claude
"$MP" --home "$DEMO/state" plugin host enable --name calc
```

从 v0.14.1 起，使用下面的简写。旧版请改用折叠区里的命令。只运行其中一条。
Use the shortcut with v0.14.1 or later. For v0.14.0, use the alternative below. Register the route only once.

```sh
"$MP" --home "$DEMO/state" mcp add math --plugin calc --client "$CLIENT"
```

<details>
<summary>v0.14.0</summary>

```sh
"$MP" --home "$DEMO/state" mcp add math --client "$CLIENT" -- \
  "$MP" plugin host mcp --name calc
```

</details>

### 4 · 发现与预览 / Discover and preview

探测会启动已批准的插件，读取工具列表，不调用工具。检查结果中的状态和数量，不能只看退出码。预览不会写入项目。

The probe starts the approved plugin and lists tools without calling them. Check the reported state and count, not just the exit code. Preview leaves the project untouched.

```sh
"$MP" --home "$DEMO/state" mcp doctor --probe math --json
"$MP" --home "$DEMO/state" mcp-client preview "$CLIENT" --project "$DEMO/project"
```

应看到 3 个工具和目标项目路径。若只出现 `exited`，请检查 `bun --version`、下方列表中的插件状态，以及启动客户端的环境能否找到 Bun。若工具列表为空，还要检查登记时的客户端名是否与项目一致。

Expect three tools and the intended project path. For `exited`, check Bun is on the client’s PATH and the local plugin is enabled and unchanged. For an empty list, check the client name in both registrations.

```sh
"$MP" --home "$DEMO/state" plugin host list --json
"$MP" --home "$DEMO/state" mcp list
```

v0.14.1 的 `detail` 可区分未登记、已禁用、源码改变和找不到 Bun。自动化脚本可以使用 `mcp doctor --probe math --json --strict`，探测失败时输出完整结果并返回 1。工具数为零时还需检查客户端范围。
In v0.14.1, `detail` distinguishes missing registrations, disabled plugins, changed files and unavailable Bun. Add `--strict` for a nonzero exit after a failed probe. Check client visibility separately if the tool count is zero.

v0.14.2 起，`plugin_host_missing` 表示原安装路径已失效，`plugin_host_mismatch` 表示使用了另一套程序。先尝试原程序。若确实要切换，检查目标安装并参阅[迁移已有路由](mcp.md#迁移已有路由)。

From v0.14.2, `plugin_host_missing` or `plugin_host_mismatch` means the original executable is missing or differs from the current one. Use the original program or [review the migration steps](mcp.md#move-an-existing-route).

### 5 · 连接与调用 / Connect and call

v0.14.2 起，本例用独立的配置目录保存接线记录。保持相同的临时目录环境，旧版仍将记录存放在系统临时目录。接入、查询与撤销时请保留相同的 `XDG_CONFIG_HOME`。该设置只对单条命令生效。

From v0.14.2, these commands keep the project registration record under `$DEMO/metadata`. Older releases rely on the same system temporary directory. Use the same `XDG_CONFIG_HOME` through disconnect. Each assignment applies to just one command.

```sh
XDG_CONFIG_HOME="$DEMO/metadata" "$MP" --home "$DEMO/state" mcp-client connect "$CLIENT" --project "$DEMO/project"
XDG_CONFIG_HOME="$DEMO/metadata" "$MP" --home "$DEMO/state" mcp-client status "$CLIENT" --project "$DEMO/project"
printf '%s\n' "$DEMO/project"
```

**先确认客户端已批准。** 用 Claude Code 打开上一步打印的项目目录，或在 OpenWork 中打开同一工作区并点 **Reload engine**。即使 `mcp-client status` 显示 `configured`（旧版为 `connected`），也只说明配置已写好。如果 Claude Code 显示 `Pending approval`，请先检查并批准项目中的 MCP 服务。每次调用前再核对工具和参数。

**Check approval in the client.** Open the printed project directory in Claude Code, or open that workspace in OpenWork and select **Reload engine**. Both `configured` and the older `connected` label refer to the file on disk. If Claude Code shows `Pending approval`, review the project server first. Review the tool and arguments before allowing a call.

| 试着问 / Try asking | 工具 / Tool | 核对结果 / Expected result |
| --- | --- | --- |
| 每件 19.90 元，买 3 件减 8 元，实付多少？ / Three items at 19.90 with an 8.00 discount | `math__calc_eval` · `19.9*3-8` | 51.70 |
| 1.5 GiB 是多少 MiB？ / Convert 1.5 GiB to MiB | `math__calc_convert` | 1536 MiB |
| 2028 年 1 月 31 日加一个月是哪天？ / Add one calendar month to January 31, 2028 | `math__calc_date` · `1mo` | 2028-02-29 |

让客户端**调用 Calc**，展开工具记录核对。客户端可能加上服务名前缀。`{"expression":"0.1+0.2"}` 得到的 `3/10` 和 `0.3` 是同一个结果的精确分数与小数表示。只看到聊天中的答案，无法确认工具执行过。

Ask the client to **use Calc** and inspect the tool result. The client may prefix the tool name. For `{"expression":"0.1+0.2"}`, the exact fraction `3/10` and decimal `0.3` express the same number. A chat answer alone cannot confirm a tool call.

### 6 · 撤销 / Disconnect

先关闭测试项目。依次撤销接线、移除路由、禁用并注销本机插件。保留临时目录供核对，确认无用后自行清理。插件切换与回退见[版本管理](plugin-host.md#switch-versions-without-updating-magpie-rust--单独更新与回退)。

Close the test project, disconnect the client, remove the route and unregister the plugin. The temporary directory stays available for inspection. See [version switching](plugin-host.md#switch-versions-without-updating-magpie-rust--单独更新与回退) for updates and rollback.

```sh
XDG_CONFIG_HOME="$DEMO/metadata" "$MP" --home "$DEMO/state" mcp-client disconnect "$CLIENT" --project "$DEMO/project"
"$MP" --home "$DEMO/state" mcp remove math
"$MP" --home "$DEMO/state" plugin host disable --name calc
"$MP" --home "$DEMO/state" plugin host uninstall --name calc
```
