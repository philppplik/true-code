//! Layered configuration and secret resolution.
//!
//! Precedence, lowest to highest:
//!
//! 1. built-in defaults
//! 2. user config — `~/.config/true-code/config.toml` (platform-specific, see [`user_config_path`])
//! 3. project config — `<cwd>/.truecode/config.toml`
//! 4. environment variables (`TRUE_CODE_MODEL`, …)
//! 5. command-line flags (applied by the caller)
//!
//! **API keys are never read from config files.** They come from the environment
//! only, so that a config file can be committed to a repository without turning
//! into a credential leak. Local servers and custom endpoints do not need a key;
//! when one is set it is sent, when none is set the request goes out without one.

pub mod about;
pub mod catalog;
pub mod errorlog;
pub mod instructions;
pub mod labs;
pub mod plugin_trust;
pub mod redact;
pub mod secrets;
pub mod settings;
pub mod spend;
pub mod theme;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use catalog::{ModelInfo, ModelRole, ProviderKind, Vendor, catalog, lookup, vendor};
pub use secrets::{SecretError, Source};
pub use theme::{ResolvedTheme, ThemeConfig};

/// Directory name used for project-local state, inside a repository.
pub const PROJECT_DIR: &str = ".truecode";

/// File name of a configuration file, in both the user and project directory.
pub const CONFIG_FILE: &str = "config.toml";

/// Environment variable that overrides the configured model.
pub const ENV_MODEL: &str = "TRUE_CODE_MODEL";

/// Errors raised while resolving configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// A configuration file exists but could not be read.
    #[error("cannot read config file {path}: {source}")]
    Read {
        /// The file that failed to load.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },

    /// A configuration file exists but is not valid TOML, or has unknown keys.
    #[error("config file {path} is invalid: {source}")]
    Parse {
        /// The file that failed to parse.
        path: PathBuf,
        /// The underlying parse error.
        ///
        /// Boxed so that the success path of every `Result` in this crate stays
        /// small — a fat error variant is paid for on every call, not just on failure.
        source: Box<toml::de::Error>,
    },

    /// No API key was available for the selected provider.
    #[error(transparent)]
    MissingApiKey(#[from] SecretError),

    /// The configured model is not one this provider offers.
    #[error("`{provider}` has no model `{model}` — run `truecode models` to see what it does have")]
    UnknownModel {
        /// What was asked for.
        model: String,
        /// Which provider was asked.
        provider: &'static str,
    },

    /// The configured provider is not one true-code knows.
    #[error(
        "unknown provider `{0}` — use anthropic, openai, google, deepseek, openrouter, grok, ollama, llamacpp, lmstudio or custom"
    )]
    UnknownProvider(String),

    /// The `custom` provider was chosen without a base URL.
    #[error(
        "provider `custom` needs `base_url` in the config — for example base_url = \"http://localhost:8000/v1\""
    )]
    MissingBaseUrl,

    /// `api_style` is not a protocol true-code speaks.
    #[error("unknown api_style `{0}` — use openai, anthropic or google")]
    UnknownApiStyle(String),

    /// The config file could not be written.
    #[error("cannot write {path}: {source}")]
    Write {
        /// The file that could not be written.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },

    /// A JSON settings file or Labs feature list is invalid.
    #[error("settings are invalid: {0}")]
    Settings(String),
}

/// Spending limits for a session.
///
/// A budget is not a nice-to-have: unattended agent loops are the documented way
/// people wake up to four-figure bills. The default is deliberately small.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    /// Hard stop for a single session, in USD.
    pub session_limit_usd: f64,
    /// Percentage of the limit at which the UI starts warning.
    pub warn_at_percent: u8,
}

impl Default for Budget {
    fn default() -> Self {
        Self { session_limit_usd: 5.0, warn_at_percent: 70 }
    }
}

impl Budget {
    /// Returns `true` once spending has reached the warning threshold.
    #[must_use]
    pub fn should_warn(&self, spent_usd: f64) -> bool {
        self.session_limit_usd > 0.0
            && spent_usd >= self.session_limit_usd * f64::from(self.warn_at_percent) / 100.0
    }

    /// Returns `true` once spending has reached the hard limit.
    #[must_use]
    pub fn is_exhausted(&self, spent_usd: f64) -> bool {
        self.session_limit_usd > 0.0 && spent_usd >= self.session_limit_usd
    }
}

/// Levels of transcript detail offered in `/settings`.
pub const TRANSCRIPT_DETAILS: [&str; 3] = ["compact", "normal", "expanded"];

/// Loader animations offered in `/settings`.
pub const LOADER_STYLES: [&str; 3] = ["ascii", "braille", "pulse"];

/// Chat-window preferences stored in the user config under `[ui]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    /// How detailed the transcript renders: `compact`, `normal` or `expanded`.
    pub transcript_detail: String,
    /// Whether the animated loader is shown under the last user message.
    pub loader: bool,
    /// Loader animation style: `ascii`, `braille` or `pulse`.
    pub loader_style: String,
    /// Whether transcript entries carry a timestamp.
    pub timestamps: bool,
    /// Whether tool entries show their arguments.
    pub tool_args: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            transcript_detail: "normal".to_owned(),
            loader: true,
            loader_style: "ascii".to_owned(),
            timestamps: false,
            tool_args: true,
        }
    }
}

