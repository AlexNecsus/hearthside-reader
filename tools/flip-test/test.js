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
  const rect = await page.evaluate(() => {
    const r = document.querySelector("#flipbook").getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  });
  console.log("book rect:", JSON.stringify(rect));
  await page.screenshot({ path: OUT + "/s1-rest.png" });
  const cx = rect.left, cy = rect.top, W = rect.width, H = rect.height;

  // forward flip: drag from bottom-RIGHT corner leftward
  await page.mouse.move(cx + W - 15, cy + H - 15);
  await page.mouse.down();
  await page.mouse.move(cx + W * 0.55, cy + H * 0.7, { steps: 8 });
  await page.screenshot({ path: OUT + "/s2-fwd-mid.png" });
  await page.mouse.move(cx - 80, cy + H * 0.5, { steps: 8 });
  await page.mouse.up();
  await sleep(1100);
  console.log("after fwd:", await page.evaluate(() => document.querySelector("#pageind").textContent));
  await page.screenshot({ path: OUT + "/s3-fwd-after.png" });

  // backward flip: drag from bottom-LEFT corner rightward
  await page.mouse.move(cx + 15, cy + H - 15);
  await page.mouse.down();
  await page.mouse.move(cx + W * 0.45, cy + H * 0.6, { steps: 8 });
  await page.screenshot({ path: OUT + "/s4-back-mid.png" });
  await page.mouse.move(cx + W + 80, cy + H * 0.5, { steps: 8 });
  await page.mouse.up();
  await sleep(1100);
  console.log("after back:", await page.evaluate(() => document.querySelector("#pageind").textContent));
  await page.screenshot({ path: OUT + "/s5-back-after.png" });

  // arrow flip mid-state
  await page.keyboard.press("ArrowRight");
  await sleep(350);
  await page.screenshot({ path: OUT + "/s6-arrow-mid.png" });
  await sleep(800);
  await page.screenshot({ path: OUT + "/s7-arrow-end.png" });

  await browser.close();
  console.log("DONE");
})().catch(e => { console.error(e); process.exit(1); });
