//! The main application: wires panels, key bindings and jq together.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use crate::bindings::{FunctionInfo, KeyBindings};
use crate::config::{Config, make_bindings_table};
use crate::error::{Result, TjexError};
use crate::help::{HelpAction, HelpOverlay, available_bindings, display_key, help_bindings};
use crate::jq::{
    Jq, JqResult, PENDING_MESSAGE, append_filter, append_selector, key_to_selector,
    keys_to_selector, standalone_selector,
};
use crate::json::{dumps, dumps_str};
use crate::json_table::TableKey;
use crate::log;
use crate::point::Point;
use crate::raw_view::{RawViewAction, RawViewPanel, RawViewState, raw_view_bindings};
use crate::screen::{A_DIM, A_NORMAL, Region, Screen};
use crate::search::{ISearch, SearchAction, Searchable, search_bindings};
use crate::table_panel::{TableAction, TablePanel, TableState, table_bindings};
use crate::text_panel::{PromptAction, TextEditPanel, TextPanel, prompt_bindings};

/// Something that can display the screen and deliver key presses.
pub trait Ui {
    /// The next key press, if one is available right now.
    fn next_key(&mut self) -> Option<String>;
    /// Wait a little while for something to happen.
    fn idle(&mut self);
    fn size(&mut self) -> Point;
    fn present(&mut self, screen: &Screen);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Key(String),
    Status(String),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalAction {
    Quit,
    ToggleActive,
    Undo,
    Redo,
    AddToHistory,
    Reload,
    ToggleRawView,
    Help,
}

pub fn global_bindings() -> KeyBindings<GlobalAction> {
    use GlobalAction::*;
    let mut b = KeyBindings::default();
    b.add(&["C-q", "q"], "quit", None, Quit);
    b.add(
        &["M-o", "C-o"],
        "toggle_active",
        Some("Toggle active panel between prompt and table (or raw view, if open)"),
        ToggleActive,
    );
    b.add(&["C-_", "ESC"], "undo", None, Undo);
    b.add(&["M-_"], "redo", None, Redo);
    b.add(
        &["M-\n"],
        "add_to_history",
        Some("Append tjex call with current command to shell's history"),
        AddToHistory,
    );
    b.add(
        &["g", "\n", "C-g"],
        "reload",
        Some("Re-run the current filter."),
        Reload,
    );
    b.add(
        &["\t"],
        "toggle_raw_view",
        Some(
            "Toggle the raw view: the output of the current filter as pretty-printed json,\n\
             or as plain text if it is a single string.\n\
             The scroll position is remembered per jq filter.\n",
        ),
        ToggleRawView,
    );
    b.add(
        &["?", "KEY_F(1)", "M-?"],
        "help",
        Some("Show the hotkeys that are available right now"),
        Help,
    );
    b
}

/// Default key bindings of all panels, under the names used in the config file.
pub fn default_bindings_info() -> Vec<(&'static str, Vec<FunctionInfo>)> {
    vec![
        ("global", global_bindings().info()),
        ("prompt", prompt_bindings().info()),
        ("table", table_bindings().info()),
        ("raw_view", raw_view_bindings().info()),
        ("search", search_bindings().info()),
        ("help", help_bindings().info()),
    ]
}

/// The hotkey tables as included in the README.
pub fn hotkey_table() -> String {
    let [global, prompt, table, raw_view, search, help]: [_; 6] = default_bindings_info()
        .into_iter()
        .map(|(_, info)| info)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    make_bindings_table(&[
        ("Global", global),
        ("In Prompt", prompt),
        ("In Table", table),
        ("In Raw View", raw_view),
        ("While Searching", search),
        ("In Help", help),
    ])
}

/// Quote a string for bash, like Python's `shlex.quote`.
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || "@%+=:,./-".contains(c))
    {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Active {
    Table,
    Prompt,
    RawView,
}

/// Where the cursor was when a search started, to go back there if it is
/// cancelled.
#[derive(Clone, Copy, Debug)]
enum SearchOrigin {
    Table(TableState),
    RawView(RawViewState),
}

/// A running search in the table or the raw view (whichever is active).
struct ActiveSearch {
    isearch: ISearch,
    origin: SearchOrigin,
}

/// The panel that is searched while `active` is active.
fn search_panel<'a>(
    active: Active,
    table: &'a mut TablePanel,
    raw_view: &'a mut RawViewPanel,
) -> &'a mut dyn Searchable {
    match active {
        Active::RawView => raw_view,
        _ => table,
    }
}

