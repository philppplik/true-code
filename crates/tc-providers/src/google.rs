//! Google Gemini API.
//!
//! The native protocol differs from OpenAI's in three ways this client handles:
//!
//! * Roles are `user` and `model`; the system prompt goes in a separate
//!   `systemInstruction` field rather than in the message list.
//! * Tool calls are `functionCall` parts inside a candidate's content, and tool
//!   results come back as `functionResponse` parts matched by function *name*,
//!   not by id. The mapping from call id to name is rebuilt from the history.
//! * Usage arrives in `usageMetadata` on the last chunk, with cached tokens
//!   counted inside the prompt total, so they are split out before billing.

use std::collections::HashMap;

use eventsource_stream::Eventsource as _;
use futures::StreamExt;
use serde::Deserialize;
use tc_config::ModelInfo;
use tc_core::{Delta, Price, Role, StopReason, ToolCall, Usage};

use crate::{Content, DeltaStream, Provider, ProviderError, Request, truncate_body, without_bom};

/// Client for Google's Gemini API.
#[derive(Debug)]
pub struct Google {
    info: ModelInfo,
    api_key: String,
    http: reqwest::Client,
}

impl Google {
    /// Creates a client for the given model.
    #[must_use]
    pub fn new(info: ModelInfo, api_key: String) -> Self {
        Self { info, api_key, http: reqwest::Client::new() }
    }
}

#[async_trait::async_trait]
impl Provider for Google {
    fn id(&self) -> &str {
        &self.info.id
    }

    fn context_window(&self) -> u32 {
        self.info.context_window
    }

    fn price(&self) -> Price {
        self.info.price_or_free()
    }

    async fn stream(&self, request: Request) -> Result<DeltaStream, ProviderError> {
        let provider = self.info.vendor.id;
        let body = build_body(&self.info.api_model, &request);
        let url = endpoint(&self.info.base_url, &self.info.api_model);

        let mut http_request = self.http.post(url).json(&body);
        if !self.api_key.trim().is_empty() {
            http_request = http_request.header("x-goog-api-key", &self.api_key);
        }
        let response = http_request
            .send()
            .await
            .map_err(|source| ProviderError::Network { provider, source })?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(ProviderError::Api {
                provider,
                status: status.as_u16(),
                body: truncate_body(&body),
            });
        }

        let mut state =
            StreamState { fallback_model: self.info.api_model.clone(), ..State::default() };

        let stream = without_bom(response.bytes_stream())
            .eventsource()
            .flat_map(move |event| {
                let mapped: Vec<Result<Delta, ProviderError>> = match event {
                    Err(err) => {
                        vec![Err(ProviderError::Decode { provider, detail: err.to_string() })]
                    }
                    Ok(event) => match parse_event(&event.data, &mut state) {
                        Ok(deltas) => deltas.into_iter().map(Ok).collect(),
                        Err(detail) => {
                            vec![Err(ProviderError::Decode { provider, detail })]
                        }
                    },
                };
                futures::stream::iter(mapped)
            })
            .boxed();

        Ok(stream)
    }
}

/// Builds the streaming URL, tolerating a base that already carries a version.
fn endpoint(base: &str, model: &str) -> String {
    let base = base.trim_end_matches('/');
    let prefix = if base.ends_with("/v1beta") || base.ends_with("/v1") {
        base.to_owned()
    } else {
        format!("{base}/v1beta")
    };
    format!("{prefix}/models/{model}:streamGenerateContent?alt=sse")
}

/// Builds the JSON request body.
fn build_body(api_model: &str, request: &Request) -> serde_json::Value {
    let mut call_names: HashMap<&str, &str> = HashMap::new();
    for message in &request.messages {
        for block in &message.content {
            if let Content::ToolCall(call) = block {
                call_names.insert(&call.id, &call.name);
            }
        }
    }

    let mut contents = Vec::new();
    for message in &request.messages {
        let role = match message.role {
            Role::System => continue,
            Role::Assistant => "model",
            Role::User => "user",
        };
        let mut parts = Vec::new();
        for block in &message.content {
            match block {
                Content::Text { text } => parts.push(serde_json::json!({ "text": text })),
                Content::ToolCall(call) => parts.push(serde_json::json!({
                    "functionCall": { "name": call.name, "args": call.input }
                })),
                Content::ToolResult(result) => {
                    let name = call_names
                        .get(result.call_id.as_str())
                        .copied()
                        .unwrap_or(result.call_id.as_str());
                    let response = if result.is_error {
                        serde_json::json!({ "error": result.output })
                    } else {
                        serde_json::json!({ "result": result.output })
                    };
                    parts.push(serde_json::json!({
                        "functionResponse": { "name": name, "response": response }
                    }));
                }
            }
        }
        if !parts.is_empty() {
            contents.push(serde_json::json!({ "role": role, "parts": parts }));
        }
    }

    let mut body = serde_json::json!({
        "model": api_model,
        "contents": contents,
        "generationConfig": { "maxOutputTokens": request.max_tokens },
    });

    // Gemini takes a thinking budget; thought parts are already hidden by the
    // stream parser, so only the budget is sent.
    let budget = request.effort.thinking_budget();
    if budget > 0 {
        body["generationConfig"]["thinkingConfig"] = serde_json::json!({
            "thinkingBudget": budget,
            "includeThoughts": false,
        });
    }

    if let Some(system) = &request.system {
        body["systemInstruction"] = serde_json::json!({ "parts": [{ "text": system }] });
    }
    if !request.tools.is_empty() {
        let declarations: Vec<serde_json::Value> = request
            .tools
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.input_schema,
                })
            })
            .collect();
        body["tools"] = serde_json::json!([{ "functionDeclarations": declarations }]);
    }
    body
}

