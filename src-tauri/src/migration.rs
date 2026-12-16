//! Persisted-data migrations: Electron import and versioned config upgrades.
//!
//! ## Background
//! The app bundle changed from the Electron data dir name `voicepaste` to the
//! Tauri identifier `com.yolanda.voicepaste`, so Tauri resolves a brand-new
//! `app_data_dir()` and never sees the legacy config. Without this migration a
//! 1.x user upgrading to 2.0.0 would lose their ASR credentials, hotkeys,
//! prompt templates, hotwords and usage statistics.
//!
//! ## Design
//! - Runs before `ConfigManager::new`.
//! - `.migration_state` guards only the one-time Electron import.
//! - `config_version` guards independent, sequential config schema upgrades.
//! - Conversion stays here; runtime services consume the converted format.
//! - Config upgrades back up the original and replace it only after validation.

use crate::config::{CONFIG_VERSION, DEFAULT_HOTKEY};
use crate::hotword::HotwordManager;
use serde::{Deserialize, Serialize};
use serde_norway::{Mapping, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// Target version recorded in the migration marker.
const TARGET_VERSION: &str = "2.0.0";

/// Persisted after migration (or after deciding none is needed) so the probe
/// never repeats. Also the hook point for future versioned migrations.
#[derive(Serialize)]
struct MigrationState {
    from_version: String,
    to_version: String,
    migrated_at: String,
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Import Electron data if needed, bring the persisted config schema up to the
/// format this build reads, then move user-added ASR models out of the old
/// registry copy.
/// Must run before `ConfigManager::new`. A failed import or upgrade must stop
/// startup so old data is never read with new semantics; moving the models
/// cannot corrupt anything and is simply retried on the next launch.
pub fn run(data_dir: &Path, resource_dir: &Path) -> Result<bool, String> {
    // This build reads the current format only. Everything below either turns
    // older data into a newer format or moves it aside; none of it may run on
    // data this build cannot read, so the check comes first and writes nothing.
    check_current_format(data_dir)?;
    let imported = run_legacy(data_dir, resource_dir)?;
    let upgraded = upgrade_to_format_1(data_dir)?;
    migrate_custom_asr_models(data_dir);
    Ok(imported || upgraded)
}

/// The `config_version` of a config file. `None` when there is no file.
fn config_version(path: &Path) -> Result<Option<u64>, String> {
    let Some(content) = fs::read_to_string(path).ok() else {
        return Ok(None);
    };
    let config: Value =
        serde_norway::from_str(&content).map_err(|e| format!("parse config: {e}"))?;
    Ok(config.get("config_version").and_then(Value::as_u64))
}

/// Stop startup unless the data directory holds a config of the current format
/// or nothing yet, leaving every file as it is.
///
/// Data of an earlier format — a config without a version number (format 0), a
/// format 1 config, one that cannot be read, a copy of the old registry, or an
/// Electron installation waiting to be imported — belongs to the conversion
/// between the formats, which is release work. Nothing is imported, converted,
/// moved aside or replaced here.
fn check_current_format(data_dir: &Path) -> Result<(), String> {
    let path = data_dir.join("config.yaml");
    if path.exists() {
        let content = fs::read_to_string(&path).map_err(|e| format!("read config: {e}"))?;
        let config: Value = serde_norway::from_str(&content)
            .map_err(|e| format!("config.yaml cannot be read: {e}"))?;
        let version = config
            .get("config_version")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if version != u64::from(CONFIG_VERSION) {
            return Err(format!(
                "config.yaml is of format {version}; this build reads format {CONFIG_VERSION} and its \
                 conversion is release work. The file was left unchanged: use an isolated data directory"
            ));
        }
        return Ok(());
    }
    // No config yet. The old registry copy holds models of an earlier format,
    // which a config of this build would not read.
    if data_dir.join(LEGACY_REGISTRY_FILE).exists() {
        return Err(
            "registry.json holds models of an earlier version; moving them is release work. \
             Nothing was changed: use an isolated data directory"
                .to_string(),
        );
    }
    // A first launch of this build would import an Electron installation into
    // a config of format 0, which it then could not read.
    if !data_dir.join(".migration_state").exists() && detect_legacy_dir().is_some() {
        return Err(
            "a 1.x Electron installation was found; importing it is release work. \
             Nothing was copied: use an isolated data directory"
                .to_string(),
        );
    }
    Ok(())
}

fn run_legacy(data_dir: &Path, resource_dir: &Path) -> Result<bool, String> {
    let marker = data_dir.join(".migration_state");

    // Already handled on a previous launch — never probe again.
    if marker.exists() {
        log_migration!(debug, "marker present, skipping");
        return Ok(false);
    }

    // 2.x already configured (dev machine / reinstall) — never clobber it.
    if data_dir.join("config.yaml").exists() {
        log_migration!(info, "2.x config already exists, skipping migration");
        write_marker(&marker, "existing", TARGET_VERSION);
        return Ok(false);
    }

    // No legacy install → fresh 2.x user, nothing to port.
    let Some(legacy_dir) = detect_legacy_dir() else {
        log_migration!(info, "no 1.x install found (fresh install)");
        write_marker(&marker, "none", TARGET_VERSION);
        return Ok(false);
    };

    log_migration!(info, "migrating from 1.x: {}", legacy_dir.display());
    match migrate_all(&legacy_dir, data_dir, resource_dir) {
        Ok(()) => {
            write_marker(&marker, "1.x", TARGET_VERSION);
            log_migration!(info, "migration complete");
            Ok(true)
        }
        Err(e) => {
            log_migration!(warn, "migration failed: {e}");
            Err(e)
        }
    }
}

/// The format the first schema upgrade brings a config to. Format 2 has no
/// conversion step in this build yet; see [`run`].
const FORMAT_1: u32 = 1;

/// Upgrade persisted configuration to format 1, for a config older than that.
/// Must run before any runtime service reads it.
fn upgrade_to_format_1(data_dir: &Path) -> Result<bool, String> {
    let path = data_dir.join("config.yaml");
    if !path.exists() {
        return Ok(false);
    }
    let original = fs::read_to_string(&path).map_err(|e| format!("read config: {e}"))?;
    let mut config: Value =
        serde_norway::from_str(&original).map_err(|e| format!("parse config for upgrade: {e}"))?;
    let version = config
        .get("config_version")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if version >= u64::from(FORMAT_1) {
        return Ok(false);
    }
    let registry_path = data_dir.join("registry.json");
    let registry: serde_json::Value = if registry_path.exists() {
        serde_json::from_str(
            &fs::read_to_string(registry_path)
                .map_err(|e| format!("read registry for upgrade: {e}"))?,
        )
        .map_err(|e| format!("parse registry for upgrade: {e}"))?
    } else {
        serde_json::json!({"models": []})
    };
    upgrade_model_config(&mut config, &registry)?;
    config
        .as_mapping_mut()
        .ok_or("config must be a mapping")?
        .insert(kv("config_version"), Value::from(FORMAT_1));
    check_format_1(&config)?;
    let yaml = serde_norway::to_string(&config).map_err(|e| format!("serialize upgrade: {e}"))?;
    let backup = data_dir.join(format!("config.before-v{FORMAT_1}.yaml"));
    if !backup.exists() {
        fs::write(&backup, original).map_err(|e| format!("back up config: {e}"))?;
    }
    let pending = data_dir.join("config.upgrade.yaml");
    fs::write(&pending, yaml).map_err(|e| format!("write upgraded config: {e}"))?;
    fs::rename(&pending, &path).map_err(|e| format!("replace upgraded config: {e}"))?;
    log_migration!(info, "upgraded config schema to {FORMAT_1}");
    Ok(true)
}

/// Check the shape of a config as format 1 stores it, before an upgrade
/// replaces the file with it. This build has no type for format 1, which it
/// does not read, so the shape is spelled out: what the sections and the model
/// lists must look like for the conversion to format 2 to find its way.
fn check_format_1(config: &Value) -> Result<(), String> {
    let wrong = |what: &str| format!("validate upgraded config: {what}");
    for section in ["app", "audio", "llm", "model_providers"] {
        if config
            .get(section)
            .is_some_and(|value| !value.is_null() && !value.is_mapping())
        {
            return Err(wrong(&format!("{section} must be a mapping")));
        }
    }
    if let Some(llm) = config.get("llm").and_then(Value::as_mapping) {
        match llm.get(kv("provider")) {
            None | Some(Value::Null) | Some(Value::String(_)) => {}
            _ => return Err(wrong("llm.provider must be a string")),
        }
        for (key, value) in llm {
            let Some(key) = key.as_str() else {
                return Err(wrong("llm has a key that is not a name"));
            };
            if matches!(key, "provider" | "default_model") || value.is_null() {
                continue;
            }
            let Some(models) = value.get(kv("models")) else {
                continue;
            };
            let Some(models) = models.as_sequence() else {
                return Err(wrong(&format!("llm.{key}.models must be a list")));
            };
            if models
                .iter()
                .any(|entry| entry.get(kv("id")).and_then(Value::as_str).is_none())
            {
                return Err(wrong(&format!(
                    "llm.{key}.models lists a model without an id"
                )));
            }
        }
    }
    Ok(())
}

/// Name of the registry copy older versions kept in the data directory.
const LEGACY_REGISTRY_FILE: &str = "registry.json";
/// Where that copy goes once its user-added models are safe in `config.yaml`.
/// It is renamed rather than deleted so it can still be inspected.
const RETIRED_REGISTRY_FILE: &str = "registry.legacy";
/// A copy that cannot be parsed has nothing left to move out of it.
const INVALID_REGISTRY_FILE: &str = "registry.invalid";

/// Move the old registry copy aside, as `<stem>.json`. A file already under
/// that name is kept and the copy becomes `<stem>.1.json`, and so on: an
/// earlier copy may be the only one holding entries that were never moved
/// into `config.yaml`, and `rename` would replace it.
fn set_aside(from: &Path, stem: &str) -> std::io::Result<()> {
    let mut number = 0;
    loop {
        let suffix = if number == 0 {
            String::new()
        } else {
            format!(".{number}")
        };
        let target = from.with_file_name(format!("{stem}{suffix}.json"));
        // Claim the name before moving, so that it is never taken from a file.
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(_) => {
                return fs::rename(from, &target).inspect_err(|_| {
                    let _ = fs::remove_file(&target);
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

/// Move the ASR models a user added from the online catalog out of the old
/// user-directory `registry.json` into `config.yaml`.
///
/// Older versions copied the bundled registry into the data directory and
/// appended user-added models to that copy. The registry is now read from
/// the bundle only, so those models live in `audio.custom_models` instead.
///
/// Runs directly on the files, before a `ConfigManager` exists. It is driven
/// by the presence of the old file and safe to repeat: the file is only
/// renamed once `config.yaml` has been replaced, so a failed write leaves
/// everything for the next launch. A failure is logged, never fatal.
fn migrate_custom_asr_models(data_dir: &Path) -> bool {
    let legacy = data_dir.join(LEGACY_REGISTRY_FILE);
    let config_path = data_dir.join("config.yaml");
    // The models move into a key of format 1. A config that is already at a
    // later format has been through this step, and must not get the key back.
    let current =
        matches!(config_version(&config_path), Ok(Some(version)) if version > u64::from(FORMAT_1));
    if current || !legacy.is_file() || !config_path.is_file() {
        return false;
    }
    let content = match fs::read_to_string(&legacy) {
        Ok(content) => content,
        Err(error) => return keep_retrying(error.to_string()),
    };
    let registry = match serde_json::from_str::<serde_json::Value>(&content) {
        // Parsed as raw JSON: a strict registry parse could reject the file
        // over a field that has nothing to do with the models being moved.
        Ok(registry) => registry,
        Err(error) => {
            // Nothing can be read from it, so there is nothing left to retry.
            log_migration!(
                warn,
                "old registry.json is unreadable, setting it aside: {error}"
            );
            if let Err(error) = set_aside(&legacy, INVALID_REGISTRY_FILE) {
                log_migration!(warn, "could not set the old registry.json aside: {error}");
            }
            return false;
        }
    };
    let (models, hand_written) = legacy_models(&registry);
    match move_into_config(data_dir, &models) {
        Ok(0) => {}
        Ok(count) => log_migration!(
            info,
            "moved {count} user-added ASR model(s) from registry.json into config.yaml"
        ),
        Err(error) => return keep_retrying(error),
    }
    if let Err(error) = set_aside(&legacy, RETIRED_REGISTRY_FILE) {
        // The models are in config.yaml already; the next launch finds nothing
        // to add and retires the file again.
        log_migration!(warn, "could not rename the old registry.json: {error}");
    }
    if !hand_written.is_empty() {
        log_migration!(
            warn,
            "left {} hand-written custom entry(ies) in the old registry copy, \
             they are no longer loaded: {}",
            hand_written.len(),
            hand_written.join(", ")
        );
    }
    true
}

fn keep_retrying(error: String) -> bool {
    log_migration!(
        warn,
        "kept the old registry.json for the next launch: {error}"
    );
    false
}

/// The catalog models a legacy registry holds, plus the ids of the entries
/// marked custom that are not catalog models. Everything else in it is
/// bundled data, which the app now reads from the bundle.
fn legacy_models(registry: &serde_json::Value) -> (Vec<LegacyAsrModel>, Vec<String>) {
    fn text(value: Option<&serde_json::Value>) -> Option<&str> {
        value
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }
    fn is_custom(entry: &serde_json::Value) -> bool {
        entry.get("custom").and_then(serde_json::Value::as_bool) == Some(true)
    }
    let mut models = Vec::new();
    let mut hand_written = Vec::new();
    for entry in registry
        .get("models")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| is_custom(entry))
    {
        // Only catalog models were ever added by the app, as OpenRouter
        // entries. Anything else marked custom was hand-written and is not
        // rebuilt as a catalog model.
        if entry.get("engine").and_then(serde_json::Value::as_str) != Some("openrouter") {
            hand_written.push(text(entry.get("id")).unwrap_or("(no id)").to_string());
            continue;
        }
        let (Some(id), Some(slug)) = (
            text(entry.get("id")),
            text(entry.pointer("/default_config/model")),
        ) else {
            continue;
        };
        // The id is kept verbatim: the recording flow dispatches on its
        // prefix and the overrides are keyed by it.
        let name = text(entry.get("name")).unwrap_or(slug);
        models.push(LegacyAsrModel {
            id: id.to_string(),
            name: name.to_string(),
            model: slug.to_string(),
        });
    }
    (models, hand_written)
}

/// A model the user added from the online catalog, as format 1 stored it under
/// `audio.custom_models`: `{id, name, model}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct LegacyAsrModel {
    id: String,
    name: String,
    model: String,
}

/// The models stored under `audio.custom_models`. An entry that cannot be read
/// is an error: a write must not silently drop a model.
fn custom_models_of(config: &Value) -> Result<Vec<LegacyAsrModel>, String> {
    let unreadable = || "an entry of audio.custom_models cannot be read".to_string();
    let Some(value) = config
        .get("audio")
        .and_then(|audio| audio.get("custom_models"))
    else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    value
        .as_sequence()
        .ok_or_else(unreadable)?
        .iter()
        .map(|entry| serde_norway::from_value(entry.clone()).map_err(|_| unreadable()))
        .collect()
}

/// Store the models under `audio.custom_models`. An empty list removes the key.
fn write_custom_models(config: &mut Value, models: &[LegacyAsrModel]) -> Result<(), String> {
    if !config.is_mapping()
        || config
            .get("audio")
            .is_some_and(|audio| !audio.is_null() && !audio.is_mapping())
    {
        return Err("audio must be a mapping".to_string());
    }
    if models.is_empty() {
        if let Some(audio) = config.get_mut("audio").and_then(Value::as_mapping_mut) {
            audio.remove("custom_models");
        }
        return Ok(());
    }
    let entries = models
        .iter()
        .map(serde_norway::to_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    config["audio"]["custom_models"] = Value::Sequence(entries);
    Ok(())
}

/// Add the legacy models to `audio.custom_models`, skipping ids already there.
/// Returns how many were added; the config is only rewritten when some were.
fn move_into_config(data_dir: &Path, legacy: &[LegacyAsrModel]) -> Result<usize, String> {
    let config_path = data_dir.join("config.yaml");
    let original =
        fs::read_to_string(&config_path).map_err(|error| format!("read config: {error}"))?;
    let mut config: Value =
        serde_norway::from_str(&original).map_err(|error| format!("parse config: {error}"))?;
    let mut models =
        custom_models_of(&config).map_err(|error| format!("read the added models: {error}"))?;
    let before = models.len();
    for model in legacy {
        if models.iter().any(|known| known.id == model.id) {
            continue;
        }
        models.push(model.clone());
    }
    let added = models.len() - before;
    if added > 0 {
        write_custom_models(&mut config, &models)
            .map_err(|error| format!("write the added models: {error}"))?;
        let yaml = serde_norway::to_string(&config)
            .map_err(|error| format!("serialize config: {error}"))?;
        // Its own staging name: this runs outside the config lock and must
        // never share a file with `ConfigManager`'s writes.
        let pending = data_dir.join("config.models-migration.yaml");
        fs::write(&pending, yaml).map_err(|error| format!("write config: {error}"))?;
        fs::rename(&pending, &config_path).map_err(|error| format!("replace config: {error}"))?;
    }
    Ok(added)
}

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

fn upgrade_model_config(config: &mut Value, registry: &serde_json::Value) -> Result<(), String> {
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
                            return Err(format!("llm.{provider}.url contains a query or fragment; enter an API base URL before upgrading"));
                        }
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
            let legacy_model = section
                .remove(kv("model"))
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|v| !v.trim().is_empty());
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

fn write_marker(marker: &Path, from: &str, to: &str) {
    let state = MigrationState {
        from_version: from.to_string(),
        to_version: to.to_string(),
        migrated_at: chrono::Utc::now().to_rfc3339(),
    };
    if let Ok(json) = serde_json::to_string_pretty(&state) {
        let _ = fs::write(marker, json);
    }
}

/// Locate the legacy Electron data directory.
///
/// - macOS: `~/Library/Application Support/voicepaste/` (Electron `app.name`,
///   not the `com.yolanda.voicepaste` appId).
/// - Windows: `%APPDATA%\VoicePaste\` (electron-builder `productName`); the
///   lowercase `voicepaste` is tried as a fallback for case-sensitive volumes.
fn detect_legacy_dir() -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = if cfg!(target_os = "macos") {
        vec![dirs::home_dir()?.join("Library/Application Support/voicepaste")]
    } else if cfg!(target_os = "windows") {
        let base = dirs::config_dir()?;
        vec![base.join("VoicePaste"), base.join("voicepaste")]
    } else {
        return None;
    };
    candidates
        .into_iter()
        .find(|p| p.join("config.yaml").exists())
}

// ---------------------------------------------------------------------------
// Migration steps
// ---------------------------------------------------------------------------

/// Run every migration step. `legacy` is guaranteed (by `detect_legacy_dir`)
/// to contain a `config.yaml`; the other artifacts are optional.
fn migrate_all(legacy: &Path, data_dir: &Path, resource_dir: &Path) -> Result<(), String> {
    migrate_config(
        &legacy.join("config.yaml"),
        &data_dir.join("config.yaml"),
        resource_dir,
    )?;
    migrate_prompts(&legacy.join("prompts.json"), &data_dir.join("prompts.json"))?;
    migrate_hotwords(&legacy.join("config.yaml"), data_dir, resource_dir);
    migrate_stats(&legacy.join("stats.json"), &data_dir.join("stats.json"));
    migrate_history(&legacy.join("history"), &data_dir.join("history"));
    Ok(())
}

/// Migrate `config.yaml`: remap `connection.*` → `audio.doubao-streaming.*`,
/// copy app preferences/LLM, and convert the evdev hotkey to an accelerator.
fn migrate_config(src: &Path, dst: &Path, resource_dir: &Path) -> Result<(), String> {
    let legacy_text = fs::read_to_string(src).map_err(|e| format!("read legacy config: {e}"))?;
    let legacy: Value =
        serde_norway::from_str(&legacy_text).map_err(|e| format!("parse legacy config: {e}"))?;

    // Start from the 2.x example template so new-only fields (beta_updates,
    // asr_defaults, etc.) already exist with their defaults.
    let mut out = load_template(resource_dir);
    if !out.is_mapping() {
        out = Value::Mapping(Mapping::new());
    }

    // app section
    {
        let legacy_app = legacy.get("app").and_then(Value::as_mapping);
        let out_map = out.as_mapping_mut().expect("template is a mapping");
        migrate_app_section(legacy_app, ensure_child(out_map, "app"));
    }
    // audio section: connection.* → audio.doubao-streaming.*
    {
        let legacy_conn = legacy.get("connection").and_then(Value::as_mapping);
        let out_map = out.as_mapping_mut().expect("template is a mapping");
        migrate_audio_section(legacy_conn, ensure_child(out_map, "audio"));
    }
    // llm section: copy verbatim, dropping the obsolete `enabled` flag
    {
        let legacy_llm = legacy.get("llm").and_then(Value::as_mapping).cloned();
        if let Some(out_map) = out.as_mapping_mut() {
            migrate_llm_section(legacy_llm, out_map);
        }
    }

    // The result is a config of the format before version numbers, which
    // `upgrade_to_format_1` then versions. Keys of the template that belong to
    // a later format are not carried along: a conversion builds them itself.
    for key in ["config_version", "providers", "active"] {
        out.as_mapping_mut().unwrap().remove(kv(key));
    }
    let yaml = serde_norway::to_string(&out).map_err(|e| format!("serialize config: {e}"))?;
    fs::write(dst, yaml).map_err(|e| format!("write config: {e}"))?;
    log_migration!(info, "migrated config.yaml");
    Ok(())
}

fn migrate_app_section(legacy_app: Option<&Mapping>, app: &mut Mapping) {
    // hotkey: evdev array (or rare string) → accelerator string
    let hotkey = legacy_app
        .and_then(|m| m.get(kv("hotkey")))
        .and_then(convert_hotkey_value);
    put_str(app, "hotkey", hotkey.as_deref().unwrap_or(DEFAULT_HOTKEY));

    copy_str(legacy_app, app, "hotkey_mode");
    let voice_key = if app.get(kv("hotkey_mode")).and_then(Value::as_str) == Some("hold") {
        ""
    } else {
        hotkey.as_deref().unwrap_or(DEFAULT_HOTKEY)
    };
    put_str(app, "voice_hotkey", voice_key);
    copy_str(legacy_app, app, "theme");
    copy_str(legacy_app, app, "overlay_style");
    copy_bool(legacy_app, app, "remove_trailing_period");
    copy_bool(legacy_app, app, "keep_clipboard");

    if let Some(sound) = legacy_app
        .and_then(|m| m.get(kv("sound")))
        .and_then(Value::as_mapping)
    {
        let app_sound = ensure_child(app, "sound");
        copy_str(Some(sound), app_sound, "start_sound");
        copy_str(Some(sound), app_sound, "end_sound");
        copy_bool(Some(sound), app_sound, "enabled");
    }
}

fn migrate_audio_section(legacy_conn: Option<&Mapping>, audio: &mut Mapping) {
    if let Some(conn) = legacy_conn {
        // Preserve the model used by existing 1.x connection settings.
        put_str(audio, "provider", "doubao-streaming");
        let ds = ensure_child(audio, "doubao-streaming");
        copy_str(Some(conn), ds, "url");
        copy_str(Some(conn), ds, "app_id");
        copy_str(Some(conn), ds, "access_token");
        copy_str(Some(conn), ds, "resource_id");
        // secret_key is intentionally not migrated: it was a dead field the ASR
        // client never sent. auth_mode defaults to "legacy" via serde, so upgraded
        // 1.x users keep using App ID + Access Token without any change.
    }
}

fn migrate_llm_section(legacy_llm: Option<Mapping>, out: &mut Mapping) {
    let Some(mut llm) = legacy_llm else {
        return;
    };
    if llm.is_empty() {
        return;
    }
    llm.remove(kv("enabled")); // 2.x dropped this flag
    out.insert(kv("llm"), Value::Mapping(llm));
}

/// Migrate `prompts.json`: structure is unchanged, only each template's hotkey
/// (evdev int array) is converted to the 2.x string form. Unbound or
/// unmappable → empty string.
fn migrate_prompts(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.exists() {
        return Ok(());
    }
    let text = fs::read_to_string(src).map_err(|e| format!("read legacy prompts: {e}"))?;
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(&text).map_err(|e| format!("parse legacy prompts: {e}"))?;
    let migrated: Vec<serde_json::Value> = arr
        .into_iter()
        .map(|p| match p {
            serde_json::Value::Object(mut obj) => {
                if obj.contains_key("hotkey") {
                    obj.insert("hotkey".to_string(), convert_json_hotkey(&obj["hotkey"]));
                }
                serde_json::Value::Object(obj)
            }
            other => other,
        })
        .collect();
    let json =
        serde_json::to_string_pretty(&migrated).map_err(|e| format!("serialize prompts: {e}"))?;
    fs::write(dst, json).map_err(|e| format!("write prompts: {e}"))?;
    log_migration!(info, "migrated prompts.json");
    Ok(())
}

/// Import `request.corpus.context_hotwords` (comma-separated) into
/// `hotwords.json` via the existing `HotwordManager::import_from_legacy`
/// (dedup-safe). Best-effort: never blocks migration.
fn migrate_hotwords(legacy_config: &Path, data_dir: &Path, resource_dir: &Path) {
    let Ok(text) = fs::read_to_string(legacy_config) else {
        return;
    };
    let Ok(cfg) = serde_norway::from_str::<Value>(&text) else {
        return;
    };
    let Some(hw) = cfg
        .get("request")
        .and_then(Value::as_mapping)
        .and_then(|m| m.get("corpus"))
        .and_then(Value::as_mapping)
        .and_then(|m| m.get("context_hotwords"))
        .and_then(Value::as_str)
    else {
        return;
    };
    if hw.trim().is_empty() {
        return;
    }
    let hm = HotwordManager::new(data_dir, resource_dir);
    match hm.import_from_legacy(hw) {
        Ok(()) => log_migration!(info, "migrated hotwords"),
        Err(e) => log_migration!(warn, "hotword migration failed: {e}"),
    }
}

/// Copy `stats.json` verbatim — the 2.x schema uses identical camelCase field
/// names (see `stats.rs` serde renames), so no transformation is needed.
fn migrate_stats(src: &Path, dst: &Path) {
    if !src.exists() || dst.exists() {
        return;
    }
    match fs::copy(src, dst) {
        Ok(_) => log_migration!(info, "migrated stats.json"),
        Err(e) => log_migration!(warn, "stats copy failed: {e}"),
    }
}

/// Copy every `history/*.jsonl` file — line schema `{ts,text,chars}` is
/// identical between versions.
fn migrate_history(src_dir: &Path, dst_dir: &Path) {
    let Ok(entries) = fs::read_dir(src_dir) else {
        return;
    };
    let _ = fs::create_dir_all(dst_dir);
    let mut count = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let dst = dst_dir.join(entry.file_name());
        if !dst.exists() && fs::copy(&path, &dst).is_ok() {
            count += 1;
        }
    }
    if count > 0 {
        log_migration!(info, "migrated {count} history file(s)");
    }
}

// ---------------------------------------------------------------------------
// Hotkey conversion: evdev keycode → accelerator string
// ---------------------------------------------------------------------------

/// Convert a legacy hotkey YAML value (evdev keycode array, or rarely an
/// already-string accelerator) into a single accelerator string.
///
/// Returns `None` for unbound (empty) or unmappable combos so the caller can
/// decide on a fallback (main hotkey → `DEFAULT_HOTKEY`, prompt → empty array).
fn convert_hotkey_value(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Sequence(seq) => {
            let codes: Vec<u32> = seq
                .iter()
                .filter_map(|n| n.as_u64().map(|x| x as u32))
                .collect();
            if codes.is_empty() {
                return None;
            }
            evdev_to_accelerator(&codes)
        }
        _ => None,
    }
}

/// Convert a 1.x prompt hotkey JSON value (evdev int array) into the 2.x
/// string-array form. Unbound or unmappable → empty array.
fn convert_json_hotkey(v: &serde_json::Value) -> serde_json::Value {
    let codes: Vec<u32> = match v {
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|n| n.as_u64().map(|x| x as u32))
            .collect(),
        _ => return serde_json::Value::String(String::new()),
    };
    match evdev_to_accelerator(&codes) {
        Some(s) => serde_json::Value::String(s),
        None => serde_json::Value::String(String::new()),
    }
}

/// Convert a 1.x uIOhook keycode array (Linux evdev `input-event-codes`) into a
/// keytap accelerator string such as `"Control+Space"`.
///
/// Returns `None` when any keycode is unsupported, or when the combo does not
/// contain exactly one non-modifier key.
fn evdev_to_accelerator(keycodes: &[u32]) -> Option<String> {
    let mut mods: Vec<&str> = Vec::new();
    let mut normal: Option<&str> = None;
    for &kc in keycodes {
        match evdev_key(kc) {
            Some((name, true)) => {
                if !mods.contains(&name) {
                    mods.push(name);
                }
            }
            Some((name, false)) => {
                if normal.is_some() {
                    return None; // more than one non-modifier key
                }
                normal = Some(name);
            }
            None => {
                log_migration!(
                    warn,
                    "unsupported legacy hotkey keycode {kc}, skipping binding"
                );
                return None;
            }
        }
    }
    let normal = normal?; // need exactly one non-modifier key
    mods.push(normal);
    Some(mods.join("+"))
}

/// Map a single evdev keycode to `(accelerator token, is_modifier)`.
///
/// 1.x stored uIOhook keycodes, which follow the Linux evdev numbering
/// (e.g. `29`=LeftCtrl, `57`=Space). This is a *different* numbering from the
/// `keycode_to_key` table in `hotkey.rs` (which mixes HID/scancode values), so
/// the mapping is duplicated here intentionally rather than reused.
fn evdev_key(kc: u32) -> Option<(&'static str, bool)> {
    const MOD: bool = true;
    const NORM: bool = false;
    Some(match kc {
        // Modifiers (left/right collapse to the same token)
        29 | 97 => ("Control", MOD), // Left/Right Ctrl
        42 | 54 => ("Shift", MOD),   // Left/Right Shift
        56 | 100 => ("Alt", MOD),    // Left/Right Alt
        125 | 126 => ("Meta", MOD),  // Left/Right Meta
        // Special keys
        57 => ("Space", NORM),
        28 => ("Enter", NORM),
        15 => ("Tab", NORM),
        14 => ("Backspace", NORM),
        1 => ("Escape", NORM),
        // Arrow keys
        103 => ("Up", NORM),
        108 => ("Down", NORM),
        105 => ("Left", NORM),
        106 => ("Right", NORM),
        // Digits (KEY_0=11, KEY_1=2 .. KEY_9=10)
        2 => ("1", NORM),
        3 => ("2", NORM),
        4 => ("3", NORM),
        5 => ("4", NORM),
        6 => ("5", NORM),
        7 => ("6", NORM),
        8 => ("7", NORM),
        9 => ("8", NORM),
        10 => ("9", NORM),
        11 => ("0", NORM),
        // Function keys
        59 => ("F1", NORM),
        60 => ("F2", NORM),
        61 => ("F3", NORM),
        62 => ("F4", NORM),
        63 => ("F5", NORM),
        64 => ("F6", NORM),
        65 => ("F7", NORM),
        66 => ("F8", NORM),
        67 => ("F9", NORM),
        68 => ("F10", NORM),
        87 => ("F11", NORM),
        88 => ("F12", NORM),
        // F13-F24 are non-contiguous (evdev 183-194)
        183 => ("F13", NORM),
        184 => ("F14", NORM),
        185 => ("F15", NORM),
        186 => ("F16", NORM),
        187 => ("F17", NORM),
        188 => ("F18", NORM),
        189 => ("F19", NORM),
        190 => ("F20", NORM),
        191 => ("F21", NORM),
        192 => ("F22", NORM),
        193 => ("F23", NORM),
        194 => ("F24", NORM),
        // Letters (evdev keycodes follow the physical QWERTY layout, not the alphabet)
        30 => ("A", NORM),
        48 => ("B", NORM),
        46 => ("C", NORM),
        32 => ("D", NORM),
        18 => ("E", NORM),
        33 => ("F", NORM),
        34 => ("G", NORM),
        35 => ("H", NORM),
        23 => ("I", NORM),
        36 => ("J", NORM),
        37 => ("K", NORM),
        38 => ("L", NORM),
        50 => ("M", NORM),
        49 => ("N", NORM),
        24 => ("O", NORM),
        25 => ("P", NORM),
        16 => ("Q", NORM),
        19 => ("R", NORM),
        31 => ("S", NORM),
        20 => ("T", NORM),
        22 => ("U", NORM),
        47 => ("V", NORM),
        17 => ("W", NORM),
        45 => ("X", NORM),
        21 => ("Y", NORM),
        44 => ("Z", NORM),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// YAML helpers
// ---------------------------------------------------------------------------

fn kv(key: &str) -> Value {
    Value::String(key.to_string())
}

fn put_str(m: &mut Mapping, key: &str, val: &str) {
    m.insert(kv(key), Value::String(val.to_string()));
}

fn copy_str(src: Option<&Mapping>, dst: &mut Mapping, key: &str) {
    if let Some(v) = src.and_then(|m| m.get(kv(key))) {
        if v.as_str().is_some() {
            dst.insert(kv(key), v.clone());
        }
    }
}

fn copy_bool(src: Option<&Mapping>, dst: &mut Mapping, key: &str) {
    if let Some(v) = src.and_then(|m| m.get(kv(key))) {
        if v.as_bool().is_some() {
            dst.insert(kv(key), v.clone());
        }
    }
}

/// Borrow the child mapping under `key` (creating an empty one if missing),
/// for in-place mutation.
fn ensure_child<'a>(parent: &'a mut Mapping, key: &str) -> &'a mut Mapping {
    let k = kv(key);
    let needs_create = !parent.contains_key(&k) || !parent.get(&k).is_some_and(|v| v.is_mapping());
    if needs_create {
        parent.insert(k.clone(), Value::Mapping(Mapping::new()));
    }
    parent
        .get_mut(&k)
        .and_then(|v| v.as_mapping_mut())
        .expect("child must be a mapping")
}

fn load_template(resource_dir: &Path) -> Value {
    fs::read_to_string(resource_dir.join("config.yaml.example"))
        .ok()
        .and_then(|t| serde_norway::from_str(&t).ok())
        .unwrap_or_else(|| Value::Mapping(Mapping::new()))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_norway::Value;
    use tempfile::TempDir;

    const LEGACY_CONFIG: &str = "\
app:
  hotkey: [29, 57]
  remove_trailing_period: false
  keep_clipboard: false
  theme: light
  hotkey_mode: toggle
  overlay_style: liquid
  sound:
    enabled: true
    start_sound: \"\"
    end_sound: \"\"
connection:
  url: wss://example.com/api
  app_id: \"111\"
  access_token: tok
  secret_key: sec
  resource_id: volc.x
request:
  corpus:
    context_hotwords: \"Claude Code, Claude, mermaid\"
llm:
  enabled: false
  provider: deepseek
  deepseek:
    api_key: k
    model: m
";

    /// Build an isolated fixture: `legacy/` (1.x data) + `res/` (bundled 2.x
    /// resources) and return `(legacy_dir, data_dir, resource_dir)`.
    fn fixture() -> (PathBuf, PathBuf, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        let legacy = root.join("legacy");
        let data = root.join("data");
        let res = root.join("res");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&res).unwrap();
        fs::write(legacy.join("config.yaml"), LEGACY_CONFIG).unwrap();
        fs::write(
            res.join("config.yaml.example"),
            "app:\n  hotkey: F13\naudio:\n  provider: doubao-streaming\nllm:\n  provider: deepseek\n",
        )
        .unwrap();
        // Leak the TempDir so the paths survive the test — tests are short-lived.
        std::mem::forget(tmp);
        (legacy, data, res)
    }

    // ---- evdev_to_accelerator ----

    #[test]
    fn evdev_ctrl_space() {
        assert_eq!(
            evdev_to_accelerator(&[29, 57]).as_deref(),
            Some("Control+Space")
        );
    }

    #[test]
    fn evdev_ctrl_a() {
        assert_eq!(
            evdev_to_accelerator(&[29, 30]).as_deref(),
            Some("Control+A")
        );
    }

    #[test]
    fn evdev_ctrl_shift_s() {
        assert_eq!(
            evdev_to_accelerator(&[29, 42, 31]).as_deref(),
            Some("Control+Shift+S")
        );
    }

    #[test]
    fn evdev_f13() {
        // evdev KEY_F13 = 183 (F-keys are non-contiguous)
        assert_eq!(evdev_to_accelerator(&[183]).as_deref(), Some("F13"));
    }

    #[test]
    fn evdev_modifiers_only_is_none() {
        // Ctrl+Shift with no normal key → invalid
        assert_eq!(evdev_to_accelerator(&[29, 42]), None);
    }

    #[test]
    fn evdev_two_normal_keys_is_none() {
        assert_eq!(evdev_to_accelerator(&[29, 30, 31]), None); // Ctrl+A+B
    }

    #[test]
    fn evdev_unknown_keycode_is_none() {
        assert_eq!(evdev_to_accelerator(&[9999]), None);
    }

    #[test]
    fn evdev_dedups_repeated_modifier() {
        // Left+Right Ctrl should collapse to a single Control
        assert_eq!(
            evdev_to_accelerator(&[29, 97, 57]).as_deref(),
            Some("Control+Space")
        );
    }

    // ---- migrate_config ----

    #[test]
    fn migrate_config_maps_credentials_and_hotkey() {
        let (legacy, data, res) = fixture();
        migrate_config(&legacy.join("config.yaml"), &data.join("config.yaml"), &res).unwrap();

        let v: Value =
            serde_norway::from_str(&fs::read_to_string(data.join("config.yaml")).unwrap()).unwrap();

        // hotkey converted
        assert_eq!(
            v.get("app").unwrap().get("hotkey").unwrap().as_str(),
            Some("Control+Space")
        );
        assert_eq!(v["app"]["voice_hotkey"].as_str(), Some("Control+Space"));
        // app prefs copied
        assert_eq!(
            v.get("app").unwrap().get("theme").unwrap().as_str(),
            Some("light")
        );
        assert_eq!(
            v.get("app")
                .unwrap()
                .get("remove_trailing_period")
                .unwrap()
                .as_bool(),
            Some(false)
        );
        assert_eq!(
            v.get("app").unwrap().get("hotkey_mode").unwrap().as_str(),
            Some("toggle")
        );
        // connection → audio.doubao-streaming
        let ds = v.get("audio").unwrap().get("doubao-streaming").unwrap();
        assert_eq!(ds.get("app_id").unwrap().as_str(), Some("111"));
        assert_eq!(ds.get("access_token").unwrap().as_str(), Some("tok"));
        // secret_key is dropped during migration (dead field, never sent to ASR).
        assert!(ds.get("secret_key").is_none());
        assert_eq!(
            ds.get("url").unwrap().as_str(),
            Some("wss://example.com/api")
        );
        assert_eq!(
            v.get("audio").unwrap().get("provider").unwrap().as_str(),
            Some("doubao-streaming")
        );
        // llm copied, `enabled` dropped
        let llm = v.get("llm").unwrap().as_mapping().unwrap();
        assert!(llm.get(kv("enabled")).is_none());
        assert_eq!(llm.get(kv("provider")).unwrap().as_str(), Some("deepseek"));
    }

    #[test]
    fn legacy_hold_migration_preserves_wake_key_but_requires_new_hold_key() {
        let (legacy, data, res) = fixture();
        fs::write(
            legacy.join("config.yaml"),
            LEGACY_CONFIG.replace("hotkey_mode: toggle", "hotkey_mode: hold"),
        )
        .unwrap();
        migrate_config(&legacy.join("config.yaml"), &data.join("config.yaml"), &res).unwrap();
        let v: Value =
            serde_norway::from_str(&fs::read_to_string(data.join("config.yaml")).unwrap()).unwrap();
        assert_eq!(v["app"]["hotkey"].as_str(), Some("Control+Space"));
        assert_eq!(v["app"]["voice_hotkey"].as_str(), Some(""));
    }

    #[test]
    fn migrate_config_falls_back_to_default_hotkey_when_unmappable() {
        let (legacy, data, res) = fixture();
        // Replace hotkey with a modifiers-only combo → conversion fails → fallback.
        let cfg = LEGACY_CONFIG.replace("hotkey: [29, 57]", "hotkey: [29, 42]");
        fs::write(legacy.join("config.yaml"), cfg).unwrap();

        migrate_config(&legacy.join("config.yaml"), &data.join("config.yaml"), &res).unwrap();

        let v: Value =
            serde_norway::from_str(&fs::read_to_string(data.join("config.yaml")).unwrap()).unwrap();
        assert_eq!(
            v.get("app").unwrap().get("hotkey").unwrap().as_str(),
            Some(DEFAULT_HOTKEY)
        );
    }

    // ---- migrate_prompts ----

    #[test]
    fn migrate_prompts_converts_hotkey_arrays() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("prompts.json");
        let dst = tmp.path().join("out.json");
        // [29, 30] = Ctrl+A → "Control+A"; [] → ""; [29,42] (no normal) → ""
        fs::write(
            &src,
            r#"[
              {"id":"a","title":"A","hotkey":[29,30],"hotkey_mode":"toggle","prompt":"x"},
              {"id":"b","title":"B","hotkey":[],"hotkey_mode":"toggle","prompt":"y"},
              {"id":"c","title":"C","hotkey":[29,42],"hotkey_mode":"toggle","prompt":"z"}
            ]"#,
        )
        .unwrap();

        migrate_prompts(&src, &dst).unwrap();

        let arr: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&dst).unwrap()).unwrap();
        let arr = arr.as_array().unwrap();
        assert_eq!(arr[0]["hotkey"], serde_json::json!("Control+A"));
        assert_eq!(arr[1]["hotkey"], serde_json::json!(""));
        assert_eq!(arr[2]["hotkey"], serde_json::json!(""));
    }

    #[test]
    fn migrate_prompts_skips_when_absent() {
        let tmp = TempDir::new().unwrap();
        // Source missing → Ok, no destination written.
        assert!(
            migrate_prompts(&tmp.path().join("nope.json"), &tmp.path().join("out.json")).is_ok()
        );
        assert!(!tmp.path().join("out.json").exists());
    }

    // ---- migrate_stats / migrate_history ----

    #[test]
    fn migrate_stats_copies_verbatim() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("stats.json");
        let dst = tmp.path().join("out.json");
        fs::write(&src, r#"{"firstUsedAt":"2026-01-01","totalSessions":5,"totalCharacters":99,"dailyCounts":{}}"#).unwrap();
        migrate_stats(&src, &dst);
        assert_eq!(
            fs::read_to_string(&dst).unwrap(),
            fs::read_to_string(&src).unwrap()
        );
    }

    #[test]
    fn migrate_history_copies_jsonl_files() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("history");
        let dst = tmp.path().join("history");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("2026-06-01.jsonl"),
            "{\"ts\":\"x\",\"text\":\"a\",\"chars\":1}\n",
        )
        .unwrap();
        fs::write(
            src.join("2026-06-02.jsonl"),
            "{\"ts\":\"y\",\"text\":\"b\",\"chars\":1}\n",
        )
        .unwrap();

        migrate_history(&src, &dst);

        assert!(dst.join("2026-06-01.jsonl").exists());
        assert!(dst.join("2026-06-02.jsonl").exists());
    }

    // ---- run() skip branches (do not depend on the real home dir) ----

    #[test]
    fn run_skips_when_marker_exists() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join(".migration_state"), "{}").unwrap();
        assert!(!run(tmp.path(), tmp.path()).unwrap());
    }

    #[test]
    fn legacy_import_skips_when_target_config_exists() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("config.yaml"), "app: {}").unwrap();
        // Probe ordering: target-config check happens before legacy detection,
        // so the real home dir never matters here.
        assert!(!run_legacy(tmp.path(), tmp.path()).unwrap());
        assert!(tmp.path().join(".migration_state").exists());
    }

    // ---- migrate_all end-to-end ----

    #[test]
    fn migrate_all_ports_every_artifact() {
        let (legacy, data, res) = fixture();
        // prompts.json + stats.json + history/
        fs::write(
            legacy.join("prompts.json"),
            r#"[{"id":"p","title":"P","hotkey":[29,30],"hotkey_mode":"toggle","prompt":"hi"}]"#,
        )
        .unwrap();
        fs::write(legacy.join("stats.json"), r#"{"firstUsedAt":"2026-01-01","totalSessions":1,"totalCharacters":2,"dailyCounts":{}}"#).unwrap();
        fs::create_dir_all(legacy.join("history")).unwrap();
        fs::write(
            legacy.join("history").join("2026-06-16.jsonl"),
            "{\"ts\":\"t\",\"text\":\"x\",\"chars\":1}\n",
        )
        .unwrap();

        migrate_all(&legacy, &data, &res).unwrap();

        assert!(data.join("config.yaml").exists());
        assert!(data.join("prompts.json").exists());
        assert!(data.join("stats.json").exists());
        assert!(data.join("history").join("2026-06-16.jsonl").exists());
        // hotwords imported into hotwords.json
        let hw = fs::read_to_string(data.join("hotwords.json")).unwrap();
        assert!(hw.contains("Claude Code"));

        // config.yaml carries the credentials
        let cfg = fs::read_to_string(data.join("config.yaml")).unwrap();
        assert!(cfg.contains("wss://example.com/api"));
        assert!(cfg.contains("Control+Space"));
    }

    // ---- real-data smoke test (run locally; ignored in CI) ----

    /// Migrates the *actual* 1.x install on this machine into a temp dir and
    /// verifies the outcome. Run with:
    ///   `cargo test --lib -- --ignored migrate_real --nocapture`
    /// Ignored by default because it depends on a real legacy install existing
    /// on the host (and must never touch the live 2.x data dir).
    #[test]
    #[ignore]
    fn migrate_real_legacy_install() {
        let Some(legacy) = detect_legacy_dir() else {
            eprintln!("[skip] no 1.x install on this machine");
            return;
        };
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().to_path_buf();
        // The repo root holds config.yaml.example / hotwords.json (which a real
        // build bundles into the resource dir).
        let resource = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");

        migrate_all(&legacy, &data, &resource).unwrap();

        let cfg: Value =
            serde_norway::from_str(&fs::read_to_string(data.join("config.yaml")).unwrap()).unwrap();
        let hotkey = cfg
            .get("app")
            .and_then(|a| a.get("hotkey"))
            .and_then(Value::as_str)
            .unwrap_or("?");
        let creds_present = cfg
            .get("audio")
            .and_then(|a| a.get("doubao-streaming"))
            .and_then(Value::as_mapping)
            .map(|m| {
                m.contains_key(kv("app_id"))
                    && m.contains_key(kv("access_token"))
                    && !m.contains_key(kv("secret_key"))
            })
            .unwrap_or(false);

        println!("legacy dir           : {}", legacy.display());
        println!("app.hotkey           : {hotkey}");
        println!("doubao-streaming creds present : {creds_present}");
        println!(
            "prompts.json migrated: {}",
            data.join("prompts.json").exists()
        );
        println!(
            "stats.json migrated  : {}",
            data.join("stats.json").exists()
        );
        println!(
            "hotwords.json migrated: {}",
            data.join("hotwords.json").exists()
        );
        let history_count = fs::read_dir(data.join("history"))
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_file())
                    .count()
            })
            .unwrap_or(0);
        println!("history files migrated: {history_count}");

        // The real 1.x main hotkey [29,57] must convert to Control+Space, and
        // the Doubao credentials must port across.
        assert_eq!(hotkey, "Control+Space");
        assert!(creds_present);
        assert!(history_count > 0);
    }
}

