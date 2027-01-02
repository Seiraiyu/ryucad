//! Faces beside each other: which side of a surface a face lies on, or
//! that it keeps off it, away from the curves where the two touch.
//!
//! Where two faces meet tangentially along an edge they share (a fillet
//! and the face it rolls on, along its rail; two blends across a section)
//! their surfaces' intersection is singular all along it, and no trace
//! can follow it. What the self-intersection check needs instead is that
//! the faces meet nowhere else: that one face, parameterized by a
//! [`Sheet`], has one certified sign in the other's implicit form `f`
//! everywhere except a strip round the touching curves. `F = f ∘ P` is
//! enclosed over cells of the face's parameter box (see
//! [`super::pipe::Field`]), halved where it can't be signed, and a cell
//! wholly within the strip is left out. A surface with no implicit form
//! has no side to be on: each cell is certified apart from it instead,
//! every cell of it near the face's cell excluded from that cell as pairs
//! are in a trace ([`super::general::apart`]).

use super::Failure;
use super::fit::first_bound;
use super::implicit::Implicit;
use super::inface::{FaceIndex, Place, point_in_face};
use super::pipe::{Cell, Field, Form, signed};
use crate::geom::chain2::Chain2;
use crate::geom::jet::{JVec, Jet};
use crate::geom::sheet::Sheet;
use crate::geom::{Box2, Box3, Curve2, Point2, Point3, Surface, Vector2};
use crate::interval::Interval;
use crate::predicates::Sign;
use crate::topo::{Body, EdgeId, FaceId, Pcurve, VertexId};
use crate::work::{Meter, Scope};
use core::cell::{OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};

/// The most cells [`beside`] may examine.
pub(crate) const CELLS: usize = 1 << 15;

/// The most cells of another surface with no implicit form [`beside`] may
/// examine, in all, while certifying parts apart from it.
const APART_CELLS: usize = 1 << 20;

/// The deepest [`beside`] halves a cell, one parameter at a time.
const DEPTH: u32 = 64;

/// How many pieces each touching curve's pcurve is cut into first.
const PIECES: u32 = 256;

/// How many times each first piece may be halved, where it lies across
/// both parameters wider than half the strip.
const PIECE_DEPTH: u32 = 8;

/// Which side of the surface `other` a face of `surface` lies on, away
/// from curves where the two touch.
///
/// `cell` is the face's box in `surface`'s parameter plane, and each of
/// `rails` a touching curve's pcurve on `surface` over its parameter
/// range. Every part of the box lying wholly within `strip` (a length in
/// model space) of a rail is left out; on the rest, `F = f ∘ P` must have
/// one certified sign. With `Lu` and `Lv` bounds on `|P_u|` and `|P_v|`
/// over the box (closed forms, a pipe's from its frame along the spine),
/// a part is within the strip when the rail's pieces (256 of them, each
/// halved while its box is wider across both parameters than half the
/// strip there, by their boxes) whose every `v` lies within `strip / Lv` of
/// every `v` of the part cover its `u` range between them: at every `u`
/// of the part a rail passes (each piece is continuous) at a `v` the
/// part's points are within `Lv |Δv| ≤ strip` of; or the same with `u`
/// and `v` exchanged. A periodic direction's pieces count moved by whole
/// periods too, since pcurves unwrap across seams. The parts are halved along
/// whichever parameter adds more to `F`'s enclosure, so the strip needs
/// narrow parts across it only.
///
/// `Ok(Some(sign))` is that sign (`Positive` on the side `other`'s
/// implicit form is positive: outside a cylinder, sphere or torus), or
/// `Zero` when the whole box is within the strip, or when `other` has no
/// implicit form and every part is certified apart from it; `Ok(None)`
/// when parts of both signs are certified, so the face crosses `other`
/// away from the strip. Fails with `Uncertain` where a part can't be
/// signed or certified apart.
pub fn beside(
    surface: &Surface,
    other: &Surface,
    cell: Cell,
    rails: &[(&Curve2, [f64; 2])],
    strip: f64,
) -> Result<Option<Sign>, Failure> {
    // unmetered: the public function takes no work
    beside_in(surface, other, cell, rails, strip, &Meter::free())
}

/// [`beside`] charging `m`, under the Beside cap.
pub(crate) fn beside_in(
    surface: &Surface,
    other: &Surface,
    cell: Cell,
    rails: &[(&Curve2, [f64; 2])],
    strip: f64,
    m: &Meter,
) -> Result<Option<Sign>, Failure> {
    Ok(
        match run(
            surface,
            other,
            cell,
            (rails, &[]),
            strip,
            Ball::NONE,
            &|_| true,
            true,
            CELLS,
            1,
            m,
        )? {
            [false, true] => Some(Sign::Positive),
            [true, false] => Some(Sign::Negative),
            [false, false] => Some(Sign::Zero),
            [true, true] => None,
        },
    )
}

/// What a face search leaves out round the vertices it is given (#1697,
/// design 1763). A tangent wedge's tip runs out to the strip, but a
/// crossing inside both faces can lie there too, and the other face's
/// surface alone can't tell the two apart (the twin of #1697 and the
/// pedestal of ryucad's blends test look the same to it): so round a
/// vertex a part is left out only where every point of it is within
/// `reach` of the vertex (a touch, by the touch rule), or, within the
/// strip, where `off` certifies that no point of the part's box lies in
/// the other face itself ([`box_off_face`]), so none is a crossing.
#[derive(Clone, Copy)]
pub(crate) struct Ball<'a> {
    /// Parts wholly within this of a vertex are left out.
    pub(crate) reach: f64,
    /// Whether no point of a box lies in the other face
    /// ([`box_off_face`]); `None` leaves out only the touch reach.
    pub(crate) off: Option<&'a dyn Fn(&Box3) -> bool>,
    /// A part coming within this of a vertex is left out along a rail
    /// only where `off` certifies it: there the other face may reach the
    /// rail's strip, which nothing else keeps it out of. Zero asks
    /// nothing of the rails.
    pub(crate) rails: f64,
}

impl Ball<'_> {
    /// Nothing left out round the vertices: for searches given none.
    pub(crate) const NONE: Ball<'static> = Ball {
        reach: 0.0,
        off: None,
        rails: 0.0,
    };
}

/// [`beside`] for a face of a body, touching `other` along `edges` of
/// its own and at `vertices` (round a vertex only what `ball` allows is
/// left out, [`Ball`]; #1697): the box is the
/// face's in its surface's parameter plane, the
/// rails are the edges' pcurves on it, and parts of the box certified
/// outside the face are left out too. A part is outside when the face's
/// boundary doesn't pass through it (each fin's pcurve, by the boxes of
/// its halves down to where they miss the part, moved by whole periods)
/// and its middle is outside the face ([`point_in_face`]).
///
/// Every other part is signed, so `Ok` certifies that the face meets
/// `other` nowhere outside the strip; it gives which signs were seen
/// (`[negative, positive]`), each part's sign holding over all of it,
/// though a part across the boundary may lie partly outside the face.
/// Fails with `Uncertain` where a fin has no pcurve or a part can't be
/// signed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn face_beside(
    body: &Body,
    face: FaceId,
    other: &Surface,
    edges: &[EdgeId],
    vertices: &[VertexId],
    strip: f64,
    ball: Ball<'_>,
    cells: usize,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    face_beside_skipping(
        body,
        face,
        other,
        edges,
        vertices,
        &[],
        strip,
        ball,
        false,
        cells,
        m,
    )
}

/// [`face_beside`] leaving out, too, every part whose certified box lies
/// inside one of `skip`: regions the caller has certified some other way
/// (the crossing certificate's pieces, each grown by half its own strip,
/// #303). `Ok` then certifies that the face meets `other` nowhere outside
/// the strip and the boxes. With `stop` the search ends once both signs
/// are seen, `Ok([true, true])` then certifying nothing: for a caller to
/// whom both signs are a failure like any other.
#[allow(clippy::too_many_arguments)]
pub(crate) fn face_beside_skipping(
    body: &Body,
    face: FaceId,
    other: &Surface,
    edges: &[EdgeId],
    vertices: &[VertexId],
    skip: &[Box3],
    strip: f64,
    ball: Ball<'_>,
    stop: bool,
    cells: usize,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    // `cells` bounds the parts examined (at most [`CELLS`]): a search that
    // ends within a smaller bound gives what it gives under a larger one.
    let surface = &body.surfaces[body.faces[face].surface];
    let fins: Vec<(EdgeId, Option<Pcurve>)> = body
        .face_loops(face)
        .flat_map(|l| {
            body.loop_fins(l)
                .map(|fin| (body.fins[fin].edge, body.fins[fin].pcurve))
                .collect::<Vec<_>>()
        })
        .collect();
    let mut rails = Vec::new();
    let mut boundary = Vec::new();
    for &(e, pc) in &fins {
        let pc = pc.ok_or(Failure::Uncertain)?;
        let [s0, s1] = body.edges[e].interval.map(|t| pc.param(t));
        let c = (&body.curves2[pc.curve], [s0.min(s1), s0.max(s1)]);
        if edges.contains(&e) {
            rails.push(c);
        }
        boundary.push(c);
    }
    let boundary = Rim::new(boundary);
    if rails.is_empty() && vertices.is_empty() {
        return Err(Failure::Uncertain);
    }
    let points: Vec<Point3> = vertices.iter().map(|&v| body.vertices[v].point).collect();
    let (pu, pv) = surface.periods();
    let sheet = Sheet::of(surface);
    let skipped = |c: Cell| {
        !skip.is_empty()
            && sheet
                .jet_box_in(c, m.enclosures())
                .is_some_and(|j| skip.iter().any(|s| within(&image_box(&j), s)))
    };
    let keep = |c: Cell| !skipped(c) && !outside(body, face, &boundary, (pu, pv), c, m);
    run(
        surface,
        other,
        face_cell(body, face).ok_or(Failure::Uncertain)?,
        (&rails, &points),
        strip,
        ball,
        &keep,
        stop,
        cells.min(CELLS),
        1,
        m,
    )
}

/// Which signs a face of a body takes in `other`'s implicit form, with
/// no strip left out: [`face_beside`] with no rails and no vertices, for
/// faces that share nothing (plan 21.B's certified miss, design 683).
/// Every part of the face's parameter box is signed but those certified
/// outside the face ([`outside`]), so the parts a plane stop or a near
/// box left outside a working face's loops have no say. The search stops
/// once both signs are seen.
///
/// `Ok` with one sign, or with none (`other` has no implicit form and
/// every part is certified apart from it), certifies that the face
/// never meets `other`; `Ok([true, true])` that it crosses it. Fails
/// with `Uncertain` where a fin has no pcurve or a part can't be signed
/// within `cells` parts (at most [`CELLS`]).
pub(crate) fn face_keeps_off(
    body: &Body,
    face: FaceId,
    other: &Surface,
    cells: usize,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    let surface = &body.surfaces[body.faces[face].surface];
    let boundary = boundary_of(body, face).ok_or(Failure::Uncertain)?;
    let periods = surface.periods();
    let keep = |c: Cell| !outside(body, face, &boundary, periods, c, m);
    run(
        surface,
        other,
        face_cell(body, face).ok_or(Failure::Uncertain)?,
        (&[], &[]),
        0.0,
        Ball::NONE,
        &keep,
        true,
        cells.min(CELLS),
        1,
        m,
    )
}

/// [`face_beside`] for a face touching `other` along `rails`, pcurves on
/// its own surface over their parameter ranges that need not be edges of
/// it: a re-trim's known seam runs across its working face (design 551,
/// #652). The face's own fins bound it as in [`face_beside`], and `Ok`
/// certifies the same: the face meets `other` nowhere outside the strip.
/// Fails with `Uncertain` where there is no rail, a fin has no pcurve,
/// or a part can't be signed.
pub(crate) fn face_beside_rails(
    body: &Body,
    face: FaceId,
    other: &Surface,
    rails: &[(&Curve2, [f64; 2])],
    strip: f64,
    cells: usize,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    rails_in(body, face, other, None, rails, strip, cells, m)
}

/// [`face_beside_rails`], leaving out every part of the face whose
/// certified box lies apart from every box of `near` (plan 19.B,
/// Decision 1): such a part can't meet a face inside them, whichever side
/// of `other` it lies on. `Ok` certifies that the face meets `other`
/// nowhere outside the strip within `near`. The section plane's
/// certificate for a pair with a stopped face, `near` the other face's
/// boxes ([`face_boxes`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn face_beside_rails_near(
    body: &Body,
    face: FaceId,
    other: &Surface,
    near: &[Box3],
    rails: &[(&Curve2, [f64; 2])],
    strip: f64,
    cells: usize,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    rails_in(body, face, other, Some(near), rails, strip, cells, m)
}

/// [`face_beside_rails`] and [`face_beside_rails_near`]: with `near`
/// `None`, every part of the face has a say.
#[allow(clippy::too_many_arguments)]
fn rails_in(
    body: &Body,
    face: FaceId,
    other: &Surface,
    near: Option<&[Box3]>,
    rails: &[(&Curve2, [f64; 2])],
    strip: f64,
    cells: usize,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    if rails.is_empty() {
        return Err(Failure::Uncertain);
    }
    let surface = &body.surfaces[body.faces[face].surface];
    let boundary = boundary_of(body, face).ok_or(Failure::Uncertain)?;
    let periods = surface.periods();
    let sheet = Sheet::of(surface);
    // A part reaches `near` unless its certified box is apart from each
    // of its boxes on some axis; a part with no box reaches it.
    let reaches = |c: Cell| {
        let Some(near) = near else { return true };
        let Some(p) = sheet.jet_box_in(c, m.enclosures()) else {
            return true;
        };
        near.iter().any(|n| {
            let (lo, hi) = (n.min().to_array(), n.max().to_array());
            (0..3).all(|k| p[k].v.lo() <= hi[k] && p[k].v.hi() >= lo[k])
        })
    };
    let keep = |c: Cell| reaches(c) && !outside(body, face, &boundary, periods, c, m);
    run(
        surface,
        other,
        face_cell(body, face).ok_or(Failure::Uncertain)?,
        (rails, &[]),
        strip,
        Ball::NONE,
        &keep,
        false,
        cells.min(CELLS),
        RAIL_COST,
        m,
    )
}

