use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use crate::model::{CustomAsrModel, ModelRegistry};

pub const DOUBAO_STREAMING_ID: &str = "doubao-streaming";
pub const ELEVENLABS_REALTIME_ID: &str = "elevenlabs-realtime";
pub const ELEVENLABS_SCRIBE_V3_LIVE_ID: &str = "elevenlabs-scribe-v3-live";
pub const SILERO_VAD_ID: &str = "silero-vad";
pub const ASR_DEFAULTS_ID: &str = "asr_defaults";

/// ElevenLabs model ids accepted by the realtime endpoint.
pub const ELEVENLABS_MODEL_V2: &str = "scribe_v2_realtime";
pub const ELEVENLABS_MODEL_V3_LIVE: &str = "scribe_v3_live";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ElevenLabsRealtimeConfig {
    pub model: String,
    pub api_key: String,
    pub language: String,
    pub filter_background_audio: bool,
    pub enable_ddc: bool,
    pub commit_strategy: String,
    pub vad_silence_threshold_secs: f64,
    pub vad_threshold: f64,
    pub min_speech_duration_ms: u32,
    pub min_silence_duration_ms: u32,
    pub secondary_languages: Vec<String>,
    pub enable_keyterms: bool,
    pub transcript_edit: String,
}

impl Default for ElevenLabsRealtimeConfig {
    fn default() -> Self {
        Self {
            model: ELEVENLABS_MODEL_V2.into(),
            api_key: String::new(),
            language: String::new(),
            filter_background_audio: false,
            enable_ddc: true,
            commit_strategy: "vad".into(),
            vad_silence_threshold_secs: 1.5,
            vad_threshold: 0.4,
            min_speech_duration_ms: 100,
            min_silence_duration_ms: 100,
            secondary_languages: vec![],
            enable_keyterms: false,
            transcript_edit: String::new(),
        }
    }
}

impl ElevenLabsRealtimeConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(
            self.model.as_str(),
            ELEVENLABS_MODEL_V2 | ELEVENLABS_MODEL_V3_LIVE
        ) {
            return Err(format!(
                "ElevenLabs 模型必须为 {ELEVENLABS_MODEL_V2} 或 {ELEVENLABS_MODEL_V3_LIVE}"
            ));
        }
        if !matches!(
            self.commit_strategy.as_str(),
            "manual" | "vad" | "turn_prediction"
        ) {
            return Err("ElevenLabs 文本确认方式必须为 manual、vad 或 turn_prediction".into());
        }
        if self.commit_strategy == "turn_prediction" && self.model != ELEVENLABS_MODEL_V3_LIVE {
            return Err("ElevenLabs turn_prediction 仅 scribe_v3_live 支持".into());
        }
        if self.transcript_edit.chars().count() > 2000 {
            return Err("ElevenLabs 转写编辑指令最多 2000 个字符".into());
        }
        for (name, value, min, max) in [
            (
                "分段静音时长（秒）",
                self.vad_silence_threshold_secs,
                0.3,
                3.0,
            ),
            ("VAD 阈值", self.vad_threshold, 0.1, 0.9),
            (
                "最小说话时长（ms）",
                self.min_speech_duration_ms as f64,
                50.0,
                2000.0,
            ),
            (
                "最小静音时长（ms）",
                self.min_silence_duration_ms as f64,
                50.0,
                2000.0,
            ),
        ] {
            if !value.is_finite() || !(min..=max).contains(&value) {
                return Err(format!("ElevenLabs {name}必须在 {min}–{max} 之间"));
            }
        }
        for code in std::iter::once(&self.language).chain(&self.secondary_languages) {
            let code = code.trim();
            if !code.is_empty()
                && (!(2..=3).contains(&code.len())
                    || !code.bytes().all(|c| c.is_ascii_alphabetic()))
            {
                return Err("ElevenLabs 语言须为 2 或 3 位语言代码，例如 zh、en、pol".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub config_version: u32,
    pub app: AppSettings,
    #[serde(default = "default_audio_settings")]
    pub audio: BTreeMap<String, serde_norway::Value>,
    #[serde(default)]
    pub llm: LlmConfig,
    /// Provider visibility + shared credentials (model services page).
    #[serde(default)]
    pub model_providers: ModelProvidersConfig,
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoubaoStreamingConfig {
    #[serde(default = "default_doubao_url")]
    pub url: String,
    /// Doubao console auth mode: "legacy" = App ID + Access Token,
    /// "v2" = single API Key (new Volcengine console). Defaults to legacy.
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default = "default_doubao_resource_id")]
    pub resource_id: String,
    /// New-console API Key (sent as X-Api-Key). Used only when auth_mode == "v2".
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_rate")]
    pub rate: u32,
    #[serde(default = "default_bits")]
    pub bits: u32,
    #[serde(default = "default_channel")]
    pub channel: u32,
    #[serde(default = "default_model_name")]
    pub model_name: String,
    #[serde(default = "default_doubao_model_version")]
    pub model_version: String,
    #[serde(default = "default_operation")]
    pub operation: String,
    #[serde(default)]
    pub sequence: u32,
    #[serde(default)]
    pub language: String,
    #[serde(default = "default_true")]
    pub enable_ddc: bool,
    #[serde(default = "default_true")]
    pub enable_itn: bool,
    #[serde(default)]
    pub enable_nonstream: bool,
    #[serde(default = "default_true")]
    pub enable_punc: bool,
    #[serde(default = "default_true")]
    pub show_utterances: bool,
    #[serde(default = "default_result_type")]
    pub result_type: String,
    #[serde(default)]
    pub end_window_size: Option<u32>,
    #[serde(default)]
    pub force_to_speech_time: Option<u32>,
    #[serde(default = "default_accelerate_score")]
    pub accelerate_score: Option<u32>,
    #[serde(default)]
    pub vad_segment_duration: Option<u32>,
    #[serde(default = "default_true_opt")]
    pub enable_accelerate_text: Option<bool>,
    #[serde(default = "default_ssd_version")]
    pub ssd_version: String,
    #[serde(default = "default_zh_variant")]
    pub output_zh_variant: String,
    #[serde(default = "default_empty_corpus")]
    pub corpus: Option<serde_norway::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub last_polish_prompt_id: Option<String>,
    #[serde(default = "default_hotkey")]
    pub hotkey: serde_norway::Value,
    #[serde(default = "default_hotkey_mode")]
    pub hotkey_mode: String,
    /// Raw-input stop key (toggle) or independent hold key. None is legacy.
    #[serde(default)]
    pub voice_hotkey: Option<String>,
    #[serde(default = "default_true")]
    pub remove_trailing_period: bool,
    #[serde(default = "default_true")]
    pub keep_clipboard: bool,
    #[serde(default)]
    pub keep_recordings: bool,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_overlay_style")]
    pub overlay_style: String,
    #[serde(default)]
    pub sound: Option<SoundConfig>,
    /// When true, check for beta (prerelease) updates instead of stable only.
    #[serde(default)]
    pub beta_updates: bool,
    /// UI language: `auto` (follow the OS locale), `zh-CN` or `en`.
    #[serde(default = "default_language")]
    pub language: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoundConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub start_sound: String,
    #[serde(default)]
    pub end_sound: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionConfig {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub auth_mode: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub resource_id: String,
    #[serde(default)]
    pub api_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioConfig {
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_rate")]
    pub rate: u32,
    #[serde(default = "default_bits")]
    pub bits: u32,
    #[serde(default = "default_channel")]
    pub channel: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestConfig {
    #[serde(default = "default_model_name")]
    pub model_name: String,
    #[serde(default)]
    pub model_version: String,
    #[serde(default = "default_operation")]
    pub operation: String,
    #[serde(default)]
    pub sequence: u32,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default = "default_true")]
    pub enable_itn: bool,
    #[serde(default = "default_true")]
    pub enable_punc: bool,
    #[serde(default = "default_true")]
    pub enable_ddc: bool,
    #[serde(default = "default_true")]
    pub show_utterances: bool,
    #[serde(default = "default_result_type")]
    pub result_type: String,
    #[serde(default)]
    pub end_window_size: Option<u32>,
    #[serde(default)]
    pub force_to_speech_time: Option<u32>,
    #[serde(default)]
    pub accelerate_score: Option<u32>,
    #[serde(default)]
    pub vad_segment_duration: Option<u32>,
    #[serde(default)]
    pub enable_nonstream: Option<bool>,
    #[serde(default)]
    pub enable_accelerate_text: Option<bool>,
    #[serde(default)]
    pub ssd_version: Option<String>,
    #[serde(default)]
    pub output_zh_variant: Option<String>,
    #[serde(default)]
    pub corpus: Option<serde_norway::Value>,
}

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

/// Manual reasoning tier a user can pick for a polishing model. The `none`
/// tier turns reasoning off; the other values are ordered from weakest to
/// strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

/// Tier name as written in config.yaml and sent to providers.
impl ReasoningEffort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }
}

