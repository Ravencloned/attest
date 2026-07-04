import { describe, expect, it } from "vitest";
import { detectPrefix } from "./prefix";

describe("detectPrefix", () => {
  it("detects each provider prefix", () => {
    expect(detectPrefix("cron: every weekday at 6pm")).toBe("cron");
    expect(detectPrefix("regex: emails on my domain")).toBe("regex");
    expect(detectPrefix("jq: get all user names")).toBe("jq");
  });

  it("maps the re: alias to regex", () => {
    expect(detectPrefix("re: only digits")).toBe("regex");
  });

  it("is case-insensitive and tolerates surrounding whitespace", () => {
    expect(detectPrefix("  CRON : nightly at 2am")).toBe("cron");
    expect(detectPrefix("Jq: .users[].name")).toBe("jq");
  });

  it("does not eat colons inside the content", () => {
    expect(detectPrefix("9:30 every day")).toBeNull();
    expect(detectPrefix("every day at 9:30")).toBeNull();
    // "remind" starts with "re" but is not the alias.
    expect(detectPrefix("remind: not a provider")).toBeNull();
  });

  it("ignores unregistered providers and plain text", () => {
    expect(detectPrefix("git: undo last commit")).toBeNull();
    expect(detectPrefix("every weekday at 6pm")).toBeNull();
    expect(detectPrefix("")).toBeNull();
  });
});
