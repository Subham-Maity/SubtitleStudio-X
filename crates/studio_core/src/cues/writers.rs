//! Multi-format subtitle & transcript writers (`.srt`, `.vtt`, `.ass`, `.txt`
//! timed/clean, `.json`), collision-safe naming templates, merged exports, and
//! portable `.ssx-manifest.json` writer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Output subtitle/transcript file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOutputFormat {
    Srt,
    Vtt,
    Ass,
    TxtTimed,
    TxtClean,
    Json,
}

impl JobOutputFormat {
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Ass => "ass",
            Self::TxtTimed | Self::TxtClean => "txt",
            Self::Json => "json",
        }
    }

    #[must_use]
    pub fn file_suffix(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Ass => "ass",
            Self::TxtTimed => "timed.txt",
            Self::TxtClean => "txt",
            Self::Json => "json",
        }
    }
}

/// Timestamp formatting style for `.txt` timed exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimestampStyle {
    #[default]
    FullMs,
    ShortMmSs,
    None,
}

/// A single cue ready for writing across any format.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WritableCue {
    pub idx: usize,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub lines: Vec<String>,
}

/// A single completed item bundle for writing single or merged outputs.
#[derive(Debug, Clone)]
pub struct WritableItem {
    pub filename: String,
    pub safe_stem: String,
    pub duration_ms: i64,
    pub detected_language: String,
    pub confidence: f32,
    pub model_used: String,
    pub track_code: String,
    pub cues: Vec<WritableCue>,
}

/// Manifest entry written to `<output_dir>/.ssx-manifest.json` (never polluting source folder root).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestEntry {
    pub file_path: String,
    pub filename: String,
    pub safe_stem: String,
    pub size_bytes: u64,
    pub status: String,
    pub detected_language: Option<String>,
    pub confidence: Option<f32>,
    pub model_used: Option<String>,
    pub skip_reason: Option<String>,
    pub error: Option<String>,
    pub output_files: Vec<String>,
    pub processed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputManifest {
    pub version: u32,
    pub job_id: String,
    pub source_root: Option<String>,
    pub updated_at: String,
    pub items: Vec<ManifestEntry>,
}

/// Compute collision-safe stems for a list of file paths.
/// When `a.mp4` and `a.mkv` share the same stem, returns `a_mp4` and `a_mkv`.
#[must_use]
pub fn compute_collision_safe_stems(paths: &[PathBuf]) -> HashMap<PathBuf, String> {
    let mut stem_counts: HashMap<String, usize> = HashMap::new();
    for p in paths {
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("video")
            .to_string();
        *stem_counts.entry(stem.to_ascii_lowercase()).or_insert(0) += 1;
    }

    let mut result = HashMap::with_capacity(paths.len());
    let mut used: HashMap<String, usize> = HashMap::new();

    for p in paths {
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("video")
            .to_string();
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let count = stem_counts
            .get(&stem.to_ascii_lowercase())
            .copied()
            .unwrap_or(1);

        let mut candidate = if count > 1 && !ext.is_empty() {
            format!("{stem}_{ext}")
        } else {
            stem
        };
        candidate = sanitize_filename(&candidate);

        let seen = used.entry(candidate.to_ascii_lowercase()).or_insert(0);
        *seen += 1;
        if *seen > 1 {
            candidate = format!("{candidate}_{seen}");
        }
        result.insert(p.clone(), candidate);
    }

    result
}

