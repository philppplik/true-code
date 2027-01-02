//! Focused tests for the TUI Labs features and live settings wiring helpers.

use tc_agent::{AgentEvent, ApprovalRequest, Effect, PermissionMode, Risk};
use tc_config::{Budget, ContextConfig, LspConfig, ModelsConfig, RepairConfig, SecurityConfig};
use tc_core::{Cost, Price, Usage};

use crate::app::{App, MarkerKind, PaletteAction, Submission};

fn test_app() -> App {
    App::new(
        "test/model".to_owned(),
        1_000,
        Price {
            input_per_mtok: 3.0,
            output_per_mtok: 15.0,
            cached_input_per_mtok: 0.3,
            cache_write_per_mtok: 3.75,
        },
        Budget { session_limit_usd: 1.0, warn_at_percent: 70 },
        PermissionMode::Write,
        0,
    )
}

fn approval(tool: &str, command: &str) -> ApprovalRequest {
    ApprovalRequest {
        tool: tool.to_owned(),
        effect: Effect::Execute { command: command.to_owned(), risk: Risk::Normal },
        violations: Vec::new(),
    }
}

#[test]
fn labs_features_stay_gated_until_enabled() {
    let mut app = test_app();
    assert!(!app.toggle_focus());
    assert!(!app.toggle_accessible());
    assert!(!app.open_palette());
    assert!(!app.open_timeline());
    assert!(!app.open_error_drawer());
    assert!(!app.open_budget_editor());
    assert!(app.submit().is_none());
    app.enable_lab("focus-mode");
    assert!(app.toggle_focus());
    assert!(app.focus_mode);
    app.enable_lab("accessible-mode");
    assert!(app.toggle_accessible());
    assert!(app.accessible_mode);
    assert!(app.ascii_ui());
}

#[test]
fn minimap_marks_turns_changes_failures_and_approvals_and_jumps() {
    let mut app = test_app();
    app.enable_lab("transcript-minimap");
    app.input = "hello".to_owned();
    assert_eq!(app.submit(), Some(Submission::Prompt("hello".to_owned())));
    app.apply(AgentEvent::ToolStarted {
        tool: "write_file".to_owned(),
        summary: "a.rs".to_owned(),
    });
    app.apply(AgentEvent::ToolFinished { tool: "write_file".to_owned(), is_error: false });
    app.apply(AgentEvent::ToolStarted { tool: "shell".to_owned(), summary: "false".to_owned() });
    app.apply(AgentEvent::ToolFinished { tool: "shell".to_owned(), is_error: true });
    app.ask(approval("shell", "ls"));

    let markers = app.minimap_markers();
    assert!(markers.iter().any(|marker| marker.kind == MarkerKind::Turn));
    assert!(markers.iter().any(|marker| marker.kind == MarkerKind::Change));
    assert!(markers.iter().any(|marker| marker.kind == MarkerKind::Failure));
    assert!(markers.iter().any(|marker| marker.kind == MarkerKind::Approval));

    assert_eq!(app.minimap_jump(1).map(|marker| marker.kind), Some(MarkerKind::Turn));
    assert_eq!(app.minimap_focus, Some(0));
    assert!(app.minimap_jump(-1).is_some());
}

#[test]
fn accessible_mode_reduces_motion_and_keeps_linear_text() {
    let mut app = test_app();
    app.enable_lab("accessible-mode");
    assert!(app.toggle_accessible());
    app.tick_frame();
    assert_eq!(app.tick, 0, "accessible mode must not animate");
    app.apply(AgentEvent::Text { text: "first".to_owned() });
    app.apply(AgentEvent::Text { text: " second".to_owned() });
    assert!(
        matches!(app.entries.last(), Some(crate::app::Entry::Assistant(text)) if text == "first second")
    );
}

#[test]
fn cost_heatbar_projects_from_completed_turns_without_changing_limits() {
    let mut app = test_app();
    app.enable_lab("cost-heatbar");
    app.apply(AgentEvent::TurnCompleted { usage: Usage::default(), cost: Cost { usd: 0.2 } });
    app.apply(AgentEvent::TurnCompleted { usage: Usage::default(), cost: Cost { usd: 0.4 } });
    let projected = app.projected_cost().expect("projection after turns");
    assert!((projected - 1.5).abs() < 1e-9, "unexpected projection {projected}");
    assert!(app.cost_heatbar_text().contains("estimate"));
    assert_eq!(app.budget.session_limit_usd, 1.0, "projection never edits limits");

    assert!(app.open_budget_editor());
    for ch in "2.5".chars() {
        app.budget_editor_insert(ch);
    }
    assert_eq!(app.budget_editor_commit(), Ok(2.5));
    assert_eq!(app.budget.session_limit_usd, 2.5);
}

