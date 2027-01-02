//! What counts as evidence in this project.
//!
//! An agent saying "done" is a claim. An agent saying "`cargo test` exited 0" is
//! evidence — but only if something actually observed that exit code. This module
//! answers two questions:
//!
//! 1. **Which commands would verify this project?** Detected from the files that
//!    are there, so `truecode verify` works without configuration.
//! 2. **Was a command that just ran one of them?** So a `cargo test` the *model*
//!    chose to run still counts, and a `cat README.md` does not.
//!
//! The classification is keyword-based and therefore approximate. It errs toward
//! [`CheckKind::Other`], which contributes nothing to a verdict — over-claiming
//! evidence would defeat the entire point.

use std::fmt::Write as _;
use std::path::Path;

/// What kind of assurance a command provides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// It compiles.
    Build,
    /// It behaves — the only kind that alone justifies "verified".
    Test,
    /// It is clean by the project's own standards.
    Lint,
    /// Something else. Counts as activity, never as evidence.
    Other,
}

impl CheckKind {
    /// A short label for the proof panel.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Test => "test",
            Self::Lint => "lint",
            Self::Other => "ran",
        }
    }
}

/// A command that verifies something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    /// What it proves.
    pub kind: CheckKind,
    /// The command line.
    pub command: &'static str,
}

/// A recognised kind of project.
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    /// Human-readable name.
    pub name: &'static str,
    /// File whose presence identifies the project.
    pub marker: &'static str,
    /// Commands that verify it, cheapest first.
    pub checks: &'static [Check],
}

/// Known project types, in detection order.
///
/// First match wins, so a Rust workspace that also has a `package.json` for its
/// docs site is still verified as Rust.
static PROFILES: &[Profile] = &[
    Profile {
        name: "Rust",
        marker: "Cargo.toml",
        checks: &[
            Check { kind: CheckKind::Build, command: "cargo build --workspace" },
            Check { kind: CheckKind::Test, command: "cargo test --workspace" },
            Check { kind: CheckKind::Lint, command: "cargo clippy --workspace -- -D warnings" },
        ],
    },
    Profile {
        name: "Go",
        marker: "go.mod",
        checks: &[
            Check { kind: CheckKind::Build, command: "go build ./..." },
            Check { kind: CheckKind::Test, command: "go test ./..." },
            Check { kind: CheckKind::Lint, command: "go vet ./..." },
        ],
    },
    Profile {
        name: "Python",
        marker: "pyproject.toml",
        checks: &[
            Check { kind: CheckKind::Test, command: "pytest" },
            Check { kind: CheckKind::Lint, command: "ruff check ." },
        ],
    },
    Profile {
        name: "Node",
        marker: "package.json",
        // Only `test`: `build` and `lint` scripts are conventional but not
        // guaranteed, and a check that fails because the script is missing
        // teaches the user to ignore failures.
        checks: &[Check { kind: CheckKind::Test, command: "npm test" }],
    },
];

/// Identifies the project in `root`, if it is one we know.
#[must_use]
pub fn detect(root: &Path) -> Option<&'static Profile> {
    PROFILES.iter().find(|profile| root.join(profile.marker).exists())
}

/// The result of running one verification command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutcome {
    /// What the command proves.
    pub kind: CheckKind,
    /// The command line.
    pub command: String,
    /// Exit code, or `-1` when the process was terminated by a signal.
    pub exit_code: i32,
    /// Whether the command exited with status 0.
    pub passed: bool,
    /// Combined stdout and stderr, trimmed to the tail.
    pub output: String,
}

impl CommandOutcome {
    /// Whether the command exited with status 0.
    #[must_use]
    pub const fn is_passed(&self) -> bool {
        self.passed
    }

    /// A compact rendering for a repair prompt.
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "$ {}\n[exit {}]\n{}",
            self.command,
            self.exit_code,
            if self.output.is_empty() { "(no output)" } else { &self.output }
        )
    }
}

/// Maximum bytes of command output kept per check.
const MAX_OUTCOME_BYTES: usize = 6_000;

