// Cropped pages: when the CropBox does not start at the MediaBox origin,
// text extraction must normalise glyph boxes to the crop origin before the
// frontend rotates them. Otherwise the invisible text layer (selection) and
// highlights are displaced from the rendered glyphs.
//
// Each generated page draws a solid black marker rectangle at a known
// content-space position with the text line inside it. The text layer's
// bounding box is sampled against the bitmap: an aligned layer sits on black,
// a displaced one sits on white.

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

// MediaBox 612×792; CropBox starts at (60, 90), so the visible page is
// 492×612 and every glyph box arrives offset by the crop origin.
const MEDIA = { width: 612, height: 792 };
const CROP_BOX = [60, 90, 552, 702];
const CROP_W = CROP_BOX[2] - CROP_BOX[0];
const CROP_H = CROP_BOX[3] - CROP_BOX[1];
const BOX = { x: 160, y: 300, width: 200, height: 40 };
const FONT_SIZE = 24;

function cropContent(label) {
  return (
    `0 g ${BOX.x} ${BOX.y} ${BOX.width} ${BOX.height} re f ` +
    `BT /F1 ${FONT_SIZE} Tf ${BOX.x + 8} ${BOX.y + 12} Td (${label}) Tj ET`
  );
}

const PAGES = [
  { ...MEDIA, cropBox: CROP_BOX, content: cropContent('CROP R0') },
  { ...MEDIA, cropBox: CROP_BOX, rotate: 90, content: cropContent('CROP R90') },
  { ...MEDIA, cropBox: CROP_BOX, rotate: 270, content: cropContent('CROP R270') },
];

