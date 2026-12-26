# tjex — Theory of Operation

This document explains how tjex works internally: what the moving parts are, how data flows between them, and why the main design decisions were made.
It is aimed at contributors.
For usage, see the [README](../README.md).

## 1. The core idea

tjex has no JSON query engine of its own.
**The jq filter in the prompt is the single source of truth.**
Everything shown in the table is the output of running that filter through an external `jq` (or `jaq`, `gojq`) process.

Every interaction in the table panel that "navigates" or "transforms" data — entering a cell, expanding a column, deleting a row, sorting — is implemented by **editing the prompt text**, which then causes jq to be re-run.
Navigating "back up" is just undoing a prompt edit.
This has three consequences that shape the whole design:

1. When you quit, the prompt holds a real, reusable jq filter that reproduces what you were looking at (and `M-<return>` can save it to shell history).
2. tjex gets the full power of jq for free and stays compatible with whichever jq implementation the user configured.
3. jq runs can be slow, so they must happen in the background, and must be cancellable when the prompt changes again before they finish.

![Data flow: keys go from the terminal to Tjex, which hands the prompt text to Jq; Jq spawns a worker thread that runs the jq process on the input files and sends a JqResult back to Tjex, which draws the Screen to the terminal. A prompt change kills the running jq process.](images/data-flow.svg)

## 2. Source map

| File | Responsibility |
| --- | --- |
| `main.rs` | CLI parsing, input preparation, config loading, the crossterm `TerminalUi`. |
| `app.rs` | `Tjex`: the terminal frontend of a `Session`: the main loop, panel layout, and carrying out the session's effects. Defines the `Ui` trait. |
| `session.rs` | `Session`: what both frontends share (§4): key dispatch, which panel is active, which filter to run, and what is remembered per filter. |
| `jq.rs` | Background jq execution and cancellation; helpers that build jq selector syntax. |
| `json_table.rs` | Converting a JSON value into a `Table`; column key ordering; per-column number/string formatting. |
| `json.rs` | Number classification (`Num`), scientific notation, hexadecimal conversion (`Hex`), Python-compatible `dumps`. |
| `table_actions.rs` | `rewrite_prompt`: turning a table action at a cell into a new prompt. |
| `table_nav.rs` | `TableNav`: cursor, scrolling and view settings (column widths, integer display format, transposing) of a table, given only its number of rows and column widths. |
| `table_panel.rs` | `TablePanel`: a `Table` on screen, navigated by a `TableNav`; table actions and key bindings. |
| `raw_view.rs` | The raw view: `RawDoc` (pretty-printed, highlighted lines of a JSON value, generated on demand), `RawViewNav` (scrolling and the line cursor, given only the number of lines) and the `RawViewPanel` that draws it. |
| `help.rs` | The help overlay: which hotkeys are available in the active panel (global keys minus those shadowed by the panel or by text input in the prompt), laid out in a scrollable box, and its own key bindings. |
| `text_panel.rs` | Static text panels (status line) and the single-line emacs-style prompt editor. |
| `history.rs` | Linear undo/redo used by the prompt. |
| `live_input.rs` | `LiveInput`: copies stdin to a file in the background, keeping track of the last complete JSON value. |
| `kill_ring.rs` | Emacs-style kill ring for `C-k` / `C-y` / `M-y`. |
| `search.rs` | Emacs-style incremental search (§8a): `ISearch`, the steps of one search, which asks the frontend to `Find` each match; `Matcher` (smart case); the search key bindings. |
| `screen.rs` | A curses-like in-memory character buffer and clipped, scrollable `Region`s. |
| `keys.rs` | Translating crossterm key events into curses-style key names, plus aliases like `C-g`. |
| `bindings.rs` | Generic `KeyBindings<A>`: key name → named function → action enum. |
| `config.rs` | `config.toml` loading, generating the commented example config, clipboard copy, README hotkey tables. |
| `tempfiles.rs`, `log.rs`, `error.rs`, `point.rs` | Small utilities. |
| `../jq/tjex.jq` | The tjex builtins (`expand`, `expand_all`, `delkey`, `transp`, `is_iterable`) as a jq module, embedded into the binary. |
| `web/` | A separate crate: the core and jaq compiled to WebAssembly, and a self-contained HTML page (§15). |

