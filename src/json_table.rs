//! Conversion of JSON values into tables.

use std::cmp::Ordering;
use std::collections::HashSet;

use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Result, TjexError};
use crate::json::{Hex, Num, dumps_str, python_float_repr};
use crate::point::Point;
use crate::screen::{
    A_DIM, A_NORMAL, A_UNDERLINE, Attr, COLOR_BLUE, COLOR_GREEN, COLOR_MAGENTA, COLOR_RED,
    COLOR_YELLOW, Region, Screen, color_pair,
};
use crate::search::Matcher;
use crate::table_nav::{TableShape, TableView};

/// Key of a table row or column.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TableKey {
    /// The row / column showing the value itself.
    Undefined,
    Int(usize),
    Str(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct StringCell {
    pub s: String,
    /// Length in characters
    pub len: usize,
    pub color: Option<u8>,
    pub fixed_width: bool,
    pub attr: Attr,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TableCell {
    Str(StringCell),
    Num(Num),
}

fn string_cell(s: &str, color: Option<u8>, fixed_width: bool, attr: Attr) -> TableCell {
    TableCell::Str(StringCell {
        s: s.to_string(),
        len: s.chars().count(),
        color,
        fixed_width,
        attr,
    })
}

fn str_to_table_cell(s: &str) -> TableCell {
    if s.is_empty() {
        return string_cell("\"\"", None, false, A_DIM);
    }
    let encoded = dumps_str(s);
    if s != &encoded[1..encoded.len() - 1] {
        string_cell(&encoded, None, false, A_NORMAL)
    } else {
        string_cell(s, None, false, A_NORMAL)
    }
}

pub fn to_table_cell(v: &Value) -> TableCell {
    match v {
        Value::Bool(false) => string_cell("false", Some(COLOR_RED), true, A_NORMAL),
        Value::Bool(true) => string_cell("true", Some(COLOR_GREEN), true, A_NORMAL),
        Value::Number(n) => TableCell::Num(Num::from_json(n)),
        Value::String(s) => str_to_table_cell(s),
        Value::Array(a) if a.is_empty() => string_cell("[]", Some(COLOR_MAGENTA), true, A_DIM),
        Value::Array(_) => string_cell("[…]", Some(COLOR_MAGENTA), true, A_NORMAL),
        Value::Object(o) if o.is_empty() => string_cell("{}", Some(COLOR_MAGENTA), true, A_DIM),
        Value::Object(_) => string_cell("{…}", Some(COLOR_MAGENTA), true, A_NORMAL),
        Value::Null => string_cell("null", Some(COLOR_YELLOW), true, A_DIM),
    }
}

pub fn key_to_table_cell(k: &TableKey) -> TableCell {
    match k {
        TableKey::Undefined => string_cell("", None, false, A_NORMAL),
        TableKey::Int(i) => TableCell::Num(Num::int(i.to_string())),
        TableKey::Str(s) => str_to_table_cell(s),
    }
}

pub type TableRow = IndexMap<TableKey, TableCell>;
pub type TableContent = IndexMap<TableKey, TableRow>;

fn to_row(v: &Value) -> TableRow {
    let mut row = IndexMap::new();
    row.insert(TableKey::Undefined, to_table_cell(v));
    match v {
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                row.insert(TableKey::Int(i), to_table_cell(x));
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                row.insert(TableKey::Str(k.clone()), to_table_cell(x));
            }
        }
        _ => {}
    }
    row
}

pub fn to_table_content(v: &Value) -> TableContent {
    match v {
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (TableKey::Int(i), to_row(x)))
            .collect(),
        Value::Object(o) => o
            .iter()
            .map(|(k, x)| (TableKey::Str(k.clone()), to_row(x)))
            .collect(),
        _ => IndexMap::from([(TableKey::Undefined, to_row(v))]),
    }
}

/// True if `a` shares at least as long a prefix with `base` as `b` does.
fn compare_prefix_len(base: Option<&str>, a: &str, b: &str) -> bool {
    let Some(base) = base else {
        return true;
    };
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    for (i, c) in base.chars().enumerate() {
        if i >= b.len() || b[i] != c {
            return true;
        }
        if i >= a.len() || a[i] != c {
            return false;
        }
    }
    true
}

