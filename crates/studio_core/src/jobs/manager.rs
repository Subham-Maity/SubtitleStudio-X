//! Background `JobManager` orchestrating Extract & Translate jobs with SQLite
//! persistence, shared GPU scheduling, pause/resume/cancel/retry, and temp protection.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};

use chrono::Utc;
use tokio_util::sync::CancellationToken;

use crate::ai::{
    TextTask, TranslateBatchOptions, load_ai_settings, push_recent_folder,
    transcribe_cloud_whisper, transcribe_gemini_audio, translate_segments,
};
use crate::cues::{
    JobOutputFormat, ManifestEntry, OutputManifest, WritableCue, WritableItem,
    compute_collision_safe_stems, format_output_filename, read_manifest, render_merged,
    render_single, segment_transcript, wrap_lines, write_manifest,
};
use crate::db::SqliteStudioRepository;
use crate::error::CoreError;
use crate::jobs::types::{
    CombineMode, InputSortOrder, Job, JobInputSpec, JobItem, JobItemStage, JobItemStatus,
    JobSegment, JobSettings, JobStatus, JobUpdateEvent, OutputTrack, ScannedInput, SkipReason,
};
use crate::media::{SidecarBinaries, probe_audio_codec, probe_video};
use crate::paths::StudioPaths;
use crate::queue::InferenceScheduler;
use crate::whisper::{
    AudioExtractOptions, TranscribedSegment, TranscriptionOptions, VadConfig, WhisperEngine,
    detect_speech_regions, extract_audio_wav_16k_opts, pick_language_sample_windows,
    plan_transcription_chunks, read_wav_pcm16_mono_f32, resolve_model_strict, total_speech_ms,
};

const VIDEO_EXTS: &[&str] = &["mp4", "mov", "mkv", "avi", "webm", "flv", "wmv", "m4v"];

/// Callback emitting throttled `job://update` events to the desktop UI.
pub type JobEmitter = Arc<dyn Fn(JobUpdateEvent) + Send + Sync + 'static>;

/// Manages durable Extract & Translate jobs across tab switches and app restarts.
pub struct JobManager {
    repo: Arc<SqliteStudioRepository>,
    paths: StudioPaths,
    sidecars: SidecarBinaries,
    whisper: Arc<WhisperEngine>,
    scheduler: InferenceScheduler,
    active_job_id: Arc<Mutex<Option<String>>>,
    cancel_tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
    paused_jobs: Arc<Mutex<HashSet<String>>>,
    pending_queue: Arc<Mutex<VecDeque<String>>>,
    protected_temp_paths: Arc<Mutex<HashSet<PathBuf>>>,
}

