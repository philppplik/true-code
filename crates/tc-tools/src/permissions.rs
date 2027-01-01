//! Ordered project permission rules under `.truecode/permissions.toml`.
//!
//! The built-in [`PermissionMode`](crate::PermissionMode) decides which tools
//! exist at all. Rules decide what happens when a tool is called: allow it
//! without asking, ask as usual, or refuse it outright. They are evaluated in
//! order and the **last matching rule wins**, so a broad default can be placed
//! first and a narrow exception after it.
//!
//! ```toml
//! [[rules]]
//! action = "edit"
//! resource = "**"
//! effect = "ask"
//!
//! [[rules]]
//! action = "edit"
//! resource = "docs/**"
//! effect = "allow"
//!
//! [[rules]]
//! action = "shell"
//! resource = "git push *"
//! effect = "deny"
//! ```
//!
//! A `deny` can never be overridden by `--yes` or by approving the same tool for
//! the session. An `allow` still cannot approve a change that breaks a rule in
//! `constraints.toml`; constraints are checked first.

use std::path::Path;

use globset::GlobBuilder;
use serde::{Deserialize, Serialize};

use crate::Effect;

/// File name relative to the project directory.
pub const PERMISSIONS_FILE: &str = "permissions.toml";

/// Kinds of action a rule can match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionAction {
    /// Reading files or running read-only tools.
    Read,
    /// Creating or modifying files.
    Edit,
    /// Running a shell command.
    Shell,
    /// Fetching a URL.
    Fetch,
    /// Invoking a subagent or thread.
    Subagent,
    /// Inspecting or changing a git repository.
    Git,
    /// Building or deploying a project.
    Deploy,
}

impl PermissionAction {
    /// The name used in the TOML file and in reports.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Shell => "shell",
            Self::Fetch => "fetch",
            Self::Subagent => "subagent",
            Self::Git => "git",
            Self::Deploy => "deploy",
        }
    }

    /// Parses an action name.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "read" => Some(Self::Read),
            "edit" | "write" => Some(Self::Edit),
            "shell" | "execute" => Some(Self::Shell),
            "fetch" | "web" => Some(Self::Fetch),
            "subagent" | "thread" | "agents" => Some(Self::Subagent),
            "git" => Some(Self::Git),
            "deploy" | "deployment" | "release" => Some(Self::Deploy),
            _ => None,
        }
    }
}

/// What happens when a rule matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleEffect {
    /// Run without asking (subject to constraints and the permission mode).
    Allow,
    /// Ask the user as usual.
    Ask,
    /// Refuse outright.
    Deny,
}

impl RuleEffect {
    /// The name used in the TOML file and in reports.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }
}

/// One ordered rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Which kind of action the rule applies to.
    pub action: PermissionAction,
    /// Glob matched against the path, command line, URL or agent name.
    pub resource: String,
    /// Decision when this rule matches.
    pub effect: RuleEffect,
}

impl Rule {
    /// One-line rendering for `/permissions` and `truecode permissions`.
    #[must_use]
    pub fn describe(&self, index: usize) -> String {
        format!(
            "{}. {} `{}` → {}",
            index + 1,
            self.action.label(),
            self.resource,
            self.effect.label()
        )
    }
}

/// The project's ordered permission policy.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Rules in evaluation order; the last matching rule wins.
    #[serde(default)]
    pub rules: Vec<Rule>,
}

/// Outcome of evaluating the policy for one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// Effective decision.
    pub effect: RuleEffect,
    /// Index of the rule that produced it, if any.
    pub rule: Option<usize>,
}

impl Decision {
    /// A short description for a notice or denial message.
    #[must_use]
    pub fn describe(&self) -> String {
        match self.rule {
            Some(index) => {
                format!("{} (permission rule #{})", self.effect.label(), index + 1)
            }
            None => format!("{} (default)", self.effect.label()),
        }
    }
}

