#!/usr/bin/env node
// Browser tests for web/dist/tjex.html (build it first with `node build.mjs`;
// the tests use its sample data, so not with --release).
//
//   node --test web/test.mjs
//
// Needs Playwright with Chromium: `npm install --no-save playwright` and
// `npx playwright install chromium`, unless they are installed already.

import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const { chromium } = createRequire(import.meta.url)("playwright");
const page_url = pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), "dist", "tjex.html")).href;

let browser;
before(async () => { browser = await chromium.launch(); });
after(async () => { await browser?.close(); });

/** A fresh page showing the sample's table, with the table focused. */
async function open() {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e));
  await page.goto(page_url);
  await page.waitForFunction(() => S.table);
  await page.evaluate(() => toMain());
  await page.waitForFunction(() => document.activeElement === document.getElementById("grid"));
  return { page, errors };
}

/** Wait until no filter runs and no relayout is pending. */
async function settle(page) {
  await page.waitForFunction(() => !S.running && !S.queued);
  await page.evaluate(() => S.engine.post({ op: "output" })); // answered after earlier requests
}

/** What the table shows: filter, orientation, cursor and size on screen. */
const shown = (page) => page.evaluate(() => ({
  filter: S.current, transposed: S.transposed, cursor: S.cursor, size: [S.table.rows, S.table.cols],
}));

async function press(page, key) {
  await page.keyboard.press(key);
  await settle(page);
}

test("reloading (C-g) keeps the orientation and the cursor", async () => {
  const { page, errors } = await open();
  await press(page, "ArrowDown");
  await press(page, "ArrowRight");
  const plain = await shown(page);
  await press(page, "t");
  const transposed = await shown(page);
  assert.equal(transposed.transposed, true);
  assert.deepEqual(transposed.size, [plain.size[1], plain.size[0]]);
  for (let i = 0; i < 3; i++) {
    await press(page, "Control+g");
    assert.deepEqual(await shown(page), transposed, `after C-g number ${i + 1}`);
  }
  await press(page, "t");
  const back = await shown(page);
  assert.equal(back.transposed, false);
  await press(page, "Control+g");
  assert.deepEqual(await shown(page), back);
  assert.deepEqual(errors, []);
  await page.close();
});

test("transposing while the reload runs is kept", async () => {
  const { page, errors } = await open();
  await press(page, "ArrowDown");
  const plain = await shown(page);
  await page.evaluate(() => { schedule(true); toggleTranspose(); });
  await settle(page);
  assert.deepEqual(await shown(page), {
    filter: plain.filter, transposed: true,
    cursor: { r: plain.cursor.c, c: plain.cursor.r }, size: [plain.size[1], plain.size[0]],
  });
  assert.deepEqual(errors, []);
  await page.close();
});

test("each filter keeps its own orientation and cursor", async () => {
  const { page, errors } = await open();
  await press(page, "ArrowDown");
  await press(page, "t");
  const first = await shown(page);
  await page.evaluate(() => setPrompt("[.[]?] | .[:1]"));
  await settle(page);
  const other = await shown(page);
  assert.equal(other.filter, "[.[]?] | .[:1]");
  assert.equal(other.transposed, false);
  assert.deepEqual(other.cursor, { r: 0, c: 0 });
  await page.evaluate((f) => setPrompt(f), first.filter);
  await settle(page);
  assert.deepEqual(await shown(page), first);
  assert.deepEqual(errors, []);
  await page.close();
});
