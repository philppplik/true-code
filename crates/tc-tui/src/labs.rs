//! Pure helpers for the TUI Labs features.
//!
//! Kept free of ratatui and terminal state so every decision can be unit-tested:
//! fuzzy command matching, split-diff parsing and hunk application, worktree
//! parsing, error summarising and cost projection.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

/// A scored fuzzy match. Higher is better.
#[must_use]
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Some(0);
    }
    let haystack = candidate.to_ascii_lowercase();
    let mut score = 0_i32;
    let mut last: Option<usize> = None;
    let bytes = haystack.as_bytes();
    for ch in needle.chars() {
        let start = last.map_or(0, |index| index + 1);
        let found = haystack[start..].find(ch)? + start;
        score += 10;
        if Some(found.saturating_sub(1)) == last {
            score += 8;
        }
        if found == 0 {
            score += 12;
        } else if matches!(bytes.get(found.wrapping_sub(1)), Some(b' ' | b'/' | b'-' | b'_')) {
            score += 7;
        }
        last = Some(found);
    }
    if haystack.starts_with(&needle) {
        score += 25;
    }
    Some(score - i32::try_from(haystack.len()).unwrap_or(0) / 8)
}

/// Filters and ranks `(name, description)` entries by a fuzzy query.
#[must_use]
pub fn fuzzy_rank(query: &str, entries: &[(String, String)]) -> Vec<(String, String)> {
    let mut scored: Vec<(i32, usize, &(String, String))> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let name_score = fuzzy_score(query, &entry.0);
            let description_score = fuzzy_score(query, &entry.1).map(|value| value / 3);
            let best = match (name_score, description_score) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            }?;
            Some((best, index, entry))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, entry)| entry.clone()).collect()
}

/// One hunk of a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    /// Header text, e.g. `@@ -1,3 +1,4 @@`.
    pub header: String,
    /// 1-based starting line in the old file.
    pub old_start: usize,
    /// Number of old lines.
    pub old_count: usize,
    /// 1-based starting line in the new file.
    pub new_start: usize,
    /// Number of new lines.
    pub new_count: usize,
    /// Raw hunk lines, including their leading space, `+` or `-`.
    pub lines: Vec<String>,
}

impl DiffHunk {
    /// Old-side lines of the hunk, without diff markers.
    #[must_use]
    pub fn old_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .filter_map(|line| match line.chars().next() {
                Some(' ' | '-') => Some(line[1..].to_owned()),
                _ => None,
            })
            .collect()
    }

    /// New-side lines of the hunk, without diff markers.
    #[must_use]
    pub fn new_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .filter_map(|line| match line.chars().next() {
                Some(' ' | '+') => Some(line[1..].to_owned()),
                _ => None,
            })
            .collect()
    }

    /// A side-by-side view: old lines on the left, new lines on the right.
    #[must_use]
    pub fn side_by_side(&self) -> (Vec<String>, Vec<String>) {
        let mut left = Vec::new();
        let mut right = Vec::new();
        for line in &self.lines {
            match line.chars().next() {
                Some('-') => {
                    left.push(line[1..].to_owned());
                    right.push(String::new());
                }
                Some('+') => {
                    left.push(String::new());
                    right.push(line[1..].to_owned());
                }
                Some(' ') => {
                    left.push(line[1..].to_owned());
                    right.push(line[1..].to_owned());
                }
                _ => {}
            }
        }
        (left, right)
    }

    /// Added and removed line counts.
    #[must_use]
    pub fn changed_lines(&self) -> (usize, usize) {
        let added = self.lines.iter().filter(|line| line.starts_with('+')).count();
        let removed = self.lines.iter().filter(|line| line.starts_with('-')).count();
        (added, removed)
    }
}

/// All hunks for one file in a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFile {
    /// Display path (new path when present, else old path).
    pub path: String,
    /// Whether the file is newly created (`--- /dev/null`).
    pub created: bool,
    /// Whether the file is deleted (`+++ /dev/null`).
    pub deleted: bool,
    /// Hunks in order.
    pub hunks: Vec<DiffHunk>,
}

