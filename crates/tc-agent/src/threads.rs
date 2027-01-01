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
//!
//! # Persistence guarantees and limits
//!
//! * Every mutating operation serialises on an in-process mutex **and** a
//!   per-registry advisory lock file (`<registry>.lock`), then reloads the
//!   latest valid file before applying the change. Two runtimes or processes
//!   sharing a registry therefore cannot allocate the same thread id or
//!   silently overwrite each other's nodes and messages.
//! * Writes go to a unique temporary file first and replace the target by
//!   rename (with a safe move-aside fallback on Windows). The previous valid
//!   file is kept once as `<registry>.bak`.
//! * A corrupt registry is quarantined as `<registry>.corrupt-<timestamp>`
//!   (at most five kept) and the loader falls back to the last valid `.bak`.
//! * Registries are normalised on load and save: missing roots, orphaned or
//!   cyclic parents, duplicate child links and invalid messages are repaired,
//!   oversized text is clipped, message history is capped at
//!   `MAX_MESSAGES` (oldest read messages are dropped first), thread trees
//!   are capped at `MAX_NODES` nodes and `MAX_CHILDREN` direct children,
//!   and the encoded registry is kept under `MAX_REGISTRY_BYTES`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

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

/// Maximum message history kept in one registry. Oldest read messages are
/// dropped first; if the history is still too large, the oldest messages go.
const MAX_MESSAGES: usize = 500;

/// Maximum number of thread nodes in one registry.
const MAX_NODES: usize = 256;

/// Maximum direct child threads of one node when spawning.
const MAX_CHILDREN: usize = 64;

/// Maximum encoded registry size accepted on disk (2 MiB).
const MAX_REGISTRY_BYTES: usize = 2 * 1024 * 1024;

/// Maximum number of quarantined corrupt copies kept beside a registry.
const MAX_CORRUPT_BACKUPS: usize = 5;

/// How long a writer waits for the per-registry lock file.
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Lock files older than this are treated as left behind by a crashed writer.
const STALE_LOCK: Duration = Duration::from_secs(30);

/// Pause between attempts to take the registry lock.
const LOCK_RETRY: Duration = Duration::from_millis(5);

/// Monotonic part of temporary file names within this process.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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
    /// Optional token ceiling inherited from the parent's remaining budget.
    #[serde(default)]
    pub token_budget: Option<u64>,
    /// Optional cost ceiling in USD inherited from the parent's remaining budget.
    #[serde(default)]
    pub cost_budget_usd: Option<f64>,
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

/// Shared token and cost budget for one thread tree.
///
/// A zero token total or a non-positive cost total means that dimension is
/// unlimited. Child threads inherit a ceiling no larger than the parent's
/// remaining budget.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ThreadBudget {
    /// Total token ceiling for the tree; 0 means unlimited.
    pub total_tokens: u64,
    /// Total cost ceiling in USD for the tree; 0 means unlimited.
    pub total_cost_usd: f64,
}

