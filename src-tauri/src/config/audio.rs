//! Shared recognition settings (`audio` in config.yaml): sampling, offline
//! parameters and voice activity detection, resolved against the bundled defaults.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::app::default_true;
use super::{AppConfig, ASR_DEFAULTS_ID, SILERO_VAD_ID};
use crate::model::ModelRegistry;

/// User-overridable VAD parameters stored in config.yaml.
/// All fields are `Option` so omitted values fall back to registry defaults.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VadParams {
    pub threshold: Option<f32>,
    pub min_silence_duration: Option<f32>,
    pub min_speech_duration: Option<f32>,
    pub max_speech_duration: Option<f32>,
    pub num_threads: Option<u32>,
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrDefaults {
    #[serde(default = "default_rate")]
    pub rate: u32,
    #[serde(default = "default_channel")]
    pub channel: u32,
    #[serde(default = "default_true")]
    pub stream_simulate: bool,
    #[serde(default = "default_hotword_llm_mode")]
    pub hotword_llm_mode: String,
    #[serde(default = "default_true")]
    pub hotword_replace: bool,
    #[serde(default = "default_num_threads")]
    pub num_threads: u32,
    #[serde(default = "default_asr_provider")]
    pub provider: String,
    #[serde(default = "default_punctuation_mode")]
    pub punctuation_mode: String,
    #[serde(default)]
    pub vad: AsrVadDefaults,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrVadDefaults {
    #[serde(default = "default_vad_threshold")]
    pub threshold: f32,
    #[serde(default = "default_vad_min_silence")]
    pub min_silence_duration: f32,
    #[serde(default = "default_vad_min_speech")]
    pub min_speech_duration: f32,
    #[serde(default = "default_vad_max_speech")]
    pub max_speech_duration: f32,
}

// Default value functions
pub fn default_format() -> String {
    "pcm".to_string()
}
pub fn default_rate() -> u32 {
    16000
}
pub fn default_bits() -> u32 {
    16
}
pub fn default_channel() -> u32 {
    1
}
pub(super) fn default_num_threads() -> u32 {
    2
}
pub(super) fn default_asr_provider() -> String {
    "cpu".to_string()
}
pub(super) fn default_hotword_llm_mode() -> String {
    "auto".to_string()
}
pub(super) fn default_punctuation_mode() -> String {
    "auto".to_string()
}
pub(super) fn default_vad_threshold() -> f32 {
    0.2
}
pub(super) fn default_vad_min_silence() -> f32 {
    0.2
}
pub(super) fn default_vad_min_speech() -> f32 {
    0.2
}
pub(super) fn default_vad_max_speech() -> f32 {
    10.0
}

pub(super) fn profile_has_key(value: Option<&serde_norway::Value>, key: &str) -> bool {
    value.and_then(|v| v.get(key)).is_some()
}

pub(super) fn normalize_choice(value: &str, allowed: &[&str], fallback: &str) -> String {
    let normalized = value.trim().to_ascii_lowercase();
    if allowed.iter().any(|choice| *choice == normalized) {
        normalized
    } else {
        fallback.to_string()
    }
}

impl Default for AsrVadDefaults {
    fn default() -> Self {
        Self {
            threshold: default_vad_threshold(),
            min_silence_duration: default_vad_min_silence(),
            min_speech_duration: default_vad_min_speech(),
            max_speech_duration: default_vad_max_speech(),
        }
    }
}

impl Default for AsrDefaults {
    fn default() -> Self {
        Self {
            rate: default_rate(),
            channel: default_channel(),
            stream_simulate: true,
            hotword_llm_mode: default_hotword_llm_mode(),
            hotword_replace: true,
            num_threads: default_num_threads(),
            provider: default_asr_provider(),
            punctuation_mode: default_punctuation_mode(),
            vad: AsrVadDefaults::default(),
        }
    }
}

impl AsrDefaults {
    pub fn provider(&self) -> String {
        normalize_choice(&self.provider, &["cpu", "cuda", "coreml"], "cpu")
    }

    pub fn hotword_llm_mode(&self) -> String {
        normalize_choice(
            &self.hotword_llm_mode,
            &["auto", "disabled", "force"],
            "auto",
        )
    }

    pub fn punctuation_mode(&self) -> String {
        normalize_choice(
            &self.punctuation_mode,
            &["auto", "disabled", "force"],
            "auto",
        )
    }
}

impl AppConfig {
    pub fn asr_defaults(&self, registry: &ModelRegistry) -> AsrDefaults {
        // Start from registry shared defaults
        let mut defaults: AsrDefaults = registry
            .defaults
            .as_ref()
            .and_then(|d| serde_json::from_value(d.asr.clone()).ok())
            .unwrap_or_default();

        // Overlay user config from audio.asr_defaults (only fields the user changed)
        if let Some(raw) = self.audio.get(ASR_DEFAULTS_ID) {
            if let Ok(user) = serde_norway::from_value::<AsrDefaults>(raw.clone()) {
                // Only override if the user explicitly set the field
                if let Some(v) = self.audio.get("stream_simulate").and_then(|v| v.as_bool()) {
                    defaults.stream_simulate = v;
                }
                // Merge user's asr_defaults over registry
                if profile_has_key(Some(raw), "rate") {
                    defaults.rate = user.rate;
                }
                if profile_has_key(Some(raw), "channel") {
                    defaults.channel = user.channel;
                }
                if profile_has_key(Some(raw), "stream_simulate") {
                    defaults.stream_simulate = user.stream_simulate;
                }
                if profile_has_key(Some(raw), "hotword_llm_mode") {
                    defaults.hotword_llm_mode = user.hotword_llm_mode;
                }
                if profile_has_key(Some(raw), "hotword_replace") {
                    defaults.hotword_replace = user.hotword_replace;
                }
                if profile_has_key(Some(raw), "num_threads") {
                    defaults.num_threads = user.num_threads;
                }
                if profile_has_key(Some(raw), "provider") {
                    defaults.provider = user.provider;
                }
                if profile_has_key(Some(raw), "punctuation_mode") {
                    defaults.punctuation_mode = user.punctuation_mode;
                }
                if profile_has_key(Some(raw), "vad") {
                    defaults.vad = user.vad;
                }
            }
        } else {
            // Legacy compat: audio.stream_simulate at top level
            if !profile_has_key(self.audio.get(ASR_DEFAULTS_ID), "stream_simulate") {
                if let Some(value) = self.audio.get("stream_simulate").and_then(|v| v.as_bool()) {
                    defaults.stream_simulate = value;
                }
            }
        }

        defaults.provider = defaults.provider();
        defaults.hotword_llm_mode = defaults.hotword_llm_mode();
        defaults.punctuation_mode = defaults.punctuation_mode();
        defaults
    }

    pub fn asr_defaults_json(&self, registry: &ModelRegistry) -> serde_json::Value {
        serde_json::to_value(self.asr_defaults(registry)).unwrap_or_else(|_| serde_json::json!({}))
    }

    pub fn vad_params(&self, registry: &ModelRegistry) -> VadParams {
        // Layer 1: registry shared VAD defaults
        let registry_vad: Option<VadParams> = registry
            .defaults
            .as_ref()
            .and_then(|d| serde_json::from_value(d.vad.clone()).ok());

        // Layer 2: registry silero-vad model defaults
        let silero_defaults: Option<VadParams> = registry
            .models
            .iter()
            .find(|m| m.id == SILERO_VAD_ID)
            .and_then(|m| m.default_config.as_ref())
            .and_then(|dc| serde_json::from_value(dc.clone()).ok());

        // Merge layers 1+2
        let mut params = merge_vad_params(registry_vad, silero_defaults).unwrap_or_default();

        // Merge shared asr_defaults num_threads/provider from registry
        if let Some(ref d) = registry.defaults {
            if let Ok(shared) = serde_json::from_value::<serde_json::Value>(d.asr.clone()) {
                if params.num_threads.is_none() {
                    params.num_threads = shared
                        .get("num_threads")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u32);
                }
                if params.provider.is_none() {
                    params.provider = shared
                        .get("provider")
                        .and_then(|v| v.as_str())
                        .map(|s| normalize_choice(s, &["cpu", "cuda", "coreml"], "cpu"));
                }
            }
        }

        // Layer 3: user overrides from audio.asr_defaults.vad
        let defaults = self.asr_defaults(registry);
        params.threshold = Some(defaults.vad.threshold);
        params.min_silence_duration = Some(defaults.vad.min_silence_duration);
        params.min_speech_duration = Some(defaults.vad.min_speech_duration);
        params.max_speech_duration = Some(defaults.vad.max_speech_duration);
        if let Some(nt) = params.num_threads {
            params.num_threads = Some(nt);
        }
        // num_threads and provider from asr_defaults override registry VAD
        if params.num_threads.is_none() {
            params.num_threads = Some(defaults.num_threads);
        }
        if params.provider.is_none() {
            params.provider = Some(defaults.provider());
        }

        params
    }

    /// Whether to enable simulated streaming for non-streaming models. The
    /// shared setting applies unless the user set it for this model alone.
    pub fn stream_simulate(
        &self,
        registry: &ModelRegistry,
        user_params: &BTreeMap<String, serde_norway::Value>,
    ) -> bool {
        self.model_bool(
            user_params,
            "stream_simulate",
            self.asr_defaults(registry).stream_simulate,
        )
    }

    pub fn hotword_replace(
        &self,
        registry: &ModelRegistry,
        user_params: &BTreeMap<String, serde_norway::Value>,
    ) -> bool {
        self.model_bool(
            user_params,
            "hotword_replace",
            self.asr_defaults(registry).hotword_replace,
        )
    }

    pub fn hotword_llm_mode(
        &self,
        registry: &ModelRegistry,
        user_params: &BTreeMap<String, serde_norway::Value>,
    ) -> String {
        normalize_choice(
            &self.model_string(
                user_params,
                "hotword_llm_mode",
                self.asr_defaults(registry).hotword_llm_mode(),
            ),
            &["auto", "disabled", "force"],
            "auto",
        )
    }

    fn model_bool(
        &self,
        user_params: &BTreeMap<String, serde_norway::Value>,
        key: &str,
        fallback: bool,
    ) -> bool {
        user_params
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(fallback)
    }

    fn model_string(
        &self,
        user_params: &BTreeMap<String, serde_norway::Value>,
        key: &str,
        fallback: String,
    ) -> String {
        user_params
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(ToString::to_string)
            .unwrap_or(fallback)
    }
}

