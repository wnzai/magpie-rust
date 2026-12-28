use super::*;

fn package(dir: &Path, manifest: Value) {
    fs::create_dir_all(dir.join("page")).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    fs::write(
        dir.join("page/index.html"),
        "<script src='app.js'></script>",
    )
    .unwrap();
    fs::write(dir.join("page/app.js"), "throw Error('review only')").unwrap();
}

#[test]
fn page_review_and_copy_share_a_digest_but_never_an_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("pkg");
    let copy = tmp.path().join("copy");
    let manifest = json!({"name":"page", "version":"0.1.3", "magpie":{"page":{"file":"page/index.html"},"permissions":["usage:summary"],"options":{"secret":"hidden"}}});
    package(&path, manifest.clone());
    let report = inspect_report(&path, false).unwrap();
    assert_eq!(report["page_only"], true);
    assert_eq!(report["manifest"]["executable"]["hosts"], json!([]));
    assert_eq!(report["manifest"]["executable_declared"], json!([]));
    assert!(!report.to_string().contains("hidden"));
    assert!(report.get("entry").is_none());
    assert!(select(&path, None, false).is_err());
    assert!(select(&path, None, true).is_err());
    assert!(inspect_report(&path, true).is_err());
    let (sha, pkg) = page_snapshot(&path, &copy).unwrap();
    assert_eq!(pkg, manifest);
    assert_eq!(report["sha256"], sha);
    assert_eq!(inspect_report(&copy, false).unwrap()["sha256"], sha);
    assert!(page_snapshot(&path, &copy).is_err());
    fs::write(path.join("page/app.js"), "changed").unwrap();
    assert_ne!(inspect_report(&path, false).unwrap()["sha256"], sha);
    assert_eq!(inspect_report(&copy, false).unwrap()["sha256"], sha);

    fs::write(path.join("index.js"), "throw Error('never run')").unwrap();
    let mixed = inspect_report(&path, false).unwrap();
    assert_eq!(mixed["entry"], "index.js");
    assert!(mixed.get("page_only").is_none());
    assert!(page_snapshot(&path, &tmp.path().join("mixed")).is_err());
}

#[test]
fn invalid_pages_do_not_publish_a_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("pkg");
    let copy = tmp.path().join("copy");
    for file in [
        "",
        "/page/index.html",
        "../index.html",
        "page//index.html",
        "page/../page/index.html",
        "page\\index.html",
        "page/app.js",
        "page/missing.html",
        "page",
    ] {
        package(&path, json!({"magpie":{"page":{"file":file}}}));
        assert!(inspect_report(&path, false).is_err(), "{file}");
        assert!(page_snapshot(&path, &copy).is_err());
        assert!(!copy.exists());
    }
    for manifest in [
        json!({"magpie":{"page":{"file":"page/index.html","service":"page/app.js"}}}),
        json!({"magpie":{"page":{"file":"page/index.html"},"middleware":"missing.js"}}),
        json!({"main":"missing.js","magpie":{"page":{"file":"page/index.html"}}}),
    ] {
        package(&path, manifest);
        assert!(inspect_report(&path, false).is_err());
        assert!(page_snapshot(&path, &copy).is_err());
        assert!(!copy.exists());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        package(&path, json!({"magpie":{"page":{"file":"page/index.html"}}}));
        symlink(&path, tmp.path().join("linked")).unwrap();
        assert!(page_snapshot(&tmp.path().join("linked"), &copy).is_err());
        symlink("app.js", path.join("page/link.js")).unwrap();
        assert!(page_snapshot(&path, &copy).is_err());
        assert!(!copy.exists());
    }
}
