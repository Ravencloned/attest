// Shared IPC contract between the React frontend and the Rust core.
// These shapes MUST stay in sync with the serde structs in src-tauri/src/model.rs.

// "git" is a planned provider, not yet registered — keep it out of the union
// so the UI can't advertise something the Rust core won't route.
export type ProviderId = "cron" | "regex" | "jq" | "sql" | "datefmt";

/** Registry-derived provider metadata from the `providers_meta` command —
 * drives the badge hints, example chips and prefix matcher so adding a
 * provider in Rust never requires a hardcoded frontend mirror. */
export interface ProviderMeta {
  id: string;
  aliases: string[];
  hint: string;
  example: string;
}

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

/** One line in the proof panel. `ok` drives the ✅ / ❌ / • marker; an
 * `ok: null` line with `level: "warn"` is a caveat and renders as ⚠. */
export interface ProofLine {
  ok: boolean | null;
  label: string;
  detail?: string | null;
  level?: "warn" | null;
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

/** Every `code` the Rust core can emit (error.rs::AppError::code). */
export type ErrorCode =
  | "no_api_key"
  | "bad_api_key"
  | "provider_unavailable"
  | "network"
  | "malformed_output"
  | "no_provider"
  | "ambiguous"
  | "keychain"
  | "settings"
  | "insert"
  | "cancelled"
  | "unknown";

/** Structured error returned by Rust commands. `code` stays `string` on the
 * wire so an unrecognized code degrades to the generic error panel. */
export interface AppError {
  code: string;
  message: string;
}

/** Codes where retrying the same input can plausibly succeed. "ambiguous" is
 * NOT retriable — it needs a prefix, so the UI offers prefix chips instead. */
export const RETRIABLE_CODES: ReadonlySet<string> = new Set<ErrorCode>([
  "provider_unavailable",
  "malformed_output",
  "network",
]);

/** Codes whose fix lives in the Settings window. */
export const KEY_ERROR_CODES: ReadonlySet<string> = new Set<ErrorCode>([
  "bad_api_key",
  "keychain",
]);

/** Result of the `key_status` command. */
export interface KeyStatus {
  present: boolean;
  /** Non-null when the OS keychain itself failed (distinct from "no key"). */
  keychainError: string | null;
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
