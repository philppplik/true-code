# true-code Labs: 50 candidate ideas

These are 50 precise, stringent candidate Labs ideas for true-code. They are evaluated for human UI/UX, AI/agent UX, security, technical depth, compatibility, intuitiveness, and safety. Each idea is grouped into one of five categories of ten. "Blood leverage" explains whether a fast prototype in Blood is suitable, or whether the idea should stay in Rust because of trust, portability, or integration constraints. All ideas are off by default and must obey the existing permission, approval, and redaction model.

## A. Human UI/UX inside the terminal

1. **LAB-A01: Transcript minimap**
   - Category: Human UI/UX.
   - Problem: Long sessions are hard to navigate when only a scrollbar shows position.
   - Mechanism: Collapsible right-edge minimap keyed to turns, files changed, failures, and pending approvals; click or key-jump between markers.
   - Value: Faster orientation and review of long runs.
   - Guardrail: Read-only view; no extra model calls.
   - Blood leverage: No. TUI state and rendering belong in Rust.

2. **LAB-A02: Split diff review with inline decisions**
   - Category: Human UI/UX.
   - Problem: File-by-file approval hides cross-file context and makes partial acceptance slow.
   - Mechanism: Side-by-side diff pane with per-hunk accept/reject and a summary of remaining risk.
   - Value: Better review quality and fewer blind approvals.
   - Guardrail: Decisions still produce checkpoints; rejected hunks stay unapplied.
   - Blood leverage: No. Deep ratatui integration belongs in Rust.

3. **LAB-A03: Command palette for workflows**
   - Category: Human UI/UX.
   - Problem: Users forget slash commands and multi-step sequences.
   - Mechanism: Fuzzy palette that lists built-in, user command, plugin, and Labs actions with descriptions and key hints.
   - Value: Discoverability without memorising commands.
   - Guardrail: Palette cannot bypass approvals; destructive entries need confirmation.
   - Blood leverage: Yes (prototype): a Blood ranking script is fast to test; shipping belongs in Rust.

4. **LAB-A04: Interactive proof timeline**
   - Category: Human UI/UX.
   - Problem: Proof evidence is shown as a flat panel, losing the order of edits, checks, and diagnostics.
   - Mechanism: Vertical timeline where selecting an event reveals the associated diff, command output, or LSP diagnostic.
   - Value: Makes causality visible during post-run review.
   - Guardrail: Timeline reads session data only and never re-executes commands.
   - Blood leverage: No. Needs live TUI and session-store integration.

5. **LAB-A05: Theme-aware focus mode**
   - Category: Human UI/UX.
   - Problem: Dense tool output competes with the current question and pending decision.
   - Mechanism: Focus mode dims transcript history and keeps only the active prompt, pending approval, and last proof summary visible.
   - Value: Reduces decision fatigue during approvals.
   - Guardrail: Never hides a pending approval or safety warning.
   - Blood leverage: No. Terminal layout and theme state belong in Rust.

6. **LAB-A06: Session cost heat bar**
   - Category: Human UI/UX.
   - Problem: Users notice budget pressure only at the warning threshold.
   - Mechanism: Per-turn cost strip beside the transcript with projected spend at the current rate and a one-key budget editor.
   - Value: Spend awareness before limits are hit.
   - Guardrail: Projection is labelled as an estimate and never changes limits automatically.
   - Blood leverage: Yes (prototype): Blood can compute projections quickly; durable UI logic stays Rust.

7. **LAB-A07: Approval queue with bulk context**
   - Category: Human UI/UX.
   - Problem: Multiple pending tool calls arrive one at a time and lose their relationship to one plan.
   - Mechanism: Queue view that groups approvals by task, shows dependency order, and allows approve/deny one by one.
   - Value: Coherent decisions instead of reflex prompts.
   - Guardrail: No bulk approve-all button for write or execute effects.
   - Blood leverage: No. Agent loop and TUI coupling belongs in Rust.

8. **LAB-A08: Visual worktree switcher**
   - Category: Human UI/UX.
   - Problem: Parallel tasks across Git worktrees require manual path switching.
   - Mechanism: Panel listing worktrees with branch, dirty state, session cost, and last activity; switch context without leaving the TUI.
   - Value: Makes parallel exploration usable by humans.
   - Guardrail: Creating or removing worktrees still uses the Git tool and approval.
   - Blood leverage: Partial. A Blood prototype could format worktree status; state handling stays Rust.

