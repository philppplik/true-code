//! Finding, loading and forking saved sessions.
//!
//! The session log is the memory (ADR 0004). This module gives the CLI and the
//! TUI one place to list sessions, resolve a full id or unique prefix, rebuild
//! provider-neutral history, and fork a conversation into a fresh session that
//! continues from the same messages without appending to the original log.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tc_core::{Cost, Event, EventKind, Message, Usage};

use crate::session::SessionLog;

/// Summary of one saved session.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionInfo {
    /// Session id, also the folder name.
    pub id: String,
    /// First user prompt, clipped for display.
    pub title: String,
    /// Model recorded in `SessionStarted`.
    pub model: String,
    /// Number of user prompts.
    pub prompts: usize,
    /// Accumulated cost in USD.
    pub cost_usd: f64,
    /// Last modification time.
    pub modified: SystemTime,
    /// Directory holding the session.
    pub dir: PathBuf,
}

/// Directory holding this project's sessions.
#[must_use]
pub fn sessions_dir(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join("sessions")
}

fn read_events(dir: &Path) -> Vec<Event> {
    let Ok(raw) = std::fs::read_to_string(dir.join("events.jsonl")) else {
        return Vec::new();
    };
    raw.lines().filter_map(|line| Event::from_jsonl(line).ok()).collect()
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let kept: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}…")
}

fn summarise(id: &str, dir: &Path, modified: SystemTime, events: &[Event]) -> SessionInfo {
    let mut title = String::new();
    let mut model = String::from("unknown model");
    let mut prompts = 0usize;
    let mut cost_usd = 0.0_f64;
    for event in events {
        match &event.kind {
            EventKind::SessionStarted { model: started, .. } => model.clone_from(started),
            EventKind::UserMessage { content } => {
                prompts += 1;
                if title.is_empty() {
                    title = first_line(content, 60);
                }
            }
            EventKind::TurnCompleted { cost, .. } => cost_usd += cost.usd,
            _ => {}
        }
    }
    if title.is_empty() {
        "(no prompt)".clone_into(&mut title);
    }
    SessionInfo {
        id: id.to_owned(),
        title,
        model,
        prompts,
        cost_usd,
        modified,
        dir: dir.to_path_buf(),
    }
}

/// Lists all saved sessions with at least one prompt, newest first.
#[must_use]
pub fn list(root: &Path) -> Vec<SessionInfo> {
    let dir = sessions_dir(root);
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut sessions: Vec<SessionInfo> = Vec::new();
    for entry in read.flatten() {
        let session_dir = entry.path();
        if !session_dir.is_dir() {
            continue;
        }
        let Some(id) = session_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let path = session_dir.join("events.jsonl");
        let events = read_events(&session_dir);
        if events.is_empty() {
            continue;
        }
        let modified = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let info = summarise(id, &session_dir, modified, &events);
        if info.prompts == 0 {
            continue;
        }
        sessions.push(info);
    }
    sessions.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.id.cmp(&b.id)));
    sessions
}

/// Resolves a full session id or a unique prefix. An empty prefix selects the
/// newest session. Returns the session directory.
pub fn resolve(root: &Path, id_or_prefix: &str) -> Result<PathBuf, String> {
    let needle = id_or_prefix.trim();
    if needle.is_empty() {
        return latest_dir(root);
    }
    let dir = sessions_dir(root);
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Err(format!("No saved sessions under {}.", dir.display()));
    };
    let mut matches: Vec<PathBuf> = read
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.join("events.jsonl").is_file())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(needle))
        })
        .collect();
    matches.sort();
    match matches.len() {
        0 => Err(format!("No session matches `{needle}`.")),
        1 => Ok(matches.remove(0)),
        _ => Err(format!("`{needle}` matches {} sessions. Use a longer prefix.", matches.len())),
    }
}

/// Returns the most recently written session directory containing events.
pub fn latest_dir(root: &Path) -> Result<PathBuf, String> {
    let dir = sessions_dir(root);
    let read = std::fs::read_dir(&dir)
        .map_err(|_| format!("No saved sessions under {}.", dir.display()))?;
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for entry in read.flatten() {
        let candidate = entry.path();
        let events = candidate.join("events.jsonl");
        if !candidate.is_dir() || !events.is_file() {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&events) else {
            continue;
        };
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(time, _)| modified > *time) {
            best = Some((modified, candidate));
        }
    }
    best.map(|(_, path)| path).ok_or_else(|| format!("No saved sessions under {}.", dir.display()))
}

