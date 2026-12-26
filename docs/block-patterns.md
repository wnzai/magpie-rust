# Native block-patterns

Magpie-Rust can reject listed text before it reaches an upstream. The guard
starts **off**. It compiles a local JSON options file once at gateway startup
using Rust's regex engine. It needs no original Magpie installation, plugin
host, JavaScript runtime, package download or network access.

## Enable, verify and disable

Save the following as `rules.json`. For an existing Magpie setup, copy just
the `options` object for `@magpie-community/middleware-block-patterns` from
`plugins.json`. The CLI also accepts the object used with
`magpie plugin options block-patterns`.

```json
{
  "words": ["project-codename", "机密"],
  "patterns": ["\\b\\d{3}-\\d{4}\\b"],
  "system": true,
  "message": ""
}
```

```sh
magpie-rust guard check rules.json
magpie-rust guard on rules.json
magpie-rust guard status
magpie-rust guard off
```

`check` validates without writing. `on` validates first and atomically
installs a copy. Editing the source file later has no effect. `status`
checks the installed configuration and reports the rule count and system
setting without printing values. `off` removes the installed copy.

**Restart the gateway after `on` or `off`.** Use `magpie-rust down` and
`magpie-rust up` for a managed instance, or restart the foreground
`serve` process. Status describes the next start. A running process keeps
its current rules. Pass the same `--home` to every command when using an
isolated configuration.

The installed file is the gateway config path with `.block-patterns.json`
appended. The default is `~/.config/magpie-rust/magpie-rust.env.block-patterns.json`.
`MAGPIE_RUST_CONFIG` and `--home` select the corresponding file. The options
are plaintext and the CLI writes them with mode 0600 on Unix. Treat the
file as sensitive. An absent file disables the guard. An unreadable,
invalid or unsupported installed file stops gateway startup.

## Options and limits

| Option | Behavior |
| --- | --- |
| `words` | Array of literal substrings. Surrounding whitespace is trimmed. Case-insensitive matching escapes regex punctuation. |
| `patterns` | Array of case-insensitive regex sources. Use JSON escaping for backslashes. |
| `system` | Boolean, default `true`. Set `false` to scan user turns only. |
| `message` | Static public error text. Empty or omitted uses `Request blocked by block-patterns.` A custom message matching a rule fails validation. |

Use 1–64 rules combined, up to 512 UTF-8 bytes per rule and 512 bytes for
the message. The entire JSON file must fit in 32 KiB. Unknown or duplicate
fields, wrong types, blank words, empty patterns and invalid expressions
reject the entire configuration. A failed `on` preserves installed rules.

The supported regex subset includes literals, ordinary character classes,
alternation, groups, noncapturing groups, anchors and quantifiers. The
engine uses Unicode simple case folding. `\d`, `\w` and `\b` use ASCII
digits, word characters and boundaries so a phone number next to Chinese
text can match. Both `\w` and `[\w]` exclude Kelvin sign (K) and long s (ſ).
The complementary `\W` and `[\W]` include them. Use alternation for non-ASCII
literals alongside `\w`. Classes containing `\w` accept ASCII literals and
ASCII escapes such as `\x41` and `\u0041`. A literal backslash followed by
`u`, as in `[\w\\u]`, is valid. Non-ASCII members such as `中`, `\xFF` and
`\u00FF` in the same class fail validation. `\W` must stand alone inside a
class. Use `[\w\-]` for a literal hyphen alongside `\w`. If an earlier
installation used a mixed class such as `[\w中]` or `[\w\xFF]`, replace it
with `(?:\w|中)` or `(?:\w|\xFF)` and run `guard on rules.json` before restarting.
Unicode whitespace, line terminators, case folding and
single-character matching can differ from JavaScript's UTF-16 behavior.
There is no normalization of canonically equivalent text.

Lazy quantifiers such as `a+?` and `a{2,4}?` are supported. Repeated
quantifiers such as `a++` and `a{2}+` fail validation.
Lookaround, backreferences, named groups, inline flags, Unicode property
escapes, nested character classes, set operations and unsupported escapes
fail validation. Use `guard check` before importing patterns. Regex syntax
nesting is limited to 32, the compiled set to 256 KiB and the lazy DFA cache
to 512 KiB. Matching uses the regex crate's bounded, non-backtracking
search. It has worst-case time proportional to the compiled expression
size times the input length.

## Request coverage

The guard runs on POST requests after access and body checks and before
task admission, privacy redaction, provider selection, protocol conversion
and retries. It scans each text fragment separately, including earlier user
turns in the request.

