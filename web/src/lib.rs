//! tjex in the browser.
//!
//! The tjex core (table building, column formatting, and turning table
//! actions into jq filters) and jaq, compiled to WebAssembly. The page talks
//! to it through one function, [`tjex_call`], which takes a JSON request and
//! returns a JSON response (see [`Request`]).
//!
//! The page uses two instances of the module: one in a Web Worker for the
//! data (`load`, `run`, ...), which can be killed and restarted to cancel a
//! slow filter, and one on the page itself for the prompt editor and key
//! handling (`key`, `prompt_*`), which must answer every key press at once.

mod editor;
mod jaq;

use std::cell::RefCell;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tjex::jq::{append_selector, keys_to_selector};
use tjex::json_table::{IntFormat, Table, TableCell, TableKey, json_to_table};
use tjex::point::Point;
use tjex::raw_view::RawDoc;
use tjex::screen::{A_BOLD, A_NORMAL, Attr, Region, Screen};
use tjex::table_actions::{rewrite_prompt, rewrites_prompt};
use tjex::table_panel::{TableState, outer_keys_arrow, table_bindings};

/// Same default as the terminal version's `float_precision`.
const FLOAT_PRECISION: i32 = 8;

/// How the table is shown. The page owns this; it is sent with every
/// request that depends on it.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct View {
    #[serde(default)]
    pub int_format: IntFmt,
    #[serde(default)]
    pub transposed: bool,
    /// `None` shows cells in full width.
    pub max_cell_width: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum IntFmt {
    #[default]
    Decimal,
    HexSigned,
    HexTwosComplement,
}

