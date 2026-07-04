import { describe, expect, it } from "vitest";
import { containsControlChars } from "./textSafety";

// Built via fromCodePoint so no raw control characters live in this file.
const cp = (n: number) => String.fromCodePoint(n);

describe("containsControlChars", () => {
  it("accepts ordinary single-line artifact text", () => {
    expect(containsControlChars("0 18 * * 1-5")).toBe(false);
    expect(containsControlChars(".users[] | .name")).toBe(false);
    expect(containsControlChars("SELECT * FROM orders;")).toBe(false);
    expect(containsControlChars("")).toBe(false);
    // Non-ASCII but printable text is fine.
    expect(containsControlChars("café ✓ 日本語")).toBe(false);
  });

  it("rejects C0 controls, including tab/newline/CR", () => {
    expect(containsControlChars(cp(0x00))).toBe(true); // NUL
    expect(containsControlChars("a" + cp(0x09) + "b")).toBe(true); // TAB
    expect(containsControlChars("a" + cp(0x0a) + "b")).toBe(true); // LF
    expect(containsControlChars("a" + cp(0x0d) + "b")).toBe(true); // CR
    expect(containsControlChars(cp(0x1b) + "[31m")).toBe(true); // ESC
  });

  it("rejects DEL and C1 controls", () => {
    expect(containsControlChars("x" + cp(0x7f))).toBe(true); // DEL
    expect(containsControlChars("x" + cp(0x80))).toBe(true);
    expect(containsControlChars("x" + cp(0x85))).toBe(true); // NEL
    expect(containsControlChars("x" + cp(0x9f))).toBe(true);
  });

  it("rejects the Unicode line and paragraph separators", () => {
    expect(containsControlChars("a" + cp(0x2028) + "b")).toBe(true);
    expect(containsControlChars("a" + cp(0x2029) + "b")).toBe(true);
  });

  it("does not overreach on the range boundaries", () => {
    expect(containsControlChars(" ")).toBe(false); // U+0020
    expect(containsControlChars("~")).toBe(false); // U+007E
    expect(containsControlChars(cp(0xa0))).toBe(false); // NBSP
    expect(containsControlChars(cp(0x2027))).toBe(false); // hyphenation point
    expect(containsControlChars(cp(0x202a))).toBe(false); // bidi embed — display defense, not a control char
  });
});
