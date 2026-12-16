//! ElevenLabs realtime STT. Protocol details stay behind the shared ASR traits.
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{sleep_until, timeout, Instant};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, http::Request, Message},
    WebSocketStream,
};

use super::{AsrEngine, AsrEvent, AsrSession};
use crate::errors::{AppError, AppErrorCode};

/// ElevenLabs model ids accepted by the realtime endpoint.
pub const ELEVENLABS_MODEL_V2: &str = "scribe_v2_realtime";
pub const ELEVENLABS_MODEL_V3_LIVE: &str = "scribe_v3_live";

/// The settings of one realtime session: the endpoint model, the key and the
/// parameters of the request. [`ElevenLabsRealtimeConfig::settings`] builds it
/// from the model's resolved settings, whose `model` and `api_key` are the
/// entry's request model and the provider's key.
#[derive(Clone, Serialize, Deserialize)]
pub struct ElevenLabsRealtimeConfig {
    pub model: String,
    pub api_key: String,
    pub language: String,
    pub filter_background_audio: bool,
    pub enable_ddc: bool,
    pub commit_strategy: String,
    pub vad_silence_threshold_secs: f64,
    pub vad_threshold: f64,
    pub min_speech_duration_ms: u32,
    pub min_silence_duration_ms: u32,
    pub secondary_languages: Vec<String>,
    pub enable_keyterms: bool,
    pub transcript_edit: String,
}

impl Default for ElevenLabsRealtimeConfig {
    fn default() -> Self {
        Self {
            model: ELEVENLABS_MODEL_V2.into(),
            api_key: String::new(),
            language: String::new(),
            filter_background_audio: false,
            enable_ddc: true,
            commit_strategy: "vad".into(),
            vad_silence_threshold_secs: 1.5,
            vad_threshold: 0.4,
            min_speech_duration_ms: 100,
            min_silence_duration_ms: 100,
            secondary_languages: vec![],
            enable_keyterms: false,
            transcript_edit: String::new(),
        }
    }
}

impl ElevenLabsRealtimeConfig {
    /// Read the settings of a model from its resolved settings object. The
    /// catalog entry supplies every parameter; a value of the wrong shape is
    /// refused here rather than silently replaced by a default at runtime.
    pub(crate) fn settings(merged: &Value) -> Result<Self, AppError> {
        serde_json::from_value(merged.clone())
            .map_err(|_| AppError::new(AppErrorCode::AsrConfigInvalid))
    }

    pub fn validate(&self) -> Result<(), String> {
        if !matches!(
            self.model.as_str(),
            ELEVENLABS_MODEL_V2 | ELEVENLABS_MODEL_V3_LIVE
        ) {
            return Err(format!(
                "ElevenLabs 模型必须为 {ELEVENLABS_MODEL_V2} 或 {ELEVENLABS_MODEL_V3_LIVE}"
            ));
        }
        if !matches!(
            self.commit_strategy.as_str(),
            "manual" | "vad" | "turn_prediction"
        ) {
            return Err("ElevenLabs 文本确认方式必须为 manual、vad 或 turn_prediction".into());
        }
        if self.commit_strategy == "turn_prediction" && self.model != ELEVENLABS_MODEL_V3_LIVE {
            return Err("ElevenLabs turn_prediction 仅 scribe_v3_live 支持".into());
        }
        if self.transcript_edit.chars().count() > 2000 {
            return Err("ElevenLabs 转写编辑指令最多 2000 个字符".into());
        }
        for (name, value, min, max) in [
            (
                "分段静音时长（秒）",
                self.vad_silence_threshold_secs,
                0.3,
                3.0,
            ),
            ("VAD 阈值", self.vad_threshold, 0.1, 0.9),
            (
                "最小说话时长（ms）",
                self.min_speech_duration_ms as f64,
                50.0,
                2000.0,
            ),
            (
                "最小静音时长（ms）",
                self.min_silence_duration_ms as f64,
                50.0,
                2000.0,
            ),
        ] {
            if !value.is_finite() || !(min..=max).contains(&value) {
                return Err(format!("ElevenLabs {name}必须在 {min}–{max} 之间"));
            }
        }
        for code in std::iter::once(&self.language).chain(&self.secondary_languages) {
            let code = code.trim();
            if !code.is_empty()
                && (!(2..=3).contains(&code.len())
                    || !code.bytes().all(|c| c.is_ascii_alphabetic()))
            {
                return Err("ElevenLabs 语言须为 2 或 3 位语言代码，例如 zh、en、pol".into());
            }
        }
        Ok(())
    }
}

/// The service address, as the bundled catalog declares it. Tests use it as
/// a stand-in; the engine is given the address of its catalog entry.
#[cfg(test)]
const ENDPOINT: &str = "wss://api.elevenlabs.io/v1/speech-to-text/realtime";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const FINAL_WINDOW: Duration = Duration::from_secs(10);
// Commit before the service's automatic long-segment boundary (~36 seconds).
const MANUAL_COMMIT_SAMPLES: usize = 20 * 16000;
const MIN_COMMIT_SAMPLES: usize = 4800;
// Best-effort window for automatic VAD results racing the final explicit commit.
// The API does not attach the triggering request ID to committed transcripts.
const VAD_FINAL_SETTLE: Duration = Duration::from_millis(200);

pub struct ElevenLabsEngine {
    config: ElevenLabsRealtimeConfig,
    /// The realtime endpoint of the model's catalog entry.
    endpoint: String,
}

impl ElevenLabsEngine {
    pub fn new(config: ElevenLabsRealtimeConfig, endpoint: impl Into<String>) -> Self {
        Self {
            config,
            endpoint: endpoint.into(),
        }
    }
}

fn request(
    config: &ElevenLabsRealtimeConfig,
    hotwords: &[String],
    endpoint: &str,
) -> Result<Request<()>, AppError> {
    config
        .validate()
        .map_err(|reason| AppError::new(AppErrorCode::AsrConfigInvalid).with_detail(reason))?;
    if config.api_key.trim().is_empty() {
        return Err(AppError::new(AppErrorCode::AsrConfigMissing).with_param("field", "api_key"));
    }
    let mut url = url::Url::parse(endpoint)
        .map_err(|_| AppError::new(AppErrorCode::AsrConfigInvalid).with_detail(endpoint))?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("model_id", &config.model)
            .append_pair("audio_format", "pcm_16000")
            .append_pair("commit_strategy", &config.commit_strategy)
            .append_pair(
                "no_verbatim",
                if config.enable_ddc { "true" } else { "false" },
            )
            .append_pair(
                "filter_background_audio",
                if config.filter_background_audio {
                    "true"
                } else {
                    "false"
                },
            );
        if !config.transcript_edit.trim().is_empty() {
            query.append_pair("transcript_edit", config.transcript_edit.trim());
        }
        if !config.language.trim().is_empty() {
            query.append_pair("language_code", &config.language.trim().to_lowercase());
        }
        for code in config
            .secondary_languages
            .iter()
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .collect::<BTreeSet<_>>()
        {
            query.append_pair("secondary_languages", &code);
        }
        // Turn prediction also uses VAD as a silence-based fallback.
        if matches!(config.commit_strategy.as_str(), "vad" | "turn_prediction") {
            for (key, value) in [
                (
                    "vad_silence_threshold_secs",
                    config.vad_silence_threshold_secs.to_string(),
                ),
                ("vad_threshold", config.vad_threshold.to_string()),
                (
                    "min_speech_duration_ms",
                    config.min_speech_duration_ms.to_string(),
                ),
                (
                    "min_silence_duration_ms",
                    config.min_silence_duration_ms.to_string(),
                ),
            ] {
                query.append_pair(key, &value);
            }
        }
        if config.enable_keyterms {
            let words: BTreeSet<_> = hotwords
                .iter()
                .map(|v| crate::hotword::strip_weight(v))
                .filter(|v| !v.is_empty())
                .collect();
            if words.len() > 50 {
                return Err(AppError::new(AppErrorCode::AsrHotwordsOverLimit));
            }
            if words.iter().any(|v| v.chars().count() > 20) {
                return Err(AppError::new(AppErrorCode::AsrHotwordTooLong));
            }
            for word in words {
                query.append_pair("keyterms", word);
            }
        }
    }
    let mut req = url
        .as_str()
        .into_client_request()
        .map_err(|e| AppError::new(AppErrorCode::AsrRequestInvalid).with_detail(e.to_string()))?;
    let mut key = config
        .api_key
        .trim()
        .parse::<tokio_tungstenite::tungstenite::http::HeaderValue>()
        .map_err(|_| AppError::new(AppErrorCode::AsrElAuth))?;
    key.set_sensitive(true);
    req.headers_mut().insert("xi-api-key", key);
    Ok(req)
}

