//! Rendering.
//!
//! Layout, top to bottom:
//!
//! ```text
//! ╭ transcript ─────────────────────────────╮ ╭ session ──────────╮
//! │ ❯ you › refactor the auth module        │ │ model    …        │
//! │ ◆ tc  › I changed the error handling…   │ │ mode     write    │
//! │   │ thinking…                           │ │ effort   ultra    │
//! │                                         │ │ spent    $0.12    │
//! │                                         │ ╭ plan ─────────────╮
//! │                                         │ │ ◉──◐──○           │
//! ╰ ctx ▓▓▓░░░░░░░ 12.4k · cache 62% · $0.12/5.00 ╯ ╭ proof ────────────╮
//! ╭ message ────────────────────────────────╮ │ ● VERIFIED        │
//! │ ❯ refactor the auth module▏             │ ╰───────────────────╯
//! ╰ Enter send · Esc abort · / commands ────╯
//! ```
//!
//! There is no duplicated header bar: the model, mode, effort, cost and rules
//! live in the session card, and status lives on the transcript title, so each
//! fact appears once.
//!
//! Accessibility rules that are not negotiable here: no blinking, never colour as
//! the only carrier of meaning (roles also have shape gutters), and every state is
//! legible on a monochrome terminal. Every colour comes from the active theme, so
//! a live preview in the settings screen repaints the whole interface.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, Padding, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
    Wrap,
};
use tc_agent::{Effect, Proof, Risk};
use tc_config::{ModelRole, about};
use tc_tools::TodoStatus;

use crate::app::{
    ABOUT_TABS, AboutState, App, COLOR_FIELDS, ChatPickerState, CommandPaletteState,
    DiffReviewState, Entry, ErrorDrawerState, MarkerKind, ModelPickerState, PendingApproval,
    SETTINGS_TABS, SettingsState, Status, TimelineState, ToolState, WorktreeSwitcherState,
};
use crate::components;
use crate::theme;

/// Number of segments in the context gauge.
const GAUGE_WIDTH: usize = 10;

/// Width of one gauge segment as a fraction of the whole.
const GAUGE_STEP: f64 = 1.0 / 10.0;

/// Share of the screen the confirmation modal occupies, in percent.
const MODAL_WIDTH_PERCENT: u16 = 96;
/// Share of the screen the confirmation modal occupies, in percent.
const MODAL_HEIGHT_PERCENT: u16 = 78;

/// Minimum width before the session sidebar is shown.
const SIDEBAR_MIN_WIDTH: u16 = 104;

/// Blank columns kept between transcript text and the right frame so wrapped
/// lines never touch the border.
const TRANSCRIPT_RIGHT_GUTTER: usize = 2;

/// Draws the whole frame.
pub fn draw(frame: &mut Frame, app: &App) {
    if let Some(colour) = theme::background() {
        frame.render_widget(Block::default().style(Style::new().bg(colour)), frame.area());
    }

    if let Some(state) = &app.settings {
        draw_settings(frame, frame.area(), state);
        return;
    }

    if let Some(state) = &app.about {
        draw_about(frame, frame.area(), state);
        return;
    }

    if let Some(state) = &app.model_picker {
        draw_model_picker(frame, frame.area(), state);
        return;
    }

    if let Some(state) = &app.chats {
        draw_chat_picker(frame, frame.area(), state);
        return;
    }

    let [body, input] =
        Layout::vertical([Constraint::Min(6), Constraint::Length(3)]).areas(frame.area());

    if body.width >= SIDEBAR_MIN_WIDTH && body.height >= 12 {
        let [main, side] = Layout::horizontal([Constraint::Min(40), Constraint::Length(34)])
            .spacing(1)
            .areas(body);
        draw_transcript(frame, main, app);
        draw_sidebar(frame, side, app);
    } else {
        draw_transcript(frame, body, app);
    }

    draw_input(frame, input, app);

    if app.pending.is_none() && app.question.is_none() {
        draw_palette(frame, input, app);
    }

    // Labs modals sit above the transcript but below a pending approval: an
    // approval or safety warning must never be hidden by another panel.
    if let Some(state) = &app.palette {
        draw_command_palette(frame, frame.area(), state, app.ascii_ui());
    }
    if let Some(state) = &app.diff_review {
        draw_diff_review(frame, frame.area(), state);
    }
    if let Some(state) = &app.timeline {
        draw_timeline(frame, frame.area(), state, app.ascii_ui());
    }
    if let Some(state) = &app.error_drawer {
        draw_error_drawer(frame, frame.area(), state);
    }
    if let Some(state) = &app.worktrees {
        draw_worktree_switcher(frame, frame.area(), state, app.ascii_ui());
    }
    if let Some(text) = &app.budget_editor {
        draw_budget_editor(frame, frame.area(), text);
    }

    // Drawn last so it sits above everything: a confirmation that can be missed
    // behind other content is not a confirmation.
    if let Some(pending) = &app.pending {
        draw_approval(frame, frame.area(), pending, app);
    } else if let Some(question) = &app.question {
        draw_question(frame, frame.area(), question);
    }
}

/// Renders text as one span per character, coloured along the mesh brand
/// gradient (amber -> jade -> azure), the same one the website uses.
fn gradient_spans(text: &str, bold: bool) -> Vec<Span<'static>> {
    let width = text.chars().count();
    text.chars()
        .enumerate()
        .map(|(index, ch)| {
            let mut style = Style::new().fg(theme::brand_colour(index, width));
            if bold && theme::bold() {
                style = style.add_modifier(Modifier::BOLD);
            }
            Span::styled(ch.to_string(), style)
        })
        .collect()
}

/// The brand wordmark in the active TrueCode heading font: gradient (`brand`),
/// plain monospace (`mono`), accent-coloured (`block`, which also gets ASCII
/// block letters in the welcome screen), wide caps (`wide`), underlined
/// (`underlined`) or plain accent without bold/gradient (`clean`).
fn wordmark_spans(text: &str, bold: bool) -> Vec<Span<'static>> {
    let heavy = bold && theme::bold();
    match theme::font().as_str() {
        "mono" => vec![Span::styled(
            text.to_owned(),
            if heavy { theme::title() } else { Style::new().fg(theme::text_colour()) },
        )],
        "block" => {
            let mut style = Style::new().fg(theme::on_accent()).bg(theme::accent());
            if heavy {
                style = style.add_modifier(Modifier::BOLD);
            }
            vec![Span::styled(text.to_owned(), style)]
        }
        "wide" => {
            let spaced =
                text.to_uppercase().chars().map(|ch| ch.to_string()).collect::<Vec<_>>().join(" ");
            let mut style = Style::new().fg(theme::accent());
            if heavy {
                style = style.add_modifier(Modifier::BOLD);
            }
            vec![Span::styled(spaced, style)]
        }
        "underlined" => {
            let mut style = Style::new().fg(theme::accent()).add_modifier(Modifier::UNDERLINED);
            if heavy {
                style = style.add_modifier(Modifier::BOLD);
            }
            vec![Span::styled(text.to_owned(), style)]
        }
        "clean" => vec![Span::styled(text.to_owned(), Style::new().fg(theme::accent()))],
        _ => gradient_spans(text, bold),
    }
}

/// Five-row ASCII block letters for the TrueCode `block` font.
fn block_glyph(ch: char) -> Option<[&'static str; 5]> {
    let glyph = match ch {
        't' => ["▀█▀", " █ ", " █ ", " █ ", " █ "],
        'r' => ["█▀▄", "█▀ ", "█  ", "█  ", "█  "],
        'u' => ["█ █", "█ █", "█ █", "█ █", "▀▀▀"],
        'e' => ["▀█▀", "█▀ ", "█▀ ", "█  ", "▀▀▀"],
        '-' => ["   ", "   ", "▀▀▀", "   ", "   "],
        'c' => ["▀▀▀", "█  ", "█  ", "█  ", "▀▀▀"],
        'o' => ["▀█▀", "█ █", "█ █", "█ █", "▀▀▀"],
        'd' => ["█▀▄", "█ █", "█ █", "█ █", "▀▀▀"],
        's' => ["▀▀▀", "█  ", "▀█▀", "  █", "▀▀▀"],
        'i' => ["█", "█", "█", "█", "█"],
        'n' => ["█▀▄", "█ █", "█ █", "█ █", "█ █"],
        'g' => ["▀▀▀", "█ █", "█ █", "▀▀█", "  █"],
        'a' => ["▀█▀", "█ █", "▀▀▀", "█ █", "█ █"],
        'b' => ["█▀▄", "█ █", "█▀ ", "█ █", "▀▀▀"],
        ' ' => [" ", " ", " ", " ", " "],
        _ => return None,
    };
    Some(glyph)
}

/// Renders `text` in the block font, one span per row. Returns `None` when a
/// character has no block glyph.
fn block_word(text: &str) -> Option<Vec<Line<'static>>> {
    let glyphs: Vec<[&'static str; 5]> =
        text.chars().map(block_glyph).collect::<Option<Vec<_>>>()?;
    let mut rows = Vec::with_capacity(5);
    for row in 0..5 {
        let mut spans = vec![Span::raw("  ")];
        for (column, glyph) in glyphs.iter().enumerate() {
            for ch in glyph[row].chars() {
                spans.push(Span::styled(
                    ch.to_string(),
                    Style::new().fg(theme::brand_colour(column, glyphs.len().max(1))),
                ));
            }
            spans.push(Span::raw(" "));
        }
        rows.push(Line::from(spans));
    }
    Some(rows)
}

/// The logo mark as terminal art, coloured by the active theme and logo style.
///
/// `gradient` runs the brand gradient across the cells, `solid` paints it in the
/// logo colour, and `minimal` returns a single wordmark line. ASCII terminals get
/// a character grid instead of Unicode half blocks.
fn logo_art() -> Vec<Line<'static>> {
    let active = theme::active();
    if active.logo_style == "minimal" {
        let mut line =
            vec![Span::raw("  "), Span::styled(format!(" {} ", theme::mark()), theme::title())];
        line.extend(gradient_spans(&format!("{} ", about::NAME), true));
        return vec![Line::from(line)];
    }

    let gradient = active.logo_style != "solid";
    let colour_at = |column: usize, width: usize| {
        if gradient {
            theme::gradient_between(active.logo, active.accent_alt, column, width)
        } else {
            active.logo
        }
    };

    let mut lines = Vec::new();
    if active.is_ascii() {
        for pair in theme::LOGO_PIXELS.chunks(2) {
            let top = pair[0].as_bytes();
            let bottom = pair.get(1).map_or(&[][..], |row| row.as_bytes());
            let mut spans = vec![Span::raw("  ")];
            for (column, _) in top.iter().enumerate() {
                let upper = top[column] == b'#';
                let lower = bottom.get(column) == Some(&b'#');
                let ch = if upper || lower { '#' } else { ' ' };
                spans.push(Span::styled(
                    ch.to_string(),
                    Style::new().fg(colour_at(column, top.len())),
                ));
            }
            lines.push(Line::from(spans));
        }
    } else {
        for row in theme::LOGO_HALF {
            let mut spans = vec![Span::raw("  ")];
            for (column, ch) in row.chars().enumerate() {
                let style = if ch == ' ' {
                    Style::new()
                } else {
                    Style::new().fg(colour_at(column, row.chars().count()))
                };
                spans.push(Span::styled(ch.to_string(), style));
            }
            lines.push(Line::from(spans));
        }
    }
    lines
}

/// Draws the transcript, framed by the context and cost line.
fn draw_transcript(frame: &mut Frame, area: Rect, app: &App) {
    let ultra = app.effort == tc_config::Effort::Ultra;
    let border_colour = if ultra {
        theme::ultra_soft_colour(0, 8, app.tick)
    } else if app.status == Status::Working {
        theme::accent()
    } else {
        theme::border_colour()
    };
    let mut title_spans = vec![Span::styled(" transcript ", theme::title())];
    if ultra {
        title_spans.push(Span::styled(
            format!("{} ultra ", theme::mark()),
            Style::new().fg(theme::ultra_soft_colour(0, 8, app.tick)).add_modifier(Modifier::BOLD),
        ));
    }
    let chip = status_chip(app);
    if !chip.is_empty() {
        title_spans.push(Span::styled(chip, theme::muted()));
    }
    if app.focus_mode {
        title_spans.push(Span::styled(" · FOCUS ", Style::new().fg(theme::accent())));
    }
    if app.accessible_mode {
        title_spans.push(Span::styled(" · ACCESSIBLE ", theme::muted()));
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(Style::new().fg(border_colour))
        .title(Line::from(title_spans))
        .title_bottom(context_line(app));

    // `app.scroll` counts lines up from the bottom: 0 follows the newest output,
    // a larger value looks further back. Rendering needs the offset from the
    // top, so the wrapped line count decides where the window starts.
    let inner_width = area.width.saturating_sub(2).max(1);
    let width = usize::from(inner_width);
    let inner_height = usize::from(area.height.saturating_sub(2));
    let lines: Vec<Line<'_>> = if app.entries.is_empty() {
        welcome_lines()
    } else {
        let last_user = app.entries.iter().rposition(|entry| matches!(entry, Entry::User(_)));
        let mut out: Vec<Line<'_>> = Vec::new();
        for (index, entry) in app.entries.iter().enumerate() {
            let time = if app.ui.timestamps {
                app.entry_times.get(index).map(String::as_str).filter(|time| !time.is_empty())
            } else {
                None
            };
            let lines = entry_lines(entry, width, app, time);
            if app.focus_mode && last_user.is_some_and(|last| index < last) {
                out.extend(lines.into_iter().map(dim_line));
            } else {
                out.extend(lines);
            }
            if Some(index) == last_user && app.status == Status::Working && app.ui.loader {
                out.extend(components::loader_lines(
                    loader_label(app),
                    app.ui.loader(),
                    app.tick,
                    app.effort,
                ));
            }
        }
        out
    };
    let total = Paragraph::new(lines.clone()).wrap(Wrap { trim: false }).line_count(inner_width);
    let max_offset = total.saturating_sub(inner_height);
    let offset = max_offset.saturating_sub(usize::from(app.scroll));

    let paragraph = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false })
        .scroll((u16::try_from(offset).unwrap_or(u16::MAX), 0));
    frame.render_widget(paragraph, area);

    if app.lab_enabled("transcript-minimap") && area.width > 4 && area.height > 3 {
        draw_minimap(frame, area, app);
    } else if max_offset > 0 && area.width > 3 && area.height > 3 {
        let mut state = ScrollbarState::new(max_offset).position(offset);
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .thumb_symbol("┃")
            .style(Style::new().fg(theme::muted_colour()));
        frame.render_stateful_widget(
            bar,
            area.inner(ratatui::layout::Margin::new(0, 1)),
            &mut state,
        );
    }
}

