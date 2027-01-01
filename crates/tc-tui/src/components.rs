//! The terminal component kit.
//!
//! Twenty small, composable ASCII/TUI elements for the chat transcript and the
//! screens around it. Every component degrades to an ASCII-safe variant when the
//! active theme asks for it, and every one is a pure function of its inputs (plus
//! a tick counter for animation), so snapshots stay deterministic.
//!
//! 1. [`spinner_frame`] — one frame of an ASCII/braille/pulse loader
//! 2. [`loader_lines`] — the loader block shown under the last user message
//! 3. [`brand_rule`] — a gradient rule that carries a short label
//! 4. [`pill`] — an inverse-colour status badge
//! 5. [`meter`] — a text gauge with configurable width
//! 6. [`labeled_meter`] — `label ▓▓▓░░ 42%`
//! 7. [`sparkline`] — daily spend as `▁▂▃▄▅▆▇█`
//! 8. [`step_rail`] — plan progress as `◉──◐──○`
//! 9. [`diff_stat`] — `+12 -3 ▮▮▮` change summary
//! 10. [`timeline_row`] — timestamped transcript gutter row
//! 11. [`callout`] — bar-prefixed note (`info`, `ok`, `warn`, `error`)
//! 12. [`keycap`] — `[y] apply` key hint chip
//! 13. [`breadcrumb`] — `true-code › model › session`
//! 14. [`tag`] — inline label such as `[router]` or `[vision]`
//! 15. [`ascii_logo_small`] — compact ASCII logo mark
//! 16. [`wave`] — animated wave strip for active thinking
//! 17. [`activity_bar`] — sliding activity pulse
//! 18. [`counter_badge`] — `3/10` progress counter
//! 19. [`section_rule`] — `── title ──────`
//! 20. [`token_bar`] — input / cache / output composition bar

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use tc_config::Effort;

use crate::theme;

/// Frames of the ASCII loader.
const ASCII_FRAMES: [&str; 4] = ["|", "/", "-", "\\"];
/// Frames of the braille loader.
const BRAILLE_FRAMES: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
/// Frames of the pulse loader.
const PULSE_FRAMES: [&str; 4] = ["·", "•", "●", "•"];

/// One frame of the loader animation for the given style.
#[must_use]
pub fn spinner_frame(style: &str, tick: u64) -> &'static str {
    let index = usize::try_from(tick).unwrap_or(0);
    if theme::active().is_ascii() && style == "braille" {
        return ASCII_FRAMES[index % ASCII_FRAMES.len()];
    }
    match style {
        "braille" => BRAILLE_FRAMES[index % BRAILLE_FRAMES.len()],
        "pulse" => PULSE_FRAMES[index % PULSE_FRAMES.len()],
        _ => ASCII_FRAMES[index % ASCII_FRAMES.len()],
    }
}

/// The loader block shown in the transcript while a turn is running.
///
/// Ultra effort makes the label trail across the brand gradient and adds a wave
/// strip, so the extra reasoning level is visible while it is being spent rather
/// than only in the settings screen.
#[must_use]
pub fn loader_lines(label: &str, style: &str, tick: u64, effort: Effort) -> Vec<Line<'static>> {
    let frame = spinner_frame(style, tick);
    let colour = match effort {
        Effort::Off => theme::muted_colour(),
        Effort::Low | Effort::Medium => theme::accent(),
        Effort::High => theme::warn(),
        Effort::Ultra => theme::ultra_colour(usize::try_from(tick % 8).unwrap_or(0), 8, tick),
    };
    let dots = ".".repeat(usize::try_from(tick / 4 % 4).unwrap_or(0) + 1);
    let mut spans = vec![
        Span::styled("  ", Style::new()),
        Span::styled(format!("{frame} "), Style::new().fg(colour).add_modifier(Modifier::BOLD)),
    ];
    if effort == Effort::Ultra {
        let total = label.chars().count().max(1);
        let shift = usize::try_from(tick / 2).unwrap_or(0);
        for (index, ch) in label.chars().enumerate() {
            let position = (index + shift) % total;
            spans.push(Span::styled(
                ch.to_string(),
                Style::new().fg(theme::brand_colour(position, total)).add_modifier(Modifier::BOLD),
            ));
        }
    } else {
        spans.push(Span::styled(label.to_owned(), Style::new().fg(colour)));
    }
    spans.push(Span::styled(dots.clone(), Style::new().fg(theme::muted_colour())));
    spans.push(Span::styled(
        format!("  {}", wave(12, tick)),
        Style::new().fg(theme::muted_colour()),
    ));
    vec![Line::from(spans), Line::raw("")]
}

