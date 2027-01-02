# true-code Labs

true-code Labs is the home for experimental features. Labs features are opt-in, off by default, and may change or disappear without notice. They exist so new ideas can be built and tested early without weakening the stable defaults of true-code.

## Our stance on Blood

- **Blood is early pre-alpha.** It is very young, may be unstable, and may be unsafe: its cryptography and TLS are unaudited, and it makes no backward-compatibility promises before 1.0.
- **We do not limit our development because of that.** We do not shy away from young software. We adapt early, accept the churn, and aim to be first to build useful things with it.
- **Labs is where uncertainty lives.** true-code Labs contains features that may not be suitable for production work because of instability, missing guarantees, or open questions.
- **Labs is opted out by default.** Nothing in Labs runs unless you explicitly enable it. A fresh install has no Labs features active.
- **Labs is visible.** Labs features are labelled as experimental in the CLI, TUI, and docs. They can be enabled or disabled per project or per device.
- **Labs is not a security boundary.** Enabling a Labs feature does not bypass permission rules, approval prompts, secret redaction, or workspace boundaries. Review experimental code and configuration before you enable it.

## Enabling Labs features

Labs features can be enabled in either configuration format.

In `.truecode/config.toml`:

```toml
[labs]
enabled = ["blood"]
warn = true
```

In project `.truecode/settings.json`, or in the global `settings.json` (platform configuration directory):

```json
{
  "labs": {
    "enabled": ["blood"],
    "warn": true
  }
}
```

Precedence follows the normal settings layering: project settings override global settings for the same key, and explicit opt-in lists are merged. `truecode config` and `truecode labs` show the resolved state. Unknown or unimplemented feature IDs are rejected rather than stored silently.

CLI examples:

```sh
truecode labs                              # list available Labs features and status
truecode labs enable blood                 # write project settings
truecode labs enable blood --global        # write global settings
truecode labs disable blood                # remove the project opt-in
truecode labs disable blood --global       # remove the global opt-in
```

`warn = true` (the default) prints a short experimental-feature notice when a session starts with Labs features enabled and reports Labs state in `truecode doctor`.

## Seeing what is active and what it changes

Labs is visible in all three surfaces:

- **`truecode labs`** marks every feature `[ON]` or `[off]`, prints the active count (`Active in this project: N of 51`), and lists each active feature with its **Agent intervention**. The same intervention line is shown for every feature, and `truecode labs manifest [json]` adds an `intervention` field per feature.
- **TUI sidebar** shows a `labs` line such as `2/51: focus-mode, split-diff` (or `0/51 active`). An active feature is never invisible while it changes the session.
- **TUI `/labs`** prints the active features first, each with its agent intervention, followed by the full on/off catalogue.

"Agent intervention" states where a feature reaches into a running session. "No agent-loop hook" means the feature only runs when its command is invoked; it does not change prompts, tools or tool calls by itself.

