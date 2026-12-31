//! Explicitly migrate the existing, instance-owned client bindings to a new listener.
use super::*;
use std::collections::BTreeMap;

struct Plan {
    file: File,
    bytes: Vec<u8>,
    marker: Vec<u8>,
}

struct WorkbuddyPlan {
    path: PathBuf,
    before: Vec<u8>,
    bytes: Vec<u8>,
    state_path: PathBuf,
    state_before: Vec<u8>,
    state_bytes: Vec<u8>,
}

pub(crate) fn run(home: Option<PathBuf>, args: Rewire) -> Result<(), String> {
    if [args.from, args.to]
        .iter()
        .any(|addr| !addr.ip().is_loopback() || addr.port() == 0)
        || args.from == args.to
    {
        return Err("rewire requires two different fixed loopback addresses".into());
    }
    let owner = registry_owner().ok_or("cannot identify the gateway registry")?;
    let data = crate::registry::with_client_routes(args.dry_run, |routes| {
        migrate(home, &args, &owner, routes)
    })?;
    if args.json {
        println!("{data}");
    } else {
        if args.dry_run {
            println!("Preview only. No files changed.");
        }
        let verb = if args.dry_run { "Would move" } else { "Moved" };
        for name in data["clients"].as_array().into_iter().flatten() {
            println!(
                "  {verb} {}: {} -> {}",
                name.as_str().unwrap_or_default(),
                args.from,
                args.to
            );
        }
        if data["clients"].as_array().is_some_and(Vec::is_empty) {
            println!("No matching client bindings.");
        }
        for name in data["skipped"].as_array().into_iter().flatten() {
            println!(
                "  Skipped {} (different address or registry)",
                name.as_str().unwrap_or_default()
            );
        }
    }
    Ok(())
}

fn has_binding(name: &str, path: &Path) -> bool {
    has_magpie_sidecars(path)
        || (name == "codex" && has_magpie_sidecars(&path.with_file_name("magpie-rust.config.toml")))
}

