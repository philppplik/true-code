//! JSON settings files, per project and per device.
//!
//! The TOML files under `.truecode/` remain the primary configuration. This
//! module adds the portable `settings.json` shape many people already know from
//! other coding agents, both natively and through a read-only compatibility
//! layer for `.claude/settings.json`.
//!
//! Precedence, lowest to highest:
//!
//! 1. global `~/.claude/settings.json` (compatibility)
//! 2. global `<config_dir>/settings.json` (native)
//! 3. project `<root>/.claude/settings.json` (compatibility)
//! 4. project `<root>/.truecode/settings.json` (native)
//!
//! Missing files are fine, malformed JSON is an error. Unknown keys are kept in
//! [`Settings::extra`] so a file written for another tool still parses and a
//! later round-trip through the CLI helpers keeps those keys.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// File name of a JSON settings file.
pub const SETTINGS_FILE: &str = "settings.json";

const fn default_true() -> bool {
    true
}

const fn enabled_by_default() -> bool {
    true
}

/// Partial override for the session budget.
///
/// `f64` cannot implement `Eq`, so this type derives `PartialEq` only.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetOverride {
    /// Hard stop for a single session, in USD.
    pub session_limit_usd: Option<f64>,
    /// Percentage of the limit at which the UI starts warning.
    pub warn_at_percent: Option<u8>,
}

/// Partial override for the rolling spend limits.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitsOverride {
    /// Hard stop for one UTC day across all sessions, in USD.
    pub daily_limit_usd: Option<f64>,
    /// Hard stop for one calendar month, in USD.
    pub monthly_limit_usd: Option<f64>,
}

/// Partial override for chat-window preferences.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiOverride {
    /// Transcript detail: `compact`, `normal` or `expanded`.
    pub transcript_detail: Option<String>,
    /// Whether the animated loader is shown.
    pub loader: Option<bool>,
    /// Loader style: `ascii`, `braille` or `pulse`.
    pub loader_style: Option<String>,
    /// Whether transcript entries carry a timestamp.
    pub timestamps: Option<bool>,
    /// Whether tool entries show their arguments.
    pub tool_args: Option<bool>,
}

/// One normalised permission rule from a settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionSpec {
    /// Canonical action name, e.g. `shell`, `edit` or `subagent`.
    pub action: String,
    /// Glob or command pattern the rule applies to.
    pub resource: String,
}

/// Permission lists from a settings file.
///
/// Entries stay as raw JSON so both the simple string forms used by Claude Code
/// (`Bash(git status:*)`) and native object forms (`{action, resource}`) parse.
/// [`Self::permission_specs`] normalises them for the permission engine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionsSettings {
    /// Rules that allow a call without asking.
    pub allow: Vec<Value>,
    /// Rules that force an approval prompt.
    pub ask: Vec<Value>,
    /// Rules that refuse a call outright.
    pub deny: Vec<Value>,
}

impl PermissionsSettings {
    /// Returns the normalised rules as `(allow, ask, deny)` in file order.
    ///
    /// Malformed entries are skipped instead of rejecting the whole file. A
    /// rule that cannot be classified must not accidentally behave like a
    /// broader or narrower rule.
    #[must_use]
    pub fn permission_specs(
        &self,
    ) -> (Vec<PermissionSpec>, Vec<PermissionSpec>, Vec<PermissionSpec>) {
        let normalize = |entries: &[Value]| -> Vec<PermissionSpec> {
            entries.iter().filter_map(normalize_permission).collect()
        };
        (normalize(&self.allow), normalize(&self.ask), normalize(&self.deny))
    }
}

/// Maps Claude Code and native action names to true-code's canonical actions.
fn canonical_action(raw: &str) -> Option<&'static str> {
    let key: String =
        raw.trim().to_ascii_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    match key.as_str() {
        "bash" | "shell" | "execute" => Some("shell"),
        "read" | "readfile" | "glob" | "grep" | "listdir" => Some("read"),
        "write" | "edit" | "patch" | "multiedit" => Some("edit"),
        "webfetch" | "fetch" | "web" => Some("fetch"),
        "task" | "subagent" | "agent" => Some("subagent"),
        "git" => Some("git"),
        "deploy" => Some("deploy"),
        _ => None,
    }
}

/// Trims a resource and removes a leading `./`.
fn clean_resource(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = trimmed.strip_prefix("./").unwrap_or(trimmed);
    if cleaned.is_empty() {
        return None;
    }
    Some(cleaned.to_owned())
}

