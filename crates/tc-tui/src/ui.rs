//! Rendering.
//!
//! Layout, top to bottom:
//!
//! ```text
//! ◆ true-code v0.2.0                              ● ready · anthropic/… · write
//! ╭ transcript ─────────────────────────────╮ ╭ session ──────────╮
//! │ ❯ you  › refactor the auth module       │ │ model    …        │
//! │ ◆ tc   › I changed the error handling…  │ │ spent    $0.12    │
//! │                                         │ ╭ plan ─────────────╮
//! │                                         │ │ ◐ Write the fix   │
//! ╰ ctx ▓▓▓░░░░░░░ 12.4k · cache 62% · $0.12/5.00 ╯ ╭ proof ────────────╮
//! ╭ message ────────────────────────────────╮ │ ● VERIFIED        │
//! │ ❯ refactor the auth module▏             │ ╰───────────────────╯
//! ╰ Enter send · Esc abort · / commands ────╯
//! ```
//!
//! Accessibility rules that are not negotiable here: no blinking, never colour as
//! the only carrier of meaning (roles also have shape gutters), and every state is
//! legible on a monochrome terminal.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use tc_agent::{Effect, Proof, Risk};
use tc_config::about;
use tc_tools::TodoStatus;

use crate::app::{ABOUT_TABS, AboutState, App, Entry, PendingApproval, Status, ToolState};
use crate::theme;

/// Number of segments in the context gauge.
const GAUGE_WIDTH: usize = 10;

/// Width of one gauge segment as a fraction of the whole.
const GAUGE_STEP: f64 = 1.0 / 10.0;

/// Share of the screen the confirmation modal occupies, in percent.
const MODAL_WIDTH_PERCENT: u16 = 86;
/// Share of the screen height the confirmation modal occupies, in percent.
const MODAL_HEIGHT_PERCENT: u16 = 78;

/// Minimum width before the session sidebar is shown.
const SIDEBAR_MIN_WIDTH: u16 = 104;

/// Draws the whole frame.
pub fn draw(frame: &mut Frame, app: &App) {
    if let Some(state) = &app.about {
        draw_about(frame, frame.area(), state);
        return;
    }

    let [header, body, input] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(6), Constraint::Length(3)])
            .areas(frame.area());

    draw_header(frame, header, app);

    if body.width >= SIDEBAR_MIN_WIDTH && body.height >= 12 {
        let [main, side] = Layout::horizontal([Constraint::Min(40), Constraint::Length(32)])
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

    // Drawn last so it sits above everything: a confirmation that can be missed
    // behind other content is not a confirmation.
    if let Some(pending) = &app.pending {
        draw_approval(frame, frame.area(), pending);
    } else if let Some(question) = &app.question {
        draw_question(frame, frame.area(), question);
    }
}

/// Renders text as one span per character, coloured along the brand gradient.
fn gradient_spans(text: &str, bold: bool) -> Vec<Span<'static>> {
    let width = text.chars().count();
    text.chars()
        .enumerate()
        .map(|(index, ch)| {
            let mut style = Style::new().fg(theme::gradient_colour(index, width));
            if bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            Span::styled(ch.to_string(), style)
        })
        .collect()
}

/// Draws the brand header bar.
fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let [left, _right] =
        Layout::horizontal([Constraint::Min(20), Constraint::Length(46)]).areas(area);

    let mut brand = vec![Span::styled(" ◆ ", theme::title())];
    brand.extend(gradient_spans(&format!("{} ", about::NAME), true));
    brand.push(Span::styled(format!("v{}", about::VERSION), theme::muted()));
    frame.render_widget(Paragraph::new(Line::from(brand)), left);

    let status_colour = status_colour(app.status);
    let right = Line::from(vec![
        Span::styled("● ", Style::new().fg(status_colour)),
        Span::styled(status_label(app.status).to_owned(), Style::new().fg(status_colour)),
        Span::styled(" · ", theme::muted()),
        Span::styled(shorten(&app.model, 26), theme::text()),
        Span::styled(" · ", theme::muted()),
        Span::styled(format!(" {} ", app.mode.label()), theme::pill(mode_colour(app.mode))),
        Span::raw(" "),
    ]);
    frame.render_widget(Paragraph::new(right).alignment(Alignment::Right), right_area(area));
}

/// Keeps the right-aligned header from running under the brand on narrow screens.
fn right_area(area: Rect) -> Rect {
    let start = area.x + area.width.saturating_sub(46);
    Rect { x: start, y: area.y, width: area.width.min(46), height: area.height }
}

