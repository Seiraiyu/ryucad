//! References that land on another entity of the same kind after an edit
//! (#2950): two edges between the same two faces share a name but for an
//! ordinal, counted in the order a boolean makes them, so an edit that
//! adds a crossing can give the saved name to the other edge. Nothing in
//! a file says where the edge was, but the session knows where each
//! reference was at the part's last rebuild, and compares.
//!
//! **Twins** are found by shape, never by their names' ordinals: edges
//! between the same faces, vertices at the same faces, faces on the same
//! surface. Their faces are compared by name within one body.
//!
//! **The rule.** With `old` the points kept of where the entity was, and
//! `d(x)` their mean distance from the entity `x` as it is now, a twin `t`
//! is *clearly nearer* than the named entity `n` when `d(n)`, and the mean
//! distance of `n` from `old`, are at least [`FLOOR`] and [`RATIO`] times
//! `d(t)`. It must be so where `old` was,
//! and where it would be had it moved with the part, which two things
//! tell, each of which must agree if it can speak, and one must:
//! - the median move of the vertices of its faces that have no twins;
//! - the move of its faces' own axes, centres and planes, where they fix
//!   the direction from `n` to `t`.
//!
//! Where a face turned, nothing is said. Where no entity stands at `old`
//! any more, `n` is instead compared with where its twins were: it took
//! the name of one that is gone. A doubt is silent.
//!
//! **What is no harm.** A role that reads only a surface or curve, where
//! the twin lies on the same one, and a set that names both twins.

use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::doc::reference::Reference;
use crate::rebuild::{PartResult, Results};
use crate::reference::{Follow, carrier};
use crate::solid::Solids;
use ryukei::geom::{Frame, Point3, Surface, Vector3};
use ryukei::name::Name;
use ryukei::topo::{Body, EdgeId, EntityId, FaceId, VertexId};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How many times farther the named entity must be than a twin.
pub const RATIO: f64 = 4.0;
/// How far the named entity must have gone, in metres: 10 µm.
pub const FLOOR: f64 = 1e-5;
/// Steps along an edge, and edges of a face, looked at.
const STEPS: usize = 16;
const EDGES: usize = 32;
/// Vertices kept to tell how the part itself moved.
const ANCHORS: usize = 16;

/// Where a reference's entity was when it last resolved.
#[derive(Clone, Debug)]
pub struct Place {
    /// The hash of the body it was in.
    body: String,
    points: Vec<Point3>,
    /// Vertices of its faces, by name: those first in name order.
    anchors: Vec<(Name, Point3)>,
    /// Its faces that are planes, cylinders, cones, spheres or tori.
    faces: Vec<(Name, Datum)>,
    /// Where its twins were.
    twins: Vec<Vec<Vec<Point3>>>,
    /// Where it was before the last jump told of: going back there, by an
    /// undo or a put-back size, is not told.
    from: Option<Box<Place>>,
}

/// A feature's reference: the feature, its role and the reference's text.
type Key = (Id, String, String);

/// Where a part's references were, each at the last rebuild it resolved in.
#[derive(Clone, Debug, Default)]
pub struct Places(BTreeMap<Key, Place>);

/// The faces an edge or a vertex lies between, by name.
fn faces_of_edge(b: &Body, e: EdgeId) -> Vec<Name> {
    let mut out: Vec<Name> = b
        .edge_fins(e)
        .filter_map(|f| b.face(b.loop_(b.fin(f)?.loop_)?.face).map(|f| f.name))
        .collect();
    out.sort();
    out
}