/// Normalises one raw permission entry into a [`PermissionSpec`].
fn normalize_permission(value: &Value) -> Option<PermissionSpec> {
    match value {
        Value::String(text) => normalize_permission_string(text),
        Value::Object(object) => {
            let action = object.get("action")?.as_str()?;
            let action = canonical_action(action)?;
            let resource = object.get("resource").and_then(Value::as_str)?;
            let resource = clean_resource(resource)?;
            Some(PermissionSpec { action: action.to_owned(), resource })
        }
        _ => None,
    }
}

fn normalize_permission_string(text: &str) -> Option<PermissionSpec> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(open) = trimmed.find('(')
        && trimmed.ends_with(')')
    {
        let action_raw = &trimmed[..open];
        let inner = &trimmed[open + 1..trimmed.len() - 1];
        let action = canonical_action(action_raw)?;
        let mut resource = clean_resource(inner)?;
        if action == "shell" && resource != "*" && resource.ends_with(":*") {
            let prefix = resource[..resource.len() - 2].to_owned();
            resource = format!("{prefix}*");
        }
        return Some(PermissionSpec { action: action.to_owned(), resource });
    }

    let (action_raw, resource_raw) = trimmed.split_once(':')?;
    let action = canonical_action(action_raw)?;
    let resource = clean_resource(resource_raw)?;
    Some(PermissionSpec { action: action.to_owned(), resource })
}

/// One command hook from a settings file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HookCommand {
    /// Hook type. Only empty and `command` run as shell commands.
    #[serde(rename = "type")]
    pub command_type: String,
    /// Shell command to run.
    pub command: String,
    /// Timeout in seconds, as written by Claude Code.
    pub timeout: Option<u64>,
}

/// A matcher group with one or more hooks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HookGroup {
    /// Optional installable name used by `truecode hooks remove`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Regex matched against the tool name. Absent means every tool.
    pub matcher: Option<String>,
    /// Commands to run for this matcher.
    pub hooks: Vec<HookCommand>,
}

/// Flattened hook ready for the runtime to compile and execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEntry {
    /// Optional installable name from a settings hook group.
    pub name: Option<String>,
    /// Event name, e.g. `PreToolUse`, `PostToolUse`, `SessionStart` or `Stop`.
    pub event: String,
    /// Regex matched against the tool name, if any.
    pub matcher: Option<String>,
    /// Shell command to execute.
    pub command: String,
    /// Timeout in milliseconds, converted from the seconds in settings JSON.
    pub timeout_ms: Option<u64>,
}

/// One MCP server declared in `mcpServers`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerSettings {
    /// Executable to run.
    pub command: String,
    /// Arguments passed to it.
    pub args: Vec<String>,
    /// Literal environment variables for the child process.
    pub env: BTreeMap<String, String>,
    /// Whether the server should be started.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

impl Default for McpServerSettings {
    fn default() -> Self {
        Self { command: String::new(), args: Vec::new(), env: BTreeMap::new(), enabled: true }
    }
}

/// Plugin switches from a settings file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginsSettings {
    /// Explicit allow list. Empty means all discovered plugins are eligible.
    pub enabled: Vec<String>,
    /// Plugins that must not load. This wins over every other switch.
    pub disabled: Vec<String>,
    /// Claude-style per-plugin switches, e.g. `{"my-plugin@market": true}`.
    #[serde(default, rename = "enabledPlugins")]
    pub enabled_plugins: BTreeMap<String, bool>,
}

impl PluginsSettings {
    /// Whether a plugin with this name may load.
    ///
    /// A plugin is enabled by default unless it is disabled, switched off in
    /// `enabledPlugins`, or an explicit `enabled` list excludes it.
    #[must_use]
    pub fn is_enabled(&self, name: &str) -> bool {
        let needle = name.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return false;
        }
        if self.disabled.iter().any(|item| item.trim().to_ascii_lowercase() == needle) {
            return false;
        }
        for (key, enabled) in &self.enabled_plugins {
            let lower = key.trim().to_ascii_lowercase();
            let base_matches = lower.split_once('@').is_some_and(|(base, _)| base == needle);
            if lower == needle || base_matches {
                return *enabled;
            }
        }
        if !self.enabled.is_empty() {
            return self.enabled.iter().any(|item| item.trim().to_ascii_lowercase() == needle);
        }
        true
    }

    /// Merges a higher-priority plugin layer into this one.
    pub fn merge(&mut self, other: Self) {
        for item in other.enabled {
            push_unique(&mut self.enabled, &item);
        }
        for item in other.disabled {
            push_unique(&mut self.disabled, &item);
        }
        for (name, enabled) in other.enabled_plugins {
            self.enabled_plugins.insert(name, enabled);
        }
    }
}

