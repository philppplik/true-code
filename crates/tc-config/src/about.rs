//! Facts about true-code that belong in more than one place.
//!
//! `truecode about`, the About screen in the TUI and the README all describe the
//! same product. Keeping the text here means they cannot drift apart, and the
//! licence text is the same bytes as the `LICENSE` file in the repository.

use serde::Serialize;

/// Name of the project.
pub const NAME: &str = "true-code";
/// Name of the installed command.
pub const BIN: &str = "truecode";
/// Version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// One sentence that says what this is.
pub const TAGLINE: &str =
    "An agentic coding harness that shows you what it did — and what it cost.";
/// Source repository.
pub const REPOSITORY: &str = "https://github.com/philppplik/true-code";
/// Project website.
pub const WEBSITE: &str = "https://trc.philipp-paulik.de";
/// Licence identifier.
pub const LICENSE: &str = "MIT";
/// Full licence text, identical to the `LICENSE` file.
pub const LICENSE_TEXT: &str = include_str!("../../../LICENSE");
/// Developer's name.
pub const DEVELOPER: &str = "Philipp Paulik";
/// Developer's GitHub profile.
pub const DEVELOPER_GITHUB: &str = "https://github.com/philppplik";

/// What true-code is, in prose.
///
/// Three paragraphs rather than a feature list: the About screen should read
/// like an introduction to a product, not like the back of a box.
pub const ABOUT_PROSE: &[&str] = &[
    "true-code is an independent, open-source coding agent for the terminal. It runs in \
     your project directory, reads the code before it answers, and changes nothing \
     without showing you the diff first.",
    "Three things set it apart. Every turn shows what it cost and a hard budget stops \
     the session before a surprise bill exists. Every run ends with evidence — the files \
     that changed and the checks that actually ran — and refuses to call unchecked work \
     verified. And an optional LEARN mode asks one question about each change, because \
     understanding your own codebase should grow with the AI, not shrink.",
    "It is written in Rust, built for Windows first, and runs on macOS and Linux too. \
     Keys live in your operating system's keyring, rules live in your repository, and \
     nothing is uploaded anywhere.",
];

/// About the developer, in prose.
///
/// Deliberately not a bullet list: the first two paragraphs are one story — school,
/// apprenticeship, craft — and splitting them into bullets turns a person into a CV.
pub const DEVELOPER_PROSE: &[&str] = &[
    "Philipp Paulik is a media designer and software developer from Germany. After his \
     Abitur in 2024 he spent a year in social work at a primary school in \
     Neunkirchen-Seelscheid. Since August 2025 he has been completing an apprenticeship \
     as a media designer for digital and print media, with a focus on cross-media design, \
     at YES Investmedia GmbH in Bonn, accompanied by the Heinrich-Hertz-Europakolleg.",
    "His work connects classic UI/UX and media design with software development and \
     applied AI. On GitHub, as @philppplik, he maintains more than 60 public repositories \
     — almost all under the MIT licence — built on the principle of writing the small \
     everyday tools that are missing himself.",
];

/// One direct dependency, identified precisely enough for a licence screen.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct CrateInfo {
    /// Crate name as written in `Cargo.toml`.
    pub name: &'static str,
    /// SPDX licence expression the crate is distributed under.
    pub license: &'static str,
    /// Why true-code depends on it.
    pub purpose: &'static str,
}

