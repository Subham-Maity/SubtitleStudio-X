//! SQLite persistence helpers for Extract & Translate jobs, items, segments,
//! translation cache, and app settings.

use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use crate::db::SqliteStudioRepository;
use crate::error::CoreError;
use crate::jobs::types::{
    Job, JobItem, JobItemStage, JobItemStatus, JobSegment, JobSettings, JobStatus,
};

/// Initial row tuple `(file_path, filename, safe_stem, size_bytes, trim_start_ms, trim_end_ms)`.
pub type InitialJobItemRow = (String, String, String, u64, Option<i64>, Option<i64>);

impl SqliteStudioRepository {
    /// Create Extract & Translate tables if they do not exist (idempotent migration).
    pub fn migrate_jobs_schema(&self) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                status TEXT NOT NULL DEFAULT 'queued',
                settings_json TEXT NOT NULL,
                merged_outputs_json TEXT NOT NULL DEFAULT '[]',
                error_message TEXT,
                elapsed_ms INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS job_items (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                item_order INTEGER NOT NULL,
                file_path TEXT NOT NULL,
                filename TEXT NOT NULL,
                safe_stem TEXT NOT NULL,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                speech_ms INTEGER NOT NULL DEFAULT 0,
                trim_start_ms INTEGER,
                trim_end_ms INTEGER,
                status TEXT NOT NULL DEFAULT 'queued',
                stage TEXT NOT NULL DEFAULT 'queued',
                stage_label TEXT NOT NULL DEFAULT 'Queued',
                progress_pct INTEGER NOT NULL DEFAULT 0,
                detected_language TEXT,
                lang_confidence REAL,
                model_used TEXT,
                translate_provider_used TEXT,
                skip_reason TEXT,
                error_message TEXT,
                retryable INTEGER NOT NULL DEFAULT 1,
                cue_count INTEGER NOT NULL DEFAULT 0,
                word_count INTEGER NOT NULL DEFAULT 0,
                output_files_json TEXT NOT NULL DEFAULT '[]',
                updated_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_job_items_job_order ON job_items(job_id, item_order);

            CREATE TABLE IF NOT EXISTS job_segments (
                id TEXT PRIMARY KEY,
                job_item_id TEXT NOT NULL REFERENCES job_items(id) ON DELETE CASCADE,
                seg_order INTEGER NOT NULL,
                start_ms INTEGER NOT NULL,
                end_ms INTEGER NOT NULL,
                orig_text TEXT NOT NULL,
                en_text TEXT,
                en_faithful_text TEXT,
                hinglish_text TEXT,
                no_speech_prob REAL NOT NULL DEFAULT 0.0
            );
            CREATE INDEX IF NOT EXISTS idx_job_segments_item_order ON job_segments(job_item_id, seg_order);

            CREATE TABLE IF NOT EXISTS translation_cache (
                cache_key TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                output_text TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    /// Create a new persisted job with its initial queued items.
    pub fn create_batch_job(
        &self,
        settings: &JobSettings,
        initial_items: &[InitialJobItemRow],
    ) -> Result<Job, CoreError> {
        let mut conn = self.lock_conn_pub()?;
        let tx = conn.transaction()?;
        let job_id = format!("job_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let settings_json = serde_json::to_string(settings)?;

        tx.execute(
            "INSERT INTO jobs (id, status, settings_json, merged_outputs_json, error_message, elapsed_ms, created_at, updated_at)
             VALUES (?1, 'queued', ?2, '[]', NULL, 0, ?3, ?3)",
            params![job_id, settings_json, now],
        )?;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO job_items (
                    id, job_id, item_order, file_path, filename, safe_stem, size_bytes,
                    trim_start_ms, trim_end_ms, status, stage, stage_label, progress_pct, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'queued', 'queued', 'Queued', 0, ?10)",
            )?;
            for (idx, (file_path, filename, safe_stem, size_bytes, trim_start, trim_end)) in
                initial_items.iter().enumerate()
            {
                let item_id = format!("jitem_{}", Uuid::new_v4().simple());
                stmt.execute(params![
                    item_id,
                    job_id,
                    idx as i32,
                    file_path,
                    filename,
                    safe_stem,
                    *size_bytes as i64,
                    trim_start,
                    trim_end,
                    now,
                ])?;
            }
        }
        tx.commit()?;
        drop(conn);
        self.get_batch_job(&job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("job {job_id}")))
    }

