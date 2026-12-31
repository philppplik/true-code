# 0013 — Project context and the new tools

Status: accepted · 2026-12-31 · builds on [0011](0011-mcp-client.md) and [0012](0012-commands-and-hooks.md)

## Context

A harness that only knows the model's prompt is blind to the project. Three
kinds of context were missing: standing notes about how a repository wants to be
worked on, longer task-specific instructions that should not sit in every
request, and a place for the model to write down a multi-step plan. Two tool
gaps were also clear: the agent could not read a documentation page on the web,
and changing the same file in five places took five separate confirmation
prompts.

## Decision

**Project instructions are files at the project root.** `TRUECODE.md`, `AGENTS.md`
and `CLAUDE.md` are read in that order, clipped to 16 kB per file and 32 kB in
total, and appended to the system prompt after the rules. The names follow the
existing cross-tool conventions so repositories do not have to rename anything.
Only the project root is read: a repository may describe itself, not reach out of
its own directory.

**Skills are loaded on demand.** A skill is `.truecode/skills/<name>/SKILL.md`
with `name` and `description` front matter. Only the one-line descriptions sit
in the `skill` tool's schema; the body is returned when the model calls the tool.
This keeps twenty skills affordable in context. Skill bodies are plain text:
no scripts, no includes, no network.

**The plan is visible state.** The `todo` tool accepts the complete list
(`pending`, `in_progress`, `completed`, `cancelled`) and stores it on the shared
`ToolContext`. The agent emits `AgentEvent::Plan` so the TUI can show the list in
its sidebar and headless mode can print it. A plan is not project data; it is
never written to the workspace and needs no approval.

**Web fetch is confirmed per request.** `webfetch` returns readable text of a
public `http(s)` URL (scripts and styles removed, entities decoded, response
capped at 2 MB and 20k characters by default). `preview()` returns
`Effect::Fetch { url }`, which is an approval-gated effect like `Execute`: the
request leaves the machine. Local, private and link-local hosts — including the
cloud metadata range — and URLs with embedded credentials are refused. This is a
policy check, not a DNS-rebinding-proof sandbox, which is why the human sees the
exact URL first.

**`multi_edit` is one atomic diff.** Several exact replacements in one file apply
in order in memory; if any fails, nothing is written. One call, one diff, one
confirmation. This is the same matching rule as `patch`, with the edit index in
every error message.

## Consequences

Good: a repository can teach the harness its conventions in files that are
reviewed like any other file. Skills make large instruction sets affordable.
The plan and the proof panel are two sides of the same promise — the user can
see what the agent said it would do and what it actually did.

Bad: instruction files are restated on every request in full, so a bloated
`AGENTS.md` costs money every turn; the size caps limit the damage but not the
temptation. `webfetch` reads rendered text, not structure: tables and navigation
come through as flattened lines. A page behind JavaScript returns mostly nothing.

Not covered: skills cannot bundle resources or reference files, and there is no
user-level (global) skill or instruction directory yet. `multi_edit` accepts at
most 100 replacements per call.
