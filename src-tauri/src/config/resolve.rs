//! The one path from a selected model to the settings its engine reads.
//!
//! A model's settings are layered in a fixed order, each layer replacing the
//! keys it carries:
//!
//! 1. `defaults.asr` of the catalog (speech recognition only)
//! 2. the catalog entry's `default_config`
//! 3. the user's `params` for the entry
//! 4. the credentials that apply to the capability
//!
//! Credentials come only from where the registry declares them: a shared field
//! from `providers.<id>.credentials`, the others from the capability's own
//! block. A key stored elsewhere, such as a second API key for one capability,
//! is never read.
//!
//! The runtime, save validation, model lists and model tests all come through
//! here, so what is validated is exactly what runs.

use std::collections::BTreeMap;

use serde_json::{Map, Value as Json};

use crate::errors::{AppError, AppErrorCode};
use crate::model::{
    CapabilityKind, CredentialScope, ModelCategory, ModelEntry as CatalogEntry, ModelRegistry,
    ProviderEntry,
};

use super::providers::json_object;
use super::{AppConfig, ModelEntry, ModelRef, ProviderConfig};

/// A model as its engine uses it.
pub struct ResolvedModel<'a> {
    /// The catalog's provider: what it declares decides which credentials apply.
    catalog_provider: &'a ProviderEntry,
    /// The catalog entry behind the user's entry, when it has one. A model
    /// the user named by hand, such as a polishing model, has none.
    catalog_entry: Option<&'a CatalogEntry>,
    /// The user's entry, as written.
    entry: &'a ModelEntry,
    capability: CapabilityKind,
    request_model: String,
    params: Map<String, Json>,
    credentials: Map<String, Json>,
}

/// The credentials of one capability of a provider.
pub struct Credentials<'a> {
    catalog_provider: &'a ProviderEntry,
    capability: CapabilityKind,
    values: Map<String, Json>,
}

impl Credentials<'_> {
    /// A credential's value: the user's, else the catalog default.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).and_then(Json::as_str)
    }

    /// The address the capability is called at, as a request spells it:
    /// without surrounding spaces or a trailing slash. Empty when the user
    /// left it empty and the catalog has no default, as for a custom endpoint.
    pub fn url(&self) -> String {
        self.get("url")
            .unwrap_or_default()
            .trim()
            .trim_end_matches('/')
            .to_string()
    }

    /// The provider's API key, or empty when it declares none or none is set.
    pub fn api_key(&self) -> &str {
        self.get("api_key").unwrap_or_default()
    }

    /// Whether the provider authenticates with an API key at all.
    pub fn needs_api_key(&self) -> bool {
        self.catalog_provider.is_credential("api_key")
    }

    /// Where a credential of this capability is stored in `config.yaml`.
    pub fn field_path(&self, provider_id: &str, key: &str) -> String {
        let scope = self
            .catalog_provider
            .scope_of(self.capability, key)
            .unwrap_or(CredentialScope::from(self.capability));
        scope_path(provider_id, scope, key)
    }
}

