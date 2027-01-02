//! Portable lesson and workflow recipes: save, load, replay-plan and recap.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::action::Action;
use crate::ledger::{ActionLedger, ActionReceipt};
use crate::mode::PilotMode;
use crate::safety::{SafetyDecision, evaluate};

/// Current recipe format version.
pub const RECIPE_VERSION: u32 = 1;

/// Errors from loading or saving recipes.
#[derive(Debug, Error)]
pub enum ReplayError {
    /// The JSON could not be parsed.
    #[error("recipe JSON is invalid: {0}")]
    InvalidJson(#[from] serde_json::Error),
    /// The recipe uses an unsupported format version.
    #[error("unsupported recipe version {0}; expected {RECIPE_VERSION}")]
    UnsupportedVersion(u32),
    /// A recipe needs a non-empty title.
    #[error("recipe needs a non-empty title")]
    EmptyTitle,
}

fn default_version() -> u32 {
    RECIPE_VERSION
}

/// One step in a recipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecipeStep {
    /// Action to replay.
    pub action: Action,
    /// Optional teaching note shown with the step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A check or observation that should hold after the steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeAssertion {
    /// Plain-language description of the expected result.
    pub description: String,
}

/// A flashcard generated from or attached to a lesson.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Question or prompt.
    pub front: String,
    /// Answer or explanation.
    pub back: String,
}

/// A portable lesson or workflow recipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LessonRecipe {
    /// Format version.
    #[serde(default = "default_version")]
    pub version: u32,
    /// Recipe title.
    pub title: String,
    /// Optional one-paragraph description.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Ordered steps.
    #[serde(default)]
    pub steps: Vec<RecipeStep>,
    /// Assertions to check after replay.
    #[serde(default)]
    pub assertions: Vec<RecipeAssertion>,
    /// Flashcards for review.
    #[serde(default)]
    pub cards: Vec<Card>,
}

