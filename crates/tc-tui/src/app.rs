//! Application state.
//!
//! Deliberately free of `ratatui` and `crossterm` types so that the state machine
//! can be unit-tested without a terminal. Rendering reads this; it never owns it.

use std::fmt::Write as _;
use std::path::PathBuf;
use tc_agent::{AgentEvent, ApprovalRequest, FinishReason, PermissionMode, Proof, Question};
use tc_config::theme::ThemeEntry;
use tc_config::{
    BootConfig, Budget, ContextConfig, Limits, LspConfig, ModelsConfig, RepairConfig,
    SecurityConfig, ThemeConfig, UiConfig,
};
use tc_tools::{TodoItem, TodoStatus};

use tc_core::{Cost, Price, Usage};

/// A change waiting for the user's decision.
///
/// Held as plain data so the state machine stays testable; the channel that
/// delivers the answer lives in the event loop, not here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingApproval {
    /// What the agent proposes to do.
    pub request: ApprovalRequest,
    /// Lines scrolled within the diff, for changes taller than the modal.
    pub scroll: u16,
    /// Per-hunk decisions for the split-diff review (all accepted by default).
    pub hunk_accept: Vec<bool>,
    /// Hunk currently highlighted in the split review.
    pub selected_hunk: usize,
}

/// What a minimap marker stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerKind {
    /// A user turn.
    Turn,
    /// A file-changing tool call.
    Change,
    /// A failed tool call or check.
    Failure,
    /// A pending approval.
    Approval,
}

/// One right-edge minimap marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinimapMarker {
    /// Index into the transcript entries (or the next index for approvals).
    pub entry_index: usize,
    /// What the marker means.
    pub kind: MarkerKind,
    /// Short label for the jump notice and tests.
    pub label: String,
}

/// One selectable event in the proof timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineItem {
    /// Short label shown on the timeline.
    pub label: String,
    /// Detail shown when selected.
    pub detail: String,
}

/// State of the interactive proof timeline.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineState {
    /// Events in order.
    pub items: Vec<TimelineItem>,
    /// Highlighted event.
    pub selected: usize,
}

/// What selecting a palette entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    /// Put this slash command in the input and run it.
    Command(String),
    /// Toggle focus mode.
    Focus,
    /// Toggle accessible mode.
    Accessible,
    /// Open the proof timeline.
    Timeline,
    /// Open the error drawer.
    ErrorDrawer,
    /// Open the worktree switcher.
    Worktrees,
    /// Open the budget editor.
    Budget,
    /// Open the split diff review.
    DiffReview,
}

/// One entry in the Ctrl+P workflow palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    /// Command or action name.
    pub name: String,
    /// What it does.
    pub description: String,
    /// Key hint.
    pub hint: String,
    /// Slash command or internal action.
    pub action: PaletteAction,
}

/// State of the fuzzy workflow palette.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandPaletteState {
    /// Current query.
    pub query: String,
    /// Ranked entries.
    pub entries: Vec<PaletteEntry>,
    /// Highlighted row.
    pub selected: usize,
}

/// State of the visual worktree switcher.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorktreeSwitcherState {
    /// Worktrees reported by git.
    pub entries: Vec<crate::labs::WorktreeEntry>,
    /// Highlighted row.
    pub selected: usize,
}

/// State of the inline error explanation drawer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ErrorDrawerState {
    /// What failed.
    pub title: String,
    /// First error-looking line.
    pub first_error: String,
    /// Likely file:line locations.
    pub locations: Vec<String>,
    /// Related LSP diagnostics or check detail.
    pub related: Vec<String>,
    /// Retry guidance (still needs approval).
    pub retry_hint: String,
}

/// State of the interactive split-diff review.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffReviewState {
    /// Parsed files and hunks.
    pub files: Vec<crate::labs::DiffFile>,
    /// Accepted flags per file, parallel to each file's hunks.
    pub accepted: Vec<Vec<bool>>,
    /// Flat index of the highlighted hunk.
    pub selected: usize,
    /// True after the first apply press, waiting for confirmation.
    pub confirm_pending: bool,
    /// Remaining-risk summary.
    pub summary: String,
}

/// How a tool call is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    /// Still running.
    Running,
    /// Finished successfully.
    Done,
    /// Failed. The model sees the error and usually recovers, so this is
    /// informational rather than fatal.
    Failed,
}

/// One entry in the visible transcript.
///
/// Tool activity is a first-class entry rather than a hidden detail: showing what
/// the agent read, and when, is the transparency the whole project is premised on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Something the user typed.
    User(String),
    /// Text from the model.
    Assistant(String),
    /// What a run was observed to do.
    Proof(Proof),
    /// A tool the agent ran.
    Tool {
        /// Tool name.
        tool: String,
        /// One-line rendering of the arguments.
        summary: String,
        /// How it is going.
        state: ToolState,
    },
}

/// What pressing Enter asked for.
///
/// Slash commands are handled here rather than sent to the model: undo is a
/// local operation on the filesystem, and paying a model turn to trigger it
/// would be both slower and less reliable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submission {
    /// Send this to the model.
    Prompt(String),
    /// Undo the most recent change true-code made.
    Undo,
    /// Write a summary of this session to a file.
    Handoff,
    /// Show the available commands.
    Help,
    /// Switch model, or list the candidates when no id was given.
    Model(Option<String>),
    /// Summarise the conversation so far to make room for more.
    Compact,
    /// Open the About screen.
    About,
    /// Open the settings screen.
    Settings,
    /// Switch theme by name, or list the available themes when no name was given.
    Theme(Option<String>),
    /// Start a fresh conversation in this window.
    New,
    /// Empty the visible transcript; the session log keeps everything.
    Clear,
    /// Show model, mode, cwd, effort, context and cost.
    Status,
    /// Show the reasoning effort, or switch it with a level name.
    Effort(Option<String>),
    /// Write the visible transcript to a markdown file.
    Export,
    /// Write a starter constraints file.
    Init,
    /// List the saved sessions for this project.
    Sessions,
    /// Show spend totals and the last days, or reset the ledger.
    Spent(Option<String>),
    /// Show or change the spending limits.
    Limit(Option<String>),
    /// Open the saved-chat picker, or load a chat by id.
    Chats(Option<String>),
    /// Show the most recent recorded errors.
    Logs,
    /// List the subagents available to the subagent tool.
    Agents,
    /// Show what is currently in the model's context.
    Context,
    /// Governed memory: list, prompt, add, forget, decay or export.
    Memory(Option<String>),
    /// Show or test project permission rules.
    Permissions(Option<String>),
    /// List local language servers.
    Lsp,
    /// Run the bounded check-and-repair loop.
    Fix(Option<String>),
    /// Review the current diff read-only.
    Review(Option<String>),
    /// Write a proof report for the current session.
    Report(Option<String>),
    /// Show persistent subagent threads and their status.
    Threads,
    /// Show experimental Labs features and their stance.
    Labs,
    /// Show deployment providers and the dry-run plan.
    Deploy(Option<String>),
    /// List configured hooks from TOML, settings.json and plugins.
    Hooks,
    /// List configured MCP servers.
    Mcp,
    /// List available skills.
    Skills,
    /// List discovered plugins.
    Plugins,
    /// Run a read-only git inspection action.
    Git(Option<String>),
    /// Open the split-diff review for uncommitted changes.
    DiffReview,
    /// Toggle theme-aware focus mode.
    Focus,
    /// Toggle accessible mode.
    Accessible,
    /// Open the proof timeline.
    Timeline,
    /// Open the error drawer.
    ErrorDrawer,
    /// Open the worktree switcher.
    Worktrees,
    /// Open the session budget editor.
    BudgetEditor,
    /// Leave the TUI.
    Quit,
}

/// Tabs of the About screen, in display order.
pub const ABOUT_TABS: [&str; 4] = ["About", "Developer", "Licenses", "Update"];

/// State of the About screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AboutState {
    /// Index into [`ABOUT_TABS`].
    pub tab: usize,
    /// Lines scrolled down inside the active tab.
    pub scroll: u16,
}

/// Tabs of the settings screen, in display order.
pub const SETTINGS_TABS: [&str; 11] = [
    "Theme", "Colors", "Style", "Boot", "Chat", "Spend", "Models", "Context", "LSP", "Security",
    "Repair",
];

/// Model routing rows the Models tab edits, in display order.
pub const MODEL_FIELDS: [&str; 4] = ["explore", "edit", "compact", "decision"];

/// Context rows the Context tab edits, in display order.
pub const CONTEXT_FIELDS: [&str; 2] = ["repo_map", "max_files"];

/// LSP rows the LSP tab edits, in display order.
pub const LSP_FIELDS: [&str; 2] = ["enabled", "timeout_ms"];

/// Security rows the Security tab edits, in display order.
pub const SECURITY_FIELDS: [&str; 1] = ["redact_secrets"];

/// Repair rows the Repair tab edits, in display order.
pub const REPAIR_FIELDS: [&str; 1] = ["attempts"];

/// Colour fields the Colors tab edits, in display order.
pub const COLOR_FIELDS: [&str; 12] = [
    "accent",
    "accent_alt",
    "mint",
    "warn",
    "danger",
    "text",
    "muted",
    "border",
    "surface",
    "on_accent",
    "background",
    "logo",
];

/// Style rows the Style tab edits, in display order.
pub const STYLE_FIELDS: [&str; 6] =
    ["border_style", "glyphs", "bold", "italic", "logo_style", "font"];

/// Chat rows the Chat tab edits, in display order.
pub const CHAT_FIELDS: [&str; 5] = ["detail", "loader", "loader_style", "timestamps", "tool_args"];

/// Spend rows the Spend tab edits, in display order.
pub const SPEND_FIELDS: [&str; 4] =
    ["session_limit", "daily_limit", "monthly_limit", "warn_percent"];

/// Boot rows the Boot tab edits, in display order.
pub const BOOT_FIELDS: [&str; 4] = ["enabled", "animation", "duration", "skip_on_key"];

/// Durations offered by the Boot tab, in milliseconds.
pub const BOOT_DURATIONS: [u64; 4] = [600, 1100, 2000, 3200];

/// State of the settings screen.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsState {
    /// Index into [`SETTINGS_TABS`].
    pub tab: usize,
    /// Selected row inside the active tab.
    pub selected: usize,
    /// Text being typed while a row is in edit mode (colour, spend field).
    pub editing: Option<String>,
    /// True right after a numeric editor opens: the first typed character
    /// replaces the prefilled value instead of appending to it.
    pub edit_replace: bool,
    /// Every selectable theme, loaded when the screen opens.
    pub themes: Vec<ThemeEntry>,
    /// Working copy of the theme, previewed live.
    pub draft: ThemeConfig,
    /// Working copy of the boot settings.
    pub boot: BootConfig,
    /// Working copy of the chat-window settings.
    pub ui: UiConfig,
    /// Working copy of the session budget.
    pub budget: Budget,
    /// Working copy of the daily and monthly limits.
    pub limits: Limits,
    /// Working copy of per-role model routing.
    pub models: ModelsConfig,
    /// Working copy of repository-map and context settings.
    pub context: ContextConfig,
    /// Working copy of LSP diagnostics settings.
    pub lsp: LspConfig,
    /// Working copy of secret-redaction settings.
    pub security: SecurityConfig,
    /// Working copy of repair-loop settings.
    pub repair: RepairConfig,
    /// Set when a committed change should be written to the user config.
    pub persist: bool,
    /// Number of rows in the active tab.
    pub scroll: u16,
    /// Project directory, so custom theme files resolve in the preview.
    pub cwd: PathBuf,
}

impl SettingsState {
    /// Number of rows in the active tab.
    #[must_use]
    pub fn row_count(&self) -> usize {
        match self.tab {
            0 => self.themes.len().max(1),
            1 => COLOR_FIELDS.len(),
            2 => STYLE_FIELDS.len(),
            3 => BOOT_FIELDS.len(),
            4 => CHAT_FIELDS.len(),
            5 => SPEND_FIELDS.len(),
            6 => MODEL_FIELDS.len(),
            7 => CONTEXT_FIELDS.len(),
            8 => LSP_FIELDS.len(),
            9 => SECURITY_FIELDS.len(),
            _ => REPAIR_FIELDS.len(),
        }
    }
}

/// Values committed by the settings screen, ready to be written to the user config.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsPersist {
    /// Theme configuration with colour and style edits.
    pub theme: ThemeConfig,
    /// Boot intro configuration.
    pub boot: BootConfig,
    /// Chat-window configuration.
    pub ui: UiConfig,
    /// Session budget with limit edits.
    pub budget: Budget,
    /// Daily and monthly limits with edits.
    pub limits: Limits,
    /// Per-role model routing with edits.
    pub models: ModelsConfig,
    /// Context settings with edits.
    pub context: ContextConfig,
    /// LSP settings with edits.
    pub lsp: LspConfig,
    /// Security settings with edits.
    pub security: SecurityConfig,
    /// Repair settings with edits.
    pub repair: RepairConfig,
}

/// State of the saved-chat picker.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatPickerState {
    /// Chats found on disk, newest first.
    pub chats: Vec<crate::chats::ChatSummary>,
    /// Highlighted row.
    pub selected: usize,
}

/// State of the `/model` picker.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPickerState {
    /// Provider the choices belong to.
    pub provider: String,
    /// Model choices, already filtered.
    pub choices: Vec<crate::models::ModelChoice>,
    /// Highlighted row.
    pub selected: usize,
}

/// What the app is currently doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Waiting for input.
    Idle,
    /// A turn is in flight; `Esc` aborts it.
    Working,
    /// The budget is exhausted; no further turns are started.
    BudgetExhausted,
}

