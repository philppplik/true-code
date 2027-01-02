//! Wave-2 Labs safety features.
//!
//! Everything here is deterministic and local: sandboxed shell profiles, the
//! Claude-compatible hook bridge report, allowlisted Blood script analyzers and
//! the rollback timeline model. None of these helpers bypass permission rules,
//! approvals or secret redaction.

#![allow(clippy::too_many_lines, clippy::must_use_candidate, clippy::needless_pass_by_value)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tc_core::{Event, EventKind};

/// Environment variable that overrides the Blood executable.
pub const BLOOD_BIN_ENV: &str = "BLOOD_BIN";
/// Maximum input bytes passed to a Blood script analyzer.
pub const MAX_BLOOD_INPUT_BYTES: usize = 64 * 1024;
/// Maximum output bytes accepted from a Blood script analyzer.
pub const MAX_BLOOD_OUTPUT_BYTES: usize = 64 * 1024;
/// Maximum runtime of one Blood script analyzer.
const BLOOD_TIMEOUT: Duration = Duration::from_secs(30);
/// Shell composition operators refused by every shell profile.
const PROFILE_META: &[&str] = &[";", "&&", "||", "|", ">", "<", "`", "$("];

/// How shell profiles require an OS sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxMode {
    /// Refuse to run when no OS sandbox is available.
    #[default]
    Required,
    /// Use the OS sandbox when available and refuse when it is not.
    Auto,
    /// Explicitly run allowlist-only without OS sandboxing.
    Off,
}

/// One named shell profile from `.truecode/shell-profiles.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellProfile {
    /// Profile name.
    pub name: String,
    /// Allowed command prefixes. The command must start with one of them.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Denied substrings (case-insensitive).
    #[serde(default)]
    pub deny: Vec<String>,
    /// Whether network commands are allowed. Defaults to `false`.
    #[serde(default)]
    pub network: bool,
    /// Sandbox requirement. Defaults to `required`.
    #[serde(default)]
    pub sandbox: SandboxMode,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileFile {
    #[serde(default)]
    profile: Vec<ShellProfile>,
}

/// A command plan after profile checks and optional OS sandbox wrapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileCommand {
    /// Executable to start.
    pub program: String,
    /// Fixed arguments.
    pub args: Vec<String>,
    /// Whether an OS sandbox wraps the command.
    pub sandboxed: bool,
    /// Human-readable plan shown at the approval prompt.
    pub display: String,
}

