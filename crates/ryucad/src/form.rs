//! Forms (ryucad 42.B, design 1320): the `form` feature kind, its
//! rebuild through `ryukei::sheet_metal::form`, its origins, the forms a
//! solid holds (read from its faces' origins), and their frames, marks
//! and reading.

use crate::doc::files::Feature;
use crate::doc::form::Form;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::feature::{BodyUse, FeatureKind, Write, made};
use crate::proto::FeatureFields;
use serde_json::{Value, json};

/// The `form` feature kind.
pub(crate) struct Forms;

impl FeatureKind for Forms {
    fn types(&self) -> &'static [&'static str] {
        &["form"]
    }

    fn fields(&self, _ty: &str) -> &'static [&'static str] {
        crate::doc::form::REQUEST_FIELDS
    }

    fn body(&self, _ty: &str) -> BodyUse {
        BodyUse::SOLID
    }

    fn take_given(&self, _ty: &str, given: &mut crate::feature::Given) -> Result<()> {
        take_given(&mut given.fields);
        Ok(())
    }

    fn default_target(&self, ty: &str, cx: &mut Write<'_>) -> Result<()> {
        crate::sheet_metal::SheetMetal.default_target(ty, cx)
    }

    fn from_given(
        &self,
        _ty: &str,
        current: Option<&Feature>,
        cx: &mut Write<'_>,
    ) -> Result<Feature> {
        from_given(current, &cx.given.fields, cx.unit, cx.env)
    }

    fn report(&self, part: &Part, _unit: crate::units::Unit, f: &Feature) -> Value {
        let Feature::Form(x) = f else {
            unreachable!("a form")
        };
        report(part, x)
    }

    fn rechecks(&self, old: &Feature, new: &Feature) -> bool {
        new != old
    }

    fn rebuild(&self, cx: &crate::feature::RebuildCx<'_>, f: &Feature) -> crate::feature::Outcome {
        let Feature::Form(x) = f else {
            unreachable!("a form")
        };
        made(build(cx.part, cx.solids, cx.id, x, cx.before, cx.run))
    }

    fn reads<'f>(&self, f: &'f Feature) -> Vec<crate::kind::Read<'f>> {
        use crate::kind as k;
        k::targets(f, "targets", Some(k::Want::Solid), Some(k::SHEET_METAL))
    }
}

/// A form as output reports it (`feature.show`, and `feature.add`'s and
/// `edit`'s `feature`): its file's fields, and its radius resolved, the
/// founder's listed in `inherited` (#1510), as a flange's report does.
pub(crate) fn report(part: &Part, x: &Form) -> Value {
    let mut v = x.fields();
    let mut inherited = Vec::new();
    if x.radius.is_none()
        && let Some(b) = crate::sheet_metal::founder(part, &x.target)
    {
        v["radius"] = json!(b.radius.text());
        inherited.push("radius");
    }
    v["inherited"] = json!(inherited);
    v
}

/// What the CLI sends a form in other fields: `--length` as an extent of
/// only a length, `--depth` as a hole's blind depth.
pub(crate) fn take_given(f: &mut FeatureFields) {
    if f.length.is_none()
        && let Some(Value::Object(e)) = &f.extent
        && e.len() == 1
        && let Some(l) = e.get("length")
    {
        f.length = Some(l.clone());
        f.extent = None;
    }
    if let Some(Value::Object(d)) = &f.depth
        && d.len() == 1
        && let Some(b) = d.get("blind")
    {
        f.depth = Some(b.clone());
    }
}

/// A form from a request: `current`'s fields (or none), each given field
/// over them (`""` drops one), read as a form file.
pub(crate) fn from_given(
    current: Option<&Feature>,
    f: &FeatureFields,
    unit: crate::units::Unit,
    env: &crate::expr::Env,
) -> Result<Feature> {
    let mut v = match current {
        Some(Feature::Form(x)) => x.fields(),
        _ => json!({}),
    };
    let o = v.as_object_mut().expect("fields are an object");
    let put = |o: &mut serde_json::Map<String, Value>, k: &str, x: &Option<Value>| match x {
        Some(Value::String(s)) if s.is_empty() => {
            o.remove(k);
        }
        Some(x) => {
            o.insert(k.into(), x.clone());
        }
        None => {}
    };
    match (&f.target, &f.targets) {
        (Some(_), Some(_)) => {
            return Err(Error::new(Code::Usage, "give a form's target once"));
        }
        (Some(t), None) => {
            o.insert("target".into(), json!(t));
        }
        (None, Some(ts)) => match ts.as_slice() {
            [t] => {
                o.insert("target".into(), json!(t));
            }
            _ => {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("a form acts on one target, not {}", ts.len()),
                )
                .with("param", "targets"));
            }
        },
        (None, None) => {}
    }
    if let Some(s) = &f.sketch {
        o.insert("sketch".into(), json!(s));
    }
    if let Some(p) = &f.points {
        o.insert("points".into(), json!(p));
    }
    if let Some(s) = &f.shape {
        o.insert("shape".into(), json!(s));
    }
    // A bead's path: entities in order, given as `l1,a1,l2`.
    match f.path.as_deref() {
        Some("") => {
            o.remove("path");
        }
        Some(p) => {
            let ids: Vec<&str> = p.split(',').map(str::trim).collect();
            o.insert("path".into(), json!(ids));
        }
        None => {}
    }
    if let Some(l) = &f.loops {
        if l.is_empty() {
            o.remove("loops");
        } else {
            o.insert("loops".into(), json!(l));
        }
    }
    match f.profile.as_deref() {
        Some("") => {
            o.remove("profile");
        }
        Some(p) => {
            o.insert("profile".into(), json!(p));
        }
        None => {}
    }
    // A bead's ends: one kind is both (ryucad 45.A).
    let given: Option<Vec<String>> = match &f.ends {
        None => None,
        Some(Value::String(e)) if e.trim().is_empty() => Some(Vec::new()),
        Some(Value::String(e)) => Some(e.split(',').map(|k| k.trim().to_owned()).collect()),
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|k| k.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .ok_or_else(|| {
                    Error::new(
                        Code::InvalidParam,
                        "a bead's ends are round, square, ramp or open",
                    )
                    .with("param", "ends")
                })?,
        ),
        Some(_) => {
            return Err(Error::new(
                Code::InvalidParam,
                "a bead's ends are a kind or two: round, square, ramp or open",
            )
            .with("param", "ends"));
        }
    };
    match given.as_deref() {
        Some([]) => {
            o.remove("ends");
        }
        Some(kinds) => {
            let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
            let both = match kinds.as_slice() {
                [k] => vec![*k, *k],
                [a, b] => vec![*a, *b],
                _ => {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!(
                            "a bead has two ends, not {}: give one kind or two",
                            kinds.len()
                        ),
                    )
                    .with("param", "ends"));
                }
            };
            o.insert("ends".into(), json!(both));
        }
        None => {}
    }
    let along: Option<Vec<String>> = match &f.open_along {
        None => None,
        Some(Value::String(l)) if l.trim().is_empty() => Some(Vec::new()),
        Some(Value::String(l)) => Some(l.split(',').map(|e| e.trim().to_owned()).collect()),
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|e| e.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .ok_or_else(|| {
                    Error::new(Code::InvalidParam, "open_along names sketch entities")
                        .with("param", "open_along")
                })?,
        ),
        Some(_) => {
            return Err(Error::new(
                Code::InvalidParam,
                "open_along is a list of sketch entities",
            )
            .with("param", "open_along"));
        }
    };
    match along {
        Some(ids) if ids.is_empty() => {
            o.remove("open_along");
        }
        Some(ids) => {
            o.insert("open_along".into(), json!(ids));
        }
        None => {}
    }
    match f.open_side.as_deref() {
        Some("") => {
            o.remove("open_side");
        }
        Some(s) => {
            o.insert("open_side".into(), json!(s));
        }
        None => {}
    }
    // A ramp given empty, as `""` or `{"angle": ""}` (an empty
    // --ramp-angle or --ramp-length), clears it.
    let ramp = match &f.ramp {
        Some(Value::Object(m)) if m.values().all(|v| v.as_str() == Some("")) => Some(json!("")),
        r => r.clone(),
    };
    for (k, x) in [
        ("length", &f.length),
        ("width", &f.width),
        ("height", &f.height),
        ("ramp", &ramp),
        ("kerf", &f.kerf),
        ("diameter", &f.diameter),
        ("depth", &f.depth),
        ("angle", &f.angle),
        ("hole_diameter", &f.hole_diameter),
        ("rotation", &f.rotation),
        ("radius", &f.radius),
    ] {
        put(o, k, x);
    }
    match f.direction.as_deref() {
        Some("down") => {
            o.insert("direction".into(), json!("down"));
        }
        Some("up") | Some("") => {
            o.remove("direction");
        }
        Some(other) => {
            return Err(Error::new(
                Code::InvalidParam,
                format!("a form's direction is up or down, not {other}"),
            )
            .with("param", "direction"));
        }
        None => {}
    }
    // A bead's ramp belongs to its ramp ends: ends edited to hold none
    // (absent ends are round) take it away.
    if o.get("shape").and_then(Value::as_str) == Some("bead")
        && f.ends.is_some()
        && !o
            .get("ends")
            .and_then(Value::as_array)
            .is_some_and(|e| e.iter().any(|k| k == "ramp"))
    {
        o.remove("ramp");
    }
    let mut r = crate::doc::files::Obj::new(&v, "")?;
    let x = Form::from_fields(&mut r, unit, env)?;
    r.finish()?;
    Ok(Feature::Form(Box::new(x)))
}

use crate::doc::solid::Operation;
use crate::rebuild::{Built, Made, Origins, Results, Run};
use crate::solid::Solids;
use ryukei::geom::{Frame, Vector3};
use ryukei::name::{Event, Name, OpKey};
use ryukei::sheet_metal::{FormShape, FormSpec, SheetOptions};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A form's place key: `ryucad.form\0<part>\0<feature>\0<point>`.
pub fn place_key(part: &Id, feature: &Id, point: &Id) -> Name {
    Name::from_u128(
        OpKey::from_bytes(format!("ryucad.form\0{part}\0{feature}\0{point}").as_bytes()).0,
    )
}

/// The kernel's side of a file's.
fn side(s: crate::doc::form::Side) -> ryukei::sheet_metal::OpenSide {
    match s {
        crate::doc::form::Side::Left => ryukei::sheet_metal::OpenSide::Left,
        crate::doc::form::Side::Right => ryukei::sheet_metal::OpenSide::Right,
    }
}

/// The kernel's shape of `x`'s sizes.
pub(crate) fn shape(x: &Form) -> FormShape {
    use crate::doc::form::{KERF_MM, Ramp, Shape};
    match &x.shape {
        Shape::Dimple {
            diameter,
            depth,
            angle,
            hole,
        } => FormShape::Dimple {
            diameter: diameter.meters(),
            depth: depth.meters(),
            angle: angle
                .as_ref()
                .map_or(core::f64::consts::FRAC_PI_2, |a| a.radians()),
            hole: hole.as_ref().map(|h| h.meters()),
        },
        Shape::LancedBridge {
            length,
            width,
            height,
            ramp,
            kerf,
            open,
        } => {
            let h = height.meters();
            let run = match ramp {
                Ramp::Angle(a) => h / ryukei::math::tan(a.radians()),
                Ramp::Length(l) => l.meters(),
            };
            FormShape::LancedBridge {
                length: length.meters(),
                width: width.meters(),
                height: h,
                run,
                kerf: kerf.as_ref().map_or(KERF_MM * 1e-3, |k| k.meters()),
                open: open.map(side),
            }
        }
        Shape::Louvre {
            length,
            width,
            height,
            kerf,
            open,
        } => FormShape::Louvre {
            length: length.meters(),
            width: width.meters(),
            height: height.meters(),
            kerf: kerf.as_ref().map_or(KERF_MM * 1e-3, |k| k.meters()),
            open: side(*open),
        },
        Shape::ExtrudedHole { diameter, height } => FormShape::ExtrudedHole {
            diameter: diameter.meters(),
            height: height.meters(),
        },
        Shape::Bead {
            width,
            depth,
            flat,
            ends,
            ramp,
        } => {
            use crate::doc::form::End;
            use ryukei::sheet_metal::BeadEnd;
            let d = depth.meters();
            // An angle of 90 deg or more runs no way (<= 0 or NaN), which
            // the kernel refuses as the form's ramp.
            let run = ramp.as_ref().map(|r| match r {
                Ramp::Angle(a) => d / ryukei::math::tan(a.radians()),
                Ramp::Length(l) => l.meters(),
            });
            FormShape::Bead {
                width: width.meters(),
                depth: d,
                profile: if *flat {
                    ryukei::sheet_metal::BeadProfile::Flat
                } else {
                    ryukei::sheet_metal::BeadProfile::Round
                },
                ends: ends.map(|e| match e {
                    End::Round => BeadEnd::Round,
                    End::Open => BeadEnd::Open,
                    End::Square => BeadEnd::Square,
                    // The file holds a ramp wherever an end is one.
                    End::Ramp => BeadEnd::Ramp {
                        run: run.unwrap_or(f64::NAN),
                    },
                }),
            }
        }
        Shape::Offset { height, ramp } => {
            let h = height.meters();
            FormShape::Offset {
                height: h,
                run: match ramp {
                    Ramp::Angle(a) => h / ryukei::math::tan(a.radians()),
                    Ramp::Length(l) => l.meters(),
                },
            }
        }
        Shape::FlangedCutout { height } => FormShape::FlangedCutout {
            height: height.meters(),
        },
    }
}