impl LessonRecipe {
    /// Creates an empty recipe with the current version.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            version: RECIPE_VERSION,
            title: title.into(),
            description: String::new(),
            steps: Vec::new(),
            assertions: Vec::new(),
            cards: Vec::new(),
        }
    }

    /// Appends a step.
    pub fn add_step(&mut self, action: Action, note: Option<String>) -> &mut Self {
        self.steps.push(RecipeStep { action, note });
        self
    }

    /// Appends an assertion.
    pub fn add_assertion(&mut self, description: impl Into<String>) -> &mut Self {
        self.assertions.push(RecipeAssertion { description: description.into() });
        self
    }

    /// Appends a flashcard.
    pub fn add_card(&mut self, front: impl Into<String>, back: impl Into<String>) -> &mut Self {
        self.cards.push(Card { front: front.into(), back: back.into() });
        self
    }

    /// Serialises the recipe as pretty JSON.
    pub fn to_json_pretty(&self) -> Result<String, ReplayError> {
        serde_json::to_string_pretty(self).map_err(ReplayError::from)
    }

    /// Loads a recipe from JSON and validates its envelope fields.
    pub fn from_json(raw: &str) -> Result<Self, ReplayError> {
        let recipe: Self = serde_json::from_str(raw)?;
        if recipe.version != RECIPE_VERSION {
            return Err(ReplayError::UnsupportedVersion(recipe.version));
        }
        if recipe.title.trim().is_empty() {
            return Err(ReplayError::EmptyTitle);
        }
        Ok(recipe)
    }

    /// Records an action ledger as a replayable workflow recipe.
    #[must_use]
    pub fn from_ledger(title: impl Into<String>, ledger: &ActionLedger) -> Self {
        let mut recipe = Self::new(title);
        for receipt in ledger.receipts() {
            recipe.add_step(
                receipt.action.clone(),
                Some(format!("Receipt #{}: {}", receipt.seq, receipt.summary)),
            );
        }
        if !ledger.is_empty() {
            recipe.add_assertion("Every replayed action appears in the new action ledger.");
        }
        recipe
    }

    /// Builds a replay plan without executing anything.
    ///
    /// Every step goes through the safety gate for the selected mode. A denied
    /// step stays in the plan with outcome `deny`; the caller must not run it.
    #[must_use]
    pub fn replay_plan(&self, mode: PilotMode) -> ReplayPlan {
        let steps: Vec<ReplayStep> = self
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| ReplayStep {
                index: index + 1,
                action: step.action.clone(),
                note: step.note.clone(),
                safety: evaluate(mode, &step.action),
            })
            .collect();
        let blocked = steps.iter().filter(|step| !step.safety.is_permitted()).count();
        ReplayPlan {
            recipe_title: self.title.clone(),
            mode,
            steps,
            assertions: self.assertions.clone(),
            blocked,
        }
    }

    /// Renders a Markdown recap poster and flashcard set.
    #[must_use]
    pub fn recap_markdown(&self, receipts: &[ActionReceipt]) -> String {
        let mut out = String::new();
        out.push_str(&format!("# Recap: {}\n\n", self.title));
        if !self.description.trim().is_empty() {
            out.push_str(self.description.trim());
            out.push_str("\n\n");
        }
        if !self.steps.is_empty() {
            out.push_str("## Steps\n\n");
            for (index, step) in self.steps.iter().enumerate() {
                out.push_str(&format!("{}. {}", index + 1, step.action.summary()));
                if let Some(note) = &step.note
                    && !note.trim().is_empty()
                {
                    out.push_str(&format!(" — {}", note.trim()));
                }
                out.push('\n');
            }
            out.push('\n');
        }
        if !receipts.is_empty() {
            out.push_str("## Receipts\n\n");
            for receipt in receipts {
                out.push_str(&format!(
                    "- #{} {} ({}) — {}\n",
                    receipt.seq,
                    receipt.summary,
                    if receipt.undone { "undone" } else { "done" },
                    receipt.thumbnail_line()
                ));
            }
            out.push('\n');
        }
        if !self.assertions.is_empty() {
            out.push_str("## Checks\n\n");
            for assertion in &self.assertions {
                out.push_str(&format!("- [ ] {}\n", assertion.description));
            }
            out.push('\n');
        }
        if !self.cards.is_empty() {
            out.push_str("## Flashcards\n\n");
            for card in &self.cards {
                out.push_str(&format!("- **{}** — {}\n", card.front, card.back));
            }
            out.push('\n');
        }
        out
    }

    /// Renders only the flashcard deck as Markdown.
    #[must_use]
    pub fn cards_markdown(&self) -> String {
        let mut out = String::new();
        for card in &self.cards {
            out.push_str(&format!("- **{}** — {}\n", card.front, card.back));
        }
        out
    }
}

/// One step of a replay plan after safety evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayStep {
    /// One-based step number.
    pub index: usize,
    /// Action to replay.
    pub action: Action,
    /// Optional teaching note.
    pub note: Option<String>,
    /// Safety decision for the selected mode.
    pub safety: SafetyDecision,
}

/// A replay plan for a recipe in a given mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayPlan {
    /// Recipe title.
    pub recipe_title: String,
    /// Mode used for safety checks.
    pub mode: PilotMode,
    /// Evaluated steps.
    pub steps: Vec<ReplayStep>,
    /// Assertions to check afterwards.
    pub assertions: Vec<RecipeAssertion>,
    /// Number of steps the safety gate denied.
    pub blocked: usize,
}

impl ReplayPlan {
    /// True when no step is denied.
    #[must_use]
    pub fn is_fully_permitted(&self) -> bool {
        self.blocked == 0
    }