/// Resolve the entry `selection` names.
pub fn resolve<'a>(
    config: &'a AppConfig,
    catalog: &'a ModelRegistry,
    capability: CapabilityKind,
    selection: &ModelRef,
) -> Result<ResolvedModel<'a>, AppError> {
    let Some(catalog_provider) = catalog.provider(&selection.provider) else {
        return Err(missing(&selection.provider, capability));
    };
    let entry = config
        .selected_entry(capability, selection)
        .ok_or_else(|| missing(&selection.model_id, capability))?;
    // A recognition model is defined by the catalog; a polishing model by its
    // entry. The catalog entry is only this provider's model of this capability:
    // an id shared by another provider or serving another purpose is not one.
    let category = match capability {
        CapabilityKind::Asr => ModelCategory::Asr,
        CapabilityKind::Llm => ModelCategory::Llm,
    };
    let catalog_entry = catalog.model_for(&selection.provider, category, &selection.model_id);
    if capability == CapabilityKind::Asr && catalog_entry.is_none() {
        return Err(missing(&selection.model_id, capability));
    }
    let mut params = Map::new();
    if capability == CapabilityKind::Asr {
        if let Some(defaults) = catalog.defaults.as_ref() {
            overlay(&mut params, Some(&defaults.asr));
        }
    }
    overlay(
        &mut params,
        catalog_entry.and_then(|entry| entry.default_config.as_ref()),
    );
    overlay(&mut params, Some(&json_object(entry.params())));
    // The catalog's choice is replaced only by a request model of the entry's own.
    let request_model = entry
        .request_model()
        .or_else(|| catalog_entry.and_then(|catalog| catalog.request_model.as_deref()))
        .unwrap_or(&entry.id)
        .to_string();
    let credentials = credential_values(
        config.provider(&selection.provider),
        catalog_provider,
        capability,
    );
    Ok(ResolvedModel {
        catalog_provider,
        catalog_entry,
        entry,
        capability,
        request_model,
        params,
        credentials,
    })
}

/// Resolve the selected model of a capability.
pub fn resolve_active<'a>(
    config: &'a AppConfig,
    catalog: &'a ModelRegistry,
    capability: CapabilityKind,
) -> Result<ResolvedModel<'a>, AppError> {
    let selection = config
        .selection(capability)
        .ok_or_else(|| unselected(capability))?;
    resolve(config, catalog, capability, selection)
}

/// The credentials a capability of `provider` uses, whether or not one of its
/// models is selected. Used for model lists and for validation.
pub fn credentials<'a>(
    config: &'a AppConfig,
    catalog: &'a ModelRegistry,
    provider: &str,
    capability: CapabilityKind,
) -> Result<Credentials<'a>, AppError> {
    let catalog_provider = catalog
        .provider(provider)
        .ok_or_else(|| missing(provider, capability))?;
    Ok(Credentials {
        catalog_provider,
        capability,
        values: credential_values(config.provider(provider), catalog_provider, capability),
    })
}

impl ResolvedModel<'_> {
    /// The engine that runs the model, as the catalog names it. A polishing
    /// model has none of its own: its provider decides how it is asked.
    pub fn engine(&self) -> Option<&str> {
        self.catalog_entry.map(|entry| entry.engine.as_str())
    }

    pub fn id(&self) -> &str {
        &self.entry.id
    }

    /// The catalog entry: capabilities, defaults and resources.
    pub fn catalog_entry(&self) -> Option<&CatalogEntry> {
        self.catalog_entry
    }

    /// The catalog provider: capabilities, credentials and defaults.
    pub fn catalog_provider(&self) -> &ProviderEntry {
        self.catalog_provider
    }

    /// The user's entry, as written.
    pub fn entry(&self) -> &ModelEntry {
        self.entry
    }

    /// The model asked for upstream.
    pub fn request_model(&self) -> &str {
        &self.request_model
    }

    /// Catalog defaults overlaid with the user's parameters.
    pub fn params(&self) -> &Map<String, Json> {
        &self.params
    }

    /// Only what the user set, for an engine that layers the shared
    /// recognition settings itself.
    pub fn user_params(&self) -> &BTreeMap<String, serde_norway::Value> {
        self.entry.params()
    }

    pub fn credential(&self, key: &str) -> Option<&str> {
        self.credentials.get(key).and_then(Json::as_str)
    }

    /// Parameters, credentials and the request model as one object: the shape
    /// adapters deserialize.
    pub fn merged(&self) -> Json {
        let mut merged = self.params.clone();
        for (key, value) in &self.credentials {
            merged.insert(key.clone(), value.clone());
        }
        merged.insert("model".into(), Json::String(self.request_model.clone()));
        Json::Object(merged)
    }

    /// An engine's error about this model, pointing at the field it names.
    /// Engines name a bare key, such as `api_key` or `vad_threshold`; the
    /// message shows where the settings page keeps it. An error that names
    /// nothing, or already a path, is returned as it is.
    pub fn locate(&self, error: AppError) -> AppError {
        let named = error
            .params
            .get("field")
            .filter(|field| !field.contains('.'))
            .cloned();
        match named {
            Some(field) => error.with_param("field", self.field_path(&field)),
            None => error,
        }
    }

    /// Where a field of this model is stored in `config.yaml`, for messages
    /// that point the user at it.
    pub fn field_path(&self, key: &str) -> String {
        let provider = &self.catalog_provider.id;
        match self.catalog_provider.scope_of(self.capability, key) {
            Some(scope) => scope_path(provider, scope, key),
            None => format!(
                "providers.{provider}.{}.models.{}.params.{key}",
                capability_name(self.capability),
                self.entry.id
            ),
        }
    }
}

