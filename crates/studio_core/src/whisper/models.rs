//! Whisper GGML & VAD model catalog, streaming downloader, and management (`%APPDATA%\SubtitleStudio\models`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::CoreError;

/// Metadata for a supported Whisper GGML or VAD model.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperModelInfo {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub file_name: String,
    pub download_url: String,
    pub approx_size_mb: u64,
    pub downloaded: bool,
    pub local_path: String,
    pub size_bytes: u64,
    pub vram_note: String,
    pub min_size_bytes: u64,
}

/// Progress update emitted during model download.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub model_id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub pct: u8,
    pub done: bool,
}

struct CatalogEntry {
    id: &'static str,
    label: &'static str,
    kind: &'static str,
    file_name: &'static str,
    download_url: &'static str,
    approx_size_mb: u64,
    vram_note: &'static str,
    min_size_bytes: u64,
}

const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        id: "large-v3-turbo-q5_0",
        label: "Large v3 Turbo (Q5_0 Quantized — Fast, 3–4 GB GPU)",
        kind: "whisper",
        file_name: "ggml-large-v3-turbo-q5_0.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
        approx_size_mb: 574,
        vram_note: "~900 MB VRAM",
        min_size_bytes: 1024 * 1024,
    },
    CatalogEntry {
        id: "large-v3-turbo",
        label: "Large v3 Turbo (Full Precision — Transcribe Only)",
        kind: "whisper",
        file_name: "ggml-large-v3-turbo.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
        approx_size_mb: 1620,
        vram_note: "~2.1 GB VRAM",
        min_size_bytes: 1024 * 1024,
    },
    CatalogEntry {
        id: "large-v3",
        label: "Large v3 (Highest Accuracy — Best for Hindi/Indic)",
        kind: "whisper",
        file_name: "ggml-large-v3.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3.bin",
        approx_size_mb: 3095,
        vram_note: "~3.8 GB VRAM",
        min_size_bytes: 1024 * 1024,
    },
    CatalogEntry {
        id: "medium",
        label: "Medium (Balanced Multilingual & Translation)",
        kind: "whisper",
        file_name: "ggml-medium.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin",
        approx_size_mb: 1533,
        vram_note: "~2.0 GB VRAM",
        min_size_bytes: 1024 * 1024,
    },
    CatalogEntry {
        id: "small",
        label: "Small (Multilingual)",
        kind: "whisper",
        file_name: "ggml-small.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
        approx_size_mb: 488,
        vram_note: "~750 MB VRAM",
        min_size_bytes: 1024 * 1024,
    },
    CatalogEntry {
        id: "base",
        label: "Base (Fastest / Low RAM)",
        kind: "whisper",
        file_name: "ggml-base.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
        approx_size_mb: 148,
        vram_note: "~350 MB VRAM",
        min_size_bytes: 1024 * 1024,
    },
    CatalogEntry {
        id: "silero-vad",
        label: "Silero VAD v5.1.2 (Voice Activity Detection)",
        kind: "vad",
        file_name: "ggml-silero-v5.1.2.bin",
        download_url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin",
        approx_size_mb: 1,
        vram_note: "CPU (<20 MB RAM)",
        min_size_bytes: 100 * 1024,
    },
];

/// List all catalog models and their local download status inside `models_dir`.
#[must_use]
pub fn list_models(models_dir: &Path) -> Vec<WhisperModelInfo> {
    CATALOG
        .iter()
        .map(|e| {
            let local = models_dir.join(e.file_name);
            let meta = std::fs::metadata(&local).ok();
            let downloaded = meta
                .as_ref()
                .is_some_and(|m| m.is_file() && m.len() >= e.min_size_bytes);
            let size_bytes = meta.map(|m| m.len()).unwrap_or(0);
            WhisperModelInfo {
                id: e.id.to_string(),
                label: e.label.to_string(),
                kind: e.kind.to_string(),
                file_name: e.file_name.to_string(),
                download_url: e.download_url.to_string(),
                approx_size_mb: e.approx_size_mb,
                downloaded,
                local_path: local.to_string_lossy().into_owned(),
                size_bytes,
                vram_note: e.vram_note.to_string(),
                min_size_bytes: e.min_size_bytes,
            }
        })
        .collect()
}

/// Find the best available local Whisper model path, preferring `preferred_id`.
#[must_use]
pub fn resolve_available_model(models_dir: &Path, preferred_id: Option<&str>) -> Option<PathBuf> {
    let models = list_models(models_dir);
    if let Some(pref) = preferred_id
        && let Some(found) = models
            .iter()
            .find(|m| m.kind == "whisper" && m.id == pref && m.downloaded)
    {
        return Some(PathBuf::from(&found.local_path));
    }
    models
        .into_iter()
        .find(|m| m.kind == "whisper" && m.downloaded)
        .map(|m| PathBuf::from(m.local_path))
}

