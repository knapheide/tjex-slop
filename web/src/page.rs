//! The page side: a tjex [`Session`], which must answer every key press at
//! once.
//!
//! The page sends key presses by their curses-style names (the same names
//! `tjex::keys::key_name` gives in the terminal, and that the config file
//! uses) and everything else that happens as a [`Request`]. Each response
//! says what to show now, and lists the [`Effect`]s to carry out, most of
//! which are requests to the worker (see [`crate::data`]).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tjex::app::default_bindings_info;
use tjex::config::Config;
use tjex::keys::reverse_alias;
use tjex::point::Point;
use tjex::raw_view::RawViewNav;
use tjex::session::{Effect, Finished, Panel, Session};
use tjex::table_actions::Rewritten;
use tjex::table_nav::{TableNav, TableShape, TableView};

use crate::{Response, to_value};

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// The default key bindings, per panel (see [`hotkeys`]).
    Hotkeys,
    /// The input is loaded: run the prompt's filter.
    Start,
    /// Only take over the [`Viewport`].
    Sync,
    /// A key press in the active panel (see [`Session::key`]).
    Key {
        key: String,
        text: Option<String>,
    },
    /// Run a function from the hotkey list by name.
    Call {
        panel: String,
        name: String,
    },
    /// Insert pasted text into the prompt.
    PromptInsert {
        text: String,
    },
    /// Replace the prompt, recording the change in its history.
    PromptSet {
        text: String,
    },
    /// Move the prompt's cursor.
    PromptCursor {
        cursor: usize,
    },
    /// A panel got the focus.
    Focus {
        panel: Panel,
    },
    /// The mouse was used in the table or raw view.
    Pointer,
    /// Select a row and/or column of the table on screen.
    Select {
        row: Option<i32>,
        col: Option<i32>,
    },
    /// Select a line of the raw view.
    SelectLine {
        line: i32,
    },
    /// Scroll the raw view by lines and characters.
    ScrollRaw {
        by: Point,
    },
    /// Outcomes of effects.
    Finished {
        finished: Finished,
    },
    Shape {
        shape: TableShape,
    },
    Rewritten {
        rewritten: Rewritten,
    },
    ScrollRight {
        widest: i32,
    },
}

/// Units per row and character for [`Viewport`] (see [`TableNav::cell`]):
/// the browser scrolls by pixels.
const CELL: Point = Point::new(1000, 1000);

/// Sizes and scroll position on screen.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Viewport {
    /// Size and scroll offset of the table, in units of [`CELL`].
    table: Point,
    scroll: Point,
    /// Size of the raw view in lines and characters.
    raw: Point,
}

#[derive(Serialize)]
struct Shown {
    /// Whether a key press did something.
    handled: bool,
    effects: Vec<Effect>,
    prompt: Prompt,
    active: Panel,
    table: ShownTable,
    raw: ShownRawView,
    /// Whether the raw view is shown in place of the table.
    shows_raw_view: bool,
    /// Whether there is an output to copy or save.
    has_output: bool,
}

#[derive(Serialize)]
struct Prompt {
    text: String,
    cursor: usize,
}

#[derive(Serialize)]
struct ShownTable {
    /// The cursor on screen.
    cursor: Point,
    scroll: Point,
    /// The cursor was scrolled off the screen.
    free: bool,
    /// The layout is outdated until the next `shape`.
    pending: bool,
    highlight_cross: bool,
    view: TableView,
}

#[derive(Serialize)]
struct ShownRawView {
    cursor: i32,
    offset: Point,
    /// First and last visible line (counted from 1) and the number of lines.
    position: (i32, i32, i32),
}

pub struct Page {
    session: Session<Box<TableNav>, Box<RawViewNav>>,
}

impl Default for Page {
    fn default() -> Self {
        let mut table = TableNav::new(Config::default().max_cell_width);
        table.cell = CELL;
        table.free_scroll = true;
        Page {
            session: Session::new("", Box::new(table), Box::new(RawViewNav::default())),
        }
    }
}

impl Page {
    pub fn handle(&mut self, request: Request, viewport: Option<Viewport>) -> Response {
        let session = &mut self.session;
        if let Some(viewport) = viewport {
            session.table.size = viewport.table;
            session.table.set_base(viewport.scroll);
            session.raw_view.set_size(viewport.raw);
        }
        let mut effects = Vec::new();
        let mut handled = true;
        match request {
            Request::Hotkeys => return Ok(hotkeys()),
            Request::Start => session.update(false, &mut effects),
            Request::Sync => {}
            Request::Key { key, text } => {
                handled = session.key(&key, text.as_deref(), &mut effects);
            }
            Request::Call { panel, name } => session.call(&panel, &name, &mut effects),
            Request::PromptInsert { text } => {
                // Line breaks and tabs become spaces.
                for c in text.chars() {
                    let c = if "\n\r\t".contains(c) { ' ' } else { c };
                    if !c.is_control() {
                        session.prompt.insert_char(c);
                    }
                }
                session.update(false, &mut effects);
            }
            Request::PromptSet { text } => session.set_prompt(&text, &mut effects),
            Request::PromptCursor { cursor } => session.prompt.set_cursor(cursor),
            Request::Focus { panel } => session.set_active(panel),
            Request::Pointer => session.reset_recenter(),
            Request::Select { row, col } => session.table.select(row, col),
            Request::SelectLine { line } => session.raw_view.select(line),
            Request::ScrollRaw { by } => session.raw_view.scroll_by(by),
            Request::Finished { finished } => session.finished(finished, &mut effects),
            Request::Shape { shape } => session.table_shape(&shape, &mut effects),
            Request::Rewritten { rewritten } => session.rewritten(rewritten, &mut effects),
            Request::ScrollRight { widest } => session.raw_view.scroll_right(widest),
        }
        self.shown(handled, effects)
    }

