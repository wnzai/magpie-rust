//! Slow-member protection for routing groups (yetone/magpie#11927).
//!
//! When a group member's output speed (output tokens per second after the
//! first byte) stays below `--slow-member-tps` for at least
//! `--slow-member-secs`, the member moves to the back of the group for
//! `--slow-member-cooldown-secs`. When the cooldown ends, a small streaming
//! probe request measures it again in the background: it returns to its place
//! only if the probe is at or above the threshold, otherwise the cooldown
//! starts over. A stream that has already started is never cut. Replies with
//! fewer than [`MIN_SAMPLE_TOKENS`] output tokens, or without reported usage,
//! are not counted. When every member is slow the group order is unchanged.
//!
//! Off by default: `--slow-member-tps 0`.

use crate::usage::{Chunk, Tokens};
use bytes::Bytes;
use futures_util::{Stream, StreamExt, pin_mut};
use serde_json::json;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Smallest reply, in output tokens, that counts as a speed sample.
pub const MIN_SAMPLE_TOKENS: u64 = 32;

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub tps: f64,
    pub sustain: Duration,
    pub cooldown: Duration,
}

impl Settings {
    pub fn enabled(&self) -> bool {
        self.tps > 0.0
    }
}

#[derive(Default, Debug)]
struct Member {
    slow_since: Option<Instant>,
    benched_until: Option<Instant>,
    probing: bool,
    last_tps: Option<f64>,
}

/// Probe request for one benched member.
pub struct Probe {
    pub key: String,
    pub url: reqwest::Url,
    pub path: String,
    pub headers: reqwest::header::HeaderMap,
    pub model: String,
}

pub struct Store {
    settings: Settings,
    members: Mutex<HashMap<String, Member>>,
}

pub enum Standing {
    Ready,
    Benched,
    /// The cooldown ended and nobody is measuring it yet: probe it.
    NeedsProbe,
}

impl Store {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            members: Mutex::default(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.settings.enabled()
    }

    pub fn standing(&self, key: &str) -> Standing {
        self.standing_at(key, Instant::now())
    }

    /// Read-only check for explicit tests. Only normal routing starts a recovery probe.
    pub(crate) fn is_benched(&self, key: &str) -> bool {
        self.members
            .lock()
            .unwrap()
            .get(key)
            .is_some_and(|m| m.benched_until.is_some())
    }

    fn standing_at(&self, key: &str, now: Instant) -> Standing {
        let mut map = self.members.lock().unwrap();
        let Some(m) = map.get_mut(key) else {
            return Standing::Ready;
        };
        match m.benched_until {
            None => Standing::Ready,
            Some(until) if now < until || m.probing => Standing::Benched,
            Some(_) => {
                m.probing = true;
                Standing::NeedsProbe
            }
        }
    }

    /// Records one finished reply's speed.
    pub fn sample(&self, key: &str, started: Instant, ended: Instant, tokens: u64) {
        if !self.enabled() || tokens < MIN_SAMPLE_TOKENS {
            return;
        }
        let secs = ended.saturating_duration_since(started).as_secs_f64();
        if secs <= 0.0 {
            return;
        }
        let tps = tokens as f64 / secs;
        let mut map = self.members.lock().unwrap();
        let m = map.entry(key.to_owned()).or_default();
        m.last_tps = Some(tps);
        if m.benched_until.is_some() {
            return;
        }
        if tps >= self.settings.tps {
            m.slow_since = None;
            return;
        }
        let since = m.slow_since.map_or(started, |s| s.min(started));
        m.slow_since = Some(since);
        if ended.saturating_duration_since(since) >= self.settings.sustain {
            m.slow_since = None;
            m.benched_until = Some(ended + self.settings.cooldown);
            crate::paths::write_stderr_line(json!({
                "event": "slow_member_benched",
                "member": key,
                "tokens_per_second": round(tps),
                "threshold": self.settings.tps,
                "cooldown_seconds": self.settings.cooldown.as_secs(),
            }));
        }
    }

