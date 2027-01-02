//! Governed memory for the CLI and TUI.
//!
//! One small, explicit store with the controls the backlog asked for:
//! scope (`project` or `global`), importance (1–5), decay, forget, export and
//! a preview of exactly what goes into the model prompt. Unlike the optional
//! `episodic-memory` Lab, this store only holds entries a person or the CLI
//! added on purpose, so showing "what went into the prompt" stays honest.
//!
//! Secrets are redacted before an entry is stored. Sensitive paths are
//! refused. Every write is atomic and the store is capped in size.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Maximum entries kept per scope.
pub const MAX_ENTRIES: usize = 400;
/// Maximum characters accepted for one memory entry.
pub const MAX_TEXT_CHARS: usize = 2_000;
/// Default prompt budget in characters.
pub const DEFAULT_PROMPT_BUDGET: usize = 1_200;

/// Where a memory entry lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryScope {
    /// Stored under `.truecode/memory/governed.json` in the project.
    Project,
    /// Stored in the per-device config directory.
    Global,
}

impl MemoryScope {
    /// Parses `project` or `global`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "project" | "repo" | "local" => Some(Self::Project),
            "global" | "user" => Some(Self::Global),
            _ => None,
        }
    }

    /// Label used in listings and prompt lines.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Global => "global",
        }
    }
}

/// One governed memory entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntry {
    /// Stable id derived from scope and text.
    pub id: String,
    /// Redacted text.
    pub text: String,
    /// Scope of the entry.
    pub scope: MemoryScope,
    /// Base importance, 1 (low) to 5 (high).
    pub importance: u8,
    /// When the entry was first stored, RFC 3339.
    pub created_at: String,
    /// When the entry was last changed or decayed, RFC 3339.
    pub updated_at: String,
    /// When the entry was last selected for a prompt, RFC 3339.
    #[serde(default)]
    pub last_used_at: Option<String>,
    /// How often a session selected the entry for the prompt.
    #[serde(default)]
    pub uses: u32,
}

impl MemoryEntry {
    /// Importance after age decay: one point per full 30 unused days, minimum 1.
    #[must_use]
    pub fn effective_importance(&self, now: DateTime<Utc>) -> u8 {
        let reference = self
            .last_used_at
            .as_deref()
            .and_then(parse_time)
            .or_else(|| parse_time(&self.updated_at))
            .or_else(|| parse_time(&self.created_at))
            .unwrap_or(now);
        let days = now.signed_duration_since(reference).num_days().max(0);
        let decay = u8::try_from(days / 30).unwrap_or(u8::MAX);
        self.importance.saturating_sub(decay).max(1)
    }

    /// Ranking score used to pick prompt entries.
    #[must_use]
    pub fn score(&self, now: DateTime<Utc>) -> i64 {
        let effective = i64::from(self.effective_importance(now));
        i64::from(self.uses.min(50)) * 2 + effective * 10
    }
}

/// One scope's store file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryStore {
    /// Schema version.
    pub version: u32,
    /// Entries in this scope.
    pub entries: Vec<MemoryEntry>,
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self { version: 1, entries: Vec::new() }
    }
}

/// Result of forgetting entries.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Forgotten {
    /// Entries that were removed.
    pub removed: Vec<MemoryEntry>,
}

/// One decay change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecayChange {
    /// Entry id.
    pub id: String,
    /// Importance before decay.
    pub before: u8,
    /// Importance after decay.
    pub after: u8,
    /// Whether the entry was pruned as expired.
    pub pruned: bool,
}

/// Entries selected for the prompt plus what was left out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptSelection {
    /// Entries included, in ranking order.
    pub included: Vec<MemoryEntry>,
    /// Entries skipped because the budget was full.
    pub skipped: Vec<MemoryEntry>,
    /// Rendered prompt section (empty when no entries exist).
    pub section: String,
}

/// Path of the project store.
#[must_use]
pub fn project_path(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join("memory").join("governed.json")
}

/// Path of the global store, or `None` when no per-device config directory
/// exists.
#[must_use]
pub fn global_path() -> Option<PathBuf> {
    tc_config::settings::user_dir().map(|dir| dir.join("memory").join("governed.json"))
}

