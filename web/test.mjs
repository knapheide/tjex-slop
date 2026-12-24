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
import { isDeepStrictEqual } from "node:util";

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
  await page.evaluate(focusTable);
  await page.waitForFunction(() => document.activeElement === document.getElementById("grid"));
  return { page, errors };
}

/** Wait until no filter runs and no relayout is pending. */
async function settle(page) {
  const idle = () => page.waitForFunction(() => !runner.busy && !S.now.table.pending);
  await idle();
  await page.evaluate(() => S.engine.post({ op: "output" })); // answered after earlier requests
  await idle(); // which may have started a filter
}

const focusTable = () => document.getElementById("grid").focus();
/** Set the prompt, which runs its filter. */
const setPrompt = (page, text) => page.evaluate((text) => { session({ op: "prompt_set", text }); }, text);

/** What the table shows: filter, orientation, cursor and size on screen. */
const shown = (page) => page.evaluate(() => ({
  filter: S.engine.table.filter, transposed: S.now.table.view.transposed,
  cursor: { r: S.now.table.cursor.y, c: S.now.table.cursor.x }, size: [S.table.rows, S.table.cols],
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
  await page.evaluate(() => {
    session({ op: "call", panel: "global", name: "reload" });
    session({ op: "call", panel: "table", name: "transpose" });
  });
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
  await setPrompt(page, "[.[]?] | .[:1]");
  await settle(page);
  const other = await shown(page);
  assert.equal(other.filter, "[.[]?] | .[:1]");
  assert.equal(other.transposed, false);
  assert.deepEqual(other.cursor, { r: 0, c: 0 });
  await setPrompt(page, first.filter);
  await settle(page);
  assert.deepEqual(await shown(page), first);
  assert.deepEqual(errors, []);
  await page.close();
});

/** The table's scroll position on screen, and whether the cursor is fully visible. */
const scroll = (page) => page.evaluate(() => {
  const g = document.getElementById("grid");
  return { y: g.scrollTop, x: g.scrollLeft, free: session({ op: "sync" }).table.free };
});

/** Replace the input by an array of `rows` objects with `cols` columns, and focus its table. */
async function openWide(rows, cols) {
  const { page, errors } = await open();
  await page.evaluate(async ([rows, cols]) => {
    const row = Object.fromEntries(Array.from({ length: cols }, (_, c) => ["c" + String(c).padStart(3, "0"), "x".repeat(12)]));
    S.files = [{ name: "wide", text: JSON.stringify(Array(rows).fill(row)) }];
    await setInput(S.files, "wide");
    session({ op: "prompt_set", text: "." });
  }, [rows, cols]);
  await settle(page);
  await page.evaluate(focusTable);
  return { page, errors };
}

/** Select a cell (the keys would take long) and scroll as they do. */
const select = (page, r, c) => page.evaluate(([row, col]) => { session({ op: "select", row, col }); }, [r, c]);

const near = (actual, expected, message) =>
  assert.ok(Math.abs(actual - expected) <= 1, `${message}: ${actual} instead of ${expected}`);

test("the page can do whatever a function in the hotkey list asks for", async () => {
  const { page, errors } = await open();
  const { missing, types } = await page.evaluate(async () => {
    const missing = [], types = new Set();
    const hotkeys = (await Page.create(S.module)).call({ op: "hotkeys" });
    const shape = { view: S.now.table.view, rows: 5, widths: [3, 3, 3] };
    for (const { panel, functions } of hotkeys) {
      for (const { name } of functions) {
        // A session of its own, with some output.
        const p = await Page.create(S.module);
        p.call({ op: "start" });
        p.call({ op: "finished", finished: { filter: "", message: "", table: shape, lines: 9 } });
        for (const { type } of p.call({ op: "call", panel, name }).effects) {
          types.add(type);
          if (!EFFECTS[type]) missing.push(`${panel}.${name}: ${type}`);
        }
      }
    }
    return { missing, types: [...types].sort() };
  });
  assert.deepEqual(missing, []);
  assert.deepEqual(types, [
    "add_to_history", "copy_cell", "copy_output", "copy_raw_view", "copy_text", "enter_line", "help", "layout",
    "quit", "rewrite", "run", "scroll_right",
  ]);
  assert.deepEqual(errors, []);
  await page.close();
});

test("C-l and M-l recenter the table", async () => {
  const { page, errors } = await openWide(300, 60);
  await select(page, 150, 30);
  const m = await page.evaluate(() => {
    const g = document.getElementById("grid");
    return {
      rows: Math.floor(g.clientHeight / RH) - 1, height: g.clientHeight,
      // The cursor's column: its start and width, and the width visible beside the row headers.
      x: (colX[30] - headerW - 1) * CW, w: S.table.widths[31] * CW, visible: g.clientWidth - (headerW + 1) * CW,
    };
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
  await page.evaluate(() => { session({ op: "select_line", line: 500 }); });
  const height = await page.evaluate(() => viewport().raw.y);
  const raw = () => page.evaluate(() => [S.now.raw.cursor, S.now.raw.offset.y]);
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
    await setPrompt(page, filter);
    await settle(page);
    await page.evaluate(() => { window.copied = undefined; });
    await select(page, 0, 1);
    await page.evaluate(focusTable);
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
  });
  await setPrompt(page, "[{a: 1, b: 2}, {a: 3}, 5]");
  await settle(page);
  /** Copy the cell in column `b` of a row: what was copied and the status line. */
  const copyB = async (r) => {
    await page.evaluate(() => { window.copied = undefined; setStatus(""); });
    const c = await page.evaluate(() => S.table.col_headers.findIndex((h) => h.map(([t]) => t).join("") === "b"));
    await select(page, r, c);
    await page.evaluate(focusTable);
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
  const width = () => page.evaluate(() => S.now.table.view.max_cell_width);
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
  const run = async (f) => { await setPrompt(page, f); await settle(page); };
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

// ---------------------------------------------------------------- what the page shows
// These tests only look at the page itself, not at its internal state.

/** What is on screen: text of the cursor cell or line, the prompt, status, position and the focused element. */
const seen = (page) => page.evaluate(() => {
  const text = (id) => document.getElementById(id).textContent;
  const cur = document.querySelector("#stage .cur, #rawlines .cur");
  return {
    cursor: cur && !(cur.closest("#raw")?.hidden) ? cur.textContent : null,
    prompt: (text("ppre") + text("pcur") + text("ppost")).trimEnd(),
    status: text("status"), detail: text("detail"), pos: text("pos").trim(),
    focus: document.activeElement.id, raw: !document.getElementById("raw").hidden,
    headers: [...document.querySelectorAll("#stage .cell[data-c]:not([data-r])")].map((d) => d.textContent),
    column0: [...document.querySelectorAll('#stage .cell[data-r][data-c="1"]')].map((d) => d.textContent),
    bands: document.querySelectorAll("#stage .band").length,
    match: [...document.querySelectorAll("#stage .match, #raw:not([hidden]) .match")].map((d) => d.textContent).join(""),
  };
});

/** Wait until what is on screen has the given properties; fails showing the difference. */
async function see(page, expected, message) {
  let last;
  for (let i = 0; i < 100; i++) {
    const all = await seen(page);
    last = Object.fromEntries(Object.keys(expected).map((k) => [k, all[k]]));
    if (isDeepStrictEqual(last, expected)) return;
    await page.waitForTimeout(30);
  }
  assert.deepEqual(last, expected, message);
}

/** A fresh page with `text` pasted as its input, and the table focused. */
async function openText(text) {
  const { page, errors } = await open();
  await page.click("#paste");
  await page.fill("#pastetext", text);
  await page.click("#pastedlg button[value=ok]");
  await page.waitForFunction(() => document.getElementById("inputname").textContent === "pasted JSON");
  await page.click("#grid", { position: { x: 5, y: 5 } });
  await see(page, { focus: "grid", prompt: "", status: "" });
  return { page, errors };
}

const keys = async (page, ...ks) => { for (const k of ks) await page.keyboard.press(k); };
const SMALL = '[{"a":1,"b":"x","n":{"p":10,"q":[1,2]}},{"a":22,"b":"y"},{"a":255,"b":"z"}]';

test("seen: searching the table", async () => {
  const { page, errors } = await openText(SMALL);
  const url = page.url();
  await keys(page, "Control+s");
  await see(page, { status: "I-search: ", match: "", cursor: "{…}" });
  await keys(page, "2");
  await see(page, { status: "I-search: 2", match: " 22", cursor: " 22" });
  // Row by row, headers included: a row header match moves the cursor along its row.
  await keys(page, "Control+s");
  await see(page, { status: "I-search: 2", match: "2", cursor: "255" });
  await keys(page, "Control+s");
  await see(page, { match: "255", cursor: "255" });
  await keys(page, "Control+s");
  await see(page, { status: "Failing I-search: 2", match: "255" });
  await keys(page, "Control+s");
  await see(page, { status: "Wrapped I-search: 2", match: " 22" });
  // C-g first removes what doesn't match, then goes back to where the search started.
  await keys(page, "x");
  await see(page, { status: "Failing wrapped I-search: 2x", match: " 22" });
  await keys(page, "Control+g");
  await see(page, { status: "Wrapped I-search: 2", match: " 22" });
  await keys(page, "Control+g");
  await see(page, { status: "", match: "", cursor: "{…}" });
  // Typed faster than the worker answers; Enter keeps the cursor at the match.
  await keys(page, "/");
  await page.keyboard.type("Z");
  await see(page, { status: "Failing I-search: Z" });
  await keys(page, "Backspace");
  await page.keyboard.type("z");
  await keys(page, "Enter");
  await see(page, { status: "", match: "", cursor: "z" });
  await keys(page, "Control+r");
  await page.keyboard.type("x");
  await see(page, { status: "I-search backward: x", match: "x", cursor: "x" });
  // Other keys end the search and do what they usually do.
  await keys(page, "ArrowDown");
  await see(page, { status: "", match: "", cursor: "y" });
  assert.equal(page.url(), url, "C-s and C-r neither saved nor reloaded the page");
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: searching the raw view", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "Tab");
  await see(page, { raw: true, cursor: "[" });
  await keys(page, "Control+s");
  await page.keyboard.type("22");
  await see(page, { status: "I-search: 22", match: "22", cursor: '"a": 22,' });
  await keys(page, "Escape");
  await see(page, { status: "", match: "", cursor: "[" });
  await keys(page, "Alt+Shift+>", "Control+r");
  await page.keyboard.type("q");
  await see(page, { status: "I-search backward: q", match: "q" });
  await keys(page, "Enter", "Enter");
  await see(page, { prompt: ".[0].n.q", raw: true });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: moving the cursor", async () => {
  const { page, errors } = await openText(SMALL);
  await see(page, { headers: ["", "a", "b", "n"], column0: ["  1", " 22", "255"] });
  await keys(page, "ArrowRight");
  await see(page, { cursor: "  1" });
  await keys(page, "ArrowDown", "ArrowRight");
  await see(page, { cursor: "y" });
  await keys(page, "Alt+Shift+>");
  await see(page, { cursor: "z" });
  await keys(page, "ArrowDown", "p", "Home", "f");
  await see(page, { cursor: " 22" });
  await keys(page, "Alt+Shift+<", "End", "ArrowRight");
  await see(page, { cursor: "{…}" });
  await keys(page, "ArrowLeft");
  await see(page, { cursor: "x" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: view settings", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "ArrowRight", "ArrowDown", "x");
  await see(page, { cursor: "0x16", column0: [" 0x1", "0x16", "0xff"] });
  await keys(page, "Shift+X");
  await see(page, { cursor: "0x016", column0: ["0x001", "0x016", "0x0ff"] });
  await keys(page, "Shift+X", "h");
  await see(page, { cursor: " 22", bands: 4 });
  await keys(page, "h", "t");
  await see(page, { cursor: "22", bands: 0, headers: ["0", "1", "2"] });
  await keys(page, "ArrowRight");
  await see(page, { cursor: "255" });
  await keys(page, "t");
  await see(page, { cursor: "255", headers: ["", "a", "b", "n"] });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: table actions, undo and redo", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "End", "e");
  await see(page, { prompt: 'map_values(expand("n"))', headers: ["", "a", "b", "n.p", "n.q"], focus: "grid" });
  await keys(page, "Escape");
  await see(page, { prompt: "", headers: ["", "a", "b", "n"], cursor: "{…}" });
  await keys(page, "Alt+Shift+_");
  await see(page, { prompt: 'map_values(expand("n"))' });
  await keys(page, "Escape");
  await see(page, { prompt: "", headers: ["", "a", "b", "n"], cursor: "{…}" });
  await keys(page, "Enter");
  await see(page, { prompt: ".[0].n", headers: ["", "0", "1"] });
  await keys(page, "ArrowDown", "Alt+Enter");
  await see(page, { prompt: ".[0].n.q" });
  await keys(page, "Escape", "Escape");
  await see(page, { prompt: "", headers: ["", "a", "b", "n"], cursor: "{…}" });
  await page.dblclick('#stage .cell[data-r="1"][data-c="2"]');
  await see(page, { prompt: ".[1].b" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: an error keeps the table, null too", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "ArrowRight", "ArrowDown", "Alt+o");
  await see(page, { focus: "pin", cursor: null });
  await page.keyboard.type(".[");
  await see(page, { prompt: ".[", status: "jaq: syntax error", headers: ["", "a", "b", "n"] });
  assert.match((await seen(page)).detail, /column 3/);
  // The latest filter has no table to go to.
  await keys(page, "Alt+o");
  await page.waitForTimeout(100);
  await see(page, { focus: "pin" });
  await keys(page, "Control+a", "Control+k");
  await see(page, { prompt: "", status: "", detail: "" });
  // In one go: typed key by key, `.[0]` may finish first and show its own table.
  await page.keyboard.insertText(".[0].zz");
  await see(page, { status: "null", headers: ["", "a", "b", "n"] });
  await keys(page, "Control+a", "Control+k", "Alt+o");
  await see(page, { focus: "grid", cursor: " 22", status: "" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: the prompt keeps its history and kill ring", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "Alt+o");
  await page.keyboard.type("map(.a) | add");
  await see(page, { prompt: "map(.a) | add" });
  await keys(page, "Alt+Backspace");
  await see(page, { prompt: "map(.a) |" });
  await keys(page, "Control+a", "Control+y");
  await see(page, { prompt: "addmap(.a) |", status: "jaq: syntax error" });
  await keys(page, "Control+Shift+_", "Control+Shift+_");
  await see(page, { prompt: "map(.a) | add", status: "" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: the raw view", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "Tab");
  await see(page, { raw: true, focus: "raw", cursor: "[" });
  await keys(page, "ArrowDown", "n");
  await see(page, { cursor: '"a": 1,' });
  await keys(page, "Alt+Shift+>");
  await see(page, { cursor: "]" });
  await keys(page, "Alt+Shift+<", "ArrowDown", "ArrowDown", "ArrowDown", "Enter");
  await see(page, { prompt: ".[0].b", raw: true, cursor: "x", focus: "raw", pos: "1-1/1" });
  await keys(page, "Escape");
  await see(page, { prompt: "", cursor: '"b": "x",' }, "the cursor is remembered per filter");
  // The prompt keeps the raw view, and toggles it while keeping the focus.
  await keys(page, "Alt+o");
  await see(page, { focus: "pin", raw: true, cursor: null });
  await keys(page, "Tab");
  await see(page, { focus: "pin", raw: false, pos: "" });
  await keys(page, "Tab", "Alt+o");
  await see(page, { focus: "raw", raw: true, cursor: '"b": "x",' });
  await keys(page, "Tab");
  await see(page, { focus: "grid", raw: false });
  // A null output is shown in the raw view only.
  await keys(page, "Alt+o");
  await page.keyboard.type(".[1].n");
  await see(page, { status: "null" });
  await keys(page, "Alt+o");
  await page.waitForTimeout(100);
  await see(page, { focus: "pin" });
  await keys(page, "Tab", "Alt+o");
  await see(page, { focus: "raw", cursor: "null", pos: "1-1/1" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: paging and scrolling a long raw view", async () => {
  const { page, errors } = await openText(JSON.stringify(Array.from({ length: 1000 }, (_, i) => i)));
  await keys(page, "Tab");
  await see(page, { cursor: "[" });
  const [, last] = /^1-(\d+)\/1002$/.exec((await seen(page)).pos);
  const h = +last;
  await keys(page, "PageDown");
  await see(page, { cursor: `${h - 1},`, pos: `${h + 1}-${2 * h}/1002` });
  await keys(page, "PageUp");
  await see(page, { cursor: "[", pos: `1-${h}/1002` });
  await keys(page, "Alt+Shift+>");
  await see(page, { cursor: "]", pos: `${1002 - h + 1}-1002/1002` });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: a long table scrolls with the cursor", async () => {
  const { page, errors } = await openText(JSON.stringify(Array.from({ length: 1000 }, (_, i) => ({ v: i }))));
  await keys(page, "ArrowRight", "Alt+Shift+>");
  await see(page, { cursor: "999" });
  await keys(page, "PageUp", "PageDown");
  await see(page, { cursor: "999" });
  // The mouse wheel leaves the cursor behind; moving it scrolls back.
  await page.mouse.move(200, 200);
  await page.mouse.wheel(0, -5000);
  await see(page, { cursor: null });
  await keys(page, "h");
  await page.waitForTimeout(100);
  await see(page, { cursor: null });
  await keys(page, "ArrowUp");
  await see(page, { cursor: "998" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: an endless filter is cancelled by typing on, and the table still works", async () => {
  const { page, errors } = await openText(JSON.stringify(Array.from({ length: 1000 }, (_, i) => ({ v: i }))));
  await keys(page, "ArrowRight", "ArrowDown", "Alt+o");
  await page.keyboard.insertText("[repeat(1)]");
  await see(page, { status: "..." });
  await page.waitForTimeout(400);
  await page.keyboard.type(" |");
  await see(page, { status: "jaq: syntax error" });
  await page.click('#stage .cell[data-r="3"][data-c="1"]');
  await see(page, { focus: "grid", cursor: "  3" });
  // Rows that were not fetched before the restart.
  await keys(page, "Alt+Shift+>");
  await see(page, { cursor: "999" });
  await keys(page, "x");
  await see(page, { cursor: "0x3e7" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: leaving the prompt waits for the filter", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "Alt+o");
  await page.keyboard.insertText("[range(300000)] | [length]");
  await keys(page, "Alt+o");
  await see(page, { focus: "grid", cursor: "300000" });
  await keys(page, "Alt+o");
  await page.keyboard.insertText(" | map(. + ([range(300000)] | length))");
  await keys(page, "Tab");
  await see(page, { focus: "pin", raw: true, pos: "1-3/3" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: functions of the hotkey list, the help key and a new input", async () => {
  const { page, errors } = await openText(SMALL);
  const run = (name, n = 0) => page.locator("#hotkeys button.fn", { hasText: new RegExp(`^${name}$`) }).nth(n).click();
  await run("last_row");
  await run("last_col");
  await run("left");
  await see(page, { cursor: "z", focus: "grid" });
  await run("last_line");
  await see(page, { raw: true, focus: "raw", cursor: "]" });
  await run("first_row");
  await see(page, { raw: false, focus: "grid", cursor: "x" });
  await keys(page, "t", "Alt+o");
  await page.keyboard.type(".[0]");
  await see(page, { prompt: ".[0]" });
  const folded = () => page.evaluate(() => document.getElementById("side").classList.contains("folded"));
  await run("toggle_active");
  await keys(page, "?");
  assert.equal(await folded(), true);
  await keys(page, "?");
  assert.equal(await folded(), false);
  await page.click("#paste");
  await page.fill("#pastetext", '{"k":[1,2]}');
  await page.click("#pastedlg button[value=ok]");
  await see(page, { prompt: "", headers: ["", "0", "1"], status: "" });
  await page.evaluate(() => document.getElementById("pin").focus());
  await keys(page, "Control+Shift+_");
  await page.waitForTimeout(50);
  await see(page, { prompt: "" }, "the history starts over");
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: the mouse wheel scrolls the raw view, taking the cursor along", async () => {
  const { page, errors } = await openText(JSON.stringify(Array.from({ length: 1000 }, (_, i) => i)));
  await keys(page, "Tab");
  await see(page, { cursor: "[" });
  const h = +/^1-(\d+)/.exec((await seen(page)).pos)[1];
  await page.mouse.move(200, 200);
  await page.mouse.wheel(0, 200);
  await see(page, { cursor: "9,", pos: `11-${10 + h}/1002` });
  await page.mouse.wheel(0, -100);
  await see(page, { cursor: "9,", pos: `6-${5 + h}/1002` });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: a new input replaces an endless filter", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "Alt+o");
  await page.keyboard.insertText("[repeat(1)]");
  await see(page, { status: "..." });
  await page.click("#paste");
  await page.fill("#pastetext", '{"k":[1,2]}');
  await page.click("#pastedlg button[value=ok]");
  await see(page, { prompt: "", headers: ["", "0", "1"], status: "" });
  // An input that can't be read leaves nothing of the previous one.
  await page.click("#paste");
  await page.fill("#pastetext", "[1,");
  await page.click("#pastedlg button[value=ok]");
  await see(page, { prompt: "", headers: [], status: "invalid JSON: byte offset 3: value expected" });
  assert.deepEqual(errors, []);
  await page.close();
});

test("seen: a share link brings back the input and filter", async () => {
  const { page, errors } = await openText(SMALL);
  await page.evaluate(() => { navigator.clipboard.writeText = async (text) => { window.copied = text; }; });
  await keys(page, "Alt+o");
  await page.keyboard.type("map(.n)");
  await see(page, { headers: ["", "p", "q"] });
  await page.click("#share");
  await page.waitForFunction(() => window.copied);
  const link = await page.evaluate(() => window.copied);
  await page.close();
  const shared = await browser.newPage();
  shared.on("pageerror", (e) => errors.push(e));
  await shared.goto(link);
  await see(shared, { prompt: "map(.n)", headers: ["", "p", "q"], status: "" });
  assert.deepEqual(errors, []);
  await shared.close();
});

test("seen: the browser's back and forward undo and redo", async () => {
  const { page, errors } = await openText(SMALL);
  await keys(page, "Alt+o");
  await page.keyboard.type("map(.n)");
  await see(page, { headers: ["", "p", "q"] });
  await page.evaluate(() => history.back());
  await see(page, { prompt: "", headers: ["", "a", "b", "n"] });
  await page.waitForTimeout(300);
  await page.evaluate(() => history.forward());
  await see(page, { prompt: "map(.n)", headers: ["", "p", "q"] });
  assert.deepEqual(errors, []);
  await page.close();
});
