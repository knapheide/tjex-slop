//! What a tjex session does, independent of how it is shown: which panel is
//! active, what keys do, which filter to run, and what is remembered per
//! filter.
//!
//! A [`Session`] neither runs filters nor has their output. Its methods
//! change its state and add [`Effect`]s for the frontend to carry out; the
//! frontend reports back with e.g. [`Session::finished`]. This may happen
//! right away (as in the terminal, [`crate::app::Tjex`]) or later (as in the
//! browser version in `web/`, where a Web Worker has the data).

use std::collections::{HashMap, VecDeque};
use std::ops::DerefMut;

use serde::{Deserialize, Serialize};

use crate::bindings::{FunctionInfo, KeyBindings};
use crate::command_history::CommandHistory;
use crate::point::Point;
use crate::raw_view::{RawViewAction, RawViewNav, RawViewState, raw_view_bindings};
use crate::search::{Find, ISearch, SearchAction, search_bindings};
use crate::table_actions::{Rewritten, rewrites_prompt};
use crate::table_nav::{NavResult, TableNav, TableShape, TableState, TableView};
use crate::table_panel::{TableAction, table_bindings};
use crate::text_panel::{PromptAction, PromptEdit, TextEditPanel, inserted_char, prompt_bindings};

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
        &["g", "C-g"],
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    Table,
    Prompt,
    RawView,
}

/// Something the frontend has to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
    Quit,
    /// Append the tjex call to the shell's history.
    AddToHistory,
    /// Show the hotkeys.
    Help,
    /// Show a message in the status line.
    Status {
        message: String,
    },
    /// Run a filter and call [`Session::finished`]. This replaces a run that
    /// is not finished yet. `view` is how its table will probably be shown.
    Run {
        filter: String,
        view: TableView,
        /// Run it even if its output is known.
        force: bool,
    },
    /// Call [`TableNav::set_shape`] (or [`Session::table_shape`]) with the
    /// shape of the table in this view.
    Layout {
        view: TableView,
    },
    /// Apply [`crate::table_actions::rewrite`] and call
    /// [`Session::rewritten`].
    Rewrite {
        action: TableAction,
        prompt: String,
        state: TableState,
    },
    /// Append the selector of the value on this line of the raw view to
    /// `prompt` (see [`crate::raw_view::RawDoc::enter`]) and call
    /// [`Session::set_prompt`].
    EnterLine {
        prompt: String,
        line: usize,
    },
    /// Call [`RawViewNav::scroll_right`].
    ScrollRight,
    /// Copy this text to the clipboard.
    CopyText {
        text: String,
    },
    /// Copy the output of the current filter.
    CopyOutput,
    /// Copy the cell at `cursor` (in data coordinates).
    CopyCell {
        cursor: Point,
    },
    /// Copy the content of the raw view.
    CopyRawView,
    /// Carry out a search step in the table (as shown in `view`) or the raw
    /// view, with [`crate::json_table::Table::search`] or
    /// [`crate::raw_view::RawDoc::search`], and call [`Session::search_found`].
    Search {
        id: u64,
        panel: Panel,
        #[serde(flatten)]
        find: Find,
        view: TableView,
    },
}

/// Where the cursor was when a search started, to go back there if it is
/// cancelled.
#[derive(Clone, Copy, Debug)]
enum SearchOrigin {
    Table(TableState),
    RawView(RawViewState),
}

/// A running search in the table or the raw view.
struct ActiveSearch {
    isearch: ISearch,
    panel: Panel,
    origin: SearchOrigin,
    /// The step that the frontend is carrying out.
    pending: Option<Find>,
}

/// Outcome of running a filter.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Finished {
    pub filter: String,
    /// Shown in the status line: an error, `null`, or nothing.
    pub message: String,
    /// The shape of the output as a table, if it is one.
    pub table: Option<TableShape>,
    /// The number of lines of the output in the raw view, if there is one.
    pub lines: Option<usize>,
}

