//! Integration tests for the wave-one features, using the real engine and a
//! scripted provider.

mod common;

use std::sync::Arc;

use common::{ScriptedProvider, agent_with, answer, call_tool, drive, workspace};
use tc_agent::approval::{ApproveAll, DenyAll};
use tc_agent::{AgentEvent, PermissionMode};
use tc_core::Role;

#[test]
fn a_deny_rule_blocks_an_edit_even_with_approve_all() {
    let dir = workspace();
    let project = dir.path().join(".truecode");
    std::fs::create_dir_all(&project).expect("project dir");
    std::fs::write(
        project.join("permissions.toml"),
        "[[rules]]\naction = \"edit\"\nresource = \"src/**\"\neffect = \"deny\"\n",
    )
    .expect("write permissions");

    let provider = Arc::new(ScriptedProvider::new(vec![
        call_tool(
            "1",
            "write_file",
            serde_json::json!({"path": "src/lib.rs", "content": "broken\n"}),
        ),
        answer("Could not edit."),
    ]));
    let config = common::config(0.0);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    runtime.block_on(async {
        let mut agent = agent_with(
            provider,
            PermissionMode::Write,
            dir.path(),
            &config,
            Arc::new(ApproveAll),
        );
        let events = drive(&mut agent, "rewrite src/lib.rs").await;
        assert!(
            events.iter().any(
                |event| matches!(event, AgentEvent::ToolFinished { tool, is_error: true } if tool == "write_file")
            ),
            "the tool call must fail: {events:?}"
        );
        assert_eq!(common::lib_contents(&dir), "pub fn answer() -> u32 { 42 }\n");
        let history = format!("{:?}", agent.history());
        assert!(history.contains("Denied by project permission rule"), "{history}");
    });
}

#[test]
fn an_allow_rule_runs_an_edit_without_asking() {
    let dir = workspace();
    let project = dir.path().join(".truecode");
    std::fs::create_dir_all(&project).expect("project dir");
    std::fs::create_dir_all(dir.path().join("docs")).expect("docs dir");
    std::fs::write(
        project.join("permissions.toml"),
        "[[rules]]\naction = \"edit\"\nresource = \"docs/**\"\neffect = \"allow\"\n",
    )
    .expect("write permissions");

    let provider = Arc::new(ScriptedProvider::new(vec![
        call_tool(
            "1",
            "write_file",
            serde_json::json!({"path": "docs/guide.md", "content": "# Guide\n"}),
        ),
        answer("Wrote the guide."),
    ]));
    let config = common::config(0.0);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    runtime.block_on(async {
        // DenyAll would refuse an unapproved edit; the allow rule must bypass it.
        let mut agent = agent_with(
            provider,
            PermissionMode::Write,
            dir.path(),
            &config,
            Arc::new(DenyAll),
        );
        let events = drive(&mut agent, "write the docs guide").await;
        assert!(
            events.iter().any(
                |event| matches!(event, AgentEvent::ToolFinished { tool, is_error: false } if tool == "write_file")
            ),
            "the allow rule must let the edit through: {events:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("docs/guide.md")).expect("guide exists"),
            "# Guide\n"
        );
    });
}

#[test]
fn the_subagent_tool_returns_a_read_only_report() {
    let dir = workspace();
    let provider = Arc::new(ScriptedProvider::new(vec![
        call_tool(
            "1",
            "subagent",
            serde_json::json!({"agent": "explore", "task": "where is answer defined?"}),
        ),
        answer("Found: `pub fn answer` is in src/lib.rs line 1."),
        answer("The answer is in src/lib.rs."),
    ]));
    let config = common::config(0.0);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    runtime.block_on(async {
        let mut agent = agent_with(
            provider.clone(),
            PermissionMode::ReadOnly,
            dir.path(),
            &config,
            Arc::new(DenyAll),
        );
        let events = drive(&mut agent, "find the answer function").await;
        assert!(
            events.iter().any(
                |event| matches!(event, AgentEvent::ToolFinished { tool, is_error: false } if tool == "subagent")
            ),
            "subagent must finish without error: {events:?}"
        );
        assert_eq!(provider.calls(), 3, "parent, child and parent again");
        let history = format!("{:?}", agent.history());
        assert!(history.contains("[subagent explore]"), "{history}");
        assert!(history.contains("Found: `pub fn answer`"), "{history}");
        let last = agent
            .history()
            .iter()
            .rev()
            .find(|message| message.role == Role::Assistant)
            .expect("assistant message");
        assert!(last.text_content().contains("The answer is in src/lib.rs."));
    });
}