/// Merge two VadParams, with `override_` taking priority for non-None fields.
pub(super) fn merge_vad_params(
    base: Option<VadParams>,
    override_: Option<VadParams>,
) -> Option<VadParams> {
    match (base, override_) {
        (None, None) => None,
        (Some(b), None) => Some(b),
        (None, Some(o)) => Some(o),
        (Some(b), Some(o)) => Some(VadParams {
            threshold: o.threshold.or(b.threshold),
            min_silence_duration: o.min_silence_duration.or(b.min_silence_duration),
            min_speech_duration: o.min_speech_duration.or(b.min_speech_duration),
            max_speech_duration: o.max_speech_duration.or(b.max_speech_duration),
            num_threads: o.num_threads.or(b.num_threads),
            provider: o.provider.or(b.provider),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── VadParams ────────────────────────────────────────────────────────

    #[test]
    fn vad_params_default_all_none() {
        let v: VadParams = serde_norway::from_str("{}").unwrap();
        assert!(v.threshold.is_none());
        assert!(v.min_silence_duration.is_none());
        assert!(v.min_speech_duration.is_none());
        assert!(v.max_speech_duration.is_none());
        assert!(v.num_threads.is_none());
    }

    #[test]
    fn vad_params_partial_deserialize() {
        let yaml = r#"
threshold: 0.5
min_silence_duration: 0.3
"#;
        let v: VadParams = serde_norway::from_str(yaml).unwrap();
        assert_eq!(v.threshold, Some(0.5));
        assert_eq!(v.min_silence_duration, Some(0.3));
        assert!(v.min_speech_duration.is_none());
    }
}
