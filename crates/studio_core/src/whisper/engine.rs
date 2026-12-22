//! `whisper-rs` inference engine with Vulkan GPU + automatic CPU fallback,
//! decoding hallucination guards, audio pre-filtering, multi-window language
//! voting, and cancellation.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::error::CoreError;
use crate::whisper::filters::{
    collapse_ngram_repetitions, is_hallucination_text, is_repeated_segment,
};

/// Word-level transcription result in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscribedWord {
    pub word: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// Segment-level transcription result preserving sentence boundaries and timing.
#[derive(Debug, Clone)]
pub struct TranscribedSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub no_speech_prob: f32,
    pub words: Vec<TranscribedWord>,
}

/// Complete transcription output.
#[derive(Debug, Clone)]
pub struct TranscriptionResult {
    pub words: Vec<TranscribedWord>,
    pub segments: Vec<TranscribedSegment>,
    pub text: String,
    pub detected_language: String,
    pub is_hindi: bool,
    pub task: String,
    pub device_label: String,
    pub model_used: String,
}

/// Fine-grained Whisper decoding and post-filter options.
#[derive(Debug, Clone)]
pub struct TranscriptionOptions {
    pub language_mode: Option<String>,
    pub fast_mode: bool,
    pub beam_size: i32,
    pub suppress_nst: bool,
    pub no_speech_thold: f32,
    pub entropy_thold: f32,
    pub logprob_thold: f32,
    pub temperature: f32,
    pub temperature_inc: f32,
    pub filter_hallucinations: bool,
    pub collapse_repetitions: bool,
    pub time_offset_ms: i64,
}

impl Default for TranscriptionOptions {
    fn default() -> Self {
        Self {
            language_mode: None,
            fast_mode: false,
            beam_size: 5,
            suppress_nst: true,
            no_speech_thold: 0.6,
            entropy_thold: 2.4,
            logprob_thold: -1.0,
            temperature: 0.0,
            temperature_inc: 0.2,
            filter_hallucinations: true,
            collapse_repetitions: true,
            time_offset_ms: 0,
        }
    }
}

/// Audio extraction options (pre-filter & optional trim).
#[derive(Debug, Clone, Default)]
pub struct AudioExtractOptions {
    pub music_cleanup_filter: bool,
    pub trim_start_ms: Option<i64>,
    pub trim_end_ms: Option<i64>,
}

/// Resolved Whisper parameters matching `transcription-service/main.py::resolve_target_and_kwargs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhisperTaskConfig {
    pub language: Option<String>,
    pub initial_prompt: Option<String>,
    pub translate: bool,
}

/// Map UI language option (`en`, `hi-strict`, `hi`, `hi-roman`, `auto`, `ur`, `es`, `fr`) to Whisper params.
#[must_use]
pub fn resolve_language_target(language: Option<&str>) -> WhisperTaskConfig {
    let mut target_language: Option<String> = None;
    let mut target_prompt: Option<String> = None;
    let mut translate = false;

    if let Some(raw) = language {
        let clean = raw.trim().to_ascii_lowercase();
        if !clean.is_empty() && clean != "auto" {
            if matches!(
                clean.as_str(),
                "en" | "en-translate" | "translate-en" | "translate"
            ) {
                translate = true;
            } else if clean.contains("hi-roman") || clean.contains("hinglish") {
                target_language = Some("hi".to_string());
                target_prompt = Some(
                    "Namaste dosto, yeh audio Hinglish mein hai aur Roman script mein likha gaya hai."
                        .to_string(),
                );
            } else if clean.contains("hi-strict")
                || clean.contains("hi-devanagari")
                || clean == "hi"
            {
                target_language = Some("hi".to_string());
                target_prompt = Some("यह हिंदी भाषा में एक बातचीत है।".to_string());
            } else if clean == "en-same" || clean == "en-source" {
                target_language = Some("en".to_string());
            } else if let Some((prefix, _)) = clean.split_once('-') {
                target_language = Some(prefix.to_string());
            } else {
                target_language = Some(clean);
            }
        }
    }

    if translate {
        target_prompt = None;
    }

    WhisperTaskConfig {
        language: target_language,
        initial_prompt: target_prompt,
        translate,
    }
}

