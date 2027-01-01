//! Git operations as a bounded tool.
//!
//! The shell tool can already run `git`, but it cannot tell a harmless `status`
//! from a `push`. This tool exposes a fixed menu of git actions. Read actions
//! are safe to use in read-only sessions; mutating actions return an
//! [`Effect::Execute`] so the normal approval prompt and project permission
//! rules still apply, and the command is never built through a shell.
//!
//! Ref names, remotes and paths are validated before `git` is invoked. Paths go
//! through [`ToolContext::resolve`], so a path that leaves the workspace is
//! refused before it can reach git's index or a worktree command.

use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;

use crate::{Effect, Risk, Tool, ToolContext, ToolError, required_str};

/// How long one git invocation may run.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Cap on combined stdout and stderr kept from one git invocation.
const MAX_CAPTURE_BYTES: usize = 30_000;

/// Default and maximum entries returned by the `log` action.
const DEFAULT_LOG_LIMIT: u64 = 20;
const MAX_LOG_LIMIT: u64 = 50;

const TOOL: &str = "git";

/// Actions accepted by the `action` argument, for the schema and error text.
const ACTIONS: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "branch_list",
    "remote_list",
    "stash_list",
    "worktree_list",
    "stage",
    "unstage",
    "commit",
    "branch_create",
    "checkout",
    "stash_push",
    "stash_pop",
    "merge",
    "rebase",
    "push",
    "worktree_add",
    "worktree_remove",
];

/// One resolved tool call.
#[derive(Debug)]
struct Plan {
    /// Commands to run in order. One command for most actions; `commit` with
    /// `all` uses two so the stage step is visible in the approval prompt.
    steps: Vec<Vec<String>>,
    /// `None` means the action only reads. `Some` means it runs commands and
    /// needs approval with the given risk.
    risk: Option<Risk>,
}

/// Inspects and updates a git repository through fixed subcommands.
#[derive(Debug)]
pub struct Git;

#[async_trait::async_trait]
impl Tool for Git {
    fn name(&self) -> &'static str {
        "git"
    }

    fn description(&self) -> &'static str {
        "Run a bounded git action in the project repository. Read actions: status, diff, \
         log, show, branch_list, remote_list, stash_list, worktree_list. Mutating actions: \
         stage, unstage, commit, branch_create, checkout, stash_push, stash_pop, merge, \
         rebase, push, worktree_add, worktree_remove. Every mutating action is confirmed \
         first. Prefer this over raw shell git commands because arguments are validated \
         and paths cannot leave the workspace."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ACTIONS,
                    "description": "The git operation to perform.",
                },
                "path": {
                    "type": "string",
                    "description": "Workspace-relative file or directory path for diff, log, stage, unstage or worktree actions.",
                },
                "paths": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Workspace-relative paths for stage or unstage.",
                },
                "staged": {
                    "type": "boolean",
                    "description": "For diff: show staged changes instead of unstaged changes.",
                },
                "limit": {
                    "type": "integer",
                    "description": "For log: number of entries to show, 1 to 50. Defaults to 20.",
                },
                "rev": {
                    "type": "string",
                    "description": "For show: branch, tag or commit to show. Defaults to HEAD.",
                },
                "message": {
                    "type": "string",
                    "description": "Commit message for commit, or optional message for stash_push.",
                },
                "name": {
                    "type": "string",
                    "description": "Branch name for branch_create, checkout or merge.",
                },
                "onto": {
                    "type": "string",
                    "description": "Upstream branch for rebase.",
                },
                "remote": {
                    "type": "string",
                    "description": "For push: remote name. Defaults to origin.",
                },
                "set_upstream": {
                    "type": "boolean",
                    "description": "For push: set the upstream branch with -u.",
                },
                "all": {
                    "type": "boolean",
                    "description": "For commit: stage all changes with git add -A before committing.",
                },
            },
            "required": ["action"],
        })
    }

    fn is_read_only(&self) -> bool {
        // The same tool handles read and mutating actions, so it cannot claim to
        // be read-only as a whole. The agent uses preview's Effect to decide.
        false
    }

    async fn preview(
        &self,
        input: serde_json::Value,
        ctx: &ToolContext,
    ) -> Result<Effect, ToolError> {
        let Plan { steps, risk } = build_plan(&input, ctx)?;
        match risk {
            None => Ok(Effect::ReadOnly),
            Some(risk) => Ok(Effect::Execute { command: describe_steps(&steps), risk }),
        }
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let plan = build_plan(&input, ctx)?;
        let mut rendered = String::new();
        for args in &plan.steps {
            let output = execute(args, ctx).await?;
            if !rendered.is_empty() {
                rendered.push('\n');
            }
            rendered.push_str(&render_output(args, &output));
            if !output.status.success() {
                break;
            }
        }
        Ok(ctx.truncate(rendered))
    }
}

