//! Scrollable table view.

use crate::bindings::KeyBindings;
use crate::error::{Result, TjexError};
use crate::json_table::{IntFormat, Table, TableKey};
use crate::point::Point;
use crate::screen::{A_BOLD, A_DIM, A_NORMAL, A_REVERSE, Color, Region, Screen};
use crate::search::{DEFAULT_SEARCH_BACKGROUND, Matcher, Searchable};

/// Cursor position, scroll offset and orientation of a [`TablePanel`],
/// remembered per jq filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableState {
    /// Selected cell in data coordinates: `y` is the row of the JSON value,
    /// `x` its column, whether or not the table is transposed.
    pub cursor: Point,
    /// Scroll offset on screen (rows, characters).
    pub content_base: Point,
    pub transposed: bool,
}

impl TableState {
    /// Keep only the data row of the cursor (and the matching scroll offset).
    pub fn row_only(self) -> TableState {
        TableState {
            cursor: self.cursor.with_x(0),
            content_base: if self.transposed {
                self.content_base.with_y(0)
            } else {
                self.content_base.with_x(0)
            },
            ..self
        }
    }

    /// Keep only the data column of the cursor (and the matching scroll offset).
    pub fn col_only(self) -> TableState {
        TableState {
            cursor: self.cursor.with_y(0),
            content_base: if self.transposed {
                self.content_base.with_x(0)
            } else {
                self.content_base.with_y(0)
            },
            ..self
        }
    }
}

/// Swap rows and columns of a position.
fn swap(p: Point) -> Point {
    Point::new(p.x, p.y)
}

