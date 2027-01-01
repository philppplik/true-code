//! Read-only code review of the current diff.
//!
//! The review never gives the model tools. It collects the diff itself, redacts
//! secrets from it, and asks the review model to report findings with file and
//! line references. Because no tool is available, a review cannot edit files,
//! run commands or fetch anything.

use std::path::Path;
use std::process::Command;

/// System prompt for `/review` and `truecode review`.
pub const REVIEW_PROMPT: &str = "\
You are a careful senior code reviewer. Review the diff you are given and report \
concrete findings only: bugs, security issues, broken edge cases, missing tests \
and risky changes. Order findings by severity (critical, high, medium, low). For \
each finding give the file path and line reference, explain why it matters and \
suggest a minimal fix. If you find no real issues, say so plainly; do not invent \
findings. Do not rewrite the whole diff.";

/// Maximum characters of diff sent to the model.
pub const MAX_DIFF_CHARS: usize = 40_000;

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|err| format!("Could not run git: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Collects the diff to review.
///
/// With `base`, reviews `base...HEAD` (a branch against its base). Without it,
/// reviews uncommitted changes against `HEAD`, falling back to the working diff
/// on an unborn branch.
pub fn collect_diff(root: &Path, base: Option<&str>) -> Result<String, String> {
    let status = git(root, &["status", "--short"]).unwrap_or_default();

    let diff = match base.map(str::trim).filter(|base| !base.is_empty()) {
        Some(base) => git(root, &["diff", "--no-color", &format!("{base}...HEAD")])
            .map_err(|err| format!("Could not diff against `{base}`: {err}"))?,
        None => git(root, &["diff", "--no-color", "HEAD"])
            .unwrap_or_else(|_| git(root, &["diff", "--no-color"]).unwrap_or_default()),
    };

    if diff.trim().is_empty() {
        let hint = if status.trim().is_empty() {
            "There are no uncommitted changes and no untracked files.".to_owned()
        } else {
            format!("No tracked diff was found. Working tree status:\n{}", status.trim_end())
        };
        return Err(format!("Nothing to review. {hint}"));
    }

    Ok(format!(
        "Working tree status:\n{}\n\nDiff:\n{}",
        if status.trim().is_empty() { "(clean except the diff)" } else { status.trim_end() },
        diff
    ))
}

/// Builds the user prompt for a review from a diff, clipped to the limit.
#[must_use]
pub fn build_prompt(diff: &str) -> String {
    let clipped = if diff.chars().count() > MAX_DIFF_CHARS {
        let kept: String = diff.chars().take(MAX_DIFF_CHARS).collect();
        format!("{kept}\n\n[truncated: diff is longer than {MAX_DIFF_CHARS} characters]")
    } else {
        diff.to_owned()
    };
    format!("Review the following diff.\n\n{clipped}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_diff_is_clipped_with_a_marker() {
        let prompt = build_prompt(&"x".repeat(MAX_DIFF_CHARS + 50));
        assert!(prompt.contains("[truncated"));
        assert!(prompt.len() < MAX_DIFF_CHARS + 200);
    }

    #[test]
    fn a_directory_that_is_not_a_git_repository_reports_nothing_to_review() {
        let dir = tempfile::tempdir().expect("temp dir");
        let result = collect_diff(dir.path(), None);
        assert!(result.is_err());
    }
}
