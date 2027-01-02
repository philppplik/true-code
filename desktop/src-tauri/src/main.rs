//! true-code desktop backend.
//!
//! One Tauri command (`api`) dispatches every action to the same engine crates
//! the CLI and TUI use: `tc-config`, `tc-providers`, `tc-tools`, `tc-mcp` and
//! `tc-agent`. Nothing about the agent loop is reimplemented here; this file is
//! the adapter that turns engine events into JSON and approval requests into
//! promises the window can answer.
//!
//! Streaming: agent events are emitted as `agent-event`; approval requests as
//! `approval-request` with an id the frontend answers through `api("approval")`.
//! The run-state event says whether a turn is in flight.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tc_agent::{
    Agent, AgentEvent, AgentSetup, ApprovalRequest, Approver, Decision, FinishReason,
    PermissionMode, Profile, Proof, Question, SessionLog,
};
use tc_config::{catalog, Config};
use tc_core::{Cost, EventKind, SessionId, Usage};
use tc_tools::{Effect, Ledger, Risk, ToolContext, ToolSet};
use tokio::sync::{mpsc, oneshot};

// ------------------------------------------------------------------ helpers

fn sp(params: &Value, key: &str) -> String {
    params.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}
fn bp(params: &Value, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn json_of<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn default_cwd() -> PathBuf {
    if let Some(arg) = std::env::args().nth(1) {
        let path = PathBuf::from(arg);
        if path.is_dir() {
            return path;
        }
    }
    for key in ["TRUECODE_WORKSPACE", "HOME", "USERPROFILE"] {
        if let Ok(value) = std::env::var(key) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return path;
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn clip_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((index, _)) => format!("{}\n… [truncated]", &text[..index]),
        None => text.to_owned(),
    }
}

const BUILTIN_COMMANDS: &[(&str, &str)] = &[
    ("/undo", "revert the last change true-code made"),
    ("/compact", "summarise the conversation to free context"),
    ("/handoff", "write a session summary to a file"),
    ("/model", "show the model; /model <id> switches"),
    ("/theme", "show the theme; /theme <name> switches"),
    ("/settings", "themes, colours, style and the boot intro"),
    ("/about", "about true-code, the developer and licenses"),
    ("/help", "list every command"),
];

const CONSTRAINTS_TEMPLATE: &str = r##"# Project rules for true-code.
#
# Checked mechanically before any change is applied, and restated to the model
# on every request. Uncomment what you actually want; everything starts off.
#
# Keep the list short. Every rule costs context on every request.

# [[constraint]]
# description = "No unwrap() or expect() outside tests"
# forbid_added = '\\.(unwrap|expect)\\('
# in_files = ["**/src/**/*.rs"]
# except_files = ["**/tests/**"]

# [[constraint]]
# description = "Do not change CI as a side effect of another task"
# forbid_files = [".github/workflows/**"]

# [[constraint]]
# description = "Never publish or force-push from an agent session"
# forbid_command = 'npm publish|cargo publish|git push\\s+.*--force'

# --- Sent to the model, NOT checked ----------------------------------------
# [[reminder]]
# text = "Comments explain why, not what."
"##;

// ------------------------------------------------------------------ state

struct Inner {
    cwd: PathBuf,
    config: Config,
    agent: Option<Arc<tokio::sync::Mutex<Agent>>>,
    session_id: Option<String>,
    session_path: Option<PathBuf>,
    mode: PermissionMode,
    teaching: bool,
    run: Option<tokio::task::JoinHandle<()>>,
    running: bool,
    spent: Cost,
    usage: Usage,
    question: Option<Question>,
    todos: Vec<tc_tools::TodoItem>,
}

#[derive(Clone)]
struct Shared {
    inner: Arc<tokio::sync::Mutex<Inner>>,
    pending: Arc<std::sync::Mutex<HashMap<String, oneshot::Sender<Decision>>>>,
    counter: Arc<AtomicU64>,
    app: AppHandle,
}

/// Routes an approval request to the window and awaits the answer.
///
/// Silence is a refusal: if the window closes or the request is aborted, the
/// receiver is dropped and the agent gets `Deny`.
#[derive(Debug)]
struct UiApprover {
    app: AppHandle,
    pending: Arc<std::sync::Mutex<HashMap<String, oneshot::Sender<Decision>>>>,
    counter: Arc<AtomicU64>,
}

#[async_trait]
impl Approver for UiApprover {
    async fn approve(&self, request: &ApprovalRequest) -> Decision {
        let id = format!("approval-{}", self.counter.fetch_add(1, Ordering::SeqCst) + 1);
        let (tx, rx) = oneshot::channel();
        {
            let Ok(mut guard) = self.pending.lock() else {
                return Decision::Deny;
            };
            guard.insert(id.clone(), tx);
        }
        let _ = self.app.emit("approval-request", approval_json(&id, request));
        rx.await.unwrap_or(Decision::Deny)
    }
}

// ------------------------------------------------------------------ serialisation

fn usage_json(u: Usage) -> Value {
    json!({
        "input_tokens": u.input_tokens,
        "output_tokens": u.output_tokens,
        "cache_read_tokens": u.cache_read_tokens,
        "cache_write_tokens": u.cache_write_tokens,
        "total_input": u.total_input(),
        "cache_hit_rate": u.cache_hit_rate(),
    })
}

fn violation_json(v: &tc_tools::Violation) -> Value {
    json!({ "description": v.description, "evidence": v.evidence, "summary": v.summary() })
}

fn proof_json(p: &Proof) -> Value {
    let verdict = p.verdict();
    json!({
        "verdict": verdict.label(),
        "alarming": verdict.is_alarming(),
        "advice": verdict.advice(),
        "changed": p.changed,
        "checks": p.checks.iter().map(|c| json!({
            "command": c.command,
            "kind": c.kind.label(),
            "exit_code": c.exit_code,
            "ok": c.passed(),
        })).collect::<Vec<_>>(),
        "violations": p.violations.iter().map(violation_json).collect::<Vec<_>>(),
    })
}

fn finish_reason_json(reason: &FinishReason) -> Value {
    let kind = match reason {
        FinishReason::Completed => "completed",
        FinishReason::TurnLimit => "turn_limit",
        FinishReason::BudgetExhausted => "budget_exhausted",
        FinishReason::Loop { .. } => "loop",
        FinishReason::OutputTruncated => "output_truncated",
        FinishReason::Declined => "declined",
    };
    json!({ "kind": kind, "message": reason.message() })
}

fn agent_event_json(event: &AgentEvent) -> Value {
    match event {
        AgentEvent::Started { model } => json!({ "type": "started", "model": model }),
        AgentEvent::Text { text } => json!({ "type": "text", "text": text }),
        AgentEvent::ToolStarted { tool, summary } => {
            json!({ "type": "tool_started", "tool": tool, "summary": summary })
        }
        AgentEvent::ToolDeclined { tool, summary } => {
            json!({ "type": "tool_declined", "tool": tool, "summary": summary })
        }
        AgentEvent::ToolFinished { tool, is_error } => {
            json!({ "type": "tool_finished", "tool": tool, "is_error": is_error })
        }
        AgentEvent::TurnCompleted { usage, cost } => json!({
            "type": "turn_completed",
            "usage": usage_json(*usage),
            "cost": { "usd": cost.usd, "display": cost.display() },
        }),
        AgentEvent::Asked { question } => {
            json!({ "type": "asked", "question": json_of(question.as_ref()) })
        }
        AgentEvent::Proven { proof } => json!({ "type": "proven", "proof": proof_json(proof) }),
        AgentEvent::Finished { reason } => {
            json!({ "type": "finished", "reason": finish_reason_json(reason) })
        }
        AgentEvent::Plan { todos } => json!({ "type": "plan", "todos": json_of(todos) }),
        AgentEvent::Notice { text } => json!({ "type": "notice", "text": text }),
        AgentEvent::Failed { message } => json!({ "type": "failed", "message": message }),
    }
}

fn approval_json(id: &str, request: &ApprovalRequest) -> Value {
    let effect = match &request.effect {
        Effect::ReadOnly => json!({ "type": "read_only" }),
        Effect::Write(diff) => json!({
            "type": "write",
            "path": diff.path,
            "kind": match diff.kind { tc_tools::ChangeKind::Create => "create", tc_tools::ChangeKind::Modify => "modify" },
            "text": diff.text,
            "added": diff.added,
            "removed": diff.removed,
        }),
        Effect::Execute { command, risk } => {
            let (level, reason) = match risk {
                Risk::Normal => ("normal", Value::Null),
                Risk::High { reason } => ("high", json!(reason)),
            };
            json!({ "type": "execute", "command": command, "risk": level, "reason": reason })
        }
        Effect::Fetch { url } => json!({ "type": "fetch", "url": url }),
    };
    json!({
        "id": id,
        "tool": request.tool,
        "summary": request.summary(),
        "breaks_rule": request.breaks_a_rule(),
        "violations": request.violations.iter().map(violation_json).collect::<Vec<_>>(),
        "effect": effect,
    })
}

fn resolved_theme_json(theme: &tc_config::ResolvedTheme) -> Value {
    json!({
        "name": theme.name,
        "description": theme.description,
        "accent": theme.accent.hex(),
        "accent_alt": theme.accent_alt.hex(),
        "mint": theme.mint.hex(),
        "warn": theme.warn.hex(),
        "danger": theme.danger.hex(),
        "text": theme.text.hex(),
        "muted": theme.muted.hex(),
        "border": theme.border.hex(),
        "surface": theme.surface.hex(),
        "on_accent": theme.on_accent.hex(),
        "logo": theme.logo.hex(),
        "background": theme.background.map(|c| c.hex()),
        "border_style": theme.border_style,
        "glyphs": theme.glyphs,
        "bold": theme.bold,
        "italic": theme.italic,
        "logo_style": theme.logo_style,
    })
}

fn config_json(config: &Config, cwd: &Path) -> Value {
    json!({
        "provider": config.provider,
        "model": config.model,
        "base_url": config.base_url,
        "api_style": config.api_style,
        "has_custom_key_env": config.api_key_env.as_deref().is_some_and(|s| !s.trim().is_empty()),
        "budget": {
            "session_limit_usd": config.budget.session_limit_usd,
            "warn_at_percent": config.budget.warn_at_percent,
        },
        "system_prompt": config.system_prompt,
        "theme": json_of(&config.theme),
        "boot": json_of(&config.boot),
        "user_config_path": tc_config::user_config_path().map(|p| p.display().to_string()),
        "project_config_path": cwd.join(".truecode").join("config.toml").display().to_string(),
    })
}

fn model_json(config: &Config) -> Value {
    match config.model_info() {
        Ok(info) => json!({
            "id": info.id,
            "api_model": info.api_model,
            "vendor_id": info.vendor.id,
            "vendor_name": info.vendor.name,
            "base_url": info.base_url,
            "protocol": info.protocol.label(),
            "context_window": info.context_window,
            "price": info.price.map(|p| json!({
                "input_per_mtok": p.input_per_mtok,
                "output_per_mtok": p.output_per_mtok,
                "cached_input_per_mtok": p.cached_input_per_mtok,
                "cache_write_per_mtok": p.cache_write_per_mtok,
            })),
        }),
        Err(err) => json!({ "error": err.to_string() }),
    }
}

fn provider_entries(config: &Config) -> Value {
    let entries: Vec<Value> = catalog::VENDORS
        .iter()
        .map(|vendor| {
            let override_env = if vendor.id == config.provider {
                config.api_key_env.as_deref().map(str::trim).filter(|s| !s.is_empty())
            } else {
                None
            };
            let found = match override_env {
                Some(name) => tc_config::secrets::find_with_env(vendor, name),
                None => tc_config::secrets::find(vendor),
            };
            json!({
                "id": vendor.id,
                "name": vendor.name,
                "kind": vendor.kind.label(),
                "base_url": vendor.base_url,
                "signup_url": vendor.signup_url,
                "default_model": vendor.default_model,
                "accepts_any_model": vendor.accepts_any_model,
                "key_required": vendor.key_required,
                "local": vendor.local,
                "has_key": found.is_some(),
                "source": found.map(|(_, source)| source.label()),
                "active": vendor.id == config.provider,
            })
        })
        .collect();
    Value::Array(entries)
}

fn themes_entries(cwd: &Path, active: &str) -> Value {
    let entries: Vec<Value> = tc_config::theme::list_themes(cwd)
        .into_iter()
        .map(|entry| {
            json!({
                "name": entry.name,
                "description": entry.description,
                "accent": entry.accent,
                "builtin": entry.builtin,
                "active": entry.name == active,
            })
        })
        .collect();
    Value::Array(entries)
}

fn tools_json() -> Value {
    let mut modes = Vec::new();
    for (label, mode) in [
        ("read-only", PermissionMode::ReadOnly),
        ("write", PermissionMode::Write),
        ("full", PermissionMode::Full),
    ] {
        let set = ToolSet::for_mode(mode);
        let tools: Vec<Value> = set
            .tools()
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name(),
                    "description": tool.description(),
                    "read_only": tool.is_read_only(),
                })
            })
            .collect();
        modes.push(json!({ "mode": label, "tools": tools }));
    }
    Value::Array(modes)
}