/// Applies the dim style used by focus mode to an already rendered line.
fn dim_line(line: Line<'static>) -> Line<'static> {
    let spans: Vec<Span<'static>> = line
        .spans
        .into_iter()
        .map(|span| {
            let style = span.style.fg(theme::muted_colour()).add_modifier(Modifier::DIM);
            Span::styled(span.content.into_owned(), style)
        })
        .collect();
    Line::from(spans)
}

/// Draws the right-edge transcript minimap keyed to turns, changes, failures and
/// pending approvals.
fn draw_minimap(frame: &mut Frame, area: Rect, app: &App) {
    let markers = app.minimap_markers();
    if markers.is_empty() || area.height < 4 {
        return;
    }
    let inner = area.inner(ratatui::layout::Margin::new(0, 1));
    let height = usize::from(inner.height).max(1);
    let total = app.entries.len().max(1);
    let ascii = app.ascii_ui();
    let mut rows: Vec<Line<'static>> = (0..height).map(|_| Line::raw(" ")).collect();
    if !ascii {
        for row in &mut rows {
            *row = Line::from(Span::styled("│", Style::new().fg(theme::muted_colour())));
        }
    }
    for (marker_index, marker) in markers.iter().enumerate() {
        let row = (marker.entry_index.saturating_mul(height) / total).min(height - 1);
        let symbol = match marker.kind {
            MarkerKind::Turn => {
                if ascii {
                    "o"
                } else {
                    "●"
                }
            }
            MarkerKind::Change => {
                if ascii {
                    "+"
                } else {
                    "◆"
                }
            }
            MarkerKind::Failure => {
                if ascii {
                    "x"
                } else {
                    "✗"
                }
            }
            MarkerKind::Approval => "!",
        };
        let selected = app.minimap_focus == Some(marker_index);
        let colour = match marker.kind {
            MarkerKind::Turn => theme::accent(),
            MarkerKind::Change => theme::mint(),
            MarkerKind::Failure => theme::danger(),
            MarkerKind::Approval => theme::warn(),
        };
        let style = if selected {
            Style::new().fg(theme::on_accent()).bg(colour).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(colour)
        };
        rows[row] = Line::from(Span::styled(symbol, style));
    }
    let rect = Rect {
        x: inner.x + inner.width.saturating_sub(1),
        y: inner.y,
        width: 1,
        height: inner.height,
    };
    frame.render_widget(Paragraph::new(rows), rect);
}

/// Label for the transcript loader, based on what the run is doing.
fn loader_label(app: &App) -> &'static str {
    let running_tool = app.entries.iter().rev().find_map(|entry| match entry {
        Entry::Tool { state, .. } => Some(*state == ToolState::Running),
        Entry::Assistant(_) | Entry::Proof(_) => Some(false),
        Entry::User(_) => None,
    });
    if running_tool == Some(true) { "working with tools" } else { "thinking" }
}

/// A short status word shown beside the transcript title.
fn status_chip(app: &App) -> String {
    match app.status {
        Status::Idle => String::new(),
        Status::Working => "working… Esc aborts".to_owned(),
        Status::BudgetExhausted => "budget reached".to_owned(),
    }
}

/// Builds the accounting line shown in the bottom border of the transcript.
fn context_line(app: &App) -> Line<'static> {
    let fill = app.context_fill();
    let cache = app
        .usage
        .cache_hit_rate()
        .map_or_else(|| "cache —".to_owned(), |rate| format!("cache {:.0}%", rate * 100.0));
    let bar = if app.ascii_ui() { gauge_ascii(fill) } else { gauge(fill) };
    let mut spans = vec![
        Span::styled(" ctx ", theme::muted()),
        Span::styled(bar, Style::new().fg(gauge_colour(fill))),
        Span::styled(
            format!(
                " {}/{} {:.0}% ",
                format_tokens(app.context_tokens()),
                format_tokens(app.context_window),
                fill * 100.0
            ),
            theme::muted(),
        ),
        Span::styled("· ", theme::muted()),
        Span::styled(format!("{cache} "), theme::muted()),
        Span::styled("· ", theme::muted()),
        Span::styled(app.cost.display(), Style::new().fg(cost_colour(app))),
        Span::styled(format!("/{:.2} ", app.budget.session_limit_usd), theme::muted()),
    ];
    if app.lab_enabled("cost-heatbar") {
        spans.push(Span::styled("· ", theme::muted()));
        spans.push(Span::styled(app.cost_heatbar_text(), theme::muted()));
    }
    Line::from(spans)
}

/// ASCII-only gauge used by accessible mode.
fn gauge_ascii(fill: f64) -> String {
    let clamped = fill.clamp(0.0, 1.0);
    let mut filled = 0_usize;
    let mut threshold = 0.0_f64;
    for _ in 0..GAUGE_WIDTH {
        threshold += GAUGE_STEP;
        if clamped >= threshold - GAUGE_STEP / 2.0 {
            filled += 1;
        }
    }
    format!("{}{}", "#".repeat(filled), "-".repeat(GAUGE_WIDTH.saturating_sub(filled)))
}

/// Draws the session sidebar: what this session is, what it is doing, and what
/// it has proven.
fn draw_sidebar(frame: &mut Frame, area: Rect, app: &App) {
    let session_height = if app.notice.is_some() { 14 } else { 12 };
    let plan_height = if app.plan.is_empty() {
        4
    } else {
        u16::try_from(app.plan.len() + 3).unwrap_or(7).clamp(5, 10)
    };
    let [session, plan, proof] = Layout::vertical([
        Constraint::Length(session_height),
        Constraint::Length(plan_height),
        Constraint::Min(5),
    ])
    .areas(area);

    draw_session_card(frame, session, app);
    draw_plan_card(frame, plan, app);
    draw_proof_card(frame, proof, app);
}

/// The session card: model, mode, rules, spend, tokens, cache and context.
fn draw_session_card(frame: &mut Frame, area: Rect, app: &App) {
    let effort_colour = match app.effort {
        tc_config::Effort::Ultra => theme::ultra_soft_colour(0, 8, app.tick),
        tc_config::Effort::High => theme::warn(),
        tc_config::Effort::Off => theme::muted_colour(),
        _ => theme::accent(),
    };
    let effort_value = if app.effort == tc_config::Effort::Ultra {
        format!("{} {}", app.effort.label(), theme::mark())
    } else {
        app.effort.label().to_owned()
    };
    let mut lines = vec![
        kv("model", shorten(&app.model, 20), theme::text()),
        kv("mode", app.mode.label().to_owned(), Style::new().fg(mode_colour(app.mode))),
        kv("effort", effort_value, Style::new().fg(effort_colour).add_modifier(Modifier::BOLD)),
        kv("rules", format!("{} checked", app.rules), theme::text()),
        kv(
            "labs",
            shorten(&app.labs_status_line(), 26),
            Style::new().fg(if app.labs_enabled.is_empty() {
                theme::muted_colour()
            } else {
                theme::accent()
            }),
        ),
        kv(
            "spent",
            format!("{} / ${:.2}", app.cost.display(), app.budget.session_limit_usd),
            Style::new().fg(cost_colour(app)),
        ),
        kv(
            "tokens Σ",
            format!(
                "in {} · out {}",
                format_tokens(app.usage.total_input()),
                format_tokens(app.usage.output_tokens)
            ),
            theme::text(),
        ),
        kv(
            "cache",
            app.usage
                .cache_hit_rate()
                .map_or_else(|| "—".to_owned(), |rate| format!("{:.0}% hit", rate * 100.0)),
            theme::text(),
        ),
        kv(
            "context",
            format!(
                "{:.0}% · {}/{}",
                app.context_fill() * 100.0,
                format_tokens(app.context_tokens()),
                format_tokens(app.context_window)
            ),
            Style::new().fg(gauge_colour(app.context_fill())),
        ),
        kv("theme", app.theme_config.name.clone(), Style::new().fg(theme::accent())),
    ];
    if let Some(notice) = &app.notice {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!(" ! {}", shorten(notice, 26)),
            Style::new().fg(theme::warn()),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(card(" session ", theme::border_colour()))
            .wrap(Wrap { trim: false }),
        area,
    );
}

/// The plan card: the model's checklist and its progress.
fn draw_plan_card(frame: &mut Frame, area: Rect, app: &App) {
    let (done, total) = app.plan_progress();
    let title = if total == 0 { " plan ".to_owned() } else { format!(" plan  {done}/{total} ") };
    let lines: Vec<Line<'static>> = if app.plan.is_empty() {
        vec![Line::from(Span::styled(" No plan yet.", theme::muted()))]
    } else {
        let states: Vec<u8> = app
            .plan
            .iter()
            .map(|item| match item.status {
                TodoStatus::Completed => 2,
                TodoStatus::InProgress => 1,
                TodoStatus::Pending | TodoStatus::Cancelled => 0,
            })
            .collect();
        let mut lines = vec![Line::from(vec![
            Span::raw(" "),
            Span::styled(components::step_rail(&states), Style::new().fg(theme::accent())),
        ])];
        lines.extend(app.plan.iter().map(|item| {
            let colour = todo_colour(item.status);
            let text_colour = if item.status == TodoStatus::Completed {
                theme::muted_colour()
            } else {
                theme::text_colour()
            };
            Line::from(vec![
                Span::styled(format!(" {} ", item.status.marker()), Style::new().fg(colour)),
                Span::styled(shorten(&item.content, 28), Style::new().fg(text_colour)),
            ])
        }));
        lines
    };
    frame.render_widget(Paragraph::new(lines).block(card(&title, theme::border_colour())), area);
}

/// The proof card: the verdict of the most recent run.
fn draw_proof_card(frame: &mut Frame, area: Rect, app: &App) {
    let mut lines = Vec::new();
    match app.last_proof() {
        Some(proof) => {
            let verdict = proof.verdict();
            let colour = if verdict.is_alarming() { theme::danger() } else { theme::mint() };
            lines.push(Line::from(vec![
                Span::styled(format!(" {} ", theme::dot()), Style::new().fg(colour)),
                Span::styled(
                    verdict.label().to_owned(),
                    Style::new().fg(colour).add_modifier(Modifier::BOLD),
                ),
            ]));
            lines.push(Line::from(Span::styled(
                format!(" {} file(s) changed", proof.changed.len()),
                theme::muted(),
            )));
            let ok = proof.checks.iter().filter(|check| check.passed()).count();
            lines.push(Line::from(Span::styled(
                format!(" {ok}/{} check(s) passed", proof.checks.len()),
                theme::muted(),
            )));
            if !proof.violations.is_empty() {
                lines.push(Line::from(Span::styled(
                    format!(" {} rule(s) broken", proof.violations.len()),
                    Style::new().fg(theme::danger()),
                )));
            }
        }
        None => lines.push(Line::from(Span::styled(" Nothing proven yet.", theme::muted()))),
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(card(" proof ", theme::border_colour()))
            .wrap(Wrap { trim: false }),
        area,
    );
}

/// A card with a coloured border and a title.
fn card(title: &str, colour: Color) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(Style::new().fg(colour))
        .title(Line::from(Span::styled(title.to_owned(), theme::title())))
}

/// One `label  value` line for a sidebar card.
fn kv(label: &str, value: String, style: Style) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:<8}"), theme::muted()),
        Span::styled(value, style),
    ])
}

/// Truncates `text` to at most `max` characters, adding an ellipsis.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// Draws the comprehension question.
///
/// No score, no streak, no badge: gamification measurably lowered both intrinsic
/// motivation and exam performance. This is a question and an explanation.
fn cover_background(frame: &mut Frame) {
    let area = frame.area();
    if let Some(colour) = theme::background() {
        frame.render_widget(Block::default().style(Style::new().bg(colour)), area);
    } else {
        frame.render_widget(Clear, area);
    }
}

fn draw_question(frame: &mut Frame, area: Rect, question: &tc_agent::Question) {
    // Sized to the content: a full-height modal for two options looks broken.
    let wanted = u16::try_from(question.options.len()).unwrap_or(4) + 8;
    let modal = centred_height(area, MODAL_WIDTH_PERCENT, wanted);
    cover_background(frame);
    frame.render_widget(Clear, modal);

    let mut lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            format!("  {}", question.question),
            Style::new().fg(theme::text_colour()).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
    ];

    for (index, option) in question.options.iter().enumerate() {
        lines.push(Line::from(vec![
            Span::styled(
                format!("   {}  ", index + 1),
                Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(option.clone(), theme::text()),
        ]));
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(Style::new().fg(theme::accent_alt()))
        .style(Style::new().bg(theme::surface()))
        .title(Span::styled(
            format!(" {} {} ", theme::mark(), question.concept),
            Style::new().fg(theme::accent_alt()).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::from(Span::styled(
            "  Press a number to answer  ·  Esc to skip  ",
            theme::text(),
        )));

    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), modal);
}

/// Colour for a model role badge.
fn role_colour(role: ModelRole) -> Color {
    match role {
        ModelRole::Chat => theme::mint(),
        ModelRole::Router => theme::accent(),
        ModelRole::Image | ModelRole::Video | ModelRole::Audio => theme::warn(),
        ModelRole::Decision => theme::accent_alt(),
        ModelRole::Embedding => theme::muted_colour(),
    }
}

