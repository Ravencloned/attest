//! date-format provider: plain English → a strftime-style format string,
//! proven by ACTUALLY rendering fixed reference timestamps through the format
//! with chrono and comparing against the model's stated expectation. A format
//! that can't render — or whose renderings differ — is never shown as
//! verified, and specifiers known to diverge across real strftime
//! implementations carry an explicit warning.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof, ProofLine};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{json, Value};

pub struct DateFmtProvider;

const KIND: &str = "datefmt-render";

/// Truncation width for values shown in proof lines.
const MAX_LINE: usize = 120;

impl Provider for DateFmtProvider {
    fn id(&self) -> &'static str {
        "datefmt"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["date", "strftime"]
    }

    fn hint(&self) -> &'static str {
        "date format string"
    }

    fn example(&self) -> &'static str {
        "date: 2026-07-04 18:30 as a strftime format"
    }

    fn detect(&self, input: &str) -> f32 {
        let s = input.to_ascii_lowercase();
        // Short tokens ("yyyy", "am", "db") must match whole words or they'd
        // fire inside unrelated text.
        let words: Vec<&str> = s
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has_word = |k: &str| words.contains(&k);

        let mut score: f32 = 0.0;
        // The user literally asked for strftime.
        if has_word("strftime") {
            score += 0.7;
        }
        // "format date" also covers "format dates" as a substring.
        let format_ask = s.contains("date format")
            || s.contains("format date")
            || s.contains("timestamp format")
            || s.contains("date string");
        if format_ask {
            score += 0.4;
        }
        if has_word("yyyy") || has_word("iso8601") || s.contains("iso 8601") {
            score += 0.2;
        }
        // Strong competing signals, symmetric with the penalties the other
        // providers apply. Schedule words weigh heaviest: "every friday at
        // 6pm" is a cron ask even though dates and clock times appear in it.
        let mut schedule = vec![
            "every",
            "daily",
            "weekly",
            "hourly",
            "cron",
            "midnight",
            "schedule",
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "friday",
            "saturday",
            "sunday",
        ];
        // "am"/"pm" are schedule signals — except in an explicit format ask,
        // where "format 6pm as ..." is a legitimate 12-hour formatting request.
        if !format_ask {
            schedule.push("am");
            schedule.push("pm");
        }
        if schedule.iter().any(|k| has_word(k)) {
            score -= 0.4;
        }
        if has_word("regex") || has_word("regexp") || s.contains("regular expression") {
            score -= 0.3;
        }
        if has_word("jq") || has_word("json") {
            score -= 0.3;
        }
        let sqlish = [
            "sql", "query", "select", "table", "tables", "join", "database", "db", "upsert",
        ];
        if sqlish.iter().any(|k| has_word(k)) || s.contains("group by") || s.contains("order by") {
            score -= 0.3;
        }
        score.clamp(0.0, 1.0)
    }

    fn build_messages(&self, input: &str, _tz: &str) -> Vec<Message> {
        let system =
            "You convert a natural-language request into ONE strftime date-format string.\n\
Rules:\n\
- Use ONLY C/Python-compatible strftime specifiers — the subset Rust chrono \
implements identically (%Y %m %d %H %I %M %S %p %a %A %b %B %j %y and friends). \
%a/%b/%A/%B render English names; assume no other locale behavior.\n\
- `format` is the bare format string on a single line: no surrounding quotes, \
no code, no shell.\n\
- The reference instants below are plain UTC wall-clock timestamps with no \
timezone object attached, so %z/%Z cannot be rendered — avoid them unless the \
user explicitly demands a timezone marker (the proof will then be honestly \
unverified).\n\
- `expected` is REQUIRED: EXACTLY 3 strings — the format rendered at these \
three fixed UTC reference instants, in this order:\n\
  1. 2001-02-03 04:05:06\n\
  2. 2026-07-31 23:59:59\n\
  3. 2026-12-09 09:00:00\n\
Render them character-exactly, including every zero pad or space pad the \
format actually produces.\n\
Respond with ONLY a JSON object of this exact shape:\n\
{\"format\": \"<strftime format>\", \"explanation\": \"<one short sentence>\", \
\"expected\": [\"<rendering 1>\", \"<rendering 2>\", \"<rendering 3>\"]}";
        vec![
            Message::system(system),
            Message::user(format!("Date format for: {input}")),
        ]
    }

    fn parse(&self, raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
        let v = crate::llm::extract_json(raw)?;
        let format = v["format"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::MalformedOutput("model output had no `format` field".into())
            })?;
        // The core rejects control characters at Accept, so a multi-line
        // format could be proven yet never inserted. Unlike jq programs,
        // whitespace inside a date format is load-bearing output — collapsing
        // it would change what the format renders — so reject instead.
        if format.chars().any(char::is_control) {
            return Err(AppError::MalformedOutput(
                "format string contains control characters; a date format must be one line".into(),
            ));
        }
        let explanation = v["explanation"].as_str().unwrap_or("").trim().to_string();
        // Anything that isn't an array is stored as-is — prove() then reports
        // the missing renderings honestly instead of guessing at shapes.
        let expected = v.get("expected").cloned().unwrap_or(Value::Null);

        Ok(
            Artifact::new("datefmt", format, explanation).with_extra(json!({
                "expected": expected,
            })),
        )
    }

    fn prove(&self, artifact: &Artifact) -> Proof {
        prove_datefmt(&artifact.content, &artifact.extra["expected"])
    }
}

