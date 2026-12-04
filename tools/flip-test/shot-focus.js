// Verifies :focus-visible outlines (M5 a11y) against tools/preview-shelf.html.
// Real Tab presses so the browser applies :focus-visible, then screenshots.
// Usage: node shot-focus.js   → writes shots/focus-{btn-dark,book-dark,book-light}.png
const puppeteer = require('puppeteer');
const path = require('path');
const fs = require('fs');

(async () => {
  fs.mkdirSync(path.join(__dirname, 'shots'), { recursive: true });
  const browser = await puppeteer.launch();
  const page = await browser.newPage();
  await page.setViewport({ width: 1100, height: 760, deviceScaleFactor: 1 });
  const url = 'file://' + path.resolve(__dirname, '../preview-shelf.html').replace(/\\/g, '/');
  await page.goto(url, { waitUntil: 'networkidle0' });
  await new Promise((r) => setTimeout(r, 400));

  // First focusable control (logo is disabled on the shelf) — a toolbar .btn.
  await page.keyboard.press('Tab');
  const first = await page.evaluate(() => document.activeElement?.className ?? 'none');
  await page.screenshot({ path: path.join(__dirname, 'shots/focus-btn-dark.png') });

  // Tab until a shelf book has focus.
  let focused = '';
  for (let i = 0; i < 12; i++) {
    await page.keyboard.press('Tab');
    focused = await page.evaluate(() => document.activeElement?.className ?? 'none');
    if (/\bbook\b/.test(focused)) break;
  }
  await page.screenshot({ path: path.join(__dirname, 'shots/focus-book-dark.png') });

  await page.evaluate(() => (document.documentElement.dataset.theme = 'light'));
  await new Promise((r) => setTimeout(r, 200));
  await page.screenshot({ path: path.join(__dirname, 'shots/focus-book-light.png') });

  await browser.close();
  console.log('first tab:', first, '| book shot focused:', focused);
  console.log('wrote shots/focus-{btn-dark,book-dark,book-light}.png');
})();
