//! Local LSP diagnostics, without downloading anything.
//!
//! true-code speaks the Language Server Protocol over stdio to servers that are
//! already installed on the machine (or configured in `.truecode/lsp.toml`).
//! Nothing is fetched from the network and no bundled binaries are shipped.
//!
//! The workflow is deliberately small: start the server, `initialize`, open one
//! file with `textDocument/didOpen`, wait for `textDocument/publishDiagnostics`
//! for that file, shut down. That is enough to turn compiler errors into proof
//! evidence after an edit without keeping a language server alive for the whole
//! session.

use std::fmt::Write as _;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};

use crate::{Tool, ToolContext, ToolError, required_str};

/// Default timeout for one diagnostics request.
pub const DEFAULT_TIMEOUT_MS: u64 = 6_000;

/// File name relative to the project directory.
pub const LSP_FILE: &str = "lsp.toml";

/// A language server that true-code knows how to start.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinServer {
    /// Display name.
    pub name: &'static str,
    /// Executable name looked up on `PATH`.
    pub command: &'static str,
    /// Arguments needed for stdio mode.
    pub args: &'static [&'static str],
    /// File extensions handled by the server.
    pub extensions: &'static [&'static str],
    /// Default LSP language id.
    pub language_id: &'static str,
}

/// Servers true-code can detect on `PATH`. No server is downloaded.
pub static BUILTINS: &[BuiltinServer] = &[
    BuiltinServer {
        name: "rust-analyzer",
        command: "rust-analyzer",
        args: &[],
        extensions: &["rs"],
        language_id: "rust",
    },
    BuiltinServer {
        name: "gopls",
        command: "gopls",
        args: &[],
        extensions: &["go"],
        language_id: "go",
    },
    BuiltinServer {
        name: "pyright-langserver",
        command: "pyright-langserver",
        args: &["--stdio"],
        extensions: &["py"],
        language_id: "python",
    },
    BuiltinServer {
        name: "typescript-language-server",
        command: "typescript-language-server",
        args: &["--stdio"],
        extensions: &["ts", "tsx", "js", "jsx", "mjs", "cjs"],
        language_id: "typescript",
    },
    BuiltinServer {
        name: "clangd",
        command: "clangd",
        args: &[],
        extensions: &["c", "h", "cc", "cpp", "hpp"],
        language_id: "cpp",
    },
];

/// One server entry from `.truecode/lsp.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Display name.
    pub name: String,
    /// Executable to run.
    pub command: String,
    /// Arguments for stdio mode.
    #[serde(default)]
    pub args: Vec<String>,
    /// File extensions without the dot.
    pub extensions: Vec<String>,
    /// LSP language id; guessed from the extension when omitted.
    #[serde(default)]
    pub language_id: Option<String>,
}

/// Contents of `.truecode/lsp.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspFile {
    /// Configured servers; replaces built-in detection when non-empty.
    #[serde(default, rename = "server")]
    pub servers: Vec<ServerConfig>,
}

/// A resolved server ready to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedServer {
    /// Display name.
    pub name: String,
    /// Executable.
    pub command: String,
    /// Arguments.
    pub args: Vec<String>,
    /// Extensions handled.
    pub extensions: Vec<String>,
    /// Language id.
    pub language_id: String,
    /// Whether the binary exists on `PATH`.
    pub available: bool,
    /// `project` when from `.truecode/lsp.toml`, `auto` when built in.
    pub source: &'static str,
}

impl ResolvedServer {
    /// Whether this server handles `path`.
    #[must_use]
    pub fn handles(&self, path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            return false;
        };
        let ext = ext.to_ascii_lowercase();
        self.extensions.iter().any(|candidate| candidate.eq_ignore_ascii_case(&ext))
    }
}

/// Reads the project's explicit server configuration, if any.
fn load_file(root: &Path) -> Result<Option<LspFile>, String> {
    let path = root.join(crate::PROJECT_DIR).join(LSP_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Ok(None);
    };
    let parsed: LspFile =
        toml::from_str(&raw).map_err(|err| format!("Could not parse {}: {err}", path.display()))?;
    Ok(Some(parsed))
}

