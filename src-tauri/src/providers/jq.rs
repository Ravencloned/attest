//! jq provider: plain English (+ optional pasted JSON) → a jq program, proven
//! by ACTUALLY executing it against the sample input with an embedded jq
//! engine (jaq) and comparing every emitted value against the model's stated
//! expectation. A program that can't run — or whose output differs — is never
//! shown as verified.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof, ProofLine};
use jaq_core::load::{Arena, File, Loader};
use jaq_core::{compile, data, load, Ctx, Vars};
use jaq_json::Val;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub struct JqProvider;

const KIND: &str = "jq-run";

/// Wall-clock budget for executing the program during proof. A program that
/// keeps emitting past this is reported honestly as unproven — never left to
/// wedge the UI or attested partially.
const PROVE_TIME_BUDGET: Duration = Duration::from_secs(3);

/// Proof caps: a sample bigger than this (serialized) or a program emitting
/// more values than this is refused honestly rather than proven partially.
const MAX_SAMPLE_BYTES: usize = 64 * 1024;
const MAX_OUTPUTS: usize = 100;
/// Truncation width for values shown in proof lines.
const MAX_LINE: usize = 120;

/// jaq value/data configuration: plain lookup table, no `input`/`inputs`
/// stream — a program referencing those fails compilation, which is exactly
/// what the proof should report.
type Data = data::JustLut<Val>;

