import { useEffect, useState } from "react";
import {
  getSettings,
  saveSettings,
  hasApiKey,
  saveApiKey,
  deleteApiKey,
  toAppError,
} from "../api";
import type { Settings as SettingsT } from "../types";

const PRESETS: Record<string, { baseUrl: string; model: string; label: string; keyUrl: string }> = {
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

type Toast = { kind: "ok" | "err"; msg: string } | null;

export default function Settings() {
  const [settings, setSettings] = useState<SettingsT | null>(null);
  const [keySet, setKeySet] = useState(false);
  const [keyInput, setKeyInput] = useState("");
  const [toast, setToast] = useState<Toast>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    void (async () => {
      try {
        const [s, hk] = await Promise.all([getSettings(), hasApiKey()]);
        setSettings(s);
        setKeySet(hk);
      } catch (e) {
        setToast({ kind: "err", msg: toAppError(e).message });
      }
    })();
  }, []);

  if (!settings) {
    return <div className="settings settings--loading">Loading…</div>;
  }

  const preset =
    Object.keys(PRESETS).find(
      (k) => PRESETS[k].baseUrl === settings.baseUrl && k !== "custom"
    ) ?? "custom";

  const applyPreset = (p: string) => {
    const preset = PRESETS[p];
    if (p === "custom") {
      setSettings({ ...settings, provider: "custom" });
      return;
    }
    setSettings({
      ...settings,
      provider: p,
      baseUrl: preset.baseUrl,
      model: preset.model,
    });
  };

  const onSave = async () => {
    setSaving(true);
    setToast(null);
    try {
      if (keyInput.trim()) {
        await saveApiKey(keyInput.trim());
        setKeyInput("");
        setKeySet(true);
      }
      await saveSettings(settings);
      setToast({ kind: "ok", msg: "Settings saved." });
    } catch (e) {
      setToast({ kind: "err", msg: toAppError(e).message });
    } finally {
      setSaving(false);
    }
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
            onChange={(e) =>
              setSettings({ ...settings, baseUrl: e.target.value })
            }
          />
        </label>

        <label className="field">
          <span>Model</span>
          <input
            type="text"
            value={settings.model}
            placeholder="llama-3.3-70b-versatile"
            onChange={(e) => setSettings({ ...settings, model: e.target.value })}
          />
        </label>

        <label className="field">
          <span>API key</span>
          <div className="keyrow">
            <input
              type="password"
              value={keyInput}
              placeholder={keySet ? "•••••••• (stored in keychain)" : "Paste your API key"}
              onChange={(e) => setKeyInput(e.target.value)}
              autoComplete="off"
            />
            {keySet && (
              <button className="ghost" onClick={() => void onDeleteKey()}>
                Remove
              </button>
            )}
          </div>
        </label>
        {PRESETS[preset]?.keyUrl && (
          <p className="hint">
            Get a free key at <code>{PRESETS[preset].keyUrl}</code>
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
            onChange={(e) => setSettings({ ...settings, hotkey: e.target.value })}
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
            onChange={(e) =>
              setSettings({ ...settings, timezone: e.target.value })
            }
          />
        </label>
        <p className="hint">
          IANA name (e.g. <code>Asia/Kolkata</code>) used to display cron fire
          times. Leave blank to auto-detect from your system.
        </p>
      </section>

      <div className="settings__actions">
        <button className="primary" disabled={saving} onClick={() => void onSave()}>
          {saving ? "Saving…" : "Save"}
        </button>
        {toast && (
          <span className={`toast toast--${toast.kind}`}>{toast.msg}</span>
        )}
      </div>
    </div>
  );
}
