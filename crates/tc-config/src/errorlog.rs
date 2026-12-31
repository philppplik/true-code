//! A small, append-only log of failures, kept on disk so they can be reviewed.
//!
//! The purpose is iteration: a provider error that only scrolled past in the
//! terminal cannot be compared with the next one. Every entry records when it
//! happened, which part of true-code produced it, the message and a little
//! context (model, tool, ...). No keys, prompts or file contents are logged.
//!
//! The log is best-effort by design: a failure to write the log must never turn
//! into a second failure in front of the user.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// One recorded failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    /// When it was recorded, in RFC 3339.
    pub at: String,
    /// Which part produced it: `provider`, `agent`, `cli`, `desktop`, ...
    pub scope: String,
    /// The message shown to the user.
    pub message: String,
    /// Small, non-sensitive facts that make the message reproducible.
    #[serde(default)]
    pub context: serde_json::Value,
}

/// Maximum message length kept per entry.
const MAX_MESSAGE: usize = 4_000;

/// Where the error log lives, or `None` when no data directory can be found.
#[must_use]
pub fn log_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "true-code")
        .map(|dirs| dirs.data_dir().join("errors.jsonl"))
}

/// Appends one failure to the log. Silently does nothing when the log is
/// unavailable, and never panics.
pub fn record(scope: &str, message: &str, context: serde_json::Value) {
    let Some(path) = log_path() else {
        return;
    };
    let truncated: String = {
        let mut end = message.len().min(MAX_MESSAGE);
        while end > 0 && !message.is_char_boundary(end) {
            end -= 1;
        }
        message[..end].to_owned()
    };
    let entry = LogEntry {
        at: chrono::Utc::now().to_rfc3339(),
        scope: scope.to_owned(),
        message: truncated,
        context,
    };
    let Ok(line) = serde_json::to_string(&entry) else {
        return;
    };
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write as _;
        let _ = writeln!(file, "{line}");
    }
}

/// The newest entries first, at most `limit`.
#[must_use]
pub fn recent(limit: usize) -> Vec<LogEntry> {
    let Some(path) = log_path() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut entries: Vec<LogEntry> =
        raw.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    entries.reverse();
    entries.truncate(limit);
    entries
}

/// Empties the log. Returns whether a log file existed and was removed.
#[must_use]
pub fn clear() -> bool {
    let Some(path) = log_path() else {
        return false;
    };
    std::fs::remove_file(path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_round_trips_through_json() {
        let entry = LogEntry {
            at: "2026-01-01T00:00:00Z".to_owned(),
            scope: "provider".to_owned(),
            message: "HTTP 429".to_owned(),
            context: serde_json::json!({ "model": "anthropic/claude-sonnet-4-5" }),
        };
        let raw = serde_json::to_string(&entry).expect("serialises");
        let back: LogEntry = serde_json::from_str(&raw).expect("parses");
        assert_eq!(back, entry);
    }

    #[test]
    fn an_old_entry_without_context_still_parses() {
        let raw = r#"{"at":"2026-01-01T00:00:00Z","scope":"cli","message":"boom"}"#;
        let back: LogEntry = serde_json::from_str(raw).expect("parses");
        assert_eq!(back.context, serde_json::Value::Null);
    }
}