impl Provider for JqProvider {
    fn id(&self) -> &'static str {
        "jq"
    }

    fn hint(&self) -> &'static str {
        "jq filter"
    }

    fn example(&self) -> &'static str {
        "jq: get all user names from this json"
    }

    fn detect(&self, input: &str) -> f32 {
        let s = input.to_ascii_lowercase();
        // Short tokens ("key", "get", "pm") must match whole words or they'd
        // fire inside e.g. "monkey", "target" or "pmap".
        let words: Vec<&str> = s
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has_word = |k: &str| words.contains(&k);

        let mut score: f32 = 0.0;
        // The user literally asked for jq.
        if has_word("jq") {
            score += 0.7;
        }
        // A bare jq path token up front (".items[0].name …").
        if leading_path_token(input) {
            score += 0.6;
        }
        // The request carries an actual JSON object/array to work on.
        if !embedded_json_values(input).is_empty() {
            score += 0.4;
        }
        if has_word("json") {
            score += 0.2;
        }
        // JSON-shaped nouns count only alongside an extraction verb — "key"
        // or "object" alone could mean anything.
        let nouns = [
            "json", "field", "fields", "key", "keys", "array", "arrays", "object", "objects",
            "values", "pluck", "pick",
        ];
        let verbs = [
            "extract",
            "extracts",
            "extracting",
            "filter",
            "filters",
            "filtering",
            "get",
            "gets",
            "select",
            "selects",
        ];
        if nouns.iter().any(|k| has_word(k)) && verbs.iter().any(|k| has_word(k)) {
            score += 0.3;
        }
        // Strong competing signals: schedules belong to cron, explicit regex
        // asks to regex — "every monday" and "regex for emails" must not
        // route here.
        let schedule = [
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
            "am",
            "pm",
        ];
        if schedule.iter().any(|k| has_word(k)) {
            score -= 0.3;
        }
        if has_word("regex") || has_word("regexp") || s.contains("regular expression") {
            score -= 0.4;
        }
        // SQL asks route to the sql provider — but penalize only its STRONG
        // markers, and never at all when the request is explicitly about
        // JSON: "select the name field from this json" is mainline jq.
        let json_signal = has_word("json") || !embedded_json_values(input).is_empty();
        let sqlish = ["sql", "upsert", "database"];
        let sql_marked = sqlish.iter().any(|k| has_word(k))
            || s.contains("group by")
            || (has_word("select") && !json_signal);
        if sql_marked {
            score -= 0.3;
        }
        // Same for explicit date-format asks.
        let datefmtish = ["strftime", "yyyy", "iso8601"];
        if datefmtish.iter().any(|k| has_word(k))
            || s.contains("date format")
            || s.contains("format date")
            || s.contains("timestamp format")
            || s.contains("date string")
            || s.contains("iso 8601")
        {
            score -= 0.3;
        }
        score.clamp(0.0, 1.0)
    }

    fn build_messages(&self, input: &str, _tz: &str) -> Vec<Message> {
        let system = "You convert a natural-language request into ONE jq program.\n\
Rules:\n\
- Portable jq only — the subset jq 1.7 and common reimplementations share. \
No `input`/`inputs`, no `env`/`$ENV`/`$__loc__`, no I/O or side effects, no \
`@csv` over arrays of objects. The program transforms exactly one input value.\n\
- `jq` is the bare program text: no surrounding quotes, no `jq` command line.\n\
- `sampleInput` is a JSON value to run the program against. CRITICAL: if the \
user's request contains a JSON sample, `sampleInput` MUST be exactly that \
JSON, unmodified — never reformat, reorder, trim or invent fields. Only when \
the user pasted no JSON may you invent a small realistic sample.\n\
- `expectedOutput` is REQUIRED: an array of ALL values the program emits for \
`sampleInput`, in order. A jq program emits a stream — one array element per \
emitted value, so a single-value program still yields a one-element array.\n\
- Keep the program as simple as the request allows.\n\
Respond with ONLY a JSON object of this exact shape:\n\
{\"jq\": \"<program>\", \"explanation\": \"<one short sentence>\", \
\"sampleInput\": <JSON value>, \"expectedOutput\": [<emitted values in order>]}";
        vec![
            Message::system(system),
            Message::user(format!("jq program for: {input}")),
        ]
    }

    fn parse(&self, raw: &str, input: &str, _tz: &str) -> AppResult<Artifact> {
        let v = crate::llm::extract_json(raw)?;
        let program = v["jq"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::MalformedOutput("model output had no `jq` field".into()))?;
        // The core rejects control characters at Accept, so a multi-line
        // program could be proven yet never inserted. Normalize HERE, before
        // proving, so the proven string is the inserted string.
        let program = if program.chars().any(char::is_control) {
            if program.contains('#') {
                // A jq `#` comment runs to end-of-line; collapsing the
                // newline would swallow the rest of the program into it.
                return Err(AppError::MalformedOutput(
                    "multi-line jq program contains a `#` comment, which cannot be \
                     safely collapsed to one line"
                        .into(),
                ));
            }
            let collapsed = program.split_whitespace().collect::<Vec<_>>().join(" ");
            if collapsed.chars().any(char::is_control) {
                return Err(AppError::MalformedOutput(
                    "jq program contains non-whitespace control characters".into(),
                ));
            }
            collapsed
        } else {
            program.to_string()
        };
        let explanation = v["explanation"].as_str().unwrap_or("").trim().to_string();
        // `sampleInput: null` is a legitimate sample; only a truly absent key
        // means "nothing to run against", so presence is recorded separately.
        let sample = v.get("sampleInput").cloned();
        let expected = v.get("expectedOutput").cloned().unwrap_or(Value::Null);
        // Proof strength depends on whose sample this is: did the user's own
        // request contain this exact JSON, or did the model invent it?
        let sample_from_user = sample.as_ref().is_some_and(|smp| {
            embedded_json_values(input)
                .iter()
                .any(|user| json_eq(user, smp))
        });

        Ok(Artifact::new("jq", program, explanation).with_extra(json!({
            "hasSampleInput": sample.is_some(),
            "sampleInput": sample.unwrap_or(Value::Null),
            "expectedOutput": expected,
            "sampleFromUser": sample_from_user,
        })))
    }

    fn prove(&self, artifact: &Artifact) -> Proof {
        let extra = &artifact.extra;
        let sample = extra["hasSampleInput"]
            .as_bool()
            .unwrap_or(false)
            .then(|| extra["sampleInput"].clone());
        prove_jq(
            &artifact.content,
            sample.as_ref(),
            &extra["expectedOutput"],
            extra["sampleFromUser"].as_bool().unwrap_or(false),
        )
    }
}

/// The real proof: compile the program with jaq, run it against the sample,
/// and compare the full output stream against the model's expectation.
fn prove_jq(
    program: &str,
    sample: Option<&Value>,
    expected: &Value,
    sample_from_user: bool,
) -> Proof {
    prove_jq_with_budget(
        program,
        sample,
        expected,
        sample_from_user,
        PROVE_TIME_BUDGET,
    )
}

