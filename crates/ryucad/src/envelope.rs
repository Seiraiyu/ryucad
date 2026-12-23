//! `ryucad envelope` (ryueda 9.C, design 1037): a board's shape for
//! ryueda, read from a planar face of a part and keepout sketches on it.
//! The face's outer loop is the outline, its inner loops cutouts, or
//! circles ryueda drills or routes by its own preset. Lines stay lines,
//! circular arcs become arcs through three points, and any other edge is
//! flattened to lines within 1 µm (the shape is then `approximate_nm`).
//! Every contour is in the board frame: the face's plane, its normal
//! outwards, its origin the face's lowest-left vertex. IDs come from
//! stable names, so a rebuild that keeps the edges keeps them.

use crate::doc::assembly::Rev;
use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use ryu_mcad::envelope::{self as env, Sides};
use ryu_mcad::{Contour, Edge};
use ryukei::geom::{Curve, Frame, Point3, Rigid, Surface, Vector3};
use ryukei::measure::Entity;
use ryukei::topo::{Body, FaceId, RegionKind, Sense};
use serde_json::{Value, json};
use std::sync::Arc;

/// How far a flattened curve may stray from its lines: 1 µm.
const FLAT_M: f64 = 1e-6;

/// The face an envelope reads, placed: its body, the face, and the
/// board frame in the part's coordinates.
pub(crate) struct Board {
    pub built: Arc<crate::rebuild::Built>,
    pub face: FaceId,
    pub frame: Frame,
    pub part: Id,
    /// The body's pose in the part.
    pub pose: Rigid,
}

fn one_face(reference: &str) -> Error {
    Error::new(
        Code::InvalidParam,
        format!("{reference} isn't a face: an envelope reads one planar face"),
    )
    .with("entity", reference)
}

fn surface_name(s: &Surface) -> &'static str {
    match s {
        Surface::Plane(_) => "plane",
        Surface::Cylinder(_) => "cylinder",
        Surface::Cone(_) => "cone",
        Surface::Sphere(_) => "sphere",
        Surface::Torus(_) => "torus",
        Surface::Nurbs(_) => "nurbs",
        Surface::Extrusion(_) => "extrusion",
        Surface::Revolution(_) => "revolution",
        Surface::Pipe(_) => "pipe",
        Surface::Sweep(_) => "sweep",
        Surface::Offset(_) => "offset",
        Surface::Bent(_) => "bent",
        _ => "curved",
    }
}

/// The direction `x_axis` names: a datum axis, or a linear edge.
fn axis(s: &mut Session, x_axis: &str, rev: &Rev) -> Result<Vector3> {
    let wrong = || {
        Error::new(
            Code::InvalidParam,
            format!("{x_axis} is neither a datum axis nor a straight edge"),
        )
        .with("param", "x_axis")
    };
    if let Some(d) = crate::geometry::locate_at(s, x_axis, rev)? {
        return match d.geom {
            crate::geometry::Geom::Axis(a) => Ok(a.dir.get()),
            _ => Err(wrong()),
        };
    }
    let located = crate::measure::locate_at(s, x_axis, rev)?;
    let [l] = located.as_slice() else {
        return Err(wrong());
    };
    let Entity::Edge(e) = l.entity else {
        return Err(wrong());
    };
    let body = &l.built.body;
    let edge = body.edge(e).ok_or_else(wrong)?;
    match body.curve(edge.curve) {
        Some(Curve::Line(line)) => Ok(l.pose.apply_vector(line.dir().get())),
        _ => Err(wrong()),
    }
}