impl UiConfig {
    /// The normalised detail level.
    #[must_use]
    pub fn detail(&self) -> &str {
        match self.transcript_detail.as_str() {
            "compact" | "expanded" => self.transcript_detail.as_str(),
            _ => "normal",
        }
    }

    /// The normalised loader style.
    #[must_use]
    pub fn loader(&self) -> &str {
        match self.loader_style.as_str() {
            "braille" | "pulse" => self.loader_style.as_str(),
            _ => "ascii",
        }
    }
}

/// Spending limits that span sessions, stored in the user config under `[limits]`.
///
/// The per-session limit lives in [`Budget::session_limit_usd`]; these are the
/// softer guards over the local spend ledger. A value of `0` means unlimited.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Hard stop for one UTC day across all sessions, in USD. `0` is unlimited.
    pub daily_limit_usd: f64,
    /// Hard stop for one calendar month, in USD. `0` is unlimited.
    pub monthly_limit_usd: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { daily_limit_usd: 0.0, monthly_limit_usd: 0.0 }
    }
}

impl Limits {
    /// Whether today's spend has reached the daily limit.
    #[must_use]
    pub fn daily_exhausted(&self, today_usd: f64) -> bool {
        self.daily_limit_usd > 0.0 && today_usd >= self.daily_limit_usd
    }

    /// Whether this month's spend has reached the monthly limit.
    #[must_use]
    pub fn monthly_exhausted(&self, month_usd: f64) -> bool {
        self.monthly_limit_usd > 0.0 && month_usd >= self.monthly_limit_usd
    }
}

/// The opening animation shown when the TUI starts.
///
/// Short on purpose: a splash screen that costs a second on every launch is a
/// tax, so it is skippable on the first key and can be switched off entirely.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BootConfig {
    /// Whether the boot intro plays.
    pub enabled: bool,
    /// `logo`, `wordmark` or `none`.
    pub animation: String,
    /// Total length in milliseconds.
    pub duration_ms: u64,
    /// Any key skips to the main screen.
    pub skip_on_key: bool,
}

impl Default for BootConfig {
    fn default() -> Self {
        Self { enabled: true, animation: "logo".to_owned(), duration_ms: 1100, skip_on_key: true }
    }
}

impl BootConfig {
    /// Whether `animation` is one the TUI can play.
    #[must_use]
    pub fn animation_label(&self) -> &str {
        match self.animation.as_str() {
            "logo" | "wordmark" | "none" => self.animation.as_str(),
            _ => "logo",
        }
    }
}

/// How much deliberate reasoning a model may spend on an answer.
///
/// One scale for every provider, mapped onto each vendor's own knob: OpenAI's
/// `reasoning_effort`, Anthropic's extended thinking budget and Gemini's
/// thinking budget. `Off` sends none of them, which keeps the default request
/// byte-for-byte what it was before this setting existed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    /// No reasoning parameter is sent.
    #[default]
    Off,
    /// A quick check before answering.
    Low,
    /// Balanced. The usual choice when a task needs some thought.
    Medium,
    /// Hard problems, plan-heavy work.
    High,
    /// The deepest setting the vendor allows; slow and expensive on purpose.
    Ultra,
}

impl Effort {
    /// Every level, easiest first.
    pub const ALL: [Self; 5] = [Self::Off, Self::Low, Self::Medium, Self::High, Self::Ultra];

    /// Parses a level name or alias. Case-insensitive.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "0" => Some(Self::Off),
            "low" | "minimal" | "1" => Some(Self::Low),
            "medium" | "med" | "2" => Some(Self::Medium),
            "high" | "3" => Some(Self::High),
            "ultra" | "max" | "maximum" | "4" => Some(Self::Ultra),
            _ => None,
        }
    }

    /// The canonical name, as written to the config file.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    /// Thinking budget in tokens for Anthropic and Gemini. Zero when off.
    #[must_use]
    pub const fn thinking_budget(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Low => 1_024,
            Self::Medium => 4_096,
            Self::High => 8_192,
            Self::Ultra => 16_384,
        }
    }

    /// The `reasoning_effort` value for OpenAI. `Ultra` stays `high` because
    /// that is the highest value the API accepts.
    #[must_use]
    pub const fn openai_level(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High | Self::Ultra => Some("high"),
        }
    }
}

/// Per-role model routing. Each role is an optional model id for the same
/// provider. Unset roles use the main model.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelsConfig {
    /// Model used by read-only exploration subagents.
    pub explore: Option<String>,
    /// Model used for normal editing turns (overrides `model` when set).
    pub edit: Option<String>,
    /// Model used for conversation compaction.
    pub compact: Option<String>,
    /// Model used for review, repair and escalation.
    pub decision: Option<String>,
}

impl ModelsConfig {
    /// Returns the configured model for a role name, if any.
    #[must_use]
    pub fn role(&self, role: &str) -> Option<&str> {
        match role {
            "explore" => self.explore.as_deref(),
            "edit" => self.edit.as_deref(),
            "compact" => self.compact.as_deref(),
            "decision" => self.decision.as_deref(),
            _ => None,
        }
    }
}

