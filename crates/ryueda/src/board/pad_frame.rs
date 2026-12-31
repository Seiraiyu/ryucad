//! A pad's own frame (ryueda 16.D's SMT pad rules): its rectangle in its
//! own coordinates, and where and how a track enters it.

use super::shapes::{PadInfo, TrackInfo};
use ryu_board::geom::{Edge, Pen, Point, V};
use ryu_board::shape::Piece;

/// A pad's rectangle in its own frame: centre, half sizes along its own x
/// and y, and its rotation (quarter turns exact, else through ryu-math).
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub at: Point,
    pub half: [i64; 2],
    pub rotation_mdeg: i64,
    /// The pad's narrower side.
    pub narrow_nm: i64,
    /// A circle or an oval: its edge has no corners.
    pub round: bool,
}

/// Which edge a track crosses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// A short edge (any edge of a square pad).
    End,
    /// A long edge.
    Side,
    /// A round pad's edge.
    Round,
}

/// Where and how a track enters a pad.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub side: Side,
    /// The crossing lies within the track's half width of a corner.
    pub corner: bool,
    /// The track's segment's angle off the edge's outward normal,
    /// millidegrees.
    pub off_mdeg: i64,
    /// Where the centreline crosses the pad's outline, board coordinates.
    pub crossing: Point,
    /// The direction away from the pad, along the track, board
    /// coordinates.
    pub out: V,
    /// The index of the track's edge holding the crossing, and whether the
    /// track runs out of the pad from its end (`true`) or its start.
    pub edge: usize,
    pub from_end: bool,
}

pub fn frame(p: &PadInfo) -> Frame {
    let narrow_nm = p.size[0].min(p.size[1]);
    let round = p.copper.parts.iter().any(|part| match &part.piece {
        Piece::Region(r) => {
            let e = r.outer.edges();
            !e.is_empty() && e.iter().all(|x| matches!(x, Edge::Arc(_)))
        }
        Piece::Stroke(s) => matches!(s.pen, Pen::Round(w) if w >= narrow_nm),
        _ => false,
    });
    Frame {
        at: p.at,
        half: [p.size[0] / 2, p.size[1] / 2],
        rotation_mdeg: p.rotation_mdeg,
        narrow_nm,
        round,
    }
}

/// `(x, y)` turned by `mdeg`: exact for quarter turns, else through
/// ryu-math, rounded to the nanometre.
fn turn(x: i64, y: i64, mdeg: i64) -> (i64, i64) {
    match mdeg.rem_euclid(360_000) {
        0 => (x, y),
        90_000 => (-y, x),
        180_000 => (-x, -y),
        270_000 => (y, -x),
        m => {
            let a = m as f64 / 1000.0 * core::f64::consts::PI / 180.0;
            let (s, c) = ryu_math::sin_cos(a);
            let (fx, fy) = (x as f64, y as f64);
            (
                (fx * c - fy * s).round() as i64,
                (fx * s + fy * c).round() as i64,
            )
        }
    }
}

/// A board point in the pad's own coordinates.
pub fn to_own(f: &Frame, q: Point) -> Point {
    let (x, y) = turn(q.x - f.at.x, q.y - f.at.y, -f.rotation_mdeg);
    Point::new(x, y)
}

/// A point in the pad's own coordinates on the board.
pub fn from_own(f: &Frame, q: Point) -> Point {
    let (x, y) = turn(q.x, q.y, f.rotation_mdeg);
    Point::new(f.at.x + x, f.at.y + y)
}

/// Whether a board point lies in the pad's own rectangle.
pub fn holds(f: &Frame, q: Point) -> bool {
    inside(f, to_own(f, q))
}

impl Frame {
    /// Its diameter where it is a circle, which a track leaves by its
    /// circle, not its box (ryueda 27.D, #2215); an oval keeps its box.
    fn circle(&self) -> Option<i64> {
        (self.round && self.half[0] == self.half[1]).then_some(self.narrow_nm)
    }
}