/// Direct dependencies of the workspace and the licence each is used under.
///
/// Only direct dependencies are listed; transitive ones are covered by their own
/// crates' licences and by `cargo deny`-style tooling in CI.
pub const CRATES: &[CrateInfo] = &[
    CrateInfo {
        name: "anyhow",
        license: "MIT OR Apache-2.0",
        purpose: "Contextual errors in the binary",
    },
    CrateInfo {
        name: "async-trait",
        license: "MIT OR Apache-2.0",
        purpose: "Async traits for providers and tools",
    },
    CrateInfo {
        name: "chrono",
        license: "MIT OR Apache-2.0",
        purpose: "Timestamps in session logs",
    },
    CrateInfo { name: "clap", license: "MIT OR Apache-2.0", purpose: "Command-line parsing" },
    CrateInfo { name: "crossterm", license: "MIT", purpose: "Terminal input and events" },
    CrateInfo {
        name: "directories",
        license: "MIT OR Apache-2.0",
        purpose: "User config directory per OS",
    },
    CrateInfo {
        name: "eventsource-stream",
        license: "MIT OR Apache-2.0",
        purpose: "Server-sent event parsing",
    },
    CrateInfo { name: "futures", license: "MIT OR Apache-2.0", purpose: "Async streams" },
    CrateInfo {
        name: "globset",
        license: "MIT OR Apache-2.0",
        purpose: "Glob matching for file tools",
    },
    CrateInfo {
        name: "ignore",
        license: "MIT OR Apache-2.0",
        purpose: "`.gitignore`-aware traversal",
    },
    CrateInfo {
        name: "keyring",
        license: "MIT OR Apache-2.0",
        purpose: "API keys in the OS keyring",
    },
    CrateInfo { name: "ratatui", license: "MIT", purpose: "Terminal user interface" },
    CrateInfo { name: "regex", license: "MIT OR Apache-2.0", purpose: "Search and project rules" },
    CrateInfo {
        name: "reqwest",
        license: "MIT OR Apache-2.0",
        purpose: "Provider and web HTTP client",
    },
    CrateInfo { name: "rmcp", license: "Apache-2.0", purpose: "MCP client for external tools" },
    CrateInfo { name: "rpassword", license: "Apache-2.0", purpose: "Masked API key input" },
    CrateInfo { name: "serde", license: "MIT OR Apache-2.0", purpose: "Serialisation" },
    CrateInfo {
        name: "serde_json",
        license: "MIT OR Apache-2.0",
        purpose: "JSON for tools, logs and providers",
    },
    CrateInfo {
        name: "similar",
        license: "Apache-2.0",
        purpose: "Unified diffs for change previews",
    },
    CrateInfo {
        name: "tempfile",
        license: "MIT OR Apache-2.0",
        purpose: "Temporary files and tests",
    },
    CrateInfo { name: "thiserror", license: "MIT OR Apache-2.0", purpose: "Typed library errors" },
    CrateInfo { name: "tokio", license: "MIT", purpose: "Async runtime" },
    CrateInfo {
        name: "toml",
        license: "MIT OR Apache-2.0",
        purpose: "Configuration and rule files",
    },
    CrateInfo { name: "tracing", license: "MIT", purpose: "Diagnostics" },
    CrateInfo { name: "tracing-subscriber", license: "MIT", purpose: "Diagnostic output" },
    CrateInfo { name: "uuid", license: "MIT OR Apache-2.0", purpose: "Session identifiers" },
];

/// Everything the About screen and `truecode about` show.
#[derive(Debug, Clone, Serialize)]
pub struct About {
    /// Product name.
    pub name: &'static str,
    /// Installed command.
    pub bin: &'static str,
    /// Version of this build.
    pub version: &'static str,
    /// One-sentence description.
    pub tagline: &'static str,
    /// What true-code is.
    pub about: &'static [&'static str],
    /// Developer's name.
    pub developer: &'static str,
    /// Developer's GitHub profile.
    pub developer_github: &'static str,
    /// About the developer.
    pub developer_prose: &'static [&'static str],
    /// Source repository.
    pub repository: &'static str,
    /// Project website.
    pub website: &'static str,
    /// Licence identifier.
    pub license: &'static str,
    /// Full licence text.
    pub license_text: &'static str,
    /// Direct dependencies and their licences.
    pub crates: &'static [CrateInfo],
}

/// Collects the facts for display or JSON output.
#[must_use]
pub const fn get() -> About {
    About {
        name: NAME,
        bin: BIN,
        version: VERSION,
        tagline: TAGLINE,
        about: ABOUT_PROSE,
        developer: DEVELOPER,
        developer_github: DEVELOPER_GITHUB,
        developer_prose: DEVELOPER_PROSE,
        repository: REPOSITORY,
        website: WEBSITE,
        license: LICENSE,
        license_text: LICENSE_TEXT,
        crates: CRATES,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_license_text_is_the_full_mit_license() {
        assert!(LICENSE_TEXT.contains("MIT License"));
        assert!(LICENSE_TEXT.contains("Permission is hereby granted"));
    }

    #[test]
    fn prose_is_prose_not_bullets() {
        for paragraph in ABOUT_PROSE.iter().chain(DEVELOPER_PROSE) {
            assert!(!paragraph.trim_start().starts_with(['-', '*', '•']));
            assert!(paragraph.split_whitespace().count() > 12, "too short to be prose");
        }
    }

    #[test]
    fn every_direct_dependency_has_a_license_and_a_purpose() {
        for krate in CRATES {
            assert!(!krate.license.is_empty(), "{} has no licence", krate.name);
            assert!(!krate.purpose.is_empty(), "{} has no purpose", krate.name);
        }
    }

    #[test]
    fn about_serialises_for_scripts() {
        let json = serde_json::to_value(get()).expect("about is serialisable");
        assert_eq!(json["name"], NAME);
        assert_eq!(json["version"], VERSION);
        assert!(json["crates"].as_array().is_some_and(|list| !list.is_empty()));
    }
}
