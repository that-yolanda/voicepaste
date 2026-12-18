# Configuration System

## ConfigManager Design

[ConfigManager](../src-tauri/src/config/manager.rs) manages the runtime `config.yaml`
in the app data directory. New installs start from [config.yaml.example](../config.yaml.example).
`load_config` reads the in-memory cache. `get_editable_config` reads the file
directly so settings can preserve fields outside the typed runtime configuration.

The app keeps prompt templates in `prompts.json` and hotwords in `hotwords.json`.
Built-in models and provider declarations come from the
[bundled registry](#modelregistry-registryjson).

Configuration format 2 consists of four sections:

- `app`: application settings.
- `audio`: shared recognition settings (`asr_defaults`) only.
- `providers`: everything stored for each provider the user added.
- `active`: the selected ASR and LLM models, each `{provider, model_id}` or `null`.

Only what the user chose is written. Defaults come from `registry.json` and are
never copied into `config.yaml`. Explicit empty strings, empty lists and `null`
params written by the user stay as written where the provider accepts them.

Every write takes one lock and replaces the file atomically. The backend also
writes on its own (a recorded reasoning step, a cleared OpenRouter selection,
the last polish prompt), so each successful write bumps an in-memory config
revision that `get_settings_data` reports as `runtime.configRevision`. The
settings page sends it back with a whole-config save; when the backend wrote in
between, the save is refused with `{ok: false, conflict: true}`, and the page
rereads the file and rebuilds its edit on top of it.

LLM model lists are bound to the source they were fetched from:
`runtime.credentialRevisions` holds an opaque token per provider capability
that changes with its address or key, and `list_llm_models` reports the token
its request used, so a list or a catalog reasoning step from an older address
or key is dropped. The OpenRouter ASR listing does not use these tokens: when
it clears a selection, `list_asr_models` compares the selection, its request
model, address, key and in-memory lifecycle tokens against a snapshot the
backend took under the config lock before the request.

## Default Value Resolution

### Merge Order

`config::resolve` is the one path from a selected model to the settings an engine
reads. The runtime, save validation, model lists and model tests all come through
it, so what is validated is what runs.

For a recording model (`active.asr`), settings are layered in this order. Each
later value replaces the earlier value for the same key.

| Order | Source | Purpose |
| --- | --- | --- |
| 1 | `registry.json` → `defaults.asr` | Shared recognition defaults |
| 2 | The catalog model's `default_config` | Model-specific defaults |
| 3 | `providers.<provider>.asr.models[].params` | User overrides |
| 4 | Declared credentials of the capability | Shared and capability credentials |

Credentials come only from where the registry declares them:

- A field in `providers[].credentials` is shared by every capability of that
  provider (for example the Qwen API key and OpenRouter key and base URL).
- A field in `providers[].asr.credentials` or `providers[].llm.credentials`
  belongs to that capability alone (for example the two Qwen addresses and all
  Volcengine fields).
- `providers.<id>.credentials` has no switch to override a capability's field,
  and there is no second key fallback. Save validation rejects a credential
  stored in a block that does not declare it, or a credential key in model
  `params`.
- A missing, `null` or blank stored credential asks for the catalog field's
  `default`; a non-blank stored value is used verbatim.
- An address is trimmed and has its trailing slash removed before use.

`active.asr` selects both the provider and the model entry by `model_id`. The
catalog entry of `model_id` provides the engine, capabilities and defaults. The
model the engine asks for upstream is the entry's `request_model` when set,
otherwise the catalog entry's `request_model`, otherwise `model_id`.

Volcengine stores the provider address as a base in
`providers.bytedance.asr.credentials.url` and the recognition mode in the model
entry's `params.recognition_mode` (catalog default `bigmodel_async`;
`bigmodel_nostream` is the sentence mode). A base URL that already ends with a
mode is refused rather than doubled.

### Local models and voice activity detection