    /// Records a probe result: back in the group, or another cooldown.
    pub fn probed(&self, key: &str, tps: Option<f64>) {
        let mut map = self.members.lock().unwrap();
        let m = map.entry(key.to_owned()).or_default();
        m.probing = false;
        let pass = tps.is_some_and(|t| t >= self.settings.tps);
        if let Some(t) = tps {
            m.last_tps = Some(t);
        }
        if pass {
            m.benched_until = None;
            m.slow_since = None;
        } else {
            m.benched_until = Some(Instant::now() + self.settings.cooldown);
        }
        crate::paths::write_stderr_line(json!({
            "event": if pass { "slow_member_restored" } else { "slow_member_still_slow" },
            "member": key,
            "tokens_per_second": tps.map(round),
            "threshold": self.settings.tps,
        }));
    }

    pub fn snapshot(&self) -> serde_json::Value {
        let now = Instant::now();
        let map = self.members.lock().unwrap();
        let mut out: Vec<_> = map
            .iter()
            .filter_map(|(k, m)| {
                let until = m.benched_until?;
                Some(json!({
                    "member": k,
                    "reason": "slow_output",
                    "threshold_tokens_per_second": self.settings.tps,
                    "last_tokens_per_second": m.last_tps.map(round),
                    "remaining_seconds": until.saturating_duration_since(now).as_secs(),
                    "probing": m.probing,
                }))
            })
            .collect();
        out.sort_by(|a, b| a["member"].as_str().cmp(&b["member"].as_str()));
        json!(out)
    }

    /// Runs one probe in the background and records its result.
    pub fn spawn_probe(self: &Arc<Self>, client: reqwest::Client, probe: Probe, timeout: Duration) {
        let store = Arc::clone(self);
        tokio::spawn(async move {
            let tps = measure(&client, &probe, timeout).await;
            store.probed(&probe.key, tps);
        });
    }
}

fn round(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Small streaming request for a member's protocol (by upstream path).
fn probe_body(path: &str, model: &str) -> Option<Bytes> {
    const ASK: &str = "Count from 1 to 60, separated by spaces. Output only the numbers.";
    let body = if path.ends_with("/chat/completions") {
        json!({"model": model, "stream": true, "max_tokens": 200,
               "stream_options": {"include_usage": true},
               "messages": [{"role": "user", "content": ASK}]})
    } else if path.ends_with("/messages") {
        json!({"model": model, "stream": true, "max_tokens": 200,
               "messages": [{"role": "user", "content": ASK}]})
    } else if path.ends_with("/responses") {
        json!({"model": model, "stream": true, "max_output_tokens": 200, "store": false, "input": ASK})
    } else {
        return None;
    };
    Some(Bytes::from(body.to_string()))
}

async fn measure(client: &reqwest::Client, probe: &Probe, timeout: Duration) -> Option<f64> {
    let body = probe_body(&probe.path, &probe.model)?;
    let url = format!("{}{}", probe.url.as_str().trim_end_matches('/'), probe.path);
    let mut headers = probe.headers.clone();
    headers.remove(reqwest::header::CONTENT_LENGTH);
    headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("identity"),
    );
    let run = async {
        let resp = client
            .post(url)
            .headers(headers)
            .body(body)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let mut stream = resp.bytes_stream();
        let mut first = None;
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.ok()?;
            if !chunk.is_empty() {
                first.get_or_insert_with(Instant::now);
                buf.extend_from_slice(&chunk);
            }
        }
        let first = first?;
        let ended = Instant::now();
        let mut tokens = Tokens::default();
        let mut chars = 0usize;
        for line in String::from_utf8_lossy(&buf).lines() {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(data.trim()) else {
                continue;
            };
            tokens.update(Tokens::from_json(&v));
            for t in [
                &v["choices"][0]["delta"]["content"],
                &v["delta"]["text"],
                &v["delta"],
            ] {
                if let Some(s) = t.as_str() {
                    chars += s.chars().count();
                }
            }
        }
        let out = tokens.output().unwrap_or((chars / 4) as u64);
        let secs = ended
            .saturating_duration_since(first)
            .as_secs_f64()
            .max(0.001);
        Some(out as f64 / secs)
    };
    tokio::time::timeout(timeout, run).await.ok().flatten()
}