fn migrate(
    home: Option<PathBuf>,
    args: &Rewire,
    owner: &str,
    routes: &BTreeMap<String, String>,
) -> Result<Value, String> {
    let (_, files, _) = client_files(home.clone(), Some(args.to))?;
    let mut locks = if args.dry_run {
        Vec::new()
    } else {
        // Lock the same logical client paths as a normal binding, before loading
        // markers or planning changes. Registry lock is already held.
        lock_wire_targets(
            home.as_deref(),
            files.iter().map(|(name, path)| (*name, path)),
        )?
    };
    let mut plans = Vec::new();
    let mut workbuddy = Vec::new();
    let mut skipped = Vec::new();
    let workbuddy_home = home
        .clone()
        .or_else(std::env::home_dir)
        .ok_or("set --home")?;
    for (id, ai) in [("workbuddy", false), ("workbuddy-ai", true)] {
        match crate::plugin::agent::catalog_agents::rewire_workbuddy(
            &workbuddy_home,
            ai,
            args.from,
            args.to,
            args.adopt_legacy,
        ) {
            Ok(Some((path, before, bytes, state_before, state_bytes))) => {
                workbuddy.push(WorkbuddyPlan {
                    state_path: workbuddy_home.join(format!(".magpie-rust-{id}.restore.json")),
                    path,
                    before,
                    bytes,
                    state_before,
                    state_bytes,
                })
            }
            Ok(None) => (),
            Err(e) => return Err(format!("{id}: {e}; nothing was moved")),
        }
    }
    if !args.dry_run {
        locks.extend(lock_wire_targets(
            Some(&workbuddy_home),
            workbuddy.iter().map(|p| ("workbuddy", &p.path)),
        )?);
    }
    for (name, path) in files {
        if !has_binding(name, &path) {
            continue;
        }
        if name == "codex"
            && has_magpie_sidecars(&path)
            && has_magpie_sidecars(&path.with_file_name("magpie-rust.config.toml"))
        {
            return Err("Codex has two managed configurations; nothing was moved".into());
        }
        let file = File::load_with_migration(name, path, false)
            .map_err(|_| format!("{name}: cannot read the binding; nothing was moved"))?;
        match plan(file, args, owner, routes)
            .map_err(|e| format!("{name}: {e}; nothing was moved"))?
        {
            Some(plan) => plans.push(plan),
            None => skipped.push(name),
        }
    }
    // Gemini's settings and endpoint .env are one binding. Moving only one
    // half would leave its restore records inconsistent.
    let gemini_count = plans
        .iter()
        .filter(|p| agent_of(p.file.name) == "gemini")
        .count();
    if gemini_count == 1 {
        return Err(
            "Gemini's two managed files do not match the same old binding; nothing was moved"
                .into(),
        );
    }
    if gemini_count == 2 {
        let mut pair = plans.iter().filter(|p| agent_of(p.file.name) == "gemini");
        let route = |p: &Plan| p.file.meta.as_ref().and_then(|m| m.get("route")).cloned();
        if route(pair.next().unwrap()) != route(pair.next().unwrap()) {
            return Err("Gemini's two route records disagree; nothing was moved".into());
        }
    }
    // Distinct logical clients must not resolve to the same physical file.
    let mut destinations = std::collections::BTreeSet::new();
    for plan in &plans {
        if !destinations.insert(normalize_for_lock(&plan.file.write_path)) {
            return Err("client bindings share a configuration file; nothing was moved".into());
        }
    }
    let names: Vec<_> = plans.iter().map(|p| p.file.name).collect();
    if !args.dry_run {
        for p in &workbuddy {
            crate::paths::preflight_dir_writable(p.path.parent().unwrap_or(Path::new(".")))
                .map_err(|e| format!("{}: {e}; nothing was moved", p.path.display()))?;
            crate::paths::preflight_dir_writable(p.state_path.parent().unwrap_or(Path::new(".")))
                .map_err(|e| format!("{}: {e}; nothing was moved", p.state_path.display()))?;
            if p.path.exists()
                && std::fs::metadata(&p.path)
                    .map_err(|e| e.to_string())?
                    .permissions()
                    .readonly()
            {
                return Err(format!(
                    "{}: configuration is read-only; nothing was moved",
                    p.path.display()
                ));
            }
        }
        for plan in &plans {
            plan.file
                .ensure_writable()
                .and_then(|_| crate::paths::ensure_writable(&plan.file.marker))
                .and_then(|_| plan.file.preflight_write_dirs())
                .map_err(|e| format!("{}: {e}; nothing was moved", plan.file.name))?;
        }
        let mut tx = ClientWireTransaction {
            _locks: locks,
            snapshots: Vec::with_capacity(plans.len()),
            notices: Vec::new(),
            committed: false,
        };
        for p in &workbuddy {
            if let Err(e) = (|| -> io::Result<()> {
                crate::paths::write_atomic(&p.path, &p.bytes, false, None)?;
                crate::paths::write_atomic(&p.state_path, &p.state_bytes, false, Some(0o600))
            })() {
                for old in workbuddy.iter().rev() {
                    let _ = crate::paths::write_atomic(&old.path, &old.before, false, None);
                    let _ = crate::paths::write_atomic(
                        &old.state_path,
                        &old.state_before,
                        false,
                        Some(0o600),
                    );
                }
                return Err(format!("workbuddy: {e}; nothing was moved"));
            }
        }
        for plan in &plans {
            // Verify before taking a rollback snapshot, so an externally edited
            // file that fails verification is not overwritten by rollback.
            if let Err(e) = plan.file.verify_unchanged().and_then(|_| {
                if read(&plan.file.marker)? != plan.file.meta_raw
                    || read(&plan.file.backup)? != plan.file.saved
                {
                    return Err(io::Error::other("binding sidecars changed"));
                }
                Ok(())
            }) {
                for old in workbuddy.iter().rev() {
                    let _ = crate::paths::write_atomic(&old.path, &old.before, false, None);
                    let _ = crate::paths::write_atomic(
                        &old.state_path,
                        &old.state_before,
                        false,
                        Some(0o600),
                    );
                }
                return Err(format!("{}: {e}; nothing was moved", plan.file.name));
            }
            if let Err(e) = tx.apply_file(&plan.file, || {
                if plan.file.before.as_deref() != Some(plan.bytes.as_slice()) {
                    write_with_mode(
                        &plan.file.write_path,
                        &plan.bytes,
                        false,
                        plan.file.before_mode,
                    )?;
                }
                write_with_mode(
                    &plan.file.marker,
                    &plan.marker,
                    false,
                    plan.file.marker_mode,
                )
            }) {
                for old in workbuddy.iter().rev() {
                    let _ = crate::paths::write_atomic(&old.path, &old.before, false, None);
                    let _ = crate::paths::write_atomic(
                        &old.state_path,
                        &old.state_before,
                        false,
                        Some(0o600),
                    );
                }
                return Err(format!("{e}; nothing was moved"));
            }
        }
        tx.commit();
    }
    Ok(
        json!({"dry_run": args.dry_run, "from": args.from, "to": args.to, "clients": names.into_iter().chain(workbuddy.iter().map(|p| if p.state_path.file_name().and_then(|n| n.to_str()).unwrap_or("").contains("ai") { "workbuddy-ai" } else { "workbuddy" })).collect::<Vec<_>>(), "skipped": skipped}),
    )
}

