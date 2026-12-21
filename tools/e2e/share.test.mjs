// Share regression test: the reader's Share affordances must hand the open
// PDF *file* to the backend, not the WebView2 page URL. The app runs with
// HEARTHSIDE_SHARE_DRY_RUN=1, so the backend builds the real Windows data
// package and reports its contents instead of opening the system Share sheet.

import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';

import {
  launchApp,
  skipReason,
  isCspViolation,
  removeDataDir,
  seedShelf,
  tempDataDir,
  waitForReader,
} from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

const DRY_RUN = { HEARTHSIDE_SHARE_DRY_RUN: '1' };

// The frontend writes the complete dry-run report (file name + item count)
// to the same status line as every other command success or error. Matching
// the whole string proves that an error which happens to mention the file
// name cannot pass for success.
const DRY_RUN_STATUS = (fileName) => `Would share ${fileName} (1 item)`;

const STATUS_IS = (text) =>
  `document.querySelector("#toast .toast-text")?.textContent === ${JSON.stringify(text)}`;

// waitForReader only waits for the reader to appear. Sharing before the
// first page renders races the "Opening…"/"Rendering…" status line, so wait
// until the page is on screen and the status line has settled.
async function waitForReaderReady(app) {
  await app.waitFor(
    `document.getElementById('stage').hidden === false &&
     document.getElementById('page-wrap').hidden === false &&
     document.getElementById('page-img').src.startsWith('blob:') &&
     document.getElementById('toast').hidden`,
    20_000,
  );
}

// Real pointer input through CDP: a page-level `.click()` would not exercise
// the contextmenu event the shelf menu hangs off.
async function rightClickBook(app, fileName) {
  const point = await app.evaluate(`(() => {
    const book = Array.from(document.querySelectorAll('.book'))
      .find((candidate) => candidate.title.includes(${JSON.stringify(fileName)}));
    if (!book) return null;
    const rect = book.getBoundingClientRect();
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  })()`);
  assert.ok(point, `shelf has no book for ${fileName}`);
  const base = { x: point.x, y: point.y, clickCount: 1 };
  await app.cdp.send('Input.dispatchMouseEvent', {
    ...base,
    type: 'mouseMoved',
    button: 'none',
    buttons: 0,
  });
  await app.cdp.send('Input.dispatchMouseEvent', {
    ...base,
    type: 'mousePressed',
    button: 'right',
    buttons: 2,
  });
  await app.cdp.send('Input.dispatchMouseEvent', {
    ...base,
    type: 'mouseReleased',
    button: 'right',
    buttons: 0,
  });
}

const SHELF_MENU_OPEN = `document.getElementById('shelf-menu').hidden === false`;
const SHELF_MENU_CLOSED = `document.getElementById('shelf-menu').hidden === true`;

async function pressEscape(app) {
  await app.evaluate(
    `window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`,
  );
  await app.waitFor(SHELF_MENU_CLOSED, 2000);
}

