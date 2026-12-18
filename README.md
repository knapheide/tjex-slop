# Tabular Json EXplorer

Navigate through complex json files by interactively building up a [jq](https://jqlang.org) filter.

![demo gif](demo/demo.gif)

## Usage

```shell
tjex example.json
```

If no file is given, `tjex` will try to read json from stdin.
You will start out in the table panel.
Use the arrow keys to navigate around the table and press `<return>` to descend into the currently selected cell.
The prompt at the bottom will update to show the current path.
Use `ESC` or `C-_` to undo prompt changes, i.e. to navigate back up the hierarchy.

`M-o` switches between the table panel and the jq prompt.
The prompt accepts any valid jq filters.
Changes are immediately reflected in the table panel.
`<tab>` toggles the raw view, which shows the output of the current filter as scrollable, highlighted json (or as plain text, if it is a single string).
`C-s` (or `/`) searches the table or raw view for plain text as you type, `C-r` (or `?`) backwards, like Emacs' incremental search.
When you are done, exit with `C-q` or `q` (`q` only outside the prompt).

For a full list of hotkeys, look at the example configuration in `~/.config/tjex/config.toml` which is automatically generated upon first invocation of tjex.

## Installation

### Requirements

* [jq](https://jqlang.org) (or [jaq](https://github.com/01mf02/jaq), [gojq](https://github.com/itchyny/gojq))
* If [atuin](https://atuin.sh) is available, the current prompt can be appended to the history with `M-<return>`.

To use jaq or gojq, set `jq_command` in `~/.config/tjex/config.toml`.

### With cargo

```shell
cargo install --git https://github.com/knapheide/tjex.git
```

or, from a local checkout:

```shell
cargo install --path .
```

## Hotkeys

### Global
| Key | Function | Description |
| --- | --- | --- |
| `C-q` <br> `q` | quit |  |
| `M-o` <br> `C-o` | toggle_active | Toggle active panel between prompt and table (or raw view, if open) |
| `C-_` <br> `ESC` | undo |  |
| `M-_` | redo |  |
| `M-\n` | add_to_history | Append tjex call with current command to shell's history |
| `g` <br> `\n` <br> `C-g` | reload | Re-run the current filter. |
| `\t` | toggle_raw_view | Toggle the raw view: the output of the current filter as pretty-printed json, or as plain text if it is a single string. The scroll position is remembered per jq filter.  |

### In Prompt
| Key | Function | Description |
| --- | --- | --- |
| `C-_` | undo |  |
| `M-_` | redo |  |
| `M-w` | copy | Copy current prompt to clipboard |
| `C-k` | kill_line | Delete everything to the right of the cursor |
| `KEY_DC` <br> `C-d` | delete_next_char |  |
| `M-KEY_DC` <br> `M-d` <br> `C-<delete>` | delete_next_word |  |
| `KEY_BACKSPACE` | delete_prev_char |  |
| `M-KEY_BACKSPACE` <br> `C-<backspace>` | delete_prev_word |  |
| `KEY_RIGHT` <br> `C-f` | forward_char |  |
| `M-KEY_RIGHT` <br> `C-<right>` <br> `M-<right>` <br> `M-f` | forward_word |  |
| `KEY_LEFT` <br> `C-b` | backward_char |  |
| `M-KEY_LEFT` <br> `C-<left>` <br> `M-<left>` <br> `M-b` | backward_word |  |
| `KEY_END` <br> `C-e` | end |  |
| `KEY_HOME` <br> `C-a` | home |  |
| `C-y` | yank |  |
| `M-y` | rotate |  |

### In Table
| Key | Function | Description |
| --- | --- | --- |
| `KEY_UP` <br> `p` <br> `C-p` | up |  |
| `KEY_DOWN` <br> `n` <br> `C-n` | down |  |
| `KEY_LEFT` <br> `b` <br> `C-b` | left |  |
| `KEY_RIGHT` <br> `f` <br> `C-f` | right |  |
| `M-<` | first_row | Jump to first row |
| `M->` | last_row | Jump to last row |
| `KEY_NPAGE` | next_page |  |
| `KEY_PPAGE` | prev_page |  |
| `KEY_END` <br> `C-e` | last_col | Jump to last column |
| `KEY_HOME` <br> `C-a` | first_col | Jump to first column |
| `l` | full_width | Toggle: rendering all cells with their full width vs. max_cell_width |
| `+` | inc_width | Increase max_cell_width by one |
| `-` | dec_width | Decrease max_cell_width by one |
| `M-w` | copy_content | Copy output of current command to clipboard |
| `\n` | enter_cell | Enter highlighted cell by appending selector to jq prompt |
| `M-\n` | enter_row | Enter highlighted cell's row by appending selector to jq prompt |
| `w` | copy_cell_content | Copy content of the current cell to clipboard. If content is a string, copy the plain value, not the json representation.  |
| `E` | expand_row | Expand the selected row |
| `e` | expand_col | Expand the selected column |
| `A` | expand_all_rows | Expand all rows by one level |
| `a` | expand_all_cols | Expand all columns by one level |
| `K` | delete_row | Delete the selected row |
| `k` | delete_col | Delete the selected column |
| `m` | select_col | Enter the selected column |
| `s` | sort_by_col | Sort rows by the selected column. Works only for arrays right now.  |
| `x` | hex_signed | Toggle: display integers as sign + 0x + absolute value in hexadecimal |
| `X` | hex_twos_complement | Toggle: display integers as 0x + two's complement in hexadecimal, sign-extended to a common width per column.  |
| `t` | transpose | Toggle: show the rows as columns and the columns as rows. Remembered per jq filter. The filter is not changed, and row and column actions still act on the rows and columns of the data.  |
| `T` | transpose_data | Transpose the data by appending transp to the jq prompt: .[r][c] becomes .[c][r]. Missing cells become null in arrays.  |
| `h` | highlight_cross | Toggle: highlight the row and column of the selected cell with the background color highlight_background.  |
| `C-s` <br> `/` | search_forward | Search forward for plain text in the cells and headers, as you type. Upper and lower case match each other unless the text contains an uppercase letter.  |
| `C-r` <br> `?` | search_backward | Search backward for plain text in the cells and headers, as you type. |

### In Raw View
| Key | Function | Description |
| --- | --- | --- |
| `KEY_UP` <br> `p` <br> `C-p` | up |  |
| `KEY_DOWN` <br> `n` <br> `C-n` | down |  |
| `KEY_LEFT` <br> `b` <br> `C-b` | left |  |
| `KEY_RIGHT` <br> `f` <br> `C-f` | right |  |
| `M-<` | first_line | Jump to first line |
| `M->` | last_line | Jump to last line |
| `KEY_NPAGE` | next_page |  |
| `KEY_PPAGE` | prev_page |  |
| `KEY_HOME` <br> `C-a` | first_col | Scroll back to the start of the lines |
| `\n` | enter | Enter the value under the cursor by appending its selector to jq prompt |
| `M-w` | copy_content | Copy the content as shown to clipboard: pretty-printed json, or the plain value of a string.  |
| `C-s` <br> `/` | search_forward | Search forward for plain text, as you type. Upper and lower case match each other unless the text contains an uppercase letter.  |
| `C-r` <br> `?` | search_backward | Search backward for plain text, as you type. |

### While Searching
| Key | Function | Description |
| --- | --- | --- |
| `C-s` | next | Jump to the next match. With an empty search string, search for the previous search string again. After a failed search, start over from the top.  |
| `C-r` | prev | Jump to the previous match. With an empty search string, search for the previous search string again. After a failed search, start over from the bottom.  |
| `\n` | accept | End the search, leaving the cursor at the match |
| `C-g` <br> `ESC` | cancel | If the search is failing, remove the characters that don't match. Otherwise end the search and move the cursor back to where it started.  |
| `KEY_BACKSPACE` | delete_char | Undo the last step: remove the last character, or go back to the previous match |

## Configuration

The default location for the configuration file is `~/.config/tjex/config.toml`.
An example configuration is automatically created when tjex is run for the first time.

### Key bindings

Key bindings can be customized as illustrated in the example configuration.

Key names follow the curses library's `keyname` function (e.g. `KEY_UP`, `KEY_NPAGE`, `kRIT5` for `C-<right>`, `M-f` for `Alt+f`).
To find the name of a key, press it in tjex and watch the log output:

```shell
# In one terminal:
tjex --logfile=tjex.log []
# In another terminal:
tail -f tjex.log
# Now in the first terminal, press the desired key and look for a line of the form
# DEBUG:tjex:key='...'
```

## Development

```shell
cargo test
```

The integration tests in `tests/cases` replay key presses and compare the resulting screen contents.
Cases that need jaq or gojq are skipped if those are not installed (set `TJEX_REQUIRE_ALL_JQS=1` to fail instead).
To update the expected screens, run `TJEX_UPDATE_CASES=1 cargo test --test integration_test` (optionally with `TJEX_UPDATE_PATTERN=<regex>` to select cases).
The hotkey tables above are checked by `cargo test` as well; regenerate them with `TJEX_UPDATE_README=1 cargo test --test readme`.

## Alternatives

* [jless](https://github.com/PaulJuliusMartinez/jless) is a command-line json viewer that basically displays the indented and syntax-highlighted json file.
  To get a better overview of the structure, individual objects and arrays can be collapsed or expanded.
* [jnv](https://github.com/ynqa/jnv) provides an interactive jq prompt together with a jless-style viewer.
  However, the prompt is not updated when browsing through the viewer.
* [fx](https://fx.wtf/getting-started) has an interactive mode with a prompt.
  This prompt appears to be limited to path expressions and only influences the cursor position in the displayed json file.
* [nushell](https://www.nushell.sh)'s [explore](https://www.nushell.sh/book/explore.html) command displays data in a tabular form similar to tjex.
  It has a `:try` sub-command that provides a nushell prompt.

## TODO
* Separate persistent command history for TextEditPanel
* Multi-line cells
* Configurable number formatting
  * More precision for small numbers
* Per-panel dirty flag
* Status message animation (for pending jq process)
* Nix flake
* Handle large data sets more gracefully.
  Getting unusably slow is fine, but tjex should never lock up or run out of memory.
  * Option to abort switch from prompt to table.
    Currently, tjex waits for the jq call to finish and there is no way to abort.
  * Option to toggle between global / local formatting
* `--watch` option to automatically re-run filter.
