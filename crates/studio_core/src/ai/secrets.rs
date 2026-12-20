//! OS credential store wrapper (`keyring`) and secret redaction utilities.
//!
//! API keys are stored exclusively in the operating system credential store
//! (Windows Credential Manager / macOS Keychain / Linux Secret Service) — never
//! in SQLite, localStorage, manifests, logs, or exports.

use keyring::Entry;
use serde::Serialize;

use crate::error::CoreError;

const SERVICE_NAME: &str = "SubtitleStudioX";

/// Non-secret key status exposed to the frontend (never includes the actual key).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStatus {
    pub configured: bool,
    pub last4: Option<String>,
    pub store_label: String,
}

/// Human-readable label for the current platform's OS credential store.
#[must_use]
pub fn secret_store_label() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Windows Credential Manager"
    }
    #[cfg(target_os = "macos")]
    {
        "macOS Keychain"
    }
    #[cfg(target_os = "linux")]
    {
        "Secret Service (Keyring)"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        "OS Credential Store"
    }
}

fn entry_for(provider: &str) -> Result<Entry, CoreError> {
    let clean = provider.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return Err(CoreError::InvalidInput("provider id cannot be empty".to_string()));
    }
    Entry::new(SERVICE_NAME, &format!("api_key:{clean}"))
        .map_err(|e| CoreError::Provider(format!("credential store error: {e}")))
}

/// Save an API key in the OS credential store.
pub fn save_api_key(provider: &str, key: &str) -> Result<(), CoreError> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput("API key cannot be empty".to_string()));
    }
    let entry = entry_for(provider)?;
    entry
        .set_password(trimmed)
        .map_err(|e| CoreError::Provider(format!("failed to save API key: {e}")))
}

/// Read an API key strictly inside Rust (never return this across IPC).
#[must_use]
pub fn get_api_key(provider: &str) -> Option<String> {
    let entry = entry_for(provider).ok()?;
    entry.get_password().ok().filter(|s| !s.trim().is_empty())
}

/// Delete an API key from the OS credential store.
pub fn delete_api_key(provider: &str) -> Result<(), CoreError> {
    let entry = entry_for(provider)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(CoreError::Provider(format!("failed to remove API key: {e}"))),
    }
}

/// Return safe metadata (`configured`, `last4`) without leaking the secret.
#[must_use]
pub fn key_status(provider: &str) -> KeyStatus {
    match get_api_key(provider) {
        Some(secret) => {
            let chars: Vec<char> = secret.chars().collect();
            let last4 = if chars.len() >= 4 {
                chars[chars.len() - 4..].iter().collect()
            } else {
                "****".to_string()
            };
            KeyStatus {
                configured: true,
                last4: Some(last4),
                store_label: secret_store_label().to_string(),
            }
        }
        None => KeyStatus {
            configured: false,
            last4: None,
            store_label: secret_store_label().to_string(),
        },
    }
}

/// Scrub authorization headers, bearer tokens, and `key=` query parameters from error/log strings.
#[must_use]
pub fn redact_secrets(raw: &str) -> String {
    let mut out = raw.to_string();
    for marker in ["key=", "api_key=", "apikey=", "Bearer ", "x-api-key:"] {
        let mut start_search = 0usize;
        while let Some(rel) = out[start_search..].find(marker) {
            let val_start = start_search + rel + marker.len();
            let val_end = out[val_start..]
                .find(|c: char| matches!(c, '&' | ' ' | '"' | '\'' | '\n' | '\r' | ','))
                .map(|o| val_start + o)
                .unwrap_or(out.len());
            if val_end > val_start {
                out.replace_range(val_start..val_end, "[REDACTED]");
                start_search = val_start + "[REDACTED]".len();
            } else {
                start_search = val_start;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_api_keys_and_bearer_tokens() {
        let leaked = "GET https://example.com?key=AIzaSySecret12345&foo=1 Authorization: Bearer sk-abcdef123456";
        let safe = redact_secrets(leaked);
        assert!(!safe.contains("AIzaSySecret12345"));
        assert!(!safe.contains("sk-abcdef123456"));
        assert!(safe.contains("[REDACTED]"));
    }
}

