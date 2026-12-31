//! The agent's visible plan.
//!
//! A multi-step task is easier to trust when the steps are written down before
//! they are carried out. The `todo` tool lets the model keep one checklist for
//! the session; the harness stores it on the [`crate::ToolContext`]
//! and reports it to the UI as an [`AgentEvent::Plan`](tc_core) equivalent, so the
//! user sees what is done, what is running and what is left.
//!
//! The list is plan state, not project data: it is never written to the
//! workspace and never needs an approval prompt.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::{Tool, ToolContext, ToolError};

/// Maximum number of items one plan may hold.
const MAX_ITEMS: usize = 100;
/// Maximum length of one item's text, in characters.
const MAX_CONTENT_CHARS: usize = 400;

/// Where one item of the plan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    /// Not started.
    Pending,
    /// Being worked on now.
    InProgress,
    /// Done.
    Completed,
    /// Dropped on purpose.
    Cancelled,
}

impl TodoStatus {
    /// Parses the status names the model is given.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().replace('-', "_").as_str() {
            "pending" => Some(Self::Pending),
            "in_progress" | "inprogress" | "active" => Some(Self::InProgress),
            "completed" | "complete" | "done" => Some(Self::Completed),
            "cancelled" | "canceled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// The name used in the schema and in output.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }

    /// A shape marker, so state survives a monochrome terminal.
    #[must_use]
    pub const fn marker(self) -> &'static str {
        match self {
            Self::Pending => "○",
            Self::InProgress => "◐",
            Self::Completed => "●",
            Self::Cancelled => "✕",
        }
    }
}

/// One item of the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    /// What the step is, in a few words.
    pub content: String,
    /// Where it stands.
    pub status: TodoStatus,
}

/// Lets the model write down and update its plan for a multi-step task.
#[derive(Debug)]
pub struct TodoWrite;

#[async_trait::async_trait]
impl Tool for TodoWrite {
    fn name(&self) -> &'static str {
        "todo"
    }

    fn description(&self) -> &'static str {
        "Record or update a short plan for a multi-step task. Send the whole list \
         every time: each item has `content` and `status` (pending, in_progress, \
         completed, cancelled). Keep exactly one item in_progress. Skip it for \
         single-step tasks."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "todos": {
                    "type": "array",
                    "description": "The complete updated plan",
                    "maxItems": MAX_ITEMS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "content": { "type": "string", "description": "Brief step description" },
                            "status": {
                                "type": "string",
                                "enum": ["pending", "in_progress", "completed", "cancelled"],
                            },
                        },
                        "required": ["content", "status"],
                    },
                },
            },
            "required": ["todos"],
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let raw = input.get("todos").and_then(serde_json::Value::as_array).ok_or_else(|| {
            ToolError::InvalidInput {
                tool: self.name().to_owned(),
                detail: "missing required array argument `todos`".to_owned(),
            }
        })?;

        if raw.len() > MAX_ITEMS {
            return Err(ToolError::InvalidInput {
                tool: self.name().to_owned(),
                detail: format!("a plan may hold at most {MAX_ITEMS} items, got {}", raw.len()),
            });
        }

        let mut todos = Vec::with_capacity(raw.len());
        for (index, entry) in raw.iter().enumerate() {
            let content = entry
                .get("content")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            if content.is_empty() {
                return Err(ToolError::InvalidInput {
                    tool: self.name().to_owned(),
                    detail: format!("`todos[{index}].content` must not be empty"),
                });
            }
            if content.chars().count() > MAX_CONTENT_CHARS {
                return Err(ToolError::InvalidInput {
                    tool: self.name().to_owned(),
                    detail: format!(
                        "`todos[{index}].content` is longer than {MAX_CONTENT_CHARS} characters"
                    ),
                });
            }
            let status_text =
                entry.get("status").and_then(serde_json::Value::as_str).unwrap_or("pending");
            let status = TodoStatus::parse(status_text).ok_or_else(|| ToolError::InvalidInput {
                tool: self.name().to_owned(),
                detail: format!(
                    "`todos[{index}].status` is `{status_text}` — use pending, in_progress, \
                     completed or cancelled"
                ),
            })?;
            todos.push(TodoItem { content, status });
        }

        let summary = summarise(&todos);
        ctx.set_todos(todos);
        Ok(summary)
    }
}

/// Renders the plan and a one-line progress summary.
#[must_use]
pub fn summarise(todos: &[TodoItem]) -> String {
    if todos.is_empty() {
        return "Plan cleared.".to_owned();
    }

    let count = |status: TodoStatus| todos.iter().filter(|item| item.status == status).count();
    let total = todos.len();
    let done = count(TodoStatus::Completed);
    let mut head = format!("Plan updated: {done}/{total} completed");
    for status in [TodoStatus::InProgress, TodoStatus::Pending, TodoStatus::Cancelled] {
        let n = count(status);
        if n > 0 {
            let _ = write!(head, ", {n} {}", status.label().replace('_', " "));
        }
    }

    let mut out = format!("{head}\n");
    for item in todos {
        let _ = writeln!(out, "  {} {}", item.status.marker(), item.content);
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_plan_is_stored_on_the_context_and_summarised() {
        let ctx = ToolContext::new(".");
        let output = TodoWrite
            .run(
                serde_json::json!({
                    "todos": [
                        { "content": "Read the code", "status": "completed" },
                        { "content": "Write the fix", "status": "in_progress" },
                        { "content": "Run the tests", "status": "pending" }
                    ]
                }),
                &ctx,
            )
            .await
            .expect("valid plan");

        assert!(output.contains("1/3 completed"));
        assert!(output.contains("1 in progress"));
        assert!(output.contains("● Read the code"));
        assert_eq!(ctx.todos().len(), 3);
        assert_eq!(ctx.todos()[1].status, TodoStatus::InProgress);
    }

    #[tokio::test]
    async fn an_empty_plan_clears_the_list() {
        let ctx = ToolContext::new(".");
        TodoWrite
            .run(serde_json::json!({ "todos": [{ "content": "a", "status": "pending" }] }), &ctx)
            .await
            .expect("plan");
        let output =
            TodoWrite.run(serde_json::json!({ "todos": [] }), &ctx).await.expect("empty plan");
        assert!(output.contains("cleared"));
        assert!(ctx.todos().is_empty());
    }

    #[tokio::test]
    async fn an_unknown_status_is_refused_with_the_valid_names() {
        let ctx = ToolContext::new(".");
        let err = TodoWrite
            .run(serde_json::json!({ "todos": [{ "content": "a", "status": "almost" }] }), &ctx)
            .await
            .expect_err("bad status");
        assert!(err.to_string().contains("in_progress"));
    }

    #[tokio::test]
    async fn empty_content_is_refused() {
        let ctx = ToolContext::new(".");
        let err = TodoWrite
            .run(serde_json::json!({ "todos": [{ "content": "  ", "status": "pending" }] }), &ctx)
            .await
            .expect_err("empty item");
        assert!(err.to_string().contains("todos[0]"));
    }

    #[test]
    fn statuses_round_trip_through_their_names() {
        for status in [
            TodoStatus::Pending,
            TodoStatus::InProgress,
            TodoStatus::Completed,
            TodoStatus::Cancelled,
        ] {
            assert_eq!(TodoStatus::parse(status.label()), Some(status));
            assert_ne!(status.marker(), "");
        }
    }
}