fn audio_message(samples: &[f32], commit: bool) -> Message {
    let pcm: Vec<u8> = samples
        .iter()
        .flat_map(|sample| {
            let sample = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let scaled = sample * if sample < 0.0 { 32768.0 } else { 32767.0 };
            (scaled as i16).to_le_bytes()
        })
        .collect();
    Message::Text(json!({"message_type":"input_audio_chunk", "audio_base_64":STANDARD.encode(pcm), "sample_rate":16000, "commit":commit}).to_string().into())
}

struct ConfirmedSegment {
    original: String,
    edited: Option<String>,
}

#[derive(Default)]
struct Transcript {
    segments: Vec<ConfirmedSegment>,
    partial: String,
    samples: usize,
    commit_samples: usize,
    confirmed_samples: usize,
    pending_commits: VecDeque<usize>,
    audio_finished: bool,
    vad_final_at: Option<Instant>,
    completed: bool,
}

impl Transcript {
    fn display_text(&self) -> String {
        let mut text = String::new();
        for segment in &self.segments {
            append_segment(
                &mut text,
                segment.edited.as_ref().unwrap_or(&segment.original),
            );
        }
        text
    }
    fn final_text(&self, editing: bool, manual: bool) -> Option<String> {
        let drained = self.pending_commits.is_empty() && self.confirmed_samples == self.samples;
        let settled = manual
            || (self.partial.is_empty()
                && self
                    .vad_final_at
                    .is_some_and(|at| at.elapsed() >= VAD_FINAL_SETTLE));
        if !self.audio_finished
            || !drained
            || !settled
            || (editing && self.segments.iter().any(|s| s.edited.is_none()))
        {
            return None;
        }
        Some(self.display_text())
    }
}

fn append_segment(text: &mut String, segment: &str) {
    if segment.is_empty() {
        return;
    }
    // Latin/digit word boundaries need spacing; Chinese punctuation and characters do not.
    let word = |c: char| {
        c.is_alphanumeric()
            && !matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x323af)
    };
    if text.chars().last().is_some_and(word) && segment.chars().next().is_some_and(word) {
        text.push(' ');
    }
    text.push_str(segment);
}

fn server_error(value: &Value, api_key: &str) -> Option<(AppError, bool)> {
    let kind = value.get("message_type")?.as_str()?;
    let (code, fatal) = match kind {
        "auth_error" => (AppErrorCode::AsrElAuth, true),
        "quota_exceeded" => (AppErrorCode::AsrElQuotaExhausted, true),
        "unaccepted_terms" | "unaccepted_terms_error" => {
            (AppErrorCode::AsrElTermsNotAccepted, true)
        }
        "invalid_request" | "input_error" | "chunk_size_exceeded" => {
            (AppErrorCode::AsrElInvalidRequest, true)
        }
        "commit_throttled" | "rate_limited" | "throttled" => {
            (AppErrorCode::AsrElRateLimited, false)
        }
        "queue_overflow" => (AppErrorCode::AsrElQueueFull, false),
        "resource_exhausted" | "transcriber_error" | "error" => {
            (AppErrorCode::AsrElUnavailable, false)
        }
        "session_time_limit_exceeded" => (AppErrorCode::AsrElSessionLimit, false),
        "insufficient_audio_activity" => (AppErrorCode::AsrElIdleTimeout, false),
        _ => return None,
    };
    let detail = safe_detail(value["error"].as_str().unwrap_or(""), api_key);
    let error = if detail.is_empty() {
        AppError::new(code).with_detail(format!("kind={kind}"))
    } else {
        AppError::new(code).with_detail(format!("kind={kind} {detail}"))
    };
    Some((error, fatal))
}

fn safe_detail(text: &str, api_key: &str) -> String {
    // Exact-value and credential-shaped redaction live in the shared helper;
    // ElevenLabs messages surface in the overlay, so additionally collapse
    // whitespace (one log line per message) and cap the length.
    crate::logger::redact_credentials(text, &[api_key.trim()])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect()
}

/// A server `warning` frame surfaced as a non-fatal event; `detail` keeps the
/// redacted server text when the frame carries one.
fn warning_error(value: &Value, api_key: &str) -> AppError {
    let text = safe_detail(value["warning"].as_str().unwrap_or(""), api_key);
    if text.is_empty() {
        AppError::new(AppErrorCode::AsrElWarning)
    } else {
        AppError::new(AppErrorCode::AsrElWarning).with_detail(text)
    }
}

/// Keep the setup-retry decision limited to known transient failures (connect
/// trouble, throttling, queue overflow, temporary unavailability); config,
/// auth, and request errors are permanent until the user changes something.
pub(crate) fn retryable_start_error(code: AppErrorCode) -> bool {
    matches!(
        code,
        AppErrorCode::AsrElConnectTimeout
            | AppErrorCode::AsrElConnectHttpError
            | AppErrorCode::AsrNetwork
            | AppErrorCode::AsrElRateLimited
            | AppErrorCode::AsrElQueueFull
            | AppErrorCode::AsrElUnavailable
    )
}

struct Runtime {
    ready: AtomicBool,
    finishing: AtomicBool,
    api_key: String,
    editing: bool,
    manual: bool,
    updates: watch::Sender<u64>,
    transcript: Mutex<Transcript>,
    ended: watch::Sender<Option<AppError>>,
    events: mpsc::UnboundedSender<AsrEvent>,
}

impl Runtime {
    fn fail(&self, error: AppError, fatal: bool) {
        self.ready.store(false, Ordering::SeqCst);
        if self.ended.send_if_modified(|value| {
            if value.is_some() {
                return false;
            }
            *value = Some(error.clone());
            true
        }) {
            let _ = self.events.send(AsrEvent::Error { error, fatal });
        }
    }

    fn transcript(&self, value: &Value) {
        let kind = value["message_type"].as_str().unwrap_or("");
        let Some(text) = value["text"].as_str() else {
            return;
        };
        let mut state = self.transcript.lock().unwrap();
        if state.completed {
            return;
        }
        match kind {
            "partial_transcript" => {
                if text.is_empty() {
                    return;
                }
                if self.manual
                    && state.audio_finished
                    && state.pending_commits.is_empty()
                    && state.confirmed_samples == state.samples
                {
                    return;
                }
                state.partial = text.into();
                state.vad_final_at = None;
            }
            "committed_transcript" => {
                if !text.is_empty() {
                    state.segments.push(ConfirmedSegment {
                        original: text.into(),
                        edited: None,
                    });
                }
                if let Some(samples) = state.pending_commits.pop_front() {
                    state.confirmed_samples = samples;
                }
                if !self.manual && state.audio_finished {
                    state.vad_final_at = Some(Instant::now());
                }
                state.partial.clear();
            }
            "edited_transcript" if self.editing => {
                let Some(edited) = value["edited_text"].as_str() else {
                    return;
                };
                // Edits may arrive out of order; identical spoken segments remain distinct.
                if let Some(segment) = state
                    .segments
                    .iter_mut()
                    .find(|s| s.original == text && s.edited.is_none())
                {
                    segment.edited = Some(edited.into());
                } else {
                    log_asr!(warn, "ElevenLabs edit has no pending confirmed segment");
                    return;
                }
            }
            _ => return,
        }
        log_asr!(
            debug,
            "ElevenLabs event={} segments={} finalizing={} pending_commits={} vad_candidate={}",
            kind,
            state.segments.len(),
            self.finishing.load(Ordering::SeqCst),
            state.pending_commits.len(),
            state.vad_final_at.is_some()
        );
        self.updates.send_modify(|revision| *revision += 1);
        let _ = self.events.send(AsrEvent::Transcript {
            final_text: state.display_text(),
            partial_text: state.partial.clone(),
        });
    }
}

