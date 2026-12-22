//! Whisper AI transcription, VAD, hallucination filtering, and model management.

pub mod engine;
pub mod filters;
pub mod models;
pub mod vad;

pub use engine::{
    AudioExtractOptions, TranscribedSegment, TranscribedWord, TranscriptionOptions,
    TranscriptionResult, WhisperEngine, WhisperTaskConfig, extract_audio_wav_16k,
    extract_audio_wav_16k_opts, is_vulkan_runtime_available, read_wav_pcm16_mono_f32,
    resolve_language_target,
};
pub use filters::{collapse_ngram_repetitions, is_hallucination_text, is_repeated_segment};
pub use models::{
    ModelDownloadProgress, WhisperModelInfo, delete_model, download_model, list_models,
    resolve_available_model, resolve_model_strict, resolve_silero_vad_model,
};
pub use vad::{
    MAX_CHUNK_SECS, SpeechRegion, VadConfig, VadSensitivity, detect_speech_regions,
    pick_language_sample_windows, plan_transcription_chunks, total_speech_ms,
};