9. **LAB-A09: Accessible high-contrast and screen-reader mode**
   - Category: Human UI/UX.
   - Problem: Colour-only status and dense glyph layouts exclude some users.
   - Mechanism: Text-labelled status tokens, optional ASCII-only glyph set, reduced motion, and stable linear output mode.
   - Value: Better accessibility and scriptable transcripts.
   - Guardrail: Purely presentational; never changes agent permissions.
   - Blood leverage: No. Theme and renderer integration belong in Rust.

10. **LAB-A10: Inline error explanation drawer**
    - Category: Human UI/UX.
    - Problem: Compiler and test failures are long, and users must leave the transcript to triage them.
    - Mechanism: Selecting a failing check opens a structured drawer with first error, likely file/line, related LSP diagnostic, and retry action.
    - Value: Faster recovery from failures.
    - Guardrail: Retry action asks for approval and budget confirmation.
    - Blood leverage: Partial. Parsing experiments can be prototyped in Blood; UI and command execution stay Rust.

## B. AI/agent UX and context engineering

11. **LAB-B01: Thread-aware context budgeter**
    - Category: AI/agent UX.
    - Problem: Deep subagent trees can spend context and money without a clear owner.
    - Mechanism: Allocate token and cost budgets per thread, show remaining budget in thread metadata, and stop a child at its ceiling.
    - Value: Predictable multi-agent runs.
    - Guardrail: Child budgets never exceed the parent's remaining budget.
    - Blood leverage: Partial. A Blood budget simulator could validate policies; enforcement stays Rust.

12. **LAB-B02: Episodic session memory graph**
    - Category: AI/agent UX.
    - Problem: Useful decisions and file insights disappear after a session ends.
    - Mechanism: Local graph of entities (files, modules, decisions, unresolved questions) extracted from sessions, queried by a read-only memory tool.
    - Value: Faster re-onboarding across sessions without dumping whole transcripts.
    - Guardrail: Opt-in per project; redact secrets before storage; easy delete command.
    - Blood leverage: Yes (prototype): Blood is well suited to fast extraction and graph indexing experiments; persistence and redaction stay Rust.

13. **LAB-B03: Semantic diff summaries**
    - Category: AI/agent UX.
    - Problem: Raw diffs show lines, not intent or behavioural impact.
    - Mechanism: Generate a structured summary per changed symbol (added, removed, behaviour risk) alongside the proof panel.
    - Value: Better model and human comprehension of large changes.
    - Guardrail: Summaries are advisory and never replace actual checks.
    - Blood leverage: Yes (prototype): Blood is a fast fit for an experimental diff classifier; stable integration stays Rust.

14. **LAB-B04: Multi-agent negotiation round**
    - Category: AI/agent UX.
    - Problem: A single reviewer can miss trade-offs that two specialised agents would surface.
    - Mechanism: Bounded debate between `builder` and `reviewer` threads with a fixed message budget and an orchestrator decision record.
    - Value: Higher-quality decisions on risky changes.
    - Guardrail: Hard limits on rounds, cost, and thread depth; orchestrator must cite evidence.
    - Blood leverage: No. Agent lifecycle, budgets, and transcripts belong in Rust.

15. **LAB-B05: Deterministic agent replay**
    - Category: AI/agent UX.
    - Problem: Reproducing a surprising agent run is hard after model or tool changes.
    - Mechanism: Record normalized request/response fixtures and tool effects, then replay against a stub provider to inspect decisions.
    - Value: Debugging and regression testing of prompts and tools.
    - Guardrail: Replay never executes real writes or shell commands by default.
    - Blood leverage: Yes (prototype): Blood can validate replay fixtures quickly; harness integration stays Rust.

16. **LAB-B06: Progressive repo-map specialisation**
    - Category: AI/agent UX.
    - Problem: A static repository map becomes noisy in large or polyglot repositories.
    - Mechanism: Track which map entries were actually useful in successful tasks and expand or prune subgraphs on demand.
    - Value: Smaller prompts and better retrieval.
    - Guardrail: Local-only ranking; no source content leaves the machine unless already sent to the provider.
    - Blood leverage: Yes (prototype): Blood's fast incremental checks suit ranking experiments; cache and prompt integration stay Rust.

