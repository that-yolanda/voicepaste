pub mod doubao;
pub mod elevenlabs;
pub mod openrouter;
pub mod qwen;
pub mod sherpa_onnx;

use std::path::PathBuf;

use async_trait::async_trait;
use serde_json::Value as Json;
use tokio::sync::mpsc;

use crate::config::{json_object, resolve_active, ResolvedModel};
use crate::errors::{AppError, AppErrorCode};
use crate::model::{CapabilityKind, ModelEntry, ModelRegistry};

/// Unified ASR events sent from any engine to the app layer.
#[derive(Debug, Clone)]
pub enum AsrEvent {
    Open,
    Warning {
        error: AppError,
    },
    Transcript {
        final_text: String,
        partial_text: String,
    },
    Error {
        error: AppError,
        /// Whether the error is unrecoverable (reconnecting cannot help). Fatal
        /// errors fail the recording; recoverable errors may reconnect when
        /// the provider can preserve final-result integrity.
        fatal: bool,
    },
    Close {
        code: Option<u16>,
        reason: String,
    },
}

/// ASR engine trait — factory for creating recording sessions.
/// Each backend (Doubao WebSocket, sherpa-onnx, etc.) implements this.
#[async_trait]
pub trait AsrEngine: Send + Sync {
    /// Create a new recording session with optional hotwords.
    async fn create_session(
        &self,
        hotwords: &[String],
    ) -> Result<(Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>), AppError>;
}

/// ASR session trait — one recording session.
/// Created by an AsrEngine and used by the recording loop.
#[async_trait]
pub trait AsrSession: Send + Sync {
    /// Whether the session is ready to receive audio.
    fn is_ready(&self) -> bool;

    /// Append audio samples (16kHz mono f32 PCM).
    fn append_audio(&self, samples: &[f32]);

    /// Signal end-of-audio and wait for the final recognition result.
    async fn commit_and_await_final(&self) -> Result<String, AppError>;

    /// Close the session and release resources.
    fn close(&self);
}

/// Check that a recognition model's settings can be read and hold what its
/// engine requires. A save runs every model through here and so does the
/// runtime before it opens a session, so a model that was accepted is one that
/// can run. Whether a credential is filled in is not judged here: a key may be
/// cleared and saved, and the engine reports it when a session is started.
pub(crate) fn check_settings(model: &ResolvedModel) -> Result<(), AppError> {
    let merged = model.merged();
    match model.engine() {
        Some("elevenlabs") => elevenlabs::ElevenLabsRealtimeConfig::settings(&merged)?
            .validate()
            .map_err(|reason| AppError::new(AppErrorCode::AsrConfigInvalid).with_detail(reason)),
        Some("qwen-asr") => qwen::QwenConfig::settings(model)?.validate(),
        Some("openrouter") => openrouter::OpenRouterAsrConfig::settings(&merged)?.validate(),
        Some("volcengine") => doubao::DoubaoStreamingConfig::settings(model).map(|_| ()),
        _ => Ok(()),
    }
}

/// An adapter could not read its settings from a model's resolved settings.
/// A missing field is named, so [`ResolvedModel::locate`] points at the
/// provider, the model and the field; any other mismatch stays unspecific, as
/// its message may quote a value.
pub(crate) fn settings_error(error: serde_json::Error) -> AppError {
    let message = error.to_string();
    match message
        .strip_prefix("missing field `")
        .and_then(|rest| rest.split('`').next())
    {
        Some(field) => {
            AppError::new(AppErrorCode::AsrConfigFieldInvalid).with_param("field", field)
        }
        None => AppError::new(AppErrorCode::AsrConfigInvalid),
    }
}

/// Whether the provider lets the user define recognition models, which the
/// bundled catalog holds none of. Such a provider's entry is described by its
/// `request_model`; any other provider only offers built-in models.
pub(crate) fn defines_models(provider: &str) -> bool {
    provider == OPENROUTER
}

/// The provider behind the OpenRouter catalog of transcription models.
const OPENROUTER: &str = "openrouter";

