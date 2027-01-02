//! Terminal lifecycle and the event loop.
//!
//! # Two rules this module exists to enforce
//!
//! 1. **The event loop never blocks.** The agent runs in a separate task and
//!    reaches the UI through a channel. A slow provider or a long-running tool
//!    must never freeze the keyboard — that is what makes `Esc` trustworthy.
//! 2. **The terminal is always restored.** Raw mode and the alternate screen are
//!    global terminal state; leaking them on a panic leaves the user with a broken
//!    shell and no idea why. The panic hook below is installed before raw mode is
//!    entered, on purpose.

pub mod app;
pub mod chats;
pub mod components;
pub mod labs;
#[cfg(test)]
mod labs_tests;
pub mod models;
pub mod setup;
pub mod theme;
mod ui;

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::{Stdout, stdout};
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures::StreamExt;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tc_agent::{Agent, AgentEvent, ApprovalRequest, Approver, Decision, PermissionMode};
use tc_config::Config;
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::app::{App, Status, Submission};

/// One question from the agent, and the channel its answer goes back on.
type ApprovalMessage = (ApprovalRequest, oneshot::Sender<Decision>);

/// Routes approval requests to the TUI and waits for the user.
///
/// The agent knows nothing about the terminal (ADR 0002): it awaits a `Decision`,
/// and whether that comes from a modal, a policy or a test is not its concern.
#[derive(Debug)]
pub struct TuiApprover {
    requests: mpsc::Sender<ApprovalMessage>,
}

#[async_trait::async_trait]
impl Approver for TuiApprover {
    async fn approve(&self, request: &ApprovalRequest) -> Decision {
        let (tx, rx) = oneshot::channel();

        if self.requests.send((request.clone(), tx)).await.is_err() {
            // The UI is gone. Refusing is the only safe reading of silence.
            return Decision::Deny;
        }
        rx.await.unwrap_or(Decision::Deny)
    }
}

/// Frame budget. Rendering per token would flicker and burn CPU for no gain.
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

/// Lines moved by one page-scroll key press.
const PAGE_SCROLL: u16 = 10;

/// Starter content for `/init`: every rule is commented out on purpose.
const STARTER_RULES: &str = "# Project rules for true-code. Uncomment and edit what you need.\n# See docs/RULES.md for every check.\n\n[forbid]\n# paths = [\"secrets/**\", \".env\"]\n# commands = [\"rm -rf\\ *\", \"git\\ push\\ --force\\ *\"]\n\n[require]\n# tests = true      # run verification after a change\n";

/// Creates the approver the TUI answers, together with its request channel.
///
/// Returned as a pair because the agent is constructed before the event loop
/// starts, so both ends have to exist by then.
#[must_use]
pub fn approver() -> (Arc<TuiApprover>, mpsc::Receiver<ApprovalMessage>) {
    let (tx, rx) = mpsc::channel(8);
    (Arc::new(TuiApprover { requests: tx }), rx)
}