/// Experimental features that are explicitly opted in.
///
/// Everything is off by default. `warn` stays true unless a layer turns it off,
/// so sessions with labs enabled can say so clearly.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LabsSettings {
    /// Feature identifiers enabled for this project or device.
    pub enabled: Vec<String>,
    /// Whether to show a notice when labs features are active.
    #[serde(default = "default_true")]
    pub warn: bool,
}

impl Default for LabsSettings {
    fn default() -> Self {
        Self { enabled: Vec::new(), warn: true }
    }
}

impl LabsSettings {
    /// Whether a feature identifier is enabled. Matching is case-insensitive.
    #[must_use]
    pub fn is_enabled(&self, id: &str) -> bool {
        let needle = id.trim().to_ascii_lowercase();
        !needle.is_empty()
            && self.enabled.iter().any(|item| item.trim().to_ascii_lowercase() == needle)
    }

    /// Merges a higher-priority layer into this one.
    pub fn merge(&mut self, other: Self) {
        for item in other.enabled {
            push_unique(&mut self.enabled, &item);
        }
        self.warn = self.warn && other.warn;
    }
}

/// Appends a trimmed value when no case-insensitive match exists yet.
fn push_unique(list: &mut Vec<String>, value: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return;
    }
    if list.iter().any(|existing| existing.trim().eq_ignore_ascii_case(trimmed)) {
        return;
    }
    list.push(trimmed.to_owned());
}

/// One JSON settings layer after merging.
///
/// Every field is optional or empty by default. Unknown keys are kept in
/// [`Self::extra`] so files from other tools round-trip without loss.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Model override.
    pub model: Option<String>,
    /// Provider override.
    pub provider: Option<String>,
    /// Reasoning effort override.
    pub effort: Option<String>,
    /// System prompt override.
    pub system_prompt: Option<String>,
    /// Partial budget override.
    pub budget: Option<BudgetOverride>,
    /// Partial rolling-limit override.
    pub limits: Option<LimitsOverride>,
    /// Partial UI override.
    pub ui: Option<UiOverride>,
    /// Permission rules.
    pub permissions: PermissionsSettings,
    /// Hook groups by event name.
    pub hooks: BTreeMap<String, Vec<HookGroup>>,
    /// MCP servers by name.
    #[serde(rename = "mcpServers")]
    pub mcp_servers: BTreeMap<String, McpServerSettings>,
    /// Plugin switches.
    pub plugins: PluginsSettings,
    /// Labs feature switches.
    pub labs: LabsSettings,
    /// Keys not understood by this version, preserved for round-trips.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Settings {
    /// Loads the merged settings for `root` using the platform directories.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError`] if an existing settings file cannot be read or
    /// parsed.
    pub fn load(root: &Path) -> Result<LoadedSettings, SettingsError> {
        load(root)
    }

    /// Merges a higher-priority settings layer into this one.
    ///
    /// Scalars override when present, permission lists and hook groups append in
    /// layer order, MCP servers override by name, and lists such as labs features
    /// are unioned.
    #[allow(clippy::too_many_lines)]
    pub fn merge(&mut self, other: Self) {
        let Self {
            model,
            provider,
            effort,
            system_prompt,
            budget,
            limits,
            ui,
            permissions,
            hooks,
            mcp_servers,
            plugins,
            labs,
            mut extra,
        } = other;

        if model.is_some() {
            self.model = model;
        }
        if provider.is_some() {
            self.provider = provider;
        }
        if effort.is_some() {
            self.effort = effort;
        }
        if system_prompt.is_some() {
            self.system_prompt = system_prompt;
        }
        if let Some(other_budget) = budget {
            let target = self.budget.get_or_insert_with(BudgetOverride::default);
            if other_budget.session_limit_usd.is_some() {
                target.session_limit_usd = other_budget.session_limit_usd;
            }
            if other_budget.warn_at_percent.is_some() {
                target.warn_at_percent = other_budget.warn_at_percent;
            }
        }
        if let Some(other_limits) = limits {
            let target = self.limits.get_or_insert_with(LimitsOverride::default);
            if other_limits.daily_limit_usd.is_some() {
                target.daily_limit_usd = other_limits.daily_limit_usd;
            }
            if other_limits.monthly_limit_usd.is_some() {
                target.monthly_limit_usd = other_limits.monthly_limit_usd;
            }
        }
        if let Some(other_ui) = ui {
            let target = self.ui.get_or_insert_with(UiOverride::default);
            if other_ui.transcript_detail.is_some() {
                target.transcript_detail = other_ui.transcript_detail;
            }
            if other_ui.loader.is_some() {
                target.loader = other_ui.loader;
            }
            if other_ui.loader_style.is_some() {
                target.loader_style = other_ui.loader_style;
            }
            if other_ui.timestamps.is_some() {
                target.timestamps = other_ui.timestamps;
            }
            if other_ui.tool_args.is_some() {
                target.tool_args = other_ui.tool_args;
            }
        }

        self.permissions.allow.extend(permissions.allow);
        self.permissions.ask.extend(permissions.ask);
        self.permissions.deny.extend(permissions.deny);
        for (event, groups) in hooks {
            self.hooks.entry(event).or_default().extend(groups);
        }
        for (name, server) in mcp_servers {
            self.mcp_servers.insert(name, server);
        }
        self.plugins.merge(plugins);
        self.labs.merge(labs);
        self.extra.append(&mut extra);
    }

    /// Flattens all configured hooks in deterministic event order.
    ///
    /// Timeouts from the JSON file are in seconds and become milliseconds here.
    /// Empty commands and non-command hook types are skipped.
    #[must_use]
    pub fn hook_entries(&self) -> Vec<HookEntry> {
        let mut entries = Vec::new();
        for (event, groups) in &self.hooks {
            for group in groups {
                for hook in &group.hooks {
                    let command = hook.command.trim();
                    if command.is_empty() {
                        continue;
                    }
                    let kind = hook.command_type.trim().to_ascii_lowercase();
                    if !kind.is_empty() && kind != "command" {
                        continue;
                    }
                    let timeout_ms = hook.timeout.map(|seconds| seconds.saturating_mul(1000));
                    entries.push(HookEntry {
                        name: group.name.clone(),
                        event: event.clone(),
                        matcher: group.matcher.clone(),
                        command: command.to_owned(),
                        timeout_ms,
                    });
                }
            }
        }
        entries
    }

    /// Whether a labs feature is enabled by this layer.
    #[must_use]
    pub fn labs_enabled(&self, id: &str) -> bool {
        self.labs.is_enabled(id)
    }
}

