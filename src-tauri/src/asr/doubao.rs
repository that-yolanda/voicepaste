use async_trait::async_trait;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
    MaybeTlsStream, WebSocketStream,
};
use uuid::Uuid;

use super::{AsrEngine, AsrEvent, AsrSession};
use crate::config::{default_bits, default_channel, default_format, default_rate, ResolvedModel};
use crate::errors::{AppError, AppErrorCode};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoubaoStreamingConfig {
    #[serde(default = "default_doubao_url")]
    pub url: String,
    /// Which recognition mode the model asks for: "bigmodel_async" (live) or
    /// "bigmodel_nostream" (sentence). Kept apart from the provider's base URL.
    #[serde(default = "default_recognition_mode")]
    pub recognition_mode: String,
    /// Doubao console auth mode: "legacy" = App ID + Access Token,
    /// "v2" = single API Key (new Volcengine console). Defaults to legacy.
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default = "default_doubao_resource_id")]
    pub resource_id: String,
    /// New-console API Key (sent as X-Api-Key). Used only when auth_mode == "v2".
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_rate")]
    pub rate: u32,
    #[serde(default = "default_bits")]
    pub bits: u32,
    #[serde(default = "default_channel")]
    pub channel: u32,
    #[serde(default = "default_model_name")]
    pub model_name: String,
    #[serde(default = "default_doubao_model_version")]
    pub model_version: String,
    #[serde(default = "default_operation")]
    pub operation: String,
    #[serde(default)]
    pub sequence: u32,
    #[serde(default)]
    pub language: String,
    #[serde(default = "default_true")]
    pub enable_ddc: bool,
    #[serde(default = "default_true")]
    pub enable_itn: bool,
    #[serde(default)]
    pub enable_nonstream: bool,
    #[serde(default = "default_true")]
    pub enable_punc: bool,
    #[serde(default = "default_true")]
    pub show_utterances: bool,
    #[serde(default = "default_result_type")]
    pub result_type: String,
    #[serde(default)]
    pub end_window_size: Option<u32>,
    #[serde(default)]
    pub force_to_speech_time: Option<u32>,
    #[serde(default = "default_accelerate_score")]
    pub accelerate_score: Option<u32>,
    #[serde(default)]
    pub vad_segment_duration: Option<u32>,
    #[serde(default = "default_true_opt")]
    pub enable_accelerate_text: Option<bool>,
    #[serde(default = "default_ssd_version")]
    pub ssd_version: String,
    #[serde(default = "default_zh_variant")]
    pub output_zh_variant: String,
    #[serde(default = "default_empty_corpus")]
    pub corpus: Option<serde_norway::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionConfig {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub auth_mode: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub resource_id: String,
    #[serde(default)]
    pub api_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioConfig {
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_rate")]
    pub rate: u32,
    #[serde(default = "default_bits")]
    pub bits: u32,
    #[serde(default = "default_channel")]
    pub channel: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestConfig {
    #[serde(default = "default_model_name")]
    pub model_name: String,
    #[serde(default)]
    pub model_version: String,
    #[serde(default = "default_operation")]
    pub operation: String,
    #[serde(default)]
    pub sequence: u32,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default = "default_true")]
    pub enable_itn: bool,
    #[serde(default = "default_true")]
    pub enable_punc: bool,
    #[serde(default = "default_true")]
    pub enable_ddc: bool,
    #[serde(default = "default_true")]
    pub show_utterances: bool,
    #[serde(default = "default_result_type")]
    pub result_type: String,
    #[serde(default)]
    pub end_window_size: Option<u32>,
    #[serde(default)]
    pub force_to_speech_time: Option<u32>,
    #[serde(default)]
    pub accelerate_score: Option<u32>,
    #[serde(default)]
    pub vad_segment_duration: Option<u32>,
    #[serde(default)]
    pub enable_nonstream: Option<bool>,
    #[serde(default)]
    pub enable_accelerate_text: Option<bool>,
    #[serde(default)]
    pub ssd_version: Option<String>,
    #[serde(default)]
    pub output_zh_variant: Option<String>,
    #[serde(default)]
    pub corpus: Option<serde_norway::Value>,
}

fn default_model_name() -> String {
    "bigmodel".to_string()
}
fn default_operation() -> String {
    "submit".to_string()
}
fn default_result_type() -> String {
    "full".to_string()
}

fn default_doubao_url() -> String {
    "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async".to_string()
}
fn default_recognition_mode() -> String {
    "bigmodel_async".to_string()
}
fn default_doubao_resource_id() -> String {
    "volc.seedasr.sauc.duration".to_string()
}
fn default_auth_mode() -> String {
    "legacy".to_string()
}
fn default_doubao_model_version() -> String {
    "400".to_string()
}
fn default_accelerate_score() -> Option<u32> {
    Some(10)
}
fn default_true() -> bool {
    true
}

fn default_true_opt() -> Option<bool> {
    Some(true)
}
fn default_ssd_version() -> String {
    "200".to_string()
}
fn default_zh_variant() -> String {
    "off".to_string()
}
fn default_empty_corpus() -> Option<serde_norway::Value> {
    Some(serde_norway::Value::Mapping(serde_norway::Mapping::new()))
}

impl DoubaoStreamingConfig {
    /// Read the settings of a model from what [`crate::config::resolve`]
    /// layers for it: the catalog's request parameters under the user's, then
    /// the provider's credentials.
    ///
    /// The provider's address is a base. Which of the two recognition modes is
    /// asked for is the entry's own `recognition_mode` parameter, so a model
    /// entry, or the catalog, names a mode and the provider names the host.
    pub(crate) fn settings(model: &ResolvedModel) -> Result<Self, AppError> {
        let requested = model
            .params()
            .get("recognition_mode")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|mode| !mode.is_empty())
            .unwrap_or("bigmodel_async");
        let mode = match requested {
            "bigmodel_async" => "bigmodel_async",
            "bigmodel_nostream" => "bigmodel_nostream",
            _ => {
                return Err(AppError::new(AppErrorCode::AsrConfigFieldInvalid)
                    .with_param("field", "recognition_mode"))
            }
        };
        // An address that already names a mode would be asked for as
        // `<mode>/<mode>`.
        let base = model.credential("url").unwrap_or_default().trim();
        if ["bigmodel_async", "bigmodel_nostream"]
            .iter()
            .any(|mode| base.trim_end_matches('/').ends_with(mode))
        {
            return Err(
                AppError::new(AppErrorCode::AsrConfigFieldInvalid).with_param("field", "url")
            );
        }
        let mut merged = model.merged();
        if let Some(target) = merged.as_object_mut() {
            target.insert(
                "url".into(),
                json!(format!("{}/{}", base.trim_end_matches('/'), mode)),
            );
            target.insert("recognition_mode".into(), json!(mode));
        }
        serde_json::from_value(merged).map_err(|_| AppError::new(AppErrorCode::AsrConfigInvalid))
    }

    pub fn to_connection_config(&self) -> ConnectionConfig {
        ConnectionConfig {
            url: self.url.clone(),
            auth_mode: self.auth_mode.clone(),
            app_id: self.app_id.clone(),
            access_token: self.access_token.clone(),
            resource_id: self.resource_id.clone(),
            api_key: self.api_key.clone(),
        }
    }

    pub fn to_audio_config(&self) -> AudioConfig {
        AudioConfig {
            format: self.format.clone(),
            rate: self.rate,
            bits: self.bits,
            channel: self.channel,
        }
    }

    pub fn to_request_config(&self) -> RequestConfig {
        RequestConfig {
            model_name: self.model_name.clone(),
            model_version: self.model_version.clone(),
            operation: self.operation.clone(),
            sequence: self.sequence,
            language: if self.language.trim().is_empty() {
                None
            } else {
                Some(self.language.clone())
            },
            enable_itn: self.enable_itn,
            enable_punc: self.enable_punc,
            enable_ddc: self.enable_ddc,
            show_utterances: self.show_utterances,
            result_type: self.result_type.clone(),
            end_window_size: self.end_window_size,
            force_to_speech_time: self.force_to_speech_time,
            accelerate_score: self.accelerate_score,
            vad_segment_duration: self.vad_segment_duration,
            enable_nonstream: Some(self.enable_nonstream),
            enable_accelerate_text: self.enable_accelerate_text,
            ssd_version: {
                let v = self.ssd_version.trim();
                if v.is_empty() {
                    None
                } else {
                    Some(self.ssd_version.clone())
                }
            },
            output_zh_variant: {
                let v = self.output_zh_variant.trim();
                if v.is_empty() {
                    None
                } else {
                    Some(self.output_zh_variant.clone())
                }
            },
            corpus: self.corpus.clone(),
        }
    }
}

