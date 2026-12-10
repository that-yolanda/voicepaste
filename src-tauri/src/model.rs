use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

use crate::config::AppConfig;
use crate::errors::{AppError, AppErrorCode};

/// Model category: what the model does (not its online/offline nature).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ModelCategory {
    Asr,
    Vad,
    Punctuation,
    Llm,
}

/// Provider connectivity kind.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Online,
    Local,
}

/// Capability a provider offers. Mirrors the model categories it can host,
/// minus the internal vad/punctuation helpers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityKind {
    Asr,
    Llm,
}

/// One credential input rendered in the provider detail page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialField {
    /// Config key (url / api_key / app_id / …). Labels and conditional
    /// visibility live in the frontend FIELD_META table.
    pub key: String,
    /// "text" (default) or "password".
    #[serde(default)]
    pub r#type: String,
}

/// Credential fields for one scope ("shared" | "asr" | "llm").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialSpec {
    #[serde(default)]
    pub fields: Vec<CredentialField>,
}

/// Provider entry in the registry: owns display metadata, capabilities,
/// credential field declarations and the "how to apply" docs link.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub id: String,
    pub name: String,
    /// English display name; the UI falls back to `name` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_en: Option<String>,
    pub kind: ProviderKind,
    pub capabilities: Vec<CapabilityKind>,
    /// Default chat-completions endpoint for LLM-capability providers; shown
    /// as the placeholder in the credential card and used by llm.rs as the
    /// fallback when the user leaves the URL empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_llm_url: Option<String>,
    /// "How to apply" documentation URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    /// Credential declarations keyed by scope: "shared" (provider-wide,
    /// rendered above the capability tabs), "asr" / "llm" (capability-wide,
    /// rendered inside the matching tab).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<std::collections::HashMap<String, CredentialSpec>>,
}

/// Engine capabilities.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Capabilities {
    pub streaming: bool,
    #[serde(default)]
    pub hotwords: bool,
    #[serde(default)]
    pub punctuation: bool,
    #[serde(default)]
    pub itn: bool,
}

/// Model entry in the registry (matches registry.json schema).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelEntry {
    /// Global unique ID, e.g. "doubao-streaming", "silero-vad".
    pub id: String,
    /// "online" | "offline"
    #[serde(rename = "type")]
    pub model_type: String,
    /// "asr" | "vad" | "punctuation"
    pub category: ModelCategory,
    /// Runtime engine: "volcengine" | "sherpa-onnx" | "elevenlabs" | "openai_compat"
    pub engine: String,
    /// Owning provider id (see ProviderEntry.id). Absent in legacy v20 data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Display name in the UI.
    pub name: String,
    /// English display name; the UI falls back to `name` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_en: Option<String>,
    /// Display description in the UI.
    pub description: String,
    /// English description; the UI falls back to `description` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_en: Option<String>,
    /// Capabilities.
    #[serde(default)]
    pub capabilities: Capabilities,
    /// Supported language codes, e.g. ["zh", "en"].
    #[serde(default)]
    pub languages: Vec<String>,

    // -- Online models only --
    /// Config fields the user must fill (e.g. url, app_id, access_token, …).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_config: Option<Vec<String>>,

    // -- Offline models only --
    /// Sherpa-ONNX architecture: "sense_voice", "transducer", "vad", etc.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    /// Download URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    /// Approximate download size in MB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
    /// Approximate runtime memory in MB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_size: Option<u64>,
    /// Required model files (key → relative filename in the extracted directory).
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub model_files: std::collections::HashMap<String, String>,
    /// Default model parameters (sherpa-onnx config overrides).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_config: Option<serde_json::Value>,
    /// True for user-created entries (added from the online catalog). Custom
    /// entries survive registry upgrades and are removable in the settings
    /// UI; bundled entries are not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub custom: bool,
}