/// Extract 16 kHz mono 16-bit PCM WAV using FFmpeg sidecar (legacy unfiltered helper).
pub async fn extract_audio_wav_16k(
    ffmpeg_path: &Path,
    video_path: &Path,
    out_wav_path: &Path,
) -> Result<(), CoreError> {
    extract_audio_wav_16k_opts(
        ffmpeg_path,
        video_path,
        out_wav_path,
        &AudioExtractOptions::default(),
    )
    .await
}

/// Extract 16 kHz mono 16-bit PCM WAV with optional music-reduction pre-filter and trim range.
pub async fn extract_audio_wav_16k_opts(
    ffmpeg_path: &Path,
    video_path: &Path,
    out_wav_path: &Path,
    opts: &AudioExtractOptions,
) -> Result<(), CoreError> {
    if let Some(parent) = out_wav_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut cmd = Command::new(ffmpeg_path);
    cmd.arg("-y");

    if let Some(start_ms) = opts.trim_start_ms
        && start_ms > 0
    {
        cmd.args(["-ss", &format!("{:.3}", start_ms as f64 / 1000.0)]);
    }

    cmd.arg("-i").arg(video_path);

    if let Some(end_ms) = opts.trim_end_ms {
        let start = opts.trim_start_ms.unwrap_or(0).max(0);
        if end_ms > start {
            cmd.args(["-t", &format!("{:.3}", (end_ms - start) as f64 / 1000.0)]);
        }
    }

    cmd.arg("-vn");
    if opts.music_cleanup_filter {
        cmd.args([
            "-af",
            "highpass=f=100,lowpass=f=7500,afftdn=nf=-25,dynaudnorm",
        ]);
    }

    cmd.args(["-acodec", "pcm_s16le", "-ar", "16000", "-ac", "1"])
        .arg(out_wav_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);

    let out = cmd.output().await?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let lower = stderr.to_ascii_lowercase();
        if lower.contains("does not contain any stream")
            || lower.contains("matches no streams")
            || lower.contains("output file is empty")
        {
            return Err(CoreError::NoAudioStream);
        }
        return Err(CoreError::Process(format!(
            "FFmpeg 16kHz audio extraction failed: {}",
            last_useful_line(&stderr)
        )));
    }
    Ok(())
}

fn last_useful_line(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("unknown FFmpeg error")
        .to_string()
}

/// Decode a 16-bit mono PCM WAV file into `f32` samples normalized to `[-1.0, 1.0]`.
pub fn read_wav_pcm16_mono_f32(wav_path: &Path) -> Result<Vec<f32>, CoreError> {
    let bytes = std::fs::read(wav_path)?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(CoreError::InvalidInput(format!(
            "invalid WAV header in {}",
            wav_path.display()
        )));
    }

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;
        if chunk_id == b"data" {
            let end = pos.saturating_add(chunk_size).min(bytes.len());
            let data = &bytes[pos..end];
            let mut out = Vec::with_capacity(data.len() / 2);
            for &pair in data.as_chunks::<2>().0 {
                let sample = i16::from_le_bytes(pair);
                out.push(f32::from(sample) / 32768.0);
            }
            return Ok(out);
        }
        pos = pos.saturating_add(chunk_size);
        if chunk_size % 2 == 1 {
            pos = pos.saturating_add(1);
        }
    }

    Err(CoreError::InvalidInput(format!(
        "missing WAV data chunk in {}",
        wav_path.display()
    )))
}

