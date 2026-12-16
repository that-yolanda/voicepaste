# LLM Text Polishing

## Overview

The LLM module (`llm.rs`) provides AI-powered text polishing after ASR recognition. The recording pipeline calls `polish_transcript`, which resolves the active prompt template (and optional hotword hint) and returns a `PolishOutcome` (`NotPolished` / `Polished(text)` / `Failed(error)`); it internally calls the lower-level `call_llm`. All providers are accessed via OpenAI-compatible `/chat/completions` endpoints.

## Provider System

9 providers plus the custom OpenAI-compatible endpoint. A provider has a default
URL and an authentication method; that is all that is configured per provider:

| Provider | Default URL | Auth |
|----------|-------------|------|
| `bytedance` | `https://ark.cn-beijing.volces.com/api/v3` | Bearer token |
| `qwen` | `https://maas.qianwenaiapi.com/compatible-mode/v1` | Bearer token |
| `deepseek` | `https://api.deepseek.com/v1` | Bearer token |
| `openai` | `https://api.openai.com/v1` | Bearer token |
| `anthropic` | `https://api.anthropic.com/v1` | `x-api-key` + `anthropic-version` |
| `gemini` | `https://generativelanguage.googleapis.com/v1beta/openai` | Query param `?key=` |
| `openrouter` | `https://openrouter.ai/api/v1` | Bearer token |
| `siliconflow` | `https://api.siliconflow.cn/v1` | Bearer token |
| `ollama` | `http://localhost:11434/v1` | None (local) |
| `custom_openai` | user-configured, required | Bearer token |

No provider ships a default model. A provider's models are the entries of its
`models` list in `config.yaml`, which the user adds from the provider's model
list in settings; `llm.default_model` names the active one and an unset value
means the first entry.

Sampling parameters that a few models reject are still special-cased in
`build_request_body`: GPT-6 Luna (OpenAI and OpenRouter) and Gemini 3.5
Flash-Lite omit `temperature`, and OpenAI's Luna uses `max_completion_tokens`.
Anthropic models send neither `temperature` nor `top_p`, the entry's values
included: Claude 4.7 and later refuse both, and only a table of models would
tell them from the rest. The settings page hides the two fields for Anthropic;
one written into `config.yaml` by hand is ignored.

