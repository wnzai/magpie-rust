//! Release benchmark for the ledger budget and status hot paths. It uses only
//! `UsageLedger`'s crate API, so the same file runs against an older revision:
//!   cargo test --release --lib ledger::bench -- --ignored --nocapture
//! `MAGPIE_LEDGER_BENCH_ROWS` (default `10000,50000`) selects ledger sizes.
use super::*;
use std::sync::Barrier;

fn ctx(i: usize) -> RecordContext {
    RecordContext {
        provider: format!("p{}", i % 4),
        group: Some("pool".into()),
        agent: "claude".into(),
        client: "claude".into(),
        caller: Some(format!("caller{}", i % 8)),
        model: Some(format!("m{}", i % 3)),
        request_model: None,
        account: None,
        route: "/v1/messages".into(),
        input_bytes: 100,
        price: pricing::resolve_price(&BTreeMap::new(), "anthropic", Some("claude-opus-4-1")),
        ttfb_ms: None,
    }
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

fn summary(label: &str, mut v: Vec<f64>, wall: f64) -> String {
    v.sort_by(f64::total_cmp);
    format!(
        "{label}: n={} p50={:.4}ms p95={:.4}ms p99={:.4}ms throughput={:.0}/s",
        v.len(),
        pct(&v, 0.50),
        pct(&v, 0.95),
        pct(&v, 0.99),
        v.len() as f64 / wall
    )
}

#[cfg(unix)]
fn peak_rss_kib() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage writes a complete rusage for RUSAGE_SELF.
    let usage = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init()
    };
    let raw = usage.ru_maxrss as u64;
    if cfg!(target_vendor = "apple") {
        raw / 1024
    } else {
        raw
    }
}

#[cfg(not(unix))]
fn peak_rss_kib() -> u64 {
    0
}

fn time_ms(f: impl FnOnce()) -> f64 {
    let start = Instant::now();
    f();
    start.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore]
fn ledger_budget_hotpath_bench() {
    let sizes: Vec<usize> = std::env::var("MAGPIE_LEDGER_BENCH_ROWS")
        .unwrap_or_else(|_| "10000,50000".into())
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let reg = crate::registry::Registry::default();
    for rows in sizes {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Arc::new(UsageLedger::open(Some(dir.path().to_path_buf())));
        for i in 0..rows {
            ledger.record_completion(&ctx(i), 200, false, 400, Some(120), Some(40));
        }
        assert!(ledger.flush().is_persisted());
        let now = now_ms();
        let day = crate::share::utc_day_window(now).0;
        let month = crate::share::utc_month_window(now).0;

        // Sequential budget checks (the per-request admission path).
        let mut seq = Vec::with_capacity(2000);
        let wall = Instant::now();
        for i in 0..2000 {
            seq.push(time_ms(|| {
                let (t, _) = ledger.caller_window_usage(&format!("caller{}", i % 8), day);
                let (_, c) = ledger.caller_window_usage(&format!("caller{}", i % 8), month);
                let p = ledger.provider_window_usage(&format!("p{}", i % 4), day);
                std::hint::black_box((t, c, p));
            }));
        }
        println!(
            "{}",
            summary(
                &format!("rows={rows} budget_check_seq"),
                seq,
                wall.elapsed().as_secs_f64()
            )
        );

        // 64 threads: 32 record + budget check (proxy requests), 32 poll status.
        let threads = 64;
        let per = 200;
        let barrier = Arc::new(Barrier::new(threads));
        let wall = Instant::now();
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let ledger = Arc::clone(&ledger);
                let barrier = Arc::clone(&barrier);
                let reg = reg.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    let mut lat = Vec::with_capacity(per);
                    for i in 0..per {
                        if t % 2 == 0 {
                            lat.push(time_ms(|| {
                                let c = ctx(t * per + i);
                                let caller = c.caller.clone().unwrap();
                                std::hint::black_box(ledger.caller_window_usage(&caller, day));
                                std::hint::black_box(ledger.caller_window_usage(&caller, month));
                                std::hint::black_box(
                                    ledger.provider_window_usage(&c.provider, day),
                                );
                                ledger.record_completion(&c, 200, false, 400, Some(120), Some(40));
                            }));
                        } else if i % 10 == 0 {
                            lat.push(time_ms(|| {
                                std::hint::black_box(ledger.status_bundle(&reg, &[], now_ms()));
                            }));
                        }
                    }
                    (t % 2 == 0, lat)
                })
            })
            .collect();
        let (mut req, mut status) = (Vec::new(), Vec::new());
        for h in handles {
            let (is_req, lat) = h.join().unwrap();
            if is_req {
                req.extend(lat)
            } else {
                status.extend(lat)
            }
        }
        let wall = wall.elapsed().as_secs_f64();
        println!(
            "{}",
            summary(&format!("rows={rows} c64_request_path"), req, wall)
        );
        println!(
            "{}",
            summary(&format!("rows={rows} c64_status_bundle"), status, wall)
        );
        assert!(ledger.flush().is_persisted());
        let expected = (rows + threads / 2 * per) as u64;
        assert_eq!(ledger.snapshot().totals.requests, expected);
        drop(ledger);
        let mut reopen = Vec::new();
        let wall = Instant::now();
        for _ in 0..100 {
            reopen.push(time_ms(|| {
                let again = UsageLedger::open(Some(dir.path().to_path_buf()));
                assert_eq!(again.snapshot().totals.requests, expected);
            }));
        }
        println!(
            "{}",
            summary(
                &format!("rows={rows} reopen"),
                reopen,
                wall.elapsed().as_secs_f64()
            )
        );
        println!("rows={rows} peak_rss_kib={}", peak_rss_kib());
    }
}

#[cfg(unix)]
fn rss_kib() -> i64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    assert!(out.status.success());
    std::str::from_utf8(&out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[cfg(unix)]
#[test]
#[ignore]
fn cold_budget_bench() {
    use std::io::Write;
    let high = std::env::var_os("MAGPIE_LEDGER_HIGH_CARDINALITY").is_some();
    let dir = tempfile::tempdir().unwrap();
    let mut file =
        std::io::BufWriter::new(fs::File::create(dir.path().join("usage.jsonl")).unwrap());
    let ms = now_ms();
    for i in 0..50_000 {
        let caller = if high && i % 2 == 1 {
            format!("guest{i}")
        } else {
            "bob".into()
        };
        writeln!(file, r#"{{"time_unix_ms":{ms},"provider":"p","caller":"{caller}","model":"m-{caller}","agent":"claude","route":"/v1/messages","status":200,"failed":false,"failover":false,"input_bytes":1,"output_bytes":1,"input_tokens":1,"output_tokens":1,"estimated_input_tokens":0,"estimated_output_tokens":0,"cost_usd":0.1}}"#).unwrap();
    }
    file.flush().unwrap();
    let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
    assert_eq!(ledger.snapshot().totals.requests, 50_000);
    let read = || {
        assert_eq!(
            ledger.caller_window_usage("bob", 0).0,
            if high { 50_000 } else { 100_000 }
        )
    };
    let before = rss_kib();
    let cold = time_ms(read);
    let after = rss_kib();
    let second = time_ms(read);
    let warm = rss_kib();
    let hot = time_ms(|| {
        for _ in 0..100 {
            read()
        }
    }) / 100.0;
    println!(
        "high={high} cold_ms={cold:.5} rss_before={before} rss_after={after} delta={} second_ms={second:.5} warm_delta={} hot_ms={hot:.5}",
        after - before,
        warm - before
    );
}
