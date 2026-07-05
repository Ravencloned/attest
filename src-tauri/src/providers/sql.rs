//! SQL provider: plain English (+ schema/rows) → ONE SQL statement, proven by
//! ACTUALLY executing it on a throwaway in-memory SQLite database (rusqlite,
//! bundled) seeded with the model's schema and sample rows, then comparing the
//! real result grid against the model's stated expectation. A statement that
//! can't run — or whose results differ — is never shown as verified.
//!
//! Scope note: any single statement is executed for real. A statement that
//! returns columns (SELECT, WITH…SELECT, RETURNING, PRAGMA…) is proven by its
//! result grid; a column-less statement (INSERT/UPDATE/DELETE/DDL) is proven
//! by SQLite's real changed-row count — the simpler honest design, since the
//! database is discarded either way.

use super::Provider;
use crate::error::{AppError, AppResult};
use crate::llm::Message;
use crate::model::{Artifact, Proof, ProofLine};
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub struct SqlProvider;

const KIND: &str = "sql-run";

/// Wall-clock budget for the whole proof (seeding + running), checked per
/// row. A statement that grinds past this is reported honestly as unproven.
const PROVE_TIME_BUDGET: Duration = Duration::from_secs(3);

/// Proof caps: a sample payload bigger than this (serialized), more seeded
/// rows, or more result rows than these are refused honestly rather than
/// proven partially.
const MAX_EXTRA_BYTES: usize = 64 * 1024;
const MAX_SEED_ROWS: usize = 500;
const MAX_RESULT_ROWS: usize = 100;
/// Truncation width for values shown in proof lines.
const MAX_LINE: usize = 120;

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

    fn detect(&self, input: &str) -> f32 {
        let s = input.to_ascii_lowercase();
        // Short tokens ("db", "join", "pm") must match whole words or they'd
        // fire inside e.g. "adblock", "joinery" or "pmap".
        let words: Vec<&str> = s
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has_word = |k: &str| words.contains(&k);

        let mut score: f32 = 0.0;
        // The user literally asked for SQL.
        if has_word("sql") {
            score += 0.7;
        }
        if has_word("select") {
            score += 0.4;
        }
        if has_word("upsert") {
            score += 0.4;
        }
        if has_word("join") || has_word("joins") || has_word("joining") {
            score += 0.3;
        }
        if s.contains("group by") || s.contains("order by") {
            score += 0.3;
        }
        if has_word("query") || has_word("queries") {
            score += 0.2;
        }
        if has_word("table") || has_word("tables") {
            score += 0.2;
        }
        if has_word("database") || has_word("db") {
            score += 0.25;
        }
        // Strong competing signals: schedules belong to cron, explicit regex
        // asks to regex, JSON extraction to jq, date formatting to datefmt —
        // "run the query daily" and "select the name field from this json"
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
        if has_word("regex") || has_word("regexp") || s.contains("regular expression") {
            score -= 0.4;
        }
        if has_word("jq") || has_word("json") || !super::jq::embedded_json_values(input).is_empty()
        {
            score -= 0.3;
        }
        let datefmt = has_word("strftime")
            || has_word("yyyy")
            || has_word("iso8601")
            || s.contains("iso 8601")
            || s.contains("date format")
            || s.contains("format date")
            || s.contains("format dates")
            || s.contains("timestamp format")
            || s.contains("date string");
        if datefmt {
            score -= 0.3;
        }
        score.clamp(0.0, 1.0)
    }

    fn build_messages(&self, input: &str, _tz: &str) -> Vec<Message> {
        let system = "You convert a natural-language request into ONE SQL statement.\n\
Rules:\n\
- Dialect is SQLite — that is what the proof executes. Prefer portable \
ANSI-style SQL that would also run on Postgres and MySQL; avoid SQLite-only \
syntax (AUTOINCREMENT, INSERT OR REPLACE, strftime, ifnull, …) unless the \
user explicitly asks for it.\n\
- `sql` is exactly ONE statement on a single line: no line breaks, no `--` \
comments, never a second statement.\n\
- `schema` is an array of CREATE TABLE statements, one per table the \
statement touches. CRITICAL: if the user described their schema, `schema` \
MUST reflect it faithfully — same table names, same column names.\n\
- `rows` maps each table name to sample rows (each row an array of values in \
the table's column order). Keep it small but sufficient to make the \
statement's behavior visible: include at least one row the statement must \
exclude or filter out, so a wrong statement visibly fails.\n\
- `columns` is the result column names, in order.\n\
- `expectedResult` is REQUIRED: the exact result set the statement produces \
on the seeded rows — an array of rows, each row an array of values, in \
order. Use JSON null for NULL. If the statement returns no rows \
(INSERT/UPDATE/DELETE/DDL), use [].\n\
Respond with ONLY a JSON object of this exact shape:\n\
{\"sql\": \"<one statement, single line>\", \"dialect\": \"sqlite\", \
\"schema\": [\"CREATE TABLE ...\", ...], \
\"rows\": {\"<table>\": [[<col values>], ...], ...}, \
\"columns\": [\"<result column name>\", ...], \
\"expectedResult\": [[<row values>], ...], \
\"explanation\": \"<one short sentence>\"}";
        vec![
            Message::system(system),
            Message::user(format!("SQL for: {input}")),
        ]
    }

    fn parse(&self, raw: &str, _input: &str, _tz: &str) -> AppResult<Artifact> {
        let v = crate::llm::extract_json(raw)?;
        let statement = v["sql"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::MalformedOutput("model output had no `sql` field".into()))?;
        // The core rejects control characters at Accept, so a multi-line
        // statement could be proven yet never inserted. Normalize HERE, before
        // proving, so the proven string is the inserted string. (A newline
        // inside a quoted literal changes that literal when collapsed — the
        // proof then honestly fails on the divergent results.)
        let statement = if statement.chars().any(char::is_control) {
            if statement.contains("--") {
                // A SQL `--` comment runs to end-of-line; collapsing the
                // newline would swallow the rest of the statement into it.
                return Err(AppError::MalformedOutput(
                    "multi-line SQL contains a `--` comment, which cannot be \
                     safely collapsed to one line"
                        .into(),
                ));
            }
            let collapsed = statement.split_whitespace().collect::<Vec<_>>().join(" ");
            if collapsed.chars().any(char::is_control) {
                return Err(AppError::MalformedOutput(
                    "SQL statement contains non-whitespace control characters".into(),
                ));
            }
            collapsed
        } else {
            statement.to_string()
        };
        let explanation = v["explanation"].as_str().unwrap_or("").trim().to_string();
        // Every sample field the proof needs; a missing one is recorded so the
        // proof can say so instead of silently proving less.
        let incomplete = ["schema", "rows", "columns", "expectedResult"]
            .iter()
            .any(|k| v.get(*k).is_none());

        Ok(
            Artifact::new("sql", statement, explanation).with_extra(json!({
                "schema": v.get("schema").cloned().unwrap_or(Value::Null),
                "rows": v.get("rows").cloned().unwrap_or(Value::Null),
                "columns": v.get("columns").cloned().unwrap_or(Value::Null),
                "expectedResult": v.get("expectedResult").cloned().unwrap_or(Value::Null),
                "incomplete": incomplete,
            })),
        )
    }

    fn prove(&self, artifact: &Artifact) -> Proof {
        prove_sql(&artifact.content, &artifact.extra)
    }
}

