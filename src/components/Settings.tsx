import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  getSettings,
  saveSettings,
  keyStatus,
  saveApiKey,
  deleteApiKey,
  toAppError,
} from "../api";
import type { Settings as SettingsT } from "../types";

const PRESETS: Record<
  string,
  { baseUrl: string; model: string; label: string; keyUrl: string }
> = {
  groq: {
    label: "Groq (free, fast)",
    baseUrl: "https://api.groq.com/openai/v1",
    model: "llama-3.3-70b-versatile",
    keyUrl: "https://console.groq.com/keys",
  },
  gemini: {
    label: "Google Gemini (free tier)",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    model: "gemini-2.0-flash",
    keyUrl: "https://aistudio.google.com/apikey",
  },
  custom: {
    label: "Custom (OpenAI-compatible)",
    baseUrl: "",
    model: "",
    keyUrl: "",
  },
};

// Offered in the timezone <datalist>; any valid IANA name is accepted.
const COMMON_TIMEZONES = [
  "UTC",
  "America/New_York",
  "America/Chicago",
  "America/Denver",
  "America/Los_Angeles",
  "America/Sao_Paulo",
  "Europe/London",
  "Europe/Paris",
  "Europe/Berlin",
  "Africa/Cairo",
  "Asia/Dubai",
  "Asia/Kolkata",
  "Asia/Shanghai",
  "Asia/Tokyo",
  "Asia/Singapore",
  "Australia/Sydney",
  "Pacific/Auckland",
];

/** Empty = auto-detect. Probes the Intl constructor rather than
 * `Intl.supportedValuesOf`, which omits IANA links/aliases (UTC, US/Eastern,
 * sometimes Asia/Kolkata on Chromium/WebView2) that the Rust side accepts.
 * Rust remains the final authority on save. */
function validateTimezone(tz: string): string | null {
  if (!tz) return null;
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: tz });
    return null;
  } catch {
    return `"${tz}" is not a known IANA timezone (e.g. Asia/Kolkata).`;
  }
}

type Toast = { kind: "ok" | "err"; msg: string } | null;

