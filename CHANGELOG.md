# Changelog

All notable changes to Attest are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[SemVer](https://semver.org/).

## [Unreleased]

## [0.3.0] — 2026-07-05

Phase 3: two more proof providers, registry-driven UI metadata, and a
hardened supply chain.

### Added
- **sql provider** (prefix `sql:`): plain English (+ sample schema/rows) →
  one SQL statement, **proven** by actually executing it on an in-memory
  SQLite database (`rusqlite`, dialect: SQLite) seeded with the sample data,
  with the real result rows shown in the proof panel.
- **date-format provider** (prefix `date:`, aliases `datefmt:`/`strftime:`):
  plain English → a strftime format string, **proven** by actually rendering
  fixed reference timestamps through it with `chrono` and showing the real
  output.
- Registry-driven provider metadata: the `Provider` trait gained
  `hint()`/`example()`, and the new `providers_meta` command serves
  `{ id, aliases, hint, example }` to the popup at runtime — provider
  badges, prefix hints and example chips update themselves when a provider
  is registered, so adding a provider touches no frontend code.
- Warn-tier proof lines (`ProofLine::warn`, `level: "warn"`): honest caveats
  the user must not miss render as distinct ⚠ lines (e.g. inline regex flag
  groups being invalid in JavaScript's `RegExp`).

### Security
- Artifact-wide control-character **rejection** (never silent flattening) at
  both the generation and insertion/copy boundaries, now also covering
  Unicode bidi-override and zero-width format characters (Trojan-Source
  class smuggling). jq normalizes legitimately multi-line programs to one
  line at parse time; the proven string stays byte-identical to the
  inserted one.
- HTTP client no longer follows redirects, so the API key bearer token can
  only ever be sent to the user-configured base URL.

### CI
- Every third-party GitHub Action pinned to a full commit SHA in both
  workflows.
- New MSRV job (`cargo check` on Rust 1.88, matching `rust-version` — the
  previously advertised MSRV was wrong) and `--locked` on all cargo CI
  invocations.
- New audit job: `cargo deny` (RUSTSEC advisories, license allow-list,
  banned/duplicate crates, source checks; config in `src-tauri/deny.toml`)
  plus `npm audit` on runtime dependencies, also on a weekly schedule so new
  advisories surface without a push.

## [0.2.0] — 2026-07-04

Phase 2: two new proof providers, honesty-preserving routing, and hardening.

### Added
- **regex provider** (prefix `regex:` or `re:`): plain English → a regular
  expression, **proven** by compiling it with `fancy-regex` and actually
  running it against positive and negative test cases, with per-case ✓/✗ in
  the proof panel. Unprovable patterns are shown as **Unverified**.
- **jq provider** (prefix `jq:`): plain English + sample JSON → a jq program,
  **proven** by actually executing it against the sample with an embedded jq
  engine (`jaq`) and showing the real output. Never a shell.
- Honest ambiguity: prefix-less input below the routing confidence floor now
  returns a clear "prefix your request" error instead of guessing a provider.
- Popup: Enter-to-accept, a copy button, provider example chips, clickable
  API-key links, timezone validation in Settings, and an accessibility pass.
- Key status now distinguishes "no key configured" from "OS keychain
  unavailable".
- Self-hosted models: plain-`http` base URLs are allowed for localhost and
  Tailscale/CGNAT ranges.
- File logging via `tauri-plugin-log` (no secrets are ever logged).
- Linux bundle targets: `.deb` and `.AppImage` (X11 experimental; Wayland
  unsupported — see the README's platform table).
- Frontend test/lint tooling: vitest and eslint, wired into CI as `npm test`
  and `npm run lint`.
- Tag-triggered release workflow building Windows/macOS/Linux installers into
  a draft GitHub release.
- Docs: `docs/ARCHITECTURE.md`, `docs/adding-a-provider.md`, `docs/DEMO.md`,
  `ROADMAP.md`, `CODE_OF_CONDUCT.md`, PR/issue templates, and dependabot
  config.

### Changed
- README rewritten: provider table, honest platform-support table,
  comparison section, download instructions, and updated architecture map.

### Fixed
- Insertion now **rejects** any artifact containing control characters
  (newlines included) at the typing/pasting boundary, so a multi-line LLM
  output can't inject an Enter keypress into a terminal. (0.3.0 extended
  this rejection to the generation and copy boundaries and to Unicode
  bidi/zero-width characters.)
- Settings are written atomically; a crash mid-write can no longer corrupt
  `settings.json`.
- Invalid IANA timezones are rejected at save time instead of failing later
  during proof.
- Cancelling or superseding a generation no longer lets stale stream chunks
  render in the popup (monotonic generation ids).

## [0.1.0] — 2026-07-02

Phase 1: a genuinely usable proof-first cron generator.

### Added
- Global hotkey (default `CmdOrCtrl+Shift+A` — Ctrl on Windows/Linux, ⌘ on
  macOS) that summons a frameless, always-on-top popup at the cursor from
  anywhere.
- Streaming LLM generation over any OpenAI-compatible endpoint (Groq and Gemini
  presets), with the API key stored only in the OS keychain.
- The cron provider: plain English → 5-field cron expression, **proven** by
  computing the next 5 fire times in the user's timezone with the real `croner`
  engine. Unprovable results are shown as **Unverified**, never faked.
- Accept & insert into the originally-focused field via synthesized keystrokes,
  with a clipboard-paste fallback that saves and restores the user's clipboard.
- Settings window (provider presets, base URL, model, hotkey, timezone) and a
  system-tray home.

[Unreleased]: https://github.com/yashnautiyal/attest/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/yashnautiyal/attest/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/yashnautiyal/attest/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/yashnautiyal/attest/releases/tag/v0.1.0