/// Parses a git-style unified diff into files and hunks.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn parse_unified_diff(text: &str) -> Vec<DiffFile> {
    let mut files: Vec<DiffFile> = Vec::new();
    let mut current: Option<DiffFile> = None;
    let mut old_path = String::new();
    let mut new_path = String::new();
    let mut current_hunk: Option<DiffHunk> = None;

    let flush_hunk = |current: &mut Option<DiffFile>, hunk: &mut Option<DiffHunk>| {
        if let (Some(file), Some(hunk)) = (current.as_mut(), hunk.take()) {
            file.hunks.push(hunk);
        }
    };

    for raw in text.lines() {
        if let Some(rest) = raw.strip_prefix("diff --git ") {
            flush_hunk(&mut current, &mut current_hunk);
            if let Some(file) = current.take()
                && !file.path.is_empty()
            {
                files.push(file);
            }
            old_path.clear();
            new_path.clear();
            let parts: Vec<&str> = rest.split_whitespace().collect();
            let path = parts.last().copied().unwrap_or("").trim_start_matches("b/").to_owned();
            old_path.clone_from(&path);
            new_path.clone_from(&path);
            continue;
        }
        if raw.starts_with("--- ") {
            flush_hunk(&mut current, &mut current_hunk);
            let value = raw.trim_start_matches("--- ").trim();
            let value = value.trim_start_matches("a/");
            if value == "/dev/null" {
                old_path.clear();
            } else {
                value.clone_into(&mut old_path);
            }
            if current.is_none() {
                current = Some(DiffFile {
                    path: String::new(),
                    created: false,
                    deleted: false,
                    hunks: Vec::new(),
                });
            }
            continue;
        }
        if raw.starts_with("+++ ") {
            let value = raw.trim_start_matches("+++ ").trim();
            let value = value.trim_start_matches("b/");
            let deleted = value == "/dev/null";
            if !deleted {
                value.clone_into(&mut new_path);
            }
            let created = old_path.is_empty();
            if current.is_none() {
                current =
                    Some(DiffFile { path: String::new(), created, deleted, hunks: Vec::new() });
            }
            if let Some(file) = current.as_mut() {
                file.path = if new_path.is_empty() { old_path.clone() } else { new_path.clone() };
                file.created = created;
                file.deleted = deleted;
            }
            continue;
        }
        if let Some(rest) = raw.strip_prefix("@@ ") {
            flush_hunk(&mut current, &mut current_hunk);
            if current.is_none() {
                current = Some(DiffFile {
                    path: if new_path.is_empty() { old_path.clone() } else { new_path.clone() },
                    created: false,
                    deleted: false,
                    hunks: Vec::new(),
                });
            }
            let end = rest.find(" @@").unwrap_or(rest.len());
            let header = format!("@@{}@@", &rest[..end]);
            let ranges = &rest[..end];
            let mut old_start = 0;
            let mut old_count = 1;
            let mut new_start = 0;
            let mut new_count = 1;
            for part in ranges.split_whitespace() {
                if let Some(value) = part.strip_prefix('-') {
                    let (start, count) = parse_range(value);
                    old_start = start;
                    old_count = count;
                } else if let Some(value) = part.strip_prefix('+') {
                    let (start, count) = parse_range(value);
                    new_start = start;
                    new_count = count;
                }
            }
            current_hunk = Some(DiffHunk {
                header,
                old_start,
                old_count,
                new_start,
                new_count,
                lines: Vec::new(),
            });
            continue;
        }
        if let Some(hunk) = current_hunk.as_mut() {
            if raw.starts_with("\\ No newline") {
                continue;
            }
            if raw.starts_with(' ') || raw.starts_with('+') || raw.starts_with('-') {
                hunk.lines.push(raw.to_owned());
            }
        }
    }
    flush_hunk(&mut current, &mut current_hunk);
    if let Some(file) = current
        && !file.path.is_empty()
    {
        files.push(file);
    }
    files.into_iter().filter(|file| !file.hunks.is_empty()).collect()
}

fn parse_range(value: &str) -> (usize, usize) {
    match value.split_once(',') {
        Some((start, count)) => (start.parse().unwrap_or(0), count.parse().unwrap_or(1)),
        None => (value.parse().unwrap_or(0), 1),
    }
}

