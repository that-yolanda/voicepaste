//! Format 1 → 2: provider settings move out of `audio`, `llm` and
//! `model_providers` into `providers.<id>` and the selections into `active`.
//!
//! Shapes the v2.1.9 or development settings page could save convert exactly:
//! the same models, order, parameters, selections and credentials take effect.
//! Anything else becomes the nearest simple value and is noted in the report;
//! the original stays in the backup.

use std::collections::BTreeSet;

use serde_json::Value as Json;
use serde_norway::{Mapping, Value};

use super::kv;
use super::report::{Code, Report};
use crate::config::{AppConfig, CONFIG_VERSION};
use crate::model::{CapabilityKind, ModelCategory, ModelRegistry, ProviderEntry};

const DOUBAO: &str = "doubao-streaming";
const OPENROUTER: &str = "openrouter";
const CUSTOM_OPENAI: &str = "custom_openai";
const NOSTREAM: &str = "bigmodel_nostream";
const ASYNC: &str = "bigmodel_async";
/// What v2.1.9 showed when `model_providers.added` was absent.
const DEFAULT_PROVIDERS: &[&str] = &["bytedance", "local_asr"];
/// Keys of a recognition block that held credentials rather than parameters.
const CREDENTIAL_KEYS: &[&str] = &[
    "url",
    "api_key",
    "app_id",
    "access_token",
    "auth_mode",
    "url_base",
];
/// `audio` keys that are not the block of a model.
const AUDIO_KEYS: &[&str] = &[
    "provider",
    "models",
    "credentials",
    "custom_models",
    "asr_defaults",
    "stream_simulate",
];
/// Top-level keys this conversion replaces.
const CONVERTED_KEYS: &[&str] = &[
    "config_version",
    "app",
    "audio",
    "llm",
    "model_providers",
    "providers",
    "active",
];

static NULL: Value = Value::Null;

/// A model of the old registry copy, or of the catalog when there is none.
struct OldModel<'a> {
    id: &'a str,
    provider: Option<&'a str>,
    category: &'a str,
    custom: bool,
    request_model: Option<&'a str>,
}

/// An OpenRouter model the user added from the online catalog.
struct Custom {
    id: String,
    name: String,
    slug: String,
}

struct Source<'a> {
    config: &'a Value,
    audio: &'a Value,
    llm: &'a Value,
    catalog: &'a ModelRegistry,
    /// The models in the order the old settings page listed them.
    models: Vec<OldModel<'a>>,
    customs: Vec<Custom>,
}

/// Convert a format 1 config. `legacy` is the old data-directory registry copy
/// when it could be read as one.
pub(super) fn convert(
    config: &Value,
    legacy: Option<&Json>,
    catalog: &ModelRegistry,
    report: &mut Report,
) -> Result<Value, String> {
    let source = Source::new(config, legacy, catalog, report);
    let added = source.added_providers(report);
    source.report_residue(&added, report);

    let selected_asr = match source.audio.get("provider") {
        // v2.1.9 used Doubao when no model was named at all.
        None => Some(DOUBAO),
        Some(value) => filled(value),
    };
    let mut providers = Mapping::new();
    let mut active_asr = None;
    let mut active_llm = Value::Null;
    let llm_provider = match source.llm.get("provider") {
        None => Some("bytedance"),
        Some(value) => filled(value).map(canonical),
    };
    for id in &added {
        let Some(entry) = catalog.provider(id) else {
            continue;
        };
        let mut out = Mapping::new();
        let (shared, asr_credentials, llm_credentials, mode, differed) =
            source.credentials(entry, selected_asr, llm_provider, report);
        if !shared.is_empty() {
            out.insert(kv("credentials"), Value::Mapping(shared));
        }
        if entry.capabilities.contains(&CapabilityKind::Asr) {
            let mut models = source.asr_models(entry, report);
            if let (Some(mode), Some(doubao)) = (mode, models.iter_mut().find(|m| is(m, DOUBAO))) {
                let params = doubao
                    .entry(kv("params"))
                    .or_insert_with(|| Value::Mapping(Mapping::new()));
                if let Some(params) = params.as_mapping_mut() {
                    params.insert(kv("recognition_mode"), kv(mode));
                }
            }
            if let Some(selected) = selected_asr.filter(|s| models.iter().any(|m| is(m, s))) {
                active_asr = Some(selection(id, selected));
            }
            out.extend(capability("asr", asr_credentials, Some(models)));
        }
        if entry.capabilities.contains(&CapabilityKind::Llm) {
            let mut models = source.llm_models(id, report);
            if llm_provider == Some(id.as_str()) {
                let model = source.llm_selection(id, &mut models);
                // The key kept is not the one polishing used: nothing is
                // selected until the user checks the provider.
                if differed && model.is_some() {
                    report.add(Code::LlmSelectionCleared, "active.llm");
                } else if let Some(model) = model {
                    active_llm = selection(id, &model);
                }
            }
            out.extend(capability("llm", llm_credentials, models));
        }
        providers.insert(kv(id), Value::Mapping(out));
    }
    if selected_asr.is_some() && active_asr.is_none() {
        report.add(Code::SelectionDropped, "audio.provider");
    }
    if active_llm.is_null() && llm_provider.is_some_and(|p| !added.iter().any(|id| id == p)) {
        report.add(Code::SelectionDropped, "llm.provider");
    }

    let mut out = Mapping::new();
    out.insert(kv("config_version"), Value::from(CONFIG_VERSION));
    out.insert(
        kv("app"),
        config
            .get("app")
            .cloned()
            .unwrap_or(Value::Mapping(Mapping::new())),
    );
    out.insert(kv("audio"), source.audio_section());
    out.insert(kv("providers"), Value::Mapping(providers));
    let mut active = Mapping::new();
    active.insert(kv("asr"), active_asr.unwrap_or(Value::Null));
    active.insert(kv("llm"), active_llm);
    out.insert(kv("active"), Value::Mapping(active));
    // Keys of no known section are kept as they were.
    for (key, value) in config.as_mapping().into_iter().flatten() {
        if !key
            .as_str()
            .is_some_and(|key| CONVERTED_KEYS.contains(&key))
        {
            out.insert(key.clone(), value.clone());
        }
    }
    let out = Value::Mapping(out);
    serde_norway::from_value::<AppConfig>(out.clone())
        .map_err(|_| "the converted config does not have the format 2 shape".to_string())?;
    Ok(out)
}

