//! Panels displaying (and editing) a line of text.

use crate::bindings::KeyBindings;
use crate::history::History;
use crate::kill_ring::KillRing;
use crate::point::Point;
use crate::screen::{A_NORMAL, A_REVERSE, Attr, Region, Screen};

/// Static, possibly multi-line text.
#[derive(Clone, Debug, Default)]
pub struct TextPanel {
    pub region: Region,
    pub content: String,
    pub attr: Attr,
    pub clear_first: bool,
}

impl TextPanel {
    pub fn new(content: &str, clear_first: bool) -> Self {
        TextPanel {
            region: Region::default(),
            content: content.to_string(),
            attr: A_NORMAL,
            clear_first,
        }
    }

    pub fn resize(&mut self, region: Region) {
        self.region = region;
    }

    pub fn draw(&self, screen: &mut Screen) {
        if self.clear_first {
            let blank = " ".repeat(self.region.width().max(0) as usize);
            for i in 0..self.region.height() {
                self.region
                    .putstr(screen, Point::new(i, 0), &blank, A_NORMAL);
            }
        }
        for (i, line) in self.content.lines().enumerate() {
            self.region
                .putstr(screen, Point::new(i as i32, 0), line, self.attr);
        }
    }
}

/// The character that `key` inserts into the prompt, if it is not bound
/// there. Other keys are passed on to the global bindings.
pub fn inserted_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c != '\n' && !c.is_control() => Some(c),
        _ => None,
    }
}

/// Content and cursor position of a [`TextEditPanel`].
/// Two states are considered equal if their content is equal.
#[derive(Clone, Debug)]
pub struct TextEditPanelState {
    pub content: String,
    pub cursor: usize,
}

impl PartialEq for TextEditPanelState {
    fn eq(&self, other: &Self) -> bool {
        self.content == other.content
    }
}

impl TextEditPanelState {
    fn new(content: &[char], cursor: usize) -> Self {
        TextEditPanelState {
            content: content.iter().collect(),
            cursor,
        }
    }
}

/// The prompt's content, cursor and undo history, so that it can be set aside and
/// restored later (see [`crate::command_history::CommandHistory`]).
#[derive(Clone, Debug)]
pub struct PromptEdit {
    state: TextEditPanelState,
    history: History<TextEditPanelState>,
}

impl crate::command_history::Slot for PromptEdit {
    /// A prompt showing `command`, with an empty undo history.
    fn fresh(command: &str) -> Self {
        let state = TextEditPanelState {
            content: command.to_string(),
            cursor: command.chars().count(),
        };
        PromptEdit {
            history: History::new(state.clone()),
            state,
        }
    }