/// Apply a naming template supporting `{name}`, `{lang}`, `{ext}`.
#[must_use]
pub fn format_output_filename(
    template: &str,
    safe_stem: &str,
    lang: &str,
    format: JobOutputFormat,
) -> String {
    let ext = format.file_suffix();
    let base = if template.trim().is_empty() {
        "{name}.{lang}.{ext}"
    } else {
        template.trim()
    };
    let rendered = base
        .replace("{name}", safe_stem)
        .replace("{lang}", lang)
        .replace("{ext}", ext);
    sanitize_filename(&rendered)
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// Format ms as `HH:MM:SS,mmm` (SRT).
#[must_use]
pub fn format_srt_ms(ms: i64) -> String {
    let c = ms.max(0);
    let h = c / 3_600_000;
    let m = (c % 3_600_000) / 60_000;
    let s = (c % 60_000) / 1_000;
    let millis = c % 1_000;
    format!("{h:02}:{m:02}:{s:02},{millis:03}")
}

/// Format ms as `HH:MM:SS.mmm` (VTT / timed TXT).
#[must_use]
pub fn format_vtt_ms(ms: i64) -> String {
    let c = ms.max(0);
    let h = c / 3_600_000;
    let m = (c % 3_600_000) / 60_000;
    let s = (c % 60_000) / 1_000;
    let millis = c % 1_000;
    format!("{h:02}:{m:02}:{s:02}.{millis:03}")
}

/// Format ms as `H:MM:SS.cc` (ASS).
#[must_use]
pub fn format_ass_ms(ms: i64) -> String {
    let c = ms.max(0);
    let h = c / 3_600_000;
    let m = (c % 3_600_000) / 60_000;
    let s = (c % 60_000) / 1_000;
    let cs = (c % 1_000) / 10;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

/// Format ms as `[mm:ss]`.
#[must_use]
pub fn format_short_mm_ss(ms: i64) -> String {
    let c = ms.max(0) / 1_000;
    let m = c / 60;
    let s = c % 60;
    format!("[{m:02}:{s:02}]")
}

/// Render a single item's cues into the requested format.
#[must_use]
pub fn render_single(
    item: &WritableItem,
    format: JobOutputFormat,
    ts_style: TimestampStyle,
) -> String {
    match format {
        JobOutputFormat::Srt => item
            .cues
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let body = if c.lines.is_empty() {
                    c.text.clone()
                } else {
                    c.lines.join("\n")
                };
                format!(
                    "{}\n{} --> {}\n{}",
                    i + 1,
                    format_srt_ms(c.start_ms),
                    format_srt_ms(c.end_ms),
                    body
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n"),

        JobOutputFormat::Vtt => {
            let mut out = String::from("WEBVTT\n\n");
            let body = item
                .cues
                .iter()
                .map(|c| {
                    let text = if c.lines.is_empty() {
                        c.text.clone()
                    } else {
                        c.lines.join("\n")
                    };
                    format!(
                        "{} --> {}\n{}",
                        format_vtt_ms(c.start_ms),
                        format_vtt_ms(c.end_ms),
                        text
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            out.push_str(&body);
            out.push('\n');
            out
        }

        JobOutputFormat::Ass => {
            let mut out = String::from(
                "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\n\n\
                 [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
                 Style: Default,Arial,54,&H00FFFFFF,&H0000E6FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,3,1,2,40,40,60,1\n\n\
                 [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            );
            for c in &item.cues {
                let text = if c.lines.is_empty() {
                    c.text.replace('\n', "\\N")
                } else {
                    c.lines.join("\\N")
                };
                out.push_str(&format!(
                    "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
                    format_ass_ms(c.start_ms),
                    format_ass_ms(c.end_ms),
                    text
                ));
            }
            out
        }

        JobOutputFormat::TxtTimed => {
            let mut out = format_txt_header(item);
            for c in &item.cues {
                match ts_style {
                    TimestampStyle::FullMs => out.push_str(&format!(
                        "[{} --> {}] {}\n",
                        format_vtt_ms(c.start_ms),
                        format_vtt_ms(c.end_ms),
                        c.text
                    )),
                    TimestampStyle::ShortMmSs => out.push_str(&format!(
                        "{} {}\n",
                        format_short_mm_ss(c.start_ms),
                        c.text
                    )),
                    TimestampStyle::None => {
                        out.push_str(&c.text);
                        out.push('\n');
                    }
                }
            }
            out
        }

        JobOutputFormat::TxtClean => {
            let mut out = format_txt_header(item);
            let joined = item
                .cues
                .iter()
                .map(|c| c.text.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            out.push_str(&joined);
            out.push('\n');
            out
        }

        JobOutputFormat::Json => {
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            struct JsonPayload<'a> {
                filename: &'a str,
                detected_language: &'a str,
                confidence: f32,
                model_used: &'a str,
                track: &'a str,
                duration_ms: i64,
                cues: &'a [WritableCue],
            }
            let payload = JsonPayload {
                filename: &item.filename,
                detected_language: &item.detected_language,
                confidence: item.confidence,
                model_used: &item.model_used,
                track: &item.track_code,
                duration_ms: item.duration_ms,
                cues: &item.cues,
            };
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        }
    }
}

/// Render multiple items into a single merged master output with TOC or offset timelines.
#[must_use]
pub fn render_merged(
    items: &[WritableItem],
    format: JobOutputFormat,
    ts_style: TimestampStyle,
    track_code: &str,
) -> String {
    match format {
        JobOutputFormat::Srt => {
            let mut idx = 1usize;
            let mut offset = 0i64;
            let mut blocks = Vec::new();
            for item in items {
                for c in &item.cues {
                    let body = if c.lines.is_empty() {
                        c.text.clone()
                    } else {
                        c.lines.join("\n")
                    };
                    blocks.push(format!(
                        "{idx}\n{} --> {}\n{body}",
                        format_srt_ms(c.start_ms + offset),
                        format_srt_ms(c.end_ms + offset)
                    ));
                    idx += 1;
                }
                let dur = if item.duration_ms > 0 {
                    item.duration_ms
                } else {
                    item.cues.last().map(|c| c.end_ms + 1000).unwrap_or(0)
                };
                offset += dur;
            }
            blocks.join("\n\n")
        }

        JobOutputFormat::Vtt => {
            let mut offset = 0i64;
            let mut blocks = Vec::new();
            for item in items {
                for c in &item.cues {
                    let body = if c.lines.is_empty() {
                        c.text.clone()
                    } else {
                        c.lines.join("\n")
                    };
                    blocks.push(format!(
                        "{} --> {}\n{body}",
                        format_vtt_ms(c.start_ms + offset),
                        format_vtt_ms(c.end_ms + offset)
                    ));
                }
                let dur = if item.duration_ms > 0 {
                    item.duration_ms
                } else {
                    item.cues.last().map(|c| c.end_ms + 1000).unwrap_or(0)
                };
                offset += dur;
            }
            format!("WEBVTT\n\n{}\n", blocks.join("\n\n"))
        }

        JobOutputFormat::Ass => {
            let mut out = String::from(
                "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\n\n\
                 [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
                 Style: Default,Arial,54,&H00FFFFFF,&H0000E6FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,3,1,2,40,40,60,1\n\n\
                 [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            );
            let mut offset = 0i64;
            for item in items {
                for c in &item.cues {
                    let text = if c.lines.is_empty() {
                        c.text.replace('\n', "\\N")
                    } else {
                        c.lines.join("\\N")
                    };
                    out.push_str(&format!(
                        "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
                        format_ass_ms(c.start_ms + offset),
                        format_ass_ms(c.end_ms + offset),
                        text
                    ));
                }
                let dur = if item.duration_ms > 0 {
                    item.duration_ms
                } else {
                    item.cues.last().map(|c| c.end_ms + 1000).unwrap_or(0)
                };
                offset += dur;
            }
            out
        }

        JobOutputFormat::TxtTimed | JobOutputFormat::TxtClean => {
            let sep = "================================================================================\n";
            let mut out = String::new();
            out.push_str(sep);
            out.push_str(&format!(
                "SUBTITLESTUDIO X — MERGED TRANSCRIPTS ({})\n",
                track_code.to_uppercase()
            ));
            out.push_str(&format!("Total Videos: {}\n", items.len()));
            out.push_str(&format!("Updated: {}\n", Utc::now().to_rfc3339()));
            out.push_str(sep);
            out.push_str("\nTABLE OF CONTENTS:\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&format!(
                    "  {}. {} ({}, {:.0}% confidence, {} cues)\n",
                    i + 1,
                    item.filename,
                    item.detected_language,
                    item.confidence * 100.0,
                    item.cues.len()
                ));
            }
            out.push('\n');
            for (i, item) in items.iter().enumerate() {
                out.push_str("--------------------------------------------------------------------------------\n");
                out.push_str(&format!("VIDEO [{}/{}]: {}\n", i + 1, items.len(), item.filename));
                out.push_str("--------------------------------------------------------------------------------\n");
                out.push_str(&render_single(item, format, ts_style));
                out.push_str("\n\n");
            }
            out
        }

        JobOutputFormat::Json => {
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            struct MergedJson<'a> {
                track: &'a str,
                updated_at: String,
                items: Vec<serde_json::Value>,
            }
            let values: Vec<serde_json::Value> = items
                .iter()
                .filter_map(|it| serde_json::from_str(&render_single(it, JobOutputFormat::Json, ts_style)).ok())
                .collect();
            let payload = MergedJson {
                track: track_code,
                updated_at: Utc::now().to_rfc3339(),
                items: values,
            };
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        }
    }
}

fn format_txt_header(item: &WritableItem) -> String {
    format!(
        "FILE: {}\nLANGUAGE: {} ({:.0}% confidence) | TRACK: {} | MODEL: {}\n\n",
        item.filename,
        item.detected_language.to_uppercase(),
        item.confidence * 100.0,
        item.track_code,
        item.model_used
    )
}

/// Write `<output_dir>/.ssx-manifest.json`.
pub fn write_manifest(output_dir: &Path, manifest: &OutputManifest) -> Result<PathBuf, CoreError> {
    std::fs::create_dir_all(output_dir)?;
    let path = output_dir.join(".ssx-manifest.json");
    let json = serde_json::to_string_pretty(manifest)?;
    std::fs::write(&path, json)?;
    Ok(path)
}

/// Load `<output_dir>/.ssx-manifest.json` if present.
#[must_use]
pub fn read_manifest(output_dir: &Path) -> Option<OutputManifest> {
    let path = output_dir.join(".ssx-manifest.json");
    let data = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&data).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_stem_collisions_using_extension() {
        let paths = vec![
            PathBuf::from("/videos/clip.mp4"),
            PathBuf::from("/videos/clip.mkv"),
            PathBuf::from("/videos/unique.mp4"),
        ];
        let stems = compute_collision_safe_stems(&paths);
        assert_eq!(stems.get(&paths[0]).map(String::as_str), Some("clip_mp4"));
        assert_eq!(stems.get(&paths[1]).map(String::as_str), Some("clip_mkv"));
        assert_eq!(stems.get(&paths[2]).map(String::as_str), Some("unique"));
    }

    #[test]
    fn formats_naming_template() {
        let name = format_output_filename("{name}.{lang}.{ext}", "clip_mp4", "en", JobOutputFormat::Srt);
        assert_eq!(name, "clip_mp4.en.srt");
    }

    #[test]
    fn renders_vtt_and_merged_srt_offsets() {
        let items = vec![
            WritableItem {
                filename: "a.mp4".into(),
                safe_stem: "a".into(),
                duration_ms: 5000,
                detected_language: "hi".into(),
                confidence: 0.91,
                model_used: "turbo".into(),
                track_code: "en".into(),
                cues: vec![WritableCue {
                    idx: 0,
                    start_ms: 500,
                    end_ms: 2000,
                    text: "Hello there.".into(),
                    lines: vec!["Hello there.".into()],
                }],
            },
            WritableItem {
                filename: "b.mp4".into(),
                safe_stem: "b".into(),
                duration_ms: 4000,
                detected_language: "hi".into(),
                confidence: 0.95,
                model_used: "turbo".into(),
                track_code: "en".into(),
                cues: vec![WritableCue {
                    idx: 0,
                    start_ms: 1000,
                    end_ms: 2500,
                    text: "Second clip.".into(),
                    lines: vec!["Second clip.".into()],
                }],
            },
        ];
        let vtt = render_single(&items[0], JobOutputFormat::Vtt, TimestampStyle::FullMs);
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:00.500 --> 00:00:02.000"));

        let merged = render_merged(&items, JobOutputFormat::Srt, TimestampStyle::FullMs, "en");
        assert!(merged.contains("00:00:06,000 --> 00:00:07,500"));
    }
}