    /// List all persisted jobs (newest first, with items).
    pub fn list_batch_jobs(&self) -> Result<Vec<Job>, CoreError> {
        let ids: Vec<String> = {
            let conn = self.lock_conn_pub()?;
            let mut stmt =
                conn.prepare("SELECT id FROM jobs ORDER BY created_at DESC LIMIT 50")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(j) = self.get_batch_job(&id)? {
                out.push(j);
            }
        }
        Ok(out)
    }

    /// Fetch a single persisted job with all of its items and computed aggregates.
    pub fn get_batch_job(&self, job_id: &str) -> Result<Option<Job>, CoreError> {
        let conn = self.lock_conn_pub()?;
        let row_opt = conn
            .query_row(
                "SELECT id, status, settings_json, merged_outputs_json, error_message, elapsed_ms, created_at, updated_at
                 FROM jobs WHERE id = ?1",
                params![job_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()?;

        let Some((id, status_s, settings_json, merged_json, error_message, elapsed_ms, created_at, updated_at)) = row_opt else {
            return Ok(None);
        };

        let settings: JobSettings = serde_json::from_str(&settings_json).unwrap_or_default();
        let merged_outputs: Vec<String> = serde_json::from_str(&merged_json).unwrap_or_default();

        let mut stmt = conn.prepare(
            "SELECT id, job_id, item_order, file_path, filename, safe_stem, size_bytes,
                    duration_ms, speech_ms, trim_start_ms, trim_end_ms, status, stage, stage_label,
                    progress_pct, detected_language, lang_confidence, model_used,
                    translate_provider_used, skip_reason, error_message, retryable,
                    cue_count, word_count, output_files_json, updated_at
             FROM job_items WHERE job_id = ?1 ORDER BY item_order ASC",
        )?;
        let items: Vec<JobItem> = stmt
            .query_map(params![job_id], |row| {
                let outputs_json: String = row.get(24)?;
                Ok(JobItem {
                    id: row.get(0)?,
                    job_id: row.get(1)?,
                    item_order: row.get(2)?,
                    file_path: row.get(3)?,
                    filename: row.get(4)?,
                    safe_stem: row.get(5)?,
                    size_bytes: row.get::<_, i64>(6)?.max(0) as u64,
                    duration_ms: row.get(7)?,
                    speech_ms: row.get(8)?,
                    trim_start_ms: row.get(9)?,
                    trim_end_ms: row.get(10)?,
                    status: JobItemStatus::from_db(&row.get::<_, String>(11)?),
                    stage: JobItemStage::from_db(&row.get::<_, String>(12)?),
                    stage_label: row.get(13)?,
                    progress_pct: row.get::<_, i64>(14)?.clamp(0, 100) as u8,
                    detected_language: row.get(15)?,
                    lang_confidence: row.get(16)?,
                    model_used: row.get(17)?,
                    translate_provider_used: row.get(18)?,
                    skip_reason: row.get(19)?,
                    error_message: row.get(20)?,
                    retryable: row.get::<_, i32>(21)? != 0,
                    cue_count: row.get::<_, i64>(22)?.max(0) as usize,
                    word_count: row.get::<_, i64>(23)?.max(0) as usize,
                    eta_ms: None,
                    output_files: serde_json::from_str(&outputs_json).unwrap_or_default(),
                    updated_at: row.get(25)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let total_items = items.len();
        let done_count = items
            .iter()
            .filter(|i| i.status == JobItemStatus::Done)
            .count();
        let skipped_count = items
            .iter()
            .filter(|i| i.status == JobItemStatus::Skipped)
            .count();
        let failed_count = items
            .iter()
            .filter(|i| i.status == JobItemStatus::Failed)
            .count();
        let overall_pct = if total_items == 0 {
            0
        } else {
            let sum: u32 = items
                .iter()
                .map(|i| match i.status {
                    JobItemStatus::Done | JobItemStatus::Skipped | JobItemStatus::Failed => 100,
                    _ => u32::from(i.progress_pct),
                })
                .sum();
            (sum / total_items as u32).min(100) as u8
        };

        Ok(Some(Job {
            id,
            status: JobStatus::from_db(&status_s),
            settings,
            total_items,
            done_count,
            skipped_count,
            failed_count,
            overall_pct,
            elapsed_ms: elapsed_ms.max(0) as u64,
            eta_ms: None,
            error_message,
            created_at,
            updated_at,
            items,
            merged_outputs,
        }))
    }

    pub fn update_batch_job_status(
        &self,
        job_id: &str,
        status: JobStatus,
        elapsed_ms: u64,
        merged_outputs: Option<&[String]>,
        error_message: Option<&str>,
    ) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        let now = Utc::now().to_rfc3339();
        if let Some(outputs) = merged_outputs {
            let json = serde_json::to_string(outputs)?;
            conn.execute(
                "UPDATE jobs SET status = ?1, elapsed_ms = ?2, merged_outputs_json = ?3, error_message = ?4, updated_at = ?5 WHERE id = ?6",
                params![status.as_str(), elapsed_ms as i64, json, error_message, now, job_id],
            )?;
        } else {
            conn.execute(
                "UPDATE jobs SET status = ?1, elapsed_ms = ?2, error_message = ?3, updated_at = ?4 WHERE id = ?5",
                params![status.as_str(), elapsed_ms as i64, error_message, now, job_id],
            )?;
        }
        Ok(())
    }

    pub fn update_job_item(&self, item: &JobItem) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        let now = Utc::now().to_rfc3339();
        let outputs_json = serde_json::to_string(&item.output_files)?;
        conn.execute(
            "UPDATE job_items SET
                duration_ms = ?1, speech_ms = ?2, status = ?3, stage = ?4, stage_label = ?5,
                progress_pct = ?6, detected_language = ?7, lang_confidence = ?8,
                model_used = ?9, translate_provider_used = ?10, skip_reason = ?11,
                error_message = ?12, retryable = ?13, cue_count = ?14, word_count = ?15,
                output_files_json = ?16, updated_at = ?17
             WHERE id = ?18",
            params![
                item.duration_ms,
                item.speech_ms,
                item.status.as_str(),
                item.stage.as_str(),
                item.stage_label,
                i32::from(item.progress_pct),
                item.detected_language,
                item.lang_confidence,
                item.model_used,
                item.translate_provider_used,
                item.skip_reason,
                item.error_message,
                i32::from(item.retryable),
                item.cue_count as i64,
                item.word_count as i64,
                outputs_json,
                now,
                item.id,
            ],
        )?;
        Ok(())
    }

    pub fn reset_interrupted_jobs_on_startup(&self) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE jobs SET status = 'paused', updated_at = ?1 WHERE status = 'running'",
            params![now],
        )?;
        conn.execute(
            "UPDATE job_items SET status = 'queued', stage = 'queued', stage_label = 'Queued (resumed)', progress_pct = 0, updated_at = ?1 WHERE status = 'running'",
            params![now],
        )?;
        Ok(())
    }

    pub fn delete_batch_job(&self, job_id: &str) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        conn.execute("DELETE FROM jobs WHERE id = ?1", params![job_id])?;
        Ok(())
    }

    pub fn remove_job_item(&self, item_id: &str) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        conn.execute("DELETE FROM job_items WHERE id = ?1", params![item_id])?;
        Ok(())
    }

