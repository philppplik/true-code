//! Persistent thread and subagent management.
//!
//! Every session has a root thread. Subagents are children of the thread that
//! spawned them, and can have children of their own up to a caller-supplied
//! depth limit. Threads exchange task, result, question and answer messages,
//! which makes it possible for subagents to talk to each other while the
//! orchestrator always gets each result back.
//!
//! The registry for one session is stored as JSON under
//! `.truecode/threads/<root-id>.json`. Writes are best effort: a failure to
//! persist is logged and surfaced by methods that return a result, but it never
//! panics or stops a running session.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

/// Directory under `.truecode/` holding persisted thread registries.
pub const THREADS_DIR: &str = "threads";

/// Maximum characters kept for tasks, context and results.
const MAX_TEXT_CHARS: usize = 16_000;

/// Maximum characters kept for one thread message.
const MAX_MESSAGE_CHARS: usize = 8_000;

/// Maximum characters shown from a result or error in the tree view.
const MAX_TREE_SUMMARY_CHARS: usize = 100;

/// Longest sanitized root id used as a file name.
const MAX_ID_CHARS: usize = 80;

/// Lifecycle state of one thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThreadStatus {
    /// Created but not started yet.
    Pending,
    /// Currently working.
    Running,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed,
    /// Stopped before finishing.
    Cancelled,
}

impl ThreadStatus {
    /// Short lowercase label used in CLI and tree output.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One thread in the tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadNode {
    /// Short unique id within the root registry, e.g. `t1`.
    pub id: String,
    /// Parent thread id, or `None` for the root thread.
    pub parent: Option<String>,
    /// Root thread id of the registry this node belongs to.
    pub root: String,
    /// Short human-readable title.
    pub title: String,
    /// Agent name, e.g. `explore`, `builder` or `orchestrator`.
    pub agent: String,
    /// Nesting depth; the root thread has depth 0.
    pub depth: usize,
    /// Current lifecycle state.
    pub status: ThreadStatus,
    /// Requested capability mode, e.g. `read-only`, `write`, `full` or `orchestrator`.
    pub mode: String,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Last update timestamp in milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
    /// Task description this thread was asked to do.
    pub task: String,
    /// Context inherited from the parent or provided by the caller.
    pub context: String,
    /// Final result when the thread completed.
    pub result: Option<String>,
    /// Error text when the thread failed.
    pub error: Option<String>,
    /// Direct child thread ids in creation order.
    pub children: Vec<String>,
    /// Cost attributed to this thread in USD.
    pub cost_usd: f64,
    /// Tokens attributed to this thread.
    pub tokens: u64,
}

/// One message between threads, or from the user/system into a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMessage {
    /// Sequential message id within the root registry.
    pub id: u64,
    /// Sender thread id, or `user` / `system`.
    pub from: String,
    /// Recipient thread id.
    pub to: String,
    /// Message kind, e.g. `task`, `result`, `message`, `question`, `answer` or `note`.
    pub kind: String,
    /// Message body.
    pub content: String,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// Whether the recipient has drained this message.
    pub read: bool,
}

/// Persisted state for one root thread tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadRegistry {
    /// Root thread id.
    pub root_id: String,
    /// Next numeric suffix for spawned thread ids.
    pub next_thread: u64,
    /// Next message id.
    pub next_message: u64,
    /// Thread nodes by id.
    pub nodes: BTreeMap<String, ThreadNode>,
    /// All messages in insertion order.
    pub messages: Vec<ThreadMessage>,
}

/// In-memory and on-disk thread runtime shared by the main agent and subagents.
#[derive(Debug)]
pub struct ThreadRuntime {
    root: PathBuf,
    file: PathBuf,
    registry: Mutex<ThreadRegistry>,
}

