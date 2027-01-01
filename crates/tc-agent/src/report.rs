//! Proof reports: a session's evidence rendered as Markdown, HTML or JSON.
//!
//! Reports are derived only from the append-only session log. They show what
//! the harness observed: user prompts, tool calls, approvals, changed files,
//! verification commands with exit codes, rule violations, errors and cost. The
//! final rendering is passed through secret redaction again, so a report stays
//! safe even if the log predates redaction or was written with redaction off.

use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tc_core::{Cost, Event, EventKind, Usage};
use tc_tools::CheckKind;

use crate::session_store;

/// Output format of a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    /// Markdown for reading and pasting into a pull request.
    Markdown,
    /// A standalone HTML page.
    Html,
    /// Machine-readable JSON.
    Json,
}

impl ReportFormat {
    /// Parses `md`, `markdown`, `html` or `json`.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "html" | "htm" => Some(Self::Html),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    /// File extension for this format.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Html => "html",
            Self::Json => "json",
        }
    }
}

/// One observed tool call, including its result when present.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolRecord {
    /// Tool name.
    pub tool: String,
    /// Short summary of the input.
    pub input: String,
    /// Whether the tool call failed, when completed.
    pub is_error: Option<bool>,
    /// Exit code for shell commands, when observed.
    pub exit_code: Option<i32>,
    /// Duration in milliseconds, when completed.
    pub duration_ms: Option<u64>,
}

/// One observed verification command.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckRecord {
    /// Command line.
    pub command: String,
    /// What it proves.
    pub kind: String,
    /// Exit code.
    pub exit_code: i32,
    /// Whether it passed.
    pub passed: bool,
}

/// Structured report data, also serialised for `--format json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    /// Session id.
    pub session: String,
    /// Model recorded at session start.
    pub model: String,
    /// First and last event timestamps.
    pub started: Option<String>,
    /// Last event timestamp.
    pub finished: Option<String>,
    /// Number of prompts.
    pub prompts: usize,
    /// Number of assistant messages.
    pub assistant_messages: usize,
    /// Summed cost.
    pub cost_usd: f64,
    /// Summed token usage.
    pub usage: Usage,
    /// Files changed via checkpoints.
    pub changed_files: Vec<String>,
    /// Verification commands whose exit code was observed.
    pub checks: Vec<CheckRecord>,
    /// Tool calls with their observed result.
    pub tools: Vec<ToolRecord>,
    /// Approvals and refusals.
    pub approvals: Vec<String>,
    /// Broken project rules.
    pub violations: Vec<String>,
    /// Recorded errors.
    pub errors: Vec<String>,
    /// Unverified? No test command passed and something changed or checks failed.
    pub verdict: String,
}

fn summarise_input(input: &serde_json::Value) -> String {
    let Some(object) = input.as_object() else {
        return input.to_string();
    };
    let joined = object
        .iter()
        .map(|(key, value)| match value {
            serde_json::Value::String(text) => format!("{key}={text}"),
            other => format!("{key}={other}"),
        })
        .collect::<Vec<_>>()
        .join(" ");
    if joined.chars().count() <= 160 {
        joined
    } else {
        format!("{}…", joined.chars().take(159).collect::<String>())
    }
}

