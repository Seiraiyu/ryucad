//! Picking faces and edges by geometry (#1636, design 1524): a query
//! such as `type=circle radius=30mm z=12mm` filters a part's faces or
//! edges as `inspect` reports them. `inspect --edges/--faces` lists what
//! one matches; `query:<query>`, wherever a reference is taken, is
//! resolved when written to the stable names it matches, and the file
//! keeps the names, never the query.
//!
//! Every comparison is within the linear or angular resolution, or the
//! entity's own tolerance where larger, so a query never asks a float to
//! equal another.

use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::expr::Env;
use crate::rebuild::{Built, PartResult};
use crate::solid::Solids;
use crate::units::{Quantity, Unit};
use ryukei::geom::{Box3, Curve, Point3, Surface, Vector3};
use ryukei::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION};
use ryukei::topo::Sense;
use serde_json::{Value, json};

/// The prefix that makes a reference a query.
pub const PREFIX: &str = "query:";

/// Faces or edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Face,
    Edge,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Face => "face",
            Kind::Edge => "edge",
        }
    }
}

/// A coordinate term: a value in metres, or the part's least or greatest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Coord {
    At(f64),
    Min,
    Max,
}

/// A parsed query. Every term left out matches anything.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub text: String,
    pub kind: Kind,
    /// `inspect`'s type name: line, circle, ellipse, nurbs, other;
    /// plane, cylinder, cone, sphere, torus, nurbs, other.
    pub ty: Option<String>,
    pub radius: Option<f64>,
    pub length: Option<f64>,
    pub normal: Option<Vector3>,
    pub axis: Option<Vector3>,
    pub parallel: Option<Vector3>,
    pub at: [Option<Coord>; 3],
    pub feature: Option<Id>,
    pub solid: Option<Id>,
    /// `one`: it must match exactly one entity, even where a field takes
    /// a list (ryucad 54.A), so a tie is refused, never all taken.
    pub one: bool,
}

const EDGE_TYPES: [&str; 3] = ["line", "circle", "ellipse"];
const FACE_TYPES: [&str; 5] = ["plane", "cylinder", "cone", "sphere", "torus"];
const EITHER_TYPES: [&str; 2] = ["nurbs", "other"];
/// The words and keys a query takes.
const KEYS: [&str; 14] = [
    "edge", "face", "type", "radius", "length", "normal", "axis", "parallel", "x", "y", "z",
    "feature", "solid", "one",
];

/// A query that doesn't read: `term` is the one at fault.
fn bad(text: &str, term: &str, why: impl std::fmt::Display) -> Error {
    Error::new(
        Code::QueryInvalid,
        format!("bad query {text:?}: {why} (it takes {})", KEYS.join(", ")),
    )
    .with("query", text)
    .with("term", term)
    .with("keys", KEYS)
}

/// `text`'s terms, split on spaces and commas outside brackets.
fn terms(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, c) in text.char_indices() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            ' ' | '\t' | ',' if depth == 0 => {
                if start < i {
                    out.push(&text[start..i]);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// A term's key and value, `None` for a bare word.
type Term<'a> = (&'a str, Option<(&'a str, std::borrow::Cow<'a, str>)>);

/// [`terms`] read, a unit after a space joined onto the number before it
/// (`radius=25 mm`, as a feature's field is written, #1987).
fn read_terms(text: &str) -> Vec<Term<'_>> {
    let mut out: Vec<Term> = Vec::new();
    // Where the last term ends, if it is a bare number.
    let mut number: Option<usize> = None;
    for t in terms(text) {
        let start = t.as_ptr() as usize - text.as_ptr() as usize;
        if let Some(end) = number.take()
            && text[end..start].trim().is_empty()
            && Unit::parse(t).is_some()
            && let Some((_, Some((_, v)))) = out.last_mut()
        {
            v.to_mut().push_str(t);
            continue;
        }
        let kv = t.split_once('=');
        number = kv
            .is_some_and(|(_, v)| v.parse::<f64>().is_ok())
            .then_some(start + t.len());
        out.push((t, kv.map(|(k, v)| (k, v.into()))));
    }
    out
}

