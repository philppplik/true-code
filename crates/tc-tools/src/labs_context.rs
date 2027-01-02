//! Wave-2 Labs context features: episodic memory, progressive repo-map focus,
//! context checkpoints and bounded multi-agent negotiation records.
//!
//! Everything here is local, deterministic and bounded. Stored text is redacted
//! with the normal secret-redaction rules before it touches disk.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};
use tc_core::{Event, EventKind};

const MAX_MEMORY_ENTITIES: usize = 400;
const MAX_MEMORY_BYTES: usize = 512 * 1024;
const MAX_MEMORY_PROMPT_CHARS: usize = 1_400;
const MAX_ENTITY_TEXT: usize = 240;
const MAX_ENTITY_FILES: usize = 16;
const MAX_USAGE_ENTRIES: usize = 2_000;
const MAX_USAGE_BYTES: usize = 256 * 1024;
/// Upper bound on session-log bytes read when recording memory. Larger logs use
/// their newest tail so a long session stays bounded in time and memory.
const MAX_SESSION_LOG_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SESSION_LOG_LINES: usize = 50_000;
const MAX_MESSAGE_LINES: usize = 400;
/// Prompt cap for the injected repo-map focus section.
pub const REPO_MAP_PROMPT_MAX_CHARS: usize = 4_000;
const MAX_CHECKPOINT_CHARS: usize = 64 * 1024;
const MAX_NEGOTIATION_ROUNDS: usize = 6;
const MAX_NEGOTIATION_MESSAGES: usize = MAX_NEGOTIATION_ROUNDS * 2;
const MAX_NEGOTIATION_MESSAGE_CHARS: usize = 2_000;
const MAX_EVIDENCE_ITEMS: usize = 10;
const MAX_EVIDENCE_CHARS: usize = 500;
const MAX_DIFF_LINES: usize = 120;
static WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);
static NEGOTIATION_COUNTER: AtomicU64 = AtomicU64::new(0);

fn redact_clip(raw: &str, limit: usize) -> String {
    let redacted = tc_config::redact::redact_with_marker(raw.trim());
    if redacted.chars().count() <= limit {
        return redacted;
    }
    let keep = limit.saturating_sub(3);
    let clipped: String = redacted.chars().take(keep).collect();
    format!("{clipped}...")
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        WRITE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&tmp, bytes).map_err(|err| format!("cannot write {}: {err}", tmp.display()))?;
    if std::fs::rename(&tmp, path).is_ok() {
        return Ok(());
    }
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {err}", path.display())
    })
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

// --- Episodic session memory graph -----------------------------------------

/// One entity in the local episodic memory graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntity {
    /// Stable id, e.g. `file:src-lib-rs` or `decision:abc123`.
    pub id: String,
    /// Entity kind: `file`, `module`, `decision` or `question`.
    pub kind: String,
    /// Redacted display label.
    pub label: String,
    /// Files associated with this entity.
    pub files: Vec<String>,
    /// How often the entity was observed.
    pub evidence_count: usize,
    /// Last time the entity was observed, RFC 3339.
    pub last_seen: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct MemoryGraph {
    version: u32,
    updated_at: String,
    entities: Vec<MemoryEntity>,
}

impl Default for MemoryGraph {
    fn default() -> Self {
        Self { version: 1, updated_at: String::new(), entities: Vec::new() }
    }
}

/// Path of the episodic memory graph.
#[must_use]
pub fn memory_path(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join("memory").join("graph.json")
}

fn load_memory(root: &Path) -> MemoryGraph {
    let path = memory_path(root);
    let limit = u64::try_from(MAX_MEMORY_BYTES).unwrap_or(u64::MAX);
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > limit) {
        return MemoryGraph::default();
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<MemoryGraph>(&raw).ok())
        .filter(|graph| graph.version == 1)
        .unwrap_or_default()
}

fn slug(value: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 80 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() { fallback.to_owned() } else { trimmed }
}

fn normalize_relative_path(raw: &str) -> Option<String> {
    let cleaned = redact_clip(raw, MAX_ENTITY_TEXT).replace('\\', "/");
    let cleaned = cleaned.trim().trim_start_matches("./").trim_matches('`').to_owned();
    if cleaned.is_empty() || cleaned.len() > MAX_ENTITY_TEXT {
        return None;
    }
    if cleaned.starts_with('/')
        || cleaned.starts_with('~')
        || cleaned.split('/').any(|part| part == "..")
    {
        return None;
    }
    // Credential paths stay out of memory and repo-map usage entirely.
    if crate::labs::sensitive_path(&cleaned).is_some() {
        return None;
    }
    Some(cleaned)
}

fn module_for(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() < 2 || parts[0].is_empty() {
        return None;
    }
    Some(redact_clip(parts[0], 80))
}

fn add_entity(
    entities: &mut BTreeMap<String, MemoryEntity>,
    kind: &str,
    label: &str,
    file: Option<&str>,
    now: &str,
) {
    let clean = redact_clip(label, MAX_ENTITY_TEXT);
    if clean.is_empty() {
        return;
    }
    let id = format!("{kind}:{}", slug(&clean, "entity"));
    if !entities.contains_key(&id) && entities.len() >= MAX_MEMORY_ENTITIES {
        return;
    }
    let entry = entities.entry(id.clone()).or_insert_with(|| MemoryEntity {
        id,
        kind: kind.to_owned(),
        label: clean.clone(),
        files: Vec::new(),
        evidence_count: 0,
        last_seen: now.to_owned(),
    });
    entry.evidence_count = entry.evidence_count.saturating_add(1);
    last_seen_update(entry, now);
    if let Some(file) = file {
        let clean_file = redact_clip(file, MAX_ENTITY_TEXT);
        if !clean_file.is_empty()
            && !entry.files.iter().any(|known| known == &clean_file)
            && entry.files.len() < MAX_ENTITY_FILES
        {
            entry.files.push(clean_file);
        }
    }
}