/// Repository-map and context-inspector settings under `[context]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextConfig {
    /// Whether a compact repository map is added to the system prompt.
    pub repo_map: bool,
    /// Maximum files included in the map.
    pub max_files: usize,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self { repo_map: true, max_files: 200 }
    }
}

/// LSP diagnostics settings under `[lsp]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LspConfig {
    /// Whether diagnostics are collected after edits.
    pub enabled: bool,
    /// How long one diagnostics request may take, in milliseconds.
    pub timeout_ms: u64,
}

impl Default for LspConfig {
    fn default() -> Self {
        Self { enabled: true, timeout_ms: 6_000 }
    }
}

/// Privacy settings under `[security]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecurityConfig {
    /// Whether secrets are redacted from logs, reports and tool output.
    pub redact_secrets: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self { redact_secrets: true }
    }
}

/// Test-driven repair settings under `[repair]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RepairConfig {
    /// Maximum model attempts in one `/fix` run.
    pub attempts: usize,
}

impl Default for RepairConfig {
    fn default() -> Self {
        Self { attempts: 3 }
    }
}

/// Subagent thread settings under `[agents]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentsConfig {
    /// Maximum nesting depth for subagent threads (1 = children only).
    pub max_depth: usize,
    /// Whether subagents may request write or full capability (still capped by
    /// the session's own permission mode and approvals).
    pub write_subagents: bool,
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self { max_depth: 4, write_subagents: true }
    }
}

/// Experimental Labs features under `[labs]`.
///
/// Every feature is off by default. `enabled` lists the ids explicitly opted
/// into; `warn` prints a short experimental-feature notice when a session
/// starts. Unknown ids are rejected by [`Config::load`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LabsConfig {
    /// Feature ids explicitly enabled by the user.
    pub enabled: Vec<String>,
    /// Whether to show the experimental-feature notice.
    pub warn: bool,
}

impl Default for LabsConfig {
    fn default() -> Self {
        Self { enabled: Vec::new(), warn: true }
    }
}

impl LabsConfig {
    /// Whether `id` is enabled, ignoring case and whitespace.
    #[must_use]
    pub fn is_enabled(&self, id: &str) -> bool {
        let needle = id.trim();
        !needle.is_empty()
            && self.enabled.iter().any(|item| item.trim().eq_ignore_ascii_case(needle))
    }

    /// Merges a higher layer: feature lists are unioned and a warning stays on
    /// only if both layers want it.
    pub fn merge(&mut self, other: &Self) {
        for id in &other.enabled {
            push_lab_id(&mut self.enabled, id);
        }
        self.warn = self.warn && other.warn;
    }

    /// Canonicalises every id and rejects unknown features.
    pub fn normalize(&mut self) -> Result<(), String> {
        let mut normalized = Vec::new();
        for id in std::mem::take(&mut self.enabled) {
            let canonical = labs::validate(&id)?;
            push_lab_id(&mut normalized, &canonical);
        }
        self.enabled = normalized;
        Ok(())
    }
}

fn push_lab_id(list: &mut Vec<String>, id: &str) {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return;
    }
    if list.iter().any(|existing| existing.eq_ignore_ascii_case(trimmed)) {
        return;
    }
    list.push(trimmed.to_owned());
}

/// Resolved configuration for a true-code session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Which provider to talk to: `anthropic`, `openai`, `google`, `deepseek`,
    /// `openrouter`, `grok`, `ollama`, `llamacpp`, `lmstudio` or `custom`.
    ///
    /// Decides how [`Self::model`] is read. A gateway's own ids look exactly like
    /// our prefixed form — `anthropic/claude-sonnet-4.5` is a real OpenRouter
    /// model — so the provider has to be stated rather than guessed.
    pub provider: String,
    /// The model, as the chosen provider names it.
    pub model: String,
    /// Base URL override. Required for `custom`; also redirects a built-in
    /// provider through a proxy or a different local port.
    pub base_url: Option<String>,
    /// Protocol override for a custom endpoint: `openai`, `anthropic` or `google`.
    pub api_style: Option<String>,
    /// Name of the environment variable holding the key for this provider.
    ///
    /// Defaults to the provider's usual variable (`CUSTOM_API_KEY` for custom).
    pub api_key_env: Option<String>,
    /// Spending limits.
    pub budget: Budget,
    /// Optional override for the system prompt.
    ///
    /// Kept prefix-stable at runtime: nothing dynamic (date, file list) may be
    /// prepended to it, or prompt caching breaks and input costs multiply.
    pub system_prompt: Option<String>,
    /// Colours, border style, glyphs and typography.
    pub theme: ThemeConfig,
    /// Opening animation.
    pub boot: BootConfig,
    /// Reasoning / effort level sent to the model. Persisted by `/effort`.
    pub effort: Effort,
    /// Chat-window preferences. Persisted by `/settings`.
    pub ui: UiConfig,
    /// Daily and monthly spending limits. Persisted by `/limit` and `/settings`.
    pub limits: Limits,
    /// Per-role model routing under `[models]`.
    pub models: ModelsConfig,
    /// Repository-map and context settings under `[context]`.
    pub context: ContextConfig,
    /// LSP diagnostics settings under `[lsp]`.
    pub lsp: LspConfig,
    /// Secret-redaction settings under `[security]`.
    pub security: SecurityConfig,
    /// Repair-loop settings under `[repair]`.
    pub repair: RepairConfig,
    /// Experimental Labs features under `[labs]`.
    pub labs: LabsConfig,
    /// Subagent thread settings under `[agents]`.
    pub agents: AgentsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: catalog::DEFAULT_VENDOR.to_owned(),
            model: catalog::DEFAULT_MODEL.to_owned(),
            base_url: None,
            api_style: None,
            api_key_env: None,
            budget: Budget::default(),
            system_prompt: None,
            theme: ThemeConfig::default(),
            boot: BootConfig::default(),
            effort: Effort::default(),
            ui: UiConfig::default(),
            limits: Limits::default(),
            models: ModelsConfig::default(),
            context: ContextConfig::default(),
            lsp: LspConfig::default(),
            security: SecurityConfig::default(),
            repair: RepairConfig::default(),
            labs: LabsConfig::default(),
            agents: AgentsConfig::default(),
        }
    }
}

