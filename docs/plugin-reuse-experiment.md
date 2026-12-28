# Experimental MCP worker reuse

Use plugin host mcp --name calc --reuse-idle-ms 250 only for explicitly selected, trusted, stateless tools. The range is 1 to 1000 ms. Omit this option to retain a fresh worker per operation. Reuse applies only to one stdio session and one approval. It does not apply to provider hosting. The host never starts Bun before the first list or call.

The worker retains its JS globals, hooks and temporary files between calls. Code can access the user's files and network with the user's privileges. A plugin that depends on fresh globals or handles credentials should use the default mode. The host keeps plugin logs out of the protocol and uses a private, authenticated loopback connection for the session. Only a single request executes at a time. It never retries a failed call.

Each operation checks the current registration and source tree. Disabling, uninstalling or trusting again changes the approval generation. A reusable session must restart after that change, even when the same bytes are enabled again. An already executing call can complete. Idle time starts after each operation. The process is retired after 64 operations or 60 seconds at most, including time spent executing. An operation also has the configured --timeout. Cancellation, EOF and shutdown terminate and wait for the direct child. The supervisor sweeps the Unix process group or closes a Windows job on worker exit or cancellation. Processes outside that group or job can survive. This does not restrict filesystem or network access.

## Reproduction

Use an isolated temporary HOME and PATH containing a separately installed Bun 1.5.0. The macOS test scripts use libproc and Python MCP 1.30.0. Point the final argument at the reviewed, extracted @magpie-community/tools-calc 0.1.0 package described in [the tool host guide](plugin-host.md). The scripts check the package digest and use only synthetic inputs.

~~~sh
cargo +1.88 build --release --locked
python tests/plugin_reuse_bench.py target/release/magpie-rust /absolute/path/to/bun /absolute/path/to/calc > bench.log
python tests/plugin_reuse_checks.py target/release/magpie-rust /absolute/path/to/bun /absolute/path/to/calc
python tests/plugin_queue.py target/release/magpie-rust /absolute/path/to/bun
python tests/plugin_queue.py target/release/magpie-rust /absolute/path/to/bun 250
~~~

Set PLUGIN_MCP_HUB to the absolute path of a binary with the MCP router to repeat the queue checks through the hub. The fixture gates the running tool on loopback and checks the execution marker for every queued request. Cancellation removes a queued target without running it. A running tool may already have produced side effects before the host terminates and reaps its worker.

The benchmark rotates group order across 30 rounds. Each session lists tools before 16 consecutive calls so SDK schema discovery is timed separately. Three additional rounds use 0, 100, 500, 2000 and 100 ms gaps. Each row records the observed PID, whether it was already running, elapsed wall time and the maximum RSS sampled at roughly 1 ms intervals. The final row of a session records the time from the last response until both worker and temporary directory disappear. Idle CPU uses the observed Mach task time delta. These measurements include the client and sampling overhead.

A separate synthetic probe deliberately retains state to test session isolation. It checks distinct PIDs, working directories and global values across two interleaved clients. The lifecycle checks cover changes to the entry, dependency and manifest, rapid disable and enable, reapproval, uninstall, crash, timeout, cancellation, EOF, SIGTERM, queued calls and the operation limit.

## Observations

One macOS arm64 release run with Rust 1.88 produced the following burst results. Each group had 480 calls across 30 sessions. The PID count covers calls, excluding discovery. Timings are in milliseconds. RSS is the maximum sampled for a single Bun process in MiB.

| Mode | PIDs | p50 | p95 | p99 | Peak RSS | Median time to cleanup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fresh | 480 | 26.84 | 58.61 | 108.51 | 23.13 | 0.13 |
| 250 ms | 30 | 0.93 | 2.47 | 3.61 | 25.33 | 255.92 |
| 1 s | 30 | 1.00 | 2.97 | 4.57 | 25.33 | 1005.90 |

Cold discovery medians were 33.27, 27.13 and 28.40 ms respectively across 33 sessions per group. After a 500 ms pause the 250 ms group restarted in all three trials and the 1 s group reused in all three. Both restarted after 2 seconds. Median idle CPU observations were 0.014 ms and 0.072 ms for the reuse groups. Sampling ends at process exit and can miss the final CPU increment.

For short bursts, 250 ms captured the same reuse as 1 second and released memory sooner. The longer window helped with half-second gaps. Both modes traded longer memory residency and retained JS state for lower latency. This single local run does not establish a platform-wide improvement. The experiment leaves fresh workers as the default.
