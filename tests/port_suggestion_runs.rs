//! A port-conflict hint must name a command that starts as written: the same
//! subcommand the user ran (or one that accepts the address), the same host,
//! and an address a POSIX shell (including zsh, where `[::1]` is a glob) passes
//! through unchanged.

use std::{
    io::{BufRead, BufReader},
    net::{IpAddr, SocketAddr, TcpListener},
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    time::Duration,
};

const BIN: &str = env!("CARGO_BIN_EXE_magpie-rust");

fn base_command(home: &Path) -> Command {
    let mut cmd = Command::new(BIN);
    for (key, _) in std::env::vars() {
        if key.starts_with("MAGPIE_RUST_") || key == "XDG_CONFIG_HOME" || key == "APPDATA" {
            cmd.env_remove(key);
        }
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_HOME", home)
        .env("MAGPIE_RUST_UPSTREAM", "http://127.0.0.1:9/never");
    cmd
}

/// Binds `ip:P` and `ip:P+1`, so a naive `P+1` suggestion is wrong.
fn hold_adjacent(ip: IpAddr) -> (TcpListener, TcpListener) {
    for _ in 0..64 {
        let first = TcpListener::bind(SocketAddr::new(ip, 0)).unwrap();
        let Some(next) = first.local_addr().unwrap().port().checked_add(1) else {
            continue;
        };
        if let Ok(second) = TcpListener::bind(SocketAddr::new(ip, next)) {
            return (first, second);
        }
    }
    panic!("no adjacent free ports on {ip}");
}

/// The backticked `magpie-rust …` command in a hint.
fn suggested_command(text: &str) -> String {
    let start = text
        .find("try `magpie-rust ")
        .unwrap_or_else(|| panic!("no runnable suggestion in: {text}"))
        + "try `".len();
    let len = text[start..].find('`').unwrap();
    text[start..start + len].to_owned()
}

/// Splits a suggestion the way the user's shell would. On Unix each available
/// shell (`sh`, and `zsh -f`, where `[::1]` is a glob) must produce the same
/// argv; Windows has no quoting in the hint.
fn shell_words(command: &str) -> Vec<String> {
    let simple: Vec<String> = command.split(' ').map(str::to_owned).collect();
    if cfg!(windows) {
        return simple;
    }
    let mut result: Option<Vec<String>> = None;
    for shell in [&["sh"][..], &["zsh", "-f"][..]] {
        let Ok(out) = Command::new(shell[0])
            .args(&shell[1..])
            .arg("-c")
            .arg(format!(
                "for a in {command}; do printf '%s\\n' \"$a\"; done"
            ))
            .output()
        else {
            continue;
        };
        assert!(
            out.status.success(),
            "{shell:?} cannot run {command:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let words: Vec<String> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        if let Some(previous) = &result {
            assert_eq!(previous, &words, "{shell:?} splits {command:?} differently");
        }
        result = Some(words);
    }
    result.expect("no POSIX shell available")
}

/// Waits for a foreground `serve` to report it is listening, and returns its
/// address.
fn wait_listening(child: &mut Child) -> SocketAddr {
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Ok(event) = serde_json::from_str::<serde_json::Value>(&line)
                && event["event"] == "listening"
            {
                let _ = tx.send(event["address"].as_str().unwrap().to_owned());
            }
        }
    });
    rx.recv_timeout(Duration::from_secs(30))
        .expect("suggested serve did not start listening")
        .parse()
        .unwrap()
}

fn stop(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Runs `serve --listen ip:P` with P and P+1 held, then runs the suggested
/// command's argv and checks it listens on the suggested, bindable address.
fn serve_suggestion_starts(ip: IpAddr) {
    let home = tempfile::tempdir().unwrap();
    let (busy, busy_next) = hold_adjacent(ip);
    let busy_addr = busy.local_addr().unwrap();
    let out = base_command(home.path())
        .args(["serve", "--listen", &busy_addr.to_string()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let message = text(&out);
    assert!(message.contains("already in use"), "{message}");
    let command = suggested_command(&message);
    let words = shell_words(&command);
    assert_eq!(words[0], "magpie-rust", "{command}");
    assert_eq!(words[1], "serve", "serve must suggest serve: {command}");
    assert_eq!(words[2], "--listen", "{command}");
    let suggested: SocketAddr = words[3].parse().unwrap();
    assert_eq!(suggested.ip(), ip, "{command}");
    assert_ne!(suggested, busy_next.local_addr().unwrap(), "{command}");

    let mut child = base_command(home.path())
        .args(&words[1..])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let listening = wait_listening(&mut child);
    stop(child);
    assert_eq!(listening, suggested, "{command}");
}

#[test]
fn serve_suggestion_on_loopback_v4_starts() {
    serve_suggestion_starts("127.0.0.1".parse().unwrap());
}

#[test]
fn serve_suggestion_on_all_interfaces_starts() {
    serve_suggestion_starts("0.0.0.0".parse().unwrap());
}

#[test]
fn serve_suggestion_on_loopback_v6_starts() {
    let ip: IpAddr = "::1".parse().unwrap();
    if TcpListener::bind(SocketAddr::new(ip, 0)).is_err() {
        eprintln!("skipping: IPv6 loopback unavailable");
        return;
    }
    serve_suggestion_starts(ip);
}

/// `up` on a busy loopback port suggests `up`, and that `up` starts.
#[test]
fn up_suggestion_on_loopback_starts() {
    struct Down<'a>(&'a Path);
    impl Drop for Down<'_> {
        fn drop(&mut self) {
            let _ = base_command(self.0).arg("down").output();
        }
    }
    let home = tempfile::tempdir().unwrap();
    let (busy, busy_next) = hold_adjacent("127.0.0.1".parse().unwrap());
    let busy_addr = busy.local_addr().unwrap().to_string();
    let out = base_command(home.path())
        .args(["up", "--listen", &busy_addr])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{}", text(&out));
    let message = text(&out);
    let command = suggested_command(&message);
    let words = shell_words(&command);
    assert_eq!(&words[1..3], ["up", "--listen"], "{command}");
    assert_ne!(words[3], busy_next.local_addr().unwrap().to_string());

    let _down = Down(home.path());
    let started = base_command(home.path())
        .args(&words[1..])
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", text(&started));
    assert!(
        text(&started).contains(&format!("Running http://{}", words[3])),
        "{}",
        text(&started)
    );
}

/// A suggestion for a non-loopback `serve` never names `up`, which refuses
/// those addresses without LAN sharing.
#[test]
fn non_loopback_serve_never_suggests_up() {
    let home = tempfile::tempdir().unwrap();
    let busy = TcpListener::bind("0.0.0.0:0").unwrap();
    let out = base_command(home.path())
        .args(["serve", "--listen", &busy.local_addr().unwrap().to_string()])
        .output()
        .unwrap();
    let message = text(&out);
    assert!(!message.contains("magpie-rust up"), "{message}");
    assert!(message.contains("magpie-rust serve --listen"), "{message}");
}
