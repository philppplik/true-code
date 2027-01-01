//! Which servers to start.
//!
//! `.truecode/mcp.toml` stays the native project file. The same servers can also
//! come from project and global `settings.json`, from `.claude/settings.json`
//! compatibility layers, or from a project `.mcp.json`. Higher layers override
//! servers by name.
//!
//! Precedence, lowest to highest:
//!
//! 1. `<root>/.mcp.json`
//! 2. project/global `settings.json` and `.claude/settings.json` (through the
//!    layered settings loader)
//! 3. `<root>/.truecode/mcp.toml`
//!
//! The server list is kept apart from the main config so a broken paste cannot
//! take the model and budget settings down with it.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

/// File name inside `.truecode/`.
pub const MCP_FILE: &str = "mcp.toml";

/// Claude-compatible project-level MCP file name.
pub const COMPAT_MCP_FILE: &str = ".mcp.json";

/// Everything read from the MCP configuration layers.
#[derive(Debug, Default, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    /// Servers by name. The name becomes part of every tool id, so it is chosen
    /// by the user rather than reported by the server: a server cannot rename
    /// itself into another one's namespace.
    #[serde(default)]
    pub servers: BTreeMap<String, ServerConfig>,
}

/// One server.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Executable to run, e.g. `npx`.
    pub command: String,

    /// Arguments passed to it.
    #[serde(default)]
    pub args: Vec<String>,

    /// Extra environment variables for the child process.
    ///
    /// Values are literal. There is deliberately no `${VAR}` expansion: a config
    /// file that can read the ambient environment is a config file that can
    /// forward a credential somewhere the user did not look.
    #[serde(default)]
    pub env: BTreeMap<String, String>,

    /// Set to false to keep a server configured but stopped.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

impl ServerConfig {
    /// Adapts a settings-file server entry to the runtime shape.
    #[must_use]
    pub fn from_settings(settings: &tc_config::settings::McpServerSettings) -> Self {
        Self {
            command: settings.command.clone(),
            args: settings.args.clone(),
            env: settings.env.clone(),
            enabled: settings.enabled,
        }
    }
}

impl From<&tc_config::settings::McpServerSettings> for ServerConfig {
    fn from(value: &tc_config::settings::McpServerSettings) -> Self {
        Self::from_settings(value)
    }
}

const fn enabled_by_default() -> bool {
    true
}

/// Why a server list could not be read.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file exists but could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file involved.
        path: String,
        /// The underlying error.
        source: std::io::Error,
    },

    /// The file is not valid TOML, or does not match the expected shape.
    #[error("{path} is not a valid MCP server list: {source}")]
    Parse {
        /// The file involved.
        path: String,
        /// What TOML said.
        source: toml::de::Error,
    },

    /// A JSON MCP file is malformed or has the wrong shape.
    #[error("{path} is not a valid MCP server list: {detail}")]
    Invalid {
        /// The file involved.
        path: String,
        /// What was wrong with it.
        detail: String,
    },

    /// A settings file could not be loaded.
    #[error("cannot load MCP settings: {0}")]
    Settings(String),
}

/// Project `.mcp.json`, using the same shape as Claude Code.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CompatFile {
    #[serde(rename = "mcpServers")]
    mcp_servers: BTreeMap<String, tc_config::settings::McpServerSettings>,
}

impl McpConfig {
    /// Loads every MCP configuration layer using the default per-device paths.
    ///
    /// A missing file is not an error — most projects have no MCP servers — but
    /// a malformed one is. Silently ignoring a typo would leave the user
    /// wondering why a tool they configured never appeared.
    ///
    /// # Errors
    ///
    /// Returns an error if an existing settings file or MCP server list cannot
    /// be read or parsed.
    pub fn load(root: &Path) -> Result<Self, ConfigError> {
        let loaded = tc_config::settings::load(root)
            .map_err(|err| ConfigError::Settings(err.to_string()))?;
        Self::load_with_settings(root, &loaded.settings)
    }

