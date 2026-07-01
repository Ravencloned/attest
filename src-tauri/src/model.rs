//! Shared data model for the IPC contract. These structs serialize to the
//! shapes declared in `src/types.ts` — keep the two in sync.

use serde::{Deserialize, Serialize};

/// A generated artifact — the thing we may insert at the cursor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub provider_id: String,
    /// The exact text to insert (e.g. "0 18 * * 1-5").
    pub content: String,
    /// Human-readable explanation of what was generated.
    pub explanation: String,
    /// Provider-specific structured data (e.g. `{ "timezone": "Asia/Kolkata" }`).
    pub extra: serde_json::Value,
}

impl Artifact {
    pub fn new(
        provider_id: impl Into<String>,
        content: impl Into<String>,
        explanation: impl Into<String>,
    ) -> Self {
        Self {
            provider_id: provider_id.into(),
            content: content.into(),
            explanation: explanation.into(),
            extra: serde_json::Value::Null,
        }
    }

    pub fn with_extra(mut self, extra: serde_json::Value) -> Self {
        self.extra = extra;
        self
    }
}

/// One line in the proof panel. `ok` drives the ✅ / ❌ / • marker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofLine {
    pub ok: Option<bool>,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ProofLine {
    // Helpers used by upcoming providers (regex/jq/git).
    #[allow(dead_code)]
    pub fn info(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            ok: None,
            label: label.into(),
            detail: Some(detail.into()),
        }
    }

    #[allow(dead_code)]
    pub fn plain(label: impl Into<String>) -> Self {
        Self {
            ok: None,
            label: label.into(),
            detail: None,
        }
    }
}

/// The result of ACTUALLY running/validating an artifact.
///
/// `verified: false` means we could not prove it — the UI shows "unverified".
/// We never fabricate a proof.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proof {
    pub verified: bool,
    pub kind: String,
    pub summary: String,
    pub lines: Vec<ProofLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Proof {
    pub fn verified(
        kind: impl Into<String>,
        summary: impl Into<String>,
        lines: Vec<ProofLine>,
    ) -> Self {
        Self {
            verified: true,
            kind: kind.into(),
            summary: summary.into(),
            lines,
            error: None,
        }
    }

    pub fn unverified(
        kind: impl Into<String>,
        summary: impl Into<String>,
        error: impl Into<String>,
    ) -> Self {
        Self {
            verified: false,
            kind: kind.into(),
            summary: summary.into(),
            lines: Vec::new(),
            error: Some(error.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationResult {
    pub provider_id: String,
    pub artifact: Artifact,
    pub proof: Proof,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

/// Wire payload for a streamed generation token. The id lets the popup drop
/// chunks from a superseded/cancelled generation instead of rendering them.
#[derive(Debug, Clone, Serialize)]
pub struct GenChunk {
    pub id: u64,
    pub delta: String,
}

/// User-facing settings, persisted as JSON in the app config dir.
/// The API key is NOT here — it lives in the OS keychain.
///
/// `#[serde(default)]` field-fills from `Default`, so a settings.json written
/// by an older (or newer) version — or a hand-edited partial one — loads with
/// defaults for whatever is missing instead of silently wiping everything.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub hotkey: String,
    pub base_url: String,
    pub model: String,
    pub provider: String,
    /// IANA timezone; empty string means auto-detect.
    pub timezone: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "CmdOrCtrl+Shift+A".into(),
            base_url: "https://api.groq.com/openai/v1".into(),
            model: "llama-3.3-70b-versatile".into(),
            provider: "groq".into(),
            timezone: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsertOutcome {
    /// "typed" | "pasted" | "clipboard"
    pub method: String,
    pub restored_clipboard: bool,
    pub message: String,
}
