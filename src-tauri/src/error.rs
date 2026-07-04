//! Typed application errors. Every error serializes to `{ code, message }` so
//! the frontend can branch on `code` and always has a human message to show —
//! nothing fails silently.

use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("No API key configured. Add one in Settings.")]
    NoApiKey,

    #[error("The API key was rejected by the provider. Check it in Settings.")]
    BadApiKey,

    #[error("The LLM provider is unavailable right now: {0}")]
    ProviderUnavailable(String),

    #[error("Network error contacting the provider: {0}")]
    Network(String),

    #[error("The model returned output we couldn't parse into an artifact: {0}")]
    MalformedOutput(String),

    #[error(
        "That artifact type isn't available. Prefix your request with `cron:`, `regex:` or `jq:`."
    )]
    NoProvider,

    #[error(
        "Couldn't tell what kind of artifact you want. Prefix your request with {0} to choose."
    )]
    Ambiguous(String),

    #[error("Keychain error: {0}")]
    Keychain(String),

    #[error("Couldn't read or write settings: {0}")]
    Settings(String),

    #[error("Couldn't insert the text into the target app: {0}")]
    Insert(String),

    #[error("Generation cancelled.")]
    Cancelled,

    #[error("{0}")]
    Other(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::NoApiKey => "no_api_key",
            AppError::BadApiKey => "bad_api_key",
            AppError::ProviderUnavailable(_) => "provider_unavailable",
            AppError::Network(_) => "network",
            AppError::MalformedOutput(_) => "malformed_output",
            AppError::NoProvider => "no_provider",
            AppError::Ambiguous(_) => "ambiguous",
            AppError::Keychain(_) => "keychain",
            AppError::Settings(_) => "settings",
            AppError::Insert(_) => "insert",
            AppError::Cancelled => "cancelled",
            AppError::Other(_) => "unknown",
        }
    }
}

/// Wire shape sent to the frontend.
#[derive(Serialize)]
struct WireError {
    code: String,
    message: String,
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        WireError {
            code: self.code().to_string(),
            message: self.to_string(),
        }
        .serialize(serializer)
    }
}

pub type AppResult<T> = Result<T, AppError>;

impl From<keyring::Error> for AppError {
    fn from(e: keyring::Error) -> Self {
        match e {
            keyring::Error::NoEntry => AppError::NoApiKey,
            other => AppError::Keychain(other.to_string()),
        }
    }
}

impl From<reqwest::Error> for AppError {
    fn from(e: reqwest::Error) -> Self {
        if e.is_timeout() || e.is_connect() {
            AppError::ProviderUnavailable(e.to_string())
        } else {
            AppError::Network(e.to_string())
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::MalformedOutput(e.to_string())
    }
}
