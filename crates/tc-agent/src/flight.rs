//! Flight recorder: content-addressed snapshots, attempt comparison and replay.
//!
//! The recorder stores file contents by SHA-256 under `.truecode/flight/objects/`
//! and appends one JSON line per attempt to `.truecode/flight/attempts.jsonl`.
//! Nothing here calls a model. Snapshots make undo work across sessions, and an
//! attempt records which checks ran and how they exited so failures can be
//! replayed deterministically.
//!
//! Paths are validated before reading or restoring: absolute paths and `..`
//! segments are rejected, so a malformed attempt cannot write outside the
//! workspace.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Subdirectory under `.truecode/` for flight data.
pub const FLIGHT_DIR: &str = "flight";
/// Hard cap on attempts kept in one project.
const MAX_ATTEMPTS: usize = 200;
/// Maximum bytes kept per snapshot object.
const MAX_OBJECT_BYTES: u64 = 8 * 1024 * 1024;

/// One recorded check result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRecord {
    /// Command line.
    pub command: String,
    /// Exit code, or -1 when killed or unknown.
    pub exit_code: i32,
    /// What the check proves (build, test, lint or other).
    pub kind: String,
}

impl CheckRecord {
    /// True when the check exited zero.
    #[must_use]
    pub const fn passed(&self) -> bool {
        self.exit_code == 0
    }
}

/// Snapshot entry for one file in an attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSnapshot {
    /// Workspace-relative path with forward slashes.
    pub path: String,
    /// Content hash, or empty when the file did not exist.
    pub hash: String,
    /// Byte size, zero when the file did not exist.
    pub bytes: u64,
    /// Whether the file existed when the attempt was recorded.
    pub existed: bool,
}

/// One recorded attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    /// Monotonic id within the project.
    pub id: u32,
    /// Short user-supplied label.
    pub label: String,
    /// RFC 3339 timestamp.
    pub created_at: String,
    /// File snapshots captured for this attempt.
    pub files: Vec<FileSnapshot>,
    /// Checks observed during this attempt.
    pub checks: Vec<CheckRecord>,
}

impl Attempt {
    /// True when any check failed or did not pass.
    #[must_use]
    pub fn has_failure(&self) -> bool {
        self.checks.iter().any(|check| !check.passed())
    }
}

/// Content-addressed flight recorder rooted at a project directory.
#[derive(Debug, Clone)]
pub struct FlightRecorder {
    root: PathBuf,
}

fn flight_dir(root: &Path) -> PathBuf {
    root.join(".truecode").join(FLIGHT_DIR)
}

fn objects_dir(root: &Path) -> PathBuf {
    flight_dir(root).join("objects")
}

fn attempts_path(root: &Path) -> PathBuf {
    flight_dir(root).join("attempts.jsonl")
}

fn normalize_relative(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() {
        return Err("empty path cannot be recorded".to_owned());
    }
    let path = Path::new(&trimmed);
    if path.is_absolute() || trimmed.starts_with('/') || trimmed.contains(':') {
        return Err(format!("path `{raw}` must be relative to the workspace"));
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_string_lossy().into_owned();
                if part == "." {
                    continue;
                }
                parts.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("path `{raw}` must not contain `..` or a root"));
            }
        }
    }
    if parts.is_empty() {
        return Err(format!("path `{raw}` resolves to the workspace root"));
    }
    Ok(parts.join("/"))
}

fn hash_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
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

impl FlightRecorder {
    /// Creates a recorder for `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Workspace root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Directory holding objects and attempts.
    #[must_use]
    pub fn dir(&self) -> PathBuf {
        flight_dir(&self.root)
    }

    /// Reads all attempts, skipping malformed lines.
    #[must_use]
    pub fn list_attempts(&self) -> Vec<Attempt> {
        let Ok(raw) = std::fs::read_to_string(attempts_path(&self.root)) else {
            return Vec::new();
        };
        let mut attempts: Vec<Attempt> = raw
            .lines()
            .filter_map(|line| serde_json::from_str::<Attempt>(line.trim()).ok())
            .collect();
        if attempts.len() > MAX_ATTEMPTS {
            let skip = attempts.len() - MAX_ATTEMPTS;
            attempts.drain(0..skip);
        }
        attempts
    }

    /// Finds one attempt by id.
    pub fn attempt(&self, id: u32) -> Result<Attempt, String> {
        self.list_attempts()
            .into_iter()
            .find(|attempt| attempt.id == id)
            .ok_or_else(|| format!("flight attempt {id} not found"))
    }

