pub mod doubao;
pub mod elevenlabs;
pub mod openrouter;
pub mod qwen;
pub mod sherpa_onnx;

use std::path::PathBuf;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::errors::{AppError, AppErrorCode};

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

/// Resolve the configured ASR engine from the model registry and open a new
/// session. Returns the session, its event receiver, and whether the overlay
/// should show a static "recording" hint (non-streaming engines produce no
/// partial results). Centralizes engine dispatch so the recording layer stays
/// unaware of which backend (sherpa-onnx vs Doubao) is configured.
pub async fn create_engine_session(
    config: &crate::config::AppConfig,
    registry: &crate::model::ModelRegistry,
    data_dir: PathBuf,
    resource_dir: PathBuf,
    hotwords: &[String],
) -> Result<(Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>, bool), AppError> {
    let engine_model_id = config.audio_provider();
    if engine_model_id.trim().is_empty() {
        return Err(AppError::new(AppErrorCode::AsrModelNotSelected));
    }
    let entry = registry
        .models
        .iter()
        .find(|m| m.id == engine_model_id && m.category == crate::model::ModelCategory::Asr)
        .ok_or_else(|| {
            AppError::new(AppErrorCode::AsrModelNotInRegistry).with_param("model", engine_model_id)
        })?;

    let (result, show_recording_hint) = match entry.engine.as_str() {
        "qwen-asr" => {
            let merged = crate::config::AppConfig::resolve_model_config(
                registry,
                engine_model_id,
                &config.audio,
            );
            let params: qwen::QwenConfig = serde_json::from_value(merged)
                .map_err(|_| AppError::new(AppErrorCode::AsrConfigInvalid))?;
            let hint = engine_model_id == qwen::MESSAGE_ID && !params.intermediate_result_enabled;
            let engine = qwen::QwenEngine::new(params, engine_model_id)?;
            (engine.create_session(hotwords).await, hint)
        }
        "elevenlabs" => {
            let merged = crate::config::AppConfig::resolve_model_config(
                registry,
                engine_model_id,
                &config.audio,
            );
            let config = serde_json::from_value(merged).map_err(|_| {
                crate::errors::AppError::new(crate::errors::AppErrorCode::AsrConfigInvalid)
            })?;
            let engine = elevenlabs::ElevenLabsEngine::new(config);
            (engine.create_session(hotwords).await, false)
        }
        "openrouter" => {
            let merged = crate::config::AppConfig::resolve_model_config(
                registry,
                engine_model_id,
                &config.audio,
            );
            let params: openrouter::OpenRouterAsrConfig = serde_json::from_value(merged)
                .map_err(|_| AppError::new(AppErrorCode::AsrConfigInvalid))?;
            let engine = openrouter::OpenRouterEngine::new(params);
            // One-shot engine: no partials ever, always show the static hint.
            (engine.create_session(hotwords).await, true)
        }
        "sherpa-onnx" => {
            let punctuation_config = registry
                .models
                .iter()
                .find(|m| m.category == crate::model::ModelCategory::Punctuation)
                .and_then(|m| config.model_config_json(&m.id));
            let engine = sherpa_onnx::SherpaOnnxEngine::new(sherpa_onnx::SherpaOnnxEngineOptions {
                data_dir,
                resource_dir,
                active_model_id: engine_model_id.to_string(),
                vad_params: config.vad_params(registry),
                global_config: config.asr_defaults_json(registry),
                model_config: config.model_config_json(engine_model_id),
                punctuation_config,
                stream_simulate: config.stream_simulate(engine_model_id, registry),
            });
            // Non-streaming engines without simulated streaming produce no partials.
            let show_hint =
                !entry.capabilities.streaming && !config.stream_simulate(engine_model_id, registry);
            (engine.create_session(hotwords).await, show_hint)
        }
        "volcengine" if engine_model_id == crate::config::DOUBAO_STREAMING_ID => {
            let doubao_config = config.doubao_streaming_config(registry);
            let engine = doubao::DoubaoEngine::new(
                doubao_config.to_connection_config(),
                doubao_config.to_audio_config(),
                doubao_config.to_request_config(),
            );
            (engine.create_session(hotwords).await, false)
        }
        _ => return Err(AppError::new(AppErrorCode::AsrConfigInvalid)),
    };

    result.map(|(session, event_rx)| (session, event_rx, show_recording_hint))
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
mod probe_tests {
    use super::*;

    fn registry() -> crate::model::ModelRegistry {
        serde_json::from_str(include_str!("../../../registry.json")).unwrap()
    }

    #[tokio::test]
    async fn missing_or_invalid_selection_does_not_open_another_model() {
        let registry = registry();
        for (model, expected) in [
            (None, AppErrorCode::AsrModelNotSelected),
            (Some(""), AppErrorCode::AsrModelNotSelected),
            (Some("removed-model"), AppErrorCode::AsrModelNotInRegistry),
            (Some("silero-vad"), AppErrorCode::AsrModelNotInRegistry),
        ] {
            let mut config = crate::config::AppConfig::default();
            config.audio.remove("provider");
            if let Some(model) = model {
                config.audio.insert("provider".into(), model.into());
            }
            let result =
                create_engine_session(&config, &registry, PathBuf::new(), PathBuf::new(), &[])
                    .await;
            assert!(
                matches!(result, Err(error) if error.code == expected),
                "{model:?}"
            );
        }
    }
}