impl From<IntFmt> for IntFormat {
    fn from(f: IntFmt) -> IntFormat {
        match f {
            IntFmt::Decimal => IntFormat::Decimal,
            IntFmt::HexSigned => IntFormat::HexSigned,
            IntFmt::HexTwosComplement => IntFormat::HexTwosComplement,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Set the input: the text of each file.
    Load {
        files: Vec<String>,
        #[serde(default)]
        slurp: bool,
    },
    /// Run a filter and show its output as a table.
    Run { filter: String, view: View },
    /// Layout of the current table.
    Layout { view: View },
    /// Rendered rows `start..start + count` of the current table.
    Rows {
        view: View,
        start: usize,
        count: usize,
    },
    /// Apply a table action, given by its name in the hotkey list, at a cell
    /// (screen coordinates) to the prompt. The response also has the `state`
    /// to remember for the new prompt, if any: cursor (`r`, `c`, in data
    /// coordinates), scroll offset (`y`, `x`) and `transposed`.
    Rewrite {
        action: String,
        prompt: String,
        view: View,
        row: usize,
        col: usize,
        #[serde(default)]
        scroll: Scroll,
    },
    /// The text to copy for a cell (screen coordinates), its type and the
    /// filter that selects it.
    Cell {
        prompt: String,
        view: View,
        row: usize,
        col: usize,
    },
    /// The latest output as compact JSON, as `copy_content` (`M-w`) copies
    /// it in the terminal's table.
    Output,
    /// Lines `start..start + count` of the raw view of the latest output.
    RawLines { start: usize, count: usize },
    /// The raw view's content as text, for copying.
    RawText,
    /// `prompt` with the selector of the value on `line` of the raw view
    /// appended (like `enter` in the terminal's raw view), or `null` for
    /// the root and for a plain string.
    RawEnter { prompt: String, line: usize },
    /// A key press, by its curses-style name, in the prompt, the table or
    /// the raw view
    /// (see [`editor::Editor::key`]).
    Key {
        panel: editor::Panel,
        key: String,
        text: Option<String>,
    },
    /// Insert pasted text into the prompt.
    PromptInsert { text: String },
    /// Replace the prompt, recording the change in its history.
    PromptSet { text: String },
    /// Move the prompt's cursor.
    PromptCursor { cursor: usize },
    /// The prompt's text and cursor.
    PromptState,
    /// The default key bindings, per panel.
    Hotkeys,
    /// Run a function from the hotkey list by name (see
    /// [`editor::Editor::call`]).
    Call { panel: String, name: String },
}

/// Scroll offset of the table on screen. The unit is up to the page (it uses
/// pixels): offsets are only kept or reset.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Scroll {
    pub y: i32,
    pub x: i32,
}

/// Whether two views show the same table (cell widths are applied when
/// drawing).
fn same_table(a: View, b: View) -> bool {
    a.int_format == b.int_format && a.transposed == b.transposed
}

/// Draw `cell` like the terminal version does, and read it back as styled
/// spans.
fn render(
    screen: &mut Screen,
    table: &Table,
    view: View,
    formatter: usize,
    cell: &TableCell,
    attr: Attr,
    force_left: bool,
) -> Vec<Span> {
    let f = &table.col_formatters[formatter];
    let width = f.final_width(view.max_cell_width).max(1);
    let size = Point::new(1, width);
    if screen.size() != size {
        screen.resize(size);
    }
    screen.erase();
    let region = Region::new(Point::ZERO, size);
    f.draw(
        cell,
        screen,
        &region,
        Point::ZERO,
        view.max_cell_width,
        attr,
        force_left,
    );
    let mut spans: Vec<Span> = Vec::new();
    for c in &screen.rows()[0] {
        let s = style(c.attr);
        match spans.last_mut() {
            Some(Span(text, last)) if *last == s => text.push(c.ch),
            _ => spans.push(Span(c.ch.to_string(), s)),
        }
    }
    // Trailing blanks carry no information.
    if let Some(Span(text, 0)) = spans.last_mut() {
        let trimmed = text.trim_end().len();
        text.truncate(trimmed);
        if text.is_empty() {
            spans.pop();
        }
    }
    spans
}

/// Text with a style, as `[text, style]`. `style` packs the attribute flags
/// (bit 0 bold, 1 dim, 2 underline, 3 reverse) and the foreground color
/// (`style >> 4`: 0 for none, else 1 red, 2 green, 3 yellow, 4 blue,
/// 5 magenta).
#[derive(Serialize)]
pub struct Span(String, u8);

fn style(attr: Attr) -> u8 {
    (attr.flags & 0x0f) | (attr.fg.unwrap_or(0).min(15) << 4)
}

#[derive(Default)]
struct Session {
    editor: editor::Editor,
    inputs: Vec<jaq_json::Val>,
    /// The output shown as a table.
    data: Option<Arc<RawDoc>>,
    /// The latest output, for the raw view: `data`, or a later `null`.
    doc: Option<Arc<RawDoc>>,
    /// The current output as a table, untransposed and in decimal.
    table: Option<Table>,
    /// `table` as shown for a view.
    shown: Option<(View, Table)>,
    screen: Screen,
}

type Response = Result<Value, String>;

impl Session {
    fn handle(&mut self, request: Request) -> Response {
        match request {
            Request::Load { files, slurp } => {
                self.inputs = jaq::parse_inputs(&files, slurp)?;
                self.data = None;
                self.doc = None;
                self.table = None;
                self.shown = None;
                Ok(json!({ "inputs": self.inputs.len() }))
            }
            Request::Run { filter, view } => self.run(&filter, view),
            Request::Layout { view } => self.layout(view),
            Request::Rows { view, start, count } => self.rows(view, start, count),
            Request::Rewrite {
                action,
                prompt,
                view,
                row,
                col,
                scroll,
            } => {
                let action = table_bindings()
                    .find(&action)
                    .filter(|&a| rewrites_prompt(a))
                    .ok_or_else(|| format!("unknown action {action:?}"))?;
                let (row_key, col_key) = self.data_keys(view, row, col)?;
                let rewrite =
                    rewrite_prompt(action, &prompt, &row_key, &col_key).map_err(|e| e.msg)?;
                let (y, x) = if view.transposed {
                    (col, row)
                } else {
                    (row, col)
                };
                let state = rewrite.keep_cursor.apply(TableState {
                    cursor: Point::new(y as i32, x as i32),
                    content_base: Point::new(scroll.y, scroll.x),
                    transposed: view.transposed,
                });
                let state = state.map(|s| {
                    json!({
                        "r": s.cursor.y,
                        "c": s.cursor.x,
                        "y": s.content_base.y,
                        "x": s.content_base.x,
                        "transposed": s.transposed,
                    })
                });
                Ok(json!({ "prompt": rewrite.prompt, "state": state }))
            }
            Request::Cell {
                prompt,
                view,
                row,
                col,
            } => {
                let (row, col) = self.data_keys(view, row, col)?;
                let value = self.data.as_ref().ok_or("no output")?.value();
                let cell = index(index(value, &row)?, &col)?;
                Ok(json!({
                    "path": append_selector(&prompt, &keys_to_selector(&[&row, &col])),
                    "text": tjex::json::copy_text(cell),
                    "type": type_name(cell),
                }))
            }
            Request::Key { panel, key, text } => Ok(self.editor.key(panel, &key, text.as_deref())),
            Request::PromptInsert { text } => Ok(self.editor.insert(&text)),
            Request::PromptSet { text } => Ok(self.editor.set(&text)),
            Request::PromptCursor { cursor } => Ok(self.editor.set_cursor(cursor)),
            Request::PromptState => Ok(self.editor.state()),
            Request::Hotkeys => Ok(editor::hotkeys()),
            Request::Call { panel, name } => Ok(self.editor.call(&panel, &name)),
            Request::Output => {
                let value = self.doc.as_ref().ok_or("no output")?.value();
                Ok(json!({ "text": tjex::json::dumps(value) }))
            }
            Request::RawLines { start, count } => {
                let doc = self.doc.as_ref().ok_or("no output")?;
                let lines: Vec<Vec<Span>> = (doc.lines(start, count).into_iter())
                    .map(|line| {
                        (line.into_iter())
                            .map(|(text, attr)| Span(text, style(attr)))
                            .collect()
                    })
                    .collect();
                Ok(json!({ "start": start, "len": doc.len(), "lines": lines }))
            }
            Request::RawEnter { prompt, line } => {
                let doc = self.doc.as_ref().ok_or("no output")?;
                let path = doc.path_at(line);
                if path.is_empty() {
                    return Ok(json!({ "prompt": null }));
                }
                let keys: Vec<&TableKey> = path.iter().collect();
                Ok(json!({ "prompt": append_selector(&prompt, &keys_to_selector(&keys)) }))
            }
            Request::RawText => {
                let doc = self.doc.as_ref().ok_or("no output")?;
                Ok(json!({ "text": doc.text() }))
            }
        }
    }