impl Config {
    /// Loads configuration by applying every layer in precedence order.
    ///
    /// Missing files are not an error — they are the common case.
    pub fn load(cwd: &Path) -> Result<Self, ConfigError> {
        let mut config = Self::default();

        if let Some(path) = user_config_path() {
            config = merge(config, &path)?;
        }

        // JSON settings sit between the global TOML config and the project TOML
        // config: a project `config.toml` still wins when both name the same key.
        let loaded = settings::load(cwd).map_err(|err| ConfigError::Settings(err.to_string()))?;
        config.apply_settings(&loaded.settings)?;

        config = merge(config, &cwd.join(PROJECT_DIR).join(CONFIG_FILE))?;
        config.labs.normalize().map_err(ConfigError::Settings)?;

        // An empty variable means "not set" here, not "select the empty model".
        if let Ok(model) = std::env::var(ENV_MODEL)
            && !model.trim().is_empty()
        {
            config.model = model;
        }
        Ok(config)
    }

    /// Whether an experimental Labs feature was explicitly enabled.
    #[must_use]
    pub fn labs_enabled(&self, id: &str) -> bool {
        self.labs.is_enabled(id)
    }

    /// Applies supported overrides from JSON settings layers.
    #[allow(clippy::too_many_lines)]
    fn apply_settings(&mut self, loaded: &settings::Settings) -> Result<(), ConfigError> {
        if let Some(value) = loaded.provider.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            value.clone_into(&mut self.provider);
        }
        if let Some(value) = loaded.model.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            value.clone_into(&mut self.model);
        }
        if let Some(value) = loaded.system_prompt.as_ref() {
            self.system_prompt = Some(value.clone());
        }
        if let Some(value) = loaded.effort.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            self.effort = Effort::parse(value).ok_or_else(|| {
                ConfigError::Settings(format!(
                    "unknown effort `{value}` in settings.json — use off, low, medium, high or ultra"
                ))
            })?;
        }
        if let Some(budget) = loaded.budget {
            if let Some(limit) = budget.session_limit_usd {
                self.budget.session_limit_usd = limit;
            }
            if let Some(percent) = budget.warn_at_percent {
                self.budget.warn_at_percent = percent;
            }
        }
        if let Some(limits) = loaded.limits {
            if let Some(limit) = limits.daily_limit_usd {
                self.limits.daily_limit_usd = limit;
            }
            if let Some(limit) = limits.monthly_limit_usd {
                self.limits.monthly_limit_usd = limit;
            }
        }
        if let Some(ui) = &loaded.ui {
            if let Some(value) = &ui.transcript_detail {
                self.ui.transcript_detail.clone_from(value);
            }
            if let Some(value) = ui.loader {
                self.ui.loader = value;
            }
            if let Some(value) = &ui.loader_style {
                self.ui.loader_style.clone_from(value);
            }
            if let Some(value) = ui.timestamps {
                self.ui.timestamps = value;
            }
            if let Some(value) = ui.tool_args {
                self.ui.tool_args = value;
            }
        }
        for id in &loaded.labs.enabled {
            let canonical = labs::validate(id).map_err(ConfigError::Settings)?;
            push_lab_id(&mut self.labs.enabled, &canonical);
        }
        self.labs.warn = self.labs.warn && loaded.labs.warn;
        Ok(())
    }

    /// The configured provider.
    pub fn vendor(&self) -> Result<&'static Vendor, ConfigError> {
        catalog::vendor(&self.provider)
            .ok_or_else(|| ConfigError::UnknownProvider(self.provider.clone()))
    }

    /// The protocol a request for this configuration uses.
    fn protocol(&self, vendor: &'static Vendor) -> Result<ProviderKind, ConfigError> {
        match (vendor.id, self.api_style.as_deref().map(str::trim).filter(|s| !s.is_empty())) {
            ("custom", Some(style)) => ProviderKind::parse(style)
                .ok_or_else(|| ConfigError::UnknownApiStyle(style.to_owned())),
            ("custom", None) => Ok(ProviderKind::OpenAi),
            (_, Some(style)) => ProviderKind::parse(style)
                .ok_or_else(|| ConfigError::UnknownApiStyle(style.to_owned())),
            (_, None) => Ok(vendor.kind),
        }
    }

    /// Looks up the catalogue entry for the configured model.
    pub fn model_info(&self) -> Result<ModelInfo, ConfigError> {
        let vendor = self.vendor()?;
        let protocol = self.protocol(vendor)?;
        let mut info = catalog::lookup_for(vendor, &self.model).ok_or_else(|| {
            ConfigError::UnknownModel { model: self.model.clone(), provider: vendor.id }
        })?;

        let base =
            self.base_url.as_deref().map(str::trim).filter(|url| !url.is_empty()).map_or_else(
                || vendor.base_url.to_owned(),
                |url| url.trim_end_matches('/').to_owned(),
            );

        if vendor.id == "custom" && base.is_empty() {
            return Err(ConfigError::MissingBaseUrl);
        }

        info.base_url = base;
        info.protocol = protocol;
        Ok(info)
    }

    /// Reads the API key for the configured provider.
    ///
    /// Environment first, then the OS keyring. Never a file true-code wrote.
    ///
    /// Keyed off the provider rather than the resolved model on purpose: a
    /// mistyped model id must not also be reported as a missing key, or one
    /// mistake turns into two failures pointing in different directions.
    ///
    /// Local servers and custom endpoints do not require a key: an absent key is
    /// an empty string, not an error.
    pub fn api_key(&self) -> Result<String, ConfigError> {
        let vendor = self.vendor()?;
        let override_env =
            self.api_key_env.as_deref().map(str::trim).filter(|name| !name.is_empty());
        let found = match override_env {
            Some(name) => secrets::find_with_env(vendor, name),
            None => secrets::find(vendor),
        };

        match found {
            Some((key, _)) => Ok(key),
            None if vendor.key_required => Err(ConfigError::MissingApiKey(SecretError::Missing {
                provider: vendor.id,
                env_var: vendor.api_key_env,
            })),
            None => Ok(String::new()),
        }
    }

    /// Writes the `[boot]` table to the user config file, keeping every other key.
    pub fn save_boot(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("boot", &self.boot)
    }

    /// Writes the `[theme]` table to the user config file, keeping every other key.
    ///
    /// User-level on purpose: a theme is a preference, not a property of the
    /// repository, and switching colours must not dirty a git working tree.
    pub fn save_theme(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("theme", &self.theme)
    }

    /// Writes the reasoning effort to the user config file, keeping every other key.
    ///
    /// Persistent on purpose: an effort level is a preference for how you work,
    /// not a flag to repeat on every launch.
    pub fn save_effort(&self) -> Result<PathBuf, ConfigError> {
        write_user_key("effort", toml::Value::String(self.effort.label().to_owned()))
    }

    /// Writes the `[ui]` table to the user config file, keeping every other key.
    pub fn save_ui(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("ui", &self.ui)
    }

    /// Writes the `[budget]` table to the user config file, keeping every other key.
    pub fn save_budget(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("budget", &self.budget)
    }

    /// Writes the `[limits]` table to the user config file, keeping every other key.
    pub fn save_limits(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("limits", &self.limits)
    }

    /// Writes the `[models]` table to the user config file, keeping every other key.
    pub fn save_models(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("models", &self.models)
    }

    /// Writes the `[context]` table to the user config file, keeping every other key.
    pub fn save_context(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("context", &self.context)
    }

    /// Writes the `[lsp]` table to the user config file, keeping every other key.
    pub fn save_lsp(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("lsp", &self.lsp)
    }

    /// Writes the `[security]` table to the user config file, keeping every other key.
    pub fn save_security(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("security", &self.security)
    }

    /// Writes the `[repair]` table to the user config file, keeping every other key.
    pub fn save_repair(&self) -> Result<PathBuf, ConfigError> {
        write_user_section("repair", &self.repair)
    }

    /// Writes the chosen provider and model to the user config file.
    ///
    /// Restored on the next start: a model picked with `/model` should survive a
    /// restart rather than resetting to the default.
    pub fn save_model(&self) -> Result<PathBuf, ConfigError> {
        write_user_keys(&[
            ("provider", toml::Value::String(self.provider.clone())),
            ("model", toml::Value::String(self.model.clone())),
        ])
    }

    /// The theme after overrides and custom theme files are resolved.
    #[must_use]
    pub fn resolved_theme(&self, cwd: &Path) -> ResolvedTheme {
        self.theme.resolved(cwd)
    }
}