The terminal application (`main.rs`, `keys::key_name`, `tempfiles.rs`, and the `clap`, `crossterm` and `tempfile` dependencies) is behind the default `cli` feature, so the rest of the library also builds for WebAssembly.

## 3. Startup (`main.rs`)

1. Parse arguments with clap (`file…`, `--command`, `--slurp`, `--null-input`, `--max-cell-width`, `--config`, `--logfile`).
   `--print-module` prints the builtins module and exits.
2. **Normalise inputs to regular files.** jq is re-run on every prompt change, so the input must be re-readable:
   * `--null-input` replaces the inputs with a temp file containing `null`.
   * With no files, stdin is read to the end into a temp file (an error if stdin is a terminal).
     With `--slurp`, a thread does this while tjex is already running (`LiveInput`, see §5).
   * Any path that isn't a regular file (e.g. a `<(…)` process substitution or a FIFO) is read once and copied into a temp file.

   `TmpFiles` owns these and deletes them on drop.
3. Load `~/.config/tjex/config.toml`.
   If it does not exist, an example config is written there (every option and every default binding, commented out) and defaults are used.
4. Construct `Tjex`, which also applies the config's key rebindings.
   Then set up the builtins module (`jq::setup_prelude`) and the user's own functions (`Config::functions_path`), see §5.
5. Enter raw mode and the alternate screen (`TerminalUi::new`).
   A panic hook restores the terminal so a crash doesn't leave the shell unusable.
6. `Tjex::run` until quit, then restore the terminal and exit.

## 4. The session and the main loop (`session.rs`, `Tjex::run`)

A `Session` decides what a key press or a finished filter means, but it does not run filters and does not have their output.
Its methods change its own state (prompt, active panel, cursors, memory per filter) and return a list of `Effect`s for the frontend to carry out: run this filter, apply this table action to the prompt, copy this cell, quit, ….
The frontend reports back with `Session::finished`, `rewritten`, `table_shape` or `set_prompt`.
`Tjex` has the data at hand and does all of this at once, except for running jq.
The browser version (§15) has the data in a Web Worker, so there the answers arrive later; this is why `TableNav` and `RawViewNav` navigate by sizes alone, and why `TableNav` keeps working while the column widths for a new view are still missing (`awaits_shape`).

The main loop is `Tjex::run`.

The loop is single-threaded and non-blocking:

```
start jq for the initial prompt
loop:
    if a key is available:
        handle it (may edit prompt, move cursor, set status, quit)
        jq.update(prompt)          # no-op if the prompt text is unchanged
        mark redraw; continue      # drain all queued keys before drawing
    start a refresh if there is new live input (§5)
    if a jq result arrived, or redraw is pending:
        draw panels into Screen; ui.present(screen); continue
    ui.idle()                      # wait ≤10 ms for input
```

Two properties fall out of this:

* **Typing is never blocked by jq.** Each keystroke that changes the prompt starts a new jq run and cancels the old one; the table keeps showing the last good result until a new one arrives.
* **Key bursts are coalesced.** Queued keys are all processed before the next draw, so pasting or holding a key doesn't redraw per key.

### The `Ui` trait

`Tjex` never touches the terminal directly.
It talks to a `Ui` with four methods: `next_key`, `idle`, `size`, `present(&Screen)`.
`main.rs` provides `TerminalUi` (crossterm); the integration tests provide `TestUi`, which feeds scripted keys and captures screen text.
This is what makes the full application testable headlessly (§13).

## 5. Running jq (`jq.rs`)

### Invocation

For a prompt `F`, tjex runs:

```
<jq_command> [--slurp] 'include "tjex" {search: "<module dir>"};
<F or ".">'
```

with all input files concatenated onto jq's **stdin** (a feeder thread copies them in sequence).
`--slurp` is added if the user asked for it *or* if more than one input file was given, so multiple files always appear as one array.
Feeding via stdin rather than file arguments is what keeps this behaviour consistent across jq, jaq and gojq.

### The builtins module

`jq/tjex.jq` defines `expand($key)` and `expand_all`, used by the table's expand actions, `delkey($key)`, used by the delete actions to remove a key while keeping the order of the other keys (jaq's `del` can reorder them), and `transp`, used by `transpose_data` (`T`) to swap the data's rows and columns.
It is embedded into the binary (`jq::MODULE`) and made available to every filter according to a `Prelude`:

