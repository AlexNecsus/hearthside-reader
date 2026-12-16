// The settings modal must expose the bundled third-party notices: clicking
// "Third-party licenses" opens a scrollable, read-only view whose contents
// arrived through the app's IPC command (bundled resource, or the source-tree
// fallback used by `tauri build --no-bundle`).

import test from 'node:test';
import assert from 'node:assert/strict';

import { launchApp, skipReason, isCspViolation } from './harness.mjs';

const skip = skipReason();

test('third-party licenses view opens and contains the notices', { skip }, async (t) => {
  const app = await launchApp();
  t.after(() => app.close());

  // Settings → Third-party licenses, both through real DOM clicks.
  await app.evaluate(`document.getElementById('settings-btn').click()`);
  await app.waitFor(`document.getElementById('settings-modal').hidden === false`);

  const linkText = await app.evaluate(
    `document.getElementById('third-party-licenses').textContent.trim()`,
  );
  assert.equal(linkText, 'Third-party licenses');

  await app.evaluate(`document.getElementById('third-party-licenses').click()`);
  await app.waitFor(`document.getElementById('licenses-modal').hidden === false`);

  // Loading is asynchronous and the file is large: wait for the content
  // itself, not just for the modal to appear.
  await app.waitFor(
    `(document.getElementById('licenses-text').textContent || '').includes('option-ext')`,
    20_000,
  );
  const text = await app.evaluate(`document.getElementById('licenses-text').textContent`);
  for (const needle of ['PDFium', 'StPageFlip', 'Press Start 2P', 'option-ext']) {
    assert.ok(text.includes(needle), `notices do not mention ${needle}`);
  }
  assert.ok(
    text.includes('RUST CRATES LINKED INTO THE APPLICATION'),
    'notices are missing the Rust crate section',
  );
  assert.ok(text.length > 100_000, `notices are suspiciously short: ${text.length} chars`);

  const view = await app.evaluate(`(() => {
    const card = document.querySelector('#licenses-modal .notices-card');
    const body = document.getElementById('licenses-body');
    const style = getComputedStyle(body);
    return {
      editable: card.querySelectorAll('input, textarea, [contenteditable="true"]').length,
      bodyTags: Array.from(body.querySelectorAll('*')).map((el) => el.tagName),
      overflowY: style.overflowY,
      scrollHeight: body.scrollHeight,
      clientHeight: body.clientHeight,
    };
  })()`);
  assert.equal(view.editable, 0, 'licenses view must not contain editable controls');
  assert.deepEqual(view.bodyTags, ['PRE'], 'notices must be rendered as read-only text');
  assert.equal(view.overflowY, 'auto', 'licenses body must scroll');
  assert.ok(
    view.scrollHeight > view.clientHeight,
    `notices must overflow the scrollable pane (${view.scrollHeight} <= ${view.clientHeight})`,
  );

  // The view is plain DOM + the existing IPC path: no CSP violations.
  const violations = app.currentDocumentLogs().filter(isCspViolation);
  assert.deepEqual(
    violations,
    [],
    `licenses view logged CSP violations: ${JSON.stringify(violations)}`,
  );

  // Close returns to the settings modal underneath.
  await app.evaluate(`document.getElementById('licenses-close').click()`);
  await app.waitFor(`document.getElementById('licenses-modal').hidden === true`);
  assert.equal(await app.evaluate(`document.getElementById('settings-modal').hidden`), false);
});