| Feature | Intervention while a session is running |
| --- | --- |
| `accessible-mode` | Changes TUI rendering only; keeps glyphs ASCII, labels textual and motion off. |
| `agent-replay` | Records or replays model turns only in replay runs; normal sessions are unchanged. |
| `approval-queue` | Queues pending approvals with grouped context; every effectful call still needs its own decision. |
| `artifact-vault` | No agent-loop hook; encrypts or decrypts files only when `labs run artifact-vault` is invoked. |
| `blood` | Adds the `blood` tool to full-mode tool lists and runs local Blood verbs through normal approval. |
| `blood-probe` | Read-only CLI probe; never adds tools or runs Blood verbs in the agent loop. |
| `blood-scripts` | Runs explicitly listed read-only `.truecode/labs/*.blood` analyzers on demand; no automatic agent calls. |
| `ci-triage` | No agent-loop hook; maps CI log failures to file:line only when invoked with `labs run ci-triage`. |
| `claude-hook-bridge` | Translates and previews Claude hook JSON on demand; hook execution still uses configured true-code hooks. |
| `context-checkpoints` | Writes structured goal, constraint and changed-file checkpoints and injects them during compaction. |
| `cost-heatbar` | Adds the per-turn cost strip and `F5` budget editor to the TUI; never changes limits automatically. |
| `deps-diff` | No agent-loop hook; summarizes lockfile changes only through `labs run deps-diff`. |
| `deploy-canary` | Appends a canary plan to `deploy` runs; production steps still need full mode and explicit approval. |
| `diff-summary` | No automatic hook; reports changed files and touched symbols when `labs run diff-summary` is called. |
| `docker-preflight` | No agent-loop hook; performs static Dockerfile checks only through `labs run docker-preflight`. |
| `episodic-memory` | Records redacted session entities after a run and injects a capped memory section into the system prompt. |
| `error-drawer` | Adds `F9`/`/errors` triage in the TUI; retry still needs approval and budget. |
| `extension-inspector` | Read-only extension summary; never executes hook, MCP or plugin commands. |
| `focus-mode` | Dims transcript history in the TUI while keeping approvals and proof visible. |
| `format-changed` | Plans or applies local formatters to changed files only when `labs run format-changed [apply]` is called. |
| `hook-debugger` | Explains and replays configured hooks on demand; never executes matched tools. |
| `hook-templates` | Installs reviewed hook templates into project config on an explicit CLI command. |
| `labs-manifest` | No agent-loop hook; enables `truecode labs manifest` and tool-facing feature metadata. |
| `mcp-catalog` | No agent-loop hook; lists MCP presets and trust notes on demand. |
| `mcp-firewall` | Enforces per-server MCP tool allowlists, effect classes, argument limits and identity pins before every MCP call. |
| `net-ledger` | Records redacted fetch, hook, MCP and deploy destinations to a local JSONL ledger. |
| `negotiation-round` | No automatic agent-loop hook; plans and records bounded builder/reviewer rounds on demand. |
| `plugin-preview` | Read-only static preview of a plugin before installation; never activates it. |
| `plugin-trust` | Warns about unsigned or changed plugins on install and verifies signatures through `labs run plugin-trust`. |
| `policy-guard` | Baselines permission and settings files, escalates weakened-policy edits to explicit confirmation and reports drift. |
| `prompt-compat` | Read-only report on Claude and agent instruction compatibility; never rewrites files. |
| `prompt-playground` | Renders the final prompt and context locally with secrets redacted and no provider call. |
| `prompt-shield` | Adds a caution note and UI notice when tool output resembles instruction injection near secrets or URLs. |
| `proof-timeline` | Adds `F7`/`/timeline` read-only proof timeline in the TUI; never re-executes commands. |
| `release-notes` | Draft only from git history; never tags, publishes or changes the repository. |
| `repo-map-focus` | Ranks and prunes repository-map entries and injects a capped ranked map section into the system prompt. |
| `rollback-timeline` | Lists checkpoints, diffs, commands, failures and approvals; restore needs explicit confirmation. |
| `sandbox-profiles` | Adds optional shell `profile` input enforced by deny-by-default allowlists and OS sandbox wrapping. |
| `secret-gate` | Scans staged or worktree diffs and blocks `git commit` and `deploy` runs that contain credentials. |
| `skill-linter` | Read-only checks of skill frontmatter, descriptions and includes; never edits skills. |
| `split-diff` | Adds `/diff-review` hunk decisions in the TUI; rejected hunks stay unapplied and accepted ones create checkpoints. |
| `task-recipes` | Runs portable recipe steps on demand; recipes never grant permissions or skip approval. |
| `thread-budget` | Adds shared token and cost ceilings to thread trees; refuses over-budget completions. |
| `thread-mailbox` | Stores typed thread messages and shows inbox digests; size and depth caps apply. |
| `tool-hints` | Adds a system-prompt note preferring dedicated read/edit tools over shell without changing permissions. |
| `transcript-minimap` | Adds the right-edge minimap and `Ctrl+Up/Down` jumps to the TUI; read-only. |
| `tripwire` | Forces explicit confirmation for edits to `.env`, SSH keys, credentials, CI workflows and policy files. |
| `watch-budget` | Runs a selected check command with debounce and hard run/cost budgets on demand; stops on budget. |
| `workflow-palette` | Adds `Ctrl+P` fuzzy actions in the TUI; destructive entries still need confirmation. |
| `worktree-switcher` | Adds the TUI worktree panel and `F10` switch; switching never creates or removes worktrees. |
| `worktree-task` | Creates and cleans up task worktrees on explicit commands; branches are never deleted automatically. |

