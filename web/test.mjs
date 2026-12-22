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

/** The table's scroll position on screen, and whether the cursor is fully visible. */
const scroll = (page) => page.evaluate(() => {
  const g = document.getElementById("grid");
  return { y: g.scrollTop, x: g.scrollLeft, free: tableState().free };
});

/** Replace the input by an array of `rows` objects with `cols` columns, and focus its table. */
async function openWide(rows, cols) {
  const { page, errors } = await open();
  await page.evaluate(async ([rows, cols]) => {
    const row = Object.fromEntries(Array.from({ length: cols }, (_, c) => ["c" + String(c).padStart(3, "0"), "x".repeat(12)]));
    S.files = [{ name: "wide", text: JSON.stringify(Array(rows).fill(row)) }];
    await setInput(S.files, "wide");
    setPrompt(".");
  }, [rows, cols]);
  await settle(page);
  await page.evaluate(() => toMain());
  return { page, errors };
}

/** Select a cell (the keys would take long) and scroll as they do. */
const select = (page, r, c) => page.evaluate(([r, c]) => moveCursor(0, 0, { r, c }), [r, c]);

const near = (actual, expected, message) =>
  assert.ok(Math.abs(actual - expected) <= 1, `${message}: ${actual} instead of ${expected}`);

test("every function in the hotkey list has a handler", async () => {
  const { page, errors } = await open();
  const missing = await page.evaluate(async () => {
    const missing = [];
    for (const { panel, functions } of S.editor.call({ op: "hotkeys" })) {
      for (const { name } of functions) {
        if (TERMINAL_ONLY.has(name)) continue;
        // An editor of its own, as undo, kill_line etc. are run right away.
        const res = (await Editor.create(S.module)).call({ op: "call", panel, name });
        const ok = !res.unhandled
          && (!res.table || TABLE_ACTIONS[res.table])
          && (!res.raw_view || RAW_ACTIONS[res.raw_view])
          && (!res.global || GLOBAL_ACTIONS[res.global]);
        if (!ok) missing.push(`${panel}.${name}`);
      }
    }
    return missing;
  });
  assert.deepEqual(missing, []);
  assert.deepEqual(errors, []);
  await page.close();
});

test("C-l and M-l recenter the table", async () => {
  const { page, errors } = await openWide(300, 60);
  await select(page, 150, 30);
  const m = await page.evaluate(() => {
    const g = document.getElementById("grid"), { x, w, visible } = cursorColumn();
    return { rows: pageRows(), height: g.clientHeight, x, w, visible };
  });
  const middle = (150 - Math.floor(m.rows / 2)) * 20;
  for (const y of [middle, 150 * 20, 152 * 20 - m.height, middle]) {
    await press(page, "Control+l");
    near((await scroll(page)).y, y, "C-l");
    assert.equal((await scroll(page)).free, false);
  }
  const center = m.x + (m.w - m.visible) / 2;
  for (const x of [center, m.x, m.x + m.w - m.visible, center]) {
    await press(page, "Alt+l");
    near((await scroll(page)).x, x, "M-l");
    assert.equal((await scroll(page)).free, false);
  }
  // Every other key starts the cycle over, bound or not; so does the mouse.
  const restarts = {
    "M-l": () => press(page, "Alt+l"), h: () => press(page, "h"), F9: () => press(page, "F9"),
    wheel: async () => {
      const { y } = await scroll(page);
      await page.mouse.move(200, 200);
      await page.mouse.wheel(0, 40); // does not wait for the page to scroll
      await page.waitForFunction((y) => Math.abs(document.getElementById("grid").scrollTop - y) <= 1, y + 40);
      await settle(page);
    },
  };
  for (const [name, restart] of Object.entries(restarts)) {
    await press(page, "Control+l");
    await restart();
    await press(page, "Control+l");
    near((await scroll(page)).y, middle, `C-l after ${name}`);
    await press(page, "Control+l");
    near((await scroll(page)).y, 150 * 20, `second C-l after ${name}`);
    await press(page, "F9");
  }
  assert.deepEqual((await shown(page)).cursor, { r: 150, c: 30 });
  // Also from the hotkey list.
  for (const y of [middle, 150 * 20]) {
    await page.evaluate(() => runFunction("table", "recenter"));
    near((await scroll(page)).y, y, "recenter from the list");
  }
  assert.deepEqual(errors, []);
  await page.close();
});

test("C-l recenters the raw view", async () => {
  const { page, errors } = await openWide(300, 5);
  await press(page, "Tab");
  await page.evaluate(() => { S.raw.cursor = 500; drawRaw(); });
  const height = await page.evaluate(() => rawHeight());
  const raw = () => page.evaluate(() => [S.raw.cursor, S.raw.y]);
  const middle = 500 - Math.floor(height / 2);
  for (const y of [middle, 500, 500 - height + 1, middle]) {
    await press(page, "Control+l");
    assert.deepEqual(await raw(), [500, y]);
  }
  await press(page, "ArrowDown");
  await press(page, "Control+l");
  assert.deepEqual(await raw(), [501, middle + 1]);
  assert.deepEqual(errors, []);
  await page.close();
});