/// Whether an executable can be found.
fn executable_exists(command: &str) -> bool {
    let path = Path::new(command);
    if path.components().count() > 1 {
        return path.is_file();
    }
    let Some(dirs) = std::env::var_os("PATH") else {
        return false;
    };
    let candidates: &[&str] =
        if cfg!(windows) { &["", ".exe", ".cmd", ".bat", ".com"] } else { &[""] };
    std::env::split_paths(&dirs).any(|dir| {
        candidates.iter().any(|suffix| {
            let candidate = dir.join(format!("{command}{suffix}"));
            candidate.is_file()
        })
    })
}

/// Lists all servers available for the project, configured or detected.
///
/// A malformed `.truecode/lsp.toml` is returned as an error so it is visible in
/// `/lsp` and `truecode lsp` instead of silently falling back to auto-detection.
pub fn detect_servers(root: &Path) -> Result<Vec<ResolvedServer>, String> {
    if let Some(file) = load_file(root)?
        && !file.servers.is_empty()
    {
        return Ok(file
            .servers
            .into_iter()
            .map(|server| {
                let available = executable_exists(&server.command);
                ResolvedServer {
                    name: server.name,
                    command: server.command,
                    args: server.args,
                    extensions: server
                        .extensions
                        .into_iter()
                        .map(|ext| ext.trim_start_matches('.').to_ascii_lowercase())
                        .collect(),
                    language_id: server.language_id.unwrap_or_else(|| "text".to_owned()),
                    available,
                    source: "project",
                }
            })
            .collect());
    }
    Ok(BUILTINS
        .iter()
        .map(|server| ResolvedServer {
            name: server.name.to_owned(),
            command: server.command.to_owned(),
            args: server.args.iter().map(|arg| (*arg).to_owned()).collect(),
            extensions: server.extensions.iter().map(|ext| (*ext).to_owned()).collect(),
            language_id: server.language_id.to_owned(),
            available: executable_exists(server.command),
            source: "auto",
        })
        .collect())
}

/// A text rendering of the detected servers for `/lsp` and `truecode lsp`.
#[must_use]
pub fn describe_servers(root: &Path) -> String {
    match detect_servers(root) {
        Err(err) => err,
        Ok(servers) => {
            let mut out = String::from("Language servers (local only, nothing is downloaded):");
            for server in &servers {
                let state = if server.available { "available" } else { "not installed" };
                let _ = write!(
                    out,
                    "\n- {} [{}] — {} ({state}) for {}",
                    server.name,
                    server.source,
                    server.command,
                    server.extensions.join(", ")
                );
            }
            if servers.is_empty() {
                out.push_str("\n(none configured)");
            }
            out.push_str("\n\nConfigure custom servers in `.truecode/lsp.toml`.");
            out
        }
    }
}

/// A diagnostic severity with its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LspSeverity {
    /// Compiler/language error.
    Error,
    /// Warning.
    Warning,
    /// Informational note.
    Info,
    /// Hint.
    Hint,
}

impl LspSeverity {
    /// Parses the numeric LSP severity.
    #[must_use]
    pub fn from_lsp(value: u64) -> Self {
        match value {
            1 => Self::Error,
            2 => Self::Warning,
            3 => Self::Info,
            _ => Self::Hint,
        }
    }

    /// Short label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Hint => "hint",
        }
    }
}

/// One diagnostic message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnostic {
    /// 1-based line.
    pub line: u32,
    /// 1-based column.
    pub column: u32,
    /// Severity.
    pub severity: LspSeverity,
    /// Message text.
    pub message: String,
    /// Source label, e.g. `rustc`.
    #[serde(default)]
    pub source: Option<String>,
}

/// Diagnostics for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiagnostics {
    /// Path relative to the project root where possible.
    pub path: String,
    /// Server that produced the diagnostics.
    pub server: String,
    /// Diagnostics in the order the server published them.
    pub diagnostics: Vec<LspDiagnostic>,
}

impl FileDiagnostics {
    /// Number of error-level diagnostics.
    #[must_use]
    pub fn errors(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.severity == LspSeverity::Error).count()
    }

    /// Number of warning-level diagnostics.
    #[must_use]
    pub fn warnings(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.severity == LspSeverity::Warning).count()
    }

    /// A compact, bounded text rendering.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.diagnostics.is_empty() {
            return format!("{}: no diagnostics from {}.", self.path, self.server);
        }
        let mut out = format!(
            "{}: {} error(s), {} warning(s) from {}:",
            self.path,
            self.errors(),
            self.warnings(),
            self.server
        );
        for diagnostic in self.diagnostics.iter().take(30) {
            let _ = write!(
                out,
                "\n  {}:{}:{} {}: {}",
                self.path,
                diagnostic.line,
                diagnostic.column,
                diagnostic.severity.label(),
                diagnostic.message.lines().next().unwrap_or("")
            );
        }
        if self.diagnostics.len() > 30 {
            let _ = write!(out, "\n  … and {} more", self.diagnostics.len() - 30);
        }
        out
    }

    /// One-line count summary, e.g. `0 errors, 2 warnings`.
    #[must_use]
    pub fn counts(&self) -> String {
        format!("{} error(s), {} warning(s)", self.errors(), self.warnings())
    }
}

