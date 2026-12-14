# tjex in the browser

A single, self-contained HTML file that runs tjex without installing
anything: the tjex core and [jaq](https://github.com/01mf02/jaq) are compiled
to WebAssembly and embedded in the page. Open it from disk, explore a JSON
file, and nothing leaves the browser.

## Building

Requirements: Rust with the `wasm32-unknown-unknown` target, and Node.js.
[binaryen](https://github.com/WebAssembly/binaryen)'s `wasm-opt` is used when
it is available (on the `PATH` or in `$WASM_OPT`), but is optional.

```shell
rustup target add wasm32-unknown-unknown
node web/build.mjs
```

This writes `web/dist/tjex.html` (about 1.3 MB). Open it in any current
browser (it needs WebAssembly, Web Workers and `DecompressionStream`).

Tests for the Rust side run natively: `cd web && cargo test`.

## Using it

The page starts with a small sample. Load your own data with **Open…**,
**Paste JSON**, or by dropping files onto the page. Several files are slurped
into one array, as in the terminal version; **Slurp** does the same for all
values of a single file.

The keys are the terminal version's (`⏎` enters a cell, `ESC` goes back up,
`e`/`E`, `k`/`K`, `m`, `s`, `x`/`X`, `t`, `h`, `l`, `+`/`-`, `w`, `Alt+w`,
`Alt+o` …). The mouse works too: click a cell to select it, double-click to
enter it, and the inspector on the right offers the actions as buttons and
shows the selected value as JSON. The history on the left (and the crumbs above
the prompt) are tjex's undo stack.

Differences to the terminal version:

* Filters run with jaq, not jq, so jq-only builtins are not available (the
  terminal version can be configured to use jaq too).
* Filters that need the outside world don't work: `input`/`inputs`, `$ENV`,
  `now`, `debug` output, and `M-⏎` (adding to the shell history).
* The prompt is a normal text field rather than tjex's emacs-style editor
  (no kill ring).

## How it works

```
index.html (UI)  ──postMessage──▶  Web Worker  ──tjex_call(json)──▶  tjex_web.wasm
                                                                   ├─ jaq (jaq-core/std/json)
                                                                   └─ tjex core (lib, default-features = false)
```

* `src/lib.rs` is the whole interface: `tjex_call` takes a JSON request
  (`load`, `run`, `layout`, `rows`, `rewrite`, `cell`, `output`) and returns
  a JSON response. The module has no imports, so the page needs no
  generated glue code.
* `run` executes the filter with jaq (prefixed with tjex's
  `builtins.jq` prelude, see `src/jaq.rs`) and builds the table with tjex's
  `json_to_table`.
* `rows` renders table cells with tjex's own `JsonCellFormatter` into a
  one-line `Screen` and returns the characters with their styles, so number
  alignment, hex display, scientific notation and truncation are exactly the
  terminal version's. Rows are fetched in chunks as you scroll; the grid is
  virtualized in both directions, so large tables stay fast.
* `rewrite` turns a table action into a new filter with
  `tjex::table_actions::rewrite_prompt`, which the terminal version uses as
  well.
* The worker keeps typing responsive, as tjex's background jq process does.
  If a filter is still running when the prompt changes again (e.g. an
  endless `repeat`), the worker is terminated and restarted, the way tjex
  kills an outdated jq process.

The tjex crate is used with `default-features = false`, which leaves out the
terminal application (`clap`, `crossterm`, `tempfile`).
