//! regex provider: plain English → a regular expression, proven by ACTUALLY
//! compiling it (fancy-regex) and running it against concrete test cases the
//! model must supply. A pattern whose tests can't run is unverified; a pattern
//! whose tests fail is shown failing, line by line — never faked.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof, ProofLine};
use serde::Deserialize;
use serde_json::json;

pub struct RegexProvider;

const KIND: &str = "regex-tests";

/// One model-supplied test case. `shouldMatch` mirrors the IPC/JSON casing.
#[derive(Debug, Deserialize)]
struct TestCase {
    text: String,
    #[serde(rename = "shouldMatch")]
    should_match: bool,
}

impl Provider for RegexProvider {
    fn id(&self) -> &'static str {
        "regex"
    }

    fn hint(&self) -> &'static str {
        "regular expression"
    }

    fn example(&self) -> &'static str {
        "regex for emails on my domain"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["re"]
    }

    fn detect(&self, input: &str) -> f32 {
        let s = input.to_ascii_lowercase();
        // Short tokens ("match", "ip", "key") must match whole words or they'd
        // fire inside e.g. "rematch", "dispatch" or "monkey".
        let words: Vec<&str> = s
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has_word = |k: &str| words.contains(&k);

        let mut score: f32 = 0.0;
        // The user literally asked for a regex.
        if has_word("regex") || has_word("regexp") || s.contains("regular expression") {
            score += 0.7;
        }
        if has_word("pattern") || has_word("patterns") {
            score += 0.25;
        }
        let verbs = [
            "match",
            "matches",
            "matching",
            "capture",
            "captures",
            "extract",
            "extracts",
            "validate",
            "validates",
            "validation",
        ];
        let verby = verbs.iter().any(|k| has_word(k));
        if verby {
            score += 0.2;
        }
        if s.contains("starts with")
            || s.contains("ends with")
            || s.contains("begins with")
            || has_word("contains")
        {
            score += 0.15;
        }
        // Classic regex targets count only alongside another regex signal —
        // "email" alone could mean anything.
        let targets = [
            "email",
            "emails",
            "url",
            "urls",
            "phone",
            "ip",
            "ipv4",
            "ipv6",
            "uuid",
            "hex",
            "digits",
            "whitespace",
        ];
        if targets.iter().any(|k| has_word(k)) && score > 0.0 {
            score += 0.2;
        }
        // Strong competing signals: schedules belong to cron, JSON fields to
        // jq — "every monday" and "extract the name field from this json"
        // must not route here.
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
        let jsonish = ["json", "jq", "field", "fields", "key", "keys"];
        if jsonish.iter().any(|k| has_word(k)) {
            score -= 0.3;
        }
        // SQL and date-format asks have their own providers now — penalize
        // their explicit signals symmetrically.
        let sqlish = [
            "sql", "query", "select", "table", "tables", "join", "database", "db", "upsert",
        ];
        if sqlish.iter().any(|k| has_word(k)) || s.contains("group by") || s.contains("order by") {
            score -= 0.3;
        }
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
        let system = "You convert a natural-language description into ONE regular expression.\n\
Rules:\n\
- Target dialect: the common PCRE-style subset that works identically in \
JavaScript and Python. No possessive quantifiers, no recursion, no conditionals.\n\
- `pattern` is the bare regex: no surrounding slashes, no inline flag groups.\n\
- `flags` is a subset of the letters i, m, s — or an empty string. Non-empty \
flags are folded into the delivered pattern as an inline `(?flags)` group \
(Python/PCRE style; JavaScript's RegExp rejects inline groups), so prefer an \
empty `flags` whenever the pattern itself can express the intent.\n\
- Provide 3 to 6 `tests`. They MUST include at least one \"shouldMatch\": true \
case AND at least one \"shouldMatch\": false case.\n\
- If the user gave concrete example strings, include each of them VERBATIM as \
a test with the correct expectation.\n\
- Keep the pattern as simple as the request allows; anchor only when asked or \
clearly implied.\n\
Respond with ONLY a JSON object of this exact shape:\n\
{\"pattern\": \"<regex, no surrounding slashes>\", \"flags\": \"<subset of i m s, or empty>\", \
\"explanation\": \"<one short sentence>\", \
\"tests\": [{\"text\": \"<sample>\", \"shouldMatch\": true}, {\"text\": \"<sample>\", \"shouldMatch\": false}]}";
        vec![
            Message::system(system),
            Message::user(format!("Regex for: {input}")),
        ]
    }

    fn parse(&self, raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
        let v = crate::llm::extract_json(raw)?;
        let pattern = v["pattern"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::MalformedOutput("model output had no `pattern` field".into())
            })?;
        let flags = v["flags"].as_str().unwrap_or("").trim().to_string();
        // Validate flags HERE, not at proof time: they are folded into the
        // artifact content below, and a stray letter must never silently
        // change the delivered pattern's meaning.
        if let Some(bad) = flags.chars().find(|c| !"ims".contains(*c)) {
            return Err(AppError::MalformedOutput(format!(
                "unsupported regex flag '{bad}' (only i, m and s are supported)"
            )));
        }
        let explanation = v["explanation"].as_str().unwrap_or("").trim().to_string();
        // Anything that isn't an array is stored as [] — prove() then reports
        // "no test cases" honestly instead of guessing at malformed shapes.
        let tests = if v["tests"].is_array() {
            v["tests"].clone()
        } else {
            json!([])
        };

        // Fold flags into the content itself: what gets inserted/copied is
        // artifact.content, so the proof must attest THAT string, byte for
        // byte — not a bare pattern the flags would be re-applied to later.
        // `flags` stays in extra for display only.
        let content = if flags.is_empty() {
            pattern.to_string()
        } else {
            format!("(?{flags}){pattern}")
        };

        Ok(Artifact::new("regex", content, explanation)
            .with_extra(json!({ "flags": flags, "tests": tests })))
    }

    fn prove(&self, artifact: &Artifact) -> Proof {
        let flags = artifact.extra["flags"].as_str().unwrap_or("");
        // Malformed entries fail the whole deserialization → zero tests →
        // unverified; we never prove against tests we couldn't read.
        let tests: Vec<TestCase> =
            serde_json::from_value(artifact.extra["tests"].clone()).unwrap_or_default();
        prove_regex(&artifact.content, flags, &tests)
    }
}