17. **LAB-B07: Context compression checkpoints**
    - Category: AI/agent UX.
    - Problem: Compaction can silently drop constraints, decisions, or open threads.
    - Mechanism: Structured checkpoint with required sections (goal, constraints, changed files, open threads, verified checks) and a diff against the previous checkpoint.
    - Value: Safer long sessions and resumable work.
    - Guardrail: Model cannot mark a check verified unless the harness observed it.
    - Blood leverage: No. Session format and proof data belong in Rust.

18. **LAB-B08: Ask-the-thread mailbox**
    - Category: AI/agent UX.
    - Problem: Subagents need clarification from siblings without restarting the whole task.
    - Mechanism: Persistent inbox with typed messages (`question`, `answer`, `note`, `result`) and an orchestrator digest of unanswered questions.
    - Value: Real collaboration between subthreads.
    - Guardrail: Message size and thread depth caps; all messages redacted and logged.
    - Blood leverage: No. Thread state and routing belong in Rust.

19. **LAB-B09: Tool-choice confidence hints**
    - Category: AI/agent UX.
    - Problem: Models sometimes pick shell when a safer dedicated tool exists.
    - Mechanism: A short system note and tool descriptions that rank dedicated read/edit tools above shell for common actions; telemetry shows repeated wrong choices.
    - Value: Fewer risky shell calls and lower token use.
    - Guardrail: Hints never expand permissions or disable shell.
    - Blood leverage: No. Prompt and tool schema integration belong in Rust.

20. **LAB-B10: Prompt-fragment playground**
    - Category: AI/agent UX.
    - Problem: Testing custom instructions, skills, and command prompts is slow and ad hoc.
    - Mechanism: Local command that renders the final system prompt and context sections for a given setup without calling a provider.
    - Value: Makes prompt composition transparent and debuggable.
    - Guardrail: Read-only rendering; secrets are redacted in output.
    - Blood leverage: Yes (prototype): Blood can render prompt diffs quickly; shipping belongs in Rust.

## C. Security, privacy and safety

21. **LAB-C01: Secret-leak gate for commits and deploys**
    - Category: Security.
    - Problem: A model may stage a key that appears in a log or config.
    - Mechanism: Pre-commit and pre-deploy scan of the exact staged diff/content using redaction patterns plus entropy checks; blocks with file and line.
    - Value: Prevents credential leaks before publication.
    - Guardrail: Blocking is local and deterministic; findings never include the secret value.
    - Blood leverage: Yes (prototype): fast regex/entropy scans suit a Blood prototype; the enforcing hook stays Rust.

22. **LAB-C02: Sandboxed shell profiles**
    - Category: Security.
    - Problem: Approval fatigue makes broad shell access risky.
    - Mechanism: Named shell profiles (read-only commands, build/test allowlist, network denied) backed by OS sandboxing where available.
    - Value: Safer unattended and semi-attended runs.
    - Guardrail: Deny by default; no silent fallback if sandbox setup fails.
    - Blood leverage: No. OS-specific enforcement and trust boundaries belong in Rust.

23. **LAB-C03: MCP capability firewall**
    - Category: Security.
    - Problem: An MCP server exposes tools whose side effects are not obvious from names.
    - Mechanism: Per-server tool allowlist, effect classification, argument limits, and explicit approval for write/execute/fetch tools.
    - Value: Limits damage from a compromised or buggy MCP server.
    - Guardrail: Unknown tools are denied until reviewed; server identity is pinned by command hash.
    - Blood leverage: Yes (prototype): a Blood classifier can review tool manifests quickly; enforcement stays Rust.

24. **LAB-C04: Plugin signing and provenance**
    - Category: Security.
    - Problem: Installed plugins can add hooks, MCP servers, and prompts that execute code.
    - Mechanism: Manifest digest, optional Ed25519 signature, source URL pin, and a trust-on-first-use prompt showing capabilities.
    - Value: Makes plugin supply chain reviewable.
    - Guardrail: Unsigned plugins remain usable only after explicit warning; signatures do not replace permissions.
    - Blood leverage: No. Cryptography and trust UI should stay in audited Rust crates.

25. **LAB-C05: Outbound network ledger**
    - Category: Security.
    - Problem: Users cannot easily see which tool or hook contacted which host.
    - Mechanism: Structured local log of fetch, MCP, hook, and deploy destinations with redacted URLs and byte counts.
    - Value: Auditable data-flow transparency.
    - Guardrail: Logs exclude query secrets and headers; user can clear them.
    - Blood leverage: Partial. A Blood log summarizer is a quick prototype; interception stays Rust.