## Current Labs features

### `blood`

Experimental integration with the local Blood toolchain.

- Exposes a `blood` tool that can run `blood version`, `blood check`, `blood lint`, `blood test`, and `blood guide`.
- Requires a local `blood` installation on `PATH` (or `BLOOD_BIN`). Nothing is downloaded or installed automatically.
- The tool executes local compiler processes, so it is only offered in full permission mode and every call still goes through approval and permission rules.
- Output is bounded and secret redaction still applies before output returns to the model.
- Treat the integration as unstable: Blood's CLI and output can change between pre-alpha releases.

## Core features that are not Labs-gated

Persistent subagent threads, read-only and write subagents, the orchestrator agent, project/global `.truecode/` settings, hooks, MCP servers, plugins, skills, and Git/deploy tools are core features. They are off-by-default only in the sense that a user must configure or invoke them; they do not require the Labs opt-in.

## Safety model

1. **Off by default.** Labs features require an explicit `enabled` entry.
2. **Explicit opt-in.** Project and device opt-ins are visible and removable with `truecode labs`.
3. **Existing guardrails still apply.** Permission rules (including `deny`), approval prompts, constraints, workspace boundaries, full-mode requirements, and secret redaction are unchanged.
4. **No automatic downloads.** Labs features never fetch toolchains, binaries, or plugins on their own. Users install tools themselves.
5. **Clear labels.** Experimental behaviour is marked in help text, command output, and documentation.
6. **Review before opting in.** Labs features may execute experimental software with your privileges. Read the code and configuration first.

## Implemented Labs features (all 50 ideas + Blood)

All 51 features are opt-in and listed by `truecode labs`. Enable one with `truecode labs enable <id>`, or all with `truecode labs enable all` (off by default). Some features integrate into existing commands; the rest run through `truecode labs run <id> [args]`. The first section covers the original top 25; the second section covers the remaining 25 ideas added in v0.6.0.

Security and guardrails:

- `secret-gate` — scans staged and working diffs for credential patterns and high-entropy tokens. Blocks `git commit` and real `deploy` runs when enabled; never prints the secret value. Run manually with `truecode labs run secret-gate staged` or `... worktree`.
- `tripwire` — edits to `.env*`, SSH keys, credential files, `secrets/`, CI workflows, key material and policy/settings files always require explicit confirmation, even with an allow rule or session approval. Deny rules still win.
- `policy-guard` — records a baseline fingerprint of permission/settings files and reports weakened deny/allow counts. `truecode labs run policy-guard accept` updates the baseline explicitly.
- `prompt-shield` — appends a caution note and a UI notice when tool output contains instruction-like text near secrets or external URLs.
- `net-ledger` — local JSONL ledger at `.truecode/network-ledger.jsonl` for fetch, hook, MCP and deploy destinations, with credentials and query strings stripped. `truecode labs run net-ledger [clear]`.

Extension and prompt safety:

- `hook-debugger` — `truecode hooks test` explains exit codes (0 pass, 2 refuse where supported, non-zero fail) and validates Claude-style JSON decisions.
- `hook-templates` — `truecode hooks add <name> --template format|secret-gate|notify-stop` installs reviewed templates; the exact command is printed first.
- `skill-linter` — `truecode skills --lint [name]` checks frontmatter, descriptions, unsupported fields and include syntax and shows a prompt preview without editing.
- `extension-inspector` — `truecode plugins explain [filter]` lists settings layers, hooks, MCP, skills, agents and shadow order without executing anything.
- `plugin-preview` — `truecode plugins preview <folder>` statically lists commands, agents, skills, hook count and MCP launchers before installation.
- `mcp-catalog` — `truecode mcp explain <preset>` and `truecode mcp presets` show capabilities, required env names, risk class and trust notes; install never downloads.
- `prompt-compat` — `truecode labs run prompt-compat` reports unsupported placeholders, tool syntax and imports in Claude/agent instruction files.
- `labs-manifest` — `truecode labs manifest [json]` emits the experimental feature manifest with enabled state, required mode and warnings.
- `prompt-playground` — `truecode labs run prompt-playground` renders prompt/context sections locally with secrets redacted and no provider call.
- `tool-hints` — adds a short note preferring dedicated read/edit tools over shell without expanding permissions.

