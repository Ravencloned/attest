import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  generate,
  acceptAndInsert,
  cancelPopup,
  keyStatus,
  openSettingsWindow,
  toAppError,
} from "../api";
import type { GenChunk, GenerationResult, InsertOutcome } from "../types";
import {
  EVT_GEN_CHUNK,
  EVT_POPUP_SHOWN,
  RETRIABLE_CODES,
  KEY_ERROR_CODES,
} from "../types";
import {
  FALLBACK_SURFACE,
  loadProviderSurface,
  type ProviderSurface,
} from "../prefix";
import { containsControlChars } from "../textSafety";
import ProofPanel from "./ProofPanel";
import { useAutosize } from "../useAutosize";

type Status =
  | { kind: "idle" }
  | { kind: "generating" }
  | { kind: "result"; result: GenerationResult }
  | { kind: "inserting" }
  | { kind: "inserted"; outcome: InsertOutcome }
  | { kind: "error"; code: string; message: string }
  | { kind: "needs-key"; keychainError: string | null };

export default function Popup() {
  const [input, setInput] = useState("");
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const [stream, setStream] = useState("");
  // Registry-driven hints/examples/prefix matcher. Starts on the static
  // fallback so chips render immediately; swaps to the registry truth when
  // `providers_meta` resolves (and stays on the fallback if it never does).
  const [surface, setSurface] = useState<ProviderSurface>(FALLBACK_SURFACE);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const rootRef = useAutosize();
  // Guards against a stale generation resolving after the user reset the popup.
  // Seeded from wall-clock because the Rust GenTracker is monotonic for the
  // app process's lifetime: a webview reload (crash recovery, dev) must not
  // restart the counter below ids the backend has already seen, or every
  // generate would be rejected as stale until the counter caught up. Within a
  // session ids stay strictly increasing via ++genSeq.current, and Date.now()
  // is far inside the u64/Number-safe range.
  const genSeq = useRef(Date.now());
  // Pending post-accept reset — must never fire into a fresh popup session.
  const resetTimer = useRef<number | null>(null);

  const clearResetTimer = useCallback(() => {
    if (resetTimer.current !== null) {
      window.clearTimeout(resetTimer.current);
      resetTimer.current = null;
    }
  }, []);

  const focusInput = useCallback(() => {
    // Defer so the element is mounted/visible first.
    requestAnimationFrame(() => inputRef.current?.focus());
  }, []);

  const reset = useCallback(() => {
    genSeq.current += 1;
    clearResetTimer();
    setInput("");
    setStream("");
    setStatus({ kind: "idle" });
    focusInput();
  }, [clearResetTimer, focusInput]);

  // Verify a key is configured whenever the popup is (re)shown. A slow resolve
  // must not clobber a state the user has since moved into, so only the
  // idle/needs-key states may be rewritten.
  const checkKey = useCallback(async () => {
    try {
      const ks = await keyStatus();
      setStatus((s) => {
        if (s.kind !== "idle" && s.kind !== "needs-key") return s;
        if (ks.keychainError !== null) {
          return { kind: "needs-key", keychainError: ks.keychainError };
        }
        if (!ks.present) return { kind: "needs-key", keychainError: null };
        return s.kind === "needs-key" ? { kind: "idle" } : s;
      });
    } catch {
      /* keychain unavailable — surfaced later on generate */
    }
  }, []);

  // Fetch provider metadata once on mount (loadProviderSurface caches
  // success for the webview's lifetime and never rejects).
  useEffect(() => {
    let alive = true;
    void loadProviderSurface().then((s) => {
      if (alive) setSurface(s);
    });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    focusInput();
    void checkKey();

    const unlistenChunk = listen<GenChunk>(EVT_GEN_CHUNK, (e) => {
      // Drop strays from a superseded/cancelled generation.
      if (e.payload.id !== genSeq.current) return;
      setStream((s) => s + e.payload.delta);
    });
    // Rust emits this each time it shows the popup window.
    const unlistenShown = listen(EVT_POPUP_SHOWN, () => {
      reset();
      void checkKey();
    });

    return () => {
      clearResetTimer();
      void unlistenChunk.then((f) => f());
      void unlistenShown.then((f) => f());
    };
  }, [focusInput, checkKey, reset, clearResetTimer]);

  const cancel = useCallback(async () => {
    genSeq.current += 1;
    clearResetTimer();
    setStatus({ kind: "idle" });
    setStream("");
    setInput("");
    try {
      await cancelPopup();
    } catch {
      /* window hide is best-effort */
    }
  }, [clearResetTimer]);

  const runGenerate = useCallback(async () => {
    const trimmed = input.trim();
    if (!trimmed) return;
    const seq = ++genSeq.current;
    clearResetTimer();
    setStream("");
    setStatus({ kind: "generating" });
    try {
      const result = await generate(trimmed, seq);
      if (seq !== genSeq.current) return; // superseded
      setStatus({ kind: "result", result });
    } catch (e) {
      if (seq !== genSeq.current) return;
      const err = toAppError(e);
      if (err.code === "no_api_key") {
        setStatus({ kind: "needs-key", keychainError: null });
      } else {
        setStatus({ kind: "error", code: err.code, message: err.message });
      }
    }
  }, [input, clearResetTimer]);

  const accept = useCallback(async () => {
    if (status.kind !== "result") return;
    const text = status.result.artifact.content;
    setStatus({ kind: "inserting" });
    try {
      const outcome = await acceptAndInsert(text);
      setStatus({ kind: "inserted", outcome });
      // Typed/pasted: brief confirmation then reset (window already hidden).
      // Clipboard fallback: Rust re-shows the popup with the "press Ctrl/Cmd+V"
      // notice — keep it up until the user dismisses (Esc) so they can read it.
      if (outcome.method !== "clipboard") {
        clearResetTimer();
        resetTimer.current = window.setTimeout(() => {
          resetTimer.current = null;
          reset();
        }, 1200);
      }
    } catch (e) {
      const err = toAppError(e);
      setStatus({ kind: "error", code: err.code, message: err.message });
    }
  }, [status, reset, clearResetTimer]);

  // Fill the input with an example query (idle hint chips).
  const fillExample = useCallback(
    (text: string) => {
      setInput(text);
      focusInput();
    },
    [focusInput]
  );

  // Prepend a provider prefix to disambiguate (ambiguous-error chips).
  const applyPrefix = useCallback(
    (prefix: string) => {
      setInput((v) => `${prefix} ${v.trimStart()}`);
      setStatus({ kind: "idle" });
      focusInput();
    },
    [focusInput]
  );

  // Global key handling.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        void cancel();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [cancel]);

  // Enter: generate when idle/errored, accept when a result is showing, and
  // never restart a generation that is already in flight.
  const onInputKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key !== "Enter" || e.shiftKey) return;
    e.preventDefault();
    if (status.kind === "generating" || status.kind === "inserting") return;
    if (status.kind === "result") {
      void accept();
      return;
    }
    void runGenerate();
  };

  const detectedPrefix = surface.detectPrefix(input);

  return (
    <div className="popup" data-status={status.kind} ref={rootRef}>
      <div className="popup__bar">
        <span className="brand">Attest</span>
        {detectedPrefix && (
          <span className="chip chip--provider">
            {surface.hints[detectedPrefix] ?? detectedPrefix}
          </span>
        )}
        <span className="spacer" />
        <button
          className="iconbtn"
          title="Settings"
          aria-label="Open settings"
          onClick={() => void openSettingsWindow()}
        >
          <span aria-hidden="true">⚙</span>
        </button>
      </div>

      <div className="popup__input">
        <textarea
          ref={inputRef}
          value={input}
          aria-label="Describe the artifact to generate"
          placeholder="Describe it in plain English…  e.g. every weekday at 6pm IST"
          onChange={(e) => {
            setInput(e.target.value);
            // Editing invalidates a shown result — Enter must generate from
            // the new text, never accept the now-stale artifact.
            setStatus((s) => (s.kind === "result" ? { kind: "idle" } : s));
          }}
          onKeyDown={onInputKeyDown}
          rows={1}
          spellCheck={false}
          autoFocus
        />
        <button
          className="primary"
          disabled={!input.trim() || status.kind === "generating"}
          onClick={() => void runGenerate()}
        >
          {status.kind === "generating" ? "…" : "Generate"}
        </button>
      </div>

      <div className="popup__body">
        <Body
          status={status}
          stream={stream}
          surface={surface}
          onAccept={accept}
          onRetry={runGenerate}
          onOpenSettings={() => void openSettingsWindow()}
          onDismiss={cancel}
          onFillExample={fillExample}
          onApplyPrefix={applyPrefix}
        />
      </div>

      <div className="popup__hint">
        <kbd>Enter</kbd> generate / accept · <kbd>⌘/Ctrl+Enter</kbd> accept ·{" "}
        <kbd>Esc</kbd> cancel
      </div>
    </div>
  );
}