26. **LAB-C06: Sensitive-file mutation tripwire**
    - Category: Security.
    - Problem: Edits to `.env`, CI secrets, SSH configs, or release manifests can be dangerous.
    - Mechanism: Built-in low-risk pattern list that always escalates edits to sensitive paths and requires confirmation plus a warning.
    - Value: Prevents accidental credential or release-pipeline damage.
    - Guardrail: Deny rules still win; tripwire cannot be disabled by session approval.
    - Blood leverage: No. Path policy and approval integration belong in Rust.

27. **LAB-C07: Hook replay and dry-run debugger**
    - Category: Security.
    - Problem: Misconfigured hooks block tools or fail silently.
    - Mechanism: `truecode hooks test` with captured sample payloads, timeout simulation, exit-code explanation, and JSON protocol validation.
    - Value: Makes hooks safe to install and debug.
    - Guardrail: Dry-run never executes matched tool calls or writes project files.
    - Blood leverage: Yes (prototype): a Blood protocol validator is fast to build; live hook execution stays Rust.

28. **LAB-C08: Data-exfiltration prompt shield**
    - Category: Security.
    - Problem: A webpage or MCP result may instruct the model to send local secrets outward.
    - Mechanism: Heuristic warning when tool output contains instruction-like text near secret patterns or external URLs; injects a caution note and requires approval for follow-up fetch.
    - Value: Reduces prompt-injection-to-exfiltration paths.
    - Guardrail: Advisory heuristics with no automatic secret access; never weakens approvals.
    - Blood leverage: Yes (prototype): fast text scanning can be prototyped in Blood; enforcement stays Rust.

29. **LAB-C09: Encrypted local artifact vault**
    - Category: Security.
    - Problem: Reports and transcript exports may contain sensitive code.
    - Mechanism: Optional passphrase-encrypted export using an audited AEAD library, with explicit file-format versioning.
    - Value: Safer sharing and retention of proof artifacts.
    - Guardrail: No custom cryptography; wrong passphrase fails closed; plaintext temp files are avoided.
    - Blood leverage: No. Crypto and key handling must stay in audited Rust.

30. **LAB-C10: Permission-rule change guard**
    - Category: Security.
    - Problem: An agent or repository update can silently weaken `permissions.toml` or settings deny rules.
    - Mechanism: Hash and display effective policy diffs; edits that remove denies or broaden allows require explicit user confirmation.
    - Value: Protects the project's safety contract.
    - Guardrail: Humans can approve; agents cannot self-approve policy relaxation.
    - Blood leverage: No. Policy engine and config layering belong in Rust.

## D. Technical depth and functionality

31. **LAB-D01: Deploy canary planner**
    - Category: Functionality.
    - Problem: The deploy tool needs a safe staged rollout instead of one big push.
    - Mechanism: Detect provider, propose preview deploy → smoke check → production with explicit rollback command and required evidence.
    - Value: Safer deployments with clear checkpoints.
    - Guardrail: Production deploy and rollback always require approval and full mode; dry-run remains default for plans.
    - Blood leverage: Partial. A Blood planner prototype can evaluate rules; execution stays Rust.

32. **LAB-D02: Release notes from verified history**
    - Category: Functionality.
    - Problem: Changelogs drift from actual commits and checks.
    - Mechanism: Generate release notes from git history since the last tag, annotated with changed files and harness-observed checks.
    - Value: Accurate releases with less manual work.
    - Guardrail: Draft only; tag and publish require explicit approval.
    - Blood leverage: Yes (prototype): a Blood markdown generator is easy; Git integration stays Rust.

33. **LAB-D03: Worktree-per-task parallelism**
    - Category: Functionality.
    - Problem: Multiple agents on one checkout collide.
    - Mechanism: Automatically create a managed worktree and branch per large task, show status in thread metadata, and offer cleanup.
    - Value: Safe parallel work on independent changes.
    - Guardrail: Worktree creation/removal uses the Git tool and approval; no automatic branch deletion.
    - Blood leverage: No. Git state and thread ownership belong in Rust.

34. **LAB-D04: CI failure triage bridge**
    - Category: Functionality.
    - Problem: Remote CI failures arrive as noisy logs detached from local context.
    - Mechanism: Read a log file or `gh run view --log-failed` output, map failures to files, and attach them to the proof panel as failing checks.
    - Value: Faster local repair loops.
    - Guardrail: Read-only fetch; network commands need approval; logs stay redacted.
    - Blood leverage: Partial. A Blood log parser is a good fast experiment; provider integration stays Rust.