impl std::str::FromStr for ReasoningEffort {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "none" => Self::None,
            "minimal" => Self::Minimal,
            "low" => Self::Low,
            "medium" => Self::Medium,
            "high" => Self::High,
            "xhigh" => Self::XHigh,
            "max" => Self::Max,
            _ => return Err(()),
        })
    }
}

/// Step of the automatic reasoning chain that a request fell back to. These
/// are internal to `auto_reasoning_effort`: `On` asks the provider to enable
/// reasoning without a tier, `Default` omits the reasoning parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoReasoningStep {
    Low,
    On,
    Default,
}

impl std::str::FromStr for AutoReasoningStep {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "low" => Self::Low,
            "on" => Self::On,
            "default" => Self::Default,
            _ => return Err(()),
        })
    }
}

/// Read a reasoning value without failing the whole config: an unknown or
/// mistyped value behaves like "not set". A strict parse would make
/// `read_config_from_disk` fall back to `AppConfig::default()` for every field.
fn lenient_reasoning<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr,
{
    let raw = serde_json::Value::deserialize(deserializer).ok();
    Ok(raw
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .and_then(|s| s.parse::<T>().ok()))
}

/// Per-model inference parameter overrides. Only fields the user explicitly
/// set are carried into the request body; absent fields fall back to the
/// request-building defaults in llm.rs.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LlmModelParams {
    /// Manual reasoning tier. Absent means automatic.
    #[serde(
        default,
        deserialize_with = "lenient_reasoning",
        skip_serializing_if = "Option::is_none"
    )]
    pub reasoning_effort: Option<ReasoningEffort>,
    /// Step the automatic chain last succeeded on. Only the backend records
    /// it: after a polish, and when a detection of the settings page settles.
    #[serde(
        default,
        deserialize_with = "lenient_reasoning",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_reasoning_effort: Option<AutoReasoningStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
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
fn llm_provider_section<'a>(
    config: &'a serde_norway::Value,
    provider: &str,
) -> Option<&'a serde_norway::Value> {
    config.get("llm").and_then(|llm| llm.get(provider))
}

/// The model list under `llm.<provider>.models`.
fn llm_model_entries<'a>(
    config: &'a serde_norway::Value,
    provider: &str,
) -> Option<&'a serde_norway::Sequence> {
    llm_provider_section(config, provider)?
        .get("models")?
        .as_sequence()
}

/// The same list, for writing.
fn llm_model_entries_mut<'a>(
    config: &'a mut serde_norway::Value,
    provider: &str,
) -> Option<&'a mut serde_norway::Sequence> {
    config
        .get_mut("llm")?
        .get_mut(provider)?
        .get_mut("models")?
        .as_sequence_mut()
}

fn auto_step_of(value: &serde_norway::Value) -> Option<AutoReasoningStep> {
    value.as_str().and_then(|step| step.parse().ok())
}

fn param<'a>(entry: &'a serde_norway::Value, key: &str) -> Option<&'a serde_norway::Value> {
    entry.get("params").and_then(|params| params.get(key))
}

