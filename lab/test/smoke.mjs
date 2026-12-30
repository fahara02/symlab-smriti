// A smoke test of the built site in a headless browser: the engine starts, a keepsake gets its
// receipt, a file deleted by hand is noticed and put back, a flood is survived, and the page
// throws nothing. Screenshots go to $SHOT_DIR (default lab/test/out).
//
//   node site/build.mjs && node lab/test/smoke.mjs

import { createReadStream, existsSync, mkdirSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

import { chromium } from "playwright";

const root = fileURLToPath(new URL("../../site/_site/", import.meta.url));
const shots = process.env.SHOT_DIR ?? fileURLToPath(new URL("./out/", import.meta.url));
const TYPES = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".wasm": "application/wasm",
  ".woff2": "font/woff2",
  ".png": "image/png",
};

function serve() {
  const server = createServer((request, response) => {
    const path = normalize(decodeURIComponent(new URL(request.url, "http://x").pathname)).replace(/^([/\\])+/, "");
    let file = join(root, path);
    if (existsSync(file) && statSync(file).isDirectory()) file = join(file, "index.html");
    if (!file.startsWith(root) || !existsSync(file)) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" });
    createReadStream(file).pipe(response);
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done(server)));
}

const failures = [];
function check(ok, what) {
  console.log(`${ok ? "ok  " : "FAIL"}  ${what}`);
  if (!ok) failures.push(what);
}

async function main() {
  mkdirSync(shots, { recursive: true });
  const server = await serve();
  const url = `http://127.0.0.1:${server.address().port}/`;
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1440, height: 1000 } });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => message.type() === "error" && errors.push(message.text()));

  await page.goto(url);
  await page.waitForSelector('body[data-ready="true"]', { timeout: 20_000 });
  check(true, "the engine started in the page");
  check((await page.locator(".tok").count()) === 24, "24 copy slots are drawn, six keepsakes on four places");

  // A keepsake is handed over in held time: the safe write runs at the speed of the clock.
  await page.click('.keepsake[data-n="1"]');
  await page.click('.keepsake[data-n="3"]');
  await page.waitForSelector(".slip", { timeout: 20_000 });
  check(true, "a receipt printed");
  check((await page.textContent(".slip")).includes("journal on 2 places"), "the receipt names the journal");

  // Let a month pass: the archive makes its three counted copies.
  await page.click("#play");
  await page.waitForTimeout(2_000);
  await page.click("#play");
  await page.waitForSelector('.keepsake[data-n="1"][data-tone="kept"]', { timeout: 20_000 });
  check(true, "the wedding photograph is kept on three disks");
  await page.screenshot({ path: join(shots, "fifty-winters-kept.png") });

  // A tidy cousin deletes a copy by hand: the archive does not know yet.
  await page.click('[data-card="cousin"]');
  const victim = page.locator('.tok[data-n="1"][data-truth="whole"]').first();
  const where = await victim.getAttribute("data-place");
  await victim.click();
  const token = page.locator(`.tok[data-n="1"][data-place="${where}"]`);
  check((await token.getAttribute("data-unnoticed")) === "true", "the deleted copy is shown as not noticed yet");
  await page.screenshot({ path: join(shots, "fifty-winters-unnoticed.png") });

  // Time passes; the archive's check finds it missing and writes it again.
  await page.click("#play");
  await page.waitForFunction(
    (place) => document.querySelector(`.tok[data-n="1"][data-place="${place}"]`).dataset.truth === "whole",
    where,
    { timeout: 30_000 },
  );
  check(true, "the deleted copy was noticed and put back");
  check((await page.textContent("#feed")).includes("Noticed:"), "the feed says it noticed");
  check(Number(await page.textContent("#noticed")) >= 1, "the ledger counts what it noticed");

  // Flood the house: the copies across town carry everything.
  await page.click('[data-card="flood"]');
  await page.click('.hit[data-place="2"]', { force: true });
  await page.waitForTimeout(600);
  check(await page.locator('.flood[data-flood="0"].on').count() === 1, "the house is under water");
  await page.screenshot({ path: join(shots, "fifty-winters-flood.png") });
  await page.waitForFunction(
    () => document.querySelector('.tok[data-n="1"][data-place="2"]').dataset.truth === "whole",
    null,
    { timeout: 40_000 },
  );
  check(true, "after the flood the box was refitted and filled from Gran's drawer disk");
  await page.click("#play");
  check((await page.locator('.keepsake[data-tone="lost"]').count()) === 0, "nothing kept was lost");
  await page.screenshot({ path: join(shots, "fifty-winters.png") });

  // The phone layout.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(400);
  await page.screenshot({ path: join(shots, "fifty-winters-phone.png"), fullPage: false });
  await page.locator(".scene-wrap").scrollIntoViewIfNeeded();
  await page.screenshot({ path: join(shots, "fifty-winters-phone-scene.png"), fullPage: false });
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  check(overflow <= 1, `no sideways scrolling on a phone (overflow ${overflow}px)`);

  // The documents sit behind the lab, with their badges.
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${url}docs/index.html`);
  const html = await page.content();
  check(!html.includes("undefined"), "the documents' home page has no 'undefined'");
  check((await page.locator('img[alt="crates.io"]').count()) === 1, "the badges are images");
  await page.screenshot({ path: join(shots, "docs-home.png") });

  check(errors.length === 0, `no errors in the page${errors.length ? `: ${errors.join(" | ")}` : ""}`);
  await browser.close();
  server.close();
  console.log(failures.length ? `${failures.length} failed` : "all passed");
  process.exitCode = failures.length ? 1 : 0;
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
