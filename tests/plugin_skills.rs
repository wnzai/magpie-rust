use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    command
        .env_clear()
        .envs(std::env::vars_os().filter(|(k, _)| {
            cfg!(windows) && k.eq_ignore_ascii_case(std::ffi::OsStr::new("SystemRoot"))
        }))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("TMPDIR", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(["plugin", "host", "--json"]);
    command
}

fn cli(home: &Path, args: &[&str], ok: bool) -> Value {
    let out = command(home).args(args).output().unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "args={args:?}\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if ok {
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        assert!(out.stdout.is_empty());
        serde_json::from_slice(&out.stderr).unwrap()
    }
}

fn trust_and_enable(home: &Path, name: &str, source: &Path, enable: bool) -> String {
    let inspected = cli(home, &["inspect", source.to_str().unwrap()], true);
    let sha = inspected["sha256"].as_str().unwrap().to_owned();
    cli(
        home,
        &[
            "trust",
            "--name",
            name,
            source.to_str().unwrap(),
            "--sha256",
            &sha,
        ],
        true,
    );
    if enable {
        cli(home, &["enable", "--name", name], true);
    }
    sha
}

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn spawn(home: &Path, bun: &Path, name: &str, extra: &[&str]) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear()
            .envs(std::env::vars_os().filter(|(k, _)| {
                cfg!(windows) && k.eq_ignore_ascii_case(std::ffi::OsStr::new("SystemRoot"))
            }))
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("TMPDIR", home)
            .env("TEMP", home)
            .env("TMP", home)
            .env("PATH", bun.parent().unwrap())
            .arg("--home")
            .arg(home)
            .args(["plugin", "host", "mcp", "--name", name])
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{msg}").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
            panic!("invalid JSON-RPC reply ({e}): {line:?}");
        });
        assert_eq!(reply["id"], id);
        reply
    }

    fn initialize_as(&mut self, client_name: &str) {
        let reply = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": client_name, "version": "1.0"}
            }),
        );
        assert!(reply.get("result").is_some(), "init failed: {reply}");
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn write_reader_plugin(dir: &Path, with_permission: bool) {
    fs::create_dir_all(dir).unwrap();
    let pkg = if with_permission {
        json!({
            "name": "synthetic-skills-reader",
            "version": "1.0.0",
            "type": "module",
            "main": "./index.mjs",
            "magpie": { "permissions": ["skills:read"] }
        })
    } else {
        json!({
            "name": "synthetic-skills-unasked",
            "version": "1.0.0",
            "type": "module",
            "main": "./index.mjs"
        })
    };
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        dir.join("index.mjs"),
        r#"
export const SyntheticReader = async () => ({
  tool: {
    inspect_ctx: {
      description: "Reports what skills context the host passed.",
      args: { type: "object", properties: { agent: { type: "string" } } },
      async execute(_args, ctx) {
        return {
          hasSkills: "skills" in ctx,
          skills: ctx.skills === undefined ? null : ctx.skills,
          skillsUndefined: ctx.skills === undefined,
          skillsError: ctx.skillsError ?? null,
          hasReadSkill: typeof ctx.readSkill === "function",
          agent: ctx.agent,
          frozen: Array.isArray(ctx.skills) && Object.isFrozen(ctx.skills) && ctx.skills.every(s => Object.isFrozen(s)),
        }
      },
    },
    read: {
      description: "Calls ctx.readSkill(name) and captures success or error.",
      args: { type: "object", properties: { name: { type: "string" } }, required: ["name"] },
      async execute({ name }, ctx) {
        if (typeof ctx.readSkill !== "function") {
          return { ok: false, error: "no_readSkill" }
        }
        try {
          return { ok: true, text: await ctx.readSkill(name) }
        } catch (err) {
          return { ok: false, error: String(err?.message ?? err) }
        }
      },
    },
  },
})
"#,
    )
    .unwrap();
}

