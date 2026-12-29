//! magpie.gateway strategies, as in @magpie-community/middleware-reserve,
//! are review-only until explicitly selected, trusted and enabled. Even then
//! they run only as offline strategies.json cases through check-middleware.
//! Set MAGPIE_TEST_BUN to run the Bun cases. MAGPIE_TEST_RESERVE_TGZ and
//! MAGPIE_TEST_RESERVE_INTEGRITY additionally check the published package.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

// A small, self-authored fixture that models the reserve contract. It keeps
// the two ordering rules under test without copying the community gateway.
const RESERVE: &str = r#"function ceilingOf(options) {
  const c = Number(options && options.ceiling)
  return Number.isFinite(c) && c > 0 && c <= 100 ? c : 80
}
function rank(seats, tier, tie) {
  return seats.map((_, i) => i).sort((a, b) => {
    return tier(seats[a]) - tier(seats[b]) || tie?.(seats[a], seats[b]) || a - b
  })
}
export const strategies = {
  ceiling(_pool, seats, options) {
    const limit = ceilingOf(options)
    const over = seat => seat.known && seat.used >= limit
    return rank(seats, seat => seat.resting ? 2 : over(seat) ? 1 : 0,
      (a, b) => over(a) && over(b) ? a.used - b.used : 0)
  },
  "accounts-first"(_pool, seats) {
    return rank(seats, seat => seat.resting ? 2 : seat.account ? 0 : 1,
      (a, b) => a.account && b.account
        ? (a.known ? a.used : 0) - (b.known ? b.used : 0)
        : !a.account && !b.account
          ? (b.weight || 1) - (a.weight || 1) || a.tokens - b.tokens
          : 0)
  },
}
"#;

fn run(home: &Path, bun: Option<&Path>, args: &[&str], ok: bool) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", home)
        .env("PATH", bun.and_then(Path::parent).unwrap_or(home))
        .current_dir(home)
        .arg("--home")
        .arg(home)
        .args(["plugin", "--json"])
        .args(args);
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json = if !out.stdout.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    };
    serde_json::from_slice(json).unwrap()
}

fn package(dir: &Path, magpie: Value, source: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("package.json"),
        json!({"name":"@magpie-community/middleware-reserve","version":"0.1.0","type":"module","magpie":magpie}).to_string(),
    )
    .unwrap();
    fs::write(dir.join("reserve.gateway.js"), source).unwrap();
}

fn approve(home: &Path, pkg: &str, name: &str) -> String {
    let report = run(
        home,
        None,
        &["host", "inspect", pkg, "--middleware-entry"],
        true,
    );
    let sha = report["sha256"].as_str().unwrap().to_owned();
    run(
        home,
        None,
        &[
            "host",
            "trust",
            "--name",
            name,
            pkg,
            "--sha256",
            &sha,
            "--middleware-entry",
        ],
        true,
    );
    sha
}

