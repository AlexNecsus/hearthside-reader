// Minimal valid PDF writer for the e2e suite, ported from `generatePdf` in
// src-tauri/tests/{perf,hardening}.rs. The static fixtures can't carry the
// exact page text these tests need (XSS payloads, per-page labels), so we
// generate PDFs with one MediaBox and text block per page.

import fs from 'node:fs';
import path from 'node:path';

const DEFAULT_WIDTH = 612;
const DEFAULT_HEIGHT = 792;
const FONT_SIZE = 24;
const MARGIN_X = 72;
const MARGIN_TOP = 92;

// PDF literal strings: backslash and parentheses must be escaped; line
// breaks would change the visible text, so fold them into spaces.
function escapePdfString(text) {
  return String(text)
    .replace(/\\/g, '\\\\')
    .replace(/\(/g, '\\(')
    .replace(/\)/g, '\\)')
    .replace(/\r\n|\r|\n/g, ' ');
}

// JS number formatting matches the Rust fixtures: 612.0 prints as "612".
function formatNumber(value) {
  return String(value);
}

/**
 * Build a PDF byte buffer. Each page spec accepts `{ width, height, text }`
 * or `{ width, height, lines: [...] }`; lines are laid out top to bottom.
 * An optional `rotate` (90/180/270) sets the page's /Rotate entry.
 *
 * `cropBox: [left, bottom, right, top]` sets /CropBox (defaulting to the
 * MediaBox) and `content` replaces the generated text stream, for tests
 * that need shapes at exact page coordinates. Both use raw PDF page space.
 */
export function buildPdf(pages) {
  if (!Array.isArray(pages) || pages.length === 0) {
    throw new Error('buildPdf needs at least one page');
  }
  const pageCount = pages.length;
  const fontObj = 3 + pageCount; // 1 catalog, 2 pages, 3.. pages, then font
  const firstContent = fontObj + 1;
  const objects = new Array(firstContent + pageCount).fill('');

  objects[1] = '<< /Type /Catalog /Pages 2 0 R >>';
  const kids = Array.from({ length: pageCount }, (_, i) => `${3 + i} 0 R`).join(' ');
  objects[2] = `<< /Type /Pages /Kids [${kids}] /Count ${pageCount} >>`;

  const height = (page) => page.height ?? DEFAULT_HEIGHT;
  for (let i = 0; i < pageCount; i++) {
    // /Rotate is the page's intrinsic display rotation; the viewer applies
    // it to the bitmap (and the text layer rotates to match).
    const rotate = pages[i].rotate ? ` /Rotate ${pages[i].rotate}` : '';
    // CropBox defaults to the MediaBox; an offset CropBox crops the visible
    // page without moving the content coordinate system.
    const cropBox = pages[i].cropBox
      ? ` /CropBox [${pages[i].cropBox.map(formatNumber).join(' ')}]`
      : '';
    objects[3 + i] =
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${formatNumber(pages[i].width ?? DEFAULT_WIDTH)} ` +
      `${formatNumber(height(pages[i]))}]${cropBox}${rotate} ` +
      `/Resources << /Font << /F1 ${fontObj} 0 R >> >> /Contents ${firstContent + i} 0 R >>`;
  }
  objects[fontObj] =
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>';

  for (let i = 0; i < pageCount; i++) {
    const page = pages[i];
    const lines = Array.isArray(page.lines) ? page.lines : [page.text ?? `Page ${i + 1}`];
    const stream =
      page.content ??
      lines
        .map((line, lineIndex) => {
          const y = height(page) - MARGIN_TOP - lineIndex * (FONT_SIZE + 16);
          return `BT /F1 ${FONT_SIZE} Tf ${MARGIN_X} ${formatNumber(y)} Td (${escapePdfString(line)}) Tj ET`;
        })
        .join('\n');
    // Length counts stream bytes; callers pass ASCII/Windows-1252 text, so
    // latin1 (one byte per code unit) is exact.
    objects[firstContent + i] =
      `<< /Length ${Buffer.byteLength(stream, 'latin1')} >>\nstream\n${stream}\nendstream`;
  }

  let pdf = '%PDF-1.4\n';
  const offsets = new Array(objects.length).fill(0);
  for (let n = 1; n < objects.length; n++) {
    offsets[n] = Buffer.byteLength(pdf, 'latin1');
    pdf += `${n} 0 obj\n${objects[n]}\nendobj\n`;
  }
  const xrefStart = Buffer.byteLength(pdf, 'latin1');
  pdf += `xref\n0 ${objects.length}\n0000000000 65535 f \n`;
  for (let n = 1; n < objects.length; n++) {
    pdf += `${String(offsets[n]).padStart(10, '0')} 00000 n \n`;
  }
  pdf += `trailer\n<< /Size ${objects.length} /Root 1 0 R >>\nstartxref\n${xrefStart}\n%%EOF\n`;
  return Buffer.from(pdf, 'latin1');
}

/** Write the generated PDF to `filePath` (creating parent dirs) and return it. */
export function writePdf(filePath, pages) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, buildPdf(pages));
  return filePath;
}
