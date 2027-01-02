//! Real loopback gateway coverage for ordered rule conditions.
use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn clean(home: &Path) -> Command {
    let mut c = Command::new(bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_")
            || matches!(
                k.as_str(),
                "HOME" | "USERPROFILE" | "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NO_PROXY"
            )
        {
            c.env_remove(k);
        }
    }
    c.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_HOME", home);
    c
}

async fn upstream(counter: Arc<AtomicUsize>) -> SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let count = Arc::clone(&counter);
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n > 0 {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                let body = br#"{"id":"synthetic","type":"message","content":[],"output":[]}"#;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(body).await;
            });
        }
    });
    addr
}

async fn named_upstream(
    name: &'static str,
    status: u16,
    log: Arc<Mutex<Vec<String>>>,
) -> SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                if stream.read(&mut buf).await.unwrap_or(0) > 0 {
                    log.lock().unwrap().push(name.to_owned());
                }
                let body = br#"{"id":"synthetic","type":"message","content":[],"output":[]}"#;
                let reason = if status == 200 {
                    "OK"
                } else {
                    "Service Unavailable"
                };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(body).await;
            });
        }
    });
    addr
}

fn gateway(home: &Path) -> (Child, String) {
    gateway_with_args(home, &[])
}

fn gateway_with_args(home: &Path, args: &[&str]) -> (Child, String) {
    let mut c = clean(home);
    let mut child = c
        .arg("serve")
        .args(["--listen", "127.0.0.1:0", "--duplicate-window-ms", "0"])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    use std::io::BufRead;
    std::io::BufReader::new(child.stderr.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    (child, v["address"].as_str().unwrap().to_owned())
}

#[tokio::test]
async fn messages_and_responses_route_rule_hits_and_fallbacks() {
    let home = TempDir::new().unwrap();
    let a = Arc::new(AtomicUsize::new(0));
    let b = Arc::new(AtomicUsize::new(0));
    let aa = upstream(Arc::clone(&a)).await;
    let bb = upstream(Arc::clone(&b)).await;
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let config = serde_json::json!({"schema_version":1,"providers":{
        "anthropic":{"name":"anthropic","protocol":"anthropic","base_url":format!("http://{aa}"),"auth":"passthrough","models":["m"]},
        "openai":{"name":"openai","protocol":"openai-responses","base_url":format!("http://{bb}"),"auth":"passthrough","models":["m"]}
    },"groups":{"g":{"name":"g","strategy":"failover","classifier":"anthropic/m","rules":[{"use":"openai/m","images":true,"tokens":2}],"targets":[{"provider":"anthropic","model":"m"},{"provider":"openai","model":"m"}]}},"agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut child, addr) = gateway(home.path());
    let client = reqwest::Client::new();
    for path in ["/v1/messages", "/v1/responses"] {
        let plain = if path.ends_with("messages") {
            serde_json::json!({"model":"group/g","messages":[{"role":"user","content":"   中文   "}]})
        } else {
            serde_json::json!({"model":"group/g","input":"   中文   "})
        };
        let image = if path.ends_with("messages") {
            serde_json::json!({"model":"group/g","messages":[{"role":"user","content":[{"type":"image","source":{"type":"url","url":"http://image.invalid"}}]}]})
        } else {
            serde_json::json!({"model":"group/g","input":[{"type":"input_image","image_url":"http://image.invalid"}]})
        };
        let _ = client
            .post(format!("http://{addr}{path}"))
            .json(&plain)
            .send()
            .await
            .unwrap();
        let _ = client
            .post(format!("http://{addr}{path}"))
            .json(&image)
            .send()
            .await
            .unwrap();
    }
    let ac = a.load(Ordering::SeqCst);
    let bc = b.load(Ordering::SeqCst);
    assert_eq!(ac, 2, "two fallback requests with no intent rule");
    assert_eq!(
        bc, 2,
        "one image-rule request per protocol, with no retries"
    );
    let _ = child.kill();
    let _ = child.wait();
}

#[tokio::test]
async fn nested_group_keeps_child_round_robin_and_parent_rule_priority() {
    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = named_upstream("a", 200, Arc::clone(&log)).await;
    let b = named_upstream("b", 200, Arc::clone(&log)).await;
    let c = named_upstream("c", 200, Arc::clone(&log)).await;
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let provider = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":"anthropic","base_url":format!("http://{url}"),"api_key":"synthetic","models":["m"]});
    let config = serde_json::json!({"schema_version":1,"providers":{"a":provider("a",a),"b":provider("b",b),"c":provider("c",c)},"groups":{
        "child":{"name":"child","strategy":"round-robin","targets":[{"provider":"a","model":"m"},{"provider":"b","model":"m"}]},
        "parent":{"name":"parent","strategy":"failover","classifier":"a/m","rules":[{"use":"c/m","images":true}],"targets":[{"provider":"group","model":"child"},{"provider":"c","model":"m"}]}
    },"agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut child, addr) = gateway(home.path());
    let client = reqwest::Client::new();
    let body = || serde_json::json!({"model":"group/parent","messages":[{"role":"user","content":"hello"}]});
    for _ in 0..3 {
        let response = client
            .post(format!("http://{addr}/v1/messages"))
            .json(&body())
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
    }
    let image = serde_json::json!({"model":"group/parent","messages":[{"role":"user","content":[{"type":"image","source":{"type":"url","url":"http://image.invalid"}}]}]});
    let response = client
        .post(format!("http://{addr}/v1/messages"))
        .json(&image)
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let response = client
        .post(format!("http://{addr}/v1/messages"))
        .json(&image)
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    for _ in 0..2 {
        let response = client
            .post(format!("http://{addr}/v1/messages"))
            .json(&body())
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
    }
    let seq = log.lock().unwrap().clone();
    assert_eq!(seq, ["a", "b", "a", "c", "c", "b", "a"]);
    let _ = child.kill();
    let _ = child.wait();
}

#[tokio::test]
async fn nested_group_failures_fall_back_only_after_child_is_exhausted() {
    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = named_upstream("a", 503, Arc::clone(&log)).await;
    let b = named_upstream("b", 200, Arc::clone(&log)).await;
    let c = named_upstream("c", 200, Arc::clone(&log)).await;
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let provider = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":"anthropic","base_url":format!("http://{url}"),"api_key":"synthetic","models":["m"]});
    let config = serde_json::json!({"schema_version":1,"providers":{"a":provider("a",a),"b":provider("b",b),"c":provider("c",c)},"groups":{
        "child":{"name":"child","strategy":"round-robin","targets":[{"provider":"a","model":"m"},{"provider":"b","model":"m"}]},
        "parent":{"name":"parent","strategy":"failover","targets":[{"provider":"group","model":"child"},{"provider":"c","model":"m"}]}
    },"agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut child, addr) = gateway_with_args(home.path(), &["--failover-on-5xx"]);
    let response = reqwest::Client::new().post(format!("http://{addr}/v1/messages"))
        .json(&serde_json::json!({"model":"group/parent","messages":[{"role":"user","content":"hello"}]}))
        .send().await.unwrap();
    assert!(response.status().is_success());
    let seq = log.lock().unwrap().clone();
    // One child member may fail, so the sibling recovers the request and C is untouched.
    assert_eq!(seq, ["a", "b"]);
    let _ = child.kill();
    let _ = child.wait();

    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = named_upstream("a", 503, Arc::clone(&log)).await;
    let b = named_upstream("b", 503, Arc::clone(&log)).await;
    let c = named_upstream("c", 200, Arc::clone(&log)).await;
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let provider = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":"anthropic","base_url":format!("http://{url}"),"api_key":"synthetic","models":["m"]});
    let config = serde_json::json!({"schema_version":1,"providers":{"a":provider("a",a),"b":provider("b",b),"c":provider("c",c)},"groups":{
        "child":{"name":"child","strategy":"round-robin","targets":[{"provider":"a","model":"m"},{"provider":"b","model":"m"}]},
        "parent":{"name":"parent","strategy":"failover","targets":[{"provider":"group","model":"child"},{"provider":"c","model":"m"}]}
    },"agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut child, addr) = gateway_with_args(home.path(), &["--failover-on-5xx"]);
    let response = reqwest::Client::new().post(format!("http://{addr}/v1/messages"))
        .json(&serde_json::json!({"model":"group/parent","messages":[{"role":"user","content":"hello"}]}))
        .send().await.unwrap();
    assert!(response.status().is_success());
    let seq = log.lock().unwrap().clone();
    assert_eq!(seq, ["a", "b", "c"]);
    let _ = child.kill();
    let _ = child.wait();
}

/// Loopback upstream that records which request id (`rid:<id>` in the body)
/// reached it and answers with a status that can be switched mid-test.
struct Member {
    status: Arc<std::sync::atomic::AtomicU16>,
    addr: SocketAddr,
}

async fn recording_upstream(name: &'static str, log: Arc<Mutex<Vec<(String, String)>>>) -> Member {
    let status = Arc::new(std::sync::atomic::AtomicU16::new(200));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = Arc::clone(&status);
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let log = Arc::clone(&log);
            let status = shared.load(Ordering::SeqCst);
            tokio::spawn(async move {
                // Read the full request: headers, then content-length bytes.
                let mut raw = Vec::new();
                let mut buf = [0u8; 8192];
                let body_start = loop {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&raw[..body_start]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while raw.len() < body_start + len {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let body = String::from_utf8_lossy(&raw[body_start..]).into_owned();
                let rid = body
                    .split("rid:")
                    .nth(1)
                    .map(|rest| {
                        rest.chars()
                            .take_while(|c| c.is_ascii_alphanumeric())
                            .collect()
                    })
                    .unwrap_or_default();
                log.lock().unwrap().push((rid, name.to_owned()));
                let payload = br#"{"id":"synthetic","type":"message","content":[],"output":[]}"#;
                let reason = if status == 200 {
                    "OK"
                } else {
                    "Service Unavailable"
                };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(payload).await;
            });
        }
    });
    Member { status, addr }
}

fn rotation_body(route: &str, group: &str, rid: &str, image: bool) -> serde_json::Value {
    let text = format!("中文 rid:{rid}");
    if route == "/v1/messages" {
        let content = if image {
            serde_json::json!([{"type":"text","text":text},{"type":"image","source":{"type":"url","url":"http://img.invalid"}}])
        } else {
            serde_json::json!(text)
        };
        serde_json::json!({"model":format!("group/{group}"),"max_tokens":16,"messages":[{"role":"user","content":content}]})
    } else {
        let input = if image {
            serde_json::json!([{"role":"user","content":[{"type":"input_text","text":text},{"type":"input_image","image_url":"http://img.invalid"}]}])
        } else {
            serde_json::json!(text)
        };
        serde_json::json!({"model":format!("group/{group}"),"input":input})
    }
}

/// Upstreams hit by one request id, in attempt order.
fn hits(log: &Mutex<Vec<(String, String)>>, rid: &str) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(r, _)| r == rid)
        .map(|(_, n)| n.clone())
        .collect()
}

async fn rotation_matrix(protocol: &str, route: &'static str) {
    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = recording_upstream("a", Arc::clone(&log)).await;
    let b = recording_upstream("b", Arc::clone(&log)).await;
    let c = recording_upstream("c", Arc::clone(&log)).await;
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let provider = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":protocol,"base_url":format!("http://{url}"),"api_key":"synthetic","models":["m"]});
    let config = serde_json::json!({"schema_version":1,"providers":{"a":provider("a",a.addr),"b":provider("b",b.addr),"c":provider("c",c.addr)},"groups":{
        "child":{"name":"child","strategy":"round-robin","targets":[{"provider":"a","model":"m"},{"provider":"b","model":"m"}]},
        "parent":{"name":"parent","strategy":"failover","classifier":"a/m","rules":[{"use":"c/m","images":true}],"targets":[{"provider":"group","model":"child"},{"provider":"c","model":"m"}]},
        "direct":{"name":"direct","strategy":"failover","classifier":"a/m","rules":[{"use":"group/child","intent":"child"}],"targets":[{"provider":"c","model":"m"},{"provider":"group","model":"child"}]}
    },"agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut gw, addr) = gateway_with_args(home.path(), &["--failover-on-5xx"]);
    let client = reqwest::Client::new();
    let send = |group: &'static str, rid: &str, image: bool, intent: Option<&'static str>| {
        let mut req = client
            .post(format!("http://{addr}{route}"))
            .json(&rotation_body(route, group, rid, image));
        if let Some(intent) = intent {
            req = req.header("x-magpie-intent", intent);
        }
        async move { req.send().await.unwrap().status().as_u16() }
    };
    let label = |rid: &str| format!("{protocol} {route} {rid}");

    // Plain A/B/A, then 1, 2 and 3 image requests served by C: none of them
    // enters the child, so the child resumes at B, then A.
    let mut primaries = Vec::new();
    for (i, image) in [
        false, false, false, true, false, true, true, false, true, true, true, false, false,
    ]
    .into_iter()
    .enumerate()
    {
        let rid = format!("s{i}");
        assert_eq!(
            send("parent", &rid, image, None).await,
            200,
            "{}",
            label(&rid)
        );
        let got = hits(&log, &rid);
        assert_eq!(got.len(), 1, "{} {got:?}", label(&rid));
        primaries.push(got[0].clone());
    }
    assert_eq!(
        primaries,
        [
            "a", "b", "a", "c", "b", "c", "c", "a", "c", "c", "c", "b", "a"
        ],
        "{protocol} {route}"
    );

    // C fails on an image request: the child is entered once (B), and the
    // next plain request continues the rotation at A.
    c.status.store(503, Ordering::SeqCst);
    assert_eq!(send("parent", "cf", true, None).await, 200);
    c.status.store(200, Ordering::SeqCst);
    assert_eq!(hits(&log, "cf"), ["c", "b"], "{}", label("cf"));
    assert_eq!(send("parent", "afterc", false, None).await, 200);
    assert_eq!(hits(&log, "afterc"), ["a"], "{}", label("afterc"));

    // A rule that selects the child directly still rotates it.
    for (rid, want) in [("d1", "b"), ("d2", "a"), ("d3", "b")] {
        assert_eq!(send("direct", rid, false, Some("child")).await, 200);
        assert_eq!(hits(&log, rid), [want], "{}", label(rid));
    }

    // Every child member fails: the request falls back to C after trying
    // both, consuming exactly one child turn.
    a.status.store(503, Ordering::SeqCst);
    b.status.store(503, Ordering::SeqCst);
    assert_eq!(send("parent", "allf", false, None).await, 200);
    a.status.store(200, Ordering::SeqCst);
    b.status.store(200, Ordering::SeqCst);
    assert_eq!(hits(&log, "allf"), ["a", "b", "c"], "{}", label("allf"));
    assert_eq!(send("parent", "afterall", false, None).await, 200);
    assert_eq!(hits(&log, "afterall"), ["b"], "{}", label("afterall"));

    // Interleaved concurrent requests: each plain request consumes exactly one
    // child turn and image requests consume none, so turns split evenly.
    let jobs: Vec<_> = (0..24)
        .map(|i| {
            let rid = format!("n{i}");
            let image = i % 3 == 0;
            let fut = send("parent", &rid, image, None);
            async move { (rid, image, fut.await) }
        })
        .collect();
    let results = futures_util::future::join_all(jobs).await;
    let (mut ac, mut bc) = (0, 0);
    for (rid, image, status) in results {
        assert_eq!(status, 200, "{}", label(&rid));
        let got = hits(&log, &rid);
        assert_eq!(got.len(), 1, "{} {got:?}", label(&rid));
        match (image, got[0].as_str()) {
            (true, "c") => {}
            (false, "a") => ac += 1,
            (false, "b") => bc += 1,
            other => panic!("{} unexpected {other:?}", label(&rid)),
        }
    }
    assert_eq!((ac, bc), (8, 8), "{protocol} {route}");
    // The rotation is still aligned after the burst.
    for (rid, want) in [("z1", "a"), ("z2", "b")] {
        assert_eq!(send("parent", rid, false, None).await, 200);
        assert_eq!(hits(&log, rid), [want], "{}", label(rid));
    }
    let _ = gw.kill();
    let _ = gw.wait();
}

#[tokio::test]
async fn nested_round_robin_consumes_turns_only_on_entry_for_messages() {
    rotation_matrix("anthropic", "/v1/messages").await;
}

#[tokio::test]
async fn nested_round_robin_consumes_turns_only_on_entry_for_responses() {
    rotation_matrix("openai-responses", "/v1/responses").await;
}

/// One recorded classifier call: lowercased header block and body.
type ClassifierCall = (String, String);

/// Loopback classifier. It answers in both Messages (`content[0].text`) and
/// Responses (`output_text`) shapes with a switchable label and delay.
struct Classifier {
    addr: SocketAddr,
    reply: Arc<Mutex<String>>,
    delay_ms: Arc<std::sync::atomic::AtomicU64>,
    calls: Arc<Mutex<Vec<ClassifierCall>>>,
}

async fn classifier_upstream() -> Classifier {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let reply = Arc::new(Mutex::new("followup".to_owned()));
    let delay_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (r, d, c) = (
        Arc::clone(&reply),
        Arc::clone(&delay_ms),
        Arc::clone(&calls),
    );
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (r, d, c) = (Arc::clone(&r), Arc::clone(&d), Arc::clone(&c));
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 8192];
                let start = loop {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&raw[..start]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while raw.len() < start + len {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let body = String::from_utf8_lossy(&raw[start..]).into_owned();
                c.lock().unwrap().push((head, body));
                let delay = d.load(Ordering::SeqCst);
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                let label = r.lock().unwrap().clone();
                let payload = serde_json::to_vec(&serde_json::json!({
                    "content":[{"type":"text","text":label}],"output_text":label
                }))
                .unwrap();
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&payload).await;
            });
        }
    });
    Classifier {
        addr,
        reply,
        delay_ms,
        calls,
    }
}

/// A valid request whose current user turn is `text`.
fn classify_body(route: &str, group: &str, text: &str, blocks: bool) -> serde_json::Value {
    if route == "/v1/messages" {
        let content = if blocks {
            serde_json::json!([{"type":"text","text":text}])
        } else {
            serde_json::json!(text)
        };
        serde_json::json!({"model":format!("group/{group}"),"max_tokens":16,"messages":[{"role":"user","content":content}]})
    } else if blocks {
        serde_json::json!({"model":format!("group/{group}"),"input":[{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}]})
    } else {
        serde_json::json!({"model":format!("group/{group}"),"input":text})
    }
}

/// A valid request whose last turn carries only tool output, after history
/// that holds secret markers.
fn tool_only_body(route: &str) -> serde_json::Value {
    if route == "/v1/messages" {
        serde_json::json!({"model":"group/g","max_tokens":16,"messages":[
            {"role":"user","content":"HISTORY-SECRET user question"},
            {"role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"lookup","input":{"q":"TOOL-INPUT-SECRET"}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"TOOL-RESULT-SECRET"}]}
        ]})
    } else {
        serde_json::json!({"model":"group/g","input":[
            {"type":"message","role":"user","content":"HISTORY-SECRET user question"},
            {"type":"function_call","call_id":"call_1","name":"lookup","arguments":"{\"q\":\"TOOL-INPUT-SECRET\"}"},
            {"type":"function_call_output","call_id":"call_1","output":"TOOL-RESULT-SECRET"}
        ]})
    }
}

async fn classifier_matrix(protocol: &str, route: &'static str) {
    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = recording_upstream("a", Arc::clone(&log)).await;
    let b = recording_upstream("b", Arc::clone(&log)).await;
    let clf = classifier_upstream().await;
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let provider = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":protocol,"base_url":format!("http://{url}"),"api_key":format!("synthetic-{name}"),"models":["m"]});
    let rules = serde_json::json!([{"use":"b/m","intent":"followup"}]);
    let targets = serde_json::json!([{"provider":"a","model":"m"},{"provider":"b","model":"m"}]);
    let config = serde_json::json!({"schema_version":1,
        "providers":{"a":provider("a",a.addr),"b":provider("b",b.addr),"clf":provider("clf",clf.addr)},
        "groups":{
            "g":{"name":"g","strategy":"failover","classifier":"clf/m","rules":rules,"targets":targets},
            "plain":{"name":"plain","strategy":"failover","rules":rules,"targets":targets}
        },"agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut gw, addr) = gateway(home.path());
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let label = |case: &str| format!("{protocol} {route} {case}");
    let send = |body: serde_json::Value| {
        let req = client.post(format!("http://{addr}{route}")).json(&body);
        async move { req.send().await.unwrap().status().as_u16() }
    };
    let calls = || clf.calls.lock().unwrap().len();
    let last_hit = || log.lock().unwrap().last().map(|(_, n)| n.clone());
    let hit_count = || log.lock().unwrap().len();

    // A valid label routes to the rule target; a string and a text-block
    // array both classify, one call per request.
    for (i, blocks) in [false, true].into_iter().enumerate() {
        let text = format!("valid rid:v{i}");
        assert_eq!(
            send(classify_body(route, "g", &text, blocks)).await,
            200,
            "{}",
            label("valid")
        );
        assert_eq!(calls(), i + 1, "{}", label("valid calls"));
        assert_eq!(
            last_hit().as_deref(),
            Some("b"),
            "{}",
            label("valid target")
        );
        let (head, body) = clf.calls.lock().unwrap()[i].clone();
        assert!(body.contains(&text), "{} {body}", label("valid prompt"));
        assert!(body.contains("followup"), "{}", label("labels offered"));
        assert!(
            !head.contains("x-magpie-intent"),
            "{}",
            label("intent header")
        );
        assert!(
            head.contains("synthetic-clf"),
            "{}",
            label("classifier credential")
        );
        if protocol == "anthropic" {
            assert!(
                head.contains("anthropic-version"),
                "{}",
                label("anthropic-version")
            );
        }
    }

    // Unknown label and a classifier slower than its deadline both fall back
    // to declaration order.
    *clf.reply.lock().unwrap() = "mystery".into();
    assert_eq!(
        send(classify_body(route, "g", "unknown rid:u1", false)).await,
        200
    );
    assert_eq!(calls(), 3, "{}", label("unknown calls"));
    assert_eq!(
        last_hit().as_deref(),
        Some("a"),
        "{}",
        label("unknown target")
    );
    *clf.reply.lock().unwrap() = "followup".into();
    clf.delay_ms.store(3_000, Ordering::SeqCst);
    let started = std::time::Instant::now();
    assert_eq!(
        send(classify_body(route, "g", "timeout rid:t1", false)).await,
        200
    );
    clf.delay_ms.store(0, Ordering::SeqCst);
    assert_eq!(calls(), 4, "{}", label("timeout calls"));
    assert_eq!(
        last_hit().as_deref(),
        Some("a"),
        "{}",
        label("timeout target")
    );
    assert!(
        started.elapsed() < std::time::Duration::from_millis(2_900),
        "{}",
        label("timeout bound")
    );

    // A last turn with only tool output sends nothing to the classifier.
    let before = hit_count();
    assert_eq!(
        send(tool_only_body(route)).await,
        200,
        "{}",
        label("tool-only")
    );
    assert_eq!(calls(), 4, "{}", label("tool-only calls"));
    assert_eq!(hit_count(), before + 1);
    assert_eq!(
        last_hit().as_deref(),
        Some("a"),
        "{}",
        label("tool-only target")
    );

    // A valid group with intent rules but no classifier makes no call.
    assert_eq!(
        send(classify_body(route, "plain", "plain rid:p1", false)).await,
        200
    );
    assert_eq!(calls(), 4, "{}", label("no classifier calls"));
    assert_eq!(
        last_hit().as_deref(),
        Some("a"),
        "{}",
        label("no classifier target")
    );

    for (_, body) in clf.calls.lock().unwrap().iter() {
        for secret in ["HISTORY-SECRET", "TOOL-INPUT-SECRET", "TOOL-RESULT-SECRET"] {
            assert!(
                !body.contains(secret),
                "{} leaked {secret}",
                label("privacy")
            );
        }
    }
    let _ = gw.kill();
    let _ = gw.wait();
}

#[tokio::test]
async fn messages_classifier_routes_valid_labels_and_falls_back_safely() {
    classifier_matrix("anthropic", "/v1/messages").await;
}

#[tokio::test]
async fn responses_classifier_routes_valid_labels_and_falls_back_safely() {
    classifier_matrix("openai-responses", "/v1/responses").await;
}

/// Injected reply: status, JSON body and extra headers.
type Fault = (u16, String, Vec<(String, String)>);

/// Upstream answering in its own protocol, with a switchable status and body,
/// recording which request id reached it.
struct ProtoMember {
    addr: SocketAddr,
    fault: Arc<Mutex<Option<Fault>>>,
}

async fn proto_upstream(
    name: &'static str,
    protocol: &'static str,
    log: Arc<Mutex<Vec<(String, String)>>>,
) -> ProtoMember {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let fault: Arc<Mutex<Option<Fault>>> = Arc::new(Mutex::new(None));
    let shared = Arc::clone(&fault);
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let log = Arc::clone(&log);
            let fault = shared.lock().unwrap().clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 8192];
                let start = loop {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&raw[..start]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while raw.len() < start + len {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let body = String::from_utf8_lossy(&raw[start..]).into_owned();
                let rid: String = body
                    .split("rid:")
                    .nth(1)
                    .map(|r| {
                        r.chars()
                            .take_while(|c| c.is_ascii_alphanumeric())
                            .collect()
                    })
                    .unwrap_or_default();
                log.lock().unwrap().push((rid, name.to_owned()));
                let (status, payload, extra) = fault.unwrap_or_else(|| {
                    let text = format!("{name}-ok");
                    let ok = match protocol {
                        "anthropic" => serde_json::json!({"id":"msg_1","type":"message","role":"assistant","model":"m","content":[{"type":"text","text":text}],"stop_reason":"end_turn","stop_sequence":null,"usage":{"input_tokens":3,"output_tokens":1}}),
                        "openai-responses" => serde_json::json!({"id":"resp_1","object":"response","status":"completed","model":"m","output":[{"type":"message","id":"m1","role":"assistant","status":"completed","content":[{"type":"output_text","text":text,"annotations":[]}]}],"usage":{"input_tokens":3,"output_tokens":1,"total_tokens":4}}),
                        _ => serde_json::json!({"id":"c1","object":"chat.completion","created":1,"model":"m","choices":[{"index":0,"message":{"role":"assistant","content":text},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":1,"total_tokens":4}}),
                    };
                    (200, ok.to_string(), Vec::new())
                });
                let mut head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n",
                    payload.len()
                );
                for (k, v) in extra {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(payload.as_bytes()).await;
            });
        }
    });
    ProtoMember { addr, fault }
}

/// Parent `failover [group/child, c]`, child `round-robin [a, b]`. The client
/// protocol differs from every member's, so each answer is bridged. A 429 or a
/// budget 422 from the child's chosen member moves to its sibling and cools the
/// member down; once both are cooling, the parent falls back to C. Members
/// outside the request's turn are untouched.
async fn nested_cross_protocol_cooldown(route: &'static str) {
    let member_protocol = if route == "/v1/messages" {
        "openai-responses"
    } else {
        "anthropic"
    };
    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = proto_upstream("a", member_protocol, Arc::clone(&log)).await;
    let b = proto_upstream("b", member_protocol, Arc::clone(&log)).await;
    let c = proto_upstream("c", member_protocol, Arc::clone(&log)).await;
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let provider = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":member_protocol,"base_url":format!("http://{url}"),"api_key":"synthetic","models":["m"]});
    let config = serde_json::json!({"schema_version":1,"providers":{"a":provider("a",a.addr),"b":provider("b",b.addr),"c":provider("c",c.addr)},"groups":{
        "child":{"name":"child","strategy":"round-robin","targets":[{"provider":"a","model":"m"},{"provider":"b","model":"m"}]},
        "parent":{"name":"parent","strategy":"failover","targets":[{"provider":"group","model":"child"},{"provider":"c","model":"m"}]}
    },"agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut gw, addr) = gateway(home.path());
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let body = |rid: &str| {
        let text = format!("hello rid:{rid}");
        if route == "/v1/messages" {
            serde_json::json!({"model":"group/parent","max_tokens":16,"messages":[{"role":"user","content":text}]})
        } else {
            serde_json::json!({"model":"group/parent","input":text})
        }
    };
    let send = |rid: &'static str| {
        let req = client
            .post(format!("http://{addr}{route}"))
            .json(&body(rid));
        async move {
            let resp = req.send().await.unwrap();
            let status = resp.status().as_u16();
            let provider = resp
                .headers()
                .get("x-magpie-provider")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();
            let text = resp.text().await.unwrap();
            (status, provider, text)
        }
    };
    let hits = |rid: &str| -> Vec<String> {
        log.lock()
            .unwrap()
            .iter()
            .filter(|(r, _)| r == rid)
            .map(|(_, n)| n.clone())
            .collect()
    };
    let cooled = || async {
        let st: serde_json::Value = client
            .get(format!("http://{addr}/api/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        st["cooldowns"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|c| c["key"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>()
    };
    let ctx = |rid: &str| format!("{route} {rid}");
    let shaped = |text: &str, who: &str| {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let want = format!("{who}-ok");
        if route == "/v1/messages" {
            v["type"] == "message" && v["content"][0]["text"] == want.as_str()
        } else {
            v["object"] == "response" && text.contains(&want)
        }
    };

    // Turn 0 enters A: a 429 with retry-after moves to sibling B, bridged.
    *a.fault.lock().unwrap() = Some((
        429,
        r#"{"error":{"type":"rate_limit_error","message":"rate limited"}}"#.into(),
        vec![("retry-after".into(), "600".into())],
    ));
    let (status, provider, text) = send("r1").await;
    assert_eq!(
        (status, provider.as_str()),
        (200, "b"),
        "{} {text}",
        ctx("r1")
    );
    assert!(shaped(&text, "b"), "{} {text}", ctx("r1"));
    assert_eq!(hits("r1"), ["a", "b"], "{}", ctx("r1"));
    assert!(
        cooled().await.iter().any(|k| k.starts_with("a")),
        "{}",
        ctx("a cooldown")
    );

    // Turn 1 enters B: a budget 422 moves past cooling A to the parent's C.
    *b.fault.lock().unwrap() = Some((
        422,
        r#"{"error":{"code":"budget_exceeded","message":"Budget has been exceeded"}}"#.into(),
        Vec::new(),
    ));
    let (status, provider, text) = send("r2").await;
    assert_eq!(
        (status, provider.as_str()),
        (200, "c"),
        "{} {text}",
        ctx("r2")
    );
    assert!(shaped(&text, "c"), "{} {text}", ctx("r2"));
    assert_eq!(hits("r2"), ["b", "c"], "{}", ctx("r2"));
    let keys = cooled().await;
    assert!(
        keys.iter().any(|k| k.starts_with("b")),
        "{} {keys:?}",
        ctx("b cooldown")
    );

    // Both child members cool down even after they recover: C answers alone.
    *a.fault.lock().unwrap() = None;
    *b.fault.lock().unwrap() = None;
    for rid in ["r3", "r4"] {
        let (status, provider, _) = send(rid).await;
        assert_eq!((status, provider.as_str()), (200, "c"), "{}", ctx(rid));
        assert_eq!(hits(rid), ["c"], "{}", ctx(rid));
    }

    // A validation 422 is not a budget refusal: no move, no cooldown on C.
    *c.fault.lock().unwrap() = Some((
        422,
        r#"{"error":{"code":"invalid_parameter","message":"invalid input"}}"#.into(),
        Vec::new(),
    ));
    let (status, _, _) = send("r5").await;
    assert_eq!(status, 422, "{}", ctx("r5"));
    assert_eq!(hits("r5"), ["c"], "{}", ctx("r5"));
    assert!(
        !cooled().await.iter().any(|k| k.starts_with("c")),
        "{}",
        ctx("c cooldown")
    );
    let _ = gw.kill();
    let _ = gw.wait();
}

#[tokio::test]
async fn messages_nested_group_cools_child_members_across_protocols() {
    nested_cross_protocol_cooldown("/v1/messages").await;
}

#[tokio::test]
async fn responses_nested_group_cools_child_members_across_protocols() {
    nested_cross_protocol_cooldown("/v1/responses").await;
}

/// A Chat classifier behind a base URL with a path prefix: the request keeps
/// the prefix (`Url::join` dropped it), and a Chat-only reply is read.
#[tokio::test]
async fn chat_classifier_keeps_base_path_and_reads_chat_replies() {
    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = recording_upstream("a", Arc::clone(&log)).await;
    let b = recording_upstream("b", Arc::clone(&log)).await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let clf_addr = listener.local_addr().unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&lines);
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 8192];
                let start = loop {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&raw[..start]).into_owned();
                seen.lock()
                    .unwrap()
                    .push(head.lines().next().unwrap_or_default().to_owned());
                let len = head
                    .to_ascii_lowercase()
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:").map(str::to_owned))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while raw.len() < start + len {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let (status, payload) = if head.starts_with("POST /api/v1/chat/completions ") {
                    ("200 OK", serde_json::json!({"id":"c","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":" followup "},"finish_reason":"stop"}]}).to_string())
                } else {
                    ("404 Not Found", "{}".to_owned())
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let member = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":"anthropic","base_url":format!("http://{url}"),"api_key":format!("synthetic-{name}"),"models":["m"]});
    let config = serde_json::json!({"schema_version":1,
        "providers":{"a":member("a",a.addr),"b":member("b",b.addr),
            "clf":{"name":"clf","protocol":"openai","base_url":format!("http://{clf_addr}/api"),"api_key":"synthetic-clf","models":["m"]}},
        "groups":{"g":{"name":"g","strategy":"failover","classifier":"clf/m",
            "rules":[{"use":"b/m","intent":"followup"}],
            "targets":[{"provider":"a","model":"m"},{"provider":"b","model":"m"}]}},
        "agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let (mut gw, addr) = gateway(home.path());
    let status = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://{addr}/v1/messages"))
        .json(&classify_body("/v1/messages", "g", "chat rid:c1", false))
        .send()
        .await
        .unwrap()
        .status();
    let _ = gw.kill();
    let _ = gw.wait();
    assert_eq!(status, 200);
    assert_eq!(
        *lines.lock().unwrap(),
        ["POST /api/v1/chat/completions HTTP/1.1"]
    );
    assert_eq!(
        log.lock().unwrap().last().map(|(_, n)| n.as_str()),
        Some("b"),
        "the Chat label must route to the rule target"
    );
}

/// Requests the gateway turns away itself because every member is cooling
/// down never reached an upstream, so they must not use up the duplicate
/// budget: a client that resends the same body keeps seeing the cooldown
/// and its Retry-After, not `duplicate_request`.
#[tokio::test]
async fn cooldown_rejections_do_not_count_as_duplicates() {
    let home = TempDir::new().unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let up = listener.local_addr().unwrap();
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let counter = Arc::clone(&counter);
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let read = stream.read(&mut buf).await.unwrap_or(0);
                // Count model calls only; the gateway's health probe is not one.
                let n = if buf[..read].starts_with(b"POST /v1/messages") {
                    counter.fetch_add(1, Ordering::SeqCst) + 1
                } else {
                    0
                };
                let body = format!(
                    r#"{{"type":"error","error":{{"type":"rate_limit_error","message":"slow down {n}"}}}}"#
                );
                let reply = format!(
                    "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nretry-after: 30\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let config = serde_json::json!({"schema_version":1,
        "providers":{"a":{"name":"a","protocol":"anthropic","base_url":format!("http://{up}"),"api_key":"synthetic-a","models":["m"]}},
        "groups":{"g":{"name":"g","strategy":"failover","targets":[{"provider":"a","model":"m"}]}},
        "agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let mut child = clean(home.path())
        .args(["serve", "--listen", "127.0.0.1:0"])
        .args([
            "--duplicate-window-ms",
            "60000",
            "--max-identical-requests",
            "2",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    {
        use std::io::BufRead;
        std::io::BufReader::new(child.stderr.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
    }
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    let addr = v["address"].as_str().unwrap().to_owned();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let body = serde_json::json!({"model":"group/g","max_tokens":8,"messages":[{"role":"user","content":"same body rid:d1"}]});
    let mut seen = Vec::new();
    for _ in 0..5 {
        let r = client
            .post(format!("http://{addr}/v1/messages"))
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        let code = v["error"]["code"]
            .as_str()
            .or_else(|| v["error"]["type"].as_str())
            .unwrap_or_default()
            .to_owned();
        seen.push((status, code));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "only the first reached upstream: {seen:?}"
    );
    assert_eq!(seen[0], (429, "rate_limit_error".to_owned()));
    for (i, got) in seen.iter().enumerate().skip(1) {
        assert_eq!(
            *got,
            (429, "all_accounts_in_cooldown".to_owned()),
            "request {i}: {seen:?}"
        );
    }
}

/// A classifier that fails (HTTP 503, past its deadline, or an unreadable
/// reply) still falls back to declaration order, and every failure is
/// visible: a warn event on stderr and a count plus the latest reason in
/// `/api/status`. Neither carries the classifier key or the user's text.
#[tokio::test]
async fn classifier_failures_are_logged_and_shown_in_status() {
    let home = TempDir::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = recording_upstream("a", Arc::clone(&log)).await;
    let b = recording_upstream("b", Arc::clone(&log)).await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let clf_addr = listener.local_addr().unwrap();
    // Which failure the classifier plays: 0 = 503, 1 = slow, 2 = garbage,
    // 3 = a well-formed Chat reply naming no known intent.
    let mode = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let clf_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (m, h) = (Arc::clone(&mode), Arc::clone(&clf_hits));
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (m, h) = (Arc::clone(&m), Arc::clone(&h));
            tokio::spawn(async move {
                let mut buf = [0u8; 16384];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if !buf[..n].starts_with(b"POST ") {
                    return;
                }
                h.fetch_add(1, Ordering::SeqCst);
                let reply = match m.load(Ordering::SeqCst) {
                    0 => "HTTP/1.1 503 Service Unavailable\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}".to_owned(),
                    1 => {
                        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                        return;
                    }
                    2 => "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 9\r\nconnection: close\r\n\r\nnot json!".to_owned(),
                    _ => {
                        let body = r#"{"choices":[{"index":0,"message":{"role":"assistant","content":"mystery"},"finish_reason":"stop"}]}"#;
                        format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
                    }
                };
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let member = |name: &str, url: SocketAddr| serde_json::json!({"name":name,"protocol":"anthropic","base_url":format!("http://{url}"),"api_key":format!("synthetic-{name}"),"models":["m"]});
    let config = serde_json::json!({"schema_version":1,
        "providers":{"a":member("a",a.addr),"b":member("b",b.addr),
            "clf":{"name":"clf","protocol":"openai","base_url":format!("http://{clf_addr}"),"api_key":"synthetic-clf-secret","models":["m"]}},
        "groups":{"g":{"name":"g","strategy":"failover","classifier":"clf/m",
            "rules":[{"use":"b/m","intent":"special"}],
            "targets":[{"provider":"a","model":"m"},{"provider":"b","model":"m"}]}},
        "agent_routes":{}});
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let mut child = clean(home.path())
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--duplicate-window-ms",
            "0",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let first = rx.recv().unwrap();
    let addr = serde_json::from_str::<serde_json::Value>(&first).unwrap()["address"]
        .as_str()
        .unwrap()
        .to_owned();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut lines = Vec::new();
    let drain = |lines: &mut Vec<String>| {
        while let Ok(line) = rx.recv_timeout(std::time::Duration::from_millis(300)) {
            lines.push(line);
        }
    };
    for (i, expect) in ["http_503", "timeout", "reply_unreadable"]
        .iter()
        .enumerate()
    {
        mode.store(i, Ordering::SeqCst);
        let text = format!("PRIVATE-USER-TEXT-{i} rid:f{i}");
        let status = client
            .post(format!("http://{addr}/v1/messages"))
            .json(&classify_body("/v1/messages", "g", &text, false))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 200, "{expect}");
        assert_eq!(
            clf_hits.load(Ordering::SeqCst),
            i + 1,
            "{expect}: one classifier call"
        );
        assert_eq!(
            log.lock().unwrap().len(),
            i + 1,
            "{expect}: one member call"
        );
        assert_eq!(
            log.lock()
                .unwrap()
                .last()
                .map(|(_, n)| n.clone())
                .as_deref(),
            Some("a"),
            "{expect}: falls back to declaration order"
        );
        drain(&mut lines);
        let events: Vec<serde_json::Value> = lines
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .filter(|v: &serde_json::Value| v["event"] == "intent_classifier_failed")
            .collect();
        assert_eq!(events.len(), i + 1, "{expect}: {lines:?}");
        let event = events.last().unwrap();
        assert_eq!(event["level"], "warn");
        assert_eq!(event["group"], "g");
        assert_eq!(event["classifier"], "clf/m");
        assert_eq!(event["reason"], *expect);
        assert_eq!(event["fallback"], "a/m");
        let st: serde_json::Value = client
            .get(format!("http://{addr}/api/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(st["classifier_failures"]["count"], i as u64 + 1, "{expect}");
        assert_eq!(st["classifier_failures"]["last"]["reason"], *expect);
        assert_eq!(st["classifier_failures"]["last"]["fallback"], "a/m");
        let shown = format!("{st} {lines:?}");
        assert!(
            !shown.contains("synthetic-clf-secret"),
            "{expect}: key leaked"
        );
        assert!(
            !shown.contains("PRIVATE-USER-TEXT"),
            "{expect}: user text leaked"
        );
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(log.lock().unwrap().iter().all(|(_, n)| n == "a"));
}