#[test]
fn gateway_entry_needs_explicit_selection_and_never_reaches_other_hosts() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    package(
        &home.join("pkg"),
        json!({"gateway":"./reserve.gateway.js","options":{"ceiling":80}}),
        RESERVE,
    );
    // Without --middleware-entry it stays review-only, digest and all.
    let review = run(home, None, &["host", "inspect", "./pkg"], true);
    assert_eq!(review["review_only"], true);
    assert_eq!(review["manifest"]["executable"]["hosts"], json!([]));
    let added = run(home, None, &["add", "./pkg"], true);
    assert!(
        added["next"]
            .as_str()
            .unwrap()
            .contains("not an OS sandbox")
    );
    run(
        home,
        None,
        &[
            "host",
            "trust",
            "--name",
            "reserve",
            "./pkg",
            "--sha256",
            review["sha256"].as_str().unwrap(),
        ],
        false,
    );

    let report = run(
        home,
        None,
        &["host", "inspect", "./pkg", "--middleware-entry"],
        true,
    );
    assert_eq!(report["entry"], "./reserve.gateway.js");
    assert_eq!(
        report["manifest"]["executable"]["entry_source"],
        "magpie.gateway"
    );
    assert_eq!(
        report["manifest"]["executable"]["hosts"],
        json!(["middleware"])
    );
    assert_eq!(
        report["manifest"]["executable_declared"],
        json!(["gateway"])
    );
    assert_eq!(
        report["manifest"]["redacted_fields"],
        json!(["magpie.options"])
    );
    assert_ne!(report["sha256"], review["sha256"]);
    let notes = report["limitations"].to_string();
    assert!(notes.contains("never call plugin strategies") && notes.contains("not an OS sandbox"));
    let checked = run(home, None, &["check", "./pkg"], false);
    assert_eq!(checked["items"][0]["status"], "review_only");

    let sha = approve(home, "./pkg", "reserve");
    let listed = run(home, None, &["host", "list"], true);
    assert_eq!(listed["plugins"][0]["status"], "disabled");
    assert_eq!(listed["plugins"][0]["approval"]["strategies_only"], true);
    fs::write(home.join("cases.json"), "[]").unwrap();
    for args in [
        &[
            "host",
            "check-middleware",
            "--name",
            "reserve",
            "--cases",
            "cases.json",
        ][..],
        &["host", "mcp", "--name", "reserve"][..],
    ] {
        let err = run(home, None, args, false);
        assert!(err["error"].as_str().unwrap().contains("disabled"), "{err}");
    }
    run(home, None, &["host", "enable", "--name", "reserve"], true);
    // MCP, provider serve and gateway hooks refuse the approval before any Bun lookup.
    let err = run(home, None, &["host", "mcp", "--name", "reserve"], false);
    assert!(
        err["error"].as_str().unwrap().contains("magpie.gateway"),
        "{err}"
    );
    let err = run(
        home,
        None,
        &[
            "host",
            "serve",
            "--name",
            "reserve",
            "--provider",
            "demo",
            "--listen",
            "127.0.0.1:0",
        ],
        false,
    );
    assert!(
        err["error"].as_str().unwrap().contains("magpie.gateway"),
        "{err}"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .arg("serve")
        .args([
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            "http://127.0.0.1:9",
        ])
        .args(["--middleware", "reserve", "--middleware-sha256", &sha])
        .args(["--middleware-model", "demo", "--middleware-hook", "request"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let diagnostics = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(diagnostics.contains("magpie.gateway"), "{diagnostics}");

    // magpie.middleware keeps priority, as upstream, and a wrong suffix is not an entry.
    for magpie in [
        json!({"gateway":"./reserve.gateway.js","middleware":"./missing.js"}),
        json!({"gateway":"./reserve.gateway.js.txt"}),
    ] {
        package(&home.join("other"), magpie, RESERVE);
        run(
            home,
            None,
            &["host", "inspect", "./other", "--middleware-entry"],
            false,
        );
    }
    // Any edit invalidates the approval.
    fs::write(home.join("pkg/reserve.gateway.js"), format!("{RESERVE}\n")).unwrap();
    let listed = run(home, None, &["host", "list"], true);
    assert_eq!(listed["plugins"][0]["status"], "changed");
}

fn bun() -> Option<std::path::PathBuf> {
    std::env::var_os("MAGPIE_TEST_BUN").map(Into::into)
}

fn check(home: &Path, bun: &Path, name: &str, cases: &Value, ok: bool) -> Value {
    fs::write(home.join("cases.json"), cases.to_string()).unwrap();
    run(
        home,
        Some(bun),
        &[
            "host",
            "check-middleware",
            "--name",
            name,
            "--cases",
            "cases.json",
        ],
        ok,
    )
}

fn failures(report: &Value) -> Vec<Value> {
    report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["failures"].clone())
        .collect()
}

#[test]
fn exact_package_preflight_exposes_native_fallback_and_changed_package_falls_back() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let Some(tgz) = std::env::var_os("MAGPIE_TEST_RESERVE_TGZ") else {
        return;
    };
    fs::copy(tgz, home.join("reserve.tgz")).unwrap();
    run(
        home,
        None,
        &[
            "host",
            "unpack",
            "reserve.tgz",
            "--integrity",
            "sha512-rFtHdBSdRFYnZQCLAHRq6NZYAfl0VhXSSvTAdNU/3qK6zzyzwpt1qpwlIKbYQNvV2ZjcOwoN8Fhh60/BWUjx3A==",
            "--dir",
            "pkg",
        ],
        true,
    );
    let checked = run(home, None, &["check", "./pkg"], true);
    assert_eq!(checked["items"][0]["status"], "native_strategies");
    assert!(
        checked["items"][0]["next"]
            .as_str()
            .unwrap()
            .contains("reserve/ceiling")
    );
    assert!(
        checked["items"][0]["next"]
            .as_str()
            .unwrap()
            .contains("reserve/accounts-first")
    );
    assert!(
        checked["items"][0]["next"]
            .as_str()
            .unwrap()
            .contains("never run the package JavaScript")
    );

    let added = run(home, None, &["add", "./pkg"], true);
    assert_eq!(added["compatibility"]["status"], "native_strategies");
    assert!(
        added["next"]
            .as_str()
            .unwrap()
            .contains("configured token budgets"),
        "{added}"
    );
    assert_eq!(added["source"]["review_only"], true);

    // Keep the exact name, version and entry point, changing just one byte.
    let path = home.join("pkg/reserve.gateway.js");
    let mut bytes = fs::read(&path).unwrap();
    bytes.push(b'\n');
    fs::write(path, bytes).unwrap();
    let changed = run(home, None, &["check", "./pkg"], false);
    assert_eq!(changed["items"][0]["status"], "review_only");
    assert_eq!(changed["failed"], 1);
    let changed_add = run(home, None, &["add", "./pkg"], true);
    assert_eq!(changed_add["compatibility"]["status"], "review_only");
    assert!(
        !changed_add["next"]
            .as_str()
            .unwrap()
            .contains("reserve/ceiling")
    );
    assert!(
        !changed["items"][0]["next"]
            .as_str()
            .unwrap()
            .contains("reserve/ceiling")
    );
}

