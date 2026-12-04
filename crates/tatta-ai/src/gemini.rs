//! Provider Gemini: upload proxy via File API, lalu `generateContent` dengan output JSON
//! terstruktur. API key dikirim lewat header `x-goog-api-key` (tidak pernah di URL).

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Body, Client, Response};
use serde_json::{Value, json};
use tatta_types::{ClipCandidate, JobProgressEvent, JobStage, ProgressSink};
use tokio_util::io::ReaderStream;

use crate::prompts::{self, ClipLimits};
use crate::provider::{AiError, ClipCuratorProvider, CurateRequest, ProviderCapabilities};

/// Model default; ganti lewat pengaturan (desktop) atau `--model`/`TATTA_GEMINI_MODEL` (CLI).
pub const DEFAULT_MODEL: &str = "gemini-3.5-flash";
pub const DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com";
/// Lonjakan beban Gemini (503) sering bertahan puluhan detik; 6 percobaan ≈ 2 menit total.
const MAX_ATTEMPTS: u32 = 6;
const PROCESS_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const POLL_INTERVAL: Duration = Duration::from_secs(2);

pub struct GeminiProvider {
    client: Client,
    api_key: String,
    model: String,
    base_url: String,
}

#[derive(Debug)]
struct UploadedFile {
    /// Mis. `files/abc123`.
    name: String,
    uri: String,
    mime_type: String,
}

/// ID model Gemini selalu huruf kecil tanpa awalan `models/`; nama tampilan seperti
/// `Gemini-2.5-Flash` ditolak API (HTTP 400 "unexpected model name format").
pub fn normalize_model_id(raw: &str) -> String {
    let t = raw.trim();
    t.strip_prefix("models/").unwrap_or(t).trim().to_lowercase()
}

impl GeminiProvider {
    pub fn new(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            client: Client::new(),
            api_key: api_key.into(),
            model: normalize_model_id(&model.into()),
            base_url: DEFAULT_BASE_URL.to_owned(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    fn req(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        builder.header("x-goog-api-key", &self.api_key)
    }

    /// Uji koneksi: satu `generateContent` kecil dengan key dan model ini (sekali coba, tanpa
    /// retry). Memvalidasi key, ketersediaan model, dan kuota sekaligus.
    pub async fn test_connection(&self) -> Result<ConnectionInfo, AiError> {
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url, self.model
        );
        let body = json!({
            "contents": [{"role": "user", "parts": [{"text": "Reply with: ok"}]}],
            "generationConfig": {"maxOutputTokens": 16, "temperature": 0}
        });
        let resp = self
            .req(self.client.post(&url))
            .timeout(Duration::from_secs(30))
            .json(&body)
            .send()
            .await
            .map_err(net)?;
        check(resp).await?;
        Ok(ConnectionInfo {
            model: self.model.clone(),
        })
    }

    /// Daftar model yang bisa dipilih pengguna (untuk pengaturan).
    pub async fn list_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        let url = format!("{}/v1beta/models?pageSize=200", self.base_url);
        let resp = self
            .req(self.client.get(&url))
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(net)?;
        let text = check(resp).await?.text().await.map_err(net)?;
        parse_models(&text)
    }

    async fn upload_file(&self, path: &Path) -> Result<UploadedFile, AiError> {
        let mime = "video/mp4";
        let len = tokio::fs::metadata(path)
            .await
            .map_err(|e| AiError::Network(format!("tidak bisa membaca proxy: {e}")))?
            .len();
        let display_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("tatta-proxy.mp4");

        let start = self
            .req(
                self.client
                    .post(format!("{}/upload/v1beta/files", self.base_url)),
            )
            .header("X-Goog-Upload-Protocol", "resumable")
            .header("X-Goog-Upload-Command", "start")
            .header("X-Goog-Upload-Header-Content-Length", len)
            .header("X-Goog-Upload-Header-Content-Type", mime)
            .json(&json!({"file": {"display_name": display_name}}))
            .send()
            .await
            .map_err(net)?;
        let start = check(start).await?;
        let upload_url = start
            .headers()
            .get("x-goog-upload-url")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AiError::InvalidResponse("header x-goog-upload-url tidak ada".into()))?
            .to_owned();