#[allow(clippy::too_many_lines)]
fn build(events: &[Event]) -> Report {
    let mut report = Report {
        session: events.first().map_or_else(String::new, |event| event.session_id.to_string()),
        model: String::new(),
        started: None,
        finished: None,
        prompts: 0,
        assistant_messages: 0,
        cost_usd: 0.0,
        usage: Usage::default(),
        changed_files: Vec::new(),
        checks: Vec::new(),
        tools: Vec::new(),
        approvals: Vec::new(),
        violations: Vec::new(),
        errors: Vec::new(),
        verdict: String::new(),
    };
    let mut cost = Cost::default();
    let mut shell_commands: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut tool_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();

    for event in events {
        let stamp = event.at.to_rfc3339();
        if report.started.is_none() {
            report.started = Some(stamp.clone());
        }
        report.finished = Some(stamp);
        match &event.kind {
            EventKind::SessionStarted { model, .. } => report.model.clone_from(model),
            EventKind::UserMessage { .. } => report.prompts += 1,
            EventKind::AssistantMessage { content } if !content.trim().is_empty() => {
                report.assistant_messages += 1;
            }
            EventKind::Checkpointed { path, .. } => {
                if !report.changed_files.contains(path) {
                    report.changed_files.push(path.clone());
                }
            }
            EventKind::ToolCalled { call_id, tool, input } => {
                if tool == "shell"
                    && let Some(command) = input.get("command").and_then(serde_json::Value::as_str)
                {
                    shell_commands.insert(call_id.clone(), command.to_owned());
                }
                tool_index.insert(call_id.clone(), report.tools.len());
                report.tools.push(ToolRecord {
                    tool: tool.clone(),
                    input: summarise_input(input),
                    is_error: None,
                    exit_code: None,
                    duration_ms: None,
                });
            }
            EventKind::ToolCompleted { call_id, is_error, duration_ms, exit_code, .. } => {
                if let Some(index) = tool_index.get(call_id).copied()
                    && let Some(record) = report.tools.get_mut(index)
                {
                    record.is_error = Some(*is_error);
                    record.duration_ms = Some(*duration_ms);
                    record.exit_code = *exit_code;
                }
                if let Some(command) = shell_commands.get(call_id).cloned() {
                    let code = exit_code.unwrap_or(i32::from(*is_error));
                    let kind = tc_tools::verify::classify(&command);
                    if kind != CheckKind::Other {
                        report.checks.push(CheckRecord {
                            command,
                            kind: kind.label().to_owned(),
                            exit_code: code,
                            passed: code == 0,
                        });
                    }
                }
            }
            EventKind::ApprovalDecided { tool, summary, approved, .. } => {
                report.approvals.push(format!(
                    "{}: {} — {}",
                    if *approved { "approved" } else { "refused" },
                    tool,
                    summary
                ));
            }
            EventKind::ConstraintViolated { description, evidence, .. } => {
                report.violations.push(format!("{description}: {evidence}"));
            }
            EventKind::Error { message } => report.errors.push(message.clone()),
            EventKind::TurnCompleted { usage, cost: turn_cost, .. } => {
                report.usage = report.usage.saturating_add(*usage);
                cost = cost.add(*turn_cost);
            }
            _ => {}
        }
    }
    report.cost_usd = cost.usd;
    // A passing test outranks a failure only when nothing failed. A build alone
    // is partial; changed files with no check are unverified.
    let verdict = if report.checks.iter().any(|check| !check.passed) {
        "FAILING"
    } else if report.checks.iter().any(|check| check.kind == "test") {
        "verified"
    } else if !report.checks.is_empty() {
        "partly verified"
    } else if report.changed_files.is_empty() {
        "nothing to show"
    } else {
        "UNVERIFIED"
    };
    report.verdict.push_str(verdict);
    report
}

