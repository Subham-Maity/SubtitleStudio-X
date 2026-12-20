//! Types and DTOs for the persistent Extract & Translate job engine (`studio_core::jobs`).

use serde::{Deserialize, Serialize};

use crate::cues::{JobOutputFormat, SegmenterOptions, TimestampStyle};
use crate::whisper::VadSensitivity;

/// High-level status of a batch job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Cancelled,
    Failed,
}

impl JobStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    #[must_use]
    pub fn from_db(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "cancelled" => Self::Cancelled,
            "failed" => Self::Failed,
            _ => Self::Queued,
        }
    }
}

/// Truthful terminal or active state of a single item in a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobItemStatus {
    Queued,
    Running,
    Done,
    Skipped,
    Failed,
    Paused,
    Cancelled,
}

impl JobItemStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Paused => "paused",
            Self::Cancelled => "cancelled",
        }
    }

    #[must_use]
    pub fn from_db(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "done" => Self::Done,
            "skipped" => Self::Skipped,
            "failed" => Self::Failed,
            "paused" => Self::Paused,
            "cancelled" => Self::Cancelled,
            _ => Self::Queued,
        }
    }
}

/// Pipeline stage inside a job item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobItemStage {
    Queued,
    WaitingForGpu,
    Probing,
    ExtractingAudio,
    DetectingSpeech,
    DetectingLanguage,
    Transcribing,
    Translating,
    Writing,
    Done,
    Skipped,
    Failed,
    Paused,
    Cancelled,
}

impl JobItemStage {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::WaitingForGpu => "waiting_for_gpu",
            Self::Probing => "probing",
            Self::ExtractingAudio => "extracting_audio",
            Self::DetectingSpeech => "detecting_speech",
            Self::DetectingLanguage => "detecting_language",
            Self::Transcribing => "transcribing",
            Self::Translating => "translating",
            Self::Writing => "writing",
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Paused => "paused",
            Self::Cancelled => "cancelled",
        }
    }

    #[must_use]
    pub fn from_db(s: &str) -> Self {
        match s {
            "waiting_for_gpu" => Self::WaitingForGpu,
            "probing" => Self::Probing,
            "extracting_audio" => Self::ExtractingAudio,
            "detecting_speech" => Self::DetectingSpeech,
            "detecting_language" => Self::DetectingLanguage,
            "transcribing" => Self::Transcribing,
            "translating" => Self::Translating,
            "writing" => Self::Writing,
            "done" => Self::Done,
            "skipped" => Self::Skipped,
            "failed" => Self::Failed,
            "paused" => Self::Paused,
            "cancelled" => Self::Cancelled,
            _ => Self::Queued,
        }
    }
}

/// Explicit reason why an item was skipped (never fake-completed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    NoAudioStream,
    NoSpeech,
    TooShort,
    Duplicate,
    AlreadyDone,
}

impl SkipReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoAudioStream => "no_audio_stream",
            Self::NoSpeech => "no_speech",
            Self::TooShort => "too_short",
            Self::Duplicate => "duplicate",
            Self::AlreadyDone => "already_done",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::NoAudioStream => "No audio stream",
            Self::NoSpeech => "No speech detected",
            Self::TooShort => "Too short",
            Self::Duplicate => "Duplicate file",
            Self::AlreadyDone => "Already done",
        }
    }
}

/// Requested output language/script tracks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputTrack {
    Original,
    EnSimple,
    EnFaithful,
    Hinglish,
}

impl OutputTrack {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Original => "orig",
            Self::EnSimple => "en",
            Self::EnFaithful => "en-faithful",
            Self::Hinglish => "hi-roman",
        }
    }
}

/// How outputs are organized on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CombineMode {
    Separate,
    Merged,
    #[default]
    Both,
}

/// High-level processing preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingPreset {
    Fast,
    #[default]
    Balanced,
    MaxAccuracy,
    AllOffline,
    CheapestCloud,
}

/// Translation style instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TranslationStyle {
    #[default]
    Simple,
    Natural,
    Literal,
}

/// Sort order for scanned inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputSortOrder {
    #[default]
    Name,
    Date,
    Size,
}

/// Complete settings stored with each job (JSON-serialized in SQLite `jobs.settings_json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSettings {
    pub preset: ProcessingPreset,
    pub source_root: Option<String>,
    pub output_dir: String,
    pub include_subfolders: bool,
    pub skip_already_done: bool,
    pub force_reprocess: bool,
    pub retry_failed_only: bool,
    pub sort_order: InputSortOrder,
    pub skip_first_sec: u32,
    pub source_language: String,
    pub expected_language: String,
    pub output_tracks: Vec<OutputTrack>,
    pub translation_style: TranslationStyle,
    pub keep_english_words: bool,
    pub glossary: String,
    pub music_filter: bool,
    pub vad_sensitivity: VadSensitivity,
    pub heavy_music_isolation: bool,
    pub asr_provider: String,
    pub asr_model: String,
    pub text_provider: String,
    pub text_model: String,
    pub fallback_text_provider: Option<String>,
    pub fallback_text_model: Option<String>,
    pub max_parallel_translations: usize,
    pub use_translation_cache: bool,
    pub never_send_audio_to_cloud: bool,
    pub formats: Vec<JobOutputFormat>,
    pub combine_mode: CombineMode,
    pub timestamp_style: TimestampStyle,
    pub naming_template: String,
    pub segmenter: SegmenterOptions,
    pub also_create_projects: bool,
}

