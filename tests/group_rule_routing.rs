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