/// Check whether a GPU compute backend (Vulkan on Windows/Linux, Metal on macOS) is usable.
///
/// On Windows, `/DELAYLOAD:vulkan-1.dll` in `src-tauri/build.rs` ensures GPU-less
/// machines fall back cleanly to CPU without startup loader errors.
#[must_use]
pub fn is_vulkan_runtime_available() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut core::ffi::c_void;
            fn FreeLibrary(h_lib_module: *mut core::ffi::c_void) -> i32;
        }
        let dll_wide: Vec<u16> = "vulkan-1.dll\0".encode_utf16().collect();
        // SAFETY: `dll_wide` is a valid null-terminated UTF-16 string; handle is immediately freed if non-null.
        let handle = unsafe { LoadLibraryW(dll_wide.as_ptr()) };
        if handle.is_null() {
            return false;
        }
        // SAFETY: `handle` was returned non-null by `LoadLibraryW`.
        unsafe {
            let _ = FreeLibrary(handle);
        }
        !whisper_rs::vulkan::list_devices().is_empty()
    }
    #[cfg(target_os = "linux")]
    {
        !whisper_rs::vulkan::list_devices().is_empty()
    }
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

struct LoadedModel {
    path: PathBuf,
    used_gpu: bool,
    device_label: String,
    ctx: Arc<WhisperContext>,
}

static WHISPER_GLOBAL_LOCK: Mutex<()> = Mutex::new(());

fn lock_global_whisper() -> std::sync::MutexGuard<'static, ()> {
    WHISPER_GLOBAL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Thread-safe lazy loader & cache for [`WhisperContext`].
///
/// Supports explicit `unload()` to reclaim 3 GB GPU VRAM prior to NVENC export.
#[derive(Default)]
pub struct WhisperEngine {
    loaded: Mutex<Option<LoadedModel>>,
}

impl WhisperEngine {
    /// Unload the currently cached Whisper model to free GPU VRAM / RAM.
    pub fn unload(&self) {
        let _ggml = lock_global_whisper();
        if let Ok(mut guard) = self.loaded.lock() {
            *guard = None;
        }
    }

    fn get_or_load(
        &self,
        model_path: &Path,
        prefer_gpu: bool,
    ) -> Result<(Arc<WhisperContext>, String), CoreError> {
        let mut guard = self
            .loaded
            .lock()
            .map_err(|e| CoreError::Process(format!("whisper lock poisoned: {e}")))?;

        if let Some(ref existing) = *guard
            && existing.path == model_path
            && (!prefer_gpu || existing.used_gpu || !is_vulkan_runtime_available())
        {
            return Ok((Arc::clone(&existing.ctx), existing.device_label.clone()));
        }

        // Drop previous model first so VRAM is freed before allocating a new one.
        *guard = None;

        let path_str = model_path.to_str().ok_or_else(|| {
            CoreError::InvalidInput(format!("non-UTF8 model path: {}", model_path.display()))
        })?;

        if prefer_gpu && is_vulkan_runtime_available() {
            let mut params = WhisperContextParameters::default();
            params.use_gpu(true);
            match WhisperContext::new_with_params(path_str, params) {
                Ok(ctx) => {
                    #[cfg(not(target_os = "macos"))]
                    let dev_name = whisper_rs::vulkan::list_devices()
                        .into_iter()
                        .next()
                        .map(|d| format!("Vulkan GPU ({})", d.name))
                        .unwrap_or_else(|| "Vulkan GPU".to_string());
                    #[cfg(target_os = "macos")]
                    let dev_name = "Apple Metal GPU".to_string();
                    let arc = Arc::new(ctx);
                    *guard = Some(LoadedModel {
                        path: model_path.to_path_buf(),
                        used_gpu: true,
                        device_label: dev_name.clone(),
                        ctx: Arc::clone(&arc),
                    });
                    return Ok((arc, dev_name));
                }
                Err(err) => {
                    tracing::warn!(error = %err, "Vulkan Whisper context failed, falling back to CPU");
                }
            }
        }

        let mut cpu_params = WhisperContextParameters::default();
        cpu_params.use_gpu(false);
        let ctx = WhisperContext::new_with_params(path_str, cpu_params)
            .map_err(|e| CoreError::Process(format!("failed to load Whisper model on CPU: {e}")))?;
        let label = "CPU (Fallback)".to_string();
        let arc = Arc::new(ctx);
        *guard = Some(LoadedModel {
            path: model_path.to_path_buf(),
            used_gpu: false,
            device_label: label.clone(),
            ctx: Arc::clone(&arc),
        });
        Ok((arc, label))
    }