/// Runs the interactive TUI until the user quits.
#[allow(clippy::too_many_lines)]
pub async fn run(
    agent: Agent,
    config: &Config,
    mode: PermissionMode,
    mut approvals: mpsc::Receiver<ApprovalMessage>,
    commands: Vec<tc_agent::UserCommand>,
    cwd: &std::path::Path,
) -> anyhow::Result<()> {
    let mut app = App::new(
        agent.model_id().to_owned(),
        agent.context_window(),
        agent.price(),
        config.budget,
        mode,
        agent.rule_count(),
    );
    app.commands = commands;
    app.cwd = cwd.to_path_buf();
    app.theme_config = config.theme.clone();
    app.boot_config = config.boot.clone();
    app.effort = config.effort;
    app.ui = config.ui.clone();
    app.limits = config.limits;
    app.models = config.models.clone();
    app.context = config.context.clone();
    app.lsp = config.lsp.clone();
    app.security = config.security.clone();
    app.repair = config.repair.clone();
    app.provider = config.provider.clone();
    app.labs_enabled = config.labs.enabled.clone();
    app.accessible_mode = app.lab_enabled("accessible-mode");
    let _ = theme::apply(&app.theme_config, &app.cwd);
    app.live_settings = Some(agent.live_settings_handle());
    if let Some(pending) = app.pending_live_settings.take() {
        agent.queue_live_settings(pending);
    }

    // Keep the model picker current for OpenRouter. The built-in catalogue works
    // offline; this only refreshes the cached live list in the background.
    if config.provider == "openrouter" {
        let key = config.api_key().unwrap_or_default();
        tokio::spawn(async move {
            if let Err(err) = crate::models::refresh_openrouter(&key).await {
                tracing::debug!(error = %err, "OpenRouter model list not refreshed");
            }
        });
    }

    let agent = Arc::new(Mutex::new(agent));
    let mut terminal = TerminalGuard::enter()?;

    if config.boot.enabled && config.boot.animation_label() != "none" {
        run_boot(&mut terminal, config).await;
    }

    let (tx, mut rx) = mpsc::channel::<AgentEvent>(256);
    let mut run: Option<tokio::task::JoinHandle<()>> = None;
    // The reply channel for the change currently on screen, plus requests that
    // arrived while one was still being reviewed.
    let mut answer: Option<oneshot::Sender<Decision>> = None;
    let mut approval_queue: VecDeque<ApprovalMessage> = VecDeque::new();

    let mut keys = EventStream::new();
    let mut frames = tokio::time::interval(FRAME_INTERVAL);
    let mut dirty = true;

    loop {
        if dirty {
            terminal.inner.draw(|frame| ui::draw(frame, &app))?;
            dirty = false;
        }

        tokio::select! {
            _ = frames.tick() => {
                app.tick_frame();
                if app.status == Status::Working || app.effort == tc_config::Effort::Ultra {
                    dirty = true;
                }
            }

            Some(event) = rx.recv() => {
                let ends_run = matches!(
                    event,
                    AgentEvent::Finished { .. } | AgentEvent::Failed { .. }
                );
                if let AgentEvent::TurnCompleted { usage, cost } = &event {
                    let tokens = usage.total_input().saturating_add(usage.output_tokens);
                    if let Err(err) = tc_config::spend::record(&app.model, tokens, cost.usd) {
                        tracing::debug!(error = %err, "spend ledger not updated");
                    }
                }
                app.apply(event);
                if ends_run {
                    run = None;
                }
                dirty = true;
            }

            Some((request, reply)) = approvals.recv() => {
                if answer.is_some() || app.pending.is_some() {
                    app.queue_approval(request.clone());
                    approval_queue.push_back((request, reply));
                } else {
                    app.ask(request);
                    answer = Some(reply);
                }
                dirty = true;
            }

            Some(Ok(event)) = keys.next() => {
                match event {
                    // While a change is on screen it owns the keyboard. Typing a
                    // prompt into a confirmation is how people approve things
                    // they never read.
                    Event::Key(key)
                        if key.kind == KeyEventKind::Press && app.model_picker.is_some() =>
                    {
                        handle_model_picker_key(key, &mut app, config, &agent, &tx);
                    }
                    Event::Key(key) if key.kind == KeyEventKind::Press && app.chats.is_some() => {
                        handle_chat_picker_key(key, &mut app, config, &agent, &tx);
                    }
                    Event::Key(key) if key.kind == KeyEventKind::Press && app.settings.is_some() => {
                        handle_settings_key(key, &mut app, &agent);
                    }
                    Event::Key(key) if key.kind == KeyEventKind::Press && app.about.is_some() => {
                        handle_about_key(key, &mut app);
                    }
                    Event::Key(key)
                        if key.kind == KeyEventKind::Press && app.question.is_some() =>
                    {
                        answer_question(key, &mut app, &agent, &tx);
                    }
                    Event::Key(key) if key.kind == KeyEventKind::Press && answer.is_some() => {
                        if let Some(decision) = decide(key, &mut app) {
                            if let Some(reply) = answer.take() {
                                let _ = reply.send(decision);
                            }
                            app.clear_pending();
                            if let Some((request, reply)) = approval_queue.pop_front() {
                                app.pop_queued_approval();
                                app.ask(request);
                                answer = Some(reply);
                            }
                        }
                    }
                    Event::Key(key)
                        if key.kind == KeyEventKind::Press && labs_modal_open(&app) =>
                    {
                        handle_labs_modal_key(key, &mut app, &mut run, &agent, &tx, config);
                    }
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        handle_key(key, &mut app, &mut run, &agent, &tx, config);
                    }
                    Event::Paste(text) => {
                        for ch in text.chars().filter(|ch| !ch.is_control()) {
                            app.insert_char(ch);
                        }
                    }
                    // The suggestion popup takes hover, click and wheel first;
                    // otherwise the wheel scrolls whatever is in front of the user.
                    Event::Mouse(mouse) => {
                        const WHEEL: u16 = 3;
                        let completion_active = answer.is_none()
                            && app.pending.is_none()
                            && app.question.is_none()
                            && app.settings.is_none()
                            && app.about.is_none()
                            && app.model_picker.is_none()
                            && app.chats.is_none()
                            && !labs_modal_open(&app)
                            && app.completion_navigation_active();
                        if completion_active {
                            let size = terminal.inner.size()?;
                            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
                            let [_, input_area] = ratatui::layout::Layout::vertical([
                                ratatui::layout::Constraint::Min(6),
                                ratatui::layout::Constraint::Length(3),
                            ])
                            .areas(area);
                            let total = app.completions().len();
                            if let Some(popup) = crate::ui::completion_popup_rect(input_area, total) {
                                let window = app.completion_window_start(crate::ui::COMPLETION_ROWS);
                                match mouse.kind {
                                    MouseEventKind::Moved => {
                                        if let Some(row) = crate::ui::completion_row_at(
                                            popup, mouse.column, mouse.row,
                                        ) {
                                            app.completion_set(window + row);
                                            dirty = true;
                                        }
                                        continue;
                                    }
                                    MouseEventKind::Down(MouseButton::Left) => {
                                        if let Some(row) = crate::ui::completion_row_at(
                                            popup, mouse.column, mouse.row,
                                        ) {
                                            app.completion_set(window + row);
                                            app.complete_slash();
                                            dirty = true;
                                            continue;
                                        }
                                    }
                                    MouseEventKind::ScrollUp
                                        if crate::ui::completion_popup_contains(
                                            popup, mouse.column, mouse.row,
                                        ) =>
                                    {
                                        app.completion_move(-1);
                                        dirty = true;
                                        continue;
                                    }
                                    MouseEventKind::ScrollDown
                                        if crate::ui::completion_popup_contains(
                                            popup, mouse.column, mouse.row,
                                        ) =>
                                    {
                                        app.completion_move(1);
                                        dirty = true;
                                        continue;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        match mouse.kind {
                            MouseEventKind::ScrollUp => {
                                if answer.is_some() {
                                    app.scroll_pending_up(WHEEL);
                                } else if app.about.is_some() {
                                    app.about_scroll_up(WHEEL);
                                } else if app.settings.is_none()
                                    && app.question.is_none()
                                    && app.chats.is_none()
                                    && app.model_picker.is_none()
                                {
                                    app.scroll_up(WHEEL);
                                }
                            }
                            MouseEventKind::ScrollDown => {
                                if answer.is_some() {
                                    app.scroll_pending_down(WHEEL);
                                } else if app.about.is_some() {
                                    app.about_scroll_down(WHEEL);
                                } else if app.settings.is_none()
                                    && app.question.is_none()
                                    && app.chats.is_none()
                                    && app.model_picker.is_none()
                                {
                                    app.scroll_down(WHEEL);
                                }
                            }
                            _ => continue,
                        }
                    }
                    Event::Resize(_, _) => {}
                    _ => continue,
                }
                dirty = true;
            }
        }

        if app.should_quit {
            break;
        }
    }

    if let Some(handle) = run {
        handle.abort();
    }
    Ok(())
}

/// Plays the boot intro until it finishes, or until a key skips it.
async fn run_boot(terminal: &mut TerminalGuard, config: &Config) {
    let duration = Duration::from_millis(config.boot.duration_ms.clamp(200, 10_000));
    let animation = config.boot.animation_label().to_owned();
    let started = tokio::time::Instant::now();
    let mut keys = EventStream::new();
    let mut ticks = tokio::time::interval(Duration::from_millis(16));

    loop {
        let progress = (started.elapsed().as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0);
        if terminal.inner.draw(|frame| crate::ui::draw_boot(frame, progress, &animation)).is_err() {
            break;
        }
        if progress >= 1.0 {
            break;
        }
        tokio::select! {
            _ = ticks.tick() => {}
            Some(Ok(_)) = keys.next() => {
                if config.boot.skip_on_key {
                    break;
                }
            }
        }
    }
}

/// Whether a Labs modal currently owns the keyboard.
fn labs_modal_open(app: &App) -> bool {
    app.palette.is_some()
        || app.diff_review.is_some()
        || app.timeline.is_some()
        || app.error_drawer.is_some()
        || app.worktrees.is_some()
        || app.budget_editor.is_some()
}

/// Runs `git` in `cwd` without a shell and returns stdout on success.
fn git_output(cwd: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .map_err(|err| format!("cannot run git: {err}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if detail.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            format!("git {} failed: {detail}", args.join(" "))
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Loads the uncommitted diff for the split-diff review.
fn load_git_diff(cwd: &std::path::Path) -> Result<Vec<crate::labs::DiffFile>, String> {
    let text = git_output(cwd, &["diff", "HEAD", "--no-color", "--no-ext-diff"])?;
    if text.trim().is_empty() {
        let staged = git_output(cwd, &["diff", "--cached", "--no-color", "--no-ext-diff"])?;
        if staged.trim().is_empty() {
            return Ok(Vec::new());
        }
        return Ok(crate::labs::parse_unified_diff(&staged));
    }
    Ok(crate::labs::parse_unified_diff(&text))
}

/// Loads worktrees with branch, dirty state and last activity from git.
fn load_worktrees(cwd: &std::path::Path) -> Result<Vec<crate::labs::WorktreeEntry>, String> {
    let porcelain = git_output(cwd, &["worktree", "list", "--porcelain"])?;
    let mut paths = Vec::new();
    for line in porcelain.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            paths.push(path.trim().to_owned());
        }
    }
    let mut dirty = Vec::new();
    for path in &paths {
        let is_dirty = std::process::Command::new("git")
            .arg("-C")
            .arg(path)
            .args(["status", "--porcelain"])
            .output()
            .is_ok_and(|output| output.status.success() && !output.stdout.is_empty());
        dirty.push((path.clone(), is_dirty));
    }
    let mut entries = crate::labs::parse_worktrees(&porcelain, &dirty);
    for entry in &mut entries {
        if let Ok(activity) =
            git_output(std::path::Path::new(&entry.path), &["log", "-1", "--format=%cr"])
        {
            activity.trim().clone_into(&mut entry.last_activity);
        }
        if entry.cost == "—" {
            "session cost shared".clone_into(&mut entry.cost);
        }
    }
    Ok(entries)
}

/// Opens the worktree switcher after loading git state.
fn open_worktree_switcher(app: &mut App) {
    match load_worktrees(&app.cwd) {
        Ok(entries) => {
            if !app.open_worktree_switcher(entries) {
                app.note("Worktree switcher is unavailable.".to_owned());
            }
        }
        Err(err) => app.note(err),
    }
}

/// Handles keys for palette, split-diff, timeline, error drawer, worktrees and
/// the budget editor.
#[allow(clippy::too_many_lines)]
fn handle_labs_modal_key(
    key: KeyEvent,
    app: &mut App,
    run: &mut Option<tokio::task::JoinHandle<()>>,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
    config: &Config,
) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && matches!(key.code, KeyCode::Char('c' | 'd')) {
        app.should_quit = true;
        return;
    }
    if app.palette.is_some() {
        match key.code {
            KeyCode::Esc => app.close_palette(),
            KeyCode::Up => app.palette_move(-1),
            KeyCode::Down => app.palette_move(1),
            KeyCode::Backspace => app.palette_backspace(),
            KeyCode::Char(ch) if !ctrl && !ch.is_control() => app.palette_insert(ch),
            KeyCode::Enter => {
                if let Some(action) = app.take_palette_action() {
                    match action {
                        crate::app::PaletteAction::Command(command) => {
                            app.input = command;
                            app.cursor = app.input.len();
                            handle_key(
                                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                                app,
                                run,
                                agent,
                                tx,
                                config,
                            );
                        }
                        crate::app::PaletteAction::Focus => {
                            let _ = app.toggle_focus();
                        }
                        crate::app::PaletteAction::Accessible => {
                            let _ = app.toggle_accessible();
                        }
                        crate::app::PaletteAction::Timeline => {
                            let _ = app.open_timeline();
                        }
                        crate::app::PaletteAction::ErrorDrawer => {
                            let _ = app.open_error_drawer();
                        }
                        crate::app::PaletteAction::Worktrees => open_worktree_switcher(app),
                        crate::app::PaletteAction::Budget => {
                            let _ = app.open_budget_editor();
                        }
                        crate::app::PaletteAction::DiffReview => match load_git_diff(&app.cwd) {
                            Ok(files) if files.is_empty() => {
                                app.note("No uncommitted diff to review.".to_owned());
                            }
                            Ok(files) => {
                                if !app.open_diff_review(files) {
                                    app.note("Split diff review is unavailable.".to_owned());
                                }
                            }
                            Err(err) => app.note(err),
                        },
                    }
                }
            }
            _ => {}
        }
        return;
    }
    if app.diff_review.is_some() {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => app.close_diff_review(),
            KeyCode::Up | KeyCode::Left => app.diff_review_move(-1),
            KeyCode::Down | KeyCode::Right => app.diff_review_move(1),
            KeyCode::Char(' ') => {
                app.diff_review_toggle();
            }
            KeyCode::Enter => match app.diff_review_apply() {
                Ok(message) => app.notice = Some(message),
                Err(err) => app.notice = Some(format!("Diff review: {err}")),
            },
            _ => {}
        }
        return;
    }
    if app.timeline.is_some() {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => app.close_timeline(),
            KeyCode::Up | KeyCode::Char('k') => app.timeline_move(-1),
            KeyCode::Down | KeyCode::Char('j') => app.timeline_move(1),
            _ => {}
        }
        return;
    }
    if app.error_drawer.is_some() {
        if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
            app.close_error_drawer();
        }
        return;
    }
    if app.worktrees.is_some() {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => app.close_worktree_switcher(),
            KeyCode::Up | KeyCode::Char('k') => app.worktree_move(-1),
            KeyCode::Down | KeyCode::Char('j') => app.worktree_move(1),
            KeyCode::Enter => {
                if let Some(entry) = app.selected_worktree().cloned() {
                    app.close_worktree_switcher();
                    app.cwd = std::path::PathBuf::from(&entry.path);
                    let _ = theme::apply(&app.theme_config, &app.cwd);
                    let path = std::path::PathBuf::from(&entry.path);
                    let agent = agent.clone();
                    tokio::spawn(async move {
                        agent.lock().await.set_workspace_root(path);
                    });
                    app.note(format!(
                        "Switched working context to {} (branch {}).",
                        entry.path, entry.branch
                    ));
                }
            }
            _ => {}
        }
        return;
    }
    if app.budget_editor.is_some() {
        match key.code {
            KeyCode::Esc => app.close_budget_editor(),
            KeyCode::Backspace => app.budget_editor_backspace(),
            KeyCode::Char(ch) if ch.is_ascii_digit() || ch == '.' => app.budget_editor_insert(ch),
            KeyCode::Enter => match app.budget_editor_commit() {
                Ok(limit) => {
                    let budget = app.budget;
                    let saved = Config { budget, ..Config::default() }.save_budget();
                    let agent = agent.clone();
                    tokio::spawn(async move {
                        agent.lock().await.set_budget(budget);
                    });
                    let suffix = match saved {
                        Ok(_) => "saved",
                        Err(_) => "could not be saved",
                    };
                    let hint = if limit == 0.0 {
                        "0 means unlimited."
                    } else {
                        "Projection is an estimate and limits never change automatically."
                    };
                    app.note(format!("Session budget set to ${limit:.2} ({suffix}). {hint}"));
                }
                Err(err) => app.note(format!("Budget editor: {err}")),
            },
            _ => {}
        }
    }
}

