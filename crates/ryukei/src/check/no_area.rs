//! Planar faces that enclose no area: no wider than rounding (#2425).
//!
//! A face is judged by its mean width, twice its area over the length of
//! its outline. Both are certified intervals, and a face is named only
//! when the width is certainly at most [`WIDTH`]. Each loop is judged
//! alone (a slit), then the face whole (a ring its hole fills). Lines and
//! arcs of circles and ellipses have closed forms; a loop with any other
//! edge isn't judged, nor is a curved surface.
//!
//! [`WIDTH`] is what rounding leaves, far under the linear resolution. CAD
//! systems write steps a few nanometres high, and the long thin faces
//! beside them are right: six of KiCad's models have faces 1 to 5 nm
//! wide on average, wound as they should be, in bodies that import, and
//! refusing them would refuse the import. Nor does it grow with the
//! distance from the origin: 500 m out, where rounding alone can move a
//! worked-out point by more, a flat face may be missed, and no sound one is
//! named.
//!
//! For an outline that doesn't cross itself the signed area is the area,
//! so a sound face is named only when it is as thin as that. What is left
//! out on purpose:
//!
//! - an outline with a point farther than [`NEAR`] from the rest of it:
//!   the two lobes of one that crosses itself take each other's area away,
//!   and are a crossing;
//! - an edge both of whose sides are in the loop: it bounds nothing.
//!
//! It is a fault to tell of, not one to refuse a body for
//! ([`super::unsound`]): a solid of Voron's V0.2 has a slit a micrometre
//! long between two edges on one line, and imports. One that rounding has
//! winding against its normal is refused as `FaceInsideOut`, as ever.
//!
//! The edges' own tolerances play no part, so a loosely imported body
//! isn't condemned for them.

use super::Fault;
use crate::geom::{Curve, Point3, Surface, UnitVector3, Vector3};
use crate::interval::Interval;
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, EdgeId, FaceId, FinId, Sense};
use std::collections::BTreeMap;

/// The widest a face of no area is on average, in meters: a few times
/// what rounding moves a point by at the size box's edge (1.1e-13).
const WIDTH: f64 = 1e-4 * LINEAR_RESOLUTION;
/// How far a point of such an outline may be from the rest of it.
const NEAR: f64 = 10.0 * WIDTH;

/// Every face of `b` that certainly encloses no area, in face order.
pub(super) fn faces(b: &Body) -> Vec<Fault> {
    b.faces()
        .filter(|&f| no_area(b, f))
        .map(|face| Fault::NoArea { face })
        .collect()
}

/// Whether face `f` certainly encloses no area.
pub(super) fn no_area(b: &Body, f: FaceId) -> bool {
    let Surface::Plane(plane) = &b.surfaces[b.faces[f].surface] else {
        return false;
    };
    let n = plane.frame().z();
    let mut all = Vec::new();
    let mut whole = true;
    for l in b.face_loops(f) {
        match pieces(b, b.loop_fins(l)) {
            Some(p) if thin(&p, n) => return true,
            Some(p) => all.push(p),
            None => whole = false,
        }
    }
    whole && all.len() > 1 && thin(&all.concat(), n)
}

/// One edge of an outline, the way the outline runs.
#[derive(Clone)]
struct Piece<'a> {
    from: Point3,
    to: Point3,
    curve: &'a Curve,
    /// The edge's parameters, in its own direction.
    interval: [f64; 2],
    sense: Sense,
}

/// The edges of a loop, without those it runs along both ways; `None`
/// where one has no closed form.
fn pieces<'a>(b: &'a Body, fins: impl Iterator<Item = FinId>) -> Option<Vec<Piece<'a>>> {
    let fins: Vec<FinId> = fins.collect();
    let mut times: BTreeMap<EdgeId, usize> = BTreeMap::new();
    for &fin in &fins {
        *times.entry(b.fins[fin].edge).or_default() += 1;
    }
    fins.iter()
        .filter(|&&fin| times[&b.fins[fin].edge] == 1)
        .map(|&fin| {
            let edge = &b.edges[b.fins[fin].edge];
            let curve = &b.curves[edge.curve];
            let sense = b.fins[fin].sense;
            if matches!(curve, Curve::Nurbs(_)) {
                return None;
            }
            let ends = [edge.start, edge.end].map(|v| b.vertices[v].point);
            let [from, to] = match sense {
                Sense::Forward => ends,
                Sense::Reversed => [ends[1], ends[0]],
            };
            Some(Piece {
                from,
                to,
                curve,
                interval: edge.interval,
                sense,
            })
        })
        .collect()
}

