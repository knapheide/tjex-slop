//! Incremental plain-text search, in the style of Emacs' isearch.
//!
//! The panels that can be searched implement [`Searchable`]: they find the
//! next match from a position and show a match. [`ISearch`] keeps the steps
//! of one search (typed characters, repeated searches), so that deleting a
//! character goes back to where the search was before it.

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

/// A panel that can be searched. Positions are points in a panel-specific
/// order, row by row: a position `x` that is out of range of its row
/// `y` stands for the start of a following row or the end of a preceding one.
pub trait Searchable {
    /// The first match at `from` or after it (or at `from` or before it, if
    /// not `forward`), without wrapping around.
    fn search(&self, matcher: &Matcher, from: Point, forward: bool) -> Option<Point>;
    /// Where a search starts: at the cursor.
    fn search_origin(&self, forward: bool) -> Point;
    /// Where a search starts over after wrapping around: the first position
    /// (or the last, if not `forward`).
    fn search_bound(&self, forward: bool) -> Point;
    /// Move the cursor to a match of the given length and highlight it, or
    /// remove the highlight.
    fn show_match(&mut self, m: Option<(Point, usize)>);
}

#[derive(Clone, Debug)]
struct Step {
    query: String,
    forward: bool,
    /// The current match and its length; the last successful one if failing.
    found: Option<(Point, usize)>,
    failing: bool,
    wrapped: bool,
}

/// The state of one incremental search.
#[derive(Clone, Debug)]
pub struct ISearch {
    steps: Vec<Step>,
    origin: Point,
}

