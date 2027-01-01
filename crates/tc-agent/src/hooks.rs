//! Shell commands and scripts run at fixed points in a session.
//!
//! Hooks can be configured in `.truecode/hooks.toml`:
//!
//! ```toml
//! [[hook]]
//! event = "pre-tool"        # before a tool runs — can refuse it
//! matches = "write_file|patch"
//! command = "cargo fmt --check"
//!
//! [[hook]]
//! event = "post-tool"       # after a tool ran
//! matches = "write_file"
//! command = "cargo clippy -q"
//!
//! [[hook]]
//! event = "stop"            # once, when the run ends
//! command = "cargo test -q"
//! ```
//!
//! They can also be installed in project or global `settings.json` files in the
//! Claude Code hook shape:
//!
//! ```json
//! {
//!   "hooks": {
//!     "PreToolUse": [
//!       { "matcher": "Bash", "hooks": [{ "type": "command", "command": "my-lint" }] }
//!     ]
//!   }
//! }
//! ```
//!
//! JSON hooks receive a JSON payload on stdin (event name, session id, cwd, tool
//! name and input) and can answer with exit code 2 to refuse, or with JSON using
//! `decision: "block"` / `hookSpecificOutput.permissionDecision` and optional
//! additional context. Tool names are matched against both true-code names
//! (`shell`, `write_file`) and Claude-style aliases (`Bash`, `Write`).
//!
//! # A pre-tool hook can say no
//!
//! Exit code 2 refuses the tool call (and prompt submission or stop for the
//! matching events), and the hook's reason is given to the model. Any other
//! non-zero code is reported but does not block: a hook that is merely broken
//! must not make the agent unusable, while a hook that deliberately refuses
//! must be obeyed. Two codes, one clear distinction.
//!
//! # Hooks are not a security boundary
//!
//! They run with the user's full privileges, before the workspace check, and
//! configuration files in the repository are trusted. Anyone who can land a
//! commit can run a command on the next session. That is the same trust model as
//! a `Makefile` or a git hook, and it is stated here rather than discovered.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use tokio::io::AsyncWriteExt as _;

/// File name inside `.truecode/`.
pub const HOOKS_FILE: &str = "hooks.toml";

/// How long a hook may run before it is killed when no timeout is configured.
///
/// A hook that hangs would hang the agent, and the most common cause is a
/// command that decided to wait for input nobody is going to type.
pub const HOOK_TIMEOUT: Duration = Duration::from_secs(60);

/// Absolute bounds for per-hook timeouts configured in settings JSON.
const MIN_TIMEOUT_MS: u64 = 1_000;
const MAX_TIMEOUT_MS: u64 = 600_000;

/// Maximum hook output retained as context.
const MAX_OUTPUT_BYTES: usize = 16_000;

/// Exit code by which a pre-tool hook refuses the call.
pub const REFUSE: i32 = 2;

/// When a hook runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Before a tool runs. May refuse it with exit code [`REFUSE`].
    PreTool,
    /// After a tool ran.
    PostTool,
    /// Once, when the run ends.
    Stop,
    /// Before a user's prompt is sent to the model.
    UserPromptSubmit,
    /// When a session begins.
    SessionStart,
    /// When a session ends.
    SessionEnd,
    /// When the agent emits a notification.
    Notification,
    /// When a subagent finishes.
    SubagentStop,
    /// Before conversation compaction.
    PreCompact,
}

