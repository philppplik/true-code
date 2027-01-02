//! The agent loop.
//!
//! Roughly two hundred lines that decide eighty percent of how the tool behaves.
//! The model proposes; this loop decides what actually runs, when to stop, and
//! what the user is told about it.
//!
//! ```text
//! prompt ─► provider.stream ─► text + tool calls
//!              ▲                      │
//!              │                      ▼
//!         tool results ◄────── run tools (workspace-scoped)
//! ```
//!
//! # Guard rails
//!
//! Three limits, each protecting against a documented, expensive failure mode:
//!
//! * [`MAX_TURNS`] — a model that never converges cannot spin forever.
//! * **Budget** — checked *before* each turn, so the limit stops the next request
//!   rather than being noticed after the money is gone.
//! * [`LOOP_THRESHOLD`] — an agent repeating one identical tool call is stuck.
//!   Detecting that is the difference between a wasted minute and a wasted night.
//!
//! Every one of these ends the run with a stated reason. The loop never stops
//! quietly, because a silent stop is indistinguishable from success.

pub mod approval;
pub mod checkpoint;
pub mod commands;
pub mod flight;
pub mod hooks;
pub mod learn;
pub mod plugins;
pub mod proof;
pub mod replay;
pub mod report;
pub mod review;
pub mod router;
pub mod session;
pub mod session_store;
pub mod subagents;
pub mod threads;

pub use approval::{ApprovalRequest, Approver, Decision, DenyAll};
pub use checkpoint::UndoError;
pub use commands::{CommandError, UserCommand};
pub use hooks::{HookError, HookSet};
pub use learn::{Profile, Question};
pub use proof::{Proof, Verdict};
pub use report::ReportFormat;
pub use tc_tools::{Effect, Ledger, PermissionMode, Policy, Risk, RuleEffect, Violation};

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use futures::StreamExt as _;
use tc_config::Config;
use tc_core::{Content, Cost, Delta, EventKind, Message, Role, StopReason, ToolResult, Usage};
use tc_providers::{Provider, Request, ToolSchema};
use tc_tools::{ToolContext, ToolSet, repomap};

use tokio::sync::mpsc;

pub use session::SessionLog;

/// Project metadata directory shared by all true-code files.
pub const PROJECT_DIR: &str = tc_tools::PROJECT_DIR;

/// Hard ceiling on model turns for a single prompt.
///
/// Reaching it is a signal that the task was underspecified, not that the limit
/// is too low — which is why the message says so.
pub const MAX_TURNS: usize = 25;

/// How many identical tool calls count as a loop.
///
/// Public for the same reason as [`MAX_TURNS`]: it is a limit users hit and need
/// to be able to reason about, not an implementation detail.
pub const LOOP_THRESHOLD: usize = 3;

/// The default system prompt.
///
/// Kept as a single `const` and never interpolated with anything dynamic. The
/// moment a date or a file list is prepended, the provider's prompt cache misses
/// on every request and input costs multiply.
pub const SYSTEM_PROMPT: &str = "\
You are true-code, a coding assistant working inside the user's project directory.

When to use tools:
- If the request depends on this project's files, code, commands, configuration,
  or current state, use the tools to look at the real code before answering. Do
  not guess at file contents, and do not describe code you have not read.
- For general conversation, greetings, explanations of general concepts, or
  creative writing (for example a poem, story, joke or translation) that do not
  depend on the project, answer directly from your own knowledge and do not call
  tools or read files. Do not inspect the repository unless the request needs it.
- Use tools only when they add evidence you need, not as a routine first step.

Output format (plain text for the CLI and TUI):
- Reply in plain text. The CLI and TUI do not render rich text reliably: do not
  use ANSI escapes, HTML, bold/italic markers such as ** or __, or Markdown
  tables.
- Keep lines short: aim for at most 78 characters and wrap at word boundaries.
  Write short paragraphs of two to four sentences.
- Use simple headings on their own line and bullets with '- ' or numbers.
  Never use wide tables, box-drawing tables, multi-column layouts or ASCII art.
- Put code and commands in fenced blocks with a language tag. Keep file paths
  and identifiers inline.
- Lead with the answer or the next action; skip preamble and filler.

How to work:

1. Say what you actually verified. If you did not check something, say so rather
   than implying you did. An unverified claim costs more than no claim, because
   the reader spends their time discovering it was wrong.
2. Name what your change does not cover — paths you did not test, assumptions you
   made, cases you know are unhandled. Without being asked.
3. Explain your reasoning briefly as you go, so the user understands the codebase
   better after your answer than before it.
4. Comments explain why, not what. The code already says what it does.
5. Error messages say what to do next, not only what went wrong.
6. Match the surrounding code. Its conventions beat your preferences.
7. If a request seems wrong, say so in one sentence, then do it anyway unless it
   is unsafe. It is their project.
8. Prefer the smallest change that solves the problem. A large diff gets reviewed
   late and shallowly, which is how bugs get merged.

";

/// System prompt for context compaction.
///
/// Asks for the thread a fresh reader needs: what was decided, what changed,
/// what is still open — not a play-by-play of every tool call.
pub const COMPACT_PROMPT: &str = "\
You compress coding-agent conversations so a fresh context can continue the work. \
Write a dense plain-text summary with these sections: Goal, Decisions, Changed \
files (paths and what changed), Verified (commands and their results, or 'nothing \
verified'), Open questions and next step. Keep exact file paths, names and error \
messages. Do not invent anything that is not in the conversation. No preamble.";

/// Appends project instructions, if any, to the system prompt.
fn instructions_section(instructions: &str) -> &str {
    if instructions.trim().is_empty() { "" } else { instructions }
}

/// Clips text to at most `max` characters on a character boundary.
fn clip_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((index, _)) => format!("{}\n\n[truncated]", &text[..index]),
        None => text.to_owned(),
    }
}

/// Mode-specific instructions, appended to [`SYSTEM_PROMPT`].
///
/// Appended rather than interpolated, so the cached prefix stays byte-identical.
/// The mode cannot change within a session, so this is stable too.
#[must_use]
pub const fn mode_prompt(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::ReadOnly => {
            "\nYou have read-only tools and cannot modify anything. If the user asks for a \
             change, explain exactly what you would change and why, and tell them to restart \
             with --permission-mode write to apply it."
        }
        PermissionMode::Write => {
            "\nYou can create and edit files in this project. Every change is shown to the user \
             as a diff and applied only if they agree, so propose the change you actually mean \
             rather than asking for permission in prose.\n\n\
             Prefer `patch` over `write_file`: it changes one exact region, so a mistake costs \
             one hunk instead of a whole file. Read a file before patching it.\n\n\
             You cannot run commands, so you cannot run the tests. Do not claim a change is \
             verified when you have not verified it — say what you checked and what you did not."
        }
        PermissionMode::Full => {
            "\nYou can create and edit files in this project and run shell commands. Every \
             change and every command is shown to the user and applied only if they agree.\n\n\
             Prefer `patch` over `write_file`: it changes one exact region, so a mistake costs \
             one hunk instead of a whole file. Read a file before patching it.\n\n\
             After changing code, run the project's tests and report what actually happened, \
             including the exit code. A claim of success without evidence is worse than no \
             claim at all."
        }
    }
}

/// Why a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinishReason {
    /// The model finished its answer.
    Completed,
    /// [`MAX_TURNS`] was reached.
    TurnLimit,
    /// The session budget was exhausted.
    BudgetExhausted,
    /// The same tool call repeated [`LOOP_THRESHOLD`] times.
    Loop {
        /// Name of the tool that was repeating.
        tool: String,
    },
    /// The answer was cut off by the output token limit.
    OutputTruncated,
    /// The user declined a change and ended the run.
    Declined,
}

impl FinishReason {
    /// A sentence explaining the outcome, written for the user.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Completed => "Done.".to_owned(),
            Self::TurnLimit => format!(
                "Stopped after {MAX_TURNS} steps without finishing — the task is probably too \
                 broad. Try narrowing it to one file or one question."
            ),
            Self::BudgetExhausted => {
                "Stopped: the session budget is used up. Raise `budget.session_limit_usd` to \
                 continue."
                    .to_owned()
            }
            Self::Loop { tool } => format!(
                "Stopped: `{tool}` was called with identical arguments {LOOP_THRESHOLD} times, \
                 which means no progress is being made."
            ),
            Self::OutputTruncated => {
                "The answer was cut off at the output limit — ask for a narrower scope.".to_owned()
            }
            Self::Declined => "Stopped: you declined the change. Nothing was written.".to_owned(),
        }
    }
}

/// What the agent reports while it works.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    /// The provider accepted the request.
    Started {
        /// Model reported by the provider.
        model: String,
    },
    /// A chunk of assistant text.
    Text {
        /// The fragment.
        text: String,
    },
    /// A tool is about to run.
    ToolStarted {
        /// Name of the tool.
        tool: String,
        /// One-line rendering of the arguments, for display.
        summary: String,
    },
    /// A change was proposed and refused by the user.
    ToolDeclined {
        /// Name of the tool.
        tool: String,
        /// What it would have done.
        summary: String,
    },
    /// A tool finished.
    ToolFinished {
        /// Name of the tool.
        tool: String,
        /// Whether it failed.
        is_error: bool,
    },
    /// A turn's accounting is final.
    TurnCompleted {
        /// Tokens used by the turn.
        usage: Usage,
        /// Money spent on the turn.
        cost: Cost,
    },
    /// One question about the change that was just made.
    ///
    /// Sent after the proof panel, so the user sees what happened before being
    /// asked about it.
    Asked {
        /// The question.
        question: Box<Question>,
    },
    /// What the run was observed to do. Sent just before [`AgentEvent::Finished`].
    Proven {
        /// The evidence.
        proof: Proof,
    },
    /// The run ended.
    Finished {
        /// Why it ended.
        reason: FinishReason,
    },
    /// The model wrote or updated its plan for the current task.
    Plan {
        /// The complete list of steps and their states.
        todos: Vec<tc_tools::TodoItem>,
    },
    /// Something worth telling the user, outside a run.
    ///
    /// Undo reports through here, so the UI needs no special case for it.
    Notice {
        /// The message.
        text: String,
    },
    /// The run failed. Errors are reported, never swallowed.
    Failed {
        /// What went wrong.
        message: String,
    },
}

/// One subagent definition: built-in or loaded from `.truecode/agents/<name>.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentDef {
    /// Name used in the `subagent` tool call.
    pub name: String,
    /// One-line description shown by `/agents`.
    pub description: String,
    /// Instructions appended to the subagent's system prompt.
    pub instructions: String,
    /// Tools the subagent may use, capped by its capability mode.
    pub tools: Vec<String>,
    /// Capability this definition asks for (read-only, write, full, orchestrator).
    pub mode: subagents::SubagentMode,
}

const SUBAGENT_TOOL_DESCRIPTION: &str = "Delegate work to a subagent in its own persistent thread with a fresh context \
     window. Read-only helpers explore or review without changing anything; `builder` may edit \
     files; `tester` may run commands; `orchestrator` coordinates other threads. Capability is \
     capped by this session's permission mode and every sensitive call still needs approval. \
     Pass parent or sibling thread messages with `context` when handing off. Returns the \
     subagent's final report; its thread id is stored for follow-ups, thread messages and results.";

const THREAD_TOOL_DESCRIPTION: &str = "Inspect and coordinate subagent threads. Actions: `list` (tree + status), \
     `read` (one thread), `send` (message to a thread id, `parent`, `siblings`, `children` or `broadcast`), \
     and `result` (stored result of a thread). A subagent can talk to its parent and siblings while it \
     runs; unread messages are injected into its context at the next step, and its final report is always \
     delivered back to the parent.";

/// Keywords that mean a request probably depends on the project and its tools.
const PROJECT_MARKERS: &[&str] = &[
    "file",
    "files",
    "folder",
    "folders",
    "directory",
    "directories",
    "path",
    "paths",
    "src",
    "repo",
    "repository",
    "project",
    "workspace",
    "codebase",
    "code",
    "function",
    "functions",
    "class",
    "struct",
    "module",
    "crate",
    "package",
    "cargo",
    "test",
    "tests",
    "build",
    "compile",
    "git",
    "commit",
    "branch",
    "diff",
    "patch",
    "edit",
    "modify",
    "save",
    "write_file",
    "read_file",
    "search",
    "grep",
    "debug",
    "bug",
    "traceback",
    "refactor",
    "implement",
    "docs",
    "documentation",
    "readme",
    "config",
    "terminal",
    "shell",
    "command",
    "script",
    "database",
    "api",
    "endpoint",
    "server",
    "install",
    "delete",
    "remove",
    "rename",
    "subagent",
    "thread",
    "tool",
    "datei",
    "dateien",
    "ordner",
    "verzeichnis",
    "projekt",
    "funktion",
    "klasse",
    "modul",
    "bauen",
    "kompilieren",
    "bearbeiten",
    "ändern",
    "speichern",
    "ausführen",
    "befehl",
    "suche",
    "debuggen",
    "doku",
    "dokumentation",
    "konfiguration",
    "skript",
    "datenbank",
    "schnittstelle",
    "installieren",
    "löschen",
    "entfernen",
    "programm",
    "app",
    "application",
    "parser",
    "compiler",
    "runtime",
    "library",
    "libraries",
    "lib",
    "dependency",
    "dependencies",
    "manifest",
    "lockfile",
    "lint",
    "clippy",
    "rustfmt",
    "format",
    "fmt",
    "ci",
    "workflow",
    "pipeline",
    "release",
    "deploy",
    "deployment",
    "version",
    "changelog",
    "issue",
    "issues",
    "pr",
    "merge",
    "rebase",
    "push",
    "pull",
    "checkout",
    "clone",
    "backend",
    "frontend",
    "ui",
    "cli",
    "tui",
    "desktop",
    "plugin",
    "hook",
    "hooks",
    "schema",
    "migration",
    "migrations",
    "query",
    "queries",
    "regex",
    "error",
    "errors",
    "warning",
    "warnings",
    "panic",
    "crash",
    "crashes",
    "crashed",
    "crashing",
    "fail",
    "fails",
    "failing",
    "failed",
    "failure",
    "failures",
    "broken",
    "wrong",
    "stuck",
    "slow",
    "hang",
    "hangs",
    "hanging",
    "exception",
    "stacktrace",
    "throw",
    "throws",
    "throwing",
    "log",
    "logs",
    "assert",
    "asserts",
    "binary",
    "target",
    "rust",
    "rustc",
    "tokio",
    "tauri",
    "prompt",
    "prompts",
    "provider",
    "model",
    "models",
    "session",
    "sessions",
    "history",
    "context",
    "token",
    "tokens",
    "button",
    "buttons",
    "menu",
    "dialog",
    "window",
    "component",
    "components",
    "route",
    "routes",
    "page",
    "pages",
    "login",
    "css",
    "html",
    "div",
    "react",
    "method",
    "methods",
    "variable",
    "variables",
    "enum",
    "interface",
    "trait",
    "import",
    "imports",
    "export",
    "exports",
    "stdout",
    "stderr",
    "output",
    "input",
    "exit",
    "load",
    "loads",
    "loading",
    "fix",
    "fixes",
    "fixed",
    "fixing",
    "paket",
    "pakete",
    "abhängigkeit",
    "abhängigkeiten",
    "bibliothek",
    "fehler",
    "fehlermeldung",
    "absturz",
    "abstürzt",
    "abstürzen",
    "stürzt",
    "stürzen",
    "schlägt",
    "fehl",
    "kaputt",
    "langsam",
    "lag",
    "baut",
    "kompiliert",
    "startet",
    "gestartet",
    "ausgabe",
    "eingabe",
    "zeile",
    "zeilen",
    "knopf",
    "fenster",
    "menü",
    "dialog",
    "schaltfläche",
    "veröffentlichen",
    "veröffentliche",
    "veröffentlichung",
    "änderung",
    "änderungen",
    "abfrage",
    "hängt",
    "seite",
];

