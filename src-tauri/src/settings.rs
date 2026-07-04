//! Persist non-secret settings as JSON in the app config directory.

use crate::error::{AppError, AppResult};
use crate::model::Settings;
use std::path::{Path, PathBuf};
use tauri_plugin_log::log;

fn settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

/// Load settings, falling back to defaults if the file is missing or corrupt.
/// A corrupt file is logged but deliberately NOT overwritten here — the user
/// may want to recover it; it only gets replaced on the next explicit save.
pub fn load(config_dir: &Path) -> Settings {
    let path = settings_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(settings) => settings,
            Err(e) => {
                log::error!(
                    "settings file {} is corrupt ({e}); continuing with defaults \
                     (file left untouched until the next explicit save)",
                    path.display()
                );
                Settings::default()
            }
        },
        // Missing file -> defaults. Never fail startup over settings.
        Err(_) => Settings::default(),
    }
}

/// Save atomically: write + fsync a tmp file in the SAME directory (rename
/// across filesystems isn't atomic), then rename over settings.json — a crash
/// mid-write can never leave a truncated/corrupt settings file behind. The
/// fsync ensures the tmp file's CONTENT hits disk before the rename does;
/// durability of the rename itself is best-effort (we don't fsync the
/// directory), which is proportionate for a settings file.
pub fn save(config_dir: &Path, settings: &Settings) -> AppResult<()> {
    std::fs::create_dir_all(config_dir).map_err(|e| AppError::Settings(e.to_string()))?;
    let json =
        serde_json::to_string_pretty(settings).map_err(|e| AppError::Settings(e.to_string()))?;
    let path = settings_path(config_dir);
    let tmp = config_dir.join("settings.json.tmp");
    let written: std::io::Result<()> = (|| {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
        Ok(())
        // `f` drops (closes) here — Windows won't rename an open file.
    })();
    if let Err(e) = written {
        // Don't leave the orphaned tmp file around on failure.
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::Settings(e.to_string()));
    }
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        AppError::Settings(e.to_string())
    })?;
    Ok(())
}

/// The API key is sent to `base_url` as a Bearer header, so where it points —
/// and whether the transport is encrypted — is security-critical. Require
/// https for anything that isn't clearly a local/private-network model server
/// (Ollama, LM Studio, a homelab box), where plain http is the norm.
pub fn validate_base_url(raw: &str) -> AppResult<()> {
    let url = url::Url::parse(raw.trim())
        .map_err(|e| AppError::Settings(format!("Base URL isn't a valid URL: {e}")))?;
    match url.scheme() {
        "https" => Ok(()),
        "http" if host_is_local(&url) => Ok(()),
        "http" => Err(AppError::Settings(
            "Base URL must use https:// — plain http is only allowed for local/private-network \
             model servers, because your API key is sent as a Bearer header."
                .into(),
        )),
        other => Err(AppError::Settings(format!(
            "Base URL must be http(s), got '{other}://'."
        ))),
    }
}

/// Loopback, RFC-1918/link-local/CGNAT IPv4, unique-local/link-local IPv6, or
/// a non-public hostname (single-label like `myserver`, or `*.local`).
/// 100.64.0.0/10 (RFC 6598 CGNAT) is included because Tailscale hands those
/// addresses out — an encrypted-overlay homelab box is a legitimate http host.
fn host_is_local(url: &url::Url) -> bool {
    let is_cgnat = |ip: std::net::Ipv4Addr| ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64;
    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_cgnat(ip)
        }
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback()
                || (ip.segments()[0] & 0xfe00) == 0xfc00 // fc00::/7 unique-local
                || (ip.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        }
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || !d.contains('.') || d.ends_with(".local")
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{load, save, validate_base_url};
    use crate::model::Settings;
    use std::path::PathBuf;

    /// Fresh per-test dir; removed on drop so test runs don't accumulate junk.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("attest-settings-test-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn save_then_load_roundtrips_and_leaves_no_tmp_file() {
        let dir = TempDir::new("roundtrip");
        let s = Settings {
            model: "test-model".into(),
            timezone: "Asia/Kolkata".into(),
            ..Settings::default()
        };
        save(&dir.0, &s).unwrap();
        // The atomic-rename tmp file must not survive a successful save.
        assert!(!dir.0.join("settings.json.tmp").exists());
        let loaded = load(&dir.0);
        assert_eq!(loaded.model, "test-model");
        assert_eq!(loaded.timezone, "Asia/Kolkata");
    }

    #[test]
    fn save_overwrites_an_existing_file_atomically() {
        let dir = TempDir::new("overwrite");
        save(&dir.0, &Settings::default()).unwrap();
        let s = Settings {
            hotkey: "Alt+Space".into(),
            ..Settings::default()
        };
        save(&dir.0, &s).unwrap();
        assert_eq!(load(&dir.0).hotkey, "Alt+Space");
    }

    #[test]
    fn corrupt_file_loads_defaults_without_touching_the_file() {
        let dir = TempDir::new("corrupt");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join("settings.json");
        std::fs::write(&path, "{ this is not json").unwrap();
        let loaded = load(&dir.0);
        assert_eq!(loaded.hotkey, Settings::default().hotkey);
        // The corrupt file must survive load un-overwritten (recoverable
        // until the next explicit save).
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{ this is not json"
        );
    }

    #[test]
    fn missing_file_loads_defaults() {
        let dir = TempDir::new("missing");
        let loaded = load(&dir.0);
        assert_eq!(loaded.base_url, Settings::default().base_url);
    }

    #[test]
    fn https_anywhere_is_ok() {
        assert!(validate_base_url("https://api.groq.com/openai/v1").is_ok());
    }

    #[test]
    fn http_localhost_and_lan_are_ok() {
        assert!(validate_base_url("http://localhost:11434/v1").is_ok());
        assert!(validate_base_url("http://127.0.0.1:8080/v1").is_ok());
        assert!(validate_base_url("http://192.168.1.20:1234/v1").is_ok());
        assert!(validate_base_url("http://myserver:8000/v1").is_ok());
        assert!(validate_base_url("http://box.local/v1").is_ok());
    }

    #[test]
    fn http_tailscale_cgnat_range_is_ok() {
        // RFC 6598 100.64.0.0/10 — Tailscale's address pool.
        assert!(validate_base_url("http://100.64.0.1:11434/v1").is_ok());
        assert!(validate_base_url("http://100.100.50.2/v1").is_ok());
        assert!(validate_base_url("http://100.127.255.254/v1").is_ok());
    }

    #[test]
    fn http_public_hosts_are_rejected() {
        assert!(validate_base_url("http://api.example.com/v1").is_err());
        assert!(validate_base_url("http://8.8.8.8/v1").is_err());
        // Just outside 100.64.0.0/10 — these are public internet addresses.
        assert!(validate_base_url("http://100.63.255.255/v1").is_err());
        assert!(validate_base_url("http://100.128.0.1/v1").is_err());
    }

    #[test]
    fn junk_is_rejected() {
        assert!(validate_base_url("not a url").is_err());
        assert!(validate_base_url("ftp://example.com").is_err());
    }
}
