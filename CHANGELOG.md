# Changelog

All notable changes to Attest are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[SemVer](https://semver.org/).

## [Unreleased]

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
- Insertion now sanitizes the artifact to a single line before typing or
  pasting, so a multi-line LLM output can't inject an Enter keypress into a
  terminal.
- Settings are written atomically; a crash mid-write can no longer corrupt
  `settings.json`.
- Invalid IANA timezones are rejected at save time instead of failing later
  during proof.
- Cancelling or superseding a generation no longer lets stale stream chunks
  render in the popup (monotonic generation ids).

## [0.1.0] — 2026-07-02

Phase 1: a genuinely usable proof-first cron generator.

### Added
- Global hotkey (default `Ctrl+Shift+A`) that summons a frameless, always-on-top
  popup at the cursor from anywhere.
- Streaming LLM generation over any OpenAI-compatible endpoint (Groq and Gemini
  presets), with the API key stored only in the OS keychain.
- The cron provider: plain English → 5-field cron expression, **proven** by
  computing the next 5 fire times in the user's timezone with the real `croner`
  engine. Unprovable results are shown as **Unverified**, never faked.
- Accept & insert into the originally-focused field via synthesized keystrokes,
  with a clipboard-paste fallback that saves and restores the user's clipboard.
- Settings window (provider presets, base URL, model, hotkey, timezone) and a
  system-tray home.

[Unreleased]: https://github.com/yashnautiyal/attest/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/yashnautiyal/attest/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/yashnautiyal/attest/releases/tag/v0.1.0