pub struct Tjex {
    config: Config,
    /// Command line arguments, used to reconstruct the tjex call for the shell history.
    pub argv: Vec<String>,
    screen: Screen,
    screen_size: Point,
    table: TablePanel,
    raw_view: RawViewPanel,
    /// What the main area shows, and so what `toggle_active` switches to from the prompt:
    /// the table or the raw view.
    prompt_other: Active,
    /// The filter whose output is shown in the raw view.
    raw_view_command: String,
    /// Scroll position and cursor of the raw view per filter.
    raw_view_history: HashMap<String, RawViewState>,
    prompt_head: TextPanel,
    prompt: TextEditPanel,
    status: TextPanel,
    status_detail: TextPanel,
    status_detail_height: i32,
    active: Active,
    jq: Jq,
    current_command: String,
    table_cursor_history: HashMap<String, TableState>,
    bindings: KeyBindings<GlobalAction>,
    prompt_bindings: KeyBindings<PromptAction>,
    table_bindings: KeyBindings<TableAction>,
    raw_view_bindings: KeyBindings<RawViewAction>,
    search_bindings: KeyBindings<SearchAction>,
    search: Option<ActiveSearch>,
    /// The search string of the last search, for searching again.
    last_search: String,
    help_bindings: KeyBindings<HelpAction>,
    /// The help overlay, while it is open.
    help: Option<HelpOverlay>,
}

impl Tjex {
    pub fn new(config: Config, files: Vec<PathBuf>, command: &str, slurp: bool) -> Result<Self> {
        let mut tjex = Tjex {
            jq: Jq::new(
                files,
                slurp,
                config.jq_command.clone(),
                config.float_precision,
            ),
            table: TablePanel::new(config.max_cell_width),
            raw_view: RawViewPanel::default(),
            prompt_other: Active::Table,
            raw_view_command: command.to_string(),
            raw_view_history: HashMap::new(),
            config,
            argv: Vec::new(),
            screen: Screen::default(),
            screen_size: Point::ZERO,
            prompt_head: TextPanel::new("> ", false),
            prompt: TextEditPanel::new(command),
            status: TextPanel::new("", false),
            status_detail: TextPanel {
                attr: A_DIM,
                ..TextPanel::new("", true)
            },
            status_detail_height: 0,
            active: Active::Table,
            current_command: command.to_string(),
            table_cursor_history: HashMap::new(),
            bindings: global_bindings(),
            prompt_bindings: prompt_bindings(),
            table_bindings: table_bindings(),
            raw_view_bindings: raw_view_bindings(),
            search_bindings: search_bindings(),
            search: None,
            last_search: String::new(),
            help_bindings: help_bindings(),
            help: None,
        };
        tjex.table.highlight_background = tjex.config.highlight_background;
        tjex.table.search_background = tjex.config.search_background;
        tjex.raw_view.search_background = tjex.config.search_background;
        tjex.apply_config_bindings()?;
        Ok(tjex)
    }

    /// Set how the tjex builtins are made available to jq filters.
    pub fn set_jq_prelude(&mut self, prelude: crate::jq::Prelude) {
        self.jq.set_prelude(prelude);
    }

    fn apply_config_bindings(&mut self) -> Result<()> {
        for (panel, keys) in &self.config.bindings {
            for (key, function) in keys {
                let result = match panel.as_str() {
                    "global" => self.bindings.bind(key, function),
                    "prompt" => self.prompt_bindings.bind(key, function),
                    "table" => self.table_bindings.bind(key, function),
                    "raw_view" => self.raw_view_bindings.bind(key, function),
                    "search" => self.search_bindings.bind(key, function),
                    "help" => self.help_bindings.bind(key, function),
                    _ => Err(format!("Unknown panel {panel:?}")),
                };
                result.map_err(|e| TjexError::new(format!("bindings.{panel}: {e}")))?;
            }
        }
        Ok(())
    }