/// The planar face `reference` names and its board frame: z its outward
/// normal, x `x_axis` projected into it (else the default frame's rule),
/// origin its vertex least in (y, x).
pub(crate) fn face(
    s: &mut Session,
    reference: &str,
    x_axis: Option<&str>,
    rev: &Rev,
) -> Result<Board> {
    let located = crate::measure::locate_at(s, reference, rev)?;
    let [l] = located.as_slice() else {
        return Err(one_face(reference));
    };
    let Entity::Face(f) = l.entity else {
        return Err(one_face(reference));
    };
    if l.built.reference {
        return Err(Error::new(
            Code::ReferenceBody,
            format!("{reference} is a reference body's face: an envelope reads a part's own"),
        )
        .with("entity", reference));
    }
    let body = &l.built.body;
    let face = body.face(f).ok_or_else(|| one_face(reference))?;
    let surface = body
        .surface(face.surface)
        .ok_or_else(|| one_face(reference))?;
    let Surface::Plane(plane) = surface else {
        return Err(Error::new(
            Code::EnvelopeFaceNotPlanar,
            format!(
                "{reference} is a {} face: an envelope reads a planar one",
                surface_name(surface)
            ),
        )
        .with("face", reference)
        .with("surface", surface_name(surface)));
    };
    let z = plane.frame().z().get();
    let n = match face.sense {
        Sense::Forward => z,
        Sense::Reversed => -z,
    };
    let part = l.part.clone();
    let built = Arc::clone(&l.built);
    let pose = l.pose;
    let n = pose.apply_vector(n);
    let p0 = pose.apply_point(plane.frame().origin());
    let x = match x_axis {
        Some(a) => {
            let d = axis(s, a, rev)?;
            let along = d - n * d.dot(n);
            if along.length() < 1e-9 {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("{a} is along the face's normal: it gives the board no x axis"),
                )
                .with("param", "x_axis"));
            }
            along
        }
        None => crate::geometry::default_frame(p0, n)?.x().get(),
    };
    let rough = Frame::new(p0, n, x).map_err(|e| {
        Error::new(Code::InvalidPlacement, "the face gives no frame")
            .with("kernel", format!("{e:?}"))
    })?;
    let into = Rigid::from_frame(&rough).inverse();
    let mut least: Option<(f64, f64, Point3)> = None;
    for lp in body.face_loops(f) {
        for fin in body.loop_fins(lp) {
            let Some(v) = body.fin_start(fin).and_then(|v| body.vertex(v)) else {
                continue;
            };
            let p = pose.apply_point(v.point);
            let q = into.apply_point(p);
            if least.is_none_or(|(y, x, _)| (q.y, q.x) < (y, x)) {
                least = Some((q.y, q.x, p));
            }
        }
    }
    let origin = least
        .map(|(_, _, p)| p)
        .ok_or_else(|| one_face(reference))?;
    let frame = Frame::new(origin, n, x).map_err(|e| {
        Error::new(Code::InvalidPlacement, "the face gives no frame")
            .with("kernel", format!("{e:?}"))
    })?;
    Ok(Board {
        built,
        face: f,
        frame,
        part,
        pose,
    })
}

/// How far from parallel or square two directions may be and still count
/// (the sine of the angle): the explicit tolerance rule for the slab test.
const SQUARE: f64 = 1e-9;

/// The thickness of `b`'s body behind its face along the face's normal,
/// in nanometres (ryueda 20.A, #1380): only where the body is one solid
/// whose every face is the board's face, a plane facing the other way at
/// one depth, or a wall running along the normal (a plane square to it, a
/// cylinder on an axis along it, an extrusion along it). Such a body is
/// the face swept to that depth, so the thickness is exact; anything else
/// (a pocket, a step, a chamfer, a boss) has none, and says why.
pub(crate) fn thickness(b: &Board) -> std::result::Result<i64, &'static str> {
    let body = &b.built.body;
    let solids = body
        .regions()
        .filter(|r| body.region(*r).is_some_and(|x| x.kind == RegionKind::Solid))
        .count();
    if solids != 1 {
        return Err("not_one_solid");
    }
    let n = b.frame.z().get();
    let o = b.frame.origin();
    let parallel = |v: Vector3| v.cross(n).length() <= SQUARE;
    let mut depth: Option<f64> = None;
    for f in body.faces() {
        if f == b.face {
            continue;
        }
        let face = body.face(f).ok_or("not_prismatic")?;
        let surface = body.surface(face.surface).ok_or("not_prismatic")?;
        let wall = match surface {
            Surface::Plane(p) => {
                let z = p.frame().z().get();
                let out = b.pose.apply_vector(match face.sense {
                    Sense::Forward => z,
                    Sense::Reversed => -z,
                });
                if out.dot(n).abs() <= SQUARE {
                    true
                } else if parallel(out) && out.dot(n) < 0.0 {
                    let d = (b.pose.apply_point(p.frame().origin()) - o).dot(n);
                    if d >= -ryukei::tol::LINEAR_RESOLUTION {
                        return Err("not_prismatic");
                    }
                    match depth {
                        None => depth = Some(d),
                        Some(e) if (e - d).abs() <= ryukei::tol::LINEAR_RESOLUTION => {}
                        Some(_) => return Err("not_prismatic"),
                    }
                    continue;
                } else {
                    false
                }
            }
            Surface::Cylinder(_) => surface
                .frame()
                .is_some_and(|fr| parallel(b.pose.apply_vector(fr.z().get()))),
            Surface::Extrusion(e) => parallel(b.pose.apply_vector(e.dir().get())),
            _ => false,
        };
        if !wall {
            return Err("not_prismatic");
        }
    }
    depth
        .map(|d| (-d * 1e9).round() as i64)
        .ok_or("not_prismatic")
}