        let file = tokio::fs::File::open(path)
            .await
            .map_err(|e| AiError::Network(format!("tidak bisa membuka proxy: {e}")))?;
        let body = Body::wrap_stream(ReaderStream::new(file));
        let done = self
            .client
            .post(upload_url)
            .header("Content-Length", len)
            .header("X-Goog-Upload-Offset", "0")
            .header("X-Goog-Upload-Command", "upload, finalize")
            .body(body)
            .send()
            .await
            .map_err(net)?;
        let json: Value = check(done).await?.json().await.map_err(net)?;
        parse_uploaded(&json, mime)
    }

    async fn wait_active(&self, name: &str) -> Result<(), AiError> {
        let deadline = tokio::time::Instant::now() + PROCESS_TIMEOUT;
        loop {
            let resp = self
                .req(self.client.get(format!("{}/v1beta/{name}", self.base_url)))
                .send()
                .await
                .map_err(net)?;
            let json: Value = check(resp).await?.json().await.map_err(net)?;
            match json.get("state").and_then(Value::as_str) {
                Some("ACTIVE") => return Ok(()),
                Some("FAILED") => {
                    return Err(AiError::InvalidResponse(
                        "Gemini gagal memproses file video".into(),
                    ));
                }
                _ => {}
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(AiError::Network("timeout menunggu pemrosesan file".into()));
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    async fn delete_file(&self, name: &str) -> Result<(), AiError> {
        let resp = self
            .req(
                self.client
                    .delete(format!("{}/v1beta/{name}", self.base_url)),
            )
            .send()
            .await
            .map_err(net)?;
        check(resp).await.map(|_| ())
    }

    /// `generateContent` dengan retry untuk rate-limit, 5xx, dan error jaringan.
    async fn generate(
        &self,
        body: &Value,
        on_retry: &(dyn Fn(&str) + Sync),
    ) -> Result<String, AiError> {
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url, self.model
        );
        let mut attempt = 0;
        loop {
            attempt += 1;
            let result = async {
                let resp = self
                    .req(self.client.post(&url))
                    .json(body)
                    .send()
                    .await
                    .map_err(net)?;
                let json: Value = check(resp).await?.json().await.map_err(net)?;
                if let Some(u) = usage_summary(&json) {
                    tracing::info!("{u}");
                    on_retry(&u);
                }
                extract_text(&json)
            }
            .await;
            match result {
                Err(e) if attempt < MAX_ATTEMPTS && retryable(&e) => {
                    let wait = match &e {
                        AiError::RateLimited {
                            retry_after_secs: Some(s),
                        } => *s,
                        _ => backoff_secs(attempt),
                    };
                    tracing::warn!("Gemini gagal ({e}); coba lagi dalam {wait}s");
                    on_retry(&retry_message(&e, wait, attempt));
                    tokio::time::sleep(Duration::from_secs(wait.min(60))).await;
                }
                other => return other,
            }
        }
    }
}

#[async_trait]
impl ClipCuratorProvider for GeminiProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_video: true,
            native_audio: true,
            // Nilai konservatif; chunking video panjang menyusul setelah diukur (PRD §6.1).
            max_context_tokens: 1_000_000,
        }
    }

    async fn curate(
        &self,
        req: CurateRequest,
        progress: &dyn ProgressSink,
    ) -> Result<Vec<ClipCandidate>, AiError> {
        let emit = |percent: f32, message: &str| {
            progress.emit(JobProgressEvent {
                job_id: req.job_id.clone(),
                stage: JobStage::Curate,
                percent,
                message: message.to_owned(),
                clip_id: None,
            });
        };

        emit(0.0, "mengunggah proxy ke Gemini");
        let file = self.upload_file(&req.proxy_path).await?;

        let limits = ClipLimits::from(&req);
        let result = async {
            emit(30.0, "menunggu Gemini memproses video");
            self.wait_active(&file.name).await?;

            emit(50.0, "Gemini menganalisis video");
            let body = request_body(&file, &req);
            let mut last_err = None;
            for _ in 0..2 {
                let text = self.generate(&body, &|m| emit(50.0, m)).await?;
                match prompts::parse_clips(&text, limits) {
                    Ok(clips) => return Ok(clips),
                    Err(e @ AiError::InvalidResponse(_)) => {
                        tracing::warn!("respons tidak valid, mengulang: {e}");
                        last_err = Some(e);
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(last_err.expect("loop menjalankan minimal satu iterasi"))
        }
        .await;

        if let Err(e) = self.delete_file(&file.name).await {
            tracing::warn!("gagal menghapus file {} di Gemini: {e}", file.name);
        }
        let clips = result?;
        emit(100.0, &format!("{} kandidat klip", clips.len()));
        Ok(clips)
    }
}

fn request_body(file: &UploadedFile, req: &CurateRequest) -> Value {
    json!({
        "systemInstruction": {"parts": [{"text": prompts::SYSTEM_PROMPT}]},
        "contents": [{
            "role": "user",
            "parts": [
                {"file_data": {"mime_type": file.mime_type, "file_uri": file.uri}},
                {"text": prompts::build_user_prompt(req)}
            ]
        }],
        "generationConfig": {
            "responseMimeType": "application/json",
            "responseSchema": prompts::response_schema(),
            "temperature": 0.4
        }
    })
}

fn parse_uploaded(json: &Value, default_mime: &str) -> Result<UploadedFile, AiError> {
    let file = json
        .get("file")
        .ok_or_else(|| AiError::InvalidResponse("respons upload tanpa objek file".into()))?;
    let field = |k: &str| {
        file.get(k)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| AiError::InvalidResponse(format!("respons upload tanpa {k}")))
    };
    Ok(UploadedFile {
        name: field("name")?,
        uri: field("uri")?,
        mime_type: field("mimeType").unwrap_or_else(|_| default_mime.to_owned()),
    })
}

fn extract_text(json: &Value) -> Result<String, AiError> {
    let parts = json
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array);
    let text: String = parts
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect();
    if text.is_empty() {
        let reason = json
            .pointer("/promptFeedback/blockReason")
            .or_else(|| json.pointer("/candidates/0/finishReason"))
            .and_then(Value::as_str)
            .unwrap_or("tidak ada teks");
        return Err(AiError::InvalidResponse(format!(
            "respons kosong ({reason})"
        )));
    }
    Ok(text)
}

