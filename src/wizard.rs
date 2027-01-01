//! Interactive and non-interactive (`--yes`) first-run onboarding wizard: `magpie-rust setup`.

use std::{
    env,
    io::{self, BufRead, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use clap::Args;
use reqwest::Url;
use serde_json::{Value, json};

use crate::{
    Command, background, clients,
    registry::{
        self, AuthMode, Group, GroupStrategy, GroupTarget, PRESETS, PresetSpec, Protocol, Provider,
        normalize_upstream_url, preset_spec, validate_agent, validate_name,
    },
    setup,
};

const KNOWN_KEY_ENVS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "DEEPSEEK_API_KEY",
    "GEMINI_API_KEY",
    "OPENROUTER_API_KEY",
    "MOONSHOT_API_KEY",
    "ZHIPU_API_KEY",
    "MINIMAX_API_KEY",
    "DASHSCOPE_API_KEY",
    "SILICONFLOW_API_KEY",
    "ARK_API_KEY",
    "LUMINA_KEY",
];

#[derive(Args)]
pub struct SetupArgs {
    /// Non-interactive mode for scripts and CI (uses flags and sensible defaults).
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Provider name (presets: anthropic, openai, deepseek, gemini, openrouter, kimi, glm, minimax, qwen, siliconflow, volcengine, ollama; or custom).
    #[arg(long)]
    pub provider: Option<String>,
    /// Upstream API protocol (defaults from preset, or openai for custom providers).
    #[arg(long, value_enum)]
    pub protocol: Option<Protocol>,
    /// Upstream base URL (trailing /v1 is stripped automatically; required for custom providers).
    #[arg(long, value_parser = normalize_upstream_url)]
    pub base_url: Option<Url>,
    /// Environment variable containing the provider API key (preferred over --api-key).
    #[arg(long)]
    pub api_key_env: Option<String>,
    /// Literal API key (or `env:VAR` / `$VAR`). Never printed to stdout or logs.
    #[arg(long)]
    pub api_key: Option<String>,
    /// Model ID to route to on the chosen provider.
    #[arg(long)]
    pub model: Option<String>,
    /// Agent(s) to wire (`claude`, `codex`, `opencode`, `gemini`, `all`, or `none`). Comma-separated.
    #[arg(long, value_delimiter = ',')]
    pub agent: Vec<String>,
    /// Create a routing group `group/<name>` instead of binding a direct model.
    #[arg(long)]
    pub group: Option<String>,
    /// Additional `provider/model` targets for `--group` (comma-separated).
    #[arg(long, value_delimiter = ',')]
    pub group_models: Vec<String>,
    /// Routing strategy for `--group` (`failover`, `round-robin`, or `usage`).
    #[arg(long, value_enum)]
    pub strategy: Option<GroupStrategy>,
    /// Gateway listen address (default 127.0.0.1:8787).
    #[arg(long)]
    pub listen: Option<SocketAddr>,
    /// Save gateway route bindings only without modifying agent config files.
    #[arg(long)]
    pub no_wire: bool,
    /// Do not start the background gateway automatically.
    #[arg(long)]
    pub no_up: bool,
    /// Skip sending the short smoke-test request after starting the gateway.
    #[arg(long)]
    pub skip_test: bool,
}

fn find_preset(name: &str) -> Option<&'static PresetSpec> {
    preset_spec(name)
}

/// Detects which supported coding agents appear installed on this machine.
pub fn detect_installed_agents(home: Option<&Path>) -> Vec<(&'static str, bool)> {
    let root = home
        .map(Path::to_path_buf)
        .or_else(|| env::var_os("HOME").map(PathBuf::from))
        .or_else(|| env::var_os("USERPROFILE").map(PathBuf::from));
    [
        ("claude", ".claude"),
        ("codex", ".codex"),
        ("opencode", ".config/opencode"),
        ("gemini", ".gemini"),
    ]
    .into_iter()
    .map(|(bin, rel_dir)| {
        let on_path = command_exists(bin);
        let has_dir = root.as_ref().is_some_and(|r| r.join(rel_dir).exists());
        (bin, on_path || has_dir)
    })
    .collect()
}