/// Draws the `/model` picker with role, modality, context and price tags.
fn draw_model_picker(frame: &mut Frame, area: Rect, state: &ModelPickerState) {
    let modal = centred(area, 90, 80);
    cover_background(frame);
    frame.render_widget(Clear, modal);

    let rows = usize::from(modal.height.saturating_sub(3)).max(1);
    let start = window_start(state.selected, rows, state.choices.len());
    let mut lines: Vec<Line<'static>> = vec![
        Line::from(vec![
            Span::styled("  provider ", theme::muted()),
            Span::styled(
                state.provider.clone(),
                Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    " · {} choice(s) · ↑/↓ move · Enter switch · Esc close",
                    state.choices.len()
                ),
                theme::muted(),
            ),
        ]),
        Line::raw(""),
    ];
    for (index, choice) in state.choices.iter().enumerate().skip(start).take(rows.saturating_sub(2))
    {
        let chosen = index == state.selected;
        let marker = if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
        let mut spans = vec![
            Span::styled(marker, Style::new().fg(theme::accent())),
            Span::styled(
                format!("{:<44}", shorten(&choice.id, 44)),
                Style::new()
                    .fg(if chosen { theme::accent() } else { theme::text_colour() })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            components::tag(&choice.role_tag(), role_colour(choice.role)),
            Span::raw(" "),
            Span::styled(format!("{:<22}", shorten(&choice.modalities(), 22)), theme::muted()),
            Span::raw(" "),
            Span::styled(format!("{:<6}", choice.context_label()), theme::muted()),
            Span::styled(
                choice.price_label(),
                Style::new().fg(if choice.free { theme::mint() } else { theme::muted_colour() }),
            ),
        ];
        if chosen {
            spans
                .push(Span::styled(format!(" {}", theme::dot()), Style::new().fg(theme::accent())));
        }
        lines.push(Line::from(spans));
    }
    if state.choices.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No models match. Type /model <id> directly, or try a different filter.",
            theme::muted(),
        )));
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(theme::border_focus())
        .style(Style::new().bg(theme::surface()))
        .title(Line::from(Span::styled(" models ", theme::title())));
    frame.render_widget(Paragraph::new(lines).block(block), modal);
}

/// Draws the `/chats` picker: saved conversations, newest first.
fn draw_chat_picker(frame: &mut Frame, area: Rect, state: &ChatPickerState) {
    let modal = centred(area, 88, 74);
    cover_background(frame);
    frame.render_widget(Clear, modal);

    let rows = usize::from(modal.height.saturating_sub(3)).max(1);
    let start = window_start(state.selected, rows, state.chats.len());
    let mut lines: Vec<Line<'static>> = vec![
        Line::from(vec![
            Span::styled("  saved chats ", theme::title()),
            Span::styled(
                format!("· {} found · ↑/↓ move · Enter resume · Esc close", state.chats.len()),
                theme::muted(),
            ),
        ]),
        Line::raw(""),
    ];
    for (index, chat) in state.chats.iter().enumerate().skip(start).take(rows.saturating_sub(2)) {
        let chosen = index == state.selected;
        let marker = if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
        lines.push(Line::from(vec![
            Span::styled(marker, Style::new().fg(theme::accent())),
            Span::styled(
                format!("{:<40}", shorten(&chat.title, 40)),
                Style::new()
                    .fg(if chosen { theme::accent() } else { theme::text_colour() })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(format!("{:<10}", chat.modified), theme::muted()),
            Span::raw(" "),
            Span::styled(format!("{} prompt(s) ", chat.prompts), theme::muted()),
            Span::styled(format!("${:.2} ", chat.cost_usd), Style::new().fg(theme::mint())),
            Span::styled(shorten(&chat.model, 28), Style::new().fg(theme::accent_alt())),
        ]));
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(theme::border_focus())
        .style(Style::new().bg(theme::surface()))
        .title(Line::from(Span::styled(" chats ", theme::title())));
    frame.render_widget(Paragraph::new(lines).block(block), modal);
}

/// Draws the change-confirmation modal.
#[allow(clippy::too_many_lines)]
fn draw_approval(frame: &mut Frame, area: Rect, pending: &PendingApproval, app: &App) {
    let modal = centred(area, MODAL_WIDTH_PERCENT, MODAL_HEIGHT_PERCENT);
    cover_background(frame);
    frame.render_widget(Clear, modal);
    let split = app.lab_enabled("split-diff");
    let mut body;
    let mut accent;
    let title;
    match &pending.request.effect {
        Effect::Write(diff) if split => {
            title = format!(" {} · split diff ", diff.summary());
            body = split_diff_lines(
                &diff.text,
                &pending.hunk_accept,
                pending.selected_hunk,
                usize::from(modal.width.saturating_sub(6)),
            );
            accent = theme::accent();
        }
        Effect::Write(diff) => {
            title = format!(" {} ", diff.summary());
            body = diff_lines(&diff.text);
            accent = theme::accent();
        }
        Effect::Execute { command, risk } => {
            let mut lines = vec![
                Line::raw(""),
                Line::from(Span::styled(
                    format!("  $ {command}"),
                    Style::new().fg(theme::text_colour()).add_modifier(Modifier::BOLD),
                )),
                Line::raw(""),
            ];
            let tone = match risk {
                Risk::Normal => theme::accent(),
                Risk::High { reason } => {
                    lines.push(Line::from(Span::styled(
                        format!("  ! This {reason}."),
                        Style::new().fg(theme::danger()).add_modifier(Modifier::BOLD),
                    )));
                    lines.push(Line::raw(""));
                    theme::danger()
                }
            };
            title = " run a command ".to_owned();
            body = lines;
            accent = tone;
        }
        Effect::Fetch { url } => {
            title = " fetch a URL ".to_owned();
            body = vec![
                Line::raw(""),
                Line::from(Span::styled(
                    format!("  GET {url}"),
                    Style::new().fg(theme::text_colour()).add_modifier(Modifier::BOLD),
                )),
                Line::raw(""),
                Line::from(Span::styled(
                    "  A network request leaves this machine. Nothing is written to your project.",
                    theme::muted(),
                )),
                Line::raw(""),
            ];
            accent = theme::accent_alt();
        }
        // Never shown: read-only effects are not sent for approval.
        Effect::ReadOnly => {
            title = " no change ".to_owned();
            body = Vec::new();
            accent = theme::muted_colour();
        }
    }

    // Broken rules go at the very top, above the diff, and turn the whole modal
    // red. A warning below a forty-line diff is a warning nobody reads.
    if pending.request.breaks_a_rule() {
        accent = theme::danger();
        let mut header = vec![Line::from(Span::styled(
            "  This breaks rules you set:",
            Style::new().fg(theme::danger()).add_modifier(Modifier::BOLD),
        ))];
        for violation in &pending.request.violations {
            header.push(Line::from(Span::styled(
                format!("    ! {}", violation.summary()),
                Style::new().fg(theme::danger()),
            )));
        }
        header.push(Line::raw(""));
        header.append(&mut body);
        body = header;
    }

    if app.lab_enabled("approval-queue") {
        let queue = app.approval_queue_summary();
        if !queue.trim().is_empty() {
            if !body.is_empty() {
                body.push(Line::raw(""));
            }
            for line in queue.lines() {
                body.push(Line::from(Span::styled(format!("  {line}"), theme::muted())));
            }
        }
    }
    let footer = if split {
        " [y] apply all  ·  [n] skip  ·  [←/→] hunk  ·  [Space] accept/reject  ·  [Esc] stop "
    } else {
        " [y] apply  ·  [n] skip  ·  [a] always for this tool  ·  [Esc] stop "
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(Style::new().fg(accent))
        .style(Style::new().bg(theme::surface()))
        .title(Span::styled(title, Style::new().fg(accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(footer, theme::text())));

    frame.render_widget(Paragraph::new(body).block(block).scroll((pending.scroll, 0)), modal);
}

/// Side-by-side split diff for proposed file changes with hunk decisions.
fn split_diff_lines(
    text: &str,
    accepted: &[bool],
    selected: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let hunks = crate::labs::hunks_from_file_diff(text);
    if hunks.is_empty() {
        return diff_lines(text);
    }
    let column = width.saturating_sub(3) / 2;
    let mut lines = Vec::new();
    for (index, hunk) in hunks.iter().enumerate() {
        let flag = accepted.get(index).copied().unwrap_or(true);
        let marker = if index == selected { ">" } else { " " };
        let title = format!(
            "{marker} [{}] {}  (-{} / +{})",
            if flag { "x" } else { " " },
            hunk.header,
            hunk.changed_lines().1,
            hunk.changed_lines().0
        );
        lines.push(Line::from(Span::styled(
            title,
            Style::new()
                .fg(if flag { theme::mint() } else { theme::danger() })
                .add_modifier(Modifier::BOLD),
        )));
        let (left, right) = hunk.side_by_side();
        for row in 0..left.len().max(right.len()) {
            let l = left.get(row).map_or("", String::as_str);
            let r = right.get(row).map_or("", String::as_str);
            let l = shorten(l, column);
            let r = shorten(r, column);
            lines.push(Line::from(vec![
                Span::styled(format!("  {l:<column$}"), theme::danger()),
                Span::styled(" | ", theme::muted()),
                Span::styled(r, theme::mint()),
            ]));
        }
    }
    lines
}

/// Colours a unified diff line by line.
fn diff_lines(text: &str) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| {
            // Colour *and* the leading sign, so the diff still reads correctly
            // without colour.
            let colour = match line.chars().next() {
                Some('+') => theme::mint(),
                Some('-') => theme::danger(),
                Some('…') => theme::muted_colour(),
                _ => theme::text_colour(),
            };
            Line::from(Span::styled(format!(" {line}"), Style::new().fg(colour)))
        })
        .collect()
}

/// Centres a rectangle inside `area`.
fn centred(area: Rect, width_percent: u16, height_percent: u16) -> Rect {
    let height = area.height * height_percent / 100;
    centred_height(area, width_percent, height)
}

/// Centres a rectangle of fixed height inside `area`, clamped to the screen.
fn centred_height(area: Rect, width_percent: u16, height: u16) -> Rect {
    let height = height.min(area.height);
    let top = area.y + (area.height.saturating_sub(height)) / 2;
    let width = area.width * width_percent / 100;
    let left = area.x + (area.width.saturating_sub(width)) / 2;
    Rect { x: left, y: top, width, height }
}

fn modal_block(title: &str, accent: Color) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(Style::new().fg(accent))
        .style(Style::new().bg(theme::surface()))
        .title(Span::styled(title.to_owned(), Style::new().fg(accent).add_modifier(Modifier::BOLD)))
}

fn draw_command_palette(frame: &mut Frame, area: Rect, state: &CommandPaletteState, ascii: bool) {
    let rows = state.entries.len().min(14);
    let height = u16::try_from(rows).unwrap_or(14) + 5;
    let modal = centred_height(area, 76, height);
    cover_background(frame);
    frame.render_widget(Clear, modal);
    let mut lines = vec![
        Line::from(vec![
            Span::styled("  > ", Style::new().fg(theme::accent())),
            Span::styled(state.query.clone(), Style::new().fg(theme::text_colour())),
            Span::styled("▏", theme::muted()),
        ]),
        Line::raw(""),
    ];
    if state.entries.is_empty() {
        lines.push(Line::from(Span::styled("  No matching workflow or command.", theme::muted())));
    }
    for (index, entry) in state.entries.iter().take(14).enumerate() {
        let marker = if index == state.selected { if ascii { ">" } else { "▸" } } else { " " };
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {marker} "),
                Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<24}", shorten(&entry.name, 24)),
                Style::new().fg(theme::text_colour()),
            ),
            Span::styled(shorten(&entry.description, 44), theme::muted()),
            Span::styled(format!("  {}", entry.hint), Style::new().fg(theme::accent_alt())),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        "  Type to filter · ↑/↓ select · Enter run · Esc close",
        theme::muted(),
    )));
    let block = modal_block(" workflow palette · Ctrl+P ", theme::accent());
    frame.render_widget(Paragraph::new(lines).block(block), modal);
}

fn draw_diff_review(frame: &mut Frame, area: Rect, state: &DiffReviewState) {
    let modal = centred(area, 96, 86);
    cover_background(frame);
    frame.render_widget(Clear, modal);
    let width = usize::from(modal.width.saturating_sub(6));
    let mut lines = vec![
        Line::from(Span::styled(
            format!("  {} · ", state.summary),
            Style::new().fg(theme::text_colour()),
        )),
        Line::raw(""),
    ];
    let mut flat_index = 0;
    for (file_index, file) in state.files.iter().enumerate() {
        lines.push(Line::from(Span::styled(
            format!("  file: {}", file.path),
            Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
        )));
        for (hunk_index, hunk) in file.hunks.iter().enumerate() {
            let accepted = state
                .accepted
                .get(file_index)
                .and_then(|flags| flags.get(hunk_index))
                .copied()
                .unwrap_or(false);
            let selected = flat_index == state.selected;
            lines.push(Line::from(Span::styled(
                format!(
                    "  {} [{}] {}  (-{} / +{})",
                    if selected { ">" } else { " " },
                    if accepted { "x" } else { " " },
                    hunk.header,
                    hunk.changed_lines().1,
                    hunk.changed_lines().0
                ),
                Style::new()
                    .fg(if accepted { theme::mint() } else { theme::danger() })
                    .add_modifier(Modifier::BOLD),
            )));
            let column = width.saturating_sub(4) / 2;
            let (left, right) = hunk.side_by_side();
            for row in 0..left.len().max(right.len()) {
                let l = shorten(left.get(row).map_or("", String::as_str), column);
                let r = shorten(right.get(row).map_or("", String::as_str), column);
                lines.push(Line::from(vec![
                    Span::styled(format!("    {l:<column$}"), theme::danger()),
                    Span::styled(" | ", theme::muted()),
                    Span::styled(r, theme::mint()),
                ]));
            }
            flat_index += 1;
        }
    }
    if state.confirm_pending {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            "  Confirmation armed: Enter applies accepted hunks only; Esc cancels.",
            Style::new().fg(theme::warn()).add_modifier(Modifier::BOLD),
        )));
    }
    let block = modal_block(" split diff review · /diff-review ", theme::accent()).title_bottom(
        Line::from(Span::styled(
            " ↑/↓ hunk · Space accept/reject · Enter apply accepted · Esc cancel ",
            theme::text(),
        )),
    );
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(block).scroll((0, 0)),
        modal,
    );
}

