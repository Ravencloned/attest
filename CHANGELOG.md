# Changelog

All notable changes to Attest are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[SemVer](https://semver.org/).

## [Unreleased]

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
