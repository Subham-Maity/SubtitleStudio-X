//! Deterministic, sentence-aware subtitle cue segmenter.
//!
//! Replaces fixed 7-word chunking for Extract & Translate outputs so sentences
//! stay intact across punctuation (`.`, `?`, `!`, `।`), natural pauses, line
//! width (`max_chars_per_line * max_lines`), and duration (`max_duration_ms`).

use serde::{Deserialize, Serialize};

use crate::whisper::TranscribedSegment;

/// Parameters controlling sentence-aware cue segmentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmenterOptions {
    pub max_chars_per_line: usize,
    pub max_lines: usize,
    pub max_duration_ms: i64,
    pub min_gap_ms: i64,
    pub pause_break_ms: i64,
    pub tail_padding_ms: i64,
}

impl Default for SegmenterOptions {
    fn default() -> Self {
        Self {
            max_chars_per_line: 42,
            max_lines: 2,
            max_duration_ms: 7_000,
            min_gap_ms: 20,
            pause_break_ms: 650,
            tail_padding_ms: 120,
        }
    }
}

/// Sentence-aware cue with exact timestamps and optional wrapped lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentedCue {
    pub idx: usize,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub lines: Vec<String>,
}

/// Segment Whisper segments into readable, sentence-aware cues.
#[must_use]
pub fn segment_transcript(
    segments: &[TranscribedSegment],
    opts: SegmenterOptions,
) -> Vec<SegmentedCue> {
    if segments.is_empty() {
        return Vec::new();
    }

    let max_chars = opts.max_chars_per_line.max(16) * opts.max_lines.clamp(1, 3);
    let mut raw_cues: Vec<(i64, i64, String)> = Vec::new();

    for seg in segments {
        let seg_text = seg.text.trim();
        if seg_text.is_empty() {
            continue;
        }

        // If we have word timestamps, split cleanly at sentence boundaries, pauses,
        // max duration, or max character length.
        if !seg.words.is_empty() {
            let mut cur_words: Vec<&str> = Vec::new();
            let mut cur_start = seg.words[0].start_ms;
            let mut cur_end = seg.words[0].end_ms;
            let mut cur_len = 0usize;

            for (wi, w) in seg.words.iter().enumerate() {
                let word = w.word.trim();
                if word.is_empty() {
                    continue;
                }
                let word_chars = word.chars().count();
                let next_len = if cur_words.is_empty() {
                    word_chars
                } else {
                    cur_len + 1 + word_chars
                };
                let gap = w.start_ms - cur_end;
                let projected_dur = w.end_ms - cur_start;

                let should_split_before = !cur_words.is_empty()
                    && (gap > opts.pause_break_ms
                        || next_len > max_chars
                        || projected_dur > opts.max_duration_ms);

                if should_split_before {
                    raw_cues.push((cur_start, cur_end + opts.tail_padding_ms, cur_words.join(" ")));
                    cur_words.clear();
                    cur_start = w.start_ms;
                    cur_len = 0;
                }

                if cur_words.is_empty() {
                    cur_start = w.start_ms;
                }
                cur_words.push(word);
                cur_end = w.end_ms;
                cur_len = if cur_words.len() == 1 {
                    word_chars
                } else {
                    cur_len + 1 + word_chars
                };

                let is_last = wi + 1 == seg.words.len();
                let ends_sentence = ends_with_sentence_punct(word);
                let ends_clause = ends_with_clause_punct(word) && cur_len >= (max_chars * 2) / 3;

                if (ends_sentence || ends_clause) && !is_last {
                    raw_cues.push((cur_start, cur_end + opts.tail_padding_ms, cur_words.join(" ")));
                    cur_words.clear();
                    cur_len = 0;
                }
            }

            if !cur_words.is_empty() {
                raw_cues.push((cur_start, cur_end + opts.tail_padding_ms, cur_words.join(" ")));
            }
        } else {
            // Fallback: split segment text by sentence punctuation and distribute duration proportionally.
            let sentences = split_sentences(seg_text);
            let total_chars: usize = sentences.iter().map(|s| s.chars().count().max(1)).sum();
            let seg_dur = (seg.end_ms - seg.start_ms).max(200);
            let mut cursor = seg.start_ms;

            for (si, sentence) in sentences.into_iter().enumerate() {
                let s_chars = sentence.chars().count().max(1);
                let slice_dur = if total_chars > 0 {
                    (seg_dur * s_chars as i64) / total_chars as i64
                } else {
                    seg_dur
                };
                let end = if si == 0 && total_chars == s_chars {
                    seg.end_ms
                } else {
                    (cursor + slice_dur.max(250)).min(seg.end_ms)
                };
                raw_cues.push((cursor, end.max(cursor + 100), sentence));
                cursor = end;
            }
        }
    }

    // Merge tiny trailing/orphan fragments into the previous cue when within limits.
    let mut merged: Vec<(i64, i64, String)> = Vec::new();
    for (s, e, text) in raw_cues {
        let word_count = text.split_whitespace().count();
        if let Some(prev) = merged.last_mut() {
            let combined_chars = prev.2.chars().count() + 1 + text.chars().count();
            let combined_dur = e - prev.0;
            let gap = s - prev.1;
            let prev_complete = ends_with_sentence_punct(&prev.2);
            if word_count <= 2
                && !prev_complete
                && gap <= opts.pause_break_ms
                && combined_chars <= max_chars
                && combined_dur <= opts.max_duration_ms
            {
                prev.2.push(' ');
                prev.2.push_str(&text);
                prev.1 = e;
                continue;
            }
        }
        merged.push((s, e, text));
    }

    let merged = drop_overlapping_repeats(merged);

    // Clamp overlaps to preserve `min_gap_ms` and wrap lines evenly.
    let mut out = Vec::with_capacity(merged.len());
    for i in 0..merged.len() {
        let (start_ms, mut end_ms, text) = merged[i].clone();
        if let Some(next) = merged.get(i + 1)
            && end_ms + opts.min_gap_ms > next.0
        {
            end_ms = (start_ms + 120).max(next.0 - opts.min_gap_ms);
        }
        let lines = wrap_lines(&text, opts.max_chars_per_line, opts.max_lines);
        out.push(SegmentedCue {
            idx: i,
            start_ms: start_ms.max(0),
            end_ms: end_ms.max(start_ms.max(0) + 100),
            text,
            lines,
        });
    }

    out
}

