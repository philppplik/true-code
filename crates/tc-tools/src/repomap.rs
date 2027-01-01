//! A deterministic repository map built from source files on disk.
//!
//! The map gives the model and the context inspector a cheap picture of the
//! project: which files exist and which top-level symbols they contain, with line
//! numbers. It is built without the network and without external tools, cached
//! under `.truecode/cache/repo-map.json`, and refreshed file by file using
//! modification time and size, so unchanged files are not re-read.
//!
//! Symbol extraction is heuristic (regular expressions, not a parser). It is
//! good enough for navigation, which is what the map is for; exact answers still
//! come from reading the file.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use ignore::WalkBuilder;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::{Tool, ToolContext, ToolError};

/// Default cap on files included in the map.
pub const DEFAULT_MAX_FILES: usize = 200;

/// Maximum bytes read from one file while mapping.
const MAX_FILE_BYTES: u64 = 400_000;

/// Maximum symbols kept per file.
const MAX_SYMBOLS_PER_FILE: usize = 60;

/// File extensions considered source files, with their language id.
const LANGUAGES: &[(&str, &str)] = &[
    ("rs", "rust"),
    ("go", "go"),
    ("py", "python"),
    ("ts", "typescript"),
    ("tsx", "typescript"),
    ("js", "javascript"),
    ("jsx", "javascript"),
    ("mjs", "javascript"),
    ("cjs", "javascript"),
    ("c", "c"),
    ("h", "c"),
    ("cc", "cpp"),
    ("cpp", "cpp"),
    ("hpp", "cpp"),
    ("java", "java"),
    ("kt", "kotlin"),
    ("rb", "ruby"),
    ("php", "php"),
    ("swift", "swift"),
    ("cs", "csharp"),
    ("sh", "shell"),
    ("toml", "toml"),
    ("md", "markdown"),
];

/// One symbol found in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    /// Symbol name.
    pub name: String,
    /// 1-based line number.
    pub line: usize,
    /// Keyword kind, e.g. `fn` or `class`.
    pub kind: String,
}

/// One file in the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Path relative to the project root, with forward slashes.
    pub path: String,
    /// Language id derived from the extension.
    pub language: String,
    /// Number of lines in the file.
    pub lines: usize,
    /// Symbols found in the file.
    pub symbols: Vec<Symbol>,
    /// Size in bytes when last scanned, used to validate the cache.
    #[serde(default)]
    pub size: u64,
    /// Modification time in milliseconds since the Unix epoch.
    #[serde(default)]
    pub mtime_ms: u64,
}

/// The repository map, cached as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoMap {
    /// Files in the map, sorted by path.
    pub files: Vec<FileEntry>,
    /// Maximum files requested when built.
    #[serde(default)]
    pub max_files: usize,
}

fn symbol_patterns() -> &'static [Regex; 4] {
    static PATTERNS: OnceLock<[Regex; 4]> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            Regex::new(
                r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?(fn|struct|enum|trait|impl|type|mod|const|static)\s+([A-Za-z_][A-Za-z0-9_]*)",
            )
            .expect("rust symbol regex"),
            Regex::new(
                r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?(function|class|interface|type|enum|const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)",
            )
            .expect("js symbol regex"),
            Regex::new(r"^\s*(?:async\s+)?(def|class)\s+([A-Za-z_][A-Za-z0-9_]*)")
                .expect("python symbol regex"),
            Regex::new(r"^\s*(func|type)\s+(?:\([^)]*\)\s*)?([A-Za-z_][A-Za-z0-9_]*)")
                .expect("go symbol regex"),
        ]
    })
}

fn language_for(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    LANGUAGES.iter().find(|(candidate, _)| *candidate == ext).map(|(_, language)| *language)
}

/// Extracts symbols from source text using the heuristic patterns.
fn extract_symbols(text: &str) -> Vec<Symbol> {
    let patterns = symbol_patterns();
    let mut symbols = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if symbols.len() >= MAX_SYMBOLS_PER_FILE {
            break;
        }
        // Only the first pattern that matches a line wins; a Rust `impl` line
        // should not also be counted by the JS pattern.
        for pattern in patterns {
            if let Some(captures) = pattern.captures(line) {
                let kind = captures.get(1).map_or("", |m| m.as_str());
                let name = captures.get(2).map_or("", |m| m.as_str());
                if !name.is_empty() {
                    symbols.push(Symbol {
                        name: name.to_owned(),
                        line: index + 1,
                        kind: kind.to_owned(),
                    });
                }
                break;
            }
        }
    }
    symbols
}