/// Complete UI state.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct App {
    /// Visible conversation.
    pub entries: Vec<Entry>,
    /// Local `HH:MM` timestamp for each entry, parallel to [`Self::entries`].
    pub entry_times: Vec<String>,
    /// Current input line.
    pub input: String,
    /// Cursor position within [`Self::input`], as a byte index.
    pub cursor: usize,
    /// Selection anchor in [`Self::input`], when a selection is active.
    pub selection: Option<usize>,
    /// Highlighted row in the slash-command suggestion popup.
    pub completion_selected: usize,
    /// True after Esc dismissed the suggestion popup until the input changes.
    pub completion_dismissed: bool,
    /// Earlier prompts, oldest first, for Up/Down recall.
    pub history: Vec<String>,
    /// Position while browsing [`Self::history`].
    history_index: Option<usize>,
    /// The draft that was in the input before history browsing started.
    history_draft: String,
    /// Reasoning / effort level shown in the status bar and sent to the agent.
    pub effort: tc_config::Effort,
    /// Chat-window preferences (detail level, loader, timestamps).
    pub ui: UiConfig,
    /// Daily and monthly spending limits.
    pub limits: Limits,
    /// Provider id of the active model, for `/model` suggestions.
    pub provider: String,
    /// Frame counter for animations; advances on every frame tick.
    pub tick: u64,
    /// The saved-chat picker, when it is open.
    pub chats: Option<ChatPickerState>,
    /// The model picker, when it is open.
    pub model_picker: Option<ModelPickerState>,
    /// What the app is doing right now.
    pub status: Status,
    /// Model identifier shown in the status bar.
    pub model: String,
    /// Context window of the active model, in tokens.
    pub context_window: u32,
    /// Price of the active model.
    pub price: Price,
    /// Accumulated token usage for the session (all turns, for cost totals).
    pub usage: Usage,
    /// Prompt tokens reported for the most recent completed turn. This is what
    /// currently occupies the context window; `usage` is the session sum and
    /// must never be used for the context gauge.
    pub last_context_tokens: u32,
    /// Accumulated cost for the session.
    pub cost: Cost,
    /// Spending limits.
    pub budget: Budget,
    /// Lines scrolled up from the bottom of the transcript.
    pub scroll: u16,
    /// A message to show in place of the hint line, e.g. an error.
    pub notice: Option<String>,
    /// What the agent is allowed to do this session.
    pub mode: PermissionMode,
    /// How many project rules are being checked, for the status bar.
    pub rules: usize,
    /// A change waiting for confirmation. While set, it owns the keyboard.
    pub pending: Option<PendingApproval>,
    /// A comprehension question waiting for an answer.
    pub question: Option<Question>,
    /// Set once the user asked to quit.
    pub should_quit: bool,
    /// Prompts loaded from `.truecode/commands/`.
    pub commands: Vec<tc_agent::UserCommand>,
    /// The model's plan for the current task, if it wrote one down.
    pub plan: Vec<TodoItem>,
    /// The About screen, when it is open. While set, it owns the keyboard.
    pub about: Option<AboutState>,
    /// The settings screen, when it is open. While set, it owns the keyboard.
    pub settings: Option<SettingsState>,
    /// Project directory, used to resolve custom theme files.
    pub cwd: PathBuf,
    /// Theme as configured, kept in sync with committed settings changes.
    pub theme_config: ThemeConfig,
    /// Boot settings as configured.
    pub boot_config: BootConfig,
    /// Model routing as configured.
    pub models: ModelsConfig,
    /// Context settings as configured.
    pub context: ContextConfig,
    /// LSP settings as configured.
    pub lsp: LspConfig,
    /// Security settings as configured.
    pub security: SecurityConfig,
    /// Repair settings as configured.
    pub repair: RepairConfig,
    /// Enabled Labs ids for this session (all TUI Labs features are gated).
    pub labs_enabled: Vec<String>,
    /// Focus mode: dims history while keeping the active prompt and proof.
    pub focus_mode: bool,
    /// Accessible mode: ASCII glyphs, text labels, reduced motion, linear view.
    pub accessible_mode: bool,
    /// Cost of each completed turn, for the heat bar and projection.
    pub turn_costs: Vec<f64>,
    /// Highlighted minimap marker.
    pub minimap_focus: Option<usize>,
    /// Approval requests waiting behind the one on screen.
    pub queued_approvals: Vec<ApprovalRequest>,
    /// Proof timeline modal.
    pub timeline: Option<TimelineState>,
    /// Ctrl+P workflow palette.
    pub palette: Option<CommandPaletteState>,
    /// Worktree switcher modal.
    pub worktrees: Option<WorktreeSwitcherState>,
    /// Inline error drawer.
    pub error_drawer: Option<ErrorDrawerState>,
    /// Split-diff review modal.
    pub diff_review: Option<DiffReviewState>,
    /// Session budget text editor.
    pub budget_editor: Option<String>,
    /// First typed character replaces the prefilled budget value.
    pub budget_editor_replace: bool,
    /// Shared live-settings slot so `/settings` changes reach a busy agent
    /// before its next model request.
    pub live_settings: Option<std::sync::Arc<std::sync::Mutex<Option<tc_agent::LiveSettings>>>>,
    /// Fallback slot for tests that apply settings without an attached agent.
    pub pending_live_settings: Option<tc_agent::LiveSettings>,
}

impl App {
    /// Creates an app for the given model.
    #[must_use]
    pub fn new(
        model: String,
        context_window: u32,
        price: Price,
        budget: Budget,
        mode: PermissionMode,
        rules: usize,
    ) -> Self {
        Self {
            mode,
            rules,
            pending: None,
            question: None,
            entries: Vec::new(),
            entry_times: Vec::new(),
            input: String::new(),
            cursor: 0,
            selection: None,
            completion_selected: 0,
            completion_dismissed: false,
            history: Vec::new(),
            history_index: None,
            history_draft: String::new(),
            effort: tc_config::Effort::Off,
            ui: UiConfig::default(),
            limits: Limits::default(),
            provider: String::new(),
            tick: 0,
            chats: None,
            model_picker: None,
            status: Status::Idle,
            model,
            context_window,
            price,
            usage: Usage::default(),
            last_context_tokens: 0,
            cost: Cost::default(),
            budget,
            scroll: 0,
            notice: None,
            should_quit: false,
            commands: Vec::new(),
            plan: Vec::new(),
            about: None,
            settings: None,
            cwd: PathBuf::from("."),
            theme_config: ThemeConfig::default(),
            boot_config: BootConfig::default(),
            models: ModelsConfig::default(),
            context: ContextConfig::default(),
            lsp: LspConfig::default(),
            security: SecurityConfig::default(),
            repair: RepairConfig::default(),
            labs_enabled: Vec::new(),
            focus_mode: false,
            accessible_mode: false,
            turn_costs: Vec::new(),
            minimap_focus: None,
            queued_approvals: Vec::new(),
            timeline: None,
            palette: None,
            worktrees: None,
            error_drawer: None,
            diff_review: None,
            budget_editor: None,
            budget_editor_replace: false,
            live_settings: None,
            pending_live_settings: None,
        }
    }

    /// Whether an opt-in Labs feature is enabled for this session.
    #[must_use]
    pub fn lab_enabled(&self, id: &str) -> bool {
        self.labs_enabled.iter().any(|item| item.eq_ignore_ascii_case(id))
    }

    /// Enables a Labs feature in the in-memory state (used by config and tests).
    pub fn enable_lab(&mut self, id: &str) {
        if !self.lab_enabled(id) {
            self.labs_enabled.push(id.to_owned());
        }
    }

    /// Compact Labs state for the TUI sidebar: count plus active feature ids.
    #[must_use]
    pub fn labs_status_line(&self) -> String {
        let active = tc_config::labs::enabled_features(&self.labs_enabled);
        let total = tc_config::labs::FEATURES.len();
        if active.is_empty() {
            return format!("0/{total} active");
        }
        let shown: Vec<&str> = active.iter().take(3).map(|feature| feature.id).collect();
        let extra = active.len().saturating_sub(shown.len());
        let suffix = if extra > 0 { format!(" +{extra}") } else { String::new() };
        format!("{}/{total}: {}{suffix}", active.len(), shown.join(", "))
    }

    /// Full `/labs` report with active state and every running-agent intervention.
    #[must_use]
    pub fn labs_report(&self) -> String {
        let status = tc_config::labs::describe_status(&self.labs_enabled);
        let active = tc_config::labs::enabled_features(&self.labs_enabled);
        let mut out = String::from("Labs in this session:\n");
        if active.is_empty() {
            out.push_str("  No Labs feature is active; the running agent is unchanged.\n\n");
        } else {
            for feature in active {
                let _ = writeln!(
                    out,
                    "  [ON] {}: {}",
                    feature.id,
                    tc_config::labs::intervention(feature.id)
                );
            }
            out.push('\n');
        }
        out.push_str(&status);
        out.push_str(
            "\nLabs features are experimental and may be unstable or unsuitable for \
             production-critical work. They are off by default; opt in per project with \
             `truecode labs enable <id>` (or [labs] in .truecode/config.toml).",
        );
        out
    }

    /// Resets the suggestion highlight and dismissal after any input edit.
    fn reset_completion_state(&mut self) {
        self.completion_selected = 0;
        self.completion_dismissed = false;
    }

    /// Whether the accessible glyph/text mode should override presentation.
    #[must_use]
    pub fn ascii_ui(&self) -> bool {
        self.accessible_mode || crate::theme::active().is_ascii()
    }