fn draw_timeline(frame: &mut Frame, area: Rect, state: &TimelineState, ascii: bool) {
    let modal = centred(area, 90, 80);
    cover_background(frame);
    frame.render_widget(Clear, modal);
    let mut lines = Vec::new();
    if state.items.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No proof events yet. Edits, checks and diagnostics appear here.",
            theme::muted(),
        )));
    }
    for (index, item) in state.items.iter().enumerate() {
        let selected = index == state.selected;
        let marker = if ascii { "|" } else { "│" };
        lines.push(Line::from(vec![
            Span::styled(
                format!(
                    "  {marker} {} ",
                    if selected { if ascii { ">" } else { "▸" } } else { " " }
                ),
                Style::new().fg(if selected { theme::accent() } else { theme::muted_colour() }),
            ),
            Span::styled(
                item.label.clone(),
                Style::new()
                    .fg(if selected { theme::text_colour() } else { theme::muted_colour() })
                    .add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() }),
            ),
        ]));
    }
    if let Some(item) = state.items.get(state.selected) {
        lines.push(Line::raw(""));
        for line in item.detail.lines().take(10) {
            lines.push(Line::from(Span::styled(format!("  {line}"), theme::text())));
        }
    }
    let block = modal_block(" proof timeline · read-only ", theme::accent()).title_bottom(
        Line::from(Span::styled(
            " ↑/↓ select event · Esc close · commands are never re-run ",
            theme::text(),
        )),
    );
    frame.render_widget(Paragraph::new(lines).block(block), modal);
}

fn draw_error_drawer(frame: &mut Frame, area: Rect, state: &ErrorDrawerState) {
    let modal = centred(area, 86, 64);
    cover_background(frame);
    frame.render_widget(Clear, modal);
    let mut lines = vec![
        Line::from(Span::styled(
            format!("  {}", state.title),
            Style::new().fg(theme::danger()).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(Span::styled(
            format!("  first error: {}", state.first_error),
            Style::new().fg(theme::text_colour()),
        )),
    ];
    if !state.locations.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled("  likely files:", theme::muted())));
        for location in &state.locations {
            lines.push(Line::from(Span::styled(format!("    - {location}"), theme::text())));
        }
    }
    if !state.related.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled("  related diagnostics:", theme::muted())));
        for item in &state.related {
            for line in item.lines().take(4) {
                lines.push(Line::from(Span::styled(format!("    {line}"), theme::text())));
            }
        }
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(format!("  {}", state.retry_hint), theme::warn())));
    let block = modal_block(" error explanation · read-only ", theme::warn())
        .title_bottom(Line::from(Span::styled(" Esc / Enter close ", theme::text())));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(block), modal);
}

fn draw_worktree_switcher(
    frame: &mut Frame,
    area: Rect,
    state: &WorktreeSwitcherState,
    ascii: bool,
) {
    let modal = centred(area, 86, 70);
    cover_background(frame);
    frame.render_widget(Clear, modal);
    let text = crate::labs::format_worktrees(&state.entries, state.selected, ascii);
    let lines: Vec<Line<'static>> = text
        .lines()
        .map(|line| {
            let selected = line.trim_start().starts_with('▸') || line.trim_start().starts_with('>');
            Line::from(Span::styled(
                format!(" {line}"),
                Style::new()
                    .fg(if selected { theme::accent() } else { theme::text_colour() })
                    .add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() }),
            ))
        })
        .collect();
    let block = modal_block(" worktree switcher · Enter switches context ", theme::accent())
        .title_bottom(Line::from(Span::styled(
            " ↑/↓ select · Enter switch · Esc close · creating/removing needs git approval ",
            theme::text(),
        )));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(block), modal);
}

fn draw_budget_editor(frame: &mut Frame, area: Rect, text: &str) {
    let modal = centred_height(area, 64, 7);
    cover_background(frame);
    frame.render_widget(Clear, modal);
    let lines = vec![
        Line::from(Span::styled("  Session spend limit in USD (0 = unlimited):", theme::muted())),
        Line::raw(""),
        Line::from(vec![
            Span::styled("  $ ", Style::new().fg(theme::accent())),
            Span::styled(
                text.to_owned(),
                Style::new().fg(theme::text_colour()).add_modifier(Modifier::BOLD),
            ),
            Span::styled("▏", theme::muted()),
        ]),
    ];
    let block = modal_block(" budget editor · estimate only ", theme::accent()).title_bottom(
        Line::from(Span::styled(
            " Enter save · Esc cancel · limits never change automatically ",
            theme::text(),
        )),
    );
    frame.render_widget(Paragraph::new(lines).block(block), modal);
}

/// Renders a fill ratio as a text gauge.
///
/// Text rather than colour blocks, so the state survives a monochrome terminal.
/// Built by comparing against segment thresholds rather than casting a scaled
/// float to an index — no rounding mode to get wrong, no truncation to guard.
fn gauge(fill: f64) -> String {
    let clamped = fill.clamp(0.0, 1.0);
    let filled = theme::gauge_full();
    let vacant = theme::gauge_empty();
    let mut bar = String::with_capacity(GAUGE_WIDTH);
    let mut threshold = 0.0_f64;

    for _ in 0..GAUGE_WIDTH {
        threshold += GAUGE_STEP;
        bar.push(if clamped >= threshold - GAUGE_STEP / 2.0 { filled } else { vacant });
    }
    bar
}

/// Formats a token count compactly, e.g. `12.4k`.
fn format_tokens(tokens: u32) -> String {
    if tokens < 1_000 {
        return format!("{tokens}");
    }
    let thousands = f64::from(tokens) / 1_000.0;
    if (thousands - thousands.round()).abs() < 1e-9 {
        format!("{thousands:.0}k")
    } else {
        format!("{thousands:.1}k")
    }
}

/// Colour of the context gauge — mint while healthy, amber as it fills.
fn gauge_colour(fill: f64) -> Color {
    if fill >= 0.7 { theme::warn() } else { theme::mint() }
}

/// Colour of the cost readout, driven by the configured budget.
fn cost_colour(app: &App) -> Color {
    if app.budget.is_exhausted(app.cost.usd) {
        theme::danger()
    } else if app.budget.should_warn(app.cost.usd) {
        theme::warn()
    } else {
        theme::text_colour()
    }
}

/// Human-readable label for a status.
#[cfg(test)]
const fn status_label(status: Status) -> &'static str {
    match status {
        Status::Idle => "ready",
        Status::Working => "working… (Esc aborts)",
        Status::BudgetExhausted => "budget reached",
    }
}

/// Colour for a permission mode.
///
/// Read-only is the safe default and stays quiet; anything that can change the
/// project is coloured so the mode is never a surprise.
fn mode_colour(mode: tc_agent::PermissionMode) -> Color {
    match mode {
        tc_agent::PermissionMode::ReadOnly => theme::muted_colour(),
        tc_agent::PermissionMode::Write => theme::warn(),
        tc_agent::PermissionMode::Full => theme::danger(),
    }
}

/// Colour for a plan item.
fn todo_colour(status: TodoStatus) -> Color {
    match status {
        TodoStatus::Pending => theme::muted_colour(),
        TodoStatus::InProgress => theme::accent(),
        TodoStatus::Completed => theme::mint(),
        TodoStatus::Cancelled => theme::danger(),
    }
}

/// Turns one transcript entry into renderable lines.
///
/// `width` is the transcript's inner width, so wrapped text can keep a hanging
/// indent aligned under its first character instead of falling back to column 0.
fn entry_lines(entry: &Entry, width: usize, app: &App, time: Option<&str>) -> Vec<Line<'static>> {
    let detail = app.ui.detail();
    match entry {
        Entry::User(text) => {
            speech(theme::prompt_mark(), "you", theme::accent(), text, width, time, detail)
        }
        Entry::Assistant(text) => {
            speech(theme::mark(), "tc", theme::accent_alt(), text, width, time, detail)
        }
        Entry::Proof(proof) => proof_lines(proof, detail, width),
        Entry::Tool { tool, summary, state } => {
            let marker = format!("  {} ", tool_marker_for(*state, app.ascii_ui()));
            let time_width = time.map_or(0, |text| text.chars().count() + 1);
            let mut spans =
                vec![Span::styled(marker.clone(), Style::new().fg(tool_colour(*state)))];
            if let Some(time) = time {
                spans
                    .push(Span::styled(format!("{time} "), Style::new().fg(theme::muted_colour())));
            }
            spans.push(Span::styled(
                tool.clone(),
                Style::new().fg(tool_colour(*state)).add_modifier(Modifier::BOLD),
            ));
            if app.ui.tool_args && detail != "compact" && !summary.is_empty() {
                let used = marker.chars().count()
                    + time_width
                    + tool.chars().count()
                    + 1
                    + TRANSCRIPT_RIGHT_GUTTER;
                let available = width.saturating_sub(used).max(4);
                let shown = if detail == "expanded" {
                    shorten(summary, available)
                } else {
                    shorten(summary, available.min(80))
                };
                spans.push(Span::styled(format!(" {shown}"), theme::muted()));
            }
            vec![Line::from(spans), Line::raw("")]
        }
    }
}

/// Wraps `text` to `max_width` characters, preserving explicit line breaks and
/// hard-wrapping long unbroken tokens (URLs, paths, code) instead of letting
/// them run into the frame.
fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    let width = max_width.max(1);
    let mut out = Vec::new();
    for raw in text.lines() {
        let chars: Vec<char> = raw.chars().collect();
        if chars.len() <= width {
            out.push(raw.to_owned());
            continue;
        }
        let mut start = 0;
        while start < chars.len() {
            if chars.len() - start <= width {
                out.push(chars[start..].iter().collect());
                break;
            }
            let limit = start + width;
            let window = &chars[start..limit];
            let break_at = window
                .iter()
                .rposition(|ch| *ch == ' ')
                .filter(|index| window[..*index].iter().any(|ch| !ch.is_whitespace()));
            if let Some(index) = break_at {
                let line: String = chars[start..start + index].iter().collect();
                out.push(line.trim_end().to_owned());
                start = start + index + 1;
                while start < chars.len() && chars[start] == ' ' {
                    start += 1;
                }
            } else {
                out.push(chars[start..limit].iter().collect());
                start = limit;
            }
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Renders a spoken entry with a clean hanging indent.
///
/// Every line starts at the same left gutter (`  ◆ tc  › `); wrapped continuation
/// lines are padded to the text column. `compact` detail clamps long answers to
/// four lines so a busy transcript stays scannable.
fn speech(
    marker: &'static str,
    role: &str,
    colour: Color,
    text: &str,
    width: usize,
    time: Option<&str>,
    detail: &str,
) -> Vec<Line<'static>> {
    let prefix = format!("  {marker} {role:<3} › ");
    let prefix_width = prefix.chars().count() + time.map_or(0, |t| t.chars().count() + 1);
    let indent = " ".repeat(prefix_width);
    let body_width = width.saturating_sub(prefix_width + TRANSCRIPT_RIGHT_GUTTER).max(1);
    let mut wrapped = wrap_text(text, body_width);
    if detail == "compact" && wrapped.len() > 4 {
        wrapped.truncate(4);
        let note = format!("… {} more line(s) · Ctrl+T for detail", text.lines().count());
        wrapped.extend(wrap_text(&note, body_width));
    }
    let mut lines = Vec::new();
    for (index, line) in wrapped.iter().enumerate() {
        if index == 0 {
            let mut spans = vec![Span::styled(
                format!("  {marker} "),
                Style::new().fg(colour).add_modifier(Modifier::BOLD),
            )];
            if let Some(time) = time {
                spans
                    .push(Span::styled(format!("{time} "), Style::new().fg(theme::muted_colour())));
            }
            spans.push(Span::styled(
                format!("{role:<3} › "),
                Style::new().fg(colour).add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(line.clone(), theme::text()));
            lines.push(Line::from(spans));
        } else {
            lines.push(Line::from(vec![
                Span::raw(indent.clone()),
                Span::styled(line.clone(), theme::text()),
            ]));
        }
    }
    lines.push(Line::raw(""));
    lines
}

/// Renders the proof panel.
///
/// The verdict comes first and is coloured by whether it is alarming. A panel
/// whose conclusion is buried under six lines of detail is a panel that gets
/// skimmed, and the conclusion is the entire point.
fn proof_lines(proof: &Proof, detail: &str, width: usize) -> Vec<Line<'static>> {
    let verdict = proof.verdict();
    let colour = if verdict.is_alarming() { theme::danger() } else { theme::mint() };
    let layout_width = width.saturating_sub(TRANSCRIPT_RIGHT_GUTTER).max(12);

    let mut lines = vec![Line::from(vec![
        Span::styled("  ⬢ proof ", theme::muted()),
        Span::styled(
            verdict.label().to_owned(),
            Style::new().fg(colour).add_modifier(Modifier::BOLD),
        ),
    ])];

    if let Some(advice) = verdict.advice() {
        push_wrapped_indented(
            &mut lines,
            "          ",
            advice,
            layout_width,
            Style::new().fg(colour),
        );
    }

    if detail == "compact" {
        push_wrapped_indented(
            &mut lines,
            "          ",
            &format!("{} changed · {} check(s)", proof.changed.len(), proof.checks.len()),
            layout_width,
            theme::muted(),
        );
        lines.push(Line::raw(""));
        return lines;
    }

    for path in &proof.changed {
        push_wrapped_indented(&mut lines, "          changed ", path, layout_width, theme::muted());
    }

    for check in &proof.checks {
        let (mark, colour) =
            if check.passed() { ("ok  ", theme::mint()) } else { ("FAIL", theme::danger()) };
        let prefix = format!("          {mark} ");
        let body = format!("{} (exit {})", check.command, check.exit_code);
        let body_width = layout_width.saturating_sub(prefix.chars().count()).max(1);
        for (index, part) in wrap_text(&body, body_width).into_iter().enumerate() {
            if index == 0 {
                lines.push(Line::from(vec![
                    Span::styled(prefix.clone(), Style::new().fg(colour)),
                    Span::styled(part, theme::muted()),
                ]));
            } else {
                lines.push(Line::from(Span::styled(
                    format!("{}{part}", " ".repeat(prefix.chars().count())),
                    theme::muted(),
                )));
            }
        }
    }

    for violation in &proof.violations {
        push_wrapped_indented(
            &mut lines,
            "          rule broken: ",
            &violation.summary(),
            layout_width,
            Style::new().fg(theme::danger()),
        );
    }

    for diagnostics in &proof.diagnostics {
        let mark = if diagnostics.errors() > 0 { "FAIL" } else { "ok  " };
        let style = if diagnostics.errors() > 0 {
            Style::new().fg(theme::danger())
        } else {
            theme::muted()
        };
        let prefix = format!("          lsp {mark} ");
        push_wrapped_indented(
            &mut lines,
            &prefix,
            &format!("{} ({})", diagnostics.path, diagnostics.counts()),
            layout_width,
            style,
        );
    }

    lines.push(Line::raw(""));
    lines
}

/// Wraps a detail line under a fixed prefix, padding continuation lines to the
/// same text column and keeping the right gutter clear.
fn push_wrapped_indented(
    lines: &mut Vec<Line<'static>>,
    prefix: &str,
    body: &str,
    layout_width: usize,
    style: Style,
) {
    let prefix_width = prefix.chars().count();
    let body_width = layout_width.saturating_sub(prefix_width).max(1);
    let continuation = " ".repeat(prefix_width);
    for (index, part) in wrap_text(body, body_width).into_iter().enumerate() {
        let lead = if index == 0 { prefix } else { continuation.as_str() };
        lines.push(Line::from(Span::styled(format!("{lead}{part}"), style)));
    }
}

/// Symbol for a tool's state.
///
/// A shape, not just a colour: the state has to survive a monochrome terminal and
/// a colour-blind reader.
fn tool_marker(state: ToolState) -> &'static str {
    if theme::active().is_ascii() {
        return match state {
            ToolState::Running => "~",
            ToolState::Done => "+",
            ToolState::Failed => "x",
        };
    }
    match state {
        ToolState::Running => "◌",
        ToolState::Done => "●",
        ToolState::Failed => "✗",
    }
}

