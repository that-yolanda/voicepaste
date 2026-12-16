//! Reading, writing and caching `config.yaml` and `prompts.json`: every write
//! goes through one lock, is validated first and replaces the file atomically.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use crate::model::CustomAsrModel;

use super::app::normalize_language;
use super::prompts::{load_default_prompts, normalize_prompt_item, PromptItem};
use super::providers::{
    auto_step_of, entry_for_step, llm_base_url, param, preserve_auto_reasoning, remove_param,
    set_param,
};
use super::resolve::{custom_asr_models_of, write_custom_asr_models};
use super::{AppConfig, ELEVENLABS_REALTIME_ID, ELEVENLABS_SCRIBE_V3_LIVE_ID};

use crate::asr::elevenlabs::{
    ElevenLabsRealtimeConfig, ELEVENLABS_MODEL_V2, ELEVENLABS_MODEL_V3_LIVE,
};
use crate::llm::AutoReasoningStep;

/// ConfigManager handles loading, saving, and managing the application configuration.
/// Configuration is cached in memory for fast access and synchronized with disk on write.
pub struct ConfigManager {
    config_path: PathBuf,
    prompts_path: PathBuf,
    /// Path to the bundled built-in `prompts.json` (read-only app resource).
    builtin_prompts_path: PathBuf,
    /// Bundled resources. The registry is read from here to tell built-in
    /// model ids from user-added ones.
    resource_dir: PathBuf,
    hotkey_updates: Mutex<()>,
    cached_config: RwLock<AppConfig>,
    cached_prompts: RwLock<Vec<PromptItem>>,
}

impl ConfigManager {
    pub fn new(data_dir: &Path, resource_dir: &Path) -> Self {
        let config_path = data_dir.join("config.yaml");
        let prompts_path = data_dir.join("prompts.json");
        let builtin_prompts_path = resource_dir.join("prompts.json");

        let config_example_path = if resource_dir.join("config.yaml.example").exists() {
            Some(resource_dir.join("config.yaml.example"))
        } else {
            None
        };

        let prompts_example_path = if builtin_prompts_path.exists() {
            Some(builtin_prompts_path.clone())
        } else {
            None
        };

        // Ensure config file exists
        if !config_path.exists() {
            if let Some(ref example) = config_example_path {
                let _ = fs::copy(example, &config_path);
            }
        }

        // First run: seed only built-in templates marked `default_add` (e.g.
        // "通用整理", which carries the default polish hotkey). Other built-ins
        // stay in the "常用润色提示词" picker for on-demand add. The flag is
        // stripped from seeded copies — it is a built-in-library classifier, not
        // a user-data property. Existing users (file present) keep their data
        // verbatim. Startup never merges defaults back in, so deletions persist.
        if !prompts_path.exists() {
            let seeded: Vec<PromptItem> = load_default_prompts(&prompts_example_path)
                .into_iter()
                .filter(|p| p.default_add)
                .map(|mut p| {
                    p.default_add = false;
                    p
                })
                .collect();
            let json = serde_json::to_string_pretty(&seeded).unwrap_or_else(|_| "[]".to_string());
            let _ = fs::write(&prompts_path, json);
        }

        // Load config into memory cache
        // Separate the global wake key from the old raw-input binding once.
        // Legacy hold keys cannot also remain the global toggle wake key.
        if let Ok(text) = fs::read_to_string(&config_path) {
            if let Ok(mut value) = serde_norway::from_str::<serde_norway::Value>(&text) {
                if let Ok(typed) = serde_norway::from_value::<AppConfig>(value.clone()) {
                    if typed.app.voice_hotkey.is_none() {
                        let key = if typed.app.hotkey_mode == "hold" {
                            "".to_string()
                        } else {
                            typed.app.hotkey.as_str().unwrap_or("").to_string()
                        };
                        if !value["app"].is_mapping() {
                            value["app"] = serde_norway::Value::Mapping(Default::default());
                        }
                        value["app"]["voice_hotkey"] = serde_norway::Value::String(key);
                        if let Ok(yaml) = serde_norway::to_string(&value) {
                            let _ = fs::write(&config_path, yaml);
                        }
                    }
                }
            }
        }
        let config = Self::read_config_from_disk(&config_path);

        // Load prompts into memory cache (read-only, no default merge).
        let (prompts, prompts_dirty) = Self::read_prompts_from_disk(&prompts_path);
        // One-shot migration: if any stored hotkey was in the legacy array
        // form, rewrite the file so on-disk data is uniformly the string form.
        // Idempotent — next startup reads strings, dirty is false.
        if prompts_dirty {
            if let Ok(json) = serde_json::to_string_pretty(&prompts) {
                let _ = fs::write(&prompts_path, json);
            }
        }

        Self {
            config_path,
            prompts_path,
            builtin_prompts_path,
            resource_dir: resource_dir.to_path_buf(),
            hotkey_updates: Mutex::new(()),
            cached_config: RwLock::new(config),
            cached_prompts: RwLock::new(prompts),
        }
    }