enum Command {
    Audio(Vec<f32>),
    Finish(oneshot::Sender<usize>),
}

struct ElevenLabsSession {
    runtime: Arc<Runtime>,
    sender: Mutex<Option<mpsc::UnboundedSender<Command>>>,
    final_window: Duration,
}

#[async_trait]
impl AsrEngine for ElevenLabsEngine {
    async fn create_session(
        &self,
        hotwords: &[String],
    ) -> Result<(Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>), AppError> {
        let req = request(&self.config, hotwords, &self.endpoint)?;
        connect_session(req, FINAL_WINDOW, self.config.api_key.clone()).await
    }
}

async fn connect_session(
    req: Request<()>,
    final_window: Duration,
    api_key: String,
) -> Result<(Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>), AppError> {
    let url = url::Url::parse(&req.uri().to_string())
        .map_err(|_| AppError::new(AppErrorCode::AsrConfigInvalid))?;
    let editing = url
        .query_pairs()
        .any(|(key, value)| key == "transcript_edit" && !value.is_empty());
    // Only the manual strategy defers segment commits to the client; vad and
    // turn_prediction both commit automatically and take the same tail-commit
    // path when recording stops.
    let manual = url
        .query_pairs()
        .any(|(key, value)| key == "commit_strategy" && value == "manual");
    let (mut socket, _) = timeout(CONNECT_TIMEOUT, connect_async(req))
        .await
        .map_err(|_| AppError::new(AppErrorCode::AsrElConnectTimeout))?
        .map_err(|e| match e {
            tokio_tungstenite::tungstenite::Error::Http(response) => {
                AppError::new(AppErrorCode::AsrElConnectHttpError)
                    .with_param("status", response.status().as_u16().to_string())
            }
            _ => AppError::new(AppErrorCode::AsrNetwork).with_detail(e.to_string()),
        })?;
    let mut warnings = Vec::new();
    timeout(CONNECT_TIMEOUT, async {
        while let Some(message) = socket.next().await {
            match message
                .map_err(|e| AppError::new(AppErrorCode::AsrNetwork).with_detail(e.to_string()))?
            {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text)
                        .map_err(|_| AppError::new(AppErrorCode::AsrElProtocolError))?;
                    if let Some((error, _)) = server_error(&value, &api_key) {
                        return Err(error);
                    }
                    if value["message_type"] == "warning" {
                        warnings.push(warning_error(&value, &api_key));
                    }
                    if value["message_type"] == "session_started" {
                        return Ok(());
                    }
                }
                Message::Close(_) => return Err(AppError::new(AppErrorCode::AsrElClosedEarly)),
                Message::Ping(data) => {
                    socket
                        .send(Message::Pong(data))
                        .await
                        .map_err(|_| AppError::new(AppErrorCode::AsrNetwork))?;
                }
                _ => {}
            }
        }
        Err(AppError::new(AppErrorCode::AsrElClosedEarly))
    })
    .await
    .map_err(|_| AppError::new(AppErrorCode::AsrElConnectTimeout))??;
    Ok(start_session(
        socket,
        final_window,
        api_key,
        editing,
        manual,
        warnings,
    ))
}

fn start_session<S>(
    socket: WebSocketStream<S>,
    final_window: Duration,
    api_key: String,
    editing: bool,
    manual: bool,
    warnings: Vec<AppError>,
) -> (Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (events, event_rx) = mpsc::unbounded_channel();
    let (ended, _) = watch::channel(None);
    let runtime = Arc::new(Runtime {
        ready: AtomicBool::new(true),
        finishing: AtomicBool::new(false),
        api_key,
        editing,
        manual,
        updates: watch::channel(0).0,
        transcript: Mutex::new(Transcript::default()),
        ended,
        events,
    });
    let _ = runtime.events.send(AsrEvent::Open);
    for error in warnings {
        let _ = runtime.events.send(AsrEvent::Warning { error });
    }
    let (mut sink, mut stream) = socket.split();
    let (sender, mut commands) = mpsc::unbounded_channel();
    let (pong_tx, mut pongs) = mpsc::unbounded_channel();
    let writer = Arc::clone(&runtime);
    let mut writer_end = runtime.ended.subscribe();
    tokio::spawn(async move {
        let mut next_audio = Instant::now();
        let mut next_commit = Instant::now();
        let mut finished = false;
        loop {
            let (samples, commit, ack, padding) = tokio::select! {
                biased;
                _ = writer_end.changed() => { let _ = timeout(CONNECT_TIMEOUT, sink.close()).await; break; }
                Some(data) = pongs.recv() => {
                    if !matches!(timeout(CONNECT_TIMEOUT, sink.send(Message::Pong(data))).await, Ok(Ok(()))) {
                        writer.fail(AppError::new(AppErrorCode::AsrElSendFailed), false); break;
                    }
                    continue;
                }
                command = commands.recv(), if !finished => {
                    let Some(command) = command else { break; };
                    tokio::select! { _ = writer_end.changed() => break, _ = sleep_until(next_audio) => {} }
                    match command {
                        Command::Audio(samples) => {
                            let state = writer.transcript.lock().unwrap();
                            let commit = manual && state.samples + samples.len() - state.commit_samples >= MANUAL_COMMIT_SAMPLES;
                            (samples, commit, None, false)
                        }
                        Command::Finish(ack) => {
                            finished = true;
                            writer.finishing.store(true, Ordering::SeqCst);
                            let mut state = writer.transcript.lock().unwrap();
                            state.audio_finished = true;
                            let samples = state.samples;
                            log_asr!(debug, "ElevenLabs finish: mode={} samples={} pending_commits={}",
                                if manual { "manual" } else { "vad" }, samples, state.pending_commits.len());
                            if samples == 0 { let _ = ack.send(0); break; }
                            if manual && state.commit_samples == samples {
                                let _ = ack.send(samples);
                                continue;
                            }
                            // VAD may have just committed by itself. Include fresh audio in
                            // the single explicit tail commit rather than probing an empty buffer.
                            let padding = if manual {
                                MIN_COMMIT_SAMPLES.saturating_sub(samples - state.commit_samples)
                            } else { MIN_COMMIT_SAMPLES };
                            (vec![0.0; padding], true, Some(ack), true)
                        }
                    }
                }
            };
            if commit {
                tokio::select! { _ = writer_end.changed() => break, _ = sleep_until(next_commit) => {} }
            }
            let count = {
                let mut state = writer.transcript.lock().unwrap();
                if !padding {
                    state.samples += samples.len();
                }
                if commit {
                    let count = state.samples;
                    // Register before sending so a fast response cannot beat its boundary.
                    state.pending_commits.push_back(count);
                    state.commit_samples = count;
                    log_asr!(
                        debug,
                        "ElevenLabs commit: mode={} samples={} final={}",
                        if manual { "manual" } else { "vad-tail" },
                        count,
                        finished
                    );
                }
                state.samples
            };
            let sent = tokio::select! {
                _ = writer_end.changed() => break,
                result = timeout(CONNECT_TIMEOUT, sink.send(audio_message(&samples, commit))) => result,
            };
            if !matches!(sent, Ok(Ok(()))) {
                writer.fail(AppError::new(AppErrorCode::AsrElSendFailed), false);
                break;
            }
            if commit {
                next_commit = Instant::now() + Duration::from_millis(500);
            }
            next_audio = Instant::now() + Duration::from_secs_f64(samples.len() as f64 / 16000.0);
            if let Some(ack) = ack {
                let _ = ack.send(count);
            }
        }
    });
    let reader = Arc::clone(&runtime);
    let mut reader_end = runtime.ended.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                _ = reader_end.changed() => break,
                message = stream.next() => {
                    match message {
                        Some(Ok(Message::Text(text))) => {
                            let value: Value = match serde_json::from_str(&text) {
                                Ok(value) => value,
                                Err(_) => { reader.fail(AppError::new(AppErrorCode::AsrElProtocolError), true); break; }
                            };
                            if let Some((error, fatal)) = server_error(&value, &reader.api_key) {
                                log_asr!(warn, "ElevenLabs server error: {} ({})", error.code.as_str(), error.detail.as_deref().unwrap_or(""));
                                reader.fail(error, fatal); break;
                            }
                            if value["message_type"] == "warning" {
                                let error = warning_error(&value, &reader.api_key);
                                log_asr!(warn, "ElevenLabs server warning: {}", error.code.as_str());
                                let _ = reader.events.send(AsrEvent::Warning { error });
                            }
                            reader.transcript(&value);
                        }
                        Some(Ok(Message::Ping(data))) => { let _ = pong_tx.send(data); }
                        Some(Ok(Message::Close(frame))) => {
                            let code = frame.as_ref().map(|f| u16::from(f.code));
                            let reason = frame.as_ref().map(|f| safe_detail(&f.reason, &reader.api_key)).unwrap_or_default();
                            // Closing the transport cannot confirm unprocessed audio.
                            if reader.transcript.lock().unwrap().final_text(reader.editing, reader.manual).is_none() {
                                let mut parts = Vec::new();
                                if let Some(code) = code {
                                    parts.push(format!("code={code}"));
                                }
                                if !reason.is_empty() {
                                    parts.push(format!("reason={reason}"));
                                }
                                let error = AppError::new(AppErrorCode::AsrElClosedEarly);
                                let error = if parts.is_empty() { error } else { error.with_detail(parts.join(" ")) };
                                reader.fail(error, false);
                            }
                            break;
                        }
                        None | Some(Err(_)) => { reader.fail(AppError::new(AppErrorCode::AsrNetwork), false); break; }
                        _ => {}
                    }
                }
            }
        }
    });
    (
        Box::new(ElevenLabsSession {
            runtime,
            sender: Mutex::new(Some(sender)),
            final_window,
        }),
        event_rx,
    )
}