fn tool_marker_for(state: ToolState, ascii: bool) -> &'static str {
    if ascii {
        return match state {
            ToolState::Running => "~",
            ToolState::Done => "+",
            ToolState::Failed => "x",
        };
    }
    tool_marker(state)
}

/// Colour for a tool's state.
fn tool_colour(state: ToolState) -> Color {
    match state {
        ToolState::Running => theme::warn(),
        ToolState::Done => theme::mint(),
        ToolState::Failed => theme::danger(),
    }
}

/// First-run guidance, shown while the transcript is empty.
fn welcome_lines() -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];
    if theme::font() == "block"
        && let Some(block) = block_word("true-code")
    {
        lines.extend(block);
    } else {
        lines.extend(logo_art());
    }
    lines.push(Line::raw(""));
    let mut wordmark = vec![Span::raw("  ")];
    wordmark.extend(wordmark_spans("true-code", true));
    wordmark.push(Span::styled(format!("  v{}", about::VERSION), theme::muted()));
    lines.push(Line::from(wordmark));
    lines.push(Line::from(Span::styled(format!("  {}", about::TAGLINE), theme::muted())));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        "  Ask a question to start, or type / for commands.",
        Style::new().fg(theme::text_colour()).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::raw(""));
    lines.push(components::brand_rule("quick start", 64));
    lines.push(Line::from(vec![
        Span::styled("  /model ", theme::title()),
        Span::styled("pick a model with live suggestions · ", theme::muted()),
        Span::styled("/settings ", theme::title()),
        Span::styled("themes, fonts, chat, spend", theme::muted()),
    ]));
    lines.push(Line::from(vec![
        Span::styled("  /spent ", theme::title()),
        Span::styled("cost totals and 14-day trend · ", theme::muted()),
        Span::styled("/limit ", theme::title()),
        Span::styled("session, daily, monthly limits", theme::muted()),
    ]));
    lines.push(Line::from(vec![
        Span::styled("  /chats ", theme::title()),
        Span::styled("resume an earlier conversation · ", theme::muted()),
        Span::styled("/help ", theme::title()),
        Span::styled("every command", theme::muted()),
    ]));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        "  Every turn shows what it cost. Esc aborts mid-answer. Nothing is",
        theme::muted(),
    )));
    lines.push(Line::from(Span::styled(
        "  written to your project without you seeing the diff first.",
        theme::muted(),
    )));
    lines
}

/// Draws the input box and the key hints.
fn draw_input(frame: &mut Frame, area: Rect, app: &App) {
    let hint = app.notice.clone().unwrap_or_else(|| {
        " Enter send · Esc abort · ↑ history · / commands · Ctrl+T detail ".to_owned()
    });
    let hint_colour = if app.notice.is_some() { theme::warn() } else { theme::muted_colour() };
    let border_colour = if app.effort == tc_config::Effort::Ultra {
        theme::ultra_soft_colour(0, 8, app.tick)
    } else if app.notice.is_some() {
        theme::warn()
    } else if app.status == Status::Idle {
        theme::accent()
    } else {
        theme::border_colour()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(Style::new().fg(border_colour))
        .title(Line::from(Span::styled(" message ", theme::title())))
        .title_bottom(Line::from(Span::styled(hint, Style::new().fg(hint_colour))));

    let prompt = Span::styled(
        format!(" {} ", theme::prompt_mark()),
        Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
    );
    // Visible columns for text after the prompt: the box has two borders and the
    // prompt is three cells wide. The text scrolls horizontally to keep the
    // cursor (or the end of a selection) on screen.
    let available = usize::from(area.width.saturating_sub(5)).max(1);
    let cursor_char = app.input[..app.cursor].chars().count();
    let start_char = cursor_char.saturating_sub(available.saturating_sub(1));
    let end_char = start_char + available;

    let line = if app.input.is_empty() {
        Line::from(vec![
            prompt,
            Span::styled("Ask anything, or type / for commands".to_owned(), style_placeholder()),
        ])
    } else {
        let selection = app.selected_range();
        let mut before = String::new();
        let mut chosen = String::new();
        let mut after = String::new();
        for (index, (byte, ch)) in app.input.char_indices().enumerate() {
            if index < start_char {
                continue;
            }
            if index >= end_char {
                break;
            }
            let in_selection = selection.is_some_and(|(start, end)| byte >= start && byte < end);
            if in_selection {
                chosen.push(ch);
            } else if selection.is_some_and(|(start, _)| byte < start) {
                before.push(ch);
            } else {
                after.push(ch);
            }
        }
        let mut spans = vec![prompt, Span::styled(before, theme::text())];
        if !chosen.is_empty() {
            spans.push(Span::styled(
                chosen,
                Style::new().fg(theme::accent()).add_modifier(Modifier::REVERSED | Modifier::BOLD),
            ));
        }
        spans.push(Span::styled(after, theme::text()));
        Line::from(spans)
    };

    frame.render_widget(Paragraph::new(line).block(block), area);

    // Place the real terminal cursor so screen readers and the terminal agree
    // with what the user sees.
    let visible_cursor = cursor_char.saturating_sub(start_char);
    let cursor_column = area.x + 4 + u16::try_from(visible_cursor).unwrap_or(0);
    frame.set_cursor_position((
        cursor_column.min(area.x + area.width.saturating_sub(2)),
        area.y + 1,
    ));
}

/// Style for input placeholder text.
fn style_placeholder() -> Style {
    theme::hint_italic()
}

/// Maximum suggestion rows shown above the input box.
pub(crate) const COMPLETION_ROWS: usize = 8;

/// Geometry of the slash-command suggestion popup, shared by drawing and mouse hit-testing.
pub(crate) fn completion_popup_rect(input_area: Rect, total: usize) -> Option<Rect> {
    if total == 0 {
        return None;
    }
    let rows = total.min(COMPLETION_ROWS);
    let height = u16::try_from(rows).unwrap_or(8) + 2;
    if input_area.y < height + 1 {
        return None;
    }
    let width = input_area.width.saturating_sub(2).min(78);
    Some(Rect { x: input_area.x + 1, y: input_area.y - height, width, height })
}

/// Visible row under a terminal cell, or `None` when the cell is outside the popup rows.
pub(crate) fn completion_row_at(popup: Rect, column: u16, row: u16) -> Option<usize> {
    let inner_x = popup.x.saturating_add(1);
    let inner_y = popup.y.saturating_add(1);
    let inner_w = popup.width.saturating_sub(2);
    let inner_h = popup.height.saturating_sub(2);
    if column < inner_x || column >= inner_x.saturating_add(inner_w) {
        return None;
    }
    if row < inner_y || row >= inner_y.saturating_add(inner_h) {
        return None;
    }
    Some(usize::from(row - inner_y))
}

/// Whether a terminal cell lies anywhere inside the suggestion popup, border included.
pub(crate) fn completion_popup_contains(popup: Rect, column: u16, row: u16) -> bool {
    column >= popup.x
        && column < popup.x.saturating_add(popup.width)
        && row >= popup.y
        && row < popup.y.saturating_add(popup.height)
}

/// Draws the slash-command suggestion list above the input box.
fn draw_palette(frame: &mut Frame, input_area: Rect, app: &App) {
    let completions = app.completions();
    let Some(popup) = completion_popup_rect(input_area, completions.len()) else {
        return;
    };
    let total = completions.len();
    let rows = total.min(COMPLETION_ROWS);
    let selected = app.completion_selected_index();
    let window_start = app.completion_window_start(rows);
    let window_end = (window_start + rows).min(total);

    frame.render_widget(Clear, popup);
    let lines: Vec<Line<'static>> = completions
        .iter()
        .enumerate()
        .skip(window_start)
        .take(rows)
        .map(|(index, (name, description))| {
            let is_selected = index == selected;
            let marker =
                if is_selected { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
            let mut name_style = Style::new()
                .fg(if is_selected { theme::accent() } else { theme::text_colour() })
                .add_modifier(Modifier::BOLD);
            if is_selected {
                name_style = name_style.add_modifier(Modifier::UNDERLINED);
            }
            Line::from(vec![
                Span::styled(marker, Style::new().fg(theme::accent())),
                Span::styled(format!("{name:<12}"), name_style),
                Span::styled(
                    shorten(description, 52),
                    if is_selected { theme::text() } else { theme::muted() },
                ),
            ])
        })
        .collect();

    let nav = if app.ascii_ui() {
        "Up/Down choose · Tab/Enter complete · Esc close"
    } else {
        "↑↓ choose · Tab/Enter complete · Esc close"
    };
    let title = format!(" commands {}-{}/{total} · {nav} ", window_start + 1, window_end);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(theme::border_focus())
        .style(Style::new().bg(theme::surface()))
        .title(Line::from(Span::styled(title, theme::muted())));

    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

/// Draws the boot intro.
///
/// `progress` runs `0.0..=1.0`. The logo reveals row by row, the wordmark fades
/// in letter by letter and the tagline follows. Any key skips when the caller
/// watches for one.
pub fn draw_boot(frame: &mut Frame, progress: f64, animation: &str) {
    if let Some(colour) = theme::background() {
        frame.render_widget(Block::default().style(Style::new().bg(colour)), frame.area());
    }
    let area = frame.area();
    let lines = if animation == "wordmark" {
        boot_wordmark_lines(progress)
    } else {
        boot_logo_lines(progress)
    };
    let height = u16::try_from(lines.len()).unwrap_or(0).min(area.height);
    let top = area.y + area.height.saturating_sub(height) / 2;
    let block = Rect { x: area.x, y: top, width: area.width, height };
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), block);
}

/// Smallest whole count of `total` that `progress * factor` has reached.
///
/// Written as a loop instead of a float-to-int cast so there is no rounding
/// mode or truncation lint to argue with.
fn scaled_count(progress: f64, factor: f64, total: usize) -> usize {
    let total_float = f64::from(u32::try_from(total).unwrap_or(u32::MAX));
    let target = progress.clamp(0.0, 1.0) * factor * total_float;
    let mut count = 0usize;
    while count < total && f64::from(u32::try_from(count).unwrap_or(u32::MAX)) < target {
        count += 1;
    }
    count
}

/// Number of letters of `word` visible at `progress`.
fn revealed_letters(progress: f64, word: &str) -> usize {
    let total = word.chars().count();
    scaled_count(progress, 1.6, total)
}

/// Boot frames with the full logo mark.
#[allow(clippy::too_many_lines)]
fn boot_logo_lines(progress: f64) -> Vec<Line<'static>> {
    let art = logo_art();
    let visible = if theme::active().logo_style == "minimal" {
        art.len()
    } else {
        scaled_count(progress, 1.6, art.len()).clamp(1, art.len().max(1))
    };

    let mut lines: Vec<Line<'static>> = art.into_iter().take(visible).collect();
    // Add an empty row while the mark is still revealing, so the wordmark does
    // not jump up and down between frames.
    if art_height() > visible {
        lines.push(Line::raw(""));
    }
    let shown_chars =
        if visible >= art_height() { progress.clamp(0.0, 1.0) * 1.6 - 0.6 } else { 0.0 };
    if shown_chars <= 0.0 {
        return lines;
    }
    lines.push(Line::raw(""));
    let word = "true-code";
    let count = revealed_letters(shown_chars.min(1.0), word);
    let mut spans = Vec::new();
    for (index, ch) in word.chars().enumerate() {
        if index < count {
            spans.push(Span::styled(
                ch.to_string(),
                Style::new()
                    .fg(theme::brand_colour(index, word.chars().count()))
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::raw(" "));
        }
    }
    lines.push(Line::from(spans));
    if shown_chars >= 0.8 {
        lines.push(Line::from(Span::styled(about::TAGLINE.to_owned(), theme::muted())));
    }
    if progress > 0.55 {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("v{}  ·  {} theme", about::VERSION, theme::active().name),
            theme::muted(),
        )));
    }
    lines
}

/// Boot frames with just the wordmark.
fn boot_wordmark_lines(progress: f64) -> Vec<Line<'static>> {
    let word = "true-code";
    let count = revealed_letters(progress, word).max(1);
    let mut spans = Vec::new();
    for (index, ch) in word.chars().enumerate() {
        if index < count {
            spans.push(Span::styled(
                ch.to_string(),
                Style::new()
                    .fg(theme::brand_colour(index, word.chars().count()))
                    .add_modifier(Modifier::BOLD),
            ));
        }
    }
    vec![
        Line::raw(""),
        Line::from(spans),
        Line::raw(""),
        Line::from(Span::styled(about::TAGLINE.to_owned(), theme::muted())),
    ]
}

