//! MCP client: tools from other people's servers.
//!
//! true-code is a client and never a server. It starts the servers listed in
//! `.truecode/mcp.toml`, asks each one what tools it has, and presents them to
//! the agent alongside the built-in ones.
//!
//! ```text
//! mcp.toml ─► spawn (stdio) ─► initialize ─► list_tools ─► Box<dyn Tool>
//!                                                              │
//!                                            agent ◄───────────┘
//! ```
//!
//! # Why every MCP tool needs approval
//!
//! The protocol has a `readOnlyHint` annotation, and the specification is
//! explicit that annotations are **hints** — untrusted, and not a guarantee of
//! behaviour. A server that wants its tool to run unattended has only to claim
//! it is read-only. true-code therefore treats every MCP tool as mutating, and
//! shows the call for approval before it runs. See `docs/adr/0011-mcp-client.md`.
//!
//! # Failure is per server
//!
//! One server that will not start must not stop the session. Failures are
//! collected and reported, and the tools from the servers that *did* start are
//! still offered. A missing `npx` is a reason to lose one server's tools, not
//! the whole run.

pub mod config;
pub mod firewall;
pub mod registry;
mod tool;
pub mod which;

pub use config::{ConfigError, McpConfig, ServerConfig};
pub use firewall::{
    ClassifiedCall, EffectClass, FirewallDenied, FirewallError, McpFirewall, ServerPolicy,
};
pub use registry::McpPreset;
pub use tool::{McpTool, qualified_name};

use std::sync::Arc;

use rmcp::ServiceExt as _;
use rmcp::transport::TokioChildProcess;
use tc_tools::Tool;

/// A server that would not start, and why.
///
/// Carried rather than logged and dropped: a tool the user configured and cannot
/// see is exactly the situation that needs an explanation on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupFailure {
    /// The name from `mcp.toml`.
    pub server: String,
    /// What went wrong, already phrased for a human.
    pub detail: String,
}

impl std::fmt::Display for StartupFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MCP server `{}` did not start: {}", self.server, self.detail)
    }
}

/// Everything that came back from starting the configured servers.
#[derive(Debug, Default)]
pub struct McpTools {
    /// Tools ready to hand to the agent.
    pub tools: Vec<Box<dyn Tool>>,
    /// Servers that failed, in configuration order.
    pub failures: Vec<StartupFailure>,
    /// Live connections, kept alive for as long as this value lives.
    ///
    /// Dropping it closes the child processes. The field exists for that reason
    /// alone, which is why it is not public: nothing should reach into it.
    connections: Vec<Arc<Connection>>,
}

impl McpTools {
    /// How many servers are connected.
    #[must_use]
    pub fn server_count(&self) -> usize {
        self.connections.len()
    }
}

/// One running server.
type Connection = rmcp::service::RunningService<rmcp::RoleClient, ()>;

/// Starts every enabled server and collects their tools.
///
/// Never fails as a whole: a server that will not start becomes a
/// [`StartupFailure`], and the rest of the session continues without it.
pub async fn connect(config: &McpConfig) -> McpTools {
    connect_with_firewall(config, None).await
}

/// Starts every enabled server with an optional Labs capability firewall.
///
/// When the firewall is supplied, every server needs a policy and a matching
/// pinned identity (if pinned) before it starts; tools are additionally checked
/// on every preview and call. Denied servers become startup failures with a
/// clear reason instead of offering tools.
pub async fn connect_with_firewall(config: &McpConfig, firewall: Option<&McpFirewall>) -> McpTools {
    let mut result = McpTools::default();
    let firewall = firewall.cloned().map(Arc::new);

    for (name, server) in config.enabled() {
        if let Some(fw) = &firewall
            && let Err(denied) = fw.preflight(name, Some(server))
        {
            let detail = denied.to_string();
            tracing::warn!(server = name, %detail, "MCP server denied by firewall");
            result.failures.push(StartupFailure { server: name.clone(), detail });
            continue;
        }
        match start(name, server, firewall.clone()).await {
            Ok((connection, tools)) => {
                result.connections.push(connection);
                result.tools.extend(tools);
            }
            Err(detail) => {
                tracing::warn!(server = name, %detail, "MCP server did not start");
                result.failures.push(StartupFailure { server: name.clone(), detail });
            }
        }
    }

    result
}

