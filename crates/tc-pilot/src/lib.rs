//! TrueCode Pilot: a fast, local, deterministic base for the desktop agent.
//!
//! The crate is pure Rust with no OS or network calls. It contains:
//!
//! * [`fast_path`] — deterministic command grammar for clear TUI/CLI utterances
//! * [`mode`] — Guide, Assist, Drive and Dry-run with colour, symbol and word
//! * [`safety`] — local safety gate with deny-by-default critical effects
//! * [`protocol`] — line-delimited streaming actions, cancel and warmup hints
//! * [`ledger`] — action receipts, undo history and "what did you just do?"
//! * [`ink`] — whiteboard primitives, POINT tags and click-through state
//! * [`lens`] — cursor/selection region capture planning and token savings
//! * [`voice`] — push-to-talk, barge-in, privacy shutters and takeover
//! * [`replay`] — portable lesson recipes, replay plans and recaps
//!
//! The crate is inspired by the ideas and protocols of DeskDive (MIT OR
//! Apache-2.0), freefall (MIT), opensky (MIT), open-skydive (MIT) and clicky
//! (MIT). No source code from those projects is copied here; see
//! `THIRD-PARTY-NOTICES.md` in the repository for attribution.

#![forbid(unsafe_code)]
#![allow(
    clippy::format_push_string,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::struct_excessive_bools
)]

pub mod action;
pub mod fast_path;
pub mod ink;
pub mod ledger;
pub mod lens;
pub mod mode;
pub mod protocol;
pub mod replay;
pub mod safety;
pub mod voice;

use serde::{Deserialize, Serialize};

pub use action::{Action, CheckKind, ScrollDirection};
pub use fast_path::{CompiledCommand, compile_fast_path};
pub use ink::{InkBoard, InkPoint, InkPrimitive, PointTag, Stroke};
pub use ledger::{ActionLedger, ActionReceipt, ArtifactRef};
pub use lens::{LensKind, LensPlan, ScreenRect, plan_lens};
pub use mode::{Capabilities, ModeVisual, PilotMode};
pub use protocol::{
    ActionStream, ActionStreamParser, DispatchClass, ProtocolAction, ProtocolError, StreamChunk,
    WarmupHint,
};
pub use replay::{
    Card, LessonRecipe, RecipeAssertion, RecipeStep, ReplayError, ReplayPlan, ReplayStep,
};
pub use safety::{
    CriticalRisk, SafetyDecision, SafetyOutcome, evaluate, is_critical_delete_target,
    normalize_path, sensitive_path_risk, shell_critical_risk,
};
pub use voice::{
    PrivacyState, STOP_LATENCY_BUDGET_MS, StopEvent, StopReason, StopSignal, TakeoverState,
    VoiceSession, VoiceState, detect_mouse_shake, is_stop_phrase,
};

/// Result of processing one utterance in a [`PilotSession`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnResult {
    /// Mode before the turn.
    pub mode_before: PilotMode,
    /// Mode after the turn (changes after "mode guide" etc.).
    pub mode_after: PilotMode,
    /// Local fast-path compilation result.
    pub compiled: CompiledCommand,
    /// Safety decision for the compiled action.
    pub safety: SafetyDecision,
    /// Plain-text response for the user.
    pub message: String,
    /// Receipt recorded during this turn, if any.
    pub receipt: Option<ActionReceipt>,
    /// True when the turn only planned or simulated because desktop execution
    /// is not part of the pure Rust slice.
    pub simulated: bool,
}

/// Pure in-memory Pilot session used by the CLI REPL and tests.
#[derive(Debug, Clone)]
pub struct PilotSession {
    mode: PilotMode,
    ledger: ActionLedger,
    voice: VoiceSession,
    takeover: TakeoverState,
    board: InkBoard,
}

impl PilotSession {
    /// Creates a session in the given mode with empty history.
    #[must_use]
    pub fn new(mode: PilotMode) -> Self {
        Self {
            mode,
            ledger: ActionLedger::new(),
            voice: VoiceSession::new(),
            takeover: TakeoverState::new(),
            board: InkBoard::new(),
        }
    }