#[test]
fn both_reserve_strategies_follow_the_community_contract() {
    let Some(bun) = bun() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    package(
        &home.join("pkg"),
        json!({"gateway":"./reserve.gateway.js"}),
        RESERVE,
    );
    approve(home, "./pkg", "reserve");
    run(home, None, &["host", "enable", "--name", "reserve"], true);
    let seat = |key: &str, used: f64| json!({"key":key,"account":true,"known":true,"used":used});
    let cases = json!([
        {"name":"ceiling default","strategy":"ceiling","seats":[seat("work",83.0),seat("home",5.0),seat("spare",60.0)],"expect":["home","spare","work"]},
        {"name":"ceiling option","strategy":"ceiling","options":{"ceiling":50},"seats":[seat("work",55.0),seat("home",49.5)],"expect":["home","work"]},
        {"name":"ceiling bad option is 80","strategy":"ceiling","options":{"ceiling":"lots"},"seats":[seat("a",79.0),seat("b",0.0)],"expect":["a","b"]},
        {"name":"ceiling resting last","strategy":"ceiling","seats":[{"key":"a","account":true,"known":true,"used":10,"resting":true},seat("b",95.0),seat("c",20.0)],"expect":["c","b","a"]},
        {"name":"ceiling by index","strategy":"ceiling","pool":"group/fast","seats":[{"known":true,"used":90},{}],"expect":[1,0]},
        {"name":"accounts first","strategy":"accounts-first","seats":[{"key":"paid","tokens":0},seat("pro",70.0),seat("max",20.0)],"expect":["max","pro","paid"]},
        {"name":"keys by weight","strategy":"accounts-first","seats":[{"key":"k1","weight":1,"tokens":10},{"key":"k2","weight":3,"tokens":900000},{"key":"k3","weight":1,"tokens":2}],"expect":["k2","k3","k1"]},
        {"name":"ceiling wrong expectation","strategy":"ceiling","seats":[seat("a",1.0),seat("b",2.0)],"expect":["b","a"]},
        {"name":"accounts-first wrong expectation","strategy":"accounts-first","seats":[{"key":"key"},seat("pro",1.0)],"expect":["key","pro"]},
        {"name":"unknown strategy","strategy":"drain","seats":[seat("a",1.0)],"expect":["a"]}
    ]);
    let report = check(home, &bun, "reserve", &cases, false);
    assert_eq!(
        (report["total"].clone(), report["passed"].clone()),
        (json!(10), json!(7)),
        "{report}"
    );
    let f = failures(&report);
    assert!(f[..7].iter().all(|x| x == &json!([])), "{report}");
    assert_eq!(f[7], json!(["order"]));
    assert_eq!(report["cases"][7]["order"], json!([0, 1]));
    assert_eq!(f[8], json!(["order"]));
    assert_eq!(report["cases"][8]["order"], json!([1, 0]));
    assert_eq!(f[9], json!(["missing_strategy"]));
    assert!(
        report["limitations"]
            .to_string()
            .contains("never call plugin strategies")
    );

    // Malformed suites are rejected before Bun loads the entry.
    for bad in [
        json!([{"name":"dup keys","strategy":"ceiling","seats":[{"key":"a"},{"key":"a"}],"expect":["a","a"]}]),
        json!([{"name":"dup expect","strategy":"accounts-first","seats":[{"key":"a"},{"key":"b"}],"expect":["a","a"]}]),
        json!([{"name":"short expect","strategy":"ceiling","seats":[{"key":"a"},{"key":"b"}],"expect":["a"]}]),
        json!([{"name":"unknown expect","strategy":"accounts-first","seats":[{"key":"a"}],"expect":["z"]}]),
        json!([{"name":"bad seat field","strategy":"ceiling","seats":[{"key":"a","secret":"x"}],"expect":["a"]}]),
        json!([{"name":"bad seat type","strategy":"ceiling","seats":[{"key":"a","used":"90"}],"expect":["a"]}]),
        json!([{"name":"no seats","strategy":"ceiling","seats":[],"expect":[]}]),
        json!([{"name":"bad name","strategy":"../x","seats":[{"key":"a"}],"expect":["a"]}]),
        json!([{"name":"extra","strategy":"ceiling","seats":[{"key":"a"}],"expect":["a"],"request":{}}]),
        json!([{"name":"","strategy":"ceiling","seats":[{"key":"a"}],"expect":["a"]}]),
        json!([]),
    ] {
        let err = check(home, &bun, "reserve", &bad, false);
        assert!(
            err["error"].as_str().unwrap().contains("cases.json"),
            "{bad}: {err}"
        );
    }
    // Refuse ordinary hook requests before importing the module.
    let hook = json!([{"name":"hook","request":{"messages":[]}}]);
    let err = check(home, &bun, "reserve", &hook, false);
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("only strategy cases"),
        "{err}"
    );
}

