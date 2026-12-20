//! Hallucination filtering and n-gram repetition collapsing for Whisper output.

/// Common Whisper hallucination artifacts emitted on silence or background music.
const HALLUCINATION_EXACT: &[&str] = &[
    "thanks for watching",
    "thank you for watching",
    "thanks for watching!",
    "thank you for watching!",
    "please subscribe",
    "subscribe",
    "like and subscribe",
    "subtitles by the amara.org community",
    "amara.org",
    "transcribed by",
    "copyright",
    "music",
    "applause",
    "laughter",
    "silence",
    "♪",
    "♫",
    "...",
    "you",
    "thank you",
    "thank you.",
    "bye",
    "bye.",
    "देखने के लिए धन्यवाद",
    "सब्सक्राइब करें",
    "सदस्यता लें",
];

/// Returns `true` when `text` is pure non-speech markup or a known Whisper hallucination.
#[must_use]
pub fn is_hallucination_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }

    // Drop bracketed/parenthesized annotations like [Music], (applause), *sighs*.
    if (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('(') && trimmed.ends_with(')'))
        || (trimmed.starts_with('*') && trimmed.ends_with('*'))
    {
        return true;
    }

    // Drop strings containing only music notes, punctuation, or whitespace.
    let has_word_char = trimmed.chars().any(char::is_alphanumeric);
    if !has_word_char {
        return true;
    }

    let normalized = trimmed
        .to_ascii_lowercase()
        .trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | '-' | '♪' | '♫' | ' '))
        .to_string();

    if HALLUCINATION_EXACT.iter().any(|h| *h == normalized) {
        return true;
    }

    // Substring checks for common boilerplate.
    if normalized.contains("amara.org")
        || normalized.contains("subtitles by ")
        || normalized.contains("thanks for watching")
        || normalized.contains("thank you for watching")
        || normalized.contains("don't forget to subscribe")
        || normalized.contains("like, share, and subscribe")
    {
        return true;
    }

    false
}

/// Collapse repetitive n-gram loops (e.g., 3+ word phrases repeated more than twice in a row).
#[must_use]
pub fn collapse_ngram_repetitions(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 6 {
        return text.trim().to_string();
    }

    let mut out: Vec<&str> = Vec::with_capacity(words.len());
    let mut i = 0usize;

    while i < words.len() {
        let mut collapsed = false;
        // Check phrase lengths from 8 down to 2 words.
        let max_n = 8.min((words.len() - i) / 2);
        for n in (2..=max_n).rev() {
            let phrase = &words[i..i + n];
            let mut reps = 1usize;
            while i + (reps + 1) * n <= words.len() {
                let next = &words[i + reps * n..i + (reps + 1) * n];
                if phrases_eq_ignore_case(phrase, next) {
                    reps += 1;
                } else {
                    break;
                }
            }
            // Collapse when a 3+ word phrase repeats >= 2 times, or a 2-word phrase repeats >= 3 times.
            if (n >= 3 && reps >= 2) || (n == 2 && reps >= 3) {
                out.extend_from_slice(phrase);
                i += reps * n;
                collapsed = true;
                break;
            }
        }
        if !collapsed {
            // Collapse excessive single-word stuttering (> 3 identical consecutive words).
            let mut reps = 1usize;
            while i + reps < words.len() && words[i + reps].eq_ignore_ascii_case(words[i]) {
                reps += 1;
            }
            if reps > 3 {
                out.push(words[i]);
                i += reps;
            } else {
                out.push(words[i]);
                i += 1;
            }
        }
    }

    out.join(" ")
}

fn phrases_eq_ignore_case(a: &[&str], b: &[&str]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case(y.trim_matches(|c: char| !c.is_alphanumeric())))
}

/// Filter out segment-level repetition loops across consecutive segments.
#[must_use]
pub fn is_repeated_segment(prev_texts: &[String], candidate: &str) -> bool {
    let norm = normalize_for_dedup(candidate);
    if norm.len() < 4 {
        return false;
    }
    let recent_hits = prev_texts
        .iter()
        .rev()
        .take(4)
        .filter(|p| normalize_for_dedup(p) == norm)
        .count();
    recent_hits >= 2
}

fn normalize_for_dedup(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_known_music_and_outro_hallucinations() {
        assert!(is_hallucination_text("[Music]"));
        assert!(is_hallucination_text("♪ ♪"));
        assert!(is_hallucination_text("Thanks for watching!"));
        assert!(is_hallucination_text("Subtitles by the Amara.org community"));
        assert!(!is_hallucination_text("Today we learn Rust programming."));
    }

    #[test]
    fn collapses_phrase_repetition_loops() {
        let looping = "they are attracted to each other attracted to each other attracted to each other in life";
        let cleaned = collapse_ngram_repetitions(looping);
        assert_eq!(cleaned, "they are attracted to each other in life");
    }

    #[test]
    fn detects_repeated_consecutive_segments() {
        let prev = vec![
            "attracted to each other".to_string(),
            "attracted to each other".to_string(),
        ];
        assert!(is_repeated_segment(&prev, "Attracted to each other!"));
        assert!(!is_repeated_segment(&prev, "something completely different"));
    }
}