#[async_trait]
impl AsrSession for ElevenLabsSession {
    fn is_ready(&self) -> bool {
        self.runtime.ready.load(Ordering::SeqCst)
    }
    fn append_audio(&self, samples: &[f32]) {
        if samples.is_empty() || !self.is_ready() {
            return;
        }
        if let Some(sender) = self.sender.lock().unwrap().as_ref() {
            for chunk in samples.chunks(1600) {
                let _ = sender.send(Command::Audio(chunk.to_vec()));
            }
        }
    }
    async fn commit_and_await_final(&self) -> Result<String, AppError> {
        let mut ended = self.runtime.ended.subscribe();
        let mut updates = self.runtime.updates.subscribe();
        if let Some(error) = ended.borrow().clone() {
            return Err(error);
        }
        let (ack, sent) = oneshot::channel();
        self.sender
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| AppError::new(AppErrorCode::AsrSessionClosed))?
            .send(Command::Finish(ack))
            .map_err(|_| AppError::new(AppErrorCode::AsrWorkerClosed))?;
        let samples = tokio::select! {
            biased;
            result = sent => result.map_err(|_| AppError::new(AppErrorCode::AsrElFinalizeFailed))?,
            _ = ended.changed() => return Err(ended.borrow().clone().unwrap_or_else(|| AppError::new(AppErrorCode::AsrSessionClosed))),
        };
        if samples == 0 {
            return Ok(String::new());
        }
        let deadline = Instant::now() + self.final_window;
        loop {
            if let Some(error) = ended.borrow().clone() {
                return Err(error);
            }
            let next_check = {
                let mut state = self.runtime.transcript.lock().unwrap();
                if let Some(text) = state.final_text(self.runtime.editing, self.runtime.manual) {
                    state.completed = true;
                    return Ok(text);
                }
                state
                    .vad_final_at
                    .map(|at| at + VAD_FINAL_SETTLE)
                    .filter(|at| *at > Instant::now())
                    .unwrap_or(deadline)
                    .min(deadline)
            };
            tokio::select! {
                biased;
                _ = ended.changed() => {},
                _ = updates.changed() => {},
                _ = sleep_until(next_check) => {
                    if Instant::now() < deadline { continue; }
                    let editing = self.runtime.editing && self.runtime.transcript.lock().unwrap().segments.iter().any(|segment| segment.edited.is_none());
                    return Err(AppError::new(AppErrorCode::AsrElFinalizeFailed)
                        .with_detail(if editing { "edits_pending" } else { "timeout" }));
                }
            }
        }
    }
    fn close(&self) {
        self.runtime.ready.store(false, Ordering::SeqCst);
        self.sender.lock().unwrap().take();
        self.runtime
            .ended
            .send_replace(Some(AppError::new(AppErrorCode::AsrSessionClosed)));
    }
}

impl Drop for ElevenLabsSession {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::accept_async;

    use crate::model::CapabilityKind;

    fn config() -> ElevenLabsRealtimeConfig {
        ElevenLabsRealtimeConfig {
            api_key: "test-secret".into(),
            ..Default::default()
        }
    }

    fn params(config: &ElevenLabsRealtimeConfig, words: &[String]) -> Vec<(String, String)> {
        let req = request(config, words, ENDPOINT).unwrap();
        url::Url::parse(&req.uri().to_string())
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect()
    }

    #[test]
    fn request_maps_shared_fields_and_keeps_key_out_of_url() {
        let mut config = config();
        config.language = " ZH ".into();
        config.secondary_languages = vec![" EN ".into(), "en".into(), "".into()];
        config.enable_ddc = true;
        let req = request(&config, &[], ENDPOINT).unwrap();
        assert_eq!(req.headers()["xi-api-key"], "test-secret");
        assert!(req.headers()["xi-api-key"].is_sensitive());
        assert!(!req.uri().to_string().contains("test-secret"));
        let pairs = params(&config, &[]);
        assert!(pairs.contains(&("language_code".into(), "zh".into())));
        assert!(pairs.contains(&("model_id".into(), "scribe_v2_realtime".into())));
        assert!(pairs.contains(&("no_verbatim".into(), "true".into())));
        assert_eq!(
            pairs
                .iter()
                .filter(|(k, _)| k == "secondary_languages")
                .count(),
            1
        );
        assert!(!params(&self::config(), &[])
            .iter()
            .any(|(k, _)| k == "language_code"));
    }