/// Ringkasan pemakaian token dari `usageMetadata`, atau `None` bila tidak ada.
fn usage_summary(json: &Value) -> Option<String> {
    let n = |k: &str| {
        json.pointer(&format!("/usageMetadata/{k}"))
            .and_then(Value::as_u64)
    };
    let total = n("totalTokenCount")?;
    Some(format!(
        "token Gemini: masukan {}, keluaran {}, pikiran {}, total {total}",
        n("promptTokenCount").unwrap_or(0),
        n("candidatesTokenCount").unwrap_or(0),
        n("thoughtsTokenCount").unwrap_or(0),
    ))
}

/// Pesan progres saat menunggu percobaan ulang (tanpa pola `i/n` agar tidak dikira hitungan klip).
fn retry_message(e: &AiError, wait: u64, attempt: u32) -> String {
    let why = match e {
        AiError::Http { status, .. } if *status >= 500 => "Gemini sedang sibuk",
        AiError::RateLimited { .. } => "batas kuota Gemini tercapai",
        _ => "koneksi ke Gemini bermasalah",
    };
    format!(
        "{why}, mencoba lagi dalam {wait} dtk (percobaan {attempt} dari {})",
        MAX_ATTEMPTS - 1
    )
}

/// Jeda eksponensial sebelum percobaan ke-`attempt`+1: 4, 8, 16, 32, 60 dtk.
fn backoff_secs(attempt: u32) -> u64 {
    (4u64 << (attempt - 1).min(4)).min(60)
}

fn retryable(e: &AiError) -> bool {
    match e {
        AiError::RateLimited { .. } | AiError::Network(_) => true,
        AiError::Http { status, .. } => *status >= 500,
        _ => false,
    }
}