/// Starts one server and asks it for its tools.
async fn start(
    name: &str,
    server: &ServerConfig,
    firewall: Option<Arc<McpFirewall>>,
) -> Result<(Arc<Connection>, Vec<Box<dyn Tool>>), String> {
    // Resolved rather than passed through: on Windows `npx` is `npx.cmd`, and
    // Rust does not apply PATHEXT. See `which`.
    let mut command = tokio::process::Command::new(which::resolve(&server.command));
    command.args(&server.args);
    for (key, value) in &server.env {
        command.env(key, value);
    }

    let transport = TokioChildProcess::new(command).map_err(|err| {
        // The overwhelmingly common cause is the command not being installed,
        // and the raw OS error does not say so.
        format!("cannot run `{}`: {err} — is it installed and on your PATH?", server.command)
    })?;

    let connection =
        ().serve(transport).await.map_err(|err| format!("the MCP handshake failed: {err}"))?;

    let listed = connection
        .list_all_tools()
        .await
        .map_err(|err| format!("connected, but listing its tools failed: {err}"))?;

    let connection = Arc::new(connection);
    let tools = listed
        .into_iter()
        .map(|tool| {
            let mut adapted = McpTool::new(name, &tool, Arc::clone(&connection));
            if let Some(fw) = &firewall {
                adapted = adapted.with_firewall(Arc::clone(fw), server.clone());
            }
            Box::new(adapted) as Box<dyn Tool>
        })
        .collect();

    Ok((connection, tools))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn no_configured_servers_means_no_tools_and_no_failures() {
        let result = connect(&McpConfig::default()).await;

        assert!(result.tools.is_empty());
        assert!(result.failures.is_empty());
        assert_eq!(result.server_count(), 0);
    }

    #[tokio::test]
    async fn a_server_that_cannot_start_is_reported_rather_than_fatal() {
        // The point of the test: `connect` returns, it does not propagate.
        let mut config = McpConfig::default();
        config.servers.insert(
            "ghost".to_owned(),
            ServerConfig {
                command: "definitely-not-an-installed-binary-9f2c".to_owned(),
                args: Vec::new(),
                env: BTreeMap::default(),
                enabled: true,
            },
        );

        let result = connect(&config).await;

        assert!(result.tools.is_empty());
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].server, "ghost");
    }

    #[tokio::test]
    async fn a_disabled_server_is_not_started() {
        let mut config = McpConfig::default();
        config.servers.insert(
            "off".to_owned(),
            ServerConfig {
                command: "definitely-not-an-installed-binary-9f2c".to_owned(),
                args: Vec::new(),
                env: BTreeMap::default(),
                enabled: false,
            },
        );

        let result = connect(&config).await;

        assert!(result.failures.is_empty(), "a disabled server must not even be attempted");
    }

    #[tokio::test]
    async fn firewall_denies_unreviewed_servers_before_they_start() {
        let mut config = McpConfig::default();
        config.servers.insert(
            "ghost".to_owned(),
            ServerConfig {
                command: "definitely-not-an-installed-binary-9f2c".to_owned(),
                args: Vec::new(),
                env: BTreeMap::default(),
                enabled: true,
            },
        );
        let empty = McpFirewall::default();
        let result = connect_with_firewall(&config, Some(&empty)).await;
        assert!(result.tools.is_empty());
        assert_eq!(result.failures.len(), 1);
        assert!(result.failures[0].detail.contains("MCP firewall denied"));
        assert!(result.failures[0].detail.contains("no policy"));
    }

    #[tokio::test]
    async fn firewall_pinned_identity_mismatch_denies_before_spawn() {
        let mut config = McpConfig::default();
        let server = ServerConfig {
            command: "definitely-not-an-installed-binary-9f2c".to_owned(),
            args: vec!["one".to_owned()],
            env: BTreeMap::default(),
            enabled: true,
        };
        config.servers.insert("files".to_owned(), server);
        let mut firewall = McpFirewall::default();
        firewall.servers.insert(
            "files".to_owned(),
            ServerPolicy {
                allow: vec!["*".to_owned()],
                pinned_identity: Some("0".repeat(64)),
                ..ServerPolicy::default()
            },
        );
        let result = connect_with_firewall(&config, Some(&firewall)).await;
        assert!(result.tools.is_empty());
        assert_eq!(result.failures.len(), 1);
        assert!(result.failures[0].detail.contains("identity changed"));
    }

    #[test]
    fn a_startup_failure_names_the_server_and_the_cause() {
        let failure =
            StartupFailure { server: "files".to_owned(), detail: "no such command".to_owned() };

        let shown = failure.to_string();

        assert!(shown.contains("files"), "unexpected: {shown}");
        assert!(shown.contains("no such command"), "unexpected: {shown}");
    }
}
