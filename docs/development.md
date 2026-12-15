# Development

## Quick Start

```bash
pnpm install
pnpm dev                # Run the full Tauri app
pnpm dev:web            # Run only the Vite dev server (frontend hot-reload)
```

## Build & Utilities

```bash
pnpm build:web          # Build frontend only (Vite → web/dist)
pnpm pack               # Build distributable packages
pnpm pack -s            # Build with macOS code signing and notarization
pnpm pack -p apple_aarch64          # macOS ARM64 only
pnpm pack -s -p apple_aarch64,win_x64  # Signed, specific platforms
pnpm clean              # Remove build artifacts and caches
```

Pack platform keys: `apple_aarch64`, `apple_x64`, `win_x64`.

## Lint & Format

```bash
pnpm lint               # Full-stack: biome lint + cargo clippy
pnpm format             # Full-stack: biome check --write + cargo fmt
pnpm check              # Full-stack: format + cargo clippy
pnpm lint:ci            # CI strict mode (read-only)
```

## Module Index

| Module | Document | Summary |
|--------|----------|---------|
| Architecture & State Machine | [architecture.md](architecture.md) | High-level architecture, recording state machine, data flow, window management |
| ASR Engine System | [asr-engine.md](asr-engine.md) | Trait design, Doubao and ElevenLabs WebSocket integrations, sherpa-onnx architecture, VAD, adding models |
| Frontend & IPC | [frontend-ipc.md](frontend-ipc.md) | React component tree, IPC bridge, event system, audio capture, overlay window, paste |
| Configuration System | [configuration.md](configuration.md) | ConfigManager, config.yaml structure, model registry, hotwords, prompts |
| LLM Text Polishing | [llm-integration.md](llm-integration.md) | Provider system (9 providers plus custom OpenAI-compatible endpoints), reasoning strategy, configuration layering, polishing flow |
| Global Hotkey | [hotkey-system.md](hotkey-system.md) | keytap integration, toggle/hold modes, per-prompt hotkeys, frontend recording |
| Testing & Release | [testing-and-release.md](testing-and-release.md) | Test strategy, conventions, build pipeline, signing, update channels, release workflow |

## Project Structure

```text
voicepaste/
├── assets/              # Source resource files (icons, sounds, tray icons)
├── scripts/             # Build and utility scripts (TypeScript)
│   ├── pack.ts          #   Main packaging script (-s, -p flags)
│   ├── clean.ts         #   Artifact cleanup
│   ├── prepare-assets.ts #  Pre-build asset generation (icons, tray)
│   └── validate-json.ts #   Schema validation for JSON configs
├── src-tauri/           # Rust backend (Tauri v2)
│   ├── src/
│   │   ├── lib.rs       #   App entry: plugin/tray/overlay setup + hotkey wiring
│   │   ├── recording/   #   Recording state machine & session (mod/session/capture/finalize/lifecycle/retry/history/cue/wav)
│   │   ├── hotkey/      #   Global hotkey parsing & keytap listener (mod/label/listener/matcher/parse/recorder)
│   │   ├── asr/         #   ASR engine implementations
│   │   │   ├── mod.rs               #   AsrEngine / AsrSession / AsrEvent traits
│   │   │   ├── doubao.rs            #   Doubao streaming ASR (WebSocket binary protocol)
│   │   │   ├── elevenlabs.rs        #   ElevenLabs — Scribe v2 Realtime (WebSocket JSON)
│   │   │   └── sherpa_onnx/         #   Local ASR (sherpa-onnx)
│   │   │       ├── mod.rs           #     SherpaOnnxEngine entry point + shared helpers
│   │   │       ├── online.rs        #     Streaming transducer + hotwords
│   │   │       ├── offline.rs       #     Offline common flow + VAD segmentation
│   │   │       ├── simulated_streaming.rs  #     Simulated streaming for offline models
│   │   │       ├── sense_voice.rs   #     SenseVoice model config builder
│   │   │       ├── funasr_nano.rs   #     FunASR-Nano model config + hotwords
│   │   │       ├── qwen3_asr.rs     #     Qwen3-ASR model config builder
│   │   │       ├── punct.rs         #     Punctuation restoration
│   │   │       └── vad.rs           #     Silero VAD processor
│   │   ├── hotword.rs   #   Hotword manager + restore_hotword_case (all engines)
│   │   ├── paste.rs     #   Clipboard write + simulated paste
│   │   ├── sound.rs     #   Sound playback (rodio)
│   │   ├── config.rs    #   Config loading, prompts & YAML handling
│   │   ├── migration.rs #   One-time migrations: 1.x → 2.x config schema, old registry copy
│   │   ├── platform.rs  #   macOS Dock visibility + app activation + settings window
│   │   ├── commands.rs  #   Tauri IPC command handlers
│   │   ├── updater.rs   #   Auto-update check & download/install
│   │   ├── llm.rs       #   LLM text polishing integration
│   │   ├── logger.rs    #   File logging
│   │   ├── stats.rs     #   Usage statistics & heatmap data
│   │   ├── app_state.rs #   Shared application state
│   │   ├── model.rs     #   Model registry
│   │   ├── overlay/     #   Overlay renderer (mod.rs / shared.rs / macos.rs)
│   │   └── tests/       #   Integration tests (Cargo feature gated)
│   ├── icons/           #   App & tray icons (generated by `tauri icon`)
│   ├── capabilities/    #   Tauri permission capabilities
│   ├── Cargo.toml       #   Rust dependencies
│   └── tauri.conf.json  #   Tauri configuration
├── web/                 # Frontend (React + TypeScript + Vite + Tailwind)
│   ├── index.html       #   Floating overlay window entry (Windows only)
│   ├── settings.html    #   Settings page entry
│   ├── src/
│   │   ├── overlay/     #     Overlay React app (index.tsx + state/layout hooks)
│   │   ├── settings/    #     Settings React app (components/, pages/, lib/, types/)
│   │   └── styles/      #     Shared CSS (app.css)
│   └── tests/           #   Frontend unit tests (Vitest, by area: bridge/ components/ i18n/ lib/ overlay/)
├── schemas/             #   JSON Schema files (hotwords, prompts, registry)
├── registry.json        #   Bundled model registry (shipped as is, never copied to the app data directory)
├── docs/                #   Documentation
├── build/               #   Intermediate build artifacts (gitignored)
├── dist/                #   Final distribution artifacts (gitignored)
├── config.yaml          #   Local runtime config (gitignored, uses real credentials)
├── config.yaml.example  #   Shipped default config template (empty credentials)
└── package.json
```

