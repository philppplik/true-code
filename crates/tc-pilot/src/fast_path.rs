//! Deterministic local grammar for clear Pilot commands.
//!
//! Clear commands run without a model round trip. Anything ambiguous or
//! unknown asks for the model instead of guessing.

use serde::{Deserialize, Serialize};

use crate::action::{Action, CheckKind, ScrollDirection};
use crate::mode::PilotMode;

/// Result of compiling an utterance on the local fast path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledCommand {
    /// The original utterance, trimmed.
    pub utterance: String,
    /// Structured action if a deterministic rule matched.
    pub action: Action,
    /// True when the model should plan or disambiguate instead.
    pub requires_model: bool,
    /// Why the fast path matched or deferred.
    pub reason: String,
    /// 1.0 for a deterministic match, 0.0 when deferred.
    pub confidence: f32,
}

impl CompiledCommand {
    fn matched(utterance: &str, action: Action, reason: &str) -> Self {
        Self {
            utterance: utterance.to_owned(),
            action,
            requires_model: false,
            reason: reason.to_owned(),
            confidence: 1.0,
        }
    }

    fn deferred(utterance: &str, action: Action, reason: &str) -> Self {
        Self {
            utterance: utterance.to_owned(),
            action,
            requires_model: true,
            reason: reason.to_owned(),
            confidence: 0.0,
        }
    }
}

