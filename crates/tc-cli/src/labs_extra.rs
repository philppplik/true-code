//! CLI entry points for the second wave of Labs features.
//!
//! Every branch is reached only after the caller checked the Labs opt-in.
//! Functions here stay thin: parsing, printing and explicit user-triggered
//! actions that delegate to tested helpers in `tc-tools`, `tc-config`, `tc-mcp`
//! and `tc-agent`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context as _, bail};

fn arg(args: &[String], index: usize) -> Option<&str> {
    args.get(index).map(String::as_str).map(str::trim).filter(|value| !value.is_empty())
}

fn resolve_project_path(cwd: &Path, raw: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(raw);
    if path.is_absolute() {
        bail!("path `{raw}` must be relative to the project root");
    }
    if path.components().any(|component| matches!(component, std::path::Component::ParentDir)) {
        bail!("path `{raw}` must stay inside the project root");
    }
    Ok(cwd.join(path))
}

fn git_text(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(cwd).args(args).output().ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        None
    }
}

fn latest_events_path(cwd: &Path) -> Option<PathBuf> {
    let session = tc_agent::checkpoint::newest_session(cwd).ok()?;
    let events = session.join("events.jsonl");
    if events.is_file() { Some(events) } else { None }
}

fn events_path_for(cwd: &Path, session: Option<&str>) -> anyhow::Result<PathBuf> {
    match session {
        Some(id) => {
            if id.chars().any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')) {
                bail!("session id `{id}` contains invalid characters");
            }
            let path = cwd.join(".truecode").join("sessions").join(id).join("events.jsonl");
            if !path.is_file() {
                bail!("session `{id}` has no events log at {}", path.display());
            }
            Ok(path)
        }
        None => latest_events_path(cwd)
            .ok_or_else(|| anyhow::anyhow!("no session log found under .truecode/sessions")),
    }
}

fn print_session_timeline(cwd: &Path) -> anyhow::Result<()> {
    let path = latest_events_path(cwd);
    let Some(path) = path else {
        println!("No session events recorded yet.");
        return Ok(());
    };
    let raw = std::fs::read_to_string(&path)?;
    println!("Proof timeline (read-only; {} events):", path.display());
    for line in raw.lines().take(500) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let seq = value.get("seq").and_then(serde_json::Value::as_u64).unwrap_or(0);
        let kind = value
            .get("kind")
            .and_then(|kind| {
                kind.get("type").and_then(serde_json::Value::as_str).or_else(|| kind.as_str())
            })
            .unwrap_or("event");
        let at = value.get("at").and_then(serde_json::Value::as_str).unwrap_or("");
        let _ = writeln!(std::io::stdout(), "  #{seq:<4} {at} {kind}");
    }
    println!(
        "\nSelect an event in the TUI (proof-timeline) to inspect details; nothing is re-executed."
    );
    Ok(())
}

