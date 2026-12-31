//! The live model catalogue.
//!
//! `truecode models` for a gateway has to be a live question: OpenRouter proxies
//! hundreds of models and the list changes weekly, so a compiled-in table would
//! be wrong the day it shipped. Being offline degrades rather than fails: it
//! says the list cannot be fetched.

use std::time::Duration;

/// OpenRouter's public model list. No key needed.
const OPENROUTER_MODELS: &str = "https://openrouter.ai/api/v1/models";

/// Long enough for a slow connection, short enough not to feel hung.
const TIMEOUT: Duration = Duration::from_secs(15);

/// GitHub rejects requests without one.
const USER_AGENT: &str = concat!("truecode/", env!("CARGO_PKG_VERSION"));

/// Prints models a gateway offers, optionally filtered.
///
/// Live rather than compiled in, because OpenRouter's catalogue changes weekly
/// and the whole point of the gateway is reaching models this build never heard of.
pub fn print_gateway_models(filter: Option<&str>) -> anyhow::Result<()> {
    let response = client()?.get(OPENROUTER_MODELS).send()?.error_for_status()?;
    let body: serde_json::Value = response.json()?;

    let models = body
        .get("data")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("OpenRouter returned an unexpected shape"))?;

    let needle = filter.map(str::to_lowercase);
    let mut shown = 0usize;

    println!("{:<52} {:>10}  {:>10}  {:>10}", "MODEL", "CONTEXT", "IN/MTOK", "OUT/MTOK");

    for model in models {
        let Some(id) = model.get("id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if let Some(needle) = &needle
            && !id.to_lowercase().contains(needle)
        {
            continue;
        }

        let context = model.get("context_length").and_then(serde_json::Value::as_u64).unwrap_or(0);
        println!(
            "{id:<52} {context:>10}  {:>10}  {:>10}",
            per_mtok(model, "prompt"),
            per_mtok(model, "completion"),
        );
        shown += 1;
    }

    if shown == 0 {
        match filter {
            Some(filter) => println!("\nNothing matches `{filter}`."),
            None => println!("\nOpenRouter returned no models."),
        }
    } else {
        println!("\n{shown} of {} models. Use one with:", models.len());
        println!("  truecode --model <id>");
    }
    Ok(())
}

/// Formats an OpenRouter price, which is quoted per token, as price per million.
fn per_mtok(model: &serde_json::Value, field: &str) -> String {
    let raw = model
        .get("pricing")
        .and_then(|pricing| pricing.get(field))
        .and_then(serde_json::Value::as_str);

    match raw.and_then(|value| value.parse::<f64>().ok()) {
        // Zero is a real price on OpenRouter — the `:free` variants — and saying
        // "free" is clearer than a column of 0.00.
        Some(0.0) => "free".to_owned(),
        Some(price) => format!("{:.2}", price * 1_000_000.0),
        None => "?".to_owned(),
    }
}

/// Builds the HTTP client.
fn client() -> anyhow::Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder().timeout(TIMEOUT).user_agent(USER_AGENT).build()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model_with(prompt: &str) -> serde_json::Value {
        serde_json::json!({ "pricing": { "prompt": prompt, "completion": "0.000015" } })
    }

    #[test]
    fn a_per_token_price_becomes_a_per_million_one() {
        // OpenRouter quotes per token; every other price in true-code is per
        // million, and mixing the two would be off by six orders of magnitude.
        assert_eq!(per_mtok(&model_with("0.000003"), "prompt"), "3.00");
        assert_eq!(per_mtok(&model_with("0.0000004"), "prompt"), "0.40");
    }

    #[test]
    fn a_zero_price_is_shown_as_free() {
        // The `:free` variants really are zero; a column of 0.00 reads like a
        // rounding artefact instead of the point.
        assert_eq!(per_mtok(&model_with("0"), "prompt"), "free");
    }

    #[test]
    fn a_missing_or_unparsable_price_is_marked_unknown() {
        assert_eq!(per_mtok(&serde_json::json!({}), "prompt"), "?");
        assert_eq!(per_mtok(&model_with("not-a-number"), "prompt"), "?");
    }

    #[test]
    fn the_user_agent_names_the_tool_and_version() {
        // GitHub rejects requests without one, and an anonymous agent string
        // makes an outage impossible to attribute.
        assert!(USER_AGENT.starts_with("truecode/"));
    }
}
