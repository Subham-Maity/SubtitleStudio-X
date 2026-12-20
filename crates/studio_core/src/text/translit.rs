//! Text utilities: deterministic Devanagari -> Roman Hinglish transliteration fallback.

/// Transliterate Devanagari script into readable Roman Hinglish when no LLM is
/// configured or when an LLM transliteration call fails.
#[must_use]
pub fn devanagari_to_roman(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        // Nukta consonants (e.g., क़ ख़ ग़ ज़ ड़ ढ़ फ़).
        if next == Some('\u{093C}') {
            let mapped = match ch {
                'क' => "q",
                'ख' => "kh",
                'ग' => "gh",
                'ज' => "z",
                'ड' => "r",
                'ढ' => "rh",
                'फ' => "f",
                _ => "",
            };
            if !mapped.is_empty() {
                out.push_str(mapped);
                i += 2;
                let after = chars.get(i).copied();
                if let Some(m) = after.and_then(matra_str) {
                    out.push_str(m);
                    i += 1;
                } else if after == Some('\u{094D}') {
                    i += 1;
                } else if should_emit_inherent_a(chars.get(i).copied()) {
                    out.push('a');
                }
                continue;
            }
        }

        // Independent vowels.
        if let Some(v) = independent_vowel_str(ch) {
            out.push_str(v);
            i += 1;
            continue;
        }

        // Consonants with inherent 'a' handling.
        if let Some(c) = consonant_str(ch) {
            out.push_str(c);
            i += 1;
            if let Some(n) = chars.get(i).copied() {
                if n == '\u{094D}' {
                    // Virama (halant): suppress inherent 'a'.
                    i += 1;
                } else if let Some(m) = matra_str(n) {
                    out.push_str(m);
                    i += 1;
                } else if should_emit_inherent_a(Some(n)) {
                    out.push('a');
                }
            }
            continue;
        }

        // Standalone matras / signs.
        if let Some(m) = matra_str(ch) {
            out.push_str(m);
            i += 1;
            continue;
        }

        match ch {
            'ं' | 'ँ' => out.push('n'),
            'ः' => out.push('h'),
            '।'=> out.push('.'),
            '॥' => out.push('.'),
            '०' => out.push('0'),
            '१' => out.push('1'),
            '२' => out.push('2'),
            '३' => out.push('3'),
            '४' => out.push('4'),
            '५' => out.push('5'),
            '६' => out.push('6'),
            '७' => out.push('7'),
            '८' => out.push('8'),
            '९' => out.push('9'),
            '\u{093C}' | '\u{094D}' => {}
            other => out.push(other),
        }
        i += 1;
    }

    out
}

/// Returns `true` if `s` contains any Devanagari Unicode characters.
#[must_use]
pub fn contains_devanagari(s: &str) -> bool {
    s.chars().any(|c| ('\u{0900}'..='\u{097F}').contains(&c))
}

fn should_emit_inherent_a(next: Option<char>) -> bool {
    match next {
        None => false,
        Some(c) => {
            // Do not add trailing schwa before spaces, punctuation, or anusvara-final word endings.
            !c.is_whitespace()
                && !matches!(c, '.' | ',' | '?' | '!' | ';' | ':' | '।' | '॥' | '-' | ')' | ']')
        }
    }
}

fn independent_vowel_str(c: char) -> Option<&'static str> {
    Some(match c {
        'अ' => "a",
        'आ' => "aa",
        'इ' => "i",
        'ई' => "ee",
        'उ' => "u",
        'ऊ' => "oo",
        'ऋ' => "ri",
        'ए' => "e",
        'ऐ' => "ai",
        'ओ' => "o",
        'औ' => "au",
        _ => return None,
    })
}

fn consonant_str(c: char) -> Option<&'static str> {
    Some(match c {
        'क' => "k",
        'ख' => "kh",
        'ग' => "g",
        'घ' => "gh",
        'ङ' => "ng",
        'च' => "ch",
        'छ' => "chh",
        'ज' => "j",
        'झ' => "jh",
        'ञ' => "ny",
        'ट' => "t",
        'ठ' => "th",
        'ड' => "d",
        'ढ' => "dh",
        'ण' => "n",
        'त' => "t",
        'थ' => "th",
        'द' => "d",
        'ध' => "dh",
        'न' => "n",
        'प' => "p",
        'फ' => "ph",
        'ब' => "b",
        'भ' => "bh",
        'म' => "m",
        'य' => "y",
        'र' => "r",
        'ल' => "l",
        'ळ' => "l",
        'व' => "v",
        'श' => "sh",
        'ष' => "sh",
        'स' => "s",
        'ह' => "h",
        'क़' => "q",
        'ख़' => "kh",
        'ग़' => "gh",
        'ज़' => "z",
        'ड़' => "r",
        'ढ़' => "rh",
        'फ़' => "f",
        _ => return None,
    })
}

fn matra_str(c: char) -> Option<&'static str> {
    Some(match c {
        'ा' => "aa",
        'ि' => "i",
        'ी' => "ee",
        'ु' => "u",
        'ू' => "oo",
        'ृ' => "ri",
        'े' => "e",
        'ै' => "ai",
        'ो' => "o",
        'ौ' => "au",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transliterates_basic_hindi_to_roman() {
        let out = devanagari_to_roman("नमस्ते दोस्तों।");
        assert_eq!(out, "namaste doston.");
        assert!(contains_devanagari("नमस्ते"));
        assert!(!contains_devanagari("namaste"));
    }

    #[test]
    fn preserves_english_words_in_code_mixed_text() {
        let out = devanagari_to_roman("आज हम Rust सीखेंगे");
        assert!(out.contains("Rust"));
        assert!(!contains_devanagari(&out));
    }
}