impl ThreadRuntime {
    /// Creates a new registry with a root thread and persists it best effort.
    ///
    /// `root_id` is sanitized into a safe file name. A failure to write the
    /// initial file is logged and does not stop the session.
    #[must_use]
    pub fn new(project_root: &Path, root_id: &str, title: &str) -> Arc<Self> {
        let id = sanitize_id(root_id);
        let now = now_ms();
        let title = if title.trim().is_empty() { "session" } else { title.trim() };
        let root = project_root.to_path_buf();
        let file = registry_file(&root, &id);
        let node = ThreadNode {
            id: id.clone(),
            parent: None,
            root: id.clone(),
            title: clip(title, 200),
            agent: "orchestrator".to_owned(),
            depth: 0,
            status: ThreadStatus::Running,
            mode: "orchestrator".to_owned(),
            created_at_ms: now,
            updated_at_ms: now,
            task: clip(title, MAX_TEXT_CHARS),
            context: String::new(),
            result: None,
            error: None,
            children: Vec::new(),
            cost_usd: 0.0,
            tokens: 0,
        };
        let mut nodes = BTreeMap::new();
        nodes.insert(id.clone(), node);
        let registry = ThreadRegistry {
            root_id: id,
            next_thread: 1,
            next_message: 1,
            nodes,
            messages: Vec::new(),
        };
        if let Err(err) = save_registry(&file, &registry) {
            tracing::warn!(path = %file.display(), error = %err, "could not persist new thread registry");
        }
        Arc::new(Self { root, file, registry: Mutex::new(registry) })
    }

    /// Project root this runtime belongs to.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Sanitized root thread id.
    #[must_use]
    pub fn root_id(&self) -> String {
        self.registry
            .lock()
            .map_or_else(|_| "session".to_owned(), |registry| registry.root_id.clone())
    }

