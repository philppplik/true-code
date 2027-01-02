//! Conservative local intent router (v2).
//!
//! One pure decision path for three questions:
//!
//! 1. Can the local fast path handle this utterance without a model?
//! 2. Should a model turn keep the tool schemas, or is this direct
//!    conversation that needs no project tools?
//! 3. If a model is needed, why did the router choose that?
//!
//! Every decision carries a stable reason code so the CLI, logs and later the
//! GUI can show *why* a turn did or did not get tools. The router is
//! deliberately conservative: an unclear prompt always keeps its tools. A
//! project turn never drops tools.
//!
//! The classification uses the same word lists as the original direct-
//! conversation gate, so the router is a superset with visible reasons rather
//! than a second, competing heuristic.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use tc_pilot::CompiledCommand;

use super::{
    CONVERSATION_GREETINGS, CREATIVE_PREFIXES, CREATIVE_WORDS, DEICTIC_WORDS, DIRECT_PREFIXES,
    PATH_CUES, PROJECT_CONTEXT_WORDS, PROJECT_MARKERS, has_code_cues, social_key,
    starts_with_phrase,
};

/// Which path handles a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RouteKind {
    /// A deterministic local fast-path action; no model call is needed.
    FastPath,
    /// Direct conversation: a model answers without project tool schemas.
    DirectConversation,
    /// Project work: the model gets the full tool schema set.
    ProjectTools,
}

impl RouteKind {
    /// Short label for tables and JSON.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FastPath => "fast-path",
            Self::DirectConversation => "direct-conversation",
            Self::ProjectTools => "project-tools",
        }
    }
}

/// Stable reason code attached to every router decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReasonCode {
    /// The fast-path grammar matched a clear local command.
    FastPathMatch,
    /// A fast-path command was recognised but its details were ambiguous.
    FastPathAmbiguous,
    /// A short greeting or social phrase.
    DirectGreeting,
    /// A creative writing request such as a poem.
    DirectCreative,
    /// A general-knowledge or translation request.
    DirectPrefix,
    /// The prompt is empty.
    EmptyPrompt,
    /// The prompt is too long for the direct-conversation shortcut.
    PromptTooLong,
    /// A project keyword was present.
    ProjectMarker,
    /// A path or file extension was present.
    ProjectPath,
    /// A word tied the prompt to the workspace or conversation.
    ProjectContext,
    /// Backticks, identifiers, paths or URLs were present.
    CodeCue,
    /// The conversation already contains tool activity.
    ToolHistory,
    /// Hook or thread context followed the prompt.
    PromptContext,
    /// No shortcut applied; tools stay enabled conservatively.
    DefaultProject,
}

impl ReasonCode {
    /// Stable machine-readable id.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::FastPathMatch => "fast-path-match",
            Self::FastPathAmbiguous => "fast-path-ambiguous",
            Self::DirectGreeting => "direct-greeting",
            Self::DirectCreative => "direct-creative",
            Self::DirectPrefix => "direct-prefix",
            Self::EmptyPrompt => "empty-prompt",
            Self::PromptTooLong => "prompt-too-long",
            Self::ProjectMarker => "project-marker",
            Self::ProjectPath => "project-path",
            Self::ProjectContext => "project-context",
            Self::CodeCue => "code-cue",
            Self::ToolHistory => "tool-history",
            Self::PromptContext => "prompt-context",
            Self::DefaultProject => "default-project",
        }
    }

    /// One-line explanation shown to people.
    #[must_use]
    pub const fn explanation(self) -> &'static str {
        match self {
            Self::FastPathMatch => "clear command matched the local fast-path grammar",
            Self::FastPathAmbiguous => "fast-path phrase needs a missing detail; the model decides",
            Self::DirectGreeting => "short social phrase; no project tools needed",
            Self::DirectCreative => "creative writing request; no project tools needed",
            Self::DirectPrefix => "general question or translation; no project tools needed",
            Self::EmptyPrompt => "nothing to route",
            Self::PromptTooLong => "prompt too long for the direct-conversation shortcut",
            Self::ProjectMarker => "project keyword present; tools stay enabled",
            Self::ProjectPath => "file or path mention; tools stay enabled",
            Self::ProjectContext => "workspace or conversation reference; tools stay enabled",
            Self::CodeCue => "code identifier, path or URL present; tools stay enabled",
            Self::ToolHistory => "conversation already has tool activity; tools stay enabled",
            Self::PromptContext => "hook or thread context present; tools stay enabled",
            Self::DefaultProject => "no shortcut rule matched; tools stay enabled conservatively",
        }
    }
}

