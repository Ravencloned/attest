//! Persist non-secret settings as JSON in the app config directory.

use crate::error::{AppError, AppResult};
use crate::model::Settings;
use std::path::{Path, PathBuf};

fn settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

pub fn load(config_dir: &Path) -> Settings {
    let path = settings_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        // Missing/corrupt file -> defaults. Never fail startup over settings.
        Err(_) => Settings::default(),
    }
}

pub fn save(config_dir: &Path, settings: &Settings) -> AppResult<()> {
    std::fs::create_dir_all(config_dir)
        .map_err(|e| AppError::Settings(e.to_string()))?;
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| AppError::Settings(e.to_string()))?;
    std::fs::write(settings_path(config_dir), json)
        .map_err(|e| AppError::Settings(e.to_string()))?;
    Ok(())
}
