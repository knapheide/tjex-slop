# Tabular Json EXplorer

Navigate through complex json files by interactively building up a [jq](https://jqlang.org) filter.

**[▶ Try it in your browser with example data][try]**: nothing to install, and the data stays in the page (see [web/](web/README.md)).

[try]: https://knapheide.github.io/tjex-slop/#s=fZTdbqMwEIVfBc01IEOBJL5rVamVNv2R2lWlraOVC9OUjWOztunPRjxHH2hfbGWn3RCa5C5imDnfnDNkBc9AkxAkXyJQMHzZCIx_GSUhhMdaWNRAIYYQjGh1A_SRC4O-hAbo_Wp3p8VXCxRWDJSuUBsG9J7JYMWgrhjQhJAkZFC2xqolagaUwXHFGYQMGsFLrPyjlKRFlCQRSdcV7putbjFkYJXlggGdFHEaMqgtLj9lAidkFq0fcn55Fp18jnCw_umJ5sYET7Wcoy_8tm-Oy01qZW1_Nrou3ZtZnDstPl_PhgfX5zsqpTSDmftVe-UVA4GSAS1IyODFNZOuC4c815fT6Or4W5SRgmwzXfFF0HCJIsjI3_eP6gfYkCsdbWEpvtjHsoHZRXM2_R7dRWk-QLlTqgrmosVDDON40jenJy9bIbqZV-tFng4jP9O8xL2h5_3Q12e3ST1L4yI_FPvJ9Da6GEfZYLFzfA0elLDBxbi3Wupd2lqOxP4YNhYv0eq69E1_alnutjtzcxzveIfXN9fRdZIOgG64rBreoA7-1z6Y8q9I4y0i7o6xfsYtlN3WHw2tn9ayNXutnxz43ookLrycKVUrLQMakTg5FMXN9DTKhhd2qvkL6sCIusIwMOrRRqVQpn9w2dCAJI-zLQcqP2RPFDnpvhqRDY244HrONdp9XiRb_z3O3Z4XpL-2g5DKrtcruSxRCKyCh7dgI9gxOQuZ9NfE17T42ihtB6pH5JZMKCGUkB9e_xm1qZXby0f5hOXCtEu30zjLilGWkdHRiEzyPCmSvOugm3X_AA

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
`C-s` (or `/`) searches the table or raw view for plain text as you type, `C-r` backwards, like Emacs' incremental search.
When you are done, exit with `C-q` or `q` (`q` only outside the prompt).

Press `?` (or `F1` / `M-?`, which also work in the prompt) to show an overlay with the hotkeys that are available right now.
For a full list of hotkeys, look at the example configuration in `~/.config/tjex/config.toml` (or `$XDG_CONFIG_HOME/tjex/config.toml`) which is automatically generated upon first invocation of tjex.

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

### In the browser

`web/` builds a single self-contained HTML file that runs tjex (with jaq instead of jq) entirely in the browser, via WebAssembly.
Try it at <https://knapheide.github.io/tjex-slop/>, or see [web/README.md](web/README.md).

### With nix

The flake's package comes with [jaq](https://github.com/01mf02/jaq) and uses it by default.
A jaq that is already on your `PATH` takes precedence.
To use jq (or gojq) instead, install it and set `jq_command = "jq"` in the config.

Run tjex without installing it:

```shell
nix run github:knapheide/tjex -- example.json
```

With [home-manager](https://github.com/nix-community/home-manager), add the flake as an input `tjex` and use its module:

```nix
imports = [ inputs.tjex.homeManagerModules.default ];
programs.tjex = {
  enable = true;
  settings.start_at_prompt = true; # written to config.toml
  functions = "def total(f): map(f) | add;"; # written to functions.jq
};
```

### Using the tjex builtins in plain jq

Filters built by tjex can use its builtins, e.g. `expand("a")` from the expand hotkeys.
They live in the jq module [`jq/tjex.jq`](jq/tjex.jq), which works with jq, jaq and gojq.
tjex keeps an up-to-date copy in `~/.local/share/tjex/tjex.jq` (or `$XDG_DATA_HOME/tjex/tjex.jq`), so linking that into jq's module directory makes it available everywhere and keeps it in sync with tjex:

```shell
mkdir -p ~/.jq && ln -sf ~/.local/share/tjex/tjex.jq ~/.jq/tjex.jq
```

```shell
jq 'include "tjex"; expand("a")' example.json
```

This needs `~/.jq` to be a directory.
If you use `~/.jq` as a file instead, pass the directory explicitly: `jq -L ~/.local/share/tjex 'include "tjex"; …'`.
`tjex --print-module` prints the module, if you would rather keep your own copy.
tjex from the nix flake does not write `~/.local/share/tjex/tjex.jq`; its home-manager module links the module to `~/.jq/tjex.jq` instead.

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
| `?` <br> `KEY_F(1)` <br> `M-?` | help | Show the hotkeys that are available right now |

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
| `C-l` | recenter | Scroll so that the selected row is in the middle of the screen. Repeat to move it to the top, then to the bottom.  |
| `M-l` | recenter_horizontal | Scroll so that the selected column is in the middle of the screen. Repeat to move it to the left edge, then to the right edge.  |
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
| `C-r` | search_backward | Search backward for plain text in the cells and headers, as you type. |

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
| `C-l` | recenter | Scroll so that the cursor line is in the middle of the screen. Repeat to move it to the top, then to the bottom.  |
| `KEY_HOME` <br> `C-a` | first_col | Scroll back to the start of the lines |
| `\n` | enter | Enter the value under the cursor by appending its selector to jq prompt |
| `M-w` | copy_content | Copy the content as shown to clipboard: pretty-printed json, or the plain value of a string.  |
| `C-s` <br> `/` | search_forward | Search forward for plain text, as you type. Upper and lower case match each other unless the text contains an uppercase letter.  |
| `C-r` | search_backward | Search backward for plain text, as you type. |

### While Searching
| Key | Function | Description |
| --- | --- | --- |
| `C-s` | next | Jump to the next match. With an empty search string, search for the previous search string again. After a failed search, start over from the top.  |
| `C-r` | prev | Jump to the previous match. With an empty search string, search for the previous search string again. After a failed search, start over from the bottom.  |
| `\n` | accept | End the search, leaving the cursor at the match |
| `C-g` <br> `ESC` | cancel | If the search is failing, remove the characters that don't match. Otherwise end the search and move the cursor back to where it started.  |
| `KEY_BACKSPACE` | delete_char | Undo the last step: remove the last character, or go back to the previous match |

### In Help
| Key | Function | Description |
| --- | --- | --- |
| `KEY_UP` <br> `p` <br> `C-p` | up |  |
| `KEY_DOWN` <br> `n` <br> `C-n` | down |  |
| `KEY_NPAGE` | next_page |  |
| `KEY_PPAGE` | prev_page |  |
| `M-<` <br> `KEY_HOME` | first | Jump to the top |
| `M->` <br> `KEY_END` | last | Jump to the bottom |
| `ESC` <br> `q` <br> `?` <br> `KEY_F(1)` <br> `M-?` | close | Close the help overlay |

## Configuration

The default location for the configuration file is `$XDG_CONFIG_HOME/tjex/config.toml`, or `~/.config/tjex/config.toml` if `XDG_CONFIG_HOME` is not set.
If that file does not exist but `~/.config/tjex/config.toml` does, the latter is used.
A different file can be given with `--config`.
An example configuration is automatically created when tjex is run for the first time.

### Custom jq functions

Define your own jq functions in `functions.jq`, in the same directory as the configuration file:

```jq
# ~/.config/tjex/functions.jq
def total(f): map(f) | add;
```

They can then be used in the prompt, e.g. `total(.price)`.
After editing the file, press `g` (reload) to re-run the current filter with the new definitions.
If the file contains an error, all filters fail with jq's error message until it is fixed.
tjex's own builtins (e.g. `expand`) take precedence over functions with the same name and number of arguments.

To use a different file, set `functions_file` in the configuration.
To run a filter that uses your functions in plain jq, include the file there, too:

```shell
jq -L ~/.config/tjex 'include "functions"; total(.price)' example.json
```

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
