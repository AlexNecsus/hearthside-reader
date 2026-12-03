#!/usr/bin/env node
// Generates src-tauri/assets/test-corpus.pdf — the M2 text-layer test corpus.
// 4 pages: two-column text, /Rotate 90, CJK (non-embedded CID font), and a
// textless "scanned" page. Deterministic, correct xref, no dependencies.
import { writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, 'src-tauri', 'assets', 'test-corpus.pdf');

function line(x, y, text, font = 'F1', size = 11) {
  return `BT /${font} ${size} Tf ${x} ${y} Td (${text}) Tj ET`;
}

// Page 1: two columns with distinct labels so grouping bugs are visible.
const colLines = [];
for (let i = 1; i <= 8; i++) {
  colLines.push(line(72, 720 - i * 20, `L${i} alpha bravo charlie`));
  colLines.push(line(330, 720 - i * 20, `R${i} delta echo foxtrot`));
}
const twoCol = colLines.join('\n');

// Page 2: portrait content, page dict carries /Rotate 90 (displays landscape).
const rotated = [
  line(72, 720, 'Rotated page first line', 'F1', 14),
  line(72, 690, 'Second line of the rotated page'),
].join('\n');

// Page 3: CJK via a non-embedded CID font (GB/UCS-2). 你好世界 = "Hello world".
const cjk = [
  line(72, 720, 'CJK sample:'),
  `BT /F2 24 Tf 72 680 Td <4F60597D4E16754C> Tj ET`,
].join('\n');

// Page 4: a "scanned" page — graphics only, no text whatsoever.
const scanned = '0.85 0.85 0.85 rg 72 72 468 648 re f';

// Object layout: 1 catalog, 2 pages-tree, 3-6 pages, 7 F1, 8 F2, 9-12 contents.
const objects = [];
objects[1] = '<< /Type /Catalog /Pages 2 0 R >>';
objects[2] = '<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4 >>';
objects[3] =
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] ' +
  '/Resources << /Font << /F1 7 0 R >> >> /Contents 9 0 R >>';
objects[4] =
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate 90 ' +
  '/Resources << /Font << /F1 7 0 R >> >> /Contents 10 0 R >>';
objects[5] =
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] ' +
  '/Resources << /Font << /F1 7 0 R /F2 8 0 R >> >> /Contents 11 0 R >>';
objects[6] =
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] ' +
  '/Resources << >> /Contents 12 0 R >>';
objects[7] =
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>';
objects[8] =
  '<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H ' +
  '/DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light ' +
  '/CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 2 >> >>] >>';
[ [9, twoCol], [10, rotated], [11, cjk], [12, scanned] ].forEach(([n, stream]) => {
  objects[n] = `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`;
});

let pdf = '%PDF-1.4\n';
const offsets = [0];
for (let n = 1; n < objects.length; n++) {
  offsets[n] = pdf.length;
  pdf += `${n} 0 obj\n${objects[n]}\nendobj\n`;
}
const xrefStart = pdf.length;
pdf += `xref\n0 ${objects.length}\n0000000000 65535 f \n`;
for (let n = 1; n < objects.length; n++) {
  pdf += `${String(offsets[n]).padStart(10, '0')} 00000 n \n`;
}
pdf += `trailer\n<< /Size ${objects.length} /Root 1 0 R >>\nstartxref\n${xrefStart}\n%%EOF\n`;

mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, pdf, 'latin1');
console.log(`wrote ${out} (${pdf.length} bytes, 4 pages)`);