/// Each place of `x`: its point and its frame (origin the point, `z` the
/// sketch's normal, `x` the sketch's `x` turned by `rotation`).
pub(crate) fn places(
    part: &Part,
    id: &Id,
    x: &Form,
    before: &dyn Results,
) -> Result<Vec<(Id, Frame, Vec<ryukei::sweep::Segment>)>> {
    let solved = crate::rebuild::sketch_input(part, id, &x.sketch, before)?;
    if !x.shape.at_points() {
        return path_places(part, id, x, solved);
    }
    let at = crate::hole::sketch_points("form", id, &x.sketch, &x.points, solved)?;
    let rot = x.rotation.as_ref().map_or(0.0, |r| r.radians());
    let (sn, cs) = ryukei::math::sin_cos(rot);
    let f = &solved.frame;
    let ex = f.apply_vector(Vector3::new(cs, sn, 0.0));
    let ez = f.apply_vector(Vector3::new(0.0, 0.0, 1.0));
    at.into_iter()
        .map(|(p, q)| {
            let frame = Frame::new(q, ez, ex).map_err(|e| {
                Error::new(Code::InvalidParam, format!("form {id}: {e}")).with("feature", id)
            })?;
            Ok((p, frame, Vec::new()))
        })
        .collect()
}

/// A path or region form's places (ryucad 42.D), each in the sketch's
/// frame: a bead's one, keyed by its first entity, its chain the path's
/// entities joined end to end; an offset's or cut-out's one per entry of
/// `loops`, keyed by that entity, its chain the closed loop holding it.
fn path_places(
    part: &Part,
    id: &Id,
    x: &Form,
    solved: &crate::sketch::Solved,
) -> Result<Vec<(Id, Frame, Vec<ryukei::sweep::Segment>)>> {
    use ryukei::sweep::SegmentKey;
    let frame = Frame::from_rigid(&solved.frame).map_err(|e| {
        Error::new(Code::Internal, "a sketch frame that isn't one").with("kernel", format!("{e:?}"))
    })?;
    if !x.path.is_empty() {
        let key = |e: &Id| SegmentKey(crate::profile::entity_key(&part.id, &x.sketch, e));
        let not_joined = |a: &Id, b: &Id| {
            Error::new(
                Code::InvalidParam,
                format!("form {id}: {a} and {b} don't meet end to end"),
            )
            .with("pointer", "/path")
            .with("feature", id)
            .with("entities", [a.clone(), b.clone()])
        };
        let ends = |s: &ryukei::sweep::Segment| (s.curve.point(s.t0), s.curve.point(s.t1));
        let near = |p: ryukei::geom::Point2, q: ryukei::geom::Point2| p.distance(q) <= 1e-9;
        let mut chain = Vec::with_capacity(x.path.len());
        for e in &x.path {
            use crate::doc::sketch::Geometry;
            if !matches!(
                solved.sketch.entities.get(e).map(|x| &x.geometry),
                Some(Geometry::Line { .. } | Geometry::Arc { .. })
            ) {
                return Err(Error::new(
                    Code::ProfileInvalid,
                    format!("form {id}: {e} is no line or arc of sketch {}", x.sketch),
                )
                .with("pointer", "/path")
                .with("feature", id)
                .with("entities", [e.clone()]));
            }
        }
        for (k, e) in x.path.iter().enumerate() {
            let fwd = crate::profile::segment(solved, e, false, key(e))?;
            let (a, b) = ends(&fwd);
            let reversed = match chain.last() {
                Some(prev) => {
                    let end = ends(prev).1;
                    if near(a, end) {
                        false
                    } else if near(b, end) {
                        true
                    } else {
                        return Err(not_joined(&x.path[k - 1], e));
                    }
                }
                None => match x.path.get(1) {
                    Some(next) => {
                        let n = crate::profile::segment(solved, next, false, key(next))?;
                        let (c, d) = ends(&n);
                        if near(b, c) || near(b, d) {
                            false
                        } else if near(a, c) || near(a, d) {
                            true
                        } else {
                            return Err(not_joined(e, next));
                        }
                    }
                    None => false,
                },
            };
            chain.push(crate::profile::segment(solved, e, reversed, key(e))?);
        }
        return Ok(vec![(x.path[0].clone(), frame, chain)]);
    }
    x.loops
        .iter()
        .map(|e| {
            let at_loops = |err: Error| err.with("pointer", "/loops").with("feature", id);
            let (valid, _) =
                crate::profile::profile(&part.id, &x.sketch, solved, std::slice::from_ref(e))
                    .map_err(at_loops)?;
            let lump = valid.lumps().first().ok_or_else(|| {
                at_loops(
                    Error::new(
                        Code::ProfileInvalid,
                        format!("form {id}: {e} is on no closed loop"),
                    )
                    .with("entities", [e.clone()]),
                )
            })?;
            Ok((e.clone(), frame, lump.outer.segments.clone()))
        })
        .collect()
}

/// The inner radius `x`'s bends take: its own, else its solid's
/// founder's, else the thickness.
pub(crate) fn radius(part: &Part, x: &Form, t: f64) -> f64 {
    x.radius
        .as_ref()
        .map(|r| r.meters())
        .or_else(|| crate::sheet_metal::founder(part, &x.target).map(|b| b.radius.meters()))
        .unwrap_or(t)
}

/// The indices of `chain`'s segments that `x.open_along` names (ryucad
/// 45.A), by their entity keys.
fn open_of(part: &Part, x: &Form, chain: &[ryukei::sweep::Segment]) -> Vec<usize> {
    let keys: Vec<u128> = x
        .open_along
        .iter()
        .map(|e| crate::profile::entity_key(&part.id, &x.sketch, e))
        .collect();
    chain
        .iter()
        .enumerate()
        .filter(|(_, g)| keys.contains(&g.key.0))
        .map(|(i, _)| i)
        .collect()
}

/// Refuses an `open_along` entity on none of `x`'s loops (ryucad 45.A).
fn check_open_along(
    part: &Part,
    id: &Id,
    x: &Form,
    at: &[(Id, Frame, Vec<ryukei::sweep::Segment>)],
) -> Result<()> {
    for (i, e) in x.open_along.iter().enumerate() {
        let k = crate::profile::entity_key(&part.id, &x.sketch, e);
        if !at.iter().any(|(_, _, c)| c.iter().any(|g| g.key.0 == k)) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("form {id}: {e} is on none of its loops"),
            )
            .with("pointer", format!("/open_along/{i}"))
            .with("feature", id)
            .with("entities", [e.clone()]));
        }
    }
    Ok(())
}

/// The seed's place a site of `x` was made from (its origin's
/// `form_at`) as the kernel's spec, at the sketch.
pub(crate) fn home_spec(
    part: &Part,
    b: &Built,
    site: &ryukei::sheet_metal::Form,
    x: &Form,
    before: &dyn Results,
    t: f64,
) -> Option<FormSpec> {
    let o = site
        .faces
        .first()
        .and_then(|n| b.origins.get(&n.to_string()))?;
    let (_, o) = form_origin(o)?;
    let owner = owner_of(o)?;
    let at = Id::parse(o.get("form_at")?.as_str()?, "entity").ok()?;
    let (_, frame, chain) = places(part, &owner, x, before)
        .ok()?
        .into_iter()
        .find(|(p, _, _)| *p == at)?;
    let open = open_of(part, x, &chain);
    Some(FormSpec {
        key: site.name,
        frame,
        up: !x.down,
        shape: shape(x),
        radius: radius(part, x, t),
        chain,
        open,
    })
}

/// A polyline along a chain of plane segments, 64 steps a turn.
fn sample_chain(chain: &[ryukei::sweep::Segment]) -> Vec<ryukei::geom::Point2> {
    let mut out = Vec::new();
    for s in chain {
        let n = match &s.curve {
            ryukei::geom::Curve2::Line2(_) => 1,
            _ => ((s.t1 - s.t0).abs() / (core::f64::consts::TAU / 64.0))
                .ceil()
                .max(1.0) as usize,
        };
        let from = if out.is_empty() { 0 } else { 1 };
        for i in from..=n {
            out.push(s.curve.point(s.t0 + (s.t1 - s.t0) * i as f64 / n as f64));
        }
    }
    out
}

/// The point half way along a chain of lines and arcs, by length, exactly
/// (a line's parameter is its length, an arc's its angle).
fn chain_middle(chain: &[ryukei::sweep::Segment]) -> Option<ryukei::geom::Point2> {
    use ryukei::geom::Curve2;
    let speed = |s: &ryukei::sweep::Segment| match &s.curve {
        Curve2::Circle2(c) => Some(c.radius()),
        Curve2::Line2(_) => Some(1.0),
        _ => None,
    };
    let mut lens = Vec::with_capacity(chain.len());
    for s in chain {
        lens.push(speed(s)? * (s.t1 - s.t0).abs());
    }
    let mut left = 0.5 * lens.iter().sum::<f64>();
    for (s, l) in chain.iter().zip(&lens) {
        if *l >= left {
            let u = if *l > 0.0 { left / l } else { 0.0 };
            return Some(s.curve.point(s.t0 + (s.t1 - s.t0) * u));
        }
        left -= l;
    }
    chain.last().map(|s| s.curve.point(s.t1))
}

/// A path or region form's mark (ryucad 42.D): its outline and a bead's
/// path, from its seed's place carried by [`motion_of`] to the flat; its
/// note at a bead's path's middle (by length) or the outline's box centre;
/// a flanged cut-out's pilot as a flat cut.
#[allow(clippy::too_many_arguments)]
fn path_mark(
    part: &Part,
    f: &crate::sheet_metal::flat::FlatOf,
    before: &dyn Results,
    site: &ryukei::sheet_metal::Form,
    x: &Form,
    shape: FormShape,
    r: f64,
    t: f64,
) -> Option<(&'static str, &'static str, ryuformats::dxf::FormMark)> {
    use ryukei::geom::Point2;
    let p = &f.pattern;
    let n = p.frame.z().get();
    let flat = |q: ryukei::geom::Point3| {
        let l = p.frame.to_local(q);
        Point2::new(l.x, l.y)
    };
    let home = home_spec(part, &f.body, site, x, before, t)?;
    let fit = motion_of(&f.body.body, &site.faces, &site.open, &home, n, t)?;
    // Standing towards the flat's viewer: the side's normal carried.
    let o = home.frame.origin();
    let up_dir = fit.apply(o + home.frame.z().get() * 1e-3) - fit.apply(o);
    let stands = (up_dir.dot(n) > 0.0) == !x.down;
    let direction = if stands { "UP" } else { "DOWN" };
    let (outline, open) = ryukei::sheet_metal::form_footprint(&home, t).ok()?;
    let outline: Vec<Point2> = outline.into_iter().map(|q| flat(fit.apply(q))).collect();
    let world = |q: Point2| fit.apply(home.frame.to_world(q.x, q.y, 0.0));
    let mm = mm3;
    let (name, note, path, cuts) = match shape {
        FormShape::Bead {
            width,
            depth,
            profile,
            ..
        } => {
            let path: Vec<Point2> = sample_chain(&home.chain)
                .into_iter()
                .map(|q| flat(world(q)))
                .collect();
            let kind = match profile {
                ryukei::sheet_metal::BeadProfile::Round => "R",
                ryukei::sheet_metal::BeadProfile::Flat => "F",
            };
            (
                "bead",
                format!("BEAD {}×{} {kind} {direction}", mm(width), mm(depth)),
                path,
                Vec::new(),
            )
        }
        FormShape::Offset { height, .. } => (
            "offset",
            format!("OFFSET {} {direction}", mm(height)),
            Vec::new(),
            Vec::new(),
        ),
        FormShape::FlangedCutout { height } => {
            let cuts =
                match pilot(part, x, t, r).and_then(|k| ryukei::sheet_metal::form_loop(&home, k)) {
                    Some(l) => vec![l.into_iter().map(|q| flat(fit.apply(q))).collect()],
                    None => Vec::new(),
                };
            (
                "flanged_cutout",
                format!("FLANGED CUT-OUT {} {direction}", mm(height)),
                Vec::new(),
                cuts,
            )
        }
        _ => return None,
    };
    let centre = if let (true, Some(q)) = (path.len() >= 2, chain_middle(&home.chain)) {
        // The path's middle, by length.
        flat(world(q))
    } else {
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for q in &outline {
            lo = [lo[0].min(q.x), lo[1].min(q.y)];
            hi = [hi[0].max(q.x), hi[1].max(q.y)];
        }
        Point2::new(0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]))
    };
    Some((
        name,
        if stands { "up" } else { "down" },
        ryuformats::dxf::FormMark {
            note,
            centre,
            outline,
            lances: Vec::new(),
            cuts,
            path,
            open,
        },
    ))
}

/// The developed length of a form's quarter-turn bend (an extruded
/// hole's collar): its solid's founder's allowance, or a K-factor of 0.5
/// without a founder (or where its deduction doesn't apply).
pub(crate) fn collar_allowance(part: &Part, x: &Form, t: f64, r: f64) -> f64 {
    let quarter = core::f64::consts::FRAC_PI_2;
    crate::sheet_metal::founder(part, &x.target)
        .and_then(|b| crate::sheet_metal::allowance::developed(&b.allowance, r, t, quarter).ok())
        .unwrap_or(quarter * (r + 0.5 * t))
}