/// Draws the transcript, framed by the context and cost line.
fn draw_transcript(frame: &mut Frame, area: Rect, app: &App) {
    let border_colour = if app.status == Status::Working { theme::ACCENT } else { theme::BORDER };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border_colour))
        .title(Line::from(vec![
            Span::styled(" transcript ", theme::title()),
            Span::styled(status_chip(app), theme::muted()),
        ]))
        .title_bottom(context_line(app));

    let lines: Vec<Line<'_>> = if app.entries.is_empty() {
        welcome_lines()
    } else {
        app.entries.iter().flat_map(entry_lines).collect()
    };

    let paragraph =
        Paragraph::new(lines).block(block).wrap(Wrap { trim: false }).scroll((app.scroll, 0));

    frame.render_widget(paragraph, area);
}

/// A short status word shown beside the transcript title.
fn status_chip(app: &App) -> String {
    match app.status {
        Status::Idle if app.entries.is_empty() => String::new(),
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
    Line::from(vec![
        Span::styled(" ctx ", theme::muted()),
        Span::styled(gauge(fill), Style::new().fg(gauge_colour(fill))),
        Span::styled(format!(" {} ", format_tokens(app.usage.total_input())), theme::muted()),
        Span::styled("· ", theme::muted()),
        Span::styled(format!("{cache} "), theme::muted()),
        Span::styled("· ", theme::muted()),
        Span::styled(app.cost.display(), Style::new().fg(cost_colour(app))),
        Span::styled(format!("/{:.2} ", app.budget.session_limit_usd), theme::muted()),
    ])
}

/// Draws the session sidebar: what this session is, what it is doing, and what
/// it has proven.
fn draw_sidebar(frame: &mut Frame, area: Rect, app: &App) {
    let plan_height = if app.plan.is_empty() {
        4
    } else {
        u16::try_from(app.plan.len() + 2).unwrap_or(6).clamp(4, 9)
    };
    let [session, plan, proof] = Layout::vertical([
        Constraint::Length(10),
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
    let mut lines = vec![
        kv("model", shorten(&app.model, 22), theme::text()),
        kv("mode", app.mode.label().to_owned(), Style::new().fg(mode_colour(app.mode))),
        kv("rules", format!("{} checked", app.rules), theme::text()),
        kv(
            "spent",
            format!("{} / ${:.2}", app.cost.display(), app.budget.session_limit_usd),
            Style::new().fg(cost_colour(app)),
        ),
        kv(
            "tokens",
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
            format!("{} {:.0}%", gauge(app.context_fill()), app.context_fill() * 100.0),
            Style::new().fg(gauge_colour(app.context_fill())),
        ),
    ];
    if let Some(notice) = &app.notice {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!(" ! {}", shorten(notice, 26)),
            Style::new().fg(theme::WARN),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(card(" session ", theme::BORDER)).wrap(Wrap { trim: false }),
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
        app.plan
            .iter()
            .map(|item| {
                let colour = todo_colour(item.status);
                let text_colour =
                    if item.status == TodoStatus::Completed { theme::MUTED } else { theme::TEXT };
                Line::from(vec![
                    Span::styled(format!(" {} ", item.status.marker()), Style::new().fg(colour)),
                    Span::styled(shorten(&item.content, 28), Style::new().fg(text_colour)),
                ])
            })
            .collect()
    };
    frame.render_widget(Paragraph::new(lines).block(card(&title, theme::BORDER)), area);
}

/// The proof card: the verdict of the most recent run.
fn draw_proof_card(frame: &mut Frame, area: Rect, app: &App) {
    let mut lines = Vec::new();
    match app.last_proof() {
        Some(proof) => {
            let verdict = proof.verdict();
            let colour = if verdict.is_alarming() { theme::DANGER } else { theme::MINT };
            lines.push(Line::from(vec![
                Span::styled(" ● ", Style::new().fg(colour)),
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
                    Style::new().fg(theme::DANGER),
                )));
            }
        }
        None => lines.push(Line::from(Span::styled(" Nothing proven yet.", theme::muted()))),
    }
    frame.render_widget(
        Paragraph::new(lines).block(card(" proof ", theme::BORDER)).wrap(Wrap { trim: false }),
        area,
    );
}

/// A rounded card with a coloured border and a title.
fn card(title: &str, colour: Color) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(colour))
        .title(Line::from(Span::styled(
            title.to_owned(),
            Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
        )))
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
fn draw_question(frame: &mut Frame, area: Rect, question: &tc_agent::Question) {
    let modal = centred(area, MODAL_WIDTH_PERCENT, MODAL_HEIGHT_PERCENT);
    frame.render_widget(Clear, modal);

    let mut lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            format!("  {}", question.question),
            Style::new().fg(theme::TEXT).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
    ];

    for (index, option) in question.options.iter().enumerate() {
        lines.push(Line::from(vec![
            Span::styled(
                format!("   {}  ", index + 1),
                Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(option.clone(), theme::text()),
        ]));
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::ACCENT_ALT))
        .style(Style::new().bg(theme::SURFACE))
        .title(Span::styled(
            format!(" ◆ {} ", question.concept),
            Style::new().fg(theme::ACCENT_ALT).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::from(Span::styled(
            "  Press a number to answer  ·  Esc to skip  ",
            theme::text(),
        )));

    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), modal);
}