fn write_synthetic_skills(dir: &Path) {
    fs::create_dir_all(dir.join("pdf")).unwrap();
    fs::write(
        dir.join("pdf/SKILL.md"),
        "---\nname: pdf\ndescription: Read and fill PDF forms\n---\n# PDF Skill\nUse synthetic pdf steps.\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("release-notes")).unwrap();
    fs::write(
        dir.join("release-notes/SKILL.md"),
        "---\nname: release-notes\ndescription: >\n  Write release notes\n  from commits\ndisable-model-invocation: true\n---\n# Release Notes\nManual trigger only.\n",
    )
    .unwrap();
    // Top-level unrelated file and subfolder without SKILL.md must never be imported.
    fs::write(dir.join("secret.txt"), "TOP_SECRET_DO_NOT_EXPOSE").unwrap();
    fs::create_dir_all(dir.join("notes-only")).unwrap();
    fs::write(dir.join("notes-only/README.md"), "not a skill").unwrap();
}

#[test]
fn skills_import_validation_rejection_and_lifecycle_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    let reader = home.join("reader");
    write_reader_plugin(&reader, true);
    let unasked = home.join("unasked");
    write_reader_plugin(&unasked, false);
    let single_file = home.join("single.mjs");
    fs::write(&single_file, "export default () => ({ tool: {} })").unwrap();

    let skills_dir = home.join("synthetic-skills");
    write_synthetic_skills(&skills_dir);

    // Unknown plugin is rejected.
    let err = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            skills_dir.to_str().unwrap(),
        ],
        false,
    );
    assert!(err["error"].as_str().unwrap().contains("unknown"));

    // Trust reader (disabled) and unasked (enabled) and single-file.
    trust_and_enable(home, "reader", &reader, false);
    trust_and_enable(home, "unasked", &unasked, true);
    trust_and_enable(home, "single", &single_file, true);

    // Plugin without skills:read declaration is refused.
    let err = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "unasked",
            skills_dir.to_str().unwrap(),
        ],
        false,
    );
    assert!(err["error"].as_str().unwrap().contains("skills:read"));
    let err = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "single",
            skills_dir.to_str().unwrap(),
        ],
        false,
    );
    assert!(err["error"].as_str().unwrap().contains("skills:read"));

    // Before grant, show reports granted: false.
    let before = cli(home, &["skills", "show", "--name", "reader"], true);
    assert_eq!(before["granted"], false);
    assert_eq!(before["count"], 0);
    assert_eq!(before["skills"], json!([]));

    // Rejection paths for unsafe directories & files.
    let not_dir = home.join("not-a-dir.txt");
    fs::write(&not_dir, "hello").unwrap();
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            not_dir.to_str().unwrap(),
        ],
        false,
    );

    #[cfg(unix)]
    {
        let root_link = home.join("skills-link");
        std::os::unix::fs::symlink(&skills_dir, &root_link).unwrap();
        let err = cli(
            home,
            &[
                "skills",
                "import",
                "--name",
                "reader",
                root_link.to_str().unwrap(),
            ],
            false,
        );
        assert!(err["error"].as_str().unwrap().contains("symlink"));

        let child_link_dir = home.join("bad-child-link");
        fs::create_dir(&child_link_dir).unwrap();
        std::os::unix::fs::symlink(skills_dir.join("pdf"), child_link_dir.join("pdf")).unwrap();
        let err = cli(
            home,
            &[
                "skills",
                "import",
                "--name",
                "reader",
                child_link_dir.to_str().unwrap(),
            ],
            false,
        );
        assert!(err["error"].as_str().unwrap().contains("links"));

        let md_link_dir = home.join("bad-md-link");
        fs::create_dir_all(md_link_dir.join("escape")).unwrap();
        std::os::unix::fs::symlink(&not_dir, md_link_dir.join("escape/SKILL.md")).unwrap();
        let err = cli(
            home,
            &[
                "skills",
                "import",
                "--name",
                "reader",
                md_link_dir.to_str().unwrap(),
            ],
            false,
        );
        assert!(err["error"].as_str().unwrap().contains("links"));
    }

    // Traversal in frontmatter name is rejected.
    let bad_name_dir = home.join("bad-name");
    fs::create_dir_all(bad_name_dir.join("okfolder")).unwrap();
    fs::write(
        bad_name_dir.join("okfolder/SKILL.md"),
        "---\nname: ../secret\ndescription: bad\n---\nbody\n",
    )
    .unwrap();
    let err = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            bad_name_dir.to_str().unwrap(),
        ],
        false,
    );
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("invalid skill name")
    );

    // Duplicate names are rejected.
    let dup_dir = home.join("dup-skills");
    fs::create_dir_all(dup_dir.join("one")).unwrap();
    fs::create_dir_all(dup_dir.join("two")).unwrap();
    fs::write(dup_dir.join("one/SKILL.md"), "---\nname: same\n---\na\n").unwrap();
    fs::write(dup_dir.join("two/SKILL.md"), "---\nname: same\n---\nb\n").unwrap();
    let err = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            dup_dir.to_str().unwrap(),
        ],
        false,
    );
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("duplicate skill name")
    );

    // Oversized SKILL.md (> 1 MiB) is rejected.
    let big_dir = home.join("big-skill");
    fs::create_dir_all(big_dir.join("huge")).unwrap();
    fs::write(big_dir.join("huge/SKILL.md"), vec![b'a'; (1 << 20) + 1]).unwrap();
    let err = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            big_dir.to_str().unwrap(),
        ],
        false,
    );
    assert!(err["error"].as_str().unwrap().contains("1 MiB"));

    // Invalid UTF-8 SKILL.md is rejected.
    let bad_utf8_dir = home.join("bad-utf8");
    fs::create_dir_all(bad_utf8_dir.join("bin")).unwrap();
    fs::write(bad_utf8_dir.join("bin/SKILL.md"), [0xff, 0xfe, 0x00]).unwrap();
    let err = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            bad_utf8_dir.to_str().unwrap(),
        ],
        false,
    );
    assert!(err["error"].as_str().unwrap().contains("UTF-8"));

    // Valid import succeeds, keeps disabled plugin disabled, and exposes no host paths.
    let imported = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            skills_dir.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(imported["action"], "skills_granted");
    assert_eq!(imported["permission"], "skills:read");
    assert_eq!(imported["count"], 2);
    assert_eq!(
        imported["skills"],
        json!([
            {"name": "pdf", "description": "Read and fill PDF forms", "manual": false},
            {"name": "release-notes", "description": "Write release notes from commits", "manual": true}
        ])
    );
    let imported_text = imported.to_string();
    assert!(!imported_text.contains(skills_dir.to_str().unwrap()));
    assert!(!imported_text.contains("TOP_SECRET_DO_NOT_EXPOSE"));
    assert_eq!(
        cli(home, &["list"], true)["plugins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "reader")
            .unwrap()["status"],
        "disabled"
    );

    let sha = imported["sha256"].as_str().unwrap();
    let snapshot_file = home.join(format!(".config/magpie-rust/plugin-skills/{sha}.json"));
    assert!(snapshot_file.is_file());
    let snap_raw = fs::read_to_string(&snapshot_file).unwrap();
    assert!(!snap_raw.contains(skills_dir.to_str().unwrap()));
    assert!(!snap_raw.contains("TOP_SECRET_DO_NOT_EXPOSE"));

    let shown = cli(home, &["skills", "show", "--name", "reader"], true);
    assert_eq!(shown["granted"], true);
    assert_eq!(shown["status"], "ok");
    assert_eq!(shown["count"], 2);
    assert!(!shown.to_string().contains("Use synthetic pdf steps."));

    // Update clears skills grant and removes snapshot so new code never auto-inherits skills:read.
    let reader_v2 = home.join("reader-v2");
    write_reader_plugin(&reader_v2, true);
    fs::write(reader_v2.join("note.txt"), "v2").unwrap();
    let preview = cli(
        home,
        &["update", "--name", "reader", reader_v2.to_str().unwrap()],
        true,
    );
    assert!(snapshot_file.exists(), "preview must not delete snapshot");
    let review = preview["review"].as_str().unwrap();
    cli(
        home,
        &[
            "update",
            "--name",
            "reader",
            reader_v2.to_str().unwrap(),
            "--accept",
            review,
        ],
        true,
    );
    assert!(!snapshot_file.exists());
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader"], true)["granted"],
        false
    );

    // Re-trusting clears any prior skills:read grant and deletes the snapshot.
    trust_and_enable(home, "reader", &reader_v2, false);
    assert!(!snapshot_file.exists());
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader"], true)["granted"],
        false
    );

    // Re-import then verify failed re-import preserves the existing valid snapshot atomically.
    let kept = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            skills_dir.to_str().unwrap(),
        ],
        true,
    );
    let kept_file = home.join(format!(
        ".config/magpie-rust/plugin-skills/{}.json",
        kept["sha256"].as_str().unwrap()
    ));
    assert!(kept_file.is_file());
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            bad_name_dir.to_str().unwrap(),
        ],
        false,
    );
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader"], true)["sha256"],
        kept["sha256"]
    );
    assert!(kept_file.is_file());

    let note = kept_file.with_file_name("notes.txt");
    fs::write(&note, "keep").unwrap();
    // Uninstall removes snapshot cleanly after commit.
    cli(home, &["uninstall", "--name", "reader"], true);
    assert!(!kept_file.exists());
    assert_eq!(fs::read_to_string(&note).unwrap(), "keep");
    fs::remove_file(&note).unwrap();

    // Refuses a symlinked plugin-skills storage directory.
    #[cfg(unix)]
    {
        trust_and_enable(home, "reader", &reader_v2, false);
        let storage_dir = home.join(".config/magpie-rust/plugin-skills");
        let _ = fs::remove_dir_all(&storage_dir);
        let decoy = home.join("decoy-storage");
        fs::create_dir(&decoy).unwrap();
        std::os::unix::fs::symlink(&decoy, &storage_dir).unwrap();
        let err = cli(
            home,
            &[
                "skills",
                "import",
                "--name",
                "reader",
                skills_dir.to_str().unwrap(),
            ],
            false,
        );
        assert!(err["error"].as_str().unwrap().contains("skills storage"));
        assert_eq!(fs::read_dir(&decoy).unwrap().count(), 0);
    }
}