    /// Plain-text plan for CLI output.
    #[must_use]
    pub fn render_text(&self) -> String {
        let mut out = format!(
            "Recipe: {}\nMode: {}\nSteps: {} ({} blocked by the safety gate)\n",
            self.recipe_title,
            self.mode.badge(),
            self.steps.len(),
            self.blocked
        );
        for step in &self.steps {
            out.push_str(&format!(
                "{}. [{}] {}\n",
                step.index,
                step.safety.outcome.label(),
                step.action.summary()
            ));
            if let Some(note) = &step.note {
                out.push_str(&format!("   note: {note}\n"));
            }
            out.push_str(&format!("   safety: {}\n", step.safety.reason));
        }
        if !self.assertions.is_empty() {
            out.push_str("Checks:\n");
            for assertion in &self.assertions {
                out.push_str(&format!("- {}\n", assertion.description));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::CheckKind;
    use crate::ledger::ArtifactRef;
    use crate::mode::PilotMode;

    fn sample_recipe() -> LessonRecipe {
        let mut recipe = LessonRecipe::new("TCP handshake");
        recipe.description = "Three steps, drawn while explaining.".to_owned();
        recipe.add_step(
            Action::Explain { target: Some("TCP handshake".to_owned()) },
            Some("Start with the idea".to_owned()),
        );
        recipe.add_step(Action::RunCheck { check: CheckKind::Test }, None);
        recipe.add_assertion("Checks pass afterwards");
        recipe.add_card("What starts a TCP connection?", "SYN from the client");
        recipe
    }

    #[test]
    fn recipes_roundtrip_json() {
        let recipe = sample_recipe();
        let raw = recipe.to_json_pretty().expect("serialise");
        let restored = LessonRecipe::from_json(&raw).expect("parse");
        assert_eq!(restored, recipe);
        assert!(raw.contains("\"version\": 1"));
        assert!(raw.contains("SYN from the client"));
    }

    #[test]
    fn invalid_recipes_are_rejected() {
        assert!(matches!(LessonRecipe::from_json("{bad"), Err(ReplayError::InvalidJson(_))));
        assert!(matches!(
            LessonRecipe::from_json(r#"{"version":99,"title":"x"}"#),
            Err(ReplayError::UnsupportedVersion(99))
        ));
        assert!(matches!(
            LessonRecipe::from_json(r#"{"version":1,"title":"  "}"#),
            Err(ReplayError::EmptyTitle)
        ));
    }

    #[test]
    fn replay_plan_checks_every_step_against_the_mode() {
        let mut recipe = LessonRecipe::new("Safety");
        recipe.add_step(Action::Explain { target: None }, None);
        recipe.add_step(Action::ClickRow { row: 2 }, None);
        recipe.add_step(Action::Shell { command: "rm -rf /".to_owned() }, None);

        let guide = recipe.replay_plan(PilotMode::Guide);
        assert_eq!(guide.steps.len(), 3);
        assert_eq!(guide.steps[0].safety.outcome, crate::safety::SafetyOutcome::Allow);
        assert_eq!(guide.steps[1].safety.outcome, crate::safety::SafetyOutcome::Deny);
        assert_eq!(guide.steps[2].safety.outcome, crate::safety::SafetyOutcome::Deny);
        assert_eq!(guide.blocked, 2);
        assert!(!guide.is_fully_permitted());

        let assist = recipe.replay_plan(PilotMode::Assist);
        assert_eq!(assist.steps[1].safety.outcome, crate::safety::SafetyOutcome::Confirm);
        assert_eq!(assist.steps[2].safety.outcome, crate::safety::SafetyOutcome::Deny);

        let drive = recipe.replay_plan(PilotMode::Drive);
        assert_eq!(drive.steps[1].safety.outcome, crate::safety::SafetyOutcome::Allow);
        assert_eq!(drive.steps[2].safety.outcome, crate::safety::SafetyOutcome::Deny);
        assert!(drive.render_text().contains("[DENY]"));
    }

    #[test]
    fn ledger_builds_a_recipe_and_recap_contains_cards_and_receipts() {
        let mut ledger = ActionLedger::new();
        let after = ArtifactRef::from_bytes("after", b"ok");
        ledger.record(Action::ClickRow { row: 2 }, None, Some(after), 100);
        let recipe = LessonRecipe::from_ledger("Workflow", &ledger);
        assert_eq!(recipe.steps.len(), 1);
        assert_eq!(recipe.steps[0].action, Action::ClickRow { row: 2 });
        assert_eq!(recipe.assertions.len(), 1);

        let mut lesson = sample_recipe();
        lesson.description.clear();
        let markdown = lesson.recap_markdown(ledger.receipts());
        assert!(markdown.contains("# Recap: TCP handshake"));
        assert!(markdown.contains("## Steps"));
        assert!(markdown.contains("## Receipts"));
        assert!(markdown.contains("#1 click row 2"));
        assert!(markdown.contains("## Flashcards"));
        assert!(markdown.contains("SYN from the client"));
        assert!(lesson.cards_markdown().contains("TCP connection"));
    }
}
