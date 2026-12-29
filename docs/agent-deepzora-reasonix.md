# Deepzora 和 Reasonix Desktop

适用于 macOS/Linux 上使用全局配置的客户端。先启动无需本地调用方密钥的回环网关，把下面的模型和端口替换成实际值。两个包都声明了 main，内置适配器检查包名、版本、入口和整个源码目录的摘要。无需执行包中的 JavaScript。

~~~sh
magpie-rust plugin add @magpie-community/agent-deepzora@0.2.1
magpie-rust agent deepzora preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent deepzora connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent deepzora status
~~~

Reasonix Desktop 使用以下命令。

~~~sh
magpie-rust plugin add @magpie-community/agent-reasonix-desktop@0.1.1
magpie-rust agent reasonix-desktop preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent reasonix-desktop connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent reasonix-desktop status
~~~

退出客户端后再连接。适配器直接更新以下文件，添加名为 `magpie-agent` 的 OpenAI 提供商、设置 `default_model`，并在已有的 `desktop.provider_access` 数组中加入该提供商。两个客户端均允许无密钥的回环地址，适配器不写密钥，不需要设置环境变量，也不修改 `.env`。用量按客户端专属的网关路径归属，请检查项目设置和启动参数是否覆盖全局选择。若 `DEEPZORA_HOME` 或 `REASONIX_HOME` 指向其他目录，命令会拒绝操作。支持标准的 `[[providers]]` 表数组。内联提供商数组、同名提供商或受管字段冲突均会阻止写入。

Deepzora 会列出该客户端可见的模型，Reasonix 只列出所选模型。目录或网关地址变化后，若 status 显示 stale，请用当前可见的模型和地址重新 connect。configured 表示配置文件一致，实际请求可在网关用量里按客户端查看。测试覆盖原包解包、原生配置和模拟上游回环，未启动真实桌面应用。

~~~sh
magpie-rust agent deepzora disconnect
magpie-rust agent reasonix-desktop disconnect
~~~

断开时恢复原选择，保留其他提供商和后续无关修改。若发生冲突，请检查受管字段再重试。用户目录中的恢复记录包含原始配置，注意保密。退出客户端后重启。


## English

Close the client and stop any existing Magpie sync for the same client. Install the pinned package above and preview the change before connecting. Use a visible model and a loopback gateway with optional local caller keys. These adapters write the native global config.toml directly. No JavaScript, environment key or background watcher is needed. Project settings, CLI overrides and existing sessions can take precedence. Use a new session after connecting.

Deepzora exposes the visible catalog. Reasonix Desktop 1.x exposes the selected model. Repeat connect when status reports stale. Disconnect restores your prior selection. Manual changes to managed settings block writes. The recovery file contains the original configuration and must remain private. Reasonix Studio 2.x is outside this adapter.

Verified with Deepzora CLI 0.0.17 and Reasonix CLI 1.39.11 against a synthetic loopback service. Reasonix may migrate older global files to schema 13 on startup. Disconnect keeps the upgraded file, restores the old selection and removes only the managed provider. Reasonix itself may reformat or drop comments during migration. Keep a separate copy of a legacy file if its formatting matters.

实测 Deepzora CLI 0.0.17 和 Reasonix CLI 1.39.11 均可调用本地模拟服务。Reasonix 启动时可能把老配置升级到版本 13。断开会保留升级后的文件，恢复原选择并移除托管服务商。客户端自身升级时可能重排或删除注释，需要原排版时请另存旧文件。
