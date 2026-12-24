# tjex in the browser

A single, self-contained HTML file that runs tjex without installing anything: the tjex core and [jaq](https://github.com/01mf02/jaq) are compiled to WebAssembly and embedded in the page.
Open it from disk, explore a JSON file, and nothing leaves the browser.

The latest version from `main` is at <https://knapheide.github.io/tjex-slop/>.
Each pull request gets a preview at `https://knapheide.github.io/tjex-slop/pr-preview/pr-<number>/`, linked in a comment on the PR (both published by `.github/workflows/pages.yml`).
Each publish adds a commit to the `gh-pages` branch; the **Prune gh-pages** workflow (Actions tab → Run workflow) squashes it to a single commit and removes previews of closed pull requests.

## Building

Requirements: Rust with the `wasm32-unknown-unknown` target, and Node.js.
[binaryen](https://github.com/WebAssembly/binaryen)'s `wasm-opt` is used when it is available (on the `PATH` or in `$WASM_OPT`), but is optional.

```shell
rustup target add wasm32-unknown-unknown
node web/build.mjs
```

This writes `web/dist/tjex.html` (about 1.3 MB).
It starts with a small sample of made-up data; `node web/build.mjs --release` leaves the sample out, so the page starts with a `null` input (like `tjex --null-input`).
The release on GitHub Pages is built with `--release`, the pull request previews without.
Open it in any current browser (it needs WebAssembly, Web Workers and `DecompressionStream`).

Tests for the Rust side run natively: `cd web && cargo test`.
Browser tests for the page itself drive the built page (with the sample, so not `--release`) in Chromium through [Playwright](https://playwright.dev):

```shell
cd web
npm install --no-save playwright
npx playwright install chromium
node --test test.mjs
```

## Using it

The page looks like the terminal version: the table fills the window, with the prompt and the status line at the bottom.
A sidebar on the right, which folds away with the arrow at its edge and can be resized by dragging its left border, holds the input, a button to save the current output as a file (compact JSON, as `M-w` copies it), and the list of hotkeys.

Load your own data with **Open files…**, **Paste JSON…**, or by dropping files onto the page.
Several files are slurped into one array, as in the terminal version; **Slurp** does the same for all values of a single file.
**Share link** copies a link that opens the page with the current input, filter and **Slurp** setting.
They travel compressed in the link's `#` fragment, which browsers do not send to the server, so the link itself holds the data: large inputs make long links, which some chat apps and link shorteners cut off.

The keys are the terminal version's, and are handled by the same code: key presses get the names the terminal gives them (`C-k`, `M-f`, `kLFT5`, …) and go through tjex's own key bindings and its prompt editor, with the emacs bindings, kill ring (`C-k`, `M-d`, `C-y`, `M-y`) and undo history (`C-_`, `M-_`, `ESC`).
As in the terminal, `⏎` in the prompt re-runs the filter, `Tab` swaps the table for the output as pretty-printed JSON (the raw view) and back, and `M-o` switches between the prompt and whichever of the two is shown.
The mouse works too: click a cell to select it, double-click to enter it, and click in the prompt to move its cursor.
The browser's back and forward (and the mouse buttons for them) undo and redo, like `C-_` and `M-_`; back leaves the page only when there is nothing left to undo.
Clicking a function in the sidebar's hotkey list runs it, as if its key had been pressed.
`C-s` (or `/`) and `C-r` search the table or the raw view as you type, like the terminal's incremental search; the worker finds the matches.

Differences to the terminal version:

* Filters run with jaq, not jq, so jq-only builtins are not available (the terminal version can be configured to use jaq too).
* Filters that need the outside world don't work: `input`/`inputs`, `$ENV`, `now`, `debug` output, and `M-⏎` (adding to the shell history).
  There is nothing to quit, so `q` and `C-q` do nothing.
* A few keys belong to the browser: `Shift+Tab` moves the focus, `C-v`, `C-c` and `C-x` (and Cmd shortcuts on macOS) paste, copy and cut, and some browsers never pass `C-n`, `C-t` and `C-w` to a page (use the arrow keys or `n`/`p` in the table instead of `C-n`/`C-p`).
  `Alt` combinations that tjex does not bind type what the keyboard layout produces (e.g. `Option+5` for `[` on a German Mac); bound ones such as `Option+f` act as `M-f`.
* There is no config file, so the default key bindings apply, and there is no `functions.jq` for custom jq functions.

## How it works

![How it works: on the page, index.html talks to a page instance of tjex_web.wasm, which runs the tjex session, and sends requests by postMessage to a Web Worker; there a data instance of tjex_web.wasm runs filters with jaq and builds tables and the raw view with the tjex core.](architecture.svg)

* `src/lib.rs` is the whole interface: `tjex_call` takes a JSON request and returns a JSON response.
  The page uses two instances of the module, one for the session and one for the data.
  The module has no imports, so the page needs no generated glue code.
* `src/page.rs` is the session, on the page itself: tjex's own `Session` (`src/session.rs` in the main crate), which the terminal version uses as well.
  It has the prompt, the key bindings, the cursors and scroll positions and what is remembered per filter, but not the data: it navigates the table by its number of rows and column widths.
  The page tells it what happened (`key`, `call`, `select`, `finished`, …) together with the sizes and scroll position on screen; the response says what to show and lists the `Effect`s to carry out, which `EFFECTS` in `index.html` does, mostly with a request to the worker.
  It answers each key press at once and is never restarted, so the prompt and its history survive cancelled filters.
  A hidden textarea keeps the focus, so pasting, dead keys and input methods still work.
* `src/data.rs` is the data, in the Web Worker (`load`, `run`, `layout`, `rows`, `rewrite`, `cell`, `output`, `raw_lines`, `raw_text`, `raw_enter`, `search`).
* `run` executes the filter with jaq (with tjex's builtins module `jq/tjex.jq` prepended, like the terminal's `Prelude::Inline`, see `src/jaq.rs`) and builds the table with tjex's `json_to_table` and the raw view with its `RawDoc`.
* `rows` renders table cells with tjex's own `JsonCellFormatter` into a one-line `Screen` and returns the characters with their styles, so number alignment, hex display, scientific notation and truncation are exactly the terminal version's.
  Rows are fetched in chunks as you scroll; the grid is virtualized in both directions, so large tables stay fast.
  `raw_lines` does the same for the raw view, whose lines `RawDoc` generates on demand.
* `rewrite` turns a table action into a new filter with `tjex::table_actions::rewrite`, which the terminal version uses as well.
* The worker keeps typing responsive, as tjex's background jq process does.
  If a filter is still running when the prompt changes again (e.g. an endless `repeat`), the worker is terminated and restarted, the way tjex kills an outdated jq process, and first restores the output that is shown.

The tjex crate is used with `default-features = false`, which leaves out the terminal application (`clap`, `crossterm`, `tempfile`).