Delivery, dependency and container helpers (read-only or plan by default):

- `deploy-canary` — canary plan (preview, smoke, production, rollback target) printed by `truecode deploy` and `truecode labs run deploy-canary [provider]`.
- `release-notes` — draft notes from git history since a tag with changed files and a verification reminder; never tags or publishes.
- `ci-triage` — maps CI log failure headlines to `file:line` locations: `truecode labs run ci-triage <log>`.
- `format-changed` — detects rustfmt, prettier, black, gofmt and Blood formatters for changed files; plan by default, `apply` runs them.
- `deps-diff` — summarizes Cargo.lock/npm/pnpm/yarn changes and flags new Cargo sources, git URLs and install scripts.
- `docker-preflight` — static Dockerfile checks for unpinned images, remote ADD, baked secrets, non-root USER, multi-stage hints and `.dockerignore` coverage.
- `diff-summary` — changes per file plus touched Rust-like symbols: `truecode labs run diff-summary [base]`.
- `blood-probe` — read-only probe of local Blood manifests and `blood --version`; reports supported fixed verbs and never downloads tools.

Threads:

- `thread-budget` — optional shared token/cost ceiling on a thread tree; children inherit the parent's remaining budget, `complete` refuses overspending, and `truecode labs run thread-budget` shows the snapshot.
- `thread-mailbox` — typed thread messages plus unread/open-question mailbox digest; `truecode labs run thread-mailbox` prints it for the newest tree.

## Second-wave Labs features (v0.6.0)

These 25 features complete `docs/LABS-IDEAS.md`. They are off by default, listed by `truecode labs`, and keep the same safety rules: permissions, approvals, workspace boundaries and secret redaction are never bypassed.

### MCP and supply chain

- `mcp-firewall` — per-server MCP policy in `.truecode/mcp-firewall.toml`: `allow` (supports `*` suffix), optional `deny`, `effects` (read/write/execute/fetch), `max_args_bytes`, `max_string_chars`, `max_depth`, `max_items`, and `pinned_identity`. Server identity is a SHA-256 hash of command, args and env names (never secret values). Servers without a policy and tools not on the allowlist are denied before execution; every MCP call still asks approval. `truecode labs run mcp-firewall check [server] [tool] [args-json]` and `mcp list` checks policy compatibility. With the Lab enabled, connect fails closed if the policy file is missing or invalid.
- `plugin-trust` — Ed25519 plugin signing and provenance: `labs run plugin-trust keygen|sign|verify|trust|report [path] [name] [key-id]`. The manifest digest excludes the signature file; unsigned plugins require explicit acceptance, changed manifests require re-trust, and a changed signing key or source is flagged. `truecode plugins install` prints a warning when the Lab is enabled.
- `artifact-vault` — TCVAULT1 format using ChaCha20-Poly1305 with Argon2id key derivation. `TRUECODE_VAULT_PASSPHRASE=... truecode labs run artifact-vault encrypt <in> <out.tcvault>` and `decrypt <in.tcvault> <out>`. Passphrases are never written to disk; tampered ciphertext fails authentication. Metadata provider name and purpose are placeholders until real callers are wired.
- `claude-hook-bridge` — translates and previews Claude-compatible hook JSON decisions (exit codes, allow/deny, updated input) for true-code events: `truecode labs run claude-hook-bridge translate|preview <config> [event]`.
- `blood-scripts` — allowlisted Blood script analyzers with bounded stdin/stdout, timeouts and explicit trust; `truecode labs run blood-scripts list|plan|run <analyzer> [file]`. Never downloads or installs anything.
- `sandbox-profiles` — `.truecode/shell-profiles.toml` defines named shell profiles with deny-by-default command allowlists and optional OS sandbox wrapping (`bwrap`, `sandbox-exec`). The shell tool accepts an optional `profile` input; unknown profiles or missing sandbox binaries are refused. `truecode labs run sandbox-profiles [name]` lists profiles or validates one.

### Agent, context and replay