fn run_split_diff(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_delivery::{
        apply_selected_hunks, remaining_risk_summary, render_side_by_side, split_unified_diff,
    };

    if arg(args, 0) == Some("apply") {
        let Some(file) = arg(args, 1) else {
            bail!("usage: truecode labs run split-diff apply <file> <accepted-hunk-indices>");
        };
        let resolved = resolve_project_path(cwd, file)?;
        let Some(indices) = arg(args, 2) else {
            bail!("pass accepted hunk indices, for example `0,2`");
        };
        let diff = git_text(cwd, &["diff", "--", file])
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("no working-tree diff for `{file}`"))?;
        let hunks = split_unified_diff(&diff);
        if hunks.is_empty() {
            bail!("no hunks found for `{file}`");
        }
        let mut selected = vec![false; hunks.len()];
        for raw in indices.split(',').map(str::trim).filter(|item| !item.is_empty()) {
            let index: usize =
                raw.parse().with_context(|| format!("invalid hunk index `{raw}`"))?;
            if index >= selected.len() {
                bail!("hunk index {index} is out of range (0..{})", selected.len());
            }
            selected[index] = true;
        }
        let original = std::fs::read_to_string(&resolved)?;
        let updated =
            apply_selected_hunks(&original, &diff, &selected).map_err(anyhow::Error::msg)?;
        std::fs::write(&resolved, updated)?;
        println!("{}", remaining_risk_summary(&hunks, &selected));
        println!("Applied accepted hunks to {file}; rejected hunks stayed unapplied.");
        return Ok(());
    }

    let diff = if let Some(path) = arg(args, 0) {
        std::fs::read_to_string(resolve_project_path(cwd, path)?)?
    } else {
        git_text(cwd, &["diff", "HEAD"]).unwrap_or_default()
    };
    let hunks = split_unified_diff(&diff);
    if hunks.is_empty() {
        println!("No unified diff hunks found.");
        return Ok(());
    }
    println!(
        "Split diff review (read-only plan; apply with `split-diff apply <file> <indices>` or TUI /diff-review)"
    );
    for (index, hunk) in hunks.iter().enumerate() {
        println!(
            "\nHunk {index}: {} {} (old {} lines, new {} lines)",
            hunk.file, hunk.header, hunk.old_lines, hunk.new_lines
        );
        let (left, right) = render_side_by_side(hunk, 40);
        for row in 0..left.len().max(right.len()) {
            let l = left.get(row).map_or("", String::as_str);
            let r = right.get(row).map_or("", String::as_str);
            println!("  {l:<42} | {r}");
        }
    }
    let all = vec![true; hunks.len()];
    println!("\n{}", remaining_risk_summary(&hunks, &all));
    Ok(())
}