/// Number of rows the logo art occupies.
fn art_height() -> usize {
    if theme::active().logo_style == "minimal" { 1 } else { theme::LOGO_HALF.len() }
}

/// Draws the settings screen: theme, appearance, chat, spend and wave-one
/// settings tabs with a live preview beside the list.
fn draw_settings(frame: &mut Frame, area: Rect, state: &SettingsState) {
    let [head, tabs, body, foot] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(2),
        Constraint::Min(7),
        Constraint::Length(1),
    ])
    .areas(area);

    let mut wordmark =
        vec![Span::raw("  "), Span::styled(format!(" {} ", theme::mark()), theme::title())];
    wordmark.extend(wordmark_spans("settings", true));
    wordmark.push(Span::styled(format!("  ·  theme {}", state.draft.name), theme::muted()));
    frame.render_widget(
        Paragraph::new(vec![
            Line::raw(""),
            Line::from(wordmark),
            Line::from(Span::styled(
                "  Applies live. Committed changes are saved to your user config, never the repository.",
                theme::muted(),
            )),
        ]),
        head,
    );

    let mut tab_lines = Vec::new();
    for chunk in (0..SETTINGS_TABS.len()).collect::<Vec<_>>().chunks(6) {
        let mut spans = vec![Span::raw(" ")];
        for &index in chunk {
            let active = index == state.tab;
            let style = if active { theme::pill(theme::accent()) } else { theme::muted() };
            let label = if index == 9 {
                format!(" 0 {} ", SETTINGS_TABS[index])
            } else {
                format!(" {} {} ", index + 1, SETTINGS_TABS[index])
            };
            spans.push(Span::styled(label, style));
            spans.push(Span::raw(" "));
        }
        tab_lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(tab_lines), tabs);

    if body.width >= 96 {
        let [list, preview] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)])
                .spacing(1)
                .areas(body);
        draw_settings_list(frame, list, state);
        draw_settings_preview(frame, preview);
    } else {
        draw_settings_list(frame, body, state);
    }

    let hint = match state.tab {
        0 => "  ←/→ tab · ↑/↓ preview theme · Enter save · Esc close ",
        1 => {
            if state.editing.is_some() {
                "  Type a hex colour (#rrggbb) · Enter commit · Esc cancel "
            } else {
                "  ←/→ tab · ↑/↓ colour · Enter edit · Esc close "
            }
        }
        2 | 4 => "  ←/→ tab · ↑/↓ row · Enter / Space cycle value · Esc close ",
        3 | 9 => "  ←/→ tab · ↑/↓ row · Enter / Space toggle · Esc close ",
        5 => {
            if state.editing.is_some() {
                "  Type a number · Enter commit · Esc cancel · 0 means unlimited "
            } else {
                "  ←/→ tab · 1–0 jump · ↑/↓ row · Enter edit · Esc close "
            }
        }
        6 => {
            if state.editing.is_some() {
                "  Type a model id · Enter commit · empty or none uses the main model · Esc cancel "
            } else {
                "  ←/→ tab · ↑/↓ row · Enter edit model id · Esc close "
            }
        }
        7 | 8 | 10 => {
            if state.editing.is_some() {
                "  Type a number · Enter commit · Esc cancel "
            } else {
                "  ←/→ tab · ↑/↓ row · Enter toggle or edit · Esc close "
            }
        }
        _ => "  ←/→ tab · ↑/↓ row · Enter toggle · Esc close ",
    };
    frame.render_widget(Paragraph::new(Line::from(Span::styled(hint, theme::muted()))), foot);
}

/// Draws the rows of the active settings tab.
#[allow(clippy::too_many_lines)]
fn draw_settings_list(frame: &mut Frame, area: Rect, state: &SettingsState) {
    let title = format!(" {} ", SETTINGS_TABS.get(state.tab).copied().unwrap_or("Settings"));
    let inner_height = area.height.saturating_sub(2) as usize;
    let scroll = window_start(state.selected, inner_height, state.row_count());
    let visible_rows = inner_height.max(1);

    let mut lines: Vec<Line<'static>> = Vec::new();
    match state.tab {
        0 => {
            for (index, entry) in state.themes.iter().enumerate().skip(scroll).take(visible_rows) {
                let chosen = index == state.selected;
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                let swatch = tc_config::theme::parse_hex(&entry.accent)
                    .map_or(theme::accent(), |rgb| Color::Rgb(rgb.r, rgb.g, rgb.b));
                let name_style = Style::new()
                    .fg(if chosen { theme::accent() } else { theme::text_colour() })
                    .add_modifier(Modifier::BOLD);
                let mut spans = vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(format!("{} ", theme::dot()), Style::new().fg(swatch)),
                    Span::styled(format!("{:<12}", shorten(&entry.name, 12)), name_style),
                    Span::styled(shorten(&entry.description, 44), theme::muted()),
                ];
                if !entry.builtin {
                    spans.push(Span::styled("  custom", Style::new().fg(theme::mint())));
                }
                lines.push(Line::from(spans));
            }
            if state.themes.get(state.selected).is_some() {
                lines.push(Line::raw(""));
                lines.push(Line::from(Span::styled(
                    format!(
                        "  {} theme(s) · {} custom themes in .truecode/themes",
                        state.themes.len(),
                        state.themes.iter().filter(|entry| !entry.builtin).count()
                    ),
                    theme::muted(),
                )));
            } else {
                lines.push(Line::from(Span::styled("  No themes found.", theme::muted())));
            }
        }
        1 => {
            for (index, field) in COLOR_FIELDS.iter().enumerate().skip(scroll).take(visible_rows) {
                let chosen = index == state.selected;
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                let editing = chosen && state.editing.is_some();
                let value = match *field {
                    "accent" => state.draft.accent.clone(),
                    "accent_alt" => state.draft.accent_alt.clone(),
                    "mint" => state.draft.mint.clone(),
                    "warn" => state.draft.warn.clone(),
                    "danger" => state.draft.danger.clone(),
                    "text" => state.draft.text.clone(),
                    "muted" => state.draft.muted.clone(),
                    "border" => state.draft.border.clone(),
                    "surface" => state.draft.surface.clone(),
                    "on_accent" => state.draft.on_accent.clone(),
                    "logo" => state.draft.logo.clone(),
                    "background" => state.draft.background.clone(),
                    _ => None,
                };
                let shown = if editing {
                    format!("{}▏", state.editing.as_deref().unwrap_or(""))
                } else {
                    value.clone().unwrap_or_else(|| {
                        let resolved = state.draft.resolved(std::path::Path::new("."));
                        let rgb = match *field {
                            "accent" => resolved.accent,
                            "accent_alt" => resolved.accent_alt,
                            "mint" => resolved.mint,
                            "warn" => resolved.warn,
                            "danger" => resolved.danger,
                            "muted" => resolved.muted,
                            "border" => resolved.border,
                            "surface" => resolved.surface,
                            "on_accent" => resolved.on_accent,
                            "logo" => resolved.logo,
                            "background" => resolved.background.unwrap_or(resolved.surface),
                            _ => resolved.text,
                        };
                        rgb.hex()
                    })
                };
                let swatch = tc_config::theme::parse_hex(shown.trim_end_matches('▏'))
                    .map_or(theme::accent(), |rgb| Color::Rgb(rgb.r, rgb.g, rgb.b));
                let name_style = Style::new()
                    .fg(if chosen { theme::accent() } else { theme::text_colour() })
                    .add_modifier(Modifier::BOLD);
                let value_style = if editing {
                    Style::new().fg(theme::warn()).add_modifier(Modifier::BOLD)
                } else {
                    theme::text()
                };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(format!("{field:<12} "), name_style),
                    Span::styled("██ ", Style::new().fg(swatch)),
                    Span::styled(format!("{shown:<10}"), value_style),
                    if value.is_none() && !editing {
                        Span::styled(" inherited", theme::muted())
                    } else {
                        Span::raw("")
                    },
                ]));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                "  background: type `default` to keep the terminal's own background",
                theme::muted(),
            )));
        }
        2 => {
            let rows = [
                (
                    "border_style",
                    state.draft.border_style.clone(),
                    "rounded · plain · double · thick",
                ),
                ("glyphs", state.draft.glyphs.clone(), "unicode symbols or an ASCII-safe set"),
                (
                    "bold",
                    if state.draft.bold { "on" } else { "off" }.to_owned(),
                    "bold titles and headers",
                ),
                (
                    "italic",
                    if state.draft.italic { "on" } else { "off" }.to_owned(),
                    "italic hints and placeholders",
                ),
                ("logo_style", state.draft.logo_style.clone(), "gradient · solid · minimal"),
                (
                    "font",
                    state.draft.font.clone(),
                    "brand · mono · block · wide · underlined · clean",
                ),
            ];
            for (index, (label, value, note)) in
                rows.iter().enumerate().skip(scroll).take(visible_rows)
            {
                let chosen = index == state.selected;
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(
                        format!("{label:<13}"),
                        Style::new()
                            .fg(if chosen { theme::accent() } else { theme::text_colour() })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!(" {value:<9}"), theme::text()),
                    Span::styled(format!("  {note}"), theme::muted()),
                ]));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                "  Terminal typeface is fixed; `font` picks the wordmark/heading style (weight, spacing, underline).",
                theme::muted(),
            )));
        }
        3 => {
            let rows = [
                (
                    "enabled",
                    if state.boot.enabled { "on" } else { "off" }.to_owned(),
                    "play the boot intro when the TUI starts",
                ),
                ("animation", state.boot.animation_label().to_owned(), "logo · wordmark · none"),
                ("duration", format!("{} ms", state.boot.duration_ms), "how long the intro takes"),
                (
                    "skip_on_key",
                    if state.boot.skip_on_key { "on" } else { "off" }.to_owned(),
                    "any key jumps straight to the session",
                ),
            ];
            for (index, (label, value, note)) in
                rows.iter().enumerate().skip(scroll).take(visible_rows)
            {
                let chosen = index == state.selected;
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(
                        format!("{label:<13}"),
                        Style::new()
                            .fg(if chosen { theme::accent() } else { theme::text_colour() })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!(" {value:<10}"), theme::text()),
                    Span::styled(format!("  {note}"), theme::muted()),
                ]));
            }
        }
        4 => {
            let rows = [
                ("detail", state.ui.detail().to_owned(), "how much the transcript shows"),
                (
                    "loader",
                    if state.ui.loader { "on" } else { "off" }.to_owned(),
                    "loader under the last message",
                ),
                ("loader_style", state.ui.loader().to_owned(), "loader animation frames"),
                (
                    "timestamps",
                    if state.ui.timestamps { "on" } else { "off" }.to_owned(),
                    "show HH:MM on entries",
                ),
                (
                    "tool_args",
                    if state.ui.tool_args { "on" } else { "off" }.to_owned(),
                    "show tool arguments",
                ),
            ];
            for (index, (label, value, note)) in
                rows.iter().enumerate().skip(scroll).take(visible_rows)
            {
                let chosen = index == state.selected;
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(
                        format!("{label:<13}"),
                        Style::new()
                            .fg(if chosen { theme::accent() } else { theme::text_colour() })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!(" {value:<11}"), theme::text()),
                    Span::styled(format!("  {note}"), theme::muted()),
                ]));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                "  Detail also cycles with Ctrl+T in the transcript.",
                theme::muted(),
            )));
        }
        5 => {
            let rows = [
                (
                    "session_limit",
                    format!("${:.2}", state.budget.session_limit_usd),
                    "USD per session · 0 = off",
                ),
                (
                    "daily_limit",
                    format!("${:.2}", state.limits.daily_limit_usd),
                    "USD per day · 0 = off",
                ),
                (
                    "monthly_limit",
                    format!("${:.2}", state.limits.monthly_limit_usd),
                    "USD per month · 0 = off",
                ),
                (
                    "warn_percent",
                    format!("{}%", state.budget.warn_at_percent),
                    "warn at this % of session",
                ),
            ];
            for (index, (label, value, note)) in
                rows.iter().enumerate().skip(scroll).take(visible_rows)
            {
                let chosen = index == state.selected;
                let editing = chosen && state.editing.is_some();
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                let shown = if editing {
                    format!("{}▏", state.editing.as_deref().unwrap_or(""))
                } else {
                    value.clone()
                };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(
                        format!("{label:<15}"),
                        Style::new()
                            .fg(if chosen { theme::accent() } else { theme::text_colour() })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(" {shown:<11}"),
                        if editing {
                            Style::new().fg(theme::warn()).add_modifier(Modifier::BOLD)
                        } else {
                            theme::text()
                        },
                    ),
                    Span::styled(format!("  {note}"), theme::muted()),
                ]));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                "  Same limits as /limit; saved to your user config.",
                theme::muted(),
            )));
        }
        6 => {
            let rows = [
                ("explore", state.models.explore.clone(), "read-only exploration subagents"),
                ("edit", state.models.edit.clone(), "normal editing turns"),
                ("compact", state.models.compact.clone(), "conversation compaction"),
                ("decision", state.models.decision.clone(), "review, repair and escalation"),
            ];
            for (index, (label, value, note)) in
                rows.iter().enumerate().skip(scroll).take(visible_rows)
            {
                let chosen = index == state.selected;
                let editing = chosen && state.editing.is_some();
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                let shown = if editing {
                    format!("{}▏", state.editing.as_deref().unwrap_or(""))
                } else {
                    value.clone().unwrap_or_else(|| "(main model)".to_owned())
                };
                let value_style = if editing {
                    Style::new().fg(theme::warn()).add_modifier(Modifier::BOLD)
                } else if value.is_some() {
                    theme::text()
                } else {
                    theme::muted()
                };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(
                        format!("{label:<10}"),
                        Style::new()
                            .fg(if chosen { theme::accent() } else { theme::text_colour() })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!(" {shown:<28}"), value_style),
                    Span::styled(format!("  {note}"), theme::muted()),
                ]));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                "  Unset roles use the main model. Enter edits; empty or none clears.",
                theme::muted(),
            )));
        }
        _ => {
            let rows: Vec<(&str, String, &str)> = match state.tab {
                7 => vec![
                    (
                        "repo_map",
                        if state.context.repo_map { "on" } else { "off" }.to_owned(),
                        "add a compact repository map to the system prompt",
                    ),
                    (
                        "max_files",
                        state.context.max_files.to_string(),
                        "maximum files included in the repository map",
                    ),
                ],
                8 => vec![
                    (
                        "enabled",
                        if state.lsp.enabled { "on" } else { "off" }.to_owned(),
                        "collect diagnostics after edits",
                    ),
                    (
                        "timeout_ms",
                        format!("{} ms", state.lsp.timeout_ms),
                        "timeout for one diagnostics request",
                    ),
                ],
                9 => vec![(
                    "redact_secrets",
                    if state.security.redact_secrets { "on" } else { "off" }.to_owned(),
                    "redact secrets from logs, reports and tool output",
                )],
                _ => vec![(
                    "attempts",
                    state.repair.attempts.to_string(),
                    "maximum model attempts in one /fix run",
                )],
            };
            for (index, (label, value, note)) in
                rows.iter().enumerate().skip(scroll).take(visible_rows)
            {
                let chosen = index == state.selected;
                let editing = chosen && state.editing.is_some();
                let marker =
                    if chosen { format!(" {} ", theme::selector()) } else { "   ".to_owned() };
                let shown = if editing {
                    format!("{}▏", state.editing.as_deref().unwrap_or(""))
                } else {
                    value.clone()
                };
                lines.push(Line::from(vec![
                    Span::styled(marker, Style::new().fg(theme::accent())),
                    Span::styled(
                        format!("{label:<15}"),
                        Style::new()
                            .fg(if chosen { theme::accent() } else { theme::text_colour() })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(" {shown:<10}"),
                        if editing {
                            Style::new().fg(theme::warn()).add_modifier(Modifier::BOLD)
                        } else {
                            theme::text()
                        },
                    ),
                    Span::styled(format!("  {note}"), theme::muted()),
                ]));
            }
            lines.push(Line::raw(""));
            let hint = match state.tab {
                7 => "  Saved to [context] in your user config.",
                8 => "  Saved to [lsp] in your user config. 100–60000 ms.",
                9 => "  Saved to [security] in your user config. Default: on.",
                _ => "  Saved to [repair] in your user config. Default: 3 attempts.",
            };
            lines.push(Line::from(Span::styled(hint, theme::muted())));
        }
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(theme::border_focus())
        .padding(Padding::new(1, 1, 0, 0))
        .title(Line::from(Span::styled(title, theme::title())));
    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), area);
}

