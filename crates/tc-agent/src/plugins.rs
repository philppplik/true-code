//! Installable plugins with Claude Code-compatible discovery.
//!
//! A plugin is a directory with a JSON manifest (`plugin.json`) that bundles
//! commands, agents, skills, hooks and MCP servers. Plugins are plain files:
//! they are never downloaded automatically by a session, and hooks or MCP
//! servers inside a plugin run with the user's privileges. Installing one is
//! therefore an explicit action, and `truecode plugins` shows what each plugin
//! contributes before it is enabled.
//!
//! Native plugins live under `.truecode/plugins/<name>/` (project) and the
//! platform configuration directory's `plugins/` folder (global). For
//! compatibility, `.claude/plugins/<name>/` with either `plugin.json` or
//! `.claude-plugin/plugin.json` is read as well.
//!
//! Project plugins take precedence over global plugins, and native folders take
//! precedence over compatibility folders when names collide.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use serde_json::Value;
use tc_config::settings::{HookEntry, McpServerSettings, PluginsSettings, Settings};

/// Manifest file name inside a plugin directory.
pub const PLUGIN_MANIFEST: &str = "plugin.json";

/// Folder holding a Claude-compatible manifest inside a plugin directory.
pub const CLAUDE_MANIFEST_DIR: &str = ".claude-plugin";

/// Maximum files copied while installing one plugin.
const MAX_PLUGIN_FILES: usize = 1_000;

/// Maximum total bytes copied while installing one plugin.
const MAX_PLUGIN_BYTES: u64 = 20 * 1024 * 1024;

/// Maximum hook entries read from one plugin.
const MAX_PLUGIN_HOOKS: usize = 100;

/// One discovered plugin and its contribution summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginInfo {
    /// Plugin name from the manifest, or the folder name when absent.
    pub name: String,
    /// Version string from the manifest (`0.0.0` when absent).
    pub version: String,
    /// One-line description from the manifest.
    pub description: String,
    /// Directory holding the plugin.
    pub path: PathBuf,
    /// `project` or `global`.
    pub scope: String,
    /// Whether the plugin came from a `.claude/plugins` folder.
    pub compatible: bool,
    /// Whether settings allow the plugin to load.
    pub enabled: bool,
    /// Markdown command files contributed by the plugin.
    pub commands: Vec<PathBuf>,
    /// Markdown agent files contributed by the plugin.
    pub agents: Vec<PathBuf>,
    /// Directories holding skills contributed by the plugin.
    pub skill_dirs: Vec<PathBuf>,
    /// Number of hook commands contributed by the plugin.
    pub hook_count: usize,
    /// Names of MCP servers contributed by the plugin.
    pub mcp_servers: Vec<String>,
    /// Why the plugin is disabled, if a contribution path or file was unsafe.
    pub error: Option<String>,
}

/// Result of scanning every plugin root.
#[derive(Debug, Clone, Default)]
pub struct PluginCatalog {
    /// Discovered plugins, highest precedence first.
    pub plugins: Vec<PluginInfo>,
    /// Non-fatal problems found while scanning.
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PathList {
    One(String),
    Many(Vec<String>),
}

impl PathList {
    fn items(&self) -> Vec<&str> {
        match self {
            Self::One(path) => vec![path.as_str()],
            Self::Many(paths) => paths.iter().map(String::as_str).collect(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Manifest {
    name: String,
    version: String,
    description: String,
    commands: Option<PathList>,
    agents: Option<PathList>,
    skills: Option<PathList>,
    hooks: Option<Value>,
    #[serde(rename = "mcpServers")]
    mcp_servers: Option<Value>,
}

#[derive(Debug)]
struct LoadedPlugin {
    info: PluginInfo,
    hooks: Vec<HookEntry>,
    mcp: BTreeMap<String, McpServerSettings>,
}

#[derive(Debug, Default)]
struct CopyState {
    files: usize,
    bytes: u64,
}

/// Validates a plugin name before it is used in a path or command.
fn validate_plugin_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("plugin name must not be empty".to_owned());
    }
    if trimmed.len() > 64 {
        return Err("plugin name must be at most 64 characters".to_owned());
    }
    if trimmed.starts_with('.') {
        return Err(format!("plugin name `{trimmed}` must not start with a dot"));
    }
    if trimmed
        .chars()
        .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.'))
    {
        return Err(format!(
            "plugin name `{trimmed}` may only contain letters, digits, '-', '_' and '.'"
        ));
    }
    Ok(())
}

/// Validates an MCP server name read from a plugin manifest.
fn validate_server_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(format!("invalid MCP server name `{name}`"));
    }
    if trimmed
        .chars()
        .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.'))
    {
        return Err(format!(
            "MCP server name `{trimmed}` may only contain letters, digits, '-', '_' and '.'"
        ));
    }
    Ok(())
}

/// Resolves a manifest-relative path and refuses anything outside `base`.
fn safe_join(base: &Path, raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("path must not be empty".to_owned());
    }
    if raw.contains('\0') {
        return Err("path contains a NUL byte".to_owned());
    }
    let relative = Path::new(raw);
    if relative.is_absolute() {
        return Err(format!("path `{raw}` must be relative to the plugin directory"));
    }
    for component in relative.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => return Err(format!("path `{raw}` must stay inside the plugin directory")),
        }
    }
    let joined = base.join(relative);
    if joined.exists() {
        let base_canon = base
            .canonicalize()
            .map_err(|err| format!("cannot resolve plugin directory {}: {err}", base.display()))?;
        let target_canon = joined
            .canonicalize()
            .map_err(|err| format!("cannot resolve {}: {err}", joined.display()))?;
        if !target_canon.starts_with(&base_canon) {
            return Err(format!("path `{raw}` escapes the plugin directory"));
        }
    }
    Ok(joined)
}

