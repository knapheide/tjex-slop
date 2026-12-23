//! Incremental plain-text search, in the style of Emacs' isearch.
//!
//! [`ISearch`] keeps the steps of one search (typed characters, repeated
//! searches), so that deleting a character goes back to where the search was
//! before it. It doesn't have the data: each step asks the frontend to
//! [`Find`] the next match, which it does with
//! [`crate::json_table::Table::search`] or [`crate::raw_view::RawDoc::search`].

use serde::Serialize;

use crate::bindings::KeyBindings;
use crate::point::Point;
use crate::screen::Color;

/// Default background of the current search match: a dark magenta.
pub const DEFAULT_SEARCH_BACKGROUND: Color = Color::Ansi(90);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchAction {
    Next,
    Prev,
    Accept,
    Cancel,
    DeleteChar,
}

pub fn search_bindings() -> KeyBindings<SearchAction> {
    use SearchAction::*;
    let mut b = KeyBindings::default();
    b.add(
        &["C-s"],
        "next",
        Some(
            "Jump to the next match.\n\
             With an empty search string, search for the previous search string again.\n\
             After a failed search, start over from the top.\n",
        ),
        Next,
    );
    b.add(
        &["C-r"],
        "prev",
        Some(
            "Jump to the previous match.\n\
             With an empty search string, search for the previous search string again.\n\
             After a failed search, start over from the bottom.\n",
        ),
        Prev,
    );
    b.add(
        &["\n"],
        "accept",
        Some("End the search, leaving the cursor at the match"),
        Accept,
    );
    b.add(
        &["C-g", "ESC"],
        "cancel",
        Some(
            "If the search is failing, remove the characters that don't match.\n\
             Otherwise end the search and move the cursor back to where it started.\n",
        ),
        Cancel,
    );
    b.add(
        &["KEY_BACKSPACE"],
        "delete_char",
        Some("Undo the last step: remove the last character, or go back to the previous match"),
        DeleteChar,
    );
    b
}

/// A search string. Matching ignores case unless the string contains an
/// uppercase letter.
#[derive(Clone, Debug)]
pub struct Matcher {
    needle: Vec<char>,
    fold: bool,
}

fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Matcher {
    pub fn new(query: &str) -> Matcher {
        let fold = !query.chars().any(char::is_uppercase);
        Matcher {
            needle: query
                .chars()
                .map(|c| if fold { fold_char(c) } else { c })
                .collect(),
            fold,
        }
    }

    /// Length of a match in characters.
    pub fn len(&self) -> usize {
        self.needle.len()
    }

    pub fn is_empty(&self) -> bool {
        self.needle.is_empty()
    }

    fn prepare(&self, hay: &str) -> Vec<char> {
        if self.fold {
            hay.chars().map(fold_char).collect()
        } else {
            hay.chars().collect()
        }
    }

    fn matches_at(&self, hay: &[char], i: usize) -> bool {
        hay.get(i..i + self.needle.len()) == Some(&self.needle[..])
    }

    /// Character index of the first match in `hay` that starts at `from` or later.
    pub fn find(&self, hay: &str, from: usize) -> Option<usize> {
        let hay = self.prepare(hay);
        let last = hay.len().checked_sub(self.needle.len())?;
        (from..=last).find(|&i| self.matches_at(&hay, i))
    }

    /// Character index of the last match in `hay` that starts at `to` or earlier.
    pub fn rfind(&self, hay: &str, to: usize) -> Option<usize> {
        let hay = self.prepare(hay);
        let last = hay.len().checked_sub(self.needle.len())?;
        (0..=last.min(to)).rev().find(|&i| self.matches_at(&hay, i))
    }

    pub fn is_match(&self, hay: &str) -> bool {
        self.find(hay, 0).is_some()
    }
}

/// A search for the frontend to carry out on the data (see
/// [`crate::json_table::Table::search`] and [`crate::raw_view::RawDoc::search`]):
/// the first match of `query` at `from` or after it (at `from` or before it,
/// if not `forward`), without wrapping around.
///
/// Positions are points in an order of the data, row by row: a position `x`
/// that is out of range of its row `y` stands for the start of a following
/// row or the end of a preceding one, so `p ± (0, 1)` is the next or
/// previous position. [`FIRST`] comes before and [`LAST`] after all of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Find {
    pub query: String,
    pub from: Point,
    pub forward: bool,
    #[serde(skip)]
    wrapped: bool,
}

/// Before every position: where a forward search starts over.
pub const FIRST: Point = Point::new(-1, -1);
/// After every position: where a backward search starts over.
pub const LAST: Point = Point::new(i32::MAX, i32::MAX);

#[derive(Clone, Debug)]
struct Step {
    query: String,
    forward: bool,
    /// The current match and its length; the last successful one if failing.
    found: Option<(Point, usize)>,
    failing: bool,
    wrapped: bool,
}

