# UX audit — broom and true-code (December 2026)

Status: review complete · 2026-12-31

Scope: the whole workspace — the **broom** repository at the workspace root and
the **true-code** repository in `true-code/`. The audit covered user journey,
human-centred design, UI design and UX design on every user-facing surface:
README and docs, TUI screens and key handling, CLI commands, desktop GUI,
design-system pages and marketing/website pages.

Method: static, line-level review of the source and documentation. No runtime,
emulator, contrast measurement or visual check was performed in this audit.
Findings are therefore behaviour-by-code, not measured usability. The broom
repository was **read-only** for this task: nothing in it was changed.

## Part 1 — broom

Summary: **0 Critical · 5 High · 12 Medium · 4 Low**. The engine and safety
model are strong; the weakest area is the desktop GUI layer over it. The full
findings with file:line evidence were recorded in the working notes; the
priority items are:

| # | Sev. | Finding | Recommendation |
|---|---|---|---|
| 1 | High | Live dashboard and Monitor views rewrite `innerHTML` every 2 s / 1.5 s, destroying focus, hover and text selection. | Patch only changed values, pause while focus is inside a stat, announce changes with `aria-live`. |
| 2 | High | Clean pre-selects everything, including aggressive tiers; the confirmation shows only a count. | Default to Safe/Quick only, never auto-select risky items, list items with size, risk and backup behaviour. |
| 3 | High | Confirmation dialogs have no focus management or ARIA wiring; nav lacks `aria-current`, toggles lack `aria-pressed`. | Proper dialog semantics, focus trap and restore, labels on checkbox columns. |
| 4 | High | Raw JSON dumps are the primary result UI for Monitor, Doctor security, Clean, uninstall, plans and more. | Human-readable result views with an optional raw disclosure; keep lists on screen. |
| 5 | High | Desktop parity gaps and misleading Settings: no Debloat view; TUI-only toggles do nothing in the desktop window; README claims are broader than the app. | Implement or label TUI-only features; group desktop-effective settings only. |
| 6–12 | Medium | Raw IDs in confirmations; scheduler/rule changes without confirmation; almost no keyboard navigation; desktop duplicates the design system and themes drift; dry-run OFF styled as an error; wrong Clean state text and selection reset; typed paths with no native picker. | See individual items in the notes; each is a small, local change. |
| 13–17 | Medium | Stale/contradictory versions and counts between README, site and TUI help; `Enter` confirms destructive TUI dialogs; foreign project files in the tree; leftover hunt unreachable; tiny type and no reduced-motion guard. | Make docs/counts single-sourced; `Y` only for danger; move unrelated files out; restore the leftover entry; honour reduced motion. |
| 18–21 | Low | Dead `sevClass` expressions; silent 300-row truncation; Report tab lacks a save button and labels; website theme buttons lack `aria-pressed` and prices are undated. | Explicit lookup maps and small form/accessibility fixes. |

Strengths worth keeping: the shared engine with a thin desktop adapter, the
analyze-first and dry-run model, quarantine plus exact-undo journal, consequence
dialogs, the TUI's `?` help / palette / empty states, the friendly missing-runtime
message, and the honest platform notes in the README.

## Part 2 — true-code

Summary: the audit found one High doc gap (the README linked a desktop section
that did not exist) and a set of desktop-UI behaviour bugs. All items below were
**fixed in this change** unless marked as accepted.

| # | Sev. | Finding | Status |
|---|---|---|---|
| 1 | High | README linked `#-desktop-app` with no such section; no desktop/design docs, ADR, changelog or install notes. | Fixed: README section, ADR 0016, CHANGELOG, INSTALL, this audit. |
| 2 | High | Approval and question key shortcuts were ignored while the composer still had focus; focus never moved into the dialog. | Fixed: focus moves to the dialog, `Y/A/N/Esc` and `1–9` work regardless of prior focus; Enter still never approves. |
| 3 | High | After storing a key on Providers, returning to Chat could stay stuck on "Connect a provider". | Fixed: key save and state refresh clear the onboarding state; pending model switches complete automatically. |
| 4 | Medium | `/theme` and `/model` changed the engine but not the UI. | Fixed: slash results with `theme_changed`/`model_changed` refresh state and models. |
| 5 | Medium | Session timeline missed `asked`, `answered`, `tool_completed`, `constraint_violated`, `compacted` and mislabelled approval decisions. | Fixed: all event kinds are labelled correctly. |
| 6 | Medium | "Edit in Rules" was a dead end for project notes (`TRUECODE.md`, `AGENTS.md`, `CLAUDE.md`). | Fixed: inline editor per note file in Skills & Commands. |
| 7 | Medium | Custom endpoint form fabricated `CUSTOM_API_KEY` over a configured key variable. | Fixed: field is empty and keeps the current variable unless filled. |
| 8 | Medium | Custom endpoint style list omitted `google`. | Fixed in both custom endpoint and project settings. |
| 9 | Medium | Overview learning summary always appended "0 to revisit". | Fixed. |
| 10 | Medium | Modals lacked focus handling; palette backdrop click did not close; mode badge was a clickable `<span>`. | Fixed: dialog focus, backdrop close, real `<button>` for mode. |
| 11 | Medium | "Use provider" silently wrote the project config and lost the choice when a key was missing. | Fixed: session-scoped switch, explicit "Save to project config", pending switch resumes after key save. |
| 12 | Low | Enter did not submit the API-key dialog. | Fixed. |
| 13 | Low | No desktop view of the resolved configuration (CLI `truecode config`). | Fixed: "Resolved configuration" card in Settings → Session & project. |
| 14 | Low | Theme swatches in Settings are hard-coded beyond the accent. | Accepted: `state.themes` exposes only the accent; neutral swatches are used as decoration. |
| 15 | Low | Colour picker stayed stale after resetting an override. | Fixed. |
| 16 | Low | "New session" from a non-chat page did not navigate to Chat. | Fixed. |
| 17 | Low | Context and cache meters only refreshed at run end. | Fixed: usage is merged per turn, then reconciled from the backend. |
| 18 | Low | Sessions view flashed "No sessions yet" while loading. | Fixed: loading state. |
| 19 | Low | Topbar cost warn/danger classes had no styles. | Fixed. |
| 20 | Low | Small CSS drift (`.tc-pill-list` undefined, unused rules, About logo ignoring logo style). | Fixed for the functional parts; About logo now follows logo style. |
| 21 | Low | README icon script reference did not mention the desktop icon generator. | Fixed in the Desktop app section. |
| 22 | Low | `design/index.html` is only reachable as a local file. | Accepted and documented; About links to the repository copy. |

Verified strengths: consistent safety model across TUI and GUI (no apply on
Enter, explicit approve/deny/allow/abort, broken rules first), strong information
architecture (every CLI/TUI area maps to a named page), a backend/frontend
contract that matches event, approval, proof, theme and session shapes, and
human-centred touches such as one-key learning answers with no gamification,
budget warnings before the hard stop and plain-language explanations on each
technical page.