#[test]
fn a_throw_or_a_non_permutation_is_a_failure_not_an_order() {
    let Some(bun) = bun() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    package(
        &home.join("pkg"),
        json!({"gateway":"./reserve.gateway.js"}),
        r#"let calls = 0
export const strategies = {
  boom() { throw new Error("no") },
  dup: (p, s) => s.map(() => 0),
  sparse: () => [,1],
  short: (p, s) => [0],
  big: (p, s) => s.map((_, i) => i + 1),
  frac: (p, s) => s.map((_, i) => i + 0.5),
  text: (p, s) => s.map((_, i) => String(i)),
  later: async (p, s) => s.map((_, i) => i),
  mutate(p, s, o) { s.reverse(); o.ceiling = 1; calls++; return s.map((_, i) => i) },
  echo: { order: (p, s, o) => p === "group/x" && o.ceiling === 5 && s[0].weight === 1 && s[0].soon.length === 0 ? [1, 0] : [0, 1] },
  count: () => [calls - 1],
}
"#,
    );
    approve(home, "./pkg", "probe");
    run(home, None, &["host", "enable", "--name", "probe"], true);
    let two = json!([{"key":"a"},{"key":"b"}]);
    let mut cases = Vec::new();
    for s in [
        "boom", "dup", "short", "big", "frac", "text", "later", "sparse",
    ] {
        cases.push(json!({"name":s,"strategy":s,"seats":two,"expect":["a","b"]}));
    }
    cases.push(json!({"name":"mutate","strategy":"mutate","options":{"ceiling":9},"seats":two,"expect":["a","b"]}));
    cases.push(json!({"name":"echo","strategy":"echo","pool":"group/x","options":{"ceiling":5},"seats":two,"expect":["b","a"]}));
    cases.push(
        json!({"name":"state","strategy":"count","seats":[{"key":"only"}],"expect":["only"]}),
    );
    let report = check(home, &bun, "probe", &json!(cases), false);
    let f = failures(&report);
    assert_eq!(f[0], json!(["hook_error"]), "{report}");
    for row in &f[1..8] {
        assert_eq!(row, &json!(["invalid_order"]), "{report}");
    }
    assert!(f[8..].iter().all(|x| x == &json!([])), "{report}");
    assert!(report["cases"][1].get("order").is_none());
}