/// A point of the part in nanometres of the board frame; its distance
/// off the plane in metres.
fn board_nm(into: &Rigid, p: Point3) -> ([i64; 2], f64) {
    let q = into.apply_point(p);
    (
        [(q.x * 1e9).round() as i64, (q.y * 1e9).round() as i64],
        q.z,
    )
}

/// One loop of the face, in the board frame.
pub(crate) struct Loop {
    pub id_hex: String,
    pub contour: Contour,
    pub approximate: bool,
    /// The loop's one circle, whole: its centre and diameter.
    pub circle: Option<([i64; 2], i64)>,
    pub area: f64,
}

/// The signed area of a contour's points (arcs by their mids), m².
fn area(c: &Contour) -> f64 {
    let mut pts = vec![c.start];
    for e in &c.edges {
        match e {
            Edge::Line { to } => pts.push(*to),
            Edge::Arc { mid, to } => {
                pts.push(*mid);
                pts.push(*to);
            }
        }
    }
    let mut a = 0.0;
    for w in pts.windows(2) {
        let (p, q) = (w[0], w[1]);
        a += (p[0] as f64 * 1e-9) * (q[1] as f64 * 1e-9)
            - (q[0] as f64 * 1e-9) * (p[1] as f64 * 1e-9);
    }
    a / 2.0
}

/// `c` walked the other way.
fn reversed(c: &Contour) -> Contour {
    let mut pts = vec![c.start];
    for e in &c.edges {
        pts.push(match e {
            Edge::Line { to } | Edge::Arc { to, .. } => *to,
        });
    }
    let mut edges = Vec::new();
    for (i, e) in c.edges.iter().enumerate().rev() {
        let to = pts[i];
        edges.push(match e {
            Edge::Line { .. } => Edge::Line { to },
            Edge::Arc { mid, .. } => Edge::Arc { mid: *mid, to },
        });
    }
    Contour {
        start: *pts.last().expect("a start"),
        edges,
    }
}

/// The lines a curve between `t0` and `t1` flattens to within 1 µm: each
/// line's end parameter, in order, the last `t1`.
fn flatten(c: &Curve, t0: f64, t1: f64, depth: u32, out: &mut Vec<f64>) {
    let m = 0.5 * (t0 + t1);
    let (a, b, p) = (c.point(t0), c.point(t1), c.point(m));
    let chord = Point3::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y), 0.5 * (a.z + b.z));
    if depth >= 2 && ((p - chord).length() <= FLAT_M || depth >= 24) {
        out.push(t1);
        return;
    }
    flatten(c, t0, m, depth + 1, out);
    flatten(c, m, t1, depth + 1, out);
}