    fn run(&mut self, filter: &str, view: View) -> Response {
        let outputs = jaq::run(filter, &self.inputs)?;
        let value = match outputs.as_slice() {
            [] => return Err("The filter produced no output.".to_string()),
            [v] => jaq::to_json(v)?,
            vs => {
                return Err(format!(
                    "The filter produced {} outputs; wrap it in [...] to see them as a table.",
                    vs.len()
                ));
            }
        };
        if value.is_null() {
            // Like the terminal version: say so, and keep the previous table.
            let doc = Arc::new(RawDoc::new(value));
            let len = doc.len();
            self.doc = Some(doc);
            return Ok(json!({ "message": "null", "doc": len }));
        }
        self.shown = None;
        self.table = Some(json_to_table(&value, FLOAT_PRECISION));
        let doc = Arc::new(RawDoc::new(value));
        let len = doc.len();
        self.data = Some(doc.clone());
        self.doc = Some(doc);
        let layout = self.layout(view)?;
        Ok(json!({ "message": "", "table": layout, "doc": len }))
    }

    /// The current table as shown in `view`.
    fn shown(&mut self, view: View) -> Result<&Table, String> {
        let table = self.table.as_ref().ok_or("no table")?;
        let as_is = view.int_format == IntFmt::Decimal && !view.transposed;
        if !as_is
            && self
                .shown
                .as_ref()
                .is_none_or(|(v, _)| !same_table(*v, view))
        {
            let mut table = table.clone();
            table.set_int_format(view.int_format.into());
            if view.transposed {
                table = table.transposed();
            }
            self.shown = Some((view, table));
        }
        Ok(match &self.shown {
            Some((_, t)) if !as_is => t,
            _ => self.table.as_ref().unwrap(),
        })
    }

