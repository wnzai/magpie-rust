//! Permanent Track B/D weak-network, mid-stream disconnect, stalled-stream,
//! 1-byte SSE framing, and cross-protocol streaming resilience tests.

use std::{
    io::Write,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
};

fn cli_cmd(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_HOME", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .env("MOCK_API_KEY", "sk-run7-secret")
        .arg("--home")
        .arg(home);
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows requires SystemRoot"),
    );
    cmd
}

async fn run_cli_ok(home: &Path, args: &[&str]) -> String {
    let out = cli_cmd(home).args(args).output().await.unwrap();
    assert!(
        out.status.success(),
        "cli {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

struct LiveGateway {
    child: Child,
    addr: String,
    base: String,
}

impl LiveGateway {
    async fn start(home: &Path, extra_args: &[&str]) -> Self {
        let mut cmd = cli_cmd(home);
        cmd.args(["serve", "--listen", "127.0.0.1:0"])
            .args(extra_args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
        let addr = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(line) = stderr.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return v["address"].as_str().unwrap().to_owned();
                }
            }
            panic!("gateway exited before listening");
        })
        .await
        .unwrap();
        tokio::spawn(async move { while let Ok(Some(_)) = stderr.next_line().await {} });
        Self {
            child,
            base: format!("http://{addr}"),
            addr,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

impl Drop for LiveGateway {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .no_deflate()
        .no_brotli()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
}

async fn read_http_request(sock: &mut TcpStream) -> (String, String) {
    let mut raw = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break None;
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break Some(pos + 4);
        }
    };
    let Some(header_end) = header_end else {
        return (String::new(), String::new());
    };
    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let content_len = head
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while raw.len() < header_end + content_len {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&raw[header_end..raw.len().min(header_end + content_len)])
        .into_owned();
    (head, body)
}

async fn write_chunked_1byte(sock: &mut TcpStream, payload: &[u8]) {
    for &b in payload {
        let frame = [b'1', b'\r', b'\n', b, b'\r', b'\n'];
        if sock.write_all(&frame).await.is_err() {
            return;
        }
    }
    let _ = sock.write_all(b"0\r\n\r\n").await;
    let _ = sock.flush().await;
}

#[allow(deprecated)]
fn force_rst(sock: TcpStream) {
    // Set SO_LINGER(on=1, linger=0) before dropping so the OS sends a TCP RST.
    let _ = sock.set_linger(Some(Duration::ZERO));
    drop(sock);
}

async fn drain_stream(mut resp: reqwest::Response) -> (String, bool) {
    let mut bytes = Vec::new();
    let mut errored = false;
    while let Some(res) = resp.chunk().await.transpose() {
        match res {
            Ok(c) => bytes.extend_from_slice(&c),
            Err(_) => {
                errored = true;
                break;
            }
        }
    }
    (String::from_utf8_lossy(&bytes).into_owned(), errored)
}

// =========================================================================
// 1. Stalled SSE (0 body bytes), 1-byte slow trickle (plain & gzip), and
//    slow-steady valid keepalive SSE.
// =========================================================================