impl Default for DoubaoStreamingConfig {
    fn default() -> Self {
        Self {
            url: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async".to_string(),
            recognition_mode: "bigmodel_async".to_string(),
            auth_mode: "legacy".to_string(),
            app_id: String::new(),
            access_token: String::new(),
            resource_id: "volc.seedasr.sauc.duration".to_string(),
            api_key: String::new(),
            format: default_format(),
            rate: default_rate(),
            bits: default_bits(),
            channel: default_channel(),
            model_name: default_model_name(),
            model_version: "400".to_string(),
            operation: default_operation(),
            sequence: 0,
            language: String::new(),
            enable_ddc: true,
            enable_itn: true,
            enable_nonstream: false,
            enable_punc: true,
            show_utterances: true,
            result_type: default_result_type(),
            end_window_size: None,
            force_to_speech_time: None,
            accelerate_score: Some(10),
            vad_segment_duration: None,
            enable_accelerate_text: Some(true),
            ssd_version: "200".to_string(),
            output_zh_variant: "off".to_string(),
            corpus: Some(serde_norway::Value::Mapping(serde_norway::Mapping::new())),
        }
    }
}

// ---------------------------------------------------------------------------
// Binary protocol helpers
// ---------------------------------------------------------------------------

/// Doubao ASR binary framing protocol byte (always 0x11).
const PROTOCOL_BYTE: u8 = 0x11;
/// Message type 0x01: full client request (initial JSON config, gzip-compressed).
const MSG_TYPE_FULL_REQUEST: u8 = 0x01;
/// Message type 0x02: audio-only chunk (raw PCM, no compression).
const MSG_TYPE_AUDIO_ONLY: u8 = 0x02;
/// Message type 0x09: server acknowledgment.
const MSG_TYPE_ACK: u8 = 0x09;
/// Message type 0x0f: server error.
const MSG_TYPE_ERROR: u8 = 0x0f;

/// Build the 4-byte binary header for the Doubao ASR protocol.
fn build_header(message_type: u8, flags: u8, serialization: u8, compression: u8) -> [u8; 4] {
    [
        PROTOCOL_BYTE,
        (message_type << 4) | (flags & 0x0f),
        (serialization << 4) | (compression & 0x0f),
        0x00,
    ]
}

/// Encode a full client request (initial message with JSON payload, gzip compressed).
fn encode_full_client_request(payload: &Value) -> Vec<u8> {
    let json_str = match serde_json::to_string(payload) {
        Ok(s) => s,
        Err(e) => {
            log_asr!(
                error,
                "encode_full_client_request: JSON serialize failed: {}",
                e
            );
            return Vec::new();
        }
    };
    let payload_bytes = json_str.as_bytes();

    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    use std::io::Write;
    if let Err(e) = encoder.write_all(payload_bytes) {
        log_asr!(
            error,
            "encode_full_client_request: gzip write failed: {}",
            e
        );
        return Vec::new();
    }
    let gzipped = match encoder.finish() {
        Ok(v) => v,
        Err(e) => {
            log_asr!(
                error,
                "encode_full_client_request: gzip finish failed: {}",
                e
            );
            return Vec::new();
        }
    };

    let header = build_header(MSG_TYPE_FULL_REQUEST, 0x00, 0x01, 0x01);
    let payload_size = (gzipped.len() as u32).to_be_bytes();

    let mut result = Vec::with_capacity(4 + 4 + gzipped.len());
    result.extend_from_slice(&header);
    result.extend_from_slice(&payload_size);
    result.extend_from_slice(&gzipped);
    result
}

/// Encode an audio-only request (raw PCM data, no compression).
fn encode_audio_only_request(audio: &[u8], is_last: bool) -> Vec<u8> {
    let flags: u8 = if is_last { 0x02 } else { 0x00 };
    let header = build_header(MSG_TYPE_AUDIO_ONLY, flags, 0x00, 0x00);
    let payload_size = (audio.len() as u32).to_be_bytes();

    let mut result = Vec::with_capacity(4 + 4 + audio.len());
    result.extend_from_slice(&header);
    result.extend_from_slice(&payload_size);
    result.extend_from_slice(audio);
    result
}

/// Parse a binary server response frame.
pub(crate) fn parse_server_response(buffer: &[u8]) -> Option<Value> {
    let mut payload = parse_server_payload(buffer)?;
    if buffer[1] >> 4 == MSG_TYPE_ACK && buffer[1] & 0x02 != 0 {
        payload
            .as_object_mut()?
            .insert("is_last_package".to_string(), json!(true));
    }
    Some(payload)
}

fn parse_server_payload(buffer: &[u8]) -> Option<Value> {
    if buffer.len() < 8 || buffer[0] >> 4 != 1 || buffer[0] & 0x0f == 0 {
        return None;
    }

    let header_byte0 = buffer[0];
    let header_byte1 = buffer[1];
    let header_byte2 = buffer[2];
    let message_type = (header_byte1 >> 4) & 0x0f;
    let message_flags = header_byte1 & 0x0f;
    let mut offset = ((header_byte0 & 0x0f) as usize) * 4;

    // Error message type
    if message_type == MSG_TYPE_ERROR {
        if buffer.len() < offset + 8 {
            return None;
        }

        let error_code = u32::from_be_bytes([
            buffer[offset],
            buffer[offset + 1],
            buffer[offset + 2],
            buffer[offset + 3],
        ]);
        offset += 4;
        let error_size = u32::from_be_bytes([
            buffer[offset],
            buffer[offset + 1],
            buffer[offset + 2],
            buffer[offset + 3],
        ]);
        offset += 4;

        if buffer.len() < offset + error_size as usize {
            return None;
        }

        let error_text = String::from_utf8_lossy(&buffer[offset..offset + error_size as usize])
            .trim()
            .to_string();

        return match serde_json::from_str::<Value>(&error_text) {
            Ok(mut parsed) => {
                if let Some(obj) = parsed.as_object_mut() {
                    obj.insert("code".to_string(), json!(error_code));
                }
                Some(parsed)
            }
            Err(_) => Some(json!({
                "code": error_code,
                "message": error_text,
            })),
        };
    }

    // Sequence and event fields are present only when their flag bits are set.
    if message_flags & 0x01 != 0 {
        offset += 4;
    }
    if message_flags & 0x04 != 0 {
        offset += 4;
    }

    if buffer.len() < offset + 4 {
        return None;
    }

    let payload_size = u32::from_be_bytes([
        buffer[offset],
        buffer[offset + 1],
        buffer[offset + 2],
        buffer[offset + 3],
    ]);
    offset += 4;

    if buffer.len() < offset + payload_size as usize {
        return None;
    }

    let compression = header_byte2 & 0x0f;
    let serialization = (header_byte2 >> 4) & 0x0f;
    let payload_data = &buffer[offset..offset + payload_size as usize];

    let payload = if compression == 0x01 {
        let mut decoder = GzDecoder::new(payload_data);
        let mut decompressed = Vec::new();
        use std::io::Read;
        if decoder.read_to_end(&mut decompressed).is_ok() {
            decompressed
        } else {
            payload_data.to_vec()
        }
    } else {
        payload_data.to_vec()
    };

    if serialization == 0x01 {
        let text = String::from_utf8_lossy(&payload).trim().to_string();
        if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
            return Some(parsed);
        }

        // Try to extract JSON from the text
        if let Some(start) = text.find('{') {
            if let Some(end) = text.rfind('}') {
                if end > start {
                    if let Ok(parsed) = serde_json::from_str::<Value>(&text[start..=end]) {
                        return Some(parsed);
                    }
                }
            }
        }

        Some(json!({ "raw_text": text }))
    } else {
        Some(json!({
            "messageType": message_type,
            "messageFlags": message_flags,
            "raw_payload": format!("[{} bytes]", payload.len()),
        }))
    }
}