impl<'a> Source<'a> {
    fn new(
        config: &'a Value,
        legacy: Option<&'a Json>,
        catalog: &'a ModelRegistry,
        report: &mut Report,
    ) -> Self {
        let audio = config.get("audio").unwrap_or(&NULL);
        let models = match legacy
            .and_then(|r| r.get("models"))
            .and_then(Json::as_array)
        {
            Some(models) => models
                .iter()
                .filter_map(|m| {
                    let id = m.get("id")?.as_str()?;
                    // Copies older than v2.1.0 name no provider: the catalog does.
                    let provider = m
                        .get("provider")
                        .and_then(Json::as_str)
                        .or_else(|| catalog.model(id).and_then(|c| c.provider.as_deref()));
                    Some(OldModel {
                        id,
                        provider,
                        category: m.get("category").and_then(Json::as_str).unwrap_or(""),
                        custom: m.get("custom").and_then(Json::as_bool) == Some(true),
                        request_model: m.pointer("/default_config/model_id").and_then(Json::as_str),
                    })
                })
                .collect(),
            None => catalog
                .models
                .iter()
                .map(|m| OldModel {
                    id: &m.id,
                    provider: m.provider.as_deref(),
                    category: match m.category {
                        ModelCategory::Asr => "asr",
                        ModelCategory::Llm => "llm",
                        _ => "",
                    },
                    custom: false,
                    request_model: None,
                })
                .collect(),
        };
        let customs = customs(audio, legacy, catalog, report);
        Self {
            config,
            audio,
            llm: config.get("llm").unwrap_or(&NULL),
            catalog,
            models,
            customs,
        }
    }

    /// The providers the old settings page listed, as `deriveAddedProviders`
    /// worked them out when the list was never saved.
    fn added_providers(&self, report: &mut Report) -> Vec<String> {
        let section = self.config.get("model_providers").unwrap_or(&NULL);
        let ids: Vec<String> = match section.get("added").and_then(Value::as_sequence) {
            Some(list) => list
                .iter()
                .filter_map(Value::as_str)
                .map(|id| canonical(id).to_string())
                .collect(),
            None => {
                let mut ids: Vec<String> =
                    DEFAULT_PROVIDERS.iter().map(|id| id.to_string()).collect();
                if let Some(provider) = self.llm.get("provider").and_then(filled) {
                    ids.push(canonical(provider).to_string());
                }
                for (key, value) in self.llm.as_mapping().into_iter().flatten() {
                    let configured = ["url", "api_key"]
                        .iter()
                        .any(|field| value.get(*field).and_then(filled).is_some());
                    if let (Some(key), true) = (key.as_str(), configured) {
                        ids.push(canonical(key).to_string());
                    }
                }
                for key in self
                    .audio
                    .get("credentials")
                    .and_then(Value::as_mapping)
                    .into_iter()
                    .flatten()
                    .filter_map(|(k, _)| k.as_str())
                {
                    ids.push(key.to_string());
                }
                if let Some(owner) = self
                    .audio
                    .get("provider")
                    .and_then(filled)
                    .and_then(|id| self.owner(id))
                {
                    ids.push(owner.to_string());
                }
                ids
            }
        };
        let mut added: Vec<String> = Vec::new();
        for (index, id) in ids.into_iter().enumerate() {
            if self.catalog.provider(&id).is_none() {
                report.add(
                    Code::UnknownProvider,
                    format!("model_providers.added[{index}]"),
                );
            } else if !added.contains(&id) {
                added.push(id);
            }
        }
        if section
            .get("credentials")
            .and_then(Value::as_mapping)
            .is_some_and(|m| !m.is_empty())
        {
            report.add(
                Code::SharedCredentialsIgnored,
                "model_providers.credentials",
            );
        }
        added
    }

    /// Data of providers the old page no longer listed stays in the backup.
    fn report_residue(&self, added: &[String], report: &mut Report) {
        let known =
            |id: &str| self.catalog.provider(id).is_some() && !added.iter().any(|a| a == id);
        for (key, value) in self.llm.as_mapping().into_iter().flatten() {
            let Some(id) = key.as_str().map(canonical).filter(|id| known(id)) else {
                continue;
            };
            let has_data = ["url", "api_key"]
                .iter()
                .any(|f| value.get(*f).and_then(filled).is_some())
                || value
                    .get("models")
                    .and_then(Value::as_sequence)
                    .is_some_and(|m| !m.is_empty());
            if has_data {
                report.add(Code::ProviderNotAdded, format!("llm.{id}"));
            }
        }
        for key in self
            .audio
            .get("credentials")
            .and_then(Value::as_mapping)
            .into_iter()
            .flatten()
            .filter_map(|(k, _)| k.as_str())
        {
            if known(key) {
                report.add(Code::ProviderNotAdded, format!("audio.credentials.{key}"));
            }
        }
        if !self.customs.is_empty() && !added.iter().any(|id| id == OPENROUTER) {
            report.add(Code::ProviderNotAdded, "audio.custom_models");
        }
        // Blocks of models that are not converted: hidden presets and leftovers.
        let converted: BTreeSet<&str> = added
            .iter()
            .filter_map(|id| self.catalog.provider(id))
            .flat_map(|p| self.asr_ids(p))
            .collect();
        for (index, (key, value)) in self.audio.as_mapping().into_iter().flatten().enumerate() {
            let Some(key) = key.as_str() else { continue };
            if AUDIO_KEYS.contains(&key) || converted.contains(key) {
                continue;
            }
            let params = value.as_mapping().is_some_and(|block| {
                block
                    .keys()
                    .any(|k| k.as_str().is_some_and(|k| !CREDENTIAL_KEYS.contains(&k)))
            });
            if !params {
                continue;
            }
            match self.catalog.model(key) {
                Some(model) if model.category == ModelCategory::Asr => {
                    report.add(Code::HiddenModelParams, format!("audio.{key}"));
                }
                Some(_) => report.add(Code::ParamsDropped, format!("audio.{key}")),
                None => report.add(Code::ParamsDropped, format!("audio[{index}]")),
            }
        }
    }

    /// The provider that owns a recognition model id.
    fn owner(&self, id: &str) -> Option<&str> {
        if self.customs.iter().any(|c| c.id == id) {
            return Some(OPENROUTER);
        }
        self.models
            .iter()
            .find(|m| m.id == id)
            .and_then(|m| m.provider)
            .or_else(|| self.catalog.model(id).and_then(|m| m.provider.as_deref()))
    }

