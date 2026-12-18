//! What an upgrade could not carry over exactly. Entries name a code and a
//! config path built from catalog ids and positions, never a stored value:
//! the originals stay in the local backup.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Code {
    /// A provider the old settings page no longer listed still had data.
    ProviderNotAdded,
    /// A provider id the catalog does not know.
    UnknownProvider,
    /// Parameters of a model hidden in the old settings page.
    HiddenModelParams,
    /// Settings that have no place in format 2.
    ParamsDropped,
    /// A listed model the catalog no longer has.
    ModelNotInCatalog,
    /// A user-defined registry entry that is not an OpenRouter model.
    RegistryEntryUnrecognised,
    /// The old registry copy could not be read as a registry.
    RegistryInvalid,
    /// An old registry copy without a config.
    RegistryWithoutConfig,
    /// A selection that names no converted model.
    SelectionDropped,
    /// The speech and polishing keys of a shared-key provider differed.
    SharedKeyDiffered,
    /// The speech and polishing addresses of a shared-address provider differed.
    SharedUrlDiffered,
    /// The polishing selection was cleared because its key changed.
    LlmSelectionCleared,
    /// `model_providers.credentials`, which no old version read.
    SharedCredentialsIgnored,
    /// A model id the user cleared, so the model is not selected.
    RequestModelBlank,
    /// A stored credential that is not text, treated as unset.
    CredentialNotText,
    /// A Volcengine address without a recognition mode.
    DoubaoUrlPathChanged,
    /// An Ollama key, which format 2 does not store.
    OllamaKeyDropped,
    /// An LLM model entry that cannot be read.
    LlmEntryDropped,
    /// A polishing address that is not a base URL, kept as written.
    LlmUrlKept,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Item {
    pub code: Code,
    pub path: String,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct Report {
    pub items: Vec<Item>,
}

impl Report {
    pub fn add(&mut self, code: Code, path: impl Into<String>) {
        self.items.push(Item {
            code,
            path: path.into(),
        });
    }

    #[cfg(test)]
    pub fn has(&self, code: Code) -> bool {
        self.items.iter().any(|item| item.code == code)
    }
}
