//! Where annotations go when their file says nothing (design 1357, moved
//! from ryucad's drawings, #645 and #662): the boxes and segments a
//! drawing's lint judges, the room a sheet leaves ([`Clearance`]), and
//! the searches that keep a leader's text or a balloon off what is drawn.
//!
//! Every length is in sheet millimetres.

use crate::geom::P;
use crate::item::Item;

/// A view's place on its sheet: its centre, and its drawing's box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub at: P,
    pub bounds: [P; 2],
}

pub(crate) fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

pub(crate) fn addp(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

pub(crate) fn scale(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

pub(crate) fn dotp(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// `a` made unit length; `[1, 0]` for a zero vector.
pub fn unit(a: P) -> P {
    let l = ryu_math::hypot(a[0], a[1]);
    if l > 0.0 {
        [a[0] / l, a[1] / l]
    } else {
        [1.0, 0.0]
    }
}

/// Whether boxes `a` and `b` overlap (not merely touch).
pub fn overlap(a: [P; 2], b: [P; 2]) -> bool {
    a[0][0] < b[1][0] && b[0][0] < a[1][0] && a[0][1] < b[1][1] && b[0][1] < a[1][1]
}

/// Box `b` grown by `d` on every side (shrunk where `d` is negative).
pub fn grow(b: [P; 2], d: f64) -> [P; 2] {
    [[b[0][0] - d, b[0][1] - d], [b[1][0] + d, b[1][1] + d]]
}

/// Whether box `b` lies in `area`, to a micrometre.
pub fn inside(b: [P; 2], area: [P; 2]) -> bool {
    b[0][0] >= area[0][0] - 1e-6
        && b[0][1] >= area[0][1] - 1e-6
        && b[1][0] <= area[1][0] + 1e-6
        && b[1][1] <= area[1][1] + 1e-6
}

/// Whether segments `a` and `b` cross (not merely touch at an end).
pub fn cross(a: [P; 2], b: [P; 2]) -> bool {
    let o = |p: P, q: P, r: P| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2) = (o(a[0], a[1], b[0]), o(a[0], a[1], b[1]));
    let (d3, d4) = (o(b[0], b[1], a[0]), o(b[0], b[1], a[1]));
    let eps = 1e-9;
    ((d1 > eps && d2 < -eps) || (d1 < -eps && d2 > eps))
        && ((d3 > eps && d4 < -eps) || (d3 < -eps && d4 > eps))
}

/// Whether segment `s` enters box `b`'s inside.
pub fn hits(s: [P; 2], b: [P; 2]) -> bool {
    let inb = |p: P| p[0] > b[0][0] && p[0] < b[1][0] && p[1] > b[0][1] && p[1] < b[1][1];
    if inb(s[0]) || inb(s[1]) {
        return true;
    }
    let c = [b[0], [b[1][0], b[0][1]], b[1], [b[0][0], b[1][1]]];
    (0..4).any(|i| cross(s, [c[i], c[(i + 1) % 4]]))
}

/// What an annotation placed before takes: its text boxes and its lines.
#[derive(Clone, Copy, Debug)]
pub struct Placed<'s> {
    pub boxes: &'s [[P; 2]],
    pub lines: &'s [[P; 2]],
}

/// What a default place keeps clear of, as the lint judges it (#645,
/// #662): every view's stroked curves, the annotations placed before, and
/// the drawing area clear of its keep-out boxes.
pub struct Clearance<'s> {
    curves: Vec<([P; 2], [P; 2])>,
    placed: Vec<Placed<'s>>,
    area: [P; 2],
    keep_out: &'s [[P; 2]],
}

