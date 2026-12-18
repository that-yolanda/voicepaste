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
use crate::model::{CapabilityKind, CredentialSpec, ModelCategory, ModelRegistry, ProviderEntry};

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
    let src = Source::new(config, legacy, catalog, report);
    let added = src.added_providers(config, report);
    let selected_asr = match src.audio.get("provider") {
        // v2.1.9 used Doubao when no model was named at all.
        None => Some(DOUBAO),
        Some(value) => filled(value),
    };
    let llm_provider = match src.llm.get("provider") {
        None => Some("bytedance"),
        Some(value) => filled(value).map(canonical),
    };
    let (mut providers, mut converted) = (Mapping::new(), BTreeSet::new());
    let (mut active_asr, mut active_llm) = (Value::Null, Value::Null);
    for provider in added.iter().filter_map(|id| catalog.provider(id)) {
        let id = provider.id.as_str();
        let serves = |capability| provider.capabilities.contains(&capability);
        // Empty for a provider without speech models.
        let asr_ids = src.asr_ids(provider, report);
        converted.extend(asr_ids.iter().copied());
        // The old runtime read speech credentials for one model at a time.
        let model = selected_asr
            .filter(|s| src.owner(s) == Some(id))
            .or(asr_ids.first().copied())
            .or_else(|| {
                src.models
                    .iter()
                    .find(|m| m.category == "asr" && m.provider == Some(id))
                    .map(|m| m.id)
            });
        let asr = src.old_asr_credentials(provider, model, report);
        let llm = if serves(CapabilityKind::Llm) {
            src.old_llm_credentials(id, llm_provider, report)
        } else {
            Mapping::new()
        };
        let key = |m: &Mapping| m.get(kv("api_key")).and_then(filled).map(String::from);
        let (key_asr, key_llm) = (key(&asr), key(&llm));
        // Only a key both sides share can conflict; Volcengine keeps two.
        let shares_key = fields(&provider.credentials.shared).any(|f| f == "api_key");
        let differed = shares_key && matches!((&key_asr, &key_llm), (Some(a), Some(l)) if a != l);
        if differed {
            report.add(
                Code::SharedKeyDiffered,
                format!("providers.{id}.credentials.api_key"),
            );
        }
        // The first key in speech, polishing order wins, and the OpenRouter
        // address comes from the same side.
        let (kept, other) = if key_asr.is_some() || key_llm.is_none() {
            (&asr, &llm)
        } else {
            (&llm, &asr)
        };
        let mut shared = Mapping::new();
        for field in fields(&provider.credentials.shared) {
            let (value, rest) = (kept.get(kv(field)), other.get(kv(field)));
            if field != "api_key" && rest.is_some() && normalized(value) != normalized(rest) {
                report.add(
                    Code::SharedUrlDiffered,
                    format!("providers.{id}.credentials.{field}"),
                );
            }
            let no_key = key_asr.is_none() && key_llm.is_none();
            if let Some(value) = value.or(rest.filter(|_| no_key)) {
                shared.insert(kv(field), value.clone());
            }
        }
        let mut out = Mapping::new();
        put(&mut out, "credentials", shared);
        if serves(CapabilityKind::Asr) {
            let mut credentials = pick(&provider.credentials.asr, &asr);
            let mut mode = None;
            if id == "bytedance" {
                credentials.remove(kv("url"));
                if let Some((url, found)) = doubao_url(&asr, src.audio.get(DOUBAO), report) {
                    credentials.insert(kv("url"), kv(url));
                    mode = found;
                }
            }
            let models = src.asr_models(provider, &asr_ids, mode, report);
            if let Some(selected) = selected_asr.filter(|s| asr_ids.contains(s)) {
                // v2.1.9 sent nothing for an OpenRouter model whose id was cleared.
                let model = src.audio.get(selected).and_then(|b| b.get("model"));
                if id == OPENROUTER
                    && model
                        .and_then(Value::as_str)
                        .is_some_and(|m| m.trim().is_empty())
                {
                    report.add(Code::RequestModelBlank, "audio.provider");
                } else {
                    active_asr = selection(id, selected);
                }
            }
            // An explicitly empty visibility list is kept as an empty list.
            let explicit =
                id != OPENROUTER && src.audio.get("models").is_some_and(Value::is_sequence);
            let models = (explicit || !models.is_empty()).then_some(models);
            put(&mut out, "asr", block(credentials, models));
        }
        if serves(CapabilityKind::Llm) {
            let mut models = src.llm_models(provider, report);
            if llm_provider == Some(id) {
                match src.llm_selection(id, &mut models) {
                    // The key kept is not the one polishing used: nothing is
                    // selected until the user checks the provider.
                    Some(_) if differed => report.add(Code::LlmSelectionCleared, "active.llm"),
                    Some(model) => active_llm = selection(id, &model),
                    None => {}
                }
            }
            put(
                &mut out,
                "llm",
                block(pick(&provider.credentials.llm, &llm), models),
            );
        }
        providers.insert(kv(id), Value::Mapping(out));
    }
    src.report_residue(&added, &converted, report);
    if selected_asr.is_some() && active_asr.is_null() {
        report.add(Code::SelectionDropped, "audio.provider");
    }
    if active_llm.is_null() && llm_provider.is_some_and(|p| !added.iter().any(|id| id == p)) {
        report.add(Code::SelectionDropped, "llm.provider");
    }

    // `app` and keys of no known section keep their place in the original map.
    let mut root = config.as_mapping().cloned().unwrap_or_default();
    root.remove(kv("llm"));
    root.remove(kv("model_providers"));
    root.insert(kv("config_version"), Value::from(CONFIG_VERSION));
    // Like a fresh install, a profile without shared defaults has no `audio`.
    root.remove(kv("audio"));
    put(&mut root, "audio", src.audio_section());
    root.insert(kv("providers"), Value::Mapping(providers));
    let active = [(kv("asr"), active_asr), (kv("llm"), active_llm)];
    root.insert(kv("active"), Value::Mapping(active.into_iter().collect()));
    let out = Value::Mapping(root);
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
        Self {
            audio,
            llm: config.get("llm").unwrap_or(&NULL),
            catalog,
            models,
            customs: customs(audio, legacy, catalog, report),
        }
    }

    /// The providers the old settings page listed, as `deriveAddedProviders`
    /// worked them out when the list was never saved.
    fn added_providers(&self, config: &Value, report: &mut Report) -> Vec<String> {
        let section = config.get("model_providers").unwrap_or(&NULL);
        let ids: Vec<String> = match section.get("added").and_then(Value::as_sequence) {
            Some(list) => list
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
            None => {
                let mut ids: Vec<String> =
                    DEFAULT_PROVIDERS.iter().map(|id| id.to_string()).collect();
                ids.extend(self.llm.get("provider").and_then(filled).map(String::from));
                for (key, value) in self.llm.as_mapping().into_iter().flatten() {
                    if ["url", "api_key"]
                        .iter()
                        .any(|f| value.get(*f).and_then(filled).is_some())
                    {
                        ids.extend(key.as_str().map(String::from));
                    }
                }
                ids.extend(self.scoped_credential_ids().map(String::from));
                let owner = self
                    .audio
                    .get("provider")
                    .and_then(filled)
                    .and_then(|id| self.owner(id));
                ids.extend(owner.map(String::from));
                ids
            }
        };
        let mut added: Vec<String> = Vec::new();
        for (index, id) in ids.iter().map(|id| canonical(id)).enumerate() {
            if self.catalog.provider(id).is_none() {
                report.add(
                    Code::UnknownProvider,
                    format!("model_providers.added[{index}]"),
                );
            } else if !added.iter().any(|a| a == id) {
                added.push(id.to_string());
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

    fn scoped_credential_ids(&self) -> impl Iterator<Item = &str> {
        let scoped = self.audio.get("credentials").and_then(Value::as_mapping);
        scoped.into_iter().flatten().filter_map(|(k, _)| k.as_str())
    }

    /// Data the conversion leaves in the backup only: providers the old page
    /// no longer listed, and the blocks of models it did not convert.
    fn report_residue(&self, added: &[String], converted: &BTreeSet<&str>, report: &mut Report) {
        let dropped =
            |id: &str| self.catalog.provider(id).is_some() && !added.iter().any(|a| a == id);
        for (key, value) in self.llm.as_mapping().into_iter().flatten() {
            let Some(id) = key.as_str().map(canonical).filter(|id| dropped(id)) else {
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
        for id in self.scoped_credential_ids().filter(|id| dropped(id)) {
            report.add(Code::ProviderNotAdded, format!("audio.credentials.{id}"));
        }
        if !self.customs.is_empty() && !added.iter().any(|id| id == OPENROUTER) {
            report.add(Code::ProviderNotAdded, "audio.custom_models");
        }
        for (index, (key, value)) in self.audio.as_mapping().into_iter().flatten().enumerate() {
            let Some(key) = key
                .as_str()
                .filter(|k| !AUDIO_KEYS.contains(k) && !converted.contains(k))
            else {
                continue;
            };
            let has_params = value.as_mapping().is_some_and(|block| {
                block
                    .keys()
                    .any(|k| k.as_str().is_some_and(|k| !CREDENTIAL_KEYS.contains(&k)))
            });
            match self.catalog.model(key) {
                _ if !has_params => {}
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

    /// The recognition models of a provider the old page showed, in its order,
    /// that format 2 can hold.
    fn asr_ids(&self, provider: &ProviderEntry, report: &mut Report) -> Vec<&str> {
        if provider.id == OPENROUTER {
            return self.customs.iter().map(|c| c.id.as_str()).collect();
        }
        let visible: Option<BTreeSet<&str>> = self
            .audio
            .get("models")
            .and_then(Value::as_sequence)
            .map(|list| list.iter().filter_map(Value::as_str).collect());
        let mut ids = Vec::new();
        for model in self.models.iter().filter(|m| {
            m.category == "asr"
                && !m.custom
                && m.provider == Some(provider.id.as_str())
                && visible.as_ref().is_none_or(|v| v.contains(m.id))
        }) {
            if self
                .catalog
                .model_for(&provider.id, ModelCategory::Asr, model.id)
                .is_some()
            {
                ids.push(model.id);
            } else {
                report.add(
                    Code::ModelNotInCatalog,
                    format!("audio.models.{}", provider.id),
                );
            }
        }
        ids
    }

    /// The entries of `ids`, with the parameters of each model's old block.
    /// `mode` is the Volcengine recognition mode its old address carried.
    fn asr_models(
        &self,
        provider: &ProviderEntry,
        ids: &[&str],
        mode: Option<&str>,
        report: &mut Report,
    ) -> Vec<Mapping> {
        let mut models = Vec::new();
        for (index, id) in ids.iter().copied().enumerate() {
            let block = self.audio.get(id).and_then(Value::as_mapping);
            let mut entry = Mapping::new();
            entry.insert(kv("id"), kv(id));
            let custom = self.customs.iter().find(|c| c.id == id);
            if let Some(custom) = custom {
                // The page's model field edits the request model in the block.
                let edited = block.and_then(|b| b.get(kv("model"))).and_then(filled);
                entry.insert(kv("name"), kv(&custom.name));
                entry.insert(kv("request_model"), kv(edited.unwrap_or(&custom.slug)));
            }
            let catalog_model = self
                .catalog
                .model_for(&provider.id, ModelCategory::Asr, id)
                .and_then(|m| m.request_model.as_deref());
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
                    "model" if custom.is_some() => {}
                    "model" => {
                        if value.as_str().is_some() && value.as_str() != catalog_model {
                            entry.insert(kv("request_model"), value.clone());
                        }
                    }
                    "enable_keyterms" if custom.is_some() => {
                        let path = format!("providers.{OPENROUTER}.asr.models[{index}].{key}");
                        report.add(Code::ParamsDropped, path);
                    }
                    _ => {
                        params.insert(kv(key), value.clone());
                    }
                }
            }
            if let Some(mode) = mode.filter(|_| id == DOUBAO) {
                params.insert(kv("recognition_mode"), kv(mode));
            }
            put(&mut entry, "params", params);
            models.push(entry);
        }
        models
    }

    /// Speech credentials as the old runtime resolved them for `model`:
    /// `audio.credentials.<id>` wins over the model's own block, key by key.
    fn old_asr_credentials(
        &self,
        provider: &ProviderEntry,
        model: Option<&str>,
        report: &mut Report,
    ) -> Mapping {
        let id = provider.id.as_str();
        let mut out = Mapping::new();
        if !provider.capabilities.contains(&CapabilityKind::Asr) {
            return out;
        }
        let scoped = self.audio.get("credentials").and_then(|c| c.get(id));
        let block = model.and_then(|m| self.audio.get(m));
        let keys = fields(&provider.credentials.shared).chain(fields(&provider.credentials.asr));
        for key in keys.chain(["url_base"]) {
            let sources = [
                scoped.and_then(|s| s.get(key)),
                block.and_then(|b| b.get(key)),
            ];
            if let Some(value) = credential(&sources, id, key, report) {
                out.insert(kv(key), value.clone());
            }
        }
        let stray = scoped
            .and_then(Value::as_mapping)
            .into_iter()
            .flatten()
            .any(|(k, _)| {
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
            let top = self
                .llm
                .get(key)
                .filter(|_| active == Some(id) && !custom_present);
            let sources = if custom_present || own.and_then(filled).is_some() || top.is_none() {
                [own, None]
            } else {
                [top, own]
            };
            if let Some(value) = credential(&sources, id, key, report) {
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
    fn llm_models(&self, provider: &ProviderEntry, report: &mut Report) -> Option<Vec<Mapping>> {
        let id = provider.id.as_str();
        let cached = |model_id: &str| {
            self.models
                .iter()
                .find(|m| m.category == "llm" && m.provider == Some(id) && m.id == model_id)
                .and_then(|m| m.request_model)
        };
        let entries = match self.llm_section(id).get("models") {
            Some(Value::Sequence(entries)) => entries,
            None | Some(Value::Null) => {
                // No list: the old page showed the cached registry presets.
                let presets: Vec<Mapping> = self
                    .models
                    .iter()
                    .filter(|m| m.category == "llm" && m.provider == Some(id))
                    .map(|m| {
                        let request = m.request_model.unwrap_or(m.id);
                        [(kv("id"), kv(m.id)), (kv("request_model"), kv(request))]
                            .into_iter()
                            .collect()
                    })
                    .collect();
                return (!presets.is_empty()).then_some(presets);
            }
            Some(_) => {
                report.add(Code::LlmEntryDropped, format!("llm.{id}.models"));
                return None;
            }
        };
        let mut models: Vec<Mapping> = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let Some(model_id) = entry
                .get("id")
                .and_then(filled)
                .filter(|m| !models.iter().any(|e| is(e, m)))
            else {
                // Unnamed, or a second row of the same model: the first wins.
                report.add(Code::LlmEntryDropped, format!("llm.{id}.models[{index}]"));
                continue;
            };
            let mut out = Mapping::new();
            out.insert(kv("id"), kv(model_id));
            if let Some(name) = entry.get("name").filter(|n| n.is_string()) {
                out.insert(kv("name"), name.clone());
            }
            if let Some(request) = entry
                .get("model_id")
                .and_then(filled)
                .or_else(|| cached(model_id))
            {
                out.insert(kv("request_model"), kv(request));
            }
            if let Some(mut params) = entry.get("params").and_then(Value::as_mapping).cloned() {
                params.retain(|key, _| {
                    let credential = key.as_str().is_some_and(|k| provider.is_credential(k));
                    if credential {
                        report.add(
                            Code::ParamsDropped,
                            format!("llm.{id}.models[{index}].params"),
                        );
                    }
                    !credential
                });
                out.insert(kv("params"), Value::Mapping(params));
            }
            models.push(out);
        }
        Some(models)
    }

    /// The polishing model in use: the default when it names an entry, else
    /// the provider's single model string, else the first entry.
    fn llm_selection(&self, id: &str, models: &mut Option<Vec<Mapping>>) -> Option<String> {
        let has = |models: &Option<Vec<Mapping>>, name: &str| {
            models.iter().flatten().any(|m| is(m, name))
        };
        if let Some(default) = self.llm.get("default_model").and_then(filled) {
            if has(models, default) {
                return Some(default.to_string());
            }
        }
        let single = self.llm_section(id).get("model").and_then(filled);
        if let Some(single) = single.or_else(|| self.llm.get("model").and_then(filled)) {
            if !has(models, single) {
                let entry = [(kv("id"), kv(single))].into_iter().collect();
                models.get_or_insert_with(Vec::new).push(entry);
            }
            return Some(single.to_string());
        }
        let first = models.iter().flatten().next();
        first
            .and_then(|m| m.get(kv("id")))
            .and_then(Value::as_str)
            .map(String::from)
    }

    fn audio_section(&self) -> Mapping {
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
        put(&mut audio, "asr_defaults", defaults);
        audio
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
        Some(c) if found.iter().any(|f| f.id == c.id) => {}
        Some(c) if catalog.model(&c.id).is_none() => found.push(c),
        _ => report.add(Code::RegistryEntryUnrecognised, path),
    };
    let yaml = audio.get("custom_models").and_then(Value::as_sequence);
    for (index, entry) in yaml.into_iter().flatten().enumerate() {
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
    let json = legacy
        .and_then(|r| r.get("models"))
        .and_then(Json::as_array);
    for (index, entry) in json.into_iter().flatten().enumerate() {
        if entry.get("custom").and_then(Json::as_bool) != Some(true) {
            continue;
        }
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

/// The first stored value among `sources`. Only text is a credential:
/// anything else counts as unset and is reported by its field path.
fn credential<'v>(
    sources: &[Option<&'v Value>],
    provider: &str,
    key: &str,
    report: &mut Report,
) -> Option<&'v Value> {
    for value in sources.iter().flatten() {
        if value.is_string() {
            return Some(value);
        }
        report.add(
            Code::CredentialNotText,
            format!("providers.{provider}.credentials.{key}"),
        );
    }
    None
}

/// The Volcengine address as v2.1.9 built it, split into the base format 2
/// stores and the recognition mode, when that is not the catalog default.
fn doubao_url<'c>(
    credentials: &'c Mapping,
    block: Option<&'c Value>,
    report: &mut Report,
) -> Option<(&'c str, Option<&'static str>)> {
    let get = |v: Option<&'c Value>| Some(v?.as_str()?.trim().trim_end_matches('/'));
    let split = |url: &'c str| {
        let found = [NOSTREAM, ASYNC]
            .into_iter()
            .find_map(|m| Some((url.strip_suffix(&format!("/{m}"))?, m)));
        found.map_or((url, None), |(base, m)| {
            (base, Some(m).filter(|m| *m == NOSTREAM))
        })
    };
    let url = get(credentials.get(kv("url")));
    if let Some(base) = get(credentials.get(kv("url_base"))).filter(|b| !b.is_empty()) {
        // The base came with the mode of the model's own address.
        let mode = get(block.and_then(|b| b.get("url")))
            .or(url)
            .and_then(|u| split(u).1);
        return Some((split(base).0, mode));
    }
    let (base, mode) = split(url?);
    if !base.is_empty() && base.len() == url?.len() {
        report.add(
            Code::DoubaoUrlPathChanged,
            "providers.bytedance.asr.credentials.url",
        );
    }
    Some((base, mode))
}

/// A capability block, or an empty mapping when it holds nothing.
fn block(credentials: Mapping, models: Option<Vec<Mapping>>) -> Mapping {
    let mut block = Mapping::new();
    put(&mut block, "credentials", credentials);
    if let Some(models) = models {
        block.insert(
            kv("models"),
            Value::Sequence(models.into_iter().map(Value::Mapping).collect()),
        );
    }
    block
}

/// Insert a mapping under `key` unless it is empty.
fn put(out: &mut Mapping, key: &str, value: Mapping) {
    if !value.is_empty() {
        out.insert(kv(key), Value::Mapping(value));
    }
}

/// The values of a scope's declared fields found in `from`.
fn pick(spec: &CredentialSpec, from: &Mapping) -> Mapping {
    let found = fields(spec).filter_map(|f| Some((kv(f), from.get(kv(f))?.clone())));
    found.collect()
}

fn fields(spec: &CredentialSpec) -> impl Iterator<Item = &str> {
    spec.fields.iter().map(|field| field.key.as_str())
}

fn is(entry: &Mapping, id: &str) -> bool {
    entry.get(kv("id")).and_then(Value::as_str) == Some(id)
}

fn selection(provider: &str, model: &str) -> Value {
    Value::Mapping(
        [(kv("provider"), kv(provider)), (kv("model_id"), kv(model))]
            .into_iter()
            .collect(),
    )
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

fn text(value: Option<&Json>) -> Option<&str> {
    value
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// An address for comparison: blank counts as the catalog default.
fn normalized(value: Option<&Value>) -> Option<String> {
    let url = value.and_then(filled)?;
    Some(url.trim().trim_end_matches('/').to_ascii_lowercase())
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

    #[test]
    fn an_openrouter_model_edited_in_the_old_page_keeps_its_id_and_asks_for_the_edit() {
        let yaml = "config_version: 1\naudio:\n  provider: openrouter-a\n  openrouter-a: {model: vendor/edited, language: en}\nmodel_providers:\n  added: [openrouter]\n";
        let registry = legacy_registry(json!([custom("openrouter-a", "vendor/a")]));
        let (config, _, report) = upgrade(yaml, Some(registry));
        let catalog = crate::model::with_defined_models(fixtures::registry(), &config);
        let resolved = resolve_active(&config, &catalog, CapabilityKind::Asr).unwrap();
        assert_eq!(resolved.id(), "openrouter-a");
        assert_eq!(resolved.request_model(), "vendor/edited");
        assert_eq!(resolved.user_params()["language"].as_str(), Some("en"));
        assert!(!report.has(Code::ParamsDropped));
    }

    #[test]
    fn malformed_credentials_count_as_unset_and_duplicate_rows_keep_the_first() {
        let yaml = "config_version: 1\naudio:\n  provider: ''\n  credentials:\n    qwen: {api_key: false, url: 7}\nllm:\n  provider: deepseek\n  deepseek: {api_key: [x], models: [{id: m, name: First}, {id: m, name: Second}]}\nmodel_providers:\n  added: [qwen, deepseek]\n";
        let (config, _, report) = upgrade(yaml, None);
        let qwen = config.provider("qwen").unwrap();
        assert!(
            qwen.credentials.is_empty()
                && qwen.asr.as_ref().is_none_or(|a| a.credentials.is_empty())
        );
        let deepseek = config.provider("deepseek").unwrap().llm.as_ref().unwrap();
        assert!(deepseek.credentials.is_empty());
        assert_eq!(deepseek.models().len(), 1);
        assert_eq!(deepseek.models()[0].name.as_deref(), Some("First"));
        assert!(report.has(Code::CredentialNotText) && report.has(Code::LlmEntryDropped));
    }

    #[test]
    fn an_explicitly_empty_speech_list_stays_empty() {
        let yaml = "config_version: 1\naudio: {provider: '', models: []}\nmodel_providers:\n  added: [local_asr]\n";
        let (_, out, _) = upgrade(yaml, None);
        let written = serde_norway::to_string(&out["providers"]).unwrap();
        assert!(
            written.contains("local_asr:\n  asr:\n    models: []"),
            "{written}"
        );
    }

    #[test]
    fn volcengine_keeps_separate_speech_and_polishing_keys_and_its_selection() {
        let yaml = "config_version: 1\naudio:\n  credentials:\n    bytedance: {api_key: speech-key}\nllm:\n  provider: bytedance\n  default_model: ark-model\n  bytedance: {api_key: polish-key, models: [{id: ark-model}]}\nmodel_providers:\n  added: [bytedance]\n";
        let (config, _, report) = upgrade(yaml, None);
        let llm = config.active.llm.as_ref().unwrap();
        assert_eq!(
            (llm.provider.as_str(), llm.model_id.as_str()),
            ("bytedance", "ark-model")
        );
        assert!(!report.has(Code::SharedKeyDiffered) && !report.has(Code::LlmSelectionCleared));
    }

    #[test]
    fn a_cleared_openrouter_model_id_is_not_selected() {
        let yaml = "config_version: 1\naudio:\n  provider: openrouter-a\n  openrouter-a: {model: ''}\n  credentials:\n    openrouter: {api_key: test-key}\nmodel_providers:\n  added: [openrouter]\n";
        let registry = legacy_registry(json!([custom("openrouter-a", "vendor/a")]));
        let (config, _, report) = upgrade(yaml, Some(registry));
        assert!(config.active.asr.is_none());
        assert!(report.has(Code::RequestModelBlank));
        let openrouter = config.provider("openrouter").unwrap().asr.as_ref().unwrap();
        assert_eq!(openrouter.models()[0].id, "openrouter-a");
    }

    #[test]
    fn audio_is_written_only_when_it_holds_shared_defaults() {
        let (config, out, _) = upgrade("config_version: 1\naudio: {provider: ''}\n", None);
        assert!(out.get("audio").is_none());
        assert!(config.audio.is_empty());
        let yaml = "config_version: 1\naudio: {provider: '', stream_simulate: true}\n";
        let (_, out, _) = upgrade(yaml, None);
        let written = serde_norway::to_string(&out["audio"]).unwrap();
        assert!(
            written.contains("asr_defaults:\n  stream_simulate: true"),
            "{written}"
        );
    }
}
