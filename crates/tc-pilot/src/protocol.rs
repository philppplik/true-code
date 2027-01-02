//! Line-delimited action protocol with incremental parsing and stream control.
//!
//! The model may stream JSON Lines or simple lines such as
//! `ACTION click x=10 y=20 label=Save [POINT:10,20:Save:screen0]`.
//! Complete lines are dispatched as soon as they arrive; cancel and language
//! changes abort the rest of the stream.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ink::{InkError, PointTag, extract_point_tags};

/// Errors produced while parsing or streaming action lines.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtocolError {
    /// The line was not valid JSON.
    #[error("invalid JSON action line: {0}")]
    InvalidJson(String),
    /// A JSON line had no usable `action` string.
    #[error("action line has no `action` field")]
    MissingAction,
    /// A key/value token was malformed.
    #[error("invalid action argument: {0}")]
    InvalidArgument(String),
    /// A POINT tag was malformed.
    #[error(transparent)]
    InvalidPoint(#[from] InkError),
    /// A line was neither JSON nor an `ACTION …` line.
    #[error("unsupported action line: {0}")]
    UnsupportedLine(String),
    /// The provider switched language mid-stream.
    #[error("stream aborted: language changed from `{from}` to `{to}`")]
    LanguageChanged {
        /// Previous language tag.
        from: String,
        /// New language tag.
        to: String,
    },
}

/// How soon an action line can be dispatched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchClass {
    /// Safe display/control action; dispatch on its own line while streaming.
    ImmediateSafe,
    /// Action that changes the desktop or runs something; send through the gate.
    NeedsGate,
}

/// One parsed structured action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolAction {
    /// Verb such as `click`, `scroll`, `draw`, `stop` or `explain`.
    pub verb: String,
    /// Key/value arguments, with positional arguments as `arg1`, `arg2`, …
    pub args: BTreeMap<String, String>,
    /// Optional POINT annotation attached to the action.
    pub point: Option<PointTag>,
    /// Original line that produced this action.
    pub raw: String,
}

impl ProtocolAction {
    /// Parses one JSON or `ACTION …` line. Blank and comment lines return `Ok(None)`.
    pub fn parse(line: &str) -> Result<Option<Self>, ProtocolError> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            return Ok(None);
        }
        if trimmed.starts_with('{') {
            return parse_json(trimmed).map(Some);
        }
        parse_text(trimmed).map(Some)
    }

    /// True for cancel/stop/abort verbs.
    #[must_use]
    pub fn is_cancel(&self) -> bool {
        matches!(self.verb.as_str(), "stop" | "stopp" | "cancel" | "abort" | "abbruch")
    }

    /// Whether this line is safe to dispatch immediately while the rest streams.
    #[must_use]
    pub fn dispatch_class(&self) -> DispatchClass {
        if self.is_cancel()
            || matches!(
                self.verb.as_str(),
                "explain" | "draw" | "annotate" | "point" | "query" | "mode"
            )
        {
            DispatchClass::ImmediateSafe
        } else {
            DispatchClass::NeedsGate
        }
    }

    /// Speculative capture warmup hint for the next step, if this verb benefits.
    #[must_use]
    pub fn warmup_hint(&self) -> Option<WarmupHint> {
        let (target, reason) = match self.verb.as_str() {
            "click" | "double_click" | "right_click" => {
                ("cursor-region", "pre-warm the region around the cursor")
            }
            "scroll" => ("viewport-region", "pre-warm the scrolling viewport"),
            "open" | "open_project" => ("workspace-window", "pre-warm the next project window"),
            "type" | "type_text" => ("focused-input", "pre-warm the focused input area"),
            _ => return None,
        };
        Some(WarmupHint { target: target.to_owned(), reason: reason.to_owned(), speculative: true })
    }
}

/// A speculative capture hint that can be started before the action finishes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarmupHint {
    /// Logical capture target, e.g. `cursor-region`.
    pub target: String,
    /// Why it is useful.
    pub reason: String,
    /// Always true: hints never block or claim a capture is required.
    pub speculative: bool,
}

