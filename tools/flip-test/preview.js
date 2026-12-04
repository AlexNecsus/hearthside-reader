// Screenshots tools/preview-shelf.html (which uses the real src/styles.css)
// so shelf-view changes can be verified without launching the app.
// Usage: node preview.js   → writes shots/preview-shelf-{dark,light}.png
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
  await page.screenshot({ path: path.join(__dirname, 'shots/preview-shelf-dark.png') });
  await page.evaluate(() => (document.documentElement.dataset.theme = 'light'));
  await new Promise((r) => setTimeout(r, 200));
  await page.screenshot({ path: path.join(__dirname, 'shots/preview-shelf-light.png') });
  await browser.close();
  console.log('wrote shots/preview-shelf-{dark,light}.png');
})();