fn state_json(inner: &Inner) -> Value {
    let cwd = &inner.cwd;
    let config = &inner.config;
    let resolved = config.resolved_theme(cwd);
    json!({
        "app": {
            "name": "true-code",
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "tagline": tc_config::about::TAGLINE,
        },
        "cwd": cwd.display().to_string(),
        "cwd_name": cwd.file_name().and_then(|n| n.to_str()).unwrap_or("project"),
        "config": config_json(config, cwd),
        "model": model_json(config),
        "providers": provider_entries(config),
        "themes": themes_entries(cwd, &config.theme.name),
        "resolved_theme": resolved_theme_json(&resolved),
        "tools": tools_json(),
        "builtin_commands": BUILTIN_COMMANDS.iter().map(|(name, desc)| json!({"name": name, "description": desc})).collect::<Vec<_>>(),
        "paths": {
            "user_config": tc_config::user_config_path().map(|p| p.display().to_string()),
            "project_config": cwd.join(".truecode").join("config.toml").display().to_string(),
            "sessions": cwd.join(".truecode").join("sessions").display().to_string(),
            "theme_dirs": tc_config::theme::theme_dirs(cwd).iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "user_themes": tc_config::theme::user_theme_dir().map(|p| p.display().to_string()),
        },
        "session": {
            "active": inner.agent.is_some(),
            "id": inner.session_id,
            "path": inner.session_path.as_ref().map(|p| p.display().to_string()),
            "mode": inner.mode.label(),
            "teaching": inner.teaching,
            "running": inner.running,
            "spent_usd": inner.spent.usd,
            "usage": usage_json(inner.usage),
            "question": inner.question.as_ref().map(json_of),
            "todos": json_of(&inner.todos),
        },
    })
}

// ------------------------------------------------------------------ agent plumbing

struct BuiltSession {
    agent: Agent,
    id: String,
    path: Option<PathBuf>,
    warnings: Vec<String>,
}

async fn build_agent(
    shared: &Shared,
    config: &Config,
    cwd: &Path,
    mode: PermissionMode,
    teaching: bool,
) -> Result<BuiltSession, (String, String)> {
    let info = config.model_info().map_err(|err| ("config".to_owned(), err.to_string()))?;
    let api_key = config.api_key().map_err(|err| {
        let code = match err {
            tc_config::ConfigError::MissingApiKey(_) => "missing_key",
            _ => "config",
        };
        (code.to_owned(), err.to_string())
    })?;

    let provider: Arc<dyn tc_providers::Provider> =
        Arc::from(tc_providers::provider_for(info, api_key));

    let mut tools = ToolSet::for_mode(mode);
    let skills = tc_tools::SkillTool::load(cwd);
    if !skills.is_empty() {
        tools.extend(vec![Box::new(skills)]);
    }

    let mut warnings = Vec::new();
    let mcp_config =
        tc_mcp::McpConfig::load(cwd).map_err(|err| ("mcp".to_owned(), err.to_string()))?;
    if !mcp_config.servers.is_empty() {
        let mcp = tc_mcp::connect(&mcp_config).await;
        for failure in &mcp.failures {
            warnings.push(failure.to_string());
        }
        tools.extend(mcp.tools);
    }

    let instructions = tc_config::instructions::load(cwd);
    let ledger = Ledger::load(cwd).map_err(|err| ("rules".to_owned(), err.to_string()))?;
    let hooks =
        tc_agent::HookSet::load(cwd).map_err(|err| ("hooks".to_owned(), err.to_string()))?;
    let profile = Profile::load(cwd).unwrap_or_default();
    let log = SessionLog::create(cwd, SessionId::new());
    let id = log.id().to_string();
    let path = log.path().map(Path::to_path_buf);

    let approver: Arc<dyn Approver> = Arc::new(UiApprover {
        app: shared.app.clone(),
        pending: shared.pending.clone(),
        counter: shared.counter.clone(),
    });

    let setup = AgentSetup {
        provider,
        hooks,
        tools,
        tool_ctx: ToolContext::new(cwd),
        ledger,
        log,
        approver,
        mode,
        teaching,
        profile,
        instructions: instructions.text,
    };
    Ok(BuiltSession { agent: Agent::new(setup, config), id, path, warnings })
}