    fn resize(&mut self) {
        let size = self.screen_size;
        self.screen.resize(size);
        let screen = crate::screen::Region::new(Point::ZERO, size);
        let main = screen.sub(Point::ZERO, size - Point::new(3, 0));
        self.table.resize(main);
        self.raw_view.resize(main);
        self.prompt_head
            .resize(screen.sub(Point::new(size.y - 2, 0), Point::new(1, 2)));
        self.prompt
            .resize(screen.sub(Point::new(size.y - 2, 2), Point::new(1, size.x - 2)));
        self.status
            .resize(screen.sub(Point::new(size.y - 1, 0), Point::new(1, size.x)));
        let h = self.status_detail_height;
        self.status_detail
            .resize(screen.sub(Point::new(size.y - 2 - h, 0), Point::new(h, size.x)));
        if let Some(help) = &mut self.help {
            help.resize(screen.sub(Point::ZERO, Point::new(size.y - 2, size.x)));
        }
    }

    pub fn set_status(&mut self, msg: &str) {
        log::debug(msg);
        let lines: Vec<&str> = msg.lines().collect();
        self.status.content = lines.first().copied().unwrap_or("").to_string();
        if lines.len() <= 1 {
            self.status_detail_height = 0;
            self.status_detail.content = String::new();
        } else {
            self.status_detail_height = lines.len() as i32;
            self.status_detail.content = lines.join("\n");
        }
        self.resize();
    }

    /// Process a finished jq run. Returns true if a redraw is necessary.
    fn update_jq_status(&mut self, block: bool) -> bool {
        let Some(JqResult {
            message,
            table,
            doc,
        }) = self.jq.status(block)
        else {
            return false;
        };
        if message == PENDING_MESSAGE {
            // If result is pending, don't clear previous error message
            let changed = self.status.content != message;
            self.status.content = message;
            return changed;
        }
        self.set_status(&message);
        if doc.is_some() || table.is_some() {
            // The panels forget their search match when they get new content.
            self.end_search(false);
        }
        if let (Some(doc), Some(command)) = (doc, self.jq.command.clone()) {
            let previous = std::mem::replace(&mut self.raw_view_command, command.clone());
            self.raw_view_history
                .insert(previous, self.raw_view.state());
            let state = self
                .raw_view_history
                .get(&command)
                .copied()
                .unwrap_or_default();
            self.raw_view.update(doc, state);
        }
        if let (Some(table), Some(command)) = (table, self.jq.command.clone()) {
            self.table_cursor_history.insert(
                std::mem::take(&mut self.current_command),
                self.table.state(),
            );
            let state = self.table_cursor_history.get(&command).copied();
            self.current_command = command;
            self.table.update(table, state);
        }
        true
    }

    fn set_active(&mut self, active: Active) {
        self.active = active;
        self.table.active = active == Active::Table;
        self.prompt.active = active == Active::Prompt;
        self.raw_view.active = active == Active::RawView;
    }

    fn prompt_append(&mut self, command: &str, cursor: Option<TableState>) {
        let new_prompt = append_filter(&self.prompt.content(), command);
        if let Some(cursor) = cursor {
            self.table_cursor_history.insert(new_prompt.clone(), cursor);
        }
        self.prompt.set_content(&new_prompt);
    }

    fn append_history(&self) -> Event {
        let mut cmd = vec!["tjex".to_string()];
        let mut skip = false;
        for arg in self.argv.iter().skip(1) {
            if skip {
                skip = false;
            } else if arg == "-c" || arg == "--command" {
                skip = true;
            } else if !(arg.starts_with("-c") || arg.starts_with("--command")) {
                cmd.push(arg.clone());
            }
        }
        cmd.push("--command".to_string());
        cmd.push(self.prompt.content());
        let cmd_str = cmd
            .iter()
            .map(|a| shell_quote(a))
            .collect::<Vec<_>>()
            .join(" ");

        log::debug(&format!("Trying to add to atuin history: {cmd_str}"));
        let script = self
            .config
            .append_history_command
            .replace("{}", &shell_quote(&cmd_str));
        match Command::new("bash").args(["-c", &script]).output() {
            Ok(output) if output.status.success() => {
                Event::Status("Added to atuin history.".to_string())
            }
            Ok(output) => Event::Status(String::from_utf8_lossy(&output.stderr).into_owned()),
            Err(e) => Event::Status(e.to_string()),
        }
    }

