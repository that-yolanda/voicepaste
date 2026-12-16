# ASR Engine System

## Trait System

[asr/mod.rs](../src-tauri/src/asr/mod.rs) defines the interface between engines
and the [recording pipeline](architecture.md#recording-data-flow).

- `AsrEngine::create_session` accepts active hotwords and returns a session and event receiver.
- `AsrSession` exposes readiness, accepts 16 kHz mono f32 PCM through `append_audio`,
  and returns the transcript or an `AppError` through `commit_and_await_final`.
  Call `close` to release resources.
- `AsrEvent` reports opening, warnings, final and partial text, errors and closure.
  The `fatal` flag tells the recording layer when reconnecting cannot help.

## Engine Dispatch Flow

`create_engine_session` reads `active.asr` (`{provider, model_id}`) and resolves
it through `config::resolve` against the
[combined registry](configuration.md#modelregistry-registryjson). An unselected,
missing or unknown model returns an error. The catalog entry's `engine` selects
the implementation; provider credentials and model params come from the
resolved model, not from per-engine config lookups.

| Engine | Session setup |
| --- | --- |
| `volcengine` | Build Doubao connection, audio and request settings from the resolved model |
| `elevenlabs` | Resolve the selected Scribe settings and its catalog `request_model` |
| `qwen-asr` | Pass the resolved request model and settings to the Qwen engine |
| `openrouter` | Collect audio for a single request using the entry's `request_model` slug and show a recording hint |
| `sherpa-onnx` | Use the local model architecture, streaming capability and simulation setting to select a worker |

See [configuration precedence](configuration.md#default-value-resolution) for
provider credentials and [local recognition](#sherpa-onnx-architecture) for
streaming, voice activity detection and punctuation.

## ElevenLabs WebSocket ASR

`elevenlabs.rs` implements ElevenLabs realtime STT (Scribe v2 Realtime and Scribe v3 Live) behind the shared `AsrEngine` / `AsrSession` traits. Both registry entries (`elevenlabs-realtime`, `elevenlabs-scribe-v3-live`) use `engine: "elevenlabs"` and share one implementation; the catalog `request_model` (`scribe_v2_realtime` / `scribe_v3_live`, overridable by the entry's `request_model`) selects the endpoint model id.

- Connects to the realtime WebSocket API with `model_id` from the resolved request model and the user's `xi-api-key` header from the provider's declared ASR credentials.
- Sends 16 kHz mono PCM as base64 in JSON `input_audio_chunk` messages.
- Combines `partial_transcript` previews with confirmed `committed_transcript` segments. Optional transcript edits are matched to their original confirmed segments.
- Supports `manual`, `vad`, and `turn_prediction` (Scribe v3 Live only) commit strategies; the v3 entry defaults to `turn_prediction` while v2 defaults to `vad`. `vad` and `turn_prediction` both take the automatic tail-commit path on stop and receive VAD tuning params, since turn prediction retains VAD as a silence-based fallback. Finalization waits for confirmed text before completing the session.
- Passes enabled hotwords as keyterms only when `enable_keyterms` is on. Language, background-audio filtering, disfluency cleanup, and transcript editing are configured per model.

See the [setup guide](https://voicepaste.dev/en/docs/api/elevenlabs) and [official realtime API reference](https://elevenlabs.io/docs/api-reference/speech-to-text/v-1-speech-to-text-realtime).

## Doubao WebSocket ASR

ByteDance's proprietary streaming ASR over WebSocket with a custom binary framing protocol.

The connection URL is the provider's base address from
`providers.bytedance.asr.credentials.url` (or its catalog default) followed by
the recognition mode in the model entry's `params.recognition_mode` (catalog
default `bigmodel_async`; `bigmodel_nostream` selects sentence recognition). A
base that already ends with a mode is refused.

### Binary Protocol

```
┌──────────────────────────────────────────────────────┐
│                    Frame Structure                     │
├──────────┬──────────┬──────────┬──────────┬──────────┤
│ Byte 0   │ Byte 1   │ Byte 2   │ Byte 3   │ Bytes 4+ │
├──────────┼──────────┼──────────┼──────────┼──────────┤
│ Protocol │ Msg Type │ Serializ │ Reserved │ Payload  │
│ Version  │ + Flags  │ + Compr  │ (0x00)   │          │
│ (0x11)   │ (4:4)    │ (4:4)    │          │          │
└──────────┴──────────┴──────────┴──────────┴──────────┘

Message Types:
  0x01 — Full client request (JSON, gzip-compressed)
  0x02 — Audio-only request (raw PCM, no compression)
  0x09 — Server acknowledgement
  0x0F — Server error

Flags (for audio frames):
  0x00 — Normal audio
  0x02 — Last audio frame (end of stream)
```

### Connection Lifecycle

```
Client                                    Server
  │                                          │
  │── WS Connect (with auth headers) ──────▶│
  │   X-Api-App-Key, X-Api-Access-Key,       │
  │   X-Api-Resource-Id, X-Api-Connect-Id    │
  │                                          │
  │── Full Client Request (0x01) ──────────▶│
  │   { audio: {...}, request: {...},        │
  │     context_hotwords: [...] }            │
  │                                gzip      │
  │                                          │
  │◀── Server Ack (0x09) ──────────────────│
  │                                          │
  │── Audio Frame (0x02) ─────────────────▶│
  │── Audio Frame (0x02) ─────────────────▶│
  │── ...                                    │
  │                                          │
  │◀── Result Frame ───────────────────────│
  │   { utterances: [{ text, is_final }] }   │
  │                                gzip      │
  │                                          │
  │── Last Audio (0x02, flag=0x02) ───────▶│
  │                                          │
  │◀── Final Result ───────────────────────│
  │                                          │
  │── WS Close ────────────────────────────▶│
```

### Audio Encoding

Frontend sends Int16 PCM via base64 → Rust decodes → converts to f32 → `DoubaoSession.append_audio()` converts back to i16 → frames as binary WebSocket message.

## sherpa-onnx Architecture

Local ASR using sherpa-onnx library. Three execution modes:

```mermaid
graph TD
    subgraph "SherpaOnnxEngine::create_session"
        E[Engine] --> R[Load bundled registry + entry]
        R --> V[Create VadProcessor from Silero VAD]
        V --> D{streaming?}
    end

    subgraph "Online (streaming transducer)"
        D -->|true| O1[build_online_recognizer]
        O1 --> O2[create_stream]
        O2 --> O3[spawn_online_worker]
        O3 --> O4[Thread: VAD → accept samples → decode → emit]
    end

    subgraph "Simulated Streaming"
        D -->|false + stream_simulate| S1[build offline recognizer]
        S1 --> S2[spawn_simulated_streaming_worker]
        S2 --> S3[Thread: VAD segments + interim decoding every 200ms]
    end

    subgraph "Offline (batch)"
        D -->|false| F1[build offline recognizer]
        F1 --> F2[spawn_offline_worker]
        F2 --> F3[Thread: VAD segments → decode each → accumulate]
    end

    O3 --> P[Optional: PunctuationProcessor]
    S2 --> P
    F2 --> P
```

### Supported Architectures

| Architecture | Model | Streaming | Hotwords | Punctuation | ITN |
|-------------|-------|-----------|----------|-------------|-----|
| `transducer` | Zipformer | Native | `hotwords_buf` (in-memory) | Built-in | Yes |
| `sense_voice` | SenseVoice | No | No | External | Yes |
| `funasr_nano` | FunASR-Nano | No | Comma-separated in config | External | Yes |
| `qwen3_asr` | Qwen3-ASR | No | Comma-separated in config | External | Yes |

### Online Mode (Zipformer)

Audio flows through VAD first. While VAD detects speech but hasn't produced a complete segment, raw audio is fed directly to the streaming recognizer for real-time partial results. When VAD produces a complete segment, it's processed in fixed chunk sizes (`streaming_chunk_size`, default 3200 samples).

Hotwords are validated against the model's tokens.txt (OOV filtering for cjkchar / bpe modeling units), then loaded into an in-memory `hotwords_buf`. After recognition, `restore_hotword_case` maps normalized output back to the user's original casing.

### Simulated Streaming Mode

For offline models when `stream_simulate: true`. The worker:
1. Runs VAD on incoming audio
2. Decodes completed VAD segments (same as offline)
3. Every ~200ms during active speech, decodes the entire buffer for interim results → emits as `partial_text`
4. When VAD confirms a segment, moves it to `final_text` and resets the interim buffer

### Offline Mode

Pure batch mode. VAD segments speech → each segment decoded independently → text accumulated. No partial results during speech.

## VAD (Voice Activity Detection)

All sherpa-onnx models use Silero VAD via `vad.rs`.

```
Audio Stream (16kHz f32)
        │
        ▼
┌───────────────────┐
│   VadProcessor     │
│   Window: 512      │
│   samples          │
└───────┬───────────┘
        │ detects speech segments
        ▼
┌───────────────────┐
│ Vec<Vec<f32>>     │
│ (speech segments) │
└───────────────────┘
```

Configurable parameters (resolved from shared recognition settings, including
`audio.asr_defaults.vad`):
- `threshold` — speech probability threshold
- `min_silence_duration` — silence before segment boundary
- `min_speech_duration` — minimum speech to consider a segment
- `max_speech_duration` — maximum segment before forced split
- `num_threads` / `provider` — ONNX runtime config

## Punctuation Restoration

Uses a CT-Transformer model via sherpa-onnx. Applied after the ASR model produces final text.

**When it activates:**
- `punctuation_mode: "force"` → always use external punctuation
- `punctuation_mode: "auto"` → use only if ASR model lacks built-in punctuation
- `punctuation_mode: "disabled"` → never use

Punctuation is applied during `commit_and_await_final` — the final accumulated text is run through the punctuation model before being returned.

## Adding a New ASR Model

### For a new sherpa-onnx model architecture:

1. **Add registry entry** in the repository-root `registry.json` (its shape is described by `schemas/registry.schema.json`). The registry is bundled data with no user copy: adding the entry is all it takes for every install to see the model.
   ```json
   {
     "id": "my-model",
     "type": "offline",
     "category": "asr",
     "engine": "sherpa-onnx",
     "name": "My Model",
     "description": "...",
     "capabilities": { "streaming": false, "hotwords": false, "punctuation": false, "itn": false },
     "languages": ["zh", "en"],
     "architecture": "my_arch",
     "download_url": "https://...",
     "file_size": 100,
     "mem_size": 200,
     "model_files": { "model": "model.onnx", "tokens": "tokens.txt" },
     "default_config": { "num_threads": 4 }
   }
   ```

2. **Create a builder module** in `asr/sherpa_onnx/my_model.rs`:
   ```rust
   pub fn build_my_model_recognizer(
       model_dir: &Path,
       entry: &ModelEntry,
       num_threads: u32,
       config: &serde_json::Value,
       hotwords: Option<&str>,
   ) -> Result<OfflineRecognizer, String> {
       // Build OfflineRecognizerConfig from model_files, config, hotwords
       // Call sherpa_onnx::offline_recognizer_new(config)
   }
   ```

3. **Add the architecture dispatch** in `asr/sherpa_onnx/mod.rs` in the `create_session` match arms.

4. **Provide model download** — upload the ONNX model files and update `download_url`.

### For a new cloud ASR provider

1. Implement `AsrEngine` and `AsrSession` under `src-tauri/src/asr/`.
2. Define the provider, its declared credential scopes (`shared`, `asr`, `llm`)
   with optional field defaults, and the model entry (including `request_model`
   when it differs from the entry id) in `registry.json`.
3. Dispatch the engine in `asr/mod.rs` through `create_engine_session`.
   Read settings from the [resolved model](configuration.md#default-value-resolution)
   and report field errors with their bare key so `ResolvedModel::locate` can
   point at the config path.
4. Verify the model test and recording paths, including finalization and error handling.
