//! ASR model resolution: which model is selected, how a model's effective
//! settings are layered and where user-added catalog models are stored.

use std::collections::BTreeMap;

use crate::asr::doubao::DoubaoStreamingConfig;
use crate::model::{CustomAsrModel, ModelRegistry};

use super::audio::profile_to_json;
use super::{AppConfig, DOUBAO_STREAMING_ID};

impl AppConfig {
    pub fn audio_provider(&self) -> &str {
        self.audio
            .get("provider")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
    }

    /// ASR models the user added from the online catalog
    /// (`audio.custom_models`). An entry that cannot be read is skipped
    /// rather than taking the whole config down.
    pub fn custom_asr_models(&self) -> Vec<CustomAsrModel> {
        self.audio
            .get(CUSTOM_ASR_MODELS_KEY)
            .and_then(serde_norway::Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|entry| serde_norway::from_value::<CustomAsrModel>(entry.clone()).ok())
            .filter(|model| !model.id.trim().is_empty() && !model.model.trim().is_empty())
            .collect()
    }

    /// Resolve effective config for any engine by merging four layers:
    ///   1. registry.json → defaults.asr  (shared defaults)
    ///   2. registry.json → <model>.default_config  (model-specific defaults)
    ///   3. config.yaml → audio.<model_id>  (user overrides; legacy
    ///      per-model credentials also live here)
    ///   4. config.yaml → audio.credentials.<provider>  (capability-scope
    ///      credentials — the canonical location. Layered last so a migrated
    ///      credential beats a stale legacy copy left under audio.<model_id>.)
    ///
    /// This is the single config resolution path for ALL engine types
    /// (doubao, sherpa-onnx, VAD, punctuation).
    pub fn resolve_model_config(
        registry: &ModelRegistry,
        model_id: &str,
        user_audio: &BTreeMap<String, serde_norway::Value>,
    ) -> serde_json::Value {
        // Layer 1: shared defaults from registry
        let mut merged = registry
            .defaults
            .as_ref()
            .map(|d| d.asr.clone())
            .unwrap_or_else(|| serde_json::json!({}));

        // Layer 2: model-specific defaults from registry
        if let Some(entry) = registry.models.iter().find(|m| m.id == model_id) {
            if let Some(ref dc) = entry.default_config {
                if let Some(obj) = dc.as_object() {
                    if let Some(target) = merged.as_object_mut() {
                        for (k, v) in obj {
                            target.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
        }

        // Layer 3: user overrides from config.yaml audio.<model_id>
        if let Some(mut user_config) = user_audio
            .get(model_id)
            .and_then(profile_to_json)
            .and_then(|v| v.as_object().cloned())
        {
            if crate::asr::qwen::is_qwen_model(model_id) {
                crate::asr::qwen::normalize_settings(&mut user_config);
            }
            if let Some(target) = merged.as_object_mut() {
                for (k, v) in user_config {
                    target.insert(k, v);
                }
            }
        }

        // Layer 4: capability credentials from audio.credentials.<provider>
        let provider_id = registry
            .models
            .iter()
            .find(|m| m.id == model_id)
            .and_then(|m| m.provider.as_deref());
        if let Some(provider_id) = provider_id {
            if let Some(creds) = user_audio
                .get("credentials")
                .and_then(|c| c.get(provider_id))
                .and_then(profile_to_json)
                .and_then(|v| v.as_object().cloned())
            {
                if let Some(target) = merged.as_object_mut() {
                    for (k, v) in creds {
                        target.insert(k, v);
                    }
                }
            }
        }

        // A provider base URL is combined with the model's selected mode. Older
        // configurations without url_base keep their original full URL precedence.
        if model_id == DOUBAO_STREAMING_ID {
            let base = user_audio
                .get("credentials")
                .and_then(|c| c.get("bytedance"))
                .and_then(|c| c.get("url_base"))
                .and_then(|v| v.as_str())
                .filter(|v| !v.trim().is_empty());
            if let Some(base) = base {
                let model_url = user_audio
                    .get(model_id)
                    .and_then(|v| v.get("url"))
                    .and_then(|v| v.as_str())
                    .or_else(|| merged.get("url").and_then(|v| v.as_str()))
                    .unwrap_or("");
                let suffix = if model_url
                    .trim_end_matches('/')
                    .ends_with("/bigmodel_nostream")
                {
                    "bigmodel_nostream"
                } else {
                    "bigmodel_async"
                };
                if let Some(target) = merged.as_object_mut() {
                    target.insert(
                        "url".to_string(),
                        serde_json::json!(format!("{}/{}", base.trim_end_matches('/'), suffix)),
                    );
                }
            }
        }
        merged
    }

    pub fn doubao_streaming_config(&self, registry: &ModelRegistry) -> DoubaoStreamingConfig {
        let merged = Self::resolve_model_config(registry, DOUBAO_STREAMING_ID, &self.audio);
        serde_json::from_value(merged).unwrap_or_default()
    }

    pub fn model_config_json(&self, model_id: &str) -> Option<serde_json::Value> {
        self.audio.get(model_id).and_then(profile_to_json)
    }

    pub(super) fn model_bool(&self, model_id: &str, key: &str, fallback: bool) -> bool {
        self.model_config_json(model_id)
            .and_then(|config| config.get(key).and_then(|v| v.as_bool()))
            .unwrap_or(fallback)
    }

    pub(super) fn model_string(&self, model_id: &str, key: &str, fallback: String) -> String {
        self.model_config_json(model_id)
            .and_then(|config| {
                config
                    .get(key)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToString::to_string)
            })
            .unwrap_or(fallback)
    }
}

/// Key of the user-added ASR models inside `audio`.
pub(crate) const CUSTOM_ASR_MODELS_KEY: &str = "custom_models";

/// The user-added ASR models of a raw config. Unlike
/// `AppConfig::custom_asr_models`, an unreadable entry is an error here: a
/// write must not silently drop a model it could not read.
pub(crate) fn custom_asr_models_of(
    config: &serde_norway::Value,
) -> Result<Vec<CustomAsrModel>, crate::errors::AppError> {
    let unreadable = || {
        crate::errors::AppError::new(crate::errors::AppErrorCode::ConfigInvalid)
            .with_param("field", "audio.custom_models")
    };
    let Some(value) = config
        .get("audio")
        .and_then(|audio| audio.get(CUSTOM_ASR_MODELS_KEY))
    else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let Some(entries) = value.as_sequence() else {
        return Err(unreadable());
    };
    entries
        .iter()
        .map(|entry| serde_norway::from_value(entry.clone()).map_err(|_| unreadable()))
        .collect()
}

/// Store the user-added ASR models of a raw config. An empty list removes the
/// key, so a config without such models stays as it was.
pub(crate) fn write_custom_asr_models(
    config: &mut serde_norway::Value,
    models: &[CustomAsrModel],
) -> Result<(), crate::errors::AppError> {
    if !config.is_mapping()
        || config
            .get("audio")
            .is_some_and(|audio| !audio.is_null() && !audio.is_mapping())
    {
        return Err(crate::errors::AppError::new(
            crate::errors::AppErrorCode::ConfigInvalid,
        ));
    }
    if models.is_empty() {
        if let Some(audio) = config
            .get_mut("audio")
            .and_then(serde_norway::Value::as_mapping_mut)
        {
            audio.remove(CUSTOM_ASR_MODELS_KEY);
        }
        return Ok(());
    }
    let entries = models
        .iter()
        .map(serde_norway::to_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
            crate::errors::AppError::new(crate::errors::AppErrorCode::ConfigInvalid)
                .with_detail(error.to_string())
        })?;
    config["audio"][CUSTOM_ASR_MODELS_KEY] = serde_norway::Value::Sequence(entries);
    Ok(())
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    // ── audio_provider ───────────────────────────────────────────────────

    #[test]
    fn audio_provider_defaults_to_no_selection() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.audio_provider(), "");
    }

