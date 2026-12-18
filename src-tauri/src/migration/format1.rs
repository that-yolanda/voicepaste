//! Format 0 → 1: the conversion released with v2.1.7, run in memory as the first
//! step of the upgrade chain.

use super::report::{Code, Report};
use super::{ensure_child, kv, put_str};
use serde_norway::Value;

// Historical defaults from v2.1.6, not defaults for new configurations.
const LEGACY_DEFAULTS: &[(&str, &str)] = &[
    ("deepseek", "deepseek-flash"),
    ("openai", "gpt-6-luna"),
    ("anthropic", "claude-haiku-5-5"),
    ("gemini", "gemini-3.5-flash-lite"),
    ("openrouter", "openai/gpt-6-luna"),
    ("siliconflow", "Qwen/Qwen3.5-4B"),
    ("ollama", "qwen3.5:4b"),
];

/// Bring a config without a version number to format 1, in place. `registry`
/// is the old data-directory registry copy (`{"models": []}` when absent).
pub(super) fn upgrade_model_config(
    config: &mut Value,
    registry: &serde_json::Value,
    report: &mut Report,
) -> Result<(), String> {
    let root = config.as_mapping_mut().ok_or("config must be a mapping")?;
    if let Some(llm) = root.get_mut(kv("llm")).and_then(Value::as_mapping_mut) {
        let custom_authoritative = llm.get(kv("custom_openai")).is_some_and(Value::is_mapping);
        if llm.get(kv("custom_openai")).is_some_and(Value::is_null) {
            llm.remove(kv("custom_openai"));
        }
        if let Some(legacy) = llm.remove(kv("openai_compatible")) {
            let current = llm.entry(kv("custom_openai")).or_insert(legacy.clone());
            if let (Some(current), Some(legacy)) = (current.as_mapping_mut(), legacy.as_mapping()) {
                for (key, value) in legacy {
                    current.entry(key.clone()).or_insert(value.clone());
                }
            }
        }
        let active = llm
            .get(kv("provider"))
            .and_then(Value::as_str)
            .unwrap_or("bytedance");
        let active = if active == "openai_compatible" {
            "custom_openai"
        } else {
            active
        }
        .to_string();
        put_str(llm, "provider", &active);
        // The old top-level fields only applied to the active provider.
        for key in ["url", "api_key", "model"] {
            if let Some(value) = llm.remove(kv(key)) {
                if active == "custom_openai" && custom_authoritative {
                    continue;
                }
                let section = ensure_child(llm, &active);
                if section
                    .get(kv(key))
                    .and_then(Value::as_str)
                    .is_none_or(|v| v.trim().is_empty())
                {
                    section.insert(kv(key), value);
                }
            }
        }
        llm.remove(kv("base_url")); // Never used by the old request resolver.
        let cached = registry.get("models").and_then(serde_json::Value::as_array);
        let mut providers: Vec<String> = LEGACY_DEFAULTS.iter().map(|(p, _)| (*p).into()).collect();
        providers.extend(["bytedance".into(), "qwen".into(), "custom_openai".into()]);
        for provider in providers {
            let has_cached_models = cached.into_iter().flatten().any(|model| {
                model["category"] == "llm" && model["provider"].as_str() == Some(&provider)
            });
            if !llm.get(kv(&provider)).is_some_and(Value::is_mapping)
                && provider != active
                && !has_cached_models
            {
                continue;
            }
            let default = llm
                .get(kv("default_model"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let section = ensure_child(llm, &provider);
            if let Some(url) = section
                .get(kv("url"))
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                let trimmed = url.trim().trim_end_matches('/');
                if let Ok(mut parsed) = url::Url::parse(trimmed) {
                    if parsed
                        .path()
                        .trim_end_matches('/')
                        .ends_with("/chat/completions")
                    {
                        if parsed.query().is_some() || parsed.fragment().is_some() {
                            // Not a base URL the request path can be appended
                            // to; kept as written for the user to correct.
                            report.add(Code::LlmUrlKept, format!("llm.{provider}.url"));
                        } else {
                            let base = parsed
                                .path()
                                .trim_end_matches('/')
                                .strip_suffix("/chat/completions")
                                .unwrap()
                                .to_string();
                            parsed.set_path(&base);
                            put_str(section, "url", parsed.as_str().trim_end_matches('/'));
                        }
                    }
                }
            }
            // A single model string next to a model list is left for the
            // format 2 step, which gives it precedence over the first entry.
            let legacy_model = if section.contains_key(kv("models")) {
                None
            } else {
                section
                    .remove(kv("model"))
                    .and_then(|v| v.as_str().map(str::to_string))
                    .filter(|v| !v.trim().is_empty())
            };
            if !section.contains_key(kv("models")) {
                let presets: Vec<Value> = cached.into_iter().flatten()
                    .filter(|m| m["category"] == "llm" && m["provider"].as_str() == Some(&provider))
                    .map(|m| serde_norway::to_value(serde_json::json!({
                        "id": m["id"], "name": m["name"],
                        "model_id": m["default_config"]["model_id"].as_str().or(m["id"].as_str()).unwrap_or("")
                    })).unwrap()).collect();
                section.insert(kv("models"), Value::Sequence(presets));
                let selected = legacy_model.or_else(|| {
                    if section["models"]
                        .as_sequence()
                        .is_some_and(|v| !v.is_empty())
                    {
                        return None;
                    }
                    LEGACY_DEFAULTS
                        .iter()
                        .find(|(p, _)| *p == provider)
                        .map(|(_, m)| (*m).into())
                });
                if let Some(model) = selected {
                    let entries = section
                        .get_mut(kv("models"))
                        .unwrap()
                        .as_sequence_mut()
                        .unwrap();
                    if !entries.iter().any(|e| e["id"].as_str() == Some(&model)) {
                        entries.push(
                            serde_norway::to_value(serde_json::json!({"id": model})).unwrap(),
                        );
                    }
                    if provider == active && default.is_none() {
                        put_str(llm, "default_model", &model);
                    }
                }
            }
            let section = ensure_child(llm, &provider);
            if let Some(entries) = section
                .get_mut(kv("models"))
                .and_then(Value::as_sequence_mut)
            {
                for entry in entries.iter_mut() {
                    let Some(entry) = entry.as_mapping_mut() else {
                        continue;
                    };
                    if entry.contains_key(kv("model_id")) {
                        continue;
                    }
                    let id = entry.get(kv("id")).and_then(Value::as_str).unwrap_or("");
                    // Resolve registry aliases once, preserving IDs, names and parameters.
                    let request_id = cached
                        .into_iter()
                        .flatten()
                        .find(|m| {
                            m["category"] == "llm"
                                && m["provider"].as_str() == Some(&provider)
                                && m["id"].as_str() == Some(id)
                        })
                        .and_then(|m| m["default_config"]["model_id"].as_str())
                        .or_else(|| legacy_request_id(&provider, id));
                    if let Some(request_id) = request_id {
                        put_str(entry, "model_id", request_id);
                    }
                }
                if provider == active && default.is_none() {
                    if let Some(id) = entries
                        .first()
                        .and_then(|e| e["id"].as_str())
                        .map(str::to_string)
                    {
                        // An explicit legacy model already set the selection above.
                        if !llm.contains_key(kv("default_model")) {
                            put_str(llm, "default_model", &id);
                        }
                    }
                }
            }
        }
    }
    if let Some(providers) = root
        .get_mut(kv("model_providers"))
        .and_then(Value::as_mapping_mut)
    {
        if let Some(added) = providers
            .get_mut(kv("added"))
            .and_then(Value::as_sequence_mut)
        {
            for id in added {
                if id.as_str() == Some("openai_compatible") {
                    *id = kv("custom_openai");
                }
            }
        }
        if let Some(credentials) = providers
            .get_mut(kv("credentials"))
            .and_then(Value::as_mapping_mut)
        {
            if let Some(legacy) = credentials.remove(kv("openai_compatible")) {
                credentials.entry(kv("custom_openai")).or_insert(legacy);
            }
        }
    }
    if let Some(audio) = root.get_mut(kv("audio")).and_then(Value::as_mapping_mut) {
        for id in ["qwen-asr-message", "qwen-asr-streaming"] {
            if let Some(section) = audio.get_mut(kv(id)).and_then(Value::as_mapping_mut) {
                if let Some(old) = section.remove(kv("disfluency_removal_enabled")) {
                    section.entry(kv("enable_ddc")).or_insert(old);
                }
            }
        }
    }
    Ok(())
}

fn legacy_request_id(provider: &str, id: &str) -> Option<&'static str> {
    match (provider, id) {
        ("bytedance", "doubao-seed-1-6") => Some("doubao-seed-1-6-250615"),
        ("bytedance", "doubao-seed-1-6-flash") => Some("doubao-seed-1-6-flash-250715"),
        ("bytedance", "doubao-1-5-pro-32k") => Some("doubao-1-5-pro-32k-250115"),
        ("gemini", "gemini-3-5-flash-lite") => Some("gemini-3.5-flash-lite"),
        ("openrouter", "openrouter-gpt-6-luna") => Some("openai/gpt-6-luna"),
        ("siliconflow", "qwen3-5-4b") => Some("Qwen/Qwen3.5-4B"),
        ("ollama", "ollama-qwen3-5-4b") => Some("qwen3.5:4b"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with_llm(llm: &str) -> Value {
        let mut config = serde_norway::to_value(crate::config::AppConfig::default()).unwrap();
        config
            .as_mapping_mut()
            .unwrap()
            .remove(kv("config_version"));
        config["llm"] = serde_norway::from_str(llm).unwrap();
        config
    }

    #[test]
    fn null_custom_section_uses_legacy_but_explicit_custom_blanks_stay_blank() {
        let mut config = config_with_llm("provider: openai_compatible\ncustom_openai: null\nopenai_compatible: {model: private-model, api_key: saved-key}\n");
        upgrade_model_config(
            &mut config,
            &serde_json::json!({"models":[]}),
            &mut Report::default(),
        )
        .unwrap();
        assert_eq!(
            config["llm"]["custom_openai"]["api_key"].as_str(),
            Some("saved-key")
        );
        assert_eq!(
            config["llm"]["custom_openai"]["models"][0]["id"].as_str(),
            Some("private-model")
        );
        let mut config = config_with_llm("provider: custom_openai\napi_key: stale-key\nurl: https://stale.example/chat/completions\ncustom_openai: {api_key: '', url: '', models: []}\n");
        upgrade_model_config(
            &mut config,
            &serde_json::json!({"models":[]}),
            &mut Report::default(),
        )
        .unwrap();
        assert_eq!(config["llm"]["custom_openai"]["api_key"].as_str(), Some(""));
        assert_eq!(config["llm"]["custom_openai"]["url"].as_str(), Some(""));
    }

    #[test]
    fn implicit_defaults_are_materialized_but_explicit_empty_lists_stay_empty() {
        for (provider, model) in LEGACY_DEFAULTS {
            let mut config = config_with_llm(&format!(
                "provider: {provider}\n{provider}:\n  api_key: test-key\n"
            ));
            upgrade_model_config(
                &mut config,
                &serde_json::json!({"models":[]}),
                &mut Report::default(),
            )
            .unwrap();
            assert_eq!(
                config["llm"][*provider]["models"][0]["id"].as_str(),
                Some(*model)
            );
            assert_eq!(config["llm"]["default_model"].as_str(), Some(*model));
        }
        let mut config = config_with_llm("provider: deepseek\ndeepseek:\n  models: []\n");
        upgrade_model_config(
            &mut config,
            &serde_json::json!({"models":[]}),
            &mut Report::default(),
        )
        .unwrap();
        assert!(config["llm"]["deepseek"]["models"]
            .as_sequence()
            .unwrap()
            .is_empty());
        assert!(config["llm"].get("default_model").is_none());
    }

    #[test]
    fn model_aliases_names_parameters_and_custom_values_survive() {
        let mut config = config_with_llm("provider: bytedance\ndefault_model: doubao-seed-1-6-flash\nbytedance:\n  url: https://custom.example/v3\n  models:\n    - id: doubao-seed-1-6-flash\n      name: My label\n      params: {temperature: 0.3}\n    - id: private-model\n      model_id: private-request-id\n");
        upgrade_model_config(
            &mut config,
            &serde_json::json!({"models":[]}),
            &mut Report::default(),
        )
        .unwrap();
        let entries = &config["llm"]["bytedance"]["models"];
        assert_eq!(
            entries[0]["model_id"].as_str(),
            Some("doubao-seed-1-6-flash-250715")
        );
        assert_eq!(entries[0]["name"].as_str(), Some("My label"));
        assert_eq!(entries[0]["params"]["temperature"].as_f64(), Some(0.3));
        assert_eq!(entries[1]["model_id"].as_str(), Some("private-request-id"));
        assert_eq!(
            config["llm"]["bytedance"]["url"].as_str(),
            Some("https://custom.example/v3")
        );
    }

    #[test]
    fn cached_registry_aliases_are_materialized_before_registry_refresh() {
        let mut config = config_with_llm("provider: bytedance\nbytedance: {api_key: test-key}\n");
        let registry = serde_json::json!({"models":[
            {"id":"custom-preset", "provider":"bytedance", "category":"llm", "name":"Saved model", "default_config":{"model_id":"vendor-model-v2"}},
            {"id":"other-preset", "provider":"deepseek", "category":"llm", "name":"Other model", "default_config":{"model_id":"other-vendor-id"}}
        ]});
        upgrade_model_config(&mut config, &registry, &mut Report::default()).unwrap();
        assert_eq!(
            config["llm"]["deepseek"]["models"][0]["model_id"].as_str(),
            Some("other-vendor-id")
        );
        let entry = &config["llm"]["bytedance"]["models"][0];
        assert_eq!(entry["id"].as_str(), Some("custom-preset"));
        assert_eq!(entry["name"].as_str(), Some("Saved model"));
        assert_eq!(entry["model_id"].as_str(), Some("vendor-model-v2"));
        assert_eq!(
            config["llm"]["default_model"].as_str(),
            Some("custom-preset")
        );
    }

    #[test]
    fn qwen_legacy_field_is_converted_without_overwriting_new_value() {
        let mut config = config_with_llm("provider: qwen\nqwen: {models: []}\n");
        config["audio"]["qwen-asr-message"] =
            serde_norway::from_str("disfluency_removal_enabled: false").unwrap();
        config["audio"]["qwen-asr-streaming"] =
            serde_norway::from_str("disfluency_removal_enabled: false\nenable_ddc: true").unwrap();
        upgrade_model_config(
            &mut config,
            &serde_json::json!({"models":[]}),
            &mut Report::default(),
        )
        .unwrap();
        assert_eq!(
            config["audio"]["qwen-asr-message"]["enable_ddc"].as_bool(),
            Some(false)
        );
        assert_eq!(
            config["audio"]["qwen-asr-streaming"]["enable_ddc"].as_bool(),
            Some(true)
        );
        assert!(config["audio"]["qwen-asr-message"]
            .get("disfluency_removal_enabled")
            .is_none());
    }
}