/// The plane of a planar curve along which two surfaces meet: a circle's
/// or an ellipse's, or the plane through three of a NURBS's control
/// points (spread as far apart as they go) when every control point lies
/// within `tolerance` of it (so the curve does, inside their hull). For a
/// line, the plane through it square to the surfaces' common tangent
/// plane at its middle (neighbouring legs of a sweep tangent along a
/// section, #260): surfaces tangent along the line lie either side of it
/// where each leaves the line its own way. The plane only separates
/// faces, each certified on its side by [`face_beside`], so a wrong plane
/// only fails; the strip round the curve covers how far it lies from it.
pub(crate) fn section_plane(
    curve: &crate::geom::Curve,
    interval: [f64; 2],
    tolerance: f64,
    a: &Surface,
    b: &Surface,
) -> Option<Surface> {
    use crate::geom::{Curve, Frame, Plane};
    let frame = match curve {
        Curve::Line(l) => {
            let p = curve.point((interval[0] + interval[1]) / 2.0);
            let normal = |s: &Surface| {
                let (u, v) = s.project(p).param;
                s.normal(u, v)
            };
            let n = normal(a)?.get() + normal(b)?.get();
            let d = l.dir().get();
            Frame::new(p, d.cross(n), d).ok()?
        }
        Curve::Circle(c) => *c.frame(),
        Curve::Ellipse(c) => *c.frame(),
        Curve::Nurbs(n) => {
            let pts: Vec<Point3> = n.control_points().collect();
            // Three control points spread as far apart as they go: the
            // first, the farthest from it, and the farthest from the line
            // through both.
            let a0 = pts[0];
            let far = |f: &dyn Fn(Point3) -> f64| {
                pts.iter()
                    .copied()
                    .max_by(|p, q| f(*p).total_cmp(&f(*q)))
                    .expect("control points")
            };
            let b = far(&|p| p.distance(a0));
            let c = far(&|p| (p - a0).cross(b - a0).length());
            let frame = Frame::new(a0, (b - a0).cross(c - a0), b - a0).ok()?;
            let off = |p: Point3| (p - a0).dot(frame.z().get()).abs();
            if pts.iter().any(|&p| off(p) > tolerance) {
                return None;
            }
            frame
        }
    };
    Some(Surface::Plane(Plane::new(frame)))
}

/// Whether two faces' sides of a plane (`[negative, positive]` seen, each
/// from [`face_beside`] or [`face_beside_rails`] against the plane) put
/// them on opposite sides: each on one side only, on different ones, or
/// one wholly within the strip. The self-intersection check's rule for
/// blends across a section, and the re-trim's second certificate for a
/// held seam (design 642).
pub(crate) fn opposite_sides(sa: [bool; 2], sb: [bool; 2]) -> bool {
    let one = |s: [bool; 2]| s != [true, true];
    one(sa) && one(sb) && (sa[0] && sb[1] || sa[1] && sb[0] || sa == [false; 2] || sb == [false; 2])
}

/// Whether a face of a body is certified to keep at least `r` from `q`:
/// every part of its parameter box that isn't certified outside the face
/// ([`outside`]) has the sphere of radius `r` about `q`'s implicit form
/// positive all over it. `Ok(false)` where a part is signed negative
/// (inside the ball: it may lie outside the face, so this certifies
/// nothing; the search stops once parts of both signs are found),
/// `Err(Uncertain)` where a part can't be signed first. The global
/// offset's distance selection (design 299) asks it of every face near a
/// piece it keeps.
pub(crate) fn face_off_ball(
    body: &Body,
    face: FaceId,
    q: Point3,
    r: f64,
    m: &Meter,
) -> Result<bool, Failure> {
    let surface = &body.surfaces[body.faces[face].surface];
    let boundary = boundary_of(body, face).ok_or(Failure::Uncertain)?;
    let frame = crate::geom::Frame::new(
        q,
        crate::geom::Vector3::new(0.0, 0.0, 1.0),
        crate::geom::Vector3::new(1.0, 0.0, 0.0),
    )
    .map_err(|_| Failure::Uncertain)?;
    let ball = Surface::Sphere(crate::geom::Sphere::new(frame, r).map_err(|_| Failure::Uncertain)?);
    let periods = surface.periods();
    let keep = |c: Cell| !outside(body, face, &boundary, periods, c, m);
    let [negative, _] = run(
        surface,
        &ball,
        face_cell(body, face).ok_or(Failure::Uncertain)?,
        (&[], &[]),
        0.0,
        Ball::NONE,
        &keep,
        true,
        CELLS,
        1,
        m,
    )?;
    Ok(!negative)
}

/// What a face's surface does near a box: the hull of its unit normals
/// and a bound on its normal curvature over every part of the face whose
/// surface's box meets the box ([`normal_cone`]). The check's crossing
/// certificate (#303) bounds the angle two faces cross at, and how fast
/// either bends away from its tangent plane, from these.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cone {
    /// Holds `S_u × S_v / |S_u × S_v|` at every such point.
    pub(crate) n: [Interval; 3],
    /// At least `|κ_n|`, the normal curvature in any direction, at every
    /// such point.
    pub(crate) k: f64,
}

/// The most parts [`normal_cone`] examines.
pub(crate) const CONE_PARTS: usize = 1 << 10;

/// The deepest [`normal_cone`] halves a part.
const CONE_DEPTH: u32 = 24;

