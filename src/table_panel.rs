//! Scrollable table view.

use crate::bindings::KeyBindings;
use crate::error::{Result, TjexError};
use crate::json_table::{IntFormat, Table, TableKey};
use crate::point::Point;
use crate::screen::{A_BOLD, A_REVERSE, Region, Screen};

/// Cursor position and scroll offset of a [`TablePanel`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableState {
    pub cursor: Point,
    pub content_base: Point,
}

impl TableState {
    pub fn row_only(self) -> TableState {
        TableState {
            cursor: self.cursor.with_x(0),
            content_base: self.content_base.with_x(0),
        }
    }

    pub fn col_only(self) -> TableState {
        TableState {
            cursor: self.cursor.with_y(0),
            content_base: self.content_base.with_y(0),
        }
    }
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
    DeleteRow,
    DeleteCol,
    SelectCol,
    SortByCol,
    HexSigned,
    HexTwosComplement,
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
    b
}

pub struct TablePanel {
    max_cell_width_override: Option<i32>,
    default_max_cell_width: i32,
    full_cell_width: bool,
    int_format: IntFormat,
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
            table: Table::default(),
            offsets: Vec::new(),
            content_offset: Point::new(1, 0),
            cursor: Point::ZERO,
            region: Region::default(),
            content_region: Region::default(),
            row_header_region: Region::default(),
            col_header_region: Region::default(),
            active: false,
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

    pub fn update(&mut self, table: Table, state: Option<TableState>) {
        self.table = table;
        self.table.set_int_format(self.int_format);
        self.relayout(state);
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
                self.cursor = state.cursor;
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

    pub fn state(&self) -> TableState {
        TableState {
            cursor: self.cursor,
            content_base: self.content_region.offset,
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

        for i in rows {
            let row = &table.content[&table.row_keys[i]];
            for j in cols.clone() {
                if let Some(cell) = row.get(&table.col_keys[j]) {
                    table.col_formatters[j + 1].draw(
                        cell,
                        screen,
                        &self.content_region,
                        Point::new(i as i32, self.offsets[j]),
                        max_width,
                        0,
                        false,
                    );
                }
            }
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

    fn propagate_content_base(&mut self) {
        self.row_header_region.offset = self.content_region.offset.with_x(0);
        self.col_header_region.offset = self.content_region.offset.with_y(0);
    }

    pub fn row_key(&self) -> Result<&TableKey> {
        self.table
            .row_keys
            .get(self.cursor.y as usize)
            .ok_or_else(empty_table)
    }

    pub fn col_key(&self) -> Result<&TableKey> {
        self.table
            .col_keys
            .get(self.cursor.x as usize)
            .ok_or_else(empty_table)
    }

    /// Perform a table-local action. Returns `false` if `action` is not
    /// handled by the table panel itself.
    pub fn do_action(&mut self, action: TableAction) -> bool {
        use TableAction::*;
        match action {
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
