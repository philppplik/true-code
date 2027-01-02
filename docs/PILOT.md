# TrueCode Pilot

TrueCode Pilot is the fast desktop-agent direction for true-code: see, speak,
act, take over. The first slice is a testable, pure-Rust foundation crate
(`tc-pilot`), a CLI front end (`truecode pilot`) and a whiteboard/overlay
preview for the desktop app. It does **not** yet capture the screen, move the
mouse or listen to a microphone; those platform integrations remain in the
[backlog](BACKLOG.md).

## What is in this slice

- **Conservative intent router (v2).** `tc-agent::router` combines the
  fast-path, direct-conversation tool gating and model fallback in one decision
  with stable reason codes (`fast-path-match`, `direct-greeting`,
  `project-path`, `tool-history`, …). Project turns never drop tools; unclear
  prompts keep tools conservatively. Inspect one prompt with `truecode route`,
  run the regression corpus with `truecode route --corpus`, and see the last
  turn's route in `/context`.
- **Deterministic fast-path.** A local grammar compiles clear utterances
  (English and German) into structured actions — scroll, open project, click a
  row, type text, stop, explain, status, test, format, search, undo, repeat,
  "what did you do?" — without a model. Ambiguous input is marked for the model
  fallback instead of being guessed.
- **Modes.** `Guide`, `Assist`, `Drive` and `Dry-run` are modelled with colour,
  symbol **and** word so state is never conveyed by colour alone.
  - `Guide` only shows or draws; it never changes the desktop.
  - `Assist` proposes and asks before mutating actions.
  - `Drive` may act, still bound by the safety gate and stop/takeover rules.
  - `Dry-run` returns the plan only.
- **Safety gate and takeover.** Dangerous or out-of-scope actions are refused
  or require confirmation; stop phrases, Esc, mouse shake and user input during
  an agent action pause takeover. All of this is deterministic state in
  `tc-pilot`; real OS input hooks are future work.
- **Line-wise action protocol.** Structured actions stream line by line. Safe
  prefixes can be dispatched early, speculative hints warm the next target, and
  a changed request or stop aborts the remaining stream.
- **Action ledger and receipts.** Every accepted action gets a receipt with an
  id, time, mode, before/after metadata and undo information. The ledger
  answers "what did you just do?", "undo" and "again". Thumbnails are metadata
  placeholders until native capture exists.
- **Ink primitives and POINT tags.** Lines, arrows, circles, boxes, freehand
  strokes and text form a whiteboard model with streaming timing, pause,
  replay and 5–20 s fade. `[POINT:x,y:label:screenN]` tags parse into structured
  draw commands attached to a screen region.
- **Lens and regions.** A lens request names one screen and a bounded region
  (clipped to the virtual desktop) instead of the whole desktop, so future
  capture sends fewer pixels and tokens.
- **Voice and privacy state.** Push-to-talk, optional wake word, barge-in
  (a new utterance interrupts speaking) and shutter-style capture/microphone
  indicators are tracked as a state machine. No audio is recorded in this
  slice.
- **Recipes and replay.** A lesson/action recipe is portable JSON with steps,
  assertions and draw instructions; it can be saved, loaded and replayed
  deterministically without a model.

## CLI usage

```bash
truecode pilot "scroll down"
truecode pilot --mode guide "erklär das"
truecode pilot --mode dry-run "open project"
truecode pilot --json "click row 3"
truecode pilot repl
```

Run `truecode pilot --help` for the exact options. The command prints the
compiled plan, mode (colour + symbol + word), safety decision and receipts. If
an utterance is ambiguous, it reports that the model fallback would be needed
instead of inventing a command. Nothing in `truecode pilot` captures the screen
or injects input; the command is local and deterministic.

## Desktop preview overlay

`desktop/ui/pilot-overlay.html` is a self-contained whiteboard/overlay preview
(opened from the desktop app's Pilot button where the Tauri window integration
is available):

- transparent-style canvas for ink primitives, with a sample TCP-handshake
  sequence and POINT-tag annotations;
- mode ring that always shows colour, symbol and word;
- push-to-talk orb, stop (Esc), pause/replay controls, privacy shutter
  indicators and a click-through/control toggle;
- fades annotations after a few seconds and respects reduced-motion settings;
- no network requests, keys or external assets.

The preview is intentionally click-through-friendly and has no OS hooks. A
production transparent, click-through native window across Windows, macOS and
Linux compositors is still in the backlog.

## Crate layout

`crates/tc-pilot` is UI-independent and has no platform-specific dependencies.
It exposes modules for the fast-path compiler, modes, safety gate, action
protocol/streaming, action ledger/receipts, ink/POINT commands, lens regions,
voice/barge-in state, stop/takeover and recipes/replay, with unit tests for
each. The CLI adapter lives in `crates/tc-cli`.

## Limits

- No OS screen capture, accessibility targeting, input injection, OCR, VAD,
  STT, TTS or video export.
- No global hotkey yet; the overlay preview is opened from the desktop app.
- Latency claims from reference projects (DeskDive, freefall, opensky,
  open-skydive, clicky) are not reproduced or measured here.
- The safety gate is a deterministic policy over the model's plan; it does not
  replace the tool-level permissions, approval prompts or sandbox features of
  the main agent.

See [BACKLOG.md](BACKLOG.md) for the 30 Pilot feature ideas, the 12 follow-ups,
the 10 stack ideas, product naming and the deferred demo/launch work.