fn last_seen_update(entry: &mut MemoryEntity, now: &str) {
    entry.last_seen.clear();
    entry.last_seen.push_str(now);
}

fn collect_paths(input: &serde_json::Value, out: &mut Vec<String>) {
    let Some(object) = input.as_object() else {
        return;
    };
    for (key, value) in object {
        if !matches!(key.as_str(), "path" | "file" | "file_path" | "paths") {
            continue;
        }
        match value {
            serde_json::Value::String(path) => {
                if let Some(normalized) = normalize_relative_path(path) {
                    out.push(normalized);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    if let Some(path) = item.as_str()
                        && let Some(normalized) = normalize_relative_path(path)
                    {
                        out.push(normalized);
                    }
                }
            }
            _ => {}
        }
    }
}

fn extract_message_entities(
    kind: &str,
    content: &str,
    entities: &mut BTreeMap<String, MemoryEntity>,
    now: &str,
) {
    let mut added = 0usize;
    for raw in content.lines().take(MAX_MESSAGE_LINES) {
        if added >= 4 {
            break;
        }
        let trimmed = raw.trim();
        // Only inspect a bounded prefix, and skip lines with credentials or key
        // material instead of storing even a redacted version of them.
        let clipped: String = trimmed.chars().take(MAX_ENTITY_TEXT * 2).collect();
        if clipped.chars().count() < 8 {
            continue;
        }
        if tc_config::redact::contains_secret(&clipped) || clipped.contains("PRIVATE KEY-----") {
            continue;
        }
        let line = clipped.as_str();
        let lower = line.to_ascii_lowercase();
        if kind == "question" {
            if line.contains('?') {
                add_entity(entities, "question", line, None, now);
                added += 1;
            }
            continue;
        }
        let is_decision = lower.starts_with("decision")
            || lower.contains("decision:")
            || lower.contains("decided to")
            || lower.contains("we chose")
            || lower.contains("i chose");
        let is_question = lower.contains("open question")
            || lower.contains("unresolved")
            || lower.contains("follow-up")
            || lower.contains("follow up")
            || lower.starts_with("todo");
        if is_decision {
            add_entity(entities, "decision", line, None, now);
            added += 1;
        } else if is_question {
            add_entity(entities, "question", line, None, now);
            added += 1;
        }
    }
}

/// Extracts redacted epistemic entities from a session log into the local graph.
///
/// Malformed log lines are skipped. Returns the number of distinct new or
/// updated entities from this log.
pub fn record_session_memory(root: &Path, events_path: &Path) -> Result<usize, String> {
    let mut file = std::fs::File::open(events_path)
        .map_err(|err| format!("cannot read session log {}: {err}", events_path.display()))?;
    let len = file
        .metadata()
        .map_err(|err| format!("cannot read session log {}: {err}", events_path.display()))?
        .len();
    let truncated = len > MAX_SESSION_LOG_BYTES;
    if truncated {
        file.seek(SeekFrom::Start(len - MAX_SESSION_LOG_BYTES))
            .map_err(|err| format!("cannot read session log {}: {err}", events_path.display()))?;
    }
    let now = now_rfc3339();
    let mut extracted: BTreeMap<String, MemoryEntity> = BTreeMap::new();
    let mut parsed_events = 0usize;

    for (line_index, line) in BufReader::new(file).lines().take(MAX_SESSION_LOG_LINES).enumerate() {
        let line = line
            .map_err(|err| format!("cannot read session log {}: {err}", events_path.display()))?;
        // A tail seek starts in the middle of a line; skip that partial first line.
        if truncated && line_index == 0 {
            continue;
        }
        let Ok(event) = Event::from_jsonl(&line) else {
            continue;
        };
        parsed_events += 1;
        match &event.kind {
            EventKind::UserMessage { content } => {
                extract_message_entities("question", content, &mut extracted, &now);
            }
            EventKind::AssistantMessage { content } => {
                extract_message_entities("decision", content, &mut extracted, &now);
            }
            EventKind::ToolCalled { input, .. } => {
                let mut paths = Vec::new();
                collect_paths(input, &mut paths);
                for path in paths {
                    add_entity(&mut extracted, "file", &path, Some(&path), &now);
                    if let Some(module) = module_for(&path) {
                        add_entity(&mut extracted, "module", &module, Some(&path), &now);
                    }
                }
            }
            EventKind::Checkpointed { path, .. } => {
                if let Some(path) = normalize_relative_path(path) {
                    add_entity(&mut extracted, "file", &path, Some(&path), &now);
                    if let Some(module) = module_for(&path) {
                        add_entity(&mut extracted, "module", &module, Some(&path), &now);
                    }
                }
            }
            _ => {}
        }
    }

    if parsed_events == 0 {
        return Err(format!("{} contains no readable session events", events_path.display()));
    }

    let mut graph = load_memory(root);
    for (id, incoming) in &extracted {
        if let Some(existing) = graph.entities.iter_mut().find(|entity| &entity.id == id) {
            existing.evidence_count =
                existing.evidence_count.saturating_add(incoming.evidence_count);
            last_seen_update(existing, &incoming.last_seen);
            for file in &incoming.files {
                if !existing.files.contains(file) && existing.files.len() < MAX_ENTITY_FILES {
                    existing.files.push(file.clone());
                }
            }
        } else {
            graph.entities.push(incoming.clone());
        }
    }
    graph
        .entities
        .sort_by(|a, b| b.evidence_count.cmp(&a.evidence_count).then_with(|| a.id.cmp(&b.id)));
    graph.entities.truncate(MAX_MEMORY_ENTITIES);
    graph.updated_at = now;
    graph.version = 1;

    let mut encoded = serde_json::to_string_pretty(&graph)
        .map_err(|err| format!("cannot encode memory graph: {err}"))?;
    while encoded.len() > MAX_MEMORY_BYTES && !graph.entities.is_empty() {
        graph.entities.pop();
        encoded = serde_json::to_string_pretty(&graph)
            .map_err(|err| format!("cannot encode memory graph: {err}"))?;
    }
    if encoded.len() > MAX_MEMORY_BYTES {
        return Err("episodic memory graph exceeds its size cap".to_owned());
    }
    atomic_write(&memory_path(root), encoded.as_bytes())?;
    Ok(extracted.len())
}

