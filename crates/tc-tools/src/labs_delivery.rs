//! Deterministic delivery and UI helpers for the second Labs wave.
//!
//! Everything here is pure local logic with no provider calls. UI and CLI
//! integration remain thin wrappers around these tested building blocks.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// One unified-diff hunk belonging to one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    /// File path relative to the repository (without `a/` or `b/`).
    pub file: String,
    /// Old start line (1-based; 0 for an empty file).
    pub old_start: usize,
    /// Old line count.
    pub old_lines: usize,
    /// New start line (1-based; 0 for an empty file).
    pub new_start: usize,
    /// New line count.
    pub new_lines: usize,
    /// Full `@@ ... @@` header line.
    pub header: String,
    /// Raw hunk lines including the leading ` `, `-`, `+` or `\` marker.
    pub lines: Vec<String>,
}

fn strip_cr(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

fn clean_diff_path(raw: &str) -> Option<String> {
    let path = raw.trim().split('\t').next().unwrap_or("").trim();
    if path.is_empty() || path == "/dev/null" {
        return None;
    }
    let unquoted = path.trim_matches('"');
    let without_prefix =
        unquoted.strip_prefix("a/").or_else(|| unquoted.strip_prefix("b/")).unwrap_or(unquoted);
    if without_prefix.is_empty() { None } else { Some(without_prefix.replace('\\', "/")) }
}

fn parse_range(raw: &str) -> Option<(usize, usize)> {
    let raw = raw.trim_start_matches('-').trim_start_matches('+');
    let mut parts = raw.split(',');
    let start = parts.next()?.parse().ok()?;
    let count = match parts.next() {
        Some(value) => value.parse().ok()?,
        None => 1,
    };
    Some((start, count))
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize, usize, usize)> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let (old_raw, new_raw) = ranges.split_once(' ')?;
    let (old_start, old_lines) = parse_range(old_raw)?;
    let (new_start, new_lines) = parse_range(new_raw)?;
    Some((old_start, old_lines, new_start, new_lines))
}

