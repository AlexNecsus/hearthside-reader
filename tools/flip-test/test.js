const puppeteer = require("puppeteer");

const URL = "file:///C:/Users/Ameen/pdf-exp-enchancer/mockup/index.html";
const OUT = __dirname + "/shots";
const sleep = ms => new Promise(r => setTimeout(r, ms));

(async () => {
  const fs = require("fs");
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await puppeteer.launch({ headless: "new", args: ["--window-size=1440,1000"] });
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 1000 });
  await page.evaluateOnNewDocument(() => localStorage.clear());
  await page.goto(URL, { waitUntil: "networkidle0", timeout: 60000 });
  await sleep(600);

  // open the reader
  await page.click(".book");
  await sleep(900);

  const rect = await page.evaluate(() => {
    const r = document.querySelector("#flipbook").getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  });
  console.log("flipbook rect:", JSON.stringify(rect));

  const orientation = await page.evaluate(() => {
    const w = document.querySelector(".stf__wrapper");
    if (!w) return "NO WRAPPER";
    const r = w.getBoundingClientRect();
    return JSON.stringify({ wrapperLeft: r.left, wrapperWidth: r.width });
  });
  console.log("wrapper:", orientation);

  await page.screenshot({ path: OUT + "/01-rest.png" });

  const cx = rect.left, cy = rect.top, W = rect.width, H = rect.height;

  // --- drag from TOP-LEFT corner toward right (backward flip) ---
  await page.mouse.move(cx + 12, cy + 12);
  await page.mouse.down();
  await page.mouse.move(cx + W * 0.3, cy + H * 0.2, { steps: 8 });
  await page.screenshot({ path: OUT + "/02-drag-left-mid.png" });
  await page.mouse.move(cx + W * 0.7, cy + H * 0.4, { steps: 8 });
  await page.screenshot({ path: OUT + "/03-drag-left-far.png" });
  await page.mouse.up();
  await sleep(900);
  await page.screenshot({ path: OUT + "/04-after-left.png" });

  // --- drag from BOTTOM-RIGHT corner toward left (forward flip) ---
  await page.mouse.move(cx + W - 12, cy + H - 12);
  await page.mouse.down();
  await page.mouse.move(cx + W * 0.6, cy + H * 0.8, { steps: 8 });
  await page.screenshot({ path: OUT + "/05-drag-right-mid.png" });
  await page.mouse.move(cx + W * 0.2, cy + H * 0.5, { steps: 8 });
  await page.screenshot({ path: OUT + "/06-drag-right-far.png" });
  await page.mouse.move(cx - 60, cy + H * 0.45, { steps: 8 });   // past the spine
  await page.mouse.up();
  await sleep(1100);
  await page.screenshot({ path: OUT + "/07-after-right.png" });

  // --- arrow key flip (auto-play) ---
  await page.keyboard.press("ArrowRight");
  await sleep(350);
  await page.screenshot({ path: OUT + "/08-arrow-mid.png" });
  await sleep(700);
  await page.screenshot({ path: OUT + "/09-arrow-end.png" });

  // --- bookmark ribbon overlay ---
  await page.click("#btn-bookmark");
  await sleep(500);
  await page.screenshot({ path: OUT + "/10-ribbon.png" });

  await browser.close();
  console.log("DONE");
})().catch(e => { console.error(e); process.exit(1); });
