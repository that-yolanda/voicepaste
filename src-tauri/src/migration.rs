//! Persisted-data upgrades, run before any runtime service reads the data.
//!
//! - An Electron 1.x installation is imported once; `.migration_state`
//!   records that, independently of the config format.
//! - `config.yaml` is brought from format 0 or 1 to format 2 in memory and
//!   replaced in one step, after the original is backed up. The old
//!   data-directory `registry.json` feeds the user's OpenRouter models into
//!   the conversion and is archived afterwards.
//! - Nothing is read with new semantics before it was converted: input that
//!   cannot be classified stops startup without a data file being written.

mod electron;
mod files;
mod format1;
mod format2;
mod report;

pub(crate) use electron::detect_legacy_dir;

use crate::config::CONFIG_VERSION;
use report::{Code, Report};
use serde_norway::{Mapping, Value};
use std::fs;
use std::io;
use std::path::Path;

const CONFIG_FILE: &str = "config.yaml";
/// The registry copy v2.1.9 and earlier kept in the data directory.
const LEGACY_REGISTRY_FILE: &str = "registry.json";
const BACKUP_STEM: &str = "config.before-v2";
const ARCHIVE_STEM: &str = "registry.before-v2";
const REPORT_STEM: &str = "upgrade-v2.report";

/// A config file and the format it was saved in.
struct Loaded {
    version: u32,
    value: Value,
    text: String,
}

/// Import Electron data if needed and bring `config.yaml` to the current
/// format. `legacy` is the Electron installation to import, if this build may
/// look for one. Returns whether anything was imported or converted.
pub fn run(data_dir: &Path, resource_dir: &Path, legacy: Option<&Path>) -> Result<bool, String> {
    let mut loaded = classify(data_dir)?;
    let imported = electron::run(data_dir, resource_dir, legacy)?;
    if imported {
        loaded = classify(data_dir)?;
    }
    let Some(loaded) = loaded else {
        if data_dir.join(LEGACY_REGISTRY_FILE).exists() {
            // Without a config nothing says these models were ever in use:
            // the profile starts fresh and the copy is kept aside.
            log_migration!(
                info,
                "{:?}: old registry copy without a config",
                Code::RegistryWithoutConfig
            );
            archive_registry(data_dir);
        }
        return Ok(imported);
    };
    if loaded.version == CONFIG_VERSION {
        // A conversion that could not archive the copy left it behind; its
        // models are already in the config and are not imported again.
        if data_dir.join(LEGACY_REGISTRY_FILE).exists()
            && serde_norway::from_value::<crate::config::AppConfig>(loaded.value).is_ok()
        {
            archive_registry(data_dir);
        }
        return Ok(imported);
    }
    upgrade(data_dir, resource_dir, loaded)?;
    Ok(true)
}

/// Read the config and its format. `None` when there is no file. Anything that
/// is not a mapping of format 0, 1 or 2 is refused.
fn classify(data_dir: &Path) -> Result<Option<Loaded>, String> {
    let text = match fs::read_to_string(data_dir.join(CONFIG_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("config.yaml cannot be read: {}", error.kind())),
    };
    let value: Value = serde_norway::from_str(&text)
        .map_err(|_| "config.yaml cannot be parsed; it was left unchanged".to_string())?;
    if !value.is_mapping() {
        return Err("config.yaml is not a mapping; it was left unchanged".to_string());
    }
    let version = match value.get("config_version") {
        None => 0,
        Some(version) => match version.as_u64() {
            Some(version @ 0..=2) => version as u32,
            _ => {
                return Err(
                    "config.yaml has an unknown config_version; it was left unchanged".to_string(),
                )
            }
        },
    };
    Ok(Some(Loaded {
        version,
        value,
        text,
    }))
}