    fn layout(&mut self, view: View) -> Response {
        let mut screen = std::mem::take(&mut self.screen);
        let table = self.shown(view)?;
        let widths: Vec<i32> = table
            .col_formatters
            .iter()
            .map(|f| f.final_width(view.max_cell_width))
            .collect();
        let headers: Vec<Vec<Span>> = (table.col_headers.iter().enumerate())
            .map(|(i, h)| render(&mut screen, table, view, i + 1, h, A_BOLD, true))
            .collect();
        let response = json!({
            "rows": table.row_keys.len(),
            "cols": table.col_keys.len(),
            "widths": widths,
            "col_headers": headers,
            "corner": outer_keys_arrow(widths[0].max(1) as usize, view.transposed),
        });
        self.screen = screen;
        Ok(response)
    }

    fn rows(&mut self, view: View, start: usize, count: usize) -> Response {
        let mut screen = std::mem::take(&mut self.screen);
        let table = self.shown(view)?;
        let end = (start + count).min(table.row_keys.len());
        let mut rows = Vec::with_capacity(end.saturating_sub(start));
        for i in start..end {
            let header = render(
                &mut screen,
                table,
                view,
                0,
                &table.row_headers[i],
                A_BOLD,
                false,
            );
            let row = table.content.get(&table.row_keys[i]);
            let cells: Vec<Option<Vec<Span>>> = (table.col_keys.iter().enumerate())
                .map(|(j, k)| {
                    let cell = row?.get(k)?;
                    Some(render(
                        &mut screen,
                        table,
                        view,
                        j + 1,
                        cell,
                        A_NORMAL,
                        false,
                    ))
                })
                .collect();
            rows.push(json!({ "header": header, "cells": cells }));
        }
        self.screen = screen;
        Ok(json!({ "start": start, "rows": rows }))
    }