/// Interprets a key press while the settings screen is open.
///
/// The preview is applied on every key; committed changes are written to the
/// user config, never to the repository, so switching a colour never dirties a
/// working tree.
#[allow(clippy::too_many_lines)]
fn handle_settings_key(key: KeyEvent, app: &mut App, agent: &Arc<Mutex<Agent>>) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && matches!(key.code, KeyCode::Char('c' | 'd')) {
        app.should_quit = true;
        return;
    }

    let editing = app.settings.as_ref().is_some_and(|state| state.editing.is_some());

    if editing {
        match key.code {
            KeyCode::Esc => {
                app.settings_back();
            }
            KeyCode::Enter => {
                app.settings_activate();
            }
            KeyCode::Backspace => app.settings_backspace(),
            KeyCode::Char(ch)
                if ch.is_ascii_alphanumeric()
                    || matches!(ch, '#' | '.' | '-' | '_' | '/' | ':' | '@') =>
            {
                app.settings_edit_char(ch);
            }
            _ => {}
        }
    } else {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                app.close_settings();
            }
            KeyCode::Left | KeyCode::Char('h') => app.settings_prev_tab(),
            KeyCode::Right | KeyCode::Char('l') => app.settings_next_tab(),
            KeyCode::Up | KeyCode::Char('k') => {
                app.settings_move(-1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                app.settings_move(1);
            }
            KeyCode::Char(ch @ '1'..='9') => {
                if let Some(digit) = ch.to_digit(10) {
                    app.settings_tab(digit as usize - 1);
                }
            }
            KeyCode::Char('0') => app.settings_tab(9),
            KeyCode::Enter | KeyCode::Char(' ') => {
                app.settings_activate();
            }
            KeyCode::Char('r' | 'R') => {
                app.settings_reset_overrides();
            }
            _ => {}
        }
    }

    let preview = app.settings_preview();
    let _ = theme::apply(&preview, &app.cwd);
    if let Some(persist) = app.take_settings_persist() {
        let live = (
            persist.models.clone(),
            persist.context.clone(),
            persist.lsp.clone(),
            persist.security.clone(),
            persist.repair.clone(),
        );
        let saved = Config {
            theme: persist.theme,
            boot: persist.boot,
            ui: persist.ui,
            budget: persist.budget,
            limits: persist.limits,
            models: persist.models,
            context: persist.context,
            lsp: persist.lsp,
            security: persist.security,
            repair: persist.repair,
            ..Config::default()
        };
        let result = saved
            .save_theme()
            .and(saved.save_boot())
            .and(saved.save_ui())
            .and(saved.save_budget())
            .and(saved.save_limits())
            .and(saved.save_models())
            .and(saved.save_context())
            .and(saved.save_lsp())
            .and(saved.save_security())
            .and(saved.save_repair());
        if let Err(err) = result {
            app.note(format!("Settings applied, but could not be saved: {err}"));
        }
        if app.status == Status::BudgetExhausted && limit_block(app).is_none() {
            app.status = Status::Idle;
        }
        let settings = tc_agent::LiveSettings {
            models: live.0,
            context: live.1,
            lsp: live.2,
            security: live.3,
            repair: live.4,
        };
        if let Some(handle) = app.live_settings.as_ref() {
            if let Ok(mut slot) = handle.lock() {
                *slot = Some(settings);
            }
        } else {
            app.pending_live_settings = Some(settings);
        }
        let agent = agent.clone();
        let budget = app.budget;
        tokio::spawn(async move {
            let mut guard = agent.lock().await;
            guard.set_budget(budget);
            guard.apply_pending_live_settings();
        });
    }
}

/// Keys while the `/model` picker is open.
fn handle_model_picker_key(
    key: KeyEvent,
    app: &mut App,
    config: &Config,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && matches!(key.code, KeyCode::Char('c' | 'd')) {
        app.should_quit = true;
        return;
    }
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => app.close_model_picker(),
        KeyCode::Up | KeyCode::Char('k') => app.model_picker_move(-1),
        KeyCode::Down | KeyCode::Char('j') => app.model_picker_move(1),
        KeyCode::PageUp => app.model_picker_move(-5),
        KeyCode::PageDown => app.model_picker_move(5),
        KeyCode::Enter => {
            let chosen = app.selected_model().map(|choice| choice.id.clone());
            app.close_model_picker();
            if let Some(id) = chosen {
                switch_model(Some(&id), app, config, agent, tx);
            }
        }
        _ => {}
    }
}

/// Keys while the `/chats` picker is open.
fn handle_chat_picker_key(
    key: KeyEvent,
    app: &mut App,
    config: &Config,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && matches!(key.code, KeyCode::Char('c' | 'd')) {
        app.should_quit = true;
        return;
    }
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => app.close_chat_picker(),
        KeyCode::Up | KeyCode::Char('k') => app.chat_picker_move(-1),
        KeyCode::Down | KeyCode::Char('j') => app.chat_picker_move(1),
        KeyCode::PageUp => app.chat_picker_move(-5),
        KeyCode::PageDown => app.chat_picker_move(5),
        KeyCode::Enter => {
            let chosen = app.selected_chat().map(|chat| chat.id.clone());
            app.close_chat_picker();
            if let Some(id) = chosen {
                load_chat(&id, app, config, agent, tx);
            }
        }
        _ => {}
    }
}

/// Interprets a key press while the About screen is open.
///
/// The About screen is a modal view: every key belongs to it until it is closed,
/// so typing a prompt while reading the licences can never happen by accident.
fn handle_about_key(key: KeyEvent, app: &mut App) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && matches!(key.code, KeyCode::Char('c' | 'd')) {
        app.should_quit = true;
        return;
    }

    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => app.close_about(),
        KeyCode::Left | KeyCode::Char('h') => app.about_prev(),
        KeyCode::Right | KeyCode::Char('l') => app.about_next(),
        KeyCode::Char(ch @ '1'..='4') => {
            if let Some(digit) = ch.to_digit(10) {
                app.about_tab(digit as usize - 1);
            }
        }
        KeyCode::Up | KeyCode::Char('k') => app.about_scroll_up(1),
        KeyCode::Down | KeyCode::Char('j') => app.about_scroll_down(1),
        KeyCode::PageUp => app.about_scroll_up(PAGE_SCROLL),
        KeyCode::PageDown => app.about_scroll_down(PAGE_SCROLL),
        _ => {}
    }
}

/// Interprets a key press while a comprehension question is up.
///
/// Answering is one keystroke, and skipping is one keystroke. A check that is
/// laborious to dismiss is a check people disable.
fn answer_question(
    key: KeyEvent,
    app: &mut App,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
) {
    let Some(question) = app.question.clone() else {
        return;
    };

    match key.code {
        KeyCode::Esc => {
            // Skipping records nothing. A skipped question is not a wrong answer,
            // and counting it as one would make the profile lie.
            app.clear_question();
        }
        KeyCode::Char(ch) if ch.is_ascii_digit() => {
            let chosen = ch.to_digit(10).unwrap_or(0) as usize;
            if chosen == 0 || chosen > question.options.len() {
                return;
            }
            app.clear_question();

            let agent = agent.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let feedback = agent.lock().await.answer(&question, chosen - 1);
                // Into the transcript, not a dialog: an explanation that scrolls
                // away is learning effort thrown out.
                let _ = tx.send(AgentEvent::Notice { text: feedback }).await;
            });
        }
        _ => {}
    }
}

