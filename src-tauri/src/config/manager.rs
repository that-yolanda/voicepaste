//! Reading, writing and caching `config.yaml` and `prompts.json`. Every write
//! takes the same lock, is validated first and replaces the file atomically,
//! whether it is a whole-config save from the settings page or a single value
//! the backend records on its own.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

use serde_json::Value as Json;
use serde_norway::Value;

use crate::errors::{AppError, AppErrorCode};
use crate::llm::AutoReasoningStep;
use crate::model::{
    bundled_registry, CapabilityKind, CredentialScope, ModelCategory, ModelRegistry, ProviderEntry,
};

use super::app::normalize_language;
use super::prompts::{load_default_prompts, normalize_prompt_item, PromptItem};
use super::resolve::{capability_name, resolve};
use super::{AppConfig, ModelEntry, ModelRef, CONFIG_VERSION};

/// A token for each model entry that lasts as long as that entry exists in the
/// running app. Removing an entry drops its token; adding one, even with the
/// same id and settings, gives it a new token, so a result started for the old
/// entry cannot land on the new one. Tokens are per process and never written.
#[derive(Default)]
struct ModelRevisions {
    next: u64,
    tokens: BTreeMap<(String, String, String), u64>,
    selected_asr: Option<ModelRef>,
    selection_token: u64,
}

impl ModelRevisions {
    fn key(capability: CapabilityKind, provider: &str, entry_id: &str) -> (String, String, String) {
        (
            capability_name(capability).to_string(),
            provider.to_string(),
            entry_id.to_string(),
        )
    }

    fn sync(&mut self, config: &AppConfig) {
        let mut present = BTreeSet::new();
        for (provider_id, provider) in &config.providers {
            for capability in [CapabilityKind::Asr, CapabilityKind::Llm] {
                let Some(block) = provider.capability(capability) else {
                    continue;
                };
                for entry in block.models() {
                    present.insert(Self::key(capability, provider_id, &entry.id));
                }
            }
        }
        self.tokens.retain(|key, _| present.contains(key));
        for key in present {
            if !self.tokens.contains_key(&key) {
                let token = self.allocate();
                self.tokens.insert(key, token);
            }
        }
        let selected = config.selection(CapabilityKind::Asr).cloned();
        if selected != self.selected_asr {
            self.selected_asr = selected;
            self.selection_token = self.allocate();
        }
    }

    fn selection_token(&self) -> u64 {
        self.selection_token
    }

    fn allocate(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn get(&self, capability: CapabilityKind, provider: &str, entry_id: &str) -> Option<u64> {
        self.tokens
            .get(&Self::key(capability, provider, entry_id))
            .copied()
    }

    fn ensure(&mut self, capability: CapabilityKind, provider: &str, entry_id: &str) -> u64 {
        if let Some(token) = self.get(capability, provider, entry_id) {
            return token;
        }
        let token = self.allocate();
        self.tokens
            .insert(Self::key(capability, provider, entry_id), token);
        token
    }
}

/// The OpenRouter address, key and optional selected model captured together
/// under the config lock when an online catalog was requested. The listing
/// comes back later and only speaks for this exact snapshot.
pub(crate) struct OpenRouterListingSnapshot {
    url: String,
    api_key: String,
    selection: Option<ModelRef>,
    request_model: Option<String>,
    model_revision: Option<u64>,
    selection_revision: Option<u64>,
}

impl OpenRouterListingSnapshot {
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn api_key(&self) -> &str {
        &self.api_key
    }

    pub(crate) fn request_model(&self) -> Option<&str> {
        self.request_model.as_deref()
    }
}

/// What one reasoning request was actually sent for. Every field is part of
/// the request's identity; a result without its revision or endpoint is never
/// written back.
#[derive(Debug, Clone)]
pub(crate) struct ReasoningRequest {
    pub provider: String,
    pub entry_id: String,
    pub request_model: Option<String>,
    pub base_url: String,
    pub expected: Option<AutoReasoningStep>,
    pub revision: u64,
    /// True when the step came from a model catalog lookup rather than a live
    /// probe. Such a result is bound to the opaque credential revision of the
    /// lookup.
    pub from_catalog: bool,
    pub credential_revision: Option<u64>,
}

/// The config a polish starts from, with the selected LLM entry's lifecycle
/// token read under the same lock as the config snapshot.
pub(crate) struct PolishSnapshot {
    pub config: AppConfig,
    pub llm_revision: Option<u64>,
}

/// The result of a whole-config save checked against the revision the page
/// built it from. A conflict returns the current file so the caller can retry.
pub(crate) enum SaveConfigOutcome {
    Saved(u64),
    Conflict { config: Value, revision: u64 },
}

pub(crate) struct SettingsSnapshot {
    pub raw: Value,
    pub config_revision: u64,
    pub credential_revisions: serde_json::Value,
}

/// Opaque per-provider credential revisions. They change only when the
/// effective address or API key of a capability changes, so a listing result
/// can be tied to the source it was fetched from without exposing the key.
#[derive(Default)]
struct CredentialRevisions {
    next: u64,
    entries: BTreeMap<(String, String), (String, String, u64)>,
}

impl CredentialRevisions {
    fn key(capability: CapabilityKind, provider: &str) -> (String, String) {
        (
            capability_name(capability).to_string(),
            provider.to_string(),
        )
    }

    fn sync(&mut self, config: &AppConfig, catalog: &ModelRegistry) {
        let mut present = BTreeSet::new();
        for provider in config.providers.keys() {
            for capability in [CapabilityKind::Asr, CapabilityKind::Llm] {
                let Ok(credentials) =
                    super::resolve::credentials(config, catalog, provider, capability)
                else {
                    continue;
                };
                let key = Self::key(capability, provider);
                present.insert(key.clone());
                let url = credentials.url();
                let api_key = credentials.api_key().to_string();
                let changed = self
                    .entries
                    .get(&key)
                    .is_none_or(|(stored_url, stored_key, _)| {
                        *stored_url != url || *stored_key != api_key
                    });
                if changed {
                    self.next += 1;
                    self.entries.insert(key, (url, api_key, self.next));
                }
            }
        }
        self.entries.retain(|key, _| present.contains(key));
    }

    fn token(&self, capability: CapabilityKind, provider: &str) -> Option<u64> {
        self.entries
            .get(&Self::key(capability, provider))
            .map(|(_, _, token)| *token)
    }

    fn as_json(&self) -> serde_json::Value {
        let mut tokens = serde_json::Map::new();
        for ((capability, provider), (_, _, token)) in &self.entries {
            tokens.insert(format!("{capability}:{provider}"), (*token).into());
        }
        serde_json::Value::Object(tokens)
    }
}

/// The source of an LLM model-list request, captured under the config lock
/// with the config snapshot the request will use.
pub(crate) struct LlmListingSnapshot {
    config: AppConfig,
    url: String,
    config_revision: u64,
    credential_revision: Option<u64>,
}

impl LlmListingSnapshot {
    pub(crate) fn config(&self) -> &AppConfig {
        &self.config
    }

    #[cfg(test)]
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    #[cfg(test)]
    pub(crate) fn config_revision(&self) -> u64 {
        self.config_revision
    }

    #[cfg(test)]
    pub(crate) fn credential_revision(&self) -> Option<u64> {
        self.credential_revision
    }

    /// The source metadata sent to the settings page. The API key is never
    /// part of it; only the opaque credential revision identifies it.
    pub(crate) fn source_json(&self) -> serde_json::Value {
        serde_json::json!({
            "url": self.url,
            "configRevision": self.config_revision,
            "credentialRevision": self.credential_revision,
        })
    }
}

/// Handles loading, saving and managing the application configuration.
/// Configuration is cached in memory for fast access and synchronized with disk on write.
pub struct ConfigManager {
    config_path: PathBuf,
    prompts_path: PathBuf,
    /// Path to the bundled built-in `prompts.json` (read-only app resource).
    builtin_prompts_path: PathBuf,
    /// Bundled resources. The catalog is read from here to tell which
    /// credentials a provider takes and what its models default to.
    resource_dir: PathBuf,
    /// Held by every writer, so a save and a value recorded in the background
    /// cannot overwrite each other.
    hotkey_updates: Mutex<()>,
    cached_config: RwLock<AppConfig>,
    cached_prompts: RwLock<Vec<PromptItem>>,
    /// In-memory lifecycle tokens of model entries, for results that arrive late.
    model_revisions: Mutex<ModelRevisions>,
    /// Incremented after every successful config write, so a whole-config save
    /// can detect that a background write landed after the page loaded.
    config_revision: AtomicU64,
    /// Opaque network-source tokens derived from effective credentials.
    credential_revisions: Mutex<CredentialRevisions>,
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
        let registry = bundled_registry(resource_dir);

        let prompts_example_path = if builtin_prompts_path.exists() {
            Some(builtin_prompts_path.clone())
        } else {
            None
        };

        // Ensure config file exists. While staged model files wait for a real
        // config to decide their recovery, a missing one is not replaced by the
        // template: a synthesized file could not tell a committed deletion from
        // an interrupted one, and would erase the staged files on a later scan.
        if !config_path.exists() && !crate::model::staged_deletion_waits(data_dir, &registry) {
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

        // Separate the global wake key from the old raw-input binding once.
        // Legacy hold keys cannot also remain the global toggle wake key. A file
        // of another format is left to `migration` and never rewritten here.
        if let Ok(text) = fs::read_to_string(&config_path) {
            if let Ok(mut value) = serde_norway::from_str::<Value>(&text) {
                if let Ok(typed) = serde_norway::from_value::<AppConfig>(value.clone()) {
                    if typed.config_version == CONFIG_VERSION && typed.app.voice_hotkey.is_none() {
                        let key = if typed.app.hotkey_mode == "hold" {
                            "".to_string()
                        } else {
                            typed.app.hotkey.as_str().unwrap_or("").to_string()
                        };
                        if !value["app"].is_mapping() {
                            value["app"] = Value::Mapping(Default::default());
                        }
                        value["app"]["voice_hotkey"] = Value::String(key);
                        if let Ok(yaml) = serde_norway::to_string(&value) {
                            let _ = fs::write(&config_path, yaml);
                        }
                    }
                }
            }
        }
        let config = Self::read_config_from_disk(&config_path);
        let mut revisions = ModelRevisions::default();
        revisions.sync(&config);
        let recovery_config = Self::read_disk_config_strict(&config_path);
        let mut credential_revisions = CredentialRevisions::default();
        credential_revisions.sync(&config, &registry);
        for issue in crate::model::reconcile_staged_deletions(
            data_dir,
            recovery_config.as_ref().map_err(|error| error.as_str()),
            &registry,
        ) {
            crate::log_rec!(
                warn,
                "Staged deletion for model {} needs attention: {}",
                issue.model_id,
                issue.error.code
            );
        }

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
            model_revisions: Mutex::new(revisions),
            config_revision: AtomicU64::new(0),
            credential_revisions: Mutex::new(credential_revisions),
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

    /// Read a current-format config from disk, failing on absent, unreadable,
    /// malformed or structurally invalid files instead of using a fallback.
    fn read_disk_config_strict(config_path: &Path) -> Result<AppConfig, String> {
        Self::parse_disk_config(
            &fs::read_to_string(config_path).map_err(|error| format!("read config: {error}"))?,
        )
    }

    /// Parse a config that must be a complete current-format document.
    fn parse_disk_config(content: &str) -> Result<AppConfig, String> {
        let value: Value =
            serde_norway::from_str(content).map_err(|error| format!("parse config: {error}"))?;
        if !value.is_mapping() {
            return Err("config must be a mapping".to_string());
        }
        if value.get("config_version").and_then(Value::as_u64) != Some(u64::from(CONFIG_VERSION)) {
            return Err("config_version is not the current format".to_string());
        }
        let config: AppConfig = serde_norway::from_value(value)
            .map_err(|error| format!("parse config structure: {error}"))?;
        if config.config_version != CONFIG_VERSION {
            return Err("config_version is not the current format".to_string());
        }
        Ok(config)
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
        let parsed: Vec<Value> = serde_json::from_str(&content).unwrap_or_default();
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

    /// Save the whole config as the settings page built it. A config that
    /// cannot be read, or that stores something where the registry does not
    /// put it, is refused and the file is left as it was.
    #[cfg(test)]
    pub fn save_config(&self, config: &Value) -> Result<(), AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        self.save_config_locked(config)
    }

    /// Save a whole config only if no backend write happened since the page
    /// read `expected_revision`. On a mismatch the current file is returned
    /// for the page to rebuild its edit on top of it.
    pub(crate) fn save_config_if_revision(
        &self,
        config: &Value,
        expected_revision: Option<u64>,
    ) -> Result<SaveConfigOutcome, AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        if let Some(expected) = expected_revision {
            let current = self.config_revision();
            if current != expected {
                let latest = self.get_editable_config()?;
                return Ok(SaveConfigOutcome::Conflict {
                    config: latest,
                    revision: current,
                });
            }
        }
        self.save_config_locked(config)?;
        Ok(SaveConfigOutcome::Saved(self.config_revision()))
    }

    /// The current editable file together with the write revision it belongs
    /// to, read under the same config lock.
    pub(crate) fn settings_snapshot(&self) -> Result<SettingsSnapshot, AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let raw = self.get_editable_config()?;
        let config_revision = self.config_revision();
        let credential_revisions = match serde_norway::from_value::<AppConfig>(raw.clone()) {
            Ok(config) => self.credential_revisions_for(&config),
            Err(_) => self.credential_revisions.lock().unwrap().as_json(),
        };
        Ok(SettingsSnapshot {
            raw,
            config_revision,
            credential_revisions,
        })
    }

    pub fn config_revision(&self) -> u64 {
        self.config_revision.load(Ordering::SeqCst)
    }

    fn credential_revisions_for(&self, config: &AppConfig) -> serde_json::Value {
        let catalog = bundled_registry(&self.resource_dir);
        let mut revisions = self.credential_revisions.lock().unwrap();
        revisions.sync(config, &catalog);
        revisions.as_json()
    }

    /// The current opaque credential revisions for every provider capability.
    pub fn credential_revisions(&self) -> serde_json::Value {
        let config = self.load_config().unwrap_or_default();
        self.credential_revisions_for(&config)
    }