    /// The recognition models of a provider the old page showed, in its order.
    fn asr_ids(&self, provider: &ProviderEntry) -> Vec<&str> {
        if provider.id == OPENROUTER {
            return self.customs.iter().map(|c| c.id.as_str()).collect();
        }
        let visible: Option<BTreeSet<&str>> = self
            .audio
            .get("models")
            .and_then(Value::as_sequence)
            .map(|list| list.iter().filter_map(Value::as_str).collect());
        self.models
            .iter()
            .filter(|m| {
                m.category == "asr" && !m.custom && m.provider == Some(provider.id.as_str())
            })
            .filter(|m| visible.as_ref().is_none_or(|v| v.contains(m.id)))
            .map(|m| m.id)
            .collect()
    }

    fn asr_models(&self, provider: &ProviderEntry, report: &mut Report) -> Vec<Mapping> {
        let mut models = Vec::new();
        for id in self.asr_ids(provider) {
            let custom = self.customs.iter().find(|c| c.id == id);
            let catalog_entry = self.catalog.model_for(&provider.id, ModelCategory::Asr, id);
            if custom.is_none() && catalog_entry.is_none() {
                report.add(
                    Code::ModelNotInCatalog,
                    format!("audio.models.{}", provider.id),
                );
                continue;
            }
            let mut entry = Mapping::new();
            entry.insert(kv("id"), kv(id));
            let label = match custom {
                Some(custom) => {
                    entry.insert(kv("name"), kv(&custom.name));
                    entry.insert(kv("request_model"), kv(&custom.slug));
                    format!("providers.{OPENROUTER}.asr.models[{}]", models.len())
                }
                None => format!("audio.{id}"),
            };
            let block = self.audio.get(id).and_then(Value::as_mapping);
            let mut params = Mapping::new();
            for (key, value) in block.into_iter().flatten() {
                let Some(key) = key.as_str() else { continue };
                if CREDENTIAL_KEYS.contains(&key) || provider.is_credential(key) {
                    continue;
                }
                match key {
                    "disfluency_removal_enabled" => {
                        if !block.is_some_and(|b| b.contains_key(kv("enable_ddc"))) {
                            params.insert(kv("enable_ddc"), value.clone());
                        }
                    }
                    "model" if custom.is_none() => {
                        let catalog_model = catalog_entry.and_then(|m| m.request_model.as_deref());
                        if value.as_str().is_some() && value.as_str() != catalog_model {
                            entry.insert(kv("request_model"), value.clone());
                        }
                    }
                    "model" | "enable_keyterms" if custom.is_some() => {
                        report.add(Code::ParamsDropped, format!("{label}.{key}"));
                    }
                    _ => {
                        params.insert(kv(key), value.clone());
                    }
                }
            }
            if !params.is_empty() {
                entry.insert(kv("params"), Value::Mapping(params));
            }
            models.push(entry);
        }
        models
    }

    /// The credentials of a provider as the old version resolved them, placed
    /// in the scopes format 2 declares. Returns the shared, speech and
    /// polishing blocks, the Volcengine recognition mode to keep, and whether
    /// two different keys met in a shared field.
    fn credentials(
        &self,
        provider: &ProviderEntry,
        selected_asr: Option<&str>,
        llm_provider: Option<&str>,
        report: &mut Report,
    ) -> (Mapping, Mapping, Mapping, Option<&'static str>, bool) {
        let id = provider.id.as_str();
        let asr = if provider.capabilities.contains(&CapabilityKind::Asr) {
            self.old_asr_credentials(provider, selected_asr, report)
        } else {
            Mapping::new()
        };
        let llm = if provider.capabilities.contains(&CapabilityKind::Llm) {
            self.old_llm_credentials(id, llm_provider, report)
        } else {
            Mapping::new()
        };
        let (mut shared, mut asr_out, mut llm_out) =
            (Mapping::new(), Mapping::new(), Mapping::new());
        let key_asr = asr.get(kv("api_key")).and_then(filled);
        let key_llm = llm.get(kv("api_key")).and_then(filled);
        let mut differed = false;
        for field in &provider.credentials.shared.fields {
            let field = field.key.as_str();
            let (from_asr, from_llm) = (asr.get(kv(field)), llm.get(kv(field)));
            // The first key in speech, polishing order wins, and every other
            // shared field (the OpenRouter address) comes from the same side.
            let (kept, other) = if key_asr.is_some() || key_llm.is_none() {
                (from_asr, from_llm)
            } else {
                (from_llm, from_asr)
            };
            let value = if key_asr.is_none() && key_llm.is_none() {
                kept.or(other)
            } else {
                kept
            };
            if field == "api_key" {
                if let (Some(a), Some(l)) = (key_asr, key_llm) {
                    if a != l {
                        differed = true;
                        report.add(
                            Code::SharedKeyDiffered,
                            format!("providers.{id}.credentials.api_key"),
                        );
                    }
                }
            } else if normalized(value) != normalized(other) && other.is_some() {
                report.add(
                    Code::SharedUrlDiffered,
                    format!("providers.{id}.credentials.{field}"),
                );
            }
            if let Some(value) = value {
                shared.insert(kv(field), value.clone());
            }
        }
        let mut mode = None;
        for field in &provider.credentials.asr.fields {
            let field = field.key.as_str();
            if id == "bytedance" && field == "url" {
                let (url, found) =
                    doubao_url(&asr, self.audio.get(DOUBAO).unwrap_or(&NULL), report);
                mode = found;
                if let Some(url) = url {
                    asr_out.insert(kv("url"), url);
                }
            } else if let Some(value) = asr.get(kv(field)) {
                asr_out.insert(kv(field), value.clone());
            }
        }
        for field in &provider.credentials.llm.fields {
            if let Some(value) = llm.get(kv(&field.key)) {
                llm_out.insert(kv(&field.key), value.clone());
            }
        }
        (shared, asr_out, llm_out, mode, differed)
    }

    /// Speech credentials as the old runtime resolved them for one model: the
    /// selected one when it is this provider's, else the first it listed.
    /// `audio.credentials.<id>` wins over the model's own block, key by key.
    fn old_asr_credentials(
        &self,
        provider: &ProviderEntry,
        selected: Option<&str>,
        report: &mut Report,
    ) -> Mapping {
        let id = provider.id.as_str();
        let model = selected
            .filter(|s| self.owner(s) == Some(id))
            .or_else(|| self.asr_ids(provider).first().copied())
            .or_else(|| {
                self.models
                    .iter()
                    .find(|m| m.category == "asr" && m.provider == Some(id))
                    .map(|m| m.id)
            });
        let scoped = self
            .audio
            .get("credentials")
            .and_then(|c| c.get(id))
            .and_then(Value::as_mapping);
        let block = model
            .and_then(|m| self.audio.get(m))
            .and_then(Value::as_mapping);
        let mut out = Mapping::new();
        let declared = provider
            .credentials
            .shared
            .fields
            .iter()
            .chain(&provider.credentials.asr.fields);
        for key in declared.map(|f| f.key.as_str()).chain(["url_base"]) {
            if let Some(value) = scoped
                .and_then(|s| s.get(kv(key)))
                .or_else(|| block.and_then(|b| b.get(kv(key))))
            {
                out.insert(kv(key), value.clone());
            }
        }
        let stray = scoped.into_iter().flatten().any(|(k, _)| {
            k.as_str()
                .is_some_and(|k| k != "url_base" && !provider.is_credential(k))
        });
        if stray {
            report.add(Code::ParamsDropped, format!("audio.credentials.{id}"));
        }
        out
    }