impl<'s> Clearance<'s> {
    /// The room `views`' items leave: their stroked paths, as segments
    /// with their boxes (the lint's "view's lines").
    pub fn new<'i>(
        views: impl IntoIterator<Item = &'i Item>,
        placed: Vec<Placed<'s>>,
        area: [P; 2],
        keep_out: &'s [[P; 2]],
    ) -> Clearance<'s> {
        let curves = views
            .into_iter()
            .filter_map(|it| match it {
                Item::Path {
                    path,
                    stroke: Some(_),
                    ..
                } => Some(path.points()),
                _ => None,
            })
            .flat_map(|pts| {
                pts.windows(2)
                    .map(|w| {
                        let lo = [w[0][0].min(w[1][0]), w[0][1].min(w[1][1])];
                        let hi = [w[0][0].max(w[1][0]), w[0][1].max(w[1][1])];
                        ([w[0], w[1]], [lo, hi])
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        Clearance {
            curves,
            placed,
            area,
            keep_out,
        }
    }

    /// Whether `boxes` lie in the area over no curve and no placed text or
    /// line, and `leaders` cross no placed text.
    pub fn clear(&self, boxes: &[[P; 2]], leaders: &[[P; 2]]) -> bool {
        boxes.iter().all(|b| {
            if !inside(*b, self.area) || self.keep_out.iter().any(|k| overlap(*b, *k)) {
                return false;
            }
            let tb = grow(*b, -0.2);
            self.curves
                .iter()
                // A segment's box first: most are nowhere near.
                .all(|(l, lb)| !overlap(*lb, tb) || !hits(*l, tb))
                && self.placed.iter().all(|a| {
                    a.boxes.iter().all(|x| !overlap(tb, *x))
                        && a.lines.iter().all(|l| !hits(*l, tb))
                })
        }) && leaders.iter().all(|l| {
            self.placed
                .iter()
                .all(|a| a.boxes.iter().all(|x| !hits(*l, *x)))
        })
    }
}

/// How far from `tip` the corners of `bounds` reach, `past` added.
fn reach(bounds: [P; 2], tip: P, past: f64) -> f64 {
    let [lo, hi] = bounds;
    [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]]
        .iter()
        .map(|q| ryu_math::hypot(q[0] - tip[0], q[1] - tip[1]))
        .fold(0.0, f64::max)
        + past
}

/// Where text on a leader from `tip` goes when its annotation says nothing
/// (#662): `first`, where it always went, when `clear`; else the nearest
/// place turned from it by 10° steps to 80° either way and on by 4 mm,
/// until 20 mm past the view's box, that is `clear`; else `first`.
pub fn leader(view: &View, tip: P, first: P, clear: impl Fn(P) -> bool) -> P {
    let d0 = sub(first, tip);
    let start = ryu_math::hypot(d0[0], d0[1]);
    if start < 1e-9 || clear(first) {
        return first;
    }
    let dir = scale(d0, 1.0 / start);
    let reach = reach(view.bounds, tip, 20.0);
    let mut d = start;
    while d <= reach.max(start) {
        for k in 0..=16 {
            // 0, +10°, -10°, +20°, … ±80°.
            let turn =
                f64::from((k + 1) / 2) * 10.0f64.to_radians() * if k % 2 == 1 { 1.0 } else { -1.0 };
            let (s, co) = ryu_math::sin_cos(turn);
            let t = addp(
                tip,
                scale([co * dir[0] - s * dir[1], s * dir[0] + co * dir[1]], d),
            );
            if clear(t) {
                return t;
            }
        }
        d += 4.0;
    }
    first
}

/// Where a balloon of radius `r` on a leader to `tip` goes when its file
/// says nothing (#645): the nearest place, out along unit `away` through
/// the tip and turned from that by 5° steps up to 40° either way, whose circle
/// and leader are clear of `room`. Where none is, 18 mm out from the tip.
pub fn balloon(room: &Clearance, view: &View, tip: P, away: P, r: f64) -> P {
    let first = addp(tip, scale(away, 18.0));
    let clear = |c: P| {
        let b = [[c[0] - r, c[1] - r], [c[0] + r, c[1] + r]];
        room.clear(&[b], &[[addp(c, scale(unit(sub(tip, c)), r)), tip]])
    };
    // Far enough to leave the view's box by two radii, from the tip.
    let reach = reach(view.bounds, tip, 2.0 * r);
    let mut t = 18.0;
    while t <= reach.max(18.0) {
        for k in 0..=16 {
            // 0, +5°, -5°, +10°, … ±40°.
            let turn =
                f64::from((k + 1) / 2) * 5.0f64.to_radians() * if k % 2 == 1 { 1.0 } else { -1.0 };
            let (s, co) = ryu_math::sin_cos(turn);
            let d = [co * away[0] - s * away[1], s * away[0] + co * away[1]];
            let c = addp(tip, scale(d, t));
            if clear(c) {
                return c;
            }
        }
        t += r / 2.0;
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Path;
    use crate::style::{LineKind, Standard};

    fn line(a: P, b: P) -> Item {
        Item::Path {
            path: Path::polyline(&[a, b], false),
            stroke: Some(Standard::Asme.stroke(LineKind::Visible)),
            fill: None,
        }
    }

    #[test]
    fn boxes_and_segments_meet_as_the_lint_judges() {
        let b = [[0.0, 0.0], [10.0, 10.0]];
        assert!(overlap(b, [[5.0, 5.0], [20.0, 20.0]]));
        assert!(!overlap(b, [[10.0, 0.0], [20.0, 10.0]]));
        assert_eq!(grow(b, 1.0), [[-1.0, -1.0], [11.0, 11.0]]);
        assert!(inside(b, [[0.0, 0.0], [10.0, 10.0]]));
        assert!(!inside(b, [[0.0, 0.0], [9.0, 10.0]]));
        assert!(hits([[-5.0, 5.0], [15.0, 5.0]], b));
        assert!(!hits([[-5.0, 15.0], [15.0, 15.0]], b));
        assert!(!cross([[0.0, 0.0], [1.0, 0.0]], [[1.0, 0.0], [1.0, 1.0]]));
        assert_eq!(unit([0.0, 0.0]), [1.0, 0.0]);
    }

    #[test]
    fn a_leader_turns_off_a_line_in_its_way_and_a_balloon_off_a_placed_box() {
        let items = [line([0.0, 20.0], [15.0, 20.0])];
        let taken = [[[30.0, 0.0], [60.0, 14.0]]];
        let room = Clearance::new(
            &items,
            vec![Placed {
                boxes: &taken,
                lines: &[],
            }],
            [[0.0, 0.0], [200.0, 200.0]],
            &[],
        );
        let view = View {
            at: [10.0, 10.0],
            bounds: [[0.0, 0.0], [20.0, 20.0]],
        };
        // Text straight up from the tip would sit on the line at y = 20.
        let tip = [10.0, 10.0];
        let boxed = |t: P| [[t[0] - 2.0, t[1] - 2.0], [t[0] + 2.0, t[1] + 2.0]];
        let t = leader(&view, tip, [10.0, 20.0], |t| {
            room.clear(&[boxed(t)], &[[tip, t]])
        });
        assert!(room.clear(&[boxed(t)], &[[tip, t]]));
        assert_ne!(t, [10.0, 20.0]);
        let c = balloon(&room, &view, [20.0, 10.0], [1.0, 0.0], 4.0);
        assert_ne!(c, [38.0, 10.0]);
        assert!(room.clear(&[[[c[0] - 4.0, c[1] - 4.0], [c[0] + 4.0, c[1] + 4.0]]], &[]));
    }
}
