# true-code CLI reference

`truecode` is the command-line binary of true-code (the legacy name `true-code`
still works). It is one interface over the same engine as the TUI and the
desktop app: the same tools, providers, rules, session logs and configuration
files.

Every command works non-interactively unless it says otherwise, so the CLI can
be scripted, used in CI, or driven by an editor.

- [Global flags](#global-flags)
- [Exit codes](#exit-codes)
- [Start and sessions](#start-and-sessions)
- [Setup and diagnostics](#setup-and-diagnostics)
- [Agent, checks and proof](#agent-checks-and-proof)
- [Router, memory and code index](#router-memory-and-code-index)
- [Fix rulebook](#fix-rulebook)
- [Local hub and MCP server](#local-hub-and-mcp-server)
- [Extensions and project files](#extensions-and-project-files)
- [Labs and TrueCode Pilot](#labs-and-truecode-pilot)
- [Configuration and environment](#configuration-and-environment)
- [File locations](#file-locations)

## Global flags

| Flag | Meaning |
|---|---|
| `-p`, `--print <PROMPT>` | Run one prompt headless and print the answer to stdout. Non-answer output goes to stderr. Without `--yes`, changes are refused because nobody can confirm them. |
| `-m`, `--model <ID>` | Override the configured model, e.g. `anthropic/claude-haiku-4-5`. Also read from `TRUE_CODE_MODEL`. |
| `-C`, `--directory <DIR>` | Project directory. Defaults to the current directory. |
| `--permission-mode <MODE>` | `read-only`, `write` or `full`. Defaults to `read-only` for sessions and `full` for `fix`. |
| `-c`, `--continue` | Resume the newest session for this project. |
| `--session <ID>` | Resume a saved session by id or unique prefix. |
| `--fork <ID>` | Continue from a saved session's history in a new session. |
| `--learn` | Ask one question about a change after each change. Interactive sessions only. |
| `--effort <LEVEL>` | Reasoning effort: `off`, `low`, `medium`, `high` or `ultra`. |
| `-v`, `--verbose` | Log what true-code is doing to stderr. `RUST_LOG` wins when set. |
| `--yes` | Approve every change without asking. Headless mode only. Still refuses denied permission rules and broken constraints. |
| `-h`, `--help`; `-V`, `--version` | Help and version. |

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Success; checks passed; action completed. |
| `1` | A command failed, was refused, or a repair was denied/declined. |
| `2` | A headless run stopped incomplete: budget, turn limit, loop guard, aborted run, or an **UNVERIFIED** proof verdict. |

Scripts can rely on these codes for `truecode verify`, `truecode verify
--changed`, `truecode fix`, `truecode route --corpus`, and headless `-p` runs.
`truecode review` exits `0` when the review completes and `1` when it fails; a
completed review with findings still exits `0` and reports the findings in its
text. `truecode fix --dry-run` exits `0` after printing the plan.

## Start and sessions

### `truecode` (no command)

Starts the interactive TUI or first-run setup. Headless alternative:

```bash
truecode -p "explain src/lib.rs" > answer.md
truecode --permission-mode write -p "add a doc comment to main"
```

### `truecode sessions`

Lists saved sessions in `.truecode/sessions/` with id prefix, time, message
count, cost, model and title.

### `truecode undo`

Reverts the newest change true-code made in this project, read from the newest
session log. Works from a fresh shell, long after the session ended.

### `truecode flight <action> ...`

Content-addressed snapshots, attempt comparison and deterministic replay:

```bash
truecode flight list
truecode flight record "after fix"
truecode flight show <id>
truecode flight compare <a> <b>
truecode flight restore <id>
truecode flight replay <id>
```

Snapshots live under `.truecode/flight/objects`; attempts are numbered
manifests. `replay` renders a deterministic replay plan for failed checks
without calling a model.

## Setup and diagnostics

| Command | What it does |
|---|---|
| `truecode setup` | Guided first run: provider, model, key stored in the OS keyring, then `doctor`. |
| `truecode doctor` | Checks provider, model, key, rules, notes, skills, session directory, permission rules and local language servers. |
| `truecode config` | Shows the resolved configuration and where each value came from. |
| `truecode settings` | Shows layered `settings.json` sources and the resolved configuration. |
| `truecode models [FILTER]` | Built-in model catalogue; asks OpenRouter, local and custom endpoints for their live list. |
| `truecode auth status` | Which providers have a key, and from environment or keyring. |
| `truecode auth login <provider>` | Store a key in the system keyring (hidden input). |
| `truecode auth logout <provider>` | Remove a provider key from the keyring. |
| `truecode themes` | Built-in and custom themes with the active one. |
| `truecode logs [--limit N] [--json] [--clear]` | Recorded provider, agent and CLI errors. Keys, prompts and file contents are never logged. |
| `truecode about [--json]` | Product, developer, licence and update facts. `--json` includes full licence text. |
| `truecode help [TOPIC]` | Grouped guide or one topic. |
| `truecode update [--yes]` | Check for a newer release; `--yes` downloads, verifies SHA-256 against `SHA256SUMS.txt` and replaces the binary. |

## Agent, checks and proof

### `truecode verify [--changed]`

Runs the detected build, test and lint commands. With `--changed`, derives a
minimal plan from changed files:

- maps changed Rust files to affected workspace packages;
- widens to the workspace when root manifests or shared sources change;
- skips build and tests for docs-only changes;
- lists **Related tests** mapped by the deterministic code index;
- keeps **Not checked** visible (other platforms, behaviour not covered by
  tests, workspace areas outside affected crates).

### `truecode review [BASE]`

Read-only review of the current diff. Without `BASE` it reviews uncommitted
changes against `HEAD`; with `BASE` it reviews `BASE...HEAD`. The diff is
redacted, sent with no tools, and extended with deterministic code intelligence
for changed files (symbols, cross-file callers, mapped tests, git owners).

### `truecode report [ID] [--format md|html|json] [--out FILE]`

Proof report from the session log: changed files, verification commands with
observed exit codes, tool calls, approvals, broken rules, errors, tokens, cost
and a verdict. Secrets are redacted again in the output.

### `truecode context`

Repository map and what the latest session sent to the model. Live session
context is `/context` in the TUI; it also shows the router decision for the
latest turn.

### `truecode lsp [FILE]`

Lists detected local language servers, or requests diagnostics for one file.
Nothing is downloaded.

### `truecode agents`, `truecode threads [--session ID] [--json]`

Lists subagent definitions, or renders persistent subagent thread trees.

### `truecode permissions [ACTION RESOURCE]`

Shows built-in default-deny rules plus `.truecode/permissions.toml`, or tests
one action/resource pair. Built-in defaults deny reading or editing secrets
and credentials, policy files and destructive shell/git commands.

### `truecode constraints`

Shows project rules in `.truecode/constraints.toml` and whether each is checked
mechanically or only restated as a reminder.

## Router, memory and code index

### `truecode route [--json] [--corpus] "<utterance>"`

Shows the conservative local router decision for a prompt:

```text
route    project-tools
reason   project-path — file or path mention; tools stay enabled
tools    enabled
model    needed
```

Three paths exist:

| Route | Meaning |
|---|---|
| `fast-path` | A clear TrueCode Pilot command matched the local grammar. No model is needed. |
| `direct-conversation` | Short social phrases, creative writing or general questions. A model answers without tool schemas. |
| `project-tools` | Everything else, and every prompt with project cues, code cues, tool history or hook/thread context. The model gets the full tool set. |

Stable reason codes: `fast-path-match`, `fast-path-ambiguous`, `direct-greeting`,
`direct-creative`, `direct-prefix`, `empty-prompt`, `prompt-too-long`,
`project-marker`, `project-path`, `project-context`, `code-cue`, `tool-history`,
`prompt-context`, `default-project`.

`--json` prints the decision as JSON. `--corpus` runs the built-in regression
corpus, prints `ok`/`FAIL` per row and exits `1` when any row drifts. Project
turns never drop tools; an unclear prompt keeps tools conservatively.

### `truecode memory <action> ...`

Governed memory with explicit scope, importance, decay, forget and export:

```bash
truecode memory list [--scope project|global]
truecode memory add "Use pnpm for the website" [--scope project|global] [--importance 1-5]
truecode memory forget <id-or-text> [--scope project|global]
truecode memory decay
truecode memory export [--format md|json] [--out memory.md]
truecode memory prompt
```

- **Scope:** `project` entries live in `.truecode/memory/governed.json`;
  `global` entries live in the per-device config directory.
- **Redaction:** secrets are redacted before an entry is stored; sensitive
  paths and credential files are refused.
- **Importance:** 1 (low) to 5 (high), default 3. One point decays per full 30
  idle days, minimum 1. Importance-1 entries unused for 180 days are pruned by
  `decay`.
- **Prompt:** non-empty memory is injected into the system prompt. `memory
  prompt` prints the exact section and which entries were skipped by the
  character budget.
- **Limits:** 400 entries per scope, 2 MiB store cap, 2,000 characters per
  entry.

In the TUI: `/memory`, `/memory prompt`, `/memory add <text>`, `/memory forget
<query>`, `/memory decay`, `/memory export`.

### `truecode index [QUERY] [--json] [--rebuild]`

Deterministic code-intelligence index without AI. Cached at
`.truecode/cache/code-index.json`.

- **Symbols:** line-based extraction for Rust, Go, Python, JavaScript,
  TypeScript and other supported source files (the same heuristic extractor as
  the repository map; not a compiler-grade parser).
- **Call graph:** heuristic edges when a symbol body references another symbol
  name in a call or path shape (`name(`, `name::`, `.name(`).
- **Test mapping:** test paths by naming convention, test files that reference
  source symbols, and inline tests in the same file.
- **Git ownership:** top authors and last change date per file from the newest
  250 non-merge commits. Missing git simply leaves this section empty.
- **Integration:** the index adds a compact section to the system prompt,
  contributes **Related tests** to `verify --changed`, and adds symbols,
  callers, tests and owners to `review`.

```bash
truecode index                  # summary counts
truecode index src/lib.rs       # symbols, callers, tests, owners for one file
truecode index router           # symbol search
truecode index --json           # machine-readable
truecode index --rebuild        # ignore the cache
```

Sensitive paths (`.env`, keys, credential stores) are never indexed.

## Fix rulebook

### `truecode fix [--dry-run] [--yes] [INSTRUCTION]`

Runs the project's detected checks. First the deterministic **fix rulebook**
maps common failures to whitelisted fixers:

| Rule id | Matches | Fixer |
|---|---|---|
| `fmt-diff` | formatter diff / format check failure | `cargo fmt --all`, `gofmt -w .` or `ruff format .` |
| `clippy-autofix` | clippy warnings or `clippy::` lints | `cargo clippy --fix --allow-dirty --allow-staged --workspace --all-targets` |
| `ruff-autofix` | ruff findings marked fixable | `ruff check --fix .` |
| `compiler-suggestion` | Rust compiler error with a `help:` suggestion | `cargo fix --allow-dirty --allow-staged --workspace --all-targets` |

The fixer runs once, the original checks are re-run, and the command reports
`Fixed deterministically ... No model call was needed.` when everything passes.
Only remaining failures go to the bounded model repair loop (`[repair]
attempts`, default 3).

- `--dry-run` prints the rulebook plan (matched fixers and which checks need
  the model) and changes nothing.
- Deterministic fixers change files, so headless runs need `--yes`; without it
  the plan is shown and the command exits `1`.
- Test failures, panics, unresolved names and lints without automatic fixes
  are never guessed at: they go to the model.
- Rules never parse commands from output; every fixer comes from a hard-coded
  whitelist.

## Local hub and MCP server

### `truecode hub [--port 8765] [--token TOKEN]`

Starts a local OpenAI-compatible HTTP endpoint on `127.0.0.1` only:

| Endpoint | Purpose |
|---|---|
| `GET /health` | Liveness, version, working directory and whether auth is on. |
| `GET /v1/models` | Catalogue plus the configured model and the `truecode` alias. |
| `POST /v1/chat/completions` | Chat completion, streaming (`"stream": true`) or single JSON response. |

- **Auth:** when `--token` (or `TRUECODE_HUB_TOKEN`) is set, every `/v1/*`
  request needs `Authorization: Bearer <token>`. The server never binds a
  non-loopback address.
- **Model routing:** `model` may be omitted, `truecode` (configured model), a
  `provider/model` id (switches provider when the prefix is a known provider),
  or a model id of the configured provider (for OpenRouter, local and custom
  servers).
- **Streaming:** server-sent events with `chat.completion.chunk` objects and a
  final `data: [DONE]`.
- **Scope:** provider routing and streams only. No shell, file or MCP tools are
  exposed by the HTTP endpoint. Keys stay in true-code's environment/keyring
  lookup and are never returned.
- **Limits:** tool/function messages are refused with a clear error; the hub
  does not run the agent loop.

```bash
truecode hub --port 8765 --token "$TRUECODE_HUB_TOKEN"
curl http://127.0.0.1:8765/v1/models -H "Authorization: Bearer $TRUECODE_HUB_TOKEN"
curl http://127.0.0.1:8765/v1/chat/completions \
  -H "Authorization: Bearer $TRUECODE_HUB_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"model":"truecode","messages":[{"role":"user","content":"hello"}],"stream":true}'
```

### `truecode mcp-server`

Read-only [Model Context Protocol](https://modelcontextprotocol.io) server over
stdio (newline-delimited JSON-RPC 2.0) for editors and other MCP clients.

Supported methods: `initialize`, `notifications/initialized`, `ping`,
`tools/list`, `tools/call`.

Exposed tools (read-only only): `read_file`, `list_dir`, `glob`, `grep`,
`repo_map`, `lsp_diagnostics`.

```json
{
  "mcpServers": {
    "true-code": {
      "command": "truecode",
      "args": ["-C", "/path/to/project", "mcp-server"]
    }
  }
}
```

Safety properties:

- The workspace boundary applies: paths outside the project root are refused.
- Built-in default-deny permission rules and `.truecode/permissions.toml`
  apply; a denied resource returns an error result.
- Secrets are redacted from output when `[security] redact_secrets` is on.
- Suspicious instruction-like output is wrapped by the prompt-injection guard.
- No shell, file edits, web fetch or MCP relay. Diagnostics go to stderr only;
  stdout carries protocol messages.

## Extensions and project files

| Command | What it does |
|---|---|
| `truecode init` | Writes a starter `.truecode/constraints.toml` (all rules commented out). |
| `truecode hooks [action] ...` | `list` (default), `test`, `add <name> --event <EVENT> --command '<cmd>' [--matcher REGEX] [--timeout SECS]`, `install <name> --template format|secret-gate|notify-stop` (template needs the `hook-templates` Lab enabled), `remove <name>`. Loads hooks from `.truecode/hooks.toml`, settings.json and plugins; `--global` targets the per-device settings.json. |
| `truecode mcp [action] ...` | `check` (default), `list`, `presets`, `install <preset>`, `add <name> --command <exe> [--arg <arg>]`, `remove <name>`, `enable <name>`, `disable <name>`; `--global` uses per-device settings.json. Every MCP tool call is confirmed before it runs. |
| `truecode skills [NAME] [--install SRC] [--remove NAME] [--init NAME] [--lint] [--global]` | List skills; `<NAME>` shows one; install from folder, file or git URL; remove, scaffold or lint. Skills are text only. |
| `truecode plugins [action] [source] [--name NAME] [--global]` | Overview (default), `list`, `install <folder|git-url> --name <name>`, `remove`, `scaffold`, `enable`, `disable`. |
| `truecode deploy [PROVIDER] [--dry-run]` | Detect deployment providers and render the plan without deploying. |

Project commands live in `.truecode/commands/<name>.md` (or
`.claude/commands/`) and become slash commands in the TUI.

## Labs and TrueCode Pilot

| Command | What it does |
|---|---|
| `truecode labs [list]` | All 51 opt-in Labs features with `[ON]`/`[off]`, active count and each feature's intervention. |
| `truecode labs enable\|disable <ID\|all> [--global]` | Opt in or out per project or per device. |
| `truecode labs manifest [json]` | Machine-readable capability manifest. |
| `truecode labs run <ID> [ARGS]` | Run one feature on demand. |
| `truecode pilot [--mode guide\|assist\|drive\|dry-run] [--json] <utterance>` | TrueCode Pilot deterministic fast path, safety gate and action ledger. `pilot repl`, `pilot modes`, `pilot replay <file>` also work. |

Labs features are experimental and off by default. `blood-scripts` runs
allowlisted `.blood` analyzers; `labs/blood` in this repository holds the Blood
reference checks used by development (`blood test --engine vm`).

## Configuration and environment

Precedence, lowest to highest: defaults → user config → project config →
environment → command-line flags. See the README and
[INSTALL.md](INSTALL.md) for every setting.

| Variable | Purpose |
|---|---|
| `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `DEEPSEEK_API_KEY`, `OPENROUTER_API_KEY`, `XAI_API_KEY`, `CUSTOM_API_KEY` | Provider keys. Environment wins over the OS keyring. Never put keys in project files. |
| `TRUE_CODE_MODEL` | Default model override; `--model` takes precedence. |
| `TRUECODE_HUB_TOKEN` | Bearer token for `truecode hub`. |
| `RUST_LOG` | Log filter for `-v`. |
| `TRUECODE_VAULT_PASSPHRASE` | Passphrase for the `artifact-vault` Lab. |
| `TRUECODE_INSTALL_DIR` | Target folder for the one-line installer scripts. |

## File locations

| Path | Content |
|---|---|
| User config | `~/.config/true-code/config.toml` on Unix; `%APPDATA%\true-code\config\config.toml` on Windows. Themes, settings, global memory and spend live in this config directory. |
| `.truecode/config.toml` | Project configuration. |
| `.truecode/permissions.toml` | Ordered permission rules (last match wins; default ask). |
| `.truecode/constraints.toml` | Project rules checked before changes and restated on every request. |
| `.truecode/sessions/<id>/events.jsonl` | Append-only session log (secrets redacted by default). |
| `.truecode/memory/graph.json` | Optional `episodic-memory` Lab graph. |
| `.truecode/memory/governed.json` | Governed memory (project scope). |
| `.truecode/flight/` | Flight recorder snapshots and attempt manifests. |
| `.truecode/cache/repo-map.json` | Cached repository map. |
| `.truecode/cache/code-index.json` | Cached deterministic code index. |
| `.truecode/reports/` | Proof reports written from the TUI. |
| `~/.config/true-code/` (or `%APPDATA%\true-code\config\`) | Global memory (`memory/governed.json`), custom themes, spend ledger and error log (`data_dir/errors.jsonl`). |

## See also

- [README](../README.md) — overview, install and configuration
- [INSTALL.md](INSTALL.md) — step-by-step install and troubleshooting
- [PILOT.md](PILOT.md) — TrueCode Pilot core and overlay preview
- [BACKLOG.md](BACKLOG.md) — living backlog and status
- [LABS.md](LABS.md) — Labs stance, safety model and feature guide
