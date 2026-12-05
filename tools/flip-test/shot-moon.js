// Verifies the 8 moon-phase renderings against tools/preview-shelf.html
// (which uses the real src/styles.css). Sets data-phase on .moon and
// screenshots the window region for each phase.
// Usage: node shot-moon.js   → writes shots/moon-phase-{0..7}.png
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

  const clip = await page.evaluate(() => {
    const r = document.querySelector('.scene .window').getBoundingClientRect();
    return { x: r.x, y: r.y, width: r.width, height: r.height };
  });
  for (let i = 0; i < 8; i++) {
    await page.evaluate((p) => {
      document.querySelector('.moon').dataset.phase = p;
    }, i);
    await new Promise((r) => setTimeout(r, 60));
    await page.screenshot({ path: path.join(__dirname, `shots/moon-phase-${i}.png`), clip });
  }
  await browser.close();
  console.log('wrote shots/moon-phase-{0..7}.png');
})();