    fn copy_json(&self, value: &Value) -> Result<Option<Event>> {
        let s = match value {
            Value::String(s) => s.clone(),
            v => dumps(v),
        };
        self.config.do_copy(&s)?;
        Ok(Some(Event::Status("Copied.".to_string())))
    }

    fn do_global(&mut self, action: GlobalAction) -> Result<Option<Event>> {
        match action {
            GlobalAction::Quit => return Ok(Some(Event::Quit)),
            GlobalAction::ToggleActive => match self.active {
                Active::Table | Active::RawView => {
                    self.prompt_other = self.active;
                    self.set_active(Active::Prompt);
                }
                Active::Prompt => {
                    self.update_jq_status(true);
                    let status = &self.jq.latest_status;
                    if self.prompt_other == Active::RawView {
                        if status.has_doc && self.raw_view.doc.is_some() {
                            self.set_active(Active::RawView);
                        }
                    } else if status.has_table {
                        self.set_active(Active::Table);
                    }
                }
            },
            GlobalAction::ToggleRawView => {
                // Swap table and raw view in the main area; the prompt keeps the focus.
                if self.shows_raw_view() {
                    self.prompt_other = Active::Table;
                    if self.active == Active::RawView {
                        self.set_active(Active::Table);
                    }
                    return Ok(None);
                }
                if self.active == Active::Prompt {
                    self.update_jq_status(true);
                    if !self.jq.latest_status.has_doc {
                        return Ok(None);
                    }
                }
                if self.raw_view.doc.is_some() {
                    self.prompt_other = Active::RawView;
                    if self.active == Active::Table {
                        self.set_active(Active::RawView);
                    }
                }
            }
            GlobalAction::Undo => self.prompt.undo(),
            GlobalAction::Redo => self.prompt.redo(),
            GlobalAction::AddToHistory => return Ok(Some(self.append_history())),
            GlobalAction::Reload => self.jq.update(&self.prompt.content(), true),
            GlobalAction::Help => self.open_help(),
        }
        Ok(None)
    }

    fn do_prompt(&mut self, action: PromptAction) -> Result<Option<Event>> {
        if action == PromptAction::Copy {
            self.config.do_copy(&self.prompt.content())?;
            return Ok(Some(Event::Status("Copied.".to_string())));
        }
        self.prompt.do_action(action);
        Ok(None)
    }

