//! Persisted per-feature AI settings separating Subtitles from Extract & Translate.

use serde::{Deserialize, Serialize};

use crate::db::SqliteStudioRepository;
use crate::error::CoreError;

pub const AI_SETTINGS_KEY: &str = "ai_settings_v1";

/// Application-wide AI configuration stored in SQLite `app_settings` (never contains API keys).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    // Subtitles (Editor / Single Projects)
    pub subtitles_asr_provider: String,
    pub subtitles_asr_model: String,
    pub subtitles_language: String,
    pub prefer_gpu: bool,

    // Extract & Translate (Batch)
    pub batch_asr_provider: String,
    pub batch_asr_model: String,
    pub batch_text_provider: String,
    pub batch_text_model: String,
    pub batch_fallback_text_provider: Option<String>,
    pub batch_fallback_text_model: Option<String>,
    pub batch_concurrency: usize,
    pub use_translation_cache: bool,

    // Privacy & custom endpoints
    pub never_send_audio_to_cloud: bool,
    pub custom_openai_base_url: Option<String>,
    pub custom_base_url_approved: bool,

    // Workspace defaults
    pub default_output_subfolder: String,
    pub recent_folders: Vec<String>,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            subtitles_asr_provider: "local_whisper".to_string(),
            subtitles_asr_model: "large-v3-turbo-q5_0".to_string(),
            subtitles_language: "hi".to_string(),
            prefer_gpu: true,
            batch_asr_provider: "local_whisper".to_string(),
            batch_asr_model: "large-v3-turbo-q5_0".to_string(),
            batch_text_provider: "local_translit".to_string(),
            batch_text_model: "rule-based".to_string(),
            batch_fallback_text_provider: None,
            batch_fallback_text_model: None,
            batch_concurrency: 3,
            use_translation_cache: true,
            never_send_audio_to_cloud: true,
            custom_openai_base_url: None,
            custom_base_url_approved: false,
            default_output_subfolder: "SubtitleStudio Output".to_string(),
            recent_folders: Vec::new(),
        }
    }
}

/// Load persisted AI settings or return defaults.
#[must_use]
pub fn load_ai_settings(repo: &SqliteStudioRepository) -> AiSettings {
    repo.get_setting_json(AI_SETTINGS_KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Save AI settings into SQLite (validating custom base URL scheme rules).
pub fn save_ai_settings(
    repo: &SqliteStudioRepository,
    settings: &AiSettings,
) -> Result<(), CoreError> {
    if let Some(ref url) = settings.custom_openai_base_url
        && !url.trim().is_empty()
    {
        validate_base_url(url)?;
    }
    let json = serde_json::to_string(settings)?;
    repo.set_setting_json(AI_SETTINGS_KEY, &json)
}

/// Record a folder in `recent_folders` (most recent first, max 8 entries).
pub fn push_recent_folder(repo: &SqliteStudioRepository, folder: &str) -> Result<(), CoreError> {
    let mut settings = load_ai_settings(repo);
    settings.recent_folders.retain(|f| f != folder);
    settings.recent_folders.insert(0, folder.to_string());
    settings.recent_folders.truncate(8);
    save_ai_settings(repo, &settings)
}

/// Enforce HTTPS for remote URLs; allow plain `http://` only for localhost/loopback.
pub fn validate_base_url(url: &str) -> Result<(), CoreError> {
    let trimmed = url.trim().to_ascii_lowercase();
    if trimmed.starts_with("https://") {
        return Ok(());
    }
    if trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://127.0.0.1")
        || trimmed.starts_with("http://[::1]")
    {
        return Ok(());
    }
    Err(CoreError::InvalidInput(
        "Custom base URL must use https:// (plain http:// is only allowed for localhost).".to_string(),
    ))
}

