//! Themes, colours and interface preferences.
//!
//! The visual language lives in data, not in `match` arms. A theme is a named
//! palette plus a handful of typographic choices: border style, glyph set, weight
//! and italics. Built-in themes ship with the binary so the first run looks
//! finished; a `.truecode/themes/<name>.toml` (project) or
//! `<user config>/themes/<name>.toml` (user) defines a new one; and every single
//! colour can be overridden in the `[theme]` table of a config file.
//!
//! Colours are stored as `#rrggbb` strings rather than `ratatui` types on
//! purpose: this crate is engine code and must not depend on the UI (ADR 0002).
//! The TUI converts them, the CLI can list and validate them, and a theme file is
//! readable by a person.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Theme used when nothing else is configured.
pub const DEFAULT_THEME: &str = "midnight";

/// Border styles the TUI knows.
pub const BORDER_STYLES: [&str; 4] = ["rounded", "plain", "double", "thick"];
/// Glyph sets the TUI knows.
pub const GLYPH_SETS: [&str; 2] = ["unicode", "ascii"];
/// Logo mark styles the TUI knows.
pub const LOGO_STYLES: [&str; 3] = ["gradient", "solid", "minimal"];
/// Heading/wordmark fonts the TUI knows: gradient brand lettering, plain mono,
/// ASCII block letters, wide letter-spaced caps, underlined accent or a calm
/// plain accent without bold or gradient.
pub const FONT_STYLES: [&str; 6] = ["brand", "mono", "block", "wide", "underlined", "clean"];

/// Mesh gradient colours sampled from the true-code logo, shared with the site.
pub const MESH_AMBER: &str = "#ffd166";
/// Mesh jade — the main brand accent.
pub const MESH_JADE: &str = "#05d6a1";
/// Mesh azure — the cool end of the brand gradient.
pub const MESH_AZURE: &str = "#128ab3";
/// Mesh coral — the hot end of the ultra gradient.
pub const MESH_CORAL: &str = "#ff6b6b";
/// Mesh violet, used by the desktop and site mesh.
pub const MESH_VIOLET: &str = "#b34d99";
/// Mesh teal, used by the desktop and site mesh.
pub const MESH_TEAL: &str = "#59a6a6";
/// Brand gradient stops: amber -> jade -> azure.
pub const BRAND_GRADIENT: [&str; 3] = [MESH_AMBER, MESH_JADE, MESH_AZURE];
/// Higher-energy gradient used for ultra effort: coral -> amber -> jade -> azure.
pub const ULTRA_GRADIENT: [&str; 4] = [MESH_CORAL, MESH_AMBER, MESH_JADE, MESH_AZURE];

/// An sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rgb {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
}

impl Rgb {
    /// Builds a colour from its channels.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Formats the colour as `#rrggbb`, the form config files use.
    #[must_use]
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// Parses `#rrggbb` or `#rgb` (with or without the leading `#`).
#[must_use]
pub fn parse_hex(text: &str) -> Option<Rgb> {
    let body = text.trim().trim_start_matches('#');
    let expand = |ch: u8| -> Option<u8> {
        let digit = (ch as char).to_digit(16)?;
        Some(u8::try_from(digit * 17).unwrap_or(0))
    };
    let byte = |pair: &str| -> Option<u8> {
        let text = pair.trim();
        if text.is_empty() {
            return None;
        }
        let mut chars = text.chars();
        let high = chars.next()?;
        let low = chars.next()?;
        u8::try_from(high.to_digit(16)? * 16 + low.to_digit(16)?).ok()
    };

    match body.len() {
        3 => {
            let bytes = body.as_bytes();
            Some(Rgb { r: expand(bytes[0])?, g: expand(bytes[1])?, b: expand(bytes[2])? })
        }
        6 => Some(Rgb { r: byte(&body[0..2])?, g: byte(&body[2..4])?, b: byte(&body[4..6])? }),
        _ => None,
    }
}

/// A theme that ships with true-code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BuiltinTheme {
    /// Identifier, also used as the value of `theme.name`.
    pub name: &'static str,
    /// One line shown in the theme picker.
    pub description: &'static str,
    /// Primary accent.
    pub accent: &'static str,
    /// Secondary accent for gradients and the plan.
    pub accent_alt: &'static str,
    /// Positive state.
    pub mint: &'static str,
    /// Caution.
    pub warn: &'static str,
    /// Danger and refusals.
    pub danger: &'static str,
    /// Primary text.
    pub text: &'static str,
    /// Secondary text.
    pub muted: &'static str,
    /// Quiet lines and inactive borders.
    pub border: &'static str,
    /// Surface behind dialogs and overlays.
    pub surface: &'static str,
    /// Text drawn on an accent background.
    pub on_accent: &'static str,
    /// Logo colour.
    pub logo: &'static str,
    /// Optional full-screen background; `None` keeps the terminal's own.
    pub background: Option<&'static str>,
}

