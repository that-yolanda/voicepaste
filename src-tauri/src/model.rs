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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Value used while the user leaves the field empty, such as the
    /// provider's default address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

/// The credential fields of one scope.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CredentialSpec {
    #[serde(default)]
    pub fields: Vec<CredentialField>,
}

impl CredentialSpec {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.fields.iter().any(|field| field.key == key)
    }
}

/// Where a credential field is stored. A provider that serves several
/// capabilities keeps the fields they all use in one block and the rest with
/// the capability alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialScope {
    /// `providers.<id>.credentials`: one value for every capability.
    Shared,
    /// `providers.<id>.asr.credentials`.
    Asr,
    /// `providers.<id>.llm.credentials`.
    Llm,
}

impl From<CapabilityKind> for CredentialScope {
    fn from(capability: CapabilityKind) -> Self {
        match capability {
            CapabilityKind::Asr => Self::Asr,
            CapabilityKind::Llm => Self::Llm,
        }
    }
}

/// The credential declarations of a provider, by scope. Every key belongs to
/// exactly one of them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Credentials {
    #[serde(default, skip_serializing_if = "CredentialSpec::is_empty")]
    pub shared: CredentialSpec,
    #[serde(default, skip_serializing_if = "CredentialSpec::is_empty")]
    pub asr: CredentialSpec,
    #[serde(default, skip_serializing_if = "CredentialSpec::is_empty")]
    pub llm: CredentialSpec,
}

impl Credentials {
    pub fn spec(&self, scope: CredentialScope) -> &CredentialSpec {
        match scope {
            CredentialScope::Shared => &self.shared,
            CredentialScope::Asr => &self.asr,
            CredentialScope::Llm => &self.llm,
        }
    }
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
    /// "How to apply" documentation URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    /// Credential declarations by scope: "shared" (provider-wide, rendered
    /// above the capability tabs), "asr" / "llm" (capability-wide, rendered
    /// inside the matching tab).
    #[serde(default)]
    pub credentials: Credentials,
}

impl ProviderEntry {
    pub fn spec(&self, scope: CredentialScope) -> &CredentialSpec {
        self.credentials.spec(scope)
    }

    /// The scope that stores `key` for `capability`: the provider-wide block
    /// when the key is shared, else the capability's own. `None` for a key the
    /// provider does not declare, which is therefore not a credential.
    pub fn scope_of(&self, capability: CapabilityKind, key: &str) -> Option<CredentialScope> {
        if self.credentials.shared.contains(key) {
            Some(CredentialScope::Shared)
        } else if self.spec(CredentialScope::from(capability)).contains(key) {
            Some(CredentialScope::from(capability))
        } else {
            None
        }
    }

    /// Whether `key` is a credential of any of the provider's capabilities.
    pub fn is_credential(&self, key: &str) -> bool {
        self.credentials.shared.contains(key)
            || self.credentials.asr.contains(key)
            || self.credentials.llm.contains(key)
    }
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
    /// Upstream model the entry asks for by default: an endpoint model or a
    /// catalog slug. The user's entry may point at another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_model: Option<String>,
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

/// The registry the app works with: the bundled data plus the models the user
/// defined, which live in `config.yaml`.
///
/// The bundled registry is only ever read. Nothing is copied into the user's
/// data directory, so an upgrade brings the new built-in definitions along by
/// itself instead of relying on a version comparison with a stale copy.
pub fn load_registry(config: &AppConfig, resource_dir: &Path) -> ModelRegistry {
    with_defined_models(bundled_registry(resource_dir), config)
}

/// `registry` extended with the models the user defined in `config`.
pub(crate) fn with_defined_models(
    mut registry: ModelRegistry,
    config: &AppConfig,
) -> ModelRegistry {
    let defined: Vec<ModelEntry> = config
        .user_defined_models()
        .filter_map(|(provider, entry)| {
            let bundled = registry.models.iter().any(|model| model.id == entry.id);
            (!bundled)
                .then(|| crate::asr::defined_entry(provider, entry))
                .flatten()
        })
        .collect();
    registry.models.extend(defined);
    registry
}

impl ModelRegistry {
    pub fn provider(&self, id: &str) -> Option<&ProviderEntry> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    pub fn model(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|model| model.id == id)
    }