fn builtins() -> BTreeMap<String, ShellProfile> {
    let mut map = BTreeMap::new();
    map.insert(
        "read-only".to_owned(),
        ShellProfile {
            name: "read-only".to_owned(),
            allow: [
                "git status",
                "git diff",
                "git log",
                "git show",
                "git branch --show-current",
                "git branch -a",
                "ls",
                "cat",
                "head",
                "tail",
                "rg",
                "grep",
                "find",
                "pwd",
                "wc",
                "echo",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            deny: vec![
                " -delete".to_owned(),
                " --delete".to_owned(),
                " -exec".to_owned(),
                " -execdir".to_owned(),
            ],
            network: false,
            sandbox: SandboxMode::Required,
        },
    );
    map.insert(
        "build-test".to_owned(),
        ShellProfile {
            name: "build-test".to_owned(),
            allow: [
                "cargo build",
                "cargo test",
                "cargo check",
                "cargo clippy",
                "cargo fmt --check",
                "npm test",
                "npm run build",
                "npm run lint",
                "pytest",
                "go test",
                "go build",
                "dotnet test",
                "make test",
                "make build",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            deny: vec![
                "install".to_owned(),
                "publish".to_owned(),
                "push".to_owned(),
                "deploy".to_owned(),
            ],
            network: false,
            sandbox: SandboxMode::Required,
        },
    );
    map
}

/// Loads built-in profiles merged with `.truecode/shell-profiles.toml`.
pub fn load_shell_profiles(root: &Path) -> Result<BTreeMap<String, ShellProfile>, String> {
    let mut profiles = builtins();
    let path = root.join(crate::PROJECT_DIR).join("shell-profiles.toml");
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(profiles),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let parsed: ProfileFile =
        toml::from_str(&raw).map_err(|err| format!("{} is invalid: {err}", path.display()))?;
    for profile in parsed.profile {
        let name = profile.name.trim().to_owned();
        if name.is_empty() {
            return Err(format!("{}: profile name must not be empty", path.display()));
        }
        let mut normalized = profile;
        normalized.name.clone_from(&name);
        profiles.insert(name, normalized);
    }
    Ok(profiles)
}

/// Loads one named shell profile.
pub fn load_shell_profile(root: &Path, name: &str) -> Result<ShellProfile, String> {
    let profiles = load_shell_profiles(root)?;
    profiles.get(name.trim()).cloned().ok_or_else(|| {
        let known: Vec<&str> = profiles.keys().map(String::as_str).collect();
        format!(
            "unknown shell profile `{}` — available: {} (define more in .truecode/shell-profiles.toml)",
            name.trim(),
            known.join(", ")
        )
    })
}

const NETWORK_COMMANDS: &[&str] = &[
    "curl",
    "wget",
    "ssh",
    "scp",
    "sftp",
    "nc ",
    "ncat",
    "telnet",
    "ftp ",
    "git push",
    "git pull",
    "git fetch",
    "git clone",
    "npm install",
    "npm ci",
    "npm publish",
    "pnpm install",
    "yarn add",
    "cargo install",
    "cargo publish",
    "pip install",
    "pip3 install",
    "go get",
    "apt-get",
    "apt ",
    "brew install",
];

/// Checks a command against a profile's allowlist, denylist and network policy.
///
/// Deny by default: a command is accepted only when it starts with an allowed
/// prefix (on a token boundary) and contains no denied pattern or shell
/// composition operator.
pub fn check_profile_command(profile: &ShellProfile, command: &str) -> Result<(), String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("shell profile: command must not be empty".to_owned());
    }
    if command.chars().any(|ch| ch == '\n' || ch == '\r' || ch == '\0') {
        return Err("shell profile: multi-line commands are not allowed".to_owned());
    }
    for token in PROFILE_META {
        if command.contains(token) {
            return Err(format!(
                "shell profile `{}` refuses shell composition operator `{token}`",
                profile.name
            ));
        }
    }
    let lowered = command.to_ascii_lowercase();
    for denied in &profile.deny {
        let denied = denied.trim().to_ascii_lowercase();
        if !denied.is_empty() && lowered.contains(&denied) {
            return Err(format!("shell profile `{}` denies pattern `{denied}`", profile.name));
        }
    }
    if !profile.network {
        for pattern in NETWORK_COMMANDS {
            if lowered == pattern.trim() || lowered.starts_with(&format!("{} ", pattern.trim())) {
                return Err(format!(
                    "shell profile `{}` denies network access (matched `{}`)",
                    profile.name,
                    pattern.trim()
                ));
            }
        }
    }
    let allowed = profile.allow.iter().any(|prefix| {
        let prefix = prefix.trim().to_ascii_lowercase();
        !prefix.is_empty()
            && (lowered == prefix
                || lowered
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| rest.starts_with(char::is_whitespace)))
    });
    if !allowed {
        return Err(format!(
            "shell profile `{}` does not allow `{command}` (deny by default)",
            profile.name
        ));
    }
    Ok(())
}

/// Plans the process invocation for an allowed command under a profile.
///
/// `available` reports whether a sandbox helper exists; tests inject it. When a
/// profile needs a sandbox and none is available, this returns an error — it
/// never silently falls back to unsandboxed execution.
pub fn plan_profile_command(
    profile: &ShellProfile,
    command: &str,
    root: &Path,
    platform: &str,
    available: &dyn Fn(&str) -> bool,
) -> Result<ProfileCommand, String> {
    check_profile_command(profile, command)?;
    if profile.sandbox == SandboxMode::Off {
        return Ok(direct_command(command, platform, root, false, profile));
    }
    match platform {
        "linux" if available("bwrap") => {
            let workspace = root.display().to_string();
            let mut args = vec![
                "--die-with-parent".to_owned(),
                "--new-session".to_owned(),
                "--ro-bind".to_owned(),
                "/".to_owned(),
                "/".to_owned(),
                "--dev".to_owned(),
                "/dev".to_owned(),
                "--proc".to_owned(),
                "/proc".to_owned(),
                "--tmpfs".to_owned(),
                "/tmp".to_owned(),
                "--bind".to_owned(),
                workspace.clone(),
                workspace.clone(),
                "--chdir".to_owned(),
                workspace,
            ];
            if !profile.network {
                args.push("--unshare-net".to_owned());
            }
            args.extend(["--".to_owned(), "sh".to_owned(), "-c".to_owned(), command.to_owned()]);
            Ok(ProfileCommand {
                program: "bwrap".to_owned(),
                display: format!("bwrap … sh -c {command:?} (profile {})", profile.name),
                args,
                sandboxed: true,
            })
        }
        "macos" if available("sandbox-exec") => {
            let mut policy = String::from("(version 1)(allow default)");
            if !profile.network {
                policy.push_str("(deny network*)");
            }
            Ok(ProfileCommand {
                program: "sandbox-exec".to_owned(),
                args: vec![
                    "-p".to_owned(),
                    policy,
                    "sh".to_owned(),
                    "-c".to_owned(),
                    command.to_owned(),
                ],
                sandboxed: true,
                display: format!("sandbox-exec … sh -c {command:?} (profile {})", profile.name),
            })
        }
        _ => Err(format!(
            "shell profile `{}` requires an OS sandbox, but none is available on this platform \
             (install bubblewrap on Linux, or set `sandbox = \"off\"` explicitly to use the \
             allowlist only)",
            profile.name
        )),
    }
}