    /// Lock helper with a clear message when the lock was poisoned.
    fn lock(&self) -> Result<MutexGuard<'_, ThreadRegistry>, String> {
        self.registry.lock().map_err(|_| "the thread registry lock was poisoned".to_owned())
    }

    /// Spawns a child thread below `parent`.
    ///
    /// Rejects unknown parents and depths deeper than `max_depth`. The new
    /// thread starts as [`ThreadStatus::Pending`]; call [`Self::mark_running`]
    /// when its work actually starts.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        &self,
        parent: &str,
        agent: &str,
        title: &str,
        task: &str,
        mode: &str,
        context: &str,
        max_depth: usize,
    ) -> Result<String, String> {
        let mut registry = self.lock()?;
        let parent_node = registry
            .nodes
            .get(parent)
            .ok_or_else(|| format!("Unknown parent thread `{parent}`."))?
            .clone();
        let depth = parent_node.depth.saturating_add(1);
        if depth > max_depth {
            return Err(format!(
                "Maximum subagent thread depth {max_depth} reached; thread `{parent}` is already at depth {}.",
                parent_node.depth
            ));
        }
        let mut number = registry.next_thread.max(1);
        let id = loop {
            let candidate = format!("t{number}");
            number += 1;
            if !registry.nodes.contains_key(&candidate) {
                break candidate;
            }
        };
        registry.next_thread = number;
        let now = now_ms();
        let agent = agent.trim();
        let agent = if agent.is_empty() { "subagent" } else { agent };
        let title = title.trim();
        let title = if title.is_empty() { agent } else { title };
        let mode = mode.trim();
        let mode = if mode.is_empty() { "read-only" } else { mode };
        let node = ThreadNode {
            id: id.clone(),
            parent: Some(parent_node.id.clone()),
            root: registry.root_id.clone(),
            title: clip(title, 200),
            agent: clip(agent, 80),
            depth,
            status: ThreadStatus::Pending,
            mode: clip(mode, 40),
            created_at_ms: now,
            updated_at_ms: now,
            task: clip(task, MAX_TEXT_CHARS),
            context: clip(context, MAX_TEXT_CHARS),
            result: None,
            error: None,
            children: Vec::new(),
            cost_usd: 0.0,
            tokens: 0,
        };
        if let Some(parent) = registry.nodes.get_mut(&parent_node.id) {
            parent.children.push(id.clone());
            parent.updated_at_ms = now;
        }
        registry.nodes.insert(id.clone(), node);
        save_registry(&self.file, &registry)?;
        Ok(id)
    }

    /// Reopens an existing thread for another task.
    ///
    /// Sets the status to running, clears the previous result and error, and
    /// records the new task as a message from the user.
    pub fn resume(&self, id: &str, task: &str) -> Result<(), String> {
        let mut registry = self.lock()?;
        if !registry.nodes.contains_key(id) {
            return Err(format!("Unknown thread `{id}`."));
        }
        let now = now_ms();
        let message_id = registry.next_message.max(1);
        registry.next_message = message_id + 1;
        let message = ThreadMessage {
            id: message_id,
            from: "user".to_owned(),
            to: id.to_owned(),
            kind: "task".to_owned(),
            content: clip(task, MAX_MESSAGE_CHARS),
            at_ms: now,
            read: false,
        };
        registry.messages.push(message);
        let Some(node) = registry.nodes.get_mut(id) else {
            return Err(format!("Unknown thread `{id}`."));
        };
        node.status = ThreadStatus::Running;
        node.result = None;
        node.error = None;
        node.task = clip(task, MAX_TEXT_CHARS);
        node.updated_at_ms = now;
        save_registry(&self.file, &registry)
    }

    /// Marks a thread as running.
    pub fn mark_running(&self, id: &str) -> Result<(), String> {
        self.update_status(id, ThreadStatus::Running)
    }

    /// Marks a thread as completed and stores its result and usage.
    pub fn complete(
        &self,
        id: &str,
        result: &str,
        cost_usd: f64,
        tokens: u64,
    ) -> Result<(), String> {
        let mut registry = self.lock()?;
        let now = now_ms();
        let Some(node) = registry.nodes.get_mut(id) else {
            return Err(format!("Unknown thread `{id}`."));
        };
        node.status = ThreadStatus::Completed;
        node.result = Some(clip(result, MAX_TEXT_CHARS));
        node.error = None;
        node.cost_usd = if cost_usd.is_finite() && cost_usd > 0.0 { cost_usd } else { 0.0 };
        node.tokens = tokens;
        node.updated_at_ms = now;
        save_registry(&self.file, &registry)
    }

    /// Marks a thread as failed and stores the error text.
    pub fn fail(&self, id: &str, error: &str) -> Result<(), String> {
        let mut registry = self.lock()?;
        let now = now_ms();
        let Some(node) = registry.nodes.get_mut(id) else {
            return Err(format!("Unknown thread `{id}`."));
        };
        node.status = ThreadStatus::Failed;
        node.error = Some(clip(error, MAX_TEXT_CHARS));
        node.updated_at_ms = now;
        save_registry(&self.file, &registry)
    }

    /// Marks a thread as cancelled.
    pub fn cancel(&self, id: &str) -> Result<(), String> {
        self.update_status(id, ThreadStatus::Cancelled)
    }

    fn update_status(&self, id: &str, status: ThreadStatus) -> Result<(), String> {
        let mut registry = self.lock()?;
        let now = now_ms();
        let Some(node) = registry.nodes.get_mut(id) else {
            return Err(format!("Unknown thread `{id}`."));
        };
        node.status = status;
        node.updated_at_ms = now;
        save_registry(&self.file, &registry)
    }

    /// Sends a message from one thread to another, to its parent, or to all
    /// peers.
    ///
    /// `to` may be `parent`, `broadcast`, or an existing thread id. A broadcast
    /// goes to the sender's parent and every sibling sharing that parent, never
    /// to the sender itself. Returns the delivered message copies.
    #[allow(clippy::too_many_lines)]
    pub fn send(
        &self,
        from: &str,
        to: &str,
        kind: &str,
        content: &str,
    ) -> Result<Vec<ThreadMessage>, String> {
        let mut registry = self.lock()?;
        let to = to.trim();
        let from = from.trim();
        if from.is_empty() {
            return Err("A thread message needs a sender.".to_owned());
        }
        let known_sender = matches!(from, "user" | "system") || registry.nodes.contains_key(from);
        if !known_sender {
            return Err(format!("Unknown sender thread `{from}`."));
        }

        let targets: Vec<String> = match to {
            "parent" => {
                let Some(node) = registry.nodes.get(from) else {
                    return Err(format!("Thread `{from}` has no parent."));
                };
                let Some(parent) = node.parent.clone() else {
                    return Err(format!("Thread `{from}` has no parent."));
                };
                vec![parent]
            }
            "broadcast" => {
                let Some(node) = registry.nodes.get(from) else {
                    return Err("Only a thread can broadcast a message.".to_owned());
                };
                let mut targets = Vec::new();
                if let Some(parent_id) = &node.parent {
                    targets.push(parent_id.clone());
                    if let Some(parent) = registry.nodes.get(parent_id) {
                        for sibling in &parent.children {
                            if sibling != from && sibling != parent_id && !targets.contains(sibling)
                            {
                                targets.push(sibling.clone());
                            }
                        }
                    }
                }
                if targets.is_empty() {
                    return Err("There are no peer threads to broadcast to.".to_owned());
                }
                targets
            }
            _ => {
                if !registry.nodes.contains_key(to) {
                    return Err(format!("Unknown recipient thread `{to}`."));
                }
                if to == from {
                    return Err("Cannot send a message to the same thread.".to_owned());
                }
                vec![to.to_owned()]
            }
        };

        let kind = kind.trim();
        let kind = if kind.is_empty() { "message" } else { kind };
        let content = clip(content, MAX_MESSAGE_CHARS);
        let now = now_ms();
        let mut delivered = Vec::with_capacity(targets.len());
        for target in targets {
            let message_id = registry.next_message.max(1);
            registry.next_message = message_id + 1;
            let message = ThreadMessage {
                id: message_id,
                from: from.to_owned(),
                to: target,
                kind: clip(kind, 40),
                content: content.clone(),
                at_ms: now,
                read: false,
            };
            registry.messages.push(message.clone());
            delivered.push(message);
        }
        save_registry(&self.file, &registry)?;
        Ok(delivered)
    }

    /// Returns messages addressed to `thread_id`, optionally including read ones.
    pub fn inbox(&self, thread_id: &str, include_read: bool) -> Result<Vec<ThreadMessage>, String> {
        let registry = self.lock()?;
        if !registry.nodes.contains_key(thread_id) {
            return Err(format!("Unknown thread `{thread_id}`."));
        }
        Ok(registry
            .messages
            .iter()
            .filter(|message| message.to == thread_id && (include_read || !message.read))
            .cloned()
            .collect())
    }

    /// Returns unread messages for `thread_id` and marks them as read.
    pub fn drain_unread(&self, thread_id: &str) -> Result<Vec<ThreadMessage>, String> {
        let mut registry = self.lock()?;
        if !registry.nodes.contains_key(thread_id) {
            return Err(format!("Unknown thread `{thread_id}`."));
        }
        let mut unread = Vec::new();
        let mut changed = false;
        for message in &mut registry.messages {
            if message.to == thread_id && !message.read {
                message.read = true;
                unread.push(message.clone());
                changed = true;
            }
        }
        if changed {
            save_registry(&self.file, &registry)?;
        }
        Ok(unread)
    }

    /// Looks up one thread node.
    #[must_use]
    pub fn node(&self, id: &str) -> Option<ThreadNode> {
        self.registry.lock().ok().and_then(|registry| registry.nodes.get(id).cloned())
    }

    /// Returns all thread nodes ordered by id.
    #[must_use]
    pub fn nodes(&self) -> Vec<ThreadNode> {
        self.registry
            .lock()
            .map_or_else(|_| Vec::new(), |registry| registry.nodes.values().cloned().collect())
    }

    /// Renders the whole tree starting at the root thread.
    #[must_use]
    pub fn tree(&self) -> String {
        let Ok(registry) = self.lock() else {
            return "Thread registry is unavailable.".to_owned();
        };
        render_tree(&registry, &registry.root_id)
    }

    /// Renders the subtree that starts at `id`.
    #[must_use]
    pub fn tree_from(&self, id: &str) -> String {
        let Ok(registry) = self.lock() else {
            return "Thread registry is unavailable.".to_owned();
        };
        render_tree(&registry, id)
    }

    /// Persists the current registry to disk.
    pub fn save(&self) -> Result<(), String> {
        let registry = self.lock()?;
        save_registry(&self.file, &registry)
    }

    /// Serializes the current registry as pretty JSON.
    pub fn to_json(&self) -> Result<String, String> {
        let registry = self.lock()?;
        serde_json::to_string_pretty(&*registry)
            .map_err(|err| format!("Cannot encode thread registry: {err}"))
    }

    /// Loads a runtime from `.truecode/threads/<root-id>.json`, if present.
    #[must_use]
    pub fn load(project_root: &Path, root_id: &str) -> Option<Arc<Self>> {
        let id = sanitize_id(root_id);
        let root = project_root.to_path_buf();
        let file = registry_file(&root, &id);
        let registry = load_file(&file)?;
        Some(Arc::new(Self { root, file, registry: Mutex::new(registry) }))
    }

    /// Loads the most recently modified valid registry under the project.
    #[must_use]
    pub fn latest(project_root: &Path) -> Option<Arc<Self>> {
        let dir = project_root.join(tc_config::PROJECT_DIR).join(THREADS_DIR);
        let entries = std::fs::read_dir(&dir).ok()?;
        let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("json")
            })
            .map(|path| {
                let modified = path
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                (modified, path)
            })
            .collect();
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        for (_, file) in candidates {
            if let Some(registry) = load_file(&file) {
                return Some(Arc::new(Self {
                    root: project_root.to_path_buf(),
                    file,
                    registry: Mutex::new(registry),
                }));
            }
        }
        None
    }

    /// Renders the newest thread tree, or a short message when none exists.
    #[must_use]
    pub fn latest_tree(project_root: &Path) -> String {
        Self::latest(project_root).map_or_else(
            || "No subagent threads recorded yet.".to_owned(),
            |runtime| runtime.tree(),
        )
    }
}

