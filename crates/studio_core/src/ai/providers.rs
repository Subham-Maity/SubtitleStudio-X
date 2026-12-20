//! Local & cloud AI provider adapters (OpenAI-compatible, Gemini native, Anthropic native,
//! Groq/OpenAI Whisper ASR, Gemini one-shot audio, Ollama/LM Studio auto-detection).

use std::time::{Duration, Instant};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::secrets::{get_api_key, key_status, redact_secrets, secret_store_label};
use crate::ai::settings::validate_base_url;
use crate::error::CoreError;
use crate::whisper::{TranscribedSegment, TranscribedWord};

/// Summary of a supported provider exposed to Settings UI (never contains secrets).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatusInfo {
    pub id: String,
    pub label: String,
    pub kind: String, // "local" | "local_server" | "cloud"
    pub supports_asr: bool,
    pub supports_text: bool,
    pub supports_one_shot: bool,
    pub requires_key: bool,
    pub configured: bool,
    pub last4: Option<String>,
    pub store_label: String,
    pub default_base_url: Option<String>,
    pub default_asr_model: Option<String>,
    pub default_text_model: Option<String>,
    pub notes: String,
}

/// Result of testing a provider connection / API key.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub models: Vec<String>,
    pub message: String,
}

/// Detected local LLM server (Ollama or LM Studio).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLlmServer {
    pub provider: String, // "ollama" | "lm_studio"
    pub base_url: String,
    pub running: bool,
    pub models: Vec<String>,
}

/// List all known providers with safe OS keyring status.
#[must_use]
pub fn list_providers_status() -> Vec<ProviderStatusInfo> {
    struct Spec {
        id: &'static str,
        label: &'static str,
        kind: &'static str,
        supports_asr: bool,
        supports_text: bool,
        supports_one_shot: bool,
        requires_key: bool,
        default_base_url: Option<&'static str>,
        default_asr_model: Option<&'static str>,
        default_text_model: Option<&'static str>,
        notes: &'static str,
    }

    let store = secret_store_label().to_string();
    let specs: &[Spec] = &[
        Spec { id: "local_whisper", label: "Local Whisper (whisper.cpp)", kind: "local", supports_asr: true, supports_text: false, supports_one_shot: false, requires_key: false, default_base_url: None, default_asr_model: Some("large-v3-turbo-q5_0"), default_text_model: None, notes: "100% offline GPU/CPU speech recognition" },
        Spec { id: "local_translit", label: "Local Transliterator (Rule-based)", kind: "local", supports_asr: false, supports_text: true, supports_one_shot: false, requires_key: false, default_base_url: None, default_asr_model: None, default_text_model: Some("rule-based"), notes: "Instant offline Devanagari → Roman Hinglish (no English translation)" },
        Spec { id: "ollama", label: "Ollama (Local Server)", kind: "local_server", supports_asr: false, supports_text: true, supports_one_shot: false, requires_key: false, default_base_url: Some("http://localhost:11434/v1"), default_asr_model: None, default_text_model: Some("qwen2.5:7b"), notes: "Auto-detected on localhost:11434" },
        Spec { id: "lm_studio", label: "LM Studio (Local Server)", kind: "local_server", supports_asr: false, supports_text: true, supports_one_shot: false, requires_key: false, default_base_url: Some("http://localhost:1234/v1"), default_asr_model: None, default_text_model: Some("local-model"), notes: "Auto-detected on localhost:1234" },
        Spec { id: "gemini", label: "Google Gemini", kind: "cloud", supports_asr: true, supports_text: true, supports_one_shot: true, requires_key: true, default_base_url: Some("https://generativelanguage.googleapis.com"), default_asr_model: Some("gemini-2.5-flash"), default_text_model: Some("gemini-2.5-flash-lite"), notes: "Native text translate + one-shot audio Hinglish/English" },
        Spec { id: "groq", label: "Groq", kind: "cloud", supports_asr: true, supports_text: true, supports_one_shot: false, requires_key: true, default_base_url: Some("https://api.groq.com/openai/v1"), default_asr_model: Some("whisper-large-v3"), default_text_model: Some("llama-3.3-70b-versatile"), notes: "Very fast Whisper-large-v3 ASR + Llama text" },
        Spec { id: "openai", label: "OpenAI", kind: "cloud", supports_asr: true, supports_text: true, supports_one_shot: false, requires_key: true, default_base_url: Some("https://api.openai.com/v1"), default_asr_model: Some("gpt-4o-transcribe"), default_text_model: Some("gpt-4o-mini"), notes: "Whisper/GPT-4o ASR + GPT-4o mini translation" },
        Spec { id: "anthropic", label: "Anthropic Claude", kind: "cloud", supports_asr: false, supports_text: true, supports_one_shot: false, requires_key: true, default_base_url: Some("https://api.anthropic.com"), default_asr_model: None, default_text_model: Some("claude-3-5-haiku-latest"), notes: "Text only (no audio input)" },
        Spec { id: "deepseek", label: "DeepSeek", kind: "cloud", supports_asr: false, supports_text: true, supports_one_shot: false, requires_key: true, default_base_url: Some("https://api.deepseek.com/v1"), default_asr_model: None, default_text_model: Some("deepseek-chat"), notes: "Text only — very low cost" },
        Spec { id: "openrouter", label: "OpenRouter", kind: "cloud", supports_asr: false, supports_text: true, supports_one_shot: false, requires_key: true, default_base_url: Some("https://openrouter.ai/api/v1"), default_asr_model: None, default_text_model: Some("meta-llama/llama-3.3-70b-instruct:free"), notes: "Access many models including rotating free tiers" },
        Spec { id: "custom_openai", label: "Custom OpenAI-Compatible", kind: "cloud", supports_asr: false, supports_text: true, supports_one_shot: false, requires_key: false, default_base_url: None, default_asr_model: None, default_text_model: Some("default"), notes: "Requires user-confirmed https:// URL (or http://localhost)" },
    ];

    specs
        .iter()
        .map(|s| {
            let ks = if s.requires_key {
                key_status(s.id)
            } else {
                crate::ai::secrets::KeyStatus {
                    configured: true,
                    last4: None,
                    store_label: store.clone(),
                }
            };
            ProviderStatusInfo {
                id: s.id.to_string(),
                label: s.label.to_string(),
                kind: s.kind.to_string(),
                supports_asr: s.supports_asr,
                supports_text: s.supports_text,
                supports_one_shot: s.supports_one_shot,
                requires_key: s.requires_key,
                configured: ks.configured,
                last4: ks.last4,
                store_label: store.clone(),
                default_base_url: s.default_base_url.map(ToOwned::to_owned),
                default_asr_model: s.default_asr_model.map(ToOwned::to_owned),
                default_text_model: s.default_text_model.map(ToOwned::to_owned),
                notes: s.notes.to_string(),
            }
        })
        .collect()
}