#[test]
fn skills_runtime_contract_revocation_tamper_and_no_client_spoofing() {
    let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    let bun = Path::new(&bun);
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    let reader = home.join("reader");
    write_reader_plugin(&reader, true);
    let unasked = home.join("unasked");
    write_reader_plugin(&unasked, false);
    trust_and_enable(home, "reader", &reader, true);
    trust_and_enable(home, "unasked", &unasked, true);

    // 1. Default (ungranted): client self-reported identity ("claude") NEVER authorizes skills:read.
    {
        let mut client = McpClient::spawn(home, bun, "reader", &[]);
        client.initialize_as("claude");
        let reply = client.call_tool("reader_inspect_ctx", json!({"agent": "claude"}));
        let data: Value =
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["hasSkills"], false);
        assert_eq!(data["skillsUndefined"], true);
        assert_eq!(data["hasReadSkill"], false);
        assert_eq!(data["agent"], "");
    }
    {
        let mut client = McpClient::spawn(home, bun, "unasked", &[]);
        client.initialize_as("claude");
        let reply = client.call_tool("unasked_inspect_ctx", json!({"agent": "claude"}));
        let data: Value =
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["hasSkills"], false);
        assert_eq!(data["hasReadSkill"], false);
    }

    // 2. Import synthetic skills, then delete original directory to prove static read-only snapshot.
    let skills_dir = home.join("synthetic-skills");
    write_synthetic_skills(&skills_dir);
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            skills_dir.to_str().unwrap(),
        ],
        true,
    );
    fs::remove_dir_all(&skills_dir).unwrap();

    {
        let mut client = McpClient::spawn(home, bun, "reader", &["--reuse-idle-ms", "500"]);
        client.initialize_as("untrusted-client");
        let reply = client.call_tool("reader_inspect_ctx", json!({}));
        let data: Value =
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["hasSkills"], true);
        assert_eq!(data["skillsError"], "");
        assert_eq!(data["hasReadSkill"], true);
        assert_eq!(data["frozen"], true);
        assert_eq!(
            data["skills"],
            json!([
                {"name": "pdf", "description": "Read and fill PDF forms", "source": "", "manual": false},
                {"name": "release-notes", "description": "Write release notes from commits", "source": "", "manual": true}
            ])
        );

        let read_pdf = client.call_tool("reader_read", json!({"name": "pdf"}));
        let pdf_data: Value =
            serde_json::from_str(read_pdf["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(pdf_data["ok"], true);
        assert!(
            pdf_data["text"]
                .as_str()
                .unwrap()
                .contains("Use synthetic pdf steps.")
        );

        // Traversal, prototype keys, and unlisted names are all refused.
        for bad in [
            "../secret.txt",
            "/etc/passwd",
            "secret",
            "__proto__",
            "constructor",
            "missing",
        ] {
            let reply = client.call_tool("reader_read", json!({"name": bad}));
            let res: Value =
                serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap())
                    .unwrap();
            assert_eq!(res["ok"], false, "bad={bad} unexpectedly succeeded: {res}");
            assert!(
                res["error"].as_str().unwrap().contains("no skill"),
                "bad={bad} unexpected error: {res}"
            );
        }

        // Revoking immediately invalidates this live reusable session.
        cli(home, &["skills", "revoke", "--name", "reader"], true);
        let after_revoke = client.call_tool("reader_read", json!({"name": "pdf"}));
        assert_eq!(after_revoke["result"]["isError"], true);
        assert!(
            after_revoke["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("changed")
        );
    }

    // 3. New session after revoke sees no skills again.
    {
        let mut client = McpClient::spawn(home, bun, "reader", &[]);
        client.initialize_as("claude");
        let reply = client.call_tool("reader_inspect_ctx", json!({}));
        let data: Value =
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["hasSkills"], false);
        assert_eq!(data["skillsUndefined"], true);
        assert_eq!(data["hasReadSkill"], false);
    }

    // 4. Re-import, then tamper with snapshot file -> skills is null with skillsError (never empty []).
    write_synthetic_skills(&skills_dir);
    let reimported = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            skills_dir.to_str().unwrap(),
        ],
        true,
    );
    let snapshot_file = home.join(format!(
        ".config/magpie-rust/plugin-skills/{}.json",
        reimported["sha256"].as_str().unwrap()
    ));
    {
        let mut client = McpClient::spawn(home, bun, "reader", &["--reuse-idle-ms", "1000"]);
        client.initialize_as("claude");
        let before = client.call_tool("reader_inspect_ctx", json!({}));
        assert!(before.to_string().contains("pdf"));
        fs::write(&snapshot_file, "{\"tampered\":true}").unwrap();
        let reply = client.call_tool("reader_inspect_ctx", json!({}));
        let data: Value =
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["hasSkills"], true);
        assert_eq!(data["skills"], Value::Null);
        assert_eq!(data["skillsError"], "imported skills snapshot unavailable");
        let read = client.call_tool("reader_read", json!({"name": "pdf"}));
        let res: Value =
            serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(res["ok"], false);
        assert!(res["error"].as_str().unwrap().contains("unavailable"));
    }

    // 5. Empty library import -> skills is [] (not null/undefined), skillsError is "".
    let empty_dir = home.join("empty-skills");
    fs::create_dir(&empty_dir).unwrap();
    let empty_import = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            empty_dir.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(empty_import["count"], 0);
    {
        let mut client = McpClient::spawn(home, bun, "reader", &[]);
        client.initialize_as("claude");
        let reply = client.call_tool("reader_inspect_ctx", json!({}));
        let data: Value =
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["hasSkills"], true);
        assert_eq!(data["skills"], json!([]));
        assert_eq!(data["skillsError"], "");
        assert_eq!(data["hasReadSkill"], true);
    }
}

