// Release-build behaviours: the sample book must load from the bundled
// resource directory (the build machine's source path does not exist on any
// other install), and the settings modal must show the version the bundle was
// built with rather than a hand-maintained string.

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { launchApp, skipReason } from './harness.mjs';

const skip = skipReason();

const REPO_ROOT = path.resolve(import.meta.dirname, '..', '..');
const TAURI_CONF = path.join(REPO_ROOT, 'src-tauri', 'tauri.conf.json');

function configuredVersion() {
  return JSON.parse(fs.readFileSync(TAURI_CONF, 'utf8')).version;
}

// The stage is up, the first page decoded, and no error reached the status
// line (a missing resource path would land there as "file not found").
const SAMPLE_BOOK_READY = `(() => {
  const image = document.getElementById('page-img');
  return (
    document.getElementById('stage').hidden === false &&
    image?.naturalWidth > 0 &&
    (document.querySelector('#toast .toast-text')?.textContent ?? '') === ''
  );
})()`;

test('the sample book opens and renders from the release bundle', { skip }, async (t) => {
  const app = await launchApp();
  t.after(() => app.close());

  // A fresh data dir means an empty shelf; the sample-book affordance is the
  // only way in, exactly the path a first-time user takes.
  await app.waitFor(`document.getElementById('shelf-empty')?.hidden === false`, 15_000);
  const clicked = await app.evaluate(`(() => {
    const button = document.getElementById('sample-book');
    if (!button) return false;
    button.click();
    return true;
  })()`);
  assert.equal(clicked, true, 'empty shelf must offer the sample book');
  await app.waitFor(SAMPLE_BOOK_READY, 20_000);

  assert.equal(await app.evaluate(`document.getElementById('doc-title').textContent`), 'dev-book.pdf');
  const indicator = await app.evaluate(`document.getElementById('pg-indicator').textContent`);
  assert.match(indicator, /^PG 1 \/ 3$/, `expected the 3-page sample book, got "${indicator}"`);
});

test('the settings modal shows the bundled app version', { skip }, async (t) => {
  const app = await launchApp();
  t.after(() => app.close());

  const version = configuredVersion();
  // getVersion() is a capability-gated command: this also proves the ACL
  // allows it, not merely that the global API object exists.
  assert.equal(await app.evaluate('window.__TAURI__.app.getVersion()'), version);

  await app.evaluate(`document.getElementById('settings-btn').click()`);
  await app.waitFor(`document.getElementById('settings-modal').hidden === false`);
  const expected = `v${version}`;
  await app.waitFor(
    `document.getElementById('app-version').textContent === ${JSON.stringify(expected)}`,
    5000,
  );
  assert.equal(await app.evaluate(`document.getElementById('app-version').textContent`), expected);
});