fn overlay(target: &mut Map<String, Json>, source: Option<&Json>) {
    if let Some(source) = source.and_then(Json::as_object) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
}

/// The declared credentials of a capability, each from its own block.
fn credential_values(
    provider: Option<&ProviderConfig>,
    catalog_provider: &ProviderEntry,
    capability: CapabilityKind,
) -> Map<String, Json> {
    let mut values = Map::new();
    for scope in [CredentialScope::Shared, CredentialScope::from(capability)] {
        for field in &catalog_provider.spec(scope).fields {
            let stored = provider
                .and_then(|provider| provider.credentials(scope))
                .and_then(|block| block.get(&field.key));
            // A stored value stands as written, except that a blank one asks
            // for the catalog default.
            let value = match stored {
                None | Some(serde_norway::Value::Null) => {
                    Json::String(field.default.clone().unwrap_or_default())
                }
                Some(serde_norway::Value::String(text)) if text.trim().is_empty() => {
                    Json::String(field.default.clone().unwrap_or_default())
                }
                Some(other) => serde_json::to_value(other).unwrap_or(Json::Null),
            };
            values.insert(field.key.clone(), value);
        }
    }
    values
}

/// Where a credential stored in `scope` lives in `config.yaml`.
pub(crate) fn scope_path(provider: &str, scope: CredentialScope, key: &str) -> String {
    match scope {
        CredentialScope::Shared => format!("providers.{provider}.credentials.{key}"),
        CredentialScope::Asr => format!("providers.{provider}.asr.credentials.{key}"),
        CredentialScope::Llm => format!("providers.{provider}.llm.credentials.{key}"),
    }
}

pub(crate) fn capability_name(capability: CapabilityKind) -> &'static str {
    match capability {
        CapabilityKind::Asr => "asr",
        CapabilityKind::Llm => "llm",
    }
}

/// No model is selected for a capability.
pub(crate) fn unselected(capability: CapabilityKind) -> AppError {
    match capability {
        CapabilityKind::Asr => AppError::new(AppErrorCode::AsrModelNotSelected),
        CapabilityKind::Llm => {
            AppError::new(AppErrorCode::LlmConfigIncomplete).with_param("field", "active.llm")
        }
    }
}

