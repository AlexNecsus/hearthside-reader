// Render geometry test: the invisible text layer must sit exactly on top of
// the rendered page bitmap, including after a real page turn. A mismatch
// means selection highlights the wrong glyphs.

import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';

import { launchApp, skipReason, openFromShelf } from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

const PAGE_TEXT = ['Render check page 1', 'Render check page 2', 'Render check page 3'];

const PAGE_READY = (label) => `(() => {
  const image = document.getElementById('page-img');
  const textLayer = document.querySelector('.text-layer');
  return (
    image?.naturalWidth > 0 &&
    document.getElementById('text-layer-host')?.hidden === false &&
    textLayer?.textContent.includes(${JSON.stringify(label)})
  );
})()`;

// Bounding rects in the same (screen) coordinate space: both layers live in
// the same scroll container, so an offset or size mismatch shows up directly.
const RECTS = `(() => {
  const image = document.getElementById('page-img').getBoundingClientRect();
  const textLayer = document.querySelector('.text-layer').getBoundingClientRect();
  return {
    image: { x: image.x, y: image.y, width: image.width, height: image.height },
    textLayer: { x: textLayer.x, y: textLayer.y, width: textLayer.width, height: textLayer.height },
  };
})()`;

function assertAligned({ image, textLayer }, label) {
  for (const key of ['x', 'y', 'width', 'height']) {
    const delta = Math.abs(image[key] - textLayer[key]);
    assert.ok(
      delta <= 1,
      `${label}: text layer ${key} is ${delta.toFixed(2)}px off ` +
        `(image ${JSON.stringify(image)}, text layer ${JSON.stringify(textLayer)})`,
    );
  }
}

test('page bitmap and text layer stay aligned across a page turn', { skip }, async (t) => {
  const app = await launchApp();
  t.after(() => app.close());

  const pdfPath = writePdf(
    path.join(app.dataDir, 'render-check.pdf'),
    PAGE_TEXT.map((text) => ({ lines: [text] })),
  );

  // Seed and open through the shelf, exactly like the XSS test.
  await app.invoke('open_document', { path: pdfPath, password: null });
  await app.reload();
  await openFromShelf(app, 'render-check.pdf');

  await app.waitFor(PAGE_READY(PAGE_TEXT[0]), 20_000);
  assertAligned(await app.evaluate(RECTS), 'page 1');

  // The toolbar's next-page button is the user-facing path; it animates the
  // slide in single-page mode, so wait for the new page to be fully mounted.
  const clicked = await app.evaluate(`(() => {
    const next = document.getElementById('next');
    if (!next || next.disabled) return false;
    next.click();
    return true;
  })()`);
  assert.equal(clicked, true, 'next-page button must be available');

  await app.waitFor(PAGE_READY(PAGE_TEXT[1]), 20_000);
  await app.waitFor(`document.getElementById('pg-indicator').textContent.includes('PG 2')`, 5000);
  assertAligned(await app.evaluate(RECTS), 'page 2');
});