/// Shared defaults that apply across all models.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RegistryDefaults {
    /// Default ASR parameters (rate, channel, num_threads, provider, etc.).
    #[serde(default)]
    pub asr: serde_json::Value,
    /// Default VAD parameters (threshold, min_silence_duration, etc.).
    #[serde(default)]
    pub vad: serde_json::Value,
}

/// Top-level registry structure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRegistry {
    pub version: u32,
    #[serde(default)]
    pub updated_at: String,
    /// Shared defaults applied before model-specific defaults.
    #[serde(default)]
    pub defaults: Option<RegistryDefaults>,
    /// Provider layer (v21+). Absent in v20 data, so defaulted.
    #[serde(default)]
    pub providers: Vec<ProviderEntry>,
    pub models: Vec<ModelEntry>,
}

/// Compile-time embedded registry.json — always available as a fallback.
const EMBEDDED_REGISTRY: &str = include_str!("../../registry.json");

/// Resolve the bundled registry, preferring the filesystem copy and falling back
/// to the compile-time embedded version, then to the hard-coded minimal registry.
pub(crate) fn bundled_registry(resource_dir: &Path) -> ModelRegistry {
    let path = resource_dir.join("registry.json");
    read_registry_file(&path)
        .or_else(|| serde_json::from_str(EMBEDDED_REGISTRY).ok())
        .unwrap_or_else(minimal_registry)
}

/// An ASR model the user added from the online catalog. Stored in
/// `config.yaml` under `audio.custom_models`; the registry entry is rebuilt
/// from it by `ModelEntry::from_custom`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomAsrModel {
    /// Registry id, `openrouter-<slug>`; also the key of the model's overrides.
    pub id: String,
    /// Display name; the slug when the model was added without one.
    pub name: String,
    /// Upstream slug, sent as `model` unless overridden under `audio.<id>`.
    pub model: String,
}

/// The registry the app works with: the bundled data plus the ASR models the
/// user added, which live in `config.yaml`.
///
/// The bundled registry is only ever read. Nothing is copied into the user's
/// data directory, so an upgrade brings the new built-in definitions along by
/// itself instead of relying on a version comparison with a stale copy.
pub fn load_registry(config: &AppConfig, resource_dir: &Path) -> ModelRegistry {
    let mut registry = bundled_registry(resource_dir);
    registry.models.extend(
        config
            .custom_asr_models()
            .iter()
            .map(ModelEntry::from_custom),
    );
    registry
}

fn read_registry_file(path: &Path) -> Option<ModelRegistry> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

fn minimal_registry() -> ModelRegistry {
    ModelRegistry {
        version: 1,
        updated_at: String::new(),
        defaults: None,
        providers: vec![],
        models: vec![ModelEntry {
            id: "doubao-streaming".to_string(),
            model_type: "online".to_string(),
            category: ModelCategory::Asr,
            engine: "volcengine".to_string(),
            provider: Some("bytedance".to_string()),
            name: "豆包流式语音识别模型2.0".to_string(),
            description: "基于豆包大模型的流式语音识别服务".to_string(),
            name_en: Some("Doubao streaming ASR 2.0".to_string()),
            description_en: None,
            capabilities: Capabilities {
                streaming: true,
                hotwords: true,
                punctuation: true,
                itn: true,
            },
            languages: vec!["zh".to_string(), "en".to_string()],
            requires_config: Some(vec![
                "url".to_string(),
                "app_id".to_string(),
                "access_token".to_string(),
                "api_key".to_string(),
                "resource_id".to_string(),
            ]),
            architecture: None,
            download_url: None,
            file_size: None,
            mem_size: None,
            model_files: std::collections::HashMap::new(),
            default_config: None,
            custom: false,
        }],
    }
}

impl ModelEntry {
    /// Whether this model can be downloaded (has a download_url and is offline).
    pub fn is_downloadable(&self) -> bool {
        self.download_url.is_some()
    }

    /// Rebuild the registry entry of a user-added ASR model. Everything but
    /// the id, name and slug is the catalog template kept in code.
    pub fn from_custom(custom: &CustomAsrModel) -> Self {
        let mut entry = crate::asr::openrouter::custom_entry(&custom.model, &custom.name);
        entry.id = custom.id.clone();
        entry
    }
}