fn http_client(timeout_secs: u64) -> Result<reqwest::Client, CoreError> {
    reqwest::Client::builder()
        .user_agent("SubtitleStudioX/0.2")
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| CoreError::Provider(format!("HTTP client init failed: {e}")))
}

fn openai_base_url_for(provider: &str, custom_base: Option<&str>) -> Result<String, CoreError> {
    let url = match provider {
        "openai" => "https://api.openai.com/v1".to_string(),
        "groq" => "https://api.groq.com/openai/v1".to_string(),
        "deepseek" => "https://api.deepseek.com/v1".to_string(),
        "openrouter" => "https://openrouter.ai/api/v1".to_string(),
        "ollama" => "http://localhost:11434/v1".to_string(),
        "lm_studio" => "http://localhost:1234/v1".to_string(),
        "custom_openai" => {
            let raw = custom_base
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CoreError::InvalidInput("Custom OpenAI-compatible base URL is not configured.".to_string())
                })?;
            validate_base_url(raw)?;
            raw.trim_end_matches('/').to_string()
        }
        other => {
            return Err(CoreError::InvalidInput(format!(
                "provider '{other}' is not OpenAI-compatible"
            )));
        }
    };
    Ok(url)
}

/// Detect local Ollama (`:11434`) and LM Studio (`:1234`) servers and list loaded models.
pub async fn detect_local_llms() -> Vec<LocalLlmServer> {
    let mut results = Vec::new();
    let Ok(client) = http_client(3) else {
        return results;
    };

    // Probe Ollama.
    let mut ollama_models = Vec::new();
    let mut ollama_running = false;
    if let Ok(resp) = client.get("http://localhost:11434/api/tags").send().await
        && resp.status().is_success()
    {
        ollama_running = true;
        if let Ok(text) = resp.text().await
            && let Ok(val) = serde_json::from_str::<Value>(&text)
            && let Some(arr) = val.get("models").and_then(Value::as_array)
        {
            for m in arr {
                if let Some(name) = m.get("name").and_then(Value::as_str) {
                    ollama_models.push(name.to_string());
                }
            }
        }
    }
    results.push(LocalLlmServer {
        provider: "ollama".to_string(),
        base_url: "http://localhost:11434/v1".to_string(),
        running: ollama_running,
        models: ollama_models,
    });

    // Probe LM Studio.
    let mut lms_models = Vec::new();
    let mut lms_running = false;
    if let Ok(resp) = client.get("http://localhost:1234/v1/models").send().await
        && resp.status().is_success()
    {
        lms_running = true;
        if let Ok(text) = resp.text().await
            && let Ok(val) = serde_json::from_str::<Value>(&text)
            && let Some(arr) = val.get("data").and_then(Value::as_array)
        {
            for m in arr {
                if let Some(id) = m.get("id").and_then(Value::as_str) {
                    lms_models.push(id.to_string());
                }
            }
        }
    }
    results.push(LocalLlmServer {
        provider: "lm_studio".to_string(),
        base_url: "http://localhost:1234/v1".to_string(),
        running: lms_running,
        models: lms_models,
    });

    results
}