/// The three fixed reference instants (UTC wall-clock), chosen to expose
/// classic format lies: (1) single-digit month/day/hour right after a year
/// boundary — zero-padding claims; (2) two-digit day at end-of-day — 24h vs
/// 12h and PM; (3) December + single-digit day + AM.
fn reference_instants() -> [(&'static str, NaiveDateTime); 3] {
    let dt = |y, mo, d, h, mi, s| {
        NaiveDate::from_ymd_opt(y, mo, d)
            .and_then(|date| date.and_hms_opt(h, mi, s))
            .expect("reference instant is a valid timestamp")
    };
    [
        ("2001-02-03 04:05:06", dt(2001, 2, 3, 4, 5, 6)),
        ("2026-07-31 23:59:59", dt(2026, 7, 31, 23, 59, 59)),
        ("2026-12-09 09:00:00", dt(2026, 12, 9, 9, 0, 0)),
    ]
}

/// The real proof: render the exact delivered format string — which IS
/// `artifact.content` — at the three reference instants with chrono, and
/// compare every rendering against the model's stated expectation.
fn prove_datefmt(format: &str, expected: &Value) -> Proof {
    let short = || format!("'{}'", truncate(format, 60));

    let expected: Option<Vec<&str>> = expected
        .as_array()
        .filter(|a| a.len() == 3)
        .and_then(|a| a.iter().map(Value::as_str).collect());
    let Some(expected) = expected else {
        return Proof::unverified(
            KIND,
            short(),
            "The model did not supply the 3 expected renderings (one per reference \
             instant), so there is nothing to check the render against.",
        );
    };

    let instants = reference_instants();
    let mut rendered: Vec<String> = Vec::with_capacity(instants.len());
    for (_, dt) in &instants {
        match render(dt, format) {
            Some(out) => rendered.push(out),
            None => {
                return Proof::unverified(
                    KIND,
                    short(),
                    "Format failed to render: it contains a specifier chrono cannot \
                     evaluate — an invalid specifier, or a timezone specifier like \
                     %Z/%z on a plain timestamp.",
                );
            }
        }
    }

    let mut lines: Vec<ProofLine> = Vec::with_capacity(instants.len() + 3);
    let mut mismatched = 0usize;
    for (((label, _), got), exp) in instants.iter().zip(&rendered).zip(&expected) {
        if got.as_str() == *exp {
            lines.push(ProofLine {
                level: None,
                ok: Some(true),
                label: format!("{label} -> {}", show(got)),
                detail: None,
            });
        } else {
            mismatched += 1;
            lines.push(ProofLine {
                level: None,
                ok: Some(false),
                label: format!("{label} -> {}", show(got)),
                detail: Some(format!("model expected {}", show(exp))),
            });
        }
    }

    // Honest caveats: the render above is real, but the same format string
    // pasted into another language/libc may not reproduce it.
    for (spec, note) in divergent_specifiers(format) {
        lines.push(ProofLine::warn(
            format!("{spec} diverges across strftime implementations"),
            note,
        ));
    }
    lines.push(ProofLine::info(
        "rendered with Rust chrono (C-strftime-compatible specifiers)",
        "reference instants are fixed UTC wall-clock times",
    ));

    let total = instants.len();
    if mismatched == 0 {
        Proof::verified(
            KIND,
            format!("{total}/{total} reference renderings matched · engine: Rust chrono"),
            lines,
        )
    } else {
        // Proof::unverified would drop the lines — build the failing proof
        // explicitly so the user sees exactly which rendering diverged.
        Proof {
            verified: false,
            kind: KIND.into(),
            summary: "format rendered · output did not match the model's expectation".into(),
            lines,
            error: Some(format!(
                "{mismatched} of {total} reference renderings did not match the model's \
                 expected output"
            )),
        }
    }
}

/// Render one instant through the format. chrono's `DelayedFormat` reports an
/// invalid or unrenderable specifier as a `fmt::Error` when written — so
/// write into a String and turn the error into `None` instead of letting
/// `.to_string()` panic on it.
fn render(dt: &NaiveDateTime, format: &str) -> Option<String> {
    use std::fmt::Write;
    let mut out = String::new();
    write!(out, "{}", dt.format(format)).ok()?;
    Some(out)
}

/// Specifiers whose output differs across real strftime implementations, each
/// mapped to a one-line description of the divergence. `%%` is skipped;
/// duplicates are reported once.
fn divergent_specifiers(format: &str) -> Vec<(String, &'static str)> {
    fn push(found: &mut Vec<(String, &'static str)>, spec: String, note: &'static str) {
        if !found.iter().any(|(s, _)| *s == spec) {
            found.push((spec, note));
        }
    }
    let mut found: Vec<(String, &'static str)> = Vec::new();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            continue;
        }
        let Some(&next) = chars.peek() else { break };
        chars.next();
        match next {
            // Literal '%' — not a specifier.
            '%' => {}
            '-' | '_' | '0' => {
                if let Some(&letter) = chars.peek() {
                    chars.next();
                    push(
                        &mut found,
                        format!("%{next}{letter}"),
                        "glibc-style padding modifier — Windows strftime uses %# instead, \
                         and standard C has no padding modifiers",
                    );
                }
            }
            'e' | 'k' | 'l' => push(
                &mut found,
                format!("%{next}"),
                "space-padded glibc/BSD extension — absent from standard C strftime \
                 and from Windows",
            ),
            's' => push(
                &mut found,
                "%s".into(),
                "Unix-epoch seconds — a glibc/BSD extension, not standard C strftime",
            ),
            'f' => push(
                &mut found,
                "%f".into(),
                "chrono renders fixed 9-digit nanoseconds; Python's strftime renders \
                 6-digit microseconds",
            ),
            // %.f / %.3f / %.6f / %.9f — chrono-only fractional-seconds forms.
            '.' => {
                let mut spec = String::from("%.");
                if let Some(&d @ ('3' | '6' | '9')) = chars.peek() {
                    chars.next();
                    spec.push(d);
                }
                if chars.peek() == Some(&'f') {
                    chars.next();
                    spec.push('f');
                    push(
                        &mut found,
                        spec,
                        "chrono-only fractional-seconds form — C and Python strftime \
                         have no %.f specifier",
                    );
                }
            }
            // %3f / %6f / %9f — chrono-only fixed-width fractional seconds.
            '3' | '6' | '9' if chars.peek() == Some(&'f') => {
                chars.next();
                push(
                    &mut found,
                    format!("%{next}f"),
                    "chrono-only fixed-width fractional seconds — no equivalent in \
                     C or Python strftime",
                );
            }
            // %P (lowercase am/pm) and %v (chrono day-month-year) are chrono-only.
            'P' => push(
                &mut found,
                "%P".into(),
                "chrono lowercase am/pm — C strftime has no %P; Python renders it \
                 as a literal",
            ),
            'v' => push(
                &mut found,
                "%v".into(),
                "chrono day-month-year shortcut — not a standard C/Python specifier",
            ),
            _ => {}
        }
    }
    found
}

/// Quote a rendering for a proof line: control characters (e.g. from %n/%t)
/// are escaped and long values truncated so one format can't break the panel.
fn show(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in truncate(s, MAX_LINE).chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out.push('"');
    out
}

/// Truncate for a proof line, so one huge value can't blow up the panel.
fn truncate(s: &str, max: usize) -> String {
    let mut t: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        t.push('…');
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prove(format: &str, expected: Value) -> Proof {
        prove_datefmt(format, &expected)
    }

    #[test]
    fn all_matching_renderings_are_verified() {
        let p = prove(
            "%Y-%m-%d %H:%M:%S",
            json!([
                "2001-02-03 04:05:06",
                "2026-07-31 23:59:59",
                "2026-12-09 09:00:00"
            ]),
        );
        assert!(p.verified, "proof error: {:?}", p.error);
        assert!(p.error.is_none());
        assert!(p.summary.contains("3/3"));
        assert!(p.summary.contains("chrono"));
        // 3 render lines + 1 engine info line, no warnings.
        assert_eq!(p.lines.len(), 4);
        assert_eq!(p.lines.iter().filter(|l| l.ok == Some(true)).count(), 3);
        assert!(p.lines.iter().all(|l| l.level.is_none()));
        assert!(p.lines[0]
            .label
            .contains("2001-02-03 04:05:06 -> \"2001-02-03 04:05:06\""));
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok.is_none() && l.label.contains("chrono")));
    }

    #[test]
    fn am_pm_rendering_is_verified() {
        // Instant 1 and 3 are AM, instant 2 is one minute before midnight —
        // exactly the cases a 12-hour format tends to lie about.
        let p = prove("%I:%M %p", json!(["04:05 AM", "11:59 PM", "09:00 AM"]));
        assert!(p.verified, "proof error: {:?}", p.error);
    }

    #[test]
    fn padding_lie_fails_proof_but_keeps_lines() {
        // %m/%d zero-pads; a model claiming "12/9" for December 9 is lying.
        let p = prove("%m/%d", json!(["02/03", "07/31", "12/9"]));
        assert!(!p.verified);
        assert!(p.summary.contains("did not match"));
        assert!(p.error.unwrap().contains("1 of 3"));
        assert_eq!(p.lines.iter().filter(|l| l.ok == Some(true)).count(), 2);
        let bad = p.lines.iter().find(|l| l.ok == Some(false)).unwrap();
        assert!(bad.label.contains("-> \"12/09\""));
        assert_eq!(bad.detail.as_deref(), Some("model expected \"12/9\""));
    }

    #[test]
    fn invalid_specifier_is_unverified() {
        let p = prove("%Q-%Y", json!(["a", "b", "c"]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("failed to render"));
        assert!(p.lines.is_empty());
    }

    #[test]
    fn timezone_specifier_on_plain_timestamp_is_unverified() {
        // The reference instants carry no timezone; %Z/%z must fail honestly
        // rather than fabricate a zone.
        for fmt in ["%Y-%m-%d %Z", "%Y-%m-%dT%H:%M:%S%z"] {
            let p = prove(fmt, json!(["a", "b", "c"]));
            assert!(!p.verified, "{fmt} must not verify");
            assert!(p.error.unwrap().contains("timezone specifier"));
        }
    }

    #[test]
    fn missing_or_malformed_expected_is_unverified() {
        for expected in [
            json!(null),
            json!("not an array"),
            json!(["only", "two"]),
            json!(["a", "b", "c", "d"]),
            json!(["a", "b", 3]),
        ] {
            let p = prove("%Y", expected.clone());
            assert!(!p.verified, "expected {expected} must not verify");
            assert!(p.error.unwrap().contains("3 expected renderings"));
        }
    }

    #[test]
    fn f_specifier_warns_but_render_is_still_real() {
        let p = prove(
            "%H:%M:%S.%f",
            json!([
                "04:05:06.000000000",
                "23:59:59.000000000",
                "09:00:00.000000000"
            ]),
        );
        assert!(p.verified, "proof error: {:?}", p.error);
        let warn = p
            .lines
            .iter()
            .find(|l| l.level.as_deref() == Some("warn"))
            .expect("%f must carry a divergence warning");
        assert!(warn.label.contains("%f"));
        assert!(warn.detail.as_deref().unwrap().contains("nanoseconds"));
        assert!(warn.detail.as_deref().unwrap().contains("microseconds"));
    }

    #[test]
    fn glibc_extensions_warn() {
        // %e space-pads the day; the reference instants make that visible.
        let p = prove("%e", json!([" 3", "31", " 9"]));
        assert!(p.verified, "proof error: {:?}", p.error);
        let warn = p
            .lines
            .iter()
            .find(|l| l.level.as_deref() == Some("warn"))
            .expect("%e must carry a divergence warning");
        assert!(warn.label.contains("%e"));
        assert!(warn.detail.as_deref().unwrap().contains("glibc"));

        // Padding modifiers like %-d are glibc-only; the warning names the
        // full modifier+letter pair.
        let p = prove("%-d", json!(["3", "31", "9"]));
        assert!(p.verified, "proof error: {:?}", p.error);
        assert!(p
            .lines
            .iter()
            .any(|l| l.level.as_deref() == Some("warn") && l.label.contains("%-d")));
    }

    #[test]
    fn duplicate_divergent_specifiers_warn_once() {
        let p = prove("%e %e", json!([" 3  3", "31 31", " 9  9"]));
        assert!(p.verified, "proof error: {:?}", p.error);
        assert_eq!(
            p.lines
                .iter()
                .filter(|l| l.level.as_deref() == Some("warn"))
                .count(),
            1
        );
    }

    #[test]
    fn literal_percent_is_not_a_specifier() {
        let p = prove("%%s day %d", json!(["%s day 03", "%s day 31", "%s day 09"]));
        assert!(p.verified, "proof error: {:?}", p.error);
        assert!(p.lines.iter().all(|l| l.level.is_none()));
    }

    #[test]
    fn control_characters_in_renderings_are_escaped_in_lines() {
        // %n renders a newline — the proof line must stay one line.
        let p = prove("%d%n%m", json!(["03\n02", "31\n07", "09\n12"]));
        assert!(p.verified, "proof error: {:?}", p.error);
        assert!(p.lines[0].label.contains("\"03\\n02\""));
        assert!(!p.lines[0].label.contains('\n'));
    }

    #[test]
    fn prove_reads_extra_end_to_end() {
        let raw = r#"{"format": "%Y-%m-%d", "explanation": "ISO date",
            "expected": ["2001-02-03", "2026-07-31", "2026-12-09"]}"#;
        let a = DateFmtProvider.parse(raw, "iso date", "UTC").unwrap();
        let p = DateFmtProvider.prove(&a);
        assert!(p.verified, "proof error: {:?}", p.error);
    }

    #[test]
    fn wrong_expectation_fails_end_to_end() {
        // The model claims an unpadded month it does not produce — the proof
        // must fail even though the format itself is fine.
        let raw = r#"{"format": "%Y-%m-%d", "explanation": "ISO date",
            "expected": ["2001-2-3", "2026-7-31", "2026-12-9"]}"#;
        let a = DateFmtProvider.parse(raw, "iso date", "UTC").unwrap();
        let p = DateFmtProvider.prove(&a);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("3 of 3"));
    }

    #[test]
    fn parse_extracts_all_fields() {
        let raw = r#"{"format": "%d %b %Y", "explanation": "day month year",
            "expected": ["03 Feb 2001", "31 Jul 2026", "09 Dec 2026"]}"#;
        let a = DateFmtProvider.parse(raw, "x", "UTC").unwrap();
        assert_eq!(a.provider_id, "datefmt");
        assert_eq!(a.content, "%d %b %Y");
        assert_eq!(a.explanation, "day month year");
        assert_eq!(
            a.extra["expected"],
            json!(["03 Feb 2001", "31 Jul 2026", "09 Dec 2026"])
        );
    }

    #[test]
    fn parse_rejects_missing_or_empty_format() {
        assert!(DateFmtProvider
            .parse(r#"{"explanation": "no format"}"#, "", "UTC")
            .is_err());
        assert!(DateFmtProvider
            .parse(r#"{"format": "   "}"#, "", "UTC")
            .is_err());
        assert!(DateFmtProvider.parse("no json here", "", "UTC").is_err());
    }

    #[test]
    fn parse_rejects_multiline_format() {
        // Whitespace inside a date format is rendered output — collapsing it
        // would change the artifact, so a control character is a hard reject.
        let raw = r#"{"format": "%Y-%m-%d\n%H:%M", "expected": ["a", "b", "c"]}"#;
        let err = DateFmtProvider.parse(raw, "", "UTC").unwrap_err();
        assert!(err.to_string().contains("one line"), "{err}");
    }

    #[test]
    fn parse_survives_fenced_output() {
        let raw =
            "```json\n{\"format\": \"%Y\", \"expected\": [\"2001\", \"2026\", \"2026\"]}\n```";
        assert_eq!(DateFmtProvider.parse(raw, "", "UTC").unwrap().content, "%Y");
    }

    #[test]
    fn parse_missing_expected_proves_unverified() {
        let raw = r#"{"format": "%Y", "explanation": "year only"}"#;
        let a = DateFmtProvider.parse(raw, "", "UTC").unwrap();
        let p = DateFmtProvider.prove(&a);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("3 expected renderings"));
    }

    #[test]
    fn detect_strftime_scores_high() {
        assert!(DateFmtProvider.detect("strftime for 2026-07-04") >= 0.5);
    }

    #[test]
    fn detect_format_phrases_score_above_threshold() {
        let p = DateFmtProvider;
        assert!(p.detect("date format like 2026-07-04 18:30") >= 0.25);
        assert!(p.detect("format dates as day, month, year") >= 0.25);
        assert!(p.detect("timestamp format with milliseconds") >= 0.25);
    }

    #[test]
    fn detect_iso8601_boosts_score() {
        assert!(DateFmtProvider.detect("date format, iso 8601") >= 0.5);
        assert!(DateFmtProvider.detect("date format yyyy-mm-dd") >= 0.5);
    }

    #[test]
    fn detect_schedule_input_stays_low() {
        // CRITICAL: clock times and "every ..." are cron's, even though they
        // look date-shaped.
        let p = DateFmtProvider;
        assert!(p.detect("every friday at 6pm") < 0.25);
        assert!(p.detect("daily at midnight") < 0.25);
        assert!(p.detect("format the date string every monday") < 0.25);
    }

    #[test]
    fn detect_competing_asks_stay_low() {
        let p = DateFmtProvider;
        assert!(p.detect("regex for email validation") < 0.25);
        assert!(p.detect("format date fields in this json") < 0.25);
        assert!(p.detect("date format for a sql query") < 0.25);
    }
}