/// Every loop of the board's face, as contours in its frame.
pub(crate) fn loops(b: &Board, reference: &str) -> Result<Vec<Loop>> {
    let body: &Body = &b.built.body;
    let into = Rigid::from_frame(&b.frame).inverse();
    let mut out = Vec::new();
    for (i, lp) in body.face_loops(b.face).enumerate() {
        let open = || {
            Error::new(
                Code::EnvelopeLoopOpen,
                format!("loop {i} of {reference} doesn't close"),
            )
            .with("face", reference)
            .with("loop", i)
        };
        let fins: Vec<_> = body.loop_fins(lp).collect();
        if fins.is_empty() {
            return Err(open());
        }
        let vertex = |v| body.vertex(v).map(|v| v.point);
        let start = vertex(body.fin_start(fins[0]).ok_or_else(open)?).ok_or_else(open)?;
        let (start_nm, _) = board_nm(&into, start);
        let mut edges = Vec::new();
        let mut approximate = false;
        let mut circle = None;
        let mut names = Vec::new();
        for &fin in &fins {
            let f = body.fin(fin).ok_or_else(open)?;
            let e = body.edge(f.edge).ok_or_else(open)?;
            names.push(e.name.to_string());
            let curve = body.curve(e.curve).ok_or_else(open)?;
            let [a, z] = e.interval;
            let (t0, t1) = match f.sense {
                Sense::Forward => (a, z),
                Sense::Reversed => (z, a),
            };
            let end = vertex(body.fin_end(fin).ok_or_else(open)?).ok_or_else(open)?;
            let (to, off) = board_nm(&into, end);
            if off.abs() > FLAT_M {
                return Err(open());
            }
            let at = |t: f64| board_nm(&into, curve.point(t)).0;
            match curve {
                Curve::Line(_) => edges.push(Edge::Line { to }),
                Curve::Circle(c) => {
                    let sweep = t1 - t0;
                    if (sweep.abs() - std::f64::consts::TAU).abs() < 1e-9 {
                        if fins.len() == 1 {
                            let (centre, _) = board_nm(&into, c.frame().origin());
                            circle = Some((centre, (2.0 * c.radius() * 1e9).round() as i64));
                        }
                        edges.push(Edge::Arc {
                            mid: at(t0 + 0.25 * sweep),
                            to: at(t0 + 0.5 * sweep),
                        });
                        edges.push(Edge::Arc {
                            mid: at(t0 + 0.75 * sweep),
                            to,
                        });
                    } else {
                        edges.push(Edge::Arc {
                            mid: at(0.5 * (t0 + t1)),
                            to,
                        });
                    }
                }
                _ => {
                    approximate = true;
                    let mut ts = Vec::new();
                    flatten(curve, t0, t1, 0, &mut ts);
                    let last = ts.len() - 1;
                    for (k, t) in ts.into_iter().enumerate() {
                        edges.push(Edge::Line {
                            to: if k == last { to } else { at(t) },
                        });
                    }
                }
            }
        }
        if edges.last().map(|e| match e {
            Edge::Line { to } | Edge::Arc { to, .. } => *to,
        }) != Some(start_nm)
        {
            return Err(open());
        }
        names.sort();
        let contour = Contour {
            start: start_nm,
            edges,
        };
        out.push(Loop {
            id_hex: names.into_iter().next().unwrap_or_default(),
            area: area(&contour),
            contour,
            approximate,
            circle,
        });
    }
    Ok(out)
}

/// `SKETCH[:top|bottom|both][@HEIGHT]`: the sketch, its sides (both when
/// unsaid), and its height in nanometres (none keeps out placements).
pub(crate) fn keepout_arg(
    text: &str,
    unit: crate::units::Unit,
) -> Result<(String, Sides, Option<i64>)> {
    let bad = |why: &str| {
        Error::new(Code::InvalidParam, format!("--keepout {text}: {why}")).with("param", "keepout")
    };
    let (rest, height) = match text.split_once('@') {
        Some((r, h)) => {
            let q = crate::units::Quantity::parse(h, unit)
                .map_err(|_| bad("its height isn't a length"))?;
            let m = q.meters();
            if !(0.0..=500.0).contains(&m) {
                return Err(bad("its height is below 0 or past 500 m"));
            }
            (r, Some((m * 1e9).round() as i64))
        }
        None => (text, None),
    };
    let (sketch, side) = match rest.split_once(':') {
        Some((s, "top")) => (s, Sides::Top),
        Some((s, "bottom")) => (s, Sides::Bottom),
        Some((s, "both")) => (s, Sides::Both),
        Some(_) => return Err(bad("its side is top, bottom or both")),
        None => (rest, Sides::Both),
    };
    if sketch.is_empty() {
        return Err(bad("it names no sketch"));
    }
    Ok((sketch.to_owned(), side, height))
}

