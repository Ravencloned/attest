# Contributing to Attest

Thanks for your interest! Attest is young and contributions of every size are
welcome — bug reports, docs fixes, new proof providers, platform work.

## Ground rules (the soul of the project)

Attest's one promise is that **proof is never faked**. Every provider must
*actually run or evaluate* its artifact to produce the proof panel. If a result
can't be proven, it must be shown as **unverified** — never dressed up as
proven. PRs that weaken this (mock proofs, "should be fine" heuristics
presented as verification) won't be merged, no matter how nice the rest is.

Two more non-negotiables:

- **No LLM output is ever executed in a shell.** Proof engines are in-process
  evaluators (cron computation, regex matching, …), never `sh -c`.
- **Secrets never touch disk or logs.** API keys live in the OS keychain only.

## Dev setup

Prerequisites are in the [README](README.md#requirements-building-from-source). Then:

```bash
npm install
npm start        # tauri dev — compiles the Rust core and launches the app
```

Useful checks before you push (CI runs all of these):

```bash
npx tsc --noEmit                                  # frontend types
npm run lint                                      # frontend lint (eslint)
npm test                                          # frontend tests (vitest)
npm run build                                     # frontend build
cargo fmt --check    --manifest-path src-tauri/Cargo.toml
cargo clippy         --manifest-path src-tauri/Cargo.toml --locked -- -D warnings
cargo test           --manifest-path src-tauri/Cargo.toml --locked
```

CI additionally checks the crate on the MSRV (Rust 1.82) and runs a
supply-chain audit: `cargo deny check advisories bans licenses sources`
(configured in `src-tauri/deny.toml` — advisory ignores and the license
allow-list are documented inline there) plus `npm audit` on runtime
dependencies. If you add a dependency, expect the audit job to have an
opinion about it.

## Adding a proof provider (git, sql, …)

This is the most valuable kind of contribution. A provider is one file in
`src-tauri/src/providers/` implementing the `Provider` trait, plus one line in
`registry()`. The full walkthrough — with `regex.rs` as the worked example —
is in **[docs/adding-a-provider.md](docs/adding-a-provider.md)**; `cron.rs`,
`regex.rs`, `jq.rs`, `sql.rs` and `datefmt.rs` are the reference
implementations to read first.

The short version:

1. `id()` / `aliases()` — stable id, also the explicit prefix users type
   (`regex:` / `re:`, `jq:`, `sql:`, `date:`).
2. `hint()` / `example()` — the popup's provider badge label and example
   chip; served to the frontend at runtime via `providers_meta`, so no
   frontend change is needed.
3. `detect()` — conservative confidence score for prefix-less routing.
4. `build_messages()` — the prompt. Ask for strict JSON with an exact shape,
   including whatever the proof needs (e.g. test cases).
5. `parse()` — turn model JSON into an `Artifact` (use `llm::extract_json`).
   Artifacts are single-line: normalize or reject control characters here.
6. `prove()` — **actually evaluate the artifact** and return a `Proof`.
   Return `Proof::unverified(..)` for anything you can't genuinely verify.

Add unit tests for `prove()` covering: a valid artifact, an invalid one, at
least one adversarial case (e.g. an expression that parses but never fires),
and a **proof-must-fail** case — a plausible-but-wrong artifact that your
proof demonstrably catches.

## Pull requests

- Keep PRs focused; separate refactors from behavior changes.
- Every behavior change needs a test where the code is testable (proof engines
  always are).
- Describe how you *manually* verified the end-to-end flow (hotkey → generate
  → proof → insert) on your OS.

## Reporting bugs

Please include your OS + version, the provider/model you used, what you typed,
what the proof panel showed, and what you expected. Never paste your API key.

## Security

See [SECURITY.md](SECURITY.md) — please don't open public issues for
vulnerabilities.