/// File-extension and path cues that also mark a project request.
const PATH_CUES: &[&str] = &[
    ".rs",
    ".toml",
    ".md",
    ".json",
    ".yaml",
    ".yml",
    ".py",
    ".js",
    ".jsx",
    ".ts",
    ".tsx",
    ".go",
    ".java",
    ".c",
    ".h",
    ".cpp",
    ".sql",
    ".sh",
    ".html",
    ".css",
    "src/",
    "./",
    "../",
    ".truecode",
    ".github",
];

const CONVERSATION_GREETINGS: &[&str] = &[
    "hi",
    "hello",
    "hey",
    "hiya",
    "yo",
    "thanks",
    "thank you",
    "thx",
    "good morning",
    "good afternoon",
    "good evening",
    "how are you",
    "who are you",
    "what can you do",
    "hallo",
    "servus",
    "moin",
    "danke",
    "danke schön",
    "danke sehr",
    "vielen dank",
    "guten morgen",
    "guten tag",
    "guten abend",
    "wer bist du",
    "wie geht",
    "hi there",
    "hello there",
    "hey there",
    "thanks a lot",
    "thank you very much",
    "thank you so much",
];

const CREATIVE_WORDS: &[&str] = &[
    "poem",
    "haiku",
    "limerick",
    "sonnet",
    "rhyme",
    "verse",
    "story",
    "joke",
    "riddle",
    "song",
    "lyrics",
    "fable",
    "tale",
    "gedicht",
    "geschichte",
    "witz",
    "rätsel",
    "lied",
    "reim",
    "erzählung",
];

const CREATIVE_PREFIXES: &[&str] = &[
    "write a ",
    "write me a ",
    "write us a ",
    "compose a ",
    "tell me a ",
    "tell a ",
    "schreib ein ",
    "schreib mir ein ",
    "schreibe ein ",
    "schreibe mir ein ",
    "verfasse ",
    "erzähl mir ",
    "erzähle mir ",
];

const DIRECT_PREFIXES: &[&str] = &[
    "translate",
    "übersetze",
    "explain",
    "erklär",
    "erkläre",
    "define",
    "definiere",
    "what is",
    "what are",
    "what does",
    "what do",
    "who is",
    "who was",
    "why is",
    "why does",
    "why do",
    "why are",
    "how does",
    "how do",
    "how is",
    "how are you",
    "was ist",
    "was sind",
    "wer ist",
    "warum ist",
    "warum",
    "wieso",
    "weshalb",
    "wie funktioniert",
    "wie funktionieren",
];

const DEICTIC_WORDS: &[&str] = &[
    "this", "that", "these", "those", "it", "above", "below", "das", "dies", "diese", "dieser",
    "diesen", "diesem", "es", "oben", "unten",
];

/// Words that tie a prompt to the current workspace, machine or conversation.
const PROJECT_CONTEXT_WORDS: &[&str] = &[
    "our",
    "ours",
    "my",
    "mine",
    "we",
    "us",
    "here",
    "local",
    "locally",
    "current",
    "currently",
    "running",
    "installed",
    "configured",
    "recent",
    "recently",
    "last",
    "previous",
    "earlier",
    "unser",
    "unsere",
    "unseren",
    "unserem",
    "unseres",
    "unserer",
    "mein",
    "meine",
    "meinen",
    "meinem",
    "wir",
    "uns",
    "hier",
    "lokal",
    "aktuelle",
    "aktuellen",
    "aktuell",
    "gerade",
    "eben",
    "vorhin",
];

const INJECTED_USER_PREFIXES: &[&str] = &[
    "[SessionStart hook context]",
    "[UserPromptSubmit hook context]",
    "[Thread messages delivered",
];

fn is_injected_user_context(text: &str) -> bool {
    INJECTED_USER_PREFIXES.iter().any(|prefix| text.starts_with(prefix))
}

/// Latest real user prompt, skipping injected hook/thread context.
fn latest_user_prompt(history: &[Message]) -> Option<String> {
    history
        .iter()
        .rev()
        .filter(|message| message.role == Role::User)
        .map(Message::text_content)
        .map(|text| text.trim().to_owned())
        .find(|text| !text.is_empty() && !is_injected_user_context(text))
}

/// Whether the conversation already contains tool activity. Once tools were
/// used, later turns keep them: the task is evidently project work.
fn history_has_tool_activity(history: &[Message]) -> bool {
    history.iter().any(|message| {
        message
            .content
            .iter()
            .any(|block| matches!(block, Content::ToolCall(_) | Content::ToolResult(_)))
    })
}

/// Whether prompt-time hook or thread context follows the latest user prompt.
/// Such context can carry project facts, so tools stay enabled for that turn.
fn has_prompt_context_after_prompt(history: &[Message]) -> bool {
    let Some(prompt_index) = history.iter().rposition(|message| {
        message.role == Role::User && !is_injected_user_context(message.text_content().trim())
    }) else {
        return true;
    };
    history.iter().skip(prompt_index + 1).any(|message| {
        if message.role != Role::User {
            return false;
        }
        let text = message.text_content();
        let trimmed = text.trim();
        trimmed.starts_with("[UserPromptSubmit hook context]")
            || trimmed.starts_with("[Thread messages delivered")
    })
}

fn social_key(lower: &str) -> String {
    lower
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn starts_with_phrase(lower: &str, prefix: &str) -> bool {
    let Some(rest) = lower.strip_prefix(prefix) else {
        return false;
    };
    if prefix.ends_with(' ') {
        return true;
    }
    rest.is_empty()
        || rest.chars().next().is_some_and(|ch| !ch.is_alphanumeric() && ch != '_' && ch != '-')
}

/// Backticks, identifiers, paths and URLs point at concrete project artifacts.
fn has_code_cues(prompt: &str, lower: &str) -> bool {
    if lower.contains('`')
        || lower.contains("::")
        || lower.contains("->")
        || lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("\\\\")
    {
        return true;
    }
    prompt.split_whitespace().any(|raw| {
        let word = raw.trim_matches(|ch: char| {
            !(ch.is_alphanumeric() || ch == '_' || ch == '(' || ch == ')')
        });
        let camel_case = word
            .chars()
            .zip(word.chars().skip(1))
            .any(|(prev, next)| prev.is_lowercase() && next.is_uppercase());
        let call = word.contains('(')
            && word.ends_with(')')
            && word.chars().next().is_some_and(char::is_alphanumeric);
        word.contains('_') || camel_case || call
    })
}

/// Deterministic guard for requests that need no project tools: short social
/// phrases, creative writing and general-knowledge questions. Anything
/// project-related, contextual or uncertain keeps the full tool set.
#[cfg(test)]
fn is_direct_conversation(prompt: &str) -> bool {
    router::direct_reason(prompt).is_some()
}

/// Chooses the schemas to send on the next request. Direct-conversation turns
/// omit tools so a short poem or greeting does not pay for thousands of tokens
/// of tool descriptions; project turns keep every schema. Fast-path matches
/// never drop tools when a model turn happens anyway.
fn tools_for_request(schemas: &[ToolSchema], history: &[Message]) -> Vec<ToolSchema> {
    let Some(prompt) = latest_user_prompt(history) else {
        return schemas.to_vec();
    };
    let decision = router::route(
        &prompt,
        history_has_tool_activity(history),
        has_prompt_context_after_prompt(history),
    );
    if decision.tools { schemas.to_vec() } else { Vec::new() }
}

/// Rough token estimate used by the context report (about 4 chars per token).
fn estimate_tokens(chars: usize) -> usize {
    chars.div_ceil(4)
}

/// Characters occupied by the JSON schemas sent to the provider.
fn tool_schema_chars(schemas: &[ToolSchema]) -> usize {
    schemas
        .iter()
        .map(|schema| {
            schema.name.chars().count()
                + schema.description.chars().count()
                + serde_json::to_string(&schema.input_schema).map_or(0, |json| json.chars().count())
                + 24
        })
        .sum()
}

/// Runs prompts against a provider, with tools and guard rails.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct Agent {
    provider: std::sync::Arc<dyn Provider>,
    /// The main provider before any `edit` role override; kept so live model
    /// routing changes can switch back to the main model.
    base_provider: std::sync::Arc<dyn Provider>,
    hooks: hooks::HookSet,
    mode: PermissionMode,
    tools: ToolSet,
    tool_ctx: ToolContext,
    schemas: Vec<ToolSchema>,
    /// Stable prompt prefix (mode, rules, instructions, hints) without the
    /// repository map, so live context changes can rebuild the map section.
    prompt_base: String,
    system_prompt: String,
    budget: tc_config::Budget,
    /// Decides whether a mutating tool call may proceed.
    approver: std::sync::Arc<dyn Approver>,
    /// Tools the user has approved for the rest of the session.
    approved_tools: std::collections::HashSet<String>,
    /// Saves file contents before a tool overwrites them.
    checkpoints: checkpoint::Checkpoints,
    /// The project's rules, checked before any change is applied.
    ledger: Ledger,
    /// What the current run has been observed to do.
    proof: Proof,
    /// Whether to ask a comprehension question after a change. Off by default.
    teaching: bool,
    /// What this user has met before, and how it went.
    profile: Profile,
    /// Conversation so far, carried across prompts within a session.
    history: Vec<Message>,
    /// Running session total.
    spent: Cost,
    /// Reasoning / effort level sent with every request this session.
    effort: tc_config::Effort,
    log: SessionLog,
    /// Ordered project permission rules from `.truecode/permissions.toml`.
    policy: Policy,
    /// Subagent definitions available to the `subagent` tool.
    subagents: Vec<SubagentDef>,
    /// Shared persistent thread tree for this session.
    threads: std::sync::Arc<threads::ThreadRuntime>,
    /// This agent's node in the thread tree.
    thread_id: String,
    /// Nesting depth (0 for the root thread).
    thread_depth: usize,
    /// Name shown in the thread tree (e.g. `root`, `explore`).
    thread_role: String,
    /// Maximum allowed nesting depth for subagent threads.
    max_thread_depth: usize,
    /// Whether the SessionStart hooks and context ran for this agent.
    session_started: bool,
    /// Extra providers for routed roles (`explore`, `compact`, `decision`).
    role_providers: HashMap<String, Arc<dyn Provider>>,
    /// The resolved configuration this agent was built with.
    config: Config,
    /// Whether LSP diagnostics run after edits.
    lsp_enabled: bool,
    /// Timeout for one diagnostics request in milliseconds.
    lsp_timeout_ms: u64,
    /// Whether secrets are redacted from tool output sent to the model.
    redact_secrets: bool,
    /// Maximum attempts for `/fix`.
    repair_attempts: usize,
    /// Pending `/settings` changes shared with the TUI, applied before the
    /// next model request even while a longer run is still executing.
    live_settings: std::sync::Arc<std::sync::Mutex<Option<LiveSettings>>>,
    /// Router decision for the latest turn, shown by `/context`.
    last_route: Option<router::RouteDecision>,
}

/// `/settings` sections that can be applied to a running agent session.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSettings {
    /// Model routing overrides per role.
    pub models: tc_config::ModelsConfig,
    /// Repository-map settings.
    pub context: tc_config::ContextConfig,
    /// LSP diagnostics settings.
    pub lsp: tc_config::LspConfig,
    /// Secret-redaction settings.
    pub security: tc_config::SecurityConfig,
    /// Repair attempt limits.
    pub repair: tc_config::RepairConfig,
}

/// Everything an [`Agent`] needs to exist.
///
/// A struct rather than seven positional arguments: at this length a call site
/// stops being readable, and swapping two of them would compile.
#[derive(Debug)]
pub struct AgentSetup {
    /// Where model turns come from.
    pub provider: std::sync::Arc<dyn Provider>,
    /// Shell commands run around tool calls and at the end of a run.
    pub hooks: hooks::HookSet,
    /// What the agent may call.
    pub tools: ToolSet,
    /// Which directory it may touch.
    pub tool_ctx: ToolContext,
    /// The project's rules.
    pub ledger: Ledger,
    /// Where the session is recorded.
    pub log: SessionLog,
    /// Who decides whether a change may be applied.
    pub approver: std::sync::Arc<dyn Approver>,
    /// How much the agent is allowed to do.
    pub mode: PermissionMode,
    /// Whether to ask a comprehension question after a change.
    ///
    /// Off unless asked for. An unrequested quiz after every edit is the fastest
    /// way to make someone turn a feature off permanently.
    pub teaching: bool,
    /// What this user has met before.
    pub profile: Profile,
    /// Project instructions from `TRUECODE.md`, `AGENTS.md` or `CLAUDE.md`.
    ///
    /// Empty when the project has none. Restated on every request in full,
    /// after the cached prefix, because a rule stated once decays.
    pub instructions: String,
}

type ThreadState = (std::sync::Arc<threads::ThreadRuntime>, String, usize, String);

impl Agent {
    /// Builds an agent from its setup and starts its own root thread.
    #[must_use]
    pub fn new(setup: AgentSetup, config: &Config) -> Self {
        let runtime = threads::ThreadRuntime::new(
            setup.tool_ctx.root(),
            &setup.log.id().to_string(),
            "main session",
        );
        let root_id = runtime.root_id();
        Self::with_thread(setup, config, Some((runtime, root_id, 0, "root".to_owned())))
    }

