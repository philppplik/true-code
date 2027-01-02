//! Visible operating modes for TrueCode Pilot.
//!
//! The mode is never communicated by colour alone: every surface shows a
//! colour name, a symbol and a word.

use serde::{Deserialize, Serialize};

/// The four Pilot modes, from least to most active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PilotMode {
    /// Draws and points only; never changes the desktop.
    Guide,
    /// Proposes actions and asks before anything changes.
    Assist,
    /// Executes actions inside the safety gate.
    Drive,
    /// Produces a plan and performs no desktop action.
    DryRun,
}

/// What a mode is allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// May the mode show annotations or labels?
    pub show: bool,
    /// May the mode draw ink on the whiteboard overlay?
    pub draw: bool,
    /// May the mode propose actions?
    pub propose: bool,
    /// May the mode actually execute a desktop action?
    pub execute: bool,
    /// Does the mode ask before an action that changes something?
    pub confirm_mutations: bool,
    /// Does the mode stop after producing a plan?
    pub plan_only: bool,
}

/// Colour, symbol and word for a mode. Colour is never the only signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeVisual {
    /// Human-readable colour name (for example `"cyan"`).
    pub color: &'static str,
    /// A single glyph that is still distinguishable in monochrome.
    pub symbol: &'static str,
    /// The mode word shown next to the glyph.
    pub word: &'static str,
}

impl PilotMode {
    /// Every mode in stable display order.
    pub const ALL: [Self; 4] = [Self::Guide, Self::Assist, Self::Drive, Self::DryRun];

    /// Parses a mode name, accepting `dry-run`, `dry_run`, `dryrun` and `dry run`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match normalized.as_str() {
            "guide" | "guided" | "show" => Some(Self::Guide),
            "assist" | "assisted" | "ask" => Some(Self::Assist),
            "drive" | "driving" | "execute" => Some(Self::Drive),
            "dry-run" | "dryrun" | "plan" => Some(Self::DryRun),
            _ => None,
        }
    }

    /// The canonical CLI name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Guide => "guide",
            Self::Assist => "assist",
            Self::Drive => "drive",
            Self::DryRun => "dry-run",
        }
    }

    /// Colour, symbol and word for this mode.
    #[must_use]
    pub const fn visual(self) -> ModeVisual {
        match self {
            Self::Guide => ModeVisual { color: "cyan", symbol: "◎", word: "GUIDE" },
            Self::Assist => ModeVisual { color: "amber", symbol: "◆", word: "ASSIST" },
            Self::Drive => ModeVisual { color: "red", symbol: "▶", word: "DRIVE" },
            Self::DryRun => ModeVisual { color: "slate", symbol: "▷", word: "DRY-RUN" },
        }
    }

    /// A compact, accessible badge such as `"▶ DRIVE (red)"`.
    #[must_use]
    pub fn badge(self) -> String {
        let visual = self.visual();
        format!("{} {} ({})", visual.symbol, visual.word, visual.color)
    }

    /// Capabilities granted to this mode.
    #[must_use]
    pub const fn capabilities(self) -> Capabilities {
        match self {
            Self::Guide => Capabilities {
                show: true,
                draw: true,
                propose: true,
                execute: false,
                confirm_mutations: true,
                plan_only: false,
            },
            Self::Assist => Capabilities {
                show: true,
                draw: true,
                propose: true,
                execute: true,
                confirm_mutations: true,
                plan_only: false,
            },
            Self::Drive => Capabilities {
                show: true,
                draw: true,
                propose: true,
                execute: true,
                confirm_mutations: false,
                plan_only: false,
            },
            Self::DryRun => Capabilities {
                show: true,
                draw: true,
                propose: true,
                execute: false,
                confirm_mutations: false,
                plan_only: true,
            },
        }
    }

    /// A short plain-text permission summary.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Guide => "Shows and draws only; cannot click, type or change files.",
            Self::Assist => "Proposes actions and asks before anything changes.",
            Self::Drive => "Executes actions inside the safety gate; stop always wins.",
            Self::DryRun => "Plans only; nothing on the desktop or in files changes.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_accepts_spelling_variants() {
        assert_eq!(PilotMode::parse("Guide"), Some(PilotMode::Guide));
        assert_eq!(PilotMode::parse("dry_run"), Some(PilotMode::DryRun));
        assert_eq!(PilotMode::parse("dry run"), Some(PilotMode::DryRun));
        assert_eq!(PilotMode::parse("plan"), Some(PilotMode::DryRun));
        assert_eq!(PilotMode::parse("drive"), Some(PilotMode::Drive));
        assert_eq!(PilotMode::parse("unknown"), None);
    }

    #[test]
    fn state_is_never_encoded_only_as_colour() {
        for mode in PilotMode::ALL {
            let visual = mode.visual();
            assert!(!visual.color.is_empty());
            assert!(!visual.symbol.is_empty());
            assert!(!visual.word.is_empty());
            assert!(mode.badge().contains(visual.word));
            assert!(mode.badge().contains(visual.symbol));
            assert!(mode.badge().contains(visual.color));
        }
        let mut words: Vec<&str> = PilotMode::ALL.iter().map(|m| m.visual().word).collect();
        words.sort_unstable();
        words.dedup();
        assert_eq!(words.len(), PilotMode::ALL.len());
    }

    #[test]
    fn guide_and_dry_run_never_execute() {
        assert!(!PilotMode::Guide.capabilities().execute);
        assert!(PilotMode::Guide.capabilities().draw);
        assert!(!PilotMode::Guide.capabilities().plan_only);
        assert!(!PilotMode::DryRun.capabilities().execute);
        assert!(PilotMode::DryRun.capabilities().plan_only);
        assert!(PilotMode::Assist.capabilities().confirm_mutations);
        assert!(PilotMode::Drive.capabilities().execute);
        assert!(!PilotMode::Drive.capabilities().confirm_mutations);
    }
}