/// Resolves the store path for one scope.
#[must_use]
pub fn store_path(root: &Path, scope: MemoryScope) -> Option<PathBuf> {
    match scope {
        MemoryScope::Project => Some(project_path(root)),
        MemoryScope::Global => global_path(),
    }
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw).ok().map(|dt| dt.with_timezone(&Utc))
}

fn entry_id(scope: MemoryScope, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(scope.label().as_bytes());
    hasher.update(b":");
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::new();
    for byte in digest.iter().take(6) {
        let _ = write!(hex, "{byte:02x}");
    }
    format!("mem-{hex}")
}

fn load_at(path: &Path) -> MemoryStore {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<MemoryStore>(&raw).ok())
        .filter(|store| store.version == 1)
        .unwrap_or_default()
}

fn save_at(path: &Path, store: &MemoryStore) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let encoded = serde_json::to_string_pretty(store)
        .map_err(|err| format!("cannot encode memory store: {err}"))?;
    if encoded.len() > 2 * 1024 * 1024 {
        return Err("memory store exceeds its 2 MiB size cap; forget some entries first".to_owned());
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, encoded.as_bytes())
        .map_err(|err| format!("cannot write {}: {err}", temp.display()))?;
    std::fs::rename(&temp, path).map_err(|err| format!("cannot replace {}: {err}", path.display()))
}

/// Loads one scope's store.
#[must_use]
pub fn load(root: &Path, scope: MemoryScope) -> MemoryStore {
    store_path(root, scope).map_or_else(MemoryStore::default, |path| load_at(&path))
}

/// Loads project and global entries together, project first.
#[must_use]
pub fn load_merged(root: &Path) -> Vec<MemoryEntry> {
    let mut entries = load(root, MemoryScope::Project).entries;
    entries.extend(load(root, MemoryScope::Global).entries);
    entries
}

/// Whether text mentions a sensitive path or credential file.
///
/// The whole text is checked first (it may be a path), then each token, so
/// `see .env for the key` is refused as well as a bare `.env`.
fn mentions_sensitive_path(text: &str) -> bool {
    if crate::labs::sensitive_path(text).is_some() {
        return true;
    }
    text.split(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                ',' | ';' | ':' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '`' | '<' | '>'
            )
    })
    .map(|token| token.trim_end_matches(['.', '!', '?']))
    .filter(|token| !token.is_empty())
    .any(|token| {
        crate::labs::sensitive_path(token).is_some()
            || token.split(['/', '\\']).any(|part| crate::labs::sensitive_path(part).is_some())
    })
}

/// Adds a memory entry to one scope.
///
/// Empty text, text over [`MAX_TEXT_CHARS`] and sensitive path mentions are
/// refused. Secrets are redacted before storing; the redacted form is what is
/// returned.
pub fn add(
    root: &Path,
    text: &str,
    scope: MemoryScope,
    importance: u8,
) -> Result<MemoryEntry, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("memory text is empty".to_owned());
    }
    if trimmed.chars().count() > MAX_TEXT_CHARS {
        return Err(format!("memory text is longer than {MAX_TEXT_CHARS} characters"));
    }
    if mentions_sensitive_path(trimmed) {
        return Err("memory refuses sensitive paths and credential files".to_owned());
    }
    let redacted = tc_config::redact::redact_with_marker(trimmed);
    let importance = importance.clamp(1, 5);
    let path = store_path(root, scope)
        .ok_or_else(|| "global memory needs a per-device config directory".to_owned())?;
    let mut store = load_at(&path);
    let id = entry_id(scope, &redacted);
    let now = now_rfc3339();
    if let Some(existing) = store.entries.iter_mut().find(|entry| entry.id == id) {
        existing.importance = existing.importance.max(importance);
        existing.updated_at = now;
        let entry = existing.clone();
        save_at(&path, &store)?;
        return Ok(entry);
    }
    if store.entries.len() >= MAX_ENTRIES {
        return Err(format!("memory store already holds {MAX_ENTRIES} entries; forget some first"));
    }
    let entry = MemoryEntry {
        id,
        text: redacted,
        scope,
        importance,
        created_at: now.clone(),
        updated_at: now,
        last_used_at: None,
        uses: 0,
    };
    store.entries.push(entry.clone());
    save_at(&path, &store)?;
    Ok(entry)
}