/// Snapshot of the tree's budget use, returned by [`ThreadRuntime::budget_snapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BudgetSnapshot {
    /// Configured tree token ceiling; 0 means unlimited.
    pub total_tokens: u64,
    /// Tokens attributed to all threads in the tree.
    pub used_tokens: u64,
    /// Remaining tokens when a token ceiling is set.
    pub remaining_tokens: Option<u64>,
    /// Configured tree cost ceiling in USD; 0 means unlimited.
    pub total_cost_usd: f64,
    /// Cost attributed to all threads in the tree.
    pub used_cost_usd: f64,
    /// Remaining cost when a cost ceiling is set.
    pub remaining_cost_usd: Option<f64>,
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
    /// Optional shared budget for the whole tree (Labs: thread budgeter).
    #[serde(default)]
    pub budget: Option<ThreadBudget>,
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
            token_budget: None,
            cost_budget_usd: None,
        };
        let mut nodes = BTreeMap::new();
        nodes.insert(id.clone(), node);
        let registry = ThreadRegistry {
            root_id: id,
            next_thread: 1,
            next_message: 1,
            nodes,
            messages: Vec::new(),
            budget: None,
        };
        if let Err(err) = save_new_registry(&file, &registry) {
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

    /// Runs `mutate` against the newest on-disk registry while holding both the
    /// in-process mutex and the cross-process registry lock, then normalises and
    /// writes the result back atomically.
    fn with_locked_registry<T>(
        &self,
        mutate: impl FnOnce(&mut ThreadRegistry) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut registry = self.lock()?;
        let _file_lock = RegistryLock::acquire(&self.file)?;
        if (self.file.exists() || backup_path(&self.file).exists())
            && let Some(disk) = load_file_unlocked(&self.file)
        {
            *registry = disk;
        }
        let result = mutate(&mut registry)?;
        normalize_registry(&mut registry);
        save_registry_unlocked(&self.file, &registry)?;
        Ok(result)
    }

    /// Sets the shared token and cost budget for the tree (Labs: LAB-B01).
    ///
    /// A zero token total or a non-positive cost total leaves that dimension
    /// unlimited. Passing zero for both clears the budget and every inherited
    /// child ceiling. Existing child ceilings are clamped to what the parent has
    /// left so a child can never exceed its parent's remaining budget.
    pub fn set_budget(&self, total_tokens: u64, total_cost_usd: f64) -> Result<(), String> {
        let cost =
            if total_cost_usd.is_finite() && total_cost_usd > 0.0 { total_cost_usd } else { 0.0 };
        self.with_locked_registry(|registry| {
            if total_tokens == 0 && cost == 0.0 {
                registry.budget = None;
                for node in registry.nodes.values_mut() {
                    node.token_budget = None;
                    node.cost_budget_usd = None;
                }
                return Ok(());
            }
            registry.budget = Some(ThreadBudget { total_tokens, total_cost_usd: cost });
            let root_id = registry.root_id.clone();
            if let Some(root) = registry.nodes.get_mut(&root_id) {
                root.token_budget = (total_tokens > 0).then_some(total_tokens);
                root.cost_budget_usd = (cost > 0.0).then_some(cost);
            }
            reallocate_child_budgets(registry, &root_id);
            Ok(())
        })
    }

    /// Returns the tree budget, used tokens/cost and remaining amounts.
    #[must_use]
    pub fn budget_snapshot(&self) -> BudgetSnapshot {
        let Ok(registry) = self.registry.lock() else {
            return BudgetSnapshot::default();
        };
        let (used_tokens, used_cost_usd) = total_usage(&registry);
        let (total_tokens, total_cost_usd) =
            registry.budget.map_or((0, 0.0), |budget| (budget.total_tokens, budget.total_cost_usd));
        let remaining_tokens = (total_tokens > 0).then(|| total_tokens.saturating_sub(used_tokens));
        let remaining_cost_usd =
            (total_cost_usd > 0.0).then(|| (total_cost_usd - used_cost_usd).max(0.0));
        BudgetSnapshot {
            total_tokens,
            used_tokens,
            remaining_tokens,
            total_cost_usd,
            used_cost_usd,
            remaining_cost_usd,
        }
    }

    /// Alias for [`Self::budget_snapshot`].
    #[must_use]
    pub fn remaining_budget(&self) -> BudgetSnapshot {
        self.budget_snapshot()
    }

    /// Checks whether `additional_tokens` and `additional_cost_usd` fit in the
    /// tree budget and the thread's own inherited ceiling.
    pub fn budget_guard(
        &self,
        id: &str,
        additional_tokens: u64,
        additional_cost_usd: f64,
    ) -> Result<(), String> {
        let registry = self.lock()?;
        check_budget_room(&registry, id, additional_tokens, additional_cost_usd)
    }

    /// Returns questions addressed to `thread_id` that have no later answer
    /// from `thread_id` to the asker (Labs: LAB-B08).
    pub fn unanswered_questions(&self, thread_id: &str) -> Result<Vec<ThreadMessage>, String> {
        let registry = self.lock()?;
        if !registry.nodes.contains_key(thread_id) {
            return Err(format!("Unknown thread `{thread_id}`."));
        }
        Ok(open_questions(&registry, thread_id))
    }

    /// Renders a compact mailbox digest for `thread_id`: unread messages and
    /// open questions that still need an answer.
    pub fn mailbox_digest(&self, thread_id: &str) -> Result<String, String> {
        let registry = self.lock()?;
        if !registry.nodes.contains_key(thread_id) {
            return Err(format!("Unknown thread `{thread_id}`."));
        }
        let unread: Vec<&ThreadMessage> =
            registry.messages.iter().filter(|m| m.to == thread_id && !m.read).collect();
        let open = open_questions(&registry, thread_id);
        let total = registry.messages.iter().filter(|m| m.to == thread_id).count();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Mailbox for `{thread_id}`: {} unread, {} open question(s), {total} total",
            unread.len(),
            open.len()
        );
        if !open.is_empty() {
            out.push_str("Open questions:\n");
            for question in &open {
                let _ = writeln!(
                    out,
                    "- #{} from {} [{}]: {}",
                    question.id,
                    question.from,
                    question.kind,
                    one_line(&question.content, 120)
                );
            }
        }
        if !unread.is_empty() {
            out.push_str("Unread:\n");
            for message in &unread {
                let _ = writeln!(
                    out,
                    "- #{} from {} [{}]: {}",
                    message.id,
                    message.from,
                    message.kind,
                    one_line(&message.content, 120)
                );
            }
        }
        if open.is_empty() && unread.is_empty() {
            out.push_str("No unread messages or open questions.\n");
        }
        Ok(out)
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
        self.with_locked_registry(|registry| {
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
            if registry.nodes.len() >= MAX_NODES {
                return Err(format!(
                    "Maximum of {MAX_NODES} thread nodes per session reached; cannot spawn under `{parent}`."
                ));
            }
            if parent_node.children.len() >= MAX_CHILDREN {
                return Err(format!(
                    "Thread `{parent}` already has {MAX_CHILDREN} direct children."
                ));
            }
            let (token_budget, cost_budget_usd) = child_budget(registry, &parent_node, None);
            if token_budget == Some(0) {
                return Err(format!(
                    "Thread token budget is exhausted; cannot spawn under `{parent}`."
                ));
            }
            if let Some(remaining) = cost_budget_usd
                && remaining <= 0.0
            {
                return Err(format!(
                    "Thread cost budget is exhausted; cannot spawn under `{parent}`."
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
                token_budget,
                cost_budget_usd,
            };
            if let Some(parent) = registry.nodes.get_mut(&parent_node.id) {
                parent.children.push(id.clone());
                parent.updated_at_ms = now;
            }
            registry.nodes.insert(id.clone(), node);
            Ok(id)
        })
    }

    /// Reopens an existing thread for another task.
    ///
    /// Sets the status to running, clears the previous result and error, and
    /// records the new task as a message from the user.
    pub fn resume(&self, id: &str, task: &str) -> Result<(), String> {
        self.with_locked_registry(|registry| {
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
            Ok(())
        })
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
        let cost = if cost_usd.is_finite() && cost_usd > 0.0 { cost_usd } else { 0.0 };
        self.with_locked_registry(|registry| {
            check_budget_room(registry, id, tokens, cost)?;
            let now = now_ms();
            let Some(node) = registry.nodes.get_mut(id) else {
                return Err(format!("Unknown thread `{id}`."));
            };
            node.status = ThreadStatus::Completed;
            node.result = Some(clip(result, MAX_TEXT_CHARS));
            node.error = None;
            node.cost_usd += cost;
            node.tokens = node.tokens.saturating_add(tokens);
            node.updated_at_ms = now;
            Ok(())
        })
    }

    /// Marks a thread as failed and stores the error text.
    pub fn fail(&self, id: &str, error: &str) -> Result<(), String> {
        self.with_locked_registry(|registry| {
            let now = now_ms();
            let Some(node) = registry.nodes.get_mut(id) else {
                return Err(format!("Unknown thread `{id}`."));
            };
            node.status = ThreadStatus::Failed;
            node.error = Some(clip(error, MAX_TEXT_CHARS));
            node.updated_at_ms = now;
            Ok(())
        })
    }

    /// Marks a thread as cancelled.
    pub fn cancel(&self, id: &str) -> Result<(), String> {
        self.update_status(id, ThreadStatus::Cancelled)
    }

    fn update_status(&self, id: &str, status: ThreadStatus) -> Result<(), String> {
        self.with_locked_registry(|registry| {
            let now = now_ms();
            let Some(node) = registry.nodes.get_mut(id) else {
                return Err(format!("Unknown thread `{id}`."));
            };
            node.status = status;
            node.updated_at_ms = now;
            Ok(())
        })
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
        self.with_locked_registry(|registry| {
            let to = to.trim();
            let from = from.trim();
            if from.is_empty() {
                return Err("A thread message needs a sender.".to_owned());
            }
            let known_sender =
                matches!(from, "user" | "system") || registry.nodes.contains_key(from);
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
                                if sibling != from
                                    && sibling != parent_id
                                    && !targets.contains(sibling)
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
            Ok(delivered)
        })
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
        self.with_locked_registry(|registry| {
            if !registry.nodes.contains_key(thread_id) {
                return Err(format!("Unknown thread `{thread_id}`."));
            }
            let mut unread = Vec::new();
            for message in &mut registry.messages {
                if message.to == thread_id && !message.read {
                    message.read = true;
                    unread.push(message.clone());
                }
            }
            Ok(unread)
        })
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

    /// Persists the current registry to disk, serialised with other writers.
    pub fn save(&self) -> Result<(), String> {
        let mut registry = self.lock()?;
        let _file_lock = RegistryLock::acquire(&self.file)?;
        if (self.file.exists() || backup_path(&self.file).exists())
            && let Some(disk) = load_file_unlocked(&self.file)
        {
            *registry = disk;
        }
        normalize_registry(&mut registry);
        save_registry_unlocked(&self.file, &registry)
    }

    /// Serializes the current registry as pretty JSON.
    pub fn to_json(&self) -> Result<String, String> {
        let registry = self.lock()?;
        serde_json::to_string_pretty(&*registry)
            .map_err(|err| format!("Cannot encode thread registry: {err}"))
    }

    /// Loads a runtime from `.truecode/threads/<root-id>.json`, if present.
    ///
    /// A corrupt file is quarantined and recovered from `.bak` when possible.
    #[must_use]
    pub fn load(project_root: &Path, root_id: &str) -> Option<Arc<Self>> {
        let id = sanitize_id(root_id);
        let root = project_root.to_path_buf();
        let file = registry_file(&root, &id);
        if !file.exists() && !backup_path(&file).exists() {
            return None;
        }
        let _lock = RegistryLock::acquire(&file).ok();
        let registry = load_file_unlocked(&file)?;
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
///
/// A corrupt file is moved aside and recovered from its `.bak` copy when one
/// exists. Missing files return `None`.
#[must_use]
pub fn load_file(path: &Path) -> Option<ThreadRegistry> {
    if !path.exists() && !backup_path(path).exists() {
        return None;
    }
    let _lock = RegistryLock::acquire(path).ok();
    load_file_unlocked(path)
}

fn load_file_unlocked(path: &Path) -> Option<ThreadRegistry> {
    if !path.exists() {
        return recover_backup(path);
    }
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) => {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "could not read thread registry; trying the last good backup"
            );
            return recover_backup(path);
        }
    };
    match serde_json::from_str::<ThreadRegistry>(&raw) {
        Ok(mut registry) => {
            let changed = normalize_registry(&mut registry);
            if changed && let Err(err) = save_registry_unlocked(path, &registry) {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "could not persist normalised thread registry"
                );
            }
            Some(registry)
        }
        Err(err) => {
            let quarantine = quarantine_corrupt(path, &err);
            tracing::warn!(
                path = %path.display(),
                error = %err,
                quarantine = ?quarantine,
                "corrupt thread registry quarantined; trying the last good backup"
            );
            recover_backup(path)
        }
    }
}