/// Interprets a key press while a change is awaiting confirmation.
///
/// Returns the decision, or `None` for keys that only scroll the diff.
///
/// There is deliberately no "approve on Enter": Enter is the send key everywhere
/// else in this UI, and muscle memory must not be able to apply a change.
fn decide(key: KeyEvent, app: &mut App) -> Option<Decision> {
    let split = app.lab_enabled("split-diff") && app.pending.is_some();
    match key.code {
        KeyCode::Char('y' | 'Y') => {
            if split && !app.pending_all_accepted() {
                app.notice = Some(
                    "Some hunks are rejected. Nothing was applied. Use /diff-review to apply only the accepted hunks."
                        .to_owned(),
                );
                return Some(Decision::Deny);
            }
            Some(Decision::Approve)
        }
        KeyCode::Char('a' | 'A') => Some(Decision::ApproveToolForSession),
        KeyCode::Char('n' | 'N') => Some(Decision::Deny),
        KeyCode::Esc => Some(Decision::Abort),
        KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.should_quit = true;
            Some(Decision::Abort)
        }
        KeyCode::Left if split => {
            app.pending_move_hunk(-1);
            None
        }
        KeyCode::Right if split => {
            app.pending_move_hunk(1);
            None
        }
        KeyCode::Char(' ') if split => {
            let selected = app.pending.as_ref().map_or(0, |pending| pending.selected_hunk);
            app.pending_toggle_hunk(selected);
            None
        }
        KeyCode::Up => {
            app.scroll_pending_up(1);
            None
        }
        KeyCode::Down => {
            app.scroll_pending_down(1);
            None
        }
        KeyCode::PageUp => {
            app.scroll_pending_up(PAGE_SCROLL);
            None
        }
        KeyCode::PageDown => {
            app.scroll_pending_down(PAGE_SCROLL);
            None
        }
        // Every other key is ignored rather than guessed at.
        _ => None,
    }
}

/// Applies one key press.
#[allow(clippy::too_many_lines, clippy::if_not_else)]
fn handle_key(
    key: KeyEvent,
    app: &mut App,
    run: &mut Option<tokio::task::JoinHandle<()>>,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
    config: &Config,
) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);

    // Enter accepts the highlighted suggestion until the input already equals it;
    // an exact command still submits, so `/help` + Enter keeps working.
    if key.code == KeyCode::Enter
        && app.completion_navigation_active()
        && app.selected_completion().is_some_and(|(name, _)| name != app.input.trim())
    {
        app.complete_slash();
        return;
    }

    match key.code {
        KeyCode::Char('c' | 'd') if ctrl => app.should_quit = true,

        KeyCode::Char('p') if ctrl && app.lab_enabled("workflow-palette") => {
            let _ = app.open_palette();
        }
        KeyCode::F(5) if app.lab_enabled("cost-heatbar") => {
            let _ = app.open_budget_editor();
        }
        KeyCode::F(6) if app.lab_enabled("focus-mode") => {
            let _ = app.toggle_focus();
        }
        KeyCode::F(7) if app.lab_enabled("proof-timeline") => {
            let _ = app.open_timeline();
        }
        KeyCode::F(8) if app.lab_enabled("accessible-mode") => {
            let _ = app.toggle_accessible();
        }
        KeyCode::F(9) if app.lab_enabled("error-drawer") => {
            let _ = app.open_error_drawer();
        }
        KeyCode::F(10) if app.lab_enabled("worktree-switcher") => {
            open_worktree_switcher(app);
        }
        KeyCode::Up if ctrl && app.lab_enabled("transcript-minimap") => {
            let _ = app.minimap_jump(-1);
        }
        KeyCode::Down if ctrl && app.lab_enabled("transcript-minimap") => {
            let _ = app.minimap_jump(1);
        }

        // Dropping the task drops the HTTP stream, which aborts the request.
        // One cancellation mechanism, no half-cancelled state to reason about.
        KeyCode::Esc => {
            // Esc closes the suggestion popup first while idle; a running turn
            // still aborts with the same key.
            if app.status == Status::Working || !app.dismiss_completions() {
                if let Some(handle) = run.take() {
                    handle.abort();
                }
                app.abort();
            }
        }

        KeyCode::Enter => match app.submit() {
            Some(Submission::Prompt(prompt)) => {
                if let Some(reason) = limit_block(app) {
                    app.status = Status::BudgetExhausted;
                    app.note(reason);
                } else {
                    *run = Some(spawn_run(agent.clone(), prompt, tx.clone()));
                    app.status = Status::Working;
                }
            }
            // Undo touches only the filesystem, but the agent is behind a lock,
            // so it runs as a task like any other and reports over the same channel.
            Some(Submission::Undo) => {
                tokio::spawn(undo(agent.clone(), tx.clone()));
            }
            Some(Submission::Handoff) => {
                tokio::spawn(handoff(agent.clone(), tx.clone()));
            }
            Some(Submission::Help) => app.note(app.help()),
            Some(Submission::Model(request)) => match request {
                Some(id) => switch_model(Some(&id), app, config, agent, tx),
                None => open_model_picker(app),
            },
            Some(Submission::Compact) => {
                app.status = Status::Working;
                tokio::spawn(compact(agent.clone(), tx.clone()));
            }
            Some(Submission::About) => app.open_about(),
            Some(Submission::Settings) => app.open_settings(),
            Some(Submission::Theme(request)) => switch_theme(request.as_deref(), app, config),
            Some(Submission::New) => {
                app.clear_transcript();
                app.note("Started a new conversation.");
                let agent = agent.clone();
                tokio::spawn(async move {
                    agent.lock().await.reset_conversation();
                });
            }
            Some(Submission::Clear) => app.clear_transcript(),
            Some(Submission::Status) => app.note(status_text(app)),
            Some(Submission::Effort(request)) => {
                set_effort(request.as_deref(), app, agent);
            }
            Some(Submission::Export) => app.note(export_transcript(app)),
            Some(Submission::Init) => app.note(write_starter_rules(&app.cwd)),
            Some(Submission::Sessions) => app.note(list_sessions(&app.cwd)),
            Some(Submission::Spent(request)) => app.note(spent_text(app, request.as_deref())),
            Some(Submission::Limit(request)) => {
                handle_limit(request.as_deref(), app, config, agent);
            }
            Some(Submission::Chats(request)) => match request {
                Some(id) => load_chat(&id, app, config, agent, tx),
                None => open_chat_picker(app),
            },
            Some(Submission::Logs) => app.note(recent_errors()),
            Some(Submission::Agents) => app.note(tc_agent::subagents::describe(&app.cwd)),
            Some(Submission::Threads) => {
                let agent = agent.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let text = agent.lock().await.thread_tree();
                    let _ = tx.send(AgentEvent::Notice { text }).await;
                });
            }
            Some(Submission::Labs) => {
                let report = app.labs_report();
                app.note(report);
            }
            Some(Submission::Deploy(provider)) => {
                let plan = tc_tools::deploy::detect(&app.cwd);
                let mut text = String::new();
                if let Some(provider) = provider.as_deref().filter(|value| !value.is_empty()) {
                    if plan.providers.iter().any(|entry| entry.provider == provider) {
                        let _ = writeln!(text, "Selected provider: {provider}\n");
                    } else {
                        let names: Vec<&str> =
                            plan.providers.iter().map(|entry| entry.provider.as_str()).collect();
                        let _ = writeln!(
                            text,
                            "Provider `{provider}` was not detected — detected: {}\n",
                            if names.is_empty() { "none".to_owned() } else { names.join(", ") }
                        );
                    }
                }
                text.push_str(&tc_tools::deploy::render_plan(&plan));
                app.note(text);
            }
            Some(Submission::Hooks) => app.note(hooks_text(&app.cwd)),
            Some(Submission::Mcp) => app.note(mcp_text(&app.cwd)),
            Some(Submission::Skills) => app.note(skills_text(&app.cwd)),
            Some(Submission::Plugins) => app.note(tc_agent::plugins::describe(&app.cwd)),
            Some(Submission::DiffReview) => match load_git_diff(&app.cwd) {
                Ok(files) if files.is_empty() => {
                    app.note("No uncommitted diff to review.".to_owned());
                }
                Ok(files) => {
                    if !app.open_diff_review(files) {
                        app.note("Split diff review is unavailable.".to_owned());
                    }
                }
                Err(err) => app.note(err),
            },
            Some(Submission::Focus) => {
                let _ = app.toggle_focus();
            }
            Some(Submission::Accessible) => {
                let _ = app.toggle_accessible();
            }
            Some(Submission::Timeline) => {
                let _ = app.open_timeline();
            }
            Some(Submission::ErrorDrawer) => {
                let _ = app.open_error_drawer();
            }
            Some(Submission::Worktrees) => {
                open_worktree_switcher(app);
            }
            Some(Submission::BudgetEditor) => {
                let _ = app.open_budget_editor();
            }
            Some(Submission::Git(request)) => {
                let action = request
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("status");
                let read_only = [
                    "status",
                    "diff",
                    "log",
                    "show",
                    "branch_list",
                    "remote_list",
                    "stash_list",
                    "worktree_list",
                ];
                if !read_only.contains(&action) {
                    app.note(format!(
                        "`/git {action}` is not a read-only action. Use `/git status`, `diff`, `log`, \
                         `show`, `branch_list`, `remote_list`, `stash_list` or `worktree_list`, or ask \
                         the agent to run the mutating git action so it is confirmed first."
                    ));
                } else {
                    let cwd = app.cwd.clone();
                    let tx = tx.clone();
                    let action = action.to_owned();
                    tokio::spawn(async move {
                        use tc_tools::Tool as _;
                        let tool = tc_tools::Git;
                        let ctx = tc_tools::ToolContext::new(&cwd);
                        let text =
                            match tool.run(serde_json::json!({ "action": action }), &ctx).await {
                                Ok(output) => output,
                                Err(err) => format!("git: {err}"),
                            };
                        let _ = tx.send(AgentEvent::Notice { text }).await;
                    });
                }
            }
            Some(Submission::Lsp) => app.note(tc_tools::lsp::describe_servers(&app.cwd)),
            Some(Submission::Permissions(request)) => {
                app.note(permissions_text(&app.cwd, request.as_deref()));
            }
            Some(Submission::Context) => {
                let agent = agent.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let text = agent.lock().await.context_report();
                    let _ = tx.send(AgentEvent::Notice { text }).await;
                });
            }
            Some(Submission::Memory(request)) => {
                app.note(memory_text(&app.cwd, request.as_deref()));
            }
            Some(Submission::Review(base)) => {
                if let Some(reason) = limit_block(app) {
                    app.status = Status::BudgetExhausted;
                    app.note(reason);
                } else {
                    let agent = agent.clone();
                    let tx = tx.clone();
                    *run = Some(tokio::spawn(async move {
                        let mut guard = agent.lock().await;
                        let _ = guard.review(base.as_deref(), &tx).await;
                    }));
                    app.status = Status::Working;
                }
            }
            Some(Submission::Fix(instruction)) => {
                if app.mode == PermissionMode::ReadOnly {
                    app.note(
                        "`/fix` needs write or full mode so the agent can edit and run checks. \
                         Restart with --permission-mode full."
                            .to_owned(),
                    );
                } else if let Some(reason) = limit_block(app) {
                    app.status = Status::BudgetExhausted;
                    app.note(reason);
                } else {
                    let agent = agent.clone();
                    let tx = tx.clone();
                    *run = Some(tokio::spawn(async move {
                        let mut guard = agent.lock().await;
                        guard.fix(instruction.as_deref(), &tx).await;
                    }));
                    app.status = Status::Working;
                }
            }
            Some(Submission::Report(request)) => {
                write_report(app, request.as_deref(), agent, tx);
            }
            Some(Submission::Quit) => app.should_quit = true,
            None => {}
        },

        // Keys with Ctrl/Shift come first: a plain arrow key or a printable
        // character must never steal their meaning.
        KeyCode::Up if shift => app.scroll_up(1),
        KeyCode::Down if shift => app.scroll_down(1),
        KeyCode::Up if app.completion_navigation_active() => app.completion_move(-1),
        KeyCode::Down if app.completion_navigation_active() => app.completion_move(1),
        KeyCode::Up => app.history_prev(),
        KeyCode::Down => app.history_next(),
        KeyCode::Left if ctrl && shift => app.select_word_left(),
        KeyCode::Right if ctrl && shift => app.select_word_right(),
        KeyCode::Left if shift => app.select_left(),
        KeyCode::Right if shift => app.select_right(),
        KeyCode::Left if ctrl => app.cursor_word_left(),
        KeyCode::Right if ctrl => app.cursor_word_right(),
        KeyCode::Left => app.cursor_left(),
        KeyCode::Right => app.cursor_right(),
        KeyCode::Home => app.cursor_home(),
        KeyCode::End => app.cursor_end(),
        KeyCode::Delete => app.delete_forward(),
        KeyCode::Char('a') if ctrl => app.select_all(),
        KeyCode::Char('e') if ctrl => app.cursor_end(),
        KeyCode::Char('k') if ctrl => app.kill_to_end(),
        KeyCode::Char('u') if ctrl => app.kill_to_start(),
        KeyCode::Char('w') if ctrl => app.delete_word_back(),
        KeyCode::Tab => {
            app.complete_slash();
        }
        KeyCode::Char('t') if ctrl => {
            let level = app.cycle_detail().to_owned();
            app.note(format!("Transcript detail: {level}."));
        }
        KeyCode::Backspace => app.backspace(),
        KeyCode::PageUp if app.completion_navigation_active() => app.completion_move(-5),
        KeyCode::PageDown if app.completion_navigation_active() => app.completion_move(5),
        KeyCode::PageUp => app.scroll_up(PAGE_SCROLL),
        KeyCode::PageDown => app.scroll_down(PAGE_SCROLL),
        KeyCode::Char(ch) if !ctrl => app.insert_char(ch),
        _ => {}
    }
}

