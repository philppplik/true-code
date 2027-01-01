//! Installable MCP presets and settings-file mutations.
//!
//! Presets are convenience entries only. Installing one writes a server into
//! `settings.json`; it does not download or start anything. The actual runtime is
//! `npx` or `uvx`, which may fetch the package on first use with the user's
//! network and privileges. Environment values written through
//! [`add_custom`] are stored literally in `settings.json`, so do not commit a
//! settings file that contains a secret.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::config::McpConfig;

/// One built-in MCP server preset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPreset {
    /// Stable id used on the command line and in settings.
    pub id: &'static str,
    /// Short human-readable name.
    pub title: &'static str,
    /// What the server offers.
    pub description: &'static str,
    /// Executable to start.
    pub command: &'static str,
    /// Arguments passed to the executable.
    pub args: &'static [&'static str],
    /// Runtime and trust note shown before installing.
    pub note: &'static str,
    /// What the server can do once running.
    pub capabilities: &'static [&'static str],
    /// Environment variable names the preset needs or commonly uses.
    pub required_env: &'static [&'static str],
    /// Effect/risk class shown before install.
    pub risk: &'static str,
}

const PRESETS: &[McpPreset] = &[
    McpPreset {
        id: "filesystem",
        title: "Filesystem",
        description: "Read and write files in a directory through MCP.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-filesystem", "."],
        note: "Runs the package through npx in the project directory; npx may download it on first use.",
        capabilities: &["read files", "write files"],
        required_env: &[],
        risk: "write: can modify files in the configured directory",
    },
    McpPreset {
        id: "memory",
        title: "Memory",
        description: "A local knowledge graph that persists notes between sessions.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-memory"],
        note: "Runs through npx; npx may download the package on first use.",
        capabilities: &["read notes", "write notes"],
        required_env: &[],
        risk: "write: persists notes in a local memory file",
    },
    McpPreset {
        id: "sequential-thinking",
        title: "Sequential thinking",
        description: "Structured step-by-step reasoning helper tools.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-sequential-thinking"],
        note: "Runs through npx; npx may download the package on first use.",
        capabilities: &["reasoning helper"],
        required_env: &[],
        risk: "read-only intent: no file writes expected, server claim only",
    },
    McpPreset {
        id: "fetch",
        title: "Fetch",
        description: "Fetch web pages and convert them to text for the model.",
        command: "uvx",
        args: &["mcp-server-fetch"],
        note: "Runs through uvx; uvx may download the package on first use.",
        capabilities: &["fetch URLs", "read web pages"],
        required_env: &[],
        risk: "fetch: makes outbound network requests with the URLs you provide",
    },
    McpPreset {
        id: "git",
        title: "Git",
        description: "Read and inspect local Git repositories through MCP.",
        command: "uvx",
        args: &["mcp-server-git", "--repository", "."],
        note: "Runs through uvx in the project directory; uvx may download the package on first use.",
        capabilities: &["read repository", "inspect history"],
        required_env: &[],
        risk: "read-only intent: local repository access; server claim only",
    },
    McpPreset {
        id: "sqlite",
        title: "SQLite",
        description: "Query and modify a local SQLite database file.",
        command: "uvx",
        args: &["mcp-server-sqlite", "--db-path", "./data.db"],
        note: "Runs through uvx and uses ./data.db; uvx may download the package on first use.",
        capabilities: &["query database", "modify database"],
        required_env: &[],
        risk: "write: can modify ./data.db",
    },
];

/// Every built-in preset, in display order.
#[must_use]
pub fn presets() -> &'static [McpPreset] {
    PRESETS
}

/// Looks up one preset by id.
#[must_use]
pub fn preset(id: &str) -> Option<&'static McpPreset> {
    PRESETS.iter().find(|preset| preset.id == id)
}

/// Renders a detailed explanation of one preset, including trust metadata.
#[must_use]
pub fn explain_preset(id: &str) -> Option<String> {
    let preset = preset(id.trim())?;
    let command = if preset.args.is_empty() {
        preset.command.to_owned()
    } else {
        format!("{} {}", preset.command, preset.args.join(" "))
    };
    let mut out = format!(
        "MCP preset: {} ({})\n  description: {}\n  command: {}\n  capabilities: {}\n  required env: {}\n  risk: {}\n  trust note: {}\n\nInstalling writes only settings.json; true-code does not download or start the package. Review the exact command before running it.\n",
        preset.id,
        preset.title,
        preset.description,
        command,
        preset.capabilities.join(", "),
        if preset.required_env.is_empty() {
            "none".to_owned()
        } else {
            preset.required_env.join(", ")
        },
        preset.risk,
        preset.note
    );
    out.push_str(
        "Secrets never belong in settings.json; use environment variables or the OS keyring.\n",
    );
    Some(out)
}