fn render_markdown(report: &Report) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Proof report\n");
    let _ = writeln!(out, "- **Session:** `{}`", report.session);
    let _ = writeln!(
        out,
        "- **Model:** {}",
        if report.model.is_empty() { "unknown" } else { &report.model }
    );
    if let Some(started) = &report.started {
        let _ = writeln!(out, "- **Started:** {started}");
    }
    if let Some(finished) = &report.finished {
        let _ = writeln!(out, "- **Last event:** {finished}");
    }
    let _ = writeln!(out, "- **Prompts:** {}", report.prompts);
    let _ = writeln!(
        out,
        "- **Tokens:** {} input, {} output",
        report.usage.input_tokens.saturating_add(report.usage.cache_read_tokens),
        report.usage.output_tokens
    );
    let _ = writeln!(out, "- **Cost:** ${:.4}", report.cost_usd);
    let _ = writeln!(out, "- **Verdict:** **{}**\n", report.verdict);

    out.push_str("## Changed files\n\n");
    if report.changed_files.is_empty() {
        out.push_str("Nothing was changed.\n\n");
    } else {
        for path in &report.changed_files {
            let _ = writeln!(out, "- `{path}`");
        }
        out.push('\n');
    }

    out.push_str("## Verification\n\n");
    if report.checks.is_empty() {
        out.push_str("No verification command with an observed exit code.\n\n");
    } else {
        out.push_str("| Result | Kind | Command | Exit |\n| --- | --- | --- | --- |\n");
        for check in &report.checks {
            let _ = writeln!(
                out,
                "| {} | {} | `{}` | {} |",
                if check.passed { "ok" } else { "FAIL" },
                check.kind,
                check.command.replace('|', "\\|"),
                check.exit_code
            );
        }
        out.push('\n');
    }

    if !report.violations.is_empty() {
        out.push_str("## Broken project rules\n\n");
        for violation in &report.violations {
            let _ = writeln!(out, "- {violation}");
        }
        out.push('\n');
    }

    if !report.approvals.is_empty() {
        out.push_str("## Approvals\n\n");
        for approval in &report.approvals {
            let _ = writeln!(out, "- {approval}");
        }
        out.push('\n');
    }

    if !report.tools.is_empty() {
        out.push_str("## Tool calls\n\n");
        for tool in &report.tools {
            let state = match (tool.is_error, tool.exit_code) {
                (Some(true), _) => "failed",
                (Some(false), Some(code)) => {
                    if code == 0 {
                        "ok"
                    } else {
                        "failed"
                    }
                }
                (Some(false), None) => "ok",
                (None, _) => "incomplete",
            };
            let _ = writeln!(out, "- `{}` {} — {state}", tool.tool, tool.input);
        }
        out.push('\n');
    }

    if !report.errors.is_empty() {
        out.push_str("## Errors\n\n");
        for error in &report.errors {
            let _ = writeln!(out, "- {error}");
        }
        out.push('\n');
    }
    out
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn render_html(report: &Report) -> String {
    let body = render_markdown(report);
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>true-code proof report</title>\n<style>body{{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;max-width:56rem;margin:2rem auto;padding:0 1rem;line-height:1.5;color:#1b1f23}}pre{{white-space:pre-wrap;word-break:break-word;background:#f6f8fa;padding:1rem;border-radius:6px}}</style>\n</head>\n<body>\n<pre>{}</pre>\n</body>\n</html>\n",
        escape_html(&body)
    )
}

fn render_json(report: &Report) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_owned())
}

/// Renders the report for one session directory.
pub fn render_dir(dir: &Path, format: ReportFormat) -> Result<String, String> {
    let events = session_store::events_for(dir);
    if events.is_empty() {
        return Err(format!("Session {} has no readable events.", dir.display()));
    }
    let report = build(&events);
    let rendered = match format {
        ReportFormat::Markdown => render_markdown(&report),
        ReportFormat::Html => render_html(&report),
        ReportFormat::Json => render_json(&report),
    };
    let (redacted, _) = tc_config::redact::redact(&rendered);
    Ok(redacted)
}