/// Compiles one utterance with the local grammar.
///
/// The function is pure and does no I/O. It recognises English and common
/// German phrasings.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn compile_fast_path(utterance: &str) -> CompiledCommand {
    let original = utterance.trim();
    if original.is_empty() {
        return CompiledCommand::deferred(
            original,
            Action::Unknown { utterance: String::new() },
            "empty utterance",
        );
    }
    let normalized = normalize(original);

    // Stop wins over everything else.
    if matches!(
        normalized.as_str(),
        "stop" | "stopp" | "halt" | "cancel" | "abort" | "abbruch" | "anhalten" | "sofort stopp"
    ) {
        return CompiledCommand::matched(original, Action::Stop, "stop phrase matched locally");
    }
    if matches!(
        normalized.as_str(),
        "what did you just do"
            | "what did you do"
            | "what have you just done"
            | "was hast du gerade gemacht"
            | "was hast du gemacht"
            | "was hast du eben gemacht"
    ) {
        return CompiledCommand::matched(
            original,
            Action::QueryLast,
            "action-history query matched locally",
        );
    }
    if matches!(
        normalized.as_str(),
        "undo"
            | "undo that"
            | "undo last action"
            | "revert last action"
            | "rückgängig"
            | "mach das rückgängig"
            | "mache das rückgängig"
    ) {
        return CompiledCommand::matched(original, Action::Undo, "undo phrase matched locally");
    }
    if matches!(
        normalized.as_str(),
        "repeat"
            | "again"
            | "do that again"
            | "repeat that"
            | "nochmal"
            | "noch mal"
            | "wiederholen"
            | "mach das nochmal"
    ) {
        return CompiledCommand::matched(original, Action::Repeat, "repeat phrase matched locally");
    }
    if matches!(
        normalized.as_str(),
        "status"
            | "git status"
            | "show status"
            | "show project status"
            | "zeig status"
            | "status zeigen"
    ) {
        return CompiledCommand::matched(
            original,
            Action::RunCheck { check: CheckKind::Status },
            "status command matched locally",
        );
    }
    if matches!(
        normalized.as_str(),
        "test"
            | "tests"
            | "run test"
            | "run tests"
            | "run the tests"
            | "start tests"
            | "tests laufen lassen"
            | "tests ausführen"
            | "teste"
    ) {
        return CompiledCommand::matched(
            original,
            Action::RunCheck { check: CheckKind::Test },
            "test command matched locally",
        );
    }
    if matches!(
        normalized.as_str(),
        "format"
            | "format code"
            | "run format"
            | "fmt"
            | "formatiere"
            | "code formatieren"
            | "formatiere code"
    ) {
        return CompiledCommand::matched(
            original,
            Action::RunCheck { check: CheckKind::Format },
            "format command matched locally",
        );
    }

    if let Some(mode) = parse_mode_command(&normalized) {
        return CompiledCommand::matched(
            original,
            Action::SetMode { mode },
            "mode switch matched locally",
        );
    }

    // Explain phrases.
    if matches!(
        normalized.as_str(),
        "explain this"
            | "explain"
            | "explain that"
            | "erklär das"
            | "erkläre das"
            | "erklär mir das"
            | "was ist das"
    ) {
        return CompiledCommand::matched(
            original,
            Action::Explain { target: None },
            "explain phrase matched locally",
        );
    }
    if let Some(target) =
        strip_prefix_original(original, &["explain ", "erklär ", "erkläre ", "erkläre mir "])
            .filter(|target| !target.is_empty())
    {
        return CompiledCommand::matched(
            original,
            Action::Explain { target: Some(target) },
            "explain target matched locally",
        );
    }

    // Click forms: row first, then coordinates.
    if normalized.starts_with("click row ")
        || normalized.starts_with("click line ")
        || normalized.starts_with("klick zeile ")
        || normalized.starts_with("klicke zeile ")
        || normalized.starts_with("klick auf zeile ")
    {
        if let Some(row) =
            first_number(&normalized).filter(|row| *row > 0).and_then(|row| u32::try_from(row).ok())
        {
            return CompiledCommand::matched(
                original,
                Action::ClickRow { row },
                "click-row command matched locally",
            );
        }
        return CompiledCommand::deferred(
            original,
            Action::Unknown { utterance: original.to_owned() },
            "click-row needs a positive row number",
        );
    }
    if normalized.starts_with("click")
        || normalized.starts_with("klick")
        || normalized.starts_with("click at")
    {
        let numbers = all_numbers(&normalized);
        if let [x, y] = numbers[..]
            && let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y))
        {
            return CompiledCommand::matched(
                original,
                Action::ClickPoint { x, y },
                "click coordinate matched locally",
            );
        }
        return CompiledCommand::deferred(
            original,
            Action::Unknown { utterance: original.to_owned() },
            "click target is ambiguous without row or x,y coordinates",
        );
    }

    // Type text: preserve the user's original casing and punctuation.
    if let Some(text) = strip_prefix_original(
        original,
        &["type text ", "type ", "tippe text ", "tippe ", "schreibe ", "schreib "],
    ) {
        if text.is_empty() {
            return CompiledCommand::deferred(
                original,
                Action::Unknown { utterance: original.to_owned() },
                "typing needs text after the command",
            );
        }
        return CompiledCommand::matched(
            original,
            Action::TypeText { text },
            "typing command matched locally",
        );
    }

    // Scroll commands, optionally with a line count.
    if let Some((direction, amount)) = parse_scroll(&normalized) {
        return CompiledCommand::matched(
            original,
            Action::Scroll { direction, amount },
            "scroll command matched locally",
        );
    }

    // Search commands.
    if let Some(query) = strip_prefix_original(
        original,
        &["search for ", "search ", "suche nach ", "suche ", "finde ", "grep ", "find "],
    ) {
        if query.is_empty() {
            return CompiledCommand::deferred(
                original,
                Action::Unknown { utterance: original.to_owned() },
                "search needs a query",
            );
        }
        return CompiledCommand::matched(
            original,
            Action::Search { query },
            "search command matched locally",
        );
    }

    // Open project/workspace/folder.
    if matches!(
        normalized.as_str(),
        "open project"
            | "open workspace"
            | "open folder"
            | "projekt öffnen"
            | "öffne projekt"
            | "workspace öffnen"
            | "öffne workspace"
            | "ordner öffnen"
            | "öffne ordner"
    ) {
        return CompiledCommand::matched(
            original,
            Action::OpenProject { path: None },
            "open-project command matched locally",
        );
    }
    if let Some(path) = strip_prefix_original(
        original,
        &[
            "open project ",
            "open workspace ",
            "open folder ",
            "öffne projekt ",
            "öffne workspace ",
            "öffne ordner ",
            "projekt öffnen ",
        ],
    )
    .filter(|path| !path.is_empty())
    {
        return CompiledCommand::matched(
            original,
            Action::OpenProject { path: Some(path) },
            "open-project path matched locally",
        );
    }

    CompiledCommand::deferred(
        original,
        Action::Unknown { utterance: original.to_owned() },
        "no deterministic fast-path rule; the model plans this request",
    )
}

