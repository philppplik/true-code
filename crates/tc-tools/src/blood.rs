//! Experimental integration for the Blood toolchain (Labs-only).
//!
//! Blood is an early pre-alpha language: it changes often and may be unstable
//! or unsafe for production work. This tool is therefore an experimental
//! true-code Labs feature, off by default, and only offered when the `blood`
//! lab is explicitly enabled. It does not guess arguments or run arbitrary
//! commands: only five fixed, read-oriented toolchain verbs are supported.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use crate::{Effect, Risk, Tool, ToolContext, ToolError, required_str};

/// Where to get Blood. It is pre-alpha software; link users to the installer.
pub const BLOOD_INSTALL_HINT: &str = "https://blood-lang.org/install.sh";

/// How long one Blood invocation may take before it is killed.
const TIMEOUT: Duration = Duration::from_secs(120);

/// Cap on captured stdout or stderr before passing through the tool context cap.
const MAX_CAPTURE_BYTES: usize = 30_000;

/// Default Windows executable extensions, used when `PATHEXT` is absent.
const DEFAULT_PATHEXT: &str = ".EXE;.CMD;.BAT;.COM";

/// The fixed Blood toolchain actions this tool supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BloodAction {
    /// Print the installed Blood compiler version.
    Version,
    /// Typecheck and ownership-check the project.
    Check,
    /// Run Blood's linter.
    Lint,
    /// Run project tests, optionally filtered by name.
    Test,
    /// Show the language guide, optionally for one topic.
    Guide,
}

impl BloodAction {
    /// Parses an action name from a model tool call.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "version" => Some(Self::Version),
            "check" => Some(Self::Check),
            "lint" => Some(Self::Lint),
            "test" => Some(Self::Test),
            "guide" => Some(Self::Guide),
            _ => None,
        }
    }

    /// The action name used in the JSON schema and error messages.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Version => "version",
            Self::Check => "check",
            Self::Lint => "lint",
            Self::Test => "test",
            Self::Guide => "guide",
        }
    }
}

/// Runs a small, fixed subset of the Blood toolchain in the project directory.
///
/// This is an experimental Labs tool; it starts a local process and therefore
/// goes through the same approval and Full-mode gate as other command tools.
#[derive(Debug)]
pub struct BloodTool;

#[derive(Debug, Clone, PartialEq, Eq)]
struct BloodCall {
    action: BloodAction,
    filter: Option<String>,
    topic: Option<String>,
}

impl BloodCall {
    fn args(&self) -> Vec<String> {
        match self.action {
            BloodAction::Version => vec!["--version".to_owned()],
            BloodAction::Check => vec!["check".to_owned()],
            BloodAction::Lint => vec!["lint".to_owned()],
            BloodAction::Test => {
                let mut args = vec!["test".to_owned()];
                if let Some(filter) = &self.filter {
                    args.push("-k".to_owned());
                    args.push(filter.clone());
                }
                args
            }
            BloodAction::Guide => {
                let mut args = vec!["guide".to_owned()];
                if let Some(topic) = &self.topic {
                    args.push(topic.clone());
                }
                args
            }
        }
    }

    fn command_line(&self) -> String {
        format!("blood {}", self.args().join(" "))
    }
}

fn invalid(detail: impl Into<String>) -> ToolError {
    ToolError::InvalidInput { tool: "blood".to_owned(), detail: detail.into() }
}

fn is_filter_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':' | '.' | '-')
}

fn is_topic_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')
}

fn optional_string(input: &serde_json::Value, key: &str) -> Result<Option<String>, ToolError> {
    match input.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(value)) => Ok(Some(value.trim().to_owned())),
        Some(_) => Err(invalid(format!("`{key}` must be a string"))),
    }
}

