import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  generate,
  acceptAndInsert,
  cancelPopup,
  hasApiKey,
  openSettingsWindow,
  toAppError,
} from "../api";
import type { GenChunk, GenerationResult, InsertOutcome } from "../types";
import { EVT_GEN_CHUNK, EVT_POPUP_SHOWN } from "../types";
import ProofPanel from "./ProofPanel";
import { useAutosize } from "../useAutosize";

type Status =
  | { kind: "idle" }
  | { kind: "generating" }
  | { kind: "result"; result: GenerationResult }
  | { kind: "inserting" }
  | { kind: "inserted"; outcome: InsertOutcome }
  | { kind: "error"; message: string; retriable: boolean }
  | { kind: "needs-key" };

const PROVIDER_HINTS: Record<string, string> = {
  cron: "cron schedule",
  regex: "regular expression",
  jq: "jq filter",
  git: "git command",
};

export default function Popup() {
  const [input, setInput] = useState("");
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const [stream, setStream] = useState("");
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const rootRef = useAutosize();
  // Guards against a stale generation resolving after the user reset the popup.
  const genSeq = useRef(0);

  const focusInput = useCallback(() => {
    // Defer so the element is mounted/visible first.
    requestAnimationFrame(() => inputRef.current?.focus());
  }, []);

  const reset = useCallback(() => {
    genSeq.current += 1;
    setInput("");
    setStream("");
    setStatus({ kind: "idle" });
    focusInput();
  }, [focusInput]);

  // Verify a key is configured whenever the popup is (re)shown.
  const checkKey = useCallback(async () => {
    try {
      const ok = await hasApiKey();
      if (!ok) setStatus({ kind: "needs-key" });
    } catch {
      /* keychain unavailable — surfaced later on generate */
    }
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
      void unlistenChunk.then((f) => f());
      void unlistenShown.then((f) => f());
    };
  }, [focusInput, checkKey, reset]);

  const cancel = useCallback(async () => {
    genSeq.current += 1;
    setStatus({ kind: "idle" });
    setStream("");
    setInput("");
    try {
      await cancelPopup();
    } catch {
      /* window hide is best-effort */
    }
  }, []);

  const runGenerate = useCallback(async () => {
    const trimmed = input.trim();
    if (!trimmed) return;
    const seq = ++genSeq.current;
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
        setStatus({ kind: "needs-key" });
      } else {
        const retriable =
          err.code === "provider_unavailable" ||
          err.code === "malformed_output" ||
          err.code === "network";
        setStatus({ kind: "error", message: err.message, retriable });
      }
    }
  }, [input]);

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
        window.setTimeout(() => reset(), 1200);
      }
    } catch (e) {
      const err = toAppError(e);
      setStatus({ kind: "error", message: err.message, retriable: false });
    }
  }, [status, reset]);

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

  const onInputKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void runGenerate();
    }
  };

  const detectedPrefix = detectPrefix(input);

  return (
    <div className="popup" data-status={status.kind} ref={rootRef}>
      <div className="popup__bar">
        <span className="brand">Attest</span>
        {detectedPrefix && (
          <span className="chip chip--provider">
            {PROVIDER_HINTS[detectedPrefix] ?? detectedPrefix}
          </span>
        )}
        <span className="spacer" />
        <button
          className="iconbtn"
          title="Settings"
          onClick={() => void openSettingsWindow()}
        >
          ⚙
        </button>
      </div>

      <div className="popup__input">
        <textarea
          ref={inputRef}
          value={input}
          placeholder="Describe it in plain English…  e.g. every weekday at 6pm IST"
          onChange={(e) => setInput(e.target.value)}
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

      <Body
        status={status}
        stream={stream}
        onAccept={accept}
        onRetry={runGenerate}
        onOpenSettings={() => void openSettingsWindow()}
        onDismiss={cancel}
      />

      <div className="popup__hint">
        <kbd>Enter</kbd> generate · <kbd>⌘/Ctrl+Enter</kbd> accept ·{" "}
        <kbd>Esc</kbd> cancel
      </div>
    </div>
  );
}

function Body({
  status,
  stream,
  onAccept,
  onRetry,
  onOpenSettings,
  onDismiss,
}: {
  status: Status;
  stream: string;
  onAccept: () => void;
  onRetry: () => void;
  onOpenSettings: () => void;
  onDismiss: () => void;
}) {
  // Accept on Ctrl/Cmd+Enter when a result is showing.
  useEffect(() => {
    if (status.kind !== "result") return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        onAccept();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [status, onAccept]);

  switch (status.kind) {
    case "idle":
      return null;

    case "needs-key":
      return (
        <div className="panel panel--warn">
          <div className="panel__title">No API key configured</div>
          <p>
            Attest needs a free LLM API key (Groq or Gemini) to generate
            artifacts. Your key is stored in the OS keychain — never on disk.
          </p>
          <button className="primary" onClick={onOpenSettings}>
            Open Settings
          </button>
        </div>
      );

    case "generating":
      return (
        <div className="panel">
          <div className="panel__title">
            <span className="dot dot--pulse" /> Generating…
          </div>
          {stream && <pre className="stream">{stream}</pre>}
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
            <button className="ghost" onClick={onDismiss}>
              Cancel
            </button>
          </div>
        </div>
      );
    }

    case "inserting":
      return (
        <div className="panel">
          <div className="panel__title">
            <span className="dot dot--pulse" /> Inserting…
          </div>
        </div>
      );

    case "inserted":
      return (
        <div className="panel panel--ok">
          <div className="panel__title">✓ Inserted</div>
          <p>{status.outcome.message}</p>
        </div>
      );

    case "error":
      return (
        <div className="panel panel--err">
          <div className="panel__title">Something went wrong</div>
          <p>{status.message}</p>
          {status.retriable && (
            <button className="primary" onClick={onRetry}>
              Retry
            </button>
          )}
        </div>
      );
  }
}

/** Mirror of the Rust prefix router, for the live badge only. */
function detectPrefix(input: string): string | null {
  const m = input.match(/^\s*(cron|re|regex|jq|git)\s*:/i);
  if (!m) return null;
  const p = m[1].toLowerCase();
  if (p === "re" || p === "regex") return "regex";
  return p;
}
