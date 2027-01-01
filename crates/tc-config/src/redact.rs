//! Secret detection and redaction.
//!
//! Session logs, proof reports and tool output are copied, exported and sent to
//! providers. A key that appears in a log file is a credential leak with a long
//! tail, so every one of those paths passes through this module first.
//!
//! The patterns are deliberately conservative: they match well-known provider
//! key shapes, private-key blocks, bearer tokens and `key = value` assignments
//! with long values. A false positive costs one `[REDACTED]` in a log; a false
//! negative leaks a key.

use std::fmt::Write as _;
use std::sync::OnceLock;

use regex::Regex;

/// Marker written in place of a secret.
pub const MARKER: &str = "[REDACTED]";

struct Patterns {
    replacements: Vec<(Regex, &'static str)>,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        // Private key blocks first: they span lines and must be removed whole.
        let mut replacements = vec![(
            Regex::new(
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
            )
            .expect("private key pattern compiles"),
            MARKER,
        )];
        // Provider key prefixes: OpenAI/Anthropic/OpenRouter `sk-…`, GitHub tokens,
        // AWS access keys, Slack tokens and Google API keys.
        replacements.push((
            Regex::new(r"\bsk-[A-Za-z0-9_-]{16,}\b").expect("sk pattern compiles"),
            MARKER,
        ));
        replacements.push((
            Regex::new(r"\bsk-or-v1-[A-Za-z0-9_-]{16,}\b").expect("sk-or pattern compiles"),
            MARKER,
        ));
        replacements.push((
            Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b").expect("github token compiles"),
            MARKER,
        ));
        replacements.push((
            Regex::new(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b").expect("github pat compiles"),
            MARKER,
        ));
        replacements.push((
            Regex::new(r"\bAKIA[0-9A-Z]{16}\b").expect("aws key compiles"),
            MARKER,
        ));
        replacements.push((
            Regex::new(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b").expect("slack token compiles"),
            MARKER,
        ));
        replacements.push((
            Regex::new(r"\bAIza[0-9A-Za-z_-]{20,}\b").expect("google key compiles"),
            MARKER,
        ));
        // Authorization headers: keep the scheme, redact the credential.
        replacements.push((
            Regex::new(r"(?i)(Bearer\s+)([A-Za-z0-9._~+/=-]{16,})").expect("bearer compiles"),
            "${1}[REDACTED]",
        ));
        // key = value / api_key: value pairs with a long value.
        replacements.push((
            Regex::new(
                r#"(?i)((?:api[_-]?key|secret(?:[_-]?key)?|access[_-]?token|auth[_-]?token|token|password|passwd|authorization)\\*\s*["']?\\*\s*[:=]\s*\\*["']?)([A-Za-z0-9_\-./+=]{16,})"#,
            )
            .expect("key/value pattern compiles"),
            "${1}[REDACTED]",
        ));
        Patterns { replacements }
    })
}

/// Replaces recognised secrets in `text` with [`MARKER`].
///
/// Returns the redacted text and how many replacements were made.
#[must_use]
pub fn redact(text: &str) -> (String, usize) {
    let mut out = text.to_owned();
    let mut total = 0usize;
    for (pattern, replacement) in &patterns().replacements {
        let matches = pattern.find_iter(&out).count();
        if matches > 0 {
            out = pattern.replace_all(&out, *replacement).into_owned();
            total += matches;
        }
    }
    (out, total)
}

/// Redacts and appends a short marker when anything was removed.
#[must_use]
pub fn redact_with_marker(text: &str) -> String {
    let (mut cleaned, count) = redact(text);
    if count > 0 {
        let _ = write!(cleaned, "\n\n[redacted {count} secret(s)]");
    }
    cleaned
}

/// Whether `text` contains something the scanner would redact.
#[must_use]
pub fn contains_secret(text: &str) -> bool {
    patterns().replacements.iter().any(|(pattern, _)| pattern.is_match(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_key_is_replaced() {
        let key = format!("sk-{}", "a".repeat(32));
        let (out, count) = redact(&format!("export OPENAI_API_KEY={key}"));
        assert_eq!(count, 1);
        assert!(!out.contains(&key));
        assert!(out.contains(MARKER));
    }

    #[test]
    fn an_openrouter_key_is_replaced() {
        let key = format!("sk-or-v1-{}", "b".repeat(32));
        let (out, _) = redact(&format!("key: {key}"));
        assert!(!out.contains(&key));
    }

    #[test]
    fn a_private_key_block_is_removed_whole() {
        let block =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----";
        let (out, count) = redact(&format!("before\n{block}\nafter"));
        assert_eq!(count, 1);
        assert!(out.starts_with("before\n"));
        assert!(out.ends_with("\nafter"));
        assert!(!out.contains("MIIEowIBAAKCAQEA"));
    }

    #[test]
    fn a_bearer_token_keeps_its_scheme() {
        let (out, count) = redact("Authorization: Bearer abcdefghijklmnopqrstuvwxyz012345");
        assert_eq!(count, 1);
        assert!(out.contains("Bearer [REDACTED]"));
    }

    #[test]
    fn a_key_value_pair_is_redacted_but_the_name_stays() {
        let (out, _) = redact("api_key = \"abcdefghijklmnop1234\"");
        assert!(out.contains("api_key = \"[REDACTED]\""));
    }

    #[test]
    fn ordinary_code_is_left_alone() {
        let code = "fn main() { let token_count = 42; println!(\"hello\"); }";
        let (out, count) = redact(code);
        assert_eq!(count, 0);
        assert_eq!(out, code);
        assert!(!contains_secret(code));
    }

    #[test]
    fn json_stays_valid_after_redaction() {
        let raw = r#"{"kind":"tool_called","input":{"api_key":"abcdefghijklmnop1234"}}"#;
        let (out, count) = redact(raw);
        assert_eq!(count, 1);
        let parsed: serde_json::Value = serde_json::from_str(&out).expect("still valid json");
        assert_eq!(parsed["input"]["api_key"], MARKER);
    }

    #[test]
    fn an_escaped_assignment_inside_a_json_string_is_redacted() {
        let raw = r#"{\"summary\":\"config api_key = \\\"abcdefghijklmnop1234\\\" done\"}"#;
        let _ = raw;
        let raw = serde_json::json!({
            "summary": "config api_key = \"abcdefghijklmnop1234\" done"
        })
        .to_string();
        let (out, count) = redact(&raw);
        assert_eq!(count, 1);
        let parsed: serde_json::Value = serde_json::from_str(&out).expect("still valid json");
        let summary = parsed["summary"].as_str().expect("summary");
        assert!(!summary.contains("abcdefghijklmnop1234"), "summary: {summary}");
        assert!(summary.contains(MARKER), "summary: {summary}");
    }
}