/// Splits a unified diff (for example `git diff` output) into hunks.
#[must_use]
pub fn split_unified_diff(diff: &str) -> Vec<DiffHunk> {
    let mut hunks: Vec<DiffHunk> = Vec::new();
    let mut file: Option<String> = None;
    let mut current: Option<DiffHunk> = None;

    let flush = |current: &mut Option<DiffHunk>, hunks: &mut Vec<DiffHunk>| {
        if let Some(hunk) = current.take() {
            hunks.push(hunk);
        }
    };

    for raw_line in diff.split('\n') {
        let line = strip_cr(raw_line);
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush(&mut current, &mut hunks);
            let mut tokens = rest.split_whitespace();
            let _old = tokens.next();
            file = tokens.next().and_then(clean_diff_path);
            continue;
        }
        if let Some(rest) = line.strip_prefix("--- ") {
            flush(&mut current, &mut hunks);
            if let Some(path) = clean_diff_path(rest) {
                file = Some(path);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("+++ ") {
            flush(&mut current, &mut hunks);
            if let Some(path) = clean_diff_path(rest) {
                file = Some(path);
            }
            continue;
        }
        if line.starts_with("@@ ") {
            flush(&mut current, &mut hunks);
            if let Some((old_start, old_lines, new_start, new_lines)) = parse_hunk_header(line) {
                current = Some(DiffHunk {
                    file: file.clone().unwrap_or_else(|| "<unknown>".to_owned()),
                    old_start,
                    old_lines,
                    new_start,
                    new_lines,
                    header: line.to_owned(),
                    lines: Vec::new(),
                });
            }
            continue;
        }
        if line.starts_with("index ")
            || line.starts_with("new file mode")
            || line.starts_with("deleted file mode")
            || line.starts_with("similarity index")
            || line.starts_with("rename from")
            || line.starts_with("rename to")
            || line.starts_with("Binary files ")
        {
            continue;
        }
        if let Some(hunk) = current.as_mut()
            && (line.starts_with(' ')
                || line.starts_with('+')
                || line.starts_with('-')
                || line.starts_with('\\'))
        {
            hunk.lines.push(line.to_owned());
        }
    }
    flush(&mut current, &mut hunks);
    hunks
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else if max_chars == 1 {
        "…".to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn flush_side_pairs(
    left: &mut Vec<String>,
    right: &mut Vec<String>,
    deletions: &mut Vec<String>,
    additions: &mut Vec<String>,
    side_width: usize,
) {
    let rows = deletions.len().max(additions.len());
    for index in 0..rows {
        let left_text = deletions.get(index).map_or_else(
            || "  ".to_owned(),
            |line| format!("- {}", clip_chars(line, side_width.saturating_sub(2))),
        );
        let right_text = additions.get(index).map_or_else(
            || "  ".to_owned(),
            |line| format!("+ {}", clip_chars(line, side_width.saturating_sub(2))),
        );
        left.push(left_text);
        right.push(right_text);
    }
    deletions.clear();
    additions.clear();
}

/// Renders one hunk side by side: old/left lines and new/right lines.
///
/// `width` is the total terminal width; each side receives roughly half.
#[must_use]
pub fn render_side_by_side(hunk: &DiffHunk, width: usize) -> (Vec<String>, Vec<String>) {
    let side_width = (width.saturating_sub(3) / 2).max(8);
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut deletions: Vec<String> = Vec::new();
    let mut additions: Vec<String> = Vec::new();

    for line in &hunk.lines {
        let mut chars = line.chars();
        let Some(marker) = chars.next() else {
            continue;
        };
        let content = chars.as_str();
        match marker {
            '-' => deletions.push(content.to_owned()),
            '+' => additions.push(content.to_owned()),
            ' ' => {
                flush_side_pairs(&mut left, &mut right, &mut deletions, &mut additions, side_width);
                let text = clip_chars(content, side_width.saturating_sub(2));
                left.push(format!("  {text}"));
                right.push(format!("  {text}"));
            }
            _ => {}
        }
    }
    flush_side_pairs(&mut left, &mut right, &mut deletions, &mut additions, side_width);
    (left, right)
}

/// Summarises risk that remains after per-hunk review decisions.
#[must_use]
pub fn remaining_risk_summary(hunks: &[DiffHunk], accepted: &[bool]) -> String {
    if hunks.is_empty() {
        return "No diff hunks to review.".to_owned();
    }
    if accepted.len() != hunks.len() {
        return format!(
            "Selection mismatch: {} hunk(s), {} decision(s). Treat the diff as unreviewed and do not apply it.",
            hunks.len(),
            accepted.len()
        );
    }
    let rejected: Vec<usize> = accepted
        .iter()
        .enumerate()
        .filter_map(|(index, accepted)| (!accepted).then_some(index))
        .collect();
    if rejected.is_empty() {
        let files: BTreeSet<&str> = hunks.iter().map(|hunk| hunk.file.as_str()).collect();
        let list = files.into_iter().collect::<Vec<_>>().join(", ");
        return format!(
            "All {} hunk(s) accepted across file(s): {}. Review still depends on the real checks.",
            hunks.len(),
            list
        );
    }
    let files: BTreeSet<&str> = hunks
        .iter()
        .enumerate()
        .filter(|(index, _)| !accepted.get(*index).copied().unwrap_or(false))
        .map(|(_, hunk)| hunk.file.as_str())
        .collect();
    format!(
        "{} of {} hunk(s) rejected and remain unapplied (hunks {}); review risk in: {}.",
        rejected.len(),
        hunks.len(),
        rejected.iter().map(|index| (index + 1).to_string()).collect::<Vec<_>>().join(", "),
        files.into_iter().collect::<Vec<_>>().join(", ")
    )
}

fn hunk_old_new(hunk: &DiffHunk) -> Result<(Vec<String>, Vec<String>), String> {
    let mut old_lines = Vec::new();
    let mut new_lines = Vec::new();
    for line in &hunk.lines {
        let mut chars = line.chars();
        let Some(marker) = chars.next() else {
            continue;
        };
        let content = chars.as_str().to_owned();
        match marker {
            ' ' => {
                old_lines.push(content.clone());
                new_lines.push(content);
            }
            '-' => old_lines.push(content),
            '+' => new_lines.push(content),
            '\\' => {}
            other => {
                return Err(format!(
                    "{}: unsupported diff line marker `{other}` in hunk {}",
                    hunk.file, hunk.header
                ));
            }
        }
    }
    if old_lines.len() != hunk.old_lines || new_lines.len() != hunk.new_lines {
        return Err(format!(
            "{}: hunk header counts ({} old, {} new) do not match its lines ({} old, {} new)",
            hunk.file,
            hunk.old_lines,
            hunk.new_lines,
            old_lines.len(),
            new_lines.len()
        ));
    }
    Ok((old_lines, new_lines))
}

/// Applies only the selected hunks to `original` file content.
///
/// Rejected hunks stay untouched. The whole operation fails safely when the
/// patch does not match `original`, before any changed text is returned.
pub fn apply_selected_hunks(
    original: &str,
    diff: &str,
    selected: &[bool],
) -> Result<String, String> {
    let hunks = split_unified_diff(diff);
    if hunks.is_empty() {
        return Err("the diff contains no hunks".to_owned());
    }
    if selected.len() != hunks.len() {
        return Err(format!(
            "expected {} selection(s) for {} hunk(s), got {}",
            hunks.len(),
            hunks.len(),
            selected.len()
        ));
    }
    let files: BTreeSet<&str> =
        hunks.iter().map(|hunk| hunk.file.as_str()).filter(|file| *file != "<unknown>").collect();
    if files.len() > 1 {
        return Err(format!(
            "diff touches multiple files ({}); apply one file at a time",
            files.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    let had_final_newline = original.ends_with('\n');
    let body = original.strip_suffix('\n').unwrap_or(original);
    let original_lines: Vec<&str> =
        if original.is_empty() { Vec::new() } else { body.split('\n').collect() };

    let mut output: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    for (index, hunk) in hunks.iter().enumerate() {
        let (old_lines, new_lines) = hunk_old_new(hunk)?;
        let target = if hunk.old_start == 0 { 0 } else { hunk.old_start - 1 };
        if target < cursor || target > original_lines.len() {
            return Err(format!(
                "{}: hunk {} starts at old line {} which is outside the previous position or file ({} lines)",
                hunk.file,
                index + 1,
                hunk.old_start,
                original_lines.len()
            ));
        }
        output.extend(original_lines[cursor..target].iter().map(|line| (*line).to_owned()));

        let end = target
            .checked_add(old_lines.len())
            .filter(|end| *end <= original_lines.len())
            .ok_or_else(|| {
                format!(
                    "{}: hunk {} needs old lines {}..{} but the file has {} lines",
                    hunk.file,
                    index + 1,
                    target + 1,
                    target + old_lines.len(),
                    original_lines.len()
                )
            })?;
        for (offset, expected) in old_lines.iter().enumerate() {
            let actual = strip_cr(original_lines[target + offset]);
            if actual != expected {
                return Err(format!(
                    "{}: hunk {} does not match the original at line {}: expected `{}`, found `{}`",
                    hunk.file,
                    index + 1,
                    target + offset + 1,
                    clip_chars(expected, 80),
                    clip_chars(actual, 80)
                ));
            }
        }

        if selected[index] {
            output.extend(new_lines);
        } else {
            output.extend(original_lines[target..end].iter().map(|line| (*line).to_owned()));
        }
        cursor = end;
    }
    output.extend(original_lines[cursor..].iter().map(|line| (*line).to_owned()));

    let no_newline_marker = hunks
        .iter()
        .rev()
        .flat_map(|hunk| hunk.lines.iter().rev())
        .take_while(|line| {
            !line.starts_with(' ') && !line.starts_with('+') && !line.starts_with('-')
        })
        .any(|line| line.starts_with('\\'));
    let final_newline = if original.is_empty() {
        !output.is_empty() && !no_newline_marker
    } else {
        had_final_newline && !no_newline_marker
    };
    let mut result = output.join("\n");
    if final_newline && !result.is_empty() {
        result.push('\n');
    }
    Ok(result)
}

/// Scores a fuzzy subsequence match; higher is better.
///
/// Returns `None` when any query character is missing. An empty query scores 0.
#[must_use]
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    let candidate_lower = candidate.to_lowercase();
    let query_chars: Vec<char> = query.chars().collect();
    let candidate_chars: Vec<char> = candidate_lower.chars().collect();
    let mut query_index = 0usize;
    let mut score = 0i32;
    let mut previous_match: Option<usize> = None;

    for (index, ch) in candidate_chars.iter().enumerate() {
        if query_index >= query_chars.len() {
            break;
        }
        if *ch != query_chars[query_index] {
            continue;
        }
        score += 10;
        if index == 0 {
            score += 30;
        } else {
            let previous = candidate_chars[index - 1];
            if matches!(previous, ' ' | '-' | '_' | '/' | ':' | '.') {
                score += 20;
            }
        }
        if let Some(last) = previous_match {
            if index == last + 1 {
                score += 15;
            } else {
                score -= i32::try_from(index - last - 1).unwrap_or(i32::MAX / 2).min(30);
            }
        }
        previous_match = Some(index);
        query_index += 1;
    }
    if query_index == query_chars.len() { Some(score) } else { None }
}

/// Filters and ranks `(id, description)` items with the fuzzy matcher.
///
/// An empty query preserves the input order.
#[must_use]
pub fn filter_commands(query: &str, items: &[(String, String)]) -> Vec<(String, String)> {
    if query.trim().is_empty() {
        return items.to_vec();
    }
    let mut scored: Vec<(usize, i32, &(String, String))> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let against_id = fuzzy_score(query, &item.0);
            let against_all = fuzzy_score(query, &format!("{} {}", item.0, item.1));
            let score = match (against_id, against_all) {
                (Some(id_score), Some(all_score)) => id_score.max(all_score),
                (Some(score), None) | (None, Some(score)) => score,
                (None, None) => return None,
            };
            Some((index, score, item))
        })
        .collect();
    scored.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    scored.into_iter().map(|(_, _, item)| item.clone()).collect()
}

/// One queued approval in a task group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedApproval {
    /// Tool-call id.
    pub id: String,
    /// One-line effect summary.
    pub summary: String,
}

/// Approvals grouped under their task label, in first-seen order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalGroup {
    /// Task or plan label assigned by the caller.
    pub task: String,
    /// Approvals in dependency order; each needs its own decision.
    pub approvals: Vec<QueuedApproval>,
}

/// Groups `(id, task_label, summary)` tuples by task without reordering them.
///
/// There is deliberately no bulk approve-all operation: write and execute
/// effects still require individual decisions.
#[must_use]
pub fn group_approvals_by_task(approvals: &[(String, String, String)]) -> Vec<ApprovalGroup> {
    let mut groups: Vec<ApprovalGroup> = Vec::new();
    let mut index_by_task: HashMap<String, usize> = HashMap::new();
    for (id, task, summary) in approvals {
        let label = if task.trim().is_empty() { "Ungrouped" } else { task.trim() }.to_owned();
        let position = if let Some(position) = index_by_task.get(&label) {
            *position
        } else {
            let position = groups.len();
            groups.push(ApprovalGroup { task: label.clone(), approvals: Vec::new() });
            index_by_task.insert(label, position);
            position
        };
        groups[position]
            .approvals
            .push(QueuedApproval { id: id.clone(), summary: summary.clone() });
    }
    groups
}

/// Projects total session spend at the current average rate.
///
/// `planned_turns` counts further turns expected from now. The result is an
/// estimate only and never changes a configured limit.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn project_session_cost(spent_usd: f64, turns: usize, planned_turns: usize) -> f64 {
    if !spent_usd.is_finite() || spent_usd <= 0.0 {
        return 0.0;
    }
    if turns == 0 {
        return spent_usd;
    }
    let average = spent_usd / turns as f64;
    spent_usd + average * planned_turns as f64
}