/// Test connectivity & API key validity for a provider without exposing the key.
pub async fn test_provider_connection(
    provider: &str,
    custom_base_url: Option<&str>,
) -> ProviderTestResult {
    let start = Instant::now();
    let client = match http_client(12) {
        Ok(c) => c,
        Err(e) => {
            return ProviderTestResult {
                ok: false,
                latency_ms: 0,
                models: Vec::new(),
                message: e.to_string(),
            };
        }
    };

    match provider {
        "local_whisper" | "local_translit" => ProviderTestResult {
            ok: true,
            latency_ms: 0,
            models: Vec::new(),
            message: "Built-in local provider ready.".to_string(),
        },
        "ollama" | "lm_studio" => {
            let servers = detect_local_llms().await;
            if let Some(s) = servers.into_iter().find(|s| s.provider == provider) {
                ProviderTestResult {
                    ok: s.running,
                    latency_ms: start.elapsed().as_millis() as u64,
                    models: s.models,
                    message: if s.running {
                        "Local server reachable.".to_string()
                    } else {
                        "Server is not running on localhost.".to_string()
                    },
                }
            } else {
                ProviderTestResult {
                    ok: false,
                    latency_ms: start.elapsed().as_millis() as u64,
                    models: Vec::new(),
                    message: "Unable to probe local server.".to_string(),
                }
            }
        }
        "gemini" => {
            let Some(key) = get_api_key("gemini") else {
                return ProviderTestResult {
                    ok: false,
                    latency_ms: 0,
                    models: Vec::new(),
                    message: "No Gemini API key saved.".to_string(),
                };
            };
            let url = format!("https://generativelanguage.googleapis.com/v1beta/models?key={key}");
            match client.get(&url).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    let latency_ms = start.elapsed().as_millis() as u64;
                    if !status.is_success() {
                        return ProviderTestResult {
                            ok: false,
                            latency_ms,
                            models: Vec::new(),
                            message: redact_secrets(&format!("Gemini HTTP {status}: {body}")),
                        };
                    }
                    let models = serde_json::from_str::<Value>(&body)
                        .ok()
                        .and_then(|v| v.get("models").and_then(Value::as_array).cloned())
                        .map(|arr| {
                            arr.into_iter()
                                .filter_map(|m| {
                                    m.get("name")
                                        .and_then(Value::as_str)
                                        .map(|s| s.trim_start_matches("models/").to_string())
                                })
                                .take(25)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    ProviderTestResult {
                        ok: true,
                        latency_ms,
                        models,
                        message: "Gemini API key verified.".to_string(),
                    }
                }
                Err(e) => ProviderTestResult {
                    ok: false,
                    latency_ms: start.elapsed().as_millis() as u64,
                    models: Vec::new(),
                    message: redact_secrets(&e.to_string()),
                },
            }
        }
        "anthropic" => {
            let Some(key) = get_api_key("anthropic") else {
                return ProviderTestResult {
                    ok: false,
                    latency_ms: 0,
                    models: Vec::new(),
                    message: "No Anthropic API key saved.".to_string(),
                };
            };
            match client
                .get("https://api.anthropic.com/v1/models")
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    let latency_ms = start.elapsed().as_millis() as u64;
                    if !status.is_success() {
                        return ProviderTestResult {
                            ok: false,
                            latency_ms,
                            models: Vec::new(),
                            message: redact_secrets(&format!("Anthropic HTTP {status}: {body}")),
                        };
                    }
                    let models = extract_openai_model_ids(&body);
                    ProviderTestResult {
                        ok: true,
                        latency_ms,
                        models,
                        message: "Anthropic API key verified.".to_string(),
                    }
                }
                Err(e) => ProviderTestResult {
                    ok: false,
                    latency_ms: start.elapsed().as_millis() as u64,
                    models: Vec::new(),
                    message: redact_secrets(&e.to_string()),
                },
            }
        }
        _ => {
            let base = match openai_base_url_for(provider, custom_base_url) {
                Ok(b) => b,
                Err(e) => {
                    return ProviderTestResult {
                        ok: false,
                        latency_ms: 0,
                        models: Vec::new(),
                        message: e.to_string(),
                    };
                }
            };
            let key = get_api_key(provider);
            if key.is_none() && provider != "custom_openai" {
                return ProviderTestResult {
                    ok: false,
                    latency_ms: 0,
                    models: Vec::new(),
                    message: format!("No API key saved for {provider}."),
                };
            }
            let mut req = client.get(format!("{base}/models"));
            if let Some(k) = key {
                req = req.header("Authorization", format!("Bearer {k}"));
            }
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    let latency_ms = start.elapsed().as_millis() as u64;
                    if !status.is_success() {
                        return ProviderTestResult {
                            ok: false,
                            latency_ms,
                            models: Vec::new(),
                            message: redact_secrets(&format!("HTTP {status}: {body}")),
                        };
                    }
                    let models = extract_openai_model_ids(&body);
                    ProviderTestResult {
                        ok: true,
                        latency_ms,
                        models,
                        message: format!("{provider} connection verified."),
                    }
                }
                Err(e) => ProviderTestResult {
                    ok: false,
                    latency_ms: start.elapsed().as_millis() as u64,
                    models: Vec::new(),
                    message: redact_secrets(&e.to_string()),
                },
            }
        }
    }
}