/// Built-in palettes, in picker order.
pub static BUILTIN_THEMES: &[BuiltinTheme] = &[
    BuiltinTheme {
        name: "midnight",
        description: "Electric sky and soft violet on near-black",
        accent: "#38bdf8",
        accent_alt: "#a78bfa",
        mint: "#34d399",
        warn: "#fbbf24",
        danger: "#f87171",
        text: "#e4e4e7",
        muted: "#71717a",
        border: "#3f3f4a",
        surface: "#18181f",
        on_accent: "#09090b",
        logo: "#38bdf8",
        background: None,
    },
    BuiltinTheme {
        name: "aurora",
        description: "Teal, mint and indigo over arctic night",
        accent: "#2dd4bf",
        accent_alt: "#818cf8",
        mint: "#4ade80",
        warn: "#facc15",
        danger: "#fb7185",
        text: "#e2e8f0",
        muted: "#7c8aa0",
        border: "#334155",
        surface: "#0f172a",
        on_accent: "#041016",
        logo: "#2dd4bf",
        background: Some("#0b1120"),
    },
    BuiltinTheme {
        name: "sunset",
        description: "Warm orange and pink at the end of the day",
        accent: "#fb923c",
        accent_alt: "#f472b6",
        mint: "#86efac",
        warn: "#fde047",
        danger: "#f87171",
        text: "#f5ebe6",
        muted: "#a08c85",
        border: "#4a3a35",
        surface: "#221a18",
        on_accent: "#1a0f0a",
        logo: "#fb923c",
        background: None,
    },
    BuiltinTheme {
        name: "forest",
        description: "Leaf green and lime on deep moss",
        accent: "#4ade80",
        accent_alt: "#a3e635",
        mint: "#34d399",
        warn: "#fbbf24",
        danger: "#fb7185",
        text: "#e7eee9",
        muted: "#7f9488",
        border: "#2f4138",
        surface: "#14201a",
        on_accent: "#06140c",
        logo: "#4ade80",
        background: None,
    },
    BuiltinTheme {
        name: "ocean",
        description: "Cyan and deep blue like a quiet sea",
        accent: "#22d3ee",
        accent_alt: "#3b82f6",
        mint: "#5eead4",
        warn: "#fcd34d",
        danger: "#fda4af",
        text: "#e0f2fe",
        muted: "#7b93a8",
        border: "#2b3f52",
        surface: "#0f1c2b",
        on_accent: "#04121a",
        logo: "#22d3ee",
        background: None,
    },
    BuiltinTheme {
        name: "candy",
        description: "Playful pink and lilac",
        accent: "#f472b6",
        accent_alt: "#c084fc",
        mint: "#6ee7b7",
        warn: "#fcd34d",
        danger: "#fb7185",
        text: "#fdf2f8",
        muted: "#a58ca3",
        border: "#4a2f47",
        surface: "#251424",
        on_accent: "#1b0a17",
        logo: "#f472b6",
        background: None,
    },
    BuiltinTheme {
        name: "tokyo",
        description: "Neon blue and violet in the Tokyo night",
        accent: "#7aa2f7",
        accent_alt: "#bb9af7",
        mint: "#9ece6a",
        warn: "#e0af68",
        danger: "#f7768e",
        text: "#c0caf5",
        muted: "#565f89",
        border: "#3b4261",
        surface: "#1a1b26",
        on_accent: "#0b0d17",
        logo: "#7aa2f7",
        background: Some("#16161e"),
    },
    BuiltinTheme {
        name: "nord",
        description: "Cool, calm blue-grey from the north",
        accent: "#88c0d0",
        accent_alt: "#b48ead",
        mint: "#a3be8c",
        warn: "#ebcb8b",
        danger: "#bf616a",
        text: "#eceff4",
        muted: "#7b88a1",
        border: "#4c566a",
        surface: "#2e3440",
        on_accent: "#12161f",
        logo: "#88c0d0",
        background: Some("#242933"),
    },
    BuiltinTheme {
        name: "gruvbox",
        description: "Warm retro earth tones",
        accent: "#fabd2f",
        accent_alt: "#fe8019",
        mint: "#b8bb26",
        warn: "#d79921",
        danger: "#fb4934",
        text: "#ebdbb2",
        muted: "#a89984",
        border: "#504945",
        surface: "#1d2021",
        on_accent: "#141414",
        logo: "#fabd2f",
        background: Some("#282828"),
    },
    BuiltinTheme {
        name: "amber",
        description: "A CRT amber terminal in a dark room",
        accent: "#ffb000",
        accent_alt: "#ff8c00",
        mint: "#9ccc65",
        warn: "#ffd54f",
        danger: "#ff6e6e",
        text: "#ffe0b2",
        muted: "#a1887f",
        border: "#5d4037",
        surface: "#1c1208",
        on_accent: "#1a1200",
        logo: "#ffb000",
        background: Some("#0d0903"),
    },
    BuiltinTheme {
        name: "matrix",
        description: "Green rain on black",
        accent: "#00ff9c",
        accent_alt: "#22d3a7",
        mint: "#00e676",
        warn: "#ffe082",
        danger: "#ff5252",
        text: "#d7ffe9",
        muted: "#5f8f77",
        border: "#164a34",
        surface: "#07160f",
        on_accent: "#00120a",
        logo: "#00ff9c",
        background: Some("#020a06"),
    },
    BuiltinTheme {
        name: "mono",
        description: "Greyscale with shape-first states",
        accent: "#f4f4f5",
        accent_alt: "#a1a1aa",
        mint: "#d4d4d8",
        warn: "#e4e4e7",
        danger: "#ffffff",
        text: "#f4f4f5",
        muted: "#71717a",
        border: "#3f3f46",
        surface: "#18181b",
        on_accent: "#09090b",
        logo: "#f4f4f5",
        background: None,
    },
    BuiltinTheme {
        name: "brand",
        description: "Mesh gradient: amber, jade and azure on ink",
        accent: "#05d6a1",
        accent_alt: "#128ab3",
        mint: "#05d6a1",
        warn: "#ffd166",
        danger: "#ff6b6b",
        text: "#edf3f1",
        muted: "#7f9299",
        border: "#26383d",
        surface: "#10191d",
        on_accent: "#04110f",
        logo: "#ffd166",
        background: Some("#080c0e"),
    },
];

