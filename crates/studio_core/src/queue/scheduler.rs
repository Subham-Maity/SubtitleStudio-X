//! Shared GPU inference scheduler coordinating project transcription and batch jobs.
//!
//! Ensures only one local Whisper inference runs on GPU at a time while exposing
//! a human-readable holder label so queued jobs show "Waiting for GPU (<holder>)"
//! instead of appearing frozen.

use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Guard releasing the GPU slot and clearing the active holder label on drop.
pub struct InferencePermit {
    _permit: OwnedSemaphorePermit,
    holder: Arc<Mutex<Option<String>>>,
}

impl Drop for InferencePermit {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.holder.lock() {
            *guard = None;
        }
    }
}

/// Coordinates single-worker GPU access across project and batch transcription pipelines.
#[derive(Clone)]
pub struct InferenceScheduler {
    semaphore: Arc<Semaphore>,
    holder: Arc<Mutex<Option<String>>>,
}

impl Default for InferenceScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl InferenceScheduler {
    #[must_use]
    pub fn new() -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(1)),
            holder: Arc::new(Mutex::new(None)),
        }
    }

    /// Return the label of the task currently holding the GPU, if any.
    #[must_use]
    pub fn current_holder(&self) -> Option<String> {
        self.holder.lock().ok().and_then(|g| g.clone())
    }

    /// Try to acquire the GPU slot immediately without waiting.
    #[must_use]
    pub fn try_acquire(&self, label: &str) -> Option<InferencePermit> {
        let permit = Arc::clone(&self.semaphore).try_acquire_owned().ok()?;
        if let Ok(mut guard) = self.holder.lock() {
            *guard = Some(label.to_string());
        }
        Some(InferencePermit {
            _permit: permit,
            holder: Arc::clone(&self.holder),
        })
    }

    /// Acquire the GPU slot asynchronously, invoking `on_wait` with the current holder if busy.
    pub async fn acquire<F>(&self, label: String, on_wait: F) -> InferencePermit
    where
        F: FnOnce(&str),
    {
        if let Some(permit) = self.try_acquire(&label) {
            return permit;
        }

        if let Some(current) = self.current_holder() {
            on_wait(&current);
        }

        // Wait for the semaphore permit.
        let permit = Arc::clone(&self.semaphore)
            .acquire_owned()
            .await
            .expect("inference scheduler semaphore closed");
        if let Ok(mut guard) = self.holder.lock() {
            *guard = Some(label);
        }
        InferencePermit {
            _permit: permit,
            holder: Arc::clone(&self.holder),
        }
    }
}

