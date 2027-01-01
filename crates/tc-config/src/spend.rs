//! The local spend ledger.
//!
//! Costs are already tracked per session in the append-only event log. This
//! ledger answers the question a session log cannot: what has true-code cost
//! across every project, today, this month and in total. It lives in the user
//! config folder as `spend.json` — no network, no account, nothing leaves this
//! machine.
//!
//! Recording must never break a run: a full disk or a read-only home directory
//! degrades to a warning, not a failed turn.

use std::path::PathBuf;

use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};

/// One billed turn, as stored in the ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpendEntry {
    /// UTC timestamp, RFC 3339.
    pub at: String,
    /// Model that billed the turn.
    pub model: String,
    /// Tokens consumed by the turn.
    #[serde(default)]
    pub tokens: u32,
    /// Money spent on the turn, in USD.
    pub usd: f64,
}

/// The whole ledger.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpendLedger {
    /// Entries in insertion order, oldest first.
    #[serde(default)]
    pub entries: Vec<SpendEntry>,
}

/// Totals over the ledger, prepared for `/spent`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpendSummary {
    /// Money spent since midnight UTC.
    pub today_usd: f64,
    /// Money spent in the current calendar month.
    pub month_usd: f64,
    /// Money spent over the whole ledger.
    pub total_usd: f64,
    /// Number of billed turns recorded.
    pub turns: usize,
    /// Per-model totals, most expensive first: `(model, usd, turns)`.
    pub models: Vec<(String, f64, usize)>,
    /// Daily totals for the last 14 days, oldest first: `(YYYY-MM-DD, usd)`.
    pub days: Vec<(String, f64)>,
}

/// How many days of entries the ledger keeps before pruning old rows.
const KEEP_DAYS: i64 = 400;

impl SpendLedger {
    /// Loads the ledger from disk. A missing or corrupt file is an empty ledger:
    /// the cost display must still work, and losing history is not fatal.
    #[must_use]
    pub fn load() -> Self {
        let Some(path) = ledger_path() else {
            return Self::default();
        };
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// Writes the ledger atomically enough for a single-user config file.
    pub fn save(&self) -> Result<PathBuf, String> {
        let path = ledger_path().ok_or_else(|| "no home directory found".to_owned())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|err| err.to_string())?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, body).map_err(|err| err.to_string())?;
        std::fs::rename(&temporary, &path).map_err(|err| err.to_string())?;
        Ok(path)
    }

    /// Adds one turn and prunes entries older than `KEEP_DAYS`.
    pub fn push(&mut self, at: DateTime<Utc>, model: &str, tokens: u32, usd: f64) {
        self.entries.push(SpendEntry { at: at.to_rfc3339(), model: model.to_owned(), tokens, usd });
        let cutoff = at - chrono::Duration::days(KEEP_DAYS);
        self.entries.retain(|entry| parse_at(&entry.at).is_none_or(|time| time >= cutoff));
    }

    /// Computes totals as of `now`.
    #[must_use]
    pub fn summary_at(&self, now: DateTime<Utc>) -> SpendSummary {
        let mut summary = SpendSummary { turns: self.entries.len(), ..SpendSummary::default() };
        let mut models: std::collections::HashMap<String, (f64, usize)> =
            std::collections::HashMap::new();
        let mut days: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();

        let today = now.date_naive();
        for entry in &self.entries {
            let Some(at) = parse_at(&entry.at) else {
                continue;
            };
            let date = at.date_naive();
            summary.total_usd += entry.usd;
            if date == today {
                summary.today_usd += entry.usd;
            }
            if date.year() == today.year() && date.month() == today.month() {
                summary.month_usd += entry.usd;
            }
            let model = models.entry(entry.model.clone()).or_insert((0.0, 0));
            model.0 += entry.usd;
            model.1 += 1;
            let day = days.entry(date.format("%Y-%m-%d").to_string()).or_insert(0.0);
            *day += entry.usd;
        }

        let mut model_rows: Vec<(String, f64, usize)> =
            models.into_iter().map(|(name, (usd, turns))| (name, usd, turns)).collect();
        model_rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        summary.models = model_rows;

        let start = today - chrono::Duration::days(13);
        let mut days_out = Vec::new();
        for offset in 0..14 {
            let date = start + chrono::Duration::days(offset);
            let key = date.format("%Y-%m-%d").to_string();
            days_out.push((key.clone(), days.get(&key).copied().unwrap_or(0.0)));
        }
        summary.days = days_out;
        summary
    }

    /// Money spent in the current calendar month as of `now`.
    #[must_use]
    pub fn month_usd(&self, now: DateTime<Utc>) -> f64 {
        self.summary_at(now).month_usd
    }

    /// Money spent since midnight UTC as of `now`.
    #[must_use]
    pub fn today_usd(&self, now: DateTime<Utc>) -> f64 {
        self.summary_at(now).today_usd
    }
}