/// Queries the local episodic memory graph read-only.
#[must_use]
pub fn query_memory(root: &Path, query: &str) -> String {
    let graph = load_memory(root);
    if graph.entities.is_empty() {
        return "Episodic memory graph is empty. Record a session with `truecode labs run episodic-memory add`."
            .to_owned();
    }
    let terms: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|term| !term.is_empty())
        .collect();
    let mut matched: Vec<&MemoryEntity> = graph
        .entities
        .iter()
        .filter(|entity| {
            if terms.is_empty() {
                return true;
            }
            let haystack = format!("{} {} {}", entity.kind, entity.label, entity.files.join(" "))
                .to_ascii_lowercase();
            terms.iter().any(|term| haystack.contains(term))
        })
        .collect();
    matched.sort_by(|a, b| b.evidence_count.cmp(&a.evidence_count).then_with(|| a.id.cmp(&b.id)));
    if matched.is_empty() {
        return format!("No episodic memory entries match `{}`.", redact_clip(query, 120));
    }
    let mut out =
        format!("Episodic memory graph ({} entries; local, redacted):\n", graph.entities.len());
    for entity in matched.into_iter().take(20) {
        let files = if entity.files.is_empty() {
            String::new()
        } else {
            format!(" files: {}", entity.files.join(", "))
        };
        let _ = writeln!(
            out,
            "- [{}] {} ({}x){}",
            entity.kind,
            redact_clip(&entity.label, 200),
            entity.evidence_count,
            files
        );
    }
    out
}

/// Deletes the local episodic memory graph.
pub fn clear_memory(root: &Path) -> Result<(), String> {
    let path = memory_path(root);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("cannot remove {}: {err}", path.display())),
    }
}

/// Compact redacted prompt section with recent files, decisions and open questions.
#[must_use]
pub fn memory_prompt_section(root: &Path) -> String {
    let graph = load_memory(root);
    if graph.entities.is_empty() {
        return String::new();
    }
    let select = |kind: &str, limit: usize| -> Vec<&MemoryEntity> {
        let mut items: Vec<&MemoryEntity> =
            graph.entities.iter().filter(|entity| entity.kind == kind).collect();
        items.sort_by(|a, b| b.evidence_count.cmp(&a.evidence_count).then_with(|| a.id.cmp(&b.id)));
        items.truncate(limit);
        items
    };
    let mut out = format!(
        "Episodic memory graph (Labs, local and redacted; {} entries):\n",
        graph.entities.len()
    );
    let files = select("file", 8);
    if !files.is_empty() {
        out.push_str("Frequently touched files: ");
        let names: Vec<String> =
            files.iter().map(|entity| redact_clip(&entity.label, 100)).collect();
        out.push_str(&names.join(", "));
        out.push('\n');
    }
    let decisions = select("decision", 5);
    if !decisions.is_empty() {
        out.push_str("Decisions:\n");
        for entity in decisions {
            let _ = writeln!(out, "- {}", redact_clip(&entity.label, 180));
        }
    }
    let questions = select("question", 5);
    if !questions.is_empty() {
        out.push_str("Open questions:\n");
        for entity in questions {
            let _ = writeln!(out, "- {}", redact_clip(&entity.label, 180));
        }
    }
    if out.chars().count() <= MAX_MEMORY_PROMPT_CHARS {
        return out;
    }
    let keep = MAX_MEMORY_PROMPT_CHARS.saturating_sub(4);
    let mut clipped: String = out.chars().take(keep).collect();
    clipped.push_str("\n...");
    clipped
}

// --- Progressive repository-map specialisation -----------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FocusEntry {
    hits: u64,
    last_used: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FocusUsage {
    version: u32,
    entries: BTreeMap<String, FocusEntry>,
}

impl Default for FocusUsage {
    fn default() -> Self {
        Self { version: 1, entries: BTreeMap::new() }
    }
}

fn usage_path(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join("cache").join("repo-map-usage.json")
}

fn load_usage(root: &Path) -> FocusUsage {
    let path = usage_path(root);
    let limit = u64::try_from(MAX_USAGE_BYTES).unwrap_or(u64::MAX);
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > limit) {
        return FocusUsage::default();
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<FocusUsage>(&raw).ok())
        .filter(|usage| usage.version == 1)
        .unwrap_or_default()
}

/// Keeps the most useful usage entries and enforces both entry and byte caps.
fn trim_usage(usage: &mut FocusUsage) -> String {
    let by_usefulness = |a: &(String, FocusEntry), b: &(String, FocusEntry)| {
        b.1.hits
            .cmp(&a.1.hits)
            .then_with(|| b.1.last_used.cmp(&a.1.last_used))
            .then_with(|| a.0.cmp(&b.0))
    };
    if usage.entries.len() > MAX_USAGE_ENTRIES {
        let mut ranked: Vec<(String, FocusEntry)> =
            std::mem::take(&mut usage.entries).into_iter().collect();
        ranked.sort_by(by_usefulness);
        ranked.truncate(MAX_USAGE_ENTRIES);
        usage.entries = ranked.into_iter().collect();
    }
    let mut encoded = serde_json::to_string_pretty(usage).unwrap_or_default();
    while encoded.len() > MAX_USAGE_BYTES && !usage.entries.is_empty() {
        let average = (encoded.len() / usage.entries.len()).max(1);
        let drop_count = ((encoded.len() - MAX_USAGE_BYTES).div_ceil(average)).max(1);
        let mut ranked: Vec<(String, FocusEntry)> =
            std::mem::take(&mut usage.entries).into_iter().collect();
        ranked.sort_by(by_usefulness);
        ranked.truncate(ranked.len().saturating_sub(drop_count));
        usage.entries = ranked.into_iter().collect();
        encoded = serde_json::to_string_pretty(usage).unwrap_or_default();
    }
    encoded
}