/// Applies only the accepted hunks of `file` to `original`.
///
/// Rejected hunks stay untouched. Returns an error when an accepted hunk does
/// not match the file (the file changed since the diff was taken).
pub fn apply_hunks(original: &str, file: &DiffFile, accepted: &[bool]) -> Result<String, String> {
    if file.deleted {
        let all = !file.hunks.is_empty()
            && file.hunks.iter().enumerate().all(|(index, _)| accepted.get(index) == Some(&true));
        return if all {
            Ok(String::new())
        } else {
            Err("file deletion needs all hunks accepted".to_owned())
        };
    }
    let had_trailing = original.ends_with('\n');
    let mut lines: Vec<String> = original.lines().map(str::to_owned).collect();
    let mut offset: isize = 0;
    for (index, hunk) in file.hunks.iter().enumerate() {
        if accepted.get(index) != Some(&true) {
            continue;
        }
        let old = hunk.old_lines();
        let new = hunk.new_lines();
        let start = if hunk.old_start == 0 { 0 } else { hunk.old_start - 1 };
        let index = isize::try_from(start).unwrap_or(0) + offset;
        if index < 0 {
            return Err(format!("hunk {} starts before the file", hunk.header));
        }
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        if at + old.len() > lines.len() {
            return Err(format!("hunk {} does not fit the file", hunk.header));
        }
        if lines[at..at + old.len()] != old[..] {
            return Err(format!("hunk {} does not match the current file", hunk.header));
        }
        lines.splice(at..at + old.len(), new.iter().cloned());
        offset += isize::try_from(new.len()).unwrap_or(0) - isize::try_from(old.len()).unwrap_or(0);
    }
    let mut out = lines.join("\n");
    if had_trailing && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

/// Turns a proposed `FileDiff` text (hunks separated by `…`) into pseudo hunks.
#[must_use]
pub fn hunks_from_file_diff(text: &str) -> Vec<DiffHunk> {
    let mut hunks = Vec::new();
    let mut lines = Vec::new();
    for raw in text.lines() {
        if raw.starts_with('…') {
            if !lines.is_empty() {
                hunks.push(DiffHunk {
                    header: format!("hunk {}", hunks.len() + 1),
                    old_start: 1,
                    old_count: 0,
                    new_start: 1,
                    new_count: 0,
                    lines: std::mem::take(&mut lines),
                });
            }
        } else if raw.starts_with(' ') || raw.starts_with('+') || raw.starts_with('-') {
            lines.push(raw.to_owned());
        }
    }
    if !lines.is_empty() {
        hunks.push(DiffHunk {
            header: format!("hunk {}", hunks.len() + 1),
            old_start: 1,
            old_count: 0,
            new_start: 1,
            new_count: 0,
            lines,
        });
    }
    hunks
}

/// Resolves a diff path inside `root`, refusing absolute paths and `..`.
pub fn safe_diff_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let raw = relative.trim();
    if raw.is_empty() || raw.contains('\0') {
        return Err("empty or invalid path in diff".to_owned());
    }
    if raw.contains('\\') {
        return Err(format!("diff path `{raw}` contains a backslash"));
    }
    let path = Path::new(raw);
    if path.is_absolute()
        || raw.starts_with('/')
        || (raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':')
    {
        return Err(format!("diff path `{raw}` is absolute"));
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_) | Component::CurDir) {
            return Err(format!("diff path `{raw}` escapes the workspace"));
        }
    }
    Ok(root.join(path))
}

/// One worktree row shown by the switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    /// Absolute path as reported by git.
    pub path: String,
    /// Branch name (`detached` when HEAD is detached).
    pub branch: String,
    /// Whether the worktree has uncommitted changes.
    pub dirty: bool,
    /// Last commit date, if reported.
    pub last_activity: String,
    /// Session cost shown beside the worktree.
    pub cost: String,
}

/// Parses `git worktree list --porcelain` output.
#[must_use]
pub fn parse_worktrees(porcelain: &str, dirty: &[(String, bool)]) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    let mut path = String::new();
    let mut branch = String::from("detached");
    let mut activity = String::new();
    let flush = |entries: &mut Vec<WorktreeEntry>,
                 path: &mut String,
                 branch: &mut String,
                 activity: &mut String| {
        if path.is_empty() {
            return;
        }
        let is_dirty =
            dirty.iter().find(|(candidate, _)| candidate == path).is_some_and(|(_, dirty)| *dirty);
        entries.push(WorktreeEntry {
            path: std::mem::take(path),
            branch: std::mem::take(branch),
            dirty: is_dirty,
            last_activity: std::mem::take(activity),
            cost: String::from("—"),
        });
        *branch = String::from("detached");
    };
    for line in porcelain.lines() {
        if line.trim().is_empty() {
            flush(&mut entries, &mut path, &mut branch, &mut activity);
        } else if let Some(value) = line.strip_prefix("worktree ") {
            value.trim().clone_into(&mut path);
        } else if let Some(value) = line.strip_prefix("branch ") {
            let value = value.trim();
            value.strip_prefix("refs/heads/").unwrap_or(value).clone_into(&mut branch);
        } else if let Some(value) = line.strip_prefix("HEAD ") {
            activity = value.chars().take(8).collect();
        }
    }
    flush(&mut entries, &mut path, &mut branch, &mut activity);
    entries
}

