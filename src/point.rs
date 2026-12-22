use std::ops::{Add, AddAssign, Sub, SubAssign};

use serde::{Deserialize, Serialize};

/// A position or size on the screen, in (row, column) order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Point {
    pub y: i32,
    pub x: i32,
}

impl Point {
    pub const ZERO: Point = Point { y: 0, x: 0 };

    pub const fn new(y: i32, x: i32) -> Point {
        Point { y, x }
    }

    pub const fn with_x(self, x: i32) -> Point {
        Point { y: self.y, x }
    }

    pub const fn with_y(self, y: i32) -> Point {
        Point { y, x: self.x }
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, that: Point) -> Point {
        Point::new(self.y + that.y, self.x + that.x)
    }
}

impl Sub for Point {
    type Output = Point;
    fn sub(self, that: Point) -> Point {
        Point::new(self.y - that.y, self.x - that.x)
    }
}

impl AddAssign for Point {
    fn add_assign(&mut self, that: Point) {
        *self = *self + that;
    }
}

impl SubAssign for Point {
    fn sub_assign(&mut self, that: Point) {
        *self = *self - that;
    }
}