    #[test]
    fn audio_provider_reads_custom() {
        let mut cfg = AppConfig::default();
        cfg.audio.insert(
            "provider".to_string(),
            serde_norway::Value::String("sherpa-onnx-funasr-nano".to_string()),
        );
        assert_eq!(cfg.audio_provider(), "sherpa-onnx-funasr-nano");
    }
}

#[cfg(test)]
mod elevenlabs_tests {
    use super::*;
    use crate::asr::elevenlabs::ElevenLabsRealtimeConfig;
    use crate::config::ConfigManager;
    use crate::config::ELEVENLABS_REALTIME_ID;
    use crate::config::ELEVENLABS_SCRIBE_V3_LIVE_ID;
    use std::fs;

    #[test]
    fn elevenlabs_settings_survive_restart_and_reset_without_affecting_doubao() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(manager.load_config().unwrap()).unwrap())
            .unwrap();
        let mut config = manager.get_editable_config().unwrap();
        config["audio"][ELEVENLABS_REALTIME_ID] = serde_norway::from_str(
            "api_key: test-key\nlanguage: pl\nsecondary_languages: [en, zh]\nvad_threshold: 0.6\ntranscript_edit: Use digits.\n",
        )
        .unwrap();
        let doubao = config["audio"][DOUBAO_STREAMING_ID].clone();
        manager.save_config(&config).unwrap();
        let restarted = ConfigManager::new(data.path(), resources.path());
        let loaded = restarted.load_config().unwrap();
        let registry = crate::model::bundled_registry(resources.path());
        let resolved =
            AppConfig::resolve_model_config(&registry, ELEVENLABS_REALTIME_ID, &loaded.audio);
        let params: ElevenLabsRealtimeConfig = serde_json::from_value(resolved).unwrap();
        assert_eq!(params.language, "pl");
        assert_eq!(params.transcript_edit, "Use digits.");
        assert_eq!(params.secondary_languages, ["en", "zh"]);
        assert_eq!(params.vad_threshold, 0.6);
        assert_eq!(params.min_speech_duration_ms, 100);
        assert!(params.enable_ddc);
        assert!(!params.enable_keyterms);
        let mut reset = restarted.get_editable_config().unwrap();
        reset["audio"]
            .as_mapping_mut()
            .unwrap()
            .remove(serde_norway::Value::String(ELEVENLABS_REALTIME_ID.into()));
        restarted.save_config(&reset).unwrap();
        assert_eq!(reset["audio"][DOUBAO_STREAMING_ID], doubao);
        let loaded = restarted.load_config().unwrap();
        let params: ElevenLabsRealtimeConfig = serde_json::from_value(
            AppConfig::resolve_model_config(&registry, ELEVENLABS_REALTIME_ID, &loaded.audio),
        )
        .unwrap();
        assert_eq!(params.vad_threshold, 0.4);
        assert!(params.transcript_edit.is_empty());
    }

    #[test]
    fn invalid_elevenlabs_save_does_not_overwrite_existing_file() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(manager.load_config().unwrap()).unwrap())
            .unwrap();
        let mut config = manager.get_editable_config().unwrap();
        manager.save_config(&config).unwrap();
        let before = fs::read(manager.config_path()).unwrap();
        config["audio"][ELEVENLABS_REALTIME_ID] =
            serde_norway::from_str("vad_threshold: 2.0").unwrap();
        assert!(manager.save_config(&config).is_err());
        assert_eq!(fs::read(manager.config_path()).unwrap(), before);
    }

    #[test]
    fn v3_turn_prediction_save_resolves_model_from_registry_entry() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(manager.load_config().unwrap()).unwrap())
            .unwrap();
        let mut config = manager.get_editable_config().unwrap();
        // The UI patches one field at a time and never writes `model`; the
        // registry entry must supply it (scribe_v3_live) at validation time —
        // the struct default (v2) would reject the save.
        config["audio"][ELEVENLABS_SCRIBE_V3_LIVE_ID] =
            serde_norway::from_str("commit_strategy: turn_prediction").unwrap();
        manager.save_config(&config).unwrap();
        // The resolve path agrees: turn_prediction is valid on the v3 entry.
        let loaded = manager.load_config().unwrap();
        let registry = crate::model::bundled_registry(resources.path());
        let resolved =
            AppConfig::resolve_model_config(&registry, ELEVENLABS_SCRIBE_V3_LIVE_ID, &loaded.audio);
        let params: ElevenLabsRealtimeConfig = serde_json::from_value(resolved).unwrap();
        assert_eq!(params.model, "scribe_v3_live");
        assert_eq!(params.commit_strategy, "turn_prediction");
        assert!(params.validate().is_ok());
        // An explicit v2 model on the v3 entry is still rejected.
        let mut config = manager.get_editable_config().unwrap();
        config["audio"][ELEVENLABS_SCRIBE_V3_LIVE_ID] =
            serde_norway::from_str("commit_strategy: turn_prediction\nmodel: scribe_v2_realtime")
                .unwrap();
        assert!(manager.save_config(&config).is_err());
        // turn_prediction on the v2 entry (no model override) stays invalid.
        config["audio"][ELEVENLABS_SCRIBE_V3_LIVE_ID] =
            serde_norway::from_str("commit_strategy: vad").unwrap();
        config["audio"][ELEVENLABS_REALTIME_ID] =
            serde_norway::from_str("commit_strategy: turn_prediction").unwrap();
        assert!(manager.save_config(&config).is_err());
    }

    #[test]
    fn v3_entry_defaults_to_turn_prediction_without_user_overrides() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(manager.load_config().unwrap()).unwrap())
            .unwrap();
        let loaded = manager.load_config().unwrap();
        let registry = crate::model::bundled_registry(resources.path());
        // No user overrides: the v3 entry resolves to turn_prediction, the v2
        // entry keeps its vad default.
        for (id, strategy, model) in [
            (
                ELEVENLABS_SCRIBE_V3_LIVE_ID,
                "turn_prediction",
                "scribe_v3_live",
            ),
            (ELEVENLABS_REALTIME_ID, "vad", "scribe_v2_realtime"),
        ] {
            let resolved = AppConfig::resolve_model_config(&registry, id, &loaded.audio);
            let params: ElevenLabsRealtimeConfig = serde_json::from_value(resolved).unwrap();
            assert_eq!(params.commit_strategy, strategy);
            assert_eq!(params.model, model);
            assert!(params.validate().is_ok());
        }
    }

    #[tokio::test]
    async fn elevenlabs_dispatch_never_falls_back_to_doubao() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let mut config = manager.load_config().unwrap();
        config.audio.insert(
            "provider".into(),
            serde_norway::Value::String(ELEVENLABS_REALTIME_ID.into()),
        );
        let registry = crate::model::bundled_registry(resources.path());
        let error = crate::asr::create_engine_session(
            &config,
            &registry,
            data.path().into(),
            resources.path().into(),
            &[],
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.code, crate::errors::AppErrorCode::AsrConfigMissing);
        assert_eq!(
            error.params.get("field").map(String::as_str),
            Some("elevenlabs-realtime.api_key")
        );
    }
}

