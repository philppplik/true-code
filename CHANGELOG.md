# Changelog

All notable changes to this project are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the version is `0.x`, breaking changes can land in a minor release.

## [0.8.0] - 2027-01-02

### Added

- **Intent router v2.** `tc-agent::router` combines the deterministic fast
  path, direct-conversation tool gating and model fallback in one pure
  decision with stable reason codes (`fast-path-match`, `fast-path-ambiguous`,
  `direct-greeting`, `direct-creative`, `direct-prefix`, `project-marker`,
  `project-path`, `project-context`, `code-cue`, `tool-history`,
  `prompt-context`, `default-project`, `prompt-too-long`, `empty-prompt`).
  Project turns and unclear prompts always keep tools. `truecode route`
  inspects one prompt (`--json` for scripts), `truecode route --corpus` runs
  the built-in regression corpus and exits non-zero on drift, and `/context`
  shows the latest turn's route and reason code.
- **Memory governance.** `tc-tools::memory` adds a governed memory store with
  explicit scope (`project` under `.truecode/memory/governed.json`, `global`
  in the per-device config directory), importance 1–5, age decay (one point
  per 30 idle days, floor 1, prune expired importance-1 entries after 180
  days), forget by id or text, JSON/Markdown export and a prompt preview.
  Entries are redacted before storage; sensitive paths are refused. The
  non-empty prompt section is injected into the system prompt. `truecode
  memory list|add|forget|decay|export|prompt` and the TUI `/memory` command
  expose it.
- **Deterministic error-to-fix rulebook.** `tc-tools::rulebook` maps common
  build, lint and format failures to whitelisted fixers: `fmt-diff`
  (`cargo fmt --all`, `gofmt -w .`, `ruff format .`), `clippy-autofix`
  (`cargo clippy --fix --allow-dirty --allow-staged --workspace --all-targets`),
  `compiler-suggestion` (`cargo fix --allow-dirty --allow-staged --workspace
  --all-targets`) and `ruff-autofix` (`ruff check --fix .`). `truecode fix` runs
  the rulebook first, re-runs checks and skips the model when everything
  passes; only remaining failures reach the model repair loop. `--dry-run`
  prints the plan; headless fixes that change files still need `--yes`. Test
  failures, panics, unresolved names and lints without automatic fixes always
  go to the model. Rules never parse commands from output.
- **Code-intelligence index without AI.** `tc-tools::codeindex` builds a local
  deterministic index cached at `.truecode/cache/code-index.json`: line-based
  symbols (the same heuristic extractor as the repository map), a heuristic
  call graph, test mapping by naming convention, symbol references and inline
  tests, and git ownership (top authors and last change date from the newest
  250 non-merge commits; missing git leaves the section empty). Sensitive
  paths are never indexed. The index adds a compact section to the system
  prompt, contributes **Related tests** to `verify --changed` and extends
  `review` with symbols, cross-file callers, mapped tests and owners.
  `truecode index [QUERY] [--json] [--rebuild]` inspects it.
- **Local hub (OpenAI-compatible).** `truecode hub [--port 8765] [--token
  TOKEN]` serves `GET /health`, `GET /v1/models` and `POST
  /v1/chat/completions` (streaming SSE and single JSON responses) on
  `127.0.0.1` only. The `model` field accepts `truecode`, the configured
  model, a `provider/model` id or a model id of the configured provider.
  Optional bearer token via `--token` or `TRUECODE_HUB_TOKEN`. No shell, file
  or MCP tools are exposed; keys stay in true-code's own lookup.
- **Read-only MCP server.** `truecode mcp-server` speaks newline-delimited
  JSON-RPC 2.0 over stdio (`initialize`, `ping`, `tools/list`, `tools/call`)
  and exposes `read_file`, `list_dir`, `glob`, `grep`, `repo_map` and
  `lsp_diagnostics` to editors. The workspace boundary, built-in default-deny
  permission rules and `.truecode/permissions.toml` apply; output is redacted
  and suspicious content is wrapped by the prompt-injection guard. No shell,
  edits, web fetch or MCP relay.
