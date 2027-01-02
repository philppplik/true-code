//! Local hub: an OpenAI-compatible HTTP endpoint on loopback.
//!
//! One local endpoint for provider routing and streams. Editors and other
//! tools speak the OpenAI chat-completions protocol to it, and true-code routes
//! each request to the configured provider (or to the provider named in the
//! model field) with streaming or a single JSON response.
//!
//! Security properties:
//!
//! - Binds `127.0.0.1` only. It is never reachable from other machines.
//! - Optional bearer token (`--token` or `TRUECODE_HUB_TOKEN`); when set every
//!   `/v1/*` request needs `Authorization: Bearer <token>`.
//! - Keys stay in true-code's own environment/keyring lookup; they are never
//!   returned to the client.
//! - The hub exposes no shell, file or MCP tool execution. Tool use stays in
//!   the CLI/TUI; the separate `truecode mcp-server` command exposes read-only
//!   tools over stdio.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Context as _;
use futures::StreamExt as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tc_config::Config;
use tc_core::{Delta, Message, StopReason, Usage};
use tc_providers::{DEFAULT_MAX_TOKENS, Request, provider_for};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Maximum accepted header block in bytes.
const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Maximum accepted request body in bytes.
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Options for `truecode hub`.
#[derive(Debug, Clone)]
pub struct HubOptions {
    /// Project directory the server was started in.
    pub cwd: PathBuf,
    /// Loopback port to listen on.
    pub port: u16,
    /// Optional bearer token.
    pub token: Option<String>,
}

/// Shared server state.
#[derive(Debug)]
pub struct HubState {
    /// Project directory.
    pub cwd: PathBuf,
    /// Resolved configuration.
    pub config: Config,
    /// Optional bearer token.
    pub token: Option<String>,
}

/// A parsed HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// Uppercase method.
    pub method: String,
    /// Path without the query string.
    pub path: String,
    /// Headers with lowercase names.
    pub headers: BTreeMap<String, String>,
    /// Raw body bytes.
    pub body: Vec<u8>,
}

/// One OpenAI-style chat message.
#[derive(Debug, Clone, Deserialize)]
pub struct ChatMessage {
    /// Role: system, developer, user or assistant.
    pub role: String,
    /// Text content or an array of text parts.
    #[serde(default)]
    pub content: Option<ChatContent>,
}

/// Message content in either supported shape.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ChatContent {
    /// Plain string content.
    Text(String),
    /// Array of typed parts.
    Parts(Vec<ChatPart>),
}

/// One typed content part.
#[derive(Debug, Clone, Deserialize)]
pub struct ChatPart {
    /// Part type, e.g. `text`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// Text value.
    pub text: Option<String>,
}

/// Parsed chat-completions request.
#[derive(Debug, Clone, Deserialize)]
pub struct ChatRequest {
    /// Requested model; defaults to the configured model.
    #[serde(default)]
    pub model: Option<String>,
    /// Conversation messages.
    pub messages: Vec<ChatMessage>,
    /// Whether to stream SSE chunks.
    #[serde(default)]
    pub stream: Option<bool>,
    /// Optional output cap.
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

/// Starts the hub on loopback and serves until the process is stopped.
pub async fn serve(options: HubOptions, config: Config) -> anyhow::Result<()> {
    let addr = SocketAddr::from(([127, 0, 0, 1], options.port));
    let listener = TcpListener::bind(addr).await.with_context(|| format!("cannot bind {addr}"))?;
    let token =
        options.token.map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
    let state = Arc::new(HubState { cwd: options.cwd, config, token });
    println!("true-code hub listening on http://{addr}");
    println!("  GET  /health");
    println!("  GET  /v1/models");
    println!("  POST /v1/chat/completions   (stream: true supported)");
    if state.token.is_some() {
        println!("  auth: Authorization: Bearer <token> required for /v1/*");
    } else {
        println!("  auth: none (loopback only; set --token to require a bearer token)");
    }
    println!("  model: `truecode` or `provider/model`, e.g. `openai/gpt-4.1-mini`");
    println!("  editor MCP: truecode -C <project> mcp-server");
    serve_listener(listener, state).await
}

/// Accepts connections forever on one listener.
pub async fn serve_listener(listener: TcpListener, state: Arc<HubState>) -> anyhow::Result<()> {
    loop {
        let (stream, _peer) = listener.accept().await.context("accept failed")?;
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(err) = handle_connection(stream, state).await {
                tracing::debug!(error = %err, "hub connection ended");
            }
        });
    }
}