test("copying a cell gives the same text as the terminal", async () => {
  const { page, errors } = await open();
  await page.evaluate(() => {
    navigator.clipboard.writeText = async (text) => { window.copied = text; };
  });
  const copyOf = async (filter) => {
    await page.evaluate((f) => setPrompt(f), filter);
    await settle(page);
    await page.evaluate(() => { window.copied = undefined; });
    await select(page, 0, 1);
    await page.evaluate(() => toMain());
    await page.keyboard.press("w");
    await page.waitForFunction(() => window.copied !== undefined);
    return page.evaluate(() => window.copied);
  };
  assert.equal(await copyOf("[.meta | {checksum}]"), "18446744073709551615");
  assert.equal(await copyOf(".orders | map({customer})"), "Ada");
  assert.equal(await copyOf("[{a: .orders[0].items[0].dims}]"), '{"len": 60, "w": 40}');
  assert.deepEqual(errors, []);
  await page.close();
});

test("copying a missing cell gives null, or an error if there is nothing to index", async () => {
  const { page, errors } = await open();
  await page.evaluate(() => {
    navigator.clipboard.writeText = async (text) => { window.copied = text; };
    setPrompt('[{a: 1, b: 2}, {a: 3}, 5]');
  });
  await settle(page);
  /** Copy the cell in column `b` of a row: what was copied and the status line. */
  const copyB = async (r) => {
    await page.evaluate(() => { window.copied = undefined; setStatus(""); });
    const c = await page.evaluate(() => S.table.col_headers.findIndex((h) => h.map(([t]) => t).join("") === "b"));
    await select(page, r, c);
    await page.evaluate(() => toMain());
    await page.keyboard.press("w");
    await page.waitForFunction(() => document.getElementById("status").textContent !== "", null, { timeout: 5000 });
    return page.evaluate(() => [window.copied, document.getElementById("status").textContent]);
  };
  assert.deepEqual(await copyB(0), ["2", "Copied."]);
  assert.deepEqual(await copyB(1), ["null", "Copied."]);
  assert.deepEqual(await copyB(2), [undefined, 'Cannot index number with string "b"']);
  assert.deepEqual(errors, []);
  await page.close();
});

test("+ and - keep showing cells in full width", async () => {
  const { page, errors } = await open();
  const width = () => page.evaluate(() => view().max_cell_width);
  const initial = await width();
  await press(page, "l");
  assert.equal(await width(), null);
  for (const key of ["+", "+", "-"]) {
    await press(page, key);
    assert.equal(await width(), null, `after ${key}`);
  }
  await press(page, "l");
  assert.equal(await width(), initial + 1);
  assert.deepEqual(errors, []);
  await page.close();
});

test("each filter keeps its scroll position", async () => {
  const { page, errors } = await openWide(300, 60);
  const run = async (f) => { await page.evaluate((f) => setPrompt(f), f); await settle(page); };
  await select(page, 150, 30);
  await press(page, "Control+l");
  await press(page, "Alt+l");
  const first = await scroll(page);
  assert.ok(first.y > 0 && first.x > 0);
  await press(page, "Control+g");
  assert.deepEqual(await scroll(page), first);
  await run(".[:200]");
  assert.deepEqual(await scroll(page), { y: 0, x: 0, free: false });
  await run(".");
  assert.deepEqual(await scroll(page), first);

  // Also with the cursor scrolled off the screen.
  await page.evaluate(() => { document.getElementById("grid").scrollTop = 1000; });
  const free = await scroll(page);
  assert.deepEqual(free, { ...first, y: 1000, free: true });
  await press(page, "Control+g");
  assert.deepEqual(await scroll(page), free);
  await run(".[:200]");
  await run(".");
  assert.deepEqual(await scroll(page), free);
  assert.deepEqual((await shown(page)).cursor, { r: 150, c: 30 });
  assert.deepEqual(errors, []);
  await page.close();
});

test("table actions keep the scroll position like the terminal", async () => {
  const { page, errors } = await openWide(300, 60);
  /** Recenter the cell, run an action and return the scroll position before and after. */
  const after = async (r, c, key) => {
    await select(page, r, c);
    await press(page, "Control+l");
    await press(page, "Alt+l");
    const before = await scroll(page);
    assert.ok(before.y > 0 && before.x > 0);
    await press(page, key);
    await settle(page);
    const now = { before, after: await scroll(page), ...(await shown(page)) };
    await press(page, "Escape");
    assert.deepEqual(await scroll(page), before, `undo of ${key}`);
    return now;
  };
  const same = (a, b, message) => { near(a.y, b.y, message); near(a.x, b.x, message); };

  let s = await after(150, 30, "k"); // delete_col: everything
  same(s.after, s.before, "k");
  assert.deepEqual(s.cursor, { r: 150, c: 30 });
  s = await after(150, 30, "s"); // sort_by_col: the column
  same(s.after, { y: 0, x: s.before.x }, "s");
  assert.deepEqual(s.cursor, { r: 0, c: 30 });
  s = await after(150, 30, "m"); // select_col: the row
  same(s.after, { y: s.before.y, x: 0 }, "m");
  assert.deepEqual(s.cursor, { r: 150, c: 0 });

  // Transposed on screen, the data's rows are columns.
  await press(page, "t");
  s = await after(40, 150, "s");
  same(s.after, { y: s.before.y, x: 0 }, "s transposed");
  assert.deepEqual([s.cursor, s.transposed], [{ r: 40, c: 0 }, true]);
  s = await after(40, 150, "m");
  same(s.after, { y: 0, x: s.before.x }, "m transposed");
  assert.deepEqual([s.cursor, s.transposed], [{ r: 0, c: 150 }, true]);
  assert.deepEqual(errors, []);
  await page.close();
});