- **CLI documentation.** New `docs/CLI.md` is the complete command reference:
  global flags, exit codes, every command, new router/memory/index/rulebook/
  hub/MCP sections, configuration, environment and file locations. `truecode
  help` gained topics for `route`, `memory`, `index`, `hub`, `mcp-server` and
  the rulebook, and the TUI help lists `/memory`.
- **Blood reference checks extended.** `labs/blood` now mirrors the router
  reason codes, rulebook rule ids and memory decay formula as Blood functions
  with tests (7 tests pass on the VM and natively).

### Changed

- **`verify --changed` shows related tests.** The check plan lists test files
  mapped from changed sources by the code index, next to the existing **Not
  checked** notes.
- **`review` carries deterministic code intelligence.** The redacted diff is
  followed by symbols, cross-file callers, mapped tests and git owners for the
  changed files, bounded to keep the review prompt small.
- **Prompt context includes governed memory and code intelligence.** Non-empty
  governed memory and a compact code-index summary are added to the system
  prompt (the index summary only when `[context] repo_map` is on).
- **Desktop lockfile synced.** `desktop/src-tauri/Cargo.lock` now matches the
  0.8.0 workspace version, so the release tag has a consistent lockfile.

### Fixed

- **`desktop/src-tauri/Cargo.lock` version drift.** The desktop lockfile still
  named `truecode-desktop` 0.6.0 after the 0.7.0 release; it is updated with
  the workspace bump to 0.8.0.

## [0.7.0] - 2027-01-02

### Added

- **Effect firewall v2.** A pure, shared policy engine now evaluates shell
  commands, paths, tool calls and MCP calls before execution. The hardened
  Pilot checks (segment chains, substitutions, nested shells, lexical path
  normalization, destructive-command corpus) are shared with `tc-tools`; every
  call gets a deterministic dry-run effect preview. The shell tool refuses
  critical commands at preview and run time with a stable rule id.
- **Proof/check planner.** `verify::plan_checks` maps changed files to affected
  Rust packages, widens to the workspace when root manifests or shared sources
  change, and skips build/tests for docs-only changes. `truecode verify
  --changed` prints the plan, including what it does not check. Checks run in
  order; parallel execution is still open.
- **Flight recorder for attempts.** `tc-agent::flight` stores file snapshots by
  SHA-256 under `.truecode/flight/objects`, appends attempt manifests, restores
  files across sessions with an integrity check, compares attempts A/B, and
  renders a deterministic replay plan for failed checks without a model.
  `truecode flight` exposes list, record, show, compare, restore and replay.
- **Secret shield.** Redaction now also covers OpenRouter, provider, GitHub,
  AWS, Slack, Google, npm, GitLab and Hugging Face tokens, JWTs, Basic auth,
  connection-string credentials and key/value pairs. `redact_with_audit`
  reports counts per category without keeping values, and outbound conversation
  messages (text, tool arguments and tool results) are redacted before every
  provider call when secret redaction is enabled.
- **Prompt-injection guard.** Every tool output is scanned as untrusted data by
  `tc-tools::injection_guard`, with source mapping for repo, web, MCP and other
  tool output. Known override, prompt-probe, secret-extraction, exfiltration,
  concealment and role-markup patterns produce stable rule ids; suspicious
  output is wrapped in an `<untrusted-data>` block that cannot be broken out of,
  and a notice is emitted. The existing `prompt-shield` lab delegates to it.
- **Blood reference checks.** New `labs/blood` package checks path normalization,
  critical-command rules and injection patterns with Blood tests (run with
  `blood test --engine vm` or natively). `.truecode/labs/guard-audit.blood` is an
  optional Blood analyzer for the `blood-scripts` lab.
- **Interactive slash-command suggestions.** The suggestion popup above the TUI
  input is now selectable: Up/Down and PageUp/PageDown move the highlight,
  Tab/Enter accept the highlighted command, Esc dismisses the popup until the
  next edit, and the mouse can hover, click or wheel through suggestions. A
  window counter shows which suggestions are visible when there are more than
  eight.
- **Labs visibility.** `truecode labs` now marks every one of the 51 features
  `[ON]` or `[off]`, prints the active count and shows the running-agent
  intervention for each feature (also in `labs manifest [json]` as
  `intervention`). The TUI sidebar shows the active Labs count and ids, and
  `/labs` lists active features with their interventions. `docs/LABS.md` has a
  full intervention table.