fn run_watch(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_delivery::{WatchLimits, WatchState, render_watch_status};

    if args.is_empty() || arg(args, 0) == Some("plan") {
        println!(
            "Watch mode with budgets (Labs watch-budget)\nUsage: truecode labs run watch-budget run <max-runs> <command...>\nReruns <command> after relevant source changes with 800 ms debounce, stops after max-runs or when the check passes. No paid model runs are started."
        );
        return Ok(());
    }
    if arg(args, 0) != Some("run") {
        bail!("usage: truecode labs run watch-budget run <max-runs> <command...>");
    }
    let Some(runs_raw) = arg(args, 1) else {
        bail!("watch-budget needs a positive max-runs value");
    };
    let max_runs: usize = runs_raw.parse().context("max-runs must be a number")?;
    if max_runs == 0 {
        bail!("max-runs must be at least 1");
    }
    let command = args[2..].join(" ");
    if command.trim().is_empty() {
        bail!("watch-budget needs an explicit verification command");
    }
    let limits = WatchLimits { max_runs, max_cost_usd: 0.0, debounce_ms: 800 };
    let mut state = WatchState::new(limits);
    println!("{}", render_watch_status(&state, &limits));
    loop {
        if state.is_exhausted() {
            break;
        }
        let changed: Vec<String> = git_text(cwd, &["status", "--porcelain"])
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.get(3..).map(str::to_owned))
            .collect();
        if changed.is_empty() {
            std::thread::sleep(Duration::from_millis(700));
            continue;
        }
        if !state.should_trigger(&changed, limits.debounce_ms) {
            std::thread::sleep(Duration::from_millis(700));
            continue;
        }
        let status = if cfg!(windows) {
            Command::new("cmd").current_dir(cwd).args(["/C", command.as_str()]).status()
        } else {
            Command::new("sh").current_dir(cwd).args(["-c", command.as_str()]).status()
        }
        .with_context(|| format!("cannot run watched command `{command}`"))?;
        let decision = state.record_run(0.0, status.success());
        println!("{}", render_watch_status(&state, &limits));
        if !matches!(decision, tc_tools::labs_delivery::WatchDecision::Continue) {
            println!("Watch stopped: {decision:?}");
            break;
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    Ok(())
}

fn run_episodic_memory(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_context::{
        clear_memory, memory_prompt_section, query_memory, record_session_memory,
    };
    match arg(args, 0) {
        Some("clear") => {
            clear_memory(cwd).map_err(anyhow::Error::msg)?;
            println!("Episodic memory graph cleared.");
        }
        Some("record") => {
            let events = events_path_for(cwd, arg(args, 1))?;
            let added = record_session_memory(cwd, &events).map_err(anyhow::Error::msg)?;
            println!("Recorded {added} redacted memory entit(ies) from {}.", events.display());
        }
        other => {
            let query = match other {
                Some("query") => args.get(1..).unwrap_or_default().join(" "),
                Some(text) => {
                    let rest = args.get(1..).unwrap_or_default().join(" ");
                    if rest.is_empty() { text.to_owned() } else { format!("{text} {rest}") }
                }
                None => String::new(),
            };
            if query.trim().is_empty() {
                print!("{}", memory_prompt_section(cwd));
            } else {
                print!("{}", query_memory(cwd, &query));
            }
        }
    }
    Ok(())
}

fn run_repo_map_focus(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_context::{rank_repo_map, record_map_use, repo_map_focus_report};
    match arg(args, 0) {
        Some("record") => {
            let paths: Vec<String> = args[1..]
                .iter()
                .flat_map(|arg| arg.split(','))
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect();
            if paths.is_empty() {
                bail!("usage: truecode labs run repo-map-focus record <path[,path...]>");
            }
            record_map_use(cwd, &paths);
            println!("Recorded repository-map usefulness for {} path(s).", paths.len());
        }
        Some("rank") => {
            let query = args.get(1..).unwrap_or_default().join(" ");
            println!("{}", rank_repo_map(cwd, &query, 20));
        }
        _ => {
            let query = args.join(" ");
            print!("{}", repo_map_focus_report(cwd, &query));
        }
    }
    Ok(())
}

fn run_context_checkpoints(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_context::{
        build_context_checkpoint, latest_context_checkpoint, save_context_checkpoint,
    };
    if latest_context_checkpoint(cwd).is_some() && (args.is_empty() || arg(args, 0) == Some("show"))
    {
        if let Some(markdown) = latest_context_checkpoint(cwd) {
            print!("{markdown}");
        }
        return Ok(());
    }
    if arg(args, 0) == Some("build") {
        let goal = args.get(1..).unwrap_or_default().join(" ");
        let goal =
            if goal.trim().is_empty() { "Continue the current task".to_owned() } else { goal };
        let changed = tc_tools::labs::changed_files(cwd).unwrap_or_default();
        let previous = latest_context_checkpoint(cwd);
        let markdown = build_context_checkpoint(
            &goal,
            &["Project rules in .truecode/constraints.toml still apply".to_owned()],
            &changed,
            &[],
            &[],
            previous.as_deref(),
        );
        let path = save_context_checkpoint(cwd, &markdown).map_err(anyhow::Error::msg)?;
        print!("{markdown}");
        println!("\nSaved checkpoint to {}.", path.display());
        return Ok(());
    }
    println!(
        "No context checkpoint yet. Build one with `truecode labs run context-checkpoints build <goal>`."
    );
    Ok(())
}

fn run_negotiation(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_context::{NegotiationLimits, plan_negotiation, record_negotiation};
    let limits = NegotiationLimits { max_rounds: 2, max_messages: 4, max_cost_usd: 1.0 };
    if arg(args, 0) == Some("record") {
        let topic = arg(args, 1).unwrap_or("Review the current change");
        let decision = arg(args, 2).unwrap_or("No decision provided");
        let evidence: Vec<String> = args.get(3..).unwrap_or_default().to_vec();
        let record =
            record_negotiation(cwd, topic, &[], decision, &evidence).map_err(anyhow::Error::msg)?;
        println!("{record}");
        return Ok(());
    }
    let topic = args.join(" ");
    let topic =
        if topic.trim().is_empty() { "Review the current change".to_owned() } else { topic };
    print!("{}", plan_negotiation(&topic, &limits));
    println!(
        "\nRecord a decision with `truecode labs run negotiation-round record <topic> <decision> <evidence...>`."
    );
    Ok(())
}

#[allow(clippy::single_match_else)]
fn run_sandbox_profiles(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_safety::{check_profile_command, load_shell_profile, load_shell_profiles};
    match arg(args, 0) {
        Some("check") => {
            let Some(name) = arg(args, 1) else {
                bail!("usage: truecode labs run sandbox-profiles check <profile> <command...>");
            };
            let command = args[2..].join(" ");
            if command.trim().is_empty() {
                bail!("missing command to check");
            }
            let profile = load_shell_profile(cwd, name).map_err(anyhow::Error::msg)?;
            check_profile_command(&profile, &command).map_err(anyhow::Error::msg)?;
            println!(
                "Profile `{name}` allows `{command}` (network={}, sandbox={:?}). The shell tool wraps it with the OS sandbox when required and refuses if unavailable.",
                profile.network, profile.sandbox
            );
        }
        _ => {
            let profiles = load_shell_profiles(cwd).map_err(anyhow::Error::msg)?;
            println!("Sandboxed shell profiles (Labs):");
            for (name, profile) in profiles {
                println!(
                    "- {name}: sandbox={:?}, network={}, allow prefixes={}, deny patterns={}",
                    profile.sandbox,
                    profile.network,
                    profile.allow.len(),
                    profile.deny.len()
                );
            }
            println!(
                "Use a profile from the shell tool with `profile: \"build-test\"` or check with `labs run sandbox-profiles check <profile> <command>`."
            );
        }
    }
    Ok(())
}

fn run_mcp_firewall(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_mcp::firewall::{McpFirewall, describe_firewall, describe_policy};
    let firewall = McpFirewall::load(cwd).map_err(|err| anyhow::anyhow!("{err}"))?;
    match arg(args, 0) {
        Some("check") => {
            let Some(server) = arg(args, 1) else {
                bail!(
                    "usage: truecode labs run mcp-firewall check <server> <tool> [json-arguments]"
                );
            };
            let Some(tool) = arg(args, 2) else {
                bail!("missing tool name");
            };
            let input: serde_json::Value = match arg(args, 3) {
                Some(raw) => serde_json::from_str(raw).context("arguments must be JSON")?,
                None => serde_json::json!({}),
            };
            let Some(policy) = firewall.policy_for(server) else {
                bail!("denied: no firewall policy for MCP server `{server}` (deny by default)");
            };
            let config = crate::load_mcp_config(cwd)?;
            let server_config = config.servers.get(server);
            let schema = serde_json::json!({"type": "object"});
            match firewall.check_call(server, tool, "", &schema, &input, server_config) {
                Ok(classified) => {
                    println!(
                        "ALLOW mcp__{server}__{tool}: effect={}, max_argument_bytes={} (every MCP call still asks approval)",
                        classified.effect.label(),
                        classified.max_argument_bytes
                    );
                }
                Err(denied) => bail!("DENIED: {denied}"),
            }
            let _ = policy;
        }
        Some("policy") => {
            let Some(server) = arg(args, 1) else {
                bail!("usage: truecode labs run mcp-firewall policy <server>");
            };
            let Some(policy) = firewall.policy_for(server) else {
                bail!("no firewall policy for `{server}` (deny by default)");
            };
            print!("{}", describe_policy(server, policy));
        }
        _ => print!("{}", describe_firewall(&firewall)),
    }
    Ok(())
}

fn run_plugin_trust(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_config::plugin_trust::{
        generate_signing_key, plugin_trust_report, sign_plugin, trust_plugin, verify_plugin,
    };
    match arg(args, 0) {
        Some("keygen") => {
            println!("{}", generate_signing_key());
            println!("Keep this private key secret. It is printed once and not saved.");
        }
        Some("sign") => {
            let Some(dir) = arg(args, 1) else {
                bail!(
                    "usage: truecode labs run plugin-trust sign <plugin-dir> <private-key-hex> [source]"
                );
            };
            let Some(key) = arg(args, 2) else {
                bail!(
                    "missing signing key (64 hex characters); generate one with plugin-trust keygen"
                );
            };
            let folder = resolve_project_path(cwd, dir)?;
            let path = sign_plugin(&folder, key, arg(args, 3)).map_err(anyhow::Error::msg)?;
            println!("Signed plugin: wrote {}", path.display());
        }
        Some("verify") => {
            let Some(dir) = arg(args, 1) else {
                bail!("usage: truecode labs run plugin-trust verify <plugin-dir> [name]");
            };
            let folder = resolve_project_path(cwd, dir)?;
            let name = arg(args, 2).map_or_else(
                || folder.file_name().and_then(|name| name.to_str()).unwrap_or("plugin").to_owned(),
                str::to_owned,
            );
            let report = verify_plugin(cwd, &folder, &name, false).map_err(anyhow::Error::msg)?;
            println!(
                "Plugin `{name}`: {:?}, allowed={}, requires_confirmation={}",
                report.status, report.allowed, report.requires_confirmation
            );
            if !report.warning.is_empty() {
                println!("{}", report.warning);
            }
        }
        Some("trust") => {
            let Some(dir) = arg(args, 1) else {
                bail!(
                    "usage: truecode labs run plugin-trust trust <plugin-dir> [name] [accept-unsigned]"
                );
            };
            let folder = resolve_project_path(cwd, dir)?;
            let name = arg(args, 2).map_or_else(
                || folder.file_name().and_then(|name| name.to_str()).unwrap_or("plugin").to_owned(),
                str::to_owned,
            );
            let accept_unsigned =
                arg(args, 3) == Some("accept-unsigned") || arg(args, 3) == Some("accept_unsigned");
            let report =
                trust_plugin(cwd, &folder, &name, accept_unsigned).map_err(anyhow::Error::msg)?;
            println!("Plugin `{name}`: {:?}, allowed={}", report.status, report.allowed);
            if !report.warning.is_empty() {
                println!("{}", report.warning);
            }
        }
        _ => print!("{}", plugin_trust_report(cwd)),
    }
    Ok(())
}

fn run_vault(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::vault::{decrypt_file, encrypt_file};
    let Some(mode) = arg(args, 0) else {
        bail!(
            "usage: truecode labs run artifact-vault encrypt|decrypt <input> <output> (passphrase via TRUECODE_VAULT_PASSPHRASE)"
        );
    };
    let (Some(input), Some(output)) = (arg(args, 1), arg(args, 2)) else {
        bail!("artifact-vault needs input and output paths");
    };
    let passphrase = std::env::var("TRUECODE_VAULT_PASSPHRASE")
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "set TRUECODE_VAULT_PASSPHRASE (at least 8 characters) for the vault passphrase"
            )
        })?;
    let input_path = resolve_project_path(cwd, input)?;
    let output_raw = Path::new(output);
    if output_raw.is_absolute()
        || output_raw.components().any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("output path `{output}` must stay inside the project root");
    }
    let output_path = cwd.join(output_raw);
    match mode {
        "encrypt" => {
            encrypt_file(&input_path, &output_path, &passphrase).map_err(anyhow::Error::msg)?;
            println!("Encrypted {input} -> {output} (TCVAULT1, ChaCha20-Poly1305 + Argon2id).");
        }
        "decrypt" => {
            decrypt_file(&input_path, &output_path, &passphrase).map_err(anyhow::Error::msg)?;
            println!("Decrypted {input} -> {output}.");
        }
        other => bail!("unknown vault mode `{other}` — use encrypt or decrypt"),
    }
    Ok(())
}