#[cfg(test)]
mod config_upgrade_tests {
    use super::*;

    /// Opt-in smoke test for a private config; never modifies the source or
    /// logs secrets. Only a config of the format this build reads may start;
    /// any other one stops startup and is left untouched.
    #[test]
    #[ignore = "requires VOICEPASTE_UPGRADE_CONFIG pointing to a private config"]
    fn a_private_config_of_another_format_stops_startup() {
        let source = PathBuf::from(std::env::var_os("VOICEPASTE_UPGRADE_CONFIG").unwrap());
        let original = fs::read_to_string(&source).unwrap();
        let before: Value = serde_norway::from_str(&original).unwrap();
        let data = tempfile::tempdir().unwrap();
        let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        fs::write(data.path().join("config.yaml"), &original).unwrap();
        fs::write(data.path().join(".migration_state"), "{}").unwrap();
        let registry_path = source.parent().unwrap().join("registry.json");
        if registry_path.exists() {
            fs::copy(registry_path, data.path().join("registry.json")).unwrap();
        }
        let version = before["config_version"].as_u64().unwrap_or(0);
        let started = run(data.path(), &resources);
        if version == u64::from(CONFIG_VERSION) {
            assert!(!started.unwrap());
            let migrated = fs::read_to_string(data.path().join("config.yaml")).unwrap();
            assert!(migrated == original, "current config was rewritten");
            let manager = crate::config::ConfigManager::new(data.path(), &resources);
            let loaded: Value = serde_norway::to_value(manager.load_config().unwrap()).unwrap();
            assert_eq!(loaded["app"], before["app"], "app settings changed");
        } else {
            assert!(started.is_err(), "startup must not read format {version}");
            assert_eq!(
                fs::read_to_string(data.path().join("config.yaml")).unwrap(),
                original,
                "an earlier config was rewritten"
            );
            assert!(!data.path().join("config.before-v1.yaml").exists());
        }
    }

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
    fn a_format_0_config_stops_startup_without_being_converted() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(data.path().join(".migration_state"), "{}").unwrap();
        let mut config = config_with_llm("provider: openai_compatible\nurl: https://gateway.example/v1/chat/completions/\napi_key: test-key\nmodel: private-model\n");
        config["model_providers"] = serde_norway::from_str("added: [openai_compatible]\ncredentials:\n  openai_compatible: {api_key: shared-key}\n").unwrap();
        let original = serde_norway::to_string(&config).unwrap();
        fs::write(data.path().join("config.yaml"), &original).unwrap();