impl Default for JobSettings {
    fn default() -> Self {
        Self {
            preset: ProcessingPreset::Balanced,
            source_root: None,
            output_dir: String::new(),
            include_subfolders: false,
            skip_already_done: true,
            force_reprocess: false,
            retry_failed_only: false,
            sort_order: InputSortOrder::Name,
            skip_first_sec: 0,
            source_language: "auto".to_string(),
            expected_language: "hi".to_string(),
            output_tracks: vec![OutputTrack::Original, OutputTrack::EnSimple, OutputTrack::Hinglish],
            translation_style: TranslationStyle::Simple,
            keep_english_words: true,
            glossary: String::new(),
            music_filter: true,
            vad_sensitivity: VadSensitivity::Medium,
            heavy_music_isolation: false,
            asr_provider: "local_whisper".to_string(),
            asr_model: "large-v3-turbo-q5_0".to_string(),
            text_provider: "local_translit".to_string(),
            text_model: "rule-based".to_string(),
            fallback_text_provider: None,
            fallback_text_model: None,
            max_parallel_translations: 3,
            use_translation_cache: true,
            never_send_audio_to_cloud: true,
            formats: vec![JobOutputFormat::Srt, JobOutputFormat::TxtTimed, JobOutputFormat::TxtClean],
            combine_mode: CombineMode::Both,
            timestamp_style: TimestampStyle::FullMs,
            naming_template: "{name}.{lang}.{ext}".to_string(),
            segmenter: SegmenterOptions::default(),
            also_create_projects: false,
        }
    }
}

/// Optional per-file input trim configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInputSpec {
    pub file_path: String,
    pub trim_start_ms: Option<i64>,
    pub trim_end_ms: Option<i64>,
}

/// Stored segment row supporting Original + English + Hinglish tracks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSegment {
    pub id: String,
    pub job_item_id: String,
    pub seg_order: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub orig_text: String,
    pub en_text: Option<String>,
    pub en_faithful_text: Option<String>,
    pub hinglish_text: Option<String>,
    pub no_speech_prob: f32,
}

/// Single media item inside a batch job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobItem {
    pub id: String,
    pub job_id: String,
    pub item_order: i32,
    pub file_path: String,
    pub filename: String,
    pub safe_stem: String,
    pub size_bytes: u64,
    pub duration_ms: i64,
    pub speech_ms: i64,
    pub trim_start_ms: Option<i64>,
    pub trim_end_ms: Option<i64>,
    pub status: JobItemStatus,
    pub stage: JobItemStage,
    pub stage_label: String,
    pub progress_pct: u8,
    pub detected_language: Option<String>,
    pub lang_confidence: Option<f32>,
    pub model_used: Option<String>,
    pub translate_provider_used: Option<String>,
    pub skip_reason: Option<String>,
    pub error_message: Option<String>,
    pub retryable: bool,
    pub cue_count: usize,
    pub word_count: usize,
    pub eta_ms: Option<u64>,
    pub output_files: Vec<String>,
    pub updated_at: String,
}

/// Aggregate batch job persisted in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub status: JobStatus,
    pub settings: JobSettings,
    pub total_items: usize,
    pub done_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub overall_pct: u8,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub items: Vec<JobItem>,
    pub merged_outputs: Vec<String>,
}

/// Throttled event emitted on `job://update`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobUpdateEvent {
    pub job_id: String,
    pub status: JobStatus,
    pub done_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub total_items: usize,
    pub overall_pct: u8,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
    pub active_item_id: Option<String>,
    pub item: Option<JobItem>,
    pub merged_outputs: Vec<String>,
    pub finished: bool,
    pub summary_message: Option<String>,
}

/// Scanned input file discovered from a file list or folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedInput {
    pub file_path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub modified_epoch_ms: u64,
    pub extension: String,
    pub already_done: bool,
}

/// Pre-flight estimate displayed before starting a job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobEstimate {
    pub file_count: usize,
    pub est_speech_minutes: f64,
    pub est_tokens: u64,
    pub est_duration_sec: u64,
    pub est_cost_usd: f64,
    pub asr_summary: String,
    pub translate_summary: String,
    pub notes: Vec<String>,
}