fn dot3(a: &[Interval; 3], b: &[Interval; 3]) -> Interval {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: &[Interval; 3], b: &[Interval; 3]) -> [Interval; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The box a part's point enclosure spans in model space.
fn image_box(j: &JVec<Interval>) -> Box3 {
    Box3::new(
        Point3::new(j[0].v.lo(), j[1].v.lo(), j[2].v.lo()),
        Point3::new(j[0].v.hi(), j[1].v.hi(), j[2].v.hi()),
    )
}

/// Parts each way of a face's parameter box [`face_boxes`] takes.
const TIGHT_PARTS: u32 = 16;

/// Certified boxes holding face `face` between them, tighter than
/// [`super::face_box`]: its surface's certified box
/// (`Sheet::jet_box_in`) over each part of a [`TIGHT_PARTS`]-square grid
/// of its parameter box, leaving out the parts certified outside it
/// ([`outside`]). `None` where a fin has no pcurve or a kept part has no
/// box. Plan 19.B's box-apart rule takes them for a stopped pair, where a
/// curved face's one box holds the whole of a stop past a seam that is
/// only part of its rim (FTC 07's torus and run).
pub(crate) fn face_boxes(body: &Body, face: FaceId, m: &Meter) -> Option<Vec<Box3>> {
    let surface = &body.surfaces[body.faces[face].surface];
    let boundary = boundary_of(body, face)?;
    let periods = surface.periods();
    let sheet = Sheet::of(surface);
    let [[u0, u1], [v0, v1]] = face_cell(body, face)?;
    let n = f64::from(TIGHT_PARTS);
    let mut out = Vec::new();
    for i in 0..TIGHT_PARTS {
        for j in 0..TIGHT_PARTS {
            let at = |a: f64, b: f64, k: u32| a + (b - a) * f64::from(k) / n;
            let c = [
                [at(u0, u1, i), at(u0, u1, i + 1)],
                [at(v0, v1, j), at(v0, v1, j + 1)],
            ];
            if outside(body, face, &boundary, periods, c, m) {
                continue;
            }
            out.push(image_box(&sheet.jet_box_in(c, m.enclosures())?));
        }
    }
    Some(out)
}

/// The cone of one part from its enclosed jets: the unit normal
/// `n = S_u × S_v / |S_u × S_v|`, and `|κ_n| ≤ ‖II‖_F / λ_min(I)` with
/// `II = [S_uu·n, S_uv·n; S_uv·n, S_vv·n]` and `I` the first fundamental
/// form, whose least eigenvalue is `(E + G)/2 - sqrt(((E - G)/2)² + F²)`
/// and at least `(EG - F²) / (E + G)`, over the part's parameters scaled
/// by constants making `|S_u|` and `|S_v|` about one.
/// Every step is outward-rounded interval arithmetic. `None` where the
/// normal or `λ_min` can't be bounded away from zero.
fn cell_cone(j: &JVec<Interval>) -> Option<Cone> {
    let col = |f: &dyn Fn(&Jet<Interval>) -> Interval| -> [Interval; 3] {
        core::array::from_fn(|i| f(&j[i]))
    };
    // Normal curvature doesn't depend on the parameterization, so `u` and
    // `v` are first scaled by constants making `|S_u|` and `|S_v|` about
    // one: unscaled, `‖II‖_F / λ_min(I)` overweights the mixed term by
    // `sqrt(E / G)` where they differ by orders of magnitude (a sweep up a
    // helix: `E` about 1, `G` about 2e-5, a bound 300 times the bend, #698).
    let scale = |k: usize| {
        let len2 = (0..3).map(|i| j[i].d[k].mag()).map(|x| x * x).sum::<f64>();
        let s = 1.0 / crate::math::sqrt(len2);
        (s.is_finite() && s > 0.0).then_some(Interval::point(s))
    };
    let (a, b) = (scale(0)?, scale(1)?);
    let times = |v: [Interval; 3], k: Interval| v.map(|x| x * k);
    let su = times(col(&|x| x.d[0]), a);
    let sv = times(col(&|x| x.d[1]), b);
    let (suu, suv, svv) = (
        times(col(&|x| x.h[0]), a * a),
        times(col(&|x| x.h[1]), a * b),
        times(col(&|x| x.h[2]), b * b),
    );
    let n = cross3(&su, &sv);
    let len = dot3(&n, &n).sqrt()?;
    if len.lo() <= 0.0 {
        return None;
    }
    let unit = [
        n[0].checked_div(len)?,
        n[1].checked_div(len)?,
        n[2].checked_div(len)?,
    ];
    let (e, f, g) = (dot3(&su, &su), dot3(&su, &sv), dot3(&sv, &sv));
    let half = Interval::point(0.5);
    let closed = half * (e + g) - ((half * (e - g)).square() + f.square()).sqrt()?;
    // `det I / tr I` is at most the least eigenvalue too, the greater being
    // at most the trace, and keeps its sign where the closed form cancels.
    let ratio = dot3(&n, &n).checked_div(e + g)?;
    let least = closed.lo().max(ratio.lo());
    if least <= 0.0 {
        return None;
    }
    let (l, mm, nn) = (dot3(&suu, &unit), dot3(&suv, &unit), dot3(&svv, &unit));
    let top = (l.square() + Interval::point(2.0) * mm.square() + nn.square()).sqrt()?;
    let k = top.hi() / least;
    Some(Cone {
        n: unit,
        k: if k == 0.0 { 0.0 } else { k.next_up() },
    })
}

/// The cone of a face's surface near `near` ([`Cone`]): [`normal_cones`]
/// of the one box.
#[cfg(test)]
pub(crate) fn normal_cone(
    body: &Body,
    face: FaceId,
    near: &Box3,
    parts: usize,
    m: &Meter,
) -> Result<Option<Cone>, Failure> {
    Ok(normal_cones(body, face, core::slice::from_ref(near), parts, m)?[0])
}

/// The cone of a face's surface near each of `nears` ([`Cone`]), in one
/// search: its parameter box, breadth first, each part carrying the boxes
/// of `nears` its surface's box meets, and halved across its longer side
/// in model space until its surface's box is no wider than half of the
/// narrowest of them. Then its cone joins each of theirs. Parts whose box
/// meets none, or certified outside the face ([`outside`]), are left out.
/// `None` for a box no part of the face meets, and for a box a part meets
/// that is still uncertain after [`CONE_DEPTH`] halvings (a face's
/// parameter square may collapse at a vertex, where it has no normal:
/// only the boxes reaching there go without a cone, #303).
/// `Err(Uncertain)` past `parts` parts, or for a face with a fin that has
/// no pcurve.
pub(crate) fn normal_cones(
    body: &Body,
    face: FaceId,
    nears: &[Box3],
    parts: usize,
    m: &Meter,
) -> Result<Vec<Option<Cone>>, Failure> {
    let surface = &body.surfaces[body.faces[face].surface];
    let boundary = boundary_of(body, face).ok_or(Failure::Uncertain)?;
    let periods = surface.periods();
    let sheet = Sheet::of(surface);
    let fine: Vec<f64> = nears
        .iter()
        .map(|n| (n.max() - n.min()).length() / 2.0)
        .collect();
    let mut cones: Vec<Option<Cone>> = vec![None; nears.len()];
    // Boxes a part met that couldn't be bounded: they get no cone.
    let mut unbounded = vec![false; nears.len()];
    let mut budget = parts;
    let all: Vec<usize> = (0..nears.len()).collect();
    let whole = face_cell(body, face).ok_or(Failure::Uncertain)?;
    let mut queue = VecDeque::from([(whole, 0u32, all)]);
    while let Some((c, depth, near)) = queue.pop_front() {
        budget = budget.checked_sub(1).ok_or(Failure::Uncertain)?;
        m.charge(sheet.cost())?;
        let j = sheet.jet_box_in(c, m.enclosures());
        let near = match &j {
            Some(j) => {
                let bx = image_box(j);
                let near: Vec<usize> = near
                    .into_iter()
                    .filter(|&i| bx.intersects(&nears[i]))
                    .collect();
                if near.is_empty() || outside(body, face, &boundary, periods, c, m) {
                    continue;
                }
                let finest = near.iter().map(|&i| fine[i]).fold(f64::INFINITY, f64::min);
                if (bx.max() - bx.min()).length() <= finest
                    && let Some(here) = cell_cone(j)
                {
                    for &i in &near {
                        cones[i] = Some(match cones[i] {
                            None => here,
                            Some(k) => Cone {
                                n: core::array::from_fn(|x| k.n[x].hull(here.n[x])),
                                k: k.k.max(here.k),
                            },
                        });
                    }
                    continue;
                }
                near
            }
            None => near,
        };
        if depth == CONE_DEPTH {
            for &i in &near {
                unbounded[i] = true;
            }
            continue;
        }
        let [[u0, u1], [v0, v1]] = c;
        let across_u = match &j {
            Some(j) => {
                let len = |k: usize| (0..3).map(|i| j[i].d[k].mag()).fold(0.0, f64::max);
                len(0) * (u1 - u0) >= len(1) * (v1 - v0)
            }
            None => u1 - u0 >= v1 - v0,
        };
        if across_u {
            let mid = (u0 + u1) / 2.0;
            queue.push_back(([[u0, mid], [v0, v1]], depth + 1, near.clone()));
            queue.push_back(([[mid, u1], [v0, v1]], depth + 1, near));
        } else {
            let mid = (v0 + v1) / 2.0;
            queue.push_back(([[u0, u1], [v0, mid]], depth + 1, near.clone()));
            queue.push_back(([[u0, u1], [mid, v1]], depth + 1, near));
        }
    }
    for (cone, &out) in cones.iter_mut().zip(&unbounded) {
        if out {
            *cone = None;
        }
    }
    Ok(cones)
}

/// Whether `inner` lies inside `outer`.
fn within(inner: &Box3, outer: &Box3) -> bool {
    let (a, b) = (inner.min(), inner.max());
    let (c, d) = (outer.min(), outer.max());
    a.x >= c.x && a.y >= c.y && a.z >= c.z && b.x <= d.x && b.y <= d.y && b.z <= d.z
}

/// An upper bound on `|p × q|` over every `p` in `a` and `q` in `b`: for
/// unit vectors, the sine of the greatest angle between lines along them,
/// at most one. Each component of the enclosed cross product is at most
/// its greatest magnitude.
pub(crate) fn sine_most(a: &[Interval; 3], b: &[Interval; 3]) -> f64 {
    let most = |x: Interval| x.lo().abs().max(x.hi().abs());
    let sum = cross3(a, b).iter().fold(Interval::point(0.0), |acc, &x| {
        acc + Interval::point(most(x)).square()
    });
    sum.sqrt().map_or(1.0, |r| r.hi().min(1.0))
}

/// A lower bound on `|p × q|` over every `p` in `a` and `q` in `b`: for
/// unit vectors, the sine of the least angle between lines along them.
/// Each component of the enclosed cross product is at least its least
/// magnitude, zero where it may vanish.
pub(crate) fn sine_apart(a: &[Interval; 3], b: &[Interval; 3]) -> f64 {
    let least = |x: Interval| {
        if x.lo() > 0.0 {
            x.lo()
        } else if x.hi() < 0.0 {
            -x.hi()
        } else {
            0.0
        }
    };
    let sum = cross3(a, b).iter().fold(Interval::point(0.0), |acc, &x| {
        acc + Interval::point(least(x)).square()
    });
    sum.sqrt().map_or(0.0, |r| r.lo().max(0.0))
}

/// How many boundary pieces a ray reads for one unit (#1954, #2189): a
/// tilted rim's plane fillets have loops of thousands, whose rays took
/// most of its check's time and counted nothing. A face of few pieces
/// charges nothing, as before 38.E.
const PIECES_A_UNIT: u64 = 64;

/// Whether a part of a face's parameter plane is certified outside the
/// face: its boundary doesn't pass through the part, and the part's
/// middle is outside it. A unit is charged for every [`PIECES_A_UNIT`]
/// boundary pieces the rays read; past the budget the answer stands, and
/// the search's own next charge stops it.
fn outside(
    body: &Body,
    face: FaceId,
    boundary: &Rim<'_>,
    periods: (Option<f64>, Option<f64>),
    c: Cell,
    m: &Meter,
) -> bool {
    let crossed = (0..boundary.curves.len()).any(|k| boundary.meets(k, c, periods));
    let [[u0, u1], [v0, v1]] = c;
    let middle = Point2::new((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    if crossed {
        return false;
    }
    let tested = core::cell::Cell::new(0);
    let out = boundary
        .index
        .get_or_init(|| FaceIndex::new(body, face))
        .is_outside(body, middle, &tested);
    let _ = m.charge(tested.get() / PIECES_A_UNIT);
    out
}

/// The most parts [`box_off_face`] examines over one search's calls: a
/// crossing's parts, which never sign, each ask it again (#1697's twin
/// asked 134,000 times without a cap).
pub(crate) const OFF_PARTS: usize = 1 << 14;

/// The deepest [`box_off_face`] quarters a part.
const OFF_DEPTH: u32 = 24;

/// Whether no point of `face` lies in `bx`: every part of the parameters
/// the face lies over ([`face_cell`]) either has its surface's certified box missing `bx` or
/// is certified outside the face ([`outside`]), each part quartered
/// until one holds, [`OFF_DEPTH`] quarterings at most, each part taken
/// from `parts`, which the calls of one search share ([`OFF_PARTS`]).
/// Near a vertex two faces share, a tangent wedge's surfaces pass
/// close together but each beside the other face, not over it; a
/// crossing has points over both (#1697, design 1763: what a vertex's
/// [`Ball`] asks of the other face within the strip). `false` where a
/// fin has no pcurve, an enclosure fails, or the parts run out; each
/// part is charged its sheet's cost.
pub(crate) fn box_off_face(
    body: &Body,
    face: FaceId,
    bx: &Box3,
    parts: &core::cell::Cell<usize>,
    m: &Meter,
) -> bool {
    let surface = &body.surfaces[body.faces[face].surface];
    let (Some(boundary), Some(whole)) = (boundary_of(body, face), face_cell(body, face)) else {
        return false;
    };
    // A point of the face in the box settles it: no part holding that
    // point could ever be left out, and quartering towards it would only
    // end at [`OFF_DEPTH`]. Its vertices first (parts beside the shared
    // vertex hold it), then each part's middle.
    let holds = |p: Point3| {
        let (lo, hi) = (bx.min(), bx.max());
        (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y) && (lo.z..=hi.z).contains(&p.z)
    };
    let vertex_in = body.face_loops(face).any(|l| {
        body.loop_fins(l).any(|fin| {
            let e = &body.edges[body.fins[fin].edge];
            holds(body.vertices[e.start].point) || holds(body.vertices[e.end].point)
        })
    });
    if m.charge(1).is_err() || vertex_in {
        return false;
    }
    let periods = surface.periods();
    let sheet = Sheet::of(surface);
    let mut stack = vec![(whole, 0u32)];
    while let Some((c, depth)) = stack.pop() {
        match parts.get().checked_sub(1) {
            Some(left) => parts.set(left),
            None => return false,
        }
        if m.charge(sheet.cost()).is_err() {
            return false;
        }
        // A part whose enclosure fails (a pipe's over a long stretch of
        // its spine) is quartered like one that meets the box.
        let p = sheet.jet_box_in(c, m.enclosures());
        if p.is_some_and(|p| !image_box(&p).intersects(bx))
            || outside(body, face, &boundary, periods, c, m)
        {
            continue;
        }
        if depth == OFF_DEPTH {
            return false;
        }
        let [[u0, u1], [v0, v1]] = c;
        let (um, vm) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
        if holds(surface.point(um, vm))
            && matches!(
                point_in_face(body, face, Point2::new(um, vm)),
                Ok(Place::Inside)
            )
        {
            return false;
        }
        for q in [
            [[u0, um], [v0, vm]],
            [[um, u1], [v0, vm]],
            [[u0, um], [vm, v1]],
            [[um, u1], [vm, v1]],
        ] {
            stack.push((q, depth + 1));
        }
    }
    true
}

/// The most parts [`face_within`] examines.
const WITHIN_PARTS: usize = 1 << 12;

/// Whether all of `face` that lies in `bx` is certified within `limit` of
/// the surface `other`: every part of its parameters ([`face_cell`]) has
/// its surface's box missing `bx`, or `other`'s implicit form over it
/// bounds its distance by `limit` ([`Implicit::distance_bound`]), each
/// part quartered until one holds. `false` where that can't be told:
/// `other` has no implicit form, an enclosure fails, or the parts
/// ([`WITHIN_PARTS`]) or the quarterings ([`OFF_DEPTH`]) run out.
pub(crate) fn face_within(
    body: &Body,
    face: FaceId,
    other: &Surface,
    bx: &Box3,
    limit: f64,
    m: &Meter,
) -> bool {
    let (Some(imp), Some(whole)) = (Implicit::of(other), face_cell(body, face)) else {
        return false;
    };
    let field = Field {
        sheet: Sheet::of(&body.surfaces[body.faces[face].surface]),
        form: Form::Implicit(&imp),
        table: m.enclosures(),
        memo: None,
    };
    let mut stack = vec![(whole, 0u32)];
    let mut parts = WITHIN_PARTS;
    while let Some((c, depth)) = stack.pop() {
        if parts == 0 || m.charge(field.sheet.cost()).is_err() {
            return false;
        }
        parts -= 1;
        if let Some(j) = field.sheet.jet_box_in(c, m.enclosures()) {
            let here = image_box(&j);
            if !here.intersects(bx) {
                continue;
            }
            let (lo, hi) = (here.min(), here.max());
            let mut local = imp.local(lo.to_vector());
            for k in 1..8 {
                let x = if k & 1 == 0 { lo.x } else { hi.x };
                let y = if k & 2 == 0 { lo.y } else { hi.y };
                let z = if k & 4 == 0 { lo.z } else { hi.z };
                let corner = imp.local(Point3::new(x, y, z).to_vector());
                local = core::array::from_fn(|i| local[i].hull(corner[i]));
            }
            let f = field.enclose(c).map(|e| e.v.lo().abs().max(e.v.hi().abs()));
            if f.is_some_and(|f| imp.distance_bound(f, local) <= limit) {
                continue;
            }
        }
        if depth == OFF_DEPTH {
            return false;
        }
        let [[u0, u1], [v0, v1]] = c;
        let (um, vm) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
        for q in [
            [[u0, um], [v0, vm]],
            [[um, u1], [v0, vm]],
            [[u0, um], [vm, v1]],
            [[um, u1], [vm, v1]],
        ] {
            stack.push((q, depth + 1));
        }
    }
    true
}

/// The boundary of a face for [`outside`]: each fin's pcurve over its
/// range; `None` where a fin has none.
fn boundary_of(body: &Body, face: FaceId) -> Option<Rim<'_>> {
    let mut out = Vec::new();
    for l in body.face_loops(face) {
        for fin in body.loop_fins(l) {
            let pc = body.fins[fin].pcurve?;
            let [s0, s1] = body.edges[body.fins[fin].edge]
                .interval
                .map(|t| pc.param(t));
            out.push((&body.curves2[pc.curve], [s0.min(s1), s0.max(s1)]));
        }
    }
    Some(Rim::new(out))
}

/// The most boxes of halved pieces a [`Rim`] keeps: past it they are
/// found again. 65,536 take about 4 MB.
const RIM_BOXES: usize = 1 << 16;

/// A face's boundary for one search's calls of [`outside`]: each fin's
/// pcurve over its range, the boxes of their halves found so far, and the
/// face's index, made when first asked. Each call cut the pcurves and
/// walked the face's loops again, thousands of times a search (#1954,
/// #2189). What it answers doesn't depend on what it keeps.
struct Rim<'a> {
    curves: Vec<(&'a Curve2, [f64; 2])>,
    /// By the curve's index and the half's place in the tree of halves:
    /// the whole is 1, and the halves of `n` are `2 n` and `2 n + 1`.
    boxes: RefCell<HashMap<(usize, u32), Box2>>,
    index: OnceCell<FaceIndex>,
}

impl<'a> Rim<'a> {
    fn new(curves: Vec<(&'a Curve2, [f64; 2])>) -> Self {
        Self {
            curves,
            boxes: RefCell::default(),
            index: OnceCell::new(),
        }
    }

    /// Whether curve `k` may meet `cell`, moved by any whole number of
    /// periods: its box over its range does, and so does the box of a
    /// half of it, down to [`BOUNDARY_DEPTH`] halvings.
    fn meets(&self, k: usize, cell: Cell, periods: (Option<f64>, Option<f64>)) -> bool {
        self.half_meets((k, 1), self.curves[k].1, cell, periods, BOUNDARY_DEPTH)
    }

    /// [`Rim::meets`] for the half at `(k, node)`, over `[r0, r1]`.
    fn half_meets(
        &self,
        (k, node): (usize, u32),
        [r0, r1]: [f64; 2],
        cell: Cell,
        periods: (Option<f64>, Option<f64>),
        depth: u32,
    ) -> bool {
        let met = box_meets(&self.half_box((k, node), [r0, r1]), cell, periods);
        if !met || depth == 0 {
            return met;
        }
        let m = (r0 + r1) / 2.0;
        self.half_meets((k, 2 * node), [r0, m], cell, periods, depth - 1)
            || self.half_meets((k, 2 * node + 1), [m, r1], cell, periods, depth - 1)
    }

    /// The half's box, kept.
    fn half_box(&self, at: (usize, u32), range: [f64; 2]) -> Box2 {
        if let Some(b) = self.boxes.borrow().get(&at) {
            return *b;
        }
        let b = piece_box(self.curves[at.0].0, range);
        let mut boxes = self.boxes.borrow_mut();
        if boxes.len() < RIM_BOXES {
            boxes.insert(at, b);
        }
        b
    }
}

/// Whether two faces are certified apart: the first's surface over its
/// face's parameter box against the second's over its own, leaving out
/// parts of either certified outside its face ([`outside`]). `budget`
/// pairs of parts at most.
pub(crate) fn faces_apart(
    (ba, fa): (&Body, FaceId),
    (bb, fb): (&Body, FaceId),
    budget: usize,
    m: &Meter,
) -> bool {
    let (Some(ra), Some(rb)) = (
        super::face::face_rect(ba, fa),
        super::face::face_rect(bb, fb),
    ) else {
        return false;
    };
    let (Some(wa), Some(wb)) = (boundary_of(ba, fa), boundary_of(bb, fb)) else {
        return false;
    };
    let sa = &ba.surfaces[ba.faces[fa].surface];
    let sb = &bb.surfaces[bb.faces[fb].surface];
    // Surfaces one within the resolution are one surface, however far
    // apart their exact forms lie: two planes a few ulps apart are apart
    // exactly, but their faces overlap (#585: Voron's molex body, its
    // halves' planes 4e-17 m apart, certified apart here, so the check
    // never listed their overlap and the self-union never cancelled it).
    // `face_face_over` takes such planes as coincident (`planes_within`).
    // On one surface, faces are apart only where their regions are.
    let slack = super::face::max_tolerance((ba, fa)).max(super::face::max_tolerance((bb, fb)));
    let one = super::coincide::coincident(sa, sb).is_some()
        || super::face::overlap(
            &super::face::face_box(ba, fa),
            &super::face::face_box(bb, fb),
            slack,
        )
        .is_some_and(|region| super::coincide::planes_within(sa, sb, &region).is_some());
    if one {
        return match (plane_rect(ba, fa), plane_rect(bb, fb)) {
            (Some(ra), Some(rb)) => rects_apart(sa, ra, sb, rb, slack),
            _ => false,
        };
    }
    let skip_a = |c: Cell| outside(ba, fa, &wa, sa.periods(), c, m);
    let skip_b = |c: Cell| outside(bb, fb, &wb, sb.periods(), c, m);
    super::general::apart_within(sa, ra, sb, Some(rb), &skip_a, &skip_b, budget, m) == Some(true)
}

/// A planar face's box in its plane's parameters, tight round its arcs
/// ([`Curve2::arc_bounds`]): its outer boundary's, which holds the face.
/// `None` for a face not on a plane, with no loops, with a lone vertex
/// or with a fin that has no pcurve.
fn plane_rect(body: &Body, face: FaceId) -> Option<Cell> {
    if !matches!(body.surfaces[body.faces[face].surface], Surface::Plane(_)) {
        return None;
    }
    let mut out: Option<Box2> = None;
    for l in body.face_loops(face) {
        if body.loops[l].vertex.is_some() {
            return None;
        }
        for fin in body.loop_fins(l) {
            let pc = body.fins[fin].pcurve?;
            let [s0, s1] = body.edges[body.fins[fin].edge]
                .interval
                .map(|t| pc.param(t));
            let b = body.curves2[pc.curve].arc_bounds([s0.min(s1), s0.max(s1)]);
            out = Some(out.map_or(b, |o| o.union(&b)));
        }
    }
    let b = out?;
    Some([[b.min().x, b.max().x], [b.min().y, b.max().y]])
}

/// Faces on planes one within the resolution are apart where their
/// parameter rectangles are: the second's carried into the first's plane
/// by its four corners (planes parallel within the resolution map a
/// rectangle onto a parallelogram, so the corners' box holds it), and
/// the two each grown by `slack`, the faces' widest tolerance, missing:
/// so they must lie more than twice `slack` apart (PR #1674's review).
/// Each face lies over its rectangle, so faces whose rectangles miss
/// share no point of the plane (Voron's molex body: two slivers of one
/// plane 7 mm apart, whose tolerant arcs' boxes overlap, #585).
fn rects_apart(sa: &Surface, ra: Cell, sb: &Surface, rb: Cell, slack: f64) -> bool {
    let gap = 2.0 * slack;
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for (u, v) in [
        (rb[0][0], rb[1][0]),
        (rb[0][1], rb[1][0]),
        (rb[0][0], rb[1][1]),
        (rb[0][1], rb[1][1]),
    ] {
        let (x, y) = sa.project(sb.point(u, v)).param;
        lo = [lo[0].min(x), lo[1].min(y)];
        hi = [hi[0].max(x), hi[1].max(y)];
    }
    lo[0] - gap > ra[0][1]
        || hi[0] + gap < ra[0][0]
        || lo[1] - gap > ra[1][1]
        || hi[1] + gap < ra[1][0]
}

/// A face's box in its surface's parameter plane: its pcurves', or the
/// surface's domain for a face with no loops. Along a periodic direction
/// it is the shortest stretch holding every pcurve's range moved by whole
/// periods, so a face across the seam (a quarter of a torus's tube about
/// `v = 0`) isn't taken round the whole period. It holds the face's
/// boundary, not always the face: a certificate searches [`face_cell`].
pub(crate) fn parameter_box(body: &Body, f: FaceId) -> Cell {
    let surface = &body.surfaces[body.faces[f].surface];
    let mut ranges: [Vec<[f64; 2]>; 2] = [Vec::new(), Vec::new()];
    for l in body.face_loops(f) {
        if let Some(x) = body.loops[l].vertex {
            let (pu, pv) = surface.project(body.vertices[x].point).param;
            ranges[0].push([pu, pu]);
            ranges[1].push([pv, pv]);
        }
        for fin in body.loop_fins(l) {
            if let Some(pc) = body.fins[fin].pcurve {
                let [s0, s1] = body.edges[body.fins[fin].edge]
                    .interval
                    .map(|t| pc.param(t));
                let b = body.curves2[pc.curve].bounds([s0.min(s1), s0.max(s1)]);
                ranges[0].push([b.min().x, b.max().x]);
                ranges[1].push([b.min().y, b.max().y]);
            }
        }
    }
    if ranges[0].is_empty() {
        return surface.domain();
    }
    let (pu, pv) = surface.periods();
    [circular_hull(&ranges[0], pu), circular_hull(&ranges[1], pv)]
}

/// The parameters a certificate about a face has to search: a box holding
/// every point of the face. The face can run past its boundary's hull
/// ([`parameter_box`]), over a sphere's pole or round the back of a closed
/// surface with a piece cut out, as far as [`super::face::face_rect`]
/// says. No boundary passes through a stretch the hull leaves out, so the
/// face holds the whole of it or none: a point in its middle tells which
/// ([`point_in_face`]), and a stretch the face holds, or that can't be
/// told, is searched too. Elsewhere this is the hull itself, a quarter of
/// a tube a quarter and not the whole turn. `None` for a fin with no
/// pcurve or a direction with no bound.
pub(crate) fn face_cell(body: &Body, face: FaceId) -> Option<Cell> {
    let hull = parameter_box(body, face);
    if body.face_loops(face).next().is_none() {
        return Some(hull); // the whole domain
    }
    let rect = super::face::face_rect(body, face)?;
    let surface = &body.surfaces[body.faces[face].surface];
    let (pu, pv) = surface.periods();
    let mut out = hull;
    for (k, period) in [pu, pv].into_iter().enumerate() {
        let other = (hull[1 - k][0] + hull[1 - k][1]) / 2.0;
        // Whether the face may hold the stretch between `a` and `b`.
        let held = |a: f64, b: f64| {
            let mid = (a + b) / 2.0;
            let at = if k == 0 {
                Point2::new(mid, other)
            } else {
                Point2::new(other, mid)
            };
            a < b && !matches!(point_in_face(body, face, at), Ok(Place::Outside))
        };
        let [lo, hi] = hull[k];
        match period {
            Some(p) => {
                if held(hi, lo + p) {
                    out[k] = rect[k];
                }
            }
            None => {
                if held(rect[k][0], lo) {
                    out[k][0] = rect[k][0];
                }
                if held(hi, rect[k][1]) {
                    out[k][1] = rect[k][1];
                }
            }
        }
    }
    Some(out)
}

/// The shortest stretch holding every range, each moved by whole periods
/// where there is a period.
fn circular_hull(ranges: &[[f64; 2]], period: Option<f64>) -> [f64; 2] {
    let plain = ranges
        .iter()
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], r| {
            [a.min(r[0]), b.max(r[1])]
        });
    let Some(p) = period else {
        return plain;
    };
    if ranges.iter().any(|r| r[1] - r[0] >= p) {
        return plain;
    }
    // Each range by its start in [0, p), merged where they overlap; the
    // hull runs round from the end of the widest gap.
    let mut arcs: Vec<[f64; 2]> = ranges
        .iter()
        .map(|r| {
            let a = r[0].rem_euclid(p);
            [a, a + (r[1] - r[0])]
        })
        .collect();
    arcs.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for a in arcs {
        match merged.last_mut() {
            Some(m) if a[0] <= m[1] => m[1] = m[1].max(a[1]),
            _ => merged.push(a),
        }
    }
    // The last may run on past the period over the first ones: they are
    // one arc, or the widest gap found would hold part of a range.
    while let [first, .., last] = merged[..]
        && first[0] + p <= last[1]
    {
        merged.remove(0);
        if let Some(l) = merged.last_mut() {
            l[1] = l[1].max(first[1] + p);
        }
    }
    let n = merged.len();
    let (mut best, mut start) = (f64::NEG_INFINITY, merged[0][0]);
    for i in 0..n {
        let next = if i + 1 < n {
            merged[i + 1][0]
        } else {
            merged[0][0] + p
        };
        let gap = next - merged[i][1];
        if gap > best {
            best = gap;
            start = next;
        }
    }
    if best <= 0.0 {
        return plain;
    }
    let lo = start;
    let hi = start + p - best;
    // In the period the first range lies in, so the box meets the face's
    // own pcurves.
    let shift = ((plain[0] - lo) / p).round() * p;
    [lo + shift, hi + shift]
}

/// The box of a plane curve's exact Bézier pieces' control hulls over a
/// range (not the whole curve's, as [`Curve2::bounds`] gives a circle),
/// grown by `1e-12` of its size so that the boxes of neighbouring ranges,
/// whose hulls are rounded apart, meet.
fn piece_box(c: &Curve2, [a, b]: [f64; 2]) -> Box2 {
    #[cfg(test)]
    BOXED.with(|n| n.set(n.get() + 1));
    let (lo, hi) = if a == b {
        let p = c.point(a).to_vector();
        (p, p)
    } else {
        let chain = Chain2::new(c, a, b);
        (chain.lo, chain.hi)
    };
    let k = 1e-12 * (1.0 + lo.x.abs().max(lo.y.abs()).max(hi.x.abs()).max(hi.y.abs()));
    let g = Vector2::new(k, k);
    Box2::new(Point2::ORIGIN + (lo - g), Point2::ORIGIN + (hi + g))
}

/// How many times a piece of a face's boundary is halved, at most, to
/// find whether it meets a part of the box.
const BOUNDARY_DEPTH: u32 = 16;

/// Whether a box of parameters meets `cell`, moved by some whole number
/// of periods.
fn box_meets(b: &Box2, cell: Cell, (pu, pv): (Option<f64>, Option<f64>)) -> bool {
    let hit = |p: Option<f64>, [lo, hi]: [f64; 2], [c0, c1]: [f64; 2]| match p {
        None => hi >= c0 && lo <= c1,
        // Some whole number of periods brings [lo, hi] onto [c0, c1].
        Some(p) => ((c0 - hi) / p).ceil() <= ((c1 - lo) / p).floor(),
    };
    hit(pu, [b.min().x, b.max().x], cell[0]) && hit(pv, [b.min().y, b.max().y], cell[1])
}

/// The boxes of `n` pieces of each curve over its range, each halved
/// while it is wider than half of `w` across both parameters, moved by whole
/// periods along each periodic direction to every place they meet
/// `cell` (pcurves unwrap across seams, so a curve may lie any number of
/// periods from the face's box).
fn pieces_of(
    curves: &[(&Curve2, [f64; 2])],
    n: u32,
    (pu, pv): (Option<f64>, Option<f64>),
    cell: Cell,
    w: [f64; 2],
) -> Vec<Cell> {
    let shifts = |p: Option<f64>, [lo, hi]: [f64; 2], [c0, c1]: [f64; 2]| -> Vec<f64> {
        match p {
            None => vec![0.0],
            Some(p) => {
                let first = ((c0 - hi) / p).floor() as i64;
                let last = ((c1 - lo) / p).ceil() as i64;
                (first..=last).map(|k| k as f64 * p).collect()
            }
        }
    };
    let mut out = Vec::new();
    for &(c, [r0, r1]) in curves {
        let mut stack: Vec<([f64; 2], u32)> = (0..n)
            .rev()
            .map(|i| {
                let at = |k: u32| r0 + (r1 - r0) * f64::from(k) / f64::from(n);
                ([at(i), at(i + 1)], 0)
            })
            .collect();
        while let Some(([a, b], depth)) = stack.pop() {
            let bx = piece_box(c, [a, b]);
            let (x, y) = ([bx.min().x, bx.max().x], [bx.min().y, bx.max().y]);
            // A piece wider across both directions than half the strip
            // can't cover a part beside it either way: it is halved, up
            // to [`PIECE_DEPTH`] times.
            let wide = w[0] > 0.0
                && w[1] > 0.0
                && (x[1] - x[0]) > w[0] / 2.0
                && (y[1] - y[0]) > w[1] / 2.0;
            let m = (a + b) / 2.0;
            if wide && depth < PIECE_DEPTH && a < m && m < b {
                stack.push(([m, b], depth + 1));
                stack.push(([a, m], depth + 1));
                continue;
            }
            for du in shifts(pu, x, cell[0]) {
                for dv in shifts(pv, y, cell[1]) {
                    out.push([[x[0] + du, x[1] + du], [y[0] + dv, y[1] + dv]]);
                }
            }
        }
    }
    out
}

/// The signs `F` takes (`[negative, positive]`) over the parts of `cell`
/// outside the strip round `rails` and `points` that `keep` doesn't rule
/// out, every one signed; `stop` returns as soon as both are seen.
/// `weight` multiplies each part's charge: 1, or [`RAIL_COST`] for a rails
/// search (plan 26.B).
#[allow(clippy::too_many_arguments)]
fn run(
    surface: &Surface,
    other: &Surface,
    cell: Cell,
    (rails, points): (&[(&Curve2, [f64; 2])], &[Point3]),
    strip: f64,
    ball: Ball<'_>,
    keep: &dyn Fn(Cell) -> bool,
    stop: bool,
    cells: usize,
    weight: u64,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    m.capped(Scope::Beside, || {
        signs(
            surface,
            other,
            cell,
            (rails, points),
            strip,
            ball,
            keep,
            stop,
            cells,
            weight,
            m,
        )
    })
}

/// What a part of a rails search costs, in units of its sheet's cost
/// (design 1213, plan 26.B): the five tests it makes, where a part was
/// charged for one: its nearness to the rails' ends, its coverage along
/// each parameter, its place in the face, and the other surface's field
/// over it. Census XVII found a re-trim's held pairs spending 7.7 µs a
/// unit here (NIST FTC 07 rd: 681,928 units in 5.23 s on cox-worker-2),
/// against 0.2 to 5 for every other met pair. Only rails searches take
/// it ([`face_beside_rails`], [`face_beside_rails_near`], which only
/// `intersect::known` calls): `face_beside`, `beside` and the offsets'
/// searches were calibrated on one unit a part and keep it.
const RAIL_COST: u64 = 5;

/// The most parts [`strip_bound`] halves a parameter box into.
const STRIP_PARTS: usize = 256;

/// Bounds on `|S_u|` and `|S_v|` over `cell` ([`first_bound`]), for
/// turning the strip's width into parameters. Where the surface's
/// enclosure fails over the whole box (a sweep along three turns of a
/// helix, whose frame can't be enclosed over more than a part of a turn,
/// #698), the greatest bound over parts of it, each halved along its
/// longer side, up to [`STRIP_PARTS`] parts: infinite (a strip of no
/// width) only past that.
fn strip_bound(surface: &Surface, cell: Cell) -> (f64, f64) {
    let whole = first_bound(surface, cell);
    if whole.0.is_finite() && whole.1.is_finite() {
        return whole;
    }
    let (mut lu, mut lv) = (0.0f64, 0.0f64);
    let mut queue = VecDeque::from([cell]);
    let mut parts = 1;
    while let Some(c) = queue.pop_front() {
        let (bu, bv) = first_bound(surface, c);
        if bu.is_finite() && bv.is_finite() {
            lu = lu.max(bu);
            lv = lv.max(bv);
            continue;
        }
        parts += 1;
        if parts > STRIP_PARTS {
            return whole;
        }
        let [[u0, u1], [v0, v1]] = c;
        if u1 - u0 >= v1 - v0 {
            let m = (u0 + u1) / 2.0;
            queue.push_back([[u0, m], [v0, v1]]);
            queue.push_back([[m, u1], [v0, v1]]);
        } else {
            let m = (v0 + v1) / 2.0;
            queue.push_back([[u0, u1], [v0, m]]);
            queue.push_back([[u0, u1], [m, v1]]);
        }
    }
    (lu, lv)
}

#[allow(clippy::too_many_arguments)]
fn signs(
    surface: &Surface,
    other: &Surface,
    cell: Cell,
    (rails, points): (&[(&Curve2, [f64; 2])], &[Point3]),
    strip: f64,
    ball: Ball<'_>,
    keep: &dyn Fn(Cell) -> bool,
    stop: bool,
    cells: usize,
    weight: u64,
    m: &Meter,
) -> Result<[bool; 2], Failure> {
    let imp = Implicit::of(other);
    let sheet = Sheet::of(surface);
    let field = imp.as_ref().map(|imp| Field {
        sheet,
        form: Form::Implicit(imp),
        table: m.enclosures(),
        memo: None,
    });
    let (lu, lv) = strip_bound(surface, cell);
    let w = [strip / lu, strip / lv];
    let pieces = pieces_of(rails, PIECES, surface.periods(), cell, w);
    // A part near a rail's end, which coverage along it can't reach.
    let ends: Vec<Point3> = rails
        .iter()
        .flat_map(|&(c, [r0, r1])| [r0, r1].map(|t| surface.point_at(c, t)))
        .collect();
    // Whether every point of a part lies within `r` of one of `qs`.
    let near = |qs: &[Point3], c: Cell, r: f64| {
        if qs.is_empty() {
            return false;
        }
        let Some(p) = sheet.jet_box_in(c, m.enclosures()) else {
            return false;
        };
        qs.iter().any(|q| {
            let far = |k: usize, x: f64| (p[k].v.lo() - x).abs().max((p[k].v.hi() - x).abs());
            let q = q.to_array();
            let d2: f64 = (0..3).map(|k| far(k, q[k]) * far(k, q[k])).sum();
            d2 <= r * r
        })
    };
    // Round a vertex, parts within the touch reach, and parts within the
    // strip whose ball the other face keeps clear of ([`Ball`], #1697).
    // The second costs a search of the other face, so it is asked only of
    // parts that can't be signed.
    let off_ball = |c: Cell| {
        let Some(off) = ball.off else {
            return false;
        };
        if !near(points, c, strip) {
            return false;
        }
        let Some(p) = sheet.jet_box_in(c, m.enclosures()) else {
            return false;
        };
        off(&image_box(&p))
    };
    // Along a rail, but by a vertex only where the other face keeps out.
    let railed = |c: Cell| {
        if ball.rails <= 0.0 || points.is_empty() {
            return true;
        }
        let Some(p) = sheet.jet_box_in(c, m.enclosures()) else {
            return false;
        };
        let clear = points.iter().all(|q| {
            let q = q.to_array();
            let d2: f64 = (0..3)
                .map(|k| (p[k].v.lo() - q[k]).max(q[k] - p[k].v.hi()).max(0.0))
                .map(|d| d * d)
                .sum();
            d2 > ball.rails * ball.rails
        });
        clear || ball.off.is_some_and(|off| off(&image_box(&p)))
    };
    let within = |c: Cell| {
        near(points, c, ball.reach)
            || ((covered(&pieces, c, 0, w[1])
                || covered(&pieces, c, 1, w[0])
                || near(&ends, c, strip))
                && railed(c))
    };
    // A surface with no implicit form has no side to be on: every part is
    // certified apart from it instead, under the same share of its own
    // budget as `cells` is of [`CELLS`] (a search ending within a smaller
    // budget gives what it gives under a larger one).
    if field.is_none() {
        let skip = |c: Cell| within(c) || !keep(c) || off_ball(c);
        let budget = APART_CELLS / (CELLS / cells.clamp(1, CELLS));
        return match super::general::apart(surface, cell, other, &skip, budget, m) {
            Some(true) => Ok([false, false]),
            _ => Err(Failure::Uncertain),
        };
    }
    // Breadth first, so that where the face crosses `other`, both signs
    // turn up at coarse parts, before the parts along the crossing (which
    // never sign) use up the budget.
    let mut signs = [false; 2];
    let mut budget = cells;
    let mut queue = VecDeque::from([(cell, 0u32)]);
    while let Some((c, depth)) = queue.pop_front() {
        budget = budget.checked_sub(1).ok_or(Failure::Uncertain)?;
        // A part examined (and, where it is outside the face, its
        // `point_in_face`), weighted by its enclosure's cost, and by what
        // a rails search's part does besides (`weight`, plan 26.B).
        m.charge(weight * sheet.cost())?;
        if within(c) || !keep(c) {
            continue;
        }
        let e = field.as_ref().and_then(|f| f.enclose(c));
        if let Some(e) = e
            && signed(e.v)
        {
            signs[usize::from(e.v.lo() > 0.0)] = true;
            if stop && signs == [true, true] {
                return Ok(signs);
            }
            continue;
        }
        if off_ball(c) {
            continue;
        }
        if depth == DEPTH {
            return Err(Failure::Uncertain);
        }
        let [[u0, u1], [v0, v1]] = c;
        // A part already narrower than the strip across one direction is
        // halved along whichever is wider next to the strip, towards the
        // rails' ends; otherwise along whichever adds more to the
        // enclosure.
        let (ru, rv) = ((u1 - u0) / w[0], (v1 - v0) / w[1]);
        let along_u = if ru <= 1.0 || rv <= 1.0 {
            ru >= rv
        } else {
            match e {
                Some(e) => e.d[0].mag() * (u1 - u0) >= e.d[1].mag() * (v1 - v0),
                None => u1 - u0 >= v1 - v0,
            }
        };
        if along_u {
            let m = (u0 + u1) / 2.0;
            queue.push_back(([[u0, m], [v0, v1]], depth + 1));
            queue.push_back(([[m, u1], [v0, v1]], depth + 1));
        } else {
            let m = (v0 + v1) / 2.0;
            queue.push_back(([[u0, u1], [v0, m]], depth + 1));
            queue.push_back(([[u0, u1], [m, v1]], depth + 1));
        }
    }
    Ok(signs)
}

/// Whether the pieces lying within `w` across direction `along` of every
/// point of `cell` (along `v` when `along` is 0) cover its range along
/// `along` between them.
fn covered(pieces: &[Cell], cell: Cell, along: usize, w: f64) -> bool {
    let across = 1 - along;
    let [a0, a1] = cell[along];
    let [c0, c1] = cell[across];
    let mut runs: Vec<[f64; 2]> = pieces
        .iter()
        .filter(|p| {
            p[along][1] >= a0
                && p[along][0] <= a1
                && p[across][1] - w <= c0
                && c1 <= p[across][0] + w
        })
        .map(|p| p[along])
        .collect();
    runs.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut reach = a0;
    for [a, b] in runs {
        if a > reach {
            break;
        }
        reach = reach.max(b);
    }
    reach >= a1
}

/// How many times [`in_tube`] halves an edge's range, at most.
const TUBE_DEPTH: u32 = 40;

/// Whether the ball of radius `r` about `c` lies within `tol` of some
/// point of `curve` over `range`, by the boxes of halves of the range
/// ([`crate::geom::Curve::piece_bounds`]): a piece whose box's farthest
/// corner is within `tol - r` of `c` holds a point of the curve that
/// close, so every point of the ball is within `tol` of it. Pieces whose
/// box is nowhere within `tol - r` of `c` are dropped; the rest are
/// halved, [`TUBE_DEPTH`] times at most.
fn in_tube(curve: &crate::geom::Curve, range: [f64; 2], c: Point3, r: f64, tol: f64) -> bool {
    let room = tol - r;
    if room <= 0.0 {
        return false;
    }
    let mut stack = vec![(range, 0u32)];
    while let Some((iv, depth)) = stack.pop() {
        let bx = curve.piece_bounds(iv);
        let (q, l, h) = (c.to_array(), bx.min().to_array(), bx.max().to_array());
        let (mut near, mut far) = (0.0f64, 0.0f64);
        for k in 0..3 {
            let below = (l[k] - q[k]).max(0.0) + (q[k] - h[k]).max(0.0);
            let most = (q[k] - l[k]).abs().max((h[k] - q[k]).abs());
            near += below * below;
            far += most * most;
        }
        if far <= room * room {
            return true;
        }
        if near > room * room || depth >= TUBE_DEPTH {
            continue;
        }
        let mid = (iv[0] + iv[1]) / 2.0;
        if !(iv[0] < mid && mid < iv[1]) {
            continue;
        }
        stack.push(([iv[0], mid], depth + 1));
        stack.push(([mid, iv[1]], depth + 1));
    }
    false
}

/// The most parts [`face_cover`] examines, in all.
pub(crate) const COVER_CELLS: usize = 1 << 12;

/// The deepest [`face_cover`] halves a part, one parameter at a time.
const COVER_DEPTH: u32 = 48;

/// What settled the parts of a [`face_cover`], by rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cover {
    /// Parts examined.
    pub(crate) parts: usize,
    /// Parts whose patch misses every box of the region.
    pub(crate) away: usize,
    /// Parts whose ball lies within the reach of a shared vertex.
    pub(crate) reach: usize,
    /// Rule 1: the other surface's implicit form signed over the part.
    pub(crate) apart: usize,
    /// Rule 2: the part certified outside its own face.
    pub(crate) outside_a: usize,
    /// Rule 3: the other face certified off the part's ball.
    pub(crate) outside_b: usize,
    /// Rule 4: the part's ball within an edge's tolerance tube.
    pub(crate) tube: usize,
}