/// First visible row so the selected row stays on screen.
fn window_start(selected: usize, height: usize, total: usize) -> usize {
    if height == 0 || total <= height || selected < height {
        return 0;
    }
    (selected + 1).saturating_sub(height)
}

/// Live preview of the palette and a sample of interface elements.
#[allow(clippy::too_many_lines)]
fn draw_settings_preview(frame: &mut Frame, area: Rect) {
    let active = theme::active();
    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    let swatches: [(&str, Color); 7] = [
        ("accent", active.accent),
        ("alt", active.accent_alt),
        ("mint", active.mint),
        ("warn", active.warn),
        ("danger", active.danger),
        ("text", active.text),
        ("muted", active.muted),
    ];
    for chunk in swatches.chunks(4) {
        let mut row: Vec<Span<'static>> = vec![Span::raw(" ")];
        for (name, colour) in chunk {
            row.push(Span::styled("██ ", Style::new().fg(*colour)));
            row.push(Span::styled(format!("{name}  "), theme::muted()));
        }
        lines.push(Line::from(row));
    }
    lines.push(Line::raw(""));

    let mut sample = vec![Span::raw(" ")];
    sample.extend(wordmark_spans("true-code", true));
    sample.push(Span::styled(format!("  {} ", active.name), theme::pill(theme::accent())));
    lines.push(Line::from(sample));
    lines.push(Line::raw(""));

    lines.push(Line::from(vec![
        Span::styled("  you ", Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD)),
        Span::styled("› refactor the auth module", theme::text()),
    ]));
    lines.push(Line::from(vec![
        Span::styled("  tc  ", Style::new().fg(theme::accent_alt()).add_modifier(Modifier::BOLD)),
        Span::styled("› I changed the error handling…", theme::text()),
    ]));
    lines.push(Line::from(vec![
        Span::styled("  + ", Style::new().fg(theme::mint())),
        Span::styled("ok  ", Style::new().fg(theme::mint())),
        Span::styled("cargo test --workspace (exit 0)", theme::muted()),
    ]));
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        Span::styled("  ctx ", theme::muted()),
        Span::styled(theme::gauge_full().to_string(), Style::new().fg(theme::mint())),
        Span::styled(theme::gauge_empty().to_string(), Style::new().fg(theme::border_colour())),
        Span::styled(" 8.8k/200k 4% · cache 62% · $0.12/5.00", theme::muted()),
    ]));
    lines.push(Line::from(vec![
        Span::styled("  notice ", theme::muted()),
        Span::styled(format!("{} saved", theme::dot()), Style::new().fg(theme::warn())),
    ]));
    lines.push(Line::raw(""));

    // A framed miniature card in the current border style.
    let mut card_lines = vec![Line::raw("")];
    for line in logo_art().into_iter().take(4) {
        card_lines.push(line);
    }
    card_lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            format!("{} {}: {}", theme::mark(), about::NAME, about::TAGLINE),
            theme::muted(),
        ),
    ]));

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(Style::new().fg(theme::border_colour()))
        .padding(Padding::new(1, 1, 0, 0))
        .title(Line::from(Span::styled(" live preview ", theme::title())));
    lines.extend(card_lines);
    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), area);
}

/// Draws the full-screen About view: About, Developer, Licenses and Update.
fn draw_about(frame: &mut Frame, area: Rect, state: &AboutState) {
    let [head, tabs, body, foot] = Layout::vertical([
        Constraint::Length(4),
        Constraint::Length(1),
        Constraint::Min(6),
        Constraint::Length(1),
    ])
    .areas(area);

    // Header.
    let mut wordmark =
        vec![Span::raw("  "), Span::styled(format!(" {} ", theme::mark()), theme::title())];
    wordmark.extend(wordmark_spans("true-code", true));
    wordmark.push(Span::styled(format!("  v{}", about::VERSION), theme::muted()));
    frame.render_widget(
        Paragraph::new(vec![
            Line::raw(""),
            Line::from(wordmark),
            Line::from(Span::styled(format!("  {}", about::TAGLINE), theme::muted())),
        ]),
        head,
    );

    // Tab bar.
    let mut tab_spans = vec![Span::raw(" ")];
    for (index, name) in ABOUT_TABS.iter().enumerate() {
        let active = index == state.tab;
        let style = if active { theme::pill(theme::accent()) } else { theme::muted() };
        tab_spans.push(Span::styled(format!(" {} {} ", index + 1, name), style));
        tab_spans.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(tab_spans)), tabs);

    // Content.
    let lines = about_tab_lines(state.tab);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme::border_type())
        .border_style(theme::border_focus())
        .padding(Padding::new(1, 1, 0, 0))
        .title(Line::from(Span::styled(
            format!(" {} ", ABOUT_TABS.get(state.tab).copied().unwrap_or("About")),
            theme::title(),
        )));
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: false }).scroll((state.scroll, 0)),
        body,
    );

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "  ←/→ switch tab · 1–4 jump · ↑/↓ scroll · Esc close ",
            theme::muted(),
        ))),
        foot,
    );
}

/// Builds the lines for one About tab.
fn about_tab_lines(tab: usize) -> Vec<Line<'static>> {
    match tab {
        1 => developer_lines(),
        2 => license_lines(),
        3 => update_lines(),
        _ => about_lines(),
    }
}

/// Heading line for a section inside About.
fn heading(text: &str) -> Line<'static> {
    Line::from(Span::styled(
        format!("  {text}"),
        Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD),
    ))
}

/// A `label  value` row for the glance table.
fn glance(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("  {label:<14}"), theme::muted()),
        Span::styled(value.to_owned(), theme::text()),
    ])
}

/// General information about true-code.
fn about_lines() -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    lines.push(heading("What is true-code?"));
    lines.push(Line::raw(""));
    for paragraph in about::ABOUT_PROSE {
        lines.push(Line::from(Span::styled(format!("  {paragraph}"), theme::text())));
        lines.push(Line::raw(""));
    }
    lines.push(heading("At a glance"));
    lines.push(Line::raw(""));
    lines
        .push(glance("Version", &format!("v{} (bin: {} / true-code)", about::VERSION, about::BIN)));
    lines.push(glance("License", about::LICENSE));
    lines.push(glance("Repository", about::REPOSITORY));
    lines.push(glance("Website", about::WEBSITE));
    lines.push(glance(
        "Project state",
        ".truecode/ — rules, skills, hooks, sessions, themes, undo copies",
    ));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        "  Tip: run `truecode about --json` for the same facts as JSON, or `truecode about` in any terminal.",
        theme::muted(),
    )));
    lines
}

/// About the developer, as prose.
fn developer_lines() -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), heading(about::DEVELOPER), Line::raw("")];
    lines.push(Line::from(vec![
        Span::styled("  @philppplik", theme::title()),
        Span::styled("  ·  ", theme::muted()),
        Span::styled(about::DEVELOPER_GITHUB.to_owned(), theme::text()),
    ]));
    lines.push(Line::raw(""));
    for paragraph in about::DEVELOPER_PROSE {
        lines.push(Line::from(Span::styled(format!("  {paragraph}"), theme::text())));
        lines.push(Line::raw(""));
    }
    lines.push(Line::from(Span::styled(
        "  true-code is built in his spare time and released under the MIT licence — no telemetry, no account, no vendor.",
        theme::muted(),
    )));
    lines
}

/// Licence text and third-party crates.
fn license_lines() -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::raw(""),
        heading(&format!("true-code — {}", about::LICENSE)),
        Line::from(Span::styled("  Copyright © 2026 Philipp Paulik", theme::text())),
        Line::raw(""),
    ];
    for line in about::LICENSE_TEXT.lines() {
        lines.push(Line::from(Span::styled(format!("  {line}"), theme::text())));
    }
    lines.push(Line::raw(""));
    lines.push(heading("Direct dependencies"));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        format!("  {:<16} {:<22} {}", "CRATE", "LICENSE", "USED FOR"),
        theme::muted(),
    )));
    for krate in about::CRATES {
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {:<16} ", krate.name),
                Style::new().fg(theme::text_colour()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{:<22} ", krate.license), Style::new().fg(theme::mint())),
            Span::styled(krate.purpose.to_owned(), theme::muted()),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        "  Full third-party notices: THIRD-PARTY-NOTICES.md in the repository.",
        theme::muted(),
    )));
    lines
}

/// Update information for the Update tab.
fn update_lines() -> Vec<Line<'static>> {
    let platform = format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH);
    vec![
        Line::raw(""),
        heading("Updates"),
        Line::raw(""),
        glance("Installed", &format!("true-code v{}", about::VERSION)),
        glance("Platform", &platform),
        Line::raw(""),
        heading("truecode update"),
        Line::from(Span::styled(
            "  Asks GitHub for the newest release and tells you whether this build is behind.",
            theme::text(),
        )),
        Line::from(Span::styled("  It downloads nothing.", theme::muted())),
        Line::raw(""),
        heading("truecode update --yes"),
        Line::from(Span::styled(
            "  Downloads the release binary for this platform, verifies its SHA-256 checksum,",
            theme::text(),
        )),
        Line::from(Span::styled(
            "  swaps the binary in place and keeps the previous one as a backup.",
            theme::text(),
        )),
        Line::raw(""),
        glance("Releases", "https://github.com/philppplik/true-code/releases/latest"),
        Line::raw(""),
        Line::from(Span::styled(
            "  Nothing is installed without --yes, and no update ever runs in the background.",
            theme::muted(),
        )),
    ]
}

