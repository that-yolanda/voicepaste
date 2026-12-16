//! LLM provider sections of the config: provider credentials, model lists and
//! the reasoning parameters the backend records for a model.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::llm::{AutoReasoningStep, LlmModelParams};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LlmConfig {
    #[serde(default = "default_llm_provider")]
    pub provider: String,
    /// Default model id within the active provider. Empty = first visible model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default)]
    pub deepseek: Option<ProviderConfig>,
    #[serde(default)]
    pub openai: Option<ProviderConfig>,
    #[serde(default)]
    pub anthropic: Option<ProviderConfig>,
    #[serde(default)]
    pub gemini: Option<ProviderConfig>,
    #[serde(default)]
    pub openrouter: Option<ProviderConfig>,
    #[serde(default)]
    pub siliconflow: Option<ProviderConfig>,
    #[serde(default)]
    pub ollama: Option<ProviderConfig>,
    #[serde(default)]
    pub bytedance: Option<ProviderConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qwen: Option<ProviderConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_openai: Option<ProviderConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openai_compatible: Option<ProviderConfig>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    /// Positive model list. Absent = show all registry presets for the
    /// provider; present = the list is the truth (removals included).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<LlmModelEntry>>,
}

/// One entry of a provider's positive model list (`llm.<provider>.models`).
/// Preset entries reference a registry model by id and carry only the user's
/// delta; custom entries use `id` itself as the request model string.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LlmModelEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Overrides the request model string (preset id → vendor string, e.g.
    /// doubao-seed-1-6 → doubao-seed-1-6-250615).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<LlmModelParams>,
}

/// The `llm.<provider>` section of a raw config.
pub(super) fn llm_provider_section<'a>(
    config: &'a serde_norway::Value,
    provider: &str,
) -> Option<&'a serde_norway::Value> {
    config.get("llm").and_then(|llm| llm.get(provider))
}

/// The model list under `llm.<provider>.models`.
pub(super) fn llm_model_entries<'a>(
    config: &'a serde_norway::Value,
    provider: &str,
) -> Option<&'a serde_norway::Sequence> {
    llm_provider_section(config, provider)?
        .get("models")?
        .as_sequence()
}

/// The same list, for writing.
pub(super) fn llm_model_entries_mut<'a>(
    config: &'a mut serde_norway::Value,
    provider: &str,
) -> Option<&'a mut serde_norway::Sequence> {
    config
        .get_mut("llm")?
        .get_mut(provider)?
        .get_mut("models")?
        .as_sequence_mut()
}

pub(super) fn auto_step_of(value: &serde_norway::Value) -> Option<AutoReasoningStep> {
    value.as_str().and_then(|step| step.parse().ok())
}

pub(super) fn param<'a>(
    entry: &'a serde_norway::Value,
    key: &str,
) -> Option<&'a serde_norway::Value> {
    entry.get("params").and_then(|params| params.get(key))
}

/// The model entry a step was found for, when it still is that model: the
/// entry exists under a built-in provider's section, asks for the same request
/// string (`model_id` as stored) and has no manual tier.
pub(super) fn entry_for_step<'a>(
    raw: &'a mut serde_norway::Value,
    provider: &str,
    entry_id: &str,
    model_id: Option<&str>,
) -> Option<&'a mut serde_norway::Value> {
    // `provider` names a config section, and `llm.provider` is user-editable:
    // only a built-in one is ever written.
    if !crate::llm::LLM_PROVIDERS.contains(&provider) {
        return None;
    }
    let entry = llm_model_entries_mut(raw, provider).and_then(|models| {
        models
            .iter_mut()
            .find(|entry| entry.get("id").and_then(serde_norway::Value::as_str) == Some(entry_id))
    })?;
    (entry.get("model_id").and_then(serde_norway::Value::as_str) == model_id
        && param(entry, "reasoning_effort").is_none())
    .then_some(entry)
}