    /// Current mode.
    #[must_use]
    pub const fn mode(&self) -> PilotMode {
        self.mode
    }

    /// Action ledger.
    #[must_use]
    pub const fn ledger(&self) -> &ActionLedger {
        &self.ledger
    }

    /// Whiteboard ink board.
    #[must_use]
    pub const fn board(&self) -> &InkBoard {
        &self.board
    }

    /// Voice and barge-in state.
    #[must_use]
    pub const fn voice(&self) -> &VoiceSession {
        &self.voice
    }

    /// Takeover controller.
    #[must_use]
    pub const fn takeover(&self) -> &TakeoverState {
        &self.takeover
    }

    /// Processes one utterance without performing any OS action.
    #[allow(clippy::too_many_lines)]
    pub fn handle_utterance(&mut self, utterance: &str, at_ms: u64) -> TurnResult {
        let mode_before = self.mode;
        let compiled = compile_fast_path(utterance);
        let safety = evaluate(self.mode, &compiled.action);
        let mut receipt = None;
        let mut simulated = false;
        let message;

        if matches!(compiled.action, Action::Stop) || is_stop_phrase(utterance) {
            let takeover = self.takeover.observe(StopSignal::StopPhrase);
            self.voice.emergency_stop();
            message = if let Some(event) = takeover {
                format!(
                    "Stopped immediately ({}). You have control.",
                    match event.reason {
                        StopReason::Escape => "Esc",
                        StopReason::StopPhrase => "stop phrase",
                        StopReason::MouseShake => "mouse shake",
                        StopReason::UserInput => "user input",
                        StopReason::StopButton => "stop button",
                    }
                )
            } else {
                "Stopped. You have control.".to_owned()
            };
        } else if matches!(compiled.action, Action::Unknown { .. }) {
            message = format!("Model needed: {}", compiled.reason);
        } else if !safety.is_permitted() {
            message = format!("{}: {}", safety.outcome.label(), safety.reason);
        } else if matches!(compiled.action, Action::SetMode { .. }) {
            if let Action::SetMode { mode } = compiled.action {
                self.mode = mode;
            }
            let visual = self.mode.badge();
            message = format!("Mode: {visual} — {}", self.mode.summary());
        } else if matches!(compiled.action, Action::QueryLast) {
            message = self.ledger.answer_last_action();
        } else if safety.outcome == SafetyOutcome::Confirm {
            message = format!(
                "CONFIRM: {} — {}. Re-run in drive mode to execute, or dry-run to plan.",
                compiled.action.summary(),
                safety.reason
            );
        } else if matches!(compiled.action, Action::Undo) {
            if let Some(undone) = self.ledger.undo_last() {
                message = format!("Undid #{}: {}.", undone.seq, undone.summary);
                receipt = Some(undone);
            } else {
                message = "Nothing to undo.".to_owned();
            }
        } else if matches!(compiled.action, Action::Repeat) {
            if let Some(action) = self.ledger.repeatable_action() {
                let repeated_safety = evaluate(self.mode, &action);
                if repeated_safety.is_permitted()
                    && repeated_safety.executes
                    && !self.mode.capabilities().plan_only
                {
                    let summary = action.summary();
                    let recorded = self.ledger.record(action, None, None, at_ms).clone();
                    receipt = Some(recorded);
                    message = format!(
                        "Repeat: {summary} (recorded in the local ledger; no OS effect in this preview)."
                    );
                    simulated = true;
                } else {
                    message = format!("Repeat: {} — {}", action.summary(), repeated_safety.reason);
                }
            } else {
                message = "Nothing to repeat yet.".to_owned();
            }
        } else if !safety.executes && self.mode.capabilities().plan_only {
            message = format!("Plan (dry-run, nothing executes): {}", compiled.action.summary());
            simulated = true;
        } else if safety.executes {
            if let Action::Draw { primitive } = &compiled.action {
                self.board.add_primitive(primitive.clone(), 0);
            }
            let summary = compiled.action.summary();
            let recorded = self.ledger.record(compiled.action.clone(), None, None, at_ms).clone();
            receipt = Some(recorded);
            message = format!(
                "Action: {summary} — recorded in the local ledger (no OS effect in this CLI preview)."
            );
            simulated = true;
        } else {
            if let Action::Draw { primitive } = &compiled.action {
                self.board.add_primitive(primitive.clone(), 0);
            }
            let summary = compiled.action.summary();
            let recorded = self.ledger.record(compiled.action.clone(), None, None, at_ms).clone();
            receipt = Some(recorded);
            message = format!("Display: {summary}");
        }

        TurnResult {
            mode_before,
            mode_after: self.mode,
            compiled,
            safety,
            message,
            receipt,
            simulated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_navigates_undo_repeat_and_mode_switch() {
        let mut session = PilotSession::new(PilotMode::Drive);
        let result = session.handle_utterance("click row 3", 100);
        assert!(result.safety.executes);
        assert!(result.simulated);
        assert!(result.receipt.is_some());
        assert_eq!(session.ledger().receipts().len(), 1);

        let query = session.handle_utterance("what did you just do?", 101);
        assert_eq!(query.message, "I click row 3.");
        assert_eq!(session.ledger().receipts().len(), 1);

        let undo = session.handle_utterance("undo", 102);
        assert!(undo.message.starts_with("Undid #1"));
        assert!(session.ledger().receipts()[0].undone);

        let repeat = session.handle_utterance("repeat", 103);
        assert!(repeat.message.starts_with("Repeat: click row 3"));
        assert_eq!(session.ledger().receipts().len(), 2);

        let mode = session.handle_utterance("mode guide", 104);
        assert_eq!(mode.mode_after, PilotMode::Guide);
        assert_eq!(session.mode(), PilotMode::Guide);
    }

    #[test]
    fn session_respects_mode_boundaries_and_model_fallback() {
        let mut guide = PilotSession::new(PilotMode::Guide);
        let denied = guide.handle_utterance("type hello", 1);
        assert_eq!(denied.safety.outcome, SafetyOutcome::Deny);
        assert!(denied.message.starts_with("DENY:"));
        assert!(guide.ledger().is_empty());

        let mut assist = PilotSession::new(PilotMode::Assist);
        let confirm = assist.handle_utterance("click row 1", 2);
        assert_eq!(confirm.safety.outcome, SafetyOutcome::Confirm);
        assert!(confirm.message.starts_with("CONFIRM:"));
        assert!(assist.ledger().is_empty());

        let mut dry = PilotSession::new(PilotMode::DryRun);
        let plan = dry.handle_utterance("run tests", 3);
        assert_eq!(plan.safety.outcome, SafetyOutcome::Allow);
        assert!(plan.message.starts_with("Plan (dry-run"));
        assert!(dry.ledger().is_empty());

        let unknown = assist.handle_utterance("please improve the architecture", 4);
        assert!(unknown.compiled.requires_model);
        assert!(unknown.message.starts_with("Model needed:"));
    }

    #[test]
    fn stop_closes_voice_state_and_pauses_driving_takeover() {
        let mut session = PilotSession::new(PilotMode::Drive);
        session.takeover.start_driving();
        session.voice.set_screen_capture(true);
        let result = session.handle_utterance("stop", 50);
        assert!(result.message.contains("Stopped immediately"));
        assert_eq!(session.voice().state(), VoiceState::Idle);
        assert!(!session.voice().privacy().screen_active);
        assert!(session.takeover().is_paused());
    }

    #[test]
    fn dangerous_actions_never_reach_the_ledger() {
        let mut session = PilotSession::new(PilotMode::Drive);
        let action = Action::Shell { command: "rm -rf /".to_owned() };
        let safety = evaluate(PilotMode::Drive, &action);
        assert_eq!(safety.outcome, SafetyOutcome::Deny);
        let result = session.handle_utterance("not a fast path command", 1);
        assert!(result.compiled.requires_model);
        assert!(session.ledger().is_empty());
    }
}