fn run_worktree_task(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_delivery::{finish_task_worktree, list_task_worktrees, start_task_worktree};
    match arg(args, 0) {
        Some("start") => {
            let Some(slug) = arg(args, 1) else {
                bail!("usage: truecode labs run worktree-task start <slug>");
            };
            let task = start_task_worktree(cwd, slug).map_err(anyhow::Error::msg)?;
            println!(
                "Started task worktree `{}` on branch `{}` at {} (branch is never deleted automatically).",
                task.name, task.branch, task.path
            );
        }
        Some("finish") => {
            let Some(slug) = arg(args, 1) else {
                bail!("usage: truecode labs run worktree-task finish <slug> [force]");
            };
            let force = arg(args, 2) == Some("force") || arg(args, 2) == Some("--force");
            finish_task_worktree(cwd, slug, force).map_err(anyhow::Error::msg)?;
            println!("Removed task worktree `{slug}`; its branch was kept.");
        }
        _ => {
            let tasks = list_task_worktrees(cwd);
            if tasks.is_empty() {
                println!("No task worktrees recorded.");
            }
            for task in tasks {
                println!(
                    "- {} branch={} path={} status={}",
                    task.name, task.branch, task.path, task.status
                );
            }
        }
    }
    Ok(())
}

fn run_rollback_timeline(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_safety::{restore_preview, rollback_timeline_report};
    match arg(args, 0) {
        Some("preview") => {
            let Some(seq_raw) = arg(args, 1) else {
                bail!("usage: truecode labs run rollback-timeline preview <checkpoint-seq>");
            };
            let seq: u64 = seq_raw.parse().context("checkpoint sequence must be a number")?;
            print!("{}", restore_preview(cwd, seq).map_err(anyhow::Error::msg)?);
        }
        Some("restore") => {
            let Some(seq_raw) = arg(args, 1) else {
                bail!("usage: truecode labs run rollback-timeline restore <checkpoint-seq> --yes");
            };
            let seq: u64 = seq_raw.parse().context("checkpoint sequence must be a number")?;
            if !args.iter().any(|value| value == "--yes") {
                print!("{}", restore_preview(cwd, seq).map_err(anyhow::Error::msg)?);
                bail!(
                    "restore not applied: previewed affected files only; pass --yes to restore this checkpoint"
                );
            }
            let Some((session_dir, entry)) =
                tc_agent::checkpoint::find_checkpoint(cwd, seq).map_err(anyhow::Error::msg)?
            else {
                bail!("checkpoint {seq} was not found in any session log");
            };
            tc_agent::checkpoint::restore(&session_dir, cwd, &entry).map_err(anyhow::Error::msg)?;
            let mut log = tc_agent::SessionLog::reopen(&session_dir);
            log.append(tc_core::EventKind::Reverted {
                path: entry.path.clone(),
                checkpoint_seq: seq,
            });
            println!(
                "Restored {} to checkpoint {seq}. Local commits were not rewritten; use git explicitly for that.",
                entry.path
            );
        }
        _ => print!("{}", rollback_timeline_report(cwd)),
    }
    Ok(())
}

