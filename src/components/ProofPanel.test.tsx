import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import ProofPanel from "./ProofPanel";
import type { Proof } from "../types";

const PROOF: Proof = {
  verified: true,
  kind: "sql-executed",
  summary: "Executed against a scratch database.",
  lines: [
    { ok: true, label: "3 rows returned", detail: "0.4 ms" },
    { ok: null, label: "read-only statement", detail: null },
    {
      ok: null,
      label: "no tables provided — ran against inferred schema",
      detail: "verify column names",
      level: "warn",
    },
    { ok: false, label: "syntax check", detail: "near WHERE" },
  ],
  error: null,
};

afterEach(cleanup);

describe("ProofPanel proof lines", () => {
  it("renders a level:warn line with the ⚠ marker and sr-only warning text", () => {
    render(<ProofPanel proof={PROOF} />);

    const warnLabel = screen.getByText(
      "no tables provided — ran against inferred schema"
    );
    const warnLine = warnLabel.closest("li");
    expect(warnLine).not.toBeNull();
    expect(warnLine).toHaveClass("proof__line", "proof__line--warn");
    expect(warnLine).toHaveTextContent("⚠");
    expect(warnLine?.querySelector(".sr-only")).toHaveTextContent("warning:");
    expect(warnLine).toHaveTextContent("verify column names");
  });

  it("keeps a plain ok:null note on the neutral • marker, distinct from warn", () => {
    render(<ProofPanel proof={PROOF} />);

    const noteLine = screen.getByText("read-only statement").closest("li");
    expect(noteLine).not.toHaveClass("proof__line--warn");
    expect(noteLine).toHaveTextContent("•");
    expect(noteLine?.querySelector(".sr-only")).toHaveTextContent("note");
  });

  it("leaves pass/fail markers untouched", () => {
    render(<ProofPanel proof={PROOF} />);

    const passLine = screen.getByText("3 rows returned").closest("li");
    expect(passLine?.querySelector(".sr-only")).toHaveTextContent("passed");
    expect(passLine).not.toHaveClass("proof__line--warn");

    const failLine = screen.getByText("syntax check").closest("li");
    expect(failLine?.querySelector(".sr-only")).toHaveTextContent("failed");
    expect(failLine).toHaveTextContent("❌");
  });
});