/// Drop a cue that overlaps later cues in time and whose wording is mostly
/// repeated by them. Whisper sometimes emits a compressed "preview" of the
/// next few sentences squeezed into a fraction of a second, followed by the
/// real, properly timed segments; keeping both duplicates the text.
///
/// Matching uses consecutive word pairs, so short common words (कि, है, ये,
/// the, is) cannot make two different sentences look alike, and the time
/// overlap must exceed the cue tail padding, so ordinary neighbours are kept.
fn drop_overlapping_repeats(cues: Vec<(i64, i64, String)>) -> Vec<(i64, i64, String)> {
    const LOOKAHEAD: usize = 4;
    const MIN_OVERLAP_MS: i64 = 250;
    let normalized: Vec<Vec<String>> = cues
        .iter()
        .map(|(_, _, t)| {
            t.split_whitespace()
                .map(|w| {
                    w.chars()
                        .filter(|c| c.is_alphanumeric() || is_combining_mark(*c))
                        .collect::<String>()
                        .to_lowercase()
                })
                .filter(|w| !w.is_empty())
                .collect()
        })
        .collect();
    let bigrams = |words: &[String]| -> Vec<String> {
        words.windows(2).map(|p| format!("{} {}", p[0], p[1])).collect()
    };

    let mut keep = vec![true; cues.len()];
    for i in 0..cues.len() {
        let own = bigrams(&normalized[i]);
        if own.len() < 3 {
            continue;
        }
        let end_i = cues[i].1;
        let later: Vec<usize> = ((i + 1)..cues.len().min(i + 1 + LOOKAHEAD))
            .filter(|&j| keep[j] && cues[j].0 < end_i - MIN_OVERLAP_MS)
            .collect();
        if later.is_empty() {
            continue;
        }
        let later_words: Vec<String> = later.iter().flat_map(|&j| normalized[j].clone()).collect();
        let later_pairs: std::collections::HashSet<String> = bigrams(&later_words).into_iter().collect();
        let repeated = own.iter().filter(|p| later_pairs.contains(*p)).count();
        if repeated * 10 >= own.len() * 7 {
            keep[i] = false;
        }
    }

    cues.into_iter()
        .zip(keep)
        .filter_map(|(cue, k)| k.then_some(cue))
        .collect()
}

/// Devanagari vowel signs, virama, nukta and other combining marks are not
/// `alphanumeric`, but they are part of the word.
fn is_combining_mark(c: char) -> bool {
    matches!(c, '\u{0900}'..='\u{0903}' | '\u{093A}'..='\u{094F}' | '\u{0951}'..='\u{0957}' | '\u{0962}'..='\u{0963}')
}

/// Split text into sentences respecting Latin and Devanagari punctuation (`.`, `?`, `!`, `।`).
#[must_use]
pub fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    for ch in text.chars() {
        buf.push(ch);
        if matches!(ch, '.' | '?' | '!' | '।' | '॥') {
            let trimmed = buf.trim().to_string();
            if !trimmed.is_empty() {
                out.push(trimmed);
            }
            buf.clear();
        }
    }
    let rem = buf.trim().to_string();
    if !rem.is_empty() {
        out.push(rem);
    }
    out
}

