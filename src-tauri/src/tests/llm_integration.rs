//! LLM integration tests — require API keys for real provider calls.
//!
//! Run with: `cargo test --features llm-integration`
//!
//! The `live_` tests exercise the reasoning fallback against one real model.
//! Each one returns early, as a pass, unless the variables it needs are set:
//!   - LLM_PROVIDER: provider id (required), e.g. "qwen" or "openrouter"
//!   - LLM_API_KEY: key for the provider (not needed for ollama)
//!   - LLM_MODEL: request model id (required)
//!   - LLM_BASE_URL: optional; the provider's default is used otherwise
//!   - LLM_EXPECT_AUTO_STEP: optional step (low | on | default) that a polish
//!     is expected to settle on because the model refuses "off"
//!   - LLM_EXPECT_TEST_STEP: optional step (a tier name, on or default) that
//!     the settings test is expected to report
//!   - LLM_MANUAL_EFFORT: optional manual tier for the manual test
//!   - LLM_MANUAL_EFFORT_REFUSED: optional; that tier is known to be refused
//!
//! Each call sends one short built-in transcript to the provider.

use std::env;
use std::str::FromStr;

use crate::config::fixtures::{
    self, config, to_yaml, with_credentials, with_model, with_params, with_provider,
    with_request_model,
};
use crate::config::{AppConfig, ConfigManager};
use crate::errors::AppErrorCode;
use crate::llm::{
    self, AutoReasoningStep, LlmModelParams, LlmPurpose, PolishOutcome, ReasoningEffort,
};
use crate::model::{CapabilityKind, ModelRegistry};

/// A non-empty environment variable.
fn var(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// One real model behind a fresh config manager in a temporary data dir, so
/// the user's own `config.yaml` is never read or written.
struct LiveRun {
    data: tempfile::TempDir,
    resources: tempfile::TempDir,
    config: AppConfig,
    manager: ConfigManager,
    registry: ModelRegistry,
}

/// `None` unless the environment names a model to call.
fn live_run(params: Option<LlmModelParams>) -> Option<LiveRun> {
    let provider = var("LLM_PROVIDER")?;
    let api_key = match var("LLM_API_KEY") {
        Some(api_key) => api_key,
        None if provider == "ollama" => String::new(),
        None => return None,
    };
    let model = var("LLM_MODEL")?;
    let config = with_provider(config(serde_json::json!({})), &provider);
    let config = with_model(config, &provider, CapabilityKind::Llm, "live-model");
    let config = with_request_model(config, &provider, CapabilityKind::Llm, "live-model", &model);
    let config = with_params(
        config,
        &provider,
        CapabilityKind::Llm,
        "live-model",
        serde_json::to_value(params).unwrap(),
    );
    // Each credential goes where the bundled catalog declares it.
    let registry: ModelRegistry = fixtures::registry();
    let mut credentials = serde_json::Map::new();
    credentials.insert("api_key".into(), serde_json::json!(api_key));
    if let Some(url) = var("LLM_BASE_URL") {
        credentials.insert("url".into(), serde_json::json!(url));
    }
    let mut config = config;
    for (key, value) in credentials {
        let scope = registry
            .provider(&provider)
            .and_then(|declared| declared.scope_of(CapabilityKind::Llm, &key));
        if let Some(scope) = scope {
            config = with_credentials(config, &provider, scope, serde_json::json!({ key: value }));
        }
    }
    let mut config = config;
    config.active.set(
        CapabilityKind::Llm,
        Some(crate::config::ModelRef::new(&provider, "live-model")),
    );
    let data = tempfile::tempdir().unwrap();
    let resources = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join("config.yaml"), to_yaml(&config)).unwrap();
    let manager = ConfigManager::new(data.path(), resources.path());
    Some(LiveRun {
        data,
        resources,
        config,
        manager,
        registry,
    })
}

/// The automatic step recorded on the live model, if any.
fn stored_step(manager: &ConfigManager) -> Option<AutoReasoningStep> {
    let config = manager.load_config().unwrap();
    config
        .selection(CapabilityKind::Llm)
        .and_then(|selection| config.selected_entry(CapabilityKind::Llm, selection))
        .map(|entry| entry.llm_params().auto_reasoning_effort)
        .flatten()
}