/// Result of routing one prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteDecision {
    /// Which path handles the prompt.
    pub kind: RouteKind,
    /// Why this path was chosen.
    pub reason: ReasonCode,
    /// Whether a model turn keeps the tool schemas.
    pub tools: bool,
    /// Whether a model call is needed at all.
    pub needs_model: bool,
    /// The compiled fast-path command, when one matched.
    pub fast_path: Option<CompiledCommand>,
}

impl RouteDecision {
    /// Plain-text rendering for `truecode route` and `/context`.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "route    {}", self.kind.label());
        let _ = writeln!(out, "reason   {} — {}", self.reason.id(), self.reason.explanation());
        let tools = match (self.kind, self.tools) {
            (RouteKind::FastPath, _) => "not needed (local action)",
            (_, true) => "enabled",
            (_, false) => "omitted (direct conversation)",
        };
        let _ = writeln!(out, "tools    {tools}");
        let model = if self.needs_model { "needed" } else { "not needed (fast path)" };
        let _ = writeln!(out, "model    {model}");
        if let Some(command) = &self.fast_path {
            let _ = writeln!(out, "action   {} — {}", command.action.summary(), command.reason);
        }
        out
    }
}

/// One row of the regression corpus.
#[derive(Debug, Clone, Copy)]
pub struct CorpusCase {
    /// Prompt to route.
    pub prompt: &'static str,
    /// Expected route kind.
    pub kind: RouteKind,
    /// Expected reason code id.
    pub reason: &'static str,
    /// Expected tool gate.
    pub tools: bool,
}

/// Built-in regression corpus for the router.
///
/// The tests assert every row; `truecode route --corpus` prints the same table.
#[must_use]
pub const fn corpus() -> &'static [CorpusCase] {
    &[
        CorpusCase {
            prompt: "scroll down 3 lines",
            kind: RouteKind::FastPath,
            reason: "fast-path-match",
            tools: true,
        },
        CorpusCase {
            prompt: "open project",
            kind: RouteKind::FastPath,
            reason: "fast-path-match",
            tools: true,
        },
        CorpusCase {
            prompt: "stop",
            kind: RouteKind::FastPath,
            reason: "fast-path-match",
            tools: true,
        },
        CorpusCase {
            prompt: "klick Zeile 7",
            kind: RouteKind::FastPath,
            reason: "fast-path-match",
            tools: true,
        },
        CorpusCase {
            prompt: "hello",
            kind: RouteKind::DirectConversation,
            reason: "direct-greeting",
            tools: false,
        },
        CorpusCase {
            prompt: "Write a short poem about the sea.",
            kind: RouteKind::DirectConversation,
            reason: "direct-creative",
            tools: false,
        },
        CorpusCase {
            prompt: "what is a TCP handshake?",
            kind: RouteKind::DirectConversation,
            reason: "direct-prefix",
            tools: false,
        },
        CorpusCase {
            prompt: "fix the failing test in src/lib.rs",
            kind: RouteKind::ProjectTools,
            reason: "project-path",
            tools: true,
        },
        CorpusCase {
            prompt: "why does parse() fail?",
            kind: RouteKind::ProjectTools,
            reason: "code-cue",
            tools: true,
        },
        CorpusCase {
            prompt: "Can you check my code?",
            kind: RouteKind::ProjectTools,
            reason: "project-context",
            tools: true,
        },
        CorpusCase {
            prompt: "Danke, jetzt füge einen Knopf hinzu.",
            kind: RouteKind::ProjectTools,
            reason: "project-marker",
            tools: true,
        },
        CorpusCase {
            prompt: "click the save button",
            kind: RouteKind::ProjectTools,
            reason: "fast-path-ambiguous",
            tools: true,
        },
        CorpusCase {
            prompt: "",
            kind: RouteKind::ProjectTools,
            reason: "empty-prompt",
            tools: true,
        },
    ]
}

/// Matches a project marker, including simple German genitive forms
/// (`Projekts`, `Codes`) and English plurals (`projects`, `buttons`).
fn is_project_marker(word: &str) -> bool {
    if PROJECT_MARKERS.contains(&word) {
        return true;
    }
    ["es", "s"]
        .iter()
        .filter_map(|suffix| word.strip_suffix(suffix))
        .any(|base| base.len() >= 4 && PROJECT_MARKERS.contains(&base))
}