/// Plans the process invocation using the current platform and PATH.
pub fn wrap_profile_command(
    profile: &ShellProfile,
    command: &str,
    root: &Path,
) -> Result<ProfileCommand, String> {
    let platform = std::env::consts::OS;
    plan_profile_command(profile, command, root, platform, &tool_available)
}

fn direct_command(
    command: &str,
    platform: &str,
    root: &Path,
    sandboxed: bool,
    profile: &ShellProfile,
) -> ProfileCommand {
    let workspace = root.display().to_string();
    if platform == "windows" {
        ProfileCommand {
            program: "cmd".to_owned(),
            args: vec!["/C".to_owned(), command.to_owned()],
            sandboxed,
            display: format!("cmd /C {command:?} (profile {}, cwd {workspace})", profile.name),
        }
    } else {
        ProfileCommand {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), command.to_owned()],
            sandboxed,
            display: format!("sh -c {command:?} (profile {}, cwd {workspace})", profile.name),
        }
    }
}

/// Finds an executable on PATH without invoking a shell.
pub fn tool_available(name: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    let candidates: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.cmd"), format!("{name}.bat"), name.to_owned()]
    } else {
        vec![name.to_owned()]
    };
    std::env::split_paths(&paths).any(|dir| candidates.iter().any(|file| dir.join(file).is_file()))
}

/// Maps a Claude tool name or matcher alias to the true-code tool name.
pub fn map_claude_tool(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "bash" | "shell" => Some("shell"),
        "read" => Some("read_file"),
        "write" => Some("write_file"),
        "edit" | "multiedit" | "multi_edit" => Some("patch"),
        "glob" => Some("glob"),
        "grep" => Some("grep"),
        "webfetch" | "web_fetch" => Some("webfetch"),
        "task" | "agent" => Some("subagent"),
        "todoread" | "todowrite" | "todo" => Some("todo"),
        "list" | "ls" => Some("list_dir"),
        _ => None,
    }
}

/// Explains how a Claude hook exit code maps to true-code semantics.
pub fn bridge_exit_code(event: &str, code: i32) -> String {
    let blocking =
        matches!(event, "PreToolUse" | "UserPromptSubmit" | "Stop" | "PreCompact" | "SubagentStop");
    match code {
        0 => "pass (continue; stdout may add context)".to_owned(),
        2 if blocking => format!("refuse (event {event} is blocking; stderr explains why)"),
        2 => format!("non-zero fail for {event}: exit 2 is only a refusal for blocking events"),
        _ => format!("fail (non-zero exit {code}; reported to the model)"),
    }
}

const CLAUDE_EVENTS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "Stop",
    "UserPromptSubmit",
    "SessionStart",
    "SessionEnd",
    "Notification",
    "SubagentStop",
    "PreCompact",
];