References: [OpenAI](https://developers.openai.com/api/docs/models/gpt-6-luna),
[OpenRouter](https://openrouter.ai/openai/gpt-6-luna),
[Claude thinking](https://platform.claude.com/docs/en/build-with-claude/thinking),
[Claude OpenAI SDK compatibility](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk),
[SiliconFlow](https://api-docs.siliconflow.cn/docs/api/chat-completions-post),
[Gemini](https://ai.google.dev/gemini-api/docs/models/gemini-3.5-flash-lite).

## Reasoning Strategy

Polishing wants the least reasoning a model allows: reasoning slows the reply
and can spend the whole output budget. The order is fixed: ask for "off", then
for `low`, then send no reasoning parameter and let the model use its default.
A user who wants a specific tier picks it in manual mode.

The app keeps no table of what each model supports. In automatic mode it asks
for "off" and steps down only when the provider refuses, then remembers the
answer per model. The settings page settles the step once when a model is
added: from OpenRouter's catalog when it describes the model, with one request
otherwise. Only the request dialect and that catalog rule are provider-specific,
so a new model from a known provider needs no change.

### Per-model settings (`llm.<provider>.models[].params`)

| Field | Values | Written by | Meaning |
|-------|--------|------------|---------|
| `reasoning_effort` | `none` `minimal` `low` `medium` `high` `xhigh` `max` | The user, by typing a tier in manual mode | Manual tier. Absent means automatic |
| `auto_reasoning_effort` | `low` `on` `default` | The backend only: after a polish, and after a detection on the settings page | Step the automatic chain last succeeded on after "off" was refused |

- An unknown value reads as unset; it never stops the config from parsing.
- `auto_reasoning_effort` lives on the model entry, so it disappears with the model.
- Only the backend writes it. `save_config` drops whatever a settings page sends
  and restores the stored step from disk, unless the entry's manual tier, its
  `model_id` or the provider's base URL changed. Picking a tier, returning to
  automatic and pointing the entry at another model therefore make the next
  request probe again. Reset drops it only when there was a manual tier to
  reset.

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

`default` sends no reasoning parameter on every provider. Before a step is
written it is reduced to what the provider can carry (`ReasoningStep::as_sent`):
a step the provider cannot express sends nothing (`ReasoningStep::is_sent`), and
on `siliconflow` every tier above off is "on". The reply, the logs and the
`effort` of a refusal all name that reduced step, never a tier that was not on
the wire.

### Automatic chain (`automatic_chain`)

| Provider | Steps, in order |
|----------|-----------------|
| `openai`, `gemini`, `ollama`, `deepseek`, `bytedance`, `qwen`, `openrouter` | off → low → default |
| `siliconflow` | off → on → default |
| `anthropic` | off → default |
| `custom_openai` | default |

### Request rules (`call_llm`)

- A manual tier is sent as chosen, as far as the dialect can express it. If
  the provider refuses what was sent with HTTP 400 or 422, the refusal is
  reported: `llm.model_not_found` when the provider names the model, otherwise
  `llm.reasoning_effort_rejected` with the step that was sent. A tier the
  dialect cannot send is not blamed for a refusal; the provider's error is
  reported as it came.
- In automatic mode a 400/422 moves to the next step at once. The decision
  looks at the status code only, never at the error text.
- A transient failure (429, 5xx, network, timeout, empty reply) repeats the
  same request after a short backoff.
- Every request counts against the same limit: at most 3 per call, 45 seconds
  each, 90 seconds per polish and 45 seconds per settings test.
- The automatic mode starts at the recorded step, and only moves forward from it.
- When the budget runs out, or the last step is refused, the polish fails with
  the last error. There is no separate wait limit: the recording then keeps the
  text, the main hotkey retries, and Enter, or doing nothing for five seconds,
  pastes the raw text. ESC discards it.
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
write never withholds the polished text.

The settings test (`LlmPurpose::Test`) sends the same requests but always
starts from "off", whatever is recorded, and records nothing itself. The page
hands what it found to `record_auto_reasoning_step`, which writes it under the
same lock and the same checks, except that no stored step has to match. An
answer of "off" clears the recorded step.

### Settings page

The reasoning row of an LLM model is a mode switch (automatic / manual) and a
field.

- **Automatic**: the field is read-only and names what the next request asks
  for first: the recorded step, else `none`. Values are shown as they are sent.
- **Manual**: the field takes one of the seven tiers. Anything else is dropped
  with a hint, because the backend would read an unknown value as unset and
  quietly fall back to automatic. Switching to manual starts from the step that
  was shown. A test sends the tier as chosen and records nothing: a detected
  step never replaces what the user picked. The row has no placeholder or
  caption; its tooltip says what automatic mode asks for, what manual mode
  takes, and what the two providers without tiers send for a tier.
- **Detection**: adding a model in automatic mode settles its step, then saves
  the model and hands the step to the backend.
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
- The page hands the backend `low`, `on` or `default` as the step to record,
  and "off" as a clear: "off" is where the chain starts anyway, and a stored
  step would only ask for more reasoning than the model needs.
- A test in automatic mode is a detection too, and its result is recorded the
  same way. In automatic mode, editing the model ID of a saved model saves the
  edit first, which drops the old step, then detects the new model once the
  field is left. Clearing the field goes back to the model the entry names by
  itself.
- Models added before this existed are not detected in bulk. Their step is
  found by a test in automatic mode or by the first polish.

### Known limits

- A recorded step only ever moves down. Any 400/422 in automatic mode counts as
  a refusal, so an unrelated 400 followed by a lucky "low" is remembered, and
  so is a step that now asks for more reasoning than the model needs (a
  provider that learned to switch reasoning off, or a catalog answer that was
  too high). A test in automatic mode that finds "off" clears the recorded
  step; reset does not when there is no manual tier. To probe again from "off",
  pick a tier and return to automatic.
- A model that accepts "off" and keeps thinking is not detected.
- A manual tier is sent only where the dialect has it. On `siliconflow` a tier
  above off goes out as "on", on `anthropic` as nothing, and the provider
  decides the strength. The field shows the tier that was picked; the test
  message says what was sent instead.
- The recorded step does not know the endpoint. A URL edited by hand keeps the
  old step until the provider refuses it; a URL changed in settings drops that
  provider's recorded steps.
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
| A provider gains or loses a tier or an "on" form | `automatic_chain`, `ReasoningStep::is_sent` and `as_sent`, `automatic_chain_only_offers_what_the_provider_can_express` |
| Another provider gets a built-in dialect | `LLM_PROVIDERS`, `provider_config`, the two rows above |
| The limits | `LLM_REQUEST_TIMEOUT`, `LLM_TOTAL_BUDGET`, `LLM_TEST_BUDGET`, `LLM_MAX_REQUESTS` |
| A provider starts or stops taking a sampling parameter | The end of `build_request_body`, and `REFUSED_PARAMS` in `web/src/settings/components/models/ModelConfigModal.tsx` |
| How the settings page reads the catalog | `catalogAutoStep` in `web/src/settings/lib/providers.ts` |
| When the settings page detects a step | `LlmModelConfigModal` in `web/src/settings/components/models/ModelConfigModal.tsx`; the ten-second cap is `DETECTION_TIMEOUT_MS` in `ModelTest.tsx` |
| What makes a recorded step stale, and what a save may carry | `preserve_auto_reasoning` in `config/providers.rs` |
| When a step is recorded, by a polish or by a detection | `remember_auto_reasoning` and `record_detected_step` in `config/manager.rs` |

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

The URL and the API key have two levels of configuration that merge at runtime:

```yaml
llm:
  provider: deepseek          # Active provider; unset means bytedance
  default_model: my-model     # Active model within it; unset means the first of its list
  url: "..."                  # Top-level fallback URL
  api_key: "..."              # Top-level fallback API key
  deepseek:                   # Provider-specific (takes priority)
    url: ""
    api_key: ""
    models:
      - id: my-model          # Requested as `id`; `model_id` overrides it
        params: { temperature: 0.3 }
```

**Resolution rule**: provider-specific field → top-level field → provider default.  
Empty strings count as "not set" and fall through to the next level.

Models are not layered: a provider's `models` list is the whole truth, removals
included, and the bundled registry holds no LLM presets. `openai_compatible` is
still read as the former name of the custom endpoint and of its section.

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

    alt LLM call failed, budget included
        LLM-->>SM: Failed(error)
        SM->>SM: Hold the text and show why, for a 5s decision window
        Note over SM: Main hotkey retries · Enter or the timeout pastes the raw text · ESC discards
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

If validation fails, the overlay shows the error in the interface language and
recording does not start.

### Hotword LLM Mode

Controls whether hotwords are appended to the LLM system prompt (useful when the ASR model doesn't support hotwords natively):

- `"auto"` — append only if ASR model lacks hotword support
- `"force"` — always append
- `"disabled"` — never append

## Adding a New Provider

1. **Add a provider config struct field** in `config/providers.rs` → `LlmConfig`:
   ```rust
   pub new_provider: Option<ProviderConfig>,
   ```

2. **Add defaults** in `llm.rs` → `get_provider_defaults()`:
   ```rust
   "new_provider" => ProviderDefaults {
       default_url: "https://api.newprovider.com/v1",
   },
   ```

3. **Add config resolution** in `provider_config()`:
   ```rust
   "new_provider" => config.new_provider.as_ref(),
   ```

4. **Add the provider to `LLM_PROVIDERS`** and give it a reasoning dialect:
   a row in `apply_reasoning` (how it spells "off" and a tier), its steps in
   `automatic_chain`, and what it cannot express in `ReasoningStep::is_sent`
   (and what it sends instead in `as_sent`).
   The table-driven tests fail until the rows agree.

5. **Add auth logic** in `send_request()` if the provider uses non-standard authentication.

6. **Registry data**: add a provider entry to the repository-root
   `registry.json` — bundled data with no user copy. Its `credentials.llm`
   fields decide what the settings page asks for, and `default_llm_url` is
   shown as the URL placeholder. Preset LLM models are optional; no bundled
   provider has any, so models come from the user's list. Only a provider with
   non-standard auth needs code (step 5).