/// Records that these repository-map paths helped a successful task.
///
/// Sensitive paths, traversal paths and overlong paths are dropped. The store is
/// capped by entry count and bytes; least useful entries are evicted first.
pub fn record_map_use(root: &Path, paths: &[String]) {
    let mut usage = load_usage(root);
    let now = now_rfc3339();
    for raw in paths {
        let Some(path) = normalize_relative_path(raw) else {
            continue;
        };
        let entry = usage
            .entries
            .entry(path)
            .or_insert_with(|| FocusEntry { hits: 0, last_used: now.clone() });
        entry.hits = entry.hits.saturating_add(1);
        entry.last_used.clone_from(&now);
    }
    let encoded = trim_usage(&mut usage);
    if encoded.len() <= MAX_USAGE_BYTES {
        let _ = atomic_write(&usage_path(root), encoded.as_bytes());
    }
}

/// Ranks repository-map files by local usage and query match.
#[must_use]
pub fn rank_repo_map(root: &Path, query: &str, limit: usize) -> String {
    let map = crate::repomap::load_or_build(root, crate::repomap::DEFAULT_MAX_FILES);
    if map.files.is_empty() {
        return "Repository map is empty; nothing to rank.".to_owned();
    }
    let usage = load_usage(root);
    let needle = query.trim().to_ascii_lowercase();
    let limit = limit.clamp(1, 50);
    let mut scored: Vec<(i64, &str, String)> = Vec::new();
    for file in &map.files {
        if crate::labs::sensitive_path(&file.path).is_some() {
            continue;
        }
        let path_lower = file.path.to_ascii_lowercase();
        let symbols: Vec<&str> = file
            .symbols
            .iter()
            .filter(|symbol| {
                needle.is_empty() || symbol.name.to_ascii_lowercase().contains(&needle)
            })
            .map(|symbol| symbol.name.as_str())
            .collect();
        let path_matches = needle.is_empty() || path_lower.contains(&needle);
        if !path_matches && symbols.is_empty() {
            continue;
        }
        let hits = usage.entries.get(&file.path).map_or(0, |entry| entry.hits);
        let mut score = i64::try_from(hits.min(100)).unwrap_or(100) * 10;
        if !needle.is_empty() && path_matches {
            score += 5;
        }
        if !symbols.is_empty() && !needle.is_empty() {
            score += 3;
        }
        let symbol_text =
            if symbols.is_empty() { String::new() } else { format!(" - {}", symbols.join(", ")) };
        scored.push((score, file.path.as_str(), symbol_text));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    if scored.is_empty() {
        return format!("No repository-map entries match `{}`.", redact_clip(query, 120));
    }
    let mut out = String::from("Repository map focus (Labs; local ranking):\n");
    for (score, path, symbols) in scored.into_iter().take(limit) {
        let _ = writeln!(out, "- {path} (score {score}){symbols}");
    }
    out
}

/// Capped, redacted repository-map section injected into the system prompt.
#[must_use]
pub fn repo_map_prompt_section(root: &Path) -> String {
    let ranked = rank_repo_map(root, "", 40);
    crate::labs::redacted_preview(&ranked, REPO_MAP_PROMPT_MAX_CHARS)
}

/// Report with map coverage, tracked usefulness and ranked entries.
#[must_use]
pub fn repo_map_focus_report(root: &Path, query: &str) -> String {
    let map = crate::repomap::load_or_build(root, crate::repomap::DEFAULT_MAX_FILES);
    let usage = load_usage(root);
    let mut out = format!(
        "Progressive repo-map focus (Labs, read-only, local)\nFiles in map: {}\nSymbols: {}\nTracked useful paths: {}\n\n",
        map.files.len(),
        map.symbol_count(),
        usage.entries.len()
    );
    out.push_str(&rank_repo_map(root, query, 12));
    out.push_str(
        "\nRanking is local only. Expand on demand by passing a narrower query; paths that do not match are pruned from this view, not from the project.\n",
    );
    out
}

// --- Context compression checkpoints ---------------------------------------

fn clean_list(items: &[String], limit: usize, char_limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if out.len() >= limit {
            break;
        }
        let cleaned: String = redact_clip(&item.replace(['\r', '\n'], " "), char_limit);
        if !cleaned.is_empty() {
            out.push(cleaned);
        }
    }
    out
}

fn push_items(out: &mut String, items: &[String]) {
    if items.is_empty() {
        out.push_str("- (none)\n");
        return;
    }
    for item in items {
        let _ = writeln!(out, "- {item}");
    }
}

