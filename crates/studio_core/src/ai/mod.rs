//! AI provider catalog, language registry, secrets, settings, adapters, and translation protocol.

pub mod providers;
pub mod secrets;
pub mod settings;
pub mod translate;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::jobs::types::{JobEstimate, JobSettings};
use crate::whisper::{is_vulkan_runtime_available, list_models};

pub use providers::{
    LocalLlmServer, ProviderStatusInfo, ProviderTestResult, call_text_provider, detect_local_llms,
    list_providers_status, strip_json_fence, test_provider_connection, transcribe_cloud_whisper,
    transcribe_gemini_audio,
};
pub use secrets::{
    KeyStatus, delete_api_key, get_api_key, key_status, redact_secrets, save_api_key,
    secret_store_label,
};
pub use settings::{
    AiSettings, load_ai_settings, push_recent_folder, save_ai_settings, validate_base_url,
};
pub use translate::{
    TextTask, TranslateBatchOptions, build_system_prompt, compute_cache_key,
    parse_and_validate_batch_response, translate_segments,
};

/// Provider comparison table entry loaded from `catalog.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogOption {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub label: String,
    pub slot: String, // "asr" | "text"
    pub hindi_accuracy: u8,
    pub speed_label: String,
    pub cost_per_hour_label: String,
    pub est_cost_per_hour_usd: f64,
    pub est_rtf_gpu: f64,
    pub est_rtf_cpu: f64,
    pub privacy: String,
    pub requires: String,
    pub is_cloud: bool,
    pub supports_audio: bool,
    pub supports_translate: bool,
    pub notes: String,
}

/// Supported language metadata entry loaded from `languages.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageCatalogEntry {
    pub code: String,
    pub name: String,
    pub whisper_code: Option<String>,
    pub script: String,
    #[serde(default)]
    pub asr_prompt: Option<String>,
    #[serde(default)]
    pub transliteration: Option<String>,
    pub tested_quality: String,
}

/// Auto-suggested provider pair based on detected hardware, local models, keys, and Ollama.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSuggestion {
    pub title: String,
    pub reason: String,
    pub asr_provider: String,
    pub asr_model: String,
    pub text_provider: String,
    pub text_model: String,
    pub est_cost_per_hour_usd: f64,
    pub offline_alt_title: String,
    pub offline_alt_asr_model: String,
    pub offline_alt_text_provider: String,
    pub offline_alt_text_model: String,
}

/// Load the indicative provider comparison catalog embedded from `catalog.json`.
#[must_use]
pub fn load_catalog() -> Vec<CatalogOption> {
    serde_json::from_str(include_str!("catalog.json")).unwrap_or_default()
}

/// Load the language registry embedded from `languages.json`.
#[must_use]
pub fn load_languages() -> Vec<LanguageCatalogEntry> {
    serde_json::from_str(include_str!("languages.json")).unwrap_or_default()
}

/// Recommend the best available ASR + Text combo from real local hardware & configured keys.
#[must_use]
pub fn suggest_setup(models_dir: &Path, local_servers: &[LocalLlmServer]) -> AutoSuggestion {
    let gpu = is_vulkan_runtime_available();
    let models = list_models(models_dir);
    let has_model = |id: &str| models.iter().any(|m| m.id == id && m.downloaded);
    let local_asr = if has_model("large-v3-turbo-q5_0") {
        "large-v3-turbo-q5_0"
    } else if has_model("large-v3") {
        "large-v3"
    } else if has_model("medium") {
        "medium"
    } else if has_model("small") {
        "small"
    } else if has_model("base") {
        "base"
    } else {
        "large-v3-turbo-q5_0"
    };

    let ollama_model = local_servers
        .iter()
        .find(|s| s.provider == "ollama" && s.running && !s.models.is_empty())
        .and_then(|s| s.models.first().cloned());

    let (offline_txt_p, offline_txt_m) = if let Some(ref m) = ollama_model {
        ("ollama".to_string(), m.clone())
    } else {
        ("local_translit".to_string(), "rule-based".to_string())
    };

    // Prefer lowest-cost high-accuracy saved cloud text provider while keeping ASR local on GPU.
    if get_api_key("gemini").is_some() {
        return AutoSuggestion {
            title: format!("Local Whisper {local_asr} + Gemini Flash-Lite"),
            reason: "Audio stays local; only text segments go to Gemini Flash-Lite (~$0.01/h).".to_string(),
            asr_provider: "local_whisper".to_string(),
            asr_model: local_asr.to_string(),
            text_provider: "gemini".to_string(),
            text_model: "gemini-2.5-flash-lite".to_string(),
            est_cost_per_hour_usd: 0.01,
            offline_alt_title: format!("All offline: Whisper {local_asr} + {offline_txt_p}"),
            offline_alt_asr_model: local_asr.to_string(),
            offline_alt_text_provider: offline_txt_p,
            offline_alt_text_model: offline_txt_m,
        };
    }

    if get_api_key("deepseek").is_some() {
        return AutoSuggestion {
            title: format!("Local Whisper {local_asr} + DeepSeek Chat"),
            reason: "Audio stays local; low-cost text translation via DeepSeek.".to_string(),
            asr_provider: "local_whisper".to_string(),
            asr_model: local_asr.to_string(),
            text_provider: "deepseek".to_string(),
            text_model: "deepseek-chat".to_string(),
            est_cost_per_hour_usd: 0.01,
            offline_alt_title: format!("All offline: Whisper {local_asr} + {offline_txt_p}"),
            offline_alt_asr_model: local_asr.to_string(),
            offline_alt_text_provider: offline_txt_p,
            offline_alt_text_model: offline_txt_m,
        };
    }

    if get_api_key("openai").is_some() {
        return AutoSuggestion {
            title: format!("Local Whisper {local_asr} + GPT-4o mini"),
            reason: "Audio stays local; high-accuracy English/Hinglish text via GPT-4o mini.".to_string(),
            asr_provider: "local_whisper".to_string(),
            asr_model: local_asr.to_string(),
            text_provider: "openai".to_string(),
            text_model: "gpt-4o-mini".to_string(),
            est_cost_per_hour_usd: 0.02,
            offline_alt_title: format!("All offline: Whisper {local_asr} + {offline_txt_p}"),
            offline_alt_asr_model: local_asr.to_string(),
            offline_alt_text_provider: offline_txt_p,
            offline_alt_text_model: offline_txt_m,
        };
    }

    if let Some(m) = ollama_model {
        return AutoSuggestion {
            title: format!("100% Offline: Whisper {local_asr} + Ollama ({m})"),
            reason: "Ollama detected locally — full privacy with zero API cost.".to_string(),
            asr_provider: "local_whisper".to_string(),
            asr_model: local_asr.to_string(),
            text_provider: "ollama".to_string(),
            text_model: m.clone(),
            est_cost_per_hour_usd: 0.0,
            offline_alt_title: format!("100% Offline: Whisper {local_asr} + Ollama ({m})"),
            offline_alt_asr_model: local_asr.to_string(),
            offline_alt_text_provider: "ollama".to_string(),
            offline_alt_text_model: m,
        };
    }

    let hw_note = if gpu { "GPU detected" } else { "CPU mode" };
    AutoSuggestion {
        title: format!("100% Offline: Whisper {local_asr} ({hw_note})"),
        reason: "Add a cloud API key (e.g. Gemini Flash-Lite) or run Ollama for higher-quality English translation.".to_string(),
        asr_provider: "local_whisper".to_string(),
        asr_model: local_asr.to_string(),
        text_provider: "local_translit".to_string(),
        text_model: "rule-based".to_string(),
        est_cost_per_hour_usd: 0.0,
        offline_alt_title: format!("100% Offline: Whisper {local_asr}"),
        offline_alt_asr_model: local_asr.to_string(),
        offline_alt_text_provider: "local_translit".to_string(),
        offline_alt_text_model: "rule-based".to_string(),
    }
}