#[test]
fn published_reserve_package_passes_its_own_cases() {
    let (Some(bun), Some(tgz), Some(pin)) = (
        bun(),
        std::env::var_os("MAGPIE_TEST_RESERVE_TGZ"),
        std::env::var("MAGPIE_TEST_RESERVE_INTEGRITY").ok(),
    ) else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::copy(&tgz, home.join("reserve.tgz")).unwrap();
    let unpacked = run(
        home,
        None,
        &[
            "host",
            "unpack",
            "reserve.tgz",
            "--integrity",
            &pin,
            "--dir",
            "pkg",
        ],
        true,
    );
    assert_eq!(unpacked["source"]["review_only"], true);
    use sha2::{Digest, Sha256};
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(fs::read(home.join("reserve.tgz")).unwrap())
        ),
        "b4a0d4522f8851a687026c0ebeb4128aa92caa563c7786c398b4dacaa495b7ca"
    );
    approve(home, "./pkg", "reserve");
    run(home, None, &["host", "enable", "--name", "reserve"], true);
    // packages/reserve/strategies.json from magpie-community/plugins (b3a3e60), abridged.
    let seat = |key: &str, used: f64| json!({"key":key,"account":true,"known":true,"used":used});
    let cases = json!([
        {"name":"first account until the ceiling","strategy":"ceiling","seats":[seat("work",42.0),seat("home",5.0)],"expect":["work","home"]},
        {"name":"past the ceiling waits","strategy":"ceiling","seats":[seat("work",83.0),seat("home",5.0),seat("spare",60.0)],"expect":["home","spare","work"]},
        {"name":"all past, least used first","strategy":"ceiling","seats":[seat("a",97.0),seat("b",81.0),seat("c",90.0)],"expect":["b","c","a"]},
        {"name":"not known counts as below","strategy":"ceiling","seats":[seat("a",99.0),{"key":"new","account":true,"known":false},{"key":"key","account":false}],"expect":["new","key","a"]},
        {"name":"resting account after keys","strategy":"accounts-first","seats":[{"key":"pro","account":true,"known":true,"used":1,"resting":true},{"key":"key","account":false}],"expect":["key","pro"]}
    ]);
    let report = check(home, &bun, "reserve", &cases, true);
    assert_eq!(report["failed"], 0, "{report}");
    assert_eq!(report["passed"], 5);
}