#[cfg(test)]
mod provider_layer_tests {
    use super::*;
    use crate::config::providers::{LlmConfig, ModelProvidersConfig};
    use crate::config::ConfigManager;
    use crate::config::ELEVENLABS_REALTIME_ID;

    /// ConfigManager over a temp dir with the embedded (v21) registry seeded.
    fn manager_with_registry() -> (tempfile::TempDir, tempfile::TempDir, ConfigManager) {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(manager.load_config().unwrap()).unwrap())
            .unwrap();
        (data, resources, manager)
    }

    #[test]
    fn clear_asr_selection_preserves_a_new_selection_and_persists_the_matching_clear() {
        let (data, resources, manager) = manager_with_registry();
        let mut raw = manager.get_editable_config().unwrap();
        raw["audio"]["provider"] = "openrouter-current".into();
        let saved_models: serde_norway::Value =
            serde_norway::from_str("[doubao-streaming]").unwrap();
        raw["audio"]["models"] = saved_models.clone();
        manager.save_config(&raw).unwrap();

        assert!(!manager
            .clear_asr_selection_if(|config| config.audio_provider() == "openrouter-previous")
            .unwrap());
        assert_eq!(
            manager.load_config().unwrap().audio_provider(),
            "openrouter-current"
        );

        assert!(manager
            .clear_asr_selection_if(|config| config.audio_provider() == "openrouter-current")
            .unwrap());
        assert_eq!(manager.load_config().unwrap().audio_provider(), "");
        let restarted = ConfigManager::new(data.path(), resources.path());
        let saved = restarted.get_editable_config().unwrap();
        assert_eq!(saved["audio"]["provider"].as_str(), Some(""));
        assert_eq!(saved["audio"]["models"], saved_models);
    }

    fn catalog_model(id: &str, slug: &str) -> CustomAsrModel {
        CustomAsrModel {
            id: id.to_string(),
            name: format!("Name of {id}"),
            model: slug.to_string(),
        }
    }

    #[test]
    fn adding_a_catalog_model_stores_its_definition_settings_and_selection() {
        let (data, resources, manager) = manager_with_registry();
        let mut config = manager.get_editable_config().unwrap();
        config["audio"]["provider"] = DOUBAO_STREAMING_ID.into();
        config["audio"]["credentials"] =
            serde_norway::from_str("openrouter: {api_key: test-key}").unwrap();
        manager.save_config(&config).unwrap();
        let model = catalog_model("openrouter-vendor-new", "vendor/new");

        manager
            .save_new_asr_model(
                &model,
                serde_norway::from_str("{language: en, temperature: 0.4}").unwrap(),
                false,
            )
            .unwrap();

        // The definition lives in config.yaml: a restart reads it back.
        let restarted = ConfigManager::new(data.path(), resources.path());
        let saved = restarted.load_config().unwrap();
        assert_eq!(saved.custom_asr_models(), vec![model.clone()]);
        assert_eq!(
            saved.audio_provider(),
            DOUBAO_STREAMING_ID,
            "adding alone does not switch the active model"
        );
        assert_eq!(
            saved.model_config_json(&model.id).unwrap(),
            serde_json::json!({"language": "en", "temperature": 0.4})
        );
        assert_eq!(
            restarted.get_editable_config().unwrap()["audio"]["credentials"],
            config["audio"]["credentials"]
        );

        // "Add and use" selects the new model in the same write.
        let chosen = catalog_model("openrouter-vendor-second", "vendor/second");
        restarted
            .save_new_asr_model(&chosen, serde_norway::Mapping::new(), true)
            .unwrap();
        let saved = restarted.load_config().unwrap();
        assert_eq!(saved.audio_provider(), chosen.id);
        assert_eq!(saved.custom_asr_models(), vec![model, chosen]);
    }

    #[test]
    fn adding_a_model_whose_id_is_taken_is_rejected() {
        let (_data, _resources, manager) = manager_with_registry();
        let model = catalog_model("openrouter-mine", "vendor/mine");
        manager
            .save_new_asr_model(&model, serde_norway::Mapping::new(), false)
            .unwrap();

        // Another user-added model, or a built-in one whose definition it
        // would shadow.
        for taken in [
            model.clone(),
            catalog_model(DOUBAO_STREAMING_ID, "vendor/doubao"),
        ] {
            let error = manager
                .save_new_asr_model(&taken, serde_norway::Mapping::new(), true)
                .unwrap_err();
            assert_eq!(error.code, crate::errors::AppErrorCode::ModelDuplicateId);
        }
        // Nothing was written: one model, and the selection never moved.
        let saved = manager.load_config().unwrap();
        assert_eq!(saved.custom_asr_models(), vec![model]);
        assert_eq!(saved.audio_provider(), "");
    }

    #[test]
    fn removing_a_catalog_model_keeps_its_settings_for_when_it_is_added_again() {
        let (_data, _resources, manager) = manager_with_registry();
        let model = catalog_model("openrouter-mine", "vendor/mine");
        manager
            .save_new_asr_model(
                &model,
                serde_norway::from_str("{language: ja}").unwrap(),
                true,
            )
            .unwrap();

        manager.remove_custom_asr_model(&model.id).unwrap();

        assert!(manager
            .load_config()
            .unwrap()
            .custom_asr_models()
            .is_empty());
        let raw = manager.get_editable_config().unwrap();
        // The list goes away with its last entry; the overrides stay.
        assert!(raw["audio"].get("custom_models").is_none());
        assert_eq!(
            raw["audio"][model.id.as_str()]["language"].as_str(),
            Some("ja")
        );
        // It was the active model, so nothing is left pointing at it.
        assert_eq!(raw["audio"]["provider"].as_str(), Some(""));
    }

    #[test]
    fn removing_a_catalog_model_leaves_the_selection_of_another_model_alone() {
        let (_data, _resources, manager) = manager_with_registry();
        let first = catalog_model("openrouter-first", "vendor/first");
        let second = catalog_model("openrouter-second", "vendor/second");
        manager
            .save_new_asr_model(&first, serde_norway::Mapping::new(), true)
            .unwrap();
        manager
            .save_new_asr_model(&second, serde_norway::Mapping::new(), true)
            .unwrap();

        manager.remove_custom_asr_model(&first.id).unwrap();

        let saved = manager.load_config().unwrap();
        assert_eq!(saved.custom_asr_models(), vec![second.clone()]);
        assert_eq!(saved.audio_provider(), second.id);
    }

    #[test]
    fn removing_a_built_in_or_unknown_model_is_refused() {
        let (_data, _resources, manager) = manager_with_registry();
        // Built-in models are hidden through the visibility list, not removed.
        let error = manager
            .remove_custom_asr_model(DOUBAO_STREAMING_ID)
            .unwrap_err();
        assert_eq!(error.code, crate::errors::AppErrorCode::ModelNotCustom);
        let error = manager
            .remove_custom_asr_model("does-not-exist")
            .unwrap_err();
        assert_eq!(error.code, crate::errors::AppErrorCode::ModelNotInRegistry);
    }

    #[test]
    fn an_unreadable_model_list_blocks_the_write_instead_of_dropping_models() {
        let (_data, _resources, manager) = manager_with_registry();
        let mut config = manager.get_editable_config().unwrap();
        // No slug: the entry cannot be rebuilt into a model.
        config["audio"]["custom_models"] =
            serde_norway::from_str("[{id: openrouter-unknown-slug, name: Unknown}]").unwrap();
        manager.save_config(&config).unwrap();

        let error = manager
            .remove_custom_asr_model("openrouter-unknown-slug")
            .unwrap_err();
        assert_eq!(error.code, crate::errors::AppErrorCode::ConfigInvalid);
        let error = manager
            .save_new_asr_model(
                &catalog_model("openrouter-mine", "vendor/mine"),
                serde_norway::Mapping::new(),
                true,
            )
            .unwrap_err();
        assert_eq!(error.code, crate::errors::AppErrorCode::ConfigInvalid);

        // The file is exactly as it was.
        let after = manager.get_editable_config().unwrap();
        assert_eq!(
            after["audio"]["custom_models"],
            config["audio"]["custom_models"]
        );
        assert_eq!(after["audio"]["provider"], config["audio"]["provider"]);
    }

    #[test]
    fn capability_credentials_override_legacy_model_location() {
        let (_data, resources, manager) = manager_with_registry();
        let mut config = manager.get_editable_config().unwrap();
        // Legacy shape: credentials stored under audio[doubao-streaming].
        config["audio"][DOUBAO_STREAMING_ID] = serde_norway::from_str(
            "app_id: legacy-app\naccess_token: legacy-token\nlanguage: ja\n",
        )
        .unwrap();
        // Canonical shape: capability credentials under audio.credentials.bytedance.
        config["audio"]["credentials"]["bytedance"] =
            serde_norway::from_str("api_key: new-key\n").unwrap();
        manager.save_config(&config).unwrap();

        let loaded = manager.load_config().unwrap();
        let registry = crate::model::bundled_registry(resources.path());
        let resolved =
            AppConfig::resolve_model_config(&registry, DOUBAO_STREAMING_ID, &loaded.audio);

        // Non-credential model params keep coming from the model section.
        assert_eq!(resolved["language"], serde_json::json!("ja"));
        // The canonical credential wins over the stale legacy copy.
        assert_eq!(resolved["api_key"], serde_json::json!("new-key"));
        // Legacy fields remain readable until the UI rewrites them (lazy migration).
        assert_eq!(resolved["app_id"], serde_json::json!("legacy-app"));
    }

    #[test]
    fn doubao_base_url_preserves_mode_and_legacy_full_urls() {
        let (_data, resources, manager) = manager_with_registry();
        let registry = crate::model::bundled_registry(resources.path());
        let mut config = manager.get_editable_config().unwrap();
        config["audio"][DOUBAO_STREAMING_ID] = serde_norway::from_str(
            "url: wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_nostream\n",
        )
        .unwrap();
        config["audio"]["credentials"]["bytedance"] =
            serde_norway::from_str("url_base: wss://example.test/custom\n").unwrap();
        manager.save_config(&config).unwrap();
        let loaded = manager.load_config().unwrap();
        let resolved =
            AppConfig::resolve_model_config(&registry, DOUBAO_STREAMING_ID, &loaded.audio);
        assert_eq!(
            resolved["url"],
            "wss://example.test/custom/bigmodel_nostream"
        );

        config["audio"]["credentials"]["bytedance"] =
            serde_norway::from_str("url: wss://legacy.test/custom/bigmodel_async\n").unwrap();
        manager.save_config(&config).unwrap();
        let loaded = manager.load_config().unwrap();
        let resolved =
            AppConfig::resolve_model_config(&registry, DOUBAO_STREAMING_ID, &loaded.audio);
        assert_eq!(resolved["url"], "wss://legacy.test/custom/bigmodel_async");
    }

    #[test]
    fn legacy_credentials_still_resolve_without_canonical_block() {
        let (_data, resources, manager) = manager_with_registry();
        let mut config = manager.get_editable_config().unwrap();
        config["audio"][ELEVENLABS_REALTIME_ID] =
            serde_norway::from_str("api_key: legacy-key\nvad_threshold: 0.55\n").unwrap();
        manager.save_config(&config).unwrap();

        let loaded = manager.load_config().unwrap();
        let registry = crate::model::bundled_registry(resources.path());
        let resolved =
            AppConfig::resolve_model_config(&registry, ELEVENLABS_REALTIME_ID, &loaded.audio);
        assert_eq!(resolved["api_key"], serde_json::json!("legacy-key"));
        assert_eq!(resolved["vad_threshold"], serde_json::json!(0.55));
    }

    #[test]
    fn elevenlabs_credentials_resolve_from_canonical_block() {
        let (_data, resources, manager) = manager_with_registry();
        let mut config = manager.get_editable_config().unwrap();
        config["audio"]["credentials"]["elevenlabs"] =
            serde_norway::from_str("api_key: canon-key\n").unwrap();
        manager.save_config(&config).unwrap();

        let loaded = manager.load_config().unwrap();
        let registry = crate::model::bundled_registry(resources.path());
        let resolved =
            AppConfig::resolve_model_config(&registry, ELEVENLABS_REALTIME_ID, &loaded.audio);
        assert_eq!(resolved["api_key"], serde_json::json!("canon-key"));
    }

    #[test]
    fn llm_config_parses_model_lists_and_default_model() {
        let yaml = r#"
provider: bytedance
default_model: doubao-seed-1-6-flash
bytedance:
  url: https://ark.example/api/v3
  api_key: sk-1
  models:
    - id: doubao-seed-1-6
      params:
        temperature: 0.4
    - id: my-model
      name: 我的模型
"#;
        let cfg: LlmConfig = serde_norway::from_str(yaml).unwrap();
        assert_eq!(cfg.default_model.as_deref(), Some("doubao-seed-1-6-flash"));
        let models = cfg.bytedance.unwrap().models.unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].params.as_ref().unwrap().temperature, Some(0.4));
        assert_eq!(models[1].name.as_deref(), Some("我的模型"));
        assert_eq!(models[1].model_id, None);
    }

    #[test]
    fn llm_config_defaults_provider_to_bytedance() {
        let cfg: LlmConfig = serde_norway::from_str("{}").unwrap();
        assert_eq!(cfg.provider, "bytedance");
        assert!(cfg.default_model.is_none());
    }

    #[test]
    fn model_providers_section_parses() {
        let mp: ModelProvidersConfig =
            serde_norway::from_str("added: [bytedance, local_asr, deepseek]").unwrap();
        assert_eq!(mp.added.as_ref().map(|v| v.len()), Some(3));
        let empty: ModelProvidersConfig = serde_norway::from_str("{}").unwrap();
        assert!(empty.added.is_none());
        assert!(empty.credentials.is_none());
    }
}

