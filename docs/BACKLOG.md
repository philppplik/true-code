# Backlog

Living backlog for true-code and **TrueCode Pilot**. Items are kept here until
they ship; when something ships, move it to `CHANGELOG.md` and link the change
from this page. Scores use the project's 1–5 scale: **score** (value), **effort**
(1 = small, 5 = large), **value/effort** = score / effort. These are planning
estimates, not measured results.

## Product direction and naming

**Primary product name: TrueCode Pilot** — a fast desktop agent: see, speak,
act, take over.

Related names:

| Name | Promise |
|---|---|
| **TrueCode Pilot** | The fast desktop agent: see, speak, act, take over. |
| **TrueCode Canvas** | Visual explaining: "Your screen becomes the whiteboard." |
| **TrueCode Lens** | Cursor hotkey: "Ask what you see." |
| **TrueCode Recorder** | Record actions and replay them as a Recipe. |

Messages:

- Instead of "hands-free": **"Sag es einfach."** / *"Sprich mit deinem
  Bildschirm. Es passiert."* / **"Just talk."**
- Instead of "Learn Mode": **"Erklär's auf dem Bildschirm."** / *"See the idea,
  not just the answer."* / **"Whiteboard-Modus"** / **"Sketch & Understand"**.

Audiences: developers (Pilot), students and adults (Canvas), teams and
onboarding (Lens + Guide).

### Marketing decision

The product name is **TrueCode Pilot**. **Demos are not built now** — they are
explicitly deferred to this backlog. No videos, launch campaigns, benchmark
page, interactive web demo or school partnerships are part of the current
change.

**Demos & Launch (backlog, do not build yet):**

- 20-second clip: "Fix the test" → fast-path, streamed actions, proof panel with
  timer.
- "Explain this error" → Lens marks the line, arrow plus spoken explanation.
- "Draw how a TCP handshake works" → ink appears in sync with the voice, the
  user interrupts mid-way.
- "Stop" in the middle of an action → immediate abort and human takeover.
- Before/after comparison: manual clicking vs. voice; honest p50 latencies from
  reproducible benchmarks instead of "0 ms" promises.
- Launch ideas: open-source repo with demos and a benchmark page; short vertical
  videos; "Show HN" post; interactive whiteboard demo on the web; partnerships
  with schools and universities; clear local-first story and an honest
  licence/privacy page.

Never publish invented latency numbers; only reproducible, measured values.

## Prioritised follow-ups (2027-01 review)

Top 10 by value and effort. Scores use the 1–5 scale above; higher
value/effort means earlier. New ideas from this review are marked **(new)**.
Nothing here is implemented yet unless the status says so.

| # | Item | Score | Effort | Value/effort | What it does | Status |
|---|---|---|---|---|---|---|
| 1 | **Effect firewall v2 (new)** | 5 | 2 | 2.50 | One pure policy engine for shell, paths, tools and MCP: segment chains, nested shells, path lexical normalization, destructive-command corpus and deterministic dry-run effect preview; shared by Pilot safety and permissions. | Implemented in v0.7.0 (`tc-pilot::safety` shared with `tc-tools::effect_firewall`, Shell refuses critical commands; MCP call preview still simple) |
| 2 | **Proof/check planner** | 5 | 2 | 2.50 | Derive only the necessary checks from changed files (Cargo graph, test mapping), run them in parallel and keep "not checked" visible. | Implemented in v0.7.0 (`verify::plan_checks`, `truecode verify --changed`; checks run sequentially, parallel execution open) |
| 3 | **Flight recorder for attempts** | 5 | 2 | 2.50 | Content-addressed snapshots plus session log: undo across sessions, compare attempt A/B, and reproducibly replay failures without a model. | Implemented in v0.7.0 (`tc-agent::flight`, `truecode flight list/record/show/compare/restore/replay`) |
| 4 | **Secret shield (new)** | 5 | 2 | 2.50 | Redact secrets and credentials from tool output, logs, memory and prompts before they reach the model; synthetic-key tests and an audit view of what was removed. | Implemented in v0.7.0 (expanded patterns, per-category `RedactionAudit`, outbound message redaction; dedicated audit CLI open) |
| 5 | **Prompt-injection guard (new)** | 5 | 2 | 2.50 | Treat repo files, issues, web pages and MCP output as untrusted data: strip or flag instructions, keep policy above content, and test known injection patterns. | Implemented in v0.7.0 (`injection_guard` scans all tool output by source, wraps suspicious text in `<untrusted-data>`, emits a notice) |
| 6 | **Intent router v2 (new)** | 5 | 2 | 2.50 | Conservative local router for fast-path actions, direct-conversation tool gating and model fallback with a regression corpus and visible reason codes; no project turn drops tools. | Implemented in v0.8.0 (`tc-agent::router`, `truecode route [--json|--corpus]`, reason codes shown in `/context`; conservative gate keeps tools when unclear or on project turns) |
| 7 | **Memory governance** | 4 | 2 | 2.00 | `/memory` with scope (project/global), importance, decay, forget, export and a clear display of what went into the prompt. | Implemented in v0.8.0 (`tc-tools::memory`, `truecode memory list/add/forget/decay/export/prompt`, TUI `/memory`; prompt section injected into the system prompt; desktop UI open) |
| 8 | **Deterministic error-to-fix rulebook (new)** | 4 | 2 | 2.00 | Map common compiler, lint and test failures to safe deterministic fixers (fmt, clippy --fix, import/order patterns) and call the model only when rules fail. | Implemented in v0.8.0 (`tc-tools::rulebook`, `truecode fix` runs whitelisted fmt/clippy --fix/cargo fix/ruff fixers before the model, `--dry-run`; TUI `/fix` and desktop still run the model loop directly) |
| 9 | **Code-intelligence index without AI** | 5 | 3 | 1.67 | tree-sitter symbols, call graph, test mapping, Git ownership; feeds context, check planner and risk review deterministically. | Implemented in v0.8.0 (`tc-tools::codeindex`, `truecode index`, prompt/context, `verify --changed` related tests, review context; line-based heuristic extractor instead of tree-sitter) |
| 10 | **Local hub (OpenAI-compatible + MCP server)** | 5 | 3 | 1.67 | One local endpoint for provider routing, tools, MCP firewall and streams; true-code becomes usable from editors and other tools. | Implemented in v0.8.0 (`truecode hub`: OpenAI-compatible loopback endpoint with model routing and SSE streams; `truecode mcp-server`: read-only MCP tools over stdio with policy, redaction and injection guard; write/shell tools and MCP relay open) |

