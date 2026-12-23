//! The raw view: the current jq output as scrollable, pretty-printed and
//! highlighted json, or as plain text if it is a single string.
//!
//! Lines are generated only for the part that is on screen. [`RawDoc`]
//! records the number of lines of every array and object, which is enough
//! to find the value that is shown on a given line without formatting
//! everything before it.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde_json::Value;

use crate::bindings::KeyBindings;
use crate::jq::{append_selector, keys_to_selector};
use crate::json::{dumps, dumps_str};
use crate::json_table::TableKey;
use crate::point::Point;
use crate::screen::{
    A_BOLD, A_DIM, A_NORMAL, A_REVERSE, Attr, COLOR_BLUE, COLOR_GREEN, Color, Region, Screen,
    color_pair,
};
use crate::search::{DEFAULT_SEARCH_BACKGROUND, Matcher};

const INDENT: usize = 2;
const TAB_WIDTH: usize = 8;
/// Number of characters scrolled by `left` / `right`.
const HORIZONTAL_STEP: i32 = 8;

const ATTR_PUNCT: Attr = A_BOLD;
const ATTR_KEY: Attr = Attr {
    fg: Some(COLOR_BLUE),
    ..A_BOLD
};
const ATTR_STRING: Attr = color_pair(COLOR_GREEN);
const ATTR_NULL: Attr = A_DIM;

/// A line of text, as pieces with their attributes.
pub type Line = Vec<(String, Attr)>;

/// Line counts of an array or object.
#[derive(Clone, Copy, Debug)]
struct ContainerSize {
    /// Number of lines when pretty-printed.
    lines: usize,
    /// Number of arrays and objects in the subtree, including this one.
    containers: usize,
}

#[derive(Debug)]
enum Layout {
    /// A single string, shown as plain text: byte offsets of the line starts.
    Text(Vec<usize>),
    /// Every array and object, in pre-order.
    Json(Vec<ContainerSize>),
}

/// A jq output, prepared for the raw view.
#[derive(Debug)]
pub struct RawDoc {
    value: Value,
    layout: Layout,
}

fn is_container(v: &Value) -> bool {
    matches!(v, Value::Array(_) | Value::Object(_))
}

/// Children of an array or object, with their keys if it is an object.
fn children(v: &Value) -> Box<dyn Iterator<Item = (Option<&String>, &Value)> + '_> {
    match v {
        Value::Array(a) => Box::new(a.iter().map(|x| (None, x))),
        Value::Object(o) => Box::new(o.iter().map(|(k, x)| (Some(k), x))),
        _ => Box::new(std::iter::empty()),
    }
}

fn is_empty_container(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => true,
    }
}

fn brackets(v: &Value) -> (&'static str, &'static str) {
    match v {
        Value::Object(_) => ("{", "}"),
        _ => ("[", "]"),
    }
}

/// Record the sizes of `v` and all containers below it, in pre-order.
fn measure(v: &Value, sizes: &mut Vec<ContainerSize>) -> usize {
    if !is_container(v) {
        return 1;
    }
    let index = sizes.len();
    sizes.push(ContainerSize {
        lines: 0,
        containers: 0,
    });
    let lines = if is_empty_container(v) {
        1
    } else {
        2 + children(v).map(|(_, x)| measure(x, sizes)).sum::<usize>()
    };
    sizes[index] = ContainerSize {
        lines,
        containers: sizes.len() - index,
    };
    lines
}

/// Replace control characters (which would otherwise be sent to the
/// terminal) by a visible representation and expand tabs.
fn sanitize(s: &str, column: &mut usize, out: &mut String) {
    for c in s.chars() {
        match c {
            '\t' => {
                let n = TAB_WIDTH - *column % TAB_WIDTH;
                out.extend(std::iter::repeat_n(' ', n));
                *column += n;
            }
            '\x00'..='\x1f' => {
                out.push('^');
                out.push((c as u8 + 64) as char);
                *column += 2;
            }
            '\x7f' => {
                out.push_str("^?");
                *column += 2;
            }
            c if c.is_control() => {
                let escaped = format!("<U+{:04X}>", c as u32);
                *column += escaped.chars().count();
                out.push_str(&escaped);
            }
            c => {
                out.push(c);
                *column += 1;
            }
        }
    }
}

/// Builds [`Line`]s, making sure their text is safe to draw.
struct LineBuilder {
    line: Line,
    column: usize,
    /// False to keep the text as it is (for copying).
    sanitize: bool,
}

