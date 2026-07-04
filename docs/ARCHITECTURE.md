# Architecture

Attest is a Tauri 2 app: a Rust core (`src-tauri/src/`) and a React 18 + TypeScript
frontend (`src/`). The core owns everything with consequences — hotkey, focus,
keychain, LLM streaming, proof engines, insertion. The frontend is a thin popup
that renders state and forwards intent.

## Module map

```
src-tauri/src/
  lib.rs            app wiring: plugins, global hotkey, tray, command registry
  main.rs           thin binary entry point
  commands.rs       IPC surface (generate / accept_and_insert / settings / keychain)
  llm.rs            OpenAI-compatible streaming client + strict JSON extraction
  providers/
    mod.rs          Provider trait + routing + registry
    cron.rs         proof: next 5 fire times computed by croner in the user's tz
    regex.rs        proof: pattern compiled (fancy-regex) + run against test cases
    jq.rs           proof: program executed on the sample JSON (jaq)
  platform/
    mod.rs          insert-at-cursor + clipboard save/restore (shared logic)
    windows.rs      focus capture/restore, UIPI check, clipboard sequence (Win32)
    unix.rs         macOS/Linux seam (no focus capture yet)
  secrets.rs        API key in the OS keychain (keyring crate)
  settings.rs       non-secret settings, JSON in the app config dir, atomic writes
  popup.rs          cursor-positioned, screen-clamped popup show/hide
  hotkey.rs         global-shortcut registration
  state.rs          shared app state (generation ids, captured focus handle)
  model.rs          serde types — the IPC contract (mirrors src/types.ts)
  error.rs          typed errors -> { code, message } for the UI
src/
  Popup.tsx etc.    popup + settings UI, streaming display, proof panel
  api.ts            invoke/event wrappers for the commands above
  types.ts          the TypeScript mirror of model.rs
```

## The Provider trait

Every artifact type is one self-contained module implementing `Provider`
(`providers/mod.rs`). Adding a type is a new file plus one line in `registry()`;
the core never changes.

```rust
pub trait Provider: Send + Sync {
    /// Stable id, e.g. "cron". Also usable as an explicit prefix (`cron:`).
    fn id(&self) -> &'static str;

    /// Extra names accepted as an explicit `prefix:` (e.g. `re:` for regex).
    fn aliases(&self) -> &'static [&'static str] { &[] }

    /// Confidence in [0.0, 1.0] that this provider fits the input.
    fn detect(&self, input: &str) -> f32;

    /// Chat messages asking the model to produce this artifact as strict JSON.
    /// `tz` is the user's resolved IANA timezone.
    fn build_messages(&self, input: &str, tz: &str) -> Vec<Message>;

    /// Parse the raw model output into a structured Artifact.
    fn parse(&self, raw: &str, input: &str, tz: &str) -> AppResult<Artifact>;

    /// ACTUALLY run/validate the artifact and return a proof. If it cannot be
    /// proven, return Proof::unverified(..) — never fabricate success.
    fn prove(&self, artifact: &Artifact) -> Proof;
}
```

The shared generation engine (`commands::generate`) owns the LLM streaming loop;
a provider only declares *how* to prompt, *how* to parse, and *how* to prove.

## Routing

Precedence, from `providers::route()`:

1. **Forced** — the UI can pin a provider (e.g. the user clicked a provider chip).
2. **Explicit prefix** — a leading `id:` or alias (`cron:`, `regex:`, `re:`, `jq:`).
   Only short, whitespace-free leading tokens count, so real colons
   (`9:30 every day`, URLs) are left alone; an unrecognized token before `:` is
   treated as content, not an error.
3. **Confidence** — highest `detect()` score wins, but only at or above the
   floor (`MIN_CONFIDENCE = 0.25`). Below it, Attest returns the `ambiguous`
   error asking the user to prefix. Refusing to guess beats guessing wrong: a
   misroute wastes an LLM round-trip and erodes trust in the proof.

## Proof honesty — the invariants

These are load-bearing; PRs that weaken them are rejected regardless of merit
elsewhere (see [CONTRIBUTING.md](../CONTRIBUTING.md)).