        let error = run(data.path(), resources.path()).unwrap_err();

        assert!(error.contains("format 0"), "{error}");
        assert_eq!(
            fs::read_to_string(data.path().join("config.yaml")).unwrap(),
            original
        );
        assert!(!data.path().join("config.before-v1.yaml").exists());
        assert!(!data.path().join("config.upgrade.yaml").exists());
        // The released upgrade itself is still there for the conversion to use.
        assert!(upgrade_to_format_1(data.path()).unwrap());
        let value: Value =
            serde_norway::from_str(&fs::read_to_string(data.path().join("config.yaml")).unwrap())
                .unwrap();
        assert_eq!(value["config_version"].as_u64(), Some(1));
        assert_eq!(value["llm"]["provider"].as_str(), Some("custom_openai"));
        assert_eq!(
            value["llm"]["custom_openai"]["url"].as_str(),
            Some("https://gateway.example/v1")
        );
        assert_eq!(
            value["llm"]["custom_openai"]["api_key"].as_str(),
            Some("test-key")
        );
        assert_eq!(
            value["llm"]["custom_openai"]["models"][0]["id"].as_str(),
            Some("private-model")
        );
        assert_eq!(
            value["llm"]["default_model"].as_str(),
            Some("private-model")
        );
        assert_eq!(
            value["model_providers"]["added"][0].as_str(),
            Some("custom_openai")
        );
        assert_eq!(
            value["model_providers"]["credentials"]["custom_openai"]["api_key"].as_str(),
            Some("shared-key")
        );
        assert!(value["llm"].get("model").is_none());
        assert!(value["llm"].get("openai_compatible").is_none());
        assert_eq!(
            fs::read_to_string(data.path().join("config.before-v1.yaml")).unwrap(),
            original
        );
        // And the second launch stops there too, without touching the file.
        let upgraded = fs::read_to_string(data.path().join("config.yaml")).unwrap();
        assert!(run(data.path(), resources.path()).is_err());
        assert_eq!(
            fs::read_to_string(data.path().join("config.yaml")).unwrap(),
            upgraded
        );
    }

    #[test]
    fn a_config_that_cannot_be_read_or_of_another_format_stops_startup() {
        let resources = tempfile::tempdir().unwrap();
        let files = [
            // Unreadable as YAML.
            "not: [valid",
            // No version number: format 0.
            "app:\n  hotkey: F13\n",
            // A later format than this build knows.
            "config_version: 3\nproviders: {}\n",
            // The version number of the wrong shape.
            "config_version: two\nproviders: {}\n",
        ];
        for content in files {
            let data = tempfile::tempdir().unwrap();
            fs::write(data.path().join("config.yaml"), content).unwrap();
            fs::write(data.path().join(".migration_state"), "{}").unwrap();

            let error = run(data.path(), resources.path()).unwrap_err();

            assert!(!error.is_empty(), "{content:?}");
            assert_eq!(
                fs::read_to_string(data.path().join("config.yaml")).unwrap(),
                content
            );
            let mut names: Vec<_> = fs::read_dir(data.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            assert_eq!(names, [".migration_state", "config.yaml"], "{content:?}");
        }
    }

    #[test]
    fn an_old_registry_copy_without_a_config_stops_startup() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let legacy = "{\"models\":[{\"id\":\"openrouter-mine\",\"custom\":true,\"engine\":\"openrouter\",\"default_config\":{\"model\":\"vendor/mine\"}}]}";
        fs::write(data.path().join("registry.json"), legacy).unwrap();

        let error = run(data.path(), resources.path()).unwrap_err();

        assert!(error.contains("registry.json"), "{error}");
        assert_eq!(
            fs::read_to_string(data.path().join("registry.json")).unwrap(),
            legacy
        );
        assert_eq!(fs::read_dir(data.path()).unwrap().count(), 1);
    }

    #[test]
    fn startup_stops_on_format_1_without_touching_a_file() {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        // What a data directory of the previous format holds: the config, a
        // marker, the old registry copy with its user-added models and prompts.
        let files = [
            (
                "config.yaml",
                "config_version: 1\naudio:\n  provider: doubao-streaming\n",
            ),
            (".migration_state", "{}"),
            (
                "registry.json",
                r#"{"models":[{"id":"openrouter-mine","custom":true,"engine":"openrouter","default_config":{"model":"vendor/mine"}}]}"#,
            ),
            ("prompts.json", "[]"),
        ];
        for (name, content) in files {
            fs::write(data.path().join(name), content).unwrap();
        }

        let error = run(data.path(), resources.path()).unwrap_err();

        assert!(error.contains("format 1"), "{error}");
        for (name, content) in files {
            assert_eq!(fs::read_to_string(data.path().join(name)).unwrap(), content);
        }
        let mut names: Vec<_> = std::fs::read_dir(data.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let mut expected: Vec<_> = files.iter().map(|(name, _)| name.to_string()).collect();
        expected.sort();
        // No backup, no retired copy and no staging file: nothing was written.
        assert_eq!(names, expected);
    }

    #[test]
    fn an_unreadable_shape_never_replaces_the_file() {
        for (shape, accepted) in [
            ("llm: text", "llm must be a mapping"),
            ("llm:\n  provider: 3\n", "llm.provider must be a string"),
            (
                "llm:\n  provider: deepseek\n  deepseek:\n    models: text\n",
                "models must be a list",
            ),
            (
                "llm:\n  provider: deepseek\n  deepseek:\n    models:\n      - name: no id\n",
                "without an id",
            ),
        ] {
            let config: Value = serde_norway::from_str(shape).unwrap();
            let error = check_format_1(&config).unwrap_err();
            assert!(
                error.contains(accepted),
                "{shape:?} was reported as {error}"
            );
        }
        let config: Value = serde_norway::from_str(
            "llm:\n  provider: deepseek\n  deepseek:\n    api_key: k\n    models:\n      - id: m\n  custom_openai: null\n",
        )
        .unwrap();
        check_format_1(&config).unwrap();
    }

    #[test]
    fn null_custom_section_uses_legacy_but_explicit_custom_blanks_stay_blank() {
        let mut config = config_with_llm("provider: openai_compatible\ncustom_openai: null\nopenai_compatible: {model: private-model, api_key: saved-key}\n");
        upgrade_model_config(&mut config, &serde_json::json!({"models":[]})).unwrap();
        assert_eq!(
            config["llm"]["custom_openai"]["api_key"].as_str(),
            Some("saved-key")
        );
        assert_eq!(
            config["llm"]["custom_openai"]["models"][0]["id"].as_str(),
            Some("private-model")
        );
        let mut config = config_with_llm("provider: custom_openai\napi_key: stale-key\nurl: https://stale.example/chat/completions\ncustom_openai: {api_key: '', url: '', models: []}\n");
        upgrade_model_config(&mut config, &serde_json::json!({"models":[]})).unwrap();
        assert_eq!(config["llm"]["custom_openai"]["api_key"].as_str(), Some(""));
        assert_eq!(config["llm"]["custom_openai"]["url"].as_str(), Some(""));
    }

    #[test]
    fn implicit_defaults_are_materialized_but_explicit_empty_lists_stay_empty() {
        for (provider, model) in LEGACY_DEFAULTS {
            let mut config = config_with_llm(&format!(
                "provider: {provider}\n{provider}:\n  api_key: test-key\n"
            ));
            upgrade_model_config(&mut config, &serde_json::json!({"models":[]})).unwrap();
            assert_eq!(
                config["llm"][*provider]["models"][0]["id"].as_str(),
                Some(*model)
            );
            assert_eq!(config["llm"]["default_model"].as_str(), Some(*model));
        }
        let mut config = config_with_llm("provider: deepseek\ndeepseek:\n  models: []\n");
        upgrade_model_config(&mut config, &serde_json::json!({"models":[]})).unwrap();
        assert!(config["llm"]["deepseek"]["models"]
            .as_sequence()
            .unwrap()
            .is_empty());
        assert!(config["llm"].get("default_model").is_none());
    }

    #[test]
    fn model_aliases_names_parameters_and_custom_values_survive() {
        let mut config = config_with_llm("provider: bytedance\ndefault_model: doubao-seed-1-6-flash\nbytedance:\n  url: https://custom.example/v3\n  models:\n    - id: doubao-seed-1-6-flash\n      name: My label\n      params: {temperature: 0.3}\n    - id: private-model\n      model_id: private-request-id\n");
        upgrade_model_config(&mut config, &serde_json::json!({"models":[]})).unwrap();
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
        upgrade_model_config(&mut config, &registry).unwrap();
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
    fn a_config_of_the_current_format_is_left_to_the_application() {
        let data = tempfile::tempdir().unwrap();
        let template = include_str!("../../config.yaml.example");
        fs::write(data.path().join("config.yaml"), template).unwrap();
        assert!(!upgrade_to_format_1(data.path()).unwrap());
        assert_eq!(
            fs::read_to_string(data.path().join("config.yaml")).unwrap(),
            template
        );
        assert!(!data.path().join("config.before-v1.yaml").exists());
    }

    #[test]
    fn failed_staged_write_preserves_original_and_backup() {
        let data = tempfile::tempdir().unwrap();
        let original = serde_norway::to_string(&config_with_llm(
            "provider: deepseek\ndeepseek: {api_key: test-key}\n",
        ))
        .unwrap();
        fs::write(data.path().join("config.yaml"), &original).unwrap();
        fs::create_dir(data.path().join("config.upgrade.yaml")).unwrap();
        assert!(upgrade_to_format_1(data.path()).is_err());
        assert_eq!(
            fs::read_to_string(data.path().join("config.yaml")).unwrap(),
            original
        );
        assert_eq!(
            fs::read_to_string(data.path().join("config.before-v1.yaml")).unwrap(),
            original
        );
    }

    #[test]
    fn failed_upgrade_leaves_original_file_and_version_untouched() {
        let data = tempfile::tempdir().unwrap();
        let config = config_with_llm("provider: custom_openai\ncustom_openai:\n  url: https://gateway.example/chat/completions?token=test\n  model: custom\n");
        let original = serde_norway::to_string(&config).unwrap();
        fs::write(data.path().join("config.yaml"), &original).unwrap();
        assert!(upgrade_to_format_1(data.path()).is_err());
        assert_eq!(
            fs::read_to_string(data.path().join("config.yaml")).unwrap(),
            original
        );
        assert!(!data.path().join("config.upgrade.yaml").exists());
    }

    #[test]
    fn qwen_legacy_field_is_converted_without_overwriting_new_value() {
        let mut config = config_with_llm("provider: qwen\nqwen: {models: []}\n");
        config["audio"]["qwen-asr-message"] =
            serde_norway::from_str("disfluency_removal_enabled: false").unwrap();
        config["audio"]["qwen-asr-streaming"] =
            serde_norway::from_str("disfluency_removal_enabled: false\nenable_ddc: true").unwrap();
        upgrade_model_config(&mut config, &serde_json::json!({"models":[]})).unwrap();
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

#[cfg(test)]
mod custom_model_migration_tests {
    use super::*;

    const WHISPER_ID: &str = "openrouter-openai-whisper-large-v3";
    const QWEN_ID: &str = "openrouter-qwen-qwen3-asr-1.7b";

    /// `config.yaml` as format 1 stored it, already selecting a user-added model.
    const FORMAT_1_CONFIG: &str = "config_version: 1\naudio:\n  provider: openrouter-openai-whisper-large-v3\n  openrouter-openai-whisper-large-v3:\n    language: en\n    temperature: 0.4\n  models:\n    - doubao-streaming\n";

    fn whisper() -> LegacyAsrModel {
        LegacyAsrModel {
            id: WHISPER_ID.into(),
            name: "Whisper Large v3".into(),
            model: "openai/whisper-large-v3".into(),
        }
    }

    fn qwen() -> LegacyAsrModel {
        LegacyAsrModel {
            id: QWEN_ID.into(),
            name: "qwen/qwen3-asr-1.7b".into(),
            model: "qwen/qwen3-asr-1.7b".into(),
        }
    }

    /// The models a config lists under `audio.custom_models`.
    fn added_models(data: &tempfile::TempDir) -> Vec<LegacyAsrModel> {
        let config: Value = serde_norway::from_str(&read(data, "config.yaml")).unwrap();
        custom_models_of(&config).unwrap()
    }

    /// What an older version left behind: a `config.yaml` of format 1 that
    /// already selects a user-added model, and a `registry.json` copy holding it.
    fn legacy_install() -> (tempfile::TempDir, tempfile::TempDir) {
        let data = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        fs::write(data.path().join("config.yaml"), FORMAT_1_CONFIG).unwrap();
        let mut registry = crate::model::bundled_registry(resources.path());
        // As the older version wrote the copy: the slug under `default_config.model`.
        let mut whisper =
            crate::asr::openrouter::custom_entry("openai/whisper-large-v3", "Whisper Large v3");
        whisper.default_config = Some(serde_json::json!({"model": "openai/whisper-large-v3"}));
        registry.models.push(whisper);
        // Added without a name: the slug is what the model was shown as.
        let mut nameless = crate::asr::openrouter::custom_entry("qwen/qwen3-asr-1.7b", "  ");
        nameless.default_config = Some(serde_json::json!({"model": "qwen/qwen3-asr-1.7b"}));
        registry.models.push(nameless);
        write_registry(&data, &registry);
        (data, resources)
    }

    fn write_registry(data: &tempfile::TempDir, registry: &crate::model::ModelRegistry) {
        fs::write(
            data.path().join("registry.json"),
            serde_json::to_string_pretty(registry).unwrap(),
        )
        .unwrap();
    }

    fn read(data: &tempfile::TempDir, name: &str) -> String {
        fs::read_to_string(data.path().join(name)).unwrap()
    }

    fn file_names(data: &tempfile::TempDir) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(data.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn user_added_models_move_into_config() {
        let (data, _resources) = legacy_install();
        assert!(!read(&data, "config.yaml").contains("custom_models"));

        assert!(migrate_custom_asr_models(data.path()));

        // The definition lives in config.yaml again; a restart reads it back.
        assert_eq!(added_models(&data), vec![whisper(), qwen()]);
        // The selection and the model's settings were already in config.yaml.
        let config: Value = serde_norway::from_str(&read(&data, "config.yaml")).unwrap();
        assert_eq!(config["audio"]["provider"].as_str(), Some(WHISPER_ID));
        assert_eq!(config["audio"][WHISPER_ID]["language"].as_str(), Some("en"));
        assert_eq!(
            config["audio"][WHISPER_ID]["temperature"].as_f64(),
            Some(0.4)
        );
        assert_eq!(config["config_version"].as_u64(), Some(1));
        // Retired for inspection rather than deleted.
        assert!(data.path().join("registry.legacy.json").exists());
        assert!(!data.path().join("registry.json").exists());
    }

    #[test]
    fn a_second_run_changes_nothing() {
        let (data, _resources) = legacy_install();
        migrate_custom_asr_models(data.path());
        let files = file_names(&data);
        let config = read(&data, "config.yaml");

        assert!(!migrate_custom_asr_models(data.path()));

        assert_eq!(file_names(&data), files);
        assert_eq!(read(&data, "config.yaml"), config);
    }

    #[test]
    fn nothing_to_move_still_retires_the_old_file() {
        let (data, resources) = legacy_install();
        write_registry(&data, &crate::model::bundled_registry(resources.path()));
        let config = read(&data, "config.yaml");

        assert!(migrate_custom_asr_models(data.path()));

        assert_eq!(read(&data, "config.yaml"), config);
        assert!(data.path().join("registry.legacy.json").exists());
    }

    #[test]
    fn a_config_without_an_audio_section_still_receives_the_models() {
        let (data, _resources) = legacy_install();
        let mut config: Value = serde_norway::from_str(&read(&data, "config.yaml")).unwrap();
        config.as_mapping_mut().unwrap().remove(kv("audio"));
        fs::write(
            data.path().join("config.yaml"),
            serde_norway::to_string(&config).unwrap(),
        )
        .unwrap();

        assert!(migrate_custom_asr_models(data.path()));

        assert_eq!(added_models(&data), vec![whisper(), qwen()]);
    }

    #[test]
    fn hand_written_custom_entries_are_not_rebuilt_as_catalog_models() {
        let (data, _resources) = legacy_install();
        let mut registry: crate::model::ModelRegistry =
            serde_json::from_str(&read(&data, "registry.json")).unwrap();
        let mut entry = crate::asr::openrouter::custom_entry("local/mine", "My local model");
        entry.id = "my-local-model".into();
        entry.engine = "sherpa-onnx".into();
        entry.request_model = None;
        entry.default_config = Some(serde_json::json!({"model": "local/mine"}));
        registry.models.push(entry);
        write_registry(&data, &registry);

        assert!(migrate_custom_asr_models(data.path()));

        // Only what the catalog feature added is moved. The hand-written entry
        // has no counterpart in config.yaml and stays in the retired copy.
        assert_eq!(added_models(&data), vec![whisper(), qwen()]);
        let retired: crate::model::ModelRegistry =
            serde_json::from_str(&read(&data, "registry.legacy.json")).unwrap();
        assert!(retired
            .models
            .iter()
            .any(|model| model.id == "my-local-model"));
    }

    #[test]
    fn an_unreadable_old_registry_is_set_aside_without_touching_config() {
        let (data, _resources) = legacy_install();
        fs::write(data.path().join("registry.json"), "{ not json").unwrap();
        let config = read(&data, "config.yaml");

        assert!(!migrate_custom_asr_models(data.path()));

        assert!(data.path().join("registry.invalid.json").exists());
        assert!(!data.path().join("registry.json").exists());
        assert_eq!(read(&data, "config.yaml"), config);
    }

    #[test]
    fn a_fresh_install_never_gets_a_registry_file() {
        let data = tempfile::tempdir().unwrap();
        fs::write(data.path().join("config.yaml"), "config_version: 1\n").unwrap();

        assert!(!migrate_custom_asr_models(data.path()));

        assert_eq!(file_names(&data), ["config.yaml"]);
    }

    #[test]
    fn without_a_config_the_old_file_is_left_for_later() {
        let (data, _resources) = legacy_install();
        fs::remove_file(data.path().join("config.yaml")).unwrap();

        assert!(!migrate_custom_asr_models(data.path()));

        assert_eq!(file_names(&data), ["registry.json"]);
    }

    #[test]
    fn a_config_that_cannot_hold_the_models_keeps_the_old_file_for_a_retry() {
        let (data, _resources) = legacy_install();
        // `audio` is not a mapping, so the models cannot be stored in it.
        fs::write(
            data.path().join("config.yaml"),
            "config_version: 1\naudio: broken\n",
        )
        .unwrap();

        assert!(!migrate_custom_asr_models(data.path()));

        assert_eq!(
            file_names(&data),
            ["config.yaml", "registry.json"],
            "no renamed copy and no leftover staging file"
        );
        assert_eq!(
            read(&data, "config.yaml"),
            "config_version: 1\naudio: broken\n"
        );
    }

    #[test]
    fn a_failed_write_keeps_the_old_file_for_a_retry() {
        let (data, _resources) = legacy_install();
        let config = read(&data, "config.yaml");
        // Something else holds the staging name, so the new config cannot be written.
        let staging = data.path().join("config.models-migration.yaml");
        fs::create_dir(&staging).unwrap();

        assert!(!migrate_custom_asr_models(data.path()));

        assert_eq!(
            read(&data, "config.yaml"),
            config,
            "not replaced by half a config"
        );
        assert!(
            data.path().join("registry.json").exists(),
            "retired only once the models are safe"
        );

        // The next launch moves them once the name is free again.
        fs::remove_dir(&staging).unwrap();
        assert!(migrate_custom_asr_models(data.path()));
        assert_eq!(added_models(&data), vec![whisper(), qwen()]);
        assert!(data.path().join("registry.legacy.json").exists());
    }

    #[test]
    fn an_earlier_retired_copy_is_kept_when_an_old_file_comes_back() {
        let (data, resources) = legacy_install();
        assert!(migrate_custom_asr_models(data.path()));
        let first = read(&data, "registry.legacy.json");

        // A version that still writes registry.json runs in between, then the
        // upgrade happens again.
        write_registry(&data, &crate::model::bundled_registry(resources.path()));
        assert!(migrate_custom_asr_models(data.path()));

        // The first copy may be the only one holding entries that were never moved.
        assert_eq!(read(&data, "registry.legacy.json"), first);
        assert!(data.path().join("registry.legacy.1.json").exists());
        assert!(!data.path().join("registry.json").exists());
    }

    #[test]
    fn an_earlier_unreadable_copy_is_kept_when_another_one_comes() {
        let (data, _resources) = legacy_install();
        fs::write(data.path().join("registry.json"), "{ first").unwrap();
        assert!(!migrate_custom_asr_models(data.path()));
        fs::write(data.path().join("registry.json"), "{ second").unwrap();
        assert!(!migrate_custom_asr_models(data.path()));

        assert_eq!(read(&data, "registry.invalid.json"), "{ first");
        assert_eq!(read(&data, "registry.invalid.1.json"), "{ second");
    }

    #[test]
    fn a_copy_that_cannot_be_moved_leaves_no_empty_file_behind() {
        let data = tempfile::tempdir().unwrap();

        // There is nothing to move, so the move fails after the name was claimed.
        assert!(set_aside(&data.path().join("registry.json"), RETIRED_REGISTRY_FILE).is_err());

        assert!(file_names(&data).is_empty());
    }

    #[test]
    fn startup_stops_at_format_1_before_the_old_registry_is_touched() {
        let (data, resources) = legacy_install();
        // The Electron import is already settled; only config steps remain.
        fs::write(data.path().join(".migration_state"), "{}").unwrap();
        let files = [
            ("config.yaml", read(&data, "config.yaml")),
            ("registry.json", read(&data, "registry.json")),
        ];

        // Moving the models writes a key of format 1 into `config.yaml`. That
        // belongs to the conversion between the formats, which is release work.
        assert!(run(data.path(), resources.path()).is_err());

        for (name, content) in files {
            assert_eq!(read(&data, name), content);
        }
        assert!(!data.path().join("registry.legacy.json").exists());
    }
}