function Body({
  status,
  stream,
  surface,
  onAccept,
  onRetry,
  onOpenSettings,
  onDismiss,
  onFillExample,
  onApplyPrefix,
}: {
  status: Status;
  stream: string;
  surface: ProviderSurface;
  onAccept: () => void;
  onRetry: () => void;
  onOpenSettings: () => void;
  onDismiss: () => void;
  onFillExample: (text: string) => void;
  onApplyPrefix: (prefix: string) => void;
}) {
  const streamRef = useRef<HTMLPreElement>(null);
  const [copyNote, setCopyNote] = useState<"copied" | "blocked" | null>(null);
  const copiedTimer = useRef<number | null>(null);

  // Accept on (Ctrl/Cmd+)Enter when a result is showing. The textarea handles
  // its own Enter (and preventDefaults), and a focused button keeps plain
  // Enter for its own activation.
  useEffect(() => {
    if (status.kind !== "result") return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Enter" || e.shiftKey || e.defaultPrevented) return;
      if (
        !(e.metaKey || e.ctrlKey) &&
        e.target instanceof Element &&
        e.target.closest("button")
      ) {
        return;
      }
      e.preventDefault();
      onAccept();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [status, onAccept]);

  // Keep the streaming preview pinned to the newest chunk.
  useEffect(() => {
    const el = streamRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [stream]);

  useEffect(() => {
    setCopyNote(null);
    return () => {
      if (copiedTimer.current !== null) {
        window.clearTimeout(copiedTimer.current);
      }
    };
  }, [status]);

  const flashCopyNote = (note: "copied" | "blocked") => {
    setCopyNote(note);
    if (copiedTimer.current !== null) {
      window.clearTimeout(copiedTimer.current);
    }
    copiedTimer.current = window.setTimeout(() => setCopyNote(null), 1500);
  };

  const copy = async (text: string) => {
    // Defense-in-depth: the Rust core already guarantees artifact content is
    // control-char-free, but never put text on the clipboard that could act
    // differently from how it renders.
    if (containsControlChars(text)) {
      flashCopyNote("blocked");
      return;
    }
    try {
      await navigator.clipboard.writeText(text);
      flashCopyNote("copied");
    } catch {
      /* clipboard denied — the Accept path still works */
    }
  };

  switch (status.kind) {
    case "idle":
      return (
        <div className="panel panel--hints">
          <div className="panel__title">Try one of these</div>
          <div className="chips">
            {surface.examples.map((ex) => (
              <button
                key={ex.id}
                className="chip chip--action"
                onClick={() => onFillExample(ex.example)}
              >
                {ex.example}
              </button>
            ))}
          </div>
        </div>
      );

    case "needs-key":
      return (
        <div className="panel panel--warn" role="status" aria-live="polite">
          <div className="panel__title">
            {status.keychainError !== null
              ? "Keychain unavailable"
              : "No API key configured"}
          </div>
          <p>
            {status.keychainError !== null
              ? `Keychain unavailable: ${status.keychainError}`
              : "Attest needs a free LLM API key (Groq or Gemini) to generate " +
                "artifacts. Your key is stored in the OS keychain — never on disk."}
          </p>
          <button className="primary" onClick={onOpenSettings}>
            Open Settings
          </button>
        </div>
      );

    case "generating":
      return (
        <div className="panel" role="status" aria-live="polite">
          <div className="panel__title">
            <span className="dot dot--pulse" aria-hidden="true" /> Generating…
          </div>
          {stream && (
            <pre className="stream" ref={streamRef}>
              {stream}
            </pre>
          )}
        </div>
      );

    case "result": {
      const { artifact, proof } = status.result;
      return (
        <div className="panel">
          <div className="artifact">
            <code className="artifact__content">{artifact.content}</code>
          </div>
          {artifact.explanation && (
            <p className="artifact__explain">{artifact.explanation}</p>
          )}
          <ProofPanel proof={proof} />
          <div className="actions">
            <button
              className="primary"
              onClick={onAccept}
              disabled={artifact.content.length === 0}
            >
              Accept &amp; insert
            </button>
            <button
              className="ghost"
              onClick={() => void copy(artifact.content)}
              disabled={artifact.content.length === 0}
              title={
                copyNote === "blocked"
                  ? "Refused: the text contains hidden control characters."
                  : undefined
              }
            >
              {copyNote === "copied"
                ? "Copied"
                : copyNote === "blocked"
                  ? "Blocked: unsafe text"
                  : "Copy"}
            </button>
            <button className="ghost" onClick={onDismiss}>
              Cancel
            </button>
          </div>
        </div>
      );
    }

    case "inserting":
      return (
        <div className="panel" role="status" aria-live="polite">
          <div className="panel__title">
            <span className="dot dot--pulse" aria-hidden="true" /> Inserting…
          </div>
        </div>
      );

    case "inserted":
      return (
        <div className="panel panel--ok" role="status" aria-live="polite">
          <div className="panel__title">
            <span aria-hidden="true">✓</span> Inserted
          </div>
          <p>{status.outcome.message}</p>
        </div>
      );

    case "error":
      return (
        <div className="panel panel--err" role="alert">
          <div className="panel__title">Something went wrong</div>
          <p>{status.message}</p>
          {status.code === "ambiguous" && (
            <div className="chips">
              {surface.examples.map((ex) => (
                <button
                  key={ex.id}
                  className="chip chip--action"
                  title={`e.g. ${ex.example}`}
                  onClick={() => onApplyPrefix(`${ex.id}:`)}
                >
                  {ex.id}:
                </button>
              ))}
            </div>
          )}
          {(RETRIABLE_CODES.has(status.code) ||
            KEY_ERROR_CODES.has(status.code)) && (
            <div className="actions">
              {RETRIABLE_CODES.has(status.code) && (
                <button className="primary" onClick={onRetry}>
                  Retry
                </button>
              )}
              {KEY_ERROR_CODES.has(status.code) && (
                <button className="primary" onClick={onOpenSettings}>
                  Open Settings
                </button>
              )}
            </div>
          )}
        </div>
      );
  }
}