/// Convert a format 0 or 1 config and replace it: back up the original, write
/// the report, then swap the file in. Only then is the old registry archived.
fn upgrade(data_dir: &Path, resource_dir: &Path, loaded: Loaded) -> Result<(), String> {
    let mut report = Report::default();
    let registry = read_legacy_registry(data_dir, &mut report)?;
    let mut value = loaded.value;
    if loaded.version == 0 {
        let empty = serde_json::json!({"models": []});
        format1::upgrade_model_config(
            &mut value,
            registry.as_ref().unwrap_or(&empty),
            &mut report,
        )?;
    }
    let catalog = crate::model::bundled_registry(resource_dir);
    let converted = format2::convert(&value, registry.as_ref(), &catalog, &mut report)?;
    let yaml =
        serde_norway::to_string(&converted).map_err(|_| "serialize upgraded config".to_string())?;

    files::keep_copy(data_dir, BACKUP_STEM, "yaml", loaded.text.as_bytes())
        .map_err(|e| format!("back up config.yaml: {}", e.kind()))?;
    write_report(data_dir, loaded.version, &report);
    files::replace_file(&data_dir.join(CONFIG_FILE), yaml.as_bytes())
        .map_err(|e| format!("replace config.yaml: {}", e.kind()))?;
    log_migration!(
        info,
        "upgraded config.yaml from format {} to {CONFIG_VERSION}",
        loaded.version
    );
    archive_registry(data_dir);
    Ok(())
}

/// The old registry copy, when there is one that reads as a registry. One
/// that does not is set aside like v2.1.9 did: its models were not loaded.
fn read_legacy_registry(
    data_dir: &Path,
    report: &mut Report,
) -> Result<Option<serde_json::Value>, String> {
    let text = match fs::read_to_string(data_dir.join(LEGACY_REGISTRY_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("registry.json cannot be read: {}", error.kind())),
    };
    let registry = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .filter(|registry| {
            registry
                .get("models")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|models| {
                    models
                        .iter()
                        .all(|m| m.get("id").is_some_and(serde_json::Value::is_string))
                })
        });
    if registry.is_none() {
        report.add(Code::RegistryInvalid, LEGACY_REGISTRY_FILE);
    }
    Ok(registry)
}

/// Move the old registry copy aside. A failure is retried on the next launch.
fn archive_registry(data_dir: &Path) {
    match files::archive(&data_dir.join(LEGACY_REGISTRY_FILE), ARCHIVE_STEM, "json") {
        Ok(_) => log_migration!(info, "archived the old registry.json"),
        // Profiles that never had one, such as v2.1.9 without added models.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => log_migration!(
            warn,
            "kept registry.json for the next launch: {}",
            error.kind()
        ),
    }
}