/// Validates the arguments and turns them into one fixed command sequence.
///
/// Preview and run both call this function, so what the user approves is
/// exactly what executes.
#[allow(clippy::too_many_lines)]
fn build_plan(input: &Value, ctx: &ToolContext) -> Result<Plan, ToolError> {
    let action = required_str(input, TOOL, "action")?.trim().to_ascii_lowercase();
    match action.as_str() {
        "status" => {
            Ok(Plan { steps: vec![strings(&["status", "--short", "--branch"])], risk: None })
        }
        "diff" => {
            let mut args = strings(&["diff", "--no-color"]);
            if optional_bool(input, "staged")? {
                args.push("--staged".to_owned());
            }
            if let Some(path) = optional_path(input, ctx)? {
                args.push("--".to_owned());
                args.push(path);
            }
            Ok(Plan { steps: vec![args], risk: None })
        }
        "log" => {
            let limit = log_limit(input)?;
            let mut args = strings(&["log", "--no-color", "--oneline", "--decorate", "-n"]);
            args.push(limit.to_string());
            if let Some(path) = optional_path(input, ctx)? {
                args.push("--".to_owned());
                args.push(path);
            }
            Ok(Plan { steps: vec![args], risk: None })
        }
        "show" => {
            let rev = optional_ref(input, "rev")?.unwrap_or_else(|| "HEAD".to_owned());
            let mut args = strings(&["show", "--no-color", "--no-ext-diff", "--stat", "--patch"]);
            args.push(rev);
            Ok(Plan { steps: vec![args], risk: None })
        }
        "branch_list" => {
            Ok(Plan { steps: vec![strings(&["branch", "--list", "--no-color"])], risk: None })
        }
        "remote_list" => Ok(Plan { steps: vec![strings(&["remote", "-v"])], risk: None }),
        "stash_list" => Ok(Plan { steps: vec![strings(&["stash", "list"])], risk: None }),
        "worktree_list" => Ok(Plan { steps: vec![strings(&["worktree", "list"])], risk: None }),
        "stage" => {
            let paths = git_paths(input, ctx)?;
            let mut args = strings(&["add", "--"]);
            args.extend(paths);
            Ok(Plan { steps: vec![args], risk: Some(Risk::Normal) })
        }
        "unstage" => {
            let paths = git_paths(input, ctx)?;
            let mut args = strings(&["reset", "-q", "HEAD", "--"]);
            args.extend(paths);
            Ok(Plan { steps: vec![args], risk: Some(Risk::Normal) })
        }
        "commit" => {
            let message = commit_message(input)?;
            let all = optional_bool(input, "all")?;
            if crate::labs::enabled(ctx.root(), "secret-gate") {
                let mut findings =
                    crate::labs::secret_gate_diff(ctx.root(), true).map_err(|err| {
                        invalid(format!("secret gate could not inspect the staged diff: {err}"))
                    })?;
                if all {
                    let worktree =
                        crate::labs::secret_gate_diff(ctx.root(), false).map_err(|err| {
                            invalid(format!(
                                "secret gate could not inspect the working diff: {err}"
                            ))
                        })?;
                    findings.extend(worktree);
                }
                if let Err(message) = crate::labs::render_secret_findings(&findings, "commit") {
                    return Err(invalid(message));
                }
            }
            let mut steps = Vec::new();
            if all {
                steps.push(strings(&["add", "-A"]));
            }
            steps.push(vec!["commit".to_owned(), "-m".to_owned(), message]);
            Ok(Plan { steps, risk: Some(Risk::Normal) })
        }
        "branch_create" => {
            let name = required_ref(input, "name")?;
            Ok(Plan { steps: vec![vec!["branch".to_owned(), name]], risk: Some(Risk::Normal) })
        }
        "checkout" => {
            let name = required_ref(input, "name")?;
            Ok(Plan { steps: vec![vec!["checkout".to_owned(), name]], risk: Some(Risk::Normal) })
        }
        "stash_push" => {
            let mut args = strings(&["stash", "push"]);
            if let Some(message) = optional_message(input)? {
                args.push("-m".to_owned());
                args.push(message);
            }
            Ok(Plan { steps: vec![args], risk: Some(Risk::Normal) })
        }
        "stash_pop" => {
            Ok(Plan { steps: vec![strings(&["stash", "pop"])], risk: Some(Risk::Normal) })
        }
        "merge" => {
            let name = required_ref(input, "name")?;
            Ok(Plan {
                steps: vec![vec!["merge".to_owned(), "--no-edit".to_owned(), name]],
                risk: Some(Risk::High { reason: "merges git history".to_owned() }),
            })
        }
        "rebase" => {
            let onto = required_ref(input, "onto")?;
            Ok(Plan {
                steps: vec![vec!["rebase".to_owned(), onto]],
                risk: Some(Risk::High { reason: "rewrites git history".to_owned() }),
            })
        }
        "push" => {
            let remote = push_remote(input)?;
            let mut args = vec!["push".to_owned()];
            if optional_bool(input, "set_upstream")? {
                args.push("-u".to_owned());
            }
            args.push(remote);
            if let Some(branch) = optional_ref(input, "name")? {
                args.push(branch);
            }
            Ok(Plan {
                steps: vec![args],
                risk: Some(Risk::High { reason: "publishes to a remote".to_owned() }),
            })
        }
        "worktree_add" => {
            let path = worktree_path(input, ctx)?;
            let mut args = strings(&["worktree", "add"]);
            if let Some(name) = optional_ref(input, "name")? {
                args.push("-b".to_owned());
                args.push(name);
            }
            args.push("--".to_owned());
            args.push(path);
            Ok(Plan { steps: vec![args], risk: Some(Risk::Normal) })
        }
        "worktree_remove" => {
            let path = worktree_path(input, ctx)?;
            let mut args = strings(&["worktree", "remove", "--"]);
            args.push(path);
            Ok(Plan { steps: vec![args], risk: Some(Risk::Normal) })
        }
        _ => {
            Err(invalid(format!("unknown action `{action}` — use one of: {}", ACTIONS.join(", "))))
        }
    }
}

