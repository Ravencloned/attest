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
  (the `croner` cron parser, `fancy-regex`, the `jaq` jq engine). It is never
  passed to a shell.
- Inserted text is sanitized to a **single line** before any synthetic
  keystrokes or paste — a multi-line artifact can never inject an Enter
  keypress into a terminal (which would execute a command).
- The webview has a strict CSP and a minimal Tauri capability set
  (`src-tauri/capabilities/default.json`).