/// Renders a compact per-turn cost strip with at most `width` characters.
#[must_use]
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn cost_bar(per_turn_usd: &[f64], width: usize) -> String {
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if per_turn_usd.is_empty() || width == 0 {
        return String::new();
    }
    let clean: Vec<f64> = per_turn_usd
        .iter()
        .map(|value| if value.is_finite() && *value > 0.0 { *value } else { 0.0 })
        .collect();
    let max_cost = clean.iter().copied().fold(0.0_f64, f64::max);
    let columns = clean.len().min(width);
    let mut out = String::with_capacity(columns * 3);
    for column in 0..columns {
        let start = column * clean.len() / columns;
        let end = ((column + 1) * clean.len() / columns).max(start + 1).min(clean.len());
        let bucket_max = clean[start..end].iter().copied().fold(0.0_f64, f64::max);
        if max_cost <= 0.0 || bucket_max <= 0.0 {
            out.push(' ');
        } else {
            let normalized = (bucket_max / max_cost).clamp(0.0, 1.0);
            let index =
                ((normalized * (LEVELS.len() - 1) as f64).round() as usize).min(LEVELS.len() - 1);
            out.push(LEVELS[index]);
        }
    }
    out
}

/// Parsed shape of a compiler or test failure output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ErrorExplanation {
    /// First error-like line, truncated for display.
    pub first_error: Option<String>,
    /// Bounded, deduplicated `file:line` locations found in the output.
    pub locations: Vec<(String, usize)>,
    /// Single-line headline shown in the drawer title.
    pub headline: String,
}

fn error_location_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(
            r"([A-Za-z0-9_./\\-]+\.(?:rs|ts|tsx|js|jsx|mjs|cjs|py|go|java|kt|rb|cs|cpp|cc|c|h|hpp|swift|php|md|toml|json|ya?ml)):(\d+)(?::\d+)?",
        )
        .expect("error location pattern")
    })
}

/// Extracts the first failure and likely `file:line` locations from output.
#[must_use]
pub fn explain_error_output(output: &str) -> ErrorExplanation {
    let mut first_error: Option<String> = None;
    let mut headline = String::new();
    let mut locations: Vec<(String, usize)> = Vec::new();
    let mut seen: BTreeSet<(String, usize)> = BTreeSet::new();

    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let flagged = lower.contains("error")
            || lower.contains("failed")
            || lower.contains("failure")
            || lower.contains("panicked")
            || lower.contains("exception");
        if first_error.is_none() && flagged {
            first_error = Some(clip_chars(line, 240));
        }
        if headline.is_empty() && flagged {
            headline = clip_chars(line, 160);
        }
        if lower.starts_with("http://") || lower.starts_with("https://") {
            continue;
        }
        for captures in error_location_pattern().captures_iter(line) {
            if locations.len() >= 20 {
                break;
            }
            let Some(path) = captures.get(1) else {
                continue;
            };
            let Some(number) = captures.get(2) else {
                continue;
            };
            let Ok(line_number) = number.as_str().parse::<usize>() else {
                continue;
            };
            let normalized = path.as_str().replace('\\', "/");
            if seen.insert((normalized.clone(), line_number)) {
                locations.push((normalized, line_number));
            }
        }
        if locations.len() >= 20 && first_error.is_some() && !headline.is_empty() {
            break;
        }
    }
    if headline.is_empty() {
        headline = output
            .lines()
            .find(|line| !line.trim().is_empty())
            .map_or_else(|| "No error output".to_owned(), |line| clip_chars(line.trim(), 160));
    }
    if first_error.is_none() {
        first_error = Some(headline.clone());
    }
    ErrorExplanation { first_error, locations, headline }
}

