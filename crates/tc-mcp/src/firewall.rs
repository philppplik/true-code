//! MCP capability firewall.
//!
//! The protocol's own annotations are hints, not guarantees. When the
//! `mcp-firewall` Labs feature is enabled, every server needs an explicit
//! policy in `.truecode/mcp-firewall.toml`: an allowlist of tool names, an
//! optional deny list, optional explicit effect classes, argument limits and
//! an optional pinned server identity (a hash of the command line and env
//! variable names, never env values).
//!
//! Unknown servers and tools are denied. Every MCP call still asks for
//! approval; the firewall only narrows what can be called, it never approves
//! anything.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::config::{MCP_FILE, ServerConfig};

/// File name inside `.truecode/`.
pub const FIREWALL_FILE: &str = "mcp-firewall.toml";

/// Default serialized argument byte limit.
pub const DEFAULT_MAX_ARGUMENT_BYTES: usize = 8_192;
/// Default single string/key byte limit.
pub const DEFAULT_MAX_STRING_BYTES: usize = 2_048;
/// Default nesting depth limit (root container is depth 1).
pub const DEFAULT_MAX_DEPTH: usize = 8;
/// Default array/object item and key count limit.
pub const DEFAULT_MAX_ITEMS: usize = 128;

/// How a tool call can affect the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EffectClass {
    /// Reads data without modifying state.
    Read,
    /// Creates, updates or deletes state.
    Write,
    /// Runs a command or process.
    Execute,
    /// Performs a network request.
    Fetch,
}

impl EffectClass {
    /// Parses the lowercase config name.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read" | "readonly" | "read_only" => Some(Self::Read),
            "write" | "mutate" | "mutation" => Some(Self::Write),
            "execute" | "exec" | "run" | "shell" => Some(Self::Execute),
            "fetch" | "network" | "http" | "web" => Some(Self::Fetch),
            _ => None,
        }
    }

    /// Canonical lowercase name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Fetch => "fetch",
        }
    }
}

