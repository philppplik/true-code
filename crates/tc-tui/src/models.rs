//! Model choices for the `/model` picker.
//!
//! Built-in choices come from the catalogue in `tc-config`, so the picker works
//! offline. For OpenRouter the live `/api/v1/models` list is fetched in the
//! background and cached in the user config folder, which brings in every model
//! and router the gateway currently serves — including image, video, audio and
//! decision models — without a restart or a manual lookup.

use std::path::PathBuf;

use tc_config::{ModelRole, catalog};
use tc_core::Price;

/// One selectable model in the picker.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelChoice {
    /// Identifier passed to `/model <id>` (the provider's own model id).
    pub id: String,
    /// Human-readable name when known.
    pub name: String,
    /// Chat, router, image, video, audio or decision.
    pub role: ModelRole,
    /// Context window in tokens.
    pub context: u32,
    /// Input modalities accepted.
    pub input: Vec<String>,
    /// Output modalities produced.
    pub output: Vec<String>,
    /// Indicative prompt price in USD per million tokens.
    pub prompt_per_mtok: Option<f64>,
    /// Indicative completion price in USD per million tokens.
    pub completion_per_mtok: Option<f64>,
    /// Whether the model is free.
    pub free: bool,
}

impl ModelChoice {
    /// Short badge text for the model's role.
    #[must_use]
    pub fn role_tag(&self) -> String {
        self.role.label().to_owned()
    }

    /// Modality summary such as `text+image→text`.
    #[must_use]
    pub fn modalities(&self) -> String {
        format!("{}→{}", self.input.join("+"), self.output.join("+"))
    }

    /// Context window formatted compactly, e.g. `1.0M` or `200k`.
    #[must_use]
    pub fn context_label(&self) -> String {
        self.context_label_fmt()
    }

    /// Formats the context window without float casts that clippy dislikes.
    fn context_label_fmt(&self) -> String {
        if self.context >= 1_000_000 {
            format!("{:.1}M", f64::from(self.context) / 1_000_000.0)
        } else if self.context >= 1_000 {
            format!("{}k", self.context / 1_000)
        } else {
            self.context.to_string()
        }
    }

    /// Price label such as `$3/$15` or `free` or `dynamic`.
    #[must_use]
    pub fn price_label(&self) -> String {
        if self.free {
            return "free".to_owned();
        }
        match (self.prompt_per_mtok, self.completion_per_mtok) {
            (Some(input), Some(output)) => format!("${input:.2}/${output:.2}"),
            _ => "dynamic".to_owned(),
        }
    }
}

/// User config folder path used for the OpenRouter cache.
#[must_use]
pub fn cache_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "true-code")
        .map(|dirs| dirs.config_dir().join("openrouter-models.json"))
}

/// Loads cached OpenRouter models, if a refresh has ever succeeded.
#[must_use]
pub fn cached_openrouter() -> Vec<ModelChoice> {
    let Some(path) = cache_path() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_openrouter(&raw)
}

/// Fetches the live OpenRouter model list and writes it to the user cache.
///
/// Network failures are returned as text; the caller only logs them, because the
/// built-in catalogue still works offline.
pub async fn refresh_openrouter(api_key: &str) -> Result<usize, String> {
    let mut request = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|err| err.to_string())?
        .get("https://openrouter.ai/api/v1/models")
        .header("HTTP-Referer", "https://github.com/philppplik/true-code")
        .header("X-Title", "true-code");
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key);
    }
    let response = request.send().await.map_err(|err| err.to_string())?;
    if !response.status().is_success() {
        return Err(format!("OpenRouter returned HTTP {}", response.status().as_u16()));
    }
    let body = response.text().await.map_err(|err| err.to_string())?;
    let count = parse_openrouter(&body).len();
    if count == 0 {
        return Err("OpenRouter returned an empty model list".to_owned());
    }
    let Some(path) = cache_path() else {
        return Ok(count);
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    std::fs::write(&path, body).map_err(|err| err.to_string())?;
    Ok(count)
}

/// Parses the OpenRouter `/api/v1/models` payload.
#[must_use]
pub fn parse_openrouter(raw: &str) -> Vec<ModelChoice> {
    let Ok(document) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(items) = document.get("data").and_then(|data| data.as_array()) else {
        return Vec::new();
    };
    let mut choices = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.get("id").and_then(|id| id.as_str()) else {
            continue;
        };
        let name = item.get("name").and_then(|name| name.as_str()).unwrap_or(id).to_owned();
        let context = item
            .get("context_length")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(128_000);
        let architecture = item.get("architecture");
        let input = strings(architecture.and_then(|arch| arch.get("input_modalities")));
        let output = strings(architecture.and_then(|arch| arch.get("output_modalities")));
        let output = if output.is_empty() { vec!["text".to_owned()] } else { output };
        let role = if id.starts_with("openrouter/") {
            ModelRole::Router
        } else {
            ModelRole::from_output(&output)
        };
        let pricing = item.get("pricing");
        let prompt = price(pricing.and_then(|value| value.get("prompt")));
        let completion = price(pricing.and_then(|value| value.get("completion")));
        let free = prompt == Some(0.0) && completion == Some(0.0);
        choices.push(ModelChoice {
            id: id.to_owned(),
            name,
            role,
            context,
            input: if input.is_empty() { vec!["text".to_owned()] } else { input },
            output,
            prompt_per_mtok: prompt,
            completion_per_mtok: completion,
            free,
        });
    }
    choices
}