Also considered (below the top 10 on value/effort): change-risk/blast-radius
review (4/3), warm MCP daemon (4/3), workflow macros with assertions (4/3),
desktop quick bar + global hotkey (4/3), team policy packs (4/3) and offline /
air-gapped mode (4/4).

## Stack ideas

| Idea | What it means | Status |
|---|---|---|
| **Intent router instead of prompt guessing** | Local rules/grammar recognise intent, entities and risk; clear cases run in milliseconds, the model only gets the rest. | Implemented in v0.8.0 (`tc-agent::router` with reason codes and regression corpus); risk-aware multi-model routing open |
| **Incremental context compiler** | AST symbols, Git diff, dependencies and test coverage select files/slices; prompt prefixes are cached by content hash. | Partial (repo-map caps/focus, deterministic code index in the prompt, prompt caching; incremental compiler open) |
| **Proof planner** | Determines the smallest sufficient check matrix from the diff and runs it in parallel; "not checked" stays visible. | Partial (v0.7.0 diff planner + v0.8.0 mapped tests; parallel execution open) |
| **Error-to-fix rulebook** | Map compiler codes, lint rules and test patterns to deterministic fixers (fmt, clippy --fix, import sorting); model only when rules fail. | Implemented in v0.8.0 (`truecode fix` pre-pass, `--dry-run`); import-sorting fixers and TUI/desktop wiring open |
| **Content-addressed flight recorder** | Every file change, every check and every prompt as a hash; undo, replay and attempt comparison without a model. | Implemented in v0.7.0 (`tc-agent::flight`, `truecode flight`); prompt hashing open |
| **Effect firewall** | Shell AST, path normalisation, MCP firewall, secret gate and tripwire in one local policy engine; dry-run simulation of effects first. | Implemented in v0.7.0 (`tc-pilot::safety` + `tc-tools::effect_firewall`); MCP call preview still simple |
| **Local knowledge engine** | BM25 + graph search instead of an embedding service; importance, decay, project/global scope and forget. | Partial (episodic memory graph and ranked repo map; full BM25/graph engine open) |
| **Warm tool/MCP runtime daemon** | Local pipes, connection pool, schema cache, auth broker and rate limits; one process for all sessions. | Backlog |
| **Local protocol hub** | OpenAI-compatible API, MCP server for true-code tools and an editor bridge; true-code becomes infrastructure, not only an app. | Partial (v0.8.0: `truecode hub` chat endpoint with streams + read-only `truecode mcp-server`; agentic hub tools, MCP relay and write tools open) |
| **Cost/effort scheduler** | Heuristics from task risk, diff size, error history and budget choose model and effort; ultra only for high risk, otherwise lean and fast. | Partial (model roles, effort and spend limits exist; automatic scheduler open) |

## TrueCode Pilot feature ideas (30)

Status legend: **First slice** = foundation or pure-Rust/UI preview in this
change, without native OS automation; **Backlog** = not built yet.

### A. Speed and agent loop (1–8)