/// Formats the worktree switcher list.
#[must_use]
pub fn format_worktrees(entries: &[WorktreeEntry], selected: usize, ascii: bool) -> String {
    if entries.is_empty() {
        return "No git worktrees found in this folder.".to_owned();
    }
    let mut out = String::from("Git worktrees (Enter switches the working context):\n\n");
    for (index, entry) in entries.iter().enumerate() {
        let marker = if index == selected { if ascii { ">" } else { "▸" } } else { " " };
        let dirty = if entry.dirty { "dirty" } else { "clean" };
        let _ = writeln!(
            out,
            "{marker} [{}] {}  ({dirty})  last: {}",
            index + 1,
            entry.path,
            if entry.last_activity.is_empty() { "—" } else { &entry.last_activity }
        );
        let _ = writeln!(out, "    branch: {}  cost: {}", entry.branch, entry.cost);
    }
    out
}

/// Parsed error triage used by the inline error drawer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ErrorSummary {
    /// First error-looking line, clipped.
    pub first_error: String,
    /// Likely `file:line` locations found in the text.
    pub locations: Vec<String>,
}

/// Extracts the first error line and likely `file:line` locations from output.
#[must_use]
pub fn parse_error_output(text: &str) -> ErrorSummary {
    let mut first_error = String::new();
    let mut locations: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if first_error.is_empty() {
            let lower = line.to_ascii_lowercase();
            if lower.contains("error")
                || lower.contains("failed")
                || lower.contains("panicked")
                || lower.starts_with("e0")
            {
                first_error = line.chars().take(200).collect();
            }
        }
        for token in
            line.split(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ')' | '[' | ']' | ','))
        {
            let token =
                token.trim_matches(|ch: char| ch == '"' || ch == '`' || ch == '\'' || ch == ':');
            let parts: Vec<&str> = token.split(':').collect();
            if parts.len() >= 2
                && parts[0].chars().any(|ch| ch == '.' || ch == '/' || ch == '\\')
                && let Some(line_no) = parts[1..]
                    .iter()
                    .find(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
            {
                let rendered = format!("{}:{line_no}", parts[0]);
                if !locations.contains(&rendered) {
                    locations.push(rendered);
                    if locations.len() >= 8 {
                        break;
                    }
                }
            }
        }
    }
    ErrorSummary { first_error, locations }
}

/// Estimated session total based on the average cost of turns so far.
#[must_use]
pub fn projected_cost(spent: f64, turn_costs: &[f64], horizon_turns: usize) -> Option<f64> {
    if turn_costs.is_empty() {
        return None;
    }
    let total: f64 = turn_costs.iter().sum();
    let average = total / f64::from(u32::try_from(turn_costs.len()).unwrap_or(u32::MAX));
    Some(spent + average * f64::from(u32::try_from(horizon_turns).unwrap_or(3)))
}

