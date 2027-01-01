//! Skills: longer instructions loaded only when they are needed.
//!
//! A skill is a directory with a `SKILL.md` file inside, or a single Markdown
//! file in a skills directory. The front matter has a `name` and a
//! `description`; the body is the instruction text. Only the one-line
//! descriptions sit in the tool schema for every request — the body is loaded
//! by the `skill` tool when the task matches, so a project can keep twenty
//! skills without paying for twenty manuals in every prompt.
//!
//! Skills are discovered in project `.truecode/skills/`, then compatibility
//! `.claude/skills/` and `.agents/skills/`, then plugin skill directories
//! supplied by the caller, then the per-device global skill directories. The
//! first definition of a name wins.
//!
//! Skills are text and nothing else when they are loaded: no includes, no
//! automatic execution, no network. Installation can copy supporting files
//! next to `SKILL.md`, but reading a skill never runs them.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Tool, ToolContext, ToolError, required_str};

/// Directory that holds skills, relative to the project root.
pub const SKILLS_DIR: &str = ".truecode/skills";
/// File name of a skill inside its directory.
pub const SKILL_FILE: &str = "SKILL.md";
/// Largest skill body that is loaded, in bytes.
const MAX_BODY_BYTES: usize = 32_000;
/// Maximum number of skills loaded into one session.
const MAX_SKILLS: usize = 64;
/// Maximum number of files copied when installing a skill directory.
const MAX_INSTALL_FILES: usize = 500;
/// Maximum total bytes copied when installing a skill directory.
const MAX_INSTALL_BYTES: u64 = 10 * 1024 * 1024;
/// Maximum directory depth copied when installing a skill directory.
const MAX_COPY_DEPTH: usize = 24;

/// One skill found in the project, a plugin or the user's global directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// Identifier the model passes to the `skill` tool.
    pub name: String,
    /// One-line description shown in the tool schema.
    pub description: String,
    /// Full instructions.
    pub body: String,
    /// Where it was loaded from, relative to the project root when inside it.
    pub path: String,
}

/// Loads every valid skill from the project, compatibility and global roots.
///
/// A directory without a readable `SKILL.md`, or with an empty body, is skipped.
/// Order is deterministic so the prompt-cached tool schema stays byte-identical
/// between runs.
#[must_use]
pub fn load(root: &Path) -> Vec<Skill> {
    load_with_extra(root, &[])
}

/// Loads skills from project roots, extra plugin roots and global roots.
///
/// Priority is: project `.truecode/skills`, `.claude/skills`, `.agents/skills`,
/// then `extra_dirs`, then the per-device global skill directories. The first
/// definition of a skill name wins.
#[must_use]
pub fn load_with_extra(root: &Path, extra_dirs: &[PathBuf]) -> Vec<Skill> {
    let mut roots: Vec<(PathBuf, String)> = vec![
        (root.join(SKILLS_DIR), SKILLS_DIR.to_owned()),
        (root.join(".claude").join("skills"), ".claude/skills".to_owned()),
        (root.join(".agents").join("skills"), ".agents/skills".to_owned()),
    ];
    for dir in extra_dirs {
        roots.push((dir.clone(), label_for(root, dir)));
    }
    for dir in tc_config::settings::global_skill_dirs() {
        let label = display_directory(&dir);
        roots.push((dir, label));
    }
    load_roots(&roots)
}

/// Loads skills from explicit root directories in priority order.
///
/// Used by tests and callers that already know the roots they want. Path labels
/// are derived from the directory names.
#[must_use]
pub fn load_from_roots(roots: &[PathBuf]) -> Vec<Skill> {
    let pairs: Vec<(PathBuf, String)> =
        roots.iter().map(|dir| (dir.clone(), display_directory(dir))).collect();
    load_roots(&pairs)
}

/// Loads skills from `(directory, display prefix)` pairs in priority order.
fn load_roots(roots: &[(PathBuf, String)]) -> Vec<Skill> {
    let mut seen = BTreeSet::new();
    let mut skills = Vec::new();
    for (dir, prefix) in roots {
        if skills.len() >= MAX_SKILLS {
            break;
        }
        load_directory(dir, prefix, &mut seen, &mut skills);
    }
    skills.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    skills
}

