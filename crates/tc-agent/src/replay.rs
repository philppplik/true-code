//! Deterministic agent replay (Labs).
//!
//! A replay fixture is a normalized, redacted sequence of assistant decisions
//! (text, tool calls and stop reasons) extracted from a session log. Replaying
//! it uses a local stub provider and never executes real writes, shell commands
//! or network requests.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use futures::stream;
use serde::{Deserialize, Serialize};
use tc_core::{Delta, Price, StopReason, ToolCall, Usage};
use tc_core::{Event, EventKind};
use tc_providers::{DeltaStream, Provider, ProviderError, Request};

/// Version of the replay fixture format.
pub const REPLAY_VERSION: u32 = 1;

const MAX_STEPS: usize = 200;
const MAX_TOOL_CALLS_PER_STEP: usize = 50;
const MAX_TEXT_CHARS: usize = 8_000;
const MAX_INPUT_BYTES: usize = 16_384;
const MAX_STRING_CHARS: usize = 2_000;
const MAX_REPLAY_LIST: usize = 200;

/// One assistant decision step in a replay fixture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ReplayStep {
    /// Assistant text for this step, redacted and bounded.
    pub text: String,
    /// Tool calls the model requested in this step.
    pub tool_calls: Vec<ToolCall>,
    /// Why the turn stopped.
    pub stop_reason: StopReason,
}

/// A normalized, redacted replay fixture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayFixture {
    /// Fixture format version.
    pub version: u32,
    /// Session id the fixture was recorded from.
    pub session_id: String,
    /// Model id reported at session start (or `replay`).
    pub model: String,
    /// When the fixture was recorded, RFC 3339.
    pub recorded_at: String,
    /// Recorded decision steps, oldest first.
    pub steps: Vec<ReplayStep>,
}

impl Default for ReplayFixture {
    fn default() -> Self {
        Self {
            version: REPLAY_VERSION,
            session_id: String::new(),
            model: "replay".to_owned(),
            recorded_at: String::new(),
            steps: Vec::new(),
        }
    }
}

/// Summary of one request seen by [`ReplayProvider`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayRequestSummary {
    /// Number of messages in the request.
    pub message_count: usize,
    /// Number of tools offered to the model.
    pub tool_count: usize,
    /// Character count of the system prompt, when present.
    pub system_chars: usize,
}

#[derive(Debug)]
struct ReplayState {
    fixture: ReplayFixture,
    cursor: usize,
    requests: Vec<ReplayRequestSummary>,
}

/// A provider that replays recorded decisions without any network or tool effects.
#[derive(Debug)]
pub struct ReplayProvider {
    id: String,
    state: Mutex<ReplayState>,
}

impl ReplayProvider {
    /// Builds a replay provider from a loaded fixture.
    #[must_use]
    pub fn from_fixture(fixture: ReplayFixture) -> Self {
        let id = format!(
            "replay/{}",
            if fixture.model.trim().is_empty() { "fixture" } else { fixture.model.trim() }
        );
        Self { id, state: Mutex::new(ReplayState { fixture, cursor: 0, requests: Vec::new() }) }
    }

    /// Requests observed so far, in order.
    #[must_use]
    pub fn requests_seen(&self) -> Vec<ReplayRequestSummary> {
        self.state.lock().map_or_else(
            |poison| poison.into_inner().requests.clone(),
            |state| state.requests.clone(),
        )
    }

    /// Number of requests observed so far.
    #[must_use]
    pub fn request_count(&self) -> usize {
        self.state
            .lock()
            .map_or_else(|poison| poison.into_inner().requests.len(), |state| state.requests.len())
    }

    /// Steps already served.
    #[must_use]
    pub fn steps_served(&self) -> usize {
        self.state.lock().map_or_else(|poison| poison.into_inner().cursor, |state| state.cursor)
    }