/// Runs one shell command in `root` and captures its exit code and output.
pub fn run_command(root: &Path, command: &str) -> Result<CommandOutcome, String> {
    let output = if cfg!(windows) {
        std::process::Command::new("cmd").arg("/C").arg(command).current_dir(root).output()
    } else {
        std::process::Command::new("sh").arg("-c").arg(command).current_dir(root).output()
    }
    .map_err(|err| format!("Could not run `{command}`: {err}"))?;

    let exit_code = output.status.code().unwrap_or(-1);
    let mut combined = String::new();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stdout.trim().is_empty() {
        combined.push_str(stdout.trim_end());
    }
    if !stderr.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(stderr.trim_end());
    }
    if combined.len() > MAX_OUTCOME_BYTES {
        let mut start = combined.len() - MAX_OUTCOME_BYTES;
        while start < combined.len() && !combined.is_char_boundary(start) {
            start += 1;
        }
        combined = format!("… {}", &combined[start..]);
    }
    Ok(CommandOutcome {
        kind: classify(command),
        command: command.to_owned(),
        exit_code,
        passed: output.status.success(),
        output: combined,
    })
}

/// Runs every detected verification command for the project, cheapest first.
///
/// Stops at the first failure: once the build fails there is no point running
/// tests, and the repair prompt stays focused on the first real problem.
pub fn run_checks(root: &Path) -> Result<Vec<CommandOutcome>, String> {
    let Some(profile) = detect(root) else {
        return Err(
            "No known project type detected. Add a Cargo.toml, go.mod, pyproject.toml or package.json."
                .to_owned(),
        );
    };
    let mut outcomes = Vec::new();
    for check in profile.checks {
        let outcome = run_command(root, check.command)?;
        let failed = !outcome.passed;
        outcomes.push(outcome);
        if failed {
            break;
        }
    }
    Ok(outcomes)
}

/// One check selected by the proof/check planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCheck {
    /// What the check proves.
    pub kind: CheckKind,
    /// The command line.
    pub command: String,
    /// Why the planner selected it.
    pub reason: String,
}

/// A minimal check plan derived from changed files.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CheckPlan {
    /// Detected project type.
    pub project: String,
    /// Affected Rust packages, when a mapping was possible.
    pub affected: Vec<String>,
    /// Checks to run, cheapest first.
    pub checks: Vec<PlannedCheck>,
    /// Areas deliberately not covered, kept visible in the output.
    pub not_checked: Vec<String>,
    /// Test files mapped to the changed sources by the code index.
    #[doc(hidden)]
    pub test_files: Vec<String>,
}

impl CheckPlan {
    /// Plain-text plan for CLI output and proof reports.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = format!("Check plan ({} project)", self.project);
        if !self.affected.is_empty() {
            let _ = write!(out, ", affected: {}", self.affected.join(", "));
        }
        out.push('\n');
        if self.checks.is_empty() {
            out.push_str("\nChecks:\n  none needed\n");
        } else {
            out.push_str("\nChecks:\n");
            for check in &self.checks {
                let _ = writeln!(
                    out,
                    "  - [{}] {}  ({})",
                    check.kind.label(),
                    check.command,
                    check.reason
                );
            }
        }
        if !self.test_files.is_empty() {
            out.push_str("\nRelated tests (mapped from changed files):\n");
            for test in &self.test_files {
                let _ = writeln!(out, "  - {test}");
            }
        }
        if !self.not_checked.is_empty() {
            out.push_str("\nNot checked:\n");
            for note in &self.not_checked {
                let _ = writeln!(out, "  - {note}");
            }
        }
        out
    }
}

fn has_extension(path: &str, extensions: &[&str]) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| extensions.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)))
}

fn rust_relevant(path: &str) -> bool {
    has_extension(path, &["rs", "toml", "lock"])
        || path.ends_with("build.rs")
        || path.starts_with(".cargo/")
}

fn package_name(manifest: &Path, fallback: &str) -> String {
    let Ok(raw) = std::fs::read_to_string(manifest) else {
        return fallback.to_owned();
    };
    let mut in_package = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if in_package
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "name"
        {
            return value.trim().trim_matches('"').to_owned();
        }
    }
    fallback.to_owned()
}