/// Top-left corner marker of the given width, pointing to where the keys of
/// the outer level (the rows of the JSON value) are shown: `VVVV` above the
/// row headers, or `>>>>` towards the column headers if transposed.
pub fn outer_keys_arrow(width: usize, transposed: bool) -> String {
    if transposed { ">" } else { "V" }.repeat(width)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAction {
    Up,
    Down,
    Left,
    Right,
    FirstRow,
    LastRow,
    NextPage,
    PrevPage,
    LastCol,
    FirstCol,
    FullWidth,
    IncWidth,
    DecWidth,
    CopyContent,
    EnterCell,
    EnterRow,
    CopyCellContent,
    ExpandRow,
    ExpandCol,
    ExpandAllRows,
    ExpandAllCols,
    DeleteRow,
    DeleteCol,
    SelectCol,
    SortByCol,
    HexSigned,
    HexTwosComplement,
    Transpose,
    TransposeData,
    HighlightCross,
    SearchForward,
    SearchBackward,
    Recenter,
    RecenterHorizontal,
}

pub fn table_bindings() -> KeyBindings<TableAction> {
    use TableAction::*;
    let mut b = KeyBindings::default();
    b.add(&["KEY_UP", "p", "C-p"], "up", None, Up);
    b.add(&["KEY_DOWN", "n", "C-n"], "down", None, Down);
    b.add(&["KEY_LEFT", "b", "C-b"], "left", None, Left);
    b.add(&["KEY_RIGHT", "f", "C-f"], "right", None, Right);
    b.add(&["M-<"], "first_row", Some("Jump to first row"), FirstRow);
    b.add(&["M->"], "last_row", Some("Jump to last row"), LastRow);
    b.add(&["KEY_NPAGE"], "next_page", None, NextPage);
    b.add(&["KEY_PPAGE"], "prev_page", None, PrevPage);
    b.add(
        &["C-l"],
        "recenter",
        Some(
            "Scroll so that the selected row is in the middle of the screen.\n\
             Repeat to move it to the top, then to the bottom.\n",
        ),
        Recenter,
    );
    b.add(
        &["M-l"],
        "recenter_horizontal",
        Some(
            "Scroll so that the selected column is in the middle of the screen.\n\
             Repeat to move it to the left edge, then to the right edge.\n",
        ),
        RecenterHorizontal,
    );
    b.add(
        &["KEY_END", "C-e"],
        "last_col",
        Some("Jump to last column"),
        LastCol,
    );
    b.add(
        &["KEY_HOME", "C-a"],
        "first_col",
        Some("Jump to first column"),
        FirstCol,
    );
    b.add(
        &["l"],
        "full_width",
        Some("Toggle: rendering all cells with their full width vs. max_cell_width"),
        FullWidth,
    );
    b.add(
        &["+"],
        "inc_width",
        Some("Increase max_cell_width by one"),
        IncWidth,
    );
    b.add(
        &["-"],
        "dec_width",
        Some("Decrease max_cell_width by one"),
        DecWidth,
    );
    b.add(
        &["M-w"],
        "copy_content",
        Some("Copy output of current command to clipboard"),
        CopyContent,
    );
    b.add(
        &["\n"],
        "enter_cell",
        Some("Enter highlighted cell by appending selector to jq prompt"),
        EnterCell,
    );
    b.add(
        &["M-\n"],
        "enter_row",
        Some("Enter highlighted cell's row by appending selector to jq prompt"),
        EnterRow,
    );
    b.add(
        &["w"],
        "copy_cell_content",
        Some(
            "Copy content of the current cell to clipboard.\n\
             If content is a string, copy the plain value, not the json representation.\n",
        ),
        CopyCellContent,
    );
    b.add(
        &["E"],
        "expand_row",
        Some("Expand the selected row"),
        ExpandRow,
    );
    b.add(
        &["e"],
        "expand_col",
        Some("Expand the selected column"),
        ExpandCol,
    );
    b.add(
        &["A"],
        "expand_all_rows",
        Some("Expand all rows by one level"),
        ExpandAllRows,
    );
    b.add(
        &["a"],
        "expand_all_cols",
        Some("Expand all columns by one level"),
        ExpandAllCols,
    );
    b.add(
        &["K"],
        "delete_row",
        Some("Delete the selected row"),
        DeleteRow,
    );
    b.add(
        &["k"],
        "delete_col",
        Some("Delete the selected column"),
        DeleteCol,
    );
    b.add(
        &["m"],
        "select_col",
        Some("Enter the selected column"),
        SelectCol,
    );
    b.add(
        &["s"],
        "sort_by_col",
        Some("Sort rows by the selected column.\nWorks only for arrays right now.\n"),
        SortByCol,
    );
    b.add(
        &["x"],
        "hex_signed",
        Some("Toggle: display integers as sign + 0x + absolute value in hexadecimal"),
        HexSigned,
    );
    b.add(
        &["X"],
        "hex_twos_complement",
        Some(
            "Toggle: display integers as 0x + two's complement in hexadecimal,\n\
             sign-extended to a common width per column.\n",
        ),
        HexTwosComplement,
    );
    b.add(
        &["t"],
        "transpose",
        Some(
            "Toggle: show the rows as columns and the columns as rows.\n\
             Remembered per jq filter. The filter is not changed, and row and\n\
             column actions still act on the rows and columns of the data.\n",
        ),
        Transpose,
    );
    b.add(
        &["T"],
        "transpose_data",
        Some(
            "Transpose the data by appending transp to the jq prompt:\n\
             .[r][c] becomes .[c][r]. Missing cells become null in arrays.\n",
        ),
        TransposeData,
    );
    b.add(
        &["h"],
        "highlight_cross",
        Some(
            "Toggle: highlight the row and column of the selected cell with the\n\
             background color highlight_background.\n",
        ),
        HighlightCross,
    );
    b.add(
        &["C-s", "/"],
        "search_forward",
        Some(
            "Search forward for plain text in the cells and headers, as you type.\n\
             Upper and lower case match each other unless the text contains an uppercase letter.\n",
        ),
        SearchForward,
    );
    b.add(
        &["C-r"],
        "search_backward",
        Some("Search backward for plain text in the cells and headers, as you type."),
        SearchBackward,
    );
    b
}

pub struct TablePanel {
    max_cell_width_override: Option<i32>,
    default_max_cell_width: i32,
    full_cell_width: bool,
    int_format: IntFormat,
    /// Highlight the cursor's row and column (`h`).
    pub highlight_cross: bool,
    pub highlight_background: Color,
    /// Background of the current search match.
    pub search_background: Color,
    /// Current search match, in [`Searchable`] positions.
    search_match: Option<Point>,
    pub table: Table,
    /// Start of each column, followed by the end of the last one.
    offsets: Vec<i32>,
    content_offset: Point,
    pub cursor: Point,
    region: Region,
    content_region: Region,
    row_header_region: Region,
    col_header_region: Region,
    pub active: bool,
    /// Position of the next `recenter` in its center / top / bottom cycle.
    recenter_step: u8,
    /// Position of the next `recenter_horizontal` in its center / left / right cycle.
    recenter_x_step: u8,
}

fn empty_table() -> TjexError {
    TjexError::new("Table is empty")
}

impl TablePanel {
    pub fn new(default_max_cell_width: i32) -> Self {
        TablePanel {
            max_cell_width_override: None,
            default_max_cell_width,
            full_cell_width: false,
            int_format: IntFormat::Decimal,
            highlight_cross: false,
            highlight_background: Color::Ansi(236),
            search_background: DEFAULT_SEARCH_BACKGROUND,
            search_match: None,
            table: Table::default(),
            offsets: Vec::new(),
            content_offset: Point::new(1, 0),
            cursor: Point::ZERO,
            region: Region::default(),
            content_region: Region::default(),
            row_header_region: Region::default(),
            col_header_region: Region::default(),
            active: false,
            recenter_step: 0,
            recenter_x_step: 0,
        }
    }

    pub fn resize(&mut self, region: Region) {
        self.region = region;
        let co = self.content_offset;
        self.row_header_region = region
            .sub(co.with_x(0), region.size - co.with_x(0))
            .with_offset(self.row_header_region.offset);
        self.col_header_region = region
            .sub(co.with_y(0), region.size - co.with_y(0))
            .with_offset(self.col_header_region.offset);
        self.content_region = region
            .sub(co, region.size - co)
            .with_offset(self.content_region.offset);
    }

    pub fn max_cell_width(&self) -> Option<i32> {
        if self.full_cell_width {
            None
        } else {
            Some(
                self.max_cell_width_override
                    .unwrap_or(self.default_max_cell_width),
            )
        }
    }

    /// Show a new (untransposed) table. Its orientation is taken from
    /// `state`; without a state it is not transposed.
    pub fn update(&mut self, table: Table, state: Option<TableState>) {
        self.search_match = None;
        self.table = table;
        self.table.set_int_format(self.int_format);
        if state.is_some_and(|s| s.transposed) {
            self.table = self.table.transposed();
        }
        self.relayout(state);
    }

    pub fn transposed(&self) -> bool {
        self.table.transposed
    }

    /// Convert between screen and data coordinates (the conversion is its
    /// own inverse).
    fn to_data(&self, p: Point) -> Point {
        if self.transposed() { swap(p) } else { p }
    }

    fn relayout(&mut self, state: Option<TableState>) {
        let max_width = self.max_cell_width();
        self.offsets = vec![0];
        for formatter in self.table.col_formatters.iter().skip(1) {
            let last = *self.offsets.last().unwrap();
            self.offsets
                .push(last + formatter.final_width(max_width) + 1);
        }

        let Some(header_formatter) = self.table.col_formatters.first() else {
            return;
        };
        self.content_offset = Point::new(1, header_formatter.final_width(max_width) + 1);
        self.resize(self.region);
        match state {
            Some(state) => {
                self.cursor = self.to_data(state.cursor);
                self.content_region.offset = state.content_base;
                self.clamp_cursor();
            }
            None => {
                self.cursor = Point::ZERO;
                self.content_region.offset = Point::ZERO;
            }
        }
        self.propagate_content_base();
    }

    /// Go back to an earlier cursor and scroll position of the same table.
    pub fn set_state(&mut self, state: TableState) {
        self.cursor = self.to_data(state.cursor);
        self.content_region.offset = state.content_base;
        self.clamp_cursor();
    }

    pub fn state(&self) -> TableState {
        TableState {
            cursor: self.to_data(self.cursor),
            content_base: self.content_region.offset,
            transposed: self.transposed(),
        }
    }

    pub fn draw(&self, screen: &mut Screen) {
        let table = &self.table;
        let max_width = self.max_cell_width();
        let base = self.content_region.offset;
        let n = self.offsets.len();

        let col_start = self
            .offsets
            .iter()
            .position(|&o| o > base.x)
            .unwrap_or(n)
            .saturating_sub(1);
        let col_end = self
            .offsets
            .iter()
            .position(|&o| o >= base.x + self.content_region.width())
            .unwrap_or(n.saturating_sub(1));
        let cols = col_start..col_end.min(table.col_keys.len());
        let rows = (base.y.max(0) as usize)
            ..((base.y + self.content_region.height()).max(0) as usize).min(table.row_keys.len());

        // Corner between the row and column headers.
        let empty = table.row_keys.is_empty() || table.col_keys.is_empty();
        if !empty && self.content_offset.y > 0 && self.content_offset.x > 1 {
            let width = (self.content_offset.x - 1) as usize;
            self.region.putstr(
                screen,
                Point::ZERO,
                &outer_keys_arrow(width, self.transposed()),
                A_DIM,
            );
        }

        for i in cols.clone() {
            table.col_formatters[i + 1].draw(
                &table.col_headers[i],
                screen,
                &self.col_header_region,
                Point::new(0, self.offsets[i]),
                max_width,
                A_BOLD,
                true,
            );
        }

        for i in rows.clone() {
            table.col_formatters[0].draw(
                &table.row_headers[i],
                screen,
                &self.row_header_region,
                Point::new(i as i32, 0),
                max_width,
                A_BOLD,
                false,
            );
        }

        for i in rows.clone() {
            let row = &table.content[&table.row_keys[i]];
            for j in cols.clone() {
                if let Some(cell) = row.get(&table.col_keys[j]) {
                    table.col_formatters[j + 1].draw(
                        cell,
                        screen,
                        &self.content_region,
                        Point::new(i as i32, self.offsets[j]),
                        max_width,
                        A_NORMAL,
                        false,
                    );
                }
            }
        }

        if self.active && self.highlight_cross && !table.col_keys.is_empty() {
            self.draw_highlight_cross(screen, rows);
        }

        if self.active && !table.col_keys.is_empty() {
            let x = self.cursor.x as usize;
            self.content_region.chgat(
                screen,
                Point::new(self.cursor.y, self.offsets[x]),
                table.col_formatters[x + 1].final_width(max_width),
                A_REVERSE,
            );
        }

        if let Some(p) = self.search_match {
            self.draw_search_match(screen, p);
        }
    }

    fn draw_search_match(&self, screen: &mut Screen, p: Point) {
        let max_width = self.max_cell_width();
        let formatters = &self.table.col_formatters;
        let color = self.search_background;
        if p.x < 0 {
            let width = formatters[0].final_width(max_width);
            self.row_header_region
                .highlight(screen, Point::new(p.y, 0), width, color);
        } else {
            let x = p.x as usize;
            let (Some(&offset), Some(formatter)) = (self.offsets.get(x), formatters.get(x + 1))
            else {
                return;
            };
            let width = formatter.final_width(max_width);
            let region = if p.y < 0 {
                &self.col_header_region
            } else {
                &self.content_region
            };
            region.highlight(screen, Point::new(p.y.max(0), offset), width, color);
        }
    }

    /// Give the cursor's row and column (on screen), including their
    /// headers, empty cells and the gaps between cells, the highlight
    /// background. `rows` are the visible rows.
    fn draw_highlight_cross(&self, screen: &mut Screen, rows: std::ops::Range<usize>) {
        let bg = self.highlight_background;
        let x = self.cursor.x as usize;
        let col_start = self.offsets[x];
        let col_width = self.offsets[x + 1] - col_start - 1;
        let y = self.cursor.y;

        // Row header including the gap to the first column, then all columns.
        let header_width = self.content_offset.x;
        self.row_header_region
            .set_background(screen, Point::new(y, 0), header_width, bg);
        let row_width = self.offsets[self.table.col_keys.len()] - 1;
        self.content_region
            .set_background(screen, Point::new(y, 0), row_width, bg);

        self.col_header_region
            .set_background(screen, Point::new(0, col_start), col_width, bg);
        for i in rows {
            self.content_region.set_background(
                screen,
                Point::new(i as i32, col_start),
                col_width,
                bg,
            );
        }
    }

    pub fn clamp_cursor(&mut self) {
        let rows = self.table.row_keys.len() as i32;
        let cols = self.table.col_keys.len() as i32;
        self.cursor = Point::new(
            self.cursor.y.min(rows - 1).max(0),
            self.cursor.x.min(cols - 1).max(0),
        );
        if cols == 0 {
            return;
        }

        let x = self.cursor.x as usize;
        let width = self.content_region.width();
        let height = self.content_region.height();
        let mut base = self.content_region.offset;
        if self.offsets[x + 1] >= width + base.x {
            base.x = self.offsets[x + 1] - 1 - width;
        }
        if self.offsets[x] < base.x {
            base.x = self.offsets[x];
        }
        if self.cursor.y + 1 > height + base.y {
            base.y = self.cursor.y + 1 - height;
        }
        if self.cursor.y < base.y {
            base.y = self.cursor.y;
        }
        self.content_region.offset = base;

        self.propagate_content_base();
    }

    /// Start the `recenter` and `recenter_horizontal` cycles over.
    pub fn reset_recenter(&mut self) {
        self.recenter_step = 0;
        self.recenter_x_step = 0;
    }

    /// Scroll vertically so that the cursor's row is in the middle, at the
    /// top or at the bottom of the screen, depending on `recenter_step`.
    fn recenter(&mut self) {
        let height = self.content_region.height().max(1);
        let y = self.cursor.y;
        let base = match self.recenter_step {
            0 => y - height / 2,
            1 => y,
            _ => y - height + 1,
        };
        self.content_region.offset.y = base.max(0);
        self.recenter_step = (self.recenter_step + 1) % 3;
        self.propagate_content_base();
    }

    /// Scroll horizontally so that the cursor's column is in the middle, at
    /// the left edge or at the right edge of the screen, depending on
    /// `recenter_x_step`. A column wider than the screen stays left-aligned
    /// (see [`Self::clamp_cursor`]).
    fn recenter_horizontal(&mut self) {
        let x = self.cursor.x as usize;
        if x + 1 >= self.offsets.len() {
            return;
        }
        let width = self.content_region.width().max(1);
        let start = self.offsets[x];
        let col_width = self.offsets[x + 1] - start - 1;
        let base = match self.recenter_x_step {
            0 => start + col_width / 2 - width / 2,
            1 => start,
            _ => start + col_width - width,
        };
        self.content_region.offset.x = base.max(0);
        self.recenter_x_step = (self.recenter_x_step + 1) % 3;
        self.propagate_content_base();
    }

    fn propagate_content_base(&mut self) {
        self.row_header_region.offset = self.content_region.offset.with_x(0);
        self.col_header_region.offset = self.content_region.offset.with_y(0);
    }

    /// Key of the selected row of the data (a column on screen if transposed).
    pub fn row_key(&self) -> Result<&TableKey> {
        let cursor = self.to_data(self.cursor);
        let keys = if self.transposed() {
            &self.table.col_keys
        } else {
            &self.table.row_keys
        };
        keys.get(cursor.y as usize).ok_or_else(empty_table)
    }

    /// Key of the selected column of the data (a row on screen if transposed).
    pub fn col_key(&self) -> Result<&TableKey> {
        let cursor = self.to_data(self.cursor);
        let keys = if self.transposed() {
            &self.table.row_keys
        } else {
            &self.table.col_keys
        };
        keys.get(cursor.x as usize).ok_or_else(empty_table)
    }

    /// Perform a table-local action. Returns `false` if `action` is not
    /// handled by the table panel itself.
    pub fn do_action(&mut self, action: TableAction) -> bool {
        use TableAction::*;
        if action != Recenter {
            self.recenter_step = 0;
        }
        if action != RecenterHorizontal {
            self.recenter_x_step = 0;
        }
        match action {
            Recenter => self.recenter(),
            RecenterHorizontal => self.recenter_horizontal(),
            Up => self.cursor += Point::new(-1, 0),
            Down => self.cursor += Point::new(1, 0),
            Left => self.cursor += Point::new(0, -1),
            Right => self.cursor += Point::new(0, 1),
            FirstRow => self.cursor.y = 0,
            LastRow => self.cursor.y = self.table.row_keys.len() as i32 - 1,
            NextPage => self.cursor.y += self.content_region.height(),
            PrevPage => self.cursor.y -= self.content_region.height(),
            LastCol => self.cursor.x = self.table.col_keys.len() as i32 - 1,
            FirstCol => self.cursor.x = 0,
            HexSigned | HexTwosComplement => {
                let format = if action == HexSigned {
                    IntFormat::HexSigned
                } else {
                    IntFormat::HexTwosComplement
                };
                self.int_format = if self.int_format == format {
                    IntFormat::Decimal
                } else {
                    format
                };
                self.table.set_int_format(self.int_format);
                self.relayout(Some(self.state()));
            }
            Transpose => {
                // Keep the selected cell; scroll only as far as needed to show it.
                let state = TableState {
                    content_base: Point::ZERO,
                    ..self.state()
                };
                self.table = self.table.transposed();
                self.relayout(Some(state));
            }
            HighlightCross => self.highlight_cross = !self.highlight_cross,
            SearchForward | SearchBackward => return false,
            FullWidth => {
                self.full_cell_width = !self.full_cell_width;
                self.relayout(Some(self.state()));
            }
            IncWidth => {
                self.max_cell_width_override = Some(
                    self.max_cell_width_override
                        .unwrap_or(self.default_max_cell_width)
                        + 1,
                );
                self.relayout(Some(self.state()));
            }
            DecWidth => {
                self.max_cell_width_override = Some(
                    (self
                        .max_cell_width_override
                        .unwrap_or(self.default_max_cell_width)
                        - 1)
                    .max(1),
                );
                self.relayout(Some(self.state()));
            }
            _ => return false,
        }
        true
    }
}

/// Search positions are cells on screen, with `-1` for the headers: the
/// column headers are row `-1`, the row headers column `-1`. They are
/// numbered row by row, so that a column out of range of a row continues
/// in the next or previous row.
impl TablePanel {
    fn search_width(&self) -> i64 {
        self.table.col_keys.len() as i64 + 1
    }

    fn search_index(&self, p: Point) -> i64 {
        (p.y as i64 + 1) * self.search_width() + p.x as i64 + 1
    }

    fn search_point(&self, index: i64) -> Point {
        let w = self.search_width();
        Point::new((index / w - 1) as i32, (index % w - 1) as i32)
    }

    fn search_text(&self, p: Point) -> Option<String> {
        let table = &self.table;
        let formatters = &table.col_formatters;
        match (p.y, p.x) {
            (-1, -1) => None,
            (-1, x) => {
                Some(formatters[x as usize + 1].search_text(&table.col_headers[x as usize], true))
            }
            (y, -1) => Some(formatters[0].search_text(&table.row_headers[y as usize], true)),
            (y, x) => {
                let cell = table
                    .content
                    .get(&table.row_keys[y as usize])?
                    .get(&table.col_keys[x as usize])?;
                Some(formatters[x as usize + 1].search_text(cell, false))
            }
        }
    }
}

impl Searchable for TablePanel {
    fn search(&self, matcher: &Matcher, from: Point, forward: bool) -> Option<Point> {
        if self.table.col_formatters.is_empty() {
            return None;
        }
        let total = (self.table.row_keys.len() as i64 + 1) * self.search_width();
        let from = self.search_index(from).clamp(0, total);
        let found = |&i: &i64| {
            self.search_text(self.search_point(i))
                .is_some_and(|text| matcher.is_match(&text))
        };
        let index = if forward {
            (from..total).find(found)
        } else {
            (0..(from + 1).min(total)).rev().find(found)
        };
        index.map(|i| self.search_point(i))
    }

    fn search_origin(&self, _forward: bool) -> Point {
        self.cursor
    }

    fn search_bound(&self, forward: bool) -> Point {
        if forward {
            Point::new(-1, -1)
        } else {
            Point::new(
                self.table.row_keys.len() as i32 - 1,
                self.table.col_keys.len() as i32 - 1,
            )
        }
    }

    fn show_match(&mut self, m: Option<(Point, usize)>) {
        self.search_match = m.map(|(p, _)| p);
        if let Some((p, _)) = m {
            if p.y >= 0 {
                self.cursor.y = p.y;
            }
            if p.x >= 0 {
                self.cursor.x = p.x;
            }
            self.center_search_match(p);
        }
    }
}

impl TablePanel {
    /// Center the row of a search match that is off screen, without
    /// scrolling past the end of the table. Horizontally, as for the
    /// cursor, scroll only as far as necessary. A column header match
    /// doesn't scroll vertically.
    fn center_search_match(&mut self, p: Point) {
        let mut base = self.content_region.offset;
        let height = self.content_region.height().max(1);
        if p.y >= 0 && (p.y < base.y || p.y >= base.y + height) {
            let max_y = (self.table.row_keys.len() as i32 - height).max(0);
            base.y = (p.y - height / 2).clamp(0, max_y);
        }
        self.content_region.offset = base;
        // Clamps the cursor and scrolls horizontally to show its column.
        self.clamp_cursor();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json_table::json_to_table;

    fn json_panel(json: &str, size: Point) -> TablePanel {
        let mut p = TablePanel::new(10);
        p.resize(Region::new(Point::ZERO, size));
        p.update(json_to_table(&serde_json::from_str(json).unwrap(), 8), None);
        p
    }

    #[test]
    fn search_centers_rows_off_screen() {
        let rows: Vec<String> = (0..100).map(|i| format!("{{\"a\": {i}}}")).collect();
        // 11 rows of content below the column headers.
        let mut p = json_panel(&format!("[{}]", rows.join(",")), Point::new(12, 30));
        let base = |p: &TablePanel| p.content_region.offset.y;
        p.show_match(Some((Point::new(50, 1), 1)));
        assert_eq!((p.cursor.y, base(&p)), (50, 45));
        // Visible: no scrolling.
        p.show_match(Some((Point::new(54, 1), 1)));
        assert_eq!((p.cursor.y, base(&p)), (54, 45));
        // Not past the end of the table.
        p.show_match(Some((Point::new(99, 1), 1)));
        assert_eq!((p.cursor.y, base(&p)), (99, 89));
        p.show_match(Some((Point::new(1, 1), 1)));
        assert_eq!((p.cursor.y, base(&p)), (1, 0));
        // A column header match doesn't scroll vertically.
        p.show_match(Some((Point::new(99, 1), 1)));
        p.show_match(Some((Point::new(-1, 1), 1)));
        assert_eq!((p.cursor.y, base(&p)), (99, 89));
    }

    #[test]
    fn search_scrolls_columns_only_as_far_as_necessary() {
        let cols: Vec<String> = (0..30).map(|i| format!("\"k{i:02}\": 12345")).collect();
        let mut p = json_panel(&format!("[{{{}}}]", cols.join(",")), Point::new(5, 40));
        let width = p.content_region.width();
        // The column ends at the right edge, as when moving the cursor there.
        p.show_match(Some((Point::new(0, 15), 5)));
        assert_eq!(p.cursor.x, 15);
        assert_eq!(p.content_region.offset.x, p.offsets[16] - 1 - width);
        // Visible: no scrolling.
        let base = p.content_region.offset.x;
        p.show_match(Some((Point::new(0, 14), 5)));
        assert_eq!(p.content_region.offset.x, base);
        // A row header match doesn't scroll horizontally.
        p.show_match(Some((Point::new(0, -1), 1)));
        assert_eq!(p.content_region.offset.x, base);
        p.show_match(Some((Point::new(0, 0), 3)));
        assert_eq!(p.content_region.offset.x, 0);
    }

    /// A panel showing `rows` rows of `cols` columns, 6 characters wide each.
    fn panel(rows: usize, cols: usize, size: Point) -> TablePanel {
        let row: serde_json::Map<String, serde_json::Value> = (0..cols)
            .map(|c| (format!("c{c:04}"), serde_json::json!("xxxxxx")))
            .collect();
        let value = serde_json::Value::Array(vec![serde_json::Value::Object(row); rows]);
        let mut p = TablePanel::new(50);
        p.resize(Region::new(Point::ZERO, size));
        p.update(json_to_table(&value, 8), None);
        p
    }

    /// Perform `action` the way the app does: followed by `clamp_cursor`.
    fn act(p: &mut TablePanel, action: TableAction) {
        p.do_action(action);
        p.clamp_cursor();
    }

    #[test]
    fn recenter_cycles_center_top_bottom() {
        let mut p = panel(100, 2, Point::new(12, 40));
        let height = p.content_region.height();
        for _ in 0..50 {
            act(&mut p, TableAction::Down);
        }
        let y = p.cursor.y;
        let expected = [y - height / 2, y, y - height + 1, y - height / 2];
        for base in expected {
            act(&mut p, TableAction::Recenter);
            assert_eq!(p.cursor.y, y);
            assert_eq!(p.content_region.offset.y, base);
            assert_eq!(p.row_header_region.offset.y, base);
        }
    }

    #[test]
    fn recenter_restarts_after_other_actions() {
        let mut p = panel(100, 2, Point::new(12, 40));
        let height = p.content_region.height();
        for _ in 0..50 {
            act(&mut p, TableAction::Down);
        }
        act(&mut p, TableAction::Recenter);
        act(&mut p, TableAction::Recenter);
        act(&mut p, TableAction::Down);
        act(&mut p, TableAction::Recenter);
        assert_eq!(p.content_region.offset.y, p.cursor.y - height / 2);
        act(&mut p, TableAction::Recenter);
        act(&mut p, TableAction::RecenterHorizontal);
        act(&mut p, TableAction::Recenter);
        assert_eq!(p.content_region.offset.y, p.cursor.y - height / 2);
        act(&mut p, TableAction::Recenter);
        p.reset_recenter();
        act(&mut p, TableAction::Recenter);
        assert_eq!(p.content_region.offset.y, p.cursor.y - height / 2);
    }

    #[test]
    fn recenter_near_the_start_stays_in_range() {
        let mut p = panel(100, 2, Point::new(12, 40));
        act(&mut p, TableAction::Down);
        for _ in 0..3 {
            act(&mut p, TableAction::Recenter);
            assert_eq!(
                p.content_region.offset.y,
                if p.recenter_step == 2 { 1 } else { 0 }
            );
            assert_eq!(p.cursor.y, 1);
        }
    }

    #[test]
    fn recenter_horizontal_cycles_center_left_right() {
        let mut p = panel(3, 30, Point::new(10, 40));
        let width = p.content_region.width();
        for _ in 0..15 {
            act(&mut p, TableAction::Right);
        }
        let x = p.cursor.x as usize;
        let start = p.offsets[x];
        let col_width = p.offsets[x + 1] - start - 1;
        let expected = [
            start + col_width / 2 - width / 2,
            start,
            start + col_width - width,
            start + col_width / 2 - width / 2,
        ];
        for base in expected {
            act(&mut p, TableAction::RecenterHorizontal);
            assert_eq!(p.cursor.x as usize, x);
            assert_eq!(p.content_region.offset.x, base);
            assert_eq!(p.col_header_region.offset.x, base);
        }
    }

    #[test]
    fn recenter_horizontal_keeps_wide_columns_left_aligned() {
        let mut p = panel(3, 30, Point::new(10, 6));
        act(&mut p, TableAction::Right);
        let start = p.offsets[1];
        assert!(p.offsets[2] - start - 1 > p.content_region.width());
        for _ in 0..3 {
            act(&mut p, TableAction::RecenterHorizontal);
            assert_eq!(p.content_region.offset.x, start);
        }
    }

    #[test]
    fn recenter_on_empty_table() {
        let mut p = TablePanel::new(50);
        p.resize(Region::new(Point::ZERO, Point::new(10, 40)));
        p.update(json_to_table(&serde_json::json!([]), 8), None);
        act(&mut p, TableAction::Recenter);
        act(&mut p, TableAction::RecenterHorizontal);
    }
}