    /// Polishing credentials as `resolve_endpoint` read them: the provider's
    /// section, falling back to the top-level fields for the active provider
    /// unless a `custom_openai` section exists, whose values are used as is.
    fn old_llm_credentials(&self, id: &str, active: Option<&str>, report: &mut Report) -> Mapping {
        let section = self.llm_section(id);
        let custom_present =
            id == CUSTOM_OPENAI && self.llm.get(CUSTOM_OPENAI).is_some_and(Value::is_mapping);
        let mut out = Mapping::new();
        for key in ["url", "api_key"] {
            let own = section.get(key);
            let value = if custom_present || own.and_then(filled).is_some() {
                own
            } else if active == Some(id) && self.llm.get(key).is_some_and(Value::is_string) {
                self.llm.get(key)
            } else {
                own
            };
            if let Some(value) = value {
                out.insert(kv(key), value.clone());
            }
        }
        if id == "ollama" && section.get("api_key").and_then(filled).is_some() {
            report.add(Code::OllamaKeyDropped, "llm.ollama.api_key");
        }
        out
    }

    fn llm_section(&self, id: &str) -> &Value {
        if id == CUSTOM_OPENAI {
            if let Some(section) = self.llm.get(CUSTOM_OPENAI).filter(|s| s.is_mapping()) {
                return section;
            }
            return self.llm.get("openai_compatible").unwrap_or(&NULL);
        }
        self.llm.get(id).unwrap_or(&NULL)
    }

    /// The polishing models of a provider. `None` when it never had a list.
    fn llm_models(&self, id: &str, report: &mut Report) -> Option<Vec<Mapping>> {
        let section = self.llm_section(id);
        let entries = match section.get("models") {
            Some(Value::Sequence(entries)) => entries,
            None | Some(Value::Null) => {
                // No list: the old page showed the cached registry presets.
                let presets: Vec<Mapping> = self
                    .models
                    .iter()
                    .filter(|m| m.category == "llm" && m.provider == Some(id))
                    .map(|m| {
                        let mut entry = Mapping::new();
                        entry.insert(kv("id"), kv(m.id));
                        entry.insert(kv("request_model"), kv(m.request_model.unwrap_or(m.id)));
                        entry
                    })
                    .collect();
                return (!presets.is_empty()).then_some(presets);
            }
            Some(_) => {
                report.add(Code::LlmEntryDropped, format!("llm.{id}.models"));
                return None;
            }
        };
        let mut models = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let Some(model_id) = entry.get("id").and_then(filled) else {
                report.add(Code::LlmEntryDropped, format!("llm.{id}.models[{index}]"));
                continue;
            };
            let mut out = Mapping::new();
            out.insert(kv("id"), kv(model_id));
            if let Some(name) = entry.get("name").filter(|n| n.is_string()) {
                out.insert(kv("name"), name.clone());
            }
            let request = entry.get("model_id").and_then(filled).or_else(|| {
                self.models
                    .iter()
                    .find(|m| m.category == "llm" && m.provider == Some(id) && m.id == model_id)
                    .and_then(|m| m.request_model)
            });
            if let Some(request) = request {
                out.insert(kv("request_model"), kv(request));
            }
            if let Some(params) = entry.get("params").filter(|p| p.is_mapping()) {
                out.insert(kv("params"), params.clone());
            }
            models.push(out);
        }
        Some(models)
    }

    /// The polishing model in use: the default when it names an entry, else
    /// the provider's single model string, else the first entry.
    fn llm_selection(&self, id: &str, models: &mut Option<Vec<Mapping>>) -> Option<String> {
        let has = |models: &Option<Vec<Mapping>>, name: &str| {
            models
                .iter()
                .flatten()
                .any(|m| m.get(kv("id")).and_then(Value::as_str) == Some(name))
        };
        if let Some(default) = self.llm.get("default_model").and_then(filled) {
            if has(models, default) {
                return Some(default.to_string());
            }
        }
        let single = self
            .llm_section(id)
            .get("model")
            .and_then(filled)
            .or_else(|| self.llm.get("model").and_then(filled));
        if let Some(single) = single {
            if !has(models, single) {
                let mut entry = Mapping::new();
                entry.insert(kv("id"), kv(single));
                models.get_or_insert_with(Vec::new).push(entry);
            }
            return Some(single.to_string());
        }
        models
            .iter()
            .flatten()
            .next()
            .and_then(|m| m.get(kv("id")).and_then(Value::as_str))
            .map(str::to_string)
    }

    fn audio_section(&self) -> Value {
        let mut defaults = self
            .audio
            .get("asr_defaults")
            .and_then(Value::as_mapping)
            .cloned()
            .unwrap_or_default();
        if let Some(simulate) = self.audio.get("stream_simulate") {
            if !defaults.contains_key(kv("stream_simulate")) {
                defaults.insert(kv("stream_simulate"), simulate.clone());
            }
        }
        let mut audio = Mapping::new();
        if !defaults.is_empty() {
            audio.insert(kv("asr_defaults"), Value::Mapping(defaults));
        }
        Value::Mapping(audio)
    }
}