#[test]
fn an_unknown_subagent_is_a_tool_error_not_a_crash() {
    let dir = workspace();
    let provider = Arc::new(ScriptedProvider::new(vec![
        call_tool("1", "subagent", serde_json::json!({"agent": "missing", "task": "hello"})),
        answer("No such subagent."),
    ]));
    let config = common::config(0.0);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    runtime.block_on(async {
        let mut agent =
            agent_with(provider, PermissionMode::ReadOnly, dir.path(), &config, Arc::new(DenyAll));
        let events = drive(&mut agent, "use a missing subagent").await;
        assert!(events.iter().any(
            |event| matches!(event, AgentEvent::ToolFinished { tool, is_error: true } if tool == "subagent")
        ));
        let history = format!("{:?}", agent.history());
        assert!(history.contains("Unknown subagent `missing`"), "{history}");
    });
}

#[test]
fn secrets_in_tool_output_are_redacted_before_reaching_the_model() {
    let dir = workspace();
    let key = format!("sk-{}", "q".repeat(32));
    std::fs::write(dir.path().join("src/lib.rs"), format!("const KEY: &str = \"{key}\";\n"))
        .expect("write secret file");
    let provider = Arc::new(ScriptedProvider::new(vec![
        call_tool("1", "read_file", serde_json::json!({"path": "src/lib.rs"})),
        answer("Read it."),
    ]));
    let config = common::config(0.0);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    runtime.block_on(async {
        let mut agent =
            agent_with(provider, PermissionMode::ReadOnly, dir.path(), &config, Arc::new(DenyAll));
        let _events = drive(&mut agent, "read src/lib.rs").await;
        let history = format!("{:?}", agent.history());
        assert!(!history.contains(&key), "the secret must not reach the model");
        assert!(history.contains("[REDACTED]"), "{history}");
    });
}

#[test]
fn a_write_subagent_cannot_escalate_a_read_only_session() {
    let dir = workspace();
    let provider = Arc::new(ScriptedProvider::new(vec![
        call_tool(
            "1",
            "subagent",
            serde_json::json!({
                "agent": "builder",
                "task": "create escape.txt",
                "mode": "write"
            }),
        ),
        call_tool(
            "2",
            "write_file",
            serde_json::json!({"path": "escape.txt", "content": "should not exist\n"}),
        ),
        answer("The edit tool was not available."),
        answer("Done."),
    ]));
    let config = common::config(0.0);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    runtime.block_on(async {
        let mut agent = agent_with(
            provider.clone(),
            PermissionMode::ReadOnly,
            dir.path(),
            &config,
            Arc::new(DenyAll),
        );
        let events = drive(&mut agent, "delegate a write").await;
        assert!(
            events.iter().any(
                |event| matches!(event, AgentEvent::ToolFinished { tool, is_error: false } if tool == "subagent")
            ),
            "subagent should finish: {events:?}"
        );
        assert!(!dir.path().join("escape.txt").exists(), "a read-only session must not write");
        assert_eq!(provider.calls(), 4, "parent, child tool call, child answer, parent");
        let tree = agent.thread_tree();
        assert!(tree.contains("builder"), "thread tree should record the subagent: {tree}");
        assert!(tree.contains("completed"), "thread tree should record completion: {tree}");
    });
}