fn is_numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn numeric_cmp(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// Merge two key orders, trying to keep related keys together.
/// `a_set` must contain the elements of `a`.
pub fn merge_keys(a_set: &HashSet<String>, a: &[String], b: &[String]) -> Vec<String> {
    let b_set: HashSet<&str> = b.iter().map(String::as_str).collect();
    let (mut ia, mut ib) = (0, 0);
    let mut res: IndexSet<&str> = IndexSet::new();
    let mut prev_key: Option<&str> = None;

    let finish = |res: IndexSet<&str>, rest: &[String]| -> Vec<String> {
        let mut out: Vec<String> = res.iter().map(|s| s.to_string()).collect();
        out.extend(rest.iter().filter(|k| !res.contains(k.as_str())).cloned());
        out
    };

    loop {
        if ia >= a.len() {
            return finish(res, &b[ib..]);
        }
        if ib >= b.len() {
            return finish(res, &a[ia..]);
        }
        let (x, y) = (a[ia].as_str(), b[ib].as_str());

        let (take_a, take_b) = if res.contains(x) {
            (true, false)
        } else if res.contains(y) {
            (false, true)
        } else if x == y {
            (true, true)
        } else if a_set.contains(y) {
            (true, false)
        } else if b_set.contains(x) {
            (false, true)
        } else if is_numeric(x) && is_numeric(y) {
            let a_first = numeric_cmp(x, y) == Ordering::Less;
            (a_first, !a_first)
        } else {
            let a_first = compare_prefix_len(prev_key, x, y);
            (a_first, !a_first)
        };

        if take_a {
            if res.insert(x) {
                prev_key = Some(x);
            }
            ia += 1;
        }
        if take_b {
            if res.insert(y) {
                prev_key = Some(y);
            }
            ib += 1;
        }
    }
}

/// Collect the keys of several rows (or one list of row keys) into a single
/// order: `Undefined` first, then string keys, then integer indices.
pub fn collect_keys<'a, E, I>(entries: E) -> Vec<TableKey>
where
    E: IntoIterator<Item = I>,
    I: IntoIterator<Item = &'a TableKey>,
{
    let mut undefined = false;
    let mut keys_set: HashSet<String> = HashSet::new();
    let mut keys_order: Vec<String> = Vec::new();
    let mut max_len = 0;
    for entry in entries {
        let mut str_keys: Vec<String> = Vec::new();
        let mut new_key = false;
        for key in entry {
            match key {
                TableKey::Undefined => undefined = true,
                TableKey::Int(i) => max_len = max_len.max(i + 1),
                TableKey::Str(s) => {
                    new_key |= !keys_set.contains(s);
                    str_keys.push(s.clone());
                }
            }
        }
        if new_key {
            keys_order = merge_keys(&keys_set, &keys_order, &str_keys);
            keys_set.extend(str_keys);
        }
    }
    let mut res = Vec::with_capacity(undefined as usize + keys_order.len() + max_len);
    if undefined {
        res.push(TableKey::Undefined);
    }
    res.extend(keys_order.into_iter().map(TableKey::Str));
    res.extend((0..max_len).map(TableKey::Int));
    res
}

fn integer_digits_of(v: i32) -> i32 {
    Num::int(v.abs().to_string()).integer_digits()
}

/// How integers in table cells are displayed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntFormat {
    #[default]
    Decimal,
    /// Sign followed by `0x` and the absolute value in hex, e.g. `-0x1f`.
    HexSigned,
    /// `0x` followed by the two's complement, sign-extended to a common width
    /// for the whole column, e.g. `0xe1`.
    HexTwosComplement,
}

/// Determines the layout of one table column and draws its cells.
#[derive(Clone, Debug, PartialEq)]
pub struct JsonCellFormatter {
    pub int_format: IntFormat,
    /// Width of the widest hex integer (0 if there are none).
    pub hex_width: i32,
    /// Number of digits for [`IntFormat::HexTwosComplement`].
    pub hex_digits: usize,
    pub negative: bool,
    pub integer_width: i32,
    pub fraction_width: Option<i32>,
    pub exponent_width: i32,
    pub min_width: i32,
    pub width: i32,
    pub float_precision: i32,
}

