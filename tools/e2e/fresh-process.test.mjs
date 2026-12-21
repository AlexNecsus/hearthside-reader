// Fresh-process library test: a document opened in one process must still
// open in the next one. The library row stores the absolute file the user
// chose, not whatever relative spelling the command line happened to use —
// relaunching from a different cwd must not retarget it at a same-named
// file living there.

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  clickShelfBook,
  launchApp,
  removeDataDir,
  skipReason,
  isCspViolation,
  openFromShelf,
  tempDataDir,
  waitForReader,
} from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

test('a shelf book opens in a fresh process from a different cwd', { skip }, async (t) => {
  const dataDir = tempDataDir();
  const decoyDir = tempDataDir();
  // The original book is passed *by a relative name*, the way a launcher
  // whose cwd is the book's folder would. Its absolute identity is fixed
  // when the startup token is minted.
  writePdf(path.join(dataDir, 'shelf-book.pdf'), [
    { lines: ['Original page one'] },
    { lines: ['Original page two'] },
  ]);
  // A different, never-opened file with the same name in the second
  // process's cwd: a relative library row resolved against cwd opens this.
  writePdf(path.join(decoyDir, 'shelf-book.pdf'), [{ lines: ['Decoy page'] }]);

  let first;
  let second;
  t.after(async () => {
    await first?.close();
    await second?.close();
    await removeDataDir(dataDir).catch(() => {});
    await removeDataDir(decoyDir).catch(() => {});
  });

  first = await launchApp({ dataDir, args: ['shelf-book.pdf'], cwd: dataDir });
  await waitForReader(first, 'shelf-book.pdf');
  await first.waitFor(
    `document.querySelector('.text-layer')?.textContent.includes('Original page one')`,
    20_000,
  );
  // Quit but keep library.db and the WebView2 profile for the next process.
  await first.close({ keepDataDir: true });

  // Fresh process, same data dir, no command-line arguments, different cwd.
  second = await launchApp({ dataDir, cwd: decoyDir });
  await openFromShelf(second, 'shelf-book.pdf');
  await second.waitFor(`document.getElementById('page-img')?.naturalWidth > 0`, 20_000);
  assert.equal(
    await second.evaluate(`document.getElementById('doc-title').textContent`),
    'shelf-book.pdf',
  );
  assert.equal(
    await second.evaluate(`document.getElementById('pg-indicator').textContent`),
    'PG 1 / 2',
    'the shelf must reopen the original two-page file, not the decoy',
  );
  assert.equal(
    await second.evaluate(
      `document.querySelector('.text-layer')?.textContent.includes('Original page one')`,
    ),
    true,
    'the shelf reopened a file the user never chose',
  );

  // A shelf entry whose file has vanished: the error the page receives names
  // the file but never the temp directory that used to hold it.
  await second.reload();
  fs.unlinkSync(path.join(dataDir, 'shelf-book.pdf'));
  await clickShelfBook(second, 'shelf-book.pdf');
  await second.waitFor(
    `(document.querySelector('#toast .toast-text')?.textContent ?? '').includes('file not found')`,
    10_000,
  );
  const message = await second.evaluate(`document.querySelector('#toast .toast-text')?.textContent ?? ''`);
  assert.ok(message.includes('shelf-book.pdf'), `error must name the file: ${message}`);
  assert.equal(
    message.includes(dataDir),
    false,
    `error leaks the temp directory: ${message}`,
  );

  assert.deepEqual(second.logs().filter(isCspViolation), []);
});
