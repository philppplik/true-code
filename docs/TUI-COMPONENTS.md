# TUI components

Twenty reusable ASCII/TUI design elements power the true-code transcript,
sidebar, panels and pickers. Most live in `crates/tc-tui/src/components.rs`;
the block wordmark lives in `crates/tc-tui/src/ui.rs`. All of them read the
active theme, so every palette (including `brand`) and ASCII mode recolor or
reshape them consistently.

| # | Component | API | Used for |
|---|-----------|-----|----------|
| 1 | ASCII / braille / pulse loader | `spinner_frame`, `loader_lines` | Animated loading block under the last user message; ultra effort adds a trailing brand gradient and wave strip |
| 2 | Brand gradient rule | `brand_rule` | Gradient headline rules across panels and transcript dividers |
| 3 | Status pill | `pill` | Inverse-colour badges such as the ultra effort pill and proof status |
| 4 | Text gauge | `meter` | Context and budget fill bars |
| 5 | Labeled meter | `labeled_meter` | `label ▓▓▓░░ 42%` rows in the sidebar |
| 6 | Sparkline | `sparkline` | 14-day spend trend in `/spent` and the Spend settings tab |
| 7 | Step rail | `step_rail` | Plan progress in the sidebar (`◉─◐─○` or `#->..`) |
| 8 | Diff stat bar | `diff_stat` | `+12 -3 ▮▮▮` change summary scaled to width |
| 9 | Timeline row | `timeline_row` | Timestamped transcript rows with a shape gutter |
| 10 | Callout | `callout` | Bar-prefixed notes and warnings |
| 11 | Keycap | `keycap` | Inline key hints such as `[y] apply` |
| 12 | Breadcrumb | `breadcrumb` | Context path in dialogs (`true-code › model › session`) |
| 13 | Role / modality tag | `tag` | `[router]`, `[vision]`, `[free]` badges in `/model` choices |
| 14 | Compact ASCII logo | `ascii_logo_small` | 8×4 mark for narrow headers and modal corners |
| 15 | Animated wave strip | `wave` | Ultra-effort activity line, tick-driven |
| 16 | Activity pulse | `activity_bar` | Sliding bar while a tool or model is busy |
| 17 | Counter badge | `counter_badge` | `3/10` progress with an inline meter |
| 18 | Section rule | `section_rule` | `── title ─────` dividers inside panes |
| 19 | Token composition bar | `token_bar` | Input / cache / output split in the session card |
| 20 | Block wordmark | `block_glyph`, `block_word`, `wordmark_spans` | Five-row ASCII `true-code` lettering when the font setting is `block` |

## Interaction with settings

- **Chat → detail** (`compact`, `normal`, `expanded`, also `Ctrl+T`): trims
  assistant output and tool arguments, rewrites the timeline row density and
  hides or shows proof details.
- **Chat → loader / loader_style**: picks the loader animation (`ascii`,
  `braille`, `pulse`) shown under the last user message while thinking or
  calling tools.
- **Chat → timestamps / tool_args**: toggles timeline timestamps and tool
  argument visibility independently of the detail level.
- **Style → font** (`brand`, `mono`, `block`): chooses how the `true-code`
  wordmark renders, including the block glyph wordmark.
- **Effort `ultra`**: gradient-loader, animated transcript and composer
  borders, wave strip and the `◆ ultra` pill.

## Pickers

`/model` opens the model picker built from the static catalogue plus the cached
OpenRouter `/api/v1/models` snapshot, with role tag, modalities, context window
and price per row. `/chats` opens the saved-session picker built from
`.truecode/sessions/<id>/events.jsonl` (title, age, prompt count, spend, model).
