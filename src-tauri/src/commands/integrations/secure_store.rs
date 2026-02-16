use super::ProviderKey;
use keyring::{Entry, Error as KeyringError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

const SERVICE_NAME: &str = "autopilot.operations";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderToken {
    pub provider: ProviderKey,
    pub account_id: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub scopes: Vec<String>,
    pub expires_at: Option<String>,
}

fn provider_entry(provider: ProviderKey) -> Result<Entry, String> {
    Entry::new(SERVICE_NAME, provider.as_str())
        .map_err(|e| format!("Failed to create keychain entry: {e}"))
}

fn fallback_token_dir() -> Result<PathBuf, String> {
    let base = dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .ok_or_else(|| "Failed to resolve application data directory".to_string())?;
    Ok(base.join("autopilot").join("oauth-tokens"))
}

fn fallback_token_path(provider: ProviderKey) -> Result<PathBuf, String> {
    Ok(fallback_token_dir()?.join(format!("{}.json", provider.as_str())))
}

fn set_fallback_token(provider: ProviderKey, token: &ProviderToken) -> Result<(), String> {
    let dir = fallback_token_dir()?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to prepare fallback token directory: {e}"))?;
    let path = fallback_token_path(provider)?;
    let serialized = serde_json::to_string(token)
        .map_err(|e| format!("Failed to serialize fallback provider token: {e}"))?;
    fs::write(&path, serialized)
        .map_err(|e| format!("Failed to write fallback provider token: {e}"))
}

fn get_fallback_token(provider: ProviderKey) -> Result<Option<ProviderToken>, String> {
    let path = fallback_token_path(provider)?;
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let token = serde_json::from_str::<ProviderToken>(&raw)
                .map_err(|e| format!("Failed to parse fallback provider token: {e}"))?;
            Ok(Some(token))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Failed to read fallback provider token: {e}")),
    }
}

fn delete_fallback_token(provider: ProviderKey) -> Result<(), String> {
    let path = fallback_token_path(provider)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Failed to remove fallback provider token: {e}")),
    }
}

pub fn set_provider_token(provider: ProviderKey, token: &ProviderToken) -> Result<(), String> {
    let entry = provider_entry(provider)?;
    let serialized = serde_json::to_string(token)
        .map_err(|e| format!("Failed to serialize provider token: {e}"))?;
    let keyring_result = entry
        .set_password(&serialized)
        .map_err(|e| format!("Failed to store provider token in keychain: {e}"));

    match keyring_result {
        Ok(()) => Ok(()),
        Err(keyring_error) => set_fallback_token(provider, token).map_err(|fallback_error| {
            format!("{keyring_error}; fallback write also failed: {fallback_error}")
        }),
    }
}

pub fn get_provider_token(provider: ProviderKey) -> Result<Option<ProviderToken>, String> {
    let entry = provider_entry(provider)?;
    let raw = match entry.get_password() {
        Ok(value) => value,
        Err(KeyringError::NoEntry) => return get_fallback_token(provider),
        Err(e) => {
            if let Some(token) = get_fallback_token(provider)? {
                return Ok(Some(token));
            }
            return Err(format!("Failed to read provider token: {e}"));
        }
    };

    let token = serde_json::from_str::<ProviderToken>(&raw)
        .map_err(|e| format!("Failed to parse provider token from keychain: {e}"))?;
    Ok(Some(token))
}

pub fn delete_provider_token(provider: ProviderKey) -> Result<(), String> {
    let entry = provider_entry(provider)?;
    let keyring_result = match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(KeyringError::NoEntry) => Ok(()),
        Err(e) => Err(format!("Failed to clear provider token: {e}")),
    };

    let fallback_result = delete_fallback_token(provider);

    match (keyring_result, fallback_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(k), Ok(())) => Err(k),
        (Ok(()), Err(f)) => Err(f),
        (Err(k), Err(f)) => Err(format!("{k}; {f}")),
    }
}
