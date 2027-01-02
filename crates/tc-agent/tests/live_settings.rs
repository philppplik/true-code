//! Focused tests for applying `/settings` changes to a running session.

mod common;

use std::sync::{Arc, Mutex};

use common::{agent_with, answer, drive, workspace};
use tc_agent::{AgentEvent, Approver, Decision, LiveSettings};
use tc_config::{ContextConfig, LspConfig, ModelsConfig, RepairConfig, SecurityConfig};
use tc_core::Price;
use tc_providers::{DeltaStream, Provider, ProviderError, Request};

#[derive(Debug)]
struct Deny;

#[async_trait::async_trait]
impl Approver for Deny {
    async fn approve(&self, _request: &tc_agent::ApprovalRequest) -> Decision {
        Decision::Deny
    }
}

#[derive(Debug)]
struct RecordingProvider {
    systems: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl Provider for RecordingProvider {
    fn id(&self) -> &'static str {
        "test/recording"
    }

    fn context_window(&self) -> u32 {
        200_000
    }

    fn price(&self) -> Price {
        Price {
            input_per_mtok: 1.0,
            output_per_mtok: 1.0,
            cached_input_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
        }
    }

    async fn stream(&self, request: Request) -> Result<DeltaStream, ProviderError> {
        self.systems.lock().expect("lock is not poisoned").push(request.system.unwrap_or_default());
        Ok(Box::pin(futures::stream::iter(answer("ok").into_iter().map(Ok))))
    }
}

#[tokio::test]
async fn queued_settings_apply_before_the_next_request_without_restart() {
    let dir = workspace();
    let provider = Arc::new(RecordingProvider { systems: Mutex::new(Vec::new()) });
    let config = common::config(5.0);
    let mut agent = agent_with(
        provider.clone(),
        tc_tools::PermissionMode::ReadOnly,
        dir.path(),
        &config,
        Arc::new(Deny),
    );

    let first = drive(&mut agent, "hello").await;
    assert!(first.iter().any(|event| matches!(event, AgentEvent::Finished { .. })));
    let first_prompt = provider.systems.lock().expect("lock is not poisoned")[0].clone();
    assert!(first_prompt.contains("Repository map"), "default context includes the repo map");

    let settings = LiveSettings {
        models: ModelsConfig {
            explore: Some("anthropic/claude-haiku-4-5".to_owned()),
            ..ModelsConfig::default()
        },
        context: ContextConfig { repo_map: false, max_files: 50 },
        lsp: LspConfig { enabled: false, timeout_ms: 4_321 },
        security: SecurityConfig { redact_secrets: false },
        repair: RepairConfig { attempts: 9 },
    };
    agent.queue_live_settings(settings.clone());

    let second = drive(&mut agent, "hello again").await;
    assert!(second.iter().any(|event| matches!(event, AgentEvent::Finished { .. })));
    let second_prompt = provider.systems.lock().expect("lock is not poisoned")[1].clone();
    assert!(!second_prompt.contains("Repository map"), "live context change refreshed the prompt");
    assert_eq!(agent.live_settings_snapshot(), settings);
    assert_eq!(agent.model_id(), "test/recording");
}