/// Returns the manifest path inside a plugin directory, if one exists.
fn manifest_path(dir: &Path) -> Option<PathBuf> {
    let native = dir.join(PLUGIN_MANIFEST);
    if native.is_file() {
        return Some(native);
    }
    let compatible = dir.join(CLAUDE_MANIFEST_DIR).join(PLUGIN_MANIFEST);
    if compatible.is_file() {
        return Some(compatible);
    }
    None
}

/// Reads and parses a plugin manifest.
fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|err| format!("{} is not valid plugin JSON: {err}", path.display()))
}

/// Reads a JSON value, treating a missing file as `None`.
fn read_json_value(path: &Path, what: &str) -> Result<Option<Value>, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("cannot read {} {what}: {err}", path.display())),
    };
    serde_json::from_str(&raw)
        .map(Some)
        .map_err(|err| format!("{} {what} is not valid JSON: {err}", path.display()))
}

fn has_markdown_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

/// Collects Markdown files from configured paths, defaulting to one directory.
fn collect_markdown(
    plugin_dir: &Path,
    list: Option<&PathList>,
    default_rel: &str,
    label: &str,
    errors: &mut Vec<String>,
) -> Vec<PathBuf> {
    let configured: Vec<String> = match list {
        Some(list) => list.items().into_iter().map(str::to_owned).collect(),
        None => vec![default_rel.to_owned()],
    };
    let mut files = Vec::new();
    for raw in configured {
        let path = match safe_join(plugin_dir, &raw) {
            Ok(path) => path,
            Err(err) => {
                errors.push(format!("{label} path rejected: {err}"));
                continue;
            }
        };
        if path.is_file() {
            if has_markdown_extension(&path) && !files.contains(&path) {
                files.push(path);
            }
            continue;
        }
        let Ok(read) = std::fs::read_dir(&path) else {
            continue;
        };
        let mut entries: Vec<PathBuf> =
            read.flatten().map(|entry| entry.path()).filter(|entry| entry.is_file()).collect();
        entries.sort();
        for entry in entries {
            if has_markdown_extension(&entry) && !files.contains(&entry) {
                files.push(entry);
            }
        }
    }
    files.sort();
    files.dedup();
    files.truncate(MAX_PLUGIN_FILES);
    files
}

/// Collects skill directories from configured paths, defaulting to `skills`.
fn collect_dirs(
    plugin_dir: &Path,
    list: Option<&PathList>,
    default_rel: &str,
    label: &str,
    errors: &mut Vec<String>,
) -> Vec<PathBuf> {
    let configured: Vec<String> = match list {
        Some(list) => list.items().into_iter().map(str::to_owned).collect(),
        None => vec![default_rel.to_owned()],
    };
    let mut dirs = Vec::new();
    for raw in configured {
        let path = match safe_join(plugin_dir, &raw) {
            Ok(path) => path,
            Err(err) => {
                errors.push(format!("{label} path rejected: {err}"));
                continue;
            }
        };
        if path.is_dir() {
            if !dirs.contains(&path) {
                dirs.push(path);
            }
        } else if path.exists() {
            errors.push(format!("{label} path {} is not a directory", path.display()));
        }
    }
    dirs
}

/// Parses Claude-style hook groups into flattened [`HookEntry`] values.
fn parse_hooks_value(value: &Value) -> Result<Vec<HookEntry>, String> {
    let object = value.as_object().ok_or_else(|| "hooks must be a JSON object".to_owned())?;
    let events = match object.get("hooks") {
        Some(Value::Object(inner)) => inner,
        Some(_) => return Err("hooks.hooks must be a JSON object".to_owned()),
        None => object,
    };
    let mut entries = Vec::new();
    for (event, groups_value) in events {
        let Some(groups) = groups_value.as_array() else {
            return Err(format!("hooks for `{event}` must be an array"));
        };
        for group in groups {
            let Some(group_object) = group.as_object() else {
                return Err(format!("a hook group for `{event}` must be an object"));
            };
            let matcher = group_object
                .get("matcher")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|matcher| !matcher.is_empty())
                .map(str::to_owned);
            let Some(hooks_value) = group_object.get("hooks") else {
                continue;
            };
            let Some(hooks) = hooks_value.as_array() else {
                return Err(format!("hooks for `{event}` must be an array"));
            };
            for hook in hooks {
                let Some(hook_object) = hook.as_object() else {
                    continue;
                };
                let kind = hook_object
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("command")
                    .trim()
                    .to_ascii_lowercase();
                if !kind.is_empty() && kind != "command" {
                    continue;
                }
                let Some(command) = hook_object
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|command| !command.is_empty())
                else {
                    continue;
                };
                let timeout_ms = hook_object
                    .get("timeout")
                    .and_then(Value::as_u64)
                    .map(|secs| secs.saturating_mul(1000));
                entries.push(HookEntry {
                    name: None,
                    event: event.clone(),
                    matcher: matcher.clone(),
                    command: command.to_owned(),
                    timeout_ms,
                });
                if entries.len() >= MAX_PLUGIN_HOOKS {
                    return Ok(entries);
                }
            }
        }
    }
    Ok(entries)
}

