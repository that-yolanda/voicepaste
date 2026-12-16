# Configuration System

## ConfigManager Design

[ConfigManager](../src-tauri/src/config/manager.rs) manages the runtime `config.yaml`
in the app data directory. New installs start from [config.yaml.example](../config.yaml.example).
`load_config` reads the in-memory cache. `get_editable_config` reads the file
directly so settings can preserve fields outside the typed runtime configuration.

The app keeps prompt templates in `prompts.json` and hotwords in `hotwords.json`.
Built-in models come from the [bundled registry](#modelregistry-registryjson).

## Default Value Resolution

### Merge Order

For cloud ASR, `AppConfig::resolve_model_config` overlays fields in the
following order. Each later value replaces the earlier value for the same key.

| Order | Source | Purpose |
| --- | --- | --- |
| 1 | `registry.json` → `defaults.asr` | Shared defaults |
| 2 | Selected model's `default_config` | Model-specific defaults |
| 3 | `config.yaml` → `audio.<model_id>` | User overrides and any legacy credentials |
| 4 | `config.yaml` → `audio.credentials.<provider>` | Shared ASR credentials for the model's provider |

`audio.provider` selects a **model ID**. The model entry's `provider` selects
the credential block. For example, both ElevenLabs models read
`audio.credentials.elevenlabs.api_key`. This value takes precedence over a stale
key stored under either model. Doubao also combines a configured provider
`url_base` with the selected mode when resolving its endpoint.

### Local models and voice activity detection

The [sherpa-onnx setup](../src-tauri/src/asr/mod.rs) passes shared settings,
model overrides, punctuation settings and voice activity detection (VAD) parameters
to the engine separately.

- `asr_defaults` combines `defaults.asr` with `audio.asr_defaults`.
- `vad_params` starts with `defaults.vad` and the `silero-vad` model defaults.
  It takes the threshold and speech and silence durations from the resolved
  shared VAD settings, including overrides in `audio.asr_defaults.vad`.
  Shared thread and execution provider settings fill missing values.

### Adding a New Parameter

To add a new config parameter (e.g., `enable_new_feature`):

1. **`registry.json`**: Add the default value to `defaults.asr` (if shared across models) or to the specific model's `default_config` (if model-specific).
2. **`web/src/settings/lib/model.ts`**: Add an entry to `FIELD_META` with the field label, control type, and options.
3. **`web/src/settings/types/models.ts`**: Update TypeScript types if needed.
4. **Rust consumer** (if the parameter is used by the backend): Read the value from the merged config JSON:
   - For doubao: add the field to `RequestConfig` / `DoubaoStreamingConfig`.
   - For sherpa-onnx: add a `json_*()` call in the model-specific builder (e.g., `online.rs`, `sense_voice.rs`).
5. **`docs/configuration.md`**: Update this document.

No need to update `config.yaml.example` — it only shows the file structure, not individual parameter defaults.

## config.yaml Structure

The template records the schema version in `config_version` and added providers
in `model_providers.added`. New installs start with empty ASR and LLM selections.
See [configuration upgrades](testing-and-release.md#configuration-upgrades) for existing installs.

### app — Application Settings

Platform-specific hotkey defaults are resolved by the backend rather than set in `config.yaml.example`. Existing user bindings are preserved.

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `hotkey` | string/array | macOS: `"MetaLeft"`; Windows: `"ControlLeft"` | Global toggle wake key, independent of the raw-input mode |
| `hotkey_mode` | string | `"toggle"` | Raw-input mode: `"toggle"` or `"hold"` |
| `voice_hotkey` | string | Same as the global wake key | Raw-input stop key in toggle mode, or independent 500ms hold shortcut; empty disables this binding |
| `remove_trailing_period` | bool | `true` | Strip trailing period from ASR output |
| `language` | string | `"auto"` | Follow the system language or select `zh-CN` or `en` |
| `keep_recordings` | bool | `false` | Retain successful recordings as well as failed recordings available for retry |
| `keep_clipboard` | bool | `true` | Keep text in clipboard after paste |
| `theme` | string | `"system"` | `"dark"` / `"light"` / `"system"` |
| `overlay_style` | string | `"liquid"` | macOS: `liquid` = Regular (标准), `liquid-standard` = Clear (通透), `vibrancy` = Classic (经典) |
| `sound.enabled` | bool | `true` | Enable start/end sounds |
| `sound.start_sound` | string | `""` | Path to custom start sound |
| `sound.end_sound` | string | `""` | Path to custom end sound |
| `beta_updates` | bool | `false` | Enable beta update channel |

On macOS, Regular is the default adaptive Liquid Glass style; Clear preserves more of the background, while Classic uses the traditional HUD frosted material. Unsupported macOS versions fall back to the traditional material. Existing configuration values are unchanged. The app appearance theme provides the base light/dark environment; Regular also adapts to the backdrop. Clear does not provide the same adaptive contrast protection.

Shortcut hints use their own background with the same material and Liquid Glass variant as the transcript pill. During recording and processing, the transcript uses one secondary text level regardless of which segments the recognizer has confirmed; completed text uses the primary level. Text uses the regular system font. Overflow fades only near the top edge.

### audio — ASR Configuration

See [Default Value Resolution](#default-value-resolution) for how these fields interact.

| Field | Type | Default Source | Description |
| --- | --- | --- | --- |
| `provider` | string | `""` | Selected ASR model ID |
| `models` | list | `[]` | ASR models added in settings |
| `credentials` | object | — | ASR credentials keyed by provider ID |
| `asr_defaults` | object | `defaults.asr` | Shared settings including local recognition and VAD |
| `<model_id>` | object | Model's `default_config` | Per-model settings such as language and recognition mode |
| `custom_models` | list | — | ASR models the user added from the online catalog, each `{id, name, model}`. Written by the app when a model is added or removed; see [User-Added ASR Models](#user-added-asr-models) |

Per-model configs are keyed by model ID (matching `registry.json`). Each model can override any field from its `default_config`.

### llm — LLM Configuration

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `provider` | string | `""` | Selected LLM provider |
| `default_model` | string | — | Active model within that provider; unset means the first of its `models` list |
| `url` | string | `""` | Top-level fallback URL, used when the provider section leaves `url` blank |
| `api_key` | string | `""` | Top-level fallback API key, used the same way |
| `<provider>` | object | — | One section per provider, holding `url`, `api_key` and `models` (bytedance, qwen, deepseek, openai, anthropic, gemini, openrouter, siliconflow, ollama, custom_openai) |
| `<provider>.models` | list | — | The provider's models, each `{id, name?, model_id?, params?}`. The list is the whole truth, removals included. `params.reasoning_effort` and `params.auto_reasoning_effort` are described under [Reasoning Strategy](llm-integration.md#reasoning-strategy) |

Configuration layering: provider-specific fields override top-level fields. See [llm-integration.md](llm-integration.md) for details.

## ModelRegistry (`registry.json`)

Maintain built-in definitions in [registry.json](../registry.json) and validate
them against the [registry schema](../schemas/registry.schema.json). The registry
version is descriptive. Bundled definitions ship with the app.

- `model::bundled_registry` reads the bundled resource, with the embedded copy
  and a minimal registry as fallbacks. Downloads, VAD and punctuation use this data.
- `model::load_registry` adds the user's [catalog models](#user-added-asr-models)
  in memory. Only the [legacy migration](#one-time-migration-from-the-old-user-copy)
  reads an old registry from the app data directory.

### ModelEntry Structure

```
ModelEntry (one item of `models`)
├── id: "model-unique-id"
├── provider: "bytedance" | "qwen" | "local_asr" | …
├── type: "online" | "offline"
├── category: "asr" | "vad" | "punctuation"
├── engine: "volcengine" | "elevenlabs" | "qwen-asr" | "openrouter" | "sherpa-onnx"
├── name / name_en, description / description_en
├── languages: ["zh", "en"]
├── capabilities:
│   ├── streaming: bool
│   ├── hotwords: bool
│   ├── punctuation: bool
│   └── itn: bool
├── [online only] requires_config: ["url", "app_id", ...]
├── [offline only] architecture: "transducer" | "sense_voice" | ...
├── [offline only] download_url: "https://..."
├── [offline only] file_size: 100 (MB)
├── [offline only] mem_size: 200 (MB)
├── [offline only] model_files: { "model": "model.onnx", ... }
└── default_config: { "num_threads": 4, ... }      // model defaults, Layer 2 above
```

`custom: true` marks a model the user added; no bundled entry has it, and `load_registry` sets it when it builds those entries.

### Model Resolution

See [engine dispatch](asr-engine.md#engine-dispatch-flow) for model lookup and session creation.

### User-Added ASR Models

ASR models a user picks from the online catalog (OpenRouter) are user data, not registry data. Each one is stored in `config.yaml`:

```yaml
audio:
  custom_models:
    - id: openrouter-openai-whisper-large-v3 # registry id; also the key of its overrides
      name: Whisper Large v3 # display name; the slug when none was given
      model: openai/whisper-large-v3 # slug sent upstream
  openrouter-openai-whisper-large-v3: # overrides, as for any other model
    language: en
```

- `ConfigManager::save_new_asr_model` writes the definition, the initial overrides and, when asked, the selection in one write. It refuses an id already owned by a built-in or another user-added model.
- `ConfigManager::remove_custom_asr_model` removes the definition and, in the same write, the selection when the model was the active one. The overrides under `audio.<id>` stay. They apply again when the model is added back without new settings. Adding it back with a language or a temperature replaces them, as it would for a new model. Removing a provider does not touch the definitions either.
- `load_registry` turns each definition back into a registry entry with `ModelEntry::from_custom`, so the settings UI, model resolution and model tests see user-added models like built-in ones. Everything but `id`, `name` and `model` comes from the catalog template `asr::openrouter::custom_entry`.
- The `id` is kept verbatim wherever it is handled: the recording flow dispatches OpenRouter models on the `openrouter-` prefix of the id, and overrides and the selection are keyed by it.

### One-Time Migration from the Old User Copy

Versions before this one copied the registry into the app data directory and appended user-added models to that copy. `migration::migrate_custom_asr_models` (in `migration.rs`, run by `migration::run` after the config schema upgrade) moves those models out of it:

- It is triggered by the presence of `{app_data_dir}/registry.json`, not by `config_version`. Installs that never had the file are untouched.
- Every `custom: true` OpenRouter entry moves into `audio.custom_models` with its id, its name (the slug when none was given) and its slug. `audio.<id>` and `audio.provider` were already in `config.yaml` and stay as they are, so overrides and the selection survive. Entries marked custom that are not catalog models were hand-written: they are not rebuilt, and a warning lists them.
- `config.yaml` is replaced only when there was something to move. The old file is then renamed to `registry.legacy.json`, which is kept for inspection and never read again. A copy that cannot be parsed is renamed to `registry.invalid.json`.
- A file already under that name is kept, and the new copy becomes `registry.legacy.1.json`, then `registry.legacy.2.json`, and so on. A downgrade writes a fresh `registry.json`, so the upgrade can run a second time; the first copy may be the only one holding hand-written entries that were never moved. The same goes for `registry.invalid.json`.
- A failed read, write or validation keeps the old file and logs a warning; the next launch retries. The migration never stops startup.

An earlier version reads neither `audio.custom_models` nor the retired copy, so after a rollback the models added from the catalog are missing until the app is upgraded again. Their definitions stay in `config.yaml`.

### Where to Change What

| Change | Where |
|--------|-------|
| Built-in model or provider data (defaults, presets, credential fields, download URLs) | Repository-root `registry.json`; nothing else, every install picks it up |
| Template of a user-added catalog model | `asr::openrouter::custom_entry` in `asr/openrouter.rs` |
| How built-in and user-added models are combined | `model::load_registry` in `model.rs` |
| Storing, adding and removing user-added models | `config/resolve.rs`: `custom_asr_models_of`, `write_custom_asr_models`; `config/manager.rs`: `save_new_asr_model`, `remove_custom_asr_model` |
| The one-time migration | `migration::migrate_custom_asr_models` in `migration.rs` |

### Model Download

Offline models are downloaded to `{app_data_dir}/models/<model-id>/`. The download flow:
1. Frontend calls `downloadModel(id)` → backend streams from `download_url`
2. Progress events emitted on `model:download:progress` channel
3. Downloaded archive (tar.bz2) is extracted to the model directory
4. `getDownloadedModels()` checks which registry entries have corresponding directories

## Hotwords (`hotwords.json`)

Grouped keyword library for improving ASR accuracy on domain-specific terms:

```json
{
  "groups": [
    {
      "id": "group-id",
      "name": "Group Name",
      "words": ["keyword1", "keyword2"],
      "enabled": true
    }
  ]
}
```

- Groups can be toggled on/off individually
- Active hotwords (from enabled groups) are passed to `AsrEngine::create_session()`
- The `HotwordManager` handles import from legacy Doubao config format

## Prompts (`prompts.json`)

LLM prompt templates for text polishing:

```json
[
  {
    "id": "prompt-id",
    "name": "Prompt Name",
    "prompt": "System prompt text...",
    "hotkey": "F14",
    "hotkey_mode": "hold"
  }
]
```

[Prompt shortcuts](hotkey-system.md#per-prompt-hotkeys) select a template.
A toggle shortcut finishes an active recording. A hold shortcut starts its own
recording. The raw input binding skips template processing.

## Configuration Flow

1. [SettingsProvider](../web/src/settings/SettingsProvider.tsx) loads settings
   and refreshes them when the window regains focus.
2. It queues whole-config saves and builds each payload from the latest loaded
   configuration when its turn starts. It reloads after each successful save.
3. `save_config_object` calls `ConfigManager::save_config`. The backend preserves
   detected reasoning settings, validates the candidate, writes YAML and refreshes
   the cache from disk.
4. [The command handler](../src-tauri/src/commands.rs) reloads hotkey bindings.
   Theme, resolved language or overlay style changes trigger an `appearance`
   update on `overlay:event`. Theme changes also notify `settings:event`.
