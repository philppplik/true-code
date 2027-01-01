//! Saved chats: listing and loading past conversations.
//!
//! Every session true-code runs is already written as an append-only JSON Lines
//! log under `.truecode/sessions/<id>/events.jsonl`. `/chats` reads those logs
//! back so a conversation can be found and continued after quitting the TUI.
//! Nothing new is stored: the session log is the memory.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tc_config::PROJECT_DIR;
use tc_core::{Cost, Event, EventKind, Message, Usage};

use crate::app::{Entry, ToolState};

/// One saved chat, summarised for the picker.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatSummary {
    /// Session identifier, which is also the folder name.
    pub id: String,
    /// First thing the user asked, trimmed for display.
    pub title: String,
    /// Model recorded when the session started.
    pub model: String,
    /// Number of user prompts in the chat.
    pub prompts: usize,
    /// Total cost recorded for the chat.
    pub cost_usd: f64,
    /// When the log was last written, formatted for display.
    pub modified: String,
    /// Path to the event log.
    pub path: PathBuf,
}

/// A chat restored from disk, ready to show and continue.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedChat {
    /// Summary of the chat that was loaded.
    pub summary: ChatSummary,
    /// Visible transcript restored from the log.
    pub entries: Vec<Entry>,
    /// Provider-neutral history for the agent to continue from.
    pub history: Vec<Message>,
    /// Cost accumulated in the loaded chat.
    pub cost: Cost,
    /// Token usage accumulated in the loaded chat.
    pub usage: Usage,
}

/// Directory holding this project's sessions.
#[must_use]
pub fn sessions_dir(root: &Path) -> PathBuf {
    root.join(PROJECT_DIR).join("sessions")
}

/// Lists every saved chat that has at least one prompt, newest first.
#[must_use]
pub fn list(root: &Path) -> Vec<ChatSummary> {
    let dir = sessions_dir(root);
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut chats: Vec<(SystemTime, ChatSummary)> = Vec::new();
    for entry in read.flatten() {
        let session_dir = entry.path();
        if !session_dir.is_dir() {
            continue;
        }
        let Some(id) = session_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let path = session_dir.join("events.jsonl");
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let events: Vec<Event> =
            raw.lines().filter_map(|line| Event::from_jsonl(line).ok()).collect();
        if events.is_empty() {
            continue;
        }
        let modified_time = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let summary = summarise(id, &path, modified_time, &events);
        if summary.prompts == 0 {
            continue;
        }
        chats.push((modified_time, summary));
    }

    chats.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    chats.into_iter().map(|(_, summary)| summary).collect()
}

/// Builds a summary from the events of one session log.
fn summarise(id: &str, path: &Path, modified: SystemTime, events: &[Event]) -> ChatSummary {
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
                    title = first_line(content, 56);
                }
            }
            EventKind::TurnCompleted { cost, .. } => cost_usd += cost.usd,
            _ => {}
        }
    }
    if title.is_empty() {
        "(no prompt)".clone_into(&mut title);
    }
    let modified =
        chrono::DateTime::<chrono::Utc>::from(modified).format("%Y-%m-%d %H:%M").to_string();
    ChatSummary {
        id: id.to_owned(),
        title,
        model,
        prompts,
        cost_usd,
        modified,
        path: path.to_path_buf(),
    }
}

/// Loads one saved chat by session id.
#[must_use]
pub fn load(root: &Path, id: &str) -> Option<LoadedChat> {
    let path = sessions_dir(root).join(id).join("events.jsonl");
    let raw = std::fs::read_to_string(&path).ok()?;
    let events: Vec<Event> = raw.lines().filter_map(|line| Event::from_jsonl(line).ok()).collect();
    if events.is_empty() {
        return None;
    }
    let modified =
        std::fs::metadata(&path).and_then(|meta| meta.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let summary = summarise(id, &path, modified, &events);

    let mut entries = Vec::new();
    let mut history = Vec::new();
    let mut cost = Cost::default();
    let mut usage = Usage::default();
    for event in &events {
        match &event.kind {
            EventKind::UserMessage { content } => {
                entries.push(Entry::User(content.clone()));
                history.push(Message::user(content.clone()));
            }
            EventKind::AssistantMessage { content } => {
                if !content.trim().is_empty() {
                    entries.push(Entry::Assistant(content.clone()));
                    history.push(Message::assistant(content.clone()));
                }
            }
            EventKind::ToolCalled { tool, input, .. } => {
                entries.push(Entry::Tool {
                    tool: tool.clone(),
                    summary: summarise_input(input),
                    state: ToolState::Done,
                });
            }
            EventKind::Compacted { summary, .. } => {
                entries.push(Entry::Assistant(format!(
                    "Context was compacted into this note:\n{summary}"
                )));
            }
            EventKind::TurnCompleted { usage: turn_usage, cost: turn_cost, .. } => {
                usage = usage.saturating_add(*turn_usage);
                cost = cost.add(*turn_cost);
            }
            _ => {}
        }
    }

    Some(LoadedChat { summary, entries, history, cost, usage })
}

/// First line of `text`, clipped to `max` characters.
fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let kept: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// Renders tool arguments as one short line.
fn summarise_input(input: &serde_json::Value) -> String {
    let Some(object) = input.as_object() else {
        return String::new();
    };
    let joined = object
        .iter()
        .map(|(key, value)| match value {
            serde_json::Value::String(text) => format!("{key}={text}"),
            other => format!("{key}={other}"),
        })
        .collect::<Vec<_>>()
        .join(" ");
    if joined.chars().count() <= 120 {
        joined
    } else {
        format!("{}…", joined.chars().take(119).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tc_core::EventKind;

    #[test]
    fn a_session_log_is_listed_and_restored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let session = sessions_dir(dir.path()).join("chat-1");
        std::fs::create_dir_all(&session).expect("session dir");
        let mut log = String::new();
        for (seq, kind) in [
            EventKind::SessionStarted {
                model: "openrouter/auto".to_owned(),
                tool_version: "0.4.0".to_owned(),
            },
            EventKind::UserMessage { content: "Fix the bug\nin auth".to_owned() },
            EventKind::AssistantMessage { content: "Done.".to_owned() },
            EventKind::TurnCompleted {
                stop_reason: tc_core::StopReason::EndTurn,
                usage: Usage { input_tokens: 100, output_tokens: 20, ..Usage::default() },
                cost: Cost { usd: 0.12 },
            },
        ]
        .into_iter()
        .enumerate()
        {
            let event =
                Event::now(tc_core::SessionId::new(), u64::try_from(seq).unwrap_or(0), kind);
            log.push_str(&event.to_jsonl().expect("encodes"));
        }
        std::fs::write(session.join("events.jsonl"), log).expect("write log");

        let chats = list(dir.path());
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].title, "Fix the bug");
        assert_eq!(chats[0].model, "openrouter/auto");
        assert_eq!(chats[0].prompts, 1);
        assert!((chats[0].cost_usd - 0.12).abs() < 1e-9);

        let loaded = load(dir.path(), "chat-1").expect("chat loads");
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.history.len(), 2);
        assert_eq!(loaded.usage.output_tokens, 20);
        assert!((loaded.cost.usd - 0.12).abs() < 1e-9);
    }

    #[test]
    fn a_missing_or_empty_sessions_folder_is_not_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(list(dir.path()).is_empty());
        assert!(load(dir.path(), "missing").is_none());
    }
}