/// Formats a path as an LSP `file://` URI.
#[must_use]
pub fn file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !raw.starts_with('/') {
        out.push('/');
    }
    for byte in raw.bytes() {
        let allowed =
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~');
        if allowed {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Parses a `Content-Length` header line.
fn parse_content_length(line: &str) -> Option<usize> {
    let (name, value) = line.split_once(':')?;
    if !name.trim().eq_ignore_ascii_case("Content-Length") {
        return None;
    }
    value.trim().parse().ok()
}

/// Encodes one JSON-RPC message with its LSP header.
#[must_use]
pub fn encode_message(body: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

/// Reads one framed JSON-RPC message. `Ok(None)` means the server closed stdout.
async fn read_message(
    reader: &mut BufReader<ChildStdout>,
) -> Result<Option<serde_json::Value>, String> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .await
            .map_err(|err| format!("reading LSP header failed: {err}"))?;
        if read == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some(parsed) = parse_content_length(trimmed) {
            length = Some(parsed);
        }
    }
    let Some(length) = length else {
        return Err("LSP message had no Content-Length header".to_owned());
    };
    let mut buffer = vec![0u8; length];
    reader
        .read_exact(&mut buffer)
        .await
        .map_err(|err| format!("reading LSP body failed: {err}"))?;
    let value = serde_json::from_slice(&buffer)
        .map_err(|err| format!("LSP message was not valid JSON: {err}"))?;
    Ok(Some(value))
}

async fn send_message(stdin: &mut ChildStdin, value: &serde_json::Value) -> Result<(), String> {
    let body = value.to_string();
    stdin
        .write_all(encode_message(&body).as_bytes())
        .await
        .map_err(|err| format!("writing LSP message failed: {err}"))?;
    stdin.flush().await.map_err(|err| format!("flushing LSP stdin failed: {err}"))
}

fn language_id_for(server: &ResolvedServer, path: &Path, fallback_ext: Option<&str>) -> String {
    if server.language_id != "text" {
        return server.language_id.clone();
    }
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        return ext.to_ascii_lowercase();
    }
    fallback_ext.unwrap_or("text").to_owned()
}

