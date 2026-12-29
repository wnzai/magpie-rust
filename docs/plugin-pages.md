# Offline plugin pages · 离线插件页面

## 用原版「用量速览」查看本地统计

需要 `magpie-rust plugin host page --help` 可用的版本。此示例不需要 Bun。先下载原包，查看输出中的 `source.path`、`source.sha256` 及所需权限。检查 HTML、脚本和样式表。摘要只能确认内容一致，不能判断代码是否可信。

~~~sh
magpie-rust plugin add @magpie-community/page-usage@0.1.3 --json
~~~

请使用上面的包名安装。传入本地路径只做检查，不会把文件安装到插件目录。每日用量卡需要单独授权，见下文。

在自己的私人目录中运行下一条命令。把 `DIGEST` 换成审阅过的 64 位摘要，使用新的文件名。

~~~sh
magpie-rust plugin host page --sha256 DIGEST --output usage.html --lang zh --allow-usage-summary
~~~

用浏览器打开 `usage.html`，可以切换今天、近 7 天、近 30 天，并按 Token、调用次数或费用排序。内容固定在导出时，重新生成可更新数据。页面设置只在当前页面有效。已导出的文件不会随卸载消失，使用后可自行删除。

**用量授权仅限本次导出。** 省略 `--allow-usage-summary` 时不会读取账本，速览页会提示无法读取。授权还要求插件声明 `usage:summary`。导出文件包含用量和模型名，请勿公开。浏览器会在允许脚本运行的隔离框架内执行插件代码，请只打开你信任的页面。

## Export the original Usage glance page

Use the exact registry name shown above. Local paths only inspect files in place. Daily aggregates use a separate permission, described below. Use the two commands above with `--lang en` for English. Replace `DIGEST` with the reviewed `source.sha256` from the install report. Inspect the source files before opening any export. No Bun or background service is needed. Choose a new file in a private directory. Existing files are never replaced.

The HTML snapshot includes package defaults and local scripts and styles. The page runs inside an opaque-origin iframe with only `allow-scripts`. The content policy blocks direct fetches and external scripts. The host provides no parent RPC or gateway credentials. This browser boundary applies only to the page. Bun workers run with your OS privileges.

Only `--allow-usage-summary` together with a declared `usage:summary` permission includes aggregated usage and up to 20 model names per period. Omit it to export without reading usage. Keep the snapshot private and delete it separately when finished. Re-export to refresh data. Option changes last until reload.

This supports self-contained static pages with quoted local asset paths and the standard `_magpie/bridge.js` reference. It does not run page services, write live settings, mount panels in the desktop app or implement arbitrary plugin actions. Unsupported reads fail. Review script behavior even when the package digest matches.

The page reads only the current local `usage.jsonl`. Today starts at midnight UTC. The other windows cover the preceding 7 or 30 days. Rotated or reset history is absent, and unpriced calls contribute no known cost. The exporter refuses incomplete records or logs above 8 MiB or 8,192 entries instead of reporting partial totals.

统计只读取当前 `usage.jsonl`。今天从 UTC 零点开始，近 7 天和 30 天按滚动时间计算。已轮换或重置的历史不在其中，费用只统计有价格的部分。文件超过 8 MiB、记录超过 8,192 条或存在未写完的记录时会停止导出，避免把部分数据当成总数。

## 每日用量卡 · Day Card

~~~sh
magpie-rust plugin check @magpie-community/page-day-card@0.3.9
magpie-rust plugin add @magpie-community/page-day-card@0.3.9
# Review the installed files. Replace DIGEST with source.sha256.
magpie-rust plugin host page --sha256 DIGEST --output day.html --lang zh --allow-usage-day --day-offset-minutes 480
~~~

先审阅文件再授权。上例按北京时间切分日期。打开本地 HTML 可看当天、近七天、近三十天和全部历史。右键点击卡片保存图片。导出的 HTML 含本地账本中所有日期按客户端、供应商和模型汇总的数据，请勿直接分享。

Use a private output file. Day Card 0.3.9 reads an offline snapshot of daily totals by agent, provider and model. Account names, caller IDs and per-request timestamps are excluded. No data is read during preflight. The daily grant is separate from the summary grant. The default boundary is UTC. The example uses a fixed UTC+8 offset for the entire history, with no daylight-saving adjustment. Re-export for fresh data. Use the browser canvas context menu to save a picture. Native copy and save controls require the original image bridge.

## 编程日报 · Coding Daily 1.4.2

~~~sh
magpie-rust plugin add @magpie-community/page-coding-daily@1.4.2 --json
# Review the files and replace DIGEST with source.sha256.
magpie-rust plugin host page --sha256 DIGEST --allow-usage-day --day-offset-minutes 480 --output daily.html
~~~

打开 daily.html 即可查看日、周、月的请求量、Token 和已计价费用。只在导出副本中替换原版的报告加载方式，不启动后台任务。项目、会话、工具和小时明细不可用。数据以导出时为准。

The reviewed version renders daily, weekly and monthly gateway totals from the same private snapshot as Day Card. The exporter adapts a temporary copy. It does not run background hooks or read project or session files. Native image controls are unavailable.

## Respire Memory 0.3.17

~~~sh
magpie-rust plugin add @magpie-community/gateway-respire-memory@0.3.17 --json
# Review the files and replace DIGEST with source.sha256.
magpie-rust plugin host page --sha256 DIGEST --output respire.html
~~~

可试填并校验本地地址、项目和归档选项。关闭页面即失效，不连接记忆服务。外部链接在离线副本中停用。

The settings preview validates options in memory only. It does not configure a runtime, archive conversations or persist changes. External links are disabled in the exported copy.