const WORKTREES_DIR: &str = ".truecode/worktrees";

/// Metadata for one managed task worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskWorktree {
    /// Validated task slug.
    pub name: String,
    /// Branch created for this task (`task/<slug>`).
    pub branch: String,
    /// Path relative to the repository root.
    pub path: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// Current lifecycle state (`active`).
    pub status: String,
}

fn validate_slug(slug: &str) -> Result<(), String> {
    let slug = slug.trim();
    if slug.is_empty() || slug.len() > 48 {
        return Err("task name must be 1 to 48 characters".to_owned());
    }
    if !slug.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
        return Err(format!("task name `{slug}` may only contain letters, digits, '-' and '_'"));
    }
    if slug.starts_with('-') {
        return Err(format!("task name `{slug}` must not start with '-'"));
    }
    Ok(())
}

fn task_worktree_dir(root: &Path, slug: &str) -> PathBuf {
    root.join(".truecode").join("worktrees").join(slug)
}

fn task_metadata_path(root: &Path, slug: &str) -> PathBuf {
    root.join(".truecode").join("worktrees").join(format!("{slug}.json"))
}

fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|err| format!("cannot run git: {err}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            if detail.is_empty() { "unknown error" } else { detail }
        ))
    }
}

/// Creates a managed branch `task/<slug>` and worktree under `.truecode/worktrees/`.
pub fn start_task_worktree(root: &Path, slug: &str) -> Result<TaskWorktree, String> {
    let slug = slug.trim();
    validate_slug(slug)?;
    if !root.is_dir() {
        return Err(format!("project root {} is not a directory", root.display()));
    }
    if task_metadata_path(root, slug).exists() || task_worktree_dir(root, slug).exists() {
        return Err(format!("task worktree `{slug}` already exists"));
    }
    let inside = run_git(root, &["rev-parse", "--is-inside-work-tree"])?;
    if inside != "true" {
        return Err(format!("{} is not a git worktree", root.display()));
    }
    if !root.join(".git").exists() {
        return Err(format!("{} is not the top level of a git repository", root.display()));
    }
    std::fs::create_dir_all(root.join(WORKTREES_DIR))
        .map_err(|err| format!("cannot create {WORKTREES_DIR}: {err}"))?;
    let relative = format!("{WORKTREES_DIR}/{slug}");
    let absolute = task_worktree_dir(root, slug);
    let branch = format!("task/{slug}");
    let exists = run_git(root, &["branch", "--list", &branch])?;
    if !exists.is_empty() {
        return Err(format!("branch `{branch}` already exists"));
    }
    let absolute_text =
        absolute.to_str().ok_or_else(|| "worktree path is not valid UTF-8".to_owned())?;
    run_git(root, &["worktree", "add", "-b", &branch, absolute_text, "HEAD"]).inspect_err(
        |_| {
            let _ = std::fs::remove_dir_all(&absolute);
        },
    )?;
    let task = TaskWorktree {
        name: slug.to_owned(),
        branch,
        path: relative,
        created_at: chrono::Utc::now().to_rfc3339(),
        status: "active".to_owned(),
    };
    let metadata = task_metadata_path(root, slug);
    if let Some(parent) = metadata.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create task metadata folder: {err}"))?;
    }
    let body = serde_json::to_string_pretty(&task)
        .map_err(|err| format!("cannot encode task metadata: {err}"))?;
    std::fs::write(&metadata, format!("{body}\n"))
        .map_err(|err| format!("cannot write {}: {err}", metadata.display()))?;
    Ok(task)
}

/// Lists managed task worktree metadata files, sorted by task name.
#[must_use]
pub fn list_task_worktrees(root: &Path) -> Vec<TaskWorktree> {
    let Ok(read) = std::fs::read_dir(root.join(".truecode").join("worktrees")) else {
        return Vec::new();
    };
    let mut tasks: Vec<TaskWorktree> = read
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
        .filter_map(|path| {
            let raw = std::fs::read_to_string(path).ok()?;
            serde_json::from_str::<TaskWorktree>(&raw).ok()
        })
        .collect();
    tasks.sort_by(|left, right| left.name.cmp(&right.name));
    tasks
}

/// Removes a task worktree, never its branch.
///
/// Without `force`, dirty worktrees are refused by git. The branch `task/<slug>`
/// survives so committed work is never lost automatically.
pub fn finish_task_worktree(root: &Path, slug: &str, force: bool) -> Result<(), String> {
    let slug = slug.trim();
    validate_slug(slug)?;
    if !task_metadata_path(root, slug).exists() {
        return Err(format!("no managed task worktree named `{slug}`"));
    }
    let absolute = task_worktree_dir(root, slug);
    if !absolute.starts_with(root.join(".truecode").join("worktrees")) {
        return Err("task worktree path escapes the managed folder".to_owned());
    }
    let path_text =
        absolute.to_str().ok_or_else(|| "worktree path is not valid UTF-8".to_owned())?;
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(path_text);
    run_git(root, &args)?;
    let _ = std::fs::remove_file(task_metadata_path(root, slug));
    Ok(())
}

/// Hard limits for one watch session.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WatchLimits {
    /// Maximum verification runs; 0 means no runs allowed.
    pub max_runs: usize,
    /// Maximum accumulated cost in USD; 0 means no paid runs allowed.
    pub max_cost_usd: f64,
    /// Quiet period after a change before triggering, in milliseconds.
    pub debounce_ms: u64,
}