async fn ensure_agent(shared: &Shared) -> Result<(), (String, String)> {
    let (needed, cwd, config, mode, teaching) = {
        let inner = shared.inner.lock().await;
        (inner.agent.is_none(), inner.cwd.clone(), inner.config.clone(), inner.mode, inner.teaching)
    };
    if !needed {
        return Ok(());
    }
    let built = build_agent(shared, &config, &cwd, mode, teaching).await?;
    let mut inner = shared.inner.lock().await;
    if inner.agent.is_none() {
        inner.agent = Some(Arc::new(tokio::sync::Mutex::new(built.agent)));
        inner.session_id = Some(built.id);
        inner.session_path = built.path;
        inner.spent = Cost::default();
        inner.usage = Usage::default();
        inner.question = None;
        inner.todos.clear();
    }
    Ok(())
}

enum Work {
    Prompt(String),
    Compact,
}

async fn spawn_work(shared: &Shared, work: Work) -> Result<(), String> {
    if shared.inner.lock().await.running {
        return Err("busy".to_owned());
    }
    let agent = { shared.inner.lock().await.agent.clone() };
    let Some(agent) = agent else {
        return Err("no session".to_owned());
    };

    let (tx, mut rx) = mpsc::channel::<AgentEvent>(256);
    shared.inner.lock().await.running = true;
    let _ = shared.app.emit("run-state", json!({ "running": true }));

    let fwd_inner = shared.inner.clone();
    let fwd_app = shared.app.clone();
    let forwarder = tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            match &event {
                AgentEvent::TurnCompleted { usage, cost } => {
                    let mut inner = fwd_inner.lock().await;
                    inner.usage = inner.usage.saturating_add(*usage);
                    inner.spent = inner.spent.add(*cost);
                }
                AgentEvent::Asked { question } => {
                    fwd_inner.lock().await.question = Some((**question).clone());
                }
                AgentEvent::Plan { todos } => {
                    fwd_inner.lock().await.todos = todos.clone();
                }
                _ => {}
            }
            let _ = fwd_app.emit("agent-event", agent_event_json(&event));
        }
    });

    let run_inner = shared.inner.clone();
    let run_app = shared.app.clone();
    let task = tokio::spawn(async move {
        {
            let mut guard = agent.lock().await;
            match work {
                Work::Prompt(prompt) => guard.run(&prompt, &tx).await,
                Work::Compact => {
                    let _ = guard.compact(&tx).await;
                }
            }
        }
        drop(tx);
        let _ = forwarder.await;
        run_inner.lock().await.running = false;
        let _ = run_app.emit("run-state", json!({ "running": false }));
    });
    shared.inner.lock().await.run = Some(task);
    Ok(())
}

async fn undo_action(shared: &Shared) -> Result<String, String> {
    let (agent, cwd) = {
        let inner = shared.inner.lock().await;
        (inner.agent.clone(), inner.cwd.clone())
    };
    if let Some(agent) = agent {
        match agent.lock().await.undo_last() {
            Ok(text) => Ok(text),
            Err(err) => Err(err.to_string()),
        }
    } else {
        undo_standalone(&cwd)
    }
}

fn undo_standalone(cwd: &Path) -> Result<String, String> {
    let session_dir = tc_agent::checkpoint::newest_session(cwd).map_err(|e| e.to_string())?;
    let events = session_dir.join("events.jsonl");
    let Some(entry) = tc_agent::checkpoint::last_undoable(&events).map_err(|e| e.to_string())?
    else {
        return Err("Nothing to undo in this project.".to_owned());
    };
    tc_agent::checkpoint::restore(&session_dir, cwd, &entry).map_err(|e| e.to_string())?;
    let mut log = SessionLog::reopen(&session_dir);
    log.append(EventKind::Reverted { path: entry.path.clone(), checkpoint_seq: entry.seq });
    Ok(match entry.backup {
        Some(_) => format!("Reverted {}.", entry.path),
        None => format!("Removed {}, which true-code had created.", entry.path),
    })
}

fn help_text(cwd: &Path) -> String {
    let mut out = String::from("Commands:\n");
    for (name, description) in BUILTIN_COMMANDS {
        out.push_str(&format!("  {name:<10} {description}\n"));
    }
    if let Ok(commands) = tc_agent::commands::load(cwd) {
        if !commands.is_empty() {
            out.push_str("\nThis project's commands:\n");
            for command in commands {
                out.push_str(&format!("  {}\n", command.summary()));
            }
        }
    }
    out
}

// ------------------------------------------------------------------ config files

fn write_project_config(cwd: &Path, params: &Value) -> Result<(), String> {
    let path = cwd.join(".truecode").join("config.toml");
    let mut table: toml::Table = match std::fs::read_to_string(&path) {
        Ok(raw) => {
            toml::from_str(&raw).map_err(|err| format!("{} is invalid: {err}", path.display()))?
        }
        Err(_) => toml::Table::new(),
    };
    for key in ["provider", "model"] {
        if let Some(value) = params.get(key).and_then(Value::as_str) {
            table.insert(key.to_owned(), toml::Value::String(value.to_owned()));
        }
    }
    for key in ["base_url", "api_style", "api_key_env", "system_prompt"] {
        if let Some(value) = params.get(key) {
            match value.as_str().map(str::trim) {
                Some(text) if !text.is_empty() => {
                    table.insert(key.to_owned(), toml::Value::String(text.to_owned()));
                }
                _ => {
                    table.remove(key);
                }
            }
        }
    }
    if let Some(budget) = params.get("budget") {
        let mut section = toml::Table::new();
        if let Some(limit) = budget.get("session_limit_usd").and_then(Value::as_f64) {
            section.insert("session_limit_usd".to_owned(), toml::Value::Float(limit));
        }
        if let Some(warn) = budget.get("warn_at_percent").and_then(Value::as_u64) {
            section.insert("warn_at_percent".to_owned(), toml::Value::Integer(warn as i64));
        }
        if !section.is_empty() {
            table.insert("budget".to_owned(), toml::Value::Table(section));
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot create {}: {err}", parent.display()))?;
    }
    let body = toml::to_string_pretty(&table).map_err(|err| err.to_string())?;
    std::fs::write(&path, body).map_err(|err| format!("Cannot write {}: {err}", path.display()))
}

const EDITABLE_FILES: &[&str] = &[
    ".truecode/constraints.toml",
    ".truecode/config.toml",
    ".truecode/hooks.toml",
    ".truecode/mcp.toml",
    "TRUECODE.md",
    "AGENTS.md",
    "CLAUDE.md",
];

fn safe_project_file(cwd: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = rel.replace('\\', "/");
    if rel.contains("..") || rel.starts_with('/') || rel.contains(':') {
        return Err("That path is not allowed.".to_owned());
    }
    let editable = EDITABLE_FILES.contains(&rel.as_str())
        || (rel.starts_with(".truecode/themes/")
            && rel.ends_with(".toml")
            && rel.matches('/').count() == 2);
    let readable = editable
        || (rel.starts_with(".truecode/skills/") && rel.ends_with("/SKILL.md"))
        || (rel.starts_with(".truecode/commands/")
            && rel.ends_with(".md")
            && rel.matches('/').count() == 2);
    if !readable {
        return Err("This file is not part of the project configuration.".to_owned());
    }
    Ok(cwd.join(rel))
}

// ------------------------------------------------------------------ project inspection

fn sessions_json(cwd: &Path) -> Value {
    let dir = cwd.join(".truecode").join("sessions");
    let Ok(read) = std::fs::read_dir(&dir) else {
        return json!([]);
    };
    let mut rows: Vec<(u64, Value)> = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let events_path = path.join("events.jsonl");
        let Ok(raw) = std::fs::read_to_string(&events_path) else {
            continue;
        };
        let events: Vec<tc_core::Event> =
            raw.lines().filter_map(|line| tc_core::Event::from_jsonl(line).ok()).collect();
        if events.is_empty() {
            continue;
        }
        let id = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_owned();
        let mut model = String::new();
        let mut title = String::new();
        let (mut user, mut assistant, mut tools, mut checkpoints, mut reverted, mut errors) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        let mut spent = 0.0_f64;
        for event in &events {
            match &event.kind {
                EventKind::SessionStarted { model: m, .. } => m.clone_into(&mut model),
                EventKind::UserMessage { content } => {
                    user += 1;
                    // The first prompt is the most useful name a chat can have in
                    // the sidebar; an id alone tells nobody which conversation it is.
                    if title.is_empty() {
                        title = clip_chars(content.trim(), 72);
                    }
                }
                EventKind::AssistantMessage { .. } => assistant += 1,
                EventKind::ToolCalled { .. } => tools += 1,
                EventKind::Checkpointed { .. } => checkpoints += 1,
                EventKind::Reverted { .. } => reverted += 1,
                EventKind::Error { .. } => errors += 1,
                EventKind::TurnCompleted { cost, .. } => spent += cost.usd,
                _ => {}
            }
        }
        let undoable = tc_agent::checkpoint::last_undoable(&events_path)
            .ok()
            .flatten()
            .map(|u| json!({ "seq": u.seq, "path": u.path, "backup": u.backup }));
        let modified = std::fs::metadata(&events_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        rows.push((
            modified,
            json!({
                "id": id,
                "title": title,
                "model": model,
                "started_at": events.first().map(|e| e.at.to_rfc3339()),
                "last_at": events.last().map(|e| e.at.to_rfc3339()),
                "user_messages": user,
                "assistant_messages": assistant,
                "tool_calls": tools,
                "checkpoints": checkpoints,
                "reverted": reverted,
                "errors": errors,
                "spent_usd": spent,
                "event_count": events.len(),
                "undoable": undoable,
            }),
        ));
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row.0));
    Value::Array(rows.into_iter().map(|(_, row)| row).collect())
}

