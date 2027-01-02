//! Secret detection and redaction.
//!
//! Session logs, proof reports and tool output are copied, exported and sent to
//! providers. A key that appears in a log file is a credential leak with a long
//! tail, so every one of those paths passes through this module first.
//!
//! The patterns are deliberately conservative: they match well-known provider
//! key shapes, private-key blocks, bearer and basic tokens, JWTs, connection
//! strings and `key = value` assignments with long values. A false positive costs
//! one `[REDACTED]` in a log; a false negative leaks a key.
//!
//! [`RedactionAudit`] reports how many secrets were removed per category without keeping
//! any secret value, which gives users a view of what the shield caught.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

use regex::Regex;
use tc_core::{Content, Message};

/// Marker written in place of a secret.
pub const MARKER: &str = "[REDACTED]";

struct Rule {
    category: &'static str,
    pattern: Regex,
    replacement: &'static str,
}

struct Patterns {
    rules: Vec<Rule>,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let mut rules = Vec::new();
        // Private key blocks first: they span lines and must be removed whole.
        rules.push(Rule {
            category: "private-key",
            pattern: Regex::new(
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
            )
            .expect("private key pattern compiles"),
            replacement: MARKER,
        });
        // Provider key prefixes, most specific first.
        for (category, pattern) in [
            ("openrouter-key", r"\bsk-or-v1-[A-Za-z0-9_-]{16,}\b"),
            ("provider-key", r"\bsk-[A-Za-z0-9_-]{16,}\b"),
            ("github-token", r"\bgh[pousr]_[A-Za-z0-9]{20,}\b"),
            ("github-pat", r"\bgithub_pat_[A-Za-z0-9_]{20,}\b"),
            ("aws-key", r"\bAKIA[0-9A-Z]{16}\b"),
            ("slack-token", r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b"),
            ("google-key", r"\bAIza[0-9A-Za-z_-]{20,}\b"),
            ("npm-token", r"\bnpm_[A-Za-z0-9]{20,}\b"),
            ("gitlab-token", r"\bglpat-[A-Za-z0-9_-]{16,}\b"),
            ("huggingface-token", r"\bhf_[A-Za-z0-9]{20,}\b"),
            ("jwt", r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b"),
        ] {
            rules.push(Rule {
                category,
                pattern: Regex::new(pattern).expect("token pattern compiles"),
                replacement: MARKER,
            });
        }
        // Authorization headers: keep the scheme, redact the credential.
        rules.push(Rule {
            category: "bearer",
            pattern: Regex::new(r"(?i)(Bearer\s+)([A-Za-z0-9._~+/=-]{16,})")
                .expect("bearer compiles"),
            replacement: "${1}[REDACTED]",
        });
        rules.push(Rule {
            category: "basic-auth",
            pattern: Regex::new(r"(?i)(Basic\s+)([A-Za-z0-9+/=]{12,})")
                .expect("basic auth compiles"),
            replacement: "${1}[REDACTED]",
        });
        // Credentials embedded in URLs such as postgres://user:pass@host.
        rules.push(Rule {
            category: "connection-string",
            pattern: Regex::new(r"(?i)([a-z][a-z0-9+.-]*://[^/\s:@]+:)([^@\s/]{4,})(@)")
                .expect("connection string compiles"),
            replacement: "${1}[REDACTED]${3}",
        });
        // key = value / api_key: value pairs with a long value.
        rules.push(Rule {
            category: "key-value",
            pattern: Regex::new(
                r#"(?i)((?:api[_-]?key|secret(?:[_-]?key)?|access[_-]?token|auth[_-]?token|token|password|passwd|authorization)\\*\s*["']?\\*\s*[:=]\s*\\*["']?)([A-Za-z0-9_\-./+=]{16,})"#,
            )
            .expect("key/value pattern compiles"),
            replacement: "${1}[REDACTED]",
        });
        Patterns { rules }
    })
}

/// Audit summary of what the secret shield removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RedactionAudit {
    /// Total number of replacements.
    pub total: usize,
    /// Replacements per category, sorted by category name.
    pub categories: BTreeMap<&'static str, usize>,
}

impl RedactionAudit {
    /// Plain-text audit view without any secret value.
    #[must_use]
    pub fn render(&self) -> String {
        if self.total == 0 {
            return "Secret shield: nothing to redact.".to_owned();
        }
        let mut out = format!("Secret shield: redacted {} item(s).\n", self.total);
        for (category, count) in &self.categories {
            let _ = writeln!(out, "  {category}: {count}");
        }
        out
    }
}

/// Replaces recognised secrets in `text` with [`MARKER`] and returns an audit.
#[must_use]
pub fn redact_with_audit(text: &str) -> (String, RedactionAudit) {
    let mut out = text.to_owned();
    let mut audit = RedactionAudit::default();
    for rule in &patterns().rules {
        let matches = rule.pattern.find_iter(&out).count();
        if matches > 0 {
            out = rule.pattern.replace_all(&out, rule.replacement).into_owned();
            audit.total += matches;
            *audit.categories.entry(rule.category).or_insert(0) += matches;
        }
    }
    (out, audit)
}