/// Why a prompt is direct conversation, or the reason it is not.
fn direct_classification(prompt: &str) -> Result<ReasonCode, ReasonCode> {
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    if lower.is_empty() {
        return Err(ReasonCode::EmptyPrompt);
    }
    if lower.chars().count() > 600 {
        return Err(ReasonCode::PromptTooLong);
    }
    let words: Vec<&str> = lower
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '-'))
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return Err(ReasonCode::DefaultProject);
    }
    // A concrete path wins over generic words such as `test` or `fix`, and a
    // workspace reference (`my code`, `unser Projekt`) wins over the bare
    // keyword (`code`, `Projekt`), so the reason code names the strongest cue.
    if PATH_CUES.iter().any(|cue| lower.contains(cue)) {
        return Err(ReasonCode::ProjectPath);
    }
    if words.iter().any(|word| PROJECT_CONTEXT_WORDS.contains(word)) {
        return Err(ReasonCode::ProjectContext);
    }
    // Explicit code shapes (`parse()`, backticks, `::`) win over generic
    // project words such as `fail` or `code`.
    if has_code_cues(trimmed, &lower) {
        return Err(ReasonCode::CodeCue);
    }
    if words.iter().any(|word| is_project_marker(word)) {
        return Err(ReasonCode::ProjectMarker);
    }
    if words.iter().any(|word| DEICTIC_WORDS.contains(word)) {
        return Err(ReasonCode::ProjectContext);
    }

    let social = social_key(&lower);
    if CONVERSATION_GREETINGS.contains(&social.as_str()) {
        return Ok(ReasonCode::DirectGreeting);
    }
    let creative_prefix = CREATIVE_PREFIXES.iter().any(|prefix| starts_with_phrase(&lower, prefix));
    let creative_word = words.iter().any(|word| CREATIVE_WORDS.contains(word));
    if creative_prefix && creative_word {
        return Ok(ReasonCode::DirectCreative);
    }
    if DIRECT_PREFIXES.iter().any(|prefix| starts_with_phrase(&lower, prefix)) {
        return Ok(ReasonCode::DirectPrefix);
    }
    Err(ReasonCode::DefaultProject)
}

/// Returns the reason when the prompt is direct conversation, and `None` when
/// it needs project tools.
#[must_use]
pub fn direct_reason(prompt: &str) -> Option<ReasonCode> {
    direct_classification(prompt).ok()
}

/// Classifies the project-specific reason a prompt keeps tools, if one applies.
fn project_reason(prompt: &str) -> ReasonCode {
    match direct_classification(prompt) {
        Ok(_) => ReasonCode::DefaultProject,
        Err(reason) => reason,
    }
}