/// A gradient rule carrying a short label: `── label ─────────`.
#[must_use]
pub fn brand_rule(label: &str, width: usize) -> Line<'static> {
    let prefix = if theme::active().is_ascii() { "-- " } else { "── " };
    let lead = format!("{prefix}{label} ");
    let used = lead.chars().count();
    let tail_len = width.saturating_sub(used);
    let mut spans: Vec<Span<'static>> = vec![Span::raw("  ")];
    spans.push(Span::styled(lead, Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD)));
    let tail_char = if theme::active().is_ascii() { '-' } else { '─' };
    for index in 0..tail_len {
        spans.push(Span::styled(
            tail_char.to_string(),
            Style::new().fg(theme::brand_colour(index, tail_len.max(1))),
        ));
    }
    Line::from(spans)
}

/// An inverse-colour status pill.
#[must_use]
pub fn pill(text: &str, background: Color) -> Span<'static> {
    Span::styled(format!(" {text} "), theme::pill(background))
}

/// A text gauge of `width` cells filled to `fill` (`0.0..=1.0`).
#[must_use]
pub fn meter(fill: f64, width: usize) -> String {
    let clamped = fill.clamp(0.0, 1.0);
    let filled = theme::gauge_full();
    let vacant = theme::gauge_empty();
    let mut bar = String::with_capacity(width);
    let step = if width == 0 { 0.0 } else { 1.0 / f64::from(u32::try_from(width).unwrap_or(1)) };
    for index in 0..width {
        let threshold = f64::from(u32::try_from(index + 1).unwrap_or(u32::MAX)) * step;
        bar.push(if clamped + step / 2.0 >= threshold { filled } else { vacant });
    }
    bar
}

/// `label ▓▓▓░░ 42%` as one line.
#[must_use]
pub fn labeled_meter(label: &str, value: f64, width: usize, colour: Color) -> Line<'static> {
    let fill = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
    Line::from(vec![
        Span::styled(format!("  {label:<8}"), Style::new().fg(theme::muted_colour())),
        Span::styled(meter(fill, width), Style::new().fg(colour)),
        Span::styled(format!(" {:.0}%", fill * 100.0), Style::new().fg(theme::text_colour())),
    ])
}

/// Daily totals as a sparkline.
#[must_use]
pub fn sparkline(values: &[f64]) -> String {
    let ascii = theme::active().is_ascii();
    let glyphs: [char; 8] = if ascii {
        ['.', ':', '-', '=', '+', '*', '#', '@']
    } else {
        ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█']
    };
    let max = values.iter().copied().filter(|value| value.is_finite()).fold(0.0_f64, f64::max);
    let mut out = String::new();
    for value in values {
        let value = if value.is_finite() { value.max(0.0) } else { 0.0 };
        if max <= 0.0 {
            out.push(glyphs[0]);
            continue;
        }
        let target = (value / max * 7.0).round();
        let mut index = 0usize;
        while index < 7 && f64::from(u32::try_from(index).unwrap_or(u32::MAX)) < target {
            index += 1;
        }
        out.push(glyphs[index]);
    }
    out
}

/// A step rail for plan progress: done, active, pending.
#[must_use]
pub fn step_rail(states: &[u8]) -> String {
    let ascii = theme::active().is_ascii();
    let (done, active, pending, line) =
        if ascii { ('#', '>', '.', "-") } else { ('◉', '◐', '○', "─") };
    let symbols: Vec<String> = states
        .iter()
        .map(|state| match state {
            2 => done.to_string(),
            1 => active.to_string(),
            _ => pending.to_string(),
        })
        .collect();
    symbols.join(&format!("{line}{line}"))
}

/// `+12 -3 ▮▮▮`: a compact change summary scaled to `width`.
#[must_use]
pub fn diff_stat(added: usize, removed: usize, width: usize) -> String {
    let total = added + removed;
    let plus = added.saturating_mul(width).checked_div(total).unwrap_or(0);
    let bar = if theme::active().is_ascii() {
        format!("{}{}", "+".repeat(plus), "-".repeat(width.saturating_sub(plus)))
    } else {
        format!("{}{}", "▮".repeat(plus), "▯".repeat(width.saturating_sub(plus)))
    };
    format!("+{added} -{removed} {bar}")
}

/// A timestamped transcript row with a shape gutter.
#[must_use]
pub fn timeline_row(time: &str, marker: &str, colour: Color, text: String) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {time} "), Style::new().fg(theme::muted_colour())),
        Span::styled(format!("{marker} "), Style::new().fg(colour).add_modifier(Modifier::BOLD)),
        Span::styled(text, Style::new().fg(theme::text_colour())),
    ])
}

