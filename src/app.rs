//! The terminal application: draws a [`Session`] and carries out its effects.

use std::path::PathBuf;
use std::process::Command;

use crate::bindings::{FunctionInfo, KeyBindings};
use crate::config::{Config, make_bindings_table};
use crate::error::{Result, TjexError};
use crate::help::{HelpAction, HelpOverlay, available_bindings, display_key, help_bindings};
use crate::jq::{Jq, JqResult, PENDING_MESSAGE, append_selector, keys_to_selector};
use crate::json::{copy_text, dumps};
use crate::live_input::LiveInput;
use crate::log;
use crate::point::Point;
use crate::raw_view::{RawViewPanel, raw_view_bindings};
use crate::screen::{A_DIM, A_NORMAL, Region, Screen};
use crate::search::{Matcher, search_bindings};
use crate::session::{Effect, Finished, GlobalAction, Panel, Session, global_bindings};
use crate::table_actions::rewrite;
use crate::table_panel::{TablePanel, table_bindings};
use crate::text_panel::{TextPanel, prompt_bindings};

/// Something that can display the screen and deliver key presses.
pub trait Ui {
    /// The next key press, if one is available right now.
    fn next_key(&mut self) -> Option<String>;
    /// Wait a little while for something to happen.
    fn idle(&mut self);
    fn size(&mut self) -> Point;
    fn present(&mut self, screen: &Screen);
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

pub struct Tjex {
    config: Config,
    /// Command line arguments, used to reconstruct the tjex call for the shell history.
    pub argv: Vec<String>,
    session: Session<TablePanel, RawViewPanel>,
    screen: Screen,
    screen_size: Point,
    prompt_head: TextPanel,
    status: TextPanel,
    status_detail: TextPanel,
    status_detail_height: i32,
    jq: Jq,
    /// Message of the last finished jq run.
    jq_message: String,
    live: Option<LiveInput>,
    /// Status of `live` in the status line.
    live_status: Option<String>,
    help_bindings: KeyBindings<HelpAction>,
    /// The help overlay, while it is open.
    help: Option<HelpOverlay>,
    quit: bool,
}

impl Tjex {
    pub fn new(config: Config, files: Vec<PathBuf>, command: &str, slurp: bool) -> Result<Self> {
        let mut table = TablePanel::new(config.max_cell_width);
        table.highlight_background = config.highlight_background;
        table.search_background = config.search_background;
        let mut raw_view = RawViewPanel::default();
        raw_view.search_background = Some(config.search_background);
        let mut tjex = Tjex {
            jq: Jq::new(
                files,
                slurp,
                config.jq_command.clone(),
                config.float_precision,
            ),
            session: Session::new(command, table, raw_view),
            config,
            argv: Vec::new(),
            screen: Screen::default(),
            screen_size: Point::ZERO,
            prompt_head: TextPanel::new("> ", false),
            status: TextPanel::new("", false),
            status_detail: TextPanel {
                attr: A_DIM,
                ..TextPanel::new("", true)
            },
            status_detail_height: 0,
            jq_message: String::new(),
            live: None,
            live_status: None,
            help_bindings: help_bindings(),
            help: None,
            quit: false,
        };
        tjex.apply_config_bindings()?;
        Ok(tjex)
    }

    /// Set how the tjex builtins are made available to jq filters.
    pub fn set_jq_prelude(&mut self, prelude: crate::jq::Prelude) {
        self.jq.set_prelude(prelude);
    }

    /// Set the file with the user's own jq functions (see [`Jq::set_functions`]).
    pub fn set_jq_functions(&mut self, path: PathBuf) {
        self.jq.set_functions(path);
    }

    /// Update the output while this input grows. Its file has to be the only
    /// input file.
    pub fn set_live_input(&mut self, live: LiveInput) {
        self.jq.set_live_input(live.clone());
        self.live = Some(live);
    }