/** Displayed (post-/Rotate) size of a page spec. */
function displaySize(page) {
  const swap = page.rotate === 90 || page.rotate === 270;
  return [swap ? CROP_H : CROP_W, swap ? CROP_W : CROP_H];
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

// Sample the page bitmap under a DOM rect (the text span or a highlight).
// Coordinates map by the ratio between the image's rendered and natural
// size, so page rotation and zoom are already baked in.
function sampleUnderExpression(selector) {
  return `(async () => {
    const image = document.getElementById('page-img');
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!image?.naturalWidth || !el) return null;
    const ir = image.getBoundingClientRect();
    const tr = el.getBoundingClientRect();
    const sx = image.naturalWidth / ir.width;
    const sy = image.naturalHeight / ir.height;
    const inset = 3; // ignore AABB edges and antialiasing
    const x = Math.max(0, Math.round((tr.left + inset - ir.left) * sx));
    const y = Math.max(0, Math.round((tr.top + inset - ir.top) * sy));
    const w = Math.min(image.naturalWidth - x, Math.round((tr.width - 2 * inset) * sx));
    const h = Math.min(image.naturalHeight - y, Math.round((tr.height - 2 * inset) * sy));
    if (w <= 0 || h <= 0) return { darkFraction: 0, total: 0 };
    const canvas = document.createElement('canvas');
    canvas.width = image.naturalWidth;
    canvas.height = image.naturalHeight;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(image, 0, 0);
    const data = ctx.getImageData(x, y, w, h).data;
    let dark = 0;
    let total = 0;
    for (let i = 0; i < data.length; i += 4) {
      total++;
      const lum = 0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2];
      if (lum < 96) dark++;
    }
    return { darkFraction: total ? dark / total : 0, total, x, y, w, h };
  })()`;
}

const LAYER_RECT = `(() => {
  const rect = (r) => ({ x: r.x, y: r.y, width: r.width, height: r.height });
  const image = document.getElementById('page-img').getBoundingClientRect();
  const layer = document.querySelector('.text-layer').getBoundingClientRect();
  const span = document.querySelector('.text-layer span').getBoundingClientRect();
  const hl = document.querySelector('.hl-layer .hl')?.getBoundingClientRect();
  return {
    image: rect(image),
    layer: rect(layer),
    span: rect(span),
    highlight: hl ? rect(hl) : null,
  };
})()`;

const SWATCH_CLICK = `(() => {
  const span = document.querySelector('.text-layer span');
  if (!span) return false;
  const range = document.createRange();
  range.selectNodeContents(span);
  const sel = window.getSelection();
  sel.removeAllRanges();
  sel.addRange(range);
  const swatch = document.querySelector('#sel-popup .swatch[data-color="teal"]');
  if (!swatch) return false;
  swatch.click();
  return true;
})()`;

async function click(app, id) {
  const clicked = await app.evaluate(`(() => {
    const el = document.getElementById(${JSON.stringify(id)});
    if (!el || el.disabled) return false;
    el.click();
    return true;
  })()`);
  assert.equal(clicked, true, `#${id} must be clickable`);
}

function assertRectsEqual(a, b, label, tolerance = 2) {
  for (const key of ['x', 'y', 'width', 'height']) {
    const delta = Math.abs(a[key] - b[key]);
    assert.ok(
      delta <= tolerance,
      `${label}: ${key} differs by ${delta.toFixed(2)}px ` +
        `(${JSON.stringify(a)} vs ${JSON.stringify(b)})`,
    );
  }
}

// The highlight quad is the range's line box, a little taller than the
// inline span's own box (font metrics), so compare centres and require the
// highlight to cover the text rather than matching heights exactly.
function assertHighlightOnText(highlight, span, label) {
  const hCx = highlight.x + highlight.width / 2;
  const sCx = span.x + span.width / 2;
  const hCy = highlight.y + highlight.height / 2;
  const sCy = span.y + span.height / 2;
  assert.ok(
    Math.abs(hCx - sCx) <= 2 && Math.abs(hCy - sCy) <= 2,
    `${label}: highlight is off the text (centres ${hCx.toFixed(1)},${hCy.toFixed(1)} ` +
      `vs ${sCx.toFixed(1)},${sCy.toFixed(1)})`,
  );
  const slack = 3;
  assert.ok(
    highlight.x <= span.x + slack &&
      highlight.x + highlight.width >= span.x + span.width - slack &&
      highlight.y <= span.y + slack &&
      highlight.y + highlight.height >= span.y + span.height - slack,
    `${label}: highlight does not cover the text (${JSON.stringify(highlight)} ` +
      `vs ${JSON.stringify(span)})`,
  );
}

test('text and highlights follow an offset CropBox through every rotation', { skip }, async (t) => {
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
  const pdfPath = writePdf(path.join(dataDir, 'crop-origin.pdf'), PAGES);
  app = await launchApp({ dataDir, args: [pdfPath] });
  await waitForReader(app, 'crop-origin.pdf');

  for (let index = 0; index < PAGES.length; index++) {
    const label = ['CROP R0', 'CROP R90', 'CROP R270'][index];
    if (index > 0) await click(app, 'next');
    await app.waitFor(PAGE_READY(label), 20_000);

    // Frame and text layer both take the crop's displayed size.
    const rects = await app.evaluate(LAYER_RECT);
    assertRectsEqual(rects.layer, rects.image, `${label}: layer vs bitmap`, 1);
    const [dispW, dispH] = displaySize(PAGES[index]);
    const aspectOff = Math.abs(rects.image.width / rects.image.height / (dispW / dispH) - 1);
    assert.ok(aspectOff <= 0.01, `${label}: frame aspect is ${(aspectOff * 100).toFixed(1)}% off`);

    // The text box must sit on the black marker in the bitmap. Without the
    // crop-origin shift it is 60 pt right and 90 pt up, over white paper.
    const text = await app.evaluate(sampleUnderExpression('.text-layer span'));
    assert.ok(text && text.total > 50, `${label}: could not sample the text layer`);
    assert.ok(
      text.darkFraction > 0.9,
      `${label}: text layer is not on the rendered glyphs ` +
        `(${(text.darkFraction * 100).toFixed(1)}% dark under the text box)`,
    );

    // A highlight made from a selection of that text must land in the same
    // place: compare its box with the text box and sample the bitmap under it.
    const clicked = await app.evaluate(SWATCH_CLICK);
    assert.equal(clicked, true, `${label}: selection swatch must be available`);
    await app.waitFor(`document.querySelectorAll('.hl-layer .hl').length > 0`, 5000);
    const withHighlight = await app.evaluate(LAYER_RECT);
    assert.ok(withHighlight.highlight, `${label}: highlight element missing`);
    assertHighlightOnText(withHighlight.highlight, withHighlight.span, label);
    const highlight = await app.evaluate(sampleUnderExpression('.hl-layer .hl'));
    assert.ok(
      highlight.darkFraction > 0.9,
      `${label}: highlight is not on the rendered glyphs ` +
        `(${(highlight.darkFraction * 100).toFixed(1)}% dark under the highlight)`,
    );

    await app.evaluate(`window.getSelection().removeAllRanges()`);
  }

  assert.deepEqual(app.logs().filter(isCspViolation), [], 'crop handling must not trigger CSP violations');
});
