// Mixed page sizes: the page frame, rendered bitmap and text layer must all
// follow the *current* page's own dimensions, not the document's first page.
// A frame shared by every page stretches later pages to the wrong aspect and
// leaves the selection layer off the glyphs.

import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';

import {
  launchApp,
  skipReason,
  isCspViolation,
  removeDataDir,
  tempDataDir,
  waitForReader,
} from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

// 612×792 portrait, 792×612 landscape, a small 300×500 page, and a portrait
// page whose /Rotate 90 makes it display as landscape.
const PAGES = [
  { width: 612, height: 792, lines: ['Mixed page 1'] },
  { width: 792, height: 612, lines: ['Mixed page 2'] },
  { width: 300, height: 500, lines: ['Mixed page 3'] },
  { width: 612, height: 792, rotate: 90, lines: ['Mixed page 4'] },
];

/** Displayed (post-/Rotate) size of a page spec. */
function displaySize(page) {
  const swap = page.rotate === 90 || page.rotate === 270;
  return [swap ? page.height : page.width, swap ? page.width : page.height];
}

const PAGE_READY = (label) => `(() => {
  const image = document.getElementById('page-img');
  const textLayer = document.querySelector('.text-layer');
  return (
    image?.naturalWidth > 0 &&
    document.getElementById('text-layer-host')?.hidden === false &&
    textLayer?.textContent.includes(${JSON.stringify(label)})
  );
})()`;

// Fit-width scales each page so its frame is exactly the available width.
const FIT_WIDTH_READY = (label) => `(() => {
  const stage = document.getElementById('stage').getBoundingClientRect();
  const availW = Math.max(stage.width - 96, 50);
  const wrap = document.getElementById('page-wrap');
  const image = document.getElementById('page-img');
  const textLayer = document.querySelector('.text-layer');
  return (
    image?.naturalWidth > 0 &&
    document.getElementById('text-layer-host')?.hidden === false &&
    textLayer?.textContent.includes(${JSON.stringify(label)}) &&
    Math.abs(wrap.offsetWidth - availW) <= 1
  );
})()`;

const PAGE_LAYOUT = `(() => {
  const rect = (r) => r && { x: r.x, y: r.y, width: r.width, height: r.height };
  return {
    wrap: rect(document.getElementById('page-wrap').getBoundingClientRect()),
    image: rect(document.getElementById('page-img').getBoundingClientRect()),
    textLayer: rect(document.querySelector('.text-layer')?.getBoundingClientRect()),
  };
})()`;

// The flip engine clones pages mid-flip, so "settled" means exactly one
// element per page, two of them visible, both with decoded bitmaps.
const BOOK_READY = (pageTotal, indicator) => `(() => {
  if (document.getElementById('paperwrap')?.hidden !== false) return false;
  const slots = document.querySelectorAll('#flipbook .fpage');
  const visible = Array.from(slots).filter(
    (el) => el.style.display !== 'none' && el.getBoundingClientRect().width > 1,
  );
  return (
    slots.length === ${pageTotal} &&
    visible.length === 2 &&
    visible.every((el) => el.querySelector('img.fpage-img')?.naturalWidth > 0) &&
    document.getElementById('pg-indicator').textContent.includes(${JSON.stringify(indicator)})
  );
})()`;

const BOOK_LAYOUT = `(() => {
  const rect = (r) => ({ x: r.x, y: r.y, width: r.width, height: r.height });
  return Array.from(document.querySelectorAll('#flipbook .fpage'))
    .map((el, index) => {
      if (el.style.display === 'none' || el.getBoundingClientRect().width <= 1) return null;
      const img = el.querySelector('img.fpage-img');
      return {
        index,
        slot: rect(el.getBoundingClientRect()),
        image: img ? rect(img.getBoundingClientRect()) : null,
      };
    })
    .filter(Boolean);
})()`;

function assertAspect(rect, page, label) {
  const [w, h] = displaySize(page);
  const expected = w / h;
  const actual = rect.width / rect.height;
  const off = Math.abs(actual / expected - 1);
  assert.ok(
    off <= 0.01,
    `${label}: aspect ${actual.toFixed(4)} is ${(off * 100).toFixed(1)}% off ` +
      `expected ${expected.toFixed(4)} (${JSON.stringify(rect)})`,
  );
}

function assertRectsEqual(a, b, label, tolerance = 1) {
  for (const key of ['x', 'y', 'width', 'height']) {
    const delta = Math.abs(a[key] - b[key]);
    assert.ok(
      delta <= tolerance,
      `${label}: ${key} differs by ${delta.toFixed(2)}px ` +
        `(${JSON.stringify(a)} vs ${JSON.stringify(b)})`,
    );
  }
}