/// Builds a read-only compatibility report for `.claude/settings.json` hooks.
pub fn claude_hook_bridge_report(root: &Path) -> String {
    let path = root.join(".claude").join("settings.json");
    let mut out = String::from("Claude-compatible hook bridge (report only)\n");
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            out.push_str("No .claude/settings.json found in this project.\n");
            return out;
        }
        Err(err) => {
            let _ = writeln!(out, "Cannot read {}: {err}", path.display());
            return out;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(err) => {
            let _ = writeln!(out, "{} is not valid JSON: {err}", path.display());
            return out;
        }
    };
    let _ = writeln!(out, "Source: {}", path.display());
    let Some(hooks) = value.get("hooks").and_then(serde_json::Value::as_object) else {
        out.push_str("No `hooks` object found; nothing to bridge.\n");
        return out;
    };
    let mut unsupported_events = BTreeSet::new();
    let mut total = 0usize;
    for (event, groups) in hooks {
        if !CLAUDE_EVENTS.contains(&event.as_str()) {
            unsupported_events.insert(event.clone());
        }
        let Some(groups) = groups.as_array() else {
            let _ = writeln!(out, "WARN {event}: expected an array of hook groups");
            continue;
        };
        for (index, group) in groups.iter().enumerate() {
            let Some(group_object) = group.as_object() else {
                let _ = writeln!(out, "WARN {event} group {index}: expected an object");
                continue;
            };
            let mut unsupported = Vec::new();
            for key in group_object.keys() {
                if !matches!(key.as_str(), "matcher" | "hooks") {
                    unsupported.push(key.clone());
                }
            }
            let matcher = group_object
                .get("matcher")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim();
            let mapped_tools: Vec<String> = if matcher.is_empty() {
                vec!["*".to_owned()]
            } else {
                matcher
                    .split('|')
                    .map(|part| {
                        let part = part.trim();
                        map_claude_tool(part).map_or_else(
                            || format!("unmapped:{part}"),
                            |tool| format!("{part} -> {tool}"),
                        )
                    })
                    .collect()
            };
            let Some(entries) = group_object.get("hooks").and_then(serde_json::Value::as_array)
            else {
                let _ = writeln!(out, "WARN {event} group {index}: missing `hooks` array");
                continue;
            };
            for entry in entries {
                let Some(entry_object) = entry.as_object() else {
                    continue;
                };
                let command =
                    entry_object.get("command").and_then(serde_json::Value::as_str).unwrap_or("");
                let kind = entry_object
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("command");
                let mut hook_unsupported = unsupported.clone();
                for key in entry_object.keys() {
                    if !matches!(key.as_str(), "type" | "command" | "timeout") {
                        hook_unsupported.push(key.clone());
                    }
                }
                if kind != "command" {
                    hook_unsupported.push(format!("type={kind}"));
                }
                hook_unsupported.sort();
                hook_unsupported.dedup();
                total += 1;
                let _ = writeln!(
                    out,
                    "- {event} [{}] -> {}  ({})",
                    matcher_display(matcher),
                    mapped_tools.join(", "),
                    if CLAUDE_EVENTS.contains(&event.as_str()) {
                        "supported"
                    } else {
                        "unsupported event"
                    }
                );
                let _ = writeln!(out, "  command: {}", command.trim());
                if let Some(timeout) =
                    entry_object.get("timeout").and_then(serde_json::Value::as_u64)
                {
                    let _ = writeln!(out, "  timeout: {} ms", timeout.saturating_mul(1000));
                }
                for code in [0, 2, 1] {
                    let _ = writeln!(out, "  exit {code}: {}", bridge_exit_code(event, code));
                }
                if !hook_unsupported.is_empty() {
                    let _ = writeln!(out, "  unsupported fields: {}", hook_unsupported.join(", "));
                }
            }
        }
    }
    if total == 0 {
        out.push_str("No hook commands configured.\n");
    }
    if !unsupported_events.is_empty() {
        let _ = writeln!(
            out,
            "Unsupported events (ignored until mapped explicitly): {}",
            unsupported_events.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    out.push_str(
        "\nExit codes: 0 pass; 2 refuse on blocking events; non-zero fail. JSON stdout decisions \
         are validated against `decision` (approve|block) and `continue`. Compatibility mappings \
         are explicit; unsupported protocol fields are listed above, never silently accepted.\n",
    );
    out
}

fn matcher_display(matcher: &str) -> String {
    if matcher.is_empty() { "*".to_owned() } else { matcher.to_owned() }
}

/// Lists `.truecode/labs/*.blood` script names without their extension.
pub fn list_blood_scripts(root: &Path) -> Vec<String> {
    let dir = root.join(crate::PROJECT_DIR).join("labs");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("blood")))
        .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned))
        .collect();
    names.sort();
    names.dedup();
    names
}

fn allowed_blood_scripts(root: &Path) -> Result<Vec<String>, String> {
    let path = root.join(crate::PROJECT_DIR).join("settings.json");
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|err| format!("{} is invalid JSON: {err}", path.display()))?;
    let scripts = value
        .get("labs")
        .and_then(|labs| labs.get("blood_scripts"))
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(scripts)
}

/// Checks that a Blood script exists and is explicitly allowlisted.
pub fn check_blood_script_allowed(root: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 64
        || name.chars().any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    {
        return Err(format!("invalid Blood script name `{name}`"));
    }
    let path = root.join(crate::PROJECT_DIR).join("labs").join(format!("{name}.blood"));
    if !path.is_file() {
        return Err(format!("Blood script `{name}` not found at {}", path.display()));
    }
    let allowed = allowed_blood_scripts(root)?;
    if !allowed.iter().any(|item| item == name) {
        return Err(format!(
            "Blood script `{name}` is not listed in labs.blood_scripts in .truecode/settings.json \
             (scripts are disabled by default)"
        ));
    }
    Ok(path)
}

