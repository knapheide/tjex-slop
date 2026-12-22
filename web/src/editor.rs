//! Key handling and the prompt editor, as in the terminal version.
//!
//! The page sends key presses by their curses-style names (the same names
//! `tjex::keys::key_name` gives in the terminal, and that the config file
//! uses). They are dispatched like `Tjex::handle_key` does: first the active
//! panel's bindings, then the global ones. The prompt is tjex's own
//! [`TextEditPanel`], with its emacs bindings, kill ring and undo history,
//! and the same command history (`↑`/`↓`, `⏎` to add).

use serde::Deserialize;
use serde_json::{Value, json};
use tjex::app::{GlobalAction, default_bindings_info, global_bindings};
use tjex::bindings::KeyBindings;
use tjex::command_history::CommandHistory;
use tjex::keys::reverse_alias;
use tjex::raw_view::{RawViewAction, raw_view_bindings};
use tjex::table_panel::{TableAction, table_bindings};
use tjex::text_panel::{PromptAction, PromptEdit, TextEditPanel, prompt_bindings};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    Prompt,
    Table,
    RawView,
}

pub struct Editor {
    prompt: TextEditPanel,
    command_history: CommandHistory<PromptEdit>,
    prompt_bindings: KeyBindings<PromptAction>,
    table_bindings: KeyBindings<TableAction>,
    raw_view_bindings: KeyBindings<RawViewAction>,
    global_bindings: KeyBindings<GlobalAction>,
}

impl Default for Editor {
    fn default() -> Self {
        Editor {
            prompt: TextEditPanel::new(""),
            command_history: CommandHistory::default(),
            prompt_bindings: prompt_bindings(),
            table_bindings: table_bindings(),
            raw_view_bindings: raw_view_bindings(),
            global_bindings: global_bindings(),
        }
    }
}

/// A character that may be inserted into the prompt.
fn insertable(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c != '\n' && !c.is_control() => Some(c),
        _ => None,
    }
}

impl Editor {
    /// Handle a key press in `panel`. `text` is the character the keyboard
    /// layout produced, if any: it is inserted when `key` is not bound (e.g.
    /// `M-5` on a layout where Option+5 types `[`).
    ///
    /// The response names what the page has to do (`"table"`: a table
    /// action, `"global"`: a global action other than undo/redo, `"copy"`:
    /// copy the prompt), or `"unhandled": true`.
    pub fn key(&mut self, panel: Panel, key: &str, text: Option<&str>) -> Value {
        let mut response = json!({});
        match panel {
            Panel::Table => match self.table_bindings.get(key) {
                Some(action) => response = table(action),
                None => response = self.global(self.global_bindings.get(key)),
            },
            Panel::RawView => match self.raw_view_bindings.get(key) {
                Some(action) => response = raw_view(action),
                None => response = self.global(self.global_bindings.get(key)),
            },
            Panel::Prompt => match self.prompt_bindings.get(key) {
                Some(action) => response = self.prompt_action(action),
                None => {
                    if let Some(c) = insertable(key) {
                        self.prompt.insert_char(c);
                    } else {
                        response = self.global(self.global_bindings.get(key));
                        if response.get("unhandled").is_some()
                            && let Some(c) = text.and_then(insertable)
                        {
                            self.prompt.insert_char(c);
                            response = json!({});
                        }
                    }
                }
            },
        }
        response["state"] = self.state();
        response
    }

    /// Run a function by its name in the hotkey list (`panel` is `global`,
    /// `prompt` or `table`), as if one of its keys had been pressed.
    pub fn call(&mut self, panel: &str, name: &str) -> Value {
        fn find<A: Copy>(b: &KeyBindings<A>, name: &str) -> Option<A> {
            b.functions
                .iter()
                .find(|f| f.name == name)
                .map(|f| f.action)
        }
        let mut response = match panel {
            "global" => match find(&self.global_bindings, name) {
                Some(action) => self.global(Some(action)),
                None => json!({ "unhandled": true }),
            },
            "prompt" => match find(&self.prompt_bindings, name) {
                Some(action) => self.prompt_action(action),
                None => json!({ "unhandled": true }),
            },
            "table" => find(&self.table_bindings, name).map_or(json!({ "unhandled": true }), table),
            "raw_view" => {
                (find(&self.raw_view_bindings, name)).map_or(json!({ "unhandled": true }), raw_view)
            }
            _ => json!({ "unhandled": true }),
        };
        response["state"] = self.state();
        response
    }

    fn prompt_action(&mut self, action: PromptAction) -> Value {
        match action {
            PromptAction::Copy => return json!({ "copy": self.prompt.content() }),
            PromptAction::HistoryPrev => {
                if let Some(edit) = self.command_history.older(self.prompt.edit()) {
                    self.prompt.set_edit(edit);
                }
            }
            PromptAction::HistoryNext => {
                if let Some(edit) = self.command_history.newer(self.prompt.edit()) {
                    self.prompt.set_edit(edit);
                }
            }
            PromptAction::Submit => self.command_history.push(self.prompt.edit()),
            action => self.prompt.do_action(action),
        }
        json!({})
    }

    fn global(&mut self, action: Option<GlobalAction>) -> Value {
        match action {
            Some(GlobalAction::Undo) => self.prompt.undo(),
            Some(GlobalAction::Redo) => self.prompt.redo(),
            Some(action) => return json!({ "global": format!("{action:?}") }),
            None => return json!({ "unhandled": true }),
        }
        json!({})
    }