/// Renders `/permissions [ACTION RESOURCE]`.
fn hooks_text(cwd: &std::path::Path) -> String {
    match tc_agent::HookSet::load(cwd) {
        Ok(hooks) => {
            if hooks.is_empty() {
                "No hooks configured. Add them with `truecode hooks add <name> --event PreToolUse \
                 --command 'cargo fmt --check'` or in .truecode/hooks.toml."
                    .to_owned()
            } else {
                let mut out = String::from("Configured hooks:\n");
                for hook in hooks.iter() {
                    let scope = hook.matches.as_deref().map_or_else(
                        || "all tools".to_owned(),
                        |pattern| format!("tools matching /{pattern}/"),
                    );
                    let _ =
                        writeln!(out, "  {}  {scope}\n    $ {}", hook.event.label(), hook.command);
                }
                out.trim_end().to_owned()
            }
        }
        Err(err) => format!("Could not load hooks: {err}"),
    }
}

fn mcp_text(cwd: &std::path::Path) -> String {
    match tc_mcp::McpConfig::load(cwd) {
        Ok(mut config) => {
            for (name, server) in tc_agent::plugins::collect_mcp_servers(cwd) {
                config
                    .servers
                    .entry(name)
                    .or_insert_with(|| tc_mcp::ServerConfig::from_settings(&server));
            }
            if config.servers.is_empty() {
                "No MCP servers configured. Use `truecode mcp install <preset>` or add them to \
                 .truecode/mcp.toml, settings.json, .mcp.json or a plugin."
                    .to_owned()
            } else {
                let mut out = String::from("Configured MCP servers:\n");
                for (name, server) in &config.servers {
                    let _ = writeln!(
                        out,
                        "  {:<20} {:<9} {} {}",
                        name,
                        if server.enabled { "enabled" } else { "disabled" },
                        server.command,
                        server.args.join(" ")
                    );
                }
                out.trim_end().to_owned()
            }
        }
        Err(err) => format!("Could not load MCP configuration: {err}"),
    }
}

fn skills_text(cwd: &std::path::Path) -> String {
    let skills = tc_tools::skills::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd));
    if skills.is_empty() {
        return "No skills found. Add .truecode/skills/<name>/SKILL.md, .claude/skills or a plugin."
            .to_owned();
    }
    let mut out = String::from("Available skills:\n");
    for skill in &skills {
        let _ = writeln!(out, "  {:<24} {}", skill.name, skill.description);
    }
    out.trim_end().to_owned()
}

fn permissions_text(cwd: &std::path::Path, request: Option<&str>) -> String {
    let policy = match tc_tools::Policy::load_with_settings(cwd) {
        Ok(policy) => policy,
        Err(err) => return err,
    };
    let Some(request) = request.map(str::trim).filter(|text| !text.is_empty()) else {
        return policy.describe();
    };
    let parts: Vec<&str> = request.split_whitespace().collect();
    if parts.len() != 2 {
        return "Usage: /permissions [ACTION RESOURCE], e.g. /permissions edit docs/guide.md"
            .to_owned();
    }
    let Some(action) = tc_tools::PermissionAction::parse(parts[0]) else {
        return format!(
            "Unknown action `{}`. Use read, edit, shell, fetch, subagent, git or deploy.",
            parts[0]
        );
    };
    let decision = policy.evaluate(action.label(), parts[1]);
    format!("{} `{}` → {}", action.label(), parts[1], decision.describe())
}