    /// The catalog entry of `id` when it belongs to `provider` and serves
    /// `category`. A model's id alone does not say what it is or whose it is.
    pub fn model_for(
        &self,
        provider: &str,
        category: ModelCategory,
        id: &str,
    ) -> Option<&ModelEntry> {
        self.models.iter().find(|model| {
            model.id == id
                && model.provider.as_deref() == Some(provider)
                && model.category == category
        })
    }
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
            request_model: None,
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

/// A model directory moved aside inside the models directory, waiting for the
/// config change that removes it. Same directory, so the rename is atomic on
/// current filesystems, and the model is still recoverable until committed.
pub(crate) struct StagedModelDeletion {
    live: PathBuf,
    staging: PathBuf,
}

impl StagedModelDeletion {
    /// The hidden directory a model's files are moved to while its entry is
    /// being removed from the config.
    pub(crate) fn staging_path(data_dir: &Path, model_id: &str) -> PathBuf {
        models_dir(data_dir).join(format!(".deleting-{model_id}"))
    }

    /// Move the model's files aside. A leftover staging directory from an
    /// interrupted attempt is reused; one next to a fresh download is refused
    /// so both copies stay intact until the conflict is resolved.
    pub(crate) fn stage(data_dir: &Path, model_id: &str) -> Result<Self, AppError> {
        let live = models_dir(data_dir).join(model_id);
        let staging = Self::staging_path(data_dir, model_id);
        if live.exists() {
            if staging.exists() {
                return Err(AppError::new(AppErrorCode::ModelDeleteFailed)
                    .with_detail("both the model directory and staged deletion exist"));
            }
            fs::create_dir_all(models_dir(data_dir)).map_err(|error| {
                AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(error.to_string())
            })?;
            fs::rename(&live, &staging).map_err(|error| {
                AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(error.to_string())
            })?;
        }
        Ok(Self { live, staging })
    }

    /// Put the files back as they were when the config could not be saved.
    pub(crate) fn restore(self) -> Result<(), AppError> {
        if self.staging.exists() && !self.live.exists() {
            if let Some(parent) = self.live.parent() {
                fs::create_dir_all(parent).map_err(|error| {
                    AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(error.to_string())
                })?;
            }
            fs::rename(&self.staging, &self.live).map_err(|error| {
                AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(error.to_string())
            })?;
        }
        Ok(())
    }

    /// The config no longer names the model: drop its files.
    pub(crate) fn finish(self) -> Result<(), AppError> {
        if self.staging.exists() {
            fs::remove_dir_all(&self.staging).map_err(|error| {
                AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(error.to_string())
            })?;
        }
        Ok(())
    }
}

/// A staged offline-model delete that could not be reconciled automatically.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRecoveryIssue {
    pub model_id: String,
    pub error: AppError,
}

fn recovery_error(error: impl Into<String>) -> AppError {
    AppError::new(AppErrorCode::ModelDeleteFailed).with_detail(error)
}

/// The downloadable offline ASR model a `.deleting-<id>` entry of the models
/// directory names, when recovery handles that model's files.
fn staged_deletion_model<'a>(name: &str, registry: &'a ModelRegistry) -> Option<&'a ModelEntry> {
    let model_id = name.strip_prefix(".deleting-")?;
    if model_id.is_empty() || model_id.contains(['/', '\\']) || model_id == "." || model_id == ".."
    {
        return None;
    }
    registry.models.iter().find(|model| {
        model.id == model_id
            && model.engine == "sherpa-onnx"
            && model.category == ModelCategory::Asr
            && model.model_type == "offline"
            && model.provider.is_some()
            && model.is_downloadable()
    })
}

/// Whether model files are staged for a deletion only a real config can
/// confirm or undo. While they are, a missing config is not replaced: a
/// saved file in its place could not tell a committed deletion from an
/// interrupted one. The models directory counts as holding such files
/// whenever it cannot be inspected; only one that is certainly absent holds
/// none.
pub(crate) fn staged_deletion_waits(data_dir: &Path, registry: &ModelRegistry) -> bool {
    let base = models_dir(data_dir);
    let entries = match fs::read_dir(&base) {
        Ok(entries) => entries,
        Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => return true,
        };
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if staged_deletion_model(name, registry).is_none() {
            continue;
        }
        // The same directories recovery acts on: a real one, not a link.
        match fs::symlink_metadata(entry.path()) {
            Ok(metadata) => {
                if metadata.is_dir() && !metadata.file_type().is_symlink() {
                    return true;
                }
            }
            Err(_) => return true,
        }
    }
    false
}