/// Compute a pre-flight cost, token, and ETA estimate for a list of files.
#[must_use]
pub fn estimate_job(settings: &JobSettings, total_size_bytes: u64, file_count: usize) -> JobEstimate {
    let gpu = is_vulkan_runtime_available();
    let catalog = load_catalog();
    // Conservative heuristic: ~6 MB/min average compressed MP4 -> approximate speech ratio 0.72.
    let est_video_minutes = ((total_size_bytes as f64) / (6.0 * 1024.0 * 1024.0))
        .max(file_count as f64 * 0.5);
    let est_speech_minutes = (est_video_minutes * 0.72).max(file_count as f64 * 0.25);
    let est_speech_hours = est_speech_minutes / 60.0;

    let asr_entry = catalog
        .iter()
        .find(|c| c.provider == settings.asr_provider && c.model == settings.asr_model)
        .or_else(|| catalog.iter().find(|c| c.provider == settings.asr_provider));

    let text_entry = catalog
        .iter()
        .find(|c| c.provider == settings.text_provider && c.model == settings.text_model)
        .or_else(|| catalog.iter().find(|c| c.provider == settings.text_provider));

    let asr_rtf = asr_entry
        .map(|e| if gpu { e.est_rtf_gpu } else { e.est_rtf_cpu })
        .unwrap_or(if gpu { 0.12 } else { 1.0 });
    let text_rtf = text_entry
        .map(|e| if gpu { e.est_rtf_gpu } else { e.est_rtf_cpu })
        .unwrap_or(0.02);

    let est_duration_sec = ((est_speech_minutes * 60.0) * (asr_rtf + text_rtf)).round().max(5.0) as u64;
    let asr_cost = asr_entry.map(|e| e.est_cost_per_hour_usd * est_speech_hours).unwrap_or(0.0);
    let text_cost = text_entry.map(|e| e.est_cost_per_hour_usd * est_speech_hours).unwrap_or(0.0);
    // ~150 spoken words/min -> ~220 tokens/min input + output per track.
    let tracks_multiplier = settings.output_tracks.len().max(1) as f64;
    let est_tokens = if settings.text_provider == "local_translit" {
        0
    } else {
        (est_speech_minutes * 220.0 * tracks_multiplier).round() as u64
    };

    let mut notes = Vec::new();
    if settings.never_send_audio_to_cloud && asr_entry.is_some_and(|e| e.is_cloud) {
        notes.push("Blocked: 'Never send audio to the cloud' is enabled, switch ASR to Local Whisper.".to_string());
    }
    if settings.asr_model == "large-v3-turbo-q5_0"
        && settings.text_provider == "local_translit"
        && settings.output_tracks.iter().any(|t| matches!(t, crate::jobs::types::OutputTrack::EnSimple | crate::jobs::types::OutputTrack::EnFaithful))
    {
        notes.push("Tip: large-v3-turbo is weak at built-in translation. Add Gemini Flash-Lite or Ollama for clean English output.".to_string());
    }
    notes.push("Estimates are approximate; verify cloud pricing with your provider.".to_string());

    JobEstimate {
        file_count,
        est_speech_minutes: (est_speech_minutes * 10.0).round() / 10.0,
        est_tokens,
        est_duration_sec,
        est_cost_usd: ((asr_cost + text_cost) * 10000.0).round() / 10000.0,
        asr_summary: format!("{} ({})", settings.asr_provider, settings.asr_model),
        translate_summary: format!("{} ({})", settings.text_provider, settings.text_model),
        notes,
    }
}