fn recover_backup(path: &Path) -> Option<ThreadRegistry> {
    let backup = backup_path(path);
    if !backup.exists() {
        return None;
    }
    let raw = match fs::read_to_string(&backup) {
        Ok(raw) => raw,
        Err(err) => {
            tracing::warn!(path = %backup.display(), error = %err, "could not read thread registry backup");
            return None;
        }
    };
    match serde_json::from_str::<ThreadRegistry>(&raw) {
        Ok(mut registry) => {
            let _ = normalize_registry(&mut registry);
            if let Err(err) = save_registry_unlocked(path, &registry) {
                tracing::warn!(path = %path.display(), error = %err, "could not restore thread registry from backup");
            }
            tracing::info!(path = %path.display(), backup = %backup.display(), "recovered thread registry from backup");
            Some(registry)
        }
        Err(err) => {
            tracing::warn!(path = %backup.display(), error = %err, "thread registry backup is also corrupt");
            None
        }
    }
}

fn quarantine_corrupt(path: &Path, err: &serde_json::Error) -> Option<PathBuf> {
    let parent = path.parent()?;
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    let stamp = now_ms();
    let mut target = parent.join(format!("{file_name}.corrupt-{stamp}"));
    let mut suffix = 1u32;
    while target.exists() {
        target = parent.join(format!("{file_name}.corrupt-{stamp}-{suffix}"));
        suffix += 1;
    }
    let result = match fs::rename(path, &target) {
        Ok(()) => Some(target),
        Err(rename_err) => match fs::copy(path, &target) {
            Ok(_) => {
                let _ = fs::remove_file(path);
                tracing::warn!(
                    error = %rename_err,
                    "could not rename corrupt thread registry; copied it aside instead"
                );
                Some(target)
            }
            Err(copy_err) => {
                tracing::warn!(
                    parse_error = %err,
                    rename_error = %rename_err,
                    copy_error = %copy_err,
                    "could not quarantine corrupt thread registry"
                );
                None
            }
        },
    };
    prune_corrupt_copies(parent, &file_name);
    result
}

fn prune_corrupt_copies(parent: &Path, file_name: &str) {
    let prefix = format!("{file_name}.corrupt-");
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut copies: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|candidate| {
            candidate
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix))
        })
        .collect();
    copies.sort();
    while copies.len() > MAX_CORRUPT_BACKUPS {
        let oldest = copies.remove(0);
        let _ = fs::remove_file(oldest);
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or("threads.json");
    path.with_file_name(format!("{file_name}.bak"))
}

fn registry_file(project_root: &Path, sanitized_id: &str) -> PathBuf {
    project_root.join(tc_config::PROJECT_DIR).join(THREADS_DIR).join(format!("{sanitized_id}.json"))
}

fn save_new_registry(path: &Path, registry: &ThreadRegistry) -> Result<(), String> {
    let _lock = RegistryLock::acquire(path)?;
    save_registry_unlocked(path, registry)
}

fn save_registry_unlocked(path: &Path, registry: &ThreadRegistry) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            format!("Cannot create thread directory `{}`: {err}", parent.display())
        })?;
    }
    // Normalise a private copy so even direct callers can never write an
    // oversized or inconsistent registry. The caller's in-memory state is
    // normalised separately after each mutation.
    let mut prepared = registry.clone();
    normalize_registry(&mut prepared);
    let json = serde_json::to_string_pretty(&prepared)
        .map_err(|err| format!("Cannot encode thread registry: {err}"))?;
    // Keep the previous valid file as `.bak` before replacing it.
    if path.exists()
        && let Ok(existing) = fs::read_to_string(path)
        && serde_json::from_str::<ThreadRegistry>(&existing).is_ok()
        && let Err(err) = replace_file(&backup_path(path), existing.as_bytes())
    {
        tracing::debug!(path = %path.display(), error = %err, "could not update thread registry backup");
    }
    replace_file(path, json.as_bytes())
}

fn temp_sibling(path: &Path, tag: &str) -> PathBuf {
    let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or("threads.json");
    let count = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    path.with_file_name(format!(".{file_name}.{tag}-{}-{nanos}-{count}", std::process::id()))
}

fn write_temp_file(path: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let temp = temp_sibling(path, "tmp");
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&temp);
        return Err(format!("Cannot write `{}`: {err}", temp.display()));
    }
    Ok(temp)
}

/// Replaces `path` from a unique temporary file. On Unix `rename` is atomic;
/// on Windows the existing target is first moved aside under the same lock and
/// restored if the second rename fails.
fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = write_temp_file(path, bytes)?;
    match fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(first) => {
            if !path.exists() {
                let _ = fs::remove_file(&temp);
                return Err(format!("Cannot replace `{}`: {first}", path.display()));
            }
            let old = temp_sibling(path, "old");
            match fs::rename(path, &old) {
                Ok(()) => match fs::rename(&temp, path) {
                    Ok(()) => {
                        let _ = fs::remove_file(&old);
                        Ok(())
                    }
                    Err(second) => {
                        let _ = fs::rename(&old, path);
                        let _ = fs::remove_file(&temp);
                        Err(format!("Cannot replace `{}`: {second}", path.display()))
                    }
                },
                Err(err) => {
                    let _ = fs::remove_file(&temp);
                    Err(format!("Cannot replace `{}`: {err}", path.display()))
                }
            }
        }
    }
}

/// Advisory cross-process lock held beside one registry file.
#[derive(Debug)]
struct RegistryLock {
    path: PathBuf,
}

impl RegistryLock {
    fn acquire(target: &Path) -> Result<Self, String> {
        let parent = target
            .parent()
            .ok_or_else(|| format!("Thread registry path `{}` has no parent.", target.display()))?;
        fs::create_dir_all(parent).map_err(|err| {
            format!("Cannot create thread directory `{}`: {err}", parent.display())
        })?;
        let file_name = target.file_name().and_then(|name| name.to_str()).unwrap_or("threads.json");
        let path = parent.join(format!("{file_name}.lock"));
        let started = Instant::now();
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "pid={} at={}", std::process::id(), now_ms());
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if lock_is_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if started.elapsed() >= LOCK_TIMEOUT {
                        return Err(format!(
                            "Timed out waiting for thread registry lock `{}` after {} ms.",
                            path.display(),
                            LOCK_TIMEOUT.as_millis()
                        ));
                    }
                    std::thread::sleep(LOCK_RETRY);
                }
                Err(err) => {
                    return Err(format!(
                        "Cannot create thread registry lock `{}`: {err}",
                        path.display()
                    ));
                }
            }
        }
    }
}

impl Drop for RegistryLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_is_stale(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = metadata.modified() else {
        return false;
    };
    modified.elapsed().is_ok_and(|age| age > STALE_LOCK)
}

fn total_usage(registry: &ThreadRegistry) -> (u64, f64) {
    registry.nodes.values().fold((0u64, 0.0f64), |(tokens, cost), node| {
        (tokens.saturating_add(node.tokens), cost + node.cost_usd.max(0.0))
    })
}

fn subtree_usage(registry: &ThreadRegistry, id: &str) -> (u64, f64) {
    if !registry.nodes.contains_key(id) {
        return (0, 0.0);
    }
    let mut tokens = 0u64;
    let mut cost = 0.0f64;
    let mut stack = vec![id.to_owned()];
    let mut visited = BTreeSet::new();
    while let Some(current) = stack.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        if let Some(node) = registry.nodes.get(&current) {
            tokens = tokens.saturating_add(node.tokens);
            cost += node.cost_usd.max(0.0);
            stack.extend(node.children.iter().cloned());
        }
    }
    (tokens, cost)
}

fn min_option(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(left), None) => Some(left),
        (None, right) => right,
    }
}

fn min_cost_option(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(left), None) => Some(left),
        (None, right) => right,
    }
}