/// A sketch's closed loops as keepouts in the board frame, and a
/// warning when it has none.
fn keepouts(
    s: &mut Session,
    b: &Board,
    arg: &str,
    warnings: &mut Vec<Value>,
) -> Result<Vec<env::Keepout>> {
    use crate::doc::sketch::Geometry;
    let unit = s.project().manifest.default_unit;
    let (name, side, height) = keepout_arg(arg, unit)?;
    let id = Id::parse(&name, "feature")?;
    let built = s.rebuilt(&b.part)?;
    let solved = match built.features.iter().find(|(f, _)| f == &id) {
        Some((_, Ok(o))) => o.sketch().cloned(),
        Some((_, Err(e))) => return Err(e.clone()),
        None => None,
    }
    .ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!("part {} has no sketch {name}", b.part),
        )
        .with("part", &b.part)
        .with("feature", &name)
    })?;
    let solved: &crate::sketch::Solved = &solved;
    let z = solved.frame.apply_vector(Vector3::new(0.0, 0.0, 1.0));
    let n = b.frame.z().get();
    let cos = z.dot(n).abs().min(1.0);
    let angle = ryukei::math::acos(cos);
    if angle > 1e-9 {
        return Err(Error::new(
            Code::EnvelopeSketchNotParallel,
            format!(
                "sketch {name} isn't parallel to the face: they're {:.3}° apart",
                angle.to_degrees()
            ),
        )
        .with("sketch", &name)
        .with("angle_deg", (angle.to_degrees() * 1e3).round() / 1e3));
    }
    let into = Rigid::from_frame(&b.frame).inverse();
    let at = |m: [f64; 2]| {
        board_nm(
            &into,
            solved.frame.apply_point(Point3::new(m[0], m[1], 0.0)),
        )
        .0
    };
    let point = |id: &Id| match solved.sketch.entities[id].geometry {
        Geometry::Point { m } => m,
        _ => unreachable!("validated: curves are built on points"),
    };
    if solved.report.loops.is_empty() {
        let entities: Vec<&Id> = solved.report.open.iter().flat_map(|(c, _)| c).collect();
        warnings.push(json!({
            "code": "envelope_keepout_open",
            "sketch": name,
            "entities": entities,
            "message": format!("sketch {name} has no closed profile, so it keeps nothing out"),
        }));
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for l in &solved.report.loops {
        let mut start = None;
        let mut edges = Vec::new();
        for (e, back) in l {
            match &solved.sketch.entities[e].geometry {
                Geometry::Line { start: a, end: z } => {
                    let (a, z) = if *back { (z, a) } else { (a, z) };
                    start.get_or_insert(at(point(a)));
                    edges.push(Edge::Line { to: at(point(z)) });
                }
                Geometry::Arc {
                    center,
                    start: a,
                    end: z,
                } => {
                    let (c, p, q) = (point(center), point(a), point(z));
                    let r = ryukei::math::hypot(p[0] - c[0], p[1] - c[1]);
                    let a0 = ryukei::math::atan2(p[1] - c[1], p[0] - c[0]);
                    let mut a1 = ryukei::math::atan2(q[1] - c[1], q[0] - c[0]);
                    if a1 <= a0 {
                        a1 += std::f64::consts::TAU;
                    }
                    let (s, co) = ryukei::math::sin_cos(0.5 * (a0 + a1));
                    let mid = at([c[0] + r * co, c[1] + r * s]);
                    let (from, to) = if *back { (q, p) } else { (p, q) };
                    start.get_or_insert(at(from));
                    edges.push(Edge::Arc { mid, to: at(to) });
                }
                Geometry::Circle { center, r_m } => {
                    let c = point(center);
                    let r = *r_m;
                    let first = at([c[0] + r, c[1]]);
                    start.get_or_insert(first);
                    edges.push(Edge::Arc {
                        mid: at([c[0], c[1] + r]),
                        to: at([c[0] - r, c[1]]),
                    });
                    edges.push(Edge::Arc {
                        mid: at([c[0], c[1] - r]),
                        to: first,
                    });
                }
                Geometry::Point { .. } | Geometry::Text(_) => {}
            }
        }
        let anchor = crate::profile::anchor(solved, l);
        let key = crate::profile::entity_key(&b.part, &id, &anchor);
        out.push(env::Keepout {
            id: format!("keepout/{name}/{key:032x}"),
            contour: Contour {
                start: start.expect("a loop has curves"),
                edges,
            },
            side,
            max_height_nm: height,
            approximate_nm: None,
        });
    }
    Ok(out)
}