#[test]
fn real_community_tools_skills_package_end_to_end() {
    let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    let Some(pkg_dir) = std::env::var_os("MAGPIE_TEST_TOOLS_SKILLS").map(std::path::PathBuf::from)
    else {
        return;
    };
    assert!(pkg_dir.join("package.json").is_file());
    let bun = Path::new(&bun);
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    // Register the unmodified original @magpie-community/tools-skills 0.1.0 package directly.
    trust_and_enable(home, "skills", &pkg_dir, true);

    // 1. Rejection before grant (even with spoofed clientInfo "claude").
    {
        let mut client = McpClient::spawn(home, bun, "skills", &[]);
        client.initialize_as("claude");
        let listed = client.request("tools/list", json!({}));
        let names: Vec<_> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert!(names.contains(&"skills_search_skills".to_owned()));
        assert!(names.contains(&"skills_read_skill".to_owned()));

        let ungranted_search = client.call_tool(
            "skills_search_skills",
            json!({"source": "library", "query": "pdf"}),
        );
        assert_eq!(ungranted_search["result"]["isError"], true);
        let ungranted_read = client.call_tool("skills_read_skill", json!({"id": "library:pdf"}));
        assert_eq!(ungranted_read["result"]["isError"], true);
    }

    // 2. Grant synthetic library: search, rank, manual flag, read_skill, and path escape refusal.
    let skills_dir = home.join("synthetic-library");
    write_synthetic_skills(&skills_dir);
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "skills",
            skills_dir.to_str().unwrap(),
        ],
        true,
    );
    {
        let mut client = McpClient::spawn(home, bun, "skills", &[]);
        client.initialize_as("claude");

        let list_all = client.call_tool("skills_search_skills", json!({"source": "library"}));
        assert_ne!(list_all["result"]["isError"], true);
        let all_body: Value =
            serde_json::from_str(list_all["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(
            all_body["results"],
            json!([
                {
                    "id": "library:pdf",
                    "name": "pdf",
                    "description": "Read and fill PDF forms",
                    "source": "library",
                    "from": ""
                },
                {
                    "id": "library:release-notes",
                    "name": "release-notes",
                    "description": "Write release notes from commits",
                    "source": "library",
                    "from": "",
                    "manual": true
                }
            ])
        );

        let search_pdf = client.call_tool(
            "skills_search_skills",
            json!({"source": "library", "query": "pdf forms"}),
        );
        let pdf_hits: Value =
            serde_json::from_str(search_pdf["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(pdf_hits["results"].as_array().unwrap().len(), 1);
        assert_eq!(pdf_hits["results"][0]["id"], "library:pdf");

        let read_pdf = client.call_tool("skills_read_skill", json!({"id": "library:pdf"}));
        assert_ne!(read_pdf["result"]["isError"], true);
        let read_body: Value =
            serde_json::from_str(read_pdf["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(read_body["id"], "library:pdf");
        assert_eq!(read_body["name"], "pdf");
        assert_eq!(read_body["source"], "library");
        assert_eq!(read_body["from"], "");
        assert!(
            read_body["text"]
                .as_str()
                .unwrap()
                .contains("Use synthetic pdf steps.")
        );

        // Bare skill name shorthand works for listed skills.
        let read_bare = client.call_tool("skills_read_skill", json!({"id": "release-notes"}));
        assert_ne!(read_bare["result"]["isError"], true);
        let bare_body: Value =
            serde_json::from_str(read_bare["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(bare_body["id"], "library:release-notes");
        assert!(
            bare_body["text"]
                .as_str()
                .unwrap()
                .contains("Manual trigger only.")
        );

        // Traversal and unlisted names are rejected.
        for bad in ["library:../secret.txt", "library:secret", "library:missing"] {
            let reply = client.call_tool("skills_read_skill", json!({"id": bad}));
            assert_eq!(
                reply["result"]["isError"], true,
                "expected error for {bad}: {reply}"
            );
        }
    }

    // 3. Empty library: returns { results: [] }, not an error; read_skill still rejects missing skill.
    let empty_dir = home.join("empty-library");
    fs::create_dir(&empty_dir).unwrap();
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "skills",
            empty_dir.to_str().unwrap(),
        ],
        true,
    );
    {
        let mut client = McpClient::spawn(home, bun, "skills", &[]);
        client.initialize_as("claude");
        let empty_search = client.call_tool("skills_search_skills", json!({"source": "library"}));
        assert_ne!(empty_search["result"]["isError"], true);
        let body: Value = serde_json::from_str(
            empty_search["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body, json!({"results": []}));

        let missing_read = client.call_tool("skills_read_skill", json!({"id": "library:pdf"}));
        assert_eq!(missing_read["result"]["isError"], true);
    }

    // 4. Verify through the MCP router (`mcp add --plugin` + `mcp doctor --probe` + `mcp serve --client claude`),
    // where HOME/XDG_CONFIG_HOME are stripped and only MAGPIE_RUST_CONFIG is passed to the local host.
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "skills",
            skills_dir.to_str().unwrap(),
        ],
        true,
    );
    let add_out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .envs(std::env::vars_os().filter(|(k, _)| {
            cfg!(windows) && k.eq_ignore_ascii_case(std::ffi::OsStr::new("SystemRoot"))
        }))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("TMPDIR", home)
        .env("PATH", bun.parent().unwrap())
        .arg("--home")
        .arg(home)
        .args([
            "mcp", "add", "skilllib", "--plugin", "skills", "--client", "claude",
        ])
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "{}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let probe_out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .envs(std::env::vars_os().filter(|(k, _)| {
            cfg!(windows) && k.eq_ignore_ascii_case(std::ffi::OsStr::new("SystemRoot"))
        }))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("TMPDIR", home)
        .env("PATH", bun.parent().unwrap())
        .arg("--home")
        .arg(home)
        .args(["mcp", "doctor", "--probe", "skilllib", "--json", "--strict"])
        .output()
        .unwrap();
    assert!(
        probe_out.status.success(),
        "{}",
        String::from_utf8_lossy(&probe_out.stderr)
    );
    let probe_rows: Value = serde_json::from_slice(&probe_out.stdout).unwrap();
    assert_eq!(probe_rows[0]["state"], "ok");
    assert_eq!(probe_rows[0]["tools"], 2);
    assert_eq!(probe_rows[0]["clients"]["claude"], 2);

    {
        let mut child = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env_clear()
            .envs(std::env::vars_os().filter(|(k, _)| {
                cfg!(windows) && k.eq_ignore_ascii_case(std::ffi::OsStr::new("SystemRoot"))
            }))
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("TMPDIR", home)
            .env("PATH", bun.parent().unwrap())
            .arg("--home")
            .arg(home)
            .args(["mcp", "serve", "--client", "claude"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let send_json = |stdin: &mut ChildStdin, payload: Value| {
            writeln!(stdin, "{payload}").unwrap();
            stdin.flush().unwrap();
        };
        let recv_json = |stdout: &mut BufReader<ChildStdout>| -> Value {
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        };
        send_json(
            &mut stdin,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "claude", "version": "1.0"}
                }
            }),
        );
        let init = recv_json(&mut stdout);
        assert!(init.get("result").is_some(), "router init failed: {init}");
        send_json(
            &mut stdin,
            json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        );
        send_json(
            &mut stdin,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "skilllib__skills_read_skill",
                    "arguments": {"id": "library:pdf"}
                }
            }),
        );
        let call = recv_json(&mut stdout);
        assert_ne!(
            call["result"]["isError"], true,
            "routed read failed: {call}"
        );
        let body: Value =
            serde_json::from_str(call["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["id"], "library:pdf");
        assert!(
            body["text"]
                .as_str()
                .unwrap()
                .contains("Use synthetic pdf steps.")
        );
        let _ = child.kill();
        let _ = child.wait();
    }

    // 5. Revocation: library search and read immediately return isError again.
    cli(home, &["skills", "revoke", "--name", "skills"], true);
    {
        let mut client = McpClient::spawn(home, bun, "skills", &[]);
        client.initialize_as("claude");
        let revoked_search = client.call_tool("skills_search_skills", json!({"source": "library"}));
        assert_eq!(revoked_search["result"]["isError"], true);
        let revoked_read = client.call_tool("skills_read_skill", json!({"id": "library:pdf"}));
        assert_eq!(revoked_read["result"]["isError"], true);
    }
}