/// Result of loading and merging every settings layer.
#[derive(Debug, Clone)]
pub struct LoadedSettings {
    /// Merged settings.
    pub settings: Settings,
    /// Existing files that contributed, lowest priority first.
    pub sources: Vec<PathBuf>,
    /// Non-fatal notes collected while loading compatibility files.
    pub warnings: Vec<String>,
}

/// Why a settings file could not be loaded or written.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// The file exists but could not be read.
    #[error("cannot read settings file {path}: {source}")]
    Read {
        /// The file involved.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// The file is not valid JSON or does not have the expected shape.
    #[error("settings file {path} is invalid: {source}")]
    Parse {
        /// The file involved.
        path: PathBuf,
        /// What the JSON parser said.
        source: serde_json::Error,
    },
    /// The file could not be written.
    #[error("cannot write settings file {path}: {source}")]
    Write {
        /// The file involved.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// A JSON file existed but its top-level value was not an object.
    #[error("settings file {path} must contain a JSON object, found {detail}")]
    Invalid {
        /// The file involved.
        path: PathBuf,
        /// What kind of JSON value was found instead.
        detail: String,
    },
}

/// Loads settings using the default per-device directories.
///
/// # Errors
///
/// Returns [`SettingsError`] if an existing settings file cannot be read or is
/// not valid JSON.
pub fn load(root: &Path) -> Result<LoadedSettings, SettingsError> {
    let global = user_dir();
    let home = home_dir();
    load_in(root, global.as_deref(), home.as_deref())
}

/// Loads settings with explicit global and home directories.
///
/// This is the deterministic entry point for tests and for callers that already
/// resolved the platform directories.
///
/// # Errors
///
/// Returns [`SettingsError`] if an existing settings file cannot be read or is
/// not valid JSON.
pub fn load_in(
    root: &Path,
    global_dir: Option<&Path>,
    home_dir: Option<&Path>,
) -> Result<LoadedSettings, SettingsError> {
    let mut layers: Vec<PathBuf> = Vec::new();
    if let Some(home) = home_dir {
        layers.push(home.join(".claude").join(SETTINGS_FILE));
    }
    if let Some(dir) = global_dir {
        layers.push(dir.join(SETTINGS_FILE));
    }
    layers.push(root.join(".claude").join(SETTINGS_FILE));
    layers.push(project_settings_path(root));

    let mut merged = Settings::default();
    let mut sources = Vec::new();
    for path in layers {
        let raw = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => return Err(SettingsError::Read { path, source }),
        };
        sources.push(path.clone());
        if raw.trim().is_empty() {
            continue;
        }
        let layer: Settings = serde_json::from_str(&raw)
            .map_err(|source| SettingsError::Parse { path: path.clone(), source })?;
        merged.merge(layer);
    }

    Ok(LoadedSettings { settings: merged, sources, warnings: Vec::new() })
}

