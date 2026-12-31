//! The model catalogue.
//!
//! true-code is model-neutral by design: the harness must never assume a single
//! vendor. Each entry carries everything the rest of the system needs to make a
//! request *and* to price it — those two must not drift apart, or the cost display
//! quietly starts lying.
//!
//! # Known models and unknown ones
//!
//! The built-in table covers the models most people reach for, with their prices.
//! But gateways and local servers host catalogues far larger than this build can
//! track. So every provider that proxies other models (OpenRouter, DeepSeek, xAI,
//! Google, Ollama, llama.cpp, LM Studio, a custom endpoint) accepts any model id;
//! one whose price we do not know says **so** rather than guessing — an invented
//! price is worse than an absent one, because it looks like information.
//!
//! # Prices
//!
//! The prices below are published list prices at the time of writing and are
//! **indicative defaults**, not a billing source of truth. Vendors change them.
//! `truecode models` prints what is currently assumed, so the number can be checked.
//! Local servers (Ollama, llama.cpp, LM Studio) run on your own machine: their
//! models have no price and cost nothing.

use tc_core::Price;

/// Provider used when nothing else is configured.
pub const DEFAULT_VENDOR: &str = "anthropic";

/// Model used when nothing else is configured.
pub const DEFAULT_MODEL: &str = "claude-sonnet-4-5";

/// Which wire protocol a model speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// Anthropic Messages API (`/v1/messages`, `x-api-key`).
    Anthropic,
    /// OpenAI Chat Completions API (`/v1/chat/completions`, bearer token).
    ///
    /// Also used for every OpenAI-compatible gateway and local server, including
    /// DeepSeek, Grok, OpenRouter, Ollama, llama.cpp, LM Studio and custom servers.
    OpenAi,
    /// Google Gemini API (`/v1beta/models/<model>:streamGenerateContent`, `x-goog-api-key`).
    Google,
}

impl ProviderKind {
    /// Parses the `api_style` value for a custom endpoint.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "openai" | "openai-compatible" | "openai_compatible" => Some(Self::OpenAi),
            "anthropic" | "anthropic-compatible" => Some(Self::Anthropic),
            "google" | "gemini" => Some(Self::Google),
            _ => None,
        }
    }

    /// Human-readable protocol name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic Messages",
            Self::OpenAi => "OpenAI Chat Completions",
            Self::Google => "Google Gemini",
        }
    }
}

/// A provider true-code can talk to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vendor {
    /// Identifier used as the prefix of a model id, e.g. `anthropic`.
    pub id: &'static str,
    /// Name shown to a human.
    pub name: &'static str,
    /// Wire protocol it speaks.
    pub kind: ProviderKind,
    /// Base URL of the API. Empty only for `custom`, which requires `base_url`.
    pub base_url: &'static str,
    /// Environment variable holding the API key.
    pub api_key_env: &'static str,
    /// Where to get a key, for the setup screen.
    pub signup_url: &'static str,
    /// Model to start with when this provider is chosen in setup.
    pub default_model: &'static str,
    /// Whether any model identifier is accepted, not only catalogued ones.
    pub accepts_any_model: bool,
    /// Whether a key is required. Local servers and custom endpoints usually need none.
    pub key_required: bool,
    /// Whether this provider runs on the local machine.
    pub local: bool,
}

