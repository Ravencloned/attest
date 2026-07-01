//! Shared application state, managed by Tauri and injected into commands.

use crate::model::Settings;
use crate::platform::FocusHandle;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::Mutex;
use std::time::Instant;

pub struct AppState {
    pub settings: Mutex<Settings>,
    /// The window focused before the popup opened (for insert-at-cursor).
    pub original_focus: Mutex<Option<FocusHandle>>,
    /// Last time the popup was shown, to debounce hotkey key-repeat.
    pub last_shown: Mutex<Option<Instant>>,
    /// Id of the generation the popup currently cares about. A streaming
    /// request whose id no longer matches aborts instead of wasting the
    /// connection (and its chunks are dropped by the frontend). 0 = none.
    pub current_gen: AtomicU64,
    pub http: reqwest::Client,
    pub config_dir: PathBuf,
}

impl AppState {
    pub fn new(settings: Settings, config_dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_default();
        Self {
            settings: Mutex::new(settings),
            original_focus: Mutex::new(None),
            last_shown: Mutex::new(None),
            current_gen: AtomicU64::new(0),
            http,
            config_dir,
        }
    }

    pub fn resolved_timezone(&self) -> String {
        let tz = self.settings.lock().unwrap().timezone.clone();
        if !tz.trim().is_empty() {
            return tz;
        }
        iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string())
    }
}
