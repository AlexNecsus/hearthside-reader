// One-page slide transitions between pages of different sizes: the incoming
// slot must start and end fully outside the clip (it is centred explicitly,
// not by auto margins, and is wider or narrower than the page on screen),
// and a zoom/fit/resize during a slide must settle it rather than leave the
// slot at stale size and travel.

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

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// Portrait, landscape, a small portrait, and a portrait page that /Rotate 90
// displays as landscape — every turn in this test changes the page size.
const PAGES = [
  { width: 612, height: 792, lines: ['Slide page 1'] },
  { width: 792, height: 612, lines: ['Slide page 2'] },
  { width: 300, height: 500, lines: ['Slide page 3'] },
  { width: 612, height: 792, rotate: 90, lines: ['Slide page 4'] },
];

// The abort-recovery races are not specific to mixed sizes: a uniform
// document must catch them too, where every slot is the same size.
const UNIFORM_PAGES = [
  { width: 612, height: 792, lines: ['Uniform page 1'] },
  { width: 612, height: 792, lines: ['Uniform page 2'] },
  { width: 612, height: 792, lines: ['Uniform page 3'] },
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

// Everything a settled slide must agree on: the bitmap fills the frame and
// the text layer sits on it, and no slide slot is left showing.
const SETTLED = (label) => `(() => {
  const rect = (el) => (el ? el.getBoundingClientRect() : null);
  const wrap = rect(document.getElementById('page-wrap'));
  const image = rect(document.getElementById('page-img'));
  const layer = rect(document.querySelector('.text-layer'));
  const textLayer = document.querySelector('.text-layer');
  if (
    !wrap || !image || !layer || !textLayer ||
    document.getElementById('page-img')?.naturalWidth === 0 ||
    document.getElementById('text-layer-host')?.hidden !== false ||
    document.getElementById('sp-b')?.hidden !== true ||
    !textLayer.textContent.includes(${JSON.stringify(label)})
  ) return false;
  const near = (a, b) => Math.abs(a - b) <= 1;
  return (
    near(image.x, wrap.x) && near(image.y, wrap.y) &&
    near(image.width, wrap.width) && near(image.height, wrap.height) &&
    near(layer.x, image.x) && near(layer.y, image.y) &&
    near(layer.width, image.width) && near(layer.height, image.height)
  );
})()`;

// Fit-page after a real viewport change: the frame must be exactly the
// scale the new stage implies, proving the resize re-render did happen.
const FIT_SETTLED = (label, w, h) => `(() => {
  const rect = (el) => (el ? el.getBoundingClientRect() : null);
  const wrap = rect(document.getElementById('page-wrap'));
  const image = rect(document.getElementById('page-img'));
  const layer = rect(document.querySelector('.text-layer'));
  const textLayer = document.querySelector('.text-layer');
  if (
    !wrap || !image || !layer || !textLayer ||
    document.getElementById('page-img')?.naturalWidth === 0 ||
    document.getElementById('text-layer-host')?.hidden !== false ||
    document.getElementById('sp-b')?.hidden !== true ||
    !textLayer.textContent.includes(${JSON.stringify(label)})
  ) return false;
  const stage = document.getElementById('stage').getBoundingClientRect();
  const availW = Math.max(stage.width - 96, 50);
  const availH = Math.max(stage.height - 96, 50);
  const scale = Math.min(availW / ${w}, availH / ${h});
  const near = (a, b) => Math.abs(a - b) <= 1;
  return (
    near(image.x, wrap.x) && near(image.y, wrap.y) &&
    near(image.width, wrap.width) && near(image.height, wrap.height) &&
    near(layer.x, image.x) && near(layer.y, image.y) &&
    near(layer.width, image.width) && near(layer.height, image.height) &&
    Math.abs(image.width - ${w} * scale) <= 1 &&
    Math.abs(image.height - ${h} * scale) <= 1
  );
})()`;

// The current page indicator names the page the settled assertions refer to.
const CURRENT_PAGE = `(() => {
  const match = document.getElementById('pg-indicator').textContent.match(/PG (\\d+)/);
  return match ? Number(match[1]) : null;
})()`;

const LAYOUT = `(() => {
  const rect = (r) => r && { x: r.x, y: r.y, width: r.width, height: r.height };
  const next = document.getElementById('sp-b');
  return {
    clip: rect(document.getElementById('spclip').getBoundingClientRect()),
    wrap: rect(document.getElementById('page-wrap').getBoundingClientRect()),
    image: rect(document.getElementById('page-img').getBoundingClientRect()),
    textLayer: rect(document.querySelector('.text-layer')?.getBoundingClientRect()),
    nextHidden: next.hidden,
    nextRect: next.hidden ? null : rect(next.getBoundingClientRect()),
    indicator: document.getElementById('pg-indicator').textContent,
  };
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

/** Wait for a page whose text layer carries `label` to be fully mounted. */
async function waitSettledLabel(app, label) {
  await app.waitFor(SETTLED(label), 20_000);
  return label;
}

/** Wait for the page named by the indicator to be fully mounted. */
async function waitSettled(app, expectedPage) {
  return waitSettledLabel(app, `Slide page ${expectedPage}`);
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

function assertCentred(layout, page, label) {
  assert.ok(layout.image && layout.textLayer, `${label}: image/text layer missing`);
  assertRectsEqual(layout.wrap, layout.image, `${label}: frame vs bitmap`);
  assertRectsEqual(layout.image, layout.textLayer, `${label}: text layer vs bitmap`);
  const wrapCx = layout.wrap.x + layout.wrap.width / 2;
  const wrapCy = layout.wrap.y + layout.wrap.height / 2;
  const imgCx = layout.image.x + layout.image.width / 2;
  const imgCy = layout.image.y + layout.image.height / 2;
  assert.ok(
    Math.abs(wrapCx - imgCx) <= 1 && Math.abs(wrapCy - imgCy) <= 1,
    `${label}: page is not centred in its frame ` +
      `(centre ${imgCx.toFixed(2)},${imgCy.toFixed(2)} vs ${wrapCx.toFixed(2)},${wrapCy.toFixed(2)})`,
  );
  const [w, h] = displaySize(page);
  const off = Math.abs(layout.image.width / layout.image.height / (w / h) - 1);
  assert.ok(off <= 0.01, `${label}: bitmap aspect is ${(off * 100).toFixed(1)}% off`);
}

/**
 * Press on the page and drag `dx` px in the direction of `dir` (negative =
 * previous page: grab the left edge and pull right). Returns the drag start
 * point so the caller can release.
 */
async function dragStart(app, dir, dx) {
  return app.evaluate(`(() => {
    const wrap = document.getElementById('page-wrap');
    const r = wrap.getBoundingClientRect();
    const x = ${dir > 0 ? 'r.right - 20' : 'r.left + 20'};
    const y = r.top + r.height / 2;
    const init = {
      bubbles: true, cancelable: true, pointerId: 1, isPrimary: true,
      clientX: x, clientY: y,
    };
    wrap.dispatchEvent(new PointerEvent('pointerdown', init));
    document.dispatchEvent(
      new PointerEvent('pointermove', { ...init, clientX: x + ${dx} }),
    );
    return { x, y };
  })()`);
}

async function dragEnd(app, point) {
  await app.evaluate(`(() => {
    document.dispatchEvent(
      new PointerEvent('pointerup', {
        bubbles: true, cancelable: true, pointerId: 1, isPrimary: true,
        clientX: ${point.x}, clientY: ${point.y},
      }),
    );
  })()`);
}

/** How much of the incoming slot is inside the clip, in CSS px. */
function visibleInsideClip(slot, clip) {
  if (!slot) return 0;
  const left = Math.max(slot.x, clip.x);
  const right = Math.min(slot.x + slot.width, clip.x + clip.width);
  return Math.max(0, right - left);
}

/**
 * The incoming slot's own layout box must be centred in the clip. offsetLeft
 * ignores transforms, so this reads the resting placement directly; with
 * left:auto + auto margins a wider slot resolves to margin-left 0 instead.
 */
async function assertSlotCentred(app, label) {
  const slot = await app.evaluate(`(() => {
    const slot = document.getElementById('sp-b');
    const clip = document.getElementById('spclip');
    return {
      left: slot.offsetLeft,
      top: slot.offsetTop,
      width: slot.offsetWidth,
      height: slot.offsetHeight,
      clipW: clip.offsetWidth,
      clipH: clip.offsetHeight,
    };
  })()`);
  assert.ok(slot.width > 0 && slot.height > 0, `${label}: incoming slot has no size`);
  const expectedLeft = (slot.clipW - slot.width) / 2;
  const expectedTop = (slot.clipH - slot.height) / 2;
  assert.ok(
    Math.abs(slot.left - expectedLeft) <= 1,
    `${label}: incoming slot is not centred horizontally ` +
      `(offsetLeft ${slot.left}, expected ${expectedLeft.toFixed(1)})`,
  );
  assert.ok(
    Math.abs(slot.top - expectedTop) <= 1,
    `${label}: incoming slot is not centred vertically ` +
      `(offsetTop ${slot.top}, expected ${expectedTop.toFixed(1)})`,
  );
}

test('slides between different page sizes centre the page and hide the slot', { skip }, async (t) => {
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
  const pdfPath = writePdf(path.join(dataDir, 'slide-sizes.pdf'), PAGES);
  app = await launchApp({ dataDir, args: [pdfPath] });

  await waitForReader(app, 'slide-sizes.pdf');
  await waitSettled(app, 1);
  assertCentred(await app.evaluate(LAYOUT), PAGES[0], 'page 1');

  // Committed forward slide, portrait 1 -> landscape 2: the incoming slot is
  // wider than the clip, which auto margins used to left-align.
  await click(app, 'next');
  await waitSettled(app, 2);
  assertCentred(await app.evaluate(LAYOUT), PAGES[1], 'page 2 after forward slide');

  // Committed backward slide, landscape 2 -> portrait 1: the incoming slot
  // is narrower than the clip.
  await click(app, 'prev');
  await waitSettled(app, 1);
  assertCentred(await app.evaluate(LAYOUT), PAGES[0], 'page 1 after backward slide');

  // Get to the small portrait page 3, then drag back towards the much wider
  // landscape page 2 and abort. At the resting pose the incoming slot may
  // only show as much as the pointer itself pulled it in.
  await click(app, 'next');
  await waitSettled(app, 2);
  await click(app, 'next');
  await waitSettled(app, 3);

  const backward = await dragStart(app, -1, 10);
  await assertSlotCentred(app, 'backward drag to a wider page');
  let layout = await app.evaluate(LAYOUT);
  assert.ok(layout.nextRect, 'aborted drag must prepare the incoming slot');
  assert.ok(
    visibleInsideClip(layout.nextRect, layout.clip) <= 12,
    'backward drag towards a wider page left the incoming slot partly ' +
      `visible at rest: ${JSON.stringify(layout.nextRect)} vs clip ${JSON.stringify(layout.clip)}`,
  );
  await dragEnd(app, backward);
  await app.waitFor(`document.getElementById('sp-b').hidden === true`, 5000);
  await waitSettled(app, 3);
  assertCentred(await app.evaluate(LAYOUT), PAGES[2], 'page 3 after aborted drag');

  // Back to landscape page 2, then forward drag towards the narrow portrait
  // page 3: the incoming slot is narrower, and its travel must account for
  // the centring.
  await click(app, 'prev');
  await waitSettled(app, 2);
  const forward = await dragStart(app, 1, -10);
  await assertSlotCentred(app, 'forward drag to a narrower page');
  layout = await app.evaluate(LAYOUT);
  assert.ok(layout.nextRect, 'forward drag must prepare the incoming slot');
  assert.ok(
    visibleInsideClip(layout.nextRect, layout.clip) <= 12,
    'forward drag towards a narrower page left the incoming slot partly ' +
      `visible at rest: ${JSON.stringify(layout.nextRect)} vs clip ${JSON.stringify(layout.clip)}`,
  );
  await dragEnd(app, forward);
  await app.waitFor(`document.getElementById('sp-b').hidden === true`, 5000);
  await waitSettled(app, 2);
  assertCentred(await app.evaluate(LAYOUT), PAGES[1], 'page 2 after aborted drag');

  assert.deepEqual(app.logs().filter(isCspViolation), [], 'slide handling must not trigger CSP violations');
});

test('zoom and resize during a slide settle to a consistent page', { skip }, async (t) => {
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
  const pdfPath = writePdf(path.join(dataDir, 'slide-zoom.pdf'), PAGES);
  app = await launchApp({ dataDir, args: [pdfPath] });

  await waitForReader(app, 'slide-zoom.pdf');
  await waitSettled(app, 1);

  // Start a slide, then zoom in while it is still animating (420 ms). The
  // slide must settle instead of finishing with stale travel and pixels.
  const fitPct = await app.evaluate(`parseFloat(document.getElementById('zoom-pct').textContent)`);
  const zoomed = await app.evaluate(`(() => {
    const next = document.getElementById('next');
    if (!next || next.disabled) return false;
    next.click();
    setTimeout(() => document.getElementById('zoom-in').click(), 100);
    return true;
  })()`);
  assert.equal(zoomed, true, 'next-page button must be available');
  // The zoom cancels the slide; page 1 stays current and re-renders at the
  // new scale (the readout only changes once that render lands).
  await app.waitFor(
    `parseFloat(document.getElementById('zoom-pct').textContent) > ${fitPct + 1}`,
    20_000,
  );
  await waitSettled(app, 1);
  assertCentred(await app.evaluate(LAYOUT), PAGES[0], 'after zoom mid-slide');

  // Back to fit-page, then start another slide and change the viewport only
  // after observing it mid-flight. A probe records the state at the moment
  // the viewport change reaches the page, so the test proves the resize
  // really landed inside the slide rather than racing it.
  await click(app, 'fit-page');
  await app.waitFor(FIT_SETTLED('Slide page 1', 612, 792), 20_000);

  const before = await app.evaluate(`({
    width: window.innerWidth,
    height: window.innerHeight,
  })`);
  const started = await app.evaluate(`(() => {
    window.__resizeProbe = null;
    window.addEventListener('resize', () => {
      window.__resizeProbe = {
        width: window.innerWidth,
        height: window.innerHeight,
        incomingVisible: document.getElementById('sp-b').hidden === false,
        textHidden: document.getElementById('text-layer-host').hidden === true,
      };
    });
    const next = document.getElementById('next');
    if (!next || next.disabled) return { ok: false };
    next.click();
    const current = document.getElementById('sp-a');
    return {
      ok: true,
      incomingVisible: document.getElementById('sp-b').hidden === false,
      outgoingMoved: /translateX\\(-?[\\d.]+px\\)/.test(current.style.transform),
      textHidden: document.getElementById('text-layer-host').hidden,
    };
  })()`);
  assert.equal(started.ok, true, 'next-page button must be available');
  assert.equal(started.incomingVisible, true, 'the incoming slot must be visible before the resize');
  assert.equal(started.outgoingMoved, true, 'the outgoing slot must be moving before the resize');
  assert.equal(started.textHidden, true, 'the text layer must be hidden during the slide');

  await app.cdp.send('Emulation.setDeviceMetricsOverride', {
    width: 900,
    height: 600,
    deviceScaleFactor: 1,
    mobile: false,
  });
  try {
    const probe = await app.waitFor('window.__resizeProbe', 5000);
    assert.equal(
      probe.incomingVisible,
      true,
      'the resize arrived after the slide ended — the slide must be active when the viewport changes',
    );
    assert.equal(probe.textHidden, true, 'the text layer must still be hidden when the resize arrives');
    assert.ok(
      probe.width !== before.width || probe.height !== before.height,
      'the resize probe must observe the new viewport size',
    );
    // The resize cancels the slide; page 1 must re-render at the new fit.
    await app.waitFor(FIT_SETTLED('Slide page 1', 612, 792), 20_000);
    const pageNumber = await app.evaluate(CURRENT_PAGE);
    assert.equal(pageNumber, 1, 'a resize during the slide must settle on the current page');
    assertCentred(await app.evaluate(LAYOUT), PAGES[0], 'after resize mid-slide');
  } finally {
    await app.cdp.send('Emulation.clearDeviceMetricsOverride');
  }

  assert.deepEqual(app.logs().filter(isCspViolation), [], 'slide handling must not trigger CSP violations');
});

test('abort recovery does not corrupt the next gesture or turn', { skip }, async (t) => {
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
  // Uniform pages: these races are not caused by mixed sizes, so a plain
  // document must catch them too. The PDF is on the command line because the
  // app cannot be told a path after launch.
  const pdfPath = writePdf(path.join(dataDir, 'slide-abort.pdf'), UNIFORM_PAGES);
  app = await launchApp({ dataDir, args: [pdfPath] });

  await waitForReader(app, 'slide-abort.pdf');
  await waitSettledLabel(app, 'Uniform page 1');
  await click(app, 'next');
  await waitSettledLabel(app, 'Uniform page 2');
  // Bookmark page 2: a stale abort timeout would make the ribbon reappear
  // mid-gesture, so a visible-at-rest ribbon makes that failure observable.
  // The toggle books the page asynchronously, so wait for the ribbon.
  await click(app, 'bm-toggle');
  await app.waitFor(`document.getElementById('ribbon').hidden === false`, 5000);

  // --- a second drag held past the first abort's timeout ---
  const first = await dragStart(app, -1, 10);
  await dragEnd(app, first); // abort: bounce back + 300 ms restore timeout
  const held = await dragStart(app, -1, 30); // second drag begins at once
  await sleep(450); // well past the old timeout
  const mid = await app.evaluate(`({
    incomingVisible: document.getElementById('sp-b').hidden === false,
    textHidden: document.getElementById('text-layer-host').hidden,
    highlightsHidden: document.getElementById('hl-layer-host').hidden,
    ribbonHidden: document.getElementById('ribbon').hidden,
  })`);
  assert.equal(mid.incomingVisible, true, 'the incoming slot must stay visible while the gesture is held');
  assert.equal(mid.textHidden, true, 'the text layer must stay hidden while the gesture is held');
  assert.equal(mid.highlightsHidden, true, 'the highlight layer must stay hidden while the gesture is held');
  assert.equal(mid.ribbonHidden, true, 'the ribbon must stay hidden while the gesture is held');
  await dragEnd(app, held); // abort the second drag too
  await app.waitFor(`document.getElementById('sp-b').hidden === true`, 5000);
  await waitSettledLabel(app, 'Uniform page 2');
  assertCentred(await app.evaluate(LAYOUT), UNIFORM_PAGES[1], 'page 2 after the held abort');

  // --- a turn started while the abort bounce is still running ---
  // Abort a backward drag, let the bounce advance a frame, then turn back
  // with the keyboard. The current slot is still translated by the abort
  // transition; the turn's travel must be measured from its laid-out box or
  // the outgoing page never clears the clip.
  const travel = await app.evaluate(`(async () => {
    const wrap = document.getElementById('page-wrap');
    const r = wrap.getBoundingClientRect();
    const x = r.left + 20;
    const y = r.top + r.height / 2;
    const init = {
      bubbles: true, cancelable: true, pointerId: 7, isPrimary: true,
      clientX: x, clientY: y,
    };
    wrap.dispatchEvent(new PointerEvent('pointerdown', init));
    document.dispatchEvent(new PointerEvent('pointermove', { ...init, clientX: x + 10 }));
    // let the dragged pose reach the style system, as real pointer events
    // one frame apart do
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    document.dispatchEvent(new PointerEvent('pointerup', { ...init, clientX: x + 10 }));
    // one more frame so the abort's bounce-back is under way
    await new Promise((done) => requestAnimationFrame(done));
    const slot = document.getElementById('sp-a');
    const bounce = new DOMMatrixReadOnly(getComputedStyle(slot).transform).m41;
    document.getElementById('prev').click(); // start the turn mid-bounce
    const clip = document.getElementById('spclip').getBoundingClientRect();
    const match = slot.style.transform.match(/translateX\\((-?[\\d.]+)px\\)/);
    return {
      bounce,
      tx: match ? Number(match[1]) : null,
      clipW: clip.width,
    };
  })()`);
  assert.ok(travel.bounce > 1, 'the abort bounce must still be translating the slot for this check');
  assert.ok(travel.tx !== null, 'the turn must set a translateX target on the current slot');
  assert.ok(
    travel.tx >= travel.clipW,
    `outgoing page travel ${travel.tx.toFixed(1)}px is less than the ` +
      `${travel.clipW.toFixed(1)}px clip; the outgoing page would stay partly visible`,
  );
  await waitSettledLabel(app, 'Uniform page 1');
  assertCentred(await app.evaluate(LAYOUT), UNIFORM_PAGES[0], 'page 1 after the mid-bounce turn');

  assert.deepEqual(app.logs().filter(isCspViolation), [], 'slide handling must not trigger CSP violations');
});

test('a settle during a pending decode applies no stale layout', { skip }, async (t) => {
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
  const pdfPath = writePdf(path.join(dataDir, 'slide-settle-decode.pdf'), PAGES);
  app = await launchApp({ dataDir, args: [pdfPath] });

  await waitForReader(app, 'slide-settle-decode.pdf');
  await waitSettled(app, 1);

  // Hold the next image decode until released, and count text-layer builds.
  // The slide's completion render blocks in decode(), which is the window a
  // settle (zoom here) must invalidate.
  await app.evaluate(`(() => {
    const proto = HTMLImageElement.prototype;
    const realDecode = proto.decode;
    window.__decodeGate = { armed: true, hit: false, release: null };
    proto.decode = function (...args) {
      if (!window.__decodeGate.armed) return realDecode.apply(this, args);
      window.__decodeGate.armed = false;
      window.__decodeGate.hit = true;
      const image = this;
      return new Promise((resolve, reject) => {
        window.__decodeGate.release = () => realDecode.apply(image, args).then(resolve, reject);
      });
    };
    let builds = 0;
    window.__textBuilds = () => builds;
    new MutationObserver((records) => {
      for (const record of records) {
        for (const node of record.addedNodes) {
          if (node.nodeType === 1 && node.classList.contains('text-layer')) builds += 1;
        }
      }
    }).observe(document.getElementById('text-layer-host'), { childList: true });
  })()`);

  await click(app, 'next'); // slide 1 -> 2 (420 ms), then its render decodes
  await app.waitFor('window.__decodeGate.hit === true', 20_000);

  // Zoom while the completion render's decode is pending: the settle starts
  // a fresh request at the new scale, and the first one must not land after.
  await click(app, 'zoom-in');
  await waitSettled(app, 2);
  const snapshot = `(() => {
    const rect = (el) => {
      const r = el.getBoundingClientRect();
      return { x: r.x, y: r.y, width: r.width, height: r.height };
    };
    return {
      builds: window.__textBuilds(),
      wrapWidth: document.getElementById('page-wrap').offsetWidth,
      frame: rect(document.getElementById('page-wrap')),
      image: rect(document.getElementById('page-img')),
      text: rect(document.querySelector('.text-layer')),
    };
  })()`;
  const before = await app.evaluate(snapshot);

  // Release the pending decode; the superseded continuation must bail.
  await app.evaluate('window.__decodeGate.release()');
  await sleep(600);
  const after = await app.evaluate(snapshot);
  assert.equal(after.builds, before.builds, 'the superseded render must not rebuild the text layer');
  assert.deepEqual(after.frame, before.frame, 'the superseded render must not resize the page frame');
  assert.deepEqual(after.image, before.image, 'the superseded render must not move the bitmap');
  assert.deepEqual(after.text, before.text, 'the superseded render must not move the text layer');
  const pageNumber = await app.evaluate(CURRENT_PAGE);
  assert.equal(pageNumber, 2, 'the settled page must stay current');
  assertCentred(await app.evaluate(LAYOUT), PAGES[1], 'page 2 after settling during decode');

  assert.deepEqual(app.logs().filter(isCspViolation), [], 'slide handling must not trigger CSP violations');
});