/// The tangent-vertex cover (design 1454): that faces `a` and `b`,
/// sharing `vertices`, have no common point in `region` (boxes in model
/// space) but within `reach` of a shared vertex or within the tolerance
/// tube of an edge of either face at one.
///
/// Face `a`'s parameter box is halved breadth first, along whichever
/// parameter adds more to the enclosure. A part's patch is its certified
/// box (`Sheet::jet_box_in`), its ball the box's middle and half
/// diagonal. A part whose patch misses every box of `region`, or whose
/// ball lies within `reach` of a shared vertex (a touch, by the rule
/// `prune` applies), is left out; any other is settled by:
/// 1. `b`'s implicit form signed over the part: `a` keeps off `b`'s
///    surface there;
/// 2. the part certified outside face `a` ([`outside`]);
/// 3. the ball within the tolerance tube of an edge of `a` or `b` at a
///    shared vertex ([`in_tube`]): a contact there is on that face's
///    boundary, a touch;
/// 4. face `b` certified off the ball ([`face_off_ball`]), tried last as
///    it costs the most.
///
/// (The design numbers the tube 4 and `b`'s region 3; the order here is
/// by cost.) A part none settles is halved, to [`COVER_DEPTH`]. Every
/// rule is a certified exclusion or a tube the kernel counts as
/// boundary, so a common point inside both faces, clear of every tube
/// and reach, settles in no part. `Ok` with the counts where every part
/// settled; `Err(Uncertain)` where `b`'s surface has no implicit form, a
/// fin of either face has no pcurve, a patch can't be enclosed, a part
/// is past [`COVER_DEPTH`] or past `cells` parts, or the meter halts.
#[allow(clippy::too_many_arguments)]
pub(crate) fn face_cover(
    body: &Body,
    a: FaceId,
    b: FaceId,
    region: &[Box3],
    vertices: &[VertexId],
    reach: f64,
    cells: usize,
    m: &Meter,
) -> Result<Cover, Failure> {
    let surface = &body.surfaces[body.faces[a].surface];
    let other = &body.surfaces[body.faces[b].surface];
    let imp = Implicit::of(other).ok_or(Failure::Uncertain)?;
    let sheet = Sheet::of(surface);
    let field = Field {
        sheet,
        form: Form::Implicit(&imp),
        table: m.enclosures(),
        memo: None,
    };
    let boundary = boundary_of(body, a).ok_or(Failure::Uncertain)?;
    if boundary_of(body, b).is_none() {
        return Err(Failure::Uncertain);
    }
    let periods = surface.periods();
    let points: Vec<Point3> = vertices.iter().map(|&v| body.vertices[v].point).collect();
    // The edges of either face at a shared vertex: their tubes.
    let mut tubes: Vec<EdgeId> = [a, b]
        .iter()
        .flat_map(|&f| {
            body.face_loops(f)
                .flat_map(|l| {
                    body.loop_fins(l)
                        .map(|fin| body.fins[fin].edge)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
        .filter(|&e| {
            let x = &body.edges[e];
            vertices.contains(&x.start) || vertices.contains(&x.end)
        })
        .collect();
    tubes.sort();
    tubes.dedup();
    let mut cover = Cover::default();
    let whole = face_cell(body, a).ok_or(Failure::Uncertain)?;
    let mut queue = VecDeque::from([(whole, 0u32)]);
    while let Some((c, depth)) = queue.pop_front() {
        cover.parts += 1;
        if cover.parts > cells {
            return Err(Failure::Uncertain);
        }
        m.charge(sheet.cost())?;
        let j = sheet
            .jet_box_in(c, m.enclosures())
            .ok_or(Failure::Uncertain)?;
        let bx = image_box(&j);
        if !region.iter().any(|r| r.intersects(&bx)) {
            cover.away += 1;
            continue;
        }
        let centre = bx.min() + (bx.max() - bx.min()) * 0.5;
        let radius = (bx.max() - bx.min()).length() / 2.0;
        if points.iter().any(|p| p.distance(centre) + radius <= reach) {
            cover.reach += 1;
            continue;
        }
        let e = field.enclose(c);
        if e.is_some_and(|e| signed(e.v)) {
            cover.apart += 1;
            continue;
        }
        if outside(body, a, &boundary, periods, c, m) {
            cover.outside_a += 1;
            continue;
        }
        let tube = tubes.iter().any(|&t| {
            let x = &body.edges[t];
            in_tube(
                &body.curves[x.curve],
                x.interval,
                centre,
                radius,
                x.tolerance.get(),
            )
        });
        if tube {
            cover.tube += 1;
            continue;
        }
        match face_off_ball(body, b, centre, radius, m) {
            Ok(true) => {
                cover.outside_b += 1;
                continue;
            }
            Err(_) if m.halted() => return Err(Failure::Uncertain),
            _ => {}
        }
        if depth >= COVER_DEPTH {
            return Err(Failure::Uncertain);
        }
        let [[u0, u1], [v0, v1]] = c;
        let along_u = match e {
            Some(e) => e.d[0].mag() * (u1 - u0) >= e.d[1].mag() * (v1 - v0),
            None => u1 - u0 >= v1 - v0,
        };
        if along_u {
            let mid = (u0 + u1) / 2.0;
            queue.push_back(([[u0, mid], [v0, v1]], depth + 1));
            queue.push_back(([[mid, u1], [v0, v1]], depth + 1));
        } else {
            let mid = (v0 + v1) / 2.0;
            queue.push_back(([[u0, u1], [v0, mid]], depth + 1));
            queue.push_back(([[u0, u1], [mid, v1]], depth + 1));
        }
    }
    Ok(cover)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pipe::tests::on_plane;
    use crate::geom::{Frame, Line2, Plane, Point2, Point3, Vector2, Vector3};
    use core::f64::consts::PI;
    use std::sync::Arc;

    /// A ball lies in a line's tolerance tube only when its centre is
    /// within the tolerance less its radius of some point of the range,
    /// and never past the range's ends by more than that.
    #[test]
    fn a_ball_is_in_a_tube_only_within_the_tolerance() {
        use crate::geom::{Curve, Line};
        let line = Curve::Line(
            Line::new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        );
        let range = [0.0, 1.0];
        let tol = 1e-5;
        // Within: 4e-6 off the line, radius 4e-6.
        assert!(in_tube(
            &line,
            range,
            Point3::new(0.5, 4e-6, 0.0),
            4e-6,
            tol
        ));
        // Too far: 7e-6 off, radius 4e-6, so the ball reaches 1.1e-5.
        assert!(!in_tube(
            &line,
            range,
            Point3::new(0.5, 7e-6, 0.0),
            4e-6,
            tol
        ));
        // A ball as wide as the tube is never in it.
        assert!(!in_tube(&line, range, Point3::new(0.5, 0.0, 0.0), tol, tol));
        // Past the range's end by more than the tolerance less the radius.
        assert!(!in_tube(
            &line,
            range,
            Point3::new(1.0 + 8e-6, 0.0, 0.0),
            4e-6,
            tol
        ));
        // At the end, inside.
        assert!(in_tube(
            &line,
            range,
            Point3::new(1.0 + 2e-6, 0.0, 0.0),
            4e-6,
            tol
        ));
    }

    /// #585: blocks stacked face to face, the upper one's bottom a few
    /// ulps above the lower one's top (Voron's molex body: 4e-17 m), are
    /// one plane within the resolution, so their faces are certified apart
    /// only where their regions are; lifted a micrometre, a hundred
    /// resolutions, they are apart as surfaces.
    #[test]
    fn faces_on_one_plane_are_apart_only_where_their_regions_are() {
        use crate::geom::Rigid;
        use crate::name::OpKey;
        use crate::primitive::block;
        let lower = block(OpKey(1), 2e-3, 2e-3, 2.55e-3, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let named = |b: &Body, z: f64| {
            b.faces()
                .find(|&f| {
                    let p = b.surfaces[b.faces[f].surface].frame().unwrap().origin();
                    let n = b.surfaces[b.faces[f].surface].frame().unwrap().z();
                    n.get().z.abs() == 1.0 && (p.z - z).abs() < 1e-9
                })
                .unwrap()
        };
        let top = named(&lower, 2.55e-3);
        // unmetered: a test, its blocks small and bounded
        let m = Meter::free();
        // Overlapping, then lifted, then on the plane but 5 mm along it,
        // then side by side within two tolerances.
        for (lift, along, apart) in [
            (4e-17, 1e-3, false),
            (0.0, 1e-3, false),
            (1e-6, 1e-3, true),
            (4e-17, 5e-3, true),
            // Side by side 1.5e-8 apart, between one and two of the
            // blocks' 1e-8 tolerances: both rectangles grow by it, so
            // they meet, and the faces are left to the trace.
            (4e-17, 2e-3 + 1.5e-8, false),
        ] {
            let shift = Rigid::translation(Vector3::new(along, 1e-3, 2.55e-3 + lift));
            let upper = block(OpKey(2), 2e-3, 2e-3, 1e-3, &shift).unwrap().0;
            let bottom = named(&upper, 2.55e-3 + lift);
            assert_eq!(
                faces_apart((&lower, top), (&upper, bottom), 1 << 12, &m),
                apart,
                "lifted {lift:e}, {along:e} along"
            );
        }
    }

    #[test]
    fn a_pipe_beside_its_rail() {
        // The tube on the plane z = 0 touches it along the spine's shadow,
        // the line θ = 0: the rest of the tube is above it.
        let rail =
            Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap());
        let ps = Surface::Pipe(Arc::new(on_plane()));
        let plane = Surface::Plane(Plane::new(Frame::WORLD));
        let whole = [[0.0, 2.0], [-PI, PI]];
        let rails = [(&rail, [-0.1, 2.1])];
        assert_eq!(
            beside(&ps, &plane, whole, &rails, 1e-3),
            Ok(Some(Sign::Positive))
        );
        // A plane a little above cuts the tube outside the strip.
        let higher = Surface::Plane(Plane::new(
            Frame::new(
                Point3::new(0.0, 0.0, 0.01),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        assert_eq!(beside(&ps, &higher, whole, &rails, 1e-3), Ok(None));
        // With no strip to leave out, the touch can't be signed.
        assert_eq!(
            beside(&ps, &plane, whole, &rails, 0.0),
            Err(Failure::Uncertain)
        );
    }

    /// A plane beside a tube, which has no implicit form: certified apart
    /// part by part (slow in a debug build).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
    fn a_plane_beside_a_tube() {
        let rail =
            Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap());
        let ps = Surface::Pipe(Arc::new(on_plane()));
        let plane = Surface::Plane(Plane::new(Frame::WORLD));
        let whole = [[0.0, 2.0], [-PI, PI]];
        let rails = [(&rail, [-0.1, 2.1])];
        // A tube along a straight spine keeps the plane off it outside a
        // strip round its contact line, the plane's line y = 0: the tube
        // has no side, but every part of the plane away from the strip is
        // certified apart from it.
        let straight = crate::geom::NurbsCurve::new(
            crate::geom::KnotVector::clamped(3, &[0.0, 1.0, 2.0], &[4, 1, 4]).unwrap(),
            (0..5)
                .map(|i| Point3::new(f64::from(i), 0.0, crate::geom::pipe::tests::R))
                .collect(),
            None,
        )
        .unwrap();
        let tube = Surface::Pipe(Arc::new(
            crate::geom::Pipe::new(
                crate::geom::Curve::Nurbs(Arc::new(straight)),
                crate::geom::pipe::tests::R,
                plane.clone(),
            )
            .unwrap(),
        ));
        let line = Curve2::Line2(Line2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0)).unwrap());
        let face = [[0.2, 3.8], [-1.0, 1.5]];
        assert_eq!(
            beside(&plane, &tube, face, &[(&line, [0.0, 4.0])], 1e-2),
            Ok(Some(Sign::Zero))
        );
        // Round the line y = 0, the curved tube's touch outside the strip
        // can't be.
        assert_eq!(
            beside(&plane, &ps, whole, &rails, 1e-3),
            Err(Failure::Uncertain)
        );
    }

    #[test]
    fn a_cylinder_beside_a_tangent_plane() {
        use crate::geom::Cylinder;
        // The cylinder of radius 1 about z touches the plane x = 1 along
        // the line u = 0; the face of it over u in [-1, 1] lies on the
        // plane's negative side, and so does the whole cylinder.
        let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap());
        let plane = Surface::Plane(Plane::new(
            Frame::new(
                Point3::new(1.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        ));
        let rail =
            Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(0.0, 1.0)).unwrap());
        let rails = [(&rail, [0.0, 2.0])];
        for cell in [[[-1.0, 1.0], [0.0, 2.0]], [[-PI, PI], [0.0, 2.0]]] {
            assert_eq!(
                beside(&cyl, &plane, cell, &rails, 1e-4),
                Ok(Some(Sign::Negative)),
                "{cell:?}"
            );
        }
    }

    #[test]
    fn beside_halts_at_its_budget() {
        use crate::work::Work;
        let rail =
            Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap());
        let ps = Surface::Pipe(Arc::new(on_plane()));
        let plane = Surface::Plane(Plane::new(Frame::WORLD));
        let whole = [[0.0, 2.0], [-PI, PI]];
        let rails = [(&rail, [-0.1, 2.1])];
        let w = Work::unlimited();
        let m = Meter::new(&w);
        assert!(beside_in(&ps, &plane, whole, &rails, 1e-3, &m).is_ok());
        let spent = m.spent();
        assert!(spent > 0);
        let w = Work::unlimited().with_budget(spent / 2);
        let m = Meter::new(&w);
        assert_eq!(
            beside_in(&ps, &plane, whole, &rails, 1e-3, &m).err(),
            Some(Failure::Uncertain)
        );
        assert!(m.halted());
    }

    /// A box's top keeps off a ball above it, not off a larger one; a
    /// ball reaching the top's plane only beside the face keeps off it.
    #[test]
    fn a_face_keeps_off_a_ball() {
        use crate::geom::{Point3, Rigid};
        use crate::name::OpKey;
        let (b, _) = crate::primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let top = b
            .faces()
            .find(|&f| crate::intersect::face_box(&b, f).min().z > 0.5)
            .unwrap();
        let m = Meter::free(); // unmetered: a test
        let above = Point3::new(0.5, 0.5, 2.0);
        assert_eq!(face_off_ball(&b, top, above, 0.9, &m), Ok(true));
        assert_eq!(face_off_ball(&b, top, above, 1.1, &m), Ok(false));
        let beside = Point3::new(3.0, 0.5, 1.0);
        assert_eq!(face_off_ball(&b, top, beside, 1.5, &m), Ok(true));
    }

    /// `body` cut by a block 20 m wide whose face stands at `at` along its
    /// own `z`, turned by `turn`: the side away from the block is kept.
    fn cut(key: u128, body: &Body, turn: &crate::geom::Rigid, at: f64) -> Body {
        use crate::boolean::{BooleanOp, Tool, boolean};
        use crate::geom::Rigid;
        use crate::name::OpKey;
        let place = turn.then_after(&Rigid::translation(Vector3::new(-10.0, -10.0, at)));
        let (block, _) = crate::primitive::block(OpKey(key), 20.0, 20.0, 20.0, &place).unwrap();
        let tool = Tool {
            key: crate::name::ToolKey(0),
            body: &block,
            place: Rigid::IDENTITY,
        };
        boolean(OpKey(key + 1), BooleanOp::Subtract, body, &[tool])
            .unwrap()
            .0
    }

    /// The turn taking `z` to `d`.
    fn towards(d: Vector3) -> crate::geom::Rigid {
        use crate::geom::{Rigid, UnitVector3};
        let z = Vector3::new(0.0, 0.0, 1.0);
        let axis = z.cross(d);
        let angle = crate::math::atan2(axis.length(), z.dot(d));
        let axis = axis.normalize().unwrap_or(UnitVector3::X);
        Rigid::rotation(axis, angle)
    }

    /// The one face of `body` that isn't a plane's.
    fn curved(body: &Body) -> FaceId {
        body.faces()
            .find(|&f| !matches!(body.surfaces[body.faces[f].surface], Surface::Plane(_)))
            .unwrap()
    }

    fn cube_about(p: Point3, half: f64) -> Box3 {
        let d = Vector3::new(half, half, half);
        Box3::new(p + d * -1.0, p + d)
    }

    /// No certificate says `face` keeps away from a point `p` inside it.
    fn holds(body: &Body, face: FaceId, boxes: Option<&[Box3]>, p: Point3, half: f64, why: &str) {
        let m = Meter::free(); // unmetered: a test
        let bx = cube_about(p, half);
        let parts = core::cell::Cell::new(OFF_PARTS);
        assert!(
            !box_off_face(body, face, &bx, &parts, &m),
            "{why}: box {p:?}"
        );
        assert_ne!(
            face_off_ball(body, face, p, half, &m),
            Ok(true),
            "{why}: ball {p:?}"
        );
        if let Some(boxes) = boxes {
            assert!(
                boxes.iter().any(|b| b.intersects(&bx)),
                "{why}: boxes {p:?}"
            );
        }
        if let Ok(cones) = normal_cones(body, face, &[bx], CONE_PARTS, &m) {
            // `None` certifies nothing for a box the face meets.
            if let Some(c) = &cones[0] {
                let s = &body.surfaces[body.faces[face].surface];
                let (u, v) = s.project(p).param;
                if let Some(n) = s.normal(u, v) {
                    let n = n.get().to_array();
                    for (c, n) in c.n.iter().zip(n) {
                        assert!(
                            c.lo() - 1e-9 <= n && n <= c.hi() + 1e-9,
                            "{why}: cone {p:?}"
                        );
                    }
                }
            }
        }
    }

    /// PR #2134's second review: a face may run past its boundary's hull,
    /// over a pole or round the back of a closed surface, and every
    /// search must go there. A capped sphere (its pole), a sphere and a
    /// torus with a piece cut off (most of each), and a cylinder's sector
    /// across its seam.
    #[test]
    fn a_face_past_its_boundarys_hull_is_searched_whole() {
        use crate::geom::Rigid;
        use crate::name::OpKey;
        let p = Point3::new;
        let (x, z) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let ball = crate::primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let ring = crate::primitive::torus(OpKey(1), 2.0, 0.5, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let rod = crate::primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        for (why, body, inside) in [
            (
                "capped sphere",
                cut(2, &ball, &towards(z * -1.0), -0.5),
                vec![p(0.0, 0.0, 1.0), p(0.6, 0.0, 0.8)],
            ),
            (
                "sphere less its cap",
                cut(2, &ball, &towards(z), 0.5),
                vec![p(0.0, 0.0, -1.0), p(1.0, 0.0, 0.0)],
            ),
            (
                "cut sphere",
                cut(2, &ball, &towards(x), 0.8),
                vec![p(-1.0, 0.0, 0.0), p(0.0, 0.0, 1.0), p(0.0, 1.0, 0.0)],
            ),
            (
                "cut torus",
                cut(2, &ring, &towards(x), 2.3),
                vec![p(-2.5, 0.0, 0.0), p(1.5, 0.0, 0.0)],
            ),
            (
                "sector over the seam",
                cut(2, &rod, &towards(x * -1.0), -0.5),
                vec![p(1.0, 0.0, 1.0), p(0.8, 0.6, 1.0), p(0.8, -0.6, 1.0)],
            ),
            (
                "sector off the seam",
                cut(2, &rod, &towards(x), 0.5),
                vec![p(-1.0, 0.0, 1.0), p(0.0, 1.0, 1.0), p(0.0, -1.0, 1.0)],
            ),
        ] {
            let f = curved(&body);
            let s = &body.surfaces[body.faces[f].surface];
            let boxes = face_boxes(&body, f, &Meter::free()); // unmetered: a test
            for q in inside {
                let (u, v) = s.project(q).param;
                assert_eq!(
                    point_in_face(&body, f, Point2::new(u, v)),
                    Ok(Place::Inside),
                    "{why} {q:?}"
                );
                holds(&body, f, boxes.as_deref(), q, 0.01, why);
            }
        }
        // `face_keeps_off` and `face_cover` by a plane through the cap.
        let cap = cut(2, &ball, &towards(z * -1.0), -0.5);
        let plane = Surface::Plane(Plane::new(Frame::new(p(0.0, 0.0, 0.9), z, x).unwrap()));
        let m = Meter::free(); // unmetered: a test
        let signs = face_keeps_off(&cap, curved(&cap), &plane, CELLS, &m);
        assert!(!matches!(signs, Ok(s) if s != [true, true]), "{signs:?}");
    }

    /// No point sampled inside a face lies in a box, a ball or a cone
    /// certified without it: spheres, tori, cylinders and cones cut once
    /// or twice by seeded planes (PR #2134's second review).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn no_point_inside_a_face_is_certified_off_it() {
        use crate::geom::Rigid;
        use crate::name::OpKey;
        let random = |mut seed: u64| {
            move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 11) as f64 / (1u64 << 53) as f64
            }
        };
        let (mut cuts, mut r) = (random(0x9e37_79b9_7f4a_7c15), random(0x2545_f491_4f6c_dd1d));
        let (mut checked, mut past) = (0, 0);
        for i in 0..48 {
            let key = OpKey(1);
            let id = Rigid::IDENTITY;
            let whole = match i % 4 {
                0 => crate::primitive::sphere(key, 1.0, &id),
                1 => crate::primitive::torus(key, 2.0, 0.5, &id),
                2 => crate::primitive::cylinder(key, 1.0, 2.0, &id),
                _ => crate::primitive::cone(key, 1.0, 2.0, &id),
            }
            .unwrap()
            .0;
            let mut body = whole;
            for k in 0..1 + i / 4 % 2 {
                let d = Vector3::new(cuts() - 0.5, cuts() - 0.5, cuts() - 0.5);
                if d.length() < 0.1 {
                    continue;
                }
                let key = 2 + 2 * k;
                body = cut(
                    key,
                    &body,
                    &towards(d * (1.0 / d.length())),
                    0.2 + 0.6 * cuts(),
                );
            }
            let faces: Vec<FaceId> = body
                .faces()
                .filter(|&f| !matches!(body.surfaces[body.faces[f].surface], Surface::Plane(_)))
                .collect();
            for f in faces {
                let s = &body.surfaces[body.faces[f].surface];
                let Some(rect) = crate::intersect::face_rect(&body, f) else {
                    continue;
                };
                let hull = parameter_box(&body, f);
                let boxes = face_boxes(&body, f, &Meter::free()); // unmetered: a test
                let cell = face_cell(&body, f).unwrap();
                let (pu, pv) = s.periods();
                for k in 0..64 {
                    let u = rect[0][0] + (rect[0][1] - rect[0][0]) * r();
                    let v = rect[1][0] + (rect[1][1] - rect[1][0]) * r();
                    if point_in_face(&body, f, Point2::new(u, v)) != Ok(Place::Inside) {
                        continue;
                    }
                    for (x, c, p) in [(u, cell[0], pu), (v, cell[1], pv)] {
                        let x = p.map_or(x, |p| x + ((c[0] - x) / p).ceil() * p);
                        assert!(x <= c[1], "body {i}: {cell:?} misses ({u}, {v})");
                    }
                    past += usize::from(v < hull[1][0] || v > hull[1][1]);
                    if k >= 6 {
                        continue; // the searches themselves for a few
                    }
                    let half = crate::math::pow(10.0, -1.0 - 4.0 * r());
                    holds(
                        &body,
                        f,
                        boxes.as_deref(),
                        s.point(u, v),
                        half,
                        &format!("body {i}"),
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 100 && past > 10, "{checked} checked, {past} past");
    }

    /// The hull of ranges on a circle holds each of them, one wrapping
    /// past the period's end over the first included.
    #[test]
    fn a_circular_hull_holds_a_range_across_the_seam() {
        for ranges in [
            vec![[0.0, 0.1], [0.5, 0.6], [0.9, 1.3]],
            vec![[0.9, 1.2], [0.05, 0.1], [0.15, 0.4]],
            vec![[0.7, 1.05]],
            vec![[0.2, 0.3], [0.9, 1.0]],
            // KiCad's CP_Radial_D12.5mm's torus sector, 7/8 of a turn,
            // its ends an ulp apart: its hull was the other eighth.
            vec![[0.999_999, 1.875], [1e-9, 1e-9], [0.875, 0.875]],
        ] {
            let [lo, hi] = circular_hull(&ranges, Some(1.0));
            assert!(hi - lo <= 1.0 + 1e-12);
            for [a, b] in ranges.clone() {
                let k = ((a - lo) + 1e-12).floor();
                assert!(
                    a - k >= lo - 1e-9 && b - k <= hi + 1e-9,
                    "{ranges:?}: [{lo}, {hi}] misses [{a}, {b}]"
                );
            }
        }
    }

    /// Plan 26.B: only a rails search's part is charged `RAIL_COST`. The
    /// plain searches keep one unit a part: a face all on one side of a
    /// plane or all outside a ball is signed in one part, for one unit,
    /// and `beside` spends what it did.
    #[test]
    fn plain_searches_charge_one_unit_a_part() {
        use crate::geom::{Point3, Rigid};
        use crate::name::OpKey;
        use crate::work::Work;
        let (b, _) = crate::primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let top = b
            .faces()
            .find(|&f| crate::intersect::face_box(&b, f).min().z > 0.5)
            .unwrap();
        let spent = |f: &dyn Fn(&Meter)| {
            let w = Work::unlimited();
            let m = Meter::new(&w);
            f(&m);
            m.spent()
        };
        // The top, at z = 1, keeps off the plane z = 0.
        let ground = Surface::Plane(Plane::new(Frame::WORLD));
        let off = spent(&|m| {
            assert!(face_keeps_off(&b, top, &ground, CELLS, m).is_ok());
        });
        assert_eq!(off, 1);
        // And off a ball above it.
        let ball = spent(&|m| {
            let above = Point3::new(0.5, 0.5, 2.0);
            assert_eq!(face_off_ball(&b, top, above, 0.9, m), Ok(true));
        });
        assert_eq!(ball, 1);
        // `beside`, over the pipe of `beside_halts_at_its_budget`.
        let rail =
            Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap());
        let ps = Surface::Pipe(Arc::new(on_plane()));
        let whole = [[0.0, 2.0], [-PI, PI]];
        let rails = [(&rail, [-0.1, 2.1])];
        let pipe = spent(&|m| {
            assert!(beside_in(&ps, &ground, whole, &rails, 1e-3, m).is_ok());
        });
        // Its parts, one unit each (the pipe's sheet costs one).
        assert_eq!(pipe, 9_459);
    }
}

/// How one surface meets another at a point where they are tangent
/// ([`tangency`]). A diagnostic only, in tests: ryukei 18.A found NIST
/// CTC 02's tangent cylinder and cone a saddle (#264), so no certificate
/// of a definite contact is built on it.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tangency {
    /// `h = f ∘ S` has a certified definite Hessian over the parameter
    /// box round the point, and is certified non-zero there outside
    /// `inner` (in `S`'s parameters scaled by `|S_u|` and `|S_v|` at the
    /// point: about a length in model space).
    Definite { inner: f64 },
    /// The Hessian is certified indefinite: a saddle, which
    /// `outside_vertices` handles.
    Saddle,
    /// Neither: semidefinite (a contact along a ruling) or too wide an
    /// enclosure to tell.
    Flat,
    /// The first surface has no implicit form, or an enclosure failed.
    Unsure,
}

/// How `implicit_of`'s surface and `sheet_of`'s meet at `at`, where they
/// are tangent (#264): `h = f ∘ S`, with `f` the first's implicit form and
/// `S` the second's parameterization, over the box of `S`'s parameters
/// `radius / |S_u|` and `radius / |S_v|` round `at`'s foot ([`Field`]).
/// With the parameters scaled to lengths at the foot, the Hessian's
/// eigenvalues are `(h_uu + h_vv)/2 ± sqrt(((h_uu - h_vv)/2)² + h_uv²)`
/// over the box, in intervals. Both of one sign is definite with
/// `λ₀ = min |λ|`, and then by Taylor's theorem `|h(q)| ≥ λ₀ r²/2 - g r -
/// |h₀|` at scaled distance `r` with `g = |∇h|` and `h₀ = h` at the foot.
/// That is positive past `inner = (g + sqrt(g² + 2 λ₀ |h₀|)) / λ₀`.
/// Certified opposite signs are a saddle; anything else is flat.
#[cfg(test)]
pub(crate) fn tangency(
    implicit_of: &Surface,
    sheet_of: &Surface,
    at: Point3,
    radius: f64,
    m: &Meter,
) -> Tangency {
    let Some(imp) = Implicit::of(implicit_of) else {
        return Tangency::Unsure;
    };
    let sheet = Sheet::of(sheet_of);
    if m.charge(2 * sheet.cost()).is_err() {
        return Tangency::Unsure;
    }
    let (u0, v0) = sheet_of.project(at).param;
    let j = sheet.jets_at(u0, v0);
    let len = |k: usize| crate::math::sqrt(j.iter().map(|c| c.d[k] * c.d[k]).sum::<f64>());
    let (cu, cv) = (len(0), len(1));
    if !(cu > 0.0 && cv > 0.0 && radius > 0.0) {
        return Tangency::Unsure;
    }
    let field = Field {
        sheet,
        form: Form::Implicit(&imp),
        table: m.enclosures(),
        memo: None,
    };
    let cell = [
        [u0 - radius / cu, u0 + radius / cu],
        [v0 - radius / cv, v0 + radius / cv],
    ];
    let (Some(over), Some(here)) = (field.enclose(cell), field.enclose([[u0, u0], [v0, v0]]))
    else {
        return Tangency::Unsure;
    };
    classify(&over, &here, cu, cv).unwrap_or(Tangency::Unsure)
}

/// [`tangency`]'s verdict from `h`'s enclosures over the box and at the
/// foot, its parameters scaled by `cu` and `cv`.
#[cfg(test)]
fn classify(
    over: &super::pipe::Enclosure,
    here: &super::pipe::Enclosure,
    cu: f64,
    cv: f64,
) -> Option<Tangency> {
    let (pu, pv) = (Interval::point(cu), Interval::point(cv));
    let huu = over.h[0].checked_div(pu * pu)?;
    let huv = over.h[1].checked_div(pu * pv)?;
    let hvv = over.h[2].checked_div(pv * pv)?;
    let half = Interval::point(0.5);
    let mid = half * (huu + hvv);
    let spread = ((half * (huu - hvv)).square() + huv.square()).sqrt()?;
    let (least, most) = (mid - spread, mid + spread);
    let lambda = if least.lo() > 0.0 {
        least.lo()
    } else if most.hi() < 0.0 {
        -most.hi()
    } else if least.hi() < 0.0 && most.lo() > 0.0 {
        return Some(Tangency::Saddle);
    } else {
        return Some(Tangency::Flat);
    };
    let g = (here.d[0].checked_div(pu)?.square() + here.d[1].checked_div(pv)?.square()).sqrt()?;
    let l = Interval::point(lambda);
    let h0 = Interval::point(here.v.mag());
    let inner = (g + (g.square() + Interval::point(2.0) * l * h0).sqrt()?).checked_div(l)?;
    Some(Tangency::Definite { inner: inner.hi() })
}

#[cfg(test)]
mod cone_tests {
    use super::*;
    use crate::geom::{Box3, Rigid};
    use crate::intersect::face_box;
    use crate::name::OpKey;
    use crate::primitive;

    fn cube(c: Point3, half: f64) -> Box3 {
        Box3::new(
            Point3::new(c.x - half, c.y - half, c.z - half),
            Point3::new(c.x + half, c.y + half, c.z + half),
        )
    }

    /// `sine_most` bounds the sine of the greatest angle between the
    /// cones' directions from above, as `sine_apart` bounds the least from
    /// below.
    #[test]
    fn the_sine_most_is_an_upper_bound() {
        let at =
            |x: f64, y: f64, z: f64| [Interval::point(x), Interval::point(y), Interval::point(z)];
        let (x, y) = (at(1.0, 0.0, 0.0), at(0.0, 1.0, 0.0));
        assert!(sine_most(&x, &x) <= 1e-15);
        assert!((sine_most(&x, &y) - 1.0).abs() <= 1e-15);
        let (s, c) = crate::math::sin_cos(0.3);
        let tilted = at(c, s, 0.0);
        let hi = sine_most(&x, &tilted);
        assert!(hi >= s && hi <= s + 1e-12, "{hi}");
        assert!(sine_apart(&x, &tilted) <= s);
        // A wide cone reaches square.
        let wide = [
            Interval::new(-1.0, 1.0).unwrap(),
            Interval::new(-1.0, 1.0).unwrap(),
            Interval::point(0.0),
        ];
        assert_eq!(sine_most(&x, &wide), 1.0);
    }

    /// `face_beside_skipping` leaves out parts inside the skipped boxes
    /// and signs the rest: skipping nothing it is `face_beside`, and
    /// skipping the whole face leaves nothing to sign.
    #[test]
    fn face_beside_skips_the_boxes_it_is_given() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let (body, _) = primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY).unwrap();
        let side = body
            .faces()
            .find(|&f| matches!(body.surfaces[body.faces[f].surface], Surface::Cylinder(_)))
            .unwrap();
        let cap = body.faces().find(|&f| f != side).unwrap();
        let edges: Vec<EdgeId> = body
            .face_loops(cap)
            .flat_map(|l| {
                body.loop_fins(l)
                    .map(|fin| body.fins[fin].edge)
                    .collect::<Vec<_>>()
            })
            .collect();
        let surface = &body.surfaces[body.faces[side].surface];
        let plain = face_beside(
            &body,
            cap,
            surface,
            &edges,
            &[],
            0.01,
            Ball::NONE,
            CELLS,
            &m,
        )
        .unwrap();
        let none = face_beside_skipping(
            &body,
            cap,
            surface,
            &edges,
            &[],
            &[],
            0.01,
            Ball::NONE,
            false,
            CELLS,
            &m,
        )
        .unwrap();
        assert_eq!(plain, none);
        let all = Box3::new(Point3::new(-2.0, -2.0, -1.0), Point3::new(2.0, 2.0, 3.0));
        let skipped = face_beside_skipping(
            &body,
            cap,
            surface,
            &edges,
            &[],
            &[all],
            0.01,
            Ball::NONE,
            false,
            CELLS,
            &m,
        )
        .unwrap();
        assert_eq!(skipped, [false, false]);
    }

    /// A sphere's parameter square collapses at its poles, where it has no
    /// normal: a box round a pole gets no cone, while a box on the equator,
    /// searched in the same call, still gets its own (#303: only the boxes
    /// reaching an unbounded part go without).
    #[test]
    fn a_box_at_a_pole_gets_no_cone_and_spoils_no_other() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let (ball, _) = primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY).unwrap();
        let f = ball.faces().next().unwrap();
        let pole = cube(Point3::new(0.0, 0.0, 1.0), 0.05);
        let equator = cube(Point3::new(1.0, 0.0, 0.0), 0.05);
        let cones = normal_cones(&ball, f, &[pole, equator], CONE_PARTS, &m).unwrap();
        assert!(cones[0].is_none());
        assert!(cones[1].is_some());
    }

    /// A block's top: one normal, no bend; a box away from it holds none
    /// of it. A cylinder's side: normals square to its axis, bent at
    /// least `1 / r`.
    #[test]
    fn normal_cones_hold_normals_and_bound_the_bend() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let (block, _) = primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let top = block
            .faces()
            .find(|&f| {
                matches!(&block.surfaces[block.faces[f].surface], Surface::Plane(_))
                    && face_box(&block, f).min().z > 0.99
            })
            .unwrap();
        let mid = face_box(&block, top).min()
            + (face_box(&block, top).max() - face_box(&block, top).min()) * 0.5;
        let cone = normal_cone(&block, top, &cube(mid, 0.1), CONE_PARTS, &m)
            .unwrap()
            .expect("the top meets the box");
        // A certified bound of an exact zero is `√TINY` at most (#301).
        assert!(cone.k <= 1e-60, "{}", cone.k);
        let z = [
            Interval::point(0.0),
            Interval::point(0.0),
            Interval::point(1.0),
        ];
        assert_eq!(sine_apart(&cone.n, &z), 0.0);
        let far = cube(Point3::new(5.0, 5.0, 5.0), 0.1);
        assert!(
            normal_cone(&block, top, &far, CONE_PARTS, &m)
                .unwrap()
                .is_none()
        );

        let (rod, _) = primitive::cylinder(OpKey(2), 0.5, 1.0, &Rigid::IDENTITY).unwrap();
        let side = rod
            .faces()
            .find(|&f| matches!(&rod.surfaces[rod.faces[f].surface], Surface::Cylinder(_)))
            .unwrap();
        let cone = normal_cone(
            &rod,
            side,
            &cube(Point3::new(0.5, 0.0, 0.5), 0.05),
            CONE_PARTS,
            &m,
        )
        .unwrap()
        .expect("the side meets the box");
        assert!(cone.k >= 2.0 * (1.0 - 1e-9), "{}", cone.k);
        assert!(cone.k <= 20.0, "{}", cone.k);
        assert!(sine_apart(&cone.n, &z) > 0.9);
    }

    /// Parallel lines have no angle between them; square ones a sine of 1.
    #[test]
    fn the_sine_apart_is_a_lower_bound() {
        let p =
            |x: f64, y: f64, z: f64| [Interval::point(x), Interval::point(y), Interval::point(z)];
        assert_eq!(sine_apart(&p(0.0, 0.0, 1.0), &p(0.0, 0.0, -1.0)), 0.0);
        let s = sine_apart(&p(1.0, 0.0, 0.0), &p(0.0, 1.0, 0.0));
        assert!(s <= 1.0 && s > 1.0 - 1e-12, "{s}");
        // A cone wide enough to hold the other direction: no bound.
        let wide = [
            Interval::new(-0.1, 0.1).unwrap(),
            Interval::point(0.0),
            Interval::new(0.99, 1.0).unwrap(),
        ];
        assert_eq!(sine_apart(&wide, &p(0.0, 0.0, 1.0)), 0.0);
    }
}

