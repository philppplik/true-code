//! Registry of true-code Labs features.
//!
//! Labs features are experimental and opted out by default. This module is the
//! single list of features the current binary understands; the CLI, TUI and
//! configuration validation all read from it so an unknown id is rejected
//! instead of being stored silently.
//!
//! Blood is early pre-alpha software. It may be unstable or unsafe, and the
//! `blood` lab is deliberately opt-in for that reason. See `docs/LABS.md`.

use std::fmt::Write as _;

/// One Labs feature this build can enable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabFeature {
    /// Stable id written into `[labs] enabled` and settings JSON.
    pub id: &'static str,
    /// Short human title.
    pub title: &'static str,
    /// What the feature does.
    pub summary: &'static str,
    /// Why the feature is still experimental.
    pub risk: &'static str,
}

/// Features implemented in this build. Keep sorted by id.
pub const FEATURES: &[LabFeature] = &[LabFeature {
    id: "blood",
    title: "Blood toolchain",
    summary: "Run fixed Blood verbs (version, check, lint, test, guide) through a local compiler.",
    risk: "Blood is early pre-alpha; its CLI and output can change without notice.",
}];

/// Finds a feature by id, ignoring case and surrounding whitespace.
#[must_use]
pub fn find(id: &str) -> Option<&'static LabFeature> {
    let needle = id.trim();
    if needle.is_empty() {
        return None;
    }
    FEATURES.iter().find(|feature| feature.id.eq_ignore_ascii_case(needle))
}

/// Returns the canonical id for a feature name, or a helpful error.
pub fn validate(id: &str) -> Result<String, String> {
    if let Some(feature) = find(id) {
        return Ok(feature.id.to_owned());
    }
    let known: Vec<&str> = FEATURES.iter().map(|feature| feature.id).collect();
    Err(format!(
        "unknown Labs feature `{}` — available: {} (see docs/LABS-IDEAS.md for the idea catalogue)",
        id.trim(),
        known.join(", ")
    ))
}

/// Lists available Labs feature ids.
#[must_use]
pub fn ids() -> Vec<&'static str> {
    FEATURES.iter().map(|feature| feature.id).collect()
}

/// Renders the feature catalogue without enabled state.
#[must_use]
pub fn describe_catalogue() -> String {
    let mut out = String::from("true-code Labs features (experimental, off by default):\n");
    for feature in FEATURES {
        let _ = writeln!(
            out,
            "- {} — {}: {}\n  Risk: {}",
            feature.id, feature.title, feature.summary, feature.risk
        );
    }
    out.push_str("\nEnable one with `truecode labs enable <id>` or `[labs] enabled = [...]`.");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blood_is_available_and_canonicalised() {
        assert_eq!(validate(" Blood ").expect("known feature"), "blood");
        assert!(find("BLOOD").is_some());
    }

    #[test]
    fn unknown_features_are_rejected_with_the_available_list() {
        let err = validate("teleport").expect_err("unknown must fail");
        assert!(err.contains("blood"), "unexpected: {err}");
        assert!(err.contains("teleport"), "unexpected: {err}");
    }

    #[test]
    fn catalogue_names_every_feature() {
        let text = describe_catalogue();
        for id in ids() {
            assert!(text.contains(id), "missing {id} in catalogue");
        }
        assert!(text.contains("pre-alpha"), "Blood risk must stay visible");
    }
}
