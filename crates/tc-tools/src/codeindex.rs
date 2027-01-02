//! Deterministic code-intelligence index without AI.
//!
//! One local index built from files on disk: symbols, a heuristic call graph,
//! test mapping and git ownership. It needs no model, no network and no
//! external tools beyond `git` for ownership (missing git simply leaves that
//! section empty).
//!
//! Limits are stated plainly: symbols come from the same line-based heuristic
//! as the repository map, the call graph matches symbol names inside symbol
//! bodies, test mapping uses naming conventions plus symbol references, and
//! ownership counts authors in the newest commits. It is a navigation and
//! review aid, not a compiler-grade index.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::repomap;

/// Index schema version.
pub const VERSION: u32 = 1;
/// Maximum source files included.
const MAX_FILES: usize = 400;
/// Maximum bytes read from one file.
const MAX_FILE_BYTES: u64 = 400_000;
/// Maximum call edges kept.
const MAX_EDGES: usize = 4_000;
/// Maximum git commits inspected for ownership.
const MAX_COMMITS: usize = 250;

/// One indexed symbol with its file and line range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedSymbol {
    /// Relative file path.
    pub file: String,
    /// Symbol name.
    pub name: String,
    /// Kind keyword, e.g. `fn` or `class`.
    pub kind: String,
    /// 1-based start line.
    pub line: usize,
    /// 1-based last line of the enclosing block approximation.
    pub end_line: usize,
}

/// One indexed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedFile {
    /// Relative path with forward slashes.
    pub path: String,
    /// Language id.
    pub language: String,
    /// Line count.
    pub lines: usize,
    /// Whether the file contains test markers.
    pub is_test: bool,
}

/// One heuristic call edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallEdge {
    /// File containing the caller.
    pub from_file: String,
    /// Calling symbol name.
    pub from_symbol: String,
    /// Called symbol name.
    pub to_symbol: String,
    /// Line of the reference.
    pub line: usize,
}

/// One file owner from git history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOwner {
    /// Author name from git.
    pub name: String,
    /// Commits in the inspected window.
    pub commits: usize,
}

/// Ownership summary for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOwnership {
    /// Relative path.
    pub path: String,
    /// Last change date, `YYYY-MM-DD`, when known.
    pub last_changed: String,
    /// Top authors by commit count.
    pub owners: Vec<FileOwner>,
}

/// Summary counts for quick output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSummary {
    /// Files indexed.
    pub files: usize,
    /// Symbols found.
    pub symbols: usize,
    /// Heuristic call edges.
    pub call_edges: usize,
    /// Source files with a test mapping.
    pub mapped_sources: usize,
    /// Files with git ownership.
    pub owned_files: usize,
    /// Whether git ownership was available.
    pub ownership_available: bool,
}

/// The complete deterministic code index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeIndex {
    /// Schema version.
    pub version: u32,
    /// Generation time, RFC 3339.
    pub generated_at: String,
    /// Files.
    pub files: Vec<IndexedFile>,
    /// Symbols.
    pub symbols: Vec<IndexedSymbol>,
    /// Heuristic call edges.
    pub call_edges: Vec<CallEdge>,
    /// Source path to related test paths.
    pub test_map: BTreeMap<String, Vec<String>>,
    /// Git ownership per file.
    pub ownership: Vec<FileOwnership>,
}

/// Cache file path for `root`.
#[must_use]
pub fn cache_path(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join("cache").join("code-index.json")
}

