//! tjex in the browser.
//!
//! The tjex core and jaq, compiled to WebAssembly. The page talks to it
//! through one function, [`tjex_call`], which takes a JSON request and returns
//! a JSON response (see [`Request`]).
//!
//! The page uses two instances of the module: one in a Web Worker for the
//! data (see [`data`]), which can be killed and restarted to cancel a slow
//! filter, and one on the page itself for the session (see [`page`]): the
//! prompt, key handling, cursors and what is remembered per filter.

mod data;
mod jaq;
mod page;

use std::cell::RefCell;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

type Response = Result<Value, String>;

fn to_value(v: impl Serialize) -> Response {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    /// For the instance in the worker.
    Data(data::Request),
    /// For the instance on the page.
    Page {
        request: page::Request,
        viewport: Option<page::Viewport>,
    },
}

thread_local! {
    static DATA: RefCell<data::Data> = RefCell::default();
    static PAGE: RefCell<page::Page> = RefCell::default();
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Handle a request given as JSON text. Returns `{"ok": …}` or
/// `{"error": "…"}` as JSON text.
pub fn call(request: &str) -> String {
    // Not directly to a `Request`: serde can't tell the type of numbers in
    // tagged enums then (because of `arbitrary_precision`).
    let request = serde_json::from_str::<Value>(request).and_then(serde_json::from_value);
    let response = match request {
        Ok(Request::Data(request)) => DATA.with_borrow_mut(|d| d.handle(request)),
        Ok(Request::Page { request, viewport }) => {
            PAGE.with_borrow_mut(|p| p.handle(request, viewport))
        }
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
        let response: Value =
            serde_json::from_str(&call(&json!({ "data": request }).to_string())).unwrap();
        match response.get("ok") {
            Some(v) => v.clone(),
            None => panic!("{request}: {response}"),
        }
    }

    fn err(request: Value) -> String {
        let response: Value =
            serde_json::from_str(&call(&json!({ "data": request }).to_string())).unwrap();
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

    /// The cell at a row and column of the data.
    fn cell(y: usize, x: usize) -> Value {
        json!({ "op": "cell", "cursor": { "y": y, "x": x } })
    }

    fn state(y: usize, x: usize) -> Value {
        json!({
            "cursor": { "y": y, "x": x },
            "content_base": { "y": 0, "x": 0 },
            "transposed": false,
            "free": false,
        })
    }

    #[test]
    fn round_trip() {
        let input = r#"{"items":[{"a":1,"b":"x"},{"a":22.5,"c":[1]}]}"#;
        ok(json!({"op":"load","files":[input]}));
        let run = ok(json!({"op":"run","filter":".items","view":view()}));
        let table = &run["layout"];
        assert_eq!(table["shape"]["rows"], 2);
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

        let rw =
            ok(json!({"op":"rewrite","action":"delete_col","prompt":".items","state":state(0, 2)}));
        assert_eq!(rw["prompt"], ".items | map_values(delkey(\"b\"))");
        let rw =
            ok(json!({"op":"rewrite","action":"enter_cell","prompt":".items","state":state(1, 3)}));
        assert_eq!(rw["prompt"], ".items[1].c");

        let cell = ok(cell(1, 3));
        assert_eq!(cell["text"], "[1]");
    }

    #[test]
    fn copies_cells_like_the_terminal() {
        let input = r#"[{"n":18446744073709551615,"s":"a \"b\"","o":{"k":[1.50,null]}}]"#;
        ok(json!({"op":"load","files":[input]}));
        ok(json!({"op":"run","filter":"","view":view()}));
        let text = |col| ok(cell(0, col))["text"].clone();
        assert_eq!(text(1), "18446744073709551615");
        assert_eq!(text(2), r#"a "b""#);
        assert_eq!(text(3), r#"{"k": [1.5, null]}"#);
    }

    #[test]
    fn rewrite_state() {
        ok(json!({"op":"load","files":[r#"[{"a":1,"b":2},{"a":3,"b":4}]"#]}));
        ok(json!({"op":"run","filter":"","view":view()}));
        let state = |(row, col), (y, x), transposed| {
            json!({
                "cursor": { "y": row, "x": col },
                "content_base": { "y": y, "x": x },
                "transposed": transposed,
                "free": false,
            })
        };
        let request = |action: &str, cell, transposed| {
            let mut state = state(cell, (30, 40), transposed);
            state["free"] = json!(true);
            json!({ "op": "rewrite", "action": action, "prompt": "", "state": state })
        };
        let get = |action, transposed| ok(request(action, (1, 2), transposed))["state"].clone();
        assert_eq!(get("enter_cell", false), Value::Null);
        assert_eq!(get("delete_col", false), state((1, 2), (30, 40), false));
        assert_eq!(get("select_col", false), state((1, 0), (30, 0), false));
        assert_eq!(get("sort_by_col", false), state((0, 2), (0, 40), false));
        assert_eq!(get("transpose_data", false), state((1, 2), (0, 0), false));
        // Transposed on screen: rows and columns of the scroll offset swap.
        assert_eq!(get("select_col", true), state((1, 0), (0, 40), true));
        assert_eq!(get("sort_by_col", true), state((0, 2), (30, 0), true));
        // Not actions that rewrite the prompt.
        assert!(err(request("up", (0, 0), false)).contains("does not rewrite"));
        assert!(err(request("nope", (0, 0), false)).contains("unknown variant"));
    }

    #[test]
    fn prelude_and_errors() {
        ok(json!({"op":"load","files":[r#"[{"a":{"x":1,"y":2}}]"#]}));
        let run = ok(json!({"op":"run","filter":"map_values(expand(\"a\"))","view":view()}));
        let headers: Vec<String> = run["layout"]["col_headers"]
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
        assert_eq!(run["layout"]["shape"]["rows"], 3);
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
        let headers = run["layout"]["col_headers"].as_array().unwrap();
        let b = headers.iter().position(|h| text(h) == "b").unwrap();
        let cell = |row| cell(row, b);
        assert_eq!(ok(cell(0))["text"], "2");
        assert_eq!(ok(cell(1))["text"], "null");
        assert_eq!(err(cell(2)), r#"Cannot index number with string "b""#);
        assert_eq!(ok(cell(3))["text"], "null");
    }

    #[test]
    fn raw_view() {
        ok(json!({"op":"load","files":[r#"{"a":[1,"x"],"b":null}"#]}));
        let run = ok(json!({"op":"run","filter":"","view":view()}));
        assert_eq!(run["lines"], 7);
        let raw = ok(json!({"op":"raw_lines","start":1,"count":3}));
        let lines: Vec<String> = raw["lines"].as_array().unwrap().iter().map(text).collect();
        assert_eq!(lines, [r#"  "a": ["#, "    1,", r#"    "x""#]);
        let enter = |line| ok(json!({"op":"raw_enter","prompt":"","line":line}))["prompt"].clone();
        assert_eq!((enter(0), enter(3)), (Value::Null, json!(".a[1]")));
        // null keeps the table, but the raw view shows it.
        let run = ok(json!({"op":"run","filter":".b","view":view()}));
        assert_eq!(
            (&run["message"], &run["lines"]),
            (&json!("null"), &json!(1))
        );
        assert_eq!(ok(json!({"op":"raw_text"}))["text"], "null");
        let cell = ok(cell(0, 1));
        assert_eq!(cell["text"], "1");
        // A string is shown as plain text.
        ok(json!({"op":"run","filter":".a[1] + \"\\nyz\"","view":view()}));
        assert_eq!(ok(json!({"op":"raw_text"}))["text"], "x\nyz");
        assert_eq!(ok(json!({"op":"output"}))["text"], r#""x\nyz""#);
    }

    #[test]
    fn search() {
        ok(json!({"op":"load","files":[r#"[{"name":"alice","city":"Berlin"},{"name":"bob"}]"#]}));
        ok(json!({"op":"run","filter":"","view":view()}));
        let search = |panel: &str, query: &str, from: Value, forward: bool, view: Value| {
            let request = json!({
                "op": "search", "panel": panel, "query": query,
                "from": from, "forward": forward, "view": view,
            });
            ok(request)["found"].clone()
        };
        let first = json!({ "y": -1, "x": -1 });
        // Cells and headers of the table as shown, row by row.
        assert_eq!(
            search("table", "b", first.clone(), true, view()),
            json!({ "y": 0, "x": 2 })
        );
        let from = json!({ "y": 0, "x": 3 });
        assert_eq!(
            search("table", "b", from, true, view()),
            json!({ "y": 1, "x": 1 })
        );
        assert_eq!(
            search("table", "city", first.clone(), true, view()),
            json!({ "y": -1, "x": 2 })
        );
        let mut transposed = view();
        transposed["transposed"] = json!(true);
        assert_eq!(
            search("table", "city", first.clone(), true, transposed),
            json!({ "y": 2, "x": -1 })
        );
        assert_eq!(
            search("table", "x", first.clone(), true, view()),
            Value::Null
        );
        // The raw view's lines.
        let last = json!({ "y": i32::MAX, "x": i32::MAX });
        // Backwards, the last match on `    "name": "bob"`.
        assert_eq!(
            search("raw_view", "b", last, false, view()),
            json!({ "y": 6, "x": 15 })
        );
    }
}