/// Inserts one named table into the user config file without touching the rest.
fn write_user_section<T: Serialize>(section: &str, value: &T) -> Result<PathBuf, ConfigError> {
    let section_value = toml::Value::try_from(value).map_err(|err| ConfigError::Write {
        path: user_config_path().unwrap_or_else(|| PathBuf::from("config.toml")),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()),
    })?;
    write_user_key(section, section_value)
}

/// Inserts one top-level key into the user config file without touching the rest.
fn write_user_key(key: &str, value: toml::Value) -> Result<PathBuf, ConfigError> {
    write_user_keys(&[(key, value)])
}

/// Inserts top-level keys into the user config file without touching the rest.
fn write_user_keys(keys: &[(&str, toml::Value)]) -> Result<PathBuf, ConfigError> {
    let path = user_config_path().ok_or_else(|| ConfigError::Write {
        path: PathBuf::from("config.toml"),
        source: std::io::Error::new(std::io::ErrorKind::NotFound, "no home directory found"),
    })?;

    let mut document: toml::Value = match std::fs::read_to_string(&path) {
        Ok(raw) => toml::from_str(&raw).unwrap_or_else(|_| toml::Value::Table(toml::Table::new())),
        Err(_) => toml::Value::Table(toml::Table::new()),
    };
    let invalid = |err: String| ConfigError::Write {
        path: path.clone(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, err),
    };
    let Some(table) = document.as_table_mut() else {
        return Err(invalid("user config is not a table".to_owned()));
    };

    for (key, value) in keys {
        table.insert((*key).to_owned(), value.clone());
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|source| ConfigError::Write { path: path.clone(), source })?;
    }
    let body = toml::to_string_pretty(&document).map_err(|err| invalid(err.to_string()))?;
    std::fs::write(&path, body)
        .map_err(|source| ConfigError::Write { path: path.clone(), source })?;
    Ok(path)
}