fn parse_json(line: &str) -> Result<ProtocolAction, ProtocolError> {
    let value: serde_json::Value =
        serde_json::from_str(line).map_err(|err| ProtocolError::InvalidJson(err.to_string()))?;
    let object =
        value.as_object().ok_or_else(|| ProtocolError::InvalidJson("not an object".to_owned()))?;
    let verb = object
        .get("action")
        .or_else(|| object.get("verb"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(ProtocolError::MissingAction)?
        .to_ascii_lowercase();
    let mut args = BTreeMap::new();
    if let Some(extra) = object.get("args") {
        match extra {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    if let Some(text) = scalar_to_string(value) {
                        args.insert(key.clone(), text);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for (index, value) in items.iter().enumerate() {
                    if let Some(text) = scalar_to_string(value) {
                        args.insert(format!("arg{}", index + 1), text);
                    }
                }
            }
            _ => {}
        }
    }
    for (key, value) in object {
        if matches!(key.as_str(), "action" | "verb" | "args" | "point") {
            continue;
        }
        if let Some(text) = scalar_to_string(value) {
            args.entry(key.clone()).or_insert(text);
        }
    }
    let point = if let Some(raw_point) = object.get("point") {
        match raw_point {
            serde_json::Value::String(text) => Some(parse_point_value(text)?),
            serde_json::Value::Object(map) => {
                let x = map.get("x").and_then(serde_json::Value::as_i64);
                let y = map.get("y").and_then(serde_json::Value::as_i64);
                if let (Some(x), Some(y)) = (x, y) {
                    let x = i32::try_from(x)
                        .map_err(|_| InkError::InvalidCoordinates(format!("{x},{y}")))?;
                    let y = i32::try_from(y)
                        .map_err(|_| InkError::InvalidCoordinates(format!("{x},{y}")))?;
                    let label =
                        map.get("label").and_then(serde_json::Value::as_str).map(str::to_owned);
                    let screen = map
                        .get("screen")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|value| u32::try_from(value).ok());
                    Some(PointTag { x, y, label, screen })
                } else {
                    None
                }
            }
            _ => None,
        }
    } else {
        None
    };
    Ok(ProtocolAction { verb, args, point, raw: line.to_owned() })
}

fn parse_point_value(text: &str) -> Result<PointTag, ProtocolError> {
    let trimmed = text.trim();
    if trimmed.starts_with('[') {
        PointTag::parse(trimmed).map_err(ProtocolError::from)
    } else {
        PointTag::parse(&format!("[POINT:{trimmed}]")).map_err(ProtocolError::from)
    }
}

fn scalar_to_string(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        serde_json::Value::Bool(flag) => Some(flag.to_string()),
        serde_json::Value::Null | serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            None
        }
    }
}

fn parse_text(line: &str) -> Result<ProtocolAction, ProtocolError> {
    let Some(rest) = strip_action_keyword(line) else {
        return Err(ProtocolError::UnsupportedLine(line.to_owned()));
    };
    let (without_points, points) = strip_point_tags(rest)?;
    let mut tokens = tokenize(&without_points)?;
    let verb = tokens
        .next()
        .map(|token| token.to_ascii_lowercase())
        .filter(|verb| !verb.is_empty())
        .ok_or_else(|| ProtocolError::InvalidArgument("missing verb after ACTION".to_owned()))?;
    let mut args = BTreeMap::new();
    let mut positional = 0usize;
    for token in tokens {
        if let Some((key, value)) = token.split_once('=') {
            let key = key.trim();
            if key.is_empty() {
                return Err(ProtocolError::InvalidArgument(token));
            }
            args.insert(key.to_owned(), value.to_owned());
        } else {
            positional += 1;
            args.insert(format!("arg{positional}"), token);
        }
    }
    let point = points.into_iter().next();
    Ok(ProtocolAction { verb, args, point, raw: line.to_owned() })
}

fn strip_action_keyword(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let keyword_end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let keyword = &trimmed[..keyword_end];
    if keyword.eq_ignore_ascii_case("ACTION") {
        Some(trimmed[keyword_end..].trim_start())
    } else {
        None
    }
}

fn strip_point_tags(text: &str) -> Result<(String, Vec<PointTag>), ProtocolError> {
    let tags = extract_point_tags(text)?;
    if tags.is_empty() {
        return Ok((text.to_owned(), tags));
    }
    let mut stripped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[POINT:") {
        stripped.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find(']') else {
            return Err(ProtocolError::InvalidPoint(InkError::InvalidPointTag(after.to_owned())));
        };
        stripped.push(' ');
        rest = &after[end + 1..];
    }
    stripped.push_str(rest);
    Ok((stripped, tags))
}

fn tokenize(text: &str) -> Result<impl Iterator<Item = String>, ProtocolError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '\\' if in_quotes => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            ch if ch.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if in_quotes {
        return Err(ProtocolError::InvalidArgument("unterminated quoted argument".to_owned()));
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens.into_iter())
}

/// Incremental line parser; accepts chunks split at arbitrary byte positions.
#[derive(Debug, Default)]
pub struct ActionStreamParser {
    buffer: String,
}

impl ActionStreamParser {
    /// Creates an empty parser.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a chunk and returns one result per complete non-empty line.
    pub fn feed(&mut self, chunk: &str) -> Vec<Result<ProtocolAction, ProtocolError>> {
        self.buffer.push_str(chunk);
        let mut results = Vec::new();
        while let Some(index) = self.buffer.find('\n') {
            let line: String = self.buffer.drain(..=index).collect();
            match ProtocolAction::parse(line.trim_end_matches(['\r', '\n'])) {
                Ok(Some(action)) => results.push(Ok(action)),
                Ok(None) => {}
                Err(err) => results.push(Err(err)),
            }
        }
        results
    }