fn session_events_json(cwd: &Path, id: &str) -> Result<Value, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Invalid session id.".to_owned());
    }
    let events_path = cwd.join(".truecode").join("sessions").join(id).join("events.jsonl");
    let raw = std::fs::read_to_string(&events_path)
        .map_err(|err| format!("Cannot read session {id}: {err}"))?;
    let events: Vec<Value> = raw
        .lines()
        .filter_map(|line| tc_core::Event::from_jsonl(line).ok())
        .map(|event| json_of(&event))
        .collect();
    let undoable = tc_agent::checkpoint::last_undoable(&events_path)
        .ok()
        .flatten()
        .map(|u| json!({ "seq": u.seq, "path": u.path, "backup": u.backup }));
    Ok(json!({ "id": id, "events": events, "undoable": undoable }))
}

fn project_json(cwd: &Path) -> Value {
    let rules = match Ledger::load(cwd) {
        Ok(ledger) => json!({
            "ok": true,
            "constraints": ledger.constraints().iter().map(|c| c.description.clone()).collect::<Vec<_>>(),
            "reminders": ledger.reminders(),
        }),
        Err(err) => {
            json!({ "ok": false, "error": err.to_string(), "constraints": [], "reminders": [] })
        }
    };
    let skills: Vec<Value> = tc_tools::skills::load(cwd)
        .into_iter()
        .map(|skill| json!({ "name": skill.name, "description": skill.description, "path": skill.path, "body": clip_chars(&skill.body, 4000) }))
        .collect();
    let commands: Value = match tc_agent::commands::load(cwd) {
        Ok(commands) => json!({
            "ok": true,
            "items": commands.iter().map(|c| json!({
                "name": c.name,
                "description": c.description,
                "argument_hint": c.argument_hint,
                "summary": c.summary(),
                "body": clip_chars(&c.body, 4000),
            })).collect::<Vec<_>>(),
        }),
        Err(err) => json!({ "ok": false, "error": err.to_string(), "items": [] }),
    };
    let hooks: Value = match tc_agent::HookSet::load(cwd) {
        Ok(hooks) => json!({
            "ok": true,
            "items": hooks.iter().map(|hook| json!({
                "event": match hook.event {
                    tc_agent::hooks::Event::PreTool => "pre-tool",
                    tc_agent::hooks::Event::PostTool => "post-tool",
                    tc_agent::hooks::Event::Stop => "stop",
                    tc_agent::hooks::Event::UserPromptSubmit => "user-prompt-submit",
                    tc_agent::hooks::Event::SessionStart => "session-start",
                    tc_agent::hooks::Event::SessionEnd => "session-end",
                    tc_agent::hooks::Event::Notification => "notification",
                    tc_agent::hooks::Event::SubagentStop => "subagent-stop",
                    tc_agent::hooks::Event::PreCompact => "pre-compact",
                },
                "matches": hook.matches,
                "command": hook.command,
            })).collect::<Vec<_>>(),
        }),
        Err(err) => json!({ "ok": false, "error": err.to_string(), "items": [] }),
    };
    let mcp: Value = match tc_mcp::McpConfig::load(cwd) {
        Ok(config) => json!({
            "ok": true,
            "servers": config.servers.iter().map(|(name, server)| json!({
                "name": name,
                "command": server.command,
                "args": server.args,
                "enabled": server.enabled,
                "env_keys": server.env.keys().collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }),
        Err(err) => json!({ "ok": false, "error": err.to_string(), "servers": [] }),
    };
    let instructions = tc_config::instructions::load(cwd);
    let learning = Profile::load(cwd).unwrap_or_default();
    let concepts: Vec<Value> = learning
        .concepts
        .iter()
        .map(|(concept, record)| {
            json!({
                "concept": concept,
                "seen": record.seen,
                "correct": record.correct,
                "revisit": record.needs_revisiting(),
                "solid": record.looks_solid(),
            })
        })
        .collect();
    let weak: Vec<&str> = learning.weak_spots().iter().map(|(name, _)| *name).collect();
    let files = json!({
        "constraints": read_optional(&cwd.join(".truecode").join("constraints.toml")),
        "config": read_optional(&cwd.join(".truecode").join("config.toml")),
        "hooks": read_optional(&cwd.join(".truecode").join("hooks.toml")),
        "mcp": read_optional(&cwd.join(".truecode").join("mcp.toml")),
        "instructions": instructions.sources.iter().map(|name| json!({
            "name": name,
            "text": read_optional(&cwd.join(name)),
        })).collect::<Vec<_>>(),
    });
    json!({
        "rules": rules,
        "skills": skills,
        "commands": commands,
        "hooks": hooks,
        "mcp": mcp,
        "instructions": { "sources": instructions.sources, "chars": instructions.text.chars().count() },
        "learning": { "concepts": concepts, "weak_spots": weak },
        "files": files,
    })
}

fn read_optional(path: &Path) -> Value {
    match std::fs::read_to_string(path) {
        Ok(text) => json!({ "exists": true, "text": text, "path": path.display().to_string() }),
        Err(_) => json!({ "exists": false, "text": "", "path": path.display().to_string() }),
    }
}

fn doctor_json(config: &Config, cwd: &Path) -> Value {
    let mut checks: Vec<Value> = Vec::new();
    let mut ready = true;
    let mut push = |label: &str, ok: bool, detail: String| {
        if !ok {
            ready = false;
        }
        checks.push(json!({ "label": label, "ok": ok, "detail": detail }));
    };

    match config.vendor() {
        Ok(vendor) => push("provider", true, vendor.name.to_owned()),
        Err(err) => {
            push("provider", false, format!("{err} — set `provider` in .truecode/config.toml"))
        }
    }

    match config.model_info() {
        Ok(info) => {
            let detail = match info.price {
                Some(_) => format!("{} ({} token context)", info.id, info.context_window),
                None => format!("{} (not in the local catalogue — unverified)", info.id),
            };
            push("model", true, detail);
        }
        Err(err) => push("model", false, format!("{err} — find one on the Models page")),
    }

    match config.vendor() {
        Ok(vendor) => {
            let override_env =
                config.api_key_env.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let found = match override_env {
                Some(name) => tc_config::secrets::find_with_env(vendor, name),
                None => tc_config::secrets::find(vendor),
            };
            match found {
                Some((_, source)) => push("api key", true, format!("found in the {}", source.label())),
                None if vendor.key_required => push(
                    "api key",
                    false,
                    format!("No key found for {}. Store one on this page or set the provider's environment variable.", vendor.name),
                ),
                None => push(
                    "api key",
                    true,
                    if vendor.local { "not needed (local)" } else { "not needed (optional key)" }.to_owned(),
                ),
            }
        }
        Err(_) => push("api key", false, "unknown provider".to_owned()),
    }

    match Ledger::load(cwd) {
        Ok(ledger) => {
            let detail = match ledger.constraints().len() {
                0 => "none set".to_owned(),
                n => format!("{n} checked, {} reminders", ledger.reminders().len()),
            };
            push("project rules", true, detail);
        }
        Err(err) => push("project rules", false, err.to_string()),
    }

    let instructions = tc_config::instructions::load(cwd);
    push(
        "project notes",
        true,
        if instructions.is_empty() {
            "none (TRUECODE.md / AGENTS.md / CLAUDE.md)".to_owned()
        } else {
            instructions.sources.join(", ")
        },
    );
    let skills = tc_tools::skills::load(cwd);
    push(
        "project skills",
        true,
        match skills.len() {
            0 => "none in .truecode/skills".to_owned(),
            n => format!("{n} in .truecode/skills"),
        },
    );
    let sessions = cwd.join(".truecode").join("sessions");
    match std::fs::create_dir_all(&sessions) {
        Ok(()) => push("session dir", true, format!("writable — {}", sessions.display())),
        Err(err) => push(
            "session dir",
            false,
            format!("not writable: {err} (undo and replay will be unavailable)"),
        ),
    }

    json!({ "ready": ready, "version": env!("CARGO_PKG_VERSION"), "checks": checks })
}

// ------------------------------------------------------------------ network actions

fn per_mtok(model: &Value, field: &str) -> Option<f64> {
    let raw = model.get("pricing").and_then(|p| p.get(field))?;
    let per_token =
        raw.as_str().and_then(|s| s.trim().parse::<f64>().ok()).or_else(|| raw.as_f64())?;
    Some(per_token * 1_000_000.0)
}

async fn live_models(config: &Config, provider_id: &str) -> Value {
    let Some(vendor) = tc_config::vendor(provider_id) else {
        return json!({ "ok": false, "message": format!("Unknown provider `{provider_id}`") });
    };
    let gateway = vendor.id == "openrouter";
    if !gateway && !vendor.local && vendor.id != "custom" {
        return json!({
            "ok": false,
            "message": format!("{} has no live list. Pick from the built-in catalogue.", vendor.name),
        });
    }
    let base = config
        .base_url
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| vendor.base_url.to_owned());
    let url = if gateway {
        "https://openrouter.ai/api/v1/models".to_owned()
    } else {
        if base.trim().is_empty() {
            return json!({ "ok": false, "message": "Set base_url for this endpoint first." });
        }
        let base = base.trim_end_matches('/');
        if base.ends_with("/v1") {
            format!("{base}/models")
        } else {
            format!("{base}/v1/models")
        }
    };

    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("truecode/", env!("CARGO_PKG_VERSION")))
        .build()
    else {
        return json!({ "ok": false, "message": "Could not create the HTTP client." });
    };
    let mut request = client.get(&url).header("Accept", "application/json");
    let key = config.api_key().unwrap_or_default();
    if !key.trim().is_empty() && (gateway || vendor.local || vendor.id == "custom") {
        request = request.bearer_auth(key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(err) => {
            return json!({ "ok": false, "message": format!("Could not reach {url}: {err}") });
        }
    };
    if !response.status().is_success() {
        return json!({ "ok": false, "message": format!("{url} answered {}", response.status()) });
    }
    let Ok(body) = response.json::<Value>().await else {
        return json!({ "ok": false, "message": "The endpoint returned an unexpected answer." });
    };
    let models: Vec<Value> = body
        .get("data")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|model| {
                    let id = model.get("id")?.as_str()?.to_owned();
                    Some(json!({
                        "id": id,
                        "context": model.get("context_length").and_then(Value::as_u64).or_else(|| model.get("context_window").and_then(Value::as_u64)),
                        "owned_by": model.get("owned_by").and_then(Value::as_str),
                        "price_in": per_mtok(model, "prompt"),
                        "price_out": per_mtok(model, "completion"),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    json!({ "ok": true, "provider": vendor.id, "url": url, "count": models.len(), "models": models })
}

fn version_newer(latest: &str, current: &str) -> bool {
    let parse = |text: &str| -> Vec<u64> {
        text.trim()
            .trim_start_matches('v')
            .split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse::<u64>().ok())
            .collect()
    };
    let latest = parse(latest);
    let current = parse(current);
    for index in 0..latest.len().max(current.len()) {
        let a = latest.get(index).copied().unwrap_or(0);
        let b = current.get(index).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}

async fn update_check() -> Value {
    let current = env!("CARGO_PKG_VERSION");
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(concat!("truecode/", env!("CARGO_PKG_VERSION")))
        .build()
    else {
        return json!({ "ok": false, "current": current, "message": "Could not create the HTTP client." });
    };
    let response = match client
        .get("https://api.github.com/repos/philppplik/true-code/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
    {
        Ok(response) => response,
        Err(err) => {
            return json!({ "ok": false, "current": current, "message": format!("GitHub could not be reached: {err}") });
        }
    };
    if !response.status().is_success() {
        return json!({ "ok": false, "current": current, "message": format!("GitHub answered {}", response.status()) });
    }
    let Ok(body) = response.json::<Value>().await else {
        return json!({ "ok": false, "current": current, "message": "GitHub returned an unexpected answer." });
    };
    let tag = body.get("tag_name").and_then(Value::as_str).unwrap_or("").to_owned();
    let latest = tag.trim_start_matches('v').to_owned();
    json!({
        "ok": true,
        "current": current,
        "latest": latest,
        "update_available": !latest.is_empty() && version_newer(&latest, current),
        "url": body.get("html_url").and_then(Value::as_str),
        "published_at": body.get("published_at").and_then(Value::as_str),
        "notes": body.get("body").and_then(Value::as_str).map(|text| clip_chars(text, 3000)),
        "assets": body.get("assets").and_then(Value::as_array).map_or(0, Vec::len),
    })
}

// ------------------------------------------------------------------ dispatch

async fn handle_slash(shared: &Shared, word: &str, args: &str) -> Result<Value, String> {
    let cwd = { shared.inner.lock().await.cwd.clone() };
    match word {
        "undo" => match undo_action(shared).await {
            Ok(text) => Ok(json!({ "kind": "notice", "text": text })),
            Err(err) => Ok(json!({ "kind": "notice", "text": err })),
        },
        "compact" => {
            if shared.inner.lock().await.agent.is_none() {
                return Ok(
                    json!({ "kind": "notice", "text": "Nothing to compact yet — start a conversation first." }),
                );
            }
            match spawn_work(shared, Work::Compact).await {
                Ok(()) => Ok(json!({ "kind": "started" })),
                Err(err) => Ok(json!({ "kind": "notice", "text": err })),
            }
        }
        "handoff" => {
            let agent = { shared.inner.lock().await.agent.clone() };
            let Some(agent) = agent else {
                return Ok(
                    json!({ "kind": "notice", "text": "No session yet. Send a prompt first." }),
                );
            };
            let text = match agent.lock().await.write_handoff() {
                Ok(path) => format!("Handoff written to {}", path.display()),
                Err(err) => format!("Could not write the handoff: {err}"),
            };
            Ok(json!({ "kind": "notice", "text": text }))
        }
        "help" => Ok(json!({ "kind": "help", "text": help_text(&cwd) })),
        "model" => {
            let current = { shared.inner.lock().await.config.model.clone() };
            if args.is_empty() {
                return Ok(json!({
                    "kind": "notice",
                    "text": format!("Using {current}. Type /model <id> to switch, or open the Models page."),
                }));
            }
            match switch_model(shared, json!({ "model": args, "persist": false })).await {
                Ok(value) if value.get("ok").and_then(Value::as_bool).unwrap_or(false) => {
                    let model = value
                        .get("model")
                        .and_then(|m| m.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or(args)
                        .to_owned();
                    Ok(
                        json!({ "kind": "notice", "text": format!("Now using {model}."), "model_changed": true }),
                    )
                }
                Ok(value) => Ok(
                    json!({ "kind": "notice", "text": value.get("message").and_then(Value::as_str).unwrap_or("Could not switch the model.").to_owned() }),
                ),
                Err(err) => Ok(json!({ "kind": "notice", "text": err })),
            }
        }
        "theme" => {
            if args.is_empty() {
                let names: Vec<String> =
                    tc_config::theme::list_themes(&cwd).into_iter().map(|t| t.name).collect();
                let current = { shared.inner.lock().await.config.theme.name.clone() };
                return Ok(json!({
                    "kind": "notice",
                    "text": format!("Theme: {current}. Available: {}. Type /theme <name> to switch.", names.join(", ")),
                }));
            }
            let name = args.split_whitespace().next().unwrap_or("").to_owned();
            let exists = tc_config::theme::list_themes(&cwd).iter().any(|t| t.name == name);
            if !exists {
                return Ok(
                    json!({ "kind": "notice", "text": format!("Unknown theme `{name}`. Open Settings to see them all.") }),
                );
            }
            let mut inner = shared.inner.lock().await;
            inner.config.theme.name.clone_from(&name);
            let saved = inner.config.clone();
            let result = saved.save_theme();
            drop(inner);
            match result {
                Ok(_) => Ok(
                    json!({ "kind": "notice", "text": format!("Theme switched to {name}."), "theme_changed": true }),
                ),
                Err(err) => Ok(
                    json!({ "kind": "notice", "text": format!("Theme switched to {name}, but could not be saved: {err}") }),
                ),
            }
        }
        "settings" => Ok(json!({ "kind": "navigate", "to": "settings" })),
        "about" => Ok(json!({ "kind": "navigate", "to": "about" })),
        _ => {
            let commands = tc_agent::commands::load(&cwd).unwrap_or_default();
            if let Some(command) = commands.iter().find(|c| c.name == word) {
                if shared.inner.lock().await.running {
                    return Ok(json!({ "kind": "busy" }));
                }
                if let Err((code, message)) = ensure_agent(shared).await {
                    return Ok(json!({ "ok": false, "error": code, "message": message }));
                }
                let expanded = command.expand(args);
                match spawn_work(shared, Work::Prompt(expanded)).await {
                    Ok(()) => Ok(json!({
                        "kind": "prompt",
                        "display": if args.is_empty() { format!("/{word}") } else { format!("/{word} {args}") },
                    })),
                    Err(err) => Ok(json!({ "kind": "notice", "text": err })),
                }
            } else {
                Ok(
                    json!({ "kind": "notice", "text": format!("Unknown command `/{word}`. Try /help.") }),
                )
            }
        }
    }
}

async fn switch_model(shared: &Shared, params: Value) -> Result<Value, String> {
    let provider = sp(&params, "provider");
    let model = sp(&params, "model").trim().to_owned();
    if model.is_empty() {
        return Err("Model id is empty.".to_owned());
    }
    let persist = bp(&params, "persist");
    let (cwd, mut config) = {
        let inner = shared.inner.lock().await;
        (inner.cwd.clone(), inner.config.clone())
    };
    if !provider.trim().is_empty() {
        provider.trim().clone_into(&mut config.provider);
    }
    config.model = model;
    let Ok(info) = config.model_info() else {
        return Ok(
            json!({ "ok": false, "message": config.model_info().err().map(|e| e.to_string()).unwrap_or_default() }),
        );
    };
    let api_key = match config.api_key() {
        Ok(key) => key,
        Err(err) => return Ok(json!({ "ok": false, "message": err.to_string() })),
    };
    let provider: Arc<dyn tc_providers::Provider> =
        Arc::from(tc_providers::provider_for(info, api_key));
    let agent = { shared.inner.lock().await.agent.clone() };
    if let Some(agent) = agent {
        agent.lock().await.set_provider(provider);
    }
    shared.inner.lock().await.config = config.clone();
    if persist {
        write_project_config(&cwd, &json!({ "provider": config.provider, "model": config.model }))?;
    }
    Ok(json!({ "ok": true, "model": model_json(&config) }))
}

async fn submit(shared: &Shared, params: Value) -> Result<Value, String> {
    let text = sp(&params, "text").trim().to_owned();
    if text.is_empty() {
        return Ok(json!({ "kind": "empty" }));
    }
    if shared.inner.lock().await.running {
        return Ok(json!({ "kind": "busy" }));
    }
    if let Some(rest) = text.strip_prefix('/') {
        let (word, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        return handle_slash(shared, word, args.trim()).await;
    }
    if let Err((code, message)) = ensure_agent(shared).await {
        return Ok(json!({ "ok": false, "error": code, "message": message }));
    }
    match spawn_work(shared, Work::Prompt(text.clone())).await {
        Ok(()) => Ok(json!({ "kind": "prompt", "display": text })),
        Err(err) => Ok(json!({ "kind": "notice", "text": err })),
    }
}

async fn dispatch(shared: Shared, action: String, params: Value) -> Result<Value, String> {
    match action.as_str() {
        "state" => Ok(state_json(&*shared.inner.lock().await)),

        "set_cwd" => {
            let raw = sp(&params, "cwd");
            let path = PathBuf::from(raw.trim());
            let cwd = std::fs::canonicalize(&path)
                .map_err(|err| format!("Cannot open {}: {err}", path.display()))?;
            if !cwd.is_dir() {
                return Err(format!("{} is not a directory.", cwd.display()));
            }
            let config = Config::load(&cwd).map_err(|err| err.to_string())?;
            {
                let mut inner = shared.inner.lock().await;
                if let Some(handle) = inner.run.take() {
                    handle.abort();
                }
                inner.cwd = cwd;
                inner.config = config;
                inner.agent = None;
                inner.session_id = None;
                inner.session_path = None;
                inner.running = false;
                inner.spent = Cost::default();
                inner.usage = Usage::default();
                inner.question = None;
                inner.todos.clear();
                inner.mode = PermissionMode::ReadOnly;
                inner.teaching = false;
            }
            if let Ok(mut pending) = shared.pending.lock() {
                pending.clear();
            }
            let _ = shared.app.emit("run-state", json!({ "running": false }));
            Ok(json!({ "ok": true, "state": state_json(&*shared.inner.lock().await) }))
        }

        "save_project_config" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            write_project_config(&cwd, &params)?;
            let config = Config::load(&cwd).map_err(|err| err.to_string())?;
            shared.inner.lock().await.config = config;
            Ok(json!({ "ok": true, "state": state_json(&*shared.inner.lock().await) }))
        }

        "save_theme" => {
            let theme: tc_config::ThemeConfig =
                serde_json::from_value(params.get("theme").cloned().unwrap_or(Value::Null))
                    .map_err(|err| format!("Invalid theme: {err}"))?;
            let boot: tc_config::BootConfig =
                serde_json::from_value(params.get("boot").cloned().unwrap_or(Value::Null))
                    .map_err(|err| format!("Invalid boot config: {err}"))?;
            let saved = Config { theme: theme.clone(), boot: boot.clone(), ..Config::default() };
            saved.save_theme().map_err(|err| err.to_string())?;
            saved.save_boot().map_err(|err| err.to_string())?;
            let mut inner = shared.inner.lock().await;
            inner.config.theme = theme;
            inner.config.boot = boot;
            drop(inner);
            Ok(json!({ "ok": true, "state": state_json(&*shared.inner.lock().await) }))
        }

        "preview_theme" => {
            let theme: tc_config::ThemeConfig =
                serde_json::from_value(params.get("theme").cloned().unwrap_or(Value::Null))
                    .map_err(|err| format!("Invalid theme: {err}"))?;
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let resolved = theme.resolved(&cwd);
            Ok(json!({ "ok": true, "resolved": resolved_theme_json(&resolved) }))
        }

        "save_custom_theme" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let path = tc_config::theme::write_theme_template(
                &cwd,
                &sp(&params, "name"),
                &sp(&params, "base"),
                &sp(&params, "description"),
            )?;
            Ok(json!({ "ok": true, "path": path.display().to_string() }))
        }

        "auth_login" => {
            let provider = sp(&params, "provider");
            let key = sp(&params, "key");
            let vendor = tc_config::vendor(&provider)
                .ok_or_else(|| format!("Unknown provider `{provider}`"))?;
            if key.trim().is_empty() {
                return Err("Nothing entered — no key was stored.".to_owned());
            }
            tc_config::secrets::store(vendor, key.trim()).map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true, "state": state_json(&*shared.inner.lock().await) }))
        }

        "auth_logout" => {
            let provider = sp(&params, "provider");
            let vendor = tc_config::vendor(&provider)
                .ok_or_else(|| format!("Unknown provider `{provider}`"))?;
            tc_config::secrets::forget(vendor).map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true, "state": state_json(&*shared.inner.lock().await) }))
        }

        "models" => {
            let inner = shared.inner.lock().await;
            let active = inner.config.model.clone();
            let models: Vec<Value> = catalog::catalog()
                .into_iter()
                .map(|info| {
                    json!({
                        "id": info.id,
                        "api_model": info.api_model,
                        "vendor_id": info.vendor.id,
                        "vendor_name": info.vendor.name,
                        "context_window": info.context_window,
                        "price": info.price.map(|p| json!({
                            "input_per_mtok": p.input_per_mtok,
                            "output_per_mtok": p.output_per_mtok,
                            "cached_input_per_mtok": p.cached_input_per_mtok,
                            "cache_write_per_mtok": p.cache_write_per_mtok,
                        })),
                        "active": info.id == active || info.api_model == active,
                    })
                })
                .collect();
            Ok(json!({ "ok": true, "models": models }))
        }

        "live_models" => {
            let provider = sp(&params, "provider");
            let inner = shared.inner.lock().await;
            let provider_id =
                if provider.trim().is_empty() { inner.config.provider.clone() } else { provider };
            Ok(live_models(&inner.config, &provider_id).await)
        }

        "switch_model" => switch_model(&shared, params).await,

        "start_session" => {
            let mode = params
                .get("mode")
                .and_then(Value::as_str)
                .and_then(PermissionMode::parse)
                .unwrap_or(PermissionMode::ReadOnly);
            let teaching = bp(&params, "learn");
            let (cwd, mut config) = {
                let inner = shared.inner.lock().await;
                (inner.cwd.clone(), inner.config.clone())
            };
            let provider_override = sp(&params, "provider");
            if !provider_override.trim().is_empty() {
                provider_override.trim().clone_into(&mut config.provider);
            }
            let model_override = sp(&params, "model");
            if !model_override.trim().is_empty() {
                model_override.trim().clone_into(&mut config.model);
            }
            {
                let mut inner = shared.inner.lock().await;
                if let Some(handle) = inner.run.take() {
                    handle.abort();
                }
                inner.running = false;
            }
            let built = match build_agent(&shared, &config, &cwd, mode, teaching).await {
                Ok(built) => built,
                Err((code, message)) => {
                    return Ok(json!({ "ok": false, "error": code, "message": message }));
                }
            };
            {
                let mut inner = shared.inner.lock().await;
                inner.config = config;
                inner.agent = Some(Arc::new(tokio::sync::Mutex::new(built.agent)));
                inner.session_id = Some(built.id.clone());
                inner.session_path = built.path.clone();
                inner.mode = mode;
                inner.teaching = teaching;
                inner.spent = Cost::default();
                inner.usage = Usage::default();
                inner.question = None;
                inner.todos.clear();
            }
            Ok(json!({
                "ok": true,
                "session_id": built.id,
                "warnings": built.warnings,
                "state": state_json(&*shared.inner.lock().await),
            }))
        }

        "submit" => submit(&shared, params).await,

        "approval" => {
            let id = sp(&params, "id");
            let decision = match sp(&params, "decision").as_str() {
                "approve" => Decision::Approve,
                "approve_tool" => Decision::ApproveToolForSession,
                "deny" => Decision::Deny,
                "abort" => Decision::Abort,
                other => return Err(format!("Unknown decision `{other}`")),
            };
            let sender = shared
                .pending
                .lock()
                .map_err(|_| "Approval state is unavailable.".to_owned())?
                .remove(&id);
            match sender {
                Some(tx) => {
                    let _ = tx.send(decision);
                    Ok(json!({ "ok": true }))
                }
                None => Ok(json!({ "ok": false, "message": "This request is no longer pending." })),
            }
        }

        "answer_question" => {
            let chosen = params.get("chosen").and_then(Value::as_u64).unwrap_or(0) as usize;
            let question = { shared.inner.lock().await.question.take() };
            let Some(question) = question else {
                return Ok(json!({ "ok": false, "message": "No question is waiting." }));
            };
            let agent = { shared.inner.lock().await.agent.clone() };
            let Some(agent) = agent else {
                return Ok(json!({ "ok": false, "message": "No session is active." }));
            };
            let feedback = agent.lock().await.answer(&question, chosen);
            let _ = shared.app.emit("agent-event", json!({ "type": "notice", "text": feedback }));
            Ok(json!({ "ok": true }))
        }

        "abort" => {
            let was = {
                let mut inner = shared.inner.lock().await;
                if let Some(handle) = inner.run.take() {
                    handle.abort();
                }
                let was = inner.running;
                inner.running = false;
                inner.question = None;
                was
            };
            if let Ok(mut pending) = shared.pending.lock() {
                pending.clear();
            }
            if was {
                let _ = shared
                    .app
                    .emit("agent-event", json!({ "type": "notice", "text": "Stopped: the running turn was aborted. Nothing further will run." }));
            }
            let _ = shared.app.emit("run-state", json!({ "running": false, "aborted": was }));
            Ok(json!({ "ok": true, "was_running": was }))
        }

        "undo" => undo_action(&shared).await.map(|text| json!({ "ok": true, "text": text })),

        "undo_session" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let id = sp(&params, "id");
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err("Invalid session id.".to_owned());
            }
            let active = { shared.inner.lock().await.session_id.clone() };
            if active.as_deref() == Some(id.as_str()) {
                return undo_action(&shared).await.map(|text| json!({ "ok": true, "text": text }));
            }
            if shared.inner.lock().await.running {
                return Err("Stop the current run before undoing another session.".to_owned());
            }
            let session_dir = cwd.join(".truecode").join("sessions").join(&id);
            let events = session_dir.join("events.jsonl");
            let Some(entry) =
                tc_agent::checkpoint::last_undoable(&events).map_err(|e| e.to_string())?
            else {
                return Err("Nothing to undo in this session.".to_owned());
            };
            tc_agent::checkpoint::restore(&session_dir, &cwd, &entry).map_err(|e| e.to_string())?;
            let mut log = SessionLog::reopen(&session_dir);
            log.append(EventKind::Reverted { path: entry.path.clone(), checkpoint_seq: entry.seq });
            let text = match entry.backup {
                Some(_) => format!("Reverted {}.", entry.path),
                None => format!("Removed {}, which true-code had created.", entry.path),
            };
            Ok(json!({ "ok": true, "text": text }))
        }

        "verify" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let Some(profile) = tc_tools::verify::detect(&cwd) else {
                return Err("No recognised project here — expected one of Cargo.toml, go.mod, pyproject.toml or package.json.".to_owned());
            };
            let mut results = Vec::new();
            let mut all_passed = true;
            for check in profile.checks {
                let mut command = if cfg!(windows) {
                    let mut c = tokio::process::Command::new("cmd");
                    c.arg("/C").arg(check.command);
                    c
                } else {
                    let mut c = tokio::process::Command::new("sh");
                    c.arg("-c").arg(check.command);
                    c
                };
                command.current_dir(&cwd).kill_on_drop(true);
                let outcome = match tokio::time::timeout(Duration::from_secs(600), command.output())
                    .await
                {
                    Ok(Ok(output)) => {
                        let ok = output.status.success();
                        let exit = output.status.code().unwrap_or(-1);
                        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                        let stderr = String::from_utf8_lossy(&output.stderr);
                        if !stderr.trim().is_empty() {
                            text.push('\n');
                            text.push_str(&stderr);
                        }
                        json!({ "kind": check.kind.label(), "command": check.command, "ok": ok, "exit_code": exit, "output": clip_chars(text.trim(), 6000) })
                    }
                    Ok(Err(err)) => {
                        json!({ "kind": check.kind.label(), "command": check.command, "ok": false, "exit_code": -1, "output": format!("could not run: {err}") })
                    }
                    Err(_) => {
                        json!({ "kind": check.kind.label(), "command": check.command, "ok": false, "exit_code": -1, "output": "timed out after 600 seconds" })
                    }
                };
                if !outcome.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                    all_passed = false;
                }
                results.push(outcome);
            }
            Ok(
                json!({ "ok": true, "profile": profile.name, "passed": all_passed, "results": results }),
            )
        }

        "sessions" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            Ok(json!({ "ok": true, "sessions": sessions_json(&cwd) }))
        }

        "session_events" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            session_events_json(&cwd, &sp(&params, "id"))
        }

        "project" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            Ok(project_json(&cwd))
        }

        "init_rules" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let path = cwd.join(".truecode").join("constraints.toml");
            if path.exists() {
                return Err(format!(
                    "{} already exists — edit it rather than overwriting it.",
                    path.display()
                ));
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            std::fs::write(&path, CONSTRAINTS_TEMPLATE).map_err(|err| err.to_string())?;
            Ok(
                json!({ "ok": true, "path": path.display().to_string(), "text": CONSTRAINTS_TEMPLATE }),
            )
        }

        "project_file_read" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let path = safe_project_file(&cwd, &sp(&params, "path"))?;
            Ok(read_optional(&path))
        }

        "project_file_write" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let rel = sp(&params, "path").replace('\\', "/");
            let path = safe_project_file(&cwd, &rel)?;
            let text = sp(&params, "text");
            if !EDITABLE_FILES.contains(&rel.as_str()) {
                return Err("This file is read-only in the app.".to_owned());
            }
            if rel == ".truecode/config.toml" {
                let parsed = toml::from_str::<Config>(&text)
                    .map_err(|err| format!("Config is not valid: {err}"))?;
                let _ = parsed;
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            std::fs::write(&path, text).map_err(|err| err.to_string())?;
            if rel == ".truecode/config.toml" {
                let config = Config::load(&cwd).map_err(|err| err.to_string())?;
                shared.inner.lock().await.config = config;
            }
            Ok(json!({ "ok": true, "path": path.display().to_string() }))
        }

        "test_mcp" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            let config = tc_mcp::McpConfig::load(&cwd).map_err(|err| err.to_string())?;
            if config.servers.is_empty() {
                return Ok(
                    json!({ "ok": true, "servers": [], "message": "No MCP servers configured.", "disabled": 0 }),
                );
            }
            let result = tc_mcp::connect(&config).await;
            let all_tools: Vec<String> =
                result.tools.iter().map(|tool| tool.name().to_owned()).collect();
            let servers: Vec<Value> = config
                .servers
                .iter()
                .map(|(name, server)| {
                    let prefix = format!("mcp__{name}__");
                    let tools: Vec<&String> =
                        all_tools.iter().filter(|t| t.starts_with(&prefix)).collect();
                    let failure = result
                        .failures
                        .iter()
                        .find(|f| &f.server == name)
                        .map(|f| f.detail.clone());
                    json!({
                        "name": name,
                        "command": server.command,
                        "args": server.args,
                        "enabled": server.enabled,
                        "tools": tools,
                        "tool_count": tools.len(),
                        "error": failure,
                    })
                })
                .collect();
            let disabled = config.servers.len() - config.enabled().count();
            Ok(
                json!({ "ok": result.failures.is_empty(), "servers": servers, "disabled": disabled, "connected": result.server_count() }),
            )
        }

        "doctor" => {
            let inner = shared.inner.lock().await;
            Ok(doctor_json(&inner.config, &inner.cwd))
        }

        "about" => {
            let about = tc_config::about::get();
            Ok(json!({
                "about": json_of(&about),
                "app": { "version": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS, "arch": std::env::consts::ARCH },
            }))
        }

        "update_check" => Ok(update_check().await),

        "help" => {
            let cwd = { shared.inner.lock().await.cwd.clone() };
            Ok(json!({ "ok": true, "text": help_text(&cwd) }))
        }

        other => Err(format!("Unknown action `{other}`")),
    }
}

