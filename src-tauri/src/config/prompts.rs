//! Prompt templates (`prompts.json`), normalized on read.

use std::fs;
use std::path::PathBuf;

use super::app::default_hotkey_mode;

use serde::{Deserialize, Serialize};

/// `true` only for built-in templates auto-seeded into a new user's library on
/// first run. Used by `skip_serializing_if` so the field stays out of user data
/// (where it is always false) — only the bundled `prompts.json` carries `true`.
pub(super) fn is_false(b: &bool) -> bool {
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

// -- Prompt helpers --

/// Coerce a stored hotkey value into the canonical string form. Accepts the
/// new string form directly, and the legacy array form (`["A+B"]` or
/// `["A","B"]`) by joining elements with "+". Legacy numeric arrays
/// (`[29, 54, 4]`) drop their numbers → `""` (v2 user data never carries them;
/// `migration::migrate_prompts` already converted v1). Legacy compat — once
/// all user data is migrated to strings this can collapse to `as_str`.
pub(super) fn hotkey_value_to_string(v: Option<&serde_norway::Value>) -> String {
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

pub(super) fn normalize_prompt_item(item: &serde_norway::Value, index: usize) -> PromptItem {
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
pub(super) fn load_default_prompts(example_path: &Option<PathBuf>) -> Vec<PromptItem> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