fn load_directory(dir: &Path, prefix: &str, seen: &mut BTreeSet<String>, skills: &mut Vec<Skill>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();

    for path in paths {
        if skills.len() >= MAX_SKILLS {
            break;
        }
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let candidate = if path.is_dir() {
            let file = path.join(SKILL_FILE);
            if !file.is_file() {
                continue;
            }
            let display = format!("{prefix}/{file_name}/{SKILL_FILE}");
            parse_skill_file(&file, file_name, &display)
        } else if path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let display = format!("{prefix}/{file_name}");
            parse_skill_file(&path, stem, &display)
        } else {
            None
        };

        if let Some(skill) = candidate
            && seen.insert(skill.name.to_ascii_lowercase())
        {
            skills.push(skill);
        }
    }
}

fn parse_skill_file(file: &Path, fallback_name: &str, display_path: &str) -> Option<Skill> {
    let raw = std::fs::read_to_string(file).ok()?;
    parse_skill(&raw, fallback_name, display_path)
}

fn parse_skill(raw: &str, fallback_name: &str, display_path: &str) -> Option<Skill> {
    let (front, body) = split_frontmatter(raw);
    let body = body.trim().to_owned();
    if body.is_empty() {
        return None;
    }

    let name = front_value(front, "name")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback_name.to_owned());
    if !valid_name(&name) {
        return None;
    }
    let description = front_value(front, "description")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            body.lines()
                .find(|line| !line.trim().is_empty())
                .map(|line| line.trim().trim_start_matches('#').trim().to_owned())
                .unwrap_or_default()
        });

    Some(Skill {
        path: display_path.to_owned(),
        name,
        description: clip(&description, 240),
        body: clip(&body, MAX_BODY_BYTES),
    })
}

fn valid_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed == name
        && name.chars().count() <= 64
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.chars().any(|ch| ch.is_control() || ch.is_whitespace() || ch == '/' || ch == '\\')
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
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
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

fn normalize_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_owned()
}

fn display_directory(dir: &Path) -> String {
    if let Some(home) = tc_config::settings::home_dir()
        && let Ok(relative) = dir.strip_prefix(&home)
        && !relative.as_os_str().is_empty()
    {
        return format!("~/{}", normalize_slashes(relative));
    }
    normalize_slashes(dir)
}

fn label_for(root: &Path, dir: &Path) -> String {
    if let Ok(relative) = dir.strip_prefix(root)
        && !relative.as_os_str().is_empty()
    {
        return normalize_slashes(relative);
    }
    display_directory(dir)
}

/// Returns the native skills directory for the project or the device.
fn native_skills_root(root: &Path, global: bool) -> Result<PathBuf, String> {
    if global {
        let user = tc_config::settings::user_dir().ok_or_else(|| {
            "cannot determine the per-device configuration directory for skills".to_owned()
        })?;
        Ok(user.join("skills"))
    } else {
        Ok(root.join(SKILLS_DIR))
    }
}

fn is_git_source(source: &str) -> bool {
    let trimmed = source.trim();
    trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("git@")
        || trimmed.starts_with("ssh://")
        || trimmed.starts_with("file://")
        || trimmed.to_ascii_lowercase().ends_with(".git")
}

fn temp_clone_path() -> PathBuf {
    let nanos =
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |duration| duration.as_nanos());
    std::env::temp_dir().join(format!("truecode-skill-{}-{nanos}", std::process::id()))
}

fn clone_git_source(source: &str) -> Result<PathBuf, String> {
    let destination = temp_clone_path();
    let output = Command::new("git")
        .args(["clone", "--depth", "1", "--", source])
        .arg(&destination)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("could not run git to clone `{source}`: {err}"))?;
    if !output.status.success() {
        let _ = std::fs::remove_dir_all(&destination);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = clip(stderr.trim(), 2_000);
        return Err(format!("could not clone skill repository `{source}`: {detail}"));
    }
    Ok(destination)
}