impl JsonCellFormatter {
    pub fn new<'a>(cells: impl IntoIterator<Item = &'a TableCell>, float_precision: i32) -> Self {
        Self::build(
            cells.into_iter().map(|c| (c, false)),
            float_precision,
            IntFormat::Decimal,
        )
    }

    /// Formatter for a column whose integers are displayed in `int_format`.
    /// The `header` is always displayed in decimal.
    pub fn with_int_format<'a>(
        header: &'a TableCell,
        cells: impl IntoIterator<Item = &'a TableCell>,
        float_precision: i32,
        int_format: IntFormat,
    ) -> Self {
        Self::build(
            std::iter::once((header, false)).chain(cells.into_iter().map(|c| (c, true))),
            float_precision,
            int_format,
        )
    }

    /// `cells` are paired with whether integers in them use `int_format`.
    fn build<'a>(
        cells: impl Iterator<Item = (&'a TableCell, bool)>,
        float_precision: i32,
        int_format: IntFormat,
    ) -> Self {
        // For hex integers
        let mut hex_width = 0;
        let mut hex_digits = 0;
        let mut hex_negative = false;

        // For string cells
        let mut min_width = 1;
        let mut full_width = 1;

        // For number cells
        let mut negative = false;
        let mut integer_width = 1;
        let mut fraction_width: Option<i32> = None;
        let mut exponent_width = 2;

        for (cell, use_int_format) in cells {
            match cell {
                TableCell::Num(Num::Int(s))
                    if use_int_format && int_format != IntFormat::Decimal =>
                {
                    let h = Hex::from_decimal(s);
                    hex_negative |= h.negative;
                    hex_width = hex_width.max(h.signed().len() as i32);
                    hex_digits = hex_digits.max(h.twos_complement_digits());
                }
                TableCell::Str(c) => {
                    let len = c.len as i32;
                    full_width = full_width.max(len);
                    if c.fixed_width {
                        min_width = min_width.max(len);
                    }
                }
                TableCell::Num(v) => {
                    negative |= v.is_negative();
                    let digits = v.integer_digits();
                    exponent_width = exponent_width.max(integer_digits_of(digits));
                    integer_width = integer_width.max(digits);
                    if let Num::Float(f) = v {
                        let fw = fraction_width.get_or_insert(1);
                        if *f != 0.0 {
                            *fw = (*fw).max(float_precision - digits);
                        }
                    }
                }
            }
        }

        if int_format == IntFormat::HexTwosComplement && hex_width > 0 {
            hex_width = 2 + hex_digits as i32;
            hex_negative = false;
        }
        // Truncated hex integers keep at least four digits: `-…cdef`
        let hex_min_width = hex_width.min(5 + hex_negative as i32);

        let neg = negative as i32;
        let has_fraction = fraction_width.is_some() as i32;
        JsonCellFormatter {
            int_format,
            hex_width,
            hex_digits,
            negative,
            integer_width,
            fraction_width,
            exponent_width,
            min_width: min_width
                .max(neg + (integer_width + 2 * has_fraction).min(5 + exponent_width))
                .max(hex_min_width),
            width: full_width
                .max(neg + integer_width + 1 + fraction_width.filter(|&w| w != 0).unwrap_or(-1))
                .max(hex_width),
            float_precision,
        }
    }

    pub fn final_width(&self, max_width: Option<i32>) -> i32 {
        let width = match max_width {
            Some(m) => self.width.min(m),
            None => self.width,
        };
        width.max(self.min_width)
    }

    /// Draw `cell` at `pos`. Column headers (`force_left`) are left-aligned
    /// and always use decimal integers.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        cell: &TableCell,
        screen: &mut Screen,
        region: &Region,
        pos: Point,
        max_width: Option<i32>,
        attr: Attr,
        force_left: bool,
    ) {
        let width = self.final_width(max_width);
        match cell {
            TableCell::Str(c) => {
                let a = c.attr | c.color.map_or(A_NORMAL, color_pair) | attr;
                if c.len as i32 > width {
                    let mut s: String = c.s.chars().take((width - 1).max(0) as usize).collect();
                    s.push('…');
                    region.putstr(screen, pos, &s, a);
                } else {
                    region.putstr(screen, pos, &c.s, a);
                }
            }
            TableCell::Num(Num::Int(s)) if !force_left && self.int_format != IntFormat::Decimal => {
                // Right-aligned within the column's hex width, like decimal
                // integers within their integer width.
                let s = self.format_hex(&Hex::from_decimal(s), width as usize);
                let pad = self.hex_width.min(width) - s.chars().count() as i32;
                region.putstr(
                    screen,
                    pos + Point::new(0, pad),
                    &s,
                    color_pair(COLOR_BLUE) | attr,
                );
                if pad > 1 {
                    region.chgat(
                        screen,
                        pos,
                        pad - 1,
                        color_pair(COLOR_BLUE) | A_DIM | A_UNDERLINE | attr,
                    );
                }
            }
            TableCell::Num(v) => {
                let neg = self.negative as i32;
                let blue = color_pair(COLOR_BLUE) | attr;
                let integer_width = self
                    .integer_width
                    .min(width - neg - 2 * self.fraction_width.is_some() as i32);
                let fraction_width = self
                    .fraction_width
                    .map(|f| f.min(width - neg - integer_width - 1));
                let digits = v.integer_digits();
                let nonneg_pad = (!v.is_negative() && self.negative) as i32;

                let int_pad = integer_width - digits;
                if int_pad >= 0 {
                    let pad = Point::new(0, if force_left { 0 } else { nonneg_pad + int_pad });
                    let s = match v {
                        Num::Int(s) => s.clone(),
                        Num::Float(f) => {
                            let fw = fraction_width
                                .unwrap_or(1)
                                .min(self.float_precision - digits)
                                .max(1);
                            format!("{:.*}", fw as usize, f)
                        }
                    };
                    region.putstr(screen, pos + pad, &s, blue);
                    let underscores = neg + integer_width - v.is_negative() as i32 - digits;
                    if !force_left && underscores > 1 {
                        region.chgat(
                            screen,
                            pos,
                            underscores - 1,
                            color_pair(COLOR_BLUE) | A_DIM | A_UNDERLINE | attr,
                        );
                    }
                } else {
                    let precision = self
                        .float_precision
                        .min(width - neg - 4 - self.exponent_width)
                        .max(0);
                    let s = v.format_exp(precision as usize);
                    region.putstr(screen, pos + Point::new(0, nonneg_pad), &s, blue);
                }
            }
        }
    }
}