/// Parses a complete HTTP/1.x request from raw bytes.
pub fn parse_http_request(raw: &[u8]) -> Result<HttpRequest, String> {
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "incomplete HTTP headers".to_owned())?;
    if header_end > MAX_HEADER_BYTES {
        return Err("HTTP headers too large".to_owned());
    }
    let head =
        std::str::from_utf8(&raw[..header_end]).map_err(|_| "headers are not UTF-8".to_owned())?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or_else(|| "missing request line".to_owned())?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or_else(|| "missing method".to_owned())?.to_ascii_uppercase();
    let target = parts.next().ok_or_else(|| "missing request target".to_owned())?;
    let path = target.split('?').next().unwrap_or(target).to_owned();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let content_length = headers.get("content-length").map_or(Ok(0usize), |value| {
        value.parse::<usize>().map_err(|_| "invalid Content-Length".to_owned())
    })?;
    if content_length > MAX_BODY_BYTES {
        return Err("request body too large".to_owned());
    }
    let body_start = header_end + 4;
    let available = raw.len().saturating_sub(body_start);
    if available < content_length {
        return Err("incomplete request body".to_owned());
    }
    Ok(HttpRequest {
        method,
        path,
        headers,
        body: raw[body_start..body_start + content_length].to_vec(),
    })
}

async fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = stream.read(&mut chunk).await.map_err(|err| format!("read failed: {err}"))?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let head_len = position + 4;
            if head_len > MAX_HEADER_BYTES {
                return Err("HTTP headers too large".to_owned());
            }
            let head = std::str::from_utf8(&buffer[..position]).unwrap_or("");
            let content_length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    if name.trim().eq_ignore_ascii_case("content-length") {
                        value.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            if content_length > MAX_BODY_BYTES {
                return Err("request body too large".to_owned());
            }
            if buffer.len() >= head_len + content_length {
                break;
            }
        }
        if buffer.len() > MAX_HEADER_BYTES + MAX_BODY_BYTES {
            return Err("request too large".to_owned());
        }
    }
    parse_http_request(&buffer)
}

fn error_body(kind: &str, message: &str) -> Value {
    json!({ "error": { "message": message, "type": kind } })
}

async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: authorization, content-type\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nX-Truecode-Hub: 1\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

async fn write_json(stream: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let text = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    write_response(stream, status, "application/json", &text).await
}

fn authorized(state: &HubState, request: &HttpRequest) -> bool {
    match &state.token {
        None => true,
        Some(token) => request
            .headers
            .get("authorization")
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|value| value.trim() == token),
    }
}

/// Chooses the effective configuration for a requested model id.
///
/// `truecode`, an empty value and the configured model use the configured
/// provider. `provider/model` switches to that vendor when the prefix is a
/// known provider. Anything else is tried as a model id of the configured
/// provider (useful for OpenRouter and local servers).
pub fn config_for_model(base: &Config, requested: Option<&str>) -> Result<Config, String> {
    let Some(raw) = requested.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(base.clone());
    };
    if raw == "truecode" || raw == "true-code" || raw == base.model {
        return Ok(base.clone());
    }
    if let Some((prefix, rest)) = raw.split_once('/')
        && !rest.is_empty()
        && tc_config::vendor(prefix).is_some()
    {
        let mut candidate = base.clone();
        prefix.clone_into(&mut candidate.provider);
        rest.clone_into(&mut candidate.model);
        if candidate.model_info().is_ok() {
            return Ok(candidate);
        }
    }
    let mut candidate = base.clone();
    raw.clone_into(&mut candidate.model);
    candidate.model_info().map_err(|_| {
        format!(
            "unknown model `{raw}` for provider `{}`; use `provider/model` or `truecode`",
            base.provider
        )
    })?;
    Ok(candidate)
}

