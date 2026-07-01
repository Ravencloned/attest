# Attest

> Turn plain English into the exact dev artifact you need — and **prove it's correct in
> front of you** before it lands at your cursor, in any app.

Every other AI tool hands you an answer and shrugs. Attest never hands you an *unverified*
answer. Each output is **run and proven** — cron fire-times are actually computed, regex is
actually run against your examples, jq is actually executed on your sample — before you
trust it. If it can't prove an answer, it says **"unverified."** It never dresses up an
unproven answer as proven.

**Phase 1 (this build): a genuinely usable cron generator with live proof.** Press a global
hotkey anywhere, describe a schedule in plain English, watch Attest generate a cron
expression and *compute the next 5 fire times in your timezone*, then insert it at your
cursor in whatever app you were in.

---

## How it works (one interaction)

1. You're anywhere — VS Code, a terminal, Slack. Press **Ctrl+Shift+A**.
2. A small popup appears at your cursor.
3. Type plain English, e.g. `every weekday at 6pm IST`.
4. A free LLM generates `0 18 * * 1-5`.
5. **Proof runs immediately:** Attest computes and shows the next 5 fire times in your
   timezone. You *see* it's right.
6. Hit **Accept** → the expression is typed into the field you were originally in
   (clipboard-paste fallback if direct typing is blocked, and your existing clipboard is
   always saved and restored).

---

## Requirements

- **Windows 10/11** (primary target for Phase 1) or macOS. Linux may work but is untested.
- [Node.js](https://nodejs.org/) 18+ and npm.
- [Rust](https://rustup.rs/) (stable) with the MSVC toolchain on Windows.
- On Windows: **WebView2** runtime (preinstalled on Windows 11).
- On Windows: **Visual Studio Build Tools** with the "Desktop development with C++" workload.
- A **free** LLM API key (Groq or Google Gemini — see below).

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
npm run tauri build      # outputs .msi/.exe (Windows) or .dmg (macOS)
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

Your key is stored **only in the OS keychain** (Windows Credential Manager / macOS Keychain).
It is never written to disk in plaintext and never logged.

---

## Permissions

### Windows
No special permissions are required. Attest uses standard `SendInput` to type into the
focused app and reads the foreground window to know where to insert. Windows SmartScreen may
warn on first launch of an unsigned dev build — choose *More info → Run anyway*.

### macOS
macOS gates synthetic keystrokes and foreground control. On first use you'll need to grant:

- **System Settings → Privacy & Security → Accessibility** → enable **Attest**
  (required to type into other apps).

If insertion is ever blocked, Attest automatically falls back to copying the result to your
clipboard (and tells you), so you can paste it yourself with ⌘V — and your previous clipboard
contents are restored.

---

## Test the cron flow end-to-end

1. Start the app (`npm start`) and set your API key in Settings.
2. Open any text field (a code editor, a notepad, a chat box) and click into it.
3. Press **Ctrl+Shift+A**. The popup appears at your cursor.
4. Type: `every weekday at 6pm` and press **Enter**.
5. You should see:
   - the generated expression, e.g. `0 18 * * 1-5`
   - a green **✓ Proven** panel listing the **next 5 fire times** in your timezone, each with
     a human "in 2d 3h" style hint.
6. Press **Ctrl/Cmd+Enter** (or click **Accept & insert**). The expression is typed into the
   field you were in at step 2.
7. Press **Esc** anytime to cancel.

**Try the honesty of the proof:** ask for something impossible or contradictory, or force a
bogus expression — if the expression can't be evaluated, the panel turns amber and says
**⚠ Unverified** with the reason, instead of pretending it's correct.

Other things to try:
- Prefix routing: start your query with `cron:` to force the cron provider.
- No key set: the popup tells you and links to Settings.
- Provider down / bad key: you get a clear error with a Retry button — nothing fails silently.

---

## Architecture (and why it's ready for Phase 2)

```
src-tauri/src/
  lib.rs            app wiring: plugins, global hotkey, tray, command registry
  commands.rs       IPC surface (generate / accept_and_insert / settings / keychain)
  llm.rs            OpenAI-compatible streaming client + JSON extraction
  providers/
    mod.rs          Provider trait + routing (prefix + confidence) + registry
    cron.rs         cron provider: generate + REAL next-5-runs proof (croner)
  platform/
    mod.rs          insert-at-cursor + clipboard save/restore (shared)
    windows.rs      focus capture / restore via Win32
    unix.rs         macOS/Linux seam
  secrets.rs        API key in the OS keychain (keyring)
  settings.rs       non-secret settings as JSON in the app config dir
  popup.rs          cursor-positioned, clamped popup show/hide
  model.rs          serde types — the IPC contract (mirrors src/types.ts)
  error.rs          typed errors -> { code, message } for the UI
src/                React popup + settings UI, proof panel, streaming
```

Every artifact type is a **`Provider`** — it declares how to prompt, how to parse the model's
JSON, and **how to prove** the result (which must actually run — never faked). Adding regex,
jq, or git in Phase 2/3 is a new file in `providers/` plus one line in `registry()`; the core
does not change.

---

## Non-negotiables this build honors

- **Proof is never faked.** cron fire times are computed by the real `croner` engine;
  anything unprovable is shown as *unverified*.
- **No LLM output is ever run in a shell.**
- **Insertion lands in the originally-focused field** (captured before the popup opens).
- **The clipboard is saved and restored** on every clipboard use.
- **Keys live only in the OS keychain** — never hardcoded, on disk, or logged.
- **Real error handling** for LLM-down, bad/missing key, malformed output, blocked insertion,
  and proof failure. Nothing fails silently.

---

## License

MIT.
