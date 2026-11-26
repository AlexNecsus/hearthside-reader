const puppeteer = require("puppeteer");
const URL = "file:///C:/Users/Ameen/pdf-exp-enchancer/mockup/index.html";
const OUT = "C:/tmp/flip-test/shots";
const sleep = ms => new Promise(r => setTimeout(r, ms));
(async () => {
  const browser = await puppeteer.launch({ headless: "new", args: ["--window-size=1500,1000"] });
  const page = await browser.newPage();
  await page.setViewport({ width: 1500, height: 1000 });
  page.on("pageerror", e => console.log("PAGEERROR:", e.message));
  await page.evaluateOnNewDocument(() => localStorage.clear());
  await page.goto(URL, { waitUntil: "networkidle0", timeout: 60000 });
  await sleep(600);
  await page.click(".book");
  await sleep(1000);
  const zoom = () => page.evaluate(() => document.querySelector("#zoomind").textContent);
  const pg = () => page.evaluate(() => document.querySelector("#pageind").textContent);

  // 1) fit toggle
  await page.click("#btn-fit"); await sleep(400);
  console.log("fit on:", await zoom());
  await page.click("#btn-fit"); await sleep(400);
  console.log("fit off:", await zoom());

  // 2) one-page mode
  await page.click("#btn-mode"); await sleep(700);
  console.log("single mode page:", await pg());
  await page.screenshot({ path: OUT + "/m1-single-rest.png" });
  // backward drag in single mode
  const rect = await page.evaluate(() => {
    const r = document.querySelector("#flipbook").getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  });
  console.log("single host:", JSON.stringify(rect));
  await page.mouse.move(rect.left + 15, rect.top + rect.height - 15);
  await page.mouse.down();
  await page.mouse.move(rect.left + rect.width * 0.5, rect.top + rect.height * 0.6, { steps: 8 });
  await page.screenshot({ path: OUT + "/m2-single-back-mid.png" });
  await page.mouse.move(rect.left + rect.width + 80, rect.top + rect.height * 0.5, { steps: 6 });
  await page.mouse.up(); await sleep(1000);
  console.log("after back drag:", await pg());
  await page.screenshot({ path: OUT + "/m3-single-back-after.png" });
  // back to spread
  await page.click("#btn-mode"); await sleep(700);

  // 3) bookmark jump animation: bookmark page 1, jump far, click card
  await page.click("#btn-bookmark"); await sleep(300);
  await page.click("#btn-next50"); await sleep(400);
  console.log("after jump50:", await pg());
  await page.click("#btn-drawer"); await sleep(400);
  await page.click(".bmcard");  // animated riffle back to bookmark
  await sleep(450);
  await page.screenshot({ path: OUT + "/m4-riffle-mid.png" });
  await sleep(2500);
  console.log("after riffle:", await pg());
  await page.screenshot({ path: OUT + "/m5-riffle-end.png" });

  // 4) ribbon during flip: current page bookmarked, arrow next
  await page.click("#btn-drawer-x"); await sleep(200);
  await page.keyboard.press("ArrowRight");
  await sleep(300);
  await page.screenshot({ path: OUT + "/m6-flip-noribbon.png" });
  await sleep(900);

  // 5) blank check: two rapid forward flips
  await page.keyboard.press("ArrowRight");
  await sleep(200);
  await page.keyboard.press("ArrowRight");
  await sleep(400);
  await page.screenshot({ path: OUT + "/m7-rapid-second.png" });
  await browser.close();
  console.log("DONE");
})().catch(e => { console.error(e); process.exit(1); });
