// Shared IPC contract between the React frontend and the Rust core.
// These shapes MUST stay in sync with the serde structs in src-tauri/src/model.rs.

export type ProviderId = "cron" | "regex" | "jq" | "git";

/** A generated artifact — the thing we may insert at the cursor. */
export interface Artifact {
  providerId: ProviderId;
  /** The exact text to insert (e.g. "0 18 * * 1-5"). */
  content: string;
  /** Human-readable explanation of what was generated. */
  explanation: string;
  /** Provider-specific structured data (e.g. { timezone: "Asia/Kolkata" }). */
  extra: Record<string, unknown>;
}

/** One line in the proof panel. `ok` drives the ✅ / ❌ / • marker. */
export interface ProofLine {
  ok: boolean | null;
  label: string;
  detail?: string | null;
}

/**
 * The result of ACTUALLY running/validating an artifact.
 * `verified: false` means we could not prove it — shown as "unverified", never faked.
 */
export interface Proof {
  verified: boolean;
  kind: string;
  summary: string;
  lines: ProofLine[];
  error?: string | null;
}

export interface GenerationResult {
  providerId: ProviderId;
  artifact: Artifact;
  proof: Proof;
  /** Raw model output, for debugging only. */
  raw?: string | null;
}

/** Structured error returned by Rust commands. */
export interface AppError {
  code: string;
  message: string;
}

export interface Settings {
  hotkey: string;
  baseUrl: string;
  model: string;
  provider: string; // "groq" | "gemini" | "custom" — informational label
  timezone: string; // IANA name; "" = auto-detect
}

export interface InsertOutcome {
  method: "typed" | "pasted" | "clipboard";
  restoredClipboard: boolean;
  message: string;
}

/** Payload of a streamed generation token. `id` is the genId passed to
 * `generate`, so the popup can drop chunks from a superseded generation. */
export interface GenChunk {
  id: number;
  delta: string;
}

// Event names emitted by the Rust core.
export const EVT_GEN_CHUNK = "attest://gen-chunk";
export const EVT_POPUP_SHOWN = "attest://popup-shown";
