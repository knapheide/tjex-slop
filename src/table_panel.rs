//! Scrollable table view.

use std::ops::{Deref, DerefMut};

use serde::{Deserialize, Serialize};

use crate::bindings::KeyBindings;
use crate::error::Result;
use crate::json_table::{Table, TableKey};
use crate::point::Point;
use crate::screen::{A_BOLD, A_DIM, A_NORMAL, A_REVERSE, Color, Region, Screen};
use crate::search::DEFAULT_SEARCH_BACKGROUND;
pub use crate::table_nav::TableState;
use crate::table_nav::{NavResult, TableNav};

/// Top-left corner marker of the given width, pointing to where the keys of
/// the outer level (the rows of the JSON value) are shown: `VVVV` above the
/// row headers, or `>>>>` towards the column headers if transposed.
pub fn outer_keys_arrow(width: usize, transposed: bool) -> String {
    if transposed { ">" } else { "V" }.repeat(width)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
    Recenter,
    RecenterHorizontal,
    SearchForward,
    SearchBackward,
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

/// A table on screen: draws a [`Table`] that it navigates with a [`TableNav`].
pub struct TablePanel {
    nav: TableNav,
    pub highlight_background: Color,
    /// Background of the current search match.
    pub search_background: Color,
    pub table: Table,
    region: Region,
}

impl Deref for TablePanel {
    type Target = TableNav;
    fn deref(&self) -> &TableNav {
        &self.nav
    }
}

impl DerefMut for TablePanel {
    fn deref_mut(&mut self) -> &mut TableNav {
        &mut self.nav
    }
}

impl TablePanel {
    pub fn new(default_max_cell_width: i32) -> Self {
        TablePanel {
            nav: TableNav::new(default_max_cell_width),
            highlight_background: Color::Ansi(236),
            search_background: DEFAULT_SEARCH_BACKGROUND,
            table: Table::default(),
            region: Region::default(),
        }
    }

    pub fn resize(&mut self, region: Region) {
        self.region = region;
        self.nav.size = region.size;
    }

    /// The cells, below the column headers and right of the row headers.
    fn content_region(&self) -> Region {
        let offset = self.nav.content_offset;
        self.region
            .sub(offset, self.region.size - offset)
            .with_offset(self.nav.base)
    }

    fn row_header_region(&self) -> Region {
        let offset = self.nav.content_offset.with_x(0);
        self.region
            .sub(offset, self.region.size - offset)
            .with_offset(self.nav.base.with_x(0))
    }

    fn col_header_region(&self) -> Region {
        let offset = self.nav.content_offset.with_y(0);
        self.region
            .sub(offset, self.region.size - offset)
            .with_offset(self.nav.base.with_y(0))
    }

    /// Show a new table. Its orientation is taken from `state`; without a
    /// state it is not transposed.
    pub fn update(&mut self, table: Table, state: Option<TableState>) {
        self.table = table;
        self.nav.begin(state);
        self.layout();
    }

    /// Lay out the table for the current view settings.
    pub fn layout(&mut self) {
        self.table.set_view(self.nav.view());
        self.nav.set_shape(&self.table.shape(self.nav.view()));
    }

    pub fn draw(&self, screen: &mut Screen) {
        let table = &self.table;
        let max_width = self.max_cell_width();
        let content_region = self.content_region();
        let row_header_region = self.row_header_region();
        let col_header_region = self.col_header_region();
        let content_offset = self.nav.content_offset;
        let offsets = &self.nav.offsets;
        let base = content_region.offset;
        let n = offsets.len();

        let col_start = offsets
            .iter()
            .position(|&o| o > base.x)
            .unwrap_or(n)
            .saturating_sub(1);
        let col_end = offsets
            .iter()
            .position(|&o| o >= base.x + content_region.width())
            .unwrap_or(n.saturating_sub(1));
        let cols = col_start..col_end.min(table.col_keys.len());
        let rows = (base.y.max(0) as usize)
            ..((base.y + content_region.height()).max(0) as usize).min(table.row_keys.len());

        // Corner between the row and column headers.
        let empty = table.row_keys.is_empty() || table.col_keys.is_empty();
        if !empty && content_offset.y > 0 && content_offset.x > 1 {
            let width = (content_offset.x - 1) as usize;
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
                &col_header_region,
                Point::new(0, offsets[i]),
                max_width,
                A_BOLD,
                true,
            );
        }

        for i in rows.clone() {
            table.col_formatters[0].draw(
                &table.row_headers[i],
                screen,
                &row_header_region,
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
                        &content_region,
                        Point::new(i as i32, offsets[j]),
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
            content_region.chgat(
                screen,
                Point::new(self.cursor.y, offsets[x]),
                table.col_formatters[x + 1].final_width(max_width),
                A_REVERSE,
            );
        }

        if let Some(p) = self.search_match {
            self.draw_search_match(screen, p);
        }
    }

    /// Highlight the cell or header of the current search match.
    fn draw_search_match(&self, screen: &mut Screen, p: Point) {
        let max_width = self.max_cell_width();
        let formatters = &self.table.col_formatters;
        let color = self.search_background;
        if p.x < 0 {
            let Some(formatter) = formatters.first() else {
                return;
            };
            let width = formatter.final_width(max_width);
            (self.row_header_region()).highlight(screen, Point::new(p.y, 0), width, color);
        } else {
            let x = p.x as usize;
            let (Some(&offset), Some(formatter)) = (self.offsets.get(x), formatters.get(x + 1))
            else {
                return;
            };
            let width = formatter.final_width(max_width);
            let region = if p.y < 0 {
                self.col_header_region()
            } else {
                self.content_region()
            };
            region.highlight(screen, Point::new(p.y.max(0), offset), width, color);
        }
    }

    /// Give the cursor's row and column (on screen), including their
    /// headers, empty cells and the gaps between cells, the highlight
    /// background. `rows` are the visible rows.
    fn draw_highlight_cross(&self, screen: &mut Screen, rows: std::ops::Range<usize>) {
        let content_region = self.content_region();
        let bg = self.highlight_background;
        let x = self.cursor.x as usize;
        let col_start = self.offsets[x];
        let col_width = self.offsets[x + 1] - col_start - 1;
        let y = self.cursor.y;

        // Row header including the gap to the first column, then all columns.
        let header_width = self.nav.content_offset.x;
        self.row_header_region()
            .set_background(screen, Point::new(y, 0), header_width, bg);
        let row_width = self.offsets[self.table.col_keys.len()] - 1;
        content_region.set_background(screen, Point::new(y, 0), row_width, bg);

        self.col_header_region()
            .set_background(screen, Point::new(0, col_start), col_width, bg);
        for i in rows {
            content_region.set_background(screen, Point::new(i as i32, col_start), col_width, bg);
        }
    }

    /// Key of the selected row of the data (a column on screen if transposed).
    pub fn row_key(&self) -> Result<&TableKey> {
        self.table.keys_at(self.data_cursor()).map(|(row, _)| row)
    }

    /// Key of the selected column of the data (a row on screen if transposed).
    pub fn col_key(&self) -> Result<&TableKey> {
        self.table.keys_at(self.data_cursor()).map(|(_, col)| col)
    }

    /// Perform a table-local action. Returns `false` if `action` is not
    /// handled by the table panel itself.
    pub fn do_action(&mut self, action: TableAction) -> bool {
        match self.nav.do_action(action) {
            NavResult::Done => true,
            NavResult::Layout => {
                self.layout();
                true
            }
            NavResult::Unhandled => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json_table::json_to_table;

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
        let height = p.content_region().height();
        for _ in 0..50 {
            act(&mut p, TableAction::Down);
        }
        let y = p.cursor.y;
        let expected = [y - height / 2, y, y - height + 1, y - height / 2];
        for base in expected {
            act(&mut p, TableAction::Recenter);
            assert_eq!(p.cursor.y, y);
            assert_eq!(p.content_region().offset.y, base);
            assert_eq!(p.row_header_region().offset.y, base);
        }
    }

    #[test]
    fn recenter_restarts_after_other_actions() {
        let mut p = panel(100, 2, Point::new(12, 40));
        let height = p.content_region().height();
        for _ in 0..50 {
            act(&mut p, TableAction::Down);
        }
        act(&mut p, TableAction::Recenter);
        act(&mut p, TableAction::Recenter);
        act(&mut p, TableAction::Down);
        act(&mut p, TableAction::Recenter);
        assert_eq!(p.content_region().offset.y, p.cursor.y - height / 2);
        act(&mut p, TableAction::Recenter);
        act(&mut p, TableAction::RecenterHorizontal);
        act(&mut p, TableAction::Recenter);
        assert_eq!(p.content_region().offset.y, p.cursor.y - height / 2);
        act(&mut p, TableAction::Recenter);
        p.reset_recenter();
        act(&mut p, TableAction::Recenter);
        assert_eq!(p.content_region().offset.y, p.cursor.y - height / 2);
    }

    #[test]
    fn recenter_near_the_start_stays_in_range() {
        let mut p = panel(100, 2, Point::new(12, 40));
        act(&mut p, TableAction::Down);
        for _ in 0..3 {
            act(&mut p, TableAction::Recenter);
            assert_eq!(
                p.content_region().offset.y,
                if p.recenter_step == 2 { 1 } else { 0 }
            );
            assert_eq!(p.cursor.y, 1);
        }
    }

    #[test]
    fn recenter_horizontal_cycles_center_left_right() {
        let mut p = panel(3, 30, Point::new(10, 40));
        let width = p.content_region().width();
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
            assert_eq!(p.content_region().offset.x, base);
            assert_eq!(p.col_header_region().offset.x, base);
        }
    }

    #[test]
    fn recenter_horizontal_keeps_wide_columns_left_aligned() {
        let mut p = panel(3, 30, Point::new(10, 6));
        act(&mut p, TableAction::Right);
        let start = p.offsets[1];
        assert!(p.offsets[2] - start - 1 > p.content_region().width());
        for _ in 0..3 {
            act(&mut p, TableAction::RecenterHorizontal);
            assert_eq!(p.content_region().offset.x, start);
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
