// Round-2 path scoping: no command accepts a filesystem path from the
// webview. The user's choice is represented by an opaque token (native
// picker, OS drop, command line) or by a library id (shelf). A forged token
// is refused with one generic message before any filesystem access, and the
// round-1 raw-path command is gone entirely.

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

// Must match auth::UNKNOWN_TOKEN in src-tauri/src/auth.rs.
const UNKNOWN_TOKEN = 'document not opened: unknown document';
// 128 forged bits: no minted token can be this (minting is the only way in).
const FORGED_TOKEN = '00'.repeat(16);

// Invoke a command and report either its value or the rejection message.
const invokeResult = (command, args) => `(async () => {
  try {
    const value = await window.__TAURI__.core.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)});
    return { ok: true, value };
  } catch (error) {
    return { ok: false, message: String(error) };
  }
})()`;

test('the webview opens documents by token or library id, never by path', { skip }, async (t) => {
  const dataDir = tempDataDir();
  // Exists on disk, but the user never chose it: the webview must not be
  // able to open it (or learn that it exists).
  const neverChosen = writePdf(path.join(dataDir, 'never-chosen.pdf'), [
    { lines: ['Secret page one'] },
  ]);
  // The command line is how the suite stands in for the native picker.
  const chosen = writePdf(path.join(dataDir, 'chosen-on-command-line.pdf'), [
    { lines: ['Command line page one'] },
    { lines: ['Command line page two'] },
  ]);

  const app = await launchApp({ dataDir, args: [chosen] });
  t.after(() => app.close());

  // 1) The command-line ("Open with…") document opens and renders.
  await waitForReader(app, 'chosen-on-command-line.pdf');
  await app.waitFor(`document.getElementById('page-img')?.naturalWidth > 0`, 20_000);
  assert.equal(
    await app.evaluate(
      `document.querySelector('.text-layer')?.textContent.includes('Command line page one')`,
    ),
    true,
    'the command-line document must render its text layer',
  );

  // 2) The startup token is handed out once: boot's open used it, so a late
  //    call after boot has completed gets null.
  assert.equal(await app.invoke('take_startup_document'), null);

  // 3) The round-1 raw-path command no longer exists: invoking it fails as
  //    an unknown command, so script cannot name a file through the old API.
  const raw = await app.evaluate(
    invokeResult('open_document', { path: neverChosen, password: null }),
  );
  assert.equal(raw.ok, false, 'open_document must not be an invoke command anymore');
  assert.match(raw.message, /Command open_document not found/);

  // 4) A forged token is refused with the one generic message...
  const forged = await app.evaluate(
    invokeResult('open_token', { token: FORGED_TOKEN, password: null }),
  );
  assert.deepEqual(forged, { ok: false, message: UNKNOWN_TOKEN });

  // ...and a path-shaped string gets the same answer: the registry is a
  // token map, not a path parser, so there is no format oracle either.
  const junk = await app.evaluate(
    invokeResult('open_token', { token: '../never-chosen.pdf', password: null }),
  );
  assert.deepEqual(junk, { ok: false, message: UNKNOWN_TOKEN });

  // Nothing opened: still the command-line document, first page, its text.
  assert.equal(
    await app.evaluate(`document.getElementById('doc-title').textContent`),
    'chosen-on-command-line.pdf',
  );
  assert.equal(
    await app.evaluate(`document.getElementById('pg-indicator').textContent`),
    'PG 1 / 2',
  );
  assert.equal(
    await app.evaluate(
      `document.querySelector('.text-layer')?.textContent.includes('Command line page one')`,
    ),
    true,
    'a rejected open must not replace the displayed document',
  );

  // 5) The webview is not even told where the files are: shelf entries carry
  //    a library id and a display name, never a path.
  const recents = await app.invoke('list_recent_documents');
  assert.ok(recents.length >= 1, 'the startup open must register the document');
  for (const entry of recents) {
    assert.equal(
      Object.hasOwn(entry, 'path'),
      false,
      `shelf entry leaks a path: ${JSON.stringify(entry)}`,
    );
    assert.equal(typeof entry.id, 'string');
    assert.equal(typeof entry.fileName, 'string');
  }

  // 6) Reopening the same book from the shelf (by library id) still works:
  // the user's own library is a previously chosen file. The reload also
  // proves the startup token is spent.
  await app.reload();
  assert.equal(
    await app.evaluate(`document.getElementById('shelf').hidden`),
    false,
    'a reload after the startup open must land on the shelf',
  );
  await openFromShelf(app, 'chosen-on-command-line.pdf');
  await app.waitFor(
    `document.querySelector('.text-layer')?.textContent.includes('Command line page one')`,
    20_000,
  );

  // 7) None of the above may trip the CSP.
  assert.deepEqual(app.logs().filter(isCspViolation), []);
});