/// Runs an allowlisted Blood script analyzer with bounded input and output.
///
/// The executable is started directly (no shell) with fixed arguments
/// `run <script> --input <temp-file>`; stdout must be valid JSON. A timeout
/// kills the process, and no download or network helper is provided.
pub fn run_blood_script(root: &Path, name: &str, input: &str) -> Result<String, String> {
    let binary = std::env::var(BLOOD_BIN_ENV).unwrap_or_else(|_| "blood".to_owned());
    run_blood_script_with_binary(root, name, input, &binary)
}

fn run_blood_script_with_binary(
    root: &Path,
    name: &str,
    input: &str,
    binary: &str,
) -> Result<String, String> {
    let script = check_blood_script_allowed(root, name)?;
    if input.len() > MAX_BLOOD_INPUT_BYTES {
        return Err(format!(
            "Blood script input is {} bytes; the limit is {MAX_BLOOD_INPUT_BYTES} bytes",
            input.len()
        ));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let temp =
        std::env::temp_dir().join(format!("truecode-blood-{}-{stamp}.input", std::process::id()));
    std::fs::write(&temp, input)
        .map_err(|err| format!("cannot write Blood input {}: {err}", temp.display()))?;
    let result = (|| -> Result<String, String> {
        let mut child = Command::new(binary)
            .arg("run")
            .arg(&script)
            .arg("--")
            .arg("--input")
            .arg(&temp)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                format!(
                    "cannot start Blood (`{binary}`): {err} — install Blood locally or set {BLOOD_BIN_ENV}; nothing is downloaded automatically"
                )
            })?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if started.elapsed() >= BLOOD_TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "Blood script `{name}` exceeded {} seconds and was killed",
                        BLOOD_TIMEOUT.as_secs()
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(err) => return Err(format!("Blood script failed while waiting: {err}")),
            }
        }
        let output = child
            .wait_with_output()
            .map_err(|err| format!("cannot collect Blood output: {err}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let excerpt: String = stderr.trim().chars().take(500).collect();
            return Err(format!(
                "Blood script `{name}` failed with exit code {}: {}",
                output.status.code().unwrap_or(-1),
                if excerpt.is_empty() { "no stderr" } else { &excerpt }
            ));
        }
        if output.stdout.len() > MAX_BLOOD_OUTPUT_BYTES {
            return Err(format!(
                "Blood script `{name}` produced {} bytes; the limit is {MAX_BLOOD_OUTPUT_BYTES}",
                output.stdout.len()
            ));
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| format!("Blood script `{name}` output is not UTF-8"))?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|err| format!("Blood script `{name}` output is not valid JSON: {err}"))?;
        serde_json::to_string_pretty(&value)
            .map_err(|err| format!("cannot render Blood script output: {err}"))
    })();
    let _ = std::fs::remove_file(&temp);
    result
}

#[derive(Debug, Clone)]
struct TimelineEntry {
    at: String,
    session: String,
    seq: u64,
    kind: String,
    detail: String,
}

