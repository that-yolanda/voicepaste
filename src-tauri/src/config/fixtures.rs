//! Format 2 configurations for tests. Everything built here is synthetic:
//! invented credentials, the bundled catalog and no user data.
//!
//! The functions take and return a configuration so a test reads as the steps
//! that produced it:
//!
//! ```
//! let config = selecting(
//!     with_credentials(
//!         with_model(config(json!({})), "qwen", CapabilityKind::Asr, "qwen-asr-message"),
//!         "qwen",
//!         CredentialScope::Shared,
//!         json!({"api_key": "test-key"}),
//!     ),
//!     "qwen",
//!     CapabilityKind::Asr,
//!     "qwen-asr-message",
//! );
//! ```

use serde_json::Value as Json;

use crate::model::{CapabilityKind, CredentialScope, ModelRegistry};

use super::{AppConfig, ModelEntry, ModelRef};

/// The bundled catalog, as the application loads it.
pub(crate) fn registry() -> ModelRegistry {
    serde_json::from_str(include_str!("../../../registry.json")).expect("bundled registry parses")
}

/// A configuration of the current format from a JSON value, or from `{}`.
pub(crate) fn config(value: Json) -> AppConfig {
    let mut config: AppConfig = serde_json::from_value(value).expect("test configuration parses");
    if config.config_version == 0 {
        config.config_version = super::CONFIG_VERSION;
    }
    config
}

/// The YAML of a configuration, as it is written to disk.
pub(crate) fn to_yaml(config: &AppConfig) -> String {
    let mut config = config.clone();
    if config.config_version == 0 {
        config.config_version = super::CONFIG_VERSION;
    }
    serde_norway::to_string(&config).expect("configuration serializes")
}

/// Add a provider that is not there yet.
pub(crate) fn with_provider(mut config: AppConfig, provider: &str) -> AppConfig {
    config.providers.entry(provider.to_string()).or_default();
    config
}

/// Store credentials in the block a scope is kept in.
pub(crate) fn with_credentials(
    mut config: AppConfig,
    provider: &str,
    scope: CredentialScope,
    values: Json,
) -> AppConfig {
    let values: Fields = serde_json::from_value(values).expect("credentials parse");
    let provider = config.providers.entry(provider.to_string()).or_default();
    let block = match scope {
        CredentialScope::Shared => &mut provider.credentials,
        CredentialScope::Asr => {
            &mut provider
                .asr
                .get_or_insert_with(Default::default)
                .credentials
        }
        CredentialScope::Llm => {
            &mut provider
                .llm
                .get_or_insert_with(Default::default)
                .credentials
        }
    };
    block.extend(values);
    config
}

type Fields = std::collections::BTreeMap<String, serde_norway::Value>;

fn entry_of<'a>(
    config: &'a mut AppConfig,
    provider: &str,
    capability: CapabilityKind,
    id: &str,
) -> &'a mut ModelEntry {
    let stored = config.providers.entry(provider.to_string()).or_default();
    let models = match capability {
        CapabilityKind::Asr => &mut stored.asr.get_or_insert_with(Default::default).models,
        CapabilityKind::Llm => &mut stored.llm.get_or_insert_with(Default::default).models,
    };
    models
        .get_or_insert_with(Vec::new)
        .iter_mut()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("model {id} is not added to {provider}"))
}

/// Add a model to the end of a capability's list, unless it is already there.
pub(crate) fn with_model(
    mut config: AppConfig,
    provider: &str,
    capability: CapabilityKind,
    id: &str,
) -> AppConfig {
    let provider_config = config.providers.entry(provider.to_string()).or_default();
    let models = match capability {
        CapabilityKind::Asr => {
            &mut provider_config
                .asr
                .get_or_insert_with(Default::default)
                .models
        }
        CapabilityKind::Llm => {
            &mut provider_config
                .llm
                .get_or_insert_with(Default::default)
                .models
        }
    };
    let models = models.get_or_insert_with(Vec::new);
    if !models.iter().any(|entry| entry.id == id) {
        models.push(ModelEntry {
            id: id.to_string(),
            ..Default::default()
        });
    }
    config
}

/// Set the parameters of an added model.
pub(crate) fn with_params(
    mut config: AppConfig,
    provider: &str,
    capability: CapabilityKind,
    id: &str,
    params: Json,
) -> AppConfig {
    if params.is_null() {
        return config;
    }
    let params: Fields = serde_json::from_value(params).expect("parameters parse");
    let entry = entry_of(&mut config, provider, capability, id);
    entry
        .params
        .get_or_insert_with(Default::default)
        .extend(params);
    config
}

/// Point the model name of an entry at another upstream model.
pub(crate) fn with_request_model(
    mut config: AppConfig,
    provider: &str,
    capability: CapabilityKind,
    id: &str,
    request_model: &str,
) -> AppConfig {
    entry_of(&mut config, provider, capability, id).request_model = Some(request_model.to_string());
    config
}

/// Select an added model. Nothing is added here: selecting a model that is
/// not added leaves a selection that does not resolve.
pub(crate) fn selecting(
    mut config: AppConfig,
    provider: &str,
    capability: CapabilityKind,
    id: &str,
) -> AppConfig {
    config
        .active
        .set(capability, Some(ModelRef::new(provider, id)));
    config
}

/// A configuration with a provider, its model and that model selected.
pub(crate) fn selected(provider: &str, capability: CapabilityKind, id: &str) -> AppConfig {
    selecting(
        with_model(
            config(Json::Object(Default::default())),
            provider,
            capability,
            id,
        ),
        provider,
        capability,
        id,
    )
}