/// Cache file path for `root`.
#[must_use]
pub fn cache_path(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join("cache").join("repo-map.json")
}

/// Builds or refreshes the repository map under `root`.
///
/// Reuses cached symbols for files whose size and modification time did not
/// change. Never fails: an unreadable file is skipped.
#[must_use]
pub fn load_or_build(root: &Path, max_files: usize) -> RepoMap {
    let max_files = max_files.max(1);
    let cached = std::fs::read_to_string(cache_path(root))
        .ok()
        .and_then(|raw| serde_json::from_str::<RepoMap>(&raw).ok());

    let mut paths: Vec<PathBuf> = Vec::new();
    let walker = WalkBuilder::new(root)
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .follow_links(false)
        .build();
    for entry in walker.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.components().any(|part| {
            matches!(
                part.as_os_str().to_str(),
                Some("target" | "node_modules" | "dist" | "build" | ".git")
            )
        }) {
            continue;
        }
        if language_for(path).is_some() {
            paths.push(path.to_path_buf());
        }
    }
    paths.sort();
    paths.truncate(max_files);

    let selected: Vec<(String, PathBuf)> = paths
        .into_iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
            Some((relative, path))
        })
        .collect();

    let previous: std::collections::HashMap<&str, &FileEntry> = cached
        .as_ref()
        .map(|map| map.files.iter().map(|file| (file.path.as_str(), file)).collect())
        .unwrap_or_default();

    let mut files = Vec::with_capacity(selected.len());
    for (relative, path) in &selected {
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        let size = meta.len();
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX));
        let language = language_for(path).unwrap_or("text").to_owned();
        if let Some(entry) = previous.get(relative.as_str())
            && entry.size == size
            && entry.mtime_ms == mtime_ms
            && entry.language == language
        {
            let mut reused = (*entry).clone();
            reused.path.clone_from(relative);
            files.push(reused);
            continue;
        }
        if size > MAX_FILE_BYTES {
            files.push(FileEntry {
                path: relative.clone(),
                language,
                lines: 0,
                symbols: Vec::new(),
                size,
                mtime_ms,
            });
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        files.push(FileEntry {
            path: relative.clone(),
            language,
            lines: text.lines().count(),
            symbols: extract_symbols(&text),
            size,
            mtime_ms,
        });
    }

    let map = RepoMap { files, max_files };
    if let Some(parent) = cache_path(root).parent() {
        let _ = std::fs::create_dir_all(parent);
        if let Ok(json) = serde_json::to_string_pretty(&map) {
            let _ = std::fs::write(cache_path(root), json);
        }
    }
    map
}

impl RepoMap {
    /// Total symbols across all files.
    #[must_use]
    pub fn symbol_count(&self) -> usize {
        self.files.iter().map(|file| file.symbols.len()).sum()
    }

    /// A compact text rendering for the system prompt, capped at `max_chars`.
    #[must_use]
    pub fn summary(&self, max_chars: usize) -> String {
        if self.files.is_empty() {
            return String::new();
        }
        let mut out = String::from("Repository map (paths and top-level symbols):\n");
        for file in &self.files {
            let mut line = format!("- {}", file.path);
            if !file.symbols.is_empty() {
                let symbols: Vec<String> = file
                    .symbols
                    .iter()
                    .take(12)
                    .map(|symbol| format!("{}:{}", symbol.name, symbol.line))
                    .collect();
                let _ = write!(line, " — {}", symbols.join(", "));
            }
            if out.len() + line.len() + 1 > max_chars {
                out.push_str("\n… (map truncated)");
                break;
            }
            out.push('\n');
            out.push_str(&line);
        }
        out
    }

    /// Filters files by a case-insensitive substring in the path or a symbol name.
    #[must_use]
    pub fn query(&self, query: &str, limit: usize) -> String {
        let needle = query.trim().to_ascii_lowercase();
        let limit = limit.max(1);
        let mut lines = Vec::new();
        for file in &self.files {
            let path_hit = needle.is_empty() || file.path.to_ascii_lowercase().contains(&needle);
            let symbols: Vec<&Symbol> = file
                .symbols
                .iter()
                .filter(|symbol| path_hit || symbol.name.to_ascii_lowercase().contains(&needle))
                .collect();
            if !path_hit && symbols.is_empty() {
                continue;
            }
            let mut line = format!("{} ({} lines, {})", file.path, file.lines, file.language);
            if !symbols.is_empty() {
                let rendered: Vec<String> = symbols
                    .iter()
                    .take(20)
                    .map(|symbol| format!("{} {}:{}", symbol.kind, symbol.name, symbol.line))
                    .collect();
                let _ = write!(line, "\n  {}", rendered.join("\n  "));
            }
            lines.push(line);
            if lines.len() >= limit {
                break;
            }
        }
        if lines.is_empty() {
            format!("No files or symbols match `{query}`.")
        } else {
            lines.join("\n")
        }
    }