    fn apply_config_bindings(&mut self) -> Result<()> {
        for (panel, keys) in &self.config.bindings {
            for (key, function) in keys {
                let result = match panel.as_str() {
                    "help" => self.help_bindings.bind(key, function),
                    panel => self.session.bind(panel, key, function),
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
        self.session.table.resize(main);
        self.session.raw_view.resize(main);
        self.prompt_head
            .resize(screen.sub(Point::new(size.y - 2, 0), Point::new(1, 2)));
        self.session
            .prompt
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
        let refreshing = self.jq.is_refreshing();
        if refreshing && self.session.is_searching() {
            // New output would end the search: leave it for later.
            return false;
        }
        let Some(JqResult {
            message,
            table,
            doc,
        }) = self.jq.status(block)
        else {
            return false;
        };
        if message == PENDING_MESSAGE {
            if refreshing {
                return false;
            }
            // If result is pending, don't clear previous error message
            let changed = self.status.content != message;
            self.status.content = message;
            return changed;
        }
        let filter = self.jq.command.clone().unwrap_or_default();
        let shape = table.map(|mut table| {
            let view = self.session.view_for(&filter);
            table.set_view(view);
            let shape = table.shape(view);
            self.session.table.table = table;
            shape
        });
        let lines = doc.as_ref().map(|doc| doc.len());
        if doc.is_some() {
            self.session.raw_view.doc = doc;
        }
        // A refresh that has nothing new to say doesn't replace messages
        // like "Copied.".
        let silent = refreshing && message == self.jq_message;
        self.jq_message.clone_from(&message);
        let finished = Finished {
            filter,
            message,
            table: shape,
            lines,
        };
        let mut effects = Vec::new();
        self.session.finished(finished, &mut effects);
        if silent {
            effects.retain(|e| !matches!(e, Effect::Status { .. }));
        }
        self.carry_out(effects);
        true
    }

    /// Follow the live input, if any. Returns true if a redraw is necessary.
    fn update_live(&mut self) -> bool {
        let Some(live) = &self.live else {
            return false;
        };
        let status = live.status();
        if !self.session.is_searching() {
            self.jq.refresh();
        }
        let changed = self.live_status != status;
        self.live_status = status;
        changed
    }

    fn append_history(&self) -> String {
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
        cmd.push(self.session.prompt.content());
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
            Ok(output) if output.status.success() => "Added to atuin history.".to_string(),
            Ok(output) => String::from_utf8_lossy(&output.stderr).into_owned(),
            Err(e) => e.to_string(),
        }
    }

    fn copy(&mut self, text: &str) -> Result<()> {
        self.config.do_copy(text)?;
        self.set_status("Copied.");
        Ok(())
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            if let Err(e) = self.do_effect(effect) {
                self.set_status(&e.msg);
            }
        }
    }

    fn do_effect(&mut self, effect: Effect) -> Result<()> {
        let mut effects = Vec::new();
        match effect {
            Effect::Quit => self.quit = true,
            Effect::AddToHistory => {
                let message = self.append_history();
                self.set_status(&message);
            }
            Effect::Help => self.open_help(),
            Effect::Status { message } => self.set_status(&message),
            Effect::Run { filter, force, .. } => self.jq.update(&filter, force),
            Effect::Layout { .. } => {
                self.session.table.layout();
                self.session.table.clamp_cursor();
            }
            Effect::Rewrite {
                action,
                prompt,
                state,
            } => {
                let rewritten = rewrite(&self.session.table.table, action, &prompt, state)?;
                self.session.rewritten(rewritten, &mut effects);
            }
            Effect::EnterLine { prompt, line } => {
                let doc = self.session.raw_view.doc.as_ref();
                if let Some(prompt) = doc.and_then(|doc| doc.enter(&prompt, line)) {
                    self.session.set_prompt(&prompt, &mut effects);
                }
            }
            Effect::ScrollRight => {
                let widest = self.session.raw_view.widest();
                self.session.raw_view.scroll_right(widest);
            }
            Effect::CopyText { text } => self.copy(&text)?,
            Effect::CopyOutput => {
                let value = self.jq.run_plain(None)?;
                self.copy(&dumps(&value))?;
            }
            Effect::CopyCell { cursor } => {
                let (row, col) = self.session.table.table.keys_at(cursor)?;
                let selector = keys_to_selector(&[row, col]);
                let command = match self.jq.command.as_deref() {
                    None | Some("") => ".",
                    Some(c) => c,
                };
                let value = self
                    .jq
                    .run_plain(Some(&append_selector(command, &selector)))?;
                self.copy(&copy_text(&value))?;
            }
            Effect::Search {
                id, panel, find, ..
            } => {
                let matcher = Matcher::new(&find.query);
                let (from, forward) = (find.from, find.forward);
                let found = match panel {
                    Panel::Table => self.session.table.table.search(&matcher, from, forward),
                    Panel::RawView => (self.session.raw_view.doc.as_ref())
                        .and_then(|doc| doc.search(&matcher, from, forward)),
                    Panel::Prompt => None,
                };
                self.session.search_found(id, found, &mut effects);
            }
            Effect::CopyRawView => {
                if let Some(doc) = &self.session.raw_view.doc {
                    let text = doc.text();
                    self.copy(&text)?;
                }
            }
        }
        self.carry_out(effects);
        Ok(())
    }

    /// Open the help overlay with the hotkeys of the active panel and the
    /// global hotkeys that reach their function from it.
    fn open_help(&mut self) {
        let active = self.session.active();
        let name = match active {
            Panel::Table => "Table",
            Panel::Prompt => "Prompt",
            Panel::RawView => "Raw View",
        };
        let (panel, global) = self.session.functions();
        let (panel, global) = available_bindings(panel, global, active == Panel::Prompt);
        let mut sections = vec![(name, panel)];
        if active != Panel::Prompt {
            sections.push(("While Searching", self.session.search_functions()));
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
    /// overlay) or `quit` globally.
    fn help_handle_key(&mut self, key: &str) {
        let Some(help) = &mut self.help else {
            return;
        };
        match self.help_bindings.get(key) {
            Some(HelpAction::Close) => self.help = None,
            Some(action) => help.do_action(action),
            None => match self.session.global_action(key) {
                Some(GlobalAction::Help) => self.help = None,
                Some(GlobalAction::Quit) => self.quit = true,
                _ if key == "KEY_RESIZE" => self.resize(),
                _ => {}
            },
        }
    }

    fn handle_key(&mut self, key: &str) {
        if self.help.is_some() {
            return self.help_handle_key(key);
        }
        let mut effects = Vec::new();
        let handled = self.session.key(key, None, &mut effects);
        self.carry_out(effects);
        if self.session.is_waiting() {
            // Block until the filter is finished, but not for long.
            self.update_jq_status(true);
            self.session.stop_waiting();
        }
        if !handled && key == "KEY_RESIZE" {
            self.resize();
        }
    }

    fn draw(&mut self) {
        let raw_view = self.session.shows_raw_view();
        let screen = &mut self.screen;
        screen.erase();
        if raw_view {
            self.session.raw_view.draw(screen);
        } else {
            self.session.table.draw(screen);
        }
        self.prompt_head.draw(screen);
        self.session.prompt.draw(screen);
        self.status.draw(screen);
        self.status_detail.draw(screen);
        let size = self.screen_size;
        // Width of the search prompt, which the position indicator must not cover.
        let mut prompt_width = 0;
        if let Some(prompt) = self.session.search_prompt() {
            prompt_width = prompt.chars().count() as i32;
            let width = size.x.max(0) as usize;
            let text = format!("{prompt:<width$}");
            let region = Region::new(Point::new(size.y - 1, 0), Point::new(1, size.x));
            region.putstr(screen, Point::ZERO, &text, A_NORMAL);
        }
        // At the end of the status line: the status of the live input and the
        // position in the raw view, or just the latter if there is no room.
        let position = if raw_view {
            let (first, last, len) = self.session.raw_view.position();
            format!(" {first}-{last}/{len}")
        } else {
            String::new()
        };
        let live = (self.live_status.as_ref()).map(|s| format!(" {s}{position}"));
        for text in live.into_iter().chain([position]) {
            let width = text.chars().count() as i32;
            if prompt_width + width <= size.x {
                let region = Region::new(
                    Point::new(size.y - 1, (size.x - width).max(0)),
                    Point::new(1, width),
                );
                region.putstr(screen, Point::ZERO, &text, A_DIM);
                break;
            }
        }
        if let Some(help) = &self.help {
            help.draw(screen);
        }
    }

    pub fn run(&mut self, ui: &mut dyn Ui) -> i32 {
        self.screen_size = ui.size();
        self.resize();
        if self.config.start_at_prompt {
            self.session.set_active(Panel::Prompt);
        }
        let mut effects = Vec::new();
        self.session.update(false, &mut effects);
        self.carry_out(effects);

        let mut redraw = true;
        loop {
            if let Some(key) = ui.next_key() {
                log::debug(&format!("key={key:?}"));
                self.screen_size = ui.size();
                self.handle_key(&key);
                if self.quit {
                    return 0;
                }
                redraw = true;
                continue;
            }

            redraw |= self.update_jq_status(false);
            redraw |= self.update_live();
            if redraw {
                self.draw();
                ui.present(&self.screen);
                redraw = false;
                continue;
            }

            ui.idle();
        }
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