impl JobManager {
    #[must_use]
    pub fn new(
        repo: Arc<SqliteStudioRepository>,
        paths: StudioPaths,
        sidecars: SidecarBinaries,
        whisper: Arc<WhisperEngine>,
        scheduler: InferenceScheduler,
    ) -> Self {
        Self {
            repo,
            paths,
            sidecars,
            whisper,
            scheduler,
            active_job_id: Arc::new(Mutex::new(None)),
            cancel_tokens: Arc::new(Mutex::new(HashMap::new())),
            paused_jobs: Arc::new(Mutex::new(HashSet::new())),
            pending_queue: Arc::new(Mutex::new(VecDeque::new())),
            protected_temp_paths: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Temp WAV paths owned by currently running jobs (protected from junk cleaner).
    #[must_use]
    pub fn protected_temp_paths(&self) -> HashSet<PathBuf> {
        self.protected_temp_paths
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Scan files or a directory recursively for supported videos.
    pub fn scan_inputs(
        paths: &[String],
        include_subfolders: bool,
        sort_order: InputSortOrder,
        output_dir: Option<&str>,
    ) -> Result<Vec<ScannedInput>, CoreError> {
        let manifest_done: HashSet<String> = output_dir
            .filter(|s| !s.trim().is_empty())
            .and_then(|d| read_manifest(Path::new(d)))
            .map(|m| {
                m.items
                    .into_iter()
                    .filter(|i| i.status == "done")
                    .map(|i| i.file_path.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();

        let mut discovered: Vec<PathBuf> = Vec::new();
        for raw in paths {
            let p = PathBuf::from(raw);
            if p.is_file() {
                if is_supported_video(&p) {
                    discovered.push(p);
                }
            } else if p.is_dir() {
                collect_videos_in_dir(&p, include_subfolders, &mut discovered);
            }
        }

        // Deduplicate by lowercased path string.
        let mut seen = HashSet::new();
        discovered.retain(|p| seen.insert(p.to_string_lossy().to_ascii_lowercase()));

        let mut rows: Vec<ScannedInput> = discovered
            .into_iter()
            .map(|p| {
                let meta = std::fs::metadata(&p).ok();
                let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let modified_epoch_ms = meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let extension = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let filename = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("video")
                    .to_string();
                let fp = p.to_string_lossy().into_owned();
                let already_done = manifest_done.contains(&fp.to_ascii_lowercase());
                ScannedInput {
                    file_path: fp,
                    filename,
                    size_bytes,
                    modified_epoch_ms,
                    extension,
                    already_done,
                }
            })
            .collect();

        match sort_order {
            InputSortOrder::Name => rows.sort_by_key(|a| a.filename.to_lowercase()),
            InputSortOrder::Date => rows.sort_by_key(|a| std::cmp::Reverse(a.modified_epoch_ms)),
            InputSortOrder::Size => rows.sort_by_key(|a| std::cmp::Reverse(a.size_bytes)),
        }

        Ok(rows)
    }

    /// Create and enqueue a persistent job, returning its snapshot immediately.
    pub fn create_job(
        self: &Arc<Self>,
        mut settings: JobSettings,
        inputs: Vec<JobInputSpec>,
        emitter: JobEmitter,
    ) -> Result<Job, CoreError> {
        if inputs.is_empty() {
            return Err(CoreError::InvalidInput("No video files selected.".to_string()));
        }

        // Enforce privacy guard before starting.
        let is_cloud_asr = matches!(settings.asr_provider.as_str(), "groq" | "openai" | "gemini");
        if settings.never_send_audio_to_cloud && is_cloud_asr {
            return Err(CoreError::InvalidInput(
                "'Never send audio to the cloud' is enabled. Switch ASR provider to Local Whisper or disable that toggle in Settings → AI.".to_string(),
            ));
        }

        // Resolve default output folder `<source_root>/SubtitleStudio Output`.
        if settings.output_dir.trim().is_empty() {
            let ai_cfg = load_ai_settings(&self.repo);
            let sub = if ai_cfg.default_output_subfolder.trim().is_empty() {
                "SubtitleStudio Output"
            } else {
                ai_cfg.default_output_subfolder.trim()
            };
            let base_dir = settings
                .source_root
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .or_else(|| Path::new(&inputs[0].file_path).parent().map(Path::to_path_buf))
                .unwrap_or_else(|| self.paths.exports_dir.clone());
            settings.output_dir = base_dir.join(sub).to_string_lossy().into_owned();
        }

        if let Some(ref root) = settings.source_root
            && Path::new(root).is_dir()
        {
            let _ = push_recent_folder(&self.repo, root);
        }

        let input_paths: Vec<PathBuf> = inputs.iter().map(|i| PathBuf::from(&i.file_path)).collect();
        let stems = compute_collision_safe_stems(&input_paths);

        let initial_rows: Vec<crate::jobs::repo::InitialJobItemRow> = inputs
            .into_iter()
            .map(|spec| {
                let p = PathBuf::from(&spec.file_path);
                let filename = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("video")
                    .to_string();
                let safe_stem = stems
                    .get(&p)
                    .cloned()
                    .unwrap_or_else(|| "video".to_string());
                let size_bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                (
                    spec.file_path,
                    filename,
                    safe_stem,
                    size_bytes,
                    spec.trim_start_ms,
                    spec.trim_end_ms,
                )
            })
            .collect();

        let job = self.repo.create_batch_job(&settings, &initial_rows)?;
        self.enqueue_or_start(job.id.clone(), emitter);
        Ok(job)
    }

    /// Resume a paused or interrupted job from SQLite.
    pub fn resume_job(self: &Arc<Self>, job_id: &str, emitter: JobEmitter) -> Result<(), CoreError> {
        if let Ok(mut paused) = self.paused_jobs.lock() {
            paused.remove(job_id);
        }
        let job = self
            .repo
            .get_batch_job(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("job {job_id}")))?;
        self.repo
            .update_batch_job_status(job_id, JobStatus::Queued, job.elapsed_ms, None, None)?;
        self.enqueue_or_start(job_id.to_string(), emitter);
        Ok(())
    }

    /// Pause a running job cleanly after the current safe checkpoint.
    pub fn pause_job(&self, job_id: &str) -> Result<(), CoreError> {
        if let Ok(mut paused) = self.paused_jobs.lock() {
            paused.insert(job_id.to_string());
        }
        if let Ok(tokens) = self.cancel_tokens.lock()
            && let Some(tok) = tokens.get(job_id)
        {
            tok.cancel();
        }
        if let Some(job) = self.repo.get_batch_job(job_id)? {
            self.repo
                .update_batch_job_status(job_id, JobStatus::Paused, job.elapsed_ms, None, None)?;
        }
        Ok(())
    }

    /// Cancel a running or queued job permanently.
    pub fn cancel_job(&self, job_id: &str) -> Result<(), CoreError> {
        if let Ok(mut paused) = self.paused_jobs.lock() {
            paused.remove(job_id);
        }
        if let Ok(mut q) = self.pending_queue.lock() {
            q.retain(|id| id != job_id);
        }
        if let Ok(mut tokens) = self.cancel_tokens.lock()
            && let Some(tok) = tokens.remove(job_id)
        {
            tok.cancel();
        }
        if let Some(job) = self.repo.get_batch_job(job_id)? {
            self.repo.update_batch_job_status(
                job_id,
                JobStatus::Cancelled,
                job.elapsed_ms,
                None,
                None,
            )?;
        }
        Ok(())
    }

    /// Reset a single failed/skipped item and enqueue its job to process it.
    pub fn retry_item(
        self: &Arc<Self>,
        item_id: &str,
        emitter: JobEmitter,
    ) -> Result<Option<String>, CoreError> {
        let Some(job_id) = self.repo.reset_job_item_for_retry(item_id)? else {
            return Ok(None);
        };
        if let Ok(mut paused) = self.paused_jobs.lock() {
            paused.remove(&job_id);
        }
        self.enqueue_or_start(job_id.clone(), emitter);
        Ok(Some(job_id))
    }

    /// Re-export all outputs for a job from stored SQLite segments (zero re-transcription!).
    pub fn reexport_job(
        &self,
        job_id: &str,
        formats: Vec<JobOutputFormat>,
        combine_mode: CombineMode,
        output_dir_override: Option<&str>,
    ) -> Result<Vec<String>, CoreError> {
        let mut job = self
            .repo
            .get_batch_job(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("job {job_id}")))?;
        job.settings.formats = formats;
        job.settings.combine_mode = combine_mode;
        if let Some(dir) = output_dir_override
            && !dir.trim().is_empty()
        {
            job.settings.output_dir = dir.to_string();
        }

        let output_dir = PathBuf::from(&job.settings.output_dir);
        std::fs::create_dir_all(&output_dir)?;

        let mut all_written = Vec::new();
        for item in &mut job.items {
            if item.status != JobItemStatus::Done {
                continue;
            }
            let segs = self.repo.get_job_segments(&item.id)?;
            if segs.is_empty() {
                continue;
            }
            let files = write_item_outputs(&output_dir, &job.settings, item, &segs)?;
            item.output_files = files.clone();
            self.repo.update_job_item(item)?;
            all_written.extend(files);
        }

        let merged = write_job_merged_and_manifest(&self.repo, &job, &output_dir)?;
        self.repo.update_batch_job_status(
            &job.id,
            job.status,
            job.elapsed_ms,
            Some(&merged),
            job.error_message.as_deref(),
        )?;
        Ok(merged)
    }

    fn enqueue_or_start(self: &Arc<Self>, job_id: String, emitter: JobEmitter) {
        let should_start = {
            let mut active = self.active_job_id.lock().unwrap_or_else(|e| e.into_inner());
            if active.is_none() {
                *active = Some(job_id.clone());
                true
            } else {
                if active.as_deref() != Some(job_id.as_str()) {
                    let mut q = self.pending_queue.lock().unwrap_or_else(|e| e.into_inner());
                    if !q.contains(&job_id) {
                        q.push_back(job_id.clone());
                    }
                }
                false
            }
        };

        if should_start {
            let mgr = Arc::clone(self);
            tokio::spawn(async move {
                mgr.run_loop(job_id, emitter).await;
            });
        }
    }

    async fn run_loop(self: Arc<Self>, initial_job_id: String, emitter: JobEmitter) {
        let mut next_id = Some(initial_job_id);
        while let Some(job_id) = next_id {
            let token = CancellationToken::new();
            if let Ok(mut tokens) = self.cancel_tokens.lock() {
                tokens.insert(job_id.clone(), token.clone());
            }

            let res = self.execute_job(&job_id, token, Arc::clone(&emitter)).await;
            if let Ok(mut tokens) = self.cancel_tokens.lock() {
                tokens.remove(&job_id);
            }
            if let Err(err) = res {
                tracing::error!(job_id, error = %err, "batch job exited with error");
                if let Ok(Some(j)) = self.repo.get_batch_job(&job_id) {
                    let _ = self.repo.update_batch_job_status(
                        &job_id,
                        JobStatus::Failed,
                        j.elapsed_ms,
                        None,
                        Some(&err.to_string()),
                    );
                }
            }

            next_id = {
                let mut q = self.pending_queue.lock().unwrap_or_else(|e| e.into_inner());
                let popped = q.pop_front();
                let mut active = self.active_job_id.lock().unwrap_or_else(|e| e.into_inner());
                *active = popped.clone();
                popped
            };
        }
    }

    async fn execute_job(
        &self,
        job_id: &str,
        cancel: CancellationToken,
        emitter: JobEmitter,
    ) -> Result<(), CoreError> {
        let mut job = self
            .repo
            .get_batch_job(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("job {job_id}")))?;

        let started = Instant::now();
        let base_elapsed = job.elapsed_ms;
        let output_dir = PathBuf::from(&job.settings.output_dir);
        std::fs::create_dir_all(&output_dir)?;

        let existing_manifest = read_manifest(&output_dir);
        let done_in_manifest: HashSet<String> = existing_manifest
            .map(|m| {
                m.items
                    .into_iter()
                    .filter(|i| i.status == "done")
                    .map(|i| i.file_path.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();

        let ai_cfg = load_ai_settings(&self.repo);
        let custom_base_url = if ai_cfg.custom_base_url_approved {
            ai_cfg.custom_openai_base_url.clone()
        } else {
            None
        };

        self.repo.update_batch_job_status(
            job_id,
            JobStatus::Running,
            base_elapsed,
            None,
            None,
        )?;
        job.status = JobStatus::Running;

        // Moving average of real-time factor (processing_ms / video_ms) for ETA.
        let mut rtf_samples: Vec<f64> = Vec::new();
        let mut seen_files: HashSet<String> = HashSet::new();
        let items_snapshot = job.items.clone();

        for mut item in items_snapshot {
            if cancel.is_cancelled() {
                let is_paused = self
                    .paused_jobs
                    .lock()
                    .map(|g| g.contains(job_id))
                    .unwrap_or(false);
                let terminal = if is_paused {
                    JobStatus::Paused
                } else {
                    JobStatus::Cancelled
                };
                self.repo.update_batch_job_status(
                    job_id,
                    terminal,
                    base_elapsed + started.elapsed().as_millis() as u64,
                    None,
                    None,
                )?;
                self.emit_snapshot(job_id, Some(item.id.clone()), Some(item), base_elapsed + started.elapsed().as_millis() as u64, None, false, None, &emitter);
                return Ok(());
            }

            if item.status == JobItemStatus::Done && !job.settings.force_reprocess {
                continue;
            }
            if job.settings.retry_failed_only && item.status != JobItemStatus::Failed && item.status != JobItemStatus::Queued {
                continue;
            }

            // Duplicate check inside same job.
            let canon_key = item.file_path.to_ascii_lowercase();
            if !seen_files.insert(canon_key.clone()) {
                mark_skipped(&self.repo, &mut item, SkipReason::Duplicate, "Duplicate file in queue");
                self.emit_snapshot(job_id, Some(item.id.clone()), Some(item), base_elapsed + started.elapsed().as_millis() as u64, None, false, None, &emitter);
                continue;
            }

            // Manifest skip check (unless force_reprocess).
            if job.settings.skip_already_done
                && !job.settings.force_reprocess
                && done_in_manifest.contains(&canon_key)
                && item.status == JobItemStatus::Queued
            {
                mark_skipped(&self.repo, &mut item, SkipReason::AlreadyDone, "Already exported in output folder");
                self.emit_snapshot(job_id, Some(item.id.clone()), Some(item), base_elapsed + started.elapsed().as_millis() as u64, None, false, None, &emitter);
                continue;
            }

            let item_started = Instant::now();
            let temp_wav = self
                .paths
                .temp_dir
                .join(format!("job_{}_{}.wav", job_id, item.id));
            self.protect_temp(&temp_wav);

            let item_res = self
                .process_single_item(
                    job_id,
                    &job.settings,
                    custom_base_url.as_deref(),
                    &output_dir,
                    &temp_wav,
                    &mut item,
                    cancel.clone(),
                    base_elapsed + started.elapsed().as_millis() as u64,
                    &emitter,
                )
                .await;

            self.unprotect_temp(&temp_wav);
            let _ = std::fs::remove_file(&temp_wav);

            match item_res {
                Ok(()) => {
                    if item.duration_ms > 0 && item.status == JobItemStatus::Done {
                        let proc_ms = item_started.elapsed().as_millis() as f64;
                        let rtf = (proc_ms / item.duration_ms as f64).clamp(0.01, 20.0);
                        rtf_samples.push(rtf);
                    }
                    let eta = compute_job_eta(&self.repo, job_id, &rtf_samples);
                    self.emit_snapshot(job_id, Some(item.id.clone()), Some(item), base_elapsed + started.elapsed().as_millis() as u64, eta, false, None, &emitter);
                }
                Err(CoreError::Cancelled) => {
                    let is_paused = self
                        .paused_jobs
                        .lock()
                        .map(|g| g.contains(job_id))
                        .unwrap_or(false);
                    item.status = if is_paused {
                        JobItemStatus::Paused
                    } else {
                        JobItemStatus::Cancelled
                    };
                    item.stage = if is_paused {
                        JobItemStage::Paused
                    } else {
                        JobItemStage::Cancelled
                    };
                    item.stage_label = if is_paused {
                        "Paused".to_string()
                    } else {
                        "Cancelled".to_string()
                    };
                    let _ = self.repo.update_job_item(&item);
                    let terminal = if is_paused {
                        JobStatus::Paused
                    } else {
                        JobStatus::Cancelled
                    };
                    self.repo.update_batch_job_status(
                        job_id,
                        terminal,
                        base_elapsed + started.elapsed().as_millis() as u64,
                        None,
                        None,
                    )?;
                    self.emit_snapshot(job_id, Some(item.id.clone()), Some(item), base_elapsed + started.elapsed().as_millis() as u64, None, false, None, &emitter);
                    return Ok(());
                }
                Err(CoreError::NoAudioStream) => {
                    mark_skipped(&self.repo, &mut item, SkipReason::NoAudioStream, "No audio stream");
                    self.emit_snapshot(job_id, Some(item.id.clone()), Some(item), base_elapsed + started.elapsed().as_millis() as u64, None, false, None, &emitter);
                }
                Err(err) => {
                    let msg = crate::ai::redact_secrets(&err.to_string());
                    item.status = JobItemStatus::Failed;
                    item.stage = JobItemStage::Failed;
                    item.stage_label = "Failed".to_string();
                    item.error_message = Some(msg);
                    item.retryable = true;
                    let _ = self.repo.update_job_item(&item);
                    self.emit_snapshot(job_id, Some(item.id.clone()), Some(item), base_elapsed + started.elapsed().as_millis() as u64, None, false, None, &emitter);
                }
            }
        }

        // Write merged master files and `.ssx-manifest.json`.
        let final_elapsed = base_elapsed + started.elapsed().as_millis() as u64;
        let fresh_job = self
            .repo
            .get_batch_job(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("job {job_id}")))?;
        let merged = write_job_merged_and_manifest(&self.repo, &fresh_job, &output_dir)?;

        let summary = format!(
            "Finished: {} done · {} skipped · {} failed",
            fresh_job.done_count, fresh_job.skipped_count, fresh_job.failed_count
        );
        self.repo.update_batch_job_status(
            job_id,
            JobStatus::Completed,
            final_elapsed,
            Some(&merged),
            None,
        )?;
        self.emit_snapshot(job_id, None, None, final_elapsed, Some(0), true, Some(summary), &emitter);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn process_single_item(
        &self,
        job_id: &str,
        settings: &JobSettings,
        custom_base_url: Option<&str>,
        output_dir: &Path,
        temp_wav: &Path,
        item: &mut JobItem,
        cancel: CancellationToken,
        job_elapsed_ms: u64,
        emitter: &JobEmitter,
    ) -> Result<(), CoreError> {
        let video_path = PathBuf::from(&item.file_path);

        // Stage 1: Probe (2%)
        item.status = JobItemStatus::Running;
        item.stage = JobItemStage::Probing;
        item.stage_label = "Probing video".to_string();
        item.progress_pct = 2;
        item.error_message = None;
        item.skip_reason = None;
        self.repo.update_job_item(item)?;
        self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

        let meta = probe_video(&self.sidecars.ffprobe, &video_path).await?;
        item.duration_ms = meta.duration_ms;

        if meta.duration_ms > 0 && meta.duration_ms < 600 {
            mark_skipped(&self.repo, item, SkipReason::TooShort, "Clip shorter than 0.6s");
            return Ok(());
        }

        let audio_codec = probe_audio_codec(&self.sidecars.ffprobe, &video_path).await?;
        if audio_codec.is_none() {
            return Err(CoreError::NoAudioStream);
        }

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        // Stage 2: Extract Audio (2% -> 10%)
        item.stage = JobItemStage::ExtractingAudio;
        item.stage_label = if settings.music_filter {
            "Extracting & filtering audio".to_string()
        } else {
            "Extracting audio".to_string()
        };
        item.progress_pct = 5;
        self.repo.update_job_item(item)?;
        self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

        let skip_ms = i64::from(settings.skip_first_sec) * 1000;
        let trim_start_ms = match item.trim_start_ms {
            Some(s) => Some(s.max(0)),
            None if skip_ms > 0 => Some(skip_ms),
            None => None,
        };
        let extract_opts = AudioExtractOptions {
            music_cleanup_filter: settings.music_filter,
            trim_start_ms,
            trim_end_ms: item.trim_end_ms,
        };
        extract_audio_wav_16k_opts(&self.sidecars.ffmpeg, &video_path, temp_wav, &extract_opts)
            .await?;

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        // Stage 3: VAD (10% -> 15%)
        item.stage = JobItemStage::DetectingSpeech;
        item.stage_label = "Finding speech".to_string();
        item.progress_pct = 11;
        self.repo.update_job_item(item)?;
        self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

        let pcm = Arc::new(
            tokio::task::spawn_blocking({
                let wp = temp_wav.to_path_buf();
                move || read_wav_pcm16_mono_f32(&wp)
            })
            .await
            .map_err(|e| CoreError::Process(e.to_string()))??,
        );

        let vad_cfg = VadConfig {
            sensitivity: settings.vad_sensitivity,
            ..Default::default()
        };
        let regions = detect_speech_regions(&pcm, vad_cfg);
        if regions.is_empty() {
            mark_skipped(&self.repo, item, SkipReason::NoSpeech, "No speech detected (music/silence only)");
            return Ok(());
        }
        item.speech_ms = total_speech_ms(&regions);
        let time_offset_ms = trim_start_ms.unwrap_or(0);

        // Stage 4 & 5: Language detection + ASR (15% -> 75%)
        let (segments, detected_lang, confidence, model_used, word_count) = match settings.asr_provider.as_str() {
            "groq" | "openai" => {
                item.stage = JobItemStage::Transcribing;
                item.stage_label = format!("Transcribing via {}...", settings.asr_provider);
                item.progress_pct = 35;
                self.repo.update_job_item(item)?;
                self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

                let wav_bytes = tokio::fs::read(temp_wav).await?;
                let lang_hint = if settings.source_language == "auto" {
                    None
                } else {
                    Some(settings.source_language.as_str())
                };
                let (segs, lang) = transcribe_cloud_whisper(
                    &settings.asr_provider,
                    &settings.asr_model,
                    &wav_bytes,
                    lang_hint,
                    time_offset_ms,
                )
                .await?;
                let wc: usize = segs.iter().map(|s| s.text.split_whitespace().count()).sum();
                (segs, lang, 0.95f32, format!("{}:{}", settings.asr_provider, settings.asr_model), wc)
            }
            "gemini" => {
                item.stage = JobItemStage::Transcribing;
                item.stage_label = "Transcribing via Gemini audio...".to_string();
                item.progress_pct = 35;
                self.repo.update_job_item(item)?;
                self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

                let wav_bytes = tokio::fs::read(temp_wav).await?;
                let hint = if settings.source_language == "auto" {
                    settings.expected_language.as_str()
                } else {
                    settings.source_language.as_str()
                };
                let (segs, lang) = transcribe_gemini_audio(
                    &settings.asr_model,
                    &wav_bytes,
                    hint,
                    time_offset_ms,
                )
                .await?;
                let wc: usize = segs.iter().map(|s| s.text.split_whitespace().count()).sum();
                (segs, lang, 0.95f32, format!("gemini:{}", settings.asr_model), wc)
            }
            _ => {
                // Local Whisper via shared GPU scheduler.
                let (model_path, model_id) =
                    resolve_model_strict(&self.paths.models_dir, &settings.asr_model)?;

                let waiting_repo = Arc::clone(&self.repo);
                let mut waiting_item = item.clone();
                let waiting_job_id = job_id.to_string();
                let waiting_emitter = Arc::clone(emitter);
                let _permit = self
                    .scheduler
                    .acquire(format!("Batch: {}", item.filename), move |holder| {
                        waiting_item.stage = JobItemStage::WaitingForGpu;
                        waiting_item.stage_label = format!("Waiting for GPU ({holder})");
                        let _ = waiting_repo.update_job_item(&waiting_item);
                        waiting_emitter(JobUpdateEvent {
                            job_id: waiting_job_id.clone(),
                            status: JobStatus::Running,
                            done_count: 0,
                            skipped_count: 0,
                            failed_count: 0,
                            total_items: 0,
                            overall_pct: waiting_item.progress_pct,
                            elapsed_ms: job_elapsed_ms,
                            eta_ms: None,
                            active_item_id: Some(waiting_item.id.clone()),
                            item: Some(waiting_item.clone()),
                            merged_outputs: Vec::new(),
                            finished: false,
                            summary_message: None,
                        });
                    })
                    .await;

                if cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }

                // Multi-window language voting when source language is auto.
                let (detected_lang, conf) = if settings.source_language == "auto" {
                    item.stage = JobItemStage::DetectingLanguage;
                    item.stage_label = "Detecting language".to_string();
                    item.progress_pct = 15;
                    self.repo.update_job_item(item)?;
                    self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

                    let windows = pick_language_sample_windows(&regions, pcm.len());
                    let expected = settings.expected_language.clone();
                    tokio::task::spawn_blocking({
                        let w = Arc::clone(&self.whisper);
                        let mp = model_path.clone();
                        let p = Arc::clone(&pcm);
                        move || w.detect_language_voted(&mp, &p, &windows, &expected)
                    })
                    .await
                    .map_err(|e| CoreError::Process(e.to_string()))??
                } else {
                    (settings.source_language.clone(), 1.0)
                };

                item.detected_language = Some(detected_lang.clone());
                item.lang_confidence = Some(conf);
                item.model_used = Some(model_id.clone());
                item.stage = JobItemStage::Transcribing;
                item.stage_label = "Transcribing 0%".to_string();
                item.progress_pct = 18;
                self.repo.update_job_item(item)?;
                self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

                // IMPORTANT: Always transcribe in source language; translation runs as a separate text step!
                // Exception: only use Whisper built-in translate when user chose local_translit + large-v3 + English track.
                let lang_mode = if detected_lang == "en" {
                    "en-same".to_string()
                } else if settings.text_provider == "local_translit"
                    && settings.asr_model == "large-v3"
                    && settings.output_tracks.iter().any(|t| matches!(t, OutputTrack::EnSimple | OutputTrack::EnFaithful))
                    && !settings.output_tracks.contains(&OutputTrack::Original)
                {
                    "en".to_string()
                } else {
                    detected_lang.clone()
                };

                let opts = TranscriptionOptions {
                    language_mode: Some(lang_mode),
                    fast_mode: matches!(settings.preset, crate::jobs::types::ProcessingPreset::Fast),
                    time_offset_ms,
                    ..Default::default()
                };

                let cb_item_base = item.clone();
                let cb_job_id = job_id.to_string();
                let cb_emitter = Arc::clone(emitter);
                let last_emit_pct = Arc::new(Mutex::new(0u8));
                let chunks = plan_transcription_chunks(&pcm, &regions);

                let trans = tokio::task::spawn_blocking({
                    let w = Arc::clone(&self.whisper);
                    let mp = model_path.clone();
                    let p = Arc::clone(&pcm);
                    let cancel_cb = cancel.clone();
                    move || {
                        w.transcribe_chunked(&mp, &p, &chunks, &opts, cancel_cb, move |seg_pct, _| {
                            let should_emit = last_emit_pct
                                .lock()
                                .map(|mut prev| {
                                    if seg_pct >= *prev + 3 || seg_pct == 99 {
                                        *prev = seg_pct;
                                        true
                                    } else {
                                        false
                                    }
                                })
                                .unwrap_or(false);
                            if should_emit {
                                let mut snapshot = cb_item_base.clone();
                                snapshot.stage = JobItemStage::Transcribing;
                                snapshot.stage_label = format!("Transcribing {seg_pct}%");
                                snapshot.progress_pct = 18 + ((u16::from(seg_pct) * 57) / 100) as u8;
                                cb_emitter(JobUpdateEvent {
                                    job_id: cb_job_id.clone(),
                                    status: JobStatus::Running,
                                    done_count: 0,
                                    skipped_count: 0,
                                    failed_count: 0,
                                    total_items: 0,
                                    overall_pct: snapshot.progress_pct,
                                    elapsed_ms: job_elapsed_ms,
                                    eta_ms: None,
                                    active_item_id: Some(snapshot.id.clone()),
                                    item: Some(snapshot),
                                    merged_outputs: Vec::new(),
                                    finished: false,
                                    summary_message: None,
                                });
                            }
                        })
                    }
                })
                .await
                .map_err(|e| CoreError::Process(e.to_string()))??;

                (
                    trans.segments,
                    detected_lang,
                    conf,
                    trans.model_used,
                    trans.words.len(),
                )
            }
        };

        if segments.is_empty() {
            mark_skipped(&self.repo, item, SkipReason::NoSpeech, "No speech segments after filtering");
            return Ok(());
        }

        item.detected_language = Some(detected_lang.clone());
        item.lang_confidence = Some(confidence);
        item.model_used = Some(model_used);
        item.word_count = word_count;

        // Deterministic, sentence-aware segmentation.
        let seg_cues = segment_transcript(&segments, settings.segmenter);
        let orig_texts: Vec<String> = seg_cues.iter().map(|c| c.text.clone()).collect();
        let is_already_english = detected_lang.starts_with("en");

        let mut en_texts: Option<Vec<String>> = if is_already_english {
            Some(orig_texts.clone())
        } else {
            None
        };
        let mut en_faithful_texts: Option<Vec<String>> = if is_already_english {
            Some(orig_texts.clone())
        } else {
            None
        };
        let mut hinglish_texts: Option<Vec<String>> = None;
        let mut tr_used = String::new();

        // Stage 6: Separate Text Translation / Transliteration step (75% -> 95%)
        let need_en = !is_already_english && settings.output_tracks.contains(&OutputTrack::EnSimple);
        let need_en_faithful =
            !is_already_english && settings.output_tracks.contains(&OutputTrack::EnFaithful);
        let need_hinglish = settings.output_tracks.contains(&OutputTrack::Hinglish);

        let total_tasks = usize::from(need_en) + usize::from(need_en_faithful) + usize::from(need_hinglish);
        let mut task_idx = 0usize;

        for (enabled, task) in [
            (need_en, TextTask::EnSimple),
            (need_en_faithful, TextTask::EnFaithful),
            (need_hinglish, TextTask::HinglishRoman),
        ] {
            if !enabled {
                continue;
            }
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            task_idx += 1;
            item.stage = JobItemStage::Translating;
            item.stage_label = format!("Translating ({task_idx}/{total_tasks})");
            item.progress_pct = 75 + ((task_idx as u8 - 1) * 18) / (total_tasks.max(1) as u8);
            self.repo.update_job_item(item)?;
            self.emit_snapshot(job_id, Some(item.id.clone()), Some(item.clone()), job_elapsed_ms, None, false, None, emitter);

            let tr_opts = TranslateBatchOptions {
                provider: settings.text_provider.clone(),
                model: settings.text_model.clone(),
                fallback_provider: settings.fallback_text_provider.clone(),
                fallback_model: settings.fallback_text_model.clone(),
                custom_base_url: custom_base_url.map(ToOwned::to_owned),
                style: settings.translation_style,
                keep_english_words: settings.keep_english_words,
                glossary: settings.glossary.clone(),
                use_cache: settings.use_translation_cache,
                task,
                concurrency: settings.max_parallel_translations,
            };

            let cb_item_base = item.clone();
            let cb_job_id = job_id.to_string();
            let cb_emitter = Arc::clone(emitter);
            let (out, used) = translate_segments(&self.repo, &orig_texts, &tr_opts, move |done, total| {
                let mut snap = cb_item_base.clone();
                snap.stage = JobItemStage::Translating;
                snap.stage_label = format!("Translating {done}/{total}");
                cb_emitter(JobUpdateEvent {
                    job_id: cb_job_id.clone(),
                    status: JobStatus::Running,
                    done_count: 0,
                    skipped_count: 0,
                    failed_count: 0,
                    total_items: 0,
                    overall_pct: snap.progress_pct,
                    elapsed_ms: job_elapsed_ms,
                    eta_ms: None,
                    active_item_id: Some(snap.id.clone()),
                    item: Some(snap),
                    merged_outputs: Vec::new(),
                    finished: false,
                    summary_message: None,
                });
            })
            .await?;

            tr_used = used;
            match task {
                TextTask::EnSimple => en_texts = Some(out),
                TextTask::EnFaithful => en_faithful_texts = Some(out),
                TextTask::HinglishRoman => hinglish_texts = Some(out),
            }
        }

        if !tr_used.is_empty() {
            item.translate_provider_used = Some(tr_used);
        }

        // Persist segments for instant preview drawer & zero-cost re-export.
        let db_segments: Vec<JobSegment> = seg_cues
            .iter()
            .enumerate()
            .map(|(idx, c)| JobSegment {
                id: String::new(),
                job_item_id: item.id.clone(),
                seg_order: idx as i32,
                start_ms: c.start_ms,
                end_ms: c.end_ms,
                orig_text: c.text.clone(),
                en_text: en_texts.as_ref().and_then(|v| v.get(idx).cloned()),
                en_faithful_text: en_faithful_texts.as_ref().and_then(|v| v.get(idx).cloned()),
                hinglish_text: hinglish_texts.as_ref().and_then(|v| v.get(idx).cloned()),
                no_speech_prob: 0.0,
            })
            .collect();
        self.repo.replace_job_segments(&item.id, &db_segments)?;

        // Stage 7: Write outputs (95% -> 100%)
        item.stage = JobItemStage::Writing;
        item.stage_label = "Writing outputs".to_string();
        item.progress_pct = 96;
        self.repo.update_job_item(item)?;

        let written_files = write_item_outputs(output_dir, settings, item, &db_segments)?;
        item.cue_count = db_segments.len();
        item.output_files = written_files;
        item.status = JobItemStatus::Done;
        item.stage = JobItemStage::Done;
        item.stage_label = "Done".to_string();
        item.progress_pct = 100;
        self.repo.update_job_item(item)?;

        Ok(())
    }

    fn protect_temp(&self, path: &Path) {
        if let Ok(mut guard) = self.protected_temp_paths.lock() {
            guard.insert(path.to_path_buf());
        }
    }

    fn unprotect_temp(&self, path: &Path) {
        if let Ok(mut guard) = self.protected_temp_paths.lock() {
            guard.remove(path);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_snapshot(
        &self,
        job_id: &str,
        active_item_id: Option<String>,
        item: Option<JobItem>,
        elapsed_ms: u64,
        eta_ms: Option<u64>,
        finished: bool,
        summary_message: Option<String>,
        emitter: &JobEmitter,
    ) {
        if let Ok(Some(j)) = self.repo.get_batch_job(job_id) {
            emitter(JobUpdateEvent {
                job_id: j.id,
                status: j.status,
                done_count: j.done_count,
                skipped_count: j.skipped_count,
                failed_count: j.failed_count,
                total_items: j.total_items,
                overall_pct: j.overall_pct,
                elapsed_ms,
                eta_ms,
                active_item_id,
                item,
                merged_outputs: j.merged_outputs,
                finished,
                summary_message,
            });
        }
    }
}

fn mark_skipped(repo: &SqliteStudioRepository, item: &mut JobItem, reason: SkipReason, label: &str) {
    item.status = JobItemStatus::Skipped;
    item.stage = JobItemStage::Skipped;
    item.stage_label = format!("Skipped: {}", reason.label());
    item.skip_reason = Some(reason.as_str().to_string());
    item.error_message = Some(label.to_string());
    item.progress_pct = 100;
    item.retryable = false;
    let _ = repo.update_job_item(item);
}

fn compute_job_eta(repo: &SqliteStudioRepository, job_id: &str, rtf_samples: &[f64]) -> Option<u64> {
    if rtf_samples.is_empty() {
        return None;
    }
    let avg_rtf = rtf_samples.iter().sum::<f64>() / rtf_samples.len() as f64;
    let job = repo.get_batch_job(job_id).ok().flatten()?;
    let completed_durs: Vec<i64> = job
        .items
        .iter()
        .filter(|i| i.status == JobItemStatus::Done && i.duration_ms > 0)
        .map(|i| i.duration_ms)
        .collect();
    let avg_dur = if completed_durs.is_empty() {
        60_000.0
    } else {
        completed_durs.iter().sum::<i64>() as f64 / completed_durs.len() as f64
    };
    let remaining_count = job
        .items
        .iter()
        .filter(|i| matches!(i.status, JobItemStatus::Queued | JobItemStatus::Running))
        .count();
    Some((remaining_count as f64 * avg_dur * avg_rtf).round().max(0.0) as u64)
}

fn write_item_outputs(
    output_dir: &Path,
    settings: &JobSettings,
    item: &JobItem,
    segments: &[JobSegment],
) -> Result<Vec<String>, CoreError> {
    if matches!(settings.combine_mode, CombineMode::Merged) {
        return Ok(Vec::new());
    }
    std::fs::create_dir_all(output_dir)?;
    let mut written = Vec::new();
    for track in &settings.output_tracks {
        let writable = build_writable_item(item, segments, track, settings);
        if writable.cues.is_empty() {
            continue;
        }
        for &fmt in &settings.formats {
            let fname = format_output_filename(
                &settings.naming_template,
                &item.safe_stem,
                track.code(),
                fmt,
            );
            let path = output_dir.join(fname);
            let body = render_single(&writable, fmt, settings.timestamp_style);
            std::fs::write(&path, body)?;
            written.push(path.to_string_lossy().into_owned());
        }
    }
    Ok(written)
}

fn write_job_merged_and_manifest(
    repo: &SqliteStudioRepository,
    job: &Job,
    output_dir: &Path,
) -> Result<Vec<String>, CoreError> {
    std::fs::create_dir_all(output_dir)?;
    let mut merged_paths = Vec::new();

    if matches!(job.settings.combine_mode, CombineMode::Merged | CombineMode::Both) {
        for track in &job.settings.output_tracks {
            let mut items_for_track = Vec::new();
            for item in &job.items {
                if item.status != JobItemStatus::Done {
                    continue;
                }
                let segs = repo.get_job_segments(&item.id)?;
                let w = build_writable_item(item, &segs, track, &job.settings);
                if !w.cues.is_empty() {
                    items_for_track.push(w);
                }
            }
            if items_for_track.is_empty() {
                continue;
            }
            for &fmt in &job.settings.formats {
                let fname = format!("merged.{}.{}", track.code(), fmt.file_suffix());
                let path = output_dir.join(fname);
                let body = render_merged(&items_for_track, fmt, job.settings.timestamp_style, track.code());
                std::fs::write(&path, body)?;
                merged_paths.push(path.to_string_lossy().into_owned());
            }
        }
    }

    let manifest = OutputManifest {
        version: 2,
        job_id: job.id.clone(),
        source_root: job.settings.source_root.clone(),
        updated_at: Utc::now().to_rfc3339(),
        items: job
            .items
            .iter()
            .map(|i| ManifestEntry {
                file_path: i.file_path.clone(),
                filename: i.filename.clone(),
                safe_stem: i.safe_stem.clone(),
                size_bytes: i.size_bytes,
                status: i.status.as_str().to_string(),
                detected_language: i.detected_language.clone(),
                confidence: i.lang_confidence,
                model_used: i.model_used.clone(),
                skip_reason: i.skip_reason.clone(),
                error: i.error_message.clone(),
                output_files: i.output_files.clone(),
                processed_at: i.updated_at.clone(),
            })
            .collect(),
    };
    let manifest_path = write_manifest(output_dir, &manifest)?;
    merged_paths.push(manifest_path.to_string_lossy().into_owned());

    Ok(merged_paths)
}

fn build_writable_item(
    item: &JobItem,
    segments: &[JobSegment],
    track: &OutputTrack,
    settings: &JobSettings,
) -> WritableItem {
    let cues: Vec<WritableCue> = segments
        .iter()
        .enumerate()
        .filter_map(|(idx, s)| {
            let text = match track {
                OutputTrack::Original => s.orig_text.clone(),
                OutputTrack::EnSimple => s.en_text.clone().unwrap_or_else(|| s.orig_text.clone()),
                OutputTrack::EnFaithful => s
                    .en_faithful_text
                    .clone()
                    .or_else(|| s.en_text.clone())
                    .unwrap_or_else(|| s.orig_text.clone()),
                OutputTrack::Hinglish => s
                    .hinglish_text
                    .clone()
                    .unwrap_or_else(|| crate::text::devanagari_to_roman(&s.orig_text)),
            };
            if text.trim().is_empty() {
                return None;
            }
            let lines = wrap_lines(
                &text,
                settings.segmenter.max_chars_per_line,
                settings.segmenter.max_lines,
            );
            Some(WritableCue {
                idx,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                text,
                lines,
            })
        })
        .collect();

    WritableItem {
        filename: item.filename.clone(),
        safe_stem: item.safe_stem.clone(),
        duration_ms: item.duration_ms,
        detected_language: item
            .detected_language
            .clone()
            .unwrap_or_else(|| "unknown".to_string()),
        confidence: item.lang_confidence.unwrap_or(0.0),
        model_used: item
            .model_used
            .clone()
            .unwrap_or_else(|| settings.asr_model.clone()),
        track_code: track.code().to_string(),
        cues,
    }
}

fn is_supported_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| VIDEO_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn collect_videos_in_dir(dir: &Path, recursive: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && is_supported_video(&p) {
            out.push(p);
        } else if recursive && p.is_dir() {
            // Skip our own output folder when scanning recursively!
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if name != "subtitlestudio output" && name != "transcript" {
                collect_videos_in_dir(&p, true, out);
            }
        }
    }
}

/// Also re-export `TranscribedSegment` so downstream callers can construct test fixtures cleanly.
pub type _ReexportSeg = TranscribedSegment;