/// Writes a proof report for the current session to `.truecode/reports/`.
fn write_report(
    app: &mut App,
    request: Option<&str>,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
) {
    let name = request.map(str::trim).filter(|text| !text.is_empty()).unwrap_or("md");
    let Some(format) = tc_agent::ReportFormat::parse(name) else {
        app.note(format!("Unknown report format `{name}`. Use md, html or json."));
        return;
    };
    let cwd = app.cwd.clone();
    let agent = agent.clone();
    let tx = tx.clone();
    tokio::spawn(async move {
        let log_path = agent.lock().await.log().path().map(std::path::Path::to_path_buf);
        let Some(log_path) = log_path else {
            let _ = tx
                .send(AgentEvent::Notice { text: "No session log to report yet.".to_owned() })
                .await;
            return;
        };
        let Some(dir) = log_path.parent() else {
            let _ = tx
                .send(AgentEvent::Notice {
                    text: "Could not locate the session directory.".to_owned(),
                })
                .await;
            return;
        };
        let session_name =
            dir.file_name().and_then(|name| name.to_str()).unwrap_or("session").to_owned();
        let rendered = match tc_agent::report::render_dir(dir, format) {
            Ok(rendered) => rendered,
            Err(err) => {
                let _ = tx
                    .send(AgentEvent::Notice { text: format!("Could not render report: {err}") })
                    .await;
                return;
            }
        };
        let reports = cwd.join(tc_config::PROJECT_DIR).join("reports");
        if let Err(err) = std::fs::create_dir_all(&reports) {
            let _ = tx
                .send(AgentEvent::Notice {
                    text: format!("Could not create {}: {err}", reports.display()),
                })
                .await;
            return;
        }
        let path = reports.join(format!("{session_name}.{}", format.extension()));
        let text = match std::fs::write(&path, rendered) {
            Ok(()) => format!("Proof report written to {}", path.display()),
            Err(err) => format!("Could not write {}: {err}", path.display()),
        };
        let _ = tx.send(AgentEvent::Notice { text }).await;
    });
}

/// One-line summary for `/status`.
fn status_text(app: &App) -> String {
    format!(
        "Model:    {}\nMode:     {:?}\nEffort:   {}\nProject:  {}\nContext:  {:>3.0}% of {} tokens\nSpent:    ${:.4} of ${:.2} budget\nRules:    {}\nHistory:  {}",
        app.model,
        app.mode,
        app.effort.label(),
        app.cwd.display(),
        app.context_fill() * 100.0,
        app.context_window,
        app.cost.usd,
        app.budget.session_limit_usd,
        app.rules,
        app.history.len(),
    )
}

/// Handles `/effort`: shows the level, or changes it and saves the choice.
///
/// Saved to the user config on purpose: how much reasoning you want is a
/// preference that should hold across sessions without a flag every launch.
fn set_effort(request: Option<&str>, app: &mut App, agent: &Arc<Mutex<Agent>>) {
    let levels =
        tc_config::Effort::ALL.iter().map(|level| level.label()).collect::<Vec<_>>().join(", ");
    let Some(raw) = request else {
        app.note(format!(
            "Reasoning effort: {}\nLevels: {levels}\n\nChange with `/effort <level>`. It is saved in your user config and sent to the model on every turn.",
            app.effort.label()
        ));
        return;
    };
    let Some(level) = tc_config::Effort::parse(raw) else {
        app.note(format!("Unknown effort `{raw}`. Use one of: {levels}."));
        return;
    };
    app.effort = level;
    let saved = Config { effort: level, ..Config::default() }.save_effort();
    let notice = match saved {
        Ok(_) => format!("Reasoning effort set to {} and saved.", level.label()),
        Err(err) => format!(
            "Reasoning effort set to {} for this session (could not save: {err}).",
            level.label()
        ),
    };
    app.note(notice);
    let agent = agent.clone();
    tokio::spawn(async move {
        agent.lock().await.set_effort(level);
    });
}

/// Writes the visible transcript to a markdown file and reports the path.
fn export_transcript(app: &App) -> String {
    let dir = app.cwd.join(tc_config::PROJECT_DIR).join("exports");
    if let Err(err) = std::fs::create_dir_all(&dir) {
        return format!("Could not create {}: {err}", dir.display());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = dir.join(format!("session-{stamp}.md"));
    let mut out = format!(
        "# true-code transcript\n\n- Model: {}\n- Effort: {}\n- Mode: {:?}\n- Accessible mode: {}\n\n",
        app.model,
        app.effort.label(),
        app.mode,
        if app.accessible_mode { "on (linear output)" } else { "off" }
    );
    for entry in &app.entries {
        match entry {
            crate::app::Entry::User(text) => {
                let _ = writeln!(out, "## You\n\n{text}\n");
            }
            crate::app::Entry::Assistant(text) => {
                let _ = writeln!(out, "## true-code\n\n{text}\n");
            }
            crate::app::Entry::Tool { tool, summary, state } => {
                let _ = writeln!(out, "- tool `{tool}` ({state:?}): {summary}");
            }
            crate::app::Entry::Proof(proof) => {
                let _ = writeln!(out, "- proof: {}", proof.verdict().label());
            }
        }
    }
    match std::fs::write(&path, out) {
        Ok(()) => format!("Transcript written to {}", path.display()),
        Err(err) => format!("Could not write {}: {err}", path.display()),
    }
}

/// Writes a small starter rules file when the project has none.
fn write_starter_rules(cwd: &std::path::Path) -> String {
    let path = cwd.join(tc_config::PROJECT_DIR).join("constraints.toml");
    if path.exists() {
        return format!("{} already exists. Edit it rather than overwriting it.", path.display());
    }
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        return format!("Could not create {}: {err}", parent.display());
    }
    match std::fs::write(&path, STARTER_RULES) {
        Ok(()) => format!(
            "Wrote {}.\nUncomment the rules you mean, then run `truecode constraints` to check them.",
            path.display()
        ),
        Err(err) => format!("Could not write {}: {err}", path.display()),
    }
}

/// Lists the saved sessions for this project, newest first.
fn list_sessions(cwd: &std::path::Path) -> String {
    let dir = cwd.join(tc_config::PROJECT_DIR).join("sessions");
    let Ok(read) = std::fs::read_dir(&dir) else {
        return format!("No sessions yet in {}.", dir.display());
    };
    let mut files: Vec<(std::time::SystemTime, String, u64)> = read
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .map(|entry| {
            let modified =
                entry.metadata().and_then(|meta| meta.modified()).unwrap_or(std::time::UNIX_EPOCH);
            let size = entry.metadata().map_or(0, |meta| meta.len());
            (modified, entry.file_name().to_string_lossy().into_owned(), size)
        })
        .collect();
    if files.is_empty() {
        return format!("No sessions yet in {}.", dir.display());
    }
    files.sort_by_key(|file| std::cmp::Reverse(file.0));
    let lines: Vec<String> =
        files.iter().take(12).map(|(_, name, size)| format!("  {name}  ({size} bytes)")).collect();
    format!("Sessions in {} ({}):\n{}", dir.display(), files.len(), lines.join("\n"))
}

/// Handles `/memory`: governed memory with explicit controls.
fn memory_text(cwd: &std::path::Path, request: Option<&str>) -> String {
    use tc_tools::memory::{self, MemoryScope};
    let request = request.map_or("", str::trim);
    let (action, rest) = request.split_once(char::is_whitespace).unwrap_or((request, ""));
    let rest = rest.trim();
    let strip_flags = |raw: &str| -> (String, Option<MemoryScope>) {
        let mut words = Vec::new();
        let mut scope = None;
        let mut parts = raw.split_whitespace();
        while let Some(part) = parts.next() {
            if part == "--scope" {
                scope = parts.next().and_then(MemoryScope::parse);
            } else {
                words.push(part);
            }
        }
        (words.join(" "), scope)
    };
    match action {
        "" | "list" => memory::render_list(cwd, None),
        "prompt" => {
            let selection = memory::selection(cwd, memory::DEFAULT_PROMPT_BUDGET);
            if selection.included.is_empty() {
                "No governed memory entries go into the prompt.".to_owned()
            } else {
                format!(
                    "Included {} entr{}; {} skipped by the {}-char budget.\n\n{}",
                    selection.included.len(),
                    if selection.included.len() == 1 { "y" } else { "ies" },
                    selection.skipped.len(),
                    memory::DEFAULT_PROMPT_BUDGET,
                    selection.section
                )
            }
        }
        "add" => {
            let (text, scope) = strip_flags(rest);
            let scope = scope.unwrap_or(MemoryScope::Project);
            match memory::add(cwd, &text, scope, 3) {
                Ok(entry) => format!(
                    "Added {} [{} importance {}]: {}",
                    entry.id,
                    entry.scope.label(),
                    entry.importance,
                    entry.text
                ),
                Err(err) => err,
            }
        }
        "forget" | "remove" => {
            let (query, scope) = strip_flags(rest);
            match memory::forget(cwd, &query, scope) {
                Ok(forgotten) if forgotten.removed.is_empty() => {
                    format!("No memory entries matched `{query}`.")
                }
                Ok(forgotten) => format!(
                    "Removed {} memory entr{}.",
                    forgotten.removed.len(),
                    if forgotten.removed.len() == 1 { "y" } else { "ies" }
                ),
                Err(err) => err,
            }
        }
        "decay" => {
            let now = chrono::Utc::now();
            let mut lines = Vec::new();
            for scope in [MemoryScope::Project, MemoryScope::Global] {
                match memory::decay(cwd, scope, now, true) {
                    Ok(changes) => {
                        for change in changes {
                            if change.pruned {
                                lines.push(format!("pruned {} [{}]", change.id, scope.label()));
                            } else {
                                lines.push(format!(
                                    "{} [{}] importance {} -> {}",
                                    change.id,
                                    scope.label(),
                                    change.before,
                                    change.after
                                ));
                            }
                        }
                    }
                    Err(err) => lines.push(err),
                }
            }
            if lines.is_empty() {
                "No memory entries needed decay.".to_owned()
            } else {
                format!("Memory decay:\n{}", lines.join("\n"))
            }
        }
        "export" => match memory::export(cwd, None, "md") {
            Ok(text) => text,
            Err(err) => err,
        },
        other => format!(
            "Unknown /memory action `{other}`. Use: /memory, /memory prompt, /memory add <text>, /memory forget <query>, /memory decay, /memory export."
        ),
    }
}

