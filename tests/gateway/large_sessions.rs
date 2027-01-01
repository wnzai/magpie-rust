use super::*;
use tokio::sync::mpsc;

/// A message with every prompt cache mark taken out.
fn without_cache_marks(message: &Value) -> Value {
    let mut message = message.clone();
    if let Some(blocks) = message["content"].as_array_mut() {
        for block in blocks {
            if let Some(block) = block.as_object_mut() {
                block.remove("cache_control");
            }
        }
    }
    message
}

async fn fixture(args: &[&str]) -> (Gateway, mpsc::UnboundedReceiver<Value>) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let (tx, rx) = mpsc::unbounded_channel();
    let ids = Arc::new(AtomicUsize::new(0));
    let app = Router::new().fallback(move |r: Request| {
        let tx = tx.clone();
        let id = ids.fetch_add(1, Ordering::SeqCst);
        async move {
            assert_eq!(r.uri().path(), "/v1/messages");
            let mut req: Value = serde_json::from_slice(&to_bytes(r.into_body(), 32*MIB).await.unwrap()).unwrap();
            tx.send(req["messages"].take()).unwrap();
            Json(json!({
                "id": format!("msg_{id}"), "type":"message","role":"assistant","model":"claude-mock",
                "content":[{"type":"text","text":format!("answer{id}")}],
                "stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}
            }))
        }
    });
    let task = tokio::spawn(async move { axum::serve(server, app).await.unwrap() });
    let mut options = vec![
        "--anthropic-upstream",
        &base,
        "--anthropic-api-key",
        "mock",
        "--max-task-requests",
        "100",
    ];
    options.extend_from_slice(args);
    let mut gateway = Gateway::start_with(&base, &options).await;
    gateway._upstream = Some(task);
    (gateway, rx)
}

async fn send(
    g: &Gateway,
    input: &str,
    previous: Option<&str>,
    store: bool,
    error: Option<&str>,
) -> String {
    let response = client().post(g.url("/bridge/v1/responses"))
        .timeout(Duration::from_secs(30))
        .json(&json!({"model":"claude-mock","input":input,"store":store,"previous_response_id":previous}))
        .send().await.unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    if let Some(code) = error {
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], code, "{body}");
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("previous_response_id")
        );
        return String::new();
    }
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "completed");
    body["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn large_completed_responses_support_independent_branches() {
    let (g, mut rx) = fixture(&[]).await;
    for size in [4 * MIB - 1, 4 * MIB + 1, 5 * MIB, 10 * MIB] {
        let text = "x".repeat(size);
        let root = send(&g, &text, None, true, None).await;
        rx.recv().await.unwrap();
        let root_answer = root.replace("msg_", "answer");
        for branch in ["A", "B"] {
            let child = send(&g, branch, Some(&root), true, None).await;
            let msgs = rx.recv().await.unwrap();
            assert_eq!(msgs.as_array().unwrap().len(), 3);
            assert!(msgs[0]["content"][0]["text"] == text);
            assert_eq!(msgs[1]["content"][0]["text"], root_answer);
            assert_eq!(msgs[2]["content"][0]["text"], branch);
            send(&g, "follow", Some(&child), false, None).await;
            let follow = rx.recv().await.unwrap();
            assert_eq!(follow.as_array().unwrap().len(), 5);
            // The history is sent again unchanged; only the prompt cache
            // mark moves on to the new last block.
            assert!(
                follow.as_array().unwrap()[..3]
                    .iter()
                    .map(without_cache_marks)
                    .eq(msgs.as_array().unwrap().iter().map(without_cache_marks))
            );
            assert_eq!(
                follow[3]["content"][0]["text"],
                child.replace("msg_", "answer")
            );
            assert_eq!(follow[4]["content"][0]["text"], "follow");
        }
    }
}

#[tokio::test]
async fn rejected_and_evicted_history_are_distinct_from_private_or_unknown_ids() {
    let (g, mut rx) = fixture(&["--session-max-bytes", "65536"]).await;
    let text = "x".repeat(40000);
    let old = send(&g, &text, None, true, None).await;
    let current = send(&g, &text, None, true, None).await;
    let large = send(&g, &text, Some(&current), true, None).await;
    let private = send(&g, "private", None, false, None).await;
    for (id, code) in [
        (&old, "session_history_evicted"),
        (&large, "session_history_too_large"),
        (&private, "unsupported_stateful_responses"),
    ] {
        send(&g, "next", Some(id), true, Some(code)).await;
    }
    send(&g, "next", Some(&current), false, None).await;
    assert_eq!(rx.len(), 5);
    rx.close();
}