/// Records the chosen provider and model in the project's config file.
///
/// Written after the setup screen so the next run needs no flags. Only these two
/// keys are touched; anything else already in the file is kept, because a setup
/// step that silently discards someone's budget limit has done real damage.
pub fn remember_provider(root: &Path, provider: &str, model: &str) -> Result<(), ConfigError> {
    let path = root.join(PROJECT_DIR).join(CONFIG_FILE);
    let existing = std::fs::read_to_string(&path).unwrap_or_default();

    let kept: String = existing
        .lines()
        .filter(|line| {
            let key = line.split('=').next().unwrap_or("").trim();
            key != "provider" && key != "model"
        })
        .collect::<Vec<_>>()
        .join("\n");

    let mut out = format!("provider = \"{provider}\"\nmodel = \"{model}\"\n");
    if !kept.trim().is_empty() {
        out.push_str(kept.trim());
        out.push('\n');
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|source| ConfigError::Write { path: path.clone(), source })?;
    }
    std::fs::write(&path, out).map_err(|source| ConfigError::Write { path, source })
}

/// Path of the user-level configuration file, if a home directory exists.
#[must_use]
pub fn user_config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "true-code")
        .map(|dirs| dirs.config_dir().join(CONFIG_FILE))
}

/// Applies one configuration file on top of `base`, if the file exists.
fn merge(base: Config, path: &Path) -> Result<Config, ConfigError> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(base),
        Err(source) => return Err(ConfigError::Read { path: path.to_path_buf(), source }),
    };

    tracing::debug!(path = %path.display(), "applying config layer");

    let layer: ConfigLayer = toml::from_str(&raw).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source: Box::new(source),
    })?;

    Ok(Config {
        provider: layer.provider.unwrap_or(base.provider),
        model: layer.model.unwrap_or(base.model),
        base_url: layer.base_url.or(base.base_url),
        api_style: layer.api_style.or(base.api_style),
        api_key_env: layer.api_key_env.or(base.api_key_env),
        budget: layer.budget.unwrap_or(base.budget),
        system_prompt: layer.system_prompt.or(base.system_prompt),
        theme: layer.theme.unwrap_or(base.theme),
        boot: layer.boot.unwrap_or(base.boot),
        effort: layer.effort.unwrap_or(base.effort),
        ui: layer.ui.unwrap_or(base.ui),
        limits: layer.limits.unwrap_or(base.limits),
        models: layer.models.unwrap_or(base.models),
        context: layer.context.unwrap_or(base.context),
        lsp: layer.lsp.unwrap_or(base.lsp),
        security: layer.security.unwrap_or(base.security),
        repair: layer.repair.unwrap_or(base.repair),
        labs: {
            let mut labs = base.labs;
            if let Some(layer_labs) = layer.labs {
                labs.merge(&layer_labs);
            }
            labs
        },
        agents: layer.agents.unwrap_or(base.agents),
    })
}