/// Draws the change-confirmation modal.
fn draw_approval(frame: &mut Frame, area: Rect, pending: &PendingApproval) {
    let modal = centred(area, MODAL_WIDTH_PERCENT, MODAL_HEIGHT_PERCENT);
    frame.render_widget(Clear, modal);

    let (title, mut body, mut accent) = match &pending.request.effect {
        Effect::Write(diff) => {
            (format!(" {} ", diff.summary()), diff_lines(&diff.text), theme::ACCENT)
        }
        Effect::Execute { command, risk } => {
            let mut lines = vec![
                Line::raw(""),
                Line::from(Span::styled(
                    format!("  $ {command}"),
                    Style::new().fg(theme::TEXT).add_modifier(Modifier::BOLD),
                )),
                Line::raw(""),
            ];
            let accent = match risk {
                Risk::Normal => theme::ACCENT,
                Risk::High { reason } => {
                    lines.push(Line::from(Span::styled(
                        format!("  ! This {reason}."),
                        Style::new().fg(theme::DANGER).add_modifier(Modifier::BOLD),
                    )));
                    lines.push(Line::raw(""));
                    theme::DANGER
                }
            };
            (" run a command ".to_owned(), lines, accent)
        }
        Effect::Fetch { url } => (
            " fetch a URL ".to_owned(),
            vec![
                Line::raw(""),
                Line::from(Span::styled(
                    format!("  GET {url}"),
                    Style::new().fg(theme::TEXT).add_modifier(Modifier::BOLD),
                )),
                Line::raw(""),
                Line::from(Span::styled(
                    "  A network request leaves this machine. Nothing is written to your project.",
                    theme::muted(),
                )),
                Line::raw(""),
            ],
            theme::ACCENT_ALT,
        ),
        // Never shown: read-only effects are not sent for approval.
        Effect::ReadOnly => (" no change ".to_owned(), Vec::new(), theme::MUTED),
    };

    // Broken rules go at the very top, above the diff, and turn the whole modal
    // red. A warning below a forty-line diff is a warning nobody reads.
    if pending.request.breaks_a_rule() {
        accent = theme::DANGER;
        let mut header = vec![Line::from(Span::styled(
            "  This breaks rules you set:",
            Style::new().fg(theme::DANGER).add_modifier(Modifier::BOLD),
        ))];
        for violation in &pending.request.violations {
            header.push(Line::from(Span::styled(
                format!("    ! {}", violation.summary()),
                Style::new().fg(theme::DANGER),
            )));
        }
        header.push(Line::raw(""));
        header.append(&mut body);
        body = header;
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(accent))
        .style(Style::new().bg(theme::SURFACE))
        .title(Span::styled(title, Style::new().fg(accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(
            " [y] apply  ·  [n] skip  ·  [a] always for this tool  ·  [Esc] stop ",
            theme::text(),
        )));

    frame.render_widget(Paragraph::new(body).block(block).scroll((pending.scroll, 0)), modal);
}

/// Colours a unified diff line by line.
fn diff_lines(text: &str) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| {
            // Colour *and* the leading sign, so the diff still reads correctly
            // without colour.
            let colour = match line.chars().next() {
                Some('+') => theme::MINT,
                Some('-') => theme::DANGER,
                Some('…') => theme::MUTED,
                _ => theme::TEXT,
            };
            Line::from(Span::styled(format!(" {line}"), Style::new().fg(colour)))
        })
        .collect()
}