/// Resolve the models directory under app data dir.
pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

/// Check which models from the registry are already downloaded.
pub fn get_downloaded_models(data_dir: &Path, registry: &ModelRegistry) -> Vec<String> {
    let dir = models_dir(data_dir);
    registry
        .models
        .iter()
        .filter(|m| m.is_downloadable())
        .filter(|m| is_model_downloaded(&dir, m))
        .map(|m| m.id.clone())
        .collect()
}

/// Check if a specific model's required files exist.
fn is_model_downloaded(models_base: &Path, model: &ModelEntry) -> bool {
    if model.model_files.is_empty() {
        return false;
    }
    let model_dir = models_base.join(&model.id);
    model
        .model_files
        .values()
        .all(|filename| model_dir.join(filename).exists())
}

/// Download a model, emitting progress events to the frontend.
pub async fn download_model(
    app: &AppHandle,
    data_dir: &Path,
    registry: &ModelRegistry,
    model_id: &str,
) -> Result<(), AppError> {
    let entry = registry
        .models
        .iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| {
            AppError::new(AppErrorCode::ModelNotInRegistry).with_param("model", model_id)
        })?
        .clone();

    if entry.engine == "sherpa-onnx" && entry.category == ModelCategory::Asr {
        let base_models: Vec<ModelEntry> = registry
            .models
            .iter()
            .filter(|m| {
                m.engine == "sherpa-onnx"
                    && (m.category == ModelCategory::Vad
                        || m.category == ModelCategory::Punctuation)
                    && m.is_downloadable()
            })
            .cloned()
            .collect();

        for base_model in base_models {
            download_model_entry(app, data_dir, &base_model).await?;
        }
    }

    download_model_entry(app, data_dir, &entry).await
}

