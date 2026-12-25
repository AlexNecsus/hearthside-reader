// Shelf removal end-to-end: the × appears on hover, removing a book can be
// undone, and the page never receives or supplies a file path on the way.

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { launchApp, removeDataDir, seedShelf, skipReason, tempDataDir } from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

const TITLES = `Array.from(document.querySelectorAll('.book')).map((b) => b.title).sort()`;
const TOAST = `(document.querySelector('#toast .toast-text')?.textContent ?? '')`;
const shelfIs = (names) => `JSON.stringify(${TITLES}) === ${JSON.stringify(JSON.stringify(names))}`;

const removeButton = (name) => `Array.from(document.querySelectorAll('.book-wrap'))
  .find((wrap) => wrap.querySelector('.book').title === ${JSON.stringify(name)})
  .querySelector('.book-rm')`;

const undo = (app) => app.evaluate(`document.querySelector('#toast .toast-action').click()`);

async function shelfWith(t, names) {
  const dataDir = tempDataDir();
  let app = null;
  t.after(async () => {
    try {
      await app?.close();
    } finally {
      await removeDataDir(dataDir).catch(() => {});
    }
  });
  const pdfs = names.map((name) => writePdf(path.join(dataDir, name), [{ text: name }]));
  await seedShelf(dataDir, pdfs);
  app = await launchApp({ dataDir });
  await app.waitFor(shelfIs(names), 20_000);
  return { app, pdfs };
}

test('hover reveals the ×, a double click removes once, UNDO restores', { skip }, async (t) => {
  const { app, pdfs } = await shelfWith(t, ['a.pdf', 'b.pdf']);

  // Real pointer input: only that exercises the :hover rule.
  const point = await app.evaluate(`(() => {
    const r = ${removeButton('a.pdf')}.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  })()`);
  await app.cdp.send('Input.dispatchMouseEvent', { ...point, type: 'mouseMoved' });
  await app.waitFor(`getComputedStyle(${removeButton('a.pdf')}).opacity === '1'`, 5000);

  await app.evaluate(`(() => { const x = ${removeButton('a.pdf')}; x.click(); x.click(); })()`);
  await app.waitFor(shelfIs(['b.pdf']), 10_000);
  assert.equal(await app.evaluate(TOAST), 'a removed from shelf');
  assert.ok(fs.existsSync(pdfs[0]), 'the PDF itself must stay on disk');

  await undo(app);
  await app.waitFor(shelfIs(['a.pdf', 'b.pdf']), 10_000);
});

test('one UNDO brings back several removed books', { skip }, async (t) => {
  const { app } = await shelfWith(t, ['a.pdf', 'b.pdf', 'c.pdf']);

  await app.evaluate(`${removeButton('a.pdf')}.click()`);
  await app.waitFor(shelfIs(['b.pdf', 'c.pdf']), 10_000);
  await app.evaluate(`${removeButton('b.pdf')}.click()`);
  await app.waitFor(shelfIs(['c.pdf']), 10_000);
  assert.equal(await app.evaluate(TOAST), '2 books removed from shelf');

  await undo(app);
  await app.waitFor(shelfIs(['a.pdf', 'b.pdf', 'c.pdf']), 10_000);
});

test('the page gets no path from a removal and cannot restore a forged row', { skip }, async (t) => {
  const { app, pdfs } = await shelfWith(t, ['a.pdf']);
  const [{ id }] = await app.invoke('list_recent_documents');

  assert.equal(await app.invoke('remove_document', { id }), null);

  const forged = {
    id: 'forged',
    path: pdfs[0],
    pageCount: 1,
    lastPage: 0,
    zoomMode: 'fit-page',
    zoomScale: 1,
    updatedAt: 0,
    bookmarks: [],
    highlights: [],
  };
  await assert.rejects(app.invoke('restore_document', { id: 'forged', removed: forged }));
  await assert.rejects(app.invoke('open_recent', { id: 'forged', password: null }));
  assert.deepEqual(await app.invoke('list_recent_documents'), []);

  await app.invoke('restore_document', { id });
  assert.equal((await app.invoke('list_recent_documents')).length, 1);
});
