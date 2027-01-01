//! The model catalogue.
//!
//! true-code is model-neutral by design: the harness must never assume a single
//! vendor. Each entry carries everything the rest of the system needs to make a
//! request *and* to price it — those two must not drift apart, or the cost display
//! quietly starts lying.
//!
//! # Known models and unknown ones
//!
//! The built-in table covers the models most people reach for, with their prices,
//! context windows and modalities. But gateways and local servers host catalogues
//! far larger than this build can track. So every provider that proxies other
//! models (OpenRouter, DeepSeek, xAI, Google, Ollama, llama.cpp, LM Studio, a custom
//! endpoint) accepts any model id; one whose price we do not know says **so**
//! rather than guessing — an invented price is worse than an absent one, because
//! it looks like information.
//!
//! # Modalities
//!
//! A model is not only a text endpoint. OpenRouter also serves router models
//! (`openrouter/auto`, `openrouter/auto-code`), image generators, video models,
//! audio models and decision models. Each entry records what goes in and what
//! comes out, so the model picker can label it and the request builder can send
//! the right `modalities` field.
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

/// What a model is for, derived from its output modality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRole {
    /// Chat model that produces text for the coding loop.
    Chat,
    /// Router that picks an underlying model per request.
    Router,
    /// Decision model that returns typed judgements.
    Decision,
    /// Image generation or editing model.
    Image,
    /// Video generation model.
    Video,
    /// Audio, speech or music model.
    Audio,
    /// Embedding or reranking model.
    Embedding,
}

impl ModelRole {
    /// Short badge shown in the model picker.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Router => "router",
            Self::Decision => "decision",
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Embedding => "embed",
        }
    }

    /// Derives a role from the output modalities a gateway reports.
    #[must_use]
    pub fn from_output(output: &[String]) -> Self {
        let has = |want: &str| output.iter().any(|item| item.eq_ignore_ascii_case(want));
        if has("decisions") {
            Self::Decision
        } else if has("video") {
            Self::Video
        } else if has("image") {
            Self::Image
        } else if has("audio") || has("speech") {
            Self::Audio
        } else if has("embeddings") || has("rerank") {
            Self::Embedding
        } else {
            Self::Chat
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
    /// What kind of model this is: chat, router, image, video, audio, decision.
    pub role: ModelRole,
    /// Input modalities the model accepts: text, image, audio, video, file.
    pub input_modalities: Vec<String>,
    /// Output modalities the model produces: text, image, audio, video, decisions.
    pub output_modalities: Vec<String>,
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

    /// Whether the model is listed as free.
    #[must_use]
    pub fn is_free(&self) -> bool {
        self.price.is_some_and(|price| price.input_per_mtok == 0.0 && price.output_per_mtok == 0.0)
    }

    /// Compact modality summary, e.g. `text+image→text`.
    #[must_use]
    pub fn modality_label(&self) -> String {
        let arrow = "→";
        format!("{}{arrow}{}", self.input_modalities.join("+"), self.output_modalities.join("+"))
    }

    /// Whether this model produces anything besides text.
    #[must_use]
    pub fn is_multimodal_output(&self) -> bool {
        self.output_modalities.iter().any(|modality| modality != "text")
    }

    /// The output modalities to send in an OpenRouter request, when the model
    /// produces both text and media.
    #[must_use]
    pub fn request_modalities(&self) -> Option<Vec<String>> {
        if self.is_multimodal_output() { Some(self.output_modalities.clone()) } else { None }
    }
}

/// Modality shorthands used by the catalogue table.
const TEXT: &[&str] = &["text"];
const TEXT_IMAGE: &[&str] = &["text", "image"];
const TEXT_IMAGE_FILE: &[&str] = &["text", "image", "file"];
const TEXT_AUDIO: &[&str] = &["text", "audio"];
const TEXT_IMAGE_VIDEO: &[&str] = &["text", "image", "video"];
const ALL_INPUTS: &[&str] = &["text", "image", "audio", "video", "file"];
const IMAGE_TEXT: &[&str] = &["image", "text"];
const TEXT_IMAGE_OUT: &[&str] = &["text", "image"];
const TEXT_VIDEO_OUT: &[&str] = &["text", "video"];
const TEXT_AUDIO_OUT: &[&str] = &["text", "audio"];
const DECISIONS_OUT: &[&str] = &["decisions"];

/// One entry of the built-in table.
struct Known {
    id: &'static str,
    api_model: &'static str,
    vendor: &'static str,
    context_window: u32,
    price: Option<Price>,
    role: ModelRole,
    input: &'static [&'static str],
    output: &'static [&'static str],
}

