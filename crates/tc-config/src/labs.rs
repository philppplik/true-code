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
pub const FEATURES: &[LabFeature] = &[
    LabFeature {
        id: "blood",
        title: "Blood toolchain",
        summary: "Run fixed Blood verbs (version, check, lint, test, guide) through a local compiler.",
        risk: "Blood is early pre-alpha; its CLI and output can change without notice.",
    },
    LabFeature {
        id: "blood-probe",
        title: "Blood package and toolchain probe",
        summary: "Read-only probe of local Blood manifests and `blood --version` with clear guidance.",
        risk: "Blood is pre-alpha; probes never download tools or guess unsupported flags.",
    },
    LabFeature {
        id: "ci-triage",
        title: "CI failure triage bridge",
        summary: "Map CI log failure headlines to files and lines without fetching anything.",
        risk: "Heuristic log parsing; review the mapped locations before editing.",
    },
    LabFeature {
        id: "deps-diff",
        title: "Local dependency risk diff",
        summary: "Summarize lockfile changes and flag new sources or install scripts.",
        risk: "Advisory only; ecosystem parsers may miss unusual lockfile formats.",
    },
    LabFeature {
        id: "deploy-canary",
        title: "Deploy canary planner",
        summary: "Propose preview, smoke check, production and rollback steps for detected providers.",
        risk: "Planning only; production steps still need full mode and explicit approval.",
    },
    LabFeature {
        id: "diff-summary",
        title: "Semantic diff summaries",
        summary: "Summarize changed files and touched symbols alongside checks.",
        risk: "Heuristic symbol detection; never replaces real verification.",
    },
    LabFeature {
        id: "docker-preflight",
        title: "Container build preflight",
        summary: "Static checks for Dockerfile pinning, secrets, non-root user and .dockerignore.",
        risk: "Static checks only; no build runs.",
    },
    LabFeature {
        id: "extension-inspector",
        title: "Unified extension manifest inspector",
        summary: "Show settings, hooks, MCP, skills, agents and labs sources and shadow order.",
        risk: "Read-only; commands are redacted and never executed.",
    },
    LabFeature {
        id: "format-changed",
        title: "Multi-language formatter orchestration",
        summary: "Detect formatters and plan or apply them only to changed files.",
        risk: "`apply` modifies files using local formatter executables; default is a plan.",
    },
    LabFeature {
        id: "hook-debugger",
        title: "Hook replay and dry-run debugger",
        summary: "Explain hook exit codes, validate JSON protocol output and replay sample payloads.",
        risk: "Replay runs configured hook commands locally; it never executes matched tools.",
    },
    LabFeature {
        id: "hook-templates",
        title: "Hook template installer",
        summary: "Reviewed templates for format-on-edit, secret-gate and notify-on-stop hooks.",
        risk: "Templates run shell commands with your privileges; review before installing.",
    },
    LabFeature {
        id: "labs-manifest",
        title: "AI-readable Labs manifest",
        summary: "JSON/text manifest of Labs features, enabled state, required mode and warnings.",
        risk: "Manifest never grants permissions or advertises disabled features as enabled.",
    },
    LabFeature {
        id: "mcp-catalog",
        title: "MCP server marketplace manifest",
        summary: "Preset catalogue with capabilities, required environment and trust notes.",
        risk: "Presets run third-party packages through npx/uvx and may download on first use.",
    },
    LabFeature {
        id: "net-ledger",
        title: "Outbound network ledger",
        summary: "Local JSONL ledger of fetch, hook, MCP and deploy destinations with redacted URLs.",
        risk: "Records destinations and byte counts only; logs stay local and can be cleared.",
    },
    LabFeature {
        id: "plugin-preview",
        title: "Plugin sandbox capability preview",
        summary: "Static preview of a local plugin's commands, hooks and MCP launchers before install.",
        risk: "Preview activates nothing, but hooks/MCP server commands still run with your privileges after install.",
    },
    LabFeature {
        id: "policy-guard",
        title: "Permission-rule change guard",
        summary: "Baseline fingerprint and weakening report for permission and settings files.",
        risk: "Guard is advisory plus approval escalation; humans can still accept a change explicitly.",
    },
    LabFeature {
        id: "prompt-compat",
        title: "Cross-harness prompt compatibility check",
        summary: "Report unsupported placeholders, tool syntax and imports in Claude/agent instruction files.",
        risk: "Report only; aliases never broaden permissions.",
    },
    LabFeature {
        id: "prompt-playground",
        title: "Prompt-fragment playground",
        summary: "Render the final prompt/context sections locally with secrets redacted, no provider call.",
        risk: "Read-only rendering; secret redaction still applies.",
    },
    LabFeature {
        id: "prompt-shield",
        title: "Data-exfiltration prompt shield",
        summary: "Warn when tool output contains instruction-like text near secrets or external URLs.",
        risk: "Advisory heuristic; never weakens approvals or grants secret access.",
    },
    LabFeature {
        id: "release-notes",
        title: "Release notes from verified history",
        summary: "Draft notes from git history since a tag, with changed files and a verification reminder.",
        risk: "Draft only; no tag, release or publish action is performed.",
    },
    LabFeature {
        id: "secret-gate",
        title: "Secret-leak gate for commits and deploys",
        summary: "Scan staged/worktree diffs for credential patterns and high-entropy tokens.",
        risk: "Pattern heuristic; findings block commits/deploys and never display secret values.",
    },
    LabFeature {
        id: "skill-linter",
        title: "Skill compatibility linter",
        summary: "Validate skill frontmatter, descriptions, includes and preview prompt text.",
        risk: "Never edits skills automatically; findings are advisory.",
    },
    LabFeature {
        id: "thread-budget",
        title: "Thread-aware context budgeter",
        summary: "Per-thread token and cost ceilings, remaining budget snapshots and overrun guards.",
        risk: "Budgets are enforced by the thread runtime; parent mode and approvals still apply.",
    },
    LabFeature {
        id: "thread-mailbox",
        title: "Ask-the-thread mailbox",
        summary: "Typed thread messages with unanswered-question and inbox digests for orchestrators.",
        risk: "Message size and thread depth caps apply; messages are stored in project threads.",
    },
    LabFeature {
        id: "tool-hints",
        title: "Tool-choice confidence hints",
        summary: "Short system note preferring dedicated read/edit tools over shell for common actions.",
        risk: "Hints only; they never expand permissions or disable shell.",
    },
    LabFeature {
        id: "tripwire",
        title: "Sensitive-file mutation tripwire",
        summary: "Always confirm edits to .env, SSH keys, secrets, CI workflows and policy files.",
        risk: "Adds approval friction; deny rules still win and cannot be bypassed.",
    },
];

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