    /// Total recorded steps.
    #[must_use]
    pub fn total_steps(&self) -> usize {
        self.state.lock().map_or_else(
            |poison| poison.into_inner().fixture.steps.len(),
            |state| state.fixture.steps.len(),
        )
    }
}

/// Policy note: replay never executes effects.
#[must_use]
pub fn policy_for_replay() -> &'static str {
    "Replay is read-only: recorded decisions are returned by a stub provider. Tool effects are never executed; writes, shell commands, network fetches and MCP calls are blocked."
}

fn provider_error(detail: impl Into<String>) -> ProviderError {
    ProviderError::Decode { provider: "replay", detail: detail.into() }
}

#[async_trait::async_trait]
impl Provider for ReplayProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn context_window(&self) -> u32 {
        200_000
    }

    fn price(&self) -> Price {
        Price::FREE
    }

    async fn stream(&self, request: Request) -> Result<DeltaStream, ProviderError> {
        let mut state =
            self.state.lock().map_err(|_| provider_error("replay state is poisoned"))?;
        state.requests.push(ReplayRequestSummary {
            message_count: request.messages.len(),
            tool_count: request.tools.len(),
            system_chars: request.system.as_ref().map_or(0, |system| system.chars().count()),
        });
        let Some(step) = state.fixture.steps.get(state.cursor).cloned() else {
            return Ok(Box::pin(stream::iter(vec![Err(provider_error(format!(
                "replay fixture exhausted after {} step(s)",
                state.cursor
            )))])));
        };
        state.cursor += 1;
        drop(state);

        let mut deltas: Vec<Result<Delta, ProviderError>> = Vec::new();
        deltas.push(Ok(Delta::Started { model: self.id.clone() }));
        if !step.text.is_empty() {
            deltas.push(Ok(Delta::Text { text: step.text.clone() }));
        }
        for call in step.tool_calls {
            deltas.push(Ok(Delta::ToolCall(call)));
        }
        deltas
            .push(Ok(Delta::Completed { stop_reason: step.stop_reason, usage: Usage::default() }));
        Ok(Box::pin(stream::iter(deltas)))
    }
}

fn redact_clip(raw: &str, limit: usize) -> String {
    let redacted = tc_config::redact::redact_with_marker(raw.trim());
    if redacted.chars().count() <= limit {
        return redacted;
    }
    let clipped: String = redacted.chars().take(limit).collect();
    format!("{clipped}...")
}

fn redact_json(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(text) => {
            serde_json::Value::String(redact_clip(text, MAX_STRING_CHARS))
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(redact_json).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                let clean_key = redact_clip(key, 120);
                out.insert(clean_key, redact_json(item));
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}

fn normalize_tool_input(input: &serde_json::Value) -> serde_json::Value {
    let redacted = redact_json(input);
    let encoded_len = serde_json::to_string(&redacted).map_or(usize::MAX, |text| text.len());
    if encoded_len > MAX_INPUT_BYTES {
        serde_json::json!({
            "_truncated": format!("argument payload exceeded replay cap ({encoded_len} bytes)")
        })
    } else {
        redacted
    }
}

fn validate_session_id(id: &str) -> Result<String, String> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 80 || trimmed.contains("..") {
        return Err(format!("invalid session id `{id}`"));
    }
    if !trimmed.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')) {
        return Err(format!("invalid session id `{id}`"));
    }
    Ok(trimmed.to_owned())
}

fn sessions_root(root: &Path) -> PathBuf {
    root.join(".truecode").join("sessions")
}

fn resolve_session(root: &Path, wanted: &str) -> Result<(String, PathBuf), String> {
    let wanted = validate_session_id(wanted)?;
    let sessions = sessions_root(root);
    let exact = sessions.join(&wanted).join("events.jsonl");
    if exact.is_file() {
        return Ok((wanted, exact));
    }
    let mut matches = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&sessions) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(&wanted) {
                let log = entry.path().join("events.jsonl");
                if log.is_file() {
                    matches.push((name, log));
                }
            }
        }
    }
    matches.sort_by(|a, b| a.0.cmp(&b.0));
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(format!("no session log found for `{wanted}` under {}", sessions.display())),
        _ => Err(format!(
            "session id `{wanted}` is ambiguous ({} matching logs); use the full id",
            matches.len()
        )),
    }
}