    /// Insert pasted text. Line breaks and tabs become spaces.
    pub fn insert(&mut self, text: &str) -> Value {
        for c in text.chars() {
            let c = if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            };
            if !c.is_control() {
                self.prompt.insert_char(c);
            }
        }
        self.state()
    }

    /// Replace the prompt (a table action), recording it in the history.
    pub fn set(&mut self, text: &str) -> Value {
        self.prompt.set_content(text);
        self.state()
    }

    pub fn set_cursor(&mut self, cursor: usize) -> Value {
        self.prompt.set_cursor(cursor);
        self.state()
    }

    pub fn state(&self) -> Value {
        json!({ "text": self.prompt.content(), "cursor": self.prompt.cursor })
    }
}

fn table(action: TableAction) -> Value {
    json!({ "table": format!("{action:?}") })
}

fn raw_view(action: RawViewAction) -> Value {
    json!({ "raw_view": format!("{action:?}") })
}

/// The default key bindings, as in the README's hotkey tables: per panel,
/// each function with its keys (by their readable names, e.g. `C-k`).
pub fn hotkeys() -> Value {
    let panels: Vec<Value> = default_bindings_info()
        .into_iter()
        .filter(|(panel, _)| ["global", "prompt", "table", "raw_view"].contains(panel))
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

    fn typ(e: &mut Editor, s: &str) {
        for c in s.chars() {
            e.key(Panel::Prompt, &c.to_string(), None);
        }
    }

    fn text(e: &Editor) -> String {
        e.state()["text"].as_str().unwrap().to_string()
    }

    #[test]
    fn emacs_editing() {
        let mut e = Editor::default();
        typ(&mut e, ".foo | .bar");
        e.key(Panel::Prompt, "\x01", None); // C-a
        e.key(Panel::Prompt, "M-f", None);
        e.key(Panel::Prompt, "\x0b", None); // C-k
        assert_eq!(text(&e), ".foo");
        e.key(Panel::Prompt, "\x01", None);
        e.key(Panel::Prompt, "\x19", None); // C-y
        assert_eq!(text(&e), " | .bar.foo");
        e.key(Panel::Prompt, "\x1f", None); // C-_
        assert_eq!(text(&e), ".foo");
        e.key(Panel::Prompt, "M-_", None);
        assert_eq!(text(&e), " | .bar.foo");
        e.key(Panel::Prompt, "KEY_BACKSPACE", None);
        assert_eq!(text(&e), " | .ba.foo");
        assert_eq!(e.state()["cursor"], 6);
    }

    #[test]
    fn dispatch() {
        let mut e = Editor::default();
        assert_eq!(e.key(Panel::Table, "KEY_UP", None)["table"], "Up");
        assert_eq!(e.key(Panel::Table, "\n", None)["table"], "EnterCell");
        assert_eq!(e.key(Panel::Prompt, "\n", None)["global"], json!(null));
        assert_eq!(e.key(Panel::Prompt, "M-o", None)["global"], "ToggleActive");
        assert_eq!(e.key(Panel::Prompt, "KEY_F(5)", None)["unhandled"], true);
        assert_eq!(e.key(Panel::RawView, "M->", None)["raw_view"], "LastLine");
        assert_eq!(e.key(Panel::RawView, "\t", None)["global"], "ToggleRawView");
        // An unbound Alt combination types what the layout produces.
        e.key(Panel::Prompt, "M-5", Some("["));
        assert_eq!(text(&e), "[");
        assert_eq!(e.key(Panel::Prompt, "M-w", None)["copy"], "[");
    }

    #[test]
    fn history_like_tjex() {
        let mut e = Editor::default();
        e.set(".a");
        e.set(".a.b");
        typ(&mut e, " | x");
        // ESC first records the typing, then goes back.
        e.key(Panel::Table, "ESC", None);
        assert_eq!(text(&e), ".a.b");
        e.key(Panel::Table, "ESC", None);
        assert_eq!(text(&e), ".a");
        e.key(Panel::Prompt, "M-_", None);
        e.key(Panel::Prompt, "M-_", None);
        assert_eq!(text(&e), ".a.b | x");
    }

    #[test]
    fn command_history_like_tjex() {
        let mut e = Editor::default();
        typ(&mut e, ".a");
        e.key(Panel::Prompt, "\n", None);
        e.set(".b");
        e.key(Panel::Prompt, "\n", None);
        // Up right after submitting skips the identical newest entry.
        e.key(Panel::Prompt, "KEY_UP", None);
        assert_eq!(text(&e), ".a");
        // Each entry has its own undo history: undo stays within ".a".
        typ(&mut e, ".x");
        e.key(Panel::Prompt, "\x1f", None);
        assert_eq!(text(&e), ".a");
        e.key(Panel::Prompt, "KEY_DOWN", None);
        assert_eq!(text(&e), ".b");
    }

    #[test]
    fn hotkey_list() {
        let h = hotkeys();
        let names: Vec<&str> = h
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["panel"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["global", "prompt", "table", "raw_view"]);
        let kill = h[1]["functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "kill_line")
            .unwrap();
        assert_eq!(kill["keys"], json!(["C-k"]));
    }

    #[test]
    fn call_by_name() {
        let mut e = Editor::default();
        typ(&mut e, ".a.b");
        e.call("prompt", "backward_word");
        e.call("prompt", "kill_line");
        assert_eq!(text(&e), ".a.");
        e.call("global", "undo");
        assert_eq!(text(&e), ".a.b");
        assert_eq!(e.call("table", "enter_cell")["table"], "EnterCell");
        assert_eq!(e.call("global", "reload")["global"], "Reload");
        assert_eq!(e.call("table", "nope")["unhandled"], true);
        assert_eq!(e.call("raw_view", "last_line")["raw_view"], "LastLine");
    }
}