- **Bounded memory and repo-map focus.** Episodic memory skips lines and paths
  with credentials or sensitive material, reads at most the newest 8 MiB /
  50,000 lines of a session log, and keeps its graph at 400 entities / 512 KiB
  and its prompt section at 1,400 characters. Repo-map usage skips sensitive
  paths and is capped at 2,000 entries / 256 KiB; the injected map section is
  capped at 4,000 characters, including across many sessions.
- **Built-in default-deny permissions.** Critical actions are denied by default
  without any project rule file: reading or editing secrets and credentials
  (`.env`, SSH keys, private keys, credential stores), editing `.git/`,
  `.github/workflows/` and `.truecode/` policy files, and destructive shell/git
  commands (privilege escalation, recursive deletes of system/home paths, disk
  wipes, shutdown/reboot, `curl | sh`, force-push and hard resets). Defaults are
  listed and labelled in `truecode permissions` and `/permissions`.
- **TrueCode Pilot first slice.** New UI-independent `tc-pilot` crate with a
  deterministic fast-path compiler (English and German), Guide/Assist/Drive/
  Dry-run modes (colour + symbol + word), safety gate, line-wise action
  protocol, action ledger and receipts, ink primitives with POINT-tag parsing,
  lens/region model, voice/barge-in state, stop/takeover detection and portable
  lesson/action recipes with replay. `truecode pilot [--mode …] [--json]
  <utterance>`, `truecode pilot repl`, `pilot modes` and `pilot replay` expose
  it in the CLI. The desktop app gains a whiteboard/overlay
  preview (`desktop/ui/pilot-overlay.html`) with ink canvas, mode ring,
  push-to-talk orb, stop and privacy indicators. Native screen capture, input
  injection, VAD/STT/TTS and global hotkeys remain in the backlog.
- **Backlog and Pilot documentation.** New `docs/BACKLOG.md` (product naming,
  12 prioritised follow-ups, 10 stack ideas, 30 Pilot feature ideas, deferred
  demos/launch work and reference projects) and `docs/PILOT.md` (architecture,
  CLI, overlay, safety and limits).

### Changed

- **Context gauge shows the latest request, not the session total.** The TUI
  context meter and percentage now use the latest turn's prompt tokens and are
  clamped to 100%, so a long session no longer reads 162%. Cumulative session
  input/output tokens stay visible separately with clear labels. `/context`
  reports an honest breakdown of system prompt, repository map, messages and
  tool schemas, including estimated prompt tokens.
- **Cheaper simple turns.** General conversation and creative prompts (for
  example asking for a short poem) no longer carry the full tool schema set or
  trigger unnecessary repository exploration; the system prompt tells the model
  to answer directly and only inspect the project when the request depends on
  it. Code and project requests keep their tools.
- **Plain-text output rules for CLI/TUI.** The system prompt now asks for plain
  text without rich formatting: short lines around 72–80 columns, short
  paragraphs and bullets, no wide tables or ASCII art, fenced code blocks with
  a language, and file paths inline. The TUI transcript reserves a right gutter
  before the frame, computes hanging indents from the real prefix width and
  hard-wraps long tokens instead of breaking at the right border.
- **More heading font presets.** `/settings` → Style offers additional
  heading font presets: `brand`, `mono`, `block` ASCII, `wide`, `underlined` and
  `clean` for better readability and visual choice.
- **Calmer ultra effort.** The ultra gradient now advances about 0.8 s per step
  instead of every few frames and blends toward the normal accent for borders,
  labels and the loader, so it signals depth without blinking or flickering.

### Fixed

- **Blood script runner arguments.** The `blood-scripts` lab now passes `--`
  before `--input`, so Blood 0.0.30 forwards the flag to the script instead of
  rejecting it as an unknown runner flag.
- **Pilot safety edge cases.** The Pilot safety gate now checks every chained
  command segment, nested shells, command substitutions and environment
  wrappers, and normalizes paths lexically (home and Windows environment
  variables, `..`, repeated separators, drive roots). It denies recursive
  deletion of root, home, system paths and working-tree wildcards; force and
  remote-delete pushes with global git flags; hard resets, destructive clean,
  checkout and restore; device redirection, disk tools, PowerShell/CMD delete
  variants and more download-to-shell forms. Sensitive paths are also denied
  for deletions and key combinations are matched regardless of spacing.
