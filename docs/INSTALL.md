# Installing true-code

The command is **`truecode`**. `true-code` works too — both names are installed,
because the project is called true-code and typing the hyphen is the mistake
everyone makes once.

---

## 1. One-line install

**Windows** (PowerShell 5.1 or 7) — installs to `%LOCALAPPDATA%\Programs\true-code`
and adds that folder to your user `PATH`:

```powershell
irm https://raw.githubusercontent.com/philppplik/true-code/main/scripts/install.ps1 | iex
```

**macOS / Linux** — installs `truecode` and a `true-code` link to `~/.local/bin`:

```bash
curl -fsSL https://raw.githubusercontent.com/philppplik/true-code/main/scripts/install.sh | sh
```

Both scripts download the release binary for your platform, verify its SHA-256
against the release's `SHA256SUMS.txt` and stop if it does not match. Neither
needs administrator rights. Open a **new terminal** afterwards:

```bash
truecode --version
```

Prebuilt binaries exist for Windows x64/ARM64, Linux x64/ARM64 and macOS
arm64/x64. On another platform, build from source.

<details>
<summary>Install from source (Rust 1.88 or newer)</summary>

```bash
cargo install --git https://github.com/philppplik/true-code --locked
```

or from a checkout:

```bash
git clone https://github.com/philppplik/true-code
cd true-code
cargo install --path crates/tc-cli --locked
```

`cargo install` puts `truecode` in `~/.cargo/bin`. No API key is needed to
build; nothing in the test suite touches the network.

</details>

## 2. Choose a provider and add a key

**The easy way** — just start it:

```bash
truecode
```

On a first run with no key, true-code asks which provider to use and lets you
paste a key. It is stored in your **operating system's keyring** — Credential
Manager on Windows, Keychain on macOS, the kernel session keyring on Linux. Never
in a file true-code wrote, so a config you commit can never leak a credential.

> **On Linux the key does not survive a reboot.** It lives in the kernel session
> keyring, which is the only option that does not require `libdbus-1-dev` to be
> installed before true-code will even build. Use the environment variable below
> if you want it to stick.

**Or from the command line:**

```bash
truecode auth login anthropic     # or: openai, google, deepseek, openrouter, grok
truecode auth status              # which providers have a key
truecode auth logout openai       # remove one
```

The key is read without echo, so it does not land in your shell history.