impl JsonCellFormatter {
    /// The text that a search matches `cell` against: the full text of a
    /// string cell, integers in this column's format (headers always in
    /// decimal) and other numbers as in json.
    pub fn search_text(&self, cell: &TableCell, header: bool) -> String {
        match cell {
            TableCell::Str(c) => c.s.clone(),
            TableCell::Num(Num::Int(s)) if !header && self.int_format != IntFormat::Decimal => {
                self.format_hex(&Hex::from_decimal(s), usize::MAX)
            }
            TableCell::Num(Num::Int(s)) => s.clone(),
            TableCell::Num(Num::Float(f)) => python_float_repr(*f),
        }
    }

    /// Hex representation of an integer in this column, truncated on the
    /// left (keeping the sign) if it is longer than `width`.
    fn format_hex(&self, h: &Hex, width: usize) -> String {
        let (sign, digits) = match self.int_format {
            IntFormat::HexTwosComplement => ("", h.twos_complement(self.hex_digits)),
            _ => (if h.negative { "-" } else { "" }, h.digits.clone()),
        };
        if sign.len() + 2 + digits.len() <= width {
            format!("{sign}0x{digits}")
        } else {
            let keep = width.saturating_sub(sign.len() + 1).max(1);
            format!("{sign}…{}", &digits[digits.len().saturating_sub(keep)..])
        }
    }
}

/// Tabular representation of a JSON value.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub content: TableContent,
    pub row_keys: Vec<TableKey>,
    pub row_headers: Vec<TableCell>,
    pub col_keys: Vec<TableKey>,
    pub col_headers: Vec<TableCell>,
    /// Formatter for the row headers, followed by one per column.
    pub col_formatters: Vec<JsonCellFormatter>,
    pub float_precision: i32,
    pub int_format: IntFormat,
    /// True if rows and columns are swapped relative to the JSON value:
    /// `content` is then indexed by the value's column keys first.
    pub transposed: bool,
}

impl Table {
    /// Formatter for the row headers, followed by one per column.
    fn build_formatters(&mut self) {
        let mut formatters = Vec::with_capacity(self.col_keys.len() + 1);
        formatters.push(JsonCellFormatter::new(
            &self.row_headers,
            self.float_precision,
        ));
        for (c, h) in self.col_keys.iter().zip(&self.col_headers) {
            formatters.push(JsonCellFormatter::with_int_format(
                h,
                self.content.values().filter_map(|r| r.get(c)),
                self.float_precision,
                self.int_format,
            ));
        }
        self.col_formatters = formatters;
    }

    /// Switch the display format of integers (except for row and column keys).
    pub fn set_int_format(&mut self, int_format: IntFormat) {
        if int_format == self.int_format {
            return;
        }
        self.int_format = int_format;
        self.build_formatters();
    }