/// Resolve a specifically requested Whisper model without silent fallback.
/// Returns `(model_path, model_id)`.
pub fn resolve_model_strict(
    models_dir: &Path,
    model_id: &str,
) -> Result<(PathBuf, String), CoreError> {
    let models = list_models(models_dir);
    if let Some(found) = models
        .iter()
        .find(|m| m.kind == "whisper" && m.id == model_id)
    {
        if found.downloaded {
            return Ok((PathBuf::from(&found.local_path), found.id.clone()));
        }
        return Err(CoreError::NotFound(format!(
            "Whisper model '{}' is not downloaded. Download it in Settings → AI → Model Library.",
            found.id
        )));
    }
    Err(CoreError::InvalidInput(format!(
        "unknown Whisper model '{model_id}'"
    )))
}

/// Resolve the Silero VAD model path if downloaded locally.
#[must_use]
pub fn resolve_silero_vad_model(models_dir: &Path) -> Option<PathBuf> {
    list_models(models_dir)
        .into_iter()
        .find(|m| m.kind == "vad" && m.downloaded)
        .map(|m| PathBuf::from(m.local_path))
}

/// Delete a downloaded model file from `models_dir`.
pub fn delete_model(models_dir: &Path, model_id: &str) -> Result<(), CoreError> {
    let entry = CATALOG
        .iter()
        .find(|e| e.id == model_id)
        .ok_or_else(|| CoreError::InvalidInput(format!("unknown model '{model_id}'")))?;
    let target = models_dir.join(entry.file_name);
    if target.is_file() {
        std::fs::remove_file(&target)?;
    }
    let part = models_dir.join(format!("{}.part", entry.file_name));
    if part.is_file() {
        let _ = std::fs::remove_file(&part);
    }
    Ok(())
}

/// Download a catalog model via streaming HTTP to `<models_dir>/<file>.part` then atomically rename.
pub async fn download_model<F>(
    models_dir: &Path,
    model_id: &str,
    mut on_progress: F,
) -> Result<PathBuf, CoreError>
where
    F: FnMut(ModelDownloadProgress),
{
    let entry = CATALOG
        .iter()
        .find(|e| e.id == model_id)
        .ok_or_else(|| CoreError::InvalidInput(format!("unknown model '{model_id}'")))?;

    std::fs::create_dir_all(models_dir)?;
    let target = models_dir.join(entry.file_name);
    if target.is_file() && std::fs::metadata(&target)?.len() >= entry.min_size_bytes {
        let len = std::fs::metadata(&target)?.len();
        on_progress(ModelDownloadProgress {
            model_id: model_id.to_string(),
            downloaded_bytes: len,
            total_bytes: Some(len),
            pct: 100,
            done: true,
        });
        return Ok(target);
    }

    let part_path = models_dir.join(format!("{}.part", entry.file_name));
    let client = reqwest::Client::builder()
        .user_agent("SubtitleStudioX/0.2")
        .build()
        .map_err(|e| CoreError::Process(format!("http client init failed: {e}")))?;

    let mut resp = client
        .get(entry.download_url)
        .send()
        .await
        .map_err(|e| CoreError::Process(format!("model download failed: {e}")))?
        .error_for_status()
        .map_err(|e| CoreError::Process(format!("model download HTTP error: {e}")))?;

    let total_bytes = resp.content_length();
    let mut file = tokio::fs::File::create(&part_path).await?;
    let mut downloaded: u64 = 0;
    let mut last_pct: u8 = 255;

    use tokio::io::AsyncWriteExt;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CoreError::Process(format!("download stream error: {e}")))?
    {
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;
        let pct = total_bytes
            .filter(|t| *t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(99) as u8)
            .unwrap_or(0);
        if pct != last_pct {
            last_pct = pct;
            on_progress(ModelDownloadProgress {
                model_id: model_id.to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                pct,
                done: false,
            });
        }
    }
    file.flush().await?;
    drop(file);

    if target.exists() {
        let _ = std::fs::remove_file(&target);
    }
    std::fs::rename(&part_path, &target)?;

    on_progress(ModelDownloadProgress {
        model_id: model_id.to_string(),
        downloaded_bytes: downloaded,
        total_bytes,
        pct: 100,
        done: true,
    });
    Ok(target)
}
