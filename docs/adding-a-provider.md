# Adding a provider

A provider is one file in `src-tauri/src/providers/` plus one line in
`registry()`. This walkthrough uses the **regex** provider
(`src-tauri/src/providers/regex.rs`) as the worked example — read it alongside
this page. `cron.rs` and `jq.rs` are the other two reference implementations.

Before writing code, design the proof. If you can't describe how the artifact
will be *actually executed or evaluated in-process*, the provider isn't ready
(see [the honesty bar](#the-honesty-bar-for-prove) below). Opening an issue to
discuss the proof design first is encouraged.

## 1. The file

Create `src-tauri/src/providers/yourthing.rs` and implement the `Provider`
trait from `providers/mod.rs`. The six methods, as the regex provider fills
them in:

### `id()` and `aliases()`

```rust
fn id(&self) -> &'static str { "regex" }
fn aliases(&self) -> &'static [&'static str] { &["re"] }
```

`id()` is the stable identifier *and* the explicit prefix users type
(`regex: match ISO dates`). Aliases are extra prefixes (`re:`). Keep prefixes
at 6 characters or fewer — the router only treats short leading tokens as
prefixes so real colons in input (`9:30 every day`) survive.

### `detect()`

Return a confidence in `[0.0, 1.0]` that a prefix-less input is yours. The
router picks the highest score, but only at or above the floor (0.25) —
below it the user gets an honest "please prefix" error instead of a guess.
Be conservative: keyword evidence ("regex", "pattern", "matches") scores
high; generic phrasing should score near zero. A provider that over-claims
steals inputs from others and wastes the user's LLM round-trip.

### `build_messages()`

Return the chat messages. Ask for **strict JSON with an exact shape**, and —
crucially — ask for everything the proof needs. The regex prompt requires the
model to return the pattern *and* concrete test cases:

```json
{
  "pattern": "...",
  "positive": ["strings that must match"],
  "negative": ["strings that must not match"],
  "explanation": "..."
}
```

Without model-supplied (or user-supplied) test cases there is nothing to prove
against. Designing the JSON shape *is* designing the proof.

### `parse()`

Turn the raw model output into an `Artifact` (`model.rs`). Use
`llm::extract_json` — models wrap JSON in prose and code fences; it handles
that. `Artifact.content` is the exact text that will be inserted;
`Artifact.extra` carries the provider-specific data the proof needs (for
regex: the test cases). Return `AppError::MalformedOutput` for anything that
doesn't parse — never "repair" output into something the model didn't say.

### `prove()`

Actually run the artifact. The regex provider:

1. Compiles `content` with `fancy_regex::Regex::new`. Compile failure →
   `Proof::unverified` with the compiler's error.
2. Runs the compiled pattern against **every** positive and negative case.
3. Emits one `ProofLine` per case with `ok: Some(true/false)` — the panel
   shows real ✓/✗ per case, not a summary claim.
4. Returns `Proof::verified(..)` only if **all** cases pass. Any failing case
   → `Proof::unverified` naming the case that failed.
5. No test cases to run against → `Proof::unverified("…", "…", "no test cases
   to prove against")`. An unexercised pattern is not a proven pattern.

`prove()` is synchronous, in-process, and must be fast (it runs on every
generation). Guard against pathological artifacts — e.g. `fancy-regex`
backtracking limits, input size caps — so a malicious model output can't hang
the app.

## 2. The registry line

In `src-tauri/src/providers/mod.rs`:

```rust
pub mod yourthing;
// ...
vec![
    Box::new(cron::CronProvider),
    Box::new(regex::RegexProvider),
    Box::new(jq::JqProvider),
    Box::new(yourthing::YourThingProvider),
]
```

That's the entire integration. Routing, streaming, error surfaces, insertion
and the proof panel all pick the new provider up. The `ambiguous` error's
prefix hint is built from the registry, so it updates itself too.

## 3. Required tests

Proof engines are pure functions — test them hard. Put `#[cfg(test)]` tests in
your provider file (see the bottom of `cron.rs` and `regex.rs` for the style)
and cover at minimum:

1. **Happy path** — a valid artifact proves `verified: true`, and the proof
   lines say what you expect.
2. **Proof-must-fail** — an artifact that is *plausible but wrong* (a regex
   that compiles but fails a negative case; a cron that parses but never
   fires; a jq program that runs but returns the wrong shape) must come back
   `verified: false`. This is the single most important test: it demonstrates
   your proof can actually catch a lie, which is the whole point.
3. **Invalid artifact** — garbage input to `prove()` returns
   `Proof::unverified`, never a panic.
4. **Adversarial cases** — whatever an LLM could plausibly get subtly wrong
   in your domain: catastrophic-backtracking regexes, `0 0 30 2 *`
   (February 30th), unicode, empty strings, huge inputs.
5. **`parse()` rejection** — malformed model JSON yields
   `AppError::MalformedOutput`, not a half-filled artifact.

Run them with:

```bash
cargo test --manifest-path src-tauri/Cargo.toml yourthing
```

## The honesty bar for `prove()`

This is the project's one non-negotiable, so it is stated bluntly:

- The proof must be the artifact **actually running** — compiled, executed,
  evaluated — by a real in-process engine. "It looks right", "the model said
  so", regexes-checking-regexes, or replaying the model's own claimed output
  are not proofs.
- Anything you cannot genuinely verify returns `Proof::unverified` with a
  truthful reason the user can read. Unverified is a respectable, honest
  outcome; a fake ✓ is the only unacceptable one.
- **Never execute LLM output in a shell**, spawn a process with it, or eval it
  with more privilege than a sandboxed in-process interpreter. If your domain
  seems to need a shell (like git), your proof needs a dry-run/explain design
  instead — see the git entry in [ROADMAP.md](../ROADMAP.md).
- Partial verification must be labelled as such. If you can prove syntax but
  not semantics, say exactly that in the proof lines; don't let a syntax
  check wear a semantics badge.

PRs that weaken this bar are not merged, regardless of how good the rest is —
see [CONTRIBUTING.md](../CONTRIBUTING.md).
