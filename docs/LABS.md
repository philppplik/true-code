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