/// Parses an MCP server map from inline JSON or an `.mcp.json` file.
fn parse_mcp_value(value: &Value) -> Result<BTreeMap<String, McpServerSettings>, String> {
    let object = value.as_object().ok_or_else(|| "mcpServers must be a JSON object".to_owned())?;
    let servers = match object.get("mcpServers") {
        Some(Value::Object(inner)) => inner,
        Some(_) => return Err("mcpServers must be a JSON object".to_owned()),
        None => object,
    };
    let mut parsed = BTreeMap::new();
    for (name, raw) in servers {
        validate_server_name(name)?;
        let server: McpServerSettings = serde_json::from_value(raw.clone())
            .map_err(|err| format!("MCP server `{name}` is invalid: {err}"))?;
        if server.command.trim().is_empty() {
            return Err(format!("MCP server `{name}` has no command"));
        }
        parsed.insert(name.clone(), server);
    }
    Ok(parsed)
}

/// Loads one plugin directory, collecting contributions and problems.
#[allow(clippy::too_many_lines, clippy::single_match, clippy::single_match_else)]
fn load_plugin(
    dir: &Path,
    dir_name: &str,
    scope: &str,
    compatible: bool,
    switches: &PluginsSettings,
) -> Result<LoadedPlugin, String> {
    let path = manifest_path(dir).ok_or_else(|| "missing plugin.json".to_owned())?;
    let manifest = read_manifest(&path)?;
    let raw_name = manifest.name.trim();
    let name = if raw_name.is_empty() { dir_name } else { raw_name };
    validate_plugin_name(name)?;
    let name = name.to_owned();

    let mut errors = Vec::new();
    let commands =
        collect_markdown(dir, manifest.commands.as_ref(), "commands", "command", &mut errors);
    let agents = collect_markdown(dir, manifest.agents.as_ref(), "agents", "agent", &mut errors);
    let skill_dirs = collect_dirs(dir, manifest.skills.as_ref(), "skills", "skill", &mut errors);

    let hooks = match manifest.hooks.as_ref() {
        Some(Value::String(relative)) => match safe_join(dir, relative) {
            Ok(path) => match read_json_value(&path, "hooks file")? {
                Some(value) => match parse_hooks_value(&value) {
                    Ok(entries) => entries,
                    Err(err) => {
                        errors.push(format!("hooks: {err}"));
                        Vec::new()
                    }
                },
                None => {
                    errors.push(format!("hooks file `{relative}` does not exist"));
                    Vec::new()
                }
            },
            Err(err) => {
                errors.push(format!("hooks path rejected: {err}"));
                Vec::new()
            }
        },
        Some(value) => match parse_hooks_value(value) {
            Ok(entries) => entries,
            Err(err) => {
                errors.push(format!("hooks: {err}"));
                Vec::new()
            }
        },
        None => {
            let mut entries = Vec::new();
            for relative in ["hooks/hooks.json", "hooks.json"] {
                let Ok(path) = safe_join(dir, relative) else {
                    continue;
                };
                match read_json_value(&path, "hooks file")? {
                    Some(value) => {
                        match parse_hooks_value(&value) {
                            Ok(parsed) => entries = parsed,
                            Err(err) => errors.push(format!("{relative}: {err}")),
                        }
                        break;
                    }
                    None => {}
                }
            }
            entries
        }
    };

    let mcp = match manifest.mcp_servers.as_ref() {
        Some(Value::String(relative)) => match safe_join(dir, relative) {
            Ok(path) => match read_json_value(&path, "MCP config")? {
                Some(value) => match parse_mcp_value(&value) {
                    Ok(servers) => servers,
                    Err(err) => {
                        errors.push(format!("mcpServers: {err}"));
                        BTreeMap::new()
                    }
                },
                None => {
                    errors.push(format!("MCP config `{relative}` does not exist"));
                    BTreeMap::new()
                }
            },
            Err(err) => {
                errors.push(format!("mcpServers path rejected: {err}"));
                BTreeMap::new()
            }
        },
        Some(value) => match parse_mcp_value(value) {
            Ok(servers) => servers,
            Err(err) => {
                errors.push(format!("mcpServers: {err}"));
                BTreeMap::new()
            }
        },
        None => match safe_join(dir, ".mcp.json") {
            Ok(path) => match read_json_value(&path, "MCP config")? {
                Some(value) => match parse_mcp_value(&value) {
                    Ok(servers) => servers,
                    Err(err) => {
                        errors.push(format!(".mcp.json: {err}"));
                        BTreeMap::new()
                    }
                },
                None => BTreeMap::new(),
            },
            Err(err) => {
                errors.push(format!(".mcp.json path rejected: {err}"));
                BTreeMap::new()
            }
        },
    };

    let error = if errors.is_empty() { None } else { Some(errors.join("; ")) };
    let enabled = switches.is_enabled(&name) && error.is_none();
    let version = if manifest.version.trim().is_empty() {
        "0.0.0".to_owned()
    } else {
        manifest.version.trim().to_owned()
    };
    let info = PluginInfo {
        name,
        version,
        description: manifest.description.trim().to_owned(),
        path: dir.to_path_buf(),
        scope: scope.to_owned(),
        compatible,
        enabled,
        commands,
        agents,
        skill_dirs,
        hook_count: hooks.len(),
        mcp_servers: mcp.keys().cloned().collect(),
        error,
    };
    Ok(LoadedPlugin { info, hooks, mcp })
}