impl ISearch {
    pub fn new(panel: &dyn Searchable, forward: bool) -> ISearch {
        ISearch {
            steps: vec![Step {
                query: String::new(),
                forward,
                found: None,
                failing: false,
                wrapped: false,
            }],
            origin: panel.search_origin(forward),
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

    fn push(
        &mut self,
        panel: &mut dyn Searchable,
        query: String,
        forward: bool,
        from: Point,
        wrapped: bool,
    ) {
        let matcher = Matcher::new(&query);
        let previous = self.top().found;
        let step = match panel.search(&matcher, from, forward) {
            Some(p) => Step {
                query,
                forward,
                found: Some((p, matcher.len())),
                failing: false,
                wrapped,
            },
            None => Step {
                query,
                forward,
                found: previous,
                failing: true,
                wrapped,
            },
        };
        self.steps.push(step);
        self.show(panel);
    }

    fn show(&self, panel: &mut dyn Searchable) {
        panel.show_match(self.top().found);
    }

    /// Add a character to the search string. The match stays where it is
    /// if it still matches.
    pub fn type_char(&mut self, panel: &mut dyn Searchable, c: char) {
        let top = self.top();
        let query = format!("{}{c}", top.query);
        let from = top.found.map_or(self.origin, |(p, _)| p);
        let (forward, wrapped) = (top.forward, top.wrapped);
        self.push(panel, query, forward, from, wrapped);
    }

    /// Search again (`C-s` / `C-r`). With an empty search string, search for
    /// `last_query`; after a failed search, wrap around.
    pub fn repeat(&mut self, panel: &mut dyn Searchable, forward: bool, last_query: &str) {
        let top = self.top().clone();
        if top.query.is_empty() {
            if last_query.is_empty() {
                // Just change the direction.
                self.steps.push(Step { forward, ..top });
                return;
            }
            self.push(panel, last_query.to_string(), forward, self.origin, false);
            return;
        }
        let (from, wrapped) = match top.found {
            _ if top.failing && forward == top.forward => (panel.search_bound(forward), true),
            Some((p, _)) => (p + Point::new(0, if forward { 1 } else { -1 }), top.wrapped),
            None => (self.origin, top.wrapped),
        };
        self.push(panel, top.query, forward, from, wrapped);
    }

    /// Undo the last step. Returns false if there is nothing to undo.
    pub fn delete_char(&mut self, panel: &mut dyn Searchable) -> bool {
        if self.steps.len() <= 1 {
            return false;
        }
        self.steps.pop();
        self.show(panel);
        true
    }

    /// Remove the steps that fail. Returns false if the search wasn't failing.
    pub fn remove_failing(&mut self, panel: &mut dyn Searchable) -> bool {
        if !self.failing() {
            return false;
        }
        while self.steps.len() > 1 && self.failing() {
            self.steps.pop();
        }
        self.show(panel);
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

    /// Lines of text; positions are (line, character).
    struct Lines {
        lines: Vec<&'static str>,
        shown: Option<(Point, usize)>,
        cursor: i32,
    }

    impl Searchable for Lines {
        fn search(&self, m: &Matcher, from: Point, forward: bool) -> Option<Point> {
            if forward {
                (from.y.max(0)..self.lines.len() as i32).find_map(|y| {
                    let start = if y == from.y {
                        from.x.max(0) as usize
                    } else {
                        0
                    };
                    m.find(self.lines[y as usize], start)
                        .map(|x| Point::new(y, x as i32))
                })
            } else {
                (0..=from.y.min(self.lines.len() as i32 - 1))
                    .rev()
                    .find_map(|y| {
                        let to = if y == from.y {
                            if from.x < 0 {
                                return None;
                            }
                            from.x as usize
                        } else {
                            usize::MAX
                        };
                        m.rfind(self.lines[y as usize], to)
                            .map(|x| Point::new(y, x as i32))
                    })
            }
        }

        fn search_origin(&self, forward: bool) -> Point {
            Point::new(self.cursor, if forward { 0 } else { i32::MAX })
        }

        fn search_bound(&self, forward: bool) -> Point {
            if forward {
                Point::ZERO
            } else {
                Point::new(self.lines.len() as i32 - 1, i32::MAX)
            }
        }

        fn show_match(&mut self, m: Option<(Point, usize)>) {
            self.shown = m;
            if let Some((p, _)) = m {
                self.cursor = p.y;
            }
        }
    }

    fn lines(lines: &[&'static str], cursor: i32) -> Lines {
        Lines {
            lines: lines.to_vec(),
            shown: None,
            cursor,
        }
    }

    fn at(y: i32, x: i32, len: usize) -> Option<(Point, usize)> {
        Some((Point::new(y, x), len))
    }

    #[test]
    fn incremental() {
        let mut p = lines(&["foo bar", "baz", "bar"], 0);
        let mut s = ISearch::new(&p, true);
        assert_eq!(s.prompt(), "I-search: ");
        s.type_char(&mut p, 'b');
        assert_eq!(p.shown, at(0, 4, 1));
        s.type_char(&mut p, 'a');
        assert_eq!(p.shown, at(0, 4, 2));
        // The match moves on when it no longer matches.
        s.type_char(&mut p, 'z');
        assert_eq!(p.shown, at(1, 0, 3));
        assert_eq!(s.prompt(), "I-search: baz");
        // Deleting goes back to the previous match.
        assert!(s.delete_char(&mut p));
        assert_eq!(p.shown, at(0, 4, 2));
        s.repeat(&mut p, true, "");
        assert_eq!(p.shown, at(1, 0, 2));
        s.repeat(&mut p, true, "");
        assert_eq!(p.shown, at(2, 0, 2));
        // No more matches: the last match stays.
        s.repeat(&mut p, true, "");
        assert!(s.failing());
        assert_eq!(p.shown, at(2, 0, 2));
        assert_eq!(s.prompt(), "Failing I-search: ba");
        // Wrap around.
        s.repeat(&mut p, true, "");
        assert_eq!(p.shown, at(0, 4, 2));
        assert_eq!(s.prompt(), "Wrapped I-search: ba");
        // Backwards from there.
        s.repeat(&mut p, false, "");
        assert!(s.failing());
        assert_eq!(s.prompt(), "Failing wrapped I-search backward: ba");
        s.repeat(&mut p, false, "");
        assert_eq!(p.shown, at(2, 0, 2));
    }

    #[test]
    fn failing_and_cancel() {
        let mut p = lines(&["abc", "abd"], 0);
        let mut s = ISearch::new(&p, true);
        for c in "abx".chars() {
            s.type_char(&mut p, c);
        }
        assert!(s.failing());
        assert_eq!(p.shown, at(0, 0, 2));
        s.type_char(&mut p, 'y');
        assert!(s.remove_failing(&mut p));
        assert_eq!(s.query(), "ab");
        assert!(!s.remove_failing(&mut p));
    }

    #[test]
    fn repeats_last_query() {
        let mut p = lines(&["x", "abc", "abc"], 2);
        let mut s = ISearch::new(&p, false);
        s.repeat(&mut p, false, "abc");
        assert_eq!(s.query(), "abc");
        assert_eq!(p.shown, at(2, 0, 3));
        s.repeat(&mut p, false, "");
        assert_eq!(p.shown, at(1, 0, 3));
        // Nothing to repeat: just changes the direction.
        let mut s = ISearch::new(&p, true);
        s.repeat(&mut p, false, "");
        assert_eq!(s.prompt(), "I-search backward: ");
        assert!(s.delete_char(&mut p));
        assert_eq!(s.prompt(), "I-search: ");
    }
}