/// Renders a structured context checkpoint, with a diff against the previous one.
///
/// Checks are marked verified only when they were passed in as observed with
/// exit code 0; all other observed checks are marked failed/unverified.
#[must_use]
pub fn build_context_checkpoint(
    goal: &str,
    constraints: &[String],
    changed_files: &[String],
    open_threads: &[String],
    observed_checks: &[(String, i32)],
    previous: Option<&str>,
) -> String {
    let goal = redact_clip(goal, 2_000);
    let constraints = clean_list(constraints, 50, 300);
    let files = clean_list(changed_files, 100, 240);
    let threads = clean_list(open_threads, 50, 300);
    let mut checks = Vec::new();
    for (command, exit_code) in observed_checks.iter().take(50) {
        let command = redact_clip(&command.replace(['\r', '\n'], " "), 240);
        if command.is_empty() {
            continue;
        }
        let status = if *exit_code == 0 { "VERIFIED" } else { "FAILED (not verified)" };
        checks.push(format!("{status} `{command}` (exit {exit_code})"));
    }

    let mut body = String::from("# Context checkpoint\n\n## Goal\n");
    if goal.is_empty() {
        body.push_str("- (not stated)\n");
    } else {
        body.push_str(&goal);
        body.push('\n');
    }
    body.push_str("\n## Constraints\n");
    push_items(&mut body, &constraints);
    body.push_str("\n## Changed files\n");
    let files: Vec<String> = files.iter().map(|file| format!("`{file}`")).collect();
    push_items(&mut body, &files);
    body.push_str("\n## Open threads\n");
    push_items(&mut body, &threads);
    body.push_str("\n## Verified checks\n");
    push_items(&mut body, &checks);
    body.push_str("\n## Diff against previous checkpoint\n");
    body.push_str(&checkpoint_diff(previous.unwrap_or(""), &body));
    body.push('\n');
    body
}

/// Line diff between two checkpoints, bounded for prompt use.
#[must_use]
pub fn checkpoint_diff(previous: &str, current: &str) -> String {
    if previous.trim().is_empty() {
        return "No previous checkpoint.".to_owned();
    }
    let diff = TextDiff::from_lines(previous, current);
    let mut out = String::new();
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut shown = 0usize;
    for change in diff.iter_all_changes() {
        let sign = match change.tag() {
            ChangeTag::Delete => {
                removed += 1;
                '-'
            }
            ChangeTag::Insert => {
                added += 1;
                '+'
            }
            ChangeTag::Equal => continue,
        };
        if shown < MAX_DIFF_LINES {
            let line = change.value().trim_end_matches(['\r', '\n']);
            let _ = writeln!(out, "{sign}{}", redact_clip(line, 400));
            shown += 1;
        }
    }
    if added == 0 && removed == 0 {
        return "No changes between checkpoints.".to_owned();
    }
    let mut summary = format!("+{added} / -{removed} lines\n");
    summary.push_str(&out);
    if added + removed > shown {
        summary.push_str("... (diff truncated)\n");
    }
    summary
}

/// Saves a checkpoint under `.truecode/checkpoints/context.md`.
pub fn save_context_checkpoint(root: &Path, markdown: &str) -> Result<PathBuf, String> {
    let path = root.join(crate::PROJECT_DIR).join("checkpoints").join("context.md");
    let redacted = tc_config::redact::redact_with_marker(markdown);
    let mut clipped: String = redacted.chars().take(MAX_CHECKPOINT_CHARS).collect();
    if redacted.chars().count() > MAX_CHECKPOINT_CHARS {
        clipped.push_str("\n... (checkpoint truncated)\n");
    }
    atomic_write(&path, clipped.as_bytes())?;
    Ok(path)
}

/// Reads the latest saved checkpoint, if one exists.
#[must_use]
pub fn latest_context_checkpoint(root: &Path) -> Option<String> {
    let path = root.join(crate::PROJECT_DIR).join("checkpoints").join("context.md");
    let raw = std::fs::read_to_string(path).ok()?;
    if raw.trim().is_empty() {
        return None;
    }
    Some(raw)
}

// --- Multi-agent negotiation round records ---------------------------------

/// Hard bounds for one negotiation round.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NegotiationLimits {
    /// Maximum debate rounds.
    pub max_rounds: usize,
    /// Maximum messages across all rounds.
    pub max_messages: usize,
    /// Maximum model cost in USD for the negotiation.
    pub max_cost_usd: f64,
}

impl Default for NegotiationLimits {
    fn default() -> Self {
        Self { max_rounds: 2, max_messages: 4, max_cost_usd: 0.5 }
    }
}

fn clamp_limits(limits: &NegotiationLimits) -> (usize, usize, f64) {
    let max_messages = limits.max_messages.clamp(2, 24);
    let max_rounds = limits.max_rounds.clamp(1, MAX_NEGOTIATION_ROUNDS).min(max_messages / 2);
    let max_cost = if limits.max_cost_usd.is_finite() && limits.max_cost_usd > 0.0 {
        limits.max_cost_usd.min(5.0)
    } else {
        0.25
    };
    (max_rounds.max(1), max_messages, max_cost)
}