/// Forgets entries matching an id prefix or a case-insensitive text fragment.
///
/// With `scope` set only that scope is searched; otherwise both are.
pub fn forget(root: &Path, query: &str, scope: Option<MemoryScope>) -> Result<Forgotten, String> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Err("forget needs an id or text fragment".to_owned());
    }
    let scopes: Vec<MemoryScope> =
        scope.map_or_else(|| vec![MemoryScope::Project, MemoryScope::Global], |scope| vec![scope]);
    let mut forgotten = Forgotten::default();
    for scope in scopes {
        let Some(path) = store_path(root, scope) else {
            continue;
        };
        if !path.exists() {
            continue;
        }
        let mut store = load_at(&path);
        let before = store.entries.len();
        let mut removed: Vec<MemoryEntry> = Vec::new();
        store.entries.retain(|entry| {
            let matches = entry.id.starts_with(&query)
                || entry.text.to_lowercase().contains(&query)
                || entry.text.to_lowercase() == query;
            if matches {
                removed.push(entry.clone());
                false
            } else {
                true
            }
        });
        if store.entries.len() != before {
            save_at(&path, &store)?;
            forgotten.removed.extend(removed);
        }
    }
    Ok(forgotten)
}

/// Applies age decay to one scope.
///
/// Entries unused for 180 days whose base importance is already 1 are pruned.
/// With `apply` false nothing is written and the changes are only reported.
pub fn decay(
    root: &Path,
    scope: MemoryScope,
    now: DateTime<Utc>,
    apply: bool,
) -> Result<Vec<DecayChange>, String> {
    let Some(path) = store_path(root, scope) else {
        return Ok(Vec::new());
    };
    if !path.exists() {
        return Ok(Vec::new());
    }
    let mut store = load_at(&path);
    let mut changes = Vec::new();
    let mut kept = Vec::new();
    for mut entry in store.entries {
        let effective = entry.effective_importance(now);
        let reference = entry
            .last_used_at
            .as_deref()
            .and_then(parse_time)
            .or_else(|| parse_time(&entry.updated_at))
            .or_else(|| parse_time(&entry.created_at))
            .unwrap_or(now);
        let idle_days = now.signed_duration_since(reference).num_days().max(0);
        let pruned = entry.importance <= 1 && effective <= 1 && idle_days >= 180;
        if effective != entry.importance || pruned {
            changes.push(DecayChange {
                id: entry.id.clone(),
                before: entry.importance,
                after: if pruned { 0 } else { effective },
                pruned,
            });
        }
        if pruned {
            continue;
        }
        if effective != entry.importance {
            entry.importance = effective;
            entry.updated_at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        }
        kept.push(entry);
    }
    store.entries = kept;
    if apply && !changes.is_empty() {
        save_at(&path, &store)?;
    }
    Ok(changes)
}

