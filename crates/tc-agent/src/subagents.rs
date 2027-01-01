//! Subagent definitions: built-in helpers plus project, global and plugin files.
//!
//! Wave 1 subagents were read-only. A definition can now request a capability
//! mode, and a subagent runs inside a persistent thread with a parent, siblings
//! and a result slot managed by [`crate::threads`]. Capability is still capped
//! by the session's own permission mode: a write subagent started from a
//! read-only session stays read-only, and every edit still needs approval.
//!
//! File format (`.truecode/agents/<name>.md`, `.claude/agents/<name>.md`, or a
//! plugin's `agents/` directory):
//!
//! ```markdown
//! ---
//! description: Builds a small change
//! mode: write
//! tools: read_file, grep, glob, write_file, patch
//! ---
//! You are a builder. Make the smallest correct edit and report what you changed.
//! ```
//!
//! `mode` is `read-only` (default), `write`, `full` or `orchestrator`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::SubagentDef;

/// Tools a read-only subagent may use. Anything outside this list is ignored.
pub const SAFE_TOOLS: &[&str] =
    &["read_file", "list_dir", "glob", "grep", "todo", "repo_map", "lsp_diagnostics"];

/// Tools a write subagent may use: reading plus file edits, never a shell.
pub const WRITE_TOOLS: &[&str] = &[
    "read_file",
    "list_dir",
    "glob",
    "grep",
    "todo",
    "repo_map",
    "lsp_diagnostics",
    "write_file",
    "patch",
    "multi_edit",
];

/// Tools a full-capability subagent may use. Full mode still needs the parent
/// session to be in full mode and every call still goes through approval.
pub const FULL_TOOLS: &[&str] = &[
    "read_file",
    "list_dir",
    "glob",
    "grep",
    "todo",
    "repo_map",
    "lsp_diagnostics",
    "write_file",
    "patch",
    "multi_edit",
    "shell",
    "web_fetch",
    "git",
    "deploy",
];

/// Tools an orchestrator subagent may use directly. It coordinates threads and
/// delegates work; it does not edit files itself.
pub const ORCHESTRATOR_TOOLS: &[&str] = SAFE_TOOLS;

/// Maximum number of definitions loaded from files.
const MAX_PROJECT_AGENTS: usize = 64;

/// Capability a subagent definition asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentMode {
    /// Read-only exploration and review.
    ReadOnly,
    /// Reading plus file edits; no shell or network execution.
    Write,
    /// Full tools, capped by the parent session's permission mode.
    Full,
    /// Coordinates other threads through the `subagent` and `thread` tools.
    Orchestrator,
}

impl SubagentMode {
    /// Parses a frontmatter mode name.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "read-only" | "readonly" | "read" | "explore" => Some(Self::ReadOnly),
            "write" | "edit" | "builder" => Some(Self::Write),
            "full" | "shell" | "tester" | "runner" => Some(Self::Full),
            "orchestrator" | "orchestrate" | "coordinator" => Some(Self::Orchestrator),
            _ => None,
        }
    }

    /// Canonical name used in reports and frontmatter.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Write => "write",
            Self::Full => "full",
            Self::Orchestrator => "orchestrator",
        }
    }

    /// Tools this mode is allowed to request.
    #[must_use]
    pub const fn allowed_tools(self) -> &'static [&'static str] {
        match self {
            Self::ReadOnly | Self::Orchestrator => SAFE_TOOLS,
            Self::Write => WRITE_TOOLS,
            Self::Full => FULL_TOOLS,
        }
    }
}

