#!/usr/bin/env node
// Generates src-tauri/assets/dev-book.pdf — a small 3-page test document used
// by the M0 skeleton (and later by integration tests). Deterministic output
// with a correct xref table; no dependencies.
import { writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, 'src-tauri', 'assets', 'dev-book.pdf');

const PAGE_COUNT = 3;

function contentStream(n) {
  return [
    'BT /F1 28 Tf 72 700 Td (Hearthside Reader) Tj ET',
    'BT /F1 14 Tf 72 664 Td (M0 skeleton development book) Tj ET',
    'BT /F1 48 Tf 72 420 Td (Page ' + n + ' of ' + PAGE_COUNT + ') Tj ET',
    'BT /F1 12 Tf 72 380 Td (The quick brown fox jumps over the lazy dog. 0123456789) Tj ET',
    'BT /F1 12 Tf 72 364 Td (Pack my box with five dozen liquor jugs.) Tj ET',
  ].join('\n');
}

// Object layout: 1 Catalog, 2 Pages, 3..N+2 Page objs, then Font, then Contents.
const fontObjNum = 3 + PAGE_COUNT;
const firstContentNum = fontObjNum + 1;

const objects = [];
objects[1] = '<< /Type /Catalog /Pages 2 0 R >>';
const kids = Array.from({ length: PAGE_COUNT }, (_, i) => `${3 + i} 0 R`).join(' ');
objects[2] = `<< /Type /Pages /Kids [${kids}] /Count ${PAGE_COUNT} >>`;
for (let i = 0; i < PAGE_COUNT; i++) {
  objects[3 + i] =
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] ' +
    `/Resources << /Font << /F1 ${fontObjNum} 0 R >> >> ` +
    `/Contents ${firstContentNum + i} 0 R >>`;
}
objects[fontObjNum] =
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>';
for (let i = 0; i < PAGE_COUNT; i++) {
  const stream = contentStream(i + 1);
  objects[firstContentNum + i] =
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`;
}

let pdf = '%PDF-1.4\n';
const offsets = [0];
for (let n = 1; n < objects.length; n++) {
  offsets[n] = pdf.length;
  pdf += `${n} 0 obj\n${objects[n]}\nendobj\n`;
}
const xrefStart = pdf.length;
pdf += `xref\n0 ${objects.length}\n`;
pdf += '0000000000 65535 f \n';
for (let n = 1; n < objects.length; n++) {
  pdf += `${String(offsets[n]).padStart(10, '0')} 00000 n \n`;
}
pdf += `trailer\n<< /Size ${objects.length} /Root 1 0 R >>\nstartxref\n${xrefStart}\n%%EOF\n`;

mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, pdf, 'latin1');
console.log(`wrote ${out} (${pdf.length} bytes, ${PAGE_COUNT} pages)`);