/// Measures a streaming reply as it passes and records the sample at its end.
pub fn measure_stream(
    events: impl Stream<Item = io::Result<Chunk>> + Send + 'static,
    store: Arc<Store>,
    key: String,
) -> impl Stream<Item = io::Result<Chunk>> + Send + 'static {
    async_stream::stream! {
        pin_mut!(events);
        let mut first = None;
        let mut tokens = Tokens::default();
        let mut failed = false;
        while let Some(item) = events.next().await {
            if let Ok(chunk) = &item {
                if !chunk.bytes.is_empty() {
                    first.get_or_insert_with(Instant::now);
                }
                tokens.update(chunk.tokens);
            } else {
                failed = true;
            }
            yield item;
        }
        if !failed
            && let (Some(first), Some(out)) = (first, tokens.output())
        {
            store.sample(&key, first, Instant::now(), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::new(Settings {
            tps: 10.0,
            sustain: Duration::from_secs(60),
            cooldown: Duration::from_secs(120),
        })
    }

    #[test]
    fn sustained_slow_output_benches_then_probe_decides() {
        let s = store();
        let t0 = Instant::now();
        // 100 tokens in 20 s = 5 tok/s, slow but not yet sustained.
        s.sample("p/m", t0, t0 + Duration::from_secs(20), 100);
        assert!(matches!(
            s.standing_at("p/m", t0 + Duration::from_secs(21)),
            Standing::Ready
        ));
        // Still slow 70 s after the first slow sample started: benched.
        s.sample(
            "p/m",
            t0 + Duration::from_secs(40),
            t0 + Duration::from_secs(70),
            100,
        );
        assert!(matches!(
            s.standing_at("p/m", t0 + Duration::from_secs(71)),
            Standing::Benched
        ));
        // Cooldown over: one caller gets to probe, the rest still skip it.
        let later = t0 + Duration::from_secs(70 + 121);
        assert!(matches!(s.standing_at("p/m", later), Standing::NeedsProbe));
        assert!(matches!(s.standing_at("p/m", later), Standing::Benched));
        s.probed("p/m", Some(4.0));
        assert!(matches!(s.standing("p/m"), Standing::Benched));
        let mut map = s.members.lock().unwrap();
        map.get_mut("p/m").unwrap().benched_until = Some(Instant::now());
        drop(map);
        assert!(matches!(s.standing("p/m"), Standing::NeedsProbe));
        s.probed("p/m", Some(25.0));
        assert!(matches!(s.standing("p/m"), Standing::Ready));
    }

    #[test]
    fn fast_samples_reset_and_small_replies_do_not_count() {
        let s = store();
        let t0 = Instant::now();
        s.sample("p/m", t0, t0 + Duration::from_secs(30), 60);
        s.sample(
            "p/m",
            t0 + Duration::from_secs(31),
            t0 + Duration::from_secs(32),
            200,
        );
        s.sample(
            "p/m",
            t0 + Duration::from_secs(40),
            t0 + Duration::from_secs(80),
            100,
        );
        assert!(matches!(
            s.standing_at("p/m", t0 + Duration::from_secs(81)),
            Standing::Ready
        ));
        // A tool call's 10-token reply is not a sample.
        s.sample("q/m", t0, t0 + Duration::from_secs(90), 10);
        assert!(matches!(
            s.standing_at("q/m", t0 + Duration::from_secs(91)),
            Standing::Ready
        ));
    }
}