impl Event {
    /// Parses the kebab-case and Claude-style event names used in config files.
    ///
    /// Matching is tolerant of case, hyphens and underscores so both
    /// `pre-tool` (TOML) and `PreToolUse` (JSON) resolve to the same event.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let key: String = value
            .chars()
            .filter(|ch| !matches!(ch, '-' | '_' | ' '))
            .collect::<String>()
            .to_ascii_lowercase();
        match key.as_str() {
            "pretool" | "pretooluse" => Some(Self::PreTool),
            "posttool" | "posttooluse" => Some(Self::PostTool),
            "stop" => Some(Self::Stop),
            "userpromptsubmit" => Some(Self::UserPromptSubmit),
            "sessionstart" => Some(Self::SessionStart),
            "sessionend" => Some(Self::SessionEnd),
            "notification" => Some(Self::Notification),
            "subagentstop" => Some(Self::SubagentStop),
            "precompact" => Some(Self::PreCompact),
            _ => None,
        }
    }

    /// The kebab-case name used by true-code and JSON output.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PreTool => "pre-tool",
            Self::PostTool => "post-tool",
            Self::Stop => "stop",
            Self::UserPromptSubmit => "user-prompt-submit",
            Self::SessionStart => "session-start",
            Self::SessionEnd => "session-end",
            Self::Notification => "notification",
            Self::SubagentStop => "subagent-stop",
            Self::PreCompact => "pre-compact",
        }
    }

    /// The Claude-compatible event name sent to hooks on stdin.
    #[must_use]
    pub const fn claude_name(self) -> &'static str {
        match self {
            Self::PreTool => "PreToolUse",
            Self::PostTool => "PostToolUse",
            Self::Stop => "Stop",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::SessionStart => "SessionStart",
            Self::SessionEnd => "SessionEnd",
            Self::Notification => "Notification",
            Self::SubagentStop => "SubagentStop",
            Self::PreCompact => "PreCompact",
        }
    }

    /// Whether this event is about a tool and honours `matches` patterns.
    #[must_use]
    pub const fn is_tool_event(self) -> bool {
        matches!(self, Self::PreTool | Self::PostTool)
    }

    /// Whether exit code [`REFUSE`] blocks the action for this event.
    #[must_use]
    pub const fn refuses_with_exit_code(self) -> bool {
        matches!(self, Self::PreTool | Self::UserPromptSubmit | Self::Stop | Self::PreCompact)
    }
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown hook event `{raw}` — use pre-tool, post-tool, stop, user-prompt-submit, session-start, session-end, notification, subagent-stop or pre-compact"
            ))
        })
    }
}

/// One configured hook.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    /// When to run it.
    pub event: Event,

    /// Regex the tool name (or its Claude alias) must match. Absent means every
    /// tool. Ignored for events that are not tool events.
    #[serde(default)]
    pub matches: Option<String>,

    /// The command line, run through the platform shell.
    pub command: String,

    /// Optional timeout in milliseconds, overriding [`HOOK_TIMEOUT`].
    #[serde(default)]
    pub timeout_ms: Option<u64>,

    /// Optional display name, useful for hook lists and debugging.
    #[serde(default)]
    pub name: Option<String>,
}

impl Hook {
    /// The timeout for this hook, clamped to a safe range.
    fn timeout(&self) -> Duration {
        let ms = self
            .timeout_ms
            .unwrap_or_else(|| u64::try_from(HOOK_TIMEOUT.as_millis()).unwrap_or(u64::MAX));
        Duration::from_millis(ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS))
    }

    /// A short identity for error messages.
    fn identity(&self) -> String {
        self.name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| self.command.clone())
    }
}

/// Everything read from `hooks.toml`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hooks {
    /// The configured hooks, in file order.
    #[serde(default, rename = "hook")]
    pub hooks: Vec<Hook>,
}

/// Why hooks could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum HookError {
    /// The file exists but could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The path involved.
        path: String,
        /// The underlying error.
        source: std::io::Error,
    },

    /// The file is not valid TOML, or does not match the expected shape.
    #[error("{path} is not a valid hook list: {source}")]
    Parse {
        /// The path involved.
        path: String,
        /// What TOML said.
        source: toml::de::Error,
    },

    /// A `matches` pattern is not a valid regex.
    #[error("hook for `{command}` has an invalid `matches` pattern: {source}")]
    Pattern {
        /// The hook's command, to identify it.
        command: String,
        /// What the regex engine said.
        source: regex::Error,
    },

    /// Settings JSON hooks could not be loaded.
    #[error("hooks from settings could not be loaded: {0}")]
    Settings(String),
}