    fn do_table(&mut self, action: TableAction) -> Result<Option<Event>> {
        use TableAction::*;
        if self.table.do_action(action) {
            return Ok(None);
        }
        let not_iterable = || TjexError::new("Not an array or object");
        match action {
            CopyContent => {
                let value = self.jq.run_plain(None)?;
                self.config.do_copy(&dumps(&value))?;
                return Ok(Some(Event::Status("Copied.".to_string())));
            }
            EnterCell => {
                let selector = keys_to_selector(&[self.table.row_key()?, self.table.col_key()?]);
                self.prompt
                    .set_content(&append_selector(&self.prompt.content(), &selector));
            }
            EnterRow => {
                let selector = keys_to_selector(&[self.table.row_key()?]);
                self.prompt
                    .set_content(&append_selector(&self.prompt.content(), &selector));
            }
            CopyCellContent => {
                let selector = keys_to_selector(&[self.table.row_key()?, self.table.col_key()?]);
                let command = match self.jq.command.as_deref() {
                    None | Some("") => ".",
                    Some(c) => c,
                };
                let value = self
                    .jq
                    .run_plain(Some(&append_selector(command, &selector)))?;
                return self.copy_json(&value);
            }
            ExpandRow => {
                let key = self.table.row_key()?;
                let filter = format!("expand({})", key_json(key).ok_or_else(not_iterable)?);
                self.prompt_append(&filter, Some(self.table.state()));
            }
            ExpandCol => {
                let key = self.table.col_key()?;
                let filter = format!(
                    "map_values(expand({}))",
                    key_json(key).ok_or_else(not_iterable)?
                );
                self.prompt_append(&filter, Some(self.table.state()));
            }
            ExpandAllRows => {
                self.prompt_append("expand_all", Some(self.table.state()));
            }
            ExpandAllCols => {
                self.prompt_append("map_values(expand_all)", Some(self.table.state()));
            }
            DeleteRow => {
                let key = self.table.row_key()?;
                let filter = format!("delkey({})", key_json(key).ok_or_else(not_iterable)?);
                self.prompt_append(&filter, Some(self.table.state()));
            }
            DeleteCol => {
                let key = self.table.col_key()?;
                let filter = format!(
                    "map_values(delkey({}))",
                    key_json(key).ok_or_else(not_iterable)?
                );
                self.prompt_append(&filter, Some(self.table.state()));
            }
            SelectCol => {
                let key = self.table.col_key()?;
                if *key == TableKey::Undefined {
                    return Err(not_iterable());
                }
                let filter = format!("map_values({})", standalone_selector(&key_to_selector(key)));
                self.prompt_append(&filter, Some(self.table.state().row_only()));
            }
            SortByCol => {
                if !matches!(self.table.row_key()?, TableKey::Int(_)) {
                    return Err(TjexError::new("Not an array"));
                }
                let key = self.table.col_key()?;
                if *key == TableKey::Undefined {
                    self.prompt
                        .set_content(&append_filter(&self.prompt.content(), "sort"));
                } else {
                    let filter = format!("sort_by({})", standalone_selector(&key_to_selector(key)));
                    self.prompt_append(&filter, Some(self.table.state().col_only()));
                }
            }
            SearchForward | SearchBackward => self.start_search(action == SearchForward),
            TransposeData => {
                // The data cell (r, c) moves to (c, r). Column 0 holds the
                // row summaries and is not data, so the indices shift by one.
                let state = self.table.state();
                let cursor = Point::new((state.cursor.x - 1).max(0), state.cursor.y + 1);
                let state = TableState {
                    cursor,
                    content_base: Point::ZERO,
                    ..state
                };
                self.prompt_append("transp", Some(state));
            }
            _ => unreachable!("handled by TablePanel::do_action"),
        }
        Ok(None)
    }

    fn do_raw_view(&mut self, action: RawViewAction) -> Result<Option<Event>> {
        if self.raw_view.do_action(action) {
            return Ok(None);
        }
        match action {
            RawViewAction::CopyContent => {
                if let Some(doc) = &self.raw_view.doc {
                    self.config.do_copy(&doc.text())?;
                    return Ok(Some(Event::Status("Copied.".to_string())));
                }
            }
            RawViewAction::Enter => {
                let path = self.raw_view.selected_path();
                if !path.is_empty() {
                    let keys: Vec<&TableKey> = path.iter().collect();
                    let selector = keys_to_selector(&keys);
                    self.prompt
                        .set_content(&append_selector(&self.prompt.content(), &selector));
                }
            }
            RawViewAction::SearchForward | RawViewAction::SearchBackward => {
                self.start_search(action == RawViewAction::SearchForward)
            }
            _ => unreachable!("handled by RawViewPanel::do_action"),
        }
        Ok(None)
    }

    fn start_search(&mut self, forward: bool) {
        let origin = match self.active {
            Active::RawView => SearchOrigin::RawView(self.raw_view.state()),
            _ => SearchOrigin::Table(self.table.state()),
        };
        let panel = search_panel(self.active, &mut self.table, &mut self.raw_view);
        self.search = Some(ActiveSearch {
            isearch: ISearch::new(panel, forward),
            origin,
        });
    }

