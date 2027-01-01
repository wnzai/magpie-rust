//! Real CLI and Bun. As in plugin_provider, CI supplies a verified MAGPIE_TEST_BUN.
use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
#[cfg(unix)]
use tokio::time::sleep;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const FIXTURE: &str = r#"
import {appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync} from "node:fs"
const {HOME, XDG_DATA_HOME, TEST_TOKEN_FILE, HIDDEN, PATH} = process.env
const dir = HOME + "/.local/share/test-plugin"
mkdirSync(dir, {recursive:true})
const file = dir + "/state.json"
const previous = existsSync(file) ? JSON.parse(readFileSync(file,"utf8")) : null
writeFileSync(file, JSON.stringify(process.pid))
appendFileSync(HOME+"/starts", process.pid+"\n")
let count = 0
export default async ({magpie}) => {
  const options = magpie.options("demo")
  if (!Object.isFrozen(options) || (options.nested && !Object.isFrozen(options.nested.list)) ||
      magpie.option("demo","missing") !== undefined || magpie.option("demo","constructor") !== undefined ||
      magpie.option(null,{}) !== undefined || magpie.cardActions || magpie.proxy !== "" ||
      magpie.account() !== "default" || Object.keys(magpie.options("missing")).length) throw Error()
  magpie.load(); magpie.usage(); magpie.tag()
  for (const k of ["freeOnly","count","text"]) if (options[k] !== magpie.option("demo",k)) throw Error()
  if (options.nested) {
    magpie.option("demo","nested").list.push(2)
    if (magpie.option("demo","nested").list.length !== 2) throw Error()
  }
  await Bun.sleep(50)
  return {config(c) {
    c.provider.demo = {api:"http://127.0.0.1:1", models:{echo:{}}, options:{async fetch(_, init) {
      const action = JSON.parse(init.body).messages[0].content
      if (action === "partial") process.stdout.write("no-newline")
      if (action === "native") {
        const child = Bun.spawnSync(["/usr/bin/printf","native-partial"], {stdout:"inherit"})
        if (child.exitCode !== 0) throw Error("printf failed")
      }
      if (action === "noise") {
        writeFileSync(1, "x".repeat(6 * 1024 * 1024) + "\n")
        process.stdout.write('{"id":null,"error":{}}\n')
      }
      if (action === "crash") process.exit(1)
      if (action === "reject") { Promise.reject(Error("private")); await Bun.sleep(500) }
      if (action === "child") globalThis.child = Bun.spawn(["/bin/sleep","30"])
      if (action === "rss") globalThis.memory = Buffer.alloc(96*1024*1024, 42)
      if (action === "hold" || action === "rss") {
        init.signal.addEventListener("abort", () => writeFileSync(HOME+"/aborted", "yes"))
        return new Response(new ReadableStream({async start(controller) {
          controller.enqueue(Buffer.from("data: "+process.pid+"\n\n"))
          while (!existsSync(HOME+"/release") && !init.signal.aborted) await Bun.sleep(25)
          if (init.signal.aborted) return
          controller.enqueue(Buffer.from("data: [DONE]\n\n"))
          controller.close()
        }}), {headers:{"content-type":"text/event-stream"}})
      }
      return Response.json({choices:[],options,cwd:process.cwd(),child:globalThis.child?.pid,pid:process.pid,count:++count,previous,HOME,XDG_DATA_HOME,TEST_TOKEN_FILE,HIDDEN,PATH})
    }}}
  }}
}
"#;

struct Host {
    _child: Child,
    _home: tempfile::TempDir,
    profile: std::path::PathBuf,
    client: Client,
    url: String,
}

fn gateway_command(home: &Path) -> Command {
    let bun = std::env::var_os("MAGPIE_TEST_BUN").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", Path::new(&bun).parent().unwrap())
        .env("TEST_TOKEN_FILE", "token-path")
        .env("HIDDEN", "hidden")
        .env("MAGPIE_PLUGIN_LOCAL_KEY", "sk-magpie-gateway-test")
        .arg("--home")
        .arg(home)
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    cmd
}

fn command(home: &Path) -> Command {
    let mut cmd = gateway_command(home);
    cmd.args(["plugin", "--json", "host"]);
    cmd
}

