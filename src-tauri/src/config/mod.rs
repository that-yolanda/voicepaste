//! Structure of `config.yaml` and the responsibilities of its submodules.
//! `app` and `prompts` hold application and template settings, `audio` the shared
//! recognition settings, `providers` the LLM provider sections, `resolve` the ASR
//! model resolution and `manager` the reading, writing and caching of the file.

mod app;
mod audio;
mod manager;
mod prompts;
mod providers;
mod resolve;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use app::AppSettings;
pub(crate) use app::DEFAULT_HOTKEY;
pub(crate) use audio::{default_bits, default_channel, default_format, default_rate};
pub use audio::{AsrDefaults, VadParams};
pub use manager::ConfigManager;
pub use prompts::PromptItem;
#[cfg(test)]
pub use providers::LlmModelEntry;
pub use providers::{LlmConfig, ProviderConfig};
pub(crate) use resolve::{custom_asr_models_of, write_custom_asr_models};

use app::{
    default_hotkey, default_hotkey_mode, default_language, default_overlay_style, default_theme,
};
use audio::default_audio_settings;
use providers::{default_llm_provider, ModelProvidersConfig};

pub const DOUBAO_STREAMING_ID: &str = "doubao-streaming";
pub const ELEVENLABS_REALTIME_ID: &str = "elevenlabs-realtime";
pub const ELEVENLABS_SCRIBE_V3_LIVE_ID: &str = "elevenlabs-scribe-v3-live";
pub const SILERO_VAD_ID: &str = "silero-vad";
pub const ASR_DEFAULTS_ID: &str = "asr_defaults";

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