/// Turns a static string slice into owned command arguments.
fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

/// Builds a `ToolError::InvalidInput` for this tool.
fn invalid(detail: impl Into<String>) -> ToolError {
    ToolError::InvalidInput { tool: TOOL.to_owned(), detail: detail.into() }
}

/// Reads an optional boolean argument, rejecting non-boolean values.
fn optional_bool(input: &Value, key: &str) -> Result<bool, ToolError> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(invalid(format!("`{key}` must be a boolean"))),
    }
}

/// Reads an optional string argument, rejecting other JSON types.
fn optional_string(input: &Value, key: &str) -> Result<Option<String>, ToolError> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(invalid(format!("`{key}` must be a string"))),
    }
}

/// Reads a required non-empty text argument without trimming its content.
fn required_text(input: &Value, key: &str) -> Result<String, ToolError> {
    let value = required_str(input, TOOL, key)?;
    if value.trim().is_empty() {
        return Err(invalid(format!("`{key}` must not be empty")));
    }
    if value.contains('\0') {
        return Err(invalid(format!("`{key}` must not contain NUL bytes")));
    }
    Ok(value)
}

/// Validates and returns a required git ref name.
fn required_ref(input: &Value, key: &str) -> Result<String, ToolError> {
    let value = required_text(input, key)?;
    if !valid_ref_name(&value) {
        return Err(invalid(format!(
            "invalid git ref `{value}` — use a branch, tag or commit name without spaces, \
             `..`, wildcards, control characters or a leading `-`"
        )));
    }
    Ok(value)
}