/// The state of one incremental search. The frontend carries out each
/// [`Find`] it asks for and reports back with [`ISearch::found`], possibly
/// later (the browser version searches in a Web Worker).
#[derive(Clone, Debug)]
pub struct ISearch {
    steps: Vec<Step>,
    /// Where the search started: the cursor.
    origin: Point,
}

impl ISearch {
    pub fn new(origin: Point, forward: bool) -> ISearch {
        ISearch {
            steps: vec![Step {
                query: String::new(),
                forward,
                found: None,
                failing: false,
                wrapped: false,
            }],
            origin,
        }
    }

    fn top(&self) -> &Step {
        self.steps.last().unwrap()
    }

    pub fn query(&self) -> &str {
        &self.top().query
    }

    pub fn failing(&self) -> bool {
        self.top().failing
    }

    /// The match to show (the last successful one if the search is failing)
    /// and its length in characters.
    pub fn current(&self) -> Option<(Point, usize)> {
        self.top().found
    }

    /// The text for the status line, e.g. `Failing wrapped I-search backward: foo`.
    pub fn prompt(&self) -> String {
        let top = self.top();
        let mut s = String::new();
        if top.failing {
            s += "failing ";
        }
        if top.wrapped {
            s += "wrapped ";
        }
        s += "I-search";
        if !top.forward {
            s += " backward";
        }
        s += ": ";
        s += &top.query;
        let mut chars = s.chars();
        let first = chars.next().unwrap().to_uppercase();
        first.chain(chars).collect()
    }

    /// Take over the outcome of `find`: the match at `at`, if any.
    pub fn found(&mut self, find: Find, at: Option<Point>) {
        let len = Matcher::new(&find.query).len();
        let previous = self.top().found;
        self.steps.push(Step {
            failing: at.is_none(),
            found: at.map(|p| (p, len)).or(previous),
            query: find.query,
            forward: find.forward,
            wrapped: find.wrapped,
        });
    }

    /// Add a character to the search string. The match stays where it is
    /// if it still matches.
    pub fn type_char(&self, c: char) -> Find {
        let top = self.top();
        Find {
            query: format!("{}{c}", top.query),
            from: top.found.map_or(self.origin, |(p, _)| p),
            forward: top.forward,
            wrapped: top.wrapped,
        }
    }

    /// Search again (`C-s` / `C-r`). With an empty search string, search for
    /// `last_query`; after a failed search, wrap around. Returns `None` if
    /// there is nothing to search for: then only the direction changes.
    pub fn repeat(&mut self, forward: bool, last_query: &str) -> Option<Find> {
        let top = self.top().clone();
        if top.query.is_empty() {
            if last_query.is_empty() {
                self.steps.push(Step { forward, ..top });
                return None;
            }
            return Some(Find {
                query: last_query.to_string(),
                from: self.origin,
                forward,
                wrapped: false,
            });
        }
        let (from, wrapped) = match top.found {
            _ if top.failing && forward == top.forward => {
                (if forward { FIRST } else { LAST }, true)
            }
            Some((p, _)) => (p + Point::new(0, if forward { 1 } else { -1 }), top.wrapped),
            None => (self.origin, top.wrapped),
        };
        Some(Find {
            query: top.query,
            from,
            forward,
            wrapped,
        })
    }

    /// Undo the last step. Returns false if there is nothing to undo.
    pub fn delete_char(&mut self) -> bool {
        if self.steps.len() <= 1 {
            return false;
        }
        self.steps.pop();
        true
    }