#[tauri::command]
async fn api(
    state: State<'_, Shared>,
    action: String,
    params: Option<Value>,
) -> Result<Value, String> {
    dispatch(state.inner().clone(), action, params.unwrap_or_else(|| json!({}))).await
}

/// Opens (or focuses) the TrueCode Pilot whiteboard overlay.
///
/// The window is transparent, always on top, undecorated and skipped from the
/// taskbar. Pointer input starts on the controls; the overlay's canvas is
/// click-through, and `pilot_set_click_through` can pass clicks to the desktop.
#[tauri::command]
fn open_pilot_overlay(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("pilot-overlay") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, "pilot-overlay", WebviewUrl::App("pilot-overlay.html".into()))
        .title("TrueCode Pilot Overlay")
        .inner_size(1280.0, 800.0)
        .fullscreen(true)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(true)
        .build()
        .map(|_| ())
        .map_err(|err| format!("Could not open pilot overlay: {err}"))
}

#[tauri::command]
fn pilot_set_click_through(app: AppHandle, ignore: bool) -> Result<(), String> {
    let window = app
        .get_webview_window("pilot-overlay")
        .ok_or_else(|| "Pilot overlay is not open".to_owned())?;
    window
        .set_ignore_cursor_events(ignore)
        .map_err(|err| format!("Could not switch click-through: {err}"))
}

