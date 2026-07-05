//! Provider architecture. Each artifact type (cron, regex, jq; git later) is
//! a self-contained module implementing [`Provider`]. Adding a new type is one
//! new file plus one line in [`registry`] — the core never changes.
//!
//! The shared generation engine (see `commands::generate`) owns the LLM
//! streaming loop; a provider only declares *how* to prompt, *how* to parse the
//! model's JSON into an artifact, and *how* to prove that artifact. Proving
//! must ACTUALLY run/validate — never fake it.

pub mod cron;
pub mod datefmt;
pub mod jq;
pub mod regex;
pub mod sql;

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

    /// Short human label for the artifact type, e.g. "cron schedule".
    /// Drives the popup's provider badge; keep it under ~24 chars.
    fn hint(&self) -> &'static str;

    /// One example query, shown as a clickable chip in the popup's idle state.
    fn example(&self) -> &'static str;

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
            Box::new(sql::SqlProvider),
            Box::new(datefmt::DateFmtProvider),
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
        // Only treat leading tokens no longer than the longest registered
        // id/alias as prefixes (avoid eating real colons, e.g. "9:30 every
        // day" or URLs).
        let max_prefix = providers
            .iter()
            .flat_map(|p| std::iter::once(p.id()).chain(p.aliases().iter().copied()))
            .map(str::len)
            .max()
            .unwrap_or(0);
        if prefix.len() <= max_prefix && !prefix.contains(char::is_whitespace) {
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

#[cfg(test)]
mod routing_tests {
    use super::*;

    #[test]
    fn explicit_prefix_forces_provider_and_strips_itself() {
        let r = route(registry(), "cron: every friday at 6pm", None).unwrap();
        assert_eq!(r.provider.id(), "cron");
        assert_eq!(r.cleaned_input, "every friday at 6pm");
    }

    #[test]
    fn alias_prefix_routes_to_the_owning_provider() {
        let r = route(registry(), "re: match an email address", None).unwrap();
        assert_eq!(r.provider.id(), "regex");
        assert_eq!(r.cleaned_input, "match an email address");
    }

    #[test]
    fn prefix_matching_is_case_insensitive() {
        let r = route(registry(), "CRON: every monday", None).unwrap();
        assert_eq!(r.provider.id(), "cron");
    }

    #[test]
    fn unknown_short_prefix_is_content_not_a_prefix() {
        // "9:30 every day" starts with a short token before ':' that is not a
        // provider — it must NOT be eaten; scoring sees the full input (cron
        // keywords "every"/"day" route it) and the 9:30 survives.
        let r = route(registry(), "9:30 every day", None).unwrap();
        assert_eq!(r.provider.id(), "cron");
        assert_eq!(r.cleaned_input, "9:30 every day");
    }

    #[test]
    fn forced_provider_wins_regardless_of_content() {
        let r = route(registry(), "totally opaque gibberish", Some("cron")).unwrap();
        assert_eq!(r.provider.id(), "cron");
        assert_eq!(r.cleaned_input, "totally opaque gibberish");
    }

    #[test]
    fn forced_unknown_provider_is_no_provider() {
        match route(registry(), "every friday", Some("nonesuch")) {
            Err(AppError::NoProvider) => {}
            Err(other) => panic!("expected NoProvider, got {other:?}"),
            Ok(r) => panic!("expected an error, routed to {}", r.provider.id()),
        }
    }

    /// Hand-simulated routing matrix: realistic unprefixed (and prefixed)
    /// inputs must land on the right provider now that cron has no free
    /// baseline and every provider penalizes the others' explicit signals
    /// symmetrically.
    #[test]
    fn routing_matrix_sends_each_intent_to_its_provider() {
        let cases = [
            ("regex for emails", "regex"),
            ("validate an email address", "regex"),
            ("pattern to match phone numbers", "regex"),
            // The old asymmetry: "every" used to drag this to cron.
            ("regex to match every line ending in .log", "regex"),
            ("every weekday at 6pm", "cron"),
            ("daily at midnight", "cron"),
            ("9:30 every day", "cron"),
            ("cron for every 15 minutes", "cron"),
            ("jq to get the user ids", "jq"),
            ("jq: get names", "jq"),
            ("extract the name field from this json", "jq"),
            (
                r#"get all names from this json [{"name": "Ada"}, {"name": "Bo"}]"#,
                "jq",
            ),
            (
                r#"get all user names from this json {"users": [{"name": "Ada"}]}"#,
                "jq",
            ),
            (".items[0].name from this json", "jq"),
            ("strftime for 2026-07-04", "datefmt"),
            ("date format like 2026-07-04 18:30", "datefmt"),
            // Alias prefix: `date:` belongs to the datefmt provider.
            ("date: iso 8601 with milliseconds", "datefmt"),
            ("sql: top 3 customers by revenue", "sql"),
            ("select all users older than 30 from the users table", "sql"),
        ];
        for (input, want) in cases {
            let r = route(registry(), input, None)
                .unwrap_or_else(|e| panic!("{input:?} failed to route: {e:?}"));
            assert_eq!(r.provider.id(), want, "input: {input:?}");
        }
    }

    #[test]
    fn prefixed_jq_ask_routes_to_jq() {
        let r = route(registry(), "jq: pull the emails out", None).unwrap();
        assert_eq!(r.provider.id(), "jq");
        assert_eq!(r.cleaned_input, "pull the emails out");
    }

    #[test]
    fn below_min_confidence_refuses_to_guess() {
        match route(registry(), "hello world", None) {
            Err(AppError::Ambiguous(hint)) => {
                // The hint must name real registered prefixes.
                assert!(hint.contains("`cron:`"), "hint was: {hint}");
            }
            Err(other) => panic!("expected Ambiguous, got {other:?}"),
            Ok(r) => panic!("expected Ambiguous, routed to {}", r.provider.id()),
        }
    }

    /// Alias honoring must hold for ANY provider implementing the trait, not
    /// just the ones registered today — pin it with a local test provider.
    struct AliasedFake;
    impl Provider for AliasedFake {
        fn hint(&self) -> &'static str {
            "test"
        }

        fn example(&self) -> &'static str {
            "test"
        }

        fn id(&self) -> &'static str {
            "fake"
        }
        fn aliases(&self) -> &'static [&'static str] {
            &["fk", "faux"]
        }
        fn detect(&self, _input: &str) -> f32 {
            0.0
        }
        fn build_messages(&self, _input: &str, _tz: &str) -> Vec<Message> {
            vec![]
        }
        fn parse(&self, _raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
            Ok(Artifact::new("fake", "", ""))
        }
        fn prove(&self, _artifact: &Artifact) -> Proof {
            Proof::unverified("fake", "", "test provider")
        }
    }

    #[test]
    fn aliases_from_the_trait_are_honored() {
        let providers: Vec<Box<dyn Provider>> = vec![Box::new(AliasedFake)];
        for prefix in ["fake", "fk", "faux"] {
            let r = route(&providers, &format!("{prefix}: do the thing"), None).unwrap();
            assert_eq!(r.provider.id(), "fake", "prefix `{prefix}:`");
            assert_eq!(r.cleaned_input, "do the thing");
        }
        // A non-alias still refuses (detect() is 0.0 -> below MIN_CONFIDENCE).
        assert!(route(&providers, "zz: do the thing", None).is_err());
    }

    #[test]
    fn long_prefixes_route_datefmt_and_strftime() {
        // 'datefmt' (7) and 'strftime' (8) exceed the old 6-char prefix cap —
        // the cap is now derived from the registry so these must route.
        for input in [
            "datefmt: iso 8601 with time",
            "strftime: 2026-07-04 18:30",
            "date: year-month-day",
        ] {
            let r = route(registry(), input, None).unwrap();
            assert_eq!(r.provider.id(), "datefmt", "{input}");
        }
    }

    #[test]
    fn json_select_phrasing_still_routes_to_jq() {
        // The SQL rebalance must not steal mainline jq phrasings that happen
        // to say "select" while explicitly naming JSON.
        for input in [
            "select the name field from this json",
            "select all the keys from this json object",
        ] {
            let r = route(registry(), input, None).unwrap();
            assert_eq!(r.provider.id(), "jq", "{input}");
        }
    }

    #[test]
    fn schedule_asks_with_data_nouns_still_route_to_cron() {
        // Generic data nouns must not cancel a strong schedule phrase.
        for input in [
            "back up the database every night at midnight",
            "run the query daily at 9am",
        ] {
            let r = route(registry(), input, None).unwrap();
            assert_eq!(r.provider.id(), "cron", "{input}");
        }
    }

    #[test]
    fn twelve_hour_format_ask_routes_to_datefmt() {
        // "am"/"pm" are schedule signals, but an explicit format ask that
        // mentions 12-hour time must still reach datefmt.
        let r = route(registry(), "date format for 6pm like 06:00 PM", None).unwrap();
        assert_eq!(r.provider.id(), "datefmt");
    }
}