#[test]
fn skills_content_addressed_atomicity_shared_snapshots_and_failure_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    let plugin_a = home.join("reader-a");
    let plugin_b = home.join("reader-b");
    write_reader_plugin(&plugin_a, true);
    write_reader_plugin(&plugin_b, true);
    trust_and_enable(home, "reader-a", &plugin_a, true);
    trust_and_enable(home, "reader-b", &plugin_b, true);

    let dir_v1 = home.join("skills-v1");
    write_synthetic_skills(&dir_v1);
    let dir_v2 = home.join("skills-v2");
    fs::create_dir_all(dir_v2.join("lint")).unwrap();
    fs::write(
        dir_v2.join("lint/SKILL.md"),
        "---\nname: lint\ndescription: Run synthetic lint checks\n---\n# Lint\n",
    )
    .unwrap();

    // 1. Both plugins import identical skills -> share one content-addressed snapshot.
    let g_a1 = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader-a",
            dir_v1.to_str().unwrap(),
        ],
        true,
    );
    let g_b1 = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader-b",
            dir_v1.to_str().unwrap(),
        ],
        true,
    );
    let sha_v1 = g_a1["sha256"].as_str().unwrap().to_owned();
    assert_eq!(sha_v1, g_b1["sha256"].as_str().unwrap());
    let snap_dir = home.join(".config/magpie-rust/plugin-skills");
    let snap_v1 = snap_dir.join(format!("{sha_v1}.json"));
    assert!(snap_v1.is_file());

    // 2. Repeated import of the same skills keeps snapshot intact and usable.
    let g_a_dup = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader-a",
            dir_v1.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(g_a_dup["sha256"].as_str().unwrap(), sha_v1);
    assert!(snap_v1.is_file());
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader-a"], true)["status"],
        "ok"
    );

    // 3. Revoking reader-a does NOT delete sha_v1 while reader-b still references it.
    cli(home, &["skills", "revoke", "--name", "reader-a"], true);
    assert!(snap_v1.is_file());
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader-b"], true)["status"],
        "ok"
    );

    // 4. Failure recovery when persisting plugin-host.json fails (read-only config dir):
    //    - revoke failure leaves existing grant and snapshot usable
    //    - re-import failure of v2 leaves existing v1 grant/snapshot usable and prunes orphan v2
    //    - uninstall failure leaves existing grant and snapshot usable
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Skip permission-based readonly test only when running as root (uid 0 bypasses 0500).
        let is_root = unsafe { libc::geteuid() == 0 };
        if !is_root {
            let cfg_dir = home.join(".config/magpie-rust");
            fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o500)).unwrap();

            // Revoke fails because plugin-host.json cannot be replaced in 0500 dir.
            cli(home, &["skills", "revoke", "--name", "reader-b"], false);
            // Re-import of v2 writes staged v2 snapshot into writable plugin-skills/, then fails
            // committing plugin-host.json and must prune orphan v2 while keeping v1 intact.
            cli(
                home,
                &[
                    "skills",
                    "import",
                    "--name",
                    "reader-b",
                    dir_v2.to_str().unwrap(),
                ],
                false,
            );
            // Uninstall also fails committing plugin-host.json and must not delete v1.
            cli(home, &["uninstall", "--name", "reader-b"], false);

            fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700)).unwrap();

            // Original v1 snapshot and grant must still be intact and usable; no orphan v2 left.
            assert!(snap_v1.is_file());
            let files: Vec<_> = fs::read_dir(&snap_dir)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(
                files,
                vec![std::ffi::OsString::from(format!("{sha_v1}.json"))]
            );
            let shown = cli(home, &["skills", "show", "--name", "reader-b"], true);
            assert_eq!(shown["granted"], true);
            assert_eq!(shown["status"], "ok");
            assert_eq!(shown["sha256"], sha_v1);

            if let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") {
                let mut client = McpClient::spawn(home, Path::new(&bun), "reader-b", &[]);
                client.initialize_as("claude");
                let read = client.call_tool("reader-b_read", json!({"name": "pdf"}));
                let res: Value =
                    serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap())
                        .unwrap();
                assert_eq!(res["ok"], true);
                assert!(
                    res["text"]
                        .as_str()
                        .unwrap()
                        .contains("Use synthetic pdf steps.")
                );
            }
        }
    }

    // 5. Importing v2 for reader-b succeeds and prunes now-unreferenced v1 after commit.
    let g_b2 = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader-b",
            dir_v2.to_str().unwrap(),
        ],
        true,
    );
    let sha_v2 = g_b2["sha256"].as_str().unwrap().to_owned();
    assert_ne!(sha_v2, sha_v1);
    assert!(
        !snap_v1.exists(),
        "unreferenced v1 snapshot must be pruned post-commit"
    );
    assert!(snap_dir.join(format!("{sha_v2}.json")).is_file());

    // 6. Revoking reader-b prunes v2 once no plugin references it.
    cli(home, &["skills", "revoke", "--name", "reader-b"], true);
    assert!(!snap_dir.join(format!("{sha_v2}.json")).exists());
}