/// Parses a stored timestamp, ignoring malformed rows.
fn parse_at(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw).ok().map(|time| time.with_timezone(&Utc))
}

/// Where the spend ledger lives: the user config folder.
#[must_use]
pub fn ledger_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "true-code")
        .map(|dirs| dirs.config_dir().join("spend.json"))
}

/// Records one billed turn in the local ledger.
///
/// Returns the error as text instead of failing the turn: a broken ledger must
/// not break the work that produced the cost.
pub fn record(model: &str, tokens: u32, usd: f64) -> Result<(), String> {
    if !usd.is_finite() || usd < 0.0 {
        return Ok(());
    }
    let mut ledger = SpendLedger::load();
    ledger.push(Utc::now(), model, tokens, usd);
    ledger.save().map(|_| ())
}

/// Totals for the current ledger, as of now.
#[must_use]
pub fn summary() -> SpendSummary {
    SpendLedger::load().summary_at(Utc::now())
}

/// Empties the ledger file after keeping nothing. Used by `/spent reset`.
pub fn clear() -> Result<(), String> {
    SpendLedger::default().save().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2027-01-15T12:00:00Z")
            .expect("valid timestamp")
            .with_timezone(&Utc)
    }

    #[test]
    fn totals_split_today_month_and_all_time() {
        let now = fixed_now();
        let mut ledger = SpendLedger::default();
        ledger.push(now - chrono::Duration::days(40), "old/model", 10, 2.0);
        ledger.push(
            DateTime::parse_from_rfc3339("2027-01-02T08:00:00Z")
                .expect("valid")
                .with_timezone(&Utc),
            "a/model",
            100,
            0.5,
        );
        ledger.push(now, "a/model", 50, 0.25);

        let summary = ledger.summary_at(now);
        assert!((summary.today_usd - 0.25).abs() < 1e-9);
        assert!((summary.month_usd - 0.75).abs() < 1e-9);
        assert!((summary.total_usd - 2.75).abs() < 1e-9);
        assert_eq!(summary.turns, 3);
        assert_eq!(summary.models[0].0, "old/model");
        assert_eq!(summary.days.len(), 14);
        assert!((summary.days[13].1 - 0.25).abs() < 1e-9);
    }

    #[test]
    fn old_entries_are_pruned_on_push() {
        let now = fixed_now();
        let mut ledger = SpendLedger::default();
        ledger.push(now - chrono::Duration::days(KEEP_DAYS + 1), "ancient", 1, 1.0);
        ledger.push(now, "current", 1, 0.5);
        assert_eq!(ledger.entries.len(), 1);
        assert_eq!(ledger.entries[0].model, "current");
    }

    #[test]
    fn malformed_timestamps_are_skipped_not_fatal() {
        let mut ledger = SpendLedger::default();
        ledger.entries.push(SpendEntry {
            at: "not a date".to_owned(),
            model: "m".to_owned(),
            tokens: 0,
            usd: 99.0,
        });
        let summary = ledger.summary_at(fixed_now());
        assert!(summary.total_usd.abs() < 1e-9);
    }
}