impl Default for WatchLimits {
    fn default() -> Self {
        Self { max_runs: 10, max_cost_usd: 0.0, debounce_ms: 750 }
    }
}

/// Why a watch session should continue or stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchDecision {
    /// More runs are allowed.
    Continue,
    /// The run limit was reached.
    StopRunLimit,
    /// The cost budget was reached or would be exceeded.
    StopBudget,
    /// A verification run passed; the watch loop may stop.
    StopPassed,
}

/// Deterministic watch-mode budget state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchState {
    limits: WatchLimits,
    runs: usize,
    failures: usize,
    spent_usd: f64,
    last_run_at_ms: Option<u64>,
}

impl WatchState {
    /// Creates a fresh watch state with explicit limits.
    #[must_use]
    pub const fn new(limits: WatchLimits) -> Self {
        Self { limits, runs: 0, failures: 0, spent_usd: 0.0, last_run_at_ms: None }
    }

    /// The active limits.
    #[must_use]
    pub const fn limits(&self) -> WatchLimits {
        self.limits
    }

    /// Number of verification runs recorded.
    #[must_use]
    pub const fn runs(&self) -> usize {
        self.runs
    }

    /// Number of failed verification runs.
    #[must_use]
    pub const fn failures(&self) -> usize {
        self.failures
    }

    /// Accumulated spend in USD.
    #[must_use]
    pub const fn spent_usd(&self) -> f64 {
        self.spent_usd
    }

    /// Whether no further run is allowed by either run or cost limit.
    #[must_use]
    pub fn is_exhausted(&self) -> bool {
        self.limits.max_runs == 0
            || self.runs >= self.limits.max_runs
            || (self.limits.max_cost_usd > 0.0 && self.spent_usd >= self.limits.max_cost_usd)
    }

    /// Records one verification run and returns whether watching should go on.
    ///
    /// Non-positive cost limits mean no paid run may be started at all.
    pub fn record_run(&mut self, cost_usd: f64, passed: bool) -> WatchDecision {
        let cost = if cost_usd.is_finite() && cost_usd > 0.0 { cost_usd } else { 0.0 };
        if self.limits.max_runs == 0 || self.runs >= self.limits.max_runs {
            return WatchDecision::StopRunLimit;
        }
        if self.limits.max_cost_usd <= 0.0 && cost > 0.0 {
            return WatchDecision::StopBudget;
        }
        if self.limits.max_cost_usd > 0.0
            && self.spent_usd + cost > self.limits.max_cost_usd + f64::EPSILON
        {
            return WatchDecision::StopBudget;
        }
        self.runs += 1;
        if !passed {
            self.failures += 1;
        }
        self.spent_usd += cost;
        if self.limits.max_cost_usd > 0.0 && self.spent_usd >= self.limits.max_cost_usd {
            return WatchDecision::StopBudget;
        }
        if self.runs >= self.limits.max_runs {
            return WatchDecision::StopRunLimit;
        }
        if passed { WatchDecision::StopPassed } else { WatchDecision::Continue }
    }

    /// Whether a change set should trigger a run now.
    ///
    /// Hidden/build/vendor folders are ignored, and at least one relevant source
    /// or config file plus a debounce quiet period is required.
    #[must_use]
    pub fn should_trigger(&self, changed_paths: &[String], elapsed_ms: u64) -> bool {
        if self.is_exhausted() || elapsed_ms < self.limits.debounce_ms {
            return false;
        }
        changed_paths.iter().any(|path| is_watched_path(path))
    }

    /// Marks a run timestamp (tests or an event loop can use it).
    pub fn mark_run(&mut self, now_ms: u64) {
        self.last_run_at_ms = Some(now_ms);
    }

    /// Last recorded run timestamp, if any.
    #[must_use]
    pub const fn last_run_at_ms(&self) -> Option<u64> {
        self.last_run_at_ms
    }
}

/// Whether a path is relevant for watch mode.
#[must_use]
pub fn is_watched_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();
    let trimmed = lower.trim_start_matches("./");
    let excluded =
        [".git/", ".truecode/", "target/", "node_modules/", "dist/", "build/", "vendor/"];
    if excluded
        .iter()
        .any(|prefix| trimmed.starts_with(prefix) || trimmed.contains(&format!("/{prefix}")))
    {
        return false;
    }
    let file_name = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    if matches!(file_name, "Cargo.toml" | "Cargo.lock" | "Makefile" | "Dockerfile" | "go.mod") {
        return true;
    }
    let extension = Path::new(&normalized)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    matches!(
        extension.as_deref(),
        Some(
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "py"
                | "go"
                | "java"
                | "kt"
                | "rb"
                | "cs"
                | "c"
                | "cc"
                | "cpp"
                | "h"
                | "hpp"
                | "swift"
                | "php"
                | "sh"
                | "toml"
                | "yaml"
                | "yml"
                | "json"
                | "md"
        )
    )
}

/// Renders a one-line watch status with remaining budget.
#[must_use]
pub fn render_watch_status(state: &WatchState, limits: &WatchLimits) -> String {
    let runs_left = limits.max_runs.saturating_sub(state.runs());
    let remaining_usd = if limits.max_cost_usd > 0.0 {
        format!("${:.2}", (limits.max_cost_usd - state.spent_usd()).max(0.0))
    } else {
        "$0.00 (paid runs disabled)".to_owned()
    };
    format!(
        "watch: runs {}/{} ({} left), failures {}, spent ${:.2}, remaining {}",
        state.runs(),
        limits.max_runs,
        runs_left,
        state.failures(),
        state.spent_usd(),
        remaining_usd
    )
}

/// One ordered recipe step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeStep {
    /// Optional short step label.
    #[serde(default)]
    pub name: String,
    /// Prompt sent to the agent for this step.
    pub prompt: String,
    /// Optional tool allowlist; must be a subset of the effective session tools.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Optional verification check command for this step.
    #[serde(default)]
    pub check: Option<String>,
    /// Stop the recipe when this step fails its check.
    #[serde(default)]
    pub stop_on_failure: bool,
}

/// Declarative multi-step task recipe loaded from `.truecode/recipes/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// Recipe name.
    pub name: String,
    /// One-line description.
    #[serde(default)]
    pub description: String,
    /// Ordered steps; each step is executed after the previous one succeeds.
    pub steps: Vec<RecipeStep>,
}

