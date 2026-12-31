//! Project skills: longer instructions loaded only when they are needed.
//!
//! A skill is a directory under `.truecode/skills/<name>/` with a `SKILL.md` file
//! inside. The front matter has a `name` and a `description`; the body is the
//! instruction text. Only the one-line descriptions sit in the tool schema for
//! every request — the body is loaded by the `skill` tool when the task matches,
//! so a project can keep twenty skills without paying for twenty manuals in
//! every prompt.
//!
//! Skills are text and nothing else: no scripts, no includes, no network. A file
//! in a repository can therefore never do more than tell the model how this
//! project likes its work done.

use std::fmt::Write as _;
use std::path::Path;

use crate::{Tool, ToolContext, ToolError, required_str};

/// Directory that holds skills, relative to the project root.
pub const SKILLS_DIR: &str = ".truecode/skills";
/// File name of a skill inside its directory.
pub const SKILL_FILE: &str = "SKILL.md";
/// Largest skill body that is loaded, in bytes.
const MAX_BODY_BYTES: usize = 32_000;

/// One skill found in the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// Identifier the model passes to the `skill` tool.
    pub name: String,
    /// One-line description shown in the tool schema.
    pub description: String,
    /// Full instructions.
    pub body: String,
    /// Where it was loaded from, relative to the project root.
    pub path: String,
}

/// Loads every valid skill in `root/.truecode/skills`, sorted by name.
///
/// A directory without a readable `SKILL.md`, or with an empty body, is skipped.
/// Order is deterministic so the prompt-cached tool schema stays byte-identical
/// between runs.
#[must_use]
pub fn load(root: &Path) -> Vec<Skill> {
    let dir = root.join(SKILLS_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut skills = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let file = path.join(SKILL_FILE);
        if file.exists() {
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            if let Some(skill) = load_file(&file, &dir_name, SKILLS_DIR) {
                skills.push(skill);
            }
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills.dedup_by(|a, b| a.name == b.name);
    skills
}

/// Loads every skill from a directory but does not search for it.
///
/// Used by tests and by callers that already know the file.
fn load_file(file: &Path, dir_name: &str, prefix: &str) -> Option<Skill> {
    let raw = std::fs::read_to_string(file).ok()?;
    let (front, body) = split_frontmatter(&raw);
    let body = body.trim().to_owned();
    if body.is_empty() {
        return None;
    }

    let name = front_value(front, "name")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| dir_name.to_owned());
    let description = front_value(front, "description").unwrap_or_else(|| {
        body.lines()
            .find(|line| !line.trim().is_empty())
            .map(|line| line.trim().trim_start_matches('#').trim().to_owned())
            .unwrap_or_default()
    });

    if name.chars().count() > 64 || name.contains(char::is_whitespace) {
        return None;
    }

    let body = clip(&body, MAX_BODY_BYTES);
    Some(Skill {
        path: format!("{prefix}/{dir_name}/{SKILL_FILE}"),
        name,
        description: clip(&description, 240),
        body,
    })
}

/// Splits optional `---` front matter from the body.
fn split_frontmatter(raw: &str) -> (&str, &str) {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let text = text.trim_start_matches(['\r', '\n']);
    if let Some(rest) = text.strip_prefix("---") {
        let rest = rest.trim_start_matches('\r').strip_prefix('\n').unwrap_or(rest);
        if let Some(end) = rest.find("\n---") {
            let front = &rest[..end];
            let body = rest[end + 4..].trim_start_matches(['\r', '\n']);
            return (front, body);
        }
    }
    ("", text)
}

/// Reads `key: value` from simple front matter.
fn front_value(front: &str, key: &str) -> Option<String> {
    for line in front.lines() {
        let (name, value) = line.split_once(':')?;
        if name.trim() == key {
            let value = value.trim();
            let unquoted = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            return Some(unquoted.trim().to_owned());
        }
    }
    None
}

/// Keeps at most `limit` bytes on a character boundary and marks a cut.
fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n[truncated]", &text[..end])
}

