//! Action ledger and receipts: every action leaves a trace, a thumbnail
//! reference and an undo entry.

use serde::{Deserialize, Serialize};

use crate::action::Action;

/// A content-addressed before/after artifact reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// Content hash or placeholder hash.
    pub hash: String,
    /// Short human label, e.g. `"before"` or a file path.
    pub label: String,
}

impl ArtifactRef {
    /// Builds a reference from a label and content bytes using a small,
    /// dependency-free FNV-1a fingerprint. This is an identifier for local
    /// receipts, not a cryptographic signature.
    #[must_use]
    pub fn from_bytes(label: &str, bytes: &[u8]) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self { hash: format!("{hash:016x}"), label: label.to_owned() }
    }

    /// A compact placeholder thumbnail for terminal reports.
    #[must_use]
    pub fn thumbnail(&self) -> String {
        let short = &self.hash[..self.hash.len().min(8)];
        format!("▣ {} #{short}", self.label)
    }
}

/// One receipt in the action history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionReceipt {
    /// Monotonic sequence number.
    pub seq: u64,
    /// Caller-supplied timestamp in milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The action that was performed.
    pub action: Action,
    /// Short description shown in history and spoken answers.
    pub summary: String,
    /// State before the action, if any.
    pub before: Option<ArtifactRef>,
    /// State after the action, if any.
    pub after: Option<ArtifactRef>,
    /// Whether undo can reverse this action.
    pub undoable: bool,
    /// Whether undo has already reversed it.
    pub undone: bool,
}

impl ActionReceipt {
    /// A short line for the history view and "what did you just do?".
    #[must_use]
    pub fn headline(&self) -> String {
        format!("#{} {}", self.seq, self.summary)
    }

    /// A compact placeholder for the before/after thumbnails.
    #[must_use]
    pub fn thumbnail_line(&self) -> String {
        let before = self.before.as_ref().map_or_else(|| "—".to_owned(), ArtifactRef::thumbnail);
        let after = self.after.as_ref().map_or_else(|| "—".to_owned(), ArtifactRef::thumbnail);
        format!("{before} → {after}")
    }
}

/// Ordered history of actions with undo and replay support.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionLedger {
    /// Receipts in execution order.
    receipts: Vec<ActionReceipt>,
    next_seq: u64,
    last_repeatable: Option<Action>,
}

impl Default for ActionLedger {
    fn default() -> Self {
        Self { receipts: Vec::new(), next_seq: 1, last_repeatable: None }
    }
}

impl ActionLedger {
    /// Creates an empty ledger.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an action and returns its receipt.
    pub fn record(
        &mut self,
        action: Action,
        before: Option<ArtifactRef>,
        after: Option<ArtifactRef>,
        at_ms: u64,
    ) -> &ActionReceipt {
        let seq = self.next_seq;
        self.next_seq += 1;
        let summary = action.summary();
        let undoable = action.is_undoable();
        if !matches!(action, Action::QueryLast | Action::Stop | Action::SetMode { .. }) {
            self.last_repeatable = Some(action.clone());
        }
        let receipt =
            ActionReceipt { seq, at_ms, action, summary, before, after, undoable, undone: false };
        self.receipts.push(receipt);
        self.receipts.last().expect("just pushed")
    }

    /// Every receipt in order.
    #[must_use]
    pub fn receipts(&self) -> &[ActionReceipt] {
        &self.receipts
    }

    /// The newest receipt.
    #[must_use]
    pub fn last(&self) -> Option<&ActionReceipt> {
        self.receipts.last()
    }

    /// A plain-text answer to "what did you just do?".
    ///
    /// History-query receipts are skipped so asking again does not replace the
    /// answer with "I report the last action".
    #[must_use]
    pub fn answer_last_action(&self) -> String {
        let Some(last) =
            self.receipts.iter().rev().find(|receipt| !matches!(receipt.action, Action::QueryLast))
        else {
            return "I have not done anything yet.".to_owned();
        };
        if last.undone {
            format!("I {} (and then undid it).", last.summary)
        } else {
            format!("I {}.", last.summary)
        }
    }

    /// Marks the newest undoable, not-yet-undone receipt as undone.
    pub fn undo_last(&mut self) -> Option<ActionReceipt> {
        let index =
            self.receipts.iter().rposition(|receipt| receipt.undoable && !receipt.undone)?;
        let receipt = &mut self.receipts[index];
        receipt.undone = true;
        Some(receipt.clone())
    }

    /// The action the user most recently asked to repeat or undo.
    #[must_use]
    pub fn repeatable_action(&self) -> Option<Action> {
        if let Some(action) = &self.last_repeatable {
            return Some(action.clone());
        }
        self.receipts
            .iter()
            .rev()
            .find(|receipt| receipt.undoable)
            .map(|receipt| receipt.action.clone())
    }

    /// True when no action was recorded yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.receipts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_get_sequence_numbers_and_thumbnails() {
        let mut ledger = ActionLedger::new();
        let before = ArtifactRef::from_bytes("before", b"one");
        let after = ArtifactRef::from_bytes("after", b"two");
        assert_ne!(before.hash, after.hash);
        let receipt = ledger
            .record(Action::ClickRow { row: 3 }, Some(before), Some(after), chrono_like_ms())
            .clone();
        assert_eq!(receipt.seq, 1);
        assert_eq!(receipt.summary, "click row 3");
        assert!(receipt.undoable);
        assert!(receipt.thumbnail_line().contains('→'));
        let second = ledger.record(Action::QueryLast, None, None, 2).clone();
        assert_eq!(second.seq, 2);
        assert_eq!(ledger.receipts().len(), 2);
    }

    fn chrono_like_ms() -> u64 {
        1_700_000_000_000
    }

    #[test]
    fn what_did_you_just_do_reads_the_latest_receipt() {
        let mut ledger = ActionLedger::new();
        assert_eq!(ledger.answer_last_action(), "I have not done anything yet.");
        ledger.record(Action::RunCheck { check: crate::action::CheckKind::Test }, None, None, 10);
        ledger.record(Action::QueryLast, None, None, 11);
        assert_eq!(ledger.answer_last_action(), "I run tests.");
        ledger.record(Action::TypeText { text: "hello".to_owned() }, None, None, 12);
        assert_eq!(ledger.answer_last_action(), "I type `hello`.");
    }

    #[test]
    fn undo_skips_non_undoable_entries_and_marks_receipts() {
        let mut ledger = ActionLedger::new();
        ledger.record(Action::TypeText { text: "one".to_owned() }, None, None, 1);
        ledger.record(Action::TypeText { text: "two".to_owned() }, None, None, 2);
        ledger.record(Action::QueryLast, None, None, 3);
        let undone = ledger.undo_last().expect("undoable entry");
        assert_eq!(undone.summary, "type `two`");
        assert!(ledger.receipts()[1].undone);
        assert!(ledger.answer_last_action().contains("and then undid it"));
        let undone = ledger.undo_last().expect("first entry");
        assert_eq!(undone.summary, "type `one`");
        assert!(ledger.undo_last().is_none());
    }

    #[test]
    fn repeat_returns_last_action_and_ledger_roundtrips_json() {
        let mut ledger = ActionLedger::new();
        ledger.record(Action::ClickRow { row: 2 }, None, None, 5);
        ledger.record(Action::SetMode { mode: crate::mode::PilotMode::Guide }, None, None, 6);
        assert_eq!(ledger.repeatable_action(), Some(Action::ClickRow { row: 2 }));
        let raw = serde_json::to_string(&ledger).expect("serialize");
        let restored: ActionLedger = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(restored, ledger);
    }
}