fn normalize(text: &str) -> String {
    let trimmed = text.trim().trim_end_matches(['.', '!', '?', ';']).trim().to_lowercase();
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_mode_command(normalized: &str) -> Option<PilotMode> {
    let rest = normalized
        .strip_prefix("mode ")
        .or_else(|| normalized.strip_prefix("modus "))
        .or_else(|| normalized.strip_prefix("switch to "))
        .or_else(|| normalized.strip_prefix("switch mode to "))
        .or_else(|| normalized.strip_prefix("wechsle in "))
        .or_else(|| normalized.strip_prefix("wechsle zu "))
        .or_else(|| normalized.strip_prefix("modus wechseln zu "))?;
    PilotMode::parse(rest)
}

/// Finds a case-insensitive ASCII/Unicode prefix and returns the original
/// remainder trimmed, preserving its case.
fn strip_prefix_original(original: &str, prefixes: &[&str]) -> Option<String> {
    let lower = original.to_lowercase();
    for prefix in prefixes {
        if lower.starts_with(prefix) {
            let count = prefix.chars().count();
            let remainder: String = original.chars().skip(count).collect();
            return Some(remainder.trim().to_owned());
        }
    }
    None
}

fn first_number(normalized: &str) -> Option<u64> {
    normalized
        .split(|ch: char| !ch.is_ascii_digit())
        .find(|part| !part.is_empty())
        .and_then(|part| part.parse::<u64>().ok())
}

fn all_numbers(normalized: &str) -> Vec<u64> {
    normalized
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

fn parse_scroll(normalized: &str) -> Option<(ScrollDirection, Option<u32>)> {
    let (direction, rest) = if let Some(rest) = normalized
        .strip_prefix("scroll down")
        .or_else(|| normalized.strip_prefix("scroll runter"))
        .or_else(|| normalized.strip_prefix("runter scrollen"))
        .or_else(|| normalized.strip_prefix("nach unten scrollen"))
    {
        (ScrollDirection::Down, rest)
    } else if let Some(rest) = normalized
        .strip_prefix("scroll up")
        .or_else(|| normalized.strip_prefix("scroll hoch"))
        .or_else(|| normalized.strip_prefix("hoch scrollen"))
        .or_else(|| normalized.strip_prefix("nach oben scrollen"))
    {
        (ScrollDirection::Up, rest)
    } else if normalized == "runter" {
        return Some((ScrollDirection::Down, None));
    } else if normalized == "hoch" {
        return Some((ScrollDirection::Up, None));
    } else {
        return None;
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return Some((direction, None));
    }
    let amount = first_number(rest).and_then(|value| u32::try_from(value).ok());
    if amount.is_some()
        && (rest.contains("line")
            || rest.contains("zeile")
            || rest.chars().all(|ch| ch.is_ascii_digit() || ch.is_whitespace()))
    {
        Some((direction, amount))
    } else {
        Some((direction, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_clear_commands_compile_without_model() {
        let cases = [
            ("scroll down", Action::Scroll { direction: ScrollDirection::Down, amount: None }),
            (
                "Scroll down 3 lines",
                Action::Scroll { direction: ScrollDirection::Down, amount: Some(3) },
            ),
            ("scroll up", Action::Scroll { direction: ScrollDirection::Up, amount: None }),
            ("open project", Action::OpenProject { path: None }),
            ("click row 3", Action::ClickRow { row: 3 }),
            ("click 120, 340", Action::ClickPoint { x: 120, y: 340 }),
            ("stop", Action::Stop),
            ("explain this", Action::Explain { target: None }),
            ("status", Action::RunCheck { check: CheckKind::Status }),
            ("run tests", Action::RunCheck { check: CheckKind::Test }),
            ("format", Action::RunCheck { check: CheckKind::Format }),
            ("search foo bar", Action::Search { query: "foo bar".to_owned() }),
            ("undo", Action::Undo),
            ("repeat", Action::Repeat),
            ("what did you just do?", Action::QueryLast),
            ("mode guide", Action::SetMode { mode: PilotMode::Guide }),
        ];
        for (utterance, expected) in cases {
            let compiled = compile_fast_path(utterance);
            assert!(!compiled.requires_model, "{utterance}: {}", compiled.reason);
            assert_eq!(compiled.action, expected, "{utterance}");
            assert_eq!(compiled.confidence, 1.0);
        }
    }

    #[test]
    fn german_clear_commands_compile_without_model() {
        let cases = [
            ("Scroll runter", Action::Scroll { direction: ScrollDirection::Down, amount: None }),
            ("nach oben scrollen", Action::Scroll { direction: ScrollDirection::Up, amount: None }),
            ("Öffne Projekt", Action::OpenProject { path: None }),
            ("klick Zeile 7", Action::ClickRow { row: 7 }),
            ("klick 10,20", Action::ClickPoint { x: 10, y: 20 }),
            ("tippe Hallo Welt!", Action::TypeText { text: "Hallo Welt!".to_owned() }),
            ("erklär das", Action::Explain { target: None }),
            ("tests laufen lassen", Action::RunCheck { check: CheckKind::Test }),
            ("formatiere", Action::RunCheck { check: CheckKind::Format }),
            ("suche nach main", Action::Search { query: "main".to_owned() }),
            ("mach das rückgängig", Action::Undo),
            ("nochmal", Action::Repeat),
            ("was hast du gerade gemacht", Action::QueryLast),
            ("modus dry-run", Action::SetMode { mode: PilotMode::DryRun }),
            ("stopp", Action::Stop),
        ];
        for (utterance, expected) in cases {
            let compiled = compile_fast_path(utterance);
            assert!(!compiled.requires_model, "{utterance}: {}", compiled.reason);
            assert_eq!(compiled.action, expected, "{utterance}");
        }
    }

    #[test]
    fn typing_preserves_original_case_and_punctuation() {
        let compiled = compile_fast_path("  type Hello, World!  ");
        assert_eq!(compiled.action, Action::TypeText { text: "Hello, World!".to_owned() });
        let compiled = compile_fast_path("Tippe Hallo Welt");
        assert_eq!(compiled.action, Action::TypeText { text: "Hallo Welt".to_owned() });
    }

    #[test]
    fn unknown_and_ambiguous_requests_defer_to_the_model() {
        for utterance in ["draw me a diagram of TCP", "click the save button", "search", "type", ""]
        {
            let compiled = compile_fast_path(utterance);
            assert!(compiled.requires_model, "{utterance} must defer");
            assert_eq!(compiled.confidence, 0.0);
            assert!(matches!(compiled.action, Action::Unknown { .. }));
        }
    }

    #[test]
    fn open_project_path_keeps_user_spelling() {
        let compiled = compile_fast_path("open project MyApp");
        assert_eq!(compiled.action, Action::OpenProject { path: Some("MyApp".to_owned()) });
        let compiled = compile_fast_path("öffne Projekt Demo");
        assert_eq!(compiled.action, Action::OpenProject { path: Some("Demo".to_owned()) });
    }
}