/// An extruded hole's pilot radius in the blank (`None` for any other
/// shape), in sheet `t` thick with bends of inner radius `r`.
pub(crate) fn pilot(part: &Part, x: &Form, t: f64, r: f64) -> Option<f64> {
    // An extruded hole's pilot radius; a flanged cut-out's offset of its
    // loop (a hole of no diameter's), negative inward (ryucad 42.D).
    let (diameter, height) = match shape(x) {
        FormShape::ExtrudedHole { diameter, height } => (diameter, height),
        FormShape::FlangedCutout { height } => (0.0, height),
        _ => return None,
    };
    Some(ryukei::sheet_metal::pilot_radius(
        diameter,
        height,
        !x.down,
        t,
        r,
        collar_allowance(part, x, t, r),
    ))
}

/// Refuses, as the kernel names a size out of range, an extruded hole
/// whose pilot closes up (design 1320: `BadSize { Height }`).
fn pilot_opens(
    part: &Part,
    x: &Form,
    t: f64,
    r: f64,
    spec: &FormSpec,
) -> std::result::Result<(), ryukei::Error> {
    let key = spec.key;
    match pilot(part, x, t, r) {
        // A flanged cut-out's pilot is its loop moved by the offset: it
        // closes where the loop can't be moved so far (ryucad 42.D).
        Some(k) if matches!(spec.shape, FormShape::FlangedCutout { .. }) => {
            match ryukei::sheet_metal::form_loop(spec, k) {
                Some(_) => Ok(()),
                None => Err(ryukei::SheetMetalError::BadFormSize {
                    what: ryukei::FormSize::Height,
                    form: key,
                }
                .into()),
            }
        }
        Some(p) if p <= ryukei::tol::LINEAR_RESOLUTION => {
            Err(ryukei::SheetMetalError::BadFormSize {
                what: ryukei::FormSize::Height,
                form: key,
            }
            .into())
        }
        _ => Ok(()),
    }
}

/// A form: its places pressed into its target in one kernel call under
/// the feature's key. The request's cancel is checked before and after.
pub(crate) fn build(
    part: &Part,
    solids: &Solids,
    id: &Id,
    x: &Form,
    before: &dyn Results,
    run: &Run,
) -> Result<Made> {
    let target = crate::rebuild::target(part, solids, id, &x.target, before)?;
    let refuse = |e| crate::sheet_metal::refusal(&part.id, id, "form", (&x.target, target), e);
    let in_force = sites(target);
    let model =
        ryukei::sheet_metal::recognize_with(&target.body, &SheetOptions::default(), &in_force)
            .map_err(refuse)?;
    let (shape, radius) = (shape(x), radius(part, x, model.thickness));
    let at = places(part, id, x, before)?;
    check_open_along(part, id, x, &at)?;
    let specs: Vec<FormSpec> = at
        .iter()
        .map(|(p, frame, chain)| FormSpec {
            key: place_key(&part.id, id, p),
            frame: *frame,
            up: !x.down,
            shape,
            radius,
            chain: chain.clone(),
            open: open_of(part, x, chain),
        })
        .collect();
    for spec in &specs {
        pilot_opens(part, x, model.thickness, radius, spec).map_err(refuse)?;
    }
    run.job.check()?;
    let key = crate::rebuild::op_key(&part.id, id);
    let made = ryukei::sheet_metal::form(
        key,
        &target.body,
        &specs,
        &SheetOptions::default(),
        &in_force,
    )
    .map_err(|e| {
        let hint = open_hint(part, x, &target.body, &specs, &in_force, &e)
            .or_else(|| cut_hint(part, id, target, &e));
        let err = crate::sheet_metal::refusal(&part.id, id, "form", (&x.target, target), e);
        match hint {
            Some(h) => err.with("hint", h),
            None => err,
        }
    })?;
    run.job.check()?;
    let labels: BTreeMap<Name, Value> = at
        .iter()
        .map(|(p, _, _)| {
            (
                place_key(&part.id, id, p),
                json!({"feature": id, "form_at": p}),
            )
        })
        .collect();
    let open = open_labels(&made, &specs, &labels);
    let origins = origins(id, target, &labels, &open, &made);
    let built = crate::rebuild::finish(id, "form", made, origins)?;
    let warnings = at
        .iter()
        .zip(&specs)
        .flat_map(|((p, _, _), s)| led_out(&part.id, id, json!(p), s, model.thickness))
        .collect();
    Ok(Made {
        warnings,
        ..Made::new(vec![(x.target.clone(), Arc::new(built))])
    })
}

/// The `bead_end_led_out` warnings (ryucad 52.F, #1715) of a bead placed
/// at `place`: one for each square or ramp end after an arc, which the
/// kernel runs straight on along the arc's tangent (a sheet's thickness
/// `t`, and a ramp's back besides), so the bead reaches past the drawn
/// path there. None for any other end or form. A pattern's instance's
/// warning names its seed and instance besides.
fn led_out(part: &Id, id: &Id, place: Value, s: &FormSpec, t: f64) -> Vec<Value> {
    let leads = ryukei::sheet_metal::bead_lead_outs(s, t);
    ["start", "end"]
        .into_iter()
        .zip(leads)
        .filter_map(|(end, l)| {
            let l = l?;
            Some(json!({
                "code": Code::BeadEndLedOut,
                "part": part,
                "feature": id,
                "form": place,
                "end": end,
                "length_m": l,
                "message": format!(
                    "{id}: the bead's square or ramp end at its path's {end} follows an arc, so the path runs on straight along the arc's tangent before it; end the path in a line to keep the bead within it"
                ),
            }))
        })
        .collect()
}

/// For a `form_off_flange` refusal of one of `specs`: the flag that opens
/// what lies on a wall (ryucad 45.A), `--ends open,round` for a bead's
/// closed end on a wall square to its path, `--open-along s1` for an
/// offset's line along one. An offset's loop with a sharp corner beside a
/// line on a wall (`path_not_g1`) gets the `--open-along` hint too: a
/// strip drawn along the edge has square corners there, which the
/// ramp couldn't turn but an open stretch doesn't need to.
fn open_hint(
    part: &Part,
    x: &Form,
    body: &ryukei::topo::Body,
    specs: &[FormSpec],
    in_force: &[ryukei::sheet_metal::Form],
    e: &ryukei::Error,
) -> Option<String> {
    let s = match e {
        ryukei::Error::InvalidSheetMetal(ryukei::SheetMetalError::FormOffFlange {
            form, ..
        }) => specs.iter().find(|s| s.key == *form)?,
        ryukei::Error::InvalidSweep(ryukei::SweepError::PathNotG1 { .. })
            if matches!(x.shape, crate::doc::form::Shape::Offset { .. }) && specs.len() == 1 =>
        {
            &specs[0]
        }
        _ => return None,
    };
    let could =
        ryukei::sheet_metal::could_open(body, s, &SheetOptions::default(), in_force).ok()?;
    if let crate::doc::form::Shape::Bead { ends, .. } = &x.shape {
        if could.ends == [false, false] {
            return None;
        }
        let kind = |k: usize| {
            if could.ends[k] {
                "open"
            } else {
                ends[k].as_str()
            }
        };
        return Some(format!(
            "the path's end lies on the flange's edge: run the bead out through it with --ends {},{}",
            kind(0),
            kind(1)
        ));
    }
    let names: Vec<String> = could
        .stretches
        .iter()
        .filter_map(|&i| {
            let k = s.chain.get(i)?.key.0;
            x.loops
                .iter()
                .chain(&x.open_along)
                .find(|e| crate::profile::entity_key(&part.id, &x.sketch, e) == k)
                .map(|e| e.to_string())
                .or_else(|| entity_named(part, x, k))
        })
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "the loop runs along the flange's edge: leave its ramp off there with --open-along {}",
            names.join(",")
        )
    })
}

/// For a `form_off_flange` refusal by a wall a feature cut (#2639): that
/// feature, and the order that may let both stand.
fn cut_hint(part: &Part, id: &Id, target: &Built, e: &ryukei::Error) -> Option<String> {
    let ryukei::Error::InvalidSheetMetal(ryukei::SheetMetalError::FormOffFlange { face, .. }) = e
    else {
        return None;
    };
    let origin = target.origins.get(&face.to_string())?;
    let by = Id::parse(origin["feature"].as_str()?, "feature").ok()?;
    let Some(Ok(f)) = part.features.get(&by) else {
        return None;
    };
    let (Operation::Cut, _) = crate::rebuild::operation(f) else {
        return None;
    };
    Some(format!(
        "the footprint reaches what `{by}` cuts: a hole keeps its shape only wholly under an offset's flat plate; elsewhere, move the form or the hole, or put `{by}` after `{id}`, where it can cut through the form's flat floor"
    ))
}

/// The entity of `x`'s sketch whose segment key is `k`: a loop's other
/// entities aren't listed in the file.
fn entity_named(part: &Part, x: &Form, k: u128) -> Option<String> {
    let Some(Ok(Feature::Sketch(sk))) = part.features.get(&x.sketch) else {
        return None;
    };
    sk.entities
        .keys()
        .find(|e| crate::profile::entity_key(&part.id, &x.sketch, e) == k)
        .map(|e| e.to_string())
}