#[allow(clippy::single_match_else)]
fn run_task_recipes(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_delivery::{list_recipes, load_recipe, render_recipe_plan, validate_recipe};
    match arg(args, 0) {
        Some("show" | "plan" | "validate" | "run") => {
            let Some(name) = arg(args, 1) else {
                bail!("usage: truecode labs run task-recipes show|validate|run <name>");
            };
            let mode = arg(args, 0).unwrap_or("show");
            let recipe = load_recipe(cwd, name).map_err(anyhow::Error::msg)?;
            let effective = tc_tools::ToolSet::for_mode(tc_tools::PermissionMode::ReadOnly);
            let allowed: Vec<String> =
                effective.tools().iter().map(|tool| tool.name().to_owned()).collect();
            validate_recipe(&recipe, &allowed).map_err(anyhow::Error::msg)?;
            print!("{}", render_recipe_plan(&recipe));
            if mode == "run" {
                println!(
                    "\nRecipe validated against read-only tools. Effectful steps still need explicit approval; run the prompts in an interactive write/full session or use the listed checks. No step was auto-approved."
                );
            }
        }
        _ => {
            let names = list_recipes(cwd);
            if names.is_empty() {
                println!("No recipes found under .truecode/recipes/.");
            } else {
                println!("Task recipes (Labs):");
                for name in names {
                    println!("- {name}");
                }
            }
        }
    }
    Ok(())
}