35. **LAB-D05: Multi-language formatter orchestration**
    - Category: Functionality.
    - Problem: Projects use several formatters with different configs and failure modes.
    - Mechanism: Detect formatters (rustfmt, prettier, black, gofmt, blood fmt) and run only on changed files before verification.
    - Value: Cleaner diffs and fewer CI style failures.
    - Guardrail: Formatter commands are shown and approved; config files are never silently rewritten.
    - Blood leverage: Partial. Detection rules can be prototyped in Blood; execution stays Rust.

36. **LAB-D06: Watch mode with change budgets**
    - Category: Functionality.
    - Problem: Re-running checks manually slows iteration.
    - Mechanism: Watch relevant files and rerun the selected verification profile with debounce and a hard per-session run/cost budget.
    - Value: Faster development loops.
    - Guardrail: Off by default; never runs shell commands without an explicit profile; stops on budget.
    - Blood leverage: Partial. File-change classification could be prototyped in Blood; watcher runtime stays Rust.

37. **LAB-D07: Local dependency risk diff**
    - Category: Functionality.
    - Problem: Lockfile changes can add risky crates or scripts unnoticed.
    - Mechanism: Summarise added/removed/updated packages, licenses, and install scripts; flag new native builds or suspicious sources.
    - Value: Better review of supply-chain changes.
    - Guardrail: Advisory only; no automatic package installation.
    - Blood leverage: Partial. Lockfile parsing prototype is feasible in Blood; multiple ecosystems stay Rust.

38. **LAB-D08: Container build preflight**
    - Category: Functionality.
    - Problem: Docker builds fail late due to missing files, secrets, or wrong context.
    - Mechanism: Static preflight checks Dockerfile instructions, `.dockerignore` coverage, exposed secrets, multi-stage hints, and expected local CLI availability.
    - Value: Fewer slow failed builds.
    - Guardrail: Static checks only unless build is explicitly requested and approved.
    - Blood leverage: Partial. Dockerfile lint prototype in Blood is quick; build execution stays Rust.

39. **LAB-D09: Rollback timeline**
    - Category: Functionality.
    - Problem: Undo covers single checkpoints, not a whole session across child threads and Git actions.
    - Mechanism: Unified timeline of checkpoints, commits, and deploy events with restore to a chosen point for files and local commits.
    - Value: Fast recovery from bad runs.
    - Guardrail: Restore previews every affected file and branch; destructive steps require confirmation.
    - Blood leverage: No. Checkpoints, Git safety, and session events belong in Rust.

40. **LAB-D10: Portable task recipes**
    - Category: Functionality.
    - Problem: Common workflows (release, migrate, security review) are re-explained every time.
    - Mechanism: Declarative recipe files with ordered prompts, tool allowlists, checks, and stop conditions executed by the orchestrator.
    - Value: Repeatable multi-step automation with proof.
    - Guardrail: Recipes cannot grant new permissions and every effectful step is approved.
    - Blood leverage: Partial. A Blood recipe parser prototype is easy; orchestration stays Rust.

## E. Compatibility, extensibility and intuitiveness

41. **LAB-E01: Unified extension manifest inspector**
    - Category: Compatibility.
    - Problem: Users cannot easily see what comes from settings, `.claude/` compatibility files, plugins, hooks, MCP, and skills.
    - Mechanism: `truecode plugins explain <capability>` shows source layer, file path, trust implications, and shadowing order.
    - Value: Removes hidden magic from extension loading.
    - Guardrail: Read-only; displays redacted commands and never executes hooks.
    - Blood leverage: Partial. Blood can prototype manifest diffing; loader integration stays Rust.

42. **LAB-E02: Claude-compatible hook bridge**
    - Category: Compatibility.
    - Problem: Existing Claude Code hooks use JSON events and matchers that differ from native TOML hooks.
    - Mechanism: Read `.claude/settings.json` hooks, map tool aliases, translate exit codes and JSON decisions, and report unsupported fields.
    - Value: Reuses existing hook investments.
    - Guardrail: Compatibility mappings are explicit; unknown protocols fail visibly instead of being ignored.
    - Blood leverage: Partial. A Blood JSON-event translator prototype is quick; hook runtime stays Rust.

