//! jq provider: plain English (+ sample JSON) → a jq program, proven by
//! ACTUALLY executing it against the sample with an embedded jq engine (jaq).
//!
//! Scaffold — the full implementation is being landed in Phase 2.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof};

pub struct JqProvider;

impl Provider for JqProvider {
    fn id(&self) -> &'static str {
        "jq"
    }

    fn detect(&self, _input: &str) -> f32 {
        0.0
    }

    fn build_messages(&self, input: &str, _tz: &str) -> Vec<Message> {
        vec![Message::user(input.to_string())]
    }

    fn parse(&self, _raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
        Err(AppError::Other(
            "The jq provider isn't implemented yet.".into(),
        ))
    }

    fn prove(&self, _artifact: &Artifact) -> Proof {
        Proof::unverified("jq-run", "jq", "not implemented")
    }
}