async fn cli(home: &Path, args: &[&str]) -> Value {
    let out = command(home).args(args).output().await.unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

async fn serve(home: &Path) -> (Child, String) {
    let mut child = command(home)
        .args([
            "serve",
            "--name",
            "fixture",
            "--provider",
            "demo",
            "--listen",
            "127.0.0.1:0",
            "--gateway-key-env",
            "MAGPIE_PLUGIN_LOCAL_KEY",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = timeout(Duration::from_secs(10), stderr.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let url = format!("{}/v1/chat/completions", ready["gateway"].as_str().unwrap());
    (child, url)
}

impl Host {
    async fn start(runtime: Value) -> Option<Self> {
        std::env::var_os("MAGPIE_TEST_BUN")?;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let source = home.join("fixture.mjs");
        fs::write(&source, FIXTURE).unwrap();
        let path = source.to_str().unwrap();
        let review = cli(&home, &["inspect", path]).await;
        cli(
            &home,
            &[
                "trust",
                "--name",
                "fixture",
                path,
                "--sha256",
                review["sha256"].as_str().unwrap(),
            ],
        )
        .await;
        let config = home.join(".config/magpie-rust");
        let state = config.join("plugin-host.json");
        let mut entries: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        assert!(entries["fixture"].get("runtime").is_none());
        if !runtime.is_null() {
            entries["fixture"]["runtime"] = runtime;
            fs::write(&state, entries.to_string()).unwrap();
        }
        cli(&home, &["enable", "--name", "fixture"]).await;
        let (child, url) = serve(&home).await;
        let profile = config.join("plugin-profiles/fixture");
        assert!(!profile.exists(), "eager launch");
        Some(Self {
            _child: child,
            _home: dir,
            profile,
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap(),
            url,
        })
    }

    async fn send(&self, action: &str) -> Response {
        self.client.post(&self.url).bearer_auth("sk-magpie-gateway-test")
            .json(&json!({"model":"demo/echo","messages":[{"content":action}],"stream":matches!(action,"hold"|"rss")}))
            .send().await.unwrap()
    }

    async fn fetch(&self, action: &str) -> Value {
        let response = self.send(action).await;
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }
}

#[tokio::test]
async fn legacy_reuse_and_environment() {
    let Some(host) = Host::start(Value::Null).await else {
        return;
    };
    let start = Instant::now();
    let first = host.fetch("echo").await;
    let cold = start.elapsed();
    assert_eq!(first["count"], 1);
    assert_eq!(first["HOME"], first["XDG_DATA_HOME"]);
    assert_eq!(
        Path::new(first["HOME"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        host.profile
    );
    for name in ["TEST_TOKEN_FILE", "HIDDEN", "PATH"] {
        assert!(first.get(name).is_none());
    }
    let start = Instant::now();
    for count in 2..=10 {
        let data = host.fetch("echo").await;
        assert_eq!(data["pid"], first["pid"]);
        assert_eq!(data["count"], count);
    }
    eprintln!(
        "pid={} cold={cold:?} mean warm={:?}",
        first["pid"],
        start.elapsed() / 9
    );
}

#[tokio::test]
async fn singleflight_and_explicit_environment() {
    let Some(host) =
        Host::start(json!({"env_allow":["TEST_TOKEN_FILE"],"inherit_path":true})).await
    else {
        return;
    };
    let replies = futures_util::future::join_all((0..5).map(|_| host.fetch("echo"))).await;
    for data in &replies {
        assert_eq!(data["pid"], replies[0]["pid"]);
        assert_eq!(data["TEST_TOKEN_FILE"], "token-path");
        assert!(data.get("HIDDEN").is_none());
        let bun = std::env::var_os("MAGPIE_TEST_BUN").unwrap();
        assert_eq!(
            data["PATH"],
            Path::new(&bun).parent().unwrap().to_str().unwrap()
        );
    }
    assert_eq!(
        fs::read_to_string(host.profile.join("starts"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[cfg(unix)]
async fn gone(pid: i32) {
    timeout(Duration::from_secs(9), async {
        // Signal zero only checks for existence of this exact process group.
        while unsafe { libc::kill(-pid, 0) } == 0 {
            sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    })
    .await
    .expect("worker group survived");
    eprintln!("group {pid} gone");
}

#[cfg(unix)]
#[tokio::test]
async fn idle_reaps_group_and_preserves_private_profile() {
    use std::os::unix::fs::PermissionsExt;
    let Some(host) = Host::start(json!({"idle_timeout_secs":2})).await else {
        return;
    };
    let first = host.fetch("child").await;
    assert_eq!(
        fs::metadata(&host.profile).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(first["previous"].is_null());
    gone(first["pid"].as_i64().unwrap() as i32).await;
    let next = host.fetch("echo").await;
    assert_ne!(next["pid"], first["pid"]);
    assert_eq!(next["previous"], first["pid"]);
}

#[cfg(unix)]
async fn stream(host: &Host, action: &str) -> (Response, i32) {
    let mut response = host.send(action).await;
    let bytes = response.chunk().await.unwrap().unwrap();
    let pid = std::str::from_utf8(&bytes)
        .unwrap()
        .trim()
        .strip_prefix("data: ")
        .unwrap()
        .parse()
        .unwrap();
    (response, pid)
}

#[cfg(unix)]
#[tokio::test]
async fn active_stream_survives_idle_then_disconnect_aborts() {
    let Some(host) = Host::start(json!({"idle_timeout_secs":2})).await else {
        return;
    };
    let (response, pid) = stream(&host, "hold").await;
    sleep(Duration::from_millis(4300)).await;
    assert_eq!(host.fetch("echo").await["pid"], pid);
    drop(response);
    timeout(Duration::from_secs(2), async {
        while !host.profile.join("aborted").exists() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    gone(pid).await;
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn rss_drains_active_stream() {
    let Some(host) = Host::start(json!({"idle_timeout_secs":1,"max_rss_mb":64})).await else {
        return;
    };
    let (response, pid) = stream(&host, "rss").await;
    sleep(Duration::from_millis(2200)).await;
    let next = host.fetch("echo").await;
    assert_ne!(next["pid"], pid);
    fs::write(host.profile.join("release"), "yes").unwrap();
    assert!(response.text().await.unwrap().contains("[DONE]"));
    gone(pid).await;
}

#[tokio::test]
async fn rejection_is_redacted_and_exit_restarts() {
    let Some(host) = Host::start(Value::Null).await else {
        return;
    };
    let pid = host.fetch("echo").await["pid"].clone();
    let error = host.send("reject").await;
    assert_eq!(error.status(), StatusCode::BAD_GATEWAY);
    assert!(!error.text().await.unwrap().contains("private"));
    assert_eq!(host.fetch("echo").await["pid"], pid);
    assert_eq!(host.send("crash").await.status(), StatusCode::BAD_GATEWAY);
    assert_ne!(host.fetch("echo").await["pid"], pid);
}

#[cfg(unix)]
#[tokio::test]
async fn source_change_retires_immediately_even_after_restore() {
    let Some(host) = Host::start(Value::Null).await else {
        return;
    };
    let file = host._home.path().join("fixture.mjs");
    let first = host.fetch("echo").await;
    fs::write(&file, "// changed").unwrap();
    assert_eq!(
        host.send("echo").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::write(&file, FIXTURE).unwrap();
    let next = host.fetch("echo").await;
    assert_ne!(next["pid"], first["pid"]);
    timeout(
        Duration::from_secs(2),
        gone(first["pid"].as_i64().unwrap() as i32),
    )
    .await
    .unwrap();

    let (held, pid) = stream(&host, "hold").await;
    let state = host
        ._home
        .path()
        .join(".config/magpie-rust/plugin-host.json");
    let saved = fs::read(&state).unwrap();
    fs::write(&state, "{}").unwrap();
    assert_eq!(
        host.send("echo").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::write(&state, saved).unwrap();
    assert_ne!(host.fetch("echo").await["pid"], pid);
    fs::write(host.profile.join("release"), "yes").unwrap();
    assert!(held.text().await.unwrap().contains("[DONE]"));
    timeout(Duration::from_secs(2), gone(pid)).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn partial_native_and_large_output_leave_sibling_stream_intact() {
    let Some(host) = Host::start(Value::Null).await else {
        return;
    };
    let (held, pid) = stream(&host, "hold").await;
    for action in ["partial", "native", "noise"] {
        assert_eq!(
            timeout(Duration::from_secs(5), host.fetch(action))
                .await
                .unwrap()["pid"],
            pid
        );
    }
    assert_eq!(host.send("reject").await.status(), StatusCode::BAD_GATEWAY);
    fs::write(host.profile.join("release"), "yes").unwrap();
    assert!(held.text().await.unwrap().contains("[DONE]"));
    assert_eq!(host.fetch("echo").await["pid"], pid);
}

#[cfg(unix)]
#[tokio::test]
async fn killed_owner_leaves_no_descendant_or_snapshot() {
    let Some(mut host) = Host::start(Value::Null).await else {
        return;
    };
    let result = host.fetch("child").await;
    let child = result["child"].as_i64().unwrap() as i32;
    let snapshot = Path::new(result["cwd"].as_str().unwrap());
    assert!(snapshot.exists());
    host._child.kill().await.unwrap();
    gone(result["pid"].as_i64().unwrap() as i32).await;
    assert_eq!(unsafe { libc::kill(child, 0) }, -1);
    // Linux --no-orphans arms an uncatchable parent-death SIGKILL.
    // Recovery must happen before the next listener is advertised, without
    // requiring another request or relying on a JS EOF callback.
    let (_restarted, _) = serve(host._home.path()).await;
    assert!(!snapshot.exists(), "orphan snapshot after recovery");
    assert!(host.profile.join("starts").exists());
}

#[tokio::test]
async fn concurrent_serve_preserves_live_snapshot_and_recovers_abandoned_one() {
    let Some(host) = Host::start(Value::Null).await else {
        return;
    };
    let first = host.fetch("echo").await;
    let active = Path::new(first["cwd"].as_str().unwrap());
    let root = active.parent().unwrap();
    assert_eq!(root.file_name().unwrap(), "plugin-runtime-snapshots");
    let stale = root.join("worker-12345678901234567890");
    fs::create_dir(&stale).unwrap();
    fs::write(stale.join(".owner"), "").unwrap();
    fs::write(stale.join("asset"), "abandoned").unwrap();
    let (_other, _) = serve(host._home.path()).await;
    assert!(!stale.exists());
    assert!(active.join("package").exists());
    assert_eq!(host.fetch("echo").await["pid"], first["pid"]);
}

#[tokio::test]
async fn reserved_env_is_rejected_before_launch() {
    let Some(host) = Host::start(Value::Null).await else {
        return;
    };
    let home = host._home.path();
    let state = home.join(".config/magpie-rust/plugin-host.json");
    let mut entries: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    let marker = home.join("unexpected-preload");
    let preload = home.join("canary.mjs");
    fs::write(
        &preload,
        format!(
            "import {{writeFileSync}} from 'node:fs'; writeFileSync({},'unexpected')",
            json!(marker)
        ),
    )
    .unwrap();
    for key in [
        "BUN_OPTIONS",
        "NODE_OPTIONS",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "buN_Options",
        "PATH",
        "HOME",
        "MAGPIE_PLUGIN_LOCAL_KEY",
        "1BAD",
        "A=B",
    ] {
        entries["fixture"]["runtime"] = json!({"env_allow":[key]});
        fs::write(&state, entries.to_string()).unwrap();
        let out = timeout(
            Duration::from_secs(5),
            command(home)
                .env("BUN_OPTIONS", format!("--preload={}", preload.display()))
                .args([
                    "serve",
                    "--name",
                    "fixture",
                    "--provider",
                    "demo",
                    "--listen",
                    "127.0.0.1:0",
                    "--gateway-key-env",
                    "MAGPIE_PLUGIN_LOCAL_KEY",
                ])
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("runtime.env_allow"),
            "{key}"
        );
        assert!(!marker.exists() && !host.profile.exists());
    }
}

#[tokio::test]
async fn provider_options_reload_without_interrupting_live_streams() {
    let Some(host) = Host::start(Value::Null).await else {
        return;
    };
    let home = host._home.path();
    let first = host.fetch("options").await;
    assert_eq!(first["options"], json!({}));
    let mut stream = host.send("hold").await;
    assert!(stream.chunk().await.unwrap().is_some());

    let result = cli(
        home,
        &[
            "configure",
            "--name",
            "fixture",
            "--provider-option",
            "demo.freeOnly=true",
            "--provider-option",
            "demo.count=42",
            "--provider-option",
            "demo.text=foo=bar",
            "--provider-option",
            r#"demo.nested={"list":[1,false]}"#,
            "--provider-option",
            "other.freeOnly=false",
            "--provider-option",
            "other.apiToken=never-print-this",
        ],
    )
    .await;
    assert_eq!(result["restart_required"], false);
    assert!(!result.to_string().contains("never-print-this"));
    assert!(
        !cli(home, &["list"])
            .await
            .to_string()
            .contains("never-print-this")
    );
    let next = host.fetch("options").await;
    assert_ne!(first["pid"], next["pid"]);
    assert_eq!(
        next["options"],
        json!({"freeOnly":true,"count":42,"text":"foo=bar","nested":{"list":[1,false]}})
    );
    assert_eq!(host.fetch("options").await["pid"], next["pid"]);
    fs::write(host.profile.join("release"), "yes").unwrap();
    assert!(stream.text().await.unwrap().contains("[DONE]"));

    cli(
        home,
        &[
            "configure",
            "--name",
            "fixture",
            "--unset-provider-option",
            "demo.freeOnly",
        ],
    )
    .await;
    let updated = host.fetch("options").await;
    assert_ne!(next["pid"], updated["pid"]);
    assert!(updated["options"].get("freeOnly").is_none());
    assert_eq!(updated["options"]["count"], 42);
    for bad in [
        "demo.=bad",
        ".x=bad",
        "demo.\tx=bad",
        "demo.x=bad\nvalue",
        "missing",
    ] {
        let out = command(home)
            .args(["configure", "--name", "fixture", "--provider-option", bad])
            .output()
            .await
            .unwrap();
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("bad"));
    }
    assert_eq!(host.fetch("options").await["pid"], updated["pid"]);
}

#[cfg(unix)]
#[tokio::test]
async fn direct_gateway_starts_on_demand_and_reaps_all_workers() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("demo.mjs");
    let starts = home.join("starts");
    fs::write(&source,r#"
    import {appendFileSync} from "node:fs"
    appendFileSync(STARTS,process.pid+"\n")
    export default ()=>({config(c){
        c.provider.demo={api:"http://127.0.0.1:1/v1",models:{
            chat:{},msg:{protocol:"messages"},resp:{protocol:"responses"}
        },options:{fetch(url,init){
            const {model}=JSON.parse(init.body)
            if(model==="msg" && url.endsWith("/messages"))return Response.json({type:"message",content:[]})
            if(model==="resp" && url.endsWith("/responses"))return Response.json({object:"response"})
            if(model==="chat" && url.endsWith("/chat/completions"))return Response.json({choices:[]})
            throw Error()
        }}}
    }})
    "#.replace("STARTS",&json!(starts).to_string())).unwrap();
    let path = source.to_str().unwrap();
    let review = cli(home, &["inspect", path]).await;
    cli(
        home,
        &[
            "trust",
            "--name",
            "demo",
            path,
            "--sha256",
            review["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    let state = home.join(".config/magpie-rust/plugin-host.json");
    let mut entries: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    entries["demo"]["runtime"] = json!({"idle_timeout_secs":1});
    fs::write(&state, entries.to_string()).unwrap();
    cli(home, &["enable", "--name", "demo"]).await;
    let mut gateway = gateway_command(home)
        .args(["serve", "--listen", "127.0.0.1:0"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(gateway.stderr.take().unwrap()).lines();
    let ready: Value = serde_json::from_str(
        &timeout(Duration::from_secs(10), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert!(!starts.exists());
    let addr = ready["address"].as_str().unwrap();
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    for (path, model) in [
        ("chat/completions", "chat"),
        ("messages", "msg"),
        ("responses", "resp"),
    ] {
        let body = if model == "resp" {
            json!({"model":"plugin/demo/demo/resp","input":"hello"})
        } else {
            json!({"model":format!("plugin/demo/demo/{model}"),"messages":[]})
        };
        let result = client
            .post(format!("http://{addr}/v1/{path}"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            result.status(),
            StatusCode::OK,
            "{}",
            result.text().await.unwrap()
        );
        result.bytes().await.unwrap();
    }
    let pids = fs::read_to_string(&starts).unwrap();
    assert_eq!(pids.lines().count(), 1);
    gone(pids.trim().parse().unwrap()).await;
}