/// Centres a rectangle inside `area`.
fn centred(area: Rect, width_percent: u16, height_percent: u16) -> Rect {
    let [_, middle, _] = Layout::vertical([
        Constraint::Percentage((100 - height_percent) / 2),
        Constraint::Percentage(height_percent),
        Constraint::Percentage((100 - height_percent) / 2),
    ])
    .areas(area);

    let [_, centre, _] = Layout::horizontal([
        Constraint::Percentage((100 - width_percent) / 2),
        Constraint::Percentage(width_percent),
        Constraint::Percentage((100 - width_percent) / 2),
    ])
    .areas(middle);

    centre
}

/// Renders a fill ratio as a text gauge.
///
/// Text rather than colour blocks, so the state survives a monochrome terminal.
/// Built by comparing against segment thresholds rather than casting a scaled
/// float to an index — no rounding mode to get wrong, no truncation to guard.
fn gauge(fill: f64) -> String {
    let clamped = fill.clamp(0.0, 1.0);
    let mut bar = String::with_capacity(GAUGE_WIDTH * '▓'.len_utf8());
    let mut threshold = 0.0_f64;

    for _ in 0..GAUGE_WIDTH {
        threshold += GAUGE_STEP;
        bar.push(if clamped >= threshold - GAUGE_STEP / 2.0 { '▓' } else { '░' });
    }
    bar
}

/// Formats a token count compactly, e.g. `12.4k`.
fn format_tokens(tokens: u32) -> String {
    if tokens < 1_000 {
        return format!("{tokens}");
    }
    format!("{:.1}k", f64::from(tokens) / 1_000.0)
}

/// Colour of the context gauge — mint while healthy, amber as it fills.
fn gauge_colour(fill: f64) -> Color {
    if fill >= 0.7 { theme::WARN } else { theme::MINT }
}

/// Colour of the cost readout, driven by the configured budget.
fn cost_colour(app: &App) -> Color {
    if app.budget.is_exhausted(app.cost.usd) {
        theme::DANGER
    } else if app.budget.should_warn(app.cost.usd) {
        theme::WARN
    } else {
        theme::TEXT
    }
}

/// Human-readable label for a status.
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
const fn mode_colour(mode: tc_agent::PermissionMode) -> Color {
    match mode {
        tc_agent::PermissionMode::ReadOnly => theme::MUTED,
        tc_agent::PermissionMode::Write => theme::WARN,
        tc_agent::PermissionMode::Full => theme::DANGER,
    }
}

/// Colour for a status.
const fn status_colour(status: Status) -> Color {
    match status {
        Status::Idle => theme::MINT,
        Status::Working => theme::ACCENT,
        Status::BudgetExhausted => theme::DANGER,
    }
}

/// Colour for a plan item.
const fn todo_colour(status: TodoStatus) -> Color {
    match status {
        TodoStatus::Pending => theme::MUTED,
        TodoStatus::InProgress => theme::ACCENT,
        TodoStatus::Completed => theme::MINT,
        TodoStatus::Cancelled => theme::DANGER,
    }
}

/// Turns one transcript entry into renderable lines.
fn entry_lines(entry: &Entry) -> Vec<Line<'static>> {
    match entry {
        Entry::User(text) => speech("❯", "you", theme::ACCENT, text),
        Entry::Assistant(text) => speech("◆", "tc ", theme::ACCENT_ALT, text),
        Entry::Proof(proof) => proof_lines(proof),
        Entry::Tool { tool, summary, state } => vec![
            Line::from(vec![
                Span::styled(
                    format!("  {} ", tool_marker(*state)),
                    Style::new().fg(tool_colour(*state)),
                ),
                Span::styled(
                    tool.clone(),
                    Style::new().fg(tool_colour(*state)).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" {summary}"), theme::muted()),
            ]),
            Line::raw(""),
        ],
    }
}

/// Renders a spoken line with its gutter.
///
/// Continuation lines of a multi-line message keep the gutter column so the
/// speaker stays obvious without repeating the label on every line.
fn speech(
    marker: &'static str,
    role: &'static str,
    colour: Color,
    text: &str,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if index == 0 {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {marker} "),
                    Style::new().fg(colour).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{role} › "),
                    Style::new().fg(colour).add_modifier(Modifier::BOLD),
                ),
                Span::styled(line.to_owned(), theme::text()),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::raw("    "),
                Span::styled("    › ".to_owned(), theme::muted()),
                Span::styled(line.to_owned(), theme::text()),
            ]));
        }
    }
    if text.is_empty() {
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {marker} "),
                Style::new().fg(colour).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{role} › "),
                Style::new().fg(colour).add_modifier(Modifier::BOLD),
            ),
        ]));
    }
    lines.push(Line::raw(""));
    lines
}