/// What a hook did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It ran and was happy.
    Passed,
    /// A hook refused the action, with this reason.
    Refused(String),
    /// It failed, but not in a way that blocks. Reported, not enforced.
    Failed(String),
}

/// What the agent gives a hook about the current event.
#[derive(Debug, Clone, Default)]
pub struct HookPayload {
    /// Tool name, for tool events.
    pub tool: Option<String>,
    /// Tool arguments, for tool events.
    pub tool_input: Option<Value>,
    /// User prompt, for `UserPromptSubmit`.
    pub prompt: Option<String>,
    /// Session id.
    pub session_id: String,
    /// Current subagent thread id, when the session is threaded.
    pub thread_id: Option<String>,
    /// Optional additional event-specific text.
    pub event_detail: Option<String>,
}

/// One hook execution result, with any text the hook wants shown to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRun {
    /// Passed, refused or failed.
    pub outcome: Outcome,
    /// Extra context from stdout or a JSON field such as `additionalContext`.
    pub output: String,
}

/// The hooks for a project, with their patterns already compiled.
#[derive(Debug, Default, Clone)]
pub struct HookSet {
    entries: Vec<(Hook, Option<regex::Regex>)>,
}

impl HookSet {
    /// Loads `.truecode/hooks.toml` and JSON hooks from settings, or an empty
    /// set if neither exists.
    ///
    /// Patterns are compiled here rather than at match time, so a bad regex is a
    /// startup error instead of a surprise halfway through a run.
    ///
    /// # Errors
    ///
    /// Returns an error if a file exists but cannot be read or parsed, or if a
    /// `matches` pattern is not a valid regex.
    pub fn load(root: &Path) -> Result<Self, HookError> {
        let mut set = Self::default();
        let path = root.join(tc_config::PROJECT_DIR).join(HOOKS_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let hooks: Hooks = toml::from_str(&text).map_err(|source| HookError::Parse {
                    path: path.display().to_string(),
                    source,
                })?;
                set = Self::compile(hooks)?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(HookError::Read { path: path.display().to_string(), source });
            }
        }

        let loaded = tc_config::settings::Settings::load(root)
            .map_err(|err| HookError::Settings(err.to_string()))?;
        set.extend_entries(&loaded.settings.hook_entries())?;
        let plugin_hooks = crate::plugins::collect_hooks(root);
        set.extend_entries(&plugin_hooks)?;
        Ok(set)
    }

    /// Compiles an already-parsed hook list.
    ///
    /// # Errors
    ///
    /// Returns an error if a `matches` pattern is not a valid regex.
    pub fn compile(hooks: Hooks) -> Result<Self, HookError> {
        let mut entries = Vec::new();
        for hook in hooks.hooks {
            entries.push(compile_one(hook)?);
        }
        Ok(Self { entries })
    }

    /// Appends hooks from settings or a plugin manifest.
    ///
    /// Unknown event names are skipped with a warning, so a file written for a
    /// newer harness does not stop this one from running.
    ///
    /// # Errors
    ///
    /// Returns an error if a `matcher` is not a valid regex.
    pub fn extend_entries(
        &mut self,
        entries: &[tc_config::settings::HookEntry],
    ) -> Result<(), HookError> {
        for entry in entries {
            let Some(event) = Event::parse(&entry.event) else {
                tracing::warn!(event = %entry.event, "skipping hook with an unknown event");
                continue;
            };
            let hook = Hook {
                event,
                matches: entry.matcher.clone().filter(|pattern| !pattern.trim().is_empty()),
                command: entry.command.clone(),
                timeout_ms: entry.timeout_ms,
                name: entry.name.clone(),
            };
            self.entries.push(compile_one(hook)?);
        }
        Ok(())
    }

    /// How many hooks are configured.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no hooks at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every configured hook, for `truecode hooks`.
    pub fn iter(&self) -> impl Iterator<Item = &Hook> {
        self.entries.iter().map(|(hook, _)| hook)
    }

    /// The hooks that apply to an event and, for tool events, a tool name.
    fn matching<'a>(
        &'a self,
        event: Event,
        payload: &'a HookPayload,
    ) -> impl Iterator<Item = &'a Hook> + 'a {
        let tool = payload.tool.as_deref().unwrap_or("");
        self.entries
            .iter()
            .filter(move |(hook, pattern)| {
                hook.event == event
                    && (!event.is_tool_event()
                        || pattern.as_ref().is_none_or(|pattern| tool_matches(pattern, tool)))
            })
            .map(|(hook, _)| hook)
    }

    /// Runs the hooks for an event, stopping at the first refusal.
    ///
    /// Stops at the first refusal because the action is not going to run
    /// anyway; continuing would spend time on checks whose result nobody will
    /// read. This compatibility wrapper drops hook output; callers that want
    /// context should use [`Self::run_rich`].
    pub async fn run(&self, event: Event, tool: &str, root: &Path) -> Vec<Outcome> {
        let payload = HookPayload {
            tool: event.is_tool_event().then(|| tool.to_owned()),
            ..HookPayload::default()
        };
        self.run_rich(event, root, &payload).await.into_iter().map(|run| run.outcome).collect()
    }

    /// Runs the hooks for an event with a full payload, preserving output text.
    pub async fn run_rich(&self, event: Event, root: &Path, payload: &HookPayload) -> Vec<HookRun> {
        let mut results = Vec::new();
        for hook in self.matching(event, payload) {
            let result = execute(hook, root, event, payload).await;
            let refused = matches!(result.outcome, Outcome::Refused(_));
            results.push(result);
            if refused {
                break;
            }
        }
        results
    }
}

