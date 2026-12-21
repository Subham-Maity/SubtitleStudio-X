//! Token-efficient JSON batch translation & transliteration protocol with
//! strict id validation, partial retry, fallback chain, and SHA-256 SQLite cache.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ai::providers::{call_text_provider, strip_json_fence};
use crate::db::SqliteStudioRepository;
use crate::error::CoreError;
use crate::jobs::types::TranslationStyle;
use crate::text::devanagari_to_roman;

/// Maximum segments per LLM batch request.
pub const MAX_BATCH_SEGMENTS: usize = 40;
/// Approximate character budget (~1,500 tokens) per LLM batch request.
pub const MAX_BATCH_CHARS: usize = 5_500;

/// Single text segment sent for translation or transliteration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchTextItem {
    pub i: usize,
    pub t: String,
}

/// Validated translation output row.
#[derive(Debug, Clone, Deserialize)]
struct TranslatedItem {
    i: usize,
    #[serde(alias = "text", alias = "out", alias = "hi_roman")]
    en: String,
}

/// Target mode for a text translation batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTask {
    EnSimple,
    EnFaithful,
    HinglishRoman,
}

/// Options controlling a batch translation run.
#[derive(Debug, Clone)]
pub struct TranslateBatchOptions {
    pub provider: String,
    pub model: String,
    pub fallback_provider: Option<String>,
    pub fallback_model: Option<String>,
    pub custom_base_url: Option<String>,
    pub style: TranslationStyle,
    pub keep_english_words: bool,
    pub glossary: String,
    pub use_cache: bool,
    pub task: TextTask,
    pub concurrency: usize,
}