/// The state of a session. `T` and `R` are the panels of the frontend, or
/// just `Box`es of what navigates them.
pub struct Session<T, R> {
    pub table: T,
    pub raw_view: R,
    pub prompt: TextEditPanel,
    /// Filters submitted with `⏎` in the prompt, browsed with `↑`/`↓`.
    command_history: CommandHistory<PromptEdit>,
    active: Panel,
    /// What the main area shows, and so what `toggle_active` switches to from
    /// the prompt: the table or the raw view.
    main: Panel,
    /// The filter that was run last.
    command: Option<String>,
    /// It is not finished yet.
    running: bool,
    /// What the last finished filter has to show.
    has_table: bool,
    has_lines: bool,
    /// What to do from the prompt once the filter is finished.
    then_leave_prompt: bool,
    then_show_raw_view: bool,
    /// The filter whose output is shown as a table, and whether there is one
    /// yet.
    table_command: String,
    shows_table: bool,
    table_history: HashMap<String, TableState>,
    /// The filter whose output is shown in the raw view.
    raw_view_command: String,
    shows_lines: bool,
    raw_view_history: HashMap<String, RawViewState>,
    bindings: KeyBindings<GlobalAction>,
    prompt_bindings: KeyBindings<PromptAction>,
    table_bindings: KeyBindings<TableAction>,
    raw_view_bindings: KeyBindings<RawViewAction>,
    search_bindings: KeyBindings<SearchAction>,
    search: Option<ActiveSearch>,
    /// The search string of the last search, for searching again.
    last_search: String,
    /// Identifies the latest [`Effect::Search`].
    search_id: u64,
    /// Keys pressed while a search step is pending, with their text.
    search_queue: VecDeque<(String, Option<String>)>,
}

type Effects = Vec<Effect>;

impl<T: DerefMut<Target = TableNav>, R: DerefMut<Target = RawViewNav>> Session<T, R> {
    pub fn new(command: &str, table: T, raw_view: R) -> Self {
        let mut session = Session {
            table,
            raw_view,
            prompt: TextEditPanel::new(command),
            command_history: CommandHistory::default(),
            active: Panel::Table,
            main: Panel::Table,
            command: None,
            running: false,
            has_table: false,
            has_lines: false,
            then_leave_prompt: false,
            then_show_raw_view: false,
            table_command: command.to_string(),
            shows_table: false,
            table_history: HashMap::new(),
            raw_view_command: command.to_string(),
            shows_lines: false,
            raw_view_history: HashMap::new(),
            bindings: global_bindings(),
            prompt_bindings: prompt_bindings(),
            table_bindings: table_bindings(),
            raw_view_bindings: raw_view_bindings(),
            search_bindings: search_bindings(),
            search: None,
            last_search: String::new(),
            search_id: 0,
            search_queue: VecDeque::new(),
        };
        session.set_active(Panel::Table);
        session
    }

    /// Bind `key` in `panel` (as named in the config file) to a function.
    pub fn bind(&mut self, panel: &str, key: &str, function: &str) -> Result<(), String> {
        match panel {
            "global" => self.bindings.bind(key, function),
            "prompt" => self.prompt_bindings.bind(key, function),
            "table" => self.table_bindings.bind(key, function),
            "raw_view" => self.raw_view_bindings.bind(key, function),
            "search" => self.search_bindings.bind(key, function),
            _ => Err(format!("Unknown panel {panel:?}")),
        }
    }

    /// The active panel's functions and the global ones.
    pub fn functions(&self) -> (Vec<FunctionInfo>, Vec<FunctionInfo>) {
        let panel = match self.active {
            Panel::Table => self.table_bindings.info(),
            Panel::Prompt => self.prompt_bindings.info(),
            Panel::RawView => self.raw_view_bindings.info(),
        };
        (panel, self.bindings.info())
    }

    /// The functions while searching.
    pub fn search_functions(&self) -> Vec<FunctionInfo> {
        self.search_bindings.info()
    }

    /// The function that `key` is bound to globally.
    pub fn global_action(&self, key: &str) -> Option<GlobalAction> {
        self.bindings.get(key)
    }

    pub fn active(&self) -> Panel {
        self.active
    }

    /// Make a panel active, and show it.
    pub fn set_active(&mut self, active: Panel) {
        self.active = active;
        if active != Panel::Prompt {
            self.main = active;
        }
        self.table.active = active == Panel::Table;
        self.prompt.active = active == Panel::Prompt;
        self.raw_view.active = active == Panel::RawView;
    }

    /// Whether the raw view is shown in place of the table.
    pub fn shows_raw_view(&self) -> bool {
        self.main == Panel::RawView
    }

    /// Whether some output was shown in the raw view yet.
    pub fn has_output(&self) -> bool {
        self.shows_lines
    }

    // ------------------------------------------------------ running filters