/// Finds the skill inside a cloned repository.
///
/// Supported layouts: `SKILL.md` at the repository root, one directory with
/// `SKILL.md`, or `skills/<name>/SKILL.md`.
fn find_skill_source(root: &Path) -> Option<PathBuf> {
    if root.join(SKILL_FILE).is_file() {
        return Some(root.to_path_buf());
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        candidates.extend(
            entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).filter(
                |path| {
                    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
                        name != ".git" && name != "node_modules" && name != "target"
                    })
                },
            ),
        );
    }
    candidates.sort();
    for candidate in &candidates {
        if candidate.join(SKILL_FILE).is_file() {
            return Some(candidate.clone());
        }
    }
    if let Some(skills_dir) = candidates.iter().find(|path| {
        path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name == "skills")
    }) {
        let mut nested: Vec<PathBuf> = std::fs::read_dir(skills_dir)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && path.join(SKILL_FILE).is_file())
            .collect();
        nested.sort();
        if let Some(first) = nested.into_iter().next() {
            return Some(first);
        }
    }
    None
}

fn read_skill_candidate(path: &Path) -> Result<(String, String), String> {
    let file = if path.is_dir() {
        let candidate = path.join(SKILL_FILE);
        if !candidate.is_file() {
            return Err(format!(
                "`{}` is not a skill directory: {SKILL_FILE} is missing",
                path.display()
            ));
        }
        candidate
    } else if path.is_file() {
        path.to_path_buf()
    } else {
        return Err(format!("skill source `{}` does not exist", path.display()));
    };

    let raw = std::fs::read_to_string(&file)
        .map_err(|err| format!("cannot read `{}`: {err}", file.display()))?;
    let fallback = if path.is_dir() {
        path.file_name().and_then(|name| name.to_str()).unwrap_or("skill").to_owned()
    } else {
        path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("skill").to_owned()
    };
    Ok((raw, fallback))
}

fn rewrite_frontmatter_name(raw: &str, name: &str) -> String {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if let Some(rest) = text.strip_prefix("---")
        && let Some(rest) = rest.trim_start_matches('\r').strip_prefix('\n')
        && let Some(end) = rest.find("\n---")
    {
        let front = &rest[..end];
        let tail = &rest[end + 4..];
        let mut rebuilt = String::from("---\n");
        let mut replaced = false;
        for line in front.lines() {
            if line.split_once(':').is_some_and(|(key, _)| key.trim() == "name") {
                let _ = writeln!(rebuilt, "name: {name}");
                replaced = true;
            } else {
                rebuilt.push_str(line);
                rebuilt.push('\n');
            }
        }
        if !replaced {
            let _ = writeln!(rebuilt, "name: {name}");
        }
        rebuilt.push_str("---");
        rebuilt.push_str(tail);
        return rebuilt;
    }
    format!("---\nname: {name}\n---\n\n{raw}")
}

/// Installs a skill from a local directory, a Markdown file or a git URL.
///
/// The skill lands in `<root>/.truecode/skills/<name>/SKILL.md`, or in the
/// per-device skills directory when `global` is true. An existing skill with the
/// same name is not overwritten. Only regular files and directories are copied;
/// symlinks, `.git`, `node_modules` and `target` are skipped, and the copy is
/// bounded by file count and total size.
pub fn install(
    source: &str,
    root: &Path,
    global: bool,
    name: Option<&str>,
) -> Result<PathBuf, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("skill source is empty — pass a directory, a .md file or a git URL".to_owned());
    }
    if let Some(requested) = name
        && !valid_name(requested)
    {
        return Err(format!(
            "invalid skill name `{requested}` — use up to 64 characters without spaces or path separators"
        ));
    }

    let local = Path::new(source);
    if local.exists() {
        return install_from_path(local, root, global, name);
    }
    if is_git_source(source) {
        let clone = clone_git_source(source)?;
        let result = find_skill_source(&clone)
            .ok_or_else(|| {
                format!(
                    "cloned `{source}` but found no skill: expected {SKILL_FILE} at the root, in a direct subdirectory, or under skills/"
                )
            })
            .and_then(|skill_path| install_from_path(&skill_path, root, global, name));
        let _ = std::fs::remove_dir_all(&clone);
        return result;
    }
    Err(format!(
        "skill source `{source}` does not exist — pass a directory, a .md file or a git URL"
    ))
}