#[allow(clippy::too_many_lines)]
fn rust_plan(root: &Path, changed: &[String]) -> CheckPlan {
    let mut plan = CheckPlan {
        project: "Rust".to_owned(),
        affected: Vec::new(),
        checks: Vec::new(),
        not_checked: Vec::new(),
        test_files: Vec::new(),
    };
    let has_rs = changed.iter().any(|path| has_extension(path, &["rs"]));
    if changed.is_empty() {
        plan.checks.push(PlannedCheck {
            kind: CheckKind::Build,
            command: "cargo build --workspace".to_owned(),
            reason: "no changed files detected; full project check".to_owned(),
        });
        plan.checks.push(PlannedCheck {
            kind: CheckKind::Test,
            command: "cargo test --workspace".to_owned(),
            reason: "no changed files detected; full project check".to_owned(),
        });
        plan.checks.push(PlannedCheck {
            kind: CheckKind::Lint,
            command: "cargo clippy --workspace -- -D warnings".to_owned(),
            reason: "no changed files detected; full project check".to_owned(),
        });
        return plan;
    }
    if !changed.iter().any(|path| rust_relevant(path)) {
        plan.not_checked =
            vec!["build, lint and tests: only documentation or non-code files changed".to_owned()];
        return plan;
    }
    let mut workspace_wide = false;
    for path in changed {
        if !rust_relevant(path) {
            continue;
        }
        if matches!(path.as_str(), "Cargo.toml" | "Cargo.lock" | "build.rs")
            || path.starts_with(".cargo/")
        {
            workspace_wide = true;
            continue;
        }
        if let Some(rest) = path.strip_prefix("crates/")
            && let Some((dir, _)) = rest.split_once('/')
        {
            let manifest = root.join("crates").join(dir).join("Cargo.toml");
            if manifest.is_file() {
                let name = package_name(&manifest, dir);
                if !plan.affected.contains(&name) {
                    plan.affected.push(name);
                }
                continue;
            }
        }
        if has_extension(path, &["rs"]) || path.ends_with("Cargo.toml") {
            workspace_wide = true;
        }
    }
    plan.affected.sort();
    if workspace_wide
        || (plan.affected.is_empty() && changed.iter().any(|path| rust_relevant(path)))
    {
        if has_rs {
            plan.checks.push(PlannedCheck {
                kind: CheckKind::Lint,
                command: "cargo fmt --all -- --check".to_owned(),
                reason: "Rust sources changed".to_owned(),
            });
        }
        plan.checks.push(PlannedCheck {
            kind: CheckKind::Test,
            command: "cargo test --workspace".to_owned(),
            reason: "root manifest or shared Rust source changed".to_owned(),
        });
        plan.checks.push(PlannedCheck {
            kind: CheckKind::Lint,
            command: "cargo clippy --workspace --all-targets -- -D warnings".to_owned(),
            reason: "root manifest or shared Rust source changed".to_owned(),
        });
        plan.not_checked.push("platforms other than the current host".to_owned());
        plan.not_checked.push("behaviour not covered by the project's tests".to_owned());
    } else {
        if has_rs {
            plan.checks.push(PlannedCheck {
                kind: CheckKind::Lint,
                command: "cargo fmt --all -- --check".to_owned(),
                reason: "Rust sources changed".to_owned(),
            });
        }
        for package in &plan.affected {
            plan.checks.push(PlannedCheck {
                kind: CheckKind::Test,
                command: format!("cargo test -p {package}"),
                reason: format!("changed files are in package {package}"),
            });
            plan.checks.push(PlannedCheck {
                kind: CheckKind::Lint,
                command: format!("cargo clippy -p {package} --all-targets -- -D warnings"),
                reason: format!("changed files are in package {package}"),
            });
        }
        plan.not_checked.push(format!(
            "workspace-wide tests outside affected crates ({})",
            plan.affected.join(", ")
        ));
        plan.not_checked.push("platforms other than the current host".to_owned());
        plan.not_checked.push("behaviour not covered by the project's tests".to_owned());
    }
    plan
}

