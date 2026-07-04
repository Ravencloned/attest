//! SQL provider: plain English (+ schema/rows) → one SQL statement, proven by
//! ACTUALLY executing it against an in-memory SQLite database seeded with the
//! sample schema and rows, then comparing the real result set against the
//! model's stated expectation.
//!
//! Scaffold — the full implementation is being landed this round.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof};

pub struct SqlProvider;

impl Provider for SqlProvider {
    fn id(&self) -> &'static str {
        "sql"
    }

    fn hint(&self) -> &'static str {
        "SQL query"
    }

    fn example(&self) -> &'static str {
        "sql: top 3 customers by total order value"
    }

    fn detect(&self, _input: &str) -> f32 {
        0.0
    }

    fn build_messages(&self, input: &str, _tz: &str) -> Vec<Message> {
        vec![Message::user(input.to_string())]
    }

    fn parse(&self, _raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
        Err(AppError::Other(
            "The SQL provider isn't implemented yet.".into(),
        ))
    }

    fn prove(&self, _artifact: &Artifact) -> Proof {
        Proof::unverified("sql-run", "sql", "not implemented")
    }
}