    /// Flushes a final line that did not end in a newline.
    pub fn finish(&mut self) -> Option<Result<ProtocolAction, ProtocolError>> {
        let remaining = std::mem::take(&mut self.buffer);
        let trimmed = remaining.trim();
        if trimmed.is_empty() {
            return None;
        }
        match ProtocolAction::parse(trimmed) {
            Ok(Some(action)) => Some(Ok(action)),
            Ok(None) => None,
            Err(err) => Some(Err(err)),
        }
    }

    /// Drops buffered bytes, for example after a cancel.
    pub fn clear(&mut self) {
        self.buffer.clear();
    }
}

/// Result of feeding one chunk into a controlled stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamChunk {
    /// Actions ready to dispatch, in arrival order.
    pub actions: Vec<ProtocolAction>,
    /// Parse or stream errors. One bad line never drops later lines.
    pub errors: Vec<ProtocolError>,
    /// Speculative capture hints derived from accepted actions.
    pub warmups: Vec<WarmupHint>,
    /// True once a cancel or language change stopped the stream.
    pub aborted: bool,
}

/// Streaming state with cancel and language-change aborts.
#[derive(Debug, Default)]
pub struct ActionStream {
    parser: ActionStreamParser,
    aborted: bool,
    language: Option<String>,
}

impl ActionStream {
    /// Creates an idle stream.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds text and an optional language tag.
    ///
    /// A different language tag aborts the stream before new lines dispatch.
    /// A cancel action is included in `actions` so it can be dispatched
    /// immediately; later lines in the same chunk are dropped.
    pub fn feed(&mut self, chunk: &str, language: Option<&str>) -> StreamChunk {
        if let Some(new_language) = language.map(str::trim).filter(|lang| !lang.is_empty()) {
            if let Some(previous) = &self.language {
                if !previous.eq_ignore_ascii_case(new_language) {
                    let from = previous.clone();
                    let to = new_language.to_owned();
                    self.aborted = true;
                    self.parser.clear();
                    return StreamChunk {
                        actions: Vec::new(),
                        errors: vec![ProtocolError::LanguageChanged { from, to }],
                        warmups: Vec::new(),
                        aborted: true,
                    };
                }
            } else {
                self.language = Some(new_language.to_owned());
            }
        }
        if self.aborted {
            return StreamChunk {
                actions: Vec::new(),
                errors: Vec::new(),
                warmups: Vec::new(),
                aborted: true,
            };
        }
        let parsed = self.parser.feed(chunk);
        let mut actions = Vec::new();
        let mut errors = Vec::new();
        let mut warmups = Vec::new();
        for item in parsed {
            match item {
                Ok(action) => {
                    let cancel = action.is_cancel();
                    if let Some(hint) = action.warmup_hint() {
                        warmups.push(hint);
                    }
                    actions.push(action);
                    if cancel {
                        self.aborted = true;
                        self.parser.clear();
                        break;
                    }
                }
                Err(err) => errors.push(err),
            }
        }
        StreamChunk { actions, errors, warmups, aborted: self.aborted }
    }

    /// Flushes a trailing line without a newline.
    pub fn finish(&mut self) -> StreamChunk {
        if self.aborted {
            return StreamChunk {
                actions: Vec::new(),
                errors: Vec::new(),
                warmups: Vec::new(),
                aborted: true,
            };
        }
        let mut actions = Vec::new();
        let mut errors = Vec::new();
        let mut warmups = Vec::new();
        match self.parser.finish() {
            Some(Ok(action)) => {
                if let Some(hint) = action.warmup_hint() {
                    warmups.push(hint);
                }
                let cancel = action.is_cancel();
                actions.push(action);
                if cancel {
                    self.aborted = true;
                }
            }
            Some(Err(err)) => errors.push(err),
            None => {}
        }
        StreamChunk { actions, errors, warmups, aborted: self.aborted }
    }

    /// Clears the abort flag and starts a fresh stream; the language resets.
    pub fn reset(&mut self) {
        self.parser.clear();
        self.aborted = false;
        self.language = None;
    }

