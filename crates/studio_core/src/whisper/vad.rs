//! Voice Activity Detection (VAD) for filtering background music and silence
//! before Whisper inference.
//!
//! Provides an always-available adaptive energy + zero-crossing-rate detector
//! in pure Rust so batch runs never hallucinate on silent/music intros even
//! without downloading an extra model, plus Silero VAD model discovery.

use serde::{Deserialize, Serialize};

/// Sample rate expected by Whisper and VAD.
pub const VAD_SAMPLE_RATE: usize = 16_000;

/// Sensitivity preset for VAD speech detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VadSensitivity {
    Low,
    #[default]
    Medium,
    High,
}

impl VadSensitivity {
    #[must_use]
    pub fn energy_multiplier(self) -> f32 {
        match self {
            Self::Low => 3.2,    // stricter: needs louder speech above noise floor
            Self::Medium => 2.2, // balanced
            Self::High => 1.5,   // more permissive: keeps quiet speech
        }
    }

    #[must_use]
    pub fn min_speech_ms(self) -> i64 {
        match self {
            Self::Low => 320,
            Self::Medium => 220,
            Self::High => 150,
        }
    }

    #[must_use]
    pub fn abs_rms_floor(self) -> f32 {
        match self {
            Self::Low => 0.015,
            Self::Medium => 0.009,
            Self::High => 0.005,
        }
    }
}

/// Detected speech interval inside a 16 kHz mono PCM buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechRegion {
    pub start_ms: i64,
    pub end_ms: i64,
    pub start_sample: usize,
    pub end_sample: usize,
}

impl SpeechRegion {
    #[must_use]
    pub fn duration_ms(&self) -> i64 {
        (self.end_ms - self.start_ms).max(0)
    }
}

/// Configuration for adaptive VAD segmentation.
#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    pub sensitivity: VadSensitivity,
    pub frame_ms: usize,
    pub min_silence_ms: i64,
    pub pad_ms: i64,
    pub max_region_ms: i64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sensitivity: VadSensitivity::Medium,
            frame_ms: 30,
            min_silence_ms: 450,
            pad_ms: 220,
            max_region_ms: 28_000,
        }
    }
}

/// Detect speech regions using adaptive noise-floor RMS + zero-crossing rate
/// + speech-band energy heuristics.
#[must_use]
pub fn detect_speech_regions(pcm: &[f32], cfg: VadConfig) -> Vec<SpeechRegion> {
    if pcm.is_empty() {
        return Vec::new();
    }

    let frame_len = (VAD_SAMPLE_RATE * cfg.frame_ms) / 1000;
    if frame_len == 0 || pcm.len() < frame_len {
        return Vec::new();
    }

    let num_frames = pcm.len() / frame_len;
    let mut rms_vals = Vec::with_capacity(num_frames);
    let mut zcr_vals = Vec::with_capacity(num_frames);
    let mut diff_energy_vals = Vec::with_capacity(num_frames);

    for i in 0..num_frames {
        let start = i * frame_len;
        let frame = &pcm[start..start + frame_len];
        let mut sum_sq = 0.0f32;
        let mut zc = 0usize;
        let mut diff_sq = 0.0f32;
        let mut prev = frame[0];

        for &s in frame {
            sum_sq += s * s;
            if (s >= 0.0 && prev < 0.0) || (s < 0.0 && prev >= 0.0) {
                zc += 1;
            }
            let d = s - prev;
            diff_sq += d * d;
            prev = s;
        }

        let rms = (sum_sq / frame_len as f32).sqrt();
        let zcr = zc as f32 / frame_len as f32;
        let diff_rms = (diff_sq / frame_len as f32).sqrt();
        rms_vals.push(rms);
        zcr_vals.push(zcr);
        diff_energy_vals.push(diff_rms);
    }

    // Estimate noise floor from the 20th percentile of frame RMS values.
    let mut sorted_rms = rms_vals.clone();
    sorted_rms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p20_idx = (sorted_rms.len() / 5).min(sorted_rms.len().saturating_sub(1));
    let p90_idx = ((sorted_rms.len() * 9) / 10).min(sorted_rms.len().saturating_sub(1));
    let noise_floor = sorted_rms[p20_idx];
    let peak_ref = sorted_rms[p90_idx];

    // Effectively silent track.
    if peak_ref < cfg.abs_rms_floor() {
        return Vec::new();
    }

    let threshold = (noise_floor * cfg.sensitivity.energy_multiplier())
        .max(cfg.abs_rms_floor())
        .min(peak_ref * 0.65);

    // Raw per-frame speech classification.
    // Human speech typically has ZCR in ~0.01..0.38 and meaningful mid-frequency energy (diff_rms/rms).
    let mut is_speech = Vec::with_capacity(num_frames);
    for i in 0..num_frames {
        let rms = rms_vals[i];
        let zcr = zcr_vals[i];
        let ratio = if rms > 1e-6 {
            diff_energy_vals[i] / rms
        } else {
            0.0
        };
        let voiced_like = zcr >= 0.008 && zcr <= 0.42 && ratio >= 0.08 && ratio <= 1.35;
        is_speech.push(rms >= threshold && voiced_like);
    }

    // Merge consecutive speech frames separated by less than `min_silence_ms`.
    let frame_ms = cfg.frame_ms as i64;
    let min_silence_frames = (cfg.min_silence_ms / frame_ms).max(1) as usize;
    let min_speech_frames = (cfg.sensitivity.min_speech_ms() / frame_ms).max(1) as usize;
    let pad_frames = (cfg.pad_ms / frame_ms).max(0) as usize;

    let mut raw_ranges: Vec<(usize, usize)> = Vec::new();
    let mut active_start: Option<usize> = None;
    let mut silence_run = 0usize;

    for (i, &speech) in is_speech.iter().enumerate() {
        if speech {
            if active_start.is_none() {
                active_start = Some(i);
            }
            silence_run = 0;
        } else if let Some(s) = active_start {
            silence_run += 1;
            if silence_run >= min_silence_frames {
                let end = i + 1 - silence_run;
                if end > s && (end - s) >= min_speech_frames {
                    raw_ranges.push((s, end));
                }
                active_start = None;
                silence_run = 0;
            }
        }
    }

    if let Some(s) = active_start {
        let end = num_frames.saturating_sub(silence_run);
        if end > s && (end - s) >= min_speech_frames {
            raw_ranges.push((s, end));
        }
    }

    if raw_ranges.is_empty() {
        return Vec::new();
    }

    // Apply padding and merge overlapping padded intervals.
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in raw_ranges {
        let ps = s.saturating_sub(pad_frames);
        let pe = (e + pad_frames).min(num_frames);
        if let Some(last) = merged.last_mut()
            && ps <= last.1
        {
            last.1 = last.1.max(pe);
        } else {
            merged.push((ps, pe));
        }
    }

    // Split overly long regions cleanly at the quietest frame near `max_region_ms`.
    let max_frames = (cfg.max_region_ms / frame_ms).max(10) as usize;
    let mut final_ranges: Vec<(usize, usize)> = Vec::new();
    for (mut s, e) in merged {
        while e - s > max_frames {
            let search_start = s + (max_frames * 3) / 4;
            let search_end = (s + max_frames).min(e);
            let mut split_idx = search_end;
            let mut min_rms = f32::MAX;
            for (offset, &val) in rms_vals[search_start..search_end].iter().enumerate() {
                if val < min_rms {
                    min_rms = val;
                    split_idx = search_start + offset;
                }
            }
            if split_idx <= s {
                split_idx = search_end;
            }
            final_ranges.push((s, split_idx));
            s = split_idx;
        }
        if e > s {
            final_ranges.push((s, e));
        }
    }

    final_ranges
        .into_iter()
        .map(|(sf, ef)| {
            let start_sample = (sf * frame_len).min(pcm.len());
            let end_sample = (ef * frame_len).min(pcm.len());
            let start_ms = ((start_sample as i64) * 1000) / VAD_SAMPLE_RATE as i64;
            let end_ms = ((end_sample as i64) * 1000) / VAD_SAMPLE_RATE as i64;
            SpeechRegion {
                start_ms,
                end_ms,
                start_sample,
                end_sample,
            }
        })
        .collect()
}