/// Shows the newest recorded errors, or says there are none.
fn recent_errors() -> String {
    let entries = tc_config::errorlog::recent(8);
    if entries.is_empty() {
        return "No errors recorded. The error log is empty.".to_owned();
    }
    let mut out =
        format!("Newest recorded errors ({} shown). Full log: `truecode logs`:\n", entries.len());
    for entry in entries {
        let first = entry.message.lines().next().unwrap_or("");
        let short: String = first.chars().take(160).collect();
        let _ = write!(out, "\n  {}  [{}] {short}", entry.at, entry.scope);
    }
    out
}

/// Undoes the last change and reports the outcome.
async fn undo(agent: Arc<Mutex<Agent>>, tx: mpsc::Sender<AgentEvent>) {
    let text = match agent.lock().await.undo_last() {
        Ok(message) => message,
        // A failed undo is reported in full. "Nothing happened" with no reason is
        // the worst possible answer when someone is trying to take a change back.
        Err(err) => err.to_string(),
    };
    let _ = tx.send(AgentEvent::Notice { text }).await;
}

/// Handles `/theme`.
///
/// Lists the available themes, or switches to one by name and saves the choice
/// to the user config. Unknown names are refused with the list rather than
/// silently falling back, because a typo should be visible.
fn switch_theme(request: Option<&str>, app: &mut App, config: &Config) {
    let themes = tc_config::theme::list_themes(&app.cwd);
    let names: Vec<&str> = themes.iter().map(|entry| entry.name.as_str()).collect();

    let Some(wanted) = request else {
        app.note(format!(
            "Theme: {}\nAvailable: {}\n\nSwitch with `/theme <name>` or open `/settings` to preview them live.",
            app.theme_config.name,
            names.join(", ")
        ));
        return;
    };

    if themes.iter().any(|entry| entry.name == wanted) {
        wanted.clone_into(&mut app.theme_config.name);
        let _ = theme::apply(&app.theme_config, &app.cwd);
        let saved = Config {
            theme: app.theme_config.clone(),
            boot: app.boot_config.clone(),
            ..config.clone()
        };
        let result = saved.save_theme();
        let notice = match result {
            Ok(_) => format!("Theme set to {wanted} and saved."),
            Err(err) => format!("Theme set to {wanted} for this session (could not save: {err})."),
        };
        app.note(notice);
    } else {
        app.note(format!("No theme named `{wanted}`. Available: {}", names.join(", ")));
    }
}

/// Handles `/model`.
///
/// Resolution happens here, synchronously, so a bad id is refused with the
/// catalogue's own error instead of being accepted and failing later as an HTTP
/// 404 in the middle of a turn.
fn switch_model(
    request: Option<&str>,
    app: &mut App,
    config: &Config,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
) {
    let Some(wanted) = request else {
        app.note(format!(
            "Model: {}
Provider: {}

Switch with `/model <id>` — the conversation is kept.
             Find an id with `truecode models <search>` in another terminal.",
            app.model, config.provider
        ));
        return;
    };

    let candidate = Config { model: wanted.to_owned(), ..config.clone() };
    let info = match candidate.model_info() {
        Ok(info) => info,
        Err(err) => {
            app.note(format!("{err}"));
            return;
        }
    };
    let key = match candidate.api_key() {
        Ok(key) => key,
        Err(err) => {
            app.note(format!("{err}"));
            return;
        }
    };

    // The status bar carries the context window and price, and both change with
    // the model. Leaving them stale would make the budget display quietly wrong.
    let vendor_id = info.vendor.id.to_owned();
    let api_model = info.api_model.clone();
    let role = info.role;
    let modality = info.modality_label();
    let multimodal = info.is_multimodal_output();
    app.model.clone_from(&info.id);
    app.provider.clone_from(&vendor_id);
    app.context_window = info.context_window;
    let provider: Arc<dyn tc_providers::Provider> =
        Arc::from(tc_providers::provider_for(info, key));
    app.price = provider.price();

    // Remember the choice so a restart keeps the model rather than falling back
    // to the default. The user config is the preference; the project config keeps
    // the setup screen in sync with it.
    let saved = Config { provider: vendor_id.clone(), model: api_model.clone(), ..config.clone() };
    let _ = saved.save_model();
    let _ = tc_config::remember_provider(&app.cwd, &vendor_id, &api_model);

    let agent = agent.clone();
    let tx = tx.clone();
    let id = app.model.clone();
    let note = if role != tc_config::catalog::ModelRole::Chat || multimodal {
        format!("Now using {id} [{} · {modality}].", role.label())
    } else {
        format!("Now using {id}.")
    };
    tokio::spawn(async move {
        agent.lock().await.set_provider(provider);
        let _ = tx.send(AgentEvent::Notice { text: note }).await;
    });
}

/// Opens the `/model` picker with the choices for the active provider.
fn open_model_picker(app: &mut App) {
    let choices = crate::models::choices(&app.provider, "");
    if choices.is_empty() {
        app.note(format!(
            "No catalogue entries for `{}`. Type `/model <id>` with a model id from that provider.",
            app.provider
        ));
        return;
    }
    app.open_model_picker(app.provider.clone(), choices);
}

/// Opens the saved-chat picker, or explains that there is nothing to resume yet.
fn open_chat_picker(app: &mut App) {
    let chats = crate::chats::list(&app.cwd);
    if chats.is_empty() {
        app.note("No saved chats yet for this project. Chats are saved as you go.");
        return;
    }
    app.open_chat_picker(chats);
}

/// Loads a saved chat into the transcript and the agent's history.
fn load_chat(
    id: &str,
    app: &mut App,
    config: &Config,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
) {
    let Some(loaded) = crate::chats::load(&app.cwd, id) else {
        app.note(format!("Could not load chat `{id}`."));
        return;
    };
    let previous_model = app.model.clone();
    let saved_model = loaded.summary.model.clone();
    app.entry_times = vec![String::new(); loaded.entries.len()];
    app.entries = loaded.entries;
    app.cost = loaded.cost;
    app.usage = loaded.usage;
    app.scroll = 0;
    app.note(format!(
        "Resumed chat \"{}\" from {} ({} prompt(s), {}).",
        loaded.summary.title,
        loaded.summary.modified,
        loaded.summary.prompts,
        loaded.cost.display()
    ));

    let agent_handle = agent.clone();
    let history = loaded.history;
    tokio::spawn(async move {
        agent_handle.lock().await.restore_history(history);
    });

    if !saved_model.is_empty() && saved_model != previous_model && saved_model != "unknown model" {
        switch_model(Some(&saved_model), app, config, agent, tx);
    }
}

/// Renders `/spent`: session, today, month and all-time totals, a sparkline and
/// the most expensive models.
fn spent_text(app: &App, request: Option<&str>) -> String {
    if let Some(arg) = request {
        if matches!(arg.trim().to_ascii_lowercase().as_str(), "reset" | "clear") {
            return match tc_config::spend::clear() {
                Ok(()) => "Spend ledger cleared.".to_owned(),
                Err(err) => format!("Could not clear the spend ledger: {err}"),
            };
        }
        return "Usage: /spent (show totals) or /spent reset (clear the local ledger).".to_owned();
    }

    let summary = tc_config::spend::summary();
    let days: Vec<f64> = summary.days.iter().map(|(_, usd)| *usd).collect();
    let daily_limit = if app.limits.daily_limit_usd > 0.0 {
        format!(" / ${:.2}", app.limits.daily_limit_usd)
    } else {
        " / unlimited".to_owned()
    };
    let monthly_limit = if app.limits.monthly_limit_usd > 0.0 {
        format!(" / ${:.2}", app.limits.monthly_limit_usd)
    } else {
        " / unlimited".to_owned()
    };
    let session_limit = if app.budget.session_limit_usd > 0.0 {
        format!(" / ${:.2}", app.budget.session_limit_usd)
    } else {
        " / unlimited".to_owned()
    };

    let mut out = String::new();
    let _ = writeln!(
        out,
        "Spend — all time ${:.2} across {} billed turns",
        summary.total_usd, summary.turns
    );
    let _ = writeln!(out, "  today    ${:.2}{daily_limit}", summary.today_usd);
    let _ = writeln!(out, "  month    ${:.2}{monthly_limit}", summary.month_usd);
    let _ = writeln!(out, "  session  {}{session_limit}", app.cost.display());
    let _ = writeln!(out);
    let _ = writeln!(out, "  last 14 days  {}", crate::components::sparkline(&days));
    if !summary.models.is_empty() {
        let _ = writeln!(out, "\n  by model:");
        for (model, usd, turns) in summary.models.iter().take(6) {
            let _ = writeln!(out, "    {model:<40} ${usd:.2}  ({turns} turn(s))");
        }
    }
    out.push_str(
        "\nSet limits with `/limit session <usd>`, `/limit daily <usd>`, `/limit monthly <usd>`.",
    );
    out
}

