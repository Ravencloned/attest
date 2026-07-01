//! Provider architecture. Each artifact type (cron now; regex/jq/git later) is
//! a self-contained module implementing [`Provider`]. Adding a new type is one
//! new file plus one line in [`registry`] — the core never changes.
//!
//! The shared generation engine (see `commands::run_generate`) owns the LLM
//! streaming loop; a provider only declares *how* to prompt, *how* to parse the
//! model's JSON into an artifact, and *how* to prove that artifact. Proving
//! must ACTUALLY run/validate — never fake it.

pub mod cron;

use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof};

pub trait Provider: Send + Sync {
    /// Stable id, e.g. "cron". Also the explicit prefix (`cron:`).
    fn id(&self) -> &'static str;

    /// Confidence in [0.0, 1.0] that this provider fits the input. Used for
    /// routing when no explicit prefix is given.
    fn detect(&self, input: &str) -> f32;

    /// Build the chat messages that ask the model to produce this artifact.
    /// `tz` is the user's resolved IANA timezone.
    fn build_messages(&self, input: &str, tz: &str) -> Vec<Message>;

    /// Parse the raw model output into a structured [`Artifact`].
    fn parse(&self, raw: &str, input: &str, tz: &str) -> AppResult<Artifact>;

    /// ACTUALLY run/validate the artifact and return a proof. If it cannot be
    /// proven, return `Proof::unverified(..)` — never fabricate success.
    fn prove(&self, artifact: &Artifact) -> Proof;
}

/// All registered providers. Phase 2/3 append regex/jq/git here.
pub fn registry() -> Vec<Box<dyn Provider>> {
    vec![Box::new(cron::CronProvider)]
}

/// Aliases the user can type as an explicit prefix.
fn resolve_alias(prefix: &str) -> Option<&'static str> {
    match prefix.to_ascii_lowercase().as_str() {
        "cron" => Some("cron"),
        "re" | "regex" => Some("regex"),
        "jq" => Some("jq"),
        "git" => Some("git"),
        _ => None,
    }
}

pub struct Route {
    pub provider_id: &'static str,
    /// Input with any explicit prefix stripped.
    pub cleaned_input: String,
}

/// Decide which provider handles this input.
///
/// - An explicit `prefix:` forces that provider (error if unknown/unregistered).
/// - `forced` (from the UI) does the same.
/// - Otherwise route by highest `detect()` score; if exactly one provider is
///   registered it always wins (Phase 1 has only cron).
pub fn route(
    providers: &[Box<dyn Provider>],
    input: &str,
    forced: Option<&str>,
) -> AppResult<Route> {
    if let Some(f) = forced {
        let id = providers
            .iter()
            .find(|p| p.id() == f)
            .map(|p| p.id())
            .ok_or(AppError::NoProvider)?;
        return Ok(Route {
            provider_id: id,
            cleaned_input: input.trim().to_string(),
        });
    }

    // Explicit prefix, e.g. "cron: every friday".
    if let Some((prefix, rest)) = input.split_once(':') {
        // Only treat short leading tokens as prefixes (avoid eating real colons).
        if prefix.len() <= 6 && !prefix.contains(char::is_whitespace) {
            if let Some(alias) = resolve_alias(prefix.trim()) {
                if let Some(p) = providers.iter().find(|p| p.id() == alias) {
                    return Ok(Route {
                        provider_id: p.id(),
                        cleaned_input: rest.trim().to_string(),
                    });
                }
                // Prefix names a real (future) provider that isn't built yet.
                return Err(AppError::NoProvider);
            }
        }
    }

    // Score-based routing.
    let mut best: Option<(&'static str, f32)> = None;
    for p in providers {
        let score = p.detect(input);
        if best.map_or(true, |(_, s)| score > s) {
            best = Some((p.id(), score));
        }
    }
    match best {
        Some((id, _)) => Ok(Route {
            provider_id: id,
            cleaned_input: input.trim().to_string(),
        }),
        None => Err(AppError::NoProvider),
    }
}
