//! Legacy batch folder transcription/translation helpers (Phase 0 hotfixes applied).
//! New UI flows use `studio_core::jobs::JobManager`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::cues::{SegmenterOptions, segment_transcript};
use crate::error::CoreError;
use crate::media::{SidecarBinaries, probe_audio_codec};
use crate::paths::StudioPaths;
use crate::whisper::{
    AudioExtractOptions, TranscriptionOptions, TranscriptionResult, VadConfig, WhisperEngine,
    detect_speech_regions, extract_audio_wav_16k_opts, pick_language_sample_windows,
    read_wav_pcm16_mono_f32, resolve_available_model, resolve_model_strict,
};

/// Output timestamp mode for batch `.txt` exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BatchTimestampMode {
    With,
    Without,
    Both,
}

/// Persistent resume entry stored in `SubtitleStudio Output/.ssx-manifest.json` (or legacy `transcript/index.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchIndexItem {
    pub id: usize,
    pub filename: String,
    pub file_path: String,
    pub size_bytes: u64,
    pub status: String,
    pub detected_language: Option<String>,
    pub is_hindi: bool,
    pub translated_to_english: bool,
    pub model_used: Option<String>,
    pub transcript_txt_path: Option<String>,
    pub cue_count: usize,
    pub word_count: usize,
    pub error: Option<String>,
    pub processed_at: Option<String>,
}

/// Progress update emitted for a batch folder run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchProgressEvent {
    pub current_index: usize,
    pub total: usize,
    pub filename: String,
    pub status: String,
    pub pct: u8,
    pub log_message: String,
    pub merged_txt_path: Option<String>,
}

const VIDEO_EXTS: &[&str] = &["mp4", "mov", "mkv", "avi", "webm", "flv", "wmv", "m4v"];

/// Format milliseconds as `HH:MM:SS.mmm`.
#[must_use]
pub fn format_batch_ms(ms: i64) -> String {
    let clamped = ms.max(0);
    let total_sec = clamped / 1000;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    let millis = clamped % 1000;
    format!("{h:02}:{m:02}:{s:02}.{millis:03}")
}

/// Scan `folder` for videos and merge with existing resume state inside `SubtitleStudio Output/`.
/// Never writes `index.json` into the source folder root.
pub fn load_or_create_batch_index(folder: &Path) -> Result<Vec<BatchIndexItem>, CoreError> {
    let output_dir = folder.join("SubtitleStudio Output");
    std::fs::create_dir_all(&output_dir)?;

    let index_path = output_dir.join("index.json");
    let existing: Vec<BatchIndexItem> = if index_path.is_file() {
        std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let existing_map: HashMap<String, BatchIndexItem> = existing
        .into_iter()
        .map(|item| (item.filename.clone(), item))
        .collect();

    let mut video_files: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let is_video = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| VIDEO_EXTS.contains(&ext.to_ascii_lowercase().as_str()));
        if is_video {
            video_files.push(p);
        }
    }
    video_files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let updated: Vec<BatchIndexItem> = video_files
        .into_iter()
        .enumerate()
        .map(|(idx, p)| {
            let filename = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            let size_bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if let Some(mut prev) = existing_map.get(&filename).cloned() {
                if prev.status == "completed" && prev.word_count == 0 {
                    prev.status = "pending".to_string();
                }
                prev.id = idx + 1;
                prev.file_path = p.to_string_lossy().into_owned();
                prev.size_bytes = size_bytes;
                prev
            } else {
                BatchIndexItem {
                    id: idx + 1,
                    filename,
                    file_path: p.to_string_lossy().into_owned(),
                    size_bytes,
                    status: "pending".to_string(),
                    detected_language: None,
                    is_hindi: false,
                    translated_to_english: false,
                    model_used: None,
                    transcript_txt_path: None,
                    cue_count: 0,
                    word_count: 0,
                    error: None,
                    processed_at: None,
                }
            }
        })
        .collect();

    save_batch_index(&output_dir, &updated)?;
    Ok(updated)
}

fn save_batch_index(output_dir: &Path, list: &[BatchIndexItem]) -> Result<(), CoreError> {
    std::fs::create_dir_all(output_dir)?;
    let json = serde_json::to_string_pretty(list)?;
    std::fs::write(output_dir.join("index.json"), json)?;
    Ok(())
}