/// [`prove_jq`] with an explicit time budget, so tests can exercise the
/// deadline branch without waiting the full budget out.
fn prove_jq_with_budget(
    program: &str,
    sample: Option<&Value>,
    expected: &Value,
    sample_from_user: bool,
    budget: Duration,
) -> Proof {
    let short = || format!("'{}'", truncate(program, 60));

    let Some(sample) = sample else {
        return Proof::unverified(
            KIND,
            short(),
            "The model supplied no sample input to run the program against.",
        );
    };
    let Some(expected) = expected.as_array() else {
        return Proof::unverified(
            KIND,
            short(),
            "The model supplied no expectedOutput array, so there is nothing to check the run against.",
        );
    };

    let sample_text = sample.to_string();
    if sample_text.len() > MAX_SAMPLE_BYTES {
        return Proof::unverified(
            KIND,
            short(),
            format!(
                "Sample input is {} KB — over the {} KB proof cap. Paste a smaller sample.",
                sample_text.len() / 1024,
                MAX_SAMPLE_BYTES / 1024
            ),
        );
    }

    // Parse + compile with the real engine. The prelude gives the program the
    // full jq standard library (map, select, range, …).
    let loader = Loader::new(
        jaq_core::defs()
            .chain(jaq_std::defs())
            .chain(jaq_json::defs()),
    );
    let arena = Arena::default();
    let program_file = File {
        code: program,
        path: (),
    };
    let modules = match loader.load(&arena, program_file) {
        Ok(m) => m,
        Err(errs) => {
            return Proof::unverified(
                KIND,
                short(),
                format!("Program failed to parse: {}", fmt_load_errors(errs)),
            );
        }
    };
    let filter: jaq_core::Filter<Data> = match jaq_core::Compiler::default()
        .with_funs(
            jaq_core::funs()
                .chain(jaq_std::funs())
                .chain(jaq_json::funs()),
        )
        .compile(modules)
    {
        Ok(f) => f,
        Err(errs) => {
            return Proof::unverified(
                KIND,
                short(),
                format!("Program failed to compile: {}", fmt_compile_errors(errs)),
            );
        }
    };

    // jaq's own JSON reader turns the (serde-validated) sample into a `Val`.
    let input = match jaq_json::read::parse_single(sample_text.as_bytes()) {
        Ok(v) => v,
        Err(e) => {
            return Proof::unverified(
                KIND,
                short(),
                format!("Couldn't load the sample input into the jq engine: {e}"),
            );
        }
    };

    // Run and collect the whole output stream. NOT `unwrap_valr`: on `halt`
    // it would exit this whole process — a hostile or confused program must
    // only fail its own proof.
    let ctx = Ctx::<Data>::new(&filter.lut, Vars::new([]));
    let mut got: Vec<Value> = Vec::new();
    // Wall-clock deadline: a program that yields values forever (or slowly)
    // must fail its own proof honestly rather than run unbounded. (A filter
    // step that never yields at all is caught by the command-level timeout.)
    let deadline = Instant::now() + budget;
    for r in filter.id.run((ctx, input)) {
        if Instant::now() >= deadline {
            return Proof::unverified(
                KIND,
                short(),
                format!(
                    "Program exceeded the {}s proof time budget on the sample — \
                     refusing to attest a run that did not finish.",
                    budget.as_secs()
                ),
            );
        }
        match r {
            Ok(v) => {
                if got.len() >= MAX_OUTPUTS {
                    return Proof::unverified(
                        KIND,
                        short(),
                        format!(
                            "Program emitted more than {MAX_OUTPUTS} values on the sample — \
                             refusing to prove an unbounded stream."
                        ),
                    );
                }
                // jaq's `Val` is a JSON superset (nan, byte strings, …); its
                // Display is compact JSON whenever the value IS JSON.
                match serde_json::from_str::<Value>(&v.to_string()) {
                    Ok(j) => got.push(j),
                    Err(_) => {
                        return Proof::unverified(
                            KIND,
                            short(),
                            format!(
                                "Program produced a value that isn't representable as JSON: {}",
                                truncate(&v.to_string(), MAX_LINE)
                            ),
                        );
                    }
                }
            }
            Err(exn) => {
                let msg = match exn.get_err() {
                    Ok(e) => format!("Runtime error: {e}"),
                    Err(exn) => match exn.get_halt() {
                        Ok(code) => {
                            format!("Program halted with exit code {code} before completing.")
                        }
                        Err(_) => "Program aborted with an internal jq exception.".to_string(),
                    },
                };
                return Proof::unverified(KIND, short(), msg);
            }
        }
    }

    let mut lines: Vec<ProofLine> = Vec::with_capacity(got.len().max(expected.len()) + 3);
    lines.push(ProofLine::info(
        format!("input: {}", truncate(&sample_text, MAX_LINE)),
        "the sample the program was executed against",
    ));

    let rows = got.len().max(expected.len());
    let mut mismatched = 0usize;
    for i in 0..rows {
        lines.push(match (expected.get(i), got.get(i)) {
            (Some(e), Some(g)) if json_eq(e, g) => ProofLine {
                level: None,
                ok: Some(true),
                label: truncate(&g.to_string(), MAX_LINE),
                detail: None,
            },
            (Some(e), Some(g)) => {
                mismatched += 1;
                ProofLine {
                    level: None,
                    ok: Some(false),
                    label: format!("got {}", truncate(&g.to_string(), MAX_LINE)),
                    detail: Some(format!("expected {}", truncate(&e.to_string(), MAX_LINE))),
                }
            }
            (Some(e), None) => {
                mismatched += 1;
                ProofLine {
                    level: None,
                    ok: Some(false),
                    label: "missing output".into(),
                    detail: Some(format!("expected {}", truncate(&e.to_string(), MAX_LINE))),
                }
            }
            (None, Some(g)) => {
                mismatched += 1;
                ProofLine {
                    level: None,
                    ok: Some(false),
                    label: format!(
                        "unexpected extra output {}",
                        truncate(&g.to_string(), MAX_LINE)
                    ),
                    detail: None,
                }
            }
            (None, None) => unreachable!("rows is the max of both lengths"),
        });
    }

    // Honesty about proof strength: running against invented data proves the
    // program executes, not that it fits the user's real JSON.
    if !sample_from_user {
        lines.push(ProofLine::info(
            "sample input was model-generated",
            "paste your real JSON in the request for a proof against it",
        ));
    }
    lines.push(ProofLine::info(
        "executed with jaq, a Rust jq engine",
        "near-complete jq 1.7 compatibility",
    ));

    if mismatched == 0 {
        let n = got.len();
        Proof::verified(
            KIND,
            format!(
                "program ran · {n} output value{} matched expectation",
                if n == 1 { "" } else { "s" }
            ),
            lines,
        )
    } else {
        // Proof::unverified would drop the lines — build the failing proof
        // explicitly so the user sees exactly which value diverged.
        Proof {
            verified: false,
            kind: KIND.into(),
            summary: "program ran · output did not match the model's expectation".into(),
            lines,
            error: Some(format!(
                "{mismatched} of {rows} output value{} did not match the model's expectedOutput",
                if rows == 1 { "" } else { "s" }
            )),
        }
    }
}