    /// True once a cancel or language change aborted the current run.
    #[must_use]
    pub fn is_aborted(&self) -> bool {
        self.aborted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_text_action_lines() {
        let json = r#"{"action":"click","args":{"x":10,"y":20},"label":"Save","point":"[POINT:10,20:Save:screen1]"}"#;
        let action = ProtocolAction::parse(json).expect("parses").expect("not blank");
        assert_eq!(action.verb, "click");
        assert_eq!(action.args.get("x").map(String::as_str), Some("10"));
        assert_eq!(action.point.as_ref().and_then(|p| p.label.as_deref()), Some("Save"));
        assert_eq!(action.dispatch_class(), DispatchClass::NeedsGate);
        assert_eq!(action.warmup_hint().expect("hint").target, "cursor-region");

        let text = "ACTION type text=\"Hello world\" [POINT:100,200:Field:screen0]";
        let action = ProtocolAction::parse(text).expect("parses").expect("not blank");
        assert_eq!(action.verb, "type");
        assert_eq!(action.args.get("text").map(String::as_str), Some("Hello world"));
        assert_eq!(action.point.as_ref().map(|p| p.x), Some(100));

        let draw =
            ProtocolAction::parse("ACTION draw shape=circle").expect("parses").expect("not blank");
        assert_eq!(draw.dispatch_class(), DispatchClass::ImmediateSafe);
    }

    #[test]
    fn blank_comment_and_malformed_lines_are_handled() {
        assert!(ProtocolAction::parse("   ").expect("ok").is_none());
        assert!(ProtocolAction::parse("# comment").expect("ok").is_none());
        assert!(ProtocolAction::parse("// comment").expect("ok").is_none());
        assert!(matches!(ProtocolAction::parse("{not json"), Err(ProtocolError::InvalidJson(_))));
        assert!(matches!(
            ProtocolAction::parse("{\"args\":{}}"),
            Err(ProtocolError::MissingAction)
        ));
        assert!(matches!(
            ProtocolAction::parse("hello world"),
            Err(ProtocolError::UnsupportedLine(_))
        ));
        assert!(matches!(
            ProtocolAction::parse("ACTION type text=\"unterminated"),
            Err(ProtocolError::InvalidArgument(_))
        ));
        assert!(matches!(
            ProtocolAction::parse("ACTION click [POINT:bad]"),
            Err(ProtocolError::InvalidPoint(_))
        ));
    }

    #[test]
    fn incremental_parser_reassembles_split_chunks() {
        let mut parser = ActionStreamParser::new();
        assert!(parser.feed("ACTION scroll dir=do").is_empty());
        let out = parser.feed("wn\nACTION explain\n");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].as_ref().expect("ok").verb, "scroll");
        assert_eq!(out[1].as_ref().expect("ok").verb, "explain");
        assert_eq!(parser.feed("ACTION open\n").len(), 1);
        assert!(parser.finish().is_none());
    }

    #[test]
    fn bad_line_does_not_hide_the_next_line() {
        let mut parser = ActionStreamParser::new();
        let out = parser.feed("{bad json\nACTION explain\n");
        assert_eq!(out.len(), 2);
        assert!(out[0].is_err());
        assert_eq!(out[1].as_ref().expect("ok").verb, "explain");
    }

    #[test]
    fn cancel_stops_later_actions_in_the_same_chunk() {
        let mut stream = ActionStream::new();
        let chunk =
            stream.feed("ACTION click x=1 y=2\nACTION stop\nACTION type text=no\n", Some("en"));
        assert_eq!(chunk.actions.len(), 2);
        assert_eq!(chunk.actions[1].verb, "stop");
        assert!(chunk.aborted);
        assert!(stream.is_aborted());
        let later = stream.feed("ACTION click x=3 y=4\n", Some("en"));
        assert!(later.actions.is_empty());
        assert!(later.aborted);
        stream.reset();
        assert!(!stream.is_aborted());
    }

    #[test]
    fn language_change_aborts_and_reports_error() {
        let mut stream = ActionStream::new();
        let first = stream.feed("ACTION scroll dir=down\n", Some("en"));
        assert_eq!(first.actions.len(), 1);
        assert!(!first.aborted);
        let second = stream.feed("ACTION click x=1 y=2\n", Some("de"));
        assert!(second.actions.is_empty());
        assert!(second.aborted);
        assert!(
            matches!(second.errors.as_slice(), [ProtocolError::LanguageChanged { from, to }] if from == "en" && to == "de")
        );
    }

    #[test]
    fn warmups_are_speculative_and_never_block() {
        let mut stream = ActionStream::new();
        let chunk =
            stream.feed("ACTION click x=1 y=2\nACTION scroll dir=down\nACTION explain\n", None);
        assert_eq!(chunk.warmups.len(), 2);
        assert!(chunk.warmups.iter().all(|hint| hint.speculative));
        assert!(chunk.warmups.iter().any(|hint| hint.target == "cursor-region"));
        assert!(chunk.warmups.iter().any(|hint| hint.target == "viewport-region"));
        let chunk = stream.feed("ACTION click x=1 y=2", None);
        assert!(chunk.actions.is_empty());
        let flushed = stream.finish();
        assert_eq!(flushed.actions.len(), 1);
    }
}