/// Computes the ceiling for a new child, or the clamped ceiling of an existing
/// child whose usage is excluded from what remains for the parent.
fn child_budget(
    registry: &ThreadRegistry,
    parent: &ThreadNode,
    existing_child: Option<&str>,
) -> (Option<u64>, Option<f64>) {
    let (total_used_tokens, total_used_cost) = total_usage(registry);
    let (parent_used_tokens, parent_used_cost) = subtree_usage(registry, &parent.id);
    let (child_used_tokens, child_used_cost) =
        existing_child.map_or((0, 0.0), |child| subtree_usage(registry, child));
    let total_remaining_tokens = registry.budget.and_then(|budget| {
        (budget.total_tokens > 0).then(|| {
            budget.total_tokens.saturating_sub(total_used_tokens.saturating_sub(child_used_tokens))
        })
    });
    let total_remaining_cost = registry.budget.and_then(|budget| {
        (budget.total_cost_usd > 0.0).then(|| {
            (budget.total_cost_usd - (total_used_cost - child_used_cost).max(0.0)).max(0.0)
        })
    });
    let parent_remaining_tokens = parent
        .token_budget
        .map(|limit| limit.saturating_sub(parent_used_tokens.saturating_sub(child_used_tokens)));
    let parent_remaining_cost = parent
        .cost_budget_usd
        .map(|limit| (limit - (parent_used_cost - child_used_cost).max(0.0)).max(0.0));
    (
        min_option(parent_remaining_tokens, total_remaining_tokens),
        min_cost_option(parent_remaining_cost, total_remaining_cost),
    )
}

fn reallocate_child_budgets(registry: &mut ThreadRegistry, parent_id: &str) {
    let Some(parent) = registry.nodes.get(parent_id).cloned() else {
        return;
    };
    for child_id in parent.children.clone() {
        let (tokens, cost) = child_budget(registry, &parent, Some(&child_id));
        if let Some(child) = registry.nodes.get_mut(&child_id) {
            child.token_budget = tokens;
            child.cost_budget_usd = cost;
        }
        reallocate_child_budgets(registry, &child_id);
    }
}

fn check_budget_room(
    registry: &ThreadRegistry,
    id: &str,
    tokens: u64,
    cost: f64,
) -> Result<(), String> {
    if !registry.nodes.contains_key(id) {
        return Err(format!("Unknown thread `{id}`."));
    }
    let (total_tokens, total_cost) = total_usage(registry);
    if let Some(budget) = registry.budget {
        if budget.total_tokens > 0 {
            let projected = total_tokens.saturating_add(tokens);
            if projected > budget.total_tokens {
                return Err(format!(
                    "Thread `{id}` would exceed the tree token budget ({projected} > {}).",
                    budget.total_tokens
                ));
            }
        }
        if budget.total_cost_usd > 0.0 {
            let projected = total_cost + cost;
            if projected > budget.total_cost_usd + 1e-9 {
                return Err(format!(
                    "Thread `{id}` would exceed the tree cost budget (${projected:.4} > ${:.4}).",
                    budget.total_cost_usd
                ));
            }
        }
    }
    let mut cursor = Some(id.to_owned());
    let mut steps = 0usize;
    while let Some(current) = cursor.take() {
        steps += 1;
        if steps > registry.nodes.len().saturating_add(1) {
            break;
        }
        let Some(node) = registry.nodes.get(&current) else {
            break;
        };
        if let Some(limit) = node.token_budget {
            let (used, _) = subtree_usage(registry, &current);
            let projected = used.saturating_add(tokens);
            if projected > limit {
                return Err(format!(
                    "Thread `{current}` would exceed its token ceiling ({projected} > {limit})."
                ));
            }
        }
        if let Some(limit) = node.cost_budget_usd {
            let (_, used) = subtree_usage(registry, &current);
            let projected = used + cost;
            if projected > limit + 1e-9 {
                return Err(format!(
                    "Thread `{current}` would exceed its cost ceiling (${projected:.4} > ${limit:.4})."
                ));
            }
        }
        cursor.clone_from(&node.parent);
    }
    Ok(())
}

fn open_questions(registry: &ThreadRegistry, thread_id: &str) -> Vec<ThreadMessage> {
    let mut open = Vec::new();
    for question in &registry.messages {
        if !question.kind.eq_ignore_ascii_case("question") || question.to != thread_id {
            continue;
        }
        let answered = registry.messages.iter().any(|answer| {
            answer.id > question.id
                && answer.kind.eq_ignore_ascii_case("answer")
                && answer.from == thread_id
                && answer.to == question.from
        });
        if !answered {
            open.push(question.clone());
        }
    }
    open
}

fn clip_in_place(text: &mut String, limit: usize, fallback: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() && !fallback.is_empty() {
        if *text != fallback {
            fallback.clone_into(text);
            return true;
        }
        return false;
    }
    let clipped = clip(trimmed, limit);
    if clipped != *text {
        *text = clipped;
        return true;
    }
    false
}