fn net(e: reqwest::Error) -> AiError {
    // Tanpa URL agar tidak membocorkan detail request ke log.
    AiError::Network(e.without_url().to_string())
}

async fn check(resp: Response) -> Result<Response, AiError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let body = resp.text().await.unwrap_or_default();
    Err(classify_error(status.as_u16(), &body, retry_after))
}

/// Memetakan respons galat Gemini ke `AiError`. Key yang salah dijawab HTTP 400 dengan alasan
/// `API_KEY_INVALID` (bukan 401/403), jadi isi body ikut diperiksa.
pub fn classify_error(status: u16, body: &str, retry_after_secs: Option<u64>) -> AiError {
    let snippet = || body.chars().take(300).collect::<String>();
    match status {
        401 | 403 => AiError::Auth,
        400 if body.contains("API_KEY_INVALID") || body.contains("API key not valid") => {
            AiError::Auth
        }
        404 => AiError::ModelUnavailable(
            serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_else(snippet)
                .chars()
                .take(300)
                .collect(),
        ),
        429 => AiError::RateLimited { retry_after_secs },
        code => AiError::Http {
            status: code,
            body: snippet(),
        },
    }
}

/// Hasil uji koneksi.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConnectionInfo {
    pub model: String,
}

/// Model Gemini yang bisa dipakai untuk kurasi (mendukung `generateContent`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelInfo {
    /// ID untuk API, mis. `gemini-3.5-flash` (huruf kecil, tanpa `models/`).
    pub id: String,
    pub display_name: String,
}