fn faces_of_vertex(b: &Body, v: VertexId) -> Vec<Name> {
    let mut out: Vec<Name> = b
        .vertex_edges(v)
        .into_iter()
        .flat_map(|e| faces_of_edge(b, e))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn face_ids(b: &Body, x: EntityId) -> Vec<FaceId> {
    let names = match x {
        EntityId::Face(f) => return vec![f],
        EntityId::Edge(e) => faces_of_edge(b, e),
        EntityId::Vertex(v) => faces_of_vertex(b, v),
        _ => Vec::new(),
    };
    let names: BTreeSet<Name> = names.into_iter().collect();
    names
        .into_iter()
        .filter_map(|n| match b.by_name(n) {
            Some(EntityId::Face(f)) => Some(f),
            _ => None,
        })
        .collect()
}

fn edges_of_face(b: &Body, f: FaceId) -> BTreeSet<EdgeId> {
    b.face_loops(f)
        .flat_map(|l| b.loop_fins(l))
        .filter_map(|f| Some(b.fin(f)?.edge))
        .collect()
}

/// An edge as the points its curve passes.
fn line_of(b: &Body, e: EdgeId) -> Vec<Point3> {
    let Some(x) = b.edge(e) else {
        return Vec::new();
    };
    let Some(c) = b.curve(x.curve) else {
        return Vec::new();
    };
    let [t0, t1] = x.interval;
    (0..=STEPS)
        .map(|k| c.point(t0 + (t1 - t0) * k as f64 / STEPS as f64))
        .collect()
}

/// What an entity looks like here: lines of points, a vertex's being one.
fn lines(b: &Body, x: EntityId) -> Vec<Vec<Point3>> {
    match x {
        EntityId::Vertex(v) => b.vertex(v).map(|v| vec![v.point]).into_iter().collect(),
        EntityId::Edge(e) => vec![line_of(b, e)],
        EntityId::Face(f) => edges_of_face(b, f)
            .into_iter()
            .take(EDGES)
            .map(|e| line_of(b, e))
            .collect(),
        _ => Vec::new(),
    }
}

/// Every other entity that only an ordinal tells from `x`.
fn twins(b: &Body, x: EntityId) -> Vec<EntityId> {
    // A twin is on every face of `x`: the one of least edges is quickest.
    let sides = |f: &FaceId| b.face_loops(*f).flat_map(|l| b.loop_fins(l)).count();
    let Some(face) = face_ids(b, x).into_iter().min_by_key(sides) else {
        return Vec::new();
    };
    match x {
        EntityId::Face(f) => {
            let Some(s) = b.face(f).and_then(|f| b.surface(f.surface)) else {
                return Vec::new();
            };
            b.faces()
                .filter(|&g| g != f && b.face(g).and_then(|g| b.surface(g.surface)) == Some(s))
                .map(EntityId::Face)
                .collect()
        }
        EntityId::Edge(e) => {
            let of = faces_of_edge(b, e);
            edges_of_face(b, face)
                .into_iter()
                .filter(|&d| d != e && faces_of_edge(b, d) == of)
                .map(EntityId::Edge)
                .collect()
        }
        EntityId::Vertex(v) => {
            let of = faces_of_vertex(b, v);
            vertices_of_face(b, face)
                .into_iter()
                .filter(|&w| w != v && faces_of_vertex(b, w) == of)
                .map(EntityId::Vertex)
                .collect()
        }
        _ => Vec::new(),
    }
}

fn vertices_of_face(b: &Body, f: FaceId) -> BTreeSet<VertexId> {
    edges_of_face(b, f)
        .into_iter()
        .filter_map(|e| b.edge(e))
        .flat_map(|e| [e.start, e.end])
        .collect()
}

impl Place {
    fn of(b: &Body, hash: &str, x: EntityId, seen: &mut Seen) -> Place {
        let mut anchors: Vec<(Name, Point3)> = face_ids(b, x)
            .into_iter()
            .flat_map(|f| seen.anchors(b, hash, f))
            .collect();
        anchors.sort_by_key(|a| a.0);
        anchors.dedup_by_key(|a| a.0);
        Place {
            body: hash.to_owned(),
            points: lines(b, x).concat(),
            anchors,
            faces: face_ids(b, x)
                .into_iter()
                .filter_map(|f| {
                    let f = b.face(f)?;
                    Some((f.name, Datum::of(b.surface(f.surface)?)?))
                })
                .collect(),
            twins: twins(b, x).into_iter().map(|t| lines(b, t)).collect(),
            from: None,
        }
    }

    /// How far its vertices without twins have moved since: the median,
    /// axis by axis. None when no such vertex is left.
    fn shift(&self, b: &Body) -> Option<Vector3> {
        let moves: Vec<Vector3> = self
            .anchors
            .iter()
            .filter_map(|(n, was)| match b.by_name(*n)? {
                x @ EntityId::Vertex(v) => twins(b, x)
                    .is_empty()
                    .then(|| b.vertex(v))?
                    .map(|v| v.point - *was),
                _ => None,
            })
            .collect();
        let median = |of: fn(&Vector3) -> f64| {
            let mut v: Vec<f64> = moves.iter().map(of).collect();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        (!moves.is_empty()).then(|| Vector3::new(median(|m| m.x), median(|m| m.y), median(|m| m.z)))
    }

    /// Its faces that say where they are: then and now.
    fn held(&self, b: &Body) -> Vec<(Datum, Datum)> {
        let now = |n: Name| match b.by_name(n)? {
            EntityId::Face(f) => Datum::of(b.surface(b.face(f)?.surface)?),
            _ => None,
        };
        self.faces
            .iter()
            .filter_map(|(n, was)| Some((*was, now(*n).filter(|d| d.fixes == was.fixes)?)))
            .collect()
    }

    /// How its faces' own axes, centres and planes moved, were the move
    /// one for all. None where they don't fix it along `along`.
    fn carried(held: &[(Datum, Datum)], along: Vector3) -> Option<Vector3> {
        let mut fixed: Vec<(Vector3, f64)> = Vec::new();
        // A plane says least, and is what an edit of one tool moves: last.
        for planes in [false, true] {
            for (was, now) in held {
                if matches!(was.fixes, Fixes::Across) != planes {
                    continue;
                }
                let (f, g) = (&was.frame, &now.frame);
                let gone = g.origin() - f.origin();
                let axes = [f.z().get(), f.x().get(), f.y().get()];
                let axes = match was.fixes {
                    Fixes::Across => &axes[..1],
                    Fixes::About => &axes[1..],
                    Fixes::Centre => &axes[..],
                };
                for &a in axes {
                    let (mut rest, mut d) = (a, gone.dot(a));
                    for &(u, by) in &fixed {
                        d -= by * a.dot(u);
                        rest = rest - u * a.dot(u);
                    }
                    let len = rest.length();
                    if len > 0.1 {
                        fixed.push((rest * (1.0 / len), d / len));
                    }
                }
            }
        }
        let held = fixed
            .iter()
            .fold(along, |left, &(u, _)| left - u * along.dot(u));
        (held.length() <= 0.01 * along.length()).then(|| {
            fixed
                .iter()
                .fold(Vector3::new(0.0, 0.0, 0.0), |sum, &(u, by)| sum + u * by)
        })
    }

    /// Whether the name `now` has went to it from another: with the twin
    /// that is where the entity was, by the rule above, or none when
    /// nothing is there any more and `now` is where a twin was.
    fn jumped(&self, b: &Body, now: EntityId) -> Option<Option<EntityId>> {
        let named = lines(b, now);
        let zero = Vector3::new(0.0, 0.0, 0.0);
        let here = named.concat();
        let was = [self.points.clone()];
        let back = |by: Vector3| by * -1.0;
        // Either way about: a piece cut down to one end of itself is far
        // from most of its old points, but lies on its old place.
        let apart = |by: Vector3| off(&self.points, by, &named).min(off(&here, back(by), &was));
        let far = apart(zero);
        if far < FLOOR {
            return None;
        }
        let all: Vec<(EntityId, Vec<Vec<Point3>>)> = twins(b, now)
            .into_iter()
            .map(|t| (t, lines(b, t)))
            .collect();
        if all.is_empty() && self.twins.is_empty() {
            return None;
        }
        let held = self.held(b);
        if held.iter().any(|(was, now)| was.turned(now)) {
            return None;
        }
        let shift = self.shift(b);
        // Every way the part may have moved must agree, and one must speak.
        let agreed = |along: Vector3, clear: &dyn Fn(Vector3) -> bool| {
            let moves = [shift, Place::carried(&held, along)];
            clear(zero)
                && moves.iter().any(Option::is_some)
                && moves.into_iter().flatten().all(clear)
        };
        let to = |l: &[Vec<Point3>]| middle(&l.concat()) - middle(&here);
        let nearest = all
            .iter()
            .map(|(t, l)| (off(&self.points, zero, l), *t, l))
            .min_by(|a, c| a.0.total_cmp(&c.0).then(a.1.cmp(&c.1)));
        if let Some((near, t, l)) = nearest
            && clearly(near, far)
        {
            return agreed(to(l), &|by| clearly(off(&self.points, by, l), apart(by)))
                .then_some(Some(t));
        }
        // Nothing stands where it was: does `now` stand where a twin did?
        let (near, l) = self
            .twins
            .iter()
            .map(|l| (off(&here, zero, l), l))
            .min_by(|a, c| a.0.total_cmp(&c.0))?;
        (clearly(near, far)
            && agreed(to(&was), &|by| {
                let gone = all
                    .iter()
                    .all(|(_, l)| !clearly(off(&self.points, by, l), apart(by)));
                gone && clearly(off(&here, back(by), l), apart(by))
            }))
        .then_some(None)
    }
}

/// What a surface fixes of where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fixes {
    /// A plane: across it.
    Across,
    /// A cylinder: across its axis.
    About,
    /// A cone, sphere or torus: all of it.
    Centre,
}

/// Where a face's surface is, for the surfaces that say so.
#[derive(Clone, Copy, Debug)]
struct Datum {
    frame: Frame,
    fixes: Fixes,
}

impl Datum {
    /// Whether it turned by more than about 25°. A plane's frame may turn
    /// in the plane as the face is made anew.
    fn turned(&self, now: &Datum) -> bool {
        let apart = |a: Vector3, b: Vector3| a.dot(b) < 0.9;
        let (f, g) = (&self.frame, &now.frame);
        apart(f.z().get(), g.z().get())
            || (self.fixes != Fixes::Across && apart(f.x().get(), g.x().get()))
    }

    fn of(s: &Surface) -> Option<Datum> {
        let fixes = match s {
            Surface::Plane(_) => Fixes::Across,
            Surface::Cylinder(_) => Fixes::About,
            Surface::Cone(_) | Surface::Sphere(_) | Surface::Torus(_) => Fixes::Centre,
            _ => return None,
        };
        let frame = *s.frame()?;
        Some(Datum { frame, fixes })
    }
}

/// Whether a twin `near` metres off is clearly nearer than the named
/// entity, `far` off.
fn clearly(near: f64, far: f64) -> bool {
    far >= FLOOR && far >= RATIO * near
}

/// The mean distance of `points`, moved by `by`, from the nearest of
/// `lines`.
fn off(points: &[Point3], by: Vector3, lines: &[Vec<Point3>]) -> f64 {
    let to = |p: Point3| {
        let mut best = f64::INFINITY;
        for l in lines {
            if let [only] = l[..] {
                best = best.min((p - only).length());
            }
            for s in l.windows(2) {
                let (along, from) = (s[1] - s[0], p - s[0]);
                let len = along.dot(along);
                let t = if len > 0.0 {
                    (from.dot(along) / len).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                best = best.min((from - along * t).length());
            }
        }
        best
    };
    if points.is_empty() {
        return 0.0;
    }
    points.iter().map(|&p| to(p + by)).sum::<f64>() / points.len() as f64
}

/// What one rebuild's places share: a face's anchors, found once.
#[derive(Default)]
struct Seen(BTreeMap<(String, FaceId), Vec<(Name, Point3)>>);

impl Seen {
    fn anchors(&mut self, b: &Body, hash: &str, f: FaceId) -> Vec<(Name, Point3)> {
        self.0
            .entry((hash.to_owned(), f))
            .or_insert_with(|| {
                let mut v: Vec<(Name, Point3)> = vertices_of_face(b, f)
                    .into_iter()
                    .filter_map(|v| b.vertex(v))
                    .map(|v| (v.name, v.point))
                    .collect();
                v.sort_by_key(|a| a.0);
                v.truncate(ANCHORS);
                v
            })
            .clone()
    }
}

/// Whether the set `role` is a member of names `twin` too: two members
/// that changed places leave the set as it was.
fn in_set(f: &Feature, role: &str, r: &Reference, twin: Option<Name>) -> bool {
    let set = |role: &str| role.rsplit_once('.').map(|(set, _)| set.to_owned());
    Follow::classify(f, role) == Some(Follow::All)
        && f.references()
            .iter()
            .any(|(o, x)| set(o) == set(role) && x.feature == r.feature && Some(x.name) == twin)
}

/// Every part's places: those the last answer was given over, and those
/// of rebuilds since, which no answer has told of yet.
#[derive(Debug, Default)]
pub struct Kept {
    settled: BTreeMap<Id, Places>,
    /// By part: the revision rebuilt, its places and its warnings.
    fresh: BTreeMap<Id, (String, Places, Vec<Value>)>,
}

impl Kept {
    /// Compares `part`'s new rebuild with the places last answered over.
    pub fn rebuilt(&mut self, part: &Part, result: &PartResult) {
        let none = Places::default();
        let was = self.settled.get(&part.id).unwrap_or(&none);
        let (now, warnings) = was.next(part, result);
        self.fresh
            .insert(part.id.clone(), (part.revision.clone(), now, warnings));
    }

    /// The warnings to put in an answer, and the places it is given over.
    /// A rebuild of files since put back (a refused edit's) says nothing.
    pub fn take(&mut self, parts: &BTreeMap<Id, Part>) -> Vec<Value> {
        let mut out = Vec::new();
        for (id, (revision, now, warnings)) in std::mem::take(&mut self.fresh) {
            if parts.get(&id).is_some_and(|p| p.revision == revision) {
                out.extend(warnings);
                self.settled.insert(id, now);
            }
        }
        out
    }
}

struct Map<'a>(BTreeMap<&'a Id, &'a crate::error::Result<crate::rebuild::Output>>);

impl Results for Map<'_> {
    fn result(&self, id: &Id) -> Option<&crate::error::Result<crate::rebuild::Output>> {
        self.0.get(id).copied()
    }
}

impl Places {
    /// Where `part`'s references are in `result`, and a `reference_moved`
    /// warning for each that was clearly elsewhere in `self`, in feature
    /// order. One that doesn't resolve now keeps the place it had.
    pub fn next(&self, part: &Part, result: &PartResult) -> (Places, Vec<Value>) {
        let held: Vec<(&Id, &Feature)> = part
            .order()
            .iter()
            .filter_map(|id| Some((id, part.features.get(id)?.as_ref().ok()?)))
            .filter(|(_, f)| !f.references().is_empty())
            .collect();
        let (mut out, mut warnings) = (BTreeMap::new(), Vec::new());
        if held.is_empty() {
            return (Places(out), warnings);
        }
        let results = Map(result.features.iter().map(|(f, r)| (f, r)).collect());
        let solids = Solids::of_order(part, part.order());
        let mut seen = Seen::default();
        for (id, f) in held {
            for (role, r) in f.references() {
                let text = r.text(&part.id);
                let key = (id.clone(), role, text);
                let was = self.0.get(&key);
                let found = solids
                    .view(&r.feature, id)
                    .and_then(|read| results.result(read)?.as_ref().ok()?.solid(&r.feature))
                    .and_then(|b| Some((b, b.body.by_name(r.name)?)));
                let Some((b, now)) = found else {
                    if let Some(p) = was {
                        out.insert(key, p.clone());
                    }
                    continue;
                };
                if let Some(p) = was.filter(|p| p.body == b.hash) {
                    out.insert(key, p.clone());
                    continue;
                }
                let mut place = Place::of(&b.body, &b.hash, now, &mut seen);
                if let Some(p) = was {
                    let same = |t: EntityId| {
                        Follow::classify(f, &key.1) == Some(Follow::Carrier)
                            && carrier(&b.body, t) == carrier(&b.body, now)
                    };
                    let jump = p.jumped(&b.body, now).filter(|t| {
                        t.is_none_or(|t| !same(t) && !in_set(f, &key.1, r, b.body.name_of(t)))
                    });
                    let back = || {
                        p.from
                            .as_ref()
                            .is_some_and(|f| f.jumped(&b.body, now).is_none())
                    };
                    match jump {
                        None => place.from = p.from.clone(),
                        Some(_) if back() => {}
                        Some(twin) => {
                            let twin = twin.and_then(|t| b.body.name_of(t));
                            warnings.push(warning(&part.id, &key, now, p, &place, twin));
                            place.from = Some(Box::new(Place {
                                from: None,
                                ..p.clone()
                            }));
                        }
                    }
                }
                out.insert(key, place);
            }
        }
        (Places(out), warnings)
    }
}

/// The middle of `points`' extent: what a message says of a place.
fn middle(points: &[Point3]) -> Point3 {
    let ends = |of: fn(&Point3) -> f64| {
        let (lo, hi) = points
            .iter()
            .map(of)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            });
        (lo + hi) / 2.0
    };
    Point3::new(ends(|p| p.x), ends(|p| p.y), ends(|p| p.z))
}