/// Every provider true-code knows how to reach.
pub static VENDORS: &[Vendor] = &[
    Vendor {
        id: "anthropic",
        name: "Anthropic",
        kind: ProviderKind::Anthropic,
        base_url: "https://api.anthropic.com",
        api_key_env: "ANTHROPIC_API_KEY",
        signup_url: "https://console.anthropic.com/settings/keys",
        default_model: "claude-sonnet-4-5",
        accepts_any_model: false,
        key_required: true,
        local: false,
    },
    Vendor {
        id: "openai",
        name: "OpenAI",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.openai.com",
        api_key_env: "OPENAI_API_KEY",
        signup_url: "https://platform.openai.com/api-keys",
        default_model: "gpt-4.1",
        accepts_any_model: false,
        key_required: true,
        local: false,
    },
    Vendor {
        id: "google",
        name: "Google Gemini",
        kind: ProviderKind::Google,
        base_url: "https://generativelanguage.googleapis.com",
        api_key_env: "GEMINI_API_KEY",
        signup_url: "https://aistudio.google.com/apikey",
        default_model: "gemini-2.5-flash",
        accepts_any_model: true,
        key_required: true,
        local: false,
    },
    Vendor {
        id: "deepseek",
        name: "DeepSeek",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.deepseek.com",
        api_key_env: "DEEPSEEK_API_KEY",
        signup_url: "https://platform.deepseek.com/api_keys",
        default_model: "deepseek-chat",
        accepts_any_model: true,
        key_required: true,
        local: false,
    },
    Vendor {
        id: "openrouter",
        name: "OpenRouter",
        kind: ProviderKind::OpenAi,
        base_url: "https://openrouter.ai/api",
        api_key_env: "OPENROUTER_API_KEY",
        signup_url: "https://openrouter.ai/keys",
        default_model: "anthropic/claude-sonnet-4.5",
        // One key, hundreds of models from every vendor. Pinning that to a fixed
        // list would make most of them unreachable for no benefit.
        accepts_any_model: true,
        key_required: true,
        local: false,
    },
    Vendor {
        id: "grok",
        name: "xAI Grok",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.x.ai",
        api_key_env: "XAI_API_KEY",
        signup_url: "https://console.x.ai",
        default_model: "grok-4",
        accepts_any_model: true,
        key_required: true,
        local: false,
    },
    Vendor {
        id: "ollama",
        name: "Ollama",
        kind: ProviderKind::OpenAi,
        base_url: "http://localhost:11434",
        api_key_env: "OLLAMA_API_KEY",
        signup_url: "https://ollama.com/download",
        default_model: "llama3.2",
        accepts_any_model: true,
        key_required: false,
        local: true,
    },
    Vendor {
        id: "llamacpp",
        name: "llama.cpp",
        kind: ProviderKind::OpenAi,
        base_url: "http://localhost:8080",
        api_key_env: "LLAMACPP_API_KEY",
        signup_url: "https://github.com/ggml-org/llama.cpp",
        default_model: "local-model",
        accepts_any_model: true,
        key_required: false,
        local: true,
    },
    Vendor {
        id: "lmstudio",
        name: "LM Studio",
        kind: ProviderKind::OpenAi,
        base_url: "http://localhost:1234",
        api_key_env: "LMSTUDIO_API_KEY",
        signup_url: "https://lmstudio.ai",
        default_model: "local-model",
        accepts_any_model: true,
        key_required: false,
        local: true,
    },
    Vendor {
        id: "custom",
        name: "Custom endpoint",
        kind: ProviderKind::OpenAi,
        // Deliberately empty: a custom provider without `base_url` is a config
        // error, never a silent request to some default host.
        base_url: "",
        api_key_env: "CUSTOM_API_KEY",
        signup_url: "https://github.com/philppplik/true-code/blob/main/docs/INSTALL.md#custom-endpoints",
        default_model: "local-model",
        accepts_any_model: true,
        key_required: false,
        local: false,
    },
];

/// Looks up a provider by its identifier.
#[must_use]
pub fn vendor(id: &str) -> Option<&'static Vendor> {
    VENDORS.iter().find(|vendor| vendor.id == id)
}

/// Everything needed to call a model and to price the call.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelInfo {
    /// Qualified identifier used in config and on the command line.
    pub id: String,
    /// Identifier sent to the provider's API, which may differ from [`Self::id`].
    pub api_model: String,
    /// The provider this model is reached through.
    pub vendor: &'static Vendor,
    /// Resolved base URL (config `base_url` may override the vendor default).
    pub base_url: String,
    /// Protocol to speak. A custom endpoint may choose any supported protocol.
    pub protocol: ProviderKind,
    /// Size of the context window in tokens, used for the context-health meter.
    pub context_window: u32,
    /// Indicative list price, or `None` when it is genuinely unknown.
    ///
    /// `None` is honest rather than unhelpful: a made-up number would be
    /// indistinguishable from a real one in the cost display.
    pub price: Option<Price>,
}

impl ModelInfo {
    /// The price to bill against, treating an unknown price as free.
    ///
    /// The cost display separately reports that the figure is not trustworthy, so
    /// this never silently invents a number the user might act on.
    #[must_use]
    pub fn price_or_free(&self) -> Price {
        self.price.unwrap_or(Price::FREE)
    }

    /// Environment variable holding this model's API key.
    #[must_use]
    pub const fn api_key_env(&self) -> &'static str {
        self.vendor.api_key_env
    }
}

/// One entry of the built-in table.
struct Known {
    id: &'static str,
    api_model: &'static str,
    vendor: &'static str,
    context_window: u32,
    price: Price,
}