/// Handles `/limit`: shows limits, or changes one and saves it.
fn handle_limit(request: Option<&str>, app: &mut App, config: &Config, agent: &Arc<Mutex<Agent>>) {
    let Some(raw) = request.map(str::trim).filter(|raw| !raw.is_empty()) else {
        let summary = tc_config::spend::summary();
        let show = |limit: f64| {
            if limit > 0.0 { format!("${limit:.2}") } else { "unlimited".to_owned() }
        };
        app.note(format!(
            "Spending limits\n  session  {}  (spent {})\n  daily    {}  (today ${:.2})\n  monthly  {}  (this month ${:.2})\n  warn at  {}% of the session limit\n\nChange with `/limit session <usd>`, `/limit daily <usd>`, `/limit monthly <usd>`, `/limit warn <percent>` or `/limit off`.",
            show(app.budget.session_limit_usd),
            app.cost.display(),
            show(app.limits.daily_limit_usd),
            summary.today_usd,
            show(app.limits.monthly_limit_usd),
            summary.month_usd,
            app.budget.warn_at_percent
        ));
        return;
    };

    let lower = raw.to_ascii_lowercase();
    if matches!(lower.as_str(), "off" | "reset" | "none") {
        app.budget.session_limit_usd = 0.0;
        app.limits.daily_limit_usd = 0.0;
        app.limits.monthly_limit_usd = 0.0;
    } else {
        let (key, value) = raw
            .split_once(char::is_whitespace)
            .map_or(("session", raw), |(key, value)| (key, value.trim()));
        match key.to_ascii_lowercase().as_str() {
            "session" | "s" => {
                if let Some(usd) = parse_usd(value) {
                    app.budget.session_limit_usd = usd;
                } else {
                    app.note(format!(
                        "`{value}` is not a USD amount. Example: `/limit session 5`."
                    ));
                    return;
                }
            }
            "daily" | "d" => {
                if let Some(usd) = parse_usd(value) {
                    app.limits.daily_limit_usd = usd;
                } else {
                    app.note(format!("`{value}` is not a USD amount. Example: `/limit daily 10`."));
                    return;
                }
            }
            "monthly" | "m" => {
                if let Some(usd) = parse_usd(value) {
                    app.limits.monthly_limit_usd = usd;
                } else {
                    app.note(format!(
                        "`{value}` is not a USD amount. Example: `/limit monthly 50`."
                    ));
                    return;
                }
            }
            "warn" | "w" => match value.parse::<u8>() {
                Ok(percent) if percent <= 100 => app.budget.warn_at_percent = percent,
                _ => {
                    app.note(
                        "Warning threshold must be a whole number between 0 and 100.".to_owned(),
                    );
                    return;
                }
            },
            _ => {
                app.note("Usage: `/limit [session|daily|monthly] <usd>`, `/limit warn <percent>` or `/limit off`.".to_owned());
                return;
            }
        }
    }

    let saved = Config { budget: app.budget, limits: app.limits, ..config.clone() };
    let result = saved.save_budget().and(saved.save_limits());
    let notice = match result {
        Ok(_) => "Spending limits saved.".to_owned(),
        Err(err) => format!("Limits applied for this session (could not save: {err})."),
    };
    app.note(notice);
    if app.status == Status::BudgetExhausted && limit_block(app).is_none() {
        app.status = Status::Idle;
    }
    let agent = agent.clone();
    let budget = app.budget;
    tokio::spawn(async move {
        agent.lock().await.set_budget(budget);
    });
}

/// Parses a non-negative USD amount, clamped to a sane maximum.
fn parse_usd(text: &str) -> Option<f64> {
    let value = text.trim().trim_start_matches('$').parse::<f64>().ok()?;
    if value.is_finite() && (0.0..=1_000_000.0).contains(&value) { Some(value) } else { None }
}

/// Returns why a new prompt may not start, when a spending limit is exhausted.
fn limit_block(app: &App) -> Option<String> {
    let summary = tc_config::spend::summary();
    if app.limits.daily_exhausted(summary.today_usd) {
        return Some(format!(
            "Stopped: the daily spend limit (${:.2}) is reached — today so far ${:.2}. Raise it with `/limit daily <usd>` or `/limit off`.",
            app.limits.daily_limit_usd, summary.today_usd
        ));
    }
    if app.limits.monthly_exhausted(summary.month_usd) {
        return Some(format!(
            "Stopped: the monthly spend limit (${:.2}) is reached — this month so far ${:.2}. Raise it with `/limit monthly <usd>` or `/limit off`.",
            app.limits.monthly_limit_usd, summary.month_usd
        ));
    }
    if app.budget.is_exhausted(app.cost.usd) {
        return Some(format!(
            "Stopped: the session spend limit (${:.2}) is reached — this session so far {}. Raise it with `/limit session <usd>` or `/limit off`.",
            app.budget.session_limit_usd,
            app.cost.display()
        ));
    }
    None
}

/// Compacts the conversation and reports the outcome.
///
/// The summary call is billed like any other turn; its cost reaches the status
/// bar through the same `TurnCompleted` event.
async fn compact(agent: Arc<Mutex<Agent>>, tx: mpsc::Sender<AgentEvent>) {
    let mut agent = agent.lock().await;
    if let Err(err) = agent.compact(&tx).await {
        let _ = tx.send(AgentEvent::Notice { text: format!("Could not compact: {err}") }).await;
    }
}

/// Writes a session summary and reports where it went.
async fn handoff(agent: Arc<Mutex<Agent>>, tx: mpsc::Sender<AgentEvent>) {
    let text = match agent.lock().await.write_handoff() {
        Ok(path) => format!("Handoff written to {}", path.display()),
        Err(err) => format!("Could not write the handoff: {err}"),
    };
    let _ = tx.send(AgentEvent::Notice { text }).await;
}

/// Spawns the agent run for one prompt.
fn spawn_run(
    agent: Arc<Mutex<Agent>>,
    prompt: String,
    tx: mpsc::Sender<AgentEvent>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // Uncontended in practice: the UI refuses a second prompt while one runs.
        // The lock exists so an aborted task cannot leave the agent half-updated.
        let mut agent = agent.lock().await;
        agent.run(&prompt, &tx).await;
    })
}

/// Owns the terminal's global state and restores it on drop.
struct TerminalGuard {
    inner: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    /// Enters raw mode and the alternate screen, installing a panic hook first.
    fn enter() -> anyhow::Result<Self> {
        // Installed *before* raw mode: if anything below panics, the hook is
        // already in place to clean up.
        let previous_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous_hook(info);
        }));

        enable_raw_mode()?;
        execute!(stdout(), EnterAlternateScreen, EnableBracketedPaste, EnableMouseCapture)?;
        Ok(Self { inner: Terminal::new(CrosstermBackend::new(stdout()))? })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore();
    }
}

/// Restores the terminal to a usable state.
///
/// Errors are deliberately ignored: this runs on panic and during shutdown, where
/// there is nothing useful left to do with a failure, and reporting one would hide
/// the original problem.
fn restore() {
    let _ = disable_raw_mode();
    let _ = execute!(stdout(), LeaveAlternateScreen, DisableBracketedPaste, DisableMouseCapture);
}

#[cfg(test)]
mod permission_text_tests {
    use super::permissions_text;

    #[test]
    fn permissions_text_shows_built_in_denies_and_evaluates_requests() {
        let dir = tempfile::tempdir().expect("temp dir");
        let text = permissions_text(dir.path(), None);
        assert!(text.contains("Built-in defaults"), "{text}");
        assert!(text.contains("`**/.env`"), "{text}");
        assert!(text.contains("`sudo *`"), "{text}");

        let denied = permissions_text(dir.path(), Some("read .env"));
        assert!(denied.contains("deny (built-in default)"), "{denied}");
        let normal = permissions_text(dir.path(), Some("read src/lib.rs"));
        assert!(normal.contains("ask (default)"), "{normal}");
    }

    #[test]
    fn permissions_text_applies_project_settings_allow_rules() {
        let dir = tempfile::tempdir().expect("temp dir");
        let project = dir.path().join(".truecode");
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(
            project.join("settings.json"),
            r#"{"permissions":{"allow":[{"action":"edit","resource":"docs/tc-tui-permission-check.md"}]}}"#,
        )
        .expect("write settings");
        let decision = permissions_text(dir.path(), Some("edit docs/tc-tui-permission-check.md"));
        assert!(decision.contains("→ allow"), "{decision}");
        assert!(!decision.contains("ask (default)"), "{decision}");
    }
}