/// Loads a registry from an explicit file path.
#[must_use]
pub fn load_file(path: &Path) -> Option<ThreadRegistry> {
    let raw = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<ThreadRegistry>(&raw) {
        Ok(registry) => Some(registry),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "could not parse thread registry");
            None
        }
    }
}

fn registry_file(project_root: &Path, sanitized_id: &str) -> PathBuf {
    project_root.join(tc_config::PROJECT_DIR).join(THREADS_DIR).join(format!("{sanitized_id}.json"))
}

fn save_registry(path: &Path, registry: &ThreadRegistry) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| {
            format!("Cannot create thread directory `{}`: {err}", parent.display())
        })?;
    }
    let json = serde_json::to_string_pretty(registry)
        .map_err(|err| format!("Cannot encode thread registry: {err}"))?;
    let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or("threads.json");
    let temp = path.with_file_name(format!(".{file_name}.tmp"));
    std::fs::write(&temp, json.as_bytes())
        .map_err(|err| format!("Cannot write `{}`: {err}", temp.display()))?;
    if std::fs::rename(&temp, path).is_ok() {
        return Ok(());
    }
    // On Windows renaming over an existing file can fail. Remove the target
    // once and retry; fall back to a direct write if that fails.
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    if std::fs::rename(&temp, path).is_ok() {
        return Ok(());
    }
    let _ = std::fs::remove_file(&temp);
    std::fs::write(path, json.as_bytes())
        .map_err(|err| format!("Cannot write `{}`: {err}", path.display()))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Turns an arbitrary root id into a safe file stem.