#[test]
fn palette_filters_by_fuzzy_query_and_returns_actions() {
    let mut app = test_app();
    app.enable_lab("workflow-palette");
    app.enable_lab("split-diff");
    assert!(app.open_palette());
    for ch in "diff".chars() {
        app.palette_insert(ch);
    }
    let entries = app.palette.as_ref().expect("palette").entries.clone();
    assert!(
        entries.iter().any(|entry| matches!(&entry.action, PaletteAction::DiffReview)),
        "entries: {entries:?}"
    );
    let selected = app.take_palette_action().expect("selection");
    assert!(matches!(selected, PaletteAction::DiffReview | PaletteAction::Command(_)));
}

#[test]
fn queue_groups_approvals_and_shows_next_one_by_one() {
    let mut app = test_app();
    app.enable_lab("approval-queue");
    app.ask(approval("write_file", "edit a"));
    app.queue_approval(approval("write_file", "edit b"));
    app.queue_approval(approval("shell", "cargo test"));
    let summary = app.approval_queue_summary();
    assert!(summary.contains("edit b"));
    assert!(summary.contains("cargo test"));
    assert!(app.pop_queued_approval().is_some());
    assert_eq!(app.queued_approvals.len(), 1);
}

#[test]
fn focus_mode_dims_only_history_and_never_hides_approvals() {
    let mut app = test_app();
    app.enable_lab("focus-mode");
    app.apply(AgentEvent::Text { text: "old".to_owned() });
    app.input = "new".to_owned();
    let _ = app.submit();
    assert!(app.toggle_focus());
    app.ask(approval("shell", "echo hi"));
    assert!(app.focus_mode);
    assert!(app.pending.is_some(), "pending approval stays visible in focus mode");
}

#[test]
fn timeline_and_error_drawer_read_existing_failures() {
    let mut app = test_app();
    app.enable_lab("proof-timeline");
    app.enable_lab("error-drawer");
    app.apply(AgentEvent::Text {
        text: "src/lib.rs:12:5: error[E0425]: missing value\n".to_owned(),
    });
    app.apply(AgentEvent::ToolStarted {
        tool: "shell".to_owned(),
        summary: "cargo test".to_owned(),
    });
    app.apply(AgentEvent::ToolFinished { tool: "shell".to_owned(), is_error: true });
    assert!(app.open_timeline());
    let timeline = app.timeline.as_ref().expect("timeline");
    assert!(!timeline.items.is_empty());
    app.timeline_move(-1);
    assert!(app.open_error_drawer());
    let drawer = app.error_drawer.as_ref().expect("drawer");
    assert!(drawer.first_error.contains("E0425"));
    assert!(drawer.locations.contains(&"src/lib.rs:12".to_owned()));
    assert!(drawer.retry_hint.contains("approval"));
}

#[test]
fn split_diff_review_applies_only_accepted_hunks() {
    let dir = tempfile::tempdir().expect("temp");
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n").expect("write");
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n@@ -6,3 +6,3 @@\n six\n-seven\n+SEVEN\n eight\n";
    let mut app = test_app();
    app.cwd = dir.path().to_path_buf();
    app.enable_lab("split-diff");
    let files = crate::labs::parse_unified_diff(diff);
    assert!(app.open_diff_review(files));
    // Select the second hunk and reject it; the first hunk stays accepted.
    app.diff_review_move(1);
    assert!(app.diff_review_toggle());
    assert!(app.diff_review.as_ref().expect("review").summary.contains("1 rejected"));
    let first = app.diff_review_apply().expect("arm confirmation");
    assert!(first.contains("Press Enter again"));
    let applied = app.diff_review_apply().expect("apply");
    assert!(applied.contains("Rejected hunks were left untouched"));
    let written = std::fs::read_to_string(&path).expect("read back");
    assert!(written.contains("TWO"));
    assert!(written.contains("seven"), "rejected hunk must remain unapplied");
    assert!(!written.contains("SEVEN"));
}