fn extract_openai_model_ids(body: &str) -> Vec<String> {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("data").and_then(Value::as_array).cloned())
        .map(|arr| {
            arr.into_iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str).map(ToOwned::to_owned))
                .take(30)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

/// Send a text completion request to any configured text provider and return the raw text response.
pub async fn call_text_provider(
    provider: &str,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    custom_base_url: Option<&str>,
) -> Result<String, CoreError> {
    let client = http_client(90)?;

    match provider {
        "gemini" => {
            let key = get_api_key("gemini")
                .ok_or_else(|| CoreError::Provider("Gemini API key is not configured.".to_string()))?;
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={key}"
            );
            let payload = json!({
                "system_instruction": { "parts": [{ "text": system_prompt }] },
                "contents": [{ "role": "user", "parts": [{ "text": user_prompt }] }],
                "generationConfig": {
                    "temperature": 0.1,
                    "responseMimeType": "application/json"
                }
            });
            let resp = client
                .post(&url)
                .header("Content-Type", "application/json")
                .body(payload.to_string())
                .send()
                .await
                .map_err(|e| CoreError::Provider(redact_secrets(&e.to_string())))?;
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(CoreError::Provider(redact_secrets(&format!(
                    "Gemini HTTP {status}: {body}"
                ))));
            }
            let val: Value = serde_json::from_str(&body)
                .map_err(|e| CoreError::Provider(format!("invalid Gemini JSON: {e}")))?;
            val.pointer("/candidates/0/content/parts/0/text")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .ok_or_else(|| CoreError::Provider("empty response from Gemini".to_string()))
        }

        "anthropic" => {
            let key = get_api_key("anthropic")
                .ok_or_else(|| CoreError::Provider("Anthropic API key is not configured.".to_string()))?;
            let payload = json!({
                "model": model,
                "max_tokens": 4096,
                "temperature": 0.1,
                "system": system_prompt,
                "messages": [{ "role": "user", "content": user_prompt }]
            });
            let resp = client
                .post("https://api.anthropic.com/v1/messages")
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .header("Content-Type", "application/json")
                .body(payload.to_string())
                .send()
                .await
                .map_err(|e| CoreError::Provider(redact_secrets(&e.to_string())))?;
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(CoreError::Provider(redact_secrets(&format!(
                    "Anthropic HTTP {status}: {body}"
                ))));
            }
            let val: Value = serde_json::from_str(&body)
                .map_err(|e| CoreError::Provider(format!("invalid Anthropic JSON: {e}")))?;
            val.pointer("/content/0/text")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .ok_or_else(|| CoreError::Provider("empty response from Anthropic".to_string()))
        }

        _ => {
            let base = openai_base_url_for(provider, custom_base_url)?;
            let needs_key = !matches!(provider, "ollama" | "lm_studio" | "custom_openai");
            let key = get_api_key(provider);
            if needs_key && key.is_none() {
                return Err(CoreError::Provider(format!(
                    "API key for '{provider}' is not configured."
                )));
            }
            let payload = json!({
                "model": model,
                "temperature": 0.1,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            });
            let mut req = client
                .post(format!("{base}/chat/completions"))
                .header("Content-Type", "application/json")
                .body(payload.to_string());
            if let Some(k) = key {
                req = req.header("Authorization", format!("Bearer {k}"));
            }
            let resp = req
                .send()
                .await
                .map_err(|e| CoreError::Provider(redact_secrets(&e.to_string())))?;
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(CoreError::Provider(redact_secrets(&format!(
                    "{provider} HTTP {status}: {body}"
                ))));
            }
            let val: Value = serde_json::from_str(&body)
                .map_err(|e| CoreError::Provider(format!("invalid {provider} JSON: {e}")))?;
            val.pointer("/choices/0/message/content")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .ok_or_else(|| CoreError::Provider(format!("empty response from {provider}")))
        }
    }
}