/// Models true-code ships with a price for.
static KNOWN: &[Known] = &[
    Known {
        id: "anthropic/claude-sonnet-4-5",
        api_model: "claude-sonnet-4-5",
        vendor: "anthropic",
        context_window: 200_000,
        price: Price {
            input_per_mtok: 3.0,
            output_per_mtok: 15.0,
            cached_input_per_mtok: 0.30,
            cache_write_per_mtok: 3.75,
        },
    },
    Known {
        id: "anthropic/claude-haiku-4-5",
        api_model: "claude-haiku-4-5",
        vendor: "anthropic",
        context_window: 200_000,
        price: Price {
            input_per_mtok: 1.0,
            output_per_mtok: 5.0,
            cached_input_per_mtok: 0.10,
            cache_write_per_mtok: 1.25,
        },
    },
    Known {
        id: "openai/gpt-4.1",
        api_model: "gpt-4.1",
        vendor: "openai",
        context_window: 1_000_000,
        price: Price {
            input_per_mtok: 2.00,
            output_per_mtok: 8.00,
            cached_input_per_mtok: 0.50,
            cache_write_per_mtok: 0.0,
        },
    },
    Known {
        id: "openai/gpt-4.1-mini",
        api_model: "gpt-4.1-mini",
        vendor: "openai",
        context_window: 1_000_000,
        price: Price {
            input_per_mtok: 0.40,
            output_per_mtok: 1.60,
            cached_input_per_mtok: 0.10,
            cache_write_per_mtok: 0.0,
        },
    },
    Known {
        id: "google/gemini-2.5-pro",
        api_model: "gemini-2.5-pro",
        vendor: "google",
        context_window: 1_048_576,
        price: Price {
            input_per_mtok: 1.25,
            output_per_mtok: 10.00,
            cached_input_per_mtok: 0.31,
            cache_write_per_mtok: 0.0,
        },
    },
    Known {
        id: "google/gemini-2.5-flash",
        api_model: "gemini-2.5-flash",
        vendor: "google",
        context_window: 1_048_576,
        price: Price {
            input_per_mtok: 0.30,
            output_per_mtok: 2.50,
            cached_input_per_mtok: 0.075,
            cache_write_per_mtok: 0.0,
        },
    },
    Known {
        id: "deepseek/deepseek-chat",
        api_model: "deepseek-chat",
        vendor: "deepseek",
        context_window: 128_000,
        price: Price {
            input_per_mtok: 0.28,
            output_per_mtok: 0.42,
            cached_input_per_mtok: 0.028,
            cache_write_per_mtok: 0.0,
        },
    },
    Known {
        id: "deepseek/deepseek-reasoner",
        api_model: "deepseek-reasoner",
        vendor: "deepseek",
        context_window: 128_000,
        price: Price {
            input_per_mtok: 0.28,
            output_per_mtok: 0.42,
            cached_input_per_mtok: 0.028,
            cache_write_per_mtok: 0.0,
        },
    },
    Known {
        id: "grok/grok-4",
        api_model: "grok-4",
        vendor: "grok",
        context_window: 256_000,
        price: Price {
            input_per_mtok: 3.00,
            output_per_mtok: 15.00,
            cached_input_per_mtok: 0.75,
            cache_write_per_mtok: 0.0,
        },
    },
    Known {
        id: "openrouter/anthropic/claude-sonnet-4.5",
        api_model: "anthropic/claude-sonnet-4.5",
        vendor: "openrouter",
        context_window: 200_000,
        price: Price {
            input_per_mtok: 3.0,
            output_per_mtok: 15.0,
            cached_input_per_mtok: 0.30,
            cache_write_per_mtok: 3.75,
        },
    },
    Known {
        id: "openrouter/openai/gpt-4.1-mini",
        api_model: "openai/gpt-4.1-mini",
        vendor: "openrouter",
        context_window: 1_000_000,
        price: Price {
            input_per_mtok: 0.40,
            output_per_mtok: 1.60,
            cached_input_per_mtok: 0.10,
            cache_write_per_mtok: 0.0,
        },
    },
];

/// Context window assumed for a model we have never heard of.
///
/// Deliberately conservative: the figure only drives the context-health meter, and
/// a gauge that fills too early is a nuisance, while one that fills too late hides
/// the problem it exists to show.
const UNKNOWN_CONTEXT_WINDOW: u32 = 128_000;

/// Every catalogued model, with its price.
#[must_use]
pub fn catalog() -> Vec<ModelInfo> {
    KNOWN.iter().map(build).collect()
}