fn read_clipped(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn is_test_content(text: &str) -> bool {
    text.contains("#[cfg(test)]")
        || text.contains("#[test]")
        || text.contains("def test_")
        || text.contains("func Test")
        || text.contains("describe(")
        || text.contains("it(")
}

fn has_test_path(path: &str) -> bool {
    path.split('/').any(|part| {
        let lower = part.to_ascii_lowercase();
        lower == "test"
            || lower == "tests"
            || lower == "spec"
            || lower == "__tests__"
            || lower.contains(".test.")
            || lower.contains(".spec.")
            || lower.ends_with("_test.rs")
            || lower.ends_with("_test.go")
            || lower.ends_with("_test.py")
            || lower.starts_with("test_")
    })
}

fn contains_identifier(haystack: &str, needle: &str) -> bool {
    if needle.len() < 4 {
        return false;
    }
    let mut start = 0;
    while let Some(found) = haystack[start..].find(needle) {
        let index = start + found;
        let before = haystack[..index].chars().next_back();
        let after = haystack[index + needle.len()..].chars().next();
        let boundary =
            |ch: Option<char>| ch.is_none_or(|value| !(value.is_alphanumeric() || value == '_'));
        if boundary(before) && boundary(after) {
            return true;
        }
        start = index + needle.len();
    }
    false
}

/// Whether a symbol kind belongs to the file's language.
///
/// The repository map runs one pattern list over every file, so a Rust
/// `let normalized = …` line also matches the JavaScript `let` pattern. The
/// index keeps only kinds that fit the file's language; otherwise local
/// bindings would cut a function body short and hide its real calls.
fn symbol_kind_fits(language: &str, kind: &str) -> bool {
    match language {
        "rust" => matches!(
            kind,
            "fn" | "struct" | "enum" | "trait" | "impl" | "type" | "mod" | "const" | "static"
        ),
        "javascript" | "typescript" => matches!(
            kind,
            "function" | "class" | "interface" | "type" | "enum" | "const" | "let" | "var"
        ),
        "python" => matches!(kind, "def" | "class"),
        "go" => matches!(kind, "func" | "type"),
        _ => true,
    }
}

fn stem(path: &str) -> String {
    Path::new(path).file_stem().and_then(|value| value.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn test_naming_matches(source: &str, test: &str) -> bool {
    let source_stem = stem(source);
    let test_stem = stem(test);
    if source_stem.is_empty() || test_stem.is_empty() {
        return false;
    }
    if test_stem == source_stem {
        return true;
    }
    let stripped = test_stem
        .strip_prefix("test_")
        .or_else(|| test_stem.strip_prefix("test-"))
        .unwrap_or(&test_stem);
    if stripped == source_stem {
        return true;
    }
    test_stem == format!("{source_stem}_test")
        || test_stem == format!("{source_stem}_tests")
        || test_stem == format!("{source_stem}.test")
        || test_stem == format!("{source_stem}.spec")
        || test_stem.starts_with(&format!("{source_stem}_"))
}

fn git_ownership(root: &Path, files: &[String]) -> Vec<FileOwnership> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "log",
            "--no-merges",
            "-n",
            &MAX_COMMITS.to_string(),
            "--date=short",
            "--format=@@@%an|%ad",
            "--name-only",
        ])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let known: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let mut authors: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut last_date: BTreeMap<String, String> = BTreeMap::new();
    let mut current: Option<(String, String)> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(header) = line.strip_prefix("@@@") {
            let (name, date) = header.split_once('|').unwrap_or((header, ""));
            current = Some((name.to_owned(), date.to_owned()));
            continue;
        }
        let Some((name, date)) = &current else {
            continue;
        };
        if line.is_empty() || !known.contains(line) {
            continue;
        }
        *authors.entry(line.to_owned()).or_default().entry(name.clone()).or_insert(0) += 1;
        last_date.entry(line.to_owned()).or_insert_with(|| date.clone());
    }
    let mut ownership = Vec::new();
    for (path, counts) in authors {
        let mut owners: Vec<FileOwner> =
            counts.into_iter().map(|(name, commits)| FileOwner { name, commits }).collect();
        owners.sort_by(|a, b| b.commits.cmp(&a.commits).then_with(|| a.name.cmp(&b.name)));
        owners.truncate(3);
        ownership.push(FileOwnership {
            path: path.clone(),
            last_changed: last_date.get(&path).cloned().unwrap_or_default(),
            owners,
        });
    }
    ownership
}