## Tech Stack

- **Frontend**: React 19, TypeScript, Vite, Tailwind CSS 4
- **Backend**: Tauri v2 (Rust)
- **ASR**: ByteDance Doubao streaming ASR over WebSocket (gzip-compressed binary framing), ElevenLabs — Scribe v2 Realtime over WebSocket JSON, plus sherpa-onnx local models (SenseVoice, Zipformer, FunASR-Nano, Qwen3-ASR)
- **Lint & Format**: Biome (TS/TSX/JSON/CSS), cargo fmt + clippy (Rust)
- **Testing**: Vitest (frontend), cargo test (Rust)
- **Paste**: AppleScript on macOS, PowerShell on Windows
- **Hotkey**: `keytap` crate for global hotkey registration
- **Auto-update**: `tauri-plugin-updater` via GitHub Releases

## System Requirements

- macOS 12+ / Windows 10+
- Rust (latest stable)
- pnpm

## Logging Conventions

All logging uses the `log` crate with custom macros defined in `src-tauri/src/logger.rs`.

### Module Prefixes

| Macro | Module | Used in |
|-------|--------|---------|
| `log_app!` | App | lib.rs (init, config) |
| `log_rec!` | Recording | recording/ (state machine, session) |
| `log_asr!` | ASR | asr/ (doubao.rs, sherpa_onnx/) |
| `log_audio!` | Audio | commands.rs (audio chunks) |
| `log_hotkey!` | Hotkey | hotkey/ |
| `log_events!` | Events | lib.rs (event forwarding) |
| `log_tray!` | Tray | lib.rs (tray menu) |
| `log_update!` | Update | updater.rs |

### Level Guidelines

- **ERROR**: Failures that break functionality (connection lost, config corrupt)
- **WARN**: Degraded behavior with fallback (LLM failed → raw text, chunk dropped)
- **INFO**: Key milestones only (state change, connection event, text received count)
- **DEBUG**: Verbose details for development (payloads, paths, preview text)
- ASR recognition text: **never at INFO**, use `log_rec!(debug, "preview: {:?}", truncated)`
- Do not use `eprintln!` / `println!` — use `log_*!` macros exclusively

### Log File Rotation

- Location: `{app_data_dir}/voicepaste.log`
- Max size: 300KB
- Rotation: gzip-compressed to `voicepaste.log.gz`, keeps only 1 backup
- Only INFO and above written to file
