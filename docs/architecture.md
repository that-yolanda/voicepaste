# Architecture & State Machine

## High-Level Architecture

[lib.rs](../src-tauri/src/lib.rs) initializes Tauri, registers commands and connects
global shortcuts to the Rust recording pipeline. The backend owns microphone capture,
recognition, optional text processing and paste. The settings window and overlay
communicate with it through the [IPC bridge](frontend-ipc.md#ipc-bridge-design).

## State Machine

[AppState](../src-tauri/src/app_state.rs) tracks recording progress.
[lifecycle.rs](../src-tauri/src/recording/lifecycle.rs) coordinates startup,
stop and cancellation. The [hotkey matcher](hotkey-system.md#hotkey-modes)
decides which shortcut triggers each action.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Connecting : Start
    Connecting --> Recording : Microphone ready
    Connecting --> Idle : Warmup failed or cancelled
    Recording --> Finishing : Stop
    Recording --> Idle : Error or cancellation
    Finishing --> Idle : Completed, failed or cancelled
```

`Connecting` covers microphone warmup. The user can speak at the start cue,
even while a cloud service is still connecting. An error or retry prompt can
remain visible after the recording state returns to `Idle`.

## Recording Data Flow

```mermaid
sequenceDiagram
    participant H as Hotkey
    participant R as Recording
    participant M as Microphone
    participant A as ASR session
    participant O as Overlay
    participant L as LLM
    participant P as Paste
    H->>R: Start
    R->>M: Start capture and warm up
    R->>O: Enter Recording at the start cue
    R->>A: Connect in the background with active hotwords
    M->>R: Buffer audio until the session attaches
    A-->>R: Ready
    R->>A: Flush buffered audio in order
    loop While recording
        M->>R: Audio samples
        R->>A: Append audio
        A-->>R: Transcript updates when available
        R->>O: Transcript and sound activity
    end
    H->>R: Stop
    R->>M: Stop capture
    R->>A: Commit and await the final result
    A-->>R: Transcript
    opt Prompt selected
        R->>L: Process transcript
        L-->>R: Processed text
    end
    R->>P: Paste final text into the focused field
    R->>O: Return to Idle
```

If the user stops while connecting, the stop path waits for the connection
when there is speech to process. A short silent recording can end immediately. [session.rs](../src-tauri/src/recording/session.rs) handles
buffered audio and ASR events. The session epoch prevents a late connection
from attaching to a newer recording.

Trace [engine selection](asr-engine.md#engine-dispatch-flow) and
[optional text processing](llm-integration.md#text-polishing-flow) separately.
[finalize.rs](../src-tauri/src/recording/finalize.rs) hands the result to
[platform-specific paste](frontend-ipc.md#paste-mechanism).

## Window Management

- The tray opens settings and provides a Quit action. Closing settings leaves
  the app available for global shortcuts.
- Settings runs in a React WebView on both platforms.
- The [overlay](frontend-ipc.md#overlay-window) uses a native window on macOS
  and a React WebView on Windows. Both consume the same layout metrics and
  recording events.