fn install_from_path(
    source: &Path,
    root: &Path,
    global: bool,
    requested_name: Option<&str>,
) -> Result<PathBuf, String> {
    let (raw, fallback) = read_skill_candidate(source)?;
    let (front, body) = split_frontmatter(&raw);
    if body.trim().is_empty() {
        return Err(format!("skill `{}` has an empty body", source.display()));
    }
    let front_name = front_value(front, "name").filter(|value| !value.is_empty());
    let desired = match requested_name {
        Some(name) => name.to_owned(),
        None => front_name.clone().unwrap_or(fallback),
    };
    if !valid_name(&desired) {
        return Err(format!(
            "invalid skill name `{desired}` — use up to 64 characters without spaces or path separators"
        ));
    }

    let rewritten = rewrite_frontmatter_name(&raw, &desired);
    let Some(parsed) = parse_skill(&rewritten, &desired, "candidate") else {
        return Err(format!(
            "skill `{}` is not usable: it needs a description or a non-empty body",
            source.display()
        ));
    };
    if parsed.name != desired {
        return Err(format!(
            "skill `{}` names itself `{}` instead of `{desired}`",
            source.display(),
            parsed.name
        ));
    }

    let skills_root = native_skills_root(root, global)?;
    std::fs::create_dir_all(&skills_root)
        .map_err(|err| format!("cannot create `{}`: {err}", skills_root.display()))?;
    let destination = skills_root.join(&desired);
    if destination.exists() {
        return Err(format!(
            "skill `{desired}` already exists at `{}` — remove it first with `truecode skills --remove {desired}`",
            destination.display()
        ));
    }
    std::fs::create_dir(&destination)
        .map_err(|err| format!("cannot create `{}`: {err}", destination.display()))?;

    let result = if source.is_dir() {
        let mut progress = CopyProgress { files: 0, bytes: 0 };
        copy_skill_tree(source, &destination, &rewritten, &mut progress)
    } else {
        write_skill_file(&destination, &rewritten)
    };
    if let Err(err) = result {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(err);
    }
    Ok(destination)
}

struct CopyProgress {
    files: usize,
    bytes: u64,
}

fn write_skill_file(destination: &Path, content: &str) -> Result<(), String> {
    let file = destination.join(SKILL_FILE);
    std::fs::write(&file, content)
        .map_err(|err| format!("cannot write `{}`: {err}", file.display()))
}

fn copy_skill_tree(
    source: &Path,
    destination: &Path,
    rewritten_skill: &str,
    progress: &mut CopyProgress,
) -> Result<(), String> {
    copy_directory_recursive(source, source, destination, rewritten_skill, progress, 0)
}

fn copy_directory_recursive(
    source_root: &Path,
    current: &Path,
    destination: &Path,
    rewritten_skill: &str,
    progress: &mut CopyProgress,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_COPY_DEPTH {
        return Err(format!("skill directory is nested deeper than {MAX_COPY_DEPTH} levels"));
    }
    let entries = std::fs::read_dir(current)
        .map_err(|err| format!("cannot read `{}`: {err}", current.display()))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();

    for path in paths {
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == ".git" || name == "node_modules" || name == "target")
        {
            continue;
        }
        let relative = path
            .strip_prefix(source_root)
            .map_err(|_| format!("`{}` escaped the skill directory", path.display()))?;
        let target = destination.join(relative);
        let metadata = std::fs::symlink_metadata(&path)
            .map_err(|err| format!("cannot inspect `{}`: {err}", path.display()))?;
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            std::fs::create_dir_all(&target)
                .map_err(|err| format!("cannot create `{}`: {err}", target.display()))?;
            copy_directory_recursive(
                source_root,
                &path,
                destination,
                rewritten_skill,
                progress,
                depth + 1,
            )?;
        } else if metadata.is_file() {
            progress.files += 1;
            if progress.files > MAX_INSTALL_FILES {
                return Err(format!(
                    "skill directory has more than {MAX_INSTALL_FILES} files — copy only what the skill needs"
                ));
            }
            if relative == Path::new(SKILL_FILE) {
                write_skill_file(destination, rewritten_skill)?;
            } else {
                progress.bytes = progress.bytes.saturating_add(metadata.len());
                if progress.bytes > MAX_INSTALL_BYTES {
                    return Err(
                        "skill directory is larger than 10 MB — copy only what the skill needs"
                            .to_owned(),
                    );
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|err| format!("cannot create `{}`: {err}", parent.display()))?;
                }
                std::fs::copy(&path, &target)
                    .map_err(|err| format!("cannot copy `{}`: {err}", path.display()))?;
            }
        }
    }
    Ok(())
}