/// A selection names a provider or a model that is not there.
pub(crate) fn missing(model: &str, capability: CapabilityKind) -> AppError {
    match capability {
        CapabilityKind::Asr => {
            AppError::new(AppErrorCode::AsrModelNotInRegistry).with_param("model", model)
        }
        CapabilityKind::Llm => {
            AppError::new(AppErrorCode::LlmConfigIncomplete).with_param("field", "active.llm")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::fixtures::{
        self, config, selecting, with_credentials, with_model, with_params, with_request_model,
    };
    use crate::errors::AppErrorCode;
    use serde_json::json;

    const QWEN: &str = "qwen";
    const MESSAGE: &str = "qwen-asr-message";
    const STREAMING: &str = "qwen-asr-streaming";
    const BYTEDANCE: &str = "bytedance";
    const DOUBAO: &str = "doubao-streaming";

    fn resolved<'a>(
        config: &'a AppConfig,
        registry: &'a ModelRegistry,
        capability: CapabilityKind,
        provider: &str,
        model: &str,
    ) -> ResolvedModel<'a> {
        resolve(
            config,
            registry,
            capability,
            &ModelRef::new(provider, model),
        )
        .unwrap_or_else(|error| panic!("{provider}/{model} does not resolve: {}", error.code))
    }

    /// A model of the provider with credentials and parameters of its own.
    fn qwen_message(params: serde_json::Value) -> (AppConfig, ModelRegistry) {
        let config = with_params(
            with_credentials(
                fixtures::selected(QWEN, CapabilityKind::Asr, MESSAGE),
                QWEN,
                CredentialScope::Shared,
                json!({"api_key": "shared-key"}),
            ),
            QWEN,
            CapabilityKind::Asr,
            MESSAGE,
            params,
        );
        (config, fixtures::registry())
    }

    #[test]
    fn settings_are_layered_from_the_catalog_up_to_the_provider_credentials() {
        let (config, registry) = qwen_message(json!({"max_sentence_silence": 400}));
        let model = resolved(&config, &registry, CapabilityKind::Asr, QWEN, MESSAGE);
        let settings = crate::asr::qwen::QwenConfig::settings(&model).unwrap();

        // The catalog entry's defaults...
        assert_eq!(settings.vad_model, "near_meeting_16k");
        assert!(settings.heartbeat);
        // ...under what the user set...
        assert_eq!(settings.max_sentence_silence, 400);
        // ...under the key the provider's two capabilities share.
        assert_eq!(settings.api_key, "shared-key");
        assert_eq!(model.request_model(), "qwen-audio-3.1-asr-flash-message");
        assert_eq!(model.engine(), Some("qwen-asr"));
        // Only what the user wrote is the entry's; the rest is not stored there.
        assert_eq!(
            json_object(model.user_params()),
            json!({"max_sentence_silence": 400})
        );
    }

    #[test]
    fn a_provider_that_shares_its_key_and_address_serves_both_capabilities() {
        let shared = json!({"url": "https://relay.example/api/v1", "api_key": "shared-key"});
        let asr_model = "openrouter-vendor-model";
        let llm_model = "vendor/llm";
        // A key stored for one capability alone is never read.
        let config = with_credentials(
            with_request_model(
                with_model(
                    with_credentials(
                        with_model(
                            config(json!({})),
                            "openrouter",
                            CapabilityKind::Llm,
                            llm_model,
                        ),
                        "openrouter",
                        CredentialScope::Shared,
                        shared,
                    ),
                    "openrouter",
                    CapabilityKind::Asr,
                    asr_model,
                ),
                "openrouter",
                CapabilityKind::Asr,
                asr_model,
                "vendor/asr",
            ),
            "openrouter",
            CredentialScope::Llm,
            json!({"api_key": "llm-only"}),
        );
        let resources = tempfile::tempdir().unwrap();
        let registry = crate::model::load_registry(&config, resources.path());
        let asr = resolved(
            &config,
            &registry,
            CapabilityKind::Asr,
            "openrouter",
            asr_model,
        );
        let llm = resolved(
            &config,
            &registry,
            CapabilityKind::Llm,
            "openrouter",
            llm_model,
        );

        for model in [&asr, &llm] {
            assert_eq!(
                model.credential("url"),
                Some("https://relay.example/api/v1")
            );
            assert_eq!(model.credential("api_key"), Some("shared-key"));
        }
        assert_eq!(asr.request_model(), "vendor/asr");
        assert_eq!(llm.request_model(), "vendor/llm");
    }

    #[test]
    fn a_provider_that_shares_only_its_key_keeps_an_address_per_capability() {
        let registry = fixtures::registry();
        let mut config = with_credentials(
            fixtures::selected(QWEN, CapabilityKind::Asr, STREAMING),
            QWEN,
            CredentialScope::Shared,
            json!({"api_key": "shared-key"}),
        );
        config = with_model(config, QWEN, CapabilityKind::Llm, "qwen3.8-flash");
        // Both addresses are left empty: each capability gets the catalog's own.
        let asr = resolved(&config, &registry, CapabilityKind::Asr, QWEN, STREAMING);
        let llm = resolved(
            &config,
            &registry,
            CapabilityKind::Llm,
            QWEN,
            "qwen3.8-flash",
        );
        assert_eq!(
            asr.credential("url"),
            Some("wss://maas.qianwenaiapi.com/api-ws/v1/inference")
        );
        assert_eq!(
            llm.credential("url"),
            Some("https://maas.qianwenaiapi.com/compatible-mode/v1")
        );
        assert_eq!(llm.credential("api_key"), asr.credential("api_key"));

        // The address of one capability is not the other's.
        config = with_credentials(
            config,
            QWEN,
            CredentialScope::Llm,
            json!({"url": "https://llm.example/v1"}),
        );
        let asr = resolved(&config, &registry, CapabilityKind::Asr, QWEN, STREAMING);
        let llm = resolved(
            &config,
            &registry,
            CapabilityKind::Llm,
            QWEN,
            "qwen3.8-flash",
        );
        assert_eq!(llm.credential("url"), Some("https://llm.example/v1"));
        assert_eq!(
            asr.credential("url"),
            Some("wss://maas.qianwenaiapi.com/api-ws/v1/inference")
        );
    }

    #[test]
    fn a_provider_with_independent_credentials_reads_each_capability_from_its_own_block() {
        let registry = fixtures::registry();
        let config = with_credentials(
            with_credentials(
                with_credentials(
                    with_model(
                        fixtures::selected(BYTEDANCE, CapabilityKind::Asr, DOUBAO),
                        BYTEDANCE,
                        CapabilityKind::Llm,
                        "doubao-seed-1-6-flash",
                    ),
                    BYTEDANCE,
                    CredentialScope::Asr,
                    json!({"api_key": "asr-key", "app_id": "app", "access_token": "token"}),
                ),
                BYTEDANCE,
                CredentialScope::Llm,
                json!({"api_key": "llm-key", "url": "https://ark.example/api/v3"}),
            ),
            BYTEDANCE,
            CredentialScope::Shared,
            json!({"api_key": "not-declared"}),
        );
        let asr = resolved(&config, &registry, CapabilityKind::Asr, BYTEDANCE, DOUBAO);
        let llm = resolved(
            &config,
            &registry,
            CapabilityKind::Llm,
            BYTEDANCE,
            "doubao-seed-1-6-flash",
        );

        // Keys, addresses and the console credentials belong to one capability each.
        assert_eq!(asr.credential("api_key"), Some("asr-key"));
        assert_eq!(asr.credential("app_id"), Some("app"));
        assert_eq!(asr.credential("access_token"), Some("token"));
        assert_eq!(
            asr.credential("url"),
            Some("wss://openspeech.bytedance.com/api/v3/sauc")
        );
        assert_eq!(llm.credential("api_key"), Some("llm-key"));
        assert_eq!(llm.credential("url"), Some("https://ark.example/api/v3"));
        assert_eq!(llm.credential("app_id"), None);
        assert_eq!(llm.credential("auth_mode"), None);
        // The provider shares nothing, so a key stored in its shared block is
        // no credential of either capability.
        assert_ne!(asr.credential("api_key"), Some("not-declared"));
        assert_ne!(llm.credential("api_key"), Some("not-declared"));
    }

    #[test]
    fn a_cleared_credential_stays_cleared_while_a_cleared_address_is_the_catalog_default() {
        let registry = fixtures::registry();
        let config = with_credentials(
            with_credentials(
                fixtures::selected(QWEN, CapabilityKind::Asr, MESSAGE),
                QWEN,
                CredentialScope::Shared,
                json!({"api_key": ""}),
            ),
            QWEN,
            CredentialScope::Asr,
            json!({"url": "  "}),
        );
        let qwen = resolved(&config, &registry, CapabilityKind::Asr, QWEN, MESSAGE);
        // An empty key is the user's "not set": no other key stands in for it.
        assert_eq!(qwen.credential("api_key"), Some(""));
        // An empty address asks for the one the catalog declares.
        assert_eq!(
            qwen.credential("url"),
            Some("wss://maas.qianwenaiapi.com/api-ws/v1/inference")
        );

        // A provider without a catalog address, such as a custom endpoint, has none.
        let custom =
            super::credentials(&config, &registry, "custom_openai", CapabilityKind::Llm).unwrap();
        assert_eq!(custom.url(), "");
        assert_eq!(custom.api_key(), "");
    }

    #[test]
    fn a_request_model_comes_from_the_entry_then_the_catalog() {
        let registry = fixtures::registry();
        for (id, upstream) in [
            ("elevenlabs-realtime", "scribe_v2_realtime"),
            ("elevenlabs-scribe-v3-live", "scribe_v3_live"),
        ] {
            let config = fixtures::selected("elevenlabs", CapabilityKind::Asr, id);
            let model = resolved(&config, &registry, CapabilityKind::Asr, "elevenlabs", id);
            assert_eq!(model.request_model(), upstream);
            assert_eq!(model.merged()["model"], upstream);
        }
        // The entry's own model replaces the catalog's choice.
        let config = with_request_model(
            fixtures::selected(
                "elevenlabs",
                CapabilityKind::Asr,
                "elevenlabs-scribe-v3-live",
            ),
            "elevenlabs",
            CapabilityKind::Asr,
            "elevenlabs-scribe-v3-live",
            "scribe_v2_realtime",
        );
        let model = resolved(
            &config,
            &registry,
            CapabilityKind::Asr,
            "elevenlabs",
            "elevenlabs-scribe-v3-live",
        );
        assert_eq!(model.request_model(), "scribe_v2_realtime");
        // A polishing model has no catalog entry: its id is what is asked for.
        let config = fixtures::selected("deepseek", CapabilityKind::Llm, "deepseek-chat");
        let model = resolved(
            &config,
            &registry,
            CapabilityKind::Llm,
            "deepseek",
            "deepseek-chat",
        );
        assert_eq!(model.request_model(), "deepseek-chat");
        assert!(model.catalog_entry().is_none());
        assert!(model.engine().is_none());
    }

    #[test]
    fn nothing_selected_or_a_removed_model_is_reported_without_a_fallback() {
        let registry = fixtures::registry();
        let error = resolve_active(&AppConfig::default(), &registry, CapabilityKind::Asr)
            .err()
            .unwrap();
        assert_eq!(error.code, AppErrorCode::AsrModelNotSelected);
        let error = resolve_active(&AppConfig::default(), &registry, CapabilityKind::Llm)
            .err()
            .unwrap();
        assert_eq!(error.code, AppErrorCode::LlmConfigIncomplete);
        assert_eq!(
            error.params.get("field").map(String::as_str),
            Some("active.llm")
        );

        // A selection that outlived its model names the model, not another one.
        let mut config = fixtures::selected(QWEN, CapabilityKind::Asr, MESSAGE);
        config.providers.get_mut(QWEN).unwrap().asr = None;
        let asr = resolve_active(&config, &registry, CapabilityKind::Asr)
            .err()
            .unwrap();
        assert_eq!(asr.code, AppErrorCode::AsrModelNotInRegistry);
        assert_eq!(asr.params.get("model").map(String::as_str), Some(MESSAGE));
        config = selecting(config, QWEN, CapabilityKind::Llm, "gone");
        let llm = resolve_active(&config, &registry, CapabilityKind::Llm)
            .err()
            .unwrap();
        assert_eq!(llm.code, AppErrorCode::LlmConfigIncomplete);

        // A model this build does not know is not defined by the catalog.
        let config = fixtures::selected(QWEN, CapabilityKind::Asr, "qwen-asr-unknown");
        let error = resolve_active(&config, &registry, CapabilityKind::Asr)
            .err()
            .unwrap();
        assert_eq!(error.code, AppErrorCode::AsrModelNotInRegistry);
        // A provider this build does not know cannot serve a selection either.
        let config = fixtures::selected("not-a-provider", CapabilityKind::Asr, MESSAGE);
        let error = resolve_active(&config, &registry, CapabilityKind::Asr)
            .err()
            .unwrap();
        assert_eq!(error.code, AppErrorCode::AsrModelNotInRegistry);
    }

    #[test]
    fn an_error_is_pointed_at_the_field_of_the_model() {
        let registry = fixtures::registry();
        let missing =
            |field: &str| AppError::new(AppErrorCode::AsrConfigMissing).with_param("field", field);
        let (config, _) = qwen_message(json!({}));
        let qwen = resolved(&config, &registry, CapabilityKind::Asr, QWEN, MESSAGE);
        let error = qwen.locate(missing("api_key"));
        assert_eq!(error.params["field"], "providers.qwen.credentials.api_key");
        assert_eq!(
            qwen.locate(missing("vad_model")).params["field"],
            "providers.qwen.asr.models.qwen-asr-message.params.vad_model"
        );
        // An error that already names a path, or no field, is returned as it is.
        assert_eq!(qwen.locate(missing("a.b")).params["field"], "a.b");
        let plain = AppError::new(AppErrorCode::AsrTimeout);
        assert_eq!(qwen.locate(plain.clone()).params, plain.params);

        // The path follows where the provider keeps each field.
        let config = fixtures::selected(BYTEDANCE, CapabilityKind::Asr, DOUBAO);
        let doubao = resolved(&config, &registry, CapabilityKind::Asr, BYTEDANCE, DOUBAO);
        assert_eq!(
            doubao.locate(missing("access_token")).params["field"],
            "providers.bytedance.asr.credentials.access_token"
        );
        let config = fixtures::selected("elevenlabs", CapabilityKind::Asr, "elevenlabs-realtime");
        let elevenlabs = resolved(
            &config,
            &registry,
            CapabilityKind::Asr,
            "elevenlabs",
            "elevenlabs-realtime",
        );
        assert_eq!(
            elevenlabs.locate(missing("api_key")).params["field"],
            "providers.elevenlabs.asr.credentials.api_key"
        );
    }

    #[test]
    fn a_model_the_user_defined_resolves_through_the_entry_it_describes() {
        let registry = fixtures::registry();
        let config = with_request_model(
            with_credentials(
                fixtures::selected("openrouter", CapabilityKind::Asr, "openrouter-vendor-model"),
                "openrouter",
                CredentialScope::Shared,
                json!({"api_key": "shared-key"}),
            ),
            "openrouter",
            CapabilityKind::Asr,
            "openrouter-vendor-model",
            "vendor/model",
        );
        // The bundled catalog alone does not know the model.
        assert!(resolve_active(&config, &registry, CapabilityKind::Asr).is_err());
        let resources = tempfile::tempdir().unwrap();
        let registry = crate::model::load_registry(&config, resources.path());
        let model = resolve_active(&config, &registry, CapabilityKind::Asr).unwrap();
        assert_eq!(model.engine(), Some("openrouter"));
        assert_eq!(model.request_model(), "vendor/model");
        assert_eq!(
            model.credential("url"),
            Some("https://openrouter.ai/api/v1")
        );
        assert!(!model.catalog_entry().unwrap().capabilities.streaming);
        // The bundled catalog is only ever read.
        assert!(!resources.path().join("registry.json").exists());
    }
}