/// The catalog entry of a recognition model the user defined, built from what
/// the entry says; `None` for the rest or when it names no model to ask for.
pub(crate) fn defined_entry(
    provider: &str,
    entry: &crate::config::ModelEntry,
) -> Option<ModelEntry> {
    defines_models(provider)
        .then(|| openrouter::defined_entry(entry))
        .flatten()
}

/// Resolve the selected recognition model from the catalog and open a new
/// session. Returns the session, its event receiver, and whether the overlay
/// should show a static "recording" hint (non-streaming engines produce no
/// partial results). The model's catalog entry names the engine; which models
/// exist is data, not code.
pub async fn create_engine_session(
    config: &crate::config::AppConfig,
    registry: &ModelRegistry,
    data_dir: PathBuf,
    resource_dir: PathBuf,
    hotwords: &[String],
) -> Result<(Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>, bool), AppError> {
    let model = resolve_active(config, registry, CapabilityKind::Asr)?;
    // An error names the field the settings page keeps it in.
    check_settings(&model).map_err(|error| model.locate(error))?;
    let catalog_entry = model
        .catalog_entry()
        .ok_or_else(|| AppError::new(AppErrorCode::AsrConfigInvalid))?;
    let model_id = model.id().to_string();
    let merged = model.merged();

    let (result, show_recording_hint) = match model.engine() {
        Some("qwen-asr") => {
            let params = qwen::QwenConfig::settings(&model)?;
            // Without intermediate results the overlay has nothing to show
            // while the user speaks.
            let message = qwen::message_entry(catalog_entry);
            let hint = message && !params.intermediate_result_enabled;
            let engine = qwen::QwenEngine::new(params, model.request_model(), message);
            (engine.create_session(hotwords).await, hint)
        }
        Some("elevenlabs") => {
            let settings = elevenlabs::ElevenLabsRealtimeConfig::settings(&merged)?;
            let endpoint = model
                .params()
                .get("url")
                .and_then(Json::as_str)
                .filter(|url| !url.trim().is_empty())
                .ok_or_else(|| {
                    AppError::new(AppErrorCode::AsrConfigInvalid).with_detail(format!(
                        "model {model_id}: the catalog entry declares no url"
                    ))
                })?;
            let engine = elevenlabs::ElevenLabsEngine::new(settings, endpoint);
            (engine.create_session(hotwords).await, false)
        }
        Some("openrouter") => {
            let params = openrouter::OpenRouterAsrConfig::settings(&merged)?;
            let engine = openrouter::OpenRouterEngine::new(params);
            // One-shot engine: no partials ever, always show the static hint.
            (engine.create_session(hotwords).await, true)
        }
        Some("sherpa-onnx") => {
            let engine = sherpa_onnx::SherpaOnnxEngine::new(sherpa_onnx::SherpaOnnxEngineOptions {
                data_dir,
                resource_dir,
                active_model_id: model_id.clone(),
                vad_params: config.vad_params(registry),
                global_config: config.asr_defaults_json(registry),
                model_config: Some(json_object(model.user_params())),
                stream_simulate: config.stream_simulate(registry, model.user_params()),
            });
            // Non-streaming engines without simulated streaming produce no partials.
            let show_hint = !catalog_entry.capabilities.streaming
                && !config.stream_simulate(registry, model.user_params());
            (engine.create_session(hotwords).await, show_hint)
        }
        Some("volcengine") => {
            let doubao_config = doubao::DoubaoStreamingConfig::settings(&model)?;
            let engine = doubao::DoubaoEngine::new(
                doubao_config.to_connection_config(),
                doubao_config.to_audio_config(),
                doubao_config.to_request_config(),
            );
            (engine.create_session(hotwords).await, false)
        }
        _ => return Err(AppError::new(AppErrorCode::AsrConfigInvalid)),
    };

    result
        .map_err(|error| model.locate(error))
        .map(|(session, event_rx)| (session, event_rx, show_recording_hint))
}

