use super::{
    Registration, Result,
    queue::{self, Queue},
    registration, worker,
};
use serde_json::{Value, json};
struct Session<'a> {
    name: &'a str,
    registration: Registration,
    timeout: u64,
    worker: Option<worker::Worker>,
}

impl Session<'_> {
    async fn stop(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            worker.stop().await;
        }
    }

    async fn invoke(&mut self, call: Option<&Value>) -> Result<Value> {
        if registration(self.name)? != self.registration {
            return Err("plugin approval changed, restart the host");
        }
        let request = json!({"name":self.name,"timeout":self.timeout,"call":call});
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(self.timeout);
        let (worker, mut stdin) = worker::spawn(&self.registration.approval)?;
        let worker = self.worker.insert(worker);
        worker::send(worker, &mut stdin, request, deadline).await?;
        drop(stdin);
        let output = worker::finish(worker, deadline).await;
        self.worker = None;
        let output = output?;
        if (call.is_none() && !output["tools"].is_array())
            || (call.is_some() && !output["content"].is_array() && output["unknown"] != true)
        {
            return Err("invalid Bun plugin response");
        }
        Ok(output)
    }
}

pub(super) fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

async fn reply(session: &mut Session<'_>, request: Value) -> Option<Value> {
    let id = &request["id"];
    let method = request["method"].as_str();
    let params = &request["params"];
    let result = match method? {
        "initialize" => {
            const VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"magpie-rust-plugin-host","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => match session.invoke(None).await {
            Ok(tools) => tools,
            Err(e) => return Some(error(id, -32603, e)),
        },
        "tools/call" => {
            if !params["name"].is_string()
                || (!params["arguments"].is_null() && !params["arguments"].is_object())
            {
                return Some(error(id, -32602, "expected tool name and object arguments"));
            }
            let args = params["arguments"].as_object().cloned().unwrap_or_default();
            let call = json!({"name":params["name"],"arguments":args});
            match session.invoke(Some(&call)).await {
                Ok(value) if value["unknown"] == true => {
                    return Some(error(id, -32602, "unknown tool"));
                }
                Ok(value) => value,
                Err(e) => json!({"isError":true,"content":[{"type":"text","text":e}]}),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

async fn run(session: &mut Session<'_>) -> Result<()> {
    let mut queue = Queue::new();
    let shutdown = crate::background::shutdown();
    tokio::pin!(shutdown);
    loop {
        let request = tokio::select! {
            _ = &mut shutdown => return Ok(()),
            request=queue.next()=>match request? {Some(request)=>request,None=>return Ok(())},
        };
        let id = request["id"].clone();
        let response = tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            control = queue.during(&id) => {
                if control?.is_none() {return Ok(());}
                session.stop().await;
                Some(error(&id,-32800,"Request cancelled"))
            }
            response=reply(session,request)=>response,
        };
        if let Some(response) = response {
            queue::send(&response)?;
        }
    }
}

pub(super) async fn serve(name: &str, timeout: u64) -> Result<()> {
    let registration = registration(name)?;
    registration.approval.check(None)?;
    worker::bun()?;
    let mut session = Session {
        name,
        registration,
        timeout,
        worker: None,
    };
    let result = run(&mut session).await;
    session.stop().await;
    result
}