fn inside(f: &Frame, q: Point) -> bool {
    if let Some(d) = f.circle() {
        return 4 * V(q.x as i128, q.y as i128).len2() <= i128::from(d) * i128::from(d);
    }
    q.x.abs() <= f.half[0] && q.y.abs() <= f.half[1]
}

/// The fraction along `a + t·v`, `a` inside the circle of diameter `d`
/// round the origin and its end outside, at which it leaves the circle:
/// `t = (√(b² − ac) − b) / a'` in integers, the root its floor, far finer
/// than the nanometre the crossing is rounded to.
fn leaves(a: Point, v: V, d: i64) -> Option<(i128, i128)> {
    // Doubled, so an odd diameter's radius is whole.
    let own = V(2 * i128::from(a.x), 2 * i128::from(a.y));
    let v2 = V(2 * v.0, 2 * v.1);
    let (vv, b) = (v2.len2(), own.0 * v2.0 + own.1 * v2.1);
    let c = own.len2() - i128::from(d) * i128::from(d);
    let root = (b * b - vv * c).checked_isqrt()?;
    (vv > 0).then_some((root - b, vv))
}

/// How far to its side a track may stray and still lie on a pad's normal
/// (Q2438): 1 µm. Boards drawn on a grid in inches have pads whose centres
/// miss it by a few hundred nanometres, and the jogs that close the gap
/// aren't entries at an angle; no fabricator holds copper to 1 µm.
const ON_NORMAL_NM: i64 = 1_000;