/// A bar-prefixed callout: `│ ! text`.
#[must_use]
pub fn callout(kind: &str, text: &str) -> Vec<Line<'static>> {
    let (marker, colour) = match kind {
        "ok" => ("+", theme::mint()),
        "warn" => ("!", theme::warn()),
        "error" => ("x", theme::danger()),
        _ => ("i", theme::accent()),
    };
    let bar = if theme::active().is_ascii() { "|" } else { "│" };
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        lines.push(Line::from(vec![
            Span::styled(format!("  {bar} "), Style::new().fg(colour)),
            Span::styled(
                if index == 0 { format!("{marker} {line}") } else { format!("  {line}") },
                Style::new().fg(theme::text_colour()),
            ),
        ]));
    }
    if text.is_empty() {
        lines.push(Line::from(Span::styled(format!("  {bar} {marker}"), Style::new().fg(colour))));
    }
    lines
}

/// A key hint chip: `[y] apply`.
#[must_use]
pub fn keycap(key: &str, label: &str) -> Span<'static> {
    Span::styled(
        format!("[{key}] {label}"),
        Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
    )
}

/// `true-code › model › session`.
#[must_use]
pub fn breadcrumb(parts: &[&str]) -> Line<'static> {
    let separator = if theme::active().is_ascii() { " > " } else { " › " };
    let mut spans = vec![Span::raw("  ")];
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(separator.to_owned(), Style::new().fg(theme::muted_colour())));
        }
        let style = if index == 0 { theme::title() } else { Style::new().fg(theme::text_colour()) };
        spans.push(Span::styled((*part).to_owned(), style));
    }
    Line::from(spans)
}

/// An inline label such as `[router]`, `[vision]` or `[free]`.
#[must_use]
pub fn tag(text: &str, colour: Color) -> Span<'static> {
    Span::styled(format!("[{text}]"), Style::new().fg(colour))
}

/// Compact ASCII logo mark, 8 columns wide, 4 rows tall.
#[must_use]
pub fn ascii_logo_small() -> Vec<Line<'static>> {
    const ROWS: [&str; 4] = ["####### ", "###     ", "####### ", "###     "];
    let ascii = theme::active().is_ascii();
    ROWS.iter()
        .enumerate()
        .map(|(row, text)| {
            let mut spans = vec![Span::raw("  ")];
            for (column, ch) in text.chars().enumerate() {
                let displayed = if ascii || ch == ' ' { ch.to_string() } else { "█".to_owned() };
                spans.push(Span::styled(
                    displayed,
                    Style::new().fg(theme::brand_colour(column + row, 8)),
                ));
            }
            Line::from(spans)
        })
        .collect()
}

/// Animated wave strip, deterministic for a tick.
#[must_use]
pub fn wave(width: usize, tick: u64) -> String {
    let ascii = theme::active().is_ascii();
    let glyphs: [char; 8] = if ascii {
        ['.', ':', '-', '=', '+', '*', '#', '@']
    } else {
        ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█']
    };
    (0..width)
        .map(|index| {
            let phase = (u64::try_from(index).unwrap_or(0) + tick / 2) % 8;
            let mirrored = if phase > 4 { 8 - phase } else { phase };
            glyphs[usize::try_from(mirrored).unwrap_or(0).min(7)]
        })
        .collect()
}

/// A sliding activity pulse for running work.
#[must_use]
pub fn activity_bar(width: usize, tick: u64) -> String {
    if width == 0 {
        return String::new();
    }
    let head = usize::try_from(tick / 2).unwrap_or(0) % width;
    let track = if theme::active().is_ascii() { '-' } else { '─' };
    let head_char = if theme::active().is_ascii() { '#' } else { '━' };
    (0..width).map(|index| if index == head { head_char } else { track }).collect()
}

/// `3/10` counter badge with a small progress meter.
#[must_use]
pub fn counter_badge(done: usize, total: usize) -> Span<'static> {
    let fill = if total == 0 {
        0.0
    } else {
        f64::from(u32::try_from(done).unwrap_or(u32::MAX))
            / f64::from(u32::try_from(total).unwrap_or(u32::MAX))
    };
    Span::styled(
        format!(" {} {}/{} ", meter(fill, 5), done, total),
        Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
    )
}

/// `── title ─────────` section divider.
#[must_use]
pub fn section_rule(title: &str, width: usize) -> Line<'static> {
    let line_char = if theme::active().is_ascii() { '-' } else { '─' };
    let start = format!("  {line_char}{line_char} {title} ");
    let used = start.chars().count();
    let rest = width.saturating_sub(used);
    let mut spans = vec![Span::styled(start, theme::title())];
    for index in 0..rest {
        spans.push(Span::styled(
            line_char.to_string(),
            Style::new().fg(theme::brand_colour(index, rest.max(1))),
        ));
    }
    Line::from(spans)
}