/// Builds a read-only unified rollback timeline from session logs and local git.
pub fn rollback_timeline_report(root: &Path) -> String {
    let mut entries = Vec::new();
    let sessions_dir = root.join(crate::PROJECT_DIR).join("sessions");
    if let Ok(sessions) = std::fs::read_dir(&sessions_dir) {
        for session in sessions.flatten() {
            let log = session.path().join("events.jsonl");
            let Ok(raw) = std::fs::read_to_string(&log) else {
                continue;
            };
            let session_name = session.file_name().to_string_lossy().into_owned();
            for line in raw.lines() {
                let Ok(event) = Event::from_jsonl(line) else {
                    continue;
                };
                let (kind, detail) = match &event.kind {
                    EventKind::Checkpointed { path, backup, tool } => (
                        "checkpoint".to_owned(),
                        format!(
                            "path={path} tool={tool} backup={}",
                            backup.as_deref().unwrap_or("(created file)")
                        ),
                    ),
                    EventKind::Reverted { path, checkpoint_seq } => (
                        "revert".to_owned(),
                        format!("path={path} checkpoint_seq={checkpoint_seq}"),
                    ),
                    EventKind::ToolCalled { tool, input, .. } if tool == "deploy" => {
                        let action = input
                            .get("action")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("plan");
                        ("deploy".to_owned(), format!("action={action}"))
                    }
                    _ => continue,
                };
                entries.push(TimelineEntry {
                    at: event.at.to_rfc3339(),
                    session: session_name.clone(),
                    seq: event.seq,
                    kind,
                    detail,
                });
            }
        }
    }
    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "-n", "20", "--format=%h|%ci|%s"])
        .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut parts = line.splitn(3, '|');
            let (Some(hash), Some(at), Some(subject)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            entries.push(TimelineEntry {
                at: at.trim().to_owned(),
                session: "(git)".to_owned(),
                seq: 0,
                kind: "commit".to_owned(),
                detail: format!("{hash} {subject}"),
            });
        }
    }
    entries.sort_by(|a, b| a.at.cmp(&b.at).then(a.session.cmp(&b.session)).then(a.seq.cmp(&b.seq)));
    let mut out = String::from("Rollback timeline (read-only)\n");
    if entries.is_empty() {
        out.push_str("No checkpoints, reverts, commits or deploy events found.\n");
        return out;
    }
    for entry in entries {
        let _ = writeln!(
            out,
            "{}  [{} #{}] {:<10} {}",
            entry.at, entry.session, entry.seq, entry.kind, entry.detail
        );
    }
    out.push_str(
        "\nRestore is preview-only here. `truecode undo` reverts one checkpoint at a time; review \
         every affected file or branch before restoring.\n",
    );
    out
}