/// Plugin directories in precedence order: project native, project Claude,
/// global native, global Claude.
fn plugin_roots(root: &Path) -> Vec<(PathBuf, &'static str, bool)> {
    let mut roots = vec![
        (root.join(tc_config::PROJECT_DIR).join("plugins"), "project", false),
        (root.join(".claude").join("plugins"), "project", true),
    ];
    if let Some(user) = tc_config::settings::user_dir() {
        roots.push((user.join("plugins"), "global", false));
    }
    if let Some(home) = tc_config::settings::home_dir() {
        roots.push((home.join(".claude").join("plugins"), "global", true));
    }
    roots
}

/// Loads plugin switches from settings, keeping warnings on parse errors.
fn switches_for(root: &Path) -> (PluginsSettings, Vec<String>) {
    match Settings::load(root) {
        Ok(loaded) => (loaded.settings.plugins, loaded.warnings),
        Err(err) => (PluginsSettings::default(), vec![format!("plugin settings ignored: {err}")]),
    }
}

/// Scans all plugin roots with explicit switches.
fn scan_with_switches(root: &Path, switches: &PluginsSettings) -> (Vec<LoadedPlugin>, Vec<String>) {
    let mut loaded = Vec::new();
    let mut warnings = Vec::new();
    let mut seen = BTreeSet::new();
    for (plugins_root, scope, compatible) in plugin_roots(root) {
        let Ok(read) = std::fs::read_dir(&plugins_root) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = read
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && manifest_path(path).is_some())
            .collect();
        paths.sort();
        for path in paths {
            let dir_name =
                path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_owned();
            match load_plugin(&path, &dir_name, scope, compatible, switches) {
                Ok(plugin) => {
                    if seen.insert(plugin.info.name.to_ascii_lowercase()) {
                        loaded.push(plugin);
                    }
                }
                Err(err) => warnings.push(format!("{}: {err}", path.display())),
            }
        }
    }
    (loaded, warnings)
}

/// Discovers every plugin under the project and per-device roots.
///
/// Malformed manifests and unreadable folders are reported as warnings instead
/// of stopping the scan, so one broken plugin cannot hide every other one.
#[must_use]
pub fn discover(root: &Path) -> PluginCatalog {
    let (switches, mut warnings) = switches_for(root);
    let (loaded, scan_warnings) = scan_with_switches(root, &switches);
    warnings.extend(scan_warnings);
    PluginCatalog { plugins: loaded.into_iter().map(|plugin| plugin.info).collect(), warnings }
}

/// Renders the installed plugins and what they contribute.
#[must_use]
pub fn describe(root: &Path) -> String {
    let catalog = discover(root);
    let mut out = String::new();
    if catalog.plugins.is_empty() {
        out.push_str("No plugins installed.\n\n");
        out.push_str("Plugins live in .truecode/plugins/<name>/ or the global plugins folder.\n");
        out.push_str("Install one: truecode plugins add <path-or-git-url> [--global]\n");
        out.push_str("Scaffold one: truecode plugins init <name> [--global]\n");
        out.push_str("Remove one: truecode plugins remove <name> [--global]\n");
    } else {
        out.push_str("Plugins (plugins can add hooks and MCP servers that execute code):\n");
        for plugin in &catalog.plugins {
            let status = if let Some(error) = &plugin.error {
                format!("invalid: {error}")
            } else if plugin.enabled {
                "enabled".to_owned()
            } else {
                "disabled".to_owned()
            };
            let kind = if plugin.compatible { "compat" } else { "native" };
            let _ = writeln!(
                out,
                "- {} {} [{}, {}, {}] — {}",
                plugin.name, plugin.version, plugin.scope, kind, status, plugin.description
            );
            let _ = writeln!(out, "    path: {}", plugin.path.display());
            let _ = writeln!(
                out,
                "    commands: {}, agents: {}, skill dirs: {}, hooks: {}, MCP: {}",
                plugin.commands.len(),
                plugin.agents.len(),
                plugin.skill_dirs.len(),
                plugin.hook_count,
                if plugin.mcp_servers.is_empty() {
                    "none".to_owned()
                } else {
                    plugin.mcp_servers.join(", ")
                }
            );
        }
        out.push_str(
            "\nInstall: truecode plugins add <path-or-git-url> [--global]\n\
             Scaffold: truecode plugins init <name> [--global]\n\
             Remove: truecode plugins remove <name> [--global]\n",
        );
    }
    if !catalog.warnings.is_empty() {
        out.push_str("\nWarnings:\n");
        for warning in &catalog.warnings {
            let _ = writeln!(out, "- {warning}");
        }
    }
    out
}