fn validate_optional(
    raw: Option<String>,
    name: &str,
    max_len: usize,
    allowed: fn(char) -> bool,
) -> Result<Option<String>, ToolError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    if value.is_empty() {
        return Err(invalid(format!("`{name}` must not be empty when provided")));
    }
    if value.len() > max_len {
        return Err(invalid(format!("`{name}` must be at most {max_len} characters")));
    }
    if !value.chars().all(allowed) {
        return Err(invalid(format!(
            "`{name}` contains unsupported characters; use only letters, digits and safe punctuation"
        )));
    }
    Ok(Some(value))
}

fn parse_call(input: &serde_json::Value) -> Result<BloodCall, ToolError> {
    let raw_action = required_str(input, "blood", "action")?;
    let action = BloodAction::parse(&raw_action).ok_or_else(|| {
        invalid(format!(
            "unknown Blood action `{raw_action}` — use version, check, lint, test or guide"
        ))
    })?;

    let raw_filter = optional_string(input, "filter")?;
    let raw_topic = optional_string(input, "topic")?;
    if raw_filter.is_some() && action != BloodAction::Test {
        return Err(invalid("`filter` only applies to the `test` action"));
    }
    if raw_topic.is_some() && action != BloodAction::Guide {
        return Err(invalid("`topic` only applies to the `guide` action"));
    }

    let filter = validate_optional(raw_filter, "filter", 64, is_filter_char)?;
    let topic = validate_optional(raw_topic, "topic", 32, is_topic_char)?;
    Ok(BloodCall { action, filter, topic })
}

/// Finds the Blood executable.
///
/// `BLOOD_BIN` wins when it points to an existing file; otherwise `PATH` is
/// searched. On Windows both `blood.exe` and the `PATHEXT` extensions are tried.
#[must_use]
pub fn resolve() -> Option<PathBuf> {
    let blood_bin = std::env::var_os("BLOOD_BIN");
    let path = std::env::var_os("PATH");
    let pathext = std::env::var_os("PATHEXT");
    resolve_from(blood_bin.as_deref(), path.as_deref(), pathext.as_deref())
}

