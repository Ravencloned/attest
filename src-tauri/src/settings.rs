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
    std::fs::create_dir_all(config_dir).map_err(|e| AppError::Settings(e.to_string()))?;
    let json =
        serde_json::to_string_pretty(settings).map_err(|e| AppError::Settings(e.to_string()))?;
    std::fs::write(settings_path(config_dir), json)
        .map_err(|e| AppError::Settings(e.to_string()))?;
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

/// Loopback, RFC-1918/link-local IPv4, unique-local/link-local IPv6, or a
/// non-public hostname (single-label like `myserver`, or `*.local`).
fn host_is_local(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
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
    use super::validate_base_url;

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
    fn http_public_hosts_are_rejected() {
        assert!(validate_base_url("http://api.example.com/v1").is_err());
        assert!(validate_base_url("http://8.8.8.8/v1").is_err());
    }

    #[test]
    fn junk_is_rejected() {
        assert!(validate_base_url("not a url").is_err());
        assert!(validate_base_url("ftp://example.com").is_err());
    }
}