/// A form's origins: what each place's piece or cut `Placed` is that
/// place's label with `part: form | cut`, carried through splits; an open
/// face (ryucad 45.A) is its place's label with `part: open_end`; a name
/// the target had keeps its origin; anything else is the feature's.
pub(crate) fn origins(
    id: &Id,
    target: &Built,
    labels: &BTreeMap<Name, Value>,
    open: &BTreeMap<Name, Vec<Value>>,
    made: &(ryukei::topo::Body, ryukei::name::Journal),
) -> Origins {
    let mut tools: BTreeMap<u128, (Value, &'static str)> = BTreeMap::new();
    for (k, label) in labels {
        tools.insert(k.to_u128(), (label.clone(), "form"));
        tools.insert(ryukei::sheet_metal::cut_key(*k), (label.clone(), "cut"));
    }
    let mut from: BTreeMap<Name, Value> = BTreeMap::new();
    for e in made.1.events() {
        match e {
            Event::Placed { tool, to, .. } => {
                if let Some((label, part)) = tools.get(&tool.0) {
                    let mut o = label.clone();
                    o["part"] = json!(part);
                    from.insert(*to, o);
                }
            }
            Event::Split { parent, children } => {
                if let Some(o) = from.get(parent).cloned() {
                    for c in children {
                        from.insert(*c, o.clone());
                    }
                }
            }
            _ => {}
        }
    }
    // A form's open face (ryucad 45.A): its place's label with `part:
    // open_end`, not the bare `{feature}` a face of mixed parents gets.
    // Forms open on one wall share its face: the first place's label,
    // the others' keys in `also`, with those of the target's open faces
    // the operation split or merged into it.
    let mut carried: BTreeMap<Name, Vec<Value>> = BTreeMap::new();
    for f in target.body.faces() {
        let n = target.body.face(f).expect("a face").name;
        if let Some(o) = target.origins.get(&n.to_string())
            && o["part"] == "open_end"
            && form_origin(o).is_some()
        {
            carried.insert(n, vec![(*o).clone()]);
        }
    }
    for e in made.1.events() {
        match e {
            Event::Split { parent, children } => {
                if let Some(v) = carried.get(parent).cloned() {
                    for c in children {
                        carried.entry(*c).or_default().extend(v.iter().cloned());
                    }
                }
            }
            Event::Merged { parents, child } => {
                let v: Vec<Value> = parents
                    .iter()
                    .filter_map(|p| carried.get(p))
                    .flatten()
                    .cloned()
                    .collect();
                if !v.is_empty() {
                    carried.entry(*child).or_default().extend(v);
                }
            }
            _ => {}
        }
    }
    let keys = |o: &Value| -> Vec<String> {
        let mut k: Vec<String> = form_origin(o).map(|(k, _)| k).into_iter().collect();
        if let Some(Value::Array(more)) = o.get("also") {
            k.extend(more.iter().filter_map(|x| x.as_str().map(str::to_owned)));
        }
        k
    };
    let shared: std::collections::BTreeSet<Name> =
        open.keys().chain(carried.keys()).copied().collect();
    for n in shared {
        let mine = open.get(&n).map(Vec::as_slice).unwrap_or_default();
        let before = carried.get(&n).map(Vec::as_slice).unwrap_or_default();
        let mut o = match (mine.first(), before) {
            (Some(label), _) => {
                let mut o = label.clone();
                o["part"] = json!("open_end");
                o
            }
            // Only an earlier feature's: its origin as it was, unless
            // the operation merged several into it.
            (None, [one]) => {
                from.insert(n, one.clone());
                continue;
            }
            (None, [first, ..]) => {
                let mut o = first.clone();
                if let Some(m) = o.as_object_mut() {
                    m.remove("also");
                }
                o
            }
            (None, []) => continue,
        };
        let own = form_origin(&o).map(|(k, _)| k).unwrap_or_default();
        let mut also: Vec<String> = mine
            .iter()
            .map(form_ref_key)
            .chain(before.iter().flat_map(keys))
            .filter(|k| *k != own)
            .collect();
        also.sort();
        also.dedup();
        if !also.is_empty() {
            o["also"] = json!(also);
        }
        from.insert(n, o);
    }
    crate::rebuild::names(&made.0)
        .into_iter()
        .map(|n| {
            let o = from
                .get(&n)
                .cloned()
                .or_else(|| target.origins.get(&n.to_string()).map(|o| (*o).clone()))
                .unwrap_or_else(|| json!({"feature": id}));
            (n.to_string(), o)
        })
        .collect()
}

/// Each open face `made` holds, with the labels of the forms open on it
/// (ryucad 45.A), in `specs`' order: forms open on one wall share it.
fn open_labels(
    made: &(ryukei::topo::Body, ryukei::name::Journal),
    specs: &[FormSpec],
    labels: &BTreeMap<Name, Value>,
) -> BTreeMap<Name, Vec<Value>> {
    let mut out: BTreeMap<Name, Vec<Value>> = BTreeMap::new();
    for f in ryukei::sheet_metal::forms_made(&made.0, &made.1, specs) {
        let Some(label) = labels.get(&f.name) else {
            continue;
        };
        for n in f.open {
            out.entry(n).or_default().push(label.clone());
        }
    }
    out
}

/// A form place's reference key from an origin: `<feature>/<point>`, or
/// a pattern's `<pattern>/<seed>/<point>/<instance>`.
pub(crate) fn form_ref_key(o: &Value) -> String {
    let s = |k: &str| {
        o.get(k).map(|v| match v {
            Value::String(x) => x.clone(),
            Value::Array(a) => a
                .iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(","),
            other => other.to_string(),
        })
    };
    let (feature, at) = (
        s("feature").unwrap_or_default(),
        s("form_at").unwrap_or_default(),
    );
    match (s("seed"), s("instance")) {
        (Some(seed), Some(i)) => format!("{feature}/{seed}/{at}/{i}"),
        _ => format!("{feature}/{at}"),
    }
}

/// A form piece's face's origin: its reference key and the origin that
/// names its form. A mirror's copy (`{feature: m, mirror_of, form}`)
/// carries the source face's origin in `form`, and its key is the
/// source's under the mirror (`m/<key>`), as far as a chain of mirrors
/// goes.
pub(crate) fn form_origin(o: &Value) -> Option<(String, &Value)> {
    if let Some(inner) = o.get("form") {
        let (k, at) = form_origin(inner)?;
        return Some((format!("{}/{k}", o.get("feature")?.as_str()?), at));
    }
    (o.get("form_at").is_some() && matches!(o["part"].as_str(), Some("form" | "open_end")))
        .then(|| (form_ref_key(o), o))
}

/// The forms `b` holds, each with its reference key (see
/// [`form_ref_key`], under a mirror for a mirror's copy): its piece's
/// faces grouped by the place their origins name, as the kernel's
/// `Form`, named by a hash of the key; its open faces (origin part
/// open_end, ryucad 45.A) as the Form's open, a face shared by forms
/// open on one wall in each of theirs (its origin's `also`).
pub fn site_refs(b: &Built) -> Vec<(String, ryukei::sheet_metal::Form)> {
    let mut by: BTreeMap<String, (Vec<Name>, Vec<Name>)> = BTreeMap::new();
    for f in b.body.faces() {
        let n = b.body.face(f).expect("a face").name;
        let Some(o) = b.origins.get(&n.to_string()) else {
            continue;
        };
        let Some((key, at)) = form_origin(o) else {
            continue;
        };
        if at["part"] == "open_end" {
            // The other forms open on this face, under the same mirrors.
            let own = form_ref_key(at);
            let under = &key[..key.len() - own.len()];
            if let Some(Value::Array(also)) = at.get("also") {
                for k in also.iter().filter_map(Value::as_str) {
                    by.entry(format!("{under}{k}")).or_default().1.push(n);
                }
            }
            by.entry(key).or_default().1.push(n);
        } else {
            by.entry(key).or_default().0.push(n);
        }
    }
    by.into_iter()
        .filter(|(_, (faces, _))| !faces.is_empty())
        .map(|(k, (mut faces, mut open))| {
            faces.sort();
            open.sort();
            let name = Name::from_u128(OpKey::from_bytes(format!("ryucad.form\0{k}").as_bytes()).0);
            (k, ryukei::sheet_metal::Form { name, faces, open })
        })
        .collect()
}

/// How far a louvre's cheeks and cut reach ahead of its centre, across,
/// as the kernel builds them: its incline's tip and the tip's thickness,
/// and the kerf.
pub(crate) fn louvre_end(width: f64, height: f64, kerf: f64, t: f64) -> f64 {
    let (sn, _) = ryukei::math::sin_cos(ryukei::math::atan2(height, width));
    0.5 * width + t * sn + kerf
}

/// The form file that made a site (a pattern instance's seed, or the
/// mirror's source's), from its first face's origin.
pub(crate) fn file_of<'p>(
    part: &'p Part,
    b: &Built,
    site: &ryukei::sheet_metal::Form,
) -> Option<&'p Form> {
    let o = site
        .faces
        .first()
        .and_then(|n| b.origins.get(&n.to_string()))?;
    let (_, o) = form_origin(o)?;
    match part.features.get(&owner_of(o)?) {
        Some(Ok(Feature::Form(x))) => Some(x),
        _ => None,
    }
}

/// The form feature an origin names: a pattern instance's seed, else its
/// feature.
pub(crate) fn owner_of(o: &Value) -> Option<Id> {
    let s = o
        .get("seed")
        .or_else(|| o.get("feature"))
        .and_then(Value::as_str)?;
    Id::parse(s, "feature").ok()
}

/// How many places of form feature `feature` `b` holds: its own, its
/// patterns' instances of it, and mirrors' copies.
pub(crate) fn count_of(b: &Built, feature: &Id) -> usize {
    site_refs(b)
        .iter()
        .filter(|(_, site)| {
            site.faces
                .first()
                .and_then(|n| b.origins.get(&n.to_string()))
                .and_then(|o| form_origin(o))
                .and_then(|(_, o)| owner_of(o))
                .as_ref()
                == Some(feature)
        })
        .count()
}

/// The forms `b` holds, as the kernel takes them.
pub fn sites(b: &Built) -> Vec<ryukei::sheet_metal::Form> {
    site_refs(b).into_iter().map(|(_, f)| f).collect()
}

/// A pattern of forms: every instance of every seed's places, each its
/// seed's frame carried by the instance's motion, pressed in one kernel
/// call under the pattern's key. An instance the kernel refuses as off
/// its flange or meeting another form is skipped with a
/// `feature_no_effect` warning, as a hole instance off its targets is;
/// with every instance skipped, `operation_no_effect`.
pub(crate) fn build_pattern(
    part: &Part,
    solids: &Solids,
    id: &Id,
    p: &crate::doc::pattern::Pattern,
    before: &dyn Results,
    run: &Run,
) -> Result<Made> {
    use crate::pattern::Motion;
    let Some(target_id) = p.targets.first() else {
        return Err(
            Error::new(Code::InvalidParam, format!("pattern {id} has no target"))
                .with("feature", id),
        );
    };
    let target = crate::rebuild::target(part, solids, id, target_id, before)?;
    let in_force = sites(target);
    let model =
        ryukei::sheet_metal::recognize_with(&target.body, &SheetOptions::default(), &in_force)
            .map_err(|e| {
                crate::sheet_metal::refusal(&part.id, id, "pattern", (target_id, target), e)
            })?;
    let motions = crate::pattern::motions(part, id, p, before)?;
    // Each instance's spec and label, by its key.
    let mut specs: Vec<(FormSpec, Value)> = Vec::new();
    for seed in &p.features {
        let Some(Ok(Feature::Form(x))) = part.features.get(seed) else {
            continue;
        };
        let (shape, radius) = (shape(x), radius(part, x, model.thickness));
        for (pt, frame, chain) in places(part, seed, x, before)? {
            for (instance, m) in &motions {
                let Motion::Rigid(m) = m else {
                    continue;
                };
                let moved = Frame::new(
                    m.apply_point(frame.origin()),
                    m.apply_vector(frame.z().get()),
                    m.apply_vector(frame.x().get()),
                )
                .map_err(|e| Error::new(Code::InvalidParam, format!("pattern {id}: {e}")))?;
                let key = Name::from_u128(
                    crate::pattern::instance_key(&part.id, id, seed, Some(&pt), *instance).0,
                );
                let label = json!({"feature": id, "seed": seed, "form_at": pt,
                                   "instance": crate::rebuild::instance_json(p, *instance)});
                specs.push((
                    FormSpec {
                        key,
                        frame: moved,
                        up: !x.down,
                        shape,
                        radius,
                        chain: chain.clone(),
                        open: open_of(part, x, &chain),
                    },
                    label,
                ));
            }
        }
    }
    let key = crate::rebuild::op_key(&part.id, id);
    let mut warnings = Vec::new();
    loop {
        if specs.is_empty() {
            return Err(Error::new(
                Code::OperationNoEffect,
                format!("pattern {id}: every instance was skipped"),
            )
            .with("feature", id));
        }
        run.job.check()?;
        let kernel: Vec<FormSpec> = specs.iter().map(|(s, _)| s.clone()).collect();
        match ryukei::sheet_metal::form(
            key,
            &target.body,
            &kernel,
            &SheetOptions::default(),
            &in_force,
        ) {
            Ok(made) => {
                run.job.check()?;
                let labels: BTreeMap<Name, Value> =
                    specs.iter().map(|(s, l)| (s.key, l.clone())).collect();
                let open = open_labels(&made, &kernel, &labels);
                let origins = origins(id, target, &labels, &open, &made);
                let built = crate::rebuild::finish(id, "pattern", made, origins)?;
                for (s, label) in &specs {
                    for mut w in led_out(&part.id, id, label["form_at"].clone(), s, model.thickness)
                    {
                        w["seed"] = label["seed"].clone();
                        w["instance"] = label["instance"].clone();
                        warnings.push(w);
                    }
                }
                return Ok(Made {
                    warnings,
                    ..Made::new(vec![(target_id.clone(), Arc::new(built))])
                });
            }
            Err(ryukei::Error::InvalidSheetMetal(
                ref e @ (ryukei::SheetMetalError::FormOffFlange { form, .. }
                | ryukei::SheetMetalError::FormsMeet { forms: [_, form] }),
            )) if specs.iter().any(|(s, _)| s.key == form) => {
                let i = specs
                    .iter()
                    .position(|(s, _)| s.key == form)
                    .expect("found");
                let (_, label) = specs.remove(i);
                let err = Error::new(
                    Code::FeatureNoEffect,
                    format!("pattern {id}: an instance's form can't be pressed ({e})"),
                )
                .with("feature", id)
                .with("seed", label["seed"].clone())
                .with("instance", label["instance"].clone())
                .with("point", label["form_at"].clone());
                warnings.push(crate::rebuild::no_effect_warning(&part.id, &err));
            }
            Err(e) => {
                return Err(crate::sheet_metal::refusal(
                    &part.id,
                    id,
                    "pattern",
                    (target_id, target),
                    e,
                ));
            }
        }
    }
}