    /// Snapshot the config, URL and write/credential revisions for one LLM
    /// model-list request under the config lock.
    pub(crate) fn llm_listing_snapshot(
        &self,
        provider: &str,
    ) -> Result<LlmListingSnapshot, AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let raw = self.get_editable_config()?;
        let config: AppConfig =
            serde_norway::from_value(raw).map_err(|error| invalid(&error.to_string()))?;
        let catalog = bundled_registry(&self.resource_dir);
        let credential_revision = {
            let mut revisions = self.credential_revisions.lock().unwrap();
            revisions.sync(&config, &catalog);
            revisions.token(CapabilityKind::Llm, provider)
        };
        let url = super::resolve::credentials(&config, &catalog, provider, CapabilityKind::Llm)
            .map(|credentials| credentials.url())
            .unwrap_or_default();
        Ok(LlmListingSnapshot {
            config,
            url,
            config_revision: self.config_revision(),
            credential_revision,
        })
    }

    /// `save_config` with the config lock already held.
    fn save_config_locked(&self, config: &Value) -> Result<(), AppError> {
        if !config.is_mapping() {
            return Err(invalid("config must be a mapping"));
        }
        check_format_version(config)?;
        let catalog = bundled_registry(&self.resource_dir);
        let mut raw = config.clone();
        let on_disk = self.get_editable_config().ok();
        if let Some(on_disk) = &on_disk {
            preserve_auto_reasoning(&mut raw, on_disk, &catalog);
        }
        let mut candidate: AppConfig =
            serde_norway::from_value(raw.clone()).map_err(|error| invalid(&error.to_string()))?;
        // Canonicalize app.language (auto | zh-CN | en) so hand-edited YAML
        // variants round-trip to a value the settings UI can display.
        candidate.app.language = normalize_language(&candidate.app.language);
        raw["app"]["language"] = Value::String(candidate.app.language.clone());
        // A selection that names a model the page removed is no selection.
        clear_dangling_selections(&mut raw, &mut candidate);
        let prompts = self.load_prompts();
        crate::hotkey::validate_change(
            &candidate.app,
            &prompts,
            &self
                .load_config()
                .map_err(|_| invalid("the saved configuration cannot be read"))?
                .app,
            &prompts,
        )?;
        // The same resolution the runtime uses, so what is accepted is what runs.
        let saved = json(&raw);
        let on_disk = on_disk.as_ref().map(json);
        let catalog = crate::model::load_registry(&candidate, &self.resource_dir);
        validate_providers(&candidate, &catalog, &saved, on_disk.as_ref())?;
        self.write_config(&raw)
    }

    /// The lifecycle token of an entry as it is in the running app.
    #[cfg(test)]
    pub(crate) fn model_revision(
        &self,
        capability: CapabilityKind,
        provider: &str,
        entry_id: &str,
    ) -> Option<u64> {
        self.model_revisions
            .lock()
            .unwrap()
            .get(capability, provider, entry_id)
    }

    /// The config and the selected LLM entry's lifecycle token together, so a
    /// polish request is bound to the exact entry its config snapshot names.
    pub(crate) fn polish_snapshot(&self) -> Result<PolishSnapshot, AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let config = self
            .load_config()
            .map_err(|_| AppError::new(AppErrorCode::ConfigInvalid))?;
        let llm_revision = config.selection(CapabilityKind::Llm).and_then(|selection| {
            self.model_revisions.lock().unwrap().get(
                CapabilityKind::Llm,
                &selection.provider,
                &selection.model_id,
            )
        });
        Ok(PolishSnapshot {
            config,
            llm_revision,
        })
    }

    /// Every entry's lifecycle token, keyed `capability:provider:entry`, for
    /// the settings page to send back with a detection result.
    pub fn model_revisions(&self) -> serde_json::Value {
        let revisions = self.model_revisions.lock().unwrap();
        let mut tokens = serde_json::Map::new();
        for ((capability, provider, entry), token) in &revisions.tokens {
            tokens.insert(
                format!("{capability}:{provider}:{entry}"),
                serde_json::Value::from(*token),
            );
        }
        serde_json::Value::Object(tokens)
    }

    /// The selected ASR model of `provider` and the values an online catalog
    /// listing must still match when it returns to clear that selection. The
    /// request address, key and selection all come from the same config read.
    pub(crate) fn openrouter_listing_snapshot(
        &self,
        provider: &str,
    ) -> Result<OpenRouterListingSnapshot, AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let raw = self.get_editable_config()?;
        let config: AppConfig =
            serde_norway::from_value(raw).map_err(|error| invalid(&error.to_string()))?;
        let catalog = crate::model::load_registry(&config, &self.resource_dir);
        let credentials =
            super::resolve::credentials(&config, &catalog, provider, CapabilityKind::Asr)?;
        let url = credentials.url();
        let api_key = credentials.api_key().to_string();
        let selection = config
            .selection(CapabilityKind::Asr)
            .filter(|selected| selected.provider == provider)
            .cloned();
        let (selection, request_model, model_revision, selection_revision) = match selection {
            Some(selected) => match resolve(&config, &catalog, CapabilityKind::Asr, &selected) {
                Ok(model) => {
                    let request_model = model.request_model().to_string();
                    let mut revisions = self.model_revisions.lock().unwrap();
                    let model_revision =
                        revisions.ensure(CapabilityKind::Asr, provider, &selected.model_id);
                    let selection_revision = revisions.selection_token();
                    (
                        Some(selected),
                        Some(request_model),
                        Some(model_revision),
                        Some(selection_revision),
                    )
                }
                Err(_) => (None, None, None, None),
            },
            None => (None, None, None, None),
        };
        Ok(OpenRouterListingSnapshot {
            url,
            api_key,
            selection,
            request_model,
            model_revision,
            selection_revision,
        })
    }

    /// Clear the selection a catalog listing was requested for when it is
    /// still the same selection, asking for the same model at the same
    /// normalized address and key, on the same lifecycle token, and the
    /// listing says that model is gone. Returns whether it was cleared.
    pub(crate) fn clear_openrouter_selection_if_unchanged(
        &self,
        snapshot: &OpenRouterListingSnapshot,
        excluded: bool,
    ) -> Result<bool, AppError> {
        if !excluded {
            return Ok(false);
        }
        let (
            Some(expected_selection),
            Some(expected_request),
            Some(expected_model_rev),
            Some(expected_selection_rev),
        ) = (
            snapshot.selection.as_ref(),
            snapshot.request_model.as_deref(),
            snapshot.model_revision,
            snapshot.selection_revision,
        )
        else {
            return Ok(false);
        };
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut raw = self.get_editable_config()?;
        let current: AppConfig =
            serde_norway::from_value(raw.clone()).map_err(|error| invalid(&error.to_string()))?;
        if current.selection(CapabilityKind::Asr) != Some(expected_selection) {
            return Ok(false);
        }
        let catalog = crate::model::load_registry(&current, &self.resource_dir);
        let Ok(model) = resolve(&current, &catalog, CapabilityKind::Asr, expected_selection) else {
            return Ok(false);
        };
        if model.request_model() != expected_request {
            return Ok(false);
        }
        let credentials = super::resolve::credentials(
            &current,
            &catalog,
            &expected_selection.provider,
            CapabilityKind::Asr,
        )?;
        if credentials.url() != snapshot.url || credentials.api_key() != snapshot.api_key {
            return Ok(false);
        }
        let revision = self.model_revisions.lock().unwrap().get(
            CapabilityKind::Asr,
            &expected_selection.provider,
            &expected_selection.model_id,
        );
        if revision != Some(expected_model_rev) {
            return Ok(false);
        }
        let selection_revision = self.model_revisions.lock().unwrap().selection_token();
        if selection_revision != expected_selection_rev {
            return Ok(false);
        }
        raw["active"]["asr"] = Value::Null;
        self.write_config(&raw)?;
        Ok(true)
    }

    /// Empty the selection of `capability` when `matches` holds for the config
    /// on disk. Nothing is selected in its place.
    #[cfg(test)]
    pub(crate) fn clear_selection_if(
        &self,
        capability: CapabilityKind,
        matches_selection: impl FnOnce(&AppConfig) -> bool,
    ) -> Result<bool, AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut raw = self.get_editable_config()?;
        let current: AppConfig =
            serde_norway::from_value(raw.clone()).map_err(|error| invalid(&error.to_string()))?;
        if current.selection(capability).is_none() || !matches_selection(&current) {
            return Ok(false);
        }
        raw["active"][capability_name(capability)] = Value::Null;
        self.write_config(&raw)?;
        Ok(true)
    }

    /// Retry reconciliation of hidden staged deletions on the first model scan.
    pub(crate) fn reconcile_staged_deletions(&self) -> Vec<crate::model::ModelRecoveryIssue> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let Some(data_dir) = self.config_path.parent() else {
            return Vec::new();
        };
        let config = Self::read_disk_config_strict(&self.config_path);
        let registry = bundled_registry(&self.resource_dir);
        crate::model::reconcile_staged_deletions(
            data_dir,
            config.as_ref().map_err(|error| error.as_str()),
            &registry,
        )
    }

    /// Delete a downloaded offline ASR model together with its config entry
    /// and any selection of it. The files are moved aside inside the models
    /// directory first; a failed config save moves them back, and only a
    /// committed save drops them. Shared base models (VAD, punctuation) are
    /// never accepted here. An interrupted attempt that left only the staging
    /// directory is completed on retry.
    pub(crate) fn delete_local_asr_model(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Result<(), AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let catalog = bundled_registry(&self.resource_dir);
        let model = catalog
            .model_for(provider_id, ModelCategory::Asr, model_id)
            .filter(|model| model.model_type == "offline" && model.is_downloadable())
            .ok_or_else(|| {
                AppError::new(AppErrorCode::ModelNotInRegistry).with_param("model", model_id)
            })?;
        if model.id != model_id
            || model_id.is_empty()
            || model_id.contains(['/', '\\'])
            || model_id == "."
            || model_id == ".."
        {
            return Err(
                AppError::new(AppErrorCode::ModelNotInRegistry).with_param("model", model_id)
            );
        }
        let mut raw = self.get_editable_config()?;
        let current: AppConfig =
            serde_norway::from_value(raw.clone()).map_err(|error| invalid(&error.to_string()))?;
        let data_dir = self
            .config_path
            .parent()
            .ok_or_else(|| invalid("the config has no data directory"))?;
        let live = crate::model::model_path(data_dir, model_id);
        let leftover = crate::model::StagedModelDeletion::staging_path(data_dir, model_id);
        let has_entry = current
            .provider(provider_id)
            .and_then(|provider| provider.asr.as_ref())
            .is_some_and(|asr| asr.model(model_id).is_some());
        if !has_entry {
            // A save committed, then the app stopped before dropping the files:
            // finish the cleanup the next attempt was asked for.
            if leftover.exists() && !live.exists() {
                fs::remove_dir_all(&leftover).map_err(|error| {
                    AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(error.to_string())
                })?;
                return Ok(());
            }
            return Err(
                AppError::new(AppErrorCode::ModelNotInRegistry).with_param("model", model_id)
            );
        }
        let staged = crate::model::StagedModelDeletion::stage(data_dir, model_id)?;
        if let Some(asr) = raw
            .get_mut("providers")
            .and_then(|providers| providers.get_mut(provider_id))
            .and_then(|provider| provider.get_mut("asr"))
            .and_then(|asr| asr.get_mut("models"))
            .and_then(Value::as_sequence_mut)
        {
            asr.retain(|entry| entry.get("id").and_then(Value::as_str) != Some(model_id));
        }
        let selection = current.selection(CapabilityKind::Asr);
        if selection == Some(&ModelRef::new(provider_id, model_id)) {
            if !raw.get("active").is_some_and(Value::is_mapping) {
                raw["active"] = Value::Mapping(Default::default());
            }
            raw["active"][capability_name(CapabilityKind::Asr)] = Value::Null;
        }
        if let Err(error) = self.save_config_locked(&raw) {
            let _ = staged.restore();
            return Err(error);
        }
        if let Err(error) = staged.finish() {
            crate::log_rec!(
                warn,
                "Deleted model {} from the config but could not remove its staged files: {}",
                model_id,
                error
            );
        }
        Ok(())
    }

    /// Record what one actual request settled on for a saved polishing model:
    /// the step (`Some`), or nothing once the model accepts "off" (`None`).
    ///
    /// The request's identity is required: its lifecycle revision, endpoint,
    /// stored request model and the stored step seen when the request began.
    /// Nothing is written when any of them no longer matches, the entry is
    /// gone, a manual tier is set, or the value is already stored.
    pub(crate) fn record_reasoning_step(
        &self,
        request: &ReasoningRequest,
        step: Option<AutoReasoningStep>,
    ) -> Result<bool, AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let current_revision = self.model_revisions.lock().unwrap().get(
            CapabilityKind::Llm,
            &request.provider,
            &request.entry_id,
        );
        if current_revision != Some(request.revision) || request.base_url.trim().is_empty() {
            return Ok(false);
        }
        let catalog = bundled_registry(&self.resource_dir);
        let mut raw = self.get_editable_config()?;
        let parsed = parse(&raw);
        if llm_base_url(&parsed, &catalog, &request.provider).as_deref()
            != Some(request.base_url.as_str())
        {
            return Ok(false);
        }
        // A catalog result is valid only for the credential source that produced
        // it. Sync against the file just read under this same lock so an
        // external or concurrent key change cannot breathe new identity into an
        // old lookup; a catalog result without its source is skipped too.
        if request.from_catalog || request.credential_revision.is_some() {
            let Some(expected_revision) = request.credential_revision else {
                return Ok(false);
            };
            let Some(config) = parsed.as_ref() else {
                return Ok(false);
            };
            let mut revisions = self.credential_revisions.lock().unwrap();
            revisions.sync(config, &catalog);
            if revisions.token(CapabilityKind::Llm, &request.provider) != Some(expected_revision) {
                return Ok(false);
            }
        }
        let Some(entry) = llm_entry_mut(&mut raw, &request.provider, &request.entry_id) else {
            return Ok(false);
        };
        if entry.get("request_model").and_then(Value::as_str) != request.request_model.as_deref()
            || param(entry, "reasoning_effort").is_some()
        {
            return Ok(false);
        }
        if param(entry, "auto_reasoning_effort").and_then(auto_step_of) != request.expected {
            return Ok(false);
        }
        if request.expected == step {
            return Ok(false);
        }
        match step {
            Some(step) => {
                let value =
                    serde_norway::to_value(step).map_err(|error| invalid(&error.to_string()))?;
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
    fn write_changed_step(&self, raw: Value) -> Result<bool, AppError> {
        serde_norway::from_value::<AppConfig>(raw.clone())
            .map_err(|error| invalid(&error.to_string()))?;
        self.write_config(&raw)?;
        Ok(true)
    }

    /// Staged model files wait for a real config to decide their recovery.
    /// While they do, a config that is missing or cannot be read as a whole
    /// is not replaced: what replaced it could not tell a committed deletion
    /// from an interrupted one, and a later scan would erase the staged files.
    /// Decided from the file as just read, before anything reaches the disk,
    /// so a refused write leaves the original and the staged files as they are.
    fn check_config_may_be_replaced(&self, on_disk: Option<&str>) -> Result<(), AppError> {
        // The strict parse recovery trusts, on the content just read: a
        // usable config ends here without looking any further.
        let unusable = match on_disk {
            None => Some(AppErrorCode::ConfigIoRead),
            Some(content) if Self::parse_disk_config(content).is_ok() => None,
            Some(_) => Some(AppErrorCode::ConfigInvalid),
        };
        let Some(code) = unusable else {
            return Ok(());
        };
        let Some(data_dir) = self.config_path.parent() else {
            return Ok(());
        };
        if !crate::model::staged_deletion_waits(data_dir, &bundled_registry(&self.resource_dir)) {
            return Ok(());
        }
        Err(AppError::new(code)
            .with_detail("staged model files wait for a readable current config"))
    }

    fn write_config(&self, config: &Value) -> Result<(), AppError> {
        check_format_version(config)?;
        let on_disk = check_on_disk_format(&self.config_path)?;
        self.check_config_may_be_replaced(on_disk.as_deref())?;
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
        self.config_revision.fetch_add(1, Ordering::SeqCst);
        if let Ok(parsed) = serde_norway::from_value::<AppConfig>(config.clone()) {
            self.model_revisions.lock().unwrap().sync(&parsed);
            let catalog = bundled_registry(&self.resource_dir);
            self.credential_revisions
                .lock()
                .unwrap()
                .sync(&parsed, &catalog);
        }
        Ok(())
    }

    pub fn remember_polish_prompt(&self, id: &str) -> Result<(), AppError> {
        // Read and write under the same lock: a save landing between the two
        // would be overwritten by this change of a single field.
        let _guard = self.hotkey_updates.lock().unwrap();
        let mut config = self.get_editable_config()?;
        config["app"]["last_polish_prompt_id"] = Value::String(id.into());
        self.write_config(&config)
    }

    /// Get config as editable YAML value (reads from disk for settings UI).
    pub fn get_editable_config(&self) -> Result<Value, AppError> {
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
    pub fn save_prompts(&self, prompts: &[PromptItem]) -> Result<(), AppError> {
        let _guard = self.hotkey_updates.lock().unwrap();
        let config = self
            .load_config()
            .map_err(|_| invalid("the saved configuration cannot be read"))?;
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

/// A config as JSON, which compares regardless of key order.
fn json(config: &Value) -> Json {
    serde_json::to_value(config).unwrap_or(Json::Null)
}

/// The file format this build can read and write is the one it saves. A
/// config of another version would be refused by the next launch's guard, so
/// it is refused here instead of being written over the user's file.
fn check_format_version(config: &Value) -> Result<(), AppError> {
    if config.get("config_version").and_then(Value::as_u64) == Some(u64::from(CONFIG_VERSION)) {
        Ok(())
    } else {
        Err(invalid("config_version must be the current format"))
    }
}

/// Refuse to write over a file the next launch could not read: an older
/// format put there while the app was running must be left as it is. Returns
/// what was read, `None` for no file, so a later check need not read it again.
fn check_on_disk_format(path: &Path) -> Result<Option<String>, AppError> {
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(path).map_err(|error| invalid(&error.to_string()))?;
    let config: Value =
        serde_norway::from_str(&content).map_err(|error| invalid(&error.to_string()))?;
    check_format_version(&config)?;
    Ok(Some(content))
}

fn invalid(detail: &str) -> AppError {
    AppError::new(AppErrorCode::ConfigInvalid).with_detail(detail.to_string())
}

/// A selection that names a model that is no longer added is cleared, on the
/// page's copy and on the parsed one. Nothing is selected in its place.
fn clear_dangling_selections(raw: &mut Value, config: &mut AppConfig) {
    for capability in [CapabilityKind::Asr, CapabilityKind::Llm] {
        let dangling = config
            .selection(capability)
            .is_some_and(|selection| !config.is_added(capability, selection));
        if dangling {
            raw["active"][capability_name(capability)] = Value::Null;
            config.active.set(capability, None);
        }
    }
}

/// Check what the page wrote for each provider against what the registry
/// declares, and run the recognition models a save touched through the
/// resolution the runtime uses. A model the save left alone and nothing uses
/// is not judged, so a setting another build wrote does not keep the user
/// from saving anything else; nor is a provider this build does not know.
fn validate_providers(
    config: &AppConfig,
    catalog: &ModelRegistry,
    raw: &Json,
    on_disk: Option<&Json>,
) -> Result<(), AppError> {
    for (id, provider) in &config.providers {
        let Some(declared) = catalog.provider(id) else {
            continue;
        };
        let asr = provider.asr.as_ref();
        let llm = provider.llm.as_ref();
        for (scope, block) in [
            (CredentialScope::Shared, Some(&provider.credentials)),
            (CredentialScope::Asr, asr.map(|asr| &asr.credentials)),
            (CredentialScope::Llm, llm.map(|llm| &llm.credentials)),
        ] {
            for (key, value) in block.into_iter().flat_map(|block| block.iter()) {
                let field = scope_path(id, scope, key);
                if !declared.spec(scope).contains(key) {
                    return Err(misplaced(&field, key, credential_owner(declared, key), id)
                        .with_param("field", field));
                }
                if !value.is_string() && !value.is_null() {
                    return Err(invalid(&format!("{field}: a credential is text"))
                        .with_param("field", field));
                }
            }
        }
        for capability in [CapabilityKind::Asr, CapabilityKind::Llm] {
            let Some(models) = provider.capability(capability) else {
                continue;
            };
            let mut seen = BTreeSet::new();
            for entry in models.models() {
                if entry.id.trim().is_empty() {
                    return Err(invalid(&format!(
                        "providers.{id}.{}: a model needs an id",
                        capability_name(capability)
                    )));
                }
                if !seen.insert(entry.id.as_str()) {
                    return Err(invalid(&format!(
                        "providers.{id}.{}: the model {} is listed twice",
                        capability_name(capability),
                        entry.id
                    )));
                }
                let field = format!(
                    "providers.{id}.{}.models.{}",
                    capability_name(capability),
                    entry.id
                );
                for key in entry.params().keys() {
                    if declared.is_credential(key) {
                        return Err(misplaced(
                            &format!("{field}.params.{key}"),
                            key,
                            credential_owner(declared, key),
                            id,
                        )
                        .with_param("field", format!("{field}.params.{key}")));
                    }
                }
                if capability != CapabilityKind::Asr {
                    continue;
                }
                // A built-in model keeps its id and purpose: an entry of the
                // same name under another provider would run that model with
                // these credentials, and a non-recognition catalog entry cannot
                // enter the recognition runtime.
                if let Some(model) = catalog.model(&entry.id) {
                    if model.provider.as_deref() != Some(id.as_str()) {
                        return Err(invalid(&format!(
                            "{field}: the id belongs to a built-in model of another provider"
                        ))
                        .with_param("field", field.clone()));
                    }
                    if model.category != ModelCategory::Asr {
                        return Err(invalid(&format!(
                            "{field}: the id belongs to a model that is not a recognition model"
                        ))
                        .with_param("field", field.clone()));
                    }
                }
                let selection = ModelRef::new(id, &entry.id);
                // A selected model runs on the next recording, whenever it has
                // settings of its own; the others are judged only when changed.
                let used =
                    config.selection(capability) == Some(&selection) && !entry.params().is_empty();
                if used || touched(raw, on_disk, id, entry) {
                    // A model this build does not know is left to the build that
                    // does, but one the provider has the user define must be
                    // described, or it could never run.
                    match resolve(config, catalog, capability, &selection) {
                        Ok(model) => {
                            crate::asr::check_settings(&model)
                                .map_err(|error| model.locate(error))?;
                        }
                        Err(_) if crate::asr::defines_models(id) => {
                            return Err(invalid(&format!(
                                "{field}: the entry names no model to ask for"
                            ))
                            .with_param("field", field.clone()));
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    }
    Ok(())
}

/// Whether a save changed an entry or a credential it reads. Key order does
/// not count. A config that cannot be read counts as changing everything.
fn touched(raw: &Json, on_disk: Option<&Json>, provider: &str, entry: &ModelEntry) -> bool {
    let Some(on_disk) = on_disk else {
        return true;
    };
    let saved = &raw["providers"][provider];
    let before = &on_disk["providers"][provider];
    let entry = |provider: &Json| {
        provider["asr"]["models"]
            .as_array()
            .and_then(|models| models.iter().find(|candidate| candidate["id"] == entry.id))
            .cloned()
            .unwrap_or(Json::Null)
    };
    entry(saved) != entry(before)
        || saved["credentials"] != before["credentials"]
        || saved["asr"]["credentials"] != before["asr"]["credentials"]
}

/// Say where a credential key belongs, for one stored in the wrong place.
/// `field` is where the page put it; the message names the block it belongs to.
fn misplaced(field: &str, key: &str, owner: Option<CredentialScope>, provider: &str) -> AppError {
    match owner {
        Some(owner) => invalid(&format!(
            "{field}: {key} belongs in {}",
            scope_path(provider, owner, key)
        )),
        None => invalid(&format!("{field}: {provider} has no credential {key}")),
    }
}

/// The scope a provider declares `key` in, if any.
fn credential_owner(declared: &ProviderEntry, key: &str) -> Option<CredentialScope> {
    [
        CredentialScope::Shared,
        CredentialScope::Asr,
        CredentialScope::Llm,
    ]
    .into_iter()
    .find(|scope| declared.spec(*scope).contains(key))
}

fn scope_path(provider: &str, scope: CredentialScope, key: &str) -> String {
    match scope {
        CredentialScope::Shared => format!("providers.{provider}.credentials.{key}"),
        CredentialScope::Asr => format!("providers.{provider}.asr.credentials.{key}"),
        CredentialScope::Llm => format!("providers.{provider}.llm.credentials.{key}"),
    }
}

/// `auto_reasoning_effort` is the backend's alone to record, after a polish
/// or a detection of the settings page. A save of the whole config therefore
/// never keeps what it brings for it: the step is dropped, then the stored
/// one is put back from disk.
///
/// The stored step is only reused while nothing that could invalidate it
/// changed: the entry's manual tier (in either direction, so picking a tier,
/// returning to automatic and resetting all drop it), the model it requests
/// and the provider's base URL. An entry the page removed gets nothing back.
fn preserve_auto_reasoning(incoming: &mut Value, on_disk: &Value, catalog: &ModelRegistry) {
    let parsed_incoming = parse(incoming);
    let stored_config = parse(on_disk);
    let Some(providers) = incoming
        .get_mut("providers")
        .and_then(Value::as_mapping_mut)
    else {
        return;
    };
    for (id, provider) in providers.iter_mut() {
        let Some(id) = id.as_str() else {
            continue;
        };
        let Some(entries) = provider
            .get_mut("llm")
            .and_then(|llm| llm.get_mut("models"))
            .and_then(Value::as_sequence_mut)
        else {
            continue;
        };
        let same_endpoint = llm_base_url(&parsed_incoming, catalog, id)
            == llm_base_url(&stored_config, catalog, id);
        let stored = llm_entries(on_disk, id);
        for entry in entries {
            if !entry.is_mapping() {
                continue;
            }
            remove_param(entry, "auto_reasoning_effort");
            let Some(entry_id) = entry.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(stored_entry) = stored.and_then(|stored| {
                stored
                    .iter()
                    .find(|candidate| candidate.get("id").and_then(Value::as_str) == Some(entry_id))
            }) else {
                continue;
            };
            let unchanged = param(entry, "reasoning_effort")
                == param(stored_entry, "reasoning_effort")
                && entry.get("request_model") == stored_entry.get("request_model");
            if !same_endpoint || !unchanged {
                continue;
            }
            if let Some(step) = param(stored_entry, "auto_reasoning_effort") {
                set_param(entry, "auto_reasoning_effort", step.clone());
            }
        }
    }
}

/// The endpoint a provider's polishing models are called at, spelled the same
/// for a blank URL and for the default it stands for. `None` when the config
/// cannot be read, in which case two copies never count as the same endpoint.
fn llm_base_url(
    config: &Option<AppConfig>,
    catalog: &ModelRegistry,
    provider: &str,
) -> Option<String> {
    super::resolve::credentials(config.as_ref()?, catalog, provider, CapabilityKind::Llm)
        .ok()
        .map(|credentials| credentials.url())
}

fn parse(config: &Value) -> Option<AppConfig> {
    serde_norway::from_value(config.clone()).ok()
}

/// The model list under `providers.<provider>.llm.models` of a raw config.
fn llm_entries<'a>(config: &'a Value, provider: &str) -> Option<&'a serde_norway::Sequence> {
    config
        .get("providers")?
        .get(provider)?
        .get("llm")?
        .get("models")?
        .as_sequence()
}

/// The entry `entry_id` of a provider's polishing models, for writing.
fn llm_entry_mut<'a>(raw: &'a mut Value, provider: &str, entry_id: &str) -> Option<&'a mut Value> {
    raw.get_mut("providers")?
        .get_mut(provider)?
        .get_mut("llm")?
        .get_mut("models")?
        .as_sequence_mut()?
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(entry_id))
}

fn auto_step_of(value: &Value) -> Option<AutoReasoningStep> {
    value.as_str().and_then(|step| step.parse().ok())
}

fn param<'a>(entry: &'a Value, key: &str) -> Option<&'a Value> {
    entry.get("params").and_then(|params| params.get(key))
}

/// Remove `params.<key>` from a model entry, and `params` with its last key.
fn remove_param(entry: &mut Value, key: &str) {
    if let Some(params) = entry.get_mut("params").and_then(Value::as_mapping_mut) {
        params.remove(key);
        if params.is_empty() {
            if let Some(mapping) = entry.as_mapping_mut() {
                mapping.remove("params");
            }
        }
    }
}

/// Set `params.<key>` on a model entry, creating `params` when absent. Does
/// nothing when the entry cannot hold it.
fn set_param(entry: &mut Value, key: &str, value: Value) -> Option<()> {
    if !entry.get("params").is_some_and(Value::is_mapping) {
        entry.as_mapping_mut()?.insert(
            "params".into(),
            Value::Mapping(serde_norway::Mapping::new()),
        );
    }
    entry
        .get_mut("params")?
        .as_mapping_mut()?
        .insert(key.into(), value);
    Some(())
}
#[cfg(test)]
const TEST_QWEN_URL: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";

#[cfg(test)]
fn stored_auto_step_of(
    manager: &ConfigManager,
    provider: &str,
    entry_id: &str,
) -> Option<AutoReasoningStep> {
    manager
        .load_config()
        .ok()?
        .provider(provider)?
        .llm
        .as_ref()?
        .model(entry_id)
        .map(|entry| entry.llm_params().auto_reasoning_effort)
        .flatten()
}

#[cfg(test)]
fn test_reasoning_request(
    manager: &ConfigManager,
    provider: &str,
    entry_id: &str,
    request_model: Option<&str>,
    base_url: &str,
    expected: Option<AutoReasoningStep>,
) -> ReasoningRequest {
    ReasoningRequest {
        provider: provider.to_string(),
        entry_id: entry_id.to_string(),
        request_model: request_model.map(str::to_string),
        base_url: base_url.to_string(),
        expected,
        revision: manager
            .model_revision(CapabilityKind::Llm, provider, entry_id)
            .unwrap_or(0),
        from_catalog: false,
        credential_revision: None,
    }
}

#[cfg(test)]
fn test_remember(
    manager: &ConfigManager,
    provider: &str,
    entry_id: &str,
    request_model: Option<&str>,
    base_url: &str,
    expected: Option<AutoReasoningStep>,
    step: AutoReasoningStep,
) -> Result<bool, AppError> {
    let request = test_reasoning_request(
        manager,
        provider,
        entry_id,
        request_model,
        base_url,
        expected,
    );
    manager.record_reasoning_step(&request, Some(step))
}

#[cfg(test)]
fn test_detect(
    manager: &ConfigManager,
    provider: &str,
    entry_id: &str,
    request_model: Option<&str>,
    step: Option<AutoReasoningStep>,
) -> Result<bool, AppError> {
    let expected = stored_auto_step_of(manager, provider, entry_id);
    let request = test_reasoning_request(
        manager,
        provider,
        entry_id,
        request_model,
        TEST_QWEN_URL,
        expected,
    );
    manager.record_reasoning_step(&request, step)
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
        assert_eq!(config.config_version, CONFIG_VERSION);
        // A new installation has no provider, no model and nothing selected.
        assert!(config.providers.is_empty());
        assert_eq!(config.active.asr, None);
        assert_eq!(config.active.llm, None);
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
    fn unknown_keys_and_a_selection_of_an_added_model_survive_a_save() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        // A key this build does not read, and a model of a provider it does not
        // know: the page sends both back when it saves anything else.
        std::fs::write(
            data.path().join("config.yaml"),
            "config_version: 2\napp:\n  onboarding_pending: true\n  hotkey: F13\n  voice_hotkey: F14\nproviders:\n  future-provider:\n    asr:\n      models:\n        - id: future-model\nactive:\n  asr:\n    provider: future-provider\n    model_id: future-model\n",
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        assert_eq!(
            manager
                .load_config()
                .unwrap()
                .selection(CapabilityKind::Asr),
            Some(&ModelRef::new("future-provider", "future-model"))
        );
        let mut raw = manager.get_editable_config().unwrap();
        raw["app"]["theme"] = Value::String("dark".into());
        manager.save_config(&raw).unwrap();

        let manager = ConfigManager::new(data.path(), resources.path());
        let config = manager.load_config().unwrap();
        assert_eq!(config.app.hotkey.as_str(), Some("F13"));
        assert_eq!(config.app.voice_hotkey.as_deref(), Some("F14"));
        assert_eq!(config.app.theme, "dark");
        assert_eq!(
            config.selection(CapabilityKind::Asr),
            Some(&ModelRef::new("future-provider", "future-model"))
        );
        assert_eq!(
            manager.get_editable_config().unwrap()["app"]["onboarding_pending"],
            Value::Bool(true)
        );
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

    #[test]
    fn a_file_of_an_earlier_format_is_never_rewritten_on_startup() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        // Format 1, with a raw-input binding the one-time split would separate.
        let original = "config_version: 1\napp:\n  hotkey: ControlRight\n  hotkey_mode: toggle\naudio:\n  provider: doubao-streaming\n";
        std::fs::write(data.path().join("config.yaml"), original).unwrap();
        let _manager = ConfigManager::new(data.path(), resources.path());
        assert_eq!(
            std::fs::read_to_string(data.path().join("config.yaml")).unwrap(),
            original
        );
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
                format!("config_version: 2\napp:\n  hotkey: ControlRight\n  hotkey_mode: {mode}\n"),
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
            "config_version: 2\napp:\n  hotkey: F13\n  voice_hotkey: ''\n",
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

#[cfg(test)]
mod reasoning_tests {
    use super::*;
    use crate::config::fixtures::{self, config, with_credentials, with_model, with_params};
    use crate::llm::AutoReasoningStep;
    use crate::llm::LlmModelParams;
    use crate::llm::ReasoningEffort;
    use crate::llm::ReasoningEffort::{High, Low as LowTier, None as Off};
    use std::fs;
    use AutoReasoningStep::{Low, On};

    /// The address the catalog declares for polishing with Qwen.
    const QWEN_DEFAULT_URL: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";

    /// A config manager over a temp dir whose config.yaml holds one Qwen
    /// polishing model, `m1`, with the given parameters.
    fn manager_with_model(
        params: Option<LlmModelParams>,
    ) -> (tempfile::TempDir, tempfile::TempDir, ConfigManager) {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let config = with_params(
            with_model(
                with_credentials(
                    config(serde_json::json!({})),
                    "qwen",
                    CredentialScope::Shared,
                    serde_json::json!({"api_key": "k"}),
                ),
                "qwen",
                CapabilityKind::Llm,
                "m1",
            ),
            "qwen",
            CapabilityKind::Llm,
            "m1",
            serde_json::to_value(params).unwrap(),
        );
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
            .provider("qwen")
            .and_then(|provider| provider.llm.as_ref())
            .and_then(|llm| llm.models().first())
            .map(ModelEntry::llm_params)
            .unwrap_or_default()
    }

    /// Replace the parameters of `m1` in a config the page is about to save.
    fn set_params(config: &mut AppConfig, params: serde_json::Value) {
        config
            .providers
            .get_mut("qwen")
            .unwrap()
            .llm
            .as_mut()
            .unwrap()
            .models
            .as_mut()
            .unwrap()[0]
            .params = Some(serde_json::from_value(params).unwrap());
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
        let mut raw = config_with(
            "{reasoning_effort: ultra, auto_reasoning_effort: true, temperature: 0.5}",
            "",
        );
        raw["app"] = serde_norway::from_str("theme: dark").unwrap();
        raw["active"] = serde_norway::from_str("llm: {provider: qwen, model_id: m1}").unwrap();
        let file = data.path().join("config.yaml");
        fs::write(&file, serde_norway::to_string(&raw).unwrap()).unwrap();

        let parsed: AppConfig =
            serde_norway::from_str(&fs::read_to_string(&file).unwrap()).unwrap();

        assert_eq!(parsed.app.theme, "dark");
        assert_eq!(
            parsed.selection(CapabilityKind::Llm),
            Some(&ModelRef::new("qwen", "m1"))
        );
        let params = params_of(&parsed);
        assert_eq!(params.reasoning_effort, None);
        assert_eq!(params.auto_reasoning_effort, None);
        assert_eq!(params.temperature, Some(0.5));
    }

    // ── recording the settled step ─────────────────────────────────────────

    #[test]
    fn a_recorded_step_reaches_the_file_and_survives_a_restart() {
        let (data, resources, manager) = manager_with_model(None);

        let recorded =
            test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap();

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
        let (data, _resources, manager) = manager_with_model(None);

        for (provider, entry) in [
            ("qwen", "removed-model"),
            ("not-a-provider", "m1"),
            ("../qwen", "m1"),
        ] {
            assert!(
                !test_remember(&manager, provider, entry, None, QWEN_DEFAULT_URL, None, Low)
                    .unwrap()
            );
        }
        assert_eq!(stored_params(&manager).auto_reasoning_effort, None);
        // Nothing was written, in particular no provider or model was created.
        assert_eq!(params_on_disk(&data), LlmModelParams::default());
    }

    #[test]
    fn recording_is_skipped_once_a_manual_tier_is_set() {
        let (data, _resources, manager) = manager_with_model(Some(LlmModelParams {
            reasoning_effort: Some(High),
            ..Default::default()
        }));

        let recorded =
            test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap();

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
        test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap();

        // The first request must not overwrite that newer result...
        assert!(!test_remember(
            &manager,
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
        assert!(test_remember(
            &manager,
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
        config
            .providers
            .get_mut("qwen")
            .unwrap()
            .llm
            .as_mut()
            .unwrap()
            .models
            .as_mut()
            .unwrap()[0]
            .request_model = Some("other-model".into());
        manager
            .save_config(&serde_norway::to_value(config).unwrap())
            .unwrap();

        assert!(!test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, None);

        // A request that began for the model the entry asks for now is recorded.
        assert!(test_remember(
            &manager,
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
        config
            .providers
            .get_mut("qwen")
            .unwrap()
            .llm
            .get_or_insert_with(Default::default)
            .credentials
            .insert(
                "url".into(),
                Value::String("https://other.example/v1/".into()),
            );
        manager
            .save_config(&serde_norway::to_value(config).unwrap())
            .unwrap();

        // Found at the default endpoint, which is no longer where the provider is called.
        assert!(!test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap());
        // The URL is compared as the request spells it, without its trailing slash.
        assert!(test_remember(
            &manager,
            "qwen",
            "m1",
            None,
            "https://other.example/v1",
            None,
            Low
        )
        .unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(Low));
    }

    // ── keeping the recorded step when the settings page saves ─────────────

    /// A raw config with the single Qwen polishing model `m1`, called at `url`.
    fn config_with(params: &str, url: &str) -> Value {
        serde_norway::from_str(&format!(
            "providers:\n  qwen:\n    credentials:\n      api_key: k\n    llm:\n      credentials:\n        url: {url}\n      models:\n        - id: m1\n          params: {params}\n"
        ))
        .unwrap()
    }

    fn first_entry<'a>(config: &'a Value, provider: &str) -> Option<&'a Value> {
        config
            .get("providers")
            .and_then(|providers| providers.get(provider))
            .and_then(|stored| stored.get("llm"))
            .and_then(|llm| llm.get("models"))
            .and_then(Value::as_sequence)
            .and_then(|models| models.first())
    }

    fn recorded_auto_step(config: &Value) -> Option<String> {
        first_entry(config, "qwen")
            .and_then(|model| param(model, "auto_reasoning_effort"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    fn manual_tier(config: &Value) -> Option<String> {
        first_entry(config, "qwen")
            .and_then(|model| param(model, "reasoning_effort"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    #[test]
    fn an_untouched_entry_keeps_its_recorded_step() {
        // What the settings UI sends back: the entry without the backend's field.
        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        let mut incoming = config_with("{}", "");

        preserve_auto_reasoning(&mut incoming, &on_disk, &fixtures::registry());

        assert_eq!(recorded_auto_step(&incoming).as_deref(), Some("low"));
        assert_eq!(recorded_auto_step(&on_disk).as_deref(), Some("low"));
    }

    #[test]
    fn a_blank_url_and_the_spelled_out_default_are_the_same_endpoint() {
        let on_disk = config_with("{auto_reasoning_effort: default}", QWEN_DEFAULT_URL);
        let mut incoming = config_with("{}", "");

        preserve_auto_reasoning(&mut incoming, &on_disk, &fixtures::registry());

        assert_eq!(recorded_auto_step(&incoming).as_deref(), Some("default"));
    }

    #[test]
    fn a_changed_provider_url_drops_the_recorded_step() {
        let on_disk = config_with("{auto_reasoning_effort: on}", "");
        let mut incoming = config_with("{}", "https://relay.example/compatible-mode/v1");

        preserve_auto_reasoning(&mut incoming, &on_disk, &fixtures::registry());

        assert_eq!(recorded_auto_step(&incoming), None);
    }

    #[test]
    fn a_changed_manual_tier_drops_the_recorded_step_in_either_direction() {
        // Picking a tier: the tier stays, the recorded step goes...
        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        let mut picked = config_with("{reasoning_effort: high}", "");
        preserve_auto_reasoning(&mut picked, &on_disk, &fixtures::registry());
        assert_eq!(manual_tier(&picked).as_deref(), Some("high"));
        assert_eq!(recorded_auto_step(&picked), None);

        // ...and so does returning to automatic or resetting, where the tier is removed.
        let on_disk_with_tier =
            config_with("{reasoning_effort: high, auto_reasoning_effort: low}", "");
        let mut back_to_auto = config_with("{}", "");
        preserve_auto_reasoning(&mut back_to_auto, &on_disk_with_tier, &fixtures::registry());
        assert_eq!(manual_tier(&back_to_auto), None);
        assert_eq!(recorded_auto_step(&back_to_auto), None);
    }

    #[test]
    fn a_changed_request_model_drops_the_recorded_step() {
        let config = |model: &str, params: &str| {
            serde_norway::from_str::<Value>(&format!(
                "providers:\n  qwen:\n    credentials:\n      api_key: k\n    llm:\n      models:\n        - id: m1\n          request_model: {model}\n          params: {params}\n"
            ))
            .unwrap()
        };
        let on_disk = config("model-a", "{auto_reasoning_effort: low}");

        // The same model still answers the request.
        let mut same = config("model-a", "{}");
        preserve_auto_reasoning(&mut same, &on_disk, &fixtures::registry());
        assert_eq!(recorded_auto_step(&same).as_deref(), Some("low"));

        // The entry now requests another model, which the step says nothing about.
        let mut other = config("model-b", "{}");
        preserve_auto_reasoning(&mut other, &on_disk, &fixtures::registry());
        assert_eq!(recorded_auto_step(&other), None);
    }

    #[test]
    fn a_step_a_save_brings_is_never_kept() {
        // Only the backend records steps, so a save from a stale snapshot can
        // neither set nor change one.
        let mut none_stored = config_with("{auto_reasoning_effort: low}", "");
        preserve_auto_reasoning(
            &mut none_stored,
            &config_with("{}", ""),
            &fixtures::registry(),
        );
        assert_eq!(recorded_auto_step(&none_stored), None);

        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        let mut incoming = config_with("{auto_reasoning_effort: default}", "");
        preserve_auto_reasoning(&mut incoming, &on_disk, &fixtures::registry());
        assert_eq!(recorded_auto_step(&incoming).as_deref(), Some("low"));
    }

    #[test]
    fn other_entries_and_custom_gateways_are_never_touched() {
        let on_disk = config_with("{auto_reasoning_effort: low}", "");
        for yaml in [
            // Another model of the same provider.
            "providers:\n  qwen:\n    credentials:\n      api_key: k\n    llm:\n      models:\n        - id: m2\n",
            // A custom gateway.
            "providers:\n  custom_openai:\n    llm:\n      credentials:\n        url: https://gateway.example/v1\n        api_key: k\n      models:\n        - id: m1\n",
        ] {
            let mut incoming: Value = serde_norway::from_str(yaml).unwrap();
            let before = incoming.clone();

            preserve_auto_reasoning(&mut incoming, &on_disk, &fixtures::registry());

            assert_eq!(incoming, before);
        }
    }

    #[test]
    fn saving_settings_through_the_manager_keeps_the_recorded_step() {
        let (data, _resources, manager) = manager_with_model(None);
        test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap();
        // The UI rebuilds the model list from what it displays: the tier and the
        // other parameters, not the backend's field.
        let mut config = manager.load_config().unwrap();
        set_params(&mut config, serde_json::json!({"temperature": 0.2}));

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
        test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap();
        let mut config = manager.load_config().unwrap();
        set_params(&mut config, serde_json::json!({"reasoning_effort": "none"}));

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

        assert!(test_detect(&manager, "qwen", "m1", None, Some(Low)).unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(Low));
        assert!(test_detect(&manager, "qwen", "m1", None, Some(On)).unwrap());
        assert_eq!(params_on_disk(&data).auto_reasoning_effort, Some(On));
        // The model came to accept "off": the step goes, and `params` with it.
        assert!(test_detect(&manager, "qwen", "m1", None, None).unwrap());
        assert_eq!(params_on_disk(&data), LlmModelParams::default());
    }

    #[test]
    fn recording_a_step_that_is_already_stored_writes_nothing() {
        let (_data, _resources, manager) = manager_with_model(None);

        assert!(!test_detect(&manager, "qwen", "m1", None, None).unwrap());
        test_detect(&manager, "qwen", "m1", None, Some(Low)).unwrap();
        assert!(!test_detect(&manager, "qwen", "m1", None, Some(Low)).unwrap());
    }

    #[test]
    fn a_detection_leaves_a_manual_tier_to_its_user() {
        // The user's tier is sent as picked; no detected step is kept beside it.
        let chosen = LlmModelParams {
            reasoning_effort: Some(High),
            ..Default::default()
        };
        let (data, _resources, manager) = manager_with_model(Some(chosen.clone()));

        assert!(!test_detect(&manager, "qwen", "m1", None, Some(Low)).unwrap());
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
            assert!(!test_detect(&manager, provider, entry, model, Some(Low)).unwrap());
        }
        assert_eq!(stored_params(&manager).auto_reasoning_effort, None);
    }

    #[test]
    fn a_result_of_a_removed_model_does_not_bring_it_back() {
        // A detection begins, the page removes the model and saves, and the
        // detection ends afterwards.
        let (data, resources, manager) = manager_with_model(None);
        let mut config = manager.load_config().unwrap();
        config.providers.remove("qwen");
        config.active.set(CapabilityKind::Llm, None);
        manager
            .save_config(&serde_norway::to_value(config).unwrap())
            .unwrap();

        assert!(!test_detect(&manager, "qwen", "m1", None, Some(Low)).unwrap());
        assert!(!test_remember(&manager, "qwen", "m1", None, QWEN_DEFAULT_URL, None, Low).unwrap());
        let restarted = ConfigManager::new(data.path(), resources.path());
        let after = restarted.load_config().unwrap();
        assert!(after.providers.is_empty());
        assert_eq!(after.selection(CapabilityKind::Llm), None);
    }
}

#[cfg(test)]
mod provider_tests {
    use super::*;
    use crate::config::fixtures::{
        self, config, selecting, to_yaml, with_credentials, with_model, with_params,
        with_request_model,
    };
    use crate::config::{json_object, resolve, resolve_active, ResolvedModel};
    use serde_json::json;

    const QWEN: &str = "qwen";
    const MESSAGE: &str = "qwen-asr-message";
    const STREAMING: &str = "qwen-asr-streaming";
    const ELEVENLABS: &str = "elevenlabs";
    const REALTIME: &str = "elevenlabs-realtime";
    const V3: &str = "elevenlabs-scribe-v3-live";
    const BYTEDANCE: &str = "bytedance";
    const DOUBAO: &str = "doubao-streaming";
    const OPENROUTER: &str = "openrouter";

    /// A manager over a temporary data directory that starts out holding
    /// `config`.
    fn manager_with(config: &AppConfig) -> (tempfile::TempDir, tempfile::TempDir, ConfigManager) {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(data.path().join("config.yaml"), to_yaml(config)).unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        (data, resources, manager)
    }

    /// The config in a data directory, as the next launch reads it.
    fn on_disk(data: &Path) -> AppConfig {
        serde_norway::from_str(&fs::read_to_string(data.join("config.yaml")).unwrap())
            .expect("config.yaml on disk parses")
    }

    /// Save `next` and expect it refused: the file must be exactly as it was.
    fn refused(manager: &ConfigManager, next: &AppConfig) -> AppError {
        let before = fs::read(manager.config_path()).unwrap();
        let error = manager
            .save_config(&serde_norway::to_value(next).unwrap())
            .expect_err("the save should have been refused");
        assert_eq!(
            fs::read(manager.config_path()).unwrap(),
            before,
            "a refused save changed the file"
        );
        error
    }

    fn save(manager: &ConfigManager, next: &AppConfig) {
        manager
            .save_config(&serde_norway::to_value(next).unwrap())
            .unwrap_or_else(|error| panic!("save failed: {} {:?}", error.code, error.params));
    }

    /// Look at the selected recognition model of `config`, resolved the way a
    /// recording resolves it.
    fn selected_asr<R>(config: &AppConfig, look: impl FnOnce(&ResolvedModel<'_>) -> R) -> R {
        let registry = fixtures::registry();
        let model = resolve_active(config, &registry, CapabilityKind::Asr)
            .expect("a recognition model is selected");
        look(&model)
    }

    /// The entry `id` of `provider` in a config on disk.
    fn entry_of(config: &AppConfig, provider: &str, id: &str) -> ModelEntry {
        config
            .provider(provider)
            .and_then(|stored| stored.capability(CapabilityKind::Asr))
            .and_then(|asr| asr.model(id))
            .cloned()
            .expect("the model is added")
    }

    /// A Qwen model with a key, selected, carrying `params`.
    fn qwen(id: &str, params: serde_json::Value) -> AppConfig {
        with_params(
            with_credentials(
                fixtures::selected(QWEN, CapabilityKind::Asr, id),
                QWEN,
                CredentialScope::Shared,
                json!({"api_key": "a-key"}),
            ),
            QWEN,
            CapabilityKind::Asr,
            id,
            params,
        )
    }

    /// An ElevenLabs model with a key, selected, carrying `params`.
    fn elevenlabs(id: &str, params: serde_json::Value) -> AppConfig {
        with_params(
            with_credentials(
                fixtures::selected(ELEVENLABS, CapabilityKind::Asr, id),
                ELEVENLABS,
                CredentialScope::Asr,
                json!({"api_key": "a-key"}),
            ),
            ELEVENLABS,
            CapabilityKind::Asr,
            id,
            params,
        )
    }

    #[test]
    fn a_credential_is_stored_only_where_the_registry_declares_it() {
        let (_data, _resources, manager) = manager_with(&AppConfig::default());
        // (provider, where it was put, field): none of these is a credential there.
        for (provider, scope, key) in [
            // Qwen shares its key: there is no second one for either capability.
            (QWEN, CredentialScope::Llm, "api_key"),
            (QWEN, CredentialScope::Asr, "api_key"),
            // OpenRouter shares its key and its address.
            (OPENROUTER, CredentialScope::Asr, "api_key"),
            (OPENROUTER, CredentialScope::Llm, "url"),
            // ByteDance keeps a key and an address per capability.
            (BYTEDANCE, CredentialScope::Shared, "api_key"),
            (BYTEDANCE, CredentialScope::Shared, "url"),
            (ELEVENLABS, CredentialScope::Shared, "api_key"),
            (ELEVENLABS, CredentialScope::Llm, "api_key"),
            // Local speech recognition takes no credential, Ollama no key.
            ("local_asr", CredentialScope::Shared, "api_key"),
            ("ollama", CredentialScope::Llm, "api_key"),
            // No provider has such a field.
            (OPENROUTER, CredentialScope::Shared, "token"),
        ] {
            let next = with_credentials(
                AppConfig::default(),
                provider,
                scope,
                json!({key: "a-value"}),
            );
            let error = refused(&manager, &next);
            assert_eq!(error.code, AppErrorCode::ConfigInvalid, "{provider}.{key}");
            // The message says where the field was put and where it belongs.
            assert_eq!(error.params["field"], scope_path(provider, scope, key));
            let detail = error.detail.as_deref().unwrap_or_default();
            match declared(provider, key) {
                Some(owner) => assert!(detail.contains(&owner), "{detail} should name {owner}"),
                None => assert!(detail.contains("no credential"), "{detail}"),
            }
        }

        // A credential written into a model's parameters is not a credential either.
        let next = with_params(
            qwen(MESSAGE, json!({})),
            QWEN,
            CapabilityKind::Asr,
            MESSAGE,
            json!({"api_key": "another"}),
        );
        assert_eq!(
            refused(&manager, &next).params["field"],
            "providers.qwen.asr.models.qwen-asr-message.params.api_key"
        );

        // Stored where each belongs, every field is saved.
        let next = with_credentials(
            config(json!({})),
            QWEN,
            CredentialScope::Shared,
            json!({"api_key": "a-value"}),
        );
        let next = with_credentials(
            next,
            OPENROUTER,
            CredentialScope::Shared,
            json!({"url": "https://relay.example/api/v1", "api_key": "a-value"}),
        );
        let next = with_credentials(
            next,
            ELEVENLABS,
            CredentialScope::Asr,
            json!({"api_key": "a-value"}),
        );
        let next = with_credentials(
            next,
            BYTEDANCE,
            CredentialScope::Asr,
            json!({"url": "wss://relay.example/sauc", "api_key": "a-value", "app_id": "app", "access_token": "token", "auth_mode": "v2"}),
        );
        let next = with_credentials(
            next,
            BYTEDANCE,
            CredentialScope::Llm,
            json!({"url": "https://ark.example/api/v3", "api_key": "a-value"}),
        );
        let next = with_credentials(
            next,
            QWEN,
            CredentialScope::Llm,
            json!({"url": "https://llm.example/v1"}),
        );
        save(&manager, &next);
    }

    /// The entry a provider declares `key` in, for a message.
    fn declared(provider: &str, key: &str) -> Option<String> {
        let registry = fixtures::registry();
        let declared = registry.provider(provider)?;
        [
            CredentialScope::Shared,
            CredentialScope::Asr,
            CredentialScope::Llm,
        ]
        .into_iter()
        .find(|scope| declared.spec(*scope).contains(key))
        .map(|scope| scope_path(provider, scope, key))
    }

    #[test]
    fn a_model_is_listed_once_and_keeps_the_id_of_no_built_in_model_of_another_provider() {
        let (_data, _resources, manager) = manager_with(&AppConfig::default());
        let mut twice = with_request_model(
            with_model(
                config(json!({})),
                OPENROUTER,
                CapabilityKind::Asr,
                "openrouter-mine",
            ),
            OPENROUTER,
            CapabilityKind::Asr,
            "openrouter-mine",
            "vendor/mine",
        );
        let duplicate = ModelEntry {
            id: "openrouter-mine".into(),
            request_model: Some("vendor/mine".into()),
            ..Default::default()
        };
        twice
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .asr
            .as_mut()
            .unwrap()
            .models
            .as_mut()
            .unwrap()
            .push(duplicate);
        let error = refused(&manager, &twice);
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        assert!(error.detail.as_deref().unwrap().contains("listed twice"));

        // The id of a built-in model is that model's, whichever provider lists it.
        let error = refused(
            &manager,
            &fixtures::selected(OPENROUTER, CapabilityKind::Asr, MESSAGE),
        );
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        assert_eq!(
            error.params["field"],
            "providers.openrouter.asr.models.qwen-asr-message"
        );
        // Under its own provider the model is fine.
        save(
            &manager,
            &fixtures::selected(QWEN, CapabilityKind::Asr, MESSAGE),
        );
    }

    #[test]
    fn a_model_the_user_defines_names_the_model_to_ask_for() {
        let (data, resources, manager) = manager_with(&AppConfig::default());
        let model = "openrouter-mine";
        let incomplete = with_credentials(
            fixtures::selected(OPENROUTER, CapabilityKind::Asr, model),
            OPENROUTER,
            CredentialScope::Shared,
            json!({"api_key": "a-value"}),
        );
        // Without one the entry could never run, so it is not saved.
        let error = refused(&manager, &incomplete);
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        assert_eq!(
            error.params["field"],
            "providers.openrouter.asr.models.openrouter-mine"
        );

        let complete = with_request_model(
            incomplete,
            OPENROUTER,
            CapabilityKind::Asr,
            model,
            "vendor/mine",
        );
        save(&manager, &complete);
        // A restart lists the model and it resolves to what the entry says.
        let restarted = ConfigManager::new(data.path(), resources.path());
        let loaded = restarted.load_config().unwrap();
        let registry = crate::model::load_registry(&loaded, resources.path());
        let entry = registry.model(model).expect("listed after a restart");
        assert_eq!(entry.engine, "openrouter");
        assert_eq!(entry.provider.as_deref(), Some(OPENROUTER));
        let resolved = resolve(
            &loaded,
            &registry,
            CapabilityKind::Asr,
            &ModelRef::new(OPENROUTER, model),
        )
        .unwrap();
        assert_eq!(resolved.request_model(), "vendor/mine");
        assert_eq!(
            resolved.credential("url"),
            Some("https://openrouter.ai/api/v1")
        );
        assert!(!resources.path().join("registry.json").exists());
    }

    #[test]
    fn an_invalid_recognition_model_blocks_the_save_and_names_the_field() {
        let (_data, _resources, manager) = manager_with(&AppConfig::default());
        // A value outside the range the service accepts names its field.
        for (key, value) in [
            ("speech_noise_threshold", json!(2)),
            ("max_sentence_silence", json!(199)),
            ("language_hints", json!(["unknown"])),
        ] {
            let error = refused(&manager, &qwen(STREAMING, json!({key: value})));
            assert_eq!(error.code, AppErrorCode::AsrConfigFieldInvalid, "{key}");
            assert_eq!(
                error.params["field"],
                format!("providers.qwen.asr.models.qwen-asr-streaming.params.{key}"),
                "{key}"
            );
        }
        // A value of the wrong shape cannot be read at all.
        let error = refused(&manager, &qwen(STREAMING, json!({"heartbeat": "false"})));
        assert_eq!(error.code, AppErrorCode::AsrConfigInvalid);
        // A cleared key is not an error: the engine reports it when a recording starts.
        save(
            &manager,
            &with_credentials(
                qwen(STREAMING, json!({})),
                QWEN,
                CredentialScope::Shared,
                json!({"api_key": ""}),
            ),
        );
        // ElevenLabs reports the setting the service refuses.
        assert_eq!(
            refused(
                &manager,
                &elevenlabs(REALTIME, json!({"vad_threshold": 2.0}))
            )
            .code,
            AppErrorCode::AsrConfigInvalid
        );
        // The model's mode must be one the adapter implements.
        let next = with_params(
            fixtures::selected(BYTEDANCE, CapabilityKind::Asr, DOUBAO),
            BYTEDANCE,
            CapabilityKind::Asr,
            DOUBAO,
            json!({"recognition_mode": "sentence"}),
        );
        let error = refused(&manager, &next);
        assert_eq!(error.code, AppErrorCode::AsrConfigFieldInvalid);
        assert_eq!(
            error.params["field"],
            "providers.bytedance.asr.models.doubao-streaming.params.recognition_mode"
        );
        // The provider's address is a base: one that names a mode is refused.
        let next = with_credentials(
            fixtures::selected(BYTEDANCE, CapabilityKind::Asr, DOUBAO),
            BYTEDANCE,
            CredentialScope::Asr,
            json!({"url": "wss://relay.example/sauc/bigmodel_nostream"}),
        );
        let error = refused(&manager, &next);
        assert_eq!(error.code, AppErrorCode::AsrConfigFieldInvalid);
        assert_eq!(
            error.params["field"],
            "providers.bytedance.asr.credentials.url"
        );
    }

    #[test]
    fn a_recognition_model_the_save_left_alone_is_not_judged() {
        // A model another build wrote, or a hand edit, may hold a setting this
        // build refuses. It must not keep the user from saving anything else,
        // until it is edited or becomes the model a recording would use.
        let mut first = qwen(MESSAGE, json!({}));
        first = with_model(first, QWEN, CapabilityKind::Asr, STREAMING);
        let (data, _resources, manager) = manager_with(&first);
        let mut raw = manager.get_editable_config().unwrap();
        raw["providers"][QWEN]["asr"]["models"][1]["params"] =
            serde_norway::from_str("language_hints: [unknown]").unwrap();
        fs::write(
            manager.config_path(),
            serde_norway::to_string(&raw).unwrap(),
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), data.path());

        // An unrelated change, and one to the other Qwen model, are saved.
        let mut next = manager.load_config().unwrap();
        next.app.theme = "dark".into();
        save(&manager, &next);
        let next = with_params(
            next,
            QWEN,
            CapabilityKind::Asr,
            MESSAGE,
            json!({"heartbeat": false}),
        );
        save(&manager, &next);

        // Editing the model is refused, selected or not, and says which field.
        let edited = with_params(
            next.clone(),
            QWEN,
            CapabilityKind::Asr,
            STREAMING,
            json!({"heartbeat": true}),
        );
        let error = refused(&manager, &edited);
        assert_eq!(
            error.params["field"],
            "providers.qwen.asr.models.qwen-asr-streaming.params.language_hints"
        );
        // So is making it the model a recording would use.
        assert_eq!(
            refused(
                &manager,
                &selecting(next.clone(), QWEN, CapabilityKind::Asr, STREAMING)
            )
            .code,
            AppErrorCode::AsrConfigFieldInvalid
        );
        // Once the setting is valid, all of it is saved.
        let fixed = with_params(
            edited,
            QWEN,
            CapabilityKind::Asr,
            STREAMING,
            json!({"language_hints": ["zh", "en"]}),
        );
        save(&manager, &fixed);
        save(
            &manager,
            &selecting(fixed, QWEN, CapabilityKind::Asr, STREAMING),
        );
    }

    #[test]
    fn turn_prediction_is_accepted_only_for_the_model_that_supports_it() {
        let (data, resources, manager) = manager_with(&AppConfig::default());
        // Nothing set: each entry asks for its own model and strategy.
        for (id, model, strategy) in [
            (V3, "scribe_v3_live", "turn_prediction"),
            (REALTIME, "scribe_v2_realtime", "vad"),
        ] {
            save(&manager, &elevenlabs(id, json!({})));
            let restarted = ConfigManager::new(data.path(), resources.path());
            let params = selected_asr(&restarted.load_config().unwrap(), |model| {
                crate::asr::elevenlabs::ElevenLabsRealtimeConfig::settings(&model.merged()).unwrap()
            });
            assert_eq!(params.model, model, "{id}");
            assert_eq!(params.commit_strategy, strategy, "{id}");
        }
        // turn_prediction while the entry explicitly asks for v2 is refused.
        for (id, request, strategy, accepted) in [
            (V3, "scribe_v2_realtime", "turn_prediction", false),
            (REALTIME, "scribe_v2_realtime", "turn_prediction", false),
            (V3, "scribe_v3_live", "turn_prediction", true),
            // The v2 entry may ask for v3, and then it may use turn_prediction.
            (REALTIME, "scribe_v3_live", "turn_prediction", true),
            (REALTIME, "scribe_v3_live", "vad", true),
        ] {
            let next = with_request_model(
                elevenlabs(id, json!({"commit_strategy": strategy})),
                ELEVENLABS,
                CapabilityKind::Asr,
                id,
                request,
            );
            assert_eq!(
                manager
                    .save_config(&serde_norway::to_value(&next).unwrap())
                    .is_ok(),
                accepted,
                "{id} asking for {request}"
            );
        }
        // The entry's request model is what the session asks for after a restart.
        let restarted = ConfigManager::new(data.path(), resources.path());
        let model = restarted.load_config().unwrap();
        assert_eq!(
            entry_of(&model, ELEVENLABS, REALTIME)
                .request_model
                .as_deref(),
            Some("scribe_v3_live")
        );
        let params = selected_asr(&model, |model| {
            crate::asr::elevenlabs::ElevenLabsRealtimeConfig::settings(&model.merged()).unwrap()
        });
        assert_eq!(params.model, "scribe_v3_live");
        assert_eq!(params.commit_strategy, "vad");
    }

    #[test]
    fn settings_and_credentials_survive_a_restart_and_clearing_returns_to_the_catalog() {
        let registry = fixtures::registry();
        let first = elevenlabs(
            REALTIME,
            json!({"language": "pl", "secondary_languages": ["en", "zh"], "vad_threshold": 0.6, "transcript_edit": "Use digits."}),
        );
        let first = with_model(first, QWEN, CapabilityKind::Asr, MESSAGE);
        let first = with_credentials(
            first,
            QWEN,
            CredentialScope::Shared,
            json!({"api_key": "a-key"}),
        );
        let first = with_credentials(
            first,
            QWEN,
            CredentialScope::Asr,
            json!({"url": "wss://workspace.example/inference"}),
        );
        let first = with_params(
            first,
            QWEN,
            CapabilityKind::Asr,
            MESSAGE,
            json!({"intermediate_result_enabled": false, "speech_noise_threshold": 0.2, "language_hints": []}),
        );
        let (data, resources, manager) = manager_with(&first);
        // Saved as it is, then read by a later launch.
        save(&manager, &manager.load_config().unwrap());
        let restarted = ConfigManager::new(data.path(), resources.path());
        let loaded = restarted.load_config().unwrap();
        let params = selected_asr(&loaded, |model| {
            crate::asr::elevenlabs::ElevenLabsRealtimeConfig::settings(&model.merged()).unwrap()
        });
        assert_eq!(params.language, "pl");
        assert_eq!(params.transcript_edit, "Use digits.");
        assert_eq!(params.secondary_languages, ["en", "zh"]);
        assert_eq!(params.vad_threshold, 0.6);
        assert_eq!(params.min_speech_duration_ms, 100);
        assert!(params.enable_ddc);
        // The other model's settings and the shared key are there as well.
        let qwen = resolve(
            &loaded,
            &registry,
            CapabilityKind::Asr,
            &ModelRef::new(QWEN, MESSAGE),
        )
        .unwrap();
        let qwen = crate::asr::qwen::QwenConfig::settings(&qwen).unwrap();
        assert!(!qwen.intermediate_result_enabled);
        assert_eq!(qwen.speech_noise_threshold, Some(0.2));
        assert!(qwen.language_hints.is_empty());
        assert_eq!(qwen.api_key, "a-key");
        assert_eq!(qwen.endpoint(), "wss://workspace.example/inference");
        assert_eq!(
            loaded.provider(QWEN).unwrap().credentials["api_key"],
            "a-key"
        );

        // Clearing a model's settings returns it to the catalog, and leaves the
        // other model, the credentials and the selections alone.
        let mut cleared = loaded.clone();
        cleared
            .providers
            .get_mut(ELEVENLABS)
            .unwrap()
            .asr
            .as_mut()
            .unwrap()
            .models
            .as_mut()
            .unwrap()[0]
            .params = None;
        save(&restarted, &cleared);
        let restarted = ConfigManager::new(data.path(), resources.path());
        let loaded = restarted.load_config().unwrap();
        let params = selected_asr(&loaded, |model| {
            crate::asr::elevenlabs::ElevenLabsRealtimeConfig::settings(&model.merged()).unwrap()
        });
        assert_eq!(params.vad_threshold, 0.4);
        assert!(params.transcript_edit.is_empty());
        assert_eq!(params.language, "");
        let qwen = resolve(
            &loaded,
            &registry,
            CapabilityKind::Asr,
            &ModelRef::new(QWEN, MESSAGE),
        )
        .unwrap();
        let qwen = crate::asr::qwen::QwenConfig::settings(&qwen).unwrap();
        assert!(!qwen.intermediate_result_enabled);
        assert_eq!(qwen.api_key, "a-key");
        assert_eq!(
            json_object(entry_of(&loaded, QWEN, MESSAGE).params())["speech_noise_threshold"],
            json!(0.2)
        );
    }

    #[tokio::test]
    async fn clearing_a_credential_saves_an_empty_value_and_an_empty_address_is_the_catalog_one() {
        let registry = fixtures::registry();
        let first = qwen(MESSAGE, json!({}));
        let first = with_credentials(
            first,
            QWEN,
            CredentialScope::Asr,
            json!({"url": "wss://workspace.example/inference"}),
        );
        let (data, resources, manager) = manager_with(&first);

        let cleared = with_credentials(
            first.clone(),
            QWEN,
            CredentialScope::Shared,
            json!({"api_key": ""}),
        );
        let cleared = with_credentials(cleared, QWEN, CredentialScope::Asr, json!({"url": ""}));
        save(&manager, &cleared);

        // Both stay empty on disk; neither is dropped nor replaced by a default.
        let restarted = ConfigManager::new(data.path(), resources.path());
        let raw = restarted.get_editable_config().unwrap();
        assert_eq!(raw["providers"][QWEN]["credentials"]["api_key"], "");
        assert_eq!(raw["providers"][QWEN]["asr"]["credentials"]["url"], "");
        let loaded = restarted.load_config().unwrap();
        let model = resolve(
            &loaded,
            &registry,
            CapabilityKind::Asr,
            &ModelRef::new(QWEN, MESSAGE),
        )
        .unwrap();
        assert_eq!(model.credential("api_key"), Some(""));
        assert_eq!(
            model.credential("url"),
            Some("wss://maas.qianwenaiapi.com/api-ws/v1/inference")
        );
        // The catalog's address is what the session connects to; the empty key
        // is reported where it is kept.
        let error = crate::asr::create_engine_session(
            &loaded,
            &registry,
            data.path().into(),
            resources.path().into(),
            &[],
        )
        .await
        .err()
        .expect("no key, no session");
        assert_eq!(error.code, AppErrorCode::AsrConfigMissing);
        assert_eq!(error.params["field"], "providers.qwen.credentials.api_key");

        // Whitespace around an address is not part of it.
        let spaced = with_credentials(
            first,
            QWEN,
            CredentialScope::Asr,
            json!({"url": "  wss://workspace.example/inference/ "}),
        );
        save(&restarted, &spaced);
        let spaced = restarted.load_config().unwrap();
        let model = resolve(
            &spaced,
            &registry,
            CapabilityKind::Asr,
            &ModelRef::new(QWEN, MESSAGE),
        )
        .unwrap();
        let qwen = crate::asr::qwen::QwenConfig::settings(&model).unwrap();
        assert_eq!(qwen.endpoint(), "wss://workspace.example/inference/");
    }

    #[test]
    fn removing_a_model_clears_its_selection_and_adding_it_again_starts_over() {
        let registry = fixtures::registry();
        use crate::config::fixtures::selecting as select;
        // Two recognition models and a polishing one, the second of each in use.
        let mut first = with_model(
            qwen(MESSAGE, json!({"max_sentence_silence": 400})),
            QWEN,
            CapabilityKind::Asr,
            STREAMING,
        );
        first = select(first, QWEN, CapabilityKind::Asr, STREAMING);
        first = with_model(first, QWEN, CapabilityKind::Llm, "qwen3.8-flash");
        first = with_params(
            first,
            QWEN,
            CapabilityKind::Llm,
            "qwen3.8-flash",
            json!({"temperature": 0.2}),
        );
        first = select(first, QWEN, CapabilityKind::Llm, "qwen3.8-flash");
        let (data, resources, manager) = manager_with(&first);
        save(&manager, &first);

        // Removing a model that is not in use leaves both selections alone.
        let mut next = on_disk(data.path());
        next.providers
            .get_mut(QWEN)
            .unwrap()
            .asr
            .as_mut()
            .unwrap()
            .models
            .as_mut()
            .unwrap()
            .remove(0);
        save(&manager, &next);
        assert_eq!(
            next.selection(CapabilityKind::Asr),
            Some(&ModelRef::new(QWEN, STREAMING))
        );

        // Removing the model in use empties its selection: nothing else is picked.
        let next = on_disk(data.path());
        let mut next = next;
        next.providers.get_mut(QWEN).unwrap().asr = None;
        save(&manager, &next);
        let restarted = ConfigManager::new(data.path(), resources.path());
        let after = on_disk(data.path());
        assert_eq!(after.selection(CapabilityKind::Asr), None);
        assert!(after.provider(QWEN).unwrap().asr.is_none());
        // The polishing selection and its model are untouched.
        assert_eq!(
            after.selection(CapabilityKind::Llm),
            Some(&ModelRef::new(QWEN, "qwen3.8-flash"))
        );
        assert_eq!(
            restarted.get_editable_config().unwrap()["active"]["asr"],
            Value::Null,
            "the cleared selection is written as null"
        );
        let error = resolve_active(&after, &registry, CapabilityKind::Asr)
            .err()
            .unwrap();
        assert_eq!(error.code, AppErrorCode::AsrModelNotSelected);

        // Added again, the model starts from the catalog: nothing of the old
        // settings or of the selection comes back.
        let again = with_model(after.clone(), QWEN, CapabilityKind::Asr, STREAMING);
        let entry = entry_of(&again, QWEN, STREAMING);
        assert!(entry.params.is_none() && entry.request_model.is_none() && entry.name.is_none());
        save(&restarted, &again);
        let after = on_disk(data.path());
        assert_eq!(after.selection(CapabilityKind::Asr), None);
        let model = resolve(
            &after,
            &registry,
            CapabilityKind::Asr,
            &ModelRef::new(QWEN, STREAMING),
        )
        .unwrap();
        let params = crate::asr::qwen::QwenConfig::settings(&model).unwrap();
        assert!(params.language_hints.is_empty());

        // Removing the provider removes everything stored for it.
        let mut next = after.clone();
        next.providers.remove(QWEN);
        save(&restarted, &next);
        let after = on_disk(data.path());
        assert!(after.provider(QWEN).is_none());
        assert_eq!(after.active, crate::config::ActiveConfig::default());
    }

    #[test]
    fn a_selection_the_page_left_pointing_at_a_removed_model_is_cleared_on_save() {
        let first = qwen(MESSAGE, json!({}));
        let (data, _resources, manager) = manager_with(&first);
        // The page dropped the model from the list but sent the selection back.
        let mut next = first.clone();
        next.providers.get_mut(QWEN).unwrap().asr = None;
        save(&manager, &next);
        let after = on_disk(data.path());
        assert_eq!(after.selection(CapabilityKind::Asr), None);
        // The manager's cache agrees with the file.
        assert_eq!(manager.load_config().unwrap().active, after.active);
    }

    #[test]
    fn clearing_a_selection_in_the_background_matches_the_model_it_names() {
        let first = qwen(MESSAGE, json!({}));
        let first = with_model(first, QWEN, CapabilityKind::Asr, STREAMING);
        let (data, _resources, manager) = manager_with(&first);
        save(&manager, &first);
        let is = |id: &'static str| {
            move |config: &AppConfig| {
                config.selection(CapabilityKind::Asr) == Some(&ModelRef::new(QWEN, id))
            }
        };
        // Another model is in use: nothing changes.
        assert!(!manager
            .clear_selection_if(CapabilityKind::Asr, is(STREAMING))
            .unwrap());
        assert_eq!(
            manager
                .load_config()
                .unwrap()
                .selection(CapabilityKind::Asr),
            Some(&ModelRef::new(QWEN, MESSAGE))
        );
        // The model it names is the one in use: the selection is emptied.
        assert!(manager
            .clear_selection_if(CapabilityKind::Asr, is(MESSAGE))
            .unwrap());
        assert_eq!(
            manager
                .load_config()
                .unwrap()
                .selection(CapabilityKind::Asr),
            None
        );
        let restarted = ConfigManager::new(data.path(), data.path());
        let raw = restarted.get_editable_config().unwrap();
        assert_eq!(raw["active"]["asr"], Value::Null);
        // Nothing else was touched.
        assert_eq!(
            serde_json::to_value(&on_disk(data.path()).providers).unwrap(),
            serde_json::to_value(&first.providers).unwrap()
        );
        // With nothing selected there is nothing to clear.
        assert!(!manager
            .clear_selection_if(CapabilityKind::Asr, is(MESSAGE))
            .unwrap());
    }

    #[test]
    fn the_file_holds_format_2_and_only_what_the_user_chose() {
        let first = qwen(MESSAGE, json!({"max_sentence_silence": 400}));
        let first = with_credentials(first, QWEN, CredentialScope::Llm, json!({"url": ""}));
        let first = with_model(first, OPENROUTER, CapabilityKind::Llm, "vendor/llm");
        let (data, _resources, manager) = manager_with(&first);
        manager
            .save_config(&serde_norway::to_value(&first).unwrap())
            .unwrap();
        let text = fs::read_to_string(data.path().join("config.yaml")).unwrap();
        let raw: Value = serde_norway::from_str(&text).unwrap();
        assert_eq!(raw["config_version"], Value::from(CONFIG_VERSION));
        // The selections name a provider and a model.
        assert_eq!(raw["active"]["asr"]["provider"], Value::from(QWEN));
        assert_eq!(raw["active"]["asr"]["model_id"], Value::from(MESSAGE));
        // An empty address and an empty model list are written as they are.
        assert_eq!(
            raw["providers"][QWEN]["llm"]["credentials"]["url"],
            Value::from("")
        );
        assert_eq!(
            raw["providers"][OPENROUTER]["llm"]["models"][0]["id"],
            Value::from("vendor/llm")
        );
        // Catalog defaults are never copied into the file.
        assert!(text.contains("max_sentence_silence: 400"));
        assert!(!text.contains("vad_model"));
        assert!(!text.contains("near_meeting_16k"));
        assert!(!text.contains("wss://maas.qianwenaiapi.com"));
        assert!(text.contains("api_key: a-key"));
        // Nothing of the earlier format is written: `model_id` is the key of a
        // selection only, and a model entry has no request model of its own here.
        for gone in [
            "model_providers",
            "default_model",
            "custom_models",
            "url_base",
        ] {
            assert!(!text.contains(gone), "{gone} is still written");
        }
        assert!(raw["providers"][QWEN]["asr"]["models"][0]
            .get("model_id")
            .is_none());
        assert!(raw["active"].get("llm").is_none());
    }

    #[test]
    fn a_provider_removed_while_a_request_is_in_flight_is_not_restored_by_its_result() {
        // A polish begins against `first`. Before it ends, the page removes the
        // model. The result of the request must then write nothing.
        let first = with_params(
            with_model(
                with_credentials(
                    config(json!({})),
                    QWEN,
                    CredentialScope::Shared,
                    json!({"api_key": "a-key"}),
                ),
                QWEN,
                CapabilityKind::Llm,
                "m1",
            ),
            QWEN,
            CapabilityKind::Llm,
            "m1",
            json!({"temperature": 0.2}),
        );
        let (data, _resources, manager) = manager_with(&first);
        let before = fs::read(manager.config_path()).unwrap();
        let mut removed = first.clone();
        removed.providers.remove(QWEN);
        save(&manager, &removed);
        let after_removal = fs::read(manager.config_path()).unwrap();

        assert!(!test_detect(
            &manager,
            QWEN,
            "m1",
            None,
            Some(crate::llm::AutoReasoningStep::Low)
        )
        .unwrap());
        assert!(!test_remember(
            &manager,
            QWEN,
            "m1",
            None,
            "https://maas.qianwenaiapi.com/compatible-mode/v1",
            None,
            crate::llm::AutoReasoningStep::Low
        )
        .unwrap());
        assert_eq!(fs::read(manager.config_path()).unwrap(), after_removal);
        assert_ne!(after_removal, before);
        assert!(on_disk(data.path()).provider(QWEN).is_none());
    }

    #[test]
    fn a_save_and_a_background_write_do_not_lose_each_other() {
        let first = with_model(
            with_credentials(
                config(json!({})),
                QWEN,
                CredentialScope::Shared,
                json!({"api_key": "a-key"}),
            ),
            QWEN,
            CapabilityKind::Llm,
            "m1",
        );
        let (data, _resources, manager) = manager_with(&first);
        // Every write goes through one lock and starts from the file as it is.
        let steps = [
            crate::llm::AutoReasoningStep::On,
            crate::llm::AutoReasoningStep::Default,
            crate::llm::AutoReasoningStep::Low,
        ];
        std::thread::scope(|scope| {
            let page = || {
                for index in 0..40usize {
                    let mut raw = manager.get_editable_config().unwrap();
                    raw["app"]["theme"] =
                        Value::String(if index % 2 == 0 { "dark" } else { "light" }.into());
                    manager.save_config(&raw).unwrap();
                }
            };
            let detection = || {
                for step in steps {
                    test_detect(&manager, QWEN, "m1", None, Some(step)).unwrap();
                }
            };
            let (a, b) = (scope.spawn(page), scope.spawn(detection));
            a.join().unwrap();
            b.join().unwrap();
        });
        // The page's last write and the step the detection settled on are both on disk.
        let after = on_disk(data.path());
        assert!(["dark", "light"].contains(&after.app.theme.as_str()));
        let params = after.provider(QWEN).unwrap().llm.as_ref().unwrap().models()[0].llm_params();
        assert_eq!(params.auto_reasoning_effort, Some(steps[2]));
        // A save never carries a step the page may have written from a stale copy.
        let mut raw = manager.get_editable_config().unwrap();
        raw["providers"][QWEN]["llm"]["models"][0]["params"]["auto_reasoning_effort"] =
            Value::String("on".into());
        manager.save_config(&raw).unwrap();
        assert_eq!(
            on_disk(data.path())
                .provider(QWEN)
                .unwrap()
                .llm
                .as_ref()
                .unwrap()
                .models()[0]
                .llm_params()
                .auto_reasoning_effort,
            Some(steps[2])
        );
    }

    #[test]
    fn a_catalog_entry_is_only_the_model_of_the_same_provider_and_capability() {
        let (data, resources, manager) = manager_with(&AppConfig::default());
        // A polishing model with an id the catalog uses for recognition keeps
        // its own id and takes none of that entry's recognition defaults.
        let next = selecting(
            with_model(
                with_credentials(
                    config(json!({})),
                    QWEN,
                    CredentialScope::Shared,
                    json!({"api_key": "a-key"}),
                ),
                QWEN,
                CapabilityKind::Llm,
                STREAMING,
            ),
            QWEN,
            CapabilityKind::Llm,
            STREAMING,
        );
        save(&manager, &next);
        let loaded = on_disk(data.path());
        let catalog = crate::model::load_registry(&loaded, resources.path());
        let resolved = resolve(
            &loaded,
            &catalog,
            CapabilityKind::Llm,
            &ModelRef::new(QWEN, STREAMING),
        )
        .unwrap();
        assert_eq!(resolved.request_model(), STREAMING);
        assert!(resolved.catalog_entry().is_none());
        assert!(!resolved.params().contains_key("language_hints"));

        // A same-provider catalog entry that is not a recognition model cannot
        // be selected as one.
        let vad = selecting(
            with_model(
                config(json!({})),
                "local_asr",
                CapabilityKind::Asr,
                "silero-vad",
            ),
            "local_asr",
            CapabilityKind::Asr,
            "silero-vad",
        );
        let error = refused(&manager, &vad);
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        assert_eq!(
            error.params["field"],
            "providers.local_asr.asr.models.silero-vad"
        );
    }

    #[test]
    fn a_save_refuses_a_version_the_next_launch_would_reject() {
        let (_data, _resources, manager) = manager_with(&AppConfig::default());
        let before = fs::read(manager.config_path()).unwrap();
        for next in [
            json!({"config_version": 1, "app": {}, "providers": {}, "active": {"asr": null, "llm": null}}),
            json!({"app": {}, "providers": {}, "active": {"asr": null, "llm": null}}),
            json!({"config_version": 3, "app": {}, "providers": {}, "active": {"asr": null, "llm": null}}),
        ] {
            let next: Value = serde_norway::to_value(next).unwrap();
            let error = manager.save_config(&next).unwrap_err();
            assert_eq!(error.code, AppErrorCode::ConfigInvalid);
            assert_eq!(fs::read(manager.config_path()).unwrap(), before);
        }
        // The valid format is still saved.
        save(&manager, &config(json!({"app": {"theme": "dark"}})));
    }

    #[test]
    fn a_file_of_an_earlier_format_swapped_in_while_running_is_not_overwritten() {
        let first = with_model(
            with_credentials(
                config(json!({})),
                QWEN,
                CredentialScope::Shared,
                json!({"api_key": "a-key"}),
            ),
            QWEN,
            CapabilityKind::Llm,
            "m1",
        );
        let (_data, _resources, manager) = manager_with(&first);
        // Another process replaces the file with an older format.
        let old = "config_version: 1\napp:\n  theme: dark\n";
        fs::write(manager.config_path(), old).unwrap();
        let next = serde_norway::to_value(manager.load_config().unwrap()).unwrap();
        let error = manager.save_config(&next).unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        assert_eq!(
            fs::read_to_string(manager.config_path()).unwrap(),
            old,
            "the older file was left unchanged"
        );
        // A background write refuses it too.
        let error = manager.remember_polish_prompt("prompt-1").unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        assert_eq!(fs::read_to_string(manager.config_path()).unwrap(), old);
    }

    fn openrouter_selected(url: &str, request: &str) -> AppConfig {
        let model = "openrouter-vendor-model";
        let config = with_model(
            with_credentials(
                config(json!({})),
                OPENROUTER,
                CredentialScope::Shared,
                json!({"url": url, "api_key": "a-key"}),
            ),
            OPENROUTER,
            CapabilityKind::Asr,
            model,
        );
        selecting(
            with_request_model(config, OPENROUTER, CapabilityKind::Asr, model, request),
            OPENROUTER,
            CapabilityKind::Asr,
            model,
        )
    }

    fn selected_asr_ref(manager: &ConfigManager) -> Option<ModelRef> {
        manager
            .load_config()
            .unwrap()
            .selection(CapabilityKind::Asr)
            .cloned()
    }

    #[test]
    fn an_old_openrouter_listing_only_clears_the_selection_it_was_requested_for() {
        let model = "openrouter-vendor-model";
        // A saved base address with a trailing slash is normalized the same way
        // the request URL is, so a missing model still clears the selection.
        let first = openrouter_selected("https://openrouter.ai/api/v1/", "vendor/old");
        let (_data, _resources, manager) = manager_with(&first);
        let snapshot = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        assert_eq!(snapshot.url(), "https://openrouter.ai/api/v1");
        assert_eq!(snapshot.api_key(), "a-key");
        assert_eq!(snapshot.request_model(), Some("vendor/old"));
        assert!(manager
            .clear_openrouter_selection_if_unchanged(&snapshot, true)
            .unwrap());
        assert_eq!(selected_asr_ref(&manager), None);

        // Changing the address: the listing for A must not clear the selection at B.
        let first = openrouter_selected("https://openrouter.ai/api/v1", "vendor/old");
        let (_data, _resources, manager) = manager_with(&first);
        let snapshot = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        let mut moved = manager.load_config().unwrap();
        moved
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .credentials
            .insert(
                "url".into(),
                Value::String("https://relay.example/v1".into()),
            );
        save(&manager, &moved);
        assert!(!manager
            .clear_openrouter_selection_if_unchanged(&snapshot, true)
            .unwrap());
        assert_eq!(
            selected_asr_ref(&manager),
            Some(ModelRef::new(OPENROUTER, model))
        );

        // Changing only the request model: the old listing does not clear it either.
        let first = openrouter_selected("https://openrouter.ai/api/v1", "vendor/old");
        let (_data, _resources, manager) = manager_with(&first);
        let snapshot = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        let mut changed = manager.load_config().unwrap();
        changed
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .asr
            .as_mut()
            .unwrap()
            .models
            .as_mut()
            .unwrap()[0]
            .request_model = Some("vendor/new".into());
        save(&manager, &changed);
        assert!(!manager
            .clear_openrouter_selection_if_unchanged(&snapshot, true)
            .unwrap());
        assert!(selected_asr_ref(&manager).is_some());

        // Removing the entry and adding the same id, request and address again,
        // then selecting it: the old listing belongs to the first entry.
        let first = openrouter_selected("https://openrouter.ai/api/v1", "vendor/old");
        let (_data, _resources, manager) = manager_with(&first);
        let snapshot = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        let mut removed = manager.load_config().unwrap();
        removed
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .asr
            .as_mut()
            .unwrap()
            .models = Some(vec![]);
        save(&manager, &removed);
        let mut readded = removed;
        readded
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .asr
            .as_mut()
            .unwrap()
            .models = Some(vec![ModelEntry {
            id: model.into(),
            request_model: Some("vendor/old".into()),
            ..Default::default()
        }]);
        readded
            .active
            .set(CapabilityKind::Asr, Some(ModelRef::new(OPENROUTER, model)));
        save(&manager, &readded);
        assert!(!manager
            .clear_openrouter_selection_if_unchanged(&snapshot, true)
            .unwrap());
        assert_eq!(
            selected_asr_ref(&manager),
            Some(ModelRef::new(OPENROUTER, model))
        );
        // A new listing requested now does clear it.
        let current = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        assert!(manager
            .clear_openrouter_selection_if_unchanged(&current, true)
            .unwrap());
        assert_eq!(selected_asr_ref(&manager), None);

        // Changing the API key: the old listing was made for the old key and
        // does not clear the selection now.
        let first = openrouter_selected("https://openrouter.ai/api/v1", "vendor/old");
        let (_data, _resources, manager) = manager_with(&first);
        let snapshot = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        let mut rekeyed = manager.load_config().unwrap();
        rekeyed
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .credentials
            .insert("api_key".into(), Value::String("another-key".into()));
        save(&manager, &rekeyed);
        assert!(!manager
            .clear_openrouter_selection_if_unchanged(&snapshot, true)
            .unwrap());
        assert_eq!(
            selected_asr_ref(&manager),
            Some(ModelRef::new(OPENROUTER, model))
        );
        // A listing requested with the new key does clear it.
        let current = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        assert_eq!(current.api_key(), "another-key");
        assert!(manager
            .clear_openrouter_selection_if_unchanged(&current, true)
            .unwrap());
        assert_eq!(selected_asr_ref(&manager), None);

        // Clearing the selection and selecting the same model again is a new
        // selection generation: the old listing must not clear it.
        let first = openrouter_selected("https://openrouter.ai/api/v1", "vendor/old");
        let (_data, _resources, manager) = manager_with(&first);
        let snapshot = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        let mut cleared = manager.load_config().unwrap();
        cleared.active.set(CapabilityKind::Asr, None);
        save(&manager, &cleared);
        let mut reselected = cleared;
        reselected
            .active
            .set(CapabilityKind::Asr, Some(ModelRef::new(OPENROUTER, model)));
        save(&manager, &reselected);
        assert!(!manager
            .clear_openrouter_selection_if_unchanged(&snapshot, true)
            .unwrap());
        assert_eq!(
            selected_asr_ref(&manager),
            Some(ModelRef::new(OPENROUTER, model))
        );
        let current = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        assert!(manager
            .clear_openrouter_selection_if_unchanged(&current, true)
            .unwrap());
        assert_eq!(selected_asr_ref(&manager), None);
    }

    #[test]
    fn a_reasoning_result_for_a_removed_and_readded_model_is_dropped() {
        let first = with_credentials(
            with_model(config(json!({})), QWEN, CapabilityKind::Llm, "m1"),
            QWEN,
            CredentialScope::Shared,
            json!({"api_key": "k"}),
        );
        let (_data, _resources, manager) = manager_with(&first);
        let base_url = "https://maas.qianwenaiapi.com/compatible-mode/v1";
        let old = manager
            .model_revision(CapabilityKind::Llm, QWEN, "m1")
            .unwrap();
        let mut removed = manager.load_config().unwrap();
        removed
            .providers
            .get_mut(QWEN)
            .unwrap()
            .llm
            .as_mut()
            .unwrap()
            .models = Some(vec![]);
        save(&manager, &removed);
        let mut readded = removed;
        readded
            .providers
            .get_mut(QWEN)
            .unwrap()
            .llm
            .as_mut()
            .unwrap()
            .models = Some(vec![ModelEntry {
            id: "m1".into(),
            ..Default::default()
        }]);
        save(&manager, &readded);
        let new = manager
            .model_revision(CapabilityKind::Llm, QWEN, "m1")
            .unwrap();
        assert_ne!(new, old, "the added entry has its own lifecycle");

        let old_request = ReasoningRequest {
            provider: QWEN.into(),
            entry_id: "m1".into(),
            request_model: None,
            base_url: base_url.into(),
            expected: None,
            revision: old,
            from_catalog: false,
            credential_revision: None,
        };
        // The automatic polish that began for the old entry cannot write its step.
        assert!(!manager
            .record_reasoning_step(&old_request, Some(crate::llm::AutoReasoningStep::Low))
            .unwrap());
        // The settings page detection that began for the old entry cannot either,
        // even with the same request, address and initial step.
        assert!(!manager
            .record_reasoning_step(&old_request, Some(crate::llm::AutoReasoningStep::On))
            .unwrap());
        let params = manager.load_config().unwrap();
        assert_eq!(
            params
                .provider(QWEN)
                .unwrap()
                .llm
                .as_ref()
                .unwrap()
                .models()[0]
                .llm_params()
                .auto_reasoning_effort,
            None
        );

        let new_request = ReasoningRequest {
            provider: QWEN.into(),
            entry_id: "m1".into(),
            request_model: None,
            base_url: base_url.into(),
            expected: None,
            revision: new,
            from_catalog: false,
            credential_revision: None,
        };
        // A result for the new entry is recorded under its own token.
        assert!(manager
            .record_reasoning_step(&new_request, Some(crate::llm::AutoReasoningStep::On))
            .unwrap());
        // The same path checks the endpoint and the initial step.
        let wrong_endpoint = ReasoningRequest {
            base_url: "https://other.example/v1".into(),
            expected: Some(crate::llm::AutoReasoningStep::On),
            ..new_request.clone()
        };
        assert!(!manager
            .record_reasoning_step(&wrong_endpoint, Some(crate::llm::AutoReasoningStep::Low))
            .unwrap());
        assert!(!manager
            .record_reasoning_step(&new_request, Some(crate::llm::AutoReasoningStep::Low))
            .unwrap());
        let next_request = ReasoningRequest {
            expected: Some(crate::llm::AutoReasoningStep::On),
            ..new_request
        };
        assert!(manager
            .record_reasoning_step(&next_request, Some(crate::llm::AutoReasoningStep::Low))
            .unwrap());
    }

    #[test]
    fn deleting_an_offline_asr_model_keeps_files_and_config_together() {
        const LOCAL: &str = "local_asr";
        const OFFLINE: &str = "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8";
        let config = selecting(
            with_model(config(json!({})), LOCAL, CapabilityKind::Asr, OFFLINE),
            LOCAL,
            CapabilityKind::Asr,
            OFFLINE,
        );
        let (data, resources, manager) = manager_with(&config);
        let models = data.path().join("models");
        let live = models.join(OFFLINE);
        fs::create_dir_all(&live).unwrap();
        fs::write(live.join("model.onnx"), "weights").unwrap();
        // Shared base models live next to the ASR model and are never removed.
        let vad = models.join("silero-vad");
        fs::create_dir_all(&vad).unwrap();
        fs::write(vad.join("silero.onnx"), "vad").unwrap();
        let punctuation = "sherpa-onnx-punct-ct-transformer-zh-en-vocab272727-2024-04-12";
        let punct = models.join(punctuation);
        fs::create_dir_all(&punct).unwrap();
        fs::write(punct.join("model.onnx"), "punct").unwrap();

        // Only this provider's offline recognition model can be deleted through here.
        for (provider, model) in [
            (LOCAL, "silero-vad"),
            (QWEN, OFFLINE),
            (LOCAL, "../silero-vad"),
            (LOCAL, punctuation),
        ] {
            let error = manager.delete_local_asr_model(provider, model).unwrap_err();
            assert_eq!(
                error.code,
                AppErrorCode::ModelNotInRegistry,
                "{provider}/{model}"
            );
        }
        assert!(live.exists() && vad.exists() && punct.exists());

        // A config save that fails puts the directory back and leaves the
        // config, cache and selection as they were.
        let before_file = fs::read(manager.config_path()).unwrap();
        let staging = crate::model::StagedModelDeletion::staging_path(data.path(), OFFLINE);
        let blocker = data.path().join("config.yaml.tmp");
        fs::create_dir_all(&blocker).unwrap();
        let error = manager.delete_local_asr_model(LOCAL, OFFLINE).unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigIoWrite);
        assert!(
            live.join("model.onnx").exists(),
            "the model directory was restored"
        );
        assert!(!staging.exists());
        assert_eq!(fs::read(manager.config_path()).unwrap(), before_file);
        assert!(manager
            .load_config()
            .unwrap()
            .provider(LOCAL)
            .unwrap()
            .asr
            .as_ref()
            .unwrap()
            .model(OFFLINE)
            .is_some());
        assert_eq!(
            manager
                .load_config()
                .unwrap()
                .selection(CapabilityKind::Asr),
            Some(&ModelRef::new(LOCAL, OFFLINE))
        );

        // Once saving can work, the retry commits both the config and the files.
        fs::remove_dir_all(&blocker).unwrap();
        manager.delete_local_asr_model(LOCAL, OFFLINE).unwrap();
        assert!(!live.exists() && !staging.exists());
        assert!(vad.join("silero.onnx").exists());
        assert!(punct.join("model.onnx").exists());
        let saved = manager.load_config().unwrap();
        assert!(saved
            .provider(LOCAL)
            .unwrap()
            .asr
            .as_ref()
            .unwrap()
            .model(OFFLINE)
            .is_none());
        assert_eq!(saved.selection(CapabilityKind::Asr), None);
        let restarted = ConfigManager::new(data.path(), resources.path());
        let reloaded = restarted.load_config().unwrap();
        assert!(reloaded
            .provider(LOCAL)
            .unwrap()
            .asr
            .as_ref()
            .unwrap()
            .model(OFFLINE)
            .is_none());
        assert_eq!(reloaded.selection(CapabilityKind::Asr), None);
    }

    #[test]
    fn an_interrupted_offline_deletion_is_completed_on_retry() {
        const LOCAL: &str = "local_asr";
        const OFFLINE: &str = "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8";
        let config = selecting(
            with_model(config(json!({})), LOCAL, CapabilityKind::Asr, OFFLINE),
            LOCAL,
            CapabilityKind::Asr,
            OFFLINE,
        );
        let (data, _resources, manager) = manager_with(&config);
        let live = data.path().join("models").join(OFFLINE);
        fs::create_dir_all(&live).unwrap();
        fs::write(live.join("model.onnx"), "weights").unwrap();
        // The previous attempt stopped after moving the files aside, before
        // the config save.
        let staging = crate::model::StagedModelDeletion::staging_path(data.path(), OFFLINE);
        fs::rename(&live, &staging).unwrap();

        manager.delete_local_asr_model(LOCAL, OFFLINE).unwrap();
        assert!(!live.exists() && !staging.exists());
        // If the app stopped after committing the config save and before
        // dropping the staged files, calling again finishes that cleanup.
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("model.onnx"), "weights").unwrap();
        manager.delete_local_asr_model(LOCAL, OFFLINE).unwrap();
        assert!(!live.exists() && !staging.exists());
        let saved = manager.load_config().unwrap();
        assert!(saved
            .provider(LOCAL)
            .unwrap()
            .asr
            .as_ref()
            .unwrap()
            .model(OFFLINE)
            .is_none());
        assert_eq!(saved.selection(CapabilityKind::Asr), None);
    }

    #[test]
    fn a_stale_whole_config_save_reports_a_conflict_and_replays_on_the_current_file() {
        let initial = openrouter_selected("https://openrouter.ai/api/v1", "vendor/old");
        let (_data, _resources, manager) = manager_with(&initial);
        let base = manager.config_revision();
        let snapshot = manager.openrouter_listing_snapshot(OPENROUTER).unwrap();
        assert!(manager
            .clear_openrouter_selection_if_unchanged(&snapshot, true)
            .unwrap());
        let cleared_revision = manager.config_revision();
        assert_ne!(base, cleared_revision);

        let mut stale = initial.clone();
        stale.app.theme = "dark".to_string();
        let outcome = manager
            .save_config_if_revision(&serde_norway::to_value(&stale).unwrap(), Some(base))
            .unwrap();
        let SaveConfigOutcome::Conflict { config, revision } = outcome else {
            panic!("the stale save must conflict");
        };
        assert_eq!(revision, cleared_revision);
        let latest: AppConfig = serde_norway::from_value(config).unwrap();
        assert_eq!(latest.selection(CapabilityKind::Asr), None);
        assert_ne!(latest.app.theme, "dark");

        // The page rebuilds the theme change on the current empty selection.
        let mut themed = latest;
        themed.app.theme = "dark".to_string();
        let outcome = manager
            .save_config_if_revision(
                &serde_norway::to_value(&themed).unwrap(),
                Some(cleared_revision),
            )
            .unwrap();
        let SaveConfigOutcome::Saved(saved_revision) = outcome else {
            panic!("the replayed save should succeed");
        };
        let saved = manager.load_config().unwrap();
        assert_eq!(saved.app.theme, "dark");
        assert_eq!(saved.selection(CapabilityKind::Asr), None);

        // An explicit new selection built on the fresh config is kept too.
        let mut selected = saved;
        selected.active.set(
            CapabilityKind::Asr,
            Some(ModelRef::new(OPENROUTER, "openrouter-vendor-model")),
        );
        let outcome = manager
            .save_config_if_revision(
                &serde_norway::to_value(&selected).unwrap(),
                Some(saved_revision),
            )
            .unwrap();
        assert!(matches!(outcome, SaveConfigOutcome::Saved(_)));
        assert_eq!(
            manager
                .load_config()
                .unwrap()
                .selection(CapabilityKind::Asr),
            Some(&ModelRef::new(OPENROUTER, "openrouter-vendor-model"))
        );
    }

    #[test]
    fn llm_listing_source_revisions_change_with_url_and_key_without_exposing_the_key() {
        let first = openrouter_selected("https://a.example/v1", "vendor/old");
        let (_data, _resources, manager) = manager_with(&first);
        let snapshot = manager.llm_listing_snapshot(OPENROUTER).unwrap();
        assert_eq!(snapshot.url(), "https://a.example/v1");
        let token = snapshot.credential_revision().unwrap();
        let source = snapshot.source_json();
        assert_eq!(source["url"], "https://a.example/v1");
        assert_eq!(source["credentialRevision"], token);
        assert_eq!(source["configRevision"], snapshot.config_revision());
        assert!(!source.to_string().contains("a-key"));
        let rendered = manager.credential_revisions().to_string();
        assert!(rendered.contains("llm:openrouter"));
        assert!(!rendered.contains("a-key"));
        assert!(!rendered.contains("https://a.example"));

        let mut moved = manager.load_config().unwrap();
        moved
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .credentials
            .insert("url".into(), Value::String("https://b.example/v1".into()));
        save(&manager, &moved);
        let moved_snapshot = manager.llm_listing_snapshot(OPENROUTER).unwrap();
        assert_eq!(moved_snapshot.url(), "https://b.example/v1");
        let moved_token = moved_snapshot.credential_revision().unwrap();
        assert_ne!(moved_token, token);

        let mut rekeyed = moved;
        rekeyed
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .credentials
            .insert("api_key".into(), Value::String("b-key".into()));
        save(&manager, &rekeyed);
        let rekeyed_snapshot = manager.llm_listing_snapshot(OPENROUTER).unwrap();
        let rekeyed_token = rekeyed_snapshot.credential_revision().unwrap();
        assert_ne!(rekeyed_token, moved_token);
        let rendered = manager.credential_revisions().to_string();
        assert!(!rendered.contains("b-key"));

        let mut other_setting = manager.load_config().unwrap();
        other_setting.app.theme = "dark".to_string();
        save(&manager, &other_setting);
        let unchanged = manager.llm_listing_snapshot(OPENROUTER).unwrap();
        assert_eq!(unchanged.credential_revision(), Some(rekeyed_token));
    }

    #[test]
    fn catalog_reasoning_source_cannot_write_after_a_same_url_key_change() {
        use crate::llm::AutoReasoningStep::{Low, On};
        let model = "vendor/model";
        let initial = with_model(
            with_credentials(
                config(json!({})),
                OPENROUTER,
                CredentialScope::Shared,
                json!({"api_key": "a-key"}),
            ),
            OPENROUTER,
            CapabilityKind::Llm,
            model,
        );
        let (_data, _resources, manager) = manager_with(&initial);
        let first = manager.llm_listing_snapshot(OPENROUTER).unwrap();
        let base_url = first.url().to_string();
        let token_a = first.credential_revision().unwrap();
        let revision = manager
            .model_revision(CapabilityKind::Llm, OPENROUTER, model)
            .unwrap();

        // Change only the key at the same address.
        let mut rekeyed = manager.load_config().unwrap();
        rekeyed
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .credentials
            .insert("api_key".into(), Value::String("b-key".into()));
        save(&manager, &rekeyed);
        let token_b = manager
            .llm_listing_snapshot(OPENROUTER)
            .unwrap()
            .credential_revision()
            .unwrap();
        assert_ne!(token_a, token_b);

        let request = |expected: Option<AutoReasoningStep>,
                       token: Option<u64>,
                       from_catalog: bool| ReasoningRequest {
            provider: OPENROUTER.into(),
            entry_id: model.into(),
            request_model: None,
            base_url: base_url.clone(),
            expected,
            revision,
            from_catalog,
            credential_revision: token,
        };

        // The old catalog source and a catalog result without its source are
        // both skipped; nothing reaches the new key's config.
        assert!(!manager
            .record_reasoning_step(&request(None, Some(token_a), true), Some(Low))
            .unwrap());
        assert!(!manager
            .record_reasoning_step(&request(None, None, true), Some(Low))
            .unwrap());
        assert_eq!(
            stored_auto_step_of(&manager, OPENROUTER, model),
            None,
            "a stale catalog result changed the saved step"
        );

        // The new source for the same key can still record normally.
        assert!(manager
            .record_reasoning_step(&request(None, Some(token_b), true), Some(Low))
            .unwrap());
        assert_eq!(stored_auto_step_of(&manager, OPENROUTER, model), Some(Low));
        let mut themed = manager.load_config().unwrap();
        themed.app.theme = "dark".into();
        save(&manager, &themed);
        let token_after_theme = manager
            .llm_listing_snapshot(OPENROUTER)
            .unwrap()
            .credential_revision()
            .unwrap();
        assert_eq!(token_after_theme, token_b);
        assert!(manager
            .record_reasoning_step(&request(Some(Low), Some(token_after_theme), true), Some(On))
            .unwrap());
        assert_eq!(stored_auto_step_of(&manager, OPENROUTER, model), Some(On));

        // A later change to yet another key rejects the old token again.
        let mut third = manager.load_config().unwrap();
        third
            .providers
            .get_mut(OPENROUTER)
            .unwrap()
            .credentials
            .insert("api_key".into(), Value::String("c-key".into()));
        save(&manager, &third);
        assert!(!manager
            .record_reasoning_step(&request(Some(On), Some(token_b), true), Some(Low))
            .unwrap());
        assert_eq!(stored_auto_step_of(&manager, OPENROUTER, model), Some(On));

        // An unrelated live probe has no catalog source and keeps working.
        assert!(manager
            .record_reasoning_step(&request(Some(On), None, false), Some(Low))
            .unwrap());
        assert_eq!(stored_auto_step_of(&manager, OPENROUTER, model), Some(Low));
    }

    const OFFLINE_ASR: &str = "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8";

    fn write_model_files(data: &Path, model_id: &str, marker: &str) -> std::path::PathBuf {
        let registry = fixtures::registry();
        let entry = registry.model(model_id).expect("offline model in catalog");
        let dir = crate::model::model_path(data, model_id);
        fs::create_dir_all(&dir).unwrap();
        if entry.model_files.is_empty() {
            fs::write(dir.join("model.onnx"), marker).unwrap();
        } else {
            for file in entry.model_files.values() {
                if let Some(parent) = dir.join(file).parent() {
                    fs::create_dir_all(parent).unwrap();
                }
                fs::write(dir.join(file), marker).unwrap();
            }
        }
        dir
    }

    fn local_offline_config() -> AppConfig {
        selecting(
            with_model(
                config(json!({})),
                "local_asr",
                CapabilityKind::Asr,
                OFFLINE_ASR,
            ),
            "local_asr",
            CapabilityKind::Asr,
            OFFLINE_ASR,
        )
    }

    #[test]
    fn startup_restores_an_interrupted_delete_before_the_config_commit() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            data.path().join("config.yaml"),
            to_yaml(&local_offline_config()),
        )
        .unwrap();
        let live = write_model_files(data.path(), OFFLINE_ASR, "weights");
        let staging = crate::model::StagedModelDeletion::staging_path(data.path(), OFFLINE_ASR);
        fs::rename(&live, &staging).unwrap();
        assert!(!live.exists() && staging.exists());

        // The real initialization entry point reconciles the staged directory.
        let manager = ConfigManager::new(data.path(), resources.path());
        assert!(
            live.exists(),
            "staged files were restored to the live directory"
        );
        assert!(!staging.exists());
        let loaded = manager.load_config().unwrap();
        assert!(loaded
            .provider("local_asr")
            .unwrap()
            .asr
            .as_ref()
            .unwrap()
            .model(OFFLINE_ASR)
            .is_some());
        assert_eq!(
            loaded.selection(CapabilityKind::Asr),
            Some(&ModelRef::new("local_asr", OFFLINE_ASR))
        );
        let registry = fixtures::registry();
        assert!(crate::model::get_downloaded_models(data.path(), &registry)
            .contains(&OFFLINE_ASR.to_string()));
    }

    #[test]
    fn startup_cleans_an_interrupted_delete_after_the_config_commit() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(data.path().join("config.yaml"), to_yaml(&config(json!({})))).unwrap();
        let staging = crate::model::StagedModelDeletion::staging_path(data.path(), OFFLINE_ASR);
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("model.onnx"), "weights").unwrap();

        let manager = ConfigManager::new(data.path(), resources.path());
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);
        assert!(!staging.exists(), "committed deletion leftover was removed");
        assert!(!live.exists(), "it was not restored");
        let loaded = manager.load_config().unwrap();
        assert!(loaded
            .provider("local_asr")
            .and_then(|provider| provider.asr.as_ref())
            .and_then(|asr| asr.model(OFFLINE_ASR))
            .is_none());
        assert_eq!(loaded.selection(CapabilityKind::Asr), None);
    }

    #[test]
    fn the_first_scan_reports_conflicts_protects_them_and_retries_after_resolution() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            data.path().join("config.yaml"),
            to_yaml(&local_offline_config()),
        )
        .unwrap();
        let live = write_model_files(data.path(), OFFLINE_ASR, "fresh");
        let staging = crate::model::StagedModelDeletion::staging_path(data.path(), OFFLINE_ASR);
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("old.onnx"), "staged").unwrap();

        // Non-model or shared-model leftovers are outside this operation.
        let shared = [
            ("silero-vad", "shared-vad"),
            (
                "sherpa-onnx-punct-ct-transformer-zh-en-vocab272727-2024-04-12",
                "shared-punct",
            ),
            ("not-a-model", "unknown"),
        ];
        let mut leftovers = Vec::new();
        for (id, payload) in shared {
            let dir = crate::model::StagedModelDeletion::staging_path(data.path(), id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("keep.onnx"), payload).unwrap();
            leftovers.push((dir, payload));
        }
        let staged_file =
            crate::model::StagedModelDeletion::staging_path(data.path(), "file-leftover");
        fs::write(&staged_file, "not a directory").unwrap();

        // Startup leaves the conflict untouched and does not delete unrelated files.
        let manager = ConfigManager::new(data.path(), resources.path());
        assert!(live
            .join(
                fixtures::registry()
                    .model(OFFLINE_ASR)
                    .unwrap()
                    .model_files
                    .values()
                    .next()
                    .map(String::as_str)
                    .unwrap_or("model.onnx")
            )
            .exists());
        assert!(staging.join("old.onnx").exists());
        for (dir, payload) in &leftovers {
            assert_eq!(fs::read_to_string(dir.join("keep.onnx")).unwrap(), *payload);
        }
        assert_eq!(fs::read_to_string(&staged_file).unwrap(), "not a directory");

        // The first scan (the command's scan entry) reports the conflict and can retry.
        let issues = manager.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].model_id, OFFLINE_ASR);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        assert!(staging.exists() && live.exists());

        // After the conflict is resolved, the next scan restores the staged files.
        fs::remove_dir_all(&live).unwrap();
        assert!(manager.reconcile_staged_deletions().is_empty());
        assert!(live.exists() && !staging.exists());
        assert_eq!(fs::read_to_string(live.join("old.onnx")).unwrap(), "staged");
        for (dir, payload) in &leftovers {
            assert_eq!(fs::read_to_string(dir.join("keep.onnx")).unwrap(), *payload);
        }
    }

    fn write_staged_weight(data: &Path, model_id: &str) -> PathBuf {
        let staging = crate::model::StagedModelDeletion::staging_path(data, model_id);
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("weights.onnx"), "recoverable").unwrap();
        staging
    }

    #[test]
    fn startup_and_scan_keep_staged_files_when_the_config_is_missing() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            resources.path().join("config.yaml.example"),
            include_str!("../../../config.yaml.example"),
        )
        .unwrap();
        let staging = write_staged_weight(data.path(), OFFLINE_ASR);
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);

        // Missing config with staged files: startup leaves the config missing
        // rather than synthesizing a template that could decide a deletion.
        let manager = ConfigManager::new(data.path(), resources.path());
        assert!(!data.path().join("config.yaml").exists());
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );
        assert!(!live.exists());

        // The first scan reports the unresolved recovery instead of deleting.
        let issues = manager.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].model_id, OFFLINE_ASR);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );

        // Once a real config names the model, the next scan restores the files.
        fs::write(manager.config_path(), to_yaml(&local_offline_config())).unwrap();
        assert!(manager.reconcile_staged_deletions().is_empty());
        assert!(!staging.exists());
        assert_eq!(
            fs::read_to_string(live.join("weights.onnx")).unwrap(),
            "recoverable"
        );
    }

    #[test]
    fn missing_config_with_staged_files_is_not_seeded_with_a_template_across_restarts() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            resources.path().join("config.yaml.example"),
            include_str!("../../../config.yaml.example"),
        )
        .unwrap();
        let staging = write_staged_weight(data.path(), OFFLINE_ASR);
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);
        let config_path = data.path().join("config.yaml");

        // With staged files waiting for a trustworthy config, the missing file
        // must not be replaced by a synthetic template.
        let first = ConfigManager::new(data.path(), resources.path());
        assert!(!config_path.exists());
        let issues = first.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );

        // A second launch still sees the missing config, not a template that
        // could erase the staged directory.
        let second = ConfigManager::new(data.path(), resources.path());
        assert!(!config_path.exists());
        let issues = second.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );
        assert!(!live.exists());
    }

    /// A data directory whose config is missing while the only copy of a
    /// model's files is staged, with the bundled template available.
    fn data_with_staged_files_and_template(
    ) -> (tempfile::TempDir, tempfile::TempDir, PathBuf, PathBuf) {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            resources.path().join("config.yaml.example"),
            include_str!("../../../config.yaml.example"),
        )
        .unwrap();
        let staging = write_staged_weight(data.path(), OFFLINE_ASR);
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);
        (data, resources, staging, live)
    }

    fn assert_staged_weight_is_the_only_copy(staging: &Path, live: &Path) {
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );
        assert!(!live.exists());
    }

    #[test]
    fn no_write_replaces_a_missing_config_while_staged_files_wait() {
        let (data, resources, staging, live) = data_with_staged_files_and_template();
        let config_path = data.path().join("config.yaml");

        let manager = ConfigManager::new(data.path(), resources.path());
        assert!(!config_path.exists());
        let mut themed = manager.load_config().unwrap();
        themed.app.theme = "dark".to_string();
        let themed = serde_norway::to_value(&themed).unwrap();

        // The decision comes before anything reaches the disk: a write that
        // could not have landed is still refused for the real reason.
        let blocker = data.path().join("config.yaml.tmp");
        fs::create_dir_all(&blocker).unwrap();
        let error = manager.save_config(&themed).unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigIoRead);
        fs::remove_dir(&blocker).unwrap();
        // Both save entries and a background writer refuse to create a config
        // in place of the lost one.
        let error = manager
            .save_config_if_revision(&themed, None)
            .err()
            .expect("a save that would create the config is refused");
        assert_eq!(error.code, AppErrorCode::ConfigIoRead);
        let error = manager.remember_polish_prompt("a-prompt").unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigIoRead);
        assert!(!config_path.exists());
        assert!(!blocker.exists());
        assert_staged_weight_is_the_only_copy(&staging, &live);

        // The scan reports a recovery to retry, and the settings data stays
        // unreadable, so the settings page keeps offering its retry.
        let issues = manager.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].model_id, OFFLINE_ASR);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        let error = manager
            .settings_snapshot()
            .err()
            .expect("the settings data stays unreadable while the config is missing");
        assert_eq!(error.code, AppErrorCode::ConfigIoRead);

        // Nothing was left for the next launch to mistake for a real config.
        let restarted = ConfigManager::new(data.path(), resources.path());
        assert!(!config_path.exists());
        let issues = restarted.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        assert_staged_weight_is_the_only_copy(&staging, &live);

        // A real config naming the model ends the wait through the normal
        // entry, and saves work again.
        fs::write(&config_path, to_yaml(&local_offline_config())).unwrap();
        assert!(restarted.reconcile_staged_deletions().is_empty());
        assert!(!staging.exists());
        assert_eq!(
            fs::read_to_string(live.join("weights.onnx")).unwrap(),
            "recoverable"
        );
        let mut next = on_disk(data.path());
        next.app.theme = "dark".to_string();
        restarted
            .save_config(&serde_norway::to_value(&next).unwrap())
            .unwrap();
        assert_eq!(on_disk(data.path()).app.theme, "dark");
    }

    #[test]
    fn a_config_lost_after_startup_is_not_recreated_while_staged_files_wait() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(data.path().join("config.yaml"), to_yaml(&config(json!({})))).unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let mut next = manager.load_config().unwrap();
        next.app.theme = "dark".to_string();
        let next = serde_norway::to_value(&next).unwrap();

        // The wait begins while the app runs: what protects the files is read
        // from the disk by the write itself, not remembered at startup.
        fs::remove_file(manager.config_path()).unwrap();
        let staging = write_staged_weight(data.path(), OFFLINE_ASR);
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);
        let error = manager.save_config(&next).unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigIoRead);
        assert!(!manager.config_path().exists());
        let issues = manager.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        assert_staged_weight_is_the_only_copy(&staging, &live);
    }

    #[test]
    fn an_uninspectable_models_directory_keeps_a_missing_config_from_being_created() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            resources.path().join("config.yaml.example"),
            include_str!("../../../config.yaml.example"),
        )
        .unwrap();
        let config_path = data.path().join("config.yaml");

        // Nothing can say whether files are staged: that is not "none".
        fs::write(data.path().join("models"), "not a directory").unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        assert!(!config_path.exists());
        let mut themed = manager.load_config().unwrap();
        themed.app.theme = "dark".to_string();
        let error = manager
            .save_config(&serde_norway::to_value(&themed).unwrap())
            .unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigIoRead);
        assert!(!config_path.exists());

        // Once the models directory can be inspected and holds nothing staged,
        // the next launch seeds the template for a fresh install as usual.
        fs::remove_file(data.path().join("models")).unwrap();
        fs::create_dir(data.path().join("models")).unwrap();
        let fresh = ConfigManager::new(data.path(), resources.path());
        assert!(config_path.exists());
        assert_eq!(fresh.get_editable_config().unwrap()["config_version"], 2);
    }

    #[test]
    fn a_config_that_cannot_be_read_as_a_whole_is_not_replaced_while_staged_files_wait() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let config_path = data.path().join("config.yaml");
        let broken = "config_version: 2\napp: {}\nproviders: broken\n";
        fs::write(&config_path, broken).unwrap();
        let staging = write_staged_weight(data.path(), OFFLINE_ASR);
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);

        let manager = ConfigManager::new(data.path(), resources.path());
        assert_eq!(manager.reconcile_staged_deletions().len(), 1);

        // What the page sends when a provider is added: the config it loaded
        // with the unreadable `providers` rebuilt. It would not name the model.
        let mut added = manager.get_editable_config().unwrap();
        added["providers"] = serde_norway::to_value(json!({"openrouter": {}})).unwrap();
        let error = manager
            .save_config_if_revision(&added, None)
            .err()
            .expect("a save over a config that cannot be read as a whole is refused");
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        // A background writer gets past its own read and meets the same check.
        let error = manager.remember_polish_prompt("a-prompt").unwrap_err();
        assert_eq!(error.code, AppErrorCode::ConfigInvalid);
        assert_eq!(fs::read_to_string(&config_path).unwrap(), broken);
        assert_staged_weight_is_the_only_copy(&staging, &live);

        // The scan and the next launch still report the recovery to retry.
        assert_eq!(manager.reconcile_staged_deletions().len(), 1);
        let restarted = ConfigManager::new(data.path(), resources.path());
        assert_eq!(restarted.reconcile_staged_deletions().len(), 1);
        assert_eq!(fs::read_to_string(&config_path).unwrap(), broken);
        assert_staged_weight_is_the_only_copy(&staging, &live);

        // A real config ends the wait: the scan restores the files, and the
        // same save built on that config goes through.
        fs::write(&config_path, to_yaml(&local_offline_config())).unwrap();
        assert!(restarted.reconcile_staged_deletions().is_empty());
        assert!(live.join("weights.onnx").exists());
        let mut added = restarted.get_editable_config().unwrap();
        added["providers"] = serde_norway::to_value(json!({"openrouter": {}})).unwrap();
        let outcome = restarted.save_config_if_revision(&added, None).unwrap();
        assert!(matches!(outcome, SaveConfigOutcome::Saved(_)));
        assert!(on_disk(data.path()).provider("openrouter").is_some());
    }

    #[test]
    fn a_config_that_cannot_be_read_as_a_whole_can_be_replaced_when_nothing_is_staged() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            data.path().join("config.yaml"),
            "config_version: 2\napp: {}\nproviders: broken\n",
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        let mut added = manager.get_editable_config().unwrap();
        added["providers"] = serde_norway::to_value(json!({"openrouter": {}})).unwrap();
        let outcome = manager.save_config_if_revision(&added, None).unwrap();
        assert!(matches!(outcome, SaveConfigOutcome::Saved(_)));
        assert!(on_disk(data.path()).provider("openrouter").is_some());
    }

    #[test]
    fn fresh_install_without_staged_files_still_seeds_the_template() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            resources.path().join("config.yaml.example"),
            include_str!("../../../config.yaml.example"),
        )
        .unwrap();
        // Leftovers recovery does not handle are not a staged model: a shared
        // base model, an unknown id, and a file where a model's directory
        // would be.
        for id in ["silero-vad", "not-a-model"] {
            let dir = crate::model::StagedModelDeletion::staging_path(data.path(), id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("keep.onnx"), id).unwrap();
        }
        fs::write(
            crate::model::StagedModelDeletion::staging_path(data.path(), OFFLINE_ASR),
            "not a directory",
        )
        .unwrap();
        let config_path = data.path().join("config.yaml");

        let manager = ConfigManager::new(data.path(), resources.path());
        assert!(config_path.exists());
        let raw = manager.get_editable_config().unwrap();
        assert_eq!(raw["config_version"], 2);
        // Nothing waits, so an ordinary save is not held back either.
        let mut themed = manager.load_config().unwrap();
        themed.app.theme = "dark".to_string();
        manager
            .save_config(&serde_norway::to_value(&themed).unwrap())
            .unwrap();
        assert_eq!(on_disk(data.path()).app.theme, "dark");
    }

    #[test]
    fn startup_and_scan_keep_staged_files_when_the_config_is_not_a_valid_current_config() {
        let cases: &[(&str, &str)] = &[
            ("corrupt-yaml", "config_version: 2\nproviders: [unterminated\n"),
            (
                "wrong-provider-structure",
                "config_version: 2\napp:\n  theme: dark\nproviders: broken\n",
            ),
            (
                "wrong-app-type-with-model-entry",
                "config_version: 2\napp: broken\nproviders:\n  local_asr:\n    asr:\n      models:\n        - id: sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8\n",
            ),
            ("wrong-version", "config_version: 1\nproviders: {}\n"),
        ];
        for (name, yaml) in cases {
            let data = tempfile::tempdir().unwrap();
            let resources = tempfile::tempdir().unwrap();
            fs::write(data.path().join("config.yaml"), yaml).unwrap();
            let staging = write_staged_weight(data.path(), OFFLINE_ASR);
            let live = crate::model::model_path(data.path(), OFFLINE_ASR);

            let manager = ConfigManager::new(data.path(), resources.path());
            assert_eq!(
                fs::read_to_string(staging.join("weights.onnx")).unwrap(),
                "recoverable",
                "{name}: startup changed staged files"
            );
            assert!(
                !live.exists(),
                "{name}: startup restored without a valid config"
            );
            let issues = manager.reconcile_staged_deletions();
            assert_eq!(
                issues.len(),
                1,
                "{name}: scan did not report the unresolved recovery"
            );
            assert_eq!(issues[0].model_id, OFFLINE_ASR, "{name}");
            assert_eq!(
                issues[0].error.code,
                AppErrorCode::ModelDeleteFailed,
                "{name}"
            );
            assert_eq!(
                fs::read_to_string(staging.join("weights.onnx")).unwrap(),
                "recoverable",
                "{name}: scan deleted or moved staged files"
            );

            // Retry: after the config is fixed, the same scan resolves it.
            fs::write(manager.config_path(), to_yaml(&local_offline_config())).unwrap();
            assert!(manager.reconcile_staged_deletions().is_empty(), "{name}");
            assert_eq!(
                fs::read_to_string(live.join("weights.onnx")).unwrap(),
                "recoverable",
                "{name}"
            );
        }
    }

    #[test]
    fn startup_and_scan_keep_staged_files_when_the_config_cannot_be_read() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let config_path = data.path().join("config.yaml");
        // A directory where the config file belongs makes reading the file fail.
        fs::create_dir_all(&config_path).unwrap();
        let staging = write_staged_weight(data.path(), OFFLINE_ASR);
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);

        let manager = ConfigManager::new(data.path(), resources.path());
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );
        let issues = manager.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].error.code, AppErrorCode::ModelDeleteFailed);
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );

        fs::remove_dir_all(&config_path).unwrap();
        fs::write(&config_path, to_yaml(&local_offline_config())).unwrap();
        assert!(manager.reconcile_staged_deletions().is_empty());
        assert_eq!(
            fs::read_to_string(live.join("weights.onnx")).unwrap(),
            "recoverable"
        );
    }

    #[test]
    fn scan_does_not_delete_staged_files_from_the_cached_fallback_config() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(
            data.path().join("config.yaml"),
            "config_version: 2\nproviders: broken\n",
        )
        .unwrap();
        let manager = ConfigManager::new(data.path(), resources.path());
        // At this point the cache fell back to AppConfig::default(): version 2
        // with no model entry. The staged directory is created afterwards.
        let staging = write_staged_weight(data.path(), OFFLINE_ASR);
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);

        let issues = manager.reconcile_staged_deletions();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].model_id, OFFLINE_ASR);
        assert_eq!(
            fs::read_to_string(staging.join("weights.onnx")).unwrap(),
            "recoverable"
        );
        assert!(!live.exists());
    }

    #[test]
    fn deleting_an_offline_model_refuses_when_live_and_staging_both_exist() {
        let (data, _resources, manager) = manager_with(&local_offline_config());
        let live = crate::model::model_path(data.path(), OFFLINE_ASR);
        fs::create_dir_all(&live).unwrap();
        fs::write(live.join("fresh.bin"), "live").unwrap();
        let staging = crate::model::StagedModelDeletion::staging_path(data.path(), OFFLINE_ASR);
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("old.bin"), "staged").unwrap();
        let before = fs::read(manager.config_path()).unwrap();

        let error = manager
            .delete_local_asr_model("local_asr", OFFLINE_ASR)
            .expect_err("both directories must be preserved");
        assert_eq!(error.code, AppErrorCode::ModelDeleteFailed);
        assert_eq!(fs::read_to_string(live.join("fresh.bin")).unwrap(), "live");
        assert_eq!(
            fs::read_to_string(staging.join("old.bin")).unwrap(),
            "staged"
        );
        assert_eq!(fs::read(manager.config_path()).unwrap(), before);
        assert!(manager
            .load_config()
            .unwrap()
            .provider("local_asr")
            .unwrap()
            .asr
            .as_ref()
            .unwrap()
            .model(OFFLINE_ASR)
            .is_some());
    }
}