/// Removes an installed skill from the project or device skills directory.
///
/// Only a directory under the native skills root that contains `SKILL.md` is
/// removed. Path traversal names are rejected.
pub fn remove(name: &str, root: &Path, global: bool) -> Result<PathBuf, String> {
    if !valid_name(name) {
        return Err(format!(
            "invalid skill name `{name}` — use up to 64 characters without spaces or path separators"
        ));
    }
    let skills_root = native_skills_root(root, global)?;
    let canonical_root = skills_root.canonicalize().map_err(|err| {
        format!("cannot locate skills directory `{}`: {err}", skills_root.display())
    })?;
    let target = skills_root.join(name);
    if !target.join(SKILL_FILE).is_file() {
        return Err(format!("skill `{name}` is not installed at `{}`", target.display()));
    }
    let canonical_target = target
        .canonicalize()
        .map_err(|err| format!("cannot locate `{}`: {err}", target.display()))?;
    if canonical_target == canonical_root || !canonical_target.starts_with(&canonical_root) {
        return Err(format!(
            "refusing to remove `{}`: it is outside the skills directory",
            target.display()
        ));
    }
    std::fs::remove_dir_all(&canonical_target)
        .map_err(|err| format!("cannot remove `{}`: {err}", target.display()))?;
    Ok(target)
}

/// Creates a starter skill with front matter and a short placeholder body.
pub fn scaffold(name: &str, root: &Path, global: bool) -> Result<PathBuf, String> {
    if !valid_name(name) {
        return Err(format!(
            "invalid skill name `{name}` — use up to 64 characters without spaces or path separators"
        ));
    }
    let skills_root = native_skills_root(root, global)?;
    std::fs::create_dir_all(&skills_root)
        .map_err(|err| format!("cannot create `{}`: {err}", skills_root.display()))?;
    let destination = skills_root.join(name);
    if destination.exists() {
        return Err(format!(
            "skill `{name}` already exists at `{}` — remove it first with `truecode skills --remove {name}`",
            destination.display()
        ));
    }
    std::fs::create_dir(&destination)
        .map_err(|err| format!("cannot create `{}`: {err}", destination.display()))?;
    let body = format!(
        "---\nname: {name}\ndescription: Describe when this skill should be used.\n---\n\nExplain the workflow this skill should follow. Keep it specific and verifiable.\n"
    );
    if let Err(err) = write_skill_file(&destination, &body) {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(err);
    }
    Ok(destination)
}

/// Loads a skill's instructions into the conversation.
#[derive(Debug)]
pub struct SkillTool {
    skills: Vec<Skill>,
    description: String,
}

impl SkillTool {
    /// Builds the tool from the skills found in the project, plugins and global roots.
    #[must_use]
    pub fn load(root: &Path) -> Self {
        Self::from_skills(load(root))
    }

    /// Builds the tool from project roots plus extra plugin skill directories.
    #[must_use]
    pub fn load_with_extra(root: &Path, extra_dirs: &[PathBuf]) -> Self {
        Self::from_skills(load_with_extra(root, extra_dirs))
    }

    fn from_skills(skills: Vec<Skill>) -> Self {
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

    fn write_skill(root: &Path, dir: &str, content: &str) {
        let path = root.join(dir);
        std::fs::create_dir_all(&path).expect("skills dir");
        std::fs::write(path.join(SKILL_FILE), content).expect("skill file");
    }

    fn project_roots(root: &Path) -> Vec<(PathBuf, String)> {
        vec![(root.join(SKILLS_DIR), SKILLS_DIR.to_owned())]
    }

    fn project_skills(root: &Path) -> Vec<Skill> {
        load_roots(&project_roots(root))
    }

    fn skill_dir(root: &Path, dir: &str, content: &str) {
        write_skill(root, &format!("{SKILLS_DIR}/{dir}"), content);
    }

    #[test]
    fn a_skill_is_read_from_front_matter_and_body() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(
            dir.path(),
            "release",
            "---\nname: release\ndescription: How to cut a release\n---\nRun the checks first.\n",
        );
        let skills = project_skills(dir.path());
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
        let skills = project_skills(dir.path());
        assert_eq!(skills[0].name, "testing");
        assert_eq!(skills[0].body, "Use cargo test.");
    }

