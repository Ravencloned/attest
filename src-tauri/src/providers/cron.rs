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

    fn detect(&self, input: &str) -> f32 {
        let s = input.to_ascii_lowercase();
        let strong = [
            "every", "daily", "weekly", "hourly", "midnight", "cron", "each ", "am", "pm",
            "o'clock", "schedule",
        ];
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
        let mut score: f32 = 0.2; // Phase-1 baseline: cron is the only provider.
        if strong.iter().any(|k| s.contains(k)) {
            score += 0.5;
        }
        if days.iter().any(|k| s.contains(k)) {
            score += 0.2;
        }
        if s.contains(':') || s.contains("minute") || s.contains("hour") {
            score += 0.1;
        }
        score.min(1.0)
    }

    fn build_messages(&self, input: &str, tz: &str) -> Vec<Message> {
        let system = format!(
            "You convert a natural-language schedule into a STANDARD 5-field cron \
expression (minute hour day-of-month month day-of-week).\n\
Rules:\n\
- Exactly 5 space-separated fields. No seconds field. No year field.\n\
- day-of-week: 0-6 where 0=Sunday (you may also use 1-5 for Mon-Fri).\n\
- Use ranges (1-5), lists (1,3,5) and steps (*/15) where natural.\n\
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

        Ok(Artifact::new("cron", cron, explanation).with_extra(json!({ "timezone": timezone })))
    }

    fn prove(&self, artifact: &Artifact) -> Proof {
        let tz_name = artifact.extra["timezone"].as_str().unwrap_or("UTC");
        prove_cron(&artifact.content, tz_name)
    }
}

/// The real proof: compute and format the next `NEXT_N` fire times.
fn prove_cron(expr: &str, tz_name: &str) -> Proof {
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
    let mut lines: Vec<ProofLine> = Vec::with_capacity(NEXT_N);
    let mut cursor = now;
    for _ in 0..NEXT_N {
        match cron.find_next_occurrence(&cursor, false) {
            Ok(next) => {
                let human = next.format("%a %d %b %Y, %H:%M %Z").to_string();
                let rel = humanize_delta(next.signed_duration_since(now));
                lines.push(ProofLine {
                    ok: Some(true),
                    label: human,
                    detail: Some(rel),
                });
                cursor = next;
            }
            Err(e) => {
                if lines.is_empty() {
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

    if lines.is_empty() {
        return Proof::unverified(
            "cron-next-runs",
            format!("'{expr}'"),
            "Expression never fires.".to_string(),
        );
    }

    Proof::verified(
        "cron-next-runs",
        format!(
            "Next {} run{} · timezone {tz_name}",
            lines.len(),
            if lines.len() == 1 { "" } else { "s" }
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
        let p = prove_cron("0 18 * * 1-5", "Asia/Kolkata");
        assert!(p.verified);
        assert_eq!(p.lines.len(), 5);
    }

    #[test]
    fn invalid_expr_is_unverified() {
        let p = prove_cron("not a cron", "UTC");
        assert!(!p.verified);
        assert!(p.error.is_some());
    }

    #[test]
    fn bad_timezone_is_unverified() {
        let p = prove_cron("0 18 * * *", "Mars/Phobos");
        assert!(!p.verified);
    }
}