/// Reads a JSON array of modality strings.
fn strings(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(|value| value.as_array())
        .map(|items| {
            items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

/// Converts OpenRouter's per-token price string to USD per million tokens.
///
/// A negative price means dynamic routing (the router decides per request), so it
/// is reported as unknown rather than as a fake zero.
fn price(value: Option<&serde_json::Value>) -> Option<f64> {
    let raw = match value? {
        serde_json::Value::String(text) => text.parse::<f64>().ok()?,
        serde_json::Value::Number(number) => number.as_f64()?,
        _ => return None,
    };
    if !raw.is_finite() || raw < 0.0 {
        return None;
    }
    Some(raw * 1_000_000.0)
}

/// Builds the picker choices for the active provider, filtered by `query`.
#[must_use]
pub fn choices(provider: &str, query: &str) -> Vec<ModelChoice> {
    let mut out: Vec<ModelChoice> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for info in catalog::catalog_for(provider) {
        let choice = from_info(&info);
        if seen.insert(choice.id.clone()) {
            out.push(choice);
        }
    }

    if provider == "openrouter" {
        for choice in cached_openrouter() {
            if !seen.insert(choice.id.clone()) {
                // Prefer the live entry: it may know modalities the built-in
                // snapshot does not.
                if let Some(existing) = out.iter_mut().find(|item| item.id == choice.id) {
                    *existing = choice;
                }
                continue;
            }
            out.push(choice);
        }
    }

    let needle = query.trim().to_ascii_lowercase();
    if !needle.is_empty() {
        let mut matched: Vec<ModelChoice> = out
            .into_iter()
            .filter(|choice| {
                choice.id.to_ascii_lowercase().contains(&needle)
                    || choice.name.to_ascii_lowercase().contains(&needle)
            })
            .collect();
        // Prefix matches on the id come first; everything else keeps its order.
        matched.sort_by_key(|choice| {
            let id = choice.id.to_ascii_lowercase();
            if id.starts_with(&needle) {
                0
            } else if id.contains(&needle) {
                1
            } else {
                2
            }
        });
        out = matched;
    }
    out
}

/// Converts a catalogue entry into a picker choice.
fn from_info(info: &tc_config::ModelInfo) -> ModelChoice {
    let price: Option<Price> = info.price;
    ModelChoice {
        id: info.api_model.clone(),
        name: info.id.clone(),
        role: info.role,
        context: info.context_window,
        input: info.input_modalities.clone(),
        output: info.output_modalities.clone(),
        prompt_per_mtok: price.map(|price| price.input_per_mtok),
        completion_per_mtok: price.map(|price| price.output_per_mtok),
        free: info.is_free(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openrouter_payloads_parse_routers_and_modalities() {
        let raw = r#"{"data":[
            {"id":"openrouter/auto","name":"Auto Router","context_length":2000000,
             "architecture":{"input_modalities":["text","image"],"output_modalities":["text","image"]},
             "pricing":{"prompt":"-1","completion":"-1"}},
            {"id":"google/gemini-3-pro-image","name":"Nano Banana Pro","context_length":131072,
             "architecture":{"input_modalities":["image","text"],"output_modalities":["image","text"]},
             "pricing":{"prompt":"0.000002","completion":"0.000012"}},
            {"id":"openai/gpt-audio","name":"GPT Audio","context_length":128000,
             "architecture":{"input_modalities":["text","audio"],"output_modalities":["text","audio"]},
             "pricing":{"prompt":"0.0000025","completion":"0.00001"}},
            {"id":"some/free-model:free","name":"Free","context_length":8000,
             "architecture":{"input_modalities":["text"],"output_modalities":["text"]},
             "pricing":{"prompt":"0","completion":"0"}}
        ]}"#;
        let choices = parse_openrouter(raw);
        assert_eq!(choices.len(), 4);
        assert_eq!(choices[0].role, ModelRole::Router);
        assert_eq!(choices[0].price_label(), "dynamic");
        assert_eq!(choices[1].role, ModelRole::Image);
        assert_eq!(choices[1].modalities(), "image+text→image+text");
        assert_eq!(choices[1].context_label(), "131k");
        assert_eq!(choices[2].role, ModelRole::Audio);
        assert!(choices[3].free);
        assert_eq!(choices[3].price_label(), "free");
    }

    #[test]
    fn malformed_cache_data_is_ignored_instead_of_panicking() {
        assert!(parse_openrouter("not json").is_empty());
        assert!(parse_openrouter("{}").is_empty());
    }

    #[test]
    fn built_in_choices_include_openrouter_routers_and_media_models() {
        let all = choices("openrouter", "");
        assert!(all.iter().any(|choice| choice.id == "openrouter/auto"));
        assert!(all.iter().any(|choice| choice.role == ModelRole::Image));
        assert!(all.iter().any(|choice| choice.role == ModelRole::Video));
        assert!(all.iter().any(|choice| choice.role == ModelRole::Audio));
        assert!(all.iter().any(|choice| choice.role == ModelRole::Decision));

        let filtered = choices("openrouter", "auto");
        assert!(filtered.iter().all(|choice| {
            choice.id.to_ascii_lowercase().contains("auto")
                || choice.name.to_ascii_lowercase().contains("auto")
        }));
    }
}