/// Compute SHA-256 cache key over `(provider, model, task, prompt_hash, source_text)`.
#[must_use]
pub fn compute_cache_key(provider: &str, model: &str, task: TextTask, prompt_sig: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(provider.as_bytes());
    hasher.update(b"|");
    hasher.update(model.as_bytes());
    hasher.update(b"|");
    hasher.update(format!("{task:?}").as_bytes());
    hasher.update(b"|");
    hasher.update(prompt_sig.as_bytes());
    hasher.update(b"|");
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Build the compact cached system prompt for the requested task.
#[must_use]
pub fn build_system_prompt(opts: &TranslateBatchOptions) -> String {
    let task_desc = match opts.task {
        TextTask::EnSimple => {
            "Translate each segment into clear, simple, natural English using plain words and complete sentences."
        }
        TextTask::EnFaithful => {
            "Translate each segment faithfully into accurate English preserving tone, nuance, and meaning."
        }
        TextTask::HinglishRoman => {
            "Convert each segment into readable Hinglish written strictly in Roman (Latin) script (e.g. 'Namaste dosto, aaj hum baat karenge'). Do NOT translate Hindi words to English."
        }
    };
    let style_note = match opts.style {
        TranslationStyle::Simple => "Style: simple and concise.",
        TranslationStyle::Natural => "Style: natural conversational flow.",
        TranslationStyle::Literal => "Style: stay close to the original phrasing.",
    };
    let keep_en = if opts.keep_english_words {
        "Keep existing English loanwords and technical terms as-is."
    } else {
        ""
    };
    let glossary_note = if opts.glossary.trim().is_empty() {
        String::new()
    } else {
        format!("Glossary / proper nouns (preserve exactly): {}", opts.glossary.trim())
    };

    format!(
        "{task_desc} {style_note} {keep_en} {glossary_note}\n\
         Input is a JSON array of {{\"i\": <id>, \"t\": \"<text>\"}}. \
         You may also receive read-only \"context\" lines for coherence — do NOT translate or return context lines. \
         Each item is one subtitle line: translate ONLY the words of that item into its own output. \
         Never move, merge, split or borrow meaning between ids, even when an item is a short fragment; \
         a fragment gets a short fragment translation. Do not add facts that are not in the item. \
         Return ONLY a valid JSON array of the exact same count and ids: [{{\"i\": <id>, \"en\": \"<output>\"}}]."
    )
}

/// Parse & validate an LLM JSON array response, returning `(id -> text)` map for expected ids.
pub fn parse_and_validate_batch_response(
    raw: &str,
    expected_ids: &[usize],
) -> Result<HashMap<usize, String>, CoreError> {
    let cleaned = strip_json_fence(raw);
    let parsed: Vec<TranslatedItem> = serde_json::from_str(cleaned)
        .map_err(|e| CoreError::Provider(format!("translation JSON parse error: {e}")))?;

    let mut out = HashMap::with_capacity(parsed.len());
    for item in parsed {
        if expected_ids.contains(&item.i) && !item.en.trim().is_empty() {
            out.insert(item.i, item.en.trim().to_string());
        }
    }
    Ok(out)
}

/// Translate/transliterate a full list of texts with caching, batching, partial retry,
/// fallback provider, and progress callback `(done_batches, total_batches)`.
/// Returns `(outputs, provider_label_used)`.
pub async fn translate_segments<F>(
    repo: &Arc<SqliteStudioRepository>,
    texts: &[String],
    opts: &TranslateBatchOptions,
    on_chunk: F,
) -> Result<(Vec<String>, String), CoreError>
where
    F: Fn(usize, usize) + Send + Sync + 'static,
{
    if texts.is_empty() {
        return Ok((Vec::new(), opts.provider.clone()));
    }

    // Fast path: local rule-based transliterator.
    if opts.provider == "local_translit" {
        let results = match opts.task {
            TextTask::HinglishRoman => texts.iter().map(|t| devanagari_to_roman(t)).collect(),
            // Rule-based cannot translate Hindi -> English; return originals transparently.
            TextTask::EnSimple | TextTask::EnFaithful => texts.to_vec(),
        };
        on_chunk(1, 1);
        return Ok((results, "local_translit".to_string()));
    }

    let system_prompt = build_system_prompt(opts);
    let prompt_sig = {
        let mut h = Sha256::new();
        h.update(system_prompt.as_bytes());
        format!("{:x}", h.finalize())[..12].to_string()
    };

    let mut outputs: Vec<Option<String>> = vec![None; texts.len()];
    let mut uncached: Vec<BatchTextItem> = Vec::new();

    for (idx, t) in texts.iter().enumerate() {
        let trimmed = t.trim();
        if trimmed.is_empty() {
            outputs[idx] = Some(String::new());
            continue;
        }
        if opts.use_cache {
            let key = compute_cache_key(&opts.provider, &opts.model, opts.task, &prompt_sig, trimmed);
            if let Ok(Some(hit)) = repo.get_cached_translation(&key) {
                outputs[idx] = Some(hit);
                continue;
            }
        }
        uncached.push(BatchTextItem {
            i: idx,
            t: trimmed.to_string(),
        });
    }

    if uncached.is_empty() {
        on_chunk(1, 1);
        return Ok((
            outputs.into_iter().map(|o| o.unwrap_or_default()).collect(),
            format!("{} (cache)", opts.provider),
        ));
    }

    // Partition into batches of <= MAX_BATCH_SEGMENTS or <= MAX_BATCH_CHARS.
    let mut batches: Vec<Vec<BatchTextItem>> = Vec::new();
    let mut current: Vec<BatchTextItem> = Vec::new();
    let mut current_chars = 0usize;

    for item in uncached {
        let len = item.t.chars().count();
        if !current.is_empty()
            && (current.len() >= MAX_BATCH_SEGMENTS || current_chars + len > MAX_BATCH_CHARS)
        {
            batches.push(current);
            current = Vec::new();
            current_chars = 0;
        }
        current_chars += len;
        current.push(item);
    }
    if !current.is_empty() {
        batches.push(current);
    }

    let total_batches = batches.len();
    let mut used_provider = format!("{}:{}", opts.provider, opts.model);
    let mut done_batches = 0usize;

    let concurrency = opts.concurrency.clamp(1, 6);
    let sem = Arc::new(tokio::sync::Semaphore::new(concurrency));
    let mut handles = Vec::with_capacity(batches.len());

    for batch in batches {
        let sem_c = Arc::clone(&sem);
        let sys = system_prompt.clone();
        let p = opts.provider.clone();
        let m = opts.model.clone();
        let fb_p = opts.fallback_provider.clone();
        let fb_m = opts.fallback_model.clone();
        let custom_url = opts.custom_base_url.clone();
        let texts_ref: Vec<String> = batch
            .first()
            .map(|first| {
                let start = first.i.saturating_sub(2);
                texts[start..first.i].to_vec()
            })
            .unwrap_or_default();

        handles.push(tokio::spawn(async move {
            let _permit = sem_c.acquire().await.ok();
            let result = execute_single_batch(
                &p,
                &m,
                fb_p.as_deref(),
                fb_m.as_deref(),
                custom_url.as_deref(),
                &sys,
                &texts_ref,
                &batch,
            )
            .await;
            (batch, result)
        }));
    }

    for handle in handles {
        let Ok((batch, res)) = handle.await else {
            continue;
        };
        done_batches += 1;
        on_chunk(done_batches, total_batches);

        match res {
            Ok((map, provider_tag)) => {
                used_provider = provider_tag;
                for item in batch {
                    if let Some(translated) = map.get(&item.i) {
                        if opts.use_cache {
                            let key = compute_cache_key(
                                &opts.provider,
                                &opts.model,
                                opts.task,
                                &prompt_sig,
                                &item.t,
                            );
                            let _ = repo.put_cached_translation(
                                &key,
                                &opts.provider,
                                &opts.model,
                                translated,
                            );
                        }
                        outputs[item.i] = Some(translated.clone());
                    }
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "translation batch failed, applying fallback");
                used_provider = match opts.task {
                    TextTask::HinglishRoman => "local_translit (fallback)".to_string(),
                    _ => format!("{}:{} (partial)", opts.provider, opts.model),
                };
            }
        }
    }

    // Fill any still-missing entries transparently (rule-based for Hinglish, original otherwise).
    let final_outputs: Vec<String> = outputs
        .into_iter()
        .enumerate()
        .map(|(idx, opt)| {
            opt.unwrap_or_else(|| match opts.task {
                TextTask::HinglishRoman => devanagari_to_roman(&texts[idx]),
                TextTask::EnSimple | TextTask::EnFaithful => texts[idx].clone(),
            })
        })
        .collect();

    Ok((final_outputs, used_provider))
}

#[allow(clippy::too_many_arguments)]
async fn execute_single_batch(
    provider: &str,
    model: &str,
    fallback_provider: Option<&str>,
    fallback_model: Option<&str>,
    custom_base_url: Option<&str>,
    system_prompt: &str,
    prev_context: &[String],
    batch: &[BatchTextItem],
) -> Result<(HashMap<usize, String>, String), CoreError> {
    let expected_ids: Vec<usize> = batch.iter().map(|b| b.i).collect();
    let user_payload = serde_json::json!({
        "context": prev_context,
        "segments": batch,
    })
    .to_string();

    // Primary attempt.
    let mut collected = HashMap::new();
    let mut tag = format!("{provider}:{model}");

    match call_text_provider(provider, model, system_prompt, &user_payload, custom_base_url).await {
        Ok(raw) => {
            if let Ok(parsed) = parse_and_validate_batch_response(&raw, &expected_ids) {
                collected.extend(parsed);
            }
        }
        Err(err) => {
            tracing::warn!(provider, model, error = %err, "primary text provider failed");
        }
    }

    // Partial retry for any missing ids.
    let missing: Vec<BatchTextItem> = batch
        .iter()
        .filter(|b| !collected.contains_key(&b.i))
        .cloned()
        .collect();

    if !missing.is_empty() {
        let missing_ids: Vec<usize> = missing.iter().map(|b| b.i).collect();
        let retry_payload = serde_json::json!({ "segments": missing }).to_string();

        if let Ok(raw) =
            call_text_provider(provider, model, system_prompt, &retry_payload, custom_base_url)
                .await
            && let Ok(parsed) = parse_and_validate_batch_response(&raw, &missing_ids)
        {
            collected.extend(parsed);
        }
    }

    // Secondary fallback provider if still missing items.
    let still_missing: Vec<BatchTextItem> = batch
        .iter()
        .filter(|b| !collected.contains_key(&b.i))
        .cloned()
        .collect();

    if !still_missing.is_empty()
        && let Some(fb_p) = fallback_provider.filter(|s| !s.trim().is_empty())
    {
        let fb_m = fallback_model.unwrap_or("default");
        let fb_ids: Vec<usize> = still_missing.iter().map(|b| b.i).collect();
        let fb_payload = serde_json::json!({ "segments": still_missing }).to_string();
        if let Ok(raw) =
            call_text_provider(fb_p, fb_m, system_prompt, &fb_payload, custom_base_url).await
            && let Ok(parsed) = parse_and_validate_batch_response(&raw, &fb_ids)
        {
            collected.extend(parsed);
            tag = format!("{fb_p}:{fb_m} (fallback)");
        }
    }

    if collected.is_empty() {
        return Err(CoreError::Provider(
            "no valid translation items returned".to_string(),
        ));
    }
    Ok((collected, tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_filters_json_batch_ids() {
        let raw = "```json\n[{\"i\":0,\"en\":\"Hello\"},{\"i\":99,\"en\":\"Bogus\"},{\"i\":1,\"en\":\"World\"}]\n```";
        let map = parse_and_validate_batch_response(raw, &[0, 1]).expect("valid json");
        assert_eq!(map.get(&0).map(String::as_str), Some("Hello"));
        assert_eq!(map.get(&1).map(String::as_str), Some("World"));
        assert!(!map.contains_key(&99));
    }

    #[test]
    fn cache_key_changes_with_model_or_text() {
        let a = compute_cache_key("gemini", "flash-lite", TextTask::EnSimple, "p1", "नमस्ते");
        let b = compute_cache_key("gemini", "flash", TextTask::EnSimple, "p1", "नमस्ते");
        let c = compute_cache_key("gemini", "flash-lite", TextTask::EnSimple, "p1", "धन्यवाद");
        assert_ne!(a, b);
        assert_ne!(a, c);
    }
}