/// Looks up a built-in theme by name.
#[must_use]
pub fn builtin(name: &str) -> Option<&'static BuiltinTheme> {
    BUILTIN_THEMES.iter().find(|theme| theme.name == name)
}

/// The `[theme]` table of a config file, or a complete theme file.
///
/// Every colour is optional: a config file overrides only what it names, while a
/// theme file supplies the full palette. Unknown keys are rejected so a typo in a
/// 200-line custom theme fails loudly instead of silently doing nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeConfig {
    /// Built-in or file theme this one starts from.
    pub name: String,
    /// One-line description for custom theme files.
    pub description: Option<String>,
    /// Primary accent.
    pub accent: Option<String>,
    /// Secondary accent.
    pub accent_alt: Option<String>,
    /// Positive state.
    pub mint: Option<String>,
    /// Caution.
    pub warn: Option<String>,
    /// Danger.
    pub danger: Option<String>,
    /// Primary text.
    pub text: Option<String>,
    /// Secondary text.
    pub muted: Option<String>,
    /// Borders.
    pub border: Option<String>,
    /// Surface behind dialogs.
    pub surface: Option<String>,
    /// Text on accents.
    pub on_accent: Option<String>,
    /// Logo colour.
    pub logo: Option<String>,
    /// Full-screen background (`"default"` keeps the terminal's).
    pub background: Option<String>,
    /// `rounded`, `plain`, `double` or `thick`.
    pub border_style: String,
    /// `unicode` or `ascii`.
    pub glyphs: String,
    /// Bold headings.
    pub bold: bool,
    /// Italic hints and placeholders.
    pub italic: bool,
    /// `gradient`, `solid` or `minimal`.
    pub logo_style: String,
    /// Heading font: `brand`, `mono`, `block`, `wide`, `underlined` or `clean`.
    pub font: String,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            name: DEFAULT_THEME.to_owned(),
            description: None,
            accent: None,
            accent_alt: None,
            mint: None,
            warn: None,
            danger: None,
            text: None,
            muted: None,
            border: None,
            surface: None,
            on_accent: None,
            logo: None,
            background: None,
            border_style: "rounded".to_owned(),
            glyphs: "unicode".to_owned(),
            bold: true,
            italic: false,
            logo_style: "gradient".to_owned(),
            font: "brand".to_owned(),
        }
    }
}

