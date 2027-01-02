//! Opt-in local interprocess control. No administrative routes on the proxy.
use super::*;
use std::path::Path;
use tokio::sync::watch;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Gate {
    pub mode: &'static str,
    epoch: u64,
}

fn read(dir: &Path) -> Gate {
    let closed = Gate {
        mode: "open",
        epoch: 0,
    };
    let Ok(text) = std::fs::read_to_string(dir.join("magpie-rust.gate"))
        .or_else(|_| crate::legacy::read_legacy_gate(dir).ok_or(()))
    else {
        return closed;
    };
    let Some((mode, epoch)) = text.trim().split_once(' ') else {
        return closed;
    };
    let Ok(epoch) = epoch.parse() else {
        return closed;
    };
    match mode {
        "active" => Gate {
            mode: "active",
            epoch,
        },
        "paused" => Gate {
            mode: "paused",
            epoch,
        },
        _ => Gate {
            mode: "open",
            epoch,
        },
    }
}

const RACILY_CLEAN_WINDOW: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
struct GateStamp {
    modified: Option<std::time::SystemTime>,
    len: u64,
    ino: u64,
}

fn gate_stamp_is_settled(stamp: Option<GateStamp>) -> bool {
    let Some(s) = stamp else {
        return true;
    };
    let Some(mtime) = s.modified else {
        return false;
    };
    std::time::SystemTime::now()
        .duration_since(mtime)
        .is_ok_and(|age| age >= RACILY_CLEAN_WINDOW)
}

fn stat_stamp(path: &Path) -> Option<GateStamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let ino = 0;
    Some(GateStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
        ino,
    })
}

fn gate_stamp(dir: &Path) -> (Option<GateStamp>, Option<GateStamp>) {
    (
        stat_stamp(&dir.join("magpie-rust.gate")),
        stat_stamp(&crate::legacy::legacy_gate_path(dir)),
    )
}

pub fn watch(dir: &Path) -> watch::Receiver<Gate> {
    let mut last_stamp = gate_stamp(dir);
    let (tx, rx) = watch::channel(read(dir));
    let dir = dir.to_owned();
    tokio::spawn(async move {
        while !tx.is_closed() {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let current_stamp = gate_stamp(&dir);
            if current_stamp == last_stamp
                && gate_stamp_is_settled(current_stamp.0)
                && gate_stamp_is_settled(current_stamp.1)
            {
                continue;
            }
            last_stamp = current_stamp;
            let current = read(&dir);
            tx.send_if_modified(|state| {
                if *state == current {
                    return false;
                }
                *state = current;
                true
            });
        }
    });
    rx
}

fn blocked(mode: &str) -> Response {
    let code = "gateway_blocked";
    let message = if mode == "paused" {
        "Magpie-Rust gateway is paused. Select Resume in the mobile companion before retrying."
    } else {
        "Magpie-Rust gateway circuit tripped or gate file is unavailable. Check magpie-rust.gate and select Resume in the mobile companion before retrying."
    };
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        [("x-should-retry", "false")],
        Json(json!({
            "type": "error",
            "error": {"type": "api_error", "code": code, "message": message}
        })),
    )
        .into_response();
    response.extensions_mut().insert(status::Rejected(code));
    response
}

pub async fn forward(state: Arc<Gateway>, request: Request) -> Response {
    let Some(mut rx) = state.gate.clone() else {
        return proxy(State(state), request).await;
    };
    let gate = *rx.borrow_and_update();
    if gate.mode != "active" {
        return blocked(gate.mode);
    }
    // An epoch change also cancels requests when resume follows a trip rapidly.
    let mut trip = Box::pin(async move {
        let _ = rx
            .wait_for(|v| v.mode == "open" || v.epoch != gate.epoch)
            .await;
    });
    let response = tokio::select! {
        biased;
        _=&mut trip=>return blocked("open"),
        r=proxy(State(state),request)=>r,
    };
    response.map(|body| {
        Body::from_stream(async_stream::stream! {
            let mut data=body.into_data_stream();
            loop{
                tokio::select!{
                    biased;
                    _=&mut trip=>{
                        yield Err(axum::Error::new(std::io::Error::other("circuit opened")));
                        break;
                    }
                    next=data.next()=>match next{
                        Some(item)=>yield item,
                        None=>break,
                    }
                }
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[tokio::test]
    async fn watch_detects_same_tick_same_length_in_place_gate_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let gate_path = dir.path().join("magpie-rust.gate");
        std::fs::write(&gate_path, b"active 0").unwrap();
        let orig_mtime = std::fs::metadata(&gate_path).unwrap().modified().unwrap();

        let mut rx = watch(dir.path());
        assert_eq!(rx.borrow().mode, "active");

        // In-place overwrite "active 0" -> "paused 0" (both 8 bytes) preserving exact mtime & ino!
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&gate_path)
                .unwrap();
            f.write_all(b"paused 0").unwrap();
            f.flush().unwrap();
            f.set_modified(orig_mtime).unwrap();
        }
        assert_eq!(
            std::fs::metadata(&gate_path).unwrap().modified().unwrap(),
            orig_mtime
        );
        assert_eq!(std::fs::metadata(&gate_path).unwrap().len(), 8);

        tokio::time::timeout(Duration::from_secs(2), rx.changed())
            .await
            .expect("gate::watch must observe same-tick same-length in-place edit")
            .unwrap();
        assert_eq!(rx.borrow().mode, "paused");
    }
}