fn replays_dir(root: &Path) -> PathBuf {
    root.join(".truecode").join("replays")
}

fn fixture_path(root: &Path, session_id: &str) -> PathBuf {
    replays_dir(root).join(format!("{session_id}.json"))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|err| format!("cannot write {}: {err}", tmp.display()))?;
    if std::fs::rename(&tmp, path).is_ok() {
        return Ok(());
    }
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {err}", path.display())
    })
}

/// Records a normalized, redacted replay fixture from a session log.
///
/// The fixture contains only assistant decisions (text, tool calls, stop
/// reasons). Tool outputs and user prompts are not copied.
pub fn record_replay_fixture(root: &Path, session_id: &str) -> Result<PathBuf, String> {
    let (session_id, events_path) = resolve_session(root, session_id)?;
    let raw = std::fs::read_to_string(&events_path)
        .map_err(|err| format!("cannot read {}: {err}", events_path.display()))?;
    let mut model = "replay".to_owned();
    let mut steps: Vec<ReplayStep> = Vec::new();
    let mut current: Option<ReplayStep> = None;
    let mut parsed = 0usize;

    let push_current = |steps: &mut Vec<ReplayStep>, current: &mut Option<ReplayStep>| {
        if let Some(step) = current.take()
            && (!step.text.is_empty() || !step.tool_calls.is_empty())
            && steps.len() < MAX_STEPS
        {
            steps.push(step);
        }
    };

    for line in raw.lines() {
        let Ok(event) = Event::from_jsonl(line) else {
            continue;
        };
        parsed += 1;
        match &event.kind {
            EventKind::SessionStarted { model: started, .. } => {
                if !started.trim().is_empty() {
                    model = redact_clip(started, 120);
                }
            }
            EventKind::AssistantMessage { content } => {
                push_current(&mut steps, &mut current);
                let text = redact_clip(content, MAX_TEXT_CHARS);
                current = Some(ReplayStep {
                    text,
                    tool_calls: Vec::new(),
                    stop_reason: StopReason::EndTurn,
                });
            }
            EventKind::ToolCalled { call_id, tool, input } => {
                let step = current.get_or_insert_with(ReplayStep::default);
                if step.tool_calls.len() < MAX_TOOL_CALLS_PER_STEP {
                    step.tool_calls.push(ToolCall {
                        id: redact_clip(call_id, 120),
                        name: redact_clip(tool, 120),
                        input: normalize_tool_input(input),
                    });
                }
            }
            EventKind::TurnCompleted { stop_reason, .. } => {
                if let Some(step) = current.as_mut() {
                    step.stop_reason = *stop_reason;
                }
            }
            _ => {}
        }
    }
    push_current(&mut steps, &mut current);
    if parsed == 0 {
        return Err(format!("{} has no readable session events", events_path.display()));
    }
    if steps.is_empty() {
        return Err(format!("session `{session_id}` has no assistant turns to replay"));
    }

    let fixture = ReplayFixture {
        version: REPLAY_VERSION,
        session_id: session_id.clone(),
        model,
        recorded_at: chrono::Utc::now().to_rfc3339(),
        steps: steps.into_iter().take(MAX_STEPS).collect(),
    };
    let mut encoded = serde_json::to_string_pretty(&fixture)
        .map_err(|err| format!("cannot encode replay fixture: {err}"))?;
    encoded.push('\n');
    let path = fixture_path(root, &session_id);
    atomic_write(&path, encoded.as_bytes())?;
    Ok(path)
}