    pub fn reset_job_item_for_retry(&self, item_id: &str) -> Result<Option<String>, CoreError> {
        let conn = self.lock_conn_pub()?;
        let job_id: Option<String> = conn
            .query_row(
                "SELECT job_id FROM job_items WHERE id = ?1",
                params![item_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(ref jid) = job_id {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "UPDATE job_items SET status = 'queued', stage = 'queued', stage_label = 'Queued', progress_pct = 0, error_message = NULL, skip_reason = NULL, updated_at = ?1 WHERE id = ?2",
                params![now, item_id],
            )?;
            conn.execute(
                "UPDATE jobs SET status = 'queued', updated_at = ?1 WHERE id = ?2",
                params![now, jid],
            )?;
        }
        Ok(job_id)
    }

    /// Replace all segments for a job item (used after ASR+translate or re-save from preview drawer).
    pub fn replace_job_segments(
        &self,
        job_item_id: &str,
        segments: &[JobSegment],
    ) -> Result<(), CoreError> {
        let mut conn = self.lock_conn_pub()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM job_segments WHERE job_item_id = ?1",
            params![job_item_id],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO job_segments (
                    id, job_item_id, seg_order, start_ms, end_ms,
                    orig_text, en_text, en_faithful_text, hinglish_text, no_speech_prob
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for (idx, s) in segments.iter().enumerate() {
                let id = if s.id.is_empty() {
                    format!("jseg_{}", Uuid::new_v4().simple())
                } else {
                    s.id.clone()
                };
                stmt.execute(params![
                    id,
                    job_item_id,
                    idx as i32,
                    s.start_ms,
                    s.end_ms,
                    s.orig_text,
                    s.en_text,
                    s.en_faithful_text,
                    s.hinglish_text,
                    s.no_speech_prob,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Read all segments for a job item ordered by `seg_order`.
    pub fn get_job_segments(&self, job_item_id: &str) -> Result<Vec<JobSegment>, CoreError> {
        let conn = self.lock_conn_pub()?;
        let mut stmt = conn.prepare(
            "SELECT id, job_item_id, seg_order, start_ms, end_ms, orig_text, en_text, en_faithful_text, hinglish_text, no_speech_prob
             FROM job_segments WHERE job_item_id = ?1 ORDER BY seg_order ASC",
        )?;
        let rows = stmt.query_map(params![job_item_id], |row| {
            Ok(JobSegment {
                id: row.get(0)?,
                job_item_id: row.get(1)?,
                seg_order: row.get(2)?,
                start_ms: row.get(3)?,
                end_ms: row.get(4)?,
                orig_text: row.get(5)?,
                en_text: row.get(6)?,
                en_faithful_text: row.get(7)?,
                hinglish_text: row.get(8)?,
                no_speech_prob: row.get(9)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Update a single segment's text for inline preview editing.
    pub fn update_job_segment_text(
        &self,
        segment_id: &str,
        track: &str,
        new_text: &str,
    ) -> Result<Option<String>, CoreError> {
        let conn = self.lock_conn_pub()?;
        let item_id: Option<String> = conn
            .query_row(
                "SELECT job_item_id FROM job_segments WHERE id = ?1",
                params![segment_id],
                |r| r.get(0),
            )
            .optional()?;
        if item_id.is_none() {
            return Ok(None);
        }
        let sql = match track {
            "en" => "UPDATE job_segments SET en_text = ?1 WHERE id = ?2",
            "en-faithful" => "UPDATE job_segments SET en_faithful_text = ?1 WHERE id = ?2",
            "hi-roman" => "UPDATE job_segments SET hinglish_text = ?1 WHERE id = ?2",
            _ => "UPDATE job_segments SET orig_text = ?1 WHERE id = ?2",
        };
        conn.execute(sql, params![new_text, segment_id])?;
        Ok(item_id)
    }

    /// Lookup cached translation output by SHA-256 key.
    pub fn get_cached_translation(&self, cache_key: &str) -> Result<Option<String>, CoreError> {
        let conn = self.lock_conn_pub()?;
        conn.query_row(
            "SELECT output_text FROM translation_cache WHERE cache_key = ?1",
            params![cache_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(CoreError::from)
    }

    /// Persist a translation result into the content-hash cache.
    pub fn put_cached_translation(
        &self,
        cache_key: &str,
        provider: &str,
        model: &str,
        output_text: &str,
    ) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO translation_cache (cache_key, provider, model, output_text, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(cache_key) DO UPDATE SET output_text = excluded.output_text, created_at = excluded.created_at",
            params![cache_key, provider, model, output_text, now],
        )?;
        Ok(())
    }

    /// Read a persisted JSON setting by key.
    pub fn get_setting_json(&self, key: &str) -> Result<Option<String>, CoreError> {
        let conn = self.lock_conn_pub()?;
        conn.query_row(
            "SELECT value_json FROM app_settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(CoreError::from)
    }

    /// Persist a JSON setting by key.
    pub fn set_setting_json(&self, key: &str, value_json: &str) -> Result<(), CoreError> {
        let conn = self.lock_conn_pub()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, value_json, now],
        )?;
        Ok(())
    }
}