/// Execute batch folder transcription/translation using the user's selected model,
/// VAD speech detection, real Whisper segment progress, and truthful `skipped` status.
#[allow(clippy::too_many_arguments)]
pub async fn run_batch_folder<F>(
    folder: &Path,
    timestamp_mode: BatchTimestampMode,
    force_restart: bool,
    paths: &StudioPaths,
    sidecars: &SidecarBinaries,
    whisper: Arc<WhisperEngine>,
    preferred_model: Option<&str>,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<(Vec<BatchIndexItem>, PathBuf), CoreError>
where
    F: Fn(BatchProgressEvent) + Send + Sync + 'static,
{
    let (model_path, model_id) = match preferred_model {
        Some(pref) if !pref.trim().is_empty() => resolve_model_strict(&paths.models_dir, pref)?,
        _ => {
            let p = resolve_available_model(&paths.models_dir, None).ok_or_else(|| {
                CoreError::NotFound(
                    "No Whisper model downloaded. Download one in Settings → AI.".to_string(),
                )
            })?;
            let id = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();
            (p, id)
        }
    };

    let mut index_list = load_or_create_batch_index(folder)?;
    let output_dir = folder.join("SubtitleStudio Output");
    let merged_path = output_dir.join("merged_all_translations_en.txt");
    let on_progress = Arc::new(on_progress);

    let pending_indices: Vec<usize> = index_list
        .iter()
        .enumerate()
        .filter(|(_, item)| force_restart || item.status != "completed")
        .map(|(i, _)| i)
        .collect();

    let total = pending_indices.len();
    for (pos, list_idx) in pending_indices.into_iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let filename = index_list[list_idx].filename.clone();
        let video_path = PathBuf::from(&index_list[list_idx].file_path);
        index_list[list_idx].status = "in-progress".to_string();
        index_list[list_idx].model_used = Some(model_id.clone());
        save_batch_index(&output_dir, &index_list)?;

        on_progress(BatchProgressEvent {
            current_index: pos + 1,
            total,
            filename: filename.clone(),
            status: "in-progress".to_string(),
            pct: 5,
            log_message: format!("Probing audio for {filename} ({model_id})..."),
            merged_txt_path: None,
        });

        let temp_wav = paths
            .temp_dir
            .join(format!("batch_{}_{}.wav", list_idx, Utc::now().timestamp_millis()));

        let audio_codec = probe_audio_codec(&sidecars.ffprobe, &video_path).await?;
        if audio_codec.is_none() {
            index_list[list_idx].status = "skipped".to_string();
            index_list[list_idx].error = Some("No audio stream".to_string());
            index_list[list_idx].processed_at = Some(Utc::now().to_rfc3339());
            save_batch_index(&output_dir, &index_list)?;
            on_progress(BatchProgressEvent {
                current_index: pos + 1,
                total,
                filename,
                status: "skipped".to_string(),
                pct: 100,
                log_message: "Skipped: no audio stream".to_string(),
                merged_txt_path: None,
            });
            continue;
        }

        let extract_opts = AudioExtractOptions {
            music_cleanup_filter: true,
            ..Default::default()
        };

        let res: Result<bool, CoreError> = async {
            extract_audio_wav_16k_opts(&sidecars.ffmpeg, &video_path, &temp_wav, &extract_opts)
                .await?;
            let pcm = Arc::new(
                tokio::task::spawn_blocking({
                    let wp = temp_wav.clone();
                    move || read_wav_pcm16_mono_f32(&wp)
                })
                .await
                .map_err(|e| CoreError::Process(e.to_string()))??,
            );

            let regions = detect_speech_regions(&pcm, VadConfig::default());
            if regions.is_empty() {
                return Ok(false);
            }

            let windows = pick_language_sample_windows(&regions, pcm.len());
            let (detected_lang, conf) = tokio::task::spawn_blocking({
                let w = Arc::clone(&whisper);
                let mp = model_path.clone();
                let p = Arc::clone(&pcm);
                move || w.detect_language_voted(&mp, &p, &windows, "hi")
            })
            .await
            .map_err(|e| CoreError::Process(e.to_string()))??;
            let is_hindi = matches!(detected_lang.as_str(), "hi" | "ur");
            let effective_mode = if detected_lang == "en" {
                "en-same"
            } else {
                "en"
            };

            let fn_cb = filename.clone();
            let prog_cb = Arc::clone(&on_progress);
            let opts = TranscriptionOptions {
                language_mode: Some(effective_mode.to_string()),
                ..Default::default()
            };

            let trans = tokio::task::spawn_blocking({
                let w = Arc::clone(&whisper);
                let mp = model_path.clone();
                let p = Arc::clone(&pcm);
                let cancel_cb = cancel.clone();
                move || {
                    w.transcribe_with_options(&mp, &p, &opts, cancel_cb, move |pct, msg| {
                        let scaled = 15 + ((u16::from(pct) * 80) / 100) as u8;
                        prog_cb(BatchProgressEvent {
                            current_index: pos + 1,
                            total,
                            filename: fn_cb.clone(),
                            status: "in-progress".to_string(),
                            pct: scaled.min(95),
                            log_message: msg,
                            merged_txt_path: None,
                        });
                    })
                }
            })
            .await
            .map_err(|e| CoreError::Process(e.to_string()))??;

            if trans.segments.is_empty() {
                return Ok(false);
            }

            let cues = segment_transcript(&trans.segments, SegmenterOptions::default());

            let stem = Path::new(&filename)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&filename);
            let txt_path = output_dir.join(format!("{stem}.en.txt"));
            let txt = build_txt_content(
                &filename,
                &trans,
                &cues,
                &detected_lang,
                is_hindi,
                (conf * 100.0).round() as u32,
                timestamp_mode,
            );
            std::fs::write(&txt_path, txt)?;

            index_list[list_idx].status = "completed".to_string();
            index_list[list_idx].detected_language = Some(detected_lang);
            index_list[list_idx].is_hindi = is_hindi;
            index_list[list_idx].translated_to_english = true;
            index_list[list_idx].model_used = Some(trans.model_used);
            index_list[list_idx].transcript_txt_path = Some(txt_path.to_string_lossy().into_owned());
            index_list[list_idx].cue_count = cues.len();
            index_list[list_idx].word_count = trans.words.len();
            index_list[list_idx].error = None;
            index_list[list_idx].processed_at = Some(Utc::now().to_rfc3339());
            save_batch_index(&output_dir, &index_list)?;
            write_merged_master(folder, &index_list, timestamp_mode, &merged_path)?;
            Ok(true)
        }
        .await;

        let _ = std::fs::remove_file(&temp_wav);

        match res {
            Ok(true) => {
                on_progress(BatchProgressEvent {
                    current_index: pos + 1,
                    total,
                    filename,
                    status: "completed".to_string(),
                    pct: 100,
                    log_message: "Completed and merged.".to_string(),
                    merged_txt_path: Some(merged_path.to_string_lossy().into_owned()),
                });
            }
            Ok(false) => {
                index_list[list_idx].status = "skipped".to_string();
                index_list[list_idx].error = Some("No speech detected".to_string());
                index_list[list_idx].processed_at = Some(Utc::now().to_rfc3339());
                save_batch_index(&output_dir, &index_list)?;
                on_progress(BatchProgressEvent {
                    current_index: pos + 1,
                    total,
                    filename,
                    status: "skipped".to_string(),
                    pct: 100,
                    log_message: "Skipped: no speech detected".to_string(),
                    merged_txt_path: None,
                });
            }
            Err(CoreError::NoAudioStream) => {
                index_list[list_idx].status = "skipped".to_string();
                index_list[list_idx].error = Some("No audio stream".to_string());
                index_list[list_idx].processed_at = Some(Utc::now().to_rfc3339());
                save_batch_index(&output_dir, &index_list)?;
                on_progress(BatchProgressEvent {
                    current_index: pos + 1,
                    total,
                    filename,
                    status: "skipped".to_string(),
                    pct: 100,
                    log_message: "Skipped: no audio stream".to_string(),
                    merged_txt_path: None,
                });
            }
            Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
            Err(err) => {
                let msg = err.to_string();
                index_list[list_idx].status = "failed".to_string();
                index_list[list_idx].error = Some(msg.clone());
                save_batch_index(&output_dir, &index_list)?;
                on_progress(BatchProgressEvent {
                    current_index: pos + 1,
                    total,
                    filename,
                    status: "failed".to_string(),
                    pct: 0,
                    log_message: msg,
                    merged_txt_path: None,
                });
            }
        }
    }

    write_merged_master(folder, &index_list, timestamp_mode, &merged_path)?;
    Ok((index_list, merged_path))
}