    /// Read config from disk and parse into AppConfig.
    fn read_config_from_disk(config_path: &Path) -> AppConfig {
        let content = match fs::read_to_string(config_path) {
            Ok(c) => c,
            Err(_) => return AppConfig::default(),
        };
        serde_norway::from_str(&content).unwrap_or_default()
    }

    /// Read prompts from disk into typed items. Read-only — never merges
    /// built-in defaults back in, so user deletions persist across restarts.
    /// Returns the items plus a `dirty` flag that is true when any stored
    /// hotkey was in the legacy array form and got normalized to a string — the
    /// caller persists the result so the on-disk format becomes uniform.
    fn read_prompts_from_disk(prompts_path: &Path) -> (Vec<PromptItem>, bool) {
        let content = match fs::read_to_string(prompts_path) {
            Ok(c) => c,
            Err(_) => return (Vec::new(), false),
        };
        let parsed: Vec<serde_norway::Value> = serde_json::from_str(&content).unwrap_or_default();
        let mut dirty = false;
        let items: Vec<PromptItem> = parsed
            .iter()
            .enumerate()
            .map(|(i, v)| {
                if v.get("hotkey").is_some_and(|h| h.is_sequence()) {
                    dirty = true;
                }
                normalize_prompt_item(v, i)
            })
            .collect();
        (items, dirty)
    }

    /// Load config from memory cache (no disk I/O).
    pub fn load_config(&self) -> Result<AppConfig, String> {
        Ok(self.cached_config.read().unwrap().clone())
    }

