//! Navigating a table without having its cells: the cursor, scrolling and the
//! view settings, given only the table's [`TableShape`].
//!
//! The terminal's [`crate::table_panel::TablePanel`] builds on this, and so do
//! frontends that keep the table elsewhere (such as the browser version in
//! `web/`, whose table is in a Web Worker).

use serde::{Deserialize, Serialize};

use crate::json_table::IntFormat;
use crate::point::Point;
use crate::table_panel::TableAction;

/// How a table is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableView {
    pub int_format: IntFormat,
    pub transposed: bool,
    /// `None` shows cells in full width.
    pub max_cell_width: Option<i32>,
}

/// Number of rows and column widths of a table on screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableShape {
    /// The view that the shape is for.
    pub view: TableView,
    pub rows: usize,
    /// Width of the row headers, followed by the width of each column.
    pub widths: Vec<i32>,
}

/// Cursor position, scroll offset and orientation of a table, remembered per
/// jq filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableState {
    /// Selected cell in data coordinates: `y` is the row of the JSON value,
    /// `x` its column, whether or not the table is transposed.
    pub cursor: Point,
    /// Scroll offset on screen (rows, characters), in units of
    /// [`TableNav::cell`].
    pub content_base: Point,
    pub transposed: bool,
    /// The cursor was scrolled off the screen (see [`TableNav::free_scroll`]).
    pub free: bool,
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

/// Result of [`TableNav::do_action`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavResult {
    Done,
    /// The view changed: [`TableNav::set_shape`] has to be called with the
    /// table's shape in the new view.
    Layout,
    /// Not an action of the table view itself.
    Unhandled,
}

/// Where to scroll once the shape of a new layout is known.
#[derive(Clone, Copy, Debug)]
struct Restore {
    base: Point,
    /// Don't scroll on to the cursor if it is not visible there.
    keep: bool,
}

#[derive(Clone, Debug)]
pub struct TableNav {
    max_cell_width_override: Option<i32>,
    default_max_cell_width: i32,
    full_cell_width: bool,
    int_format: IntFormat,
    transposed: bool,
    /// Highlight the cursor's row and column (`h`).
    pub highlight_cross: bool,
    /// Whether the table has the focus (and so shows the cursor).
    pub active: bool,
    /// Units per row and character that sizes and scroll offsets are given
    /// in: 1 in the terminal, more to scroll by fractions of a cell.
    pub cell: Point,
    /// The user can scroll the cursor off the screen; only moving the cursor
    /// scrolls back to it.
    pub free_scroll: bool,
    /// Size on screen, including the headers.
    pub size: Point,
    rows: i32,
    cols: i32,
    /// Start of each column (in characters), followed by the end of the last
    /// one.
    pub(crate) offsets: Vec<i32>,
    /// Rows and characters taken by the headers.
    pub(crate) content_offset: Point,
    /// Selected cell on screen.
    pub cursor: Point,
    /// Scroll offset.
    pub(crate) base: Point,
    /// The rest of the layout is outdated until the next `set_shape`.
    awaiting: Option<Restore>,
    /// Position of the next `recenter` in its center / top / bottom cycle.
    pub(crate) recenter_step: u8,
    /// Position of the next `recenter_horizontal` in its center / left / right cycle.
    recenter_x_step: u8,
    /// The cell or header of the current search match (see
    /// [`crate::json_table::Table::search`]).
    pub search_match: Option<Point>,
}

