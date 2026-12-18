# VoicePaste

VoicePaste is a lightweight, open-source voice input app for macOS and Windows.
Use a configurable global shortcut to dictate with local or cloud speech recognition (ASR).
VoicePaste can polish or translate the transcript before pasting it into the focused field.

- `src-tauri/` contains the Tauri v2 app and Rust backend. Start at [lib.rs](src-tauri/src/lib.rs).
- `web/` contains the React desktop [settings](web/src/settings/) and [Windows overlay](web/src/overlay/).
- `website/` is the independent bilingual Next.js site. Follow [its rules](website/AGENTS.md)
  and keep its dependencies and lockfile separate.

## Development

Use Node.js 22 and pnpm 10. Run desktop commands from the repository root.

- Install dependencies with `pnpm install`.
- Run `pnpm dev` for the desktop app or `pnpm dev:web` for the frontend alone.
- Run `pnpm lint:ci` for read-only checks and `pnpm test` for desktop unit tests.
- `pnpm check` and `pnpm format` rewrite files. Review the diff after using them.

## Documentation

Read the relevant sections before changing a subsystem.

| Task | Start here |
| --- | --- |
| Set up, build or locate code | [Development](docs/development.md#quick-start) · [Project structure](docs/development.md#project-structure) |
| Trace recording and window behavior | [State machine](docs/architecture.md#state-machine) · [Recording flow](docs/architecture.md#recording-data-flow) · [Window management](docs/architecture.md#window-management) |
| Change shortcuts or prompt bindings | [Hotkey modes](docs/hotkey-system.md#hotkey-modes) · [Per-prompt hotkeys](docs/hotkey-system.md#per-prompt-hotkeys) |
| Change speech recognition | [Engine selection](docs/asr-engine.md#engine-dispatch-flow) · [Add a model](docs/asr-engine.md#adding-a-new-asr-model) |
| Change polishing or translation | [Text processing](docs/llm-integration.md#text-polishing-flow) · [Reasoning](docs/llm-integration.md#reasoning-strategy) |
| Change settings or credentials | [Precedence](docs/configuration.md#default-value-resolution) · [Model ownership](docs/configuration.md#user-added-asr-models) |
| Change desktop UI or IPC | [Bridge](docs/frontend-ipc.md#ipc-bridge-design) · [Overlay](docs/frontend-ipc.md#overlay-window) · [Paste](docs/frontend-ipc.md#paste-mechanism) |
| Upgrade saved data | [Configuration upgrades](docs/testing-and-release.md#configuration-upgrades) |
| Test, package or release | [Tests](docs/testing-and-release.md#test-strategy) · [Builds](docs/testing-and-release.md#build-pipeline) · [Updates](docs/testing-and-release.md#update-channels) |

## Coding Guidelines

- Follow Biome for desktop TypeScript and rustfmt and Clippy for Rust. Write code comments in English.
- Resolve warnings, remove unused code and debug output, and avoid suppressing unused-code warnings in production.
- Keep credentials, signing keys, local configuration, recordings and user data out of commits.
  Use sanitized examples and preserve existing user data during upgrades.
- Maintain built-in models in `registry.json`. Store user-added ASR models in `config.yaml` under `providers.<id>.asr.models`.
- Use [project logging macros](docs/development.md#logging-conventions). Limit transcript previews to truncated DEBUG output.
- Return `AppError` codes and parameters from commands and overlay errors. Never log `detail` or save it in history.
- Keep [localized messages](docs/frontend-ipc.md#errors-and-localization) in sync across both locales
  and the native macOS overlay. Preserve error codes referenced by saved history.

## Configuration and Data Migration

- `pnpm dev` runs as `com.yolanda.voicepaste.dev` with its own data directory, logs and
  autostart entry. Debug builds started any other way refuse to start, and never import
  an Electron 1.x installation or install updates. Only release builds use real user data.
  Development data is disposable: delete it rather than migrate it when a format changes,
  and leave migration code for release preparation unless the user asks for it earlier.
- Version each persisted format independently of the app. Support upgrades from released
  formats and any distributed previews that must retain user data. Skip intermediate local drafts.
- Before tagging, compare the candidate with the previous stable release, update migrations
  for incompatible changes, and run the [upgrade checks](docs/testing-and-release.md#configuration-upgrades)
  even when formats are unchanged.
- Read bundled files from Git tags. Keep small, sanitized fixtures only for distinct formats
  or compatibility cases that the tagged files cannot reproduce.

## Testing and Verification

- Cover new pure logic with unit tests. Run relevant unit tests for small changes and
  relevant integration tests for changes spanning modules.
- Verify complete features in the running product. Use Computer Use for the desktop
  app and Browser Use for the website.
- For recording and paste changes, dictate in the desktop app and verify the actual
  text inserted into a focused input field. See [product checks](docs/testing-and-release.md#product-verification).
- Before desktop code review, run `pnpm lint:ci` and `pnpm test`. Fix failures and warnings.
- Report the platform, observed results and any skipped checks with reasons.

## Git and Release

- Write English Conventional Commit titles under 72 characters. Use a scope when helpful.
- Describe behavior and verification in pull requests. Link related issues and include screenshots for UI changes.
- Change the version only in `package.json`. The pack script syncs it to `src-tauri/Cargo.toml`.
- Follow the [release skill](.claude/skills/github-release/SKILL.md) for release work.
  Verify the version, documentation and complete artifact set before upload.
- Obtain explicit user confirmation before pushing, publishing or uploading artifacts.