fn command_exists(name: &str) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return true;
        }
        #[cfg(windows)]
        {
            for ext in ["exe", "cmd", "bat"] {
                if dir.join(format!("{name}.{ext}")).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

fn detect_available_key_envs(preferred: Option<&str>) -> Vec<String> {
    let mut found = Vec::new();
    let mut check = |name: &str| {
        if let Ok(val) = env::var(name)
            && !val.trim().is_empty()
            && !found.iter().any(|existing| existing == name)
        {
            found.push(name.to_owned());
        }
    };
    if let Some(pref) = preferred {
        check(pref);
    }
    for &name in KNOWN_KEY_ENVS {
        check(name);
    }
    found
}

fn prompt_line(
    reader: &mut impl BufRead,
    out: &mut impl Write,
    question: &str,
    default: Option<&str>,
) -> Result<String, String> {
    match default {
        Some(def) if !def.is_empty() => write!(out, "{question} [{def}]: "),
        _ => write!(out, "{question}: "),
    }
    .map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if n == 0 {
        let _ = writeln!(out);
        return Err(
            "setup cancelled (stdin closed / EOF). No changes were saved; pass `--yes` with flags for non-interactive setup."
                .to_owned(),
        );
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        Ok(default.unwrap_or_default().to_owned())
    } else {
        Ok(trimmed.to_owned())
    }
}

pub fn run(args: SetupArgs, home: Option<PathBuf>) -> Result<(), String> {
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    run_with_io(args, home, &mut reader, &mut out)
}

pub fn run_with_io(
    args: SetupArgs,
    home: Option<PathBuf>,
    reader: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<(), String> {
    writeln!(out, "Magpie-Rust Setup").map_err(|e| e.to_string())?;
    writeln!(out, "=================").map_err(|e| e.to_string())?;

    let mut reg = registry::load()?;

    // 1. Choose provider (preset or custom)
    let provider_name = if let Some(name) = args.provider {
        name.trim().to_owned()
    } else if args.yes {
        // Pick first preset whose env var is set, else deepseek.
        PRESETS
            .iter()
            .find(|p| {
                p.default_env
                    .is_some_and(|e| env::var(e).is_ok_and(|v| !v.trim().is_empty()))
            })
            .map_or("deepseek", |p| p.name)
            .to_owned()
    } else {
        writeln!(out, "\n1. Choose an upstream provider:").map_err(|e| e.to_string())?;
        for (idx, p) in PRESETS.iter().enumerate() {
            let env_hint = p
                .default_env
                .filter(|e| env::var(e).is_ok_and(|v| !v.trim().is_empty()))
                .map(|e| format!("  (${e} detected)"))
                .unwrap_or_default();
            writeln!(
                out,
                "  [{}] {:<12} — {}{}",
                idx + 1,
                p.name,
                p.label,
                env_hint
            )
            .map_err(|e| e.to_string())?;
        }
        writeln!(
            out,
            "  [{}] {:<12} — Custom OpenAI / Anthropic endpoint",
            PRESETS.len() + 1,
            "custom"
        )
        .map_err(|e| e.to_string())?;
        let choice = prompt_line(reader, out, "Provider (number or name)", Some("1"))?;
        if let Ok(num) = choice.parse::<usize>()
            && (1..=PRESETS.len()).contains(&num)
        {
            PRESETS[num - 1].name.to_owned()
        } else if choice == (PRESETS.len() + 1).to_string() || choice.eq_ignore_ascii_case("custom")
        {
            prompt_line(reader, out, "Custom provider name", Some("custom-api"))?
        } else {
            choice
        }
    };
    validate_name("provider", &provider_name)?;

    let preset = find_preset(&provider_name);

    // Protocol & base URL
    let protocol = if let Some(p) = args.protocol {
        p
    } else if let Some(pr) = preset {
        pr.protocol
    } else if args.yes {
        Protocol::Openai
    } else {
        let p_str = prompt_line(
            reader,
            out,
            "Protocol (anthropic / openai / openai-responses)",
            Some("openai"),
        )?;
        match p_str.trim().to_ascii_lowercase().as_str() {
            "anthropic" => Protocol::Anthropic,
            "openai-responses" | "responses" => Protocol::OpenaiResponses,
            "openai" | "" => Protocol::Openai,
            other => {
                return Err(format!(
                    "unknown protocol '{other}': expected anthropic, openai, or openai-responses. Re-run `magpie-rust setup --protocol anthropic|openai|openai-responses`."
                ));
            }
        }
    };

    let base_url = if let Some(u) = args.base_url {
        u.as_str().trim_end_matches('/').to_owned()
    } else if let Some(pr) = preset {
        pr.base_url.to_owned()
    } else if args.yes {
        return Err(format!(
            "custom provider '{provider_name}' requires --base-url <URL>. Run `magpie-rust setup --yes --provider {provider_name} --base-url https://...`."
        ));
    } else {
        let raw = prompt_line(
            reader,
            out,
            "Base URL (trailing /v1 stripped automatically)",
            None,
        )?;
        let parsed = normalize_upstream_url(&raw).map_err(|e| {
            format!("invalid base URL '{raw}': {e}. Re-run `magpie-rust setup` with an http:// or https:// base URL.")
        })?;
        parsed.as_str().trim_end_matches('/').to_owned()
    };

    // API key (env var preferred, or pasted key)
    let mut api_key: Option<String> = None;
    let mut api_key_env: Option<String> = args
        .api_key_env
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(raw_key) = args
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(env_ref) = raw_key
            .strip_prefix("env:")
            .or_else(|| raw_key.strip_prefix('$'))
        {
            api_key_env = Some(env_ref.trim().to_owned());
        } else {
            api_key = Some(raw_key.to_owned());
        }
    }

    // Only Ollama is truly keyless by default. Local relays (OneAPI/NewAPI/LiteLLM on
    // 127.0.0.1 / localhost) still require API keys and must never skip the key prompt.
    let is_local_noauth = provider_name.eq_ignore_ascii_case("ollama");

    if api_key.is_none() && api_key_env.is_none() && !is_local_noauth {
        let detected_envs = detect_available_key_envs(preset.and_then(|p| p.default_env));
        if args.yes {
            if let Some(first_env) = detected_envs.first() {
                api_key_env = Some(first_env.clone());
            } else if let Some(default_env) = preset.and_then(|p| p.default_env) {
                api_key_env = Some(default_env.to_owned());
            } else {
                return Err(format!(
                    "no API key specified for '{provider_name}'. Pass `--api-key-env <VAR>` (or `--api-key <KEY>`) to `magpie-rust setup`."
                ));
            }
        } else {
            writeln!(
                out,
                "\n2. Configure API key for '{provider_name}' (never printed to logs):"
            )
            .map_err(|e| e.to_string())?;
            let default_hint = detected_envs
                .first()
                .map(String::as_str)
                .or_else(|| preset.and_then(|p| p.default_env));
            if !detected_envs.is_empty() {
                writeln!(
                    out,
                    "  Detected environment variables: {}",
                    detected_envs.join(", ")
                )
                .map_err(|e| e.to_string())?;
            }
            let prompt = if let Some(hint) = default_hint {
                format!("Enter env var name (e.g. {hint}) or paste API key directly")
            } else {
                "Enter env var name (e.g. MY_API_KEY) or paste API key directly".to_owned()
            };
            let entered = prompt_line(reader, out, &prompt, default_hint)?;
            if entered.is_empty() {
                // Leave unset
            } else if let Some(env_ref) = entered
                .strip_prefix("env:")
                .or_else(|| entered.strip_prefix('$'))
            {
                api_key_env = Some(env_ref.trim().to_owned());
            } else if looks_like_env_var_name(&entered) {
                api_key_env = Some(entered);
            } else {
                api_key = Some(entered);
            }
        }
    }

    // Model ID
    let default_model = preset.map_or(
        match protocol {
            Protocol::Anthropic => "claude-sonnet-4-6",
            Protocol::Openai | Protocol::OpenaiResponses => "gpt-5.5",
        },
        |p| p.default_model,
    );
    let model = if let Some(m) = args.model {
        m.trim().to_owned()
    } else if args.yes {
        default_model.to_owned()
    } else {
        prompt_line(reader, out, "Model ID", Some(default_model))?
    };
    if model.is_empty() {
        return Err(
            "model ID cannot be empty. Re-run `magpie-rust setup --model <model-id>`.".into(),
        );
    }

    // Save primary provider
    let provider = Provider {
        name: provider_name.clone(),
        protocol,
        base_url: base_url.clone(),
        auth: AuthMode::ApiKey,
        api_key,
        api_keys: Vec::new(),
        api_key_env: api_key_env.clone(),
        oauth: None,
        model_caps: Default::default(),
        models: vec![model.clone()],
        priority: 100,
        weight: 1,
        enabled: true,
        quota_limit: None,
        quota_reset: None,
        magpie_user_agent: false,
        user_agent: None,
        quota_groups: Vec::new(),
        privacy: crate::registry::ProviderPrivacy::Inherit,
    };
    reg.providers.insert(provider_name.clone(), provider);
    let primary_spec = format!("{provider_name}/{model}");

    // 2. Direct model or failover/routing group
    let route_target = if let Some(group_name) = args.group {
        validate_name("group", &group_name)?;
        let mut targets = vec![GroupTarget {
            provider: provider_name.clone(),
            model: model.clone(),
        }];
        for raw in &args.group_models {
            let t = GroupTarget::parse(raw)?;
            if !reg.providers.contains_key(&t.provider) {
                return Err(format!(
                    "group backup provider '{}' is not configured yet. Add it first with `magpie-rust provider add {} ...`.",
                    t.provider, t.provider
                ));
            }
            if !targets.contains(&t) {
                targets.push(t);
            }
        }
        let strategy = args.strategy.unwrap_or(GroupStrategy::Failover);
        reg.groups.insert(
            group_name.clone(),
            Group {
                name: group_name.clone(),
                strategy,
                reserve_ceiling: None,
                rules: Vec::new(),
                classifier: None,
                intent_sure: None,
                agent_models: Vec::new(),
                targets,
            },
        );
        format!("group/{group_name}")
    } else if args.yes || reg.providers.len() <= 1 {
        primary_spec.clone()
    } else {
        writeln!(out, "\n3. Routing mode:").map_err(|e| e.to_string())?;
        writeln!(out, "  [1] Direct model ({primary_spec})").map_err(|e| e.to_string())?;
        writeln!(
            out,
            "  [2] Create a failover / routing group (group/<name>)"
        )
        .map_err(|e| e.to_string())?;
        let mode = prompt_line(reader, out, "Choose routing mode", Some("1"))?;
        if mode == "2" || mode.eq_ignore_ascii_case("group") {
            let gname = prompt_line(reader, out, "Group name", Some("default-pool"))?;
            validate_name("group", &gname)?;
            let strat_str = prompt_line(
                reader,
                out,
                "Strategy (failover / round-robin / usage / pace / reserve/ceiling / reserve/accounts-first)",
                Some("failover"),
            )?;
            let strategy = match strat_str.trim().to_ascii_lowercase().as_str() {
                "round-robin" | "rr" => GroupStrategy::RoundRobin,
                "usage" | "least-used" => GroupStrategy::Usage,
                "pace" => GroupStrategy::Pace,
                "reserve/ceiling" => GroupStrategy::ReserveCeiling,
                "reserve/accounts-first" => GroupStrategy::ReserveAccountsFirst,
                _ => GroupStrategy::Failover,
            };
            let mut targets = vec![GroupTarget {
                provider: provider_name.clone(),
                model: model.clone(),
            }];
            let existing_others: Vec<String> = reg
                .providers
                .values()
                .filter(|p| p.name != provider_name)
                .map(|p| {
                    let m = p.models.first().map_or("default", String::as_str);
                    format!("{}/{m}", p.name)
                })
                .collect();
            let extra_hint = if existing_others.is_empty() {
                None
            } else {
                Some(existing_others.join(","))
            };
            let extra = prompt_line(
                reader,
                out,
                "Optional backup targets (comma-separated provider/model, leave blank to add later)",
                extra_hint.as_deref(),
            )?;
            for item in extra.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let t = GroupTarget::parse(item)?;
                if !reg.providers.contains_key(&t.provider) {
                    return Err(format!(
                        "backup provider '{}' is not configured yet. Add it with `magpie-rust provider add {} ...` and re-run `magpie-rust group add {gname} ...`.",
                        t.provider, t.provider
                    ));
                }
                if !targets.contains(&t) {
                    targets.push(t);
                }
            }
            reg.groups.insert(
                gname.clone(),
                Group {
                    name: gname.clone(),
                    strategy,
                    reserve_ceiling: None,
                    rules: Vec::new(),
                    classifier: None,
                    intent_sure: None,
                    agent_models: Vec::new(),
                    targets,
                },
            );
            format!("group/{gname}")
        } else {
            primary_spec.clone()
        }
    };

    // 3. Detect & choose agents to wire (before persisting anything so EOF/cancel leaves disk untouched)
    let detected = detect_installed_agents(home.as_deref());
    let selected_agents: Vec<String> = if !args.agent.is_empty() {
        let mut list = Vec::new();
        for raw in &args.agent {
            let a = raw.trim().to_ascii_lowercase();
            if a.is_empty() || a == "none" {
                continue;
            }
            if a == "all" {
                list = vec![
                    "claude".into(),
                    "codex".into(),
                    "opencode".into(),
                    "gemini".into(),
                ];
                break;
            }
            validate_agent(&a)?;
            if !list.contains(&a) {
                list.push(a);
            }
        }
        list
    } else if args.yes {
        let auto: Vec<String> = detected
            .iter()
            .filter(|(_, found)| *found)
            .map(|(name, _)| (*name).to_owned())
            .collect();
        if auto.is_empty() {
            vec!["claude".into()]
        } else {
            auto
        }
    } else {
        writeln!(
            out,
            "\n4. Select coding agents to wire (detected on this machine):"
        )
        .map_err(|e| e.to_string())?;
        let mut defaults = Vec::new();
        for (name, found) in &detected {
            let tag = if *found { "installed" } else { "not detected" };
            writeln!(out, "  - {name:<10} ({tag})").map_err(|e| e.to_string())?;
            if *found {
                defaults.push(*name);
            }
        }
        // With no client detected, default to `none` so pressing Enter never writes
        // config for an agent that is not installed.
        let default_str = if defaults.is_empty() {
            "none".to_owned()
        } else {
            defaults.join(",")
        };
        let picked = prompt_line(
            reader,
            out,
            "Agents to wire (comma-separated: claude,codex,opencode,gemini,all,none)",
            Some(&default_str),
        )?;
        let mut list = Vec::new();
        for raw in picked.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let a = raw.to_ascii_lowercase();
            if a == "none" {
                list.clear();
                break;
            }
            if a == "all" {
                list = vec![
                    "claude".into(),
                    "codex".into(),
                    "opencode".into(),
                    "gemini".into(),
                ];
                break;
            }
            validate_agent(&a)?;
            if !list.contains(&a) {
                list.push(a);
            }
        }
        list
    };

    // Configure listen address if explicitly requested
    let listen_addr: SocketAddr = if let Some(addr) = args.listen {
        if !addr.ip().is_loopback() || addr.port() == 0 {
            return Err("--listen must be a fixed loopback address such as 127.0.0.1:8787.".into());
        }
        addr
    } else {
        env::var("MAGPIE_RUST_LISTEN")
            .unwrap_or_else(|_| "127.0.0.1:8787".into())
            .parse()
            .map_err(|_| {
                "invalid MAGPIE_RUST_LISTEN. Set MAGPIE_RUST_LISTEN=127.0.0.1:8787 or pass --listen 127.0.0.1:8787.".to_owned()
            })?
    };

    // Persist registry only after all interactive prompts and validations succeed.
    registry::save(&reg)?;

    if let Some(addr) = args.listen {
        // Persist MAGPIE_RUST_LISTEN into magpie-rust.env so `up` and `status` share it.
        if let Some(cfg_path) = setup::config_path() {
            let mut lines = if let Ok(existing) = std::fs::read_to_string(&cfg_path) {
                existing
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("MAGPIE_RUST_LISTEN="))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            lines.push(format!("MAGPIE_RUST_LISTEN={addr}"));
            let mut content = lines.join("\n");
            content.push('\n');
            clients::write(&cfg_path, content.as_bytes(), false).map_err(|e| e.to_string())?;
        }
        // SAFETY: setup runs single-threaded before creating any runtime.
        unsafe { env::set_var("MAGPIE_RUST_LISTEN", addr.to_string()) };
    }

    for agent in &selected_agents {
        registry::bind_agent(agent, &route_target, args.no_wire, home.clone())?;
    }

    writeln!(
        out,
        "\nSaved provider '{provider_name}' ({}) -> {route_target}",
        protocol.as_str()
    )
    .map_err(|e| e.to_string())?;
    let bind_target = shell_quote(&route_target);
    if selected_agents.is_empty() {
        writeln!(
            out,
            "No coding agent connected: only the provider and its route were saved. Claude Code, Codex, OpenCode and Gemini CLI still use their own endpoints, so budgets and failover do not apply to them yet."
        )
        .map_err(|e| e.to_string())?;
    } else if args.no_wire {
        writeln!(
            out,
            "Saved gateway routes for: {} (--no-wire: client config files were not changed, so these agents do not use the gateway yet)",
            selected_agents.join(", ")
        )
        .map_err(|e| e.to_string())?;
    } else {
        writeln!(
            out,
            "Wired agents: {} (backups in .magpie-rust.bak)",
            selected_agents.join(", ")
        )
        .map_err(|e| e.to_string())?;
    }

    // 4. Start gateway automatically and send a short smoke test request
    if !args.no_up {
        writeln!(out, "\nStarting gateway on http://{listen_addr}...")
            .map_err(|e| e.to_string())?;
        background::run(
            Command::Up {
                listen: args.listen,
                upstream_proxy: None,
            },
            home,
            false,
        )
        .map_err(|e| e.to_string())?;

        if !args.skip_test {
            writeln!(out, "Sending short test request to {route_target}...")
                .map_err(|e| e.to_string())?;
            let result = run_smoke_test(listen_addr, protocol, &route_target);
            match result {
                Ok(ok) => {
                    writeln!(
                        out,
                        "✓ Test passed (HTTP 200, {:.0} ms, reply: {:?})",
                        ok.elapsed_ms, ok.preview
                    )
                    .map_err(|e| e.to_string())?;
                }
                Err(reason) => {
                    writeln!(out, "✗ Test failed: {reason}").map_err(|e| e.to_string())?;
                }
            }
        }
    }

    // 5. Print 3 lines of "What you can do next"
    writeln!(out, "\nNext steps:").map_err(|e| e.to_string())?;
    match selected_agents.first() {
        None => writeln!(
            out,
            "  1. Connect a client to route it via http://{listen_addr} ({route_target}): `magpie-rust claude {bind_target}` (or `codex`, `opencode`, `gemini` in place of `claude`)."
        ),
        Some(_) if args.no_wire => writeln!(
            out,
            "  1. Point the client config at the gateway: {}.",
            selected_agents
                .iter()
                .map(|a| format!("`magpie-rust {a} {bind_target}`"))
                .collect::<Vec<_>>()
                .join(" · ")
        ),
        Some(first_agent) if args.no_up => writeln!(
            out,
            "  1. Start the gateway with `magpie-rust up`, then run `{first_agent}` — requests will route via http://{listen_addr} ({route_target})."
        ),
        Some(first_agent) => writeln!(
            out,
            "  1. Run `{first_agent}` directly — requests now route via http://{listen_addr} ({route_target})."
        ),
    }
    .map_err(|e| e.to_string())?;
    writeln!(
        out,
        "  2. Check health, tokens, and cost: `magpie-rust status` · `magpie-rust quota` · `magpie-rust doctor`."
    )
    .map_err(|e| e.to_string())?;
    writeln!(
        out,
        "  3. Enable in-memory secret redaction or add failover backups: `magpie-rust privacy on` · `magpie-rust group add ...`."
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

/// Quotes a route target for a copy-paste POSIX shell command.
fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | ':' | '@'))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn looks_like_env_var_name(s: &str) -> bool {
    if s.is_empty() || s.len() > 64 {
        return false;
    }
    let bytes = s.as_bytes();
    (bytes[0].is_ascii_uppercase() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
}

struct SmokeResult {
    elapsed_ms: f64,
    preview: String,
}

fn run_smoke_test(
    listen: SocketAddr,
    protocol: Protocol,
    target_spec: &str,
) -> Result<SmokeResult, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;

    let (path, payload, is_anthropic) = match protocol {
        Protocol::Anthropic => (
            "/v1/messages",
            json!({
                "model": target_spec,
                "max_tokens": 8,
                "messages": [{"role": "user", "content": "Reply with OK"}]
            }),
            true,
        ),
        Protocol::OpenaiResponses => (
            "/v1/responses",
            json!({
                "model": target_spec,
                "max_output_tokens": 16,
                "input": "Reply with OK"
            }),
            false,
        ),
        Protocol::Openai => (
            "/v1/chat/completions",
            json!({
                "model": target_spec,
                "max_tokens": 8,
                "messages": [{"role": "user", "content": "Reply with OK"}]
            }),
            false,
        ),
    };

    let url = format!("http://{listen}{path}");
    let started = Instant::now();
    rt.block_on(async {
        let mut req = client
            .post(&url)
            .header("content-type", "application/json")
            .header("x-magpie-agent", "setup");
        if is_anthropic {
            req = req
                .header("x-api-key", "magpie-rust-setup-probe")
                .header("anthropic-version", "2023-06-01");
        } else {
            req = req.header("authorization", "Bearer magpie-rust-setup-probe");
        }
        let resp = req
            .body(payload.to_string())
            .send()
            .await
            .map_err(|e| format!("could not reach gateway at {url} ({e}). Run `magpie-rust doctor`."))?;
        let status = resp.status();
        let body = resp.bytes().await.unwrap_or_default();
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        if !status.is_success() {
            let detail = serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v["error"]["message"]
                        .as_str()
                        .or_else(|| v["message"].as_str())
                        .or_else(|| v["detail"].as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| {
                    let s = String::from_utf8_lossy(&body);
                    s.chars().take(160).collect()
                });
            let hint = match status.as_u16() {
                401 | 403 => "Check your API key env var or re-run `magpie-rust setup`.",
                422 | 429 => "Upstream quota/rate limit hit. Add a backup provider with `magpie-rust group add ...` or retry later.",
                _ => "Run `magpie-rust doctor` to inspect upstream reachability and config.",
            };
            return Err(format!("HTTP {} — {detail}. {hint}", status.as_u16()));
        }
        let preview = serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|v| {
                v["content"][0]["text"]
                    .as_str()
                    .or_else(|| v["choices"][0]["message"]["content"].as_str())
                    .or_else(|| v["output"][0]["content"][0]["text"].as_str())
                    .or_else(|| v["output_text"].as_str())
                    .map(|s| s.trim().chars().take(60).collect::<String>())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ok".to_owned());
        Ok(SmokeResult {
            elapsed_ms,
            preview,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn default_args() -> SetupArgs {
        SetupArgs {
            yes: false,
            provider: None,
            protocol: None,
            base_url: None,
            api_key_env: None,
            api_key: None,
            model: None,
            agent: Vec::new(),
            group: None,
            group_models: Vec::new(),
            strategy: None,
            listen: None,
            no_wire: true,
            no_up: true,
            skip_test: true,
        }
    }

    #[test]
    fn loopback_custom_relay_prompts_for_api_key_and_single_provider_skips_group_prompt() {
        let _guard = ENV_LOCK.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let cfg = home.path().join(".config/magpie-rust/magpie-rust.env");
        let prev_cfg = env::var_os("MAGPIE_RUST_CONFIG");
        // SAFETY: serialized by ENV_LOCK across unit tests in this module.
        unsafe { env::set_var("MAGPIE_RUST_CONFIG", &cfg) };

        // 13 = custom (12 presets + 1).
        // Answers: provider=13, name=local-oneapi, protocol=openai,
        // base_url=http://127.0.0.1:8000/v1 (trailing /v1 stripped),
        // api_key=sk-local-relay-secret-42, model=gpt-4o, agents=none.
        // Notice NO routing group prompt is asked for a single provider!
        let input = format!(
            "{}\nlocal-oneapi\nopenai\nhttp://127.0.0.1:8000/v1\nsk-local-relay-secret-42\ngpt-4o\nnone\n",
            PRESETS.len() + 1
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        let res = run_with_io(
            default_args(),
            Some(home.path().to_path_buf()),
            &mut reader,
            &mut out,
        );
        let reg = registry::load();

        match prev_cfg {
            Some(v) => unsafe { env::set_var("MAGPIE_RUST_CONFIG", v) },
            None => unsafe { env::remove_var("MAGPIE_RUST_CONFIG") },
        }

        let transcript = String::from_utf8(out).unwrap();
        res.unwrap_or_else(|e| panic!("wizard failed: {e}\ntranscript:\n{transcript}"));
        assert!(
            transcript.contains("Configure API key for 'local-oneapi'"),
            "127.0.0.1 relay must prompt for API key:\n{transcript}"
        );
        assert!(
            !transcript.contains("Choose routing mode"),
            "single provider must skip routing group prompt:\n{transcript}"
        );
        assert!(!transcript.contains("sk-local-relay-secret-42"));

        let reg = reg.unwrap();
        let prov = reg.providers.get("local-oneapi").unwrap();
        assert_eq!(prov.base_url, "http://127.0.0.1:8000");
        assert_eq!(prov.api_key.as_deref(), Some("sk-local-relay-secret-42"));
        assert_eq!(prov.models, vec!["gpt-4o"]);
        assert!(reg.groups.is_empty());
    }

    #[test]
    fn ollama_skips_api_key_prompt_and_second_provider_offers_group_prompt() {
        let _guard = ENV_LOCK.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let cfg = home.path().join(".config/magpie-rust/magpie-rust.env");
        let prev_cfg = env::var_os("MAGPIE_RUST_CONFIG");
        // SAFETY: serialized by ENV_LOCK across unit tests in this module.
        unsafe { env::set_var("MAGPIE_RUST_CONFIG", &cfg) };

        // Step 1: Configure Ollama interactively (no API key prompt, no group prompt).
        let input_ollama = "ollama\n\nnone\n";
        let mut reader = Cursor::new(input_ollama.as_bytes());
        let mut out = Vec::new();
        let res1 = run_with_io(
            default_args(),
            Some(home.path().to_path_buf()),
            &mut reader,
            &mut out,
        );
        let transcript1 = String::from_utf8(out).unwrap();
        assert!(res1.is_ok(), "ollama setup failed: {res1:?}\n{transcript1}");
        assert!(
            !transcript1.contains("Configure API key"),
            "ollama must skip API key prompt:\n{transcript1}"
        );
        assert!(
            !transcript1.contains("Choose routing mode"),
            "first provider must skip routing group prompt:\n{transcript1}"
        );

        // Step 2: Add a 2nd provider interactively (deepseek) -> routing group prompt IS offered!
        let input_second = "deepseek\nsk-deepseek-second-99\n\n1\nnone\n";
        let mut reader2 = Cursor::new(input_second.as_bytes());
        let mut out2 = Vec::new();
        let res2 = run_with_io(
            default_args(),
            Some(home.path().to_path_buf()),
            &mut reader2,
            &mut out2,
        );
        let transcript2 = String::from_utf8(out2).unwrap();
        let reg = registry::load();

        match prev_cfg {
            Some(v) => unsafe { env::set_var("MAGPIE_RUST_CONFIG", v) },
            None => unsafe { env::remove_var("MAGPIE_RUST_CONFIG") },
        }

        assert!(res2.is_ok(), "second setup failed: {res2:?}\n{transcript2}");
        assert!(
            transcript2.contains("Choose routing mode"),
            "second provider should offer routing group prompt:\n{transcript2}"
        );
        let reg = reg.unwrap();
        assert_eq!(reg.providers.len(), 2);
        assert_eq!(reg.providers["deepseek"].models, vec!["deepseek-chat"]);
    }

    #[test]
    fn no_wire_with_agent_saves_route_but_does_not_claim_client_is_routed() {
        let _guard = ENV_LOCK.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let cfg = home.path().join(".config/magpie-rust/magpie-rust.env");
        let prev_cfg = env::var_os("MAGPIE_RUST_CONFIG");
        // SAFETY: serialized by ENV_LOCK across unit tests in this module.
        unsafe { env::set_var("MAGPIE_RUST_CONFIG", &cfg) };

        let input = "ollama\n\nclaude\n";
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        let res = run_with_io(
            default_args(),
            Some(home.path().to_path_buf()),
            &mut reader,
            &mut out,
        );
        let reg = registry::load();

        match prev_cfg {
            Some(v) => unsafe { env::set_var("MAGPIE_RUST_CONFIG", v) },
            None => unsafe { env::remove_var("MAGPIE_RUST_CONFIG") },
        }

        let transcript = String::from_utf8(out).unwrap();
        assert!(res.is_ok(), "setup failed: {res:?}\n{transcript}");
        let reg = reg.unwrap();
        let route = reg.agent_routes.get("claude").cloned().unwrap();
        assert!(route.starts_with("ollama/"), "{route}");
        assert!(!home.path().join(".claude").exists());
        assert!(transcript.contains("--no-wire"), "{transcript}");
        assert!(!transcript.contains("Wired agents"), "{transcript}");
        assert!(!transcript.contains("requests now route"), "{transcript}");
        assert!(
            transcript.contains(&format!("`magpie-rust claude {route}`")),
            "{transcript}"
        );
    }

    #[test]
    fn shell_quote_keeps_plain_targets_and_quotes_others() {
        assert_eq!(shell_quote("group/my-pool"), "group/my-pool");
        assert_eq!(shell_quote("p/gpt-4o:free"), "p/gpt-4o:free");
        assert_eq!(shell_quote("p/a b"), "'p/a b'");
        assert_eq!(shell_quote("p/it's"), "'p/it'\\''s'");
    }
}