/// Routes one prompt.
///
/// `has_tool_activity` and `has_prompt_context` mirror the conversation state
/// the agent knows: once tools were used or hook/thread context follows the
/// prompt, tools stay enabled for that turn.
#[must_use]
pub fn route(prompt: &str, has_tool_activity: bool, has_prompt_context: bool) -> RouteDecision {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return RouteDecision {
            kind: RouteKind::ProjectTools,
            reason: ReasonCode::EmptyPrompt,
            tools: true,
            needs_model: false,
            fast_path: None,
        };
    }

    let compiled = tc_pilot::compile_fast_path(trimmed);
    // Typing and search commands swallow arbitrary trailing words. A German
    // "Schreib mir …" or "Suche nach …" that has a project cue or matches a
    // direct-conversation rule is a model request, not a pilot keystroke.
    let swallows_text = matches!(
        compiled.action,
        tc_pilot::Action::TypeText { .. } | tc_pilot::Action::Search { .. }
    );
    let fast_path_blocked =
        swallows_text && !matches!(direct_classification(trimmed), Err(ReasonCode::DefaultProject));
    if !compiled.requires_model
        && !matches!(compiled.action, tc_pilot::Action::Unknown { .. })
        && !fast_path_blocked
    {
        return RouteDecision {
            kind: RouteKind::FastPath,
            reason: ReasonCode::FastPathMatch,
            // A local action needs no model. If a model turn happens anyway,
            // tools stay available so a project prompt never loses them.
            tools: true,
            needs_model: false,
            fast_path: Some(compiled),
        };
    }

    if has_tool_activity {
        return RouteDecision {
            kind: RouteKind::ProjectTools,
            reason: ReasonCode::ToolHistory,
            tools: true,
            needs_model: true,
            fast_path: None,
        };
    }
    if has_prompt_context {
        return RouteDecision {
            kind: RouteKind::ProjectTools,
            reason: ReasonCode::PromptContext,
            tools: true,
            needs_model: true,
            fast_path: None,
        };
    }

    match direct_classification(trimmed) {
        Ok(reason) => RouteDecision {
            kind: RouteKind::DirectConversation,
            reason,
            tools: false,
            needs_model: true,
            fast_path: None,
        },
        Err(reason) => {
            // A recognised fast-path family that is missing a detail (for
            // example `click the save button` without coordinates) is
            // ambiguous; strong path, workspace or code cues still win.
            let deferred_fast_path = compiled.requires_model
                && compiled.reason
                    != "no deterministic fast-path rule; the model plans this request";
            let strong_cue = matches!(
                reason,
                ReasonCode::ProjectPath | ReasonCode::ProjectContext | ReasonCode::CodeCue
            );
            let reason = if (deferred_fast_path && !strong_cue)
                || (reason == ReasonCode::DefaultProject
                    && compiled.reason
                        != "no deterministic fast-path rule; the model plans this request")
            {
                ReasonCode::FastPathAmbiguous
            } else {
                reason
            };
            RouteDecision {
                kind: RouteKind::ProjectTools,
                reason: if reason == ReasonCode::DefaultProject {
                    project_reason(trimmed)
                } else {
                    reason
                },
                tools: true,
                needs_model: true,
                fast_path: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_regression_corpus_matches_every_row() {
        for case in corpus() {
            let decision = route(case.prompt, false, false);
            assert_eq!(
                decision.kind,
                case.kind,
                "kind for `{}` (reason {})",
                case.prompt,
                decision.reason.id()
            );
            assert_eq!(decision.reason.id(), case.reason, "reason for `{}`", case.prompt);
            assert_eq!(decision.tools, case.tools, "tools for `{}`", case.prompt);
        }
    }

    #[test]
    fn project_turns_never_drop_tools() {
        for prompt in [
            "fix the failing test",
            "what does src/lib.rs do?",
            "Add a button to the window",
            "Can you check my code?",
            "Why does `parse()` fail?",
            "Schreib mir eine Zusammenfassung unseres Projekts.",
            "Danke, jetzt füge einen Knopf hinzu.",
        ] {
            let decision = route(prompt, false, false);
            assert_eq!(decision.kind, RouteKind::ProjectTools, "{prompt}");
            assert!(decision.tools, "{prompt} dropped tools");
        }
    }

    #[test]
    fn tool_history_and_prompt_context_keep_tools_even_for_direct_prompts() {
        let with_history = route("Write a short poem about the sea.", true, false);
        assert_eq!(with_history.kind, RouteKind::ProjectTools);
        assert_eq!(with_history.reason, ReasonCode::ToolHistory);
        assert!(with_history.tools);

        let with_context = route("hello", false, true);
        assert_eq!(with_context.kind, RouteKind::ProjectTools);
        assert_eq!(with_context.reason, ReasonCode::PromptContext);
        assert!(with_context.tools);
    }

    #[test]
    fn fast_path_matches_are_marked_for_local_execution() {
        let decision = route("scroll down", false, false);
        assert_eq!(decision.kind, RouteKind::FastPath);
        assert_eq!(decision.reason, ReasonCode::FastPathMatch);
        assert!(!decision.needs_model);
        assert_eq!(decision.fast_path.as_ref().expect("compiled").confidence, 1.0);
        assert!(decision.render().contains("fast-path-match"));
    }

    #[test]
    fn long_prompts_keep_tools() {
        let long = "please explain ".repeat(60);
        let decision = route(&long, false, false);
        assert_eq!(decision.kind, RouteKind::ProjectTools);
        assert_eq!(decision.reason, ReasonCode::PromptTooLong);
        assert!(decision.tools);
    }

    #[test]
    fn reason_ids_are_stable_and_non_empty() {
        for reason in [
            ReasonCode::FastPathMatch,
            ReasonCode::FastPathAmbiguous,
            ReasonCode::DirectGreeting,
            ReasonCode::DirectCreative,
            ReasonCode::DirectPrefix,
            ReasonCode::EmptyPrompt,
            ReasonCode::PromptTooLong,
            ReasonCode::ProjectMarker,
            ReasonCode::ProjectPath,
            ReasonCode::ProjectContext,
            ReasonCode::CodeCue,
            ReasonCode::ToolHistory,
            ReasonCode::PromptContext,
            ReasonCode::DefaultProject,
        ] {
            assert!(!reason.id().is_empty());
            assert!(!reason.explanation().is_empty());
        }
    }
}