/// `auto_reasoning_effort` is the backend's alone to record, after a polish
/// or a detection of the settings page. A save of the whole config therefore
/// never keeps what it brings for it: the step is dropped, then the stored
/// one is put back from disk.
///
/// The stored step is only reused while nothing that could invalidate it
/// changed: the entry's manual tier (in either direction, so picking a tier,
/// returning to automatic and resetting all drop it), the model it requests
/// and the provider's base URL.
pub(super) fn preserve_auto_reasoning(
    incoming: &mut serde_norway::Value,
    on_disk: &serde_norway::Value,
) {
    for provider in crate::llm::LLM_PROVIDERS {
        let same_endpoint = llm_base_url(incoming, provider) == llm_base_url(on_disk, provider);
        let stored = llm_model_entries(on_disk, provider);
        let Some(entries) = llm_model_entries_mut(incoming, provider) else {
            continue;
        };
        for entry in entries {
            remove_param(entry, "auto_reasoning_effort");
            let Some(id) = entry.get("id").and_then(serde_norway::Value::as_str) else {
                continue;
            };
            let Some(stored_entry) = stored.and_then(|stored| {
                stored.iter().find(|candidate| {
                    candidate.get("id").and_then(serde_norway::Value::as_str) == Some(id)
                })
            }) else {
                continue;
            };
            let unchanged = param(entry, "reasoning_effort")
                == param(stored_entry, "reasoning_effort")
                && entry.get("model_id") == stored_entry.get("model_id");
            if !same_endpoint || !unchanged {
                continue;
            }
            if let Some(step) = param(stored_entry, "auto_reasoning_effort") {
                set_param(entry, "auto_reasoning_effort", step.clone());
            }
        }
    }
}

/// Remove `params.<key>` from a model entry, and `params` with its last key.
pub(super) fn remove_param(entry: &mut serde_norway::Value, key: &str) {
    if let Some(params) = entry
        .get_mut("params")
        .and_then(serde_norway::Value::as_mapping_mut)
    {
        params.remove(key);
        if params.is_empty() {
            if let Some(mapping) = entry.as_mapping_mut() {
                mapping.remove("params");
            }
        }
    }
}

/// Base URL a raw config calls a provider at, spelled the same for a blank
/// URL and for the default it stands for.
pub(super) fn llm_base_url(config: &serde_norway::Value, provider: &str) -> String {
    crate::llm::provider_base_url(
        provider,
        llm_provider_section(config, provider)
            .and_then(|section| section.get("url"))
            .and_then(serde_norway::Value::as_str)
            .unwrap_or_default(),
    )
}

/// Set `params.<key>` on a model entry, creating `params` when absent. Does
/// nothing when the entry cannot hold it.
pub(super) fn set_param(
    entry: &mut serde_norway::Value,
    key: &str,
    value: serde_norway::Value,
) -> Option<()> {
    if !entry
        .get("params")
        .is_some_and(serde_norway::Value::is_mapping)
    {
        entry.as_mapping_mut()?.insert(
            "params".into(),
            serde_norway::Value::Mapping(serde_norway::Mapping::new()),
        );
    }
    entry
        .get_mut("params")?
        .as_mapping_mut()?
        .insert(key.into(), value);
    Some(())
}

/// Shared (provider-wide) credentials stored under
/// `model_providers.credentials.<provider_id>`. No built-in provider uses
/// this scope yet; the structure serves aggregator/gateway providers where
/// one key covers both capabilities.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderSharedCredentials {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// `model_providers` config section: which providers the model services page
/// shows (positive list) plus provider-wide shared credentials.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelProvidersConfig {
    /// Absent = default set (bytedance + local_asr). Mirrored by the frontend
    /// in `web/src/settings/lib/providers.ts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<BTreeMap<String, ProviderSharedCredentials>>,
}

pub(super) fn default_llm_provider() -> String {
    "bytedance".to_string()
}

