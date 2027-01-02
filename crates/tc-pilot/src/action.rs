//! Structured Pilot actions shared by the fast path, safety gate and ledger.

use serde::{Deserialize, Serialize};

use crate::ink::InkPrimitive;
use crate::mode::PilotMode;

/// Direction for scroll actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    /// Scroll down.
    Down,
    /// Scroll up.
    Up,
}

/// Deterministic project check that needs no model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    /// Show repository status.
    Status,
    /// Run tests.
    Test,
    /// Format code.
    Format,
}

/// An action the Pilot can plan, draw or execute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Scroll a view.
    Scroll {
        /// Direction.
        direction: ScrollDirection,
        /// Optional line/page amount.
        amount: Option<u32>,
    },
    /// Open a project or folder.
    OpenProject {
        /// Optional folder name or path.
        path: Option<String>,
    },
    /// Click a visible row in a list or editor.
    ClickRow {
        /// One-based row number.
        row: u32,
    },
    /// Click a screen coordinate.
    ClickPoint {
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
    },
    /// Type literal text into the focused control.
    TypeText {
        /// Text to type.
        text: String,
    },
    /// Search the project.
    Search {
        /// Query text.
        query: String,
    },
    /// Run a deterministic check.
    RunCheck {
        /// Which check.
        check: CheckKind,
    },
    /// Explain what is under the cursor or a named target.
    Explain {
        /// Optional target description.
        target: Option<String>,
    },
    /// Stop immediately.
    Stop,
    /// Undo the last reversible action.
    Undo,
    /// Repeat the last action.
    Repeat,
    /// Ask what was just done.
    QueryLast,
    /// Switch the visible mode.
    SetMode {
        /// New mode.
        mode: PilotMode,
    },
    /// Draw a whiteboard primitive.
    Draw {
        /// Primitive to draw.
        primitive: InkPrimitive,
    },
    /// Run a shell command (always checked by the safety gate).
    Shell {
        /// Command line.
        command: String,
    },
    /// Press a key or key combination.
    PressKey {
        /// Key name.
        key: String,
    },
    /// Open an application by name.
    OpenApp {
        /// Application name.
        name: String,
    },
    /// The local grammar did not understand the utterance.
    Unknown {
        /// Original utterance.
        utterance: String,
    },
}

impl Action {
    /// True for actions that only show, draw, explain or control the Pilot itself.
    #[must_use]
    pub const fn is_display_only(&self) -> bool {
        matches!(
            self,
            Self::Draw { .. }
                | Self::Explain { .. }
                | Self::Stop
                | Self::SetMode { .. }
                | Self::QueryLast
        )
    }

    /// True when the action changes the desktop, project state or runs a command.
    #[must_use]
    pub const fn is_mutating(&self) -> bool {
        !self.is_display_only()
    }

    /// True when "what did you just do?" and "undo" should see this action.
    #[must_use]
    pub const fn is_undoable(&self) -> bool {
        matches!(
            self,
            Self::OpenProject { .. }
                | Self::ClickRow { .. }
                | Self::ClickPoint { .. }
                | Self::TypeText { .. }
                | Self::Search { .. }
                | Self::RunCheck { .. }
                | Self::Shell { .. }
                | Self::PressKey { .. }
                | Self::OpenApp { .. }
                | Self::Scroll { .. }
        )
    }

    /// A short one-line description for plans, receipts and logs.
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::Scroll { direction, amount } => {
                let dir = match direction {
                    ScrollDirection::Down => "down",
                    ScrollDirection::Up => "up",
                };
                match amount {
                    Some(amount) => format!("scroll {dir} {amount} line(s)"),
                    None => format!("scroll {dir}"),
                }
            }
            Self::OpenProject { path } => match path {
                Some(path) => format!("open project `{path}`"),
                None => "open the current project".to_owned(),
            },
            Self::ClickRow { row } => format!("click row {row}"),
            Self::ClickPoint { x, y } => format!("click at ({x}, {y})"),
            Self::TypeText { text } => {
                let shown = if text.chars().count() > 60 {
                    format!("{}…", text.chars().take(60).collect::<String>())
                } else {
                    text.clone()
                };
                format!("type `{shown}`")
            }
            Self::Search { query } => format!("search for `{query}`"),
            Self::RunCheck { check } => match check {
                CheckKind::Status => "show project status".to_owned(),
                CheckKind::Test => "run tests".to_owned(),
                CheckKind::Format => "format code".to_owned(),
            },
            Self::Explain { target } => match target {
                Some(target) => format!("explain `{target}`"),
                None => "explain what is under the cursor".to_owned(),
            },
            Self::Stop => "stop immediately".to_owned(),
            Self::Undo => "undo the last action".to_owned(),
            Self::Repeat => "repeat the last action".to_owned(),
            Self::QueryLast => "report the last action".to_owned(),
            Self::SetMode { mode } => format!("switch to {} mode", mode.name()),
            Self::Draw { primitive } => {
                format!("draw {} on the whiteboard", primitive_name(primitive))
            }
            Self::Shell { command } => format!("run shell command `{command}`"),
            Self::PressKey { key } => format!("press `{key}`"),
            Self::OpenApp { name } => format!("open `{name}`"),
            Self::Unknown { utterance } => format!("ask the model about `{utterance}`"),
        }
    }
}

fn primitive_name(primitive: &InkPrimitive) -> &'static str {
    match primitive {
        InkPrimitive::Line { .. } => "a line",
        InkPrimitive::Arrow { .. } => "an arrow",
        InkPrimitive::Freehand { .. } => "a freehand stroke",
        InkPrimitive::Circle { .. } => "a circle",
        InkPrimitive::Rect { .. } => "a box",
        InkPrimitive::Text { .. } => "text",
        InkPrimitive::Group(_) => "an annotation",
    }
}
