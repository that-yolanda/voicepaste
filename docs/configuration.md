# Configuration System

## ConfigManager Design

```
┌─────────────────────────────────────────────┐
│               ConfigManager                  │
│  ┌───────────────────────────────────────┐  │
│  │  RwLock<AppConfig>  (memory cache)    │  │
│  └───────────────────────────────────────┘  │
│                                              │
│  load_config() → copy from disk if stale    │
│  save_config() → write YAML, then re-read   │
│  reset_to_defaults() → copy from example    │
│  get_editable_config() → fresh disk read    │
└──────────────────┬──────────────────────────┘
                   │ reads/writes
                   ▼
┌─────────────────────────────────────────────┐
│  {app_data_dir}/                             │
│  ├── config.yaml        (runtime config)     │
│  ├── prompts.json       (prompt templates)   │
│  └── hotwords.json      (hotword library)    │
└─────────────────────────────────────────────┘
                   │ bundled as resources
                   ▼
┌─────────────────────────────────────────────┐
│  {resource_dir}/                             │
│  ├── config.yaml.example  (default template) │
│  ├── prompts.json         (default prompts)  │
│  ├── hotwords.json        (default hotwords) │
│  └── registry.json        (model registry)   │
└─────────────────────────────────────────────┘
```

**Key behaviors:**
- On first run, copies example files from resource dir to app data dir
- The model registry is the exception: it is only ever read from the bundle and never copied into the app data directory (see [ModelRegistry](#modelregistry-registryjson))
- `save_config()` writes then re-reads from disk — avoids YAML-to-JSON round-trip precision loss
- `get_editable_config()` bypasses the cache, reading fresh from disk for the settings UI
- Hot-reload: saving config emits `overlay:event` (appearance) + `settings:event` (theme-changed)

## Default Value Resolution

All ASR parameters are resolved through a **3-layer merge chain**, with `registry.json` as the single source of truth for defaults.

### Merge Order

For every engine (doubao, sherpa-onnx, VAD), the effective configuration is determined by shallow-merging three layers:

```
Layer 1: registry.json → defaults.asr           ← shared defaults (rate, channel, vad, …)
    ↓
Layer 2: registry.json → <model>.default_config  ← model-specific defaults (url, model_name, …)
    ↓
Layer 3: config.yaml → audio.<model_id>          ← user overrides (only what user changed)
    ↓
Effective Config
```

Layer 3 wins over Layer 2, which wins over Layer 1. Keys not present in a higher layer fall through to the layer below.

### `config.yaml` Role

`config.yaml` now serves as a **user override file** — it records only parameters the user has explicitly changed from defaults via the settings UI:

- If a model section (`audio.doubao-streaming`, `audio.sherpa-onnx-*`, etc.) does not exist in `config.yaml`, all parameters use registry defaults.
- If a model section exists but only contains certain keys (e.g., just `app_id` + `access_token`), those keys override the registry defaults; all other keys still fall through to registry.
- The `audio.asr_defaults` section can override shared defaults for all models (e.g., VAD thresholds, num_threads).

### Registry Structure

```json
{
  "version": …,                                   // descriptive only, see ModelRegistry below
  "updated_at": …,
  "providers": [
    {
      "id": "openrouter",                          // what the settings page shows for a provider
      "capabilities": ["asr", "llm"],
      "default_llm_url": "https://openrouter.ai/api/v1",
      "credentials": { "llm": { "fields": [{ "key": "url" }, { "key": "api_key", "type": "password" }] } }
    }
  ],
  "defaults": {
    "asr": { "rate": 16000, "channel": 1, … },    // shared across all ASR models
    "vad": { "threshold": 0.5, … }                 // VAD-specific shared defaults
  },
  "models": [
    {
      "id": "doubao-streaming",
      "default_config": { "url": "wss://…", "show_utterances": true, … }
    },
    {
      "id": "silero-vad",
      "default_config": { "threshold": 0.5, … }
    }
  ]
}
```

### Fallbacks When the Bundled Registry Is Unavailable

`registry.json` in the bundle is the only copy. If it cannot be read or parsed, the `ModelRegistry` falls back to the compile-time embedded version (`EMBEDDED_REGISTRY`). As a last resort, `DoubaoStreamingConfig` and `AsrDefaults` have Rust-level serde defaults that match the registry values.

A `registry.json` left in the app data directory by an older version is not read when the registry is loaded. Only the [one-time migration](#one-time-migration-from-the-old-user-copy) reads it.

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

Three top-level sections:

### app — Application Settings

Platform-specific hotkey defaults are resolved by the backend rather than set in `config.yaml.example`. Existing user bindings are preserved.

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `hotkey` | string/array | macOS: `"MetaLeft"`; Windows: `"ControlLeft"` | Global toggle wake key, independent of the raw-input mode |
| `hotkey_mode` | string | `"toggle"` | Raw-input mode: `"toggle"` or `"hold"` |
| `voice_hotkey` | string | Same as the global wake key | Raw-input stop key in toggle mode, or independent 500ms hold shortcut; empty disables this binding |
| `remove_trailing_period` | bool | `true` | Strip trailing period from ASR output |
| `keep_clipboard` | bool | `true` | Keep text in clipboard after paste |
| `theme` | string | `"system"` | `"dark"` / `"light"` / `"system"` |
| `overlay_style` | string | `"liquid"` | macOS: `liquid` = Regular (标准), `liquid-standard` = Clear (通透), `vibrancy` = Classic (经典) |
| `sound.enabled` | bool | `true` | Enable start/end sounds |
| `sound.start_sound` | string | `""` | Path to custom start sound |
| `sound.end_sound` | string | `""` | Path to custom end sound |
| `beta_updates` | bool | `false` | Enable beta update channel |

On macOS, Regular is the default adaptive Liquid Glass style; Clear preserves more of the background, while Classic uses the traditional HUD frosted material. Unsupported macOS versions fall back to the traditional material. Existing configuration values are unchanged. The app appearance theme provides the base light/dark environment; Regular also adapts to the backdrop. Clear does not provide the same adaptive contrast protection.

Shortcut hints use their own background with the same material and Liquid Glass variant as the transcript pill. During recording and processing, the transcript uses one secondary text level regardless of which segments the recognizer has confirmed; completed text uses the primary level. Text uses the regular system font. Overflow fades only near the top edge.

Settings navigation switches directly without timers or hidden pre-rendering. Model selectors and configured global/voice shortcuts use their real controls from the first render; only unresolved provider and template lists show local placeholders. Model selectors stay disabled until their dependencies finish loading. Permission checks reserve status and progress space. Failed reads offer retry. Segmented controls draw the selected option directly without measuring or animating its initial width. Scroll resets on navigation.

### audio — ASR Configuration

`config.yaml` only records user overrides — all default values come from `registry.json`. See [Default Value Resolution](#default-value-resolution) above.

| Field | Type | Default Source | Description |
|-------|------|----------------|-------------|
| `provider` | string | — | Active ASR model ID (e.g. `doubao-streaming`, `sherpa-onnx-streaming-zipformer-zh-en`) |
| `asr_defaults` | object | `registry.json → defaults.asr` | User overrides for shared defaults (rate, channel, num_threads, vad, provider, etc.) |
| `doubao-streaming` | object | `registry.json → doubao-streaming.default_config` | Doubao credentials + parameter overrides (url, app_id, show_utterances, etc.) |
| `elevenlabs-realtime` | object | `registry.json → elevenlabs-realtime.default_config` | ElevenLabs — Scribe v2 Realtime credentials and overrides (api_key, language, commit_strategy, enable_keyterms, etc.) |
| `elevenlabs-scribe-v3-live` | object | `registry.json → elevenlabs-scribe-v3-live.default_config` | ElevenLabs — Scribe v3 Live overrides; shares the provider-level `api_key` with the v2 entry |
| `<model-id>` | object | `registry.json → <model>.default_config` | Per-model overrides for any registered model |
| `custom_models` | list | — | ASR models the user added from the online catalog, each `{id, name, model}`. Written by the app when a model is added or removed; see [User-Added ASR Models](#user-added-asr-models) |

Per-model configs are keyed by model ID (matching `registry.json`). Each model can override any field from its `default_config`.

### llm — LLM Configuration

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `provider` | string | `"bytedance"` | Active provider |
| `default_model` | string | — | Active model within that provider; unset means the first of its `models` list |
| `url` | string | `""` | Top-level fallback URL, used when the provider section leaves `url` blank |
| `api_key` | string | `""` | Top-level fallback API key, used the same way |
| `<provider>` | object | — | One section per provider, holding `url`, `api_key` and `models` (bytedance, qwen, deepseek, openai, anthropic, gemini, openrouter, siliconflow, ollama, custom_openai) |
| `<provider>.models` | list | — | The provider's models, each `{id, name?, model_id?, params?}`. The list is the whole truth, removals included. `params.reasoning_effort` and `params.auto_reasoning_effort` are described under [Reasoning Strategy](llm-integration.md#reasoning-strategy) |

Configuration layering: provider-specific fields override top-level fields. See [llm-integration.md](llm-integration.md) for details.

## ModelRegistry (`registry.json`)

The model registry declares all available models (ASR, VAD, punctuation) with their capabilities, download URLs, and configuration schemas.

The registry is **bundled data**. Its only copy is the repository-root `registry.json` (validated against `schemas/registry.schema.json`), shipped as an app resource. It is read where it is used and is never copied into, merged with or written under the app data directory, so a new release brings its built-in definitions along by itself. Its `version` field is descriptive: raising it triggers nothing at runtime.

`model::load_registry(config, resource_dir)` builds the registry the app works with:

1. The bundled registry: `{resource_dir}/registry.json`, else the compile-time copy embedded in the binary, else a hard-coded minimal registry that keeps Doubao usable.
2. Plus the ASR models the user added from the online catalog. Those are user data and live in `config.yaml` (see [User-Added ASR Models](#user-added-asr-models)).

Callers that only need built-in entries (local models, VAD, punctuation, downloads) call `model::bundled_registry` directly.

### ModelEntry Structure

```
ModelEntry (one item of `models`)
├── id: "model-unique-id"
├── provider: "bytedance" | "qwen" | "local_asr" | …
├── type: "online" | "offline"
├── category: "asr" | "vad" | "punctuation"
├── engine: "volcengine" | "elevenlabs" | "qwen-asr" | "sherpa-onnx"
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

When `audio.provider` is set to a model ID, the engine:
1. Loads the registry: bundled data plus the user-added models from `config.yaml`
2. Finds the entry matching the ID
3. Reads `entry.engine` to choose the engine: Volcengine (Doubao), ElevenLabs, Qwen ASR or sherpa-onnx
4. For sherpa-onnx: reads `entry.architecture` and `entry.capabilities.streaming` to dispatch to the correct recognizer builder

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
| Storing, adding and removing user-added models | `config.rs`: `custom_asr_models_of`, `write_custom_asr_models`, `save_new_asr_model`, `remove_custom_asr_model` |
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

- Each prompt can have its own hotkey and mode
- Prompts with hotkeys trigger recording with LLM polishing
- Main hotkey (no prompt) bypasses LLM

## Configuration Flow

```mermaid
sequenceDiagram
    participant User
    participant FE as Settings UI
    participant BE as Backend
    participant Disk as Filesystem

    User->>FE: Open settings
    FE->>BE: get_settings_data()
    BE->>Disk: Read config.yaml
    Disk-->>BE: Raw data
    BE-->>FE: SettingsData (config + runtime + parsed)
    FE->>BE: getModelRegistry()
    BE->>Disk: Read the bundled registry.json + audio.custom_models

    User->>FE: Edit + save
    FE->>BE: save_config_object({ audio: { provider: "..." } })
    BE->>Disk: Write config.yaml
    BE->>Disk: Re-read config.yaml (avoid round-trip loss)
    Disk-->>BE: Fresh config

    BE->>BE: reload_hotkey_bindings()
    BE->>FE: emit("overlay:event", { type: "appearance" })
    BE->>FE: emit("settings:event", { type: "theme-changed" })

    User->>User: Config takes effect immediately (hot-reload)
```