    /// Loads `.mcp.json`, `.truecode/mcp.toml`, and the already-resolved
    /// settings layer. Useful for tests and callers that load settings once.
    ///
    /// # Errors
    ///
    /// Returns an error if an existing MCP file cannot be read or parsed.
    pub fn load_with_settings(
        root: &Path,
        settings: &tc_config::settings::Settings,
    ) -> Result<Self, ConfigError> {
        let mut servers = BTreeMap::new();

        // 1. Claude-compatible project `.mcp.json`, lowest priority.
        let compat_path = root.join(COMPAT_MCP_FILE);
        if compat_path.exists() {
            let raw = std::fs::read_to_string(&compat_path).map_err(|source| {
                ConfigError::Read { path: compat_path.display().to_string(), source }
            })?;
            if !raw.trim().is_empty() {
                let value: serde_json::Value =
                    serde_json::from_str(&raw).map_err(|err| ConfigError::Invalid {
                        path: compat_path.display().to_string(),
                        detail: err.to_string(),
                    })?;
                if !value.is_object() {
                    return Err(ConfigError::Invalid {
                        path: compat_path.display().to_string(),
                        detail: "expected a JSON object with an `mcpServers` map".to_owned(),
                    });
                }
                let parsed: CompatFile =
                    serde_json::from_value(value).map_err(|err| ConfigError::Invalid {
                        path: compat_path.display().to_string(),
                        detail: err.to_string(),
                    })?;
                merge_settings_servers(&mut servers, &parsed.mcp_servers, &compat_path);
            }
        }

        // 2. Merged settings layers (global, project, Claude, native).
        let settings_path = tc_config::settings::project_settings_path(root);
        merge_settings_servers(&mut servers, &settings.mcp_servers, &settings_path);

        // 3. Native project `mcp.toml`, highest priority.
        let toml_path = root.join(tc_config::PROJECT_DIR).join(MCP_FILE);
        let text = match std::fs::read_to_string(&toml_path) {
            Ok(text) => Some(text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(source) => {
                return Err(ConfigError::Read { path: toml_path.display().to_string(), source });
            }
        };
        if let Some(text) = text {
            let native: Self = toml::from_str(&text).map_err(|source| ConfigError::Parse {
                path: toml_path.display().to_string(),
                source,
            })?;
            servers.extend(native.servers);
        }

        Ok(Self { servers })
    }

    /// The servers that should actually be started.
    pub fn enabled(&self) -> impl Iterator<Item = (&String, &ServerConfig)> {
        self.servers.iter().filter(|(_, server)| server.enabled)
    }
}

/// Copies settings entries into the runtime map, skipping entries without a
/// command (for example an HTTP server type this client does not support).
fn merge_settings_servers(
    servers: &mut BTreeMap<String, ServerConfig>,
    incoming: &BTreeMap<String, tc_config::settings::McpServerSettings>,
    source: &Path,
) {
    for (name, entry) in incoming {
        if entry.command.trim().is_empty() {
            tracing::warn!(
                server = name.as_str(),
                path = %source.display(),
                "skipping MCP server with no command"
            );
            continue;
        }
        servers.insert(name.clone(), ServerConfig::from_settings(entry));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, body: &str) {
        let project = dir.join(tc_config::PROJECT_DIR);
        std::fs::create_dir_all(&project).expect("create project dir");
        std::fs::write(project.join(MCP_FILE), body).expect("write mcp.toml");
    }

    fn write_settings(dir: &Path, body: &str) {
        let project = dir.join(tc_config::PROJECT_DIR);
        std::fs::create_dir_all(&project).expect("create project dir");
        std::fs::write(project.join(tc_config::settings::SETTINGS_FILE), body)
            .expect("write settings.json");
    }

    fn load_local(root: &Path) -> Result<McpConfig, ConfigError> {
        // Explicitly ignore the machine's real global settings so tests are
        // deterministic.
        let loaded = tc_config::settings::load_in(root, None, None)
            .map_err(|err| ConfigError::Settings(err.to_string()))?;
        McpConfig::load_with_settings(root, &loaded.settings)
    }

    #[test]
    fn a_project_with_no_server_list_is_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");

        let config = load_local(dir.path()).expect("a missing file is fine");

        assert!(config.servers.is_empty());
    }

    #[test]
    fn a_malformed_list_is_reported_rather_than_ignored() {
        // Ignoring it would leave the user waiting for a tool that never arrives.
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "servers = oops");