    /// How to show the table of `filter`.
    pub fn view_for(&self, filter: &str) -> TableView {
        let transposed = if filter == self.table_command {
            self.table.transposed()
        } else {
            (self.table_history.get(filter)).is_some_and(|s| s.transposed)
        };
        TableView {
            transposed,
            ..self.table.view()
        }
    }

    /// Run the prompt's filter unless it already was the last one (or if
    /// `force`d).
    pub fn update(&mut self, force: bool, effects: &mut Effects) {
        let filter = self.prompt.content();
        if !force && self.command.as_ref() == Some(&filter) {
            return;
        }
        effects.push(Effect::Run {
            view: self.view_for(&filter),
            filter: filter.clone(),
            force,
        });
        self.command = Some(filter);
        self.running = true;
    }

    /// Whether something waits for the current filter to finish.
    pub fn is_waiting(&self) -> bool {
        self.then_leave_prompt || self.then_show_raw_view
    }

    /// Don't wait any longer for the current filter.
    pub fn stop_waiting(&mut self) {
        self.then_leave_prompt = false;
        self.then_show_raw_view = false;
    }

    /// Take over the outcome of a filter. If it is not the last one that was
    /// started, only its output is shown for now.
    pub fn finished(&mut self, finished: Finished, effects: &mut Effects) {
        let Finished {
            filter,
            message,
            table,
            lines,
        } = finished;
        let current = self.command.as_ref() == Some(&filter);
        if table.is_some() || lines.is_some() {
            // The match is in the previous output; what was typed meanwhile
            // was meant for the search.
            self.search_queue.clear();
            self.end_search(false);
        }
        if current {
            self.running = false;
            self.has_table = table.is_some();
            self.has_lines = lines.is_some();
            effects.push(Effect::Status { message });
        }
        if let Some(lines) = lines {
            let previous = std::mem::replace(&mut self.raw_view_command, filter.clone());
            (self.raw_view_history).insert(previous, self.raw_view.state());
            let state = self.raw_view_history.get(&filter).copied();
            self.raw_view.begin(lines, state.unwrap_or_default());
            self.shows_lines = true;
        }
        if let Some(shape) = table {
            let previous = std::mem::replace(&mut self.table_command, filter.clone());
            (self.table_history).insert(previous, self.table.state());
            let state = self.table_history.get(&filter).copied();
            self.table.begin(state);
            self.shows_table = true;
            self.table_shape(&shape, effects);
        }
        if current {
            if self.then_show_raw_view {
                self.show_raw_view();
            }
            if self.then_leave_prompt {
                self.leave_prompt();
            }
            self.stop_waiting();
        }
    }

    /// Lay out the table, or ask for its shape again if the view has changed
    /// in the meantime.
    pub fn table_shape(&mut self, shape: &TableShape, effects: &mut Effects) {
        if !self.table.set_shape(shape) {
            let view = self.table.view();
            effects.push(Effect::Layout { view });
        }
    }

    // ----------------------------------------------------------- the prompt

    /// Replace the prompt, recording the change in its history.
    pub fn set_prompt(&mut self, prompt: &str, effects: &mut Effects) {
        self.prompt.set_content(prompt);
        self.update(false, effects);
    }

    /// Take over the prompt that a table action resulted in.
    pub fn rewritten(&mut self, rewritten: Rewritten, effects: &mut Effects) {
        if let Some(state) = rewritten.state {
            (self.table_history).insert(rewritten.prompt.clone(), state);
        }
        self.set_prompt(&rewritten.prompt, effects);
    }

    // -------------------------------------------------------------- actions

    /// From the prompt to the table or raw view, if the last filter has
    /// something to show there.
    fn leave_prompt(&mut self) {
        let available = if self.shows_raw_view() {
            self.has_lines
        } else {
            self.has_table
        };
        if self.active == Panel::Prompt && available {
            self.set_active(self.main);
        }
    }

    /// Show the raw view in place of the table; the prompt keeps the focus.
    fn show_raw_view(&mut self) {
        if self.active == Panel::Prompt {
            if self.has_lines {
                self.main = Panel::RawView;
            }
        } else if self.shows_lines {
            self.set_active(Panel::RawView);
        }
    }