/// Where a form is now, from its own faces (`faces`, its piece's):
/// a dimple by the axis its cone and tori share, a bridge by the box of
/// its vertices across its bends' axes (its width) and along its length.
/// The frame's origin is its centre on `side`, its `z` the side's normal,
/// its `x` the form's length (a dimple's, the side's own `x`); the flag
/// is whether the form stands out along the side's normal. `None` if its
/// faces no longer show it (a cut took them).
///
/// A louvre's or one-sided bridge's frame has its `y` towards its lanced
/// side, whichever side its file says (ryucad 42.C): a louvre's bends run
/// along its length, its centre [`louvre_end`] back from its cheeks'
/// walls on its tip's side; a one-sided bridge's bends span its strip
/// alone, its cheek a thickness past them on its closed side.
pub(crate) fn frame_of(
    b: &ryukei::topo::Body,
    faces: &[Name],
    side: &ryukei::geom::Plane,
    shape: &FormShape,
    t: f64,
) -> Option<(Frame, bool)> {
    use ryukei::geom::{Point3, Surface};
    let n = side.frame().z().get();
    let o = side.frame().origin();
    let mut axes: Vec<(Point3, Vector3)> = Vec::new();
    let mut points: Vec<Point3> = Vec::new();
    let mut bent: Vec<Vec<Point3>> = Vec::new();
    for f in b.faces() {
        let face = b.face(f)?;
        if !faces.contains(&face.name) {
            continue;
        }
        let s = b.surface(face.surface)?;
        if matches!(
            s,
            Surface::Cone(_) | Surface::Torus(_) | Surface::Cylinder(_)
        ) {
            let fr = s.frame()?;
            axes.push((fr.origin(), fr.z().get()));
        }
        let curved = matches!(
            s,
            Surface::Cone(_) | Surface::Torus(_) | Surface::Cylinder(_)
        );
        let mut own = Vec::new();
        for l in b.face_loops(f) {
            for fin in b.loop_fins(l) {
                if let Some(v) = b.fin_start(fin).and_then(|v| b.vertex(v)) {
                    points.push(v.point);
                    own.push(v.point);
                }
            }
        }
        if curved {
            bent.push(own);
        }
    }
    let &(p0, d0) = axes.first()?;
    let far = points
        .iter()
        .map(|p| (*p - o).dot(n))
        .fold(0.0f64, |a, d| if d.abs() > a.abs() { d } else { a });
    let round = axes.iter().all(|(_, d)| d.cross(n).length() < 1e-9);
    let on_side = |p: Point3| p - n * (p - o).dot(n);
    let (centre, x) = if round {
        (on_side(p0), side.frame().x().get())
    } else {
        let span_of = |pts: &[Point3], u: Vector3| {
            pts.iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| {
                    let d = (*p - o).dot(u);
                    [lo.min(d), hi.max(d)]
                })
        };
        let mid = |s: [f64; 2]| 0.5 * (s[0] + s[1]);
        match shape {
            FormShape::Louvre {
                width,
                height,
                kerf,
                ..
            } => {
                // Its bends run along its length; across them, its tip
                // (its farthest vertex from the side) is on its open side,
                // where its cheeks' walls stand `louvre_end` from its
                // centre (its lead's ends lie on the cut's walls, so they
                // are no faces of its own).
                let along = d0;
                let across = n.cross(along);
                let height_of = |p: &Point3| ((*p - o).dot(n)).abs();
                let tip = points
                    .iter()
                    .copied()
                    .max_by(|a, b| height_of(a).total_cmp(&height_of(b)))?;
                let axis = (p0 - o).dot(across);
                let open = if (tip - o).dot(across) > axis {
                    1.0
                } else {
                    -1.0
                };
                let s = span_of(&points, across);
                let lanced = if open > 0.0 { s[1] } else { s[0] };
                let c = o
                    + across * (lanced - open * louvre_end(*width, *height, *kerf, t))
                    + along * mid(span_of(&points, along));
                // y = n × x is `across * open`.
                (on_side(c), across.cross(n) * open)
            }
            FormShape::LancedBridge { open: Some(_), .. } => {
                // Across, its bends' near sides span the strip alone (their
                // far sides run on over its cheek): the span every bend
                // face covers is the strip's; its cheek reaches a thickness
                // past it on its closed side.
                let w = d0;
                let l = w.cross(n);
                let strip = bent
                    .iter()
                    .map(|f| span_of(f, w))
                    .fold([f64::NEG_INFINITY, f64::INFINITY], |[lo, hi], s| {
                        [lo.max(s[0]), hi.min(s[1])]
                    });
                let all = span_of(&points, w);
                let open = if all[0] < strip[0] - 0.5 * t {
                    1.0
                } else {
                    -1.0
                };
                let c = o + w * mid(strip) + l * mid(span_of(&points, l));
                (on_side(c), w.cross(n) * open)
            }
            _ => {
                // Along the width (the bends' axes) and the length, the
                // middle of the piece's vertices.
                let w = d0;
                let l = w.cross(n);
                let span = |u: Vector3| span_of(&points, u);
                let (sw, sl) = (span(w), span(l));
                let c = o + w * (0.5 * (sw[0] + sw[1])) + l * (0.5 * (sl[0] + sl[1]));
                (on_side(c), l)
            }
        }
    };
    Some((Frame::new(centre, n, x).ok()?, far > 0.0))
}

/// A path or region form's file placement carried to where its faces are
/// now (ryucad 42.D): a rigid motion, mirrored when `mirror`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fit {
    from: Frame,
    to: Frame,
    mirror: bool,
}

impl Fit {
    pub(crate) fn apply(&self, p: ryukei::geom::Point3) -> ryukei::geom::Point3 {
        let l = self.from.to_local(p);
        let y = if self.mirror { -l.y } else { l.y };
        self.to.to_world(l.x, y, l.z)
    }
}

/// The points a path or region form's faces turn about (in the world, on
/// its spec's side): a bead's path's round or open ends and its arcs'
/// centres, a loop's arcs' centres, each once; and past a square or ramp
/// end, where its level end bends' middles lie on the path's line
/// (ryucad 45.B; `t` the sheet's thickness).
fn turned_about(spec: &FormSpec, t: f64) -> Vec<ryukei::geom::Point3> {
    use ryukei::geom::Curve2;
    let f = spec.frame;
    let mut out: Vec<ryukei::geom::Point3> = Vec::new();
    let mut put = |p: ryukei::geom::Point2| {
        let q = f.to_world(p.x, p.y, 0.0);
        if !out.iter().any(|o| o.distance(q) <= 1e-9) {
            out.push(q);
        }
    };
    if let (FormShape::Bead { .. }, Some(first), Some(last)) =
        (spec.shape, spec.chain.first(), spec.chain.last())
    {
        use ryukei::sheet_metal::BeadEnd;
        let FormShape::Bead { ends, .. } = spec.shape else {
            unreachable!("a bead");
        };
        let axes = ryukei::sheet_metal::bead_end_axes(spec, t).unwrap_or_default();
        let at = [
            (
                first.curve.point(first.t0),
                first.curve.tangent(first.t0),
                -1.0,
            ),
            (last.curve.point(last.t1), last.curve.tangent(last.t1), 1.0),
        ];
        for k in 0..2 {
            let (p, d, sign) = at[k];
            match ends[k] {
                BeadEnd::Round | BeadEnd::Open => put(p),
                _ => {
                    if let Some(d) = d {
                        for c in &axes[k] {
                            put(p + d * (sign * c));
                        }
                    }
                }
            }
        }
    }
    // An offset's open stretches' middles (ryucad 45.A), where its mouths
    // lie on the walls.
    if let FormShape::Offset { .. } = spec.shape {
        for &i in &spec.open {
            if let Some(g) = spec.chain.get(i) {
                let (a, c) = (g.curve.point(g.t0), g.curve.point(g.t1));
                put(ryukei::geom::Point2::new(
                    0.5 * (a.x + c.x),
                    0.5 * (a.y + c.y),
                ));
            }
        }
    }
    for g in &spec.chain {
        if let Curve2::Circle2(c) = &g.curve {
            put(c.frame().origin());
        }
    }
    out
}

/// Where a path or region form's file placement (`spec`: its seed's
/// frame and chain as built at the sketch) is now, fitted to the axes of
/// its faces (`faces`) that turn about the side's normal `n`: a bead's
/// end caps about its path's ends, every arc's sweep about its centre.
/// Candidates pair the spec's first two such points with each ordered
/// pair of axes the same distance apart, both ways up and mirrored or
/// not; the first that carries every one of the spec's points onto an
/// axis within 1e-7 m wins. A loop of one circle has any turn about its
/// centre: the spec's own.
pub(crate) fn motion_of(
    b: &ryukei::topo::Body,
    faces: &[Name],
    open: &[Name],
    spec: &FormSpec,
    n: Vector3,
    t: f64,
) -> Option<Fit> {
    use ryukei::geom::{Point3, Surface};
    let n = n.normalize()?.get();
    let mut lines: Vec<Point3> = Vec::new();
    let vertical = |lines: &[Point3], m: Point3| {
        lines.iter().any(|q| {
            let d = m - *q;
            (d - n * d.dot(n)).length() <= 1e-9
        })
    };
    for f in b.faces() {
        let face = b.face(f)?;
        if !faces.contains(&face.name) {
            continue;
        }
        let s = b.surface(face.surface)?;
        if !matches!(
            s,
            Surface::Cone(_) | Surface::Torus(_) | Surface::Sphere(_) | Surface::Cylinder(_)
        ) {
            continue;
        }
        let fr = s.frame()?;
        let axis = fr.z().get();
        // A level bend (ryucad 45.B): a square or ramp end's, symmetric
        // about the path, so its extent's middle along its axis is on
        // the path's line. A vertical line there.
        if matches!(s, Surface::Cylinder(_)) && axis.dot(n).abs() <= 1e-9 {
            let o = fr.origin();
            let along: Vec<f64> = b
                .face_loops(f)
                .flat_map(|l| b.loop_fins(l).collect::<Vec<_>>())
                .filter_map(|fin| b.vertex(b.fin_start(fin)?).map(|v| (v.point - o).dot(axis)))
                .collect();
            let lo = along.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if lo.is_finite() && hi.is_finite() {
                let m = o + axis * (0.5 * (lo + hi));
                if !vertical(&lines, m) {
                    lines.push(m);
                }
            }
            continue;
        }
        if axis.cross(n).length() > 1e-9 {
            continue;
        }
        let o = fr.origin();
        let off = |p: Point3| {
            let d = p - o;
            (d - n * d.dot(n)).length()
        };
        if !lines.iter().any(|q| off(*q) <= 1e-9) {
            lines.push(o);
        }
    }
    // A form running out through a wall (ryucad 45.A): a vertical line
    // through each mouth's middle too.
    for m in mouths(b, faces, open, n) {
        if !lines.iter().any(|q| {
            let d = m - *q;
            (d - n * d.dot(n)).length() <= 1e-9
        }) {
            lines.push(m);
        }
    }
    let to_line = |p: Point3, o: Point3| {
        let d = p - o;
        (d - n * d.dot(n)).length()
    };
    let want = turned_about(spec, t);
    let e0 = *want.first()?;
    let z = spec.frame.z().get();
    let fits = |fit: &Fit| {
        want.iter()
            .all(|e| lines.iter().any(|o| to_line(fit.apply(*e), *o) <= 1e-7))
    };
    let Some(&e1) = want.iter().find(|e| e.distance(e0) > 1e-6) else {
        // One centre (a circle): the spec's own turn about it.
        let o = *lines.first()?;
        for sigma in [1.0, -1.0] {
            let x = spec.frame.x().get();
            let x = x - n * x.dot(n);
            let fit = Fit {
                from: Frame::new(e0, z, spec.frame.x().get()).ok()?,
                to: Frame::new(o, n * sigma, x).ok()?,
                mirror: false,
            };
            if fits(&fit) {
                return Some(fit);
            }
        }
        return None;
    };
    let from_x = e1 - e0;
    let gap = from_x.length();
    for &f0 in &lines {
        for &f1 in &lines {
            let q1 = f1 - n * (f1 - f0).dot(n);
            let along = q1 - f0;
            if (along.length() - gap).abs() > 1e-7 || along.length() < 1e-9 {
                continue;
            }
            for sigma in [1.0, -1.0] {
                for mirror in [false, true] {
                    let fit = Fit {
                        from: Frame::new(e0, z, from_x).ok()?,
                        to: Frame::new(f0, n * sigma, along).ok()?,
                        mirror,
                    };
                    if fits(&fit) {
                        return Some(fit);
                    }
                }
            }
        }
    }
    None
}

/// The middle of each of a form's mouths (ryucad 45.A): on each open
/// face, each connected run of its edges that border the form's own
/// faces, the middle of the run's vertices across the face (along
/// `n` × the face's normal). A bead's section and an offset's ramps are
/// symmetric about the path, so this is the path's end, or an open
/// stretch's middle.
fn mouths(
    b: &ryukei::topo::Body,
    faces: &[Name],
    open: &[Name],
    n: Vector3,
) -> Vec<ryukei::geom::Point3> {
    use ryukei::geom::Surface;
    use ryukei::topo::{EntityId, FaceId, VertexId};
    let face_of = |x: &Name| match b.by_name(*x) {
        Some(EntityId::Face(f)) => Some(f),
        _ => None,
    };
    let own: std::collections::BTreeSet<FaceId> = faces.iter().filter_map(face_of).collect();
    let mut out = Vec::new();
    for w in open.iter().filter_map(face_of) {
        let Some(Surface::Plane(p)) = b.face(w).and_then(|f| b.surface(f.surface)) else {
            continue;
        };
        let across = n.cross(p.frame().z().get());
        // The mouth's edges, each as its two vertices.
        let mut pairs: Vec<[VertexId; 2]> = Vec::new();
        for l in b.face_loops(w) {
            for fin in b.loop_fins(l) {
                let Some(e) = b.fin(fin).map(|x| x.edge) else {
                    continue;
                };
                let borders = b
                    .edge_fins(e)
                    .filter_map(|g| b.fin(g).and_then(|g| b.loop_(g.loop_)).map(|l| l.face))
                    .any(|f| own.contains(&f));
                let (Some(a), Some(c)) = (b.fin_start(fin), b.fin_end(fin)) else {
                    continue;
                };
                if borders {
                    pairs.push([a, c]);
                }
            }
        }
        // Runs joined by shared vertices.
        let mut group: BTreeMap<VertexId, usize> = BTreeMap::new();
        let mut next = 0;
        for [a, c] in &pairs {
            match (group.get(a).copied(), group.get(c).copied()) {
                (Some(x), Some(y)) if x != y => {
                    for g in group.values_mut() {
                        if *g == y {
                            *g = x;
                        }
                    }
                }
                (Some(x), None) => {
                    group.insert(*c, x);
                }
                (None, Some(y)) => {
                    group.insert(*a, y);
                }
                (None, None) => {
                    group.insert(*a, next);
                    group.insert(*c, next);
                    next += 1;
                }
                _ => {}
            }
        }
        let mut runs: BTreeMap<usize, Vec<ryukei::geom::Point3>> = BTreeMap::new();
        for (v, g) in &group {
            let Some(vx) = b.vertex(*v) else {
                continue;
            };
            runs.entry(*g).or_default().push(vx.point);
        }
        for pts in runs.values() {
            let o = pts[0];
            let (lo, hi) = pts
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
                    let d = (*q - o).dot(across);
                    (lo.min(d), hi.max(d))
                });
            out.push(o + across * (0.5 * (lo + hi)));
        }
    }
    out
}