impl Policy {
    /// An empty policy: everything falls back to the normal approval flow.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Reads `.truecode/permissions.toml` under `root`.
    ///
    /// A missing file is an empty policy. A malformed file is an error, because a
    /// rule the author believes is active but silently ignored is worse than a
    /// refusal to start.
    pub fn load(root: &Path) -> Result<Self, String> {
        let path = root.join(crate::PROJECT_DIR).join(PERMISSIONS_FILE);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return Ok(Self::empty());
        };
        let policy: Self = toml::from_str(&raw)
            .map_err(|err| format!("Could not parse {}: {err}", path.display()))?;
        for rule in &policy.rules {
            GlobBuilder::new(&rule.resource).literal_separator(false).build().map_err(|err| {
                format!(
                    "Invalid glob `{}` in rule for {} in {}: {err}",
                    rule.resource,
                    rule.action.label(),
                    path.display()
                )
            })?;
        }
        Ok(policy)
    }

    /// Evaluates the policy. The last matching rule wins; default is `ask`.
    #[must_use]
    pub fn evaluate(&self, action: &str, resource: &str) -> Decision {
        let Some(action) = PermissionAction::parse(action) else {
            return Decision { effect: RuleEffect::Ask, rule: None };
        };
        let mut decision = Decision { effect: RuleEffect::Ask, rule: None };
        for (index, rule) in self.rules.iter().enumerate() {
            if rule.action != action {
                continue;
            }
            let Ok(glob) = GlobBuilder::new(&rule.resource).literal_separator(false).build() else {
                continue;
            };
            if glob.compile_matcher().is_match(resource) {
                decision = Decision { effect: rule.effect, rule: Some(index) };
            }
        }
        decision
    }

    /// Renders the whole policy for display.
    #[must_use]
    pub fn describe(&self) -> String {
        if self.rules.is_empty() {
            return "No permission rules configured. Create `.truecode/permissions.toml` to add allow, ask or deny rules.".to_owned();
        }
        let mut out = String::from("Permission rules (last match wins):");
        for (index, rule) in self.rules.iter().enumerate() {
            out.push('\n');
            out.push_str(&rule.describe(index));
        }
        out
    }

    /// Derives the action and resource name for a prepared effect.
    #[must_use]
    pub fn classify(effect: &Effect, tool: &str) -> (PermissionAction, String) {
        match effect {
            Effect::ReadOnly => (PermissionAction::Read, tool.to_owned()),
            Effect::Write(diff) => (PermissionAction::Edit, diff.path.clone()),
            Effect::Execute { command, .. } => {
                let action = match tool {
                    "git" => PermissionAction::Git,
                    "deploy" => PermissionAction::Deploy,
                    _ => PermissionAction::Shell,
                };
                (action, command.clone())
            }
            Effect::Fetch { url } => (PermissionAction::Fetch, url.clone()),
        }
    }

    /// Loads `.truecode/permissions.toml` and merges JSON settings rules.
    ///
    /// Order is settings allow, settings ask, project file rules, then settings
    /// deny. A `deny` in settings is therefore absolute, while a project's own
    /// file rules can still narrow broader settings allows.
    pub fn load_with_settings(root: &Path) -> Result<Self, String> {
        let file = Self::load(root)?;
        let loaded = tc_config::settings::Settings::load(root).map_err(|err| err.to_string())?;
        let (allow, ask, deny) = loaded.settings.permissions.permission_specs();
        let mut merged = Self::empty();
        for spec in allow {
            merged.push_spec(&spec.action, &spec.resource, RuleEffect::Allow, "settings.json")?;
        }
        for spec in ask {
            merged.push_spec(&spec.action, &spec.resource, RuleEffect::Ask, "settings.json")?;
        }
        merged.rules.extend(file.rules);
        for spec in deny {
            merged.push_spec(&spec.action, &spec.resource, RuleEffect::Deny, "settings.json")?;
        }
        Ok(merged)
    }

    fn push_spec(
        &mut self,
        action: &str,
        resource: &str,
        effect: RuleEffect,
        origin: &str,
    ) -> Result<(), String> {
        let Some(action) = PermissionAction::parse(action) else {
            return Ok(());
        };
        GlobBuilder::new(resource).literal_separator(false).build().map_err(|err| {
            format!("Invalid glob `{resource}` in rule for {} in {origin}: {err}", action.label())
        })?;
        self.rules.push(Rule { action, resource: resource.to_owned(), effect });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(raw: &str) -> Policy {
        toml::from_str(raw).expect("policy parses")
    }

    #[test]
    fn the_last_matching_rule_wins() {
        let policy = policy(
            r#"
            [[rules]]
            action = "edit"
            resource = "**"
            effect = "ask"

            [[rules]]
            action = "edit"
            resource = "docs/**"
            effect = "allow"
            "#,
        );
        assert_eq!(policy.evaluate("edit", "src/lib.rs").effect, RuleEffect::Ask);
        assert_eq!(policy.evaluate("edit", "docs/guide.md").effect, RuleEffect::Allow);
        assert_eq!(policy.evaluate("edit", "docs/guide.md").rule, Some(1));
    }

    #[test]
    fn a_later_deny_overrides_an_earlier_allow() {
        let policy = policy(
            r#"
            [[rules]]
            action = "shell"
            resource = "git *"
            effect = "allow"

            [[rules]]
            action = "shell"
            resource = "git push *"
            effect = "deny"
            "#,
        );
        assert_eq!(policy.evaluate("shell", "git status").effect, RuleEffect::Allow);
        assert_eq!(policy.evaluate("shell", "git push origin main").effect, RuleEffect::Deny);
    }

    #[test]
    fn actions_do_not_cross_match() {
        let policy = policy(
            r#"
            [[rules]]
            action = "edit"
            resource = "**"
            effect = "deny"
            "#,
        );
        assert_eq!(policy.evaluate("read", "src/lib.rs").effect, RuleEffect::Ask);
        assert_eq!(policy.evaluate("edit", "src/lib.rs").effect, RuleEffect::Deny);
    }

    #[test]
    fn an_empty_policy_asks_about_everything() {
        let policy = Policy::empty();
        assert_eq!(policy.evaluate("shell", "cargo test").effect, RuleEffect::Ask);
        assert_eq!(policy.evaluate("edit", "a").rule, None);
    }

    #[test]
    fn a_missing_file_is_an_empty_policy_and_a_bad_file_is_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(Policy::load(dir.path()).expect("missing file is fine").rules.is_empty());

        let project = dir.path().join(crate::PROJECT_DIR);
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(
            project.join(PERMISSIONS_FILE),
            "[[rules]]\naction = \"edit\"\nresource = \"**\"\neffect = \"explode\"\n",
        )
        .expect("write rules");
        assert!(Policy::load(dir.path()).is_err());
    }

    #[test]
    fn an_invalid_glob_is_rejected_at_load_time() {
        let dir = tempfile::tempdir().expect("temp dir");
        let project = dir.path().join(crate::PROJECT_DIR);
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(
            project.join(PERMISSIONS_FILE),
            "[[rules]]\naction = \"edit\"\nresource = \"[unclosed\"\neffect = \"allow\"\n",
        )
        .expect("write rules");
        assert!(Policy::load(dir.path()).is_err());
    }

    #[test]
    fn actions_parse_common_aliases() {
        assert_eq!(PermissionAction::parse("write"), Some(PermissionAction::Edit));
        assert_eq!(PermissionAction::parse("execute"), Some(PermissionAction::Shell));
        assert_eq!(PermissionAction::parse("web"), Some(PermissionAction::Fetch));
        assert_eq!(PermissionAction::parse("nope"), None);
    }
}
