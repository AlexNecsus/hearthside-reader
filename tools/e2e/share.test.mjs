// Share regression test: the reader's Share affordances must hand the open
// PDF *file* to the backend, not the WebView2 page URL. The app runs with
// HEARTHSIDE_SHARE_DRY_RUN=1, so the backend builds the real Windows data
// package and reports its contents instead of opening the system Share sheet.

import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';

import { launchApp, skipReason, isCspViolation, openFromShelf } from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

const DRY_RUN = { HEARTHSIDE_SHARE_DRY_RUN: '1' };

// The frontend writes the complete dry-run report (file name + item count)
// to the same status line as every other command success or error. Matching
// the whole string proves that an error which happens to mention the file
// name cannot pass for success.
const DRY_RUN_STATUS = (fileName) => `Would share ${fileName} (1 item)`;

const STATUS_IS = (text) =>
  `document.getElementById('status').textContent === ${JSON.stringify(text)}`;

// openFromShelf only waits for the reader to appear. Sharing before the
// first page renders races the "Opening…"/"Rendering…" status line, so wait
// until the page is on screen and the status line has settled.
async function waitForReaderReady(app) {
  await app.waitFor(
    `document.getElementById('stage').hidden === false &&
     document.getElementById('page-wrap').hidden === false &&
     document.getElementById('page-img').src.startsWith('blob:') &&
     document.getElementById('status').textContent === ''`,
    20_000,
  );
}

test('toolbar Share and Ctrl+Shift+S name the open PDF', { skip }, async (t) => {
  const app = await launchApp({ env: DRY_RUN });
  t.after(() => app.close());

  const pdfPath = writePdf(path.join(app.dataDir, 'share-check.pdf'), [
    { text: 'Share check page 1' },
    { text: 'Share check page 2' },
  ]);

  // Seed the shelf through the real backend, reload, then open the book the
  // way a user does.
  await app.invoke('open_document', { path: pdfPath, password: null });
  await app.reload();
  await app.waitFor(`document.getElementById('stage').hidden === true`, 5000);
  await openFromShelf(app, 'share-check.pdf');
  await waitForReaderReady(app);

  const expectedStatus = DRY_RUN_STATUS('share-check.pdf');
  const violationsBefore = app.logs().filter(isCspViolation).length;

  // Toolbar control.
  const clicked = await app.evaluate(`(() => {
    const button = document.getElementById('share-btn');
    if (!button) return false;
    button.click();
    return true;
  })()`);
  assert.equal(clicked, true, 'the reader toolbar must have a Share control');
  await app.waitFor(STATUS_IS(expectedStatus), 10_000);
  assert.equal(
    await app.evaluate(`document.getElementById('status').textContent`),
    expectedStatus,
    'the toolbar must report the complete dry-run success message',
  );

  // Keyboard shortcut: same command, reached without the toolbar.
  await app.evaluate(`document.getElementById('status').textContent = ''`);
  await app.evaluate(`(() => {
    window.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'S', ctrlKey: true, shiftKey: true, bubbles: true }),
    );
  })()`);
  await app.waitFor(STATUS_IS(expectedStatus), 10_000);
  assert.equal(
    await app.evaluate(`document.getElementById('status').textContent`),
    expectedStatus,
    'Ctrl+Shift+S must report the complete dry-run success message',
  );

  // The command's own report must identify the actual file, not the page.
  const info = await app.invoke('share_document');
  assert.equal(info.fileName, 'share-check.pdf');
  assert.equal(info.title, 'share-check.pdf');
  assert.equal(info.itemCount, 1, 'exactly the opened PDF must be in the package');
  assert.equal(info.dryRun, true);
  assert.equal(
    path.resolve(info.path).toLowerCase(),
    path.resolve(pdfPath).toLowerCase(),
    'the shared storage item must point at the opened document',
  );

  // The toolbar is only reachable with a document open, so this also proves
  // the reader did not lose the PDF while sharing.
  assert.equal(await app.evaluate(`document.getElementById('stage').hidden`), false);
  assert.deepEqual(
    app.logs().filter(isCspViolation).slice(violationsBefore),
    [],
    'sharing must not introduce CSP violations',
  );
});

test('Share with no document open reports an error and keeps running', { skip }, async (t) => {
  const app = await launchApp({ env: DRY_RUN });
  t.after(() => app.close());

  // On the shelf no document is open; the toolbar (and its Share control) is
  // hidden, but a programmatic click still exercises the frontend handler.
  assert.equal(await app.evaluate(`document.getElementById('toolbar').hidden`), true);
  const violationsBefore = app.logs().filter(isCspViolation).length;

  const rejected = await app.evaluate(`window.__TAURI__.core
    .invoke('share_document')
    .then(() => 'resolved', (error) => String(error))`);
  assert.match(rejected, /no document open/, `backend must reject clearly: ${rejected}`);

  await app.evaluate(`document.getElementById('share-btn').click()`);
  await app.waitFor(
    `/no document open/.test(document.getElementById('status').textContent)`,
    5000,
  );

  // No crash: the page and its IPC are still alive, and the shelf is intact.
  assert.equal(await app.evaluate('1 + 1'), 2);
  assert.equal(await app.evaluate(`document.getElementById('shelf').hidden`), false);
  assert.deepEqual(
    app.logs().filter((entry) => entry.kind === 'exception'),
    [],
    'a rejected share must not surface as an uncaught exception',
  );
  assert.deepEqual(
    app.logs().filter(isCspViolation).slice(violationsBefore),
    [],
    'a rejected share must not introduce CSP violations',
  );
});
