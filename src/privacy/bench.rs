//! Manual release-mode microbenchmark for custom literals and unclosed PEM blocks.
//!
//! ```sh
//! cargo test --release --lib privacy::bench -- --ignored --nocapture
//! ```
//!
//! Prints one tab-separated row per case: name, input bytes, median ns per call
//! over 7 samples, and the number of redactions in the output.

use std::{
    hint::black_box,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::body::Bytes;
use serde_json::json;

use super::{PrivacyVault, SseRestorer};

fn median_ns(mut f: impl FnMut()) -> f64 {
    f();
    let probe = Instant::now();
    f();
    let once = probe.elapsed().max(Duration::from_nanos(1));
    let iterations = (Duration::from_millis(20).as_nanos() / once.as_nanos()).clamp(1, 100_000);
    let mut samples: Vec<f64> = (0..7)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..iterations {
                f();
            }
            start.elapsed().as_nanos() as f64 / iterations as f64
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    samples[3]
}

fn rules(k: usize, cjk: bool) -> Vec<String> {
    (0..k)
        .map(|i| {
            if cjk {
                format!("内部项目代号{i:04}号")
            } else {
                format!("acct-{i:04}.corp.internal")
            }
        })
        .collect()
}

fn fill(size: usize, unit: &str) -> String {
    let mut out = String::with_capacity(size + unit.len());
    while out.len() < size {
        out.push_str(unit);
    }
    out
}

fn payload(kind: &str, size: usize, k: usize) -> String {
    match kind {
        "plain" => fill(size, "The quick brown fox jumps over the lazy dog 0123 "),
        // One real hit every ~1 KiB, the rest plain text.
        "mixed" => {
            let mut out = String::new();
            let mut i = 0;
            while out.len() < size {
                out.push_str(&fill(1000, "ordinary log line without secrets. "));
                out.push_str(&format!(" acct-{:04}.corp.internal ", (i * 7) % k));
                i += 1;
            }
            out
        }
        // Every position starts a long partial match that never completes.
        "prefix" => fill(size, "acct-00 acct-0000.corp.interna acct-"),
        "cjk" => {
            let mut out = String::new();
            let mut i = 0;
            while out.len() < size {
                out.push_str(&fill(600, "普通的中文对话内容没有敏感信息。"));
                out.push_str(&format!("内部项目代号{:04}号", (i * 7) % k));
                i += 1;
            }
            out
        }
        _ => unreachable!(),
    }
}

fn count_markers(text: &str) -> usize {
    text.matches("{{").count()
}

#[test]
#[ignore = "manual release-mode microbenchmark"]
fn privacy_literal_and_pem_microbenchmark() {
    println!("case\tbytes\tp50_ns\tredactions");
    for kind in ["plain", "mixed", "prefix", "cjk"] {
        for k in [1, 16, 128, 512] {
            let vault = PrivacyVault::with_literals(rules(k, kind == "cjk"));
            for size in [4096, 16384, 65536] {
                let input = payload(kind, size, k);
                let out = vault.redact_display(&input);
                let ns = median_ns(|| {
                    black_box(vault.redact_display(black_box(&input)));
                });
                println!(
                    "literal/{kind}/K={k}\t{}\t{ns:.0}\t{}",
                    input.len(),
                    count_markers(&out)
                );
            }
        }
    }

    // Every rule is a suffix of the next: `x`, `xx`, ..., `x` * 512.
    let nested = PrivacyVault::with_literals((1..=512).map(|n| "x".repeat(n)).collect());
    let input = "x".repeat(65536);
    let out = nested.redact_display(&input);
    let ns = median_ns(|| {
        black_box(nested.redact_display(black_box(&input)));
    });
    println!(
        "literal/nested/K=512\t{}\t{ns:.0}\t{}",
        input.len(),
        count_markers(&out)
    );

    // Streaming response restoration: 64 KiB of text in 256-byte SSE deltas.
    for k in [1, 16, 128, 512] {
        let vault = Arc::new(PrivacyVault::with_literals(rules(k, false)));
        let text = payload("mixed", 65536, k);
        let events: Vec<Bytes> = text
            .as_bytes()
            .chunks(256)
            .map(|chunk| {
                let part = String::from_utf8_lossy(chunk);
                let ev = json!({"type":"content_block_delta","index":0,
                    "delta":{"type":"text_delta","text":part}});
                Bytes::from(format!("event: content_block_delta\ndata: {ev}\n\n"))
            })
            .chain(std::iter::once(Bytes::from_static(
                b"event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            )))
            .collect();
        let mut redactions = 0;
        let ns = median_ns(|| {
            let mut restorer = SseRestorer::new(Arc::clone(&vault));
            let mut total = 0;
            for ev in &events {
                let out = restorer.process_chunk(black_box(ev)).unwrap();
                total += count_markers(std::str::from_utf8(&out).unwrap());
            }
            redactions = total;
        });
        println!("stream/mixed/K={k}\t{}\t{ns:.0}\t{redactions}", text.len());
    }

    let line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCrun26Fixture/";
    let truncated_key = format!(
        "-----BEGIN RSA PRIVATE KEY-----\n{}",
        vec![line; 25].join("\n")
    );
    let pem_cases = [
        (
            "pem/repeated-begin-64k",
            fill(65536, "-----BEGIN PRIVATE KEY-----\n"),
        ),
        (
            "pem/repeated-begin-rsa-64k",
            fill(65536, "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n"),
        ),
        (
            "pem/truncated-key-in-16k",
            format!(
                "{}\n{truncated_key}",
                fill(16384 - truncated_key.len(), "debug this config please. ")
            ),
        ),
        (
            "pem/truncated-key-json-escaped",
            json!({"pem": truncated_key}).to_string(),
        ),
        (
            "pem/pgp-unclosed-in-16k",
            format!(
                "{}\n-----BEGIN PGP PRIVATE KEY BLOCK-----\nVersion: run26\n\n{}\n=Ab3x",
                fill(16384 - 1700, "debug this config please. "),
                vec![line; 25].join("\n")
            ),
        ),
        (
            "pem/truncated-trailing-space",
            format!("{truncated_key} \nThanks"),
        ),
        (
            "pem/discussion-16k",
            fill(
                16384,
                "A PKCS#8 file starts with -----BEGIN PRIVATE KEY-----\nand the body is base64. ",
            ),
        ),
        (
            "pem/closed-key-16k",
            format!(
                "{}\n{truncated_key}\n-----END RSA PRIVATE KEY-----",
                fill(16384 - truncated_key.len(), "debug this config please. ")
            ),
        ),
    ];
    let vault = PrivacyVault::new();
    for (name, input) in pem_cases {
        let out = vault.redact_display(&input);
        let leaked = out.contains("run26Fixture");
        let ns = median_ns(|| {
            black_box(vault.redact_display(black_box(&input)));
        });
        println!(
            "{name}\t{}\t{ns:.0}\t{} leaked={leaked}",
            input.len(),
            count_markers(&out)
        );
    }
}