/// The real proof: seed an in-memory SQLite database with the model's schema
/// and rows, execute the statement, and compare the full result grid against
/// the model's expectation.
fn prove_sql(statement: &str, extra: &Value) -> Proof {
    prove_sql_with_budget(statement, extra, PROVE_TIME_BUDGET)
}

/// [`prove_sql`] with an explicit time budget, so tests can exercise the
/// deadline branch without waiting the full budget out.
fn prove_sql_with_budget(statement: &str, extra: &Value, budget: Duration) -> Proof {
    let short = || format!("'{}'", truncate(statement, 60));
    let deadline = Instant::now() + budget;

    let payload_len = extra.to_string().len();
    if payload_len > MAX_EXTRA_BYTES {
        return Proof::unverified(
            KIND,
            short(),
            format!(
                "Sample data is {} KB — over the {} KB proof cap. Describe a smaller sample.",
                payload_len / 1024,
                MAX_EXTRA_BYTES / 1024
            ),
        );
    }
    let Some(expected) = extra["expectedResult"].as_array() else {
        return Proof::unverified(
            KIND,
            short(),
            "The model supplied no expectedResult array, so there is nothing to check the run against.",
        );
    };

    // Exactly one statement: anything after a top-level `;` would silently
    // not run (SQLite prepares only the first), so it can't be attested.
    if let Some(tail) = trailing_statement(statement) {
        return Proof::unverified(
            KIND,
            short(),
            format!(
                "More than one statement: '{}' follows the first ';'. \
                 Only a single statement can be proven and inserted.",
                truncate(tail, 40)
            ),
        );
    }
    // ATTACH and VACUUM are the statements that reach outside the throwaway
    // database: ATTACH opens a file on disk, and `VACUUM ... INTO 'path'`
    // writes a full database copy to an arbitrary path. Never run either as a
    // proof. (A plain VACUUM is a no-op on an in-memory database, so refusing
    // the whole keyword costs nothing legitimate.)
    let lower = statement.to_ascii_lowercase();
    if word_boundary(&lower, "attach") || word_boundary(&lower, "vacuum") {
        return Proof::unverified(
            KIND,
            short(),
            "Refusing to prove a statement containing ATTACH or VACUUM — the \
             proof sandbox is a throwaway in-memory database and must never \
             touch the filesystem.",
        );
    }

    let schema: Vec<&str> = match &extra["schema"] {
        Value::Null => Vec::new(),
        Value::Array(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs {
                match x.as_str() {
                    Some(ddl) => out.push(ddl),
                    None => {
                        return Proof::unverified(
                            KIND,
                            short(),
                            "The model's schema must be an array of CREATE statements (strings).",
                        );
                    }
                }
            }
            out
        }
        _ => {
            return Proof::unverified(
                KIND,
                short(),
                "The model's schema must be an array of CREATE statements.",
            );
        }
    };

    let conn = match Connection::open_in_memory() {
        Ok(c) => {
            // Cap any single value SQLite will materialize. Without this a
            // one-line statement like `SELECT hex(zeroblob(2e8))` allocates
            // hundreds of MB in a single step (before any per-row deadline can
            // fire) and can OOM the process. 1 MB is far above any result
            // worth attesting; an oversized value fails the step cleanly and
            // the existing error path reports it as unverified.
            let _ = c.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1_000_000);
            c
        }
        Err(e) => {
            return Proof::unverified(
                KIND,
                short(),
                format!("Couldn't open the in-memory SQLite database: {e}"),
            );
        }
    };

    // Schema setup: CREATE statements only — running arbitrary model SQL as
    // "setup" would let a wrong artifact pass by rigging the database.
    for (i, ddl) in schema.iter().enumerate() {
        let first = ddl.split_whitespace().next().unwrap_or("");
        if !first.eq_ignore_ascii_case("create") {
            return Proof::unverified(
                KIND,
                short(),
                format!(
                    "Schema entry {} is not a CREATE statement — refusing to run '{}' as setup.",
                    i + 1,
                    truncate(ddl, 40)
                ),
            );
        }
        if trailing_statement(ddl).is_some() || word_boundary(&ddl.to_ascii_lowercase(), "attach") {
            return Proof::unverified(
                KIND,
                short(),
                format!("Schema entry {} must be a single CREATE statement.", i + 1),
            );
        }
        if let Err(e) = conn.execute(ddl, []) {
            return Proof::unverified(
                KIND,
                short(),
                format!("Schema statement {} failed: {e}", i + 1),
            );
        }
    }

    // Seed rows via parameterized INSERTs — values are bound, never spliced
    // into SQL text.
    let empty = serde_json::Map::new();
    let rows_map = match &extra["rows"] {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => {
            return Proof::unverified(
                KIND,
                short(),
                "The model's rows must be an object mapping table names to arrays of rows.",
            );
        }
    };
    let mut seeded = 0usize;
    for (table, trows) in rows_map {
        let Some(trows) = trows.as_array() else {
            return Proof::unverified(
                KIND,
                short(),
                format!("Rows for table \"{table}\" must be an array of rows."),
            );
        };
        let Some(arity) = trows.first().and_then(|r| r.as_array()).map(Vec::len) else {
            if trows.is_empty() {
                continue;
            }
            return Proof::unverified(
                KIND,
                short(),
                format!("Each row for table \"{table}\" must be an array of column values."),
            );
        };
        let insert = format!(
            "INSERT INTO \"{}\" VALUES ({})",
            table.replace('"', "\"\""),
            vec!["?"; arity].join(", ")
        );
        let mut stmt = match conn.prepare(&insert) {
            Ok(s) => s,
            Err(e) => {
                return Proof::unverified(
                    KIND,
                    short(),
                    format!("Couldn't seed table \"{table}\": {e}"),
                );
            }
        };
        for row in trows {
            if Instant::now() >= deadline {
                return budget_exceeded(short(), budget);
            }
            seeded += 1;
            if seeded > MAX_SEED_ROWS {
                return Proof::unverified(
                    KIND,
                    short(),
                    format!("More than {MAX_SEED_ROWS} seed rows — refusing to prove against an oversized sample."),
                );
            }
            let Some(cells) = row.as_array().filter(|c| c.len() == arity) else {
                return Proof::unverified(
                    KIND,
                    short(),
                    format!("Rows for table \"{table}\" must all be arrays of {arity} values."),
                );
            };
            let mut vals = Vec::with_capacity(arity);
            for cell in cells {
                match json_to_sql(cell) {
                    Ok(v) => vals.push(v),
                    Err(msg) => {
                        return Proof::unverified(
                            KIND,
                            short(),
                            format!("Bad seed value for table \"{table}\": {msg}"),
                        );
                    }
                }
            }
            if let Err(e) = stmt.execute(params_from_iter(vals)) {
                return Proof::unverified(
                    KIND,
                    short(),
                    format!("Seeding table \"{table}\" failed: {e}"),
                );
            }
        }
    }

    // Run the statement itself, prepared — this is the artifact executing.
    let mut stmt = match conn.prepare(statement) {
        Ok(s) => s,
        Err(e) => {
            return Proof::unverified(KIND, short(), format!("Statement failed to prepare: {e}"));
        }
    };
    let n_cols = stmt.column_count();
    let col_names: Vec<String> = stmt.column_names().iter().map(|c| c.to_string()).collect();

    let mut got: Vec<Vec<Value>> = Vec::new();
    let mut changed: Option<usize> = None;
    if n_cols == 0 {
        // Column-less statement (INSERT/UPDATE/DELETE/DDL): the honest proof
        // is SQLite's real changed-row count on the seeded data.
        match stmt.execute([]) {
            Ok(n) => changed = Some(n),
            Err(e) => {
                return Proof::unverified(KIND, short(), format!("Statement failed to run: {e}"));
            }
        }
    } else {
        let mut rows = match stmt.query([]) {
            Ok(r) => r,
            Err(e) => {
                return Proof::unverified(KIND, short(), format!("Statement failed to run: {e}"));
            }
        };
        loop {
            if Instant::now() >= deadline {
                return budget_exceeded(short(), budget);
            }
            match rows.next() {
                Ok(Some(row)) => {
                    if got.len() >= MAX_RESULT_ROWS {
                        return Proof::unverified(
                            KIND,
                            short(),
                            format!(
                                "Statement returned more than {MAX_RESULT_ROWS} rows — \
                                 refusing to prove an oversized result."
                            ),
                        );
                    }
                    let mut out = Vec::with_capacity(n_cols);
                    for c in 0..n_cols {
                        let cell = match row.get_ref(c) {
                            Ok(v) => v,
                            Err(e) => {
                                return Proof::unverified(
                                    KIND,
                                    short(),
                                    format!("Couldn't read result column {c}: {e}"),
                                );
                            }
                        };
                        match cell_to_json(cell) {
                            Ok(v) => out.push(v),
                            Err(msg) => return Proof::unverified(KIND, short(), msg),
                        }
                    }
                    got.push(out);
                }
                Ok(None) => break,
                Err(e) => {
                    return Proof::unverified(
                        KIND,
                        short(),
                        format!("Statement failed while running: {e}"),
                    );
                }
            }
        }
    }

    // Build the proof lines: what was seeded, what came back, row by row.
    let mut lines: Vec<ProofLine> = Vec::with_capacity(got.len().max(expected.len()) + 5);
    lines.push(ProofLine::info(
        seed_summary(schema.len(), seeded),
        "schema and sample rows created in a throwaway in-memory database",
    ));
    if n_cols > 0 {
        lines.push(ProofLine::info(
            format!("columns: {}", col_names.join(", ")),
            "result columns reported by SQLite",
        ));
    }
    if let Some(n) = changed {
        lines.push(ProofLine {
            ok: Some(true),
            label: format!("statement executed · {n} row{} changed", plural(n)),
            detail: None,
            level: None,
        });
    }

    let rows_n = got.len().max(expected.len());
    let mut mismatched = 0usize;
    for i in 0..rows_n {
        lines.push(match (expected.get(i), got.get(i)) {
            (Some(e), Some(g)) if row_eq(e, g) => ProofLine {
                level: None,
                ok: Some(true),
                label: truncate(&Value::Array(g.clone()).to_string(), MAX_LINE),
                detail: None,
            },
            (Some(e), Some(g)) => {
                mismatched += 1;
                ProofLine {
                    level: None,
                    ok: Some(false),
                    label: format!(
                        "got {}",
                        truncate(&Value::Array(g.clone()).to_string(), MAX_LINE)
                    ),
                    detail: Some(format!("expected {}", truncate(&e.to_string(), MAX_LINE))),
                }
            }
            (Some(e), None) => {
                mismatched += 1;
                ProofLine {
                    level: None,
                    ok: Some(false),
                    label: "missing row".into(),
                    detail: Some(format!("expected {}", truncate(&e.to_string(), MAX_LINE))),
                }
            }
            (None, Some(g)) => {
                mismatched += 1;
                ProofLine {
                    level: None,
                    ok: Some(false),
                    label: format!(
                        "unexpected extra row {}",
                        truncate(&Value::Array(g.clone()).to_string(), MAX_LINE)
                    ),
                    detail: None,
                }
            }
            (None, None) => unreachable!("rows_n is the max of both lengths"),
        });
    }

    // Honesty about the sample: if the model skipped part of the requested
    // payload, the proof ran on less than it should have.
    if extra["incomplete"].as_bool().unwrap_or(false) {
        lines.push(ProofLine::info(
            "the model omitted part of the sample payload",
            "schema, rows, columns and expectedResult are all requested; missing parts weaken the proof",
        ));
    }
    // Honesty about the dialect: the proof ran on SQLite; syntax that only
    // SQLite accepts deserves a visible caveat, not silence.
    let constructs = sqlite_only_constructs(statement);
    if !constructs.is_empty() {
        lines.push(ProofLine::warn(
            format!("SQLite-specific syntax: {}", constructs.join(", ")),
            "proven on SQLite, but may not run unchanged on Postgres or MySQL",
        ));
    }
    lines.push(ProofLine::info(
        "executed for real on in-memory SQLite",
        format!("SQLite {} — seeded, run, discarded", rusqlite::version()),
    ));

    if mismatched == 0 {
        let summary = match changed {
            Some(n) => format!("statement ran · {n} row{} changed", plural(n)),
            None => {
                let n = got.len();
                format!(
                    "query ran · {n} result row{} matched expectation",
                    plural(n)
                )
            }
        };
        Proof::verified(KIND, summary, lines)
    } else {
        // Proof::unverified would drop the lines — build the failing proof
        // explicitly so the user sees exactly which row diverged.
        Proof {
            verified: false,
            kind: KIND.into(),
            summary: "statement ran · results did not match the model's expectation".into(),
            lines,
            error: Some(format!(
                "{mismatched} of {rows_n} result row{} did not match the model's expectedResult",
                plural(rows_n)
            )),
        }
    }
}