        assert!(load_local(dir.path()).is_err());
    }

    #[test]
    fn an_unknown_key_is_refused_rather_than_silently_dropped() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "[servers.files]\ncommand = \"x\"\ncmd = \"typo\"\n");

        let err = load_local(dir.path()).expect_err("the typo is caught");

        assert!(err.to_string().contains("mcp.toml"), "unexpected: {err}");
    }

    #[test]
    fn servers_are_enabled_unless_turned_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(
            dir.path(),
            "[servers.files]\ncommand = \"a\"\n\n[servers.db]\ncommand = \"b\"\nenabled = false\n",
        );

        let config = load_local(dir.path()).expect("parses");
        let running: Vec<_> = config.enabled().map(|(name, _)| name.as_str()).collect();

        assert_eq!(running, ["files"]);
    }

    #[test]
    fn arguments_and_environment_are_read_as_given() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(
            dir.path(),
            "[servers.files]\ncommand = \"npx\"\nargs = [\"-y\", \"pkg\"]\n\
             [servers.files.env]\nROOT = \"/tmp\"\n",
        );

        let config = load_local(dir.path()).expect("parses");
        let server = &config.servers["files"];

        assert_eq!(server.args, ["-y", "pkg"]);
        assert_eq!(server.env["ROOT"], "/tmp");
    }

    #[test]
    fn settings_json_servers_are_loaded() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_settings(
            dir.path(),
            r#"{
                "mcpServers": {
                    "files": {
                        "command": "npx",
                        "args": ["-y", "server-filesystem"],
                        "env": {"ROOT": "."},
                        "enabled": true
                    },
                    "off": {"command": "node", "enabled": false}
                }
            }"#,
        );

        let config = load_local(dir.path()).expect("parses settings");

        assert_eq!(config.servers["files"].command, "npx");
        assert_eq!(config.servers["files"].args, ["-y", "server-filesystem"]);
        assert_eq!(config.servers["files"].env["ROOT"], ".");
        assert!(!config.servers["off"].enabled);
        let running: Vec<_> = config.enabled().map(|(name, _)| name.as_str()).collect();
        assert_eq!(running, ["files"]);
    }

    #[test]
    fn claude_compat_settings_and_mcp_json_are_loaded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let claude = dir.path().join(".claude");
        std::fs::create_dir_all(&claude).expect("claude dir");
        std::fs::write(
            claude.join("settings.json"),
            r#"{"mcpServers": {"shared": {"command": "from-claude"}}}"#,
        )
        .expect("write claude settings");
        std::fs::write(
            dir.path().join(COMPAT_MCP_FILE),
            r#"{"mcpServers": {"legacy": {"command": "from-mcp-json"}}}"#,
        )
        .expect("write mcp json");

        let config = load_local(dir.path()).expect("parses compat layers");

        assert_eq!(config.servers["legacy"].command, "from-mcp-json");
        assert_eq!(config.servers["shared"].command, "from-claude");
    }

    #[test]
    fn mcp_toml_overrides_settings_by_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_settings(
            dir.path(),
            r#"{"mcpServers": {"files": {"command": "from-settings", "enabled": false}}}"#,
        );
        write(dir.path(), "[servers.files]\ncommand = \"from-toml\"\nenabled = true\n");

        let config = load_local(dir.path()).expect("parses both layers");
        let server = &config.servers["files"];

        assert_eq!(server.command, "from-toml");
        assert!(server.enabled);
    }

    #[test]
    fn malformed_settings_are_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_settings(dir.path(), "{ not json");

        let err = load_local(dir.path()).expect_err("malformed settings are an error");

        assert!(err.to_string().contains("settings"), "unexpected: {err}");
    }

    #[test]
    fn malformed_mcp_json_is_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(COMPAT_MCP_FILE), "[]").expect("write bad mcp json");

        let err = load_local(dir.path()).expect_err("wrong shape is an error");

        assert!(err.to_string().contains(".mcp.json"), "unexpected: {err}");
    }

    #[test]
    fn entries_without_a_command_are_skipped() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_settings(
            dir.path(),
            r#"{"mcpServers": {"remote": {"url": "https://example.invalid/mcp"}}}"#,
        );

        let config = load_local(dir.path()).expect("parses");

        assert!(!config.servers.contains_key("remote"));
    }
}
