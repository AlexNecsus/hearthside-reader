// Encrypted PDFs opened from the shelf: the password retry repeats the same
// library id and the engine resolves the path again — the frontend never
// holds or resends a path. The fixture is first opened via the command line
// (with the right password) so it lands in the library; the wrong-then-right
// retry is then exercised through the shelf.

import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';

import {
  clickShelfBook,
  launchApp,
  skipReason,
  isCspViolation,
  tempDataDir,
  waitForReader,
} from './harness.mjs';

const skip = skipReason();

const LOCKED_BOOK = path.resolve(
  import.meta.dirname,
  '..',
  '..',
  'src-tauri',
  'assets',
  'locked-book.pdf',
);
const PASSWORD = 'hearthside';

const enterPassword = (value) => `(() => {
  document.getElementById('pw-input').value = ${JSON.stringify(value)};
  document.getElementById('pw-ok').click();
})()`;

test('the shelf password flow retries the same library id', { skip }, async (t) => {
  const dataDir = tempDataDir();
  const app = await launchApp({ dataDir, args: [LOCKED_BOOK] });
  t.after(() => app.close());

  // The startup open has no password: the prompt appears, the right password
  // opens the book, and the successful open registers it in the library.
  await app.waitFor(`document.getElementById('password-modal').hidden === false`, 20_000);
  await app.evaluate(enterPassword(PASSWORD));
  await waitForReader(app, 'locked-book.pdf');
  await app.waitFor(
    `document.querySelector('.text-layer')?.textContent.includes('Unlocked!')`,
    20_000,
  );

  // Reload: the startup token is spent, so the book is reached from the
  // shelf by its library id (open_recent).
  await app.reload();
  await app.waitFor(`document.getElementById('shelf').hidden === false`, 20_000);
  await clickShelfBook(app, 'locked-book.pdf');
  await app.waitFor(`document.getElementById('password-modal').hidden === false`, 20_000);

  // Wrong password: the prompt stays and says so; nothing opens.
  await app.evaluate(enterPassword('not-the-password'));
  await app.waitFor(`document.getElementById('pw-sub').textContent.includes('Wrong password')`, 10_000);
  assert.equal(await app.evaluate(`document.getElementById('password-modal').hidden`), false);
  assert.equal(await app.evaluate(`document.getElementById('stage').hidden`), true);

  // Right password: the same shelf id is retried with the typed password.
  await app.evaluate(enterPassword(PASSWORD));
  await app.waitFor(`document.getElementById('password-modal').hidden === true`, 20_000);
  await waitForReader(app, 'locked-book.pdf');
  await app.waitFor(
    `document.querySelector('.text-layer')?.textContent.includes('Unlocked!')`,
    20_000,
  );
  assert.equal(
    await app.evaluate(`document.getElementById('pg-indicator').textContent`),
    'PG 1 / 1',
  );

  assert.deepEqual(app.logs().filter(isCspViolation), []);
});