/// Repairs a decoded registry in place and enforces its size limits.
///
/// Returns whether anything changed; callers persist the normalised result.
#[allow(clippy::too_many_lines)]
fn normalize_registry(registry: &mut ThreadRegistry) -> bool {
    let mut changed = false;
    let now = now_ms();
    let root_id = {
        let trimmed = registry.root_id.trim();
        if trimmed.is_empty() { "session".to_owned() } else { clip(trimmed, MAX_ID_CHARS) }
    };
    if root_id != registry.root_id {
        registry.root_id.clone_from(&root_id);
        changed = true;
    }
    let root_id = registry.root_id.clone();
    if !registry.nodes.contains_key(&root_id) {
        registry.nodes.insert(
            root_id.clone(),
            ThreadNode {
                id: root_id.clone(),
                parent: None,
                root: root_id.clone(),
                title: "recovered session".to_owned(),
                agent: "orchestrator".to_owned(),
                depth: 0,
                status: ThreadStatus::Failed,
                mode: "orchestrator".to_owned(),
                created_at_ms: now,
                updated_at_ms: now,
                task: "recovered registry without a root node".to_owned(),
                context: String::new(),
                result: None,
                error: Some("recovered registry without a root node".to_owned()),
                children: Vec::new(),
                cost_usd: 0.0,
                tokens: 0,
                token_budget: None,
                cost_budget_usd: None,
            },
        );
        changed = true;
    }
    let ids: Vec<String> = registry.nodes.keys().cloned().collect();
    for id in &ids {
        let is_root = *id == root_id;
        let Some(node) = registry.nodes.get_mut(id) else {
            continue;
        };
        if node.id != *id {
            node.id.clone_from(id);
            changed = true;
        }
        if node.root != root_id {
            node.root.clone_from(&root_id);
            changed = true;
        }
        if clip_in_place(&mut node.agent, 80, if is_root { "orchestrator" } else { "subagent" }) {
            changed = true;
        }
        if clip_in_place(&mut node.title, 200, if is_root { "session" } else { "thread" }) {
            changed = true;
        }
        if clip_in_place(&mut node.mode, 40, if is_root { "orchestrator" } else { "read-only" }) {
            changed = true;
        }
        if clip_in_place(&mut node.task, MAX_TEXT_CHARS, "") {
            changed = true;
        }
        if clip_in_place(&mut node.context, MAX_TEXT_CHARS, "") {
            changed = true;
        }
        if let Some(result) = &mut node.result
            && clip_in_place(result, MAX_TEXT_CHARS, "")
        {
            changed = true;
        }
        if let Some(error) = &mut node.error
            && clip_in_place(error, MAX_TEXT_CHARS, "")
        {
            changed = true;
        }
        if !node.cost_usd.is_finite() || node.cost_usd < 0.0 {
            node.cost_usd = 0.0;
            changed = true;
        }
        if let Some(limit) = node.cost_budget_usd
            && (!limit.is_finite() || limit < 0.0)
        {
            node.cost_budget_usd = Some(0.0);
            changed = true;
        }
    }

    // Repair parents, orphan nodes and cycles before rebuilding child lists.
    for id in &ids {
        let is_root = *id == root_id;
        let parent = registry.nodes.get(id).and_then(|node| node.parent.clone());
        if is_root {
            if parent.is_some()
                && let Some(node) = registry.nodes.get_mut(id)
            {
                node.parent = None;
                changed = true;
            }
            continue;
        }
        let parent_valid = parent.as_deref().is_some_and(|parent_id| {
            parent_id != id
                && registry.nodes.contains_key(parent_id)
                && !parent_chain_contains(registry, parent_id, id, ids.len())
        });
        if !parent_valid && let Some(node) = registry.nodes.get_mut(id) {
            node.parent = Some(root_id.clone());
            changed = true;
        }
    }

    // Rebuild child lists: keep the existing order for valid links, drop
    // duplicates and unknown children, and append any missing links.
    let old_children: BTreeMap<String, Vec<String>> =
        registry.nodes.iter().map(|(id, node)| (id.clone(), node.children.clone())).collect();
    for parent_id in &ids {
        let mut ordered: Vec<String> = Vec::new();
        if let Some(old) = old_children.get(parent_id) {
            for child in old {
                if child != parent_id
                    && !ordered.contains(child)
                    && registry.nodes.get(child).and_then(|node| node.parent.as_deref())
                        == Some(parent_id.as_str())
                {
                    ordered.push(child.clone());
                }
            }
        }
        for child_id in &ids {
            if child_id != parent_id
                && !ordered.contains(child_id)
                && registry.nodes.get(child_id).and_then(|node| node.parent.as_deref())
                    == Some(parent_id.as_str())
            {
                ordered.push(child_id.clone());
            }
        }
        if let Some(node) = registry.nodes.get_mut(parent_id)
            && node.children != ordered
        {
            node.children = ordered;
            changed = true;
        }
    }

    // Recompute depths from the repaired tree.
    for id in &ids {
        let mut depth = 0usize;
        let mut cursor = Some(id.clone());
        let mut visited = BTreeSet::new();
        while let Some(current) = cursor {
            if !visited.insert(current.clone()) {
                break;
            }
            let Some(node) = registry.nodes.get(&current) else {
                break;
            };
            if let Some(parent) = &node.parent {
                depth = depth.saturating_add(1);
                if depth > ids.len() {
                    break;
                }
                cursor = Some(parent.clone());
            } else {
                break;
            }
        }
        if let Some(node) = registry.nodes.get_mut(id)
            && node.depth != depth
        {
            node.depth = depth;
            changed = true;
        }
    }

    // Drop nodes over the cap, oldest leaves first, together with their
    // messages. This only triggers on oversized or hand-edited registries.
    while registry.nodes.len() > MAX_NODES {
        let Some(victim) = pick_removable_node(registry) else {
            break;
        };
        registry.nodes.remove(&victim);
        for node in registry.nodes.values_mut() {
            node.children.retain(|child| child != &victim);
        }
        registry.messages.retain(|message| message.from != victim && message.to != victim);
        changed = true;
    }
    let known_ids: BTreeSet<String> = registry.nodes.keys().cloned().collect();

    // Normalise messages and prune history.
    let mut fallback = registry
        .messages
        .iter()
        .map(|message| message.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
        .max(1);
    if registry.next_message < fallback {
        registry.next_message = fallback;
        changed = true;
    }
    let old_len = registry.messages.len();
    let old_messages = std::mem::take(&mut registry.messages);
    let mut seen = BTreeSet::new();
    let mut clean = Vec::with_capacity(old_len);
    for mut message in old_messages {
        let from = message.from.trim().to_owned();
        let to = message.to.trim().to_owned();
        let known_sender = from == "user" || from == "system" || known_ids.contains(&from);
        let known_target = to == "user" || to == "system" || known_ids.contains(&to);
        if !known_sender || !known_target {
            changed = true;
            continue;
        }
        if message.from != from {
            message.from = from;
            changed = true;
        }
        if message.to != to {
            message.to = to;
            changed = true;
        }
        let kind = {
            let trimmed = message.kind.trim();
            if trimmed.is_empty() { "message".to_owned() } else { clip(trimmed, 40) }
        };
        if message.kind != kind {
            message.kind = kind;
            changed = true;
        }
        let content = clip(&message.content, MAX_MESSAGE_CHARS);
        if message.content != content {
            message.content = content;
            changed = true;
        }
        if message.id == 0 || !seen.insert(message.id) {
            let id = fallback;
            fallback = fallback.saturating_add(1).max(1);
            message.id = id;
            seen.insert(id);
            changed = true;
        }
        clean.push(message);
    }
    if clean.len() != old_len {
        changed = true;
    }
    if prune_messages(&mut clean, MAX_MESSAGES) {
        changed = true;
    }
    let max_id = clean.iter().map(|message| message.id).max().unwrap_or(0);
    let needed = max_id.saturating_add(1).max(1);
    if registry.next_message < needed {
        registry.next_message = needed;
        changed = true;
    }
    registry.messages = clean;

    // Next thread id must be ahead of every existing `tN` id.
    let max_thread = registry
        .nodes
        .keys()
        .filter_map(|id| id.strip_prefix('t').and_then(|suffix| suffix.parse::<u64>().ok()))
        .max()
        .unwrap_or(0);
    let needed_thread = max_thread.saturating_add(1).max(1);
    if registry.next_thread < needed_thread {
        registry.next_thread = needed_thread;
        changed = true;
    }

    if let Some(budget) = registry.budget {
        let cost = if budget.total_cost_usd.is_finite() && budget.total_cost_usd > 0.0 {
            budget.total_cost_usd
        } else {
            0.0
        };
        if budget.total_tokens == 0 && cost == 0.0 {
            registry.budget = None;
            changed = true;
        } else if (budget.total_cost_usd - cost).abs() > 1e-12 {
            registry.budget =
                Some(ThreadBudget { total_tokens: budget.total_tokens, total_cost_usd: cost });
            changed = true;
        }
    }

    if enforce_size_cap(registry) {
        changed = true;
    }
    changed
}

fn parent_chain_contains(
    registry: &ThreadRegistry,
    start: &str,
    needle: &str,
    max_steps: usize,
) -> bool {
    let mut cursor = Some(start.to_owned());
    let mut visited = BTreeSet::new();
    for _ in 0..=max_steps {
        let Some(current) = cursor else {
            return false;
        };
        if current == needle {
            return true;
        }
        if !visited.insert(current.clone()) {
            return false;
        }
        cursor = registry.nodes.get(&current).and_then(|node| node.parent.clone());
    }
    false
}

fn pick_removable_node(registry: &ThreadRegistry) -> Option<String> {
    let root = &registry.root_id;
    let mut leaves: Vec<(&String, &ThreadNode)> = registry
        .nodes
        .iter()
        .filter(|(id, node)| *id != root && node.children.is_empty())
        .collect();
    leaves.sort_by(|left, right| {
        left.1.updated_at_ms.cmp(&right.1.updated_at_ms).then_with(|| left.0.cmp(right.0))
    });
    if let Some((id, _)) = leaves.first() {
        return Some((*id).clone());
    }
    let mut others: Vec<(&String, &ThreadNode)> =
        registry.nodes.iter().filter(|(id, _)| *id != root).collect();
    others.sort_by_key(|(_, node)| node.updated_at_ms);
    others.first().map(|(id, _)| (*id).clone())
}

fn prune_messages(messages: &mut Vec<ThreadMessage>, limit: usize) -> bool {
    if messages.len() <= limit {
        return false;
    }
    let mut drop = vec![false; messages.len()];
    let mut remaining = messages.len() - limit;
    // First remove the oldest read messages.
    for (index, message) in messages.iter().enumerate() {
        if remaining == 0 {
            break;
        }
        if message.read {
            drop[index] = true;
            remaining -= 1;
        }
    }
    // If everything is unread, the oldest messages still have to go to keep
    // growth bounded. Newest unread messages are preserved.
    if remaining > 0 {
        for marked in &mut drop {
            if remaining == 0 {
                break;
            }
            if !*marked {
                *marked = true;
                remaining -= 1;
            }
        }
    }
    let mut index = 0usize;
    messages.retain(|_| {
        let keep = !drop[index];
        index += 1;
        keep
    });
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextField {
    Task,
    Context,
    Result,
    Error,
}

fn serialized_len(registry: &ThreadRegistry) -> usize {
    serde_json::to_vec(registry).map_or(usize::MAX, |bytes| bytes.len())
}

fn enforce_size_cap(registry: &mut ThreadRegistry) -> bool {
    let mut changed = false;
    while serialized_len(registry) > MAX_REGISTRY_BYTES {
        if let Some(index) = registry
            .messages
            .iter()
            .position(|message| message.read)
            .or_else(|| (!registry.messages.is_empty()).then_some(0))
        {
            registry.messages.remove(index);
            changed = true;
            continue;
        }
        if !shrink_largest_text(registry) {
            break;
        }
        changed = true;
    }
    changed
}

fn shrink_largest_text(registry: &mut ThreadRegistry) -> bool {
    let mut candidates: Vec<(usize, String, TextField)> = Vec::new();
    for (id, node) in &registry.nodes {
        candidates.push((node.task.chars().count(), id.clone(), TextField::Task));
        candidates.push((node.context.chars().count(), id.clone(), TextField::Context));
        if let Some(result) = &node.result {
            candidates.push((result.chars().count(), id.clone(), TextField::Result));
        }
        if let Some(error) = &node.error {
            candidates.push((error.chars().count(), id.clone(), TextField::Error));
        }
    }
    let Some((length, id, field)) = candidates
        .into_iter()
        .max_by(|left, right| left.0.cmp(&right.0).then_with(|| right.1.cmp(&left.1)))
    else {
        return false;
    };
    if length == 0 {
        return false;
    }
    let new_len = if length <= 128 { 0 } else { length / 2 };
    let Some(node) = registry.nodes.get_mut(&id) else {
        return false;
    };
    match field {
        TextField::Task => {
            if new_len == 0 {
                node.task.clear();
            } else {
                node.task = clip(&node.task, new_len);
            }
        }
        TextField::Context => {
            if new_len == 0 {
                node.context.clear();
            } else {
                node.context = clip(&node.context, new_len);
            }
        }
        TextField::Result => {
            if let Some(result) = &mut node.result {
                if new_len == 0 {
                    result.clear();
                } else {
                    *result = clip(result, new_len);
                }
            }
        }
        TextField::Error => {
            if let Some(error) = &mut node.error {
                if new_len == 0 {
                    error.clear();
                } else {
                    *error = clip(error, new_len);
                }
            }
        }
    }
    true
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
    if let Some(limit) = node.token_budget {
        let (used, _) = subtree_usage(registry, id);
        let _ = write!(out, " [budget {} left of {limit}]", limit.saturating_sub(used));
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

    fn bare_node(id: &str, parent: Option<&str>) -> ThreadNode {
        ThreadNode {
            id: id.to_owned(),
            parent: parent.map(str::to_owned),
            root: "root".to_owned(),
            title: id.to_owned(),
            agent: "explore".to_owned(),
            depth: 0,
            status: ThreadStatus::Pending,
            mode: "read-only".to_owned(),
            created_at_ms: 1,
            updated_at_ms: 1,
            task: String::new(),
            context: String::new(),
            result: None,
            error: None,
            children: Vec::new(),
            cost_usd: 0.0,
            tokens: 0,
            token_budget: None,
            cost_budget_usd: None,
        }
    }

    fn bare_registry_with_root() -> ThreadRegistry {
        let mut nodes = BTreeMap::new();
        let mut root = bare_node("root", None);
        root.agent = "orchestrator".to_owned();
        root.mode = "orchestrator".to_owned();
        nodes.insert("root".to_owned(), root);
        ThreadRegistry {
            root_id: "root".to_owned(),
            next_thread: 1,
            next_message: 1,
            nodes,
            messages: Vec::new(),
            budget: None,
        }
    }

    #[test]
    fn concurrent_spawns_from_many_threads_keep_every_node() {
        let (dir, runtime) = runtime();
        let root = runtime.root_id();
        let mut handles = Vec::new();
        for worker in 0..4 {
            let runtime = Arc::clone(&runtime);
            let root = root.clone();
            handles.push(std::thread::spawn(move || {
                for index in 0..8 {
                    runtime
                        .spawn(
                            &root,
                            "explore",
                            &format!("w{worker}-{index}"),
                            "task",
                            "read-only",
                            "",
                            4,
                        )
                        .expect("spawn");
                }
            }));
        }
        for handle in handles {
            handle.join().expect("worker finished");
        }
        let loaded = ThreadRuntime::load(dir.path(), "Root Session").expect("reload");
        assert_eq!(loaded.nodes().len(), 1 + 32);
        assert_eq!(loaded.node(&root).expect("root").children.len(), 32);
        let raw = std::fs::read_to_string(registry_file(dir.path(), "Root-Session"))
            .expect("registry file");
        let parsed: ThreadRegistry = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed.nodes.len(), 1 + 32);
    }

    #[test]
    fn concurrent_sends_keep_every_message_and_a_valid_file() {
        let (dir, runtime) = runtime();
        let root = runtime.root_id();
        let child =
            runtime.spawn(&root, "builder", "Build", "Write", "write", "", 3).expect("spawn");
        let mut handles = Vec::new();
        for worker in 0..4 {
            let runtime = Arc::clone(&runtime);
            let root = root.clone();
            let child = child.clone();
            handles.push(std::thread::spawn(move || {
                for index in 0..10 {
                    runtime
                        .send(&root, &child, "note", &format!("m{worker}-{index}"))
                        .expect("send");
                }
            }));
        }
        for handle in handles {
            handle.join().expect("worker finished");
        }
        let unread = runtime.inbox(&child, true).expect("inbox");
        assert_eq!(unread.len(), 40);
        let raw = std::fs::read_to_string(registry_file(dir.path(), "Root-Session"))
            .expect("registry file");
        let parsed: ThreadRegistry = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed.messages.len(), 40);
    }

    #[test]
    fn two_runtimes_sharing_a_file_merge_their_spawns() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = ThreadRuntime::new(dir.path(), "Root Session", "First");
        let second = ThreadRuntime::new(dir.path(), "Root Session", "Second");
        let root = first.root_id();
        let one = first
            .spawn(&root, "explore", "One", "Task one", "read-only", "", 3)
            .expect("first spawn");
        let two = second
            .spawn(&root, "reviewer", "Two", "Task two", "read-only", "", 3)
            .expect("second spawn");
        assert_ne!(one, two, "the second runtime must see the first runtime's thread id");
        let loaded = ThreadRuntime::load(dir.path(), "Root Session").expect("reload");
        assert!(loaded.node(&one).is_some());
        assert!(loaded.node(&two).is_some());
        assert_eq!(loaded.node(&root).expect("root").children.len(), 2);
    }

    #[test]
    fn a_stale_lock_file_is_removed_and_the_write_succeeds() {
        let (dir, runtime) = runtime();
        let lock = registry_file(dir.path(), "Root-Session").with_extension("json.lock");
        std::fs::write(&lock, "old lock").expect("write stale lock");
        let file = OpenOptions::new().write(true).open(&lock).expect("open stale lock");
        let old = SystemTime::now() - Duration::from_secs(60);
        file.set_modified(old).expect("backdate stale lock");
        drop(file);
        let root = runtime.root_id();
        runtime
            .spawn(&root, "explore", "After stale lock", "Task", "read-only", "", 3)
            .expect("spawn must recover the stale lock");
        assert!(!lock.exists(), "the lock must be removed after the operation");
    }

    #[test]
    fn corrupt_registry_is_quarantined_and_restored_from_backup() {
        let (dir, runtime) = runtime();
        let root = runtime.root_id();
        let child =
            runtime.spawn(&root, "builder", "Build", "Write", "write", "", 3).expect("spawn");
        runtime.send(&root, &child, "note", "keep me").expect("send");
        let file = registry_file(dir.path(), "Root-Session");
        std::fs::write(&file, "{ definitely not json").expect("corrupt the registry");

        let loaded = ThreadRuntime::load(dir.path(), "Root Session").expect("backup recovery");
        assert!(loaded.node(&child).is_some(), "the last valid backup must keep the child");
        let threads = dir.path().join(tc_config::PROJECT_DIR).join(THREADS_DIR);
        let quarantined = std::fs::read_dir(&threads)
            .expect("threads dir")
            .flatten()
            .filter(|entry| {
                entry.file_name().to_string_lossy().contains("Root-Session.json.corrupt-")
            })
            .count();
        assert_eq!(quarantined, 1, "the corrupt file must be moved aside");
        let raw = std::fs::read_to_string(&file).expect("restored registry");
        assert!(serde_json::from_str::<ThreadRegistry>(&raw).is_ok());
    }

    #[test]
    fn corrupt_registry_without_backup_is_quarantined_and_latest_skips_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let valid = ThreadRuntime::new(dir.path(), "Valid", "Valid session");
        let valid_root = valid.root_id();
        let threads = dir.path().join(tc_config::PROJECT_DIR).join(THREADS_DIR);
        let bad = threads.join("Broken.json");
        std::fs::write(&bad, "[1, 2, 3]").expect("write corrupt file");
        assert!(load_file(&bad).is_none());
        assert!(!bad.exists(), "the corrupt file must be quarantined");
        let latest = ThreadRuntime::latest(dir.path()).expect("latest valid registry");
        assert_eq!(latest.root_id(), valid_root);
    }

    #[test]
    fn normalization_repairs_cycles_orphans_duplicates_and_clips_text() {
        let mut registry = bare_registry_with_root();
        registry.next_thread = 0;
        registry.next_message = 0;
        let mut child = bare_node("child", Some("root"));
        child.children = vec!["root".to_owned(), "ghost".to_owned(), "child".to_owned()];
        let mut a = bare_node("a", Some("b"));
        a.root = "wrong".to_owned();
        let b = bare_node("b", Some("a"));
        let orphan = bare_node("orphan", Some("missing"));
        let mut long = bare_node("t7", Some("root"));
        long.title = "x".repeat(500);
        long.task = "y".repeat(MAX_TEXT_CHARS + 50);
        registry.nodes.insert("child".to_owned(), child);
        registry.nodes.insert("a".to_owned(), a);
        registry.nodes.insert("b".to_owned(), b);
        registry.nodes.insert("orphan".to_owned(), orphan);
        registry.nodes.insert("t7".to_owned(), long);
        if let Some(root) = registry.nodes.get_mut("root") {
            root.children =
                vec!["child".to_owned(), "child".to_owned(), "ghost".to_owned(), "root".to_owned()];
        }
        registry.messages.push(ThreadMessage {
            id: 0,
            from: "child".to_owned(),
            to: "root".to_owned(),
            kind: "question".to_owned(),
            content: "q".repeat(MAX_MESSAGE_CHARS + 50),
            at_ms: 1,
            read: false,
        });
        registry.messages.push(ThreadMessage {
            id: 7,
            from: "ghost".to_owned(),
            to: "root".to_owned(),
            kind: "note".to_owned(),
            content: "drop me".to_owned(),
            at_ms: 1,
            read: false,
        });

        let changed = normalize_registry(&mut registry);
        assert!(changed, "repair must report a change");
        let root_children = &registry.nodes.get("root").expect("root").children;
        assert_eq!(
            root_children,
            &vec!["child".to_owned(), "a".to_owned(), "orphan".to_owned(), "t7".to_owned()]
        );
        assert_eq!(registry.nodes.get("a").expect("a").parent.as_deref(), Some("root"));
        assert_eq!(registry.nodes.get("b").expect("b").parent.as_deref(), Some("a"));
        assert_eq!(registry.nodes.get("orphan").expect("orphan").parent.as_deref(), Some("root"));
        for (id, depth) in [("a", 1), ("b", 2), ("orphan", 1), ("child", 1), ("t7", 1)] {
            let node = registry.nodes.get(id).expect("node");
            assert_eq!(node.depth, depth, "{id} has the wrong depth");
            assert_eq!(node.root, "root");
            assert_ne!(node.parent.as_deref(), Some(id));
        }
        assert!(registry.nodes.get("child").expect("child").children.is_empty());
        assert!(registry.nodes.get("t7").expect("t7").title.chars().count() <= 200);
        assert!(registry.nodes.get("t7").expect("t7").task.chars().count() <= MAX_TEXT_CHARS);
        assert!(registry.next_thread >= 8, "next_thread must skip existing t7");
        assert_eq!(registry.messages.len(), 1, "message from unknown sender is dropped");
        assert_ne!(registry.messages[0].id, 0, "zero message ids are reassigned");
        assert!(registry.messages[0].content.chars().count() <= MAX_MESSAGE_CHARS);
        assert!(registry.next_message > registry.messages[0].id);
    }

    #[test]
    fn missing_root_node_is_rebuilt_during_normalization() {
        let mut registry = ThreadRegistry {
            root_id: "gone".to_owned(),
            next_thread: 0,
            next_message: 0,
            nodes: BTreeMap::new(),
            messages: Vec::new(),
            budget: None,
        };
        let changed = normalize_registry(&mut registry);
        assert!(changed);
        let root = registry.nodes.get("gone").expect("rebuilt root");
        assert_eq!(root.parent, None);
        assert_eq!(root.depth, 0);
        assert_eq!(registry.next_thread, 1);
        assert_eq!(registry.next_message, 1);
    }

    #[test]
    fn message_pruning_drops_oldest_read_first_and_keeps_newest_unread() {
        let mut registry = bare_registry_with_root();
        registry.nodes.insert("child".to_owned(), bare_node("child", Some("root")));
        let total = MAX_MESSAGES + 20;
        for index in 1..=total {
            registry.messages.push(ThreadMessage {
                id: u64::try_from(index).expect("id"),
                from: "root".to_owned(),
                to: "child".to_owned(),
                kind: "note".to_owned(),
                content: format!("message {index}"),
                at_ms: 1,
                read: index <= 60,
            });
        }
        assert!(normalize_registry(&mut registry));
        assert_eq!(registry.messages.len(), MAX_MESSAGES);
        assert_eq!(registry.messages.first().expect("first").id, 21);
        assert_eq!(registry.messages.last().expect("last").id, u64::try_from(total).expect("id"));
        assert!(registry.messages.iter().any(|message| message.id == 61));
        assert!(registry.messages.iter().all(|message| message.id >= 21));

        let mut all_unread = bare_registry_with_root();
        all_unread.nodes.insert("child".to_owned(), bare_node("child", Some("root")));
        for index in 1..=(MAX_MESSAGES + 5) {
            all_unread.messages.push(ThreadMessage {
                id: u64::try_from(index).expect("id"),
                from: "root".to_owned(),
                to: "child".to_owned(),
                kind: "note".to_owned(),
                content: format!("message {index}"),
                at_ms: 1,
                read: false,
            });
        }
        assert!(normalize_registry(&mut all_unread));
        assert_eq!(all_unread.messages.len(), MAX_MESSAGES);
        assert_eq!(all_unread.messages.first().expect("first").id, 6);
        assert_eq!(
            all_unread.messages.last().expect("last").id,
            u64::try_from(MAX_MESSAGES + 5).expect("id")
        );
    }

    #[test]
    fn oversized_node_trees_and_files_are_capped() {
        let mut registry = bare_registry_with_root();
        for index in 0..(MAX_NODES + 20) {
            let id = format!("t{}", index + 1);
            let node = bare_node(&id, Some("root"));
            registry.nodes.insert(id, node);
        }
        let children: Vec<String> =
            registry.nodes.keys().filter(|id| id.as_str() != "root").cloned().collect();
        if let Some(root) = registry.nodes.get_mut("root") {
            root.children = children;
        }
        assert!(normalize_registry(&mut registry));
        assert_eq!(registry.nodes.len(), MAX_NODES);
        assert_eq!(registry.nodes.get("root").expect("root").children.len(), MAX_NODES - 1);

        let mut big = bare_registry_with_root();
        for index in 0..100 {
            let id = format!("t{}", index + 1);
            let mut node = bare_node(&id, Some("root"));
            node.task = "a".repeat(MAX_TEXT_CHARS);
            node.context = "b".repeat(MAX_TEXT_CHARS);
            big.nodes.insert(id, node);
        }
        let big_children: Vec<String> =
            big.nodes.keys().filter(|id| id.as_str() != "root").cloned().collect();
        if let Some(root) = big.nodes.get_mut("root") {
            root.children = big_children;
        }
        assert!(normalize_registry(&mut big));
        assert!(
            serialized_len(&big) <= MAX_REGISTRY_BYTES,
            "normalised registry is {} bytes (limit {MAX_REGISTRY_BYTES})",
            serialized_len(&big)
        );
    }

    #[test]
    fn spawn_rejects_trees_at_the_node_and_child_caps() {
        let mut full = bare_registry_with_root();
        for index in 0..(MAX_NODES - 1) {
            let id = format!("t{}", index + 1);
            full.nodes.insert(id.clone(), bare_node(&id, Some("root")));
        }
        let full_children: Vec<String> =
            full.nodes.keys().filter(|id| id.as_str() != "root").cloned().collect();
        if let Some(root) = full.nodes.get_mut("root") {
            root.children = full_children;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let file = registry_file(dir.path(), "Root-Session");
        save_new_registry(&file, &full).expect("seed full registry");
        let runtime = ThreadRuntime::load(dir.path(), "Root Session").expect("load full");
        let err = runtime
            .spawn("root", "explore", "Overflow", "Task", "read-only", "", 3)
            .expect_err("node cap must reject");
        assert!(err.contains("Maximum of"));

        let mut wide = bare_registry_with_root();
        for index in 0..MAX_CHILDREN {
            let id = format!("t{}", index + 1);
            wide.nodes.insert(id.clone(), bare_node(&id, Some("root")));
        }
        let wide_children: Vec<String> =
            wide.nodes.keys().filter(|id| id.as_str() != "root").cloned().collect();
        if let Some(root) = wide.nodes.get_mut("root") {
            root.children = wide_children;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let file = registry_file(dir.path(), "Root-Session");
        save_new_registry(&file, &wide).expect("seed wide registry");
        let runtime = ThreadRuntime::load(dir.path(), "Root Session").expect("load wide");
        let err = runtime
            .spawn("root", "explore", "Overflow", "Task", "read-only", "", 3)
            .expect_err("child cap must reject");
        assert!(err.contains("direct children"));
    }

    #[test]
    fn thread_budget_is_inherited_accumulated_and_enforced() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        runtime.set_budget(1_000, 1.0).expect("set budget");
        let first =
            runtime.spawn(&root, "builder", "First", "Task", "write", "", 3).expect("first child");
        let node = runtime.node(&first).expect("first node");
        assert_eq!(node.token_budget, Some(1_000));
        assert!(matches!(node.cost_budget_usd, Some(limit) if (limit - 1.0).abs() < 1e-9));

        runtime.complete(&first, "step one", 0.2, 400).expect("complete one");
        runtime.resume(&first, "step two").expect("resume");
        runtime.complete(&first, "step two", 0.1, 100).expect("complete two");
        let node = runtime.node(&first).expect("first node");
        assert_eq!(node.tokens, 500, "usage accumulates across completed runs");
        assert!((node.cost_usd - 0.3).abs() < 1e-9);
        let snapshot = runtime.remaining_budget();
        assert_eq!(snapshot.remaining_tokens, Some(500));
        assert!(
            snapshot.remaining_cost_usd.is_some_and(|left| (left - 0.7).abs() < 1e-9),
            "unexpected snapshot: {snapshot:?}"
        );

        let second =
            runtime.spawn(&root, "tester", "Second", "Task", "write", "", 3).expect("second child");
        let second_node = runtime.node(&second).expect("second node");
        assert_eq!(second_node.token_budget, Some(500));
        assert!(
            second_node.cost_budget_usd.is_some_and(|limit| (limit - 0.7).abs() < 1e-9),
            "unexpected child cost ceiling: {second_node:?}"
        );
        assert!(runtime.complete(&second, "too much", 0.0, 600).is_err());
        assert!(runtime.budget_guard(&second, 501, 0.0).is_err());
        runtime.complete(&second, "fits", 0.5, 500).expect("second completes");
        let snapshot = runtime.budget_snapshot();
        assert_eq!(snapshot.used_tokens, 1_000);
        assert_eq!(snapshot.remaining_tokens, Some(0));
        assert!(
            snapshot.remaining_cost_usd.is_some_and(|left| (left - 0.2).abs() < 1e-9),
            "unexpected snapshot: {snapshot:?}"
        );
        let err = runtime
            .spawn(&root, "explore", "Third", "Task", "read-only", "", 3)
            .expect_err("exhausted token budget must reject new children");
        assert!(err.contains("token budget is exhausted"), "unexpected: {err}");
        assert!(runtime.complete(&first, "more", 0.0, 1).is_err());
        assert!(runtime.budget_guard(&first, 0, 0.3).is_err());
        assert!(runtime.tree().contains("[budget"));

        runtime.set_budget(0, 0.0).expect("clear budget");
        let cleared = runtime.budget_snapshot();
        assert_eq!(cleared.remaining_tokens, None);
        assert_eq!(cleared.remaining_cost_usd, None);
        assert_eq!(runtime.node(&first).expect("first").token_budget, None);
        runtime
            .spawn(&root, "explore", "After clear", "Task", "read-only", "", 3)
            .expect("spawning works again after clearing");
    }

    #[test]
    fn cost_only_budget_rejects_overspending() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        runtime.set_budget(0, 0.01).expect("set cost budget");
        let child =
            runtime.spawn(&root, "builder", "Build", "Task", "write", "", 3).expect("spawn");
        assert!(runtime.complete(&child, "too costly", 0.02, 0).is_err());
        runtime.complete(&child, "fits", 0.005, 0).expect("fits");
        assert!(
            runtime
                .budget_snapshot()
                .remaining_cost_usd
                .is_some_and(|left| (left - 0.005).abs() < 1e-9)
        );
    }

    #[test]
    fn mailbox_digest_lists_unread_and_tracks_open_questions() {
        let (_dir, runtime) = runtime();
        let root = runtime.root_id();
        let a = runtime.spawn(&root, "builder", "A", "Task A", "write", "", 3).expect("a");
        let b = runtime.spawn(&root, "tester", "B", "Task B", "write", "", 3).expect("b");

        runtime.send(&a, &root, "question", "Can I change the API?").expect("question");
        let open = runtime.unanswered_questions(&root).expect("open questions");
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].from, a);
        let digest = runtime.mailbox_digest(&root).expect("digest");
        assert!(digest.contains("1 unread"), "{digest}");
        assert!(digest.contains("1 open question"), "{digest}");
        assert!(digest.contains("Can I change the API?"), "{digest}");

        runtime.send(&root, &a, "answer", "Yes, additive only").expect("answer");
        assert!(runtime.unanswered_questions(&root).expect("after answer").is_empty());
        let digest = runtime.mailbox_digest(&root).expect("digest after answer");
        assert!(digest.contains("0 open question"), "{digest}");
        assert!(digest.contains("1 unread"), "{digest}");
        runtime.drain_unread(&root).expect("drain");
        let digest = runtime.mailbox_digest(&root).expect("digest after drain");
        assert!(digest.contains("No unread messages or open questions"), "{digest}");

        runtime.send(&b, &a, "question", "Which branch?").expect("b question");
        runtime.send(&a, &b, "note", "not an answer").expect("note");
        assert_eq!(runtime.unanswered_questions(&a).expect("still open").len(), 1);
        runtime.send(&a, &b, "answer", "feature/labs").expect("b answer");
        assert!(runtime.unanswered_questions(&a).expect("closed").is_empty());
        assert!(runtime.unanswered_questions("missing").is_err());
        assert!(runtime.mailbox_digest("missing").is_err());
    }
}