    fn do_global(&mut self, action: GlobalAction, effects: &mut Effects) {
        match action {
            GlobalAction::Quit => effects.push(Effect::Quit),
            GlobalAction::AddToHistory => effects.push(Effect::AddToHistory),
            GlobalAction::Help => effects.push(Effect::Help),
            GlobalAction::Undo => self.prompt.undo(),
            GlobalAction::Redo => self.prompt.redo(),
            GlobalAction::Reload => self.update(true, effects),
            GlobalAction::ToggleActive => {
                if self.active != Panel::Prompt {
                    self.set_active(Panel::Prompt);
                } else if self.running {
                    self.then_leave_prompt = true;
                } else {
                    self.leave_prompt();
                }
            }
            GlobalAction::ToggleRawView => {
                if self.shows_raw_view() {
                    self.main = Panel::Table;
                    if self.active == Panel::RawView {
                        self.set_active(Panel::Table);
                    }
                } else if self.active == Panel::Prompt && self.running {
                    self.then_show_raw_view = true;
                } else {
                    self.show_raw_view();
                }
            }
        }
    }

    fn do_prompt(&mut self, action: PromptAction, effects: &mut Effects) {
        match action {
            PromptAction::Copy => {
                let text = self.prompt.content();
                effects.push(Effect::CopyText { text });
            }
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
    }

    fn do_table(&mut self, action: TableAction, effects: &mut Effects) {
        match self.table.do_action(action) {
            NavResult::Done => {}
            NavResult::Layout => {
                let view = self.table.view();
                if self.shows_table {
                    effects.push(Effect::Layout { view });
                } else {
                    let empty = TableShape {
                        view,
                        ..TableShape::default()
                    };
                    self.table.set_shape(&empty);
                }
            }
            NavResult::Unhandled
                if matches!(
                    action,
                    TableAction::SearchForward | TableAction::SearchBackward
                ) =>
            {
                self.start_search(action == TableAction::SearchForward);
            }
            NavResult::Unhandled => effects.push(match action {
                TableAction::CopyContent => Effect::CopyOutput,
                TableAction::CopyCellContent => Effect::CopyCell {
                    cursor: self.table.data_cursor(),
                },
                action if rewrites_prompt(action) => Effect::Rewrite {
                    action,
                    prompt: self.prompt.content(),
                    state: self.table.state(),
                },
                _ => unreachable!("handled by TableNav::do_action"),
            }),
        }
    }

    fn do_raw_view(&mut self, action: RawViewAction, effects: &mut Effects) {
        if self.raw_view.do_action(action) {
            return;
        }
        if let RawViewAction::SearchForward | RawViewAction::SearchBackward = action {
            return self.start_search(action == RawViewAction::SearchForward);
        }
        effects.push(match action {
            RawViewAction::Right => Effect::ScrollRight,
            RawViewAction::CopyContent => Effect::CopyRawView,
            RawViewAction::Enter => Effect::EnterLine {
                prompt: self.prompt.content(),
                line: self.raw_view.cursor.max(0) as usize,
            },
            _ => unreachable!("handled by RawViewNav::do_action"),
        });
    }

    /// Start the recenter cycles over.
    pub fn reset_recenter(&mut self) {
        self.table.reset_recenter();
        self.raw_view.reset_recenter();
    }

    /// Whether `key` is bound to a recenter action in the active panel. Any
    /// other key starts the recenter cycles over.
    fn is_recenter_key(&self, key: &str) -> bool {
        match self.active {
            Panel::Table => matches!(
                self.table_bindings.get(key),
                Some(TableAction::Recenter | TableAction::RecenterHorizontal)
            ),
            Panel::RawView => self.raw_view_bindings.get(key) == Some(RawViewAction::Recenter),
            Panel::Prompt => false,
        }
    }

    /// Handle a key press: first with the active panel's bindings, then with
    /// the global ones. `text` is the character that the keyboard layout
    /// produced, if the frontend knows it: the prompt inserts it when `key`
    /// is not bound (e.g. `M-5` on a layout where Option+5 types `[`).
    ///
    /// Returns `false` if the key does nothing.
    pub fn key(&mut self, key: &str, text: Option<&str>, effects: &mut Effects) -> bool {
        if let Some(search) = &self.search {
            if search.pending.is_some() {
                // Handled once the frontend has carried out the step.
                (self.search_queue).push_back((key.to_string(), text.map(str::to_string)));
                return true;
            }
            // Search jumps move the cursor: start the recenter cycles over.
            self.reset_recenter();
            if self.search_key(key, effects) {
                return true;
            }
        }
        if !self.is_recenter_key(key) {
            self.reset_recenter();
        }
        let handled = self.panel_key(key, effects)
            || match self.bindings.get(key) {
                Some(action) => {
                    self.do_global(action, effects);
                    true
                }
                None => match text.and_then(inserted_char) {
                    Some(c) if self.active == Panel::Prompt => {
                        self.prompt.insert_char(c);
                        true
                    }
                    _ => false,
                },
            };
        self.update(false, effects);
        handled
    }

    /// Let the active panel handle a key press.
    fn panel_key(&mut self, key: &str, effects: &mut Effects) -> bool {
        match self.active {
            Panel::RawView => match self.raw_view_bindings.get(key) {
                Some(action) => self.do_raw_view(action, effects),
                None => return false,
            },
            Panel::Table => {
                let action = self.table_bindings.get(key);
                if let Some(action) = action {
                    self.do_table(action, effects);
                }
                if !self.table.free_scroll {
                    self.table.clamp_cursor();
                }
                return action.is_some();
            }
            Panel::Prompt => match self.prompt_bindings.get(key) {
                Some(action) => self.do_prompt(action, effects),
                None => match inserted_char(key) {
                    Some(c) => self.prompt.insert_char(c),
                    None => return false,
                },
            },
        }
        true
    }

    /// Run a function by its name in `panel` (as in the config file), as if
    /// one of its keys had been pressed there. The panel becomes active;
    /// nothing happens if it has nothing to show.
    pub fn call(&mut self, panel: &str, name: &str, effects: &mut Effects) {
        self.stop_search();
        let recenter = name.starts_with("recenter");
        if !recenter {
            self.reset_recenter();
        }
        match panel {
            "global" => {
                if let Some(action) = self.bindings.find(name) {
                    self.do_global(action, effects);
                }
            }
            "prompt" => {
                if let Some(action) = self.prompt_bindings.find(name) {
                    self.set_active(Panel::Prompt);
                    self.do_prompt(action, effects);
                }
            }
            "table" if self.shows_table => {
                if let Some(action) = self.table_bindings.find(name) {
                    self.set_active(Panel::Table);
                    self.do_table(action, effects);
                }
            }
            "raw_view" if self.shows_lines => {
                if let Some(action) = self.raw_view_bindings.find(name) {
                    self.set_active(Panel::RawView);
                    self.do_raw_view(action, effects);
                }
            }
            _ => {}
        }
        self.update(false, effects);
    }
}

/// Searching (see [`crate::search`]): the session keeps the steps, the
/// frontend finds the matches in the data.
impl<T: DerefMut<Target = TableNav>, R: DerefMut<Target = RawViewNav>> Session<T, R> {
    /// The search prompt for the status line, while searching.
    pub fn search_prompt(&self) -> Option<String> {
        self.search.as_ref().map(|s| s.isearch.prompt())
    }