/// A form's mark in a flat (ryucad 42.B): its reference, shape and
/// direction as seen from the pattern's viewer, and what DXF draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub reference: String,
    pub shape: &'static str,
    pub direction: &'static str,
    pub mark: ryuformats::dxf::FormMark,
    /// A bead's ends when not round at both (ryucad 45.A).
    pub ends: Option<[&'static str; 2]>,
    /// An offset's `open_along` entities (ryucad 45.A).
    pub open_along: Vec<String>,
}

/// `x` (metres) in millimetres to three decimals, trailing zeros dropped.
fn mm3(x: f64) -> String {
    let s = format!("{:.3}", x * 1e3);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// The marks of `f`'s forms, read from its flat body's faces: each form's
/// frame from its faces ([`frame_of`]), its footprint and lances from its
/// file's sizes, in the pattern's frame; by reference.
pub(crate) fn marks(
    part: &Part,
    f: &crate::sheet_metal::flat::FlatOf,
    before: &dyn Results,
) -> Vec<Mark> {
    use ryukei::geom::{Plane, Point2};
    let p = &f.pattern;
    let plane = Plane::new(p.frame);
    let t = p.thickness;
    let flat = |q: ryukei::geom::Point3| {
        let l = p.frame.to_local(q);
        Point2::new(l.x, l.y)
    };
    let mut out = Vec::new();
    for (key, site) in site_refs(&f.body) {
        let Some(x) = file_of(part, &f.body, &site) else {
            continue;
        };
        let (shape, r) = (shape(x), radius(part, x, t));
        if !x.shape.at_points() {
            if let Some((name, direction, mark)) = path_mark(part, f, before, &site, x, shape, r, t)
            {
                out.push(Mark {
                    reference: format!("{}/{key}", part.id),
                    shape: name,
                    direction,
                    mark,
                    ends: match &x.shape {
                        crate::doc::form::Shape::Bead { ends, .. }
                            if *ends != [crate::doc::form::End::Round; 2] =>
                        {
                            Some([ends[0].as_str(), ends[1].as_str()])
                        }
                        _ => None,
                    },
                    open_along: x.open_along.iter().map(|e| e.to_string()).collect(),
                });
            }
            continue;
        }
        let Some((frame, stands)) = frame_of(&f.body.body, &site.faces, &plane, &shape, t) else {
            continue;
        };
        let at = |u: f64, v: f64| flat(frame.origin() + frame.x().get() * u + frame.y().get() * v);
        let direction = if stands { "UP" } else { "DOWN" };
        let circle = |rad: f64| -> Vec<Point2> {
            (0..64)
                .map(|k| {
                    let (sn, cs) = ryukei::math::sin_cos(core::f64::consts::TAU * k as f64 / 64.0);
                    at(rad * cs, rad * sn)
                })
                .collect()
        };
        let (name, mark) = match shape {
            // Handled above.
            FormShape::Bead { .. } | FormShape::Offset { .. } | FormShape::FlangedCutout { .. } => {
                continue;
            }
            FormShape::Dimple {
                diameter,
                depth,
                angle,
                hole,
            } => {
                let turn = 0.5 * (core::f64::consts::PI - angle);
                let rim = 0.5 * diameter + (r + t) * ryukei::math::tan(0.5 * turn) + t;
                let mut note = format!(
                    "DIMPLE ⌀{} ↧{} {}° {direction}",
                    mm3(diameter),
                    mm3(depth),
                    mm3(angle.to_degrees() * 1e-3)
                );
                if let Some(h) = hole {
                    note.push_str(&format!(" ⌀{} HOLE", mm3(h)));
                }
                (
                    "dimple",
                    ryuformats::dxf::FormMark {
                        note,
                        centre: flat(frame.origin()),
                        outline: circle(rim),
                        lances: Vec::new(),
                        cuts: hole.map(|h| vec![circle(0.5 * h)]).unwrap_or_default(),
                        path: Vec::new(),
                        open: Vec::new(),
                    },
                )
            }
            FormShape::Louvre {
                length,
                width,
                height,
                kerf,
                ..
            } => {
                // In its frame, `+y` its lanced side (`frame_of`).
                let lead = (r + t) + t;
                let end = louvre_end(width, height, kerf, t);
                let (hl, lo) = (0.5 * length + t, -(0.5 * width + lead));
                let lance = end - 0.5 * kerf;
                (
                    "louvre",
                    ryuformats::dxf::FormMark {
                        note: format!(
                            "LOUVRE {}×{}×{} {direction}",
                            mm3(length),
                            mm3(width),
                            mm3(height)
                        ),
                        centre: flat(frame.origin()),
                        outline: vec![at(-hl, lo), at(hl, lo), at(hl, end), at(-hl, end)],
                        lances: vec![[at(-0.5 * length, lance), at(0.5 * length, lance)]],
                        cuts: Vec::new(),
                        path: Vec::new(),
                        open: Vec::new(),
                    },
                )
            }
            FormShape::ExtrudedHole { diameter, height } => {
                // As the kernel builds it: the collar, its bend's root, a
                // thickness past it.
                let up = !x.down;
                let collar = 0.5 * diameter + if up { t } else { 0.0 };
                let rim = collar + if up { r } else { r + t } + t;
                let cuts = match pilot(part, x, t, r) {
                    Some(p) if p > 0.0 => vec![circle(p)],
                    _ => Vec::new(),
                };
                (
                    "extruded_hole",
                    ryuformats::dxf::FormMark {
                        note: format!(
                            "EXTRUDED HOLE ⌀{}×{} {direction}",
                            mm3(diameter),
                            mm3(height)
                        ),
                        centre: flat(frame.origin()),
                        outline: circle(rim),
                        lances: Vec::new(),
                        cuts,
                        path: Vec::new(),
                        open: Vec::new(),
                    },
                )
            }
            FormShape::LancedBridge {
                length,
                width,
                height,
                kerf,
                open: Some(_),
                ..
            } => {
                // `+y` its lanced side; a cheek `t` on the other.
                let half = 0.5 * length + (r + t) + t;
                let (lo, hi) = (-(0.5 * width + t), 0.5 * width + kerf);
                let lane = 0.5 * width + 0.5 * kerf;
                (
                    "lanced_bridge",
                    ryuformats::dxf::FormMark {
                        note: format!(
                            "BRIDGE {}×{}×{} {direction}",
                            mm3(length),
                            mm3(width),
                            mm3(height)
                        ),
                        centre: flat(frame.origin()),
                        outline: vec![at(-half, lo), at(half, lo), at(half, hi), at(-half, hi)],
                        lances: vec![[at(-half, lane), at(half, lane)]],
                        cuts: Vec::new(),
                        path: Vec::new(),
                        open: Vec::new(),
                    },
                )
            }
            FormShape::LancedBridge {
                length,
                width,
                height,
                kerf,
                ..
            } => {
                let half = 0.5 * length + (r + t) + t;
                let (hw, lane) = (0.5 * width + kerf, 0.5 * width + 0.5 * kerf);
                (
                    "lanced_bridge",
                    ryuformats::dxf::FormMark {
                        note: format!(
                            "BRIDGE {}×{}×{} {direction}",
                            mm3(length),
                            mm3(width),
                            mm3(height)
                        ),
                        centre: flat(frame.origin()),
                        outline: vec![at(-half, -hw), at(half, -hw), at(half, hw), at(-half, hw)],
                        lances: vec![
                            [at(-half, -lane), at(half, -lane)],
                            [at(-half, lane), at(half, lane)],
                        ],
                        cuts: Vec::new(),
                        path: Vec::new(),
                        open: Vec::new(),
                    },
                )
            }
        };
        out.push(Mark {
            reference: format!("{}/{key}", part.id),
            shape: name,
            direction: if stands { "up" } else { "down" },
            mark,
            ends: None,
            open_along: Vec::new(),
        });
    }
    out
}

/// The least distance between two segments in the plane.
fn seg_seg(a: [ryukei::geom::Point2; 2], b: [ryukei::geom::Point2; 2]) -> f64 {
    use ryukei::geom::Point2;
    let pt_seg = |p: Point2, s: [Point2; 2]| {
        let (dx, dy) = (s[1].x - s[0].x, s[1].y - s[0].y);
        let l2 = dx * dx + dy * dy;
        let t = if l2 == 0.0 {
            0.0
        } else {
            (((p.x - s[0].x) * dx + (p.y - s[0].y) * dy) / l2).clamp(0.0, 1.0)
        };
        p.distance(Point2::new(s[0].x + t * dx, s[0].y + t * dy))
    };
    let cross =
        |o: Point2, p: Point2, q: Point2| (p.x - o.x) * (q.y - o.y) - (p.y - o.y) * (q.x - o.x);
    let (d1, d2) = (cross(b[0], b[1], a[0]), cross(b[0], b[1], a[1]));
    let (d3, d4) = (cross(a[0], a[1], b[0]), cross(a[0], a[1], b[1]));
    if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
        return 0.0;
    }
    pt_seg(a[0], b)
        .min(pt_seg(a[1], b))
        .min(pt_seg(b[0], a))
        .min(pt_seg(b[1], a))
}

/// The least distance between two polylines, `closed` saying whether
/// each closes on itself.
fn poly_poly(a: &[ryukei::geom::Point2], ca: bool, b: &[ryukei::geom::Point2], cb: bool) -> f64 {
    let segs = |p: &[ryukei::geom::Point2], closed: bool| {
        let n = if closed {
            p.len()
        } else {
            p.len().saturating_sub(1)
        };
        (0..n)
            .map(|k| [p[k], p[(k + 1) % p.len()]])
            .collect::<Vec<_>>()
    };
    let (sa, sb) = (segs(a, ca), segs(b, cb));
    sa.iter()
        .flat_map(|x| sb.iter().map(move |y| seg_seg(*x, *y)))
        .fold(f64::INFINITY, f64::min)
}

