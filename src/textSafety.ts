// Defense-in-depth mirror of the Rust core's Accept-time guarantee: artifact
// content is single-line and control-character-free. The frontend copy path
// re-checks anyway so a bug upstream can never place text on the clipboard
// that behaves differently from how it renders.

// C0 controls (incl. tab/LF/CR), DEL + C1 controls, and the Unicode line /
// paragraph separators U+2028 / U+2029. Expressed as code-point ranges rather
// than a regex so no raw control characters live in this source file.
const FORBIDDEN_RANGES: ReadonlyArray<readonly [number, number]> = [
  [0x00, 0x1f], // C0
  [0x7f, 0x9f], // DEL + C1
  [0x2028, 0x2029], // LINE SEPARATOR / PARAGRAPH SEPARATOR
];

/** True if `text` contains any control character or line/paragraph separator. */
export function containsControlChars(text: string): boolean {
  for (const ch of text) {
    const cp = ch.codePointAt(0);
    if (
      cp !== undefined &&
      FORBIDDEN_RANGES.some(([lo, hi]) => cp >= lo && cp <= hi)
    ) {
      return true;
    }
  }
  return false;
}