/// Input / cache / output composition bar.
#[must_use]
pub fn token_bar(input: u32, cached: u32, output: u32, width: usize) -> String {
    let total = u64::from(input) + u64::from(cached) + u64::from(output);
    if total == 0 || width == 0 {
        return (if theme::active().is_ascii() { '-' } else { '░' }).to_string().repeat(width);
    }
    let (full, mid, empty) =
        if theme::active().is_ascii() { ('#', '+', '.') } else { ('█', '▓', '░') };
    let mut out = String::with_capacity(width);
    let width_u64 = u64::try_from(width).unwrap_or(u64::MAX);
    let scale = |part: u64| usize::try_from(part * width_u64 / total).unwrap_or(0);
    let input_cells = scale(u64::from(input));
    let cache_cells = scale(u64::from(cached));
    let mut output_cells = scale(u64::from(output));
    while input_cells + cache_cells + output_cells < width {
        output_cells += 1;
    }
    for _ in 0..input_cells {
        out.push(full);
    }
    for _ in 0..cache_cells {
        out.push(mid);
    }
    for _ in 0..output_cells.min(width) {
        out.push(empty);
    }
    out
}

/// Width in characters of a rendered line, ignoring zero-width styles.
#[cfg(test)]
fn line_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|span| span.content.as_ref()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loader_frames_advance_and_are_never_empty() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(spinner_frame("ascii", 0), "|");
        assert_eq!(spinner_frame("ascii", 1), "/");
        assert_ne!(spinner_frame("braille", 0), spinner_frame("braille", 1));
        assert!(!spinner_frame("pulse", 2).is_empty());
    }

    #[test]
    fn the_loader_block_mentions_the_label_and_changes_with_effort() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let text = line_text(&loader_lines("thinking", "ascii", 0, Effort::Off)[0]);
        assert!(text.contains("thinking"));
        let ultra_line = &loader_lines("thinking", "ascii", 0, Effort::Ultra)[0];
        assert!(line_text(ultra_line).contains("thinking"));
        assert!(
            ultra_line.spans.len()
                > loader_lines("thinking", "ascii", 0, Effort::Off)[0].spans.len(),
            "ultra effort should use the animated gradient spans"
        );
    }

    #[test]
    fn the_meter_respects_its_width_at_both_ends() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(meter(0.0, 10).chars().count(), 10);
        assert_eq!(meter(1.0, 10), "▓".repeat(10));
        assert_eq!(meter(5.0, 10), "▓".repeat(10));
    }

    #[test]
    fn the_sparkline_uses_the_highest_value_as_the_top_glyph() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let line = sparkline(&[0.0, 0.5, 1.0]);
        assert_eq!(line.chars().count(), 3);
        assert_eq!(line.chars().last(), Some('█'));
    }

    #[test]
    fn the_step_rail_reflects_every_state() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let rail = step_rail(&[2, 1, 0]);
        assert!(rail.contains('◉'));
        assert!(rail.contains('◐'));
        assert!(rail.contains('○'));
    }

    #[test]
    fn the_diff_stat_scales_and_never_overflows() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let text = diff_stat(10, 5, 9);
        assert!(text.starts_with("+10 -5 "));
        assert_eq!(text.split(' ').nth(2).expect("bar").chars().count(), 9);
    }

    #[test]
    fn the_token_bar_always_has_the_requested_width() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(token_bar(100, 200, 50, 12).chars().count(), 12);
        assert_eq!(token_bar(0, 0, 0, 8).chars().count(), 8);
    }

    #[test]
    fn the_remaining_components_produce_stable_output() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(ascii_logo_small().len(), 4);
        assert_eq!(wave(12, 3).chars().count(), 12);
        assert_eq!(activity_bar(9, 4).chars().count(), 9);
        assert!(line_text(&brand_rule("spent", 40)).contains("spent"));
        assert!(line_text(&section_rule("tokens", 40)).contains("tokens"));
        assert!(
            line_text(&breadcrumb(&["true-code", "openrouter", "auto"])).contains("openrouter")
        );
        assert!(line_text(&labeled_meter("context", 0.5, 10, theme::mint())).contains("50%"));
        assert!(
            line_text(&timeline_row("12:00", "●", theme::mint(), "ok".to_owned()))
                .contains("12:00")
        );
        assert!(line_text(&callout("warn", "careful")[0]).contains("careful"));
        assert!(line_text(&Line::from(vec![keycap("y", "apply")])).contains("[y] apply"));
        assert!(line_text(&Line::from(vec![pill("live", theme::accent())])).contains("live"));
        assert!(line_text(&Line::from(vec![tag("router", theme::accent())])).contains("[router]"));
        assert!(line_text(&Line::from(vec![counter_badge(3, 10)])).contains("3/10"));
    }
}