/// Renders the preset catalogue for `truecode mcp presets`.
#[must_use]
pub fn render_presets() -> String {
    let mut out = String::from(
        "MCP presets (installed into settings.json; nothing is downloaded by true-code):\n",
    );
    for preset in PRESETS {
        let command = if preset.args.is_empty() {
            preset.command.to_owned()
        } else {
            format!("{} {}", preset.command, preset.args.join(" "))
        };
        let _ = writeln!(
            out,
            "\n- {} ({})\n  {}\n  command: {}\n  {}",
            preset.id, preset.title, preset.description, command, preset.note
        );
    }
    out.push_str(
        "\n\nInstall one: truecode mcp install <preset> [--name NAME] [--global]\n\
         Custom server: truecode mcp add <name> --command <cmd> [--arg ARG]...\n",
    );
    out
}

/// Resolves the settings file for a mutation.
fn settings_path(root: &Path, global: bool) -> Result<PathBuf, String> {
    if global {
        tc_config::settings::user_settings_path()
            .ok_or_else(|| "cannot determine the global settings directory".to_owned())
    } else {
        Ok(tc_config::settings::project_settings_path(root))
    }
}

/// Validates a server name used as a settings key and MCP namespace.
fn valid_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 48 || trimmed != name {
        return false;
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains("__") {
        return false;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

/// Returns the `mcpServers` object, creating it when missing.
fn servers_object<'a>(
    root: &'a mut Map<String, Value>,
    path: &Path,
) -> Result<&'a mut Map<String, Value>, String> {
    let entry = root.entry("mcpServers".to_owned()).or_insert_with(|| Value::Object(Map::new()));
    entry
        .as_object_mut()
        .ok_or_else(|| format!("{}: `mcpServers` must be a JSON object", path.display()))
}

fn read_object(path: &Path) -> Result<Map<String, Value>, String> {
    tc_config::settings::read_json_object(path).map_err(|err| err.to_string())
}

fn write_object(path: &Path, object: &Map<String, Value>) -> Result<(), String> {
    tc_config::settings::write_json_object(path, object).map_err(|err| err.to_string())
}

fn install_at(path: &Path, preset: &McpPreset, name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!(
            "invalid MCP server name `{name}` — use 1-48 letters, digits, '-', '_' or '.', starting with a letter or digit"
        ));
    }
    let mut root = read_object(path)?;
    let servers = servers_object(&mut root, path)?;
    if servers.contains_key(name) {
        return Err(format!(
            "MCP server `{name}` is already configured in {} — remove it first or choose another name",
            path.display()
        ));
    }
    let mut entry = Map::new();
    entry.insert("command".to_owned(), Value::String(preset.command.to_owned()));
    entry.insert(
        "args".to_owned(),
        Value::Array(preset.args.iter().map(|arg| Value::String((*arg).to_owned())).collect()),
    );
    entry.insert("env".to_owned(), Value::Object(Map::new()));
    entry.insert("enabled".to_owned(), Value::Bool(true));
    servers.insert(name.to_owned(), Value::Object(entry));
    write_object(path, &root)
}

/// Installs a preset into project or global `settings.json`.
///
/// # Errors
///
/// Returns an error for an unknown preset, an invalid or duplicate name, an
/// unreadable settings file, or a write failure.
pub fn install(
    preset_id: &str,
    root: &Path,
    global: bool,
    name: Option<&str>,
) -> Result<PathBuf, String> {
    let Some(found) = preset(preset_id) else {
        let ids: Vec<&str> = PRESETS.iter().map(|item| item.id).collect();
        return Err(format!("unknown MCP preset `{preset_id}` — available: {}", ids.join(", ")));
    };
    let server_name = name.unwrap_or(found.id);
    let path = settings_path(root, global)?;
    install_at(&path, found, server_name)?;
    Ok(path)
}

fn remove_at(path: &Path, name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!("invalid MCP server name `{name}`"));
    }
    let mut root = read_object(path)?;
    let Some(servers) = root.get_mut("mcpServers").and_then(Value::as_object_mut) else {
        return Err(format!("no MCP servers found in {}", path.display()));
    };
    if servers.remove(name).is_none() {
        return Err(format!("MCP server `{name}` is not configured in {}", path.display()));
    }
    write_object(path, &root)
}