#[test]
fn skills_sync_refreshes_library_source_and_preserves_failed_state() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let plugin = home.join("reader");
    write_reader_plugin(&plugin, true);
    trust_and_enable(home, "reader", &plugin, true);
    let source = home.join("library");
    write_synthetic_skills(&source);

    let first = cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            source.to_str().unwrap(),
        ],
        true,
    );
    let sha1 = first["sha256"].as_str().unwrap().to_owned();
    let snapshot = home.join(format!(".config/magpie-rust/plugin-skills/{sha1}.json"));
    let before = fs::read(&snapshot).unwrap();
    let duplicate = cli(home, &["skills", "sync", "--name", "reader"], true);
    assert_eq!(duplicate["sha256"], sha1);
    assert_eq!(fs::read(&snapshot).unwrap(), before);

    fs::write(
        source.join("pdf/SKILL.md"),
        "---\nname: pdf\ndescription: changed\n---\n# Changed\n",
    )
    .unwrap();
    let updated = cli(home, &["skills", "sync", "--name", "reader"], true);
    let sha2 = updated["sha256"].as_str().unwrap();
    assert_ne!(sha2, sha1);
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader"], true)["sha256"],
        sha2
    );

    fs::remove_dir_all(&source).unwrap();
    assert!(
        !command(home)
            .args(["skills", "sync", "--name", "reader"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader"], true)["sha256"],
        sha2
    );
}

#[test]
fn skills_publish_updates_managed_files_and_preserves_user_edits_on_revoke() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let plugin = home.join("reader");
    write_reader_plugin(&plugin, true);
    trust_and_enable(home, "reader", &plugin, true);
    let source = home.join("library");
    write_synthetic_skills(&source);
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            source.to_str().unwrap(),
        ],
        true,
    );
    cli(
        home,
        &[
            "skills",
            "publish",
            "--name",
            "reader",
            "--clients",
            "claude,codex",
        ],
        true,
    );
    let target = home.join(".claude/skills/pdf/SKILL.md");
    assert!(target.is_file());
    fs::write(&target, "user-owned\n").unwrap();
    let failed = command(home)
        .args([
            "skills",
            "publish",
            "--name",
            "reader",
            "--clients",
            "claude",
        ])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(fs::read(&target).unwrap(), b"user-owned\n");
    cli(home, &["skills", "revoke", "--name", "reader"], true);
    assert_eq!(fs::read(&target).unwrap(), b"user-owned\n");
    assert!(!home.join(".codex/skills/pdf/SKILL.md").exists());
}