/// A direction: `+x`, `-z`, `y`, or `[a, b, c]`, made unit.
fn direction(text: &str, v: &str) -> Result<Vector3> {
    let axis = |s: &str| match s {
        "x" => Some(Vector3::new(1.0, 0.0, 0.0)),
        "y" => Some(Vector3::new(0.0, 1.0, 0.0)),
        "z" => Some(Vector3::new(0.0, 0.0, 1.0)),
        _ => None,
    };
    let lower = v.to_ascii_lowercase();
    let (sign, rest) = match lower.strip_prefix('-') {
        Some(r) => (-1.0, r),
        None => (1.0, lower.strip_prefix('+').unwrap_or(&lower)),
    };
    if let Some(a) = axis(rest) {
        return Ok(a * sign);
    }
    let inner = v
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| {
            bad(
                text,
                v,
                format!("{v} isn't a direction: +x, -z or [a, b, c]"),
            )
        })?;
    let parts: Vec<f64> = inner
        .split(',')
        .map(|s| s.trim().parse::<f64>())
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| bad(text, v, format!("{v} isn't three numbers")))?;
    let [a, b, c] = parts[..] else {
        return Err(bad(text, v, format!("{v} isn't three numbers")));
    };
    Vector3::new(a, b, c)
        .normalize()
        .map(|u| u.get())
        .ok_or_else(|| bad(text, v, format!("{v} has no direction")))
}

impl Query {
    /// Parses `text`; `kind` is the inspect flag's, or `None` in a
    /// reference, where a `type` or the word `edge` or `face` says.
    /// Lengths are in `unit` unless they say, and may read the part's
    /// parameters (`z=t`).
    pub fn parse(text: &str, kind: Option<Kind>, unit: Unit, env: &Env) -> Result<Query> {
        let lookup = |n: &str| env.get(n);
        let length = |k: &str, v: &str| -> Result<f64> {
            Quantity::eval(v, unit, &lookup)
                .map(|q| q.meters())
                .map_err(|e| bad(text, &format!("{k}={v}"), format!("{k}={v}: {}", e.message)))
        };
        let mut q = Query {
            text: text.to_owned(),
            kind: Kind::Edge,
            ty: None,
            radius: None,
            length: None,
            normal: None,
            axis: None,
            parallel: None,
            at: [None; 3],
            feature: None,
            solid: None,
            one: false,
        };
        let mut said: Option<Kind> = kind;
        let mut say = |k: Kind, t: &str| -> Result<()> {
            match said {
                Some(s) if s != k => Err(bad(
                    text,
                    t,
                    format!("it asks for both a {} and an {}", s.as_str(), k.as_str()),
                )),
                _ => {
                    said = Some(k);
                    Ok(())
                }
            }
        };
        let all = read_terms(text);
        if all.is_empty() {
            return Err(bad(text, text, "it has no terms"));
        }
        for (t, kv) in &all {
            let t = *t;
            let Some((k, v)) = kv.as_ref().map(|(k, v)| (*k, &**v)) else {
                match t {
                    "edge" | "edges" => say(Kind::Edge, t)?,
                    "face" | "faces" => say(Kind::Face, t)?,
                    "one" => q.one = true,
                    _ => return Err(bad(text, t, format!("{t} isn't a term"))),
                }
                continue;
            };
            match k {
                "type" => {
                    if EDGE_TYPES.contains(&v) {
                        say(Kind::Edge, t)?;
                    } else if FACE_TYPES.contains(&v) {
                        say(Kind::Face, t)?;
                    } else if !EITHER_TYPES.contains(&v) {
                        return Err(bad(text, t, format!("type {v} isn't one inspect reports")));
                    }
                    q.ty = Some(v.to_owned());
                }
                "radius" => q.radius = Some(length(k, v)?),
                "length" => {
                    say(Kind::Edge, t)?;
                    q.length = Some(length(k, v)?);
                }
                "normal" => {
                    say(Kind::Face, t)?;
                    q.normal = Some(direction(text, v)?);
                }
                "axis" => q.axis = Some(direction(text, v)?),
                "parallel" => q.parallel = Some(direction(text, v)?),
                "x" | "y" | "z" => {
                    let i = (k.as_bytes()[0] - b'x') as usize;
                    q.at[i] = Some(match v {
                        "min" => Coord::Min,
                        "max" => Coord::Max,
                        _ => Coord::At(length(k, v)?),
                    });
                }
                "feature" => q.feature = Some(Id::parse(v, "feature")?),
                "solid" => q.solid = Some(Id::parse(v, "solid")?),
                _ => return Err(bad(text, t, format!("{k} isn't a term"))),
            }
        }
        q.kind = said.ok_or_else(|| {
            bad(
                text,
                text,
                "it doesn't say edges or faces: add edge or face, or a type that says",
            )
        })?;
        Ok(q)
    }
}

/// One entity a query matched.
#[derive(Clone, Debug)]
pub struct Match {
    /// `<part>/<solid>/<name>`, as a feature takes it.
    pub reference: String,
    pub solid: Id,
    /// The entity as `inspect` lists it, with its `centre`.
    pub entity: Value,
}