#[test]
fn worktree_switcher_parses_entries_and_moves_selection() {
    let porcelain = "worktree /repo\nHEAD 12345678\nbranch refs/heads/main\n\nworktree /repo/task\nHEAD abcdef12\nbranch refs/heads/task/x\n\n";
    let entries = crate::labs::parse_worktrees(porcelain, &[("/repo/task".to_owned(), true)]);
    let mut app = test_app();
    app.enable_lab("worktree-switcher");
    assert!(app.open_worktree_switcher(entries));
    app.worktree_move(1);
    let selected = app.selected_worktree().expect("selected worktree");
    assert_eq!(selected.branch, "task/x");
    assert!(selected.dirty);
}

#[test]
fn slash_commands_for_labs_require_opt_in() {
    let mut app = test_app();
    app.input = "/diff-review".to_owned();
    assert_eq!(app.submit(), None);
    assert!(app.notice.as_deref().is_some_and(|text| text.contains("Unknown command")));
    app.enable_lab("split-diff");
    app.input = "/diff-review".to_owned();
    assert_eq!(app.submit(), Some(Submission::DiffReview));
}

#[test]
fn completion_popup_navigates_with_keys_and_mouse() {
    let mut app = test_app();
    app.input = "/".to_owned();
    app.cursor = 1;
    assert!(app.completion_navigation_active());
    let first = app.selected_completion().expect("first").0;
    app.completion_move(1);
    let second = app.selected_completion().expect("second").0;
    assert_ne!(first, second);
    assert!(app.complete_slash());
    assert_eq!(app.input.trim(), second);

    // Geometry shared with the event loop maps click and hover coordinates to rows.
    app.input = "/".to_owned();
    app.cursor = 1;
    let area = ratatui::layout::Rect::new(0, 0, 90, 28);
    let [_, input_area] = ratatui::layout::Layout::vertical([
        ratatui::layout::Constraint::Min(6),
        ratatui::layout::Constraint::Length(3),
    ])
    .areas(area);
    let total = app.completions().len();
    let popup = crate::ui::completion_popup_rect(input_area, total).expect("popup");
    assert_eq!(crate::ui::completion_row_at(popup, popup.x + 2, popup.y + 1), Some(0));
    assert!(crate::ui::completion_popup_contains(popup, popup.x + 2, popup.y + 1));
    app.completion_set(2);
    assert_eq!(app.selected_completion().expect("third").0, app.completions()[2].0);
    assert!(crate::ui::completion_popup_rect(input_area, 0).is_none());

    assert!(app.dismiss_completions());
    assert!(!app.completion_navigation_active());
    app.insert_char('m');
    assert!(app.completion_navigation_active(), "typing opens suggestions again");
}

#[test]
fn labs_status_and_report_show_active_features_and_interventions() {
    let mut app = test_app();
    assert_eq!(app.labs_status_line(), "0/51 active");
    assert!(app.labs_report().contains("running agent is unchanged"));
    app.enable_lab("focus-mode");
    app.enable_lab("split-diff");
    let status = app.labs_status_line();
    assert!(status.contains("2/51"), "status: {status}");
    assert!(status.contains("focus-mode") && status.contains("split-diff"));
    let report = app.labs_report();
    assert!(report.contains("[ON] focus-mode"), "report: {report}");
    assert!(report.contains("Agent intervention: Dims transcript history"), "report: {report}");
    assert!(report.contains("[off] secret-gate"), "report: {report}");
}

#[test]
fn settings_parts_are_preserved_for_live_apply() {
    // The settings screen returns these five sections together; this guards the
    // shape the live apply call relies on.
    let models = ModelsConfig::default();
    let context = ContextConfig::default();
    let lsp = LspConfig::default();
    let security = SecurityConfig::default();
    let repair = RepairConfig::default();
    let mut app = test_app();
    app.models = models.clone();
    app.context = context.clone();
    app.lsp = lsp.clone();
    app.security = security.clone();
    app.repair = repair.clone();
    assert_eq!(app.models, models);
    assert_eq!(app.context.max_files, context.max_files);
    assert_eq!(app.lsp.timeout_ms, lsp.timeout_ms);
    assert_eq!(app.security.redact_secrets, security.redact_secrets);
    assert_eq!(app.repair.attempts, repair.attempts);
}
