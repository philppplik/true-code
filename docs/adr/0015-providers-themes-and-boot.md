# 0015 — Provider catalogue, themes and boot intro

Status: accepted · 2026-12-31

## Context

0.2.0 spoke Anthropic, OpenAI and OpenRouter through hand-written clients, and
the TUI had one hard-coded colour palette. Users asked for more endpoints
(including local servers and arbitrary custom gateways), for real theme support
with a settings screen, for a themed logo and app icon, and for a boot intro.

## Decision

**One client per protocol, one table of vendors.** `tc-config::catalog` lists ten
vendors: Anthropic, OpenAI, Google, DeepSeek, OpenRouter, Grok, Ollama,
llama.cpp, LM Studio and `custom`. Each `Vendor` carries `protocol`, `base_url`,
`api_key_env`, `key_required` and `local`. Every OpenAI-compatible gateway and
local server goes through `tc-providers/src/openai.rs`; Anthropic through
`anthropic.rs`; Google Gemini has a native client (`google.rs`) using
`streamGenerateContent?alt=sse`, `functionCall`/`functionResponse` and
`usageMetadata`. `custom` requires a `base_url` and takes an `api_style`
(`openai`, `anthropic` or `google`) plus an optional `api_key_env`. Base URLs
with or without a trailing `/v1` are normalised. Request shaping is per protocol:
`max_completion_tokens` is sent only to OpenAI, `max_tokens` to the others.

**Themes are data, live in `tc-config`, and are applied globally in the TUI.**
`ThemeConfig` holds a theme name plus optional overrides for twelve colours
(accent, accent_alt, mint, warn, danger, text, muted, border, surface,
on_accent, logo, background) and style (border_style, glyphs, bold, italic,
logo_style). `ResolvedTheme` is the result of applying overrides to a built-in
theme or a custom file in `.truecode/themes/<name>.toml` or the user config
`themes/` folder. The engine crates stay free of UI dependencies; `tc-tui`
keeps a process-wide `RwLock<Theme>` and reads colours through accessors.

**Settings edits the user config, never the repository.** `/settings` has four
tabs (Theme, Colors, Style, Boot) with a live preview. Committed changes go
through `Config::save_theme` / `save_boot`, which read-modify-write only the
`[theme]` and `[boot]` tables of the user config file.

**The logo is a 16×16 pixel art mark rendered from a half-block bitmap.** The
white source SVG lives in `assets/logo.svg`; the TUI renders the mark in theme
colours (gradient, solid or minimal) for the welcome screen, the settings
preview and the boot intro. `scripts/generate-icons.py` builds `icon.png` and
`icon.ico` from the same geometry.

**The boot intro is optional and never blocks.** It plays for `duration_ms`
(default 1100 ms), skips on any key, and can be disabled or switched to a
wordmark-only animation in `/settings` → Boot or `[boot]` in the config.

**The Windows installer decodes the checksum list explicitly.** GitHub serves
`SHA256SUMS.txt` as `application/octet-stream`; PowerShell 5.1 hands that to a
script as `System.Byte[]`. `install.ps1` now decodes the bytes as UTF-8, strips a
BOM and splits on CRLF/LF, so ARM64 installs find `truecode-windows-arm64.exe`.

## Consequences

Good: adding an OpenAI-compatible vendor is a table entry, not a new client.
Themes, settings and boot state are plain config that can be diffed and shared
in a repository under `.truecode/themes/`. Local models need no account. The
TUI has one palette source, so every screen — including modals and boot — follows
the active theme.

Bad: a custom endpoint is only as good as its protocol claim; a gateway that
partially implements the OpenAI API may still fail on tool calls. Google's native
API differs enough from the others that its client must be maintained separately.
Theme tests that mutate the process-wide theme need a test lock to stay
deterministic under parallel test threads.

Not covered: OAuth-based providers, streaming reasoning summaries other than
those the vendors expose, font files (typeface choice stays with the terminal),
and syncing themes between machines.
