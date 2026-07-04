import { afterEach, describe, expect, it } from "vitest";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  buildSurface,
  FALLBACK_META,
  FALLBACK_SURFACE,
  loadProviderSurface,
} from "./prefix";
import type { ProviderMeta } from "./types";

/** Deterministic fixture mirroring the Rust registry shape. */
const FIXED_META: ProviderMeta[] = [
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

describe("buildSurface (pure builder on fixed metadata)", () => {
  const surface = buildSurface(FIXED_META);

  it("detects each provider prefix by canonical id", () => {
    expect(surface.detectPrefix("cron: every weekday at 6pm")).toBe("cron");
    expect(surface.detectPrefix("regex: emails on my domain")).toBe("regex");
    expect(surface.detectPrefix("jq: get all user names")).toBe("jq");
    expect(surface.detectPrefix("sql: top 3 customers")).toBe("sql");
    expect(surface.detectPrefix("datefmt: iso 8601 please")).toBe("datefmt");
  });

  it("maps aliases to their canonical id", () => {
    expect(surface.detectPrefix("re: only digits")).toBe("regex");
    expect(surface.detectPrefix("date: 2026-07-04 as strftime")).toBe(
      "datefmt"
    );
    expect(surface.detectPrefix("strftime: day-month-year")).toBe("datefmt");
  });

  it("is case-insensitive and tolerates leading whitespace", () => {
    expect(surface.detectPrefix("  CRON: nightly at 2am")).toBe("cron");
    expect(surface.detectPrefix("Jq: .users[].name")).toBe("jq");
    expect(surface.detectPrefix("SQL: select stuff")).toBe("sql");
  });

  it("rejects whitespace between the keyword and the colon (Rust router parity)", () => {
    expect(surface.detectPrefix("CRON : nightly at 2am")).toBeNull();
    expect(surface.detectPrefix("cron\t: nightly")).toBeNull();
    expect(surface.detectPrefix("  regex : digits only")).toBeNull();
    expect(surface.detectPrefix("sql : select 1")).toBeNull();
  });

  it("does not eat colons inside the content", () => {
    expect(surface.detectPrefix("9:30 every day")).toBeNull();
    expect(surface.detectPrefix("every day at 9:30")).toBeNull();
    // "remind" starts with "re" but is not the alias.
    expect(surface.detectPrefix("remind: not a provider")).toBeNull();
    // "dates" starts with "date" but is not the alias.
    expect(surface.detectPrefix("dates: not a provider")).toBeNull();
  });

  it("ignores unregistered providers and plain text", () => {
    expect(surface.detectPrefix("git: undo last commit")).toBeNull();
    expect(surface.detectPrefix("every weekday at 6pm")).toBeNull();
    expect(surface.detectPrefix("")).toBeNull();
  });

  it("builds the hint map keyed by canonical id", () => {
    expect(surface.hints).toEqual({
      cron: "cron schedule",
      regex: "regular expression",
      jq: "jq filter",
      sql: "SQL query",
      datefmt: "date format string",
    });
  });

  it("builds one example chip per provider, in registry order", () => {
    expect(surface.examples.map((e) => e.id)).toEqual([
      "cron",
      "regex",
      "jq",
      "sql",
      "datefmt",
    ]);
    expect(surface.examples[3].example).toBe(
      "sql: top 3 customers by total order value"
    );
  });

  it("escapes regex metacharacters in ids and aliases", () => {
    const weird = buildSurface([
      { id: "c++", aliases: ["a.b"], hint: "h", example: "e" },
    ]);
    expect(weird.detectPrefix("c++: templates")).toBe("c++");
    expect(weird.detectPrefix("a.b: dotted")).toBe("c++");
    // An unescaped "." would make this match.
    expect(weird.detectPrefix("axb: dotted")).toBeNull();
  });

  it("never matches on empty metadata or empty tokens", () => {
    expect(buildSurface([]).detectPrefix("cron: x")).toBeNull();
    const blankAlias = buildSurface([
      { id: "jq", aliases: [""], hint: "h", example: "e" },
    ]);
    expect(blankAlias.detectPrefix(": bare colon")).toBeNull();
    expect(blankAlias.detectPrefix("jq: fine")).toBe("jq");
  });
});

describe("FALLBACK_SURFACE (static mirror of the Rust registry)", () => {
  it("covers all five providers with their aliases", () => {
    expect(FALLBACK_META.map((m) => m.id)).toEqual([
      "cron",
      "regex",
      "jq",
      "sql",
      "datefmt",
    ]);
    expect(FALLBACK_SURFACE.detectPrefix("re: digits")).toBe("regex");
    expect(FALLBACK_SURFACE.detectPrefix("sql: top customers")).toBe("sql");
    expect(FALLBACK_SURFACE.detectPrefix("strftime: iso 8601")).toBe("datefmt");
    expect(FALLBACK_SURFACE.hints.datefmt).toBe("date format string");
  });

  it("preserves the no-whitespace-before-colon and 9:30 semantics", () => {
    expect(FALLBACK_SURFACE.detectPrefix("cron : nightly")).toBeNull();
    expect(FALLBACK_SURFACE.detectPrefix("9:30 every day")).toBeNull();
  });
});

describe("loadProviderSurface", () => {
  afterEach(() => {
    clearMocks();
  });

  // Order matters: a successful load is cached for the module's lifetime, so
  // the failure paths must be exercised first.
  it("degrades to the fallback when the IPC fails", async () => {
    mockIPC(() => {
      throw new Error("no backend");
    });
    expect(await loadProviderSurface()).toBe(FALLBACK_SURFACE);
  });

  it("degrades to the fallback on a malformed payload", async () => {
    mockIPC(() => [{ id: 42 }]);
    expect(await loadProviderSurface()).toBe(FALLBACK_SURFACE);
    mockIPC(() => []);
    expect(await loadProviderSurface()).toBe(FALLBACK_SURFACE);
  });

  it("builds from the registry payload and caches it", async () => {
    let calls = 0;
    mockIPC((cmd) => {
      if (cmd === "providers_meta") {
        calls++;
        return FIXED_META;
      }
      return undefined;
    });
    const surface = await loadProviderSurface();
    expect(surface.detectPrefix("date: iso 8601")).toBe("datefmt");
    expect(surface.hints.sql).toBe("SQL query");
    // Cached: a second load never re-invokes the command.
    expect(await loadProviderSurface()).toBe(surface);
    expect(calls).toBe(1);
  });
});