/// Groups approval/task labels by task name while keeping first-seen order.
#[must_use]
pub fn group_by_task(items: &[(String, String)]) -> BTreeMap<String, Vec<String>> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (task, label) in items {
        groups
            .entry(if task.trim().is_empty() { "current task".to_owned() } else { task.clone() })
            .or_default()
            .push(label.clone());
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_matching_ranks_prefix_and_subsequence_matches() {
        let entries = vec![
            ("/settings".to_owned(), "themes and chat settings".to_owned()),
            ("/status".to_owned(), "model and cost at a glance".to_owned()),
            ("/sessions".to_owned(), "list saved sessions".to_owned()),
        ];
        let ranked = fuzzy_rank("set", &entries);
        assert_eq!(ranked.first().map(|entry| entry.0.as_str()), Some("/settings"));
        assert_eq!(fuzzy_rank("zzz", &entries).len(), 0);
        assert!(fuzzy_score("stg", "/settings").is_some());
        assert!(fuzzy_score("stg", "/settings") > fuzzy_score("stg", "/status"));
    }

    #[test]
    fn unified_diff_parses_and_applies_only_accepted_hunks() {
        let original = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n";
        let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n@@ -6,3 +6,3 @@\n six\n-seven\n+SEVEN\n eight\n";
        let files = parse_unified_diff(diff);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "a.txt");
        assert_eq!(files[0].hunks.len(), 2);
        let (left, right) = files[0].hunks[0].side_by_side();
        assert!(left.contains(&"two".to_owned()));
        assert!(right.contains(&"TWO".to_owned()));

        let first_only = apply_hunks(original, &files[0], &[true, false]).expect("apply first");
        assert!(first_only.contains("TWO"));
        assert!(first_only.contains("seven"), "rejected hunk must stay unchanged");
        assert!(!first_only.contains("SEVEN"));

        let none = apply_hunks(original, &files[0], &[false, false]).expect("apply none");
        assert_eq!(none, original);

        let both = apply_hunks(original, &files[0], &[true, true]).expect("apply both");
        assert!(both.contains("SEVEN"));
    }

    #[test]
    fn rejected_hunk_does_not_require_matching_context() {
        let original = "one\ntwo\nthree\n";
        let diff = "--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n@@ -9,1 +9,1 @@\n-missing\n+NEW\n";
        let files = parse_unified_diff(diff);
        let applied = apply_hunks(original, &files[0], &[true, false]).expect("skip bad hunk");
        assert_eq!(applied, "one\nTWO\nthree\n");
    }

    #[test]
    fn diff_paths_cannot_escape_the_workspace() {
        let root = Path::new("/workspace");
        assert!(safe_diff_path(root, "src/lib.rs").is_ok());
        assert!(safe_diff_path(root, "../outside").is_err());
        assert!(safe_diff_path(root, "/etc/passwd").is_err());
        assert!(safe_diff_path(root, "C:\\temp\\x").is_err());
    }

    #[test]
    fn proposed_file_diff_hunks_are_split_at_ellipsis() {
        let text = " ctx\n-old\n+new\n…\n second\n-third\n+THIRD\n";
        let hunks = hunks_from_file_diff(text);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].changed_lines(), (1, 1));
        assert_eq!(hunks[1].old_lines(), vec!["second".to_owned(), "third".to_owned()]);
    }

    #[test]
    fn worktree_porcelain_is_parsed_with_dirty_state() {
        let porcelain = "worktree /repo\nHEAD 1234567890abcdef\nbranch refs/heads/main\n\nworktree /repo-task\nHEAD abcdef1234567890\nbranch refs/heads/task/x\n\n";
        let entries = parse_worktrees(porcelain, &[("/repo-task".to_owned(), true)]);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].branch, "main");
        assert!(!entries[0].dirty);
        assert_eq!(entries[1].branch, "task/x");
        assert!(entries[1].dirty);
        assert!(format_worktrees(&entries, 1, true).contains("branch: task/x"));
    }

    #[test]
    fn error_output_extracts_headline_and_locations() {
        let summary = parse_error_output(
            "running tests\nsrc/lib.rs:12:5: error[E0425]: cannot find value `x`\nmore detail\ntests/a.rs:4 failed\n",
        );
        assert!(summary.first_error.contains("E0425"));
        assert!(summary.locations.contains(&"src/lib.rs:12".to_owned()));
        assert!(summary.locations.contains(&"tests/a.rs:4".to_owned()));
    }

    #[test]
    fn cost_projection_is_labelled_and_average_based() {
        assert_eq!(projected_cost(1.0, &[], 3), None);
        let projected = projected_cost(1.0, &[0.1, 0.3], 3).expect("projected");
        assert!((projected - 1.6).abs() < 1e-9, "unexpected {projected}");
    }

    #[test]
    fn approvals_group_by_task_in_order() {
        let groups = group_by_task(&[
            ("task a".to_owned(), "edit a".to_owned()),
            ("task a".to_owned(), "shell a".to_owned()),
            (String::new(), "edit b".to_owned()),
        ]);
        assert_eq!(groups["task a"].len(), 2);
        assert!(groups.contains_key("current task"));
    }
}