/// Resolves a model identifier against a chosen provider.
///
/// The provider decides how the identifier is read, which is the only rule that
/// survives contact with a gateway. OpenRouter's own ids look exactly like our
/// prefixed form — `anthropic/claude-sonnet-4.5` is a real OpenRouter model — so
/// guessing from the prefix alone gets it wrong for the people most likely to be
/// confused already.
///
/// With a passthrough provider the identifier is taken **verbatim**, minus an
/// optional `<provider>/` prefix. That is what makes
/// `inclusionai/ling-3.0-flash-vl:free` work, which is how OpenRouter actually
/// names its models.
#[must_use]
pub fn lookup_for(provider: &'static Vendor, id: &str) -> Option<ModelInfo> {
    let bare = id.strip_prefix(&format!("{}/", provider.id)).unwrap_or(id);

    // The table wins when it knows the model, because it knows the price.
    let catalogued = KNOWN
        .iter()
        .find(|known| known.vendor == provider.id && (known.id == id || known.api_model == bare));
    if let Some(known) = catalogued {
        return Some(build(known));
    }

    if !provider.accepts_any_model || bare.is_empty() {
        return None;
    }

    Some(ModelInfo {
        id: format!("{}/{bare}", provider.id),
        api_model: bare.to_owned(),
        vendor: provider,
        base_url: provider.base_url.to_owned(),
        protocol: provider.kind,
        context_window: UNKNOWN_CONTEXT_WINDOW,
        price: None,
    })
}

/// Resolves a model identifier that names its own provider.
///
/// Used when no provider is configured — the identifier has to carry it.
#[must_use]
pub fn lookup(id: &str) -> Option<ModelInfo> {
    if let Some(known) = KNOWN.iter().find(|known| known.id == id) {
        return Some(build(known));
    }

    let (prefix, _) = id.split_once('/')?;
    lookup_for(vendor(prefix)?, id)
}