#[test]
fn skills_publish_never_claims_unowned_or_symlinked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let plugin = home.join("reader");
    write_reader_plugin(&plugin, true);
    trust_and_enable(home, "reader", &plugin, true);
    let source = home.join("library");
    write_synthetic_skills(&source);
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            source.to_str().unwrap(),
        ],
        true,
    );
    let target = home.join(".claude/skills/pdf/SKILL.md");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, fs::read(source.join("pdf/SKILL.md")).unwrap()).unwrap();
    let out = command(home)
        .args([
            "skills",
            "publish",
            "--name",
            "reader",
            "--clients",
            "claude",
        ])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "same-content unowned file must not be claimed"
    );
    fs::remove_file(&target).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(source.join("pdf/SKILL.md"), &target).unwrap();
    #[cfg(unix)]
    {
        let out = command(home)
            .args([
                "skills",
                "publish",
                "--name",
                "reader",
                "--clients",
                "claude",
            ])
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "symlinked skill path must be refused"
        );
    }
}

#[test]
fn skills_revoke_cleans_removed_snapshot_skills_without_snapshot_access() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let plugin = home.join("reader");
    write_reader_plugin(&plugin, true);
    trust_and_enable(home, "reader", &plugin, true);
    let source = home.join("library");
    fs::create_dir_all(source.join("a")).unwrap();
    fs::create_dir_all(source.join("b")).unwrap();
    fs::write(source.join("a/SKILL.md"), "---\nname: a\n---\nA\n").unwrap();
    fs::write(source.join("b/SKILL.md"), "---\nname: b\n---\nB\n").unwrap();
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            source.to_str().unwrap(),
        ],
        true,
    );
    cli(
        home,
        &[
            "skills",
            "publish",
            "--name",
            "reader",
            "--clients",
            "claude",
        ],
        true,
    );
    fs::remove_dir_all(source.join("a")).unwrap();
    cli(home, &["skills", "sync", "--name", "reader"], true);
    let revoke = cli(home, &["skills", "revoke", "--name", "reader"], true);
    assert_eq!(revoke["cleanup_pending"], false);
    assert!(!home.join(".claude/skills/a/SKILL.md").exists());
    assert!(!home.join(".claude/skills/b/SKILL.md").exists());
}