test('toolbar Share and Ctrl+Shift+S name the open PDF', { skip }, async (t) => {
  const dataDir = tempDataDir();
  // Registered before any fixture exists: close the app first, then remove
  // the directory even if a fixture write or the launch failed.
  let app = null;
  t.after(async () => {
    try {
      await app?.close();
    } finally {
      await removeDataDir(dataDir).catch(() => {});
    }
  });
  // The PDF must exist before launch: the command line is how the suite
  // stands in for the native picker (no command accepts a path any more).
  const pdfPath = writePdf(path.join(dataDir, 'share-check.pdf'), [
    { text: 'Share check page 1' },
    { text: 'Share check page 2' },
  ]);
  app = await launchApp({ dataDir, args: [pdfPath], env: DRY_RUN });

  await waitForReader(app, 'share-check.pdf');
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
    await app.evaluate(`document.querySelector('#toast .toast-text')?.textContent ?? ''`),
    expectedStatus,
    'the toolbar must report the complete dry-run success message',
  );

  // Keyboard shortcut: same command, reached without the toolbar.
  await app.evaluate(`document.querySelector('#toast .toast-text').textContent = ''`);
  await app.evaluate(`(() => {
    window.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'S', ctrlKey: true, shiftKey: true, bubbles: true }),
    );
  })()`);
  await app.waitFor(STATUS_IS(expectedStatus), 10_000);
  assert.equal(
    await app.evaluate(`document.querySelector('#toast .toast-text')?.textContent ?? ''`),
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
    `/no document open/.test(document.querySelector('#toast .toast-text')?.textContent ?? '')`,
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

test('shelf right-click menu shares the right-clicked book', { skip }, async (t) => {
  const dataDir = tempDataDir();
  // Registered before any fixture exists: close the app first, then remove
  // the directory even if a fixture write or the launch failed.
  let app = null;
  t.after(async () => {
    try {
      await app?.close();
    } finally {
      await removeDataDir(dataDir).catch(() => {});
    }
  });
  const aPath = writePdf(path.join(dataDir, 'shelf-a.pdf'), [{ text: 'Shelf A' }]);
  const bPath = writePdf(path.join(dataDir, 'shelf-b.pdf'), [{ text: 'Shelf B' }]);

  // Seed both books in separate launches, then start clean: a shelf with
  // nothing open — the state in which the shelf used to have no way to
  // share at all.
  await seedShelf(dataDir, [aPath, bPath]);
  app = await launchApp({ dataDir, env: DRY_RUN });
  await app.waitFor(`Array.from(document.querySelectorAll('.book')).length === 2`, 10_000);

  const noDoc = await app.evaluate(`window.__TAURI__.core
    .invoke('share_document')
    .then(() => 'resolved', (error) => String(error))`);
  assert.match(noDoc, /no document open/, 'nothing may be open before the shelf share');

  const violationsBefore = app.logs().filter(isCspViolation).length;

  // A real right-click on book B's spine opens the app-owned menu.
  await rightClickBook(app, 'shelf-b.pdf');
  await app.waitFor(SHELF_MENU_OPEN, 5000);

  const menu = await app.evaluate(`(() => ({
    items: Array.from(
      document.querySelectorAll('#shelf-menu [role="menuitem"]'),
    ).map((item) => item.textContent),
    openDisabled: document.getElementById('shelf-menu-open').disabled,
    shareDisabled: document.getElementById('shelf-menu-share').disabled,
  }))()`);
  assert.deepEqual(menu.items, ['Open', 'Share PDF…'], 'the book menu has both actions');
  assert.equal(menu.openDisabled, false);
  assert.equal(menu.shareDisabled, false);

  // Escape closes it without sharing anything.
  await pressEscape(app);

  // The shelf swallows WebView2's native context menu.
  const prevented = await app.evaluate(`(() => {
    const book = document.querySelector('.book');
    const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    book.dispatchEvent(event);
    return event.defaultPrevented;
  })()`);
  assert.equal(prevented, true, 'the shelf must preventDefault its contextmenu event');
  await pressEscape(app); // the synthetic event opened the menu too

  // Text fields over the shelf (e.g. the password prompt) keep the native
  // menu for cut/copy/paste.
  const inputPrevented = await app.evaluate(`(() => {
    const input = document.createElement('input');
    document.getElementById('shelf').appendChild(input);
    const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    input.dispatchEvent(event);
    input.remove();
    return event.defaultPrevented;
  })()`);
  assert.equal(inputPrevented, false, 'text fields on the shelf must keep the native menu');

  // Share B without opening it. The exact status string proves the package
  // held B, not just an error mentioning its name.
  await rightClickBook(app, 'shelf-b.pdf');
  await app.waitFor(SHELF_MENU_OPEN, 5000);
  await app.evaluate(`document.getElementById('shelf-menu-share').click()`);
  const expected = DRY_RUN_STATUS('shelf-b.pdf');
  await app.waitFor(STATUS_IS(expected), 10_000);
  assert.equal(await app.evaluate(`document.querySelector('#toast .toast-text')?.textContent ?? ''`), expected);
  assert.equal(await app.evaluate(SHELF_MENU_CLOSED), true, 'sharing closes the menu');
  assert.equal(
    await app.evaluate(`document.getElementById('stage').hidden`),
    true,
    'sharing from the shelf must not open the book',
  );

  // The menu's Open item reopens the right-clicked book by library id.
  await rightClickBook(app, 'shelf-a.pdf');
  await app.waitFor(SHELF_MENU_OPEN, 5000);
  await app.evaluate(`document.getElementById('shelf-menu-open').click()`);
  assert.equal(await app.evaluate(SHELF_MENU_CLOSED), true, 'opening closes the menu');
  await waitForReader(app, 'shelf-a.pdf');

  assert.deepEqual(
    app.logs().filter(isCspViolation).slice(violationsBefore),
    [],
    'the shelf menu must not introduce CSP violations',
  );
});

test('shelf share names the right-clicked book, not the open one', { skip }, async (t) => {
  const dataDir = tempDataDir();
  // Registered before any fixture exists: close the app first, then remove
  // the directory even if a fixture write or the launch failed.
  let app = null;
  t.after(async () => {
    try {
      await app?.close();
    } finally {
      await removeDataDir(dataDir).catch(() => {});
    }
  });
  const aPath = writePdf(path.join(dataDir, 'shelf-a.pdf'), [{ text: 'Shelf A' }]);
  const bPath = writePdf(path.join(dataDir, 'shelf-b.pdf'), [{ text: 'Shelf B' }]);

  // B goes on the shelf first; A is launched last with its PDF on the command
  // line, so A is both the open document and the most recently opened book.
  await seedShelf(dataDir, [bPath]);
  app = await launchApp({ dataDir, args: [aPath], env: DRY_RUN });
  await waitForReader(app, 'shelf-a.pdf');
  await waitForReaderReady(app);

  // Read A, then return to the shelf. showShelf() deliberately leaves A
  // open in the engine; sharing B must ignore it. The shelf re-renders here,
  // now that opening A has also registered it, so it lists both books.
  await app.evaluate(`document.getElementById('logo').click()`);
  await app.waitFor(`document.getElementById('shelf').hidden === false`, 5000);
  await app.waitFor(`Array.from(document.querySelectorAll('.book')).length === 2`, 10_000);

  const stillOpen = await app.invoke('share_document');
  assert.equal(stillOpen.fileName, 'shelf-a.pdf', 'A must still be the open document');

  const violationsBefore = app.logs().filter(isCspViolation).length;
  await rightClickBook(app, 'shelf-b.pdf');
  await app.waitFor(SHELF_MENU_OPEN, 5000);
  await app.evaluate(`document.getElementById('shelf-menu-share').click()`);

  const expected = DRY_RUN_STATUS('shelf-b.pdf');
  await app.waitFor(STATUS_IS(expected), 10_000);
  const status = await app.evaluate(`document.querySelector('#toast .toast-text')?.textContent ?? ''`);
  assert.equal(status, expected);
  assert.ok(
    !status.includes('shelf-a.pdf'),
    `the open book A must not be shared from the shelf: ${status}`,
  );
  assert.deepEqual(
    app.logs().filter(isCspViolation).slice(violationsBefore),
    [],
    'shelf sharing must not introduce CSP violations',
  );
});