* `Prelude::Include(dir)`: at startup, `jq::setup_prelude` writes the module to `$XDG_DATA_HOME/tjex/tjex.jq` (default `~/.local/share/tjex/tjex.jq`), only if the file is missing or differs, replacing it atomically.
  Filters then start with `include "tjex" {search: "<dir>"};`, on a line of its own: jq's error messages quote the offending line, which then is just the user's filter.
  The absolute search path in the directive, rather than `-L`, leaves jq's default module search path alone, so the user's own `import`s still work.
  Since `import` and `include` must come first in a jq program, a prompt that starts with one works too.
  Because the file always matches the running binary, users can symlink it into `~/.jq/` to use the builtins from plain jq (see README).
* `Prelude::Inline`: the module text is prepended to the filter.
  This is the fallback if the file cannot be written, and the default of `Jq` (and thus of `Tjex` constructed in tests, unless they call `set_jq_prelude`).
  Prompts starting with `import`/`include` fail in this mode.

`include` with a `search` path works the same in jq, jaq and gojq (`tests/jq_module.rs`).

### User functions

Users can define their own jq functions in `functions.jq` next to the config file, or in the file given by `functions_file` (which, unlike the default, must exist at startup).
If the file exists, `Jq::args` puts `include "functions" {search: "<config dir>"};` in front of the prelude, also on its own line.

* It comes *before* the builtins because later definitions shadow earlier ones: a user function called `expand` must not break the expand hotkeys.
  This is also the only position that works with `Prelude::Inline`.
* It is always included, never inlined, so error messages name the file and line.
* Existence is checked for every run, and jq reads the file itself, so `reload` is enough to pick up changes.

### Output

jq's stdout is parsed as **a single JSON value**.
If a filter produces multiple outputs, parsing fails and the error is shown in the status line — the user is expected to wrap such filters in `[...]`.

### Background execution and cancellation

`Jq::update(command, force)` does nothing if `command` equals the command of the current/last run (unless `force`, used by `reload`).
Otherwise it:

1. Drops the previous `Pending`, whose `Drop` sets a shared `cancelled` flag and kills the child process if it is running.
2. Spawns a worker thread that runs jq, converts the parsed JSON to a `Table` (`json_to_table`) and a `RawDoc` for the raw view (§8), and sends a `JqResult` over an mpsc channel.

The child process is stored in a shared `Arc<Mutex<Option<Child>>>` slot so the UI thread can kill it.
A cancellation that races with spawn is handled by checking the `cancelled` flag after storing the child.
A cancelled worker whose run still succeeds discards its result rather than sending it.

`Jq::status(block)` polls the channel:

* nothing yet → a result with message `"..."` (`PENDING_MESSAGE`); the status line shows `...` but the previous error text and table are kept;
* a result → the message (empty on success, jq's stderr on failure, `null` for a `null` output) and optionally a new `Table` and `RawDoc`.
  A `null` output has a `RawDoc` but no `Table`.

`status(true)` blocks for up to 2 s; it is used when toggling from the prompt to the table, so the table you switch to reflects what you typed.
Switching to the table is refused while the latest run has no table (error, `null`, or still pending), keeping focus on the prompt where it can be fixed.

`run_plain` runs jq synchronously; it's used for one-shot copy actions.

### Live input

With `--slurp` and no files, the table follows stdin while it is being written.
`LiveInput` appends stdin to a temp file and scans it for the ends of top-level values, since jq fails on input that ends within a value.
Every run is given a fixed length of that file, up to the last complete value when it started, so input that arrives meanwhile doesn't matter.
`run_plain` uses the length that the output on screen is from.
At the end of the input, that length becomes everything, so jq reports a value that was never finished.

`Jq::refresh`, called from the main loop, runs the current command again if there is new input:

* It never cancels a run; otherwise, with fast input, none would ever finish.
* It waits after each run for as long as that run took, but at least 250 ms, since every run processes the whole input again.

A refresh goes through `Session::finished` like a `reload`, so the cursor and scroll position stay (by position, not by content: with a filter like `sort_by`, or when new columns appear, something else may move under the cursor).
Unlike a `reload`, it doesn't show `...`, and leaves the status line alone if jq's message is the same as before.
New output would end a search, so while one is active no refresh starts, and the result of a running one is left until the search is over.
`reading…` at the end of the status line shows that there may be more input.

## 6. From JSON to a table (`json_table.rs`)

### Shape

A JSON value becomes a two-level table:

* **Rows** are the elements of the top-level value: array indices or object keys.
  A scalar becomes a single row with key `Undefined`.
* **Columns** are the union of the keys of every row value.
  Each row also gets an `Undefined` column holding a summary of the row value itself.
* **Cells** are scalars rendered directly, or placeholders for containers: `[…]`, `{…}`, `[]`, `{}`.
  Colours/attributes encode the type (booleans red/green, `null` yellow-dim, containers magenta, numbers blue).

`TableKey` (`Undefined | Int(usize) | Str(String)`) is what lets an action translate a cursor position back into jq syntax (§7).

### Column order (`collect_keys`, `merge_keys`)

Column order is: `Undefined` first, then string keys, then integer indices `0..max_len`.
String keys from different rows are merged so that

* each row's own key order is respected where possible (insertion order is preserved end to end via `serde_json`'s `preserve_order` and `IndexMap`);
* keys that appear together stay together;
* where two unrelated keys compete, purely numeric keys are ordered numerically, and otherwise the key sharing the longer prefix with the previously placed key wins (so `a.x`, `a.y` produced by `expand` stay adjacent).

