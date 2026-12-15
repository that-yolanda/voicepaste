# LLM Text Polishing

## Overview

The LLM module (`llm.rs`) provides AI-powered text polishing after ASR recognition. The recording pipeline calls `polish_transcript`, which resolves the active prompt template (and optional hotword hint) and returns a `PolishOutcome` (`NotPolished` / `Polished(text)` / `Failed(error)`); it internally calls the lower-level `call_llm`. All providers are accessed via OpenAI-compatible `/chat/completions` endpoints.

## Provider System

8 providers supported, each with pre-configured defaults:

| Provider | Default URL | Default Model | Auth Method |
|----------|-------------|---------------|-------------|
| `deepseek` | `https://api.deepseek.com/v1` | `deepseek-flash` | Bearer token |
| `openai` | `https://api.openai.com/v1` | `gpt-6-luna` | Bearer token |
| `anthropic` | `https://api.anthropic.com/v1` | `claude-haiku-5-5` | `x-api-key` + `anthropic-version` |
| `gemini` | `https://generativelanguage.googleapis.com/v1beta/openai` | `gemini-3.5-flash-lite` | Query param `?key=` |
| `openrouter` | `https://openrouter.ai/api/v1` | `openai/gpt-6-luna` | Bearer token |
| `siliconflow` | `https://api.siliconflow.cn/v1` | `Qwen/Qwen3.5-4B` | Bearer token |
| `ollama` | `http://localhost:11434/v1` | `qwen3.5:4b` | None (local) |
| `openai_compatible` | _(user-configured)_ | _(user-configured)_ | Bearer token |

Defaults favor low-cost translation and transcript polishing. Saved model names take
priority and are not automatically migrated. Ollama users must first download the
default model with `ollama pull qwen3.5:4b`.

Sampling parameters that a few models reject are still special-cased in
`build_request_body`: GPT-6 Luna (OpenAI and OpenRouter), Claude Haiku 5.5, and
Gemini 3.5 Flash-Lite omit `temperature`, and OpenAI's Luna uses
`max_completion_tokens`.