/** Assert the bitmap is inside its flipbook slot and centred. */
function assertInsideSlot(slot, image, label) {
  assert.ok(
    image.x >= slot.x - 1 &&
      image.y >= slot.y - 1 &&
      image.x + image.width <= slot.x + slot.width + 1 &&
      image.y + image.height <= slot.y + slot.height + 1,
    `${label}: bitmap escapes its slot (${JSON.stringify(image)} vs ${JSON.stringify(slot)})`,
  );
  const centred = {
    x: slot.x + (slot.width - image.width) / 2,
    y: slot.y + (slot.height - image.height) / 2,
    width: image.width,
    height: image.height,
  };
  assertRectsEqual(centred, image, `${label}: bitmap not centred in its slot`, 2);
}

async function click(app, id) {
  const clicked = await app.evaluate(`(() => {
    const el = document.getElementById(${JSON.stringify(id)});
    if (!el || el.disabled) return false;
    el.click();
    return true;
  })()`);
  assert.equal(clicked, true, `#${id} must be clickable`);
}

async function checkSinglePage(app, index, waitExpression) {
  await app.waitFor(waitExpression, 20_000);
  const layout = await app.evaluate(PAGE_LAYOUT);
  assert.ok(layout.image && layout.textLayer, `page ${index + 1}: image/text layer missing`);
  assertAspect(layout.image, PAGES[index], `page ${index + 1} image`);
  assertRectsEqual(layout.wrap, layout.image, `page ${index + 1} frame vs image`);
  assertRectsEqual(layout.textLayer, layout.image, `page ${index + 1} text layer vs image`);
}

test('mixed-size pages keep frame, bitmap and text layer per page', { skip }, async (t) => {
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
  // The PDF must exist before launch: the command line is the suite's
  // stand-in for the native picker.
  const pdfPath = writePdf(path.join(dataDir, 'mixed-sizes.pdf'), PAGES);
  app = await launchApp({ dataDir, args: [pdfPath] });
  await waitForReader(app, 'mixed-sizes.pdf');

  // Fit-page mode: each page fills its own frame at its own aspect, and the
  // text layer sits exactly on the bitmap.
  for (let i = 0; i < PAGES.length; i++) {
    await checkSinglePage(app, i, PAGE_READY(PAGES[i].lines[0]));
    if (i < PAGES.length - 1) await click(app, 'next');
  }

  // Fit-width recomputes the scale from the current page: the frame is exactly
  // the available width on every page.
  await click(app, 'fit-width');
  await checkSinglePage(app, PAGES.length - 1, FIT_WIDTH_READY(PAGES[PAGES.length - 1].lines[0]));
  await app.evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home' }))`);
  for (let i = 0; i < PAGES.length; i++) {
    await checkSinglePage(app, i, FIT_WIDTH_READY(PAGES[i].lines[0]));
    if (i < PAGES.length - 1) await click(app, 'next');
  }

  // Book view opens at the last spread (page 4 aligns to [3,4]). The flip
  // engine fixes one sheet size for the whole book, so each bitmap must be
  // laid out at its own size (letterboxed) inside its half.
  await click(app, 'view-toggle');
  await app.waitFor(BOOK_READY(PAGES.length, 'PG 3–4'), 20_000);
  await checkBookSpread(app, PAGES.length);
  await click(app, 'prev');
  await app.waitFor(BOOK_READY(PAGES.length, 'PG 1–2'), 20_000);
  await checkBookSpread(app, PAGES.length);

  assert.deepEqual(
    app.logs().filter(isCspViolation),
    [],
    'mixed-size handling must not trigger CSP violations',
  );
});

async function checkBookSpread(app, pageTotal) {
  const layout = await app.evaluate(BOOK_LAYOUT);
  assert.equal(layout.length, 2, 'a spread must show exactly two pages');
  for (const { index, slot, image } of layout) {
    assert.ok(image, `book page ${index + 1}: image missing`);
    assertAspect(image, PAGES[index], `book page ${index + 1} image`);
    assertInsideSlot(slot, image, `book page ${index + 1}`);
    if (
      PAGES[index].width === PAGES[0].width &&
      PAGES[index].height === PAGES[0].height &&
      !PAGES[index].rotate
    ) {
      // Reference-sized pages keep filling their slot exactly as before.
      assertRectsEqual(slot, image, `book page ${index + 1} reference page fills its slot`);
    }
  }
}
