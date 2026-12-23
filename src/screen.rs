//! A curses-like character buffer and rectangular regions on it.
//!
//! Drawing overwrites: `putstr` replaces the cells it covers and leaves the
//! rest of the line untouched. Anything outside the screen or region is
//! clipped (unlike curses `addstr`, nothing wraps to the next line).

use crate::point::Point;

use std::ops::BitOr;

/// A color, by number or as 24-bit RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    /// One of the terminal's 256 colors.
    Ansi(u8),
    /// A 24-bit color.
    Rgb(u8, u8, u8),
}

/// Text style of a cell: flags (bold, dim, ...), foreground and background
/// color. Combine styles with `|`, e.g. `A_BOLD | color_pair(COLOR_RED)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attr {
    /// A combination of the `FLAG_*` bits.
    pub flags: u8,
    /// Foreground color (one of the terminal's 256), `None` for the default.
    pub fg: Option<u8>,
    /// Background color, `None` for the default.
    pub bg: Option<Color>,
}

const FLAG_BOLD: u8 = 1 << 0;
const FLAG_DIM: u8 = 1 << 1;
const FLAG_UNDERLINE: u8 = 1 << 2;
const FLAG_REVERSE: u8 = 1 << 3;

const fn flag(flags: u8) -> Attr {
    Attr {
        flags,
        fg: None,
        bg: None,
    }
}

pub const A_NORMAL: Attr = flag(0);
pub const A_BOLD: Attr = flag(FLAG_BOLD);
pub const A_DIM: Attr = flag(FLAG_DIM);
pub const A_UNDERLINE: Attr = flag(FLAG_UNDERLINE);
pub const A_REVERSE: Attr = flag(FLAG_REVERSE);

pub const COLOR_RED: u8 = 1;
pub const COLOR_GREEN: u8 = 2;
pub const COLOR_YELLOW: u8 = 3;
pub const COLOR_BLUE: u8 = 4;
pub const COLOR_MAGENTA: u8 = 5;

/// Style selecting the given foreground color.
pub const fn color_pair(color: u8) -> Attr {
    Attr {
        fg: Some(color),
        ..A_NORMAL
    }
}

impl Attr {
    /// Whether all flags of `other` are set (its colors are ignored).
    pub const fn contains(self, other: Attr) -> bool {
        self.flags & other.flags == other.flags
    }
}

/// Union of the flags; a color set in the right operand replaces the left
/// one.
impl BitOr for Attr {
    type Output = Attr;