impl ThemeConfig {
    /// Fills every unset colour from a built-in theme, keeping the overrides.
    ///
    /// Used when saving: the user config then records the complete choice, so a
    /// later change to a built-in default does not silently repaint a theme the
    /// user customised.
    #[must_use]
    pub fn resolved(&self, cwd: &Path) -> ResolvedTheme {
        let base = builtin(&self.name).map_or_else(
            || {
                self.find_theme_file(cwd)
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .and_then(|raw| toml::from_str::<Self>(&raw).ok())
                    .map_or_else(
                        || ResolvedTheme::from_builtin(default_builtin()),
                        |file| file.merged_on(ResolvedTheme::from_builtin(default_builtin()), cwd),
                    )
            },
            ResolvedTheme::from_builtin,
        );

        self.merged_on(base, cwd)
    }

    /// Applies this config's overrides on top of `base`.
    fn merged_on(&self, base: ResolvedTheme, cwd: &Path) -> ResolvedTheme {
        let pick = |value: &Option<String>, fallback: Rgb| {
            value.as_deref().and_then(parse_hex).unwrap_or(fallback)
        };
        let background = match self.background.as_deref() {
            Some("default" | "none" | "transparent") => None,
            Some(text) => parse_hex(text).or(base.background),
            None => self
                .find_theme_file(cwd)
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|raw| toml::from_str::<Self>(&raw).ok())
                .and_then(|file| file.background.as_deref().and_then(parse_hex)),
        };
        // Only values that differ from the struct defaults count as explicit
        // overrides. Without this, a `[theme]` table that names a custom theme
        // would silently reset that theme's border style and glyphs to the
        // defaults.
        let defaults = Self::default();
        ResolvedTheme {
            name: if self.name.is_empty() { base.name.clone() } else { self.name.clone() },
            description: self.description.clone().unwrap_or(base.description),
            accent: pick(&self.accent, base.accent),
            accent_alt: pick(&self.accent_alt, base.accent_alt),
            mint: pick(&self.mint, base.mint),
            warn: pick(&self.warn, base.warn),
            danger: pick(&self.danger, base.danger),
            text: pick(&self.text, base.text),
            muted: pick(&self.muted, base.muted),
            border: pick(&self.border, base.border),
            surface: pick(&self.surface, base.surface),
            on_accent: pick(&self.on_accent, base.on_accent),
            logo: pick(&self.logo, base.logo),
            background,
            border_style: if self.border_style != defaults.border_style
                && BORDER_STYLES.contains(&self.border_style.as_str())
            {
                self.border_style.clone()
            } else {
                base.border_style
            },
            glyphs: if self.glyphs != defaults.glyphs && GLYPH_SETS.contains(&self.glyphs.as_str())
            {
                self.glyphs.clone()
            } else {
                base.glyphs
            },
            bold: if self.bold == defaults.bold { base.bold } else { self.bold },
            italic: if self.italic == defaults.italic { base.italic } else { self.italic },
            logo_style: if self.logo_style != defaults.logo_style
                && LOGO_STYLES.contains(&self.logo_style.as_str())
            {
                self.logo_style.clone()
            } else {
                base.logo_style
            },
            font: if self.font != defaults.font && FONT_STYLES.contains(&self.font.as_str()) {
                self.font.clone()
            } else {
                base.font
            },
        }
    }

    /// How many colour fields this table overrides.
    #[must_use]
    pub fn overridden_colours(&self) -> usize {
        [
            &self.accent,
            &self.accent_alt,
            &self.mint,
            &self.warn,
            &self.danger,
            &self.text,
            &self.muted,
            &self.border,
            &self.surface,
            &self.on_accent,
            &self.logo,
            &self.background,
        ]
        .iter()
        .filter(|value| value.is_some())
        .count()
    }

    /// Where a custom theme file called `self.name` may live, project first.
    fn find_theme_file(&self, cwd: &Path) -> Option<PathBuf> {
        if self.name.is_empty() || builtin(&self.name).is_some() {
            return None;
        }
        theme_dirs(cwd)
            .into_iter()
            .map(|dir| dir.join(format!("{}.toml", self.name)))
            .find(|path| path.is_file())
    }
}