/// The real proof: compile `pattern` — which IS `artifact.content`, the exact
/// string that will be inserted/copied — and run every test case through
/// fancy-regex, comparing each outcome against the stated expectation. Flags
/// were already folded into the content at parse time; re-wrapping here would
/// attest a different regex than the one delivered. `flags` is display-only:
/// when non-empty it adds a JavaScript-portability note to the proof.
fn prove_regex(pattern: &str, flags: &str, tests: &[TestCase]) -> Proof {
    let re = match fancy_regex::Regex::new(pattern) {
        Ok(r) => r,
        Err(e) => {
            return Proof::unverified(
                KIND,
                format!("'{pattern}'"),
                format!("Pattern failed to compile: {e}"),
            );
        }
    };

    if tests.is_empty() {
        return Proof::unverified(
            KIND,
            format!("'{pattern}'"),
            "no test cases to prove against",
        );
    }

    let mut lines: Vec<ProofLine> = Vec::with_capacity(tests.len() + 1);
    let mut passed = 0usize;
    for t in tests {
        let found = match re.find(&t.text) {
            Ok(f) => f,
            Err(e) => {
                // e.g. backtrack limit exceeded — the run didn't finish, so
                // there is nothing we can honestly attest to.
                return Proof::unverified(
                    KIND,
                    format!("'{pattern}'"),
                    format!("Regex engine error while testing {}: {e}", quote(&t.text)),
                );
            }
        };
        if found.is_some() == t.should_match {
            passed += 1;
        }
        lines.push(match (t.should_match, found) {
            (true, Some(m)) => ProofLine {
                level: None,
                ok: Some(true),
                label: format!("matched {}", quote(&t.text)),
                // The span only adds information on a partial match.
                detail: (m.as_str() != t.text)
                    .then(|| format!("matched span: {}", quote(m.as_str()))),
            },
            (true, None) => ProofLine {
                level: None,
                ok: Some(false),
                label: format!("failed to match {}", quote(&t.text)),
                detail: Some("expected a match, found none".into()),
            },
            (false, None) => ProofLine {
                level: None,
                ok: Some(true),
                label: format!("correctly rejected {}", quote(&t.text)),
                detail: None,
            },
            (false, Some(m)) => ProofLine {
                level: None,
                ok: Some(false),
                label: format!("wrongly matched {}", quote(&t.text)),
                detail: Some(format!(
                    "expected no match, but {} matched",
                    quote(m.as_str())
                )),
            },
        });
    }

    if !flags.is_empty() {
        // A warning, not a note: pasting this into `new RegExp()` is a hard
        // SyntaxError, and the user must not miss that.
        lines.push(ProofLine::warn(
            format!("flags folded in as (?{flags}) — Python/PCRE style"),
            format!(
                "JavaScript RegExp rejects inline flag groups: drop the leading \
                 (?{flags}) and use /pattern/{flags} instead"
            ),
        ));
    }
    if backtracking_prone(pattern) {
        // Only genuinely risky shapes earn this — stamping it on every \d+
        // would dilute what the green badge means.
        lines.push(ProofLine::warn(
            "pattern has backtracking-prone constructs",
            "a quantified group containing a quantifier/alternation (or a \
             backreference) can blow up on hostile input — verify \
             catastrophic-backtracking risk yourself",
        ));
    }
    lines.push(ProofLine::plain(
        "proven with fancy-regex; PCRE-style syntax",
    ));

    let total = tests.len();
    let summary = format!("{passed}/{total} test cases pass · engine: Rust fancy-regex");
    if passed == total {
        Proof::verified(KIND, summary, lines)
    } else {
        // Proof::unverified would drop the lines — build the failing proof
        // explicitly so the user sees exactly which case failed.
        Proof {
            verified: false,
            kind: KIND.into(),
            summary,
            lines,
            error: Some(format!(
                "{} of {total} test case{} did not behave as expected",
                total - passed,
                if total == 1 { "" } else { "s" }
            )),
        }
    }
}