    /// Remove the steps that fail. Returns false if the search wasn't failing.
    pub fn remove_failing(&mut self) -> bool {
        if !self.failing() {
            return false;
        }
        while self.steps.len() > 1 && self.failing() {
            self.steps.pop();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_case() {
        assert!(Matcher::new("abc").is_match("xABCx"));
        assert!(Matcher::new("aBc").is_match("xaBcx"));
        assert!(!Matcher::new("aBc").is_match("xabcx"));
    }

    #[test]
    fn find_and_rfind() {
        let m = Matcher::new("ab");
        assert_eq!(m.find("abxab", 0), Some(0));
        assert_eq!(m.find("abxab", 1), Some(3));
        assert_eq!(m.find("abxab", 4), None);
        assert_eq!(m.find("abxab", 100), None);
        assert_eq!(m.rfind("abxab", 100), Some(3));
        assert_eq!(m.rfind("abxab", 2), Some(0));
        assert_eq!(m.find("a", 0), None);
        assert_eq!(m.rfind("a", 0), None);
        // Character, not byte, positions.
        assert_eq!(m.find("äöab", 0), Some(2));
    }

    /// Carry out `find` on lines of text, with positions (line, character),
    /// like `RawDoc::search`.
    fn search(lines: &[&str], find: &Find) -> Option<Point> {
        let m = Matcher::new(&find.query);
        let (from, len) = (find.from, lines.len() as i64);
        let (y, x) = (from.y as i64, from.x as i64);
        if find.forward {
            let start = if y < 0 { 0 } else { x.max(0) as usize };
            (y.max(0)..len).find_map(|line| {
                let start = if line == y { start } else { 0 };
                let x = m.find(lines[line as usize], start)?;
                Some(Point::new(line as i32, x as i32))
            })
        } else {
            let (y, to) = match (y >= len, x < 0) {
                (true, _) => (len - 1, usize::MAX),
                (false, true) => (y - 1, usize::MAX),
                (false, false) => (y, x as usize),
            };
            (0..=y).rev().find_map(|line| {
                let to = if line == y { to } else { usize::MAX };
                let x = m.rfind(lines[line as usize], to)?;
                Some(Point::new(line as i32, x as i32))
            })
        }
    }

    /// Carry out what a step asked for, as a frontend does.
    fn answer(s: &mut ISearch, lines: &[&str], find: Option<Find>) -> Option<(Point, usize)> {
        if let Some(find) = find {
            let at = search(lines, &find);
            s.found(find, at);
        }
        s.current()
    }

    fn at(y: i32, x: i32, len: usize) -> Option<(Point, usize)> {
        Some((Point::new(y, x), len))
    }

    #[test]
    fn incremental() {
        let lines = ["foo bar", "baz", "bar"];
        let mut s = ISearch::new(Point::new(0, 0), true);
        assert_eq!(s.prompt(), "I-search: ");
        let find = s.type_char('b');
        assert_eq!(answer(&mut s, &lines, Some(find)), at(0, 4, 1));
        let find = s.type_char('a');
        assert_eq!(answer(&mut s, &lines, Some(find)), at(0, 4, 2));
        // The match moves on when it no longer matches.
        let find = s.type_char('z');
        assert_eq!(answer(&mut s, &lines, Some(find)), at(1, 0, 3));
        assert_eq!(s.prompt(), "I-search: baz");
        // Deleting goes back to the previous match.
        assert!(s.delete_char());
        assert_eq!(s.current(), at(0, 4, 2));
        let find = s.repeat(true, "");
        assert_eq!(answer(&mut s, &lines, find), at(1, 0, 2));
        let find = s.repeat(true, "");
        assert_eq!(answer(&mut s, &lines, find), at(2, 0, 2));
        // No more matches: the last match stays.
        let find = s.repeat(true, "");
        assert_eq!(answer(&mut s, &lines, find), at(2, 0, 2));
        assert!(s.failing());
        assert_eq!(s.prompt(), "Failing I-search: ba");
        // Wrap around.
        let find = s.repeat(true, "");
        assert_eq!(find.as_ref().map(|f| f.from), Some(FIRST));
        assert_eq!(answer(&mut s, &lines, find), at(0, 4, 2));
        assert_eq!(s.prompt(), "Wrapped I-search: ba");
        // Backwards from there.
        let find = s.repeat(false, "");
        answer(&mut s, &lines, find);
        assert!(s.failing());
        assert_eq!(s.prompt(), "Failing wrapped I-search backward: ba");
        let find = s.repeat(false, "");
        assert_eq!(find.as_ref().map(|f| f.from), Some(LAST));
        assert_eq!(answer(&mut s, &lines, find), at(2, 0, 2));
    }

    #[test]
    fn failing_and_cancel() {
        let lines = ["abc", "abd"];
        let mut s = ISearch::new(Point::new(0, 0), true);
        for c in "abx".chars() {
            let find = s.type_char(c);
            answer(&mut s, &lines, Some(find));
        }
        assert!(s.failing());
        assert_eq!(s.current(), at(0, 0, 2));
        let find = s.type_char('y');
        answer(&mut s, &lines, Some(find));
        assert!(s.remove_failing());
        assert_eq!(s.query(), "ab");
        assert!(!s.remove_failing());
    }

    #[test]
    fn repeats_last_query() {
        let lines = ["x", "abc", "abc"];
        let mut s = ISearch::new(Point::new(2, i32::MAX), false);
        let find = s.repeat(false, "abc");
        assert_eq!(answer(&mut s, &lines, find), at(2, 0, 3));
        assert_eq!(s.query(), "abc");
        let find = s.repeat(false, "");
        assert_eq!(answer(&mut s, &lines, find), at(1, 0, 3));
        // Nothing to repeat: just changes the direction.
        let mut s = ISearch::new(Point::new(2, 0), true);
        assert_eq!(s.repeat(false, ""), None);
        assert_eq!(s.prompt(), "I-search backward: ");
        assert!(s.delete_char());
        assert_eq!(s.prompt(), "I-search: ");
    }
}
