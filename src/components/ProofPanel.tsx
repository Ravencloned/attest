import type { Proof } from "../types";

/**
 * Renders the proof of correctness. This is the soul of Attest: when
 * `proof.verified` is false we show a clear "unverified" state — we never
 * dress an unproven answer up as proven.
 */
export default function ProofPanel({ proof }: { proof: Proof }) {
  return (
    <div className={`proof ${proof.verified ? "proof--ok" : "proof--unverified"}`}>
      <div className="proof__header">
        <span className="proof__badge">
          {proof.verified ? "✓ Proven" : "⚠ Unverified"}
        </span>
        <span className="proof__summary">{proof.summary}</span>
      </div>

      {!proof.verified && proof.error && (
        <p className="proof__error">{proof.error}</p>
      )}

      {proof.lines.length > 0 && (
        <ul className="proof__lines">
          {proof.lines.map((line, i) => (
            <li key={i} className="proof__line">
              <span className="proof__marker">
                {line.ok === true ? "✅" : line.ok === false ? "❌" : "•"}
              </span>
              <span className="proof__label">{line.label}</span>
              {line.detail && (
                <span className="proof__detail">{line.detail}</span>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