- **Direct-conversation tool gate is conservative.** Project questions, code
  identifiers, failure symptoms and context words (`my`, `our`, `here`, German
  equivalents) always keep tool schemas. Greetings only count when the whole
  prompt is a short social phrase, creative requests need both a writing verb
  and a creative noun, and prompt-time hook or thread context keeps tools on.
- **Labs status padding.** Active features in the full Labs status list now
  render as `[ON]` with a single space before the feature id instead of the
  broken `[ON ]`; covered by the status test.

## [0.6.0] - 2027-01-02

### Added

- **All 50 Labs ideas implemented (51 features with Blood).** The second wave
  completes the Labs catalogue: transcript minimap, split-diff review with
  per-hunk decisions, fuzzy workflow palette (`Ctrl+P`), interactive proof
  timeline, focus mode, session cost heat bar, approval queue, visual worktree
  switcher, accessible mode and inline error drawer; episodic memory graph,
  bounded multi-agent negotiation, deterministic agent replay, progressive
  repo-map focus, context compression checkpoints; sandboxed shell profiles,
  MCP capability firewall, plugin signing/provenance, encrypted artifact vault;
  worktree-per-task, watch mode with budgets, rollback timeline, portable task
  recipes; Claude-compatible hook bridge and Blood script extensions. Every
  feature stays opt-in and off by default.
- **MCP capability firewall.** `.truecode/mcp-firewall.toml` defines per-server
  tool allowlists, explicit deny lists, effect classification (read, write,
  execute, fetch), argument byte/string/depth/item limits and a SHA-256 server
  identity pin over command, args and env names. Servers without a policy and
  unknown tools are denied; all MCP calls still ask approval.
- **Live `/settings` application.** Changes to Models, Context, LSP, Security
  and Repair from the TUI settings screen are pushed into the running agent
  session immediately: model routing rebuilds, repository-map section refreshes,
  LSP enable/timeout, secret redaction and repair attempts update without a
  restart. Values are still persisted to the user config.
- **Safety and trust tooling.** Sandboxed shell profiles with deny-by-default
  allowlists and OS sandbox wrapping; Ed25519 plugin signing, digest/source
  pins and trust-on-first-use store; TCVAULT1 encrypted artifact vault
  (ChaCha20-Poly1305 + Argon2id); rollback timeline with checkpoint preview and
  restore; allowlisted Blood script analyzers with bounded input/output.
- **Agent and context tooling.** Episodic memory graph (redacted, local),
  deterministic replay provider and fixtures, progressive repo-map ranking,
  structured context checkpoints injected during compaction, and bounded
  negotiation records with evidence requirement.
- **Delivery and workflow tooling.** Managed task worktrees (branches never
  deleted automatically), watch mode with debounce/run/cost budgets, portable
  recipes with tool-subset validation, split-diff apply with rejected hunks
  left unapplied, Claude hook bridge, fuzzy palette helpers and error triage.
- **Documentation and release.** README, INSTALL, CHANGELOG, `docs/LABS.md` and
  `docs/LABS-IDEAS.md` now document all 50 implemented Labs ideas and v0.6.0.

### Tests

- New module tests for plugin trust, context/memory/checkpoints, sandbox
  profiles/hook bridge/Blood scripts/rollback, split diff/worktrees/watch/
  recipes, encrypted vault, MCP firewall, replay and TUI Labs helpers.

## [0.5.0] - 2027-01-02

### Added

- **Labs wave.** 26 opt-in Labs features: the 25 highest-value ideas from
  `docs/LABS-IDEAS.md` plus `blood`. Security helpers (`secret-gate` blocks
  commits and real deploys containing secrets, `tripwire` confirms sensitive
  files, `policy-guard` warns on weakened rules, `prompt-shield`, `net-ledger`),
  extension and prompt tools (`extension-inspector`, `plugin-preview`,
  `hook-debugger`, `hook-templates`, `skill-linter`, `prompt-compat`,
  `prompt-playground`, `mcp-catalog`, `labs-manifest`, `tool-hints`), delivery
  helpers (`deploy-canary`, `release-notes`, `ci-triage`, `format-changed`,
  `deps-diff`, `docker-preflight`, `diff-summary`, `blood-probe`) and thread
  controls (`thread-budget`, `thread-mailbox`). `truecode labs enable all`,
  `labs run <id>` and `labs manifest [json]` manage them; every feature stays
  off by default.
