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

use crate::config::{
    AppConfig, AutoReasoningStep, ConfigManager, LlmConfig, LlmModelEntry, LlmModelParams,
    ProviderConfig, ReasoningEffort,
};
use crate::errors::AppErrorCode;
use crate::llm::{self, LlmPurpose, PolishOutcome};
use crate::model::ModelRegistry;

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
    let section = ProviderConfig {
        url: var("LLM_BASE_URL").unwrap_or_default(),
        api_key,
        models: Some(vec![LlmModelEntry {
            id: "live-model".to_string(),
            model_id: Some(model),
            params,
            ..Default::default()
        }]),
    };
    let mut llm = LlmConfig {
        provider: provider.clone(),
        default_model: Some("live-model".to_string()),
        ..Default::default()
    };
    match provider.as_str() {
        "deepseek" => llm.deepseek = Some(section),
        "openai" => llm.openai = Some(section),
        "anthropic" => llm.anthropic = Some(section),
        "gemini" => llm.gemini = Some(section),
        "openrouter" => llm.openrouter = Some(section),
        "siliconflow" => llm.siliconflow = Some(section),
        "ollama" => llm.ollama = Some(section),
        "bytedance" => llm.bytedance = Some(section),
        "qwen" => llm.qwen = Some(section),
        _ => llm.custom_openai = Some(section),
    }
    let config = AppConfig {
        llm,
        ..Default::default()
    };
    let data = tempfile::tempdir().unwrap();
    let resources = tempfile::tempdir().unwrap();
    std::fs::write(
        data.path().join("config.yaml"),
        serde_norway::to_string(&config).unwrap(),
    )
    .unwrap();
    let manager = ConfigManager::new(data.path(), resources.path());
    let registry = serde_json::from_str(include_str!("../../../registry.json")).unwrap();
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
    let llm = manager.load_config().unwrap().llm;
    [
        llm.deepseek,
        llm.openai,
        llm.anthropic,
        llm.gemini,
        llm.openrouter,
        llm.siliconflow,
        llm.ollama,
        llm.bytedance,
        llm.qwen,
    ]
    .into_iter()
    .flatten()
    .filter_map(|section| section.models)
    .flatten()
    .filter_map(|model| model.params)
    .find_map(|params| params.auto_reasoning_effort)
}

/// A real polish in automatic mode, with the config `manager` has on disk.
async fn polish(run: &LiveRun, manager: &ConfigManager) -> PolishOutcome {
    let config = manager.load_config().unwrap();
    llm::polish_transcript(
        &config,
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
        &run.config.llm,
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
        let sent = match (run.config.llm.provider.as_str(), tier) {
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