/// Where a track first leaves a pad, from its end inside it: `None`
/// where neither end lies in the pad, or the track never leaves it. An
/// arc is judged by its chord.
pub fn entry(p: &PadInfo, t: &TrackInfo) -> Option<Entry> {
    let f = frame(p);
    let path = super::pairs::edges(t);
    let first = path.first()?;
    let last = path.last()?;
    let (from_end, order): (bool, Vec<usize>) = if inside(&f, to_own(&f, first.start())) {
        (false, (0..path.len()).collect())
    } else if inside(&f, to_own(&f, last.end())) {
        (true, (0..path.len()).rev().collect())
    } else {
        return None;
    };
    let [hx, hy] = f.half;
    for i in order {
        let e = &path[i];
        let (a, b) = if from_end {
            (e.end(), e.start())
        } else {
            (e.start(), e.end())
        };
        let (oa, ob) = (to_own(&f, a), to_own(&f, b));
        if inside(&f, ob) {
            continue;
        }
        // The least fraction along a→b at which it reaches a boundary
        // line it crosses, as num/den, and which axis.
        let (dx, dy) = ((ob.x - oa.x) as i128, (ob.y - oa.y) as i128);
        let mut best: Option<(i128, i128, usize)> = None;
        let mut consider = |num: i128, den: i128, axis: usize| {
            if den <= 0 || num < 0 || num > den {
                return;
            }
            if best.is_none_or(|(n, d, _)| num * d < n * den) {
                best = Some((num, den, axis));
            }
        };
        if dx > 0 {
            consider(hx as i128 - oa.x as i128, dx, 0);
        } else if dx < 0 {
            consider(oa.x as i128 + hx as i128, -dx, 0);
        }
        if dy > 0 {
            consider(hy as i128 - oa.y as i128, dy, 1);
        } else if dy < 0 {
            consider(oa.y as i128 + hy as i128, -dy, 1);
        }
        // A bend may lie outside a circle and inside its box, so the box's
        // crossing isn't asked for.
        let (num, den, axis) = match f.circle() {
            Some(d) => {
                let (num, den) = leaves(oa, V(dx, dy), d)?;
                (num, den, 0)
            }
            None => best?,
        };
        let round_div = |n: i128, d: i128| -> i64 {
            let q = (2 * n + d.signum() * d) / (2 * d);
            q as i64
        };
        let c = Point::new(
            oa.x + round_div(dx * num, den),
            oa.y + round_div(dy * num, den),
        );
        let normal = if axis == 0 {
            V(if dx > 0 { 1 } else { -1 }, 0)
        } else {
            V(0, if dy > 0 { 1 } else { -1 })
        };
        let dir = V(dx, dy);
        let side = if f.round {
            Side::Round
        } else {
            // The edge crossed is short where its own length (the other
            // half size, doubled) is the lesser.
            let other = if axis == 0 { hy } else { hx };
            let along = if axis == 0 { hx } else { hy };
            if other <= along {
                Side::End
            } else {
                Side::Side
            }
        };
        let off_mdeg = if f.round {
            // A circle's normals all meet at its centre, so a line through
            // it, to `ON_NORMAL_NM`, is on one: read off the segment's own
            // end, not the rounded crossing.
            let radius = V(c.x as i128, c.y as i128);
            let own = V(oa.x as i128, oa.y as i128);
            if radius.is_zero() || super::angle::within(dir, own, ON_NORMAL_NM) {
                0
            } else {
                super::angle::mdeg(dir, radius)
            }
        } else {
            // Along the normal where the track strays no further than
            // `ON_NORMAL_NM` to its side over the segment, or between the
            // face and the level of the pad's centre.
            let (across, along, depth) = if axis == 0 {
                (dy.abs(), dx.abs(), hx)
            } else {
                (dx.abs(), dy.abs(), hy)
            };
            let least = i128::from(ON_NORMAL_NM);
            if across <= least || across * i128::from(depth) <= least * along {
                0
            } else {
                super::angle::mdeg(dir, normal)
            }
        };
        let half_w = t.width_nm / 2;
        // Within the half width of a corner, and not covering the face's
        // other corner too: a track as wide as the face it enters squarely
        // covers both, and enters by the face, not a corner.
        let corner = !f.round
            && (hx - c.x.abs()).abs() <= half_w
            && (hy - c.y.abs()).abs() <= half_w
            && hx + c.x.abs() > half_w
            && hy + c.y.abs() > half_w;
        let out = {
            let q = from_own(&f, ob);
            let o = from_own(&f, oa);
            q.minus(o)
        };
        return Some(Entry {
            side,
            corner,
            off_mdeg,
            crossing: from_own(&f, c),
            out,
            edge: i,
            from_end,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    #[test]
    fn a_track_as_wide_as_its_face_enters_by_the_face_not_a_corner() {
        // A 0.2 × 0.8 mm QFN-like pad, entered squarely on its 0.2 mm end
        // by a 0.2 mm track (covering both its corners), and by a 0.1 mm
        // one at the corner.
        let mut s = board(20 * MM, 10 * MM);
        s.smd(
            "u1",
            "1",
            (10 * MM, 5 * MM),
            (200 * UM, 800 * UM),
            Some("a"),
        )
        .track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(10 * MM, 7 * MM), (10 * MM, 5 * MM)],
        )
        .track(
            "t2",
            "a",
            CopperLayer::Top,
            100 * UM,
            &[(10_100_000, 7 * MM), (10_100_000, 5 * MM)],
        );
        s.id = "b".into();
        let pad = &s.pads[0];
        assert!(!entry(pad, &s.tracks[0]).unwrap().corner);
        assert!(entry(pad, &s.tracks[1]).unwrap().corner);
    }

    /// #2215: titan's three round pads, each entered beside its centre
    /// by as much as the source's own track is: the angle is the
    /// circle's, where the box gave 43.705, 43.706 and 8.994 degrees.
    #[test]
    fn a_round_pads_entry_is_at_its_circle() {
        for (d, beside, mdeg) in [
            (430_000, 205_497, 72_901),
            (430_000, 205_502, 72_906),
            (787_400, 76_079, 11_142),
        ] {
            let (cx, cy) = (10 * MM, 5 * MM);
            for turned in [0, 30_000, 90_000] {
                let mut s = board(20 * MM, 10 * MM);
                s.round_smd("u1", "1", (cx, cy), d, Some("a")).track(
                    "t",
                    "a",
                    CopperLayer::Top,
                    100 * UM,
                    &[(cx, cy + beside), (cx + MM, cy + beside)],
                );
                let mut pad = s.pads[0].clone();
                pad.rotation_mdeg = turned;
                let e = entry(&pad, &s.tracks[0]).unwrap();
                assert_eq!(e.side, Side::Round);
                assert!((e.off_mdeg - mdeg).abs() <= 1, "{turned}: {e:?}");
                let r = e.crossing.minus(Point::new(cx, cy)).len2();
                let half = i128::from(d / 2);
                assert!(
                    r >= (half - 2) * (half - 2) && r <= (half + 2) * (half + 2),
                    "{turned}: {e:?}"
                );
            }
        }
    }

    /// A bend inside the circle leaves by the segment after it; one just
    /// outside, still in the circle's box, by the segment before.
    #[test]
    fn a_bend_by_a_round_pads_edge_is_judged_by_the_segment_that_crosses() {
        let (cx, cy, r) = (10 * MM, 5 * MM, 215_000);
        // Out along 45 degrees to a bend `k` each way, then along x.
        let at = |k: i64| {
            let mut s = board(20 * MM, 10 * MM);
            s.round_smd("u1", "1", (cx, cy), 2 * r, Some("a")).track(
                "t",
                "a",
                CopperLayer::Top,
                100 * UM,
                &[(cx, cy), (cx + k, cy + k), (cx + MM, cy + k)],
            );
            entry(&s.pads[0], &s.tracks[0]).unwrap()
        };
        // r / √2 is 152,027.9.
        let (inside, outside) = (at(152_027), at(152_029));
        assert_eq!((inside.edge, outside.edge), (1, 0));
        assert!(inside.off_mdeg > 44_000, "{inside:?}");
        assert_eq!(outside.off_mdeg, 0, "{outside:?}");
    }

    #[test]
    fn an_entry_is_read_in_the_pads_own_frame() {
        let mut s = board(20 * MM, 10 * MM);
        // A 1.0 × 0.6 mm pad turned 90°, so its long side runs along y.
        s.smd_turned(
            "u1",
            "1",
            (10 * MM, 5 * MM),
            (MM, 600 * UM),
            90_000,
            Some("a"),
        )
        // Into its end (now its top edge), straight down the axis.
        .track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(10 * MM, 8 * MM), (10 * MM, 5 * MM)],
        )
        // Into its side at 45°.
        .track(
            "t2",
            "a",
            CopperLayer::Top,
            150 * UM,
            &[(12 * MM, 7 * MM), (10_100_000, 5_100_000)],
        );
        s.id = "b".into();
        let pad = &s.pads[0];
        let e1 = entry(pad, &s.tracks[0]).unwrap();
        assert_eq!((e1.side, e1.corner), (Side::End, false));
        assert_eq!(e1.off_mdeg, 0);
        assert_eq!(e1.crossing, Point::new(10 * MM, 5_500_000));
        assert!(e1.from_end);
        let e2 = entry(pad, &s.tracks[1]).unwrap();
        assert_eq!(e2.side, Side::Side);
        assert_eq!(e2.off_mdeg, 45_000);
        // The pad's narrower side.
        assert_eq!(frame(pad).narrow_nm, 600 * UM);
        // A track with no end in the pad has no entry.
        s.track(
            "t3",
            "a",
            CopperLayer::Top,
            150 * UM,
            &[(2 * MM, 2 * MM), (4 * MM, 2 * MM)],
        );
        assert!(entry(&s.pads[0], &s.tracks[2]).is_none());
    }
}