### Numbers and column formatting

`serde_json` is built with `arbitrary_precision`, so numbers arrive as text.
`Num` keeps integers as decimal strings (no precision loss for big ints) and parses anything with `.`/`e` as `f64`.

Each column gets a `JsonCellFormatter`, computed once per table (and again when the integer display format changes), which records the column's widest string, integer-part width, fraction width (up to `float_precision` significant digits), and whether any value is negative (including `-0.0`, which is drawn with a sign and needs room for it).
When drawn, numbers in a column are aligned on the decimal point, with dim underlined padding marking leading space.
If a number doesn't fit the column's width it falls back to scientific notation (`format_exp`, with a pure-decimal implementation for integers beyond `f64`).
Strings are truncated with `…` at `max_cell_width` unless full-width mode (`l`) is on.
Type placeholders and `true`/`false`/`null` are fixed-width and never truncated.

### Hexadecimal integers

`x` and `X` toggle the table-wide `IntFormat` held by `TableNav` (pressing the active key again returns to `Decimal`).
`Table::set_int_format` rebuilds the column formatters with `JsonCellFormatter::with_int_format`; `Table::set_view` applies the current format to every new table, so it survives navigation and filter changes.

* `HexSigned` (`x`): sign + `0x` + absolute value, e.g. `-0x1f`.
* `HexTwosComplement` (`X`): `0x` + two's complement, sign-extended to the fewest hex digits that hold every integer of the column as a signed value (a sign bit is always reserved, so `255` needs `0x0ff`).

`Hex` converts the decimal strings of `Num::Int` with a `u128` fast path and a digit-by-digit fallback, so arbitrarily large integers work.
Only JSON integers (no `.`/`e`) are affected: floats, strings and keys keep their decimal layout, and the row-header formatter and column headers (drawn with `force_left`) always stay decimal.
Hex integers are drawn like decimal integers: right-aligned within the column's widest hex integer (`hex_width`) from its left edge, with dim underlined padding.
That width is independent of the decimal values, so floats and decimal integers in the same column keep their own alignment.
If one doesn't fit, it is truncated on the left, keeping the sign and the lowest digits (`-…338e`); `min_width` reserves room for at least four digits.

### Transposing

`t` swaps rows and columns on screen.
`Table::transposed` builds a new `Table` whose `content` is indexed by the old column keys first, swaps keys and headers, and rebuilds the column formatters for the new screen columns (so number alignment and hex widths are per screen column).
It flips `Table::transposed`; transposing twice gives back the original table.
jq is not re-run and the prompt is not changed.

`TableNav::cursor` is in screen coordinates, but `row_key`, `col_key` and `TableState::cursor` are in data coordinates.
Every action that rewrites the prompt therefore keeps acting on the rows and columns of the JSON value: `k` on a transposed table still deletes a data column, which is shown as a row.

The top-left corner cell of the table is filled with an arrow pointing to the outer keys: `VVV` (row headers) or `>>>` (column headers, i.e. transposed).