/// The user-added OpenRouter models: those of `audio.custom_models` first,
/// then those only the old registry copy has. Neither list says what the other
/// lacks was deleted, so both are kept.
fn customs(
    audio: &Value,
    legacy: Option<&Json>,
    catalog: &ModelRegistry,
    report: &mut Report,
) -> Vec<Custom> {
    let mut found: Vec<Custom> = Vec::new();
    let mut keep = |custom: Option<Custom>, path: String, report: &mut Report| match custom {
        Some(c) if catalog.model(&c.id).is_none() && !found.iter().any(|f| f.id == c.id) => {
            found.push(c)
        }
        Some(c) if found.iter().any(|f| f.id == c.id) => {}
        _ => report.add(Code::RegistryEntryUnrecognised, path),
    };
    for (index, entry) in audio
        .get("custom_models")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let custom = (|| {
            let slug = entry.get("model").and_then(filled)?;
            Some(Custom {
                id: entry.get("id").and_then(filled)?.to_string(),
                name: entry
                    .get("name")
                    .and_then(filled)
                    .unwrap_or(slug)
                    .to_string(),
                slug: slug.to_string(),
            })
        })();
        keep(custom, format!("audio.custom_models[{index}]"), report);
    }
    for (index, entry) in legacy
        .and_then(|r| r.get("models"))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, m)| m.get("custom").and_then(Json::as_bool) == Some(true))
    {
        let custom = (|| {
            if text(entry.get("engine")) != Some(OPENROUTER) {
                return None;
            }
            let slug = text(entry.pointer("/default_config/model"))?;
            Some(Custom {
                id: text(entry.get("id"))?.to_string(),
                name: text(entry.get("name")).unwrap_or(slug).to_string(),
                slug: slug.to_string(),
            })
        })();
        keep(custom, format!("registry.models[{index}]"), report);
    }
    found
}

fn text(value: Option<&Json>) -> Option<&str> {
    value
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The Volcengine address as v2.1.9 built it, split into the base format 2
/// stores and the recognition mode, when it is not the catalog default.
fn doubao_url(
    credentials: &Mapping,
    block: &Value,
    report: &mut Report,
) -> (Option<Value>, Option<&'static str>) {
    let mode_of = |url: &str| -> Option<&'static str> {
        let url = url.trim().trim_end_matches('/');
        if url.ends_with(&format!("/{NOSTREAM}")) {
            Some(NOSTREAM)
        } else if url.ends_with(&format!("/{ASYNC}")) {
            Some(ASYNC)
        } else {
            None
        }
    };
    let strip = |url: &str| -> String {
        let url = url.trim().trim_end_matches('/');
        [NOSTREAM, ASYNC]
            .iter()
            .find_map(|mode| url.strip_suffix(&format!("/{mode}")))
            .unwrap_or(url)
            .to_string()
    };
    let keep_mode = |mode: Option<&'static str>| mode.filter(|m| *m == NOSTREAM);
    if let Some(base) = credentials.get(kv("url_base")).and_then(filled) {
        // The base came with the mode of the model's own address.
        let model_url = block
            .get("url")
            .and_then(Value::as_str)
            .or_else(|| credentials.get(kv("url")).and_then(Value::as_str))
            .unwrap_or("");
        return (Some(kv(&strip(base))), keep_mode(mode_of(model_url)));
    }
    let Some(url) = credentials.get(kv("url")).and_then(Value::as_str) else {
        return (None, None);
    };
    if url.trim().is_empty() {
        return (Some(kv("")), None);
    }
    let mode = mode_of(url);
    if mode.is_none() {
        report.add(
            Code::DoubaoUrlPathChanged,
            "providers.bytedance.asr.credentials.url",
        );
    }
    (Some(kv(&strip(url))), keep_mode(mode))
}

/// A capability block. Speech lists are written when they hold a model;
/// a polishing list also when it was saved empty.
fn capability(name: &str, credentials: Mapping, models: Option<Vec<Mapping>>) -> Mapping {
    let mut block = Mapping::new();
    if !credentials.is_empty() {
        block.insert(kv("credentials"), Value::Mapping(credentials));
    }
    if let Some(models) = models.filter(|m| !m.is_empty() || name == "llm") {
        let models = models.into_iter().map(Value::Mapping).collect();
        block.insert(kv("models"), Value::Sequence(models));
    }
    let mut out = Mapping::new();
    if !block.is_empty() {
        out.insert(kv(name), Value::Mapping(block));
    }
    out
}

fn is(entry: &Mapping, id: &str) -> bool {
    entry.get(kv("id")).and_then(Value::as_str) == Some(id)
}

fn selection(provider: &str, model: &str) -> Value {
    let mut out = Mapping::new();
    out.insert(kv("provider"), kv(provider));
    out.insert(kv("model_id"), kv(model));
    Value::Mapping(out)
}

fn canonical(id: &str) -> &str {
    if id == "openai_compatible" {
        CUSTOM_OPENAI
    } else {
        id
    }
}