/// Skill directories from enabled plugins, in precedence order.
#[must_use]
pub fn skill_dirs(root: &Path) -> Vec<PathBuf> {
    let (switches, _) = switches_for(root);
    let (loaded, _) = scan_with_switches(root, &switches);
    let mut dirs = Vec::new();
    for plugin in loaded.into_iter().filter(|plugin| plugin.info.enabled) {
        for dir in plugin.info.skill_dirs {
            if dir.is_dir() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

/// Markdown command files from enabled plugins, in precedence order.
#[must_use]
pub fn command_files(root: &Path) -> Vec<PathBuf> {
    let (switches, _) = switches_for(root);
    let (loaded, _) = scan_with_switches(root, &switches);
    let mut files = Vec::new();
    for plugin in loaded.into_iter().filter(|plugin| plugin.info.enabled) {
        for file in plugin.info.commands {
            if file.is_file() && !files.contains(&file) {
                files.push(file);
            }
        }
    }
    files
}

/// Markdown agent files from enabled plugins, in precedence order.
#[must_use]
pub fn agent_files(root: &Path) -> Vec<PathBuf> {
    let (switches, _) = switches_for(root);
    let (loaded, _) = scan_with_switches(root, &switches);
    let mut files = Vec::new();
    for plugin in loaded.into_iter().filter(|plugin| plugin.info.enabled) {
        for file in plugin.info.agents {
            if file.is_file() && !files.contains(&file) {
                files.push(file);
            }
        }
    }
    files
}

/// MCP servers contributed by enabled plugins. Higher-precedence plugins win
/// when two plugins declare the same server name.
#[must_use]
pub fn collect_mcp_servers(root: &Path) -> BTreeMap<String, McpServerSettings> {
    let (switches, _) = switches_for(root);
    let (loaded, _) = scan_with_switches(root, &switches);
    let mut servers = BTreeMap::new();
    for plugin in loaded.into_iter().rev().filter(|plugin| plugin.info.enabled) {
        for (name, server) in plugin.mcp {
            servers.insert(name, server);
        }
    }
    servers
}

/// Hook entries contributed by enabled plugins, in precedence order.
#[must_use]
pub fn collect_hooks(root: &Path) -> Vec<HookEntry> {
    let (switches, _) = switches_for(root);
    let (loaded, _) = scan_with_switches(root, &switches);
    let mut hooks = Vec::new();
    for plugin in loaded.into_iter().filter(|plugin| plugin.info.enabled) {
        hooks.extend(plugin.hooks);
    }
    hooks
}

/// The plugin directory inside a project or the per-device configuration dir.
fn plugins_root(root: &Path, global: bool) -> Result<PathBuf, String> {
    if global {
        let user = tc_config::settings::user_dir()
            .ok_or_else(|| "cannot determine the user configuration directory".to_owned())?;
        Ok(user.join("plugins"))
    } else {
        Ok(root.join(tc_config::PROJECT_DIR).join("plugins"))
    }
}

fn looks_like_git_url(source: &str) -> bool {
    let source = source.trim();
    source.starts_with("http://")
        || source.starts_with("https://")
        || source.starts_with("git@")
        || source.starts_with("ssh://")
        || source.to_ascii_lowercase().ends_with(".git")
}

/// Copies a plugin tree with bounds and without following symlinks.
fn copy_tree_limited(source: &Path, destination: &Path) -> Result<(), String> {
    let mut state = CopyState::default();
    copy_dir(source, destination, &mut state)
}

#[allow(clippy::too_many_lines)]
fn copy_dir(source: &Path, destination: &Path, state: &mut CopyState) -> Result<(), String> {
    std::fs::create_dir_all(destination)
        .map_err(|err| format!("cannot create directory {}: {err}", destination.display()))?;
    let read = std::fs::read_dir(source)
        .map_err(|err| format!("cannot read directory {}: {err}", source.display()))?;
    let mut entries: Vec<_> = read
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("cannot read directory {}: {err}", source.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let file_type = entry
            .file_type()
            .map_err(|err| format!("cannot inspect {}: {err}", entry.path().display()))?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if matches!(name_text.as_ref(), ".git" | "node_modules" | "target") {
            continue;
        }
        let from = entry.path();
        let to = destination.join(&name);
        if file_type.is_dir() {
            copy_dir(&from, &to, state)?;
        } else if file_type.is_file() {
            state.files += 1;
            if state.files > MAX_PLUGIN_FILES {
                return Err(format!(
                    "plugin has more than {MAX_PLUGIN_FILES} files; refusing to install"
                ));
            }
            let metadata = entry
                .metadata()
                .map_err(|err| format!("cannot inspect {}: {err}", from.display()))?;
            state.bytes = state.bytes.saturating_add(metadata.len());
            if state.bytes > MAX_PLUGIN_BYTES {
                return Err(format!(
                    "plugin is larger than {} MB; refusing to install",
                    MAX_PLUGIN_BYTES / (1024 * 1024)
                ));
            }
            std::fs::copy(&from, &to).map_err(|err| {
                format!("cannot copy {} to {}: {err}", from.display(), to.display())
            })?;
        }
    }
    Ok(())
}

/// Installs a plugin directory into the project or global plugins folder.
fn install_dir(
    source: &Path,
    root: &Path,
    global: bool,
    override_name: Option<&str>,
) -> Result<PathBuf, String> {
    let canonical_source = source
        .canonicalize()
        .map_err(|err| format!("cannot resolve plugin source {}: {err}", source.display()))?;
    if !canonical_source.is_dir() {
        return Err(format!("plugin source {} is not a directory", source.display()));
    }
    let manifest_file = manifest_path(&canonical_source).ok_or_else(|| {
        format!("{} has no plugin.json or .claude-plugin/plugin.json", source.display())
    })?;
    let manifest = read_manifest(&manifest_file)?;
    let directory_name =
        canonical_source.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let manifest_name =
        if manifest.name.trim().is_empty() { directory_name } else { manifest.name.trim() };
    let name =
        override_name.map(str::trim).filter(|name| !name.is_empty()).unwrap_or(manifest_name);
    validate_plugin_name(name)?;

    let destination_root = plugins_root(root, global)?;
    let destination = destination_root.join(name);
    if destination.exists() {
        return Err(format!(
            "plugin `{name}` is already installed at {} — remove it first with `truecode plugins remove {name}`",
            destination.display()
        ));
    }
    if canonical_source
        == destination_root.canonicalize().unwrap_or_else(|_| destination_root.clone())
    {
        return Err("cannot install a plugin directory into itself".to_owned());
    }
    std::fs::create_dir_all(&destination_root).map_err(|err| {
        format!("cannot create plugins directory {}: {err}", destination_root.display())
    })?;
    let result = copy_tree_limited(&canonical_source, &destination);
    if let Err(err) = result {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(err);
    }
    Ok(destination)
}

/// Installs a plugin from a local directory or a git URL.
///
/// Git sources are cloned with `git clone --depth 1` into a temporary folder,
/// validated, and copied into the project (default) or global plugins folder.
/// The command is never run through a shell, and an existing destination is
/// never overwritten.
pub fn install(
    source: &str,
    root: &Path,
    global: bool,
    name: Option<&str>,
) -> Result<PathBuf, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("plugin source must not be empty".to_owned());
    }
    if !looks_like_git_url(source) {
        return install_dir(Path::new(source), root, global, name);
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let base = std::env::temp_dir().join(format!("truecode-plugin-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&base)
        .map_err(|err| format!("cannot create temporary folder {}: {err}", base.display()))?;
    let clone_dir = base.join("plugin");
    let result = (|| -> Result<PathBuf, String> {
        let output = Command::new("git")
            .args(["clone", "--depth", "1", "--", source])
            .arg(&clone_dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .map_err(|err| format!("cannot run git clone for `{source}`: {err}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            return Err(format!(
                "git clone failed for `{source}`: {}",
                if detail.is_empty() { "unknown error" } else { detail }
            ));
        }
        install_dir(&clone_dir, root, global, name)
    })();
    let _ = std::fs::remove_dir_all(&base);
    result
}

/// Removes an installed plugin from the selected scope.
///
/// Native plugins are checked before compatibility plugins. The target must be
/// a real directory inside a plugins root and must contain a manifest.
pub fn remove(name: &str, root: &Path, global: bool) -> Result<PathBuf, String> {
    let name = name.trim();
    validate_plugin_name(name)?;
    let mut roots = Vec::new();
    if global {
        if let Some(user) = tc_config::settings::user_dir() {
            roots.push(user.join("plugins"));
        }
        if let Some(home) = tc_config::settings::home_dir() {
            roots.push(home.join(".claude").join("plugins"));
        }
    } else {
        roots.push(root.join(tc_config::PROJECT_DIR).join("plugins"));
        roots.push(root.join(".claude").join("plugins"));
    }
    for plugins_dir in roots {
        let candidate = plugins_dir.join(name);
        if !candidate.is_dir() || manifest_path(&candidate).is_none() {
            continue;
        }
        let metadata = candidate
            .symlink_metadata()
            .map_err(|err| format!("cannot inspect {}: {err}", candidate.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "refusing to remove plugin `{name}`: {} is a symbolic link",
                candidate.display()
            ));
        }
        let canonical_root = plugins_dir
            .canonicalize()
            .map_err(|err| format!("cannot resolve {}: {err}", plugins_dir.display()))?;
        let canonical_target = candidate
            .canonicalize()
            .map_err(|err| format!("cannot resolve {}: {err}", candidate.display()))?;
        if !canonical_target.starts_with(&canonical_root) {
            return Err(format!(
                "refusing to remove plugin `{name}`: target is outside {}",
                plugins_dir.display()
            ));
        }
        std::fs::remove_dir_all(&canonical_target)
            .map_err(|err| format!("cannot remove {}: {err}", candidate.display()))?;
        return Ok(candidate);
    }
    Err(format!(
        "plugin `{name}` is not installed in the {} plugins folder",
        if global { "global" } else { "project" }
    ))
}

/// Creates a minimal plugin scaffold with a command, a skill and empty hook/MCP
/// files.
pub fn scaffold(name: &str, root: &Path, global: bool) -> Result<PathBuf, String> {
    let name = name.trim();
    validate_plugin_name(name)?;
    let plugins_dir = plugins_root(root, global)?;
    let destination = plugins_dir.join(name);
    if destination.exists() {
        return Err(format!("plugin `{name}` already exists at {}", destination.display()));
    }
    let write = |path: &Path, content: &str| -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
        }
        std::fs::write(path, content)
            .map_err(|err| format!("cannot write {}: {err}", path.display()))
    };
    let result = (|| -> Result<(), String> {
        let manifest = serde_json::json!({
            "name": name,
            "version": "0.1.0",
            "description": "Local true-code plugin",
            "commands": "commands",
            "agents": "agents",
            "skills": "skills",
            "hooks": "hooks/hooks.json",
            "mcpServers": ".mcp.json"
        });
        let mut manifest_text = serde_json::to_string_pretty(&manifest)
            .map_err(|err| format!("cannot encode plugin manifest: {err}"))?;
        manifest_text.push('\n');
        write(&destination.join(PLUGIN_MANIFEST), &manifest_text)?;
        write(
            &destination.join("commands").join("hello.md"),
            "---\n\
             description: Greet the user with this project's context\n\
             argument-hint: [name]\n\
             ---\n\
             Read AGENTS.md if it exists, then greet $ARGUMENTS in one short sentence.\n",
        )?;
        write(
            &destination.join("skills").join("example").join("SKILL.md"),
            "---\n\
             name: example\n\
             description: Example plugin skill\n\
             ---\n\
             Explain how this plugin helps this project.\n",
        )?;
        std::fs::create_dir_all(destination.join("agents"))
            .map_err(|err| format!("cannot create agents directory: {err}"))?;
        write(&destination.join("hooks").join("hooks.json"), "{\n  \"hooks\": {}\n}\n")?;
        write(&destination.join(".mcp.json"), "{\n  \"mcpServers\": {}\n}\n")?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(err);
    }
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(path, content).expect("write file");
    }

    fn write_plugin(root: &Path, base: &str, dir: &str, manifest: &str) {
        let plugin = root.join(base).join("plugins").join(dir);
        write(&plugin.join(PLUGIN_MANIFEST), manifest);
        write(
            &plugin.join("commands").join("review.md"),
            "---\ndescription: Review\n---\nReview this.\n",
        );
        write(&plugin.join("agents").join("helper.md"), "---\ndescription: Helper\n---\nHelp.\n");
        write(
            &plugin.join("skills").join("demo").join("SKILL.md"),
            "---\nname: demo\ndescription: Demo skill\n---\nDo demo.\n",
        );
        write(
            &plugin.join("hooks").join("hooks.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"echo hook","timeout":5}]}]}}"#,
        );
        write(
            &plugin.join(".mcp.json"),
            r#"{"mcpServers":{"demo":{"command":"demo-mcp","args":["--flag"]}}}"#,
        );
    }

    fn enabled_switches() -> PluginsSettings {
        PluginsSettings::default()
    }

    #[test]
    fn project_plugin_is_discovered_with_contributions() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_plugin(
            dir.path(),
            ".truecode",
            "demo",
            r#"{"name":"demo","version":"1.2.3","description":"Demo plugin"}"#,
        );

        let (plugins, warnings) = scan_with_switches(dir.path(), &enabled_switches());
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        assert_eq!(plugins.len(), 1);
        let plugin = &plugins[0];
        assert_eq!(plugin.info.name, "demo");
        assert_eq!(plugin.info.version, "1.2.3");
        assert_eq!(plugin.info.description, "Demo plugin");
        assert_eq!(plugin.info.scope, "project");
        assert!(!plugin.info.compatible);
        assert!(plugin.info.enabled);
        assert_eq!(plugin.info.commands.len(), 1);
        assert_eq!(plugin.info.agents.len(), 1);
        assert_eq!(plugin.info.skill_dirs.len(), 1);
        assert_eq!(plugin.info.hook_count, 1);
        assert_eq!(plugin.info.mcp_servers, vec!["demo".to_owned()]);
        assert_eq!(plugin.hooks.len(), 1);
        assert_eq!(plugin.hooks[0].event, "PreToolUse");
        assert_eq!(plugin.hooks[0].matcher.as_deref(), Some("Bash"));
        assert_eq!(plugin.hooks[0].timeout_ms, Some(5_000));
        assert!(plugin.mcp.contains_key("demo"));
    }

    #[test]
    fn claude_compat_plugin_is_discovered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin = dir.path().join(".claude").join("plugins").join("compat");
        write(
            &plugin.join(CLAUDE_MANIFEST_DIR).join(PLUGIN_MANIFEST),
            r#"{"name":"compat","version":"0.2.0","description":"Claude style"}"#,
        );
        write(&plugin.join("commands").join("hello.md"), "---\ndescription: Hello\n---\nSay hi.\n");

        let (plugins, warnings) = scan_with_switches(dir.path(), &enabled_switches());
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        assert_eq!(plugins.len(), 1);
        assert!(plugins[0].info.compatible);
        assert_eq!(plugins[0].info.name, "compat");
        assert_eq!(plugins[0].info.commands.len(), 1);
    }

    #[test]
    fn project_native_plugin_wins_over_compat_plugin_with_same_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_plugin(dir.path(), ".truecode", "same", r#"{"name":"same","description":"Native"}"#);
        write(
            &dir.path().join(".claude").join("plugins").join("same").join(PLUGIN_MANIFEST),
            r#"{"name":"same","description":"Compat"}"#,
        );

        let (plugins, _) = scan_with_switches(dir.path(), &enabled_switches());
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].info.description, "Native");
        assert!(plugins[0].info.path.starts_with(dir.path().join(".truecode")));
    }

    #[test]
    fn settings_can_disable_a_plugin_and_exclude_its_contributions() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_plugin(
            dir.path(),
            ".truecode",
            "demo",
            r#"{"name":"demo","description":"Demo plugin"}"#,
        );
        write(
            &dir.path().join(".truecode").join("settings.json"),
            r#"{"plugins":{"disabled":["demo"]}}"#,
        );

        let catalog = discover(dir.path());
        assert_eq!(catalog.plugins.len(), 1);
        assert!(!catalog.plugins[0].enabled);
        assert!(command_files(dir.path()).is_empty());
        assert!(collect_hooks(dir.path()).is_empty());
        assert!(collect_mcp_servers(dir.path()).is_empty());
    }

    #[test]
    fn enabled_plugin_contributions_are_public_and_collected() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_plugin(
            dir.path(),
            ".truecode",
            "demo",
            r#"{"name":"demo","description":"Demo plugin"}"#,
        );
        write(
            &dir.path().join(".truecode").join("settings.json"),
            r#"{"plugins":{"enabled":["demo"]}}"#,
        );

        assert_eq!(skill_dirs(dir.path()).len(), 1);
        assert_eq!(command_files(dir.path()).len(), 1);
        assert_eq!(agent_files(dir.path()).len(), 1);
        assert_eq!(collect_hooks(dir.path()).len(), 1);
        assert!(collect_mcp_servers(dir.path()).contains_key("demo"));
    }

    #[test]
    fn inline_hooks_and_mcp_servers_are_read_from_the_manifest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin = dir.path().join(".truecode").join("plugins").join("inline");
        write(
            &plugin.join(PLUGIN_MANIFEST),
            r#"{
                "name": "inline",
                "description": "Inline contributions",
                "hooks": {
                    "PostToolUse": [
                        {"matcher": "Write|Edit", "hooks": [{"command": "fmt-check", "timeout": 2}]}
                    ]
                },
                "mcpServers": {
                    "memory": {"command": "memory-mcp", "args": ["--local"], "enabled": false}
                }
            }"#,
        );

        let (plugins, warnings) = scan_with_switches(dir.path(), &enabled_switches());
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].hooks.len(), 1);
        assert_eq!(plugins[0].hooks[0].event, "PostToolUse");
        assert_eq!(plugins[0].hooks[0].matcher.as_deref(), Some("Write|Edit"));
        assert_eq!(plugins[0].hooks[0].timeout_ms, Some(2_000));
        let server = plugins[0].mcp.get("memory").expect("memory server");
        assert_eq!(server.command, "memory-mcp");
        assert!(!server.enabled);
    }

    #[test]
    fn unsafe_contribution_paths_disable_the_plugin() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin = dir.path().join(".truecode").join("plugins").join("bad");
        write(
            &plugin.join(PLUGIN_MANIFEST),
            r#"{"name":"bad","description":"Escape","commands":"../outside","hooks":"../hooks.json"}"#,
        );

        let (plugins, warnings) = scan_with_switches(dir.path(), &enabled_switches());
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        assert_eq!(plugins.len(), 1);
        assert!(!plugins[0].info.enabled);
        assert!(plugins[0].info.error.as_deref().is_some_and(|err| err.contains("rejected")));
        assert!(plugins[0].info.commands.is_empty());
        assert!(plugins[0].hooks.is_empty());
    }

    #[test]
    fn malformed_manifest_is_a_warning_and_does_not_hide_other_plugins() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bad = dir.path().join(".truecode").join("plugins").join("broken");
        write(&bad.join(PLUGIN_MANIFEST), "{ not json");
        write_plugin(
            dir.path(),
            ".truecode",
            "good",
            r#"{"name":"good","description":"Good plugin"}"#,
        );

        let (plugins, warnings) = scan_with_switches(dir.path(), &enabled_switches());
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].info.name, "good");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("broken"));
    }

    #[test]
    fn unsafe_names_are_rejected() {
        for name in ["", "..", "../x", "a/b", "a b", ".hidden"] {
            assert!(validate_plugin_name(name).is_err(), "should reject {name:?}");
        }
        assert!(validate_plugin_name(&"x".repeat(65)).is_err());
        assert!(validate_plugin_name("good-name_1.2").is_ok());
    }

    #[test]
    fn scaffold_install_and_remove_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("project");
        std::fs::create_dir_all(&root).expect("project dir");

        let scaffolded = scaffold("starter", &root, false).expect("scaffold");
        assert!(scaffolded.join(PLUGIN_MANIFEST).is_file());
        assert!(scaffolded.join("commands").join("hello.md").is_file());
        assert!(scaffolded.join("skills").join("example").join("SKILL.md").is_file());
        assert!(scaffold("starter", &root, false).is_err());

        let source = dir.path().join("source-plugin");
        write(
            &source.join(PLUGIN_MANIFEST),
            r#"{"name":"copied","version":"1.0.0","description":"Source plugin"}"#,
        );
        write(&source.join("commands").join("run.md"), "---\ndescription: Run\n---\nRun.\n");

        let installed = install(source.to_str().expect("utf8 path"), &root, false, None)
            .expect("install local");
        assert!(installed.ends_with(".truecode/plugins/copied"));
        assert!(installed.join("commands").join("run.md").is_file());
        assert!(
            install(source.to_str().expect("utf8 path"), &root, false, None).is_err(),
            "existing destination is never overwritten"
        );

        let removed = remove("copied", &root, false).expect("remove");
        assert_eq!(removed, installed);
        assert!(!installed.exists());
        assert!(remove("copied", &root, false).is_err());
    }

    #[test]
    fn install_rejects_a_source_without_a_manifest_and_unsafe_override_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("plain");
        std::fs::create_dir_all(&source).expect("plain dir");
        std::fs::write(source.join("notes.txt"), "no manifest").expect("write");

        assert!(install(source.to_str().expect("utf8"), dir.path(), false, None).is_err());
        write(&source.join(PLUGIN_MANIFEST), r#"{"name":"ok","description":"Ok"}"#);
        assert!(
            install(source.to_str().expect("utf8"), dir.path(), false, Some("../bad")).is_err()
        );
    }

    #[test]
    fn describe_lists_plugins_and_warnings() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_plugin(
            dir.path(),
            ".truecode",
            "demo",
            r#"{"name":"demo","version":"0.9.0","description":"Demo plugin"}"#,
        );
        let text = describe(dir.path());
        assert!(text.contains("demo"));
        assert!(text.contains("0.9.0"));
        assert!(text.contains("enabled"));
        assert!(text.contains("truecode plugins add"));
    }
}
