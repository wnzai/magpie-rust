# 原版 Magpie 插件与 Magpie-Rust 共存 / Using original Magpie plugins with Magpie-Rust

[中文](#中文) · [English](#english) · [Upstream sources](#upstream-sources)

## 中文

原版 Magpie 继续负责插件加载、登录、模型列表和实际请求。Magpie-Rust 通过原版的本机 HTTP 网关转发到你指定的模型。每条路由只对应一个完整模型 ID。插件本身、登录文件、原版配置和现有客户端绑定都无需迁移。

### 查看插件

```sh
magpie-rust plugin list --json
# 原版使用便携或自定义目录时
magpie-rust plugin list --dir /path/to/original-magpie --json
```

默认读取 `$XDG_CONFIG_HOME/magpie` 或 `~/.config/magpie`。显式 `--home DIR` 使用 `DIR/.config/magpie`，`--dir` 优先。清单中的 `enabled` 来自 `plugins.json` 的 `off`，`auto_update` 是插件设置。可选的 `plugin-providers.json` 提供上次记录的供应商 ID 和 `signed_in`。缓存可能过期，空列表也可能表示没有缓存。插件名可能经过缩写或隐藏，`kind` 只依据文件后缀提示中间件或钩子。命令不会读取登录文件、打印插件选项或执行插件。

### 显式添加和撤销

先在原版中确认插件已启用、登录可用、供应商 ID 正确。原版默认地址为 `127.0.0.1:3425`，可由设置或 `MAGPIE_ADDR` 覆盖。请使用自己信任的原版实例，并确认它只监听回环地址。以下示例假设原版已经运行，模型 ID 为 `laboratory/smoke/echo`。替换为你发现的完整 ID。

```sh
gateway=http://127.0.0.1:3425
model=laboratory/smoke/echo
magpie-rust plugin discover --gateway "$gateway" --json
magpie-rust plugin add --gateway "$gateway" --model "$model" --dry-run
magpie-rust plugin add --gateway "$gateway" --model "$model"
magpie-rust plugin routes --json
magpie-rust up --listen 127.0.0.1:8787
curl -sS http://127.0.0.1:8787/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"plugin/laboratory/smoke/echo","messages":[{"role":"user","content":"hello"}]}'
```

已在运行的新版 Rust 网关会重新读取注册表。客户端使用 `plugin/<原版完整 ID>`，原版收到原始 ID。添加 `"stream":true` 可请求 SSE。删除只匹配指定网关和模型，即使原版已退出也能执行。

```sh
magpie-rust plugin remove --gateway "$gateway" --model "$model" --dry-run
magpie-rust plugin remove --gateway "$gateway" --model "$model"
```

### 认证与限制

- 原版默认接受本机请求。默认使用固定的 `Bearer magpie`。如果原版要求本机鉴权，请在运行发现、添加和启动网关的环境中设置专用变量，例如 `MAGPIE_PLUGIN_LOCAL_KEY`，并给 `discover` 和 `add` 增加 `--key-env MAGPIE_PLUGIN_LOCAL_KEY`。只保存变量名。支持原版 `local-…` 和 `sk-magpie-…` 密钥。不要把密钥作为命令行参数。若网关进程缺少变量，路由拒绝请求。
- 只接受显式 `http://127.0.0.1:端口` 或 `http://[::1]:端口` 等数字回环地址。使用独立端口，关闭 Rust 的 LAN 共享。请求不使用代理，不跟随重定向。插件路由不转发客户端认证头、Cookie、自定义头或查询参数。仍需信任本机服务及其插件，因为它们能看到请求内容并控制响应。
- `discover` 和 `add`（含预览）会向指定原版请求 `GET /v1/models`。清单会包含普通供应商，不能证明某个模型由插件提供。原版可能在列出模型时运行插件或访问供应商。Rust 端只访问指定回环地址。请在原版确认供应商归属及路由设置，避免让原版再指向 Rust。
- 只接受供应商限定的普通模型 ID，保留内部斜杠。忽略裸模型、组、自动路由和不支持的字符。添加时再次检查列表。重复 ID、同名供应商 `plugin` 和已有绑定冲突时拒绝写入。只写标准 `magpie-rust` 配置目录下的 `magpie.json`。预览不会写入。更换网关时先显式删除，再添加。
- 支持 `POST /v1/chat/completions`、`POST /v1/responses`、`POST /v1/messages` 及对应的 SSE。新增路由时，若目录明确标注上游协议，Rust 可以在 Messages 与 Chat 之间、Messages 与 Responses 之间双向转换请求和响应。具名调用方使用 Responses 转 Messages 时应传入完整历史，不能引用共享的本地会话。Responses 客户端也可连接明确声明 Chat 的插件，需发送完整历史。其他组合保留原端点。旧路由没有协议标记，需要先解除客户端绑定再移除并重新添加路由，才能启用该转换。Rust 应用现有请求限制、隐私设置、流检查和用量记录。原版仍负责内部路由、账号、更新及插件行为。中间件、请求钩子、工具、面板、后台任务和本地服务必须留在原版，且只会影响经过原版的请求。该命令不提供插件安装、登录、更新或原版管理。
- 同一 ID 可能随着原版配置或插件更新改变行为。Rust 不会自动切换到其他模型。原版断开时返回网关错误，删除后的路由会被拒绝。升级 Rust 后若后台仍在运行旧版本，请先重启它。

## English

Keep the original Magpie host running. It loads plugins, handles sign-in, lists models and serves each request. Magpie-Rust forwards an explicitly selected model to that local gateway. Each route selects one complete model ID. Existing client bindings and original Magpie settings need no migration.

### Inspect installed plugins

```sh
magpie-rust plugin list --json
magpie-rust plugin list --dir /path/to/original-magpie --json
```

The default directory is `$XDG_CONFIG_HOME/magpie` or `~/.config/magpie`. With `--home DIR`, use `DIR/.config/magpie`. An explicit `--dir` takes priority. The `enabled` and `auto_update` fields describe the settings in `plugins.json`. Optional `plugin-providers.json` metadata reports the last known provider IDs and sign-in flags. These can be stale or absent. Names may be abbreviated or hidden. Middleware and hook labels are filename hints. Inventory reads neither login files nor plugin source, and omits plugin options.

### Select and undo a route

Check the plugin, account and provider in the original app first. The default gateway is `127.0.0.1:3425`, subject to settings or `MAGPIE_ADDR`. Use a trusted instance bound to loopback. Replace the example ID with an exact result from discovery.

```sh
gateway=http://127.0.0.1:3425
model=laboratory/smoke/echo
magpie-rust plugin discover --gateway "$gateway" --json
magpie-rust plugin add --gateway "$gateway" --model "$model" --dry-run
magpie-rust plugin add --gateway "$gateway" --model "$model"
magpie-rust plugin routes --json
magpie-rust up --listen 127.0.0.1:8787
curl -sS http://127.0.0.1:8787/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"plugin/laboratory/smoke/echo","messages":[{"role":"user","content":"hello"}]}'
```

A running gateway with this feature reloads the registry. Clients use `plugin/<original ID>`. The original host receives the complete ID, including any nested slashes. Add `"stream":true` for SSE. Removal matches the gateway and model and works offline.

```sh
magpie-rust plugin remove --gateway "$gateway" --model "$model" --dry-run
magpie-rust plugin remove --gateway "$gateway" --model "$model"
```

### Authentication and limits

- The original gateway accepts local requests by default. The bridge sends `Bearer magpie` unless you specify a key. For a protected original gateway, set a dedicated environment variable such as `MAGPIE_PLUGIN_LOCAL_KEY` for discovery, addition and the Rust gateway process. Pass `--key-env MAGPIE_PLUGIN_LOCAL_KEY` to both `discover` and `add`. Only the variable name is saved. Use an original `local-…` or `sk-magpie-…` key. Keep secrets out of arguments. A missing variable in the running gateway rejects the request.
- Use explicit numeric HTTP loopback origins with ports, such as `http://127.0.0.1:3425` or `http://[::1]:3425`. Use distinct ports and keep Rust LAN sharing off. The bridge bypasses proxies, refuses redirects and drops incoming credentials, cookies, custom headers and query parameters. Trust the local service and its plugins with the request and response.
- Discovery and addition, including previews, request `GET /v1/models` from the selected address. The catalog includes ordinary providers. Confirm plugin ownership and routing in the original host. That host may run plugins or contact providers while listing models. Magpie-Rust itself contacts only the selected loopback address. Avoid configuring the original host to route back to Rust.
- Select a qualified provider/model ID. Bare names, groups, automatic routes and unsupported characters are excluded. Addition checks the catalog again. Duplicate routes, a provider named `plugin` and conflicting bindings prevent writes. Changes use `magpie.json` in the standard `magpie-rust` configuration directory. Previews are read-only. To move a route, explicitly remove it and add it again.
- Use `POST /v1/chat/completions`, `POST /v1/responses` or `POST /v1/messages` according to the model. All three support SSE. For newly added routes with explicit catalog protocol metadata, Rust translates requests and replies between Messages and Chat, and between Messages and Responses, in either direction. Named callers using Responses against Messages models must supply full history instead of referencing shared local sessions. Responses clients can also use explicitly declared Chat plugins with full history. The bridge converts text and function calls, requests streamed usage, and rejects ambiguous tool names, stored histories and unsupported options. Chat cannot return sealed reasoning. Other routes keep their original endpoint. To enable this for an older route without protocol metadata, unbind its clients, remove the route and add it again. Existing request limits, privacy settings, stream validation and usage accounting apply. The original host controls its own routing, accounts and plugin updates. Middleware, hooks, tools, panels, background tasks and local services require the original host and only act on traffic through it. Installation, sign-in, updates and administration remain with original Magpie.
- The original host can change behavior under the same model ID after an update. Rust never selects a replacement model. A disconnected host produces a gateway error. A removed route rejects stale requests. Restart an older background gateway after upgrading.

## Upstream sources

Checked against [yetone/magpie at ba1603f](https://github.com/yetone/magpie/tree/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34).

- [Plugin reference](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/docs/reference.md#plugins) and [inventory format](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/internal/plugin/store.go)
- [Cached provider data](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/internal/plugin/providers.go) and [provider ID rules](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/internal/provider/plugins.go)
- [Gateway model catalog](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/internal/gateway/gateway.go), [listen settings](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/internal/settings/settings.go) and [local authentication](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/internal/gateway/localkey.go)

### zycode 0.2.0

Start zycode once to initialize its directory. Close it before making changes. Use a visible model on a loopback gateway that allows requests without local caller keys.

```sh
magpie-rust plugin add @magpie-community/agent-zycode@0.2.0
magpie-rust agent zycode preview --model demo/alpha
magpie-rust agent zycode connect --model demo/alpha
magpie-rust agent zycode status
magpie-rust agent zycode disconnect
```

The native adapter checks the installed digest. It edits four single-line settings in the plain `[model]` table in `agent.toml` and adds one public placeholder to `local.env`. No JS watcher or control file is needed. It refuses existing Magpie state and occupied placeholder names. Disconnect the original bridge first. Other env values are never copied into the recovery record. Keep that private record safe because it contains the original TOML.

The directory must already exist under your home without symlinks. Priority is `ZYCODE_HOME`, `PI_HOME`, then `~/.zycode` and finally `~/.pi-python`. Disconnect **before** migrating directories. If the path changes, point ZYCODE_HOME back to the original directory before disconnecting. After an interrupted write, retry disconnect to recover. Conflicting manual edits block writes. Restart zycode after changes.

### zycode 接入与撤销

先启动一次 zycode 建立目录，退出后再按上例接入。选择可见模型，本机回环网关需允许免密调用。
适配器核对原包摘要，修改 agent.toml 中普通 [model] 表的四项设置，并向 local.env 添加一行公开占位符。无需后台脚本。若已有原版连接、旧版记录或同名变量，请先用原工具断开。恢复记录不复制其他环境变量，但含原始 TOML，请妥善保管。

按 ZYCODE_HOME、PI_HOME、已有的 ~/.zycode、已有的 ~/.pi-python 顺序选目录。只使用用户目录内没有符号链接的现有路径。迁移前先断开。若已切换路径，请将 ZYCODE_HOME 指回原目录再断开。中断后可重试 disconnect，手动修改托管值时会停止写入。改动后请重新启动客户端。

### Nowledge Mem 0.1.2 · local service only

Install the reviewed local archive with `magpie-rust plugin add /path/to/agent-nowledge-mem.tgz`. The native adapter checks the unpacked SHA-256 `403de1e6505512e09bac75d10383d654057eea11e4a8f534732ede8e52e9f7a6` for preview and connect. Use an enabled Nowledge HTTP service on a dedicated 127.0.0.1 port. The adapter accepts loopback services only and never discovers ports or contacts external services. Use a separate loopback gateway with a visible model and optional local keys.

```sh
magpie-rust agent nowledge-mem preview --service 127.0.0.1:19191 --model demo/alpha
magpie-rust agent nowledge-mem connect --service 127.0.0.1:19191 --model demo/alpha
magpie-rust agent nowledge-mem status --service 127.0.0.1:19191
magpie-rust agent nowledge-mem disconnect --service 127.0.0.1:19191
```

Preview reads the local service's remote LLM config without writing. Connect owns only `magpie:nowledge-agent` and the default, AI Now and background model pairs. The adapter enables remote mode on connect and restores its previous value on disconnect. Keep the service exclusive during edits because its API lacks conditional writes. A private journal in the selected home records each pending change before POST. Retry the same command after interruption. On drift, restore the expected assignment manually and retry. Finish an interrupted disconnect before reconnecting.

[Kimi Work role budgets](kimi-work.md) · Optional per-role Chat endpoints and local input estimates.