#[cfg(test)]
mod tangency_tests {
    use super::*;
    use crate::geom::{Cylinder, Frame, Plane, Sphere, Torus, Vector3};

    fn frame(o: Point3, z: Vector3, x: Vector3) -> Frame {
        Frame::new(o, z, x).unwrap()
    }

    /// A sphere of radius 0.5 inside a cylinder of radius 1, touching it
    /// at (1, 0, 0): curvatures (2, 2) against (1, 0), definite (the
    /// design's cylinder and cone is ctc_02's cut, Task 13). A plane
    /// tangent to a torus at the inner equator: a saddle. A plane along a
    /// cylinder's ruling: flat. A spline's form isn't implicit: unsure.
    #[test]
    fn tangencies_are_told_apart() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let up = Vector3::new(0.0, 0.0, 1.0);
        let x = Vector3::new(1.0, 0.0, 0.0);
        let y = Vector3::new(0.0, 1.0, 0.0);
        let cyl = Surface::Cylinder(Cylinder::new(frame(Point3::ORIGIN, up, x), 1.0).unwrap());
        let ball =
            Surface::Sphere(Sphere::new(frame(Point3::new(0.5, 0.0, 0.0), up, x), 0.5).unwrap());
        let p = Point3::new(1.0, 0.0, 0.0);
        match tangency(&cyl, &ball, p, 0.1, &m) {
            Tangency::Definite { inner } => assert!(inner < 1e-6, "{inner}"),
            t => panic!("{t:?}"),
        }
        let torus = Surface::Torus(Torus::new(frame(Point3::ORIGIN, up, x), 2.0, 0.5).unwrap());
        let wall = Surface::Plane(Plane::new(frame(Point3::new(1.5, 0.0, 0.0), x, y)));
        assert_eq!(
            tangency(&wall, &torus, Point3::new(1.5, 0.0, 0.0), 0.05, &m),
            Tangency::Saddle
        );
        let side = Surface::Plane(Plane::new(frame(p, x, y)));
        assert_eq!(tangency(&cyl, &side, p, 0.1, &m), Tangency::Flat);
        let (spline, _) = side.to_nurbs([[-1.0, 1.0], [-1.0, 1.0]]).unwrap();
        let spline = Surface::Nurbs(std::sync::Arc::new(spline));
        assert_eq!(tangency(&spline, &ball, p, 0.1, &m), Tangency::Unsure);
    }
}

