# Security Policy

## Supported versions

true-code is pre-1.0 and moves fast. The latest tagged release (`0.2.x`) and the
latest commit on `main` receive security fixes. There are no backports to older
releases.

## Reporting a vulnerability

Use GitHub's [private vulnerability reporting](https://github.com/philppplik/true-code/security/advisories/new).
Please do not open a public issue for a security problem.

Include what you did, what happened, and what you expected. A minimal
reproduction is worth more than a long description.

Expect an acknowledgement within a week. This is a small project — if the
timeline slips, that is capacity, not indifference.

**Never include an API key, token or session log in a report.** Session logs can
contain excerpts of your source code and, in some configurations, credentials.
Redact before sending, and rotate anything you may have exposed.

## Threat model

A coding agent runs untrusted input through a program that can write files and
execute commands. The threats we consider in scope:

| Threat | Why it matters here |
|---|---|
| **Prompt injection** | Repository contents, web pages and issue text are *untrusted data*. Text inside a file must never be able to act as an instruction. |
| **Credential exposure** | API keys must never reach a config file, a log, the session event log, or a crash report. |
| **Path traversal** | A tool call must not escape the project root, including via symlinks. |
| **SSRF via fetch** | `webfetch` must not be able to reach the local network or cloud metadata. Local, private and link-local hosts are refused, and every request is confirmed first. |
| **Destructive commands** | Irreversible operations require a human decision, in every mode. |
| **Supply chain** | Dependencies are scanned on every push; releases are built by GitHub Actions with build provenance and a SHA-256 checksum list. |
| **Update hijack** | `truecode update --yes` refuses any file whose SHA-256 does not match the release's `SHA256SUMS.txt`, and leaves the installed binary untouched on failure. |

Out of scope: attacks that require an attacker to already control your machine
or your shell environment.

## Design commitments

These are architectural, not aspirational — a change that breaks one of them
will not be merged:

- `unsafe_code = "forbid"` across the workspace.
- API keys are read from the environment or the OS keyring, never from a file
  true-code writes.
- Nothing is written to your project without you seeing it first.
- Destructive operations are never auto-approved, including in unattended modes;
  `--yes` still refuses a change that breaks a project rule.
- Every MCP tool call and every web fetch is confirmed by a human.
- Hooks and project commands are visible before they run (`truecode hooks`), and
  commands are text substitution only — never shell execution.

## Repository controls

- Dependabot alerts, security updates and grouped dependency PRs.
- CodeQL analysis for Rust on every push, pull request and weekly.
- Dependency review on every pull request.
- Secret scanning and push protection; private vulnerability reporting.
- Required CI checks and review on `main`; no force pushes, no direct pushes.
