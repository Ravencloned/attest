//! date-format provider: plain English → a strftime-style format string,
//! proven by ACTUALLY rendering fixed reference timestamps through the format
//! with chrono and comparing against the model's stated expectation.
//!
//! Scaffold — the full implementation is being landed this round.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof};

pub struct DateFmtProvider;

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

    fn detect(&self, _input: &str) -> f32 {
        0.0
    }

    fn build_messages(&self, input: &str, _tz: &str) -> Vec<Message> {
        vec![Message::user(input.to_string())]
    }

    fn parse(&self, _raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
        Err(AppError::Other(
            "The date-format provider isn't implemented yet.".into(),
        ))
    }

    fn prove(&self, _artifact: &Artifact) -> Proof {
        Proof::unverified("datefmt-render", "datefmt", "not implemented")
    }
}