/// Platform configuration directory for true-code, if a home directory exists.
#[must_use]
pub fn user_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "true-code").map(|dirs| dirs.config_dir().to_path_buf())
}

/// The current user's home directory, if it can be determined.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

/// Path of the project-native settings file.
#[must_use]
pub fn project_settings_path(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join(SETTINGS_FILE)
}

/// Path of the per-device native settings file.
#[must_use]
pub fn user_settings_path() -> Option<PathBuf> {
    user_dir().map(|dir| dir.join(SETTINGS_FILE))
}

/// Candidate global skill directories, highest priority first.
///
/// Missing directories are still listed; callers skip directories that do not
/// exist. The order matches the settings precedence: native first, then Claude
/// and generic agent compatibility folders.
#[must_use]
pub fn global_skill_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(user) = user_dir() {
        dirs.push(user.join("skills"));
    }
    if let Some(home) = home_dir() {
        dirs.push(home.join(".claude").join("skills"));
        dirs.push(home.join(".agents").join("skills"));
    }
    dirs
}

/// Candidate project skill directories, highest priority first.
#[must_use]
pub fn project_skill_dirs(root: &Path) -> Vec<PathBuf> {
    vec![
        root.join(crate::PROJECT_DIR).join("skills"),
        root.join(".claude").join("skills"),
        root.join(".agents").join("skills"),
    ]
}

/// Reads a JSON object from `path`, preserving unknown keys.
///
/// A missing file returns an empty object. A non-object top-level value is an
/// error rather than being overwritten silently.
///
/// # Errors
///
/// Returns [`SettingsError`] if the file cannot be read, is not valid JSON, or
/// its top-level value is not an object.
pub fn read_json_object(path: &Path) -> Result<serde_json::Map<String, Value>, SettingsError> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(serde_json::Map::new());
        }
        Err(source) => return Err(SettingsError::Read { path: path.to_path_buf(), source }),
    };
    let value: Value = serde_json::from_str(&raw)
        .map_err(|source| SettingsError::Parse { path: path.to_path_buf(), source })?;
    match value {
        Value::Object(object) => Ok(object),
        other => Err(SettingsError::Invalid {
            path: path.to_path_buf(),
            detail: json_kind(&other).to_owned(),
        }),
    }
}

/// Writes a JSON object with stable formatting and a trailing newline.
///
/// # Errors
///
/// Returns [`SettingsError`] if the file cannot be written.
pub fn write_json_object(
    path: &Path,
    object: &serde_json::Map<String, Value>,
) -> Result<(), SettingsError> {
    let mut text = serde_json::to_string_pretty(object).map_err(|err| SettingsError::Invalid {
        path: path.to_path_buf(),
        detail: err.to_string(),
    })?;
    text.push('\n');
    write_file_atomic(path, text.as_bytes())
}