    /// The settings of [`config`] as an object, with `patch` applied.
    fn patched(patch: Value) -> Value {
        let mut value = serde_json::to_value(config()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        value
    }

    #[test]
    fn a_setting_of_the_wrong_shape_is_refused_and_a_rejected_value_is_reported() {
        // The catalog entry supplies every setting. One that is missing is not
        // filled in here, and one of the wrong shape cannot be read at all.
        for unreadable in [
            json!({}),
            patched(json!({"min_speech_duration_ms":100.5})),
            patched(json!({"secondary_languages":"en"})),
        ] {
            assert!(serde_json::from_value::<ElevenLabsRealtimeConfig>(unreadable).is_err());
        }
        let user: ElevenLabsRealtimeConfig =
            serde_json::from_value(patched(json!({"enable_ddc":false}))).unwrap();
        assert!(!user.enable_ddc);
        assert!(params(&user, &[]).contains(&("no_verbatim".into(), "false".into())));
        assert!(params(&self::config(), &[]).contains(&("no_verbatim".into(), "true".into())));
        // A value the service refuses is reported, never replaced by a default.
        for patch in [
            json!({"model":"scribe_v1"}),
            json!({"model":""}),
            json!({"vad_threshold":0.0}),
            json!({"vad_silence_threshold_secs":3.1}),
            json!({"min_speech_duration_ms":49}),
            json!({"min_silence_duration_ms":2001}),
            json!({"language":"zh-CN"}),
            json!({"commit_strategy":"auto"}),
            // turn_prediction requires scribe_v3_live.
            json!({"commit_strategy":"turn_prediction"}),
        ] {
            let bad: ElevenLabsRealtimeConfig =
                serde_json::from_value(patched(patch.clone())).unwrap();
            assert!(bad.validate().is_err(), "{patch}");
        }
        // Asking for scribe_v3_live is what makes it valid.
        let v3 = patched(json!({"commit_strategy":"turn_prediction","model":"scribe_v3_live"}));
        serde_json::from_value::<ElevenLabsRealtimeConfig>(v3)
            .unwrap()
            .validate()
            .unwrap();
    }

    #[test]
    fn keyterms_are_opt_in_deduplicated_and_bounded() {
        let mut config = config();
        let words: Vec<_> = (0..51).map(|i| format!("word{i}")).collect();
        assert!(!params(&config, &words).iter().any(|(k, _)| k == "keyterms"));
        config.enable_keyterms = true;
        assert_eq!(
            request(&config, &words, ENDPOINT).unwrap_err().code,
            AppErrorCode::AsrHotwordsOverLimit
        );
        assert_eq!(
            request(&config, &["x".repeat(21)], ENDPOINT)
                .unwrap_err()
                .code,
            AppErrorCode::AsrHotwordTooLong
        );
        let pairs = params(&config, &[" A&B|8 ".into(), "A&B".into(), "中文|3".into()]);
        assert_eq!(pairs.iter().filter(|(k, _)| k == "keyterms").count(), 2);
        assert!(pairs.contains(&("keyterms".into(), "A&B".into())));
        assert!(pairs.contains(&("keyterms".into(), "中文".into())));
        let weighted = format!("{}|10", "x".repeat(20));
        assert!(request(&config, &[weighted], ENDPOINT).is_ok());
        config.commit_strategy = "manual".into();
        assert!(!params(&config, &[])
            .iter()
            .any(|(k, _)| k.starts_with("vad_") || k.ends_with("_duration_ms")));
    }

    #[test]
    fn pcm_encoding_clamps_and_handles_invalid_samples() {
        let message = audio_message(&[-2.0, 0.0, 2.0, f32::NAN], false);
        let value: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        let bytes = STANDARD
            .decode(value["audio_base_64"].as_str().unwrap())
            .unwrap();
        assert_eq!(bytes, [0, 128, 0, 0, 255, 127, 0, 0]);
        assert_eq!(value["sample_rate"], 16000);
        assert_eq!(value["commit"], false);
    }

    #[test]
    fn segments_keep_language_boundaries_and_existing_whitespace() {
        for (segments, expected) in [
            (vec!["hello", "world", "!"], "hello world!"),
            (vec!["你好", "世界", "。"], "你好世界。"),
            (vec!["hello ", " world"], "hello  world"),
            (vec!["Zażółć", "gęślą"], "Zażółć gęślą"),
        ] {
            let mut text = String::new();
            for segment in segments {
                append_segment(&mut text, segment);
            }
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn errors_are_classified_without_echoing_secrets() {
        for (kind, fatal, code) in [
            ("auth_error", true, AppErrorCode::AsrElAuth),
            ("quota_exceeded", true, AppErrorCode::AsrElQuotaExhausted),
            ("invalid_request", true, AppErrorCode::AsrElInvalidRequest),
            ("rate_limited", false, AppErrorCode::AsrElRateLimited),
            ("queue_overflow", false, AppErrorCode::AsrElQueueFull),
            (
                "session_time_limit_exceeded",
                false,
                AppErrorCode::AsrElSessionLimit,
            ),
        ] {
            let (error, actual) = server_error(
                &json!({"message_type":kind,"error":"test-secret"}),
                "test-secret",
            )
            .unwrap();
            assert_eq!(actual, fatal);
            assert_eq!(error.code, code);
            let detail = error.detail.unwrap_or_default();
            assert!(detail.starts_with(&format!("kind={kind}")));
            assert!(!detail.contains("test-secret"));
        }
        assert!(server_error(&json!({"message_type":"warning"}), "test-secret").is_none());
    }

    #[test]
    fn editing_parameters_and_supported_strategies_follow_the_protocol() {
        let mut config = config();
        assert!(!params(&config, &[])
            .iter()
            .any(|(key, _)| key == "transcript_edit"));
        config.transcript_edit = "Use digits.\nKeep names & dates.".into();
        assert!(params(&config, &[])
            .contains(&("transcript_edit".into(), config.transcript_edit.clone())));
        config.transcript_edit = "x".repeat(2001);
        assert!(config.validate().is_err());
        config.transcript_edit.clear();
        // turn_prediction is scribe_v3_live only; v2 rejects the combination.
        config.commit_strategy = "turn_prediction".into();
        assert!(config.validate().is_err());
        config.model = "scribe_v3_live".into();
        assert!(config.validate().is_ok());
        // Turn prediction retains all configured VAD fallback parameters.
        config.vad_silence_threshold_secs = 2.5;
        config.vad_threshold = 0.6;
        config.min_speech_duration_ms = 200;
        config.min_silence_duration_ms = 300;
        let pairs = params(&config, &[]);
        for (key, value) in [
            ("vad_silence_threshold_secs", "2.5"),
            ("vad_threshold", "0.6"),
            ("min_speech_duration_ms", "200"),
            ("min_silence_duration_ms", "300"),
        ] {
            assert!(pairs.contains(&(key.into(), value.into())));
        }
        assert!(params(&config, &[]).contains(&("model_id".into(), "scribe_v3_live".into())));
        config.model = "scribe_v2_realtime".into();
        config.commit_strategy = "vad".into();
        assert!(config.validate().is_ok());
        assert!(params(&config, &[])
            .iter()
            .any(|(key, _)| key == "vad_threshold"));
        config.commit_strategy = "manual".into();
        assert!(config.validate().is_ok());
        assert!(!params(&config, &[])
            .iter()
            .any(|(key, _)| key == "vad_threshold"));
    }

    type Server = WebSocketStream<TcpStream>;
    async fn mock() -> (String, tokio::task::JoinHandle<Server>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("ws://{}/realtime", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            accept_async(tcp).await.unwrap()
        });
        (endpoint, server)
    }
    async fn send(server: &mut Server, kind: &str, text: &str) {
        server
            .send(Message::Text(
                json!({"message_type":kind,"text":text}).to_string().into(),
            ))
            .await
            .unwrap();
    }
    async fn session_with_options(
        strategy: &str,
        editing: bool,
    ) -> (
        Arc<dyn AsrSession>,
        mpsc::UnboundedReceiver<AsrEvent>,
        Server,
    ) {
        let (endpoint, server) = mock().await;
        let mut config = config();
        config.commit_strategy = strategy.into();
        if strategy == "turn_prediction" {
            config.model = "scribe_v3_live".into();
        }
        config.vad_silence_threshold_secs = 0.3;
        if editing {
            config.transcript_edit = "Use digits".into();
        }
        let client = tokio::spawn(connect_session(
            request(&config, &[], &endpoint).unwrap(),
            Duration::from_secs(4),
            config.api_key,
        ));
        let mut server = server.await.unwrap();
        send(&mut server, "session_started", "").await;
        let (session, events) = client.await.unwrap().unwrap();
        (Arc::from(session), events, server)
    }
    async fn session_with_edit(
        editing: bool,
    ) -> (
        Arc<dyn AsrSession>,
        mpsc::UnboundedReceiver<AsrEvent>,
        Server,
    ) {
        session_with_options("manual", editing).await
    }
    async fn session() -> (
        Arc<dyn AsrSession>,
        mpsc::UnboundedReceiver<AsrEvent>,
        Server,
    ) {
        session_with_edit(false).await
    }
    async fn next_audio(server: &mut Server) -> Value {
        timeout(Duration::from_secs(3), async {
            while let Some(message) = server.next().await {
                if let Ok(Message::Text(text)) = message {
                    return serde_json::from_str(&text).unwrap();
                }
            }
            panic!("server stream ended before expected request")
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn manual_finish_accepts_final_segment_without_a_second_commit() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 6400]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        for _ in 0..4 {
            assert_eq!(next_audio(&mut server).await["commit"], false);
        }
        assert_eq!(next_audio(&mut server).await["commit"], true);
        send(&mut server, "committed_transcript", "完整尾句。").await;
        assert_eq!(
            timeout(Duration::from_millis(300), result)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            "完整尾句。"
        );
        assert!(
            timeout(Duration::from_millis(100), server.next())
                .await
                .is_err(),
            "no repeated commit after the final segment"
        );
        session.close();
    }

    #[tokio::test]
    async fn manual_short_tail_is_padded_in_the_single_final_commit() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        let commit = next_audio(&mut server).await;
        assert_eq!(commit["commit"], true);
        let bytes = STANDARD
            .decode(commit["audio_base_64"].as_str().unwrap())
            .unwrap();
        assert_eq!(bytes.len(), 2 * (MIN_COMMIT_SAMPLES - 1600));
        assert!(bytes.iter().all(|byte| *byte == 0));
        send(&mut server, "committed_transcript", "short tail").await;
        assert_eq!(result.await.unwrap().unwrap(), "short tail");
        session.close();
    }

    #[tokio::test]
    async fn manual_long_recording_waits_for_the_final_commit_not_an_older_segment() {
        let (session, mut events, mut server) = session().await;
        session.append_audio(&vec![0.1; MANUAL_COMMIT_SAMPLES + 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        for index in 1..=MANUAL_COMMIT_SAMPLES / 1600 + 1 {
            let message = next_audio(&mut server).await;
            assert_eq!(message["commit"], index == MANUAL_COMMIT_SAMPLES / 1600);
        }
        assert_eq!(next_audio(&mut server).await["commit"], true);
        send(&mut server, "committed_transcript", "earlier segment").await;
        loop {
            if matches!(events.recv().await, Some(AsrEvent::Transcript { .. })) {
                break;
            }
        }
        assert!(!result.is_finished());
        send(&mut server, "committed_transcript", "actual tail").await;
        assert_eq!(
            result.await.unwrap().unwrap(),
            "earlier segment actual tail"
        );
        session.close();
    }

    #[tokio::test]
    async fn vad_stop_sends_one_tail_commit_without_fixed_silence_wait() {
        let (session, _events, mut server) = session_with_options("vad", false).await;
        session.append_audio(&[0.1; 6400]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        for _ in 0..4 {
            assert_eq!(next_audio(&mut server).await["commit"], false);
        }
        let commit = next_audio(&mut server).await;
        assert_eq!(commit["commit"], true);
        // Fresh silence is bundled with the single commit, not streamed for seconds.
        let bytes = STANDARD
            .decode(commit["audio_base_64"].as_str().unwrap())
            .unwrap();
        assert_eq!(bytes.len(), 2 * MIN_COMMIT_SAMPLES);
        assert!(bytes.iter().all(|byte| *byte == 0));
        let confirmed_at = Instant::now();
        send(&mut server, "committed_transcript", "尾句完整。").await;
        assert_eq!(
            timeout(Duration::from_millis(600), result)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            "尾句完整。"
        );
        assert!(confirmed_at.elapsed() < Duration::from_secs(1));
        assert!(timeout(Duration::from_millis(100), server.next())
            .await
            .is_err());
        session.close();
    }

    #[tokio::test]
    async fn turn_prediction_stop_takes_the_automatic_tail_commit_path() {
        let (session, _events, mut server) = session_with_options("turn_prediction", false).await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        assert_eq!(next_audio(&mut server).await["commit"], false);
        let commit = next_audio(&mut server).await;
        assert_eq!(commit["commit"], true);
        // Silence padding is bundled with the single tail commit, as with vad.
        let bytes = STANDARD
            .decode(commit["audio_base_64"].as_str().unwrap())
            .unwrap();
        assert_eq!(bytes.len(), 2 * MIN_COMMIT_SAMPLES);
        send(&mut server, "committed_transcript", "尾句。").await;
        assert_eq!(
            timeout(Duration::from_millis(600), result)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            "尾句。"
        );
        session.close();
    }

    #[tokio::test]
    async fn vad_tail_commit_collects_a_delayed_segment_after_an_older_vad_result() {
        let (session, _events, mut server) = session_with_options("vad", false).await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let mut result = tokio::spawn(async move { copy.commit_and_await_final().await });
        assert_eq!(next_audio(&mut server).await["commit"], false);
        assert_eq!(next_audio(&mut server).await["commit"], true);
        send(&mut server, "committed_transcript", "earlier").await;
        send(&mut server, "partial_transcript", "tail").await;
        send(&mut server, "partial_transcript", "").await;
        assert!(timeout(Duration::from_millis(350), &mut result)
            .await
            .is_err());
        send(&mut server, "committed_transcript", "tail").await;
        assert_eq!(result.await.unwrap().unwrap(), "earlier tail");
        assert!(timeout(Duration::from_millis(100), server.next())
            .await
            .is_err());
        session.close();
    }

    #[tokio::test]
    async fn waits_for_session_started_and_rejects_startup_error() {
        let (endpoint, server) = mock().await;
        let client = tokio::spawn(connect_session(
            request(&config(), &[], &endpoint).unwrap(),
            Duration::ZERO,
            "test-secret".into(),
        ));
        let mut server = server.await.unwrap();
        assert!(!client.is_finished());
        send(&mut server, "auth_error", "").await;
        assert_eq!(
            client.await.unwrap().err().unwrap().code,
            AppErrorCode::AsrElAuth
        );
    }

    #[tokio::test]
    async fn final_confirmation_ignores_interim_revision_instead_of_pasting_twice() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        send(&mut server, "committed_transcript", "返回两遍嘛。").await;
        send(&mut server, "partial_transcript", "返回两遍吗？").await;
        assert_eq!(
            timeout(Duration::from_millis(300), result)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            "返回两遍嘛。"
        );
        session.close();
    }

    #[tokio::test]
    async fn vad_tail_commit_preserves_already_confirmed_text_when_tail_is_empty() {
        let (session, mut events, mut server) = session_with_options("vad", false).await;
        session.append_audio(&[0.1; 1600]);
        next_audio(&mut server).await;
        send(&mut server, "committed_transcript", "already confirmed").await;
        loop {
            if matches!(events.recv().await, Some(AsrEvent::Transcript { .. })) {
                break;
            }
        }
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        let commit = next_audio(&mut server).await;
        assert_eq!(commit["commit"], true);
        assert!(!commit["audio_base_64"].as_str().unwrap().is_empty());
        send(&mut server, "committed_transcript", "").await;
        assert_eq!(result.await.unwrap().unwrap(), "already confirmed");
        session.close();
    }

    #[tokio::test]
    async fn identical_spoken_segments_are_preserved_without_text_deduplication() {
        let (session, mut events, mut server) = session().await;
        events.recv().await;
        session.append_audio(&[0.1; 1600]);
        next_audio(&mut server).await;
        send(&mut server, "committed_transcript", "再说一遍。").await;
        events.recv().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        send(&mut server, "committed_transcript", "再说一遍。").await;
        assert_eq!(result.await.unwrap().unwrap(), "再说一遍。再说一遍。");
        session.close();
    }

    #[tokio::test]
    async fn silence_requires_server_confirmation_and_no_audio_returns_empty() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.0; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!result.is_finished());
        send(&mut server, "committed_transcript", "").await;
        assert_eq!(result.await.unwrap().unwrap(), "");
        session.close();
        let (empty, _events, _server) = self::session().await;
        assert_eq!(
            timeout(Duration::from_millis(100), empty.commit_and_await_final())
                .await
                .unwrap()
                .unwrap(),
            ""
        );
        empty.close();
    }

    #[tokio::test]
    async fn timeout_or_error_never_returns_a_partial_as_final() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        send(&mut server, "partial_transcript", "unconfirmed").await;
        assert!(result.await.unwrap().is_err());
        session.close();
    }

    #[tokio::test]
    async fn cancellation_interrupts_wait_and_repeated_stop_cannot_output_again() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        assert!(session.commit_and_await_final().await.is_err());
        session.close();
        assert!(timeout(Duration::from_millis(100), result)
            .await
            .unwrap()
            .unwrap()
            .is_err());
        assert!(!session.is_ready());
    }