/// Removes a configured server from project or global `settings.json`.
///
/// # Errors
///
/// Returns an error for an invalid name, a missing entry, or an I/O failure.
pub fn remove(name: &str, root: &Path, global: bool) -> Result<PathBuf, String> {
    let path = settings_path(root, global)?;
    remove_at(&path, name)?;
    Ok(path)
}

fn set_enabled_at(path: &Path, name: &str, enabled: bool) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!("invalid MCP server name `{name}`"));
    }
    let mut root = read_object(path)?;
    let Some(servers) = root.get_mut("mcpServers").and_then(Value::as_object_mut) else {
        return Err(format!("no MCP servers found in {}", path.display()));
    };
    let Some(entry) = servers.get_mut(name).and_then(Value::as_object_mut) else {
        return Err(format!("MCP server `{name}` is not configured in {}", path.display()));
    };
    entry.insert("enabled".to_owned(), Value::Bool(enabled));
    write_object(path, &root)
}

/// Enables or disables a configured server without removing it.
///
/// # Errors
///
/// Returns an error for an invalid name, a missing entry, or an I/O failure.
pub fn set_enabled(
    name: &str,
    root: &Path,
    global: bool,
    enabled: bool,
) -> Result<PathBuf, String> {
    let path = settings_path(root, global)?;
    set_enabled_at(&path, name, enabled)?;
    Ok(path)
}

fn add_custom_at(
    path: &Path,
    name: &str,
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!(
            "invalid MCP server name `{name}` — use 1-48 letters, digits, '-', '_' or '.', starting with a letter or digit"
        ));
    }
    let command = command.trim();
    if command.is_empty() || command.len() > 512 || command.contains('\0') {
        return Err("MCP server command must be a non-empty executable name".to_owned());
    }
    for arg in args {
        if arg.contains('\0') {
            return Err("MCP server arguments cannot contain NUL bytes".to_owned());
        }
    }
    for (key, value) in env {
        if key.trim().is_empty() || key.contains('=') || key.contains('\0') {
            return Err(format!("invalid environment variable name `{key}`"));
        }
        if value.contains('\0') {
            return Err(format!("environment value for `{key}` contains a NUL byte"));
        }
    }

    let mut root = read_object(path)?;
    let servers = servers_object(&mut root, path)?;
    if servers.contains_key(name) {
        return Err(format!(
            "MCP server `{name}` is already configured in {} — remove it first or choose another name",
            path.display()
        ));
    }
    let mut env_object = Map::new();
    for (key, value) in env {
        env_object.insert(key.clone(), Value::String(value.clone()));
    }
    let mut entry = Map::new();
    entry.insert("command".to_owned(), Value::String(command.to_owned()));
    entry.insert(
        "args".to_owned(),
        Value::Array(args.iter().map(|arg| Value::String(arg.clone())).collect()),
    );
    entry.insert("env".to_owned(), Value::Object(env_object));
    entry.insert("enabled".to_owned(), Value::Bool(true));
    servers.insert(name.to_owned(), Value::Object(entry));
    write_object(path, &root)
}

/// Adds a custom MCP server to project or global `settings.json`.
///
/// Environment values are written literally; keep secrets out of committed
/// files.
///
/// # Errors
///
/// Returns an error for an invalid name, command, argument or environment key,
/// a duplicate name, or an I/O failure.
pub fn add_custom(
    name: &str,
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    root: &Path,
    global: bool,
) -> Result<PathBuf, String> {
    let path = settings_path(root, global)?;
    add_custom_at(&path, name, command, args, env)?;
    Ok(path)
}