type IVec = [Interval; 3];

/// `q - p`.
fn between(p: Point3, q: Point3) -> IVec {
    [(p.x, q.x), (p.y, q.y), (p.z, q.z)].map(|(p, q)| Interval::point(q) - Interval::point(p))
}

fn dot(a: &IVec, b: Vector3) -> Interval {
    a[0] * Interval::point(b.x) + a[1] * Interval::point(b.y) + a[2] * Interval::point(b.z)
}

fn cross(a: &IVec, b: &IVec) -> IVec {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Piece<'_> {
    /// Twice the area between `o`, the piece's ends and the piece, about
    /// `n`: the triangle's, and the segment's an arc cuts off its chord.
    fn twice_area(&self, o: Point3, n: UnitVector3) -> Interval {
        let triangle = dot(
            &cross(&between(o, self.from), &between(o, self.to)),
            n.get(),
        );
        let Some((axis, major, minor)) = self.arc() else {
            return triangle;
        };
        let turn = self.turn();
        let segment = Interval::point(major) * Interval::point(minor) * (turn - turn.sin());
        let axis = axis.get();
        let about = dot(&[axis.x, axis.y, axis.z].map(Interval::point), n.get());
        match self.sense {
            Sense::Forward => triangle + segment * about,
            Sense::Reversed => triangle - segment * about,
        }
    }

    /// At most its length: its chord's, or its turn round the smaller
    /// radius where that is more.
    fn least_length(&self) -> Interval {
        let d = between(self.from, self.to);
        let chord = (d[0].square() + d[1].square() + d[2].square())
            .sqrt()
            .unwrap_or(Interval::point(0.0));
        match self.arc() {
            Some((_, _, minor)) => chord.max(Interval::point(minor) * self.turn()),
            None => chord,
        }
    }

    fn turn(&self) -> Interval {
        Interval::point(self.interval[1]) - Interval::point(self.interval[0])
    }

    /// An arc's axis and radii.
    fn arc(&self) -> Option<(UnitVector3, f64, f64)> {
        match self.curve {
            Curve::Circle(c) => Some((c.frame().z(), c.radius(), c.radius())),
            Curve::Ellipse(e) => Some((e.frame().z(), e.major(), e.minor())),
            _ => None,
        }
    }

    /// The point `part` of the way along.
    fn point(&self, part: f64) -> Point3 {
        if self.arc().is_none() {
            return self.from + (self.to - self.from) * part;
        }
        let [t0, t1] = self.interval;
        self.curve.point(t0 + (t1 - t0) * part)
    }

    /// How far `p` is from it.
    fn distance(&self, p: Point3) -> f64 {
        let ends = p.distance(self.from).min(p.distance(self.to));
        if self.arc().is_none() {
            let along = self.to - self.from;
            let length2 = along.dot(along);
            let t = (p - self.from).dot(along);
            return if t <= 0.0 || t >= length2 {
                ends
            } else {
                p.distance(self.from + along * (t / length2))
            };
        }
        let [t0, t1] = self.interval;
        let near = self.curve.project(p);
        // The projection's parameter, in the turn that starts where the
        // arc does.
        let period = core::f64::consts::TAU;
        let t = near.param + period * ((t0 - near.param) / period).ceil();
        if t <= t1 { near.distance } else { ends }
    }
}

