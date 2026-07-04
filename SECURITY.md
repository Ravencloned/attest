# Security Policy

Attest synthesizes keystrokes, reads/writes the clipboard, and stores an API
key in the OS keychain — so we take reports seriously.

## Reporting a vulnerability

Please **do not open a public issue** for security problems. Instead, use
GitHub's [private vulnerability reporting](https://github.com/yashnautiyal/attest/security/advisories/new) on
this repository, or email the maintainer directly at
**yashnautiyal76@gmail.com**. You'll get an acknowledgement within a few days.

## Scope — things we consider vulnerabilities

- API key leakage: any path where the key reaches disk, logs, error messages,
  the frontend, or a third party other than the configured LLM endpoint.
- Execution of LLM output: any path where model output is executed in a shell
  or evaluated with more privilege than the in-process proof engines.
- Keystroke injection into an unintended target beyond the user's explicit
  Accept action.
- Clipboard contents exfiltration or destruction beyond the documented
  save/restore behavior.
- Webview escapes / overly-broad Tauri capabilities.

## Design guarantees (what to test against)

- The API key is stored only via the `keyring` crate (Windows Credential
  Manager / macOS Keychain / Secret Service) and sent only as a bearer token
  to the user-configured base URL.
- LLM output is parsed as JSON and evaluated only by in-process proof engines
  (the `croner` cron parser, `fancy-regex`, the `jaq` jq engine, `rusqlite`
  against an in-memory SQLite database, `chrono` date rendering). It is never
  passed to a shell.
- Artifacts are **single-line by contract, enforced by rejection**: text
  containing control characters (C0/C1 including newlines, plus the
  U+2028/U+2029 line separators) is refused outright — not silently
  flattened — at both the generation boundary and again before any synthetic
  keystrokes, paste, or copy. A multi-line artifact can never inject an Enter
  keypress into a terminal (which would execute a command). The same check
  rejects Unicode bidi-override and zero-width format characters, the
  Trojan-Source class of smuggling where text executes differently than it
  visually reads. (jq, whose model output is legitimately multi-line,
  normalizes the program to one line at parse time and rejects anything with
  non-whitespace control characters — the proven string is byte-identical to
  the inserted string.)
- The webview has a strict CSP and a minimal Tauri capability set
  (`src-tauri/capabilities/default.json`).
- Supply chain: every third-party GitHub Action in CI/release is pinned to a
  full commit SHA, and CI runs `cargo deny` (RUSTSEC advisories, license
  allow-list, source checks — config in `src-tauri/deny.toml`) plus
  `npm audit` on every push and on a weekly schedule.