impl TableNav {
    pub fn new(default_max_cell_width: i32) -> Self {
        TableNav {
            max_cell_width_override: None,
            default_max_cell_width,
            full_cell_width: false,
            int_format: IntFormat::Decimal,
            transposed: false,
            highlight_cross: false,
            active: false,
            cell: Point::new(1, 1),
            free_scroll: false,
            size: Point::ZERO,
            rows: 0,
            cols: 0,
            offsets: Vec::new(),
            content_offset: Point::new(1, 0),
            cursor: Point::ZERO,
            base: Point::ZERO,
            awaiting: None,
            recenter_step: 0,
            recenter_x_step: 0,
            search_match: None,
        }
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

    pub fn transposed(&self) -> bool {
        self.transposed
    }

    /// The current view settings.
    pub fn view(&self) -> TableView {
        TableView {
            int_format: self.int_format,
            transposed: self.transposed,
            max_cell_width: self.max_cell_width(),
        }
    }

    /// Whether the shape for the current view is still missing.
    pub fn awaits_shape(&self) -> bool {
        self.awaiting.is_some()
    }

    /// Height and width of the cells beside the headers.
    fn content_size(&self) -> Point {
        Point::new(
            self.size.y - self.content_offset.y * self.cell.y,
            self.size.x - self.content_offset.x * self.cell.x,
        )
    }

    /// Convert between screen and data coordinates (the conversion is its
    /// own inverse).
    fn to_data(&self, p: Point) -> Point {
        if self.transposed { swap(p) } else { p }
    }

    /// The selected cell in data coordinates.
    pub fn data_cursor(&self) -> Point {
        self.to_data(self.cursor)
    }

    /// Prepare for a new table, given what is remembered for its filter; its
    /// shape has to follow. Without a state it is not transposed.
    pub fn begin(&mut self, state: Option<TableState>) {
        self.transposed = state.is_some_and(|s| s.transposed);
        self.cursor = state.map_or(Point::ZERO, |s| self.to_data(s.cursor));
        self.awaiting = Some(Restore {
            base: state.map_or(Point::ZERO, |s| s.content_base),
            keep: state.is_none_or(|s| s.free),
        });
    }

    /// Lay out the table. Returns `false`, and still waits for a shape, if
    /// `shape` is not for the current view.
    pub fn set_shape(&mut self, shape: &TableShape) -> bool {
        if shape.view != self.view() {
            if self.awaiting.is_none() {
                self.relayout();
            }
            return false;
        }
        let restore = self.awaiting.take();
        self.rows = shape.rows as i32;
        self.cols = (shape.widths.len() as i32 - 1).max(0);
        self.offsets = vec![0];
        let Some((header, widths)) = shape.widths.split_first() else {
            return true;
        };
        for width in widths {
            self.offsets.push(self.offsets.last().unwrap() + width + 1);
        }
        self.content_offset = Point::new(1, header + 1);
        if let Some(restore) = restore {
            self.base = restore.base;
        }
        self.clamp_to_table();
        if restore.is_some_and(|r| !r.keep) {
            self.base = self.showing_cursor();
        }
        true
    }

    /// The view changed: wait for the new shape.
    fn relayout(&mut self) -> NavResult {
        let base = self.awaiting.map_or(self.base, |r| r.base);
        self.awaiting = Some(Restore { base, keep: false });
        NavResult::Layout
    }

    pub fn state(&self) -> TableState {
        let (content_base, free) = match self.awaiting {
            Some(r) => (r.base, self.free_scroll && r.keep),
            None => {
                let off = self.showing_cursor() - self.base;
                // Scroll positions on screen are rounded a little.
                let free = off.y.abs() > self.cell.y / 8 || off.x.abs() > self.cell.x / 8;
                (self.base, self.free_scroll && free)
            }
        };
        TableState {
            cursor: self.data_cursor(),
            content_base,
            transposed: self.transposed,
            free,
        }
    }

    /// The user scrolled the table (with [`Self::free_scroll`]).
    pub fn set_base(&mut self, base: Point) {
        if self.awaiting.is_none() {
            self.base = base;
        }
    }

    pub fn base(&self) -> Point {
        self.base
    }

    fn clamp_to_table(&mut self) {
        self.cursor = Point::new(
            self.cursor.y.min(self.rows - 1).max(0),
            self.cursor.x.min(self.cols - 1).max(0),
        );
    }

    /// The scroll offset closest to the current one that shows the cursor.
    fn showing_cursor(&self) -> Point {
        let mut base = self.base;
        let x = self.cursor.x as usize;
        if self.cols == 0 || x + 1 >= self.offsets.len() {
            return base;
        }
        let Point {
            y: height,
            x: width,
        } = self.content_size();
        let start = self.offsets[x] * self.cell.x;
        let end = (self.offsets[x + 1] - 1) * self.cell.x;
        let top = self.cursor.y * self.cell.y;
        let bottom = top + self.cell.y;
        if end + 1 >= width + base.x {
            base.x = end - width;
        }
        if start < base.x {
            base.x = start;
        }
        if bottom > height + base.y {
            base.y = bottom - height;
        }
        if top < base.y {
            base.y = top;
        }
        base
    }

    /// Keep the cursor in the table and on screen.
    pub fn clamp_cursor(&mut self) {
        self.clamp_to_table();
        match &mut self.awaiting {
            Some(restore) => restore.keep = false,
            None => self.base = self.showing_cursor(),
        }
    }

    /// Select a row and/or column on screen.
    pub fn select(&mut self, row: Option<i32>, col: Option<i32>) {
        self.cursor = Point::new(row.unwrap_or(self.cursor.y), col.unwrap_or(self.cursor.x));
        self.clamp_cursor();
    }

    /// Go back to an earlier cursor and scroll offset in the same view.
    pub fn restore(&mut self, state: TableState) {
        self.cursor = self.to_data(state.cursor);
        self.base = state.content_base;
        self.clamp_cursor();
    }

    /// Show a search match (or none): move the cursor to its cell, or along
    /// its header, and center its row if it is off screen. Horizontally,
    /// scroll only as far as necessary. A column header match doesn't scroll
    /// vertically.
    pub fn show_search_match(&mut self, m: Option<Point>) {
        self.search_match = m;
        let Some(p) = m else {
            return;
        };
        if p.y >= 0 {
            self.cursor.y = p.y;
        }
        if p.x >= 0 {
            self.cursor.x = p.x;
        }
        self.clamp_to_table();
        let height = self.content_size().y.max(self.cell.y);
        let (top, bottom) = (
            self.cursor.y * self.cell.y,
            (self.cursor.y + 1) * self.cell.y,
        );
        if p.y >= 0
            && self.awaiting.is_none()
            && (top < self.base.y || bottom > self.base.y + height)
        {
            let max_y = (self.rows * self.cell.y - height).max(0);
            self.base.y = (top - height / self.cell.y / 2 * self.cell.y).clamp(0, max_y);
        }
        self.clamp_cursor();
    }

    /// Start the `recenter` and `recenter_horizontal` cycles over.
    pub fn reset_recenter(&mut self) {
        self.recenter_step = 0;
        self.recenter_x_step = 0;
    }

    /// Scroll vertically so that the cursor's row is in the middle, at the
    /// top or at the bottom of the screen, depending on `recenter_step`.
    fn recenter(&mut self) {
        let height = self.content_size().y.max(self.cell.y);
        let y = self.cursor.y * self.cell.y;
        let base = match self.recenter_step {
            0 => y - height / self.cell.y / 2 * self.cell.y,
            1 => y,
            _ => y - height + self.cell.y,
        };
        self.base.y = base.max(0);
        self.recenter_step = (self.recenter_step + 1) % 3;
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
        let width = self.content_size().x.max(self.cell.x);
        let start = self.offsets[x] * self.cell.x;
        let col_width = (self.offsets[x + 1] - 1) * self.cell.x - start;
        let base = match self.recenter_x_step {
            0 => start + col_width / 2 - width / 2,
            1 => start,
            _ => start + col_width - width,
        };
        self.base.x = base.max(0);
        self.recenter_x_step = (self.recenter_x_step + 1) % 3;
    }

    /// Perform a table-local action. Without [`Self::free_scroll`], the caller
    /// has to call [`Self::clamp_cursor`] once after every key press.
    pub fn do_action(&mut self, action: TableAction) -> NavResult {
        use TableAction::*;
        if action != Recenter {
            self.recenter_step = 0;
        }
        if action != RecenterHorizontal {
            self.recenter_x_step = 0;
        }
        let page = self.content_size().y / self.cell.y;
        match action {
            Recenter => self.recenter(),
            RecenterHorizontal => self.recenter_horizontal(),
            Up => self.cursor.y -= 1,
            Down => self.cursor.y += 1,
            Left => self.cursor.x -= 1,
            Right => self.cursor.x += 1,
            FirstRow => self.cursor.y = 0,
            LastRow => self.cursor.y = self.rows - 1,
            NextPage => self.cursor.y += page,
            PrevPage => self.cursor.y -= page,
            LastCol => self.cursor.x = self.cols - 1,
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
                return self.relayout();
            }
            Transpose => {
                // Keep the selected cell; scroll only as far as needed to show it.
                self.transposed = !self.transposed;
                self.cursor = swap(self.cursor);
                (self.rows, self.cols) = (self.cols, self.rows);
                self.awaiting = Some(Restore {
                    base: Point::ZERO,
                    keep: false,
                });
                return NavResult::Layout;
            }
            HighlightCross => {
                self.highlight_cross = !self.highlight_cross;
                return NavResult::Done;
            }
            FullWidth => {
                self.full_cell_width = !self.full_cell_width;
                return self.relayout();
            }
            IncWidth | DecWidth => {
                let width = self
                    .max_cell_width_override
                    .unwrap_or(self.default_max_cell_width);
                self.max_cell_width_override = Some(if action == IncWidth {
                    width + 1
                } else {
                    (width - 1).max(1)
                });
                return self.relayout();
            }
            _ => return NavResult::Unhandled,
        }
        if self.free_scroll {
            self.clamp_cursor();
        }
        NavResult::Done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(nav: &TableNav, rows: usize, cols: usize) -> TableShape {
        let (rows, cols) = if nav.transposed() {
            (cols, rows)
        } else {
            (rows, cols)
        };
        TableShape {
            view: nav.view(),
            rows,
            widths: vec![6; cols + 1],
        }
    }

    /// A 100 x 3 table with 11 rows below the column headers, in `cell` units.
    fn tall(cell: i32) -> TableNav {
        let mut nav = TableNav::new(50);
        nav.cell = Point::new(cell, cell);
        nav.size = Point::new(12 * cell, 80 * cell);
        nav.begin(None);
        assert!(nav.set_shape(&shape(&nav, 100, 3)));
        nav
    }

    #[test]
    fn search_matches_off_screen_are_centered() {
        for cell in [1, 1000] {
            let mut nav = tall(cell);
            let base = |nav: &TableNav| nav.base.y / cell;
            nav.show_search_match(Some(Point::new(50, 1)));
            assert_eq!((nav.cursor, base(&nav)), (Point::new(50, 1), 45));
            // Visible: no scrolling.
            nav.show_search_match(Some(Point::new(54, 2)));
            assert_eq!((nav.cursor, base(&nav)), (Point::new(54, 2), 45));
            // Not past the end of the table.
            nav.show_search_match(Some(Point::new(99, 1)));
            assert_eq!(base(&nav), 89);
            nav.show_search_match(Some(Point::new(1, 1)));
            assert_eq!(base(&nav), 0);
            // A column header match doesn't move the cursor vertically, a
            // row header match not horizontally.
            nav.show_search_match(Some(Point::new(-1, 2)));
            assert_eq!((nav.cursor, base(&nav)), (Point::new(1, 2), 0));
            nav.show_search_match(Some(Point::new(70, -1)));
            assert_eq!((nav.cursor, base(&nav)), (Point::new(70, 2), 65));
            assert_eq!(nav.search_match, Some(Point::new(70, -1)));
            nav.show_search_match(None);
            assert_eq!(nav.search_match, None);
        }
    }

    /// A 100 x 30 table in a view of fractional size that scrolls freely.
    fn free() -> TableNav {
        let mut nav = TableNav::new(50);
        nav.cell = Point::new(1000, 1000);
        nav.free_scroll = true;
        nav.size = Point::new(11_400, 50_500);
        nav.begin(None);
        assert!(nav.set_shape(&shape(&nav, 100, 30)));
        nav
    }

    #[test]
    fn scrolls_by_fractions_of_a_cell() {
        let mut nav = free();
        nav.select(Some(50), Some(10));
        // Row 50 ends at the bottom, column 10 (70..76) at the right edge.
        assert_eq!(nav.base(), Point::new(51_000 - 10_400, 76_000 - 43_500));
        nav.do_action(TableAction::Recenter);
        assert_eq!(nav.base().y, 45_000);
        assert!(!nav.state().free);
    }

    #[test]
    fn scrolling_freely() {
        let mut nav = free();
        nav.select(Some(50), None);
        nav.set_base(Point::new(1234, 0));
        let state = nav.state();
        assert!(state.free);
        // Only moving the cursor scrolls back to it.
        nav.do_action(TableAction::HighlightCross);
        assert_eq!(nav.base().y, 1234);
        nav.do_action(TableAction::Up);
        assert_eq!(nav.base().y, 50_000 - 10_400);
        // The scroll offset is restored even if it doesn't show the cursor.
        nav.begin(Some(state));
        assert_eq!(nav.state(), state);
        assert!(nav.set_shape(&shape(&nav, 100, 30)));
        assert_eq!(nav.state(), state);
    }

    #[test]
    fn outdated_shapes_are_rejected() {
        let mut nav = free();
        nav.select(Some(50), Some(3));
        let old = shape(&nav, 100, 30);
        assert_eq!(nav.do_action(TableAction::Transpose), NavResult::Layout);
        assert_eq!(nav.do_action(TableAction::IncWidth), NavResult::Layout);
        assert!(!nav.set_shape(&old));
        assert!(nav.awaits_shape());
        // The cursor already moves in the new orientation.
        nav.do_action(TableAction::LastRow);
        assert_eq!(nav.cursor, Point::new(29, 50));
        assert!(nav.set_shape(&shape(&nav, 100, 30)));
        assert!(!nav.awaits_shape() && !nav.state().free);
        assert_eq!(nav.state().cursor, Point::new(50, 29));
    }
}
