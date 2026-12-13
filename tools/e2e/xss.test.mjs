// XSS regression test: PDF text is untrusted input. It must land in the text
// layer as literal text (textNode), never as markup, and no CSP violation may
// be logged while opening it.

import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';

import {
  launchApp,
  skipReason,
  isCspViolation,
  openFromShelf,
  tempDataDir,
  waitForReader,
} from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

const IMG_PAYLOAD = '<img src=x onerror="window.__xss=1">';
const SCRIPT_PAYLOAD = '<script>window.__xss=2</script>';

test('PDF text is rendered literally and cannot execute as markup', { skip }, async (t) => {
  // Launch with the hostile PDF as the command-line document (the real
  // "Open with…" path; no native dialog to drive).
  const dataDir = tempDataDir();
  const pdfPath = writePdf(path.join(dataDir, 'xss-payload.pdf'), [
    { lines: [IMG_PAYLOAD, SCRIPT_PAYLOAD] },
  ]);
  const app = await launchApp({ dataDir, args: [pdfPath] });
  t.after(() => app.close());
  await waitForReader(app, 'xss-payload.pdf');

  // Reload to the shelf, then open the book by clicking its spine like a
  // user continuing a read (it is in recents after the startup open).
  await app.reload();
  const violationsBefore = app.logs().filter(isCspViolation).length;

  await openFromShelf(app, 'xss-payload.pdf');
  await app.waitFor(
    `document.querySelector('.text-layer')?.textContent.includes(${JSON.stringify(IMG_PAYLOAD)})`,
    20_000,
  );
  await app.waitFor(
    `document.querySelector('.text-layer')?.textContent.includes(${JSON.stringify(SCRIPT_PAYLOAD)})`,
    5000,
  );

  const layer = await app.evaluate(`(() => {
    const textLayer = document.querySelector('.text-layer');
    return {
      text: textLayer?.textContent ?? '',
      dangerous: textLayer?.querySelectorAll('img, script').length ?? -1,
    };
  })()`);
  assert.ok(layer.text.includes(IMG_PAYLOAD), 'img payload must survive as literal text');
  assert.ok(layer.text.includes(SCRIPT_PAYLOAD), 'script payload must survive as literal text');
  assert.equal(layer.dangerous, 0, 'text layer must not contain img/script elements');
  assert.equal(await app.evaluate('window.__xss === undefined'), true, 'payload executed');

  assert.deepEqual(
    app.logs().filter(isCspViolation).slice(violationsBefore),
    [],
    'opening a hostile PDF must not trigger CSP violations',
  );
});