fn run_blood_scripts(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_safety::{check_blood_script_allowed, list_blood_scripts, run_blood_script};
    match arg(args, 0) {
        Some("run") => {
            let Some(name) = arg(args, 1) else {
                bail!("usage: truecode labs run blood-scripts run <name> <input-file>");
            };
            let Some(input_path) = arg(args, 2) else {
                bail!("missing input file for Blood script");
            };
            let raw = std::fs::read_to_string(resolve_project_path(cwd, input_path)?)?;
            print!("{}", run_blood_script(cwd, name, &raw).map_err(anyhow::Error::msg)?);
        }
        Some("check") => {
            let Some(name) = arg(args, 1) else {
                bail!("usage: truecode labs run blood-scripts check <name>");
            };
            let path = check_blood_script_allowed(cwd, name).map_err(anyhow::Error::msg)?;
            println!(
                "Blood script `{name}` is listed in labs.blood_scripts at {}.",
                path.display()
            );
        }
        _ => {
            let scripts = list_blood_scripts(cwd);
            if scripts.is_empty() {
                println!("No .blood scripts found under .truecode/labs/.");
            } else {
                println!(
                    "Blood scripts (must also be listed in settings.json labs.blood_scripts):"
                );
                for name in scripts {
                    let allowed = check_blood_script_allowed(cwd, &name).is_ok();
                    println!("- {name} [{}]", if allowed { "listed" } else { "not listed" });
                }
            }
        }
    }
    Ok(())
}