/// Whether the outline `all` encloses no area about `n`, certainly.
fn thin(all: &[Piece], n: UnitVector3) -> bool {
    let Some(first) = all.first() else {
        return false;
    };
    let zero = Interval::point(0.0);
    let length = all.iter().fold(zero, |s, p| s + p.least_length());
    let twice = all
        .iter()
        .fold(zero, |s, p| s + p.twice_area(first.from, n));
    let limit = Interval::point(WIDTH) * length;
    if twice.abs().hi() > limit.lo() {
        return false;
    }
    all.iter().enumerate().all(|(i, p)| {
        [0.25, 0.5, 0.75].iter().all(|&part| {
            let at = p.point(part);
            let mut rest = all.iter().enumerate().filter(|&(j, _)| j != i);
            rest.any(|(_, q)| q.distance(at) <= NEAR)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{check, check_intersections};
    use crate::euler::{Corner, mef, mev, mvfs, mvsr, remove_face};
    use crate::geom::{Circle, Ellipse, Frame, Line, Plane, Rigid};
    use crate::name::OpKey;

    const MM: f64 = 1e-3;

    /// An edge to the next corner: a line, or an arc of a curve over an
    /// interval, along it or against it.
    enum To {
        Line,
        Along(Curve, [f64; 2]),
        Against(Curve, [f64; 2]),
    }

    /// A sheet of one face on `frame`'s plane, its loop running through
    /// `corners`, each with its edge to the next.
    fn sheet(frame: Frame, corners: &[(Point3, To)]) -> (Body, FaceId) {
        let key = OpKey(0x2425);
        let mut b = Body::new();
        let s = b.add_surface(Surface::Plane(Plane::new(frame)));
        let n = corners.len();
        let edge = |b: &mut Body, i: usize| {
            let (p, to) = &corners[i];
            match to {
                To::Line => {
                    let q = corners[(i + 1) % n].0;
                    // A file's line has its direction, however short the
                    // edge on it.
                    let to = *p + (q - *p) * (1.0 / p.distance(q));
                    let c = b.add_curve(Curve::Line(Line::through(*p, to).unwrap()));
                    (c, [0.0, p.distance(q)], false)
                }
                To::Along(c, t) => (b.add_curve(c.clone()), *t, false),
                To::Against(c, t) => (b.add_curve(c.clone()), *t, true),
            }
        };
        let (m, _) = mvfs(&mut b, key, corners[0].0, s).unwrap();
        let mut at = Corner::Lone(m.loop_);
        let mut first = None;
        for i in 0..n - 1 {
            let (c, t, against) = edge(&mut b, i);
            let to = corners[i + 1].0;
            let make = if against {
                crate::euler::mev_reversed
            } else {
                mev
            };
            let (e, _) = make(&mut b, key, at, to, c, t).unwrap();
            let [out, back] = e.fins;
            first.get_or_insert(out);
            at = Corner::Before(back);
        }
        let out = first.unwrap();
        let (c, t, against) = edge(&mut b, n - 1);
        // The closing edge runs from the last corner to the first, or is
        // its curve against that.
        let (from, to) = (at, Corner::Before(out));
        let (base, _) = if against {
            mef(&mut b, key, to, from, c, t).unwrap()
        } else {
            mef(&mut b, key, from, to, c, t).unwrap()
        };
        let kept = b.loops[b.fins[out].loop_].face;
        let other = base.faces.into_iter().find(|&f| f != kept).unwrap();
        let shell = b.shells().next().unwrap();
        mvsr(&mut b, shell).unwrap();
        remove_face(&mut b, other);
        crate::pcurve::fill(&mut b).unwrap();
        (b, kept)
    }

    fn lines(frame: Frame, corners: &[[f64; 2]]) -> (Body, FaceId) {
        let corners: Vec<_> = corners
            .iter()
            .map(|&[u, v]| (at(&frame, u, v), To::Line))
            .collect();
        sheet(frame, &corners)
    }

    fn at(frame: &Frame, u: f64, v: f64) -> Point3 {
        frame.origin() + frame.x().get() * u + frame.y().get() * v
    }

    /// The plane z = 0 turned `k` steps about its normal and moved along
    /// it, and, `tilted`, out of it too.
    fn turned(k: u32, tilted: bool) -> Frame {
        let a = f64::from(k) * 0.0314;
        let (s, c) = crate::math::sin_cos(a);
        let z = if tilted {
            Vector3::new(0.3 * s, 0.7, 1.0 + 0.5 * c)
        } else {
            Vector3::new(0.0, 0.0, 1.0)
        };
        let o = Point3::new(0.37 * f64::from(k) * MM, -1.3 * f64::from(k) * MM, 0.0);
        Frame::new(o, z, Vector3::new(c, s, 0.0)).unwrap()
    }

    #[track_caller]
    fn flat((b, face): (Body, FaceId)) {
        assert_eq!(check(&b), [Fault::NoArea { face }]);
        assert_eq!(check_intersections(&b), [Fault::NoArea { face }]);
    }

    #[track_caller]
    fn clean((b, _): (Body, FaceId)) {
        assert_eq!(check(&b), []);
        assert_eq!(check_intersections(&b), []);
    }

    /// Out 20 mm along a line and back to a corner on the way: no area,
    /// whatever rounding does to the corners. A micrometre off it, clean.
    #[test]
    fn flat_triangles_have_no_area_at_any_angle() {
        for k in 0..200 {
            for tilted in [false, true] {
                let f = turned(k, tilted);
                let corners = |v: f64| [[0.0, 0.0], [20.0 * MM, 0.0], [7.0 * MM, v]];
                flat(lines(f, &corners(0.0)));
                clean(lines(f, &corners(1e-6)));
            }
        }
    }

    /// Either side of the limit: a triangle's mean width is half its
    /// height, over an outline of twice its base.
    #[test]
    fn the_resolution_is_the_limit() {
        let triangle = |h: f64| [[0.0, 0.0], [20.0 * MM, 0.0], [7.0 * MM, h]];
        let f = turned(3, true);
        let (b, face) = lines(f, &triangle(1.5e-12));
        assert!(no_area(&b, face));
        let (b, face) = lines(f, &triangle(3e-12));
        assert!(!no_area(&b, face));
    }

    /// The long face beside a step in KiCad's HDSP-4832, by the points its
    /// file gives: 1 mm by 4.4 nm, wound as it should be, in a body that
    /// imports. It is why the limit isn't the linear resolution.
    #[test]
    fn a_step_of_nanometres_is_a_face() {
        let (y0, z0) = (0.00127, 3.828580853739e-7);
        let (y1, z1) = (0.001270004366895, 3.820092469099e-7);
        let [a, b, c, d] = [
            [0.00671, y0, z0],
            [0.00771, y0, z0],
            [0.00771, y1, z1],
            [0.00671, y1, z1],
        ]
        .map(|[x, y, z]| Point3::new(x, y, z));
        let normal = (b - a).cross(d - a);
        let f = Frame::new(a, normal * (1.0 / normal.length()), b - a).unwrap();
        clean(sheet(f, &[a, b, c, d].map(|p| (p, To::Line))));
        // The thinnest such step in those models.
        for k in 0..50 {
            // A mean width of 1.1 nm, in BarrelJack_CUI_PJ-063AH.
            let h = 1.1e-9;
            let edges = [[0.0, 0.0], [0.3 * MM, 0.0], [0.15 * MM, 2.0 * h]];
            let (b, face) = lines(turned(k, true), &edges);
            assert!(!no_area(&b, face));
        }
    }

    /// A speck 30 nm across is as wide as it is long.
    #[test]
    fn a_speck_is_a_face() {
        let speck = [[0.0, 0.0], [30e-9, 0.0], [15e-9, 26e-9]];
        clean(lines(turned(0, false), &speck));
    }

    /// At the size box's edge a point is rounded to 1.1e-13 m, and one
    /// worked out there is several times that off. The limit doesn't grow
    /// with it: a flat face there may be missed, never a sound one named.
    #[test]
    fn far_out_a_flat_face_may_be_missed_but_a_sound_one_is_not_named() {
        for k in 0..200 {
            let near = turned(k, true);
            let far = Point3::new(490.0, -480.0, 470.0);
            let f = Frame::new(far, near.z().get(), near.x().get()).unwrap();
            let (b, face) = lines(f, &[[0.0, 0.0], [20.0 * MM, 0.0], [7.0 * MM, 0.0]]);
            for fault in check(&b) {
                let by_rounding = [Fault::NoArea { face }, Fault::FaceInsideOut { face }];
                assert!(by_rounding.contains(&fault), "{fault:?}");
            }
            for h in [2e-9, 1e-6] {
                let (b, face) = lines(f, &[[0.0, 0.0], [MM, 0.0], [MM, h], [0.0, h]]);
                assert!(!no_area(&b, face), "{h} at {k}");
            }
        }
    }

    /// Two equal lobes the opposite way round take each other's area away,
    /// but are as wide as they are.
    #[test]
    fn two_opposite_lobes_are_a_crossing_and_not_a_slit() {
        let (b, face) = lines(
            turned(0, false),
            &[
                [0.0, 0.0],
                [20.0 * MM, 10.0 * MM],
                [20.0 * MM, 0.0],
                [0.0, 10.0 * MM],
            ],
        );
        assert!(!no_area(&b, face));
        assert!(!check(&b).contains(&Fault::NoArea { face }));
    }

    /// Out along an arc and back along another `w` inside it.
    fn bent(k: u32, w: f64, radii: [f64; 2]) -> (Body, FaceId) {
        let f = turned(k, true);
        let arc = |w: f64| {
            let [a, b] = radii.map(|r| r - w);
            if radii[0] == radii[1] {
                Curve::Circle(Circle::new(f, a).unwrap())
            } else {
                Curve::Ellipse(Ellipse::new(f, a, b).unwrap())
            }
        };
        let (outer, inner, t) = (arc(0.0), arc(w), [0.2, 1.4]);
        let ends = |c: &Curve| t.map(|t| c.point(t));
        let ([a, b], [d, c]) = (ends(&outer), ends(&inner));
        if w == 0.0 {
            return sheet(f, &[(a, To::Along(outer, t)), (b, To::Against(inner, t))]);
        }
        sheet(
            f,
            &[
                (a, To::Along(outer, t)),
                (b, To::Line),
                (c, To::Against(inner, t)),
                (d, To::Line),
            ],
        )
    }

    #[test]
    fn arcs_out_and_back_have_no_area() {
        for k in 0..50 {
            for radii in [[10.0 * MM; 2], [10.0 * MM, 6.0 * MM]] {
                flat(bent(k, 0.0, radii));
                clean(bent(k, 1e-6, radii));
            }
        }
    }

    /// #2230's bar, its rounded ends drawn in until they are as small as
    /// its width: two rails on one line with an arc at each end.
    #[test]
    fn a_bar_with_round_ends_is_judged_with_its_arcs() {
        let bar = |r: f64| {
            let f = turned(7, false);
            let end = |u: f64| Frame::new(at(&f, u, 0.0), f.z().get(), f.x().get()).unwrap();
            let arc = |u: f64| Curve::Circle(Circle::new(end(u), r).unwrap());
            let (l, q) = (20.0 * MM, core::f64::consts::FRAC_PI_2);
            sheet(
                f,
                &[
                    (at(&f, 0.0, -r), To::Line),
                    (at(&f, l, -r), To::Along(arc(l), [-q, q])),
                    (at(&f, l, r), To::Line),
                    (at(&f, 0.0, r), To::Along(arc(0.0), [q, 3.0 * q])),
                ],
            )
        };
        // No circle is smaller than the resolution, so neither is this bar
        // thinner: 20 nm wide, a face.
        let (b, face) = bar(1e-8);
        assert!(!no_area(&b, face));
        clean(bar(1e-6));
        clean(bar(3.0 * MM));
    }

    /// The top of a plate with a square and a round hole in it.
    fn plate() -> (Body, FaceId) {
        use crate::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
        use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
        let mut key = 0;
        let mut segment = |curve, t0, t1| {
            key += 1;
            Segment {
                key: SegmentKey(key),
                curve,
                t0,
                t1,
            }
        };
        let mut polygon = |corners: [[f64; 2]; 4]| -> Vec<Segment> {
            (0..4)
                .map(|i| {
                    let [p, q] = [corners[i], corners[(i + 1) % 4]];
                    let d = Vector2::new(q[0] - p[0], q[1] - p[1]);
                    let line = Line2::new(Point2::new(p[0], p[1]), d).unwrap();
                    segment(Curve2::Line2(line), 0.0, d.length())
                })
                .collect()
        };
        let outer = polygon([[0.0, 0.0], [0.04, 0.0], [0.04, 0.02], [0.0, 0.02]]);
        let square = polygon([
            [0.005, 0.005],
            [0.005, 0.015],
            [0.015, 0.015],
            [0.015, 0.005],
        ]);
        let centre = Frame2::new(Point2::new(0.03, 0.01), Vector2::new(1.0, 0.0), true).unwrap();
        let circle = Curve2::Circle2(Circle2::new(centre, 0.005).unwrap());
        let round = vec![segment(circle, 0.0, core::f64::consts::TAU)];
        let loops = [outer, square, round]
            .into_iter()
            .enumerate()
            .map(|(k, segments)| Loop {
                key: LoopKey(k as u128),
                segments,
            })
            .collect();
        let frame = turned(0, false);
        let p = ValidProfile::new(Profile { frame, loops }).unwrap();
        let (b, _) = extrude(OpKey(9), &p, Vector3::new(0.0, 0.0, 1.0), 0.0, 0.01).unwrap();
        let top = b
            .faces()
            .find(|&f| b.face_loops(f).count() == 3 && top_of(&b, f) > 0.005)
            .unwrap();
        (b, top)
    }

    fn top_of(b: &Body, f: FaceId) -> f64 {
        let l = b.face_loops(f).next().unwrap();
        let fin = b.loop_fins(l).next().unwrap();
        b.vertices[b.start_of(fin)].point.z
    }

    /// A hole closed up to a slit, in a face that is sound otherwise.
    #[test]
    fn a_slit_in_a_good_face_is_found() {
        let (mut b, top) = plate();
        assert!(!no_area(&b, top));
        for l in b.face_loops(top).collect::<Vec<_>>() {
            for fin in b.loop_fins(l).collect::<Vec<_>>() {
                let v = b.start_of(fin);
                let p = &mut b.vertices[v].point;
                if p.x > 0.001 && p.x < 0.02 {
                    p.y = 0.01;
                }
            }
        }
        assert!(no_area(&b, top));
        assert!(check(&b).contains(&Fault::NoArea { face: top }));
    }

    /// An operation passes over a face of no area it was given, and is
    /// refused for one it made.
    #[test]
    fn an_operation_answers_only_for_what_it_made() {
        let (sound, top) = plate();
        let mut slit = sound.clone();
        for l in slit.face_loops(top).collect::<Vec<_>>() {
            for fin in slit.loop_fins(l).collect::<Vec<_>>() {
                let v = slit.start_of(fin);
                let p = &mut slit.vertices[v].point;
                if p.x > 0.001 && p.x < 0.02 {
                    p.y = 0.01;
                }
            }
        }
        let made = Fault::NoArea { face: top };
        let named = |f: &Vec<Fault>| f.contains(&made);
        assert!(named(&check(&slit)));
        assert!(!named(&crate::check::unsound(&slit)));
        assert!(!named(&crate::check::unsound_made(&slit, &slit)));
        assert!(named(&crate::check::unsound_made(&slit, &sound)));
    }

    /// What an operation is told of a flat face is what it was told before
    /// faces of no area were: nothing, or that it is inside out, by the way
    /// rounding has it wind. Three corners on a line, and one of them a hair
    /// to either side.
    #[test]
    fn a_flat_face_wound_the_wrong_way_is_still_refused() {
        for (hair, refused) in [(0.0, false), (1e-17, false), (-1e-17, true)] {
            let corners = [[0.0, 0.0], [20.0 * MM, 0.0], [7.0 * MM, hair]];
            let (b, face) = lines(Frame::WORLD, &corners);
            let want = if refused {
                vec![Fault::FaceInsideOut { face }]
            } else {
                vec![]
            };
            assert_eq!(check(&b), [Fault::NoArea { face }], "{hair}");
            assert_eq!(crate::check::unsound(&b), want, "{hair}");
            assert_eq!(crate::check::unsound_made(&b, &b), want, "{hair}");
        }
    }

    /// The same of a solid an operation made, as an offset judges its
    /// result: a slit in a block, its middle a hair to either side of its
    /// line.
    #[test]
    fn a_solid_with_a_slit_wound_the_wrong_way_is_refused() {
        for (hair, refused) in [(0.0, false), (1e-17, false), (-1e-17, true)] {
            let (mut b, face) = slit_block();
            let l = b.face_loops(face).next().unwrap();
            let fin = b.loop_fins(l).next().unwrap();
            let e = b.fins[fin].edge;
            let [t0, t1] = b.edges[e].interval;
            let t = 0.5 * (t0 + t1);
            let p = b.curves[b.edges[e].curve].point(t);
            let (s, _) = crate::euler::semv(&mut b, OpKey(9), e, t, p).unwrap();
            let Surface::Plane(plane) = &b.surfaces[b.faces[face].surface] else {
                panic!("a block's faces are planes");
            };
            let across = plane
                .frame()
                .z()
                .get()
                .cross(b.curves[b.edges[e].curve].tangent(t).unwrap().get());
            b.vertices[s.vertex].point = p + across * hair;
            crate::pcurve::fill(&mut b).unwrap();
            assert_eq!(check(&b), [Fault::NoArea { face }], "{hair}");
            let want = if refused {
                vec![Fault::FaceInsideOut { face }]
            } else {
                vec![]
            };
            assert_eq!(crate::check::unsound(&b), want, "{hair}");
            let judged = crate::work::run(&crate::work::Work::default(), |m| {
                crate::offset::build::judge(&b, &b, m)
            });
            assert_eq!(judged.is_err(), refused, "{hair}: {judged:?}");
        }
    }

    /// A 1 µm slit between two edges on one line, as a body of Voron's
    /// V0.2 has: beside one edge of a block, cut off its face.
    fn slit_block() -> (Body, FaceId) {
        let key = OpKey(0x2425);
        let (mut b, _) = crate::primitive::block(key, 0.02, 0.01, 0.005, &Rigid::IDENTITY).unwrap();
        let e = b.edges().next().unwrap();
        let [t0, _] = b.edges[e].interval;
        let c = b.edges[e].curve;
        let t = [t0 + 2e-3, t0 + 2.001e-3];
        let mut rest = e;
        for (k, t) in t.into_iter().enumerate() {
            let p = b.curves[c].point(t);
            let (s, _) = crate::euler::semv(&mut b, OpKey(k as u128), rest, t, p).unwrap();
            rest = s.edge;
        }
        let short = b
            .edges()
            .find(|&e| b.edges[e].interval == t)
            .expect("the short edge");
        let fin = b.edges[short].fin;
        let next = b.fins[fin].next;
        let sense = b.fins[fin].sense;
        let (from, to) = match sense {
            Sense::Forward => (Corner::Before(next), Corner::Before(fin)),
            Sense::Reversed => (Corner::Before(fin), Corner::Before(next)),
        };
        // From the short edge's start to its end, along its line.
        let (m, _) = mef(&mut b, OpKey(3), to, from, c, t)
            .or_else(|_| mef(&mut b, OpKey(3), from, to, c, t))
            .unwrap();
        crate::pcurve::fill(&mut b).unwrap();
        let flat = m.faces.into_iter().find(|&f| no_area(&b, f)).unwrap();
        (b, flat)
    }

    /// Such a body is worked on: debug builds assert what goes in and comes
    /// out.
    #[test]
    fn a_body_given_with_a_slit_is_still_cut() {
        let (b, face) = slit_block();
        assert_eq!(check(&b), [Fault::NoArea { face }]);
        let at = Rigid::translation(Vector3::new(0.015, 0.005, -0.001));
        let (rod, _) = crate::primitive::cylinder(OpKey(7), 0.001, 0.01, &at).unwrap();
        let tool = crate::boolean::Tool {
            key: crate::boolean::ToolKey(1),
            body: &rod,
            place: Rigid::IDENTITY,
        };
        let (cut, _) =
            crate::boolean::boolean(OpKey(8), crate::boolean::BooleanOp::Subtract, &b, &[tool])
                .unwrap();
        assert!(matches!(check(&cut)[..], [Fault::NoArea { .. }]));
    }

    /// The hole's wall deleted from such a body, its cap leaving the slit as
    /// it was; and the slit's own face taken as a sheet.
    #[test]
    fn a_hole_is_deleted_from_a_body_given_with_a_slit() {
        let (b, face) = slit_block();
        let at = Rigid::translation(Vector3::new(0.015, 0.005, -0.001));
        let (rod, _) = crate::primitive::cylinder(OpKey(7), 0.001, 0.01, &at).unwrap();
        let tool = crate::boolean::Tool {
            key: crate::boolean::ToolKey(1),
            body: &rod,
            place: Rigid::IDENTITY,
        };
        let (cut, _) =
            crate::boolean::boolean(OpKey(8), crate::boolean::BooleanOp::Subtract, &b, &[tool])
                .unwrap();
        let wall = cut
            .faces()
            .find(|&f| matches!(cut.surfaces[cut.faces[f].surface], Surface::Cylinder(_)))
            .expect("the hole's wall");
        for heal in [crate::tweak::Heal::Auto, crate::tweak::Heal::Cap] {
            let spec = crate::tweak::DeleteSpec {
                faces: vec![cut.faces[wall].name],
                heal,
            };
            let (out, _) = crate::tweak::delete_faces(OpKey(9), &cut, &spec).unwrap();
            assert_eq!(out.faces().count(), b.faces().count(), "{heal:?}");
            assert!(matches!(check(&out)[..], [Fault::NoArea { .. }]));
        }
        let (sheet, _) = crate::sheet::extract(OpKey(10), &b, &[b.faces[face].name]).unwrap();
        assert!(matches!(check(&sheet)[..], [Fault::NoArea { .. }]));
    }

    /// A ring whose hole fills it, each loop a good one by itself; and one
    /// whose hole leaves it 1 µm.
    #[test]
    fn a_ring_filled_by_its_hole_has_no_area() {
        let z = UnitVector3::Z;
        let ring = |gap: f64| {
            let f = turned(0, false);
            let turn = [0.0, core::f64::consts::TAU];
            let circles = [0.01, 0.01 - gap].map(|r| Curve::Circle(Circle::new(f, r).unwrap()));
            let round = |k: usize, sense| {
                let p = circles[k].point(0.0);
                Piece {
                    from: p,
                    to: p,
                    curve: &circles[k],
                    interval: turn,
                    sense,
                }
            };
            let (outer, hole) = (round(0, Sense::Forward), round(1, Sense::Reversed));
            assert!(!thin(std::slice::from_ref(&outer), z));
            assert!(!thin(std::slice::from_ref(&hole), z));
            thin(&[outer, hole], z)
        };
        assert!(ring(0.0));
        assert!(!ring(1e-9) && !ring(1e-6));
    }

    /// An edge with both its sides in one loop bounds nothing, and is no
    /// slit: a cut from a good face's corner into it.
    #[test]
    fn an_edge_used_both_ways_is_no_slit() {
        let key = OpKey(0x2425);
        let (mut b, face) = lines(
            turned(0, false),
            &[[0.0, 0.0], [0.02, 0.0], [0.02, 0.02], [0.0, 0.02]],
        );
        let l = b.face_loops(face).next().unwrap();
        let fin = b.loop_fins(l).next().unwrap();
        let (p, q) = (
            b.vertices[b.start_of(fin)].point,
            Point3::new(0.01, 0.01, 0.0),
        );
        let c = b.add_curve(Curve::Line(Line::through(p, q).unwrap()));
        mev(&mut b, key, Corner::Before(fin), q, c, [0.0, p.distance(q)]).unwrap();
        assert!(!no_area(&b, face));
        let pieces = pieces(&b, b.loop_fins(l)).unwrap();
        assert_eq!(pieces.len(), 4);
    }

    /// Faces of finished bodies, far from the origin and turned.
    #[test]
    fn sound_bodies_stay_clean() {
        for k in 0..20 {
            let f = turned(k * 9, true);
            let far = Rigid::translation(Vector3::new(400.0, -300.0, 200.0))
                .then_after(&Rigid::rotation(f.z(), 0.3));
            let (b, _) = crate::primitive::block(OpKey(1), 0.02, 0.01, 1e-6, &far).unwrap();
            assert_eq!(faces(&b), []);
        }
    }
}
