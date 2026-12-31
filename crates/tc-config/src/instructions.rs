//! Project instructions: the notes a repository keeps about how to work in it.
//!
//! A project can say "run the checks before you answer" or "this crate is
//! deprecated" in a Markdown file at its root. Every request then restates those
//! notes to the model, so the context is part of the session from the first turn.
//!
//! Three file names are read so existing repositories do not have to rename
//! anything: `TRUECODE.md`, `AGENTS.md` and `CLAUDE.md`. Only files at the project
//! root are read; a repository is trusted to describe itself, not to reach out of
//! its own directory.

use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

/// File names read from the project root, in this order.
pub const INSTRUCTION_FILES: &[&str] = &["TRUECODE.md", "AGENTS.md", "CLAUDE.md"];

/// Largest single instruction file that is included, in bytes.
///
/// An instructions file that is larger than this is a documentation dump, not a
/// note. Sending it would cost more than it teaches on every single request.
pub const MAX_PER_FILE: usize = 16_000;

/// Largest total amount of instruction text that is included, in bytes.
pub const MAX_TOTAL: usize = 32_000;

/// Files found for a project, and the block that is restated to the model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Instructions {
    /// Relative names of the files that were included.
    pub sources: Vec<String>,
    /// The text appended to the system prompt. Empty when nothing was found.
    pub text: String,
}

impl Instructions {
    /// Whether any instructions were found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }
}

/// Loads the project instructions from `root`.
///
/// Missing files are the normal case and produce an empty result. Unreadable or
/// non-UTF-8 files are skipped rather than made fatal: a note is an addition to
/// the session, never the reason it cannot start.
#[must_use]
pub fn load(root: &Path) -> Instructions {
    let mut sources = Vec::new();
    let mut text = String::from(
        "\n\n# Project instructions\n\
         These notes come from the project itself. They describe how this project wants \
         to be worked on. Follow them unless they contradict the user's request.\n",
    );
    let mut included = 0usize;
    let mut used = 0usize;

    for name in INSTRUCTION_FILES {
        let path = root.join(name);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }

        let remaining = MAX_TOTAL.saturating_sub(used);
        if remaining == 0 {
            break;
        }
        let budget = MAX_PER_FILE.min(remaining);
        let (body, cut) = clip(trimmed, budget);

        let _ = write!(text, "\n## {name}\n{body}\n");
        if cut {
            text.push_str("\n[truncated — the rest of this file is not included]\n");
        }
        used += body.len();
        included += 1;
        sources.push((*name).to_owned());
    }

    if included == 0 {
        return Instructions::default();
    }
    Instructions { sources, text }
}

/// Clips `text` to at most `limit` bytes on a character boundary.
///
/// Returns the clipped text and whether anything was removed.
fn clip(text: &str, limit: usize) -> (&str, bool) {
    if text.len() <= limit {
        return (text, false);
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_without_instructions_yields_an_empty_block() {
        let dir = tempfile::tempdir().expect("temp dir");
        let loaded = load(dir.path());
        assert!(loaded.is_empty());
        assert!(loaded.text.is_empty());
    }

    #[test]
    fn agents_md_is_read_and_labelled() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("AGENTS.md"), "Run the tests before you answer.\n")
            .expect("write");
        let loaded = load(dir.path());
        assert_eq!(loaded.sources, vec!["AGENTS.md".to_owned()]);
        assert!(loaded.text.contains("## AGENTS.md"));
        assert!(loaded.text.contains("Run the tests before you answer."));
    }

    #[test]
    fn truecode_md_comes_first_when_several_exist() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("CLAUDE.md"), "claude notes").expect("write");
        std::fs::write(dir.path().join("TRUECODE.md"), "truecode notes").expect("write");
        let loaded = load(dir.path());
        assert_eq!(loaded.sources, vec!["TRUECODE.md".to_owned(), "CLAUDE.md".to_owned()]);
        assert!(loaded.text.find("truecode notes") < loaded.text.find("claude notes"));
    }

    #[test]
    fn an_oversized_file_is_clipped_and_says_so() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("AGENTS.md"), "x".repeat(MAX_PER_FILE + 500))
            .expect("write");
        let loaded = load(dir.path());
        assert!(loaded.text.contains("truncated"));
        assert!(loaded.text.len() < MAX_TOTAL);
    }

    #[test]
    fn an_empty_file_is_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("AGENTS.md"), "   \n\n").expect("write");
        assert!(load(dir.path()).is_empty());
    }
}