    fn start_search(&mut self, forward: bool) {
        let (origin, from) = match self.active {
            Panel::RawView => (
                SearchOrigin::RawView(self.raw_view.state()),
                self.raw_view.search_origin(forward),
            ),
            _ => (SearchOrigin::Table(self.table.state()), self.table.cursor),
        };
        self.search = Some(ActiveSearch {
            isearch: ISearch::new(from, forward),
            panel: self.active,
            origin,
            pending: None,
        });
    }

    /// End the search, if any, leaving the cursor where it is.
    pub fn stop_search(&mut self) {
        self.end_search(false);
    }

    /// End the search, if any. With `restore`, go back to where it started.
    fn end_search(&mut self, restore: bool) {
        let Some(search) = self.search.take() else {
            return;
        };
        // An answer to a pending step is outdated now.
        self.search_id += 1;
        if !search.isearch.query().is_empty() {
            self.last_search = search.isearch.query().to_string();
        }
        self.table.show_search_match(None);
        self.raw_view.show_search_match(None);
        if restore {
            match search.origin {
                SearchOrigin::Table(state) => self.table.restore(state),
                SearchOrigin::RawView(state) => self.raw_view.restore(state),
            }
        }
    }

    /// Ask the frontend to carry out a search step.
    fn find(&mut self, find: Find, effects: &mut Effects) {
        let Some(search) = &mut self.search else {
            return;
        };
        self.search_id += 1;
        search.pending = Some(find.clone());
        effects.push(Effect::Search {
            id: self.search_id,
            panel: search.panel,
            find,
            view: self.table.view(),
        });
    }

    /// Move the cursor to the current match, and highlight it.
    fn show_search_match(&mut self) {
        let Some(search) = &self.search else {
            return;
        };
        let current = search.isearch.current();
        match search.panel {
            Panel::RawView => self.raw_view.show_search_match(current),
            _ => self.table.show_search_match(current.map(|(p, _)| p)),
        }
    }