The [sherpa-onnx setup](../src-tauri/src/asr/mod.rs) passes shared settings,
model params and voice activity detection (VAD) parameters to the engine
separately.

- `asr_defaults` combines `defaults.asr` with `audio.asr_defaults`.
- `vad_params` starts with `defaults.vad` and the `silero-vad` model defaults.
  It takes the threshold and speech and silence durations from shared VAD
  settings, including overrides in `audio.asr_defaults.vad`. Shared thread and
  execution provider settings fill missing values.

### Adding a New Parameter

To add a new config parameter (e.g., `enable_new_feature`):

1. **`registry.json`**: Add the default value to `defaults.asr` (if shared across models) or to the specific model's `default_config` (if model-specific).
2. **`web/src/settings/lib/model.ts`**: Add an entry to `FIELD_META` with the field label, control type, and options.
3. **`web/src/settings/types/models.ts`**: Update TypeScript types if needed.
4. **Rust consumer** (if the parameter is used by the backend): Read it from the resolved model rather than from raw config:
   - For doubao: add the field to `RequestConfig` / `DoubaoStreamingConfig`.
   - For sherpa-onnx: add a `json_*()` call in the model-specific builder (e.g., `online.rs`, `sense_voice.rs`).
5. **`docs/configuration.md`**: Update this document.

No need to update `config.yaml.example` — it only shows the file structure, not individual parameter defaults.

## config.yaml Structure

```yaml
config_version: 2
app: { ... }
audio:
  asr_defaults:
    num_threads: 4
providers:
  qwen:
    credentials:                  # shared by ASR and LLM
      api_key: ...
    asr:
      credentials:               # belongs to ASR alone
        url: ""
      models:
        - id: qwen-asr-message
          name: 可选显示名
          request_model: 可选上游模型
          params:
            enable_ddc: false
    llm:
      models: []
  openrouter:
    credentials:
      url: https://openrouter.ai/api/v1
      api_key: ...
    asr:
      models:
        - id: openrouter-openai-whisper-large-v3
          name: Whisper Large v3
          request_model: openai/whisper-large-v3
active:
  asr:
    provider: qwen
    model_id: qwen-asr-message
  llm: null
```

- `providers` is the positive list: a provider exists exactly when its key is
  present. Adding it creates an entry; deleting it removes its credentials,
  models and every selection that points at it. Nothing is selected in its
  place.
- A capability's `models` is an ordered list. Absent and empty both mean none;
  removing a model drops its entry with its params and cache, and clears
  `active` when it pointed there. Adding a model again starts from the catalog
  defaults. Built-in and user-defined models follow the same rules.
- A model entry is `{id, name?, request_model?, params?}`:
  - `id` identifies the catalog entry (for OpenRouter, the user-defined
    registry id derived from the slug).
  - `name` is an optional display name.
  - `request_model` overrides the model asked for upstream.
  - `params` holds only the settings the user set. Empty values are preserved.
- `active.asr` and `active.llm` are `{provider, model_id}` or `null`. There is no
  implicit default and no fallback selection: a save that leaves a selection
  pointing at a removed model clears it to `null`.
- Save validation (`ConfigManager::save_config`) checks credentials against the
  registry's declared scopes, rejects duplicate or empty model ids, built-in
  ids owned by another provider, credential keys stored in `params`, OpenRouter
  entries without a `request_model`, and recognition models the save touched
  (or a selected model with params) through the same resolution the runtime
  uses.