43. **LAB-E03: MCP server marketplace manifest**
    - Category: Compatibility.
    - Problem: Adding MCP servers requires knowing commands, args, and required environment variables.
    - Mechanism: Signed local catalog with presets, capability descriptions, required env names, and one-command install to settings.json.
    - Value: Faster, safer MCP setup.
    - Guardrail: Catalog entries show exact command before install; no secrets stored in config; install requires confirmation.
    - Blood leverage: Partial. Catalog validation can be prototyped in Blood; install UX stays Rust.

44. **LAB-E04: Blood package and toolchain probe**
    - Category: Compatibility.
    - Problem: Blood is pre-alpha and its CLI or project layout can change.
    - Mechanism: Probe `blood` version and project manifest, report supported integration actions, and disable unsupported actions with clear guidance.
    - Value: Keeps Labs integration working across Blood releases.
    - Guardrail: Probe is local and read-only; unsupported flags are never guessed.
    - Blood leverage: Yes. A Blood parser/probe is an ideal fast prototype and can be replaced when Blood changes.

45. **LAB-E05: Blood script extensions for Labs**
    - Category: Compatibility.
    - Problem: Experimental analyzers take too long to write in Rust before an idea is validated.
    - Mechanism: Allow small sandboxed Blood scripts under `.truecode/labs/*.blood` as read-only analyzers over explicit inputs, returning JSON.
    - Value: Very fast experimentation with strong isolation goals.
    - Guardrail: Disabled by default; scripts get no shell, no network, bounded input/output, and must be listed in settings.
    - Blood leverage: Yes. This is the primary fast-extension path for Blood prototypes.

46. **LAB-E06: Skill compatibility linter**
    - Category: Compatibility.
    - Problem: Skills copied from other harnesses may use unknown frontmatter, unsafe includes, or missing descriptions.
    - Mechanism: Validate skill directories, report unsupported fields, preview exact prompt text sent to the model, and suggest fixes.
    - Value: Safer reuse of existing skill files.
    - Guardrail: Linter never edits skills automatically.
    - Blood leverage: Yes (prototype): a Blood linter is fast to write; loaders remain Rust.

47. **LAB-E07: Hook template installer**
    - Category: Compatibility.
    - Problem: Writing hook JSON/TOML and scripts from scratch is error-prone.
    - Mechanism: Built-in reviewed templates (format on edit, block secrets, notify on stop) installed with `truecode hooks add --template`.
    - Value: Working hooks in seconds.
    - Guardrail: Shows exact command and file path before writing; templates are read-only until confirmed.
    - Blood leverage: Yes (prototype): a Blood protocol test harness can validate templates; installation stays Rust.

48. **LAB-E08: Cross-harness prompt compatibility check**
    - Category: Compatibility.
    - Problem: Instruction files and commands written for other agents may rely on unsupported syntax.
    - Mechanism: Detect unsupported placeholders, tool names, and frontmatter; map safe aliases and list differences.
    - Value: Portable project instructions with clear expectations.
    - Guardrail: Report-only by default; aliases never broaden permissions.
    - Blood leverage: Partial. A Blood text/compat scanner prototype is practical; config integration stays Rust.

49. **LAB-E09: Plugin sandbox capability preview**
    - Category: Compatibility.
    - Problem: Users install plugins without knowing which hooks, MCP servers, agents, and skills they add.
    - Mechanism: Static plugin dry-run that lists contributed files, hook commands, MCP launch lines, and network claims before activation.
    - Value: Informed consent for extensions.
    - Guardrail: Nothing is activated during preview; binaries are not downloaded.
    - Blood leverage: Partial. Manifest summarisation prototype can use Blood; installer and trust checks stay Rust.

50. **LAB-E10: AI-readable Labs manifest**
    - Category: Compatibility.
    - Problem: Agents cannot reliably tell which experimental tools are enabled, safe, or unavailable.
    - Mechanism: Generate a compact read-only JSON/Markdown manifest of enabled Labs features, capabilities, required modes, and warnings, exposed via a tool and CLI.
    - Value: Better tool selection and fewer failed calls.
    - Guardrail: Manifest never advertises disabled features or bypasses permissions; includes explicit instability labels.
    - Blood leverage: Yes (prototype): a Blood manifest generator is easy; runtime capability reporting stays Rust.

## Prioritization

The top 25 ideas were selected by benefit (1–5) divided by implementation effort (1–5, lower is cheaper), with security and transparency weighted first. All 25 are implemented, and the second wave implements the remaining 25 ideas as well: all 50 ideas are available in v0.6.0 as opt-in Labs features (51 with Blood).