fn run_agent_replay(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_agent::replay::{list_replays, record_replay_fixture, render_replay_report};
    match arg(args, 0) {
        Some("record") => {
            let Some(session) = arg(args, 1) else {
                bail!("usage: truecode labs run agent-replay record <session-id>");
            };
            let path = record_replay_fixture(cwd, session).map_err(anyhow::Error::msg)?;
            println!("Recorded redacted replay fixture at {}.", path.display());
        }
        Some("show") => {
            let Some(session) = arg(args, 1) else {
                bail!("usage: truecode labs run agent-replay show <session-id>");
            };
            print!("{}", render_replay_report(cwd, session).map_err(anyhow::Error::msg)?);
        }
        _ => {
            let replays = list_replays(cwd);
            if replays.is_empty() {
                println!("No replay fixtures recorded yet under .truecode/replays/.");
            } else {
                println!("Replay fixtures:");
                for name in replays {
                    println!("- {name}");
                }
            }
        }
    }
    Ok(())
}

fn run_palette(cwd: &Path, args: &[String]) {
    use tc_tools::labs_delivery::filter_commands;
    let items: Vec<(String, String)> = vec![
        ("/help".to_owned(), "Show commands, keys and topics".to_owned()),
        (
            "/settings".to_owned(),
            "Open theme, model, context, LSP, security and repair settings".to_owned(),
        ),
        ("/model".to_owned(), "Pick a model".to_owned()),
        ("/context".to_owned(), "Show the live context report".to_owned()),
        ("/diff-review".to_owned(), "Split diff review with hunk decisions (Labs)".to_owned()),
        ("/compact".to_owned(), "Summarise the conversation".to_owned()),
        ("/undo".to_owned(), "Revert the last change true-code made".to_owned()),
        ("/worktrees".to_owned(), "Open the worktree switcher (Labs)".to_owned()),
        ("/timeline".to_owned(), "Open the proof timeline (Labs)".to_owned()),
        ("/errors".to_owned(), "Open the inline error drawer (Labs)".to_owned()),
    ];
    let query = args.join(" ");
    for (command, description) in filter_commands(&query, &items) {
        println!("{command:<16} {description}");
    }
    let _ = cwd;
}

fn run_error_drawer(cwd: &Path, args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_delivery::explain_error_output;
    let output = if let Some(first) = arg(args, 0) {
        let candidate = resolve_project_path(cwd, first).ok().filter(|path| path.is_file());
        match candidate {
            Some(path) => std::fs::read_to_string(path)?,
            None => args.join(" "),
        }
    } else {
        let Some(events) = latest_events_path(cwd) else {
            println!("No error output given and no session log found.");
            return Ok(());
        };
        std::fs::read_to_string(events).unwrap_or_default()
    };
    let explanation = explain_error_output(&output);
    println!("Error drawer (read-only):");
    println!("  headline: {}", explanation.headline);
    println!("  first error: {}", explanation.first_error.as_deref().unwrap_or("(none parsed)"));
    for (file, line) in explanation.locations {
        println!("  likely location: {file}:{line}");
    }
    println!("Retry needs normal approval and budget confirmation; nothing was re-run.");
    Ok(())
}

fn run_cost_heatbar(args: &[String]) -> anyhow::Result<()> {
    use tc_tools::labs_delivery::project_session_cost;
    if let (Some(spent), Some(turns)) = (arg(args, 0), arg(args, 1)) {
        let spent: f64 = spent.parse().context("spent USD must be a number")?;
        let turns: usize = turns.parse().context("turns must be a number")?;
        let planned: usize = arg(args, 2)
            .map(str::parse)
            .transpose()
            .context("planned turns must be a number")?
            .unwrap_or(turns.max(1) * 2);
        let projected = project_session_cost(spent, turns, planned);
        println!(
            "Estimated session cost projection (estimate only, limits are never changed automatically): ${projected:.4} after {planned} turns ({spent:.4} spent across {turns} turns)."
        );
    } else {
        println!(
            "Session cost heat bar is shown beside the transcript in the TUI when Labs cost-heatbar is enabled; press `b` to edit the session budget. Projection is an estimate."
        );
    }
    Ok(())
}