| Entry point | User text | Additional text with `system: true` |
| --- | --- | --- |
| `/v1/messages` | `messages` with role `user` | Top-level `system` and system/developer messages |
| `/v1/chat/completions` | `messages` with role `user` | System/developer messages |
| `/v1/responses` | String `input` or user input items | `instructions`, system/developer input items and system/developer `messages` |
| Gemini `/v1` or `/v1beta` model `:generateContent` and `:streamGenerateContent` | `contents[].parts[].text` for user or omitted role | `systemInstruction` and `system_instruction` strings or parts |

The three `/bridge/v1` routes and `/agent/<name>/v1` and `/agent/<name>/v1beta`
prefixes use the same checks. The guard ignores trailing slashes for route
matching and preserves the original forwarding path. Responses input items
with a missing role are scanned as user turns, including stored items.
Message content can be a string or an array of
`text`, `input_text` and `output_text` blocks. Assistant and model turns,
tool calls, arguments, tool results, images, Gemini thought parts and
responses are outside the scan. A word split across blocks can pass.
The guard is intended for listed text and assumes valid protocol fields.
Other paths and methods retain ordinary gateway behavior.

For Responses, the guard also checks locally available input history
referenced by `previous_response_id` or `conversation`, including sessions
saved before activation. It can only inspect history present in the local
session store. Remote-only history is outside its scope.

A hit returns HTTP 400 with `error.code` set to `block_patterns` and
`x-should-retry: false`. No upstream call, failover or retry occurs.
The response and request trace omit the matched value. Unsupported content
encoding and oversized guard inputs return HTTP 400 with `guard_unscannable`.
The guard accepts identity-encoded JSON objects up to 8 MiB, subject to the
gateway's usual request limit, and scans up to 8 MiB of stored prompt text
per request. Ordinary JSON validation can reject malformed requests earlier.

## Verification

```sh
cargo test --locked --lib block_patterns
cargo test --locked --test gateway block_patterns
cargo test --release --locked --test gateway block_patterns::latency -- --ignored --nocapture
```

The integration tests use temporary homes and a real gateway with a
loopback mock. They check zero upstream requests on blocked routes, including
a Gemini-to-Anthropic failover group. The clean control produces a 429 and
a successful fallback for two upstream calls. Default and disabled modes
preserve the original request bytes and response. The tests also exercise
failed configuration replacement, startup validation and persisted history.

The optional measurement times the complete HTTP round trip for a clean
12,343-byte Chat request with the two rules in the test fixture. Each
round uses a fresh gateway, 50 warm-up requests and 500 measured requests.
The table records a local release-build run on macOS arm64, Apple M5,
Rust 1.100.1. Values include the loopback mock and are sensitive to
scheduling and warm-up. The last two rounds show a 6 µs median difference
in this run.

| Round | Guard | p50 (µs) | p95 (µs) |
| --- | --- | ---: | ---: |
| 1 | off | 197 | 356 |
| 2 | on | 145 | 171 |
| 3 | on | 144 | 163 |
| 4 | off | 138 | 158 |

## Provenance and differences

The implementation follows the [middleware source](https://github.com/magpie-community/plugins/blob/209fe9d42afcecf364c28ca83acaa126fa7002f3/packages/block-patterns/block-patterns.middleware.js),
[package metadata](https://github.com/magpie-community/plugins/blob/209fe9d42afcecf364c28ca83acaa126fa7002f3/packages/block-patterns/package.json)
and [test cases](https://github.com/magpie-community/plugins/blob/209fe9d42afcecf364c28ca83acaa126fa7002f3/packages/block-patterns/cases.json)
for `@magpie-community/middleware-block-patterns` 0.1.1. The original
[Magpie CLI](https://github.com/yetone/magpie/blob/ba1603f2ce8f1fec7e5a128e5b6da5438e82ac34/internal/cli/plugins_cli.go#L513-L675)
stores the middleware's `ctx.options` in `plugins.json`.
The package suggests `project-codename` as an example. Magpie-Rust installs
no example rules. The upstream middleware skips invalid patterns and
includes matched text in its default message. This adapter rejects invalid
configuration and returns static text. It also checks local Responses
history and requires an explicit restart to change the active rules.

[Upstream MIT license](https://github.com/magpie-community/plugins/blob/209fe9d42afcecf364c28ca83acaa126fa7002f3/LICENSE)

```text
MIT License

Copyright (c) 2026 magpie-community contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