    /// Records an attempt: snapshots current contents of `changed` files and
    /// stores the new attempt manifest.
    pub fn record_attempt(
        &self,
        label: &str,
        changed: &[String],
        checks: &[CheckRecord],
    ) -> Result<Attempt, String> {
        let label: String = label.trim().chars().take(80).collect();
        let label = if label.is_empty() { "attempt".to_owned() } else { label };
        let objects = objects_dir(&self.root);
        std::fs::create_dir_all(&objects)
            .map_err(|err| format!("cannot create {}: {err}", objects.display()))?;
        let mut files = Vec::new();
        let mut seen = Vec::new();
        for raw in changed {
            let path = normalize_relative(raw)?;
            if seen.contains(&path) {
                continue;
            }
            seen.push(path.clone());
            let absolute = self.root.join(&path);
            let (hash, bytes, existed) = match std::fs::metadata(&absolute) {
                Ok(meta) if meta.is_file() => {
                    if meta.len() > MAX_OBJECT_BYTES {
                        return Err(format!(
                            "file `{path}` is {} bytes, above the {MAX_OBJECT_BYTES}-byte snapshot cap",
                            meta.len()
                        ));
                    }
                    let content = std::fs::read(&absolute)
                        .map_err(|err| format!("cannot read {path}: {err}"))?;
                    let hash = hash_bytes(&content);
                    let object = objects.join(&hash);
                    if !object.exists() {
                        atomic_write(&object, &content)?;
                    }
                    (hash, content.len() as u64, true)
                }
                Ok(_) => return Err(format!("path `{path}` is not a regular file")),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (String::new(), 0, false),
                Err(err) => return Err(format!("cannot inspect {path}: {err}")),
            };
            files.push(FileSnapshot { path, hash, bytes, existed });
        }
        let id = self
            .list_attempts()
            .iter()
            .map(|attempt| attempt.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let attempt = Attempt {
            id,
            label,
            created_at: chrono::Utc::now().to_rfc3339(),
            files,
            checks: checks.to_vec(),
        };
        let mut encoded = serde_json::to_string(&attempt)
            .map_err(|err| format!("cannot encode attempt: {err}"))?;
        encoded.push('\n');
        let path = attempts_path(&self.root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|err| format!("cannot open {}: {err}", path.display()))?;
        file.write_all(encoded.as_bytes())
            .map_err(|err| format!("cannot append {}: {err}", path.display()))?;
        Ok(attempt)
    }

    /// Restores the files of an attempt from its content-addressed snapshots.
    ///
    /// Files that did not exist when recorded are removed again.
    pub fn restore_attempt(&self, id: u32) -> Result<String, String> {
        let attempt = self.attempt(id)?;
        let objects = objects_dir(&self.root);
        let mut restored = 0usize;
        for snapshot in &attempt.files {
            let path = normalize_relative(&snapshot.path)?;
            let absolute = self.root.join(&path);
            if snapshot.existed {
                if snapshot.hash.len() != 64
                    || !snapshot.hash.chars().all(|ch| ch.is_ascii_hexdigit())
                {
                    return Err(format!("attempt {id} has an invalid hash for `{path}`"));
                }
                let object = objects.join(&snapshot.hash);
                let bytes = std::fs::read(&object)
                    .map_err(|err| format!("snapshot object for `{path}` is missing: {err}"))?;
                if hash_bytes(&bytes) != snapshot.hash {
                    return Err(format!("snapshot for `{path}` failed its integrity check"));
                }
                if let Some(parent) = absolute.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
                }
                std::fs::write(&absolute, bytes)
                    .map_err(|err| format!("cannot restore `{path}`: {err}"))?;
            } else {
                match std::fs::remove_file(&absolute) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(format!("cannot remove `{path}`: {err}")),
                }
            }
            restored += 1;
        }
        Ok(format!("Restored attempt {} (`{}`): {} file(s).", attempt.id, attempt.label, restored))
    }

    /// Compares two attempts by file hashes and check outcomes.
    pub fn compare_attempts(&self, a: u32, b: u32) -> Result<String, String> {
        let left = self.attempt(a)?;
        let right = self.attempt(b)?;
        let mut out = format!(
            "Flight comparison A={} (`{}`) vs B={} (`{}`)\n",
            left.id, left.label, right.id, right.label
        );
        let mut paths: Vec<String> =
            left.files.iter().chain(right.files.iter()).map(|file| file.path.clone()).collect();
        paths.sort();
        paths.dedup();
        let find = |attempt: &Attempt, path: &str| {
            attempt.files.iter().find(|file| file.path == path).cloned()
        };
        let mut changes = 0usize;
        for path in &paths {
            let (Some(x), Some(y)) = (
                left.files.iter().find(|file| &file.path == path),
                right.files.iter().find(|file| &file.path == path),
            ) else {
                let only = if find(&left, path).is_some() { "only in A" } else { "only in B" };
                let _ = writeln!(out, "  {path}: {only}");
                changes += 1;
                continue;
            };
            if x.hash != y.hash || x.existed != y.existed {
                let state = |file: &FileSnapshot| {
                    if file.existed {
                        format!("{} ({} bytes)", &file.hash[..12.min(file.hash.len())], file.bytes)
                    } else {
                        "absent".to_owned()
                    }
                };
                let _ = writeln!(out, "  {path}: A {} -> B {}", state(x), state(y));
                changes += 1;
            }
        }
        if changes == 0 {
            out.push_str("  files: identical\n");
        }
        let failed_a: Vec<&str> =
            left.checks.iter().filter(|c| !c.passed()).map(|c| c.command.as_str()).collect();
        let failed_b: Vec<&str> =
            right.checks.iter().filter(|c| !c.passed()).map(|c| c.command.as_str()).collect();
        let _ = writeln!(
            out,
            "  checks: A {} ({} failed), B {} ({} failed)",
            left.checks.len(),
            failed_a.len(),
            right.checks.len(),
            failed_b.len()
        );
        if failed_a != failed_b {
            let _ = writeln!(
                out,
                "  failed in A: {}",
                if failed_a.is_empty() { "(none)".to_owned() } else { failed_a.join(", ") }
            );
            let _ = writeln!(
                out,
                "  failed in B: {}",
                if failed_b.is_empty() { "(none)".to_owned() } else { failed_b.join(", ") }
            );
        }
        Ok(out)
    }

    /// Renders a deterministic replay plan for an attempt without a model.
    ///
    /// Lists failed checks first and verifies that every snapshot object is
    /// still present, so a failure can be reproduced from facts alone.
    pub fn replay_plan(&self, id: u32) -> Result<String, String> {
        let attempt = self.attempt(id)?;
        let objects = objects_dir(&self.root);
        let mut out = format!(
            "Flight replay plan (no model, read-only)\nAttempt {} (`{}`) from {}\n",
            attempt.id, attempt.label, attempt.created_at
        );
        let failed: Vec<&CheckRecord> =
            attempt.checks.iter().filter(|check| !check.passed()).collect();
        if failed.is_empty() {
            out.push_str("\nFailed checks: none; this attempt passed its recorded checks.\n");
        } else {
            out.push_str("\nFailed checks to replay:\n");
            for check in &failed {
                let _ = writeln!(
                    out,
                    "  - {} ({} exit {})",
                    check.command, check.kind, check.exit_code
                );
            }
        }
        out.push_str("\nFiles at this attempt:\n");
        if attempt.files.is_empty() {
            out.push_str("  (none recorded)\n");
        } else {
            for file in &attempt.files {
                if file.existed {
                    let intact = objects.join(&file.hash).is_file();
                    let _ = writeln!(
                        out,
                        "  - {}  {} ({} bytes, {})",
                        file.path,
                        &file.hash[..12.min(file.hash.len())],
                        file.bytes,
                        if intact { "snapshot present" } else { "snapshot missing" }
                    );
                } else {
                    let _ = writeln!(out, "  - {}  (absent at this attempt)", file.path);
                }
            }
        }
        out.push_str(
            "\nNo model call is needed: restore the attempt, then run the failed checks above.\n",
        );
        Ok(out)
    }

    /// Renders a compact attempt list.
    #[must_use]
    pub fn render_attempts(&self) -> String {
        let attempts = self.list_attempts();
        if attempts.is_empty() {
            return "No flight attempts recorded yet.".to_owned();
        }
        let mut out = format!("Flight attempts ({})\n", attempts.len());
        for attempt in attempts.iter().rev() {
            let failed = attempt.checks.iter().filter(|check| !check.passed()).count();
            let _ = writeln!(
                out,
                "  #{}  {}  {}  {} file(s), {} check(s){}",
                attempt.id,
                attempt.created_at,
                attempt.label,
                attempt.files.len(),
                attempt.checks.len(),
                if failed > 0 { format!(", {failed} failed") } else { String::new() }
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorder() -> (tempfile::TempDir, FlightRecorder) {
        let dir = tempfile::tempdir().expect("temp dir");
        let flight = FlightRecorder::new(dir.path());
        (dir, flight)
    }

    #[test]
    fn attempts_snapshot_files_content_addressed_and_restore_them() {
        let (dir, flight) = recorder();
        std::fs::write(dir.path().join("a.txt"), "first\n").expect("write");
        let attempt = flight
            .record_attempt(
                "initial",
                &["a.txt".to_owned(), "new.txt".to_owned()],
                &[CheckRecord {
                    command: "cargo test".to_owned(),
                    exit_code: 0,
                    kind: "test".to_owned(),
                }],
            )
            .expect("record");
        assert_eq!(attempt.id, 1);
        assert_eq!(attempt.files.len(), 2);
        let a = attempt.files.iter().find(|file| file.path == "a.txt").expect("a");
        assert!(a.existed);
        assert_eq!(a.bytes, 6);
        assert_eq!(a.hash.len(), 64);
        assert!(a.hash.chars().all(|ch| ch.is_ascii_hexdigit()));
        let object = flight.dir().join("objects").join(&a.hash);
        assert_eq!(std::fs::read_to_string(object).expect("object"), "first\n");

        std::fs::write(dir.path().join("a.txt"), "changed\n").expect("write");
        std::fs::write(dir.path().join("new.txt"), "created\n").expect("write");
        let message = flight.restore_attempt(1).expect("restore");
        assert!(message.contains("2 file(s)"), "{message}");
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).expect("a"), "first\n");
        assert!(!dir.path().join("new.txt").exists(), "absent files are removed again");
    }

    #[test]
    fn identical_content_reuses_one_object_and_attempts_append() {
        let (dir, flight) = recorder();
        std::fs::write(dir.path().join("a.txt"), "same\n").expect("write");
        std::fs::write(dir.path().join("b.txt"), "same\n").expect("write");
        flight.record_attempt("one", &["a.txt".to_owned()], &[]).expect("one");
        flight.record_attempt("two", &["b.txt".to_owned()], &[]).expect("two");
        let attempts = flight.list_attempts();
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0].files[0].hash, attempts[1].files[0].hash);
        let objects: Vec<_> =
            std::fs::read_dir(flight.dir().join("objects")).expect("objects").flatten().collect();
        assert_eq!(objects.len(), 1, "content-addressed store keeps one copy");
        assert!(flight.render_attempts().contains("#2"));
    }

    #[test]
    fn compare_and_replay_report_file_and_check_differences() {
        let (dir, flight) = recorder();
        std::fs::write(dir.path().join("a.txt"), "one\n").expect("write");
        flight
            .record_attempt(
                "A",
                &["a.txt".to_owned()],
                &[CheckRecord {
                    command: "cargo test".to_owned(),
                    exit_code: 101,
                    kind: "test".to_owned(),
                }],
            )
            .expect("A");
        std::fs::write(dir.path().join("a.txt"), "two\n").expect("write");
        flight
            .record_attempt(
                "B",
                &["a.txt".to_owned()],
                &[CheckRecord {
                    command: "cargo test".to_owned(),
                    exit_code: 0,
                    kind: "test".to_owned(),
                }],
            )
            .expect("B");
        let comparison = flight.compare_attempts(1, 2).expect("compare");
        assert!(comparison.contains("a.txt: A"), "{comparison}");
        assert!(comparison.contains("A 1 (1 failed), B 1 (0 failed)"), "{comparison}");
        let replay = flight.replay_plan(1).expect("replay");
        assert!(replay.contains("cargo test (test exit 101)"), "{replay}");
        assert!(replay.contains("snapshot present"), "{replay}");
        assert!(replay.contains("No model call is needed"), "{replay}");
        let entered = flight.replay_plan(2).expect("replay");
        assert!(entered.contains("Failed checks: none"), "{entered}");
    }

    #[test]
    fn unsafe_paths_missing_attempts_and_corrupt_lines_are_handled() {
        let (_dir, flight) = recorder();
        for bad in ["", "../escape.txt", "/etc/passwd", "C:/Windows/x", "a/../../b"] {
            assert!(normalize_relative(bad).is_err(), "must reject {bad}");
            assert!(flight.record_attempt("x", &[bad.to_owned()], &[]).is_err());
        }
        assert!(flight.attempt(9).is_err());
        assert!(flight.restore_attempt(9).is_err());
        let flight_dir = flight.dir();
        std::fs::create_dir_all(&flight_dir).expect("dir");
        std::fs::write(flight_dir.join("attempts.jsonl"), "{ bad json\n").expect("write");
        assert!(flight.list_attempts().is_empty());
        assert!(flight.render_attempts().contains("No flight attempts"));
        assert_eq!(normalize_relative("src\\lib.rs").expect("ok"), "src/lib.rs");
    }
}