/// The middle of a box.
fn centre(b: &Box3) -> Point3 {
    b.min().lerp(b.max(), 0.5)
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn same_way(a: Vector3, b: Vector3) -> bool {
    a.cross(b).length() <= ANGULAR_RESOLUTION && a.dot(b) > 0.0
}

fn parallel(a: Vector3, b: Vector3) -> bool {
    a.cross(b).length() <= ANGULAR_RESOLUTION
}

/// What a query compares of one entity.
struct Facts {
    ty: &'static str,
    radius: Option<f64>,
    length: Option<f64>,
    /// A plane face's outward normal.
    normal: Option<Vector3>,
    /// A circle's, cylinder's, cone's, sphere's or torus's axis.
    axis: Option<Vector3>,
    /// A line's direction.
    dir: Option<Vector3>,
    centre: Point3,
    tol: f64,
}

fn curve_type(c: &Curve) -> &'static str {
    match c {
        Curve::Line(_) => "line",
        Curve::Circle(_) => "circle",
        Curve::Ellipse(_) => "ellipse",
        Curve::Nurbs(_) => "nurbs",
        _ => "other",
    }
}

fn surface_type(s: &Surface) -> &'static str {
    match s {
        Surface::Plane(_) => "plane",
        Surface::Cylinder(_) => "cylinder",
        Surface::Cone(_) => "cone",
        Surface::Sphere(_) => "sphere",
        Surface::Torus(_) => "torus",
        Surface::Nurbs(_) => "nurbs",
        _ => "other",
    }
}

