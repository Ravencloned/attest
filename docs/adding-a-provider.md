# Adding a provider

A provider is one file in `src-tauri/src/providers/` plus one line in
`registry()` — and that is genuinely the whole integration. The `Provider`
trait carries the provider's UI metadata (`hint()`, `example()`), and the
frontend fetches ids, aliases, hints and example chips at runtime through the
`providers_meta` command, so no frontend file needs to change when a provider
lands. This walkthrough uses the **regex** provider
(`src-tauri/src/providers/regex.rs`) as the worked example — read it alongside
this page. `cron.rs`, `jq.rs`, `sql.rs` and `datefmt.rs` are the other
reference implementations.

Before writing code, design the proof. If you can't describe how the artifact
will be *actually executed or evaluated in-process*, the provider isn't ready
(see [the honesty bar](#the-honesty-bar-for-prove) below). Opening an issue to
discuss the proof design first is encouraged.

## 1. The file

Create `src-tauri/src/providers/yourthing.rs` and implement the `Provider`
trait from `providers/mod.rs`. The eight methods, as the regex provider fills
them in:

### `id()` and `aliases()`

```rust
fn id(&self) -> &'static str { "regex" }
fn aliases(&self) -> &'static [&'static str] { &["re"] }
```

`id()` is the stable identifier *and* the explicit prefix users type
(`regex: match ISO dates`). Aliases are extra prefixes (`re:`). Prefixes of any
length route: the router treats a leading token as a prefix only when it is no
longer than the longest registered id or alias (the cap is derived from the
registry), so real colons in input (`9:30 every day`) still survive.

### `hint()` and `example()`

```rust
fn hint(&self) -> &'static str { "regular expression" }
fn example(&self) -> &'static str { "regex for emails on my domain" }
```

`hint()` is the short human label for the artifact type (keep it under ~24
characters — it drives the popup's provider badge). `example()` is one
realistic query, rendered as a clickable chip in the popup's idle state. Both
reach the frontend through `providers_meta`, which serves
`[{ id, aliases, hint, example }]` straight from the registry — this is why
adding a provider never touches the frontend.

### `detect()`

Return a confidence in `[0.0, 1.0]` that a prefix-less input is yours. The
router picks the highest score, but only at or above the floor (0.25) —
below it the user gets an honest "please prefix" error instead of a guess.
Be conservative: keyword evidence ("regex", "pattern", "matches") scores
high; generic phrasing should score near zero. Match short tokens as whole
words (see the word-splitting at the top of `regex.rs::detect`), or "match"
fires inside "rematch". Providers also *penalize* each other's strong
signals symmetrically — schedule words push regex's score down, JSON words
push cron's down — so keep the signal lists in sync with the other providers
when you add one. A provider that over-claims steals inputs from others and
wastes the user's LLM round-trip.

### `build_messages()`

Return the chat messages. Ask for **strict JSON with an exact shape**, and —
crucially — ask for everything the proof needs. The regex prompt requires the
model to return the pattern *and* concrete test cases:

```json
{
  "pattern": "<regex, no surrounding slashes>",
  "flags": "<subset of i m s, or empty>",
  "explanation": "<one short sentence>",
  "tests": [
    { "text": "user@example.com", "shouldMatch": true },
    { "text": "not-an-email", "shouldMatch": false }
  ]
}
```

Without model-supplied (or user-supplied) test cases there is nothing to prove
against. Designing the JSON shape *is* designing the proof.

### `parse()`

Turn the raw model output into an `Artifact` (`model.rs`). Use
`llm::extract_json` — models wrap JSON in prose and code fences; it handles
that. `Artifact.content` is the exact text that will be inserted;
`Artifact.extra` carries the provider-specific data the proof needs (for
regex: the test cases, plus the flags for display). Return
`AppError::MalformedOutput` for anything that doesn't parse — never "repair"
output into something the model didn't say.

Two rules with teeth here:

- **The proven string must be the delivered string, byte for byte.** The
  regex provider folds non-empty `flags` into the content itself as an inline
  group (`(?i)pattern`) at parse time, then proves *that* string — proving a
  bare pattern and re-applying flags later would attest a different regex
  than the one inserted. Validate anything that changes the content (regex
  rejects unknown flag letters) at parse time, for the same reason.
- **Artifacts are single-line.** The core rejects control characters in the
  artifact at generation time and again at the insertion boundary — a
  multi-line artifact would let an Enter keypress reach a terminal. If your
  domain legitimately produces multi-line text (jq programs often arrive
  with newlines), normalize it at `parse()` time the way `jq.rs` does:
  collapse newlines/tabs to single spaces, and reject anything with
  non-whitespace control characters left over. Never rely on someone
  downstream flattening it for you.

### `prove()`

Actually run the artifact. The regex provider:

1. Compiles `content` with `fancy_regex::Regex::new`. Compile failure →
   `Proof::unverified` with the compiler's error.
2. Runs the compiled pattern against **every** test case.
3. Emits one `ProofLine` per case with `ok: Some(true/false)` — the panel
   shows real ✓/✗ per case, not a summary claim.
4. Returns `Proof::verified(..)` only if **all** cases pass.
5. No test cases to run against → `Proof::unverified("…", "…", "no test cases
   to prove against")`. An unexercised pattern is not a proven pattern.

When a case fails, don't reach for `Proof::unverified(..)` — it carries no
lines, and the user deserves to see exactly which case failed. Build the
failing proof as a struct literal that keeps the per-case lines:

```rust
Proof {
    verified: false,
    kind: KIND.into(),
    summary,
    lines, // every per-case ✓/✗ line, preserved
    error: Some(format!("{failed} of {total} test cases did not behave as expected")),
}
```

For honest caveats the user must not miss — true statements about the proven
artifact that predict real breakage elsewhere — use `ProofLine::warn(..)`.
It renders as a distinct ⚠ line (e.g. the regex provider's note that an
inline `(?i)` group is rejected by JavaScript's `RegExp`). Plain context
lines (naming the engine, stating scope) use `ProofLine::info(..)`.

`prove()` is synchronous and in-process. The core runs it on a blocking
thread under a **shared 5-second timeout** (`commands::prove_with_timeout`),
so a pathological artifact can hang neither the popup nor the tokio runtime —
on timeout the artifact comes back honestly **Unverified** with the reason.
That is a safety net, not a license to be slow: providers should still
self-limit like `jq.rs` does with its own 3-second execution budget (and its
output-count and output-size caps), because a timed-out proof thread lingers
until its computation actually ends. Guard against pathological artifacts —
`fancy-regex` backtracking limits, input size caps — so a malicious model
output can't chew a core for long.

## 2. The registry line

In `src-tauri/src/providers/mod.rs`:

```rust
pub mod yourthing;
// ...
vec![
    Box::new(cron::CronProvider),
    Box::new(regex::RegexProvider),
    Box::new(jq::JqProvider),
    Box::new(sql::SqlProvider),
    Box::new(datefmt::DateFmtProvider),
    Box::new(yourthing::YourThingProvider),
]
```

That's the entire integration. Routing, streaming, error surfaces, insertion
and the proof panel all pick the new provider up. The `ambiguous` error's
prefix hint is built from the registry, and the popup's provider badge and
example chips come from `providers_meta` at runtime — they all update
themselves.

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
   `AppError::MalformedOutput`, not a half-filled artifact. Include the
   single-line rule: content with control characters is normalized or
   rejected here, never passed through.
6. **Byte-identity** — the string your proof exercises is exactly
   `artifact.content` (see `proven_regex_is_byte_identical_to_inserted_content`
   in `regex.rs` for the pattern).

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
  seems to need a shell (like git), your proof needs a different design
  entirely — see the git entry in [ROADMAP.md](../ROADMAP.md) for why that
  provider remains unshipped rather than shipping with a diluted proof.
- Partial verification must be labelled as such. If you can prove syntax but
  not semantics, say exactly that in the proof lines; don't let a syntax
  check wear a semantics badge. Use `ProofLine::warn` for caveats that
  predict real breakage (dialect differences, portability limits).

PRs that weaken this bar are not merged, regardless of how good the rest is —
see [CONTRIBUTING.md](../CONTRIBUTING.md).