- `agent-replay` — deterministic replay provider with recorded fixtures; records model turns and tool calls for a session without performing real writes. `truecode labs run agent-replay record <session-id>` and `show <session-id>`; `tc_agent::replay::ReplayProvider` drives scripted provider streams for tests.
- `episodic-memory` — local redacted session memory graph under `.truecode/memory/`: decisions, files, errors and follow-ups from finished sessions feed a compact prompt section and query command. `truecode labs run episodic-memory [query <text>|record <session-file>|clear]`. The graph is capped at 400 entities and 512 KiB, the injected prompt section at 1,400 characters, and recording reads at most the newest 8 MiB / 50,000 lines of a session log. Lines with credentials or private-key material and sensitive paths (`.env`, `secrets/`, SSH keys, CI workflows) are skipped entirely rather than stored.
- `repo-map-focus` — ranks repository files for the current prompt or focus query using path/symbol matches, prior edits and git recency; the ranked map is injected into the system prompt when enabled, capped at 4,000 characters. Usage tracking is capped at 2,000 paths and 256 KiB, and sensitive paths are never ranked or stored. `truecode labs run repo-map-focus [query]`.
- `context-checkpoints` — structured checkpoints (goal, constraints, changed files, open threads, observed checks, diff against the previous checkpoint) saved under `.truecode/checkpoints/context.md` and injected with compaction summaries. `truecode labs run context-checkpoints show|build`.
- `negotiation-round` — bounded multi-agent negotiation plan and evidence-required decision records; `truecode labs run negotiation-round <plan>`.
- `rollback-timeline` — unified timeline of checkpoints, diffs, commands, failures and approvals; `truecode labs run rollback-timeline list|show <seq>` and `restore <seq>` restores files from a checkpoint after a `y/N` confirmation.

### Delivery and workflows

- `split-diff` — parses unified diffs into hunks, renders side-by-side columns, summarizes remaining risk and applies only accepted hunks; rejected hunks stay unapplied. `truecode labs run split-diff [show <patch>|apply <patch> <accept-list>]`; TUI `/diff-review`.
- `worktree-task` — managed task worktrees under `.truecode/worktrees/<slug>` on `task/<slug>` branches: `start`, `list`, `finish <slug>` (keeps the branch and prints merge hints; never force-deletes).
- `worktree-switcher` — visual worktree list and selection in the TUI (`/worktrees`) and via `labs run worktree-switcher`.
- `watch-budget` — watch mode with debounce, maximum verification runs and a cost budget; stops when the budget is exhausted. `truecode labs run watch-budget run <max-runs> <max-cost-usd> <command...>` (also works under `labs run watch-budget <max-runs> <max-cost-usd> <command...>`).
- `task-recipes` — portable TOML recipes under `.truecode/recipes/<name>.toml` with parameters, prompts, tool-subset validation and forbidden-tool checks: `truecode labs run task-recipes list|show|validate|run <name> [key=value...]`.
- `approval-queue` — groups pending approvals by task/session with shared decision controls; TUI queue and `truecode labs run approval-queue`.
- `error-drawer` — extracts the first error, bounded deduplicated `file:line` locations and a headline for inline display: `truecode labs run error-drawer <text>` and TUI `/errors`.

### TUI and orientation

- `transcript-minimap` — right-edge markers for turns, edits, failures and pending approvals; `/minimap` toggles it.
- `proof-timeline` — interactive proof event timeline; `/timeline` in the TUI and `truecode labs run proof-timeline`.
- `workflow-palette` — fuzzy palette (`Ctrl+P`) over built-in slash commands, custom commands, plugins and Labs actions with key hints; destructive entries still require confirmation. `truecode labs run workflow-palette <query>` lists matches.
- `focus-mode` — `/focus` hides secondary panels for a distraction-free session.
- `cost-heatbar` — session cost heat bar in the status area; `truecode labs run cost-heatbar` prints projected hot spots.
- `accessible-mode` — `/accessible` toggles high-contrast labels and plain-text markers.

## Live settings

In the TUI, `/settings` opens eleven tabs. Changes to **Models**, **Context**, **LSP**, **Security** and **Repair** are written to the user config and also applied immediately to the running agent session (`Agent::apply_live_settings`): provider/model routing is rebuilt, the repository-map section refreshes, LSP enable/timeout, secret redaction and repair attempt limits update in place. No restart is needed. The remaining tabs operate on session or UI state directly.