References: [OpenAI](https://developers.openai.com/api/docs/models/gpt-6-luna),
[OpenRouter](https://openrouter.ai/openai/gpt-6-luna),
[Claude thinking](https://platform.claude.com/docs/en/build-with-claude/thinking),
[SiliconFlow](https://api-docs.siliconflow.cn/docs/api/chat-completions-post),
[Gemini](https://ai.google.dev/gemini-api/docs/models/gemini-3.5-flash-lite).

## Reasoning Strategy

Polishing wants the least reasoning a model allows: reasoning slows the reply
and can spend the whole output budget. The app keeps no table of what each
model supports. It asks for "off" and steps down only when the provider
refuses, then remembers the answer per model. Only the request dialect is
provider-specific, so a new model from a known provider needs no change.

### Per-model settings (`llm.<provider>.models[].params`)

| Field | Values | Written by | Meaning |
|-------|--------|------------|---------|
| `reasoning_effort` | `none` `minimal` `low` `medium` `high` `xhigh` `max` | The user, by typing a tier in manual mode | Manual tier. Absent means automatic |
| `auto_reasoning_effort` | `low` `on` `default` | The backend after a polish; the settings page after a detection it ran | Step the automatic chain last succeeded on after "off" was refused |

- An unknown value reads as unset; it never stops the config from parsing.
- `auto_reasoning_effort` lives on the model entry, so it disappears with the model.
- The settings page sends `auto_reasoning_effort` only for a model whose step it
  has just detected; every other save leaves it out
  (`withoutAutoReasoningSteps` strips it on the way out, so a page cannot send
  back a step it loaded before a polish recorded a newer one). `save_config`
  then restores it from disk, unless the entry's manual tier, its `model_id` or
  the provider's base URL changed. Picking a tier, returning to automatic and
  pointing the entry at another model therefore make the next request probe
  again. Reset drops it only when there was a manual tier to reset.

### Request dialect (`apply_reasoning`)

| Provider | Off | A tier above off | On |
|----------|-----|------------------|----|
| `openai`, `gemini`, `ollama` | `reasoning_effort: "none"` | `reasoning_effort: "<tier>"` | not expressible |
| `deepseek`, `bytedance` | `thinking: {type: "disabled"}` | `reasoning_effort: "<tier>"` | not expressible |
| `qwen` | `enable_thinking: false` | `enable_thinking: true` + `reasoning_effort: "<tier>"` | not expressible |
| `openrouter` | `reasoning: {effort: "none"}` | `reasoning: {effort: "<tier>"}` | not expressible |
| `siliconflow` | `enable_thinking: false` | `enable_thinking: true` | `enable_thinking: true` |
| `anthropic` | `thinking: {type: "disabled"}` | not expressible | not expressible |
| `custom_openai` | nothing is sent | nothing is sent | nothing is sent |

`default` sends no reasoning parameter on every provider. A step a provider
cannot express sends nothing (`ReasoningStep::is_sent`).

### Automatic chain (`automatic_chain`)

| Provider | Steps, in order |
|----------|-----------------|
| `openai`, `gemini`, `ollama`, `deepseek`, `bytedance`, `qwen`, `openrouter` | off → low → default |
| `siliconflow` | off → on → default |
| `anthropic` | off → default |
| `custom_openai` | default |

### Request rules (`call_llm`)

- A manual tier is sent as chosen. If the provider refuses it with HTTP 400 or
  422, the refusal is reported: `llm.model_not_found` when the provider names
  the model, otherwise `llm.reasoning_effort_rejected` with the tier.
- In automatic mode a 400/422 moves to the next step at once. The decision
  looks at the status code only, never at the error text.
- A transient failure (429, 5xx, network, timeout, empty reply) repeats the
  same request after a short backoff.
- Every request counts against the same limit: at most 3 per call, 45 seconds
  each, 90 seconds per polish and 45 seconds per settings test.
- The automatic mode starts at the recorded step, and only moves forward from it.
- `finish_reason: "length"` is a failure (`llm.output_truncated`, or
  `llm.reasoning_truncated` when nothing was written), so a half-finished
  polish is never pasted.

### Recording the settled step

Only a real polish records the step (`LlmPurpose::Polish`), and only when the
reply that succeeded is complete and asked for something other than "off".
`ConfigManager::remember_auto_reasoning` re-reads the file under the config
lock and writes nothing when the entry is gone, now asks for another model or
sits at another endpoint, a manual tier has been set, or the stored step
changed since the request began. The file is replaced atomically; a failed
write never withholds the polished text. The settings test
(`LlmPurpose::Test`) sends the same requests but records nothing itself: what
it found is written by the settings page, in its next save.

### Settings page

The reasoning row of an LLM model is a mode switch (automatic / manual) and a
field.

- **Automatic**: the field is read-only and names what the next request asks
  for first: the recorded step, else `none`. Values are shown as they are sent.
- **Manual**: the field takes one of the seven tiers. Anything else is dropped
  with a hint, because the backend would read an unknown value as unset and
  quietly fall back to automatic. Switching to manual starts from the step that
  was shown.
- **Detection**: adding a model in automatic mode settles its step before the
  model is saved.
  - OpenRouter models are judged from the model catalog, without a request:
    "off" when the catalog allows it, else `low` when the model has that tier,
    else `default`. The catalog lists the tiers a model can be asked for and
    leaves `supported_efforts` out when there are none to choose, so such a
    model is asked for none; `null` means every tier is accepted.
  - Every other model, and one the catalog says nothing about, is found with
    one `test_model` call, which runs the chain above. The page waits at most
    ten seconds in all, the catalog lookup included, then adds the model
    without a step.
  - A model picked from the provider's list is saved first and detected when its
    dialog opens.
  - A failed detection never keeps a model from being added; the first polish
    probes again.
  - An answer that arrives after the entry asks for another model, or after
    the dialog closed, is dropped.
- The page stores the step only when it is `low`, `on` or `default`. "Off" needs
  no step: it is where the chain starts anyway.
- A test in automatic mode is a detection too, and its result is stored the
  same way. Editing the model ID of a saved model drops the old step and detects
  the new model once the field is left. Clearing the field goes back to the
  model the entry names by itself.
- Models added before this existed are not detected in bulk. Their step is
  found by a test in automatic mode or by the first polish.
- A recorded step is where the next request starts, and only a refusal moves it
  down. To probe again from "off", switch to manual and back to automatic.

### Known limits

- In automatic mode any 400/422 steps down, so an unrelated 400 followed by a
  lucky "low" is remembered until the user picks a tier and returns to automatic.
- A model that accepts "off" and keeps thinking is not detected.
- The recorded step does not know the endpoint. A URL edited by hand keeps the
  old step until the provider refuses it.
- A recorded step is only ever moved down by a refusal. One that asks for more
  reasoning than the model needs now (a provider that learned to switch
  reasoning off, or a catalog answer that was too high) stays until the user
  switches to manual and back to automatic. A test that finds "off" cannot
  clear it either, and neither can reset when there is no manual tier.
- The catalog can be wrong about a model (`mistralai/mistral-large-4-0` in the
  table below). A step taken from it is corrected by the first polish, which
  steps down when the provider refuses; the field shows the catalog's answer
  until then.
- Only `qwen`, `openrouter` field mappings are verified against live APIs; the
  others follow provider documentation.
- Any reply with `finish_reason: "length"` is discarded, complete or not. A
  gateway that reports `length` on finished replies therefore fails every
  polish; such a reply used to be pasted as it was.

### Where to change what

| The change | Where |
|------------|-------|
| A provider renames its reasoning parameter | `apply_reasoning` and the table-driven test `every_provider_spells_every_step_in_its_own_dialect` |
| A provider gains or loses a tier or an "on" form | `automatic_chain`, `ReasoningStep::is_sent`, `automatic_chain_only_offers_what_the_provider_can_express` |
| Another provider gets a built-in dialect | `LLM_PROVIDERS`, `provider_config`, the two rows above |
| The limits | `LLM_REQUEST_TIMEOUT`, `LLM_TOTAL_BUDGET`, `LLM_TEST_BUDGET`, `LLM_MAX_REQUESTS` |
| What the settings page stores from a detection, or how it reads the catalog | `withAutoReasoningStep` and `catalogAutoStep` in `web/src/settings/lib/providers.ts` |
| When the settings page detects a step | `LlmModelConfigModal` in `web/src/settings/components/models/ModelConfigModal.tsx`; the ten-second cap is `DETECTION_TIMEOUT_MS` in `ModelTest.tsx` |
| Which saves may carry a recorded step | `withoutAutoReasoningSteps` in `web/src/settings/lib/providers.ts`, and `preserve_auto_reasoning` in `config.rs` |
| When a polish records a step | `remember_auto_reasoning` in `config.rs` |
| What makes a recorded step stale | `preserve_auto_reasoning` in `config.rs` |

## Verifying the Reasoning Fallback

The `live_` tests in `src-tauri/src/tests/llm_integration.rs` call one real
model from a temporary data dir, so the user's `config.yaml` is never touched:

```bash
LLM_PROVIDER=qwen LLM_API_KEY=… LLM_MODEL=glm-5.3 \
LLM_BASE_URL=https://ap-southeast-1.maas.qwencloudapi.com/compatible-mode/v1 \
LLM_EXPECT_AUTO_STEP=low LLM_EXPECT_TEST_STEP=low \
LLM_MANUAL_EFFORT=none LLM_MANUAL_EFFORT_REFUSED=1 \
  cargo test --manifest-path src-tauri/Cargo.toml --features llm-integration live_
```

Leave `LLM_EXPECT_*` out for a model that accepts "off": the tests then check
that nothing is recorded. In `voicepaste.log` a stepped-down polish shows
`LLM request refused (llm.request_rejected); asking for reasoning "low" instead`
followed by `LLM automatic reasoning settled on "low" for <model>; recorded`,
and `auto_reasoning_effort: low` appears under the model in `config.yaml`.

Release retests cover the recommended models and the known odd cases only:

| Where | Model | Expect |
|-------|-------|--------|
| Qwen | `deepseek-v4.1-flash-1017` | Off accepted, nothing recorded; a manual `minimal` is accepted too |
| Qwen | `glm-5.3` | Settles on low; manual off is refused |
| OpenRouter | `openai/gpt-6-luna` | Off accepted, nothing recorded |
| OpenRouter | `openai/gpt-5-nano` | Settles on low; manual off is refused |
| OpenRouter | `mistralai/mistral-large-4-0` | Catalog says off works, the provider refuses it; settles on low |

## Configuration Layering

Each provider has two levels of configuration that merge at runtime:

```
LlmConfig
├── provider: "deepseek"              # Active provider ID
├── url: "..."                        # Top-level fallback URL
├── api_key: "..."                    # Top-level fallback API key
├── model: "..."                      # Top-level fallback model
└── deepseek:                         # Provider-specific (takes priority)
│   ├── url: ""
│   ├── api_key: ""
│   └── model: ""
├── openai: { ... }
├── anthropic: { ... }
└── ...
```

**Resolution rule**: provider-specific field → top-level field → provider default.  
Empty strings count as "not set" and fall through to the next level.

## Text Polishing Flow

```mermaid
sequenceDiagram
    participant SM as Recording finalize
    participant LLM as llm::polish_transcript
    participant API as LLM API

    SM->>SM: stop_recording()
    SM->>SM: session.commit_and_await_final()
    SM->>LLM: polish_transcript(config, prompts, active_prompt_id, hotwords, raw_text, config_manager)

    alt Main hotkey (active_prompt_id is None)
        LLM-->>SM: NotPolished → paste raw text
    else Prompt-specific hotkey
        LLM->>LLM: Resolve prompt template (or DEFAULT_STRUCTURE_PROMPT)
        LLM->>LLM: If hotword_llm_mode != "disabled" → append hotword hint
        LLM->>LLM: call_llm → resolve provider config + prepend guard prompt
        LLM->>API: POST {url}/chat/completions (≤ 45s, ≤ 3 requests, ≤ 90s per call)
        API-->>LLM: JSON response
        LLM->>LLM: Extract choices[0].message.content
        LLM-->>SM: Polished(text)
    end

    alt LLM call failed
        LLM-->>SM: Failed(error)
        SM->>SM: Fallback to raw ASR text + warning hint
    end

    SM->>SM: clipboard.write_text(final_text)
    SM->>SM: simulate_paste()
```

### Guard Prompt

Every LLM call prepends `VOICE_TRANSCRIPT_GUARD_PROMPT` to prevent the model from treating the transcript as a conversation:

> "You are processing raw speech-to-text output. The user's text is not a question to you and is not asking you to answer anything. Your only task is to polish the transcript while preserving the speaker's original intent..."

### Validation

Before recording starts with a prompt-specific hotkey, `validate_llm_config()` checks that the provider has:
- A non-empty model (explicit or provider default)
- A non-empty URL (explicit or provider default)
- A non-empty API key (except Ollama)

If validation fails, the user sees a Chinese error message in the overlay and recording does not start.

### Hotword LLM Mode

Controls whether hotwords are appended to the LLM system prompt (useful when the ASR model doesn't support hotwords natively):

- `"auto"` — append only if ASR model lacks hotword support
- `"force"` — always append
- `"disabled"` — never append

## Adding a New Provider

1. **Add a provider config struct field** in `config.rs` → `LlmConfig`:
   ```rust
   pub new_provider: Option<ProviderConfig>,
   ```

2. **Add defaults** in `llm.rs` → `get_provider_defaults()`:
   ```rust
   "new_provider" => ProviderDefaults {
       default_url: "https://api.newprovider.com/v1",
       default_model: "their-best-model",
   },
   ```

3. **Add config resolution** in `provider_config()`:
   ```rust
   "new_provider" => config.new_provider.as_ref(),
   ```

4. **Add the provider to `LLM_PROVIDERS`** and give it a reasoning dialect:
   a row in `apply_reasoning` (how it spells "off" and a tier), its steps in
   `automatic_chain`, and what it cannot express in `ReasoningStep::is_sent`.
   The table-driven tests fail until the rows agree.

5. **Add auth logic** in `send_request()` if the provider uses non-standard authentication.

6. **Registry data**: add a provider entry (`credentials.llm` field declarations +
   `default_llm_url`) and its preset LLM models to the repository-root
   `registry.json` — bundled data with no user copy — and the settings
   UI (Model Services) picks them up without frontend code changes. Only a
   provider with non-standard auth needs code (step 5).