impl Query {
    fn matches(&self, f: &Facts, part: &Box3) -> bool {
        let tol = f.tol.max(LINEAR_RESOLUTION);
        let length_ok = |want: Option<f64>, have: Option<f64>| match (want, have) {
            (None, _) => true,
            (Some(w), Some(h)) => near(w, h, tol),
            (Some(_), None) => false,
        };
        if self.ty.as_deref().is_some_and(|t| t != f.ty)
            || !length_ok(self.radius, f.radius)
            || !length_ok(self.length, f.length)
        {
            return false;
        }
        if let Some(n) = self.normal
            && !f.normal.is_some_and(|h| same_way(n, h))
        {
            return false;
        }
        if let Some(a) = self.axis
            && !f.axis.is_some_and(|h| parallel(a, h))
        {
            return false;
        }
        // A line runs along the axis; a plane holds it (its normal is
        // square to it); an axis-bearing entity's axis runs along it.
        if let Some(p) = self.parallel {
            let ok = match (f.dir, f.normal, f.axis) {
                (Some(d), _, _) => parallel(p, d),
                (_, Some(n), _) => n.dot(p).abs() <= ANGULAR_RESOLUTION,
                (_, _, Some(a)) => parallel(p, a),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        let c = [f.centre.x, f.centre.y, f.centre.z];
        let (lo, hi) = (part.min(), part.max());
        let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
        self.at.iter().enumerate().all(|(i, w)| match w {
            None => true,
            Some(Coord::At(v)) => near(c[i], *v, tol),
            Some(Coord::Min) => near(c[i], lo[i], tol),
            Some(Coord::Max) => near(c[i], hi[i], tol),
        })
    }

    /// The entities of `body` (solid `solid` of part `part`, as `built`
    /// left it) that match, in array order; `part_box` is the box of
    /// every solid the query looks at, for `min` and `max`.
    fn of_body(&self, part: &Id, solid: &Id, built: &Built, part_box: &Box3) -> Vec<Match> {
        let body = &built.body;
        let listed = crate::inspect::entities(body);
        let mut out = Vec::new();
        let mut keep = |mut e: Value, name: String, c: Point3| {
            if self.feature.as_ref().is_some_and(|f| {
                built.origins.get(&name).and_then(|o| o["feature"].as_str()) != Some(f.as_str())
            }) {
                return;
            }
            e["centre"] = json!([c.x, c.y, c.z]);
            if let Some(o) = built.origins.get(&name) {
                e["origin"] = o.clone();
            }
            out.push(Match {
                reference: format!("{part}/{solid}/{name}"),
                solid: solid.clone(),
                entity: e,
            });
        };
        match self.kind {
            Kind::Edge => {
                for (e, listed) in body.edges().zip(listed["edges"].as_array().expect("edges")) {
                    let edge = body.edge(e).expect("live edge");
                    let c = body.curve(edge.curve).expect("live curve");
                    let start = body.vertex(edge.start).expect("live vertex").point;
                    let end = body.vertex(edge.end).expect("live vertex").point;
                    let [t0, t1] = edge.interval;
                    let (radius, axis, dir, length) = match c {
                        Curve::Line(l) => (
                            None,
                            None,
                            Some(l.dir().get()),
                            Some((end - start).length()),
                        ),
                        Curve::Circle(k) => (
                            Some(k.radius()),
                            Some(k.frame().z().get()),
                            None,
                            Some(k.radius() * (t1 - t0)),
                        ),
                        Curve::Ellipse(k) => (None, Some(k.frame().z().get()), None, None),
                        _ => (None, None, None, None),
                    };
                    let f = Facts {
                        ty: curve_type(c),
                        radius,
                        length,
                        normal: None,
                        axis,
                        dir,
                        centre: centre(&crate::inspect::curve_extent(c, edge.interval)),
                        tol: edge.tolerance.get(),
                    };
                    if self.matches(&f, part_box) {
                        keep(listed.clone(), edge.name.to_string(), f.centre);
                    }
                }
            }
            Kind::Face => {
                for (fid, listed) in body.faces().zip(listed["faces"].as_array().expect("faces")) {
                    let face = body.face(fid).expect("live face");
                    let s = body.surface(face.surface).expect("live surface");
                    let z = s.frame().map(|f| f.z().get());
                    let (radius, normal, axis) = match s {
                        Surface::Plane(_) => (
                            None,
                            z.map(|z| {
                                if face.sense == Sense::Reversed {
                                    z * -1.0
                                } else {
                                    z
                                }
                            }),
                            None,
                        ),
                        Surface::Cylinder(k) => (Some(k.radius()), None, z),
                        Surface::Sphere(k) => (Some(k.radius()), None, z),
                        Surface::Cone(_) | Surface::Torus(_) => (None, None, z),
                        _ => (None, None, None),
                    };
                    // A face's tolerance is its edges' largest.
                    let tol = body
                        .face_loops(fid)
                        .flat_map(|l| body.loop_fins(l).collect::<Vec<_>>())
                        .filter_map(|f| body.edge(body.fin(f)?.edge))
                        .map(|e| e.tolerance.get())
                        .fold(0.0, f64::max);
                    let f = Facts {
                        ty: surface_type(s),
                        radius,
                        length: None,
                        normal,
                        axis,
                        dir: None,
                        centre: centre(&crate::inspect::face_extent(body, fid)),
                        tol,
                    };
                    if self.matches(&f, part_box) {
                        keep(listed.clone(), face.name.to_string(), f.centre);
                    }
                }
            }
        }
        out
    }
}

/// What `q` matches among part `part`'s solids as the features `order`
/// lists leave them (the features before the one being written), sorted
/// by reference. A `solid` term looks at that solid alone.
pub fn find(
    q: &Query,
    part: &crate::doc::project::Part,
    order: &[Id],
    results: &PartResult,
) -> Vec<Match> {
    let solids = Solids::of_order(part, order);
    let shown: Vec<(Id, std::sync::Arc<Built>)> = results
        .shown(&solids)
        .into_iter()
        .filter(|s| q.solid.as_ref().is_none_or(|w| w == s.solid))
        .filter_map(|s| Some((s.solid.clone(), s.state?.1.clone())))
        .collect();
    let Some(part_box) = shown
        .iter()
        .filter_map(|(_, b)| crate::inspect::body_extent(&b.body))
        .map(|(lo, hi)| {
            Box3::new(
                Point3::new(lo[0], lo[1], lo[2]),
                Point3::new(hi[0], hi[1], hi[2]),
            )
        })
        .reduce(|a, b| a.union(&b))
    else {
        return Vec::new();
    };
    let mut out: Vec<Match> = shown
        .iter()
        .flat_map(|(solid, b)| q.of_body(&part.id, solid, b, &part_box))
        .collect();
    out.sort_by(|a, b| a.reference.cmp(&b.reference));
    out.dedup_by(|a, b| a.reference == b.reference);
    out
}

/// A query that matched nothing.
pub fn empty(q: &Query, pointer: &str) -> Error {
    Error::new(
        Code::ReferenceQueryEmpty,
        format!(
            "query {:?} matches no {}; `ryucad inspect <part> --{}s '{}'` shows what it sees",
            q.text,
            q.kind.as_str(),
            q.kind.as_str(),
            q.text
        ),
    )
    .with("query", &q.text)
    .with("pointer", pointer)
}

/// A query that matched more than the field takes.
pub fn ambiguous(q: &Query, pointer: &str, found: &[Match]) -> Error {
    let refs: Vec<&str> = found.iter().map(|m| m.reference.as_str()).collect();
    Error::new(
        Code::ReferenceQueryAmbiguous,
        format!(
            "query {:?} matches {} {}s where one is taken; add a term (x, y, z, feature, solid) until one is left",
            q.text,
            found.len(),
            q.kind.as_str()
        ),
    )
    .with("query", &q.text)
    .with("pointer", pointer)
    .with("matches", refs)
}

/// What [`expand`] asks of a query's text at a pointer.
pub type Look<'a> = dyn FnMut(&str, &str) -> Result<(Query, Vec<Match>)> + 'a;

/// Replaces every `query:` string in `v` (a request's fields, pointer
/// `at`) by what it matches: inside an array, by every match in its
/// place, each name once however many of them match it (#1987; an array
/// with no query is left as it was given); anywhere else, by its one
/// match. `look` finds the matches.
pub fn expand(v: &mut Value, at: &str, look: &mut Look<'_>) -> Result<()> {
    match v {
        Value::String(s) if s.starts_with(PREFIX) => {
            let (q, found) = look(&s[PREFIX.len()..], at)?;
            match found.as_slice() {
                [] => return Err(empty(&q, at)),
                [one] => *s = one.reference.clone(),
                many => return Err(ambiguous(&q, at, many)),
            }
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            let is_query = |x: &Value| x.as_str().is_some_and(|s| s.starts_with(PREFIX));
            let queried = items.iter().any(is_query);
            for (i, mut item) in std::mem::take(items).into_iter().enumerate() {
                let here = format!("{at}/{i}");
                match &item {
                    Value::String(s) if s.starts_with(PREFIX) => {
                        let (q, found) = look(&s[PREFIX.len()..], &here)?;
                        if found.is_empty() {
                            return Err(empty(&q, &here));
                        }
                        if q.one && found.len() > 1 {
                            return Err(ambiguous(&q, &here, &found));
                        }
                        out.extend(found.into_iter().map(|m| Value::String(m.reference)));
                    }
                    _ => {
                        expand(&mut item, &here, look)?;
                        out.push(item);
                    }
                }
            }
            if queried {
                let mut seen = std::collections::HashSet::new();
                out.retain(|x: &Value| x.as_str().is_none_or(|s| seen.insert(s.to_owned())));
            }
            *items = out;
        }
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                expand(x, &format!("{at}/{k}"), look)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Whether `v` holds a `query:` string anywhere.
pub fn has_query(v: &Value) -> bool {
    match v {
        Value::String(s) => s.starts_with(PREFIX),
        Value::Array(a) => a.iter().any(has_query),
        Value::Object(m) => m.values().any(has_query),
        _ => false,
    }
}

/// The kind a field's name says, from `at`, its pointer: the last key
/// that isn't an index, when it names edges (`edges`, `edge`) or faces
/// (`face`, `faces`); a query in any other field says which itself.
fn field_kind(at: &str) -> Option<Kind> {
    let key = at
        .rsplit('/')
        .find(|k| !k.is_empty() && !k.bytes().all(|b| b.is_ascii_digit()))?;
    match key {
        "edge" | "edges" => Some(Kind::Edge),
        "face" | "faces" => Some(Kind::Face),
        _ => None,
    }
}

/// Resolves every `query:` in a `feature.add` or `feature.edit`'s fields
/// against part `pid` as the features `before` leave it (#1636): the
/// fields then hold the names it matched, which the file keeps. Nothing
/// is rebuilt when no field holds a query.
pub(crate) fn resolve_given(
    session: &mut crate::session::Session,
    pid: &Id,
    before: &[Id],
    given: &mut crate::feature::Given,
) -> Result<()> {
    let mut v = Value::Object(given.fields.given());
    if !has_query(&v) {
        return Ok(());
    }
    let unit = session.project().manifest.default_unit;
    let part = session.project().part(pid)?.clone();
    let results = session.rebuilt(pid)?;
    let mut look = |text: &str, at: &str| -> Result<(Query, Vec<Match>)> {
        let q = Query::parse(text, field_kind(at), unit, &part.env)?;
        let found = find(&q, &part, before, results);
        Ok((q, found))
    };
    expand(&mut v, "", &mut look)?;
    given.fields = serde_json::from_value(v)
        .map_err(|e| Error::new(Code::InvalidParam, format!("a resolved query: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    fn parse(t: &str, k: Option<Kind>) -> Result<Query> {
        Query::parse(t, k, Unit::Mm, &Env::empty())
    }

    /// `t` parsed, said to be written `text`.
    fn parse_as(t: &str, text: &str) -> Result<Query> {
        let q = parse(t, None)?;
        Ok(Query {
            text: text.to_owned(),
            ..q
        })
    }

    #[test]
    fn terms_read_as_a_query() {
        assert_eq!(terms("a=[1, 2, 3], b=c  d"), ["a=[1, 2, 3]", "b=c", "d"]);
        let q = parse("type=circle radius=30mm, z=max", None).unwrap();
        assert_eq!(q.kind, Kind::Edge);
        assert_eq!(q.ty.as_deref(), Some("circle"));
        assert!((q.radius.unwrap() - 0.03).abs() < 1e-15);
        assert_eq!(q.at, [None, None, Some(Coord::Max)]);
        // A bare number is in the project's unit; a normal says faces.
        let q = parse("normal=-x x=12", None).unwrap();
        assert_eq!(q.kind, Kind::Face);
        assert_eq!(q.normal, Some(Vector3::new(-1.0, 0.0, 0.0)));
        let Some(Coord::At(x)) = q.at[0] else {
            panic!("{q:?}")
        };
        assert!((x - 0.012).abs() < 1e-15);
        // A unit after a space is its number's (#1987), and nothing else's.
        let q = parse("type=circle radius=25 mm z=1 in, x=2", None).unwrap();
        assert!((q.radius.unwrap() - 0.025).abs() < 1e-15);
        assert_eq!(q.at[1], None);
        assert_eq!(q.at[2], Some(Coord::At(0.0254)));
        assert_eq!(
            parse("edge x=1.5 mm", None),
            parse_as("edge x=1.5mm", "edge x=1.5 mm")
        );
        for t in ["edge x=1, mm", "edge x=max mm", "edge mm", "edge x=1 mm mm"] {
            let e = parse(t, None).unwrap_err();
            assert_eq!(e.details["term"], "mm", "{t}: {e}");
        }
        // A vector is made unit; the caller's kind stands.
        let q = parse("parallel=[0, 0, 2]", Some(Kind::Edge)).unwrap();
        assert_eq!(q.parallel, Some(Vector3::new(0.0, 0.0, 1.0)));
        // What doesn't read names its term.
        for (t, term) in [
            ("parallel=z", "parallel=z"),
            ("type=bogus", "type=bogus"),
            ("colour=red", "colour=red"),
            ("type=circle normal=+z", "normal=+z"),
            ("edge z=tall", "z=tall"),
            ("face normal=[1,0]", "[1,0]"),
            ("", ""),
        ] {
            let e = parse(t, None).unwrap_err();
            assert_eq!(e.code, Code::QueryInvalid, "{t}: {e}");
            assert_eq!(e.details["term"], term, "{t}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, fresh};
    use serde_json::json;

    /// The bake-off housing of #1636: an 80 mm flange and a 25 mm boss
    /// 30 mm tall on it.
    fn housing() -> (tempfile::TempDir, crate::session::Session) {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "housing"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "box", "id": "flange",
                   "params": {"x": "80", "y": "80", "z": "10"},
                   "placement": {"origin": ["-40", "-40", "0"]}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "cylinder", "id": "boss", "operation": "join",
                   "targets": ["flange"], "params": {"radius": "25", "height": "30"},
                   "placement": {"origin": ["0", "0", "10"]}}),
        )
        .unwrap();
        (dir, s)
    }

    fn matches(s: &mut crate::session::Session, flag: &str, q: &str) -> Vec<Value> {
        let v = call(s, "inspect", json!({"part": "housing", flag: q})).unwrap();
        v["matches"].as_array().unwrap().clone()
    }

    fn centres(m: &[Value]) -> Vec<String> {
        m.iter()
            .map(|e| e["centre_value"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn queries_pick_what_the_bake_off_named() {
        let (_dir, mut s) = housing();
        // Where the boss meets the flange, and its top edge.
        let m = matches(&mut s, "edges", "type=circle radius=25mm z=10mm");
        assert_eq!(centres(&m), ["(0 mm, 0 mm, 10 mm)"]);
        let m = matches(&mut s, "edges", "type=circle z=max");
        assert_eq!(centres(&m), ["(0 mm, 0 mm, 40 mm)"]);
        // The top faces, and the highest.
        assert_eq!(matches(&mut s, "faces", "type=plane normal=+z").len(), 2);
        let m = matches(&mut s, "faces", "type=plane, normal=+z, z=max");
        assert_eq!(centres(&m), ["(0 mm, 0 mm, 40 mm)"]);
        // The flange's four vertical edges, sorted by reference.
        let m = matches(&mut s, "edges", "parallel=z feature=flange");
        assert_eq!(m.len(), 4);
        let refs: Vec<&str> = m.iter().map(|e| e["reference"].as_str().unwrap()).collect();
        let mut sorted = refs.clone();
        sorted.sort();
        assert_eq!(refs, sorted);
        assert!(refs.iter().all(|r| r.starts_with("housing/flange/")));
        // A cylinder by its axis, a vector direction, a bare word.
        assert_eq!(
            matches(&mut s, "faces", "type=cylinder axis=[0,0,-2]").len(),
            1
        );
        assert_eq!(matches(&mut s, "edges", "edge feature=boss").len(), 2);
        // Nothing matches: an empty list, not an error.
        assert!(matches(&mut s, "edges", "type=circle radius=99mm").is_empty());
    }

    #[test]
    fn a_query_reads_the_parts_parameters() {
        let (_dir, mut s) = housing();
        call(
            &mut s,
            "param.set",
            json!({"part": "housing", "parameters": {"t": "10 mm"}}),
        )
        .unwrap();
        let m = matches(&mut s, "edges", "type=circle z=t");
        assert_eq!(centres(&m), ["(0 mm, 0 mm, 10 mm)"]);
    }

    #[test]
    fn a_query_reference_is_written_as_names() {
        let (dir, mut s) = housing();
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "fillet", "id": "root", "radius": "3",
                   "edges": ["query:type=circle radius=25mm z=10mm"]}),
        )
        .unwrap();
        let want = matches_before(&mut s);
        assert_eq!(v["feature"]["groups"][0]["edges"], json!([want]));
        let file =
            std::fs::read_to_string(dir.path().join("parts/housing/features/root.json")).unwrap();
        assert!(!file.contains("query:"), "{file}");
        // One query in a list stands for every match.
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "fillet", "id": "corners", "radius": "2",
                   "edges": ["query:parallel=z feature=flange"]}),
        )
        .unwrap();
        assert_eq!(
            v["feature"]["groups"][0]["edges"].as_array().unwrap().len(),
            4
        );
    }

    /// Two queries that overlap, and a name beside a query that matches
    /// it, write each name once, where it first stood (#1987). A list
    /// with no query is the caller's.
    #[test]
    fn a_name_matched_twice_is_written_once() {
        let found = |names: &[&str]| -> Vec<Match> {
            let one = |n: &&str| Match {
                reference: (*n).to_owned(),
                solid: Id::parse("b", "solid").unwrap(),
                entity: Value::Null,
            };
            names.iter().map(one).collect()
        };
        let q = Query::parse("edge", None, Unit::Mm, &Env::empty()).unwrap();
        let mut look = |text: &str, _: &str| {
            let names: &[&str] = match text {
                "ab" => &["p/b/a", "p/b/b"],
                _ => &["p/b/b", "p/b/c"],
            };
            Ok((q.clone(), found(names)))
        };
        let mut v = json!({"edges": ["p/b/c", "query:ab", "query:bc"], "skip": ["1", "1"]});
        expand(&mut v, "", &mut look).unwrap();
        assert_eq!(
            v,
            json!({"edges": ["p/b/c", "p/b/a", "p/b/b"], "skip": ["1", "1"]})
        );
    }

    /// An edit's query reads the part as the features before the one
    /// edited leave it (#1987): a later cut takes the boss's top edge
    /// away, and the query still finds it.
    #[test]
    fn an_edits_query_reads_what_stands_before_the_feature() {
        let (_dir, mut s) = housing();
        call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "fillet", "id": "top", "radius": "2",
                   "edges": ["query:type=circle radius=25 mm z=40 mm"]}),
        )
        .unwrap();
        let file = |s: &mut crate::session::Session| {
            let v = call(s, "feature.show", json!({"part": "housing", "id": "top"})).unwrap();
            v["groups"][0]["edges"].clone()
        };
        let was = file(&mut s);
        assert_eq!(was.as_array().unwrap().len(), 1);
        call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "box", "id": "lop", "operation": "cut",
                   "targets": ["flange"], "params": {"x": "80", "y": "80", "z": "20"},
                   "placement": {"origin": ["-40", "-40", "30"]}}),
        )
        .unwrap();
        // As the part ends, nothing is at 40 mm.
        assert!(matches(&mut s, "edges", "type=circle z=40mm").is_empty());
        call(
            &mut s,
            "feature.edit",
            json!({"part": "housing", "id": "top", "groups": [{"radius": "1",
                   "edges": ["query:type=circle radius=25mm z=max"]}]}),
        )
        .unwrap();
        assert_eq!(file(&mut s), was);
        let r = call(&mut s, "rebuild", json!({"part": "housing"})).unwrap();
        assert_eq!(r["parts"][0]["failed"], 0, "{r}");
    }

    #[test]
    fn one_in_a_list_refuses_ties() {
        let (_dir, mut s) = housing();
        let p = |t: &str| Query::parse(t, None, Unit::Mm, &Env::empty()).unwrap();
        assert!(p("type=circle z=max one").one);
        assert!(!p("type=circle z=max").one);
        // The flange's four vertical edges tie: one refuses them, in a list too.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "fillet", "id": "corners", "radius": "2",
                   "edges": ["query:parallel=z feature=flange one"]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ReferenceQueryAmbiguous);
        assert_eq!(e.details["pointer"], "/edges/0");
        assert_eq!(e.details["matches"].as_array().unwrap().len(), 4);
        // One match is written as its name.
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "fillet", "id": "top", "radius": "2",
                   "edges": ["query:type=circle z=max one"]}),
        )
        .unwrap();
        assert_eq!(
            v["feature"]["groups"][0]["edges"].as_array().unwrap().len(),
            1
        );
        // inspect lists every match whatever one says.
        assert_eq!(
            matches(&mut s, "edges", "parallel=z feature=flange one").len(),
            4
        );
    }

    /// The root circle's reference, as inspect gives it before the fillet.
    fn matches_before(s: &mut crate::session::Session) -> String {
        let v = call(s, "inspect", json!({"part": "housing", "feature": "boss"})).unwrap();
        let name = v["bodies"][0]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["curve"]["type"] == "circle" && e["curve"]["frame"]["origin"][2] == 0.01)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        format!("housing/flange/{name}")
    }

    #[test]
    fn queries_that_fail_say_why() {
        let (_dir, mut s) = housing();
        let add = |s: &mut crate::session::Session, fields: Value| {
            let mut p = json!({"part": "housing", "type": "sketch", "id": "on"});
            p.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            call(s, "feature.add", p).unwrap_err()
        };
        // Nothing, more than one where one is taken, and a query that
        // doesn't read.
        let e = add(&mut s, json!({"face": "query:type=plane z=99mm"}));
        assert_eq!(e.code, Code::ReferenceQueryEmpty);
        assert_eq!(e.details["pointer"], "/face");
        let e = add(&mut s, json!({"face": "query:type=plane normal=+z"}));
        assert_eq!(e.code, Code::ReferenceQueryAmbiguous);
        assert_eq!(e.details["matches"].as_array().unwrap().len(), 2);
        for (q, term) in [
            ("type=bogus", "type=bogus"),
            ("colour=red", "colour=red"),
            // The field says faces; the type says an edge.
            ("type=circle", "type=circle"),
            ("face z=tall", "z=tall"),
            ("face normal=[1,0]", "[1,0]"),
            ("", ""),
        ] {
            let e = add(&mut s, json!({"face": format!("query:{q}")}));
            assert_eq!(e.code, Code::QueryInvalid, "{q}: {e}");
            assert_eq!(e.details["term"], term, "{q}: {e}");
        }
        // A field whose name doesn't say edges or faces needs the query
        // to say: the sketch's `plane`.
        let e = add(&mut s, json!({"plane": "query:parallel=z z=max"}));
        assert_eq!(e.code, Code::QueryInvalid, "{e}");
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "housing", "type": "sketch", "id": "top", "plane": "query:face normal=+z z=max"}),
        )
        .unwrap();
        // A sketch keeps a face it was put on as its `face`.
        assert!(
            v["feature"]["face"]
                .as_str()
                .unwrap()
                .starts_with("housing/flange/"),
            "{v}"
        );
        // Inspect refuses both kinds at once.
        let e = call(
            &mut s,
            "inspect",
            json!({"part": "housing", "edges": "edge", "faces": "face"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Usage);
    }

    /// One batch builds a box and fillets its vertical edges (#1636):
    /// the fillet's query reads the box the op before it added.
    #[test]
    fn one_batch_builds_and_fillets() {
        let (_dir, mut s) = fresh();
        let v = call(
            &mut s,
            "batch",
            json!({"ops": [
                {"method": "part.create", "params": {"part": "p"}},
                {"method": "feature.add", "params": {"part": "p", "type": "box", "id": "b",
                    "params": {"x": "20", "y": "10", "z": "5"}}},
                {"method": "feature.add", "params": {"part": "p", "type": "fillet", "id": "f",
                    "radius": "1", "edges": ["query:type=line parallel=z"]}}]}),
        )
        .unwrap();
        assert_eq!(v["rebuild"]["failed"], 0, "{v}");
        let f = call(
            &mut s,
            "inspect",
            json!({"part": "p", "faces": "type=cylinder radius=1mm"}),
        )
        .unwrap();
        assert_eq!(f["count"], 4, "{f}");
    }

    /// #1665's manifold, by one `part.ensure` at width 80 and then 90:
    /// its four vertical edges filleted by a query, the same four names
    /// both times.
    #[test]
    fn the_manifold_keeps_its_fillets_through_a_width_change() {
        let (dir, mut s) = fresh();
        let ensure = |s: &mut crate::session::Session, w: &str| {
            call(
                s,
                "part.ensure",
                json!({"part": "manifold", "params": {"w": w}, "features": [
                    {"id": "stock", "type": "box", "params": {"x": "w", "y": "50 mm", "z": "24 mm"}},
                    {"id": "round", "type": "fillet", "groups": [{"radius": "2 mm",
                        "edges": ["query:type=line parallel=z feature=stock"]}]}]}),
            )
            .unwrap()
        };
        let file = || {
            std::fs::read_to_string(dir.path().join("parts/manifold/features/round.json")).unwrap()
        };
        ensure(&mut s, "80 mm");
        let at_80 = file();
        let v = ensure(&mut s, "90 mm");
        assert_eq!(v["features"]["round"], "unchanged", "{v}");
        assert_eq!(file(), at_80);
        let r = call(&mut s, "rebuild", json!({"part": "manifold"})).unwrap();
        assert_eq!(r["parts"][0]["failed"], 0, "{r}");
        let fillet = call(
            &mut s,
            "inspect",
            json!({"part": "manifold", "faces": "type=cylinder radius=2mm"}),
        )
        .unwrap();
        assert_eq!(fillet["count"], 4, "{fillet}");
    }
}