1. `prove()` must **actually execute or evaluate** the artifact with a real,
   in-process engine: `croner` computes fire times, `fancy-regex` compiles and
   runs the pattern against every test case, `jaq` executes the jq program on
   the sample JSON. A proof is a demonstration, not an assertion.
2. Anything that cannot be genuinely verified returns `Proof::unverified(..)`
   with a truthful, human-readable reason. `verified: false` renders as the
   amber **Unverified** panel — never as a soft success.
3. **No LLM output is ever executed in a shell.** Proof engines are in-process
   evaluators only. This is also why the planned git provider's proof is a
   dry-run/explain, not execution.
4. Proof failure is a first-class outcome, not an error path: the artifact is
   still shown, honestly labelled, and the user decides.

## IPC / wire contract

- Types live in `model.rs` and must stay in sync with `src/types.ts`. All
  multi-word fields use `#[serde(rename_all = "camelCase")]`.
- Every command error serializes to `{ code, message }` (`error.rs`): a stable
  machine `code` (`no_api_key`, `bad_api_key`, `provider_unavailable`,
  `network`, `malformed_output`, `no_provider`, `ambiguous`, `keychain`,
  `settings`, `insert`, `cancelled`, `unknown`) plus a human message. The
  frontend branches on `code` and always has something honest to show —
  nothing fails silently.
- A successful generation returns `GenerationResult { providerId, artifact,
  proof, raw? }`. `Artifact` carries the exact insertable `content`, an
  `explanation`, and provider-specific `extra`. `Proof` carries `verified`,
  a `summary`, and per-line results (`ok: true/false/null` drives ✓/✗/•).
- Streaming tokens are emitted as `GenChunk { id, delta }` events. The
  monotonic generation `id` lets the popup drop chunks from a superseded or
  cancelled generation instead of rendering them — the fix for the
  cancel/regenerate race.
- Settings are non-secret JSON in the app config dir, written atomically
  (write-temp-then-rename) and loaded with `#[serde(default)]` so partial or
  older files never wipe state. The API key is **not** in settings; it lives
  only in the OS keychain via `secrets.rs`.

## Insertion pipeline

The end-to-end path for Accept, in order (`platform/mod.rs`):

1. **Focus capture** — the instant the hotkey fires, *before* the popup is
   shown, the currently focused window is snapshotted (`capture_focus()`).
2. **Hide** — on Accept the popup hides, then focus is restored to the captured
   window and **verified** to actually be foreground. If the window is gone or
   can't take focus, Attest never types blindly — it degrades to the clipboard
   with an explicit notice.
3. **Sanitize** — the artifact is flattened to a **single line** before any
   synthetic input. A multi-line LLM output can therefore never inject an
   Enter keypress into a terminal (which would execute a command).
4. **Type** — primary path is direct typing (`SendInput` via `enigo`). On
   Windows, UIPI is checked first: typing into an elevated (admin) window is
   silently discarded by the OS, so Attest detects that case up front and
   falls back honestly instead of "succeeding" into nowhere.
5. **Paste fallback** — if typing fails, the user's clipboard is snapshotted
   (text, image, or file-list; unreadable formats are never destroyed), the
   text is pasted with the OS shortcut, and the original clipboard is restored
   after a short delay. On **Windows** the restore is guarded by the OS
   clipboard sequence number, so a concurrent copy by the user is never
   stomped. **macOS/Linux** expose no such counter, so there the restore is
   best-effort and may overwrite a copy the user made during that delay.
6. **Last resort** — the text is left on the clipboard and the outcome message
   says exactly that. Every outcome (`typed` / `pasted` / `clipboard`) is
   reported truthfully in `InsertOutcome`, including whether the clipboard was
   really restored.

## Frontend

The popup (React) renders the stream as it arrives, then the proof panel:
green **✓ Proven** with the evidence lines, or amber **⚠ Unverified** with the
reason. Enter accepts, Esc cancels, a copy button bypasses insertion entirely.
Settings validate the timezone and link out for API keys. `npm run lint`
(eslint) and `npm test` (vitest) cover the frontend; the Rust proof engines are
covered by `cargo test`.