/// Renders a deterministic bounded debate plan for builder and reviewer.
#[must_use]
pub fn plan_negotiation(topic: &str, limits: &NegotiationLimits) -> String {
    let topic = redact_clip(topic, 500);
    let (rounds, messages, cost) = clamp_limits(limits);
    let mut out = format!(
        "Multi-agent negotiation plan (Labs, bounded)\nTopic: {}\nLimits: {rounds} round(s), {messages} message(s), max ${cost:.2}\nParticipants: builder (proposal + evidence), reviewer (critique + risks)\n\n",
        if topic.is_empty() { "(not stated)" } else { &topic }
    );
    let mut used_messages = 0usize;
    for round in 1..=rounds {
        if used_messages + 2 > messages {
            break;
        }
        used_messages += 2;
        let _ = writeln!(
            out,
            "Round {round}/{rounds}:\n  - builder: propose the smallest correct change and cite concrete evidence.\n  - reviewer: list risks, missing checks and counter-evidence; do not approve without evidence."
        );
    }
    out.push_str(
        "\nStop conditions: stop when both sides agree on a decision or when the round, message or cost limit is reached. The orchestrator records the decision only with non-empty cited evidence. Negotiation never grants new permissions; every effectful step is still approved.\n",
    );
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NegotiationRecord {
    version: u32,
    topic: String,
    decision: String,
    evidence: Vec<String>,
    transcript: Vec<NegotiationMessage>,
    recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NegotiationMessage {
    role: String,
    message: String,
}

/// Validates and stores one bounded negotiation record.
///
/// `rounds` holds transcript messages (`(role, message)` pairs); each round is
/// at most two messages and at most six rounds are accepted. An empty evidence
/// list is rejected: a decision without cited evidence is not recorded.
pub fn record_negotiation(
    root: &Path,
    topic: &str,
    rounds: &[(String, String)],
    decision: &str,
    evidence: &[String],
) -> Result<String, String> {
    let topic_clean = redact_clip(topic, 500);
    if topic_clean.is_empty() {
        return Err("negotiation topic must not be empty".to_owned());
    }
    if rounds.is_empty() {
        return Err("negotiation needs at least one transcript message".to_owned());
    }
    if rounds.len() > MAX_NEGOTIATION_MESSAGES {
        return Err(format!(
            "negotiation has {} messages; the hard cap is {MAX_NEGOTIATION_MESSAGES} ({MAX_NEGOTIATION_ROUNDS} rounds)",
            rounds.len()
        ));
    }
    let decision_clean = redact_clip(decision, MAX_NEGOTIATION_MESSAGE_CHARS);
    if decision_clean.is_empty() {
        return Err("negotiation decision must not be empty".to_owned());
    }
    let evidence_clean: Vec<String> = clean_list(evidence, MAX_EVIDENCE_ITEMS, MAX_EVIDENCE_CHARS);
    if evidence_clean.is_empty() {
        return Err(
            "negotiation record needs at least one non-empty evidence item before a decision can be recorded"
                .to_owned(),
        );
    }
    let mut transcript = Vec::with_capacity(rounds.len());
    for (role, message) in rounds {
        let role_clean = redact_clip(role, 40);
        let message_clean = redact_clip(message, MAX_NEGOTIATION_MESSAGE_CHARS);
        if role_clean.is_empty() || message_clean.is_empty() {
            return Err("negotiation messages need a role and non-empty text".to_owned());
        }
        transcript.push(NegotiationMessage { role: role_clean, message: message_clean });
    }

    let now = now_rfc3339();
    let record = NegotiationRecord {
        version: 1,
        topic: topic_clean.clone(),
        decision: decision_clean.clone(),
        evidence: evidence_clean.clone(),
        transcript,
        recorded_at: now.clone(),
    };
    let mut markdown = format!(
        "# Negotiation record (Labs)\n\n- Topic: {topic_clean}\n- Recorded: {now}\n- Limits: {MAX_NEGOTIATION_ROUNDS} rounds, {MAX_NEGOTIATION_MESSAGES} messages\n\n## Transcript\n\n"
    );
    for (index, entry) in record.transcript.iter().enumerate() {
        let _ = writeln!(markdown, "{}. **{}**: {}", index + 1, entry.role, entry.message);
    }
    let _ = write!(markdown, "\n## Decision\n\n{decision_clean}\n\n## Evidence\n\n");
    for item in &evidence_clean {
        let _ = writeln!(markdown, "- {item}");
    }
    markdown.push_str("\nDecisions cite evidence only; negotiation never grants permissions.\n");

    let dir = root.join(crate::PROJECT_DIR).join("negotiations");
    let file = format!(
        "{}-{}-{}.md",
        chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ"),
        std::process::id(),
        NEGOTIATION_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let path = dir.join(file);
    atomic_write(&path, markdown.as_bytes())?;
    let json_path = path.with_extension("json");
    let encoded = serde_json::to_string_pretty(&record)
        .map_err(|err| format!("cannot encode negotiation record: {err}"))?;
    atomic_write(&json_path, encoded.as_bytes())?;
    Ok(markdown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use tc_core::{Event, EventKind, SessionId};

    fn write_event(file: &mut std::fs::File, session: SessionId, seq: u64, kind: EventKind) {
        let event = Event::now(session, seq, kind);
        let line = serde_json::to_string(&event).expect("event json");
        writeln!(file, "{line}").expect("write event");
    }

    #[test]
    fn episodic_memory_extracts_redacts_and_queries_entities() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log_dir = dir.path().join(".truecode/sessions/s1");
        std::fs::create_dir_all(&log_dir).expect("log dir");
        let log_path = log_dir.join("events.jsonl");
        let mut file = std::fs::File::create(&log_path).expect("log file");
        let session = SessionId::new();
        let secret = format!("sk-{}", "A1b2C3d4E5f6G7h8I9j0");
        write_event(
            &mut file,
            session,
            0,
            EventKind::UserMessage {
                content: format!("Why is the auth token {secret} still open?\nLine two"),
            },
        );
        write_event(
            &mut file,
            session,
            1,
            EventKind::AssistantMessage {
                content: "Decision: use short-lived sessions for auth.\nOpen question: migrate legacy keys"
                    .to_owned(),
            },
        );
        write_event(
            &mut file,
            session,
            2,
            EventKind::ToolCalled {
                call_id: "c1".to_owned(),
                tool: "read_file".to_owned(),
                input: serde_json::json!({"path": "src/auth/session.rs"}),
            },
        );
        write_event(
            &mut file,
            session,
            3,
            EventKind::Checkpointed {
                path: "src/auth/session.rs".to_owned(),
                backup: Some("backup".to_owned()),
                tool: "write_file".to_owned(),
            },
        );
        drop(file);

        let count = record_session_memory(dir.path(), &log_path).expect("record");
        assert!(count >= 4, "count: {count}");
        let raw = std::fs::read_to_string(memory_path(dir.path())).expect("graph");
        assert!(!raw.contains(&secret), "secret must never reach storage");
        assert!(
            !raw.contains("still open"),
            "a line with a credential must be skipped, not summarised: {raw}"
        );
        let report = query_memory(dir.path(), "auth");
        assert!(report.contains("src/auth/session.rs"), "report: {report}");
        assert!(report.contains("question") || report.contains("decision"));
        assert!(!report.contains(&secret));
        let prompt = memory_prompt_section(dir.path());
        assert!(prompt.contains("Episodic memory graph"), "prompt: {prompt}");
        assert!(prompt.contains("auth"));
        clear_memory(dir.path()).expect("clear");
        assert!(!memory_path(dir.path()).exists());
        assert!(query_memory(dir.path(), "").contains("empty"));
    }

    #[test]
    fn episodic_memory_handles_missing_malformed_and_bounded_graphs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing.jsonl");
        assert!(record_session_memory(dir.path(), &missing).is_err());

        let malformed = dir.path().join("bad.jsonl");
        std::fs::write(&malformed, "not json\n{ also bad\n").expect("write");
        assert!(record_session_memory(dir.path(), &malformed).is_err());

        let log_path = dir.path().join("events.jsonl");
        std::fs::write(&log_path, "{\"bad\":true}\n").expect("write");
        assert!(record_session_memory(dir.path(), &log_path).is_err());

        let mut file = std::fs::File::create(&log_path).expect("file");
        let session = SessionId::new();
        for index in 0..80_u64 {
            write_event(
                &mut file,
                session,
                index,
                EventKind::ToolCalled {
                    call_id: format!("c{index}"),
                    tool: "read_file".to_owned(),
                    input: serde_json::json!({"path": "../outside/secret.txt"}),
                },
            );
        }
        drop(file);
        record_session_memory(dir.path(), &log_path).expect("skips unsafe path");
        let graph = load_memory(dir.path());
        assert!(graph.entities.len() <= MAX_MEMORY_ENTITIES);
        assert!(graph.entities.iter().all(|entity| !entity.label.contains("outside")));
    }

    #[test]
    fn repo_map_usage_ranks_and_reports_deterministically() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        std::fs::write(
            dir.path().join("src/auth.rs"),
            "pub fn login() {}\npub struct Session {}\n",
        )
        .expect("write auth");
        std::fs::write(dir.path().join("src/ui.rs"), "pub fn draw() {}\n").expect("write ui");
        record_map_use(dir.path(), &["src/auth.rs".to_owned()]);
        record_map_use(dir.path(), &["src/auth.rs".to_owned(), "../bad".to_owned()]);
        let report = rank_repo_map(dir.path(), "", 10);
        assert!(report.contains("src/auth.rs"), "report: {report}");
        assert!(report.contains("score 20"), "usage rank expected: {report}");
        let focus = rank_repo_map(dir.path(), "login", 10);
        assert!(focus.contains("src/auth.rs"));
        assert!(!focus.contains("src/ui.rs"));
        let summary = repo_map_focus_report(dir.path(), "auth");
        assert!(summary.contains("Tracked useful paths: 1"), "summary: {summary}");
        assert!(summary.contains("local"));
        let usage = std::fs::read_to_string(usage_path(dir.path())).expect("usage");
        assert!(!usage.contains("bad"));
    }

    #[test]
    fn checkpoints_require_observed_checks_and_show_previous_diff() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = build_context_checkpoint(
            "Ship wave 2",
            &["No new permissions".to_owned()],
            &["src/lib.rs".to_owned()],
            &["Review open PR".to_owned()],
            &[("cargo test".to_owned(), 0), ("cargo clippy".to_owned(), 1)],
            None,
        );
        assert!(first.contains("## Goal"));
        assert!(first.contains("## Constraints"));
        assert!(first.contains("## Changed files"));
        assert!(first.contains("## Open threads"));
        assert!(first.contains("## Verified checks"));
        assert!(first.contains("VERIFIED `cargo test` (exit 0)"));
        assert!(first.contains("FAILED (not verified) `cargo clippy` (exit 1)"));
        assert!(first.contains("No previous checkpoint."));
        let path = save_context_checkpoint(dir.path(), &first).expect("save");
        assert!(path.ends_with("context.md"));
        assert!(latest_context_checkpoint(dir.path()).is_some());

        let second = build_context_checkpoint(
            "Ship wave 2",
            &["No new permissions".to_owned()],
            &["src/lib.rs".to_owned(), "src/new.rs".to_owned()],
            &[],
            &[("cargo test".to_owned(), 0)],
            Some(&first),
        );
        assert!(second.contains("Diff against previous checkpoint"));
        assert!(second.contains(" / -"), "diff: {second}");
        assert!(second.contains("src/new.rs"));
        let diff = checkpoint_diff("a\nb\n", "a\nc\n");
        assert!(diff.contains("-b"));
        assert!(diff.contains("+c"));
        assert_eq!(checkpoint_diff("same\n", "same\n"), "No changes between checkpoints.");
    }

    #[test]
    fn negotiation_plan_is_clamped_and_records_require_evidence() {
        let plan = plan_negotiation(
            "choose cache layer",
            &NegotiationLimits { max_rounds: 99, max_messages: 0, max_cost_usd: f64::NAN },
        );
        assert!(plan.contains("1 round(s)"), "plan: {plan}");
        assert!(plan.contains("Round 1/1"));
        assert!(plan.contains("$0.25"));
        let plan = plan_negotiation(
            "choose cache layer",
            &NegotiationLimits { max_rounds: 0, max_messages: 100, max_cost_usd: 99.0 },
        );
        assert!(plan.contains("$5.00"));
        assert!(plan.contains("1 round(s)"));

        let dir = tempfile::tempdir().expect("tempdir");
        let rounds = vec![
            ("builder".to_owned(), "Use JSON file with lock".to_owned()),
            ("reviewer".to_owned(), "Need crash-safety evidence".to_owned()),
        ];
        let err = record_negotiation(dir.path(), "cache", &rounds, "Use JSON", &[])
            .expect_err("evidence is required");
        assert!(err.contains("evidence"), "unexpected: {err}");
        let too_many: Vec<(String, String)> = (0..=MAX_NEGOTIATION_MESSAGES)
            .map(|index| ("builder".to_owned(), format!("message {index}")))
            .collect();
        assert!(record_negotiation(dir.path(), "x", &too_many, "d", &["e".to_owned()]).is_err());
        assert!(record_negotiation(dir.path(), "x", &[], "d", &["e".to_owned()]).is_err());

        let markdown = record_negotiation(
            dir.path(),
            "cache",
            &rounds,
            "Use JSON",
            &["benchmark: 2ms p99".to_owned()],
        )
        .expect("record");
        assert!(markdown.contains("Use JSON"));
        assert!(markdown.contains("benchmark: 2ms p99"));
        let dir_path = dir.path().join(".truecode/negotiations");
        let files: Vec<_> = std::fs::read_dir(dir_path)
            .expect("negotiation dir")
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(files.len(), 2, "markdown + json expected: {files:?}");
        assert!(files.iter().any(|path| path.extension().is_some_and(|ext| ext == "json")));
    }

    #[test]
    fn long_sessions_keep_graph_usage_and_prompt_sections_bounded() {
        let dir = tempfile::tempdir().expect("tempdir");
        for path in ["src/a.rs", "src/b.rs", ".env", "secrets/key.pem"] {
            let full = dir.path().join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).expect("dir");
            }
            std::fs::write(&full, "pub fn demo() {}\n").expect("write");
        }
        let secret = format!("sk-{}", "Q1w2E3r4T5y6U7i8O9p0");
        for session in 0..80_u64 {
            let log_dir = dir.path().join(format!(".truecode/sessions/s{session}"));
            std::fs::create_dir_all(&log_dir).expect("log dir");
            let log_path = log_dir.join("events.jsonl");
            let mut file = std::fs::File::create(&log_path).expect("log");
            let id = SessionId::new();
            for index in 0..12_u64 {
                write_event(
                    &mut file,
                    id,
                    index * 3,
                    EventKind::AssistantMessage {
                        content: format!(
                            "Decision: session {session} choose module m{index} for task\nOpen question: follow up on session {session} item {index}"
                        ),
                    },
                );
                write_event(
                    &mut file,
                    id,
                    index * 3 + 1,
                    EventKind::ToolCalled {
                        call_id: format!("c{index}"),
                        tool: "read_file".to_owned(),
                        input: serde_json::json!({"path": format!("src/m{}/file{index}.rs", session % 7)}),
                    },
                );
                write_event(
                    &mut file,
                    id,
                    index * 3 + 2,
                    EventKind::UserMessage {
                        content: format!(
                            "api_key = \"{secret}\" why is session {session} item {index} broken?\nread .env and secrets/key.pem"
                        ),
                    },
                );
            }
            drop(file);
            record_session_memory(dir.path(), &log_path).expect("record");
        }
        let graph = load_memory(dir.path());
        assert!(graph.entities.len() <= MAX_MEMORY_ENTITIES, "entities: {}", graph.entities.len());
        let raw = std::fs::read_to_string(memory_path(dir.path())).expect("graph");
        assert!(raw.len() <= MAX_MEMORY_BYTES, "graph bytes: {}", raw.len());
        assert!(!raw.contains(&secret));
        assert!(!raw.contains(".env"), "sensitive path leaked into memory");
        assert!(!raw.contains("secrets/key.pem"));
        let prompt = memory_prompt_section(dir.path());
        assert!(
            prompt.chars().count() <= MAX_MEMORY_PROMPT_CHARS,
            "prompt chars: {}",
            prompt.chars().count()
        );
        assert!(!prompt.contains(&secret));

        let filler = "x".repeat(60);
        let mut paths: Vec<String> = (0..3_000)
            .map(|i| format!("src/module-{i:04}-{filler}/nested-{filler}/file-{i}.rs"))
            .collect();
        paths.push(".env".to_owned());
        paths.push("secrets/key.pem".to_owned());
        paths.push(".ssh/id_rsa".to_owned());
        record_map_use(dir.path(), &paths);
        let usage = load_usage(dir.path());
        assert!(usage.entries.len() <= MAX_USAGE_ENTRIES);
        let raw_usage = std::fs::read_to_string(usage_path(dir.path())).expect("usage");
        assert!(raw_usage.len() <= MAX_USAGE_BYTES, "usage bytes: {}", raw_usage.len());
        for banned in [".env", "secrets/key.pem", "id_rsa"] {
            assert!(!raw_usage.contains(banned), "sensitive path leaked: {banned}");
        }
        let map_prompt = repo_map_prompt_section(dir.path());
        assert!(
            map_prompt.chars().count() <= REPO_MAP_PROMPT_MAX_CHARS,
            "map prompt chars: {}",
            map_prompt.chars().count()
        );
        assert!(!map_prompt.contains(".env"));
        assert!(!map_prompt.contains("secrets/key.pem"));
    }

    #[test]
    fn negotiation_redacts_secrets_in_stored_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret = format!("sk-{}", "Z9y8X7w6V5u4T3s2R1q0");
        let rounds = vec![("builder".to_owned(), format!("token is {secret}"))];
        let markdown = record_negotiation(
            dir.path(),
            "security",
            &rounds,
            "rotate key",
            &[format!("found {secret}")],
        )
        .expect("record");
        assert!(!markdown.contains(&secret));
        let dir_path = dir.path().join(".truecode/negotiations");
        for entry in std::fs::read_dir(dir_path).expect("dir").flatten() {
            let raw = std::fs::read_to_string(entry.path()).expect("read");
            assert!(!raw.contains(&secret), "secret stored in {}", entry.path().display());
        }
    }
}
