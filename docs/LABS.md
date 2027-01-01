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

## Implemented top-25 Labs features

All 25 prioritized features are opt-in and listed by `truecode labs`. Enable one with `truecode labs enable <id>`, or all with `truecode labs enable all` (off by default). Some features integrate into existing commands; the rest run through `truecode labs run <id> [args]`.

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