/// Mutable state carried across one stream.
#[derive(Debug, Default)]
struct State {
    announced: bool,
    tool_index: u32,
    saw_tool: bool,
    usage: Usage,
    stop_reason: Option<StopReason>,
    completed: bool,
    fallback_model: String,
}

type StreamState = State;

/// One streamed chunk.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Chunk {
    candidates: Vec<Candidate>,
    #[serde(alias = "usageMetadata")]
    usage_metadata: Option<UsageMetadata>,
    #[serde(alias = "modelVersion")]
    model_version: Option<String>,
    #[serde(alias = "promptFeedback")]
    prompt_feedback: Option<PromptFeedback>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Candidate {
    content: Option<CandidateContent>,
    #[serde(alias = "finishReason")]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CandidateContent {
    parts: Vec<Part>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Part {
    text: Option<String>,
    thought: Option<bool>,
    #[serde(alias = "functionCall")]
    function_call: Option<FunctionCall>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FunctionCall {
    name: String,
    args: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_field_names)]
struct UsageMetadata {
    #[serde(alias = "promptTokenCount")]
    prompt_token_count: u32,
    #[serde(alias = "candidatesTokenCount")]
    candidates_token_count: u32,
    #[serde(alias = "thoughtsTokenCount")]
    thoughts_token_count: u32,
    #[serde(alias = "cachedContentTokenCount")]
    cached_content_token_count: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PromptFeedback {
    #[serde(alias = "blockReason")]
    block_reason: Option<String>,
}

/// Maps one SSE payload to zero or more deltas.
fn parse_event(data: &str, state: &mut State) -> Result<Vec<Delta>, String> {
    if data.trim().is_empty() {
        return Ok(Vec::new());
    }
    let chunk: Chunk = serde_json::from_str(data).map_err(|err| err.to_string())?;
    let mut deltas = Vec::new();

    if let Some(reason) =
        chunk.prompt_feedback.as_ref().and_then(|feedback| feedback.block_reason.as_deref())
    {
        return Err(format!("Google blocked the prompt ({reason})"));
    }

    if !state.announced {
        state.announced = true;
        let model = chunk
            .model_version
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| state.fallback_model.clone());
        deltas.push(Delta::Started { model });
    }

    for candidate in &chunk.candidates {
        if let Some(content) = &candidate.content {
            for part in &content.parts {
                if part.thought == Some(true) {
                    // Thinking summaries are model-internal; showing them as the
                    // answer would confuse the transcript.
                    continue;
                }
                if let Some(text) = &part.text
                    && !text.is_empty()
                {
                    deltas.push(Delta::Text { text: text.clone() });
                }
                if let Some(call) = &part.function_call {
                    state.saw_tool = true;
                    state.tool_index += 1;
                    deltas.push(Delta::ToolCall(ToolCall {
                        id: format!("call_{}", state.tool_index),
                        name: call.name.clone(),
                        input: call.args.clone().unwrap_or_else(|| serde_json::json!({})),
                    }));
                }
            }
        }
        if let Some(reason) = &candidate.finish_reason {
            state.stop_reason = Some(map_stop_reason(reason, state.saw_tool));
        }
    }

    if let Some(usage) = &chunk.usage_metadata {
        state.usage = Usage {
            // Cached tokens are included in the prompt total; split them out so
            // the cache-hit rate is not double-counted.
            input_tokens: usage.prompt_token_count.saturating_sub(usage.cached_content_token_count),
            output_tokens: usage.candidates_token_count.saturating_add(usage.thoughts_token_count),
            cache_read_tokens: usage.cached_content_token_count,
            cache_write_tokens: 0,
        };
    }

    if let Some(stop_reason) = state.stop_reason
        && !state.completed
        && chunk.usage_metadata.is_some()
    {
        state.completed = true;
        deltas.push(Delta::Completed { stop_reason, usage: state.usage });
    }

    Ok(deltas)
}

/// Normalises Gemini finish reasons.
fn map_stop_reason(raw: &str, saw_tool: bool) -> StopReason {
    match raw {
        "STOP" if saw_tool => StopReason::ToolUse,
        "STOP" => StopReason::EndTurn,
        "MAX_TOKENS" => StopReason::MaxTokens,
        _ => StopReason::Other(tc_core::message::OtherReason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToolSchema;
    use tc_core::Message;

    #[test]
    fn the_endpoint_points_at_the_model_stream() {
        assert_eq!(
            endpoint("https://generativelanguage.googleapis.com", "gemini-2.5-flash"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            endpoint("https://proxy.example/v1beta/", "gemini-2.5-pro"),
            "https://proxy.example/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
        );
    }

    #[test]
    fn text_chunks_and_final_usage_become_deltas() {
        let mut state = State { fallback_model: "gemini-2.5-flash".to_owned(), ..State::default() };

        let first = r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"Hallo"}]}}]}"#;
        let deltas = parse_event(first, &mut state).expect("parses");
        assert_eq!(
            deltas,
            vec![
                Delta::Started { model: "gemini-2.5-flash".to_owned() },
                Delta::Text { text: "Hallo".to_owned() },
            ]
        );

        let last = r#"{"candidates":[{"content":{"parts":[{"text":" Welt"}]},"finishReason":"STOP"}],
            "usageMetadata":{"promptTokenCount":100,"candidatesTokenCount":20,"thoughtsTokenCount":5,
            "cachedContentTokenCount":60}}"#;
        let deltas = parse_event(last, &mut state).expect("parses");
        match deltas.as_slice() {
            [Delta::Text { text }, Delta::Completed { stop_reason, usage }] => {
                assert_eq!(text, " Welt");
                assert_eq!(*stop_reason, StopReason::EndTurn);
                assert_eq!(usage.input_tokens, 40);
                assert_eq!(usage.output_tokens, 25);
                assert_eq!(usage.cache_read_tokens, 60);
            }
            other => panic!("unexpected deltas: {other:?}"),
        }
    }

    #[test]
    fn a_function_call_part_becomes_a_tool_call_with_a_unique_id() {
        let mut state = State::default();
        let data = r#"{"candidates":[{"content":{"parts":[
            {"functionCall":{"name":"read_file","args":{"path":"a.rs"}}},
            {"functionCall":{"name":"grep","args":{"pattern":"fn"}}}
        ]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":2}}"#;
        let deltas = parse_event(data, &mut state).expect("parses");

        let calls: Vec<&ToolCall> = deltas
            .iter()
            .filter_map(|delta| match delta {
                Delta::ToolCall(call) => Some(call),
                _ => None,
            })
            .collect();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].input["path"], "a.rs");
        assert_eq!(calls[1].id, "call_2");
        assert!(matches!(
            deltas.last(),
            Some(Delta::Completed { stop_reason: StopReason::ToolUse, .. })
        ));
    }

    #[test]
    fn thought_parts_are_not_shown_as_the_answer() {
        let mut state = State { announced: true, ..State::default() };
        let data = r#"{"candidates":[{"content":{"parts":[
            {"text":"thinking...","thought":true},{"text":"answer"}
        ]}}]}"#;
        let deltas = parse_event(data, &mut state).expect("parses");
        assert_eq!(deltas, vec![Delta::Text { text: "answer".to_owned() }]);
    }

    #[test]
    fn a_blocked_prompt_is_reported_rather_than_silently_empty() {
        let mut state = State::default();
        let data = r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#;
        let error = parse_event(data, &mut state).expect_err("blocked");
        assert!(error.contains("SAFETY"));
    }

    #[test]
    fn the_system_prompt_and_tools_use_gemini_fields() {
        let mut request = Request::new(Some("be terse".to_owned()), vec![Message::user("hi")]);
        request.tools = vec![ToolSchema {
            name: "read_file".to_owned(),
            description: "Read a file".to_owned(),
            input_schema: serde_json::json!({ "type": "object" }),
        }];
        let body = build_body("gemini-2.5-flash", &request);

        assert_eq!(body["systemInstruction"]["parts"][0]["text"], "be terse");
        assert_eq!(body["tools"][0]["functionDeclarations"][0]["name"], "read_file");
        assert_eq!(body["contents"][0]["role"], "user");
        assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
    }

    #[test]
    fn tool_results_are_matched_by_function_name() {
        let call = ToolCall {
            id: "call_1".to_owned(),
            name: "read_file".to_owned(),
            input: serde_json::json!({ "path": "a.rs" }),
        };
        let request = Request::new(
            None,
            vec![
                Message { role: Role::Assistant, content: vec![Content::ToolCall(call)] },
                Message::tool_results(vec![tc_core::ToolResult {
                    call_id: "call_1".to_owned(),
                    output: "fn main() {}".to_owned(),
                    is_error: false,
                }]),
            ],
        );
        let body = build_body("gemini-2.5-flash", &request);

        assert_eq!(body["contents"][0]["role"], "model");
        assert_eq!(body["contents"][0]["parts"][0]["functionCall"]["name"], "read_file");
        assert_eq!(body["contents"][1]["parts"][0]["functionResponse"]["name"], "read_file");
        assert_eq!(
            body["contents"][1]["parts"][0]["functionResponse"]["response"]["result"],
            "fn main() {}"
        );
    }
}
