// Frontend mirror of the Rust prefix router: `cron:`, `regex:` (alias `re:`),
// `jq:`. Only drives the live badge and hint chips — routing truth lives in Rust.
import type { ProviderId } from "./types";

export const PROVIDER_HINTS: Record<ProviderId, string> = {
  cron: "cron schedule",
  regex: "regular expression",
  jq: "jq filter",
};

/** One example per real provider, shown as clickable chips. */
export const PROVIDER_EXAMPLES: ReadonlyArray<{
  id: ProviderId;
  example: string;
}> = [
  { id: "cron", example: "every weekday at 6pm" },
  { id: "regex", example: "regex for emails on my domain" },
  { id: "jq", example: "jq: get all user names from this json" },
];

/** Detect a forced-provider prefix. Colons inside the content (e.g.
 * "9:30 every day") must not be eaten — only a leading keyword counts.
 * The colon must follow the keyword immediately ("CRON :" is NOT a prefix),
 * matching the Rust router so the badge never claims a route Rust rejects. */
export function detectPrefix(input: string): ProviderId | null {
  const m = input.match(/^\s*(cron|re|regex|jq):/i);
  if (!m) return null;
  const p = m[1].toLowerCase();
  return p === "re" || p === "regex" ? "regex" : (p as ProviderId);
}
