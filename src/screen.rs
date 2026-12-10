//! A curses-like character buffer and rectangular regions on it.
//!
//! Drawing overwrites: `putstr` replaces the cells it covers and leaves the
//! rest of the line untouched. Anything outside the screen or region is
//! clipped (unlike curses `addstr`, nothing wraps to the next line).

use crate::point::Point;

pub type Attr = u32;

pub const A_NORMAL: Attr = 0;
pub const A_BOLD: Attr = 1 << 0;
pub const A_DIM: Attr = 1 << 1;
pub const A_UNDERLINE: Attr = 1 << 2;
pub const A_REVERSE: Attr = 1 << 3;
const COLOR_SHIFT: u32 = 8;
const COLOR_MASK: Attr = 0xff << COLOR_SHIFT;

pub const COLOR_RED: u8 = 1;
pub const COLOR_GREEN: u8 = 2;
pub const COLOR_YELLOW: u8 = 3;
pub const COLOR_BLUE: u8 = 4;
pub const COLOR_MAGENTA: u8 = 5;

/// Attribute selecting the given foreground color.
pub const fn color_pair(color: u8) -> Attr {
    (color as Attr) << COLOR_SHIFT
}

/// Foreground color of an attribute, 0 for the default.
pub const fn pair_number(attr: Attr) -> u8 {
    ((attr & COLOR_MASK) >> COLOR_SHIFT) as u8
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

    pub fn chgat(&mut self, pos: Point, width: i32, attr: Attr) {
        if !(self.size.y > pos.y && pos.y >= 0 && self.size.x > pos.x && pos.x > -width) {
            return;
        }
        let x = pos.x.max(0);
        let n = self.size.x.min(width - (-pos.x).max(0));
        let end = (x + n).min(self.size.x);
        for cell in &mut self.rows[pos.y as usize][x as usize..end.max(x) as usize] {
            cell.attr = attr;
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

    pub fn chgat(&self, screen: &mut Screen, pos: Point, width: i32, attr: Attr) {
        let p = pos - self.offset;
        if self.size.y > p.y && p.y >= 0 && self.size.x > p.x && p.x > -width {
            screen.chgat(
                self.pos + p.with_x(p.x.max(0)),
                self.size.x.min(width - (-p.x).max(0)),
                attr,
            );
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
        region.putstr(&mut screen, Point::new(0, 0), "abc", 0);
        region.putstr(&mut screen, Point::new(0, 1), "xy", 0);
        assert_eq!(screen.lines(), vec!["axy   "]);
        region.putstr(&mut screen, Point::new(0, -1), "123", 0);
        assert_eq!(screen.lines(), vec!["23y   "]);
        region.putstr(&mut screen, Point::new(0, 4), "XYZ", 0);
        assert_eq!(screen.lines(), vec!["23y XY"]);
    }

    #[test]
    fn putstr_leaves_text_outside_region() {
        let mut screen = Screen::new(Point::new(1, 6));
        Region::new(Point::ZERO, screen.size()).putstr(&mut screen, Point::ZERO, "abcdef", 0);
        Region::new(Point::new(0, 1), Point::new(1, 2)).putstr(&mut screen, Point::ZERO, "xyz", 0);
        assert_eq!(screen.lines(), vec!["axydef"]);
    }

    #[test]
    fn region_clips() {
        let mut screen = Screen::new(Point::new(2, 8));
        let region = Region::new(Point::new(1, 2), Point::new(1, 3)).with_offset(Point::new(0, 1));
        region.putstr(&mut screen, Point::new(0, 0), "abcdef", 0);
        assert_eq!(screen.lines(), vec!["        ", "  bcd   "]);
        region.putstr(&mut screen, Point::new(1, 0), "abcdef", 0);
        assert_eq!(screen.lines(), vec!["        ", "  bcd   "]);
    }
}