/// Renders the proof panel.
///
/// The verdict comes first and is coloured by whether it is alarming. A panel
/// whose conclusion is buried under six lines of detail is a panel that gets
/// skimmed, and the conclusion is the entire point.
fn proof_lines(proof: &Proof) -> Vec<Line<'static>> {
    let verdict = proof.verdict();
    let colour = if verdict.is_alarming() { theme::DANGER } else { theme::MINT };

    let mut lines = vec![Line::from(vec![
        Span::styled("  ⬢ proof ", theme::muted()),
        Span::styled(
            verdict.label().to_owned(),
            Style::new().fg(colour).add_modifier(Modifier::BOLD),
        ),
    ])];

    if let Some(advice) = verdict.advice() {
        lines
            .push(Line::from(Span::styled(format!("          {advice}"), Style::new().fg(colour))));
    }

    for path in &proof.changed {
        lines.push(Line::from(Span::styled(format!("          changed {path}"), theme::muted())));
    }

    for check in &proof.checks {
        let (mark, colour) =
            if check.passed() { ("ok  ", theme::MINT) } else { ("FAIL", theme::DANGER) };
        lines.push(Line::from(vec![
            Span::styled(format!("          {mark} "), Style::new().fg(colour)),
            Span::styled(format!("{} (exit {})", check.command, check.exit_code), theme::muted()),
        ]));
    }

    for violation in &proof.violations {
        lines.push(Line::from(Span::styled(
            format!("          rule broken: {}", violation.summary()),
            Style::new().fg(theme::DANGER),
        )));
    }

    lines.push(Line::raw(""));
    lines
}

/// Symbol for a tool's state.
///
/// A shape, not just a colour: the state has to survive a monochrome terminal and
/// a colour-blind reader.
const fn tool_marker(state: ToolState) -> &'static str {
    match state {
        ToolState::Running => "◌",
        ToolState::Done => "●",
        ToolState::Failed => "✗",
    }
}

/// Colour for a tool's state.
const fn tool_colour(state: ToolState) -> Color {
    match state {
        ToolState::Running => theme::WARN,
        ToolState::Done => theme::MINT,
        ToolState::Failed => theme::DANGER,
    }
}

