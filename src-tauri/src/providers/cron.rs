//! cron provider: plain English → standard 5-field cron expression, proven by
//! ACTUALLY computing the next 5 fire times (via the `croner` engine) in the
//! user's timezone. If the expression or timezone can't be evaluated, the proof
//! is reported as "unverified" — never faked.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof, ProofLine};
use chrono::Utc;
use croner::Cron;
use serde_json::json;

pub struct CronProvider;

const NEXT_N: usize = 5;

impl Provider for CronProvider {
    fn id(&self) -> &'static str {
        "cron"
    }

    fn hint(&self) -> &'static str {
        "cron schedule"
    }

    fn example(&self) -> &'static str {
        "every weekday at 6pm"
    }

    fn detect(&self, input: &str) -> f32 {
        let s = input.to_ascii_lowercase();
        // Phrases can match as substrings; short tokens like "am"/"pm" must
        // match whole words or they'd fire inside e.g. "example" or "pmap".
        let strong_phrases = [
            "every", "daily", "weekly", "hourly", "midnight", "cron", "each ", "o'clock",
            "schedule",
        ];
        let strong_words = ["am", "pm"];
        let days = [
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "friday",
            "saturday",
            "sunday",
            "weekday",
            "weekend",
        ];
        let words: Vec<&str> = s
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has_word = |k: &str| words.contains(&k);

        // No free baseline: cron shares the registry with regex and jq now,
        // and an unconditional head start would let bonus words ("every",
        // "daily") outvote an EXPLICIT regex/jq ask. Real schedule inputs
        // clear MIN_CONFIDENCE on their own signals.
        let mut score: f32 = 0.0;
        if strong_phrases.iter().any(|k| s.contains(k)) || strong_words.iter().any(|k| has_word(k))
        {
            score += 0.5;
        }
        if days.iter().any(|k| s.contains(k)) {
            score += 0.2;
        }
        if s.contains(':') || s.contains("minute") || s.contains("hour") {
            score += 0.1;
        }
        // Strong competing signals, symmetric with the penalties regex and jq
        // apply for schedule words: an explicit regex/jq/json ask — or an
        // actual pasted JSON value — must not route here on a stray "every".
        let competing = ["regex", "regexp", "jq", "json"];
        if competing.iter().any(|k| has_word(k)) || s.contains("regular expression") {
            score -= 0.4;
        }
        if !super::jq::embedded_json_values(input).is_empty() {
            score -= 0.4;
        }
        // SQL asks have their own provider; but only STRONG SQL markers should
        // repel cron. Generic data nouns ("query", "database", "table") appear
        // in legitimate schedule asks ("back up the database every night",
        // "run the query daily") and must not cancel a strong schedule phrase.
        let sql_strong = ["sql", "select", "upsert", "join"];
        if sql_strong.iter().any(|k| has_word(k))
            || s.contains("group by")
            || s.contains("order by")
        {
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

    fn build_messages(&self, input: &str, tz: &str) -> Vec<Message> {
        let system = format!(
            "You convert a natural-language schedule into a STANDARD 5-field cron \
expression (minute hour day-of-month month day-of-week).\n\
Rules:\n\
- Exactly 5 space-separated fields. No seconds field. No year field.\n\
- day-of-week: 0-6 where 0=Sunday (you may also use 1-5 for Mon-Fri).\n\
- Use ranges (1-5), lists (1,3,5) and steps (*/15) where natural.\n\
- ONLY standard syntax: digits, '*', ',', '-', '/'. Never use Quartz \
extensions like '?', 'L', 'W' or '#'.\n\
- Interpret clock times in the user's timezone, which is '{tz}'. If the user \
names a different timezone, honor it and report that one.\n\
- Do NOT invent a schedule the user didn't ask for; if ambiguous, choose the \
most common interpretation and say so briefly.\n\
Respond with ONLY a JSON object of this exact shape:\n\
{{\"cron\": \"<expression>\", \"timezone\": \"<IANA name>\", \"explanation\": \"<one short sentence>\"}}",
            tz = tz
        );
        vec![
            Message::system(system),
            Message::user(format!("Schedule: {input}")),
        ]
    }

    fn parse(&self, raw: &str, _input: &str, tz: &str) -> AppResult<Artifact> {
        let v = crate::llm::extract_json(raw)?;
        let cron = v["cron"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::MalformedOutput("model output had no `cron` field".into()))?;
        let timezone = v["timezone"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(tz)
            .to_string();
        let explanation = v["explanation"].as_str().unwrap_or("").trim().to_string();

        Ok(Artifact::new("cron", cron, explanation)
            // Keep BOTH zones: the proof runs in `timezone` (the model may
            // legitimately honor a zone the user named), and `user_timezone`
            // lets prove() flag any divergence so it can't slip past unseen.
            .with_extra(json!({ "timezone": timezone, "user_timezone": tz })))
    }

    fn prove(&self, artifact: &Artifact) -> Proof {
        let tz_name = artifact.extra["timezone"].as_str().unwrap_or("UTC");
        let user_tz = artifact.extra["user_timezone"].as_str().unwrap_or(tz_name);
        prove_cron(&artifact.content, tz_name, user_tz)
    }
}

/// Is `expr` a STANDARD 5-field cron expression — the dialect plain
/// crontab/Vixie cron accepts? croner itself is more liberal (it quietly
/// supports Quartz-isms like `?`, `L`, `W`, `#` and `@nicknames`), so proving
/// with croner alone could stamp "verified" on an expression the user's real
/// crontab would reject. Names like WED or JUL are substituted before the
/// character check so their letters don't false-positive as extensions.
fn is_standard_cron(expr: &str) -> bool {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return false;
    }
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    const DAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    let strip = |field: &str, names: &[&str]| -> String {
        let mut f = field.to_ascii_uppercase();
        for (i, name) in names.iter().enumerate() {
            f = f.replace(name, &i.to_string());
        }
        f
    };
    let normalized = [
        fields[0].to_string(),
        fields[1].to_string(),
        fields[2].to_string(),
        strip(fields[3], &MONTHS),
        strip(fields[4], &DAYS),
    ];
    normalized
        .iter()
        .all(|f| f.chars().all(|c| c.is_ascii_digit() || "*,-/".contains(c)))
}

/// The real proof: compute and format the next `NEXT_N` fire times.
fn prove_cron(expr: &str, tz_name: &str, user_tz: &str) -> Proof {
    // Refuse to bless non-standard dialects, even though croner could compute
    // them — the proof must attest to what the user's crontab will do.
    if !is_standard_cron(expr) {
        return Proof::unverified(
            "cron-next-runs",
            format!("'{expr}'"),
            "Expression uses non-standard cron syntax (e.g. ?, L, W, #, @daily) that plain \
             crontab does not support."
                .to_string(),
        );
    }

    // Resolve the timezone.
    let tz: chrono_tz::Tz = match tz_name.parse() {
        Ok(t) => t,
        Err(_) => {
            return Proof::unverified(
                "cron-next-runs",
                format!("'{expr}'"),
                format!("Unknown timezone '{tz_name}', can't compute fire times."),
            );
        }
    };

    // Parse the cron expression with the real engine.
    let cron = match Cron::new(expr).parse() {
        Ok(c) => c,
        Err(e) => {
            return Proof::unverified(
                "cron-next-runs",
                format!("'{expr}'"),
                format!("Not a valid cron expression: {e}"),
            );
        }
    };

    let now = Utc::now().with_timezone(&tz);
    let mut lines: Vec<ProofLine> = Vec::with_capacity(NEXT_N + 1);

    // The proof is only "in your timezone" if the zone we prove in IS the
    // user's. When the model chose a different (valid) zone, keep the proof
    // honest in that zone but make the divergence impossible to miss.
    if tz_name != user_tz {
        lines.push(ProofLine::info(
            format!("Times shown in {tz_name}, not your local {user_tz}"),
            "the schedule names (or the model chose) a different timezone",
        ));
    }

    let mut cursor = now;
    let mut fire_count = 0usize;
    for _ in 0..NEXT_N {
        match cron.find_next_occurrence(&cursor, false) {
            Ok(next) => {
                let human = next.format("%a %d %b %Y, %H:%M %Z").to_string();
                let rel = humanize_delta(next.signed_duration_since(now));
                lines.push(ProofLine {
                    level: None,
                    ok: Some(true),
                    label: human,
                    detail: Some(rel),
                });
                cursor = next;
                fire_count += 1;
            }
            Err(e) => {
                if fire_count == 0 {
                    return Proof::unverified(
                        "cron-next-runs",
                        format!("'{expr}'"),
                        format!("Expression parsed but produced no fire times: {e}"),
                    );
                }
                break;
            }
        }
    }

    if fire_count == 0 {
        return Proof::unverified(
            "cron-next-runs",
            format!("'{expr}'"),
            "Expression never fires.".to_string(),
        );
    }

    Proof::verified(
        "cron-next-runs",
        format!(
            "Next {fire_count} run{} · timezone {tz_name}",
            if fire_count == 1 { "" } else { "s" }
        ),
        lines,
    )
}

/// "in 3 hours", "in 2 days", etc.
fn humanize_delta(d: chrono::Duration) -> String {
    let secs = d.num_seconds().max(0);
    let mins = secs / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days >= 1 {
        let rem_h = hours % 24;
        if rem_h > 0 {
            format!("in {days}d {rem_h}h")
        } else {
            format!("in {days}d")
        }
    } else if hours >= 1 {
        let rem_m = mins % 60;
        if rem_m > 0 {
            format!("in {hours}h {rem_m}m")
        } else {
            format!("in {hours}h")
        }
    } else if mins >= 1 {
        format!("in {mins}m")
    } else {
        "in <1m".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekday_6pm_is_verified() {
        let p = prove_cron("0 18 * * 1-5", "Asia/Kolkata", "Asia/Kolkata");
        assert!(p.verified);
        assert_eq!(p.lines.len(), 5);
        assert!(p.lines.iter().all(|l| l.ok == Some(true)));
    }

    #[test]
    fn invalid_expr_is_unverified() {
        let p = prove_cron("not a cron", "UTC", "UTC");
        assert!(!p.verified);
        assert!(p.error.is_some());
    }

    #[test]
    fn bad_timezone_is_unverified() {
        let p = prove_cron("0 18 * * *", "Mars/Phobos", "Mars/Phobos");
        assert!(!p.verified);
    }

    #[test]
    fn quartz_extensions_are_unverified() {
        // croner would happily compute these — a real crontab rejects them.
        for expr in ["0 9 * * MON#1", "0 0 L * *", "0 0 ? * *", "0 12 15W * *"] {
            let p = prove_cron(expr, "UTC", "UTC");
            assert!(!p.verified, "{expr} must not be blessed as standard");
            assert!(p.error.unwrap().contains("non-standard"));
        }
    }

    #[test]
    fn nicknames_are_unverified() {
        let p = prove_cron("@daily", "UTC", "UTC");
        assert!(!p.verified);
    }

    #[test]
    fn month_and_day_names_stay_verified() {
        // WED contains 'W' and JUL contains 'L' — the name substitution must
        // keep these standard-legal expressions verified.
        assert!(prove_cron("0 9 * * WED", "UTC", "UTC").verified);
        assert!(prove_cron("0 0 1 JUL *", "UTC", "UTC").verified);
    }

    #[test]
    fn six_fields_are_unverified() {
        let p = prove_cron("0 0 18 * * 1-5", "UTC", "UTC");
        assert!(!p.verified);
    }

    #[test]
    fn timezone_divergence_is_flagged() {
        let p = prove_cron("0 18 * * *", "UTC", "Asia/Kolkata");
        assert!(p.verified);
        let first = &p.lines[0];
        assert_eq!(first.ok, None);
        assert!(first.label.contains("not your local Asia/Kolkata"));
    }

    #[test]
    fn same_timezone_has_no_divergence_line() {
        let p = prove_cron("0 18 * * *", "UTC", "UTC");
        assert!(p.verified);
        assert!(p.lines.iter().all(|l| l.ok == Some(true)));
    }
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    use crate::providers::Provider;

    // --- parse() ---

    #[test]
    fn parse_rejects_non_json_output() {
        assert!(CronProvider
            .parse("certainly! here you go", "x", "UTC")
            .is_err());
    }

    #[test]
    fn parse_rejects_missing_or_empty_cron_field() {
        assert!(CronProvider
            .parse(
                r#"{"timezone": "UTC", "explanation": "no cron"}"#,
                "x",
                "UTC"
            )
            .is_err());
        assert!(CronProvider
            .parse(r#"{"cron": "   "}"#, "x", "UTC")
            .is_err());
    }

    #[test]
    fn parse_falls_back_to_user_timezone_when_model_omits_one() {
        let a = CronProvider
            .parse(
                r#"{"cron": "0 9 * * *", "explanation": "9am"}"#,
                "x",
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(a.content, "0 9 * * *");
        assert_eq!(a.extra["timezone"], "Asia/Kolkata");
        assert_eq!(a.extra["user_timezone"], "Asia/Kolkata");
    }

    #[test]
    fn parse_keeps_a_model_named_timezone_alongside_the_users() {
        let a = CronProvider
            .parse(
                r#"{"cron": "0 9 * * *", "timezone": "Europe/Berlin"}"#,
                "x",
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(a.extra["timezone"], "Europe/Berlin");
        assert_eq!(a.extra["user_timezone"], "Asia/Kolkata");
    }

    // --- detect() ---

    #[test]
    fn detect_short_tokens_need_word_boundaries() {
        // "example" contains "am" and "pmap" contains "pm" as substrings —
        // neither is a schedule and neither may cross MIN_CONFIDENCE.
        assert!(CronProvider.detect("rename example.txt") < 0.25);
        assert!(CronProvider.detect("run pmap on the process") < 0.25);
        // Whole words DO count.
        assert!(CronProvider.detect("9 am on weekdays") > 0.5);
    }

    #[test]
    fn detect_scores_schedule_language_highly() {
        assert!(CronProvider.detect("every friday at 6pm") > 0.5);
        assert!(CronProvider.detect("daily at midnight") >= 0.5);
        assert!(CronProvider.detect("9:30 every day") >= 0.5);
        assert!(CronProvider.detect("hello world") < 0.25);
    }

    #[test]
    fn detect_penalizes_explicit_regex_and_jq_asks() {
        // "every"/"daily" alone must not outvote an explicit competing ask —
        // the routing asymmetry that used to send these to cron.
        assert!(CronProvider.detect("regex to match every line ending in .log") < 0.25);
        assert!(CronProvider.detect("regular expression for every word in caps") < 0.25);
        assert!(CronProvider.detect("jq to get the daily field") < 0.25);
        assert!(CronProvider.detect("filter the daily entries from this json") < 0.25);
    }

    #[test]
    fn detect_penalizes_embedded_json_values() {
        assert!(CronProvider.detect(r#"get every name from [{"name": "Ada"}]"#) < 0.25);
    }

    // --- humanize_delta() ---

    #[test]
    fn humanize_delta_formats_each_magnitude() {
        use chrono::Duration;
        assert_eq!(humanize_delta(Duration::seconds(10)), "in <1m");
        assert_eq!(humanize_delta(Duration::minutes(45)), "in 45m");
        assert_eq!(humanize_delta(Duration::hours(3)), "in 3h");
        assert_eq!(
            humanize_delta(Duration::hours(2) + Duration::minutes(5)),
            "in 2h 5m"
        );
        assert_eq!(humanize_delta(Duration::days(3)), "in 3d");
        assert_eq!(
            humanize_delta(Duration::days(2) + Duration::hours(3)),
            "in 2d 3h"
        );
        // Negative deltas clamp instead of printing nonsense.
        assert_eq!(humanize_delta(Duration::seconds(-30)), "in <1m");
    }

    // --- DST regression ---

    #[test]
    fn dst_gap_hour_still_yields_five_fire_times() {
        // 02:00 does not exist on the US spring-forward day — the engine must
        // still produce NEXT_N real fire times, not fail or fabricate.
        let p = prove_cron("0 2 * * *", "America/New_York", "America/New_York");
        assert!(p.verified, "proof error: {:?}", p.error);
        assert_eq!(p.lines.len(), 5);
        assert!(p.lines.iter().all(|l| l.ok == Some(true)));
    }
}
