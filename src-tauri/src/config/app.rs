//! Application settings (`app` in config.yaml): hotkeys, appearance, language and sounds.

use serde::{Deserialize, Serialize};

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

impl Default for AppSettings {
    fn default() -> Self {
        Self {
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
        }
    }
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

pub(crate) const DEFAULT_HOTKEY: &str = if cfg!(target_os = "macos") {
    "MetaLeft"
} else {
    "ControlLeft"
};

pub(super) fn default_hotkey() -> serde_norway::Value {
    serde_norway::Value::String(DEFAULT_HOTKEY.to_string())
}
pub(super) fn default_hotkey_mode() -> String {
    "toggle".to_string()
}
pub(super) fn default_true() -> bool {
    true
}
pub(super) fn default_theme() -> String {
    "system".to_string()
}
pub(super) fn default_overlay_style() -> String {
    "liquid".to_string()
}
pub(super) fn default_language() -> String {
    "auto".to_string()
}

/// Canonicalize `app.language` to one of `auto | zh-CN | en`. Unlike
/// [`normalize_choice`] this is case-preserving (`zh-CN` keeps its case) and
/// folds common hand-written variants (`zh`, `ZH_CN`, …) onto the values the
/// settings UI displays. Language *semantics* live in [`crate::lang`].
pub(super) fn normalize_language(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" => "zh-CN".to_string(),
        "en" => "en".to_string(),
        _ => "auto".to_string(),
    }
}