async fn download_model_entry(
    app: &AppHandle,
    data_dir: &Path,
    entry: &ModelEntry,
) -> Result<(), AppError> {
    let url = entry.download_url.as_ref().ok_or_else(|| {
        AppError::new(AppErrorCode::ModelNoDownloadUrl).with_param("model", entry.id.as_str())
    })?;

    let dir = models_dir(data_dir);
    if is_model_downloaded(&dir, entry) {
        let _ = app.emit(
            "model:download:progress",
            serde_json::json!({
                "model_id": entry.id.as_str(),
                "status": "completed",
                "progress": 100,
            }),
        );
        return Ok(());
    }

    let model_dir = dir.join(&entry.id);
    fs::create_dir_all(&model_dir)
        .map_err(|e| AppError::new(AppErrorCode::ModelMkdirFailed).with_detail(e.to_string()))?;

    // Registry URLs are public release addresses (no credentials), and the
    // failure error itself carries no URL — keep it as the download source.
    log_app!(info, "Downloading model {} from {}", entry.id, url);

    let _ = app.emit(
        "model:download:progress",
        serde_json::json!({
            "model_id": entry.id.as_str(),
            "status": "downloading",
            "progress": 0,
        }),
    );

    // Download the archive
    let response = reqwest::get(url)
        .await
        .map_err(|e| AppError::new(AppErrorCode::ModelDownloadFailed).with_detail(e.to_string()))?;

    if !response.status().is_success() {
        return Err(AppError::new(AppErrorCode::ModelDownloadFailed)
            .with_detail(format!("HTTP {}", response.status())));
    }

    let total_size = response.content_length();
    let mut stream = response.bytes_stream();
    use futures_util::StreamExt;

    let mut downloaded: u64 = 0;
    let mut chunks: Vec<u8> = Vec::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| {
            AppError::new(AppErrorCode::ModelDownloadCancelled).with_detail(e.to_string())
        })?;
        downloaded += chunk.len() as u64;
        chunks.extend_from_slice(&chunk);

        if let Some(total) = total_size {
            let progress = (downloaded as f64 / total as f64 * 100.0) as u32;
            let _ = app.emit(
                "model:download:progress",
                serde_json::json!({
                    "model_id": entry.id.as_str(),
                    "status": "downloading",
                    "progress": progress,
                }),
            );
        }
    }

    // Extract archive
    let archive_data = chunks;
    if url.ends_with(".tar.gz") || url.ends_with(".tgz") {
        use flate2::read::GzDecoder;
        let gz = GzDecoder::new(&archive_data[..]);
        let mut archive = tar::Archive::new(gz);
        archive.unpack(&model_dir).map_err(|e| {
            AppError::new(AppErrorCode::ModelExtractFailed).with_detail(e.to_string())
        })?;
    } else if url.ends_with(".tar.bz2") || url.ends_with(".tbz2") {
        use bzip2::read::BzDecoder;
        let bz = BzDecoder::new(&archive_data[..]);
        let mut archive = tar::Archive::new(bz);
        archive.unpack(&model_dir).map_err(|e| {
            AppError::new(AppErrorCode::ModelExtractFailed).with_detail(e.to_string())
        })?;
    } else {
        // Single file — save directly using the first model_files value
        if let Some(filename) = entry.model_files.values().next() {
            fs::write(model_dir.join(filename), &archive_data).map_err(|e| {
                AppError::new(AppErrorCode::ModelSaveFailed).with_detail(e.to_string())
            })?;
        }
    }

    // Verify model files
    if !entry.model_files.is_empty() && !is_model_downloaded(&dir, entry) {
        // Maybe files are nested in a subdirectory — try to flatten
        flatten_single_subdir(&model_dir);
    }

    if !is_model_downloaded(&dir, entry) {
        return Err(
            AppError::new(AppErrorCode::ModelChecksumFailed).with_param("model", entry.id.as_str())
        );
    }

    let _ = app.emit(
        "model:download:progress",
        serde_json::json!({
            "model_id": entry.id.as_str(),
            "status": "completed",
            "progress": 100,
        }),
    );

    log_app!(info, "Model {} downloaded successfully", entry.id);
    Ok(())
}

/// If the extract created a single subdirectory, move its contents up.
fn flatten_single_subdir(dir: &Path) {
    let entries: Vec<_> = fs::read_dir(dir)
        .ok()
        .map(|rd| rd.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();

    if entries.len() == 1 && entries[0].path().is_dir() {
        let subdir = &entries[0].path();
        if let Ok(sub_entries) = fs::read_dir(subdir) {
            for entry in sub_entries.filter_map(|e| e.ok()) {
                let dest = dir.join(entry.file_name());
                let _ = fs::rename(entry.path(), dest);
            }
        }
        let _ = fs::remove_dir(subdir);
    }
}

/// Delete a downloaded model's directory.
pub fn delete_model(data_dir: &Path, model_id: &str) -> Result<(), AppError> {
    let dir = models_dir(data_dir).join(model_id);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| {
            AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(e.to_string())
        })?;
    }
    Ok(())
}