#[tauri::command]
fn pilot_close_overlay(app: AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("pilot-overlay")
        .ok_or_else(|| "Pilot overlay is not open".to_owned())?;
    window.close().map_err(|err| format!("Could not close pilot overlay: {err}"))
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let cwd = default_cwd();
            let config = Config::load(&cwd).unwrap_or_default();
            let inner = Inner {
                cwd,
                config,
                agent: None,
                session_id: None,
                session_path: None,
                mode: PermissionMode::ReadOnly,
                teaching: false,
                run: None,
                running: false,
                spent: Cost::default(),
                usage: Usage::default(),
                question: None,
                todos: Vec::new(),
            };
            app.manage(Shared {
                inner: Arc::new(tokio::sync::Mutex::new(inner)),
                pending: Arc::new(std::sync::Mutex::new(HashMap::new())),
                counter: Arc::new(AtomicU64::new(0)),
                app: handle,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            api,
            open_pilot_overlay,
            pilot_set_click_through,
            pilot_close_overlay
        ])
        .run(tauri::generate_context!())
        .expect("error while running true-code desktop");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_handles_missing_parts_and_prefixes() {
        assert!(version_newer("0.4.0", "0.3.0"));
        assert!(version_newer("v1.0", "0.9.9"));
        assert!(version_newer("0.3.1", "0.3"));
        assert!(!version_newer("0.3.0", "0.3.0"));
        assert!(!version_newer("0.2.9", "0.3.0"));
        assert!(!version_newer("dev", "0.3.0"));
    }

    #[test]
    fn agent_events_serialise_with_a_type_tag() {
        let text = agent_event_json(&AgentEvent::Text { text: "hello".to_owned() });
        assert_eq!(text["type"], "text");
        assert_eq!(text["text"], "hello");
        let notice = agent_event_json(&AgentEvent::Notice { text: "why".to_owned() });
        assert_eq!(notice["type"], "notice");
    }

    #[test]
    fn an_approval_request_carries_the_diff_and_the_broken_rule() {
        let request = ApprovalRequest {
            tool: "patch".to_owned(),
            effect: Effect::Write(tc_tools::FileDiff::new("src/lib.rs", Some("a\n"), "a\nb\n")),
            violations: vec![tc_tools::Violation {
                description: "No unwrap".to_owned(),
                evidence: "a.unwrap();".to_owned(),
            }],
        };
        let value = approval_json("approval-1", &request);
        assert_eq!(value["id"], "approval-1");
        assert_eq!(value["breaks_rule"], true);
        assert_eq!(value["effect"]["type"], "write");
        assert!(value["effect"]["text"].as_str().unwrap_or("").contains("+b"));
        assert_eq!(value["violations"][0]["description"], "No unwrap");
    }

    #[test]
    fn only_known_project_files_are_editable_and_traversal_is_refused() {
        let root = Path::new("/tmp/project");
        assert!(safe_project_file(root, ".truecode/constraints.toml").is_ok());
        assert!(safe_project_file(root, ".truecode/themes/mine.toml").is_ok());
        assert!(safe_project_file(root, ".truecode/skills/release/SKILL.md").is_ok());
        assert!(safe_project_file(root, ".truecode/themes/../../evil.toml").is_err());
        assert!(safe_project_file(root, "../secret.txt").is_err());
        assert!(safe_project_file(root, "src/main.rs").is_err());
    }

    #[test]
    fn project_config_is_written_without_losing_other_keys() {
        let dir = std::env::temp_dir().join(format!("tc-desktop-test-{}", std::process::id()));
        let project = dir.join(".truecode");
        std::fs::create_dir_all(&project).expect("create project dir");
        std::fs::write(project.join("config.toml"), "theme_only = 1\n").expect("seed");
        write_project_config(
            &dir,
            &json!({
                "provider": "ollama",
                "model": "llama3.2",
                "base_url": "",
                "budget": { "session_limit_usd": 2.0, "warn_at_percent": 80 }
            }),
        )
        .expect("write config");
        let raw = std::fs::read_to_string(project.join("config.toml")).expect("read");
        assert!(raw.contains("provider = \"ollama\""));
        assert!(raw.contains("model = \"llama3.2\""));
        assert!(raw.contains("session_limit_usd = 2.0"));
        assert!(raw.contains("theme_only = 1"));
        assert!(!raw.contains("base_url"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sessions_are_summarised_from_the_append_only_log() {
        let dir = std::env::temp_dir().join(format!("tc-desktop-sessions-{}", std::process::id()));
        let session =
            dir.join(".truecode").join("sessions").join("11111111-1111-1111-1111-111111111111");
        std::fs::create_dir_all(&session).expect("create session dir");
        let id = SessionId::new();
        let events = [
            EventKind::SessionStarted {
                model: "anthropic/claude-sonnet-4-5".to_owned(),
                tool_version: "0.3.0".to_owned(),
            },
            EventKind::UserMessage { content: "hi".to_owned() },
            EventKind::AssistantMessage { content: "hello".to_owned() },
            EventKind::ToolCalled {
                call_id: "1".to_owned(),
                tool: "read_file".to_owned(),
                input: json!({}),
            },
        ];
        let raw = events
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                tc_core::Event::now(id, index as u64, kind.clone()).to_jsonl().expect("encode")
            })
            .collect::<String>();
        std::fs::write(session.join("events.jsonl"), raw).expect("write log");
        let rows = sessions_json(&dir);
        let list = rows.as_array().expect("array");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["model"], "anthropic/claude-sonnet-4-5");
        assert_eq!(list[0]["title"], "hi");
        assert_eq!(list[0]["user_messages"], 1);
        assert_eq!(list[0]["tool_calls"], 1);
        assert_eq!(list[0]["event_count"], 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_help_text_lists_every_builtin_command() {
        let text = help_text(Path::new("."));
        for (name, _) in BUILTIN_COMMANDS {
            assert!(text.contains(name), "missing {name}");
        }
    }

    #[test]
    fn openrouter_prices_are_converted_to_per_million() {
        let model = json!({ "pricing": { "prompt": "0.000003", "completion": 0.000015 } });
        assert_eq!(per_mtok(&model, "prompt"), Some(3.0));
        assert_eq!(per_mtok(&model, "completion"), Some(15.0));
        assert_eq!(per_mtok(&json!({}), "prompt"), None);
    }

    #[test]
    fn the_desktop_ui_ships_the_same_design_tokens_as_the_docs() {
        let design = include_str!("../../../design/tokens.css");
        let design_components = include_str!("../../../design/components.css");
        let ui = include_str!("../../ui/tokens.css");
        let ui_components = include_str!("../../ui/components.css");
        assert_eq!(design, ui, "desktop/ui/tokens.css must match design/tokens.css");
        assert_eq!(
            design_components, ui_components,
            "desktop/ui/components.css must match design/components.css"
        );
    }
}