/// The built-in subagents, available in every project.
#[must_use]
pub fn builtin() -> Vec<SubagentDef> {
    let all = |tools: &[&str]| tools.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    vec![
        SubagentDef {
            name: "explore".to_owned(),
            description: "Read-only exploration: locate files, symbols and architecture without changing anything.".to_owned(),
            instructions: "You are a read-only code explorer subagent. Search the repository, read the most relevant files and report concrete findings with exact file paths and line numbers. Explain how the pieces connect. Do not propose speculative changes; state clearly what you could not find.".to_owned(),
            tools: all(SAFE_TOOLS),
            mode: SubagentMode::ReadOnly,
        },
        SubagentDef {
            name: "reviewer".to_owned(),
            description: "Read-only code review: report concrete bugs and risks with file and line references.".to_owned(),
            instructions: "You are a careful senior code reviewer subagent. Inspect the code and report concrete findings only: bugs, security issues, broken edge cases, missing tests and risky changes. Order findings by severity, each with a file path, line number and a short explanation of why it matters. Do not edit anything and do not invent issues you cannot support from the code.".to_owned(),
            tools: all(SAFE_TOOLS),
            mode: SubagentMode::ReadOnly,
        },
        SubagentDef {
            name: "builder".to_owned(),
            description: "Write subagent: make focused file edits inside the workspace, then report the change.".to_owned(),
            instructions: "You are a careful implementation subagent. Read the relevant files before editing, make the smallest correct change, and report every file you touched. You cannot run shell commands; do not claim a change is verified when it has not been checked.".to_owned(),
            tools: all(WRITE_TOOLS),
            mode: SubagentMode::Write,
        },
        SubagentDef {
            name: "tester".to_owned(),
            description: "Full-capability subagent: edit files and run project checks or shell commands (needs full mode and approval).".to_owned(),
            instructions: "You are a verification and repair subagent. Inspect failures, make the smallest correct fix, run the relevant checks yourself and report the real exit codes and output. Full capability is still capped by the parent session mode and every sensitive call needs approval.".to_owned(),
            tools: all(FULL_TOOLS),
            mode: SubagentMode::Full,
        },
        SubagentDef {
            name: "orchestrator".to_owned(),
            description: "Thread orchestrator: plan work, delegate to subagents, exchange messages and collect every result.".to_owned(),
            instructions: "You are the orchestrator thread. Break the task into small pieces, delegate to explore, reviewer, builder or tester subagents with clear tasks and context, use the `thread` tool to exchange messages with sibling or child threads, and always collect and reconcile their results before answering. You do not edit files yourself; verify that every delegated result came back.".to_owned(),
            tools: all(ORCHESTRATOR_TOOLS),
            mode: SubagentMode::Orchestrator,
        },
    ]
}

/// Parses frontmatter and body from a subagent markdown file.
fn parse_markdown(raw: &str) -> (Vec<(String, String)>, String) {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let mut meta = Vec::new();
    let Some(rest) = trimmed.strip_prefix("---") else {
        return (meta, trimmed.trim().to_owned());
    };
    let rest = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix('\n'));
    let Some(rest) = rest else {
        return (meta, trimmed.trim().to_owned());
    };
    let Some((header, body)) = rest.split_once("\n---") else {
        return (meta, trimmed.trim().to_owned());
    };
    for line in header.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"').trim_matches('\'').to_owned();
        if !key.is_empty() {
            meta.push((key, value));
        }
    }
    (meta, body.trim().to_owned())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// Collects agent markdown files from project, plugin and global locations.
fn agent_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let push_dir = |files: &mut Vec<PathBuf>, dir: &Path| {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> =
            read.flatten().map(|entry| entry.path()).filter(|path| path.is_file()).collect();
        paths.sort();
        files.extend(paths);
    };

    // Lowest priority first: global native, global Claude, then project Claude,
    // project plugins and finally project .truecode.
    if let Some(dir) = tc_config::settings::user_dir() {
        push_dir(&mut files, &dir.join("agents"));
    }
    if let Some(home) = tc_config::settings::home_dir() {
        push_dir(&mut files, &home.join(".claude").join("agents"));
    }
    push_dir(&mut files, &root.join(".claude").join("agents"));
    files.extend(crate::plugins::agent_files(root));
    push_dir(&mut files, &root.join(crate::PROJECT_DIR).join("agents"));
    files
}