See [configuration upgrades](testing-and-release.md#configuration-upgrades) and
[upgrades from earlier formats](#upgrades-from-earlier-formats) for existing
installs.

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

### audio — Shared ASR Configuration

| Field | Type | Default Source | Description |
| --- | --- | --- | --- |
| `asr_defaults` | object | `defaults.asr` | Shared recognition settings including local recognition and VAD overrides |

Per-model params and credentials live under `providers`, not under `audio`.

### providers — Provider Configuration

Each key is a provider id from `registry.json`. All fields are optional:

| Field | Type | Description |
| --- | --- | --- |
| `credentials` | object | Fields the registry declares under `credentials.shared.fields` |
| `asr.credentials` | object | Fields declared under `credentials.asr.fields`; shared fields are never copied here |
| `asr.models` | list | Ordered ASR entries `{id, name?, request_model?, params?}` |
| `llm.credentials` | object | Fields declared under `credentials.llm.fields` |
| `llm.models` | list | Ordered LLM entries `{id, name?, request_model?, params?}` |

Registry declaration examples:

- OpenRouter declares `shared` `url` and `api_key`: both ASR and LLM use one key
  and one base URL.
- Qwen declares a `shared` `api_key`, an ASR `url` and an LLM `url`.
- Volcengine declares independent ASR (`url`, `api_key`, `app_id`,
  `access_token`, `auth_mode`) and LLM (`url`, `api_key`) fields.
- Local ASR declares no credentials.

LLM params support `reasoning_effort`, `temperature`, `max_tokens`, `top_p` and
the backend-recorded `auto_reasoning_effort`. See
[Reasoning Strategy](llm-integration.md#reasoning-strategy).

### active — Selected Models

```yaml
active:
  asr: { provider: qwen, model_id: qwen-asr-message }
  llm: null
```

`null` (or an absent section) means no model is selected for that capability.
Changing a selection writes both fields together.

## ModelRegistry (`registry.json`)

Maintain built-in definitions in [registry.json](../registry.json) and validate
them against the [registry schema](../schemas/registry.schema.json). The registry
version is descriptive. Bundled definitions ship with the app.

- `model::bundled_registry` reads the bundled resource, with the embedded copy
  and a minimal registry as fallbacks. Downloads, VAD and punctuation use this data.
- `model::load_registry` adds the user's OpenRouter ASR entries from
  `providers.*.asr.models` in memory. It never reads a `registry.json` from the
  app data directory.
- Provider `credentials` declare `shared`, `asr` and `llm` field lists. Each
  field may carry a `default` used when the stored value is missing or blank.

### ModelEntry Structure

```
ModelEntry (one item of `models`)
├── id: "model-unique-id"
├── provider: "bytedance" | "qwen" | "local_asr" | …
├── type: "online" | "offline"
├── category: "asr" | "vad" | "punctuation"
├── engine: "volcengine" | "elevenlabs" | "qwen-asr" | "openrouter" | "sherpa-onnx"
├── request_model?: "scribe_v2_realtime"           // model asked for upstream
├── name / name_en, description / description_en
├── languages: ["zh", "en"]
├── capabilities:
│   ├── streaming: bool
│   ├── hotwords: bool
│   ├── punctuation: bool
│   └── itn: bool
├── [offline only] architecture: "transducer" | "sense_voice" | ...
├── [offline only] download_url / file_size / mem_size / model_files
└── default_config: { "num_threads": 4, ... }      // model defaults, Layer 2 above
```

`custom: true` marks a model built from the user's entry; no bundled entry has
it, and `load_registry` sets it for OpenRouter entries.

### Model Resolution

See [engine dispatch](asr-engine.md#engine-dispatch-flow) for model lookup and session creation.

### User-Added ASR Models

ASR models a user picks from the online catalog (OpenRouter) are stored as
normal model entries under their provider's capability, not in a separate list:

```yaml
providers:
  openrouter:
    asr:
      models:
        - id: openrouter-openai-whisper-large-v3
          name: Whisper Large v3
          request_model: openai/whisper-large-v3
          params:
            language: en
```

- The id is derived from the slug by `asr::openrouter::custom_model_id`
  (lowercase, characters outside `[a-z0-9.-]` become `-`, prefix `openrouter-`).
- `asr::openrouter::defined_entry` turns each such entry into a registry entry
  at load time; everything except the id, name and request model comes from the
  template `asr::openrouter::custom_entry`.
- Adding, editing and removing entries goes through the same whole-config save
  as built-in models. Removing an entry drops its params and clears the
  selection if it was active; adding it again starts from the defaults.
- Removing the provider removes all of its entries; downloaded local model
  files stay on disk.

### Upgrades from Earlier Formats

`migration::run` runs before config loading. It reads `config.yaml` first and
stops startup, without writing a data file, when the file cannot be read or
parsed, is not a mapping, or has a `config_version` other than none (format 0),
1 or 2.

- A format 0 or 1 config is converted to format 2 in memory and replaced once.
  The original is kept as `config.before-v2.yaml` (numbered when that name holds
  other content) and flushed to disk before the replacement. Saved settings,
  models and their order, parameters, explicit empty values and selections carry
  over as the v2.1.9 or development settings page left them.
- The user's OpenRouter models come from `audio.custom_models` and from the old
  `{app_data_dir}/registry.json`. That copy is then archived as
  `registry.before-v2.json` and never read again. A copy without a config is
  archived and the profile starts fresh.
- Qwen and OpenRouter keep one API key: the first non-empty one in ASR, then LLM
  order. OpenRouter takes its address from the same side. When the two keys
  differed, the polishing selection is cleared, so the settings page shows no
  model selected until the user checks the provider.
- What has no exact place in format 2 is written as the nearest value and listed
  in `upgrade-v2.report.json` by code and config path, without stored values. The
  original stays in the backup only. Parameters of models hidden in the old
  settings page are not carried over.
- The Electron 1.x import writes `config.yaml` and the `.migration_state` marker
  only after every other imported file is on disk, so an interrupted import is
  redone whole on the next launch.

### Where to Change What

| Change | Where |
|--------|-------|
| Built-in model or provider data (defaults, presets, credential fields, download URLs) | Repository-root `registry.json`; nothing else, every install picks it up |
| Template of a user-added catalog model | `asr::openrouter::custom_entry` in `asr/openrouter.rs` |
| How built-in and user-added models are combined | `model::load_registry` in `model.rs` |
| Resolution, scopes and credential defaults | `config/resolve.rs` |
| Provider/model config types and `active` selections | `config/providers.rs` |
| Save validation and atomic writes | `config/manager.rs` |
| Upgrades from earlier formats and the Electron import | `migration.rs` and `migration/` |
| Settings-page reads and patches | `web/src/settings/lib/providers.ts` |

### Model Download

Offline models are downloaded to `{app_data_dir}/models/<model-id>/`. The download flow:
1. Frontend calls `downloadModel(id)` → backend streams from `download_url`
2. Progress events emitted on `model:download:progress` channel
3. Downloaded archive (tar.bz2) is extracted to the model directory
4. `getDownloadedModels()` checks which registry entries have corresponding directories

Deleting an online model removes its entry through the normal save. A
downloaded offline ASR model is deleted with `delete_local_asr_model`, which
runs in the settings write queue and does both parts under the config lock:

1. Its directory is moved aside to `models/.deleting-<id>`.
2. The config is saved without the entry, and without the selection when it
   pointed at the model.
3. The staged directory is removed.

When the save fails, the config is left as it was and the files are moved
back; if that move fails too, the staged directory stays for the next
recovery below. When the save succeeded but the cleanup did not, the deletion stands and only the
hidden directory is left: the next startup or model scan removes it once a
readable format 2 config confirms the entry is gone, or restores it when the
entry is still there. The scan returns what it could not settle as
`recoveryErrors` for the page to show; while staged files wait, writes that
would replace a missing or unreadable config are refused. Shared base models
(VAD, punctuation) have no entry and are deleted with `deleteModel`.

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
   detected reasoning settings, clears dangling selections, validates the
   candidate, writes YAML and refreshes the cache from disk.
4. [The command handler](../src-tauri/src/commands.rs) reloads hotkey bindings.
   Theme, resolved language or overlay style changes trigger an `appearance`
   update on `overlay:event`. Theme changes also notify `settings:event`.