/// What `ryucad envelope` is asked.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub part: String,
    pub face: String,
    pub x_axis: Option<String>,
    pub keepouts: Vec<String>,
    pub rev: Option<String>,
}

/// The envelope `ask` gives, and its warnings.
pub fn document(session: &mut Session, ask: &Ask) -> Result<(env::Envelope, Vec<Value>)> {
    let rev_text = ask.rev.clone().unwrap_or_else(|| "working".into());
    let (rev, git) = match rev_text.strip_prefix("label:") {
        Some(l) => (Rev::Label(l.to_owned()), None),
        None if rev_text == "working" => (Rev::Working, None),
        None => (Rev::Working, Some(rev_text.clone())),
    };
    let project = session
        .project()
        .manifest
        .project
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_default();
    let (_, s) = session.at(git.as_deref())?;
    let b = face(s, &ask.face, ask.x_axis.as_deref(), &rev)?;
    if b.part.as_str() != ask.part {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{} is a face of part {}, not {}",
                ask.face, b.part, ask.part
            ),
        )
        .with("param", "face"));
    }
    let mut ls = loops(&b, &ask.face)?;
    // The outline is the loop of greatest area; it runs counterclockwise.
    let outer = ls
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.area.abs().total_cmp(&b.1.area.abs()))
        .map(|(i, _)| i)
        .expect("a face has a loop");
    let o = ls.remove(outer);
    let outline = env::Shape {
        id: format!("loop/{}", o.id_hex),
        contour: if o.area < 0.0 {
            reversed(&o.contour)
        } else {
            o.contour
        },
        approximate_nm: o.approximate.then_some(1000),
    };
    let (mut cutouts, mut circles) = (Vec::new(), Vec::new());
    for l in ls {
        match l.circle {
            Some((at, d)) => circles.push(env::Circle {
                id: format!("circle/{}", l.id_hex),
                at,
                diameter_nm: d,
            }),
            None => cutouts.push(env::Shape {
                id: format!("loop/{}", l.id_hex),
                contour: l.contour,
                approximate_nm: l.approximate.then_some(1000),
            }),
        }
    }
    cutouts.sort_by(|a, b| a.id.cmp(&b.id));
    circles.sort_by(|a, b| a.id.cmp(&b.id));
    let mut warnings = Vec::new();
    let mut ks = Vec::new();
    for k in &ask.keepouts {
        ks.extend(keepouts(s, &b, k, &mut warnings)?);
    }
    let thickness_nm = match thickness(&b) {
        Ok(t) => Some(t),
        Err(reason) => {
            warnings.push(json!({
                "code": "envelope_thickness_unknown",
                "face": ask.face,
                "reason": reason,
                "message": format!(
                    "{} has no single thickness behind it ({reason}), so the envelope carries none",
                    ask.face
                ),
            }));
            None
        }
    };
    let f = &b.frame;
    let (x, y, z) = (f.x().get(), f.y().get(), f.z().get());
    let o = f.origin();
    let pose = ryu_mcad::Pose {
        r: [[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]],
        t: [o.x, o.y, o.z],
    };
    let d = env::Envelope {
        source: env::Source {
            project,
            part: ask.part.clone(),
            rev: rev_text,
            face: ask.face.clone(),
            x_axis: ask.x_axis.clone(),
            keepouts: ask.keepouts.clone(),
            ryucad: env!("CARGO_PKG_VERSION").into(),
        },
        frame: ryu_mcad::frame_of(&pose),
        outline,
        cutouts,
        circles,
        keepouts: ks,
        thickness_nm,
    };
    env::judge(&d).map_err(|e| fault(&e, "the envelope"))?;
    Ok((d, warnings))
}

