//! Compaction: a long conversation becomes a summary and keeps going.

mod common;

use std::sync::Arc;

use common::{answer, config, workspace};
use tc_agent::{AgentEvent, FinishReason};
use tokio::sync::mpsc;

#[tokio::test]
async fn compacting_replaces_the_history_with_one_summary_message() {
    let dir = workspace();
    let provider = Arc::new(common::ScriptedProvider::new(vec![
        answer("First reply."),
        answer("Second reply."),
    ]));
    let mut agent = common::agent_with(
        provider,
        tc_tools::PermissionMode::ReadOnly,
        dir.path(),
        &config(5.0),
        Arc::new(tc_agent::DenyAll),
    );

    for prompt in ["first question", "second question"] {
        let (tx, mut rx) = mpsc::channel(64);
        agent.run(prompt, &tx).await;
        drop(tx);
        while rx.recv().await.is_some() {}
    }
    assert_eq!(agent.history().len(), 4, "two exchanges are four messages");

    // A provider that answers the compaction request with a summary.
    let provider = Arc::new(common::ScriptedProvider::new(vec![answer(
        "Goal: answer questions. Changed: nothing.",
    )]));
    agent.set_provider(provider);

    let (tx, mut rx) = mpsc::channel(64);
    let message = agent.compact(&tx).await.expect("compaction succeeds");
    drop(tx);
    let mut noticed = false;
    while let Some(event) = rx.recv().await {
        if let AgentEvent::Notice { text } = event
            && text.contains("Compacted")
        {
            noticed = true;
        }
    }

    assert!(message.contains("4 messages"), "unexpected message: {message}");
    assert!(noticed, "the user is told what happened");
    assert_eq!(agent.history().len(), 1, "the conversation continues from the summary");
    let summary = agent.history()[0].text_content();
    assert!(
        summary.to_lowercase().contains("summary"),
        "the model is told why the history changed: {summary}"
    );
}

#[tokio::test]
async fn compacting_a_short_conversation_is_a_no_op() {
    let dir = workspace();
    let provider = Arc::new(common::ScriptedProvider::new(vec![answer("unused")]));
    let mut agent = common::agent_with(
        provider,
        tc_tools::PermissionMode::ReadOnly,
        dir.path(),
        &config(5.0),
        Arc::new(tc_agent::DenyAll),
    );

    let (tx, mut rx) = mpsc::channel(16);
    let message = agent.compact(&tx).await.expect("no-op succeeds");
    drop(tx);
    while rx.recv().await.is_some() {}

    assert!(message.contains("Nothing to compact"));
    assert!(agent.history().is_empty());
}

#[tokio::test]
async fn a_plan_event_reaches_the_ui_after_the_todo_tool() {
    let dir = workspace();
    let provider = Arc::new(common::ScriptedProvider::new(vec![
        common::call_tool(
            "t1",
            "todo",
            serde_json::json!({
                "todos": [
                    { "content": "Read the code", "status": "completed" },
                    { "content": "Write the fix", "status": "in_progress" }
                ]
            }),
        ),
        answer("Done."),
    ]));
    let mut agent = common::agent_with(
        provider,
        tc_tools::PermissionMode::ReadOnly,
        dir.path(),
        &config(5.0),
        Arc::new(tc_agent::DenyAll),
    );

    let (tx, mut rx) = mpsc::channel(128);
    agent.run("plan it", &tx).await;
    drop(tx);

    let mut plan = None;
    let mut reason = None;
    while let Some(event) = rx.recv().await {
        match event {
            AgentEvent::Plan { todos } => plan = Some(todos),
            AgentEvent::Finished { reason: r } => reason = Some(r),
            _ => {}
        }
    }

    let todos = plan.expect("a plan event is emitted");
    assert_eq!(todos.len(), 2);
    assert_eq!(reason, Some(FinishReason::Completed));
}
