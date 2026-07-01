// Generates a 1024x1024 PNG app icon (dark rounded square + blue checkmark)
// with zero dependencies, using Node's zlib for PNG compression.
import { deflateSync } from "node:zlib";
import { writeFileSync, mkdirSync } from "node:fs";

const S = 1024;
const buf = Buffer.alloc(S * S * 4);

const bg = [22, 24, 29]; // #16181d
const accent = [106, 168, 255]; // #6aa8ff
const radius = 180;

function setPx(x, y, [r, g, b], a = 255) {
  const i = (y * S + x) * 4;
  buf[i] = r;
  buf[i + 1] = g;
  buf[i + 2] = b;
  buf[i + 3] = a;
}

// Rounded-rect mask (transparent outside).
function insideRounded(x, y) {
  const rx = Math.min(x, S - 1 - x);
  const ry = Math.min(y, S - 1 - y);
  if (rx >= radius || ry >= radius) return true;
  const dx = radius - rx;
  const dy = radius - ry;
  return dx * dx + dy * dy <= radius * radius;
}

// Distance from point to segment, for drawing the checkmark strokes.
function distToSeg(px, py, ax, ay, bx, by) {
  const dx = bx - ax;
  const dy = by - ay;
  const len2 = dx * dx + dy * dy;
  let t = len2 ? ((px - ax) * dx + (py - ay) * dy) / len2 : 0;
  t = Math.max(0, Math.min(1, t));
  const cx = ax + t * dx;
  const cy = ay + t * dy;
  return Math.hypot(px - cx, py - cy);
}

// Checkmark geometry.
const A = [330, 540];
const B = [455, 675];
const C = [710, 360];
const stroke = 62;

for (let y = 0; y < S; y++) {
  for (let x = 0; x < S; x++) {
    if (!insideRounded(x, y)) {
      setPx(x, y, [0, 0, 0], 0);
      continue;
    }
    setPx(x, y, bg, 255);
    const d = Math.min(
      distToSeg(x, y, A[0], A[1], B[0], B[1]),
      distToSeg(x, y, B[0], B[1], C[0], C[1])
    );
    if (d <= stroke) {
      // Anti-alias the stroke edge.
      const a = d <= stroke - 2 ? 255 : Math.round((1 - (d - (stroke - 2)) / 2) * 255);
      setPx(x, y, accent, a < 0 ? 0 : a > 255 ? 255 : a);
    }
  }
}

// --- PNG encoding (RGBA, 8-bit) ---
function u32(n) {
  const b = Buffer.alloc(4);
  b.writeUInt32BE(n >>> 0, 0);
  return b;
}
const crcTable = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
function chunk(type, data) {
  const t = Buffer.from(type, "ascii");
  const body = Buffer.concat([t, data]);
  return Buffer.concat([u32(data.length), body, u32(crc32(body))]);
}

const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
const ihdr = Buffer.concat([u32(S), u32(S), Buffer.from([8, 6, 0, 0, 0])]);

// Add per-scanline filter byte (0 = none).
const raw = Buffer.alloc(S * (S * 4 + 1));
for (let y = 0; y < S; y++) {
  raw[y * (S * 4 + 1)] = 0;
  buf.copy(raw, y * (S * 4 + 1) + 1, y * S * 4, (y + 1) * S * 4);
}
const idat = deflateSync(raw, { level: 9 });

const png = Buffer.concat([
  sig,
  chunk("IHDR", ihdr),
  chunk("IDAT", idat),
  chunk("IEND", Buffer.alloc(0)),
]);

mkdirSync(new URL("../src-tauri/icons/", import.meta.url), { recursive: true });
const out = new URL("../src-tauri/icons/source.png", import.meta.url);
writeFileSync(out, png);
console.log("wrote", out.pathname, png.length, "bytes");