/// Loads and validates a replay fixture.
pub fn load_replay_fixture(path: &Path) -> Result<ReplayFixture, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|err| format!("cannot read replay fixture {}: {err}", path.display()))?;
    let fixture: ReplayFixture = serde_json::from_str(&raw)
        .map_err(|err| format!("{} is not a valid replay fixture: {err}", path.display()))?;
    if fixture.version != REPLAY_VERSION {
        return Err(format!(
            "unsupported replay fixture version {} in {} (expected {REPLAY_VERSION})",
            fixture.version,
            path.display()
        ));
    }
    if fixture.steps.len() > MAX_STEPS {
        return Err(format!(
            "replay fixture {} has {} steps; the hard cap is {MAX_STEPS}",
            path.display(),
            fixture.steps.len()
        ));
    }
    Ok(fixture)
}

/// Lists recorded replay session ids, sorted and bounded.
#[must_use]
pub fn list_replays(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(replays_dir(root)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| {
            entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .filter_map(|entry| {
            entry.path().file_stem().and_then(|stem| stem.to_str()).map(str::to_owned)
        })
        .collect();
    names.sort();
    names.truncate(MAX_REPLAY_LIST);
    names
}

/// Renders a deterministic decision trace for a session, recording a fixture
/// first when none exists. No real effects are executed.
#[allow(clippy::too_many_lines)]
pub fn render_replay_report(root: &Path, session_id: &str) -> Result<String, String> {
    let wanted = validate_session_id(session_id)?;
    let path = fixture_path(root, &wanted);
    let (path, recorded) =
        if path.is_file() { (path, false) } else { (record_replay_fixture(root, &wanted)?, true) };
    let fixture = load_replay_fixture(&path)?;
    let mut out = format!(
        "Deterministic replay report (Labs, read-only)\nSession: {}\nModel: {}\nFixture: {} ({} step(s), {})\n\n{}\n\nDecision trace:\n",
        fixture.session_id,
        fixture.model,
        path.display(),
        fixture.steps.len(),
        if recorded { "recorded now" } else { "loaded" },
        policy_for_replay()
    );
    for (index, step) in fixture.steps.iter().enumerate() {
        let _ = writeln!(out, "Step {} ({:?}):", index + 1, step.stop_reason);
        if !step.text.is_empty() {
            let _ = writeln!(out, "  text: {}", redact_clip(&step.text, 300));
        }
        if step.tool_calls.is_empty() {
            out.push_str("  tool calls: none\n");
        } else {
            for call in &step.tool_calls {
                let arguments = serde_json::to_string(&call.input)
                    .unwrap_or_else(|_| "<unserialisable>".to_owned());
                let _ = writeln!(
                    out,
                    "  tool call: {} {} [id {}]",
                    redact_clip(&call.name, 80),
                    redact_clip(&arguments, 300),
                    redact_clip(&call.id, 80)
                );
            }
        }
    }
    out.push_str(
        "\nNo real effects executed: replay returns recorded decisions only and never runs tools.\n",
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt as _;
    use std::io::Write as _;
    use tc_core::SessionId;

    fn write_session(root: &Path, id: &str, secret: &str) -> PathBuf {
        let dir = sessions_root(root).join(id);
        std::fs::create_dir_all(&dir).expect("session dir");
        let path = dir.join("events.jsonl");
        let mut file = std::fs::File::create(&path).expect("events file");
        let session = SessionId::new();
        let events = vec![
            Event::now(
                session,
                0,
                EventKind::SessionStarted {
                    model: "test/model".to_owned(),
                    tool_version: "0.5.0".to_owned(),
                },
            ),
            Event::now(
                session,
                1,
                EventKind::UserMessage { content: "read the manifest".to_owned() },
            ),
            Event::now(
                session,
                2,
                EventKind::AssistantMessage {
                    content: format!("Decision: read Cargo.toml first ({secret})"),
                },
            ),
            Event::now(
                session,
                3,
                EventKind::ToolCalled {
                    call_id: "call_1".to_owned(),
                    tool: "read_file".to_owned(),
                    input: serde_json::json!({"path": "Cargo.toml", "api_key": secret}),
                },
            ),
            Event::now(
                session,
                4,
                EventKind::TurnCompleted {
                    stop_reason: StopReason::ToolUse,
                    usage: Usage::default(),
                    cost: tc_core::Cost::default(),
                },
            ),
            Event::now(session, 5, EventKind::AssistantMessage { content: "All done.".to_owned() }),
            Event::now(
                session,
                6,
                EventKind::TurnCompleted {
                    stop_reason: StopReason::EndTurn,
                    usage: Usage::default(),
                    cost: tc_core::Cost::default(),
                },
            ),
        ];
        for event in events {
            writeln!(file, "{}", serde_json::to_string(&event).expect("event json"))
                .expect("write event");
        }
        writeln!(file, "{{ not a valid event").expect("write malformed line");
        path
    }

    #[test]
    fn fixture_round_trip_redacts_secrets_and_lists_replays() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret = format!("sk-{}", "Q1w2E3r4T5y6U7i8O9p0");
        write_session(dir.path(), "session-a", &secret);

        let path = record_replay_fixture(dir.path(), "session-a").expect("record");
        assert_eq!(path, fixture_path(dir.path(), "session-a"));
        let raw = std::fs::read_to_string(&path).expect("fixture raw");
        assert!(!raw.contains(&secret), "fixture must redact secrets: {raw}");
        assert!(raw.contains("REDACTED") || raw.contains("redacted"), "marker expected: {raw}");
        assert!(!raw.contains("read the manifest"), "user prompts are not copied");

        let fixture = load_replay_fixture(&path).expect("load");
        assert_eq!(fixture.version, REPLAY_VERSION);
        assert_eq!(fixture.model, "test/model");
        assert_eq!(fixture.steps.len(), 2);
        assert_eq!(fixture.steps[0].tool_calls.len(), 1);
        assert_eq!(fixture.steps[0].tool_calls[0].name, "read_file");
        assert_eq!(fixture.steps[0].stop_reason, StopReason::ToolUse);
        assert_eq!(fixture.steps[1].text, "All done.");
        assert_eq!(list_replays(dir.path()), vec!["session-a".to_owned()]);
    }

    #[test]
    fn replay_report_uses_existing_fixture_or_records_one_without_effects() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret = format!("sk-{}", "M9n8B7v6C5x4Z3l2K1j0");
        write_session(dir.path(), "report-session", &secret);

        let report = render_replay_report(dir.path(), "report-session").expect("report");
        assert!(report.contains("Deterministic replay report"));
        assert!(report.contains("recorded now"));
        assert!(report.contains("never executes") || report.contains("never runs tools"));
        assert!(report.contains("read_file"));
        assert!(!report.contains(&secret));
        assert!(report.contains("No real effects executed"));

        let again = render_replay_report(dir.path(), "report-session").expect("report again");
        assert!(again.contains("loaded"));
        assert_eq!(list_replays(dir.path()).len(), 1);
        assert!(policy_for_replay().contains("never executed"));
    }

    #[test]
    fn replay_provider_serves_scripted_decisions_and_tracks_requests() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_session(dir.path(), "provider-session", "not-a-secret");
        let path = record_replay_fixture(dir.path(), "provider-session").expect("record");
        let fixture = load_replay_fixture(&path).expect("load");
        let provider = ReplayProvider::from_fixture(fixture);
        assert_eq!(provider.total_steps(), 2);
        assert_eq!(provider.request_count(), 0);
        assert_eq!(provider.price(), Price::FREE);

        let deltas = futures::executor::block_on(async {
            let mut stream = provider
                .stream(Request::new(Some("system".to_owned()), vec![tc_core::Message::user("go")]))
                .await
                .expect("stream");
            let mut collected = Vec::new();
            while let Some(item) = stream.next().await {
                collected.push(item.expect("delta"));
            }
            collected
        });
        assert!(matches!(deltas.first(), Some(Delta::Started { .. })));
        assert!(
            deltas
                .iter()
                .any(|delta| matches!(delta, Delta::Text { text } if text.contains("Decision")))
        );
        assert!(
            deltas
                .iter()
                .any(|delta| matches!(delta, Delta::ToolCall(call) if call.name == "read_file"))
        );
        assert!(matches!(deltas.last(), Some(Delta::Completed { .. })));
        assert_eq!(provider.request_count(), 1);
        assert_eq!(provider.requests_seen()[0].message_count, 1);
        assert_eq!(provider.requests_seen()[0].system_chars, 6);
        assert_eq!(provider.steps_served(), 1);

        let second = futures::executor::block_on(async {
            let mut stream = provider
                .stream(Request::new(None, vec![tc_core::Message::user("go")]))
                .await
                .expect("stream");
            let mut collected = Vec::new();
            while let Some(item) = stream.next().await {
                collected.push(item.expect("delta"));
            }
            collected
        });
        assert!(
            second.iter().any(|delta| matches!(delta, Delta::Text { text } if text == "All done.")),
            "second step expected: {second:?}"
        );
        assert_eq!(provider.steps_served(), 2);
        let third = futures::executor::block_on(async {
            let mut stream = provider
                .stream(Request::new(None, vec![tc_core::Message::user("again")]))
                .await
                .expect("stream");
            stream.next().await.expect("item").expect_err("exhausted now")
        });
        assert!(third.to_string().contains("exhausted"));
        assert_eq!(provider.request_count(), 3);
    }

    #[test]
    fn malformed_missing_and_unsafe_inputs_are_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(list_replays(dir.path()).is_empty());
        assert!(record_replay_fixture(dir.path(), "missing").is_err());
        assert!(record_replay_fixture(dir.path(), "../escape").is_err());
        assert!(record_replay_fixture(dir.path(), "").is_err());
        assert!(render_replay_report(dir.path(), "../escape").is_err());
        assert!(load_replay_fixture(&dir.path().join("missing.json")).is_err());

        let invalid_json = dir.path().join("bad.json");
        std::fs::write(&invalid_json, "{ nope").expect("write");
        assert!(load_replay_fixture(&invalid_json).is_err());

        let wrong_version = dir.path().join("wrong.json");
        std::fs::write(&wrong_version, r#"{"version":99,"steps":[]}"#).expect("write");
        let err = load_replay_fixture(&wrong_version).expect_err("version mismatch");
        assert!(err.contains("unsupported replay fixture version"), "err: {err}");

        let empty_session = sessions_root(dir.path()).join("empty");
        std::fs::create_dir_all(&empty_session).expect("dir");
        std::fs::write(empty_session.join("events.jsonl"), "garbage\n").expect("write");
        assert!(record_replay_fixture(dir.path(), "empty").is_err());
    }

    #[test]
    fn oversized_tool_inputs_are_truncated_deterministically() {
        let parts: Vec<String> =
            (0..12).map(|index| format!("{index}:{}", "a".repeat(MAX_STRING_CHARS))).collect();
        let huge = serde_json::json!({"parts": parts});
        let normalized = normalize_tool_input(&huge);
        assert!(normalized.get("_truncated").is_some(), "expected cap marker: {normalized}");
        let big_string = serde_json::json!({"content": "a".repeat(MAX_STRING_CHARS + 50)});
        let clipped = normalize_tool_input(&big_string);
        let text = clipped.get("content").and_then(serde_json::Value::as_str).unwrap_or("");
        assert!(text.chars().count() <= MAX_STRING_CHARS + 3, "string should be bounded");
    }
}