### Highlighting the row and column

`h` toggles `TableNav::highlight_cross`, a per-session setting (not remembered per filter).
While it is on and the table is active, `TablePanel::draw` gives the cursor's row and column on screen (so in a transposed table, a data column and a data row) the background color `highlight_background` from the config, after the cells are drawn and before the cursor.
The row band also covers the row header, empty cells and the gaps between columns; the column band covers the column header.
`Region::set_background` only replaces the background (`Attr::bg`) of each cell, so text colors and bold stay.
The cursor is drawn last with `A_REVERSE`, replacing the whole style, so it looks as before.

`Attr` is a struct of flags (bold, dim, underline, reverse), an optional foreground color (one of the terminal's 256) and an optional background `Color` (one of the 256, or 24-bit RGB).
Styles are combined with `|`: flags are merged, and a color on the right replaces one on the left.
`TerminalUi::write_attr` in `main.rs` emits the background with crossterm's `SetBackgroundColor`.

## 7. Turning table actions into jq (`table_actions.rs`, `session.rs`, `jq.rs`)

Table actions that don't change data (cursor movement, width changes, integer display format, transposing, highlighting) are handled locally by `TableNav::do_action`.
All others, except for copying, become an `Effect::Rewrite`, for which the frontend calls `table_actions::rewrite` on its table:

| Action | Prompt change |
| --- | --- |
| `enter_cell` (`⏎`) | append selector for row+column, e.g. `.foo[3]` |
| `enter_row` (`M-⏎`) | append selector for the row |
| `expand_row` (`E`) | `… \| expand(<row key>)` |
| `expand_col` (`e`) | `… \| map_values(expand(<col key>))` |
| `expand_all_rows` (`A`) | `… \| expand_all`: every row, one level deep |
| `expand_all_cols` (`a`) | `… \| map_values(expand_all)`: every column, one level deep |
| `delete_row` (`K`) / `delete_col` (`k`) | `… \| delkey(<row key>)` / `… \| map_values(delkey(<col key>))` |
| `select_col` (`m`) | `… \| map_values(.key)` |
| `sort_by_col` (`s`) | `… \| sort_by(.key)` (or `sort` on the value column); arrays only |
| `transpose_data` (`T`) | `… \| transp`: `.[r][c]` becomes `.[c][r]`, unlike `t`, which only changes the display |

Selector construction:

* `key_to_selector` renders `Str` keys as `.name` when they are valid identifiers, otherwise `["…"]`; `Int` keys as `[n]`.
* `append_selector` checks (with a regex) whether the last `|`-separated stage of the prompt is a plain path like `.a.b[0]`.
  If so, the selector is concatenated onto it (`.a.b[0].c`); otherwise a new `| .c` stage is added.
  This keeps the resulting filters short and readable.

`copy_cell_content` (`w`) runs `<current command><cell selector>` synchronously and copies the result (raw if it is a string).
`copy_content` (`M-w`) copies the whole current output.

### Cursor memory

`Session::table_history` maps a prompt string to the `TableState` (cursor in data coordinates, scroll offset, and whether the table is transposed) last seen for it.
Transposing therefore sticks to a filter: a new filter starts untransposed, and returning to a filter (e.g. with `ESC`) restores its orientation.
Actions that pre-seed the state also carry the orientation over to the filter they create.
When a new table arrives, the outgoing state is stored under the old command, and the incoming command's saved state, if any, is restored.
Additionally, transformation actions pre-seed the state for the new prompt (e.g. `select_col` keeps the row, `sort_by_col` keeps the column, `transpose_data` moves the cursor from data cell (r, c) to (c, r) so it stays on the same value).
The effect: entering a cell and pressing `ESC` returns the cursor to exactly where you were.

## 8. The raw view (`raw_view.rs`)

`Tab` (global `toggle_raw_view`) replaces the table with the output of the current filter as indented, jq-style highlighted JSON; `Tab` again brings the table back.
If the output is a single string, it is shown as plain text instead: unquoted and unescaped, one line per `\n`.
`Tab` only swaps what the main area shows (`Session::main`): from the table the focus moves to the raw view and back, while the prompt keeps the focus.
`toggle_active` switches between the prompt and whichever of the two is shown.
Opening the raw view from the prompt waits for the run like `toggle_active` and is refused if the latest run has no output.

**Cursor and enter.** The raw view has a line cursor, drawn in reverse video over the line's text (not its indentation) while the raw view has the focus.
Up/down and the page keys move it, and the view scrolls to keep it on screen; left/right only scroll horizontally.
`enter` (`⏎`) works like the table's `enter_cell`: `RawDoc::path_at` finds the keys from the root to the value on the cursor line, which `keys_to_selector` and `append_selector` turn into a selector appended to the prompt, e.g. `.list[11].long`.
The first and last line of an array or object select that array or object; the root line and a plain string select nothing, and `enter` does nothing there.
`path_at` walks down from the root by the same line counts as `lines`.

**Lines on demand.** Outputs can be large, so the lines are never all built.
`RawDoc::new` runs in the jq worker and records, for every array and object in pre-order, its number of lines and the number of containers in its subtree (for a string: the offsets of the line starts).
`RawDoc::lines(start, count)` walks down from the root, skipping whole subtrees by their line count, and formats only the requested lines.
A redraw therefore costs at most a scan over the siblings on the path to the first visible line.
`RawDoc` keeps the parsed `Value`, so each output is held twice: once as a `Table` and once as JSON.

**Safety.** Text in the raw view comes straight from the data, so control characters are drawn visibly (`^[`, `^?`, `<U+009B>`) and tabs are expanded; nothing from the data reaches the terminal as an escape sequence.
`copy_content` (`M-w`) copies the unsanitized text.

**Scroll memory.** Like the table's cursor (§7), the scroll offset and cursor (`RawViewState`) are remembered per filter in `Session::raw_view_history`, independently of whether the raw view is open.
Changing the filter while it is open (e.g. `ESC`) shows the new output at that filter's remembered position and cursor.
Scrolling right stops once the widest visible line fits; the horizontal offset is otherwise left alone so that scrolling past short lines doesn't reset it.

## 8a. Search (`search.rs`, `session.rs`)

`C-s` / `/` and `C-r` start an incremental search in the table or the raw view, like Emacs' isearch (`?` is left to the help overlay).
The search runs in the `Session`, so both frontends have it, but the session has no data: each step is an `Effect::Search` with a `Find` (search string, start, direction), which the frontend carries out with `Table::search` (on the table as shown) or `RawDoc::search` and answers with `Session::search_found`.
The terminal answers at once; the page answers from its worker, later.
Keys pressed while a step is pending wait in `Session::search_queue` and are handled, in order, once the answer is there.
Each step has an id, so an answer for a search that has ended since (new output ends it, as does a click on the page) is ignored, and the keys typed for it are dropped rather than handled as table keys.

**Positions** are `Point`s numbered row by row, so that `x` out of range of row `y` continues in the next or previous row, `p ± (0, 1)` is the next or previous position, and `FIRST` / `LAST` come before and after all of them:
in the table, cells as shown with `-1` for the headers (the column headers are row `-1`, the row headers column `-1`), so a transposed table is searched as it is shown;
in the raw view, (line, character) of the sanitized text, generated in chunks of lines so that a search doesn't format the whole document at once.
A table cell matches by its full, untruncated text (`JsonCellFormatter::search_text`): integers as shown (decimal or hex), other numbers as in JSON.

**Steps.** `ISearch` keeps a stack of steps (search string, direction, match, failing, wrapped).
Typing a character searches from the current match (so it stays if it still matches), `C-s` / `C-r` from the position after / before it, or, after a failing search in the same direction, from `FIRST` / `LAST` (wrapped).
Backspace pops one step, which undoes a character or a jump; `C-g` first pops the failing steps and only then cancels, going back to where the search started.
`C-s` with an empty search string searches for `last_search` again.
Matching ignores case unless the search string has an uppercase letter.

**Keys.** While a search runs, `Session::key` gives every key to it first: search bindings (`[bindings.search]`), then printable characters, which extend the search string.
Any other key ends the search and is handled as usual, so e.g. `KEY_DOWN` moves on from the match right away.
Keys during a search also start the recenter cycles (`C-l`) over, since a search jump moves the cursor.

**Showing a match.** `TableNav::show_search_match` and `RawViewNav::show_search_match` move the cursor to the match (a header match only along its header) and center a row or line that is off screen, without scrolling past the end; horizontally they scroll only as far as necessary.
The panels (and the page) draw the match with `search_background` and the search prompt over the status line; the terminal's raw view position indicator is left out while it would cover it.

## 9. The prompt editor (`text_panel.rs`, `history.rs`, `kill_ring.rs`)

`TextEditPanel` is a single-line editor over a `Vec<char>` with emacs bindings and horizontal scrolling.
The scroll offset is recomputed on every cursor move and on resize, so the cursor is always visible, even when the initial `--command` is longer than the prompt or the terminal narrows.
The `> ` marker in front of it is a separate, static `TextPanel`.

**Undo granularity.** Typed characters are not recorded individually.
Snapshots are pushed to `History` around "structural" edits (deletes, kills, yanks, and programmatic `set_content` from table actions), and before a typed character that does not continue the previous run of typing (`typing_at`: the cursor is not where the last typed character left it, or another edit came in between).
`History::pop` first saves the current state if it differs.
So one undo reverts one run of typing in one place, and one undo reverts one table navigation step — which is exactly what makes `ESC` work as "go back up".
States compare equal by content only, so cursor-only differences don't create history entries.

**Kill ring.** Consecutive kills are merged into one entry (prepended for backward kills, appended for forward kills); `C-y` yanks, and `M-y` immediately after a yank replaces the yanked text with the previous entry.

## 10. Rendering (`screen.rs`, `main.rs`)

Panels draw into an in-memory `Screen` (a grid of `Cell { ch, attr }`) through `Region`s: rectangles with a scroll offset that clip everything outside them.
`putstr` overwrites the cells it covers (text after it on the line is left alone) and `chgat` changes attributes in place.

Layout (`Tjex::resize`):

![Screen layout: the table fills the screen, with pinned column headers along the top and row headers down the left; below it are an optional status-detail area for multi-line messages, the prompt line, and the status line.](images/screen-layout.svg)

The table panel's three sub-regions (row headers, column headers, content) share one scroll offset, restricted to the relevant axis, so headers stay pinned while content scrolls.

`TerminalUi::draw` diffs the new screen against the last one by row and only rewrites changed rows, inside a synchronized-update block, so redraws are flicker-free and cheap over slow links.
Control characters are replaced by spaces before output.

## 11. Keys, bindings and configuration

**Key names.** `keys::key_name` converts crossterm events into the names curses' `keyname` would produce (`"\x07"` for C-g, `KEY_UP`, `kRIT5` for C-Right, `M-f`, …).
This keeps config files from the Python version valid.
`KEY_ALIASES` gives readable names (`C-g`, `C-<right>`) that are resolved when bindings are added and reversed when documentation is generated.

**Dispatch** (`Session::key`) is two-level:

0. While a search is running, its bindings and typed characters come first (§8a).
1. The active panel's bindings are consulted (prompt, table or raw view).
   In the prompt, an unbound printable character is inserted.
2. Anything unhandled is checked against the global bindings (quit, toggle panel, undo/redo, reload, add to history, toggle raw view, help).

This is why `⏎` means "enter cell" in the table (and "enter" in the raw view) but "reload" in the prompt, and `q` is typed into the prompt but quits from the table.

While the help overlay is open, it takes every key first: its own `[bindings.help]` scroll or close it, a key bound to the global `help` closes it, one bound to `quit` quits, and everything else is ignored.
The overlay lists what this dispatch would do right now: the active panel's functions, then the global ones with the keys removed that step 1 already consumes (a panel binding of the same key, or text input in the prompt).
It is built from the effective bindings, so config rebinds show up.

Errors while carrying out an effect (`TjexError`) and `Effect::Status` messages are shown in the status line rather than aborting.

**Bindings as data.** `KeyBindings<A>` stores named functions (name, description, action enum value) and a key → function map.
The same data drives: runtime dispatch, rebinding from `[bindings.<panel>]` in the config (by function name), the generated example config, and the README hotkey tables (`hotkey_table`).

**Config options**: `float_precision`, `max_cell_width`, `copy_command` (defaults to emitting an OSC 52 escape sequence), `append_history_command` (defaults to atuin), `start_at_prompt`, `jq_command` (defaults to `jq`; a build can change that with `TJEX_DEFAULT_JQ_COMMAND`, and the nix flake sets `jaq`), `functions_file` (defaults to `functions.jq` next to the config file, see §5), `highlight_background`, `search_background`.

## 12. External side effects

* **Clipboard** (`Config::do_copy`): OSC 52 to stdout by default, otherwise `bash -c <copy_command>` with the text on stdin.
* **Shell history** (`append_history`): reconstructs the original `tjex` invocation from `argv`, replaces any `-c/--command` with the current prompt, shell-quotes it, and runs `append_history_command` via bash.
* **Debug log**: `--logfile` enables `log::debug` lines (keys, status messages, history commands).

## 13. Testing

* **Unit tests** live next to the code (selectors, number formatting, key names, kill ring, history, config round-trip).
* **`tests/test_json_table.rs`** checks cell formatting (decimal and hexadecimal) and key ordering.
* **Property-based tests** (`tests/proptest_*.rs`, using `proptest`, with shared generators in `tests/common/mod.rs`) check invariants over random inputs:
  * `proptest_json.rs`: float repr and `dumps` round-trips, scientific notation accuracy, `merge_keys` / `collect_keys` ordering, and that `json_to_table` is complete and formatters respect column widths;
  * `proptest_editor.rs`: the prompt editor against a simple reference model, cursor visibility, kill/yank, and undo/redo of every edit;
  * `proptest_jq.rs`: that the selectors and filters tjex generates are valid and select the right thing when run through real jq (skipped if jq is missing, unless `TJEX_REQUIRE_ALL_JQS` is set);
  * `proptest_ui.rs`: key naming, that every bound function is reachable from some key, that the table cursor stays visible, that the row and column highlight only changes backgrounds on the cursor's row and column, and that the whole app survives random key sequences.
* **`tests/integration_test.rs`** runs the real `Tjex` with a scripted `TestUi` against JSON case files in `tests/cases/integration_*.json`.
  Each case specifies a screen size, inputs, an optional config (e.g. a different `jq_command`), and a list of `input` / `type` / `sleep` / `expect` steps; `expect` compares the full screen text (and, if the step has `backgrounds`, a `#`/`.` mask of the cells with a background color), retrying until a timeout since jq is asynchronous.
  Cases for an uninstalled jq implementation are skipped unless `TJEX_REQUIRE_ALL_JQS` is set (as in CI).
  Run with `TJEX_UPDATE_CASES=1` (optionally `TJEX_UPDATE_PATTERN=<regex>`) to re-record expected screens.
* **`tests/live_input.rs`** runs `Tjex` on an input that grows step by step.
* **`tests/readme.rs`** fails if the README hotkey table is out of date; `TJEX_UPDATE_README=1` regenerates it.

CI (`.github/workflows/test.yml`) runs `cargo test`, `cargo fmt --check` and `cargo clippy -D warnings`.

## 14. Known limitations that follow from the design

* A filter must produce exactly one JSON value; streams are an error.
* Input is fully buffered to disk and re-read by jq on every change (and every refresh of a live input), so very large inputs make each keystroke cost a full jq run (mitigated, not eliminated, by cancellation).
* `sort_by_col` only works on arrays; `expand`/`delete` need a concrete key and refuse the `Undefined` row/column.

## 15. The web frontend (`web/`)

`web/` builds one self-contained HTML file in which tjex and jaq run as WebAssembly.
Like `Tjex`, the page is a frontend of a `Session` (§4), so keys, the prompt, the cursors, the memory per filter and waiting for filters work as in the terminal.
The session runs on the page itself and answers every key press at once; the data is in a Web Worker, which carries out the effects that need it.
There, jaq replaces the jq process (with the builtins module prepended, as `Prelude::Inline` does), `json_to_table` builds the table, `JsonCellFormatter::draw` renders each cell into a one-line `Screen` that is sent to the page as styled text, `RawDoc` gives the raw view's lines on demand, and `table_actions::rewrite` turns table actions into filters.
The JavaScript names key presses as `keys::key_name` would, draws the table and the raw view (only what is on screen), and handles what only a page has: the mouse, files, links and the sidebar.
Its table scrolls by pixels, so its `TableNav` counts in thousandths of a cell (`TableNav::cell`), and the cursor may be scrolled off the screen (`free_scroll`).
Cancellation works by terminating and restarting the worker.
See [web/README.md](../web/README.md).