/// Reconcile hidden `.deleting-<model>` directories left by an interrupted
/// offline deletion. Only directories naming a downloadable offline ASR model
/// are considered. If the config still holds the model entry, the whole staged
/// directory is restored; if the config no longer holds it, the leftover is
/// removed. When the normal directory and a staged one both exist, both are
/// left untouched and an issue is returned for the next scan to retry.
pub(crate) fn reconcile_staged_deletions(
    data_dir: &Path,
    config: Result<&AppConfig, &str>,
    registry: &ModelRegistry,
) -> Vec<ModelRecoveryIssue> {
    let base = models_dir(data_dir);
    let Ok(entries) = fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut issues = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(model) = staged_deletion_model(name, registry) else {
            continue;
        };
        let model_id = model.id.as_str();
        let staging = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&staging) else {
            continue;
        };
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            continue;
        }
        let live = base.join(model_id);
        if live.exists() {
            issues.push(ModelRecoveryIssue {
                model_id: model_id.to_string(),
                error: recovery_error("both the model directory and staged deletion exist"),
            });
            continue;
        }
        let config = match config {
            Ok(config) if config.config_version == crate::config::CONFIG_VERSION => config,
            Ok(_) => {
                issues.push(ModelRecoveryIssue {
                    model_id: model_id.to_string(),
                    error: recovery_error("the config is not in the current format"),
                });
                continue;
            }
            Err(detail) => {
                issues.push(ModelRecoveryIssue {
                    model_id: model_id.to_string(),
                    error: recovery_error(format!(
                        "cannot reconcile without a readable current config: {detail}"
                    )),
                });
                continue;
            }
        };
        let has_entry = config.providers.values().any(|provider| {
            provider
                .asr
                .as_ref()
                .is_some_and(|asr| asr.model(model_id).is_some())
        });
        let result = if has_entry {
            fs::create_dir_all(&base)
                .and_then(|_| fs::rename(&staging, &live))
                .map_err(|error| error.to_string())
        } else {
            fs::remove_dir_all(&staging).map_err(|error| error.to_string())
        };
        if let Err(detail) = result {
            issues.push(ModelRecoveryIssue {
                model_id: model_id.to_string(),
                error: recovery_error(detail),
            });
        }
    }
    issues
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
    use crate::config::{AppConfig, ModelEntry as UserEntry, ProviderConfig};
    use std::collections::BTreeMap;

    fn entry(id: &str, download_url: Option<&str>) -> ModelEntry {
        ModelEntry {
            id: id.to_string(),
            model_type: if download_url.is_some() {
                "offline"
            } else {
                "online"
            }
            .to_string(),
            category: ModelCategory::Asr,
            engine: "sherpa-onnx".to_string(),
            provider: None,
            request_model: None,
            name: "Test".to_string(),
            description: "Test model".to_string(),
            name_en: None,
            description_en: None,
            capabilities: Capabilities::default(),
            languages: vec![],
            requires_config: None,
            architecture: None,
            download_url: download_url.map(str::to_string),
            file_size: None,
            mem_size: None,
            model_files: std::collections::HashMap::new(),
            default_config: None,
            custom: false,
        }
    }

    #[test]
    fn model_entry_is_downloadable_with_url() {
        assert!(entry("test", Some("https://example.com/model.tar.gz")).is_downloadable());
    }

    #[test]
    fn model_entry_not_downloadable_without_url() {
        assert!(!entry("doubao", None).is_downloadable());
    }

    #[test]
    fn embedded_registry_is_version_29() {
        let registry: ModelRegistry =
            serde_json::from_str(EMBEDDED_REGISTRY).expect("EMBEDDED_REGISTRY should parse");
        assert_eq!(registry.version, 29);
        assert!(
            registry.defaults.is_some(),
            "EMBEDDED_REGISTRY should have defaults"
        );
    }

    #[test]
    fn bundled_registry_uses_embedded_fallback() {
        // When the resource directory has no registry.json, the embedded copy answers.
        let registry = bundled_registry(Path::new("/nonexistent"));
        assert_eq!(registry.version, 29);
    }

    #[test]
    fn minimal_registry_contains_doubao() {
        // The hard-coded registry is only the last resort when neither the
        // resource file nor the embedded copy can be read.
        let registry = minimal_registry();
        assert!(registry.models.iter().any(|m| m.id == "doubao-streaming"));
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
        assert_eq!(registry.models[0].request_model, None);
    }

    /* ---------- credential ownership ---------- */

    fn provider<'a>(registry: &'a ModelRegistry, id: &str) -> &'a ProviderEntry {
        registry
            .provider(id)
            .unwrap_or_else(|| panic!("provider {id} should exist"))
    }

    fn keys(spec: &CredentialSpec) -> Vec<&str> {
        spec.fields.iter().map(|field| field.key.as_str()).collect()
    }

    #[test]
    fn every_model_belongs_to_a_declared_provider() {
        let registry: ModelRegistry = serde_json::from_str(EMBEDDED_REGISTRY).unwrap();
        assert!(!registry.providers.is_empty());
        for model in &registry.models {
            let owner = model.provider.as_deref().unwrap_or_default();
            let owner = registry.provider(owner).unwrap_or_else(|| {
                panic!("model {} references unknown provider {owner:?}", model.id)
            });
            let capability = match model.category {
                ModelCategory::Asr => CapabilityKind::Asr,
                ModelCategory::Llm => CapabilityKind::Llm,
                _ => continue,
            };
            assert!(
                owner.capabilities.contains(&capability),
                "model {} needs {} from provider {}, which does not offer it",
                model.id,
                serde_json::to_value(capability).unwrap(),
                owner.id
            );
        }
        // Models come from the providers' lists, not from the bundled registry.
        assert!(!registry
            .models
            .iter()
            .any(|model| model.category == ModelCategory::Llm));
    }

    #[test]
    fn every_credential_belongs_to_exactly_one_scope() {
        let registry: ModelRegistry = serde_json::from_str(EMBEDDED_REGISTRY).unwrap();
        for owner in &registry.providers {
            for field in &owner.credentials.shared.fields {
                assert!(
                    !owner.credentials.asr.contains(&field.key)
                        && !owner.credentials.llm.contains(&field.key),
                    "{}: shared field {} is declared twice",
                    owner.id,
                    field.key
                );
            }
            for (scope, spec) in [
                (CapabilityKind::Asr, &owner.credentials.asr),
                (CapabilityKind::Llm, &owner.credentials.llm),
            ] {
                assert!(
                    spec.is_empty() || owner.capabilities.contains(&scope),
                    "{}: credentials declared for a capability it does not offer",
                    owner.id
                );
            }
        }
    }

    #[test]
    fn openrouter_shares_one_key_and_one_address() {
        let registry: ModelRegistry = serde_json::from_str(EMBEDDED_REGISTRY).unwrap();
        let openrouter = provider(&registry, "openrouter");
        assert_eq!(keys(&openrouter.credentials.shared), ["url", "api_key"]);
        assert!(openrouter.credentials.asr.is_empty());
        assert!(openrouter.credentials.llm.is_empty());
        for capability in [CapabilityKind::Asr, CapabilityKind::Llm] {
            assert_eq!(
                openrouter.scope_of(capability, "api_key"),
                Some(CredentialScope::Shared)
            );
            assert_eq!(
                openrouter.scope_of(capability, "url"),
                Some(CredentialScope::Shared)
            );
        }
        assert_eq!(openrouter.scope_of(CapabilityKind::Llm, "language"), None);
    }

    #[test]
    fn qwen_shares_its_key_but_keeps_an_address_per_capability() {
        let registry: ModelRegistry = serde_json::from_str(EMBEDDED_REGISTRY).unwrap();
        let qwen = provider(&registry, "qwen");
        assert_eq!(keys(&qwen.credentials.shared), ["api_key"]);
        assert_eq!(keys(&qwen.credentials.asr), ["url"]);
        assert_eq!(keys(&qwen.credentials.llm), ["url"]);
        let default = |scope: CredentialScope| {
            qwen.spec(scope).fields[0]
                .default
                .as_deref()
                .unwrap_or_default()
        };
        assert!(default(CredentialScope::Asr).starts_with("wss://"));
        assert!(default(CredentialScope::Llm).starts_with("https://"));
        assert_ne!(default(CredentialScope::Asr), default(CredentialScope::Llm));
        assert_eq!(
            qwen.scope_of(CapabilityKind::Asr, "api_key"),
            Some(CredentialScope::Shared)
        );
        assert_eq!(
            qwen.scope_of(CapabilityKind::Llm, "url"),
            Some(CredentialScope::Llm)
        );
    }

    #[test]
    fn volcengine_keeps_each_capability_to_its_own_key_and_address() {
        let registry: ModelRegistry = serde_json::from_str(EMBEDDED_REGISTRY).unwrap();
        let volcengine = provider(&registry, "bytedance");
        assert!(volcengine.credentials.shared.is_empty());
        assert_eq!(
            keys(&volcengine.credentials.asr),
            ["url", "api_key", "app_id", "access_token", "auth_mode"]
        );
        assert_eq!(keys(&volcengine.credentials.llm), ["url", "api_key"]);
        for key in ["url", "api_key"] {
            assert_eq!(
                volcengine.scope_of(CapabilityKind::Asr, key),
                Some(CredentialScope::Asr)
            );
            assert_eq!(
                volcengine.scope_of(CapabilityKind::Llm, key),
                Some(CredentialScope::Llm)
            );
        }
        assert!(volcengine.is_credential("auth_mode"));
        assert!(!volcengine.is_credential("resource_id"));
    }

    #[test]
    fn every_online_address_has_a_default_unless_the_user_must_supply_one() {
        let registry: ModelRegistry = serde_json::from_str(EMBEDDED_REGISTRY).unwrap();
        for owner in &registry.providers {
            for scope in [
                CredentialScope::Shared,
                CredentialScope::Asr,
                CredentialScope::Llm,
            ] {
                for field in owner.spec(scope).fields.iter().filter(|f| f.key == "url") {
                    if owner.id == "custom_openai" {
                        assert!(field.default.is_none());
                    } else {
                        let default = field.default.as_deref().unwrap_or_else(|| {
                            panic!(
                                "{}: {} url has no default address",
                                owner.id,
                                scope_name(scope)
                            )
                        });
                        assert!(default.contains("://"), "{}: {default}", owner.id);
                    }
                }
            }
        }
    }

    fn scope_name(scope: CredentialScope) -> &'static str {
        match scope {
            CredentialScope::Shared => "shared",
            CredentialScope::Asr => "asr",
            CredentialScope::Llm => "llm",
        }
    }

    /* ---------- loading the registry ---------- */

    fn config_with_openrouter_models(yaml: &str) -> AppConfig {
        let mut providers = BTreeMap::new();
        providers.insert(
            "openrouter".to_string(),
            ProviderConfig {
                asr: Some(crate::config::CapabilityConfig {
                    models: Some(serde_norway::from_str(yaml).unwrap()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        AppConfig {
            providers,
            ..Default::default()
        }
    }

    #[test]
    fn user_defined_models_join_the_bundled_data() {
        let resources = tempfile::tempdir().unwrap();
        let config = config_with_openrouter_models(
            "[{id: openrouter-openai-whisper-large-v3, name: Whisper, request_model: openai/whisper-large-v3}]",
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
            .model("openrouter-openai-whisper-large-v3")
            .expect("user-defined model");
        assert!(added.custom);
        assert_eq!(added.provider.as_deref(), Some("openrouter"));
        assert_eq!(added.engine, "openrouter");
        assert_eq!(added.name, "Whisper");
        // The slug is what gets sent upstream; the id is kept verbatim.
        assert_eq!(
            added.request_model.as_deref(),
            Some("openai/whisper-large-v3")
        );
        assert!(registry
            .model("openrouter-openai-whisper-large-v3")
            .is_some());
        assert!(registry.provider("openrouter").is_some());
    }

    #[test]
    fn user_defined_models_that_cannot_be_built_are_skipped() {
        let resources = tempfile::tempdir().unwrap();
        let config = config_with_openrouter_models(
            &[
                "{id: openrouter-good, name: Good, request_model: vendor/good}",
                "{id: openrouter-no-slug, name: No slug}",
                "{id: openrouter-empty-slug, name: Empty slug, request_model: '  '}",
            ]
            .map(|line| format!("- {line}\n"))
            .concat(),
        );
        let registry = load_registry(&config, resources.path());
        let added: Vec<&ModelEntry> = registry
            .models
            .iter()
            .filter(|model| model.custom)
            .collect();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].id, "openrouter-good");

        // A bundled model the user added is the bundled entry, not a new one.
        let mut providers = BTreeMap::new();
        providers.insert(
            "bytedance".to_string(),
            ProviderConfig {
                asr: Some(crate::config::CapabilityConfig {
                    models: Some(vec![UserEntry {
                        id: "doubao-streaming".into(),
                        ..Default::default()
                    }]),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let config = AppConfig {
            providers,
            ..Default::default()
        };
        let registry = load_registry(&config, resources.path());
        assert_eq!(
            registry
                .models
                .iter()
                .filter(|model| model.id == "doubao-streaming")
                .count(),
            1
        );
    }
}