/// Converts OpenAI chat messages into a system prompt plus true-code messages.
pub fn messages_from_openai(
    messages: &[ChatMessage],
) -> Result<(Option<String>, Vec<Message>), String> {
    let mut system_parts = Vec::new();
    let mut out = Vec::new();
    for message in messages {
        let text = match &message.content {
            None => String::new(),
            Some(ChatContent::Text(text)) => text.clone(),
            Some(ChatContent::Parts(parts)) => {
                let mut collected = String::new();
                for part in parts {
                    if let Some(kind) = part.kind.as_deref()
                        && kind != "text"
                    {
                        return Err(format!(
                            "content part `{kind}` is not supported by the local hub"
                        ));
                    }
                    if let Some(value) = &part.text {
                        collected.push_str(value);
                    }
                }
                collected
            }
        };
        match message.role.to_ascii_lowercase().as_str() {
            "system" | "developer" => system_parts.push(text),
            "user" => out.push(Message::user(text)),
            "assistant" => out.push(Message::assistant(text)),
            "tool" | "function" => {
                return Err(
                    "tool/function messages are not supported by the local hub; tool use runs in the CLI/TUI"
                        .to_owned(),
                );
            }
            other => return Err(format!("unsupported message role `{other}`")),
        }
    }
    if out.is_empty() {
        return Err("messages need at least one user or assistant message".to_owned());
    }
    let system = if system_parts.iter().all(String::is_empty) {
        None
    } else {
        Some(system_parts.join("\n\n"))
    };
    Ok((system, out))
}

fn stop_reason_label(reason: StopReason) -> &'static str {
    match reason {
        StopReason::EndTurn
        | StopReason::StopSequence
        | StopReason::Aborted
        | StopReason::Other(_) => "stop",
        StopReason::ToolUse => "tool_calls",
        StopReason::MaxTokens => "length",
    }
}

fn completion_id() -> String {
    let counter = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("chatcmpl-tc{}{}", chrono::Utc::now().timestamp_millis(), counter)
}

fn tool_call_json(call: &tc_core::ToolCall) -> Value {
    json!({
        "id": call.id,
        "type": "function",
        "function": { "name": call.name, "arguments": call.input.to_string() }
    })
}

fn usage_json(usage: Usage) -> Value {
    let prompt = usage.total_input();
    let completion = usage.output_tokens;
    json!({ "prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion })
}

fn chat_chunk(
    id: &str,
    created: i64,
    model: &str,
    delta: &Value,
    finish_reason: Option<&str>,
    usage: Option<Usage>,
) -> Value {
    let mut chunk = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{ "index": 0, "delta": delta, "finish_reason": finish_reason }]
    });
    if let Some(usage) = usage {
        chunk["usage"] = usage_json(usage);
    }
    chunk
}

async fn write_chunk(stream: &mut TcpStream, data: &str) -> std::io::Result<()> {
    let framed = format!("{:x}\r\n{data}\r\n", data.len());
    stream.write_all(framed.as_bytes()).await
}

async fn sse_data(stream: &mut TcpStream, value: &Value) -> std::io::Result<()> {
    write_chunk(stream, &format!("data: {value}\n\n")).await
}