fn build_txt_content(
    filename: &str,
    trans: &TranscriptionResult,
    cues: &[crate::cues::SegmentedCue],
    detected_lang: &str,
    is_hindi: bool,
    confidence_pct: u32,
    mode: BatchTimestampMode,
) -> String {
    let mut out = String::new();
    let sep = "================================================================================\n";
    out.push_str(sep);
    out.push_str(&format!("FILE: {filename}\n"));
    out.push_str(&format!(
        "ORIGINAL LANGUAGE: {} ({}) [Confidence: {confidence_pct}%]\n",
        detected_lang.to_uppercase(),
        if is_hindi { "Hindi" } else { detected_lang }
    ));
    out.push_str(&format!("MODEL: {}\n", trans.model_used));
    out.push_str(&format!(
        "TASK: {}\n",
        if trans.task == "translate" {
            format!("Translated from {detected_lang} to English")
        } else {
            "Direct English Transcription".to_string()
        }
    ));
    out.push_str(&format!("TOTAL WORDS: {}\n", trans.words.len()));
    if mode != BatchTimestampMode::Without {
        out.push_str(&format!("TOTAL CUES: {}\n", cues.len()));
    }
    out.push_str(&format!("PROCESSED AT: {}\n", Utc::now().to_rfc3339()));
    out.push_str(sep);
    out.push('\n');

    let full_text = cues
        .iter()
        .map(|c| c.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    match mode {
        BatchTimestampMode::Without => {
            out.push_str(&full_text);
            out.push('\n');
        }
        BatchTimestampMode::With => {
            for c in cues {
                out.push_str(&format!(
                    "[{} --> {}] {}\n",
                    format_batch_ms(c.start_ms),
                    format_batch_ms(c.end_ms),
                    c.text
                ));
            }
        }
        BatchTimestampMode::Both => {
            for c in cues {
                out.push_str(&format!(
                    "[{} --> {}] {}\n",
                    format_batch_ms(c.start_ms),
                    format_batch_ms(c.end_ms),
                    c.text
                ));
            }
            out.push_str("\n--- FULL TEXT ---\n");
            out.push_str(&full_text);
            out.push('\n');
        }
    }
    out
}

fn write_merged_master(
    folder: &Path,
    index_list: &[BatchIndexItem],
    mode: BatchTimestampMode,
    merged_path: &Path,
) -> Result<(), CoreError> {
    let completed: Vec<&BatchIndexItem> = index_list
        .iter()
        .filter(|i| i.status == "completed" && i.transcript_txt_path.is_some())
        .collect();

    let mut out = String::new();
    let sep = "================================================================================\n";
    out.push_str(sep);
    out.push_str("SUBTITLESTUDIO X — MASTER ENGLISH TRANSLATIONS\n");
    out.push_str(&format!("Source Directory: {}\n", folder.display()));
    out.push_str(&format!("Total Videos: {}\n", index_list.len()));
    out.push_str(&format!("Completed: {}\n", completed.len()));
    out.push_str(&format!("Format Mode: {mode:?}\n"));
    out.push_str(&format!("Last Updated: {}\n", Utc::now().to_rfc3339()));
    out.push_str(sep);
    out.push_str("\nTABLE OF CONTENTS:\n");
    for (idx, item) in completed.iter().enumerate() {
        out.push_str(&format!(
            "  {}. [{}] - {} (model: {}) | Words: {}\n",
            idx + 1,
            item.filename,
            item.detected_language.as_deref().unwrap_or("unknown"),
            item.model_used.as_deref().unwrap_or("unknown"),
            item.word_count
        ));
    }
    out.push_str(&format!("\n{sep}\n"));

    for (idx, item) in completed.iter().enumerate() {
        if let Some(ref p) = item.transcript_txt_path
            && let Ok(text) = std::fs::read_to_string(p)
        {
            out.push_str(&format!(
                "\n### VIDEO [{}/{}]: {}\n\n",
                idx + 1,
                completed.len(),
                item.filename
            ));
            out.push_str(&text);
            out.push_str("\n\n");
        }
    }

    std::fs::write(merged_path, out)?;
    Ok(())
}