impl std::fmt::Display for EffectClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Per-server policy from `.truecode/mcp-firewall.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerPolicy {
    /// Tools the server may expose. Exact names or trailing `*` prefixes.
    /// An empty list allows nothing.
    pub allow: Vec<String>,
    /// Tools denied even when the allowlist would match.
    pub deny: Vec<String>,
    /// Explicit effect overrides: `tool name = "read" | "write" | "execute" | "fetch"`.
    pub effects: BTreeMap<String, String>,
    /// Optional SHA-256 hex of the server command identity.
    pub pinned_identity: Option<String>,
    /// Maximum serialized argument bytes.
    pub max_argument_bytes: usize,
    /// Maximum bytes in one argument string or key.
    pub max_string_bytes: usize,
    /// Maximum nesting depth.
    pub max_depth: usize,
    /// Maximum array/object items and object keys.
    pub max_items: usize,
}

impl Default for ServerPolicy {
    fn default() -> Self {
        Self {
            allow: Vec::new(),
            deny: Vec::new(),
            effects: BTreeMap::new(),
            pinned_identity: None,
            max_argument_bytes: DEFAULT_MAX_ARGUMENT_BYTES,
            max_string_bytes: DEFAULT_MAX_STRING_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_items: DEFAULT_MAX_ITEMS,
        }
    }
}

impl ServerPolicy {
    fn validate(&self, server: &str) -> Result<(), String> {
        if let Some(pin) = &self.pinned_identity {
            let pin = pin.trim();
            if pin.len() != 64 || !pin.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(format!(
                    "server `{server}`: pinned_identity must be a 64-character SHA-256 hex digest"
                ));
            }
        }
        for (tool, effect) in &self.effects {
            if EffectClass::parse(effect).is_none() {
                return Err(format!(
                    "server `{server}`: effect `{effect}` for tool `{tool}` is not one of read, write, execute or fetch"
                ));
            }
        }
        for (field, value) in [
            ("max_argument_bytes", self.max_argument_bytes),
            ("max_string_bytes", self.max_string_bytes),
            ("max_depth", self.max_depth),
            ("max_items", self.max_items),
        ] {
            if value == 0 {
                return Err(format!("server `{server}`: {field} must be greater than zero"));
            }
        }
        Ok(())
    }

    /// Whether `tool` is allowed by the allow/deny patterns.
    #[must_use]
    pub fn allows(&self, tool: &str) -> bool {
        let denied = self.deny.iter().any(|pattern| pattern_matches(pattern, tool));
        if denied {
            return false;
        }
        self.allow.iter().any(|pattern| pattern_matches(pattern, tool))
    }

    /// Resolves the configured effect override for a tool.
    #[must_use]
    pub fn explicit_effect(&self, tool: &str) -> Option<EffectClass> {
        self.effects.get(tool).and_then(|value| EffectClass::parse(value))
    }
}

fn pattern_matches(pattern: &str, tool: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        tool.starts_with(prefix)
    } else {
        pattern == tool
    }
}

/// All configured server policies.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpFirewall {
    /// Policies keyed by the user's server name.
    #[serde(default)]
    pub servers: BTreeMap<String, ServerPolicy>,
}

/// Why the firewall configuration could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum FirewallError {
    /// The file exists but cannot be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// File involved.
        path: String,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// The file is not valid TOML or has the wrong shape.
    #[error("{path} is not a valid MCP firewall policy: {source}")]
    Parse {
        /// File involved.
        path: String,
        /// TOML parse error.
        source: toml::de::Error,
    },
    /// A policy value is invalid.
    #[error("{path} has an invalid MCP firewall policy: {detail}")]
    Invalid {
        /// File involved.
        path: String,
        /// What was wrong.
        detail: String,
    },
}

/// A denied call, with no argument values echoed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallDenied {
    /// Server name.
    pub server: String,
    /// Tool name, or `*` for a server-level denial.
    pub tool: String,
    /// Human-readable reason.
    pub reason: String,
}

impl std::fmt::Display for FirewallDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "MCP firewall denied `{}` on server `{}`: {}",
            self.tool, self.server, self.reason
        )
    }
}

impl std::error::Error for FirewallDenied {}

/// Result of a permitted call classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassifiedCall {
    /// Classified effect of the call.
    pub effect: EffectClass,
    /// Serialized argument byte limit that applied.
    pub max_argument_bytes: usize,
}

impl McpFirewall {
    /// Loads `.truecode/mcp-firewall.toml`, or an empty (deny-all) firewall
    /// when the file does not exist.
    pub fn load(root: &Path) -> Result<Self, FirewallError> {
        let path = root.join(".truecode").join(FIREWALL_FILE);
        Self::load_from_path(&path)
    }

    /// Loads a firewall from an explicit path. A missing file is an empty
    /// firewall, which denies every server when enforced.
    pub fn load_from_path(path: &Path) -> Result<Self, FirewallError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                return Err(FirewallError::Read { path: path.display().to_string(), source });
            }
        };
        let firewall: Self = toml::from_str(&text)
            .map_err(|source| FirewallError::Parse { path: path.display().to_string(), source })?;
        for (server, policy) in &firewall.servers {
            policy.validate(server).map_err(|detail| FirewallError::Invalid {
                path: path.display().to_string(),
                detail,
            })?;
        }
        Ok(firewall)
    }

    /// The policy for a server, if one was configured.
    #[must_use]
    pub fn policy_for(&self, server: &str) -> Option<&ServerPolicy> {
        self.servers.get(server)
    }

    /// Verifies that a server has a policy and, when pinned, matches its
    /// command identity. Call this before starting a server.
    pub fn preflight(
        &self,
        server: &str,
        server_config: Option<&ServerConfig>,
    ) -> Result<(), FirewallDenied> {
        let Some(policy) = self.policy_for(server) else {
            return Err(FirewallDenied {
                server: server.to_owned(),
                tool: "*".to_owned(),
                reason: format!(
                    "no policy in .truecode/{FIREWALL_FILE}; add [servers.{server}] with an explicit allow list"
                ),
            });
        };
        if let Some(expected) = &policy.pinned_identity {
            let Some(config) = server_config else {
                return Err(FirewallDenied {
                    server: server.to_owned(),
                    tool: "*".to_owned(),
                    reason: "server is pinned but its command configuration is unavailable"
                        .to_owned(),
                });
            };
            let actual = server_identity(config);
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(FirewallDenied {
                    server: server.to_owned(),
                    tool: "*".to_owned(),
                    reason: format!(
                        "server command identity changed (pinned {}, actual {actual}); review the server command and update pinned_identity",
                        expected.trim()
                    ),
                });
            }
        }
        Ok(())
    }

    /// Checks one tool call: server policy, allow/deny list, argument limits
    /// and effect classification. Never includes argument values in errors.
    #[allow(clippy::too_many_arguments)]
    pub fn check_call(
        &self,
        server: &str,
        tool: &str,
        description: &str,
        schema: &serde_json::Value,
        input: &serde_json::Value,
        server_config: Option<&ServerConfig>,
    ) -> Result<ClassifiedCall, FirewallDenied> {
        self.preflight(server, server_config)?;
        let Some(policy) = self.policy_for(server) else {
            return Err(FirewallDenied {
                server: server.to_owned(),
                tool: tool.to_owned(),
                reason: "server has no firewall policy".to_owned(),
            });
        };
        if !policy.allows(tool) {
            return Err(FirewallDenied {
                server: server.to_owned(),
                tool: tool.to_owned(),
                reason: "tool is not on the server allowlist (or is explicitly denied)".to_owned(),
            });
        }
        check_limits(policy, server, tool, input)?;
        let effect = classify_effect(server, tool, description, schema, Some(policy));
        Ok(ClassifiedCall { effect, max_argument_bytes: policy.max_argument_bytes })
    }
}

fn deny_limit(server: &str, tool: &str, detail: String) -> FirewallDenied {
    FirewallDenied { server: server.to_owned(), tool: tool.to_owned(), reason: detail }
}

fn check_limits(
    policy: &ServerPolicy,
    server: &str,
    tool: &str,
    input: &serde_json::Value,
) -> Result<(), FirewallDenied> {
    let encoded = serde_json::to_vec(input)
        .map_err(|err| deny_limit(server, tool, format!("arguments cannot be encoded: {err}")))?;
    if encoded.len() > policy.max_argument_bytes {
        return Err(deny_limit(
            server,
            tool,
            format!(
                "arguments are {} bytes, above the {}-byte limit",
                encoded.len(),
                policy.max_argument_bytes
            ),
        ));
    }
    walk_limits(policy, server, tool, input, 1)
}

fn walk_limits(
    policy: &ServerPolicy,
    server: &str,
    tool: &str,
    value: &serde_json::Value,
    depth: usize,
) -> Result<(), FirewallDenied> {
    if depth > policy.max_depth {
        return Err(deny_limit(
            server,
            tool,
            format!("argument nesting exceeds the limit of {}", policy.max_depth),
        ));
    }
    match value {
        serde_json::Value::String(text) => {
            if text.len() > policy.max_string_bytes {
                return Err(deny_limit(
                    server,
                    tool,
                    format!(
                        "an argument string is {} bytes, above the {}-byte string limit",
                        text.len(),
                        policy.max_string_bytes
                    ),
                ));
            }
        }
        serde_json::Value::Array(items) => {
            if items.len() > policy.max_items {
                return Err(deny_limit(
                    server,
                    tool,
                    format!(
                        "an argument list has {} items, above the limit of {}",
                        items.len(),
                        policy.max_items
                    ),
                ));
            }
            for item in items {
                walk_limits(policy, server, tool, item, depth + 1)?;
            }
        }
        serde_json::Value::Object(map) => {
            if map.len() > policy.max_items {
                return Err(deny_limit(
                    server,
                    tool,
                    format!(
                        "arguments have {} keys, above the limit of {}",
                        map.len(),
                        policy.max_items
                    ),
                ));
            }
            for (key, item) in map {
                if key.len() > policy.max_string_bytes {
                    return Err(deny_limit(
                        server,
                        tool,
                        format!(
                            "an argument key is {} bytes, above the {}-byte string limit",
                            key.len(),
                            policy.max_string_bytes
                        ),
                    ));
                }
                walk_limits(policy, server, tool, item, depth + 1)?;
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
    Ok(())
}

/// Computes the stable SHA-256 identity of a server command.
///
/// Includes the command, every argument in order and the sorted environment
/// variable names. Environment values are never hashed or returned, so
/// rotating a credential does not change the identity and no secret material
/// enters the digest.
#[must_use]
pub fn server_identity(server: &ServerConfig) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"tc-mcp-server-v1\0");
    hasher.update(server.command.as_bytes());
    hasher.update([0]);
    for arg in &server.args {
        hasher.update(arg.as_bytes());
        hasher.update([0]);
    }
    hasher.update([0xff]);
    let mut keys: Vec<&str> = server.env.keys().map(String::as_str).collect();
    keys.sort_unstable();
    for key in keys {
        hasher.update(key.as_bytes());
        hasher.update([0]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Classifies a tool call by explicit policy, then deterministic name,
/// schema and description heuristics. Unknown tools default to
/// [`EffectClass::Execute`] so they stay maximally supervised.
#[must_use]
pub fn classify_effect(
    server: &str,
    tool: &str,
    description: &str,
    schema: &serde_json::Value,
    policy: Option<&ServerPolicy>,
) -> EffectClass {
    if let Some(policy) = policy
        && let Some(effect) = policy.explicit_effect(tool)
    {
        return effect;
    }
    let _ = server;
    if let Some(effect) = classify_name(tool) {
        return effect;
    }
    if let Some(effect) = classify_schema(schema) {
        return effect;
    }
    if let Some(effect) = classify_text(description) {
        return effect;
    }
    EffectClass::Execute
}

fn classify_name(tool: &str) -> Option<EffectClass> {
    let tokens = tokens(tool);
    pick_effect(&tokens)
}

fn classify_text(text: &str) -> Option<EffectClass> {
    let tokens = tokens(text);
    pick_effect(&tokens)
}

fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    let chars: Vec<char> = text.chars().collect();
    for (index, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_alphanumeric() {
            let next_lower = chars.get(index + 1).is_some_and(char::is_ascii_lowercase);
            if ch.is_ascii_uppercase() && !current.is_empty() && (previous_lower || next_lower) {
                out.push(std::mem::take(&mut current));
            }
            current.push(ch.to_ascii_lowercase());
            previous_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            previous_lower = false;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn pick_effect(tokens: &[String]) -> Option<EffectClass> {
    const EXECUTE: &[&str] =
        &["run", "exec", "execute", "shell", "command", "cmd", "spawn", "terminal", "script"];
    const FETCH: &[&str] =
        &["fetch", "http", "https", "url", "uri", "open", "browse", "web", "request", "download"];
    const WRITE: &[&str] = &[
        "write", "create", "update", "delete", "remove", "edit", "move", "rename", "append",
        "insert", "patch", "put", "post", "set", "add", "drop", "truncate", "replace", "save",
    ];
    const READ: &[&str] = &[
        "read", "readonly", "list", "get", "search", "status", "query", "inspect", "view", "show",
        "find", "stat", "head", "tail", "cat", "diff", "describe", "count", "lookup", "check",
    ];
    let has = |words: &[&str]| tokens.iter().any(|token| words.contains(&token.as_str()));
    if has(EXECUTE) {
        return Some(EffectClass::Execute);
    }
    if has(FETCH) {
        return Some(EffectClass::Fetch);
    }
    if has(WRITE) {
        return Some(EffectClass::Write);
    }
    if has(READ) {
        return Some(EffectClass::Read);
    }
    None
}

fn classify_schema(schema: &serde_json::Value) -> Option<EffectClass> {
    let properties = schema.get("properties")?.as_object()?;
    let keys: Vec<&str> = properties.keys().map(String::as_str).collect();
    let has_key = |wanted: &[&str]| keys.iter().any(|key| wanted.contains(key));
    if has_key(&["command", "argv", "script", "program", "executable", "args"]) {
        return Some(EffectClass::Execute);
    }
    if has_key(&["url", "uri", "endpoint", "href"]) {
        return Some(EffectClass::Fetch);
    }
    if has_key(&["content", "new_text", "new_string", "replacement", "body"]) {
        return Some(EffectClass::Write);
    }
    None
}

/// Renders one server policy for inspection commands.
#[must_use]
pub fn describe_policy(server: &str, policy: &ServerPolicy) -> String {
    let mut out = format!("server `{server}`:\n");
    let _ = writeln!(
        out,
        "  allow: {}",
        if policy.allow.is_empty() {
            "(nothing — deny by default)".to_owned()
        } else {
            policy.allow.join(", ")
        }
    );
    if !policy.deny.is_empty() {
        let _ = writeln!(out, "  deny: {}", policy.deny.join(", "));
    }
    if !policy.effects.is_empty() {
        let effects: Vec<String> =
            policy.effects.iter().map(|(tool, effect)| format!("{tool}={effect}")).collect();
        let _ = writeln!(out, "  effects: {}", effects.join(", "));
    }
    let _ = writeln!(
        out,
        "  limits: {} argument bytes, {} string bytes, depth {}, {} items/keys",
        policy.max_argument_bytes, policy.max_string_bytes, policy.max_depth, policy.max_items
    );
    let _ = writeln!(
        out,
        "  pinned identity: {}",
        policy.pinned_identity.as_deref().map_or("not pinned".to_owned(), |pin| {
            format!("{}…", pin.chars().take(12).collect::<String>())
        })
    );
    out
}

/// Lists policy servers for `mcp`/labs CLI output.
#[must_use]
pub fn describe_firewall(firewall: &McpFirewall) -> String {
    let mut out = String::new();
    if firewall.servers.is_empty() {
        let _ = writeln!(
            out,
            "No MCP firewall policies configured (.truecode/{FIREWALL_FILE}). When enforced, every server is denied until reviewed."
        );
        return out;
    }
    for (server, policy) in &firewall.servers {
        out.push_str(&describe_policy(server, policy));
    }
    out
}

/// The native file is separate from the main MCP server list so a broken
/// policy never takes the server list down silently.
#[must_use]
pub fn firewall_path(root: &Path) -> PathBuf {
    root.join(".truecode").join(FIREWALL_FILE)
}

/// Label used by the manifest/tool description.
pub const FIREWALL_LAB_ID: &str = "mcp-firewall";

/// Keeps the server file name referenced so both config files stay together.
#[must_use]
pub fn native_mcp_file() -> &'static str {
    MCP_FILE
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn server(command: &str, args: &[&str], env: &[(&str, &str)]) -> ServerConfig {
        ServerConfig {
            command: command.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            env: env.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect(),
            enabled: true,
        }
    }

    fn policy(allow: &[&str]) -> ServerPolicy {
        ServerPolicy {
            allow: allow.iter().map(|item| (*item).to_owned()).collect(),
            ..ServerPolicy::default()
        }
    }

    fn firewall(server: &str, policy: ServerPolicy) -> McpFirewall {
        McpFirewall { servers: BTreeMap::from([(server.to_owned(), policy)]) }
    }

    #[test]
    fn config_loads_policies_and_rejects_bad_values() {
        let dir = tempfile::tempdir().expect("temp");
        let project = dir.path().join(".truecode");
        std::fs::create_dir_all(&project).expect("dir");
        let pin = server_identity(&server("npx", &["-y", "pkg"], &[]));
        std::fs::write(
            project.join(FIREWALL_FILE),
            format!(
                "[servers.files]\nallow = [\"read_*\", \"list_directory\"]\ndeny = [\"read_secret\"]\npinned_identity = \"{pin}\"\nmax_argument_bytes = 100\nmax_string_bytes = 40\nmax_depth = 3\nmax_items = 4\n\n[servers.files.effects]\nread_text_file = \"read\"\n"
            ),
        )
        .expect("write");
        let firewall = McpFirewall::load(dir.path()).expect("load");
        let files = firewall.policy_for("files").expect("policy");
        assert!(files.allows("read_text_file"));
        assert!(!files.allows("read_secret"));
        assert_eq!(files.explicit_effect("read_text_file"), Some(EffectClass::Read));
        assert_eq!(firewall.policy_for("other"), None);

        std::fs::write(project.join(FIREWALL_FILE), "[servers.x]\npinned_identity = \"abc\"\n")
            .expect("write");
        assert!(matches!(McpFirewall::load(dir.path()), Err(FirewallError::Invalid { .. })));

        std::fs::write(
            project.join(FIREWALL_FILE),
            "[servers.x]\nallow = [\"read\"]\n[servers.x.effects]\nread = \"explode\"\n",
        )
        .expect("write");
        assert!(matches!(McpFirewall::load(dir.path()), Err(FirewallError::Invalid { .. })));
    }

    #[test]
    fn missing_firewall_file_is_deny_all_not_an_error() {
        let dir = tempfile::tempdir().expect("temp");
        let firewall = McpFirewall::load(dir.path()).expect("load");
        assert!(firewall.servers.is_empty());
        let denied = firewall
            .check_call("files", "read_text_file", "", &json!({}), &json!({}), None)
            .expect_err("no policy must deny");
        assert!(denied.reason.contains("no policy"));
    }

    #[test]
    fn allowlist_supports_exact_and_trailing_wildcards_and_deny_wins() {
        let mut p = policy(&["read_*", "list_directory"]);
        p.deny.push("read_secret".to_owned());
        assert!(p.allows("read_text_file"));
        assert!(p.allows("list_directory"));
        assert!(!p.allows("list_root"));
        assert!(!p.allows("read_secret"));
        assert!(!policy(&[]).allows("anything"));
        assert!(policy(&["*"]).allows("anything"));
    }

    #[test]
    fn unknown_tools_and_unlisted_servers_are_denied() {
        let firewall = firewall("files", policy(&["read_text_file"]));
        let ok = firewall
            .check_call("files", "read_text_file", "reads a file", &json!({}), &json!({}), None)
            .expect("allowed");
        assert_eq!(ok.effect, EffectClass::Read);
        let unknown = firewall
            .check_call("files", "delete_everything", "deletes", &json!({}), &json!({}), None)
            .expect_err("not allowlisted");
        assert!(unknown.reason.contains("allowlist"));
        let other = firewall
            .check_call("other", "read_text_file", "", &json!({}), &json!({}), None)
            .expect_err("no policy");
        assert!(other.reason.contains("no policy"));
    }

    #[test]
    fn identities_are_stable_and_ignore_environment_values() {
        let a = server("npx", &["-y", "pkg"], &[("A", "one"), ("B", "two")]);
        let b = server("npx", &["-y", "pkg"], &[("B", "changed"), ("A", "different")]);
        let c = server("npx", &["-y", "other"], &[("A", "one"), ("B", "two")]);
        assert_eq!(server_identity(&a), server_identity(&b));
        assert_ne!(server_identity(&a), server_identity(&c));
        assert_eq!(server_identity(&a).len(), 64);
        assert!(server_identity(&a).chars().all(|ch| ch.is_ascii_hexdigit()));
    }

    #[test]
    fn pinned_identity_mismatch_denies_server_and_calls() {
        let good = server("npx", &["-y", "pkg"], &[]);
        let bad = server("npx", &["-y", "evil"], &[]);
        let mut p = policy(&["read_file"]);
        p.pinned_identity = Some(server_identity(&good));
        let firewall = firewall("files", p);
        firewall.preflight("files", Some(&good)).expect("pin matches");
        let mismatch = firewall.preflight("files", Some(&bad)).expect_err("pin mismatch");
        assert!(mismatch.reason.contains("identity changed"));
        let call = firewall
            .check_call("files", "read_file", "", &json!({}), &json!({}), Some(&bad))
            .expect_err("mismatch denies call");
        assert!(call.reason.contains("identity changed"));
    }

    #[test]
    fn argument_limits_reject_without_echoing_values() {
        let mut p = policy(&["write_file"]);
        p.max_argument_bytes = 50;
        p.max_string_bytes = 20;
        p.max_depth = 2;
        p.max_items = 2;
        let firewall = firewall("files", p);
        let big = firewall
            .check_call(
                "files",
                "write_file",
                "",
                &json!({}),
                &json!({"text": "x".repeat(30)}),
                None,
            )
            .expect_err("string limit");
        assert!(big.reason.contains("string limit"));
        assert!(!big.to_string().contains("xxxx"));
        let many = firewall
            .check_call(
                "files",
                "write_file",
                "",
                &json!({}),
                &json!({"a": 1, "b": 2, "c": 3}),
                None,
            )
            .expect_err("key limit");
        assert!(many.reason.contains("keys"));
        let deep = firewall
            .check_call("files", "write_file", "", &json!({}), &json!({"a": {"b": {"c": 1}}}), None)
            .expect_err("depth limit");
        assert!(deep.reason.contains("nesting"));
        let bytes = firewall
            .check_call(
                "files",
                "write_file",
                "",
                &json!({}),
                &json!({
                    "a": "12345678901234567890",
                    "b": "12345678901234567890"
                }),
                None,
            )
            .expect_err("byte limit");
        assert!(bytes.reason.contains("above the 50-byte limit"));
    }

    #[test]
    fn explicit_effect_overrides_heuristics_and_all_four_classes_are_classified() {
        let mut p = policy(&["*"]);
        p.effects.insert("mystery".to_owned(), "fetch".to_owned());
        assert_eq!(
            classify_effect("s", "mystery", "reads a file", &json!({}), Some(&p)),
            EffectClass::Fetch
        );
        assert_eq!(classify_effect("s", "read_text_file", "", &json!({}), None), EffectClass::Read);
        assert_eq!(classify_effect("s", "delete_entry", "", &json!({}), None), EffectClass::Write);
        assert_eq!(classify_effect("s", "run_command", "", &json!({}), None), EffectClass::Execute);
        assert_eq!(classify_effect("s", "fetch_url", "", &json!({}), None), EffectClass::Fetch);
        assert_eq!(classify_effect("s", "mystery", "", &json!({}), None), EffectClass::Execute);
        assert_eq!(
            classify_effect("s", "mystery", "Runs a shell command", &json!({}), None),
            EffectClass::Execute
        );
        assert_eq!(
            classify_effect(
                "s",
                "mystery",
                "",
                &json!({"type": "object", "properties": {"url": {"type": "string"}}}),
                None
            ),
            EffectClass::Fetch
        );
        assert_eq!(
            classify_effect(
                "s",
                "mystery",
                "",
                &json!({"type": "object", "properties": {"command": {"type": "string"}}}),
                None
            ),
            EffectClass::Execute
        );
        assert_eq!(
            classify_effect(
                "s",
                "mystery",
                "",
                &json!({"type": "object", "properties": {"content": {"type": "string"}}}),
                None
            ),
            EffectClass::Write
        );
        assert_eq!(
            classify_effect("s", "http_get", "", &json!({}), None),
            EffectClass::Fetch,
            "URL words must win over read verbs"
        );
        assert_eq!(classify_effect("s", "create_issue", "", &json!({}), None), EffectClass::Write);
        assert_eq!(EffectClass::parse(" EXEC "), Some(EffectClass::Execute));
        assert_eq!(EffectClass::parse("nope"), None);
    }

    #[test]
    fn descriptions_are_rendered_without_secret_environment_values() {
        let mut p = policy(&["read_file"]);
        p.pinned_identity = Some(server_identity(&server("cmd", &[], &[])));
        let text = describe_policy("files", &p);
        assert!(text.contains("read_file"));
        assert!(text.contains("pinned identity"));
        let full = describe_firewall(&firewall("files", p.clone()));
        assert!(full.contains("files"));
        assert!(describe_firewall(&McpFirewall::default()).contains("denied"));
        assert_eq!(firewall_path(Path::new("x")), PathBuf::from("x/.truecode").join(FIREWALL_FILE));
        assert_eq!(native_mcp_file(), MCP_FILE);
        assert_eq!(FIREWALL_LAB_ID, "mcp-firewall");
    }

    #[test]
    fn tokens_split_snake_case_kebab_and_camel_case() {
        assert_eq!(tokens("readTextFile"), vec!["read", "text", "file"]);
        assert_eq!(tokens("fetch-url"), vec!["fetch", "url"]);
        assert_eq!(tokens("getHTTPStatus"), vec!["get", "http", "status"]);
    }
}