#[cfg(test)]
mod qwen_tests {
    use super::*;
    use crate::asr::qwen::{QwenConfig, DEFAULT_URL, MESSAGE_ID, STREAMING_ID};
    use crate::config::ConfigManager;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn qwen_llm_config_survives_restart_without_changing_asr_credentials() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let mut config = AppConfig::default();
        config.audio.insert(
            "credentials".into(),
            serde_norway::from_str(
                "qwen:\n  api_key: asr-key\n  url: wss://asr.example/inference\n",
            )
            .unwrap(),
        );
        let audio = config.audio.clone();
        config.llm = serde_json::from_value(serde_json::json!({
            "provider": "qwen", "default_model": "qwen3.8-flash",
            "qwen": {"api_key": "llm-key", "url": "https://workspace.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
                "models": [{"id": "qwen3.8-flash", "name": "Flash", "params": {"temperature": 0.2, "max_tokens": 512}}]}
        })).unwrap();
        manager
            .save_config(&serde_norway::to_value(&config).unwrap())
            .unwrap();
        let loaded = ConfigManager::new(data.path(), resources.path())
            .load_config()
            .unwrap();
        assert_eq!(
            serde_json::to_value(loaded.llm).unwrap(),
            serde_json::to_value(config.llm).unwrap()
        );
        assert_eq!(loaded.audio, audio);
    }

    #[test]
    fn qwen_credentials_and_parameters_survive_restart_and_model_reset() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(manager.load_config().unwrap()).unwrap())
            .unwrap();
        let mut config = manager.get_editable_config().unwrap();
        let original_provider = config["audio"]["provider"].clone();
        config["audio"]["credentials"] = serde_norway::from_str("qwen:\n  url: wss://workspace.ap-southeast-1.maas.aliyuncs.com/api-ws/v1/inference\n  api_key: test-key\n").unwrap();
        config["audio"][MESSAGE_ID] = serde_norway::from_str("intermediate_result_enabled: false\ndisfluency_removal_enabled: false\nspeech_noise_threshold: 0.2\n").unwrap();
        manager.save_config(&config).unwrap();
        let restarted = ConfigManager::new(data.path(), resources.path());
        let registry = crate::model::bundled_registry(resources.path());
        let loaded = restarted.load_config().unwrap();
        let params: QwenConfig = serde_json::from_value(AppConfig::resolve_model_config(
            &registry,
            MESSAGE_ID,
            &loaded.audio,
        ))
        .unwrap();
        assert!(!params.intermediate_result_enabled);
        assert!(!params.enable_ddc);
        assert_eq!(params.speech_noise_threshold, Some(0.2));
        assert_eq!(params.api_key, "test-key");
        assert_eq!(
            serde_norway::to_value(&loaded.audio["provider"]).unwrap(),
            original_provider
        );
        let mut reset = restarted.get_editable_config().unwrap();
        reset["audio"]
            .as_mapping_mut()
            .unwrap()
            .remove(serde_norway::Value::String(MESSAGE_ID.into()));
        restarted.save_config(&reset).unwrap();
        let loaded = restarted.load_config().unwrap();
        let params: QwenConfig = serde_json::from_value(AppConfig::resolve_model_config(
            &registry,
            MESSAGE_ID,
            &loaded.audio,
        ))
        .unwrap();
        assert!(params.intermediate_result_enabled);
        assert!(params.enable_ddc);
        assert_eq!(params.speech_noise_threshold, None);
        assert_eq!(params.api_key, "test-key");
        assert!(params.endpoint().contains("ap-southeast-1"));
        reset["audio"]["credentials"]["qwen"]["url"] = serde_norway::Value::String("  ".into());
        restarted.save_config(&reset).unwrap();
        let loaded = restarted.load_config().unwrap();
        let params: QwenConfig = serde_json::from_value(AppConfig::resolve_model_config(
            &registry,
            MESSAGE_ID,
            &loaded.audio,
        ))
        .unwrap();
        assert_eq!(params.endpoint(), DEFAULT_URL);
    }

    #[test]
    fn qwen_invalid_save_does_not_overwrite_configuration() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(manager.load_config().unwrap()).unwrap())
            .unwrap();
        let config = manager.get_editable_config().unwrap();
        manager.save_config(&config).unwrap();
        let before = fs::read(manager.config_path()).unwrap();
        for raw in [
            "heartbeat: 'false'",
            "speech_noise_threshold: 2",
            "max_sentence_silence: 199",
            "language_hints: [unknown]",
        ] {
            let mut invalid = config.clone();
            invalid["audio"][STREAMING_ID] = serde_norway::from_str(raw).unwrap();
            assert!(manager.save_config(&invalid).is_err(), "{raw}");
            assert_eq!(fs::read(manager.config_path()).unwrap(), before);
        }
    }

    #[test]
    fn unchanged_invalid_qwen_model_does_not_block_unrelated_saves() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let mut initial = serde_norway::to_value(AppConfig::default()).unwrap();
        initial["audio"][crate::asr::qwen::STREAMING_ID] =
            serde_norway::from_str("language_hints: [unknown]").unwrap();
        fs::write(
            data.path().join("config.yaml"),
            serde_norway::to_string(&initial).unwrap(),
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let mut config = manager.get_editable_config().unwrap();
        config["app"]["theme"] = serde_norway::Value::String("dark".into());
        manager.save_config(&config).unwrap();
        // Editing another Qwen model must not validate its unchanged sibling.
        config["audio"][crate::asr::qwen::MESSAGE_ID] =
            serde_norway::from_str("heartbeat: false").unwrap();
        manager.save_config(&config).unwrap();
        let before = fs::read(manager.config_path()).unwrap();
        config["audio"]["provider"] =
            serde_norway::Value::String(crate::asr::qwen::STREAMING_ID.into());
        let error = manager.save_config(&config).unwrap_err();
        assert_eq!(
            error.code,
            crate::errors::AppErrorCode::AsrConfigFieldInvalid
        );
        assert_eq!(
            error.params.get("field").map(String::as_str),
            Some("audio.qwen-asr-streaming.language_hints")
        );
        assert_eq!(fs::read(manager.config_path()).unwrap(), before);
        config["audio"][crate::asr::qwen::STREAMING_ID]["language_hints"] =
            serde_norway::from_str("[zh, en]").unwrap();
        manager.save_config(&config).unwrap();
    }

    #[tokio::test]
    async fn qwen_missing_key_never_falls_back_to_doubao() {
        let registry: crate::model::ModelRegistry =
            serde_json::from_str(include_str!("../../../registry.json")).unwrap();
        for id in [MESSAGE_ID, STREAMING_ID] {
            let mut config = AppConfig::default();
            config
                .audio
                .insert("provider".into(), serde_norway::Value::String(id.into()));
            let result = crate::asr::create_engine_session(
                &config,
                &registry,
                PathBuf::new(),
                PathBuf::new(),
                &[],
            )
            .await;
            match result {
                Err(error) => {
                    assert_eq!(error.code, crate::errors::AppErrorCode::AsrConfigMissing);
                    assert_eq!(
                        error.params.get("field").map(String::as_str),
                        Some("API Key")
                    );
                }
                Ok(_) => panic!("unexpected success"),
            }
        }
    }
}
