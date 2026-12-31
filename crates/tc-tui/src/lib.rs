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
pub mod setup;
pub mod theme;
mod ui;

use std::io::{Stdout, stdout};
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event, EventStream, KeyCode, KeyEvent,
    KeyEventKind, KeyModifiers,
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
    let _ = theme::apply(&app.theme_config, &app.cwd);

    let agent = Arc::new(Mutex::new(agent));
    let mut terminal = TerminalGuard::enter()?;

    if config.boot.enabled && config.boot.animation_label() != "none" {
        run_boot(&mut terminal, config).await;
    }

    let (tx, mut rx) = mpsc::channel::<AgentEvent>(256);
    let mut run: Option<tokio::task::JoinHandle<()>> = None;
    // The reply channel for the change currently on screen.
    let mut answer: Option<oneshot::Sender<Decision>> = None;

    let mut keys = EventStream::new();
    let mut frames = tokio::time::interval(FRAME_INTERVAL);
    let mut dirty = true;

    loop {
        if dirty {
            terminal.inner.draw(|frame| ui::draw(frame, &app))?;
            dirty = false;
        }

        tokio::select! {
            _ = frames.tick() => {}

            Some(event) = rx.recv() => {
                let ends_run = matches!(
                    event,
                    AgentEvent::Finished { .. } | AgentEvent::Failed { .. }
                );
                app.apply(event);
                if ends_run {
                    run = None;
                }
                dirty = true;
            }

            Some((request, reply)) = approvals.recv() => {
                app.ask(request);
                answer = Some(reply);
                dirty = true;
            }

            Some(Ok(event)) = keys.next() => {
                match event {
                    // While a change is on screen it owns the keyboard. Typing a
                    // prompt into a confirmation is how people approve things
                    // they never read.
                    Event::Key(key) if key.kind == KeyEventKind::Press && app.settings.is_some() => {
                        handle_settings_key(key, &mut app);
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
                        }
                    }
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        handle_key(key, &mut app, &mut run, &agent, &tx, config);
                    }
                    Event::Paste(text) => {
                        for ch in text.chars().filter(|ch| !ch.is_control()) {
                            app.insert_char(ch);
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

/// Interprets a key press while the settings screen is open.
///
/// The preview is applied on every key; committed changes are written to the
/// user config, never to the repository, so switching a colour never dirties a
/// working tree.
fn handle_settings_key(key: KeyEvent, app: &mut App) {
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
            KeyCode::Char(ch) if ch.is_ascii_hexdigit() || ch == '#' => app.settings_edit_char(ch),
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
            KeyCode::Char(ch @ '1'..='4') => {
                if let Some(digit) = ch.to_digit(10) {
                    app.settings_tab(digit as usize - 1);
                }
            }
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
    if let Some((theme_config, boot_config)) = app.take_settings_persist() {
        let saved = Config { theme: theme_config, boot: boot_config, ..Config::default() };
        let theme_result = saved.save_theme();
        let boot_result = saved.save_boot();
        if let Err(err) = theme_result.and(boot_result) {
            app.note(format!("Settings applied, but could not be saved: {err}"));
        }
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
    match key.code {
        KeyCode::Char('y' | 'Y') => Some(Decision::Approve),
        KeyCode::Char('a' | 'A') => Some(Decision::ApproveToolForSession),
        KeyCode::Char('n' | 'N') => Some(Decision::Deny),
        KeyCode::Esc => Some(Decision::Abort),
        KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.should_quit = true;
            Some(Decision::Abort)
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
fn handle_key(
    key: KeyEvent,
    app: &mut App,
    run: &mut Option<tokio::task::JoinHandle<()>>,
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::Sender<AgentEvent>,
    config: &Config,
) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

    match key.code {
        KeyCode::Char('c' | 'd') if ctrl => app.should_quit = true,

        // Dropping the task drops the HTTP stream, which aborts the request.
        // One cancellation mechanism, no half-cancelled state to reason about.
        KeyCode::Esc => {
            if let Some(handle) = run.take() {
                handle.abort();
            }
            app.abort();
        }

        KeyCode::Enter => match app.submit() {
            Some(Submission::Prompt(prompt)) => {
                *run = Some(spawn_run(agent.clone(), prompt, tx.clone()));
                app.status = Status::Working;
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
            Some(Submission::Model(request)) => {
                switch_model(request.as_deref(), app, config, agent, tx);
            }
            Some(Submission::Compact) => {
                app.status = Status::Working;
                tokio::spawn(compact(agent.clone(), tx.clone()));
            }
            Some(Submission::About) => app.open_about(),
            Some(Submission::Settings) => app.open_settings(),
            Some(Submission::Theme(request)) => switch_theme(request.as_deref(), app, config),
            None => {}
        },

        KeyCode::Tab => {
            app.complete_slash();
        }
        KeyCode::Backspace => app.backspace(),
        KeyCode::Left => app.cursor_left(),
        KeyCode::Right => app.cursor_right(),
        KeyCode::PageUp => app.scroll_up(PAGE_SCROLL),
        KeyCode::PageDown => app.scroll_down(PAGE_SCROLL),
        KeyCode::Char(ch) if !ctrl => app.insert_char(ch),
        _ => {}
    }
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
    app.model.clone_from(&info.id);
    app.context_window = info.context_window;
    let provider: Arc<dyn tc_providers::Provider> =
        Arc::from(tc_providers::provider_for(info, key));
    app.price = provider.price();

    let agent = agent.clone();
    let tx = tx.clone();
    let id = app.model.clone();
    tokio::spawn(async move {
        agent.lock().await.set_provider(provider);
        let _ = tx.send(AgentEvent::Notice { text: format!("Now using {id}.") }).await;
    });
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
        execute!(stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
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
    let _ = execute!(stdout(), LeaveAlternateScreen, DisableBracketedPaste);
}