- **Persistent subagent threads and orchestrator.** Subagents keep durable
  thread trees under `.truecode/threads/`, exchange typed messages and return
  results to their parent. Built-in agents: explore, reviewer, builder, tester
  and orchestrator. `truecode threads [--json]` renders the tree.
- **Extensions, Git and deploy tools.** `git` and `deploy` tools with bounded
  arguments and approval on every mutation or real deploy; MCP presets now
  explain capabilities, environment requirements and risk; plugins, skills,
  hooks and extension sources are inspectable with `plugins explain`,
  `plugins preview`, `skills --lint`, `hooks add --template` and
  `mcp explain`.
- **`/settings` wave 1.** Five new TUI tabs — Models, Context, LSP, Security
  and Repair — with visible defaults, editing and user-config persistence
  (`save_models`, `save_context`, `save_lsp`, `save_security`, `save_repair`).
  The settings screen now has eleven tabs and a two-row tab bar.
- **Thread persistence hardening.** Cross-process lock file plus reload-merge,
  unique temp files and atomic replace, last-good `.bak`, corrupt-registry
  quarantine (max 5), normalization on load/save, and hard growth caps (500
  messages, 256 nodes, 64 children per node, 2 MiB registry). Thread budget
  snapshots and a mailbox digest are exposed to the agent.
- **Documentation.** New `docs/LABS.md` feature guide and safety model; the
  ranked top-25 table and implementation notes in `docs/LABS-IDEAS.md`;
  README and `docs/INSTALL.md` updated for Labs, hardened threads and the
  eleven settings tabs.

### Fixed

- Thread registries survive concurrent subagent writers instead of losing
  updates, recover from truncated or corrupt JSON via `.bak`, and stay bounded
  in size.
- Hook post-tool failures are appended to output, `.mcp.json` rejects non-object
  documents, and `mcp add --arg -y` no longer fails on hyphenated arguments.

### Tests

- Release suites pass on Windows: tc-agent 156 tests (including 25 thread
  tests), tc-tools labs and git tests, tc-tui 89 tests and tc-config 93 tests.
- CI passed on Ubuntu, Windows and macOS with format, clippy, docs, MSRV and
  dependency-advisory checks.

## [0.4.0] - 2026-12-31

### Added

- **Reasoning effort.** One scale (`off`, `low`, `medium`, `high`, `ultra`) maps
  onto each vendor's own knob: OpenAI `reasoning_effort`, Anthropic extended
  thinking and Gemini thinking budget. Set it per run with `truecode --effort`,
  or persistently with `/effort <level>` in the TUI (saved to the user config)
  or `effort = "high"` in `config.toml`. Off sends no extra field.
- **Error log.** Provider, agent and CLI failures are appended to
  `errors.jsonl` in the data directory. `truecode logs` shows them (`--json`,
  `--limit`, `--clear`); `/logs` shows the newest inside the TUI. Keys, prompts
  and file contents are never logged. This makes failures comparable across
  runs so the next release can fix them.
- **TUI editing and navigation.** Input history with ↑/↓ (draft kept), word
  movement with Ctrl+←/→, selection with Shift+←/→, Ctrl+Shift+←/→ and Ctrl+A,
  Home/End, Delete, Ctrl+W/K/U, and mouse-wheel scrolling in the transcript,
  approval diffs and About. The transcript now follows the bottom, scrolls back
  to the start, and shows a slim scrollbar; long input scrolls horizontally
  instead of running off screen.
- **More slash commands:** `/new`, `/clear`, `/status`, `/effort`, `/export`,
  `/init`, `/sessions`, `/logs`, `/quit` (`/exit`), with descriptions in `/help`.
- **CLI commands:** `truecode setup`, `truecode help [topic]`, `truecode skills
  [name]`, `truecode plugins`, `truecode logs`, and `--effort`.