    /// Applies one event from the agent.
    pub fn apply(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Started { model } => {
                self.model = model;
                self.status = Status::Working;
            }

            AgentEvent::Text { text } => self.append_assistant_text(&text),

            AgentEvent::ToolStarted { tool, summary } => {
                self.push_entry(Entry::Tool { tool, summary, state: ToolState::Running });
            }

            AgentEvent::ToolFinished { tool, is_error } => {
                self.finish_tool(&tool, is_error);
            }

            AgentEvent::ToolDeclined { tool, summary } => {
                // Recorded in the transcript, not just dismissed: what you refused
                // is part of the session's history.
                self.push_entry(Entry::Tool {
                    tool,
                    summary: format!("declined — {summary}"),
                    state: ToolState::Failed,
                });
            }

            AgentEvent::TurnCompleted { usage, cost } => {
                // The latest request's prompt size, not the session total: the
                // cumulative input keeps growing across turns and is not a
                // share of the context window.
                if usage.total_input() > 0 {
                    self.last_context_tokens = usage.total_input();
                }
                self.usage = self.usage.saturating_add(usage);
                self.cost = self.cost.add(cost);
                self.turn_costs.push(cost.usd);
            }

            AgentEvent::Proven { proof } => self.push_entry(Entry::Proof(proof)),

            AgentEvent::Plan { todos } => self.plan = todos,

            AgentEvent::Asked { question } => self.question = Some(*question),

            AgentEvent::Finished { reason } => self.finish(&reason),

            AgentEvent::Notice { text } => self.note(text),

            AgentEvent::Failed { message } => {
                self.status = Status::Idle;
                self.notice = Some(message);
            }
        }
    }

    /// Appends streamed text to the current assistant entry, or starts one.
    fn append_assistant_text(&mut self, text: &str) {
        match self.entries.last_mut() {
            Some(Entry::Assistant(existing)) => existing.push_str(text),
            _ => self.push_entry(Entry::Assistant(text.to_owned())),
        }
    }

    /// Marks the most recent running instance of `tool` as finished.
    ///
    /// Searches from the back because parallel tool calls can be in flight at
    /// once, and the newest matching one is the one that just reported.
    fn finish_tool(&mut self, tool: &str, is_error: bool) {
        let state = if is_error { ToolState::Failed } else { ToolState::Done };
        for entry in self.entries.iter_mut().rev() {
            if let Entry::Tool { tool: name, state: existing, .. } = entry
                && name == tool
                && *existing == ToolState::Running
            {
                *existing = state;
                return;
            }
        }
    }

    /// Closes out a run.
    fn finish(&mut self, reason: &FinishReason) {
        self.status = if *reason == FinishReason::BudgetExhausted
            || self.budget.is_exhausted(self.cost.usd)
        {
            Status::BudgetExhausted
        } else {
            Status::Idle
        };

        // "Done." is the expected outcome and does not need announcing; every
        // other reason tells the user something they need to act on.
        self.notice = match reason {
            FinishReason::Completed => None,
            other => Some(other.message()),
        };
    }

    /// Records that the user aborted the run.
    pub fn abort(&mut self) {
        if self.status == Status::Working {
            self.status = Status::Idle;
            self.notice = Some("Aborted.".to_owned());
            for entry in &mut self.entries {
                if let Entry::Tool { state, .. } = entry
                    && *state == ToolState::Running
                {
                    *state = ToolState::Failed;
                }
            }
        }
    }

    /// Shows a change and waits for a decision.
    pub fn ask(&mut self, request: ApprovalRequest) {
        let hunk_count = match &request.effect {
            tc_agent::Effect::Write(diff) => crate::labs::hunks_from_file_diff(&diff.text).len(),
            _ => 0,
        };
        self.pending = Some(PendingApproval {
            request,
            scroll: 0,
            hunk_accept: vec![true; hunk_count],
            selected_hunk: 0,
        });
    }

    /// Clears the pending change once it has been decided.
    pub fn clear_pending(&mut self) {
        self.pending = None;
    }

    /// Toggles one hunk in the pending split-diff review.
    pub fn pending_toggle_hunk(&mut self, index: usize) -> bool {
        let Some(pending) = &mut self.pending else {
            return false;
        };
        let Some(flag) = pending.hunk_accept.get_mut(index) else {
            return false;
        };
        *flag = !*flag;
        true
    }

    /// Whether every hunk in the pending diff is accepted.
    #[must_use]
    pub fn pending_all_accepted(&self) -> bool {
        self.pending.as_ref().is_none_or(|pending| pending.hunk_accept.iter().all(|flag| *flag))
    }

    /// Moves the highlighted pending hunk by `delta`.
    pub fn pending_move_hunk(&mut self, delta: isize) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        let count = pending.hunk_accept.len();
        if count == 0 {
            return;
        }
        let current = isize::try_from(pending.selected_hunk).unwrap_or(0);
        let max = isize::try_from(count - 1).unwrap_or(0);
        pending.selected_hunk = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
    }

    /// Appends a request to the approval queue.
    pub fn queue_approval(&mut self, request: ApprovalRequest) {
        self.queued_approvals.push(request);
    }

    /// Removes and returns the next queued approval.
    pub fn pop_queued_approval(&mut self) -> Option<ApprovalRequest> {
        if self.queued_approvals.is_empty() { None } else { Some(self.queued_approvals.remove(0)) }
    }

    /// Approval queue labels grouped by tool for the queue view.
    #[must_use]
    pub fn approval_queue_summary(&self) -> String {
        let mut items: Vec<(String, String)> = self
            .queued_approvals
            .iter()
            .map(|request| (request.tool.clone(), request.summary()))
            .collect();
        if let Some(pending) = &self.pending {
            items.insert(0, (pending.request.tool.clone(), pending.request.summary()));
        }
        let groups = crate::labs::group_by_task(&items);
        if groups.is_empty() {
            return String::new();
        }
        let mut out = String::from("Approval queue (one decision at a time):\n");
        for (group, labels) in groups {
            let _ = writeln!(out, "  [{group}]");
            for label in labels {
                let _ = writeln!(out, "    - {label}");
            }
        }
        out
    }

    /// Right-edge minimap markers for turns, changes, failures and approvals.
    #[must_use]
    pub fn minimap_markers(&self) -> Vec<MinimapMarker> {
        let mut markers = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            match entry {
                Entry::User(_) => markers.push(MinimapMarker {
                    entry_index: index,
                    kind: MarkerKind::Turn,
                    label: format!("turn {}", index + 1),
                }),
                Entry::Tool { tool, state, .. } => {
                    if *state == ToolState::Failed {
                        markers.push(MinimapMarker {
                            entry_index: index,
                            kind: MarkerKind::Failure,
                            label: format!("failed {tool}"),
                        });
                    } else if matches!(tool.as_str(), "write_file" | "patch" | "multi_edit")
                        && *state == ToolState::Done
                    {
                        markers.push(MinimapMarker {
                            entry_index: index,
                            kind: MarkerKind::Change,
                            label: format!("changed via {tool}"),
                        });
                    }
                }
                Entry::Proof(proof) => {
                    if proof.checks.iter().any(|check| !check.passed())
                        || proof.diagnostics.iter().any(|diag| diag.errors() > 0)
                    {
                        markers.push(MinimapMarker {
                            entry_index: index,
                            kind: MarkerKind::Failure,
                            label: "proof failure".to_owned(),
                        });
                    }
                }
                Entry::Assistant(_) => {}
            }
        }
        if self.pending.is_some() {
            markers.push(MinimapMarker {
                entry_index: self.entries.len(),
                kind: MarkerKind::Approval,
                label: "pending approval".to_owned(),
            });
        }
        markers
    }

    /// Jumps to the next/previous minimap marker and scrolls approximately to it.
    pub fn minimap_jump(&mut self, delta: isize) -> Option<MinimapMarker> {
        if !self.lab_enabled("transcript-minimap") {
            return None;
        }
        let markers = self.minimap_markers();
        if markers.is_empty() {
            return None;
        }
        let next = match (self.minimap_focus, delta >= 0) {
            (None, true) => 0,
            (None, false) => markers.len() - 1,
            (Some(index), true) => (index + 1).min(markers.len() - 1),
            (Some(index), false) => index.saturating_sub(1),
        };
        let marker = markers[next].clone();
        self.minimap_focus = Some(next);
        let distance = self.entries.len().saturating_sub(marker.entry_index);
        self.scroll = u16::try_from(distance.saturating_mul(2)).unwrap_or(u16::MAX);
        self.notice = Some(format!("Minimap: {}", marker.label));
        Some(marker)
    }

    /// Toggles focus mode when its Labs feature is enabled.
    pub fn toggle_focus(&mut self) -> bool {
        if !self.lab_enabled("focus-mode") {
            return false;
        }
        self.focus_mode = !self.focus_mode;
        self.notice = Some(
            if self.focus_mode {
                "Focus mode on: history dimmed; approvals and warnings stay visible."
            } else {
                "Focus mode off."
            }
            .to_owned(),
        );
        true
    }

    /// Toggles accessible mode when its Labs feature is enabled.
    pub fn toggle_accessible(&mut self) -> bool {
        if !self.lab_enabled("accessible-mode") {
            return false;
        }
        self.accessible_mode = !self.accessible_mode;
        self.notice = Some(
            if self.accessible_mode {
                "Accessible mode on: ASCII glyphs, text labels, reduced motion, linear output."
            } else {
                "Accessible mode off."
            }
            .to_owned(),
        );
        true
    }

    /// Builds timeline events from the current transcript and proof data.
    #[must_use]
    pub fn timeline_items(&self) -> Vec<TimelineItem> {
        let mut items = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            match entry {
                Entry::User(text) => items.push(TimelineItem {
                    label: format!("turn {}", index + 1),
                    detail: format!("You: {}", shorten_text(text, 300)),
                }),
                Entry::Assistant(text) => items.push(TimelineItem {
                    label: "response".to_owned(),
                    detail: format!("true-code: {}", shorten_text(text, 300)),
                }),
                Entry::Tool { tool, summary, state } => {
                    if *state != ToolState::Running {
                        items.push(TimelineItem {
                            label: format!("{tool} ({state:?})"),
                            detail: summary.clone(),
                        });
                    }
                }
                Entry::Proof(proof) => {
                    for path in &proof.changed {
                        items.push(TimelineItem {
                            label: format!("changed {path}"),
                            detail: "File change recorded in the proof panel.".to_owned(),
                        });
                    }
                    for check in &proof.checks {
                        items.push(TimelineItem {
                            label: format!(
                                "check {} exit {}",
                                if check.passed() { "ok" } else { "FAILED" },
                                check.exit_code
                            ),
                            detail: format!(
                                "Command: {}\nExit code: {}",
                                check.command, check.exit_code
                            ),
                        });
                    }
                    for diagnostics in &proof.diagnostics {
                        items.push(TimelineItem {
                            label: format!("lsp {} ({})", diagnostics.path, diagnostics.counts()),
                            detail: diagnostics.summary(),
                        });
                    }
                }
            }
        }
        items
    }

    /// Opens the read-only proof timeline modal.
    pub fn open_timeline(&mut self) -> bool {
        if !self.lab_enabled("proof-timeline") {
            return false;
        }
        let items = self.timeline_items();
        self.timeline = Some(TimelineState { selected: items.len().saturating_sub(1), items });
        true
    }

    /// Closes the proof timeline modal.
    pub fn close_timeline(&mut self) {
        self.timeline = None;
    }

    /// Moves the timeline selection by `delta`.
    pub fn timeline_move(&mut self, delta: isize) {
        if let Some(state) = &mut self.timeline {
            let count = state.items.len();
            if count == 0 {
                return;
            }
            let current = isize::try_from(state.selected).unwrap_or(0);
            let max = isize::try_from(count - 1).unwrap_or(0);
            state.selected = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
        }
    }

    /// Builds palette entries from built-in commands, user commands and Labs.
    #[must_use]
    pub fn palette_entries(&self) -> Vec<PaletteEntry> {
        let mut entries: Vec<PaletteEntry> = self
            .completions_all()
            .into_iter()
            .map(|(name, description)| PaletteEntry {
                hint: "Enter".to_owned(),
                action: PaletteAction::Command(name.clone()),
                name,
                description,
            })
            .collect();
        let labs: &[(&str, &str, PaletteAction, &str)] = &[
            (
                "Split diff review",
                "accept or reject hunks; rejected hunks stay unapplied",
                PaletteAction::DiffReview,
                "/diff-review",
            ),
            (
                "Focus mode",
                "dim history; keep approvals and proof visible",
                PaletteAction::Focus,
                "F6",
            ),
            (
                "Proof timeline",
                "review edits, checks and diagnostics in order",
                PaletteAction::Timeline,
                "F7",
            ),
            (
                "Accessible mode",
                "ASCII glyphs, text labels, reduced motion",
                PaletteAction::Accessible,
                "F8",
            ),
            (
                "Error drawer",
                "first error, likely locations and retry hint",
                PaletteAction::ErrorDrawer,
                "F9",
            ),
            (
                "Worktree switcher",
                "switch working context between git worktrees",
                PaletteAction::Worktrees,
                "F10",
            ),
            ("Budget editor", "edit the session spend limit", PaletteAction::Budget, "F5"),
        ];
        for (name, description, action, hint) in labs {
            let id = match action {
                PaletteAction::DiffReview => Some("split-diff"),
                PaletteAction::Focus => Some("focus-mode"),
                PaletteAction::Timeline => Some("proof-timeline"),
                PaletteAction::Accessible => Some("accessible-mode"),
                PaletteAction::ErrorDrawer => Some("error-drawer"),
                PaletteAction::Worktrees => Some("worktree-switcher"),
                PaletteAction::Budget => Some("cost-heatbar"),
                PaletteAction::Command(_) => None,
            };
            if id.is_some_and(|id| self.lab_enabled(id)) {
                entries.push(PaletteEntry {
                    name: (*name).to_owned(),
                    description: (*description).to_owned(),
                    hint: (*hint).to_owned(),
                    action: action.clone(),
                });
            }
        }
        entries
    }

    /// Opens the Ctrl+P workflow palette.
    pub fn open_palette(&mut self) -> bool {
        if !self.lab_enabled("workflow-palette") {
            return false;
        }
        self.palette = Some(CommandPaletteState::default());
        self.refresh_palette();
        true
    }

    /// Recomputes palette entries for the current query.
    pub fn refresh_palette(&mut self) {
        let all = self.palette_entries();
        let query = self.palette.as_ref().map(|state| state.query.clone()).unwrap_or_default();
        let ranked: Vec<(String, String)> =
            all.iter().map(|entry| (entry.name.clone(), entry.description.clone())).collect();
        let filtered: Vec<PaletteEntry> = if query.trim().is_empty() {
            all
        } else {
            crate::labs::fuzzy_rank(&query, &ranked)
                .into_iter()
                .filter_map(|(name, description)| {
                    all.iter()
                        .find(|entry| entry.name == name && entry.description == description)
                        .cloned()
                })
                .collect()
        };
        if let Some(state) = &mut self.palette {
            state.selected = state.selected.min(filtered.len().saturating_sub(1));
            state.entries = filtered;
        }
    }

    /// Closes the workflow palette.
    pub fn close_palette(&mut self) {
        self.palette = None;
    }

    /// Appends typed characters to the palette query.
    pub fn palette_insert(&mut self, ch: char) {
        if let Some(state) = &mut self.palette {
            state.query.push(ch);
            state.selected = 0;
        }
        self.refresh_palette();
    }

    /// Removes the last character from the palette query.
    pub fn palette_backspace(&mut self) {
        if let Some(state) = &mut self.palette {
            state.query.pop();
            state.selected = 0;
        }
        self.refresh_palette();
    }

    /// Moves the palette selection.
    pub fn palette_move(&mut self, delta: isize) {
        if let Some(state) = &mut self.palette {
            let count = state.entries.len();
            if count == 0 {
                return;
            }
            let current = isize::try_from(state.selected).unwrap_or(0);
            let max = isize::try_from(count - 1).unwrap_or(0);
            state.selected = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
        }
    }

    /// Selected palette entry.
    #[must_use]
    pub fn selected_palette(&self) -> Option<&PaletteEntry> {
        let state = self.palette.as_ref()?;
        state.entries.get(state.selected)
    }

    /// Closes the palette and returns the selected action.
    pub fn take_palette_action(&mut self) -> Option<PaletteAction> {
        let action = self.selected_palette().map(|entry| entry.action.clone());
        self.palette = None;
        action
    }

    /// Opens the worktree switcher with parsed entries.
    pub fn open_worktree_switcher(&mut self, entries: Vec<crate::labs::WorktreeEntry>) -> bool {
        if !self.lab_enabled("worktree-switcher") {
            return false;
        }
        self.worktrees = Some(WorktreeSwitcherState { entries, selected: 0 });
        true
    }

    /// Closes the worktree switcher.
    pub fn close_worktree_switcher(&mut self) {
        self.worktrees = None;
    }

    /// Moves the worktree selection.
    pub fn worktree_move(&mut self, delta: isize) {
        if let Some(state) = &mut self.worktrees {
            let count = state.entries.len();
            if count == 0 {
                return;
            }
            let current = isize::try_from(state.selected).unwrap_or(0);
            let max = isize::try_from(count - 1).unwrap_or(0);
            state.selected = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
        }
    }

    /// Selected worktree, if any.
    #[must_use]
    pub fn selected_worktree(&self) -> Option<&crate::labs::WorktreeEntry> {
        let state = self.worktrees.as_ref()?;
        state.entries.get(state.selected)
    }

    /// Builds the detail shown in the error drawer from the last failure.
    #[must_use]
    pub fn error_drawer_state(&self) -> ErrorDrawerState {
        let mut state = ErrorDrawerState {
            title: "Last failure".to_owned(),
            retry_hint: "Retry with /fix or ask the agent to run the failing check again. Retry still needs approval and budget.".to_owned(),
            ..ErrorDrawerState::default()
        };
        let mut error_text = String::new();
        let mut tool_fallback = String::new();
        for entry in self.entries.iter().rev() {
            match entry {
                Entry::Assistant(text) if error_text.is_empty() => error_text.clone_from(text),
                Entry::Tool { tool, state: ToolState::Failed, summary } => {
                    if state.title == "Last failure" {
                        state.title = format!("Failed tool: {tool}");
                    }
                    if tool_fallback.is_empty() {
                        tool_fallback.clone_from(summary);
                    }
                }
                Entry::Proof(proof) => {
                    for check in &proof.checks {
                        if !check.passed() {
                            if state.title == "Last failure" {
                                state.title = format!("Failed check: {}", check.command);
                            }
                            state.related.push(format!(
                                "check `{}` exited {}",
                                check.command, check.exit_code
                            ));
                        }
                    }
                    for diagnostics in &proof.diagnostics {
                        if diagnostics.errors() > 0 {
                            state.related.push(diagnostics.summary());
                        }
                    }
                    if !proof.changed.is_empty() && state.related.is_empty() {
                        state.related.push(format!("changed files: {}", proof.changed.join(", ")));
                    }
                    break;
                }
                _ => {}
            }
        }
        if error_text.trim().is_empty() {
            error_text = tool_fallback;
        }
        let summary = crate::labs::parse_error_output(&error_text);
        state.first_error = if summary.first_error.is_empty() {
            "No error headline recorded in the transcript.".to_owned()
        } else {
            summary.first_error
        };
        state.locations = summary.locations;
        state
    }

    /// Opens the inline error explanation drawer.
    pub fn open_error_drawer(&mut self) -> bool {
        if !self.lab_enabled("error-drawer") {
            return false;
        }
        self.error_drawer = Some(self.error_drawer_state());
        true
    }

    /// Closes the error drawer.
    pub fn close_error_drawer(&mut self) {
        self.error_drawer = None;
    }

    /// Opens the split diff review with parsed files from `git diff HEAD`.
    pub fn open_diff_review(&mut self, files: Vec<crate::labs::DiffFile>) -> bool {
        if !self.lab_enabled("split-diff") || files.is_empty() {
            return false;
        }
        let accepted: Vec<Vec<bool>> =
            files.iter().map(|file| vec![true; file.hunks.len()]).collect();
        self.diff_review = Some(DiffReviewState {
            files,
            accepted,
            selected: 0,
            confirm_pending: false,
            summary: String::new(),
        });
        self.refresh_diff_summary();
        true
    }

    /// Closes the split diff review without writing anything.
    pub fn close_diff_review(&mut self) {
        self.diff_review = None;
    }

    /// Flat map of hunk selections: (file index, hunk index) and acceptance.
    #[must_use]
    pub fn diff_review_flat(&self) -> Vec<(usize, usize, bool)> {
        let Some(state) = &self.diff_review else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (file_index, file) in state.files.iter().enumerate() {
            for hunk_index in 0..file.hunks.len() {
                let accepted = state
                    .accepted
                    .get(file_index)
                    .and_then(|flags| flags.get(hunk_index))
                    .copied()
                    .unwrap_or(false);
                out.push((file_index, hunk_index, accepted));
            }
        }
        out
    }

    /// Toggles the currently selected hunk in the split diff review.
    pub fn diff_review_toggle(&mut self) -> bool {
        let Some(state) = &self.diff_review else {
            return false;
        };
        let selected = state.selected;
        let flat = self.diff_review_flat();
        let Some(&(file_index, hunk_index, _)) = flat.get(selected) else {
            return false;
        };
        if let Some(state) = &mut self.diff_review {
            if let Some(flags) = state.accepted.get_mut(file_index)
                && let Some(flag) = flags.get_mut(hunk_index)
            {
                *flag = !*flag;
            }
            state.confirm_pending = false;
        }
        self.refresh_diff_summary();
        true
    }

    /// Moves the selected hunk in the split diff review.
    pub fn diff_review_move(&mut self, delta: isize) {
        let count = self.diff_review_flat().len();
        if let Some(state) = &mut self.diff_review {
            if count == 0 {
                return;
            }
            let current = isize::try_from(state.selected).unwrap_or(0);
            let max = isize::try_from(count - 1).unwrap_or(0);
            state.selected = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
            state.confirm_pending = false;
        }
    }

    /// Recomputes the remaining-risk summary for the split diff review.
    pub fn refresh_diff_summary(&mut self) {
        let flat = self.diff_review_flat();
        let Some(state) = &mut self.diff_review else {
            return;
        };
        let accepted = flat.iter().filter(|(_, _, flag)| *flag).count();
        let rejected = flat.len().saturating_sub(accepted);
        let mut summary = format!("{accepted} hunk(s) accepted, {rejected} rejected.");
        if rejected > 0 {
            summary
                .push_str(" Rejected hunks stay unapplied. Review remaining risk before applying.");
        } else if accepted > 0 {
            summary.push_str(" All hunks accepted; changes still create checkpoints.");
        }
        state.summary = summary;
    }

    /// First apply press arms confirmation; second press writes accepted hunks.
    pub fn diff_review_apply(&mut self) -> Result<String, String> {
        let flat = self.diff_review_flat();
        let Some(state) = &mut self.diff_review else {
            return Err("no diff review open".to_owned());
        };
        if !state.confirm_pending {
            let accepted = flat.iter().filter(|(_, _, flag)| *flag).count();
            state.confirm_pending = true;
            return Ok(format!(
                "Press Enter again to apply {accepted} accepted hunk(s). Rejected hunks stay unapplied. Esc cancels."
            ));
        }
        let files = state.files.clone();
        let accepted = state.accepted.clone();
        let cwd = self.cwd.clone();
        let mut written = Vec::new();
        for (file_index, file) in files.iter().enumerate() {
            let flags = accepted.get(file_index).cloned().unwrap_or_default();
            if !flags.iter().any(|flag| *flag) {
                continue;
            }
            let target = crate::labs::safe_diff_path(&cwd, &file.path)?;
            let original = std::fs::read_to_string(&target).unwrap_or_default();
            let updated = crate::labs::apply_hunks(&original, file, &flags)?;
            if file.deleted && updated.is_empty() {
                if let Err(err) = std::fs::remove_file(&target) {
                    return Err(format!("cannot remove {}: {err}", target.display()));
                }
            } else {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
                }
                std::fs::write(&target, updated)
                    .map_err(|err| format!("cannot write {}: {err}", target.display()))?;
            }
            written.push(file.path.clone());
        }
        self.diff_review = None;
        Ok(format!(
            "Applied accepted hunks to {} file(s): {}. Rejected hunks were left untouched.",
            written.len(),
            if written.is_empty() { "none".to_owned() } else { written.join(", ") }
        ))
    }

    /// Opens the budget editor with the current session limit prefilled.
    pub fn open_budget_editor(&mut self) -> bool {
        if !self.lab_enabled("cost-heatbar") {
            return false;
        }
        self.budget_editor = Some(format!("{:.2}", self.budget.session_limit_usd));
        self.budget_editor_replace = true;
        true
    }

    /// Closes the budget editor without changing limits.
    pub fn close_budget_editor(&mut self) {
        self.budget_editor = None;
        self.budget_editor_replace = false;
    }

    /// Appends a character to the budget editor (first key replaces prefill).
    pub fn budget_editor_insert(&mut self, ch: char) {
        if !(ch.is_ascii_digit() || ch == '.') {
            return;
        }
        if self.budget_editor_replace {
            self.budget_editor = Some(String::new());
            self.budget_editor_replace = false;
        }
        if let Some(text) = &mut self.budget_editor {
            text.push(ch);
        }
    }

    /// Removes the last character from the budget editor.
    pub fn budget_editor_backspace(&mut self) {
        self.budget_editor_replace = false;
        if let Some(text) = &mut self.budget_editor {
            text.pop();
        }
    }

    /// Parses and commits the budget editor value; `0` means unlimited.
    pub fn budget_editor_commit(&mut self) -> Result<f64, String> {
        self.budget_editor_replace = false;
        let raw = self.budget_editor.take().unwrap_or_default();
        let parsed: f64 = raw.trim().parse().map_err(|_| format!("invalid budget `{raw}`"))?;
        if !parsed.is_finite() || parsed < 0.0 {
            return Err("budget must be a non-negative number".to_owned());
        }
        self.budget.session_limit_usd = parsed;
        Ok(parsed)
    }

    /// Estimated session total based on the average completed turn.
    #[must_use]
    pub fn projected_cost(&self) -> Option<f64> {
        crate::labs::projected_cost(self.cost.usd, &self.turn_costs, 3)
    }

    /// Cost heat-bar labels per completed turn with estimate marker.
    #[must_use]
    pub fn cost_heatbar_text(&self) -> String {
        let mut out = String::from("Cost heat bar (estimate): ");
        for cost in &self.turn_costs {
            let level = if *cost >= 1.0 {
                '#'
            } else if *cost >= 0.1 {
                '+'
            } else if *cost > 0.0 {
                '.'
            } else {
                '_'
            };
            out.push(level);
        }
        if let Some(projected) = self.projected_cost() {
            let _ = write!(out, "  projected total ≈ ${projected:.4}");
        } else {
            out.push_str("  projected total ≈ —");
        }
        out
    }

    /// Scrolls the pending diff up by `lines`.
    pub fn scroll_pending_up(&mut self, lines: u16) {
        if let Some(pending) = &mut self.pending {
            pending.scroll = pending.scroll.saturating_sub(lines);
        }
    }

    /// Scrolls the pending diff down by `lines`.
    pub fn scroll_pending_down(&mut self, lines: u16) {
        if let Some(pending) = &mut self.pending {
            pending.scroll = pending.scroll.saturating_add(lines);
        }
    }

    /// Interprets the current input.
    ///
    /// Returns `None` when there is nothing to do — blank input, or a turn already
    /// in flight.
    #[allow(clippy::too_many_lines)]
    pub fn submit(&mut self) -> Option<Submission> {
        let typed = self.input.trim().to_owned();
        if typed.is_empty() {
            return None;
        }
        // A turn in flight blocks everything. An exhausted budget blocks model
        // turns, but local slash commands still work — `/limit` and `/spent`
        // are how you get unstuck.
        if self.status == Status::Working
            || (self.status == Status::BudgetExhausted && !typed.starts_with('/'))
        {
            return None;
        }

        if self.history.last().map(String::as_str) != Some(typed.as_str()) {
            self.history.push(typed.clone());
        }
        self.history_index = None;
        self.history_draft.clear();

        self.input.clear();
        self.cursor = 0;
        self.selection = None;
        self.reset_completion_state();
        self.notice = None;
        self.scroll = 0;

        match typed.as_str() {
            "/undo" => Some(Submission::Undo),
            "/handoff" => Some(Submission::Handoff),
            "/help" => Some(Submission::Help),
            "/compact" => Some(Submission::Compact),
            "/about" => Some(Submission::About),
            "/settings" => Some(Submission::Settings),
            "/theme" => Some(Submission::Theme(None)),
            "/model" => Some(Submission::Model(None)),
            "/new" => Some(Submission::New),
            "/clear" => Some(Submission::Clear),
            "/status" => Some(Submission::Status),
            "/effort" | "/reasoning" => Some(Submission::Effort(None)),
            "/export" => Some(Submission::Export),
            "/init" => Some(Submission::Init),
            "/sessions" => Some(Submission::Sessions),
            "/spent" => Some(Submission::Spent(None)),
            "/limit" => Some(Submission::Limit(None)),
            "/chats" => Some(Submission::Chats(None)),
            "/logs" => Some(Submission::Logs),
            "/agents" => Some(Submission::Agents),
            "/context" => Some(Submission::Context),
            "/memory" => Some(Submission::Memory(None)),
            "/permissions" => Some(Submission::Permissions(None)),
            "/lsp" => Some(Submission::Lsp),
            "/fix" => {
                self.push_entry(Entry::User(typed.clone()));
                Some(Submission::Fix(None))
            }
            "/review" => {
                self.push_entry(Entry::User(typed.clone()));
                Some(Submission::Review(None))
            }
            "/report" => Some(Submission::Report(None)),
            "/threads" => Some(Submission::Threads),
            "/labs" => Some(Submission::Labs),
            "/deploy" => Some(Submission::Deploy(None)),
            "/hooks" => Some(Submission::Hooks),
            "/mcp" => Some(Submission::Mcp),
            "/skills" => Some(Submission::Skills),
            "/plugins" => Some(Submission::Plugins),
            "/git" => Some(Submission::Git(None)),
            "/diff-review" if self.lab_enabled("split-diff") => Some(Submission::DiffReview),
            "/focus" if self.lab_enabled("focus-mode") => Some(Submission::Focus),
            "/accessible" if self.lab_enabled("accessible-mode") => Some(Submission::Accessible),
            "/timeline" if self.lab_enabled("proof-timeline") => Some(Submission::Timeline),
            "/errors" if self.lab_enabled("error-drawer") => Some(Submission::ErrorDrawer),
            "/worktrees" if self.lab_enabled("worktree-switcher") => Some(Submission::Worktrees),
            "/budget" if self.lab_enabled("cost-heatbar") => Some(Submission::BudgetEditor),
            "/quit" | "/exit" => Some(Submission::Quit),
            other if other.starts_with("/effort ") => {
                Some(Submission::Effort(Some(other["/effort ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/reasoning ") => {
                Some(Submission::Effort(Some(other["/reasoning ".len()..].trim().to_owned())))
            }
            // `/model <id>` rather than a picker modal: the ids that matter are
            // gateway ids this build has never heard of, so any list we rendered
            // would be a subset of what actually works.
            other if other.starts_with("/model ") => {
                Some(Submission::Model(Some(other["/model ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/theme ") => {
                Some(Submission::Theme(Some(other["/theme ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/spent ") => {
                Some(Submission::Spent(Some(other["/spent ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/limit ") => {
                Some(Submission::Limit(Some(other["/limit ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/chats ") => {
                Some(Submission::Chats(Some(other["/chats ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/memory ") => {
                Some(Submission::Memory(Some(other["/memory ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/permissions ") => Some(Submission::Permissions(Some(
                other["/permissions ".len()..].trim().to_owned(),
            ))),
            other if other.starts_with("/fix ") => {
                self.push_entry(Entry::User(typed.clone()));
                Some(Submission::Fix(Some(other["/fix ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/review ") => {
                self.push_entry(Entry::User(typed.clone()));
                Some(Submission::Review(Some(other["/review ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/report ") => {
                Some(Submission::Report(Some(other["/report ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/deploy ") => {
                Some(Submission::Deploy(Some(other["/deploy ".len()..].trim().to_owned())))
            }
            other if other.starts_with("/git ") => {
                Some(Submission::Git(Some(other["/git ".len()..].trim().to_owned())))
            }
            // A user command expands to a prompt. The transcript keeps what was
            // typed, not the expansion: the short form is what they will look
            // for when scrolling back.
            other if other.starts_with('/') => {
                let (word, arguments) =
                    other[1..].split_once(char::is_whitespace).unwrap_or((&other[1..], ""));
                if let Some(command) = self.commands.iter().find(|command| command.name == word) {
                    let expanded = command.expand(arguments);
                    self.push_entry(Entry::User(typed.clone()));
                    Some(Submission::Prompt(expanded))
                } else {
                    // An unrecognised slash command is answered locally rather
                    // than sent to the model, which would charge for a confused
                    // reply to something that was probably a typo.
                    self.notice = Some(format!("Unknown command `{other}`. Try /help."));
                    None
                }
            }
            _ => {
                self.push_entry(Entry::User(typed.clone()));
                Some(Submission::Prompt(typed))
            }
        }
    }

    /// Opens the About screen on its first tab.
    pub fn open_about(&mut self) {
        self.about = Some(AboutState::default());
    }

    /// Closes the About screen.
    pub fn close_about(&mut self) {
        self.about = None;
    }

    /// Switches to the next About tab, wrapping around.
    pub fn about_next(&mut self) {
        if let Some(state) = &mut self.about {
            state.tab = (state.tab + 1) % ABOUT_TABS.len();
            state.scroll = 0;
        }
    }

    /// Switches to the previous About tab, wrapping around.
    pub fn about_prev(&mut self) {
        if let Some(state) = &mut self.about {
            state.tab = (state.tab + ABOUT_TABS.len() - 1) % ABOUT_TABS.len();
            state.scroll = 0;
        }
    }

    /// Opens a specific About tab, if the index exists.
    pub fn about_tab(&mut self, tab: usize) {
        if let Some(state) = &mut self.about
            && tab < ABOUT_TABS.len()
        {
            state.tab = tab;
            state.scroll = 0;
        }
    }

    /// Scrolls the About screen down by `lines`.
    pub fn about_scroll_down(&mut self, lines: u16) {
        if let Some(state) = &mut self.about {
            state.scroll = state.scroll.saturating_add(lines);
        }
    }

    /// Scrolls the About screen up by `lines`.
    pub fn about_scroll_up(&mut self, lines: u16) {
        if let Some(state) = &mut self.about {
            state.scroll = state.scroll.saturating_sub(lines);
        }
    }

    /// Opens the settings screen with the current theme, boot, chat and spend settings.
    pub fn open_settings(&mut self) {
        let themes = tc_config::theme::list_themes(&self.cwd);
        let selected =
            themes.iter().position(|entry| entry.name == self.theme_config.name).unwrap_or(0);
        self.settings = Some(SettingsState {
            tab: 0,
            selected: themes.get(selected).map_or(0, |_| selected),
            editing: None,
            edit_replace: false,
            themes,
            draft: self.theme_config.clone(),
            boot: self.boot_config.clone(),
            ui: self.ui.clone(),
            budget: self.budget,
            limits: self.limits,
            models: self.models.clone(),
            context: self.context.clone(),
            lsp: self.lsp.clone(),
            security: self.security.clone(),
            repair: self.repair.clone(),
            persist: false,
            scroll: 0,
            cwd: self.cwd.clone(),
        });
    }

    /// Advances the animation tick. Called once per rendered frame.
    /// Accessible mode reduces motion by keeping the tick still.
    pub fn tick_frame(&mut self) {
        if !self.accessible_mode {
            self.tick = self.tick.wrapping_add(1);
        }
    }

    /// Opens the saved-chat picker.
    pub fn open_chat_picker(&mut self, chats: Vec<crate::chats::ChatSummary>) {
        self.chats = Some(ChatPickerState { chats, selected: 0 });
    }

    /// Closes the saved-chat picker.
    pub fn close_chat_picker(&mut self) {
        self.chats = None;
    }

    /// Moves the chat picker selection by `delta`, clamping at both ends.
    pub fn chat_picker_move(&mut self, delta: isize) {
        if let Some(state) = &mut self.chats {
            let count = state.chats.len();
            if count == 0 {
                return;
            }
            let current = isize::try_from(state.selected).unwrap_or(0);
            let max = isize::try_from(count - 1).unwrap_or(0);
            state.selected = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
        }
    }

    /// The highlighted chat in the picker, if any.
    #[must_use]
    pub fn selected_chat(&self) -> Option<&crate::chats::ChatSummary> {
        let state = self.chats.as_ref()?;
        state.chats.get(state.selected)
    }

    /// Opens the `/model` picker with the given choices.
    pub fn open_model_picker(
        &mut self,
        provider: String,
        choices: Vec<crate::models::ModelChoice>,
    ) {
        self.model_picker = Some(ModelPickerState { provider, choices, selected: 0 });
    }

    /// Closes the `/model` picker.
    pub fn close_model_picker(&mut self) {
        self.model_picker = None;
    }

    /// Moves the model picker selection by `delta`, clamping at both ends.
    pub fn model_picker_move(&mut self, delta: isize) {
        if let Some(state) = &mut self.model_picker {
            let count = state.choices.len();
            if count == 0 {
                return;
            }
            let current = isize::try_from(state.selected).unwrap_or(0);
            let max = isize::try_from(count - 1).unwrap_or(0);
            state.selected = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
        }
    }

    /// The highlighted model in the picker, if any.
    #[must_use]
    pub fn selected_model(&self) -> Option<&crate::models::ModelChoice> {
        let state = self.model_picker.as_ref()?;
        state.choices.get(state.selected)
    }

    /// Cycles the transcript detail level and returns the new one.
    pub fn cycle_detail(&mut self) -> &str {
        let levels = tc_config::TRANSCRIPT_DETAILS;
        let index = levels.iter().position(|level| *level == self.ui.detail()).unwrap_or(1);
        let next = levels[(index + 1) % levels.len()];
        next.clone_into(&mut self.ui.transcript_detail);
        self.ui.detail()
    }

    /// Closes the settings screen.
    pub fn close_settings(&mut self) {
        self.settings = None;
    }

    /// Switches to another settings tab, wrapping around.
    pub fn settings_next_tab(&mut self) {
        if let Some(state) = &mut self.settings
            && state.editing.is_none()
        {
            state.tab = (state.tab + 1) % SETTINGS_TABS.len();
            state.selected = 0;
            state.scroll = 0;
        }
    }

    /// Switches to the previous settings tab, wrapping around.
    pub fn settings_prev_tab(&mut self) {
        if let Some(state) = &mut self.settings
            && state.editing.is_none()
        {
            state.tab = (state.tab + SETTINGS_TABS.len() - 1) % SETTINGS_TABS.len();
            state.selected = 0;
            state.scroll = 0;
        }
    }

    /// Jumps to a settings tab by index, when it exists.
    pub fn settings_tab(&mut self, tab: usize) {
        if let Some(state) = &mut self.settings
            && state.editing.is_none()
            && tab < SETTINGS_TABS.len()
        {
            state.tab = tab;
            state.selected = 0;
            state.scroll = 0;
        }
    }

    /// Clears every colour override on the Theme tab, returning to the selected
    /// theme's own palette.
    pub fn settings_reset_overrides(&mut self) -> bool {
        let Some(state) = &mut self.settings else {
            return false;
        };
        if state.tab != 0 || state.editing.is_some() {
            return false;
        }
        let name = state
            .themes
            .get(state.selected)
            .map_or_else(|| state.draft.name.clone(), |entry| entry.name.clone());
        state.draft = ThemeConfig { name, ..ThemeConfig::default() };
        state.persist = true;
        true
    }

    /// Moves the selection by `delta` rows, clamping at both ends.
    ///
    /// On the Theme tab this also previews the highlighted theme immediately, so
    /// the whole interface repaints while arrowing through the list.
    pub fn settings_move(&mut self, delta: isize) -> bool {
        let Some(state) = &mut self.settings else {
            return false;
        };
        if state.editing.is_some() {
            return false;
        }
        let count = state.row_count();
        let current = isize::try_from(state.selected).unwrap_or(0);
        let next =
            (current + delta).clamp(0, isize::try_from(count.saturating_sub(1)).unwrap_or(0));
        state.selected = usize::try_from(next).unwrap_or(0);
        if state.tab == 0
            && let Some(entry) = state.themes.get(state.selected)
        {
            state.draft.name.clone_from(&entry.name);
            return true;
        }
        false
    }

    /// What Enter or Space does on the current settings row.
    ///
    /// Returns whether the previewed theme changed.
    #[allow(clippy::too_many_lines)]
    pub fn settings_activate(&mut self) -> bool {
        let Some(state) = &mut self.settings else {
            return false;
        };
        match state.tab {
            0 => {
                state.persist = true;
                true
            }
            1 => {
                let field = COLOR_FIELDS[state.selected.min(COLOR_FIELDS.len() - 1)];
                if let Some(buffer) = state.editing.take() {
                    state.edit_replace = false;
                    let trimmed = buffer.trim().to_ascii_lowercase();
                    if field == "background"
                        && matches!(trimmed.as_str(), "default" | "none" | "transparent")
                    {
                        set_theme_colour(&mut state.draft, field, None);
                        state.persist = true;
                        return true;
                    }
                    if let Some(rgb) = tc_config::theme::parse_hex(&buffer) {
                        set_theme_colour(&mut state.draft, field, Some(rgb.hex()));
                        state.persist = true;
                        return true;
                    }
                } else {
                    let cwd = state.cwd.clone();
                    state.editing = Some(current_theme_colour(&state.draft, field, &cwd));
                }
                false
            }
            2 => {
                cycle_style(&mut state.draft, state.selected);
                state.persist = true;
                true
            }
            3 => {
                cycle_boot(&mut state.boot, state.selected);
                state.persist = true;
                false
            }
            4 => {
                if let Some(buffer) = state.editing.take() {
                    state.edit_replace = false;
                    commit_chat_field(&mut state.ui, state.selected, &buffer);
                } else {
                    cycle_chat(&mut state.ui, state.selected);
                }
                state.persist = true;
                false
            }
            5 => {
                let field = SPEND_FIELDS[state.selected.min(SPEND_FIELDS.len() - 1)];
                if let Some(buffer) = state.editing.take() {
                    state.edit_replace = false;
                    commit_spend_field(state, field, &buffer);
                } else {
                    state.editing = Some(current_spend_field(state, field));
                    state.edit_replace = true;
                }
                state.persist = true;
                false
            }
            6 => {
                let field = MODEL_FIELDS[state.selected.min(MODEL_FIELDS.len() - 1)];
                if let Some(buffer) = state.editing.take() {
                    state.edit_replace = false;
                    commit_model_field(&mut state.models, field, &buffer);
                } else {
                    state.editing = Some(models_current(&state.models, field).unwrap_or_default());
                    state.edit_replace = false;
                }
                state.persist = true;
                false
            }
            7 => {
                if state.selected == 0 {
                    state.context.repo_map = !state.context.repo_map;
                } else if let Some(buffer) = state.editing.take() {
                    state.edit_replace = false;
                    if let Ok(files) = buffer.trim().parse::<usize>() {
                        state.context.max_files = files.clamp(1, 5_000);
                    }
                } else {
                    state.editing = Some(state.context.max_files.to_string());
                    state.edit_replace = true;
                }
                state.persist = true;
                false
            }
            8 => {
                if state.selected == 0 {
                    state.lsp.enabled = !state.lsp.enabled;
                } else if let Some(buffer) = state.editing.take() {
                    state.edit_replace = false;
                    if let Ok(ms) = buffer.trim().parse::<u64>() {
                        state.lsp.timeout_ms = ms.clamp(100, 60_000);
                    }
                } else {
                    state.editing = Some(state.lsp.timeout_ms.to_string());
                    state.edit_replace = true;
                }
                state.persist = true;
                false
            }
            9 => {
                state.security.redact_secrets = !state.security.redact_secrets;
                state.persist = true;
                false
            }
            _ => {
                if let Some(buffer) = state.editing.take() {
                    state.edit_replace = false;
                    if let Ok(attempts) = buffer.trim().parse::<usize>() {
                        state.repair.attempts = attempts.clamp(1, 20);
                    }
                } else {
                    state.editing = Some(state.repair.attempts.to_string());
                    state.edit_replace = true;
                }
                state.persist = true;
                false
            }
        }
    }

    /// Types a character into the colour editor.
    pub fn settings_edit_char(&mut self, ch: char) {
        if let Some(state) = &mut self.settings
            && let Some(buffer) = &mut state.editing
        {
            if state.edit_replace {
                buffer.clear();
                state.edit_replace = false;
            }
            buffer.push(ch);
        }
    }

    /// Deletes the last character in the colour editor.
    pub fn settings_backspace(&mut self) {
        if let Some(state) = &mut self.settings
            && let Some(buffer) = &mut state.editing
        {
            state.edit_replace = false;
            buffer.pop();
        }
    }

    /// Leaves edit mode, or closes the settings screen when not editing.
    ///
    /// Returns whether the screen is still open.
    pub fn settings_back(&mut self) -> bool {
        if let Some(state) = &mut self.settings
            && state.editing.take().is_some()
        {
            state.edit_replace = false;
            return true;
        }
        self.settings = None;
        false
    }

    /// The theme including any valid colour currently being typed.
    #[must_use]
    pub fn settings_preview(&self) -> ThemeConfig {
        let Some(state) = &self.settings else {
            return self.theme_config.clone();
        };
        let mut draft = state.draft.clone();
        if let Some(buffer) = &state.editing {
            let field = COLOR_FIELDS[state.selected.min(COLOR_FIELDS.len() - 1)];
            if let Some(rgb) = tc_config::theme::parse_hex(buffer) {
                set_theme_colour(&mut draft, field, Some(rgb.hex()));
            }
        }
        draft
    }

    /// Copies committed settings into the app's config and reports whether they
    /// should be written to disk.
    pub fn take_settings_persist(&mut self) -> Option<SettingsPersist> {
        let state = self.settings.as_mut()?;
        self.theme_config = state.draft.clone();
        self.boot_config = state.boot.clone();
        self.ui = state.ui.clone();
        self.budget = state.budget;
        self.limits = state.limits;
        self.models = state.models.clone();
        self.context = state.context.clone();
        self.lsp = state.lsp.clone();
        self.security = state.security.clone();
        self.repair = state.repair.clone();
        if state.persist {
            state.persist = false;
            Some(SettingsPersist {
                theme: self.theme_config.clone(),
                boot: self.boot_config.clone(),
                ui: self.ui.clone(),
                budget: self.budget,
                limits: self.limits,
                models: self.models.clone(),
                context: self.context.clone(),
                lsp: self.lsp.clone(),
                security: self.security.clone(),
                repair: self.repair.clone(),
            })
        } else {
            None
        }
    }

    /// The most recent proof panel in the transcript, if a run produced one.
    #[must_use]
    pub fn last_proof(&self) -> Option<&Proof> {
        self.entries.iter().rev().find_map(|entry| match entry {
            Entry::Proof(proof) => Some(proof),
            _ => None,
        })
    }

    /// Number of completed plan items, and total items.
    #[must_use]
    pub fn plan_progress(&self) -> (usize, usize) {
        let done = self.plan.iter().filter(|item| item.status == TodoStatus::Completed).count();
        (done, self.plan.len())
    }

    /// Slash-command suggestions for the text currently in the input.
    ///
    /// Returns name and one-line description pairs. Empty unless the input is a
    /// command being typed — a suggestion list over a normal prompt is noise.
    /// After `/model `, `/effort ` and `/limit ` the list becomes context-aware:
    /// real model ids from the catalogue and the cached OpenRouter list, effort
    /// levels, or limit subcommands.
    #[must_use]
    pub fn completions(&self) -> Vec<(String, String)> {
        let typed = self.input.trim_start();
        let Some(body) = typed.strip_prefix('/') else {
            return Vec::new();
        };

        if let Some(rest) = body.strip_prefix("model ") {
            return crate::models::choices(&self.provider, rest)
                .into_iter()
                .take(8)
                .map(|choice| {
                    let description = format!(
                        "{} · {} · {} · {}",
                        choice.role_tag(),
                        choice.modalities(),
                        choice.context_label(),
                        choice.price_label()
                    );
                    (format!("/model {}", choice.id), description)
                })
                .collect();
        }
        if let Some(rest) = body.strip_prefix("effort ") {
            let needle = rest.trim().to_ascii_lowercase();
            return tc_config::Effort::ALL
                .iter()
                .filter(|level| level.label().starts_with(&needle))
                .map(|level| (format!("/effort {}", level.label()), effort_hint(*level).to_owned()))
                .collect();
        }
        if let Some(rest) = body.strip_prefix("limit ") {
            let needle = rest.trim().to_ascii_lowercase();
            let subs: &[(&str, &str)] = &[
                ("session", "hard stop for this session in USD"),
                ("daily", "hard stop for one UTC day across sessions"),
                ("monthly", "hard stop for the calendar month"),
                ("warn", "warning threshold as a percent of the session limit"),
                ("off", "remove all spending limits"),
            ];
            return subs
                .iter()
                .filter(|(name, _)| name.starts_with(&needle))
                .map(|(name, description)| (format!("/limit {name}"), (*description).to_owned()))
                .collect();
        }
        if body.contains(char::is_whitespace) {
            return Vec::new();
        }
        let needle = body.to_lowercase();
        // The eight everyday commands come first: the popup shows eight rows, so
        // a bare `/` must push the most-used commands to the top.
        let builtin: &[(&str, &str)] = &[
            ("/model", "pick a model; /model <id> switches"),
            ("/chats", "find and resume an earlier conversation"),
            ("/spent", "spend totals, last 14 days and cost by model"),
            ("/limit", "show or set session, daily and monthly spend limits"),
            ("/settings", "themes, colours, fonts, chat and spend settings"),
            ("/effort", "reasoning effort: off, low, medium, high or ultra"),
            ("/about", "about true-code, the developer and licenses"),
            ("/help", "list every command"),
            ("/undo", "revert the last change true-code made"),
            ("/compact", "summarise the conversation to free context"),
            ("/handoff", "write a session summary to a file"),
            ("/new", "start a fresh conversation in this window"),
            ("/clear", "empty the visible transcript"),
            ("/status", "model, mode, effort, context and cost at a glance"),
            ("/export", "save the transcript as a markdown file"),
            ("/init", "write a starter .truecode/constraints.toml"),
            ("/sessions", "list saved sessions for this project"),
            ("/logs", "show the most recent recorded errors"),
            ("/agents", "list subagents available to the model"),
            ("/context", "what is currently in the model's context"),
            ("/memory", "governed memory: list, prompt, add, forget, decay, export"),
            ("/permissions", "show or test project permission rules"),
            ("/lsp", "local language servers and whether they are installed"),
            ("/fix", "run checks, repair failures and retry (needs write/full)"),
            ("/review", "read-only review of the current diff"),
            ("/report", "write a proof report (md, html or json)"),
            ("/threads", "subagent thread tree and results"),
            ("/labs", "experimental Labs features and how to opt in"),
            ("/deploy", "deployment providers and dry-run plan"),
            ("/hooks", "configured hooks from TOML, settings and plugins"),
            ("/mcp", "configured MCP servers"),
            ("/skills", "available skills"),
            ("/plugins", "installed plugins and what they add"),
            ("/git", "read-only git status, diff or log"),
            ("/quit", "leave true-code"),
        ];
        let mut out: Vec<(String, String)> = builtin
            .iter()
            .filter(|(name, _)| name.trim_start_matches('/').starts_with(&needle))
            .map(|(name, description)| ((*name).to_owned(), (*description).to_owned()))
            .collect();
        for command in &self.commands {
            let name = format!("/{}", command.name);
            if command.name.to_lowercase().starts_with(&needle) {
                out.push((name, command.description.clone()));
            }
        }
        out
    }

    /// Every built-in and project slash command, unfiltered (used by Ctrl+P).
    #[must_use]
    pub fn completions_all(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = [
            ("/model", "pick a model; /model <id> switches"),
            ("/chats", "find and resume an earlier conversation"),
            ("/spent", "spend totals, last 14 days and cost by model"),
            ("/limit", "show or set session, daily and monthly spend limits"),
            ("/settings", "themes, colours, fonts, chat, models, LSP and security"),
            ("/effort", "reasoning effort: off, low, medium, high or ultra"),
            ("/about", "about true-code, the developer and licenses"),
            ("/help", "list every command"),
            ("/undo", "revert the last change true-code made"),
            ("/compact", "summarise the conversation to free context"),
            ("/handoff", "write a session summary to a file"),
            ("/new", "start a fresh conversation in this window"),
            ("/clear", "empty the visible transcript"),
            ("/status", "model, mode, effort, context and cost at a glance"),
            ("/export", "save the transcript as a markdown file"),
            ("/init", "write a starter .truecode/constraints.toml"),
            ("/sessions", "list saved sessions for this project"),
            ("/logs", "show the most recent recorded errors"),
            ("/agents", "list subagents available to the model"),
            ("/context", "what is currently in the model's context"),
            ("/memory", "governed memory: list, prompt, add, forget, decay, export"),
            ("/permissions", "show or test project permission rules"),
            ("/lsp", "local language servers and whether they are installed"),
            ("/fix", "run checks, repair failures and retry (needs write/full)"),
            ("/review", "read-only review of the current diff"),
            ("/report", "write a proof report (md, html or json)"),
            ("/threads", "subagent thread tree and results"),
            ("/labs", "experimental Labs features and how to opt in"),
            ("/deploy", "deployment providers and dry-run plan"),
            ("/hooks", "configured hooks from TOML, settings and plugins"),
            ("/mcp", "configured MCP servers"),
            ("/skills", "available skills"),
            ("/plugins", "installed plugins and what they add"),
            ("/git", "read-only git status, diff or log"),
            ("/quit", "leave true-code"),
        ]
        .iter()
        .map(|(name, description)| ((*name).to_owned(), (*description).to_owned()))
        .collect();
        for (name, description, id) in [
            ("/diff-review", "split diff review with hunk decisions", "split-diff"),
            ("/focus", "toggle focus mode", "focus-mode"),
            ("/timeline", "proof timeline of edits, checks and diagnostics", "proof-timeline"),
            ("/accessible", "toggle accessible high-contrast mode", "accessible-mode"),
            ("/errors", "inline error explanation drawer", "error-drawer"),
            ("/worktrees", "visual git worktree switcher", "worktree-switcher"),
            ("/budget", "edit the session spend limit", "cost-heatbar"),
        ] {
            if self.lab_enabled(id) {
                out.push((name.to_owned(), description.to_owned()));
            }
        }
        for command in &self.commands {
            out.push((format!("/{}", command.name), command.description.clone()));
        }
        out
    }

    /// Whether the suggestion popup should take Up/Down, PageUp/PageDown and Esc.
    #[must_use]
    pub fn completion_navigation_active(&self) -> bool {
        !self.completion_dismissed && !self.completions().is_empty()
    }

    /// Highlighted suggestion index, clamped to the current suggestion list.
    #[must_use]
    pub fn completion_selected_index(&self) -> usize {
        let count = self.completions().len();
        if count == 0 { 0 } else { self.completion_selected.min(count - 1) }
    }

    /// First visible suggestion when there are more suggestions than popup rows.
    #[must_use]
    pub fn completion_window_start(&self, rows: usize) -> usize {
        let total = self.completions().len();
        let rows = rows.max(1);
        if total <= rows {
            0
        } else {
            self.completion_selected_index().saturating_sub(rows / 2).min(total - rows)
        }
    }

    /// Moves the suggestion highlight by `delta`, clamped at both ends.
    pub fn completion_move(&mut self, delta: isize) {
        let count = self.completions().len();
        if count == 0 {
            return;
        }
        self.completion_dismissed = false;
        let current = isize::try_from(self.completion_selected.min(count - 1)).unwrap_or(0);
        let max = isize::try_from(count - 1).unwrap_or(0);
        self.completion_selected = usize::try_from((current + delta).clamp(0, max)).unwrap_or(0);
    }

    /// Highlights one exact suggestion row, e.g. from a mouse hover or click.
    pub fn completion_set(&mut self, index: usize) {
        let count = self.completions().len();
        if count == 0 {
            return;
        }
        self.completion_dismissed = false;
        self.completion_selected = index.min(count - 1);
    }

    /// Hides the suggestion popup until the input changes. Returns whether it was open.
    pub fn dismiss_completions(&mut self) -> bool {
        if self.completion_dismissed || self.completions().is_empty() {
            return false;
        }
        self.completion_dismissed = true;
        true
    }

    /// Currently highlighted slash-command suggestion.
    #[must_use]
    pub fn selected_completion(&self) -> Option<(String, String)> {
        let completions = self.completions();
        if completions.is_empty() {
            return None;
        }
        completions.get(self.completion_selected.min(completions.len() - 1)).cloned()
    }

    /// Completes the input to the highlighted slash-command suggestion, if any.
    ///
    /// Returns whether anything changed.
    pub fn complete_slash(&mut self) -> bool {
        let Some((name, _)) = self.selected_completion() else {
            return false;
        };
        if self.input.trim() == name {
            return false;
        }
        self.input = format!("{name} ");
        self.cursor = self.input.len();
        self.selection = None;
        self.reset_completion_state();
        true
    }

    /// Clears the question once it has been answered.
    pub fn clear_question(&mut self) {
        self.question = None;
    }

    /// Appends an entry and stamps it with the current local time.
    fn push_entry(&mut self, entry: Entry) {
        self.entries.push(entry);
        self.entry_times.push(chrono::Local::now().format("%H:%M").to_string());
    }

    /// Records a local message in the transcript.
    pub fn note(&mut self, text: impl Into<String>) {
        self.push_entry(Entry::Assistant(text.into()));
        self.scroll = 0;
    }

    /// The full help text, including any commands this project defines.
    #[must_use]
    pub fn help(&self) -> String {
        if self.commands.is_empty() {
            return Self::help_text().to_owned();
        }
        let mut text = format!(
            "{}

This project's commands:
",
            Self::help_text()
        );
        for command in &self.commands {
            let _ = writeln!(text, "  {}", command.summary());
        }
        text
    }

    /// The built-in part of the help text.
    #[must_use]
    pub const fn help_text() -> &'static str {
        "Commands:
  /undo      revert the last change true-code made
  /compact   summarise the conversation to free up context
  /handoff   write a summary of this session to a file
  /model     pick a model from suggestions; /model <id> switches, keeping the conversation
  /effort    reasoning effort: off, low, medium, high or ultra
  /chats     find and resume an earlier conversation
  /spent     spend totals, last 14 days and cost by model
  /limit     show or set session, daily and monthly spend limits
  /new       start a fresh conversation in this window
  /clear     empty the visible transcript
  /status    model, mode, effort, context and cost at a glance
  /export    save the transcript as a markdown file
  /init      write a starter .truecode/constraints.toml
  /sessions  list saved sessions for this project
  /logs      show the most recent recorded errors
  /agents    list subagents available to the model
  /context   what is currently in the model's context
  /memory    governed memory: list, prompt, add <text>, forget <q>, decay, export
  /permissions  show or test project permission rules (.truecode/permissions.toml)
  /lsp       local language servers and whether they are installed
  /fix       run project checks, repair failures and retry (needs write or full mode)
  /review    read-only review of the current diff; /review <base> for base...HEAD
  /report    write a proof report to .truecode/reports (md, html or json)
  /threads   subagent thread tree, status and results
  /labs      experimental Labs features and how to opt in (off by default)
  /deploy    deployment providers and dry-run plan; /deploy <provider>
  /hooks     configured hooks from hooks.toml, settings.json and plugins
  /mcp       configured MCP servers
  /skills    available skills
  /plugins   installed plugins and what they add
  /git       read-only git status, diff or log; /git status|diff|log
  /diff-review  split diff review with per-hunk accept/reject (Labs)
  /focus     toggle theme-aware focus mode (Labs)
  /timeline  interactive proof timeline (Labs)
  /accessible  high-contrast ASCII and linear mode (Labs)
  /errors    inline error explanation drawer (Labs)
  /worktrees visual git worktree switcher (Labs)
  /budget    edit the session spend limit (Labs)
  /about     about true-code, the developer, licenses and updates
  /settings  themes, colours, fonts, chat and spend settings
  /quit      leave true-code
  /help      this list

         Keys: Enter send · Esc abort the running turn · Ctrl+C quit · Ctrl+T detail level.
         Edit: ←/→ move · Ctrl+←/→ by word · Shift+←/→ select · Home/End line ends
               Ctrl+A select all · Ctrl+K/U cut to end/start · Ctrl+W delete word · Delete
         History: ↑/↓ recall earlier prompts.
         Scroll: PgUp/PgDn, Shift+↑/↓ or mouse wheel.
         Type / for suggestions; Up/Down or mouse chooses, Tab/Enter completes, Esc closes.
         When a change is proposed: y apply · n skip · a always for this tool · Esc stop."
    }

    /// The selected byte range in the input, once a selection is active.
    #[must_use]
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let anchor = self.selection?;
        Some(if anchor <= self.cursor { (anchor, self.cursor) } else { (self.cursor, anchor) })
    }

    /// Removes the selected text, if any. Returns whether anything was cut.
    fn delete_selection(&mut self) -> bool {
        if let Some((start, end)) = self.selected_range()
            && start != end
        {
            self.input.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            self.reset_history_browse();
            return true;
        }
        self.selection = None;
        false
    }

    /// Any edit ends history browsing and keeps the edited text as the draft.
    fn reset_history_browse(&mut self) {
        self.history_index = None;
        self.reset_completion_state();
    }

    /// Inserts a character at the cursor, replacing any selection.
    pub fn insert_char(&mut self, ch: char) {
        self.delete_selection();
        self.reset_history_browse();
        self.input.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    /// Deletes the character before the cursor, or the selection.
    pub fn backspace(&mut self) {
        if self.delete_selection() || self.cursor == 0 {
            return;
        }
        self.reset_history_browse();
        let previous = self.input[..self.cursor]
            .chars()
            .next_back()
            .map_or(0, |ch| self.cursor - ch.len_utf8());
        self.input.replace_range(previous..self.cursor, "");
        self.cursor = previous;
    }

    /// Deletes the character after the cursor, or the selection.
    pub fn delete_forward(&mut self) {
        if self.delete_selection() {
            return;
        }
        let Some(ch) = self.input[self.cursor..].chars().next() else {
            return;
        };
        self.reset_history_browse();
        self.input.replace_range(self.cursor..self.cursor + ch.len_utf8(), "");
    }

    /// Moves the cursor one character left, dropping the selection.
    pub fn cursor_left(&mut self) {
        self.selection = None;
        self.move_cursor_left();
    }

    /// Moves the cursor one character right, dropping the selection.
    pub fn cursor_right(&mut self) {
        self.selection = None;
        self.move_cursor_right();
    }

    fn move_cursor_left(&mut self) {
        if let Some(ch) = self.input[..self.cursor].chars().next_back() {
            self.cursor -= ch.len_utf8();
        }
    }

    fn move_cursor_right(&mut self) {
        if let Some(ch) = self.input[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
        }
    }

    /// Byte index of the start of the word before `from`.
    fn word_left(&self, from: usize) -> usize {
        let mut index = from;
        let mut chars = self.input[..index].chars().rev().peekable();
        while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
            if let Some(ch) = chars.next() {
                index -= ch.len_utf8();
            }
        }
        while chars.peek().is_some_and(|ch| !ch.is_whitespace()) {
            if let Some(ch) = chars.next() {
                index -= ch.len_utf8();
            }
        }
        index
    }

    /// Byte index just past the word after `from`.
    fn word_right(&self, from: usize) -> usize {
        let mut index = from;
        let mut chars = self.input[index..].chars().peekable();
        while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
            if let Some(ch) = chars.next() {
                index += ch.len_utf8();
            }
        }
        while chars.peek().is_some_and(|ch| !ch.is_whitespace()) {
            if let Some(ch) = chars.next() {
                index += ch.len_utf8();
            }
        }
        index
    }

    /// Moves the cursor to the previous word boundary.
    pub fn cursor_word_left(&mut self) {
        self.selection = None;
        self.cursor = self.word_left(self.cursor);
    }

    /// Moves the cursor to the next word boundary.
    pub fn cursor_word_right(&mut self) {
        self.selection = None;
        self.cursor = self.word_right(self.cursor);
    }

    /// Moves the cursor to the start of the input.
    pub fn cursor_home(&mut self) {
        self.selection = None;
        self.cursor = 0;
    }

    /// Moves the cursor to the end of the input.
    pub fn cursor_end(&mut self) {
        self.selection = None;
        self.cursor = self.input.len();
    }

    /// Selects the whole input.
    pub fn select_all(&mut self) {
        self.selection = Some(0);
        self.cursor = self.input.len();
    }

    /// Extends the selection one character to the left.
    pub fn select_left(&mut self) {
        let anchor = self.selection.unwrap_or(self.cursor);
        self.move_cursor_left();
        self.selection = Some(anchor);
    }

    /// Extends the selection one character to the right.
    pub fn select_right(&mut self) {
        let anchor = self.selection.unwrap_or(self.cursor);
        self.move_cursor_right();
        self.selection = Some(anchor);
    }

    /// Extends the selection one word to the left.
    pub fn select_word_left(&mut self) {
        let anchor = self.selection.unwrap_or(self.cursor);
        self.cursor = self.word_left(self.cursor);
        self.selection = Some(anchor);
    }

    /// Extends the selection one word to the right.
    pub fn select_word_right(&mut self) {
        let anchor = self.selection.unwrap_or(self.cursor);
        self.cursor = self.word_right(self.cursor);
        self.selection = Some(anchor);
    }

    /// Deletes the word before the cursor (Ctrl+W).
    pub fn delete_word_back(&mut self) {
        if self.delete_selection() {
            return;
        }
        let start = self.word_left(self.cursor);
        if start == self.cursor {
            return;
        }
        self.reset_history_browse();
        self.input.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Deletes from the cursor to the end of the line (Ctrl+K).
    pub fn kill_to_end(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.cursor < self.input.len() {
            self.reset_history_browse();
            self.input.truncate(self.cursor);
        }
    }

    /// Deletes from the start of the line to the cursor (Ctrl+U).
    pub fn kill_to_start(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.cursor > 0 {
            self.reset_history_browse();
            self.input.replace_range(..self.cursor, "");
            self.cursor = 0;
        }
    }

    /// Recalls the previous prompt from history (Up arrow).
    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        match self.history_index {
            None => {
                self.history_draft = self.input.clone();
                self.history_index = Some(self.history.len() - 1);
            }
            Some(0) => return,
            Some(index) => self.history_index = Some(index - 1),
        }
        if let Some(index) = self.history_index {
            self.input = self.history[index].clone();
            self.cursor = self.input.len();
            self.selection = None;
            self.reset_completion_state();
        }
    }

    /// Recalls the next prompt from history, or restores the draft (Down arrow).
    pub fn history_next(&mut self) {
        let Some(index) = self.history_index else {
            return;
        };
        if index + 1 >= self.history.len() {
            self.history_index = None;
            self.input = std::mem::take(&mut self.history_draft);
        } else {
            self.history_index = Some(index + 1);
            self.input = self.history[index + 1].clone();
        }
        self.cursor = self.input.len();
        self.selection = None;
        self.reset_completion_state();
    }

    /// Empties the visible transcript. The session log keeps everything.
    pub fn clear_transcript(&mut self) {
        self.entries.clear();
        self.entry_times.clear();
        self.scroll = 0;
    }

    /// Scrolls the transcript up by `lines`.
    pub fn scroll_up(&mut self, lines: u16) {
        self.scroll = self.scroll.saturating_add(lines);
    }

    /// Scrolls the transcript down by `lines`.
    pub fn scroll_down(&mut self, lines: u16) {
        self.scroll = self.scroll.saturating_sub(lines);
    }

    /// Prompt tokens of the most recent completed turn, used for the context
    /// gauge. Zero until a turn reports usage.
    #[must_use]
    pub const fn context_tokens(&self) -> u32 {
        self.last_context_tokens
    }

    /// Share of the context window occupied by the latest request, in
    /// `0.0..=1.0`.
    ///
    /// Uses the provider's latest-turn prompt size, not the cumulative session
    /// usage, and clamps at 100% so the readout can never show an impossible
    /// fill. Quality degrades long before a window is full, so this is shown as
    /// a health indicator rather than only as a limit warning.
    #[must_use]
    pub fn context_fill(&self) -> f64 {
        if self.context_window == 0 || self.last_context_tokens == 0 {
            return 0.0;
        }
        (f64::from(self.last_context_tokens) / f64::from(self.context_window)).clamp(0.0, 1.0)
    }
}

/// Reads one colour field from a theme table, with its built-in fallback.
fn current_theme_colour(theme: &ThemeConfig, field: &str, cwd: &std::path::Path) -> String {
    let resolved = theme.resolved(cwd);
    match field {
        "accent" => theme.accent.clone().unwrap_or_else(|| resolved.accent.hex()),
        "accent_alt" => theme.accent_alt.clone().unwrap_or_else(|| resolved.accent_alt.hex()),
        "mint" => theme.mint.clone().unwrap_or_else(|| resolved.mint.hex()),
        "warn" => theme.warn.clone().unwrap_or_else(|| resolved.warn.hex()),
        "danger" => theme.danger.clone().unwrap_or_else(|| resolved.danger.hex()),
        "text" => theme.text.clone().unwrap_or_else(|| resolved.text.hex()),
        "muted" => theme.muted.clone().unwrap_or_else(|| resolved.muted.hex()),
        "border" => theme.border.clone().unwrap_or_else(|| resolved.border.hex()),
        "surface" => theme.surface.clone().unwrap_or_else(|| resolved.surface.hex()),
        "on_accent" => theme.on_accent.clone().unwrap_or_else(|| resolved.on_accent.hex()),
        "logo" => theme.logo.clone().unwrap_or_else(|| resolved.logo.hex()),
        "background" => theme.background.clone().unwrap_or_else(|| {
            resolved.background.map_or_else(|| "default".to_owned(), tc_config::theme::Rgb::hex)
        }),
        _ => String::new(),
    }
}

/// Writes one colour field, ignoring unknown field names.
fn set_theme_colour(theme: &mut ThemeConfig, field: &str, value: Option<String>) {
    match field {
        "accent" => theme.accent = value,
        "accent_alt" => theme.accent_alt = value,
        "mint" => theme.mint = value,
        "warn" => theme.warn = value,
        "danger" => theme.danger = value,
        "text" => theme.text = value,
        "muted" => theme.muted = value,
        "border" => theme.border = value,
        "surface" => theme.surface = value,
        "on_accent" => theme.on_accent = value,
        "logo" => theme.logo = value,
        "background" => theme.background = value,
        _ => {}
    }
}

/// Advances one row of the Style tab to its next value.
fn cycle_style(theme: &mut ThemeConfig, selected: usize) {
    let next = |current: &str, options: &[&str]| -> String {
        let index = options.iter().position(|option| *option == current).unwrap_or(0);
        options[(index + 1) % options.len()].to_owned()
    };
    match STYLE_FIELDS[selected.min(STYLE_FIELDS.len() - 1)] {
        "border_style" => {
            theme.border_style = next(&theme.border_style, &tc_config::theme::BORDER_STYLES);
        }
        "glyphs" => {
            theme.glyphs = next(&theme.glyphs, &tc_config::theme::GLYPH_SETS);
        }
        "bold" => theme.bold = !theme.bold,
        "italic" => theme.italic = !theme.italic,
        "logo_style" => {
            theme.logo_style = next(&theme.logo_style, &tc_config::theme::LOGO_STYLES);
        }
        "font" => {
            theme.font = next(&theme.font, &tc_config::theme::FONT_STYLES);
        }
        _ => {}
    }
}

/// Advances one row of the Chat tab to its next value.
fn cycle_chat(ui: &mut UiConfig, selected: usize) {
    let next = |current: &str, options: &[&str]| -> String {
        let index = options.iter().position(|option| *option == current).unwrap_or(0);
        options[(index + 1) % options.len()].to_owned()
    };
    match CHAT_FIELDS[selected.min(CHAT_FIELDS.len() - 1)] {
        "detail" => {
            ui.transcript_detail = next(ui.detail(), &tc_config::TRANSCRIPT_DETAILS);
        }
        "loader" => ui.loader = !ui.loader,
        "loader_style" => {
            ui.loader_style = next(ui.loader(), &tc_config::LOADER_STYLES);
        }
        "timestamps" => ui.timestamps = !ui.timestamps,
        "tool_args" => ui.tool_args = !ui.tool_args,
        _ => {}
    }
}

/// Applies a typed value to a Chat tab row, when the field accepts text.
fn commit_chat_field(ui: &mut UiConfig, selected: usize, buffer: &str) {
    let value = buffer.trim();
    match CHAT_FIELDS[selected.min(CHAT_FIELDS.len() - 1)] {
        "detail" if tc_config::TRANSCRIPT_DETAILS.contains(&value) => {
            value.clone_into(&mut ui.transcript_detail);
        }
        "loader_style" if tc_config::LOADER_STYLES.contains(&value) => {
            value.clone_into(&mut ui.loader_style);
        }
        _ => {}
    }
}

/// Current value of one Spend tab row, for the editor.
fn current_spend_field(state: &SettingsState, field: &str) -> String {
    match field {
        "session_limit" => format!("{:.2}", state.budget.session_limit_usd),
        "daily_limit" => format!("{:.2}", state.limits.daily_limit_usd),
        "monthly_limit" => format!("{:.2}", state.limits.monthly_limit_usd),
        "warn_percent" => state.budget.warn_at_percent.to_string(),
        _ => String::new(),
    }
}

/// Applies a typed value to a Spend tab row.
fn commit_spend_field(state: &mut SettingsState, field: &str, buffer: &str) {
    let value = buffer.trim();
    match field {
        "session_limit" => {
            if let Ok(usd) = value.parse::<f64>() {
                state.budget.session_limit_usd = usd.clamp(0.0, 1_000_000.0);
            }
        }
        "daily_limit" => {
            if let Ok(usd) = value.parse::<f64>() {
                state.limits.daily_limit_usd = usd.clamp(0.0, 1_000_000.0);
            }
        }
        "monthly_limit" => {
            if let Ok(usd) = value.parse::<f64>() {
                state.limits.monthly_limit_usd = usd.clamp(0.0, 1_000_000.0);
            }
        }
        "warn_percent" => {
            if let Ok(percent) = value.parse::<u8>() {
                state.budget.warn_at_percent = percent.min(100);
            }
        }
        _ => {}
    }
}

/// Current optional value of one Models tab row.
fn models_current(models: &ModelsConfig, field: &str) -> Option<String> {
    models.role(field).map(str::to_owned)
}

/// Applies a typed value to one Models tab row. An empty value (or `none`,
/// `unset` or `-`) clears the override so the role uses the main model.
fn commit_model_field(models: &mut ModelsConfig, field: &str, buffer: &str) {
    let value = buffer.trim();
    let cleared =
        value.is_empty() || matches!(value.to_ascii_lowercase().as_str(), "none" | "unset" | "-");
    let next = (!cleared).then(|| value.chars().take(160).collect::<String>());
    match field {
        "explore" => models.explore = next,
        "edit" => models.edit = next,
        "compact" => models.compact = next,
        "decision" => models.decision = next,
        _ => {}
    }
}

/// One-line hint for an effort level, used in completions.
const fn effort_hint(level: tc_config::Effort) -> &'static str {
    match level {
        tc_config::Effort::Off => "no reasoning parameter is sent",
        tc_config::Effort::Low => "quick check before answering",
        tc_config::Effort::Medium => "balanced reasoning",
        tc_config::Effort::High => "hard problems and plan-heavy work",
        tc_config::Effort::Ultra => "deepest setting, with gradient and effects",
    }
}

/// Advances one row of the Boot tab to its next value.
fn cycle_boot(boot: &mut BootConfig, selected: usize) {
    match BOOT_FIELDS[selected.min(BOOT_FIELDS.len() - 1)] {
        "enabled" => boot.enabled = !boot.enabled,
        "animation" => {
            boot.animation = match boot.animation.as_str() {
                "logo" => "wordmark".to_owned(),
                "wordmark" => "none".to_owned(),
                _ => "logo".to_owned(),
            };
        }
        "duration" => {
            let index = BOOT_DURATIONS
                .iter()
                .position(|duration| *duration == boot.duration_ms)
                .unwrap_or(1);
            boot.duration_ms = BOOT_DURATIONS[(index + 1) % BOOT_DURATIONS.len()];
        }
        "skip_on_key" => boot.skip_on_key = !boot.skip_on_key,
        _ => {}
    }
}

/// Clips text to `max` characters with an ellipsis marker.
fn shorten_text(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let clipped: String = text.chars().take(max).collect();
    format!("{clipped}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> App {
        App::new(
            "test/model".to_owned(),
            1_000,
            Price {
                input_per_mtok: 3.0,
                output_per_mtok: 15.0,
                cached_input_per_mtok: 0.3,
                cache_write_per_mtok: 3.75,
            },
            Budget { session_limit_usd: 1.0, warn_at_percent: 70 },
            PermissionMode::Write,
            0,
        )
    }

    fn tool_started(tool: &str) -> AgentEvent {
        AgentEvent::ToolStarted { tool: tool.to_owned(), summary: "path=a.rs".to_owned() }
    }

    #[test]
    fn streaming_text_accumulates_into_one_entry() {
        let mut app = test_app();
        app.apply(AgentEvent::Started { model: "test/model".to_owned() });
        app.apply(AgentEvent::Text { text: "Hal".to_owned() });
        app.apply(AgentEvent::Text { text: "lo".to_owned() });

        assert_eq!(app.entries, vec![Entry::Assistant("Hallo".to_owned())]);
        assert_eq!(app.status, Status::Working);
    }

    #[test]
    fn a_tool_call_appears_in_the_transcript_while_it_runs() {
        let mut app = test_app();
        app.apply(tool_started("read_file"));

        assert_eq!(
            app.entries[0],
            Entry::Tool {
                tool: "read_file".to_owned(),
                summary: "path=a.rs".to_owned(),
                state: ToolState::Running,
            }
        );
    }

    #[test]
    fn finishing_a_tool_marks_that_entry_done() {
        let mut app = test_app();
        app.apply(tool_started("read_file"));
        app.apply(AgentEvent::ToolFinished { tool: "read_file".to_owned(), is_error: false });

        assert!(matches!(app.entries[0], Entry::Tool { state: ToolState::Done, .. }));
    }

    #[test]
    fn a_failed_tool_is_marked_but_does_not_end_the_run() {
        let mut app = test_app();
        app.apply(AgentEvent::Started { model: "test/model".to_owned() });
        app.apply(tool_started("read_file"));
        app.apply(AgentEvent::ToolFinished { tool: "read_file".to_owned(), is_error: true });

        assert!(matches!(app.entries[0], Entry::Tool { state: ToolState::Failed, .. }));
        assert_eq!(
            app.status,
            Status::Working,
            "a tool error is context for the model, not the end of the run"
        );
    }

    #[test]
    fn parallel_calls_of_the_same_tool_finish_independently() {
        let mut app = test_app();
        app.apply(tool_started("grep"));
        app.apply(tool_started("grep"));
        app.apply(AgentEvent::ToolFinished { tool: "grep".to_owned(), is_error: false });

        // The most recent running call is the one that reported.
        assert!(matches!(app.entries[0], Entry::Tool { state: ToolState::Running, .. }));
        assert!(matches!(app.entries[1], Entry::Tool { state: ToolState::Done, .. }));
    }

    #[test]
    fn text_after_a_tool_starts_a_new_entry_instead_of_appending_to_the_tool() {
        let mut app = test_app();
        app.apply(AgentEvent::Text { text: "reading".to_owned() });
        app.apply(tool_started("read_file"));
        app.apply(AgentEvent::Text { text: "found it".to_owned() });

        assert_eq!(app.entries.len(), 3);
        assert_eq!(app.entries[2], Entry::Assistant("found it".to_owned()));
    }

    #[test]
    fn completing_a_turn_accumulates_usage_and_cost() {
        let mut app = test_app();
        app.apply(AgentEvent::TurnCompleted {
            usage: Usage { input_tokens: 1_000, output_tokens: 1_000, ..Usage::default() },
            cost: Cost { usd: 0.018 },
        });

        assert_eq!(app.usage.output_tokens, 1_000);
        assert!((app.cost.usd - 0.018).abs() < 1e-9);
    }

    #[test]
    fn a_successful_finish_shows_no_notice() {
        let mut app = test_app();
        app.apply(AgentEvent::Finished { reason: FinishReason::Completed });

        assert_eq!(app.status, Status::Idle);
        assert!(app.notice.is_none(), "'Done.' is noise the user does not need");
    }

    #[test]
    fn a_guard_rail_finish_explains_itself() {
        let mut app = test_app();
        app.apply(AgentEvent::Finished { reason: FinishReason::TurnLimit });

        assert!(app.notice.expect("a notice is set").contains("narrowing"));
    }

    #[test]
    fn exceeding_the_budget_stops_the_session_instead_of_spending_on() {
        let mut app = test_app();
        app.apply(AgentEvent::Finished { reason: FinishReason::BudgetExhausted });

        assert_eq!(app.status, Status::BudgetExhausted);
        app.input = "another prompt".to_owned();
        assert!(app.submit().is_none(), "no further turn may be started");
    }

    #[test]
    fn a_failure_is_reported_rather_than_swallowed() {
        let mut app = test_app();
        app.apply(AgentEvent::Failed { message: "network unreachable".to_owned() });

        assert_eq!(app.status, Status::Idle);
        assert_eq!(app.notice.as_deref(), Some("network unreachable"));
    }

    #[test]
    fn submit_ignores_blank_input() {
        let mut app = test_app();
        app.input = "   ".to_owned();
        assert!(app.submit().is_none());
        assert_eq!(app.entries, [] as [Entry; 0]);
    }

    #[test]
    fn submit_moves_the_prompt_into_the_transcript() {
        let mut app = test_app();
        for ch in "hi".chars() {
            app.insert_char(ch);
        }
        assert_eq!(app.submit(), Some(Submission::Prompt("hi".to_owned())));
        assert_eq!(app.input, "");
        assert_eq!(app.entries[0], Entry::User("hi".to_owned()));
    }

    #[test]
    fn submit_is_refused_while_a_turn_is_in_flight() {
        let mut app = test_app();
        app.status = Status::Working;
        app.input = "second prompt".to_owned();
        assert!(app.submit().is_none());
    }

    #[test]
    fn aborting_marks_running_tools_as_failed() {
        let mut app = test_app();
        app.status = Status::Working;
        app.apply(tool_started("grep"));
        app.abort();

        assert_eq!(app.status, Status::Idle);
        assert!(matches!(app.entries[0], Entry::Tool { state: ToolState::Failed, .. }));
    }

    #[test]
    fn aborting_when_nothing_runs_is_a_no_op() {
        let mut app = test_app();
        app.abort();
        assert!(app.notice.is_none());
    }

    #[test]
    fn editing_handles_multi_byte_characters() {
        let mut app = test_app();
        for ch in "äöü".chars() {
            app.insert_char(ch);
        }
        app.backspace();
        assert_eq!(app.input, "äö");

        app.cursor_left();
        app.insert_char('x');
        assert_eq!(app.input, "äxö");
    }

    #[test]
    fn backspace_on_empty_input_is_a_no_op() {
        let mut app = test_app();
        app.backspace();
        assert_eq!(app.input, "");
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn context_fill_reports_the_latest_turn_share() {
        let mut app = test_app();
        app.apply(AgentEvent::TurnCompleted {
            usage: Usage { input_tokens: 250, ..Usage::default() },
            cost: Cost::default(),
        });
        assert!((app.context_fill() - 0.25).abs() < 1e-9);
        assert_eq!(app.context_tokens(), 250);
    }

    #[test]
    fn context_fill_uses_the_last_turn_not_the_session_sum_and_clamps() {
        let mut app = test_app();
        app.context_window = 1_000;
        app.apply(AgentEvent::TurnCompleted {
            usage: Usage { input_tokens: 400, ..Usage::default() },
            cost: Cost::default(),
        });
        app.apply(AgentEvent::TurnCompleted {
            usage: Usage {
                input_tokens: 500,
                cache_read_tokens: 200,
                cache_write_tokens: 50,
                output_tokens: 80,
            },
            cost: Cost::default(),
        });
        assert_eq!(app.context_tokens(), 750, "cache tokens count toward the prompt");
        assert!((app.context_fill() - 0.75).abs() < 1e-9);
        assert_eq!(app.usage.total_input(), 1_150, "session input stays cumulative");

        app.apply(AgentEvent::TurnCompleted {
            usage: Usage { input_tokens: 1_800, ..Usage::default() },
            cost: Cost::default(),
        });
        assert!((app.context_fill() - 1.0).abs() < 1e-9, "context fill must clamp at 100%");
        assert_eq!(app.context_tokens(), 1_800);
        assert!(app.context_fill() <= 1.0);
    }

    #[test]
    fn slash_model_carries_the_id_when_one_was_typed() {
        let mut app = test_app();
        app.input = "/model openai/gpt-4.1-mini".to_owned();

        assert_eq!(app.submit(), Some(Submission::Model(Some("openai/gpt-4.1-mini".to_owned()))));
    }

    #[test]
    fn a_bare_slash_model_asks_rather_than_guessing_an_id() {
        let mut app = test_app();
        app.input = "/model".to_owned();

        assert_eq!(app.submit(), Some(Submission::Model(None)));
    }

    #[test]
    fn slash_undo_is_handled_locally_rather_than_sent_to_the_model() {
        let mut app = test_app();
        app.input = "/undo".to_owned();

        assert_eq!(app.submit(), Some(Submission::Undo));
        assert!(app.entries.is_empty(), "a command is not part of the conversation");
    }

    #[test]
    fn an_unknown_command_is_answered_without_charging_for_a_turn() {
        let mut app = test_app();
        app.input = "/nonsense".to_owned();

        assert_eq!(app.submit(), None, "nothing is sent to the model");
        assert!(app.notice.expect("a notice is set").contains("/help"));
    }

    #[test]
    fn a_prompt_that_merely_mentions_a_slash_is_still_a_prompt() {
        let mut app = test_app();
        app.input = "what does /undo do?".to_owned();

        assert!(matches!(app.submit(), Some(Submission::Prompt(_))));
    }

    #[test]
    fn the_proof_panel_lands_in_the_transcript() {
        let mut app = test_app();
        let mut proof = Proof::default();
        proof.record_change("src/lib.rs");

        app.apply(AgentEvent::Proven { proof: proof.clone() });

        assert_eq!(app.entries, vec![Entry::Proof(proof)]);
    }

    #[test]
    fn a_question_takes_over_until_it_is_answered() {
        let mut app = test_app();
        let question = Question {
            concept: "error propagation".to_owned(),
            question: "What breaks?".to_owned(),
            options: vec!["a".to_owned(), "b".to_owned()],
            correct: 1,
            explanation: "because".to_owned(),
        };

        app.apply(AgentEvent::Asked { question: Box::new(question.clone()) });
        assert_eq!(app.question, Some(question));

        app.clear_question();
        assert!(app.question.is_none());
    }

    #[test]
    fn a_notice_lands_in_the_transcript() {
        let mut app = test_app();
        app.apply(AgentEvent::Notice { text: "Reverted src/lib.rs.".to_owned() });

        assert_eq!(app.entries[0], Entry::Assistant("Reverted src/lib.rs.".to_owned()));
    }

    #[test]
    fn the_help_text_lists_every_command_submit_accepts() {
        for command in ["/undo", "/handoff", "/help", "/model", "/compact", "/about"] {
            assert!(App::help_text().contains(command), "`{command}` is undocumented");
        }
    }

    #[test]
    fn slash_about_and_compact_are_local_commands() {
        let mut app = test_app();
        app.input = "/about".to_owned();
        assert_eq!(app.submit(), Some(Submission::About));
        app.input = "/compact".to_owned();
        assert_eq!(app.submit(), Some(Submission::Compact));
    }

    #[test]
    fn completions_appear_only_while_typing_a_command() {
        let mut app = test_app();
        app.input = "hello".to_owned();
        assert!(app.completions().is_empty());

        app.input = "/com".to_owned();
        let found = app.completions();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "/compact");
    }

    #[test]
    fn wave_one_slash_commands_are_local() {
        let mut app = test_app();
        for (input, expected) in [
            ("/agents", Submission::Agents),
            ("/context", Submission::Context),
            ("/permissions", Submission::Permissions(None)),
            ("/lsp", Submission::Lsp),
            ("/fix", Submission::Fix(None)),
            ("/review main", Submission::Review(Some("main".to_owned()))),
            ("/report html", Submission::Report(Some("html".to_owned()))),
        ] {
            app.input = input.to_owned();
            assert_eq!(app.submit(), Some(expected), "input: {input}");
        }
    }

    #[test]
    fn tab_completes_the_slash_command() {
        let mut app = test_app();
        app.input = "/ab".to_owned();
        app.cursor = 3;
        assert!(app.complete_slash());
        assert_eq!(app.input, "/about ");
        assert!(!app.complete_slash(), "an exact name is not completed again");
    }

    #[test]
    fn the_about_screen_cycles_tabs_and_resets_scroll() {
        let mut app = test_app();
        app.open_about();
        app.about_scroll_down(5);
        app.about_next();
        let state = app.about.clone().expect("about is open");
        assert_eq!(state.tab, 1);
        assert_eq!(state.scroll, 0);

        app.about_prev();
        app.about_prev();
        assert_eq!(app.about.as_ref().expect("open").tab, ABOUT_TABS.len() - 1);

        app.about_tab(2);
        assert_eq!(app.about.as_ref().expect("open").tab, 2);
        app.close_about();
        assert!(app.about.is_none());
    }

    #[test]
    fn a_plan_event_updates_the_sidebar_state() {
        let mut app = test_app();
        app.apply(AgentEvent::Plan {
            todos: vec![
                TodoItem { content: "one".to_owned(), status: TodoStatus::Completed },
                TodoItem { content: "two".to_owned(), status: TodoStatus::Pending },
            ],
        });
        assert_eq!(app.plan_progress(), (1, 2));
    }

    #[test]
    fn scrolling_down_never_goes_below_the_bottom() {
        let mut app = test_app();
        app.scroll_down(5);
        assert_eq!(app.scroll, 0);
    }

    #[test]
    fn slash_settings_and_theme_are_local_commands() {
        let mut app = test_app();
        app.input = "/settings".to_owned();
        assert_eq!(app.submit(), Some(Submission::Settings));
        app.input = "/theme sunset".to_owned();
        assert_eq!(app.submit(), Some(Submission::Theme(Some("sunset".to_owned()))));
        app.input = "/theme".to_owned();
        assert_eq!(app.submit(), Some(Submission::Theme(None)));
    }

    #[test]
    fn the_settings_screen_starts_on_the_active_theme() {
        let mut app = test_app();
        app.theme_config.name = "sunset".to_owned();
        app.open_settings();
        let state = app.settings.as_ref().expect("settings open");
        assert_eq!(state.tab, 0);
        assert_eq!(state.themes[state.selected].name, "sunset");
        assert_eq!(state.draft.name, "sunset");
    }

    #[test]
    fn moving_through_themes_previews_them_live() {
        let mut app = test_app();
        app.open_settings();
        let first = app.settings.as_ref().expect("open").draft.name.clone();
        assert!(app.settings_move(1));
        let second = app.settings.as_ref().expect("open").draft.name.clone();
        assert_ne!(first, second, "arrowing must preview the next theme");
        assert_eq!(app.settings_preview().name, second);

        // Enter commits the previewed theme and asks to persist it.
        assert!(app.settings_activate());
        let persisted = app.take_settings_persist().expect("persist requested");
        assert_eq!(persisted.theme.name, second);
        assert_eq!(app.theme_config.name, second);
    }

    #[test]
    fn a_colour_can_be_edited_as_hex_and_is_committed_on_enter() {
        let mut app = test_app();
        app.open_settings();
        app.settings_next_tab(); // Colors
        let state = app.settings.as_mut().expect("open");
        state.selected = 0; // accent
        assert!(!app.settings_activate(), "first Enter starts editing");
        let state = app.settings.as_mut().expect("open");
        assert!(state.editing.is_some());
        state.editing = Some("#ff0000".to_owned());
        assert_eq!(app.settings_preview().accent.as_deref(), Some("#ff0000"));
        assert!(app.settings_activate());
        let state = app.settings.as_ref().expect("open");
        assert_eq!(state.draft.accent.as_deref(), Some("#ff0000"));
        assert!(state.editing.is_none());
        assert!(state.persist);
    }

    #[test]
    fn escape_leaves_the_colour_editor_before_closing_settings() {
        let mut app = test_app();
        app.open_settings();
        app.settings_next_tab();
        app.settings_activate();
        assert!(app.settings_back(), "first Esc cancels editing");
        assert!(app.settings.as_ref().expect("open").editing.is_none());
        assert!(!app.settings_back(), "second Esc closes settings");
        assert!(app.settings.is_none());
    }

    #[test]
    fn style_and_boot_rows_cycle_through_their_values() {
        let mut app = test_app();
        app.open_settings();
        app.settings_tab(2); // Style
        assert!(app.settings_activate());
        assert_eq!(app.settings.as_ref().expect("open").draft.border_style, "plain");
        app.settings_tab(3); // Boot
        assert!(!app.settings_activate(), "boot changes do not change the theme");
        assert!(!app.settings.as_ref().expect("open").boot.enabled);
    }

    #[test]
    fn the_help_text_lists_the_core_commands_without_the_theme_command() {
        for command in ["/settings", "/spent", "/limit", "/chats", "/model", "/effort"] {
            assert!(App::help_text().contains(command), "`{command}` is undocumented");
        }
        assert!(!App::help_text().contains("/theme"), "/theme must not be advertised");
    }

    #[test]
    fn chat_and_spend_settings_cycle_and_persist() {
        let mut app = test_app();
        app.open_settings();
        app.settings_tab(4); // Chat
        app.settings_activate();
        assert!(app.take_settings_persist().is_some());
        assert_ne!(app.ui.transcript_detail, "normal");

        app.open_settings();
        app.settings_tab(5); // Spend
        let before = app.budget.session_limit_usd;
        app.settings_activate();
        let state = app.settings.as_mut().expect("open");
        state.editing = Some("2.50".to_owned());
        app.settings_activate();
        assert!(app.take_settings_persist().is_some());
        assert!((app.budget.session_limit_usd - 2.5).abs() < 1e-9);
        assert!((before - 1.0).abs() < 1e-9);
    }

    #[test]
    fn wave_one_settings_tabs_are_editable_and_persisted() {
        let mut app = test_app();
        app.open_settings();

        // Models: edit a role, persist it, then clear it again.
        app.settings_tab(6);
        assert!(!app.settings_activate(), "first Enter opens the model editor");
        assert_eq!(app.settings.as_ref().expect("open").editing.as_deref(), Some(""));
        app.settings_edit_char('a');
        app.settings_backspace();
        {
            let state = app.settings.as_mut().expect("open");
            state.editing = Some("anthropic/claude-haiku-4-5".to_owned());
        }
        app.settings_activate();
        let persisted = app.take_settings_persist().expect("persist");
        assert_eq!(persisted.models.explore.as_deref(), Some("anthropic/claude-haiku-4-5"));
        assert_eq!(app.models.explore.as_deref(), Some("anthropic/claude-haiku-4-5"));

        app.open_settings();
        app.settings_tab(6);
        app.settings_activate();
        app.settings.as_mut().expect("open").editing = Some("none".to_owned());
        app.settings_activate();
        assert!(app.take_settings_persist().is_some());
        assert!(app.models.explore.is_none(), "none clears the role override");

        // Context: toggle repo_map and clamp max_files.
        app.open_settings();
        app.settings_tab(7);
        assert!(app.context.repo_map);
        app.settings_activate();
        let _ = app.take_settings_persist().expect("persist");
        assert!(!app.context.repo_map);
        app.open_settings();
        app.settings_tab(7);
        app.settings_move(1);
        app.settings_activate();
        assert!(app.settings.as_ref().expect("open").edit_replace);
        app.settings_edit_char('0');
        app.settings_activate();
        assert_eq!(app.take_settings_persist().expect("persist").context.max_files, 1);

        // LSP: toggle enabled and clamp timeout_ms.
        app.open_settings();
        app.settings_tab(8);
        app.settings_activate();
        let _ = app.take_settings_persist().expect("persist");
        assert!(!app.lsp.enabled);
        app.settings_move(1);
        app.settings_activate();
        app.settings.as_mut().expect("open").editing = Some("50".to_owned());
        app.settings_activate();
        let persisted = app.take_settings_persist().expect("persist");
        assert_eq!(persisted.lsp.timeout_ms, 100);

        // Security: toggle redaction.
        app.open_settings();
        app.settings_tab(9);
        app.settings_activate();
        let persisted = app.take_settings_persist().expect("persist");
        assert!(!persisted.security.redact_secrets);
        assert!(!app.security.redact_secrets);

        // Repair: clamp attempts.
        app.open_settings();
        app.settings_tab(10);
        app.settings_activate();
        app.settings.as_mut().expect("open").editing = Some("99".to_owned());
        app.settings_activate();
        assert_eq!(app.take_settings_persist().expect("persist").repair.attempts, 20);
    }

    #[test]
    fn model_completions_suggest_catalogue_ids_and_tab_completes() {
        let mut app = test_app();
        app.provider = "openrouter".to_owned();
        app.input = "/model auto".to_owned();
        let found = app.completions();
        assert!(!found.is_empty());
        assert!(found.iter().any(|(name, _)| name.contains("openrouter/auto")));
        app.cursor = app.input.len();
        assert!(app.complete_slash());
        assert!(app.input.starts_with("/model "));
    }

    #[test]
    fn effort_and_limit_commands_suggest_their_arguments() {
        let mut app = test_app();
        app.input = "/effort ul".to_owned();
        assert_eq!(app.completions()[0].0, "/effort ultra");
        app.input = "/limit d".to_owned();
        assert_eq!(app.completions()[0].0, "/limit daily");
    }

    #[test]
    fn the_spend_editor_replaces_the_prefilled_value_on_first_key() {
        let mut app = test_app();
        app.open_settings();
        app.settings_tab(5);
        app.settings_activate();
        assert!(app.settings.as_ref().expect("open").edit_replace);
        app.settings_edit_char('2');
        assert_eq!(app.settings.as_ref().expect("open").editing.as_deref(), Some("2"));
        app.settings_edit_char('.');
        app.settings_edit_char('5');
        app.settings_activate();
        assert!(app.take_settings_persist().is_some());
        assert!((app.budget.session_limit_usd - 2.5).abs() < 1e-9);
    }

    #[test]
    fn an_exhausted_budget_still_accepts_local_commands() {
        let mut app = test_app();
        app.status = Status::BudgetExhausted;
        app.input = "another prompt".to_owned();
        assert!(app.submit().is_none());
        app.input = "/limit off".to_owned();
        assert_eq!(app.submit(), Some(Submission::Limit(Some("off".to_owned()))));
    }

    #[test]
    fn new_spend_and_chat_commands_are_recognised() {
        let mut app = test_app();
        app.input = "/spent".to_owned();
        assert_eq!(app.submit(), Some(Submission::Spent(None)));
        app.input = "/limit daily 10".to_owned();
        assert_eq!(app.submit(), Some(Submission::Limit(Some("daily 10".to_owned()))));
        app.input = "/chats".to_owned();
        assert_eq!(app.submit(), Some(Submission::Chats(None)));
        app.input = "/chats abc".to_owned();
        assert_eq!(app.submit(), Some(Submission::Chats(Some("abc".to_owned()))));
    }

    #[test]
    fn history_recalls_prompts_and_restores_the_draft() {
        let mut app = test_app();
        app.input = "first".to_owned();
        app.cursor = 5;
        let _ = app.submit();
        app.input = "second".to_owned();
        app.cursor = 6;
        let _ = app.submit();
        app.history_prev();
        assert_eq!(app.input, "second");
        app.history_prev();
        assert_eq!(app.input, "first");
        app.history_next();
        assert_eq!(app.input, "second");
        app.history_next();
        assert_eq!(app.input, "");
    }

    #[test]
    fn history_keeps_an_unsent_draft_when_browsing_back_and_forth() {
        let mut app = test_app();
        app.input = "earlier".to_owned();
        app.cursor = 7;
        let _ = app.submit();
        app.input = "my draft".to_owned();
        app.cursor = 8;
        app.history_prev();
        assert_eq!(app.input, "earlier");
        app.history_next();
        assert_eq!(app.input, "my draft");
    }

    #[test]
    fn shift_arrows_select_and_typing_replaces_the_selection() {
        let mut app = test_app();
        app.input = "hello world".to_owned();
        app.cursor = 5;
        app.select_left();
        app.select_left();
        assert_eq!(app.selected_range(), Some((3, 5)));
        app.insert_char('X');
        assert_eq!(app.input, "helX world");
        assert_eq!(app.cursor, 4);
        assert!(app.selection.is_none());
    }

    #[test]
    fn select_all_then_backspace_clears_the_input() {
        let mut app = test_app();
        app.input = "abc".to_owned();
        app.cursor = 1;
        app.select_all();
        assert_eq!(app.selected_range(), Some((0, 3)));
        app.backspace();
        assert_eq!(app.input, "");
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn word_movement_and_word_deletion_work_on_multi_byte_text() {
        let mut app = test_app();
        app.input = "eins zwei äpfel".to_owned();
        app.cursor = app.input.len();
        app.cursor_word_left();
        assert_eq!(&app.input[app.cursor..], "äpfel");
        // Ctrl+W at the start of "äpfel" removes the word before the cursor.
        app.delete_word_back();
        assert_eq!(app.input, "eins äpfel");
        assert_eq!(app.cursor, 5);
        app.cursor_word_right();
        assert_eq!(app.cursor, app.input.len());
        app.cursor_word_left();
        assert_eq!(&app.input[app.cursor..], "äpfel");
        assert_eq!(app.cursor, 5);
    }

    #[test]
    fn kill_keys_cut_to_the_end_and_to_the_start() {
        let mut app = test_app();
        app.input = "abcdef".to_owned();
        app.cursor = 3;
        app.kill_to_end();
        assert_eq!(app.input, "abc");
        app.cursor = 2;
        app.kill_to_start();
        assert_eq!(app.input, "c");
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn shift_word_selection_extends_to_the_next_word() {
        let mut app = test_app();
        app.input = "one two three".to_owned();
        app.cursor = 0;
        app.select_word_right();
        assert_eq!(app.selected_range(), Some((0, 3)));
    }

    #[test]
    fn new_local_commands_are_recognised() {
        let mut app = test_app();
        for (typed, expected) in [
            ("/status", Submission::Status),
            ("/clear", Submission::Clear),
            ("/new", Submission::New),
            ("/export", Submission::Export),
            ("/init", Submission::Init),
            ("/sessions", Submission::Sessions),
            ("/logs", Submission::Logs),
            ("/quit", Submission::Quit),
        ] {
            app.input = typed.to_owned();
            assert_eq!(app.submit(), Some(expected), "{typed}");
        }
        app.input = "/effort ultra".to_owned();
        assert_eq!(app.submit(), Some(Submission::Effort(Some("ultra".to_owned()))));
    }
}