/// ".foo", ".[0]", ".items[2].name" as the first token — a bare jq path is a
/// strong jq signal on its own. Digits are excluded so a leading decimal
/// like ".5" doesn't count.
fn leading_path_token(input: &str) -> bool {
    let mut chars = input.trim_start().chars();
    chars.next() == Some('.')
        && matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '[')
}

/// Balanced-delimiter scan for JSON objects/arrays embedded in free text (the
/// counterpart of `llm::find_balanced_object`, which is private and
/// object-only). Returns every parseable candidate so callers can ask "did
/// the user paste this exact JSON?" without guessing which span they meant.
/// Bounded three ways so `detect()` stays O(input + budget) even on
/// adversarial pastes (e.g. hundreds of thousands of unbalanced braces, where
/// naive rescanning would be O(n²)): a cap on values found, a cap on candidate
/// spans attempted, and a total byte-step budget across all candidate scans.
/// Exhausting any bound returns what was found so far — callers only lose
/// recall, never correctness.
pub(crate) fn embedded_json_values(s: &str) -> Vec<Value> {
    const MAX_CANDIDATES: usize = 8;
    const MAX_ATTEMPTS: usize = 64;
    const SCAN_BUDGET: usize = 1_000_000;
    let bytes = s.as_bytes();
    let mut found = Vec::new();
    let mut start_at = 0;
    let mut attempts = 0usize;
    let mut budget = SCAN_BUDGET;
    while let Some(rel) = s[start_at..].find(['{', '[']) {
        let start = start_at + rel;
        attempts += 1;
        let open = bytes[start];
        let close = if open == b'{' { b'}' } else { b']' };
        let mut next = start + 1;
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        for (i, &b) in bytes.iter().enumerate().skip(start) {
            if budget == 0 {
                return found;
            }
            budget -= 1;
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
                continue;
            }
            match b {
                b'"' => in_string = true,
                _ if b == open => depth += 1,
                _ if b == close => {
                    depth -= 1;
                    if depth == 0 {
                        if let Ok(v) = serde_json::from_str::<Value>(&s[start..=i]) {
                            found.push(v);
                            // A parsed span's insides were consumed; don't
                            // re-report its nested arrays/objects.
                            next = i + 1;
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
        if found.len() >= MAX_CANDIDATES || attempts >= MAX_ATTEMPTS {
            break;
        }
        start_at = next;
    }
    found
}

/// jq equality semantics for the comparison: `1` and `1.0` are the same
/// number, and object key order is irrelevant.
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            x == y || matches!((x.as_f64(), y.as_f64()), (Some(p), Some(q)) if p == q)
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, p)| y.get(k).is_some_and(|q| json_eq(p, q)))
        }
        _ => a == b,
    }
}

