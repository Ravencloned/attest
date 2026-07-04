//! regex provider: plain English → a regular expression, proven by ACTUALLY
//! compiling it and running it against concrete test cases.
//!
//! Scaffold — the full implementation is being landed in Phase 2.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof};

pub struct RegexProvider;

impl Provider for RegexProvider {
    fn id(&self) -> &'static str {
        "regex"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["re"]
    }

    fn detect(&self, _input: &str) -> f32 {
        0.0
    }

    fn build_messages(&self, input: &str, _tz: &str) -> Vec<Message> {
        vec![Message::user(input.to_string())]
    }

    fn parse(&self, _raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
        Err(AppError::Other(
            "The regex provider isn't implemented yet.".into(),
        ))
    }

    fn prove(&self, _artifact: &Artifact) -> Proof {
        Proof::unverified("regex-tests", "regex", "not implemented")
    }
}
