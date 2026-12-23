//! Table actions that are implemented by rewriting the jq prompt.
//!
//! This is shared by the terminal application ([`crate::app::Tjex`]) and
//! other frontends (such as the WebAssembly one in `web/`), so that every
//! frontend turns e.g. "delete this column" into the same jq filter.

use serde::{Deserialize, Serialize};

use crate::error::{Result, TjexError};
use crate::jq::{
    append_filter, append_selector, key_to_selector, keys_to_selector, standalone_selector,
};
use crate::json::dumps_str;
use crate::json_table::{Table, TableKey};
use crate::point::Point;
use crate::table_panel::{TableAction, TableState};

/// Which part of the current cursor position to remember for the new
/// prompt, so that e.g. pressing `ESC` after `select_col` returns to the
/// same place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepCursor {
    /// Remember nothing: the new prompt starts at the top left.
    Nothing,
    /// The whole cursor position.
    All,
    /// Only the row (the column is reset).
    Row,
    /// Only the column (the row is reset).
    Col,
    /// The cursor moves with the data to the transposed cell: data cell
    /// (r, c) moves to (c, r). Column 0 holds the row summaries and is not
    /// data, so on screen (x, y) becomes (y + 1, x - 1).
    Transposed,
}

impl KeepCursor {
    /// The state to remember for the new prompt, given the current one.
    pub fn apply(self, state: TableState) -> Option<TableState> {
        match self {
            KeepCursor::Nothing => None,
            KeepCursor::All => Some(state),
            KeepCursor::Row => Some(state.row_only()),
            KeepCursor::Col => Some(state.col_only()),
            KeepCursor::Transposed => Some(TableState {
                cursor: Point::new((state.cursor.x - 1).max(0), state.cursor.y + 1),
                content_base: Point::ZERO,
                ..state
            }),
        }
    }
}

/// New prompt text for a table action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptRewrite {
    pub prompt: String,
    pub keep_cursor: KeepCursor,
}

/// The actions handled by [`rewrite_prompt`]. All other table actions only
/// change the view and are handled by the frontend.
pub fn rewrites_prompt(action: TableAction) -> bool {
    use TableAction::*;
    matches!(
        action,
        EnterCell
            | EnterRow
            | ExpandRow
            | ExpandCol
            | ExpandAllRows
            | ExpandAllCols
            | DeleteRow
            | DeleteCol
            | SelectCol
            | SortByCol
            | TransposeData
    )
}

/// JSON representation of a key, as used in `expand(...)` and `delkey(...)`.
fn key_json(key: &TableKey) -> Option<String> {
    match key {
        TableKey::Undefined => None,
        TableKey::Int(i) => Some(i.to_string()),
        TableKey::Str(s) => Some(dumps_str(s)),
    }
}

/// Apply a table `action` at the cell (`row`, `col`), given in data
/// coordinates (i.e. keys of the JSON value), to `prompt`.
///
/// Panics if `action` is not one for which [`rewrites_prompt`] is true.
pub fn rewrite_prompt(
    action: TableAction,
    prompt: &str,
    row: &TableKey,
    col: &TableKey,
) -> Result<PromptRewrite> {
    use TableAction::*;
    let not_iterable = || TjexError::new("Not an array or object");
    let append = |filter: &str, keep_cursor| PromptRewrite {
        prompt: append_filter(prompt, filter),
        keep_cursor,
    };
    let rewrite = match action {
        EnterCell => PromptRewrite {
            prompt: append_selector(prompt, &keys_to_selector(&[row, col])),
            keep_cursor: KeepCursor::Nothing,
        },
        EnterRow => PromptRewrite {
            prompt: append_selector(prompt, &keys_to_selector(&[row])),
            keep_cursor: KeepCursor::Nothing,
        },
        ExpandRow => {
            let key = key_json(row).ok_or_else(not_iterable)?;
            append(&format!("expand({key})"), KeepCursor::All)
        }
        ExpandCol => {
            let key = key_json(col).ok_or_else(not_iterable)?;
            append(&format!("map_values(expand({key}))"), KeepCursor::All)
        }
        ExpandAllRows => append("expand_all", KeepCursor::All),
        ExpandAllCols => append("map_values(expand_all)", KeepCursor::All),
        DeleteRow => {
            let key = key_json(row).ok_or_else(not_iterable)?;
            append(&format!("delkey({key})"), KeepCursor::All)
        }
        DeleteCol => {
            let key = key_json(col).ok_or_else(not_iterable)?;
            append(&format!("map_values(delkey({key}))"), KeepCursor::All)
        }
        SelectCol => {
            if *col == TableKey::Undefined {
                return Err(not_iterable());
            }
            let selector = standalone_selector(&key_to_selector(col));
            append(&format!("map_values({selector})"), KeepCursor::Row)
        }
        SortByCol => {
            if !matches!(row, TableKey::Int(_)) {
                return Err(TjexError::new("Not an array"));
            }
            if *col == TableKey::Undefined {
                append("sort", KeepCursor::Nothing)
            } else {
                let selector = standalone_selector(&key_to_selector(col));
                append(&format!("sort_by({selector})"), KeepCursor::Col)
            }
        }
        TransposeData => append("transp", KeepCursor::Transposed),
        _ => panic!("{action:?} does not rewrite the prompt"),
    };
    Ok(rewrite)
}