fn sanitize_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('-');
        }
        if out.chars().count() >= MAX_ID_CHARS {
            break;
        }
    }
    let trimmed = out.trim_matches(['.', '-']);
    if trimmed.is_empty() {
        return "session".to_owned();
    }
    let upper = trimmed.to_ascii_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit());
    if reserved { format!("session-{trimmed}") } else { trimmed.to_owned() }
}

/// Clips text to `limit` characters on a character boundary with a marker.
fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let kept: String = text.chars().take(limit.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// Collapses whitespace so a tree line stays on one line.
fn one_line(text: &str, limit: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&collapsed, limit)
}

fn render_tree(registry: &ThreadRegistry, start: &str) -> String {
    if !registry.nodes.contains_key(start) {
        return format!("Unknown thread `{start}`.");
    }
    let mut out = String::new();
    let mut visited = BTreeSet::new();
    render_node(registry, start, 0, &mut visited, &mut out);
    out.trim_end().to_owned()
}

fn render_node(
    registry: &ThreadRegistry,
    id: &str,
    depth: usize,
    visited: &mut BTreeSet<String>,
    out: &mut String,
) {
    let indent = "  ".repeat(depth);
    let prefix = if depth == 0 { "" } else { "- " };
    if !visited.insert(id.to_owned()) {
        let _ = writeln!(out, "{indent}{prefix}{id} [cycle]");
        return;
    }
    let Some(node) = registry.nodes.get(id) else {
        let _ = writeln!(out, "{indent}{prefix}{id} [missing]");
        return;
    };
    let unread =
        registry.messages.iter().filter(|message| message.to == node.id && !message.read).count();
    let _ = write!(
        out,
        "{indent}{prefix}{} [{}] {} ({}): {}",
        node.id,
        node.status.label(),
        node.agent,
        node.mode,
        one_line(&node.title, 120)
    );
    if node.cost_usd > 0.0 {
        let _ = write!(out, " (${:.4})", node.cost_usd);
    }
    if node.tokens > 0 {
        let _ = write!(out, " [{} tokens]", node.tokens);
    }
    if unread > 0 {
        let _ = write!(out, " [{unread} unread]");
    }
    if let Some(error) = &node.error {
        let _ = write!(out, " ! {}", one_line(error, MAX_TREE_SUMMARY_CHARS));
    } else if let Some(result) = &node.result {
        let _ = write!(out, " -> {}", one_line(result, MAX_TREE_SUMMARY_CHARS));
    }
    out.push('\n');
    for child in &node.children {
        render_node(registry, child, depth + 1, visited, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> (tempfile::TempDir, Arc<ThreadRuntime>) {
        let dir = tempfile::tempdir().expect("temp dir");
        let runtime = ThreadRuntime::new(dir.path(), "Root Session", "Fix the bug");
        (dir, runtime)
    }

    #[test]
    fn a_root_node_is_created_with_a_sanitized_id_and_persisted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let runtime = ThreadRuntime::new(dir.path(), "my root/../id", "Fix the build");

        assert_eq!(runtime.root_id(), "my-root-..-id");
        let node = runtime.node("my-root-..-id").expect("root node");
        assert_eq!(node.parent, None);
        assert_eq!(node.depth, 0);
        assert_eq!(node.agent, "orchestrator");
        assert_eq!(node.mode, "orchestrator");
        assert_eq!(node.status, ThreadStatus::Running);
        assert_eq!(node.title, "Fix the build");
        assert!(
            dir.path()
                .join(tc_config::PROJECT_DIR)
                .join(THREADS_DIR)
                .join("my-root-..-id.json")
                .exists()
        );
    }

    #[test]
    fn empty_or_reserved_ids_fall_back_to_safe_names() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(ThreadRuntime::new(dir.path(), "///", "a").root_id(), "session");
        assert_eq!(ThreadRuntime::new(dir.path(), "...", "b").root_id(), "session");
        assert_eq!(ThreadRuntime::new(dir.path(), "CON", "c").root_id(), "session-CON");
    }

    #[test]
    fn nesting_respects_the_maximum_depth() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        let first = runtime
            .spawn(&root, "explore", "Search", "Find auth", "read-only", "", 2)
            .expect("first child");
        let second = runtime
            .spawn(&first, "reviewer", "Review", "Check it", "read-only", "ctx", 2)
            .expect("nested child");
        let third = runtime.spawn(&second, "explore", "Too deep", "Nope", "read-only", "", 2);
        assert!(third.is_err(), "depth 3 must be rejected when max_depth is 2");

        let node = runtime.node(&first).expect("first");
        assert_eq!(node.depth, 1);
        assert_eq!(node.status, ThreadStatus::Pending);
        assert_eq!(runtime.node(&second).expect("second").depth, 2);
        assert_eq!(runtime.node(&root).expect("root").children, vec![first]);
    }

    #[test]
    fn spawning_under_an_unknown_parent_is_an_error() {
        let (_dir, runtime) = runtime();
        let result = runtime.spawn("missing", "explore", "T", "Task", "read-only", "", 3);
        assert!(result.is_err());
    }

    #[test]
    fn status_transitions_store_result_error_usage_and_clear_on_resume() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        let id =
            runtime.spawn(&root, "builder", "Build", "Write code", "write", "", 3).expect("spawn");
        runtime.mark_running(&id).expect("running");
        assert_eq!(runtime.node(&id).expect("node").status, ThreadStatus::Running);
        runtime.complete(&id, "Done", 0.12, 321).expect("complete");
        let node = runtime.node(&id).expect("node");
        assert_eq!(node.status, ThreadStatus::Completed);
        assert_eq!(node.result.as_deref(), Some("Done"));
        assert_eq!(node.tokens, 321);
        assert!((node.cost_usd - 0.12).abs() < 1e-9);

        runtime.resume(&id, "Follow-up task").expect("resume");
        let node = runtime.node(&id).expect("node");
        assert_eq!(node.status, ThreadStatus::Running);
        assert_eq!(node.result, None);
        assert_eq!(node.task, "Follow-up task");
        let unread = runtime.inbox(&id, false).expect("inbox");
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].kind, "task");
        assert_eq!(unread[0].from, "user");

        runtime.fail(&id, "Broke the build").expect("fail");
        assert_eq!(runtime.node(&id).expect("node").status, ThreadStatus::Failed);
        assert_eq!(runtime.node(&id).expect("node").error.as_deref(), Some("Broke the build"));
        runtime.cancel(&id).expect("cancel");
        assert_eq!(runtime.node(&id).expect("node").status, ThreadStatus::Cancelled);
        assert!(runtime.complete("missing", "x", 0.0, 0).is_err());
    }

    #[test]
    fn messages_reach_parent_siblings_and_inbox() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        let a = runtime.spawn(&root, "builder", "A", "Task A", "write", "", 3).expect("a");
        let b = runtime.spawn(&root, "tester", "B", "Task B", "write", "", 3).expect("b");

        let delivered = runtime.send(&a, "parent", "result", "Built A").expect("to parent");
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].to, root);
        assert_eq!(runtime.inbox(&root, false).expect("root inbox")[0].content, "Built A");

        runtime.send(&a, &b, "question", "Is B ready?").expect("direct");
        let inbox_b = runtime.inbox(&b, false).expect("b inbox");
        assert_eq!(inbox_b.len(), 1);
        assert_eq!(inbox_b[0].content, "Is B ready?");

        let drained = runtime.drain_unread(&b).expect("drain");
        assert_eq!(drained.len(), 1);
        assert!(drained[0].read);
        assert!(runtime.inbox(&b, false).expect("unread").is_empty());
        assert_eq!(runtime.inbox(&b, true).expect("all").len(), 1);

        let broadcast = runtime.send(&a, "broadcast", "note", "Status update").expect("broadcast");
        let targets: Vec<&str> = broadcast.iter().map(|message| message.to.as_str()).collect();
        assert!(targets.contains(&root.as_str()));
        assert!(targets.contains(&b.as_str()));
        assert!(!targets.contains(&a.as_str()));

        assert!(runtime.send(&a, &a, "note", "self").is_err());
        assert!(runtime.send(&a, "missing", "note", "x").is_err());
        assert!(runtime.send(&root, "parent", "note", "x").is_err());
    }

    #[test]
    fn registry_round_trips_through_disk_and_latest_finds_it() {
        let (dir, runtime) = runtime();
        let root = runtime.root_id();
        let child = runtime
            .spawn(&root, "explore", "Search", "Find code", "read-only", "ctx", 3)
            .expect("spawn");
        runtime.complete(&child, "Found it", 0.01, 50).expect("complete");
        runtime.send(&child, "parent", "result", "Found it").expect("send");

        let loaded = ThreadRuntime::load(dir.path(), "Root Session").expect("reload");
        assert_eq!(loaded.node(&child).expect("child").result.as_deref(), Some("Found it"));
        assert_eq!(loaded.inbox(&root, true).expect("inbox").len(), 1);
        assert_eq!(ThreadRuntime::latest(dir.path()).expect("latest").root_id(), root);
        assert!(ThreadRuntime::latest_tree(dir.path()).contains("t1 [completed]"));
    }

    #[test]
    fn missing_registries_and_unknown_threads_are_handled() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(ThreadRuntime::load(dir.path(), "nope").is_none());
        assert!(ThreadRuntime::latest(dir.path()).is_none());
        assert_eq!(ThreadRuntime::latest_tree(dir.path()), "No subagent threads recorded yet.");
        let (_dir, runtime) = runtime();
        assert_eq!(runtime.tree_from("missing"), "Unknown thread `missing`.");
        assert!(runtime.inbox("missing", false).is_err());
        assert!(runtime.send("missing", "parent", "note", "x").is_err());
    }

    #[test]
    fn the_tree_shows_nesting_outcomes_unread_counts_and_clipping() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        let first = runtime
            .spawn(&root, "builder", "Write code", "Write code", "write", "", 3)
            .expect("first");
        let second = runtime
            .spawn(&first, "tester", "Run tests", "Run tests", "write", "", 3)
            .expect("second");
        let long = "x".repeat(500);
        runtime.complete(&second, &long, 0.5, 1_000).expect("complete");
        runtime.send(&second, "parent", "result", "Tests pass").expect("send");

        let tree = runtime.tree();
        assert!(tree.contains("Root-Session [running] orchestrator (orchestrator): Fix the bug"));
        assert!(tree.contains("- t1 [pending] builder (write): Write code"));
        assert!(tree.contains("  - t2 [completed] tester (write): Run tests"));
        assert!(tree.contains("($0.5000)"), "tree should show cost: {tree}");
        assert!(tree.contains("1 unread"), "tree should show unread count: {tree}");
        assert!(!tree.contains(&long), "tree result must be clipped");
        assert!(runtime.tree_from(&first).contains("- t2"));
    }

    #[test]
    fn long_content_is_clipped_and_broadcast_needs_peers() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        let long = "y".repeat(MAX_TEXT_CHARS + 100);
        let child =
            runtime.spawn(&root, "explore", "Long", &long, "read-only", &long, 3).expect("spawn");
        let node = runtime.node(&child).expect("node");
        assert_eq!(node.task.chars().count(), MAX_TEXT_CHARS);
        assert_eq!(node.context.chars().count(), MAX_TEXT_CHARS);
        assert!(node.task.ends_with('…'));

        runtime.send(&root, &child, "note", &"z".repeat(MAX_MESSAGE_CHARS + 100)).expect("send");
        let messages = runtime.inbox(&child, true).expect("inbox");
        assert_eq!(messages[0].content.chars().count(), MAX_MESSAGE_CHARS);
        assert!(runtime.send(&root, "broadcast", "note", "alone").is_err());
    }

    #[test]
    fn json_export_contains_the_registry() {
        let (_dir, runtime) = runtime();
        let json = runtime.to_json().expect("json");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(parsed["root_id"], runtime.root_id());
        assert_eq!(parsed["next_thread"], 1);
    }
}