    #[test]
    fn an_empty_skill_is_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(dir.path(), "empty", "---\nname: empty\n---\n   \n");
        assert!(project_skills(dir.path()).is_empty());
    }

    #[test]
    fn skills_are_sorted_by_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(dir.path(), "z", "---\nname: zeta\n---\nz");
        skill_dir(dir.path(), "a", "---\nname: alpha\n---\na");
        let names: Vec<String> = project_skills(dir.path()).into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["alpha".to_owned(), "zeta".to_owned()]);
    }

    #[test]
    fn a_direct_markdown_file_is_a_skill() {
        let dir = tempfile::tempdir().expect("temp dir");
        let skills_dir = dir.path().join(".claude").join("skills");
        std::fs::create_dir_all(&skills_dir).expect("skills dir");
        std::fs::write(
            skills_dir.join("lint.md"),
            "---\nname: lint\ndescription: Run the linter\n---\nRun it twice.\n",
        )
        .expect("skill file");
        let skills =
            load_roots(&[(dir.path().join(".claude").join("skills"), ".claude/skills".to_owned())]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "lint");
        assert_eq!(skills[0].path, ".claude/skills/lint.md");
    }

    #[test]
    fn the_first_root_wins_for_a_duplicate_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        let project = dir.path().join(".truecode").join("skills");
        let compat = dir.path().join(".claude").join("skills");
        write_skill(
            &project,
            "shared",
            "---\nname: shared\ndescription: project\n---\nproject body",
        );
        write_skill(&compat, "shared", "---\nname: shared\ndescription: compat\n---\ncompat body");
        let skills = load_roots(&[
            (project, ".truecode/skills".to_owned()),
            (compat, ".claude/skills".to_owned()),
        ]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].description, "project");
        assert_eq!(skills[0].body, "project body");
    }

    #[test]
    fn extra_roots_sit_between_project_and_global() {
        let dir = tempfile::tempdir().expect("temp dir");
        let project = dir.path().join(".truecode").join("skills");
        let extra = dir.path().join(".truecode").join("plugins").join("demo").join("skills");
        let global = dir.path().join("global-skills");
        write_skill(&project, "a", "---\nname: a\ndescription: project\n---\nproject");
        write_skill(&extra, "a", "---\nname: a\ndescription: plugin\n---\nplugin");
        write_skill(&extra, "b", "---\nname: b\ndescription: plugin\n---\nplugin b");
        write_skill(&global, "b", "---\nname: b\ndescription: global\n---\nglobal b");
        let skills = load_roots(&[
            (project, ".truecode/skills".to_owned()),
            (extra, ".truecode/plugins/demo/skills".to_owned()),
            (global, "global".to_owned()),
        ]);
        assert_eq!(skills.len(), 2);
        assert_eq!(skills[0].name, "a");
        assert_eq!(skills[0].description, "project");
        assert_eq!(skills[1].name, "b");
        assert_eq!(skills[1].description, "plugin");
    }

    #[test]
    fn invalid_names_and_missing_bodies_are_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(dir.path(), "bad", "---\nname: bad name\n---\nbody");
        skill_dir(dir.path(), "traversal", "---\nname: ../escape\n---\nbody");
        skill_dir(dir.path(), "empty", "---\nname: empty\n---\n   ");
        assert!(project_skills(dir.path()).is_empty());
    }

    #[test]
    fn load_from_roots_reads_the_given_directories() {
        let dir = tempfile::tempdir().expect("temp dir");
        let skills_dir = dir.path().join("skills");
        write_skill(&skills_dir, "one", "---\ndescription: One\n---\nBody one.");
        let skills = load_from_roots(&[skills_dir]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "one");
    }

    #[tokio::test]
    async fn the_skill_tool_loads_a_body_and_lists_names_on_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        skill_dir(
            dir.path(),
            "release",
            "---\nname: release\ndescription: cut a release\n---\nBody text.",
        );
        let tool = SkillTool::from_skills(project_skills(dir.path()));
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

    #[test]
    fn install_copies_a_skill_directory_and_preserves_supporting_files() {
        let source = tempfile::tempdir().expect("source dir");
        let src_skill = source.path().join("my-skill");
        std::fs::create_dir_all(src_skill.join("references")).expect("skill dir");
        std::fs::write(
            src_skill.join(SKILL_FILE),
            "---\nname: original\ndescription: Installable skill\n---\nDo the thing.\n",
        )
        .expect("SKILL.md");
        std::fs::write(src_skill.join("references").join("notes.txt"), "notes").expect("notes");

        let project = tempfile::tempdir().expect("project dir");
        let installed =
            install(src_skill.to_str().expect("path"), project.path(), false, Some("renamed"))
                .expect("install works");
        assert!(installed.join(SKILL_FILE).is_file());
        assert!(installed.join("references").join("notes.txt").is_file());
        let raw = std::fs::read_to_string(installed.join(SKILL_FILE)).expect("installed skill");
        assert!(raw.contains("name: renamed"), "frontmatter name should be rewritten: {raw}");
        let skills = project_skills(project.path());
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "renamed");
        assert_eq!(skills[0].body, "Do the thing.");

        let err =
            install(src_skill.to_str().expect("path"), project.path(), false, Some("renamed"))
                .expect_err("existing skill is not overwritten");
        assert!(err.contains("already exists"), "unexpected: {err}");
    }

    #[test]
    fn install_accepts_a_direct_markdown_file() {
        let source = tempfile::tempdir().expect("source dir");
        let file = source.path().join("review.md");
        std::fs::write(&file, "---\ndescription: Review helper\n---\nReview carefully.\n")
            .expect("skill file");
        let project = tempfile::tempdir().expect("project dir");
        let installed = install(file.to_str().expect("path"), project.path(), false, None)
            .expect("install works");
        assert_eq!(installed.file_name().and_then(|name| name.to_str()), Some("review"));
        let skills = project_skills(project.path());
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "review");
        assert_eq!(skills[0].description, "Review helper");
    }

    #[test]
    fn install_rejects_bad_names_and_empty_skills() {
        let project = tempfile::tempdir().expect("project dir");
        let source = tempfile::tempdir().expect("source dir");
        let skill = source.path().join("empty-skill");
        std::fs::create_dir_all(&skill).expect("skill dir");
        std::fs::write(skill.join(SKILL_FILE), "---\nname: empty\n---\n   ").expect("skill file");
        assert!(install(skill.to_str().expect("path"), project.path(), false, None).is_err());
        assert!(install("missing-source-xyz", project.path(), false, None).is_err());
        let valid = source.path().join("valid");
        std::fs::create_dir_all(&valid).expect("skill dir");
        std::fs::write(valid.join(SKILL_FILE), "---\nname: valid\n---\nBody").expect("skill file");
        assert!(
            install(valid.to_str().expect("path"), project.path(), false, Some("../bad")).is_err()
        );
    }

    #[test]
    fn scaffold_then_remove_round_trip() {
        let project = tempfile::tempdir().expect("project dir");
        let created = scaffold("fresh", project.path(), false).expect("scaffold works");
        assert!(created.join(SKILL_FILE).is_file());
        let skills = project_skills(project.path());
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "fresh");
        assert!(scaffold("fresh", project.path(), false).is_err());

        let removed = remove("fresh", project.path(), false).expect("remove works");
        assert!(!removed.exists());
        assert!(remove("../outside", project.path(), false).is_err());
        assert!(remove("fresh", project.path(), false).is_err());
    }

    #[test]
    fn git_sources_are_recognised_but_local_paths_are_not_cloned() {
        assert!(is_git_source("https://example.com/team/skills.git"));
        assert!(is_git_source("git@example.com:team/skills.git"));
        assert!(is_git_source("ssh://example.com/team/skills"));
        assert!(!is_git_source("./local/skills"));
        assert!(!is_git_source("C:\\local\\skills"));
    }

    #[cfg(unix)]
    #[test]
    fn install_skips_symlinks() {
        use std::os::unix::fs::symlink;

        let source = tempfile::tempdir().expect("source dir");
        let skill = source.path().join("linked");
        std::fs::create_dir_all(&skill).expect("skill dir");
        std::fs::write(skill.join(SKILL_FILE), "---\nname: linked\n---\nBody").expect("skill file");
        let outside = source.path().join("outside.txt");
        std::fs::write(&outside, "secret").expect("outside");
        symlink(&outside, skill.join("link.txt")).expect("symlink");
        let project = tempfile::tempdir().expect("project dir");
        let installed = install(skill.to_str().expect("path"), project.path(), false, None)
            .expect("install works");
        assert!(!installed.join("link.txt").exists());
    }
}