/// Replaces recognised secrets in `text` with [`MARKER`].
///
/// Returns the redacted text and how many replacements were made.
#[must_use]
pub fn redact(text: &str) -> (String, usize) {
    let (out, audit) = redact_with_audit(text);
    (out, audit.total)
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
    patterns().rules.iter().any(|rule| rule.pattern.is_match(text))
}

fn redact_in_place(text: &mut String, total: &mut usize) {
    let (cleaned, count) = redact(text);
    if count > 0 {
        *text = cleaned;
        *total += count;
    }
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase().replace('-', "_");
    ["api_key", "apikey", "password", "passwd", "secret", "token", "authorization", "private_key"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn redact_json(value: &mut serde_json::Value, total: &mut usize) {
    match value {
        serde_json::Value::String(text) => redact_in_place(text, total),
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json(item, total);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if is_sensitive_key(key)
                    && let serde_json::Value::String(text) = item
                    && text.len() >= 8
                    && text.as_str() != MARKER
                {
                    MARKER.clone_into(text);
                    *total += 1;
                    continue;
                }
                redact_json(item, total);
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

/// Redacts secrets from conversation messages before they reach a model.
///
/// Covers text blocks, tool-call arguments and tool results. Returns the number
/// of replacements.
pub fn redact_messages(messages: &mut [Message]) -> usize {
    let mut total = 0usize;
    for message in messages {
        for block in &mut message.content {
            match block {
                Content::Text { text } => redact_in_place(text, &mut total),
                Content::ToolCall(call) => {
                    redact_json(&mut call.input, &mut total);
                    redact_in_place(&mut call.id, &mut total);
                }
                Content::ToolResult(result) => {
                    redact_in_place(&mut result.output, &mut total);
                    redact_in_place(&mut result.call_id, &mut total);
                }
            }
        }
    }
    total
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

    #[test]
    fn jwt_npm_gitlab_and_connection_strings_are_redacted() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        let (out, audit) = redact_with_audit(&format!(
            "token {jwt} npm_{} glpat-{} postgres://user:hunter2pass@db.test/app",
            "a".repeat(24),
            "b".repeat(20)
        ));
        assert!(!out.contains(jwt), "{out}");
        assert!(!out.contains("hunter2pass"), "{out}");
        assert!(out.contains("postgres://user:[REDACTED]@db.test/app"), "{out}");
        assert!(out.contains("[REDACTED]"));
        assert_eq!(audit.total, 4, "{audit:?}");
        assert!(audit.categories.contains_key("jwt"), "{audit:?}");
        assert!(audit.categories.contains_key("npm-token"), "{audit:?}");
        assert!(audit.categories.contains_key("gitlab-token"), "{audit:?}");
        assert!(
            audit.categories.contains_key("key-value")
                || audit.categories.contains_key("connection-string")
        );
    }

    #[test]
    fn audit_reports_categories_without_secret_values() {
        let secret = format!("sk-{}", "z".repeat(32));
        let (_, audit) = redact_with_audit(&format!("Authorization: Bearer {secret}"));
        assert!(audit.total >= 1);
        let rendered = audit.render();
        assert!(rendered.contains("Secret shield:"), "{rendered}");
        assert!(!rendered.contains(&secret), "{rendered}");
        assert!(!rendered.contains("zzzz"), "{rendered}");
        assert_eq!(RedactionAudit::default().render(), "Secret shield: nothing to redact.");
    }

    #[test]
    fn outgoing_messages_are_redacted_including_tool_arguments_and_results() {
        let key = format!("ghp_{}", "A".repeat(30));
        let mut messages = vec![
            Message::user(format!("please read {key}")),
            Message {
                role: tc_core::Role::Assistant,
                content: vec![
                    Content::Text { text: "api_key = \"abcdefghijklmnop1234\"".to_owned() },
                    Content::ToolCall(tc_core::ToolCall {
                        id: "call_1".to_owned(),
                        name: "read_file".to_owned(),
                        input: serde_json::json!({"path": ".env", "password": "abcdefghijklmnop1234"}),
                    }),
                ],
            },
            Message::tool_results(vec![tc_core::ToolResult {
                call_id: "call_1".to_owned(),
                output: format!("OPENAI_API_KEY={key}"),
                is_error: false,
            }]),
        ];
        let count = redact_messages(&mut messages);
        assert!(count >= 4, "count={count}");
        let rendered = serde_json::to_string(&messages).expect("serialises");
        assert!(!rendered.contains(&key), "{rendered}");
        assert!(!rendered.contains("abcdefghijklmnop1234"), "{rendered}");
        assert!(rendered.contains(MARKER), "{rendered}");
    }
}
