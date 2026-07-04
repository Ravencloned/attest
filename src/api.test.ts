import { describe, expect, it } from "vitest";
import { toAppError } from "./api";

describe("toAppError", () => {
  it("passes through a wire-shaped { code, message } error", () => {
    const e = { code: "ambiguous", message: "Prefix your request." };
    expect(toAppError(e)).toEqual(e);
  });

  it("normalizes an Error to code unknown with its message", () => {
    expect(toAppError(new Error("boom"))).toEqual({
      code: "unknown",
      message: "Error: boom",
    });
  });

  it("normalizes a bare string", () => {
    expect(toAppError("boom")).toEqual({ code: "unknown", message: "boom" });
  });

  it("rejects objects with non-string code/message fields", () => {
    const err = toAppError({ code: 42, message: null });
    expect(err.code).toBe("unknown");
    expect(typeof err.message).toBe("string");
  });

  it("normalizes null/undefined without throwing", () => {
    expect(toAppError(null)).toEqual({ code: "unknown", message: "null" });
    expect(toAppError(undefined)).toEqual({
      code: "unknown",
      message: "undefined",
    });
  });
});