/// A document's fault as ryucad's error.
pub(crate) fn fault(f: &ryu_mcad::Fault, path: &str) -> Error {
    match f {
        ryu_mcad::Fault::TooNew(n) => Error::new(
            Code::EnvelopeFormatTooNew,
            format!(
                "{path} is envelope format {n}; this build reads {}",
                env::FORMAT
            ),
        )
        .with("format", n),
        ryu_mcad::Fault::Invalid { pointer, why } => Error::new(
            Code::EnvelopeUnreadable,
            format!("{path} isn't an envelope ryucad reads: {why}"),
        )
        .with("pointer", pointer)
        .with("reason", why),
    }
}

/// The JSON pointers at which two values differ, at most 16.
fn diff(at: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    if out.len() >= 16 || a == b {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                let tok = k.replace('~', "~0").replace('/', "~1");
                diff(
                    &format!("{at}/{tok}"),
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (u, v)) in x.iter().zip(y).enumerate() {
                diff(&format!("{at}/{i}"), u, v, out);
            }
        }
        _ => out.push(if at.is_empty() {
            "/".into()
        } else {
            at.to_owned()
        }),
    }
}

/// The ask a document's `source` records.
fn ask_of(d: &env::Envelope) -> Ask {
    Ask {
        part: d.source.part.clone(),
        face: d.source.face.clone(),
        x_axis: d.source.x_axis.clone(),
        keepouts: d.source.keepouts.clone(),
        rev: Some(d.source.rev.clone()),
    }
}

/// `envelope`: the document as text with its file name, or with `again`
/// the one a document's recipe makes now, or with `check` whether a
/// written one is current (`envelope_stale` with what differs).
pub fn run(
    session: &mut Session,
    ask: Option<Ask>,
    again: Option<&str>,
    check: Option<&str>,
) -> Result<Value> {
    let read = |path: &str| -> Result<env::Envelope> {
        let bytes = std::fs::read(path).map_err(|e| Error::io(std::path::Path::new(path), &e))?;
        env::read(&bytes).map_err(|e| fault(&e, path))
    };
    let ask = match (ask, again.or(check)) {
        (Some(a), None) => a,
        (None, Some(path)) => ask_of(&read(path)?),
        _ => {
            return Err(Error::new(
                Code::Usage,
                "envelope takes a part and a face, or --again or --check with a file",
            ));
        }
    };
    let (d, warnings) = document(session, &ask)?;
    let text = env::to_text(&d);
    let mut v = if let Some(path) = check {
        let old = read(path)?;
        let strip = |d: &env::Envelope| {
            let mut v: Value = serde_json::from_str(&env::to_text(d)).expect("canonical JSON");
            v["source"]
                .as_object_mut()
                .expect("an object")
                .remove("ryucad");
            v
        };
        let mut differs = Vec::new();
        diff("", &strip(&old), &strip(&d), &mut differs);
        if !differs.is_empty() {
            return Err(Error::new(
                Code::EnvelopeStale,
                format!(
                    "{path} isn't the envelope ryucad writes now: {}",
                    differs.join(", ")
                ),
            )
            .with("differs", differs));
        }
        json!({"current": true})
    } else {
        json!({
            "document": text,
            "file_name": format!("{}.envelope.json", ask.part),
            "counts": {"cutouts": d.cutouts.len(), "circles": d.circles.len(), "keepouts": d.keepouts.len()},
        })
    };
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    Ok(v)
}

#[cfg(test)]
mod tests;