/// Wrap text into at most `max_lines` balanced lines targeting `max_chars_per_line`.
#[must_use]
pub fn wrap_lines(text: &str, max_chars_per_line: usize, max_lines: usize) -> Vec<String> {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return Vec::new();
    }
    let max_l = max_lines.max(1);
    let max_c = max_chars_per_line.max(16);

    if clean.chars().count() <= max_c || max_l == 1 {
        return vec![clean];
    }

    // For 2 lines, choose the whitespace break closest to the midpoint.
    if max_l == 2 {
        let words: Vec<&str> = clean.split_whitespace().collect();
        if words.len() < 2 {
            return vec![clean];
        }
        let total = clean.chars().count();
        let target = total / 2;
        let mut best_split = 1usize;
        let mut best_diff = usize::MAX;
        let mut running = 0usize;

        for (idx, word) in words.iter().enumerate().take(words.len() - 1) {
            running += word.chars().count() + usize::from(idx > 0);
            let diff = running.abs_diff(target);
            if diff < best_diff {
                best_diff = diff;
                best_split = idx + 1;
            }
        }
        return vec![
            words[..best_split].join(" "),
            words[best_split..].join(" "),
        ];
    }

    // Greedy wrapping for 3+ lines.
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in clean.split_whitespace() {
        let projected = if current.is_empty() {
            word.chars().count()
        } else {
            current.chars().count() + 1 + word.chars().count()
        };
        if !current.is_empty() && projected > max_c && lines.len() + 1 < max_l {
            lines.push(current);
            current = word.to_string();
        } else {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn ends_with_sentence_punct(s: &str) -> bool {
    s.trim_end()
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '?' | '!' | '।' | '॥'))
}

fn ends_with_clause_punct(s: &str) -> bool {
    s.trim_end()
        .chars()
        .last()
        .is_some_and(|c| matches!(c, ',' | ';' | ':' | '—' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::whisper::TranscribedWord;

    #[test]
    fn drops_compressed_preview_that_overlaps_the_real_lines() {
        let cues = vec![
            (30_000, 38_000, "पहली लाइन यहाँ है".to_string()),
            (38_900, 40_500, "मैं ये सब आपको क्यों बता रहा हूं".to_string()),
            (39_000, 41_900, "मैं ये सब आपको क्यों बता रहा हूं".to_string()),
            (42_000, 43_600, "मैं इसलिए बता रहा हूं".to_string()),
        ];
        let kept = drop_overlapping_repeats(cues);
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[1].0, 39_000);
    }

    #[test]
    fn keeps_a_different_line_that_only_shares_common_words() {
        // Real case: this line was wrongly dropped because कि/कई/बार/ये/है recur nearby.
        let cues = vec![
            (43_600, 45_620, "कि कई बार उनको ये लगता है".to_string()),
            (45_500, 47_000, "कि हम बहुत मेहनत कर रहे हैं".to_string()),
            (47_000, 48_800, "सब कुछ ठीक ठाक कर रहे हैं".to_string()),
            (48_800, 51_000, "फिर भी मेरे पार्टनर जो हैं खुश नहीं है".to_string()),
            (51_100, 53_600, "तो कई बार ये भी रीजन हो सकता है".to_string()),
        ];
        assert_eq!(drop_overlapping_repeats(cues).len(), 5);
    }

    #[test]
    fn keeps_a_genuine_repeat_that_does_not_overlap_in_time() {
        let cues = vec![
            (0, 2_000, "मैं ये सब आपको क्यों बता रहा हूं".to_string()),
            (2_100, 4_000, "मैं ये सब आपको क्यों बता रहा हूं".to_string()),
        ];
        assert_eq!(drop_overlapping_repeats(cues).len(), 2);
    }

    #[test]
    fn splits_at_sentence_boundaries_without_breaking_mid_phrase() {
        let segs = vec![TranscribedSegment {
            start_ms: 0,
            end_ms: 6000,
            text: "Hello world. How are you doing today?".to_string(),
            no_speech_prob: 0.0,
            words: vec![
                TranscribedWord { word: "Hello".into(), start_ms: 0, end_ms: 400 },
                TranscribedWord { word: "world.".into(), start_ms: 420, end_ms: 900 },
                TranscribedWord { word: "How".into(), start_ms: 1100, end_ms: 1400 },
                TranscribedWord { word: "are".into(), start_ms: 1420, end_ms: 1700 },
                TranscribedWord { word: "you".into(), start_ms: 1720, end_ms: 2000 },
                TranscribedWord { word: "doing".into(), start_ms: 2020, end_ms: 2400 },
                TranscribedWord { word: "today?".into(), start_ms: 2420, end_ms: 2900 },
            ],
        }];

        let cues = segment_transcript(&segs, SegmenterOptions::default());
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Hello world.");
        assert_eq!(cues[1].text, "How are you doing today?");
        assert!(cues[0].end_ms <= cues[1].start_ms);
    }

    #[test]
    fn wraps_long_lines_balanced() {
        let lines = wrap_lines(
            "This is a moderately long sentence that wraps nicely across two lines",
            42,
            2,
        );
        assert_eq!(lines.len(), 2);
        assert!((lines[0].len() as isize - lines[1].len() as isize).abs() < 15);
    }
}