/// Transcribe audio via Groq or OpenAI Whisper REST API (`multipart/form-data`).
pub async fn transcribe_cloud_whisper(
    provider: &str,
    model: &str,
    wav_bytes: &[u8],
    language: Option<&str>,
    time_offset_ms: i64,
) -> Result<(Vec<TranscribedSegment>, String), CoreError> {
    let url = match provider {
        "groq" => "https://api.groq.com/openai/v1/audio/transcriptions",
        "openai" => "https://api.openai.com/v1/audio/transcriptions",
        other => {
            return Err(CoreError::InvalidInput(format!(
                "provider '{other}' does not support Whisper cloud ASR"
            )));
        }
    };
    let key = get_api_key(provider)
        .ok_or_else(|| CoreError::Provider(format!("API key for '{provider}' is not configured.")))?;

    let boundary = format!("----ssxBoundary{}", uuid::Uuid::new_v4().simple());
    let mut body = Vec::with_capacity(wav_bytes.len() + 1024);

    let push_field = |buf: &mut Vec<u8>, name: &str, value: &str| {
        buf.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        buf.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    };

    push_field(&mut body, "model", model);
    push_field(&mut body, "response_format", "verbose_json");
    if let Some(lang) = language
        && !lang.is_empty()
        && lang != "auto"
    {
        let code = lang.split('-').next().unwrap_or(lang);
        push_field(&mut body, "language", code);
    }

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let client = http_client(180)?;
    let resp = client
        .post(url)
        .header("Authorization", format!("Bearer {key}"))
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .map_err(|e| CoreError::Provider(redact_secrets(&e.to_string())))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(CoreError::Provider(redact_secrets(&format!(
            "{provider} ASR HTTP {status}: {text}"
        ))));
    }

    let val: Value = serde_json::from_str(&text)
        .map_err(|e| CoreError::Provider(format!("invalid {provider} ASR response: {e}")))?;
    let detected = val
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("en")
        .to_string();

    let mut segments = Vec::new();
    if let Some(arr) = val.get("segments").and_then(Value::as_array) {
        for s in arr {
            let start_ms = (s.get("start").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0).round() as i64 + time_offset_ms;
            let end_ms = (s.get("end").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0).round() as i64 + time_offset_ms;
            let txt = s.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let nsp = s.get("no_speech_prob").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            if !txt.is_empty() {
                segments.push(TranscribedSegment {
                    start_ms: start_ms.max(0),
                    end_ms: end_ms.max(start_ms.max(0) + 100),
                    text: txt,
                    no_speech_prob: nsp,
                    words: Vec::new(),
                });
            }
        }
    } else if let Some(full) = val.get("text").and_then(Value::as_str)
        && !full.trim().is_empty()
    {
        segments.push(TranscribedSegment {
            start_ms: time_offset_ms.max(0),
            end_ms: time_offset_ms.max(0) + 5_000,
            text: full.trim().to_string(),
            no_speech_prob: 0.0,
            words: Vec::new(),
        });
    }

    Ok((segments, detected))
}