#[cfg(test)]
mod rails_tests {
    use super::*;
    use crate::geom::{Cylinder, Frame, Line2, Plane, Vector3};
    use crate::name::OpKey;

    const MM: f64 = 1e-3;

    /// A plane sheet 4 × 2 mm under a cylinder of radius 1 mm about the x
    /// axis, the plane `tilt` about the line they share (y = 0, z = -r).
    fn plane_under(tilt: f64) -> (Body, Surface) {
        let (s, c) = crate::math::sin_cos(tilt);
        let frame = Frame::new(
            Point3::new(0.0, 0.0, -MM),
            Vector3::new(0.0, -s, c),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let plane = Surface::Plane(Plane::new(frame));
        let (b, _) =
            crate::sheet::from_surface(OpKey(0x18c3), &plane, [[-2.0 * MM, 2.0 * MM], [-MM, MM]])
                .unwrap();
        let axis = Frame::new(
            Point3::ORIGIN,
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap();
        (b, Surface::Cylinder(Cylinder::new(axis, MM).unwrap()))
    }

    fn rail() -> Curve2 {
        Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap())
    }

    #[test]
    fn a_plane_tangent_to_a_cylinder_keeps_off_it_beside_a_rail_across_it() {
        let (b, cyl) = plane_under(0.0);
        let f = b.faces().next().unwrap();
        // The line they share, on the plane's parameters: v = 0, u = x.
        let rail = rail();
        let strip = 0.05 * MM;
        let m = Meter::free(); // unmetered: a test
        let r = face_beside_rails(
            &b,
            f,
            &cyl,
            &[(&rail, [-2.0 * MM, 2.0 * MM])],
            strip,
            CELLS,
            &m,
        );
        // Outside the strip the plane lies outside the cylinder only.
        assert_eq!(r, Ok([false, true]));
        // No rail, no strip: refused.
        assert!(face_beside_rails(&b, f, &cyl, &[], strip, CELLS, &m).is_err());
    }

    /// Plan 26.B: a part of a rails search is charged for the five things
    /// it does (`RAIL_COST`), at its sheet's cost. Given one part, the
    /// search examines the whole face, which the rail crosses, and stops.
    #[test]
    fn a_rails_searchs_part_is_charged_its_five_tests() {
        let (b, cyl) = plane_under(0.0);
        let f = b.faces().next().unwrap();
        let rail = rail();
        let w = crate::work::Work::unlimited();
        let m = Meter::new(&w);
        let r = face_beside_rails(
            &b,
            f,
            &cyl,
            &[(&rail, [-2.0 * MM, 2.0 * MM])],
            0.05 * MM,
            1,
            &m,
        );
        assert_eq!(r, Err(Failure::Uncertain));
        assert_eq!(m.spent(), 5);
    }

    #[test]
    fn a_plane_crossing_a_cylinder_away_from_the_rail_is_not_beside() {
        // Turned 0.3 rad about the line, the plane crosses the cylinder
        // along a second line too, outside any strip round the first.
        let (b, cyl) = plane_under(0.3);
        let f = b.faces().next().unwrap();
        let rail = rail();
        let m = Meter::free(); // unmetered: a test
        let r = face_beside_rails(
            &b,
            f,
            &cyl,
            &[(&rail, [-2.0 * MM, 2.0 * MM])],
            0.05 * MM,
            CELLS,
            &m,
        );
        assert!(r.is_err(), "{r:?}");
    }

    /// Plan 19.B, Decision 1: a whole-turn tube whose rim lies a hair past
    /// the plane z = 0 all round, its seam a quarter of that circle. Seen
    /// whole, the tube crosses the plane outside the seam's strip; near a
    /// face over that quarter alone, only the tube's part below the plane
    /// has a say.
    #[test]
    fn a_part_apart_from_the_other_face_has_no_side() {
        use core::f64::consts::{FRAC_PI_2, TAU};
        let frame = Frame::new(
            Point3::ORIGIN,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let tube = Surface::Cylinder(Cylinder::new(frame, 1.0).unwrap());
        let (b, _) =
            crate::sheet::from_surface(OpKey(0x19b2), &tube, [[0.0, TAU], [-1.0, 0.01]]).unwrap();
        let f = b.faces().next().unwrap();
        let plane = Surface::Plane(Plane::new(frame));
        let rail = rail();
        let rails = [(&rail, [0.0, FRAC_PI_2])];
        let m = Meter::free(); // unmetered: a test
        let strip = 0.05;
        assert!(face_beside_rails(&b, f, &plane, &rails, strip, CELLS, &m).is_err());
        // A face over the seam's quarter, reaching below the plane.
        let near = Box3::new(Point3::new(0.0, 0.0, -1.0), Point3::new(1.0, 1.0, 1.0));
        assert_eq!(
            face_beside_rails_near(&b, f, &plane, &[near], &rails, strip, CELLS, &m).ok(),
            Some([true, false])
        );
    }
}

#[cfg(test)]
thread_local! {
    /// How many stretches of pcurves [`piece_box`] cut on this thread.
    static BOXED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
mod rim_tests {
    use super::*;
    use crate::blend::{BlendKind, EdgeBlend, blend};
    use crate::geom::{Rigid, UnitVector3, Vector3};
    use crate::intersect::inface::LOOPS_WALKED;
    use crate::name::OpKey;

    /// [`outside`] as it was before [`Rim`], nothing kept: the reference.
    fn outside_afresh(
        body: &Body,
        face: FaceId,
        periods: (Option<f64>, Option<f64>),
        c: Cell,
    ) -> bool {
        fn meets(
            curve: &Curve2,
            [r0, r1]: [f64; 2],
            cell: Cell,
            periods: (Option<f64>, Option<f64>),
            depth: u32,
        ) -> bool {
            let met = box_meets(&piece_box(curve, [r0, r1]), cell, periods);
            if !met || depth == 0 {
                return met;
            }
            let m = (r0 + r1) / 2.0;
            meets(curve, [r0, m], cell, periods, depth - 1)
                || meets(curve, [m, r1], cell, periods, depth - 1)
        }
        let boundary = boundary_of(body, face).unwrap();
        let crossed = boundary
            .curves
            .iter()
            .any(|&(curve, range)| meets(curve, range, c, periods, BOUNDARY_DEPTH));
        let [[u0, u1], [v0, v1]] = c;
        let middle = Point2::new((u0 + u1) / 2.0, (v0 + v1) / 2.0);
        !crossed && matches!(point_in_face(body, face, middle), Ok(Place::Outside))
    }

    /// An elliptic prism with a filleted rim, tilted: its rim's pcurves
    /// are splines on the plane, the wall and the pipe.
    fn tilted_rim() -> Body {
        let b = crate::blend::tests::elliptic();
        let rim = b
            .edges()
            .find(|&e| {
                let x = b.edge(e).unwrap();
                b.curve(x.curve).unwrap().is_closed() && b.vertex(x.start).unwrap().point.z > 0.5
            })
            .unwrap();
        let fillet = EdgeBlend {
            edge: b.edge(rim).unwrap().name,
            kind: BlendKind::Fillet { radius: 0.15 },
        };
        let axis = UnitVector3::new_unchecked(Vector3::new(0.6, 0.0, 0.8));
        blend(OpKey(2), &b, &[fillet])
            .unwrap()
            .0
            .transformed(&Rigid::rotation(axis, 0.7))
            .unwrap()
    }

    /// Ryukei 38.E (#1954, #2189): a search's cells are left out as they
    /// were when each read the boundary again, on every face of a tilted
    /// rim. The face's loops are walked once, not once for each cell the
    /// boundary doesn't cross, and its pcurves are cut for less than half
    /// the boxes.
    #[test]
    fn a_boundary_read_once_answers_the_same() {
        let b = tilted_rim();
        let mut rng = ryukei_testkit::Lcg::new(0x38e0);
        let count = || [BOXED.with(|n| n.get()), LOOPS_WALKED.with(|n| n.get())];
        let (mut once, mut afresh) = ([0; 2], [0; 2]);
        let (mut left_out, mut kept) = (0, 0);
        for f in b.faces().collect::<Vec<_>>() {
            let periods = b.surfaces[b.faces[f].surface].periods();
            let whole = face_cell(&b, f).unwrap();
            let rim = boundary_of(&b, f).unwrap();
            for i in 0..200 {
                // Sizes from the whole box down to a thousandth of it,
                // some past its edges.
                let part = crate::math::exp(-7.0 * f64::from(i) / 200.0);
                let c: Cell = whole.map(|[lo, hi]| {
                    let w = (hi - lo) * part;
                    let a = lo + (hi - lo) * rng.next_f64(-0.1, 1.1) - 0.5 * w;
                    [a, a + w]
                });
                let n = count();
                // unmetered: a unit test
                let got = outside(&b, f, &rim, periods, c, &Meter::free());
                let m = count();
                assert_eq!(got, outside_afresh(&b, f, periods, c), "{f:?} {c:?}");
                let after = count();
                for k in 0..2 {
                    once[k] += m[k] - n[k];
                    afresh[k] += after[k] - m[k];
                }
                *(if got { &mut left_out } else { &mut kept }) += 1;
            }
        }
        assert!(left_out > 50 && kept > 50, "{left_out} out, {kept} kept");
        assert!(2 * once[0] < afresh[0], "{once:?} against {afresh:?}");
        assert_eq!(once[1], b.faces().count());
        assert!(20 * once[1] < afresh[1], "{once:?} against {afresh:?}");
    }
}