fn plan(
    file: File,
    args: &Rewire,
    owner: &str,
    routes: &BTreeMap<String, String>,
) -> Result<Option<Plan>, String> {
    let meta = file.meta.as_ref().ok_or("binding marker is missing")?;
    if meta["managed"] != "magpie-rust" {
        return Err("unrecognized binding marker".into());
    }
    let listen: SocketAddr = meta["listen"]
        .as_str()
        .ok_or("invalid recorded listen address")?
        .parse()
        .map_err(|_| "invalid recorded listen address")?;
    if listen != args.from {
        return Ok(None);
    }
    if let Some(Value::String(marker_owner)) = meta.get("registry_owner")
        && marker_owner != owner
    {
        return Ok(None);
    }
    let recorded = recorded_route(Some(meta))?;
    match meta.get("registry_owner") {
        Some(value) if value.as_str() == Some(owner) => (),
        Some(_) => return Err("invalid binding registry owner".into()),
        None if args.adopt_legacy && recorded.is_some() => (),
        None => return Err("binding has no registry owner; verify it belongs to this registry and use --adopt-legacy, or bind it again".into()),
    }
    let target = match meta.get("target") {
        None => None,
        Some(Value::String(t)) if t == "passthrough" => None,
        Some(Value::String(t)) if !t.is_empty() => Some(t.as_str()),
        _ => return Err("invalid recorded target".into()),
    };
    if let Some((_, wrote)) = &recorded {
        if routes.get(agent_of(file.name)) != Some(wrote) || target.is_some_and(|t| t != wrote) {
            return Err("gateway route changed since connect".into());
        }
    } else if meta.get("target").is_some() {
        return Err("binding has no verified route history".into());
    }
    file.check_codex_profile().map_err(|e| e.to_string())?;
    let existed = meta["existed"]
        .as_bool()
        .ok_or("invalid recorded original state")?;
    let saved = file.saved.as_deref().ok_or("binding backup is missing")?;
    if digest(saved) != meta["original"] || (!existed && !saved.is_empty()) {
        return Err("binding backup changed".into());
    }
    let original = existed.then_some(saved);
    let current = file
        .before
        .as_deref()
        .ok_or("bound configuration is missing")?;
    // Verify the old endpoint and model from the original backup, rather
    // than trusting an address or a target written into a marker alone.
    let mut installed =
        patch(file.name, original, args.from, target).map_err(|_| "cannot reconstruct binding")?;
    let legacy = digest(&installed) != meta["installed"];
    if legacy {
        installed = serialized_patch(file.name, original, args.from, target)
            .map_err(|_| "cannot reconstruct binding")?;
    }
    if digest(&installed) != meta["installed"] {
        return Err("recorded binding cannot be verified".into());
    }
    // Use the same representation that produced the verified previous binding.
    let next =
        (if legacy { serialized_patch } else { patch })(file.name, original, args.to, target)
            .map_err(|_| "cannot reconstruct binding at the new address")?;
    let bytes = if current == installed {
        next.clone()
    } else {
        // Existing restore logic distinguishes unrelated edits from managed
        // conflicts. The endpoint-only helpers preserve the edited document.
        file.drift_restore()?;
        match file.name {
            "claude" | "opencode" | "gemini" => {
                json_restore::rewire_settings(file.name, target, &installed, &next, current)?
            }
            "codex" => codex_restore::rewire(target.is_some(), &installed, &next, current)?,
            "gemini-env" => gemini_env::rewire(&installed, &next, current)?,
            _ => return Err("client configuration changed since connect".into()),
        }
    };
    let mut updated = meta.clone();
    updated["listen"] = json!(args.to);
    updated["installed"] = json!(digest(&next));
    updated["registry_owner"] = json!(owner);
    let marker = serde_json::to_vec(&updated).map_err(|_| "cannot update binding marker")?;
    Ok(Some(Plan {
        file,
        bytes,
        marker,
    }))
}