/// Renders a report for a session id, prefix, or the newest session.
pub fn render(root: &Path, session: Option<&str>, format: ReportFormat) -> Result<String, String> {
    let dir = match session {
        Some(id) => session_store::resolve(root, id)?,
        None => session_store::latest_dir(root)?,
    };
    render_dir(&dir, format)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tc_core::{SessionId, StopReason};

    fn sample_events() -> Vec<Event> {
        let id = SessionId::new();
        let kinds = vec![
            EventKind::SessionStarted {
                model: "test/model".to_owned(),
                tool_version: "0.4.0".to_owned(),
            },
            EventKind::UserMessage {
                content: "Fix the test with api_key = \"abcdefghijklmnop1234\"".to_owned(),
            },
            EventKind::ToolCalled {
                call_id: "1".to_owned(),
                tool: "write_file".to_owned(),
                input: serde_json::json!({"path": "src/lib.rs"}),
            },
            EventKind::ApprovalDecided {
                call_id: "1".to_owned(),
                tool: "write_file".to_owned(),
                summary: "write src/lib.rs with api_key = \"abcdefghijklmnop1234\"".to_owned(),
                approved: true,
            },
            EventKind::Checkpointed {
                path: "src/lib.rs".to_owned(),
                backup: Some("backup".to_owned()),
                tool: "write_file".to_owned(),
            },
            EventKind::ToolCompleted {
                call_id: "1".to_owned(),
                is_error: false,
                duration_ms: 5,
                output_bytes: 20,
                exit_code: None,
            },
            EventKind::ToolCalled {
                call_id: "2".to_owned(),
                tool: "shell".to_owned(),
                input: serde_json::json!({"command": "cargo test"}),
            },
            EventKind::ToolCompleted {
                call_id: "2".to_owned(),
                is_error: false,
                duration_ms: 120,
                output_bytes: 100,
                exit_code: Some(0),
            },
            EventKind::TurnCompleted {
                stop_reason: StopReason::EndTurn,
                usage: Usage { input_tokens: 100, output_tokens: 20, ..Usage::default() },
                cost: Cost { usd: 0.0123 },
            },
        ];
        kinds
            .into_iter()
            .enumerate()
            .map(|(seq, kind)| Event::now(id, u64::try_from(seq).unwrap_or(0), kind))
            .collect()
    }

    #[test]
    fn markdown_reports_checks_verdict_and_cost() {
        let events = sample_events();
        let report = build(&events);
        let rendered = render_markdown(&report);
        assert!(rendered.contains("| ok | test | `cargo test` | 0 |"));
        assert!(rendered.contains("**verified**"));
        assert!(rendered.contains("`src/lib.rs`"));
        assert!(rendered.contains("$0.0123"));
        assert_eq!(report.tools.len(), 2);
        assert_eq!(report.tools[1].exit_code, Some(0));
    }

    #[test]
    fn a_failing_check_outranks_a_passing_test_in_the_report() {
        let mut events = sample_events();
        events.push(Event::now(
            SessionId::new(),
            99,
            EventKind::ToolCalled {
                call_id: "3".to_owned(),
                tool: "shell".to_owned(),
                input: serde_json::json!({"command": "cargo clippy"}),
            },
        ));
        events.push(Event::now(
            SessionId::new(),
            100,
            EventKind::ToolCompleted {
                call_id: "3".to_owned(),
                is_error: true,
                duration_ms: 10,
                output_bytes: 10,
                exit_code: Some(101),
            },
        ));
        let report = build(&events);
        assert_eq!(report.verdict, "FAILING");
    }

    #[test]
    fn html_and_json_render_the_report() {
        let events = sample_events();
        let report = build(&events);
        let html = render_html(&report);
        assert!(html.contains("<!doctype html>"));
        assert!(html.contains("cargo test"));
        let json: serde_json::Value =
            serde_json::from_str(&render_json(&report)).expect("valid json");
        assert_eq!(json["session"], report.session);
        assert_eq!(json["checks"][0]["command"], "cargo test");
    }

    #[test]
    fn rendering_redacts_secrets_even_if_the_log_contains_them() {
        let dir = tempfile::tempdir().expect("temp dir");
        let session = dir.path().join("session-1");
        std::fs::create_dir_all(&session).expect("dir");
        let mut log = String::new();
        for (seq, event) in sample_events().into_iter().enumerate() {
            let event = Event::now(SessionId::new(), u64::try_from(seq).unwrap_or(0), event.kind);
            log.push_str(&event.to_jsonl().expect("encodes"));
        }
        std::fs::write(session.join("events.jsonl"), log).expect("write");
        let rendered = render_dir(&session, ReportFormat::Markdown).expect("render");
        assert!(!rendered.contains("abcdefghijklmnop1234"));
        assert!(rendered.contains("[REDACTED]"));
    }

    #[test]
    fn formats_parse_common_names() {
        assert_eq!(ReportFormat::parse("md"), Some(ReportFormat::Markdown));
        assert_eq!(ReportFormat::parse("HTML"), Some(ReportFormat::Html));
        assert_eq!(ReportFormat::parse("json"), Some(ReportFormat::Json));
        assert_eq!(ReportFormat::parse("pdf"), None);
    }
}