    fn bitor(self, rhs: Attr) -> Attr {
        Attr {
            flags: self.flags | rhs.flags,
            fg: rhs.fg.or(self.fg),
            bg: rhs.bg.or(self.bg),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub attr: Attr,
}

const BLANK: Cell = Cell {
    ch: ' ',
    attr: A_NORMAL,
};

/// The whole screen.
#[derive(Clone, Debug, Default)]
pub struct Screen {
    size: Point,
    rows: Vec<Vec<Cell>>,
}

impl Screen {
    pub fn new(size: Point) -> Screen {
        let mut screen = Screen::default();
        screen.resize(size);
        screen
    }

    pub fn size(&self) -> Point {
        self.size
    }

    pub fn resize(&mut self, size: Point) {
        if size != self.size {
            self.size = size;
            self.rows = vec![vec![BLANK; size.x.max(0) as usize]; size.y.max(0) as usize];
        }
    }

    pub fn erase(&mut self) {
        for row in &mut self.rows {
            row.fill(BLANK);
        }
    }

    pub fn rows(&self) -> &[Vec<Cell>] {
        &self.rows
    }

    /// The text content of each line.
    pub fn lines(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| row.iter().map(|c| c.ch).collect())
            .collect()
    }

    pub fn putstr(&mut self, pos: Point, s: &[char], attr: Attr) {
        let len = s.len() as i32;
        if !(self.size.y > pos.y && pos.y >= 0 && self.size.x > pos.x && pos.x > -len) {
            return;
        }
        let start = (-pos.x).max(0) as usize;
        let end = len.min(self.size.x - pos.x) as usize;
        let x = pos.x.max(0) as usize;
        let row = &mut self.rows[pos.y as usize];
        for (cell, &ch) in row[x..].iter_mut().zip(&s[start..end]) {
            *cell = Cell { ch, attr };
        }
    }

    /// The cells of line `pos.y` from column `pos.x` on, clipped to the screen.
    fn span_mut(&mut self, pos: Point, width: i32) -> &mut [Cell] {
        if !(self.size.y > pos.y && pos.y >= 0 && self.size.x > pos.x && pos.x > -width) {
            return &mut [];
        }
        let x = pos.x.max(0);
        let n = self.size.x.min(width - (-pos.x).max(0));
        let end = (x + n).min(self.size.x);
        &mut self.rows[pos.y as usize][x as usize..end.max(x) as usize]
    }

    pub fn chgat(&mut self, pos: Point, width: i32, attr: Attr) {
        for cell in self.span_mut(pos, width) {
            cell.attr = attr;
        }
    }

    /// Like [`Screen::chgat`], but only replaces the background color and
    /// keeps the rest of each cell's style.
    pub fn set_background(&mut self, pos: Point, width: i32, color: Color) {
        for cell in self.span_mut(pos, width) {
            cell.attr.bg = Some(color);
        }
    }

    /// Mark a search match: give it the background `color`, and turn off
    /// reverse video so that the color shows on the cursor as well.
    pub fn highlight(&mut self, pos: Point, width: i32, color: Color) {
        for cell in self.span_mut(pos, width) {
            cell.attr.bg = Some(color);
            cell.attr.flags &= !FLAG_REVERSE;
        }
    }
}

/// A rectangular part of the screen.
///
/// Coordinates passed to the drawing functions are relative to `pos`,
/// shifted by `offset` (which is used for scrolling).
/// Everything outside of the rectangle is clipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Region {
    pub pos: Point,
    pub size: Point,
    pub offset: Point,
}

impl Region {
    pub fn new(pos: Point, size: Point) -> Region {
        Region {
            pos,
            size,
            offset: Point::ZERO,
        }
    }

    /// A sub-region relative to this region's (unscrolled) origin.
    pub fn sub(&self, pos: Point, size: Point) -> Region {
        Region::new(self.pos + pos, size)
    }

    pub fn with_offset(self, offset: Point) -> Region {
        Region { offset, ..self }
    }

    pub fn height(&self) -> i32 {
        self.size.y
    }

    pub fn width(&self) -> i32 {
        self.size.x
    }

    pub fn putstr(&self, screen: &mut Screen, pos: Point, s: &str, attr: Attr) {
        let chars: Vec<char> = s.chars().collect();
        self.putstr_chars(screen, pos, &chars, attr);
    }

    pub fn putstr_chars(&self, screen: &mut Screen, pos: Point, s: &[char], attr: Attr) {
        let p = pos - self.offset;
        let len = s.len() as i32;
        if self.size.y > p.y && p.y >= 0 && self.size.x > p.x && p.x > -len {
            let start = (-p.x).max(0) as usize;
            let end = len.min(self.size.x - p.x) as usize;
            screen.putstr(self.pos + p.with_x(p.x.max(0)), &s[start..end], attr);
        }
    }

    /// Screen position and width of `width` cells at `pos`, clipped to the
    /// region; `None` if nothing is visible.
    fn clip_span(&self, pos: Point, width: i32) -> Option<(Point, i32)> {
        let p = pos - self.offset;
        (self.size.y > p.y && p.y >= 0 && self.size.x > p.x && p.x > -width).then(|| {
            (
                self.pos + p.with_x(p.x.max(0)),
                self.size.x.min(width - (-p.x).max(0)),
            )
        })
    }

    pub fn chgat(&self, screen: &mut Screen, pos: Point, width: i32, attr: Attr) {
        if let Some((p, w)) = self.clip_span(pos, width) {
            screen.chgat(p, w, attr);
        }
    }