/// A string with something in it.
fn filled(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

/// An address for comparison: blank counts as the catalog default.
fn normalized(value: Option<&Value>) -> Option<String> {
    value
        .and_then(filled)
        .map(|url| url.trim().trim_end_matches('/').to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{fixtures, resolve_active};
    use serde_json::json;

    /// The models of a v2.1.9 registry copy, in its order, plus what users
    /// added from the OpenRouter catalog.
    fn legacy_registry(extra: Json) -> Json {
        let mut models = vec![
            // Copies older than v2.1.0 name no provider.
            json!({"id": "doubao-streaming", "category": "asr"}),
            json!({"id": "elevenlabs-realtime", "provider": "elevenlabs", "category": "asr"}),
            json!({"id": "qwen-asr-message", "provider": "qwen", "category": "asr"}),
            json!({"id": "qwen-asr-streaming", "provider": "qwen", "category": "asr"}),
            json!({"id": "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8", "provider": "local_asr", "category": "asr"}),
        ];
        models.extend(extra.as_array().cloned().unwrap_or_default());
        json!({"version": 28, "models": models})
    }

    fn custom(id: &str, slug: &str) -> Json {
        json!({"id": id, "provider": "openrouter", "category": "asr", "engine": "openrouter",
               "custom": true, "name": "Named", "default_config": {"model": slug}})
    }

    fn upgrade(yaml: &str, legacy: Option<Json>) -> (AppConfig, Value, Report) {
        let mut report = Report::default();
        let config: Value = serde_norway::from_str(yaml).unwrap();
        let out = convert(&config, legacy.as_ref(), &fixtures::registry(), &mut report).unwrap();
        (serde_norway::from_value(out.clone()).unwrap(), out, report)
    }

    fn ids(config: &AppConfig, provider: &str, capability: CapabilityKind) -> Vec<String> {
        config
            .provider(provider)
            .and_then(|p| p.capability(capability))
            .map(|c| c.models().iter().map(|m| m.id.clone()).collect())
            .unwrap_or_default()
    }

    fn selected(config: &AppConfig, capability: CapabilityKind) -> Option<(String, String)> {
        config
            .selection(capability)
            .map(|s| (s.provider.clone(), s.model_id.clone()))
    }

    fn pair(provider: &str, model: &str) -> Option<(String, String)> {
        Some((provider.into(), model.into()))
    }

    const RELEASED: &str = r#"
config_version: 1
app: {hotkey: F13, autoLaunch: true}
audio:
  provider: qwen-asr-streaming
  models: [qwen-asr-streaming, qwen-asr-message, doubao-streaming]
  asr_defaults: {num_threads: 2}
  credentials:
    qwen: {api_key: test-qwen, url: "wss://asr.example/ws"}
    bytedance: {api_key: test-doubao, url_base: "wss://relay.example/sauc"}
  qwen-asr-streaming: {language_hints: [], disfluency_removal_enabled: false}
  doubao-streaming: {url: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_nostream", enable_itn: false}
  elevenlabs-realtime: {commit_strategy: manual}
llm:
  provider: qwen
  default_model: qwen-flash
  qwen:
    api_key: test-qwen
    url: "https://llm.example/v1"
    model: ""
    models:
      - {id: qwen-plus, model_id: qwen-plus-latest}
      - {id: qwen-flash, name: Flash, params: {temperature: 0.2, reasoning_effort: low}}
  deepseek: {models: []}
model_providers:
  added: [bytedance, qwen, deepseek, elevenlabs, local_asr]
"#;

    #[test]
    fn a_released_profile_keeps_models_order_params_credentials_and_selections() {
        let (config, out, report) = upgrade(RELEASED, Some(legacy_registry(json!([]))));
        let asr = CapabilityKind::Asr;
        let llm = CapabilityKind::Llm;
        // The order the old page listed, not the order of `audio.models`.
        assert_eq!(
            ids(&config, "qwen", asr),
            ["qwen-asr-message", "qwen-asr-streaming"]
        );
        assert_eq!(ids(&config, "bytedance", asr), ["doubao-streaming"]);
        assert!(ids(&config, "elevenlabs", asr).is_empty());
        assert!(report.has(Code::HiddenModelParams));
        assert_eq!(ids(&config, "qwen", llm), ["qwen-plus", "qwen-flash"]);
        assert!(config
            .provider("deepseek")
            .unwrap()
            .llm
            .as_ref()
            .unwrap()
            .models
            .is_some());
        assert_eq!(selected(&config, asr), pair("qwen", "qwen-asr-streaming"));
        assert_eq!(selected(&config, llm), pair("qwen", "qwen-flash"));
        assert_eq!(out["app"]["autoLaunch"], Value::Bool(true));
        assert_eq!(
            out["audio"]["asr_defaults"]["num_threads"].as_u64(),
            Some(2)
        );

        let catalog = fixtures::registry();
        let speech = resolve_active(&config, &catalog, asr).unwrap();
        assert_eq!(speech.credential("url"), Some("wss://asr.example/ws"));
        assert_eq!(speech.credential("api_key"), Some("test-qwen"));
        assert_eq!(speech.user_params()["enable_ddc"], Value::Bool(false));
        assert!(speech.user_params()["language_hints"]
            .as_sequence()
            .unwrap()
            .is_empty());
        let polish = resolve_active(&config, &catalog, llm).unwrap();
        assert_eq!(polish.credential("url"), Some("https://llm.example/v1"));
        assert_eq!(polish.user_params()["temperature"].as_f64(), Some(0.2));
        assert_eq!(
            polish.user_params()["reasoning_effort"].as_str(),
            Some("low")
        );
        let plus = &config
            .provider("qwen")
            .unwrap()
            .llm
            .as_ref()
            .unwrap()
            .models()[0];
        assert_eq!(plus.request_model(), Some("qwen-plus-latest"));

        // Volcengine keeps its relay and sentence mode, as base and parameter.
        let doubao = config.provider("bytedance").unwrap().asr.as_ref().unwrap();
        assert_eq!(
            doubao.credentials["url"].as_str(),
            Some("wss://relay.example/sauc")
        );
        assert_eq!(doubao.credentials["api_key"].as_str(), Some("test-doubao"));
        let params = doubao.models()[0].params();
        assert_eq!(params["recognition_mode"].as_str(), Some(NOSTREAM));
        assert_eq!(params["enable_itn"], Value::Bool(false));
    }

    #[test]
    fn user_added_openrouter_models_come_from_either_source_without_duplicates() {
        let yaml = |customs: &str| {
            format!("config_version: 1\naudio:\n  provider: openrouter-b\n{customs}model_providers:\n  added: [openrouter]\n")
        };
        let json_only = legacy_registry(json!([
            custom("openrouter-a", "vendor/a"),
            custom("openrouter-b", "vendor/b")
        ]));
        let both_yaml = "  custom_models:\n    - {id: openrouter-b, name: Mine, model: vendor/b}\n    - {id: openrouter-c, name: '', model: vendor/c}\n";
        for (customs, legacy, expected) in [
            (
                "",
                Some(json_only.clone()),
                vec!["openrouter-a", "openrouter-b"],
            ),
            (both_yaml, None, vec!["openrouter-b", "openrouter-c"]),
            (
                both_yaml,
                Some(json_only),
                vec!["openrouter-b", "openrouter-c", "openrouter-a"],
            ),
            ("", None, vec![]),
        ] {
            let (config, _, _) = upgrade(&yaml(customs), legacy);
            assert_eq!(
                ids(&config, OPENROUTER, CapabilityKind::Asr),
                expected,
                "{customs}"
            );
            let models = config.provider(OPENROUTER).and_then(|p| p.asr.as_ref());
            if let Some(b) = models.and_then(|m| m.model("openrouter-b")) {
                assert_eq!(b.request_model(), Some("vendor/b"));
                assert_eq!(
                    selected(&config, CapabilityKind::Asr),
                    pair(OPENROUTER, "openrouter-b")
                );
            }
            if let Some(c) = models.and_then(|m| m.model("openrouter-c")) {
                assert_eq!(c.name.as_deref(), Some("vendor/c"));
            }
        }
        // Each converted entry resolves through the runtime's own path.
        let (config, _, _) = upgrade(&yaml(both_yaml), None);
        let catalog = crate::model::with_defined_models(fixtures::registry(), &config);
        assert_eq!(
            resolve_active(&config, &catalog, CapabilityKind::Asr)
                .unwrap()
                .request_model(),
            "vendor/b"
        );
    }

    #[test]
    fn a_removed_provider_and_unknown_entries_stay_out_and_are_reported() {
        let registry = legacy_registry(json!([
            custom("openrouter-a", "vendor/a"),
            {"id": "mine", "custom": true, "engine": "sherpa-onnx", "category": "asr"},
        ]));
        let yaml = "config_version: 1\naudio:\n  provider: ''\n  credentials:\n    openrouter: {api_key: test-stale}\nmodel_providers:\n  added: [bytedance, nonsense]\n  credentials:\n    qwen: {api_key: test-reserved}\n";
        let (config, out, report) = upgrade(yaml, Some(registry));
        assert!(config.provider(OPENROUTER).is_none());
        assert!(config.provider("nonsense").is_none());
        for code in [
            Code::ProviderNotAdded,
            Code::UnknownProvider,
            Code::RegistryEntryUnrecognised,
            Code::SharedCredentialsIgnored,
        ] {
            assert!(report.has(code), "{code:?}");
        }
        assert_eq!(selected(&config, CapabilityKind::Asr), None);
        let written = serde_norway::to_string(&out).unwrap();
        assert!(!written.contains("test-stale") && !written.contains("test-reserved"));
    }

    fn shared(asr: &str, llm: &str, provider: &str, model: &str) -> (AppConfig, Report) {
        let yaml = format!(
            "config_version: 1\naudio:\n  provider: {model}\n  credentials:\n    {provider}: {asr}\nllm:\n  provider: {provider}\n  {provider}: {llm}\nmodel_providers:\n  added: [{provider}]\n  \n"
        );
        let customs = legacy_registry(json!([custom("openrouter-a", "vendor/a")]));
        let (config, _, report) = upgrade(&yaml, Some(customs));
        (config, report)
    }

    #[test]
    fn a_shared_key_is_the_first_filled_one_and_a_different_polishing_key_clears_its_selection() {
        let llm_models = "models: [{id: m}]";
        for (asr, llm, key, polishing_kept) in [
            (
                "{api_key: test-a}",
                "{api_key: test-a, models: [{id: m}]}",
                Some("test-a"),
                true,
            ),
            (
                "{api_key: test-a}",
                "{api_key: test-b, models: [{id: m}]}",
                Some("test-a"),
                false,
            ),
            (
                "{api_key: ''}",
                "{api_key: test-b, models: [{id: m}]}",
                Some("test-b"),
                true,
            ),
            (
                "{api_key: test-a}",
                "{models: [{id: m}]}",
                Some("test-a"),
                true,
            ),
            (
                "{api_key: ''}",
                "{api_key: '', models: [{id: m}]}",
                Some(""),
                true,
            ),
        ] {
            let (config, report) = shared(asr, llm, "qwen", "qwen-asr-message");
            let qwen = config.provider("qwen").unwrap();
            assert_eq!(
                qwen.credentials.get("api_key").and_then(Value::as_str),
                key,
                "{asr} {llm}"
            );
            assert!(qwen
                .asr
                .as_ref()
                .is_none_or(|a| !a.credentials.contains_key("api_key")));
            assert_eq!(
                selected(&config, CapabilityKind::Asr),
                pair("qwen", "qwen-asr-message")
            );
            let polishing = selected(&config, CapabilityKind::Llm);
            assert_eq!(polishing.is_some(), polishing_kept, "{asr} {llm}");
            assert_eq!(report.has(Code::SharedKeyDiffered), !polishing_kept);
            assert_eq!(report.has(Code::LlmSelectionCleared), !polishing_kept);
            assert_eq!(
                ids(&config, "qwen", CapabilityKind::Llm),
                ["m"],
                "{llm_models}"
            );
        }
    }

    #[test]
    fn qwen_keeps_both_addresses_and_openrouter_takes_the_address_of_the_kept_key() {
        let (config, report) = shared(
            "{api_key: test-a, url: 'wss://asr.example/ws'}",
            "{api_key: test-a, url: 'https://llm.example/v1', models: [{id: m}]}",
            "qwen",
            "qwen-asr-message",
        );
        let qwen = config.provider("qwen").unwrap();
        assert_eq!(
            qwen.asr.as_ref().unwrap().credentials["url"].as_str(),
            Some("wss://asr.example/ws")
        );
        assert_eq!(
            qwen.llm.as_ref().unwrap().credentials["url"].as_str(),
            Some("https://llm.example/v1")
        );
        assert!(!report.has(Code::SharedUrlDiffered));

        for (asr, llm, url) in [
            (
                "{api_key: test-a, url: 'https://a.example/v1'}",
                "{api_key: test-b, url: 'https://b.example/v1'}",
                Some("https://a.example/v1"),
            ),
            (
                "{api_key: '', url: 'https://a.example/v1'}",
                "{api_key: test-b, url: 'https://b.example/v1'}",
                Some("https://b.example/v1"),
            ),
            (
                "{api_key: test-a}",
                "{api_key: test-a, url: 'https://b.example/v1'}",
                None,
            ),
        ] {
            let (config, report) = shared(asr, llm, OPENROUTER, "openrouter-a");
            let openrouter = config.provider(OPENROUTER).unwrap();
            assert_eq!(
                openrouter.credentials.get("url").and_then(Value::as_str),
                url,
                "{asr} {llm}"
            );
            assert!(report.has(Code::SharedUrlDiffered));
            assert_eq!(
                selected(&config, CapabilityKind::Asr),
                pair(OPENROUTER, "openrouter-a")
            );
        }
    }

    #[test]
    fn speech_credentials_come_from_one_model_and_are_never_merged_across_blocks() {
        // Only the scoped values and those of the selected model count.
        let yaml = "config_version: 1\naudio:\n  provider: qwen-asr-streaming\n  qwen-asr-message: {api_key: test-message}\n  qwen-asr-streaming: {url: 'wss://stream.example/ws'}\nmodel_providers:\n  added: [qwen]\n";
        let (config, _, _) = upgrade(yaml, None);
        let qwen = config.provider("qwen").unwrap();
        assert!(!qwen.credentials.contains_key("api_key"));
        assert_eq!(
            qwen.asr.as_ref().unwrap().credentials["url"].as_str(),
            Some("wss://stream.example/ws")
        );
        // A scoped value wins over the block, an explicit blank included.
        let yaml = "config_version: 1\naudio:\n  provider: elevenlabs-realtime\n  credentials:\n    elevenlabs: {api_key: ''}\n  elevenlabs-realtime: {api_key: test-old, commit_strategy: manual}\nmodel_providers:\n  added: [elevenlabs]\n";
        let (config, out, _) = upgrade(yaml, None);
        let eleven = config.provider("elevenlabs").unwrap().asr.as_ref().unwrap();
        assert_eq!(eleven.credentials["api_key"].as_str(), Some(""));
        assert!(!eleven.models()[0].params().contains_key("api_key"));
        assert!(!serde_norway::to_string(&out).unwrap().contains("test-old"));
    }

    #[test]
    fn a_volcengine_address_keeps_its_mode_or_is_reported_when_it_has_none() {
        for (url, base, mode, reported) in [
            (
                "wss://relay.example/sauc/bigmodel_nostream",
                "wss://relay.example/sauc",
                Some(NOSTREAM),
                false,
            ),
            (
                "wss://relay.example/sauc/bigmodel_async/",
                "wss://relay.example/sauc",
                None,
                false,
            ),
            (
                "wss://relay.example/transcribe",
                "wss://relay.example/transcribe",
                None,
                true,
            ),
        ] {
            let yaml = format!("config_version: 1\naudio:\n  provider: doubao-streaming\n  doubao-streaming: {{url: '{url}', app_id: test-app}}\n");
            let (config, _, report) = upgrade(&yaml, None);
            let doubao = config.provider("bytedance").unwrap().asr.as_ref().unwrap();
            assert_eq!(doubao.credentials["url"].as_str(), Some(base));
            assert_eq!(doubao.credentials["app_id"].as_str(), Some("test-app"));
            assert_eq!(
                doubao.models()[0]
                    .params()
                    .get("recognition_mode")
                    .and_then(Value::as_str),
                mode
            );
            assert_eq!(report.has(Code::DoubaoUrlPathChanged), reported);
            assert_eq!(
                selected(&config, CapabilityKind::Asr),
                pair("bytedance", DOUBAO)
            );
        }
    }

    #[test]
    fn selections_follow_the_released_precedence() {
        let asr = |provider: &str| {
            let yaml = format!("config_version: 1\naudio:\n{provider}");
            let (config, _, report) = upgrade(&yaml, None);
            (
                selected(&config, CapabilityKind::Asr),
                report.has(Code::SelectionDropped),
            )
        };
        // No model named at all meant Doubao; a blank one meant none.
        assert_eq!(
            asr("  models: [doubao-streaming]\n"),
            (pair("bytedance", DOUBAO), false)
        );
        assert_eq!(asr("  provider: ''\n"), (None, false));
        assert_eq!(asr("  provider: retired-model\n"), (None, true));

        let llm = |section: &str| {
            let yaml = format!("config_version: 1\nllm:\n{section}model_providers:\n  added: [bytedance, deepseek]\n");
            let (config, _, _) = upgrade(&yaml, None);
            (
                selected(&config, CapabilityKind::Llm),
                ids(&config, "deepseek", CapabilityKind::Llm),
            )
        };
        let list = "  deepseek: {models: [{id: a}, {id: b}]}\n";
        assert_eq!(
            llm(&format!("  provider: deepseek\n  default_model: b\n{list}")).0,
            pair("deepseek", "b")
        );
        assert_eq!(
            llm(&format!(
                "  provider: deepseek\n  default_model: gone\n{list}"
            ))
            .0,
            pair("deepseek", "a")
        );
        let (single, models) =
            llm("  provider: deepseek\n  deepseek: {model: own, models: [{id: a}]}\n");
        assert_eq!(
            (single, models),
            (pair("deepseek", "own"), vec!["a".into(), "own".into()])
        );
        assert_eq!(llm(&format!("  provider: ''\n{list}")).0, None);
        // No provider named meant Volcengine.
        assert_eq!(
            llm("  bytedance: {models: [{id: v}]}\n").0,
            pair("bytedance", "v")
        );
    }

    #[test]
    fn custom_openai_blanks_stay_blank_and_the_old_alias_still_reads() {
        let catalog = fixtures::registry();
        let polishing = |llm: &str| {
            let yaml = format!("config_version: 1\nllm:\n  provider: custom_openai\n  url: 'https://top.example/v1'\n  api_key: test-top\n{llm}model_providers:\n  added: [custom_openai]\n");
            upgrade(&yaml, None).0
        };
        let config = polishing("  custom_openai: {url: '', api_key: '', models: [{id: m}]}\n");
        let resolved = resolve_active(&config, &catalog, CapabilityKind::Llm).unwrap();
        assert_eq!(resolved.credential("url"), Some(""));
        assert_eq!(resolved.credential("api_key"), Some(""));
        let config = polishing("  custom_openai: null\n  openai_compatible: {url: 'https://old.example/v1', models: [{id: m}]}\n");
        let resolved = resolve_active(&config, &catalog, CapabilityKind::Llm).unwrap();
        assert_eq!(resolved.credential("url"), Some("https://old.example/v1"));
        assert_eq!(resolved.credential("api_key"), Some("test-top"));
    }

    #[test]
    fn a_missing_list_uses_cached_presets_and_unsupported_values_are_reported() {
        let registry = legacy_registry(json!([
            {"id": "cached", "provider": "deepseek", "category": "llm", "default_config": {"model_id": "vendor-cached"}},
        ]));
        let yaml = "config_version: 1\nllm:\n  provider: deepseek\n  deepseek: {models: null}\n  ollama: {api_key: test-ollama}\nmodel_providers:\n  added: [deepseek, ollama]\n";
        let (config, out, report) = upgrade(yaml, Some(registry));
        let cached = &config
            .provider("deepseek")
            .unwrap()
            .llm
            .as_ref()
            .unwrap()
            .models()[0];
        assert_eq!(
            (cached.id.as_str(), cached.request_model()),
            ("cached", Some("vendor-cached"))
        );
        assert_eq!(
            selected(&config, CapabilityKind::Llm),
            pair("deepseek", "cached")
        );
        assert!(report.has(Code::OllamaKeyDropped));
        assert!(!serde_norway::to_string(&out)
            .unwrap()
            .contains("test-ollama"));
    }

    #[test]
    fn providers_are_derived_when_the_list_was_never_saved() {
        let yaml = "config_version: 1\naudio:\n  provider: qwen-asr-message\n  credentials:\n    elevenlabs: {api_key: test-e}\nllm:\n  provider: deepseek\n  openai: {api_key: test-o}\n";
        let (config, _, _) = upgrade(yaml, None);
        let mut providers: Vec<_> = config.providers.keys().cloned().collect();
        providers.sort();
        assert_eq!(
            providers,
            [
                "bytedance",
                "deepseek",
                "elevenlabs",
                "local_asr",
                "openai",
                "qwen"
            ]
        );
    }

    #[test]
    fn report_paths_never_carry_stored_values() {
        let secret = "test-secret-token";
        let yaml = format!(
            "config_version: 1\naudio:\n  custom_models:\n    - {{id: {secret}, model: ''}}\n  {secret}: {{language: en}}\nllm:\n  provider: deepseek\n  deepseek: {{models: [{{name: {secret}}}]}}\nmodel_providers:\n  added: [openrouter, deepseek, {secret}]\n"
        );
        let (_, _, report) = upgrade(&yaml, None);
        assert!(report.items.len() >= 4);
        assert!(!serde_json::to_string(&report).unwrap().contains(secret));
    }
}
