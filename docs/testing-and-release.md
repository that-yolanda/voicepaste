# Testing & Release

## Test Strategy

Run desktop commands from the repository root. `pnpm test` runs Vitest followed
by Rust unit tests. Use the smallest relevant suite while working.

| Change | Check |
| --- | --- |
| Rust logic | Inline tests in the affected module. Run `cargo test --manifest-path src-tauri/Cargo.toml` with an optional test filter |
| Desktop frontend | `npx vitest run` with an optional path under `web/tests/` |
| Cross-module behavior | Run the [relevant integration tests](#integration-tests) with their models or credentials |
| Website | Follow the [website checks](../website/AGENTS.md) |
| Documentation | Check relative links, heading anchors, commands and `git diff --check` |
| Desktop code review | Run `pnpm lint:ci` and `pnpm test` |
| Release | Run all unit and integration suites, including `pnpm test:asr` and `pnpm test:llm` |

### Product Verification

Exercise the main user flow of each complete feature in the running product.

- **Desktop** — Use Computer Use with `pnpm dev`. For settings changes, reopen
  the affected view and confirm the saved behavior.
- **Recording and paste** — Focus an editable field in another app, start
  recording with the configured shortcut, dictate a known phrase and finish.
  Verify the text in the destination. For clipboard changes, check both
  [retention modes](frontend-ipc.md#paste-mechanism) and try copying new text
  during the macOS restore delay.
- **Website** — Use Browser Use on the running site. Follow the affected
  navigation or interaction and check the result in each affected locale.

Report the platform, actions and observed results. Name any skipped checks and
explain why. A mocked WebView test covers UI behavior only.

## Configuration upgrades

### Release preparation

1. Identify the previous stable desktop release tag and the exact candidate revision.
   Compare the persisted files, defaults and code that reads and writes them. Include
   settings, user models, prompts, hotwords, history and statistics. Use
   `git show <tag>:<path>` for historical bundled files.
2. Once the candidate format is settled, update the migration and its regression tests
   for each incompatible change. Version each affected format independently. Keep
   supported multi-step upgrades working. Compatible additions with safe defaults can
   keep the same format version.
3. Use temporary directories and synthetic credentials. Keep a minimal sanitized sample
   per distinct format or regression when needed. Reuse it across tags and generate
   alternate representations at test time. Local development drafts use disposable data.
4. For every release, use the previous stable app to populate an isolated profile.
   Add a custom model, change settings, select models and save a prompt and hotword.
   Open that profile with the candidate. Verify effective settings, selections, model
   order, credentials and user content. Test recognition and polishing with local or
   test services, save an edit, then restart and verify it persists without duplicate imports.
   Also start the candidate with an empty profile.
5. Run the migration tests below and the desktop suite. For changed migrations, test
   backups, failed writes and retries. Record the baseline tag, candidate revision,
   platforms and results before tagging. Rebuild and repeat affected checks after fixes.

### Current migration behavior

`migration::run` runs before config loading and starts with
`check_current_format`, which never writes a file:

- An existing `config.yaml` that cannot be read, does not parse, has no
  `config_version`, or has a version other than 2 stops startup and leaves the
  data directory untouched.
- A missing `config.yaml` next to a leftover `{app_data_dir}/registry.json`
  stops startup instead of treating the directory as a fresh install.
- A fresh directory carrying the legacy Electron import marker also stops
  startup instead of importing old data.

This keeps format 0, format 1 and Electron-era data from being silently
rewritten or mistaken for a new profile while the format 2 conversion is not yet
released. The older conversion helpers (`run_legacy`, `upgrade_to_format_1`,
`migrate_custom_asr_models`) remain after the guard and are no-ops for format 2
and new directories. The Electron import marker (`.migration_state`) remains
independent of `config_version`.

Retest both upgrade paths on a release build before publishing, once the format
1 → 2 conversion lands:

- A data directory from the previous stable release. After the first launch the
  converted config is format 2, providers and models keep their order and
  explicit empty values, selections point at `{provider, model_id}`, and the
  original file is preserved as a backup outside commits and diagnostics.
- An empty data directory. After the first launch it holds no `registry.json`.

Validate changes with `cargo test --manifest-path src-tauri/Cargo.toml migration::`.
Tests use temporary data directories; do not run migrations against personal data
as part of routine verification.

### Format 1 → 2 conversion (YO-15)

Not part of the development format-2 work; YO-15 owns the release conversion,
legacy key merging, historical fixtures, snapshots and release scripts. Points
to cover:

- Convert `audio.provider` + `audio.models` + per-model `audio.<id>` blocks into
  `providers.<provider>.asr.models[]` entries: `params` from per-model settings,
  `request_model` from OpenRouter `model` slugs and catalog defaults where
  needed, dropping old visibility lists.
- Move `audio.credentials.<provider>` fields to their declared scopes:
  shared fields (Qwen API key, OpenRouter URL/key) to `providers.<id>.credentials`
  and independent fields to `providers.<id>.asr.credentials`; merge legacy single
  keys only when a provider has no scoped value. Never keep two keys for one
  scope.
- Convert `audio.custom_models` and user-added OpenRouter catalog entries into
  `providers.openrouter.asr.models[]` with `request_model` and derived ids, and
  migrate old data-directory `registry.json` copies into those entries.
- Convert `llm.provider` / `llm.default_model` / `llm.url` / `llm.api_key` and
  provider sections into `providers.<id>.llm.models[]` (`model_id` →
  `request_model`, `{models}` lists, scoped `llm.credentials`) and
  `active.llm`; map `openai_compatible` to `custom_openai`.
- Convert `model_providers.added` into `providers` keys and shared credentials
  into `providers.<id>.credentials`, keeping only provider ids the registry
  knows and clearing dangling selections to `null`.
- Fold legacy Qwen smoothing keys into `enable_ddc`; preserve explicit empty
  values and model order; reject unknown credential keys with a clear backup
  policy instead of silently dropping user data.
- Write a format 2 example profile with synthetic credentials, keep a minimal
  sanitized format 1 fixture and test the conversion, saved-file reload, rollback
  behavior and startup guard before tagging.

## Rust Test Conventions

### Unit Tests

Follow the Rust standard: unit tests live **inline** at the bottom of each source file.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_specific_behavior() {
        let result = function_under_test(input);
        assert_eq!(result, expected);
    }
}
```

**Conventions:**
- Pure logic functions (parsers, validators, serializers) **must** have unit tests
- File I/O tests use `tempfile::tempdir()` for isolation (auto-cleanup)
- HTTP tests use `wiremock` to start a mock server
- Complex types should include round-trip serialization checks
- No `#[allow(dead_code)]` or `#[allow(unused_imports)]` in production code — delete dead code instead

### Integration Tests

Located in `src-tauri/src/tests/` with opt-in Cargo features:

```toml
[features]
default = []
asr-integration = []   # enables ASR integration tests
llm-integration = []   # enables LLM integration tests
```

- Access internal APIs via `use crate::...` (part of the library crate)
- Test audio fixtures live in `src-tauri/src/tests/fixtures/`
- ASR models are read from the app data directory — tests never download models
- LLM tests read API keys from environment variables

### Model Test Speech

[test-speech.pcm](../assets/model-test/test-speech.pcm) is a fixed synthetic
sample generated locally with macOS speech synthesis (`say`), then converted
with FFmpeg. It contains no user recording. The app embeds it at compile time
and never needs speech synthesis or microphone access to run a model test.

Transcript:

> 你好。
> Hello.

Format: 16 kHz, mono, signed 16-bit little-endian PCM without a header,
1.0350625 seconds, including 0.2 seconds of trailing silence.

Tests require a nonempty final transcription, not an exact transcript match.
This checks basic operation; it does not measure accuracy or language coverage.

## Frontend Test Conventions

Tests live under `web/tests/`, organized by module:

```
web/tests/
├── bridge/       # IPC wrappers (overlay, settings)
├── components/   # React components and pages
├── i18n/         # error rendering
├── lib/          # pure functions (format, hotkey, hotwords, providers, …)
└── overlay/      # the Windows overlay app
```

**Conventions:**
- Vitest + jsdom for DOM environment
- Mock `window.__TAURI__` via test helpers
- Prioritize testing pure logic functions over side-effect-heavy code
- Mock helpers live alongside test files

## Build Pipeline

See [development commands](development.md#quick-start) for local builds.

### Production Build

Run the [pack script](../scripts/pack.ts) with `pnpm run pack`. It loads `.env`
and builds only the requested targets compatible with the host.

| Option | Effect |
| --- | --- |
| `-p apple_aarch64,apple_x64` | Build both macOS architectures on macOS |
| `-p win_x64` | Build Windows x64 on Windows |
| `-s` | Enable signing and macOS notarization |
| `-b` | Select `latest-beta.json` for updater metadata. Set the prerelease version in `package.json` |
| `-g` | Regenerate the updater manifest from existing artifacts in `dist/` without rebuilding |

### Version Management

Set the version in the root `package.json`. Before building, the script syncs
it to `src-tauri/Cargo.toml`, which supplies the version to Tauri.

### Pack Script Flow

Each host collects its own artifacts into `dist/`. With an updater signing key,
the script also generates a manifest for available signed artifacts. Combine
the platform artifacts in one `dist/` directory and regenerate the manifest
with `pnpm run pack -g` (add `-b` for beta). Verify every target before upload.

### Code Signing & Notarization (macOS)

`validateSigningEnv` checks `TAURI_SIGNING_PRIVATE_KEY` for signed builds.
For macOS, it also checks `APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID`.
The signing identity comes from `APPLE_SIGNING_IDENTITY` with `CSC_NAME` as a
fallback. Keep signing values and local environment files private.

## Update System

VoicePaste uses `tauri-plugin-updater` with GitHub Releases as the update endpoint.

### Update Channels

[updater.rs](../src-tauri/src/updater.rs) selects one manifest using
`app.beta_updates`. Both manifest URLs use `/releases/latest/download/`,
which resolves to the latest stable release.

| Channel | Manifest on the stable release | Platform entries point to |
| --- | --- | --- |
| Stable | `latest.json` | Stable release assets |
| Beta | `latest-beta.json` | Assets on the beta prerelease |

Mark beta releases as prereleases so stable clients continue to find the
stable release. When publishing a beta, update `latest-beta.json` on the
current stable release after the prerelease assets are available.

### Release Workflow

Follow the [project release skill](../.claude/skills/github-release/SKILL.md)
for release notes, artifact checks and upload order. Obtain explicit user
confirmation before pushing, publishing or uploading artifacts.