fn resolve_from(
    blood_bin: Option<&OsStr>,
    path_var: Option<&OsStr>,
    pathext: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(raw) = blood_bin
        && !raw.is_empty()
    {
        let explicit = PathBuf::from(raw);
        if explicit.is_file() {
            return Some(explicit);
        }
    }

    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if cfg!(windows) {
            let plain = dir.join("blood");
            if plain.is_file() {
                return Some(plain);
            }
            // Always try `.exe`, even when PATHEXT is absent or incomplete.
            let mut extensions = vec!["exe".to_owned()];
            let raw_ext = pathext
                .and_then(OsStr::to_str)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(DEFAULT_PATHEXT);
            for ext in raw_ext.split(';') {
                let ext = ext.trim().trim_start_matches('.');
                if !ext.is_empty()
                    && !extensions.iter().any(|known| known.eq_ignore_ascii_case(ext))
                {
                    extensions.push(ext.to_owned());
                }
            }
            for ext in extensions {
                let candidate = dir.join(format!("blood.{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        } else {
            let candidate = dir.join("blood");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Whether a local Blood executable was found.
#[must_use]
pub fn is_available() -> bool {
    resolve().is_some()
}

/// A short status line for `/labs` and `truecode labs`.
///
/// Blood is always described as pre-alpha and experimental; never present it as
/// production-ready.
#[must_use]
pub fn describe() -> String {
    match resolve() {
        Some(path) => format!(
            "Blood is available at {} (pre-alpha, experimental Labs feature; it may be unstable and is not production-ready).",
            path.display()
        ),
        None => format!(
            "Blood is not installed (pre-alpha lab feature, experimental and possibly unstable). Install it from {BLOOD_INSTALL_HINT} to try the experimental Blood integration."
        ),
    }
}

fn render_output(command: &str, output: &std::process::Output) -> String {
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut rendered = format!("$ {command}\nexit code: {code}\n");
    let has_stdout = !stdout.trim().is_empty();
    let has_stderr = !stderr.trim().is_empty();
    if has_stdout {
        rendered.push_str("\n--- stdout ---\n");
        rendered.push_str(&crate::truncate_to(stdout.into_owned(), MAX_CAPTURE_BYTES));
    }
    if has_stderr {
        rendered.push_str("\n--- stderr ---\n");
        rendered.push_str(&crate::truncate_to(stderr.into_owned(), MAX_CAPTURE_BYTES));
    }
    if !has_stdout && !has_stderr {
        rendered.push_str("\n(no output)\n");
    }
    rendered
}

async fn execute(
    binary: Option<PathBuf>,
    call: &BloodCall,
    ctx: &ToolContext,
) -> Result<String, ToolError> {
    let Some(binary) = binary else {
        return Err(invalid(format!(
            "Blood is not installed. Blood is early pre-alpha, experimental software and this integration is a Labs feature; install it from {BLOOD_INSTALL_HINT} (or set BLOOD_BIN) to use it."
        )));
    };

    let args = call.args();
    let command = call.command_line();
    let child = tokio::process::Command::new(&binary)
        .args(&args)
        .current_dir(ctx.root())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|source| ToolError::Io { operation: "start", path: command.clone(), source })?;

    let output = match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
        Ok(result) => result.map_err(|source| ToolError::Io {
            operation: "run",
            path: command.clone(),
            source,
        })?,
        Err(_) => {
            return Err(invalid(format!(
                "`{command}` did not finish within {} seconds and was killed.",
                TIMEOUT.as_secs()
            )));
        }
    };

    Ok(ctx.truncate(render_output(&command, &output)))
}

#[async_trait::async_trait]
impl Tool for BloodTool {
    fn name(&self) -> &'static str {
        "blood"
    }

    fn description(&self) -> &'static str {
        "Run the local Blood toolchain (pre-alpha, experimental Labs feature): version, check, \
         lint, test or guide. Blood is young and may be unstable; use it only when the project \
         deliberately uses Blood. This only works when the Blood lab is enabled and the binary \
         is installed locally; it never downloads anything."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["version", "check", "lint", "test", "guide"],
                    "description": "Blood toolchain action to run."
                },
                "filter": {
                    "type": "string",
                    "description": "Optional test-name filter for action `test` (letters, digits, _ : . -, up to 64 chars)."
                },
                "topic": {
                    "type": "string",
                    "description": "Optional guide topic for action `guide` (letters, digits, _ -, up to 32 chars)."
                }
            },
            "required": ["action"]
        })
    }

    fn is_read_only(&self) -> bool {
        false
    }

    async fn preview(
        &self,
        input: serde_json::Value,
        _ctx: &ToolContext,
    ) -> Result<Effect, ToolError> {
        let call = parse_call(&input)?;
        Ok(Effect::Execute { command: call.command_line(), risk: Risk::Normal })
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let call = parse_call(&input)?;
        execute(resolve(), &call, ctx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> (tempfile::TempDir, ToolContext) {
        let dir = tempfile::tempdir().expect("temp dir is creatable");
        let ctx = ToolContext::new(dir.path());
        (dir, ctx)
    }

    #[test]
    fn known_actions_parse_and_unknown_actions_are_rejected() {
        for (raw, expected) in [
            ("version", BloodAction::Version),
            ("check", BloodAction::Check),
            ("lint", BloodAction::Lint),
            ("test", BloodAction::Test),
            ("guide", BloodAction::Guide),
            (" GUIDE ", BloodAction::Guide),
        ] {
            assert_eq!(BloodAction::parse(raw), Some(expected));
        }
        assert_eq!(BloodAction::parse("run"), None);
        assert_eq!(BloodAction::parse(""), None);
    }

    #[test]
    fn valid_filter_and_topic_build_exact_arguments() {
        let call = parse_call(&serde_json::json!({
            "action": "test",
            "filter": "math_add"
        }))
        .expect("valid test call");
        assert_eq!(call.args(), ["test", "-k", "math_add"]);
        assert_eq!(call.command_line(), "blood test -k math_add");

        let call = parse_call(&serde_json::json!({
            "action": "guide",
            "topic": "std-lib"
        }))
        .expect("valid guide call");
        assert_eq!(call.args(), ["guide", "std-lib"]);

        let call = parse_call(&serde_json::json!({ "action": "version" })).expect("valid version");
        assert_eq!(call.args(), ["--version"]);
        assert_eq!(call.command_line(), "blood --version");
    }

    #[test]
    fn invalid_filters_topics_and_actions_are_rejected() {
        let too_long_filter = "x".repeat(65);
        for filter in ["", "has space", "bad/slash", "semi;colon", too_long_filter.as_str()] {
            let error = parse_call(&serde_json::json!({
                "action": "test",
                "filter": filter
            }))
            .expect_err("invalid filter must be rejected");
            assert!(matches!(error, ToolError::InvalidInput { .. }), "unexpected: {error}");
        }
        let too_long_topic = "x".repeat(33);
        for topic in ["", "has space", "bad/topic", too_long_topic.as_str()] {
            let error = parse_call(&serde_json::json!({
                "action": "guide",
                "topic": topic
            }))
            .expect_err("invalid topic must be rejected");
            assert!(matches!(error, ToolError::InvalidInput { .. }), "unexpected: {error}");
        }
        assert!(
            parse_call(&serde_json::json!({ "action": "run everything" })).is_err(),
            "unknown action must be rejected"
        );
        assert!(
            parse_call(&serde_json::json!({ "action": "check", "filter": "x" })).is_err(),
            "filter only applies to test"
        );
        assert!(
            parse_call(&serde_json::json!({ "action": "test", "filter": 7 })).is_err(),
            "filter must be a string"
        );
    }

    #[tokio::test]
    async fn preview_returns_execute_without_starting_a_process() {
        let (_dir, ctx) = context();
        let effect = BloodTool
            .preview(serde_json::json!({ "action": "test", "filter": "math_add" }), &ctx)
            .await
            .expect("preview succeeds");
        match effect {
            Effect::Execute { command, risk } => {
                assert_eq!(command, "blood test -k math_add");
                assert_eq!(risk, Risk::Normal);
            }
            other => panic!("expected Execute, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn missing_binary_reports_install_hint_and_pre_alpha_notice() {
        let (_dir, ctx) = context();
        let call = parse_call(&serde_json::json!({ "action": "check" })).expect("valid call");
        let error = execute(None, &call, &ctx).await.expect_err("no binary must fail");
        match error {
            ToolError::InvalidInput { detail, .. } => {
                assert!(detail.contains("pre-alpha"), "unexpected: {detail}");
                assert!(detail.contains("Labs"), "unexpected: {detail}");
                assert!(detail.contains(BLOOD_INSTALL_HINT), "unexpected: {detail}");
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn resolve_prefers_existing_blood_bin_then_path() {
        let dir = tempfile::tempdir().expect("temp dir is creatable");
        let name = if cfg!(windows) { "blood.exe" } else { "blood" };
        let fake = dir.path().join(name);
        std::fs::write(&fake, b"").expect("fake binary is writable");

        let explicit = resolve_from(Some(fake.as_os_str()), None, None);
        assert_eq!(explicit, Some(fake.clone()));

        let path_env = dir.path().as_os_str();
        let from_path = resolve_from(None, Some(path_env), None);
        assert!(from_path.is_some(), "PATH lookup should find the fake binary");

        let missing = dir.path().join("missing-blood").into_os_string();
        let fallback = resolve_from(Some(missing.as_os_str()), Some(path_env), None);
        assert!(fallback.is_some(), "a missing BLOOD_BIN should fall back to PATH");
    }

    #[test]
    fn description_always_states_pre_alpha_status() {
        let text = describe();
        assert!(text.to_lowercase().contains("pre-alpha"), "unexpected: {text}");
        if resolve().is_none() {
            assert!(text.contains("not installed"), "unexpected: {text}");
            assert!(text.contains(BLOOD_INSTALL_HINT), "unexpected: {text}");
        }
    }
}