/// Loads the built-ins and then file definitions, which override built-ins by
/// name. Malformed files are skipped; a broken optional helper must not stop the
/// session from starting.
#[must_use]
pub fn load(root: &Path) -> Vec<SubagentDef> {
    let mut defs = builtin();
    let paths = agent_files(root);
    let mut seen = 0usize;

    for path in paths {
        if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !valid_name(name) || seen >= MAX_PROJECT_AGENTS {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let (meta, body) = parse_markdown(&raw);
        if body.trim().is_empty() {
            continue;
        }
        let description = meta
            .iter()
            .find(|(key, _)| key == "description")
            .map(|(_, value)| value.clone())
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| format!("Project subagent `{name}`"));
        let mode = meta
            .iter()
            .find(|(key, _)| key == "mode")
            .and_then(|(_, value)| SubagentMode::parse(value))
            .unwrap_or(SubagentMode::ReadOnly);
        let requested_tools: Option<Vec<String>> =
            meta.iter().find(|(key, _)| key == "tools").map(|(_, value)| {
                value
                    .split([',', ' ', '\t'])
                    .map(str::trim)
                    .filter(|tool| !tool.is_empty())
                    .map(str::to_owned)
                    .collect()
            });
        let tools: Vec<String> = match requested_tools {
            Some(list) => mode
                .allowed_tools()
                .iter()
                .filter(|allowed| list.iter().any(|wanted| wanted == *allowed))
                .map(|allowed| (*allowed).to_owned())
                .collect(),
            None => mode.allowed_tools().iter().map(|allowed| (*allowed).to_owned()).collect(),
        };
        let def =
            SubagentDef { name: name.to_owned(), description, instructions: body, tools, mode };
        if let Some(existing) = defs.iter_mut().find(|entry| entry.name == def.name) {
            *existing = def;
        } else {
            defs.push(def);
        }
        seen += 1;
    }
    defs
}

