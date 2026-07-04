//! Provider-agnostic LLM client over the OpenAI-compatible Chat Completions
//! API (works with Groq, Gemini's OpenAI endpoint, OpenAI, local servers, …).
//!
//! Streams tokens so the UI can show generation live, requests structured JSON
//! output, and maps transport/HTTP failures onto typed `AppError`s.

use crate::error::{AppError, AppResult};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::json;

pub struct ChatConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

#[derive(Serialize, Clone)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system",
            content: content.into(),
        }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user",
            content: content.into(),
        }
    }
}

fn endpoint(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    format!("{base}/chat/completions")
}

/// Stream a chat completion. `on_delta` is called with each token chunk as it
/// arrives; `should_abort` is polled between network reads so a superseded or
/// cancelled generation stops consuming the connection. Returns the full
/// accumulated content string on success.
pub async fn stream_chat(
    client: &reqwest::Client,
    cfg: &ChatConfig,
    messages: Vec<Message>,
    mut on_delta: impl FnMut(&str),
    mut should_abort: impl FnMut() -> bool,
) -> AppResult<String> {
    // First attempt requests JSON mode; if the provider/model rejects THAT
    // specifically with a 400 we retry once without it (the prompt still asks
    // for JSON) — but only if nothing has streamed to the UI yet, so the popup
    // never shows the same tokens twice. A 400 about anything else (bad model
    // name, oversized prompt, …) would fail identically on retry, so don't.
    let mut emitted = false;
    let first = do_stream(
        client,
        cfg,
        &messages,
        true,
        &mut |d| {
            emitted = true;
            on_delta(d)
        },
        &mut should_abort,
    )
    .await;
    match first {
        Err(AppError::ProviderUnavailable(msg))
            if msg.starts_with("400") && rejects_json_mode(&msg) && !emitted =>
        {
            do_stream(
                client,
                cfg,
                &messages,
                false,
                &mut on_delta,
                &mut should_abort,
            )
            .await
        }
        other => other,
    }
}

/// Does a 400 body blame our `response_format: json_object` request (as
/// opposed to a bad model name, oversized prompt, …)?
fn rejects_json_mode(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("response_format") || m.contains("json_object") || m.contains("json mode")
}

async fn do_stream(
    client: &reqwest::Client,
    cfg: &ChatConfig,
    messages: &[Message],
    json_mode: bool,
    on_delta: &mut impl FnMut(&str),
    should_abort: &mut impl FnMut() -> bool,
) -> AppResult<String> {
    let mut body = json!({
        "model": cfg.model,
        "messages": messages,
        "stream": true,
        "temperature": 0.1,
    });
    if json_mode {
        body["response_format"] = json!({ "type": "json_object" });
    }

    let resp = client
        .post(endpoint(&cfg.base_url))
        .bearer_auth(&cfg.api_key)
        .json(&body)
        .send()
        .await
        .map_err(AppError::from)?;

    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        let snippet = text.chars().take(300).collect::<String>();
        return Err(match status.as_u16() {
            401 | 403 => AppError::BadApiKey,
            // Surface the status code so stream_chat can detect 400 for retry.
            code => AppError::ProviderUnavailable(format!("{code} {snippet}")),
        });
    }

    let mut stream = resp.bytes_stream();
    // Buffer BYTES, not text: a network chunk can split a multi-byte UTF-8
    // character, and converting per-chunk would corrupt it. '\n' is ASCII, so
    // slicing at newlines always lands on a character boundary.
    let mut buf: Vec<u8> = Vec::new();
    // Untouched copy of the whole body: a server that ignores `stream: true`
    // sends one (often pretty-printed) JSON document whose individual lines
    // parse to nothing — we fall back to parsing this as a whole at the end.
    let mut raw_body: Vec<u8> = Vec::new();
    let mut full = String::new();

    // Poll cancellation on a timer too, not only when bytes arrive — a hung
    // provider that never sends anything must still honor Esc immediately,
    // not after the 60s request timeout.
    let mut abort_tick = tokio::time::interval(std::time::Duration::from_millis(200));
    abort_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        let chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = abort_tick.tick() => {
                if should_abort() {
                    return Err(AppError::Cancelled);
                }
                continue;
            }
        };
        let Some(chunk) = chunk else { break };
        if should_abort() {
            return Err(AppError::Cancelled);
        }
        let bytes = chunk.map_err(AppError::from)?;
        raw_body.extend_from_slice(&bytes);
        buf.extend_from_slice(&bytes);

        // Process complete lines; keep any trailing partial line in `buf`.
        while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = buf.drain(..=nl).collect();
            let line = String::from_utf8_lossy(&line_bytes);
            match handle_line(line.trim(), &mut full, on_delta)? {
                LineOutcome::Done => return finish(full),
                LineOutcome::Continue => {}
            }
        }
    }

    // Flush whatever came after the last newline — a final frame without a
    // trailing '\n', or an entire single-line non-SSE JSON body.
    if !buf.is_empty() {
        let tail = String::from_utf8_lossy(&buf).to_string();
        handle_line(tail.trim(), &mut full, on_delta)?;
    }

    // Line-oriented parsing found nothing: the body may be one multi-line
    // (pretty-printed) JSON completion or error object. Surface what the
    // server actually said instead of claiming the response was empty.
    if full.trim().is_empty() {
        match parse_non_stream_body(&String::from_utf8_lossy(&raw_body)) {
            Some(Ok(content)) => {
                on_delta(&content);
                return Ok(content);
            }
            Some(Err(e)) => return Err(e),
            None => {}
        }
    }

    finish(full)
}