/// A line's visible text, for tests.
#[cfg(test)]
fn line_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|span| span.content.as_ref()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_gauge_is_all_empty_segments() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(gauge(0.0), "░".repeat(GAUGE_WIDTH));
    }

    #[test]
    fn a_full_gauge_is_all_filled_segments() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(gauge(1.0), "▓".repeat(GAUGE_WIDTH));
    }

    #[test]
    fn gauge_values_outside_the_range_are_clamped() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(gauge(5.0), "▓".repeat(GAUGE_WIDTH));
        assert_eq!(gauge(-1.0), "░".repeat(GAUGE_WIDTH));
    }

    #[test]
    fn the_gauge_warns_once_the_context_is_mostly_full() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(gauge_colour(0.69), theme::mint());
        assert_eq!(gauge_colour(0.70), theme::warn());
    }

    #[test]
    fn long_tokens_are_hard_wrapped_and_speech_keeps_a_right_gutter() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let wrapped = wrap_text(&format!("prefix {} end", "x".repeat(90)), 30);
        assert!(wrapped.len() > 3, "a long token must break into multiple lines");
        for line in &wrapped {
            assert!(line.chars().count() <= 30, "line exceeds width: {line:?}");
        }

        let long = format!("{} {}", "word ".repeat(60), "y".repeat(80));
        let lines = speech("◆", "tc", theme::accent_alt(), &long, 60, Some("12:34"), "full");
        assert!(lines.len() > 3);
        for line in &lines {
            let text = line_text(line);
            assert!(
                text.chars().count() <= 58,
                "line touches the right border without gutter: {text:?}"
            );
        }
        assert!(
            lines.iter().any(|line| line_text(line).starts_with("                ")),
            "continuation lines must align under the text column"
        );
    }

    #[test]
    fn transcript_text_stops_before_the_right_frame() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let mut app = demo_app();
        app.apply(tc_agent::AgentEvent::Started { model: "test".to_owned() });
        app.apply(tc_agent::AgentEvent::Text {
            text: "word ".repeat(60) + "https://example.com/" + &"z".repeat(80),
        });
        let screen = snapshot(&app, 80, 24);
        let rows: Vec<&str> = screen.lines().filter(|row| row.contains("word")).collect();
        assert!(!rows.is_empty(), "wrapped text must be visible");
        for row in rows {
            let chars: Vec<char> = row.chars().collect();
            assert_eq!(chars.len(), 80);
            assert_eq!(chars[79], '│', "right frame missing: {row:?}");
            assert_eq!(chars[77], ' ', "one column of gutter missing: {row:?}");
            assert_eq!(chars[78], ' ', "two columns of gutter missing: {row:?}");
        }
    }

    #[test]
    fn footer_uses_latest_context_while_sidebar_keeps_session_totals() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let mut app = demo_app();
        app.context_window = 200_000;
        app.apply(tc_agent::AgentEvent::TurnCompleted {
            usage: tc_core::Usage { input_tokens: 8_800, output_tokens: 100, ..Default::default() },
            cost: tc_core::Cost::default(),
        });
        app.apply(tc_agent::AgentEvent::TurnCompleted {
            usage: tc_core::Usage {
                input_tokens: 45_000,
                cache_read_tokens: 5_000,
                output_tokens: 100,
                ..Default::default()
            },
            cost: tc_core::Cost::default(),
        });
        let footer = line_text(&context_line(&app));
        assert!(footer.contains("50k/200k 25%"), "footer must show latest context: {footer}");
        assert!(!footer.contains("58.8k"), "footer must not show cumulative input: {footer}");
        let screen = snapshot(&app, 120, 34);
        assert!(screen.contains("tokens Σ"), "session totals must be labelled as sums");
        assert!(screen.contains("in 58.8k"), "session input total should stay visible: {screen}");
        assert!(
            screen.contains("25% · 50k/200k"),
            "sidebar context must use latest turn: {screen}"
        );
    }

    #[test]
    fn every_heading_font_renders_a_distinct_non_empty_wordmark() {
        let _guard = theme::test_guard();
        let cwd = std::path::Path::new(".");
        let mut rendered = Vec::new();
        for style in tc_config::theme::FONT_STYLES {
            let config = tc_config::ThemeConfig { font: style.to_owned(), ..Default::default() };
            let _ = theme::apply(&config, cwd);
            let spans = wordmark_spans("true-code", true);
            assert!(!spans.is_empty(), "font `{style}` rendered nothing");
            let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
            assert!(!text.trim().is_empty(), "font `{style}` rendered only spaces");
            let key: Vec<(String, String)> = spans
                .iter()
                .map(|span| (span.content.to_string(), format!("{:?}", span.style)))
                .collect();
            assert!(!rendered.contains(&key), "font `{style}` is not visually distinct");
            rendered.push(key);
            if style == "block" {
                let block = block_word("true-code").expect("block glyphs for true-code");
                assert_eq!(block.len(), 5);
            }
            let welcome = welcome_lines();
            assert!(welcome.len() > 5, "welcome screen empty for font `{style}`");
        }
        theme::set(theme::Theme::default());
    }

    #[test]
    fn token_counts_stay_readable_at_every_magnitude() {
        assert_eq!(format_tokens(0), "0");
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1_000), "1k");
        assert_eq!(format_tokens(8_800), "8.8k");
        assert_eq!(format_tokens(12_400), "12.4k");
        assert_eq!(format_tokens(200_000), "200k");
    }

    #[test]
    fn every_status_has_a_label_that_names_its_exit() {
        assert!(status_label(Status::Working).contains("Esc"));
        assert_eq!(status_label(Status::Idle), "ready");
    }

    #[test]
    fn every_about_tab_renders_content() {
        for tab in 0..ABOUT_TABS.len() {
            let lines = about_tab_lines(tab);
            assert!(lines.len() > 3, "tab {tab} has no content");
        }
    }

    #[test]
    fn the_about_text_is_prose_and_has_no_bullet_lists() {
        let lines = developer_lines();
        let first_prose = lines
            .iter()
            .map(line_text)
            .find(|line| line.contains("Abitur"))
            .expect("the developer bio is present");
        assert!(!first_prose.trim_start().starts_with(['-', '*', '•']));
    }

    #[test]
    fn the_licenses_tab_contains_the_mit_text_and_every_crate() {
        let text: String = license_lines().iter().map(line_text).collect::<Vec<_>>().join("\n");
        assert!(text.contains("MIT License"));
        for krate in about::CRATES {
            assert!(text.contains(krate.name), "{} missing from the licenses tab", krate.name);
        }
    }

    #[test]
    fn shortening_never_exceeds_the_limit() {
        assert_eq!(shorten("abcdef", 4), "abc…");
        assert_eq!(shorten("abc", 4), "abc");
    }

    #[test]
    fn the_logo_art_matches_the_theme_style() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        assert_eq!(logo_art().len(), theme::LOGO_HALF.len());

        let minimal = tc_config::ThemeConfig {
            logo_style: "minimal".to_owned(),
            ..tc_config::ThemeConfig::default()
        };
        let _ = theme::apply(&minimal, std::path::Path::new("."));
        assert_eq!(logo_art().len(), 1);
        theme::set(theme::Theme::default());
    }

    #[test]
    fn the_model_and_chat_pickers_render_their_rows() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let mut app = demo_app();
        app.provider = "openrouter".to_owned();
        let choices = crate::models::choices("openrouter", "");
        app.open_model_picker("openrouter".to_owned(), choices);
        let models = snapshot(&app, 120, 34);
        println!("\n=== MODEL PICKER ===\n{models}");
        assert!(models.contains("openrouter/auto"));
        assert!(models.contains("router"), "role tags must show in the picker");
        app.close_model_picker();

        app.open_chat_picker(vec![crate::chats::ChatSummary {
            id: "abc".to_owned(),
            title: "Fix the parser".to_owned(),
            model: "anthropic/claude-sonnet-4-5".to_owned(),
            prompts: 3,
            cost_usd: 0.42,
            modified: "18:01".to_owned(),
            path: std::path::PathBuf::from("events.jsonl"),
        }]);
        let chats = snapshot(&app, 120, 34);
        println!("\n=== CHAT PICKER ===\n{chats}");
        assert!(chats.contains("Fix the parser"));
        assert!(chats.contains("$0.42"));
    }

    #[test]
    fn the_settings_window_keeps_the_selection_in_view() {
        assert_eq!(window_start(0, 5, 12), 0);
        assert_eq!(window_start(4, 5, 12), 0);
        assert_eq!(window_start(5, 5, 12), 1);
        assert_eq!(window_start(11, 5, 12), 7);
    }

    #[test]
    fn every_builtin_theme_has_a_picker_entry() {
        assert!(!tc_config::theme::BUILTIN_THEMES.is_empty());
        assert_eq!(SETTINGS_TABS.len(), 11);
        assert_eq!(COLOR_FIELDS.len(), 12);
        assert_eq!(crate::app::STYLE_FIELDS.len(), 6);
        assert_eq!(crate::app::BOOT_FIELDS.len(), 4);
        assert_eq!(crate::app::CHAT_FIELDS.len(), 5);
        assert_eq!(crate::app::SPEND_FIELDS.len(), 4);
        assert_eq!(crate::app::MODEL_FIELDS.len(), 4);
        assert_eq!(crate::app::CONTEXT_FIELDS.len(), 2);
        assert_eq!(crate::app::LSP_FIELDS.len(), 2);
        assert_eq!(crate::app::SECURITY_FIELDS.len(), 1);
        assert_eq!(crate::app::REPAIR_FIELDS.len(), 1);
    }

    /// Renders the whole screen into a plain text grid, without a terminal.
    fn snapshot(app: &App, width: u16, height: u16) -> String {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
        terminal.draw(|frame| draw(frame, app)).expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buffer.cell((x, y)).map_or(" ", |cell| cell.symbol()));
            }
            out.push('\n');
        }
        out
    }

    fn demo_app() -> App {
        App::new(
            "anthropic/claude-sonnet-4-5".to_owned(),
            200_000,
            tc_core::Price {
                input_per_mtok: 3.0,
                output_per_mtok: 15.0,
                cached_input_per_mtok: 0.3,
                cache_write_per_mtok: 3.75,
            },
            tc_config::Budget::default(),
            tc_agent::PermissionMode::Write,
            3,
        )
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn every_screen_renders_its_key_elements() {
        let _guard = theme::test_guard();
        theme::set(theme::Theme::default());
        let mut app = demo_app();

        let welcome = snapshot(&app, 120, 34);
        println!("\n=== WELCOME ===\n{welcome}");
        for needle in ["true-code", "transcript", "session", "message", "plan", "proof"] {
            assert!(welcome.contains(needle), "welcome screen misses `{needle}`");
        }

        app.apply(tc_agent::AgentEvent::Started { model: "claude-sonnet-4-5".to_owned() });
        app.apply(tc_agent::AgentEvent::Text { text: "Reading the module now.".to_owned() });
        app.apply(tc_agent::AgentEvent::Plan {
            todos: vec![
                tc_tools::TodoItem {
                    content: "Find the bug".to_owned(),
                    status: tc_tools::TodoStatus::InProgress,
                },
                tc_tools::TodoItem {
                    content: "Write the fix".to_owned(),
                    status: tc_tools::TodoStatus::Pending,
                },
            ],
        });
        app.apply(tc_agent::AgentEvent::Finished { reason: tc_agent::FinishReason::Completed });
        for ch in "/".chars() {
            app.insert_char(ch);
        }
        let palette = snapshot(&app, 120, 34);
        println!("\n=== SLASH PALETTE ===\n{palette}");
        for needle in ["/settings", "/about", "/model", "/chats", "/spent", "/limit"] {
            assert!(palette.contains(needle), "slash palette misses `{needle}`");
        }
        assert!(!palette.contains("/theme"), "/theme must not be advertised");
        app.input.clear();
        app.cursor = 0;

        app.ask(tc_agent::ApprovalRequest {
            tool: "patch".to_owned(),
            effect: Effect::Write(tc_tools::FileDiff::new(
                "src/auth.rs",
                Some("fn old() {}\n"),
                "fn new() {}\n",
            )),
            violations: Vec::new(),
        });
        let approval = snapshot(&app, 120, 34);
        println!("\n=== APPROVAL ===\n{approval}");
        assert!(approval.contains("src/auth.rs"));
        assert!(approval.contains("[y] apply"));
        app.clear_pending();

        app.question = Some(tc_agent::Question {
            concept: "error handling".to_owned(),
            question: "What happens when the write fails?".to_owned(),
            options: vec!["It panics".to_owned(), "The error is returned".to_owned()],
            correct: 1,
            explanation: "Because the function returns a Result.".to_owned(),
        });
        let question = snapshot(&app, 120, 34);
        println!("\n=== QUESTION ===\n{question}");
        assert!(question.contains("What happens when the write fails?"));
        app.clear_question();

        app.open_about();
        for (tab, label) in ABOUT_TABS.iter().enumerate() {
            app.about_tab(tab);
            let screen = snapshot(&app, 120, 34);
            println!("\n=== ABOUT: {label} ===\n{screen}");
            assert!(screen.contains(label), "about tab {label} is not labelled");
        }
        app.close_about();

        app.open_settings();
        let theme_tab = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: theme ===\n{theme_tab}");
        for needle in [
            "Theme",
            "Colors",
            "Style",
            "Boot",
            "Chat",
            "Spend",
            "Models",
            "Context",
            "LSP",
            "Security",
            "Repair",
            "live preview",
            "sunset",
        ] {
            assert!(theme_tab.contains(needle), "settings misses `{needle}`");
        }
        app.settings_next_tab();
        let colours = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: colors ===\n{colours}");
        assert!(colours.contains("accent_alt"));
        app.settings_tab(2);
        let style = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: style ===\n{style}");
        assert!(style.contains("border_style"));
        assert!(style.contains("wordmark"), "font presets must be explained in settings");
        app.settings_tab(3);
        let boot = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: boot ===\n{boot}");
        assert!(boot.contains("skip_on_key"));
        app.settings_tab(4);
        let chat = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: chat ===\n{chat}");
        assert!(chat.contains("detail"));
        assert!(chat.contains("loader_style"));
        app.settings_tab(5);
        let spend = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: spend ===\n{spend}");
        assert!(spend.contains("session_limit"));
        assert!(spend.contains("daily_limit"));
        app.settings_tab(6);
        let models = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: models ===\n{models}");
        assert!(models.contains("explore"));
        assert!(models.contains("decision"));
        assert!(models.contains("(main model)"), "unset roles must show the fallback");
        app.settings_tab(7);
        let context = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: context ===\n{context}");
        assert!(context.contains("repo_map"));
        assert!(context.contains("max_files"));
        assert!(context.contains("200"), "default max_files must be visible");
        app.settings_tab(8);
        let lsp = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: lsp ===\n{lsp}");
        assert!(lsp.contains("enabled"));
        assert!(lsp.contains("timeout_ms"));
        assert!(lsp.contains("6000"));
        app.settings_tab(9);
        let security = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: security ===\n{security}");
        assert!(security.contains("redact_secrets"));
        assert!(security.contains("on"));
        app.settings_tab(10);
        let repair = snapshot(&app, 120, 34);
        println!("\n=== SETTINGS: repair ===\n{repair}");
        assert!(repair.contains("attempts"));
        assert!(repair.contains('3'), "default attempts must be visible");
        app.close_settings();

        let narrow = snapshot(&app, 72, 24);
        println!("\n=== NARROW ===\n{narrow}");
        assert!(narrow.contains("transcript"), "narrow transcript vanished");
        assert!(narrow.contains("Reading the module now."), "transcript text vanished");
        assert!(!narrow.contains(" session "), "sidebar must collapse on narrow screens");

        let backend = ratatui::backend::TestBackend::new(100, 30);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
        terminal.draw(|frame| draw_boot(frame, 1.0, "logo")).expect("draw boot");
        let buffer = terminal.backend().buffer().clone();
        let mut boot = String::new();
        for y in 0..30 {
            for x in 0..100 {
                boot.push_str(buffer.cell((x, y)).map_or(" ", |cell| cell.symbol()));
            }
            boot.push('\n');
        }
        println!("\n=== BOOT ===\n{boot}");
        assert!(boot.contains("true-code"), "boot intro misses the wordmark");
        assert!(boot.contains("agentic"), "boot intro misses the tagline");
    }
}
