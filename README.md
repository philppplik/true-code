<div align="center">

<img src="assets/truecode-header.png" alt="true-code — logo and wordmark" width="100%" />

**An agentic coding harness that shows you what it did — and what it cost.**

[![CI](https://github.com/philppplik/true-code/actions/workflows/ci.yml/badge.svg)](https://github.com/philppplik/true-code/actions/workflows/ci.yml)
[![CodeQL](https://github.com/philppplik/true-code/actions/workflows/codeql.yml/badge.svg)](https://github.com/philppplik/true-code/actions/workflows/codeql.yml)
[![Release](https://img.shields.io/github/v/release/philppplik/true-code?sort=semver&color=38bdf8)](https://github.com/philppplik/true-code/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-34d399.svg)](LICENSE)
![Platforms](https://img.shields.io/badge/Windows%20·%20macOS%20·%20Linux-x64%20%7C%20ARM64-a78bfa)
![Rust](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)

[Website](https://tc.philipp-paulik.de) · [Install](#-install) · [Tools](#-tools) · [Use](#-use) · [Desktop app](#desktop-app) · [Design system](design/index.html) · [Update](#-updating) · [Developer](#-about-the-developer) · [Docs](#-documentation)

</div>

---

## Why this exists

Coding agents that write code are a solved problem. Three things are not, and the
incentives of the big vendors point away from all three:

| Gap | What the research says | What true-code does |
|---|---|---|
| **Cost is a black box** | Analysts report that no vendor has strong cost-optimisation features — and vendors earn on token volume | Live cost per turn, hard budget caps, cache-hit visibility |
| **Nobody understands the generated code** | Developers report eroding codebase comprehension from heavy AI use | A LEARN mode that explains before it applies, and checks understanding |
| **Agents claim success instead of proving it** | A large share of agent sessions end in inaccurate self-reporting | Evidence blocks: no turn is "done" without machine-checkable proof |

An independent, open-source harness has no conflict of interest on cost. That
advantage is structural and cannot be competed away.

Full analysis: [`docs/RESEARCH-Gaps-2026-09.md`](docs/RESEARCH-Gaps-2026-09.md) ·
Roadmap: [`docs/PLAN-v0.1.md`](docs/PLAN-v0.1.md)

## Status

**v0.8.0 — a coding agent you can trust with your repository, in a terminal
UI, the CLI and a native desktop app.** The desktop direction is **TrueCode
Pilot** (see [docs/PILOT.md](docs/PILOT.md) and [docs/BACKLOG.md](docs/BACKLOG.md)).
New in this release: the conservative intent router with visible reason codes,
governed memory (`/memory`), a deterministic error-to-fix rulebook in
`truecode fix`, a deterministic code-intelligence index, a local
OpenAI-compatible hub and a read-only MCP server for editors. The 0.7.0 safety
work stays in place: shared effect firewall, proof/check planner, flight
recorder, secret shield and prompt-injection guard. All 50 Labs ideas from
`docs/LABS-IDEAS.md` plus Blood stay opt-in (51 features). The complete command
reference is [docs/CLI.md](docs/CLI.md). What works today:

- **Agent loop with tools.** The agent reads your actual code before answering:
  `read_file`, `list_dir`, `glob`, `grep`, `todo`, `webfetch` — and in write mode
  `write_file`, `patch` and `multi_edit` (several exact edits, one diff, one
  confirmation), in full mode `shell`. You see every call as it happens.
- **Nothing changes without you seeing the diff.** Every write is previewed and
  confirmed before it is applied; every command and every URL fetch is shown
  before it runs ([ADR 0006](docs/adr/0006-confirm-before-changing.md)).
- **Three permission modes**, defaulting to the safe one. A tool the mode does
  not allow is never offered to the model at all.
- **Guard rails that stop with a reason** — turn limit, session budget, and loop
  detection for an agent repeating itself. No silent stops.
- **Live token and cost accounting**, with a budget that actually halts the run.
- **It can teach you what it just did.** `--learn` ends a change with one
  question about it, and an explanation you keep
  ([ADR 0010](docs/adr/0010-comprehension-check.md)).
- **Evidence instead of "done".** Every run ends with what the harness *observed*:
  files changed, commands run, exit codes. Changed code that nothing checked is
  reported as **UNVERIFIED**, in red
  ([ADR 0009](docs/adr/0009-proof-panel.md)).
- **Project rules that are actually checked.** Write them once in
  `.truecode/constraints.toml`; they are restated on every request *and* verified
  against the change before it is applied
  ([ADR 0008](docs/adr/0008-constraint-ledger.md)).
- **Project instructions, skills and commands.** `TRUECODE.md`, `AGENTS.md` or
  `CLAUDE.md` at the project root are restated to the model on every request.
  `.truecode/skills/<name>/SKILL.md` holds longer instructions that the `skill`
  tool loads only when the task matches. `.truecode/commands/<name>.md` becomes
  a slash command.
- **MCP client.** Tools from any [Model Context Protocol](https://modelcontextprotocol.io)
  server, namespaced `mcp__<server>__<tool>`, each call confirmed before it runs
  ([ADR 0011](docs/adr/0011-mcp-client.md)).
- **Hooks.** Shell commands before a tool, after a tool, or at the end of a run;
  a pre-tool hook exiting `2` refuses the call and tells the model why
  ([ADR 0012](docs/adr/0012-commands-and-hooks.md)).
- **`/compact`.** A long conversation becomes a dense summary and continues from
  it; the original messages stay in the session log.
- **Undo.** `/undo` in the TUI, or `truecode undo` from the shell — which works
  long after the session ended, because it reads the session log
  ([ADR 0007](docs/adr/0007-undo-from-the-event-log.md)).
- **Append-only session log** in `.truecode/sessions/`, recording what ran, what
  you allowed, and what can still be taken back.
- **Ten provider endpoints, one harness.** Anthropic, OpenAI, Google Gemini
  (native API), DeepSeek, OpenRouter, Grok (xAI), Ollama, llama.cpp, LM Studio
  and any custom OpenAI-, Anthropic- or Google-compatible endpoint. Local servers
  need no key; tool calls and prompt-cache accounting work on every one
  ([ADR 0015](docs/adr/0015-providers-themes-and-boot.md)).
- **Themes and deep customisation.** Thirteen built-in themes (including the
  `brand` Mesh palette) and a `/settings` screen with eleven tabs — Theme, Colors,
  Style, Boot, Chat, Spend, Models, Context, LSP, Security, Repair — that
  applies live within the session: accent, alternate, mint, warn,
  danger, text, muted, border, surface, on-accent, background and logo colours,
  border style, ASCII glyphs, bold, italic, logo style, the true-code wordmark
  heading font (brand, mono, block, wide, underlined, clean), boot timing,
  transcript detail, loader style,
  timestamps, tool arguments, and session, daily and monthly spend limits.
  Custom themes load from `.truecode/themes/<name>.toml` or the user config;
  settings are saved to your user config, never the repository. Models, context,
  LSP, security and repair settings are pushed into the running agent session
  immediately; a restart is not needed.
- **A TUI with a session sidebar** — model, mode, spend, cache hit rate, context
  gauge, active theme, the model's plan and the proof verdict at a glance,
  slash-command suggestions, and an About screen with the licences.
- **A boot intro, themed logo and app icon.** A short reveal of the pixel logo
  and wordmark on start (any key skips; can be changed or disabled in
  `/settings` → Boot). `assets/` holds the white SVG logo, a gradient variant and
  the app icon; `scripts/generate-icons.py` regenerates the icons.
- **Deterministic router, memory, code index and fix rulebook.**
  `truecode route` shows the route and reason code (`--corpus` runs the
  regression corpus). `truecode memory` and TUI `/memory` give scoped,
  redacted memory with importance, decay, forget, export and a prompt preview.
  `truecode index` builds a local symbols/call-graph/tests/owners index that
  feeds the prompt, `verify --changed` and `review`. `truecode fix` applies
  whitelisted formatters and `clippy --fix`/`cargo fix`/`ruff --fix` before any
  model call (`--dry-run` shows the plan).
- **Local hub and MCP server.** `truecode hub` is an OpenAI-compatible
  endpoint on `127.0.0.1` with model routing and SSE streams. `truecode
  mcp-server` gives editors read-only tools over stdio within the workspace
  boundary, permission policy, redaction and injection guard.
- **Headless mode** (`-p`) for scripts and CI.
- **Verified releases and self-update.** `truecode update` checks; `truecode update --yes`
  downloads, verifies the SHA-256 and replaces the binary.
- **About.** `truecode about [--json]` and `/about` in the TUI: the product, the
  developer, the full MIT licence and every direct dependency.

> Undo reverts what *true-code* changed, newest first. It is not version control:
> it knows nothing about edits you made by hand in between, and restoring a
> checkpoint will overwrite them. Commit your work.

## What it does not do

- **It is not version control.** Undo restores checkpoints from the session log; it
  knows nothing about edits you made by hand afterwards and restoring one will
  overwrite them. Commit your work.
- **It is not a container sandbox.** File tools are bounded to the project root,
  but shell in full mode runs with your privileges.
- **`--yes` is as dangerous as it sounds.** It approves everything in headless
  runs. It still refuses a change that breaks a project rule
  (`.truecode/constraints.toml`), but nothing else asks.
- **The desktop builds are young.** Not code-signed on Windows, not notarized on
  macOS, and there is no winget, Homebrew or Microsoft Store package yet.

## 📦 Install

### One line

**Windows** (PowerShell) — installs to `%LOCALAPPDATA%\Programs\true-code` and
adds `truecode` to your user `PATH`:

```powershell
irm https://raw.githubusercontent.com/philppplik/true-code/main/scripts/install.ps1 | iex
```

**macOS / Linux** — installs `truecode` (and a `true-code` link) to `~/.local/bin`:

```bash
curl -fsSL https://raw.githubusercontent.com/philppplik/true-code/main/scripts/install.sh | sh
```

Both scripts download the newest release asset for your platform, verify it
against the release's `SHA256SUMS.txt` and stop if the checksum does not match.
Prebuilt binaries exist for Windows x64/ARM64, Linux x64/ARM64 and macOS
arm64/x64. The same release page carries the desktop app:
`truecode-desktop-windows-x64-setup.exe` (installer) and
`truecode-desktop-windows-x64.exe` (portable) on Windows,
`truecode-desktop-macos-arm64.dmg` and `truecode-desktop-macos-x64.dmg` on
macOS, and `truecode-desktop-linux-x64.AppImage` / `.deb` on Linux.

<details>
<summary><b>Other ways to install</b></summary>

**From source** (Rust 1.88 or newer):

```bash
cargo install --git https://github.com/philppplik/true-code --locked
```

**Manual download** — every file on the
[release page](https://github.com/philppplik/true-code/releases/latest) is built
by GitHub Actions from the tagged source and attested for build provenance.
Verify with `sha256sum -c SHA256SUMS.txt` and
`gh attestation verify <file> --repo philppplik/true-code`.

**Microsoft Store / winget / Homebrew:** not yet. The one-line scripts are the
supported path.

</details>

Open a **new terminal** afterwards, then:

```bash
truecode
```

On a first run it asks which provider you want and lets you paste a key, which
goes into your OS keyring — never into a file. Or do it up front:

```bash
truecode auth login openrouter    # or: anthropic, openai, google, deepseek, grok
truecode doctor                   # checks model, key, rules, skills, session directory
truecode themes                   # built-in and custom themes
truecode update                   # am I behind?
truecode about                    # product, developer, licences
```

**OpenRouter gives you every vendor with one key**, which is the least painful
place to start:

```bash
truecode models llama                  # live list, real prices
truecode --model inclusionai/ling-3.0-flash-vl:free
```

Step-by-step, including Windows specifics, hooks, MCP and troubleshooting:
**[docs/INSTALL.md](docs/INSTALL.md)**.

### Updating

```bash
truecode update          # asks GitHub for the newest release; downloads nothing
truecode update --yes    # downloads the release binary, verifies SHA-256, replaces itself
```

`truecode update --yes` downloads the raw binary for your platform, compares its
SHA-256 with the release's `SHA256SUMS.txt`, writes the verified file beside the
running binary, moves the old binary to `truecode.exe.old` (`.old` on Unix) and
puts the new one in its place. A checksum mismatch deletes the download and
leaves the installed binary untouched. Restart `truecode` afterwards. The TUI's
About screen (`/about`, tab **Update**) shows the same commands.

## ⌨️ Use

Set an API key for whichever provider you want. Keys are read from the
environment first — never from a config file, so a committed config can never
leak a credential.

```bash
export ANTHROPIC_API_KEY=...   # PowerShell: $env:ANTHROPIC_API_KEY = "..."
```

```bash
truecode                                  # interactive TUI, read-only
truecode --permission-mode write          # can edit files, with confirmation
truecode --permission-mode full           # can also run commands
truecode -p "explain this error" > answer.md
truecode models                           # catalogue with assumed prices
truecode config                           # resolved config, and where it came from
```

In the TUI: `Enter` sends · `Esc` aborts the running turn · `/` lists commands ·
`Tab` completes a slash command · `PgUp`/`PgDn` scroll · `Ctrl+C` quits.
`/undo` reverts the last change · `/compact` summarises the conversation ·
`/handoff` writes a session summary · `/model` picks a model with live
suggestions · `/chats` resumes an earlier conversation · `/spent` shows spend
totals with a 14-day sparkline · `/limit` sets session, daily and monthly spend
caps · `/settings` opens themes, colours, style, boot, chat, spend, models,
context, LSP, security and repair · `/agents`
lists subagents · `/context` shows the live context report · `/permissions` shows
or tests permission rules · `/lsp` lists local language servers · `/fix` runs the
repair loop · `/review` reviews the current diff read-only · `/report` writes a
proof report · `/about` opens About · `/help` lists everything.

When the agent proposes a change, a diff appears and waits:
`y` apply · `n` skip · `a` always allow this tool · `Esc` stop the run.
There is deliberately no "apply on Enter".

### Permission modes

| Mode | Can do | Confirmation |
|---|---|---|
| `read-only` *(default)* | read, search, fetch a URL, plan | none for reads; each URL fetch is confirmed |
| `write` | + create and edit files | diff, per change |
| `full` | + run shell commands | diff or command, per call |

Headless runs refuse changes, because there is nobody to ask. `--yes` approves
everything and is meant for CI — it is exactly as dangerous as it sounds, and it
still refuses a change that breaks a rule in `.truecode/constraints.toml`.

#### Project permission rules

Critical actions are denied by default before any project file is read:
secrets and credentials (`.env`, SSH/private keys, credential stores), edits to
`.git/`, `.github/workflows/` and `.truecode/` policy files, and destructive
shell/git commands (privilege escalation, recursive deletes of system/home
paths, disk wipes, shutdown/reboot, `curl | sh`, force-push, hard reset).
Ordered project rules in `.truecode/permissions.toml` refine the permission
mode. The **last matching rule wins**; unmatched actions default to `ask`:

```toml
# .truecode/permissions.toml
[[rules]]
action = "edit"          # read | edit | shell | fetch | subagent
resource = "**"         # glob: path, command line, URL or agent name
effect = "ask"          # allow | ask | deny

[[rules]]
action = "edit"
resource = "docs/**"
effect = "allow"

[[rules]]
action = "shell"
resource = "git push *"
effect = "deny"
```

`deny` is final: neither `--yes` nor a session-wide tool approval overrides it.
`allow` skips the prompt only when the change breaks no rule in
`.truecode/constraints.toml`; constraints always keep their say. A malformed
rule file stops the session instead of being ignored.

```bash
truecode permissions                      # show built-in defaults and project rules
truecode permissions edit docs/guide.md   # test one action/resource pair
```

`/permissions` in the TUI shows the same built-in defaults and tests pairs.

### 🧰 Tools

| Tool | Mode | What it does |
|---|---|---|
| `read_file` | read | Read a UTF-8 text file, optionally a line range. Output is line-numbered and capped. |
| `list_dir` | read | List a directory, respecting `.gitignore`. |
| `glob` | read | Find files by glob pattern, respecting `.gitignore`. |
| `grep` | read | Regex search across the project, respecting `.gitignore`. |
| `todo` | any | Record or update the session plan (`pending`, `in_progress`, `completed`, `cancelled`). The TUI shows it in the sidebar. |
| `repo_map` | any | Query the local repository map (paths and top-level symbols with line numbers). Built without network access and cached in `.truecode/cache/repo-map.json`. |
| `lsp_diagnostics` | any | Get diagnostics for one file from a locally installed language server (rust-analyzer, gopls, pyright-langserver, typescript-language-server, clangd or `.truecode/lsp.toml`). Nothing is downloaded. |
| `subagent` | any | Delegate a read-only investigation to a subagent (`explore`, `reviewer` or `.truecode/agents/<name>.md`) with a fresh context window. |
| `webfetch` | any | Fetch a public http(s) URL as readable text. Confirmed before every request; local and private addresses are refused. |
| `skill` | any | Load a project skill's instructions from `.truecode/skills/<name>/SKILL.md`. Only one-line descriptions sit in the schema; the body loads on demand. |
| `write_file` | write | Create a file or replace its contents; written atomically via a temp file and rename. |
| `patch` | write | Exact-match replacement in one file; ambiguous matches are refused. |
| `multi_edit` | write | Several exact replacements in one file as one diff; if any fails, nothing is written. |
| `shell` | full | Run one command through `cmd /C` (Windows) or `sh -c`. Catastrophic commands are refused outright; every command is shown before it runs. |
| `mcp__<server>__<tool>` | any, confirmed | Tools from MCP servers in `.truecode/mcp.toml`; each call is confirmed. |

Every tool result is capped at 32 kB with a visible truncation marker, and no
tool can read or write outside the project root.

### Proof, not claims

A large share of agent sessions end with a status report that is not true — not
from dishonesty, but because nothing ever required it to be true. So true-code
does not ask the model whether it worked. Every run ends with what it watched
happen:

```
  ⬢ proof VERIFIED
          changed src/auth.rs
          ok  test cargo test --workspace (exit 0)
          ok  lint cargo clippy -- -D warnings (exit 0)
```

and, when nothing checked the change:

```
  ⬢ proof UNVERIFIED
          changed src/auth.rs
          Nothing here has been checked. Run `truecode verify`, or use
          --permission-mode full so the agent can run the tests itself.
```

The second one is the feature. Anything can print a green tick after a good run;
the value is in refusing to print one that was not earned.

```bash
truecode verify   # run this project's build, tests and lint
```

It works out the commands from the project's shape, so it needs no configuration.
In headless mode an alarming verdict exits non-zero.

### Subagents, threads and the orchestrator

Subagents run through the `subagent` tool in their own persistent **thread**,
with a fresh context window, capped budget and the same approval path as the
parent. Threads are stored under `.truecode/threads/<root-id>.json` and form a
tree: every child has a parent, siblings and children, and the tree survives the
session. Concurrent writers merge under a lock file, writes use a unique temp
file and atomic replace, the last valid copy is kept as `.bak`, corrupt files
are quarantined, and history growth is capped (500 messages, 256 nodes, 64
children per node, 2 MiB per registry).

Built-ins:

| Agent | Mode | What it does |
|---|---|---|
| `explore` | read-only | locate files, symbols and architecture |
| `reviewer` | read-only | concrete review findings with file and line references |
| `builder` | write | focused file edits, no shell |
| `tester` | full | edits and runs project checks/commands |
| `orchestrator` | orchestrator | plans, delegates to threads, exchanges messages and collects every result |

Capability is capped by the session mode, never escalated: a read-only session
keeps every subagent read-only; write mode allows `builder`; only a full session
with `[agents] write_subagents = true` allows `tester` to execute commands. Every
sensitive call still goes through approval, permission rules and checkpoints.

Subagents talk to each other with the `thread` tool: `list` (tree + status),
`read` (one thread), `send` (to a thread id, `parent`, `siblings`, `children` or
`broadcast`) and `result` (stored result). Unread messages are injected into the
recipient's context at its next step. Every subagent's final report is stored as
its thread result, sent to its parent's inbox **and** returned as the tool result,
so an orchestrator always gets results back. Nesting is bounded by
`[agents] max_depth` (default 4).

Add your own in `.truecode/agents/<name>.md` or Claude-compatible
`.claude/agents/<name>.md` (plugins and per-device folders are read too):

```markdown
---
description: Finds where authentication is implemented
mode: read-only
tools: read_file, grep, glob, repo_map
---
You are a code explorer. Find the relevant files and report exact paths and line
numbers. Do not guess.
```

`mode` is `read-only` (default), `write`, `full` or `orchestrator`. Tools are
filtered to the mode's allowed set: read-only gets `read_file`, `list_dir`,
`glob`, `grep`, `todo`, `repo_map`, `lsp_diagnostics`; write adds `write_file`,
`patch`, `multi_edit`; full adds `shell`, `web_fetch`, `git` and `deploy`.
Defaults when `tools:` is omitted follow the mode. Subagent cost is added to the
session total and shown as a normal turn.

```bash
truecode agents            # list available subagents, modes and tools
truecode threads           # render the newest thread tree
truecode threads --json    # raw thread registry
```

Inside the TUI: `/threads` shows the live tree and `/agents` lists definitions.

### LSP diagnostics

true-code talks the Language Server Protocol over stdio to servers already on
your machine — nothing is downloaded. Auto-detected on `PATH`: `rust-analyzer`,
`gopls`, `pyright-langserver`, `typescript-language-server` and `clangd`.
After an edit, diagnostics are added to the tool result and to the proof panel;
the model sees real compiler errors while it can still fix them. Errors in LSP
diagnostics make the proof verdict `FAILING`.

```toml
# .truecode/lsp.toml — replaces auto-detection when present
[[server]]
name = "my-server"
command = "my-lsp"
args = ["--stdio"]
extensions = ["rs"]
language_id = "rust"        # optional
```

```bash
truecode lsp                 # list servers and whether they are installed
truecode lsp src/lib.rs      # get diagnostics for one file
```

### Repository map and context inspector

At session start a repository map of source paths and top-level symbols (with
line numbers) is built locally and cached under `.truecode/cache/repo-map.json`.
It is added to the system prompt once and can be queried with the `repo_map`
tool. Unchanged files are not re-read. Extraction is heuristic (regular
expressions, not a parser); the map is for navigation, not exact answers.

```bash
truecode context   # repository map plus what the latest session put into context
```

In the TUI `/context` shows the live estimate: system prompt size, message and
tool-call counts, tools used, files referenced and approximate token share.

### Repair loop

`fix` runs the project's detected checks (build, tests, lint), feeds the failure
output back to the model and retries, bounded by `[repair] attempts` (default 3)
and the normal budget and turn guard rails. From the second attempt it switches
to the `decision` role model when configured. Final check results are recorded in
the proof panel with real exit codes.

```bash
truecode fix --yes "fix the failing test"          # headless; --yes allows changes
truecode fix --permission-mode write "..."         # changes need --yes headless
```

In the TUI, `/fix [instruction]` uses the current permission mode; it needs
`write` or `full` mode because it edits files and runs checks.

### Sessions: resume, fork and list

Every session is the append-only log in `.truecode/sessions/<id>/events.jsonl`.

```bash
truecode sessions               # list saved sessions (id prefix, model, cost, title)
truecode -c                     # continue the newest session (context restored)
truecode --session <id>         # resume a specific session (id or unique prefix)
truecode --fork <id>            # fork into a new session with the same history
```

`--fork` never appends to the source session. Resumed context is rebuilt from
the logged user and assistant messages; `/chats` in the TUI restores the full
transcript as well.

### Review, secret redaction and proof reports

```bash
truecode review                 # review uncommitted changes against HEAD
truecode review main            # review main...HEAD
truecode report [id] --format md|html|json --out report.md
truecode report --format html --out report.html
```

`review` is read-only: the harness collects the diff, redacts secrets and sends
it to the model with no tools at all. In the TUI: `/review [BASE]`.

Secret redaction is on by default (`[security] redact_secrets = true`). It removes
well-known key shapes (`sk-…`, `sk-or-v1-…`, GitHub and AWS tokens, Slack tokens,
Google API keys), private-key blocks, bearer tokens and `key = value` secrets
from session logs before they are written, from tool output before the model sees
it, from review diffs and from report output. Reports redact again even if the
log was written with redaction off.

The proof report is derived only from the session log: changed files,
verification commands with observed exit codes, tool calls, approvals, broken
rules, errors, tokens, cost and a verdict. In the TUI: `/report [md|html|json]`
writes `.truecode/reports/<session>.<ext>`.

### Model routing

Optional per-role model ids under `[models]` use the same provider as the main
session. Unset roles use the main model:

| Role | Used for |
|---|---|
| `edit` | Normal editing turns (overrides the main model when set) |
| `explore` | Read-only subagents |
| `compact` | Conversation compaction |
| `decision` | Review, and repair escalation from the second attempt |

```toml
[models]
explore = "anthropic/claude-haiku-4-5"
compact = "anthropic/claude-haiku-4-5"
decision = "anthropic/claude-sonnet-4-5"
# edit = "..."
```

Unavailable or unauthenticated role models are skipped with a log warning; the
main model stays in use.

### Understanding what it built

```bash
truecode --learn
```

After a change, one question about that change — then the explanation, whether
you got it right or not. No score, no streak, no badges: gamification measurably
lowered both intrinsic motivation and exam performance.

```bash
truecode learn    # what you have been asked, and how it went
```

### Project rules, instructions and skills

Rules are restated to the model on every request **and** checked against the
change before it is applied:

```toml
# .truecode/constraints.toml
[[constraint]]
description = "No unwrap() in production code"
forbid_added = '\.unwrap\('
in_files = ["**/src/**/*.rs"]

[[constraint]]
description = "Never publish from an agent session"
forbid_command = 'cargo publish'

[[reminder]]
text = "Comments explain why, not what."
```

Notes about the project are read from `TRUECODE.md`, `AGENTS.md` or `CLAUDE.md`
at the project root and restated in full on every request. Skills are longer
instructions loaded on demand:

```
.truecode/skills/release/SKILL.md
---
name: release
description: How to cut a release in this repository
---
Run the checks, update CHANGELOG.md, tag vX.Y.Z ...
```

```bash
truecode constraints   # what is in force, and what is only a reminder
truecode settings      # layered settings.json sources and resolved configuration
truecode hooks         # shell hooks this project runs
```

### Configuration, hooks, MCP, plugins and skills

true-code reads both its native `.truecode/` layout and Claude-Code-style
`.claude/` files. JSON settings are layered lowest to highest:

1. `~/.claude/settings.json` (read-only compatibility)
2. per-device `<config_dir>/settings.json`
3. project `.claude/settings.json` (read-only compatibility)
4. project `.truecode/settings.json`

Settings support model/provider/effort overrides, permissions
(`allow`/`ask`/`deny`, with deny winning), hooks, `mcpServers`, plugin switches
and Labs opt-ins. Permissions merge as: settings allow/ask → project
`.truecode/permissions.toml` → settings deny last.

**Hooks** work in `.truecode/hooks.toml`, in `settings.json` (Claude JSON shape)
and in plugins. Events: `PreToolUse`, `PostToolUse`, `Stop`, `UserPromptSubmit`,
`SessionStart`, `SessionEnd`, `Notification`, `SubagentStop`, `PreCompact`. Each
hook gets Claude-compatible JSON on stdin; stdout/JSON context is added to the
model or result, and non-zero exit is reported. `PreToolUse` can refuse with
exit code 2. Install and remove your own named hooks in `settings.json`:

```bash
truecode hooks                                      # list all configured hooks
truecode hooks add fmt --event PostToolUse --command 'cargo fmt' --matcher write_file
truecode hooks test --event PreToolUse --matcher write_file
truecode hooks remove fmt                           # add --global for per-device
```

**MCP servers** load from `.mcp.json`, project/global `settings.json`, plugins
and `.truecode/mcp.toml`; higher layers override by name. Manage presets and
custom servers:

```bash
truecode mcp                       # start enabled servers and list their tools
truecode mcp presets               # filesystem, memory, sequential-thinking, fetch, git, sqlite
truecode mcp install filesystem    # writes project settings.json
truecode mcp add myserver --command npx --arg -y --arg some-mcp-package
truecode mcp list                  # configured servers and state
truecode mcp enable myserver       # or disable / remove
```

**Plugins** are folders with `plugin.json` (or `.claude-plugin/plugin.json`)
that contribute commands, agents, skills, hooks and MCP servers:

```bash
truecode plugins                         # overview of plugins and extensions
truecode plugins scaffold my-plugin     # starter plugin in .truecode/plugins
truecode plugins install <folder|git-url> --as my-plugin
truecode plugins enable my-plugin       # or disable / remove
```

**Skills** load from `.truecode/skills`, `.claude/skills`, `.agents/skills`,
plugins and per-device skill folders:

```bash
truecode skills                         # list available skills
truecode skills release                 # show one skill
truecode skills --install owner/repo    # from folder, .md file or git URL
truecode skills --init my-skill         # scaffold (--global for per-device)
truecode skills --remove my-skill
```

Commands load from `.truecode/commands`, `.claude/commands`, plugins and
global command folders.

### Git and deployment tools

In write and full modes the model gets bounded `git` and `deploy` tools:

- `git` supports read actions (`status`, `diff`, `log`, `show`, `branch_list`,
  `remote_list`, `stash_list`, `worktree_list`) and mutating actions (`stage`,
  `unstage`, `commit`, `branch_create`, `checkout`, `stash_push`, `stash_pop`,
  `merge`, `rebase`, `push`, `worktree_add`, `worktree_remove`). Arguments are
  validated, paths cannot leave the workspace, no shell is used, and every
  mutating action is confirmed. Merge, rebase and push are high risk.
- `deploy` detects common providers (Vercel, Netlify, Fly, Cloudflare, Railway,
  Render, Docker), plans steps and warns before production. `run` defaults to a
  dry run; real deploys need `dry_run: false`, full mode and approval.

Read-only git actions work in write mode too; executing a git mutation or a real
deploy requires full mode. Try `/git status`, `/git log` or `/deploy` in the TUI,
or `truecode deploy` on the CLI for a dry-run plan.

### true-code Labs and Blood

**Blood is early pre-alpha.** It is very young, may be unstable and may be
unsafe. We do not limit our development because of that: we do not shy away
from young software, we adapt early and aim to be first to build with it.

**true-code Labs** is where experimental features live that may not be suitable
for production-critical work because of uncertainty or instability. Labs
features are **opted out by default** — a fresh install has none active. The
current build ships 51 opt-in features: all 50 ideas from `docs/LABS-IDEAS.md`
plus `blood`.

```bash
truecode labs                        # available Labs features and current state
truecode labs enable secret-gate     # opt in per project (--global for per-device)
truecode labs enable all             # opt in to every implemented feature
truecode labs disable all
truecode labs manifest [json]        # machine-readable capability manifest
truecode labs run <id> [args]        # run a feature on demand
```

Security and safety Labs features include `secret-gate` (blocks commits and
deploys that contain secrets), `tripwire`, `policy-guard`, `prompt-shield`,
`net-ledger`, **`mcp-firewall`** (per-server tool allowlist, effect classes,
argument limits and command-hash pinning; unknown tools denied), sandboxed
shell profiles (`sandbox-profiles`), plugin signing and provenance
(`plugin-trust`), the encrypted artifact vault (`artifact-vault`), and the
rollback timeline (`rollback-timeline`).

Agent and context features include deterministic agent replay (`agent-replay`),
episodic memory graph (`episodic-memory`), progressive repo-map focus
(`repo-map-focus`), context compression checkpoints (`context-checkpoints`)
and bounded multi-agent negotiation (`negotiation-round`).

Delivery helpers include `deploy-canary`, `release-notes`, `ci-triage`,
`format-changed`, `deps-diff`, `docker-preflight`, `diff-summary`, `worktree-task`,
`watch-budget`, `task-recipes`, `claude-hook-bridge` and `blood-scripts`.

TUI and workflow features include the transcript minimap, split diff review
with per-hunk decisions (`split-diff`), fuzzy workflow palette (`Ctrl+P`), proof
timeline, focus mode, cost heat bar, approval queue, visual worktree switcher,
accessible mode and inline error drawer. Every feature is listed by
`truecode labs` — marked `[ON]` or `[off]`, with the active count and the exact
intervention each feature makes while a session runs. The TUI sidebar shows
`N/51` active ids, and `/labs` lists every active feature with its intervention.
Slash-command suggestions above the TUI input can be chosen with Up/Down,
PageUp/PageDown, Tab/Enter or the mouse (hover, click, wheel); Esc closes them.
Every feature is documented in [docs/LABS.md](docs/LABS.md) and remains off by
default.

Blood stays a separate Labs feature: a local `blood` tool (`version`, `check`,
`lint`, `test`, `guide`) that only appears in full mode after opt-in and never
downloads or installs anything. Nothing in Labs bypasses permission rules,
approval prompts, workspace boundaries or secret redaction.

Read [docs/LABS.md](docs/LABS.md) for the stance, safety model and feature
guide, and [docs/LABS-IDEAS.md](docs/LABS-IDEAS.md) for all 50 Labs feature
ideas and the top-25 ranking.

```bash
truecode deploy   # dry-run deployment provider plan for this project
truecode route "fix the failing test"   # route, reason code and tool gate
truecode memory add "Use cargo fmt"      # governed memory (scope, importance, decay)
truecode index src/lib.rs                # symbols, callers, tests and git owners
truecode fix --dry-run                   # deterministic fix rulebook plan only
truecode hub --port 8765                 # OpenAI-compatible endpoint on loopback
truecode -C . mcp-server                 # read-only MCP server over stdio
```

See [docs/CLI.md](docs/CLI.md) for every command, flag, exit code and JSON
output.

### Taking a change back

```bash
truecode undo    # revert the last change true-code made in this project
```

Run it again to step further back. It reads the newest session log, so it works
from a fresh shell, tomorrow, after you have closed everything.

### About and licences

```bash
truecode about          # product, developer, licences, update commands
truecode about --json   # the same facts for scripts, including full licence text
```

In the TUI, `/about` opens a full-screen view with four tabs: **About** (what
true-code is, at a glance), **Developer** (Philipp Paulik, in prose), **Licenses**
(MIT text and every direct dependency) and **Update**.

## Configure

Precedence, lowest to highest: defaults → user config → project config →
environment → command-line flags.

```toml
# .truecode/config.toml
model = "anthropic/claude-haiku-4-5"

[budget]
session_limit_usd = 2.0
warn_at_percent = 70

[models]                 # optional per-role routing; unset roles use the main model
explore = "anthropic/claude-haiku-4-5"
# edit = "..."
compact = "anthropic/claude-haiku-4-5"
decision = "anthropic/claude-sonnet-4-5"

[context]
repo_map = true          # add the repository map to the system prompt
max_files = 200          # maximum files in the map

[lsp]
enabled = true           # collect diagnostics after edits
timeout_ms = 6000        # per diagnostics request

[security]
redact_secrets = true    # redact secrets in logs, tool output, diffs and reports

[repair]
attempts = 3             # maximum model attempts in one /fix run

[agents]
max_depth = 4            # maximum subagent thread nesting depth (1-8)
write_subagents = true   # allow write/full subagents (still capped by session mode)

[labs]
enabled = []             # experimental features, opted out by default; e.g. ["blood"]
warn = true              # show the Labs notice when features are enabled
```

Labs can also be enabled in `settings.json` (`"labs": {"enabled": ["blood"]}`)
and permission/hook/MCP/plugin settings live there too; see
[Configuration, hooks, MCP, plugins and skills](#configuration-hooks-mcp-plugins-and-skills).

Run `truecode config` to see what actually took effect, which project notes were
loaded and how many skills were found. `truecode doctor` also checks permission
rules and local language servers.

### Providers

Set `provider` and `model` in a config file, or pass `--provider` / `--model` on
the command line. Keys are read from the environment first, then the OS keyring.

| Provider | Base URL | Key |
|---|---|---|
| `anthropic` | `https://api.anthropic.com` | `ANTHROPIC_API_KEY` |
| `openai` | `https://api.openai.com` | `OPENAI_API_KEY` |
| `google` | `https://generativelanguage.googleapis.com` | `GEMINI_API_KEY` |
| `deepseek` | `https://api.deepseek.com` | `DEEPSEEK_API_KEY` |
| `openrouter` | `https://openrouter.ai/api` | `OPENROUTER_API_KEY` |
| `grok` | `https://api.x.ai` | `XAI_API_KEY` |
| `ollama` | `http://localhost:11434` | none |
| `llamacpp` | `http://localhost:8080` | none |
| `lmstudio` | `http://localhost:1234` | none |
| `custom` | your `base_url` | `CUSTOM_API_KEY` or `api_key_env` |

Any other endpoint that speaks the OpenAI, Anthropic or Google protocol works as
`provider = "custom"`:

```toml
provider = "custom"
model = "my-model"
base_url = "https://gateway.example.com/v1"   # `/v1` is optional
api_style = "openai"                          # openai | anthropic | google
api_key_env = "MY_GATEWAY_KEY"                # optional; omit for keyless servers
```

`truecode models <filter>` searches the built-in catalogue, and asks local or
custom endpoints for their live `/v1/models` list.

### Themes, logo and boot intro

Thirteen themes ship built in: `midnight` (default), `aurora`, `sunset`,
`forest`, `ocean`, `candy`, `tokyo`, `nord`, `gruvbox`, `amber`, `matrix`,
`mono` and `brand` (the Mesh palette). Open `/settings` in the TUI to switch:

- **Theme** — pick a built-in or custom theme, previewed live.
- **Colors** — edit accent, accent_alt, mint, warn, danger, text, muted, border,
  surface, on_accent, logo and background as hex; `default` keeps the terminal's
  own background.
- **Style** — border style (rounded, plain, double, thick), glyphs (unicode or
  ASCII), bold, italic, logo style (gradient, solid, minimal) and true-code
  heading font presets (`brand`, `mono`, `block` ASCII, `wide`, `underlined`, `clean`).
- **Boot** — enable or disable the intro, pick logo or wordmark animation, set
  the duration and whether any key skips it.
- **Chat** — transcript detail (compact, normal, expanded), loader style
  (ascii, braille, pulse), timestamps and tool arguments.
- **Spend** — session, daily and monthly limits in USD (`0` = unlimited) with
  sparkline and totals.

Everything applies immediately and is saved to the **user** config
(`~/.config/true-code/config.toml` on Unix,
`%APPDATA%	rue-code\config\config.toml` on Windows), never into the
repository. The extra tabs edit model routing (`models`), repository-map limits
(`context`), LSP diagnostics (`lsp`), secret redaction (`security`) and repair
attempts (`repair`); those five settings apply to the running agent session
immediately and are also persisted for the next start. To make a theme
for a project, drop a TOML file in `.truecode/themes/<name>.toml`: set `name` to
the built-in theme it starts from and override any colour or style field.

The logo is a white SVG (`assets/logo.svg`); the TUI paints it with the theme's
gradient colours. `assets/icon.svg`, `icon.png` and `icon.ico` are the app icon.

## Desktop app

true-code ships a native desktop app built with **Tauri 2** for Windows, macOS and
Linux. It is a second interface over the same engine — not a port: the Rust
backend in `desktop/src-tauri` wraps the existing crates, so sessions, rules,
proof, budgets, themes and config files behave exactly as in the CLI and TUI.

**Same areas, built for a mouse and a keyboard:**

| Page | What it does |
|---|---|
| **Chat** | Transcript with tool cards, streamed answers, Markdown, plan and proof panel, context and budget meters. Approvals show the full diff, command or URL — apply, always-allow tool, deny or abort; Enter never approves. |
| **Overview** | Readiness steps, model and key state, project setup counts and recent sessions. |
| **Providers & Models** | All ten providers, key storage in the OS keyring, live model lists for OpenRouter, local servers and custom endpoints, catalogue with prices, custom endpoint form. |
| **Doctor** | The same checks as `truecode doctor`, with links to fix each failure. |
| **Verify** | Detects the project and runs its checks with exit codes and logs — the evidence behind the proof. |
| **Learn** | Concepts, accuracy and weak spots from learning sessions; start a learning session in one click. No scores, no streaks. |
| **Sessions** | Every log in `.truecode/sessions/`, a timeline per session, and undo of that session's newest change. |
| **Tools** | What each permission mode allows, with a full tool reference and the built-in boundaries. |
| **Rules · Skills & Commands · Hooks · MCP servers** | Lists plus built-in editors for `constraints.toml`, `hooks.toml`, `mcp.toml` and project notes (`TRUECODE.md`, `AGENTS.md`, `CLAUDE.md`); MCP connection test; Rules starter file. |
| **Settings** | The same four tabs as the TUI — Theme, Colors, Style, Boot — with live preview, saved to the **user** config, plus a GUI-only **Session & project** tab for budget, system prompt, resolved configuration and the raw project config. |
| **About** | About, Developer, Licenses and Update (GitHub release check). |

**Native details:** OS credential store for keys, native folder picker for
switching projects, external links opened in the system browser, remembered
recent projects, keyboard shortcuts (`Ctrl/Cmd+K` command palette, `Ctrl/Cmd+,`
settings, `/` slash-command palette, `Y`/`A`/`N`/`Esc` for approvals, `1–9` for
learning answers), skip-able boot intro, `prefers-reduced-motion` support and
bundled icons for all three platforms.

**TrueCode Pilot preview:** the desktop app includes a whiteboard/overlay
preview (`desktop/ui/pilot-overlay.html`, opened from the Pilot button) with an
ink canvas, mode ring (colour + symbol + word), push-to-talk orb, stop and
privacy indicators. The deterministic `tc-pilot` core is also exposed as
`truecode pilot "<utterance>"` (see [docs/PILOT.md](docs/PILOT.md)); native
screen capture, input and audio integration are in the
[backlog](docs/BACKLOG.md).

```bash
# Run from source (Rust 1.88+; WebView2 on Windows, WebKitGTK 4.1 on Linux)
cd desktop/src-tauri
cargo run

# Build installers with the Tauri CLI 2.x
cargo install tauri-cli --version "^2"
cd desktop/src-tauri
cargo tauri build
```

Desktop icons are generated from `assets/icon.png` with
`python scripts/generate-desktop-icons.py`; the CLI/TUI icons come from
`scripts/generate-icons.py`. The app has its own Cargo workspace under
`desktop/src-tauri`, so the engine checks and CI are unchanged. See
[ADR 0016](docs/adr/0016-desktop-app-and-design-system.md) and
[docs/INSTALL.md](docs/INSTALL.md#desktop-app).

## Design system

The design system lives in [`design/`](design/) and is the single visual source
for the desktop app and the docs:

- [`design/tokens.css`](design/tokens.css) — CSS custom properties: twelve theme
  palettes (1:1 from `crates/tc-config/src/theme.rs`), semantic tokens via
  `color-mix()`, spacing, type, radius, shadow and motion scales.
- [`design/components.css`](design/components.css) — 60+ `tc-*` components:
  buttons, inputs, cards, alerts, messages, tool cards, diffs, proof, timeline,
  palette, tabs, segmented controls, modals, drawers, toasts, theme picker and
  more.
- [`design/tailwind.config.js`](design/tailwind.config.js) — the same tokens and
  scales as a Tailwind theme.
- [`design/index.html`](design/index.html) — **live documentation**: every
  component rendered live, twelve-theme picker, foundations and a quickstart.
  Open the file in a browser; no build step or network is needed.

The desktop app ships the same `tokens.css` and `components.css` in
`desktop/ui/`; a Rust test fails if the copies drift.

## Platform support

Windows is a first-class target, not an afterthought. TLS uses the native stack
(Schannel on Windows, Security.framework on macOS, OpenSSL on Linux), so Windows
builds need no C toolchain and respect the OS trust store. CI runs the full suite
on Windows, Linux and macOS on every push; releases ship x64 and ARM64 binaries
for all three platforms.

## Architecture

```
crates/
├── tc-core/       domain model — messages, tool calls, usage, cost, event log
├── tc-config/     layered config, provider catalogue, themes, secrets, about, project instructions
├── tc-providers/  one narrow trait, one normalised stream, many vendors
├── tc-tools/      workspace-scoped tools with a hard path boundary (fs, search, edit, shell, web, todo, skills)
├── tc-mcp/        MCP client on rmcp; foreign tools, always confirmed
├── tc-agent/      the loop — turns, tool execution, guard rails, hooks, proof, learning, session log
├── tc-pilot/      TrueCode Pilot foundation — fast-path, modes, safety gate, ledger, ink, voice state, recipes
├── tc-tui/        ratatui interface — transcript, sidebar, themes, settings, boot intro, About screen
└── tc-cli/        the `truecode` binary — headless, pilot CLI, about, verified update
```

**Architecture law #1:** the engine never depends on the UI. Anything that only
works inside the TUI cannot be tested in CI, scripted, or driven by an editor.

Decisions are recorded as ADRs in [`docs/adr/`](docs/adr/).

## Documentation

- [docs/CLI.md](docs/CLI.md) — complete CLI reference: flags, exit codes, every command, hub, MCP server, router, memory, index, rulebook
- [docs/INSTALL.md](docs/INSTALL.md) — install, update, providers, commands, hooks, MCP, CI, troubleshooting, desktop app
- [docs/PILOT.md](docs/PILOT.md) — TrueCode Pilot first slice: crate, CLI, desktop overlay preview, safety and limits
- [docs/BACKLOG.md](docs/BACKLOG.md) — living backlog: product naming, follow-ups, stack ideas, 30 Pilot ideas, deferred demos
- [docs/LABS.md](docs/LABS.md) — Labs stance, safety model and feature guide
- [docs/LABS-IDEAS.md](docs/LABS-IDEAS.md) — all 50 Labs ideas and the top-25 ranking
- [design/index.html](design/index.html) — live design-system documentation
- [docs/UX-AUDIT-2026-12.md](docs/UX-AUDIT-2026-12.md) — user-journey, human-centred-design and UI/UX audit
- [docs/adr/](docs/adr/) — architecture decision records
- [docs/PLAN-v0.1.md](docs/PLAN-v0.1.md) — the roadmap and its acceptance criteria
- [docs/RESEARCH-Gaps-2026-09.md](docs/RESEARCH-Gaps-2026-09.md) — why these three gaps
- [CHANGELOG.md](CHANGELOG.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) · [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)

## 👤 About the developer

**Philipp Paulik** ([@philppplik](https://github.com/philppplik)) builds true-code
in his spare time, with the same profile on the [project website](https://tc.philipp-paulik.de/entwickler/philipp-paulik/).

Philipp Paulik is a media designer and software developer from Germany. After his
Abitur in 2024 he spent a year in social work at a primary school in
Neunkirchen-Seelscheid. Since August 2025 he has been completing an apprenticeship
as a media designer for digital and print media, with a focus on cross-media
design, at YES Investmedia GmbH in Bonn, accompanied by the
Heinrich-Hertz-Europakolleg.

His work connects classic UI/UX and media design with software development and
applied AI. On GitHub, as @philppplik, he maintains more than 60 public
repositories — almost all under the MIT licence — built on the principle of
writing the small everyday tools that are missing himself.

The same text is in the program: `truecode about`, `/about` in the TUI, or the
**Developer** tab of the About screen.

## 🤝 Contributing

Bug reports, new tools, skills examples and focused patches are welcome — see
[CONTRIBUTING.md](CONTRIBUTING.md). Security issues: [SECURITY.md](SECURITY.md).
Everyone taking part agrees to the [Code of Conduct](CODE_OF_CONDUCT.md).

## Credits

true-code stands on the shoulders of the open-source ecosystem listed in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) — from ratatui and crossterm to
the rmcp SDK — and on the wider community of terminal coding agents whose ideas
raised the bar for what a harness should be.

## License

[MIT](LICENSE) © 2026 Philipp Paulik