/// Previews the file affected by one checkpoint sequence number across sessions.
pub fn restore_preview(root: &Path, checkpoint_seq: u64) -> Result<String, String> {
    let sessions_dir = root.join(crate::PROJECT_DIR).join("sessions");
    let sessions = std::fs::read_dir(&sessions_dir)
        .map_err(|err| format!("cannot read {}: {err}", sessions_dir.display()))?;
    for session in sessions.flatten() {
        let log = session.path().join("events.jsonl");
        let Ok(raw) = std::fs::read_to_string(&log) else {
            continue;
        };
        let events: Vec<Event> =
            raw.lines().filter_map(|line| Event::from_jsonl(line).ok()).collect();
        let Some(event) = events.iter().find(|event| event.seq == checkpoint_seq) else {
            continue;
        };
        if let EventKind::Checkpointed { path, backup, tool } = &event.kind {
            let reverted = events.iter().any(|other| {
                matches!(
                    &other.kind,
                    EventKind::Reverted { checkpoint_seq: seq, .. } if *seq == checkpoint_seq
                )
            });
            let mut out = format!(
                "Restore preview for checkpoint #{checkpoint_seq}\nSession: {}\nFile: {path}\nTool: {tool}\nBackup: {}\nState: {}\n",
                session.file_name().to_string_lossy(),
                backup.as_deref().unwrap_or("(file did not exist; restore deletes it)"),
                if reverted { "already reverted" } else { "applied" }
            );
            out.push_str(
                "Preview only: no file was changed. Restore with the existing checkpoint undo \
                 flow after confirming the affected file.\n",
            );
            return Ok(out);
        }
        return Err(format!(
            "event #{checkpoint_seq} in session {} is not a checkpoint",
            session.file_name().to_string_lossy()
        ));
    }
    Err(format!("no checkpoint event with sequence #{checkpoint_seq} found"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(sandbox: SandboxMode) -> ShellProfile {
        ShellProfile {
            name: "test".to_owned(),
            allow: vec!["cargo test".to_owned(), "echo".to_owned()],
            deny: vec!["--ignored".to_owned()],
            network: false,
            sandbox,
        }
    }

    #[test]
    fn profiles_are_deny_by_default_and_block_network_and_composition() {
        let p = profile(SandboxMode::Off);
        assert!(check_profile_command(&p, "cargo test -q").is_ok());
        assert!(check_profile_command(&p, "echo hello").is_ok());
        assert!(check_profile_command(&p, "cargo publish").is_err());
        assert!(check_profile_command(&p, "git status").is_err());
        assert!(check_profile_command(&p, "cargo test --ignored").is_err());
        assert!(check_profile_command(&p, "echo hello && rm -rf .").is_err());
        assert!(check_profile_command(&p, "cargo test\necho x").is_err());
    }

    #[test]
    fn network_is_denied_unless_enabled() {
        let mut p = profile(SandboxMode::Off);
        p.allow.push("curl".to_owned());
        assert!(check_profile_command(&p, "curl https://example.com").is_err());
        p.network = true;
        assert!(check_profile_command(&p, "curl https://example.com").is_ok());
    }

    #[test]
    fn required_sandbox_refuses_when_helper_is_missing() {
        let p = profile(SandboxMode::Required);
        let dir = tempfile::tempdir().expect("temp");
        let linux = plan_profile_command(&p, "cargo test", dir.path(), "linux", &|_| false)
            .expect_err("must refuse without bwrap");
        assert!(linux.contains("requires an OS sandbox"), "{linux}");
        let mac = plan_profile_command(&p, "cargo test", dir.path(), "macos", &|_| false)
            .expect_err("refuse");
        assert!(mac.contains("requires an OS sandbox"));
        let windows = plan_profile_command(&p, "cargo test", dir.path(), "windows", &|_| false)
            .expect_err("refuse");
        assert!(windows.contains("sandbox = \"off\""));
    }

    #[test]
    fn available_sandbox_helpers_wrap_commands() {
        let p = profile(SandboxMode::Required);
        let dir = tempfile::tempdir().expect("temp");
        let linux =
            plan_profile_command(&p, "cargo test", dir.path(), "linux", &|tool| tool == "bwrap")
                .expect("bwrap plan");
        assert!(linux.sandboxed);
        assert!(linux.args.iter().any(|arg| arg == "--unshare-net"));
        assert!(linux.display.contains("bwrap"));
        let mac = plan_profile_command(&p, "cargo test", dir.path(), "macos", &|tool| {
            tool == "sandbox-exec"
        })
        .expect("sandbox-exec plan");
        assert!(mac.args.iter().any(|arg| arg.contains("deny network*")));
        let mut open = p.clone();
        open.network = true;
        let open_plan = plan_profile_command(&open, "cargo test", dir.path(), "linux", &|_| true)
            .expect("plan");
        assert!(!open_plan.args.iter().any(|arg| arg == "--unshare-net"));
    }

    #[test]
    fn explicit_off_runs_allowlist_only() {
        let p = profile(SandboxMode::Off);
        let dir = tempfile::tempdir().expect("temp");
        let plan =
            plan_profile_command(&p, "echo hi", dir.path(), "linux", &|_| false).expect("works");
        assert!(!plan.sandboxed);
        assert_eq!(plan.program, "sh");
        assert!(check_profile_command(&p, "rm -rf .").is_err());
    }

    #[test]
    fn custom_profile_file_extends_builtins() {
        let dir = tempfile::tempdir().expect("temp");
        let project = dir.path().join(".truecode");
        std::fs::create_dir_all(&project).expect("dir");
        std::fs::write(
            project.join("shell-profiles.toml"),
            "[[profile]]\nname = \"docs\"\nallow = [\"markdownlint\"]\nnetwork = false\nsandbox = \"off\"\n",
        )
        .expect("write");
        let p = load_shell_profile(dir.path(), "docs").expect("custom profile");
        assert_eq!(p.sandbox, SandboxMode::Off);
        assert!(check_profile_command(&p, "markdownlint docs").is_ok());
        assert!(load_shell_profile(dir.path(), "missing").is_err());
        assert!(load_shell_profiles(dir.path()).expect("load").contains_key("read-only"));
    }

    #[tokio::test]
    async fn shell_tool_requires_the_lab_and_validates_the_profile() {
        use crate::{Tool, ToolContext};
        let dir = tempfile::tempdir().expect("temp");
        let project = dir.path().join(".truecode");
        std::fs::create_dir_all(&project).expect("dir");
        std::fs::write(
            project.join("shell-profiles.toml"),
            "[[profile]]\nname = \"safe\"\nallow = [\"echo\"]\nsandbox = \"off\"\n",
        )
        .expect("write");
        let ctx = ToolContext::new(dir.path());
        let error = crate::shell::Shell
            .run(serde_json::json!({"command": "echo hi", "profile": "safe"}), &ctx)
            .await
            .expect_err("lab disabled");
        assert!(error.to_string().contains("sandbox-profiles"), "{error}");

        std::fs::write(
            project.join("settings.json"),
            "{\"labs\":{\"enabled\":[\"sandbox-profiles\"]}}",
        )
        .expect("settings");
        let output = crate::shell::Shell
            .run(serde_json::json!({"command": "echo hi", "profile": "safe"}), &ctx)
            .await
            .expect("allowed profile command");
        assert!(output.contains("hi"), "{output}");
        let denied = crate::shell::Shell
            .run(serde_json::json!({"command": "echo hi && echo no", "profile": "safe"}), &ctx)
            .await
            .expect_err("composition denied");
        assert!(denied.to_string().contains("composition"), "{denied}");
        let missing = crate::shell::Shell
            .run(serde_json::json!({"command": "echo hi", "profile": "ghost"}), &ctx)
            .await
            .expect_err("unknown profile");
        assert!(missing.to_string().contains("unknown shell profile"), "{missing}");
    }

    #[test]
    fn hook_bridge_maps_aliases_and_reports_unsupported_fields() {
        let dir = tempfile::tempdir().expect("temp");
        let claude = dir.path().join(".claude");
        std::fs::create_dir_all(&claude).expect("dir");
        std::fs::write(
            claude.join("settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash|Read","continue":true,"hooks":[{"type":"command","command":"echo check","timeout":5,"async":true}]}],"Mystery":[{"hooks":[{"command":"x"}]}]}}"#,
        )
        .expect("write");
        let report = claude_hook_bridge_report(dir.path());
        assert!(report.contains("Bash -> shell"), "{report}");
        assert!(report.contains("Read -> read_file"), "{report}");
        assert!(report.contains("unsupported fields: async"), "{report}");
        assert!(report.contains("Mystery"), "{report}");
        assert!(report.contains("refuse"), "{report}");
        assert_eq!(map_claude_tool("Edit"), Some("patch"));
        assert!(bridge_exit_code("PreToolUse", 2).starts_with("refuse"));
        assert!(bridge_exit_code("PostToolUse", 2).contains("non-zero fail"));
    }

    #[test]
    fn blood_scripts_require_explicit_allowlist_and_bounded_input() {
        let dir = tempfile::tempdir().expect("temp");
        let labs = dir.path().join(".truecode").join("labs");
        std::fs::create_dir_all(&labs).expect("dir");
        std::fs::write(labs.join("scan.blood"), "// analyzer").expect("write");
        assert!(check_blood_script_allowed(dir.path(), "scan").is_err());
        assert!(list_blood_scripts(dir.path()).contains(&"scan".to_owned()));
        std::fs::write(
            dir.path().join(".truecode").join("settings.json"),
            r#"{"labs":{"enabled":["blood-scripts"],"blood_scripts":["scan"]}}"#,
        )
        .expect("settings");
        assert!(check_blood_script_allowed(dir.path(), "scan").is_ok());
        assert!(check_blood_script_allowed(dir.path(), "../escape").is_err());
        assert!(check_blood_script_allowed(dir.path(), "missing").is_err());
        let big = "x".repeat(MAX_BLOOD_INPUT_BYTES + 1);
        let error =
            run_blood_script_with_binary(dir.path(), "scan", &big, "missing-blood-binary-xyz")
                .expect_err("input cap");
        assert!(error.contains("limit"), "{error}");
        let missing =
            run_blood_script_with_binary(dir.path(), "scan", "{}", "missing-blood-binary-xyz")
                .expect_err("missing binary");
        assert!(missing.contains("cannot start Blood"), "{missing}");
    }

    #[test]
    fn rollback_timeline_lists_checkpoints_reverts_and_previews_restore() {
        let dir = tempfile::tempdir().expect("temp");
        let session =
            dir.path().join(".truecode/sessions").join(tc_core::SessionId::new().to_string());
        std::fs::create_dir_all(&session).expect("dir");
        let id = tc_core::SessionId::new();
        let mut log = String::new();
        for (seq, kind) in [
            (
                0,
                EventKind::Checkpointed {
                    path: "src/lib.rs".to_owned(),
                    backup: Some("backup-0".to_owned()),
                    tool: "write_file".to_owned(),
                },
            ),
            (1, EventKind::Reverted { path: "src/lib.rs".to_owned(), checkpoint_seq: 0 }),
            (
                2,
                EventKind::ToolCalled {
                    call_id: "c1".to_owned(),
                    tool: "deploy".to_owned(),
                    input: serde_json::json!({"action": "plan"}),
                },
            ),
        ] {
            log.push_str(&Event::now(id, seq, kind).to_jsonl().expect("jsonl"));
        }
        std::fs::write(session.join("events.jsonl"), log).expect("write");
        let report = rollback_timeline_report(dir.path());
        assert!(report.contains("checkpoint"), "{report}");
        assert!(report.contains("revert"), "{report}");
        assert!(report.contains("deploy"), "{report}");
        let preview = restore_preview(dir.path(), 0).expect("preview");
        assert!(preview.contains("src/lib.rs"), "{preview}");
        assert!(preview.contains("already reverted"), "{preview}");
        assert!(restore_preview(dir.path(), 99).is_err());
    }
}