/// Helper for a text chat entry with a known price.
const fn chat(
    id: &'static str,
    api_model: &'static str,
    vendor: &'static str,
    context_window: u32,
    input: &'static [&'static str],
    input_per_mtok: f64,
    output_per_mtok: f64,
) -> Known {
    Known {
        id,
        api_model,
        vendor,
        context_window,
        price: Some(Price {
            input_per_mtok,
            output_per_mtok,
            cached_input_per_mtok: input_per_mtok * 0.1,
            cache_write_per_mtok: 0.0,
        }),
        role: ModelRole::Chat,
        input,
        output: TEXT,
    }
}

/// Helper for a router or multimodal entry whose price is decided per request.
///
/// Eight `const` fields keep the table above readable; a builder struct would
/// add ceremony for no gain in a compile-time table.
#[allow(clippy::too_many_arguments)]
const fn special(
    id: &'static str,
    api_model: &'static str,
    vendor: &'static str,
    context_window: u32,
    price: Option<Price>,
    role: ModelRole,
    input: &'static [&'static str],
    output: &'static [&'static str],
) -> Known {
    Known { id, api_model, vendor, context_window, price, role, input, output }
}

/// Models true-code ships with a price and modality for.
static KNOWN: &[Known] = &[
    chat(
        "anthropic/claude-sonnet-4-5",
        "claude-sonnet-4-5",
        "anthropic",
        200_000,
        TEXT_IMAGE_FILE,
        3.0,
        15.0,
    ),
    chat(
        "anthropic/claude-haiku-4-5",
        "claude-haiku-4-5",
        "anthropic",
        200_000,
        TEXT_IMAGE_FILE,
        1.0,
        5.0,
    ),
    chat("openai/gpt-4.1", "gpt-4.1", "openai", 1_000_000, TEXT_IMAGE_FILE, 2.00, 8.00),
    chat("openai/gpt-4.1-mini", "gpt-4.1-mini", "openai", 1_000_000, TEXT_IMAGE_FILE, 0.40, 1.60),
    chat(
        "google/gemini-2.5-pro",
        "gemini-2.5-pro",
        "google",
        1_048_576,
        TEXT_IMAGE_VIDEO,
        1.25,
        10.00,
    ),
    chat(
        "google/gemini-2.5-flash",
        "gemini-2.5-flash",
        "google",
        1_048_576,
        TEXT_IMAGE_VIDEO,
        0.30,
        2.50,
    ),
    chat("deepseek/deepseek-chat", "deepseek-chat", "deepseek", 128_000, TEXT, 0.28, 0.42),
    chat("deepseek/deepseek-reasoner", "deepseek-reasoner", "deepseek", 128_000, TEXT, 0.28, 0.42),
    chat("grok/grok-4", "grok-4", "grok", 256_000, TEXT_IMAGE_FILE, 3.00, 15.00),
    // OpenRouter: the same models reached through one gateway, plus the routers
    // and media models only the gateway exposes.
    chat(
        "openrouter/anthropic/claude-sonnet-4.5",
        "anthropic/claude-sonnet-4.5",
        "openrouter",
        1_000_000,
        TEXT_IMAGE_FILE,
        3.0,
        15.0,
    ),
    chat(
        "openrouter/openai/gpt-4.1-mini",
        "openai/gpt-4.1-mini",
        "openrouter",
        1_000_000,
        TEXT_IMAGE_FILE,
        0.40,
        1.60,
    ),
    chat(
        "openrouter/anthropic/claude-sonnet-4.6",
        "anthropic/claude-sonnet-4.6",
        "openrouter",
        1_000_000,
        TEXT_IMAGE_FILE,
        3.0,
        15.0,
    ),
    chat(
        "openrouter/anthropic/claude-opus-4.5",
        "anthropic/claude-opus-4.5",
        "openrouter",
        200_000,
        TEXT_IMAGE_FILE,
        5.0,
        25.0,
    ),
    chat(
        "openrouter/anthropic/claude-haiku-4.5",
        "anthropic/claude-haiku-4.5",
        "openrouter",
        200_000,
        TEXT_IMAGE_FILE,
        1.0,
        5.0,
    ),
    chat(
        "openrouter/openai/gpt-5",
        "openai/gpt-5",
        "openrouter",
        400_000,
        TEXT_IMAGE_FILE,
        1.25,
        10.0,
    ),
    chat(
        "openrouter/openai/gpt-5-mini",
        "openai/gpt-5-mini",
        "openrouter",
        400_000,
        TEXT_IMAGE_FILE,
        0.25,
        2.0,
    ),
    chat(
        "openrouter/openai/gpt-5.1",
        "openai/gpt-5.1",
        "openrouter",
        400_000,
        TEXT_IMAGE_FILE,
        1.25,
        10.0,
    ),
    chat(
        "openrouter/openai/gpt-5.1-codex-max",
        "openai/gpt-5.1-codex-max",
        "openrouter",
        400_000,
        TEXT_IMAGE,
        1.25,
        10.0,
    ),
    chat(
        "openrouter/google/gemini-2.5-pro",
        "google/gemini-2.5-pro",
        "openrouter",
        1_048_576,
        TEXT_IMAGE_VIDEO,
        1.25,
        10.0,
    ),
    chat(
        "openrouter/google/gemini-2.5-flash",
        "google/gemini-2.5-flash",
        "openrouter",
        1_048_576,
        TEXT_IMAGE_VIDEO,
        0.30,
        2.50,
    ),
    chat(
        "openrouter/google/gemini-3.1-pro-preview",
        "google/gemini-3.1-pro-preview",
        "openrouter",
        1_048_576,
        ALL_INPUTS,
        2.0,
        12.0,
    ),
    chat(
        "openrouter/google/gemini-3.1-flash-lite",
        "google/gemini-3.1-flash-lite",
        "openrouter",
        1_048_576,
        ALL_INPUTS,
        0.25,
        1.5,
    ),
    chat(
        "openrouter/google/gemini-helium",
        "google/gemini-helium",
        "openrouter",
        1_048_576,
        ALL_INPUTS,
        1.5,
        7.5,
    ),
    chat(
        "openrouter/deepseek/deepseek-chat",
        "deepseek/deepseek-chat",
        "openrouter",
        163_840,
        TEXT,
        0.2574,
        1.0287,
    ),
    chat(
        "openrouter/meta-llama/llama-4-maverick",
        "meta-llama/llama-4-maverick",
        "openrouter",
        524_288,
        TEXT_IMAGE,
        0.35,
        1.0,
    ),
    chat(
        "openrouter/qwen/qwen4-max",
        "qwen/qwen4-max",
        "openrouter",
        1_000_000,
        TEXT_IMAGE_VIDEO,
        1.425,
        4.275,
    ),
    chat(
        "openrouter/qwen/qwen3-coder-next",
        "qwen/qwen3-coder-next",
        "openrouter",
        262_144,
        TEXT,
        0.12,
        0.8,
    ),
    chat(
        "openrouter/mistralai/mistral-large-2512",
        "mistralai/mistral-large-2512",
        "openrouter",
        262_144,
        TEXT_IMAGE_FILE,
        0.5,
        1.5,
    ),
    chat(
        "openrouter/x-ai/grok-4.7",
        "x-ai/grok-4.7",
        "openrouter",
        500_000,
        TEXT_IMAGE_FILE,
        2.0,
        6.0,
    ),
    chat(
        "openrouter/x-ai/grok-4.20",
        "x-ai/grok-4.20",
        "openrouter",
        2_000_000,
        TEXT_IMAGE_FILE,
        1.25,
        2.5,
    ),
    // Routers: the gateway picks the model per request.
    special(
        "openrouter/openrouter/auto",
        "openrouter/auto",
        "openrouter",
        2_000_000,
        None,
        ModelRole::Router,
        ALL_INPUTS,
        TEXT_IMAGE_OUT,
    ),
    special(
        "openrouter/openrouter/auto-code",
        "openrouter/auto-code",
        "openrouter",
        2_000_000,
        None,
        ModelRole::Router,
        ALL_INPUTS,
        TEXT_IMAGE_OUT,
    ),
    special(
        "openrouter/openrouter/auto-beta",
        "openrouter/auto-beta",
        "openrouter",
        2_000_000,
        None,
        ModelRole::Router,
        ALL_INPUTS,
        TEXT_IMAGE_OUT,
    ),
    special(
        "openrouter/openrouter/free",
        "openrouter/free",
        "openrouter",
        200_000,
        Some(Price::FREE),
        ModelRole::Router,
        TEXT_IMAGE,
        TEXT,
    ),
    special(
        "openrouter/openrouter/fusion",
        "openrouter/fusion",
        "openrouter",
        1_000_000,
        None,
        ModelRole::Router,
        TEXT,
        TEXT,
    ),
    special(
        "openrouter/openrouter/bodybuilder",
        "openrouter/bodybuilder",
        "openrouter",
        128_000,
        None,
        ModelRole::Router,
        TEXT,
        TEXT,
    ),
    // Image, video, audio and decision models.
    special(
        "openrouter/google/gemini-3-pro-image",
        "google/gemini-3-pro-image",
        "openrouter",
        131_072,
        Some(Price {
            input_per_mtok: 2.0,
            output_per_mtok: 12.0,
            cached_input_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
        }),
        ModelRole::Image,
        IMAGE_TEXT,
        TEXT_IMAGE_OUT,
    ),
    special(
        "openrouter/google/gemini-nano-banana-3",
        "google/gemini-nano-banana-3",
        "openrouter",
        131_072,
        Some(Price {
            input_per_mtok: 1.5,
            output_per_mtok: 7.5,
            cached_input_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
        }),
        ModelRole::Image,
        IMAGE_TEXT,
        TEXT_IMAGE_OUT,
    ),
    special(
        "openrouter/google/gemini-omni-1.2-flash",
        "google/gemini-omni-1.2-flash",
        "openrouter",
        131_072,
        Some(Price {
            input_per_mtok: 1.5,
            output_per_mtok: 9.0,
            cached_input_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
        }),
        ModelRole::Video,
        TEXT_IMAGE_VIDEO,
        TEXT_VIDEO_OUT,
    ),
    special(
        "openrouter/openai/gpt-audio",
        "openai/gpt-audio",
        "openrouter",
        128_000,
        Some(Price {
            input_per_mtok: 2.5,
            output_per_mtok: 10.0,
            cached_input_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
        }),
        ModelRole::Audio,
        TEXT_AUDIO,
        TEXT_AUDIO_OUT,
    ),
    special(
        "openrouter/openai/gpt-audio-mini",
        "openai/gpt-audio-mini",
        "openrouter",
        128_000,
        Some(Price {
            input_per_mtok: 0.6,
            output_per_mtok: 2.4,
            cached_input_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
        }),
        ModelRole::Audio,
        TEXT_AUDIO,
        TEXT_AUDIO_OUT,
    ),
    special(
        "openrouter/google/lyria-4",
        "google/lyria-4",
        "openrouter",
        1_048_576,
        Some(Price::FREE),
        ModelRole::Audio,
        TEXT_AUDIO,
        TEXT_AUDIO_OUT,
    ),
    special(
        "openrouter/baseten/groundhog-1",
        "baseten/groundhog-1",
        "openrouter",
        16_384,
        Some(Price {
            input_per_mtok: 0.035,
            output_per_mtok: 0.0,
            cached_input_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
        }),
        ModelRole::Decision,
        TEXT_IMAGE,
        DECISIONS_OUT,
    ),
    special(
        "openrouter/baseten/bison-1",
        "baseten/bison-1",
        "openrouter",
        32_768,
        None,
        ModelRole::Decision,
        TEXT_IMAGE,
        DECISIONS_OUT,
    ),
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

/// Every catalogued model for one provider, in table order.
#[must_use]
pub fn catalog_for(provider: &str) -> Vec<ModelInfo> {
    KNOWN.iter().filter(|known| known.vendor == provider).map(build).collect()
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

    // The table wins when it knows the model, because it knows the price and
    // the modalities. Router ids such as `openrouter/auto` carry a slash of their
    // own, so the unprefixed spelling is checked too.
    let catalogued = KNOWN.iter().find(|known| {
        known.vendor == provider.id
            && (known.id == id || known.api_model == bare || known.api_model == id)
    });
    if let Some(known) = catalogued {
        return Some(build(known));
    }

    if !provider.accepts_any_model || bare.is_empty() {
        return None;
    }

    // `:free` variants are free by OpenRouter's own convention.
    let price = if bare.ends_with(":free") { Some(Price::FREE) } else { None };

    Some(ModelInfo {
        id: format!("{}/{bare}", provider.id),
        api_model: bare.to_owned(),
        vendor: provider,
        base_url: provider.base_url.to_owned(),
        protocol: provider.kind,
        context_window: UNKNOWN_CONTEXT_WINDOW,
        price,
        role: ModelRole::Chat,
        input_modalities: vec!["text".to_owned()],
        output_modalities: vec!["text".to_owned()],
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
        price: known.price,
        role: known.role,
        input_modalities: known.input.iter().map(|item| (*item).to_owned()).collect(),
        output_modalities: known.output.iter().map(|item| (*item).to_owned()).collect(),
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
    fn every_entry_names_a_known_vendor_and_has_modalities() {
        for info in catalog() {
            assert!(info.context_window > 0, "{} has no context window", info.id);
            assert!(!info.api_key_env().is_empty());
            assert!(!info.input_modalities.is_empty(), "{} has no input modalities", info.id);
            assert!(!info.output_modalities.is_empty(), "{} has no output modalities", info.id);
            if info.role == ModelRole::Chat {
                assert!(info.price.is_some(), "{} is a chat model without a price", info.id);
            }
        }
    }

    #[test]
    fn cached_input_is_never_more_expensive_than_fresh_input() {
        for info in catalog() {
            let Some(price) = info.price else {
                continue;
            };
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
        assert!(info.is_free(), "a :free variant is free by convention");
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
    fn router_models_resolve_with_their_own_slash() {
        let openrouter = vendor("openrouter").expect("known");
        for spelling in ["openrouter/auto", "openrouter/openrouter/auto"] {
            let info = lookup_for(openrouter, spelling).expect("router resolves");
            assert_eq!(info.api_model, "openrouter/auto");
            assert_eq!(info.role, ModelRole::Router);
        }
        let code = lookup_for(openrouter, "openrouter/auto-code").expect("code router resolves");
        assert_eq!(code.role, ModelRole::Router);
    }

    #[test]
    fn media_and_decision_models_carry_their_modalities() {
        let openrouter = vendor("openrouter").expect("known");

        let image = lookup_for(openrouter, "google/gemini-3-pro-image").expect("resolves");
        assert_eq!(image.role, ModelRole::Image);
        assert_eq!(image.output_modalities, vec!["text", "image"]);
        assert_eq!(image.request_modalities(), Some(vec!["text".to_owned(), "image".to_owned()]));

        let video = lookup_for(openrouter, "google/gemini-omni-1.2-flash").expect("resolves");
        assert_eq!(video.role, ModelRole::Video);

        let audio = lookup_for(openrouter, "openai/gpt-audio").expect("resolves");
        assert_eq!(audio.role, ModelRole::Audio);

        let decision = lookup_for(openrouter, "baseten/groundhog-1").expect("resolves");
        assert_eq!(decision.role, ModelRole::Decision);
        assert_eq!(decision.output_modalities, vec!["decisions"]);
    }

    #[test]
    fn a_chat_model_asks_for_no_special_modalities() {
        let info = lookup("openrouter/anthropic/claude-sonnet-4.6").expect("resolves");
        assert_eq!(info.request_modalities(), None);
        assert!(info.modality_label().contains("→text"));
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