/// Handles the wave-2 Labs ids. Returns `Ok(false)` for ids handled elsewhere.
#[allow(clippy::too_many_lines)]
pub(crate) fn run_lab_feature(cwd: &Path, feature: &str, args: &[String]) -> anyhow::Result<bool> {
    match feature {
        "transcript-minimap" => {
            println!(
                "Transcript minimap is a read-only TUI view (Labs transcript-minimap): right-edge markers for turns, changes, failures and pending approvals, jump with Ctrl+Up/Down. Open the TUI and use /help for keys."
            );
            Ok(true)
        }
        "split-diff" => {
            run_split_diff(cwd, args)?;
            Ok(true)
        }
        "workflow-palette" => {
            run_palette(cwd, args);
            Ok(true)
        }
        "proof-timeline" => {
            print_session_timeline(cwd)?;
            Ok(true)
        }
        "focus-mode" => {
            println!(
                "Focus mode is toggled in the TUI (F6 or /focus) when Labs focus-mode is enabled. History is dimmed; pending approvals, warnings and the last proof stay visible."
            );
            Ok(true)
        }
        "cost-heatbar" => {
            run_cost_heatbar(args)?;
            Ok(true)
        }
        "approval-queue" => {
            println!(
                "Approval queue (Labs approval-queue) groups pending approvals by task in the TUI. Decisions stay one by one; there is no bulk approve-all for write or execute effects."
            );
            Ok(true)
        }
        "worktree-switcher" => {
            if let Some(text) = git_text(cwd, &["worktree", "list", "--porcelain"]) {
                println!("Git worktrees (switch in the TUI with /worktrees):\n{text}");
            } else {
                println!("No git worktree information available in this folder.");
            }
            Ok(true)
        }
        "accessible-mode" => {
            println!(
                "Accessible mode is toggled in the TUI (F10 or /accessible) when Labs accessible-mode is enabled: ASCII glyphs, text status labels, reduced motion and linear transcript output. Purely presentational."
            );
            Ok(true)
        }
        "error-drawer" => {
            run_error_drawer(cwd, args)?;
            Ok(true)
        }
        "episodic-memory" => {
            run_episodic_memory(cwd, args)?;
            Ok(true)
        }
        "negotiation-round" => {
            run_negotiation(cwd, args)?;
            Ok(true)
        }
        "agent-replay" => {
            run_agent_replay(cwd, args)?;
            Ok(true)
        }
        "repo-map-focus" => {
            run_repo_map_focus(cwd, args)?;
            Ok(true)
        }
        "context-checkpoints" => {
            run_context_checkpoints(cwd, args)?;
            Ok(true)
        }
        "sandbox-profiles" => {
            run_sandbox_profiles(cwd, args)?;
            Ok(true)
        }
        "mcp-firewall" => {
            run_mcp_firewall(cwd, args)?;
            Ok(true)
        }
        "plugin-trust" => {
            run_plugin_trust(cwd, args)?;
            Ok(true)
        }
        "artifact-vault" => {
            run_vault(cwd, args)?;
            Ok(true)
        }
        "worktree-task" => {
            run_worktree_task(cwd, args)?;
            Ok(true)
        }
        "watch-budget" => {
            run_watch(cwd, args)?;
            Ok(true)
        }
        "rollback-timeline" => {
            run_rollback_timeline(cwd, args)?;
            Ok(true)
        }
        "task-recipes" => {
            run_task_recipes(cwd, args)?;
            Ok(true)
        }
        "claude-hook-bridge" => {
            print!("{}", tc_tools::labs_safety::claude_hook_bridge_report(cwd));
            Ok(true)
        }
        "blood-scripts" => {
            run_blood_scripts(cwd, args)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}