#[allow(clippy::too_many_lines)]
async fn session(
    root: &Path,
    target: &Path,
    server: &ResolvedServer,
    timeout: Duration,
) -> Result<Vec<LspDiagnostic>, String> {
    let mut command = Command::new(&server.command);
    command
        .args(&server.args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|err| format!("Could not start LSP server `{}`: {err}", server.name))?;
    let mut stdin =
        child.stdin.take().ok_or_else(|| "LSP server stdin was not piped".to_owned())?;
    let stdout = child.stdout.take().ok_or_else(|| "LSP server stdout was not piped".to_owned())?;
    let mut reader = BufReader::new(stdout);

    let uri = file_uri(target);
    let root_uri = file_uri(root);
    let initialize = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "processId": null,
            "rootUri": root_uri,
            "capabilities": {
                "textDocument": { "publishDiagnostics": {} }
            }
        }
    });
    send_message(&mut stdin, &initialize).await?;

    let result = tokio::time::timeout(timeout, async {
        // Wait for the initialize response, ignoring notifications in between.
        loop {
            let Some(message) = read_message(&mut reader).await? else {
                return Err("LSP server exited during initialize".to_owned());
            };
            if message.get("id").and_then(serde_json::Value::as_i64) == Some(1) {
                if let Some(error) = message.get("error") {
                    return Err(format!("LSP initialize failed: {error}"));
                }
                break;
            }
        }

        let initialized = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        });
        send_message(&mut stdin, &initialized).await?;

        let text = std::fs::read_to_string(target)
            .map_err(|err| format!("Could not read {} for diagnostics: {err}", target.display()))?;
        let did_open = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id_for(server, target, None),
                    "version": 1,
                    "text": text,
                }
            }
        });
        send_message(&mut stdin, &did_open).await?;

        // Wait for publishDiagnostics for the opened file. Notifications for
        // other files and server requests are ignored.
        loop {
            let Some(message) = read_message(&mut reader).await? else {
                return Ok(Vec::new());
            };
            if message.get("method").and_then(serde_json::Value::as_str)
                != Some("textDocument/publishDiagnostics")
            {
                continue;
            }
            let Some(params) = message.get("params") else {
                continue;
            };
            let published_uri =
                params.get("uri").and_then(serde_json::Value::as_str).unwrap_or_default();
            if !published_uri.eq_ignore_ascii_case(&uri) {
                continue;
            }
            let mut diagnostics = Vec::new();
            if let Some(items) = params.get("diagnostics").and_then(serde_json::Value::as_array) {
                for item in items {
                    let start = item.get("range").and_then(|range| range.get("start"));
                    let line = start
                        .and_then(|start| start.get("line"))
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0)
                        + 1;
                    let column = start
                        .and_then(|start| start.get("character"))
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0)
                        + 1;
                    let severity = item
                        .get("severity")
                        .and_then(serde_json::Value::as_u64)
                        .map_or(LspSeverity::Error, LspSeverity::from_lsp);
                    let message = item
                        .get("message")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("(no message)")
                        .to_owned();
                    let source =
                        item.get("source").and_then(serde_json::Value::as_str).map(str::to_owned);
                    diagnostics.push(LspDiagnostic {
                        line: u32::try_from(line).unwrap_or(u32::MAX),
                        column: u32::try_from(column).unwrap_or(u32::MAX),
                        severity,
                        message,
                        source,
                    });
                }
            }
            return Ok(diagnostics);
        }
    })
    .await;

    let _ = send_message(
        &mut stdin,
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}),
    )
    .await;
    let _ = send_message(
        &mut stdin,
        &serde_json::json!({"jsonrpc":"2.0","method":"exit","params":null}),
    )
    .await;
    let _ = child.kill().await;

    match result {
        Ok(inner) => inner,
        Err(_) => {
            Err(format!("LSP server `{}` timed out after {} ms", server.name, timeout.as_millis()))
        }
    }
}

/// Runs diagnostics for one file with the project's configured or detected server.
///
/// Returns `Ok(None)` when no server handles the file type or the detected server
/// is not installed. A configured server that is missing is an error.
pub async fn diagnose_file(
    root: &Path,
    target: &Path,
    timeout_ms: u64,
) -> Result<Option<FileDiagnostics>, String> {
    let servers = detect_servers(root)?;
    let Some(server) = servers.iter().find(|server| server.handles(target)) else {
        return Ok(None);
    };
    if !server.available {
        if server.source == "project" {
            return Err(format!(
                "LSP server `{}` is configured in .truecode/lsp.toml but `{}` was not found on PATH",
                server.name, server.command
            ));
        }
        return Ok(None);
    }
    let timeout = Duration::from_millis(timeout_ms.max(100));
    let diagnostics = session(root, target, server, timeout).await?;
    let path = target.strip_prefix(root).unwrap_or(target).to_string_lossy().replace('\\', "/");
    Ok(Some(FileDiagnostics { path, server: server.name.clone(), diagnostics }))
}

/// Finds a file's absolute path inside the workspace and runs diagnostics.
pub async fn diagnose_in_workspace(
    root: &Path,
    relative: &str,
    timeout_ms: u64,
) -> Result<Option<FileDiagnostics>, String> {
    let target =
        crate::path::resolve_in_workspace(root, relative).map_err(|err| format!("{err}"))?;
    diagnose_file(root, &target, timeout_ms).await
}

/// The `lsp_diagnostics` tool.
#[derive(Debug)]
pub struct LspDiagnosticsTool;