/// First-run guidance, shown while the transcript is empty.
fn welcome_lines() -> Vec<Line<'static>> {
    let mut logo = vec![Span::raw("  ")];
    logo.extend(gradient_spans("◆ true-code", true));
    logo.push(Span::styled(format!("  v{}", about::VERSION), theme::muted()));

    vec![
        Line::raw(""),
        Line::from(logo),
        Line::from(Span::styled(format!("  {}", about::TAGLINE), theme::muted())),
        Line::raw(""),
        Line::from(Span::styled(
            "  Ask a question to start, or type / for commands.",
            Style::new().fg(theme::TEXT).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(Span::styled(
            "  Every turn shows what it cost. Esc aborts mid-answer. Nothing is",
            theme::muted(),
        )),
        Line::from(Span::styled(
            "  written to your project without you seeing the diff first.",
            theme::muted(),
        )),
        Line::raw(""),
        Line::from(vec![
            Span::styled("  /about ", theme::title()),
            Span::styled("opens the about screen · ", theme::muted()),
            Span::styled("/help ", theme::title()),
            Span::styled("lists every command", theme::muted()),
        ]),
    ]
}

/// Draws the input box and the key hints.
fn draw_input(frame: &mut Frame, area: Rect, app: &App) {
    let hint = app.notice.clone().unwrap_or_else(|| {
        " Enter send · Esc abort · Ctrl+C quit · / commands · PgUp/PgDn scroll ".to_owned()
    });
    let hint_colour = if app.notice.is_some() { theme::WARN } else { theme::MUTED };
    let border_colour = if app.notice.is_some() {
        theme::WARN
    } else if app.status == Status::Idle {
        theme::ACCENT
    } else {
        theme::BORDER
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border_colour))
        .title(Line::from(Span::styled(" message ", theme::title())))
        .title_bottom(Line::from(Span::styled(hint, Style::new().fg(hint_colour))));

    let line = if app.input.is_empty() {
        Line::from(vec![
            Span::styled(" ❯ ", Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled("Ask anything, or type / for commands".to_owned(), style_placeholder()),
        ])
    } else {
        Line::from(vec![
            Span::styled(" ❯ ", Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(app.input.clone(), theme::text()),
        ])
    };

    frame.render_widget(Paragraph::new(line).block(block), area);

    // Place the real terminal cursor so screen readers and the terminal agree
    // with what the user sees.
    let cursor_column =
        area.x + 4 + u16::try_from(app.input[..app.cursor].chars().count()).unwrap_or(0);
    frame.set_cursor_position((
        cursor_column.min(area.x + area.width.saturating_sub(2)),
        area.y + 1,
    ));
}

/// Style for input placeholder text.
const fn style_placeholder() -> Style {
    Style::new().fg(theme::MUTED).add_modifier(Modifier::ITALIC)
}

/// Draws the slash-command suggestion list above the input box.
fn draw_palette(frame: &mut Frame, input_area: Rect, app: &App) {
    let completions = app.completions();
    if completions.is_empty() {
        return;
    }
    let rows = completions.len().min(6);
    let height = u16::try_from(rows).unwrap_or(6) + 2;
    if input_area.y < height + 1 {
        return;
    }
    let width = input_area.width.saturating_sub(2).min(72);
    let popup = Rect { x: input_area.x + 1, y: input_area.y - height, width, height };

    frame.render_widget(Clear, popup);
    let lines: Vec<Line<'static>> = completions
        .iter()
        .take(rows)
        .enumerate()
        .map(|(index, (name, description))| {
            let marker = if index == 0 { " ▸ " } else { "   " };
            Line::from(vec![
                Span::styled(marker, Style::new().fg(theme::ACCENT)),
                Span::styled(
                    format!("{name:<12}"),
                    Style::new()
                        .fg(if index == 0 { theme::ACCENT } else { theme::TEXT })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(shorten(description, 48), theme::muted()),
            ])
        })
        .collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border_focus())
        .style(Style::new().bg(theme::SURFACE))
        .title(Line::from(Span::styled(" commands · Tab completes ", theme::muted())));

    frame.render_widget(Paragraph::new(lines).block(block), popup);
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
    let mut wordmark = vec![Span::raw("  ")];
    wordmark.extend(gradient_spans("◆ true-code", true));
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
        let style = if active { theme::pill(theme::ACCENT) } else { theme::muted() };
        tab_spans.push(Span::styled(format!(" {} {} ", index + 1, name), style));
        tab_spans.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(tab_spans)), tabs);

    // Content.
    let lines = about_tab_lines(state.tab);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border_focus())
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
        Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
    ))
}

/// A `label  value` row for the glance table.
fn glance(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("  {label:<12}"), theme::muted()),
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
    lines.push(glance("Project state", ".truecode/ — rules, skills, hooks, sessions, undo copies"));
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
                Style::new().fg(theme::TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{:<22} ", krate.license), Style::new().fg(theme::MINT)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_gauge_is_all_empty_segments() {
        assert_eq!(gauge(0.0), "░".repeat(GAUGE_WIDTH));
    }

    #[test]
    fn a_full_gauge_is_all_filled_segments() {
        assert_eq!(gauge(1.0), "▓".repeat(GAUGE_WIDTH));
    }

    #[test]
    fn gauge_values_outside_the_range_are_clamped() {
        assert_eq!(gauge(5.0), "▓".repeat(GAUGE_WIDTH));
        assert_eq!(gauge(-1.0), "░".repeat(GAUGE_WIDTH));
    }

    #[test]
    fn the_gauge_warns_once_the_context_is_mostly_full() {
        assert_eq!(gauge_colour(0.69), theme::MINT);
        assert_eq!(gauge_colour(0.70), theme::WARN);
    }

    #[test]
    fn token_counts_stay_readable_at_every_magnitude() {
        assert_eq!(format_tokens(0), "0");
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(12_400), "12.4k");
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
            .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect::<String>())
            .find(|line| line.contains("Abitur"))
            .expect("the developer bio is present");
        assert!(!first_prose.trim_start().starts_with(['-', '*', '•']));
    }

    #[test]
    fn the_licenses_tab_contains_the_mit_text_and_every_crate() {
        let text: String = license_lines()
            .iter()
            .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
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
}