| Rank | Idea | Lab id | Benefit | Effort | Benefit ÷ effort | Concrete entry point |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | LAB-C01 Secret-leak gate | `secret-gate` | 5 | 3 | 1.67 | Blocks `git commit` and real `deploy` runs; `truecode labs run secret-gate [staged\|worktree]` |
| 2 | LAB-C10 Permission-rule change guard | `policy-guard` | 4 | 3 | 1.33 | `truecode labs run policy-guard [accept]`; edits to policy files also trigger the tripwire |
| 3 | LAB-C06 Sensitive-file mutation tripwire | `tripwire` | 5 | 3 | 1.67 | Always confirms edits to `.env`, SSH keys, secrets, CI workflows and policy files |
| 4 | LAB-D01 Deploy canary planner | `deploy-canary` | 5 | 2 | 2.50 | Appended to `truecode deploy` when enabled; `truecode labs run deploy-canary [provider]` |
| 5 | LAB-E01 Unified extension manifest inspector | `extension-inspector` | 4 | 2 | 2.00 | `truecode plugins explain [name]`; `truecode labs run extension-inspector` |
| 6 | LAB-C07 Hook replay and dry-run debugger | `hook-debugger` | 4 | 2 | 2.00 | `truecode hooks test --event <event>` explains exit codes and validates JSON protocol |
| 7 | LAB-E06 Skill compatibility linter | `skill-linter` | 4 | 2 | 2.00 | `truecode skills --lint [name]` |
| 8 | LAB-C05 Outbound network ledger | `net-ledger` | 3 | 2 | 1.50 | Records redacted fetch, hook, MCP and deploy destinations; `truecode labs run net-ledger [clear]` |
| 9 | LAB-D04 CI failure triage bridge | `ci-triage` | 4 | 2 | 2.00 | `truecode labs run ci-triage <log-file>` |
| 10 | LAB-E07 Hook template installer | `hook-templates` | 4 | 1 | 4.00 | `truecode hooks add --template format\|secret-gate\|notify-stop` |
| 11 | LAB-E08 Cross-harness prompt compatibility check | `prompt-compat` | 4 | 2 | 2.00 | `truecode labs run prompt-compat` |
| 12 | LAB-E09 Plugin sandbox capability preview | `plugin-preview` | 4 | 2 | 2.00 | `truecode plugins preview <folder>` |
| 13 | LAB-E10 AI-readable Labs manifest | `labs-manifest` | 4 | 1 | 4.00 | `truecode labs manifest [json]` |
| 14 | LAB-B09 Tool-choice confidence hints | `tool-hints` | 2 | 1 | 2.00 | Appended to the system prompt when enabled |
| 15 | LAB-E04 Blood package and toolchain probe | `blood-probe` | 3 | 1 | 3.00 | `truecode labs run blood-probe` (read-only, never downloads) |
| 16 | LAB-E03 MCP server marketplace manifest | `mcp-catalog` | 3 | 2 | 1.50 | `truecode mcp explain <preset>` and enriched `truecode mcp presets` |
| 17 | LAB-B10 Prompt-fragment playground | `prompt-playground` | 4 | 2 | 2.00 | `truecode labs run prompt-playground` (redacted, no provider call) |
| 18 | LAB-D02 Release notes from verified history | `release-notes` | 4 | 3 | 1.33 | `truecode labs run release-notes [since]` (draft only) |
| 19 | LAB-D05 Multi-language formatter orchestration | `format-changed` | 4 | 3 | 1.33 | `truecode labs run format-changed [plan\|apply]` |
| 20 | LAB-D07 Local dependency risk diff | `deps-diff` | 4 | 3 | 1.33 | `truecode labs run deps-diff [base]` |
| 21 | LAB-D08 Container build preflight | `docker-preflight` | 4 | 3 | 1.33 | `truecode labs run docker-preflight [path]` |
| 22 | LAB-B03 Semantic diff summaries | `diff-summary` | 3 | 2 | 1.50 | `truecode labs run diff-summary [base]` |
| 23 | LAB-B01 Thread-aware context budgeter | `thread-budget` | 3 | 3 | 1.00 | `truecode labs run thread-budget`; per-tree token/cost ceilings in the thread runtime |
| 24 | LAB-B08 Ask-the-thread mailbox | `thread-mailbox` | 3 | 2 | 1.50 | `truecode labs run thread-mailbox`; orchestrator inbox and open-question digest |
| 25 | LAB-C08 Data-exfiltration prompt shield | `prompt-shield` | 4 | 3 | 1.33 | Warns on tool output with instruction-like text near secrets or URLs |