    #[tokio::test]
    async fn normal_socket_close_does_not_replace_a_final_confirmation() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        send(&mut server, "partial_transcript", "some text").await;
        server
            .close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame {
                code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Normal,
                reason: "Finished".into(),
            }))
            .await
            .unwrap();
        assert!(result.await.unwrap().is_err());
        session.close();
    }

    #[tokio::test]
    async fn edits_are_matched_out_of_order_without_skipping_the_tail_commit() {
        let (session, _events, mut server) = session_with_edit(true).await;
        session.append_audio(&[0.1; 1600]);
        next_audio(&mut server).await;
        // An earlier automatically committed segment is still waiting for editing.
        send(&mut server, "committed_transcript", "one").await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        assert_eq!(next_audio(&mut server).await["commit"], false);
        assert_eq!(next_audio(&mut server).await["commit"], true);
        send(&mut server, "committed_transcript", "two").await;
        server
            .send(Message::Text(
                json!({"message_type":"edited_transcript","text":"two","edited_text":"2"})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        assert!(!result.is_finished());
        server
            .send(Message::Text(
                json!({"message_type":"edited_transcript","text":"one","edited_text":"1"})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        assert_eq!(result.await.unwrap().unwrap(), "1 2");
        session.close();
    }

    #[tokio::test]
    async fn missing_edit_fails_instead_of_silently_using_the_original() {
        let (session, _events, mut server) = session_with_edit(true).await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        send(&mut server, "committed_transcript", "one").await;
        assert_eq!(
            result.await.unwrap().unwrap_err().code,
            AppErrorCode::AsrElFinalizeFailed
        );
        session.close();
    }

    #[tokio::test]
    async fn throttled_commit_reports_the_safe_reason_without_retrying() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        server.send(Message::Text(json!({"message_type":"commit_throttled","error":format!("Please commit less often; xi-api-key={}", config().api_key)}).to_string().into())).await.unwrap();
        let error = result.await.unwrap().unwrap_err();
        assert_eq!(error.code, AppErrorCode::AsrElRateLimited);
        let detail = error.detail.unwrap();
        assert!(detail.contains("Please commit less often"));
        assert!(!detail.contains("test-secret"));
        assert!(
            !matches!(server.next().await, Some(Ok(Message::Text(_)))),
            "do not retry a rejected commit on the closing connection"
        );
        session.close();
    }

    #[tokio::test]
    async fn warning_is_visible_and_does_not_end_the_session() {
        let (session, mut events, mut server) = session().await;
        events.recv().await;
        server
            .send(Message::Text(
                json!({"message_type":"warning","warning":"test-secret not retained"})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let Some(AsrEvent::Warning { error }) = events.recv().await else {
            panic!("expected warning")
        };
        assert_eq!(error.code, AppErrorCode::AsrElWarning);
        let detail = error.detail.unwrap_or_default();
        assert!(!detail.contains("test-secret"));
        assert!(detail.contains("not retained"));
        assert!(session.is_ready());
        session.close();
    }

    #[test]
    fn all_protocol_errors_keep_safe_reasons_and_setup_retry_policy() {
        for (kind, fatal, retryable) in [
            ("error", false, true),
            ("auth_error", true, false),
            ("quota_exceeded", true, false),
            ("commit_throttled", false, true),
            ("unaccepted_terms", true, false),
            ("rate_limited", false, true),
            ("queue_overflow", false, true),
            ("resource_exhausted", false, true),
            ("session_time_limit_exceeded", false, false),
            ("input_error", true, false),
            ("invalid_request", true, false),
            ("chunk_size_exceeded", true, false),
            ("insufficient_audio_activity", false, false),
            ("transcriber_error", false, true),
        ] {
            let (error, actual) = server_error(&json!({"message_type":kind,"error":"specific reason; xi-api-key=test-secret; token=other-secret"}), "test-secret").unwrap();
            assert_eq!(actual, fatal);
            let detail = error.detail.unwrap_or_default();
            assert!(detail.starts_with(&format!("kind={kind}")), "{kind}");
            assert!(detail.contains("specific reason"), "{kind}");
            assert!(!detail.contains("test-secret"), "{kind}");
            assert!(!detail.contains("other-secret"), "{kind}");
            assert_eq!(retryable_start_error(error.code), retryable, "{kind}");
        }
        // Config, auth, request, and premature-close failures are permanent
        // until the user changes something; never retry them blindly.
        for code in [
            AppErrorCode::AsrConfigMissing,
            AppErrorCode::AsrConfigInvalid,
            AppErrorCode::AsrElAuth,
            AppErrorCode::AsrElInvalidRequest,
            AppErrorCode::AsrElClosedEarly,
        ] {
            assert!(!retryable_start_error(code));
        }
        // Transient transport and server conditions justify one setup retry.
        for code in [
            AppErrorCode::AsrElConnectTimeout,
            AppErrorCode::AsrElConnectHttpError,
            AppErrorCode::AsrNetwork,
            AppErrorCode::AsrElRateLimited,
            AppErrorCode::AsrElQueueFull,
            AppErrorCode::AsrElUnavailable,
        ] {
            assert!(retryable_start_error(code));
        }
    }

    #[tokio::test]
    async fn vad_tail_commit_waits_for_out_of_order_edits() {
        let (session, _events, mut server) = session_with_options("vad", true).await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        assert_eq!(next_audio(&mut server).await["commit"], true);
        send(&mut server, "committed_transcript", "one").await;
        send(&mut server, "committed_transcript", "two").await;
        server
            .send(Message::Text(
                json!({"message_type":"edited_transcript","text":"two","edited_text":"2"})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        assert!(!result.is_finished());
        server
            .send(Message::Text(
                json!({"message_type":"edited_transcript","text":"one","edited_text":"1"})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        assert_eq!(result.await.unwrap().unwrap(), "1 2");
        session.close();
    }

    #[tokio::test]
    async fn vad_tail_throttling_is_not_mistaken_for_success_or_retried() {
        let (session, _events, mut server) = session_with_options("vad", false).await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        assert_eq!(next_audio(&mut server).await["commit"], true);
        send(&mut server, "committed_transcript", "earlier segment").await;
        server.send(Message::Text(json!({"message_type":"commit_throttled","error":"Commit request ignored: only 0.00s of uncommitted audio."}).to_string().into())).await.unwrap();
        assert_eq!(
            result.await.unwrap().unwrap_err().code,
            AppErrorCode::AsrElRateLimited
        );
        assert!(!matches!(server.next().await, Some(Ok(Message::Text(_)))));
        session.close();
    }

    #[tokio::test]
    async fn vad_tail_without_a_committed_result_fails_instead_of_pasting_a_draft() {
        let (session, _events, mut server) = session_with_options("vad", false).await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        assert_eq!(next_audio(&mut server).await["commit"], true);
        send(&mut server, "partial_transcript", "unconfirmed tail").await;
        assert_eq!(
            result.await.unwrap().unwrap_err().code,
            AppErrorCode::AsrElFinalizeFailed
        );
        session.close();
    }

    #[tokio::test]
    async fn nonzero_pending_audio_is_a_failure_not_a_successful_drain() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        server.send(Message::Text(json!({"message_type":"commit_throttled","error":"Commit request ignored: only 0.20s of uncommitted audio. You need at least 0.3s."}).to_string().into())).await.unwrap();
        server
            .close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame {
                code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Normal,
                reason: "commit_throttled".into(),
            }))
            .await
            .unwrap();
        assert!(result.await.unwrap().is_err());
        session.close();
    }

    #[tokio::test]
    async fn finish_rejects_further_audio_and_waits_for_server_confirmation() {
        let (session, _events, mut server) = session().await;
        session.append_audio(&[0.1; 1600]);
        let copy = Arc::clone(&session);
        let result = tokio::spawn(async move { copy.commit_and_await_final().await });
        next_audio(&mut server).await;
        next_audio(&mut server).await;
        session.append_audio(&[0.9; 1600]);
        send(&mut server, "committed_transcript", "only original audio").await;
        assert_eq!(result.await.unwrap().unwrap(), "only original audio");
        session.close();
    }

    /// Explicit opt-in: repository fixture only, paid keyterms/editing disabled.
    #[tokio::test]
    #[ignore = "requires ELEVENLABS_TEST_CONFIG and a paid API connection"]
    async fn live_vad_stop_protocol_trace() {
        let path = std::env::var("ELEVENLABS_TEST_CONFIG").expect("set config path");
        let config: crate::config::AppConfig =
            serde_norway::from_str(&std::fs::read_to_string(path).unwrap())
                .expect("invalid local config");
        // The selected model, read as a recording reads it.
        let registry = crate::config::fixtures::registry();
        let model = crate::config::resolve_active(&config, &registry, CapabilityKind::Asr)
            .expect("select an ElevenLabs model first");
        assert_eq!(
            model.engine(),
            Some("elevenlabs"),
            "select an ElevenLabs model first"
        );
        let mut config: ElevenLabsRealtimeConfig =
            ElevenLabsRealtimeConfig::settings(&model.merged())
                .expect("invalid ElevenLabs settings");
        assert!(!config.api_key.trim().is_empty(), "ElevenLabs key missing");
        config.commit_strategy = "vad".into();
        config.enable_keyterms = false;
        config.transcript_edit.clear();
        let wav = include_bytes!("../tests/fixtures/test-audio-short.wav");
        let mut offset = 12;
        let pcm = loop {
            let size = u32::from_le_bytes(wav[offset + 4..offset + 8].try_into().unwrap()) as usize;
            if &wav[offset..offset + 4] == b"data" {
                break &wav[offset + 8..offset + 8 + size];
            }
            offset += 8 + size + (size % 2);
        };
        let samples: Vec<f32> = pcm
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| i16::from_le_bytes(*v) as f32 / 32768.0)
            .collect();
        for silence_ms in [0_u64, 2500] {
            let (socket, _) = connect_async(request(&config, &[], ENDPOINT).unwrap())
                .await
                .expect("connect failed");
            let (mut sink, mut stream) = socket.split();
            let start = Instant::now();
            let reader = tokio::spawn(async move {
                let mut results = Vec::new();
                while let Some(Ok(message)) = stream.next().await {
                    if let Message::Text(text) = message {
                        let value: Value = serde_json::from_str(&text).unwrap();
                        eprintln!(
                            "TRACE +{}ms kind={} chars={} keys={:?}",
                            start.elapsed().as_millis(),
                            value["message_type"],
                            value["text"].as_str().unwrap_or("").chars().count(),
                            value.as_object().unwrap().keys().collect::<Vec<_>>()
                        );
                        results.push(value);
                    }
                }
                results
            });
            for chunk in samples.chunks(1600) {
                sink.send(audio_message(chunk, false)).await.unwrap();
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            for _ in 0..silence_ms / 100 {
                sink.send(audio_message(&[0.0; 1600], false)).await.unwrap();
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            eprintln!(
                "FINAL COMMIT +{}ms (silence {}ms)",
                start.elapsed().as_millis(),
                silence_ms
            );
            sink.send(audio_message(&[], true)).await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
            sink.close().await.unwrap();
            let values = timeout(Duration::from_secs(2), reader)
                .await
                .unwrap()
                .unwrap();
            assert!(
                values
                    .iter()
                    .any(|v| v["message_type"] == "committed_transcript"),
                "no committed results"
            );
        }
    }
    #[tokio::test]
    #[ignore = "requires explicit paid API access via ELEVENLABS_TEST_CONFIG"]
    async fn live_vad_final_output() {
        let path = std::env::var("ELEVENLABS_TEST_CONFIG").expect("set config path");
        let config: crate::config::AppConfig =
            serde_norway::from_str(&std::fs::read_to_string(path).unwrap())
                .expect("invalid local config");
        // The selected model, read as a recording reads it.
        let registry = crate::config::fixtures::registry();
        let model = crate::config::resolve_active(&config, &registry, CapabilityKind::Asr)
            .expect("select an ElevenLabs model first");
        assert_eq!(
            model.engine(),
            Some("elevenlabs"),
            "select an ElevenLabs model first"
        );
        let base: ElevenLabsRealtimeConfig = ElevenLabsRealtimeConfig::settings(&model.merged())
            .expect("invalid ElevenLabs settings");
        assert!(!base.api_key.trim().is_empty(), "ElevenLabs key missing");
        let wav = include_bytes!("../tests/fixtures/test-audio-short.wav");
        let mut offset = 12;
        let pcm = loop {
            let size = u32::from_le_bytes(wav[offset + 4..offset + 8].try_into().unwrap()) as usize;
            if &wav[offset..offset + 4] == b"data" {
                break &wav[offset + 8..offset + 8 + size];
            }
            offset += 8 + size + (size % 2);
        };
        let samples: Vec<f32> = pcm
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| i16::from_le_bytes(*v) as f32 / 32768.0)
            .collect();
        let mut cases = vec![(0_u64, false), (2500, false)];
        if std::env::var("ELEVENLABS_TEST_EDITING").as_deref() == Ok("1") {
            cases.push((0, true));
        }
        if std::env::var("ELEVENLABS_TEST_SINGLE").as_deref() == Ok("1") {
            cases.truncate(1);
        }
        for (silence, editing) in cases {
            let mut config = base.clone();
            config.commit_strategy = "vad".into();
            config.enable_keyterms = false;
            config.transcript_edit = if editing {
                "保留原始语言和专有名词，将最后的问号改为句号。".into()
            } else {
                String::new()
            };
            let (session, mut events) = connect_session(
                request(&config, &[], ENDPOINT).unwrap(),
                FINAL_WINDOW,
                config.api_key.clone(),
            )
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
            for chunk in samples.chunks(1600) {
                session.append_audio(chunk);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            for _ in 0..silence / 100 {
                session.append_audio(&[0.0; 1600]);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let stopped = Instant::now();
            let result = timeout(Duration::from_secs(12), session.commit_and_await_final())
                .await
                .unwrap();
            if result.is_err() {
                while let Ok(event) = events.try_recv() {
                    if let AsrEvent::Warning { error } | AsrEvent::Error { error, .. } = event {
                        eprintln!("LIVE detail: {:?}", error.detail);
                    }
                }
            }
            let text = result.unwrap();
            eprintln!(
                "LIVE final: silence={}ms editing={} stop_to_final={}ms chars={}",
                silence,
                editing,
                stopped.elapsed().as_millis(),
                text.chars().count()
            );
            assert!(!text.trim().is_empty());
            assert!(text.chars().count() < 100, "fixture appears duplicated");
            if editing {
                assert!(text.ends_with('。'));
            }
            session.close();
            while let Ok(event) = events.try_recv() {
                assert!(
                    !matches!(event, AsrEvent::Error { .. }),
                    "unexpected error event"
                );
            }
        }
    }
}
