// Frontend mirror of the Rust prefix router, now registry-driven: provider
// ids, aliases, badge hints and example chips come from the `providers_meta`
// command. Only drives the live badge and hint chips — routing truth lives in
// Rust. A static fallback mirrors the Rust registry so the popup never renders
// empty chips while the IPC is in flight (or if it fails).
import { providersMeta } from "./api";
import type { ProviderMeta } from "./types";

/** Static mirror of the Rust registry (providers/mod.rs), in registry order.
 * Used until `providers_meta` resolves and whenever it fails. */
export const FALLBACK_META: ReadonlyArray<ProviderMeta> = [
  {
    id: "cron",
    aliases: [],
    hint: "cron schedule",
    example: "every weekday at 6pm",
  },
  {
    id: "regex",
    aliases: ["re"],
    hint: "regular expression",
    example: "regex for emails on my domain",
  },
  {
    id: "jq",
    aliases: [],
    hint: "jq filter",
    example: "jq: get all user names from this json",
  },
  {
    id: "sql",
    aliases: [],
    hint: "SQL query",
    example: "sql: top 3 customers by total order value",
  },
  {
    id: "datefmt",
    aliases: ["date", "strftime"],
    hint: "date format string",
    example: "date: 2026-07-04 18:30 as a strftime format",
  },
];

/** Everything the popup derives from provider metadata, prebuilt once. */
export interface ProviderSurface {
  meta: ReadonlyArray<ProviderMeta>;
  /** Canonical id -> short badge label (e.g. "cron" -> "cron schedule"). */
  hints: Readonly<Record<string, string>>;
  /** One clickable example chip per provider, in registry order. */
  examples: ReadonlyArray<{ id: string; example: string }>;
  /** Detect a forced-provider prefix; returns the canonical id or null. */
  detectPrefix: (input: string) => string | null;
}

function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** Pure builder so tests can pin behavior on a fixed metadata array.
 *
 * Prefix semantics match the Rust router exactly, so the badge never claims a
 * route Rust rejects: colons inside the content (e.g. "9:30 every day") must
 * not be eaten — only a leading keyword counts — and the colon must follow
 * the keyword immediately ("CRON :" is NOT a prefix). Case-insensitive. */
export function buildSurface(
  meta: ReadonlyArray<ProviderMeta>
): ProviderSurface {
  const hints: Record<string, string> = {};
  // token (id or alias, lowercased) -> canonical id
  const byToken = new Map<string, string>();
  for (const m of meta) {
    hints[m.id] = m.hint;
    for (const token of [m.id, ...m.aliases]) {
      if (token) byToken.set(token.toLowerCase(), m.id);
    }
  }
  // Longest-first so no token is shadowed by a shorter one it starts with.
  const tokens = [...byToken.keys()]
    .sort((a, b) => b.length - a.length)
    .map(escapeRegExp);
  const re =
    tokens.length > 0 ? new RegExp(`^\\s*(${tokens.join("|")}):`, "i") : null;

  return {
    meta,
    hints,
    examples: meta.map((m) => ({ id: m.id, example: m.example })),
    detectPrefix: (input: string) => {
      const m = re ? input.match(re) : null;
      return m ? (byToken.get(m[1].toLowerCase()) ?? null) : null;
    },
  };
}

/** What the popup renders before (or without) a `providers_meta` response. */
export const FALLBACK_SURFACE: ProviderSurface = buildSurface(FALLBACK_META);

/** Trust-but-verify: a malformed IPC payload degrades to the fallback
 * instead of a popup with no chips and a crashing prefix matcher. */
function isProviderMetaList(v: unknown): v is ProviderMeta[] {
  return (
    Array.isArray(v) &&
    v.length > 0 &&
    v.every(
      (m) =>
        typeof m === "object" &&
        m !== null &&
        typeof (m as ProviderMeta).id === "string" &&
        (m as ProviderMeta).id.length > 0 &&
        typeof (m as ProviderMeta).hint === "string" &&
        typeof (m as ProviderMeta).example === "string" &&
        Array.isArray((m as ProviderMeta).aliases) &&
        (m as ProviderMeta).aliases.every((a) => typeof a === "string")
    )
  );
}

// Successful fetches are cached for the webview's lifetime; failures are NOT
// cached so the next popup show retries instead of pinning the fallback.
let cached: ProviderSurface | null = null;

/** Fetch the registry-driven surface once; resolve to the fallback on any
 * IPC failure or malformed payload. Never rejects. */
export async function loadProviderSurface(): Promise<ProviderSurface> {
  if (cached) return cached;
  try {
    const meta = await providersMeta();
    if (isProviderMetaList(meta)) {
      cached = buildSurface(meta);
      return cached;
    }
  } catch {
    /* IPC unavailable — keep serving the fallback */
  }
  return FALLBACK_SURFACE;
}
