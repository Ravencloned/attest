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
/// arrives. Returns the full accumulated content string on success.
pub async fn stream_chat(
    client: &reqwest::Client,
    cfg: &ChatConfig,
    messages: Vec<Message>,
    mut on_delta: impl FnMut(&str),
) -> AppResult<String> {
    // First attempt requests JSON mode; if the provider/model rejects it with a
    // 400 we retry once without it (the prompt still asks for JSON).
    match do_stream(client, cfg, &messages, true, &mut on_delta).await {
        Err(AppError::ProviderUnavailable(msg)) if msg.starts_with("400") => {
            do_stream(client, cfg, &messages, false, &mut on_delta).await
        }
        other => other,
    }
}

async fn do_stream(
    client: &reqwest::Client,
    cfg: &ChatConfig,
    messages: &[Message],
    json_mode: bool,
    on_delta: &mut impl FnMut(&str),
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
    let mut buf = String::new();
    let mut full = String::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(AppError::from)?;
        buf.push_str(&String::from_utf8_lossy(&bytes));

        // Process complete lines; keep any trailing partial line in `buf`.
        while let Some(nl) = buf.find('\n') {
            let line = buf[..nl].trim().to_string();
            buf.drain(..=nl);
            if line.is_empty() {
                continue;
            }
            let payload = line.strip_prefix("data:").map(str::trim).unwrap_or(&line);
            if payload == "[DONE]" {
                return Ok(full);
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) {
                if let Some(delta) = v["choices"][0]["delta"]["content"].as_str() {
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
        }
    }

    if full.trim().is_empty() {
        return Err(AppError::MalformedOutput(
            "the model returned an empty response".into(),
        ));
    }
    Ok(full)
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
    // Last resort: grab the outermost {...}.
    if let (Some(start), Some(end)) = (cleaned.find('{'), cleaned.rfind('}')) {
        if end > start {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&cleaned[start..=end]) {
                return Ok(v);
            }
        }
    }
    Err(AppError::MalformedOutput(format!(
        "expected a JSON object, got: {}",
        raw.chars().take(160).collect::<String>()
    )))
}
