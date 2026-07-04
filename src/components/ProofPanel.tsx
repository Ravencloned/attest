import type { Proof, ProofLine } from "../types";

/** Emoji markers are decorative; screen readers get the sr-only word. An
 * `ok: null` line with `level: "warn"` is a caveat — visually and audibly
 * distinct from the neutral "•" note. */
function marker(line: ProofLine): {
  icon: string;
  text: string;
  warn: boolean;
} {
  if (line.ok === true) return { icon: "✅", text: "passed", warn: false };
  if (line.ok === false) return { icon: "❌", text: "failed", warn: false };
  if (line.level === "warn") return { icon: "⚠", text: "warning:", warn: true };
  return { icon: "•", text: "note", warn: false };
}

/**
 * Renders the proof of correctness. This is the soul of Attest: when
 * `proof.verified` is false we show a clear "unverified" state — we never
 * dress an unproven answer up as proven.
 */
export default function ProofPanel({ proof }: { proof: Proof }) {
  return (
    <div
      className={`proof ${proof.verified ? "proof--ok" : "proof--unverified"}`}
    >
      <div className="proof__header">
        <span className="proof__badge">
          <span aria-hidden="true">{proof.verified ? "✓" : "⚠"}</span>{" "}
          {proof.verified ? "Proven" : "Unverified"}
        </span>
        <span className="proof__summary">{proof.summary}</span>
      </div>

      {!proof.verified && proof.error && (
        <p className="proof__error">{proof.error}</p>
      )}

      {proof.lines.length > 0 && (
        <ul className="proof__lines">
          {proof.lines.map((line, i) => {
            const m = marker(line);
            return (
              <li
                key={i}
                className={`proof__line${m.warn ? " proof__line--warn" : ""}`}
              >
                <span className="proof__marker">
                  <span aria-hidden="true">{m.icon}</span>
                  <span className="sr-only">{m.text}</span>
                </span>
                <span className="proof__label">{line.label}</span>
                {line.detail && (
                  <span className="proof__detail">{line.detail}</span>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
