Read ATTEST_BUILD.md in full — it's the source of truth for what we're building and the
non-negotiable quality bars. This is a real product, not a demo or a proof-of-concept.
Do not build anything surface-level, do not fake or stub the proof step, and do not stub
the LLM call — Phase 1 must be a genuinely working, usable tool.

Build ONLY Phase 1 this session, but build it completely and properly:

- Tauri 2 project (Rust core + React/TypeScript frontend), clean modular structure,
  Windows-first but cross-platform, with a README (setup, run, permissions).
- Global hotkey (default Ctrl+Shift+A) that fires even when the app is NOT focused, and
  pops a small, frameless, always-on-top popup positioned at the cursor.
- Capture which app/text field was focused BEFORE the popup opened.
- Real LLM integration: OpenAI-compatible client defaulting to a free tier (Groq or
  Gemini), API key read from the OS keychain (keyring crate) — never hardcoded, never
  logged. Request structured JSON output. Handle missing key, bad key, provider down,
  and malformed output gracefully with clear UI feedback.
- The cron provider, fully real: plain English -> cron expression -> PROOF that actually
  computes and displays the next 5 fire times in human-readable form in the user's
  timezone. If proof can't be computed, say "unverified" — never fake it.
- Accept -> insert the artifact into the ORIGINALLY focused field (SendInput on Windows),
  with clipboard fallback that SAVES and RESTORES my existing clipboard. Esc cancels.
- Real error handling throughout. Popup must feel instant; generation streams; proof runs
  immediately after generation.

Enforce every "Hard quality bar" in ATTEST_BUILD.md. Architect cron so Phase 2's provider
interface (regex, jq, git) drops in without rewriting the core — but only implement cron now.

Then STOP. Tell me exactly how to run it, how to set my free API key, what permissions to
grant (and how), and how to test the cron flow end-to-end. I'll confirm Phase 1 works
before we move to Phase 2.