/// Validates and returns an optional git ref name.
fn optional_ref(input: &Value, key: &str) -> Result<Option<String>, ToolError> {
    let Some(value) = optional_string(input, key)? else {
        return Ok(None);
    };
    if !valid_ref_name(&value) {
        return Err(invalid(format!(
            "invalid git ref `{value}` — use a branch, tag or commit name without spaces, \
             `..`, wildcards, control characters or a leading `-`"
        )));
    }
    Ok(Some(value))
}

/// A conservative check for branch, tag, commit and revision names.
///
/// Git's own `check-ref-format` is broader than this. Rejecting a few valid but
/// confusing names is a deliberate trade: it rules out option injection and
/// path-like refs before a process is started.
fn valid_ref_name(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 200
        || value == "@"
        || value.starts_with('-')
        || value.starts_with('/')
        || value.ends_with('/')
        || value.ends_with('.')
        || has_lock_suffix(value)
    {
        return false;
    }
    if value.contains("..") || value.contains("@{") || value.contains("//") || value.contains('\\')
    {
        return false;
    }
    if value.chars().any(|ch| {
        ch.is_whitespace()
            || ch.is_control()
            || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | ']')
    }) {
        return false;
    }
    value.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && !segment.starts_with('.')
            && !segment.ends_with('.')
            && !has_lock_suffix(segment)
    })
}

fn has_lock_suffix(value: &str) -> bool {
    value.len() >= 5 && value.as_bytes()[value.len() - 5..].eq_ignore_ascii_case(b".lock")
}

/// Remote names are simpler than refs; path separators are never accepted.
fn valid_remote_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && !value.starts_with('-')
        && value != "."
        && value != ".."
        && !value.contains("..")
        && value.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

/// Returns the validated remote for a push, defaulting to `origin`.
fn push_remote(input: &Value) -> Result<String, ToolError> {
    let Some(remote) = optional_string(input, "remote")? else {
        return Ok("origin".to_owned());
    };
    if !valid_remote_name(&remote) {
        return Err(invalid(format!(
            "invalid git remote `{remote}` — use letters, digits, `-`, `_` or `.`"
        )));
    }
    Ok(remote)
}

/// Reads and validates the commit message.
fn commit_message(input: &Value) -> Result<String, ToolError> {
    let message = required_text(input, "message")?;
    if message.trim().is_empty() {
        return Err(invalid("`message` must not be empty"));
    }
    Ok(message)
}

/// Reads an optional stash message, rejecting an empty value when provided.
fn optional_message(input: &Value) -> Result<Option<String>, ToolError> {
    let Some(message) = optional_string(input, "message")? else {
        return Ok(None);
    };
    if message.trim().is_empty() {
        return Err(invalid("`message` must not be empty when provided"));
    }
    if message.contains('\0') {
        return Err(invalid("`message` must not contain NUL bytes"));
    }
    Ok(Some(message))
}

/// Reads and validates the `limit` argument for `log`.
fn log_limit(input: &Value) -> Result<u64, ToolError> {
    match input.get("limit") {
        None | Some(Value::Null) => Ok(DEFAULT_LOG_LIMIT),
        Some(value) => {
            let Some(limit) = value.as_u64() else {
                return Err(invalid("`limit` must be an integer between 1 and 50"));
            };
            if !(1..=MAX_LOG_LIMIT).contains(&limit) {
                return Err(invalid("`limit` must be between 1 and 50"));
            }
            Ok(limit)
        }
    }
}

/// Resolves a workspace-relative path and returns its display form.
fn resolve_display_path(
    candidate: &str,
    ctx: &ToolContext,
    what: &str,
) -> Result<String, ToolError> {
    if candidate.trim().is_empty() {
        return Err(invalid(format!("{what} must not be empty")));
    }
    if candidate.contains('\0') {
        return Err(invalid(format!("{what} must not contain NUL bytes")));
    }
    let absolute = ctx.resolve(candidate)?;
    let shown = ctx.display_path(&absolute);
    if shown.is_empty() { Ok(".".to_owned()) } else { Ok(shown) }
}

/// Resolves the optional path used by `diff` and `log`.
fn optional_path(input: &Value, ctx: &ToolContext) -> Result<Option<String>, ToolError> {
    let Some(path) = optional_string(input, "path")? else {
        return Ok(None);
    };
    resolve_display_path(&path, ctx, "`path`").map(Some)
}