    /// End the running search, if any. With `restore`, move the cursor back to
    /// where the search started.
    fn end_search(&mut self, restore: bool) {
        let Some(search) = self.search.take() else {
            return;
        };
        if !search.isearch.query().is_empty() {
            self.last_search = search.isearch.query().to_string();
        }
        search_panel(self.active, &mut self.table, &mut self.raw_view).show_match(None);
        if restore {
            match search.origin {
                SearchOrigin::Table(state) => self.table.set_state(state),
                SearchOrigin::RawView(state) => self.raw_view.set_state(state),
            }
        }
    }

    /// Let a running search handle a key press. Returns the key if it ends
    /// the search and should be handled as usual.
    fn search_handle_key(&mut self, key: String) -> Option<String> {
        let Some(search) = self.search.as_mut() else {
            return Some(key);
        };
        if key == "KEY_RESIZE" {
            return Some(key);
        }
        let isearch = &mut search.isearch;
        let panel = search_panel(self.active, &mut self.table, &mut self.raw_view);
        match self.search_bindings.get(&key) {
            Some(SearchAction::Next) => isearch.repeat(panel, true, &self.last_search),
            Some(SearchAction::Prev) => isearch.repeat(panel, false, &self.last_search),
            Some(SearchAction::DeleteChar) => {
                isearch.delete_char(panel);
            }
            Some(SearchAction::Accept) => self.end_search(false),
            Some(SearchAction::Cancel) => {
                if !isearch.remove_failing(panel) {
                    self.end_search(true);
                }
            }
            None => {
                let mut chars = key.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if !c.is_control() => isearch.type_char(panel, c),
                    _ => {
                        // Any other key ends the search and does what it usually does.
                        self.end_search(false);
                        return Some(key);
                    }
                }
            }
        }
        None
    }

    /// Open the help overlay with the hotkeys of the active panel and the
    /// global hotkeys that reach their function from it.
    fn open_help(&mut self) {
        let (name, panel) = match self.active {
            Active::Table => ("Table", self.table_bindings.info()),
            Active::Prompt => ("Prompt", self.prompt_bindings.info()),
            Active::RawView => ("Raw View", self.raw_view_bindings.info()),
        };
        let (panel, global) =
            available_bindings(panel, self.bindings.info(), self.active == Active::Prompt);
        let mut sections = vec![(name, panel)];
        if self.active != Active::Prompt {
            sections.push(("While Searching", self.search_bindings.info()));
        }
        sections.push(("Global", global));
        let footer = self
            .help_bindings
            .info()
            .into_iter()
            .find(|f| f.name == "close")
            .and_then(|f| f.keys.first().map(|k| format!("{}: close", display_key(k))))
            .unwrap_or_default();
        self.help = Some(HelpOverlay::new("Hotkeys", &footer, &sections));
        self.resize();
    }

    /// Handle a key press while the help overlay is open. Keys that the help
    /// bindings don't know only work if they are bound to `help` (closes the
    /// overlay) or `quit` globally. Returns true if tjex should quit.
    fn help_handle_key(&mut self, key: &str) -> bool {
        let Some(help) = &mut self.help else {
            return false;
        };
        match self.help_bindings.get(key) {
            Some(HelpAction::Close) => self.help = None,
            Some(action) => help.do_action(action),
            None => match self.bindings.get(key) {
                Some(GlobalAction::Help) => self.help = None,
                Some(GlobalAction::Quit) => return true,
                _ if key == "KEY_RESIZE" => self.resize(),
                _ => {}
            },
        }
        false
    }

    /// Let the active panel handle a key press.
    fn panel_handle_key(&mut self, key: String) -> Result<Option<Event>> {
        match self.active {
            Active::RawView => match self.raw_view_bindings.get(&key) {
                Some(action) => self.do_raw_view(action),
                None => Ok(Some(Event::Key(key))),
            },
            Active::Table => {
                let res = match self.table_bindings.get(&key) {
                    Some(action) => self.do_table(action)?,
                    None => Some(Event::Key(key)),
                };
                self.table.clamp_cursor();
                Ok(res)
            }
            Active::Prompt => match self.prompt_bindings.get(&key) {
                Some(action) => self.do_prompt(action),
                None => {
                    let mut chars = key.chars();
                    match (chars.next(), chars.next()) {
                        (Some(c), None) if c != '\n' && !c.is_control() => {
                            self.prompt.insert_char(c);
                            Ok(None)
                        }
                        _ => Ok(Some(Event::Key(key))),
                    }
                }
            },
        }
    }

    /// Handle a key press. Returns true if tjex should quit.
    fn handle_key(&mut self, key: String) -> Result<bool> {
        let Some(key) = self.search_handle_key(key) else {
            return Ok(false);
        };
        if self.help.is_some() {
            return Ok(self.help_handle_key(&key));
        }
        let Some(event) = self.panel_handle_key(key)? else {
            return Ok(false);
        };
        let event = match event {
            Event::Key(k) => match self.bindings.get(&k) {
                Some(action) => self.do_global(action)?,
                None => Some(Event::Key(k)),
            },
            event => Some(event),
        };
        match event {
            Some(Event::Quit) => return Ok(true),
            Some(Event::Status(msg)) => self.set_status(&msg),
            Some(Event::Key(k)) if k == "KEY_RESIZE" => self.resize(),
            _ => {}
        }
        Ok(false)
    }

    /// Whether the raw view is shown in place of the table: when it is active, or when the
    /// prompt was entered from it.
    fn shows_raw_view(&self) -> bool {
        self.active == Active::RawView
            || (self.active == Active::Prompt && self.prompt_other == Active::RawView)
    }

    fn draw(&mut self) {
        let raw_view = self.shows_raw_view();
        let screen = &mut self.screen;
        screen.erase();
        if raw_view {
            self.raw_view.draw(screen);
        } else {
            self.table.draw(screen);
        }
        self.prompt_head.draw(screen);
        self.prompt.draw(screen);
        self.status.draw(screen);
        self.status_detail.draw(screen);
        let size = self.screen_size;
        // Width of the search prompt, which the position indicator must not cover.
        let mut prompt_width = 0;
        if let Some(search) = &self.search {
            let prompt = search.isearch.prompt();
            prompt_width = prompt.chars().count() as i32;
            let width = size.x.max(0) as usize;
            let text = format!("{prompt:<width$}");
            let region = Region::new(Point::new(size.y - 1, 0), Point::new(1, size.x));
            region.putstr(screen, Point::ZERO, &text, A_NORMAL);
        }
        if raw_view {
            // Position indicator at the end of the status line.
            let (first, last, len) = self.raw_view.position();
            let text = format!(" {first}-{last}/{len}");
            let width = text.chars().count() as i32;
            if prompt_width + width <= size.x {
                let region = Region::new(
                    Point::new(size.y - 1, (size.x - width).max(0)),
                    Point::new(1, width),
                );
                region.putstr(screen, Point::ZERO, &text, A_DIM);
            }
        }
        if let Some(help) = &self.help {
            help.draw(screen);
        }
    }

    pub fn run(&mut self, ui: &mut dyn Ui) -> i32 {
        self.screen_size = ui.size();
        self.resize();
        self.set_active(if self.config.start_at_prompt {
            Active::Prompt
        } else {
            Active::Table
        });
        self.jq.update(&self.prompt.content(), false);

        let mut redraw = true;
        loop {
            if let Some(key) = ui.next_key() {
                log::debug(&format!("key={key:?}"));
                self.screen_size = ui.size();
                match self.handle_key(key) {
                    Ok(true) => return 0,
                    Ok(false) => {}
                    Err(e) => self.set_status(&e.msg),
                }
                self.jq.update(&self.prompt.content(), false);
                redraw = true;
                continue;
            }

            if self.update_jq_status(false) || redraw {
                self.draw();
                ui.present(&self.screen);
                redraw = false;
                continue;
            }

            ui.idle();
        }
    }
}

/// JSON representation of a key, as used in `expand(...)`.
fn key_json(key: &TableKey) -> Option<String> {
    match key {
        TableKey::Undefined => None,
        TableKey::Int(i) => Some(i.to_string()),
        TableKey::Str(s) => Some(dumps_str(s)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("abc"), "abc");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\"'\"'s'");
    }
}