    /// One-line stats for the context inspector.
    #[must_use]
    pub fn stats(&self) -> String {
        format!(
            "{} files, {} symbols, cache {}",
            self.files.len(),
            self.symbol_count(),
            cache_path(Path::new(".")).display()
        )
    }
}

/// The `repo_map` tool: lets the model query the cached map on demand.
#[derive(Debug)]
pub struct RepoMapTool;

#[async_trait::async_trait]
impl Tool for RepoMapTool {
    fn name(&self) -> &'static str {
        "repo_map"
    }

    fn description(&self) -> &'static str {
        "Search the project's repository map: file paths and top-level symbols with \
         line numbers. Use it to find where something lives before reading files. \
         Optional `query` filters by path or symbol; omit it to list mapped files."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Case-insensitive path or symbol fragment, e.g. `auth`.",
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 100,
                    "description": "Maximum files to return (default 20).",
                },
            },
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let query = input.get("query").and_then(serde_json::Value::as_str).unwrap_or("");
        let limit = input
            .get("limit")
            .and_then(serde_json::Value::as_u64)
            .map_or(20, |value| usize::try_from(value).unwrap_or(20))
            .clamp(1, 100);
        let map = load_or_build(ctx.root(), DEFAULT_MAX_FILES);
        Ok(ctx.truncate(map.query(query, limit)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_symbols_are_extracted_with_line_numbers() {
        let text = "pub struct Engine {\n}\n\nimpl Engine {\n    pub async fn run(&self) {}\n}\nfn helper() {}\n";
        let symbols = extract_symbols(text);
        let names: Vec<(&str, &str, usize)> =
            symbols.iter().map(|s| (s.kind.as_str(), s.name.as_str(), s.line)).collect();
        assert!(names.contains(&("struct", "Engine", 1)));
        assert!(names.contains(&("impl", "Engine", 4)));
        assert!(names.contains(&("fn", "run", 5)));
        assert!(names.contains(&("fn", "helper", 7)));
    }

    #[test]
    fn javascript_and_python_symbols_are_extracted() {
        let text = "export async function load() {}\nclass Store {}\ndef main():\n    pass\n";
        let symbols = extract_symbols(text);
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"load"));
        assert!(names.contains(&"Store"));
        assert!(names.contains(&"main"));
    }

    #[test]
    fn a_map_is_built_cached_and_queried() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src dir");
        std::fs::write(dir.path().join("src/auth.rs"), "pub fn login() {}\n").expect("write file");
        std::fs::write(dir.path().join("README.md"), "# Title\n").expect("write readme");

        let map = load_or_build(dir.path(), 50);
        assert_eq!(map.files.len(), 2);
        assert!(cache_path(dir.path()).exists());
        assert!(map.summary(2000).contains("src/auth.rs"));
        assert!(map.query("login", 10).contains("fn login:1"));
        assert!(map.query("missing", 10).contains("No files"));

        // Second build reuses cache and still finds the file after a change.
        std::fs::write(dir.path().join("src/auth.rs"), "pub fn login() {}\npub fn logout() {}\n")
            .expect("rewrite");
        let refreshed = load_or_build(dir.path(), 50);
        let auth =
            refreshed.files.iter().find(|file| file.path == "src/auth.rs").expect("auth file");
        assert!(auth.symbols.iter().any(|symbol| symbol.name == "logout"));
    }

    #[test]
    fn the_map_respects_max_files_and_gitignore() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("target")).expect("target");
        std::fs::write(dir.path().join(".gitignore"), "ignored.rs\n").expect("gitignore");
        std::fs::write(dir.path().join("ignored.rs"), "fn ignored() {}\n").expect("ignored");
        std::fs::write(dir.path().join("target/gen.rs"), "fn generated() {}\n").expect("target");
        for index in 0..5 {
            std::fs::write(
                dir.path().join(format!("file{index}.rs")),
                format!("fn f{index}() {{}}\n"),
            )
            .expect("write");
        }
        let map = load_or_build(dir.path(), 3);
        assert_eq!(map.files.len(), 3);
        assert!(map.files.iter().all(|file| !file.path.starts_with("target/")));
        assert!(map.files.iter().all(|file| file.path != "ignored.rs"));
    }
}
