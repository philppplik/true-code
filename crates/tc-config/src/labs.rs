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
        id: "accessible-mode",
        title: "Accessible high-contrast mode",
        summary: "Text-labelled status tokens, ASCII glyphs, reduced motion and linear transcript output.",
        risk: "Purely presentational; never changes permissions or safety warnings.",
    },
    LabFeature {
        id: "agent-replay",
        title: "Deterministic agent replay",
        summary: "Record normalized request/response fixtures and replay them against a stub provider without writes.",
        risk: "Fixtures may contain redacted conversation text; replay never executes real tool effects by default.",
    },
    LabFeature {
        id: "approval-queue",
        title: "Approval queue with bulk context",
        summary: "Group pending approvals by task and dependency while keeping one-by-one decisions.",
        risk: "No bulk approve-all exists; write and execute actions still need separate confirmation.",
    },
    LabFeature {
        id: "artifact-vault",
        title: "Encrypted local artifact vault",
        summary: "Passphrase-encrypted export of reports and transcripts using an audited AEAD.",
        risk: "Losing the passphrase loses the data; weak passphrases are rejected.",
    },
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
        id: "blood-scripts",
        title: "Blood script extensions for Labs",
        summary: "Run explicitly listed read-only .truecode/labs/*.blood analyzers with bounded input and output.",
        risk: "Experimental scripts run with local privileges through the pre-alpha Blood toolchain; no shell or network helper is provided.",
    },
    LabFeature {
        id: "ci-triage",
        title: "CI failure triage bridge",
        summary: "Map CI log failure headlines to files and lines without fetching anything.",
        risk: "Heuristic log parsing; review the mapped locations before editing.",
    },
    LabFeature {
        id: "claude-hook-bridge",
        title: "Claude-compatible hook bridge",
        summary: "Map Claude hook events, tool aliases and exit/JSON decisions, and report unsupported fields.",
        risk: "Compatibility is explicit; unsupported protocol fields are reported, never silently ignored.",
    },
    LabFeature {
        id: "context-checkpoints",
        title: "Context compression checkpoints",
        summary: "Structured goal, constraints, changed files, open threads and verified checks across compaction.",
        risk: "Checks are only marked verified when the harness observed them.",
    },
    LabFeature {
        id: "cost-heatbar",
        title: "Session cost heat bar",
        summary: "Per-turn cost strip with projected spend and a one-key budget editor.",
        risk: "Projection is an estimate and never changes limits automatically.",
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
        id: "episodic-memory",
        title: "Episodic session memory graph",
        summary: "Local redacted graph of files, modules, decisions and open questions across sessions.",
        risk: "Stores redacted summaries under .truecode/memory; can be cleared at any time.",
    },
    LabFeature {
        id: "error-drawer",
        title: "Inline error explanation drawer",
        summary: "Structured drawer with first error, likely file/line, related diagnostics and retry action.",
        risk: "Read-only triage; retry still requires approval and budget confirmation.",
    },
    LabFeature {
        id: "extension-inspector",
        title: "Unified extension manifest inspector",
        summary: "Show settings, hooks, MCP, skills, agents and labs sources and shadow order.",
        risk: "Read-only; commands are redacted and never executed.",
    },
    LabFeature {
        id: "focus-mode",
        title: "Theme-aware focus mode",
        summary: "Dim transcript history while keeping the active prompt, pending approval and proof visible.",
        risk: "Never hides pending approvals or safety warnings.",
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
        id: "mcp-firewall",
        title: "MCP capability firewall",
        summary: "Per-server tool allowlist, effect classification, argument limits and command-hash pinning.",
        risk: "Unknown tools are denied until reviewed; approvals still apply to every MCP call.",
    },
    LabFeature {
        id: "net-ledger",
        title: "Outbound network ledger",
        summary: "Local JSONL ledger of fetch, hook, MCP and deploy destinations with redacted URLs.",
        risk: "Records destinations and byte counts only; logs stay local and can be cleared.",
    },
    LabFeature {
        id: "negotiation-round",
        title: "Multi-agent negotiation round",
        summary: "Bounded builder/reviewer debate with fixed message, round and cost limits and a decision record.",
        risk: "Consumes model budget up to the configured cap; orchestrator must cite evidence.",
    },
    LabFeature {
        id: "plugin-preview",
        title: "Plugin sandbox capability preview",
        summary: "Static preview of a local plugin's commands, hooks and MCP launchers before install.",
        risk: "Preview activates nothing, but hooks/MCP server commands still run with your privileges after install.",
    },
    LabFeature {
        id: "plugin-trust",
        title: "Plugin signing and provenance",
        summary: "Manifest digest, optional Ed25519 signature, source pin and trust-on-first-use warning.",
        risk: "Unsigned plugins need explicit acceptance; signatures never replace permission checks.",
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
        id: "proof-timeline",
        title: "Interactive proof timeline",
        summary: "Vertical timeline of edits, checks and diagnostics with selectable event details.",
        risk: "Reads session data only; never re-executes commands.",
    },
    LabFeature {
        id: "release-notes",
        title: "Release notes from verified history",
        summary: "Draft notes from git history since a tag, with changed files and a verification reminder.",
        risk: "Draft only; no tag, release or publish action is performed.",
    },
    LabFeature {
        id: "repo-map-focus",
        title: "Progressive repo-map specialisation",
        summary: "Rank and prune repository-map entries by local usefulness signals and on-demand expansion.",
        risk: "Ranking stays local; no source content leaves the machine.",
    },
    LabFeature {
        id: "rollback-timeline",
        title: "Unified timeline of checkpoints, commits and deploy events with restore preview.",
        summary: "Unified timeline of checkpoints, commits and deploy events with restore preview.",
        risk: "Restore previews every affected file or branch; destructive steps need confirmation.",
    },
    LabFeature {
        id: "sandbox-profiles",
        title: "Sandboxed shell profiles",
        summary: "Named deny-by-default shell profiles with command allowlists and OS sandbox wrapping where available.",
        risk: "Refuses when a required sandbox is unavailable; never silently falls back to unsandboxed execution.",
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
        id: "split-diff",
        title: "Split diff review with inline decisions",
        summary: "Side-by-side diff hunks with per-hunk accept/reject decisions and remaining-risk summary.",
        risk: "Rejected hunks stay unapplied; accepted changes still create checkpoints.",
    },
    LabFeature {
        id: "task-recipes",
        title: "Portable task recipes",
        summary: "Declarative recipe files with ordered prompts, tool allowlists, checks and stop conditions.",
        risk: "Recipes never grant permissions; every effectful step is still approved.",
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
        id: "transcript-minimap",
        title: "Transcript minimap",
        summary: "Right-edge minimap keyed to turns, changed files, failures and pending approvals with key jumps.",
        risk: "Read-only view; no extra model calls.",
    },
    LabFeature {
        id: "tripwire",
        title: "Sensitive-file mutation tripwire",
        summary: "Always confirm edits to .env, SSH keys, secrets, CI workflows and policy files.",
        risk: "Adds approval friction; deny rules still win and cannot be bypassed.",
    },
    LabFeature {
        id: "watch-budget",
        title: "Watch mode with change budgets",
        summary: "Re-run a selected verification profile with debounce and hard per-session run/cost limits.",
        risk: "Off by default; never runs shell commands without an explicit profile and stops on budget.",
    },
    LabFeature {
        id: "workflow-palette",
        title: "Command palette for workflows",
        summary: "Fuzzy palette for built-in, user, plugin and Labs actions with descriptions and key hints.",
        risk: "Palette cannot bypass approvals; destructive entries still need confirmation.",
    },
    LabFeature {
        id: "worktree-switcher",
        title: "Visual worktree switcher",
        summary: "Panel of Git worktrees with branch, dirty state, session cost and last activity.",
        risk: "Switching never creates or removes worktrees; those actions still need approval.",
    },
    LabFeature {
        id: "worktree-task",
        title: "Worktree-per-task parallelism",
        summary: "Managed branch and worktree per large task with metadata and safe cleanup.",
        risk: "Creation and removal use Git with approval; branches are never deleted automatically.",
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