/// A real polish in automatic mode, with the config `manager` has on disk.
async fn polish(run: &LiveRun, manager: &ConfigManager) -> PolishOutcome {
    let snapshot = manager.polish_snapshot().unwrap();
    llm::polish_transcript(
        &snapshot,
        &[],
        Some("prompt-general"),
        &[],
        &run.registry,
        llm::TEST_TRANSCRIPT,
        manager,
    )
    .await
}

/// A real polish in automatic mode. When `LLM_EXPECT_AUTO_STEP` is set the
/// model is known to refuse "off": the polish must settle on that step and
/// record it, and a polish after a restart must go through with the recorded
/// step read back from disk. Without the variable "off" is accepted and
/// nothing may be recorded.
#[tokio::test]
async fn live_polish_runs_the_automatic_chain() {
    let Some(run) = live_run(None) else {
        return;
    };
    let expected = var("LLM_EXPECT_AUTO_STEP");

    assert!(
        matches!(polish(&run, &run.manager).await, PolishOutcome::Polished(_)),
        "the first polish"
    );
    let recorded = stored_step(&run.manager);
    match expected.as_deref().and_then(|step| step.parse().ok()) {
        Some(expected) => assert_eq!(
            recorded,
            Some(expected),
            "the step recorded by the first polish"
        ),
        None => assert_eq!(
            recorded, None,
            "nothing is recorded while \"off\" is accepted"
        ),
    }

    // A fresh manager, as after a restart, works from the recorded step. That
    // it is what the first request asks for is pinned by the wiremock tests of
    // `call_llm`; here both requests end in the same reply.
    let restarted = ConfigManager::new(run.data.path(), run.resources.path());
    assert!(
        matches!(polish(&run, &restarted).await, PolishOutcome::Polished(_)),
        "the polish after a restart"
    );
    assert_eq!(stored_step(&restarted), recorded);
}

/// The settings "test" sends the same requests but leaves the stored step
/// alone. `LLM_EXPECT_TEST_STEP` names the step it is expected to report.
#[tokio::test]
async fn live_settings_test_reports_its_step_without_recording_it() {
    let Some(run) = live_run(None) else {
        return;
    };

    let reply = llm::call_llm(
        &run.config,
        &run.registry,
        llm::TEST_TRANSCRIPT,
        llm::TEST_PROMPT,
        LlmPurpose::Test,
    )
    .await
    .unwrap();

    if let Some(expected) = var("LLM_EXPECT_TEST_STEP") {
        assert_eq!(reply.reasoning_step, expected);
    }
    assert_eq!(stored_step(&run.manager), None);
}

/// A polish with a manually chosen tier (`LLM_MANUAL_EFFORT`). With
/// `LLM_MANUAL_EFFORT_REFUSED` the model is known to refuse what the request
/// carries for that tier and the polish must say so instead of falling back.
#[tokio::test]
async fn live_manual_tier_is_either_applied_or_reported() {
    let Some(tier) = var("LLM_MANUAL_EFFORT") else {
        return;
    };
    let tier = ReasoningEffort::from_str(&tier).expect("LLM_MANUAL_EFFORT must be a tier name");
    let Some(run) = live_run(Some(LlmModelParams {
        reasoning_effort: Some(tier),
        ..Default::default()
    })) else {
        return;
    };

    let outcome = polish(&run, &run.manager).await;
    if var("LLM_MANUAL_EFFORT_REFUSED").is_some() {
        let PolishOutcome::Failed(error) = outcome else {
            panic!("the manual tier was expected to be refused");
        };
        assert_eq!(error.code, AppErrorCode::LlmReasoningEffortRejected);
        // The refusal names what went out: a switch-only interface sends any
        // tier above off as "on".
        let provider = run
            .config
            .selection(CapabilityKind::Llm)
            .expect("a live model is selected")
            .provider
            .clone();
        let sent = match (provider.as_str(), tier) {
            ("siliconflow", tier) if tier != ReasoningEffort::None => "on",
            (_, tier) => tier.as_str(),
        };
        assert_eq!(error.params.get("effort").map(String::as_str), Some(sent));
    } else {
        assert!(
            matches!(outcome, PolishOutcome::Polished(_)),
            "the manual tier was expected to be accepted"
        );
    }
    // A manual tier is never replaced by an automatic result.
    assert_eq!(stored_step(&run.manager), None);
}