#[async_trait::async_trait]
impl Tool for LspDiagnosticsTool {
    fn name(&self) -> &'static str {
        "lsp_diagnostics"
    }

    fn description(&self) -> &'static str {
        "Get compiler or language-server diagnostics for one file from a locally \
         installed LSP server. Use it after changing code to see real type and \
         syntax errors without running a full build."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path relative to the project root, e.g. src/lib.rs",
                },
            },
            "required": ["path"],
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let requested = required_str(&input, self.name(), "path")?;
        let resolved = ctx.resolve(&requested)?;
        match diagnose_file(ctx.root(), &resolved, DEFAULT_TIMEOUT_MS).await {
            Ok(Some(diagnostics)) => Ok(ctx.truncate(diagnostics.summary())),
            Ok(None) => Ok(format!(
                "No installed LSP server handles `{requested}`. Configure one in `.truecode/lsp.toml` or check `/lsp`."
            )),
            Err(detail) => Err(ToolError::InvalidInput { tool: self.name().to_owned(), detail }),
        }
    }
}

/// Returns `true` when `error` is an ordinary "server closed early" condition.
#[allow(dead_code)]
fn is_closed(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_encode_spaces_and_keep_drive_letters() {
        let uri = file_uri(Path::new("C:/Users/me/my file.rs"));
        assert_eq!(uri, "file:///C:/Users/me/my%20file.rs");
    }

    #[test]
    fn messages_are_framed_with_content_length() {
        let body = r#"{"jsonrpc":"2.0","method":"initialized"}"#;
        let frame = encode_message(body);
        assert!(frame.starts_with(&format!("Content-Length: {}\r\n\r\n", body.len())));
        assert!(frame.ends_with(body));
    }

    #[test]
    fn content_length_is_parsed_case_insensitively() {
        assert_eq!(parse_content_length("Content-Length: 42"), Some(42));
        assert_eq!(parse_content_length("content-length: 7\r"), Some(7));
        assert_eq!(parse_content_length("Content-Type: application/json"), None);
    }

    #[test]
    fn a_project_file_replaces_builtin_detection() {
        let dir = tempfile::tempdir().expect("temp dir");
        let project = dir.path().join(crate::PROJECT_DIR);
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(
            project.join(LSP_FILE),
            "[[server]]\nname = \"fake\"\ncommand = \"true\"\nargs = [\"--stdio\"]\nextensions = [\"xyz\"]\n",
        )
        .expect("write config");
        let servers = detect_servers(dir.path()).expect("servers");
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name, "fake");
        assert_eq!(servers[0].source, "project");
        assert!(servers[0].handles(Path::new("a.xyz")));
    }

    #[test]
    fn a_malformed_lsp_file_is_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let project = dir.path().join(crate::PROJECT_DIR);
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(project.join(LSP_FILE), "this is not toml = [").expect("write");
        assert!(detect_servers(dir.path()).is_err());
        assert!(describe_servers(dir.path()).contains("Could not parse"));
    }

    #[test]
    fn builtin_detection_covers_common_languages() {
        let dir = tempfile::tempdir().expect("temp dir");
        let servers = detect_servers(dir.path()).expect("servers");
        assert!(servers.iter().any(|s| s.handles(Path::new("src/lib.rs"))));
        assert!(servers.iter().any(|s| s.handles(Path::new("main.py"))));
        assert!(servers.iter().any(|s| s.handles(Path::new("app.ts"))));
        assert!(servers.iter().any(|s| s.handles(Path::new("main.go"))));
    }

    #[test]
    fn diagnostics_are_counted_and_rendered() {
        let diagnostics = FileDiagnostics {
            path: "src/lib.rs".to_owned(),
            server: "rust-analyzer".to_owned(),
            diagnostics: vec![
                LspDiagnostic {
                    line: 3,
                    column: 5,
                    severity: LspSeverity::Error,
                    message: "mismatched types".to_owned(),
                    source: Some("rustc".to_owned()),
                },
                LspDiagnostic {
                    line: 9,
                    column: 1,
                    severity: LspSeverity::Warning,
                    message: "unused variable".to_owned(),
                    source: None,
                },
            ],
        };
        assert_eq!(diagnostics.errors(), 1);
        assert_eq!(diagnostics.warnings(), 1);
        assert_eq!(diagnostics.counts(), "1 error(s), 1 warning(s)");
        let rendered = diagnostics.summary();
        assert!(rendered.contains("src/lib.rs:3:5 error: mismatched types"));
        assert!(rendered.contains("src/lib.rs:9:1 warning: unused variable"));
    }

    #[tokio::test]
    async fn a_file_without_a_server_returns_none() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "hello").expect("write");
        let result = diagnose_file(dir.path(), &file, 100).await.expect("no error");
        assert!(result.is_none());
    }
}
