//! Subagent definitions: built-in read-only helpers plus project files under
//! `.truecode/agents/<name>.md`.
//!
//! Wave 1 keeps subagents deliberately read-only. A subagent can explore, read
//! files, search, run the repository map and query LSP diagnostics, but it cannot
//! edit files, run shell commands or fetch URLs. That makes a subagent safe to
//! run without an approval prompt while still being useful for the expensive part
//! of a task: reading and searching a lot of code without filling the main
//! context window.
//!
//! File format:
//!
//! ```markdown
//! ---
//! description: Finds where authentication is implemented
//! tools: read_file, grep, glob, repo_map
//! ---
//! You are a code explorer. Find the relevant files and report exact paths and
//! line numbers. Do not guess.
//! ```

use std::fmt::Write as _;
use std::path::Path;

use crate::SubagentDef;

/// Tools a subagent may use. Anything outside this list is ignored.
pub const SAFE_TOOLS: &[&str] =
    &["read_file", "list_dir", "glob", "grep", "todo", "repo_map", "lsp_diagnostics"];

/// Maximum number of project subagent files loaded.
const MAX_PROJECT_AGENTS: usize = 32;

/// The built-in subagents, available in every project.
#[must_use]
pub fn builtin() -> Vec<SubagentDef> {
    let all: Vec<String> = SAFE_TOOLS.iter().map(|name| (*name).to_owned()).collect();
    vec![
        SubagentDef {
            name: "explore".to_owned(),
            description: "Read-only exploration: locate files, symbols and architecture without changing anything.".to_owned(),
            instructions: "You are a read-only code explorer subagent. Search the repository, read the most relevant files and report concrete findings with exact file paths and line numbers. Explain how the pieces connect. Do not propose speculative changes; state clearly what you could not find.".to_owned(),
            tools: all.clone(),
        },
        SubagentDef {
            name: "reviewer".to_owned(),
            description: "Read-only code review: report concrete bugs and risks with file and line references.".to_owned(),
            instructions: "You are a careful senior code reviewer subagent. Inspect the code and report concrete findings only: bugs, security issues, broken edge cases, missing tests and risky changes. Order findings by severity, each with a file path, line number and a short explanation of why it matters. Do not edit anything and do not invent issues you cannot support from the code.".to_owned(),
            tools: all,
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

/// Loads the built-ins and then project subagents, which override built-ins by
/// name. Malformed files are skipped; a broken optional helper must not stop the
/// session from starting.
#[must_use]
pub fn load(root: &Path) -> Vec<SubagentDef> {
    let mut defs = builtin();
    let dir = root.join(crate::PROJECT_DIR).join("agents");
    let Ok(read) = std::fs::read_dir(&dir) else {
        return defs;
    };
    let mut paths: Vec<std::path::PathBuf> =
        read.flatten().map(|entry| entry.path()).filter(|path| path.is_file()).collect();
    paths.sort();
    paths.truncate(MAX_PROJECT_AGENTS);

    for path in paths {
        if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !valid_name(name) {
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
        let requested_tools: Option<Vec<String>> =
            meta.iter().find(|(key, _)| key == "tools").map(|(_, value)| {
                value
                    .split([',', ' ', '\t'])
                    .map(str::trim)
                    .filter(|tool| !tool.is_empty())
                    .map(str::to_owned)
                    .collect()
            });
        let tools = match requested_tools {
            Some(list) => SAFE_TOOLS
                .iter()
                .filter(|safe| list.iter().any(|wanted| wanted == *safe))
                .map(|safe| (*safe).to_owned())
                .collect(),
            None => SAFE_TOOLS.iter().map(|safe| (*safe).to_owned()).collect(),
        };
        let def = SubagentDef { name: name.to_owned(), description, instructions: body, tools };
        if let Some(existing) = defs.iter_mut().find(|candidate| candidate.name == def.name) {
            *existing = def;
        } else {
            defs.push(def);
        }
    }
    defs
}

/// One-line list for `/agents` and `truecode agents`.
#[must_use]
pub fn describe(root: &Path) -> String {
    let defs = load(root);
    let mut out =
        String::from("Subagents (read-only, invoked by the model through the `subagent` tool):");
    for def in &defs {
        let _ = write!(out, "\n- {} — {}", def.name, def.description);
        let _ = write!(out, "\n    tools: {}", def.tools.join(", "));
    }
    out.push_str(
        "\n\nAdd your own in `.truecode/agents/<name>.md` (frontmatter: description, tools).",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_subagents_are_read_only_and_named() {
        let defs = builtin();
        let names: Vec<&str> = defs.iter().map(|def| def.name.as_str()).collect();
        assert!(names.contains(&"explore"));
        assert!(names.contains(&"reviewer"));
        for def in &defs {
            assert!(def.tools.iter().all(|tool| SAFE_TOOLS.contains(&tool.as_str())));
        }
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
        assert!(defs.iter().any(|def| def.name == "docs"));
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
}