/// Parse a whole response body as one non-streamed JSON document: either a
/// plain completion (`choices[0].message.content`) or an error object.
/// Returns None when the body isn't that shape.
fn parse_non_stream_body(body: &str) -> Option<AppResult<String>> {
    let v = serde_json::from_str::<serde_json::Value>(body.trim()).ok()?;
    if let Some(content) = v["choices"][0]["message"]["content"].as_str() {
        if !content.trim().is_empty() {
            return Some(Ok(content.to_string()));
        }
    }
    if let Some(err) = v["error"]["message"]
        .as_str()
        .or_else(|| v["error"].as_str())
    {
        return Some(Err(AppError::ProviderUnavailable(err.to_string())));
    }
    None
}

fn finish(full: String) -> AppResult<String> {
    if full.trim().is_empty() {
        return Err(AppError::MalformedOutput(
            "the model returned an empty response".into(),
        ));
    }
    Ok(full)
}

enum LineOutcome {
    Done,
    Continue,
}

/// Handle one SSE line (or a whole non-streamed body): strip the `data:`
/// prefix, detect `[DONE]`, accumulate `delta.content` — or, for servers that
/// answer a stream request with a plain completion, `message.content` — and
/// surface inline stream errors.
fn handle_line(
    line: &str,
    full: &mut String,
    on_delta: &mut impl FnMut(&str),
) -> AppResult<LineOutcome> {
    if line.is_empty() {
        return Ok(LineOutcome::Continue);
    }
    let payload = line.strip_prefix("data:").map(str::trim).unwrap_or(line);
    if payload == "[DONE]" {
        return Ok(LineOutcome::Done);
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) {
        let choice = &v["choices"][0];
        let content = choice["delta"]["content"]
            .as_str()
            .or_else(|| choice["message"]["content"].as_str());
        if let Some(delta) = content {
            if !delta.is_empty() {
                full.push_str(delta);
                on_delta(delta);
            }
        }
        // Some providers report errors inline in the stream.
        if let Some(err) = v["error"]["message"].as_str() {
            return Err(AppError::ProviderUnavailable(err.to_string()));
        }
    }
    Ok(LineOutcome::Continue)
}

/// Extract a JSON object from model output that may be wrapped in prose or
/// ```json fences. Returns the parsed value.
pub fn extract_json(raw: &str) -> AppResult<serde_json::Value> {
    // Fast path.
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
        return Ok(v);
    }
    // Strip code fences.
    let cleaned = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(cleaned) {
        return Ok(v);
    }
    // Last resort: find a balanced {...} anywhere in the text. Tracking string
    // state means a '{' inside surrounding prose or inside a JSON string can't
    // derail the match.
    if let Some(v) = find_balanced_object(cleaned) {
        return Ok(v);
    }
    Err(AppError::MalformedOutput(format!(
        "expected a JSON object, got: {}",
        raw.chars().take(160).collect::<String>()
    )))
}

/// Try each '{' as a candidate object start; return the first balanced span
/// that parses as JSON.
fn find_balanced_object(s: &str) -> Option<serde_json::Value> {
    let bytes = s.as_bytes();
    let mut start_at = 0;
    while let Some(rel) = s[start_at..].find('{') {
        let start = start_at + rel;
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        for (i, &b) in bytes.iter().enumerate().skip(start) {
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
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        if let Ok(v) = serde_json::from_str(&s[start..=i]) {
                            return Some(v);
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
        start_at = start + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_plain_json() {
        let v = extract_json(r#"{"cron": "0 18 * * 1-5"}"#).unwrap();
        assert_eq!(v["cron"], "0 18 * * 1-5");
    }

    #[test]
    fn extracts_fenced_json() {
        let v = extract_json("```json\n{\"cron\": \"* * * * *\"}\n```").unwrap();
        assert_eq!(v["cron"], "* * * * *");
    }

    #[test]
    fn extracts_json_after_prose_containing_brace() {
        let raw = "Sure! The shape {cron: ...} you asked for: {\"cron\": \"0 0 * * *\", \"note\": \"a } inside\"} hope that helps";
        let v = extract_json(raw).unwrap();
        assert_eq!(v["cron"], "0 0 * * *");
        assert_eq!(v["note"], "a } inside");
    }

    #[test]
    fn rejects_no_json() {
        assert!(extract_json("no json here").is_err());
    }

    #[test]
    fn json_mode_retry_only_fires_on_response_format_complaints() {
        assert!(rejects_json_mode(
            "400 {\"error\":{\"message\":\"response_format is not supported\"}}"
        ));
        assert!(rejects_json_mode("400 json_object is not available"));
        assert!(rejects_json_mode("400 JSON mode requires a newer model"));
        assert!(!rejects_json_mode("400 model `nope` does not exist"));
        assert!(!rejects_json_mode("400 max context length exceeded"));
    }

    #[test]
    fn non_stream_body_pretty_printed_completion_is_recovered() {
        let body = "{\n  \"choices\": [\n    {\n      \"message\": {\n        \"content\": \"{\\\"cron\\\": \\\"0 0 * * *\\\"}\"\n      }\n    }\n  ]\n}";
        let content = parse_non_stream_body(body).unwrap().unwrap();
        assert_eq!(content, "{\"cron\": \"0 0 * * *\"}");
    }

    #[test]
    fn non_stream_body_error_object_is_surfaced_truthfully() {
        let body = "{\n  \"error\": {\n    \"message\": \"model overloaded\"\n  }\n}";
        let err = parse_non_stream_body(body).unwrap().unwrap_err();
        assert!(matches!(err, AppError::ProviderUnavailable(m) if m == "model overloaded"));
    }

    #[test]
    fn non_stream_body_garbage_is_none() {
        assert!(parse_non_stream_body("<html>502 Bad Gateway</html>").is_none());
        assert!(parse_non_stream_body("").is_none());
    }
}