async fn chat_completions(
    state: &HubState,
    request: &HttpRequest,
    stream: &mut TcpStream,
) -> std::io::Result<()> {
    let parsed: ChatRequest = match serde_json::from_slice(&request.body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return write_json(
                stream,
                400,
                &error_body("invalid_request_error", &format!("invalid JSON body: {err}")),
            )
            .await;
        }
    };
    let routed = match config_for_model(&state.config, parsed.model.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            return write_json(stream, 400, &error_body("invalid_request_error", &message)).await;
        }
    };
    let (system, messages) = match messages_from_openai(&parsed.messages) {
        Ok(converted) => converted,
        Err(message) => {
            return write_json(stream, 400, &error_body("invalid_request_error", &message)).await;
        }
    };
    let info = match routed.model_info() {
        Ok(info) => info,
        Err(err) => {
            return write_json(stream, 400, &error_body("invalid_request_error", &err.to_string()))
                .await;
        }
    };
    let api_key = match routed.api_key() {
        Ok(key) => key,
        Err(err) => {
            return write_json(stream, 400, &error_body("invalid_request_error", &err.to_string()))
                .await;
        }
    };
    let provider = provider_for(info, api_key);
    let model_name = provider.id().to_owned();
    let mut provider_request = Request::new(system, messages).with_effort(routed.effort);
    provider_request.max_tokens = parsed.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS).clamp(1, 32_000);
    let mut deltas = match provider.stream(provider_request).await {
        Ok(stream) => stream,
        Err(err) => {
            return write_json(stream, 502, &error_body("server_error", &err.explain())).await;
        }
    };
    if parsed.stream.unwrap_or(false) {
        return stream_chat(stream, &mut deltas, &model_name).await;
    }

    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut usage = Usage::default();
    let mut stop_reason = StopReason::EndTurn;
    while let Some(item) = deltas.next().await {
        match item {
            Ok(Delta::Text { text: piece }) => text.push_str(&piece),
            Ok(Delta::ToolCall(call)) => tool_calls.push(call),
            Ok(Delta::Completed { stop_reason: reason, usage: final_usage }) => {
                stop_reason = reason;
                usage = final_usage;
            }
            Ok(Delta::Started { .. }) => {}
            Err(err) => {
                return write_json(stream, 502, &error_body("server_error", &err.explain())).await;
            }
        }
    }
    let mut message = json!({ "role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) } });
    if !tool_calls.is_empty() {
        message["tool_calls"] = json!(tool_calls.iter().map(tool_call_json).collect::<Vec<_>>());
    }
    let body = json!({
        "id": completion_id(),
        "object": "chat.completion",
        "created": chrono::Utc::now().timestamp(),
        "model": model_name,
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": stop_reason_label(stop_reason)
        }],
        "usage": usage_json(usage)
    });
    write_json(stream, 200, &body).await
}

async fn stream_chat(
    stream: &mut TcpStream,
    deltas: &mut tc_providers::DeltaStream,
    model: &str,
) -> std::io::Result<()> {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\nTransfer-Encoding: chunked\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: authorization, content-type\r\nX-Truecode-Hub: 1\r\n\r\n";
    stream.write_all(head.as_bytes()).await?;
    let id = completion_id();
    let created = chrono::Utc::now().timestamp();
    sse_data(stream, &chat_chunk(&id, created, model, &json!({ "role": "assistant" }), None, None))
        .await?;
    let mut tool_index = 0usize;
    while let Some(item) = deltas.next().await {
        match item {
            Ok(Delta::Text { text }) => {
                sse_data(
                    stream,
                    &chat_chunk(&id, created, model, &json!({ "content": text }), None, None),
                )
                .await?;
            }
            Ok(Delta::ToolCall(call)) => {
                let delta = json!({
                    "tool_calls": [{
                        "index": tool_index,
                        "id": call.id,
                        "type": "function",
                        "function": { "name": call.name, "arguments": call.input.to_string() }
                    }]
                });
                tool_index += 1;
                sse_data(stream, &chat_chunk(&id, created, model, &delta, None, None)).await?;
            }
            Ok(Delta::Completed { stop_reason, usage }) => {
                sse_data(
                    stream,
                    &chat_chunk(
                        &id,
                        created,
                        model,
                        &json!({}),
                        Some(stop_reason_label(stop_reason)),
                        Some(usage),
                    ),
                )
                .await?;
            }
            Ok(Delta::Started { .. }) => {}
            Err(err) => {
                sse_data(stream, &error_body("server_error", &err.explain())).await?;
                break;
            }
        }
    }
    write_chunk(stream, "data: [DONE]\n\n").await?;
    stream.write_all(b"0\r\n\r\n").await?;
    stream.flush().await
}

