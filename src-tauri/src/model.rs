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
            // The TS contract says `Record<string, unknown>` — an empty
            // object, never null.
            extra: serde_json::Value::Object(serde_json::Map::new()),
        }
    }

    pub fn with_extra(mut self, extra: serde_json::Value) -> Self {
        self.extra = extra;
        self
    }
}

/// One line in the proof panel. `ok` drives the ✅ / ❌ / • marker;
/// `level: Some("warn")` upgrades an `ok: None` note to a ⚠ warning that the
/// UI must render distinctly (used for caveats that predict real breakage,
/// e.g. inline regex flags being invalid in JavaScript).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofLine {
    pub ok: Option<bool>,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub level: Option<String>,
}

impl ProofLine {
    /// A neutral note line (`•`), e.g. naming the proving engine.
    pub fn info(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            ok: None,
            label: label.into(),
            detail: Some(detail.into()),
            level: None,
        }
    }

    /// A warning line (`⚠`) — for honest caveats the user must not miss.
    #[allow(dead_code)]
    pub fn warn(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            ok: None,
            label: label.into(),
            detail: Some(detail.into()),
            level: Some("warn".into()),
        }
    }

    // Kept for future providers.
    #[allow(dead_code)]
    pub fn plain(label: impl Into<String>) -> Self {
        Self {
            ok: None,
            label: label.into(),
            detail: None,
            level: None,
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

/// Registry-derived provider metadata for the popup UI (badge, example
/// chips, prefix detection) — so adding a provider stays "one file plus one
/// registry line" with no hardcoded frontend mirror.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMeta {
    pub id: String,
    pub aliases: Vec<String>,
    pub hint: String,
    pub example: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsertOutcome {
    /// "typed" | "pasted" | "clipboard"
    pub method: String,
    pub restored_clipboard: bool,
    pub message: String,
}

/// Result of the `key_status` command. `keychain_error` distinguishes "no key
/// saved" (null) from "the OS keychain itself failed" (the error text).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStatus {
    pub present: bool,
    pub keychain_error: Option<String>,
}

// Wire-contract tests: these pin the exact JSON shapes `src/types.ts`
// declares. If one fails, the frontend contract broke — fix the TS side or
// consciously version the change, never just update the assertion.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn artifact_extra_defaults_to_empty_object_not_null() {
        let a = Artifact::new("cron", "0 0 * * *", "daily at midnight");
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["extra"], json!({}));
        // And the field names are camelCase.
        assert!(v.get("providerId").is_some());
        assert!(v.get("provider_id").is_none());
    }

    #[test]
    fn generation_result_is_camel_case() {
        let a = Artifact::new("cron", "0 0 * * *", "");
        let r = GenerationResult {
            provider_id: "cron".into(),
            artifact: a.clone(),
            proof: Proof::verified("cron-next-runs", "ok", vec![]),
            raw: None,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert!(v.get("providerId").is_some());
        assert!(v.get("provider_id").is_none());
        // `raw: None` is omitted, not null.
        assert!(v.get("raw").is_none());
        assert_eq!(v["proof"]["verified"], json!(true));
    }

    #[test]
    fn settings_is_camel_case_and_partial_json_backfills_defaults() {
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert!(v.get("baseUrl").is_some());
        assert!(v.get("base_url").is_none());
        assert!(v.get("hotkey").is_some());

        let partial: Settings = serde_json::from_str(r#"{"model": "m"}"#).unwrap();
        assert_eq!(partial.model, "m");
        assert_eq!(partial.base_url, Settings::default().base_url);
    }

    #[test]
    fn proof_line_level_is_skipped_when_none_and_warn_when_warn() {
        // `level` is additive: absent for info/plain lines (older frontends
        // see the exact shape they always did), literally "warn" for warnings.
        let info = ProofLine::info("engine", "jaq 2.x");
        let v = serde_json::to_value(&info).unwrap();
        assert!(v.get("level").is_none(), "level: None must be omitted");
        assert_eq!(v["ok"], json!(null));

        let warn = ProofLine::warn("flags", "inline flags are invalid in JavaScript");
        let v = serde_json::to_value(&warn).unwrap();
        assert_eq!(v["level"], json!("warn"));
        assert_eq!(v["ok"], json!(null));
        assert_eq!(v["label"], json!("flags"));

        // And a wire payload without `level` still deserializes (default).
        let parsed: ProofLine =
            serde_json::from_str(r#"{"ok": true, "label": "compiles"}"#).unwrap();
        assert!(parsed.level.is_none());
    }

    #[test]
    fn insert_outcome_is_camel_case() {
        let o = InsertOutcome {
            method: "typed".into(),
            restored_clipboard: false,
            message: "ok".into(),
        };
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(v["restoredClipboard"], json!(false));
        assert!(v.get("restored_clipboard").is_none());
    }

    #[test]
    fn key_status_wire_shape_is_exact() {
        let missing = KeyStatus {
            present: false,
            keychain_error: None,
        };
        assert_eq!(
            serde_json::to_value(&missing).unwrap(),
            json!({ "present": false, "keychainError": null })
        );
        let broken = KeyStatus {
            present: false,
            keychain_error: Some("locked".into()),
        };
        assert_eq!(
            serde_json::to_value(&broken).unwrap(),
            json!({ "present": false, "keychainError": "locked" })
        );
    }
}
