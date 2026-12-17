//! Structure of `config.yaml` and where each concern is handled.
//!
//! - [`app`] and [`prompts`]: application and template settings.
//! - [`audio`]: recognition settings every model shares.
//! - [`providers`]: the credentials and models stored for each provider, and
//!   the selections under `active`.
//! - [`resolve`]: the one path from a selected model to the settings an engine
//!   reads, used by the runtime, by saves, by model lists and by tests.
//! - [`manager`]: reading, writing and caching the file.
//!
//! The file holds only what the user chose. Defaults come from the bundled
//! catalog (`registry.json`), which is never written.

mod app;
mod audio;
#[cfg(test)]
pub(crate) mod fixtures;
mod manager;
mod prompts;
mod providers;
mod resolve;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use app::AppSettings;
pub(crate) use app::DEFAULT_HOTKEY;
pub use audio::VadParams;
pub(crate) use audio::{default_bits, default_channel, default_format, default_rate};
pub use manager::ConfigManager;
pub(crate) use manager::{PolishSnapshot, ReasoningRequest, SaveConfigOutcome};
pub use prompts::PromptItem;
pub(crate) use providers::json_object;
#[cfg(test)]
pub use providers::CapabilityConfig;
pub use providers::{ActiveConfig, ModelEntry, ModelRef, ProviderConfig};
#[cfg(test)]
pub(crate) use resolve::resolve;
pub use resolve::{credentials as provider_credentials, resolve_active, ResolvedModel};

/// The `config_version` this build reads and writes.
///
/// Format 2 keeps providers and their models under `providers` and the
/// selections under `active`. Format 1, which scattered them over `audio`,
/// `llm` and `model_providers`, is not read: its conversion is release work
/// and `migration::run` stops startup on it rather than rewrite it.
pub const CONFIG_VERSION: u32 = 2;

pub const SILERO_VAD_ID: &str = "silero-vad";
pub const ASR_DEFAULTS_ID: &str = "asr_defaults";

/// The parsed `config.yaml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub config_version: u32,
    #[serde(default)]
    pub app: AppSettings,
    /// Recognition settings every model shares, keyed by name. Only
    /// `asr_defaults` is read.
    #[serde(default)]
    pub audio: BTreeMap<String, serde_norway::Value>,
    /// The providers the user added, keyed by id.
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderConfig>,
    /// The models in use.
    #[serde(default)]
    pub active: ActiveConfig,
}

impl AppConfig {
    /// The selected recognition model with its resolved settings.
    pub fn resolve_asr<'a>(
        &'a self,
        catalog: &'a crate::model::ModelRegistry,
    ) -> Result<ResolvedModel<'a>, crate::errors::AppError> {
        resolve_active(self, catalog, crate::model::CapabilityKind::Asr)
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: CONFIG_VERSION,
            app: AppSettings::default(),
            audio: BTreeMap::new(),
            providers: BTreeMap::new(),
            active: ActiveConfig::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::model::CapabilityKind;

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
        assert_eq!(AppConfig::default().app.hotkey_mode, "toggle");
    }

    #[test]
    fn app_config_default_remove_trailing_period() {
        assert!(AppConfig::default().app.remove_trailing_period);
    }

    #[test]
    fn a_new_install_has_no_providers_and_no_selection() {
        let cfg = AppConfig::default();
        assert!(cfg.providers.is_empty());
        assert_eq!(cfg.active, ActiveConfig::default());
        assert_eq!(cfg.selection(CapabilityKind::Asr), None);
        assert_eq!(cfg.selection(CapabilityKind::Llm), None);
        assert_eq!(cfg.config_version, CONFIG_VERSION);
    }

    #[test]
    fn format_2_sections_round_trip_and_keep_what_the_user_wrote() {
        let yaml = r#"
config_version: 2
app:
  theme: dark
audio:
  asr_defaults:
    num_threads: 4
providers:
  qwen:
    credentials:
      api_key: shared-key
    asr:
      credentials:
        url: ""
      models:
        - id: qwen-asr-message
          params:
            language: ""
  openrouter:
    credentials:
      url: https://example.test/api/v1
    llm:
      models: []
active:
  asr:
    provider: qwen
    model_id: qwen-asr-message
  llm: null
"#;
        let cfg: AppConfig = serde_norway::from_str(yaml).unwrap();
        let qwen = cfg.provider("qwen").unwrap();
        assert_eq!(qwen.credentials["api_key"], "shared-key");
        // An explicit empty string stays an empty string, not a missing field.
        assert_eq!(qwen.asr.as_ref().unwrap().credentials["url"], "");
        let model = &qwen.capability(CapabilityKind::Asr).unwrap().models()[0];
        assert_eq!(model.id, "qwen-asr-message");
        assert_eq!(model.params()["language"], "");
        assert!(model.request_model().is_none());
        // An explicit empty list stays an empty list.
        assert_eq!(
            cfg.provider("openrouter")
                .unwrap()
                .llm
                .as_ref()
                .unwrap()
                .models,
            Some(Vec::new())
        );
        assert_eq!(
            cfg.selection(CapabilityKind::Asr),
            Some(&ModelRef::new("qwen", "qwen-asr-message"))
        );
        assert_eq!(cfg.selection(CapabilityKind::Llm), None);
        let written = serde_norway::to_string(&cfg).unwrap();
        let again: AppConfig = serde_norway::from_str(&written).unwrap();
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            serde_json::to_value(&cfg).unwrap()
        );
    }

    #[test]
    fn a_missing_selection_and_an_untouched_capability_read_as_none() {
        let cfg: AppConfig = serde_norway::from_str("providers:\n  ollama: {}\n").unwrap();
        assert_eq!(cfg.active, ActiveConfig::default());
        assert!(cfg
            .provider("ollama")
            .unwrap()
            .capability(CapabilityKind::Asr)
            .is_none());
        assert!(cfg.provider("ollama").unwrap().llm.is_none());
        assert!(cfg.provider("ollama").unwrap().credentials.is_empty());
    }

    #[test]
    fn a_malformed_entry_is_an_error_instead_of_a_silently_empty_model() {
        for yaml in [
            "providers:\n  qwen:\n    asr:\n      models:\n        - name: no id\n",
            "providers:\n  qwen:\n    asr:\n      models: not a list\n",
            "providers:\n  qwen:\n    asr:\n      models:\n        - id: m\n          params: text\n",
            "active:\n  asr:\n    provider: qwen\n",
        ] {
            assert!(
                serde_norway::from_str::<AppConfig>(yaml).is_err(),
                "{yaml:?} should not parse"
            );
        }
    }
}