impl LineBuilder {
    fn new(sanitize: bool) -> Self {
        LineBuilder {
            line: Line::new(),
            column: 0,
            sanitize,
        }
    }

    fn push(&mut self, s: &str, attr: Attr) {
        let mut text = String::new();
        if self.sanitize {
            sanitize(s, &mut self.column, &mut text);
        } else {
            text.push_str(s);
        }
        match self.line.last_mut() {
            Some((last, a)) if *a == attr => last.push_str(&text),
            _ => self.line.push((text, attr)),
        }
    }

    fn finish(self) -> Line {
        self.line
    }
}

/// Where a value appears in its parent.
#[derive(Clone, Copy)]
struct Context<'a> {
    depth: usize,
    key: Option<&'a String>,
    comma: bool,
    sanitize: bool,
}

impl RawDoc {
    pub fn new(value: Value) -> RawDoc {
        let layout = match &value {
            Value::String(s) => {
                let mut starts = vec![0];
                starts.extend(s.match_indices('\n').map(|(i, _)| i + 1));
                Layout::Text(starts)
            }
            v => {
                let mut sizes = Vec::new();
                measure(v, &mut sizes);
                Layout::Json(sizes)
            }
        };
        RawDoc { value, layout }
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Total number of lines.
    pub fn len(&self) -> usize {
        match &self.layout {
            Layout::Text(starts) => starts.len(),
            Layout::Json(sizes) => sizes.first().map_or(1, |s| s.lines),
        }
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Up to `count` lines, starting at line `start`.
    pub fn lines(&self, start: usize, count: usize) -> Vec<Line> {
        self.lines_impl(start, count, true)
    }

    fn lines_impl(&self, start: usize, count: usize, sanitize: bool) -> Vec<Line> {
        let mut out = Vec::new();
        match &self.layout {
            Layout::Text(starts) => {
                let Value::String(s) = &self.value else {
                    unreachable!()
                };
                for (i, &begin) in starts.iter().enumerate().skip(start).take(count) {
                    let end = starts.get(i + 1).map_or(s.len(), |&next| next - 1);
                    let text = &s[begin..end];
                    let text = text.strip_suffix('\r').unwrap_or(text);
                    let mut b = LineBuilder::new(true);
                    b.push(text, A_NORMAL);
                    out.push(b.finish());
                }
            }
            Layout::Json(sizes) => {
                let mut skip = start;
                let context = Context {
                    depth: 0,
                    key: None,
                    comma: false,
                    sanitize,
                };
                self.emit(sizes, &self.value, 0, context, &mut skip, count, &mut out);
            }
        }
        out
    }

    /// Keys leading from the root to the value shown on `line`. The first
    /// and last line of an array or object belong to that array or object.
    /// Empty for the root, for lines out of range and for a plain string.
    pub fn path_at(&self, line: usize) -> Vec<TableKey> {
        let mut path = Vec::new();
        let Layout::Json(sizes) = &self.layout else {
            return path;
        };
        let mut v = &self.value;
        let mut index = 0;
        let mut line = line;
        loop {
            if !is_container(v) || is_empty_container(v) {
                return path;
            }
            if line == 0 || line + 1 >= sizes[index].lines {
                return path;
            }
            line -= 1;
            let mut child_index = index + 1;
            let mut next = None;
            for (i, (key, child)) in children(v).enumerate() {
                let lines = if is_container(child) {
                    sizes[child_index].lines
                } else {
                    1
                };
                if line < lines {
                    next = Some((i, key, child));
                    break;
                }
                line -= lines;
                if is_container(child) {
                    child_index += sizes[child_index].containers;
                }
            }
            let Some((i, key, child)) = next else {
                return path;
            };
            path.push(match key {
                Some(k) => TableKey::Str(k.clone()),
                None => TableKey::Int(i),
            });
            v = child;
            index = child_index;
        }
    }

    /// `prompt` with the selector of the value on `line` appended, or `None`
    /// for the root and for a plain string.
    pub fn enter(&self, prompt: &str, line: usize) -> Option<String> {
        let path = self.path_at(line);
        if path.is_empty() {
            return None;
        }
        let keys: Vec<&TableKey> = path.iter().collect();
        Some(append_selector(prompt, &keys_to_selector(&keys)))
    }

    /// The whole document as text, as shown.
    pub fn text(&self) -> String {
        match &self.value {
            Value::String(s) => s.clone(),
            _ => {
                let lines: Vec<String> = self
                    .lines_impl(0, self.len(), false)
                    .into_iter()
                    .map(|l| l.into_iter().map(|(s, _)| s).collect())
                    .collect();
                lines.join("\n")
            }
        }
    }

    /// The first match at `from` or after it (at `from` or before it, if not
    /// `forward`), without wrapping around. Positions are (line, character)
    /// of the text as shown (see [`crate::search::Find`]). Lines are
    /// generated in chunks, so that a search doesn't format the whole
    /// document at once.
    pub fn search(&self, matcher: &Matcher, from: Point, forward: bool) -> Option<Point> {
        const CHUNK: usize = 256;
        let text = |line: &Line| -> String { line.iter().map(|(s, _)| s.as_str()).collect() };
        let len = self.len() as i64;
        let (mut y, x) = (from.y as i64, from.x as i64);
        if forward {
            let mut start = if y < 0 { 0 } else { x.max(0) as usize };
            y = y.max(0);
            while y < len {
                for (i, line) in self.lines(y as usize, CHUNK).iter().enumerate() {
                    if let Some(x) = matcher.find(&text(line), start) {
                        return Some(Point::new((y + i as i64) as i32, x as i32));
                    }
                    start = 0;
                }
                y += CHUNK as i64;
            }
        } else {
            let mut to = if y >= len { usize::MAX } else { x as usize };
            if y >= len {
                y = len - 1;
            } else if x < 0 {
                y -= 1;
                to = usize::MAX;
            }
            while y >= 0 {
                let first = (y + 1 - CHUNK as i64).max(0);
                let lines = self.lines(first as usize, (y + 1 - first) as usize);
                for (i, line) in lines.iter().enumerate().rev() {
                    if let Some(x) = matcher.rfind(&text(line), to) {
                        return Some(Point::new((first + i as i64) as i32, x as i32));
                    }
                    to = usize::MAX;
                }
                y = first - 1;
            }
        }
        None
    }

    fn line_start(context: Context) -> LineBuilder {
        let mut b = LineBuilder::new(context.sanitize);
        b.push(&" ".repeat(context.depth * INDENT), A_NORMAL);
        if let Some(key) = context.key {
            b.push(&dumps_str(key), ATTR_KEY);
            b.push(":", ATTR_PUNCT);
            b.push(" ", A_NORMAL);
        }
        b
    }

    fn comma(b: &mut LineBuilder, context: Context) {
        if context.comma {
            b.push(",", ATTR_PUNCT);
        }
    }

    /// Append the lines of `v` (whose container index is `index`, if it is
    /// a container) to `out`, after skipping `skip` lines, until `out`
    /// holds `count` lines.
    #[allow(clippy::too_many_arguments)]
    fn emit(
        &self,
        sizes: &[ContainerSize],
        v: &Value,
        index: usize,
        context: Context,
        skip: &mut usize,
        count: usize,
        out: &mut Vec<Line>,
    ) {
        if out.len() >= count {
            return;
        }
        let lines = if is_container(v) {
            sizes[index].lines
        } else {
            1
        };
        if *skip >= lines {
            *skip -= lines;
            return;
        }

        if !is_container(v) || is_empty_container(v) {
            let mut b = Self::line_start(context);
            match v {
                Value::Null => b.push("null", ATTR_NULL),
                Value::String(_) => b.push(&dumps(v), ATTR_STRING),
                Value::Array(_) | Value::Object(_) => {
                    let (open, close) = brackets(v);
                    b.push(open, ATTR_PUNCT);
                    b.push(close, ATTR_PUNCT);
                }
                _ => b.push(&dumps(v), A_NORMAL),
            }
            Self::comma(&mut b, context);
            out.push(b.finish());
            return;
        }

        let (open, close) = brackets(v);
        if *skip > 0 {
            *skip -= 1;
        } else {
            let mut b = Self::line_start(context);
            b.push(open, ATTR_PUNCT);
            out.push(b.finish());
        }

        let n = match v {
            Value::Array(a) => a.len(),
            Value::Object(o) => o.len(),
            _ => 0,
        };
        let mut child_index = index + 1;
        for (i, (key, child)) in children(v).enumerate() {
            if out.len() >= count {
                return;
            }
            let child_context = Context {
                depth: context.depth + 1,
                key,
                comma: i + 1 < n,
                sanitize: context.sanitize,
            };
            self.emit(sizes, child, child_index, child_context, skip, count, out);
            if is_container(child) {
                child_index += sizes[child_index].containers;
            }
        }

        if out.len() >= count {
            return;
        }
        if *skip > 0 {
            *skip -= 1;
        } else {
            let mut b = LineBuilder::new(context.sanitize);
            b.push(&" ".repeat(context.depth * INDENT), A_NORMAL);
            b.push(close, ATTR_PUNCT);
            Self::comma(&mut b, context);
            out.push(b.finish());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawViewAction {
    Up,
    Down,
    Left,
    Right,
    FirstLine,
    LastLine,
    NextPage,
    PrevPage,
    FirstCol,
    Enter,
    CopyContent,
    Recenter,
    SearchForward,
    SearchBackward,
}

pub fn raw_view_bindings() -> KeyBindings<RawViewAction> {
    use RawViewAction::*;
    let mut b = KeyBindings::default();
    b.add(&["KEY_UP", "p", "C-p"], "up", None, Up);
    b.add(&["KEY_DOWN", "n", "C-n"], "down", None, Down);
    b.add(&["KEY_LEFT", "b", "C-b"], "left", None, Left);
    b.add(&["KEY_RIGHT", "f", "C-f"], "right", None, Right);
    b.add(
        &["M-<"],
        "first_line",
        Some("Jump to first line"),
        FirstLine,
    );
    b.add(&["M->"], "last_line", Some("Jump to last line"), LastLine);
    b.add(&["KEY_NPAGE"], "next_page", None, NextPage);
    b.add(&["KEY_PPAGE"], "prev_page", None, PrevPage);
    b.add(
        &["C-l"],
        "recenter",
        Some(
            "Scroll so that the cursor line is in the middle of the screen.\n\
             Repeat to move it to the top, then to the bottom.\n",
        ),
        Recenter,
    );
    b.add(
        &["KEY_HOME", "C-a"],
        "first_col",
        Some("Scroll back to the start of the lines"),
        FirstCol,
    );
    b.add(
        &["\n"],
        "enter",
        Some("Enter the value under the cursor by appending its selector to jq prompt"),
        Enter,
    );
    b.add(
        &["M-w"],
        "copy_content",
        Some(
            "Copy the content as shown to clipboard:\n\
             pretty-printed json, or the plain value of a string.\n",
        ),
        CopyContent,
    );
    b.add(
        &["C-s", "/"],
        "search_forward",
        Some(
            "Search forward for plain text, as you type.\n\
             Upper and lower case match each other unless the text contains an uppercase letter.\n",
        ),
        SearchForward,
    );
    b.add(
        &["C-r"],
        "search_backward",
        Some("Search backward for plain text, as you type."),
        SearchBackward,
    );
    b
}

/// Scroll offset and cursor of a [`RawViewPanel`], remembered per filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawViewState {
    pub offset: Point,
    pub cursor: i32,
}

/// Navigating a [`RawDoc`] without having it: scrolling and the line cursor,
/// given only the number of lines.
#[derive(Clone, Debug, Default)]
pub struct RawViewNav {
    /// Number of lines.
    len: i32,
    /// Size on screen.
    size: Point,
    /// Scroll offset (lines, characters).
    pub offset: Point,
    /// The selected line.
    pub cursor: i32,
    /// Whether the panel has the focus (and so draws the cursor).
    pub active: bool,
    /// Position of the next `recenter` in its center / top / bottom cycle.
    recenter_step: u8,
    /// The current search match: (line, character) and length.
    pub search_match: Option<(Point, usize)>,
}

impl RawViewNav {
    pub fn set_size(&mut self, size: Point) {
        self.size = size;
        self.clamp();
    }

    /// Show a new document of `len` lines, with the scroll offset and cursor
    /// of `state`.
    pub fn begin(&mut self, len: usize, state: RawViewState) {
        self.len = len as i32;
        self.offset = state.offset;
        self.cursor = state.cursor;
        self.clamp();
    }

    pub fn state(&self) -> RawViewState {
        RawViewState {
            offset: self.offset,
            cursor: self.cursor,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Keep the cursor and scroll offset in range, with the cursor on
    /// screen. The horizontal offset is only limited by
    /// [`RawViewAction::Right`], so that scrolling vertically past short
    /// lines doesn't change it.
    pub fn clamp(&mut self) {
        let height = self.size.y.max(1);
        self.cursor = self.cursor.clamp(0, (self.len - 1).max(0));
        if self.cursor < self.offset.y {
            self.offset.y = self.cursor;
        }
        if self.cursor >= self.offset.y + height {
            self.offset.y = self.cursor - height + 1;
        }
        let max_y = (self.len - self.size.y).max(0);
        self.offset.y = self.offset.y.clamp(0, max_y);
        self.offset.x = self.offset.x.max(0);
    }

    /// Go back to an earlier scroll offset and cursor in the same document.
    pub fn restore(&mut self, state: RawViewState) {
        self.offset = state.offset;
        self.cursor = state.cursor;
        self.clamp();
    }

    /// Where a search starts: at the start of the cursor line, or at its end
    /// for a backward search.
    pub fn search_origin(&self, forward: bool) -> Point {
        Point::new(self.cursor, if forward { 0 } else { i32::MAX })
    }

    /// Show a search match of the given length (or none): move the cursor to
    /// its line, center the line if it is off screen, and scroll horizontally
    /// only as far as necessary.
    pub fn show_search_match(&mut self, m: Option<(Point, usize)>) {
        self.search_match = m;
        let Some((p, len)) = m else {
            return;
        };
        self.cursor = p.y;
        let height = self.size.y.max(1);
        if p.y < self.offset.y || p.y >= self.offset.y + height {
            self.offset.y = p.y - height / 2;
        }
        let width = self.size.x.max(1);
        let end = p.x + len as i32;
        if end > self.offset.x + width {
            self.offset.x = end - width;
        }
        if p.x < self.offset.x {
            self.offset.x = p.x;
        }
        self.clamp();
    }

    /// Select a line.
    pub fn select(&mut self, line: i32) {
        self.cursor = line;
        self.clamp();
    }

    /// Scroll by (lines, characters), e.g. with the mouse. The cursor is
    /// taken along if it would leave the screen.
    pub fn scroll_by(&mut self, by: Point) {
        let height = self.size.y.max(1);
        let max_y = (self.len - self.size.y).max(0);
        self.offset += by;
        self.offset.y = self.offset.y.clamp(0, max_y);
        self.cursor = (self.cursor).clamp(self.offset.y, self.offset.y + height - 1);
        self.clamp();
    }

    /// Scroll right, but not past the end of the widest visible line, which
    /// has `widest` characters.
    pub fn scroll_right(&mut self, widest: i32) {
        let max_x = (widest - self.size.x).max(0);
        if self.offset.x < max_x {
            self.offset.x = (self.offset.x + HORIZONTAL_STEP).min(max_x);
        }
    }

    /// First and last visible line (counted from 1) and the number of lines.
    pub fn position(&self) -> (i32, i32, i32) {
        let first = (self.offset.y + 1).min(self.len);
        let last = (self.offset.y + self.size.y).min(self.len);
        (first, last, self.len)
    }

    /// Start the `recenter` cycle over.
    pub fn reset_recenter(&mut self) {
        self.recenter_step = 0;
    }

    /// Scroll so that the cursor line is in the middle, at the top or at the
    /// bottom of the screen, depending on `recenter_step`. The view still
    /// doesn't scroll past the end of the document (see [`Self::clamp`]).
    fn recenter(&mut self) {
        let height = self.size.y.max(1);
        self.offset.y = match self.recenter_step {
            0 => self.cursor - height / 2,
            1 => self.cursor,
            _ => self.cursor - height + 1,
        };
        self.recenter_step = (self.recenter_step + 1) % 3;
    }

    /// Perform a scrolling action. Returns `false` if `action` needs the
    /// document: [`RawViewAction::Right`] (see [`Self::scroll_right`]),
    /// `Enter` and `CopyContent`.
    pub fn do_action(&mut self, action: RawViewAction) -> bool {
        use RawViewAction::*;
        let page = self.size.y.max(1);
        if action != Recenter {
            self.recenter_step = 0;
        }
        match action {
            Recenter => self.recenter(),
            Up => self.cursor -= 1,
            Down => self.cursor += 1,
            Left => self.offset.x -= HORIZONTAL_STEP,
            FirstLine => self.cursor = 0,
            LastLine => self.cursor = self.len,
            NextPage => {
                self.offset.y += page;
                self.cursor += page;
            }
            PrevPage => {
                self.offset.y -= page;
                self.cursor -= page;
            }
            FirstCol => self.offset.x = 0,
            Right | Enter | CopyContent | SearchForward | SearchBackward => return false,
        }
        self.clamp();
        true
    }
}

/// Scrollable view of a [`RawDoc`], with a line cursor.
#[derive(Default)]
pub struct RawViewPanel {
    nav: RawViewNav,
    pub doc: Option<Arc<RawDoc>>,
    region: Region,
    /// Background of the current search match, if not the default.
    pub search_background: Option<Color>,
}

impl Deref for RawViewPanel {
    type Target = RawViewNav;
    fn deref(&self) -> &RawViewNav {
        &self.nav
    }
}

impl DerefMut for RawViewPanel {
    fn deref_mut(&mut self) -> &mut RawViewNav {
        &mut self.nav
    }
}

fn line_width(line: &Line) -> i32 {
    line.iter().map(|(s, _)| s.chars().count() as i32).sum()
}

impl RawViewPanel {
    pub fn resize(&mut self, region: Region) {
        self.region = region;
        self.nav.set_size(region.size);
    }

    /// Show a new document, with the scroll offset and cursor of `state`.
    pub fn update(&mut self, doc: Arc<RawDoc>, state: RawViewState) {
        self.nav.begin(doc.len(), state);
        self.doc = Some(doc);
    }

    fn visible_lines(&self) -> Vec<Line> {
        match &self.doc {
            None => Vec::new(),
            Some(doc) => doc.lines(
                self.offset.y.max(0) as usize,
                self.region.height().max(0) as usize,
            ),
        }
    }

    /// Width of the widest visible line.
    pub fn widest(&self) -> i32 {
        let lines = self.visible_lines();
        lines.iter().map(line_width).max().unwrap_or(0)
    }

    pub fn draw(&self, screen: &mut Screen) {
        let region = self.region.with_offset(Point::new(0, self.offset.x));
        let lines = self.visible_lines();
        for (y, line) in lines.iter().enumerate() {
            let mut x = 0;
            for (text, attr) in line {
                let chars: Vec<char> = text.chars().collect();
                region.putstr_chars(screen, Point::new(y as i32, x), &chars, *attr);
                x += chars.len() as i32;
            }
        }
        let y = self.cursor - self.offset.y;
        if let (true, Some(line)) = (self.active, lines.get(y.max(0) as usize)) {
            // Highlight the line's text, without the indentation.
            let text: String = line.iter().map(|(s, _)| s.as_str()).collect();
            let indent = text.chars().take_while(|&c| c == ' ').count() as i32;
            let width = (line_width(line) - indent).max(1);
            region.chgat(screen, Point::new(y, indent), width, A_REVERSE);
        }
        if let Some((p, len)) = self.search_match {
            let color = self.search_background.unwrap_or(DEFAULT_SEARCH_BACKGROUND);
            let pos = Point::new(p.y - self.offset.y, p.x);
            region.highlight(screen, pos, len as i32, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(json: &str) -> RawDoc {
        RawDoc::new(serde_json::from_str(json).unwrap())
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.iter().map(|(s, _)| s.as_str()).collect())
            .collect()
    }

    #[test]
    fn pretty_prints() {
        let d = doc(r#"{"a": [1, 2.5, {}], "b": {"c": null, "d": []}, "e": "x\ny"}"#);
        let expected = vec![
            "{",
            "  \"a\": [",
            "    1,",
            "    2.5,",
            "    {}",
            "  ],",
            "  \"b\": {",
            "    \"c\": null,",
            "    \"d\": []",
            "  },",
            "  \"e\": \"x\\ny\"",
            "}",
        ];
        assert_eq!(d.len(), expected.len());
        assert_eq!(texts(&d.lines(0, 100)), expected);
        for start in 0..expected.len() {
            for count in 0..4 {
                let end = (start + count).min(expected.len());
                assert_eq!(texts(&d.lines(start, count)), expected[start..end]);
            }
        }
        assert_eq!(d.text(), expected.join("\n"));
    }

    #[test]
    fn paths() {
        let d = doc(r#"{"a": [1, {"b c": null}], "d": {}}"#);
        // {
        //   "a": [
        //     1,
        //     {
        //       "b c": null
        //     }
        //   ],
        //   "d": {}
        // }
        let a = TableKey::Str("a".to_string());
        let expected = vec![
            vec![],
            vec![a.clone()],
            vec![a.clone(), TableKey::Int(0)],
            vec![a.clone(), TableKey::Int(1)],
            vec![
                a.clone(),
                TableKey::Int(1),
                TableKey::Str("b c".to_string()),
            ],
            vec![a.clone(), TableKey::Int(1)],
            vec![a.clone()],
            vec![TableKey::Str("d".to_string())],
            vec![],
            vec![],
        ];
        for (line, path) in expected.iter().enumerate() {
            assert_eq!(&d.path_at(line), path, "line {line}");
        }
        assert_eq!(doc("[]").path_at(0), vec![]);
        assert_eq!(doc("3").path_at(0), vec![]);
        assert_eq!(doc(r#""x\ny""#).path_at(1), vec![]);
    }

    #[test]
    fn recenter_cycles_center_top_bottom() {
        let mut p = RawViewPanel::default();
        p.resize(Region::new(Point::ZERO, Point::new(5, 20)));
        let json = format!("[{}]", vec!["1"; 30].join(","));
        p.update(Arc::new(doc(&json)), RawViewState::default());
        for _ in 0..15 {
            p.do_action(RawViewAction::Down);
        }
        for offset in [13, 15, 11, 13] {
            p.do_action(RawViewAction::Recenter);
            assert_eq!((p.cursor, p.offset.y), (15, offset));
        }
        // Any other action starts the cycle over.
        p.do_action(RawViewAction::Recenter);
        p.do_action(RawViewAction::Left);
        p.do_action(RawViewAction::Recenter);
        assert_eq!(p.offset.y, 13);
        p.do_action(RawViewAction::Recenter);
        p.reset_recenter();
        p.do_action(RawViewAction::Recenter);
        assert_eq!(p.offset.y, 13);
    }

    #[test]
    fn recenter_stays_in_range() {
        let mut p = RawViewPanel::default();
        p.resize(Region::new(Point::ZERO, Point::new(5, 20)));
        let json = format!("[{}]", vec!["1"; 30].join(","));
        p.update(Arc::new(doc(&json)), RawViewState::default());
        p.do_action(RawViewAction::Down);
        for offset in [0, 1, 0] {
            p.do_action(RawViewAction::Recenter);
            assert_eq!((p.cursor, p.offset.y), (1, offset));
        }
        // 32 lines: the view can't scroll past the last one.
        p.do_action(RawViewAction::LastLine);
        p.do_action(RawViewAction::Up);
        for offset in [27, 27, 26] {
            p.do_action(RawViewAction::Recenter);
            assert_eq!((p.cursor, p.offset.y), (30, offset));
        }
    }

    #[test]
    fn search_centers_match_lines_off_screen() {
        let mut nav = RawViewNav::default();
        nav.set_size(Point::new(10, 20));
        nav.begin(102, RawViewState::default());
        nav.show_search_match(Some((Point::new(50, 2), 2)));
        assert_eq!((nav.cursor, nav.offset.y), (50, 45));
        // Visible: no scrolling.
        nav.show_search_match(Some((Point::new(53, 2), 2)));
        assert_eq!((nav.cursor, nav.offset.y), (53, 45));
        // Not past the end.
        nav.show_search_match(Some((Point::new(101, 0), 1)));
        assert_eq!((nav.cursor, nav.offset.y), (101, 92));
        // Horizontally, scroll only as far as necessary.
        nav.show_search_match(Some((Point::new(101, 100), 6)));
        assert_eq!(nav.offset.x, 86);
        nav.show_search_match(Some((Point::new(101, 95), 6)));
        assert_eq!(nav.offset.x, 86);
        nav.show_search_match(Some((Point::new(101, 2), 6)));
        assert_eq!(nav.offset.x, 2);
        // The start of a match wider than the screen stays visible.
        nav.show_search_match(Some((Point::new(101, 100), 50)));
        assert_eq!(nav.offset.x, 100);
    }

    #[test]
    fn search_in_the_document() {
        let d = doc(r#"{"ab": ["xab", "AB"]}"#);
        // {
        //   "ab": [
        //     "xab",
        //     "AB"
        //   ]
        // }
        let m = Matcher::new("ab");
        assert_eq!(
            d.search(&m, Point::new(-1, -1), true),
            Some(Point::new(1, 3))
        );
        assert_eq!(d.search(&m, Point::new(1, 4), true), Some(Point::new(2, 6)));
        assert_eq!(d.search(&m, Point::new(2, 7), true), Some(Point::new(3, 5)));
        assert_eq!(d.search(&m, Point::new(3, 6), true), None);
        let last = Point::new(i32::MAX, i32::MAX);
        assert_eq!(d.search(&m, last, false), Some(Point::new(3, 5)));
        assert_eq!(
            d.search(&m, Point::new(3, -1), false),
            Some(Point::new(2, 6))
        );
        assert_eq!(
            d.search(&Matcher::new("AB"), last, false),
            Some(Point::new(3, 5))
        );
        assert_eq!(d.search(&Matcher::new("aB"), last, false), None);
    }

    #[test]
    fn cursor_scrolls() {
        let mut p = RawViewPanel::default();
        p.resize(Region::new(Point::ZERO, Point::new(3, 20)));
        p.update(Arc::new(doc("[1, 2, 3, 4, 5]")), RawViewState::default());
        for _ in 0..4 {
            p.do_action(RawViewAction::Down);
        }
        assert_eq!((p.cursor, p.offset.y), (4, 2));
        p.do_action(RawViewAction::LastLine);
        assert_eq!((p.cursor, p.offset.y), (6, 4));
        p.do_action(RawViewAction::PrevPage);
        assert_eq!((p.cursor, p.offset.y), (3, 1));
        p.do_action(RawViewAction::FirstLine);
        assert_eq!((p.cursor, p.offset.y), (0, 0));
        p.do_action(RawViewAction::Up);
        assert_eq!((p.cursor, p.offset.y), (0, 0));
        let path = |p: &RawViewPanel| p.doc.as_ref().unwrap().path_at(p.cursor as usize);
        assert_eq!(path(&p), vec![]);
        p.do_action(RawViewAction::Down);
        assert_eq!(path(&p), vec![TableKey::Int(0)]);
    }

    #[test]
    fn draws_cursor() {
        let size = Point::new(3, 12);
        let mut p = RawViewPanel::default();
        p.resize(Region::new(Point::ZERO, size));
        p.update(Arc::new(doc("[10, 2]")), RawViewState::default());
        p.do_action(RawViewAction::Down);
        let reversed = |p: &RawViewPanel| -> Vec<String> {
            let mut screen = Screen::new(size);
            p.draw(&mut screen);
            screen
                .rows()
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|c| if c.attr == A_REVERSE { '#' } else { '.' })
                        .collect()
                })
                .collect()
        };
        assert_eq!(reversed(&p), ["............"; 3]);
        p.active = true;
        assert_eq!(
            reversed(&p),
            ["............", "..###.......", "............"]
        );
    }

    #[test]
    fn scalars() {
        assert_eq!(texts(&doc("null").lines(0, 5)), ["null"]);
        assert_eq!(texts(&doc("[]").lines(0, 5)), ["[]"]);
        assert_eq!(
            texts(&doc("12345678901234567890123").lines(0, 5)),
            ["12345678901234567890123"]
        );
    }

    #[test]
    fn highlighting() {
        let d = doc(r#"{"k": "v"}"#);
        assert_eq!(
            d.lines(1, 1)[0],
            vec![
                ("  ".to_string(), A_NORMAL),
                ("\"k\"".to_string(), ATTR_KEY),
                (":".to_string(), ATTR_PUNCT),
                (" ".to_string(), A_NORMAL),
                ("\"v\"".to_string(), ATTR_STRING),
            ]
        );
    }

    #[test]
    fn plain_string() {
        let d = doc(r#""a\tb \"q\"\r\n\u001b[31m\u009b\n""#);
        assert_eq!(d.len(), 3);
        assert_eq!(
            texts(&d.lines(0, 5)),
            ["a       b \"q\"", "^[[31m<U+009B>", ""]
        );
        assert_eq!(d.lines(0, 1)[0][0].1, A_NORMAL);
        assert_eq!(d.text(), "a\tb \"q\"\r\n\x1b[31m\u{9b}\n");
    }

    #[test]
    fn control_chars_in_json() {
        let d = doc(r#"["\u007f\u0085"]"#);
        assert_eq!(texts(&d.lines(1, 1)), ["  \"^?<U+0085>\""]);
        assert_eq!(d.text(), "[\n  \"\u{7f}\u{85}\"\n]");
    }
}