fn budget_exceeded(short: String, budget: Duration) -> Proof {
    Proof::unverified(
        KIND,
        short,
        format!(
            "Statement exceeded the {}s proof time budget — \
             refusing to attest a run that did not finish.",
            budget.as_secs()
        ),
    )
}

/// The text after the first top-level `;`, if any non-whitespace follows it —
/// i.e. the "statement" is really two. Understands SQLite lexing: `'…'`,
/// `"…"` and backtick quoting (with doubled-quote escapes), `[…]`
/// identifiers, `--` line comments and `/* … */` block comments.
fn trailing_statement(sql: &str) -> Option<&str> {
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == q {
                        if bytes.get(i + 1) == Some(&q) {
                            i += 2; // doubled quote = escaped, stay in string
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            b'[' => {
                while i < bytes.len() && bytes[i] != b']' {
                    i += 1;
                }
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i += 1;
            }
            b';' => {
                let tail = sql[i + 1..].trim();
                return (!tail.is_empty()).then_some(tail);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// SQLite-only constructs worth a dialect warning. Deliberately small and
/// cheap: only things whose presence is unambiguous in the statement text.
fn sqlite_only_constructs(statement: &str) -> Vec<&'static str> {
    let s = statement.to_ascii_lowercase();
    let mut found = Vec::new();
    if word_boundary(&s, "autoincrement") {
        found.push("AUTOINCREMENT");
    }
    if s.contains("insert or replace") {
        found.push("INSERT OR REPLACE");
    }
    if s.contains("insert or ignore") {
        found.push("INSERT OR IGNORE");
    }
    if function_call(&s, "strftime") {
        found.push("strftime()");
    }
    if function_call(&s, "ifnull") {
        found.push("ifnull()");
    }
    found
}

/// `token` present as a whole word (not inside an identifier).
fn word_boundary(s: &str, token: &str) -> bool {
    token_present(s, token, false)
}

/// `name` present as a whole word followed by `(` — a function call.
fn function_call(s: &str, name: &str) -> bool {
    token_present(s, name, true)
}

fn token_present(s: &str, token: &str, require_call: bool) -> bool {
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut from = 0;
    while let Some(rel) = s[from..].find(token) {
        let start = from + rel;
        let end = start + token.len();
        let before_ok = start == 0 || !ident(s.as_bytes()[start - 1]);
        let after_ok = if require_call {
            s[end..].trim_start().starts_with('(')
        } else {
            match s.as_bytes().get(end) {
                Some(&c) => !ident(c),
                None => true,
            }
        };
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

/// JSON seed value → SQLite bind value. Scalars only — a nested structure in
/// a seed row is a model mistake, not something to stringify silently.
fn json_to_sql(v: &Value) -> Result<SqlValue, String> {
    Ok(match v {
        Value::Null => SqlValue::Null,
        // SQLite has no boolean type; 1/0 is its own convention.
        Value::Bool(b) => SqlValue::Integer(*b as i64),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else if let Some(f) = n.as_f64() {
                SqlValue::Real(f)
            } else {
                return Err(format!("number {n} is out of range"));
            }
        }
        Value::String(s) => SqlValue::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => {
            return Err("nested JSON is not a SQL scalar value".into());
        }
    })
}

/// SQLite result cell → JSON for comparison and display.
fn cell_to_json(cell: ValueRef<'_>) -> Result<Value, String> {
    Ok(match cell {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .ok_or_else(|| format!("non-finite float {f} in the result"))?,
        ValueRef::Text(t) => match std::str::from_utf8(t) {
            Ok(s) => Value::from(s),
            Err(_) => return Err("text result is not valid UTF-8".into()),
        },
        ValueRef::Blob(_) => {
            return Err(
                "binary result not supported — a BLOB value cannot be shown or compared honestly"
                    .into(),
            );
        }
    })
}

/// Row equality with SQL-friendly numeric tolerance: `1` and `1.0` are the
/// same number (AVG returns REAL even over INTEGERs), and an expected JSON
/// `true`/`false` matches the `1`/`0` SQLite actually stores for it.
fn row_eq(expected: &Value, got: &[Value]) -> bool {
    expected
        .as_array()
        .is_some_and(|e| e.len() == got.len() && e.iter().zip(got).all(|(a, b)| value_eq(a, b)))
}

fn value_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            x == y || matches!((x.as_f64(), y.as_f64()), (Some(p), Some(q)) if p == q)
        }
        (Value::Bool(x), Value::Number(n)) | (Value::Number(n), Value::Bool(x)) => {
            n.as_i64() == Some(*x as i64)
        }
        _ => a == b,
    }
}

fn seed_summary(tables: usize, rows: usize) -> String {
    if tables == 0 && rows == 0 {
        "no tables seeded".into()
    } else {
        format!(
            "{tables} table{}, {rows} row{} seeded",
            plural(tables),
            plural(rows)
        )
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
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

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(schema: Value, rows: Value, expected: Value) -> Value {
        json!({
            "schema": schema,
            "rows": rows,
            "columns": [],
            "expectedResult": expected,
            "incomplete": false,
        })
    }

    fn prove_with(sql: &str, schema: Value, rows: Value, expected: Value) -> Proof {
        prove_sql(sql, &extra(schema, rows, expected))
    }

    fn users_schema() -> Value {
        json!(["CREATE TABLE users (name TEXT, age INTEGER)"])
    }

    /// Three rows, one of which (Cy, 25) the age-filter queries must exclude —
    /// so a query that forgets the filter visibly fails its proof.
    fn users_rows() -> Value {
        json!({"users": [["Ada", 36], ["Bo", 41], ["Cy", 25]]})
    }

    #[test]
    fn simple_select_is_verified() {
        let p = prove_with(
            "SELECT name FROM users WHERE age > 30 ORDER BY name",
            users_schema(),
            users_rows(),
            json!([["Ada"], ["Bo"]]),
        );
        assert!(p.verified, "{:?}", p.error);
        assert!(p.summary.contains("2 result rows matched expectation"));
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok.is_none() && l.label == "1 table, 3 rows seeded"));
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok.is_none() && l.label == "columns: name"));
        assert_eq!(p.lines.iter().filter(|l| l.ok == Some(true)).count(), 2);
        assert!(p.lines.iter().any(|l| l.label.contains("in-memory SQLite")));
    }

    #[test]
    fn select_without_schema_is_verified() {
        let p = prove_with("SELECT 1 + 1", json!([]), json!({}), json!([[2]]));
        assert!(p.verified, "{:?}", p.error);
        assert!(p.lines.iter().any(|l| l.label == "no tables seeded"));
    }

    #[test]
    fn unfiltered_query_fails_against_filtered_expectation() {
        // The wrong query (missing WHERE) returns the row the sample was
        // built to exclude — the proof must show it as an extra row.
        let p = prove_with(
            "SELECT name FROM users ORDER BY name",
            users_schema(),
            users_rows(),
            json!([["Ada"], ["Bo"]]),
        );
        assert!(!p.verified);
        assert!(p.lines.iter().any(|l| l.ok == Some(false)
            && l.label.contains("unexpected extra row")
            && l.label.contains("Cy")));
    }

    #[test]
    fn wrong_expectation_fails_proof_but_keeps_lines() {
        let p = prove_with("SELECT 1", json!([]), json!({}), json!([[2]]));
        assert!(!p.verified);
        assert!(p.summary.contains("did not match"));
        assert!(p.error.unwrap().contains("1 of 1"));
        let bad = p.lines.iter().find(|l| l.ok == Some(false)).unwrap();
        assert!(bad.label.contains("got [1]"));
        assert_eq!(bad.detail.as_deref(), Some("expected [2]"));
    }

    #[test]
    fn missing_row_is_flagged() {
        let p = prove_with(
            "SELECT name FROM users WHERE age > 100",
            users_schema(),
            users_rows(),
            json!([["Ada"]]),
        );
        assert!(!p.verified);
        let bad = p.lines.iter().find(|l| l.ok == Some(false)).unwrap();
        assert_eq!(bad.label, "missing row");
        assert!(bad.detail.as_deref().unwrap().contains("Ada"));
    }

    #[test]
    fn syntax_error_is_unverified_with_sqlite_message() {
        let p = prove_with("SELEC 1", json!([]), json!({}), json!([]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("syntax error"));
        assert!(p.lines.is_empty());
    }

    #[test]
    fn unknown_table_is_unverified() {
        let p = prove_with("SELECT * FROM nope", json!([]), json!({}), json!([]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("no such table"));
    }

    #[test]
    fn multiple_statements_are_rejected() {
        let p = prove_with(
            "SELECT 1; DROP TABLE users",
            users_schema(),
            users_rows(),
            json!([[1]]),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("More than one statement"));
    }

    #[test]
    fn trailing_semicolon_is_a_single_statement() {
        let p = prove_with("SELECT 1;", json!([]), json!({}), json!([[1]]));
        assert!(p.verified, "{:?}", p.error);
    }

    #[test]
    fn semicolon_inside_a_string_literal_is_fine() {
        let p = prove_with("SELECT ';'", json!([]), json!({}), json!([[";"]]));
        assert!(p.verified, "{:?}", p.error);
    }

    #[test]
    fn semicolon_inside_a_block_comment_is_fine() {
        let p = prove_with("SELECT 1 /* a;b */", json!([]), json!({}), json!([[1]]));
        assert!(p.verified, "{:?}", p.error);
    }

    #[test]
    fn attach_is_refused() {
        let p = prove_with(
            "ATTACH DATABASE 'evil.db' AS x",
            json!([]),
            json!({}),
            json!([]),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("ATTACH"));
    }

    #[test]
    fn vacuum_into_is_refused_and_writes_no_file() {
        let target = std::env::temp_dir().join("attest_vacuum_probe.db");
        let _ = std::fs::remove_file(&target);
        let stmt = format!("VACUUM main INTO '{}'", target.display());
        let p = prove_with(&stmt, json!([]), json!({}), json!([]));
        assert!(!p.verified, "VACUUM INTO must never prove verified");
        assert!(p.error.unwrap().contains("VACUUM"));
        assert!(!target.exists(), "the proof must not write a file to disk");
    }

    #[test]
    fn oversized_result_cell_is_unverified_not_oom() {
        // A single 200 MB cell must fail the SQLITE_LIMIT_LENGTH cap and be
        // reported honestly rather than allocated.
        let p = prove_with(
            "SELECT hex(zeroblob(200000000))",
            json!([]),
            json!({}),
            json!([["irrelevant"]]),
        );
        assert!(!p.verified);
    }

    #[test]
    fn non_create_schema_entry_is_refused() {
        let p = prove_with(
            "SELECT 1",
            json!(["DROP TABLE users"]),
            json!({}),
            json!([[1]]),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("CREATE"));
    }

    #[test]
    fn broken_schema_ddl_is_unverified() {
        let p = prove_with(
            "SELECT 1",
            json!(["CREATE TABEL users (id)"]),
            json!({}),
            json!([[1]]),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("Schema statement 1 failed"));
    }

    #[test]
    fn null_results_are_verified_against_json_null() {
        let p = prove_with(
            "SELECT name, NULL FROM users WHERE age = 36",
            users_schema(),
            users_rows(),
            json!([["Ada", null]]),
        );
        assert!(p.verified, "{:?}", p.error);
    }

    #[test]
    fn integer_and_float_expectations_are_equal() {
        // AVG over INTEGERs returns REAL 2.0; an expected integer 2 must match.
        let p = prove_with(
            "SELECT AVG(n) FROM t",
            json!(["CREATE TABLE t (n INTEGER)"]),
            json!({"t": [[1], [2], [3]]}),
            json!([[2]]),
        );
        assert!(p.verified, "{:?}", p.error);
    }

    #[test]
    fn boolean_expectation_matches_sqlite_zero_one() {
        let p = prove_with(
            "SELECT active FROM t",
            json!(["CREATE TABLE t (active INTEGER)"]),
            json!({"t": [[true]]}),
            json!([[true]]),
        );
        assert!(p.verified, "{:?}", p.error);
    }

    #[test]
    fn blob_result_is_honestly_unverified() {
        let p = prove_with("SELECT x'00ff'", json!([]), json!({}), json!([[null]]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("binary result not supported"));
    }

    #[test]
    fn non_finite_float_is_honestly_unverified() {
        // 9e999 overflows to +Infinity, which JSON cannot represent.
        let p = prove_with("SELECT 9e999", json!([]), json!({}), json!([[null]]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("non-finite"));
    }

    #[test]
    fn dml_is_proven_via_changes_count() {
        let p = prove_with(
            "DELETE FROM users WHERE age > 30",
            users_schema(),
            users_rows(),
            json!([]),
        );
        assert!(p.verified, "{:?}", p.error);
        assert!(p.summary.contains("2 rows changed"));
        assert!(p
            .lines
            .iter()
            .any(|l| l.ok == Some(true) && l.label.contains("2 rows changed")));
    }

    #[test]
    fn dml_with_nonempty_expectation_fails() {
        // The model was told expectedResult is [] for row-less statements; a
        // grid it invented for a DELETE must not silently pass.
        let p = prove_with(
            "DELETE FROM users WHERE age > 30",
            users_schema(),
            users_rows(),
            json!([["Ada"]]),
        );
        assert!(!p.verified);
        assert!(p.lines.iter().any(|l| l.label == "missing row"));
    }

    #[test]
    fn nested_seed_value_is_refused() {
        let p = prove_with(
            "SELECT 1",
            json!(["CREATE TABLE t (x TEXT)"]),
            json!({"t": [[["nested"]]]}),
            json!([[1]]),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("not a SQL scalar"));
    }

    #[test]
    fn inconsistent_row_arity_is_refused() {
        let p = prove_with(
            "SELECT 1",
            json!(["CREATE TABLE t (a, b)"]),
            json!({"t": [[1, 2], [3]]}),
            json!([[1]]),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("arrays of 2 values"));
    }

    #[test]
    fn seed_row_cap_is_enforced() {
        let rows: Vec<Value> = (0..MAX_SEED_ROWS as i64 + 1).map(|i| json!([i])).collect();
        let p = prove_with(
            "SELECT count(*) FROM t",
            json!(["CREATE TABLE t (x INTEGER)"]),
            json!({ "t": rows }),
            json!([[MAX_SEED_ROWS + 1]]),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains(&MAX_SEED_ROWS.to_string()));
    }

    #[test]
    fn result_row_cap_is_enforced() {
        let rows: Vec<Value> = (0..MAX_RESULT_ROWS as i64 + 50)
            .map(|i| json!([i]))
            .collect();
        let expected: Vec<Value> = (0..MAX_RESULT_ROWS as i64 + 50)
            .map(|i| json!([i]))
            .collect();
        let p = prove_with(
            "SELECT x FROM t",
            json!(["CREATE TABLE t (x INTEGER)"]),
            json!({ "t": rows }),
            Value::Array(expected),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains(&MAX_RESULT_ROWS.to_string()));
    }

    #[test]
    fn oversized_payload_is_unverified() {
        let big = "x".repeat(MAX_EXTRA_BYTES + 1024);
        let p = prove_with("SELECT 1", json!([]), json!({"t": [[big]]}), json!([[1]]));
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("proof cap"));
    }

    #[test]
    fn exhausted_time_budget_is_unverified() {
        // A zero budget trips the deadline on the very first row — the same
        // branch a genuinely slow statement hits after the real 3s budget.
        let p = prove_sql_with_budget(
            "SELECT 1",
            &extra(json!([]), json!({}), json!([[1]])),
            Duration::ZERO,
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("time budget"));
    }

    #[test]
    fn missing_expected_result_is_unverified() {
        let p = prove_sql(
            "SELECT 1",
            &json!({"schema": [], "rows": {}, "columns": [], "expectedResult": null, "incomplete": true}),
        );
        assert!(!p.verified);
        assert!(p.error.unwrap().contains("expectedResult"));
    }

    #[test]
    fn incomplete_payload_is_noted_on_success() {
        let p = prove_sql(
            "SELECT 1",
            &json!({"schema": null, "rows": null, "columns": null, "expectedResult": [[1]], "incomplete": true}),
        );
        assert!(p.verified, "{:?}", p.error);
        assert!(p
            .lines
            .iter()
            .any(|l| l.label.contains("omitted part of the sample payload")));
    }

    #[test]
    fn sqlite_specific_syntax_gets_a_warn_line() {
        let p = prove_with(
            "SELECT ifnull(name, 'anon') FROM users",
            users_schema(),
            users_rows(),
            json!([["Ada"], ["Bo"], ["Cy"]]),
        );
        assert!(p.verified, "{:?}", p.error);
        let warn = p
            .lines
            .iter()
            .find(|l| l.level.as_deref() == Some("warn"))
            .expect("expected a dialect warn line");
        assert!(warn.label.contains("ifnull()"));
        assert!(warn.detail.as_deref().unwrap().contains("Postgres"));
    }

    #[test]
    fn portable_sql_has_no_warn_line() {
        let p = prove_with(
            "SELECT name FROM users WHERE age > 30 ORDER BY name",
            users_schema(),
            users_rows(),
            json!([["Ada"], ["Bo"]]),
        );
        assert!(p.verified);
        assert!(!p.lines.iter().any(|l| l.level.as_deref() == Some("warn")));
    }

    #[test]
    fn warn_detection_respects_word_boundaries() {
        // Identifiers merely containing the token must not trigger the warn.
        let p = prove_with(
            "SELECT autoincrements FROM t",
            json!(["CREATE TABLE t (autoincrements INTEGER)"]),
            json!({"t": [[7]]}),
            json!([[7]]),
        );
        assert!(p.verified, "{:?}", p.error);
        assert!(!p.lines.iter().any(|l| l.level.as_deref() == Some("warn")));
        assert!(
            sqlite_only_constructs("CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT)")
                .contains(&"AUTOINCREMENT")
        );
        assert!(sqlite_only_constructs("select strftime('%Y', d) from t").contains(&"strftime()"));
        assert!(sqlite_only_constructs("SELECT * FROM notifnull").is_empty());
    }

    #[test]
    fn trailing_statement_scanner_understands_sql_lexing() {
        assert_eq!(trailing_statement("SELECT 1"), None);
        assert_eq!(trailing_statement("SELECT 1;"), None);
        assert_eq!(trailing_statement("SELECT 1;  "), None);
        assert_eq!(
            trailing_statement("SELECT 1; DROP TABLE x"),
            Some("DROP TABLE x")
        );
        assert_eq!(
            trailing_statement("SELECT ';' ; DROP TABLE x"),
            Some("DROP TABLE x")
        );
        assert_eq!(trailing_statement("SELECT ';'"), None);
        assert_eq!(trailing_statement("SELECT 'it''s; fine'"), None);
        assert_eq!(trailing_statement(r#"SELECT ";" FROM t"#), None);
        assert_eq!(trailing_statement("SELECT [a;b] FROM t"), None);
        assert_eq!(trailing_statement("SELECT 1 /* ; */"), None);
        assert_eq!(trailing_statement("SELECT 1 -- ; comment"), None);
    }

    #[test]
    fn prove_reads_extra_end_to_end() {
        let raw = r#"{"sql": "SELECT name FROM users WHERE age > 30 ORDER BY name",
            "dialect": "sqlite",
            "schema": ["CREATE TABLE users (name TEXT, age INTEGER)"],
            "rows": {"users": [["Ada", 36], ["Bo", 41], ["Cy", 25]]},
            "columns": ["name"],
            "expectedResult": [["Ada"], ["Bo"]],
            "explanation": "adults by name"}"#;
        let a = SqlProvider.parse(raw, "adults", "UTC").unwrap();
        assert_eq!(a.provider_id, "sql");
        assert_eq!(
            a.content,
            "SELECT name FROM users WHERE age > 30 ORDER BY name"
        );
        assert_eq!(a.explanation, "adults by name");
        assert_eq!(a.extra["incomplete"], false);
        let p = SqlProvider.prove(&a);
        assert!(p.verified, "{:?}", p.error);
    }

    #[test]
    fn parse_flags_missing_payload_fields() {
        let raw = r#"{"sql": "SELECT 1", "expectedResult": [[1]]}"#;
        let a = SqlProvider.parse(raw, "", "UTC").unwrap();
        assert_eq!(a.extra["incomplete"], true);
        assert_eq!(a.extra["schema"], Value::Null);
        // And the proof still runs honestly, noting the omission.
        let p = SqlProvider.prove(&a);
        assert!(p.verified, "{:?}", p.error);
        assert!(p.lines.iter().any(|l| l.label.contains("omitted")));
    }

    #[test]
    fn parse_collapses_multiline_statement_before_proving() {
        // Core rejects control characters at Accept — the proven statement
        // must already be the single-line string that will be inserted.
        let raw = r#"{"sql": "SELECT name\n  FROM users\n  WHERE age > 30",
            "schema": ["CREATE TABLE users (name TEXT, age INTEGER)"],
            "rows": {"users": [["Ada", 36]]}, "columns": ["name"],
            "expectedResult": [["Ada"]]}"#;
        let a = SqlProvider.parse(raw, "", "UTC").unwrap();
        assert_eq!(a.content, "SELECT name FROM users WHERE age > 30");
        assert!(SqlProvider.prove(&a).verified);
    }

    #[test]
    fn parse_rejects_multiline_statement_with_line_comment() {
        // A `--` comment runs to end-of-line; collapsing the newline would
        // swallow the rest of the statement into the comment.
        let raw = r#"{"sql": "SELECT 1 -- one\nFROM t", "expectedResult": []}"#;
        let err = SqlProvider.parse(raw, "", "UTC").unwrap_err();
        assert!(err.to_string().contains("--"), "{err}");
    }

    #[test]
    fn parse_rejects_non_whitespace_control_characters() {
        let raw = "{\"sql\": \"SELECT\\u0007 1\\nFROM t\", \"expectedResult\": []}";
        assert!(SqlProvider.parse(raw, "", "UTC").is_err());
    }

    #[test]
    fn parse_rejects_missing_or_empty_statement() {
        assert!(SqlProvider
            .parse(r#"{"explanation": "no sql"}"#, "", "UTC")
            .is_err());
        assert!(SqlProvider.parse(r#"{"sql": "   "}"#, "", "UTC").is_err());
        assert!(SqlProvider.parse("no json here", "", "UTC").is_err());
    }

    #[test]
    fn parse_survives_fenced_output() {
        let raw = "```json\n{\"sql\": \"SELECT 1\", \"expectedResult\": [[1]]}\n```";
        assert_eq!(
            SqlProvider.parse(raw, "", "UTC").unwrap().content,
            "SELECT 1"
        );
    }

    #[test]
    fn detect_sql_word_scores_high() {
        assert!(SqlProvider.detect("sql for top customers by revenue") >= 0.5);
    }

    #[test]
    fn detect_select_and_table_score_above_threshold() {
        assert!(SqlProvider.detect("select all users older than 30 from the users table") >= 0.25);
    }

    #[test]
    fn detect_join_and_query_score_above_threshold() {
        assert!(SqlProvider.detect("query to join orders with customers") >= 0.25);
        assert!(SqlProvider.detect("total sales per region, group by region") >= 0.25);
        assert!(SqlProvider.detect("upsert a row into the settings table") >= 0.25);
        assert!(SqlProvider.detect("database query for latest signups") >= 0.25);
    }

    #[test]
    fn detect_plain_prose_stays_low() {
        assert!(SqlProvider.detect("hello world") < 0.25);
    }

    #[test]
    fn detect_cron_input_stays_low() {
        assert!(SqlProvider.detect("every friday at 6pm") < 0.25);
        assert!(SqlProvider.detect("run the query daily") < 0.25);
    }

    #[test]
    fn detect_regex_input_stays_low() {
        assert!(SqlProvider.detect("regex for emails") < 0.25);
        assert!(SqlProvider.detect("regex to select matching lines") < 0.25);
    }

    #[test]
    fn detect_jq_input_stays_low() {
        assert!(SqlProvider.detect("jq to get the user ids") < 0.25);
        assert!(SqlProvider.detect("extract the name field from this json") < 0.25);
        assert!(SqlProvider.detect("select the name field from this json") < 0.25);
        assert!(SqlProvider.detect(r#"select the ids from [{"id": 1}]"#) < 0.25);
    }

    #[test]
    fn detect_datefmt_input_stays_low() {
        assert!(SqlProvider.detect("format date as iso 8601") < 0.25);
        assert!(SqlProvider.detect("strftime for year-month-day") < 0.25);
        assert!(SqlProvider.detect("date format like yyyy-mm-dd") < 0.25);
    }

    #[test]
    fn detect_sql_ask_survives_a_datefmt_word() {
        // "sql query using strftime" is still a SQL ask — the penalty must
        // dent the score, not sink it.
        assert!(SqlProvider.detect("sql query using strftime to bucket by month") >= 0.25);
    }
}