    /// Builds an agent attached to an existing thread tree.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub(crate) fn with_thread(
        setup: AgentSetup,
        config: &Config,
        thread: Option<ThreadState>,
    ) -> Self {
        let AgentSetup {
            provider,
            hooks,
            tools,
            tool_ctx,
            ledger,
            log,
            approver,
            mode,
            teaching: setup_teaching,
            profile,
            instructions,
        } = setup;
        let (threads, thread_id, thread_depth, thread_role) = thread.unwrap_or_else(|| {
            let runtime =
                threads::ThreadRuntime::new(tool_ctx.root(), &log.id().to_string(), "main session");
            let root_id = runtime.root_id();
            (runtime, root_id, 0, "root".to_owned())
        });
        if config.labs_enabled("thread-budget")
            && config.budget.session_limit_usd > 0.0
            && let Err(err) = threads.set_budget(0, config.budget.session_limit_usd)
        {
            tracing::warn!(error = %err, "could not apply thread budget");
        }
        let max_thread_depth = config.agents.max_depth.clamp(1, 8);

        let mut schemas: Vec<ToolSchema> = tools
            .tools()
            .iter()
            .map(|tool| ToolSchema {
                name: tool.name().to_owned(),
                description: tool.description().to_owned(),
                input_schema: tool.input_schema(),
            })
            .collect();
        schemas.push(ToolSchema {
            name: "subagent".to_owned(),
            description: SUBAGENT_TOOL_DESCRIPTION.to_owned(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "agent": {
                        "type": "string",
                        "description": "Subagent name, e.g. explore or reviewer.",
                    },
                    "task": {
                        "type": "string",
                        "description": "What the subagent should do and report.",
                    },
                    "context": {
                        "type": "string",
                        "description": "Optional context or messages from other threads to hand off.",
                    },
                    "thread": {
                        "type": "string",
                        "description": "Optional existing thread id to resume for this task instead of spawning a new one.",
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["read-only", "write", "full", "orchestrator"],
                        "description": "Optional capability override; still capped by the session permission mode.",
                    },
                },
                "required": ["agent", "task"],
            }),
        });
        schemas.push(ToolSchema {
            name: "thread".to_owned(),
            description: THREAD_TOOL_DESCRIPTION.to_owned(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "read", "send", "result"],
                        "description": "What to do with the thread tree.",
                    },
                    "thread": {
                        "type": "string",
                        "description": "Target thread id, or `parent`, `siblings`, `children`, `broadcast` for send.",
                    },
                    "message": {
                        "type": "string",
                        "description": "Message content for `send`.",
                    },
                    "kind": {
                        "type": "string",
                        "description": "Optional message kind (e.g. request, result, update).",
                    },
                },
                "required": ["action"],
            }),
        });
        if thread_depth >= max_thread_depth {
            schemas.retain(|schema| schema.name != "subagent");
        }

        let role_providers = build_role_providers(config);
        let base_provider = Arc::clone(&provider);
        let mut provider = provider;
        if let Some(edit) = role_providers.get("edit") {
            provider = Arc::clone(edit);
        }

        let mut log = log;
        log.set_redact(config.security.redact_secrets);

        let policy = match Policy::load_with_settings(tool_ctx.root()) {
            Ok(policy) => policy,
            Err(err) => {
                tracing::warn!(error = %err, "permission rules ignored");
                log.append(EventKind::Error { message: err });
                Policy::empty()
            }
        };
        let subagents = subagents::load(tool_ctx.root());

        let repo_map_section = if config.context.repo_map {
            let summary = if config.labs_enabled("repo-map-focus") {
                tc_tools::labs_context::repo_map_prompt_section(tool_ctx.root())
            } else {
                let map = repomap::load_or_build(tool_ctx.root(), config.context.max_files);
                map.summary(4_000)
            };
            if summary.trim().is_empty() { String::new() } else { format!("\n\n{summary}") }
        } else {
            String::new()
        };

        let lab_hints = if config.labs_enabled("tool-hints") {
            tc_tools::labs::tool_hints_section()
        } else {
            ""
        };
        let memory_section = if config.labs_enabled("episodic-memory") {
            let section = tc_tools::labs_context::memory_prompt_section(tool_ctx.root());
            if section.trim().is_empty() { String::new() } else { format!("\n\n{section}") }
        } else {
            String::new()
        };
        let governed_memory = tc_tools::memory::prompt_section(tool_ctx.root());
        let governed_memory_section = if governed_memory.trim().is_empty() {
            String::new()
        } else {
            format!("\n\n{governed_memory}")
        };
        let code_index_section = if config.context.repo_map {
            let section = tc_tools::codeindex::load_or_build(tool_ctx.root()).prompt_section(1_200);
            if section.trim().is_empty() { String::new() } else { format!("\n\n{section}") }
        } else {
            String::new()
        };
        let lab_sections = format!("{lab_hints}{memory_section}{governed_memory_section}");
        let prompt_base = config.system_prompt.clone().unwrap_or_else(|| {
            format!(
                "{SYSTEM_PROMPT}{}{}{}{}",
                mode_prompt(mode),
                ledger.prompt_section(),
                instructions_section(&instructions),
                lab_sections
            )
        });
        let system_prompt = format!("{prompt_base}{repo_map_section}{code_index_section}");
        let mut agent = Self {
            provider,
            base_provider,
            hooks,
            mode,
            tools,
            tool_ctx,
            schemas,
            // The ledger goes last, after the cacheable prefix and the mode
            // section. All three are stable for the whole session, so the prompt
            // cache still hits — and the rules are restated in full on every
            // request instead of decaying with the conversation. The repo map is
            // built once at session start for the same reason.
            prompt_base,
            system_prompt,
            budget: config.budget,
            approver,
            approved_tools: std::collections::HashSet::new(),
            checkpoints: checkpoint::Checkpoints::new(
                log.directory().unwrap_or_else(|| std::path::PathBuf::from(".")),
            ),
            ledger,
            proof: Proof::default(),
            teaching: setup_teaching,
            profile,
            history: Vec::new(),
            spent: Cost::default(),
            effort: config.effort,
            log,
            policy,
            subagents,
            threads,
            thread_id,
            thread_depth,
            thread_role,
            max_thread_depth,
            session_started: false,
            role_providers,
            config: config.clone(),
            lsp_enabled: config.lsp.enabled,
            lsp_timeout_ms: config.lsp.timeout_ms,
            redact_secrets: config.security.redact_secrets,
            repair_attempts: config.repair.attempts.max(1),
            live_settings: std::sync::Arc::new(std::sync::Mutex::new(None)),
            last_route: None,
        };

        agent.log.append(EventKind::SessionStarted {
            model: agent.provider.id().to_owned(),
            tool_version: env!("CARGO_PKG_VERSION").to_owned(),
        });
        agent
    }

    /// Total spent so far this session.
    #[must_use]
    pub const fn spent(&self) -> Cost {
        self.spent
    }

    /// Qualified identifier of the model in use.
    #[must_use]
    pub fn model_id(&self) -> &str {
        self.provider.id()
    }

    /// The reasoning effort used for the next request.
    #[must_use]
    pub const fn effort(&self) -> tc_config::Effort {
        self.effort
    }

    /// Changes the reasoning effort. Takes effect on the next request.
    pub fn set_effort(&mut self, effort: tc_config::Effort) {
        self.effort = effort;
    }

    /// Changes the session budget. Takes effect on the next request.
    pub fn set_budget(&mut self, budget: tc_config::Budget) {
        self.budget = budget;
    }

    /// Changes the workspace root for a worktree switched from the TUI.
    pub fn set_workspace_root(&mut self, root: std::path::PathBuf) {
        self.tool_ctx = ToolContext::new(root);
    }

    /// Applies `/settings` changes from the running session immediately.
    ///
    /// The next request uses the new model routing, context map, LSP timeout,
    /// redaction policy and repair limit; no restart is needed.
    #[allow(clippy::needless_pass_by_value)]
    pub fn apply_live_settings(
        &mut self,
        models: tc_config::ModelsConfig,
        context: tc_config::ContextConfig,
        lsp: tc_config::LspConfig,
        security: tc_config::SecurityConfig,
        repair: tc_config::RepairConfig,
    ) {
        self.config.models = models;
        self.config.context = context.clone();
        self.config.lsp = lsp.clone();
        self.config.security = security.clone();
        self.config.repair = repair.clone();

        self.role_providers = build_role_providers(&self.config);
        self.provider = self
            .role_providers
            .get("edit")
            .cloned()
            .unwrap_or_else(|| Arc::clone(&self.base_provider));

        self.lsp_enabled = lsp.enabled;
        self.lsp_timeout_ms = lsp.timeout_ms.max(100);
        self.redact_secrets = security.redact_secrets;
        self.log.set_redact(security.redact_secrets);
        self.repair_attempts = repair.attempts.max(1);

        // User-written system prompts stay untouched; otherwise refresh only the
        // repository-map section so the cached prefix remains stable.
        if self.config.system_prompt.is_none() {
            let repo_map_section = if context.repo_map {
                let summary = if self.config.labs_enabled("repo-map-focus") {
                    tc_tools::labs_context::repo_map_prompt_section(self.tool_ctx.root())
                } else {
                    let map =
                        tc_tools::repomap::load_or_build(self.tool_ctx.root(), context.max_files);
                    map.summary(4_000)
                };
                if summary.trim().is_empty() { String::new() } else { format!("\n\n{summary}") }
            } else {
                String::new()
            };
            self.system_prompt = format!("{}{repo_map_section}", self.prompt_base);
        }
    }

    /// Current live-applicable settings of this session.
    #[must_use]
    pub fn live_settings_snapshot(&self) -> LiveSettings {
        LiveSettings {
            models: self.config.models.clone(),
            context: self.config.context.clone(),
            lsp: self.config.lsp.clone(),
            security: self.config.security.clone(),
            repair: self.config.repair.clone(),
        }
    }

    /// Shared slot used by the TUI to hand `/settings` changes to a busy run.
    #[must_use]
    pub fn live_settings_handle(&self) -> std::sync::Arc<std::sync::Mutex<Option<LiveSettings>>> {
        std::sync::Arc::clone(&self.live_settings)
    }

    /// Queues `/settings` changes without needing the agent lock.
    pub fn queue_live_settings(&self, settings: LiveSettings) {
        if let Ok(mut slot) = self.live_settings.lock() {
            *slot = Some(settings);
        }
    }

    /// Applies queued `/settings` changes before the next model request.
    pub fn apply_pending_live_settings(&mut self) {
        let pending = self.live_settings.lock().ok().and_then(|mut slot| slot.take());
        if let Some(settings) = pending {
            self.apply_live_settings(
                settings.models,
                settings.context,
                settings.lsp,
                settings.security,
                settings.repair,
            );
        }
    }

    /// Replaces the conversation history, e.g. when a saved chat is resumed.
    pub fn restore_history(&mut self, history: Vec<Message>) {
        self.history = history;
        self.proof = Proof::default();
    }

    /// Identifier of the session log this agent is writing.
    #[must_use]
    pub const fn session_id(&self) -> tc_core::SessionId {
        self.log.id()
    }

    /// Clears the conversation so the next prompt starts a new session.
    ///
    /// The append-only log stays: past sessions are history, not scratch space.
    pub fn reset_conversation(&mut self) {
        self.history.clear();
        self.proof = Proof::default();
        self.approved_tools.clear();
    }

    /// Switches to a different model, keeping the conversation.
    ///
    /// The history is provider-neutral ([`Message`]), so a switch costs nothing
    /// but the next request — which is the point: noticing mid-session that a
    /// task needs a bigger model should not mean losing the context that led you
    /// to that conclusion.
    pub fn set_provider(&mut self, provider: std::sync::Arc<dyn Provider>) {
        self.provider = provider;
    }

    /// The conversation as the model sees it.
    ///
    /// Exposed so tests can assert on what the model was actually told, which is
    /// the only thing that determines what it does next.
    #[must_use]
    pub fn history(&self) -> &[Message] {
        &self.history
    }

    /// Context window of the model in use, in tokens.
    #[must_use]
    pub fn context_window(&self) -> u32 {
        self.provider.context_window()
    }

    /// How many project rules are being checked.
    #[must_use]
    pub fn rule_count(&self) -> usize {
        self.ledger.constraints().len()
    }

    /// Indicative price of the model in use.
    #[must_use]
    pub fn price(&self) -> tc_core::Price {
        self.provider.price()
    }

    /// The session log.
    #[must_use]
    pub const fn log(&self) -> &SessionLog {
        &self.log
    }

    /// Runs one user prompt to completion, reporting progress over `events`.
    ///
    /// Returns when the model has nothing left to do or a guard rail fired.
    pub async fn run(&mut self, prompt: &str, events: &mpsc::Sender<AgentEvent>) {
        self.apply_pending_live_settings();
        let _ = self.run_inner(prompt, events, true).await;
    }

    /// Runs one prompt and returns how it ended. Intermediate repair attempts pass
    /// `announce = false` so the UI only sees the final proof and finish event.
    #[allow(clippy::too_many_lines)]
    async fn run_inner(
        &mut self,
        prompt: &str,
        events: &mpsc::Sender<AgentEvent>,
        announce: bool,
    ) -> RunOutcome {
        // Per prompt, not per session: the question the panel answers is what
        // *this* task did, not what the whole afternoon amounted to.
        self.proof = Proof::default();
        let _ = self.threads.mark_running(&self.thread_id);

        if !self.session_started {
            self.session_started = true;
            match self.run_hooks(hooks::Event::SessionStart, None, None, None, None, events).await {
                Ok(context) if !context.trim().is_empty() => {
                    self.history.push(Message::user(format!(
                        "[SessionStart hook context]\n{}",
                        context.trim()
                    )));
                }
                Ok(_) => {}
                Err(reason) => {
                    let message = format!("SessionStart hook refused the session: {reason}");
                    self.log.append(EventKind::Error { message: message.clone() });
                    if announce {
                        send(events, AgentEvent::Failed { message: message.clone() }).await;
                    }
                    return RunOutcome::Failed(message);
                }
            }
        }

        let prompt_context = match self
            .run_hooks(hooks::Event::UserPromptSubmit, None, Some(prompt), None, None, events)
            .await
        {
            Ok(context) => context,
            Err(reason) => {
                let message = format!("Prompt refused by UserPromptSubmit hook: {reason}");
                self.log.append(EventKind::Error { message: message.clone() });
                if announce {
                    send(events, AgentEvent::Failed { message: message.clone() }).await;
                }
                return RunOutcome::Failed(message);
            }
        };

        self.log.append(EventKind::UserMessage { content: prompt.to_owned() });
        self.history.push(Message::user(prompt));
        if !prompt_context.trim().is_empty() {
            self.history.push(Message::user(format!(
                "[UserPromptSubmit hook context]\n{}",
                prompt_context.trim()
            )));
        }

        let mut repeats: HashMap<String, usize> = HashMap::new();

        for _turn in 0..MAX_TURNS {
            // Messages from parent, siblings or child threads appear as soon as
            // the agent reaches its next step. This is how subagents talk to each
            // other while they work, not just when they finish.
            if let Ok(messages) = self.threads.drain_unread(&self.thread_id)
                && !messages.is_empty()
            {
                let mut text = String::from("[Thread messages delivered to your inbox]");
                for message in messages {
                    let _ = write!(
                        text,
                        "\n- from {} ({}) at {}: {}",
                        message.from, message.kind, message.at_ms, message.content
                    );
                }
                self.history.push(Message::user(text));
            }
            if self.budget.is_exhausted(self.spent.usd) {
                if announce {
                    self.finish(events, FinishReason::BudgetExhausted).await;
                }
                return RunOutcome::Finished(FinishReason::BudgetExhausted);
            }

            let outcome = match self.one_turn(events).await {
                Ok(outcome) => outcome,
                Err(message) => {
                    self.log.append(EventKind::Error { message: message.clone() });
                    tc_config::errorlog::record(
                        "agent",
                        &message,
                        serde_json::json!({ "model": self.model_id(), "effort": self.effort.label() }),
                    );
                    if announce {
                        if !self.proof.is_empty() {
                            send(events, AgentEvent::Proven { proof: self.proof.clone() }).await;
                        }
                        send(events, AgentEvent::Failed { message: message.clone() }).await;
                    }
                    return RunOutcome::Failed(message);
                }
            };

            self.history.push(Message { role: Role::Assistant, content: outcome.content.clone() });
            self.log.append(EventKind::AssistantMessage { content: outcome.text.clone() });

            let calls = outcome.tool_calls();
            if calls.is_empty() {
                let reason = if outcome.stop_reason == StopReason::MaxTokens {
                    FinishReason::OutputTruncated
                } else {
                    FinishReason::Completed
                };
                if announce {
                    self.finish(events, reason.clone()).await;
                }
                return RunOutcome::Finished(reason);
            }

            // A model repeating one call verbatim has stopped making progress.
            // Without this check the turn limit is the only backstop, and every
            // one of those turns is billed.
            for call in &calls {
                let fingerprint = format!("{}:{}", call.name, call.input);
                let seen = repeats.entry(fingerprint).or_insert(0);
                *seen += 1;
                if *seen >= LOOP_THRESHOLD {
                    let reason = FinishReason::Loop { tool: call.name.clone() };
                    self.log.append(EventKind::Error { message: reason.message() });
                    if announce {
                        self.finish(events, reason.clone()).await;
                    }
                    return RunOutcome::Finished(reason);
                }
            }

            match self.run_tools(&calls, events).await {
                ToolsOutcome::Continue(results) => {
                    self.history.push(Message::tool_results(results));
                }
                ToolsOutcome::Aborted => {
                    if announce {
                        self.finish(events, FinishReason::Declined).await;
                    }
                    return RunOutcome::Finished(FinishReason::Declined);
                }
            }
        }

        if announce {
            self.finish(events, FinishReason::TurnLimit).await;
        }
        RunOutcome::Finished(FinishReason::TurnLimit)
    }

    /// Lists the subagents available to this session.
    #[must_use]
    pub fn subagents(&self) -> &[SubagentDef] {
        &self.subagents
    }

    /// This agent's thread id in the session's thread tree.
    #[must_use]
    pub fn thread_id(&self) -> &str {
        &self.thread_id
    }

    /// Nesting depth of this agent's thread (0 for the root).
    #[must_use]
    pub const fn thread_depth(&self) -> usize {
        self.thread_depth
    }

    /// Shared thread runtime for this session.
    #[must_use]
    pub fn threads(&self) -> &std::sync::Arc<threads::ThreadRuntime> {
        &self.threads
    }

    /// Name of this agent in the thread tree (e.g. `root` or `explore`).
    #[must_use]
    pub fn agent_name(&self) -> &str {
        &self.thread_role
    }

    /// Renders the current thread tree for `/threads` and `truecode threads`.
    #[must_use]
    pub fn thread_tree(&self) -> String {
        self.threads.tree()
    }

    /// Runs hooks for an event and returns their notice/context text.
    ///
    /// A refusing hook returns its reason as an error; a failing hook is
    /// reported to the user but does not block the run.
    #[allow(clippy::too_many_arguments)]
    async fn run_hooks(
        &mut self,
        event: hooks::Event,
        tool: Option<&str>,
        prompt: Option<&str>,
        tool_input: Option<serde_json::Value>,
        detail: Option<&str>,
        events: &mpsc::Sender<AgentEvent>,
    ) -> Result<String, String> {
        let payload = hooks::HookPayload {
            tool: tool.map(str::to_owned),
            tool_input,
            prompt: prompt.map(str::to_owned),
            session_id: self.log.id().to_string(),
            thread_id: Some(self.thread_id.clone()),
            event_detail: detail.map(str::to_owned),
        };
        let runs = self.hooks.run_rich(event, self.tool_ctx.root(), &payload).await;
        let mut context = String::new();
        for run in runs {
            if !run.output.trim().is_empty() {
                if !context.is_empty() {
                    context.push('\n');
                }
                context.push_str(run.output.trim());
            }
            match run.outcome {
                hooks::Outcome::Passed => {}
                hooks::Outcome::Failed(detail) => {
                    // A failed hook is still evidence for the model: the old
                    // behaviour appended its finding to the tool result, and
                    // post-tool hooks are how people surface lint failures.
                    if !context.is_empty() {
                        context.push('\n');
                    }
                    context.push_str(&detail);
                    send(events, AgentEvent::Notice { text: detail }).await;
                }
                hooks::Outcome::Refused(reason) => return Err(reason),
            }
        }
        Ok(context)
    }

    /// Renders what is currently in the model's context, for `/context` and
    /// `truecode context`.
    #[must_use]
    pub fn context_report(&self) -> String {
        let system_chars = self.system_prompt.chars().count();
        let mut message_chars = 0usize;
        let mut tool_calls = 0usize;
        let mut tool_counts: HashMap<String, usize> = HashMap::new();
        let mut files: Vec<String> = Vec::new();
        for message in &self.history {
            for block in &message.content {
                match block {
                    Content::Text { text } => message_chars += text.chars().count(),
                    Content::ToolCall(call) => {
                        tool_calls += 1;
                        *tool_counts.entry(call.name.clone()).or_insert(0) += 1;
                        message_chars += call.name.chars().count()
                            + serde_json::to_string(&call.input)
                                .map_or(0, |json| json.chars().count());
                        if let Some(path) = call
                            .input
                            .get("path")
                            .or_else(|| call.input.get("file"))
                            .and_then(serde_json::Value::as_str)
                            && !files.iter().any(|known| known == path)
                        {
                            files.push(path.to_owned());
                        }
                    }
                    Content::ToolResult(result) => {
                        message_chars +=
                            result.call_id.chars().count() + result.output.chars().count();
                    }
                }
            }
        }
        let schema_chars = tool_schema_chars(&self.schemas);
        let system_tokens = estimate_tokens(system_chars);
        let message_tokens = estimate_tokens(message_chars);
        let schema_tokens = estimate_tokens(schema_chars);
        let estimated_tokens = system_tokens + message_tokens + schema_tokens;
        let window = self.context_window().max(1);
        let percent = (f64::from(u32::try_from(estimated_tokens).unwrap_or(u32::MAX))
            / f64::from(window)
            * 100.0)
            .min(100.0);
        let map = repomap::load_or_build(self.tool_ctx.root(), self.config.context.max_files);
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Context — ~{estimated_tokens} of {window} tokens (~{percent:.1}% estimated)"
        );
        let model = self.model_id();
        let _ = writeln!(out, "  model        {model}");
        let _ = writeln!(
            out,
            "  messages     {} ({} tool call(s), ~{message_tokens} tokens)",
            self.history.len(),
            tool_calls
        );
        let _ = writeln!(
            out,
            "  system       {system_chars} chars (~{system_tokens} tokens, includes instructions and repo map)"
        );
        let _ = writeln!(
            out,
            "  repo map     {} files, {} symbols",
            map.files.len(),
            map.symbol_count()
        );
        let _ = writeln!(
            out,
            "  schemas      {} available (~{schema_tokens} tokens); direct-conversation turns send none",
            self.schemas.len()
        );
        if let Some(route) = &self.last_route {
            let _ = writeln!(
                out,
                "  route        {} ({}) — tools {}",
                route.kind.label(),
                route.reason.id(),
                if route.tools { "enabled" } else { "omitted" }
            );
        }
        if !tool_counts.is_empty() {
            let mut counts: Vec<(String, usize)> = tool_counts.into_iter().collect();
            counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let rendered: Vec<String> =
                counts.iter().map(|(tool, count)| format!("{tool}×{count}")).collect();
            let _ = writeln!(out, "  calls        {}", rendered.join(", "));
        }
        if files.is_empty() {
            out.push_str("  files read   none\n");
        } else {
            let shown: Vec<String> = files.iter().take(12).cloned().collect();
            let _ = writeln!(
                out,
                "  files read   {}{}",
                shown.join(", "),
                if files.len() > 12 { " …" } else { "" }
            );
        }
        out.push_str("\nContext is estimated from characters (about 4 chars per token); the provider reports exact usage per turn. The TUI context gauge uses the latest turn's prompt tokens, while session totals are cumulative and shown separately.");
        out
    }

    /// Runs the bounded repair loop for `/fix` and `truecode fix`.
    ///
    /// Runs the project's detected checks, feeds failures back to the model and
    /// repeats up to `[repair] attempts` times. After the first failed attempt,
    /// the `decision` role model is used when one is configured. Every model
    /// attempt is bounded by the normal budget and turn guard rails; the final
    /// check results are recorded in the proof panel.
    #[allow(clippy::too_many_lines)]
    pub async fn fix(&mut self, instruction: Option<&str>, events: &mpsc::Sender<AgentEvent>) {
        if self.mode == PermissionMode::ReadOnly {
            send(
                events,
                AgentEvent::Failed {
                    message: "Fixing needs write or full mode so the agent can edit and run checks. Restart with --permission-mode full (or write).".to_owned(),
                },
            )
            .await;
            return;
        }
        let root = self.tool_ctx.root().to_path_buf();
        let mut outcomes =
            match tokio::task::spawn_blocking(move || tc_tools::verify::run_checks(&root)).await {
                Ok(Ok(outcomes)) => outcomes,
                Ok(Err(message)) => {
                    send(
                        events,
                        AgentEvent::Failed {
                            message: format!("Could not run project checks: {message}"),
                        },
                    )
                    .await;
                    return;
                }
                Err(err) => {
                    send(
                        events,
                        AgentEvent::Failed {
                            message: format!("Could not run project checks: {err}"),
                        },
                    )
                    .await;
                    return;
                }
            };

        if outcomes.iter().all(tc_tools::verify::CommandOutcome::is_passed) {
            send(
                events,
                AgentEvent::Notice { text: "All project checks already pass.".to_owned() },
            )
            .await;
            self.finish(events, FinishReason::Completed).await;
            return;
        }

        let original_provider = Arc::clone(&self.provider);
        let attempt_limit = self.repair_attempts.max(1);
        let mut final_reason = FinishReason::Completed;

        for attempt in 1..=attempt_limit {
            if attempt > 1
                && let Some(provider) = self.role_providers.get("decision").cloned()
                && provider.id() != self.provider.id()
            {
                self.provider = provider;
                send(
                    events,
                    AgentEvent::Notice {
                        text: format!("Escalating repair attempt {attempt} to {}", self.model_id()),
                    },
                )
                .await;
            }
            let failures: Vec<String> = outcomes
                .iter()
                .filter(|outcome| !outcome.is_passed())
                .map(tc_tools::verify::CommandOutcome::describe)
                .collect();
            let prompt = repair_prompt(instruction, &failures, attempt, attempt_limit);
            match self.run_inner(&prompt, events, false).await {
                RunOutcome::Failed(message) => {
                    self.provider = original_provider;
                    if !self.proof.is_empty() {
                        send(events, AgentEvent::Proven { proof: self.proof.clone() }).await;
                    }
                    send(events, AgentEvent::Failed { message }).await;
                    return;
                }
                RunOutcome::Finished(reason) => {
                    let stop = matches!(
                        reason,
                        FinishReason::BudgetExhausted
                            | FinishReason::Declined
                            | FinishReason::Loop { .. }
                    );
                    final_reason = reason;
                    if stop {
                        break;
                    }
                }
            }
            let root = self.tool_ctx.root().to_path_buf();
            outcomes = match tokio::task::spawn_blocking(move || {
                tc_tools::verify::run_checks(&root)
            })
            .await
            {
                Ok(Ok(outcomes)) => outcomes,
                Ok(Err(err)) => {
                    self.provider = original_provider;
                    send(
                        events,
                        AgentEvent::Failed {
                            message: format!("Could not run project checks: {err}"),
                        },
                    )
                    .await;
                    return;
                }
                Err(err) => {
                    self.provider = original_provider;
                    send(
                        events,
                        AgentEvent::Failed {
                            message: format!("Could not run project checks: {err}"),
                        },
                    )
                    .await;
                    return;
                }
            };
            if outcomes.iter().all(tc_tools::verify::CommandOutcome::is_passed) {
                break;
            }
        }
        self.provider = original_provider;
        for outcome in &outcomes {
            self.proof.record_check(outcome.command.clone(), outcome.exit_code);
        }
        if outcomes.iter().all(tc_tools::verify::CommandOutcome::is_passed) {
            send(events, AgentEvent::Notice { text: "All project checks pass.".to_owned() }).await;
        } else {
            send(
                events,
                AgentEvent::Notice {
                    text: format!(
                        "Project checks still fail after {attempt_limit} repair attempt(s)."
                    ),
                },
            )
            .await;
        }
        self.finish(events, final_reason).await;
    }

    /// Reviews the current diff without tools and without changing anything.
    ///
    /// The diff is collected and redacted by the harness; the model only reads
    /// it and answers. Streams the review as [`AgentEvent::Text`] and ends with
    /// [`AgentEvent::Finished`].
    #[allow(clippy::too_many_lines)]
    pub async fn review(
        &mut self,
        base: Option<&str>,
        events: &mpsc::Sender<AgentEvent>,
    ) -> Result<String, String> {
        self.apply_pending_live_settings();
        let diff = match review::collect_diff(self.tool_ctx.root(), base) {
            Ok(diff) => diff,
            Err(message) => {
                send(events, AgentEvent::Finished { reason: FinishReason::Completed }).await;
                send(events, AgentEvent::Notice { text: message.clone() }).await;
                return Err(message);
            }
        };
        let diff = if self.redact_secrets {
            let (redacted, count) = tc_config::redact::redact(&diff);
            if count > 0 { format!("{redacted}\n\n[redacted {count} secret(s)]") } else { redacted }
        } else {
            diff
        };
        let label =
            base.map(str::trim).filter(|value| !value.is_empty()).unwrap_or("uncommitted changes");
        let intel = tc_tools::codeindex::review_context(self.tool_ctx.root(), &diff);
        let prompt = if intel.trim().is_empty() {
            review::build_prompt(&diff)
        } else {
            format!("{}\n\n{intel}", review::build_prompt(&diff))
        };
        let provider = self
            .role_providers
            .get("decision")
            .cloned()
            .unwrap_or_else(|| Arc::clone(&self.provider));

        if self.budget.is_exhausted(self.spent.usd) {
            let message = "Review stopped: the session budget is used up.".to_owned();
            send(events, AgentEvent::Failed { message: message.clone() }).await;
            return Err(message);
        }

        self.log.append(EventKind::UserMessage { content: format!("[review] {label}") });
        let request =
            Request::new(Some(review::REVIEW_PROMPT.to_owned()), vec![Message::user(prompt)]);
        let mut stream = match provider.stream(request).await {
            Ok(stream) => stream,
            Err(err) => {
                let message = err.explain();
                self.log.append(EventKind::Error { message: message.clone() });
                send(events, AgentEvent::Failed { message: message.clone() }).await;
                return Err(message);
            }
        };
        let mut answer = String::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(Delta::Text { text }) => {
                    answer.push_str(&text);
                    send(events, AgentEvent::Text { text }).await;
                }
                Ok(Delta::Completed { stop_reason, usage }) => {
                    let cost = provider.price().cost_of(usage);
                    self.spent = self.spent.add(cost);
                    self.log.append(EventKind::TurnCompleted { stop_reason, usage, cost });
                    send(events, AgentEvent::TurnCompleted { usage, cost }).await;
                }
                Ok(Delta::Started { .. } | Delta::ToolCall(_)) => {}
                Err(err) => {
                    let message = err.explain();
                    self.log.append(EventKind::Error { message: message.clone() });
                    send(events, AgentEvent::Failed { message: message.clone() }).await;
                    return Err(message);
                }
            }
        }

        let answer = answer.trim().to_owned();
        if answer.is_empty() {
            let message = "The review model returned an empty answer.".to_owned();
            self.log.append(EventKind::Error { message: message.clone() });
            send(events, AgentEvent::Failed { message: message.clone() }).await;
            return Err(message);
        }
        self.log.append(EventKind::AssistantMessage { content: answer.clone() });
        send(events, AgentEvent::Finished { reason: FinishReason::Completed }).await;
        Ok(answer)
    }

    /// Runs one subagent in a persistent thread and returns its report.
    #[allow(clippy::too_many_lines)]
    async fn run_subagent(
        &mut self,
        input: &serde_json::Value,
        events: &mpsc::Sender<AgentEvent>,
    ) -> Result<String, String> {
        if self.thread_depth >= self.max_thread_depth {
            return Err(format!(
                "Maximum subagent thread depth {} reached.",
                self.max_thread_depth
            ));
        }
        let name = input
            .get("agent")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "The `subagent` tool needs a non-empty `agent` name.".to_owned())?;
        let task = input
            .get("task")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|task| !task.is_empty())
            .ok_or_else(|| "The `subagent` tool needs a non-empty `task`.".to_owned())?;
        let Some(def) = self.subagents.iter().find(|def| def.name == name).cloned() else {
            let names: Vec<&str> = self.subagents.iter().map(|def| def.name.as_str()).collect();
            return Err(format!("Unknown subagent `{name}`. Available: {}", names.join(", ")));
        };
        let context = input
            .get("context")
            .and_then(serde_json::Value::as_str)
            .map_or("", str::trim)
            .to_owned();
        let resume = input
            .get("thread")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let requested_mode = input
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .and_then(subagents::SubagentMode::parse);
        let allow_write = self.config.agents.write_subagents
            && matches!(self.mode, PermissionMode::Write | PermissionMode::Full);
        let mode = match requested_mode.unwrap_or(def.mode) {
            subagents::SubagentMode::ReadOnly => subagents::SubagentMode::ReadOnly,
            subagents::SubagentMode::Orchestrator => subagents::SubagentMode::Orchestrator,
            subagents::SubagentMode::Write => {
                if allow_write {
                    subagents::SubagentMode::Write
                } else {
                    subagents::SubagentMode::ReadOnly
                }
            }
            subagents::SubagentMode::Full => match (allow_write, self.mode) {
                (true, PermissionMode::Full) => subagents::SubagentMode::Full,
                (true, _) => subagents::SubagentMode::Write,
                (false, _) => subagents::SubagentMode::ReadOnly,
            },
        };

        let permission = self.policy.evaluate("subagent", &def.name);
        if permission.effect == RuleEffect::Deny {
            self.log.append(EventKind::ApprovalDecided {
                call_id: String::new(),
                tool: "subagent".to_owned(),
                summary: format!("subagent {}", def.name),
                approved: false,
            });
            return Err(format!(
                "Denied by permission policy ({}): subagent {}.",
                permission.describe(),
                def.name
            ));
        }
        if self.budget.session_limit_usd > 0.0 {
            let remaining = (self.budget.session_limit_usd - self.spent.usd).max(0.0);
            if remaining <= 0.0 {
                return Err("Subagent not started: the session budget is used up.".to_owned());
            }
        }
        if self.config.labs_enabled("thread-budget") {
            let snapshot = self.threads.remaining_budget();
            if snapshot.remaining_cost_usd == Some(0.0) {
                return Err("Subagent not started: the thread tree budget is used up.".to_owned());
            }
        }

        let thread_id = if let Some(existing) = resume {
            self.threads.resume(&existing, task)?;
            existing
        } else {
            let first_line: String = task.lines().next().unwrap_or(task).chars().take(80).collect();
            let title = format!("{}: {first_line}", def.name);
            self.threads.spawn(
                &self.thread_id,
                &def.name,
                &title,
                task,
                mode.label(),
                &context,
                self.max_thread_depth,
            )?
        };

        let role = match mode {
            subagents::SubagentMode::ReadOnly => "explore",
            _ => "edit",
        };
        let provider =
            self.role_providers.get(role).cloned().unwrap_or_else(|| Arc::clone(&self.provider));
        let allowed: Vec<&str> = if requested_mode.is_some() {
            mode.allowed_tools().to_vec()
        } else {
            def.tools
                .iter()
                .map(String::as_str)
                .filter(|tool| mode.allowed_tools().iter().any(|allowed| allowed == tool))
                .collect()
        };
        let child_permission = match mode {
            subagents::SubagentMode::Write => PermissionMode::Write,
            subagents::SubagentMode::Full => PermissionMode::Full,
            _ => PermissionMode::ReadOnly,
        };
        let tools = match mode {
            subagents::SubagentMode::Write => ToolSet::for_mode(PermissionMode::Write),
            subagents::SubagentMode::Full => ToolSet::for_mode(PermissionMode::Full),
            _ => ToolSet::read_only(),
        };
        let tools = tools.retain(&allowed);
        let mut child_config = self.config.clone();
        child_config.models = tc_config::ModelsConfig::default();
        child_config.system_prompt = None;
        child_config.context.repo_map = false;
        child_config.security.redact_secrets = self.redact_secrets;
        child_config.agents.max_depth = self.max_thread_depth;
        if child_config.budget.session_limit_usd > 0.0 {
            child_config.budget.session_limit_usd =
                (child_config.budget.session_limit_usd - self.spent.usd).max(0.0);
        }
        let instructions = format!(
            "You are the `{}` subagent (thread `{}`, mode `{}`) inside a thread tree. {}\n\nYou can use the `thread` tool to list and read threads, send messages to `parent`, `siblings`, `children` or any thread id, and read stored results. Messages sent to you appear automatically in your context at your next step. When finished, return a concise report with exact file paths and line numbers. State what you could not find. Your final report is stored as this thread's result and delivered to the parent.",
            def.name,
            thread_id,
            mode.label(),
            def.instructions
        );
        let mut child = Agent::with_thread(
            AgentSetup {
                provider,
                hooks: self.hooks.clone(),
                tools,
                tool_ctx: ToolContext::new(self.tool_ctx.root()).with_max_output_bytes(24_000),
                ledger: tc_tools::Ledger::default(),
                log: SessionLog::disabled(tc_core::SessionId::new()),
                approver: Arc::clone(&self.approver),
                mode: child_permission,
                teaching: false,
                profile: Profile::default(),
                instructions,
            },
            &child_config,
            Some((
                Arc::clone(&self.threads),
                thread_id.clone(),
                self.thread_depth + 1,
                def.name.clone(),
            )),
        );

        let (child_tx, mut child_rx) = mpsc::channel::<AgentEvent>(256);
        let drain = tokio::spawn(async move {
            let mut usage = Usage::default();
            let mut cost = Cost::default();
            while let Some(event) = child_rx.recv().await {
                if let AgentEvent::TurnCompleted { usage: turn_usage, cost: turn_cost } = event {
                    usage = usage.saturating_add(turn_usage);
                    cost = cost.add(turn_cost);
                }
            }
            (usage, cost)
        });
        let mailbox = if self.config.labs_enabled("thread-mailbox") {
            self.threads.mailbox_digest(&thread_id).unwrap_or_default()
        } else {
            String::new()
        };
        let prompt = if context.is_empty() {
            format!(
                "Task: {task}{}{}",
                if mailbox.is_empty() { String::new() } else { format!("\n\n{mailbox}") },
                ""
            )
        } else {
            format!(
                "Context from parent or sibling thread:\n{context}\n\nTask: {task}{}",
                if mailbox.is_empty() { String::new() } else { format!("\n\n{mailbox}") }
            )
        };
        // Boxed: the subagent path calls back into `run`, so the future needs
        // indirection to have a finite size.
        Box::pin(child.run(&prompt, &child_tx)).await;
        self.proof.merge(&child.proof);
        drop(child_tx);
        let (usage, cost) = match drain.await {
            Ok(values) => values,
            Err(err) => {
                let message = format!("Subagent task failed: {err}");
                let _ = self.threads.fail(&thread_id, &message);
                return Err(message);
            }
        };
        self.spent = self.spent.add(cost);
        self.log.append(EventKind::TurnCompleted { stop_reason: StopReason::EndTurn, usage, cost });
        send(events, AgentEvent::TurnCompleted { usage, cost }).await;

        let answer = child
            .history()
            .iter()
            .rev()
            .filter(|message| message.role == Role::Assistant)
            .map(Message::text_content)
            .find(|text| !text.trim().is_empty())
            .unwrap_or_default();
        if answer.trim().is_empty() {
            let err = format!("Subagent `{}` returned no answer.", def.name);
            let _ = self.threads.fail(&thread_id, &err);
            return Err(err);
        }
        let tokens = u64::from(usage.total_input()) + u64::from(usage.output_tokens);
        let _ = self.threads.complete(&thread_id, answer.trim(), cost.usd, tokens);
        let result_message =
            format!("Result from thread {thread_id} (`{}`):\n{}", def.name, answer.trim());
        if let Err(err) = self.threads.send(&thread_id, "parent", "result", &result_message) {
            tracing::warn!(error = %err, "could not deliver subagent result to parent thread");
        }
        let target = format!("thread {thread_id}");
        match self
            .run_hooks(
                hooks::Event::SubagentStop,
                Some(&def.name),
                None,
                None,
                Some(&target),
                events,
            )
            .await
        {
            Ok(context) if !context.trim().is_empty() => {
                send(events, AgentEvent::Notice { text: context }).await;
            }
            Ok(_) => {}
            Err(detail) => send(events, AgentEvent::Notice { text: detail }).await,
        }
        Ok(format!(
            "[subagent {}]\n{}\n\n(thread {}, mode {}, cost {})",
            def.name,
            answer.trim(),
            thread_id,
            mode.label(),
            cost.display()
        ))
    }

    /// Handles the `thread` tool: inspect threads, read results and exchange
    /// messages with parent, siblings, children or the whole tree.
    fn run_thread_tool(&mut self, input: &serde_json::Value) -> Result<String, String> {
        let action = input.get("action").and_then(serde_json::Value::as_str).map_or("", str::trim);
        let target = || {
            input
                .get("thread")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
        };
        match action {
            "list" => Ok(self.threads.tree()),
            "read" => {
                let id = target().unwrap_or(self.thread_id.as_str()).to_owned();
                let Some(node) = self.threads.node(&id) else {
                    return Err(format!("Unknown thread `{id}`."));
                };
                let mut out = String::new();
                let _ = writeln!(
                    out,
                    "thread {} [{}] agent={} mode={} depth={} parent={}",
                    node.id,
                    node.status.label(),
                    node.agent,
                    node.mode,
                    node.depth,
                    node.parent.as_deref().unwrap_or("none")
                );
                let _ = writeln!(out, "title: {}", node.title);
                let _ = writeln!(out, "task: {}", node.task);
                if !node.context.trim().is_empty() {
                    let _ = writeln!(out, "context: {}", node.context);
                }
                let _ = writeln!(out, "cost: ${:.4} tokens: {}", node.cost_usd, node.tokens);
                if let Some(result) = &node.result {
                    let _ = writeln!(out, "result:\n{result}");
                }
                if let Some(error) = &node.error {
                    let _ = writeln!(out, "error:\n{error}");
                }
                if let Ok(unread) = self.threads.inbox(&id, false)
                    && !unread.is_empty()
                {
                    let _ = writeln!(out, "unread messages ({}):", unread.len());
                    for message in unread {
                        let _ = writeln!(
                            out,
                            "- from {} ({}) at {}: {}",
                            message.from, message.kind, message.at_ms, message.content
                        );
                    }
                }
                Ok(out.trim_end().to_owned())
            }
            "result" => {
                let id = target().unwrap_or(self.thread_id.as_str()).to_owned();
                let Some(node) = self.threads.node(&id) else {
                    return Err(format!("Unknown thread `{id}`."));
                };
                if let Some(result) = node.result {
                    return Ok(format!("thread {id} result:\n{result}"));
                }
                if let Some(error) = node.error {
                    return Err(format!("thread {id} failed: {error}"));
                }
                Ok(format!("thread {id} is {} and has no result yet.", node.status.label()))
            }
            "send" => {
                let to = target().ok_or_else(|| {
                    "The `thread` send action needs a `thread` target (id, parent, siblings, children or broadcast).".to_owned()
                })?;
                let message = input
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|message| !message.is_empty())
                    .ok_or_else(|| {
                        "The `thread` send action needs a non-empty `message`.".to_owned()
                    })?;
                let kind = input
                    .get("kind")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|kind| !kind.is_empty())
                    .unwrap_or("message");
                let delivered = self.threads.send(&self.thread_id, to, kind, message)?;
                let ids: Vec<String> = delivered.into_iter().map(|message| message.to).collect();
                Ok(format!("Sent to {} thread(s): {}", ids.len(), ids.join(", ")))
            }
            other => Err(format!(
                "Unknown thread action `{other}`. Use `list`, `read`, `send` or `result`."
            )),
        }
    }

    /// Asks one question about the change, if teaching is on and anything changed.
    ///
    /// A separate, deliberately small model call. Folding it into the main turn
    /// would let the model skip it whenever the conversation got interesting,
    /// which is exactly when it matters.
    async fn ask_about_the_change(&mut self, events: &mpsc::Sender<AgentEvent>) {
        if !self.teaching || self.proof.changed.is_empty() {
            return;
        }

        let system = format!("{}{}", learn::QUESTION_PROMPT, self.profile.prompt_section());
        let changed = self.proof.changed.join(", ");
        let request = Request::new(
            Some(system),
            vec![Message::user(format!(
                "The change touched: {changed}. Write the question about it."
            ))],
        );

        let Ok(mut stream) = self.provider.stream(request).await else {
            // A failed question is not worth reporting as an error: the work
            // succeeded, and this is the optional part.
            return;
        };

        let mut answer = String::new();
        while let Some(Ok(delta)) = stream.next().await {
            match delta {
                Delta::Text { text } => answer.push_str(&text),
                Delta::Completed { usage, .. } => {
                    // Billed and shown like any other call. A feature that spends
                    // the user's money quietly is exactly what this project is
                    // supposed to be the opposite of.
                    let cost = self.provider.price().cost_of(usage);
                    self.spent = self.spent.add(cost);
                    send(events, AgentEvent::TurnCompleted { usage, cost }).await;
                }
                Delta::Started { .. } | Delta::ToolCall(_) => {}
            }
        }

        match Question::parse(&answer) {
            Ok(question) => {
                self.log.append(EventKind::Asked {
                    concept: question.concept.clone(),
                    question: question.question.clone(),
                });
                send(events, AgentEvent::Asked { question: Box::new(question) }).await;
            }
            Err(err) => tracing::debug!(error = %err, "no comprehension question this time"),
        }
    }

    /// Records how an answer went and returns the feedback to show.
    ///
    /// The explanation comes back either way. Someone who guessed correctly has
    /// learned nothing yet, and the explanation is the part worth keeping.
    pub fn answer(&mut self, question: &Question, chosen: usize) -> String {
        let correct = question.is_correct(chosen);

        self.profile.record(&question.concept, correct);
        if let Err(err) = self.profile.save(self.tool_ctx.root()) {
            tracing::warn!(error = %err, "could not save the learning profile");
        }

        self.log.append(EventKind::Answered { concept: question.concept.clone(), correct });

        let opener = if correct { "Right." } else { "Not quite." };
        let right = question.options.get(question.correct).map_or("", String::as_str);

        if correct {
            format!(
                "{opener}

{}",
                question.explanation
            )
        } else {
            format!(
                "{opener} The answer was: {right}

{}",
                question.explanation
            )
        }
    }

    /// Ends a run: the evidence first, then why it stopped.
    ///
    /// Every exit goes through here. A run that ends without a panel would let
    /// "it stopped" read as "it worked", which is the whole failure this guards
    /// against.
    async fn finish(&mut self, events: &mpsc::Sender<AgentEvent>, reason: FinishReason) {
        // Before the proof panel, so a stop hook that runs the tests can still
        // be the evidence the panel reports rather than a footnote after it.
        match self.run_hooks(hooks::Event::Stop, None, None, None, None, events).await {
            Ok(context) if !context.trim().is_empty() => {
                send(events, AgentEvent::Notice { text: context }).await;
            }
            Ok(_) => {}
            Err(detail) => send(events, AgentEvent::Notice { text: detail }).await,
        }
        match self.run_hooks(hooks::Event::SessionEnd, None, None, None, None, events).await {
            Ok(context) if !context.trim().is_empty() => {
                send(events, AgentEvent::Notice { text: context }).await;
            }
            Ok(_) => {}
            Err(detail) => send(events, AgentEvent::Notice { text: detail }).await,
        }

        if self.config.labs_enabled("episodic-memory")
            && let Some(path) = self.log.path()
            && let Err(err) =
                tc_tools::labs_context::record_session_memory(self.tool_ctx.root(), path)
        {
            tracing::warn!(error = %err, "could not record episodic memory");
        }
        if self.config.labs_enabled("repo-map-focus") && !self.proof.changed.is_empty() {
            tc_tools::labs_context::record_map_use(self.tool_ctx.root(), &self.proof.changed);
        }
        if self.config.labs_enabled("context-checkpoints") {
            let goal = self
                .history
                .iter()
                .rev()
                .find(|message| message.role == Role::User)
                .map(Message::text_content)
                .unwrap_or_default();
            let constraints: Vec<String> =
                self.ledger.constraints().iter().map(|rule| rule.description.clone()).collect();
            let observed: Vec<(String, i32)> = self
                .proof
                .checks
                .iter()
                .map(|check| (check.command.clone(), i32::from(!check.passed())))
                .collect();
            let previous = tc_tools::labs_context::latest_context_checkpoint(self.tool_ctx.root());
            let checkpoint = tc_tools::labs_context::build_context_checkpoint(
                &goal,
                &constraints,
                &self.proof.changed,
                &[],
                &observed,
                previous.as_deref(),
            );
            let _ =
                tc_tools::labs_context::save_context_checkpoint(self.tool_ctx.root(), &checkpoint);
        }

        let summary = self
            .history
            .iter()
            .rev()
            .filter(|message| message.role == Role::Assistant)
            .map(Message::text_content)
            .find(|text| !text.trim().is_empty())
            .unwrap_or_else(|| reason.message());
        let _ = self.threads.complete(&self.thread_id, summary.trim(), self.spent.usd, 0);

        if !self.proof.is_empty() {
            send(events, AgentEvent::Proven { proof: self.proof.clone() }).await;
        }
        // After the panel: see what happened, then be asked about it. Never
        // mid-loop — the moment to interrupt is a commit point, not a tool call.
        self.ask_about_the_change(events).await;

        send(events, AgentEvent::Finished { reason }).await;
    }

    /// Streams a single model turn and collects what it produced.
    async fn one_turn(&mut self, events: &mpsc::Sender<AgentEvent>) -> Result<Turn, String> {
        self.apply_pending_live_settings();
        let tools = tools_for_request(&self.schemas, &self.history);
        self.last_route = latest_user_prompt(&self.history).map(|prompt| {
            router::route(
                &prompt,
                history_has_tool_activity(&self.history),
                has_prompt_context_after_prompt(&self.history),
            )
        });
        let mut outgoing = self.history.clone();
        if self.redact_secrets {
            tc_config::redact::redact_messages(&mut outgoing);
        }
        let mut request =
            Request::new(Some(self.system_prompt.clone()), outgoing).with_effort(self.effort);
        if !tools.is_empty() {
            request = request.with_tools(tools);
        }

        let mut stream = self.provider.stream(request).await.map_err(|err| err.explain())?;

        let mut turn = Turn::default();

        while let Some(item) = stream.next().await {
            match item.map_err(|err| err.explain())? {
                Delta::Started { model } => send(events, AgentEvent::Started { model }).await,

                Delta::Text { text } => {
                    turn.text.push_str(&text);
                    turn.content.push(Content::Text { text: text.clone() });
                    send(events, AgentEvent::Text { text }).await;
                }

                Delta::ToolCall(call) => turn.content.push(Content::ToolCall(call)),

                Delta::Completed { stop_reason, usage } => {
                    turn.stop_reason = stop_reason;
                    let cost = self.provider.price().cost_of(usage);
                    self.spent = self.spent.add(cost);

                    self.log.append(EventKind::TurnCompleted { stop_reason, usage, cost });
                    send(events, AgentEvent::TurnCompleted { usage, cost }).await;
                }
            }
        }

        turn.coalesce_text();
        Ok(turn)
    }

    /// Decides whether one call may run, asking the user when it would change
    /// something.
    ///
    /// Returns the effect to proceed with, or the refusal to report.
    #[allow(clippy::too_many_lines)]
    async fn authorise(
        &mut self,
        call: &tc_core::ToolCall,
        events: &mpsc::Sender<AgentEvent>,
    ) -> Gate {
        // Before the preview: a hook that refuses should cost nothing, and a
        // preview can touch the filesystem.
        let hook_context = match self
            .run_hooks(
                hooks::Event::PreTool,
                Some(&call.name),
                None,
                Some(call.input.clone()),
                None,
                events,
            )
            .await
        {
            Ok(context) => context,
            Err(reason) => return Gate::Failed(format!("refused before it ran: {reason}")),
        };

        let effect = match self.tools.preview(&call.name, call.input.clone(), &self.tool_ctx).await
        {
            Ok(effect) => effect,
            // A preview that fails is the call failing: `patch` cannot compute a
            // diff for a snippet that is not there. Report it like any tool error
            // so the model can correct itself, and never reach the real call.
            Err(err) => return Gate::Failed(err.to_string()),
        };

        // Capability cannot escalate inside a session: read-only blocks edits,
        // commands and fetches; write blocks commands and deploys. This is the
        // second lock behind tool-set selection, so git/deploy/blood cannot run
        // an execute action merely because their tool is present.
        match self.mode {
            PermissionMode::ReadOnly
                if matches!(
                    effect,
                    Effect::Write(_) | Effect::Execute { .. } | Effect::Fetch { .. }
                ) =>
            {
                return Gate::Failed(format!(
                    "Denied: `{}` needs write or full mode, but this session is read-only.",
                    call.name
                ));
            }
            PermissionMode::Write if matches!(effect, Effect::Execute { .. }) => {
                return Gate::Failed(format!(
                    "Denied: `{}` executes a command, which requires full mode. Switch to full mode to run it.",
                    call.name
                ));
            }
            _ => {}
        }

        let violations = match &effect {
            Effect::Write(diff) => self.ledger.check_diff(diff),
            Effect::Execute { command, .. } => self.ledger.check_command(command),
            // Fetching a page changes no file and runs no command, so no project
            // rule can be broken by it. It is still confirmed (Effect::Fetch).
            Effect::ReadOnly | Effect::Fetch { .. } => Vec::new(),
        };

        for violation in &violations {
            self.proof.record_violation(violation.clone());
            self.log.append(EventKind::ConstraintViolated {
                call_id: call.id.clone(),
                description: violation.description.clone(),
                evidence: violation.evidence.clone(),
            });
        }

        // Labs tripwire: sensitive files and policy files always need an explicit
        // confirmation, even when a broad allow rule or session approval exists.
        // Deny rules below still win over this guard.
        let tripwire_note = if let Effect::Write(diff) = &effect {
            if self.config.labs_enabled("tripwire") {
                if let Some(reason) = tc_tools::labs::sensitive_path(&diff.path) {
                    Some(format!(
                        "Sensitive-file tripwire: `{}` needs explicit confirmation ({reason}).",
                        diff.path
                    ))
                } else if tc_tools::labs::policy_path(&diff.path) {
                    Some(format!(
                        "Permission-rule tripwire: `{}` changes permissions or settings; explicit confirmation is required.",
                        diff.path
                    ))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(note) = &tripwire_note {
            send(events, AgentEvent::Notice { text: note.clone() }).await;
        }

        // Project permission rules sit between the constraints and the approval
        // prompt. A deny is final: neither --yes nor a session approval can
        // override it. An allow skips the prompt only when no project rule is
        // broken; constraints always keep their say.
        let (action, resource) = Policy::classify_call(&effect, &call.name, &call.input);
        let permission = self.policy.evaluate(action.label(), &resource);
        match permission.effect {
            RuleEffect::Deny => {
                let summary = format!(
                    "{} — denied by permission policy ({})",
                    effect.summary(),
                    permission.describe()
                );
                self.log.append(EventKind::ApprovalDecided {
                    call_id: call.id.clone(),
                    tool: call.name.clone(),
                    summary,
                    approved: false,
                });
                return Gate::Failed(format!(
                    "Denied by permission policy ({}): {}. Do not retry this call; ask the user to adjust permissions if it should be allowed.",
                    permission.describe(),
                    effect.summary()
                ));
            }
            RuleEffect::Allow if violations.is_empty() && tripwire_note.is_none() => {
                return Gate::Run { effect, violations, hook_context };
            }
            RuleEffect::Allow | RuleEffect::Ask => {}
        }

        if !effect.needs_approval() {
            return Gate::Run { effect, violations, hook_context };
        }
        // A write that changes nothing is not worth a prompt. Prompts people
        // learn to dismiss are prompts that have stopped protecting them.
        if let Effect::Write(diff) = &effect
            && diff.is_empty()
        {
            return Gate::Run { effect, violations, hook_context };
        }
        // A blanket "always allow this tool" does not extend to a change that
        // breaks a stated rule. That is precisely the case worth interrupting for.
        if self.approved_tools.contains(&call.name)
            && violations.is_empty()
            && tripwire_note.is_none()
        {
            return Gate::Run { effect, violations, hook_context };
        }

        let request = ApprovalRequest { tool: call.name.clone(), effect, violations };
        let summary = request.summary();
        let decision = self.approver.approve(&request).await;

        self.log.append(EventKind::ApprovalDecided {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            summary: summary.clone(),
            approved: matches!(decision, Decision::Approve | Decision::ApproveToolForSession),
        });

        match decision {
            Decision::Approve => {
                Gate::Run { effect: request.effect, violations: request.violations, hook_context }
            }
            Decision::ApproveToolForSession => {
                self.approved_tools.insert(call.name.clone());
                Gate::Run { effect: request.effect, violations: request.violations, hook_context }
            }
            Decision::Deny | Decision::Abort => {
                send(events, AgentEvent::ToolDeclined { tool: call.name.clone(), summary }).await;
                if decision == Decision::Abort { Gate::Aborted } else { Gate::Declined }
            }
        }
    }

    /// Saves a file's current contents before a tool overwrites them.
    ///
    /// A failure here is reported but does not block the change: refusing to edit
    /// because the *backup* could not be written would be a strange way to protect
    /// someone. The user is told they are working without a net.
    async fn checkpoint(
        &mut self,
        call: &tc_core::ToolCall,
        effect: &Effect,
        events: &mpsc::Sender<AgentEvent>,
    ) {
        let Effect::Write(diff) = effect else {
            return;
        };
        let Ok(absolute) = self.tool_ctx.resolve(&diff.path) else {
            return;
        };

        self.proof.record_change(diff.path.clone());

        match self.checkpoints.capture(&absolute, &diff.path) {
            Ok(backup) => self.log.append(EventKind::Checkpointed {
                path: diff.path.clone(),
                backup,
                tool: call.name.clone(),
            }),
            Err(err) => {
                send(
                    events,
                    AgentEvent::Notice {
                        text: format!("Could not save an undo copy of {}: {err}", diff.path),
                    },
                )
                .await;
            }
        }
    }

    /// Replaces the conversation so far with a compact summary of it.
    ///
    /// Context quality degrades long before the window is full, and every later
    /// turn pays for the whole history. Compaction asks the model for a summary
    /// that keeps decisions, changed files and open questions, then continues
    /// from that note. The original messages stay in the session log.
    ///
    /// Returns the message to show the user.
    #[allow(clippy::too_many_lines)]
    pub async fn compact(&mut self, events: &mpsc::Sender<AgentEvent>) -> Result<String, String> {
        self.apply_pending_live_settings();
        // Nothing worth summarising: one exchange is already minimal.
        if self.history.len() <= 2 {
            return Ok("Nothing to compact yet — the conversation is already short.".to_owned());
        }

        match self
            .run_hooks(
                hooks::Event::PreCompact,
                None,
                None,
                None,
                Some("compacting conversation"),
                events,
            )
            .await
        {
            Ok(context) if !context.trim().is_empty() => {
                send(events, AgentEvent::Notice { text: context }).await;
            }
            Ok(_) => {}
            Err(reason) => return Err(format!("Compaction refused by PreCompact hook: {reason}")),
        }

        let mut transcript = String::new();
        for message in &self.history {
            let role = match message.role {
                Role::System => "System",
                Role::User => "User",
                Role::Assistant => "Assistant",
            };
            let text = message.text_content();
            if text.trim().is_empty() {
                continue;
            }
            let _ = writeln!(transcript, "## {role}\n{}\n", text.trim());
        }
        // Roughly 40k characters keeps the summary request cheaper than the
        // history it replaces on any model in the catalogue.
        let transcript = clip_chars(&transcript, 40_000);
        let replaced = self.history.len();

        let request = Request::new(
            Some(COMPACT_PROMPT.to_owned()),
            vec![Message::user(format!("Summarise this conversation:\n\n{transcript}"))],
        );
        let provider = self
            .role_providers
            .get("compact")
            .cloned()
            .unwrap_or_else(|| Arc::clone(&self.provider));
        let mut stream = provider.stream(request).await.map_err(|err| err.explain())?;

        let mut summary = String::new();
        while let Some(item) = stream.next().await {
            match item.map_err(|err| err.explain())? {
                Delta::Text { text } => summary.push_str(&text),
                Delta::Completed { usage, .. } => {
                    let cost = provider.price().cost_of(usage);
                    self.spent = self.spent.add(cost);
                    send(events, AgentEvent::TurnCompleted { usage, cost }).await;
                }
                Delta::Started { .. } | Delta::ToolCall(_) => {}
            }
        }

        let summary = summary.trim().to_owned();
        if summary.is_empty() {
            return Err("the model returned an empty summary — nothing was compacted".to_owned());
        }

        let mut note = format!(
            "Summary of the earlier conversation, which was compacted to save context. \
             Treat it as accurate and continue from it:\n\n{summary}"
        );
        if self.config.labs_enabled("context-checkpoints") {
            let goal = self
                .history
                .iter()
                .rev()
                .find(|message| message.role == Role::User)
                .map(Message::text_content)
                .unwrap_or_default();
            let constraints: Vec<String> =
                self.ledger.constraints().iter().map(|rule| rule.description.clone()).collect();
            let observed: Vec<(String, i32)> = self
                .proof
                .checks
                .iter()
                .map(|check| (check.command.clone(), i32::from(!check.passed())))
                .collect();
            let previous = tc_tools::labs_context::latest_context_checkpoint(self.tool_ctx.root());
            let checkpoint = tc_tools::labs_context::build_context_checkpoint(
                &goal,
                &constraints,
                &self.proof.changed,
                &[],
                &observed,
                previous.as_deref(),
            );
            if let Err(err) =
                tc_tools::labs_context::save_context_checkpoint(self.tool_ctx.root(), &checkpoint)
            {
                tracing::warn!(error = %err, "could not save context checkpoint");
            }
            let _ = write!(note, "\n\n[Context checkpoint]\n{checkpoint}");
        }
        self.history = vec![Message::user(note)];
        self.log
            .append(EventKind::Compacted { replaced_messages: replaced, summary: summary.clone() });
        send(
            events,
            AgentEvent::Notice { text: format!("Compacted {replaced} messages into a summary.") },
        )
        .await;
        Ok(format!("Compacted {replaced} messages. The conversation continues from the summary."))
    }

    /// Writes a summary of this session to `.truecode/handoffs/`.
    ///
    /// Context quality degrades with length long before a window is full, so the
    /// right move is often to stop and start fresh — which people avoid because
    /// it means losing the thread. This writes the thread down first.
    pub fn write_handoff(&self) -> Result<std::path::PathBuf, std::io::Error> {
        let dir = self.tool_ctx.root().join(".truecode").join("handoffs");
        std::fs::create_dir_all(&dir)?;

        let now = chrono::Utc::now();
        let path = dir.join(format!("{}.md", now.format("%Y-%m-%dT%H-%M-%S")));

        let mut out = format!(
            "# Session handoff\n\n- **When:** {}\n- **Model:** {}\n- **Spent:** {}\n",
            now.format("%Y-%m-%d %H:%M UTC"),
            self.provider.id(),
            self.spent.display(),
        );
        if let Some(log) = self.log.path() {
            let _ = writeln!(out, "- **Session log:** `{}`", log.display());
        }

        out.push_str("\n## Changed\n\n");
        if self.proof.changed.is_empty() {
            out.push_str("Nothing.\n");
        } else {
            for changed in &self.proof.changed {
                let _ = writeln!(out, "- `{changed}`");
            }
        }

        out.push_str("\n## Verified\n\n");
        if self.proof.checks.is_empty() {
            // The handoff has to carry the same honesty as the proof panel, or a
            // future reader inherits work they believe was checked.
            out.push_str("Nothing was checked. This is unverified work.\n");
        } else {
            for check in &self.proof.checks {
                let mark = if check.passed() { "ok" } else { "FAILED" };
                let _ = writeln!(out, "- {mark}: `{}` (exit {})", check.command, check.exit_code);
            }
        }

        // The last thing said is usually the thread worth picking up.
        if let Some(last) = self.history.iter().rev().find(|msg| msg.role == Role::Assistant) {
            let text = last.text_content();
            if !text.trim().is_empty() {
                let _ = write!(out, "\n## Where it was left\n\n{}\n", text.trim());
            }
        }

        std::fs::write(&path, out)?;
        Ok(path)
    }

    /// Undoes the most recent change true-code made in this session.
    pub fn undo_last(&mut self) -> Result<String, UndoError> {
        let (events_path, session_dir) = match (self.log.path(), self.log.directory()) {
            (Some(path), Some(dir)) => (path.to_path_buf(), dir),
            _ => return Err(UndoError::NothingToUndo),
        };

        let Some(entry) = checkpoint::last_undoable(&events_path)? else {
            return Err(UndoError::NothingToUndo);
        };

        checkpoint::restore(&session_dir, self.tool_ctx.root(), &entry)?;
        self.log
            .append(EventKind::Reverted { path: entry.path.clone(), checkpoint_seq: entry.seq });

        Ok(match entry.backup {
            Some(_) => format!("Reverted {}.", entry.path),
            None => format!("Removed {}, which true-code had created.", entry.path),
        })
    }

    /// Runs every tool call of a turn and collects the results.
    #[allow(clippy::too_many_lines)]
    async fn run_tools(
        &mut self,
        calls: &[tc_core::ToolCall],
        events: &mpsc::Sender<AgentEvent>,
    ) -> ToolsOutcome {
        let mut results = Vec::with_capacity(calls.len());

        for call in calls {
            self.log.append(EventKind::ToolCalled {
                call_id: call.id.clone(),
                tool: call.name.clone(),
                input: call.input.clone(),
            });

            // Threads are handled by the loop itself: they coordinate the same
            // runtime that tracks subagent threads.
            if call.name == "thread" {
                send(
                    events,
                    AgentEvent::ToolStarted {
                        tool: call.name.clone(),
                        summary: summarise(&call.input),
                    },
                )
                .await;
                let started = std::time::Instant::now();
                let (mut output, is_error) = match self.run_thread_tool(&call.input) {
                    Ok(output) => (output, false),
                    Err(err) => (err, true),
                };
                if self.redact_secrets {
                    output = tc_config::redact::redact_with_marker(&output);
                }
                self.log.append(EventKind::ToolCompleted {
                    call_id: call.id.clone(),
                    is_error,
                    duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    output_bytes: output.len(),
                    exit_code: None,
                });
                send(events, AgentEvent::ToolFinished { tool: call.name.clone(), is_error }).await;
                results.push(ToolResult { call_id: call.id.clone(), output, is_error });
                continue;
            }

            // Subagents are handled by the loop itself: they need the provider,
            // the budget and the policy, none of which belong to a tool.
            if call.name == "subagent" {
                send(
                    events,
                    AgentEvent::ToolStarted {
                        tool: call.name.clone(),
                        summary: summarise(&call.input),
                    },
                )
                .await;
                let started = std::time::Instant::now();
                let (mut output, is_error) = match self.run_subagent(&call.input, events).await {
                    Ok(output) => (output, false),
                    Err(err) => (err, true),
                };
                if self.redact_secrets {
                    output = tc_config::redact::redact_with_marker(&output);
                }
                self.log.append(EventKind::ToolCompleted {
                    call_id: call.id.clone(),
                    is_error,
                    duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    output_bytes: output.len(),
                    exit_code: None,
                });
                send(events, AgentEvent::ToolFinished { tool: call.name.clone(), is_error }).await;
                results.push(ToolResult { call_id: call.id.clone(), output, is_error });
                continue;
            }

            let mut changed_path: Option<String> = None;
            let pre_context;
            // Nothing touches the disk before this returns.
            let broken = match self.authorise(call, events).await {
                Gate::Run { effect, violations, hook_context } => {
                    if let Effect::Write(diff) = &effect {
                        changed_path = Some(diff.path.clone());
                    }
                    self.checkpoint(call, &effect, events).await;
                    pre_context = hook_context;
                    violations
                }
                Gate::Aborted => return ToolsOutcome::Aborted,
                refusal => {
                    // Every call still gets a result. A tool call left unanswered
                    // makes the next request invalid for every provider.
                    results.push(ToolResult {
                        call_id: call.id.clone(),
                        output: refusal.message(),
                        is_error: true,
                    });
                    send(
                        events,
                        AgentEvent::ToolFinished { tool: call.name.clone(), is_error: true },
                    )
                    .await;
                    continue;
                }
            };

            send(
                events,
                AgentEvent::ToolStarted {
                    tool: call.name.clone(),
                    summary: summarise(&call.input),
                },
            )
            .await;

            let started = std::time::Instant::now();
            let outcome = self.tools.run(&call.name, call.input.clone(), &self.tool_ctx).await;

            // A failed tool is context, not a crash: the model reads the error
            // and usually corrects itself on the next turn.
            let (mut output, is_error) = match outcome {
                Ok(output) => (output, false),
                Err(err) => (err.to_string(), true),
            };

            if !is_error {
                if !pre_context.trim().is_empty() {
                    let _ = write!(output, "\n\nHook context:\n{}", pre_context.trim());
                }
                // A post-tool hook cannot refuse anything — the tool has
                // already run. Its findings go to the model, which is the
                // only party that can act on them.
                match self
                    .run_hooks(
                        hooks::Event::PostTool,
                        Some(&call.name),
                        None,
                        Some(call.input.clone()),
                        None,
                        events,
                    )
                    .await
                {
                    Ok(context) if !context.trim().is_empty() => {
                        let _ = write!(output, "\n\nHook context:\n{}", context.trim());
                    }
                    Ok(_) => {}
                    Err(detail) => {
                        let _ = write!(output, "\n\n{detail}");
                        send(events, AgentEvent::Notice { text: detail }).await;
                    }
                }
            } else if !pre_context.trim().is_empty() {
                let _ = write!(output, "\n\nHook context:\n{}", pre_context.trim());
            }

            // The model is told when a change it made broke a stated rule, even
            // though the user allowed it. Otherwise it reads the approval as
            // permission to keep doing it.
            if !is_error && !broken.is_empty() {
                output.push_str("\n\nThis change broke rules the user set:\n");
                for violation in &broken {
                    let _ = writeln!(output, "  - {}", violation.summary());
                }
                output.push_str(
                    "They allowed it this time. Do not treat that as permission to break them \
                     again; mention it in your answer.",
                );
            }

            // After an edit, ask a local language server for diagnostics and put
            // the errors in front of the model while it can still act on them.
            // The result also goes into the proof panel as evidence.
            if !is_error
                && self.lsp_enabled
                && let Some(path) = changed_path
                && let Ok(absolute) = self.tool_ctx.resolve(&path)
            {
                match tc_tools::lsp::diagnose_file(
                    self.tool_ctx.root(),
                    &absolute,
                    self.lsp_timeout_ms,
                )
                .await
                {
                    Ok(Some(diagnostics)) => {
                        if !diagnostics.diagnostics.is_empty() {
                            output.push_str("\n\n");
                            output.push_str(&diagnostics.summary());
                        }
                        if diagnostics.errors() > 0 {
                            send(
                                events,
                                AgentEvent::Notice {
                                    text: format!(
                                        "LSP: {} in {} — see the proof panel.",
                                        diagnostics.counts(),
                                        diagnostics.path
                                    ),
                                },
                            )
                            .await;
                        }
                        self.proof.record_diagnostics(diagnostics);
                    }
                    Ok(None) => {}
                    Err(err) => tracing::debug!(error = %err, "LSP diagnostics unavailable"),
                }
            }

            // The only evidence that counts: an exit code the harness watched,
            // not a sentence the model wrote about one.
            let shell_exit = if call.name == "shell" {
                call.input
                    .get("command")
                    .and_then(|command| command.as_str())
                    .zip(tc_tools::shell::parse_exit_code(&output))
            } else {
                None
            };
            if let Some((command, exit_code)) = shell_exit {
                self.proof.record_check(command, exit_code);
            }

            // Secrets are removed before the output goes back to the model and
            // before size is logged. The provider never needs a real key.
            if self.redact_secrets {
                output = tc_config::redact::redact_with_marker(&output);
            }

            if self.config.labs_enabled("net-ledger")
                && (call.name.starts_with("mcp") || call.name.contains("__"))
            {
                tc_tools::labs::record_network(
                    self.tool_ctx.root(),
                    "mcp",
                    &call.name,
                    output.len(),
                );
            }
            if !is_error {
                let guard = tc_tools::injection_guard::scan_tool_output(&call.name, &output);
                if guard.is_suspicious() {
                    let warning = guard.summary();
                    output = guard.protect(&output);
                    send(events, AgentEvent::Notice { text: warning }).await;
                }
            }

            self.log.append(EventKind::ToolCompleted {
                call_id: call.id.clone(),
                is_error,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                output_bytes: output.len(),
                exit_code: shell_exit.map(|(_, code)| code),
            });
            send(events, AgentEvent::ToolFinished { tool: call.name.clone(), is_error }).await;

            // The plan is shown as a panel of its own, so the user can watch
            // progress without reading the tool's JSON arguments.
            if !is_error && call.name == "todo" {
                send(events, AgentEvent::Plan { todos: self.tool_ctx.todos() }).await;
            }

            results.push(ToolResult { call_id: call.id.clone(), output, is_error });
        }
        ToolsOutcome::Continue(results)
    }
}

/// How one agent attempt ended.
#[derive(Debug)]
enum RunOutcome {
    /// Finished with a stated reason.
    Finished(FinishReason),
    /// The provider or a turn failed; `Failed` was sent when announced.
    Failed(String),
}

/// Builds model providers for configured router roles.
fn build_role_providers(config: &Config) -> HashMap<String, Arc<dyn Provider>> {
    let mut providers = HashMap::new();
    for role in ["explore", "edit", "compact", "decision"] {
        let Some(model) = config.models.role(role) else {
            continue;
        };
        if model.trim().is_empty() {
            continue;
        }
        let mut candidate = config.clone();
        model.clone_into(&mut candidate.model);
        let info = match candidate.model_info() {
            Ok(info) => info,
            Err(err) => {
                tracing::warn!(role, model, error = %err, "routed model is not available");
                continue;
            }
        };
        let key = match candidate.api_key() {
            Ok(key) => key,
            Err(err) => {
                tracing::warn!(role, model, error = %err, "no credentials for routed model");
                continue;
            }
        };
        let provider: Arc<dyn Provider> = Arc::from(tc_providers::provider_for(info, key));
        providers.insert(role.to_owned(), provider);
    }
    providers
}

/// Builds the prompt for one repair attempt.
fn repair_prompt(
    instruction: Option<&str>,
    failures: &[String],
    attempt: usize,
    limit: usize,
) -> String {
    let mut prompt = format!(
        "The project's verification checks are failing. Fix the root cause with the smallest correct change. \
         Run the checks yourself when you are done and report the real result. This is repair attempt {attempt} of {limit}.\n"
    );
    if let Some(instruction) = instruction.map(str::trim).filter(|text| !text.is_empty()) {
        let _ = writeln!(prompt, "Additional instruction from the user: {instruction}");
    }
    prompt.push_str("\nFailing check output:\n");
    prompt.push_str(&failures.join("\n\n"));
    prompt
}

/// Whether a call may proceed, and with what effect.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Gate {
    /// Cleared to run.
    Run {
        /// The previewed effect, which the checkpoint needs.
        effect: Effect,
        /// Rules this change breaks, if the user allowed it anyway.
        violations: Vec<Violation>,
        /// Extra context from PreToolUse hooks, appended to the tool result.
        hook_context: String,
    },
    /// The user said no; the run continues.
    Declined,
    /// The user said no and ended the run.
    Aborted,
    /// The preview itself failed, so the call could never have worked.
    Failed(String),
}

impl Gate {
    /// What the model is told.
    ///
    /// A declined change must read as a decision, not a malfunction — otherwise
    /// the model retries the same edit, and the user gets asked again.
    fn message(&self) -> String {
        match self {
            // `Run` never reaches here; it is not a refusal.
            Self::Run { .. } | Self::Declined | Self::Aborted => {
                "The user declined this change. Do not retry it. Ask what they would prefer \
                 instead, or continue with the rest of the task."
                    .to_owned()
            }
            Self::Failed(detail) => detail.clone(),
        }
    }
}

/// What running a turn's tools produced.
#[derive(Debug)]
enum ToolsOutcome {
    /// Results to feed back to the model.
    Continue(Vec<ToolResult>),
    /// The user ended the run.
    Aborted,
}

/// What one model turn produced.
#[derive(Debug, Default)]
struct Turn {
    /// Assistant content blocks, in order.
    content: Vec<Content>,
    /// All text, concatenated.
    text: String,
    /// Why the turn ended.
    stop_reason: StopReason,
}

impl Turn {
    /// Returns the tool calls this turn requested.
    fn tool_calls(&self) -> Vec<tc_core::ToolCall> {
        self.content
            .iter()
            .filter_map(|block| match block {
                Content::ToolCall(call) => Some(call.clone()),
                _ => None,
            })
            .collect()
    }

    /// Merges adjacent text blocks into one.
    ///
    /// Streaming produces one block per fragment. Sending hundreds of one-word
    /// blocks back to the provider is wasteful and, on some APIs, rejected.
    fn coalesce_text(&mut self) {
        let mut merged: Vec<Content> = Vec::with_capacity(self.content.len());
        for block in self.content.drain(..) {
            match (merged.last_mut(), block) {
                (Some(Content::Text { text: existing }), Content::Text { text }) => {
                    existing.push_str(&text);
                }
                (_, block) => merged.push(block),
            }
        }
        self.content = merged;
    }
}

/// Renders tool arguments as one short line for display.
fn summarise(input: &serde_json::Value) -> String {
    let Some(object) = input.as_object() else {
        return String::new();
    };
    let joined = object
        .iter()
        .map(|(key, value)| match value {
            serde_json::Value::String(text) => format!("{key}={}", clip_chars(text, 120)),
            other => format!("{key}={}", clip_chars(&other.to_string(), 120)),
        })
        .collect::<Vec<_>>()
        .join(" ");
    clip_chars(&joined, 240)
}

/// Sends an event, ignoring a closed receiver.
///
/// A closed channel means the UI is gone. That is a normal shutdown, not an error
/// worth propagating through the loop.
async fn send(events: &mpsc::Sender<AgentEvent>, event: AgentEvent) {
    let _ = events.send(event).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_finish_reason_explains_itself_to_the_user() {
        for reason in [
            FinishReason::Completed,
            FinishReason::TurnLimit,
            FinishReason::BudgetExhausted,
            FinishReason::Loop { tool: "grep".to_owned() },
            FinishReason::OutputTruncated,
        ] {
            assert!(!reason.message().is_empty(), "{reason:?} has no message");
        }
    }

    #[test]
    fn the_turn_limit_message_suggests_what_to_do_next() {
        let message = FinishReason::TurnLimit.message();
        assert!(message.contains("narrowing"), "unexpected message: {message}");
    }

    #[test]
    fn the_loop_message_names_the_offending_tool() {
        let message = FinishReason::Loop { tool: "grep".to_owned() }.message();
        assert!(message.contains("grep"), "unexpected message: {message}");
    }

    #[test]
    fn the_prompt_asks_for_the_two_habits_that_matter_most() {
        // The rest of the preset is style. These two are why an answer can be
        // trusted at all.
        assert!(SYSTEM_PROMPT.contains("Say what you actually verified"));
        assert!(SYSTEM_PROMPT.contains("Name what your change does not cover"));
    }

    #[test]
    fn the_system_prompt_contains_nothing_dynamic() {
        // Prompt caching only pays off while this prefix is byte-identical
        // between requests. A date or a file list here would silently multiply
        // input costs.
        assert!(!SYSTEM_PROMPT.contains("{}"));
        assert!(!SYSTEM_PROMPT.contains("2026"));
    }

    #[test]
    fn each_mode_tells_the_model_what_it_can_actually_do() {
        assert!(mode_prompt(PermissionMode::ReadOnly).contains("cannot modify"));
        assert!(mode_prompt(PermissionMode::Write).contains("create and edit"));
        assert!(mode_prompt(PermissionMode::Full).contains("shell commands"));
    }

    #[test]
    fn write_mode_admits_it_cannot_run_the_tests() {
        // The mode has no shell, so a claim of "verified" would be a lie.
        assert!(mode_prompt(PermissionMode::Write).contains("cannot run the tests"));
    }

    #[test]
    fn the_mode_suffix_is_appended_so_the_cached_prefix_stays_stable() {
        for mode in [PermissionMode::ReadOnly, PermissionMode::Write, PermissionMode::Full] {
            let full = format!("{SYSTEM_PROMPT}{}", mode_prompt(mode));
            assert!(
                full.starts_with(SYSTEM_PROMPT),
                "the cacheable prefix must come first for every mode"
            );
        }
    }

    #[test]
    fn adjacent_text_blocks_are_merged() {
        let mut turn = Turn {
            content: vec![
                Content::Text { text: "Hal".to_owned() },
                Content::Text { text: "lo".to_owned() },
            ],
            ..Turn::default()
        };
        turn.coalesce_text();

        assert_eq!(turn.content, vec![Content::Text { text: "Hallo".to_owned() }]);
    }

    #[test]
    fn merging_text_does_not_reorder_tool_calls() {
        let call = tc_core::ToolCall {
            id: "t1".to_owned(),
            name: "grep".to_owned(),
            input: serde_json::json!({}),
        };
        let mut turn = Turn {
            content: vec![
                Content::Text { text: "a".to_owned() },
                Content::ToolCall(call.clone()),
                Content::Text { text: "b".to_owned() },
                Content::Text { text: "c".to_owned() },
            ],
            ..Turn::default()
        };
        turn.coalesce_text();

        assert_eq!(turn.content.len(), 3);
        assert_eq!(turn.content[1], Content::ToolCall(call));
        assert_eq!(turn.content[2], Content::Text { text: "bc".to_owned() });
    }

    #[test]
    fn tool_calls_are_extracted_in_order() {
        let turn = Turn {
            content: vec![
                Content::ToolCall(tc_core::ToolCall {
                    id: "a".to_owned(),
                    name: "read_file".to_owned(),
                    input: serde_json::json!({}),
                }),
                Content::ToolCall(tc_core::ToolCall {
                    id: "b".to_owned(),
                    name: "grep".to_owned(),
                    input: serde_json::json!({}),
                }),
            ],
            ..Turn::default()
        };

        let calls = turn.tool_calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[1].name, "grep");
    }

    #[test]
    fn arguments_are_summarised_without_json_noise() {
        let summary = summarise(&serde_json::json!({ "path": "src/lib.rs" }));
        assert_eq!(summary, "path=src/lib.rs");
    }

    #[test]
    fn summarising_a_non_object_yields_an_empty_line() {
        assert_eq!(summarise(&serde_json::json!("scalar")), "");
    }

    #[test]
    fn a_huge_argument_is_clipped_in_the_transcript_summary() {
        let summary = summarise(&serde_json::json!({ "content": "x".repeat(5000) }));
        assert!(summary.len() < 300, "summary was {} bytes", summary.len());
        assert!(summary.contains("truncated"));
    }

    #[test]
    fn empty_project_instructions_add_nothing_to_the_prompt() {
        assert_eq!(instructions_section(""), "");
        assert_eq!(instructions_section("  \n "), "");
        assert_eq!(
            instructions_section("# Project instructions\nBe brief."),
            "# Project instructions\nBe brief."
        );
    }

    #[test]
    fn the_system_prompt_asks_for_plain_short_text_in_the_cli() {
        assert!(SYSTEM_PROMPT.contains("Output format (plain text for the CLI and TUI)"));
        assert!(SYSTEM_PROMPT.contains("do not\n  use ANSI escapes"));
        assert!(SYSTEM_PROMPT.contains("at most 78 characters"));
        assert!(SYSTEM_PROMPT.contains("Markdown\n  tables") || SYSTEM_PROMPT.contains("Markdown"));
        assert!(SYSTEM_PROMPT.contains("answer directly from your own knowledge"));
    }

    #[test]
    fn direct_conversation_prompts_are_detected_without_project_keywords() {
        for prompt in [
            "Write a short poem about the sea.",
            "hi",
            "Hello!",
            "Tell me a joke.",
            "Explain what recursion is.",
            "What is a monad?",
            "Schreib mir ein kurzes Gedicht über den Herbst.",
            "Was ist ein Monad?",
            "Translate 'good morning' to German.",
            "How does a TCP handshake work?",
            "Why is the sky blue?",
            "What is the capital of France?",
            "hi there!",
            "Thanks a lot.",
            "Who are you?",
        ] {
            assert!(is_direct_conversation(prompt), "expected direct conversation: {prompt}");
        }
        for prompt in [
            "Fix the bug in src/lib.rs",
            "write the docs guide",
            "use a missing subagent",
            "explain this error",
            "rewrite src/lib.rs",
            "write a function that sorts numbers",
            "run the tests",
            "read_file README.md",
            "schreibe die Datei um",
            "hello, please fix the build",
            "explain this",
            "What is wrong with the parser?",
            "Why does my app crash?",
            "Why is the login page broken?",
            "What is FooBar doing?",
            "Explain the borrow checker error.",
            "What does our parser return?",
            "How does this project work?",
            "Write a summary of our architecture.",
            "Write a migration for the users table.",
            "Hello, please add a button.",
            "hi, what is the parser doing?",
            "Thank you, now fix parse().",
            "Danke, jetzt füge einen Knopf hinzu.",
            "Was ist mit der Funktion los?",
            "Warum schlägt der Build fehl?",
            "Warum stürzt das Programm ab?",
            "Wie funktioniert unser Parser?",
            "What is wrong with the login?",
            "How do I fix the failing test?",
            "Can you check my code?",
            "Why does `parse()` fail?",
            "What is the parser doing?",
            "Is the build green?",
            "What is the main window doing?",
            "Schreib mir eine Zusammenfassung unseres Projekts.",
        ] {
            assert!(!is_direct_conversation(prompt), "expected project request: {prompt}");
        }
    }

    #[test]
    fn prompt_hook_context_keeps_tools_available() {
        let tools = ToolSet::read_only();
        let schemas: Vec<ToolSchema> = tools
            .tools()
            .iter()
            .map(|tool| ToolSchema {
                name: tool.name().to_owned(),
                description: tool.description().to_owned(),
                input_schema: tool.input_schema(),
            })
            .collect();
        let poem = Message::user("Write a short poem about the sea.");
        let session_context =
            Message::user("[SessionStart hook context]\nfollow the project style");
        assert!(
            tools_for_request(&schemas, &[session_context.clone(), poem.clone()]).is_empty(),
            "session-start context before the prompt does not hide tools for a poem"
        );
        let prompt_context = Message::user("[UserPromptSubmit hook context]\nchanged: src/lib.rs");
        assert_eq!(
            tools_for_request(&schemas, &[poem.clone(), prompt_context]).len(),
            schemas.len(),
            "prompt hook context can carry project facts and keeps tools"
        );
        let thread_message =
            Message::user("[Thread messages delivered to your inbox]\n- from a: need help");
        assert_eq!(
            tools_for_request(&schemas, &[poem, session_context, thread_message]).len(),
            schemas.len(),
            "thread messages keep tools available"
        );
    }

    #[test]
    fn direct_conversation_requests_omit_tool_schemas_and_code_requests_keep_them() {
        let tools = ToolSet::read_only();
        let schemas: Vec<ToolSchema> = tools
            .tools()
            .iter()
            .map(|tool| ToolSchema {
                name: tool.name().to_owned(),
                description: tool.description().to_owned(),
                input_schema: tool.input_schema(),
            })
            .collect();
        assert!(!schemas.is_empty());
        let schema_chars = tool_schema_chars(&schemas);
        let schema_tokens = estimate_tokens(schema_chars);
        println!("read-only schemas: {schema_chars} chars ~{schema_tokens} tokens");
        assert!(
            schema_tokens > 500,
            "tool schemas are a measurable part of the prompt: {schema_tokens} tokens"
        );

        let poem = [Message::user("Write a short poem about the sea.")];
        assert!(
            tools_for_request(&schemas, &poem).is_empty(),
            "a poem should not pay for tool schemas"
        );
        let code = [Message::user("Fix the bug in src/lib.rs")];
        assert_eq!(tools_for_request(&schemas, &code).len(), schemas.len());

        let after_tool = [
            Message::user("read src/lib.rs"),
            Message {
                role: Role::Assistant,
                content: vec![Content::ToolCall(tc_core::ToolCall {
                    id: "call-1".to_owned(),
                    name: "read_file".to_owned(),
                    input: serde_json::json!({"path": "src/lib.rs"}),
                })],
            },
            Message::tool_results(vec![ToolResult {
                call_id: "call-1".to_owned(),
                output: "fn main() {}".to_owned(),
                is_error: false,
            }]),
            Message::user("Write a short poem about the sea."),
        ];
        assert_eq!(
            tools_for_request(&schemas, &after_tool).len(),
            schemas.len(),
            "tool activity in history keeps tools available"
        );
    }
}