/// A theme after all overrides have been applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedTheme {
    /// Active theme name.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Primary accent.
    pub accent: Rgb,
    /// Secondary accent.
    pub accent_alt: Rgb,
    /// Positive state.
    pub mint: Rgb,
    /// Caution.
    pub warn: Rgb,
    /// Danger.
    pub danger: Rgb,
    /// Primary text.
    pub text: Rgb,
    /// Secondary text.
    pub muted: Rgb,
    /// Borders.
    pub border: Rgb,
    /// Surface behind dialogs.
    pub surface: Rgb,
    /// Text on accents.
    pub on_accent: Rgb,
    /// Logo colour.
    pub logo: Rgb,
    /// Optional full-screen background.
    pub background: Option<Rgb>,
    /// Border style name.
    pub border_style: String,
    /// Glyph set name.
    pub glyphs: String,
    /// Bold headings.
    pub bold: bool,
    /// Italic hints.
    pub italic: bool,
    /// Logo mark style.
    pub logo_style: String,
    /// Heading font: `brand`, `mono`, `block`, `wide`, `underlined` or `clean`.
    pub font: String,
}

impl ResolvedTheme {
    /// Converts a built-in palette into a resolved theme.
    fn from_builtin(theme: &BuiltinTheme) -> Self {
        let rgb = |text: &str| parse_hex(text).unwrap_or(Rgb::new(228, 228, 231));
        Self {
            name: theme.name.to_owned(),
            description: theme.description.to_owned(),
            accent: rgb(theme.accent),
            accent_alt: rgb(theme.accent_alt),
            mint: rgb(theme.mint),
            warn: rgb(theme.warn),
            danger: rgb(theme.danger),
            text: rgb(theme.text),
            muted: rgb(theme.muted),
            border: rgb(theme.border),
            surface: rgb(theme.surface),
            on_accent: rgb(theme.on_accent),
            logo: rgb(theme.logo),
            background: theme.background.and_then(parse_hex),
            border_style: "rounded".to_owned(),
            glyphs: "unicode".to_owned(),
            bold: true,
            italic: false,
            logo_style: "gradient".to_owned(),
            font: "brand".to_owned(),
        }
    }
}

/// The default built-in theme.
fn default_builtin() -> &'static BuiltinTheme {
    builtin(DEFAULT_THEME).unwrap_or(&BUILTIN_THEMES[0])
}

