# Frontend & IPC

## Frontend Architecture

Vite builds two desktop entries. Both use React and TypeScript.

| Window | Entry | Responsibilities |
| --- | --- | --- |
| Settings | [settings.html](../web/settings.html) → [settings/index.tsx](../web/src/settings/index.tsx) | Navigation, configuration, model management and history |
| Windows overlay | [index.html](../web/index.html) → [overlay/index.tsx](../web/src/overlay/index.tsx) | Transcript, sound activity, hints and retry shortcuts |

[SettingsProvider](../web/src/settings/SettingsProvider.tsx) coordinates the
[configuration save flow](configuration.md#configuration-flow).
The macOS overlay renders directly in AppKit.

## IPC Bridge Design

Use the typed [settings bridge](../web/src/settings/bridge.ts) and
[overlay bridge](../web/src/overlay/bridge.ts) for requests and subscriptions.
Register new Rust commands in [lib.rs](../src-tauri/src/lib.rs) and check their
argument names against the frontend wrappers.

| Window | Request examples | Events |
| --- | --- | --- |
| Settings | `getData` → `get_settings_data`, `saveConfigObject` → `save_config_object` | `settings:event`, `model:download:progress`, `update:progress` |
| Windows overlay | `getOverlayLayoutMetrics` → `get_overlay_layout_metrics`, `completeOverlayHide` → `complete_overlay_hide` | `overlay:event` |

### Errors and Localization

[errors.rs](../src-tauri/src/errors.rs) defines `AppError`. Send a stable dotted
`code` and interpolation `params` across IPC. Treat `detail` as sensitive because
provider responses can contain transcripts. Exclude it from logs and history.

- Add each error under `errors` in [en.json](../web/src/locales/en.json) and
  [zh-CN.json](../web/src/locales/zh-CN.json). Put interface labels under `ui`.
- Render errors with [errText](../web/src/i18n/errText.ts), which also accepts
  legacy string errors. Keep codes that older history entries can reference.
- Match the localized headlines in `AppErrorCode::render_headline` for the
  native macOS overlay. Run the locale coverage tests in `errors.rs`.

The backend resolves `app.language` (`auto`, `zh-CN` or `en`) at startup and on
save. A language change rebuilds the tray and updates the overlay through
the `appearance` event.

## Audio Capture Pipeline

[capture.rs](../src-tauri/src/recording/capture.rs) uses cpal to capture device
audio, downmix it to mono and resample it to 16 kHz. The [recording pipeline](architecture.md#recording-data-flow)
feeds PCM to ASR. The overlay animates its waveform from the `audio:level`
sound-activity flag carried by `overlay:event`.

## Overlay Window

The overlay stays above other windows and normally lets clicks pass through.
Both renderers use [LayoutMetrics](../src-tauri/src/overlay/shared.rs) for sizing.

- [macOS](../src-tauri/src/overlay/macos.rs) paints the pill in a native AppKit
  window. It supports Liquid Glass and a traditional material fallback.
- [Windows](../web/src/overlay/) uses a React WebView. It requests metrics via
  `get_overlay_layout_metrics` and displays transcript updates and retry shortcuts.

## Paste Mechanism

[paste_text](../src-tauri/src/paste/mod.rs) writes the result and simulates paste
in the focused field. With `app.keep_clipboard` enabled, the transcript stays
on the clipboard. With it disabled, VoicePaste attempts to restore the previous
text if it could read one. Restoration covers text only.

### macOS

[The native clipboard handler](../src-tauri/src/paste/macos.rs) writes to
`NSPasteboard`. AppleScript sends Command+V through System Events.

After a successful keystroke, restoration waits one second for the destination
to read the text. A failed keystroke triggers immediate restoration. Both paths
check the pasteboard change count to protect anything copied in the meantime.
Consecutive dictations share the original text while a restore is pending.
Only the latest matching write can restore it.

### Windows

The Tauri clipboard plugin reads and writes text. PowerShell sends Ctrl+V
through `SendKeys`. Once the simulation returns, the backend writes back any
saved text.

## Sound Playback

[cue.rs](../src-tauri/src/recording/cue.rs) resolves the configured start and end
sounds. [sound.rs](../src-tauri/src/sound.rs) plays them through `rodio`.
