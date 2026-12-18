# Development

## Quick Start

Install Node.js 22, pnpm 10 and stable Rust. Run desktop commands from the repository root.

```bash
pnpm install
pnpm dev                  # Desktop app with native recording and paste
pnpm dev:web              # Vite frontend only
```

`pnpm dev` runs as `com.yolanda.voicepaste.dev`, so its data, logs and autostart entry
live apart from an installed release (macOS:
`~/Library/Application Support/com.yolanda.voicepaste.dev`, Windows:
`%APPDATA%\com.yolanda.voicepaste.dev`). Debug builds started without that identifier,
such as `cargo run` or a bare `cargo tauri dev`, refuse to start. They never import an
Electron 1.x installation or install updates. Delete the development directory to start
fresh.

For the bilingual website, follow [website/AGENTS.md](../website/AGENTS.md).
Run its commands inside `website/` or use `pnpm --dir website dev` from the root.
Install dependencies separately in each project using its own lockfile.

## Build & Utilities

| Command | Purpose |
| --- | --- |
| `pnpm build:web` | Build the desktop frontend into `web/dist` |
| `pnpm run pack` | Build installers for targets supported on this host. See [packaging options](testing-and-release.md#production-build) |
| `pnpm icon` | Prepare desktop assets |
| `pnpm clean` | Remove build artifacts and caches |

## Lint & Format

| Command | Effect |
| --- | --- |
| `pnpm lint:ci` | Check Biome, Rust formatting and Clippy with warnings treated as errors |
| `pnpm lint` | Run Biome lint and Clippy |
| `pnpm format` | Apply Biome fixes and Rust formatting |
| `pnpm check` | Apply the same fixes and formatting, then run Clippy |

## Tests

Run `pnpm test` for Vitest and Rust unit tests or `pnpm test:watch` for frontend watch mode.
Use `pnpm test:asr` and `pnpm test:llm` with the [required models or credentials](testing-and-release.md#integration-tests).

## Module Index

| Question | Guide |
| --- | --- |
| When can a user start speaking? | [Recording lifecycle](architecture.md#state-machine) |
| Which shortcut starts or finishes a recording? | [Hotkey matching](hotkey-system.md#matching-and-dispatch) |
| How does the selected model process audio? | [ASR engine selection](asr-engine.md#engine-dispatch-flow) |
| How does a prompt change the transcript? | [LLM processing](llm-integration.md#text-polishing-flow) |
| Which defaults and credentials apply? | [Configuration](configuration.md#default-value-resolution) |
| How do settings and overlays communicate with Rust? | [IPC bridge](frontend-ipc.md#ipc-bridge-design) |
| How do I verify a change or prepare a build? | [Testing and release](testing-and-release.md) |

## Project Structure

| Area | Entry points |
| --- | --- |
| Desktop startup, tray and IPC | [lib.rs](../src-tauri/src/lib.rs) and [commands.rs](../src-tauri/src/commands.rs) |
| Dictation | [hotkey/](../src-tauri/src/hotkey/), [recording/](../src-tauri/src/recording/), [asr/](../src-tauri/src/asr/), [llm.rs](../src-tauri/src/llm.rs) and [paste/](../src-tauri/src/paste/) |
| Desktop UI | [React settings](../web/src/settings/), [Windows overlay](../web/src/overlay/) and [native overlay and layout](../src-tauri/src/overlay/) |
| Defaults and migrations | [config.yaml.example](../config.yaml.example), [registry.json](../registry.json), [config/](../src-tauri/src/config/mod.rs) and [migration.rs](../src-tauri/src/migration.rs) |
| Packaging | [scripts/](../scripts/) and [assets/](../assets/). Build output goes to `build/` and `dist/` |
| Website | [Routes](../website/app/), [localized docs](../website/content/docs/) and [tests](../website/tests/) |

## Logging Conventions

All logging uses the `log` crate with custom macros defined in `src-tauri/src/logger.rs`.

### Module Prefixes

| Macro | Module | Used in |
|-------|--------|---------|
| `log_app!` | App | lib.rs (init, config) |
| `log_rec!` | Recording | recording/ (state machine, session) |
| `log_asr!` | ASR | asr/ (doubao.rs, sherpa_onnx/) |
| `log_audio!` | Audio | recording/capture.rs |
| `log_hotkey!` | Hotkey | hotkey/ |
| `log_events!` | Events | Event forwarding |
| `log_tray!` | Tray | lib.rs (tray menu) |
| `log_update!` | Update | updater.rs |
| `log_migration!` | Migration | migration.rs |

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