/// Mengurai respons `GET /v1beta/models`. Hanya model teks/multimodal `gemini-*` yang mendukung
/// `generateContent`; varian TTS, gambar, audio native, dan embedding dibuang.
pub fn parse_models(json: &str) -> Result<Vec<ModelInfo>, AiError> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| AiError::InvalidResponse(format!("daftar model tidak valid: {e}")))?;
    let items = v
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::InvalidResponse("field 'models' tidak ada".into()))?;
    let mut out: Vec<ModelInfo> = items
        .iter()
        .filter(|m| {
            m.get("supportedGenerationMethods")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("generateContent")))
        })
        .filter_map(|m| {
            let id = normalize_model_id(m.get("name")?.as_str()?);
            let skip = [
                "tts",
                "image",
                "audio",
                "embedding",
                "live",
                "customtools",
                "omni",
                "computer-use",
                "transcribe",
            ];
            (id.starts_with("gemini") && !skip.iter().any(|s| id.contains(s))).then(|| ModelInfo {
                display_name: m
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_owned(),
                id,
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn classifies_invalid_key_even_though_status_is_400() {
        // Respons asli Gemini untuk key palsu.
        let body = r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}}"#;
        assert!(matches!(classify_error(400, body, None), AiError::Auth));
        assert!(matches!(classify_error(403, "", None), AiError::Auth));
        // 400 lain tetap galat HTTP biasa.
        assert!(matches!(
            classify_error(400, r#"{"error":{"message":"bad schema"}}"#, None),
            AiError::Http { status: 400, .. }
        ));
    }

    #[test]
    fn classifies_unavailable_model_and_rate_limit() {
        let body = r#"{"error":{"code":404,"message":"This model models/gemini-2.5-flash is no longer available to new users."}}"#;
        match classify_error(404, body, None) {
            AiError::ModelUnavailable(m) => assert!(m.contains("no longer available"), "{m}"),
            e => panic!("{e:?}"),
        }
        assert!(matches!(
            classify_error(429, "", Some(7)),
            AiError::RateLimited {
                retry_after_secs: Some(7)
            }
        ));
        assert!(matches!(
            classify_error(503, "x", None),
            AiError::Http { status: 503, .. }
        ));
    }

    #[test]
    fn lists_only_usable_gemini_models() {
        let json = r#"{"models":[
          {"name":"models/gemini-3.5-flash","displayName":"Gemini 3.5 Flash","supportedGenerationMethods":["generateContent","countTokens"]},
          {"name":"models/gemini-3.5-flash-lite","displayName":"Gemini 3.5 Flash Lite","supportedGenerationMethods":["generateContent"]},
          {"name":"models/gemini-2.5-flash-preview-tts","displayName":"TTS","supportedGenerationMethods":["generateContent"]},
          {"name":"models/gemini-2.5-flash-image","displayName":"Nano Banana","supportedGenerationMethods":["generateContent"]},
          {"name":"models/gemini-embedding-001","displayName":"Emb","supportedGenerationMethods":["embedContent"]},
          {"name":"models/gemini-2.5-computer-use-preview-10-2025","displayName":"CU","supportedGenerationMethods":["generateContent"]},
          {"name":"models/gemini-3.5-transcribe","displayName":"T","supportedGenerationMethods":["generateContent"]},
          {"name":"models/lyria-3-pro-preview","displayName":"Lyria","supportedGenerationMethods":["generateContent"]},
          {"name":"models/gemini-x","displayName":"Only count","supportedGenerationMethods":["countTokens"]}]}"#;
        let m = parse_models(json).unwrap();
        let ids: Vec<_> = m.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["gemini-3.5-flash", "gemini-3.5-flash-lite"]);
        assert_eq!(m[0].display_name, "Gemini 3.5 Flash");
        assert!(parse_models("nope").is_err());
        assert!(parse_models("{}").is_err());
    }

    #[test]
    fn normalizes_model_ids() {
        assert_eq!(normalize_model_id("Gemini-2.5-Flash"), "gemini-2.5-flash");
        assert_eq!(
            normalize_model_id(" models/gemini-3.5-flash "),
            "gemini-3.5-flash"
        );
        assert_eq!(normalize_model_id("gemini-3.8-flash"), "gemini-3.8-flash");
    }

    use super::*;

    #[test]
    fn usage_summary_reads_metadata() {
        let j = json!({"usageMetadata":{"promptTokenCount":1000,"candidatesTokenCount":50,"totalTokenCount":1070}});
        assert_eq!(
            usage_summary(&j).unwrap(),
            "token Gemini: masukan 1000, keluaran 50, pikiran 0, total 1070"
        );
        assert!(usage_summary(&json!({})).is_none());
    }

    #[test]
    fn extracts_text_parts() {
        let j = json!({"candidates":[{"content":{"parts":[{"text":"{\"a\":"},{"text":"1}"}]}}]});
        assert_eq!(extract_text(&j).unwrap(), "{\"a\":1}");
    }

    #[test]
    fn empty_response_reports_reason() {
        let j = json!({"promptFeedback":{"blockReason":"SAFETY"}});
        let e = extract_text(&j).unwrap_err().to_string();
        assert!(e.contains("SAFETY"), "{e}");
    }

    #[test]
    fn parses_upload_response() {
        let j = json!({"file":{"name":"files/x","uri":"https://u/x","mimeType":"video/mp4"}});
        let f = parse_uploaded(&j, "video/mp4").unwrap();
        assert_eq!(
            (f.name.as_str(), f.uri.as_str()),
            ("files/x", "https://u/x")
        );
        assert!(parse_uploaded(&json!({}), "video/mp4").is_err());
    }

    #[test]
    fn retry_message_has_no_clip_counter() {
        let e = AiError::Http {
            status: 503,
            body: "x".into(),
        };
        let m = retry_message(&e, 4, 1);
        assert!(m.contains("sibuk") && m.contains("4 dtk"));
        assert!(!m.contains('/'));
    }

    #[test]
    fn backoff_grows_and_caps() {
        let v: Vec<u64> = (1..=5).map(backoff_secs).collect();
        assert_eq!(v, [4, 8, 16, 32, 60]);
        assert_eq!(backoff_secs(50), 60);
    }

    #[test]
    fn retry_policy() {
        assert!(retryable(&AiError::RateLimited {
            retry_after_secs: None
        }));
        assert!(retryable(&AiError::Http {
            status: 503,
            body: String::new()
        }));
        assert!(!retryable(&AiError::Http {
            status: 400,
            body: String::new()
        }));
        assert!(!retryable(&AiError::Auth));
    }
}
