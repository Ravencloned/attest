//! Provider architecture. Each artifact type (cron, regex, jq; git later) is
//! a self-contained module implementing [`Provider`]. Adding a new type is one
//! new file plus one line in [`registry`] — the core never changes.
//!
//! The shared generation engine (see `commands::generate`) owns the LLM
//! streaming loop; a provider only declares *how* to prompt, *how* to parse the
//! model's JSON into an artifact, and *how* to prove that artifact. Proving
//! must ACTUALLY run/validate — never fake it.

pub mod cron;
pub mod jq;
pub mod regex;

use std::sync::OnceLock;

use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof};

pub trait Provider: Send + Sync {
    /// Stable id, e.g. "cron". Also usable as an explicit prefix (`cron:`).
    fn id(&self) -> &'static str;

    /// Extra names accepted as an explicit `prefix:` besides [`Provider::id`]
    /// (e.g. `re:` for regex).
    fn aliases(&self) -> &'static [&'static str] {
        &[]
    }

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

/// All registered providers, constructed once for the life of the process
/// (generation is hotkey-triggered; no reason to re-box on every call).
pub fn registry() -> &'static [Box<dyn Provider>] {
    static REGISTRY: OnceLock<Vec<Box<dyn Provider>>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        vec![
            Box::new(cron::CronProvider),
            Box::new(regex::RegexProvider),
            Box::new(jq::JqProvider),
        ]
    })
}

/// Minimum `detect()` score required to auto-route without an explicit prefix.
/// Below this we refuse to guess and ask the user to prefix — misrouting an
/// ambiguous request wastes an LLM round-trip and erodes trust in the proof.
const MIN_CONFIDENCE: f32 = 0.25;

pub struct Route<'p> {
    pub provider: &'p dyn Provider,
    /// Input with any explicit prefix stripped.
    pub cleaned_input: String,
}

/// Decide which provider handles this input.
///
/// - An explicit `prefix:` (a provider id or alias) forces that provider.
/// - `forced` (from the UI) does the same.
/// - Otherwise route by highest `detect()` score, requiring at least
///   [`MIN_CONFIDENCE`] — refusing to guess beats guessing wrong.
pub fn route<'p>(
    providers: &'p [Box<dyn Provider>],
    input: &str,
    forced: Option<&str>,
) -> AppResult<Route<'p>> {
    if let Some(f) = forced {
        let provider = providers
            .iter()
            .find(|p| p.id() == f)
            .ok_or(AppError::NoProvider)?;
        return Ok(Route {
            provider: provider.as_ref(),
            cleaned_input: input.trim().to_string(),
        });
    }

    // Explicit prefix, e.g. "cron: every friday".
    if let Some((prefix, rest)) = input.split_once(':') {
        // Only treat short leading tokens as prefixes (avoid eating real
        // colons, e.g. "9:30 every day" or URLs).
        if prefix.len() <= 6 && !prefix.contains(char::is_whitespace) {
            let name = prefix.trim().to_ascii_lowercase();
            if let Some(p) = providers
                .iter()
                .find(|p| p.id() == name || p.aliases().contains(&name.as_str()))
            {
                return Ok(Route {
                    provider: p.as_ref(),
                    cleaned_input: rest.trim().to_string(),
                });
            }
            // An unrecognized token before ':' is treated as content, not an
            // error — it may be a legitimate colon ("9:30", "note: …").
        }
    }

    // Score-based routing.
    let mut best: Option<(&'p dyn Provider, f32)> = None;
    for p in providers {
        let score = p.detect(input);
        if best.is_none_or(|(_, s)| score > s) {
            best = Some((p.as_ref(), score));
        }
    }
    match best {
        Some((p, score)) if score >= MIN_CONFIDENCE => Ok(Route {
            provider: p,
            cleaned_input: input.trim().to_string(),
        }),
        Some(_) => Err(AppError::Ambiguous(prefix_hint(providers))),
        None => Err(AppError::NoProvider),
    }
}

/// "`cron:`, `regex:` or `jq:`" — built from what is actually registered.
fn prefix_hint(providers: &[Box<dyn Provider>]) -> String {
    let ids: Vec<String> = providers.iter().map(|p| format!("`{}:`", p.id())).collect();
    match ids.len() {
        0 => String::new(),
        1 => ids[0].clone(),
        _ => format!(
            "{} or {}",
            ids[..ids.len() - 1].join(", "),
            ids[ids.len() - 1]
        ),
    }
}