/// Loads a skill's instructions into the conversation.
#[derive(Debug)]
pub struct SkillTool {
    skills: Vec<Skill>,
    description: String,
}

impl SkillTool {
    /// Builds the tool from the skills found in `root`.
    #[must_use]
    pub fn load(root: &Path) -> Self {
        let skills = load(root);
        let mut description = String::from(
            "Load a skill's full instructions when the task matches its description. \
             Available skills:",
        );
        for skill in &skills {
            let _ = write!(description, "\n- {}: {}", skill.name, skill.description);
        }
        Self { skills, description }
    }

    /// Whether any skill was found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }
}

#[async_trait::async_trait]
impl Tool for SkillTool {
    fn name(&self) -> &'static str {
        "skill"
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn input_schema(&self) -> serde_json::Value {
        let names: Vec<&str> = self.skills.iter().map(|skill| skill.name.as_str()).collect();
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Name of the skill to load",
                    "enum": names,
                },
            },
            "required": ["name"],
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let wanted = required_str(&input, self.name(), "name")?;
        let Some(skill) =
            self.skills.iter().find(|skill| skill.name.eq_ignore_ascii_case(wanted.trim()))
        else {
            let names: Vec<&str> = self.skills.iter().map(|skill| skill.name.as_str()).collect();
            return Err(ToolError::InvalidInput {
                tool: self.name().to_owned(),
                detail: format!(
                    "unknown skill `{wanted}` — available: {}",
                    if names.is_empty() { "(none)".to_owned() } else { names.join(", ") }
                ),
            });
        };

        let text = format!("# Skill: {}\nSource: {}\n\n{}", skill.name, skill.path, skill.body);
        Ok(ctx.truncate(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill_dir(root: &Path, dir: &str, content: &str) {
        let path = root.join(SKILLS_DIR).join(dir);
        std::fs::create_dir_all(&path).expect("skills dir");
        std::fs::write(path.join(SKILL_FILE), content).expect("skill file");
    }

    #[test]
    fn a_skill_is_read_from_front_matter_and_body() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(
            dir.path(),
            "release",
            "---\nname: release\ndescription: How to cut a release\n---\nRun the checks first.\n",
        );
        let skills = load(dir.path());
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "release");
        assert_eq!(skills[0].description, "How to cut a release");
        assert_eq!(skills[0].body, "Run the checks first.");
        assert_eq!(skills[0].path, ".truecode/skills/release/SKILL.md");
    }

    #[test]
    fn a_missing_name_falls_back_to_the_directory_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(
            dir.path(),
            "testing",
            "---\ndescription: How tests work here\n---\nUse cargo test.\n",
        );
        let skills = load(dir.path());
        assert_eq!(skills[0].name, "testing");
        assert_eq!(skills[0].body, "Use cargo test.");
    }

    #[test]
    fn an_empty_skill_is_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(dir.path(), "empty", "---\nname: empty\n---\n   \n");
        assert!(load(dir.path()).is_empty());
    }

    #[test]
    fn skills_are_sorted_by_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(dir.path(), "z", "---\nname: zeta\n---\nz");
        skill_dir(dir.path(), "a", "---\nname: alpha\n---\na");
        let names: Vec<String> = load(dir.path()).into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["alpha".to_owned(), "zeta".to_owned()]);
    }

    #[tokio::test]
    async fn the_skill_tool_loads_a_body_and_lists_names_on_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(
            dir.path(),
            "release",
            "---\nname: release\ndescription: cut a release\n---\nBody text.",
        );
        let tool = SkillTool::load(dir.path());
        assert!(!tool.is_empty());
        assert!(tool.description().contains("release: cut a release"));

        let ctx = ToolContext::new(dir.path());
        let out =
            tool.run(serde_json::json!({ "name": "release" }), &ctx).await.expect("skill loads");
        assert!(out.contains("Body text."));

        let err =
            tool.run(serde_json::json!({ "name": "nope" }), &ctx).await.expect_err("unknown skill");
        assert!(err.to_string().contains("release"));
    }
}