/// Renders the subagent list for `/agents` and `truecode agents`.
#[must_use]
pub fn describe(root: &Path) -> String {
    let defs = load(root);
    let mut out = String::from(
        "Subagents (threaded; write/full capability still capped by session mode and approvals):",
    );
    for def in &defs {
        let _ = write!(out, "\n- {} [{}] — {}", def.name, def.mode.label(), def.description);
        let _ = write!(out, "\n    tools: {}", def.tools.join(", "));
    }
    out.push_str(
        "\n\nThreads are tracked under .truecode/threads. Subagents can message each other and \
         their parent with the `thread` tool; an orchestrator receives every result. \
         Add your own in `.truecode/agents/<name>.md` or `.claude/agents/<name>.md` \
         (frontmatter: description, mode, tools).",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_modes_cover_read_write_full_and_orchestrator() {
        let defs = builtin();
        let name = |wanted: &str| defs.iter().find(|def| def.name == wanted).expect("builtin");
        assert_eq!(name("explore").mode, SubagentMode::ReadOnly);
        assert_eq!(name("reviewer").mode, SubagentMode::ReadOnly);
        assert_eq!(name("builder").mode, SubagentMode::Write);
        assert_eq!(name("tester").mode, SubagentMode::Full);
        assert_eq!(name("orchestrator").mode, SubagentMode::Orchestrator);
        assert!(name("builder").tools.contains(&"write_file".to_owned()));
        assert!(name("builder").tools.iter().all(|tool| tool != "shell"));
        assert!(name("tester").tools.contains(&"shell".to_owned()));
        assert!(name("orchestrator").tools.iter().all(|tool| SAFE_TOOLS.contains(&tool.as_str())));
    }

    #[test]
    fn a_project_file_is_loaded_and_a_builtin_can_be_overridden() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents = dir.path().join(".truecode").join("agents");
        std::fs::create_dir_all(&agents).expect("agents dir");
        std::fs::write(
            agents.join("explore.md"),
            "---\ndescription: My explorer\ntools: read_file, shell, grep\n---\nExplore carefully.\n",
        )
        .expect("write explore");
        std::fs::write(
            agents.join("docs.md"),
            "---\ndescription: Documentation helper\ntools: grep, read_file\n---\nCheck docs.\n",
        )
        .expect("write docs");

        let defs = load(dir.path());
        let explore = defs.iter().find(|def| def.name == "explore").expect("explore");
        assert_eq!(explore.description, "My explorer");
        assert_eq!(explore.instructions, "Explore carefully.");
        assert_eq!(explore.tools, vec!["read_file".to_owned(), "grep".to_owned()]);
        assert!(explore.tools.iter().all(|tool| tool != "shell"));
        assert_eq!(explore.mode, SubagentMode::ReadOnly);
        assert!(defs.iter().any(|def| def.name == "docs"));
    }

    #[test]
    fn a_write_subagent_can_request_write_tools_but_not_shell() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents = dir.path().join(".truecode").join("agents");
        std::fs::create_dir_all(&agents).expect("agents dir");
        std::fs::write(
            agents.join("builder.md"),
            "---\ndescription: Builder\nmode: write\ntools: read_file, write_file, patch, shell\n---\nBuild.\n",
        )
        .expect("write builder");
        let defs = load(dir.path());
        let builder = defs.iter().find(|def| def.name == "builder").expect("builder");
        assert_eq!(builder.mode, SubagentMode::Write);
        assert_eq!(
            builder.tools,
            vec!["read_file".to_owned(), "write_file".to_owned(), "patch".to_owned()]
        );
        assert!(!builder.tools.contains(&"shell".to_owned()));
    }

    #[test]
    fn claude_agent_folder_is_read_compatibly() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents = dir.path().join(".claude").join("agents");
        std::fs::create_dir_all(&agents).expect("agents dir");
        std::fs::write(
            agents.join("claude-builder.md"),
            "---\ndescription: Claude compat builder\nmode: write\n---\nBuild carefully.\n",
        )
        .expect("write agent");
        let defs = load(dir.path());
        let compat = defs.iter().find(|def| def.name == "claude-builder").expect("compat agent");
        assert_eq!(compat.mode, SubagentMode::Write);
    }

    #[test]
    fn a_file_without_frontmatter_uses_the_whole_body() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents = dir.path().join(".truecode").join("agents");
        std::fs::create_dir_all(&agents).expect("agents dir");
        std::fs::write(agents.join("plain.md"), "Just do the thing.\n").expect("write");
        let defs = load(dir.path());
        let plain = defs.iter().find(|def| def.name == "plain").expect("plain");
        assert_eq!(plain.instructions, "Just do the thing.");
        assert_eq!(plain.description, "Project subagent `plain`");
    }

    #[test]
    fn invalid_names_and_empty_bodies_are_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let agents = dir.path().join(".truecode").join("agents");
        std::fs::create_dir_all(&agents).expect("agents dir");
        std::fs::write(agents.join("bad name.md"), "Nope").expect("write");
        std::fs::write(agents.join("empty.md"), "---\ndescription: empty\n---\n").expect("write");
        let defs = load(dir.path());
        assert!(!defs.iter().any(|def| def.name == "bad name" || def.name == "empty"));
    }

    #[test]
    fn mode_names_parse_with_common_aliases() {
        assert_eq!(SubagentMode::parse("Read-Only"), Some(SubagentMode::ReadOnly));
        assert_eq!(SubagentMode::parse("write"), Some(SubagentMode::Write));
        assert_eq!(SubagentMode::parse("FULL"), Some(SubagentMode::Full));
        assert_eq!(SubagentMode::parse("orchestrator"), Some(SubagentMode::Orchestrator));
        assert_eq!(SubagentMode::parse("nonsense"), None);
    }
}