    fn content(&self) -> &str {
        &self.state.content
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptAction {
    Undo,
    Redo,
    Copy,
    KillLine,
    DeleteNextChar,
    DeleteNextWord,
    DeletePrevChar,
    DeletePrevWord,
    ForwardChar,
    ForwardWord,
    BackwardChar,
    BackwardWord,
    End,
    Home,
    Yank,
    Rotate,
    HistoryPrev,
    HistoryNext,
    Submit,
}

pub fn prompt_bindings() -> KeyBindings<PromptAction> {
    use PromptAction::*;
    let mut b = KeyBindings::default();
    b.add(&["C-_"], "undo", None, Undo);
    b.add(&["M-_"], "redo", None, Redo);
    b.add(
        &["M-w"],
        "copy",
        Some("Copy current prompt to clipboard"),
        Copy,
    );
    b.add(
        &["C-k"],
        "kill_line",
        Some("Delete everything to the right of the cursor"),
        KillLine,
    );
    b.add(&["KEY_DC", "C-d"], "delete_next_char", None, DeleteNextChar);
    b.add(
        &["M-KEY_DC", "M-d", "C-<delete>"],
        "delete_next_word",
        None,
        DeleteNextWord,
    );
    b.add(&["KEY_BACKSPACE"], "delete_prev_char", None, DeletePrevChar);
    b.add(
        &["M-KEY_BACKSPACE", "C-<backspace>"],
        "delete_prev_word",
        None,
        DeletePrevWord,
    );
    b.add(&["KEY_RIGHT", "C-f"], "forward_char", None, ForwardChar);
    b.add(
        &["M-KEY_RIGHT", "C-<right>", "M-<right>", "M-f"],
        "forward_word",
        None,
        ForwardWord,
    );
    b.add(&["KEY_LEFT", "C-b"], "backward_char", None, BackwardChar);
    b.add(
        &["M-KEY_LEFT", "C-<left>", "M-<left>", "M-b"],
        "backward_word",
        None,
        BackwardWord,
    );
    b.add(&["KEY_END", "C-e"], "end", None, End);
    b.add(&["KEY_HOME", "C-a"], "home", None, Home);
    b.add(&["C-y"], "yank", None, Yank);
    b.add(&["M-y"], "rotate", None, Rotate);
    b.add(
        &["KEY_UP"],
        "history_prev",
        Some("Previous command in history"),
        HistoryPrev,
    );
    b.add(
        &["KEY_DOWN"],
        "history_next",
        Some("Next command in history"),
        HistoryNext,
    );
    b.add(&["\n"], "submit", Some("Add command to history"), Submit);
    b
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// A single-line text editor with emacs-like key bindings.
#[derive(Clone, Debug)]
pub struct TextEditPanel {
    pub region: Region,
    content: Vec<char>,
    pub cursor: usize,
    history: History<TextEditPanelState>,
    kill_ring: KillRing,
    /// If the last command was yank or rotate, the position where that yank started
    yank_start: Option<usize>,
    /// If the last command was typing a character, the cursor position after it.
    /// Typing there continues the same undo step; typing elsewhere starts a new one.
    typing_at: Option<usize>,
    pub active: bool,
}

impl TextEditPanel {
    pub fn new(content: &str) -> Self {
        let content: Vec<char> = content.chars().collect();
        let cursor = content.len();
        TextEditPanel {
            region: Region::default(),
            history: History::new(TextEditPanelState::new(&content, cursor)),
            content,
            cursor,
            kill_ring: KillRing::default(),
            yank_start: None,
            typing_at: None,
            active: false,
        }
    }

    pub fn content(&self) -> String {
        self.content.iter().collect()
    }

    pub fn resize(&mut self, region: Region) {
        self.region = region.with_offset(self.region.offset);
        self.update_content_base();
    }

    fn next_word(&self) -> usize {
        let mut i = self.cursor;
        while i < self.content.len() && !is_word_char(self.content[i]) {
            i += 1;
        }
        while i < self.content.len() && is_word_char(self.content[i]) {
            i += 1;
        }
        i
    }

    fn prev_word(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && !is_word_char(self.content[i - 1]) {
            i -= 1;
        }
        while i > 0 && is_word_char(self.content[i - 1]) {
            i -= 1;
        }
        i
    }

    fn delete(&mut self, until: isize, kill: bool) {
        let until = until.clamp(0, self.content.len() as isize) as usize;
        let (lo, hi) = (self.cursor.min(until), self.cursor.max(until));
        if kill {
            let killed: String = self.content[lo..hi].iter().collect();
            self.kill_ring.kill(&killed, self.cursor > until);
        }
        let mut content = self.content[..lo].to_vec();
        content.extend_from_slice(&self.content[hi..]);
        self.update(TextEditPanelState::new(&content, lo), kill, false);
    }

    fn movement(&mut self, cursor: usize) {
        self.kill_ring.kill_done();
        self.yank_start = None;
        self.set_cursor(cursor);
    }

    /// The content, cursor and undo history, to be restored with [`Self::set_edit`].
    pub fn edit(&self) -> PromptEdit {
        PromptEdit {
            state: self.state(),
            history: self.history.clone(),
        }
    }

    /// Replace content, cursor and undo history.
    pub fn set_edit(&mut self, edit: PromptEdit) {
        self.history = edit.history;
        self.set_state(edit.state, false, false);
    }

    pub fn undo(&mut self) {
        let state = self.history.pop(self.state());
        self.set_state(state, false, false);
    }

    pub fn redo(&mut self) {
        let state = self.history.redo();
        self.set_state(state, false, false);
    }

    /// Perform an editing action.
    /// `Copy`, `HistoryPrev`, `HistoryNext` and `Submit` have to be handled by the caller.
    pub fn do_action(&mut self, action: PromptAction) {
        use PromptAction::*;
        let cursor = self.cursor as isize;
        match action {
            Undo => self.undo(),
            Redo => self.redo(),
            Copy | HistoryPrev | HistoryNext | Submit => {}
            KillLine => self.delete(self.content.len() as isize, true),
            DeleteNextChar => self.delete(cursor + 1, false),
            DeleteNextWord => self.delete(self.next_word() as isize, true),
            DeletePrevChar => self.delete(cursor - 1, false),
            DeletePrevWord => self.delete(self.prev_word() as isize, true),
            ForwardChar => self.movement(self.cursor + 1),
            ForwardWord => self.movement(self.next_word()),
            BackwardChar => self.movement(self.cursor.saturating_sub(1)),
            BackwardWord => self.movement(self.prev_word()),
            End => self.movement(self.content.len()),
            Home => self.movement(0),
            Yank => {
                let mut content = self.content[..self.cursor].to_vec();
                content.extend(self.kill_ring.yank().chars());
                let new_cursor = content.len();
                content.extend_from_slice(&self.content[self.cursor..]);
                self.yank_start = Some(self.cursor);
                self.update(TextEditPanelState::new(&content, new_cursor), false, true);
            }
            Rotate => {
                if let Some(start) = self.yank_start {
                    let mut content = self.content[..start].to_vec();
                    content.extend(self.kill_ring.rotate().chars());
                    let new_cursor = content.len();
                    content.extend_from_slice(&self.content[self.cursor..]);
                    self.update(TextEditPanelState::new(&content, new_cursor), false, true);
                }
            }
        }
    }

    /// Insert a typed character at the cursor.
    pub fn insert_char(&mut self, c: char) {
        self.kill_ring.kill_done();
        self.yank_start = None;
        if self.typing_at != Some(self.cursor) {
            self.history.push(self.state());
        }
        self.content.insert(self.cursor, c);
        self.set_cursor(self.cursor + 1);
        self.typing_at = Some(self.cursor);
    }

    pub fn set_cursor(&mut self, cursor: usize) {
        self.cursor = cursor.min(self.content.len());
        self.update_content_base();
    }

    fn update_content_base(&mut self) {
        let cursor = self.cursor as i32;
        let len = self.content.len() as i32;
        let width = self.region.width();
        if cursor < self.region.offset.x {
            self.region.offset = Point::new(0, cursor);
        }
        if cursor >= self.region.offset.x + width {
            self.region.offset = Point::new(0, cursor - width + 1);
        }
        if len < self.region.offset.x + width {
            self.region.offset = Point::new(0, (len - width + 1).max(0));
        }
    }

    pub fn draw(&self, screen: &mut Screen) {
        self.region
            .putstr_chars(screen, Point::ZERO, &self.content, A_NORMAL);
        if self.active {
            self.region
                .chgat(screen, Point::new(0, self.cursor as i32), 1, A_REVERSE);
        }
    }

    /// Replace the content, recording the change in the undo history.
    pub fn set_content(&mut self, content: &str) {
        let cursor = content.chars().count();
        self.update(
            TextEditPanelState {
                content: content.to_string(),
                cursor,
            },
            false,
            false,
        );
    }

    fn update(&mut self, state: TextEditPanelState, killing: bool, yanking: bool) {
        self.history.push(self.state());
        self.set_state(state, killing, yanking);
        self.history.push(self.state());
    }

    pub fn state(&self) -> TextEditPanelState {
        TextEditPanelState::new(&self.content, self.cursor)
    }

    fn set_state(&mut self, state: TextEditPanelState, killing: bool, yanking: bool) {
        if !killing {
            self.kill_ring.kill_done();
        }
        if !yanking {
            self.yank_start = None;
        }
        self.typing_at = None;
        self.content = state.content.chars().collect();
        self.set_cursor(state.cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kill_and_yank() {
        let mut p = TextEditPanel::new("foo bar baz");
        p.do_action(PromptAction::DeletePrevWord);
        p.do_action(PromptAction::DeletePrevWord);
        assert_eq!(p.content(), "foo ");
        p.do_action(PromptAction::Home);
        p.do_action(PromptAction::Yank);
        assert_eq!(p.content(), "bar bazfoo ");
        p.undo();
        assert_eq!(p.content(), "foo ");
        p.redo();
        assert_eq!(p.content(), "bar bazfoo ");
    }

    #[test]
    fn typing_in_different_places_is_undone_separately() {
        let mut p = TextEditPanel::new(".");
        for c in "foo".chars() {
            p.insert_char(c);
        }
        p.do_action(PromptAction::Home);
        for c in "bar".chars() {
            p.insert_char(c);
        }
        // Moving away and back again keeps the run going.
        p.do_action(PromptAction::End);
        p.do_action(PromptAction::Home);
        p.do_action(PromptAction::ForwardWord);
        p.insert_char('x');
        assert_eq!(p.content(), "barx.foo");
        p.undo();
        assert_eq!(p.content(), ".foo");
        p.undo();
        assert_eq!(p.content(), ".");
        p.redo();
        assert_eq!(p.content(), ".foo");
        p.redo();
        assert_eq!(p.content(), "barx.foo");
    }

    #[test]
    fn typing_after_an_edit_is_a_new_step() {
        let mut p = TextEditPanel::new("");
        p.insert_char('a');
        p.insert_char('b');
        p.do_action(PromptAction::DeletePrevChar);
        p.insert_char('c');
        assert_eq!(p.content(), "ac");
        p.undo();
        assert_eq!(p.content(), "a");
        p.undo();
        assert_eq!(p.content(), "ab");
        p.undo();
        assert_eq!(p.content(), "");
    }

    #[test]
    fn words() {
        let mut p = TextEditPanel::new("map(.foo-bar) | x");
        p.do_action(PromptAction::Home);
        p.do_action(PromptAction::ForwardWord);
        assert_eq!(p.cursor, 3);
        p.do_action(PromptAction::ForwardWord);
        assert_eq!(p.cursor, 8);
        p.do_action(PromptAction::BackwardWord);
        assert_eq!(p.cursor, 5);
        p.do_action(PromptAction::ForwardWord);
        p.do_action(PromptAction::ForwardWord);
        assert_eq!(p.cursor, 12);
    }

    #[test]
    fn underscore_is_word_boundary() {
        let mut p = TextEditPanel::new("foo_bar baz");
        p.do_action(PromptAction::Home);
        p.do_action(PromptAction::ForwardWord);
        assert_eq!(p.cursor, 3);
        p.do_action(PromptAction::ForwardWord);
        assert_eq!(p.cursor, 7);
        p.do_action(PromptAction::ForwardWord);
        assert_eq!(p.cursor, 11);
        p.do_action(PromptAction::Home);
        p.do_action(PromptAction::ForwardWord);
        p.do_action(PromptAction::ForwardWord);
        p.do_action(PromptAction::DeletePrevWord);
        assert_eq!(p.content(), "foo_ baz");
    }
}