/// Resolve the model directory path for a given model ID.
pub fn model_path(data_dir: &Path, model_id: &str) -> PathBuf {
    models_dir(data_dir).join(model_id)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_entry_is_downloadable_with_url() {
        let entry = ModelEntry {
            id: "test".to_string(),
            model_type: "offline".to_string(),
            category: ModelCategory::Asr,
            engine: "sherpa-onnx".to_string(),
            provider: None,
            name: "Test".to_string(),
            description: "Test model".to_string(),
            name_en: None,
            description_en: None,
            capabilities: Capabilities {
                streaming: false,
                hotwords: false,
                punctuation: false,
                itn: false,
            },
            languages: vec![],
            requires_config: None,
            architecture: None,
            download_url: Some("https://example.com/model.tar.gz".to_string()),
            file_size: Some(100),
            mem_size: None,
            model_files: std::collections::HashMap::new(),
            default_config: None,
            custom: false,
        };
        assert!(entry.is_downloadable());
    }

    #[test]
    fn model_entry_not_downloadable_without_url() {
        let entry = ModelEntry {
            id: "doubao".to_string(),
            model_type: "online".to_string(),
            category: ModelCategory::Asr,
            engine: "volcengine".to_string(),
            provider: None,
            name: "Doubao".to_string(),
            description: "Online ASR".to_string(),
            name_en: None,
            description_en: None,
            capabilities: Capabilities {
                streaming: true,
                hotwords: true,
                punctuation: true,
                itn: true,
            },
            languages: vec!["zh".to_string()],
            requires_config: Some(vec!["url".to_string()]),
            architecture: None,
            download_url: None,
            file_size: None,
            mem_size: None,
            model_files: std::collections::HashMap::new(),
            default_config: None,
            custom: false,
        };
        assert!(!entry.is_downloadable());
    }

    #[test]
    fn embedded_registry_is_version_28() {
        let registry: ModelRegistry =
            serde_json::from_str(EMBEDDED_REGISTRY).expect("EMBEDDED_REGISTRY should parse");
        assert_eq!(
            registry.version, 28,
            "EMBEDDED_REGISTRY version should be 28, got {}",
            registry.version
        );
        assert!(
            registry.models.len() > 1,
            "EMBEDDED_REGISTRY should have more than 1 model, got {}",
            registry.models.len()
        );
        assert!(
            registry.defaults.is_some(),
            "EMBEDDED_REGISTRY should have defaults"
        );
    }

    #[test]
    fn embedded_registry_has_provider_layer() {
        let registry: ModelRegistry =
            serde_json::from_str(EMBEDDED_REGISTRY).expect("EMBEDDED_REGISTRY should parse");
        assert!(
            registry.providers.iter().any(|p| p.id == "bytedance"),
            "bytedance provider should exist"
        );
        // Every model should reference a known provider.
        for model in &registry.models {
            let provider = model.provider.as_deref().unwrap_or_default();
            assert!(
                registry.providers.iter().any(|p| p.id == provider),
                "model {} references unknown provider {:?}",
                model.id,
                model.provider
            );
        }
        // Bytedance exposes both capabilities with capability-scoped credentials.
        let bytedance = registry
            .providers
            .iter()
            .find(|p| p.id == "bytedance")
            .expect("bytedance provider");
        assert!(bytedance.capabilities.contains(&CapabilityKind::Asr));
        assert!(bytedance.capabilities.contains(&CapabilityKind::Llm));
        let creds = bytedance
            .credentials
            .as_ref()
            .expect("bytedance credentials");
        assert!(creds.contains_key("asr") && creds.contains_key("llm"));
        // LLM models are discovered from providers rather than bundled.
        let llm_models = registry
            .models
            .iter()
            .filter(|m| m.category == ModelCategory::Llm)
            .count();
        assert_eq!(llm_models, 0);
    }

    #[test]
    fn v20_registry_without_providers_parses_with_default() {
        let v20 = serde_json::json!({
            "version": 20,
            "updated_at": "",
            "models": [
                { "id": "doubao-streaming", "type": "online", "category": "asr",
                  "engine": "volcengine", "name": "doubao", "description": "d",
                  "languages": [] }
            ]
        });
        let registry: ModelRegistry = serde_json::from_value(v20).expect("v20 parses");
        assert!(registry.providers.is_empty());
        assert_eq!(registry.models[0].provider, None);
    }

    #[test]
    fn bundled_registry_uses_embedded_fallback() {
        // When the resource directory has no registry.json, should fall back to embedded
        let fake_dir = std::path::Path::new("/nonexistent");
        let registry = bundled_registry(fake_dir);
        assert_eq!(
            registry.version, 28,
            "bundled_registry should return version 28 from embedded, got {}",
            registry.version
        );
    }

    #[test]
    fn minimal_registry_contains_doubao() {
        // The hard-coded registry is only the last resort when neither the
        // resource file nor the embedded copy can be read.
        let registry = minimal_registry();
        assert!(registry.models.iter().any(|m| m.id == "doubao-streaming"));
    }

    // ── loading the registry ───────────────────────────────────────────────

    /// An empty data dir and a resource dir without a registry, so the
    /// embedded copy is what gets loaded.
    fn dirs() -> (tempfile::TempDir, tempfile::TempDir) {
        (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
    }

    fn config_with_custom_models(custom_models: &str) -> AppConfig {
        let mut audio = std::collections::BTreeMap::new();
        audio.insert(
            "custom_models".to_string(),
            serde_norway::from_str(custom_models).unwrap(),
        );
        AppConfig {
            audio,
            ..Default::default()
        }
    }

    #[test]
    fn user_added_models_join_the_bundled_data() {
        let resources = tempfile::tempdir().unwrap();
        let config = config_with_custom_models(
            "[{id: openrouter-openai-whisper-large-v3, name: Whisper, model: openai/whisper-large-v3}]",
        );

        let registry = load_registry(&config, resources.path());

        let bundled_ids: Vec<String> = bundled_registry(resources.path())
            .models
            .into_iter()
            .map(|model| model.id)
            .collect();
        let ids: Vec<String> = registry
            .models
            .iter()
            .map(|model| model.id.clone())
            .collect();
        assert_eq!(ids[..bundled_ids.len()], bundled_ids);
        let added = registry
            .models
            .iter()
            .find(|model| model.id == "openrouter-openai-whisper-large-v3")
            .expect("user-added model");
        assert!(added.custom);
        assert_eq!(added.provider.as_deref(), Some("openrouter"));
        assert_eq!(added.engine, "openrouter");
        assert_eq!(added.name, "Whisper");
        // The slug is what gets sent upstream; the id is kept verbatim because
        // the recording flow dispatches on its prefix and overrides are keyed by it.
        assert_eq!(
            added.default_config.as_ref().unwrap()["model"],
            "openai/whisper-large-v3"
        );
    }

    #[test]
    fn loading_the_registry_leaves_the_data_directory_untouched() {
        let (data, resources) = dirs();

        load_registry(&AppConfig::default(), resources.path());

        assert_eq!(fs::read_dir(data.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_stale_copy_in_the_data_directory_is_ignored() {
        // Older versions kept a copy of the registry in the data directory
        // and only upgraded it when the bundled version number rose.
        let (data, resources) = dirs();
        let mut stale = bundled_registry(resources.path());
        stale.models.retain(|model| model.id == "doubao-streaming");
        stale.models.push(ModelEntry {
            id: "openrouter-old".to_string(),
            custom: true,
            ..stale.models[0].clone()
        });
        fs::write(
            data.path().join("registry.json"),
            serde_json::to_string(&stale).unwrap(),
        )
        .unwrap();

        let registry = load_registry(&AppConfig::default(), resources.path());

        assert_eq!(registry.version, bundled_registry(resources.path()).version);
        assert_eq!(
            registry.models.len(),
            bundled_registry(resources.path()).models.len()
        );
        // The old copy is left for the migration that moves its user-added models.
        assert!(data.path().join("registry.json").exists());
    }

    #[test]
    fn custom_models_that_cannot_be_read_are_skipped() {
        let config = config_with_custom_models(
            &[
                "{id: openrouter-good, name: Good, model: vendor/good}",
                "{id: openrouter-no-slug, name: No slug}",
                "{id: '', name: No id, model: vendor/x}",
                "{id: openrouter-empty-slug, name: Empty slug, model: ''}",
                "not a mapping",
                "{id: 42, name: Wrong type, model: vendor/y}",
            ]
            .map(|line| format!("- {line}\n"))
            .concat(),
        );
        assert_eq!(
            config.custom_asr_models(),
            vec![CustomAsrModel {
                id: "openrouter-good".to_string(),
                name: "Good".to_string(),
                model: "vendor/good".to_string(),
            }]
        );
    }
}
