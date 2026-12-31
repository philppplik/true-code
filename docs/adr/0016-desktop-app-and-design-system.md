# 0016 — Desktop app and design system

Status: accepted · 2026-12-31

## Context

true-code has been a terminal tool: a headless CLI and a ratatui TUI over one
engine. People who want to review diffs, read session timelines or manage keys
and project files are stuck with terminal ergonomics, and there was no single
documented visual language to reuse. The request: a design system (CSS custom
properties, Tailwind config, 30+ components, live docs), and a Tauri 2 app that
is as capable as the CLI, friendly for a GUI, and native on Windows, macOS and
Linux — with the same pages and navigation areas.

## Decision

**A second interface, not a second implementation.** `desktop/src-tauri` is a
Tauri 2 app that depends on the existing crates (`tc-agent`, `tc-config`,
`tc-tools`, `tc-mcp`, `tc-providers`, `tc-core`). The engine crates stay free of
UI dependencies. One Tauri command, `api(action, params)`, adapts every
user-facing operation: state, config/theme/boot, providers and keys, models and
live lists, sessions, approvals, questions, undo, verify, doctor, project file
editing, MCP testing, about and update check.

**Its own Cargo workspace.** `desktop/src-tauri` is excluded from the root
workspace. Release tests, lint, docs and MSRV checks of the engine therefore do
not change, and desktop dependencies (Tauri, `reqwest`, `toml`) never enter the
CLI binary.

**Events and approvals, not polling.** Agent events are forwarded to the window
as `agent-event` (text, tool start/finish, turn cost, proof, question, plan,
notice, finish, failure); `run-state` carries running/stopped; an approval shows
as `approval-request` and the UI answers through a `oneshot` channel. Approvals
offer approve once, allow tool for the session, deny and abort; **Enter never
approves**, matching the TUI (ADR 0006). Keys stay in the OS keyring or the
environment; the UI never writes secrets to disk.

**Mode is a session property.** The permission mode is fixed when an agent is
built, so changing the mode (or enabling Learn) starts a new session, with a
confirmation when a transcript is open. Session logs remain in
`.truecode/sessions/`. `undo_session` reverts the newest change of a chosen,
inactive session by restoring its backup and appending a `Reverted` event to
that session's log.

**Same pages, GUI-friendly.** Chat, Overview, Providers & Models, Doctor, Verify,
Learn, Sessions, Tools, Rules, Skills & Commands, Hooks, MCP servers, Settings
(same Theme/Colors/Style/Boot tabs plus a GUI-only Session & project tab) and
About (About/Developer/Licenses/Update). Theme and boot are saved to the user
config through the same `Config::save_theme`/`save_boot`; project settings and
rules are edited as validated files inside the project. A native folder picker
switches projects, links open in the system browser, and the boot intro follows
`[boot]`.

**Design system is the single visual source.** `design/tokens.css` takes the
twelve built-in palettes 1:1 from `tc-config::theme`, derives semantic tokens
with `color-mix()`, and adds spacing, type, radius, shadow and motion scales;
`design/components.css` defines 60+ `tc-*` components; `design/tailwind.config.js`
exposes the same tokens to Tailwind; `design/index.html` renders every component
live with a theme picker. `desktop/ui/` ships byte-identical copies of
`tokens.css` and `components.css`; a Rust test fails if they drift. Resolved
themes are applied as CSS variables on the document root, so custom themes and
overrides behave identically to the TUI.

**Icons.** `scripts/generate-desktop-icons.py` derives the Tauri icon set
(`32x32`, `128x128`, `128x128@2x`, Windows `.ico`, macOS `.icns`) from
`assets/icon.png`; the CLI/TUI icons keep using `scripts/generate-icons.py`.

## Consequences

- Engine CI is untouched; the desktop crate is built separately with
  `cargo run` / `cargo tauri build` (the Tauri CLI is not required to run it).
- The desktop app is not yet part of the release workflow or the CI matrix;
  installers are currently produced locally. Signing/notarisation on macOS and
  Windows is still a packaging task.
- The frontend is plain HTML/CSS/JS using `withGlobalTauri`; there is no npm
  toolchain, no bundler and no remote content. File editing is limited to the
  same allow-list as the CLI (`.truecode/*.toml`, themes, skills, commands and
  note files).
- A GUI-only capability gap remains deliberate: `truecode -p` (headless) stays
  CLI-only, and the docs page `design/index.html` is a local file rather than
  part of the installed binary.