/// Writes bytes to `path` through a sibling temporary file and a rename.
///
/// Parent directories are created when missing. On platforms where renaming
/// over an existing file is not allowed, the target is removed and the rename is
/// tried once more.
///
/// # Errors
///
/// Returns [`SettingsError`] if the parent directory, temporary file or target
/// cannot be written.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), SettingsError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|source| SettingsError::Write { path: path.to_path_buf(), source })?;
    }

    let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or("settings");
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    std::fs::write(&temp, bytes)
        .map_err(|source| SettingsError::Write { path: path.to_path_buf(), source })?;

    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(source) => {
            if path.exists() && std::fs::remove_file(path).is_ok() {
                match std::fs::rename(&temp, path) {
                    Ok(()) => return Ok(()),
                    Err(second) => {
                        let _ = std::fs::remove_file(&temp);
                        return Err(SettingsError::Write {
                            path: path.to_path_buf(),
                            source: second,
                        });
                    }
                }
            }
            let _ = std::fs::remove_file(&temp);
            Err(SettingsError::Write { path: path.to_path_buf(), source })
        }
    }
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(path, body).expect("write file");
    }

    #[test]
    fn defaults_are_opt_out_and_warn() {
        let dir = tempfile::tempdir().expect("temp dir");
        let loaded = load_in(dir.path(), None, None).expect("loads");
        assert!(loaded.sources.is_empty());
        assert!(loaded.warnings.is_empty());
        assert!(loaded.settings.labs.warn);
        assert!(!loaded.settings.labs.is_enabled("blood"));
        assert!(!loaded.settings.labs_enabled("anything"));
        let mcp = McpServerSettings::default();
        assert!(mcp.enabled);
        assert!(mcp.command.is_empty());
        let plugins = PluginsSettings::default();
        assert!(plugins.is_enabled("anything"));
        assert!(!plugins.is_enabled("  "));
    }

    #[test]
    fn layers_merge_in_precedence_order() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("project");
        let global = dir.path().join("config");
        let home = dir.path().join("home");
        write(
            &home.join(".claude").join(SETTINGS_FILE),
            r#"{
                "model": "global-claude",
                "labs": {"enabled": ["alpha"]},
                "permissions": {"allow": ["Bash(git status:*)"]},
                "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [
                    {"type": "command", "command": "echo global-claude"}
                ]}]}
            }"#,
        );
        write(
            &global.join(SETTINGS_FILE),
            r#"{
                "model": "global-native",
                "labs": {"enabled": ["beta"]},
                "mcpServers": {"files": {"command": "global"}}
            }"#,
        );
        write(
            &root.join(".claude").join(SETTINGS_FILE),
            r#"{
                "model": "project-claude",
                "permissions": {"allow": ["Read(./src/**)"]},
                "hooks": {"PreToolUse": [{"matcher": "Write", "hooks": [
                    {"type": "command", "command": "echo project-claude", "timeout": 5}
                ]}]}
            }"#,
        );
        write(
            &root.join(".truecode").join(SETTINGS_FILE),
            r#"{
                "model": "project-native",
                "labs": {"enabled": ["GAMMA"]},
                "mcpServers": {"files": {"command": "project", "args": ["--x"], "env": {"A": "1"}}},
                "permissions": {"deny": ["shell:git push*"]}
            }"#,
        );

        let loaded = load_in(&root, Some(&global), Some(&home)).expect("loads");
        assert_eq!(loaded.settings.model.as_deref(), Some("project-native"));
        assert_eq!(loaded.sources.len(), 4);
        assert_eq!(
            loaded.sources,
            vec![
                home.join(".claude").join(SETTINGS_FILE),
                global.join(SETTINGS_FILE),
                root.join(".claude").join(SETTINGS_FILE),
                root.join(".truecode").join(SETTINGS_FILE),
            ]
        );

        assert_eq!(
            loaded.settings.labs.enabled,
            vec!["alpha".to_owned(), "beta".to_owned(), "GAMMA".to_owned()]
        );
        assert!(loaded.settings.labs.is_enabled("gamma"));
        assert!(!loaded.settings.labs.is_enabled("delta"));

        let hooks = loaded.settings.hook_entries();
        assert_eq!(hooks.len(), 2);
        assert_eq!(hooks[0].event, "PreToolUse");
        assert_eq!(hooks[0].matcher.as_deref(), Some("Bash"));
        assert_eq!(hooks[0].command, "echo global-claude");
        assert_eq!(hooks[0].timeout_ms, None);
        assert_eq!(hooks[1].matcher.as_deref(), Some("Write"));
        assert_eq!(hooks[1].command, "echo project-claude");
        assert_eq!(hooks[1].timeout_ms, Some(5_000));

        let server = &loaded.settings.mcp_servers["files"];
        assert_eq!(server.command, "project");
        assert_eq!(server.args, vec!["--x".to_owned()]);
        assert_eq!(server.env["A"], "1");
        assert!(server.enabled);

        let (allow, ask, deny) = loaded.settings.permissions.permission_specs();
        assert!(ask.is_empty());
        assert_eq!(
            allow,
            vec![
                PermissionSpec { action: "shell".to_owned(), resource: "git status*".to_owned() },
                PermissionSpec { action: "read".to_owned(), resource: "src/**".to_owned() },
            ]
        );
        assert_eq!(
            deny,
            vec![PermissionSpec { action: "shell".to_owned(), resource: "git push*".to_owned() }]
        );
    }

    #[test]
    fn permission_forms_are_normalised() {
        let settings: PermissionsSettings = serde_json::from_value(serde_json::json!({
            "allow": [
                "Bash(git status:*)",
                "Bash(npm test)",
                "Bash(*)",
                "Read(./src/**)",
                "Write(docs/a.md)",
                "WebFetch(example.com)",
                "Task(reviewer)",
                "shell:git push*",
                {"action": "Edit", "resource": "./README.md"},
                {"action": "deploy", "resource": "vercel *"},
                "not-an-action",
                {"action": "nope", "resource": "x"},
                {"resource": "missing-action"},
                42
            ],
            "ask": ["Edit(secrets/**)"],
            "deny": ["Deploy(prod)"]
        }))
        .expect("permissions parse");

        let (allow, ask, deny) = settings.permission_specs();
        let pairs: Vec<(&str, &str)> =
            allow.iter().map(|spec| (spec.action.as_str(), spec.resource.as_str())).collect();
        assert_eq!(
            pairs,
            vec![
                ("shell", "git status*"),
                ("shell", "npm test"),
                ("shell", "*"),
                ("read", "src/**"),
                ("edit", "docs/a.md"),
                ("fetch", "example.com"),
                ("subagent", "reviewer"),
                ("shell", "git push*"),
                ("edit", "README.md"),
                ("deploy", "vercel *"),
            ]
        );
        assert_eq!(ask[0].action, "edit");
        assert_eq!(ask[0].resource, "secrets/**");
        assert_eq!(deny[0].action, "deploy");
        assert_eq!(deny[0].resource, "prod");
    }

    #[test]
    fn hooks_skip_non_command_and_convert_timeouts() {
        let settings = Settings {
            hooks: BTreeMap::from([
                (
                    "PostToolUse".to_owned(),
                    vec![HookGroup {
                        name: None,
                        matcher: Some("write_file".to_owned()),
                        hooks: vec![
                            HookCommand {
                                command_type: String::new(),
                                command: "cargo fmt".to_owned(),
                                timeout: None,
                            },
                            HookCommand {
                                command_type: "command".to_owned(),
                                command: "  ".to_owned(),
                                timeout: Some(10),
                            },
                        ],
                    }],
                ),
                (
                    "PreToolUse".to_owned(),
                    vec![HookGroup {
                        name: None,
                        matcher: None,
                        hooks: vec![
                            HookCommand {
                                command_type: "prompt".to_owned(),
                                command: "ignored".to_owned(),
                                timeout: None,
                            },
                            HookCommand {
                                command_type: "command".to_owned(),
                                command: "guard".to_owned(),
                                timeout: Some(2),
                            },
                        ],
                    }],
                ),
            ]),
            ..Settings::default()
        };

        let entries = settings.hook_entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].event, "PostToolUse");
        assert_eq!(entries[0].command, "cargo fmt");
        assert_eq!(entries[0].timeout_ms, None);
        assert_eq!(entries[1].event, "PreToolUse");
        assert_eq!(entries[1].command, "guard");
        assert_eq!(entries[1].timeout_ms, Some(2_000));
    }

    #[test]
    fn partial_overrides_merge_field_by_field() {
        let mut base = Settings {
            budget: Some(BudgetOverride {
                session_limit_usd: Some(5.0),
                warn_at_percent: Some(70),
            }),
            limits: Some(LimitsOverride {
                daily_limit_usd: Some(2.0),
                monthly_limit_usd: Some(20.0),
            }),
            ui: Some(UiOverride {
                transcript_detail: Some("compact".to_owned()),
                loader: Some(true),
                loader_style: Some("ascii".to_owned()),
                timestamps: Some(false),
                tool_args: Some(true),
            }),
            ..Settings::default()
        };
        let higher = Settings {
            budget: Some(BudgetOverride { session_limit_usd: None, warn_at_percent: Some(80) }),
            limits: Some(LimitsOverride { daily_limit_usd: None, monthly_limit_usd: Some(30.0) }),
            ui: Some(UiOverride {
                transcript_detail: None,
                loader: Some(false),
                loader_style: None,
                timestamps: Some(true),
                tool_args: None,
            }),
            ..Settings::default()
        };

        base.merge(higher);

        let budget = base.budget.expect("budget");
        assert_eq!(budget.session_limit_usd, Some(5.0));
        assert_eq!(budget.warn_at_percent, Some(80));
        let limits = base.limits.expect("limits");
        assert_eq!(limits.daily_limit_usd, Some(2.0));
        assert_eq!(limits.monthly_limit_usd, Some(30.0));
        let ui = base.ui.expect("ui");
        assert_eq!(ui.transcript_detail.as_deref(), Some("compact"));
        assert_eq!(ui.loader, Some(false));
        assert_eq!(ui.loader_style.as_deref(), Some("ascii"));
        assert_eq!(ui.timestamps, Some(true));
        assert_eq!(ui.tool_args, Some(true));
    }

    #[test]
    fn plugins_respect_disabled_map_and_allow_list() {
        let mut plugins: PluginsSettings = serde_json::from_value(serde_json::json!({
            "disabled": ["off"],
            "enabledPlugins": {"team@market": false, "solo@market": true}
        }))
        .expect("plugins parse");
        assert!(!plugins.is_enabled("off"));
        assert!(!plugins.is_enabled("team"));
        assert!(!plugins.is_enabled("team@market"));
        assert!(plugins.is_enabled("solo"));
        assert!(plugins.is_enabled("solo@market"));
        assert!(plugins.is_enabled("anything-else"));

        plugins.enabled = vec!["only-this".to_owned()];
        assert!(plugins.is_enabled("only-this"));
        assert!(!plugins.is_enabled("anything-else"));

        plugins.merge(PluginsSettings {
            enabled: vec!["ONLY-THIS".to_owned(), "second".to_owned()],
            disabled: vec!["off".to_owned()],
            enabled_plugins: BTreeMap::from([("team@market".to_owned(), true)]),
        });
        assert_eq!(plugins.enabled, vec!["only-this".to_owned(), "second".to_owned()]);
        assert_eq!(plugins.disabled, vec!["off".to_owned()]);
        assert!(plugins.is_enabled("second"));
    }

    #[test]
    fn labs_warn_false_in_higher_layer_sticks() {
        let settings: Settings =
            serde_json::from_str(r#"{"labs": {"enabled": ["blood"]}}"#).expect("parses");
        assert!(settings.labs.warn);
        let settings: Settings =
            serde_json::from_str(r#"{"labs": {"enabled": ["blood"], "warn": false}}"#)
                .expect("parses");
        assert!(!settings.labs.warn);

        let mut merged = Settings::default();
        merged.merge(Settings {
            labs: LabsSettings { enabled: vec!["A".to_owned()], warn: false },
            ..Settings::default()
        });
        merged.merge(Settings::default());
        assert!(!merged.labs.warn);
        assert!(merged.labs.is_enabled("a"));
    }

    #[test]
    fn malformed_json_is_an_error_with_the_path() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("project");
        let path = root.join(".truecode").join(SETTINGS_FILE);
        write(&path, "{ not json");
        let err = load_in(&root, None, None).expect_err("must fail");
        assert!(matches!(&err, SettingsError::Parse { .. }));
        assert!(err.to_string().contains("settings.json"), "unexpected: {err}");
    }

    #[test]
    fn missing_file_is_default_and_unknown_keys_round_trip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nested").join("settings.json");
        assert!(read_json_object(&path).expect("missing is fine").is_empty());

        let mut object = serde_json::Map::new();
        object.insert("model".to_owned(), Value::String("m".to_owned()));
        object.insert("unknownKey".to_owned(), serde_json::json!({"keep": true}));
        write_json_object(&path, &object).expect("write");

        let read = read_json_object(&path).expect("read back");
        assert_eq!(read["model"], "m");
        assert_eq!(read["unknownKey"]["keep"], true);

        let mut replacement = serde_json::Map::new();
        replacement.insert("provider".to_owned(), Value::String("openai".to_owned()));
        write_json_object(&path, &replacement).expect("overwrite");
        let read = read_json_object(&path).expect("read overwritten");
        assert_eq!(read["provider"], "openai");
        assert!(!read.contains_key("model"));
    }

    #[test]
    fn non_object_json_is_refused_instead_of_overwritten() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("settings.json");
        write(&path, "[1, 2, 3]");
        let err = read_json_object(&path).expect_err("must fail");
        assert!(matches!(&err, SettingsError::Invalid { detail, .. } if detail == "array"));
    }

    #[test]
    fn helpers_resolve_project_paths() {
        let root = Path::new("/tmp/example");
        assert_eq!(project_settings_path(root), root.join(".truecode").join(SETTINGS_FILE));
        let skills = project_skill_dirs(root);
        assert_eq!(skills.len(), 3);
        assert!(skills[0].ends_with(".truecode/skills"));
        assert!(skills[1].ends_with(".claude/skills"));
        assert!(skills[2].ends_with(".agents/skills"));
    }
}
