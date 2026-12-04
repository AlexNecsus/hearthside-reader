// Screenshots the mockup's shelf view for direct comparison with the app.
// Usage: node shot-mockup.js → shots/mockup-shelf.png
const puppeteer = require('puppeteer');
const path = require('path');
const fs = require('fs');

(async () => {
  fs.mkdirSync(path.join(__dirname, 'shots'), { recursive: true });
  const browser = await puppeteer.launch();
  const page = await browser.newPage();
  await page.setViewport({ width: 1100, height: 760, deviceScaleFactor: 1 });
  const url = 'file://' + path.resolve(__dirname, '../../mockup/index.html').replace(/\\/g, '/');
  await page.goto(url, { waitUntil: 'networkidle0' });
  await new Promise((r) => setTimeout(r, 600));
  await page.screenshot({ path: path.join(__dirname, 'shots/mockup-shelf.png') });
  await browser.close();
  console.log('wrote shots/mockup-shelf.png');
})();