/// Plans the smallest useful set of checks from changed files.
///
/// The plan is deterministic and read-only. Rust changes map to affected
/// workspace packages; root manifest changes widen to the workspace. Docs-only
/// changes plan no build or tests. `not_checked` always states what the plan
/// does not prove.
pub fn plan_checks(root: &Path, changed: &[String]) -> Result<CheckPlan, String> {
    let profile = detect(root).ok_or_else(|| {
        "No known project type detected. Add a Cargo.toml, go.mod, pyproject.toml or package.json."
            .to_owned()
    })?;
    if profile.name == "Rust" {
        let mut plan = rust_plan(root, changed);
        plan.test_files = crate::codeindex::related_tests(root, changed);
        return Ok(plan);
    }
    let mut plan = CheckPlan {
        project: profile.name.to_owned(),
        affected: Vec::new(),
        checks: Vec::new(),
        not_checked: Vec::new(),
        test_files: Vec::new(),
    };
    let code_changed = changed.is_empty()
        || changed
            .iter()
            .any(|path| !has_extension(path, &["md", "txt", "rst", "adoc", "png", "jpg", "svg"]));
    if code_changed {
        for check in profile.checks {
            plan.checks.push(PlannedCheck {
                kind: check.kind,
                command: check.command.to_owned(),
                reason: if changed.is_empty() {
                    "no changed files detected; full project check".to_owned()
                } else {
                    "changed files may affect the project".to_owned()
                },
            });
        }
        plan.not_checked
            .push("targeted test mapping for this ecosystem is not available yet".to_owned());
        plan.not_checked.push("platforms other than the current host".to_owned());
    } else {
        plan.not_checked.push("build, lint and tests: only documentation files changed".to_owned());
    }
    plan.test_files = crate::codeindex::related_tests(root, changed);
    Ok(plan)
}

/// Patterns that identify a lint. Checked first: `cargo clippy --tests` contains
/// "test" but proves nothing about behaviour.
const LINT_PATTERNS: &[&str] =
    &["clippy", "lint", "go vet", "ruff", "eslint", "fmt --check", "mypy"];

/// Patterns that identify a test run.
const TEST_PATTERNS: &[&str] = &["test", "pytest", "jest", "vitest", "spec"];

/// Patterns that identify a build.
const BUILD_PATTERNS: &[&str] = &["build", "compile", "cargo check", "tsc", "make"];