#[cfg(test)]
mod reasoning_tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::config::ConfigManager;
    use crate::llm::AutoReasoningStep;
    use crate::llm::LlmModelParams;
    use crate::llm::ReasoningEffort;
    use crate::llm::ReasoningEffort::{High, Low as LowTier, None as Off};
    use std::fs;
    use AutoReasoningStep::{Low, On};

    const QWEN_DEFAULT_URL: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";

    /// A config manager over a temp dir whose config.yaml holds one Qwen
    /// model, `m1`, with the given parameters.
    fn manager_with_model(
        params: Option<LlmModelParams>,
    ) -> (tempfile::TempDir, tempfile::TempDir, ConfigManager) {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let config = AppConfig {
            llm: serde_json::from_value(serde_json::json!({
                "provider": "qwen",
                "qwen": {
                    "url": QWEN_DEFAULT_URL,
                    "api_key": "k",
                    "models": [{"id": "m1", "params": params}]
                }
            }))
            .unwrap(),
            ..Default::default()
        };
        fs::write(
            data.path().join("config.yaml"),
            serde_norway::to_string(&config).unwrap(),
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        (data, resources, manager)
    }

    /// The parameters of `m1` as the config manager currently reads them.
    fn stored_params(manager: &ConfigManager) -> LlmModelParams {
        params_of(&manager.load_config().unwrap())
    }

    /// The parameters of `m1` as they are on disk.
    fn params_on_disk(data: &tempfile::TempDir) -> LlmModelParams {
        let config: AppConfig =
            serde_norway::from_str(&fs::read_to_string(data.path().join("config.yaml")).unwrap())
                .unwrap();
        params_of(&config)
    }

    fn params_of(config: &AppConfig) -> LlmModelParams {
        config
            .llm
            .qwen
            .as_ref()
            .and_then(|section| section.models.as_ref())
            .and_then(|models| models.first())
            .and_then(|model| model.params.clone())
            .unwrap_or_default()
    }

    // ── lenient parsing ────────────────────────────────────────────────────

    #[test]
    fn recorded_steps_round_trip_through_yaml() {
        // `on` is a boolean in YAML 1.1: it must come back as the step, not as
        // something the lenient reader has to discard.
        for step in [Low, On, AutoReasoningStep::Default] {
            let params = LlmModelParams {
                reasoning_effort: Some(High),
                auto_reasoning_effort: Some(step),
                ..Default::default()
            };
            let yaml = serde_norway::to_string(&params).unwrap();
            let back: LlmModelParams = serde_norway::from_str(&yaml).unwrap();
            assert_eq!(back, params, "{yaml}");
        }
    }

    #[test]
    fn every_manual_tier_goes_by_its_own_name() {
        for (tier, name) in [
            (ReasoningEffort::None, "none"),
            (ReasoningEffort::Minimal, "minimal"),
            (ReasoningEffort::Low, "low"),
            (ReasoningEffort::Medium, "medium"),
            (ReasoningEffort::High, "high"),
            (ReasoningEffort::XHigh, "xhigh"),
            (ReasoningEffort::Max, "max"),
        ] {
            // Providers are asked by name, YAML holds it, lenient parsing reads it.
            assert_eq!(tier.as_str(), name);
            assert_eq!(name.parse::<ReasoningEffort>().unwrap(), tier);
            let yaml = serde_norway::to_string(&LlmModelParams {
                reasoning_effort: Some(tier),
                ..Default::default()
            })
            .unwrap();
            let back: LlmModelParams = serde_norway::from_str(&yaml).unwrap();
            assert_eq!(back.reasoning_effort, Some(tier), "{yaml}");
        }
    }

    #[test]
    fn unknown_or_mistyped_reasoning_values_read_as_unset() {
        for yaml in [
            "reasoning_effort: ultra",
            "reasoning_effort: true",
            "reasoning_effort: 3",
            "auto_reasoning_effort: high",
            "auto_reasoning_effort: false",
        ] {
            let params: LlmModelParams = serde_norway::from_str(yaml).unwrap();
            assert_eq!(params.reasoning_effort, None, "{yaml}");
            assert_eq!(params.auto_reasoning_effort, None, "{yaml}");
        }
        let params: LlmModelParams = serde_norway::from_str("reasoning_effort: low").unwrap();
        assert_eq!(params.reasoning_effort, Some(LowTier));
        let params: LlmModelParams = serde_norway::from_str("auto_reasoning_effort: on").unwrap();
        assert_eq!(params.auto_reasoning_effort, Some(On));
    }

    #[test]
    fn a_bad_reasoning_value_does_not_reset_the_whole_config() {
        // `read_config_from_disk` falls back to `AppConfig::default()` on any
        // parse failure; a typo in one model must not cost the user every setting.
        let data = tempfile::tempdir().unwrap();
        let mut raw = serde_norway::to_value(AppConfig::default()).unwrap();
        raw["config_version"] = 7.into();
        raw["llm"] = serde_norway::from_str(
            "provider: qwen\n\
             qwen:\n\
             \x20 api_key: k\n\
             \x20 models:\n\
             \x20   - id: m1\n\
             \x20     params:\n\
             \x20       reasoning_effort: ultra\n\
             \x20       auto_reasoning_effort: true\n\
             \x20       temperature: 0.5\n",
        )
        .unwrap();
        let file = data.path().join("config.yaml");
        fs::write(&file, serde_norway::to_string(&raw).unwrap()).unwrap();

        let parsed: AppConfig =
            serde_norway::from_str(&fs::read_to_string(&file).unwrap()).unwrap();

        assert_eq!(parsed.config_version, 7);
        assert_eq!(parsed.llm.provider, "qwen");
        let params = params_of(&parsed);
        assert_eq!(params.reasoning_effort, None);
        assert_eq!(params.auto_reasoning_effort, None);
        assert_eq!(params.temperature, Some(0.5));
    }

    // ── recording the settled step ─────────────────────────────────────────

    #[test]
    fn a_recorded_step_reaches_the_file_and_survives_a_restart() {
        let (data, resources, manager) = manager_with_model(None);

        let recorded = manager
            .remember_auto_reasoning("qwen", "m1", None, QWEN_DEFAULT_URL, None, Low)
            .unwrap();

        assert!(recorded);
        assert_eq!(stored_params(&manager).auto_reasoning_effort, Some(Low));
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(Low));
        assert!(fs::read_to_string(data.path().join("config.yaml"))
            .unwrap()
            .contains("auto_reasoning_effort: low"));
        // The staging file never outlives the write, and a restart sees the step.
        assert!(!data.path().join("config.yaml.tmp").exists());
        let restarted = ConfigManager::new(data.path(), resources.path());
        assert_eq!(stored_params(&restarted).auto_reasoning_effort, Some(Low));
    }

    #[test]
    fn recording_is_skipped_when_the_entry_cannot_be_found() {
        let (_data, _resources, manager) = manager_with_model(None);

        for (provider, entry) in [
            ("qwen", "removed-model"),
            ("not-a-provider", "m1"),
            ("../qwen", "m1"),
        ] {
            assert!(!manager
                .remember_auto_reasoning(provider, entry, None, QWEN_DEFAULT_URL, None, Low)
                .unwrap());
        }
        assert_eq!(stored_params(&manager).auto_reasoning_effort, None);
    }

    #[test]
    fn recording_is_skipped_once_a_manual_tier_is_set() {
        let (data, _resources, manager) = manager_with_model(Some(LlmModelParams {
            reasoning_effort: Some(High),
            ..Default::default()
        }));

        let recorded = manager
            .remember_auto_reasoning("qwen", "m1", None, QWEN_DEFAULT_URL, None, Low)
            .unwrap();

        assert!(!recorded);
        assert_eq!(
            params_on_disk(&data),
            LlmModelParams {
                reasoning_effort: Some(High),
                ..Default::default()
            }
        );
    }

    #[test]
    fn recording_is_skipped_when_the_stored_step_changed_meanwhile() {
        // A request began seeing no stored step; meanwhile another one settled on "low".
        let (data, _resources, manager) = manager_with_model(None);
        manager
            .remember_auto_reasoning("qwen", "m1", None, QWEN_DEFAULT_URL, None, Low)
            .unwrap();

        // The first request must not overwrite that newer result...
        assert!(!manager
            .remember_auto_reasoning(
                "qwen",
                "m1",
                None,
                QWEN_DEFAULT_URL,
                None,
                AutoReasoningStep::Default
            )
            .unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(Low));
        // ...but a request that began from the stored step may move on from it.
        assert!(manager
            .remember_auto_reasoning(
                "qwen",
                "m1",
                None,
                QWEN_DEFAULT_URL,
                Some(Low),
                AutoReasoningStep::Default
            )
            .unwrap());
        assert_eq!(
            params_on_disk(&data).auto_reasoning_effort,
            Some(AutoReasoningStep::Default)
        );
    }

    #[test]
    fn recording_is_skipped_when_the_entry_now_asks_for_another_model() {
        // The request began for the model the entry asked for then...
        let (data, _resources, manager) = manager_with_model(None);
        let mut config = manager.load_config().unwrap();
        // ...and meanwhile the entry was pointed at another one.
        config.llm.qwen.as_mut().unwrap().models.as_mut().unwrap()[0].model_id =
            Some("other-model".into());
        manager
            .save_config(&serde_norway::to_value(config).unwrap())
            .unwrap();

        assert!(!manager
            .remember_auto_reasoning("qwen", "m1", None, QWEN_DEFAULT_URL, None, Low)
            .unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, None);

        // A request that began for the model the entry asks for now is recorded.
        assert!(manager
            .remember_auto_reasoning(
                "qwen",
                "m1",
                Some("other-model"),
                QWEN_DEFAULT_URL,
                None,
                Low
            )
            .unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(Low));
    }

    #[test]
    fn recording_is_skipped_when_the_endpoint_changed_meanwhile() {
        let (data, _resources, manager) = manager_with_model(None);
        let mut config = manager.load_config().unwrap();
        config.llm.qwen.as_mut().unwrap().url = "https://other.example/v1/".into();
        manager
            .save_config(&serde_norway::to_value(config).unwrap())
            .unwrap();

        // Found at the default endpoint, which is no longer where the provider is called.
        assert!(!manager
            .remember_auto_reasoning("qwen", "m1", None, QWEN_DEFAULT_URL, None, Low)
            .unwrap());
        // The URL is compared as the request spells it, without its trailing slash.
        assert!(manager
            .remember_auto_reasoning("qwen", "m1", None, "https://other.example/v1", None, Low)
            .unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(Low));
    }

    // ── keeping the recorded step when the settings page saves ─────────────

    /// A raw config with the single Qwen model `m1`.
    fn config_with(params: &str, url: &str) -> serde_norway::Value {
        serde_norway::from_str(&format!(
            "llm:\n  provider: qwen\n  qwen:\n    url: {url}\n    api_key: k\n    models:\n      - id: m1\n        params: {params}\n"
        ))
        .unwrap()
    }

    fn first_entry<'a>(
        config: &'a serde_norway::Value,
        provider: &str,
    ) -> Option<&'a serde_norway::Value> {
        config
            .get("llm")
            .and_then(|llm| llm.get(provider))
            .and_then(|section| section.get("models"))
            .and_then(serde_norway::Value::as_sequence)
            .and_then(|models| models.first())
    }

    fn recorded_auto_step(config: &serde_norway::Value) -> Option<String> {
        first_entry(config, "qwen")
            .and_then(|model| param(model, "auto_reasoning_effort"))
            .and_then(serde_norway::Value::as_str)
            .map(str::to_string)
    }

    fn manual_tier(config: &serde_norway::Value) -> Option<String> {
        first_entry(config, "qwen")
            .and_then(|model| param(model, "reasoning_effort"))
            .and_then(serde_norway::Value::as_str)
            .map(str::to_string)
    }

    #[test]
    fn an_untouched_entry_keeps_its_recorded_step() {
        // What the settings UI sends back: the entry without the backend's field.
        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        let mut incoming = config_with("{}", "");

        preserve_auto_reasoning(&mut incoming, &on_disk);

        assert_eq!(recorded_auto_step(&incoming).as_deref(), Some("low"));
        assert_eq!(recorded_auto_step(&on_disk).as_deref(), Some("low"));
    }

    #[test]
    fn a_blank_url_and_the_spelled_out_default_are_the_same_endpoint() {
        let on_disk = config_with("{auto_reasoning_effort: default}", QWEN_DEFAULT_URL);
        let mut incoming = config_with("{}", "");

        preserve_auto_reasoning(&mut incoming, &on_disk);

        assert_eq!(recorded_auto_step(&incoming).as_deref(), Some("default"));
    }

    #[test]
    fn a_changed_provider_url_drops_the_recorded_step() {
        let on_disk = config_with("{auto_reasoning_effort: on}", "");
        let mut incoming = config_with("{}", "https://relay.example/compatible-mode/v1");

        preserve_auto_reasoning(&mut incoming, &on_disk);

        assert_eq!(recorded_auto_step(&incoming), None);
    }

    #[test]
    fn a_changed_manual_tier_drops_the_recorded_step_in_either_direction() {
        // Picking a tier: the tier stays, the recorded step goes...
        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        let mut picked = config_with("{reasoning_effort: high}", "");
        preserve_auto_reasoning(&mut picked, &on_disk);
        assert_eq!(manual_tier(&picked).as_deref(), Some("high"));
        assert_eq!(recorded_auto_step(&picked), None);

        // ...and so does returning to automatic or resetting, where the tier is removed.
        let on_disk_with_tier =
            config_with("{reasoning_effort: high, auto_reasoning_effort: low}", "");
        let mut back_to_auto = config_with("{}", "");
        preserve_auto_reasoning(&mut back_to_auto, &on_disk_with_tier);
        assert_eq!(manual_tier(&back_to_auto), None);
        assert_eq!(recorded_auto_step(&back_to_auto), None);
    }

    #[test]
    fn a_changed_model_id_drops_the_recorded_step() {
        let config = |model: &str, params: &str| {
            serde_norway::from_str::<serde_norway::Value>(&format!(
                "llm:\n  provider: qwen\n  qwen:\n    api_key: k\n    models:\n      - id: m1\n        model_id: {model}\n        params: {params}\n"
            ))
            .unwrap()
        };
        let on_disk = config("model-a", "{auto_reasoning_effort: low}");

        // The same model still answers the request.
        let mut same = config("model-a", "{}");
        preserve_auto_reasoning(&mut same, &on_disk);
        assert_eq!(recorded_auto_step(&same).as_deref(), Some("low"));

        // The entry now requests another model, which the step says nothing about.
        let mut other = config("model-b", "{}");
        preserve_auto_reasoning(&mut other, &on_disk);
        assert_eq!(recorded_auto_step(&other), None);
    }

    #[test]
    fn a_step_a_save_brings_is_never_kept() {
        // Only the backend records steps, so a save from a stale snapshot can
        // neither set nor change one.
        let mut none_stored = config_with("{auto_reasoning_effort: low}", "");
        preserve_auto_reasoning(&mut none_stored, &config_with("{}", ""));
        assert_eq!(recorded_auto_step(&none_stored), None);

        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        let mut incoming = config_with("{auto_reasoning_effort: default}", "");
        preserve_auto_reasoning(&mut incoming, &on_disk);
        assert_eq!(recorded_auto_step(&incoming).as_deref(), Some("low"));
    }

    #[test]
    fn other_entries_and_custom_gateways_are_never_touched() {
        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        for yaml in [
            // Another model of the same provider.
            "llm:\n  provider: qwen\n  qwen:\n    api_key: k\n    models:\n      - id: m2\n",
            // The custom gateway is not among the providers with a request dialect.
            "llm:\n  provider: custom_openai\n  custom_openai:\n    url: https://gateway.example/v1\n    api_key: k\n    models:\n      - id: m1\n",
        ] {
            let mut incoming: serde_norway::Value = serde_norway::from_str(yaml).unwrap();
            let before = incoming.clone();

            preserve_auto_reasoning(&mut incoming, &on_disk);

            assert_eq!(incoming, before);
        }
    }

    #[test]
    fn saving_settings_through_the_manager_keeps_the_recorded_step() {
        let (data, _resources, manager) = manager_with_model(None);
        manager
            .remember_auto_reasoning("qwen", "m1", None, QWEN_DEFAULT_URL, None, Low)
            .unwrap();
        // The UI rebuilds the model list from what it displays: the tier and the
        // other parameters, not the backend's field.
        let mut config = manager.load_config().unwrap();
        let models = config.llm.qwen.as_mut().unwrap().models.as_mut().unwrap();
        models[0].params = Some(LlmModelParams {
            temperature: Some(0.2),
            ..Default::default()
        });

        manager
            .save_config(&serde_norway::to_value(config).unwrap())
            .unwrap();

        assert_eq!(
            params_on_disk(&data),
            LlmModelParams {
                auto_reasoning_effort: Some(Low),
                temperature: Some(0.2),
                ..Default::default()
            }
        );
    }

    #[test]
    fn saving_a_manually_picked_tier_clears_the_recorded_step() {
        let (data, _resources, manager) = manager_with_model(None);
        manager
            .remember_auto_reasoning("qwen", "m1", None, QWEN_DEFAULT_URL, None, Low)
            .unwrap();
        let mut config = manager.load_config().unwrap();
        let models = config.llm.qwen.as_mut().unwrap().models.as_mut().unwrap();
        models[0].params = Some(LlmModelParams {
            reasoning_effort: Some(Off),
            ..Default::default()
        });

        manager
            .save_config(&serde_norway::to_value(config).unwrap())
            .unwrap();

        assert_eq!(params_on_disk(&data).auto_reasoning_effort, None);
        assert_eq!(params_on_disk(&data).reasoning_effort, Some(Off));
    }

    // ── recording what a detection of the settings page settled on ─────────

    #[test]
    fn a_detected_step_is_recorded_and_a_later_detection_replaces_or_clears_it() {
        let (data, _resources, manager) = manager_with_model(None);

        assert!(manager
            .record_detected_step("qwen", "m1", None, Some(Low))
            .unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(Low));
        assert!(manager
            .record_detected_step("qwen", "m1", None, Some(On))
            .unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(On));
        // The model came to accept "off": the step goes, and `params` with it.
        assert!(manager
            .record_detected_step("qwen", "m1", None, None)
            .unwrap());
        assert_eq!(params_on_disk(&data), LlmModelParams::default());
    }

    #[test]
    fn recording_a_step_that_is_already_stored_writes_nothing() {
        let (_data, _resources, manager) = manager_with_model(None);

        assert!(!manager
            .record_detected_step("qwen", "m1", None, None)
            .unwrap());
        manager
            .record_detected_step("qwen", "m1", None, Some(Low))
            .unwrap();
        assert!(!manager
            .record_detected_step("qwen", "m1", None, Some(Low))
            .unwrap());
    }

    #[test]
    fn a_detection_leaves_a_manual_tier_to_its_user() {
        // The user's tier is sent as picked; no detected step is kept beside it.
        let chosen = LlmModelParams {
            reasoning_effort: Some(High),
            ..Default::default()
        };
        let (data, _resources, manager) = manager_with_model(Some(chosen.clone()));

        assert!(!manager
            .record_detected_step("qwen", "m1", None, Some(Low))
            .unwrap());
        assert_eq!(params_on_disk(&data), chosen);
    }

    #[test]
    fn a_detection_records_nothing_for_a_model_that_is_no_longer_there() {
        let (_data, _resources, manager) = manager_with_model(None);

        for (provider, entry, model) in [
            ("qwen", "removed-model", None),
            ("qwen", "m1", Some("another-request-string")),
            ("not-a-provider", "m1", None),
            ("../qwen", "m1", None),
        ] {
            assert!(!manager
                .record_detected_step(provider, entry, model, Some(Low))
                .unwrap());
        }
        assert_eq!(stored_params(&manager).auto_reasoning_effort, None);
    }
}