/// The engine that runs the selected recognition model, as its catalog entry
/// names it. `None` while nothing usable is selected. The recording layer asks
/// this instead of telling engines apart by model id.
pub(crate) fn selected_engine(
    config: &crate::config::AppConfig,
    registry: &ModelRegistry,
) -> Option<String> {
    resolve_active(config, registry, CapabilityKind::Asr)
        .ok()?
        .engine()
        .map(str::to_string)
}

/// Apply post-ASR text corrections: restore proper-noun casing that engines
/// (notably sherpa-onnx) may have lowercased, using the active hotword list.
/// Engine-agnostic and safe for every engine — engines that already preserve
/// casing have no variants to replace. `config.hotword_replace` decides whether
/// the caller invokes this at all. Keeps the recording layer out of hotword
/// text-processing internals.
pub fn apply_post_asr_corrections(text: &str, hotwords: &[String]) -> String {
    crate::hotword::restore_hotword_case(text, hotwords)
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use serde_json::json;
    use std::collections::BTreeSet;

    use super::*;
    use crate::config::fixtures;
    use crate::config::{resolve, ModelRef};
    use crate::model::CredentialScope;

    /// The field names of an adapter's settings struct.
    fn fields_of<T: Serialize + Default>() -> BTreeSet<String> {
        serde_json::to_value(T::default())
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    /// The parameters the adapter of `engine` reads.
    fn adapter_fields(engine: &str) -> BTreeSet<String> {
        match engine {
            "elevenlabs" => fields_of::<elevenlabs::ElevenLabsRealtimeConfig>(),
            "qwen-asr" => fields_of::<qwen::QwenConfig>(),
            "volcengine" => fields_of::<doubao::DoubaoStreamingConfig>(),
            "openrouter" => fields_of::<openrouter::OpenRouterAsrConfig>(),
            _ => BTreeSet::new(),
        }
    }

    /// Every built-in recognition model, resolved as a recording resolves it,
    /// and checked the way a save checks it.
    #[test]
    fn every_built_in_recognition_model_resolves_to_settings_its_engine_accepts() {
        let registry = fixtures::registry();
        let models: Vec<_> = registry
            .models
            .iter()
            .filter(|model| model.category == crate::model::ModelCategory::Asr)
            .collect();
        assert!(
            models.len() >= 5,
            "the catalog lists its recognition models"
        );
        let mut engines = BTreeSet::new();
        for entry in models {
            let provider = entry
                .provider
                .as_deref()
                .unwrap_or_else(|| panic!("{} names no provider", entry.id));
            let config = fixtures::selected(provider, CapabilityKind::Asr, &entry.id);
            let model = resolve(
                &config,
                &registry,
                CapabilityKind::Asr,
                &ModelRef::new(provider, &entry.id),
            )
            .unwrap_or_else(|error| panic!("{}: {}", entry.id, error.code));
            engines.insert(entry.engine.clone());
            // No key is set: whether one is needed is the engine's report when a
            // session starts, not a reason to refuse the model here.
            if let Err(error) = check_settings(&model) {
                let error = model.locate(error);
                panic!("{provider}/{}: {} {:?}", entry.id, error.code, error.params);
            }
            if let Some(engine) = model.engine() {
                // The local engine reads its settings as one object without a
                // struct of its own; the online engines have one each.
                if engine != "sherpa-onnx" {
                    let fields = adapter_fields(engine);
                    // What the catalog entry declares is a parameter its adapter
                    // reads; the fixed address of ElevenLabs is one exception.
                    for key in entry
                        .default_config
                        .as_ref()
                        .and_then(serde_json::Value::as_object)
                        .into_iter()
                        .flat_map(|config| config.keys())
                    {
                        assert!(
                            fields.contains(key) || (engine == "elevenlabs" && key == "url"),
                            "{}: the catalog declares {key}, which {engine} does not read",
                            entry.id
                        );
                    }
                    // What the provider declares as a credential is a field its
                    // adapter reads.
                    for scope in [CredentialScope::Shared, CredentialScope::Asr] {
                        for field in &model.catalog_provider().spec(scope).fields {
                            assert!(
                                fields.contains(&field.key),
                                "{}: credential {} is not read by {engine}",
                                entry.id,
                                field.key
                            );
                        }
                    }
                }
                // The engines that ask for a model by id the catalog supplies one.
                if matches!(engine, "elevenlabs" | "qwen-asr") {
                    assert!(model.request_model().len() > 1, "{}", entry.id);
                    assert_ne!(model.request_model(), entry.id, "{}", entry.id);
                }
            }
        }
        for engine in ["elevenlabs", "qwen-asr", "volcengine", "sherpa-onnx"] {
            assert!(engines.contains(engine), "no model for {engine}");
        }
    }

    /// An adapter that fills in nothing on its own is given every field by the
    /// catalog. A field missing here would make the model unusable.
    #[test]
    fn a_catalog_entry_declares_every_parameter_its_adapter_reads() {
        let registry = fixtures::registry();
        for entry in registry
            .models
            .iter()
            .filter(|model| matches!(model.engine.as_str(), "volcengine" | "elevenlabs"))
        {
            let provider = entry.provider.as_deref().unwrap();
            let config = fixtures::selected(provider, CapabilityKind::Asr, &entry.id);
            let model = resolve(
                &config,
                &registry,
                CapabilityKind::Asr,
                &ModelRef::new(provider, &entry.id),
            )
            .unwrap();
            let merged = model.merged();
            for field in adapter_fields(&entry.engine) {
                assert!(
                    merged.get(&field).is_some(),
                    "{provider}/{}: the catalog does not declare {field}",
                    entry.id
                );
            }
        }
    }

    /// A catalog entry that leaves out a field its adapter needs is refused
    /// when a save or a recording reads it, naming the provider, the model and
    /// the field.
    #[test]
    fn a_catalog_entry_missing_a_required_field_is_named_when_read() {
        for (provider, model_id, field) in [
            ("bytedance", "doubao-streaming", "ssd_version"),
            ("elevenlabs", "elevenlabs-realtime", "vad_threshold"),
        ] {
            let mut registry = fixtures::registry();
            registry
                .models
                .iter_mut()
                .find(|model| model.id == model_id)
                .and_then(|model| model.default_config.as_mut())
                .and_then(serde_json::Value::as_object_mut)
                .unwrap()
                .remove(field);
            let config = fixtures::selected(provider, CapabilityKind::Asr, model_id);
            let model = resolve(
                &config,
                &registry,
                CapabilityKind::Asr,
                &ModelRef::new(provider, model_id),
            )
            .unwrap();
            let error = model.locate(check_settings(&model).unwrap_err());
            assert_eq!(
                error.code,
                AppErrorCode::AsrConfigFieldInvalid,
                "{model_id}"
            );
            assert_eq!(
                error.params["field"],
                format!("providers.{provider}.asr.models.{model_id}.params.{field}")
            );
        }
    }

    #[test]
    fn every_parameter_the_catalog_declares_survives_a_round_trip_through_its_adapter() {
        // Writing each editable value back unchanged reads as the same value:
        // the catalog defaults are of the shapes the adapters accept.
        let registry = fixtures::registry();
        for entry in registry.models.iter().filter(|model| {
            model.category == crate::model::ModelCategory::Asr && model.engine != "sherpa-onnx"
        }) {
            let provider = entry.provider.as_deref().unwrap();
            let defaults = entry
                .default_config
                .as_ref()
                .and_then(serde_json::Value::as_object)
                .expect("an online entry has defaults");
            let mut params = serde_json::Map::new();
            for (key, value) in defaults {
                params.insert(key.clone(), value.clone());
            }
            let config = fixtures::selected(provider, CapabilityKind::Asr, &entry.id);
            let config = crate::config::fixtures::with_params(
                config,
                provider,
                CapabilityKind::Asr,
                &entry.id,
                serde_json::Value::Object(params),
            );
            let model = resolve(
                &config,
                &registry,
                CapabilityKind::Asr,
                &ModelRef::new(provider, &entry.id),
            )
            .unwrap();
            check_settings(&model)
                .unwrap_or_else(|error| panic!("{}: {} {:?}", entry.id, error.code, error.params));
            // Parameters the catalog declares are all the user's to set: the
            // save accepts them as written.
            assert!(json!(model.user_params()).is_object());
        }
    }

    #[test]
    fn a_local_model_needs_no_credentials_and_reads_its_shared_settings() {
        let registry = fixtures::registry();
        let entry = registry
            .models
            .iter()
            .find(|model| {
                model.engine == "sherpa-onnx" && model.category == crate::model::ModelCategory::Asr
            })
            .expect("a local model");
        let provider = entry.provider.as_deref().unwrap();
        let config = fixtures::selected(provider, CapabilityKind::Asr, &entry.id);
        let config = crate::config::fixtures::with_params(
            config,
            provider,
            CapabilityKind::Asr,
            &entry.id,
            json!({"num_threads": 4}),
        );
        let model = resolve(
            &config,
            &registry,
            CapabilityKind::Asr,
            &ModelRef::new(provider, &entry.id),
        )
        .unwrap();
        check_settings(&model).unwrap();
        assert_eq!(model.engine(), Some("sherpa-onnx"));
        assert_eq!(
            config.stream_simulate(&registry, model.user_params()),
            registry.defaults.as_ref().unwrap().asr["stream_simulate"]
                .as_bool()
                .unwrap()
        );
        // The first launch value of this build; the catalog's silero-vad
        // threshold is not what reaches the engine here.
        assert_eq!(config.vad_params(&registry).threshold, Some(0.2));
        // No credential is read for a local model.
        assert_eq!(model.credential("api_key"), None);
    }

    /// What the settings page sends for Doubao sentence recognition is saved,
    /// survives a restart, and opens the session at the sentence path on the
    /// provider's base address.
    #[tokio::test]
    #[allow(clippy::result_large_err)]
    async fn doubao_sentence_recognition_saved_by_the_page_opens_that_path() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let path = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen = path.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_hdr_async(
                stream,
                move |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                      response: tokio_tungstenite::tungstenite::handshake::server::Response| {
                    *seen.lock().unwrap() = request.uri().path().to_string();
                    assert!(request.headers().contains_key("X-Api-Key"));
                    Ok(response)
                },
            )
            .await
            .unwrap();
            use futures_util::StreamExt;
            while let Some(message) = socket.next().await {
                if !matches!(
                    message,
                    Ok(tokio_tungstenite::tungstenite::Message::Binary(_))
                ) {
                    break;
                }
            }
        });
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let manager = crate::config::ConfigManager::new(data.path(), resources.path());
        let payload = json!({
            "config_version": 2,
            "app": {},
            "providers": {
                "bytedance": {
                    "asr": {
                        "credentials": {
                            "url": format!("ws://{addr}/relay/"),
                            "api_key": "test-key",
                            "auth_mode": "v2"
                        },
                        "models": [{
                            "id": "doubao-streaming",
                            "params": {"recognition_mode": "bigmodel_nostream"}
                        }]
                    }
                }
            },
            "active": {"asr": {"provider": "bytedance", "model_id": "doubao-streaming"}, "llm": null}
        });
        manager
            .save_config(&serde_norway::to_value(payload).unwrap())
            .unwrap_or_else(|error| panic!("save failed: {} {:?}", error.code, error.params));

        let restarted = crate::config::ConfigManager::new(data.path(), resources.path());
        let config = restarted.load_config().unwrap();
        let registry = crate::model::load_registry(&config, resources.path());
        let (session, _events, _hint) = create_engine_session(
            &config,
            &registry,
            data.path().to_path_buf(),
            resources.path().to_path_buf(),
            &[],
        )
        .await
        .unwrap();
        let opened = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                let current = path.lock().unwrap().clone();
                if !current.is_empty() {
                    break current;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        session.close();
        tokio::time::timeout(std::time::Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened, "/relay/bigmodel_nostream");
    }
}