    /// Keys of the JSON value (row, column) for a cell on screen.
    fn data_keys(
        &mut self,
        view: View,
        row: usize,
        col: usize,
    ) -> Result<(TableKey, TableKey), String> {
        let table = self.shown(view)?;
        let r = table.row_keys.get(row).ok_or("Table is empty")?.clone();
        let c = table.col_keys.get(col).ok_or("Table is empty")?.clone();
        Ok(if table.transposed { (c, r) } else { (r, c) })
    }
}

/// `v[key]` as in jq: `null` if there is no such key, an error if `v` can't
/// be indexed with it.
fn index<'a>(v: &'a Value, key: &TableKey) -> Result<&'a Value, String> {
    let found = match (v, key) {
        (_, TableKey::Undefined) => Some(v),
        (Value::Null, _) => None,
        (Value::Array(a), TableKey::Int(i)) => a.get(*i),
        (Value::Object(o), TableKey::Str(s)) => o.get(s),
        (_, TableKey::Int(_)) => {
            return Err(format!("Cannot index {} with number", type_name(v)));
        }
        (_, TableKey::Str(s)) => {
            let key = tjex::json::dumps_str(s);
            return Err(format!("Cannot index {} with string {key}", type_name(v)));
        }
    };
    Ok(found.unwrap_or(&Value::Null))
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::default());
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Handle a request given as JSON text. Returns `{"ok": …}` or
/// `{"error": "…"}` as JSON text.
pub fn call(request: &str) -> String {
    let response = match serde_json::from_str::<Request>(request) {
        Ok(request) => SESSION.with_borrow_mut(|s| s.handle(request)),
        Err(e) => Err(format!("bad request: {e}")),
    };
    match response {
        Ok(v) => json!({ "ok": v }).to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

/// Allocate `len` bytes for the page to write a request into.
#[unsafe(no_mangle)]
pub extern "C" fn tjex_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Handle the request of `len` bytes at `ptr` (from [`tjex_alloc`], which
/// is freed). The response stays valid until the next call; its address is
/// returned and its length is given by [`tjex_output_len`].
///
/// # Safety
/// `ptr` must come from `tjex_alloc(len)` and hold `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tjex_call(ptr: *mut u8, len: usize) -> *const u8 {
    let bytes = unsafe { Vec::from_raw_parts(ptr, len, len) };
    let request = String::from_utf8_lossy(&bytes);
    let response = call(&request);
    OUTPUT.with_borrow_mut(|out| {
        *out = response.into_bytes();
        out.as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tjex_output_len() -> usize {
    OUTPUT.with_borrow(|out| out.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(request: Value) -> Value {
        let response: Value = serde_json::from_str(&call(&request.to_string())).unwrap();
        match response.get("ok") {
            Some(v) => v.clone(),
            None => panic!("{request}: {response}"),
        }
    }

    fn err(request: Value) -> String {
        let response: Value = serde_json::from_str(&call(&request.to_string())).unwrap();
        response["error"].as_str().unwrap().to_string()
    }

    fn text(spans: &Value) -> String {
        spans
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s[0].as_str().unwrap())
            .collect()
    }

    const VIEW: &str = r#"{"int_format":"decimal","transposed":false,"max_cell_width":50}"#;

    fn view() -> Value {
        serde_json::from_str(VIEW).unwrap()
    }

    #[test]
    fn round_trip() {
        let input = r#"{"items":[{"a":1,"b":"x"},{"a":22.5,"c":[1]}]}"#;
        ok(json!({"op":"load","files":[input]}));
        let run = ok(json!({"op":"run","filter":".items","view":view()}));
        let table = &run["table"];
        assert_eq!(table["rows"], 2);
        let headers: Vec<String> = table["col_headers"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        assert_eq!(headers, ["", "a", "b", "c"]);

        let rows = ok(json!({"op":"rows","view":view(),"start":0,"count":10}));
        let row1 = &rows["rows"][1];
        assert_eq!(text(&row1["header"]), "1");
        assert_eq!(text(&row1["cells"][0]), "{…}");
        assert_eq!(text(&row1["cells"][1]), "22.500000");
        assert!(row1["cells"][2].is_null());
        // Integers are aligned with the floats of their column.
        assert_eq!(text(&rows["rows"][0]["cells"][1]), " 1");

        let rw = ok(
            json!({"op":"rewrite","action":"delete_col","prompt":".items","view":view(),"row":0,"col":2}),
        );
        assert_eq!(rw["prompt"], ".items | map_values(delkey(\"b\"))");
        let rw = ok(
            json!({"op":"rewrite","action":"enter_cell","prompt":".items","view":view(),"row":1,"col":3}),
        );
        assert_eq!(rw["prompt"], ".items[1].c");

        let cell = ok(json!({"op":"cell","prompt":".items","view":view(),"row":1,"col":3}));
        assert_eq!(cell["path"], ".items[1].c");
        assert_eq!(cell["type"], "array");
        assert_eq!(cell["text"], "[1]");
    }

    #[test]
    fn copies_cells_like_the_terminal() {
        let input = r#"[{"n":18446744073709551615,"s":"a \"b\"","o":{"k":[1.50,null]}}]"#;
        ok(json!({"op":"load","files":[input]}));
        ok(json!({"op":"run","filter":"","view":view()}));
        let text = |col| {
            ok(json!({"op":"cell","prompt":"","view":view(),"row":0,"col":col}))["text"].clone()
        };
        assert_eq!(text(1), "18446744073709551615");
        assert_eq!(text(2), r#"a "b""#);
        assert_eq!(text(3), r#"{"k": [1.5, null]}"#);
    }

    #[test]
    fn rewrite_state() {
        ok(json!({"op":"load","files":[r#"[{"a":1,"b":2},{"a":3,"b":4}]"#]}));
        ok(json!({"op":"run","filter":"","view":view()}));
        let request = |action: &str, view: &Value, row, col| {
            json!({"op":"rewrite","action":action,"prompt":"","view":view,"row":row,"col":col,
                   "scroll":{"y":30,"x":40}})
        };
        let state = |r, c, y, x, t| json!({"r":r,"c":c,"y":y,"x":x,"transposed":t});
        let v = view();
        let get =
            |action, view: &Value, row, col| ok(request(action, view, row, col))["state"].clone();
        assert_eq!(get("enter_cell", &v, 1, 2), Value::Null);
        assert_eq!(get("delete_col", &v, 1, 2), state(1, 2, 30, 40, false));
        assert_eq!(get("select_col", &v, 1, 2), state(1, 0, 30, 0, false));
        assert_eq!(get("sort_by_col", &v, 1, 2), state(0, 2, 0, 40, false));
        assert_eq!(get("transpose_data", &v, 1, 2), state(1, 2, 0, 0, false));
        // Transposed on screen: rows and columns of the scroll offset swap.
        let mut t = view();
        t["transposed"] = json!(true);
        assert_eq!(get("select_col", &t, 2, 1), state(1, 0, 0, 40, true));
        assert_eq!(get("sort_by_col", &t, 2, 1), state(0, 2, 30, 0, true));
        // Not actions that rewrite the prompt.
        assert!(err(request("up", &v, 0, 0)).contains("unknown action"));
        assert!(err(request("nope", &v, 0, 0)).contains("unknown action"));
    }

    #[test]
    fn prelude_and_errors() {
        ok(json!({"op":"load","files":[r#"[{"a":{"x":1,"y":2}}]"#]}));
        let run = ok(json!({"op":"run","filter":"map_values(expand(\"a\"))","view":view()}));
        let headers: Vec<String> = run["table"]["col_headers"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        assert_eq!(headers, ["", "a.x", "a.y"]);
        assert!(err(json!({"op":"run","filter":".[], .[]","view":view()})).contains("[...]"));
        assert!(err(json!({"op":"run","filter":".[","view":view()})).contains("syntax"));
        assert!(err(json!({"op":"run","filter":"nope","view":view()})).contains("undefined"));
    }

    #[test]
    fn slurp_files() {
        ok(json!({"op":"load","files":["1 2", "3"]}));
        let run = ok(json!({"op":"run","filter":"","view":view()}));
        assert_eq!(run["table"]["rows"], 3);
    }

    #[test]
    fn big_and_hex() {
        ok(json!({"op":"load","files":["[123456789012345678901234567890, 255]"]}));
        let mut v = view();
        v["int_format"] = json!("hex_signed");
        ok(json!({"op":"run","filter":"","view":v}));
        let rows = ok(json!({"op":"rows","view":v,"start":0,"count":2}));
        assert_eq!(text(&rows["rows"][1]["cells"][0]).trim(), "0xff");
        // The output keeps big integers exactly.
        let out = ok(json!({"op":"output"}));
        assert_eq!(out["text"], "[123456789012345678901234567890, 255]");
    }

    #[test]
    fn missing_cells() {
        ok(json!({"op":"load","files":[r#"[{"a":1,"b":2},{"a":3},5,null]"#]}));
        let run = ok(json!({"op":"run","filter":"","view":view()}));
        let headers = run["table"]["col_headers"].as_array().unwrap();
        let b = headers.iter().position(|h| text(h) == "b").unwrap();
        let cell = |row| json!({"op":"cell","prompt":"","view":view(),"row":row,"col":b});
        assert_eq!(ok(cell(0))["text"], "2");
        assert_eq!(ok(cell(1))["text"], "null");
        assert_eq!(err(cell(2)), r#"Cannot index number with string "b""#);
        assert_eq!(ok(cell(3))["text"], "null");
    }

    #[test]
    fn raw_view() {
        ok(json!({"op":"load","files":[r#"{"a":[1,"x"],"b":null}"#]}));
        let run = ok(json!({"op":"run","filter":"","view":view()}));
        assert_eq!(run["doc"], 7);
        let raw = ok(json!({"op":"raw_lines","start":1,"count":3}));
        let lines: Vec<String> = raw["lines"].as_array().unwrap().iter().map(text).collect();
        assert_eq!(lines, [r#"  "a": ["#, "    1,", r#"    "x""#]);
        let enter = |line| ok(json!({"op":"raw_enter","prompt":"","line":line}))["prompt"].clone();
        assert_eq!((enter(0), enter(3)), (Value::Null, json!(".a[1]")));
        // null keeps the table, but the raw view shows it.
        let run = ok(json!({"op":"run","filter":".b","view":view()}));
        assert_eq!((&run["message"], &run["doc"]), (&json!("null"), &json!(1)));
        assert_eq!(ok(json!({"op":"raw_text"}))["text"], "null");
        let cell = ok(json!({"op":"cell","prompt":"","view":view(),"row":0,"col":1}));
        assert_eq!(cell["type"], "number");
        // A string is shown as plain text.
        ok(json!({"op":"run","filter":".a[1] + \"\\nyz\"","view":view()}));
        assert_eq!(ok(json!({"op":"raw_text"}))["text"], "x\nyz");
        assert_eq!(ok(json!({"op":"output"}))["text"], r#""x\nyz""#);
    }
}