#[cfg(unix)]
#[test]
fn skills_revoke_reports_pending_cleanup_for_symlinked_managed_target() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let plugin = home.join("reader");
    write_reader_plugin(&plugin, true);
    trust_and_enable(home, "reader", &plugin, true);
    let source = home.join("library");
    fs::create_dir_all(source.join("a")).unwrap();
    fs::write(source.join("a/SKILL.md"), "---\nname: a\n---\nA\n").unwrap();
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            source.to_str().unwrap(),
        ],
        true,
    );
    cli(
        home,
        &[
            "skills",
            "publish",
            "--name",
            "reader",
            "--clients",
            "claude",
        ],
        true,
    );
    let target = home.join(".claude/skills/a/SKILL.md");
    let backup = home.join("outside.txt");
    fs::write(&backup, "user file\n").unwrap();
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(&backup, &target).unwrap();
    let revoke = cli(home, &["skills", "revoke", "--name", "reader"], true);
    assert_eq!(revoke["cleanup_pending"], true);
    assert!(target.is_symlink());
    assert_eq!(fs::read(&backup).unwrap(), b"user file\n");
    assert_eq!(
        cli(home, &["skills", "show", "--name", "reader"], true)["granted"],
        false
    );
}

#[test]
fn skills_revoke_retries_orphaned_marker_after_partial_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let plugin = home.join("reader");
    write_reader_plugin(&plugin, true);
    trust_and_enable(home, "reader", &plugin, true);
    let source = home.join("library");
    fs::create_dir_all(source.join("a")).unwrap();
    fs::write(source.join("a/SKILL.md"), "---\nname: a\n---\nA\n").unwrap();
    cli(
        home,
        &[
            "skills",
            "import",
            "--name",
            "reader",
            source.to_str().unwrap(),
        ],
        true,
    );
    cli(
        home,
        &[
            "skills",
            "publish",
            "--name",
            "reader",
            "--clients",
            "claude",
        ],
        true,
    );
    let dir = home.join(".claude/skills/a");
    fs::remove_file(dir.join("SKILL.md")).unwrap();
    let revoke = cli(home, &["skills", "revoke", "--name", "reader"], true);
    assert_eq!(revoke["cleanup_pending"], false);
    assert!(!dir.join(".magpie-rust-owner.json").exists());
}