/// Quote a sample for a proof line, truncating so one long test string can't
/// blow up the proof panel.
fn quote(text: &str) -> String {
    const MAX: usize = 48;
    let mut t: String = text.chars().take(MAX).collect();
    if text.chars().count() > MAX {
        t.push('…');
    }
    format!("\"{t}\"")
}

/// Cheap syntactic screen for backtracking-prone shapes: a `*`/`+`/`{`-
/// quantified group whose body contains a quantifier or alternation, or any
/// backreference. Escapes and character classes are skipped so `[+*]+` or
/// `\(` can't false-positive. Heuristic by design — it gates a warning, not
/// the proof itself.
fn backtracking_prone(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut stack: Vec<bool> = Vec::new(); // does this group body contain * + { or | ?
    let mut in_class = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            // A backreference ..\9 anywhere is prone.
            if matches!(bytes.get(i + 1), Some(d) if d.is_ascii_digit() && *d != b'0') {
                return true;
            }
            i += 2;
            continue;
        }
        if in_class {
            if b == b']' {
                in_class = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'[' => in_class = true,
            b'(' => stack.push(false),
            b'*' | b'+' | b'{' | b'|' => {
                if let Some(top) = stack.last_mut() {
                    *top = true;
                }
            }
            // '?' is a quantifier too ((a?)* is a ReDoS shape) — but only when
            // it does NOT open a group construct like (?: (?= (?! (?i) (?P<,
            // which always follow '(' directly.
            b'?' if i == 0 || bytes[i - 1] != b'(' => {
                if let Some(top) = stack.last_mut() {
                    *top = true;
                }
            }
            b')' => {
                let body_quantified = stack.pop().unwrap_or(false);
                // '?' is deliberately NOT here: an optional group runs at most
                // once, so `(a+)?` cannot backtrack catastrophically — only a
                // group that truly repeats (* + {n,}) can.
                let group_quantified =
                    matches!(bytes.get(i + 1), Some(b'*') | Some(b'+') | Some(b'{'));
                if body_quantified && group_quantified {
                    return true;
                }
                // Both a quantified group and any quantifier nested inside it
                // count as quantifier content for the parent — `((a+)b)*`
                // must trip on the outer close.
                if group_quantified || body_quantified {
                    if let Some(top) = stack.last_mut() {
                        *top = true;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tc(text: &str, should_match: bool) -> TestCase {
        TestCase {
            text: text.into(),
            should_match,
        }
    }

    #[test]
    fn all_passing_tests_are_verified() {
        let tests = [
            tc("user@example.com", true),
            tc("not-an-email", false),
            tc("a.b@c.io", true),
        ];
        let p = prove_regex(r"[a-z.]+@[a-z]+\.[a-z]+", "", &tests);
        assert!(p.verified);
        assert!(p.error.is_none());
        assert!(p.summary.contains("3/3 test cases pass"));
        assert!(p.summary.contains("fancy-regex"));
        // 3 test lines + 1 engine info line.
        assert_eq!(p.lines.len(), 4);
        assert_eq!(
            p.lines.iter().filter(|l| l.ok == Some(true)).count(),
            3,
            "every test line must be ok"
        );
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok.is_none() && l.label.contains("fancy-regex")));
    }

    #[test]
    fn failing_expectation_fails_proof_but_keeps_lines() {
        let tests = [tc("abc", true), tc("xyz", true)];
        let p = prove_regex("^a", "", &tests);
        assert!(!p.verified);
        assert!(p.error.is_some());
        assert!(p.summary.contains("1/2 test cases pass"));
        // Lines are preserved so the user sees exactly which case failed.
        assert_eq!(p.lines.len(), 3);
        assert_eq!(p.lines[0].ok, Some(true));
        assert_eq!(p.lines[1].ok, Some(false));
        assert!(p.lines[1].label.contains("xyz"));
    }

    #[test]
    fn wrongly_matching_negative_case_fails_proof() {
        let p = prove_regex("[a-z]+", "", &[tc("hello", true), tc("nope", false)]);
        assert!(!p.verified);
        assert!(p.lines[1].label.contains("wrongly matched"));
    }

    #[test]
    fn compile_failure_is_unverified() {
        let p = prove_regex("(unclosed", "", &[tc("x", true)]);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("failed to compile"));
        assert!(p.lines.is_empty());
    }

    #[test]
    fn zero_tests_is_unverified() {
        let p = prove_regex("[a-z]+", "", &[]);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("no test cases"));
    }

    #[test]
    fn inline_flag_group_in_content_is_applied() {
        let tests = [tc("HELLO world", true), tc("goodbye", false)];
        // Flags live inside the content itself; the `flags` argument is
        // display-only and must not change what is compiled.
        assert!(prove_regex("(?i)hello", "i", &tests).verified);
        assert!(!prove_regex("hello", "i", &tests).verified);
    }

    #[test]
    fn flagged_proof_carries_javascript_note() {
        let tests = [tc("HELLO", true), tc("nope", false)];
        let p = prove_regex("(?i)hello", "i", &tests);
        assert!(p.verified);
        let note = p
            .lines
            .iter()
            .find(|l| l.ok.is_none() && l.label.contains("(?i)"))
            .expect("flagged proof must carry the inline-flags note");
        assert!(note.detail.as_deref().unwrap().contains("/pattern/i"));
        // Unflagged proofs carry no such note.
        let p = prove_regex("hello", "", &[tc("hello", true), tc("nope", false)]);
        assert!(!p.lines.iter().any(|l| l.label.contains("folded")));
    }

    #[test]
    fn parse_rejects_unknown_flags() {
        let raw = r#"{"pattern": "hello", "flags": "gx", "tests": [{"text": "hello", "shouldMatch": true}]}"#;
        let err = RegexProvider.parse(raw, "", "UTC").unwrap_err();
        assert!(err.to_string().contains("flag"), "{err}");
    }

    #[test]
    fn lookahead_syntax_is_supported() {
        let tests = [tc("foobar", true), tc("foobaz", false)];
        assert!(prove_regex("foo(?=bar)", "", &tests).verified);
    }

    #[test]
    fn partial_match_span_is_shown() {
        let p = prove_regex(
            r"\d+",
            "",
            &[tc("order 42 shipped", true), tc("none", false)],
        );
        assert!(p.verified);
        assert_eq!(p.lines[0].detail.as_deref(), Some("matched span: \"42\""));
    }

    #[test]
    fn prove_reads_flags_and_tests_from_extra() {
        // Content carries the folded flags; extra["flags"] is display-only.
        let artifact =
            Artifact::new("regex", "(?i)hello", "greeting").with_extra(serde_json::json!({
                "flags": "i",
                "tests": [
                    {"text": "HELLO", "shouldMatch": true},
                    {"text": "nope", "shouldMatch": false},
                ],
            }));
        let p = RegexProvider.prove(&artifact);
        assert!(p.verified);
        assert!(p.summary.contains("2/2"));
    }

    #[test]
    fn proven_regex_is_byte_identical_to_inserted_content() {
        // Regression: the proof must attest EXACTLY the string the user gets.
        // parse() folds flags into content, and prove() compiles content
        // as-is — so the standalone-compiled content must reproduce the
        // proven behavior (here: only matching thanks to the folded (?i)).
        let raw = r#"{"pattern": "hello", "flags": "i", "explanation": "greeting",
            "tests": [{"text": "HELLO", "shouldMatch": true}, {"text": "goodbye", "shouldMatch": false}]}"#;
        let a = RegexProvider.parse(raw, "greeting", "UTC").unwrap();
        assert_eq!(a.content, "(?i)hello");
        assert_eq!(a.extra["flags"], "i");
        let p = RegexProvider.prove(&a);
        assert!(p.verified, "proof error: {:?}", p.error);
        // The delivered string, compiled on its own, behaves as attested.
        let delivered = fancy_regex::Regex::new(&a.content).unwrap();
        assert!(delivered.find("HELLO").unwrap().is_some());
        assert!(delivered.find("goodbye").unwrap().is_none());
    }

    #[test]
    fn malformed_tests_in_extra_are_unverified() {
        let artifact = Artifact::new("regex", "hello", "")
            .with_extra(serde_json::json!({ "flags": "", "tests": [{"text": "no expectation"}] }));
        let p = RegexProvider.prove(&artifact);
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("no test cases"));
    }

    #[test]
    fn parse_extracts_all_fields() {
        let raw = r#"{"pattern": "[a-z]+", "flags": "i", "explanation": "lowercase letters",
            "tests": [{"text": "abc", "shouldMatch": true}, {"text": "123", "shouldMatch": false}]}"#;
        let a = RegexProvider.parse(raw, "letters", "UTC").unwrap();
        assert_eq!(a.provider_id, "regex");
        // Flags are folded into the deliverable content at parse time.
        assert_eq!(a.content, "(?i)[a-z]+");
        assert_eq!(a.explanation, "lowercase letters");
        assert_eq!(a.extra["flags"], "i");
        assert_eq!(a.extra["tests"].as_array().unwrap().len(), 2);
        assert_eq!(a.extra["tests"][1]["shouldMatch"], false);
    }

    #[test]
    fn parse_survives_fenced_output() {
        let raw = "```json\n{\"pattern\": \"a+\", \"flags\": \"\", \"explanation\": \"\", \"tests\": []}\n```";
        assert_eq!(RegexProvider.parse(raw, "", "UTC").unwrap().content, "a+");
    }

    #[test]
    fn parse_rejects_missing_pattern() {
        assert!(RegexProvider
            .parse(r#"{"flags": "i", "tests": []}"#, "", "UTC")
            .is_err());
    }

    #[test]
    fn parse_rejects_empty_pattern() {
        assert!(RegexProvider
            .parse(r#"{"pattern": "  ", "tests": []}"#, "", "UTC")
            .is_err());
    }

    #[test]
    fn parse_rejects_non_json() {
        assert!(RegexProvider.parse("no json here", "", "UTC").is_err());
    }

    #[test]
    fn parse_defaults_non_array_tests_to_empty() {
        let a = RegexProvider
            .parse(r#"{"pattern": "a", "tests": "oops"}"#, "", "UTC")
            .unwrap();
        assert_eq!(a.extra["tests"], serde_json::json!([]));
    }

    #[test]
    fn detect_regex_intent_scores_high() {
        let p = RegexProvider;
        assert!(p.detect("regex for emails") >= 0.5);
        assert!(p.detect("pattern to match phone numbers") >= 0.25);
        assert!(p.detect("validate an email address") >= 0.25);
        assert!(p.detect("regular expression that captures the domain") >= 0.5);
    }

    #[test]
    fn detect_cron_input_stays_low() {
        let p = RegexProvider;
        let cron_like = p.detect("every friday 6pm");
        assert!(cron_like < 0.25);
        assert!(cron_like < p.detect("regex for emails"));
    }

    #[test]
    fn detect_jq_input_stays_low() {
        // "extract" is a regex verb, but the JSON-field signal must dominate.
        assert!(RegexProvider.detect("extract the name field from this json") < 0.25);
    }

    #[test]
    fn detect_matches_whole_words_only() {
        // "rematch"/"dispatch" must not fire the "match" signal.
        assert!(RegexProvider.detect("rematch the dispatch schedule") < 0.25);
    }

    #[test]
    fn detect_regex_wins_despite_schedule_word() {
        // "every" appears, but the explicit regex ask must survive the penalty.
        assert!(RegexProvider.detect("regex to match every line ending in .log") >= 0.25);
    }

    #[test]
    fn long_test_text_is_truncated_in_labels() {
        let long = "x".repeat(200);
        let p = prove_regex("x+", "", &[tc(&long, true), tc("y", false)]);
        assert!(p.verified);
        assert!(p.lines[0].label.len() < 100);
        assert!(p.lines[0].label.contains('…'));
    }

    #[test]
    fn backtracking_screen_flags_only_risky_shapes() {
        // Risky: quantified group with inner quantifier/alternation, backrefs.
        assert!(backtracking_prone("(a+)+"));
        assert!(backtracking_prone("(a|b)*"));
        assert!(backtracking_prone("(?:\\w+ )*x"));
        assert!(backtracking_prone("(a) \\1"));
        assert!(backtracking_prone("((a+)b)*"));
        // Safe: plain quantifiers, unquantified groups, classes, escapes.
        assert!(!backtracking_prone("\\d+"));
        assert!(!backtracking_prone("(abc)+"));
        assert!(!backtracking_prone("[+*]+"));
        assert!(!backtracking_prone("(a+)?"));
        assert!(!backtracking_prone("\\(x+\\)"));
    }

    #[test]
    fn redos_caveat_only_on_risky_patterns_and_js_note_is_a_warning() {
        let tests = [tc("aaa", true), tc("b", false)];
        let risky = prove_regex("(a+)+", "", &tests);
        assert!(risky
            .lines
            .iter()
            .any(|l| l.level.as_deref() == Some("warn") && l.label.contains("backtracking-prone")));
        let safe = prove_regex("a+", "", &tests);
        assert!(!safe.lines.iter().any(|l| l.label.contains("backtracking")));
        // The JS inline-flags note is warn-tier.
        let flagged = prove_regex("(?i)hello", "i", &[tc("HELLO", true), tc("x", false)]);
        let note = flagged
            .lines
            .iter()
            .find(|l| l.label.contains("(?i)"))
            .unwrap();
        assert_eq!(note.level.as_deref(), Some("warn"));
    }
}
