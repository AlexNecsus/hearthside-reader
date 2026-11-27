#!/usr/bin/env node
// Generates app-icon.png (1024x1024) for `tauri icon`: a pixel-art paper page
// with a teal H and a lavender ribbon bookmark, on the dark "room" color.
// No dependencies — hand-rolled PNG encoder (RGBA, filter 0).
import { deflateSync } from 'node:zlib';
import { writeFileSync } from 'node:fs';

const SIZE = 1024;
const px = new Uint8Array(SIZE * SIZE * 4);

function setPx(x, y, [r, g, b, a]) {
  if (x < 0 || y < 0 || x >= SIZE || y >= SIZE) return;
  const i = (y * SIZE + x) * 4;
  px[i] = r; px[i + 1] = g; px[i + 2] = b; px[i + 3] = a;
}

function fillRect(x0, y0, w, h, color) {
  for (let y = y0; y < y0 + h; y++)
    for (let x = x0; x < x0 + w; x++) setPx(x, y, color);
}

const ROOM = [0x1a, 0x1d, 0x23, 255];
const PANEL_EDGE = [0x12, 0x14, 0x1a, 255];
const PAPER = [0xec, 0xe9, 0xe2, 255];
const TEAL = [0x5a, 0xa3, 0xa3, 255];
const LAVENDER = [0x9a, 0x8f, 0xc9, 255];
const CLEAR = [0, 0, 0, 0];

// Rounded-corner background (radius ~ 22% like a macOS-ish tile).
const R = 224;
for (let y = 0; y < SIZE; y++) {
  for (let x = 0; x < SIZE; x++) {
    const cx = x < R ? R - 1 : x >= SIZE - R ? SIZE - R : x;
    const cy = y < R ? R - 1 : y >= SIZE - R ? SIZE - R : y;
    const inside = (x - cx) ** 2 + (y - cy) ** 2 <= R * R;
    setPx(x, y, inside ? ROOM : CLEAR);
  }
}

// Paper page with a hard 8px pixel shadow.
const page = { x: 292, y: 192, w: 440, h: 620 };
fillRect(page.x + 8, page.y + 8, page.w, page.h, PANEL_EDGE);
fillRect(page.x, page.y, page.w, page.h, PAPER);

// Teal pixel "H" (5x7 glyph, 56px cells) centered on the page.
const H = [
  'X...X',
  'X...X',
  'X...X',
  'XXXXX',
  'X...X',
  'X...X',
  'X...X',
];
const cell = 56;
const gx = page.x + (page.w - 5 * cell) / 2;
const gy = page.y + 60;
H.forEach((row, ry) => {
  [...row].forEach((c, rx) => {
    if (c === 'X') fillRect(gx + rx * cell, gy + ry * cell, cell, cell, TEAL);
  });
});

// Text lines under the glyph (paper-ink colored bars).
const INK = [0x26, 0x29, 0x2e, 255];
for (let i = 0; i < 4; i++) {
  const w = [300, 320, 280, 220][i];
  fillRect(page.x + (page.w - w) / 2, gy + 7 * cell + 40 + i * 30, w, 12, INK);
}

// Lavender ribbon draped over the top-right edge, notched tail.
const rib = { x: page.x + page.w - 96, y: page.y - 24, w: 56, h: 190 };
fillRect(rib.x, rib.y, rib.w, rib.h, LAVENDER);
for (let i = 0; i < rib.w / 2; i++) {
  for (let y = 0; y < i * 2; y++) {
    setPx(rib.x + i, rib.y + rib.h - y, CLEAR);       // left notch
    setPx(rib.x + rib.w - 1 - i, rib.y + rib.h - y, CLEAR); // right notch
  }
}

// --- PNG encode ---
function crc32(buf) {
  let table = crc32.table;
  if (!table) {
    table = crc32.table = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      table[n] = c >>> 0;
    }
  }
  let c = 0xffffffff;
  for (const byte of buf) c = table[(c ^ byte) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const out = Buffer.alloc(12 + data.length);
  out.writeUInt32BE(data.length, 0);
  out.write(type, 4, 'ascii');
  data.copy(out, 8);
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length);
  return out;
}

const raw = Buffer.alloc(SIZE * (1 + SIZE * 4));
for (let y = 0; y < SIZE; y++) {
  const rowStart = y * (1 + SIZE * 4);
  raw[rowStart] = 0; // filter: none
  Buffer.from(px.buffer, y * SIZE * 4, SIZE * 4).copy(raw, rowStart + 1);
}

const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(SIZE, 0);
ihdr.writeUInt32BE(SIZE, 4);
ihdr[8] = 8;  // bit depth
ihdr[9] = 6;  // color type RGBA

const png = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  chunk('IHDR', ihdr),
  chunk('IDAT', deflateSync(raw, { level: 9 })),
  chunk('IEND', Buffer.alloc(0)),
]);

writeFileSync('app-icon.png', png);
console.log(`wrote app-icon.png (${png.length} bytes)`);