    /// Like [`Region::chgat`], but only replaces the background color.
    pub fn set_background(&self, screen: &mut Screen, pos: Point, width: i32, color: Color) {
        if let Some((p, w)) = self.clip_span(pos, width) {
            screen.set_background(p, w, color);
        }
    }

    /// Like [`Screen::highlight`], clipped to the region.
    pub fn highlight(&self, screen: &mut Screen, pos: Point, width: i32, color: Color) {
        if let Some((p, w)) = self.clip_span(pos, width) {
            screen.highlight(p, w, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn putstr_overwrites() {
        let mut screen = Screen::new(Point::new(1, 6));
        let region = Region::new(Point::ZERO, screen.size());
        region.putstr(&mut screen, Point::new(0, 0), "abc", A_NORMAL);
        region.putstr(&mut screen, Point::new(0, 1), "xy", A_NORMAL);
        assert_eq!(screen.lines(), vec!["axy   "]);
        region.putstr(&mut screen, Point::new(0, -1), "123", A_NORMAL);
        assert_eq!(screen.lines(), vec!["23y   "]);
        region.putstr(&mut screen, Point::new(0, 4), "XYZ", A_NORMAL);
        assert_eq!(screen.lines(), vec!["23y XY"]);
    }

    #[test]
    fn putstr_leaves_text_outside_region() {
        let mut screen = Screen::new(Point::new(1, 6));
        Region::new(Point::ZERO, screen.size()).putstr(
            &mut screen,
            Point::ZERO,
            "abcdef",
            A_NORMAL,
        );
        Region::new(Point::new(0, 1), Point::new(1, 2)).putstr(
            &mut screen,
            Point::ZERO,
            "xyz",
            A_NORMAL,
        );
        assert_eq!(screen.lines(), vec!["axydef"]);
    }

    #[test]
    fn region_clips() {
        let mut screen = Screen::new(Point::new(2, 8));
        let region = Region::new(Point::new(1, 2), Point::new(1, 3)).with_offset(Point::new(0, 1));
        region.putstr(&mut screen, Point::new(0, 0), "abcdef", A_NORMAL);
        assert_eq!(screen.lines(), vec!["        ", "  bcd   "]);
        region.putstr(&mut screen, Point::new(1, 0), "abcdef", A_NORMAL);
        assert_eq!(screen.lines(), vec!["        ", "  bcd   "]);
    }

    #[test]
    fn attr_combines() {
        let attr = A_BOLD | color_pair(COLOR_RED) | A_DIM;
        assert_eq!(
            attr,
            Attr {
                flags: FLAG_BOLD | FLAG_DIM,
                fg: Some(COLOR_RED),
                bg: None,
            }
        );
        assert!(attr.contains(A_BOLD | A_DIM));
        assert!(attr.contains(A_NORMAL));
        assert!(!attr.contains(A_BOLD | A_REVERSE));
        // A color on the right replaces one on the left; no color keeps it.
        assert_eq!((attr | color_pair(COLOR_BLUE)).fg, Some(COLOR_BLUE));
        assert_eq!((attr | A_UNDERLINE).fg, Some(COLOR_RED));
        assert_eq!(A_NORMAL | A_NORMAL, Attr::default());
    }

    #[test]
    fn set_background_keeps_style() {
        let mut screen = Screen::new(Point::new(1, 6));
        let region = Region::new(Point::ZERO, screen.size()).with_offset(Point::new(0, 1));
        let attr = A_BOLD | color_pair(COLOR_GREEN);
        region.putstr(&mut screen, Point::new(0, 1), "abcdef", attr);
        region.set_background(&mut screen, Point::new(0, 0), 3, Color::Ansi(236));
        let expected = Attr {
            bg: Some(Color::Ansi(236)),
            ..attr
        };
        let attrs: Vec<Attr> = screen.rows()[0].iter().map(|c| c.attr).collect();
        assert_eq!(attrs, [expected, expected, attr, attr, attr, attr]);
        // Setting another background replaces it.
        region.set_background(&mut screen, Point::new(0, 1), 1, Color::Rgb(1, 2, 3));
        assert_eq!(screen.rows()[0][0].attr.bg, Some(Color::Rgb(1, 2, 3)));
    }
}