    /// Handle a key press while searching. Returns `false` if the key ends
    /// the search and is to be handled as usual.
    fn search_key(&mut self, key: &str, effects: &mut Effects) -> bool {
        if key == "KEY_RESIZE" {
            return false;
        }
        let action = self.search_bindings.get(key);
        let Some(search) = &mut self.search else {
            return false;
        };
        let isearch = &mut search.isearch;
        match action {
            Some(SearchAction::Next | SearchAction::Prev) => {
                let forward = action == Some(SearchAction::Next);
                if let Some(find) = isearch.repeat(forward, &self.last_search) {
                    self.find(find, effects);
                }
            }
            Some(SearchAction::DeleteChar) => {
                isearch.delete_char();
                self.show_search_match();
            }
            Some(SearchAction::Accept) => self.end_search(false),
            Some(SearchAction::Cancel) => {
                if isearch.remove_failing() {
                    self.show_search_match();
                } else {
                    self.end_search(true);
                }
            }
            None => match inserted_char(key) {
                Some(c) => {
                    let find = isearch.type_char(c);
                    self.find(find, effects);
                }
                None => {
                    // Any other key ends the search and does what it usually does.
                    self.end_search(false);
                    return false;
                }
            },
        }
        true
    }

    /// Take over the outcome of the search step `id`: the match at `at`, if
    /// any. Then handle the keys that were pressed in the meantime.
    pub fn search_found(&mut self, id: u64, at: Option<Point>, effects: &mut Effects) {
        if id != self.search_id {
            return;
        }
        let Some(search) = &mut self.search else {
            return;
        };
        let Some(find) = search.pending.take() else {
            return;
        };
        search.isearch.found(find, at);
        self.show_search_match();
        while !self.search.as_ref().is_some_and(|s| s.pending.is_some()) {
            let Some((key, text)) = self.search_queue.pop_front() else {
                break;
            };
            self.key(&key, text.as_deref(), effects);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestSession = Session<Box<TableNav>, Box<RawViewNav>>;

    fn session() -> TestSession {
        let mut s = Session::new(
            "",
            Box::new(TableNav::new(50)),
            Box::new(RawViewNav::default()),
        );
        s.table.size = Point::new(10, 80);
        s.raw_view.set_size(Point::new(10, 80));
        s
    }

    fn keys(s: &mut TestSession, keys: &[&str]) -> Effects {
        let mut effects = Vec::new();
        for key in keys {
            s.key(crate::keys::resolve_alias(key), None, &mut effects);
        }
        effects
    }

    /// Finish `filter` with a 5 x 3 table.
    fn finish(s: &mut TestSession, filter: &str) -> Effects {
        let mut effects = Vec::new();
        let view = s.view_for(filter);
        let cols = if view.transposed { 5 } else { 3 };
        let table = TableShape {
            view,
            rows: 8 - cols,
            widths: vec![6; cols + 1],
        };
        let finished = Finished {
            filter: filter.to_string(),
            table: Some(table),
            lines: Some(20),
            ..Finished::default()
        };
        s.finished(finished, &mut effects);
        effects
    }

    fn fail(s: &mut TestSession, filter: &str, lines: Option<usize>) {
        let finished = Finished {
            filter: filter.to_string(),
            message: "message".to_string(),
            table: None,
            lines,
        };
        s.finished(finished, &mut Vec::new());
    }

    fn runs(effects: &Effects) -> Vec<&str> {
        (effects.iter())
            .filter_map(|e| match e {
                Effect::Run { filter, .. } => Some(filter.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn runs_changed_filters() {
        let mut s = session();
        assert_eq!(runs(&keys(&mut s, &["M-o"])), [""]);
        assert_eq!(runs(&keys(&mut s, &[".", "a", "C-a"])), [".", ".a"]);
        // Return only adds to the command history; C-g re-runs.
        assert!(runs(&keys(&mut s, &["\n"])).is_empty());
        assert_eq!(runs(&keys(&mut s, &["C-g"])), [".a"]);
    }

    #[test]
    fn command_history() {
        let mut s = session();
        keys(
            &mut s,
            &["M-o", ".", "a", "\n", "C-a", "C-k", ".", "b", "\n"],
        );
        // Up right after submitting skips the identical newest entry, and runs the filter.
        assert_eq!(runs(&keys(&mut s, &["KEY_UP"])), [".a"]);
        assert_eq!(s.prompt.content(), ".a");
        // Each entry has its own undo history: undo stays within ".a".
        keys(&mut s, &["x", "C-_"]);
        assert_eq!(s.prompt.content(), ".a");
        keys(&mut s, &["KEY_DOWN"]);
        assert_eq!(s.prompt.content(), ".b");
    }

    #[test]
    fn leaving_the_prompt_waits_for_the_filter() {
        let mut s = session();
        keys(&mut s, &["M-o", ".", "M-o"]);
        assert!(s.is_waiting() && s.active() == Panel::Prompt);
        finish(&mut s, "");
        assert!(s.is_waiting(), "an outdated filter");
        finish(&mut s, ".");
        assert!(!s.is_waiting() && s.active() == Panel::Table);

        // There is nothing to go to after an error.
        keys(&mut s, &["M-o", "x", "M-o"]);
        fail(&mut s, ".x", None);
        assert!(!s.is_waiting() && s.active() == Panel::Prompt);
        keys(&mut s, &["M-o"]);
        assert_eq!(s.active(), Panel::Prompt);

        // Null can only be seen in the raw view.
        fail(&mut s, ".x", Some(1));
        keys(&mut s, &["M-o"]);
        assert_eq!(s.active(), Panel::Prompt);
        keys(&mut s, &["\t", "M-o"]);
        assert_eq!(s.active(), Panel::RawView);
    }

    #[test]
    fn toggling_the_raw_view() {
        let mut s = session();
        keys(&mut s, &["\t"]);
        assert!(!s.shows_raw_view(), "there is no output yet");
        keys(&mut s, &["M-o", "\t"]);
        assert!(s.is_waiting());
        finish(&mut s, "");
        assert!(s.shows_raw_view() && s.active() == Panel::Prompt);
        keys(&mut s, &["M-o", "\t"]);
        assert!(!s.shows_raw_view() && s.active() == Panel::Table);
    }

    #[test]
    fn remembers_the_table_state_per_filter() {
        let mut s = session();
        finish(&mut s, "");
        assert_eq!(
            keys(&mut s, &["KEY_DOWN", "KEY_RIGHT", "t"])[1..],
            [Effect::Layout {
                view: s.table.view()
            }]
        );
        assert_eq!(s.table.cursor, Point::new(1, 1));
        let mut effects = Vec::new();
        s.set_prompt(".b", &mut effects);
        finish(&mut s, ".b");
        assert_eq!(s.table.cursor, Point::ZERO);
        assert!(!s.table.transposed());
        let effects = keys(&mut s, &["ESC"]);
        assert!(matches!(&effects[..], [Effect::Run { view, .. }] if view.transposed));
        finish(&mut s, "");
        assert_eq!(s.table.cursor, Point::new(1, 1));
        assert!(s.table.transposed() && !s.table.awaits_shape());
    }

    #[test]
    fn asks_again_if_the_view_changed_while_running() {
        let mut s = session();
        finish(&mut s, "");
        keys(&mut s, &["g"]);
        let shape = TableShape {
            view: s.table.view(),
            rows: 5,
            widths: vec![6; 4],
        };
        keys(&mut s, &["t"]);
        let mut effects = Vec::new();
        s.table_shape(&shape, &mut effects);
        let view = s.table.view();
        assert!(view.transposed);
        assert_eq!(effects, [Effect::Layout { view }]);
    }

    #[test]
    fn view_settings_without_a_table() {
        let mut s = session();
        assert_eq!(runs(&keys(&mut s, &["l", "t"])), [""]);
        assert!(!s.table.awaits_shape());
        finish(&mut s, "");
        assert_eq!(s.table.max_cell_width(), None);
        assert!(s.table.transposed() && !s.table.awaits_shape());
    }

    #[test]
    fn rewriting_remembers_the_cursor() {
        let mut s = session();
        finish(&mut s, "");
        let effects = keys(&mut s, &["KEY_DOWN", "k"]);
        let Some(Effect::Rewrite { state, .. }) = effects.last() else {
            panic!("{effects:?}");
        };
        let rewritten = Rewritten {
            prompt: "x".to_string(),
            state: Some(*state),
        };
        s.rewritten(rewritten, &mut Vec::new());
        finish(&mut s, "x");
        assert_eq!(s.table.cursor, Point::new(1, 0));
    }

    #[test]
    fn unbound_keys() {
        let mut s = session();
        let mut effects = Vec::new();
        assert!(!s.key("KEY_F(5)", None, &mut effects));
        assert!(!s.key("M-5", Some("["), &mut effects));
        keys(&mut s, &["M-o"]);
        assert!(s.key("M-5", Some("["), &mut effects));
        assert!(!s.key("KEY_F(5)", None, &mut effects));
        assert_eq!(s.prompt.content(), "[");
        assert_eq!(
            keys(&mut s, &["M-w"]),
            [Effect::CopyText {
                text: "[".to_string()
            }]
        );
    }

    /// The raw view of `finish`: 20 lines, `[`, 18 strings and `]`.
    fn doc() -> crate::raw_view::RawDoc {
        let strings: Vec<String> = (0..18).map(|i| format!("\"s{i}\"")).collect();
        let value = serde_json::from_str(&format!("[{}]", strings.join(","))).unwrap();
        crate::raw_view::RawDoc::new(value)
    }

    /// Carry out the search steps among `effects`, as a frontend does.
    fn answer(s: &mut TestSession, effects: Effects) -> Effects {
        let doc = doc();
        let mut more = Vec::new();
        for effect in effects {
            if let Effect::Search { id, find, .. } = effect {
                let matcher = crate::search::Matcher::new(&find.query);
                let at = doc.search(&matcher, find.from, find.forward);
                s.search_found(id, at, &mut more);
            }
        }
        more
    }

    fn raw_view_session() -> TestSession {
        let mut s = session();
        finish(&mut s, "");
        keys(&mut s, &["\t"]);
        assert_eq!(s.active(), Panel::RawView);
        s
    }

    #[test]
    fn search_steps_wait_for_their_answers() {
        let mut s = raw_view_session();
        // The browser answers later: keys pressed meanwhile wait.
        let effects = keys(&mut s, &["C-s", "1", "5"]);
        assert_eq!(effects.len(), 1);
        let effects = answer(&mut s, effects);
        assert_eq!(s.raw_view.cursor, 2, "s1 is on line 2");
        assert_eq!(effects.len(), 1, "then the queued 5");
        assert!(answer(&mut s, effects).is_empty());
        assert_eq!(s.raw_view.cursor, 16);
        assert_eq!(s.search_prompt().unwrap(), "I-search: 15");
        assert_eq!(s.raw_view.search_match, Some((Point::new(16, 4), 2)));
        // Enter ends the search with the cursor at the match.
        keys(&mut s, &["\n"]);
        assert_eq!(s.search_prompt(), None);
        assert_eq!((s.raw_view.cursor, s.raw_view.search_match), (16, None));
        // C-s C-s searches for the same again, from the cursor.
        let effects = keys(&mut s, &["KEY_UP", "C-s", "C-s"]);
        answer(&mut s, effects);
        assert_eq!(s.raw_view.cursor, 16);
    }

    #[test]
    fn cancelling_a_search_goes_back() {
        let mut s = raw_view_session();
        let effects = keys(&mut s, &["KEY_DOWN", "C-s", "9"]);
        answer(&mut s, effects);
        assert_eq!(s.raw_view.cursor, 10);
        keys(&mut s, &["C-g"]);
        assert_eq!((s.raw_view.cursor, s.search_prompt()), (1, None));
        // Other keys end the search and do what they usually do.
        let effects = keys(&mut s, &["C-s", "9"]);
        answer(&mut s, effects);
        keys(&mut s, &["KEY_DOWN"]);
        assert_eq!((s.raw_view.cursor, s.search_prompt()), (11, None));
    }

    #[test]
    fn new_output_ends_a_search() {
        let mut s = raw_view_session();
        let effects = keys(&mut s, &["C-s", "9", "a"]);
        finish(&mut s, "");
        assert_eq!(s.search_prompt(), None);
        // The outdated answer and the keys typed for the search are dropped.
        assert!(answer(&mut s, effects).is_empty());
        assert_eq!((s.raw_view.cursor, s.raw_view.search_match), (0, None));
        assert!(
            !s.table.highlight_cross,
            "`a`, `h` etc. didn't go to the table"
        );
    }

    #[test]
    fn every_function_can_be_called() {
        for (panel, functions) in crate::app::default_bindings_info() {
            if panel == "help" {
                continue;
            }
            for f in functions {
                let mut s = session();
                finish(&mut s, "");
                s.call(panel, f.name, &mut Vec::new());
            }
        }
    }
}