/// Transcribe audio via Gemini native inline audio (one-shot ASR returning timestamped JSON segments).
pub async fn transcribe_gemini_audio(
    model: &str,
    wav_bytes: &[u8],
    language_hint: &str,
    time_offset_ms: i64,
) -> Result<(Vec<TranscribedSegment>, String), CoreError> {
    let key = get_api_key("gemini")
        .ok_or_else(|| CoreError::Provider("Gemini API key is not configured.".to_string()))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(wav_bytes);
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={key}"
    );
    let prompt = format!(
        "Transcribe the spoken dialogue accurately in the source language (hint: {language_hint}). \
         Ignore background music, silence, and sound effects. Return ONLY a JSON object: \
         {{\"language\":\"<iso>\",\"segments\":[{{\"startMs\":0,\"endMs\":2500,\"text\":\"...\"}}]}}"
    );
    let payload = json!({
        "contents": [{
            "role": "user",
            "parts": [
                { "text": prompt },
                { "inlineData": { "mimeType": "audio/wav", "data": b64 } }
            ]
        }],
        "generationConfig": {
            "temperature": 0.1,
            "responseMimeType": "application/json"
        }
    });

    let client = http_client(180)?;
    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .body(payload.to_string())
        .send()
        .await
        .map_err(|e| CoreError::Provider(redact_secrets(&e.to_string())))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(CoreError::Provider(redact_secrets(&format!(
            "Gemini audio HTTP {status}: {body}"
        ))));
    }

    let val: Value = serde_json::from_str(&body)
        .map_err(|e| CoreError::Provider(format!("invalid Gemini audio JSON: {e}")))?;
    let inner_text = val
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::Provider("empty Gemini audio transcription".to_string()))?;

    let cleaned = strip_json_fence(inner_text);
    let parsed: Value = serde_json::from_str(cleaned)
        .map_err(|e| CoreError::Provider(format!("Gemini did not return valid segment JSON: {e}")))?;
    let lang = parsed
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("hi")
        .to_string();

    let mut segments = Vec::new();
    if let Some(arr) = parsed.get("segments").and_then(Value::as_array) {
        for s in arr {
            let start_ms = s.get("startMs").and_then(Value::as_i64).unwrap_or(0) + time_offset_ms;
            let end_ms = s.get("endMs").and_then(Value::as_i64).unwrap_or(start_ms + 2000) + time_offset_ms;
            let txt = s.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if !txt.is_empty() {
                segments.push(TranscribedSegment {
                    start_ms: start_ms.max(0),
                    end_ms: end_ms.max(start_ms.max(0) + 100),
                    text: txt,
                    no_speech_prob: 0.0,
                    words: Vec::<TranscribedWord>::new(),
                });
            }
        }
    }
    Ok((segments, lang))
}

/// Strip optional ```json ... ``` markdown code fences from an LLM response.
#[must_use]
pub fn strip_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    let without_open = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed);
    without_open
        .strip_suffix("```")
        .unwrap_or(without_open)
        .trim()
}