    /// Detect the dominant spoken language in the first audio window.
    pub fn detect_language(
        &self,
        model_path: &Path,
        pcm_f32: &[f32],
    ) -> Result<(String, f32), CoreError> {
        let _ggml = lock_global_whisper();
        let (ctx, _) = self.get_or_load(model_path, true)?;
        let mut state = ctx
            .create_state()
            .map_err(|e| CoreError::Process(format!("whisper state init failed: {e}")))?;

        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 8))
            .unwrap_or(4);
        let slice_len = pcm_f32.len().min(16_000 * 30);
        state
            .pcm_to_mel(&pcm_f32[..slice_len], threads)
            .map_err(|e| CoreError::Process(format!("pcm_to_mel failed: {e}")))?;
        let (lang_id, probs) = state
            .lang_detect(0, threads)
            .map_err(|e| CoreError::Process(format!("lang_detect failed: {e}")))?;
        let lang = whisper_rs::get_lang_str(lang_id).unwrap_or("en").to_string();
        let prob = probs.get(lang_id as usize).copied().unwrap_or(0.0);
        Ok((lang, prob))
    }

    /// Multi-window majority-vote language detection across up to 3 speech windows.
    /// Falls back to `expected_lang` (e.g., `"hi"`) when average confidence is below 50%.
    pub fn detect_language_voted(
        &self,
        model_path: &Path,
        pcm_f32: &[f32],
        windows: &[(usize, usize)],
        expected_lang: &str,
    ) -> Result<(String, f32), CoreError> {
        if windows.is_empty() {
            return self.detect_language(model_path, pcm_f32);
        }

        let _ggml = lock_global_whisper();
        let (ctx, _) = self.get_or_load(model_path, true)?;
        let mut state = ctx
            .create_state()
            .map_err(|e| CoreError::Process(format!("whisper state init failed: {e}")))?;

        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 8))
            .unwrap_or(4);

        let mut scores: HashMap<String, (f32, usize)> = HashMap::new();
        for &(start, end) in windows.iter().take(3) {
            let safe_start = start.min(pcm_f32.len());
            let safe_end = end.min(pcm_f32.len());
            if safe_end <= safe_start + 1_600 {
                continue;
            }
            let slice = &pcm_f32[safe_start..safe_end.min(safe_start + 16_000 * 30)];
            if state.pcm_to_mel(slice, threads).is_err() {
                continue;
            }
            if let Ok((lang_id, probs)) = state.lang_detect(0, threads) {
                let lang = whisper_rs::get_lang_str(lang_id).unwrap_or("en").to_string();
                let prob = probs.get(lang_id as usize).copied().unwrap_or(0.0);
                let entry = scores.entry(lang).or_insert((0.0, 0));
                entry.0 += prob;
                entry.1 += 1;
            }
        }

        if scores.is_empty() {
            return Ok((expected_lang.to_string(), 0.0));
        }

        let total_votes: usize = scores.values().map(|(_, c)| *c).sum();
        let (best_lang, (sum_prob, count)) = scores
            .into_iter()
            .max_by(|a, b| {
                a.1.0
                    .partial_cmp(&b.1.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or_else(|| (expected_lang.to_string(), (0.0, 1)));

        let avg_conf = sum_prob / count.max(1) as f32;
        if avg_conf < 0.50 && total_votes >= 1 {
            return Ok((expected_lang.to_string(), avg_conf));
        }
        Ok((best_lang, avg_conf))
    }

    /// Run full transcription/translation with default options (used by single-video editor pipeline).
    pub fn transcribe<F>(
        &self,
        model_path: &Path,
        pcm_f32: &[f32],
        language_mode: Option<&str>,
        cancel: CancellationToken,
        on_segment: F,
    ) -> Result<TranscriptionResult, CoreError>
    where
        F: Fn(u8, String) + Send + Sync + 'static,
    {
        let opts = TranscriptionOptions {
            language_mode: language_mode.map(ToOwned::to_owned),
            ..Default::default()
        };
        self.transcribe_with_options(model_path, pcm_f32, &opts, cancel, on_segment)
    }

    /// Run full transcription/translation with hallucination guards, segment output, and abort support.
    pub fn transcribe_with_options<F>(
        &self,
        model_path: &Path,
        pcm_f32: &[f32],
        opts: &TranscriptionOptions,
        cancel: CancellationToken,
        on_segment: F,
    ) -> Result<TranscriptionResult, CoreError>
    where
        F: Fn(u8, String) + Send + Sync + 'static,
    {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let _ggml = lock_global_whisper();
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let (ctx, device_label) = self.get_or_load(model_path, true)?;
        let mut state = ctx
            .create_state()
            .map_err(|e| CoreError::Process(format!("whisper state init failed: {e}")))?;

        let cfg = resolve_language_target(opts.language_mode.as_deref());
        let strategy = if opts.fast_mode {
            SamplingStrategy::Greedy { best_of: 1 }
        } else {
            SamplingStrategy::BeamSearch {
                beam_size: opts.beam_size.clamp(1, 8),
                patience: -1.0,
            }
        };
        let mut params = FullParams::new(strategy);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 8))
            .unwrap_or(4);
        params.set_n_threads(threads as i32);
        params.set_no_context(true);
        params.set_token_timestamps(true);
        params.set_translate(cfg.translate);
        params.set_language(cfg.language.as_deref());
        if let Some(ref prompt) = cfg.initial_prompt {
            params.set_initial_prompt(prompt);
        }

        // Decoding hallucination guards.
        params.set_suppress_nst(opts.suppress_nst);
        params.set_no_speech_thold(opts.no_speech_thold);
        params.set_entropy_thold(opts.entropy_thold);
        params.set_logprob_thold(opts.logprob_thold);
        params.set_temperature(opts.temperature);
        params.set_temperature_inc(opts.temperature_inc);

        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_print_special(false);

        let total_ms = ((pcm_f32.len() as f64 / 16_000.0) * 1000.0).max(1.0);
        let cb_arc = Arc::new(on_segment);
        let cb_clone = Arc::clone(&cb_arc);
        let offset_ms = opts.time_offset_ms;
        let seg_cb: Box<dyn FnMut(whisper_rs::SegmentCallbackData)> = Box::new(move |seg| {
            let end_ms = seg.end_timestamp * 10;
            let pct = ((end_ms as f64 / total_ms) * 100.0).clamp(1.0, 99.0) as u8;
            let start_s = (seg.start_timestamp * 10 + offset_ms) as f64 / 1000.0;
            let end_s = (end_ms + offset_ms) as f64 / 1000.0;
            let msg = format!("[{start_s:.1}s -> {end_s:.1}s]: \"{}\"", seg.text.trim());
            cb_clone(pct, msg);
        });
        params.set_segment_callback_safe::<_, Box<dyn FnMut(whisper_rs::SegmentCallbackData)>>(
            Some(seg_cb),
        );

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let flag_for_watcher = Arc::clone(&cancel_flag);
        let cancel_token_watcher = cancel.clone();
        let watcher_handle = std::thread::spawn(move || {
            while !flag_for_watcher.load(Ordering::Relaxed) {
                if cancel_token_watcher.is_cancelled() {
                    flag_for_watcher.store(true, Ordering::Relaxed);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });

        let abort_flag = Arc::clone(&cancel_flag);
        let abort_cb: Box<dyn FnMut() -> bool> =
            Box::new(move || abort_flag.load(Ordering::Relaxed));
        params.set_abort_callback_safe::<_, Box<dyn FnMut() -> bool>>(abort_cb);

        let run_res = state.full(params, pcm_f32);
        cancel_flag.store(true, Ordering::Relaxed);
        let _ = watcher_handle.join();

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        run_res.map_err(|e| CoreError::Process(format!("whisper transcription failed: {e}")))?;

        let detected_lang_id = state.full_lang_id_from_state();
        let detected_language = whisper_rs::get_lang_str(detected_lang_id)
            .unwrap_or("en")
            .to_string();
        let is_hindi = matches!(detected_language.as_str(), "hi" | "ur");

        let mut words = Vec::new();
        let mut segments = Vec::new();
        let mut text_parts: Vec<String> = Vec::new();

        for seg in state.as_iter() {
            let no_speech_prob = seg.no_speech_probability();
            let raw_text = seg
                .to_str_lossy()
                .map(|c| c.trim().to_string())
                .unwrap_or_default();

            if opts.filter_hallucinations {
                if no_speech_prob > opts.no_speech_thold.max(0.75) {
                    continue;
                }
                if is_hallucination_text(&raw_text) {
                    continue;
                }
            }

            let cleaned_text = if opts.collapse_repetitions {
                collapse_ngram_repetitions(&raw_text)
            } else {
                raw_text
            };

            if cleaned_text.is_empty() {
                continue;
            }
            if opts.filter_hallucinations && is_repeated_segment(&text_parts, &cleaned_text) {
                continue;
            }

            let seg_start_ms = (seg.start_timestamp() * 10 + offset_ms).max(0);
            let seg_end_ms = (seg.end_timestamp() * 10 + offset_ms).max(seg_start_ms + 50);

            let seg_words = extract_words_from_segment(&seg, offset_ms);
            words.extend(seg_words.clone());
            text_parts.push(cleaned_text.clone());
            segments.push(TranscribedSegment {
                start_ms: seg_start_ms,
                end_ms: seg_end_ms,
                text: cleaned_text,
                no_speech_prob,
                words: seg_words,
            });
        }

        let model_used = model_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();

        Ok(TranscriptionResult {
            words,
            segments,
            text: text_parts.join(" "),
            detected_language,
            is_hindi,
            task: if cfg.translate {
                "translate".to_string()
            } else {
                "transcribe".to_string()
            },
            device_label,
            model_used,
        })
    }

    /// Transcribe speech chunk by chunk (see `vad::plan_transcription_chunks`).
    ///
    /// Feeding a whole video to Whisper lets it emit a timestamp jump inside a
    /// 30 s window and silently drop the speech in between. Decoding each
    /// window-sized chunk separately, with its own time offset, prevents that.
    /// Progress is reported across all chunks.
    pub fn transcribe_chunked<F>(
        &self,
        model_path: &Path,
        pcm_f32: &[f32],
        chunks: &[(usize, usize)],
        opts: &TranscriptionOptions,
        cancel: CancellationToken,
        on_segment: F,
    ) -> Result<TranscriptionResult, CoreError>
    where
        F: Fn(u8, String) + Send + Sync + 'static,
    {
        let chunks: Vec<(usize, usize)> = chunks
            .iter()
            .map(|&(s, e)| (s.min(pcm_f32.len()), e.min(pcm_f32.len())))
            .filter(|(s, e)| e > s)
            .collect();
        if chunks.is_empty() {
            return self.transcribe_with_options(model_path, pcm_f32, opts, cancel, on_segment);
        }

        let callback = Arc::new(on_segment);
        let total_samples: usize = chunks.iter().map(|(s, e)| e - s).sum::<usize>().max(1);
        let mut done_samples = 0usize;
        let mut merged: Option<TranscriptionResult> = None;

        for (start, end) in chunks {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let mut chunk_opts = opts.clone();
            chunk_opts.time_offset_ms = opts.time_offset_ms + (start as i64 * 1000) / 16_000;

            let base = done_samples;
            let len = end - start;
            let cb = Arc::clone(&callback);
            let part = self.transcribe_with_options(
                model_path,
                &pcm_f32[start..end],
                &chunk_opts,
                cancel.clone(),
                move |pct, msg| {
                    let overall = (base as f64 + len as f64 * f64::from(pct) / 100.0) / total_samples as f64;
                    cb((overall * 100.0).clamp(1.0, 99.0) as u8, msg);
                },
            )?;
            done_samples += len;

            match merged.as_mut() {
                None => merged = Some(part),
                Some(all) => {
                    all.words.extend(part.words);
                    all.segments.extend(part.segments);
                    if !part.text.is_empty() {
                        if !all.text.is_empty() {
                            all.text.push(' ');
                        }
                        all.text.push_str(&part.text);
                    }
                }
            }
        }

        merged.ok_or_else(|| CoreError::Process("no speech chunks to transcribe".to_string()))
    }
}

fn extract_words_from_segment(
    seg: &whisper_rs::WhisperSegment<'_>,
    time_offset_ms: i64,
) -> Vec<TranscribedWord> {
    // Whisper's BPE tokens are byte-level: one Devanagari letter (3 UTF-8 bytes)
    // is often split across two or three tokens. Decoding each token on its own
    // turns those pieces into U+FFFD, so collect raw bytes per word and decode
    // only once the word is complete.
    let n = seg.n_tokens();
    let mut pending: Vec<(Vec<u8>, i64, i64)> = Vec::new();

    for i in 0..n {
        let Some(tok) = seg.get_token(i) else {
            continue;
        };
        let Ok(raw) = tok.to_bytes() else {
            continue;
        };
        if is_special_token_bytes(raw) {
            continue;
        }
        let td = tok.token_data();
        let start_ms = ((td.t0 * 10).max(seg.start_timestamp() * 10) + time_offset_ms).max(0);
        let end_ms = ((td.t1 * 10).max((td.t0 * 10) + 20) + time_offset_ms).max(start_ms + 20);

        let starts_new_word =
            raw.first().is_some_and(u8::is_ascii_whitespace) || pending.is_empty();
        if starts_new_word {
            pending.push((raw.to_vec(), start_ms, end_ms));
        } else if let Some(prev) = pending.last_mut() {
            prev.0.extend_from_slice(raw);
            prev.2 = prev.2.max(end_ms);
        }
    }

    pending
        .into_iter()
        .filter_map(|(bytes, start_ms, end_ms)| {
            let word = String::from_utf8_lossy(&bytes).trim().to_string();
            (!word.is_empty()).then_some(TranscribedWord {
                word,
                start_ms,
                end_ms,
            })
        })
        .collect()
}

/// Whisper control/special tokens such as `[_BEG_]`, `[_TT_150]` or `<|endoftext|>`.
fn is_special_token_bytes(raw: &[u8]) -> bool {
    raw.is_empty()
        || (raw.starts_with(b"[_") && raw.ends_with(b"]"))
        || (raw.starts_with(b"<|") && raw.ends_with(b"|>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_devanagari_bytes_decode_once_joined() {
        // "है" split mid-character, the way Whisper's byte-level BPE emits it.
        let bytes = "है".as_bytes();
        let (a, b) = bytes.split_at(2);
        assert!(std::str::from_utf8(a).is_err());
        let mut joined = a.to_vec();
        joined.extend_from_slice(b);
        assert_eq!(String::from_utf8_lossy(&joined), "है");
    }

    #[test]
    fn recognises_whisper_special_tokens() {
        assert!(is_special_token_bytes(b"[_BEG_]"));
        assert!(is_special_token_bytes(b"[_TT_150]"));
        assert!(is_special_token_bytes(b"<|endoftext|>"));
        assert!(is_special_token_bytes(b""));
        assert!(!is_special_token_bytes(" है".as_bytes()));
        assert!(!is_special_token_bytes(b" hello"));
    }

    #[test]
    fn resolves_all_language_modes_accurately() {
        let en = resolve_language_target(Some("en"));
        assert!(en.translate);
        assert_eq!(en.language, None);

        let hi_roman = resolve_language_target(Some("hi-roman"));
        assert!(!hi_roman.translate);
        assert_eq!(hi_roman.language.as_deref(), Some("hi"));
        assert!(
            hi_roman
                .initial_prompt
                .as_deref()
                .unwrap_or_default()
                .contains("Hinglish")
        );

        let hi_strict = resolve_language_target(Some("hi-strict"));
        assert_eq!(hi_strict.language.as_deref(), Some("hi"));
        assert_eq!(
            hi_strict.initial_prompt.as_deref(),
            Some("यह हिंदी भाषा में एक बातचीत है।")
        );

        let en_same = resolve_language_target(Some("en-same"));
        assert!(!en_same.translate);
        assert_eq!(en_same.language.as_deref(), Some("en"));

        let auto = resolve_language_target(Some("auto"));
        assert!(!auto.translate);
        assert_eq!(auto.language, None);
    }
}