/// The model entry a step was found for, when it still is that model: the
/// entry exists under a built-in provider's section, asks for the same request
/// string (`model_id` as stored) and has no manual tier.
fn entry_for_step<'a>(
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
fn preserve_auto_reasoning(incoming: &mut serde_norway::Value, on_disk: &serde_norway::Value) {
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
fn remove_param(entry: &mut serde_norway::Value, key: &str) {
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
fn llm_base_url(config: &serde_norway::Value, provider: &str) -> String {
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
fn set_param(entry: &mut serde_norway::Value, key: &str, value: serde_norway::Value) -> Option<()> {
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

/// `true` only for built-in templates auto-seeded into a new user's library on
/// first run. Used by `skip_serializing_if` so the field stays out of user data
/// (where it is always false) — only the bundled `prompts.json` carries `true`.
fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptItem {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// Hotkey as a `+`-joined accelerator string, e.g. `"ControlLeft+ShiftLeft"`
    /// or `"F13"`. Mirrors the main hotkey (`config.app.hotkey`) so both share
    /// `parse_hotkey_string`. Legacy array/numeric forms are normalized to this
    /// string form on read (see `hotkey_value_to_string`).
    #[serde(default)]
    pub hotkey: String,
    #[serde(default = "default_hotkey_mode")]
    pub hotkey_mode: String,
    #[serde(default)]
    pub prompt: String,
    /// Built-in classifier: true → auto-seed for new users. Stripped from user
    /// data via `skip_serializing_if`; defaults to false for user-created and
    /// legacy templates.
    #[serde(default)]
    #[serde(skip_serializing_if = "is_false")]
    pub default_add: bool,
}

// Default value functions
fn default_audio_settings() -> BTreeMap<String, serde_norway::Value> {
    BTreeMap::from([(
        "provider".into(),
        serde_norway::Value::String(String::new()),
    )])
}

pub(crate) const DEFAULT_HOTKEY: &str = if cfg!(target_os = "macos") {
    "MetaLeft"
} else {
    "ControlLeft"
};

fn default_hotkey() -> serde_norway::Value {
    serde_norway::Value::String(DEFAULT_HOTKEY.to_string())
}
fn default_hotkey_mode() -> String {
    "toggle".to_string()
}
fn default_true() -> bool {
    true
}
fn default_theme() -> String {
    "system".to_string()
}
fn default_overlay_style() -> String {
    "liquid".to_string()
}
fn default_language() -> String {
    "auto".to_string()
}
fn default_format() -> String {
    "pcm".to_string()
}
fn default_rate() -> u32 {
    16000
}
fn default_bits() -> u32 {
    16
}
fn default_channel() -> u32 {
    1
}
fn default_num_threads() -> u32 {
    2
}
fn default_asr_provider() -> String {
    "cpu".to_string()
}
fn default_hotword_llm_mode() -> String {
    "auto".to_string()
}
fn default_punctuation_mode() -> String {
    "auto".to_string()
}
fn default_vad_threshold() -> f32 {
    0.2
}
fn default_vad_min_silence() -> f32 {
    0.2
}
fn default_vad_min_speech() -> f32 {
    0.2
}
fn default_vad_max_speech() -> f32 {
    10.0
}
fn default_model_name() -> String {
    "bigmodel".to_string()
}
fn default_operation() -> String {
    "submit".to_string()
}
fn default_result_type() -> String {
    "full".to_string()
}
fn default_llm_provider() -> String {
    "bytedance".to_string()
}
fn default_doubao_url() -> String {
    "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async".to_string()
}
fn default_doubao_resource_id() -> String {
    "volc.seedasr.sauc.duration".to_string()
}
fn default_auth_mode() -> String {
    "legacy".to_string()
}
fn default_doubao_model_version() -> String {
    "400".to_string()
}
fn default_accelerate_score() -> Option<u32> {
    Some(10)
}
fn default_true_opt() -> Option<bool> {
    Some(true)
}
fn default_ssd_version() -> String {
    "200".to_string()
}
fn default_zh_variant() -> String {
    "off".to_string()
}
fn default_empty_corpus() -> Option<serde_norway::Value> {
    Some(serde_norway::Value::Mapping(serde_norway::Mapping::new()))
}

fn profile_to_json(value: &serde_norway::Value) -> Option<serde_json::Value> {
    serde_json::to_value(value).ok()
}

fn profile_has_key(value: Option<&serde_norway::Value>, key: &str) -> bool {
    value.and_then(|v| v.get(key)).is_some()
}

fn normalize_choice(value: &str, allowed: &[&str], fallback: &str) -> String {
    let normalized = value.trim().to_ascii_lowercase();
    if allowed.iter().any(|choice| *choice == normalized) {
        normalized
    } else {
        fallback.to_string()
    }
}

/// Canonicalize `app.language` to one of `auto | zh-CN | en`. Unlike
/// [`normalize_choice`] this is case-preserving (`zh-CN` keeps its case) and
/// folds common hand-written variants (`zh`, `ZH_CN`, …) onto the values the
/// settings UI displays. Language *semantics* live in [`crate::lang`].
fn normalize_language(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" => "zh-CN".to_string(),
        "en" => "en".to_string(),
        _ => "auto".to_string(),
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

impl DoubaoStreamingConfig {
    pub fn to_connection_config(&self) -> ConnectionConfig {
        ConnectionConfig {
            url: self.url.clone(),
            auth_mode: self.auth_mode.clone(),
            app_id: self.app_id.clone(),
            access_token: self.access_token.clone(),
            resource_id: self.resource_id.clone(),
            api_key: self.api_key.clone(),
        }
    }

    pub fn to_audio_config(&self) -> AudioConfig {
        AudioConfig {
            format: self.format.clone(),
            rate: self.rate,
            bits: self.bits,
            channel: self.channel,
        }
    }

    pub fn to_request_config(&self) -> RequestConfig {
        RequestConfig {
            model_name: self.model_name.clone(),
            model_version: self.model_version.clone(),
            operation: self.operation.clone(),
            sequence: self.sequence,
            language: if self.language.trim().is_empty() {
                None
            } else {
                Some(self.language.clone())
            },
            enable_itn: self.enable_itn,
            enable_punc: self.enable_punc,
            enable_ddc: self.enable_ddc,
            show_utterances: self.show_utterances,
            result_type: self.result_type.clone(),
            end_window_size: self.end_window_size,
            force_to_speech_time: self.force_to_speech_time,
            accelerate_score: self.accelerate_score,
            vad_segment_duration: self.vad_segment_duration,
            enable_nonstream: Some(self.enable_nonstream),
            enable_accelerate_text: self.enable_accelerate_text,
            ssd_version: {
                let v = self.ssd_version.trim();
                if v.is_empty() {
                    None
                } else {
                    Some(self.ssd_version.clone())
                }
            },
            output_zh_variant: {
                let v = self.output_zh_variant.trim();
                if v.is_empty() {
                    None
                } else {
                    Some(self.output_zh_variant.clone())
                }
            },
            corpus: self.corpus.clone(),
        }
    }
}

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

    pub fn model_config_json(&self, model_id: &str) -> Option<serde_json::Value> {
        self.audio.get(model_id).and_then(profile_to_json)
    }

    fn model_bool(&self, model_id: &str, key: &str, fallback: bool) -> bool {
        self.model_config_json(model_id)
            .and_then(|config| config.get(key).and_then(|v| v.as_bool()))
            .unwrap_or(fallback)
    }

    fn model_string(&self, model_id: &str, key: &str, fallback: String) -> String {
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

    /// Whether to enable simulated streaming for non-streaming models.
    pub fn stream_simulate(&self, model_id: &str, registry: &ModelRegistry) -> bool {
        self.model_bool(
            model_id,
            "stream_simulate",
            self.asr_defaults(registry).stream_simulate,
        )
    }

    pub fn hotword_replace(&self, model_id: &str, registry: &ModelRegistry) -> bool {
        self.model_bool(
            model_id,
            "hotword_replace",
            self.asr_defaults(registry).hotword_replace,
        )
    }

    pub fn hotword_llm_mode(&self, model_id: &str, registry: &ModelRegistry) -> String {
        normalize_choice(
            &self.model_string(
                model_id,
                "hotword_llm_mode",
                self.asr_defaults(registry).hotword_llm_mode(),
            ),
            &["auto", "disabled", "force"],
            "auto",
        )
    }
}

/// Merge two VadParams, with `override_` taking priority for non-None fields.
fn merge_vad_params(base: Option<VadParams>, override_: Option<VadParams>) -> Option<VadParams> {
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

impl Default for DoubaoStreamingConfig {
    fn default() -> Self {
        Self {
            url: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async".to_string(),
            auth_mode: "legacy".to_string(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: "volc.seedasr.sauc.duration".to_string(),
            api_key: String::new(),
            format: default_format(),
            rate: default_rate(),
            bits: default_bits(),
            channel: default_channel(),
            model_name: default_model_name(),
            model_version: "400".to_string(),
            operation: default_operation(),
            sequence: 0,
            language: String::new(),
            enable_ddc: true,
            enable_itn: true,
            enable_nonstream: false,
            enable_punc: true,
            show_utterances: true,
            result_type: default_result_type(),
            end_window_size: None,
            force_to_speech_time: None,
            accelerate_score: Some(10),
            vad_segment_duration: None,
            enable_accelerate_text: Some(true),
            ssd_version: "200".to_string(),
            output_zh_variant: "off".to_string(),
            corpus: Some(serde_norway::Value::Mapping(serde_norway::Mapping::new())),
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            config_version: crate::migration::CONFIG_VERSION,
            app: AppSettings {
                last_polish_prompt_id: None,
                hotkey: default_hotkey(),
                hotkey_mode: default_hotkey_mode(),
                voice_hotkey: default_hotkey().as_str().map(str::to_string),
                remove_trailing_period: true,
                keep_clipboard: true,
                keep_recordings: false,
                theme: default_theme(),
                overlay_style: default_overlay_style(),
                sound: None,
                beta_updates: false,
                language: default_language(),
            },
            audio: default_audio_settings(),
            llm: LlmConfig {
                provider: default_llm_provider(),
                default_model: None,
                deepseek: None,
                openai: None,
                anthropic: None,
                gemini: None,
                openrouter: None,
                siliconflow: None,
                ollama: None,
                bytedance: None,
                qwen: None,
                custom_openai: None,
                openai_compatible: None,
                url: None,
                api_key: None,
                base_url: None,
            },
            model_providers: ModelProvidersConfig::default(),
        }
    }
}

// -- Prompt helpers --

/// Coerce a stored hotkey value into the canonical string form. Accepts the
/// new string form directly, and the legacy array form (`["A+B"]` or
/// `["A","B"]`) by joining elements with "+". Legacy numeric arrays
/// (`[29, 54, 4]`) drop their numbers → `""` (v2 user data never carries them;
/// `migration::migrate_prompts` already converted v1). Legacy compat — once
/// all user data is migrated to strings this can collapse to `as_str`.
fn hotkey_value_to_string(v: Option<&serde_norway::Value>) -> String {
    match v {
        Some(serde_norway::Value::String(s)) => s.clone(),
        Some(serde_norway::Value::Sequence(seq)) => seq
            .iter()
            .filter_map(|x| x.as_str())
            .collect::<Vec<_>>()
            .join("+"),
        _ => String::new(),
    }
}

fn normalize_prompt_item(item: &serde_norway::Value, index: usize) -> PromptItem {
    let fallback_id = format!("prompt-{}", index + 1);

    PromptItem {
        id: item
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_id),
        title: item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        hotkey: hotkey_value_to_string(item.get("hotkey")),
        hotkey_mode: if item
            .get("hotkey_mode")
            .and_then(|v| v.as_str())
            .map(|s| s == "hold")
            .unwrap_or(false)
        {
            "hold".to_string()
        } else {
            "toggle".to_string()
        },
        prompt: item
            .get("prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        default_add: item
            .get("default_add")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    }
}

/// Load default prompts from the example file.
fn load_default_prompts(example_path: &Option<PathBuf>) -> Vec<PromptItem> {
    let path = match example_path {
        Some(p) if p.exists() => p,
        _ => return vec![],
    };

    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return vec![],
    };

    let parsed: Vec<serde_norway::Value> = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(_) => return vec![],
    };

    parsed
        .iter()
        .enumerate()
        .map(|(i, v)| normalize_prompt_item(v, i))
        .collect()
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ── DoubaoStreamingConfig defaults ───────────────────────────────────

    #[test]
    fn doubao_streaming_default_values() {
        let cfg = DoubaoStreamingConfig::default();
        assert!(cfg.url.contains("openspeech.bytedance.com"));
        assert_eq!(cfg.auth_mode, "legacy");
        assert_eq!(cfg.format, "pcm");
        assert_eq!(cfg.rate, 16000);
        assert_eq!(cfg.bits, 16);
        assert_eq!(cfg.channel, 1);
        assert_eq!(cfg.model_name, "bigmodel");
        assert_eq!(cfg.operation, "submit");
        assert!(cfg.enable_itn);
        assert!(cfg.enable_punc);
    }

    // ── DoubaoStreamingConfig conversions ────────────────────────────────

    #[test]
    fn to_connection_config_maps_fields() {
        let cfg = DoubaoStreamingConfig::default();
        let conn = cfg.to_connection_config();
        assert_eq!(conn.url, cfg.url);
        assert_eq!(conn.auth_mode, cfg.auth_mode);
        assert_eq!(conn.app_id, cfg.app_id);
        assert_eq!(conn.access_token, cfg.access_token);
        assert_eq!(conn.resource_id, cfg.resource_id);
        assert_eq!(conn.api_key, cfg.api_key);
    }

    #[test]
    fn to_audio_config_maps_fields() {
        let cfg = DoubaoStreamingConfig::default();
        let audio = cfg.to_audio_config();
        assert_eq!(audio.format, cfg.format);
        assert_eq!(audio.rate, cfg.rate);
        assert_eq!(audio.bits, cfg.bits);
        assert_eq!(audio.channel, cfg.channel);
    }

    #[test]
    fn to_request_config_empty_language_becomes_none() {
        let cfg = DoubaoStreamingConfig {
            language: String::new(),
            ..Default::default()
        };
        let req = cfg.to_request_config();
        assert_eq!(req.language, None);
    }

    #[test]
    fn to_request_config_language_preserved() {
        let cfg = DoubaoStreamingConfig {
            language: "zh".to_string(),
            ..Default::default()
        };
        let req = cfg.to_request_config();
        assert_eq!(req.language, Some("zh".to_string()));
    }

    #[test]
    fn to_request_config_language_whitespace_becomes_none() {
        let cfg = DoubaoStreamingConfig {
            language: "   ".to_string(),
            ..Default::default()
        };
        let req = cfg.to_request_config();
        assert_eq!(req.language, None);
    }

    // ── AppConfig defaults ───────────────────────────────────────────────

    #[test]
    fn app_config_default_hotkey_is_platform_modifier() {
        let cfg = AppConfig::default();
        match &cfg.app.hotkey {
            serde_norway::Value::String(s) => assert_eq!(
                s,
                if cfg!(target_os = "macos") {
                    "MetaLeft"
                } else {
                    "ControlLeft"
                }
            ),
            _ => panic!("hotkey should be a string"),
        }
    }

    #[test]
    fn app_config_default_mode_is_toggle() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.app.hotkey_mode, "toggle");
    }

    #[test]
    fn app_config_default_remove_trailing_period() {
        let cfg = AppConfig::default();
        assert!(cfg.app.remove_trailing_period);
    }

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

    // ── normalize_prompt_item ────────────────────────────────────────────

    /// Convert a serde_json::Value to serde_norway::Value for test helpers.
    fn to_norway(json: serde_json::Value) -> serde_norway::Value {
        let s = serde_json::to_string(&json).unwrap();
        serde_norway::from_str(&s).unwrap()
    }

    #[test]
    fn normalize_prompt_item_full_fields() {
        let json = serde_json::json!({
            "id": "summarize",
            "title": "Summarize",
            "prompt": "Summarize the following",
            "hotkey": ["Control+Shift+S"],
            "hotkey_mode": "hold"
        });
        let v = to_norway(json);
        let item = normalize_prompt_item(&v, 0);
        assert_eq!(item.id, "summarize");
        assert_eq!(item.title, "Summarize");
        assert_eq!(item.prompt, "Summarize the following");
        assert_eq!(item.hotkey_mode, "hold");
    }

    #[test]
    fn normalize_prompt_item_missing_id_generates_fallback() {
        let json = serde_json::json!({
            "title": "No ID",
            "prompt": "test"
        });
        let v = to_norway(json);
        let item = normalize_prompt_item(&v, 2);
        assert_eq!(item.id, "prompt-3"); // index 2 → prompt-3
    }

    #[test]
    fn normalize_prompt_item_empty_id_uses_fallback() {
        let json = serde_json::json!({
            "id": "",
            "title": "Empty ID",
            "prompt": "test"
        });
        let v = to_norway(json);
        let item = normalize_prompt_item(&v, 0);
        assert_eq!(item.id, "prompt-1");
    }

    #[test]
    fn normalize_prompt_item_default_mode_is_toggle() {
        let json = serde_json::json!({
            "id": "p1",
            "prompt": "test"
        });
        let v = to_norway(json);
        let item = normalize_prompt_item(&v, 0);
        assert_eq!(item.hotkey_mode, "toggle");
    }

    #[test]
    fn normalize_prompt_item_mode_hold() {
        let json = serde_json::json!({
            "id": "p1",
            "prompt": "test",
            "hotkey_mode": "hold"
        });
        let v = to_norway(json);
        let item = normalize_prompt_item(&v, 0);
        assert_eq!(item.hotkey_mode, "hold");
    }

    #[test]
    fn normalize_prompt_item_default_add_true() {
        let json = serde_json::json!({ "id": "p1", "default_add": true });
        let item = normalize_prompt_item(&to_norway(json), 0);
        assert!(item.default_add);
    }

    #[test]
    fn normalize_prompt_item_default_add_absent_is_false() {
        let json = serde_json::json!({ "id": "p1" });
        let item = normalize_prompt_item(&to_norway(json), 0);
        assert!(!item.default_add);
    }

    #[test]
    fn normalize_prompt_item_default_add_non_bool_is_false() {
        let json = serde_json::json!({ "id": "p1", "default_add": "yes" });
        let item = normalize_prompt_item(&to_norway(json), 0);
        assert!(!item.default_add);
    }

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

    // ── hotkey_value_to_string (legacy array → string) ─────────────────

    #[test]
    fn hotkey_value_to_string_passes_string_through() {
        let v = to_norway(serde_json::json!("ControlLeft+ShiftLeft"));
        assert_eq!(hotkey_value_to_string(Some(&v)), "ControlLeft+ShiftLeft");
    }

    #[test]
    fn hotkey_value_to_string_joins_single_element_array() {
        let v = to_norway(serde_json::json!(["Control+Space"]));
        assert_eq!(hotkey_value_to_string(Some(&v)), "Control+Space");
    }

    #[test]
    fn hotkey_value_to_string_joins_multi_element_array() {
        let v = to_norway(serde_json::json!(["ControlLeft", "ShiftLeft"]));
        assert_eq!(hotkey_value_to_string(Some(&v)), "ControlLeft+ShiftLeft");
    }

    #[test]
    fn hotkey_value_to_string_empty_array_to_empty_string() {
        let v = to_norway(serde_json::json!([]));
        assert_eq!(hotkey_value_to_string(Some(&v)), "");
    }

    #[test]
    fn hotkey_value_to_string_none_to_empty_string() {
        assert_eq!(hotkey_value_to_string(None), "");
    }

    #[test]
    fn hotkey_value_to_string_numeric_array_drops_numbers() {
        // Legacy v1 evdev arrays ([29, 54, 4]) — numbers aren't strings, so
        // they drop → "". v2 user data never carries these (migration already
        // converted); this is just defensive.
        let v = to_norway(serde_json::json!([29, 54]));
        assert_eq!(hotkey_value_to_string(Some(&v)), "");
    }

    // ── ConfigManager: first-run seeding & no-merge ─────────────────────

    #[test]
    fn bundled_defaults_seed_platform_hotkeys_and_preserve_existing_settings() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        std::fs::write(
            resources.path().join("config.yaml.example"),
            include_str!("../../config.yaml.example"),
        )
        .unwrap();
        std::fs::write(
            resources.path().join("prompts.json"),
            include_str!("../../prompts.json"),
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
mod elevenlabs_tests {
    use super::*;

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
mod hotkey_tests {
    use super::*;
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

#[cfg(test)]
mod provider_layer_tests {
    use super::*;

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
            serde_json::from_str(include_str!("../../registry.json")).unwrap();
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

#[cfg(test)]
mod reasoning_tests {
    use super::*;
    use AutoReasoningStep::{Low, On};
    use ReasoningEffort::{High, Low as LowTier, None as Off};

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