/// One entry in the theme picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThemeEntry {
    /// Identifier to put in `theme.name`.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Accent colour, for the swatch.
    pub accent: String,
    /// Whether this comes with the binary.
    pub builtin: bool,
}

/// Directories searched for custom theme files, most specific first.
#[must_use]
pub fn theme_dirs(cwd: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![cwd.join(".truecode").join("themes")];
    if let Some(user) = user_theme_dir() {
        dirs.push(user);
    }
    dirs
}

/// User-level theme directory.
#[must_use]
pub fn user_theme_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "true-code").map(|dirs| dirs.config_dir().join("themes"))
}

/// Every theme that can be selected, built-ins first, then files.
#[must_use]
pub fn list_themes(cwd: &Path) -> Vec<ThemeEntry> {
    let mut entries: Vec<ThemeEntry> = BUILTIN_THEMES
        .iter()
        .map(|theme| ThemeEntry {
            name: theme.name.to_owned(),
            description: theme.description.to_owned(),
            accent: theme.accent.to_owned(),
            builtin: true,
        })
        .collect();

    for dir in theme_dirs(cwd) {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if entries.iter().any(|existing| existing.name == stem) {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(file) = toml::from_str::<ThemeConfig>(&raw) else {
                continue;
            };
            let resolved = file.resolved(cwd);
            entries.push(ThemeEntry {
                name: stem.to_owned(),
                description: resolved.description,
                accent: resolved.accent.hex(),
                builtin: false,
            });
        }
    }
    entries
}