| # | Idea | Size | Status in this change |
|---|---|---|---|
| 1 | **Fast-path command compiler**: recognise "scroll down", "open project", "click row 3", "type …", "stop", "explain this" locally and execute directly; model only for planning/ambiguity. | K/M | **First slice**: deterministic grammar + compiled plan in `tc-pilot`, `truecode pilot`. Native execution is backlog. |
| 2 | **Warm native capture service**: DXGI/Windows Graphics Capture, ScreenCaptureKit, PipeWire/X11 kept warm; send only changed tiles/regions. | M | Backlog |
| 3 | **Action streaming + speculative preview**: model returns line-wise structured actions; each line starts immediately. Warm the next capture/window for safe prefixes; abort when language changes. | M | **First slice**: line protocol, prefix-safe streaming, speculative hints, abort/replace in `tc-pilot`. |
| 4 | **Accessibility-first targeting**: UIA (Windows), AX (macOS), AT-SPI (Linux) provide role, label, bounds and actions; screenshot only as fallback. Faster and more robust than pixel guessing. | M/G | Backlog |
| 5 | **Local voice loop**: VAD (e.g. Silero/ONNX) for immediate stop/wake, partial STT streams to the model, TTS starts with the first sentence; local Whisper/Qwen as an option. | M | **First slice**: voice/barge-in state machine and privacy state; VAD/STT/TTS backlog. |
| 6 | **Lens/region capture**: hotkey captures only the screen area under the mouse or a selection, not the whole desktop; fewer tokens, less latency. | K | **First slice**: lens/region model and validation. Native capture backlog. |
| 7 | **Two-stage router**: small fast model for grounding/single step, large model only for planning/unclear cases; decision deterministic from utterance, screenshot change and history. | M | Backlog |
| 8 | **Immediate stop + takeover**: voice "stop", Esc, mouse shake or red button aborts in <20 ms; user mouse/keyboard input pauses the agent immediately. | K | **First slice**: stop/takeover detector state (Esc/stop phrase/mouse shake/user input) in `tc-pilot`; real OS hooks and timing measurement backlog. |

### B. Voice, control and trust (9–15)

| # | Idea | Size | Status in this change |
|---|---|---|---|
| 9 | **One hotkey everywhere**: push-to-talk as default, optional wake word; visible orb at the cursor or bottom edge; click latches. | K | **First slice**: overlay PTT orb and keyboard controls; global hotkey backlog. |
| 10 | **Barge-in**: user can speak at any time; running TTS stops, the new action/explanation replaces the old one. | K | **First slice**: state machine in `tc-pilot`; audio/TTS integration backlog. |
| 11 | **Physically visible modes**: Guide (only shows/draws), Assist (suggests, asks), Drive (acts), Dry-run (plan). Colour + symbol + word on the cursor ring and in the status bar. | K/M | **First slice**: mode model with colour + symbol + word in core, CLI and overlay. |
| 12 | **Cursor companion with intent preview**: mark the target shortly before the click (ring + "Click Save"), about 150–250 ms lead; mouse movement cancels. | M | **First slice**: preview intent and ring model in overlay; native cursor control backlog. |
| 13 | **Conversational memory for actions**: "undo that", "again", "what did you just do?" refer to the action ledger and screenshot timeline. | M | **First slice**: action ledger queries (`undo`, `again`, `what did you just do?`) and receipts; screenshot timeline backlog. |
| 14 | **Selection lens / radial menu**: select and mark → small menu: Explain, Draw, Show, Execute, Save. No hunting through menus. | K/M | **First slice**: lens/selection model; native selection menu backlog. |
| 15 | **Action receipts**: every action with before/after thumbnail, time and undo in the history; builds trust and makes mistakes traceable. | K/M | **First slice**: receipt records in the action ledger; real thumbnails/images backlog. |

### C. Learning and drawing on the desktop (16–30)