- **Website.** A responsive onepager in `site/` deployed to GitHub Pages with
  hero, MVP, features, trust, comparison table, security, FAQ and footer.
- **Desktop sidebar with chats.** Recent chats (titled by their first prompt)
  sit in the sidebar; clicking a past chat opens it read-only with its model,
  time, spend and an undo action. Setup pages (Providers & Models, Doctor,
  Verify, Learn) are collapsed into a Setup group with a badge when something
  needs attention. Navigation uses inline Lucide-style icons.
- **Desktop Windows title bar.** Custom title bar with minimize, maximize/
  restore and close, dragging via the topbar, and state synced on resize.
- **Desktop scrollbars and wrapping.** Slim themed scrollbars, selection and
  focus styles, and a fixed chat layout: the transcript scrolls on its own and
  long words and code wrap instead of breaking the layout.
- **Release workflow builds desktop apps.** Windows portable exe and NSIS
  setup, macOS arm64 and x64 dmg, Linux AppImage and deb, published under
  stable names with SHA-256 checksums.
- **Desktop app (Tauri 2).** A native GUI over the same engine in `desktop/`
  with the same sections as the CLI and TUI: Chat, Overview, Providers & Models,
  Doctor, Verify, Learn, Sessions, Tools, Rules, Skills & Commands, Hooks, MCP
  servers, Settings and About. Approvals show the full diff, command or URL;
  learning questions, budget warnings, proof of work, session timelines with
  undo, project file editors, live model lists, OS-keyring key storage, a native
  folder picker, recent projects and a command palette are included. Themes,
  colours, style, boot intro and project settings are shared with the CLI
  through the same config files ([ADR 0016](docs/adr/0016-desktop-app-and-design-system.md)).
- **Design system.** CSS custom properties derived 1:1 from the twelve theme
  palettes plus spacing, type, radius, shadow and motion scales; a matching
  Tailwind config; 60+ `tc-*` components; and a live documentation page
  (`design/index.html`) with a theme picker. The desktop app ships the same
  tokens and components, guarded by a test.
- **README header.** `assets/truecode-header.png` now carries the logo and
  wordmark; the duplicated logo and heading are gone.
- **UX audit.** `docs/UX-AUDIT-2026-12.md` records the user-journey,
  human-centred-design and UI/UX review of broom and true-code.

### Fixed

