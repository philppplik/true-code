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
- `episodic-memory` — local redacted session memory graph under `.truecode/memory/`: decisions, files, errors and follow-ups from finished sessions feed a compact prompt section and query command. `truecode labs run episodic-memory [query <text>|record <session-file>|clear]`.
- `repo-map-focus` — ranks repository files for the current prompt or focus query using path/symbol matches, prior edits and git recency; the ranked map is injected into the system prompt when enabled. `truecode labs run repo-map-focus [query]`.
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