/// Selects entries for the prompt within a character budget.
///
/// The rendered section lists each included entry with its scope and effective
/// importance. Entries that did not fit are returned in `skipped` so a caller
/// can show what was left out.
#[must_use]
pub fn selection(root: &Path, budget_chars: usize) -> PromptSelection {
    let now = Utc::now();
    let mut entries = load_merged(root);
    if entries.is_empty() {
        return PromptSelection::default();
    }
    entries.sort_by(|a, b| {
        b.score(now)
            .cmp(&a.score(now))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut out =
        format!("Governed memory ({} entries; project and global, redacted):\n", entries.len());
    let mut selection = PromptSelection::default();
    for entry in entries {
        let line = format!(
            "- [{} · importance {}] {}\n",
            entry.scope.label(),
            entry.effective_importance(now),
            entry.text.replace('\n', " ")
        );
        if out.chars().count() + line.chars().count() <= budget_chars.max(120)
            || selection.included.is_empty()
        {
            // Always include at least one entry, clipped if needed, so a tiny
            // budget still shows something useful.
            if out.chars().count() + line.chars().count() > budget_chars.max(120) {
                let remaining = budget_chars.max(120).saturating_sub(out.chars().count());
                let clipped: String = line.chars().take(remaining.saturating_sub(2)).collect();
                out.push_str(&clipped);
                out.push_str("…\n");
            } else {
                out.push_str(&line);
            }
            selection.included.push(entry);
        } else {
            selection.skipped.push(entry);
        }
    }
    selection.section = out;
    selection
}

/// Renders the prompt section with the default budget.
#[must_use]
pub fn prompt_section(root: &Path) -> String {
    selection(root, DEFAULT_PROMPT_BUDGET).section
}

/// Renders one entry line for listings.
#[must_use]
pub fn render_entry(entry: &MemoryEntry, now: DateTime<Utc>) -> String {
    format!(
        "{:<12} {:<8} imp {}→{}  {}",
        entry.id,
        entry.scope.label(),
        entry.importance,
        entry.effective_importance(now),
        entry.text.replace('\n', " ")
    )
}

/// Human-readable listing of one or both scopes.
#[must_use]
pub fn render_list(root: &Path, scope: Option<MemoryScope>) -> String {
    let entries = match scope {
        Some(scope) => load(root, scope).entries,
        None => load_merged(root),
    };
    if entries.is_empty() {
        return match scope {
            Some(scope) => format!(
                "No {} memory entries yet. Add one with `truecode memory add <text> --scope {}`.",
                scope.label(),
                scope.label()
            ),
            None => "No memory entries yet. Add one with `truecode memory add <text>`.".to_owned(),
        };
    }
    let now = Utc::now();
    let mut out = format!(
        "{} governed memory entr{}:\n",
        entries.len(),
        if entries.len() == 1 { "y" } else { "ies" }
    );
    for entry in &entries {
        let _ = writeln!(out, "{}", render_entry(entry, now));
    }
    out
}

/// Exports entries as JSON or Markdown.
pub fn export(root: &Path, scope: Option<MemoryScope>, format: &str) -> Result<String, String> {
    let entries = match scope {
        Some(scope) => load(root, scope).entries,
        None => load_merged(root),
    };
    match format.trim().to_ascii_lowercase().as_str() {
        "json" => serde_json::to_string_pretty(&entries)
            .map_err(|err| format!("cannot encode memory export: {err}")),
        "md" | "markdown" => {
            let mut out = String::from("# true-code memory\n\n");
            for entry in entries {
                let _ = writeln!(
                    out,
                    "- **{}** ({} · importance {}) — {}",
                    entry.id,
                    entry.scope.label(),
                    entry.importance,
                    entry.text.replace('\n', " ")
                );
            }
            Ok(out)
        }
        other => Err(format!("unknown memory export format `{other}` — use json or md")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_lists_and_redacting_entries() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry =
            add(dir.path(), "Use pnpm for the website", MemoryScope::Project, 4).expect("add");
        assert!(entry.id.starts_with("mem-"));
        assert_eq!(entry.scope, MemoryScope::Project);
        assert_eq!(entry.importance, 4);

        let secret = add(
            dir.path(),
            "token is sk-abcdefghijklmnopqrstuvwxyz123456",
            MemoryScope::Project,
            5,
        )
        .expect("add");
        // Never print the stored text in an assertion message; the stored
        // value is checked for the marker and the original token is absent.
        assert!(secret.text.contains("[REDACTED]"));
        assert!(!secret.text.contains("sk-abcdef"));
        assert!(secret.text.len() < 64);

        let listed = render_list(dir.path(), None);
        assert!(listed.contains("Use pnpm"));
        assert!(listed.contains("REDACTED"));
    }

    #[test]
    fn scope_separation_and_merging_are_clear() {
        let dir = tempfile::tempdir().expect("temp dir");
        add(dir.path(), "project fact", MemoryScope::Project, 3).expect("project");
        let merged = load_merged(dir.path());
        assert!(merged.iter().any(|entry| entry.text == "project fact"));
        assert!(
            load_merged(dir.path())
                .iter()
                .all(|entry| entry.scope == MemoryScope::Project
                    || entry.scope == MemoryScope::Global)
        );
        let global_only = load(dir.path(), MemoryScope::Global).entries;
        assert!(!global_only.iter().any(|entry| entry.text == "project fact"));
    }

    #[test]
    fn forget_matches_id_prefix_and_text_fragment() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = add(dir.path(), "Always run cargo fmt", MemoryScope::Project, 3).expect("add");
        add(dir.path(), "Release notes live in CHANGELOG.md", MemoryScope::Project, 2)
            .expect("add");
        let removed =
            forget(dir.path(), &first.id[..8], Some(MemoryScope::Project)).expect("forget");
        assert_eq!(removed.removed.len(), 1);
        let removed = forget(dir.path(), "changelog", None).expect("forget");
        assert_eq!(removed.removed.len(), 1);
        assert!(load(dir.path(), MemoryScope::Project).entries.is_empty());
    }

    #[test]
    fn decay_lowers_importance_by_age_and_prunes_expired_entries() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = add(dir.path(), "old note", MemoryScope::Project, 4).expect("add");
        let mut store = load(dir.path(), MemoryScope::Project);
        store.entries[0].created_at = "2026-01-01T00:00:00Z".to_owned();
        store.entries[0].updated_at = "2026-01-01T00:00:00Z".to_owned();
        save_at(&project_path(dir.path()), &store).expect("save");

        let now = parse_time("2026-03-15T00:00:00Z").expect("time");
        let changes = decay(dir.path(), MemoryScope::Project, now, true).expect("decay");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].before, 4);
        assert_eq!(changes[0].after, 2);
        let after = load(dir.path(), MemoryScope::Project);
        assert_eq!(after.entries[0].importance, 2);

        let old = add(dir.path(), "expired note", MemoryScope::Project, 1).expect("add");
        let mut store = load(dir.path(), MemoryScope::Project);
        for item in &mut store.entries {
            if item.id == old.id {
                item.created_at = "2025-01-01T00:00:00Z".to_owned();
                item.updated_at = "2025-01-01T00:00:00Z".to_owned();
            }
        }
        save_at(&project_path(dir.path()), &store).expect("save");
        let now = parse_time("2026-03-15T00:00:00Z").expect("time");
        let changes = decay(dir.path(), MemoryScope::Project, now, true).expect("decay");
        assert!(changes.iter().any(|change| change.pruned && change.id == old.id));
        assert!(
            !load(dir.path(), MemoryScope::Project).entries.iter().any(|item| item.id == old.id)
        );
        let _ = entry;
    }

    #[test]
    fn prompt_selection_respects_budget_and_reports_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        add(dir.path(), "high value entry", MemoryScope::Project, 5).expect("add");
        for index in 0..12 {
            add(
                dir.path(),
                &format!("filler memory entry number {index} with some extra words"),
                MemoryScope::Project,
                1,
            )
            .expect("add");
        }
        let selected = selection(dir.path(), 300);
        assert!(!selected.included.is_empty());
        assert!(!selected.skipped.is_empty());
        assert!(selected.section.chars().count() <= 302, "{}", selected.section.chars().count());
        assert!(selected.section.contains("high value entry"));
        let prompt = prompt_section(dir.path());
        assert!(prompt.starts_with("Governed memory"));
        assert!(prompt.contains("project · importance 5"));
        assert!(!selection(dir.path(), 300).skipped.is_empty());
    }

    #[test]
    fn export_supports_json_and_markdown_and_rejects_unknown_formats() {
        let dir = tempfile::tempdir().expect("temp dir");
        add(dir.path(), "Remember the release branch", MemoryScope::Project, 3).expect("add");
        let json = export(dir.path(), None, "json").expect("json");
        assert!(json.contains("Remember the release branch"));
        let md = export(dir.path(), None, "md").expect("md");
        assert!(md.starts_with("# true-code memory"));
        assert!(export(dir.path(), None, "xml").is_err());
    }

    #[test]
    fn invalid_inputs_are_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(add(dir.path(), "   ", MemoryScope::Project, 3).is_err());
        assert!(add(dir.path(), &"x".repeat(MAX_TEXT_CHARS + 1), MemoryScope::Project, 3).is_err());
        assert!(add(dir.path(), "see .env for the key", MemoryScope::Project, 3).is_err());
        assert!(forget(dir.path(), " ", None).is_err());
    }
}
