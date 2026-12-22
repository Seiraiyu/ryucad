//! Design for assembly (ryueda 16.E, design 1360's placement and
//! assembly): a part's axis and how two parts' bodies face.
//!
//! Facing is judged in each part's own frame. A part turned by a quarter
//! turn keeps the board's frame, read off its placed shapes exactly; any
//! other turn maps the other part's body into this one's frame with
//! `ryu_math` and rounds to the nanometre (the design's stated
//! approximation of facing; the distance a check measures stays exact).

use crate::board::rules::Facing;
use ryu_board::geom::{Point, Rect};

/// A part's ends lie along its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Both,
}

impl Axis {
    fn swapped(self) -> Axis {
        match self {
            Axis::X => Axis::Y,
            Axis::Y => Axis::X,
            Axis::Both => Axis::Both,
        }
    }
}

/// A part's body box and axis in its own frame, and that frame: turned
/// by `mdeg` (millidegrees, counter-clockwise) about `centre`. A frame
/// with `mdeg` 0 is the board's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub body: Rect,
    pub axis: Axis,
    pub mdeg: i64,
    pub centre: Point,
    /// The body's corners on the board, for mapping into another frame.
    pub corners: Vec<Point>,
}

impl Frame {
    /// A part in the board's frame.
    pub fn plain(body: Rect, axis: Axis) -> Frame {
        Frame {
            body,
            axis,
            mdeg: 0,
            centre: Point::ORIGIN,
            corners: corners(body),
        }
    }
}

fn corners(r: Rect) -> Vec<Point> {
    vec![
        r.min,
        Point::new(r.max.x, r.min.y),
        r.max,
        Point::new(r.min.x, r.max.y),
    ]
}

/// Through a two-pin part's pads, else along its courtyard's longer side.
pub fn axis_of(pads: &[Point], courtyard: Rect) -> Axis {
    if let [a, b] = pads {
        let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        if dx != dy {
            return if dx > dy { Axis::X } else { Axis::Y };
        }
    }
    let (w, h) = (
        courtyard.max.x - courtyard.min.x,
        courtyard.max.y - courtyard.min.y,
    );
    match w.cmp(&h) {
        std::cmp::Ordering::Greater => Axis::X,
        std::cmp::Ordering::Less => Axis::Y,
        std::cmp::Ordering::Equal => Axis::Both,
    }
}

/// `p` turned by `-mdeg` about `c`, to the nanometre.
fn unturn(p: Point, c: Point, mdeg: i64) -> Point {
    let t = -(mdeg as f64) / 1000.0 * core::f64::consts::PI / 180.0;
    let (s, co) = ryu_math::sin_cos(t);
    let (dx, dy) = ((p.x - c.x) as f64, (p.y - c.y) as f64);
    Point::new(
        c.x + (dx * co - dy * s).round() as i64,
        c.y + (dx * s + dy * co).round() as i64,
    )
}

fn bbox(ps: impl IntoIterator<Item = Point>) -> Rect {
    let mut it = ps.into_iter();
    let first = it.next().unwrap_or(Point::ORIGIN);
    it.fold(Rect::of_point(first), Rect::with)
}

/// A placed part's frame from its body's outline points and its pads' centres,
/// on the board, and its turn. A quarter turn keeps the board's frame.
pub fn frame_of(body: &[Point], pads: &[Point], rotation_mdeg: i64) -> Frame {
    let mdeg = rotation_mdeg.rem_euclid(360_000);
    if mdeg % 90_000 == 0 {
        let r = bbox(body.iter().copied());
        return Frame::plain(r, axis_of(pads, r));
    }
    let board = bbox(body.iter().copied());
    let centre = Point::new(
        board.min.x + (board.max.x - board.min.x) / 2,
        board.min.y + (board.max.y - board.min.y) / 2,
    );
    let own = bbox(body.iter().map(|&p| unturn(p, centre, mdeg)));
    let pads: Vec<Point> = pads.iter().map(|&p| unturn(p, centre, mdeg)).collect();
    // The own-frame box's corners, turned back onto the board.
    let back = corners(own)
        .into_iter()
        .map(|p| unturn(p, centre, -mdeg))
        .collect();
    Frame {
        body: own,
        axis: axis_of(&pads, own),
        mdeg,
        centre,
        corners: back,
    }
}

/// The turn a box's placed corners show, in millidegrees: 0 when its
/// sides lie along the board's axes (a quarter turn, exact).
pub fn turn_of(corners: &[Point]) -> i64 {
    let [a, b, ..] = corners else { return 0 };
    if a.x == b.x || a.y == b.y {
        return 0;
    }
    let t = ryu_math::atan2((b.y - a.y) as f64, (b.x - a.x) as f64);
    (t * 180.0 / core::f64::consts::PI * 1000.0).round() as i64
}

/// The gap between two height spans (negative when they overlap), or
/// `None` when either part states no height (ryueda 16.E).
pub fn height_gap(a: Option<(i64, i64)>, b: Option<(i64, i64)>) -> Option<i64> {
    let ((a0, a1), (b0, b1)) = (a?, b?);
    Some((b0 - a1).max(a0 - b1))
}