/// Builds the index from disk.
///
/// Never fails: unreadable files and missing git are skipped.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn build(root: &Path) -> CodeIndex {
    let map = repomap::load_or_build(root, MAX_FILES);
    let mut files = Vec::new();
    let mut symbols = Vec::new();
    let mut contents: BTreeMap<String, String> = BTreeMap::new();
    let mut is_test: BTreeMap<String, bool> = BTreeMap::new();

    for entry in &map.files {
        if crate::labs::sensitive_path(&entry.path).is_some() {
            continue;
        }
        let Some(text) = read_clipped(&root.join(&entry.path)) else {
            continue;
        };
        let has_tests = has_test_path(&entry.path) || is_test_content(&text);
        is_test.insert(entry.path.clone(), has_tests);
        files.push(IndexedFile {
            path: entry.path.clone(),
            language: entry.language.clone(),
            lines: entry.lines,
            is_test: has_tests,
        });
        let file_symbols: Vec<&repomap::Symbol> = entry
            .symbols
            .iter()
            .filter(|symbol| symbol_kind_fits(&entry.language, &symbol.kind))
            .collect();
        let next_lines: Vec<usize> = file_symbols
            .iter()
            .skip(1)
            .map(|symbol| symbol.line)
            .chain(std::iter::once(entry.lines + 1))
            .collect();
        for (index, symbol) in file_symbols.iter().enumerate() {
            let end_line = next_lines
                .get(index)
                .map_or(entry.lines, |next| next.saturating_sub(1).max(symbol.line));
            symbols.push(IndexedSymbol {
                file: entry.path.clone(),
                name: symbol.name.clone(),
                kind: symbol.kind.clone(),
                line: symbol.line,
                end_line,
            });
        }
        contents.insert(entry.path.clone(), text);
    }

    // Call graph: match other known symbol names inside each symbol's body.
    let mut calls_by_name: BTreeSet<String> = BTreeSet::new();
    for symbol in &symbols {
        if symbol.name.len() >= 3 {
            calls_by_name.insert(symbol.name.clone());
        }
    }
    let mut call_edges: Vec<CallEdge> = Vec::new();
    for symbol in &symbols {
        if call_edges.len() >= MAX_EDGES {
            break;
        }
        let Some(text) = contents.get(&symbol.file) else {
            continue;
        };
        let lines: Vec<&str> = text.lines().collect();
        let start = symbol.line.saturating_sub(1);
        let end = symbol.end_line.min(lines.len());
        let mut per_symbol = 0usize;
        for line in lines.iter().take(end).skip(start) {
            for target in &calls_by_name {
                if target == &symbol.name || per_symbol >= 24 || call_edges.len() >= MAX_EDGES {
                    continue;
                }
                // Self-recursion is excluded above. Same-file callers (for
                // example a helper in the same module) are kept.
                let pattern = line.contains(&format!("{target}("))
                    || line.contains(&format!("{target}::"))
                    || line.contains(&format!(".{target}("));
                if pattern {
                    call_edges.push(CallEdge {
                        from_file: symbol.file.clone(),
                        from_symbol: symbol.name.clone(),
                        to_symbol: target.clone(),
                        line: symbol.line,
                    });
                    per_symbol += 1;
                }
            }
            if per_symbol >= 24 {
                break;
            }
        }
    }
    call_edges.sort_by(|a, b| {
        a.from_file
            .cmp(&b.from_file)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.to_symbol.cmp(&b.to_symbol))
    });
    call_edges.dedup_by(|a, b| {
        a.from_file == b.from_file
            && a.from_symbol == b.from_symbol
            && a.line == b.line
            && a.to_symbol == b.to_symbol
    });

    // Test mapping: inline tests, naming conventions and symbol references.
    let test_files: Vec<&IndexedFile> = files.iter().filter(|file| file.is_test).collect();
    let mut test_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in files.iter().filter(|file| !file.is_test) {
        let source_symbols: Vec<&str> = symbols
            .iter()
            .filter(|symbol| symbol.file == file.path && symbol.name.len() >= 4)
            .map(|symbol| symbol.name.as_str())
            .collect();
        let mut mapped: Vec<String> = Vec::new();
        for test_file in &test_files {
            if test_file.path == file.path {
                continue;
            }
            let names_match = test_naming_matches(&file.path, &test_file.path);
            let mentions = contents.get(&test_file.path).is_some_and(|text| {
                source_symbols.iter().any(|name| contains_identifier(text, name))
            });
            if names_match || mentions {
                mapped.push(test_file.path.clone());
            }
        }
        mapped.sort();
        mapped.dedup();
        mapped.truncate(8);
        if !mapped.is_empty() {
            test_map.insert(file.path.clone(), mapped);
        }
    }
    // Inline tests live in the source file itself. A dedicated test path is
    // not a source file, so only non-test paths are mapped to themselves here.
    for file in &files {
        if !has_test_path(&file.path)
            && contents.get(&file.path).is_some_and(|text| is_test_content(text))
        {
            let entry = test_map.entry(file.path.clone()).or_default();
            if !entry.contains(&file.path) {
                entry.push(file.path.clone());
                entry.sort();
            }
        }
    }

    let file_paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let ownership = git_ownership(root, &file_paths);

    CodeIndex {
        version: VERSION,
        generated_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        files,
        symbols,
        call_edges,
        test_map,
        ownership,
    }
}