/// Compiles one hook entry's matcher.
fn compile_one(hook: Hook) -> Result<(Hook, Option<regex::Regex>), HookError> {
    let pattern = match &hook.matches {
        Some(pattern) => Some(
            regex::Regex::new(pattern)
                .map_err(|source| HookError::Pattern { command: hook.command.clone(), source })?,
        ),
        None => None,
    };
    Ok((hook, pattern))
}

/// Claude-style names for true-code tools, so existing hook matchers work.
fn claude_aliases(tool: &str) -> &'static [&'static str] {
    match tool {
        "shell" => &["Bash"],
        "read_file" | "list_dir" => &["Read"],
        "glob" => &["Glob"],
        "grep" => &["Grep"],
        "write_file" => &["Write"],
        "patch" | "multi_edit" => &["Edit", "Write"],
        "web_fetch" => &["WebFetch"],
        "subagent" => &["Task", "Agent"],
        "todo" => &["TodoWrite"],
        "skill" => &["Skill"],
        "mcp" => &["Mcp"],
        _ => &[],
    }
}

/// Matches a tool name or one of its Claude aliases.
fn tool_matches(pattern: &regex::Regex, tool: &str) -> bool {
    pattern.is_match(tool) || claude_aliases(tool).iter().any(|alias| pattern.is_match(alias))
}

/// Builds the JSON payload written to a hook's stdin.
#[must_use]
pub fn payload_json(event: Event, root: &Path, payload: &HookPayload) -> Value {
    let mut map = Map::new();
    map.insert("hook_event_name".to_owned(), Value::String(event.claude_name().to_owned()));
    map.insert("event".to_owned(), Value::String(event.label().to_owned()));
    map.insert("session_id".to_owned(), Value::String(payload.session_id.clone()));
    map.insert("cwd".to_owned(), Value::String(root.display().to_string()));
    if let Some(tool) = &payload.tool {
        map.insert("tool_name".to_owned(), Value::String(tool.clone()));
    }
    if let Some(input) = &payload.tool_input {
        map.insert("tool_input".to_owned(), input.clone());
    }
    if let Some(prompt) = &payload.prompt {
        map.insert("prompt".to_owned(), Value::String(prompt.clone()));
    }
    if let Some(thread_id) = &payload.thread_id {
        map.insert("thread_id".to_owned(), Value::String(thread_id.clone()));
    }
    if let Some(detail) = &payload.event_detail {
        map.insert("event_detail".to_owned(), Value::String(detail.clone()));
    }
    Value::Object(map)
}