/// Truncate for a proof line, so one huge value can't blow up the panel.
fn truncate(s: &str, max: usize) -> String {
    let mut t: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        t.push('…');
    }
    t
}

fn found_snippet(found: &str) -> String {
    let found = found.trim();
    if found.is_empty() {
        "end of program".to_string()
    } else {
        format!("'{}'", truncate(found, 24))
    }
}

fn fmt_load_errors(errs: load::Errors<&str, ()>) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (_file, err) in errs {
        match err {
            load::Error::Io(xs) => parts.extend(
                xs.into_iter()
                    .map(|(path, e)| format!("io error at '{path}': {e}")),
            ),
            load::Error::Lex(xs) => parts.extend(xs.into_iter().map(|(expect, found)| {
                format!(
                    "expected {}, found {}",
                    expect.as_str(),
                    found_snippet(found)
                )
            })),
            load::Error::Parse(xs) => parts.extend(xs.into_iter().map(|(expect, found)| {
                format!(
                    "expected {}, found {}",
                    expect.as_str(),
                    found_snippet(found)
                )
            })),
        }
    }
    parts.join("; ")
}

fn fmt_compile_errors(errs: compile::Errors<&str, ()>) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (_file, undefs) in errs {
        parts.extend(
            undefs
                .into_iter()
                .map(|(name, undef)| format!("undefined {} `{}`", undef.as_str(), name)),
        );
    }
    parts.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Proof with a user-supplied sample (the common, strongest case).
    fn prove(program: &str, sample: Value, expected: Value) -> Proof {
        prove_jq(program, Some(&sample), &expected, true)
    }

    #[test]
    fn identity_program_is_verified() {
        let p = prove(".", json!({"a": 1}), json!([{"a": 1}]));
        assert!(p.verified);
        assert!(p.error.is_none());
        assert!(p.summary.contains("1 output value matched expectation"));
        // input info + 1 ok line + engine info.
        assert_eq!(p.lines.len(), 3);
        assert_eq!(p.lines[0].ok, None);
        assert!(p.lines[0].label.contains(r#"{"a":1}"#));
        assert_eq!(p.lines[1].ok, Some(true));
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok.is_none() && l.label.contains("jaq")));
    }

    #[test]
    fn field_access_is_verified() {
        let p = prove(".name", json!({"name": "Ada"}), json!(["Ada"]));
        assert!(p.verified);
        assert_eq!(p.lines[1].label, "\"Ada\"");
    }

    #[test]
    fn array_map_yields_multi_value_stream() {
        let p = prove(
            ".[] | .id",
            json!([{"id": 1}, {"id": 2}, {"id": 3}]),
            json!([1, 2, 3]),
        );
        assert!(p.verified);
        assert!(p.summary.contains("3 output values"));
        assert_eq!(p.lines.iter().filter(|l| l.ok == Some(true)).count(), 3);
    }

    #[test]
    fn select_filter_is_verified() {
        let p = prove(".[] | select(. > 2)", json!([1, 2, 3, 4]), json!([3, 4]));
        assert!(p.verified);
        assert_eq!(p.lines.iter().filter(|l| l.ok == Some(true)).count(), 2);
    }

    #[test]
    fn empty_stream_matches_empty_expectation() {
        let p = prove(".[] | select(. > 10)", json!([1, 2]), json!([]));
        assert!(p.verified);
        assert!(p.summary.contains("0 output values"));
    }

    #[test]
    fn parse_error_is_unverified() {
        let p = prove(".foo[", json!({}), json!([]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("failed to parse"));
        assert!(p.lines.is_empty());
    }

    #[test]
    fn undefined_filter_is_unverified() {
        let p = prove("frobnicate", json!({}), json!([]));
        assert!(!p.verified);
        let err = p.error.unwrap();
        assert!(err.contains("failed to compile"), "{err}");
        assert!(err.contains("undefined"), "{err}");
    }

    #[test]
    fn runtime_error_is_unverified() {
        let p = prove(". + \"a\"", json!(1), json!([]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("Runtime error"));
    }

    #[test]
    fn halt_is_reported_not_executed() {
        // `unwrap_valr` would std::process::exit here — the proof must
        // survive and report the halt instead.
        let p = prove("halt", json!(null), json!([]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("halted"));
    }

    #[test]
    fn mismatch_fails_proof_but_keeps_lines() {
        let p = prove(".a", json!({"a": 1}), json!([2]));
        assert!(!p.verified);
        assert!(p.summary.contains("did not match"));
        assert!(p.error.unwrap().contains("1 of 1"));
        let bad = p.lines.iter().find(|l| l.ok == Some(false)).unwrap();
        assert!(bad.label.contains("got 1"));
        assert_eq!(bad.detail.as_deref(), Some("expected 2"));
    }

    #[test]
    fn extra_output_is_flagged() {
        let p = prove(".[]", json!([1, 2]), json!([1]));
        assert!(!p.verified);
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok == Some(false) && l.label.contains("unexpected extra output 2")));
    }

    #[test]
    fn missing_output_is_flagged() {
        let p = prove(".[]", json!([1]), json!([1, 2]));
        assert!(!p.verified);
        let bad = p.lines.iter().find(|l| l.ok == Some(false)).unwrap();
        assert_eq!(bad.label, "missing output");
        assert_eq!(bad.detail.as_deref(), Some("expected 2"));
    }

    #[test]
    fn missing_sample_is_unverified() {
        let p = prove_jq(".", None, &json!([1]), false);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("no sample input"));
    }

    #[test]
    fn missing_expected_output_is_unverified() {
        let p = prove_jq(".", Some(&json!(1)), &json!("nope"), true);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("expectedOutput"));
    }

    #[test]
    fn oversized_sample_is_unverified() {
        let big = json!("x".repeat(MAX_SAMPLE_BYTES + 1024));
        let p = prove(".", big.clone(), json!([big]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("proof cap"));
    }

    #[test]
    fn unbounded_output_is_unverified() {
        let p = prove("range(0; 1000)", json!(null), json!([]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("100"));
    }

    #[test]
    fn exhausted_time_budget_is_unverified() {
        // A zero budget trips the deadline on the very first output — same
        // branch a genuinely slow program hits after the real 3s budget.
        let p = prove_jq_with_budget(
            ".[]",
            Some(&json!([1, 2])),
            &json!([1, 2]),
            true,
            Duration::ZERO,
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("time budget"));
    }

    #[test]
    fn integer_and_float_expectations_are_equal() {
        // jq semantics: 1 == 1.0; the model often writes one, jaq the other.
        let p = prove(".a", json!({"a": 1}), json!([1.0]));
        assert!(p.verified);
    }

    #[test]
    fn model_generated_sample_is_flagged() {
        let p = prove_jq(".a", Some(&json!({"a": 1})), &json!([1]), false);
        assert!(p.verified);
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok.is_none() && l.label.contains("model-generated")));
    }

    #[test]
    fn user_sample_has_no_model_generated_note() {
        let p = prove(".a", json!({"a": 1}), json!([1]));
        assert!(p.verified);
        assert!(!p.lines.iter().any(|l| l.label.contains("model-generated")));
    }

    #[test]
    fn long_values_are_truncated_in_lines() {
        let long = json!("y".repeat(300));
        let p = prove(".", long.clone(), json!([long]));
        assert!(p.verified);
        assert!(p.lines[1].label.ends_with('…'));
        assert!(p.lines[1].label.chars().count() <= MAX_LINE + 1);
    }

    #[test]
    fn prove_reads_extra_end_to_end() {
        let raw = r#"{"jq": ".a", "explanation": "picks a",
            "sampleInput": {"a": 5}, "expectedOutput": [5]}"#;
        let a = JqProvider
            .parse(raw, r#"get .a from {"a": 5}"#, "UTC")
            .unwrap();
        let p = JqProvider.prove(&a);
        assert!(p.verified);
        // The sample came from the user's own input — no honesty caveat.
        assert!(!p.lines.iter().any(|l| l.label.contains("model-generated")));
    }

    #[test]
    fn parse_extracts_all_fields() {
        let raw = r#"{"jq": ".[] | .id", "explanation": "ids in order",
            "sampleInput": [{"id": 1}], "expectedOutput": [1]}"#;
        let a = JqProvider.parse(raw, "get the ids", "UTC").unwrap();
        assert_eq!(a.provider_id, "jq");
        assert_eq!(a.content, ".[] | .id");
        assert_eq!(a.explanation, "ids in order");
        assert_eq!(a.extra["hasSampleInput"], true);
        assert_eq!(a.extra["sampleInput"], json!([{"id": 1}]));
        assert_eq!(a.extra["expectedOutput"], json!([1]));
        assert_eq!(a.extra["sampleFromUser"], false);
    }

    #[test]
    fn parse_marks_sample_from_user() {
        let raw =
            r#"{"jq": ".a", "explanation": "", "sampleInput": {"a": 1}, "expectedOutput": [1]}"#;
        let a = JqProvider
            .parse(raw, r#"get a from {"a": 1} please"#, "UTC")
            .unwrap();
        assert_eq!(a.extra["sampleFromUser"], true);
    }

    #[test]
    fn parse_flags_missing_sample() {
        let raw = r#"{"jq": ".", "explanation": "", "expectedOutput": []}"#;
        let a = JqProvider.parse(raw, "identity", "UTC").unwrap();
        assert_eq!(a.extra["hasSampleInput"], false);
        // And the proof reports it honestly.
        let p = JqProvider.prove(&a);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("no sample input"));
    }

    #[test]
    fn parse_survives_fenced_output() {
        let raw = "```json\n{\"jq\": \".x\", \"sampleInput\": 1, \"expectedOutput\": []}\n```";
        assert_eq!(JqProvider.parse(raw, "", "UTC").unwrap().content, ".x");
    }

    #[test]
    fn parse_collapses_multiline_program_before_proving() {
        // Core rejects control characters at Accept — the proven program must
        // already be the single-line string that will actually be inserted.
        let raw = r#"{"jq": ".a\n  | .b", "explanation": "",
            "sampleInput": {"a": {"b": 1}}, "expectedOutput": [1]}"#;
        let a = JqProvider.parse(raw, "", "UTC").unwrap();
        assert_eq!(a.content, ".a | .b");
        assert!(JqProvider.prove(&a).verified);
    }

    #[test]
    fn parse_rejects_multiline_program_with_comment() {
        // A `#` comment runs to end-of-line; collapsing the newline would
        // swallow `| .b` into the comment.
        let raw = r#"{"jq": ".a # pick a\n| .b", "sampleInput": {}, "expectedOutput": []}"#;
        let err = JqProvider.parse(raw, "", "UTC").unwrap_err();
        assert!(err.to_string().contains('#'), "{err}");
    }

    #[test]
    fn parse_rejects_non_whitespace_control_characters() {
        let raw = "{\"jq\": \".a\\u0007\\n| .b\", \"sampleInput\": {}, \"expectedOutput\": []}";
        assert!(JqProvider.parse(raw, "", "UTC").is_err());
    }

    #[test]
    fn parse_rejects_missing_or_empty_program() {
        assert!(JqProvider
            .parse(r#"{"explanation": "no program"}"#, "", "UTC")
            .is_err());
        assert!(JqProvider.parse(r#"{"jq": "   "}"#, "", "UTC").is_err());
        assert!(JqProvider.parse("no json here", "", "UTC").is_err());
    }

    #[test]
    fn embedded_json_finds_object_in_prose() {
        let vals = embedded_json_values(r#"pluck the ids out of [{"id": 1}, {"id": 2}] thanks"#);
        assert!(vals.iter().any(|v| *v == json!([{"id": 1}, {"id": 2}])));
    }

    #[test]
    fn embedded_json_finds_candidates_past_a_path_token() {
        // ".[0]" contains "[0]", which parses — the real sample later in the
        // input must still be found as a candidate.
        let vals = embedded_json_values(".[0] of [1, 2, 3]");
        assert!(vals.iter().any(|v| *v == json!([1, 2, 3])));
    }

    #[test]
    fn embedded_json_skips_non_json_braces() {
        assert!(embedded_json_values("plain text, no json").is_empty());
        assert!(embedded_json_values("{not json} and {unbalanced").is_empty());
        let vals = embedded_json_values(r#"{not json} then {"a": 1}"#);
        assert!(vals.iter().any(|v| *v == json!({"a": 1})));
    }

    #[test]
    fn embedded_json_scan_is_budgeted_on_adversarial_input() {
        // 300k unbalanced opens would cost ~45 billion byte-steps with naive
        // rescanning; the scan budget makes this return almost instantly.
        let hostile = "[".repeat(300_000);
        assert!(embedded_json_values(&hostile).is_empty());
        // Exhausting the budget mid-scan keeps values already found.
        let mut input = String::from(r#"{"a": 1} "#);
        input.push_str(&"{".repeat(300_000));
        assert_eq!(embedded_json_values(&input), vec![json!({"a": 1})]);
    }

    #[test]
    fn detect_jq_word_scores_high() {
        assert!(JqProvider.detect("jq to get the user ids") >= 0.5);
    }

    #[test]
    fn detect_leading_path_token_scores_high() {
        assert!(JqProvider.detect(".items[0].name from this json") >= 0.5);
        // A leading decimal is not a path token.
        assert!(JqProvider.detect(".5 stars for everything") < 0.25);
    }

    #[test]
    fn detect_json_extraction_scores_above_threshold() {
        // The mirror of regex's "extract … field … json" routing test.
        assert!(JqProvider.detect("extract the name field from this json") >= 0.25);
    }

    #[test]
    fn detect_embedded_json_scores_above_threshold() {
        assert!(JqProvider.detect(r#"get the ids from [{"id": 1}, {"id": 2}]"#) >= 0.25);
    }

    #[test]
    fn detect_cron_input_stays_low() {
        assert!(JqProvider.detect("every friday at 6pm") < 0.25);
    }

    #[test]
    fn detect_regex_input_stays_low() {
        assert!(JqProvider.detect("regex for email validation") < 0.25);
        assert!(JqProvider.detect("regular expression to extract the key field") < 0.25);
    }

    #[test]
    fn detect_schedule_dominated_input_stays_low() {
        assert!(JqProvider.detect("get the daily schedule field from json") < 0.25);
    }

    #[test]
    fn json_eq_ignores_key_order_and_number_form() {
        assert!(json_eq(
            &json!({"a": 1, "b": 2.0}),
            &json!({"b": 2, "a": 1.0})
        ));
        assert!(!json_eq(&json!({"a": 1}), &json!({"a": 2})));
        assert!(!json_eq(&json!([1, 2]), &json!([2, 1])));
    }
}