// ---------------------------------------------------------------------------
// Request building helpers
// ---------------------------------------------------------------------------

/// Check if a YAML value is effectively empty.
fn is_empty_yaml_value(value: &serde_norway::Value) -> bool {
    match value {
        serde_norway::Value::Null => true,
        serde_norway::Value::String(text) => text.trim().is_empty(),
        serde_norway::Value::Sequence(items) => items.is_empty(),
        serde_norway::Value::Mapping(items) => items.is_empty(),
        _ => false,
    }
}

fn parse_context_hotwords(value: &serde_norway::Value) -> Vec<Value> {
    match value {
        serde_norway::Value::String(text) => text
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(|word| json!({ "word": word }))
            .collect(),
        serde_norway::Value::Sequence(items) => items
            .iter()
            .filter_map(|item| {
                if let Some(word) = item.as_str().map(str::trim).filter(|word| !word.is_empty()) {
                    return Some(json!({ "word": word }));
                }
                let word = item
                    .as_mapping()
                    .and_then(|map| map.get(serde_norway::Value::String("word".to_string())))
                    .and_then(|word| word.as_str())
                    .map(str::trim)
                    .filter(|word| !word.is_empty())?;
                Some(json!({ "word": word }))
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn build_api_request_body(
    audio_config: &AudioConfig,
    request_config: &RequestConfig,
    hotwords: &[String],
) -> Value {
    let mut audio = serde_json::Map::new();
    audio.insert("format".to_string(), json!(audio_config.format));
    audio.insert("rate".to_string(), json!(audio_config.rate));
    audio.insert("bits".to_string(), json!(audio_config.bits));
    audio.insert("channel".to_string(), json!(audio_config.channel));

    let mut request = serde_json::Map::new();
    request.insert("model_name".to_string(), json!(request_config.model_name));
    request.insert(
        "model_version".to_string(),
        json!(request_config.model_version),
    );
    request.insert("operation".to_string(), json!(request_config.operation));
    request.insert("sequence".to_string(), json!(request_config.sequence));
    if let Some(language) = request_config
        .language
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        let language = match language {
            "zh" | "zho" | "cmn" => "zh-CN",
            "en" | "eng" => "en-US",
            "ja" | "jpn" => "ja-JP",
            "ko" | "kor" => "ko-KR",
            "yue" => "yue-CN",
            "pl" | "pol" => "pl-PL",
            "id" | "ind" => "id-ID",
            "es" | "spa" => "es-MX",
            "pt" | "por" => "pt-BR",
            "de" | "deu" => "de-DE",
            "fr" | "fra" => "fr-FR",
            "fil" => "fil-PH",
            "ms" | "msa" => "ms-MY",
            "th" | "tha" => "th-TH",
            "ar" | "ara" => "ar-SA",
            "it" | "ita" => "it-IT",
            "bn" | "ben" => "bn-BD",
            "el" | "ell" => "el-GR",
            "nl" | "nld" => "nl-NL",
            "ru" | "rus" => "ru-RU",
            "tr" | "tur" => "tr-TR",
            "vi" | "vie" => "vi-VN",
            "ro" | "ron" => "ro-RO",
            "ne" | "nep" => "ne-NP",
            "uk" | "ukr" => "uk-UA",
            other => other,
        };
        audio.insert("language".to_string(), json!(language));
    }
    request.insert("enable_itn".to_string(), json!(request_config.enable_itn));
    request.insert("enable_punc".to_string(), json!(request_config.enable_punc));
    request.insert("enable_ddc".to_string(), json!(request_config.enable_ddc));
    request.insert(
        "show_utterances".to_string(),
        json!(request_config.show_utterances),
    );
    // The receiver consumes cumulative snapshots, including for saved legacy configs.
    request.insert("result_type".to_string(), json!("full"));

    if let Some(v) = request_config.end_window_size {
        request.insert("end_window_size".to_string(), json!(v));
    }
    if let Some(v) = request_config.force_to_speech_time {
        request.insert("force_to_speech_time".to_string(), json!(v));
    }
    if let Some(v) = request_config.accelerate_score {
        request.insert("accelerate_score".to_string(), json!(v));
    }
    if request_config.end_window_size.is_none() {
        if let Some(v) = request_config.vad_segment_duration {
            request.insert("vad_segment_duration".to_string(), json!(v));
        }
    }
    if let Some(v) = request_config.enable_nonstream {
        request.insert("enable_nonstream".to_string(), json!(v));
    }
    if let Some(v) = request_config.enable_accelerate_text {
        request.insert("enable_accelerate_text".to_string(), json!(v));
    }
    // "off" means no conversion → omit the field so the server keeps simplified output.
    if let Some(v) = request_config
        .output_zh_variant
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "off")
    {
        request.insert("output_zh_variant".to_string(), json!(v));
    }
    let mut context_hotwords: Vec<Value> = hotwords
        .iter()
        .map(|word| crate::hotword::strip_weight(word))
        .filter(|word| !word.is_empty())
        .map(|word| json!({ "word": word }))
        .collect();

    if let Some(corpus_value) = &request_config.corpus {
        if let Some(corpus) = corpus_value.as_mapping() {
            let mut corpus_json = serde_json::Map::new();

            for (key, value) in corpus {
                let Some(key) = key.as_str() else {
                    continue;
                };
                if key == "context_hotwords" {
                    context_hotwords.extend(parse_context_hotwords(value));
                    continue;
                }
                if is_empty_yaml_value(value) {
                    continue;
                }
                if let Ok(json_value) = serde_json::to_value(value) {
                    if !json_value.is_null() {
                        corpus_json.insert(key.to_string(), json_value);
                    }
                }
            }

            if !corpus_json.is_empty() {
                request.insert("corpus".to_string(), Value::Object(corpus_json));
            }
        }
    }

    if !context_hotwords.is_empty() {
        let corpus = request
            .entry("corpus".to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(corpus_json) = corpus.as_object_mut() {
            // Context is a serialized JSON object; preserve its other hints.
            let mut context = corpus_json
                .get("context")
                .and_then(Value::as_str)
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            let mut words = context
                .get("hotwords")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            words.extend(context_hotwords);
            let mut seen = std::collections::HashSet::new();
            words.retain(|item| {
                item.get("word")
                    .and_then(Value::as_str)
                    .is_some_and(|word| seen.insert(word.trim().to_string()))
            });
            context["hotwords"] = json!(words);
            corpus_json.insert("context".to_string(), json!(context.to_string()));
        }
    }

    json!({
        "user": {
            "uid": format!("voice_overlay_{}", Uuid::new_v4()),
            "did": "tauri_desktop",
            "platform": if cfg!(target_os = "macos") { "macOS/Tauri" } else { "Windows/Tauri" },
            "sdk_version": "0.1.0",
            "app_version": "0.1.0",
        },
        "audio": audio,
        "request": request,
    })
}

// ---------------------------------------------------------------------------
// Text utilities
// ---------------------------------------------------------------------------

/// Clean ASR text: remove extra spaces between CJK characters.
fn clean_asr_text(text: &str) -> String {
    let re = regex::Regex::new(r"([\u{4e00}-\u{9fa5}])\s+([\u{4e00}-\u{9fa5}])").unwrap();
    let mut result = text.to_string();
    loop {
        let next = re.replace_all(&result, "$1$2").to_string();
        if next == result {
            break;
        }
        result = next;
    }
    result
}

/// Check if raw ASR text should be ignored (empty, UUID, or connect ID).
fn is_ignorable_raw_text(text: &str, connect_id: &str) -> bool {
    let normalized = text.trim();
    if normalized.is_empty() {
        return true;
    }
    if normalized == connect_id {
        return true;
    }
    // UUID pattern check
    if Uuid::parse_str(normalized).is_ok() {
        return true;
    }
    false
}

/// Missing Doubao connection field. The caller's model says where the field
/// is kept, so the error names the bare key.
fn asr_config_missing(field: &str) -> AppError {
    AppError::new(AppErrorCode::AsrConfigMissing).with_param("field", field)
}

/// Classify a transport/server error string into a typed `AppError`. The
/// original (already redacted) text — including any server code number — is
/// preserved as `detail`.
fn normalize_error_message(error: &str) -> AppError {
    if error.contains("401") || error.contains("403") {
        return AppError::new(AppErrorCode::AsrAuthFailed).with_detail(error);
    }
    if error.contains("ENOTFOUND") || error.contains("ECONNREFUSED") {
        return AppError::new(AppErrorCode::AsrNetwork).with_detail(error);
    }
    if error.contains("45000001") {
        return AppError::new(AppErrorCode::AsrRequestInvalid).with_detail(error);
    }
    if error.contains("45000081") {
        return AppError::new(AppErrorCode::AsrTimeout).with_detail(error);
    }
    AppError::new(AppErrorCode::AsrServerError).with_detail(error)
}

/// Classify a Doubao ASR error code as fatal (unrecoverable by reconnect) or
/// transient. Parameter-invalid errors won't recover by reconnecting; server-side
/// timeouts / busy errors and network drops are transient.
fn is_fatal_asr_code(code: u64) -> bool {
    matches!(code, 45000001 | 45000002)
}

/// Resolve the effective Doubao auth mode.
///
/// Explicit "v2" wins. For the default/legacy setting, fall back to v2 when the
/// legacy credentials (app_id) are absent but an api_key is present — this lets a
/// new user who filled only an api_key (no persisted auth_mode, no legacy creds)
/// authenticate without first toggling the UI switch.
fn effective_auth_mode(auth_mode: &str, app_id: &str, api_key: &str) -> &'static str {
    if auth_mode.trim() == "v2" {
        return "v2";
    }
    if app_id.trim().is_empty() && !api_key.trim().is_empty() {
        return "v2";
    }
    "legacy"
}

// ---------------------------------------------------------------------------
// WebSocket sink type alias
// ---------------------------------------------------------------------------

type WsSink = futures_util::stream::SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, Message>;

/// A frame to write to the WebSocket, serialized through a single writer task.
enum WsWrite {
    /// A non-last audio frame.
    Audio(Vec<u8>),
    /// The last-packet (commit) frame. The writer drops any audio enqueued after
    /// it, so the server never sees a packet past the final one.
    Last(Vec<u8>),
    /// Close the connection.
    Close,
}

// ---------------------------------------------------------------------------
// DoubaoEngine — AsrEngine implementation
// ---------------------------------------------------------------------------

/// Doubao (ByteDance) ASR engine using WebSocket binary protocol.
pub struct DoubaoEngine {
    connection: ConnectionConfig,
    audio_config: AudioConfig,
    request_config: RequestConfig,
}

impl DoubaoEngine {
    pub fn new(
        connection: ConnectionConfig,
        audio_config: AudioConfig,
        request_config: RequestConfig,
    ) -> Self {
        Self {
            connection,
            audio_config,
            request_config,
        }
    }
}

#[async_trait]
impl AsrEngine for DoubaoEngine {
    async fn create_session(
        &self,
        hotwords: &[String],
    ) -> Result<(Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>), AppError> {
        self.create_session_with_ack(hotwords, None).await
    }
}

impl DoubaoEngine {
    pub(super) async fn create_session_with_ack(
        &self,
        hotwords: &[String],
        mut ack: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> Result<(Box<dyn AsrSession>, mpsc::UnboundedReceiver<AsrEvent>), AppError> {
        // Validate required fields (common to both auth modes)
        if self.connection.url.is_empty() {
            return Err(asr_config_missing("url"));
        }
        if self.connection.resource_id.is_empty() {
            return Err(asr_config_missing("resource_id"));
        }

        // Resolve auth mode: explicit v2 wins; otherwise a new user with only an
        // api_key (no legacy app_id) is treated as v2 so the UI toggle isn't required.
        let mode = effective_auth_mode(
            &self.connection.auth_mode,
            &self.connection.app_id,
            &self.connection.api_key,
        );

        if mode == "legacy" {
            if self.connection.app_id.is_empty() {
                return Err(asr_config_missing("app_id"));
            }
            if self.connection.access_token.is_empty() {
                return Err(asr_config_missing("access_token"));
            }
        } else if self.connection.api_key.is_empty() {
            return Err(asr_config_missing("api_key"));
        }

        let credentials = [
            self.connection.api_key.clone(),
            self.connection.access_token.clone(),
            self.connection.app_id.clone(),
            self.connection.url.clone(),
        ];
        let safe_detail = move |text: &str| {
            crate::logger::redact_credentials(
                text,
                &[
                    &credentials[0],
                    &credentials[1],
                    &credentials[2],
                    &credentials[3],
                ],
            )
        };
        let connect_id = Uuid::new_v4().to_string();

        // Build URL with request_id
        let mut url = url::Url::parse(&self.connection.url).map_err(|e| {
            AppError::new(AppErrorCode::AsrNetwork).with_detail(format!("Invalid ASR URL: {e}"))
        })?;
        url.query_pairs_mut().append_pair("request_id", &connect_id);

        // Build request with custom headers
        let mut request = url.as_str().into_client_request().map_err(|e| {
            AppError::new(AppErrorCode::AsrNetwork).with_detail(format!(
                "Failed to create WebSocket request: {}",
                safe_detail(&e.to_string())
            ))
        })?;

        let headers = request.headers_mut();
        // Common headers for both auth modes.
        headers.insert(
            "X-Api-Resource-Id",
            self.connection.resource_id.parse().unwrap(),
        );
        headers.insert("X-Api-Connect-Id", connect_id.parse().unwrap());
        headers.insert("X-Api-Request-Id", connect_id.parse().unwrap());

        if mode == "v2" {
            // New Volcengine console: single API Key auth.
            headers.insert("X-Api-Key", self.connection.api_key.parse().unwrap());
            headers.insert("X-Api-Sequence", "-1".parse().unwrap());
            log_asr!(info, "ASR auth mode: v2 (X-Api-Key)");
        } else {
            // Legacy console: App ID + Access Token pair.
            headers.insert("X-Api-App-Key", self.connection.app_id.parse().unwrap());
            headers.insert(
                "X-Api-Access-Key",
                self.connection.access_token.parse().unwrap(),
            );
            log_asr!(info, "ASR auth mode: legacy (App-Key/Access-Key)");
        }

        // Connect with a bounded timeout. Without it a stalled handshake relies on
        // the OS-level TCP timeout (tens of seconds); the caller retries instead.
        let (ws_stream, _) =
            match tokio::time::timeout(std::time::Duration::from_secs(5), connect_async(request))
                .await
            {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => {
                    return Err(AppError::new(AppErrorCode::AsrNetwork).with_detail(format!(
                        "ASR WebSocket connection failed: {}",
                        safe_detail(&e.to_string())
                    )))
                }
                Err(_) => return Err(AppError::new(AppErrorCode::AsrTimeout)),
            };

        let (sink, mut stream) = ws_stream.split();

        // Send initial request
        let mut request_config = self.request_config.clone();
        if url.path().ends_with("/bigmodel_nostream") {
            request_config.enable_nonstream = None;
            request_config.enable_accelerate_text = None;
            request_config.accelerate_score = None;
        } else {
            request_config.language = None;
        }
        let request_body = build_api_request_body(&self.audio_config, &request_config, hotwords);
        log_asr!(
            debug,
            "ASR init request: {}",
            serde_json::to_string_pretty(&request_body).unwrap_or_default()
        );
        let init_frame = encode_full_client_request(&request_body);
        let mut sink = sink;
        sink.send(Message::Binary(init_frame.into()))
            .await
            .map_err(|e| {
                AppError::new(AppErrorCode::AsrNetwork).with_detail(format!(
                    "Failed to send ASR init request: {}",
                    safe_detail(&e.to_string())
                ))
            })?;

        // Create session state
        let is_ready = Arc::new(AtomicBool::new(true));
        let is_committed = Arc::new(AtomicBool::new(false));
        let final_text: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let partial_text: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let latest_result_text: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let commit_tx: Arc<Mutex<Option<tokio::sync::oneshot::Sender<String>>>> =
            Arc::new(Mutex::new(None));

        // Dedicated writer task: a single FIFO consumer of the sink. Keeps frames
        // ordered and drops any audio enqueued after the last packet, so the server
        // never sees a packet past the final one (which it rejects).
        let (writer_tx, mut writer_rx) = mpsc::unbounded_channel::<WsWrite>();
        tokio::spawn(async move {
            let mut sink: WsSink = sink;
            let mut last_sent = false;
            while let Some(msg) = writer_rx.recv().await {
                match msg {
                    WsWrite::Audio(bytes) => {
                        if last_sent {
                            continue;
                        }
                        if sink.send(Message::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                    }
                    WsWrite::Last(bytes) => {
                        if last_sent {
                            continue;
                        }
                        last_sent = true;
                        let _ = sink.send(Message::Binary(bytes.into())).await;
                    }
                    WsWrite::Close => {
                        let _ = sink.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
        });

        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let session = DoubaoSession {
            is_ready: is_ready.clone(),
            is_committed: is_committed.clone(),
            writer_tx,
            commit_tx: commit_tx.clone(),
        };

        // Spawn message handler task
        let response_writer_tx = session.writer_tx.clone();
        let event_tx_clone = event_tx.clone();
        tokio::spawn(async move {
            while let Some(msg) = stream.next().await {
                match msg {
                    Ok(Message::Binary(data)) => {
                        let buffer = data.as_ref();
                        if let Some(payload) = parse_server_response(buffer) {
                            let is_last = payload
                                .get("is_last_package")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            // Debug: log non-audio response payloads to diagnose ASR errors
                            if payload.get("raw_text").is_none() {
                                log_asr!(
                                    debug,
                                    "Server response: {}",
                                    safe_detail(
                                        &serde_json::to_string(&payload).unwrap_or_default()
                                    )
                                );
                            }

                            // Error response
                            if let Some(code) = payload.get("code").and_then(|v| v.as_u64()) {
                                if code != 20000000 {
                                    log_asr!(warn, "Binary response error code: {}", code);
                                    let error = payload
                                        .get("message")
                                        .or_else(|| payload.get("msg"))
                                        .or_else(|| payload.get("error"))
                                        .and_then(|v| v.as_str())
                                        .map(|m| {
                                            AppError::new(AppErrorCode::AsrServerError).with_detail(
                                                format!("code {code}: {}", safe_detail(m)),
                                            )
                                        })
                                        .unwrap_or_else(|| {
                                            AppError::new(AppErrorCode::AsrServerError)
                                                .with_detail(format!("code {code}"))
                                        });
                                    let _ = event_tx_clone.send(AsrEvent::Error {
                                        error,
                                        fatal: is_fatal_asr_code(code),
                                    });
                                    // If a commit is waiting, resolve it now with the
                                    // best text we have instead of blocking until the
                                    // 5s timeout (the socket is about to be reset).
                                    if is_committed.load(Ordering::SeqCst) {
                                        if let Some(tx) = commit_tx.lock().await.take() {
                                            let latest = latest_result_text.lock().await.clone();
                                            let ft = final_text.lock().await.clone();
                                            let _ = tx.send(if latest.is_empty() {
                                                ft
                                            } else {
                                                latest
                                            });
                                        }
                                    }
                                    continue;
                                }
                            }

                            if buffer[1] >> 4 == MSG_TYPE_ACK {
                                if let Some(tx) = ack.take() {
                                    let _ = tx.send(());
                                }
                            }

                            if let Some(raw_text) = payload.get("raw_text").and_then(|v| v.as_str())
                            {
                                let cleaned = clean_asr_text(raw_text.trim());
                                if is_ignorable_raw_text(&cleaned, &connect_id) {
                                    continue;
                                }
                                if !cleaned.is_empty() {
                                    let committed =
                                        is_committed.load(std::sync::atomic::Ordering::SeqCst);
                                    if committed {
                                        *final_text.lock().await = cleaned.to_string();
                                        let _ = event_tx_clone.send(AsrEvent::Transcript {
                                            final_text: cleaned.to_string(),
                                            partial_text: String::new(),
                                        });
                                    } else {
                                        *partial_text.lock().await = cleaned.to_string();
                                        let ft = final_text.lock().await.clone();
                                        let pt = cleaned.to_string();
                                        let _ = event_tx_clone.send(AsrEvent::Transcript {
                                            final_text: ft,
                                            partial_text: pt,
                                        });
                                    }
                                }
                                if !is_last {
                                    continue;
                                }
                            }

                            // Handle different response types
                            if payload.get("messageType").is_some()
                                && payload.get("result").is_none()
                                && payload.get("raw_text").is_none()
                                && payload.get("code").is_none()
                                && !is_last
                            {
                                // Non-result frame, skip
                                continue;
                            }

                            // Result response
                            if let Some(result) = payload.get("result") {
                                let result_text = clean_asr_text(
                                    result
                                        .get("text")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .trim(),
                                );
                                if !result_text.is_empty() {
                                    *latest_result_text.lock().await = result_text.clone();
                                }

                                let committed =
                                    is_committed.load(std::sync::atomic::Ordering::SeqCst);

                                let utterances =
                                    result.get("utterances").and_then(|v| v.as_array());

                                if utterances.is_some_and(|a| !a.is_empty()) {
                                    // Has utterances
                                    if let Some(arr) = utterances {
                                        let completed: String = arr
                                            .iter()
                                            .filter(|u| {
                                                u.get("definite")
                                                    .and_then(|v| v.as_bool())
                                                    .unwrap_or(false)
                                            })
                                            .filter_map(|u| {
                                                u.get("text")
                                                    .and_then(|v| v.as_str())
                                                    .map(|s| s.trim())
                                            })
                                            .collect::<Vec<&str>>()
                                            .join("");

                                        if !completed.is_empty() {
                                            *final_text.lock().await = completed.to_string();
                                        }

                                        let streaming_partial: String = arr
                                            .iter()
                                            .filter(|u| {
                                                !u.get("definite")
                                                    .and_then(|v| v.as_bool())
                                                    .unwrap_or(false)
                                            })
                                            .filter_map(|u| {
                                                u.get("text")
                                                    .and_then(|v| v.as_str())
                                                    .map(|s| s.trim())
                                            })
                                            .collect::<Vec<&str>>()
                                            .join("");

                                        let next_partial = if completed.is_empty() {
                                            result_text.clone()
                                        } else if let Some(rest) =
                                            result_text.strip_prefix(&completed)
                                        {
                                            rest.trim().to_string()
                                        } else {
                                            streaming_partial
                                        };

                                        if committed {
                                            *partial_text.lock().await = String::new();
                                            let _ = event_tx_clone.send(AsrEvent::Transcript {
                                                final_text: result_text.clone(),
                                                partial_text: String::new(),
                                            });
                                        } else {
                                            *partial_text.lock().await = next_partial;
                                            let ft = final_text.lock().await.clone();
                                            let pt = partial_text.lock().await.clone();
                                            let _ = event_tx_clone.send(AsrEvent::Transcript {
                                                final_text: ft,
                                                partial_text: pt,
                                            });
                                        }
                                    }
                                } else if !result_text.is_empty() {
                                    if committed {
                                        *final_text.lock().await = result_text.clone();
                                        *partial_text.lock().await = String::new();
                                        let _ = event_tx_clone.send(AsrEvent::Transcript {
                                            final_text: result_text.clone(),
                                            partial_text: String::new(),
                                        });
                                    } else {
                                        let ft = final_text.lock().await.clone();
                                        let _ = event_tx_clone.send(AsrEvent::Transcript {
                                            final_text: ft,
                                            partial_text: result_text.clone(),
                                        });
                                    }
                                }
                            }
                            if is_last {
                                is_ready.store(false, Ordering::SeqCst);
                                let latest = latest_result_text.lock().await.clone();
                                let text = if latest.is_empty() {
                                    final_text.lock().await.clone()
                                } else {
                                    latest
                                };
                                if let Some(tx) = commit_tx.lock().await.take() {
                                    let _ = tx.send(text);
                                }
                                let _ = response_writer_tx.send(WsWrite::Close);
                                break;
                            }
                        }
                    }
                    Ok(Message::Text(text)) => {
                        // Handle text messages (error responses)
                        log_asr!(error, "ASR text message received ({} bytes)", text.len());
                        if let Ok(payload) = serde_json::from_str::<Value>(&text) {
                            if payload.get("type").and_then(|v| v.as_str()) == Some("error")
                                || payload
                                    .get("code")
                                    .and_then(Value::as_u64)
                                    .is_some_and(|code| code != 20000000)
                            {
                                let error = payload
                                    .get("message")
                                    .or_else(|| payload.get("error").and_then(|e| e.get("message")))
                                    .and_then(|v| v.as_str())
                                    .map(|m| {
                                        AppError::new(AppErrorCode::AsrServerError)
                                            .with_detail(safe_detail(m))
                                    })
                                    .unwrap_or_else(|| AppError::new(AppErrorCode::AsrServerError));
                                // Unknown text-protocol error: attempt reconnect before giving up.
                                let _ = event_tx_clone.send(AsrEvent::Error {
                                    error,
                                    fatal: false,
                                });
                            }
                        } else {
                            // Protocol-level notices that are not JSON would
                            // otherwise leave no trace at any level; debug stays
                            // out of the persisted log and is redacted anyway.
                            log_asr!(debug, "Non-JSON ASR text frame: {}", safe_detail(&text));
                        }
                    }
                    Ok(Message::Close(frame)) => {
                        is_ready.store(false, Ordering::SeqCst);
                        // Lingering audio sends are already prevented: is_ready=false
                        // gates append_audio, and the FIFO writer task drops frames
                        // after the last packet / exits when its send fails.
                        let code: Option<u16> = frame.as_ref().map(|f| f.code.into());
                        let reason = frame
                            .as_ref()
                            .map(|f| safe_detail(&f.reason))
                            .unwrap_or_default();

                        // Resolve pending commit on close
                        if is_committed.load(Ordering::SeqCst) {
                            let latest = latest_result_text.lock().await.clone();
                            let ft = final_text.lock().await.clone();
                            let text = if latest.is_empty() { ft } else { latest };
                            if let Some(tx) = commit_tx.lock().await.take() {
                                let _ = tx.send(text);
                            }
                        }

                        let _ = event_tx_clone.send(AsrEvent::Close { code, reason });
                        break;
                    }
                    Err(e) => {
                        is_ready.store(false, Ordering::SeqCst);
                        let error = normalize_error_message(&safe_detail(&e.to_string()));
                        // Connection reset without a clean Close: resolve any pending
                        // commit so the caller doesn't wait the full 5s timeout.
                        if is_committed.load(Ordering::SeqCst) {
                            if let Some(tx) = commit_tx.lock().await.take() {
                                let latest = latest_result_text.lock().await.clone();
                                let ft = final_text.lock().await.clone();
                                let _ = tx.send(if latest.is_empty() { ft } else { latest });
                            }
                        }
                        // Transport-level failure (network drop): recoverable by reconnect.
                        let _ = event_tx_clone.send(AsrEvent::Error {
                            error,
                            fatal: false,
                        });
                        break;
                    }
                    _ => {}
                }
            }
        });

        let _ = event_tx.send(AsrEvent::Open);
        Ok((Box::new(session), event_rx))
    }
}

// ---------------------------------------------------------------------------
// DoubaoSession — AsrSession implementation
// ---------------------------------------------------------------------------

/// Doubao ASR session connected via WebSocket.
struct DoubaoSession {
    is_ready: Arc<AtomicBool>,
    is_committed: Arc<AtomicBool>,
    /// Sends frames to the dedicated writer task. A single FIFO consumer keeps
    /// frames ordered and guarantees the last packet is written after all audio.
    writer_tx: mpsc::UnboundedSender<WsWrite>,
    commit_tx: Arc<Mutex<Option<tokio::sync::oneshot::Sender<String>>>>,
}

#[async_trait]
impl AsrSession for DoubaoSession {
    fn is_ready(&self) -> bool {
        self.is_ready.load(Ordering::SeqCst)
    }

    fn append_audio(&self, samples: &[f32]) {
        if !self.is_ready() || self.is_committed.load(Ordering::SeqCst) {
            return;
        }
        // Convert f32 samples to i16 PCM bytes for the binary protocol
        let audio: Vec<u8> = samples
            .iter()
            .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let frame = encode_audio_only_request(&audio, false);
        // Hand the frame to the writer task; FIFO order is preserved and the
        // writer drops anything enqueued after the last packet.
        let _ = self.writer_tx.send(WsWrite::Audio(frame));
    }

    async fn commit_and_await_final(&self) -> Result<String, AppError> {
        if !self.is_ready() {
            return Err(AppError::new(AppErrorCode::AsrConnectClosed));
        }
        if self.is_committed.load(Ordering::SeqCst) {
            return Err(AppError::new(AppErrorCode::AsrSessionClosed));
        }
        // Mark committed (stops further appends) and enqueue the last packet.
        // Because all prior audio was enqueued before this call (the renderer
        // flushes and acks before stop proceeds) and the writer is FIFO, the
        // last packet is guaranteed to be written after every audio frame.
        let (tx, rx) = tokio::sync::oneshot::channel();
        *self.commit_tx.lock().await = Some(tx);
        self.is_committed.store(true, Ordering::SeqCst);
        let frame = encode_audio_only_request(&[], true);
        let _ = self.writer_tx.send(WsWrite::Last(frame));

        // Wait for the final protocol packet, with close/error fallback.
        match tokio::time::timeout(std::time::Duration::from_secs(15), rx).await {
            Ok(Ok(text)) => Ok(text),
            _ => Err(AppError::new(AppErrorCode::AsrFinalTimeout)),
        }
    }

    fn close(&self) {
        self.is_ready.store(false, Ordering::SeqCst);
        let _ = self.writer_tx.send(WsWrite::Close);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hotword_weights_are_removed_from_context() {
        let audio: AudioConfig = serde_json::from_value(json!({})).unwrap();
        let request: RequestConfig = serde_json::from_value(json!({})).unwrap();
        let body = build_api_request_body(
            &audio,
            &request,
            &[
                "VoicePaste|8".into(),
                "VoicePaste".into(),
                "中文|3".into(),
                "|4".into(),
            ],
        );
        let context: Value =
            serde_json::from_str(body["request"]["corpus"]["context"].as_str().unwrap()).unwrap();
        assert_eq!(
            context["hotwords"],
            json!([{"word":"VoicePaste"},{"word":"中文"}])
        );
    }

    // The tokio-tungstenite handshake callback must return
    // Result<Response, ErrorResponse>; the Err type's size is fixed by the
    // crate and cannot be reduced here.
    #[allow(clippy::result_large_err)]
    #[tokio::test]
    async fn modes_and_auth_finish_on_final_packet_without_waiting_for_server_close() {
        for (mode, path, empty_final) in [
            ("legacy", "/bigmodel_nostream", false),
            ("v2", "/bigmodel_async", true),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("ws://{}{path}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_hdr_async(stream,
                    |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                     response: tokio_tungstenite::tungstenite::handshake::server::Response| {
                        assert!(request.headers().contains_key("X-Api-Request-Id"));
                        assert_eq!(request.headers().contains_key("X-Api-Key"), mode == "v2");
                        assert_eq!(request.headers().contains_key("X-Api-App-Key"), mode == "legacy");
                        Ok(response)
                    }).await.unwrap();
                let init = socket.next().await.unwrap().unwrap().into_data();
                let body = parse_server_response(&init).unwrap();
                assert_eq!(body["request"]["result_type"], "full");
                if path.ends_with("nostream") {
                    assert_eq!(body["audio"]["language"], "pl-PL");
                    assert!(body["request"].get("enable_nonstream").is_none());
                    assert!(body["request"].get("enable_accelerate_text").is_none());
                } else {
                    assert!(body["audio"].get("language").is_none());
                    assert_eq!(body["request"]["enable_nonstream"], true);
                }
                let last = socket.next().await.unwrap().unwrap().into_data();
                assert_ne!(last[1] & 2, 0);
                let full_text = "First sentence. Second sentence.";
                for (flags, payload) in [
                    (
                        1_u8,
                        json!({"result": {"text": full_text, "utterances": [{"text": full_text, "definite": true}]}}),
                    ),
                    (
                        3_u8,
                        if empty_final {
                            json!({})
                        } else {
                            json!({"result": {"text": full_text}})
                        },
                    ),
                ] {
                    let payload = serde_json::to_vec(&payload).unwrap();
                    let mut frame = build_header(MSG_TYPE_ACK, flags, 1, 0).to_vec();
                    frame.extend_from_slice(&(if flags == 3 { -2_i32 } else { 1 }).to_be_bytes());
                    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                    frame.extend_from_slice(&payload);
                    socket.send(Message::Binary(frame.into())).await.unwrap();
                }
                // Keep the server open until the client acknowledges completion.
                assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
            });
            let mut request: RequestConfig = serde_json::from_value(json!({})).unwrap();
            request.language = Some("pol".into());
            request.result_type = "single".into();
            request.enable_nonstream = Some(true);
            request.enable_accelerate_text = Some(true);
            let engine = DoubaoEngine::new(
                ConnectionConfig {
                    url: endpoint,
                    auth_mode: mode.into(),
                    app_id: "test-app".into(),
                    access_token: "test-token".into(),
                    resource_id: "test-resource".into(),
                    api_key: "test-key".into(),
                },
                serde_json::from_value(json!({})).unwrap(),
                request,
            );
            let (session, _events) = engine.create_session(&[]).await.unwrap();
            let text = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                session.commit_and_await_final(),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(text, "First sentence. Second sentence.");
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn provider_error_events_do_not_expose_credentials() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("ws://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            socket.next().await.unwrap().unwrap();
            socket
                .send(Message::Text(
                    json!({
                        "type": "error",
                        "message": "Rejected private-api-key and private-access-token"
                    })
                    .to_string()
                    .into(),
                ))
                .await
                .unwrap();
            socket.close(None).await.unwrap();
        });
        let engine = DoubaoEngine::new(
            ConnectionConfig {
                url: endpoint,
                auth_mode: "v2".into(),
                app_id: "private-app-id".into(),
                access_token: "private-access-token".into(),
                resource_id: "test-resource".into(),
                api_key: "private-api-key".into(),
            },
            serde_json::from_value(json!({})).unwrap(),
            serde_json::from_value(json!({})).unwrap(),
        );
        let (session, mut events) = engine.create_session(&[]).await.unwrap();
        let error = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                match events.recv().await {
                    Some(AsrEvent::Error { error, .. }) => break error,
                    Some(_) => {}
                    None => panic!("missing provider error"),
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(error.code, AppErrorCode::AsrServerError);
        // The provider message reaches the UI only through `detail`, redacted.
        assert_eq!(
            error.detail.as_deref(),
            Some("Rejected [REDACTED] and [REDACTED]")
        );
        session.close();
        server.await.unwrap();
    }

    // ── build_header tests ────────────────────────────────────────────────

    #[test]
    fn header_structure() {
        let header = build_header(0x01, 0x00, 0x01, 0x01);
        // byte 0: protocol magic 0x11
        assert_eq!(header[0], 0x11);
        // byte 1: (message_type << 4) | (flags & 0x0f) → (0x01 << 4) | 0x00 = 0x10
        assert_eq!(header[1], 0x10);
        // byte 2: (serialization << 4) | (compression & 0x0f) → (0x01 << 4) | 0x01 = 0x11
        assert_eq!(header[2], 0x11);
        // byte 3: reserved, always 0x00
        assert_eq!(header[3], 0x00);
    }

    #[test]
    fn header_message_type_changes_byte1() {
        let header = build_header(0x02, 0x00, 0x00, 0x00);
        assert_eq!(header[0], 0x11);
        assert_eq!(header[1], 0x20); // 0x02 << 4
        assert_eq!(header[2], 0x00);
    }

    // ── encode_full_client_request ────────────────────────────────────────

    #[test]
    fn full_request_has_header_and_size() {
        let payload = json!({"test": "hello"});
        let frame = encode_full_client_request(&payload);
        assert!(frame.len() > 8); // header(4) + size(4) + gzipped payload
                                  // First byte is protocol magic
        assert_eq!(frame[0], 0x11);
        // Bytes 4-7 are the payload size (big-endian)
        let size = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
        assert_eq!(size as usize, frame.len() - 8);
    }

    // ── encode_audio_only_request ─────────────────────────────────────────

    #[test]
    fn audio_only_normal_frame() {
        let audio = vec![0u8; 100];
        let frame = encode_audio_only_request(&audio, false);
        assert_eq!(frame[0], 0x11);
        // byte 1: message_type=0x02, flags=0x00 → 0x20
        assert_eq!(frame[1], 0x20);
        let size = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
        assert_eq!(size, 100);
    }

    #[test]
    fn audio_only_last_frame_has_flag() {
        let audio = vec![0u8; 50];
        let frame = encode_audio_only_request(&audio, true);
        // byte 1: (0x02 << 4) | 0x02 = 0x22
        assert_eq!(frame[1], 0x22);
    }

    // ── clean_asr_text ────────────────────────────────────────────────────

    #[test]
    fn clean_cjk_removes_spaces_between_chars() {
        assert_eq!(clean_asr_text("语 音 输 入"), "语音输入");
    }

    #[test]
    fn clean_preserves_english_spaces() {
        assert_eq!(clean_asr_text("hello world"), "hello world");
    }

    #[test]
    fn clean_mixed_cjk_english() {
        let input = "使用 Claude Code 和 语 音 识 别";
        let output = clean_asr_text(input);
        // English word spaces preserved, CJK spaces removed
        assert!(output.contains("语音识别"));
        assert!(output.contains("Claude Code"));
    }

    // ── is_ignorable_raw_text ─────────────────────────────────────────────

    #[test]
    fn ignorable_empty_string() {
        assert!(is_ignorable_raw_text("", "conn-123"));
        assert!(is_ignorable_raw_text("   ", "conn-123"));
    }

    #[test]
    fn ignorable_connect_id() {
        assert!(is_ignorable_raw_text("conn-abc", "conn-abc"));
    }

    #[test]
    fn ignorable_uuid() {
        assert!(is_ignorable_raw_text(
            "550e8400-e29b-41d4-a716-446655440000",
            "conn-123"
        ));
    }

    #[test]
    fn not_ignorable_normal_text() {
        assert!(!is_ignorable_raw_text("hello world", "conn-123"));
    }

    // ── normalize_error_message ───────────────────────────────────────────

    #[test]
    fn normalize_error_401_auth() {
        let error = normalize_error_message("HTTP 401 Unauthorized");
        assert_eq!(error.code, AppErrorCode::AsrAuthFailed);
    }

    #[test]
    fn normalize_error_403_auth() {
        let error = normalize_error_message("403 Forbidden");
        assert_eq!(error.code, AppErrorCode::AsrAuthFailed);
    }

    #[test]
    fn normalize_error_enotfound_network() {
        let error = normalize_error_message("ENOTFOUND: DNS lookup failed");
        assert_eq!(error.code, AppErrorCode::AsrNetwork);
    }

    #[test]
    fn normalize_error_econnrefused_network() {
        let error = normalize_error_message("ECONNREFUSED");
        assert_eq!(error.code, AppErrorCode::AsrNetwork);
    }

    #[test]
    fn normalize_error_45000001_invalid_params() {
        let error = normalize_error_message("Error 45000001");
        assert_eq!(error.code, AppErrorCode::AsrRequestInvalid);
    }

    #[test]
    fn normalize_error_45000081_timeout() {
        let error = normalize_error_message("Error 45000081");
        assert_eq!(error.code, AppErrorCode::AsrTimeout);
    }

    #[test]
    fn normalize_error_unknown_passthrough() {
        // Unknown errors classify as a server error but keep the original
        // (redacted) text in `detail` for diagnostics.
        let original = "Some random error";
        let error = normalize_error_message(original);
        assert_eq!(error.code, AppErrorCode::AsrServerError);
        assert_eq!(error.detail.as_deref(), Some(original));
    }

    // ── asr_config_missing ──────────────────────────────────────────────

    #[test]
    fn a_missing_connection_field_names_the_bare_field() {
        // The resolved model says where the field is kept, so the engine names
        // the field alone.
        let error = asr_config_missing("access_token");
        assert_eq!(error.code, AppErrorCode::AsrConfigMissing);
        assert_eq!(
            error.params.get("field").map(String::as_str),
            Some("access_token")
        );
    }

    // ── is_fatal_asr_code ───────────────────────────────────────────────

    #[test]
    fn fatal_param_invalid_codes_are_fatal() {
        // Parameter-invalid codes cannot recover by reconnecting.
        assert!(is_fatal_asr_code(45000001));
        assert!(is_fatal_asr_code(45000002));
    }

    #[test]
    fn transient_codes_are_not_fatal() {
        // Server-side timeout / busy and unknown codes are reconnectable.
        assert!(!is_fatal_asr_code(45000081));
        assert!(!is_fatal_asr_code(0));
        assert!(!is_fatal_asr_code(99999999));
    }

    // ── effective_auth_mode ─────────────────────────────────────────────

    #[test]
    fn auth_mode_explicit_v2_wins() {
        assert_eq!(effective_auth_mode("v2", "app", "key"), "v2");
    }

    #[test]
    fn auth_mode_defaults_to_legacy_with_app_id() {
        assert_eq!(effective_auth_mode("legacy", "app", ""), "legacy");
        assert_eq!(effective_auth_mode("", "app", ""), "legacy");
    }

    #[test]
    fn auth_mode_falls_back_to_v2_when_only_api_key_present() {
        // New user: no legacy creds, filled only api_key → v2.
        assert_eq!(effective_auth_mode("legacy", "", "key"), "v2");
        assert_eq!(effective_auth_mode("", "", "key"), "v2");
    }

    #[test]
    fn auth_mode_stays_legacy_when_app_id_present() {
        // Has legacy app_id → keep legacy even if api_key is also filled.
        assert_eq!(effective_auth_mode("legacy", "app", "key"), "legacy");
    }

    // ── is_empty_yaml_value ──────────────────────────────────────────────

    #[test]
    fn yaml_null_is_empty() {
        assert!(is_empty_yaml_value(&serde_norway::Value::Null));
    }

    #[test]
    fn yaml_empty_string_is_empty() {
        assert!(is_empty_yaml_value(&serde_norway::Value::String(
            "".to_string()
        )));
    }

    #[test]
    fn yaml_whitespace_string_is_empty() {
        assert!(is_empty_yaml_value(&serde_norway::Value::String(
            "   ".to_string()
        )));
    }

    #[test]
    fn yaml_empty_sequence_is_empty() {
        assert!(is_empty_yaml_value(&serde_norway::Value::Sequence(vec![])));
    }

    #[test]
    fn yaml_non_empty_string_is_not_empty() {
        assert!(!is_empty_yaml_value(&serde_norway::Value::String(
            "hello".to_string()
        )));
    }

    // ── parse_context_hotwords ───────────────────────────────────────────

    #[test]
    fn context_hotwords_comma_separated_string() {
        let value = serde_norway::Value::String("Claude Code,OpenAI,ChatGPT".to_string());
        let words = parse_context_hotwords(&value);
        assert_eq!(words.len(), 3);
        assert_eq!(words[0]["word"], "Claude Code");
        assert_eq!(words[1]["word"], "OpenAI");
        assert_eq!(words[2]["word"], "ChatGPT");
    }

    #[test]
    fn context_hotwords_sequence_format() {
        let value = serde_norway::Value::Sequence(vec![
            serde_norway::Value::String("Claude Code".to_string()),
            serde_norway::Value::String("OpenAI".to_string()),
        ]);
        let words = parse_context_hotwords(&value);
        assert_eq!(words.len(), 2);
    }

    #[test]
    fn context_hotwords_null_returns_empty() {
        let words = parse_context_hotwords(&serde_norway::Value::Null);
        assert!(words.is_empty());
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    // ── DoubaoStreamingConfig defaults ───────────────────────────────────

    #[test]
    fn doubao_streaming_default_values() {
        let cfg = DoubaoStreamingConfig::default();
        assert!(cfg.url.contains("openspeech.bytedance.com"));
        assert_eq!(cfg.auth_mode, "legacy");
        assert_eq!(cfg.format, "pcm");
        assert_eq!(cfg.rate, 16000);
        assert_eq!(cfg.bits, 16);
        assert_eq!(cfg.channel, 1);
        assert_eq!(cfg.model_name, "bigmodel");
        assert_eq!(cfg.operation, "submit");
        assert!(cfg.enable_itn);
        assert!(cfg.enable_punc);
    }

    // ── DoubaoStreamingConfig conversions ────────────────────────────────

    #[test]
    fn to_connection_config_maps_fields() {
        let cfg = DoubaoStreamingConfig::default();
        let conn = cfg.to_connection_config();
        assert_eq!(conn.url, cfg.url);
        assert_eq!(conn.auth_mode, cfg.auth_mode);
        assert_eq!(conn.app_id, cfg.app_id);
        assert_eq!(conn.access_token, cfg.access_token);
        assert_eq!(conn.resource_id, cfg.resource_id);
        assert_eq!(conn.api_key, cfg.api_key);
    }

    #[test]
    fn to_audio_config_maps_fields() {
        let cfg = DoubaoStreamingConfig::default();
        let audio = cfg.to_audio_config();
        assert_eq!(audio.format, cfg.format);
        assert_eq!(audio.rate, cfg.rate);
        assert_eq!(audio.bits, cfg.bits);
        assert_eq!(audio.channel, cfg.channel);
    }

    #[test]
    fn to_request_config_empty_language_becomes_none() {
        let cfg = DoubaoStreamingConfig {
            language: String::new(),
            ..Default::default()
        };
        let req = cfg.to_request_config();
        assert_eq!(req.language, None);
    }

    #[test]
    fn to_request_config_language_preserved() {
        let cfg = DoubaoStreamingConfig {
            language: "zh".to_string(),
            ..Default::default()
        };
        let req = cfg.to_request_config();
        assert_eq!(req.language, Some("zh".to_string()));
    }

    #[test]
    fn to_request_config_language_whitespace_becomes_none() {
        let cfg = DoubaoStreamingConfig {
            language: "   ".to_string(),
            ..Default::default()
        };
        let req = cfg.to_request_config();
        assert_eq!(req.language, None);
    }
}