export default function Settings() {
  const [settings, setSettings] = useState<SettingsT | null>(null);
  const [keySet, setKeySet] = useState(false);
  const [keyInput, setKeyInput] = useState("");
  const [toast, setToast] = useState<Toast>(null);
  const [saving, setSaving] = useState(false);
  const [tzError, setTzError] = useState<string | null>(null);

  useEffect(() => {
    void (async () => {
      try {
        const [s, ks] = await Promise.all([getSettings(), keyStatus()]);
        setSettings(s);
        setKeySet(ks.present);
        if (ks.keychainError !== null) {
          setToast({
            kind: "err",
            msg: `Keychain unavailable: ${ks.keychainError}`,
          });
        }
      } catch (e) {
        setToast({ kind: "err", msg: toAppError(e).message });
      }
    })();
  }, []);

  // Success toasts fade out on their own; errors stay until the next edit.
  useEffect(() => {
    if (!toast || toast.kind !== "ok") return;
    const t = window.setTimeout(() => setToast(null), 4000);
    return () => window.clearTimeout(t);
  }, [toast]);

  if (!settings) {
    return <div className="settings settings--loading">Loading…</div>;
  }

  // The persisted provider is the source of truth; baseUrl only breaks ties
  // for settings saved before `provider` existed. "Custom" therefore sticks.
  const preset =
    settings.provider in PRESETS
      ? settings.provider
      : (Object.keys(PRESETS).find(
          (k) => k !== "custom" && PRESETS[k].baseUrl === settings.baseUrl
        ) ?? "custom");

  /** All field edits funnel through here so any edit clears the toast. */
  const edit = (patch: Partial<SettingsT>) => {
    setToast(null);
    setSettings({ ...settings, ...patch });
  };

  const applyPreset = (p: string) => {
    const target = PRESETS[p];
    if (p === "custom") {
      // Keep the current baseUrl/model editable rather than blanking them.
      edit({ provider: "custom" });
      return;
    }
    edit({ provider: p, baseUrl: target.baseUrl, model: target.model });
  };

  const onBaseUrlChange = (baseUrl: string) => {
    // Hand-editing the URL away from the preset means "custom" now.
    const stillPreset =
      preset !== "custom" && PRESETS[preset].baseUrl === baseUrl;
    edit({ baseUrl, provider: stillPreset ? preset : "custom" });
  };

  const onSave = async () => {
    const tzErr = validateTimezone(settings.timezone.trim());
    setTzError(tzErr);
    if (tzErr) {
      setToast({ kind: "err", msg: "Fix the timezone field, then save." });
      return;
    }
    setSaving(true);
    setToast(null);

    // Settings first, then the key — and report exactly what happened when
    // one half fails.
    let settingsErr: string | null = null;
    try {
      await saveSettings({
        ...settings,
        provider: preset,
        timezone: settings.timezone.trim(),
      });
    } catch (e) {
      settingsErr = toAppError(e).message;
    }

    const trimmedKey = keyInput.trim();
    let keyErr: string | null = null;
    if (trimmedKey) {
      try {
        await saveApiKey(trimmedKey);
        setKeyInput("");
        setKeySet(true);
      } catch (e) {
        keyErr = toAppError(e).message;
      }
    }

    if (!settingsErr && !keyErr) {
      setToast({
        kind: "ok",
        msg: trimmedKey ? "Settings and API key saved." : "Settings saved.",
      });
    } else if (settingsErr && keyErr) {
      setToast({
        kind: "err",
        msg: `Nothing was saved — settings: ${settingsErr} API key: ${keyErr}`,
      });
    } else if (settingsErr) {
      setToast({
        kind: "err",
        msg: trimmedKey
          ? `API key saved, but settings were not: ${settingsErr}`
          : `Settings were not saved: ${settingsErr}`,
      });
    } else {
      setToast({
        kind: "err",
        msg: `Settings saved, but the API key was not: ${keyErr}`,
      });
    }
    setSaving(false);
  };

  const onDeleteKey = async () => {
    try {
      await deleteApiKey();
      setKeySet(false);
      setToast({ kind: "ok", msg: "API key removed from keychain." });
    } catch (e) {
      setToast({ kind: "err", msg: toAppError(e).message });
    }
  };

  return (
    <div className="settings">
      <h1>Attest Settings</h1>

      <section>
        <h2>LLM provider</h2>
        <label className="field">
          <span>Provider</span>
          <select value={preset} onChange={(e) => applyPreset(e.target.value)}>
            {Object.entries(PRESETS).map(([k, v]) => (
              <option key={k} value={k}>
                {v.label}
              </option>
            ))}
          </select>
        </label>

        <label className="field">
          <span>Base URL</span>
          <input
            type="text"
            value={settings.baseUrl}
            placeholder="https://api.groq.com/openai/v1"
            onChange={(e) => onBaseUrlChange(e.target.value)}
          />
        </label>

        <label className="field">
          <span>Model</span>
          <input
            type="text"
            value={settings.model}
            placeholder="llama-3.3-70b-versatile"
            onChange={(e) => edit({ model: e.target.value })}
          />
        </label>

        <label className="field">
          <span>API key</span>
          <div className="keyrow">
            <input
              type="password"
              value={keyInput}
              placeholder={
                keySet ? "•••••••• (stored in keychain)" : "Paste your API key"
              }
              onChange={(e) => {
                setToast(null);
                setKeyInput(e.target.value);
              }}
              autoComplete="off"
            />
            {keySet && (
              <button className="ghost" onClick={() => void onDeleteKey()}>
                Remove
              </button>
            )}
          </div>
        </label>
        {PRESETS[preset].keyUrl && (
          <p className="hint">
            Get a free key at{" "}
            <button
              className="linkbtn"
              onClick={() => void openUrl(PRESETS[preset].keyUrl)}
            >
              {PRESETS[preset].keyUrl.replace(/^https?:\/\//, "")}
            </button>
          </p>
        )}
        <p className="hint">
          Your key is stored only in the OS keychain (Windows Credential Manager
          / macOS Keychain). It is never written to disk or logged.
        </p>
      </section>

      <section>
        <h2>Behavior</h2>
        <label className="field">
          <span>Global hotkey</span>
          <input
            type="text"
            value={settings.hotkey}
            placeholder="CmdOrCtrl+Shift+A"
            onChange={(e) => edit({ hotkey: e.target.value })}
          />
        </label>
        <p className="hint">
          Tauri accelerator format, e.g. <code>CmdOrCtrl+Shift+A</code>. Takes
          effect after saving.
        </p>

        <label className="field">
          <span>Timezone</span>
          <input
            type="text"
            value={settings.timezone}
            placeholder="(auto-detect)"
            list="attest-timezones"
            aria-invalid={tzError !== null}
            onChange={(e) => {
              setTzError(null);
              edit({ timezone: e.target.value });
            }}
            onBlur={(e) => setTzError(validateTimezone(e.target.value.trim()))}
          />
          <datalist id="attest-timezones">
            {COMMON_TIMEZONES.map((tz) => (
              <option key={tz} value={tz} />
            ))}
          </datalist>
        </label>
        {tzError && (
          <p className="field__error" role="alert">
            {tzError}
          </p>
        )}
        <p className="hint">
          IANA name (e.g. <code>Asia/Kolkata</code>) used to display cron fire
          times. Leave blank to auto-detect from your system.
        </p>
      </section>

      <div className="settings__actions">
        <button
          className="primary"
          disabled={saving}
          onClick={() => void onSave()}
        >
          {saving ? "Saving…" : "Save"}
        </button>
        {toast && (
          <span
            className={`toast toast--${toast.kind}`}
            role={toast.kind === "err" ? "alert" : "status"}
          >
            {toast.msg}
          </span>
        )}
      </div>
    </div>
  );
}