fn validate_recipe_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err("recipe name must be 1 to 64 characters".to_owned());
    }
    if !name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
        return Err(format!("recipe name `{name}` may only contain letters, digits, '-' and '_'"));
    }
    Ok(())
}

fn validate_tool_name(tool: &str) -> Result<(), String> {
    let tool = tool.trim();
    if tool.is_empty() || tool.len() > 80 {
        return Err("tool name must be 1 to 80 characters".to_owned());
    }
    if !tool.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':')) {
        return Err(format!("invalid tool name `{tool}`"));
    }
    Ok(())
}

/// Loads `.truecode/recipes/<name>.toml` with path and name validation.
pub fn load_recipe(root: &Path, name: &str) -> Result<Recipe, String> {
    let name = name.trim();
    validate_recipe_name(name)?;
    let path = root.join(".truecode").join("recipes").join(format!("{name}.toml"));
    let raw = std::fs::read_to_string(&path)
        .map_err(|err| format!("cannot read recipe {}: {err}", path.display()))?;
    let recipe: Recipe = toml::from_str(&raw)
        .map_err(|err| format!("{} is not a valid recipe: {err}", path.display()))?;
    if recipe.name.trim().is_empty() {
        return Err(format!("{} has an empty recipe name", path.display()));
    }
    validate_recipe_structure(&recipe).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(recipe)
}

/// Lists available recipe names (file stems), sorted.
#[must_use]
pub fn list_recipes(root: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(root.join(".truecode").join("recipes")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("toml")))
        .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned))
        .filter(|name| validate_recipe_name(name).is_ok())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn validate_recipe_structure(recipe: &Recipe) -> Result<(), String> {
    validate_recipe_name(&recipe.name)?;
    if recipe.description.chars().count() > 500 {
        return Err("recipe description must be at most 500 characters".to_owned());
    }
    if recipe.steps.is_empty() {
        return Err("recipe must have at least one step".to_owned());
    }
    if recipe.steps.len() > 50 {
        return Err("recipe must have at most 50 steps".to_owned());
    }
    for (index, step) in recipe.steps.iter().enumerate() {
        if step.prompt.trim().is_empty() {
            return Err(format!("step {} has an empty prompt", index + 1));
        }
        if step.prompt.chars().count() > 20_000 {
            return Err(format!("step {} prompt is longer than 20000 characters", index + 1));
        }
        if let Some(check) = &step.check
            && (check.trim().is_empty() || check.chars().count() > 500)
        {
            return Err(format!("step {} has an invalid check command", index + 1));
        }
        if let Some(tools) = &step.tools {
            if tools.is_empty() {
                return Err(format!("step {} has an empty tool allowlist", index + 1));
            }
            for tool in tools {
                validate_tool_name(tool)?;
            }
        }
    }
    Ok(())
}