| # | Idea | Size | Status in this change |
|---|---|---|---|
| 16 | **Whiteboard overlay**: transparent, click-through-capable Tauri canvas over the desktop; model returns stroke primitives (lines, arrows, circles, boxes, text) instead of screenshots; renders immediately, fades after 5–20 s. | M | **First slice**: preview overlay page with ink canvas, primitives, fade and click-through/controls design; full native click-through/compositor support backlog. |
| 17 | **Draw while explaining**: ink protocol streams strokes in sync with speech; user can pause, go back, repeat a step. | M | **First slice**: ink stream model with timing, pause/replay; live audio sync backlog. |
| 18 | **"Explain this" hotkey**: capture the area under the cursor + OCR/text, speak the answer and attach annotations to real UI elements (clicky's POINT-tag idea as structured draw commands). | K | **First slice**: POINT tag parser → structured draw commands and lens region model; global hotkey/OCR/native capture backlog. |
| 19 | **Show-me-why**: for code/algorithms draw data flow, states and steps next to the real code; connects concept to a concrete example. | M | Backlog (recipe/stroke foundation only) |
| 20 | **Sketch-to-understand**: user sketches roughly with mouse/stylus; local shape recognition, the system completes the sketch or answers and draws further. | M/G | **First slice**: freehand ink primitive in the overlay; shape recognition and model feedback backlog. |
| 21 | **Interactive diagrams**: agent draws graph/sliders; user drags nodes or sliders live, values are recomputed deterministically and explained. | G | Backlog |
| 22 | **Step-by-step reveal + mini quiz**: overlay shows one step at a time, "Why?" by voice, short multiple-choice bubbles; uses the existing learning profile in `tc-agent`. | M | Backlog (lesson recipe step model is the foundation) |
| 23 | **Session recap poster**: at the end save whiteboard + screenshots as PNG and a short Markdown, generate flashcards for review. | K/M | **First slice**: Markdown recap and flashcard rendering from ledger/recipes in `tc-pilot`; PNG whiteboard/screenshot export backlog. |
| 24 | **Dual-view comparison**: pin two windows/code versions and connect them with arrows, marks and numbers; good for concepts, languages and diffs. | M | Backlog |
| 25 | **Math/physics mini lab**: sketch axes, change parameters by voice, draw functions/vectors/forces; computation local and deterministic, not by the model. | M/G | Backlog |
| 26 | **Guided app tour**: point at real UI elements, draw arrows, "click here"; user clicks themselves → onboarding and training. | K/M | Backlog (lesson recipe and lens model are the foundation) |
| 27 | **Quiet Coach**: only ink + subtitles, no sound; for libraries, classrooms and talks. | K | Backlog |
| 28 | **Socratic/Feynman**: model asks first, user explains by voice, overlay marks gaps and contradictions; for real understanding instead of listening. | M | Backlog |
| 29 | **Lesson library**: save whiteboard sequences as portable recipes, share them and play them for your own topics. | M | **First slice**: portable lesson/action recipes (JSON) save/load/replay in `tc-pilot`; library/sharing UI backlog. |
| 30 | **Replay/export**: export an explanation session as video with an ink timeline; useful for teachers and study groups. | K/M | **First slice**: deterministic action/ink recipe replay; video export backlog. |

## Incremental path

- **Days:** Tauri overlay + push-to-talk + region lens + whiteboard ink +
  fast-path + stop/takeover. *In this change: preview overlay, fast-path,
  ink/region/voice/stop models; native PTT and OS takeover remain open.*
- **Weeks:** adopt/port the DeskDive platform/core, action streaming,
  accessibility targeting, local VAD/STT/TTS, action ledger. *In this change:
  action streaming protocol and action ledger foundation.*
- **Months:** interactive diagrams, local models, full cross-platform parity,
  lesson sharing and team features.

## UI/UX principles

- **One hotkey, one stop:** the same gesture everywhere; stop is always
  physically reachable and immediately visible.
- **State never only by colour:** mode = colour + symbol + word; respect reduced
  motion and provide keyboard fallbacks.
- **Overlay never blocks:** ink is click-through by default and fades out; only
  small controls capture clicks.
- **Feedback under 100 ms:** waveform while listening, ring while targeting,
  stroke while drawing, short confirmation before the click.
- **Undo as a right:** undo per action, history with thumbnails, "what did you
  do?" by voice.
- **Visible privacy:** microphone and screen switches like a shutter; clearly
  show when capture or speech is active.

## Third-party references

These projects informed the design of the first Pilot slice. Their latency
numbers are **project claims, not measured by this project**. No source code was
copied into this change; the implementation is original and uses concepts,
protocol shapes and interaction patterns. Licences are recorded in
[`THIRD-PARTY-NOTICES.md`](../THIRD-PARTY-NOTICES.md).

| Project | Licence | Relevant ideas |
|---|---|---|
| **DeskDive** | MIT OR Apache-2.0 | Rust core/platform/adapters layout: session limits, capture/audio/input/takeover boundaries, protocol, MCP, memory, CLI/HUD. Project claims <6 ms X11 capture and about 11 ms stop confirmation. |
| **freefall** | MIT | Fast-path for deterministic commands (project claims about 23 ms p50), safety gate, provider abstraction, MCP server, streamed action execution, live voice/vision. |
| **opensky** | MIT | Cross-platform desktop helpers, fast-path, label overlay, local Whisper/Qwen, latency tests. |
| **open-skydive** | MIT | Four modes Dry-run / Background / Drive / Guide, line-wise streamed commands, change-gated downscaled screenshots, Guide mode with drawing/showing, safety gate. |
| **clicky** | MIT | Push-to-talk with streaming STT, multi-monitor cursor overlay, `[POINT:x,y:label:screenN]` tags, SSE streaming, TTS; the idea that keys stay out of the app. |
