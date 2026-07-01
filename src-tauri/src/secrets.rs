//! API-key storage in the OS keychain (Windows Credential Manager / macOS
//! Keychain / libsecret). Keys are NEVER written to disk in plaintext and
//! NEVER logged.

use crate::error::{AppError, AppResult};
use keyring::Entry;

const SERVICE: &str = "app.attest.desktop";
const ACCOUNT: &str = "llm_api_key";

fn entry() -> AppResult<Entry> {
    Entry::new(SERVICE, ACCOUNT).map_err(AppError::from)
}

pub fn get_api_key() -> AppResult<String> {
    match entry()?.get_password() {
        Ok(k) => Ok(k),
        Err(keyring::Error::NoEntry) => Err(AppError::NoApiKey),
        Err(e) => Err(AppError::Keychain(e.to_string())),
    }
}

pub fn has_api_key() -> bool {
    entry()
        .and_then(|e| e.get_password().map_err(AppError::from))
        .is_ok()
}

pub fn set_api_key(key: &str) -> AppResult<()> {
    let key = key.trim();
    if key.is_empty() {
        return Err(AppError::Other("API key cannot be empty.".into()));
    }
    entry()?.set_password(key).map_err(AppError::from)
}

pub fn delete_api_key() -> AppResult<()> {
    match entry()?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(AppError::Keychain(e.to_string())),
    }
}