/// Resolves and deduplicates the path list for `stage` and `unstage`.
fn git_paths(input: &Value, ctx: &ToolContext) -> Result<Vec<String>, ToolError> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(value) = input.get("paths") {
        let Some(array) = value.as_array() else {
            return Err(invalid("`paths` must be an array of strings"));
        };
        for item in array {
            let Some(path) = item.as_str() else {
                return Err(invalid("`paths` must contain only strings"));
            };
            candidates.push(path.to_owned());
        }
    }
    if let Some(value) = input.get("path") {
        match value {
            Value::String(path) => candidates.push(path.clone()),
            Value::Null => {}
            _ => return Err(invalid("`path` must be a string")),
        }
    }
    let mut resolved: Vec<String> = Vec::new();
    for candidate in candidates {
        let shown = resolve_display_path(&candidate, ctx, "path")?;
        if !resolved.contains(&shown) {
            resolved.push(shown);
        }
    }
    if resolved.is_empty() {
        return Err(invalid("stage and unstage need a non-empty `path` or `paths`"));
    }
    Ok(resolved)
}

/// Resolves a worktree path and refuses the workspace root itself.
fn worktree_path(input: &Value, ctx: &ToolContext) -> Result<String, ToolError> {
    let path = required_text(input, "path")?;
    let shown = resolve_display_path(&path, ctx, "`path`")?;
    if shown == "." || shown == ".." {
        return Err(invalid("worktree `path` must be a subdirectory inside the workspace"));
    }
    Ok(shown)
}

/// Runs one prepared git command and returns its raw output.
async fn execute(args: &[String], ctx: &ToolContext) -> Result<std::process::Output, ToolError> {
    let command_line = describe_args(args);
    let mut command = tokio::process::Command::new("git");
    command
        .args(args)
        .current_dir(ctx.root())
        // No stdin and no credential prompt: a push that needs a password fails
        // with a useful message instead of hanging until the timeout.
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat");
    let child = command.spawn().map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            invalid("`git` was not found on PATH — install Git and make sure `git` is available")
        } else {
            ToolError::Io { operation: "start", path: command_line.clone(), source }
        }
    })?;

    match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(source)) => Err(ToolError::Io { operation: "run", path: command_line, source }),
        Err(_) => Err(invalid(format!(
            "`{command_line}` did not finish within {} seconds and was killed.",
            TIMEOUT.as_secs()
        ))),
    }
}