fn warning(
    part: &Id,
    (feature, role, text): &Key,
    now: EntityId,
    was: &Place,
    is: &Place,
    twin: Option<Name>,
) -> Value {
    let kind = crate::reference::kind(now);
    let prefix = text.rsplit_once('/').map_or("", |(p, _)| p);
    let twin = twin.map(|t| format!("{prefix}/{t}"));
    let at = |p: &Place| {
        let m = middle(&p.points);
        json!([m.x, m.y, m.z])
    };
    let what = match &twin {
        Some(t) => format!("the one it named is {t}; refer to that to keep {feature} where it was"),
        None => "the one it named is gone, and this one took its name".to_owned(),
    };
    let mut out = json!({
        "code": "reference_moved",
        "part": part,
        "feature": feature,
        "role": role,
        "reference": text,
        "was_m": at(was),
        "now_m": at(is),
        "message": format!("{feature}: its {role} {text} is now another {kind}: {what}"),
    });
    if let Some(t) = twin {
        out["twin"] = json!(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearly_nearer_is_four_times_and_ten_microns() {
        assert!(clearly(0.0, 1e-5));
        assert!(!clearly(0.0, 9.999e-6));
        assert!(clearly(0.25e-3, 1e-3));
        assert!(!clearly(0.2501e-3, 1e-3));
    }

    #[test]
    fn points_are_measured_to_the_nearest_line() {
        let p = Point3::new;
        let line = vec![p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.0)];
        let still = Vector3::new(0.0, 0.0, 0.0);
        let at = [p(0.5, 2.0, 0.0), p(2.0, 0.0, 0.0)];
        assert_eq!(off(&at, still, std::slice::from_ref(&line)), 1.5);
        assert_eq!(
            off(&at, Vector3::new(0.0, -2.0, 0.0), &[line]),
            (5f64.sqrt()) / 2.0
        );
        assert_eq!(off(&at[..1], still, &[vec![p(0.5, 1.0, 0.0)]]), 1.0);
        assert_eq!(off(&[], still, &[]), 0.0);
    }
}