/// Writes a starter theme file to `.truecode/themes/<name>.toml`.
///
/// Every value is filled in, so the file can be edited without looking up the
/// defaults. Refuses to overwrite an existing file.
pub fn write_theme_template(
    cwd: &Path,
    name: &str,
    base: &str,
    description: &str,
) -> Result<PathBuf, String> {
    if name.is_empty()
        || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err("theme name must use letters, digits, `-` or `_`".to_owned());
    }
    let dir = cwd.join(".truecode").join("themes");
    let path = dir.join(format!("{name}.toml"));
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    let mut theme = ThemeConfig {
        name: base.to_owned(),
        description: Some(description.to_owned()),
        ..ThemeConfig::default()
    };
    let resolved = theme.resolved(cwd);
    base.clone_into(&mut theme.name);
    theme.accent = Some(resolved.accent.hex());
    theme.accent_alt = Some(resolved.accent_alt.hex());
    theme.mint = Some(resolved.mint.hex());
    theme.warn = Some(resolved.warn.hex());
    theme.danger = Some(resolved.danger.hex());
    theme.text = Some(resolved.text.hex());
    theme.muted = Some(resolved.muted.hex());
    theme.border = Some(resolved.border.hex());
    theme.surface = Some(resolved.surface.hex());
    theme.on_accent = Some(resolved.on_accent.hex());
    theme.logo = Some(resolved.logo.hex());
    theme.background = resolved.background.map(Rgb::hex);

    let body = toml::to_string_pretty(&theme).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    std::fs::write(&path, body).map_err(|err| err.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project() -> tempfile::TempDir {
        tempfile::tempdir().expect("a temporary directory")
    }

    #[test]
    fn hex_colours_parse_in_every_form_a_person_writes() {
        assert_eq!(parse_hex("#38bdf8"), Some(Rgb::new(56, 189, 248)));
        assert_eq!(parse_hex("38bdf8"), Some(Rgb::new(56, 189, 248)));
        assert_eq!(parse_hex("#fff"), Some(Rgb::new(255, 255, 255)));
        assert_eq!(parse_hex("#0af"), Some(Rgb::new(0, 170, 255)));
        assert_eq!(parse_hex("nope"), None);
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(Rgb::new(56, 189, 248).hex(), "#38bdf8");
    }

    #[test]
    fn every_builtin_theme_has_valid_and_readable_colours() {
        for theme in BUILTIN_THEMES {
            for colour in [
                theme.accent,
                theme.accent_alt,
                theme.mint,
                theme.warn,
                theme.danger,
                theme.text,
                theme.muted,
                theme.border,
                theme.surface,
                theme.on_accent,
                theme.logo,
            ] {
                assert!(
                    parse_hex(colour).is_some(),
                    "{} has an invalid colour {colour}",
                    theme.name
                );
            }
            let text = parse_hex(theme.text).expect("text colour");
            let surface = parse_hex(theme.surface).expect("surface colour");
            let contrast = (u16::from(text.r) + u16::from(text.g) + u16::from(text.b))
                - (u16::from(surface.r) + u16::from(surface.g) + u16::from(surface.b));
            assert!(contrast > 200, "{} is too low-contrast to read", theme.name);
        }
    }

    #[test]
    fn names_are_unique_and_the_default_exists() {
        let mut names: Vec<&str> = BUILTIN_THEMES.iter().map(|theme| theme.name).collect();
        let before = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), before);
        assert!(builtin(DEFAULT_THEME).is_some());
    }

    #[test]
    fn overrides_replace_only_the_colours_they_name() {
        let cwd = temp_project();
        let config = ThemeConfig {
            name: "midnight".to_owned(),
            accent: Some("#ff0000".to_owned()),
            ..ThemeConfig::default()
        };
        let resolved = config.resolved(cwd.path());
        assert_eq!(resolved.accent, Rgb::new(255, 0, 0));
        assert_eq!(resolved.accent_alt, Rgb::new(167, 139, 250));
    }

    #[test]
    fn an_invalid_override_falls_back_instead_of_breaking_the_interface() {
        let cwd = temp_project();
        let config = ThemeConfig {
            accent: Some("not-a-colour".to_owned()),
            border_style: "wobbly".to_owned(),
            font: "not-a-font".to_owned(),
            ..ThemeConfig::default()
        };
        let resolved = config.resolved(cwd.path());
        assert_eq!(resolved.accent, Rgb::new(56, 189, 248));
        assert_eq!(resolved.border_style, "rounded");
        assert_eq!(resolved.font, "brand");
    }

    #[test]
    fn every_heading_font_resolves_and_unknown_fonts_fall_back() {
        let cwd = temp_project();
        for style in FONT_STYLES {
            let config = ThemeConfig { font: style.to_owned(), ..ThemeConfig::default() };
            assert_eq!(config.resolved(cwd.path()).font, style, "font `{style}` must resolve");
        }
        let unknown = ThemeConfig { font: "comic-sans".to_owned(), ..ThemeConfig::default() };
        assert_eq!(unknown.resolved(cwd.path()).font, "brand");
    }

    #[test]
    fn a_custom_theme_file_shows_up_in_the_picker_and_resolves() {
        let cwd = temp_project();
        let dir = cwd.path().join(".truecode").join("themes");
        std::fs::create_dir_all(&dir).expect("create theme dir");
        std::fs::write(
            dir.join("paper.toml"),
            "name = \"midnight\"\ndescription = \"Paper white\"\naccent = \"#111111\"\nborder_style = \"double\"\n",
        )
        .expect("write theme");

        let entries = list_themes(cwd.path());
        assert!(entries.iter().any(|entry| entry.name == "paper" && !entry.builtin));

        let config = ThemeConfig { name: "paper".to_owned(), ..ThemeConfig::default() };
        let resolved = config.resolved(cwd.path());
        assert_eq!(resolved.accent, Rgb::new(17, 17, 17));
        assert_eq!(resolved.border_style, "double");
    }

    #[test]
    fn a_theme_template_contains_every_colour_and_never_overwrites() {
        let cwd = temp_project();
        let path = write_theme_template(cwd.path(), "mine", "sunset", "Mine").expect("writes");
        let raw = std::fs::read_to_string(&path).expect("reads");
        assert!(raw.contains("accent ="));
        assert!(raw.contains("logo ="));
        assert!(write_theme_template(cwd.path(), "mine", "sunset", "Mine").is_err());
    }
}