fn models_json(state: &HubState) -> Value {
    let now = chrono::Utc::now().timestamp();
    let mut data: Vec<Value> = Vec::new();
    for info in tc_config::catalog::catalog() {
        data.push(json!({
            "id": info.id,
            "object": "model",
            "created": now,
            "owned_by": info.vendor.id
        }));
    }
    let configured = json!({
        "id": state.config.model,
        "object": "model",
        "created": now,
        "owned_by": state.config.provider
    });
    if !data
        .iter()
        .any(|entry| entry.get("id").and_then(Value::as_str) == Some(state.config.model.as_str()))
    {
        data.push(configured);
    }
    data.push(
        json!({ "id": "truecode", "object": "model", "created": now, "owned_by": "truecode" }),
    );
    json!({ "object": "list", "data": data })
}

async fn handle_connection(mut stream: TcpStream, state: Arc<HubState>) -> std::io::Result<()> {
    let request = match read_http_request(&mut stream).await {
        Ok(request) => request,
        Err(message) => {
            return write_json(&mut stream, 400, &error_body("invalid_request_error", &message))
                .await;
        }
    };
    if request.method == "OPTIONS" {
        return write_response(&mut stream, 204, "text/plain", b"").await;
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/health") => {
            let body = json!({
                "status": "ok",
                "name": "truecode-hub",
                "version": env!("CARGO_PKG_VERSION"),
                "cwd": state.cwd.display().to_string(),
                "auth": state.token.is_some()
            });
            write_json(&mut stream, 200, &body).await
        }
        ("GET", "/v1/models") => {
            if !authorized(&state, &request) {
                return write_json(
                    &mut stream,
                    401,
                    &error_body("authentication_error", "missing or invalid bearer token"),
                )
                .await;
            }
            write_json(&mut stream, 200, &models_json(&state)).await
        }
        ("POST", "/v1/chat/completions") => {
            if !authorized(&state, &request) {
                return write_json(
                    &mut stream,
                    401,
                    &error_body("authentication_error", "missing or invalid bearer token"),
                )
                .await;
            }
            chat_completions(&state, &request, &mut stream).await
        }
        (_, path) if path.starts_with("/v1/") => {
            if !authorized(&state, &request) {
                return write_json(
                    &mut stream,
                    401,
                    &error_body("authentication_error", "missing or invalid bearer token"),
                )
                .await;
            }
            write_json(
                &mut stream,
                404,
                &error_body("invalid_request_error", &format!("unknown endpoint {path}")),
            )
            .await
        }
        ("GET", "/") => {
            let body = json!({
                "name": "truecode-hub",
                "endpoints": ["/health", "/v1/models", "/v1/chat/completions"]
            });
            write_json(&mut stream, 200, &body).await
        }
        _ => {
            write_json(&mut stream, 405, &error_body("invalid_request_error", "method not allowed"))
                .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_config() -> Config {
        Config {
            provider: "anthropic".to_owned(),
            model: "claude-haiku-4-5".to_owned(),
            ..Config::default()
        }
    }

    #[test]
    fn parsing_a_get_request_extracts_method_path_and_headers() {
        let raw = b"GET /v1/models?limit=5 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer abc\r\n\r\n";
        let request = parse_http_request(raw).expect("parses");
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/v1/models");
        assert_eq!(request.headers.get("authorization").map(String::as_str), Some("Bearer abc"));
        assert!(request.body.is_empty());
    }

    #[test]
    fn parsing_a_post_reads_exactly_content_length_bytes() {
        let body = br#"{"model":"truecode"}"#;
        let mut raw = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        raw.extend_from_slice(body);
        let request = parse_http_request(&raw).expect("parses");
        assert_eq!(request.method, "POST");
        assert_eq!(request.body, body);
        assert!(parse_http_request(b"POST / HTTP/1.1\r\nContent-Length: 99\r\n\r\n{}").is_err());
        assert!(parse_http_request(b"bogus").is_err());
    }

    #[test]
    fn model_routing_uses_provider_prefix_and_configured_defaults() {
        let base = base_config();
        let default = config_for_model(&base, None).expect("default");
        assert_eq!(default.provider, "anthropic");
        let alias = config_for_model(&base, Some("truecode")).expect("alias");
        assert_eq!(alias.model, base.model);
        let routed = config_for_model(&base, Some("openai/gpt-4.1-mini")).expect("routed");
        assert_eq!(routed.provider, "openai");
        assert_eq!(routed.model, "gpt-4.1-mini");
        assert!(config_for_model(&base, Some("no-such-provider/x")).is_err());
    }

    #[test]
    fn openai_messages_convert_roles_and_parts_and_reject_tools() {
        let messages = vec![
            ChatMessage {
                role: "system".to_owned(),
                content: Some(ChatContent::Text("Be brief.".to_owned())),
            },
            ChatMessage {
                role: "user".to_owned(),
                content: Some(ChatContent::Parts(vec![
                    ChatPart { kind: Some("text".to_owned()), text: Some("hello ".to_owned()) },
                    ChatPart { kind: Some("text".to_owned()), text: Some("world".to_owned()) },
                ])),
            },
            ChatMessage {
                role: "assistant".to_owned(),
                content: Some(ChatContent::Text("hi".to_owned())),
            },
        ];
        let (system, converted) = messages_from_openai(&messages).expect("converts");
        assert_eq!(system.as_deref(), Some("Be brief."));
        assert_eq!(converted.len(), 2);
        assert_eq!(converted[0].text_content(), "hello world");
        let tool = vec![ChatMessage {
            role: "tool".to_owned(),
            content: Some(ChatContent::Text("{}".to_owned())),
        }];
        assert!(messages_from_openai(&tool).is_err());
        let empty: Vec<ChatMessage> = Vec::new();
        assert!(messages_from_openai(&empty).is_err());
    }

    #[test]
    fn stop_reasons_and_usage_map_to_openai_shapes() {
        assert_eq!(stop_reason_label(StopReason::EndTurn), "stop");
        assert_eq!(stop_reason_label(StopReason::MaxTokens), "length");
        assert_eq!(stop_reason_label(StopReason::ToolUse), "tool_calls");
        let usage = Usage {
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: 3,
            cache_write_tokens: 2,
        };
        let value = usage_json(usage);
        assert_eq!(value["prompt_tokens"], 15);
        assert_eq!(value["completion_tokens"], 5);
        assert_eq!(value["total_tokens"], 20);
    }

    #[tokio::test]
    async fn health_and_auth_work_over_a_real_loopback_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let state = Arc::new(HubState {
            cwd: PathBuf::from("."),
            config: base_config(),
            token: Some("secret-token".to_owned()),
        });
        let server = tokio::spawn(serve_listener(listener, state));
        let mut stream = TcpStream::connect(addr).await.expect("connect");
        stream
            .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n")
            .await
            .expect("write");
        let mut response = String::new();
        let mut buf = [0u8; 2048];
        loop {
            let n = stream.read(&mut buf).await.expect("read");
            if n == 0 {
                break;
            }
            response.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        assert!(response.contains("\"name\":\"truecode-hub\""));
        let body = response.split("\r\n\r\n").nth(1).unwrap_or("");

        let mut stream = TcpStream::connect(addr).await.expect("connect");
        stream
            .write_all(b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .expect("write");
        let mut response = String::new();
        loop {
            let n = stream.read(&mut buf).await.expect("read");
            if n == 0 {
                break;
            }
            response.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        assert!(response.starts_with("HTTP/1.1 401 Unauthorized"), "{response}");
        assert!(body.contains("\"status\":\"ok\""));
        server.abort();
    }

    #[tokio::test]
    async fn authorized_models_list_returns_catalog_and_configured_model() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let state =
            Arc::new(HubState { cwd: PathBuf::from("."), config: base_config(), token: None });
        let server = tokio::spawn(serve_listener(listener, state));
        let mut stream = TcpStream::connect(addr).await.expect("connect");
        stream
            .write_all(b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .expect("write");
        let mut response = String::new();
        let mut buf = [0u8; 8192];
        loop {
            let n = stream.read(&mut buf).await.expect("read");
            if n == 0 {
                break;
            }
            response.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        assert!(response.contains("\"object\":\"list\""));
        assert!(response.contains("truecode"));
        server.abort();
    }
}
