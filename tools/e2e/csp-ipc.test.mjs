// CSP + IPC regression test: the fast ipc.localhost channel must survive the
// CSP, while eval and inline scripts must still be refused. This is the test
// that would have caught `connect-src` being dropped from tauri.conf.json.

import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';

import {
  launchApp,
  skipReason,
  isCspViolation,
  isIpcFallback,
  openFromShelf,
  tempDataDir,
  waitForReader,
} from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

const ILLEGAL_EVAL = `(() => {
  // Runtime.evaluate is exempt from the page CSP, so call eval from a page
  // timer: that code path is governed by the document's CSP.
  window.__e2eEval = 'pending';
  setTimeout(() => {
    try {
      eval('1');
      window.__e2eEval = 'ran';
    } catch (error) {
      window.__e2eEval = error.name;
    }
  }, 0);
})()`;

test('CSP keeps Tauri IPC fast while refusing eval and inline scripts', { skip }, async (t) => {
  // Launch with the PDF as the command-line document so the app can open it
  // without a native dialog (and without a raw-path invoke).
  const dataDir = tempDataDir();
  const pdfPath = writePdf(path.join(dataDir, 'csp-check.pdf'), [
    { text: 'CSP check page 1' },
    { text: 'CSP check page 2' },
  ]);
  const app = await launchApp({ dataDir, args: [pdfPath] });
  t.after(() => app.close());
  await waitForReader(app, 'csp-check.pdf');

  // Reload with Log/Runtime already recording so the whole boot is observed.
  // Only the new document's entries count: a reload aborts IPC requests the
  // first boot still had in flight, and Tauri logs that as an IPC fallback
  // from the old page.
  app.clearLogs();
  await app.reload();

  const bootLogs = app.currentDocumentLogs();
  const fallbacks = bootLogs.filter(isIpcFallback);
  assert.deepEqual(
    fallbacks,
    [],
    `Tauri fell back to the postMessage IPC channel: ${JSON.stringify(fallbacks)}`,
  );
  const violations = bootLogs.filter(isCspViolation);
  assert.deepEqual(
    violations,
    [],
    `boot logged CSP violations: ${JSON.stringify(violations)}`,
  );

  // A plain invoke must work over that channel.
  const recents = await app.invoke('list_recent_documents');
  assert.ok(Array.isArray(recents), 'list_recent_documents must resolve to an array');

  // The startup open registered the document in recents (the reload handed
  // the startup slot out already), so reopen it through the shelf — the
  // user-facing path that does not pass a raw path from the webview.
  await openFromShelf(app, 'csp-check.pdf');
  await app.waitFor(
    `document.getElementById('pg-indicator').textContent.endsWith('/ 2')`,
    20_000,
  );

  // render_page returns PNG bytes through IPC; they must decode as a blob:
  // image (blob: is allowed by img-src, and the bytes must not be mangled by
  // a postMessage JSON fallback).
  const render = await app.evaluate(`(async () => {
    const bytes = await window.__TAURI__.core.invoke('render_page', { index: 0, scale: 1 });
    const raw = new Uint8Array(bytes);
    const url = URL.createObjectURL(new Blob([raw], { type: 'image/png' }));
    const image = new Image();
    await new Promise((resolve, reject) => {
      image.onload = resolve;
      image.onerror = reject;
      image.src = url;
    });
    return {
      length: raw.length,
      signature: Array.from(raw.slice(0, 8)),
      width: image.naturalWidth,
      height: image.naturalHeight,
      isBlob: url.startsWith('blob:'),
    };
  })()`);
  assert.deepEqual(
    render.signature,
    [137, 80, 78, 71, 13, 10, 26, 10],
    'render_page bytes must start with the PNG signature',
  );
  assert.ok(render.length > 1000, `PNG too small: ${render.length} bytes`);
  assert.ok(render.width > 0 && render.height > 0, 'blob image did not decode');
  assert.equal(render.isBlob, true);

  // The real invokes above still went over the fast channel. Again only
  // the current document counts (see the reload above).
  const afterInvokeLogs = app.currentDocumentLogs();
  assert.deepEqual(afterInvokeLogs.filter(isIpcFallback), [], 'IPC fell back after a real invoke');
  assert.deepEqual(afterInvokeLogs.filter(isCspViolation), [], 'unexpected CSP violation after invoke');

  // eval() from page code throws EvalError (no 'unsafe-eval' in the CSP).
  await app.evaluate(ILLEGAL_EVAL);
  await app.waitFor(`window.__e2eEval !== 'pending'`, 5000);
  assert.equal(await app.evaluate('window.__e2eEval'), 'EvalError');

  // An inline <script> injected into the DOM must be refused by script-src.
  const violationsBefore = app.logs().filter(isCspViolation).length;
  await app.evaluate(`(() => {
    const script = document.createElement('script');
    script.textContent = 'window.__e2eInlineRan = true;';
    document.head.appendChild(script);
  })()`);
  // Chromium's wording varies ("Refused to execute inline script…" vs
  // "Executing inline script violates…"); the subject is stable.
  await app.waitForLog((entry) => /inline script/i.test(entry.text ?? ''), 5000);
  assert.equal(await app.evaluate(`typeof window.__e2eInlineRan === 'undefined'`), true);
  assert.ok(
    app.logs().filter(isCspViolation).length > violationsBefore,
    'inline script refusal must be reported as a CSP violation',
  );
});
