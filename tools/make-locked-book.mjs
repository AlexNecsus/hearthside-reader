#!/usr/bin/env node
// Generates src-tauri/assets/locked-book.pdf — a 1-page PDF encrypted with the
// Standard security handler (V1/R2, 40-bit RC4), user password "hearthside".
// Used to test the unlock flow. Hand-rolled per PDF 1.4 spec §3.5; no deps.
import { createHash } from 'node:crypto';
import { writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, 'src-tauri', 'assets', 'locked-book.pdf');

const USER_PW = 'hearthside';

const PADDING = Buffer.from([
  0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08,
  0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
]);

function rc4(key, data) {
  const s = Array.from({ length: 256 }, (_, i) => i);
  let j = 0;
  for (let i = 0; i < 256; i++) {
    j = (j + s[i] + key[i % key.length]) & 255;
    [s[i], s[j]] = [s[j], s[i]];
  }
  let i = 0;
  j = 0;
  const outBuf = Buffer.alloc(data.length);
  for (let n = 0; n < data.length; n++) {
    i = (i + 1) & 255;
    j = (j + s[i]) & 255;
    [s[i], s[j]] = [s[j], s[i]];
    outBuf[n] = data[n] ^ s[(s[i] + s[j]) & 255];
  }
  return outBuf;
}

const md5 = (...parts) => createHash('md5').update(Buffer.concat(parts)).digest();

// Pad/truncate a password to 32 bytes per spec Algorithm 3.1.
function pad(pw) {
  const pwBytes = Buffer.from(pw, 'latin1');
  return Buffer.concat([pwBytes, PADDING]).subarray(0, 32);
}

const PERMISSIONS = -4; // 0xFFFFFFFC
const pLe = Buffer.alloc(4);
pLe.writeInt32LE(PERMISSIONS);

// Deterministic 16-byte document ID.
const ID0 = md5(Buffer.from('hearthside-locked-book'));

// R2 key derivation (spec Algorithms 3.2/3.3/3.4), owner password = user password.
const ownerKey = md5(pad(USER_PW)).subarray(0, 5);
const O = rc4(ownerKey, pad(USER_PW));
const encKey = md5(pad(USER_PW), O, pLe, ID0).subarray(0, 5);
const U = rc4(encKey, PADDING);

// Per-object stream encryption (spec Algorithm 3.1).
function encryptStream(objNum, plaintext) {
  const objLe = Buffer.from([objNum & 0xff, (objNum >> 8) & 0xff, (objNum >> 16) & 0xff, 0, 0]);
  const objKey = md5(encKey, objLe).subarray(0, 10);
  return rc4(objKey, Buffer.from(plaintext, 'latin1'));
}

const content =
  'BT /F1 28 Tf 72 700 Td (Unlocked!) Tj ET\n' +
  'BT /F1 13 Tf 72 664 Td (This document was opened with the password.) Tj ET';

const objects = [];
objects[1] = '<< /Type /Catalog /Pages 2 0 R >>';
objects[2] = '<< /Type /Pages /Kids [3 0 R] /Count 1 >>';
objects[3] =
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] ' +
  '/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>';
objects[4] = '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>';
// Object 5 (content stream) is encrypted; 6 is the (unencrypted) Encrypt dict.
const encryptedContent = encryptStream(5, content);
objects[6] =
  `<< /Filter /Standard /V 1 /R 2 /Length 40 /P ${PERMISSIONS} ` +
  `/O <${O.toString('hex').toUpperCase()}> /U <${U.toString('hex').toUpperCase()}> >>`;

const chunks = [Buffer.from('%PDF-1.4\n', 'latin1')];
const offsets = [0];
for (let n = 1; n <= 6; n++) {
  offsets[n] = chunks.reduce((acc, c) => acc + c.length, 0);
  chunks.push(Buffer.from(`${n} 0 obj\n`, 'latin1'));
  if (n === 5) {
    chunks.push(Buffer.from(`<< /Length ${encryptedContent.length} >>\nstream\n`, 'latin1'));
    chunks.push(encryptedContent);
    chunks.push(Buffer.from('\nendstream\nendobj\n', 'latin1'));
  } else {
    chunks.push(Buffer.from(`${objects[n]}\nendobj\n`, 'latin1'));
  }
}
const xrefStart = chunks.reduce((acc, c) => acc + c.length, 0);
let tail = `xref\n0 7\n0000000000 65535 f \n`;
for (let n = 1; n <= 6; n++) {
  tail += `${String(offsets[n]).padStart(10, '0')} 00000 n \n`;
}
tail +=
  `trailer\n<< /Size 7 /Root 1 0 R /Encrypt 6 0 R ` +
  `/ID [<${ID0.toString('hex').toUpperCase()}><${ID0.toString('hex').toUpperCase()}>] >>\n` +
  `startxref\n${xrefStart}\n%%EOF\n`;
chunks.push(Buffer.from(tail, 'latin1'));

mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, Buffer.concat(chunks));
console.log(`wrote ${out} (user password: "${USER_PW}")`);