/// Guesses what a command proves.
///
/// Order matters: `cargo clippy --tests` contains "test" but is a lint, so lint
/// patterns are tried first.
#[must_use]
pub fn classify(command: &str) -> CheckKind {
    let lowered = command.to_lowercase();
    let matches = |patterns: &[&str]| patterns.iter().any(|needle| lowered.contains(needle));

    if matches(LINT_PATTERNS) {
        CheckKind::Lint
    } else if matches(TEST_PATTERNS) {
        CheckKind::Test
    } else if matches(BUILD_PATTERNS) {
        CheckKind::Build
    } else {
        CheckKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_with(marker: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir is creatable");
        std::fs::write(dir.path().join(marker), "").expect("file is writable");
        dir
    }

    #[test]
    fn a_rust_project_is_detected_by_its_manifest() {
        let dir = project_with("Cargo.toml");
        let profile = detect(dir.path()).expect("a Rust project is recognised");

        assert_eq!(profile.name, "Rust");
        assert!(profile.checks.iter().any(|check| check.kind == CheckKind::Test));
    }

    #[test]
    fn an_unknown_project_yields_no_profile() {
        let dir = tempfile::tempdir().expect("temp dir is creatable");
        assert!(detect(dir.path()).is_none(), "guessing would produce commands that do not exist");
    }

    #[test]
    fn the_first_matching_profile_wins() {
        let dir = project_with("Cargo.toml");
        std::fs::write(dir.path().join("package.json"), "{}").expect("file is writable");

        // A Rust workspace with a docs site is still a Rust project.
        assert_eq!(detect(dir.path()).expect("detected").name, "Rust");
    }

    #[test]
    fn every_profile_offers_a_test_command() {
        for profile in PROFILES {
            assert!(
                profile.checks.iter().any(|check| check.kind == CheckKind::Test),
                "{} has no way to prove behaviour",
                profile.name
            );
        }
    }

    #[test]
    fn test_commands_are_recognised() {
        assert_eq!(classify("cargo test --workspace"), CheckKind::Test);
        assert_eq!(classify("pytest -q"), CheckKind::Test);
        assert_eq!(classify("npm test"), CheckKind::Test);
    }

    #[test]
    fn a_lint_that_mentions_tests_is_still_a_lint() {
        // `cargo clippy --all-targets` covers tests but proves nothing about
        // behaviour; counting it as a test would manufacture evidence.
        assert_eq!(classify("cargo clippy --tests -- -D warnings"), CheckKind::Lint);
    }

    #[test]
    fn build_commands_are_recognised() {
        assert_eq!(classify("cargo build --release"), CheckKind::Build);
        assert_eq!(classify("go build ./..."), CheckKind::Build);
    }

    #[test]
    fn an_unrelated_command_proves_nothing() {
        assert_eq!(classify("cat README.md"), CheckKind::Other);
        assert_eq!(classify("git status"), CheckKind::Other);
        assert_eq!(classify("ls -la"), CheckKind::Other);
    }

    #[test]
    fn classification_ignores_case() {
        assert_eq!(classify("CARGO TEST"), CheckKind::Test);
    }

    #[test]
    fn rust_planner_maps_changed_crates_and_keeps_unchecked_visible() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("Cargo.toml"), "[workspace]\n").expect("file");
        let crate_dir = dir.path().join("crates").join("demo");
        std::fs::create_dir_all(&crate_dir).expect("dir");
        std::fs::write(crate_dir.join("Cargo.toml"), "[package]\nname = \"tc-demo\"\n")
            .expect("manifest");

        let plan = plan_checks(
            dir.path(),
            &["crates/demo/src/lib.rs".to_owned(), "docs/guide.md".to_owned()],
        )
        .expect("plan");
        assert_eq!(plan.affected, vec!["tc-demo".to_owned()]);
        let commands: Vec<&str> = plan.checks.iter().map(|check| check.command.as_str()).collect();
        assert!(commands.contains(&"cargo fmt --all -- --check"), "{commands:?}");
        assert!(commands.contains(&"cargo test -p tc-demo"), "{commands:?}");
        assert!(
            commands.contains(&"cargo clippy -p tc-demo --all-targets -- -D warnings"),
            "{commands:?}"
        );
        assert!(!commands.iter().any(|cmd| cmd.contains("--workspace")), "{commands:?}");
        assert!(plan.not_checked.iter().any(|note| note.contains("outside affected crates")));
        let rendered = plan.render();
        assert!(rendered.contains("Not checked:"), "{rendered}");
        assert!(rendered.contains("cargo test -p tc-demo"), "{rendered}");
    }

    #[test]
    fn rust_planner_widens_for_manifest_changes_and_skips_docs_only() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("Cargo.toml"), "[workspace]\n").expect("file");
        let plan = plan_checks(dir.path(), &["Cargo.lock".to_owned()]).expect("plan");
        let commands: Vec<&str> = plan.checks.iter().map(|check| check.command.as_str()).collect();
        assert!(commands.contains(&"cargo test --workspace"), "{commands:?}");
        assert!(plan.checks.iter().any(|check| check.reason.contains("root manifest")));

        let docs = plan_checks(dir.path(), &["README.md".to_owned(), "docs/a.md".to_owned()])
            .expect("plan");
        assert!(docs.checks.is_empty(), "docs only should not run tests: {docs:?}");
        assert!(docs.not_checked.iter().any(|note| note.contains("documentation")));

        let empty = plan_checks(dir.path(), &[]).expect("plan");
        assert!(!empty.checks.is_empty(), "no diff falls back to the standard checks");
    }

    #[test]
    fn every_kind_has_a_label() {
        for kind in [CheckKind::Build, CheckKind::Test, CheckKind::Lint, CheckKind::Other] {
            assert_ne!(kind.label(), "");
        }
    }
}
