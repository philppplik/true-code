//! Application state.
//!
//! Deliberately free of `ratatui` and `crossterm` types so that the state machine
//! can be unit-tested without a terminal. Rendering reads this; it never owns it.

use std::fmt::Write as _;
use std::path::PathBuf;
use tc_agent::{AgentEvent, ApprovalRequest, FinishReason, PermissionMode, Proof, Question};
use tc_config::theme::ThemeEntry;
use tc_config::{BootConfig, Budget, ThemeConfig};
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
    /// Show the most recent recorded errors.
    Logs,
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
pub const SETTINGS_TABS: [&str; 4] = ["Theme", "Colors", "Style", "Boot"];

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
pub const STYLE_FIELDS: [&str; 5] = ["border_style", "glyphs", "bold", "italic", "logo_style"];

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
    /// Colour being typed, when the Colors tab is in edit mode.
    pub editing: Option<String>,
    /// Every selectable theme, loaded when the screen opens.
    pub themes: Vec<ThemeEntry>,
    /// Working copy of the theme, previewed live.
    pub draft: ThemeConfig,
    /// Working copy of the boot settings.
    pub boot: BootConfig,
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
            _ => BOOT_FIELDS.len(),
        }
    }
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
pub struct App {
    /// Visible conversation.
    pub entries: Vec<Entry>,
    /// Current input line.
    pub input: String,
    /// Cursor position within [`Self::input`], as a byte index.
    pub cursor: usize,
    /// Selection anchor in [`Self::input`], when a selection is active.
    pub selection: Option<usize>,
    /// Earlier prompts, oldest first, for Up/Down recall.
    pub history: Vec<String>,
    /// Position while browsing [`Self::history`].
    history_index: Option<usize>,
    /// The draft that was in the input before history browsing started.
    history_draft: String,
    /// Reasoning / effort level shown in the status bar and sent to the agent.
    pub effort: tc_config::Effort,
    /// What the app is doing right now.
    pub status: Status,
    /// Model identifier shown in the status bar.
    pub model: String,
    /// Context window of the active model, in tokens.
    pub context_window: u32,
    /// Price of the active model.
    pub price: Price,
    /// Accumulated token usage for the session.
    pub usage: Usage,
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
            input: String::new(),
            cursor: 0,
            selection: None,
            history: Vec::new(),
            history_index: None,
            history_draft: String::new(),
            effort: tc_config::Effort::Off,
            status: Status::Idle,
            model,
            context_window,
            price,
            usage: Usage::default(),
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
        }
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
                self.entries.push(Entry::Tool { tool, summary, state: ToolState::Running });
            }

            AgentEvent::ToolFinished { tool, is_error } => {
                self.finish_tool(&tool, is_error);
            }

            AgentEvent::ToolDeclined { tool, summary } => {
                // Recorded in the transcript, not just dismissed: what you refused
                // is part of the session's history.
                self.entries.push(Entry::Tool {
                    tool,
                    summary: format!("declined — {summary}"),
                    state: ToolState::Failed,
                });
            }

            AgentEvent::TurnCompleted { usage, cost } => {
                self.usage = self.usage.saturating_add(usage);
                self.cost = self.cost.add(cost);
            }

            AgentEvent::Proven { proof } => self.entries.push(Entry::Proof(proof)),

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
            _ => self.entries.push(Entry::Assistant(text.to_owned())),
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
        self.pending = Some(PendingApproval { request, scroll: 0 });
    }

    /// Clears the pending change once it has been decided.
    pub fn clear_pending(&mut self) {
        self.pending = None;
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
    pub fn submit(&mut self) -> Option<Submission> {
        if self.status != Status::Idle {
            return None;
        }
        let typed = self.input.trim().to_owned();
        if typed.is_empty() {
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
            "/logs" => Some(Submission::Logs),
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
            // A user command expands to a prompt. The transcript keeps what was
            // typed, not the expansion: the short form is what they will look
            // for when scrolling back.
            other if other.starts_with('/') => {
                let (word, arguments) =
                    other[1..].split_once(char::is_whitespace).unwrap_or((&other[1..], ""));
                if let Some(command) = self.commands.iter().find(|command| command.name == word) {
                    let expanded = command.expand(arguments);
                    self.entries.push(Entry::User(typed.clone()));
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
                self.entries.push(Entry::User(typed.clone()));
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

    /// Opens the settings screen with the current theme and boot settings.
    pub fn open_settings(&mut self) {
        let themes = tc_config::theme::list_themes(&self.cwd);
        let selected =
            themes.iter().position(|entry| entry.name == self.theme_config.name).unwrap_or(0);
        self.settings = Some(SettingsState {
            tab: 0,
            selected: themes.get(selected).map_or(0, |_| selected),
            editing: None,
            themes,
            draft: self.theme_config.clone(),
            boot: self.boot_config.clone(),
            persist: false,
            scroll: 0,
            cwd: self.cwd.clone(),
        });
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
            _ => {
                cycle_boot(&mut state.boot, state.selected);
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
            buffer.push(ch);
        }
    }

    /// Deletes the last character in the colour editor.
    pub fn settings_backspace(&mut self) {
        if let Some(state) = &mut self.settings
            && let Some(buffer) = &mut state.editing
        {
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
    pub fn take_settings_persist(&mut self) -> Option<(ThemeConfig, BootConfig)> {
        let state = self.settings.as_mut()?;
        self.theme_config = state.draft.clone();
        self.boot_config = state.boot.clone();
        if state.persist {
            state.persist = false;
            Some((self.theme_config.clone(), self.boot_config.clone()))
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
    #[must_use]
    pub fn completions(&self) -> Vec<(String, String)> {
        let typed = self.input.trim_start();
        let Some(body) = typed.strip_prefix('/') else {
            return Vec::new();
        };
        if body.contains(char::is_whitespace) {
            return Vec::new();
        }
        let needle = body.to_lowercase();
        // The eight everyday commands come first: the popup shows eight rows, so
        // a bare `/` must not push `/settings` or `/theme` below the fold.
        let builtin: &[(&str, &str)] = &[
            ("/undo", "revert the last change true-code made"),
            ("/compact", "summarise the conversation to free context"),
            ("/handoff", "write a session summary to a file"),
            ("/model", "show the model; /model <id> switches"),
            ("/about", "about true-code, the developer and licenses"),
            ("/settings", "themes, colours, style and the boot intro"),
            ("/theme", "show the theme; /theme <name> switches"),
            ("/help", "list every command"),
            ("/effort", "show reasoning effort; /effort <off|low|medium|high|ultra>"),
            ("/new", "start a fresh conversation in this window"),
            ("/clear", "empty the visible transcript"),
            ("/status", "model, mode, effort, context and cost at a glance"),
            ("/export", "save the transcript as a markdown file"),
            ("/init", "write a starter .truecode/constraints.toml"),
            ("/sessions", "list saved sessions for this project"),
            ("/logs", "show the most recent recorded errors"),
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

    /// Completes the input to the best slash-command match, if there is one.
    ///
    /// Returns whether anything changed.
    pub fn complete_slash(&mut self) -> bool {
        let Some((name, _)) = self.completions().into_iter().next() else {
            return false;
        };
        if self.input.trim() == name {
            return false;
        }
        self.input = format!("{name} ");
        self.cursor = self.input.len();
        true
    }

    /// Clears the question once it has been answered.
    pub fn clear_question(&mut self) {
        self.question = None;
    }

    /// Records a local message in the transcript.
    pub fn note(&mut self, text: impl Into<String>) {
        self.entries.push(Entry::Assistant(text.into()));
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
  /model     show the current model; /model <id> switches, keeping the conversation
  /effort    show reasoning effort; /effort <off|low|medium|high|ultra> changes and saves it
  /new       start a fresh conversation in this window
  /clear     empty the visible transcript
  /status    model, mode, effort, context and cost at a glance
  /export    save the transcript as a markdown file
  /init      write a starter .truecode/constraints.toml
  /sessions  list saved sessions for this project
  /logs      show the most recent recorded errors
  /about     about true-code, the developer, licenses and updates
  /settings  themes, colours, typography and the boot intro
  /theme     show the theme; /theme <name> switches
  /quit      leave true-code
  /help      this list

         Keys: Enter send · Esc abort the running turn · Ctrl+C quit.
         Edit: ←/→ move · Ctrl+←/→ by word · Shift+←/→ select · Home/End line ends
               Ctrl+A select all · Ctrl+K/U cut to end/start · Ctrl+W delete word · Delete
         History: ↑/↓ recall earlier prompts.
         Scroll: PgUp/PgDn, Shift+↑/↓ or mouse wheel.
         Type / for suggestions, Tab completes.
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
    }

    /// Empties the visible transcript. The session log keeps everything.
    pub fn clear_transcript(&mut self) {
        self.entries.clear();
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

    /// Share of the context window currently occupied, in `0.0..=1.0`.
    ///
    /// Quality degrades long before a window is full, so this is shown as a health
    /// indicator rather than only as a limit warning.
    #[must_use]
    pub fn context_fill(&self) -> f64 {
        if self.context_window == 0 {
            return 0.0;
        }
        f64::from(self.usage.total_input()) / f64::from(self.context_window)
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
        _ => {}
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
    fn context_fill_reports_the_used_share() {
        let mut app = test_app();
        app.usage = Usage { input_tokens: 250, ..Usage::default() };
        assert!((app.context_fill() - 0.25).abs() < 1e-9);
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

        app.input = "/co".to_owned();
        let found = app.completions();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "/compact");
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
        assert_eq!(persisted.0.name, second);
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
    fn the_help_text_lists_settings_and_theme() {
        for command in ["/settings", "/theme"] {
            assert!(App::help_text().contains(command), "`{command}` is undocumented");
        }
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