/// Formats a finished git command for the model.
fn render_output(args: &[String], output: &std::process::Output) -> String {
    let command = describe_args(args);
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (has_stdout, has_stderr) = (!stdout.trim().is_empty(), !stderr.trim().is_empty());

    let mut rendered = format!("$ {command}\nexit code: {code}\n");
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

/// Renders a command sequence for the approval prompt.
fn describe_steps(steps: &[Vec<String>]) -> String {
    steps.iter().map(|args| describe_args(args)).collect::<Vec<_>>().join(" && ")
}

/// Renders one git command line with only the quoting a human needs to read it.
fn describe_args(args: &[String]) -> String {
    format!("git {}", args.iter().map(|arg| quote_arg(arg)).collect::<Vec<_>>().join(" "))
}

/// Quotes an argument for display, never for shell execution.
fn quote_arg(arg: &str) -> String {
    if !arg.is_empty()
        && arg.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '-' | '_' | '.' | '/' | ':' | '@' | '=' | '+' | ',')
        })
    {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    for ch in arg.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if other.is_control() => out.push('?'),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn run_git(root: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .expect("git is installed");
        assert!(status.success(), "git {args:?} failed");
    }

    fn repo() -> (tempfile::TempDir, ToolContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        run_git(root, &["init", "-q"]);
        run_git(root, &["config", "user.email", "test@example.com"]);
        run_git(root, &["config", "user.name", "Test User"]);
        run_git(root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("README.md"), "hello\n").expect("write file");
        run_git(root, &["add", "README.md"]);
        run_git(root, &["commit", "-q", "-m", "initial"]);
        let ctx = ToolContext::new(root);
        (dir, ctx)
    }

    #[tokio::test]
    async fn read_actions_preview_as_read_only() {
        let (_dir, ctx) = repo();

        for action in [
            json!({ "action": "status" }),
            json!({ "action": "diff" }),
            json!({ "action": "log", "limit": 5 }),
            json!({ "action": "show" }),
            json!({ "action": "branch_list" }),
            json!({ "action": "remote_list" }),
            json!({ "action": "stash_list" }),
            json!({ "action": "worktree_list" }),
        ] {
            let effect = Git.preview(action.clone(), &ctx).await.expect("preview");
            assert_eq!(effect, Effect::ReadOnly, "action: {action}");
        }
    }

    #[tokio::test]
    async fn mutating_actions_preview_as_execute_with_risk() {
        let (_dir, ctx) = repo();

        let effect = Git
            .preview(json!({ "action": "stage", "path": "README.md" }), &ctx)
            .await
            .expect("preview stage");
        match &effect {
            Effect::Execute { command, risk } => {
                assert_eq!(command.as_str(), "git add -- README.md");
                assert!(matches!(risk, Risk::Normal));
            }
            other => panic!("unexpected effect: {other:?}"),
        }

        let effect = Git.preview(json!({ "action": "push" }), &ctx).await.expect("preview push");
        match &effect {
            Effect::Execute { command, risk } => {
                assert_eq!(command.as_str(), "git push origin");
                assert!(matches!(risk, Risk::High { .. }));
            }
            other => panic!("unexpected effect: {other:?}"),
        }

        let effect = Git
            .preview(json!({ "action": "merge", "name": "other" }), &ctx)
            .await
            .expect("preview merge");
        match &effect {
            Effect::Execute { risk: Risk::High { .. }, .. } => {}
            other => panic!("merge should be high risk: {other:?}"),
        }
    }

    #[tokio::test]
    async fn stage_commit_log_and_show_work() {
        let (_dir, ctx) = repo();
        std::fs::write(ctx.root().join("new.txt"), "new\n").expect("write file");

        let staged =
            Git.run(json!({ "action": "stage", "path": "new.txt" }), &ctx).await.expect("stage");
        assert!(staged.contains("exit code: 0"), "unexpected: {staged}");

        let committed = Git
            .run(json!({ "action": "commit", "message": "add new file" }), &ctx)
            .await
            .expect("commit");
        assert!(committed.contains("exit code: 0"), "unexpected: {committed}");

        let log = Git.run(json!({ "action": "log", "limit": 5 }), &ctx).await.expect("log");
        assert!(log.contains("add new file"), "unexpected: {log}");

        let show = Git.run(json!({ "action": "show", "rev": "HEAD" }), &ctx).await.expect("show");
        assert!(show.contains("add new file"), "unexpected: {show}");
    }

    #[tokio::test]
    async fn commit_all_stages_tracked_changes_first() {
        let (_dir, ctx) = repo();
        std::fs::write(ctx.root().join("README.md"), "changed\n").expect("write file");

        let committed = Git
            .run(json!({ "action": "commit", "message": "change readme", "all": true }), &ctx)
            .await
            .expect("commit all");
        assert!(committed.contains("git add -A"), "unexpected: {committed}");
        assert!(
            committed.contains("exit code: 0"),
            "expected the commit step to succeed: {committed}"
        );

        let log = Git.run(json!({ "action": "log" }), &ctx).await.expect("log");
        assert!(log.contains("change readme"), "unexpected: {log}");
    }

    #[tokio::test]
    async fn branch_and_worktree_actions_work_inside_the_workspace() {
        let (_dir, ctx) = repo();

        let created = Git
            .run(json!({ "action": "branch_create", "name": "feature/x" }), &ctx)
            .await
            .expect("branch_create");
        assert!(created.contains("exit code: 0"), "unexpected: {created}");

        let branches =
            Git.run(json!({ "action": "branch_list" }), &ctx).await.expect("branch_list");
        assert!(branches.contains("feature/x"), "unexpected: {branches}");

        let added = Git
            .run(json!({ "action": "worktree_add", "path": "wt" }), &ctx)
            .await
            .expect("worktree_add");
        assert!(added.contains("exit code: 0"), "unexpected: {added}");

        let listed =
            Git.run(json!({ "action": "worktree_list" }), &ctx).await.expect("worktree_list");
        assert!(listed.contains("wt"), "unexpected: {listed}");

        let removed = Git
            .run(json!({ "action": "worktree_remove", "path": "wt" }), &ctx)
            .await
            .expect("worktree_remove");
        assert!(removed.contains("exit code: 0"), "unexpected: {removed}");
    }

    #[tokio::test]
    async fn invalid_refs_and_arguments_are_rejected() {
        let (_dir, ctx) = repo();

        for name in [
            "bad name", "-force", "a..b", "a~b", "a^b", "a:b", "a?b", "a*b", "a[b", "a\\b", "a@{b",
            "a.lock",
        ] {
            let error = Git
                .preview(json!({ "action": "branch_create", "name": name }), &ctx)
                .await
                .expect_err("invalid ref");
            assert!(matches!(error, ToolError::InvalidInput { .. }), "name {name}: {error:?}");
        }

        let effect = Git
            .preview(json!({ "action": "branch_create", "name": "feature/ok" }), &ctx)
            .await
            .expect("a normal branch name is valid");
        assert!(matches!(effect, Effect::Execute { .. }));

        let error = Git
            .preview(json!({ "action": "log", "limit": 0 }), &ctx)
            .await
            .expect_err("zero limit");
        assert!(matches!(error, ToolError::InvalidInput { .. }));

        let error = Git
            .preview(json!({ "action": "log", "limit": 51 }), &ctx)
            .await
            .expect_err("oversized limit");
        assert!(matches!(error, ToolError::InvalidInput { .. }));

        let error =
            Git.preview(json!({ "action": "teleport" }), &ctx).await.expect_err("unknown action");
        assert!(matches!(error, ToolError::InvalidInput { .. }));

        let error =
            Git.run(json!({ "action": "stage" }), &ctx).await.expect_err("stage needs a path");
        assert!(matches!(error, ToolError::InvalidInput { .. }));
    }

    #[tokio::test]
    async fn paths_outside_the_workspace_are_rejected() {
        let (_dir, ctx) = repo();

        let error = Git
            .run(json!({ "action": "stage", "path": "../outside.txt" }), &ctx)
            .await
            .expect_err("path traversal");
        assert!(matches!(error, ToolError::Path(_)), "unexpected: {error:?}");

        let error = Git
            .preview(json!({ "action": "worktree_add", "path": "../escape" }), &ctx)
            .await
            .expect_err("worktree traversal");
        assert!(matches!(error, ToolError::Path(_)), "unexpected: {error:?}");

        let error = Git
            .preview(json!({ "action": "worktree_add", "path": "." }), &ctx)
            .await
            .expect_err("workspace root is not a worktree path");
        assert!(matches!(error, ToolError::InvalidInput { .. }));
    }

    #[tokio::test]
    async fn secret_gate_blocks_a_commit_when_the_lab_is_enabled() {
        let (dir, ctx) = repo();
        std::fs::create_dir_all(dir.path().join(".truecode")).expect("config dir");
        std::fs::write(
            dir.path().join(".truecode").join("settings.json"),
            r#"{"labs":{"enabled":["secret-gate"]}}"#,
        )
        .expect("settings");
        let secret = format!("sk-{}", "A1b2C3d4E5f6G7h8I9j0K1l2");
        std::fs::write(dir.path().join("leak.txt"), format!("key = \"{secret}\"\n"))
            .expect("secret file");
        run_git(dir.path(), &["add", "leak.txt"]);

        let error = Git
            .preview(json!({ "action": "commit", "message": "add config" }), &ctx)
            .await
            .expect_err("secret gate must block the commit");
        let text = error.to_string();
        assert!(text.contains("Secret gate blocked"), "unexpected: {text}");
        assert!(text.contains("leak.txt:1"), "unexpected: {text}");
        assert!(!text.contains(&secret), "the secret value must never be shown");
    }

    #[test]
    fn ref_and_remote_validation_rejects_option_injection() {
        assert!(!valid_ref_name("-upload-pack=evil"));
        assert!(!valid_remote_name("-oProxyCommand=evil"));
        assert!(!valid_remote_name("../origin"));
        assert!(valid_ref_name("release-1.2"));
        assert!(valid_ref_name("feature/worktree"));
        assert!(valid_remote_name("upstream"));
    }
}