/// A new prompt, and what to remember for its table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rewritten {
    pub prompt: String,
    pub state: Option<TableState>,
}

/// Apply a table `action` to `prompt`, whose output `table` shows with the
/// given `state`. See [`rewrite_prompt`].
pub fn rewrite(
    table: &Table,
    action: TableAction,
    prompt: &str,
    state: TableState,
) -> Result<Rewritten> {
    let (row, col) = table.keys_at(state.cursor)?;
    let rewrite = rewrite_prompt(action, prompt, row, col)?;
    // The new table is scrolled to the cursor.
    let state = TableState {
        free: false,
        ..state
    };
    Ok(Rewritten {
        prompt: rewrite.prompt,
        state: rewrite.keep_cursor.apply(state),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rw(action: TableAction, prompt: &str, row: TableKey, col: TableKey) -> String {
        rewrite_prompt(action, prompt, &row, &col).unwrap().prompt
    }

    #[test]
    fn keep_cursor() {
        let state = |cursor, content_base, transposed| TableState {
            cursor,
            content_base,
            transposed,
            free: false,
        };
        let (cursor, base) = (Point::new(7, 3), Point::new(5, 20));
        for transposed in [false, true] {
            let s = state(cursor, base, transposed);
            assert_eq!(KeepCursor::Nothing.apply(s), None);
            assert_eq!(KeepCursor::All.apply(s), Some(s));
            // The scroll offset is on screen, the cursor is in the data.
            let (rows, cols) = (base.with_x(0), base.with_y(0));
            let (row_base, col_base) = if transposed {
                (cols, rows)
            } else {
                (rows, cols)
            };
            assert_eq!(
                KeepCursor::Row.apply(s),
                Some(state(Point::new(7, 0), row_base, transposed))
            );
            assert_eq!(
                KeepCursor::Col.apply(s),
                Some(state(Point::new(0, 3), col_base, transposed))
            );
            assert_eq!(
                KeepCursor::Transposed.apply(s),
                Some(state(Point::new(2, 8), Point::ZERO, transposed))
            );
        }
    }

    #[test]
    fn rewrites() {
        use TableAction::*;
        use TableKey::*;
        let s = |x: &str| Str(x.to_string());
        assert_eq!(rw(EnterCell, ".a", Int(3), s("b")), ".a[3].b");
        assert_eq!(rw(EnterRow, "", Int(3), s("b")), ".[3]");
        assert_eq!(
            rw(ExpandCol, ".a", Int(0), s("b")),
            ".a | map_values(expand(\"b\"))"
        );
        assert_eq!(
            rw(DeleteCol, "", Int(0), s("b c")),
            "map_values(delkey(\"b c\"))"
        );
        assert_eq!(rw(DeleteRow, ".a", Int(2), s("b")), ".a | delkey(2)");
        assert_eq!(
            rw(ExpandAllCols, "", Int(0), s("b")),
            "map_values(expand_all)"
        );
        assert_eq!(rw(SelectCol, ".x", Int(0), s("b")), ".x | map_values(.b)");
        assert_eq!(rw(SortByCol, "", Int(0), Undefined), "sort");
        assert_eq!(rw(TransposeData, ".a", Int(0), s("b")), ".a | transp");
        assert!(rewrite_prompt(SortByCol, "", &s("a"), &s("b")).is_err());
        assert!(rewrite_prompt(DeleteRow, "", &Undefined, &s("b")).is_err());
    }
}