/// Runs one hook and interprets its result.
async fn execute(hook: &Hook, root: &Path, event: Event, payload: &HookPayload) -> HookRun {
    let timeout = hook.timeout();
    let identity = hook.identity();
    let stdin_json = payload_json(event, root, payload).to_string();

    let mut command = if cfg!(windows) {
        let mut command = tokio::process::Command::new("cmd");
        command.arg("/C").arg(&hook.command);
        command
    } else {
        let mut command = tokio::process::Command::new("sh");
        command.arg("-c").arg(&hook.command);
        command
    };
    command
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("TRUECODE_HOOK_EVENT", event.label())
        .env("TRUECODE_PROJECT_ROOT", root)
        .env("TRUECODE_SESSION_ID", &payload.session_id)
        .env("CLAUDE_PROJECT_DIR", root);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            return HookRun {
                outcome: Outcome::Failed(format!("hook `{identity}` could not start: {err}")),
                output: String::new(),
            };
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_json.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let run = tokio::time::timeout(timeout, child.wait_with_output()).await;
    let output = match run {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => {
            return HookRun {
                outcome: Outcome::Failed(format!("hook `{identity}` failed: {err}")),
                output: String::new(),
            };
        }
        Err(_) => {
            return HookRun {
                outcome: Outcome::Failed(format!(
                    "hook `{identity}` was killed after {} ms",
                    timeout.as_millis()
                )),
                output: String::new(),
            };
        }
    };

    if tc_tools::labs::enabled(root, "net-ledger") {
        tc_tools::labs::record_network(
            root,
            "hook",
            &format!("hook:{}", event.label()),
            output.stdout.len() + output.stderr.len(),
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_result(hook, event, output.status.success(), output.status.code(), &stdout, &stderr)
}

/// Interprets a hook's exit code and output.
///
/// Kept as a pure function so the protocol can be tested without spawning a
/// shell.
fn parse_result(
    hook: &Hook,
    event: Event,
    success: bool,
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> HookRun {
    let identity = hook.identity();
    let stdout_raw = stdout.trim();
    let stderr_text = clip(stderr.trim(), MAX_OUTPUT_BYTES);
    let json = serde_json::from_str::<Value>(stdout_raw).ok().filter(Value::is_object);

    if success {
        if let Some(value) = &json {
            let context = json_context(value);
            if let Some(reason) = json_block_reason(value) {
                return HookRun { outcome: Outcome::Refused(reason), output: context };
            }
            return HookRun { outcome: Outcome::Passed, output: context };
        }
        return HookRun { outcome: Outcome::Passed, output: clip(stdout_raw, MAX_OUTPUT_BYTES) };
    }

    let json_reason = json
        .as_ref()
        .and_then(|value| json_block_reason(value).or_else(|| json_reason_field(value)));
    let plain_reason = if !stderr_text.is_empty() {
        stderr_text
    } else if json.is_none() {
        clip(stdout_raw, MAX_OUTPUT_BYTES)
    } else {
        String::new()
    };
    let reason = json_reason.or_else(|| (!plain_reason.is_empty()).then_some(plain_reason));

    if code == Some(REFUSE) && event.refuses_with_exit_code() {
        let reason = reason.unwrap_or_else(|| format!("refused by the hook `{identity}`"));
        return HookRun { outcome: Outcome::Refused(reason), output: String::new() };
    }

    let detail = reason.unwrap_or_else(|| {
        code.map_or_else(|| "terminated by a signal".to_owned(), |code| format!("exit code {code}"))
    });
    HookRun {
        outcome: Outcome::Failed(format!("hook `{identity}` failed: {detail}")),
        output: String::new(),
    }
}

/// Extracts a blocking decision from a Claude-style JSON hook response.
fn json_block_reason(value: &Value) -> Option<String> {
    if value.get("continue").and_then(Value::as_bool) == Some(false) {
        return Some(
            string_field(value, "stopReason").unwrap_or_else(|| "stopped by hook".to_owned()),
        );
    }
    if string_field(value, "decision").as_deref() == Some("block") {
        return Some(json_reason_field(value).unwrap_or_else(|| "blocked by hook".to_owned()));
    }
    if let Some(specific) = value.get("hookSpecificOutput") {
        match string_field(specific, "permissionDecision").as_deref() {
            Some("deny") => {
                return Some(
                    string_field(specific, "permissionDecisionReason")
                        .or_else(|| string_field(value, "reason"))
                        .unwrap_or_else(|| "denied by hook".to_owned()),
                );
            }
            Some("ask") => {
                let reason = string_field(specific, "permissionDecisionReason")
                    .or_else(|| string_field(value, "reason"))
                    .unwrap_or_else(|| "approval required".to_owned());
                return Some(format!("hook requires confirmation: {reason}"));
            }
            _ => {}
        }
    }
    string_field(value, "stopReason")
}

/// Finds the human-readable refusal reason in a JSON response.
fn json_reason_field(value: &Value) -> Option<String> {
    string_field(value, "reason")
        .or_else(|| string_field(value, "permissionDecisionReason"))
        .or_else(|| {
            value
                .get("hookSpecificOutput")
                .and_then(|specific| string_field(specific, "permissionDecisionReason"))
        })
}

/// Collects additional context fields from a JSON response.
fn json_context(value: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    for key in ["systemMessage", "additionalContext"] {
        if let Some(text) = string_field(value, key) {
            push_unique(&mut parts, text);
        }
    }
    if let Some(specific) = value.get("hookSpecificOutput") {
        if let Some(text) = string_field(specific, "additionalContext") {
            push_unique(&mut parts, text);
        }
        if let Some(updated) = specific.get("updatedMCPToolOutput").filter(|value| !value.is_null())
        {
            let text = updated.as_str().map_or_else(|| updated.to_string(), str::to_owned);
            push_unique(&mut parts, clip(text.trim(), MAX_OUTPUT_BYTES));
        }
    }
    clip(parts.join("\n\n").trim(), MAX_OUTPUT_BYTES)
}

fn push_unique(parts: &mut Vec<String>, text: String) {
    if !text.is_empty() && !parts.contains(&text) {
        parts.push(text);
    }
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| clip(text, MAX_OUTPUT_BYTES))
}

fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n[truncated]", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hooks(toml: &str) -> HookSet {
        HookSet::compile(toml::from_str(toml).expect("parses")).expect("compiles")
    }

    fn root() -> std::path::PathBuf {
        std::env::current_dir().expect("cwd")
    }

    fn hook(event: Event) -> Hook {
        Hook { event, matches: None, command: "check".to_owned(), timeout_ms: None, name: None }
    }

    #[test]
    fn a_project_with_no_hook_file_is_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");

        assert!(HookSet::load(dir.path()).expect("missing is fine").is_empty());
    }

    #[test]
    fn an_invalid_pattern_is_caught_at_load_rather_than_mid_run() {
        let broken: Hooks =
            toml::from_str("[[hook]]\nevent = \"pre-tool\"\nmatches = \"[\"\ncommand = \"x\"")
                .expect("parses as TOML");

        assert!(HookSet::compile(broken).is_err());
    }

    #[test]
    fn event_names_accept_kebab_and_claude_pascal_case() {
        assert_eq!(Event::parse("pre-tool"), Some(Event::PreTool));
        assert_eq!(Event::parse("PreToolUse"), Some(Event::PreTool));
        assert_eq!(Event::parse("PostToolUse"), Some(Event::PostTool));
        assert_eq!(Event::parse("user_prompt_submit"), Some(Event::UserPromptSubmit));
        assert_eq!(Event::parse("stop"), Some(Event::Stop));
        let parsed: Hooks =
            toml::from_str("[[hook]]\nevent = \"PreToolUse\"\ncommand = \"x\"").expect("parses");
        assert_eq!(parsed.hooks[0].event, Event::PreTool);
    }

    #[test]
    fn claude_tool_aliases_match_true_code_names() {
        let write = regex::Regex::new("Write").expect("regex");
        let bash = regex::Regex::new("Bash").expect("regex");
        assert!(tool_matches(&write, "write_file"));
        assert!(tool_matches(&bash, "shell"));
        assert!(!tool_matches(&write, "read_file"));
    }

    #[test]
    fn settings_json_hooks_are_loaded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let project = dir.path().join(".truecode");
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(
            project.join("settings.json"),
            r#"{
              "hooks": {
                "PreToolUse": [
                  { "matcher": "Bash", "hooks": [{ "type": "command", "command": "echo checked", "timeout": 5 }] }
                ],
                "UnknownEvent": [{ "hooks": [{ "command": "ignored" }] }]
              }
            }"#,
        )
        .expect("write settings");

        let set = HookSet::load(dir.path()).expect("loads settings hooks");
        let loaded = set.iter().find(|hook| hook.command == "echo checked").expect("hook present");
        assert_eq!(loaded.event, Event::PreTool);
        assert_eq!(loaded.matches.as_deref(), Some("Bash"));
        assert_eq!(loaded.timeout_ms, Some(5_000));
    }

    #[test]
    fn extending_a_set_with_plugin_entries_works() {
        let mut set = HookSet::default();
        let entries = vec![tc_config::settings::HookEntry {
            name: None,
            event: "PostToolUse".to_owned(),
            matcher: Some("write_file".to_owned()),
            command: "cargo fmt".to_owned(),
            timeout_ms: Some(2_000),
        }];
        set.extend_entries(&entries).expect("compiles");
        let stored = set.iter().next().expect("one hook");
        assert_eq!(stored.event, Event::PostTool);
        assert_eq!(stored.matches.as_deref(), Some("write_file"));
    }

    #[test]
    fn payload_contains_claude_compatible_fields() {
        let payload = HookPayload {
            tool: Some("write_file".to_owned()),
            tool_input: Some(serde_json::json!({ "path": "a.rs" })),
            prompt: Some("fix it".to_owned()),
            session_id: "s1".to_owned(),
            thread_id: Some("t1".to_owned()),
            event_detail: None,
        };
        let json = payload_json(Event::PreTool, Path::new("."), &payload);
        assert_eq!(json["hook_event_name"], "PreToolUse");
        assert_eq!(json["tool_name"], "write_file");
        assert_eq!(json["tool_input"]["path"], "a.rs");
        assert_eq!(json["session_id"], "s1");
        assert_eq!(json["thread_id"], "t1");
    }

    #[test]
    fn json_block_and_permission_decisions_are_interpreted() {
        let block = parse_result(
            &hook(Event::PreTool),
            Event::PreTool,
            true,
            Some(0),
            r#"{"decision":"block","reason":"secret in diff"}"#,
            "",
        );
        assert_eq!(block.outcome, Outcome::Refused("secret in diff".to_owned()));

        let deny = parse_result(
            &hook(Event::PreTool),
            Event::PreTool,
            true,
            Some(0),
            r#"{"hookSpecificOutput":{"permissionDecision":"deny","permissionDecisionReason":"no"}}"#,
            "",
        );
        assert_eq!(deny.outcome, Outcome::Refused("no".to_owned()));

        let ask = parse_result(
            &hook(Event::PreTool),
            Event::PreTool,
            true,
            Some(0),
            r#"{"hookSpecificOutput":{"permissionDecision":"ask","permissionDecisionReason":"confirm"}}"#,
            "",
        );
        assert!(matches!(ask.outcome, Outcome::Refused(reason) if reason.contains("confirmation")));

        let allow = parse_result(
            &hook(Event::PreTool),
            Event::PreTool,
            true,
            Some(0),
            r#"{"hookSpecificOutput":{"permissionDecision":"allow","additionalContext":"lint passed"}}"#,
            "",
        );
        assert_eq!(allow.outcome, Outcome::Passed);
        assert_eq!(allow.output, "lint passed");
    }

    #[test]
    fn exit_code_two_refuses_before_tool_but_fails_after_it() {
        let before = parse_result(&hook(Event::PreTool), Event::PreTool, false, Some(2), "", "no");
        assert_eq!(before.outcome, Outcome::Refused("no".to_owned()));

        let after = parse_result(&hook(Event::PostTool), Event::PostTool, false, Some(2), "", "no");
        assert!(matches!(after.outcome, Outcome::Failed(detail) if detail.contains("no")));

        let prompt = parse_result(
            &hook(Event::UserPromptSubmit),
            Event::UserPromptSubmit,
            false,
            Some(2),
            "",
            "blocked",
        );
        assert_eq!(prompt.outcome, Outcome::Refused("blocked".to_owned()));
    }

    #[test]
    fn plain_stdout_becomes_context_on_success() {
        let result = parse_result(
            &hook(Event::PostTool),
            Event::PostTool,
            true,
            Some(0),
            "  clippy is happy  ",
            "",
        );
        assert_eq!(result.outcome, Outcome::Passed);
        assert_eq!(result.output, "clippy is happy");
    }

    #[tokio::test]
    async fn a_hook_only_runs_for_a_tool_its_pattern_matches() {
        let set =
            hooks("[[hook]]\nevent = \"pre-tool\"\nmatches = \"write_file\"\ncommand = \"exit 0\"");

        assert_eq!(set.run(Event::PreTool, "read_file", &root()).await.len(), 0);
        assert_eq!(set.run(Event::PreTool, "write_file", &root()).await.len(), 1);
    }

    #[tokio::test]
    async fn a_hook_with_no_pattern_runs_for_every_tool() {
        let set = hooks("[[hook]]\nevent = \"pre-tool\"\ncommand = \"exit 0\"");

        assert_eq!(set.run(Event::PreTool, "anything", &root()).await, [Outcome::Passed]);
    }

    #[tokio::test]
    async fn exit_code_two_refuses_the_call() {
        let set = hooks("[[hook]]\nevent = \"pre-tool\"\ncommand = \"exit 2\"");

        let outcomes = set.run(Event::PreTool, "write_file", &root()).await;

        assert!(matches!(outcomes[0], Outcome::Refused(_)), "got {outcomes:?}");
    }

    #[tokio::test]
    async fn any_other_failure_is_reported_but_does_not_block() {
        // A hook that is merely broken must not make the agent unusable.
        let set = hooks("[[hook]]\nevent = \"pre-tool\"\ncommand = \"exit 1\"");

        let outcomes = set.run(Event::PreTool, "write_file", &root()).await;

        assert!(matches!(outcomes[0], Outcome::Failed(_)), "got {outcomes:?}");
    }

    #[tokio::test]
    async fn exit_code_two_after_the_fact_is_a_failure_not_a_refusal() {
        // There is nothing left to refuse once the tool has run.
        let set = hooks("[[hook]]\nevent = \"post-tool\"\ncommand = \"exit 2\"");

        let outcomes = set.run(Event::PostTool, "write_file", &root()).await;

        assert!(matches!(outcomes[0], Outcome::Failed(_)), "got {outcomes:?}");
    }

    #[tokio::test]
    async fn a_refusal_stops_the_hooks_behind_it() {
        // The tool is not going to run; the rest would be wasted time.
        let set = hooks(
            "[[hook]]\nevent = \"pre-tool\"\ncommand = \"exit 2\"\n\
             [[hook]]\nevent = \"pre-tool\"\ncommand = \"exit 0\"",
        );

        assert_eq!(set.run(Event::PreTool, "write_file", &root()).await.len(), 1);
    }

    #[tokio::test]
    async fn a_stop_hook_ignores_the_tool_pattern() {
        let set =
            hooks("[[hook]]\nevent = \"stop\"\nmatches = \"never_matches\"\ncommand = \"exit 0\"");

        assert_eq!(set.run(Event::Stop, "", &root()).await, [Outcome::Passed]);
    }
}