/// Loads the cached index, building it when missing or incompatible.
#[must_use]
pub fn load_or_build(root: &Path) -> CodeIndex {
    if let Ok(raw) = std::fs::read_to_string(cache_path(root))
        && let Ok(index) = serde_json::from_str::<CodeIndex>(&raw)
        && index.version == VERSION
    {
        return index;
    }
    let index = build(root);
    if let Some(parent) = cache_path(root).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(encoded) = serde_json::to_string(&index) {
        let _ = std::fs::write(cache_path(root), encoded);
    }
    index
}

impl CodeIndex {
    /// Counts for summaries and JSON output.
    #[must_use]
    pub fn summary_counts(&self) -> IndexSummary {
        IndexSummary {
            files: self.files.len(),
            symbols: self.symbols.len(),
            call_edges: self.call_edges.len(),
            mapped_sources: self.test_map.len(),
            owned_files: self.ownership.len(),
            ownership_available: !self.ownership.is_empty(),
        }
    }

    /// Symbols defined in one file.
    #[must_use]
    pub fn symbols_in(&self, path: &str) -> Vec<&IndexedSymbol> {
        self.symbols.iter().filter(|symbol| symbol.file == path).collect()
    }

    /// Test files mapped to one source file.
    #[must_use]
    pub fn tests_for(&self, path: &str) -> Vec<String> {
        self.test_map.get(path).cloned().unwrap_or_default()
    }

    /// Owners of one file.
    #[must_use]
    pub fn owners_of(&self, path: &str) -> Option<&FileOwnership> {
        self.ownership.iter().find(|entry| entry.path == path)
    }

    /// Symbols whose body references `symbol` in another file.
    #[must_use]
    pub fn callers_of(&self, symbol: &str) -> Vec<&CallEdge> {
        self.call_edges.iter().filter(|edge| edge.to_symbol == symbol).collect()
    }

    /// Searches symbol names and file paths by substring.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<&IndexedSymbol> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        self.symbols
            .iter()
            .filter(|symbol| symbol.name.to_ascii_lowercase().contains(&needle))
            .take(80)
            .collect()
    }

    /// Short summary for `truecode index` and `/context`.
    #[must_use]
    pub fn render_summary(&self) -> String {
        let counts = self.summary_counts();
        let mut out = format!(
            "Code index: {} files, {} symbols, {} call edges, test mappings for {} source file(s).\n",
            counts.files, counts.symbols, counts.call_edges, counts.mapped_sources
        );
        if counts.ownership_available {
            let _ = writeln!(
                out,
                "Git ownership: {} file(s) with recorded authors.",
                counts.owned_files
            );
        } else {
            out.push_str("Git ownership: unavailable (no git history for these files).\n");
        }
        out.push_str("Deterministic and local: line-based symbols, heuristic call edges, convention test mapping.\n");
        out
    }

    /// Detailed view of one file.
    #[must_use]
    pub fn describe_file(&self, path: &str) -> String {
        let mut out = format!("## {path}\n");
        let symbols = self.symbols_in(path);
        if symbols.is_empty() {
            out.push_str("Symbols: none found.\n");
        } else {
            out.push_str("Symbols:\n");
            for symbol in symbols.iter().take(40) {
                let callers = self.callers_of(&symbol.name).len();
                let _ = writeln!(
                    out,
                    "  {} {} (line {}) — {} caller(s) in other files",
                    symbol.kind, symbol.name, symbol.line, callers
                );
            }
        }
        let tests = self.tests_for(path);
        if tests.is_empty() {
            out.push_str("Tests: none mapped.\n");
        } else {
            let _ = writeln!(out, "Tests: {}", tests.join(", "));
        }
        match self.owners_of(path) {
            Some(ownership) => {
                let owners: Vec<String> = ownership
                    .owners
                    .iter()
                    .map(|owner| format!("{} ({})", owner.name, owner.commits))
                    .collect();
                let _ = writeln!(
                    out,
                    "Owners: {} — last change {}",
                    owners.join(", "),
                    if ownership.last_changed.is_empty() {
                        "unknown"
                    } else {
                        &ownership.last_changed
                    }
                );
            }
            None => out.push_str("Owners: unknown.\n"),
        }
        out
    }

    /// Compact section injected into the system prompt.
    #[must_use]
    pub fn prompt_section(&self, budget: usize) -> String {
        let counts = self.summary_counts();
        if counts.files == 0 {
            return String::new();
        }
        let mut out = format!(
            "Code intelligence (deterministic, local): {} files, {} symbols, {} call edges, test mappings for {} source file(s), git owners for {} file(s). Use `truecode index <file>` for symbols, tests and owners.\n",
            counts.files,
            counts.symbols,
            counts.call_edges,
            counts.mapped_sources,
            counts.owned_files
        );
        // Add the largest files by symbol count as a small orientation hint.
        let mut per_file: BTreeMap<&str, usize> = BTreeMap::new();
        for symbol in &self.symbols {
            *per_file.entry(symbol.file.as_str()).or_insert(0) += 1;
        }
        let mut ranked: Vec<(&str, usize)> = per_file.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let names: Vec<String> =
            ranked.iter().take(8).map(|(file, count)| format!("{file} ({count})")).collect();
        if !names.is_empty() {
            out.push_str("Symbol-heavy files: ");
            out.push_str(&names.join(", "));
            out.push('\n');
        }
        if out.chars().count() > budget {
            out = out.chars().take(budget.saturating_sub(1)).collect();
            out.push('…');
        }
        out
    }
}