/// Validates recipe structure and ensures it cannot request tools outside the
/// effective allowed set.
///
/// With an empty `allowed_tools` list, any step with an explicit tool list
/// fails because it cannot be proven to stay inside the session's tools.
pub fn validate_recipe(recipe: &Recipe, allowed_tools: &[String]) -> Result<(), String> {
    validate_recipe_structure(recipe)?;
    let allowed: BTreeSet<&str> = allowed_tools.iter().map(|tool| tool.trim()).collect();
    for (index, step) in recipe.steps.iter().enumerate() {
        if let Some(tools) = &step.tools {
            if allowed.is_empty() {
                return Err(format!(
                    "step {} requests tools but the effective allowed tool set is empty; recipes cannot broaden permissions",
                    index + 1
                ));
            }
            for tool in tools {
                if !allowed.contains(tool.trim()) {
                    return Err(format!(
                        "step {} requests tool `{}` which is not in the effective allowed tool set; recipes cannot broaden permissions",
                        index + 1,
                        tool.trim()
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Renders a human-readable recipe plan without executing anything.
#[must_use]
pub fn render_recipe_plan(recipe: &Recipe) -> String {
    let mut out = format!("Recipe `{}` ({} step(s))\n", recipe.name, recipe.steps.len());
    if !recipe.description.trim().is_empty() {
        let _ = writeln!(out, "{}\n", recipe.description.trim());
    }
    for (index, step) in recipe.steps.iter().enumerate() {
        let label = if step.name.trim().is_empty() {
            format!("Step {}", index + 1)
        } else {
            format!("Step {} — {}", index + 1, step.name.trim())
        };
        let _ = writeln!(out, "{label}");
        let _ = writeln!(out, "  prompt: {}", step.prompt.trim());
        if let Some(tools) = &step.tools {
            let _ = writeln!(out, "  tools:  {} (subset of session tools)", tools.join(", "));
        }
        if let Some(check) = &step.check {
            let _ = writeln!(out, "  check:  {}", check.trim());
        }
        if step.stop_on_failure {
            let _ = writeln!(out, "  on failure: stop the recipe");
        }
    }
    out.push_str(
        "\nRecipes never grant permissions: every effectful step still needs the normal mode and approval.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff_two_hunks() -> String {
        concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,4 +1,4 @@\n",
            "-old first\n",
            "+new first\n",
            " context a\n",
            " context b\n",
            " line four\n",
            "@@ -10,3 +10,4 @@ fn tail()\n",
            " ten\n",
            "+added\n",
            " eleven\n",
            " twelve\n",
        )
        .to_owned()
    }

    #[test]
    fn split_diff_parses_files_and_hunks() {
        let hunks = split_unified_diff(&diff_two_hunks());
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].file, "src/lib.rs");
        assert_eq!((hunks[0].old_start, hunks[0].old_lines), (1, 4));
        assert_eq!((hunks[0].new_start, hunks[0].new_lines), (1, 4));
        assert_eq!((hunks[1].old_start, hunks[1].old_lines), (10, 3));
        assert_eq!((hunks[1].new_start, hunks[1].new_lines), (10, 4));
        assert!(hunks[1].header.contains("fn tail"));
    }

    #[test]
    fn side_by_side_pairs_deletions_with_additions() {
        let hunks = split_unified_diff(&diff_two_hunks());
        let (left, right) = render_side_by_side(&hunks[0], 80);
        assert_eq!(left.len(), right.len());
        assert!(left.iter().any(|line| line.contains("- old first")));
        assert!(right.iter().any(|line| line.contains("+ new first")));
        assert!(left.iter().any(|line| line.contains("context a")));
        assert!(right.iter().any(|line| line.contains("context a")));
    }

    #[test]
    fn apply_selected_hunks_applies_only_accepted_hunks() {
        let original = String::from(
            "old first\ncontext a\ncontext b\nline four\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n",
        );
        assert_eq!(original.lines().count(), 12);
        let diff = diff_two_hunks();
        let applied = apply_selected_hunks(&original, &diff, &[true, false]).expect("apply");
        assert!(applied.starts_with("new first\n"));
        assert!(applied.contains("ten\neleven\ntwelve\n"));
        assert!(!applied.contains("added"), "rejected hunk must stay unapplied: {applied}");
        assert_eq!(applied.lines().count(), 12);

        let applied_none = apply_selected_hunks(&original, &diff, &[false, false]).expect("none");
        assert_eq!(applied_none, original);

        let applied_all = apply_selected_hunks(&original, &diff, &[true, true]).expect("all");
        assert!(applied_all.contains("ten\nadded\neleven\ntwelve\n"));
        assert_eq!(applied_all.lines().count(), 13);
    }

    #[test]
    fn apply_selected_hunks_rejects_mismatched_content_and_selection() {
        let diff = diff_two_hunks();
        let original = "totally different\ncontent\n";
        assert!(apply_selected_hunks(original, &diff, &[true, false]).is_err());
        let valid = "old first\ncontext a\ncontext b\nline four\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n";
        assert!(apply_selected_hunks(valid, &diff, &[true]).is_err());
        assert!(apply_selected_hunks(valid, "--- a/x\n+++ b/x\n", &[true]).is_err());
    }

    #[test]
    fn new_file_hunk_applies_cleanly() {
        let diff = "diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n";
        let result = apply_selected_hunks("", diff, &[true]).expect("new file");
        assert_eq!(result, "one\ntwo\n");
    }

    #[test]
    fn risk_summary_mentions_rejected_hunks_and_files() {
        let hunks = split_unified_diff(&diff_two_hunks());
        let summary = remaining_risk_summary(&hunks, &[true, false]);
        assert!(summary.contains("1 of 2"));
        assert!(summary.contains("remain unapplied"));
        assert!(summary.contains("src/lib.rs"));
        assert!(remaining_risk_summary(&hunks, &[true, true]).contains("All 2 hunk(s) accepted"));
        assert!(remaining_risk_summary(&hunks, &[true]).contains("mismatch"));
    }

    #[test]
    fn fuzzy_scoring_prefers_prefix_boundaries_and_subsequences() {
        let prefix = fuzzy_score("rev", "review").expect("prefix");
        let middle = fuzzy_score("rev", "preview-button").expect("subsequence");
        assert!(prefix > middle);
        assert!(fuzzy_score("zzz", "review").is_none());
        assert_eq!(fuzzy_score("", "anything"), Some(0));

        let items = vec![
            ("model".to_owned(), "Switch the active model".to_owned()),
            ("review".to_owned(), "Review the current diff".to_owned()),
            ("new".to_owned(), "Start a new conversation".to_owned()),
        ];
        let found = filter_commands("rev", &items);
        assert_eq!(found[0].0, "review");
        assert_eq!(filter_commands("", &items), items);
        assert!(filter_commands("zzz", &items).is_empty());
    }

    #[test]
    fn approvals_group_in_dependency_order_without_bulk_actions() {
        let input = vec![
            ("a".to_owned(), "edit auth".to_owned(), "write src/auth.rs".to_owned()),
            ("b".to_owned(), "run tests".to_owned(), "run cargo test".to_owned()),
            ("c".to_owned(), "edit auth".to_owned(), "patch src/auth.rs".to_owned()),
        ];
        let groups = group_approvals_by_task(&input);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].task, "edit auth");
        assert_eq!(
            groups[0].approvals.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c"]
        );
        assert_eq!(groups[1].task, "run tests");
        assert_eq!(groups[1].approvals[0].id, "b");
    }

    #[test]
    fn cost_projection_and_bar_are_bounded() {
        assert!((project_session_cost(2.0, 4, 6) - 5.0).abs() < 1e-9);
        assert_eq!(project_session_cost(2.0, 0, 6), 2.0);
        assert_eq!(project_session_cost(0.0, 2, 3), 0.0);
        let bar = cost_bar(&[0.0, 0.01, 0.05, 0.10], 4);
        assert_eq!(bar.chars().count(), 4);
        assert!(bar.ends_with('█'));
        assert_eq!(cost_bar(&[], 10), "");
        assert_eq!(cost_bar(&[0.1], 0), "");
        let compressed = cost_bar(&[1.0; 20], 5);
        assert_eq!(compressed.chars().count(), 5);
    }

    #[test]
    fn error_explanation_finds_headline_and_locations() {
        let output = concat!(
            "Running tests\n",
            "error[E0308]: mismatched types\n",
            " --> src/main.rs:12:5\n",
            "test tests::works ... FAILED\n",
            "thread 'tests::works' panicked at src/lib.rs:99:9\n",
            "error: could not compile `demo`\n",
        );
        let parsed = explain_error_output(output);
        assert!(parsed.headline.contains("E0308"));
        assert!(parsed.first_error.as_deref().is_some_and(|line| line.contains("E0308")));
        assert!(parsed.locations.contains(&("src/main.rs".to_owned(), 12)));
        assert!(parsed.locations.contains(&("src/lib.rs".to_owned(), 99)));
        let empty = explain_error_output("   \n");
        assert_eq!(empty.headline, "No error output");
    }

    fn git(root: &Path, args: &[&str]) {
        let status =
            Command::new("git").arg("-C").arg(root).args(args).status().expect("git available");
        assert!(status.success(), "git {args:?} failed");
    }

    fn init_repo(root: &Path) {
        std::fs::create_dir_all(root).expect("root");
        git(root, &["init", "-q"]);
        git(root, &["config", "user.email", "test@example.com"]);
        git(root, &["config", "user.name", "Test"]);
        git(root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("README.md"), "hello\n").expect("write");
        git(root, &["add", "README.md"]);
        git(root, &["commit", "-q", "-m", "init"]);
    }

    #[test]
    fn worktree_task_roundtrip_keeps_branch() {
        let dir = tempfile::tempdir().expect("temp");
        let root = dir.path().join("repo");
        init_repo(&root);

        let task = start_task_worktree(&root, "fix-login").expect("start");
        assert_eq!(task.branch, "task/fix-login");
        assert!(root.join(&task.path).join("README.md").is_file());
        assert!(task_metadata_path(&root, "fix-login").is_file());
        assert!(start_task_worktree(&root, "fix-login").is_err());

        let listed = list_task_worktrees(&root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "fix-login");

        finish_task_worktree(&root, "fix-login", false).expect("finish");
        assert!(!root.join(".truecode/worktrees/fix-login").exists());
        assert!(!task_metadata_path(&root, "fix-login").exists());
        let branches = run_git(&root, &["branch", "--list", "task/fix-login"]).expect("branch");
        assert!(branches.contains("task/fix-login"), "branch must survive: {branches}");
        assert!(finish_task_worktree(&root, "fix-login", false).is_err());
    }

    #[test]
    fn worktree_task_rejects_bad_slugs_and_non_repos() {
        let dir = tempfile::tempdir().expect("temp");
        let long = "x".repeat(49);
        for slug in ["", "../escape", "a/b", "a b", ".hidden", long.as_str(), "-leading"] {
            assert!(start_task_worktree(dir.path(), slug).is_err(), "slug {slug:?}");
        }
        let root = dir.path().join("repo");
        init_repo(&root);
        assert!(start_task_worktree(&root, "ok-name_1").is_ok());
        assert!(finish_task_worktree(&root, "../escape", false).is_err());
    }

    #[test]
    fn watch_state_enforces_debounce_run_caps_and_cost_budget() {
        let limits = WatchLimits { max_runs: 2, max_cost_usd: 0.50, debounce_ms: 500 };
        let mut state = WatchState::new(limits);
        assert!(!state.should_trigger(&["src/lib.rs".to_owned()], 499));
        assert!(state.should_trigger(&["src/lib.rs".to_owned()], 500));
        assert!(!state.should_trigger(&[".truecode/threads/x.json".to_owned()], 1_000));
        assert!(!state.should_trigger(&["target/debug/app".to_owned()], 1_000));
        assert!(!state.should_trigger(&[], 1_000));

        assert_eq!(state.record_run(0.20, false), WatchDecision::Continue);
        assert_eq!(state.record_run(0.20, false), WatchDecision::StopRunLimit);
        assert_eq!(state.runs(), 2);
        assert_eq!(state.failures(), 2);
        assert!(state.is_exhausted());

        let mut budget_state =
            WatchState::new(WatchLimits { max_runs: 10, max_cost_usd: 0.30, debounce_ms: 0 });
        assert_eq!(budget_state.record_run(0.20, false), WatchDecision::Continue);
        assert_eq!(budget_state.record_run(0.20, false), WatchDecision::StopBudget);
        assert_eq!(budget_state.runs(), 1, "over-budget run must not be counted");

        let mut passed =
            WatchState::new(WatchLimits { max_runs: 5, max_cost_usd: 0.0, debounce_ms: 0 });
        assert_eq!(passed.record_run(0.0, false), WatchDecision::Continue);
        assert_eq!(passed.record_run(0.0, true), WatchDecision::StopPassed);
        assert_eq!(passed.record_run(0.1, false), WatchDecision::StopBudget);

        let text = render_watch_status(&state, &limits);
        assert!(text.contains("runs 2/2"));
        assert!(text.contains("failures 2"));
    }

    #[test]
    fn recipes_load_validate_and_render() {
        let dir = tempfile::tempdir().expect("temp");
        let recipes = dir.path().join(".truecode").join("recipes");
        std::fs::create_dir_all(&recipes).expect("recipes dir");
        std::fs::write(
            recipes.join("release.toml"),
            concat!(
                "name = \"release\"\n",
                "description = \"Prepare a release\"\n",
                "[[steps]]\n",
                "name = \"test\"\n",
                "prompt = \"Run the checks and fix failures\"\n",
                "tools = [\"shell\", \"read_file\"]\n",
                "check = \"cargo test\"\n",
                "stop_on_failure = true\n",
                "[[steps]]\n",
                "prompt = \"Write the changelog\"\n",
            ),
        )
        .expect("write recipe");
        std::fs::write(recipes.join("broken.toml"), "name = \"broken\"\n[oops]\n").expect("write");

        assert_eq!(list_recipes(dir.path()), vec!["broken".to_owned(), "release".to_owned()]);
        let recipe = load_recipe(dir.path(), "release").expect("load");
        assert_eq!(recipe.steps.len(), 2);
        assert_eq!(recipe.steps[0].name, "test");
        assert!(recipe.steps[0].stop_on_failure);

        let allowed = vec!["shell".to_owned(), "read_file".to_owned(), "write_file".to_owned()];
        validate_recipe(&recipe, &allowed).expect("subset allowed");
        assert!(validate_recipe(&recipe, &["read_file".to_owned()]).is_err());
        assert!(validate_recipe(&recipe, &[]).is_err());

        let mut broadening = recipe.clone();
        broadening.steps[0].tools = Some(vec!["shell".to_owned(), "deploy".to_owned()]);
        let err = validate_recipe(&broadening, &allowed).expect_err("cannot broaden");
        assert!(err.contains("cannot broaden permissions"));

        let plan = render_recipe_plan(&recipe);
        assert!(plan.contains("Recipe `release`"));
        assert!(plan.contains("Step 1 — test"));
        assert!(plan.contains("check:  cargo test"));
        assert!(plan.contains("never grant permissions"));

        assert!(load_recipe(dir.path(), "missing").is_err());
        assert!(load_recipe(dir.path(), "../release").is_err());
        assert!(load_recipe(dir.path(), "broken").is_err());
    }

    #[test]
    fn recipe_rejects_empty_steps_and_empty_prompt() {
        let recipe =
            Recipe { name: "empty".to_owned(), description: String::new(), steps: Vec::new() };
        assert!(validate_recipe(&recipe, &[]).is_err());
        let recipe = Recipe {
            name: "blank".to_owned(),
            description: String::new(),
            steps: vec![RecipeStep {
                name: String::new(),
                prompt: "   ".to_owned(),
                tools: None,
                check: None,
                stop_on_failure: false,
            }],
        };
        assert!(validate_recipe(&recipe, &[]).is_err());
    }
}