    /// The same cells with rows and columns swapped: the cell at
    /// (row `r`, column `c`) is at (row `c`, column `r`) in the result.
    /// Column formatters are rebuilt for the new columns.
    /// Transposing twice gives back the original table.
    pub fn transposed(&self) -> Table {
        let mut content: TableContent = self
            .col_keys
            .iter()
            .map(|c| (c.clone(), TableRow::new()))
            .collect();
        for r in &self.row_keys {
            let Some(row) = self.content.get(r) else {
                continue;
            };
            for (c, cell) in row {
                content
                    .entry(c.clone())
                    .or_default()
                    .insert(r.clone(), cell.clone());
            }
        }
        let mut table = Table {
            content,
            row_keys: self.col_keys.clone(),
            row_headers: self.col_headers.clone(),
            col_keys: self.row_keys.clone(),
            col_headers: self.row_headers.clone(),
            col_formatters: Vec::new(),
            float_precision: self.float_precision,
            int_format: self.int_format,
            transposed: !self.transposed,
        };
        table.build_formatters();
        table
    }
}

impl Table {
    /// Show the table in `view` (cell widths are only applied when drawing).
    pub fn set_view(&mut self, view: TableView) {
        self.set_int_format(view.int_format);
        if self.transposed != view.transposed {
            *self = self.transposed();
        }
    }

    /// The shape of the table as it is shown in `view`.
    pub fn shape(&self, view: TableView) -> TableShape {
        TableShape {
            view,
            rows: self.row_keys.len(),
            widths: (self.col_formatters.iter())
                .map(|f| f.final_width(view.max_cell_width))
                .collect(),
        }
    }

    /// Row and column key of the JSON value for a cell in data coordinates.
    pub fn keys_at(&self, cursor: Point) -> Result<(&TableKey, &TableKey)> {
        let (rows, cols) = if self.transposed {
            (&self.col_keys, &self.row_keys)
        } else {
            (&self.row_keys, &self.col_keys)
        };
        match (rows.get(cursor.y as usize), cols.get(cursor.x as usize)) {
            (Some(row), Some(col)) => Ok((row, col)),
            _ => Err(TjexError::new("Table is empty")),
        }
    }
}

/// Search positions are cells as the table is shown, with `-1` for the
/// headers: the column headers are row `-1`, the row headers column `-1`.
/// They are numbered row by row, so that a column out of range of a row
/// continues in the next or previous row (see [`crate::search::Find`]).
impl Table {
    fn search_width(&self) -> i64 {
        self.col_keys.len() as i64 + 1
    }

    fn search_index(&self, p: Point) -> i64 {
        (p.y as i64 + 1) * self.search_width() + p.x as i64 + 1
    }

    fn search_point(&self, index: i64) -> Point {
        let w = self.search_width();
        Point::new((index / w - 1) as i32, (index % w - 1) as i32)
    }

    fn search_text(&self, p: Point) -> Option<String> {
        let formatters = &self.col_formatters;
        match (p.y, p.x) {
            (-1, -1) => None,
            (-1, x) => {
                let x = x as usize;
                Some(formatters[x + 1].search_text(&self.col_headers[x], true))
            }
            (y, -1) => Some(formatters[0].search_text(&self.row_headers[y as usize], true)),
            (y, x) => {
                let cell = (self.content.get(&self.row_keys[y as usize])?)
                    .get(&self.col_keys[x as usize])?;
                Some(formatters[x as usize + 1].search_text(cell, false))
            }
        }
    }

    /// The first cell or header whose text matches, at `from` or after it
    /// (at `from` or before it, if not `forward`), without wrapping around.
    pub fn search(&self, matcher: &Matcher, from: Point, forward: bool) -> Option<Point> {
        if self.col_formatters.is_empty() {
            return None;
        }
        let total = (self.row_keys.len() as i64 + 1) * self.search_width();
        let from = self.search_index(from).clamp(0, total);
        let found = |&i: &i64| {
            (self.search_text(self.search_point(i))).is_some_and(|text| matcher.is_match(&text))
        };
        let index = if forward {
            (from..total).find(found)
        } else {
            (0..(from + 1).min(total)).rev().find(found)
        };
        index.map(|i| self.search_point(i))
    }
}

pub fn json_to_table(v: &Value, float_precision: i32) -> Table {
    let content = to_table_content(v);

    let row_keys = collect_keys([content.keys()]);
    let row_headers: Vec<TableCell> = row_keys.iter().map(key_to_table_cell).collect();
    let col_keys = collect_keys(content.values().map(|r| r.keys()));
    let col_headers: Vec<TableCell> = col_keys.iter().map(key_to_table_cell).collect();

    let mut table = Table {
        content,
        row_keys,
        row_headers,
        col_keys,
        col_headers,
        col_formatters: Vec::new(),
        float_precision,
        int_format: IntFormat::Decimal,
        transposed: false,
    };
    table.build_formatters();
    table
}