/// Names of every configured server visible from `root`, including global and
/// compatibility layers. A broken configuration returns an empty list and is
/// reported through tracing rather than panicking.
#[must_use]
pub fn configured_names(root: &Path) -> Vec<String> {
    match McpConfig::load(root) {
        Ok(config) => config.servers.keys().cloned().collect(),
        Err(err) => {
            tracing::warn!(error = %err, "could not list configured MCP servers");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings(dir: &Path) -> PathBuf {
        dir.join(tc_config::PROJECT_DIR).join(tc_config::settings::SETTINGS_FILE)
    }

    #[test]
    fn presets_have_unique_ids_and_commands() {
        let list = presets();
        assert!(!list.is_empty());
        let mut ids: Vec<&str> = list.iter().map(|preset| preset.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), list.len(), "preset ids must be unique");
        for item in list {
            assert!(!item.title.is_empty());
            assert!(!item.description.is_empty());
            assert!(!item.command.is_empty());
            assert!(!item.note.is_empty());
            assert!(super::preset(item.id).is_some());
        }
    }

    #[test]
    fn rendered_catalogue_names_every_preset() {
        let text = render_presets();
        for preset in presets() {
            assert!(text.contains(preset.id), "missing {} in {}", preset.id, text);
        }
        assert!(text.contains("truecode mcp install"));
    }

    #[test]
    fn install_and_remove_preserve_unrelated_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = temp_settings(dir.path());
        std::fs::create_dir_all(path.parent().expect("parent")).expect("project dir");
        std::fs::write(&path, r#"{"model": "keep-me", "labs": {"enabled": ["blood"]}}"#)
            .expect("seed settings");

        install_at(&path, &presets()[0], "filesystem").expect("install");
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read"))
            .expect("valid json");
        assert_eq!(raw["model"], "keep-me");
        assert_eq!(raw["mcpServers"]["filesystem"]["command"], presets()[0].command);
        assert_eq!(raw["mcpServers"]["filesystem"]["enabled"], Value::Bool(true));

        set_enabled_at(&path, "filesystem", false).expect("disable");
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read"))
            .expect("valid json");
        assert_eq!(raw["mcpServers"]["filesystem"]["enabled"], Value::Bool(false));

        remove_at(&path, "filesystem").expect("remove");
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read"))
            .expect("valid json");
        assert!(raw["mcpServers"].get("filesystem").is_none());
        assert_eq!(raw["labs"]["enabled"][0], "blood");
    }

    #[test]
    fn public_project_install_writes_project_settings() {
        let dir = tempfile::tempdir().expect("tempdir");

        let path = install("memory", dir.path(), false, None).expect("install");

        assert_eq!(path, temp_settings(dir.path()));
        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(raw["mcpServers"]["memory"]["command"], "npx");
    }

    #[test]
    fn duplicate_install_and_bad_names_are_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = temp_settings(dir.path());

        install_at(&path, &presets()[0], "files").expect("first install");
        let err = install_at(&path, &presets()[0], "files").expect_err("duplicate");
        assert!(err.contains("already configured"), "unexpected: {err}");

        for bad in ["", "has space", "../escape", "a__b", ".hidden", ".", ".."] {
            assert!(!valid_name(bad), "`{bad}` should be invalid");
            assert!(install_at(&path, &presets()[0], bad).is_err());
        }
        assert!(install("no-such-preset", dir.path(), false, None).is_err());
    }

    #[test]
    fn custom_servers_roundtrip_with_environment() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = temp_settings(dir.path());
        let mut env = BTreeMap::new();
        env.insert("ROOT".to_owned(), "/tmp".to_owned());
        let args = vec!["--stdio".to_owned()];

        add_custom_at(&path, "custom", "my-server", &args, &env).expect("add");

        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        let entry = &raw["mcpServers"]["custom"];
        assert_eq!(entry["command"], "my-server");
        assert_eq!(entry["args"][0], "--stdio");
        assert_eq!(entry["env"]["ROOT"], "/tmp");
        assert_eq!(entry["enabled"], Value::Bool(true));

        assert!(add_custom_at(&path, "custom", "again", &[], &env).is_err());
        assert!(add_custom_at(&path, "bad", "  ", &[], &env).is_err());
        let mut bad_env = BTreeMap::new();
        bad_env.insert("A=B".to_owned(), "x".to_owned());
        assert!(add_custom_at(&path, "bad", "cmd", &[], &bad_env).is_err());
    }

    #[test]
    fn missing_server_and_malformed_settings_are_clear_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = temp_settings(dir.path());

        let err = remove_at(&path, "ghost").expect_err("missing");
        assert!(err.contains("no MCP servers"), "unexpected: {err}");

        std::fs::create_dir_all(path.parent().expect("parent")).expect("project dir");
        std::fs::write(&path, "{ nope").expect("bad json");
        let err = install_at(&path, &presets()[0], "files").expect_err("malformed");
        assert!(err.contains("settings"), "unexpected: {err}");
    }

    #[test]
    fn mcp_servers_must_be_an_object() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = temp_settings(dir.path());
        std::fs::create_dir_all(path.parent().expect("parent")).expect("project dir");
        std::fs::write(&path, r#"{"mcpServers": []}"#).expect("bad shape");

        assert!(install_at(&path, &presets()[0], "files").is_err());
    }
}