/// Write the report and log its entries. Codes and paths only: no values.
fn write_report(data_dir: &Path, from: u32, report: &Report) {
    for item in &report.items {
        log_migration!(warn, "{:?} at {}", item.code, item.path);
    }
    let body = serde_json::json!({"from_format": from, "to_format": CONFIG_VERSION, "items": report.items});
    let written = serde_json::to_vec_pretty(&body)
        .map_err(io::Error::other)
        .and_then(|bytes| files::keep_copy(data_dir, REPORT_STEM, "json", &bytes));
    if let Err(error) = written {
        log_migration!(warn, "could not write the upgrade report: {}", error.kind());
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const REGISTRY: &str = r#"{"version": 28, "models": [
        {"id": "doubao-streaming", "provider": "bytedance", "category": "asr"},
        {"id": "openrouter-mine", "provider": "openrouter", "category": "asr", "engine": "openrouter",
         "custom": true, "name": "Mine", "default_config": {"model": "vendor/mine"}}]}"#;
    const RELEASED: &str = "config_version: 1\napp: {hotkey: F13}\naudio:\n  provider: openrouter-mine\n  credentials:\n    openrouter: {api_key: test-key}\nmodel_providers:\n  added: [bytedance, openrouter]\n";

    struct Profile {
        _dir: tempfile::TempDir,
        data: PathBuf,
        resources: PathBuf,
    }

    fn profile(files: &[(&str, &str)]) -> Profile {
        let dir = tempfile::tempdir().unwrap();
        let (data, resources) = (dir.path().join("data"), dir.path().join("res"));
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&resources).unwrap();
        for (name, content) in files {
            fs::write(data.join(name), content).unwrap();
        }
        Profile {
            _dir: dir,
            data,
            resources,
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_fresh_directory_gets_only_the_marker() {
        let p = profile(&[]);
        assert!(!run(&p.data, &p.resources, None).unwrap());
        assert_eq!(names(&p.data), [".migration_state"]);
    }

    #[test]
    fn an_old_registry_without_a_config_is_archived_and_the_profile_starts_fresh() {
        let p = profile(&[("registry.json", REGISTRY)]);
        assert!(!run(&p.data, &p.resources, None).unwrap());
        assert_eq!(
            names(&p.data),
            [".migration_state", "registry.before-v2.json"]
        );
        assert_eq!(read(&p.data.join("registry.before-v2.json")), REGISTRY);
    }

    #[test]
    fn a_released_profile_is_upgraded_once_with_backup_report_and_archive() {
        let p = profile(&[
            ("config.yaml", RELEASED),
            (".migration_state", "{}"),
            ("registry.json", REGISTRY),
            ("prompts.json", "[]"),
            // Older backups and archives are never replaced.
            ("config.before-v2.yaml", "older backup"),
            ("registry.before-v2.json", "older archive"),
        ]);
        assert!(run(&p.data, &p.resources, None).unwrap());
        assert_eq!(
            names(&p.data),
            [
                ".migration_state",
                "config.before-v2.1.yaml",
                "config.before-v2.yaml",
                "config.yaml",
                "prompts.json",
                "registry.before-v2.1.json",
                "registry.before-v2.json",
                "upgrade-v2.report.json"
            ]
        );
        assert_eq!(read(&p.data.join("config.before-v2.yaml")), "older backup");
        assert_eq!(read(&p.data.join("config.before-v2.1.yaml")), RELEASED);
        assert_eq!(
            read(&p.data.join("registry.before-v2.json")),
            "older archive"
        );
        assert_eq!(read(&p.data.join("registry.before-v2.1.json")), REGISTRY);
        let report: serde_json::Value =
            serde_json::from_str(&read(&p.data.join("upgrade-v2.report.json"))).unwrap();
        assert_eq!(report["from_format"], 1);
        #[cfg(unix)]
        for name in [
            "config.before-v2.1.yaml",
            "config.yaml",
            "upgrade-v2.report.json",
        ] {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(p.data.join(name))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{name}");
        }

        let manager = crate::config::ConfigManager::new(&p.data, &p.resources);
        let config = manager.load_config().unwrap();
        assert_eq!(config.config_version, CONFIG_VERSION);
        let selection = config.active.asr.as_ref().unwrap();
        assert_eq!(
            (selection.provider.as_str(), selection.model_id.as_str()),
            ("openrouter", "openrouter-mine")
        );

        // The second launch changes nothing and imports nothing again.
        let upgraded = read(&p.data.join("config.yaml"));
        assert!(!run(&p.data, &p.resources, None).unwrap());
        assert_eq!(read(&p.data.join("config.yaml")), upgraded);
        assert_eq!(names(&p.data).len(), 8);
    }

    #[test]
    fn a_format_0_profile_goes_through_both_steps() {
        let original = "app: {hotkey: F13}\naudio:\n  provider: doubao-streaming\n  doubao-streaming: {url: 'wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async', app_id: test-app}\nllm:\n  provider: deepseek\n  deepseek: {api_key: test-key, url: 'https://gateway.example/chat/completions?token=x', model: own}\n";
        let p = profile(&[("config.yaml", original), (".migration_state", "{}")]);
        assert!(run(&p.data, &p.resources, None).unwrap());
        let config: crate::config::AppConfig =
            serde_norway::from_str(&read(&p.data.join("config.yaml"))).unwrap();
        let deepseek = config.provider("deepseek").unwrap().llm.as_ref().unwrap();
        assert_eq!(deepseek.models()[0].id, "own");
        assert_eq!(
            deepseek.credentials["url"].as_str(),
            Some("https://gateway.example/chat/completions?token=x")
        );
        assert_eq!(config.active.llm.as_ref().unwrap().model_id, "own");
        assert_eq!(
            config.active.asr.as_ref().unwrap().model_id,
            "doubao-streaming"
        );
        assert!(read(&p.data.join("upgrade-v2.report.json")).contains("LLM_URL_KEPT"));
        assert_eq!(read(&p.data.join("config.before-v2.yaml")), original);
    }

    /// Values the report must never carry, stored where the conversion drops
    /// or reports them; the settings page then saves the result unchanged.
    #[test]
    fn the_report_holds_no_stored_values_and_the_settings_page_saves_the_upgrade() {
        let original = "config_version: 1\naudio:\n  provider: sentinel-block\n  sentinel-block: {sentinel-param: sentinel-value}\n  custom_models: [{id: sentinel-id}]\n  credentials:\n    qwen: {api_key: sentinel-key, url: [sentinel-url]}\nllm:\n  provider: deepseek\n  deepseek: {api_key: {sentinel: 1}, models: [{id: m, params: {api_key: sentinel-param-key}}, {id: m, name: sentinel-name}]}\nmodel_providers:\n  added: [qwen, deepseek, sentinel-provider]\n";
        let p = profile(&[("config.yaml", original), (".migration_state", "{}")]);
        assert!(run(&p.data, &p.resources, None).unwrap());
        let manager = crate::config::ConfigManager::new(&p.data, &p.resources);
        let editable = manager.get_editable_config().unwrap();
        manager.save_config(&editable).unwrap();
        let config = manager.load_config().unwrap();
        let qwen = config.provider("qwen").unwrap();
        assert_eq!(qwen.credentials["api_key"].as_str(), Some("sentinel-key"));

        let report = read(&p.data.join("upgrade-v2.report.json"));
        assert!(!report.contains("sentinel"), "{report}");
        for code in [
            "CREDENTIAL_NOT_TEXT",
            "LLM_ENTRY_DROPPED",
            "UNKNOWN_PROVIDER",
        ] {
            assert!(report.contains(code), "{code}");
        }
        assert_eq!(read(&p.data.join("config.before-v2.yaml")), original);
    }

    #[test]
    fn input_that_cannot_be_classified_stops_startup_without_writing() {
        for content in [
            "not: [valid",
            "- a list",
            "config_version: '2'",
            "config_version: 3",
            "config_version: -1",
            "config_version: null",
            "config_version: 1\nllm: {provider: test-secret, test-secret: [",
        ] {
            let p = profile(&[("config.yaml", content), ("registry.json", REGISTRY)]);
            let error = run(&p.data, &p.resources, None).unwrap_err();
            assert!(!error.contains("test-secret"), "{error}");
            assert_eq!(
                names(&p.data),
                ["config.yaml", "registry.json"],
                "{content}"
            );
            assert_eq!(read(&p.data.join("config.yaml")), content);
        }
    }

    #[test]
    fn a_same_backup_is_reused_and_an_interrupted_archive_finishes() {
        let q = profile(&[
            ("config.yaml", RELEASED),
            (".migration_state", "{}"),
            ("config.before-v2.yaml", RELEASED),
        ]);
        assert!(run(&q.data, &q.resources, None).unwrap());
        assert!(!q.data.join("config.before-v2.1.yaml").exists());
        let upgraded = read(&q.data.join("config.yaml"));
        fs::write(q.data.join("registry.json"), REGISTRY).unwrap();
        fs::write(q.data.join("registry.before-v2.json"), REGISTRY).unwrap();
        assert!(!run(&q.data, &q.resources, None).unwrap());
        assert!(!q.data.join("registry.json").exists());
        assert!(!q.data.join("registry.before-v2.1.json").exists());
        assert_eq!(read(&q.data.join("config.yaml")), upgraded);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_leaves_the_original_config() {
        use std::os::unix::fs::PermissionsExt;
        let p = profile(&[
            ("config.yaml", RELEASED),
            (".migration_state", "{}"),
            ("registry.json", REGISTRY),
        ]);
        fs::set_permissions(&p.data, fs::Permissions::from_mode(0o500)).unwrap();
        let result = run(&p.data, &p.resources, None);
        fs::set_permissions(&p.data, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.is_err());
        assert_eq!(read(&p.data.join("config.yaml")), RELEASED);
        assert_eq!(
            names(&p.data),
            [".migration_state", "config.yaml", "registry.json"]
        );
        // Once writable again the upgrade completes.
        assert!(run(&p.data, &p.resources, None).unwrap());
    }

    #[test]
    fn an_electron_installation_is_imported_and_upgraded_in_one_launch() {
        let p = profile(&[]);
        let legacy = p.data.parent().unwrap().join("legacy");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(
            legacy.join("config.yaml"),
            "app: {hotkey: [29, 57]}\nconnection: {url: 'wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async', app_id: test-app, access_token: test-token}\n",
        )
        .unwrap();
        fs::write(
            p.resources.join("config.yaml.example"),
            "app:\n  hotkey: F13\n",
        )
        .unwrap();
        assert!(run(&p.data, &p.resources, Some(&legacy)).unwrap());
        let config: crate::config::AppConfig =
            serde_norway::from_str(&read(&p.data.join("config.yaml"))).unwrap();
        assert_eq!(config.app.hotkey.as_str(), Some("Control+Space"));
        let doubao = config.provider("bytedance").unwrap().asr.as_ref().unwrap();
        assert_eq!(doubao.credentials["app_id"].as_str(), Some("test-app"));
        assert_eq!(
            config.active.asr.as_ref().unwrap().model_id,
            "doubao-streaming"
        );
        assert!(read(&p.data.join(".migration_state")).contains("1.x"));
    }

    /// Profiles built from the files of released tags, upgraded twice. Needs the
    /// repository's git history: `cargo test migration::tests::tag_profiles -- --ignored`.
    #[test]
    #[ignore = "reads registry.json and config.yaml.example from git tags"]
    fn tag_profiles() {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let show = |tag: &str, path: &str| {
            let out = std::process::Command::new("git")
                .args(["show", &format!("{tag}:{path}")])
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success(), "git show {tag}:{path}");
            String::from_utf8(out.stdout).unwrap()
        };
        for tag in ["v2.1.6", "v2.1.7", "v2.1.9"] {
            let mut registry: serde_json::Value =
                serde_json::from_str(&show(tag, "registry.json")).unwrap();
            registry["models"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                "id": "openrouter-vendor-mine", "provider": "openrouter", "category": "asr",
                "engine": "openrouter", "custom": true, "name": "Mine",
                "default_config": {"model": "vendor/mine"}}));
            let mut config: Value =
                serde_norway::from_str(&show(tag, "config.yaml.example")).unwrap();
            // Format 0 named one model per provider; format 1 keeps a list.
            let deepseek = if tag == "v2.1.6" {
                "{api_key: test-key, model: own}"
            } else {
                "{api_key: test-key, models: [{id: own}]}"
            };
            config["llm"] =
                serde_norway::from_str(&format!("provider: deepseek\ndeepseek: {deepseek}\n"))
                    .unwrap();
            config["audio"]["credentials"] = serde_norway::from_str(
                "qwen: {api_key: test-qwen}\nopenrouter: {api_key: test-or}\n",
            )
            .unwrap();
            config["model_providers"] =
                serde_norway::from_str("added: [bytedance, local_asr, qwen, deepseek, openrouter]")
                    .unwrap();
            let config = serde_norway::to_string(&config).unwrap();
            let registry = registry.to_string();
            let p = profile(&[
                ("config.yaml", &config),
                ("registry.json", &registry),
                (".migration_state", "{}"),
            ]);
            let resources = repo.clone();
            assert!(run(&p.data, &resources, None).unwrap(), "{tag}");
            let upgraded = read(&p.data.join("config.yaml"));
            assert!(!run(&p.data, &resources, None).unwrap(), "{tag}");
            assert_eq!(read(&p.data.join("config.yaml")), upgraded, "{tag}");
            let manager = crate::config::ConfigManager::new(&p.data, &resources);
            let loaded = manager.load_config().unwrap();
            let mut providers: Vec<_> = loaded.providers.keys().cloned().collect();
            providers.sort();
            println!(
                "{tag}: providers {providers:?}, asr {:?}, llm {:?}",
                loaded.active.asr, loaded.active.llm
            );
            let openrouter = loaded.provider("openrouter").unwrap();
            assert_eq!(
                openrouter.asr.as_ref().unwrap().models()[0].id,
                "openrouter-vendor-mine",
                "{tag}"
            );
            let llm = loaded.active.llm.as_ref().unwrap();
            assert_eq!(
                (llm.provider.as_str(), llm.model_id.as_str()),
                ("deepseek", "own"),
                "{tag}"
            );
            assert!(!p.data.join("registry.json").exists(), "{tag}");
        }
    }
}