- **Security: cleartext logging (code scanning #1).** `truecode auth login` no
  longer prints a provider's API key environment variable name; it only says
  that the variable is set and takes precedence.
- Desktop UI: approval and question shortcuts work while the composer had
  focus, and focus moves into the dialog (Enter still never approves).
- Desktop UI: storing a key from Providers clears the "connect a provider"
  state and completes a pending model switch.
- Desktop UI: `/theme` and `/model` refresh the app immediately.
- Desktop UI: session timeline names and covers every event kind; project notes
  are editable; custom endpoints accept the `google` API style and no longer
  overwrite the configured key variable; the overview learning summary is
  correct; palette backdrop click closes the palette; cost warnings are styled.

## [0.3.0] - 2026-12-31

Ten provider endpoints, a theme engine with a full settings screen, themed
branding and a boot intro — plus a fix for the Windows ARM64 installer.

### Added

- **Ten provider endpoints.** Anthropic, OpenAI, Google Gemini (native API with
  tool calls and usage metadata), DeepSeek, OpenRouter, Grok (xAI), Ollama,
  llama.cpp and LM Studio, plus any **custom endpoint** with `base_url`,
  `api_style` (`openai`, `anthropic` or `google`) and an optional `api_key_env`.
  Every OpenAI-compatible gateway and local server shares one client; local
  endpoints need no API key. Base URLs that end in `/v1` are normalised
  ([ADR 0015](docs/adr/0015-providers-themes-and-boot.md)).
- **`truecode themes`** lists built-in and custom themes with their accent.
- **Theme engine** with twelve built-in themes (midnight, aurora, sunset,
  forest, ocean, candy, tokyo, nord, gruvbox, amber, matrix, mono) and optional
  overrides for accent, alternate, mint, warn, danger, text, muted, border,
  surface, on-accent, logo and background colours. Custom themes live in
  `.truecode/themes/<name>.toml` (project) or the user config `themes/` folder.
- **`/settings` screen** with four tabs — **Theme**, **Colors**, **Style**,
  **Boot** — and a live preview. Colours are edited as hex with a built-in
  editor; border style, ASCII glyphs, bold, italic and logo style can be cycled;
  boot animation, duration, skip-on-key and on/off are configurable. Changes
  apply immediately and are saved to the **user** config, never to the project.
  `/theme [name]` switches themes from the command line.
- **Boot intro** with a row-by-row logo reveal, letter-by-letter wordmark and
  tagline; any key skips it. Configurable via `[boot]` in the user config.
- **Themeable logo and app icon.** `assets/logo.svg` (white source),
  `assets/logo-gradient.svg`, `assets/icon.svg`, `assets/icon.png` and
  `assets/icon.ico`; `scripts/generate-icons.py` regenerates the raster icons.
- **Tests**: provider catalogue, secret lookup, theme resolution and custom
  themes, settings state and full-screen render snapshots of welcome, slash
  palette, approval, question, About, Settings, narrow layout and boot intro.
- **TUI**: theme name in the session card, `/settings` and `/theme` in slash
  suggestions and help.

### Changed

- The TUI palette is now dynamic: the whole interface — header, borders, logo
  art, preview, modals and boot intro — follows the active theme and style.
- The sidebar is 34 columns wide so long model ids no longer wrap; the header
  adapts to narrow widths; modals cover the screen behind them cleanly.
- Request shaping is per protocol: `max_completion_tokens` only for OpenAI,
  `max_tokens` for OpenAI-compatible gateways and Anthropic; Google uses its
  native `streamGenerateContent` SSE format.
- `truecode doctor`, `auth status`, `config`, `models` and the setup screen
  understand every provider, including keyless local servers and live
  `/v1/models` listings for local and custom endpoints.

### Fixed

- **Windows ARM64 installer under PowerShell 5.1**: GitHub serves
  `SHA256SUMS.txt` as `application/octet-stream`, so `Invoke-WebRequest` handed
  the script a `System.Byte[]` instead of text. Splitting that produced no
  filenames and the script refused with "SHA256SUMS.txt does not list
  truecode-windows-arm64.exe". The script now decodes the bytes as UTF-8,
  strips a BOM and splits on CRLF/LF. Added `TRUECODE_INSTALL_DIR` support and
  only edits `PATH` when installing to the default location.

## [0.2.0] - 2026-12-31

The first tagged release: an agent you can install in one line, update with one
command, and read about inside the program.

### Added

- **One-line installers** for Windows (`scripts/install.ps1`) and macOS/Linux
  (`scripts/install.sh`). Both download the release asset for the platform,
  verify it against `SHA256SUMS.txt` and stop on a mismatch.
- **Release pipeline** (`.github/workflows/release.yml`): every tag `v*` builds
  x64 and ARM64 binaries for Windows, Linux and macOS on GitHub Actions, attests
  build provenance and publishes the release with `SHA256SUMS.txt`.
- **Verified self-update.** `truecode update` checks the newest GitHub release;
  `truecode update --yes` downloads the platform binary, verifies its SHA-256
  against the published `SHA256SUMS.txt`, swaps it in and keeps the old binary
  as `.old`. A mismatch leaves the installed binary untouched.
- **`truecode about [--json]`** and an in-TUI **About screen** (`/about`) with
  four tabs: About true-code, Developer (prose), Licenses (full MIT text and
  every direct dependency) and Update.
- **New tools**: `todo` (visible session plan, shown in the TUI sidebar),
  `webfetch` (public URLs as readable text, confirmed per request, local and
  private addresses refused), `multi_edit` (several exact edits in one diff,
  atomic) and `skill` (load project skills on demand).
- **Project instructions**: `TRUECODE.md`, `AGENTS.md` and `CLAUDE.md` at the
  project root are restated to the model on every request (capped, labelled by
  source file).
- **Project skills**: `.truecode/skills/<name>/SKILL.md` with `name` and
  `description` front matter. Only descriptions sit in the tool schema; the body
  loads when the task matches.
- **`/compact`** in the TUI: the conversation is summarised and continues from
  the summary; the original messages stay in the session log
  (`EventKind::Compacted`).
- **Slash-command suggestions** while typing `/`, with `Tab` completion, and
  `/about` as a local command.
- **TUI redesign**: gradient brand header, session sidebar (model, mode, rules,
  spend, tokens, cache hit rate, context gauge), plan card, proof card, command
  palette, restyled approval, question and setup views, and the About screen.
- **Experimental hints**: `truecode` still ships `-v` logging, `doctor`,
  `verify`, `undo`, `constraints`, `hooks`, `mcp`, `init`, `learn`, `models`.
- **MCP client** (`tc-mcp`, on `rmcp` 3.x): servers in `.truecode/mcp.toml` are
  started over stdio and their tools offered as `mcp__<server>__<tool>`; every
  call is confirmed, whatever the server's read-only hint claims
  ([ADR 0011](docs/adr/0011-mcp-client.md)).
- **Project commands and shell hooks** ([ADR 0012](docs/adr/0012-commands-and-hooks.md)):
  Markdown files in `.truecode/commands/` become slash commands; `.truecode/hooks.toml`
  runs commands before/after a tool and at the end of a run. A pre-tool hook
  exiting `2` refuses the call and its stderr is given to the model.
- **OpenRouter** support with a live model list (`truecode models <filter>`), and
  native-TLS networking (Schannel on Windows, Security.framework on macOS,
  OpenSSL on Linux).
- **Repository management**: CodeQL scanning for Rust, dependency review on pull
  requests, Dependabot for Cargo and GitHub Actions, CODEOWNERS, issue templates,
  private vulnerability reporting and a Code of Conduct.
- `THIRD-PARTY-NOTICES.md` and the developer page on the project website.

### Changed

- **The binary is `truecode`** (the `true-code` name still works).
- **TLS backend switched from rustls to native TLS** so Windows builds need no C
  toolchain and use the OS trust store.
- **Agent API**: `AgentSetup` gained `instructions`; `AgentEvent` gained `Plan`;
  `EventKind` gained `Compacted`; `Effect` gained `Fetch`.
- README, install guide, changelog and architecture notes are current for this
  release.

### Fixed

- MCP servers launched with `npx` or `uvx` failed on Windows because
  `Command::new` does not apply `PATHEXT`; the lookup is now done the way the
  shell does it.
- Provider errors carry advice (401/403 → `truecode auth login`, 404 →
  `truecode models`, 402 → empty account, 429 → rate limit, 5xx → outage).
- A mistyped model was reported twice by `truecode doctor`; the API key is now
  looked up by provider and the hint names that provider's variable.
- Choosing a provider in first-run setup now writes both provider and a matching
  model, and gateway model ids resolve.

### Security

- Dependencies refreshed for RustSec advisories: `rmcp` 3.17, `serde_json`
  1.0.158 and `url` 2.5.9.
- A leading UTF-8 byte order mark in a provider event stream is stripped before
  parsing (`without_bom`), avoiding a panic in `eventsource-stream` 0.2.3 that
  has no patched release yet (RUSTSEC-2026-0733, recorded in `.cargo/audit.toml`).
- `unsafe` is forbidden across the workspace; `cargo clippy -D warnings` and the
  RustSec advisory check run in CI on every push.
- API keys come from the environment or the OS keyring, never from a config file.
- Web fetch refuses local, private and link-local addresses (including the cloud
  metadata range) and URLs with embedded credentials.
- Project instruction and skill files are capped in size and never executed.

[Unreleased]: https://github.com/philppplik/true-code/compare/v0.8.0...HEAD
[0.8.0]: https://github.com/philppplik/true-code/releases/tag/v0.8.0
[0.7.0]: https://github.com/philppplik/true-code/releases/tag/v0.7.0
[0.6.0]: https://github.com/philppplik/true-code/releases/tag/v0.6.0
[0.5.0]: https://github.com/philppplik/true-code/releases/tag/v0.5.0
[0.4.0]: https://github.com/philppplik/true-code/releases/tag/v0.4.0
[0.3.0]: https://github.com/philppplik/true-code/releases/tag/v0.3.0
[0.2.0]: https://github.com/philppplik/true-code/releases/tag/v0.2.0
