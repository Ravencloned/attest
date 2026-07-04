# Attest

[![CI](https://github.com/yashnautiyal/attest/actions/workflows/ci.yml/badge.svg)](https://github.com/yashnautiyal/attest/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/yashnautiyal/attest?include_prereleases)](https://github.com/yashnautiyal/attest/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Windows](https://img.shields.io/badge/Windows-tier%201-brightgreen)
![macOS](https://img.shields.io/badge/macOS-experimental-orange)
![Linux (X11)](https://img.shields.io/badge/Linux%20X11-experimental-orange)

> Turn plain English into the exact dev artifact you need — and **prove it's correct in
> front of you** before it lands at your cursor, in any app.

Every other AI tool hands you an answer and shrugs. Attest never hands you an *unverified*
answer. Each output is **run and proven** — cron fire-times are actually computed, regex is
actually run against your examples, jq is actually executed on your sample, SQL is actually
run on an in-memory database, date formats are actually rendered — before you trust it. If it can't prove an answer, it says **"unverified."** It never dresses up an
unproven answer as proven.

## Demo

<!-- TODO: record docs/assets/demo.gif following the script in docs/DEMO.md
     (three scenes: proven cron in VS Code, an honest Unverified moment, an
     executed jq program). Keep it under 5 MB. Once recorded, replace the
     placeholder line below with:
<p align="center">
  <img src="docs/assets/demo.gif" alt="Attest demo: hotkey, plain English, live proof, insert at cursor" width="700">
</p>
-->

*Demo GIF coming soon — see the recording script in [docs/DEMO.md](docs/DEMO.md).*

---

## How it works (one interaction)

1. You're anywhere — VS Code, a terminal, Slack. Press **Ctrl+Shift+A**
   (**⌘+Shift+A** on macOS).
2. A small popup appears at your cursor.
3. Type plain English, e.g. `every weekday at 6pm IST`.
4. A free LLM generates `0 18 * * 1-5`.
5. **Proof runs immediately:** Attest computes and shows the next 5 fire times in your
   timezone. You *see* it's right.
6. Hit **Accept** → the expression is typed into the field you were originally in. If
   direct typing is blocked, Attest pastes for you instead — saving your existing clipboard
   and restoring it right after. If even the paste fails, the result is left on your
   clipboard for a manual paste (replacing its previous contents) and Attest tells you so.

---

## Providers

Each artifact type is a *provider* with its own proof. A proof is never a claim — it is
the artifact actually being run:

| Provider | Prefix | Proof | Status |
|---|---|---|---|
| **cron** | `cron:` | ✓ Next 5 fire times computed in your timezone by the real `croner` engine | Shipped |
| **regex** | `regex:` / `re:` | ✓ Pattern compiled (`fancy-regex`) and actually run against positive *and* negative test cases | Shipped |
| **jq** | `jq:` | ✓ Program actually executed against your sample JSON by an embedded jq engine (`jaq`) | Shipped |
| **sql** | `sql:` | ✓ Statement executed for real on an in-memory SQLite database seeded with your sample schema/rows (dialect: SQLite) | Shipped |
| **date-format** | `date:` (`datefmt:`, `strftime:`) | ✓ strftime format rendered against fixed reference timestamps with `chrono`, output shown | Shipped |
| **git** | — | No honest proof yet — see [ROADMAP](ROADMAP.md) for why it stays queued | Planned |

Prefixes are optional for unambiguous requests. When Attest genuinely can't tell what you
want, it doesn't guess — it asks you to prefix. Misrouting an ambiguous request would waste
a round-trip and erode trust in the proof.

One honesty detail worth knowing: when a regex needs flags (say, case-insensitivity), they
are delivered *inside* the pattern as an inline `(?i)` group — so the proven string is
byte-for-byte the inserted string — and the proof panel carries a portability warning,
because JavaScript's `RegExp` rejects inline flag groups (use `/pattern/i` there instead).

---

## Why not just ask ChatGPT?

| | crontab.guru | A chatbot (ChatGPT etc.) | Raycast AI | **Attest** |
|---|---|---|---|---|
| Plain English in | — (you write the cron) | ✓ | ✓ | ✓ |
| Answer **executed and verified** in front of you | Explains, doesn't schedule-test your intent | ✗ — you get text and a promise | ✗ | ✓ — fire times computed, regex run on cases, jq executed |
| Admits when it can't verify | n/a | ✗ | ✗ | ✓ — amber **Unverified** with the reason |
| Lands at your original cursor, in any app | ✗ copy/paste | ✗ copy/paste | Partially (its own UI) | ✓ — typed into the field you came from |
| Works with free/self-hosted models | n/a | Depends | ✗ | ✓ — any OpenAI-compatible endpoint |

The pitch is not "smarter answers". It's that you never have to *take Attest's word for it* —
and you never leave the app you were working in.

---

## Download

Installers for each release are on the
[GitHub Releases page](https://github.com/yashnautiyal/attest/releases):

- **Windows:** `.msi` or `.exe` (NSIS)
- **macOS:** `.dmg` (universal — one binary for Apple Silicon and Intel)
- **Linux:** `.deb` or `.AppImage` (experimental — see platform support below)

Binaries are currently **unsigned**, so Windows SmartScreen and macOS Gatekeeper will warn
on first launch:

- Windows: *More info → Run anyway*.
- macOS: right-click the app → *Open* (or allow it under *Privacy & Security*).

Prefer building from source? See [Setup](#setup) below — it's two commands.

---

## Platform support (honest)

| Platform | Status | Notes |
|---|---|---|
| **Windows 10/11** | **Tier 1 — fully supported** | Focus capture/restore, direct typing via `SendInput`, admin-window detection, clipboard fallback. |
| **macOS** | **Experimental** | Insertion requires the Accessibility permission. Focus-restore is incomplete (no AX-based focus capture yet), so insertion can miss the original field — the clipboard fallback always works and tells you. |
| **Linux (X11)** | **Experimental** | Global shortcut and synthetic input generally work under X11 (`libxdo`). Untested across desktop environments. |
| **Linux (Wayland)** | **Unsupported** | Wayland restricts both global shortcuts and synthetic input by design. See [ROADMAP](ROADMAP.md) for the plan. |

---

## Requirements (building from source)

- [Node.js](https://nodejs.org/) 18+ and npm.
- [Rust](https://rustup.rs/) (stable) with the MSVC toolchain on Windows.
- On Windows: **WebView2** runtime (preinstalled on Windows 11).
- On Windows: **Visual Studio Build Tools** with the "Desktop development with C++" workload.
- On Linux: the Tauri system packages plus `libxdo-dev` (see `.github/workflows/ci.yml`
  for the exact `apt` list).
- A **free** LLM API key (Groq or Google Gemini — see below), or a self-hosted
  OpenAI-compatible endpoint.

---

## Setup

```bash
# 1. Install frontend dependencies
npm install

# 2. Run the app in dev mode (compiles the Rust core + starts the UI)
npm start          # alias for `tauri dev`
```

The first Rust build downloads and compiles dependencies and can take a few minutes. After
that, launches are fast. Once running, Attest lives in your **system tray** (there's no main
window — it's summoned by the hotkey). Right-click the tray icon for Settings / Quit.

To produce installers instead:

```bash
npm run tauri build      # .msi/.exe (Windows), .dmg (macOS), .deb/.AppImage (Linux)
```

---

## Set your free API key

Attest talks to any OpenAI-compatible endpoint. Two free options:

| Provider | Get a key | Default model |
|---|---|---|
| **Groq** (fast, recommended) | https://console.groq.com/keys | `llama-3.3-70b-versatile` |
| **Google Gemini** | https://aistudio.google.com/apikey | `gemini-2.0-flash` |

Then, in Attest:

1. Open **Settings** (tray icon → *Settings…*, or the ⚙ button in the popup).
2. Pick your **Provider** (Groq or Gemini). Base URL and model auto-fill.
3. Paste your **API key** and click **Save**.

Your key is stored **only in the OS keychain** (Windows Credential Manager / macOS
Keychain / Secret Service on Linux). It is never written to disk in plaintext and never
logged.

Self-hosting a model? Plain-`http` base URLs are allowed for localhost and
Tailscale/CGNAT ranges, so a box running llama.cpp or Ollama on your tailnet works.

---

## Permissions

### Windows
No special permissions are required. Attest uses standard `SendInput` to type into the
focused app and reads the foreground window to know where to insert.

### macOS
macOS gates synthetic keystrokes and foreground control. On first use you'll need to grant:

- **System Settings → Privacy & Security → Accessibility** → enable **Attest**
  (required to type into other apps).

If insertion is ever blocked, Attest automatically falls back to copying the result to your
clipboard so you can paste it yourself with ⌘V. In that fallback your previous clipboard
contents are **replaced** — the result has to live somewhere you can reach — and the notice
says exactly that. (Only when Attest pastes *for* you is your previous clipboard saved and
restored.)

---

## Try it end-to-end

1. Start the app and set your API key in Settings.
2. Open any text field (a code editor, a notepad, a chat box) and click into it.
3. Press **Ctrl+Shift+A** (**⌘+Shift+A** on macOS). The popup appears at your cursor.
4. Type: `every weekday at 6pm` and press **Enter**.
5. You should see:
   - the generated expression, e.g. `0 18 * * 1-5`
   - a green **✓ Proven** panel listing the **next 5 fire times** in your timezone, each with
     a human "in 2d 3h" style hint.
6. Press **Enter** again (or **Ctrl/Cmd+Enter**, or click **Accept & insert**). The
   expression is typed into the field you were in at step 2.
7. Press **Esc** anytime to cancel.

**Try the honesty of the proof:** ask for something impossible or contradictory, or force a
bogus expression — if the expression can't be evaluated, the panel turns amber and says
**⚠ Unverified** with the reason, instead of pretending it's correct.

Other things to try:
- `regex: match ISO 8601 dates like 2026-07-04 but not 2026-13-40` — watch the pattern get
  run against the test cases, pass and fail markers included.
- `jq: get the names from {"users":[{"name":"ada"},{"name":"lin"}]}` — the program is
  executed and the real output shown.
- `sql: top 3 customers by total order value` — the statement is run for real on an
  in-memory SQLite database built from the sample schema, and the actual rows are shown.
- `date: 2026-07-04 18:30 as a strftime format` — the format string is rendered against
  fixed reference timestamps with `chrono`, so you see real output, not a promise.
- Prefix routing: `cron:`, `regex:` (or `re:`), `jq:`, `sql:`, `date:` (or `datefmt:`,
  `strftime:`) force a provider; a genuinely ambiguous request gets an honest
  "please prefix" instead of a guess.
- No key set: the popup tells you and links to Settings.
- Provider down / network trouble: a clear error with a **Retry** button. Bad or missing
  key: a clear error with an **Open Settings** button — nothing fails silently.

---

## Architecture

```
src-tauri/src/
  lib.rs            app wiring: plugins, global hotkey, tray, command registry
  commands.rs       IPC surface (generate / accept_and_insert / settings / keychain)
  llm.rs            OpenAI-compatible streaming client + JSON extraction
  providers/
    mod.rs          Provider trait + routing (prefix + confidence) + registry
    cron.rs         cron provider: generate + REAL next-5-runs proof (croner)
    regex.rs        regex provider: proof = compile + run against test cases (fancy-regex)
    jq.rs           jq provider: proof = execute against the sample JSON (jaq)
    sql.rs          sql provider: proof = execute on in-memory SQLite (rusqlite)
    datefmt.rs      date-format provider: proof = render reference timestamps (chrono)
  platform/
    mod.rs          insert-at-cursor + clipboard save/restore (shared)
    windows.rs      focus capture / restore via Win32
    unix.rs         macOS/Linux seam
  secrets.rs        API key in the OS keychain (keyring)
  settings.rs       non-secret settings as JSON in the app config dir (atomic writes)
  popup.rs          cursor-positioned, clamped popup show/hide
  hotkey.rs         global-shortcut registration
  state.rs          shared app state (generation ids, focus handle)
  model.rs          serde types — the IPC contract (mirrors src/types.ts)
  error.rs          typed errors -> { code, message } for the UI
src/                React popup + settings UI, proof panel, streaming
```

Every artifact type is a **`Provider`** — it declares how to prompt, how to parse the model's
JSON, **how to prove** the result (which must actually run — never faked), and its own UI
metadata (`hint()`/`example()`, served to the popup at runtime via `providers_meta`). Adding
a provider is a new file in `providers/` plus one line in `registry()`; neither the core nor
the frontend changes. The full picture — trait contract, routing rules, proof invariants, wire contract,
insertion pipeline — is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), and there's a
step-by-step provider walkthrough in [docs/adding-a-provider.md](docs/adding-a-provider.md).

What's next (regex find-and-replace, macOS focus capture, Wayland, auto-updates) lives in
[ROADMAP.md](ROADMAP.md).

---

## Non-negotiables this build honors

- **Proof is never faked.** Fire times come from the real `croner` engine, regexes are run
  by `fancy-regex`, jq programs are executed by `jaq`, SQL runs on real in-memory SQLite
  (`rusqlite`), date formats are rendered by `chrono`; anything unprovable is shown as
  *unverified* with the reason.
- **No LLM output is ever run in a shell.** Proof engines are in-process evaluators.
- **Insertion lands in the originally-focused field** (captured before the popup opens),
  and any artifact containing control characters — newlines included — is **rejected
  outright** at both the generation and insertion boundaries rather than silently
  flattened, so a multi-line artifact can never inject an Enter keypress into your
  terminal.
- **Honest clipboard handling.** When Attest pastes *for* you, your previous clipboard is
  saved and restored afterwards (content it can't faithfully re-create is never destroyed,
  and it tells you if it couldn't restore). When it must fall back to leaving the result on
  the clipboard for a manual paste, the previous contents are replaced — and the notice
  says so.
- **Keys live only in the OS keychain** — never hardcoded, on disk, or logged.
- **Real error handling** for LLM-down, bad/missing key, malformed output, blocked insertion,
  and proof failure. Nothing fails silently.

---

## License

MIT — see [LICENSE](LICENSE).

*Note:* the app config enables Tauri's `macOSPrivateApi` (needed for the transparent,
always-on-top popup). Private API use bars Mac App Store distribution; macOS builds are
direct-download only.