    /// Save config as a parsed YAML value, update memory cache and disk.
    pub fn save_config(&self, config: &serde_norway::Value) -> Result<(), crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut config = config.clone();
        if let Ok(on_disk) = self.get_editable_config() {
            preserve_auto_reasoning(&mut config, &on_disk);
        }
        let mut candidate: AppConfig = serde_norway::from_value(config.clone())
            .map_err(|e| AppError::new(AppErrorCode::ConfigInvalid).with_detail(e.to_string()))?;
        // Canonicalize app.language (auto | zh-CN | en) so hand-edited YAML
        // variants round-trip to a value the settings UI can display.
        candidate.app.language = normalize_language(&candidate.app.language);
        config["app"]["language"] = serde_norway::Value::String(candidate.app.language.clone());
        let prompts = self.load_prompts();
        crate::hotkey::validate_change(
            &candidate.app,
            &prompts,
            &self
                .load_config()
                .map_err(|_| AppError::new(AppErrorCode::ConfigInvalid))?
                .app,
            &prompts,
        )?;
        for (id, registry_model) in [
            (ELEVENLABS_REALTIME_ID, ELEVENLABS_MODEL_V2),
            (ELEVENLABS_SCRIBE_V3_LIVE_ID, ELEVENLABS_MODEL_V3_LIVE),
        ] {
            let Some(raw) = config.get("audio").and_then(|a| a.get(id)) else {
                continue;
            };
            let mut params: ElevenLabsRealtimeConfig = serde_norway::from_value(raw.clone())
                .map_err(|_| AppError::new(AppErrorCode::AsrConfigInvalid))?;
            // config.yaml stores user overrides only; the registry entry
            // supplies the model id at resolve time. A missing `model` must
            // not fall back to the struct default (always v2) — otherwise
            // saving turn_prediction on the v3 entry would be rejected.
            if raw.get("model").is_none() {
                params.model = registry_model.into();
            }
            params
                .validate()
                .map_err(|e| AppError::new(AppErrorCode::AsrConfigInvalid).with_detail(e))?;
        }
        let previous = self
            .load_config()
            .map_err(|_| AppError::new(AppErrorCode::ConfigInvalid))?;
        let qwen_credentials = |audio: &BTreeMap<String, serde_norway::Value>| {
            audio
                .get("credentials")
                .and_then(|c| c.get("qwen"))
                .cloned()
        };
        for id in [crate::asr::qwen::MESSAGE_ID, crate::asr::qwen::STREAMING_ID] {
            let selected = candidate.audio.get("provider").and_then(|v| v.as_str()) == Some(id);
            let changed = candidate.audio.get(id) != previous.audio.get(id)
                || qwen_credentials(&candidate.audio) != qwen_credentials(&previous.audio)
                || (selected && candidate.audio.get("provider") != previous.audio.get("provider"));
            if !changed || (!selected && !candidate.audio.contains_key(id)) {
                continue;
            }
            let field_error = || {
                AppError::new(AppErrorCode::AsrConfigFieldInvalid)
                    .with_param("field", format!("audio.{id}"))
            };
            let mut merged = serde_json::Map::new();
            for raw in [
                candidate.audio.get(id),
                candidate
                    .audio
                    .get("credentials")
                    .and_then(|c| c.get("qwen")),
            ]
            .into_iter()
            .flatten()
            {
                let value = serde_json::to_value(raw).map_err(|_| field_error())?;
                let fields = value.as_object().ok_or_else(field_error)?;
                let mut fields = fields.clone();
                crate::asr::qwen::normalize_settings(&mut fields);
                merged.extend(fields);
            }
            let params: crate::asr::qwen::QwenConfig =
                serde_json::from_value(serde_json::Value::Object(merged))
                    .map_err(|_| field_error())?;
            params.validate().map_err(|error| {
                let field = error.params.get("field").cloned().unwrap_or_default();
                error.with_param("field", format!("audio.{id}.{field}"))
            })?;
        }
        self.write_config(&config)
    }

    pub(crate) fn clear_asr_selection_if(
        &self,
        matches_selection: impl FnOnce(&AppConfig) -> bool,
    ) -> Result<bool, crate::errors::AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut raw = self.get_editable_config()?;
        let current: AppConfig = serde_norway::from_value(raw.clone()).map_err(|error| {
            crate::errors::AppError::new(crate::errors::AppErrorCode::ConfigInvalid)
                .with_detail(error.to_string())
        })?;
        if current.audio_provider().trim().is_empty() || !matches_selection(&current) {
            return Ok(false);
        }
        raw["audio"]["provider"] = serde_norway::Value::String(String::new());
        self.write_config(&raw)?;
        Ok(true)
    }

    /// Add a model the user picked from the online catalog, together with its
    /// initial settings and, when asked, its selection. One write, so a
    /// failure cannot leave a half-added model behind.
    pub(crate) fn save_new_asr_model(
        &self,
        model: &CustomAsrModel,
        settings: serde_norway::Mapping,
        use_model: bool,
    ) -> Result<(), crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut raw = self.get_editable_config()?;
        let mut custom_models = custom_asr_models_of(&raw)?;
        let id = model.id.as_str();
        // An id owned by a built-in or another user-added model would shadow it.
        let taken = custom_models.iter().any(|existing| existing.id == id)
            || crate::model::bundled_registry(&self.resource_dir)
                .models
                .iter()
                .any(|entry| entry.id == id);
        if taken {
            return Err(AppError::new(AppErrorCode::ModelDuplicateId).with_param("model", id));
        }
        let selection = raw["audio"]["provider"].as_str();
        let next_selection = if use_model {
            Some(id)
        } else if selection == Some(id) {
            // A stale selection must not reactivate when its model is added again.
            Some("")
        } else {
            None
        };
        custom_models.push(model.clone());
        write_custom_asr_models(&mut raw, &custom_models)?;
        if !settings.is_empty() {
            raw["audio"][id] = serde_norway::Value::Mapping(settings);
        }
        if let Some(selected) = next_selection {
            raw["audio"]["provider"] = selected.into();
        }
        self.write_config(&raw)
    }

    /// Remove a model the user added from the online catalog, and its
    /// selection when it was the active model. Its settings under `audio.<id>`
    /// are kept, so adding it again brings them back.
    pub(crate) fn remove_custom_asr_model(
        &self,
        model_id: &str,
    ) -> Result<(), crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut raw = self.get_editable_config()?;
        let mut custom_models = custom_asr_models_of(&raw)?;
        let Some(index) = custom_models.iter().position(|model| model.id == model_id) else {
            // Built-in models are hidden through the visibility list, never removed.
            let built_in = crate::model::bundled_registry(&self.resource_dir)
                .models
                .iter()
                .any(|entry| entry.id == model_id);
            let code = if built_in {
                AppErrorCode::ModelNotCustom
            } else {
                AppErrorCode::ModelNotInRegistry
            };
            return Err(AppError::new(code).with_param("model", model_id));
        };
        custom_models.remove(index);
        write_custom_asr_models(&mut raw, &custom_models)?;
        // Its selection goes with it, in the same write: two writes could
        // leave the app pointed at a model that no longer exists.
        if raw["audio"]["provider"].as_str() == Some(model_id) {
            raw["audio"]["provider"] = "".into();
        }
        self.write_config(&raw)
    }

    /// Record the step the automatic reasoning chain succeeded on, so the next
    /// polish starts there instead of repeating a rejected request.
    ///
    /// `model_id` and `base_url` say what the request was sent for: the
    /// entry's own request string as stored, and the endpoint as
    /// `llm_base_url` spells it.
    ///
    /// Returns `false` without writing when there is nothing to record: the
    /// entry is gone or now asks for another model or endpoint, the user has
    /// picked a manual tier since, or the stored step no longer equals
    /// `expected` (the value seen when the request began). The comparison
    /// happens under the config lock, so an in-flight request cannot restore a
    /// result the user has just cleared.
    pub(crate) fn remember_auto_reasoning(
        &self,
        provider: &str,
        entry_id: &str,
        model_id: Option<&str>,
        base_url: &str,
        expected: Option<AutoReasoningStep>,
        step: AutoReasoningStep,
    ) -> Result<bool, crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut raw = self.get_editable_config()?;
        // A step found at another endpoint says nothing about the model the
        // entry asks for now.
        if llm_base_url(&raw, provider) != base_url {
            return Ok(false);
        }
        let Some(entry) = entry_for_step(&mut raw, provider, entry_id, model_id) else {
            return Ok(false);
        };
        if param(entry, "auto_reasoning_effort").and_then(auto_step_of) != expected {
            return Ok(false);
        }
        let value = serde_norway::to_value(step)
            .map_err(|e| AppError::new(AppErrorCode::ConfigInvalid).with_detail(e.to_string()))?;
        set_param(entry, "auto_reasoning_effort", value);
        self.write_changed_step(raw)
    }

    /// Record what a detection of the settings page settled on for a saved
    /// model: the step, or nothing (`None`) once the model accepts "off". A
    /// detection is not told which step to expect, so it replaces the stored
    /// one. Skipped like `remember_auto_reasoning` when the entry is gone,
    /// now asks for another model (`model_id` as stored), or has a manual tier.
    pub(crate) fn record_detected_step(
        &self,
        provider: &str,
        entry_id: &str,
        model_id: Option<&str>,
        step: Option<AutoReasoningStep>,
    ) -> Result<bool, crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut raw = self.get_editable_config()?;
        let Some(entry) = entry_for_step(&mut raw, provider, entry_id, model_id) else {
            return Ok(false);
        };
        if param(entry, "auto_reasoning_effort").and_then(auto_step_of) == step {
            return Ok(false);
        }
        match step {
            Some(step) => {
                let value = serde_norway::to_value(step).map_err(|e| {
                    AppError::new(AppErrorCode::ConfigInvalid).with_detail(e.to_string())
                })?;
                set_param(entry, "auto_reasoning_effort", value);
            }
            None => remove_param(entry, "auto_reasoning_effort"),
        }
        self.write_changed_step(raw)
    }

    /// With `hotkey_updates` held: write a config whose only change is a
    /// reasoning step. This path runs unattended, so never let a value the
    /// typed config cannot read reach the file: `read_config_from_disk` would
    /// fall back to defaults for every field.
    fn write_changed_step(
        &self,
        raw: serde_norway::Value,
    ) -> Result<bool, crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        serde_norway::from_value::<AppConfig>(raw.clone())
            .map_err(|e| AppError::new(AppErrorCode::ConfigInvalid).with_detail(e.to_string()))?;
        self.write_config(&raw)?;
        Ok(true)
    }

    fn write_config(&self, config: &serde_norway::Value) -> Result<(), crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let yaml = serde_norway::to_string(config)
            .map_err(|e| AppError::new(AppErrorCode::ConfigIoWrite).with_detail(e.to_string()))?;
        // Replace the file atomically: write a sibling and rename it over
        // config.yaml, so a crash mid-write cannot leave a truncated config.
        let staging = self.config_path.with_extension("yaml.tmp");
        fs::write(&staging, yaml)
            .map_err(|e| AppError::new(AppErrorCode::ConfigIoWrite).with_detail(e.to_string()))?;
        if let Err(error) = fs::rename(&staging, &self.config_path) {
            let _ = fs::remove_file(&staging);
            return Err(AppError::new(AppErrorCode::ConfigIoWrite).with_detail(error.to_string()));
        }
        // Re-read from disk to populate cache, avoiding JSON→YAML value round-trip
        // deserialization issues that can cause silent fallback to defaults.
        *self.cached_config.write().unwrap() = Self::read_config_from_disk(&self.config_path);
        Ok(())
    }

    pub fn remember_polish_prompt(&self, id: &str) -> Result<(), crate::errors::AppError> {
        // Read and write under the same lock: a save landing between the two
        // would be overwritten by this change of a single field.
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut config = self.get_editable_config()?;
        config["app"]["last_polish_prompt_id"] = serde_norway::Value::String(id.into());
        self.write_config(&config)
    }

    /// Get config as editable YAML value (reads from disk for settings UI).
    pub fn get_editable_config(&self) -> Result<serde_norway::Value, crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let content = fs::read_to_string(&self.config_path)
            .map_err(|e| AppError::new(AppErrorCode::ConfigIoRead).with_detail(e.to_string()))?;
        serde_norway::from_str(&content)
            .map_err(|e| AppError::new(AppErrorCode::ConfigInvalid).with_detail(e.to_string()))
    }

    pub fn config_path(&self) -> &PathBuf {
        &self.config_path
    }

    // -- Prompts --

    /// Load prompts from memory cache (no disk I/O).
    pub fn load_prompts(&self) -> Vec<PromptItem> {
        self.cached_prompts.read().unwrap().clone()
    }

    /// Save prompts, update memory cache and disk.
    pub fn save_prompts(&self, prompts: &[PromptItem]) -> Result<(), crate::errors::AppError> {
        use crate::errors::{AppError, AppErrorCode};
        let _guard = self.hotkey_updates.lock().unwrap();
        let config = self
            .load_config()
            .map_err(|_| AppError::new(AppErrorCode::ConfigInvalid))?;
        crate::hotkey::validate_change(&config.app, prompts, &config.app, &self.load_prompts())?;
        let json = serde_json::to_string_pretty(prompts)
            .map_err(|e| AppError::new(AppErrorCode::ConfigIoWrite).with_detail(e.to_string()))?;
        fs::write(&self.prompts_path, json)
            .map_err(|e| AppError::new(AppErrorCode::ConfigIoWrite).with_detail(e.to_string()))?;
        *self.cached_prompts.write().unwrap() = prompts.to_vec();
        Ok(())
    }

    /// Load built-in prompt templates from the bundled app resource
    /// (`prompts.json` in the resource dir). Read-only: never touches user
    /// data. Used by the "常用润色提示词" picker so app updates refresh the
    /// built-in library without affecting existing users.
    pub fn load_builtin_prompts(&self) -> Vec<PromptItem> {
        load_default_prompts(&Some(self.builtin_prompts_path.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_HOTKEY;

    #[test]
    fn recent_polish_template_survives_restart_without_resetting_settings() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let before = manager.load_config().unwrap();
        let yaml = serde_norway::to_value(&before).unwrap();
        manager.save_config(&yaml).unwrap();
        manager.remember_polish_prompt("recent-template").unwrap();
        let restarted = ConfigManager::new(data.path(), resources.path());
        let after = restarted.load_config().unwrap();
        assert_eq!(
            after.app.last_polish_prompt_id.as_deref(),
            Some("recent-template")
        );
        assert_eq!(after.app.hotkey, before.app.hotkey);
        assert_eq!(after.app.keep_clipboard, before.app.keep_clipboard);
    }

    // ── ConfigManager: first-run seeding & no-merge ─────────────────────

    #[test]
    fn bundled_defaults_seed_platform_hotkeys_and_preserve_existing_settings() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        std::fs::write(
            resources.path().join("config.yaml.example"),
            include_str!("../../../config.yaml.example"),
        )
        .unwrap();
        std::fs::write(
            resources.path().join("prompts.json"),
            include_str!("../../../prompts.json"),
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let config = manager.load_config().unwrap();
        assert_eq!(config.model_providers.added, Some(vec![]));
        assert_eq!(config.audio_provider(), "");
        assert_eq!(
            config
                .audio
                .get("models")
                .unwrap()
                .as_sequence()
                .unwrap()
                .len(),
            0
        );
        assert_eq!(config.llm.provider, "");
        assert_eq!(config.app.hotkey.as_str(), Some(DEFAULT_HOTKEY));
        assert_eq!(config.app.voice_hotkey.as_deref(), Some(DEFAULT_HOTKEY));
        let prompts = manager.load_prompts();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].id, "prompt-general");
        assert_eq!(prompts[0].hotkey, "ShiftLeft");
        assert_eq!(prompts[0].hotkey_mode, "toggle");

        std::fs::write(
            data.path().join("config.yaml"),
            "app:\n  hotkey: F13\n  voice_hotkey: F13\n",
        )
        .unwrap();
        std::fs::write(
            data.path().join("prompts.json"),
            r#"[{"id":"prompt-general","title":"通用整理","hotkey":"ControlLeft+ShiftLeft","hotkey_mode":"toggle","prompt":"custom"}]"#,
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let config = manager.load_config().unwrap();
        assert_eq!(config.app.hotkey.as_str(), Some("F13"));
        assert_eq!(config.app.voice_hotkey.as_deref(), Some("F13"));
        assert_eq!(manager.load_prompts()[0].hotkey, "ControlLeft+ShiftLeft");
        assert_eq!(manager.load_prompts()[0].prompt, "custom");
    }

    #[test]
    fn legacy_onboarding_flag_does_not_affect_loading_or_saving_settings() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        std::fs::write(
            data.path().join("config.yaml"),
            "app:\n  onboarding_pending: true\n  hotkey: F13\n  voice_hotkey: F14\naudio:\n  provider: legacy-model\n",
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        assert_eq!(
            manager.load_config().unwrap().audio_provider(),
            "legacy-model"
        );
        let mut raw = manager.get_editable_config().unwrap();
        raw["app"]["theme"] = serde_norway::Value::String("dark".into());
        manager.save_config(&raw).unwrap();

        let manager = ConfigManager::new(data.path(), resources.path());
        let config = manager.load_config().unwrap();
        assert_eq!(config.app.hotkey.as_str(), Some("F13"));
        assert_eq!(config.app.voice_hotkey.as_deref(), Some("F14"));
        assert_eq!(config.app.theme, "dark");
        assert_eq!(config.audio_provider(), "legacy-model");
    }

    fn write_builtin_prompts(resource_dir: &std::path::Path, items: &[PromptItem]) {
        let json = serde_json::to_string_pretty(items).unwrap();
        std::fs::write(resource_dir.join("prompts.json"), json).unwrap();
    }

    fn builtin_prompt(id: &str, default_add: bool) -> PromptItem {
        PromptItem {
            id: id.to_string(),
            title: id.to_string(),
            hotkey: String::new(),
            hotkey_mode: "toggle".to_string(),
            prompt: format!("prompt-{id}"),
            default_add,
        }
    }

    #[test]
    fn new_seeds_only_default_add_prompts_for_new_user() {
        let data_dir = tempfile::tempdir().unwrap();
        let resource_dir = tempfile::tempdir().unwrap();
        write_builtin_prompts(
            resource_dir.path(),
            &[builtin_prompt("basic", true), builtin_prompt("adv", false)],
        );

        let mgr = ConfigManager::new(data_dir.path(), resource_dir.path());
        let loaded = mgr.load_prompts();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "basic");
        // Seeded copy must not carry the built-in classifier.
        assert!(!loaded[0].default_add);
    }

    #[test]
    fn load_builtin_returns_all_with_flags() {
        let data_dir = tempfile::tempdir().unwrap();
        let resource_dir = tempfile::tempdir().unwrap();
        write_builtin_prompts(
            resource_dir.path(),
            &[builtin_prompt("basic", true), builtin_prompt("adv", false)],
        );

        let mgr = ConfigManager::new(data_dir.path(), resource_dir.path());
        let builtin = mgr.load_builtin_prompts();
        assert_eq!(builtin.len(), 2);
        assert!(builtin.iter().any(|p| p.id == "basic" && p.default_add));
        assert!(builtin.iter().any(|p| p.id == "adv" && !p.default_add));
        // load_builtin never seeds into user data — only the basic one is there.
        assert_eq!(mgr.load_prompts().len(), 1);
    }

    #[test]
    fn read_prompts_does_not_merge_back_deleted_builtins() {
        let data_dir = tempfile::tempdir().unwrap();
        let resource_dir = tempfile::tempdir().unwrap();
        write_builtin_prompts(resource_dir.path(), &[builtin_prompt("basic", true)]);

        // First run seeds the basic prompt.
        let mgr = ConfigManager::new(data_dir.path(), resource_dir.path());
        assert_eq!(mgr.load_prompts().len(), 1);

        // User deletes it (writes an empty list to disk).
        std::fs::write(data_dir.path().join("prompts.json"), "[]").unwrap();

        // Re-construct (simulate restart): the deleted prompt must NOT reappear.
        let mgr2 = ConfigManager::new(data_dir.path(), resource_dir.path());
        assert!(mgr2.load_prompts().is_empty());
    }

    #[test]
    fn new_migrates_legacy_array_hotkey_on_startup() {
        let data_dir = tempfile::tempdir().unwrap();
        let resource_dir = tempfile::tempdir().unwrap();
        // User data with a legacy array-form hotkey.
        std::fs::write(
            data_dir.path().join("prompts.json"),
            r#"[{"id":"p1","title":"T","hotkey":["ControlLeft+ShiftLeft"],"hotkey_mode":"toggle","prompt":"x"}]"#,
        )
        .unwrap();

        let mgr = ConfigManager::new(data_dir.path(), resource_dir.path());
        // Cache is normalized to the string form.
        assert_eq!(mgr.load_prompts()[0].hotkey, "ControlLeft+ShiftLeft");

        // On-disk file has been rewritten to the string form (no array left).
        let on_disk = std::fs::read_to_string(data_dir.path().join("prompts.json")).unwrap();
        assert!(on_disk.contains("ControlLeft+ShiftLeft"));
        assert!(!on_disk.contains(r#""hotkey": ["#));

        // Idempotent: a second construction keeps the string form intact.
        let _mgr2 = ConfigManager::new(data_dir.path(), resource_dir.path());
        let on_disk2 = std::fs::read_to_string(data_dir.path().join("prompts.json")).unwrap();
        assert!(on_disk2.contains("ControlLeft+ShiftLeft"));
        assert!(!on_disk2.contains(r#""hotkey": ["#));
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::*;
    use std::fs;
    #[test]
    fn legacy_raw_hotkey_is_split_once_without_changing_global_key() {
        for mode in ["toggle", "hold"] {
            let data = tempfile::tempdir().unwrap();
            let resources = tempfile::tempdir().unwrap();
            let path = data.path().join("config.yaml");
            fs::write(
                &path,
                format!("app:\n  hotkey: ControlRight\n  hotkey_mode: {mode}\n"),
            )
            .unwrap();
            let manager = ConfigManager::new(data.path(), resources.path());
            let config = manager.load_config().unwrap();
            assert_eq!(config.app.hotkey.as_str(), Some("ControlRight"));
            assert_eq!(config.app.hotkey_mode, mode);
            assert_eq!(
                config.app.voice_hotkey.as_deref(),
                Some(if mode == "hold" { "" } else { "ControlRight" })
            );
            let first = fs::read_to_string(&path).unwrap();
            let _ = ConfigManager::new(data.path(), resources.path());
            assert_eq!(fs::read_to_string(path).unwrap(), first);
        }
    }
    #[test]
    fn explicit_empty_raw_stop_is_preserved_across_restart() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            data.path().join("config.yaml"),
            "app:\n  hotkey: F13\n  voice_hotkey: ''\n",
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        assert_eq!(
            manager.load_config().unwrap().app.voice_hotkey.as_deref(),
            Some("")
        );
    }
    #[test]
    fn conflicting_config_is_rejected_without_writing_or_updating_cache() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let initial = AppConfig::default();
        manager
            .save_config(&serde_norway::to_value(&initial).unwrap())
            .unwrap();
        let before = fs::read_to_string(manager.config_path()).unwrap();
        let mut changed = initial.clone();
        changed.app.hotkey_mode = "hold".into();
        assert!(manager
            .save_config(&serde_norway::to_value(changed).unwrap())
            .is_err());
        assert_eq!(fs::read_to_string(manager.config_path()).unwrap(), before);
        assert_eq!(manager.load_config().unwrap().app.hotkey_mode, "toggle");
    }
    #[test]
    fn concurrent_config_and_prompt_saves_cannot_introduce_a_conflict() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        manager
            .save_config(&serde_norway::to_value(AppConfig::default()).unwrap())
            .unwrap();
        let mut changed = AppConfig::default();
        changed.app.hotkey = "F2".into();
        changed.app.voice_hotkey = Some("F2".into());
        let value = serde_norway::to_value(changed).unwrap();
        let prompt: PromptItem = serde_json::from_value(
            serde_json::json!({"id":"p","title":"P","hotkey":"F2","hotkey_mode":"hold"}),
        )
        .unwrap();
        let barrier = std::sync::Barrier::new(2);
        let (a, b) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                barrier.wait();
                manager.save_config(&value)
            });
            let second = scope.spawn(|| {
                barrier.wait();
                manager.save_prompts(&[prompt])
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(a.is_ok(), b.is_ok());
        assert!(crate::hotkey::compile_bindings(
            &manager.load_config().unwrap().app,
            &manager.load_prompts()
        )
        .1
        .is_empty());
    }
}