#[tokio::test]
async fn stalled_and_slow_trickle_sse_timeout_uncompressed_and_gzip() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (_head, body) = read_http_request(&mut sock).await;
                if body.contains("stall-zero-bytes") {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_secs(8)).await;
                } else if body.contains("trickle-plain-1byte") {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    // Trickle 1 byte every 250ms, never sending \n\n.
                    for &b in b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"slow-trickle-attack-never-ends" {
                        let frame = [b'1', b'\r', b'\n', b, b'\r', b'\n'];
                        if sock.write_all(&frame).await.is_err() {
                            return;
                        }
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                } else if body.contains("trickle-gzip-1byte") {
                    // Build a gzipped stream containing an incomplete SSE event (no \n\n),
                    // then drip the compressed bytes slowly.
                    let mut enc = GzEncoder::new(Vec::new(), Compression::none());
                    enc.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"")
                        .unwrap();
                    enc.flush().unwrap();
                    let gz_part = enc.get_ref().clone();
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: gzip\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    for &b in &gz_part {
                        let frame = [b'1', b'\r', b'\n', b, b'\r', b'\n'];
                        if sock.write_all(&frame).await.is_err() {
                            return;
                        }
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    }
                    tokio::time::sleep(Duration::from_secs(6)).await;
                } else if body.contains("steady-keepalive-sse") {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    // 5 frames spaced 550ms apart (~2.75s total > 2s timeout), including SSE comment keepalives.
                    let frames = [
                        ": keepalive\n\n",
                        "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"},\"finish_reason\":null}]}\n\n",
                        ": ping\n\n",
                        "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"b\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n",
                        "data: [DONE]\n\n",
                    ];
                    for f in frames {
                        let chunk = format!("{:x}\r\n{f}\r\n", f.len());
                        if sock.write_all(chunk.as_bytes()).await.is_err() {
                            return;
                        }
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_millis(550)).await;
                    }
                    let _ = sock.write_all(b"0\r\n\r\n").await;
                }
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    let gw = LiveGateway::start(
        home.path(),
        &[
            "--upstream",
            &format!("http://{addr}"),
            "--upstream-timeout-secs",
            "2",
            "--stream-idle-secs",
            "2",
            "--failover-on-5xx",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();
    let url = gw.url("/v1/chat/completions");

    // 1a. Stalled 0-byte SSE aborts around 2s.
    for tag in [
        "stall-zero-bytes",
        "trickle-plain-1byte",
        "trickle-gzip-1byte",
    ] {
        let t0 = Instant::now();
        let resp = client
            .post(&url)
            .json(&json!({"model": "gpt-4o", "stream": true, "messages": [{"role": "user", "content": tag}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{tag}");
        let (_body, errored) = drain_stream(resp).await;
        let elapsed = t0.elapsed();
        assert!(errored, "{tag} must abort with stream error");
        assert!(
            elapsed >= Duration::from_millis(1700) && elapsed < Duration::from_millis(4500),
            "{tag} expected ~2s timeout, got {elapsed:?}"
        );
    }

    // 1b. Slow-steady SSE with complete keepalives & events lasting > 2s total still succeeds!
    let steady = client
        .post(&url)
        .json(&json!({"model": "gpt-4o", "stream": true, "messages": [{"role": "user", "content": "steady-keepalive-sse"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(steady.status(), StatusCode::OK);
    let steady_text = steady.text().await.unwrap();
    assert!(steady_text.contains("\"content\":\"a\""));
    assert!(steady_text.contains("\"content\":\"b\""));
    assert!(steady_text.contains("data: [DONE]"));

    // Ledger recorded 3 errors (0 tokens / $0) and 1 success (5 in, 2 out).
    tokio::time::sleep(Duration::from_millis(80)).await;
    let quota: Value = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quota["totals"]["errors"], 3, "quota={quota}");
    assert_eq!(quota["totals"]["success"], 1, "quota={quota}");
    assert_eq!(quota["totals"]["input_tokens"], 5, "quota={quota}");
    assert_eq!(quota["totals"]["output_tokens"], 2, "quota={quota}");
}

// =========================================================================
// 2. Mid-stream TCP RST, premature EOF, mid-UTF-8 truncation, mid-JSON
//    tool_call corruption, upstream SSE errors, and zero false failover
//    across OpenAI Chat, Responses, Anthropic Messages, Bridges & Gemini.
// =========================================================================

#[tokio::test]
async fn mid_stream_rst_eof_utf8_and_tool_call_corruption_across_protocols() {
    let primary_hits = Arc::new(AtomicUsize::new(0));
    let backup_hits = Arc::new(AtomicUsize::new(0));
    let p_hits = Arc::clone(&primary_hits);
    let b_hits = Arc::clone(&backup_hits);

    // Backup upstream: MUST NOT receive false failover after primary already sent HTTP 200 SSE headers!
    let backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_origin = format!("http://{}", backup_listener.local_addr().unwrap());
    let _backup = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = backup_listener.accept().await else {
                break;
            };
            let b_hits = Arc::clone(&b_hits);
            tokio::spawn(async move {
                b_hits.fetch_add(1, Ordering::SeqCst);
                let _ = read_http_request(&mut sock).await;
                let ok = b"data: {\"id\":\"bk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"backup\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    ok.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.write_all(ok).await;
            });
        }
    });

    // Primary adversarial upstream serving OpenAI Chat, Responses, Anthropic Messages, and Gemini SSE.
    let primary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_origin = format!("http://{}", primary_listener.local_addr().unwrap());
    let _primary = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = primary_listener.accept().await else {
                break;
            };
            let p_hits = Arc::clone(&p_hits);
            tokio::spawn(async move {
                p_hits.fetch_add(1, Ordering::SeqCst);
                let (head, body) = read_http_request(&mut sock).await;
                let sse_hdr = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

                if body.contains("eof_before_first") {
                    let _ = sock.set_nodelay(true);
                    let _ = sock.write_all(sse_hdr).await;
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    // Abrupt EOF before any chunk (no 0\r\n\r\n).
                    return;
                }
                if body.contains("rst_mid_utf8") {
                    let _ = sock.set_nodelay(true);
                    let _ = sock.write_all(sse_hdr).await;
                    let _ = sock.flush().await;
                    // Wait briefly so the proxy reliably reads 200 headers (even on Windows Winsock)
                    // before receiving the partial multi-byte UTF-8 chunk + TCP RST.
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    // Truncate right inside 3-byte UTF-8 CJK char '你' (0xE4 0xBD 0xA0) -> only send 0xE4 0xBD.
                    let mut bad = b"data: {\"id\":\"c1\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"".to_vec();
                    bad.extend_from_slice(&[0xE4, 0xBD]);
                    let frame = format!("{:x}\r\n", bad.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                    let _ = sock.write_all(&bad).await;
                    let _ = sock.write_all(b"\r\n").await;
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    force_rst(sock);
                    return;
                }
                if body.contains("invalid_utf8_frame") {
                    let _ = sock.write_all(sse_hdr).await;
                    // Complete SSE event containing raw invalid UTF-8 bytes 0xFF 0xFE.
                    let mut bad =
                        b"data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\""
                            .to_vec();
                    bad.extend_from_slice(&[0xFF, 0xFE]);
                    bad.extend_from_slice(b"\"},\"finish_reason\":\"stop\"}]}\n\n");
                    let hdr = format!("{:x}\r\n", bad.len());
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&bad).await;
                    let _ = sock.write_all(b"\r\n0\r\n\r\n").await;
                    return;
                }
                if body.contains("rst_mid_tool_json") {
                    let _ = sock.set_nodelay(true);
                    let _ = sock.write_all(sse_hdr).await;
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    let payload = if head.starts_with("POST /v1/messages") {
                        concat!(
                            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n\n",
                            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_1\",\"name\":\"get_weather\",\"input\":{}}}\n\n",
                            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\":\"}}\n\n"
                        )
                    } else if head.starts_with("POST /v1/responses") {
                        concat!(
                            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"model\":\"gpt-4o\",\"status\":\"in_progress\"}}\n\n",
                            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"c1\",\"name\":\"get_weather\",\"arguments\":\"\",\"status\":\"in_progress\"}}\n\n",
                            "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_1\",\"delta\":\"{\\\"city\\\":\"}\n\n"
                        )
                    } else {
                        "data: {\"id\":\"c1\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\"}}]},\"finish_reason\":null}]}\n\n"
                    };
                    let frame = format!("{:x}\r\n{payload}\r\n", payload.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    force_rst(sock);
                    return;
                }
                if body.contains("eof_no_terminal") {
                    let _ = sock.write_all(sse_hdr).await;
                    let payload = if head.starts_with("POST /v1/messages") {
                        concat!(
                            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":12,\"output_tokens\":1}}}\n\n",
                            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n\n"
                        )
                    } else if head.starts_with("POST /v1/responses") {
                        concat!(
                            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"model\":\"gpt-4o\",\"status\":\"in_progress\"}}\n\n",
                            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n",
                            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"item_id\":\"msg_1\",\"delta\":\"partial\"}\n\n"
                        )
                    } else {
                        "data: {\"id\":\"c1\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n"
                    };
                    let frame = format!("{:x}\r\n{payload}\r\n0\r\n\r\n", payload.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                    return;
                }
                if body.contains("upstream_sse_error_event") {
                    let _ = sock.write_all(sse_hdr).await;
                    let payload = if head.starts_with("POST /v1/messages") {
                        concat!(
                            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":15,\"output_tokens\":1}}}\n\n",
                            "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"upstream overloaded\"}}\n\n"
                        )
                    } else {
                        "data: {\"error\":{\"message\":\"upstream overloaded\",\"type\":\"server_error\"}}\n\n"
                    };
                    let frame = format!("{:x}\r\n{payload}\r\n0\r\n\r\n", payload.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                    return;
                }
                if body.contains("malformed_tool_json_with_finish") {
                    let _ = sock.write_all(sse_hdr).await;
                    let payload = if head.starts_with("POST /v1/messages") {
                        concat!(
                            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}}\n\n",
                            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_1\",\"name\":\"calc\",\"input\":{}}}\n\n",
                            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"x\\\":1\"}}\n\n",
                            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":5}}\n\n",
                            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                        )
                    } else {
                        concat!(
                            "data: {\"id\":\"c1\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"calc\",\"arguments\":\"{\\\"x\\\":1\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                            "data: [DONE]\n\n"
                        )
                    };
                    let frame = format!("{:x}\r\n{payload}\r\n0\r\n\r\n", payload.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                    return;
                }
                if body.contains("gemini_valid_usage_sse") {
                    let _ = sock.write_all(sse_hdr).await;
                    let payload = if head.starts_with("POST /v1/messages") {
                        concat!(
                            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":123,\"output_tokens\":1}}}\n\n",
                            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
                            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":45}}\n\n",
                            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                        )
                    } else {
                        concat!(
                            "data: {\"id\":\"c1\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":77,\"completion_tokens\":33,\"total_tokens\":110}}\n\n",
                            "data: [DONE]\n\n"
                        )
                    };
                    let frame = format!("{:x}\r\n{payload}\r\n0\r\n\r\n", payload.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                    return;
                }
                if body.contains("default_mode_truncated_json") {
                    let _ = sock.write_all(sse_hdr).await;
                    let bad = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"trunc";
                    let frame = format!("{:x}\r\n", bad.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                    let _ = sock.write_all(bad).await;
                    let _ = sock.write_all(b"\r\n0\r\n\r\n").await;
                }
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    // Configure registry providers + failover group for all protocol matrices.
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "oa-chat",
            "--protocol",
            "openai",
            "--base-url",
            &primary_origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "oa-resp",
            "--protocol",
            "openai-responses",
            "--base-url",
            &primary_origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "o3-mini",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ant",
            "--protocol",
            "anthropic",
            "--base-url",
            &primary_origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "claude-sonnet-4-5",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "oa-backup",
            "--protocol",
            "openai",
            "--base-url",
            &backup_origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "group",
            "add",
            "failover-grp",
            "models=oa-chat/gpt-4o,oa-backup/gpt-4o",
            "routing=failover",
        ],
    )
    .await;

    let gw = LiveGateway::start(
        home.path(),
        &["--duplicate-window-ms", "0", "--failover-on-5xx"],
    )
    .await;
    let client = http_client();

    // 2a. Passthrough OpenAI Chat (via failover group!), Anthropic Messages, OpenAI Responses:
    //     all adversarial mid-stream failures MUST abort cleanly with ZERO false failover to backup!
    for case in [
        "eof_before_first",
        "rst_mid_utf8",
        "invalid_utf8_frame",
        "rst_mid_tool_json",
        "eof_no_terminal",
    ] {
        // OpenAI Chat via failover group (proves no false failover after 200 headers!)
        let resp = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "group/failover-grp",
                "stream": true,
                "messages": [{"role": "user", "content": case}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "chat/{case}");
        let (_text, errored) = drain_stream(resp).await;
        assert!(errored, "chat/{case} must fail stream");

        // Anthropic Messages passthrough
        let resp = client
            .post(gw.url("/v1/messages"))
            .json(&json!({
                "model": "ant/claude-sonnet-4-5",
                "max_tokens": 64,
                "stream": true,
                "messages": [{"role": "user", "content": case}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "messages/{case}");
        let (_text, errored) = drain_stream(resp).await;
        assert!(errored, "messages/{case} must fail stream");

        // OpenAI Responses passthrough
        let resp = client
            .post(gw.url("/v1/responses"))
            .json(&json!({
                "model": "oa-resp/o3-mini",
                "stream": true,
                "input": case
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "responses/{case}");
        let (_text, errored) = drain_stream(resp).await;
        assert!(errored, "responses/{case} must fail stream");
    }
    assert_eq!(
        backup_hits.load(Ordering::SeqCst),
        0,
        "backup must never receive false failover after primary sent 200 SSE headers"
    );

    // 2b. Cross-protocol streaming bridges:
    //     Messages->Chat, Messages->Responses, Chat->Messages, Responses->Messages
    for case in [
        "eof_before_first",
        "rst_mid_utf8",
        "rst_mid_tool_json",
        "eof_no_terminal",
    ] {
        // Anthropic client -> OpenAI Chat upstream
        let r1 = client
            .post(gw.url("/v1/messages"))
            .json(&json!({
                "model": "oa-chat/gpt-4o",
                "max_tokens": 64,
                "stream": true,
                "messages": [{"role": "user", "content": case}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK, "m2c/{case}");
        let (t1, e1) = drain_stream(r1).await;
        assert!(e1, "m2c/{case} must abort");
        assert!(
            t1.contains("event: error")
                && t1.contains("upstream_stream_malformed")
                && t1.contains("Magpie-Rust: upstream event stream"),
            "m2c/{case} missing error frame: {t1}"
        );
        assert!(
            !t1.contains("message_stop"),
            "m2c/{case} emitted false message_stop: {t1}"
        );

        // Anthropic client -> OpenAI Responses upstream
        let r2 = client
            .post(gw.url("/v1/messages"))
            .json(&json!({
                "model": "oa-resp/o3-mini",
                "max_tokens": 64,
                "stream": true,
                "messages": [{"role": "user", "content": case}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK, "m2r/{case}");
        let (t2, e2) = drain_stream(r2).await;
        assert!(e2, "m2r/{case} must abort");
        assert!(
            t2.contains("event: error")
                && t2.contains("upstream_stream_malformed")
                && t2.contains("Magpie-Rust: upstream event stream"),
            "m2r/{case} missing error frame: {t2}"
        );
        assert!(
            !t2.contains("message_stop"),
            "m2r/{case} emitted false message_stop: {t2}"
        );

        // OpenAI Chat client -> Anthropic Messages upstream
        let r3 = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "ant/claude-sonnet-4-5",
                "stream": true,
                "messages": [{"role": "user", "content": case}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::OK, "c2m/{case}");
        let (t3, e3) = drain_stream(r3).await;
        assert!(e3, "c2m/{case} must abort");
        assert!(
            t3.contains("upstream_stream_malformed")
                && t3.contains("Magpie-Rust: upstream event stream"),
            "c2m/{case} missing error frame: {t3}"
        );
        assert!(
            !t3.contains("[DONE]"),
            "c2m/{case} emitted false [DONE]: {t3}"
        );

        // OpenAI Responses client -> Anthropic Messages upstream
        let r4 = client
            .post(gw.url("/v1/responses"))
            .json(&json!({
                "model": "ant/claude-sonnet-4-5",
                "stream": true,
                "input": case
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r4.status(), StatusCode::OK, "r2m/{case}");
        let (t4, e4) = drain_stream(r4).await;
        assert!(e4, "r2m/{case} must abort");
        assert!(
            t4.contains("event: error")
                && t4.contains("upstream_stream_malformed")
                && t4.contains("Magpie-Rust: upstream event stream"),
            "r2m/{case} missing error frame: {t4}"
        );
        assert!(
            !t4.contains("response.completed"),
            "r2m/{case} emitted false response.completed: {t4}"
        );
    }

    // 2c. Gemini bridges (Gemini->Anthropic & Gemini->OpenAI Chat):
    //     upstream SSE error event & malformed tool JSON MUST abort and NEVER emit fake finishReason:"STOP"!
    for (target, label) in [
        (
            "/v1beta/models/ant/claude-sonnet-4-5:streamGenerateContent?alt=sse",
            "g2m",
        ),
        (
            "/v1beta/models/oa-chat/gpt-4o:streamGenerateContent?alt=sse",
            "g2c",
        ),
    ] {
        for case in [
            "eof_before_first",
            "rst_mid_tool_json",
            "upstream_sse_error_event",
            "malformed_tool_json_with_finish",
        ] {
            let r = client
                .post(gw.url(target))
                .json(&json!({"contents": [{"role": "user", "parts": [{"text": case}]}]}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "{label}/{case}");
            let (text, errored) = drain_stream(r).await;
            assert!(errored, "{label}/{case} must abort stream");
            assert!(
                !text.contains("\"finishReason\""),
                "{label}/{case} falsely emitted finishReason: {text}"
            );
            assert!(
                text.contains("\"error\""),
                "{label}/{case} missing Gemini SSE error payload: {text}"
            );
        }
    }

    // 2d. Gemini native SSE passthrough (Mode::Default) rejects truncated mid-JSON and mid-UTF-8 EOF!
    let gw_raw = LiveGateway::start(
        home.path(),
        &["--upstream", &primary_origin, "--duplicate-window-ms", "0"],
    )
    .await;
    for case in ["rst_mid_utf8", "default_mode_truncated_json"] {
        let r = client
            .post(gw_raw.url("/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"))
            .json(&json!({"contents": [{"role": "user", "parts": [{"text": case}]}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "default/{case}");
        let (_text, errored) = drain_stream(r).await;
        assert!(
            errored,
            "default/{case} must fail stream instead of silent truncation"
        );
    }
    drop(gw_raw);

    // 2e. Gemini->Anthropic and Gemini->OpenAI Chat valid streaming MUST record exact reported tokens!
    let r_g2m = client
        .post(gw.url("/v1beta/models/ant/claude-sonnet-4-5:streamGenerateContent?alt=sse"))
        .json(
            &json!({"contents": [{"role": "user", "parts": [{"text": "gemini_valid_usage_sse"}]}]}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r_g2m.status(), StatusCode::OK);
    let t_g2m = r_g2m.text().await.unwrap();
    assert!(t_g2m.contains("\"finishReason\":\"STOP\""));

    let r_g2c = client
        .post(gw.url("/v1beta/models/oa-chat/gpt-4o:streamGenerateContent?alt=sse"))
        .json(
            &json!({"contents": [{"role": "user", "parts": [{"text": "gemini_valid_usage_sse"}]}]}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r_g2c.status(), StatusCode::OK);
    let t_g2c = r_g2c.text().await.unwrap();
    assert!(t_g2c.contains("\"finishReason\":\"STOP\""));

    tokio::time::sleep(Duration::from_millis(80)).await;
    let quota: Value = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // Exact reported tokens: (123 + 77) = 200 input, (45 + 33) = 78 output; all failed streams = 0 tokens!
    assert_eq!(quota["totals"]["success"], 2, "quota={quota}");
    assert_eq!(quota["totals"]["input_tokens"], 200, "quota={quota}");
    assert_eq!(quota["totals"]["output_tokens"], 78, "quota={quota}");
    assert!(primary_hits.load(Ordering::SeqCst) > 0);
}

// =========================================================================
// 3. 120 Abrupt client mid-stream disconnects (RST + FIN) promptly abort
//    upstream sockets with zero leaks and zero phantom/double budget charges.
// =========================================================================

#[tokio::test]
async fn abrupt_client_disconnect_120_streams_aborts_upstream_with_zero_leaks_and_clean_budget() {
    let aborted_upstream = Arc::new(AtomicUsize::new(0));
    let stalled_upstream = Arc::new(AtomicUsize::new(0));
    let active_upstream = Arc::new(AtomicUsize::new(0));

    let ab = Arc::clone(&aborted_upstream);
    let st = Arc::clone(&stalled_upstream);
    let ac = Arc::clone(&active_upstream);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let ab = Arc::clone(&ab);
            let st = Arc::clone(&st);
            let ac = Arc::clone(&ac);
            tokio::spawn(async move {
                let (_head, body) = read_http_request(&mut sock).await;
                if body.contains("normal-followup") {
                    let ok = b"data: {\"id\":\"ok\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":9,\"total_tokens\":20}}\n\ndata: [DONE]\n\n";
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        ok.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(ok).await;
                    return;
                }
                if !body.contains("abort-") {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await;
                    return;
                }
                ac.fetch_add(1, Ordering::SeqCst);
                let first = b"data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n",
                    first.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.write_all(first).await;
                let _ = sock.write_all(b"\r\n").await;
                let _ = sock.flush().await;

                // Wait for gateway to abort/close this upstream connection (must happen well before 8s).
                let mut probe = [0u8; 16];
                match tokio::time::timeout(Duration::from_secs(8), sock.read(&mut probe)).await {
                    Ok(Ok(0)) | Ok(Err(_)) => {
                        ab.fetch_add(1, Ordering::SeqCst);
                    }
                    _ => {
                        st.fetch_add(1, Ordering::SeqCst);
                    }
                }
                ac.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    let gw = LiveGateway::start(
        home.path(),
        &[
            "--upstream",
            &format!("http://{addr}"),
            "--duplicate-window-ms",
            "0",
            "--max-task-requests",
            "500",
        ],
    )
    .await;

    let total = 120usize;
    let sem = Arc::new(tokio::sync::Semaphore::new(30));
    let mut handles = Vec::with_capacity(total);
    for i in 0..total {
        let gw_addr = gw.addr.clone();
        let sem = Arc::clone(&sem);
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.unwrap();
            let mut sock = TcpStream::connect(&gw_addr).await.unwrap();
            let payload = format!(
                "{{\"model\":\"gpt-4o\",\"stream\":true,\"messages\":[{{\"role\":\"user\",\"content\":\"abort-{i}\"}}]}}"
            );
            let req = format!(
                "POST /v1/chat/completions HTTP/1.1\r\nHost: {gw_addr}\r\nContent-Type: application/json\r\nx-magpie-task-id: abort-storm-task\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",
                payload.len()
            );
            sock.write_all(req.as_bytes()).await.unwrap();
            sock.flush().await.unwrap();

            // Read until we observe HTTP 200 + first SSE event delimiter.
            let mut buf = Vec::with_capacity(512);
            let mut tmp = [0u8; 256];
            while !buf.windows(2).any(|w| w == b"\n\n") {
                let n = sock.read(&mut tmp).await.unwrap();
                assert!(n > 0, "unexpected EOF before first SSE event on stream {i}");
                buf.extend_from_slice(&tmp[..n]);
            }
            assert!(buf.starts_with(b"HTTP/1.1 200 OK"));
            if i % 2 == 0 {
                force_rst(sock);
            } else {
                drop(sock);
            }
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    // Wait up to 3s for all 120 upstream handlers to notice cancellation.
    let deadline = Instant::now() + Duration::from_secs(3);
    while aborted_upstream.load(Ordering::SeqCst) < total && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        aborted_upstream.load(Ordering::SeqCst),
        total,
        "all 120 upstream streams must be promptly aborted on client disconnect"
    );
    assert_eq!(stalled_upstream.load(Ordering::SeqCst), 0);
    assert_eq!(active_upstream.load(Ordering::SeqCst), 0);

    // Check task & quota ledger: zero phantom/double token or cost charges!
    tokio::time::sleep(Duration::from_millis(100)).await;
    let client = http_client();
    let quota: Value = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quota["totals"]["errors"], total as u64, "quota={quota}");
    assert_eq!(quota["totals"]["success"], 0, "quota={quota}");
    assert_eq!(quota["totals"]["output_tokens"], 0, "quota={quota}");
    assert_eq!(quota["totals"]["cost_usd"], 0.0, "quota={quota}");

    let status: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let task_row = status["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "abort-storm-task")
        .expect("task row present");
    assert_eq!(task_row["requests"]["used"], total as u64);
    assert_eq!(task_row["total_tokens"], 0);
    assert_eq!(task_row["cost_usd"], 0.0);

    // Follow-up normal request completes cleanly and records exact tokens.
    let followup = client
        .post(gw.url("/v1/chat/completions"))
        .header("x-magpie-task-id", "abort-storm-task")
        .json(&json!({"model": "gpt-4o", "stream": true, "messages": [{"role": "user", "content": "normal-followup"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(followup.status(), StatusCode::OK);
    assert!(followup.text().await.unwrap().contains("data: [DONE]"));

    tokio::time::sleep(Duration::from_millis(80)).await;
    let quota2: Value = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quota2["totals"]["success"], 1);
    assert_eq!(quota2["totals"]["input_tokens"], 11);
    assert_eq!(quota2["totals"]["output_tokens"], 9);
}

// =========================================================================
// 4. 1-byte TCP chunked SSE boundary splits (\r\n\r\n, \r\r, event:, data:,
//    multi-byte CJK & 4-byte emoji) across all passthrough & bridged protocols.
// =========================================================================

#[tokio::test]
async fn one_byte_tcp_chunk_splits_crlf_cr_cjk_emoji_across_all_protocols() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());

    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (head, _body) = read_http_request(&mut sock).await;
                let hdr = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(hdr).await;

                // Mix CRLF (\r\n\r\n), bare CR (\r\r), LF (\n\n), CJK ("你好世界"), and 4-byte emoji ("🚀🔥")!
                let payload = if head.starts_with("POST /v1/messages") {
                    concat!(
                        "event: message_start\r\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_utf8\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\r\n\r\n",
                        "event: content_block_start\rdata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\r\r",
                        "event: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"你好世界🚀🔥\"}}\r\n\r\n",
                        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                        "event: message_delta\r\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":8}}\r\n\r\n",
                        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                    )
                } else if head.starts_with("POST /v1/responses") {
                    concat!(
                        "event: response.created\r\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_utf8\",\"model\":\"o3-mini\",\"status\":\"in_progress\"}}\r\n\r\n",
                        "event: response.output_item.added\rdata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"m_1\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\r\r",
                        "event: response.output_text.delta\r\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"item_id\":\"m_1\",\"delta\":\"你好世界🚀🔥\"}\r\n\r\n",
                        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"m_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"你好世界🚀🔥\"}]}}\n\n",
                        "event: response.completed\r\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_utf8\",\"model\":\"o3-mini\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"id\":\"m_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"你好世界🚀🔥\"}]}],\"usage\":{\"input_tokens\":10,\"output_tokens\":8}}}\r\n\r\n"
                    )
                } else {
                    concat!(
                        "data: {\"id\":\"chatcmpl_utf8\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"你好\"},\"finish_reason\":null}]}\r\n\r\n",
                        "data: {\"id\":\"chatcmpl_utf8\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"世界🚀🔥\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":8,\"total_tokens\":18}}\r\r",
                        "data: [DONE]\n\n"
                    )
                };
                write_chunked_1byte(&mut sock, payload.as_bytes()).await;
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "oa-chat",
            "--protocol",
            "openai",
            "--base-url",
            &origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "oa-resp",
            "--protocol",
            "openai-responses",
            "--base-url",
            &origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "o3-mini",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ant",
            "--protocol",
            "anthropic",
            "--base-url",
            &origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "claude-sonnet-4-5",
        ],
    )
    .await;

    let gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    let cases: Vec<(&str, Value, &[&str])> = vec![
        // Passthrough OpenAI Chat
        (
            "/v1/chat/completions",
            json!({"model": "oa-chat/gpt-4o", "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
            &["你好", "世界🚀🔥", "[DONE]"],
        ),
        // Passthrough Anthropic Messages
        (
            "/v1/messages",
            json!({"model": "ant/claude-sonnet-4-5", "max_tokens": 64, "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
            &["你好世界🚀🔥", "message_stop"],
        ),
        // Passthrough OpenAI Responses
        (
            "/v1/responses",
            json!({"model": "oa-resp/o3-mini", "stream": true, "input": "hi"}),
            &["你好世界🚀🔥", "response.completed"],
        ),
        // Cross-protocol: Anthropic -> OpenAI Chat
        (
            "/v1/messages",
            json!({"model": "oa-chat/gpt-4o", "max_tokens": 64, "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
            &["你好", "世界🚀🔥", "message_stop"],
        ),
        // Cross-protocol: Anthropic -> OpenAI Responses
        (
            "/v1/messages",
            json!({"model": "oa-resp/o3-mini", "max_tokens": 64, "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
            &["你好世界🚀🔥", "message_stop"],
        ),
        // Cross-protocol: OpenAI Chat -> Anthropic Messages
        (
            "/v1/chat/completions",
            json!({"model": "ant/claude-sonnet-4-5", "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
            &["你好世界🚀🔥", "data: [DONE]"],
        ),
        // Cross-protocol: OpenAI Responses -> Anthropic Messages
        (
            "/v1/responses",
            json!({"model": "ant/claude-sonnet-4-5", "stream": true, "input": "hi"}),
            &["你好世界🚀🔥", "response.completed"],
        ),
        // Cross-protocol: Gemini -> Anthropic Messages
        (
            "/v1beta/models/ant/claude-sonnet-4-5:streamGenerateContent?alt=sse",
            json!({"contents": [{"role": "user", "parts": [{"text": "hi"}]}]}),
            &["你好世界🚀🔥", "\"finishReason\":\"STOP\""],
        ),
        // Cross-protocol: Gemini -> OpenAI Chat
        (
            "/v1beta/models/oa-chat/gpt-4o:streamGenerateContent?alt=sse",
            json!({"contents": [{"role": "user", "parts": [{"text": "hi"}]}]}),
            &["你好", "世界🚀🔥", "\"finishReason\":\"STOP\""],
        ),
    ];

    for (path, payload, expected) in cases {
        let resp = client
            .post(gw.url(path))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "path={path} payload={payload}"
        );
        let raw = resp.bytes().await.unwrap();
        let text =
            std::str::from_utf8(&raw).unwrap_or_else(|e| panic!("invalid UTF-8 on {path}: {e}"));
        for needle in expected {
            assert!(
                text.contains(needle),
                "path={path} missing {needle:?} in:\n{text}"
            );
        }
    }
}

// =========================================================================
// 5. Slow-trickle 402 error body during failover classification is bounded
//    by a single total probe deadline (does not hang per-chunk).
// =========================================================================

#[tokio::test]
async fn slow_trickle_402_failover_probe_respects_total_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pri_origin = format!("http://{}", listener.local_addr().unwrap());
    let _pri = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (_head, body) = read_http_request(&mut sock).await;
                if !body.contains("trickle-402") {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await;
                    return;
                }
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 402 Payment Required\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                // Drip 1 byte every 200ms (well below 2s per-chunk timeout, but total > 2s).
                for &b in
                    b"{\"error\":{\"message\":\"slow trickle payment required without quota\"}}"
                {
                    let frame = [b'1', b'\r', b'\n', b, b'\r', b'\n'];
                    if sock.write_all(&frame).await.is_err() {
                        return;
                    }
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                let _ = sock.write_all(b"0\r\n\r\n").await;
            });
        }
    });

    let bak_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bak_origin = format!("http://{}", bak_listener.local_addr().unwrap());
    let _bak = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = bak_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let _ = read_http_request(&mut sock).await;
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    let gw = LiveGateway::start(
        home.path(),
        &[
            "--upstream",
            &pri_origin,
            "--fallback",
            &bak_origin,
            "--upstream-timeout-secs",
            "2",
            "--shared-idempotency",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();
    let t0 = Instant::now();
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .header("idempotency-key", "idem-trickle-402")
        .json(&json!({"model": "gpt-4o", "messages": [{"role": "user", "content": "trickle-402"}]}))
        .send()
        .await
        .unwrap();
    let header_elapsed = t0.elapsed();
    assert_eq!(resp.status(), StatusCode::PAYMENT_REQUIRED);
    // Probe must cap at ~2s total instead of dripping all 66 bytes * 200ms = 13.2s!
    assert!(
        header_elapsed >= Duration::from_millis(1700)
            && header_elapsed < Duration::from_millis(4500),
        "expected ~2s total probe deadline, got {header_elapsed:?}"
    );
}

// =========================================================================
// 6. Single-line SSE keepalive comments (: ping\n, : OPENROUTER PROCESSING\r\n)
//    pass when lasting > idle_timeout, while unterminated comment trickles
//    and comments after an open event field still time out at idle_timeout.
// =========================================================================

#[tokio::test]
async fn single_line_sse_keepalive_comments_pass_while_comment_trickles_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (_head, body) = read_http_request(&mut sock).await;
                let _ = sock.set_nodelay(true);
                let hdr = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

                if body.contains("keepalive-lf-ping") {
                    let _ = sock.write_all(hdr).await;
                    // 5 single-line `: ping\n` keepalives spaced 600ms apart = 3.0s (> 2s idle_timeout).
                    for _ in 0..5 {
                        let line = b": ping\n";
                        let frame = format!("{:x}\r\n", line.len());
                        if sock.write_all(frame.as_bytes()).await.is_err()
                            || sock.write_all(line).await.is_err()
                            || sock.write_all(b"\r\n").await.is_err()
                        {
                            return;
                        }
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_millis(600)).await;
                    }
                    let tail = concat!(
                        "data: {\"id\":\"kp1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"thought-done\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":3}}\n\n",
                        "data: [DONE]\n\n"
                    );
                    let frame = format!("{:x}\r\n{tail}\r\n0\r\n\r\n", tail.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                } else if body.contains("keepalive-openrouter-crlf") {
                    let _ = sock.write_all(hdr).await;
                    // 5 single-line `: OPENROUTER PROCESSING\r\n` keepalives spaced 600ms apart = 3.0s (> 2s idle_timeout).
                    for _ in 0..5 {
                        let line = b": OPENROUTER PROCESSING\r\n";
                        let frame = format!("{:x}\r\n", line.len());
                        if sock.write_all(frame.as_bytes()).await.is_err()
                            || sock.write_all(line).await.is_err()
                            || sock.write_all(b"\r\n").await.is_err()
                        {
                            return;
                        }
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_millis(600)).await;
                    }
                    let tail = concat!(
                        "data: {\"id\":\"kp2\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"openrouter-ok\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4}}\r\n\r\n",
                        "data: [DONE]\r\n\r\n"
                    );
                    let frame = format!("{:x}\r\n{tail}\r\n0\r\n\r\n", tail.len());
                    let _ = sock.write_all(frame.as_bytes()).await;
                } else if body.contains("unterminated-comment-trickle") {
                    let _ = sock.write_all(hdr).await;
                    // Trickle 1 byte every 250ms of an unterminated comment line (no \n or \r).
                    for &b in b": aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" {
                        let frame = [b'1', b'\r', b'\n', b, b'\r', b'\n'];
                        if sock.write_all(&frame).await.is_err() {
                            return;
                        }
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                } else if body.contains("comment-after-open-field") {
                    let _ = sock.write_all(hdr).await;
                    // Start an event field (`data: partial\n`) with NO blank line, then send `: ping\n` every 400ms.
                    let open = b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\n";
                    let first = format!("{:x}\r\n", open.len());
                    if sock.write_all(first.as_bytes()).await.is_err()
                        || sock.write_all(open).await.is_err()
                        || sock.write_all(b"\r\n").await.is_err()
                    {
                        return;
                    }
                    let _ = sock.flush().await;
                    for _ in 0..12 {
                        tokio::time::sleep(Duration::from_millis(400)).await;
                        let ping = b": ping\n";
                        let frame = format!("{:x}\r\n", ping.len());
                        if sock.write_all(frame.as_bytes()).await.is_err()
                            || sock.write_all(ping).await.is_err()
                            || sock.write_all(b"\r\n").await.is_err()
                        {
                            return;
                        }
                        let _ = sock.flush().await;
                    }
                }
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    let gw = LiveGateway::start(
        home.path(),
        &[
            "--upstream",
            &format!("http://{addr}"),
            "--upstream-timeout-secs",
            "2",
            "--stream-idle-secs",
            "2",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();
    let url = gw.url("/v1/chat/completions");

    // (a) Single-line `: ping\n` and `: OPENROUTER PROCESSING\r\n` lasting > 2s MUST succeed!
    for (tag, needle) in [
        ("keepalive-lf-ping", "thought-done"),
        ("keepalive-openrouter-crlf", "openrouter-ok"),
    ] {
        let t0 = Instant::now();
        let resp = client
            .post(&url)
            .json(&json!({"model": "gpt-4o", "stream": true, "messages": [{"role": "user", "content": tag}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{tag}");
        let body = resp
            .text()
            .await
            .unwrap_or_else(|e| panic!("{tag} falsely aborted: {e}"));
        let elapsed = t0.elapsed();
        assert!(
            elapsed >= Duration::from_millis(2800),
            "{tag} expected >2.8s slow-thinking stream, got {elapsed:?}"
        );
        assert!(body.contains(needle), "{tag} missing {needle}: {body}");
        assert!(body.contains("data: [DONE]"), "{tag} missing [DONE]");
    }

    // (b) Unterminated 1-byte trickled comment AND (c) comment after an open event field
    // MUST still abort around 2s idle_timeout!
    for tag in ["unterminated-comment-trickle", "comment-after-open-field"] {
        let t0 = Instant::now();
        let resp = client
            .post(&url)
            .json(&json!({"model": "gpt-4o", "stream": true, "messages": [{"role": "user", "content": tag}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{tag}");
        let (_body, errored) = drain_stream(resp).await;
        let elapsed = t0.elapsed();
        assert!(errored, "{tag} must abort with idle timeout");
        assert!(
            elapsed >= Duration::from_millis(1700) && elapsed < Duration::from_millis(4500),
            "{tag} expected ~2s timeout, got {elapsed:?}"
        );
    }
}