/// `o`'s body box in `f`'s frame.
fn seen_from(f: &Frame, o: &Frame) -> Rect {
    if f.mdeg == 0 {
        return bbox(o.corners.iter().copied());
    }
    bbox(o.corners.iter().map(|&p| unturn(p, f.centre, f.mdeg)))
}

/// Whether `o` (in `f`'s frame) lies past `f`'s body along `axis`.
fn in_band(body: &Rect, axis: Axis, o: &Rect) -> bool {
    let (lo, hi) = (body.min, body.max);
    match axis {
        Axis::X => o.min.y < hi.y && o.max.y > lo.y && (o.min.x >= hi.x || o.max.x <= lo.x),
        Axis::Y => o.min.x < hi.x && o.max.x > lo.x && (o.min.y >= hi.y || o.max.y <= lo.y),
        Axis::Both => false,
    }
}

/// End to end when each lies in the other's end band, side to side when
/// each lies in the other's side band; anything else is side to end.
pub fn facing(a: &Frame, b: &Frame) -> Facing {
    let (ba, ab) = (seen_from(a, b), seen_from(b, a));
    if in_band(&a.body, a.axis, &ba) && in_band(&b.body, b.axis, &ab) {
        Facing::End
    } else if in_band(&a.body, a.axis.swapped(), &ba) && in_band(&b.body, b.axis.swapped(), &ab) {
        Facing::Side
    } else {
        Facing::SideEnd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::testing::{MM, UM};

    fn bx(x0: i64, y0: i64, x1: i64, y1: i64) -> Rect {
        Rect {
            min: Point::new(x0, y0),
            max: Point::new(x1, y1),
        }
    }

    #[test]
    fn two_resistors_in_a_row_face_end_to_end() {
        // 0603s along x, 1 mm apart in x.
        let a = Frame::plain(bx(0, 0, 1600 * UM, 800 * UM), Axis::X);
        let b = Frame::plain(bx(2600 * UM, 0, 4200 * UM, 800 * UM), Axis::X);
        assert_eq!(facing(&a, &b), Facing::End);
        assert_eq!(facing(&b, &a), Facing::End);
    }

    #[test]
    fn side_by_side_and_corner_to_corner() {
        let a = Frame::plain(bx(0, 0, 1600 * UM, 800 * UM), Axis::X);
        let b = Frame::plain(bx(0, 1800 * UM, 1600 * UM, 2600 * UM), Axis::X);
        assert_eq!(facing(&a, &b), Facing::Side);
        let c = Frame::plain(bx(2600 * UM, 1800 * UM, 4200 * UM, 2600 * UM), Axis::X);
        assert_eq!(facing(&a, &c), Facing::SideEnd);
        // A crossed pair: d's end towards a's side.
        let d = Frame::plain(bx(400 * UM, 1800 * UM, 1200 * UM, 3400 * UM), Axis::Y);
        assert_eq!(facing(&a, &d), Facing::SideEnd);
        assert_eq!(facing(&d, &a), Facing::SideEnd);
    }

    #[test]
    fn a_two_pin_parts_axis_is_through_its_pads() {
        let pads = [Point::new(0, 0), Point::new(0, 2 * MM)];
        assert_eq!(axis_of(&pads, bx(-MM, -MM, MM, 3 * MM)), Axis::Y);
        // Any other part: the courtyard's longer side; a square is both.
        let four = [
            Point::new(0, 0),
            Point::new(MM, 0),
            Point::new(0, MM),
            Point::new(MM, MM),
        ];
        assert_eq!(axis_of(&four, bx(0, 0, 5 * MM, 2 * MM)), Axis::X);
        assert_eq!(axis_of(&four, bx(0, 0, 2 * MM, 2 * MM)), Axis::Both);
    }

    /// A 1.6 × 0.8 mm body along x at `at`, turned by `mdeg`, as placed.
    fn turned(at: Point, mdeg: i64) -> Frame {
        let own = [
            Point::new(-800 * UM, -400 * UM),
            Point::new(800 * UM, -400 * UM),
            Point::new(800 * UM, 400 * UM),
            Point::new(-800 * UM, 400 * UM),
        ];
        let pads = [Point::new(-600 * UM, 0), Point::new(600 * UM, 0)];
        let place = |p: Point| {
            let q = unturn(p, Point::ORIGIN, -mdeg);
            Point::new(q.x + at.x, q.y + at.y)
        };
        let body: Vec<Point> = own.iter().map(|&p| place(p)).collect();
        let pads: Vec<Point> = pads.iter().map(|&p| place(p)).collect();
        frame_of(&body, &pads, mdeg)
    }

    #[test]
    fn a_turned_pair_faces_along_its_own_axis() {
        // Two parts at 45°, 2.5 mm apart along the diagonal: end to end,
        // though their board boxes would say side to end.
        let d = 2500 * UM * 707 / 1000;
        let a = turned(Point::ORIGIN, 45_000);
        let b = turned(Point::new(d, d), 45_000);
        assert_eq!(a.axis, Axis::X);
        assert_eq!(facing(&a, &b), Facing::End);
        // Across the diagonal: side by side.
        let c = turned(Point::new(-d, d), 45_000);
        assert_eq!(facing(&a, &c), Facing::Side);
        // A quarter turn keeps the board's frame and swaps the axis.
        let q = turned(Point::ORIGIN, 90_000);
        assert_eq!((q.mdeg, q.axis), (0, Axis::Y));
    }
}