/// Total detected speech duration in milliseconds.
#[must_use]
pub fn total_speech_ms(regions: &[SpeechRegion]) -> i64 {
    regions.iter().map(SpeechRegion::duration_ms).sum()
}

/// Pick up to 3 representative speech windows (start, middle, end) for language voting.
#[must_use]
pub fn pick_language_sample_windows(regions: &[SpeechRegion], pcm_len: usize) -> Vec<(usize, usize)> {
    const WINDOW_SAMPLES: usize = VAD_SAMPLE_RATE * 20;
    if regions.is_empty() {
        if pcm_len == 0 {
            return Vec::new();
        }
        return vec![(0, pcm_len.min(WINDOW_SAMPLES))];
    }

    let mut windows = Vec::new();
    let total = regions.len();
    let picks: Vec<usize> = if total == 1 {
        vec![0]
    } else if total == 2 {
        vec![0, 1]
    } else {
        vec![0, total / 2, total - 1]
    };

    for idx in picks {
        let r = regions[idx];
        let end = (r.start_sample + WINDOW_SAMPLES).min(pcm_len).max(r.end_sample.min(pcm_len));
        if end > r.start_sample {
            windows.push((r.start_sample, end));
        }
    }
    windows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tone(freq_hz: f32, amp: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let t = i as f32 / VAD_SAMPLE_RATE as f32;
                amp * (2.0 * std::f32::consts::PI * freq_hz * t).sin()
            })
            .collect()
    }

    #[test]
    fn silence_returns_no_speech_regions() {
        let pcm = vec![0.0f32; VAD_SAMPLE_RATE * 5];
        assert!(detect_speech_regions(&pcm, VadConfig::default()).is_empty());
    }

    #[test]
    fn detects_speech_like_bursts_surrounded_by_silence() {
        let mut pcm = vec![0.0f32; VAD_SAMPLE_RATE * 2];
        // Speech-band composite wave (~300 Hz + 900 Hz)
        let burst_a = make_tone(300.0, 0.2, VAD_SAMPLE_RATE * 2);
        let burst_b = make_tone(950.0, 0.1, VAD_SAMPLE_RATE * 2);
        for (a, b) in burst_a.into_iter().zip(burst_b) {
            pcm.push(a + b);
        }
        pcm.extend(vec![0.0f32; VAD_SAMPLE_RATE * 2]);

        let regions = detect_speech_regions(&pcm, VadConfig::default());
        assert_eq!(regions.len(), 1);
        assert!(regions[0].start_ms >= 1500 && regions[0].start_ms <= 2200);
        assert!(regions[0].end_ms >= 3800 && regions[0].end_ms <= 4500);
    }
}