| Provider | Key from | Default endpoint |
|---|---|---|
| **Anthropic** | [console.anthropic.com](https://console.anthropic.com/settings/keys) | `https://api.anthropic.com` |
| **OpenAI** | [platform.openai.com](https://platform.openai.com/api-keys) | `https://api.openai.com` |
| **Google Gemini** | [aistudio.google.com/apikey](https://aistudio.google.com/apikey) | `https://generativelanguage.googleapis.com` |
| **DeepSeek** | [platform.deepseek.com/api_keys](https://platform.deepseek.com/api_keys) | `https://api.deepseek.com` |
| **OpenRouter** | [openrouter.ai/keys](https://openrouter.ai/keys) | `https://openrouter.ai/api` |
| **Grok (xAI)** | [console.x.ai](https://console.x.ai) | `https://api.x.ai` |
| **Ollama** | none | `http://localhost:11434` |
| **llama.cpp** | none | `http://localhost:8080` |
| **LM Studio** | none | `http://localhost:1234` |
| **Custom** | optional (`api_key_env`) | your `base_url` |

Ollama, llama.cpp and LM Studio run locally and need no key — start the server,
set the provider and model, and go. `truecode models <filter>` asks local and
custom endpoints for their live model list.

Any OpenAI-, Anthropic- or Google-compatible endpoint works as a custom
provider:

```toml
# .truecode/config.toml or your user config (see Themes below)
provider = "custom"
model = "my-model"
base_url = "https://gateway.example.com/v1"   # `/v1` is optional
api_style = "openai"                          # openai | anthropic | google
api_key_env = "MY_GATEWAY_KEY"                # optional; omit for keyless servers
```

OpenRouter is worth knowing about if you do not want an account per vendor. Any
model it proxies works, whether or not this build has heard of it:

```bash
truecode models llama                  # search the live list, with real prices
truecode --model inclusionai/ling-3.0-flash-vl:free
```

For a model true-code has no price for, the cost display reports **no cost rather
than a guessed one**.

### Environment variables still work

`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `DEEPSEEK_API_KEY`,
`OPENROUTER_API_KEY`, `XAI_API_KEY` and `CUSTOM_API_KEY` are read first and
**always win** over the keyring, so CI stays predictable.

```powershell
$env:ANTHROPIC_API_KEY = "sk-ant-..."          # this terminal only
[Environment]::SetEnvironmentVariable("ANTHROPIC_API_KEY", "sk-ant-...", "User")
```

```bash
export ANTHROPIC_API_KEY="sk-ant-..."          # add to ~/.zshrc to keep it
```

## 3. Check the setup

```bash
truecode doctor
```

It checks the provider, the model, the API key, the project rules, project
notes, skills, permission rules, local language servers and whether the session
directory is writable, and names what is missing. Run it first whenever something
behaves oddly.

## 4. Use it

```bash
truecode                                  # a session, read-only
truecode --permission-mode write          # can edit files, asks before each change
truecode --permission-mode full           # can also run commands
truecode --learn                          # ask me one question after each change
truecode -p "what does src/lib.rs do?"    # one question, answer on stdout
```

Run it **from inside the project you want to work on**. true-code only ever
touches the directory it was started in, and `truecode -C <dir>` points it
somewhere else.

| Command | What it does |
|---|---|
| `truecode doctor` | Check the setup |
| `truecode undo` | Revert the last change true-code made |
| `truecode verify` | Run this project's build, tests and lint |
| `truecode about [--json]` | Product, developer, licences and update information |
| `truecode update [--yes]` | Check for a newer release, or install it |
| `truecode auth status` | Which providers have a key |
| `truecode learn` | What you have been asked about, and how it went |
| `truecode init` | Write a starter rule file for this project |
| `truecode models <filter>` | Find a model id — live list for OpenRouter, local and custom endpoints |
| `truecode themes` | List built-in and custom themes |
| `truecode constraints` | Show the project rules in force |
| `truecode mcp` | Check the MCP servers and list the tools they offer |
| `truecode hooks` | Show the shell hooks this project runs |
| `truecode -v <anything>` | Log what it is doing to stderr |
| `truecode config` | Resolved configuration and where each part came from |
| `truecode sessions` | List saved sessions for this project |
| `truecode -c` | Continue the newest session (`--session <id>` resumes, `--fork <id>` forks) |
| `truecode agents` | List available subagents and their tools |
| `truecode permissions [ACTION RESOURCE]` | Show built-in default-deny rules and project rules, or test one pair |
| `truecode pilot [--mode guide\|assist\|drive\|dry-run] [--json] <utterance...>` | TrueCode Pilot fast-path: compile a clear command locally, show mode, safety decision and receipts (`pilot repl` for a loop) |
| `truecode lsp [FILE]` | List local language servers, or get diagnostics for one file |
| `truecode context` | Repository map and what the latest session put into context |
| `truecode report [ID] [--format md\|html\|json] [--out FILE]` | Proof report from the session log |
| `truecode review [BASE]` | Read-only review of the current diff (or `BASE...HEAD`) |
| `truecode fix [--yes] [INSTRUCTION]` | Run checks, feed failures to the agent and retry (bounded) |

Inside a session: `Enter` sends · `Esc` aborts · `/` lists commands · `Tab`
completes · `PgUp`/`PgDn` scroll · `Ctrl+T` cycles transcript detail · `Ctrl+C`
quits. Commands: `/undo`, `/compact`, `/handoff`, `/model`, `/chats`, `/spent`,
`/limit`, `/effort`, `/settings`, `/agents`, `/context`, `/permissions`, `/lsp`,
`/fix`, `/review`, `/report`, `/about`, `/help` plus your own commands.

For the CLI and TUI the system prompt requests plain-text output: short lines
around 72–80 columns, short paragraphs and bullets, no wide tables or ASCII
art, and fenced code blocks with a language. The TUI transcript wraps with a
right gutter before the frame so text does not touch the border.

### Wave 1 project files and settings

Everything new is local text and settings; nothing is downloaded.

- **Built-in default-deny permissions.** Before any rule file is read,
  critical actions are denied: secrets/credentials (`.env`, SSH/private keys,
  credential stores), edits to `.git/`, `.github/workflows/` and `.truecode/`
  policy files, and destructive shell/git commands (privilege escalation,
  recursive system/home deletes, disk wipes, shutdown/reboot, `curl | sh`,
  force-push, hard reset). `truecode permissions` and `/permissions` list the
  defaults and label them.
- **`.truecode/permissions.toml`** — ordered `[[rules]]` with `action` (`read`,
  `edit`, `shell`, `fetch`, `subagent`), `resource` (glob) and `effect` (`allow`,
  `ask`, `deny`). Last match wins; unmatched actions default to `ask`. `deny`
  cannot be overridden by `--yes` or a session approval. Test with
  `truecode permissions edit docs/x.md` or `/permissions edit docs/x.md`.
- **`.truecode/agents/<name>.md`** — custom read-only subagent with frontmatter
  `description:` and optional `tools:` (only `read_file`, `list_dir`, `glob`,
  `grep`, `todo`, `repo_map`, `lsp_diagnostics`). Built in: `explore`,
  `reviewer`. The model calls them through the `subagent` tool.
- **`.truecode/lsp.toml`** — optional `[[server]]` entries (`name`, `command`,
  `args`, `extensions`, optional `language_id`). Without this file, installed
  servers on `PATH` are detected: `rust-analyzer`, `gopls`,
  `pyright-langserver`, `typescript-language-server`, `clangd`.
- **Repository map** — cached at `.truecode/cache/repo-map.json`; source paths
  and top-level symbols are added to the system prompt once and queryable with
  the `repo_map` tool.

Config settings in `.truecode/config.toml` or the user config:

```toml
[models]
explore = "anthropic/claude-haiku-4-5"   # subagents
compact = "anthropic/claude-haiku-4-5"   # compaction
decision = "anthropic/claude-sonnet-4-5" # review and repair escalation
# edit = "..."                            # overrides the main model for normal turns

[context]
repo_map = true
max_files = 200

[lsp]
enabled = true
timeout_ms = 6000

[security]
redact_secrets = true

[repair]
attempts = 3
```

`redact_secrets` removes recognised credentials from session logs, tool output,
review diffs and proof reports. Proof reports are written by
`truecode report [ID] --format md|html|json [--out FILE]`; in the TUI,
`/report [md|html|json]` writes `.truecode/reports/<session>.<ext>`.

### The About screen

`/about` opens a full-screen view with four tabs (`←` `→` or `1`–`4` to switch,
`↑` `↓` to scroll, `Esc` to close):

- **About** — what true-code is, and its facts at a glance.
- **Developer** — Philipp Paulik, in prose.
- **Licenses** — the full MIT text and every direct dependency with its licence.
- **Update** — the installed version, this platform, and the two update commands.

`truecode about --json` returns the same facts for scripts, including the full
licence text and the crate list.

### Themes, settings and the boot intro

`/settings` opens a full-screen editor with eleven tabs (`←`/`→` or number
keys to switch, `Esc` closes):

- **Theme** — twelve built-in themes (midnight, aurora, sunset, forest, ocean,
  candy, tokyo, nord, gruvbox, amber, matrix, mono) plus custom themes. `R`
  resets the colour overrides.
- **Colors** — accent, accent_alt, mint, warn, danger, text, muted, border,
  surface, on_accent, logo and background. `Enter` opens the hex editor for the
  selected colour; `default` as background keeps the terminal's own.
- **Style** — border style (rounded, plain, double, thick), glyphs (unicode or
  ASCII), bold, italic, logo style (gradient, solid, minimal) and true-code
  heading font presets (`brand`, `mono`, `block` ASCII, `wide`, `underlined`, `clean`).
- **Boot** — the start-up intro: on/off, animation (logo, wordmark, none),
  duration in milliseconds and skip-on-key.
- **Chat** — transcript detail (compact, normal, expanded), loader style
  (ascii, braille, pulse), timestamps and tool arguments.
- **Spend** — session, daily and monthly spend limits in USD, `0` = unlimited,
  with totals and a 14-day sparkline.
- **Models** — per-role model routing for explore, edit, compact and decision;
  an empty value keeps the main model.
- **Context** — repository map on/off and maximum files (`1`–`5000`).
- **LSP** — diagnostics on/off and per-request timeout (`100`–`60000` ms).
- **Security** — secret redaction on/off for logs, tool output, diffs and reports.
- **Repair** — maximum attempts for one `/fix` run (`1`–`20`).

Every change applies live and is saved to your **user** config
(`~/.config/true-code/config.toml` on Unix,
`%APPDATA%\true-code\config\config.toml` on Windows) — never to the repository.
`truecode themes` lists what is available. Models, Context, LSP, Security and
Repair apply to the running agent session immediately and also persist in the
user config for the next start.

Custom themes are TOML files in `.truecode/themes/<name>.toml` (project) or the
user config `themes/` folder. `name` names the built-in theme the file starts
from; every other field overrides the palette or style:

```toml
# .truecode/themes/neon-night.toml
name = "midnight"
description = "Midnight with a hot pink accent"
accent = "#ff4fd8"
accent_alt = "#7c5cff"
logo = "#ff4fd8"
border_style = "double"
```

The logo is a white SVG (`assets/logo.svg`); the TUI paints it with the theme's
gradient. `assets/logo-gradient.svg` is the pre-coloured version used on the
website, and `assets/icon.svg` / `icon.png` / `icon.ico` are the app icon.

## Your own commands and notes

**Project instructions.** Put a `TRUECODE.md`, `AGENTS.md` or `CLAUDE.md` at the
project root. Its text is restated to the model on every request (up to 16 kB per
file, 32 kB in total). `truecode config` shows which files were found.

**Slash commands.** A Markdown file in `.truecode/commands/` becomes a slash
command. The file name is the command name; the body is the prompt.

```markdown
---
description: Review the staged diff
argument-hint: [focus area]
---
Run `git diff --staged`, then review it for $ARGUMENTS.
Say what you actually checked and what you did not.
```

`$ARGUMENTS` is everything typed after the name; `$1`…`$9` are the individual
words. A body with no placeholder gets the arguments appended on its own line.
Commands are text substitution and nothing more: no shell execution, no file
inclusion.

**Skills.** `.truecode/skills/<name>/SKILL.md`, with `name` and `description`
front matter and the instructions in the body:

```markdown
---
name: release
description: How to cut a release in this repository
---
Run `cargo test --workspace`, update CHANGELOG.md, tag vX.Y.Z ...
```

Only the name and description sit in the `skill` tool's schema; the model calls
the tool to load the body when the task matches. Skills are plain text — no
scripts, no includes.

## Hooks

Shell commands run around tool calls, in `.truecode/hooks.toml`:

```toml
[[hook]]
event = "pre-tool"              # pre-tool | post-tool | stop
matches = "write_file|patch"    # regex on the tool name; omit for every tool
command = "test -z \"$(git status --porcelain)\" || exit 2"

[[hook]]
event = "post-tool"
matches = "write_file|patch"
command = "cargo fmt"

[[hook]]
event = "stop"                  # once, when the run ends
command = "cargo test -q"
```

```bash
truecode hooks
```

**A pre-tool hook can refuse.** Exit **2** blocks the tool call and the hook's
stderr becomes the reason the model is told. **Any other non-zero exit is
reported but does not block**, because a lint command that is not installed
should not make the agent unusable.

Post-tool hooks run only after a tool succeeded, and their output goes to the
model. Stop hooks run before the proof panel, so a hook that runs the tests
becomes part of the evidence. Each hook is given 60 seconds, then killed.

> **Hooks are not a security boundary.** They run shell commands with your full
> privileges, from a file in the repository. Use `truecode hooks` to see what a
> project would run before you start a session in it.

## Using true-code in CI

The headless flag takes a prompt and prints the answer on stdout:

```bash
truecode -p "summarise what changed in this PR" > review.md
```

Check the setup first — both commands exit non-zero when something is wrong:

```yaml
- run: truecode doctor
- run: truecode mcp          # only if the project configures servers
- run: truecode -p "review the staged diff" > review.md
  env:
    ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
```

In CI use the environment variable, not the keyring. `-p` **refuses every change
by default**, because there is nobody to ask; `--yes` approves them.

## Adding tools with MCP

true-code can use tools from any [MCP](https://modelcontextprotocol.io) server.
List the servers in `.truecode/mcp.toml`, one table each:

```toml
[servers.files]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "."]

[servers.db]
command = "uvx"
args = ["mcp-server-postgres"]
env = { DATABASE_URL = "postgres://localhost/dev" }

[servers.later]
command = "whatever"
enabled = false          # configured, not started
```

```bash
truecode mcp
```

Their tools appear to the model as `mcp__<server>__<tool>`, named after *your*
name for the server. **Every MCP tool call is shown for approval before it
runs**, including ones the server says are read-only — the protocol's
`readOnlyHint` is a hint from the server about its own code.

Environment values in `env` are literal — there is no `${VAR}` expansion, on
purpose. Export a secret in your shell before starting true-code.

## Labs features

Experimental features live behind explicit opt-in in `.truecode/settings.json`
or `config.toml` (`[labs] enabled = [...]`). A fresh install has none active.

```bash
truecode labs
truecode labs enable <id>          # or: truecode labs enable all
truecode labs run <id> [args]
truecode labs manifest json
```

All 50 ideas from `docs/LABS-IDEAS.md` are implemented as opt-in Labs features,
together with Blood (51 features). See [LABS.md](LABS.md) for the safety model
and the full feature guide. Every feature still goes through approvals, deny
rules, workspace boundaries and secret redaction.

## TrueCode Pilot

The first Pilot slice is a deterministic, local foundation: `truecode pilot
"scroll down"` compiles clear English/German commands without a model and shows
the mode (Guide, Assist, Drive or Dry-run), safety decision and action receipts;
`truecode pilot repl` runs an interactive loop. The desktop app has a
whiteboard/overlay preview with ink primitives, mode ring, push-to-talk orb and
privacy indicators. Screen capture, input injection, speech and global hotkeys
are not implemented yet. See [PILOT.md](PILOT.md) and [BACKLOG.md](BACKLOG.md).

Important wave-2 examples:

- **MCP capability firewall:** `.truecode/mcp-firewall.toml` with per-server
  `allow`, optional `deny`, `effects`, argument limits and `pinned_identity`.
  Server identity hashes command, args and env names (never secret values).
  Unknown servers/tools are denied. `truecode labs run mcp-firewall check ...`.
- **Sandboxed shell profiles:** `.truecode/shell-profiles.toml` and the shell
  tool's optional `profile` input; deny-by-default allowlists and OS sandbox
  wrapping (refuses if required sandbox is unavailable).
- **Encrypted vault:** `TRUECODE_VAULT_PASSPHRASE=... truecode labs run
  artifact-vault encrypt report.md report.tcvault` (ChaCha20-Poly1305 + Argon2id).
- **Plugin trust:** `labs run plugin-trust keygen|sign|verify|trust|report`;
  install warns about unsigned or unknown-key plugins when enabled.
- **Replay, checkpoints, memory:** `labs run agent-replay record|show <session>`,
  `labs run context-checkpoints show|build`, `labs run episodic-memory [query|clear|record]`.
- **Worktrees, watch, recipes:** `labs run worktree-task start|list|finish <slug>`,
  `labs run watch-budget run <max-runs> <command...>`,
  `.truecode/recipes/<name>.toml` with `labs run task-recipes list|show|validate|run <name>`.
- **TUI workflow tools:** enable the matching Lab and use `/diff-review`,
  `/worktrees`, `/timeline`, `/focus`, `/accessible`, `/errors`, `/budget` or
  `Ctrl+P` for the fuzzy workflow palette.

## Router, memory and code index

The CLI also ships three deterministic helpers that need no model:

```bash
truecode route "fix the failing test"     # route, reason code and tool gate (--json, --corpus)
truecode memory add "Use cargo fmt"        # governed memory: list, add, forget, decay, export, prompt
truecode index src/lib.rs                  # symbols, call graph, tests and git owners (--json, --rebuild)
```

`route` explains why a prompt is a fast-path action, direct conversation or a
project turn with tools. `memory` stores redacted, scoped entries with
importance and decay; `memory prompt` shows exactly what goes into the system
prompt. In the TUI use `/memory`. `index` builds a local code-intelligence
index (`.truecode/cache/code-index.json`) that feeds the system prompt,
`verify --changed` (related tests) and `review` (symbols, callers, tests,
owners). Missing git simply leaves the ownership section empty.

## Fix rulebook

`truecode fix` tries safe deterministic fixers before any model call:
formatting diffs (`cargo fmt --all`, `gofmt -w .`, `ruff format .`), clippy
suggestions (`cargo clippy --fix`), compiler suggestions (`cargo fix`) and ruff
fixable findings (`ruff check --fix .`). The checks are re-run afterwards; only
remaining failures go to the bounded model repair loop. Test failures and
lints without automatic fixes always go to the model. `truecode fix --dry-run`
prints the plan and changes nothing; headless fixes that change files still
need `--yes`.

## Local hub and MCP server

```bash
truecode hub --port 8765 --token "$TRUECODE_HUB_TOKEN"   # OpenAI-compatible loopback endpoint
truecode -C /path/to/project mcp-server                  # read-only MCP server over stdio
```

`hub` serves `GET /health`, `GET /v1/models` and `POST /v1/chat/completions`
(streaming supported) on `127.0.0.1` only, routing `model` values to the
configured provider or a `provider/model` id. It exposes no shell, file or MCP
tools. `mcp-server` gives editors the read-only tools `read_file`, `list_dir`,
`glob`, `grep`, `repo_map` and `lsp_diagnostics` over newline-delimited
JSON-RPC, within the workspace boundary, permission policy, secret redaction
and injection guard. See [CLI.md](CLI.md) for the full command reference,
editor config and endpoint examples.

## Desktop app

The desktop app is a Tauri 2 window over the same engine. It needs the same
config files: user config, project `.truecode/config.toml`, rules, themes,
skills and commands all work as in the CLI.

**Download:** every tagged release publishes the desktop apps under stable
names: `truecode-desktop-windows-x64-setup.exe` and
`truecode-desktop-windows-x64.exe` (Windows), `truecode-desktop-macos-arm64.dmg`
and `truecode-desktop-macos-x64.dmg` (macOS), `truecode-desktop-linux-x64.AppImage`
and `truecode-desktop-linux-x64.deb` (Linux). All files are listed in
`SHA256SUMS.txt`.

On Windows the window has a custom title bar (minimize, maximize/restore,
close) drawn by the app itself, because the native frame is disabled through
`desktop/src-tauri/tauri.windows.conf.json`.

**Requirements:** Rust 1.88 or newer; on Windows WebView2 (installed by the
installer, or already present on Windows 10/11); on Linux WebKitGTK 4.1
(`libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `librsvg2-dev`, `libayatana-appindicator3-dev`
on Debian/Ubuntu); on macOS 10.15 or newer.

```bash
# run from source
cd desktop/src-tauri
cargo run

# build bundles with the Tauri CLI 2.x
cargo install tauri-cli --version "^2"
cd desktop/src-tauri
cargo tauri build
```

Bundles are written to `desktop/src-tauri/target/release/bundle/` (`.msi`/`.exe`
on Windows, `.dmg`/`.app` on macOS, `.deb`/`.rpm`/`.AppImage` on Linux). The
Windows GNU toolchain builds need the external manifest written by
`desktop/src-tauri/build.rs`; the release toolchain is MSVC.

**What the app does:**

- **Chat** with streamed answers, tool cards, plan and proof panels, context and
  budget meters. Approvals show the diff, command or URL; `Y` approves once,
  `A` allows the tool for the session, `N` denies, `Esc` aborts. Enter never
  approves. `Esc` also stops a running turn.
- **Slash commands** in the composer (`/help`, `/compact`, `/model`, `/chats`,
  `/spent`, `/limit`, `/effort`, `/undo`, `/handoff`, `/settings`, `/about`,
  and project commands) with a completion palette; `Ctrl/Cmd+K` opens the
  command palette. The TUI has the full set, including `/memory`; see
  [CLI.md](CLI.md) for every CLI command and what is still desktop-side backlog.
- **Providers & Models** with keyring storage, key removal, custom endpoints
  (`openai`, `anthropic`, `google` styles) and live model lists. Choosing a
  model keeps it for this session unless **Save to project** is ticked;
  **Save to project config** writes provider and model to the project file.
- **Sessions** lists every log with a timeline and **Undo newest change** per
  session. Undo needs the usual caution — verify after reverting.
- **Rules, Skills & Commands, Hooks, MCP** include editors for the project files,
  a starter `constraints.toml` and an MCP connection test.
- **Settings** has the same Theme, Colors, Style and Boot tabs as the TUI (saved
  to the user config) plus **Session & project** for budget, system prompt,
  base URL overrides, resolved configuration and the raw project config.
- **Boot intro** follows `[boot]` in the user config; any key or click skips it
  when skipping is on.

**Switching projects:** click the project card in the sidebar. The native
folder picker chooses a directory; the app works only inside that folder and
remembers recent projects locally. A running session is stopped when switching.

**Pilot overlay preview:** open `desktop/ui/pilot-overlay.html` from the Pilot
button (or directly in a browser) to try the ink canvas, mode ring and stop
controls. It is a click-through-friendly preview with no OS hooks or network.

**Where data lives:** the same as the CLI. Sessions and undo backups are in
`<project>/.truecode/sessions/`; project rules and config in `<project>/.truecode/`;
user theme and boot settings in the user config file shown under Settings →
Session & project; API keys in the OS keyring or the provider's environment
variable.

**Troubleshooting:** if the window cannot reach the backend, run
`truecode doctor` in a terminal and check the project config. On Linux, a blank
window usually means WebKitGTK 4.1 is missing. If `cargo test` in
`desktop/src-tauri` fails to start on Windows with GNU tools (`0xc0000139`),
run the tests with `--release`.

## Updating

```bash
truecode update          # check for a newer release (downloads nothing)
truecode update --yes    # download, verify SHA-256 and install
```

`truecode update --yes` downloads the binary for your platform, verifies its
SHA-256 against the release's `SHA256SUMS.txt`, writes the verified file beside
the running binary, moves the old binary to `truecode.exe.old` (`.old` on Unix)
and puts the new one in place. If the final swap fails, the old binary is put
back. A checksum mismatch deletes the download and leaves your installed binary
untouched. Restart `truecode` afterwards.

If you installed from source, update with `git pull` and
`cargo install --path crates/tc-cli --locked --force`.

You can also re-run the one-line install script; it installs the newest release
over the old one.

## Uninstalling

**Windows:**

```powershell
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\Programs\true-code"
# optional: remove the folder from your user PATH in the Environment Variables dialog
```

**macOS / Linux:**

```bash
rm -f ~/.local/bin/truecode ~/.local/bin/true-code
```

If you installed with `cargo`: `cargo uninstall tc-cli`.

Project state lives in `.truecode/` inside each project — session logs, undo
backups, rules, skills and commands. Deleting that directory removes the history
and makes `truecode undo` unable to revert anything.

---

## When something goes wrong

**`truecode: command not found`** — open a new terminal; the installer updated
your `PATH` but the current shell predates it. On Windows check that
`%LOCALAPPDATA%\Programs\true-code` is in your user `PATH`; on Unix add
`~/.local/bin` to it.

**The install script stopped with "Checksum mismatch"** — the download was
corrupt or incomplete. Nothing was installed. Run the script again.

**`no API key for …`** — run `truecode auth login <provider>`, or set the
environment variable in the shell you are actually running `truecode` from.

**A new key seems to have no effect** — an environment variable beats the keyring.
`truecode auth status` shows which one is being used.

**`the system keyring is unavailable`** — usual on a headless Linux box. Use the
environment variable instead.

**An HTTP error from the provider** — true-code says what the status means and
what to do: 401 points at `truecode auth login`, 404 at `truecode models`, 402
says the account is out of credit, 5xx says it is not your setup.

**`webfetch` refused a URL** — only public `http(s)` addresses are fetched;
localhost, private ranges, the cloud metadata range and URLs with passwords are
refused. The model can still read the page if you paste the text yourself.

**The terminal looks broken after a crash** — it should not; the alternate screen
is restored from a panic hook. If it ever does, `reset` on Unix or closing the
window on Windows fixes it, and please
[open an issue](https://github.com/philppplik/true-code/issues).

**Am I out of date?** — `truecode update` compares against the newest GitHub
release. `truecode update --yes` installs it after verifying the checksum.

**A build error after updating from source** — `cargo clean` and build again. If
it persists it is a real bug; an issue with the output is useful.