    fn shown(&self, handled: bool, effects: Vec<Effect>) -> Response {
        let s = &self.session;
        to_value(Shown {
            handled,
            effects,
            prompt: Prompt {
                text: s.prompt.content(),
                cursor: s.prompt.cursor,
            },
            active: s.active(),
            table: ShownTable {
                cursor: s.table.cursor,
                scroll: s.table.base(),
                free: s.table.state().free,
                pending: s.table.awaits_shape(),
                highlight_cross: s.table.highlight_cross,
                view: s.table.view(),
            },
            raw: ShownRawView {
                cursor: s.raw_view.cursor,
                offset: s.raw_view.offset,
                position: s.raw_view.position(),
            },
            shows_raw_view: s.shows_raw_view(),
            has_output: s.has_output(),
        })
    }
}

/// The default key bindings, as in the README's hotkey tables: per panel,
/// each function with its keys (by their readable names, e.g. `C-k`).
fn hotkeys() -> Value {
    let panels: Vec<Value> = default_bindings_info()
        .into_iter()
        .filter(|&(panel, _)| panel != "help")
        .map(|(panel, functions)| {
            let functions: Vec<Value> = functions
                .iter()
                .map(|f| {
                    let keys: Vec<&str> = f.keys.iter().map(|k| reverse_alias(k)).collect();
                    let description = (f.description.unwrap_or("").split_whitespace())
                        .collect::<Vec<_>>()
                        .join(" ");
                    json!({ "name": f.name, "keys": keys, "description": description })
                })
                .collect();
            json!({ "panel": panel, "functions": functions })
        })
        .collect();
    json!(panels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(page: &mut Page, request: Value) -> Value {
        let request = serde_json::from_value(request).unwrap();
        page.handle(request, None).unwrap()
    }

    fn key(page: &mut Page, key: &str) -> Value {
        ok(page, json!({ "op": "key", "key": key }))
    }

    fn typ(page: &mut Page, s: &str) {
        for c in s.chars() {
            key(page, &c.to_string());
        }
    }

    fn page(panel: &str) -> Page {
        let mut page = Page::default();
        ok(&mut page, json!({ "op": "focus", "panel": panel }));
        ok(&mut page, json!({ "op": "start" }));
        page
    }

    fn text(page: &Page) -> String {
        page.session.prompt.content()
    }

    #[test]
    fn emacs_editing() {
        let mut p = page("prompt");
        typ(&mut p, ".foo | .bar");
        key(&mut p, "\x01"); // C-a
        key(&mut p, "M-f");
        key(&mut p, "\x0b"); // C-k
        assert_eq!(text(&p), ".foo");
        key(&mut p, "\x01");
        key(&mut p, "\x19"); // C-y
        assert_eq!(text(&p), " | .bar.foo");
        key(&mut p, "\x1f"); // C-_
        assert_eq!(text(&p), ".foo");
        key(&mut p, "M-_");
        assert_eq!(text(&p), " | .bar.foo");
        let shown = key(&mut p, "KEY_BACKSPACE");
        assert_eq!(
            shown["prompt"],
            json!({ "text": " | .ba.foo", "cursor": 6 })
        );
    }

    #[test]
    fn pasting() {
        let mut p = page("prompt");
        ok(
            &mut p,
            json!({ "op": "prompt_insert", "text": "a\n\tb\u{7}" }),
        );
        assert_eq!(text(&p), "a  b");
    }

    #[test]
    fn dispatch() {
        let mut p = page("prompt");
        let shown = key(&mut p, "\n");
        assert_eq!(shown["effects"][0]["type"], "run");
        assert_eq!(key(&mut p, "KEY_F(5)")["handled"], false);
        assert_eq!(key(&mut p, "M-w")["effects"][0]["type"], "copy_text");
        ok(&mut p, json!({ "op": "focus", "panel": "table" }));
        let shown = key(&mut p, "k");
        assert_eq!(shown["effects"][0]["type"], "rewrite");
        assert_eq!(shown["effects"][0]["action"], "delete_col");
        ok(&mut p, json!({ "op": "focus", "panel": "raw_view" }));
        assert_eq!(key(&mut p, "M-w")["effects"][0]["type"], "copy_raw_view");
    }

    #[test]
    fn history_like_tjex() {
        let mut p = page("prompt");
        for text in [".a", ".a.b"] {
            ok(&mut p, json!({ "op": "prompt_set", "text": text }));
        }
        typ(&mut p, " | x");
        // ESC first records the typing, then goes back.
        ok(&mut p, json!({ "op": "focus", "panel": "table" }));
        key(&mut p, "ESC");
        assert_eq!(text(&p), ".a.b");
        key(&mut p, "ESC");
        assert_eq!(text(&p), ".a");
        key(&mut p, "M-_");
        key(&mut p, "M-_");
        assert_eq!(text(&p), ".a.b | x");
    }

    #[test]
    fn hotkey_list() {
        let h = hotkeys();
        let names: Vec<&str> = (h.as_array().unwrap().iter())
            .map(|p| p["panel"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["global", "prompt", "table", "raw_view"]);
        let kill = (h[1]["functions"].as_array().unwrap().iter())
            .find(|f| f["name"] == "kill_line")
            .unwrap();
        assert_eq!(kill["keys"], json!(["C-k"]));
    }
}