/// Loads or builds the index and returns mapped tests for changed paths.
#[must_use]
pub fn related_tests(root: &Path, changed: &[String]) -> Vec<String> {
    let index = load_or_build(root);
    let mut tests = BTreeSet::new();
    for path in changed {
        for test in index.tests_for(path) {
            if test != *path {
                tests.insert(test);
            }
        }
    }
    tests.into_iter().collect()
}

/// Compact deterministic context for a review diff.
///
/// Extracts touched paths from the unified diff and lists their symbols, test
/// mappings, owners and cross-file callers. Bounded so a huge diff cannot flood
/// the review prompt.
#[must_use]
pub fn review_context(root: &Path, diff: &str) -> String {
    let mut paths: Vec<String> = Vec::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/").or_else(|| line.strip_prefix("--- a/")) {
            let path = rest.trim().trim_matches('"').replace('\\', "/");
            if !path.is_empty()
                && path != "/dev/null"
                && !paths.contains(&path)
                && crate::labs::sensitive_path(&path).is_none()
            {
                paths.push(path);
            }
        }
    }
    if paths.is_empty() {
        return String::new();
    }
    let index = load_or_build(root);
    let mut out = String::from("Deterministic code intelligence for the changed files:\n");
    for path in paths.iter().take(12) {
        let _ = writeln!(out, "- {path}");
        let symbols = index.symbols_in(path);
        if !symbols.is_empty() {
            let names: Vec<String> = symbols
                .iter()
                .take(6)
                .map(|symbol| format!("{}:{}{}", symbol.kind, symbol.name, symbol.line))
                .collect();
            let _ = writeln!(out, "  symbols: {}", names.join(", "));
        }
        let cross_callers: Vec<String> = symbols
            .iter()
            .flat_map(|symbol| index.callers_of(&symbol.name))
            .filter(|edge| edge.from_file != *path)
            .map(|edge| format!("{} in {}", edge.from_symbol, edge.from_file))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(5)
            .collect();
        if !cross_callers.is_empty() {
            let _ = writeln!(out, "  called from: {}", cross_callers.join(", "));
        }
        let tests = index.tests_for(path);
        if !tests.is_empty() {
            let _ = writeln!(out, "  tests: {}", tests.join(", "));
        }
        if let Some(ownership) = index.owners_of(path) {
            let owners: Vec<String> = ownership
                .owners
                .iter()
                .map(|owner| format!("{} ({})", owner.name, owner.commits))
                .collect();
            let _ = writeln!(out, "  owners: {}", owners.join(", "));
        }
        if out.chars().count() > 2_400 {
            out.push_str("… (more changed files omitted)\n");
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("src")).expect("dir");
        std::fs::create_dir_all(dir.path().join("tests")).expect("dir");
        std::fs::write(
            dir.path().join("src").join("parser.rs"),
            "pub fn parse(input: &str) -> usize {\n    let normalized = normalize(input);\n    normalized.len()\n}\n\npub fn normalize(input: &str) -> &str {\n    input.trim()\n}\n",
        )
        .expect("write");
        std::fs::write(
            dir.path().join("src").join("main.rs"),
            "fn main() {\n    let count = parse(\"hi\");\n    println!(\"{count}\");\n}\n",
        )
        .expect("write");
        std::fs::write(
            dir.path().join("tests").join("parser_test.rs"),
            "#[test]\nfn parses_trimmed_input() {\n    assert_eq!(normalize(\" hi \"), \"hi\");\n}\n",
        )
        .expect("write");
        dir
    }

    #[test]
    fn builds_symbols_call_edges_and_test_mapping() {
        let dir = fixture();
        let index = build(dir.path());
        assert!(index.files.len() >= 3);
        let parse =
            index.symbols.iter().find(|symbol| symbol.name == "parse").expect("parse symbol");
        assert_eq!(parse.file, "src/parser.rs");
        assert!(index.symbols.iter().any(|symbol| symbol.name == "main"));
        assert!(
            index
                .call_edges
                .iter()
                .any(|edge| edge.from_symbol == "parse" && edge.to_symbol == "normalize"),
            "expected parse -> normalize edge: {:?}",
            index.call_edges
        );
        assert!(
            index
                .call_edges
                .iter()
                .any(|edge| edge.from_symbol == "main" && edge.to_symbol == "parse"),
            "expected main -> parse edge: {:?}",
            index.call_edges
        );
        assert!(index.tests_for("src/parser.rs").contains(&"tests/parser_test.rs".to_owned()));
        assert_eq!(
            index.callers_of("parse").iter().filter(|edge| edge.from_symbol == "main").count(),
            1
        );
    }

    #[test]
    fn summary_describe_and_prompt_section_are_bounded_and_useful() {
        let dir = fixture();
        let index = load_or_build(dir.path());
        assert!(cache_path(dir.path()).exists());
        let summary = index.render_summary();
        assert!(summary.contains("Code index:"));
        assert!(summary.contains("symbols"));
        let described = index.describe_file("src/parser.rs");
        assert!(described.contains("fn parse"));
        assert!(described.contains("tests/parser_test.rs"));
        let section = index.prompt_section(600);
        assert!(section.contains("Code intelligence"));
        assert!(section.chars().count() <= 601);
        let related = related_tests(dir.path(), &["src/parser.rs".to_owned()]);
        assert!(related.contains(&"tests/parser_test.rs".to_owned()));
    }

    #[test]
    fn review_context_lists_changed_files_symbols_and_tests() {
        let dir = fixture();
        let diff = "diff --git a/src/parser.rs b/src/parser.rs\n--- a/src/parser.rs\n+++ b/src/parser.rs\n@@ -1 +1 @@\n";
        let context = review_context(dir.path(), diff);
        assert!(context.contains("src/parser.rs"));
        assert!(context.contains("parse"));
        assert!(context.contains("tests/parser_test.rs"));
    }

    #[test]
    fn inline_tests_map_to_the_source_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("src")).expect("dir");
        std::fs::write(
            dir.path().join("src").join("calc.rs"),
            "pub fn add(a: i32, b: i32) -> i32 { a + b }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() { assert_eq!(super::add(1, 2), 3); }\n}\n",
        )
        .expect("write");
        let index = build(dir.path());
        assert!(index.tests_for("src/calc.rs").contains(&"src/calc.rs".to_owned()));
    }

    #[test]
    fn sensitive_paths_are_never_indexed() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join(".env"), "SECRET=1\n").expect("write");
        std::fs::write(dir.path().join("lib.rs"), "pub fn visible() {}\n").expect("write");
        let index = build(dir.path());
        assert!(index.files.iter().all(|file| file.path != ".env"));
        assert!(index.files.iter().any(|file| file.path == "lib.rs"));
    }

    #[test]
    fn empty_projects_yield_an_empty_index_without_failing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let index = build(dir.path());
        assert!(index.files.is_empty());
        assert!(index.prompt_section(500).is_empty());
        assert!(index.render_summary().contains("0 files"));
    }
}
