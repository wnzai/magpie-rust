# Aider · 原版插件接线

适用于提供 `magpie-rust agent aider --help` 的版本。请先安装 Aider 并启动本地 Magpie-Rust 网关。将示例中的 `demo/alpha` 换成已配置的供应商和模型。使用自定义端口时，两条命令都应填写相同的实际地址。

~~~sh
magpie-rust plugin add @magpie-community/agent-aider@0.1.1
magpie-rust agent aider preview --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent aider connect --model demo/alpha --listen 127.0.0.1:8787
magpie-rust agent aider status
~~~

预览只显示计划使用的模型和本地地址。连接后重启 Aider，在未设置项目级覆盖的目录中发一条消息，确认模型能回复并查看网关用量。`configured` 仅表示用户目录里的配置仍然匹配。项目设置、环境变量和命令行参数可能覆盖它。

~~~sh
magpie-rust agent aider disconnect
~~~

只支持常见的顶层 YAML 配置。遇到制表符、混合换行、重复键、缩进歧义或顶层锚点等情况时会拒绝写入。

断开后重启 Aider。即使已移除插件，仍能断开。更换模型前先断开。若手动改过接线项，请先备份配置并核对冲突，程序不会强行覆盖。

## What changes

Install the exact original package above. It remains marked `review_only` for Bun. The built-in Rust adapter verifies its reviewed digest before preview or connect and writes four top-level settings to the home file `~/.aider.conf.yml`. It never runs the package JavaScript, starts Aider or contacts a model. No Bun installation is needed. Use a loopback gateway that accepts local requests without a caller key. The adapter uses the same local placeholder as other clients. It cannot authenticate to a key-required gateway.

| Setting | Example |
| --- | --- |
| model | openai/demo/alpha |
| openai-api-base | http://127.0.0.1:8787/v1 |
| openai-api-key | magpie-rust-local |
| show-model-warnings | false |

The private recovery file `~/.magpie-rust-aider.restore.json` contains the original and applied settings, which can include secrets. Keep it private and in place until disconnect. Writes use mode 0600 on Unix. The separate `.magpie-rust-aider.lock` coordinates concurrent changes and may remain after disconnect. Use the same home throughout. Close editors before changing the binding.

If no other changes occurred, disconnect restores the original bytes or removes the file created by connect. Otherwise it restores the managed keys while keeping unrelated edits. Manual changes to managed keys cause a conflict. The adapter supports a conservative YAML subset. Files with literal tabs, mixed line endings, duplicate keys, ambiguous indentation or multiple YAML documents are refused. Even valid YAML features such as top-level anchors and aliases can be outside the supported subset. Review these manually.

**恢复文件包含原配置，可能有密钥，请勿上传或分享。** 仅使用无需调用方密钥的本地网关。原包仍标记为 `review_only`。接线由 Rust 内置适配器完成，校验指定版本后才允许修改，不会运行包里的 JavaScript，也无需 Bun。