/// A single configuration file. Every field is optional so that a layer can
/// override one setting without restating the rest.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigLayer {
    provider: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    api_style: Option<String>,
    api_key_env: Option<String>,
    budget: Option<Budget>,
    system_prompt: Option<String>,
    theme: Option<ThemeConfig>,
    boot: Option<BootConfig>,
    effort: Option<Effort>,
    ui: Option<UiConfig>,
    limits: Option<Limits>,
    models: Option<ModelsConfig>,
    context: Option<ContextConfig>,
    lsp: Option<LspConfig>,
    security: Option<SecurityConfig>,
    repair: Option<RepairConfig>,
    labs: Option<LabsConfig>,
    agents: Option<AgentsConfig>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom_config(base_url: Option<&str>) -> Config {
        Config {
            provider: "custom".to_owned(),
            model: "my-model".to_owned(),
            base_url: base_url.map(str::to_owned),
            ..Config::default()
        }
    }

    #[test]
    fn defaults_point_at_a_model_that_exists_in_the_catalogue() {
        let config = Config::default();
        assert!(config.model_info().is_ok(), "default model must be in the catalogue");
    }

    #[test]
    fn budget_warns_before_it_stops() {
        let budget = Budget { session_limit_usd: 10.0, warn_at_percent: 70 };
        assert!(!budget.should_warn(6.9));
        assert!(budget.should_warn(7.0));
        assert!(!budget.is_exhausted(9.99));
        assert!(budget.is_exhausted(10.0));
    }

    #[test]
    fn a_zero_budget_means_unlimited_rather_than_instantly_exhausted() {
        let budget = Budget { session_limit_usd: 0.0, warn_at_percent: 70 };
        assert!(!budget.is_exhausted(1_000.0));
        assert!(!budget.should_warn(1_000.0));
    }

    #[test]
    fn a_missing_project_config_is_not_an_error() {
        let empty = std::env::temp_dir().join("true-code-test-no-config");
        let config =
            merge(Config::default(), &empty.join(CONFIG_FILE)).expect("absent files are skipped");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn a_layer_overrides_only_the_keys_it_sets() {
        let layer: ConfigLayer = toml::from_str("model = \"openai/gpt-5\"").expect("layer parses");
        assert_eq!(layer.model.as_deref(), Some("openai/gpt-5"));
        assert!(layer.budget.is_none());
        assert!(layer.system_prompt.is_none());
    }

    #[test]
    fn unknown_keys_are_rejected_instead_of_silently_ignored() {
        let result: Result<ConfigLayer, _> = toml::from_str("modle = \"typo\"");
        assert!(result.is_err(), "a typo must fail loudly, not be dropped");
    }

    #[test]
    fn a_custom_endpoint_requires_a_base_url() {
        let error = custom_config(None).model_info().expect_err("no host to call");
        assert!(matches!(error, ConfigError::MissingBaseUrl));
    }

    #[test]
    fn a_custom_endpoint_speaks_the_chosen_protocol() {
        let config = Config {
            model: "claude-sonnet-4-5".to_owned(),
            api_style: Some("anthropic".to_owned()),
            ..custom_config(Some("https://proxy.example/"))
        };
        let info = config.model_info().expect("resolves");
        assert_eq!(info.base_url, "https://proxy.example");
        assert_eq!(info.protocol, ProviderKind::Anthropic);
        assert_eq!(info.api_model, "claude-sonnet-4-5");
    }

    #[test]
    fn an_unknown_api_style_is_a_configuration_error() {
        let config = Config {
            api_style: Some("smoke-signals".to_owned()),
            ..custom_config(Some("http://localhost:9"))
        };
        assert!(matches!(config.model_info(), Err(ConfigError::UnknownApiStyle(_))));
    }

    #[test]
    fn a_base_url_redirects_a_builtin_provider_through_a_proxy() {
        let config = Config {
            provider: "openai".to_owned(),
            model: "gpt-4.1-mini".to_owned(),
            base_url: Some("http://localhost:8081/v1".to_owned()),
            ..Config::default()
        };
        let info = config.model_info().expect("resolves");
        assert_eq!(info.base_url, "http://localhost:8081/v1");
        assert_eq!(info.protocol, ProviderKind::OpenAi);
    }

    #[test]
    fn a_local_provider_needs_no_key() {
        let config = Config {
            provider: "ollama".to_owned(),
            model: "llama3.2".to_owned(),
            ..Config::default()
        };
        assert_eq!(config.api_key().expect("no key needed"), "");
    }

    #[test]
    fn a_remote_provider_without_a_key_still_reports_what_is_missing() {
        let config = Config {
            provider: "deepseek".to_owned(),
            model: "deepseek-chat".to_owned(),
            api_key_env: Some("TRUECODE_TEST_KEY_THAT_DOES_NOT_EXIST".to_owned()),
            ..Config::default()
        };
        // Ensure the ambient variable cannot make this test order-dependent.
        if std::env::var("DEEPSEEK_API_KEY").is_err() {
            assert!(config.api_key().is_err());
        }
    }

    #[test]
    fn theme_and_boot_are_part_of_the_config_layers() {
        let layer: ConfigLayer = toml::from_str(
            "[theme]\nname = \"sunset\"\naccent = \"#ff0000\"\n\n[boot]\nenabled = false\n",
        )
        .expect("layer parses");
        let theme = layer.theme.expect("theme parsed");
        assert_eq!(theme.name, "sunset");
        assert_eq!(theme.accent.as_deref(), Some("#ff0000"));
        assert!(!layer.boot.expect("boot parsed").enabled);
    }

    #[test]
    fn effort_levels_parse_and_map_to_vendor_knobs() {
        assert_eq!(Effort::parse("ULTRA"), Some(Effort::Ultra));
        assert_eq!(Effort::parse("max"), Some(Effort::Ultra));
        assert_eq!(Effort::parse("nope"), None);
        assert_eq!(Effort::default(), Effort::Off);
        assert_eq!(Effort::Off.thinking_budget(), 0);
        assert_eq!(Effort::Off.openai_level(), None);
        assert_eq!(Effort::Medium.openai_level(), Some("medium"));
        assert_eq!(Effort::Ultra.openai_level(), Some("high"));
        assert!(Effort::Ultra.thinking_budget() > Effort::High.thinking_budget());
    }

    #[test]
    fn ui_and_limits_are_config_layer_keys() {
        let layer: ConfigLayer = toml::from_str(
            "[ui]\ntranscript_detail = \"compact\"\nloader = false\n\n[limits]\ndaily_limit_usd = 2.5\n",
        )
        .expect("layer parses");
        let ui = layer.ui.expect("ui parsed");
        assert_eq!(ui.detail(), "compact");
        assert!(!ui.loader);
        assert!((layer.limits.expect("limits parsed").daily_limit_usd - 2.5).abs() < 1e-9);
    }

    #[test]
    fn a_bad_detail_or_loader_name_falls_back_instead_of_breaking() {
        let ui = UiConfig {
            transcript_detail: "huge".to_owned(),
            loader_style: "sparkles".to_owned(),
            ..UiConfig::default()
        };
        assert_eq!(ui.detail(), "normal");
        assert_eq!(ui.loader(), "ascii");
    }

    #[test]
    fn spend_limits_stop_at_zero_meaning_unlimited() {
        let unlimited = Limits::default();
        assert!(!unlimited.daily_exhausted(1_000.0));
        assert!(!unlimited.monthly_exhausted(1_000.0));
        let tight = Limits { daily_limit_usd: 2.0, monthly_limit_usd: 20.0 };
        assert!(tight.daily_exhausted(2.0));
        assert!(!tight.monthly_exhausted(19.99));
    }

    #[test]
    fn effort_is_a_config_layer_key() {
        let layer: ConfigLayer = toml::from_str("effort = \"high\"\n").expect("layer parses");
        assert_eq!(layer.effort, Some(Effort::High));
    }

    #[test]
    fn wave_one_settings_are_config_layer_keys() {
        let layer: ConfigLayer = toml::from_str(
            "[models]\nexplore = \"anthropic/claude-haiku-4-5\"\ndecision = \"anthropic/claude-sonnet-4-5\"\n\n[context]\nrepo_map = false\nmax_files = 50\n\n[lsp]\nenabled = false\ntimeout_ms = 1500\n\n[security]\nredact_secrets = false\n\n[repair]\nattempts = 5\n",
        )
        .expect("layer parses");
        assert_eq!(
            layer.models.expect("models").explore.as_deref(),
            Some("anthropic/claude-haiku-4-5")
        );
        assert!(!layer.context.expect("context").repo_map);
        assert!(!layer.lsp.expect("lsp").enabled);
        assert!(!layer.security.expect("security").redact_secrets);
        assert_eq!(layer.repair.expect("repair").attempts, 5);
    }

    #[test]
    fn wave_one_defaults_are_safe_and_enabled() {
        let config = Config::default();
        assert!(config.context.repo_map);
        assert!(config.lsp.enabled);
        assert!(config.security.redact_secrets);
        assert_eq!(config.repair.attempts, 3);
    }

    #[test]
    fn wave_one_save_sections_round_trip_through_a_config_layer() {
        // Mirrors write_user_section for the save methods added for the TUI
        // settings tabs, without touching the real user config file.
        let config = Config {
            models: ModelsConfig {
                explore: Some("anthropic/claude-haiku-4-5".to_owned()),
                decision: Some("anthropic/claude-sonnet-4-5".to_owned()),
                ..ModelsConfig::default()
            },
            context: ContextConfig { repo_map: false, max_files: 50 },
            lsp: LspConfig { enabled: false, timeout_ms: 1_500 },
            security: SecurityConfig { redact_secrets: false },
            repair: RepairConfig { attempts: 5 },
            ..Config::default()
        };
        let mut table = toml::Table::new();
        table.insert("models".to_owned(), toml::Value::try_from(&config.models).unwrap());
        table.insert("context".to_owned(), toml::Value::try_from(&config.context).unwrap());
        table.insert("lsp".to_owned(), toml::Value::try_from(&config.lsp).unwrap());
        table.insert("security".to_owned(), toml::Value::try_from(&config.security).unwrap());
        table.insert("repair".to_owned(), toml::Value::try_from(&config.repair).unwrap());
        let body = toml::to_string_pretty(&toml::Value::Table(table)).expect("sections encode");
        let layer: ConfigLayer = toml::from_str(&body).expect("sections decode");
        assert_eq!(
            layer.models.expect("models").explore.as_deref(),
            Some("anthropic/claude-haiku-4-5")
        );
        assert!(!layer.context.expect("context").repo_map);
        assert_eq!(layer.lsp.expect("lsp").timeout_ms, 1_500);
        assert!(!layer.security.expect("security").redact_secrets);
        assert_eq!(layer.repair.expect("repair").attempts, 5);
    }
}