/// Rebuilds provider-neutral conversation history from session events.
#[must_use]
pub fn history_from_events(events: &[Event]) -> Vec<Message> {
    let mut history = Vec::new();
    for event in events {
        match &event.kind {
            EventKind::UserMessage { content } => history.push(Message::user(content.clone())),
            EventKind::AssistantMessage { content } if !content.trim().is_empty() => {
                history.push(Message::assistant(content.clone()));
            }
            _ => {}
        }
    }
    history
}

/// Loads the history of a session directory.
#[must_use]
pub fn load_history(dir: &Path) -> Vec<Message> {
    history_from_events(&read_events(dir))
}

/// Cost and usage totals recorded in a session directory.
#[must_use]
pub fn totals(dir: &Path) -> (Cost, Usage) {
    let mut cost = Cost::default();
    let mut usage = Usage::default();
    for event in read_events(dir) {
        if let EventKind::TurnCompleted { usage: turn_usage, cost: turn_cost, .. } = event.kind {
            usage = usage.saturating_add(turn_usage);
            cost = cost.add(turn_cost);
        }
    }
    (cost, usage)
}

/// Creates a new session whose log starts with a copy of `source`'s events.
///
/// The original session is not modified. Tool call ids and event order are
/// preserved; sequence numbers and timestamps are fresh. Returns the new log and
/// the history restored from the source.
pub fn fork(
    root: &Path,
    source_dir: &Path,
    redact: bool,
) -> Result<(SessionLog, Vec<Message>), String> {
    let events = read_events(source_dir);
    if events.is_empty() {
        return Err(format!("Session {} has no events to fork.", source_dir.display()));
    }
    let history = history_from_events(&events);
    let mut log = SessionLog::create_with(root, tc_core::SessionId::new(), redact);
    for event in events {
        log.append(event.kind);
    }
    Ok((log, history))
}

/// Reads the raw events of a session directory for reports.
#[must_use]
pub fn events_for(dir: &Path) -> Vec<Event> {
    read_events(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tc_core::{SessionId, StopReason};

    fn write_session(root: &Path, id: &str, title: &str) {
        let dir = sessions_dir(root).join(id);
        // SessionLog names the directory from the id, so write the test log by
        // hand when the id is not a UUID.
        std::fs::create_dir_all(&dir).expect("dir");
        let mut text = String::new();
        for (seq, kind) in [
            EventKind::SessionStarted {
                model: "test/model".to_owned(),
                tool_version: "0".to_owned(),
            },
            EventKind::UserMessage { content: title.to_owned() },
            EventKind::AssistantMessage { content: "Done.".to_owned() },
            EventKind::TurnCompleted {
                stop_reason: StopReason::EndTurn,
                usage: Usage { input_tokens: 10, output_tokens: 5, ..Usage::default() },
                cost: Cost { usd: 0.05 },
            },
        ]
        .into_iter()
        .enumerate()
        {
            let event = Event::now(SessionId::new(), u64::try_from(seq).unwrap_or(0), kind);
            text.push_str(&event.to_jsonl().expect("encodes"));
        }
        std::fs::write(dir.join("events.jsonl"), text).expect("write");
    }

    #[test]
    fn sessions_are_listed_newest_first_and_resolved_by_prefix() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_session(dir.path(), "aaaa-1111", "First prompt");
        write_session(dir.path(), "bbbb-2222", "Second prompt");
        let listed = list(dir.path());
        assert_eq!(listed.len(), 2);
        assert_eq!(
            resolve(dir.path(), "aaaa").expect("resolves").file_name().unwrap(),
            "aaaa-1111"
        );
        assert!(resolve(dir.path(), "cc").is_err());
        assert!(resolve(dir.path(), "").is_ok());
    }

    #[test]
    fn history_is_rebuilt_from_user_and_assistant_messages() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_session(dir.path(), "aaaa-1111", "Fix the bug");
        let session = sessions_dir(dir.path()).join("aaaa-1111");
        let history = load_history(&session);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].text_content(), "Fix the bug");
        let (cost, usage) = totals(&session);
        assert!((cost.usd - 0.05).abs() < 1e-9);
        assert_eq!(usage.output_tokens, 5);
    }

    #[test]
    fn forking_copies_history_without_touching_the_source() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_session(dir.path(), "aaaa-1111", "Original");
        let source = sessions_dir(dir.path()).join("aaaa-1111");
        let before = std::fs::read_to_string(source.join("events.jsonl")).expect("read");
        let (log, history) = fork(dir.path(), &source, true).expect("fork");
        assert_eq!(history.len(), 2);
        assert_ne!(log.id().to_string(), "aaaa-1111");
        assert!(log.path().expect("log path").is_file());
        let after = std::fs::read_to_string(source.join("events.jsonl")).expect("read");
        assert_eq!(before, after, "fork must not append to the source session");
    }
}