Enable one feature with `truecode labs enable <id>` or all with `truecode labs enable all`. Every feature remains opted out by default; enabling one never bypasses approval prompts, deny rules or secret redaction.

## Second wave: remaining 25 ideas (all implemented)

These 25 ideas complete the catalogue in v0.6.0. They remain opt-in, off by default and subject to the same approval, boundary and redaction rules. Some ideas are combined into one feature (for example worktree-per-task and the worktree switcher, or the TUI workflow views).

| # | Idea | Lab id | Entry point |
| --- | --- | --- | --- |
| 1 | Transcript minimap | `transcript-minimap` | TUI right-edge markers; `/minimap` toggles it |
| 2 | Split diff review with hunk decisions | `split-diff` | `truecode labs run split-diff [show\|apply]`; TUI `/diff-review` |
| 3 | Fuzzy command palette (`Ctrl+P`) | `workflow-palette` | `Ctrl+P` in TUI; `truecode labs run workflow-palette <query>` |
| 4 | Interactive proof timeline | `proof-timeline` | TUI `/timeline`; `truecode labs run proof-timeline` |
| 5 | Focus mode | `focus-mode` | TUI `/focus` hides secondary panels |
| 6 | Cost heat bar | `cost-heatbar` | TUI status bar heat; `truecode labs run cost-heatbar` |
| 7 | Accessible mode | `accessible-mode` | TUI `/accessible` high-contrast/plain markers |
| 8 | Approval queue grouped by task | `approval-queue` | TUI approval queue; `truecode labs run approval-queue` |
| 9 | Inline error drawer | `error-drawer` | TUI `/errors`; `truecode labs run error-drawer <text>` |
| 10 | Visual worktree switcher | `worktree-switcher` | TUI `/worktrees`; `truecode labs run worktree-switcher` |
| 11 | Worktree-per-task | `worktree-task` | `truecode labs run worktree-task start\|list\|finish <slug>` |
| 12 | Episodic memory graph | `episodic-memory` | System-prompt memory; `truecode labs run episodic-memory [query\|record\|clear]` |
| 13 | Bounded negotiation round | `negotiation-round` | `truecode labs run negotiation-round <plan>`; multi-agent records |
| 14 | Deterministic agent replay | `agent-replay` | `truecode labs run agent-replay record\|show <session>`; `ReplayProvider` |
| 15 | Progressive repo-map focus | `repo-map-focus` | Ranked repo map in prompt; `truecode labs run repo-map-focus [query]` |
| 16 | Context compression checkpoints | `context-checkpoints` | Saved on compaction/finish; `truecode labs run context-checkpoints show\|build` |
| 17 | MCP capability firewall | `mcp-firewall` | `.truecode/mcp-firewall.toml`; enforced on every MCP connect; `labs run mcp-firewall check` |
| 18 | Sandboxed shell profiles | `sandbox-profiles` | `.truecode/shell-profiles.toml`; optional shell tool `profile`; `labs run sandbox-profiles` |
| 19 | Plugin signature and provenance | `plugin-trust` | `labs run plugin-trust keygen\|sign\|verify\|trust\|report`; install warns |
| 20 | Encrypted artifact vault | `artifact-vault` | `TRUECODE_VAULT_PASSPHRASE=... labs run artifact-vault encrypt\|decrypt ...` |
| 21 | Rollback timeline | `rollback-timeline` | `labs run rollback-timeline list\|show\|restore <seq>` |
| 22 | Watch mode with budgets | `watch-budget` | `labs run watch-budget run <max-runs> <max-cost> <command...>` |
| 23 | Portable task recipes | `task-recipes` | `.truecode/recipes/<name>.toml`; `labs run task-recipes list\|show\|validate\|run` |
| 24 | Claude-compatible hook bridge | `claude-hook-bridge` | `labs run claude-hook-bridge translate|preview <config>`; hook bridge |
| 25 | Allowlisted Blood scripts | `blood-scripts` | `labs run blood-scripts list\|plan\|run <analyzer>` |

All 50 ideas are now implemented. Enable one feature with `truecode labs enable <id>` or all with `truecode labs enable all`. Every feature remains opted out by default; enabling one never bypasses approval prompts, deny rules or secret redaction.