/// `forms.list` (`ryucad forms`): each form of a part's sheet-metal solid
/// (one solid, as `sheet.get` picks it), its shape, sizes, direction,
/// centre and axis on the folded solid, flange, faces, and its least
/// clearances in the flat to a bend line, the outline, a hole and another
/// form, measured between polylines at the display chord (`chord_mm`).
pub fn request(
    session: &mut crate::session::Session,
    part: &str,
    solid: Option<&str>,
    csv: bool,
    rev: Option<&str>,
) -> Result<Value> {
    use ryukei::geom::Plane;
    let (commit, f) = crate::sheet_metal::flat::of(
        session,
        part,
        solid,
        rev,
        &crate::sheet_metal::flat::Options::default(),
    )?;
    let (_, s) = session.at(rev)?;
    let pid = crate::part::part_id(part)?;
    let p = s.project().part(&pid)?.clone();
    let solids = Solids::of(&p);
    let r = s.rebuilt(&pid)?.clone();
    let (solid, _, built) =
        crate::sheet_metal::report::pick(&p, &r, &solids, Some(f.solid.as_str()))?;
    let refs = site_refs(&built);
    let forms: Vec<ryukei::sheet_metal::Form> = refs.iter().map(|(_, x)| x.clone()).collect();
    let model = ryukei::sheet_metal::recognize_with(&built.body, &SheetOptions::default(), &forms)
        .map_err(|e| crate::sheet_metal::refusal(&pid, &solid, "forms", (&solid, &built), e))?;
    let flange_of: BTreeMap<Name, usize> = model.forms.iter().map(|x| (x.name, x.flange)).collect();
    let pat = &f.pattern;
    let b = pat.bounds;
    let chord = crate::mesh::Quality::preferred()
        .params((b.max() - b.min()).length().max(1e-3))
        .chord;
    let lines = |outer: bool| -> Vec<Vec<ryukei::geom::Point2>> {
        pat.loops
            .iter()
            .filter(|l| l.outer == outer)
            .map(|l| {
                l.segments
                    .iter()
                    .flat_map(|sg| crate::sheet_metal::flat::polyline(sg, chord))
                    .collect()
            })
            .collect()
    };
    let holes = lines(false);
    // Each outline segment as a polyline, with the pattern's edge name.
    let outline_segments: Vec<(Name, Vec<ryukei::geom::Point2>)> = pat
        .loops
        .iter()
        .filter(|l| l.outer)
        .flat_map(|l| {
            l.segments
                .iter()
                .map(|sg| (sg.edge, crate::sheet_metal::flat::polyline(sg, chord)))
        })
        .collect();
    // The flat's own forms: its open faces carry the flat's names, which
    // the pattern's segments across a form's mouth name (ryucad 45.A).
    let flat_refs = site_refs(&f.body);
    let least =
        |of: &[ryukei::geom::Point2], others: &[Vec<ryukei::geom::Point2>], closed: bool| {
            let d = others
                .iter()
                .map(|o| poly_poly(of, true, o, closed))
                .fold(f64::INFINITY, f64::min);
            d.is_finite().then_some(d * 1e3)
        };
    let mut rows = Vec::new();
    for m in &f.marks {
        let Some((key, site)) = refs
            .iter()
            .find(|(k, _)| format!("{pid}/{k}") == m.reference)
        else {
            continue;
        };
        let Some(&fl) = flange_of.get(&site.name) else {
            continue;
        };
        let flange = &model.flanges[fl];
        let side = Plane::new(*flange.sides[0].plane.frame());
        let framed = file_of(&p, &built, site).and_then(|x| {
            let t = model.thickness;
            if x.shape.at_points() {
                return frame_of(&built.body, &site.faces, &side, &shape(x), t);
            }
            // A path or region form: its seed's place carried (ryucad 42.D),
            // centred on a bead's path's middle or its outline's centre.
            let n = side.frame().z().get();
            let home = home_spec(&p, &built, site, x, &r, t)?;
            let fit = motion_of(&built.body, &site.faces, &site.open, &home, n, t)?;
            let on = |q: ryukei::geom::Point3| {
                let o = side.frame().origin();
                q - n * (q - o).dot(n)
            };
            let centre = if matches!(home.shape, FormShape::Bead { .. }) {
                let q = chain_middle(&home.chain)?;
                fit.apply(home.frame.to_world(q.x, q.y, 0.0))
            } else {
                // The outline's box centre, in the side's plane.
                let sf = side.frame();
                let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                for q in ryukei::sheet_metal::form_outline(&home, t).ok()? {
                    let l = sf.to_local(fit.apply(q));
                    lo = [lo[0].min(l.x), lo[1].min(l.y)];
                    hi = [hi[0].max(l.x), hi[1].max(l.y)];
                }
                sf.to_world(0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.0)
            };
            Some((
                Frame::new(on(centre), n, side.frame().x().get()).ok()?,
                true,
            ))
        });
        let (centre, axis) = match framed {
            Some((fr, _)) => (Some(fr.origin()), Some(fr.z().get())),
            None => (None, None),
        };
        let bends: Vec<Vec<ryukei::geom::Point2>> = pat
            .bend_lines
            .iter()
            .map(|l| vec![l.start, l.end])
            .collect();
        let others: Vec<Vec<ryukei::geom::Point2>> = f
            .marks
            .iter()
            .filter(|o| o.reference != m.reference)
            .map(|o| o.mark.outline.clone())
            .collect();
        // The lines the form is open through (ryucad 45.A): the pattern's
        // segments across its mouths name its open faces; every outline
        // segment on one of those lines is left out of `edge`.
        let open_faces: Vec<Name> = flat_refs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, x)| x.open.clone())
            .unwrap_or_else(|| site.open.clone());
        let open_lines: Vec<[ryukei::geom::Point2; 2]> = outline_segments
            .iter()
            .filter(|(e, _)| open_faces.contains(e))
            .filter_map(|(_, p)| Some([*p.first()?, *p.last()?]))
            .collect();
        let on_open = |p: &[ryukei::geom::Point2]| {
            open_lines.iter().any(|[a, b]| {
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let l = ryukei::math::hypot(dx, dy);
                l > 0.0
                    && p.iter()
                        .all(|q| ((q.x - a.x) * dy - (q.y - a.y) * dx).abs() <= 1e-9 * l)
            })
        };
        let outlines: Vec<Vec<ryukei::geom::Point2>> = outline_segments
            .iter()
            .filter(|(_, p)| !on_open(p))
            .map(|(_, p)| p.clone())
            .collect();
        let clear = json!({
            "bend": least(&m.mark.outline, &bends, false),
            "edge": least(&m.mark.outline, &outlines, false),
            "hole": least(&m.mark.outline, &holes, true),
            "form": least(&m.mark.outline, &others, true),
        });
        let owner = key.split('/').next().unwrap_or_default();
        let mut row = json!({
            "ref": m.reference,
            "feature": owner,
            "shape": m.shape,
            "direction": m.direction,
            "note": m.mark.note,
            "centre_mm": centre.map(|c| json!([c.x * 1e3, c.y * 1e3, c.z * 1e3])),
            "axis": axis.map(|a| json!([a.x, a.y, a.z])),
            "flange": format!("{pid}/{solid}/{}", flange.name),
            "faces": site.faces.iter().map(|n| format!("{pid}/{solid}/{n}")).collect::<Vec<_>>(),
            "clearances_mm": clear,
        });
        // Open ends (ryucad 45.A), only when not the defaults.
        if let Some(e) = m.ends {
            row["ends"] = json!(e);
        }
        if !m.open_along.is_empty() {
            row["open"] = json!(m.open_along);
        }
        rows.push(row);
    }
    let mut v = if csv {
        let num = |x: &Value| x.as_f64().map(|v| format!("{v}")).unwrap_or_default();
        // A field holding a comma or a quote (a two-way instance's
        // reference, `…/1,4`) quoted, as RFC 4180 has it.
        let field = |x: &Value| {
            let t = x.as_str().unwrap_or_default();
            if t.contains([',', '"']) {
                format!("\"{}\"", t.replace('"', "\"\""))
            } else {
                t.to_owned()
            }
        };
        let mut text = String::from(
            "ref,shape,direction,x_mm,y_mm,z_mm,flange,bend_mm,edge_mm,hole_mm,form_mm\n",
        );
        for r in &rows {
            let c = &r["centre_mm"];
            let k = &r["clearances_mm"];
            text.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{}\n",
                field(&r["ref"]),
                field(&r["shape"]),
                field(&r["direction"]),
                num(&c[0]),
                num(&c[1]),
                num(&c[2]),
                field(&r["flange"]),
                num(&k["bend"]),
                num(&k["edge"]),
                num(&k["hole"]),
                num(&k["form"]),
            ));
        }
        json!({"csv": text})
    } else {
        json!({"schema": 1, "part": pid, "solid": solid, "forms": rows, "chord_mm": chord * 1e3})
    };
    if let Some(c) = commit {
        v["commit"] = json!(c);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryukei::geom::{Plane, Point3, Rigid};
    use ryukei::sheet_metal::{FormShape, FormSpec};

    fn pressed(shape: FormShape, up: bool, turn: f64) -> (ryukei::topo::Body, Vec<Name>, Frame) {
        let t = 0.001;
        let plate = ryukei::primitive::block(OpKey(1), 0.06, 0.04, t, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let (sn, cs) = ryukei::math::sin_cos(turn);
        let frame = Frame::new(
            Point3::new(0.03, 0.02, t),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(cs, sn, 0.0),
        )
        .unwrap();
        let spec = FormSpec {
            key: Name::from_u128(9),
            frame,
            up,
            shape,
            radius: 0.0005,
            chain: Vec::new(),
            open: Vec::new(),
        };
        let (body, j) =
            ryukei::sheet_metal::form(OpKey(2), &plate, &[spec], &SheetOptions::default(), &[])
                .unwrap();
        let faces: Vec<Name> = j
            .events()
            .iter()
            .filter_map(|e| match e {
                Event::Placed { tool, to, .. } if tool.0 == 9 => Some(*to),
                _ => None,
            })
            .collect();
        (body, faces, frame)
    }

    #[test]
    fn a_louvres_file_is_the_kernels_louvre() {
        let v = json!({"target": "plate", "sketch": "s", "points": ["p1"], "shape": "louvre",
                       "length": "20 mm", "width": "6 mm", "height": "3 mm", "open_side": "right"});
        let mut r = crate::doc::files::Obj::new(&v, "").unwrap();
        let x =
            Form::from_fields(&mut r, crate::units::Unit::Mm, &crate::expr::Env::empty()).unwrap();
        let FormShape::Louvre {
            length,
            width,
            height,
            kerf,
            open,
        } = shape(&x)
        else {
            panic!("a louvre: {:?}", shape(&x));
        };
        assert_eq!((length, width, height), (0.02, 0.006, 0.003));
        assert!((kerf - 0.0001).abs() < 1e-18, "{kerf}");
        assert_eq!(open, ryukei::sheet_metal::OpenSide::Right);
    }

    #[test]
    fn the_clis_length_and_depth_become_a_forms() {
        let mut g = FeatureFields {
            extent: Some(json!({"length": "25mm"})),
            depth: Some(json!({"blind": "2mm"})),
            ..FeatureFields::default()
        };
        take_given(&mut g);
        assert_eq!(g.length, Some(json!("25mm")));
        assert_eq!(g.extent, None);
        assert_eq!(g.depth, Some(json!("2mm")));
    }

    #[test]
    fn a_forms_frame_comes_from_its_faces() {
        let top = Plane::new(
            Frame::new(
                Point3::new(0.0, 0.0, 0.001),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let turn = 0.5;
        for up in [true, false] {
            let dimple = FormShape::Dimple {
                diameter: 0.008,
                depth: 0.0015,
                angle: core::f64::consts::FRAC_PI_2,
                hole: None,
            };
            let (b, faces, frame) = pressed(dimple, up, turn);
            let (got, stands) = frame_of(&b, &faces, &top, &dimple, 0.001).unwrap();
            assert!(got.origin().distance(frame.origin()) < 1e-9, "{up}");
            assert_eq!(stands, up);
            let bridge = FormShape::LancedBridge {
                length: 0.025,
                width: 0.006,
                height: 0.005,
                run: 0.005,
                kerf: 0.0001,
                open: None,
            };
            let (b, faces, frame) = pressed(bridge, up, turn);
            let (got, stands) = frame_of(&b, &faces, &top, &bridge, 0.001).unwrap();
            assert!(
                got.origin().distance(frame.origin()) < 1e-9,
                "{up}: {:?}",
                got.origin()
            );
            assert!(got.x().get().cross(frame.x().get()).length() < 1e-9, "{up}");
            assert_eq!(stands, up);
        }
    }

    #[test]
    fn a_one_sided_forms_frame_faces_its_open_side() {
        use ryukei::sheet_metal::OpenSide as Side;
        let top = Plane::new(
            Frame::new(
                Point3::new(0.0, 0.0, 0.001),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let turn = 0.5;
        for open in [Side::Left, Side::Right] {
            for up in [true, false] {
                for shape in [
                    FormShape::Louvre {
                        length: 0.012,
                        width: 0.005,
                        height: 0.003,
                        kerf: 0.0001,
                        open,
                    },
                    FormShape::LancedBridge {
                        length: 0.012,
                        width: 0.005,
                        height: 0.003,
                        run: 0.003,
                        kerf: 0.0001,
                        open: Some(open),
                    },
                ] {
                    let (b, faces, frame) = pressed(shape, up, turn);
                    let (got, stands) = frame_of(&b, &faces, &top, &shape, 0.001).unwrap();
                    assert!(
                        got.origin().distance(frame.origin()) < 1e-9,
                        "{shape:?} {up}: {:?}",
                        got.origin()
                    );
                    assert_eq!(stands, up, "{shape:?}");
                    // Its `y` points at its lanced side.
                    let want = frame.y().get() * if open == Side::Left { 1.0 } else { -1.0 };
                    assert!(got.y().get().dot(want) > 1.0 - 1e-9, "{shape:?} {up}");
                }
            }
        }
        let shape = FormShape::ExtrudedHole {
            diameter: 0.004,
            height: 0.003,
        };
        let (b, faces, frame) = pressed(shape, true, turn);
        let (got, stands) = frame_of(&b, &faces, &top, &shape, 0.001).unwrap();
        assert!(got.origin().distance(frame.origin()) < 1e-9);
        assert!(stands);
    }

    /// A 30 × 20 mm rectangle about the origin with 5 mm corners,
    /// counterclockwise.
    fn rounded_rect() -> Vec<ryukei::sweep::Segment> {
        use core::f64::consts::{FRAC_PI_2, PI};
        use ryukei::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
        use ryukei::sweep::{Segment, SegmentKey};
        let line = |k: u128, a: (f64, f64), b: (f64, f64)| {
            let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
            Segment {
                key: SegmentKey(k),
                curve: Curve2::Line2(Line2::through(a, b).unwrap()),
                t0: 0.0,
                t1: a.distance(b),
            }
        };
        let arc = |k: u128, c: (f64, f64), a0: f64| {
            let (sn, cs) = ryukei::math::sin_cos(a0);
            let f = Frame2::new(Point2::new(c.0, c.1), Vector2::new(cs, sn), true).unwrap();
            Segment {
                key: SegmentKey(k),
                curve: Curve2::Circle2(Circle2::new(f, 0.005).unwrap()),
                t0: 0.0,
                t1: FRAC_PI_2,
            }
        };
        vec![
            line(10, (-0.01, -0.01), (0.01, -0.01)),
            arc(11, (0.01, -0.005), -FRAC_PI_2),
            line(12, (0.015, -0.005), (0.015, 0.005)),
            arc(13, (0.01, 0.005), 0.0),
            line(14, (0.01, 0.01), (-0.01, 0.01)),
            arc(15, (-0.01, 0.005), FRAC_PI_2),
            line(16, (-0.015, 0.005), (-0.015, -0.005)),
            arc(17, (-0.01, -0.005), PI),
        ]
    }

    /// A 30 mm line, a 20 mm left turn and a 20 mm line from the origin.
    fn bend_chain() -> Vec<ryukei::sweep::Segment> {
        use ryukei::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
        use ryukei::sweep::{Segment, SegmentKey};
        let line = |k: u128, a: (f64, f64), b: (f64, f64)| {
            let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
            Segment {
                key: SegmentKey(k),
                curve: Curve2::Line2(Line2::through(a, b).unwrap()),
                t0: 0.0,
                t1: a.distance(b),
            }
        };
        let frame = Frame2::new(Point2::new(0.03, 0.02), Vector2::new(0.0, -1.0), true).unwrap();
        vec![
            line(1, (0.0, 0.0), (0.03, 0.0)),
            Segment {
                key: SegmentKey(2),
                curve: Curve2::Circle2(Circle2::new(frame, 0.02).unwrap()),
                t0: 0.0,
                t1: core::f64::consts::FRAC_PI_2,
            },
            line(3, (0.05, 0.02), (0.05, 0.04)),
        ]
    }

    #[test]
    fn a_path_forms_motion_is_fitted_to_its_axes() {
        let t = 0.001;
        let plate = ryukei::primitive::block(OpKey(1), 0.12, 0.12, t, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let z = Vector3::new(0.0, 0.0, 1.0);
        let (sn, cs) = ryukei::math::sin_cos(0.5);
        let bead = FormShape::Bead {
            width: 0.005,
            depth: 0.0015,
            profile: ryukei::sheet_metal::BeadProfile::Round,
            ends: [ryukei::sheet_metal::BeadEnd::Round; 2],
        };
        let offset = FormShape::Offset {
            height: 0.002,
            run: 0.002,
        };
        for (shape, at, chain) in [
            (bead, (0.03, 0.02), bend_chain()),
            (offset, (0.08, 0.08), rounded_rect()),
        ] {
            let frame =
                Frame::new(Point3::new(at.0, at.1, t), z, Vector3::new(cs, sn, 0.0)).unwrap();
            let spec = FormSpec {
                key: Name::from_u128(9),
                frame,
                up: true,
                shape,
                radius: 0.0005,
                chain,
                open: Vec::new(),
            };
            let (body, j) = ryukei::sheet_metal::form(
                OpKey(2),
                &plate,
                std::slice::from_ref(&spec),
                &SheetOptions::default(),
                &[],
            )
            .unwrap();
            let faces: Vec<Name> = j
                .events()
                .iter()
                .filter_map(|e| match e {
                    Event::Placed { tool, to, .. } if tool.0 == 9 => Some(*to),
                    _ => None,
                })
                .collect();
            let home = FormSpec {
                frame: Frame::new(Point3::new(0.0, 0.0, 0.0), z, Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
                ..spec.clone()
            };
            let m = motion_of(&body, &faces, &[], &home, z, t).unwrap();
            // The form's own points land on the pressed form's (a shape
            // the same turned, as a rounded rectangle half a turn, may fit
            // either way: its marks are the same).
            let pressed = turned_about(&spec, t);
            for p in turned_about(&home, t) {
                let got = m.apply(p);
                assert!(
                    pressed.iter().any(|q| (got - *q).cross(z).length() < 1e-9),
                    "{shape:?}: {got:?} {pressed:?}"
                );
            }
        }
    }

    #[test]
    fn a_ramp_ends_run_is_the_depth_over_the_angles_tangent() {
        use ryukei::sheet_metal::BeadEnd;
        let env = crate::expr::Env::empty();
        let g = FeatureFields {
            target: Some("plate".into()),
            sketch: Some("t".into()),
            shape: Some("bead".into()),
            path: Some("l1".into()),
            width: Some(json!("10 mm")),
            depth: Some(json!("3 mm")),
            profile: Some("flat".into()),
            ends: Some(json!("ramp,square")),
            ramp: Some(json!({"angle": "30 deg"})),
            ..FeatureFields::default()
        };
        let Feature::Form(x) = from_given(None, &g, crate::units::Unit::Mm, &env).unwrap() else {
            panic!()
        };
        let FormShape::Bead { ends, .. } = shape(&x) else {
            panic!()
        };
        let BeadEnd::Ramp { run } = ends[0] else {
            panic!("{ends:?}")
        };
        assert!((run - 0.003 / ryukei::math::tan(30f64.to_radians())).abs() < 1e-15);
        assert_eq!(ends[1], BeadEnd::Square);
        // A ramp's length is its run.
        let g = FeatureFields {
            ramp: Some(json!({"length": "4 mm"})),
            ..g
        };
        let Feature::Form(x) = from_given(None, &g, crate::units::Unit::Mm, &env).unwrap() else {
            panic!()
        };
        let FormShape::Bead { ends, .. } = shape(&x) else {
            panic!()
        };
        assert_eq!(ends[0], BeadEnd::Ramp { run: 0.004 });
    }

    #[test]
    fn one_end_kind_is_both_and_open_along_takes_a_list() {
        let env = crate::expr::Env::empty();
        let g = FeatureFields {
            target: Some("plate".into()),
            sketch: Some("t".into()),
            shape: Some("bead".into()),
            path: Some("l1".into()),
            width: Some(json!("6 mm")),
            depth: Some(json!("2 mm")),
            ends: Some(json!("open")),
            ..FeatureFields::default()
        };
        let Feature::Form(x) = from_given(None, &g, crate::units::Unit::Mm, &env).unwrap() else {
            panic!()
        };
        assert_eq!(x.fields()["ends"], json!(["open", "open"]));
        // "" drops them: round at both ends again.
        let again = FeatureFields {
            ends: Some(json!("")),
            ..FeatureFields::default()
        };
        let Feature::Form(y) = from_given(
            Some(&Feature::Form(x)),
            &again,
            crate::units::Unit::Mm,
            &env,
        )
        .unwrap() else {
            panic!()
        };
        assert!(y.fields().get("ends").is_none());
        let g = FeatureFields {
            target: Some("plate".into()),
            sketch: Some("t".into()),
            shape: Some("offset".into()),
            loops: Some(vec!["r1".into()]),
            height: Some(json!("3 mm")),
            ramp: Some(json!({"angle": "45 deg"})),
            open_along: Some(json!("r1, r5")),
            ..FeatureFields::default()
        };
        let Feature::Form(x) = from_given(None, &g, crate::units::Unit::Mm, &env).unwrap() else {
            panic!()
        };
        assert_eq!(x.fields()["open_along"], json!(["r1", "r5"]));
        // Three kinds is refused.
        let bad = FeatureFields {
            ends: Some(json!("open,round,open")),
            ..g.clone()
        };
        assert_eq!(
            from_given(None, &bad, crate::units::Unit::Mm, &env)
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
    }

    /// Ends edited to hold no ramp drop the bead's ramp, and an empty ramp
    /// angle or length clears it (review of PR #1719).
    #[test]
    fn ends_without_a_ramp_and_an_empty_ramp_drop_a_beads_ramp() {
        let env = crate::expr::Env::empty();
        let g = FeatureFields {
            target: Some("plate".into()),
            sketch: Some("t".into()),
            shape: Some("bead".into()),
            path: Some("l1".into()),
            width: Some(json!("10 mm")),
            depth: Some(json!("3 mm")),
            profile: Some("flat".into()),
            ends: Some(json!("ramp,square")),
            ramp: Some(json!({"angle": "30 deg"})),
            ..FeatureFields::default()
        };
        let Feature::Form(x) = from_given(None, &g, crate::units::Unit::Mm, &env).unwrap() else {
            panic!()
        };
        assert!(x.fields().get("ramp").is_some());
        let edit = |e: FeatureFields| {
            let Feature::Form(y) = from_given(
                Some(&Feature::Form(x.clone())),
                &e,
                crate::units::Unit::Mm,
                &env,
            )
            .unwrap() else {
                panic!()
            };
            y.fields()
        };
        for ends in ["square", "round", "", "open,square"] {
            let f = edit(FeatureFields {
                ends: Some(json!(ends)),
                ..FeatureFields::default()
            });
            assert!(f.get("ramp").is_none(), "{ends}: {f}");
        }
        // Ends still holding a ramp keep it.
        let f = edit(FeatureFields {
            ends: Some(json!("square,ramp")),
            ..FeatureFields::default()
        });
        assert_eq!(f["ramp"], x.fields()["ramp"]);
        // An empty ramp clears it, alone refused (the ends still ramp)...
        for empty in [json!({"angle": ""}), json!({"length": ""}), json!("")] {
            let e = FeatureFields {
                ramp: Some(empty.clone()),
                ..FeatureFields::default()
            };
            let err = from_given(
                Some(&Feature::Form(x.clone())),
                &e,
                crate::units::Unit::Mm,
                &env,
            )
            .unwrap_err();
            assert!(err.message.contains("ramp"), "{empty}: {err:?}");
            // ...and with the ends made square, clean.
            let f = edit(FeatureFields {
                ramp: Some(empty.clone()),
                ends: Some(json!("square")),
                ..FeatureFields::default()
            });
            assert!(f.get("ramp").is_none(), "{empty}: {f}");
        }
    }

    /// A straight flat bead square at one end and ramped at the other has
    /// no vertical axis: it is fitted from its end bends' middles. Built
    /// turned, the fit carries the file's placement onto it (ryucad 45.B).
    #[test]
    fn a_square_and_ramp_ended_bead_is_fitted_from_its_end_bends() {
        use ryukei::sheet_metal::{BeadEnd, BeadProfile, form, forms_made};
        let t = 0.001;
        let line = |a: (f64, f64), b: (f64, f64)| {
            let (a, b) = (
                ryukei::geom::Point2::new(a.0, a.1),
                ryukei::geom::Point2::new(b.0, b.1),
            );
            ryukei::sweep::Segment {
                key: ryukei::sweep::SegmentKey(1),
                curve: ryukei::geom::Curve2::Line2(ryukei::geom::Line2::through(a, b).unwrap()),
                t0: 0.0,
                t1: a.distance(b),
            }
        };
        let z = Vector3::new(0.0, 0.0, 1.0);
        let spec_at = |place: &Rigid, up: bool| FormSpec {
            key: Name::from_u128(5),
            frame: Frame::new(
                place.apply_point(Point3::new(0.0, 0.02, t)),
                z,
                place.apply_vector(Vector3::new(1.0, 0.0, 0.0)),
            )
            .unwrap(),
            up,
            shape: FormShape::Bead {
                width: 0.010,
                depth: 0.0015,
                profile: BeadProfile::Flat,
                ends: [BeadEnd::Square, BeadEnd::Ramp { run: 0.003 }],
            },
            radius: 0.0005,
            chain: vec![line((0.015, 0.0), (0.045, 0.0))],
            open: Vec::new(),
        };
        let turn = Rigid::rotation(z.normalize().unwrap(), 0.4);
        for up in [true, false] {
            let home = spec_at(&Rigid::IDENTITY, up);
            for place in [Rigid::IDENTITY, turn] {
                let plate = ryukei::primitive::block(OpKey(1), 0.06, 0.04, t, &place)
                    .unwrap()
                    .0;
                let specs = [spec_at(&place, up)];
                let (out, j) =
                    form(OpKey(9), &plate, &specs, &SheetOptions::default(), &[]).unwrap();
                let f = forms_made(&out, &j, &specs).remove(0);
                let fit = motion_of(&out, &f.faces, &f.open, &home, z, t)
                    .unwrap_or_else(|| panic!("{up} {place:?}"));
                // The path's middle lands where the turned bead's is, on
                // the side's plane (a fit's height follows the axis it
                // found; its callers project, as here).
                let p = Point3::new(0.03, 0.02, t);
                let (got, want) = (fit.apply(p), place.apply_point(p));
                let flat = |q: Point3| Point3::new(q.x, q.y, 0.0);
                assert!(flat(got).distance(flat(want)) < 1e-7, "{up} {got:?}");
            }
        }
    }

    /// A straight bead open at both ends has no vertical axis: it is fitted
    /// from its mouths on the walls, and found again when the plate is
    /// turned (ryucad 45.A).
    #[test]
    fn a_bead_open_at_both_ends_is_fitted_from_its_mouths() {
        use ryukei::sheet_metal::{BeadEnd, BeadProfile, form, forms_made};
        let t = 0.001;
        let plate = ryukei::primitive::block(OpKey(1), 0.06, 0.04, t, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let line = |a: (f64, f64), b: (f64, f64)| {
            let (a, b) = (
                ryukei::geom::Point2::new(a.0, a.1),
                ryukei::geom::Point2::new(b.0, b.1),
            );
            ryukei::sweep::Segment {
                key: ryukei::sweep::SegmentKey(1),
                curve: ryukei::geom::Curve2::Line2(ryukei::geom::Line2::through(a, b).unwrap()),
                t0: 0.0,
                t1: a.distance(b),
            }
        };
        let spec = FormSpec {
            key: Name::from_u128(5),
            frame: Frame::new(
                Point3::new(0.0, 0.02, t),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            up: true,
            shape: FormShape::Bead {
                width: 0.005,
                depth: 0.0015,
                profile: BeadProfile::Round,
                ends: [BeadEnd::Open; 2],
            },
            radius: 0.0005,
            chain: vec![line((0.0, 0.0), (0.06, 0.0))],
            open: Vec::new(),
        };
        let specs = [spec.clone()];
        let (out, j) = form(OpKey(9), &plate, &specs, &SheetOptions::default(), &[]).unwrap();
        let f = forms_made(&out, &j, &specs).remove(0);
        let fit = motion_of(
            &out,
            &f.faces,
            &f.open,
            &spec,
            Vector3::new(0.0, 0.0, 1.0),
            t,
        )
        .unwrap();
        let p = Point3::new(0.03, 0.02, t);
        assert!(fit.apply(p).distance(p) < 1e-7, "{:?}", fit.apply(p));
    }
}
