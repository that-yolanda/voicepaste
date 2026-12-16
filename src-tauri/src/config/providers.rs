//! What the user configured for each provider (`providers.<id>`): the credentials
//! its capabilities share, the ones a capability keeps to itself, the models
//! added to each capability, and the selections under `active`.
//!
//! A provider or a model exists here exactly when the user added it. Nothing is
//! hidden, preset or remembered outside these entries, so removing one removes
//! everything about it and adding it again starts from the catalog defaults.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_norway::Value;

use crate::llm::LlmModelParams;
use crate::model::{CapabilityKind, CredentialScope};

use super::AppConfig;

/// The models of one capability and the credentials only that capability uses.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CapabilityConfig {
    /// `providers.<id>.<capability>.credentials`: the fields the registry
    /// assigns to this capability alone.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub credentials: BTreeMap<String, Value>,
    /// The models the user added, in their order. Absent and empty both mean
    /// none; a value is kept exactly as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<ModelEntry>>,
}

impl CapabilityConfig {
    pub fn models(&self) -> &[ModelEntry] {
        self.models.as_deref().unwrap_or(&[])
    }

    pub fn model(&self, id: &str) -> Option<&ModelEntry> {
        self.models().iter().find(|entry| entry.id == id)
    }
}

/// Everything stored for one provider.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// `providers.<id>.credentials`: the fields every capability of the
    /// provider uses, such as a key or an address they share.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub credentials: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr: Option<CapabilityConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm: Option<CapabilityConfig>,
}

impl ProviderConfig {
    pub fn capability(&self, capability: CapabilityKind) -> Option<&CapabilityConfig> {
        match capability {
            CapabilityKind::Asr => self.asr.as_ref(),
            CapabilityKind::Llm => self.llm.as_ref(),
        }
    }

    /// The block a scope's credentials are stored in.
    pub fn credentials(&self, scope: CredentialScope) -> Option<&BTreeMap<String, Value>> {
        match scope {
            CredentialScope::Shared => Some(&self.credentials),
            CredentialScope::Asr => self.asr.as_ref().map(|asr| &asr.credentials),
            CredentialScope::Llm => self.llm.as_ref().map(|llm| &llm.credentials),
        }
    }
}

/// One model the user added to a provider. Only what the user chose is
/// recorded; everything else comes from the catalog entry of `id`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The model asked for upstream, when it is not the catalog's own choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_model: Option<String>,
    /// Settings that differ from the catalog defaults. A field the user set is
    /// kept as written, an empty string or list included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<BTreeMap<String, Value>>,
}

impl ModelEntry {
    pub fn params(&self) -> &BTreeMap<String, Value> {
        self.params.as_ref().unwrap_or(&EMPTY)
    }

    /// The upstream model the user pointed the entry at. Blank counts as unset.
    pub fn request_model(&self) -> Option<&str> {
        self.request_model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
    }

    /// The polishing parameters of an LLM entry. Values that cannot be read
    /// count as unset, so one bad value does not take the config down.
    pub fn llm_params(&self) -> LlmModelParams {
        serde_json::from_value(json_object(self.params())).unwrap_or_default()
    }
}

static EMPTY: BTreeMap<String, Value> = BTreeMap::new();

/// A selected model, as written under `active.asr` or `active.llm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRef {
    pub provider: String,
    pub model_id: String,
}

impl ModelRef {
    pub fn new(provider: &str, model_id: &str) -> Self {
        Self {
            provider: provider.to_string(),
            model_id: model_id.to_string(),
        }
    }
}

/// The models in use: speech recognition and polishing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveConfig {
    /// `None` until the user picks a model, and again once it is removed.
    /// Nothing is selected in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr: Option<ModelRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm: Option<ModelRef>,
}

impl ActiveConfig {
    pub fn get(&self, capability: CapabilityKind) -> Option<&ModelRef> {
        match capability {
            CapabilityKind::Asr => self.asr.as_ref(),
            CapabilityKind::Llm => self.llm.as_ref(),
        }
    }

    pub fn set(&mut self, capability: CapabilityKind, selection: Option<ModelRef>) {
        match capability {
            CapabilityKind::Asr => self.asr = selection,
            CapabilityKind::Llm => self.llm = selection,
        }
    }
}

impl AppConfig {
    pub fn provider(&self, id: &str) -> Option<&ProviderConfig> {
        self.providers.get(id)
    }

    /// The selected model of a capability, when one is selected.
    pub fn selection(&self, capability: CapabilityKind) -> Option<&ModelRef> {
        self.active.get(capability)
    }

    /// The entry `selection` names, when the user still has it.
    pub fn selected_entry(
        &self,
        capability: CapabilityKind,
        selection: &ModelRef,
    ) -> Option<&ModelEntry> {
        self.provider(&selection.provider)?
            .capability(capability)?
            .model(&selection.model_id)
    }

    /// Whether `selection` names a model that is still added.
    pub fn is_added(&self, capability: CapabilityKind, selection: &ModelRef) -> bool {
        self.selected_entry(capability, selection).is_some()
    }

    /// The ASR entries that describe a model of the user's own, as
    /// `(provider id, entry)`, in config order.
    pub(crate) fn user_defined_models(&self) -> impl Iterator<Item = (&str, &ModelEntry)> {
        self.providers.iter().flat_map(|(id, provider)| {
            let models = provider.asr.as_ref().map(|asr| asr.models()).unwrap_or(&[]);
            models.iter().map(move |entry| (id.as_str(), entry))
        })
    }
}

/// A config value as a JSON object. Values that are not objects read as empty.
pub(crate) fn json_object(value: &BTreeMap<String, Value>) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or_else(|_| serde_json::Value::Object(Default::default()))
}