/// Turns a table entry into a resolved model.
fn build(known: &Known) -> ModelInfo {
    let vendor = vendor(known.vendor).expect("every catalogue entry names a known vendor");
    ModelInfo {
        id: known.id.to_owned(),
        api_model: known.api_model.to_owned(),
        vendor,
        base_url: vendor.base_url.to_owned(),
        protocol: vendor.kind,
        context_window: known.context_window,
        price: Some(known.price),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_resolve_together() {
        let vendor = vendor(DEFAULT_VENDOR).expect("the default provider exists");
        assert!(lookup_for(vendor, DEFAULT_MODEL).is_some(), "the defaults must work as a pair");
    }

    #[test]
    fn identifiers_are_unique() {
        let mut ids: Vec<&str> = KNOWN.iter().map(|known| known.id).collect();
        let before = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), before, "duplicate model id in the catalogue");
    }

    #[test]
    fn every_entry_names_a_known_vendor_and_is_priced() {
        for info in catalog() {
            assert!(info.context_window > 0, "{} has no context window", info.id);
            assert!(info.price.is_some(), "{} is catalogued without a price", info.id);
            assert!(!info.api_key_env().is_empty());
        }
    }

    #[test]
    fn cached_input_is_never_more_expensive_than_fresh_input() {
        for info in catalog() {
            let price = info.price.expect("catalogued models are priced");
            assert!(
                price.cached_input_per_mtok <= price.input_per_mtok,
                "{} prices cache reads above fresh input — likely a typo",
                info.id
            );
        }
    }

    #[test]
    fn every_requested_provider_is_present() {
        for id in [
            "openai",
            "anthropic",
            "google",
            "deepseek",
            "openrouter",
            "grok",
            "ollama",
            "llamacpp",
            "lmstudio",
            "custom",
        ] {
            assert!(vendor(id).is_some(), "provider `{id}` is missing");
        }
    }

    #[test]
    fn local_and_custom_providers_do_not_require_a_key() {
        for id in ["ollama", "llamacpp", "lmstudio", "custom"] {
            let vendor = vendor(id).expect("known");
            assert!(!vendor.key_required, "{id} should not require a key");
        }
        assert!(vendor("openai").expect("known").key_required);
    }

    #[test]
    fn a_gateway_model_id_is_taken_verbatim() {
        let openrouter = vendor("openrouter").expect("known");
        let info = lookup_for(openrouter, "inclusionai/ling-3.0-flash-vl:free")
            .expect("a real OpenRouter id must resolve");

        assert_eq!(info.api_model, "inclusionai/ling-3.0-flash-vl:free");
        assert_eq!(info.vendor.id, "openrouter");
    }

    #[test]
    fn a_gateway_id_may_also_carry_our_prefix() {
        let openrouter = vendor("openrouter").expect("known");
        let with = lookup_for(openrouter, "openrouter/meta/llama-4").expect("resolves");
        let without = lookup_for(openrouter, "meta/llama-4").expect("resolves");

        assert_eq!(with.api_model, without.api_model, "both spellings mean the same model");
        assert_eq!(with.api_model, "meta/llama-4");
    }

    #[test]
    fn a_vendor_shared_with_the_gateway_follows_the_chosen_provider() {
        let openrouter = vendor("openrouter").expect("known");
        let info = lookup_for(openrouter, "anthropic/claude-sonnet-4.5").expect("resolves");

        assert_eq!(info.vendor.id, "openrouter");
    }

    #[test]
    fn a_fixed_provider_still_rejects_a_model_it_does_not_have() {
        let anthropic = vendor("anthropic").expect("known");
        assert!(lookup_for(anthropic, "made-up-model").is_none());
    }

    #[test]
    fn an_unknown_model_from_a_fixed_vendor_is_rejected() {
        assert!(lookup("anthropic/claude-does-not-exist").is_none());
    }

    #[test]
    fn any_model_resolves_through_a_gateway_that_proxies_everything() {
        let info = lookup("openrouter/some-vendor/brand-new-model")
            .expect("a gateway must not be limited to what this build knows");

        assert_eq!(info.api_model, "some-vendor/brand-new-model");
        assert_eq!(info.vendor.id, "openrouter");
    }

    #[test]
    fn local_models_resolve_without_a_price() {
        let info = lookup("ollama/qwen2.5-coder:7b").expect("Ollama accepts any installed model");
        assert_eq!(info.api_model, "qwen2.5-coder:7b");
        assert_eq!(info.base_url, "http://localhost:11434");
        assert_eq!(info.price, None);

        let llm = lookup("lmstudio/qwen/qwen3-8b").expect("LM Studio accepts any id");
        assert_eq!(llm.base_url, "http://localhost:1234");
        assert_eq!(llm.protocol, ProviderKind::OpenAi);
    }

    #[test]
    fn google_uses_its_own_protocol() {
        let info = lookup("google/gemini-2.5-flash").expect("catalogued");
        assert_eq!(info.protocol, ProviderKind::Google);
    }

    #[test]
    fn a_model_we_cannot_price_says_so_rather_than_guessing() {
        let info = lookup("openrouter/some-vendor/brand-new-model").expect("it resolves");

        assert_eq!(info.price, None, "an invented price looks exactly like a real one");
        assert_eq!(info.price_or_free(), Price::FREE, "and bills as zero rather than as fiction");
    }

    #[test]
    fn a_catalogued_gateway_model_keeps_its_price() {
        let info = lookup("openrouter/anthropic/claude-sonnet-4.5").expect("it is catalogued");

        assert!(info.price.is_some(), "the table wins over the passthrough");
        assert_eq!(info.api_model, "anthropic/claude-sonnet-4.5");
    }

    #[test]
    fn an_identifier_without_a_vendor_prefix_is_rejected() {
        assert!(lookup("gpt-4.1").is_none(), "a bare model name is ambiguous");
        assert!(lookup("openrouter/").is_none(), "a vendor with no model is not a model");
    }

    #[test]
    fn every_vendor_is_reachable_and_documented() {
        for vendor in VENDORS {
            if vendor.id == "custom" {
                assert!(vendor.base_url.is_empty(), "a custom endpoint has no default host");
            } else if vendor.local {
                assert!(
                    vendor.base_url.starts_with("http://localhost"),
                    "{} is not a local address",
                    vendor.id
                );
            } else {
                assert!(vendor.base_url.starts_with("https://"), "{} is not on https", vendor.id);
            }
            assert!(!vendor.api_key_env.is_empty());
            assert!(
                vendor.signup_url.starts_with("https://"),
                "{} has nowhere to get a key",
                vendor.id
            );
            assert!(
                lookup_for(vendor, vendor.default_model).is_some(),
                "{}'s starting model does not resolve — setup would dead-end",
                vendor.id
            );
        }
    }

    #[test]
    fn vendor_identifiers_are_unique() {
        let mut ids: Vec<&str> = VENDORS.iter().map(|vendor| vendor.id).collect();
        let before = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), before);
    }
}
