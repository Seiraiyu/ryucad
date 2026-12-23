//! Every hole of a part, from its rebuild: each place of each hole
//! feature in each solid it cuts, and each image of one through a pattern
//! or a mirror's copy, with its spec, sizes, position, axis, depths and
//! faces by segment, in a fixed order (solid founder, feature in list
//! order, place in natural order, instance as the pattern lists them).
//! Positions and axes come from the places and the patterns' motions,
//! never fitted from faces; faces come from the solid's tip, by origin.
//! Imported bodies list no holes: recognising them is a later stage's.

use crate::doc::files::Feature;
use crate::doc::hole::Hole;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::hole::derive::Sizes;
use crate::pattern::Motion;
use crate::rebuild::{Built, PartResult, Results};
use crate::session::Session;
use crate::solid::Solids;
use ryukei::geom::{Mirror, Plane, Point3, Vector3};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// One hole.
#[derive(Clone, Debug)]
pub struct Row {
    /// `<part>/<feature>/<place>`, `<part>/<pattern>/<seed>/<place>/<i>[,<j>]`,
    /// or `<part>/<mirror>/<the source's ref without its part>`.
    pub reference: String,
    pub part: Id,
    /// The hole feature whose intent it carries.
    pub feature: Id,
    pub place: Id,
    /// The pattern and the instance, `[i]` or `[i, j]`.
    pub pattern: Option<(Id, Value)>,
    /// The mirror feature, for a mirror's copy.
    pub mirror: Option<Id>,
    pub solid: Id,
    pub spec: String,
    pub sizes: Arc<Sizes>,
    /// The mouth's centre, metres.
    pub position: Point3,
    /// Unit, into the material.
    pub axis: Vector3,
    /// Each segment's faces in the solid's tip, by name.
    pub faces: BTreeMap<String, Vec<String>>,
    /// The drill's depth to its shoulder and to its tip, and the thread's
    /// depth, in metres from the mouth.
    pub depth: (f64, f64, Option<f64>),
    /// Whether it is a left-hand thread (kept through mirrors).
    pub left: bool,
    /// The features that placed it, outermost first, `/`-joined: a
    /// hole's or a pattern's ID, prefixed by each mirror it came through
    /// (`m2/m/h`). Faces are found by it.
    pub(crate) by: String,
    /// Where its material is measured (`hole::check`): the solid as the
    /// feature that placed it saw it, and its place. A mirror's copy
    /// keeps its source's.
    pub material: Option<Material>,
    /// The other rows' references holding any of its faces, in list
    /// order: holes sharing a wall (#1463). Empty for most.
    pub shared: Vec<String>,
}

/// A hole's solid as the feature that placed it saw it, and the place,
/// for measuring the material along its axis.
#[derive(Clone, Debug)]
pub struct Material {
    pub solid: Id,
    /// The feature whose result holds that body.
    pub view: Id,
    pub position: Point3,
    pub axis: Vector3,
}

/// A hole that no face of its solid's tip is left of.
#[derive(Clone, Debug)]
pub struct Gone {
    pub reference: String,
    pub feature: Id,
    pub solid: Id,
    /// The first feature on its solid after which none of its faces is
    /// left.
    pub removed_by: Option<Id>,
}

#[derive(Clone, Debug, Default)]
pub struct Holes {
    pub rows: Vec<Row>,
    pub gone: Vec<Gone>,
    /// Each cosmetic thread (ryucad 28.B) whose faces are all still its
    /// solid's, in list order.
    pub threads: Vec<crate::thread::Thread>,
}

/// What a face's origin says about the hole it belongs to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    /// The feature that placed it: the hole, a pattern, or (prefixed) a
    /// mirror.
    by: String,
    hole: String,
    point: String,
    instance: String,
}

fn key_of(o: &Value) -> Option<(Key, String)> {
    let segment = o.get("segment")?.as_str()?.to_owned();
    let point = o.get("point")?.as_str()?.to_owned();
    let by = o.get("feature")?.as_str()?.to_owned();
    let (hole, instance) = match o.get("instance") {
        Some(i) => (o.get("seed")?.as_str()?.to_owned(), i.to_string()),
        None => (by.clone(), String::new()),
    };
    Some((
        Key {
            by,
            hole,
            point,
            instance,
        },
        segment,
    ))
}

type Faces = BTreeMap<Key, BTreeMap<String, Vec<String>>>;

/// The body a mirror (by its ID) copied, and the mirrors that body's own
/// chain holds, so a chain of mirrors is followed to the hole.
struct Source<'a> {
    body: &'a Built,
    inner: BTreeMap<String, Source<'a>>,
}

/// Each mirror of `chain` (founding the solid or joined into it) and the
/// body it copied: its solid as the mirror saw it.
fn sources_of<'a>(at: &At<'a>, chain: &[Id], depth: usize) -> BTreeMap<String, Source<'a>> {
    let mut out = BTreeMap::new();
    if depth >= 64 {
        return out;
    }
    for fid in chain {
        let Some(Ok(Feature::Mirror(m))) = at.p.features.get(fid) else {
            continue;
        };
        let Some(view) = at.solids.view(&m.solid, fid) else {
            continue;
        };
        let Some(Ok(o)) = at.result.result(view) else {
            continue;
        };
        let Some(body) = o.solid(&m.solid) else {
            continue;
        };
        let upto = upto(at.solids, &m.solid, view);
        out.insert(
            fid.to_string(),
            Source {
                body,
                inner: sources_of(at, upto, depth + 1),
            },
        );
    }
    out
}

/// `solid`'s chain up to and including `view`.
fn upto<'a>(solids: &'a Solids, solid: &Id, view: &Id) -> &'a [Id] {
    let chain = solids.chain(solid).unwrap_or_default();
    chain
        .iter()
        .position(|f| f == view)
        .map_or(&[][..], |i| &chain[..=i])
}

/// The hole a face's origin belongs to, and its segment: a mirror's copy
/// (`{feature: m, mirror_of: n}`) through the face `n` of the body `m`
/// copied, as far as a chain of mirrors goes.
fn key_through(o: &Value, sources: &BTreeMap<String, Source>) -> Option<(Key, String)> {
    match (
        o.get("mirror_of").and_then(Value::as_str),
        o.get("feature").and_then(Value::as_str),
    ) {
        (Some(n), Some(m)) => {
            let src = sources.get(m)?;
            let (mut k, segment) = key_through(src.body.origins.get(n)?, &src.inner)?;
            k.by = format!("{m}/{}", k.by);
            Some((k, segment))
        }
        _ => key_of(o),
    }
}

/// Faces of `b` by the hole they belong to and their segment.
fn faces_by_key(b: &Built, sources: &BTreeMap<String, Source>) -> Faces {
    let mut out: Faces = BTreeMap::new();
    for f in b.body.faces() {
        let name = b.body.face(f).expect("a face of the body").name.to_string();
        let Some(o) = b.origins.get(&name) else {
            continue;
        };
        if let Some((k, segment)) = key_through(o, sources) {
            out.entry(k)
                .or_default()
                .entry(segment)
                .or_default()
                .push(name);
        }
    }
    out
}

/// The part's holes at the working files (`rev` none) or a revision;
/// the working files' are cached with the part's rebuild.
pub fn list(session: &mut Session, part: &Id, rev: Option<&str>) -> Result<Arc<Holes>> {
    let (_, session) = session.at(rev)?;
    // The rows read the features' own fields (a spec, a thread's depth)
    // as well as the bodies, and an edit may leave every body as it was
    // (a through bore made through_all): the key holds both.
    let hash = key(session, part)?;
    let p = session.project().part(part)?.clone();
    if let Some((h, holes)) = session.store().holes.get(part)
        && *h == hash
    {
        return Ok(Arc::clone(holes));
    }
    let unit = session.project().manifest.default_unit;
    let result = session.rebuilt(part)?;
    let holes = Arc::new(build(&p, result, unit)?);
    session.put_holes(part.clone(), hash, Arc::clone(&holes));
    Ok(holes)
}

/// What `list` caches `part`'s working holes by: its rebuild's hash and
/// its features' inputs.
pub(crate) fn key(session: &mut Session, part: &Id) -> Result<String> {
    let p = session.project().part(part)?.clone();
    Ok(format!("{}:{}", session.rebuilt(part)?.hash, inputs(&p)))
}

/// BLAKE3 of the part's feature list and each feature's file, canonical.
fn inputs(p: &Part) -> String {
    let mut h = blake3::Hasher::new();
    for fid in p.order() {
        h.update(fid.as_str().as_bytes());
        h.update(&[0]);
        if let Some(Ok(f)) = p.features.get(fid) {
            h.update(crate::doc::canonical::to_string(&f.to_json()).as_bytes());
        }
        h.update(&[0]);
    }
    h.finalize().to_hex()[..32].to_owned()
}

/// The holes of part `p` as `result` built it: what [`list`] caches for
/// the working files, built for a node the session doesn't cache (a
/// release's, an export's).
pub fn of(p: &Part, result: &PartResult, unit: crate::units::Unit) -> Result<Holes> {
    build(p, result, unit)
}

/// The part's holes at `rev`, as drawings and exports read them: the
/// working files' through [`list`] (cached with the rebuild), a release's
/// or another project's from its node, built again.
pub fn at(session: &mut Session, part: &Id, rev: &crate::doc::assembly::Rev) -> Result<Arc<Holes>> {
    if *rev == crate::doc::assembly::Rev::Working {
        return list(session, part, None);
    }
    let unit = session.project().manifest.default_unit;
    let (p, result, _) = session.node(part, rev)?;
    Ok(Arc::new(of(&p, &result, unit)?))
}

fn build(p: &Part, result: &PartResult, unit: crate::units::Unit) -> Result<Holes> {
    let solids = Solids::of(p);
    let mut rows: Vec<Row> = Vec::new();
    let mut gone = Vec::new();
    for (solid, tip) in solids.tips() {
        let Some(Ok(out)) = result.result(tip) else {
            continue;
        };
        let Some(b) = out.solid(solid) else {
            continue;
        };
        let chain = solids.chain(solid).unwrap_or_default();
        let at = At {
            p,
            result,
            solids: &solids,
            unit,
        };
        let (r, g) = rows_at(&at, solid, chain, b, 0)?;
        rows.extend(r);
        gone.extend(g);
    }
    // Rows holding a face in common share it (#1463).
    let mut holding: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        for n in r.faces.values().flatten() {
            let at = holding.entry((r.solid.as_str(), n.as_str())).or_default();
            if !at.contains(&i) {
                at.push(i);
            }
        }
    }
    let mut shared: Vec<Vec<usize>> = vec![Vec::new(); rows.len()];
    for at in holding.values().filter(|at| at.len() > 1) {
        for &i in at {
            for &j in at {
                if i != j && !shared[i].contains(&j) {
                    shared[i].push(j);
                }
            }
        }
    }
    let refs: Vec<String> = rows.iter().map(|r| r.reference.clone()).collect();
    for (r, mut with) in rows.iter_mut().zip(shared) {
        with.sort_unstable();
        r.shared = with.into_iter().map(|j| refs[j].clone()).collect();
    }
    // Cosmetic threads, as data beside the holes.
    let mut threads = Vec::new();
    for fid in p.order() {
        let Some(Ok(crate::rebuild::Output::Thread(c))) = result.result(fid) else {
            continue;
        };
        if alive(&c.thread, &solids, result) {
            threads.push(c.thread.clone());
        }
    }
    // A component's threads (ryucad 46.D), as cosmetic threads.
    for fid in p.order() {
        let Some(Ok(crate::doc::files::Feature::Component(c))) = p.features.get(fid) else {
            continue;
        };
        let Some(Ok(crate::rebuild::Output::Solids(m))) = result.result(fid) else {
            continue;
        };
        let Some((_, built)) = m.solids.first() else {
            continue;
        };
        for t in crate::component::threads(p, fid, c, built)? {
            if alive(&t, &solids, result) {
                threads.push(t);
            }
        }
    }
    Ok(Holes {
        rows,
        gone,
        threads,
    })
}

/// What [`rows_at`] reads.
struct At<'a> {
    p: &'a Part,
    result: &'a PartResult,
    solids: &'a Solids,
    unit: crate::units::Unit,
}

/// The holes of `solid` with `chain` the features it has had so far and
/// `b` its body after them, and those gone: each feature's places in the
/// chain's order, a mirror's (founding the solid or joined into it) its
/// source's holes as they were when it copied them, reflected.
fn rows_at(
    at: &At,
    solid: &Id,
    chain: &[Id],
    b: &Built,
    depth: usize,
) -> Result<(Vec<Row>, Vec<Gone>)> {
    let At {
        p, result, unit, ..
    } = *at;
    let sources = sources_of(at, chain, depth);
    let faces = faces_by_key(b, &sources);
    // Faces on a row's drill are its too, whatever origin they carry: a
    // bore it threads, a wall another hole re-cut (#1463).
    let bores = crate::hole::bore::Cylinders::of(b);
    let mut rows: Vec<Row> = Vec::new();
    let mut gone = Vec::new();
    for (k, fid) in chain.iter().enumerate() {
        let Some(Ok(f)) = p.features.get(fid) else {
            continue;
        };
        let placed = match f {
            Feature::Mirror(m) if depth < 64 => mirrored(at, fid, m, depth)?,
            _ => places(p, fid, f, result, unit)?,
        };
        for mut row in placed {
            row.solid = solid.clone();
            if row.mirror.is_none()
                && let Some(view) = k.checked_sub(1).map(|i| &chain[i])
            {
                row.material = Some(Material {
                    solid: solid.clone(),
                    view: view.clone(),
                    position: row.position,
                    axis: row.axis,
                });
            }
            let key = row_key(&row);
            let mut segments = faces.get(&key).cloned().unwrap_or_default();
            let tip = if row.depth.1.is_finite() {
                row.depth.1
            } else {
                f64::INFINITY
            };
            let [lo, hi] = crate::hole::bore::takes(&row.sizes);
            for x in bores.coaxial(row.position, row.axis, tip) {
                if !(lo..=hi).contains(&x.diameter)
                    || segments.values().flatten().any(|n| *n == x.name)
                {
                    continue;
                }
                segments
                    .entry(drill_segment(&row, x.span.0).to_owned())
                    .or_default()
                    .push(x.name);
            }
            if segments.is_empty() {
                gone.push(Gone {
                    removed_by: removed_by(result, &chain[k + 1..], solid, &key, &sources),
                    reference: row.reference,
                    feature: row.feature,
                    solid: solid.clone(),
                });
            } else {
                row.faces = segments;
                if row.mirror.is_none() {
                    measure(b, &mut row);
                }
                rows.push(row);
            }
        }
    }
    Ok((rows, gone))
}

/// A mirror's copies of its source's holes, as they were when it copied
/// them (its solid's chain up to the mirror's view), reflected; their
/// faces are found through [`Source`].
fn mirrored(at: &At, fid: &Id, m: &crate::doc::body::Mirror, depth: usize) -> Result<Vec<Row>> {
    let At {
        p, result, solids, ..
    } = *at;
    let Some(view) = solids.view(&m.solid, fid) else {
        return Ok(Vec::new());
    };
    let Some(Ok(o)) = result.result(view) else {
        return Ok(Vec::new());
    };
    let Some(src) = o.solid(&m.solid) else {
        return Ok(Vec::new());
    };
    let plane = crate::pattern::mirror_plane(p, fid, &m.plane, result)?;
    let (src_rows, _) = rows_at(at, &m.solid, upto(solids, &m.solid, view), src, depth + 1)?;
    Ok(src_rows
        .into_iter()
        .map(|r| {
            let tail = r
                .reference
                .split_once('/')
                .map_or(r.reference.as_str(), |x| x.1)
                .to_owned();
            Row {
                reference: format!("{}/{fid}/{tail}", p.id),
                mirror: Some(fid.clone()),
                by: format!("{fid}/{}", r.by),
                position: reflect_point(&plane, r.position),
                axis: reflect_vector(&plane, r.axis),
                faces: BTreeMap::new(),
                ..r
            }
        })
        .collect())
}

impl Row {
    /// `tapped`, `clearance`, `fitted` or `plain`.
    pub fn kind(&self) -> &'static str {
        if self.sizes.thread.is_some() {
            "tapped"
        } else if ["CBORE ", "CSK ", "CDRILL ", "SPOTFACE ", "CLEAR "]
            .iter()
            .any(|w| self.spec.starts_with(w))
        {
            "clearance"
        } else if self.sizes.fit.is_some() {
            "fitted"
        } else {
            "plain"
        }
    }

    /// A face's reference, `<part>/<solid>/<name>`.
    fn face_ref(&self, name: &str) -> String {
        format!("{}/{}/{name}", self.part, self.solid)
    }

    pub fn to_json(&self, unit: crate::units::Unit) -> Value {
        let face = |names: &Vec<String>| -> Value {
            let refs: Vec<String> = names.iter().map(|n| self.face_ref(n)).collect();
            match refs.as_slice() {
                [one] => json!(one),
                _ => json!(refs),
            }
        };
        let faces: serde_json::Map<String, Value> = self
            .faces
            .iter()
            .map(|(k, n)| (k.clone(), face(n)))
            .collect();
        let mut v = json!({
            "ref": self.reference,
            "spec": self.spec,
            "type": self.kind(),
            "position": crate::measure::point(self.position, unit),
            "axis": [self.axis.x, self.axis.y, self.axis.z],
            "sizes": self.sizes.to_json(),
            "depth": {"drill": self.depth.0, "tip": self.depth.1, "thread": self.depth.2},
            "faces": faces,
            "feature": self.feature,
            "solid": self.solid,
        });
        if let Some((p, i)) = &self.pattern {
            v["pattern"] = json!({"feature": p, "seed": self.feature, "instance": i});
        }
        if let Some(m) = &self.mirror {
            v["mirror_of"] = json!(m);
        }
        if let Some(t) = crate::thread::of_row(self) {
            v["thread"] = t.to_json();
        }
        // Only where holes share a face: every other row keeps its bytes.
        if !self.shared.is_empty() {
            v["shared"] = json!(self.shared);
        }
        v
    }

    /// Its line of `holes --csv`.
    fn csv(&self) -> String {
        let n = crate::measure::number;
        let field = |s: &str| {
            if s.contains([',', '"', '\n']) {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_owned()
            }
        };
        let (pattern, instance) = match &self.pattern {
            Some((p, i)) => (
                p.to_string(),
                i.as_array()
                    .map(|a| a.iter().map(Value::to_string).collect::<Vec<_>>().join(";"))
                    .unwrap_or_default(),
            ),
            None => (String::new(), String::new()),
        };
        [
            field(&self.reference),
            field(&self.spec),
            self.kind().to_owned(),
            n(self.position.x),
            n(self.position.y),
            n(self.position.z),
            n(self.axis.x),
            n(self.axis.y),
            n(self.axis.z),
            n(self.sizes.drill.si),
            n(self.depth.0),
            self.depth.2.map(n).unwrap_or_default(),
            self.feature.to_string(),
            pattern,
            instance,
            self.mirror.as_ref().map(Id::to_string).unwrap_or_default(),
            self.solid.to_string(),
        ]
        .join(",")
    }
}

impl Holes {
    /// Every hole a face (by name, in `solid`) belongs to, with its
    /// segment, in list order: more than one where holes share a wall
    /// (#1463).
    pub fn of_face(&self, solid: &str, name: &str) -> Vec<(&Row, &str)> {
        self.rows
            .iter()
            .filter(|r| r.solid.as_str() == solid)
            .filter_map(|r| {
                r.faces
                    .iter()
                    .find(|(_, n)| n.iter().any(|x| x == name))
                    .map(|(s, _)| (r, s.as_str()))
            })
            .collect()
    }

    pub fn by_ref(&self, reference: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.reference == reference)
    }
}

/// The part `text` names when it reads as a hole reference rather than
/// an entity's: its last part is no entity name (32 hex digits), and its
/// feature is a hole, a pattern or a mirror of a part (not an assembly).
pub fn is_ref(session: &Session, text: &str) -> Option<Id> {
    let parts: Vec<&str> = text.split('/').collect();
    let [part, feature, .., last] = parts.as_slice() else {
        return None;
    };
    if parts.len() < 3 || (last.len() == 32 && last.bytes().all(|b| b.is_ascii_hexdigit())) {
        return None;
    }
    let pid = Id::parse(part, "part").ok()?;
    let fid = Id::parse(feature, "feature").ok()?;
    let p = session.project().part(&pid).ok()?;
    match p.features.get(&fid)? {
        Ok(Feature::Hole(_) | Feature::Pattern(_) | Feature::Mirror(_)) => Some(pid),
        _ => None,
    }
}

/// The face references of the hole `text` names, if it names one: what
/// `select` and `highlight` take for a hole.
pub fn face_refs(session: &mut Session, text: &str) -> Result<Option<Vec<String>>> {
    let Some(pid) = is_ref(session, text) else {
        return Ok(None);
    };
    let holes = list(session, &pid, None)?;
    let row = holes.by_ref(text).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{pid} has no hole {text}")).with("ref", text)
    })?;
    Ok(Some(
        row.faces
            .values()
            .flatten()
            .map(|n| row.face_ref(n))
            .collect(),
    ))
}

/// What `inspect` and `measure` add for a face of a hole: `hole` (the
/// first holding it: its ref, segment and spec), `holes` (all, when more
/// than one) and, on its wall, `thread`. Nothing when the
/// part's holes can't be listed.
pub fn face_note(session: &mut Session, part: &Id, solid: &str, name: &str) -> Option<Value> {
    let holes = list(session, part, None).ok()?;
    let found = holes.of_face(solid, name);
    let Some(&(row, segment)) = found.first() else {
        // A cosmetic thread's face.
        let face = format!("{part}/{solid}/{name}");
        let t = holes.threads.iter().find(|t| t.faces.contains(&face))?;
        return Some(json!({"thread": t.to_json()}));
    };
    let mut v = json!({"hole": {"ref": row.reference, "segment": segment, "spec": row.spec}});
    // A shared wall: every hole holding it (#1463).
    if found.len() > 1 {
        v["holes"] = json!(
            found
                .iter()
                .map(|(r, s)| json!({"ref": r.reference, "segment": s, "spec": r.spec}))
                .collect::<Vec<_>>()
        );
    }
    if segment == "wall"
        && let Some(t) = crate::thread::of_row(row)
    {
        v["thread"] = t.to_json();
    }
    Some(v)
}

/// `holes --csv`'s header.
const CSV_HEADER: &str = "ref,spec,type,x_m,y_m,z_m,axis_x,axis_y,axis_z,drill_m,depth_m,thread_depth_m,feature,pattern,instance,mirror_of,solid";

impl Gone {
    pub fn to_json(&self) -> Value {
        json!({"ref": self.reference, "feature": self.feature, "solid": self.solid,
               "removed_by": self.removed_by})
    }
}

/// `holes.list`: a part's holes as rows, CSV or groups by spec, or one
/// by its reference; `solid` keeps one solid's.
pub fn request(
    session: &mut Session,
    part: &str,
    solid: Option<&str>,
    csv: bool,
    group: bool,
    reference: Option<&str>,
    rev: Option<&str>,
) -> Result<Value> {
    let pid = Id::parse(part, "part")?;
    let unit = session.project().manifest.default_unit;
    let holes = list(session, &pid, rev)?;
    let mut rows: Vec<&Row> = holes
        .rows
        .iter()
        .filter(|r| solid.is_none_or(|s| r.solid.as_str() == s))
        .collect();
    if let Some(want) = reference {
        rows.retain(|r| r.reference == want);
        if rows.is_empty() {
            let e =
                Error::new(Code::NotFound, format!("{part} has no hole {want}")).with("ref", want);
            return Err(match holes.gone.iter().find(|g| g.reference == want) {
                Some(g) => Error::new(
                    Code::NotFound,
                    match &g.removed_by {
                        Some(by) => format!("hole {want} is gone: {by} took it away"),
                        None => format!("hole {want} is gone"),
                    },
                )
                .with("ref", want)
                .with("removed_by", &g.removed_by),
                None => e,
            });
        }
    }
    if group {
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for r in &rows {
            match groups.iter_mut().find(|(s, _)| *s == r.spec) {
                Some((_, refs)) => refs.push(r.reference.clone()),
                None => groups.push((r.spec.clone(), vec![r.reference.clone()])),
            }
        }
        let groups: Vec<Value> = groups
            .into_iter()
            .map(|(spec, refs)| json!({"spec": spec, "count": refs.len(), "refs": refs}))
            .collect();
        return Ok(json!({"groups": groups}));
    }
    if csv {
        let mut text = String::from(CSV_HEADER);
        text.push('\n');
        for r in &rows {
            text.push_str(&r.csv());
            text.push('\n');
        }
        return Ok(json!({"csv": text}));
    }
    let gone: Vec<Value> = holes
        .gone
        .iter()
        .filter(|g| solid.is_none_or(|s| g.solid.as_str() == s))
        .filter(|g| reference.is_none_or(|r| g.reference == r))
        .map(Gone::to_json)
        .collect();
    let mut v = json!({
        "holes": rows.iter().map(|r| r.to_json(unit)).collect::<Vec<_>>(),
        "gone": gone,
    });
    // Cosmetic threads only when there are some: every other answer keeps
    // its bytes.
    let threads: Vec<Value> = holes
        .threads
        .iter()
        .filter(|t| solid.is_none_or(|s| t.faces.iter().any(|f| f.split('/').nth(1) == Some(s))))
        .map(crate::thread::Thread::to_json)
        .collect();
    if !threads.is_empty() && reference.is_none() {
        v["threads"] = json!(threads);
    }
    // Every length in the unit too (#1637); `Row::to_json`, which the
    // hole_specs golden hashes, is left as it is.
    crate::measure::with_units(&mut v, unit, HOLE_LENGTHS);
    Ok(v)
}

/// The keys of a `holes` answer that hold metres under a plain name
/// (#1637): depths, and threads' sizes and ends. `thread` is also a row's
/// thread object, which `with_units` leaves alone.
pub(crate) const HOLE_LENGTHS: &[&str] = &[
    "drill", "tip", "thread", "major", "minor", "pitch", "lead", "mouth", "end",
];

fn row_key(r: &Row) -> Key {
    let instance = r
        .pattern
        .as_ref()
        .map(|(_, i)| i.to_string())
        .unwrap_or_default();
    Key {
        by: r.by.clone(),
        hole: r.feature.to_string(),
        point: r.place.to_string(),
        instance,
    }
}

/// The first of `later` whose body of `solid` no longer has the hole
/// `key`; a mirror's copies are found through `sources`, the bodies the
/// mirrors copied, as [`faces_by_key`] finds them.
fn removed_by(
    result: &PartResult,
    later: &[Id],
    solid: &Id,
    key: &Key,
    sources: &BTreeMap<String, Source>,
) -> Option<Id> {
    later
        .iter()
        .find(|f| {
            let Some(Ok(out)) = result.result(f) else {
                return false;
            };
            out.solid(solid)
                .is_some_and(|b| !faces_by_key(b, sources).contains_key(key))
        })
        .cloned()
}

/// The segment a face on a row's drill is (#1463): `drill_wall` when the
/// hole is blind, its thread stops short of its drill and the face starts
/// at or below the thread's end, as the hole's own tool names them; else
/// `wall`.
fn drill_segment(row: &Row, from: f64) -> &'static str {
    match row.depth.2 {
        Some(t)
            if t.is_finite()
                && row.depth.0.is_finite()
                && t < row.depth.0
                && from >= t - ryukei::tol::LINEAR_RESOLUTION =>
        {
            "drill_wall"
        }
        _ => "wall",
    }
}

fn reflect_point(plane: &Plane, p: Point3) -> Point3 {
    Mirror::in_plane_of(plane.frame()).apply_point(p)
}

fn reflect_vector(plane: &Plane, v: Vector3) -> Vector3 {
    Mirror::in_plane_of(plane.frame()).apply_vector(v)
}

/// The faces sharing an edge with `face`, through its loops' fins.
pub(crate) fn neighbours(
    body: &ryukei::topo::Body,
    face: ryukei::topo::FaceId,
) -> Vec<ryukei::topo::FaceId> {
    let mut out = Vec::new();
    for l in body.face_loops(face) {
        for fin in body.loop_fins(l) {
            let Some(e) = body.fin(fin).map(|f| f.edge) else {
                continue;
            };
            for g in body.edge_fins(e) {
                if let Some(f) = body
                    .fin(g)
                    .and_then(|x| body.loop_(x.loop_))
                    .map(|l| l.face)
                    && f != face
                    && !out.contains(&f)
                {
                    out.push(f);
                }
            }
        }
    }
    out
}

/// The names of the faces on either side of edge `e`, through its fins.
pub(crate) fn edge_face_names(body: &ryukei::topo::Body, e: ryukei::topo::EdgeId) -> Vec<String> {
    body.edge_fins(e)
        .filter_map(|f| body.fin(f))
        .filter_map(|f| body.loop_(f.loop_))
        .filter_map(|l| body.face(l.face))
        .map(|f| f.name.to_string())
        .collect()
}

/// A through or up-to hole's depths, from its faces: the deepest of its
/// walls' vertices along its axis.
fn measure(b: &Built, row: &mut Row) {
    if row.depth.0.is_finite() {
        return;
    }
    let mut deepest = f64::NEG_INFINITY;
    let walls = ["wall", "drill_wall"]
        .iter()
        .filter_map(|s| row.faces.get(*s))
        .flatten();
    let walls: Vec<&String> = walls.collect();
    for f in b.body.faces() {
        let name = b.body.face(f).expect("a face of the body").name.to_string();
        if !walls.contains(&&name) {
            continue;
        }
        for l in b.body.face_loops(f) {
            for fin in b.body.loop_fins(l) {
                if let Some(v) = b.body.fin_start(fin).and_then(|v| b.body.vertex(v)) {
                    deepest = deepest.max((v.point - row.position).dot(row.axis));
                }
            }
        }
    }
    if deepest.is_finite() {
        let full = row.depth.2.is_none_or(|t| !t.is_finite());
        row.depth.0 = deepest;
        row.depth.1 = deepest;
        if row.sizes.thread.is_some() && full {
            row.depth.2 = Some(deepest);
        }
    }
}

/// The holes a feature places, before their faces are found: a hole's
/// places, a pattern's instances of its hole seeds.
fn places(
    p: &Part,
    fid: &Id,
    f: &Feature,
    result: &PartResult,
    unit: crate::units::Unit,
) -> Result<Vec<Row>> {
    match f {
        Feature::Hole(h) => own(p, fid, h, result, unit),
        Feature::Pattern(x) => {
            let mut out = Vec::new();
            let motions = crate::pattern::motions(p, fid, x, result)?;
            for seed in &x.features {
                let Some(Ok(Feature::Hole(h))) = p.features.get(seed) else {
                    continue;
                };
                let seeds = own(p, seed, h, result, unit)?;
                for (ij, m) in &motions {
                    let instance = crate::rebuild::instance_json(x, *ij);
                    let tail = instance
                        .as_array()
                        .expect("an array")
                        .iter()
                        .map(Value::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    for s in &seeds {
                        let mut r = s.clone();
                        r.reference = format!("{}/{fid}/{seed}/{}/{tail}", p.id, s.place);
                        r.pattern = Some((fid.clone(), instance.clone()));
                        r.by = fid.to_string();
                        match m {
                            Motion::Rigid(t) => {
                                r.position = t.apply_point(s.position);
                                r.axis = t.apply_vector(s.axis);
                            }
                            Motion::Mirror(plane) => {
                                r.position = reflect_point(plane, s.position);
                                r.axis = reflect_vector(plane, s.axis);
                            }
                        }
                        out.push(r);
                    }
                }
            }
            Ok(out)
        }
        _ => Ok(Vec::new()),
    }
}

/// A hole feature's own places.
fn own(
    p: &Part,
    fid: &Id,
    h: &Hole,
    result: &PartResult,
    unit: crate::units::Unit,
) -> Result<Vec<Row>> {
    let sizes = Arc::new(
        crate::hole::derive::derive(h, p.hole_standards.as_deref())
            .map_err(crate::hole::derive::at_rebuild)?,
    );
    let places = crate::hole::mouths(p, fid, h, result)?;
    let spec = crate::hole::spec::canonical(h, unit);
    let (shoulder, tip) = crate::hole::depths(h, &sizes);
    let thread = sizes
        .thread
        .as_ref()
        .map(|t| t.depth.as_ref().map_or(shoulder, |d| d.si));
    Ok(places
        .into_iter()
        .map(|(point, at, axis)| Row {
            reference: format!("{}/{fid}/{point}", p.id),
            part: p.id.clone(),
            feature: fid.clone(),
            place: point,
            pattern: None,
            mirror: None,
            solid: fid.clone(),
            spec: spec.clone(),
            sizes: Arc::clone(&sizes),
            position: at,
            axis,
            faces: BTreeMap::new(),
            depth: (shoulder, tip, thread),
            left: h.thread.as_ref().is_some_and(|t| t.left),
            by: fid.to_string(),
            material: None,
            shared: Vec::new(),
        })
        .collect())
}

/// Whether each of a thread's faces (`<part>/<solid>/<name>`) is still
/// on its solid's tip.
fn alive(
    t: &crate::thread::Thread,
    solids: &crate::solid::Solids,
    result: &crate::rebuild::PartResult,
) -> bool {
    t.faces.iter().all(|f| {
        let mut it = f.splitn(3, '/');
        let (_, solid, name) = (it.next(), it.next(), it.next());
        let (Some(solid), Some(name)) = (solid, name) else {
            return false;
        };
        solids
            .tips()
            .find(|(s, _)| s.as_str() == solid)
            .and_then(|(s, tip)| result.result(tip)?.as_ref().ok()?.solid(s).cloned())
            .is_some_and(|b| {
                b.body
                    .faces()
                    .any(|x| b.body.face(x).is_some_and(|x| x.name.to_string() == name))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hole::tests::{drilled, put};
    use crate::testing::call;
    use serde_json::json;

    fn id(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    #[test]
    fn a_fills_instances_are_rows_with_signed_indices() {
        // The Ø2 seed at (10, 10) and columns 4.6 mm apart: [-1, 0] at
        // x = 5.4 mm.
        let (_dir, mut s, top) = crate::pattern::fill::tests::plate(2.0);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "pattern", "id": "f",
                   "features": ["h"], "form": "fill", "face": format!("p/b/{top}"),
                   "direction": "x", "spacing": 4.6, "spacing2": 50}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let back = holes
            .rows
            .iter()
            .find(|r| r.reference == "p/f/h/p1/-1,0")
            .unwrap_or_else(|| {
                panic!(
                    "{:?}",
                    holes.rows.iter().map(|r| &r.reference).collect::<Vec<_>>()
                )
            });
        assert!((back.position - Point3::new(0.0054, 0.010, 0.010)).length() < 1e-12);
        assert_eq!(
            back.pattern.as_ref().map(|(_, i)| i.clone()),
            Some(json!([-1, 0]))
        );
        assert!(back.faces.contains_key("wall"), "{:?}", back.faces);
    }

    #[test]
    fn a_fill_repeats_holes_only() {
        let (_dir, mut s, top) = crate::pattern::fill::tests::plate(5.0);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "boss",
                   "operation": "join", "targets": ["b"], "params": {"x": 2, "y": 2, "z": 12}}),
        )
        .unwrap();
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "pattern", "id": "f",
                   "features": ["boss"], "form": "fill", "face": format!("p/b/{top}"),
                   "spacing": 20}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ReferenceWrongKind, "{e:?}");
    }

    #[test]
    fn holes_at_places_and_their_patterns_are_rows() {
        let (_dir, mut s, _) = crate::hole::place::tests::part();
        crate::hole::tests::put_at(
            &mut s,
            "h",
            json!({"form": "simple", "diameter": "2 mm", "depth": "through_next",
                   "far": {"countersink": {"diameter": "3 mm", "angle": "90 deg"}},
                   "places": {"a": {"at": {"feature": "pt"}}}}),
        );
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "pattern", "id": "row",
                   "features": ["h"], "direction": "x", "spacing": 6, "count": 2}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let refs: Vec<&str> = holes.rows.iter().map(|r| r.reference.as_str()).collect();
        assert_eq!(refs, ["p/h/a", "p/row/h/a/1"]);
        assert!((holes.rows[1].position - Point3::new(0.011, 0.005, 0.005)).length() < 1e-12);
        assert!((holes.rows[1].axis - Vector3::new(0.0, 0.0, -1.0)).length() < 1e-15);
        assert!(
            holes
                .rows
                .iter()
                .all(|r| r.faces.contains_key("far_countersink")),
            "{:?}",
            holes.rows.iter().map(|r| &r.faces).collect::<Vec<_>>()
        );
    }

    fn tapped(s: &mut Session) {
        put(
            s,
            "h",
            json!({"format": 23, "points": ["p1", "p2"], "form": "simple",
                   "thread": {"standard": "iso_metric", "size": "M2", "depth": "2 mm"},
                   "depth": {"blind": "3 mm"}, "bottom": {"drill": "118 deg"}}),
        );
    }

    #[test]
    fn holes_at_the_working_files_are_the_listed_ones_and_of_builds_them_again() {
        let (_dir, mut s) = drilled();
        tapped(&mut s);
        let p = id("p");
        let listed = list(&mut s, &p, None).unwrap();
        let at = super::at(&mut s, &p, &crate::doc::assembly::Rev::Working).unwrap();
        assert!(
            Arc::ptr_eq(&listed, &at),
            "the working files' holes are the cached ones"
        );
        let part = s.project().part(&p).unwrap().clone();
        let result = s.rebuilt(&p).unwrap().clone();
        let unit = s.project().manifest.default_unit;
        let again = of(&part, &result, unit).unwrap();
        let rows = |h: &Holes| -> Vec<(String, String, BTreeMap<String, Vec<String>>)> {
            h.rows
                .iter()
                .map(|r| (r.reference.clone(), r.spec.clone(), r.faces.clone()))
                .collect()
        };
        assert_eq!(rows(&again), rows(&listed));
    }

    #[test]
    fn every_hole_its_patterns_make() {
        let (_dir, mut s) = drilled();
        tapped(&mut s);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "pattern", "id": "row",
                   "features": ["h"], "direction": "y", "spacing": 3, "count": 2}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let refs: Vec<&str> = holes.rows.iter().map(|r| r.reference.as_str()).collect();
        assert_eq!(refs, ["p/h/p1", "p/h/p2", "p/row/h/p1/1", "p/row/h/p2/1"]);
        let r = &holes.rows[2];
        assert_eq!(r.spec, "M2x0.4-6H 2 DEEP, DRILL 3 DEEP 118DEG");
        assert!((r.position - Point3::new(0.010, 0.008, 0.005)).length() < 1e-12);
        assert!((r.axis - Vector3::new(0.0, 0.0, -1.0)).length() < 1e-15);
        assert_eq!(
            r.pattern.as_ref().map(|(p, i)| (p.as_str(), i.clone())),
            Some(("row", json!([1])))
        );
        assert_eq!(
            r.faces.keys().collect::<Vec<_>>(),
            ["drill_wall", "tip", "wall"]
        );
        assert_eq!(r.depth.0, 0.003);
        assert_eq!(r.depth.2, Some(0.002));
        assert!(holes.gone.is_empty());
        // Cached until the part rebuilds differently.
        let again = list(&mut s, &id("p"), None).unwrap();
        assert!(Arc::ptr_eq(&holes, &again));
        // A later cut through a hole takes it away: it is listed as gone.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "cut",
                   "operation": "cut", "targets": ["b"], "params": {"x": 6, "y": 4, "z": 10},
                   "placement": {"origin": [8, 3, 0]}}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let gone = holes.gone.iter().find(|g| g.reference == "p/h/p1").unwrap();
        assert_eq!(gone.removed_by.as_ref().map(Id::as_str), Some("cut"));
        assert_eq!(holes.rows.len(), 3);
    }

    #[test]
    fn faces_say_which_hole_and_holes_are_references() {
        let (_dir, mut s) = drilled();
        put(
            &mut s,
            "h",
            json!({"format": 23, "points": ["p1"], "form": "simple",
                   "thread": {"standard": "iso_metric", "size": "M2"}, "depth": "through_all"}),
        );
        let holes = list(&mut s, &id("p"), None).unwrap();
        let name = holes.rows[0].faces["wall"][0].clone();
        let wall = format!("p/b/{name}");
        let i = call(&mut s, "inspect", json!({"part": "p", "entity": name})).unwrap();
        assert_eq!(
            i["entity"]["hole"],
            json!({"ref": "p/h/p1", "segment": "wall", "spec": "M2x0.4-6H THRU"}),
            "{i}"
        );
        assert_eq!(i["entity"]["thread"]["designation"], "M2x0.4-6H");
        let m = call(&mut s, "measure", json!({"entities": [wall]})).unwrap();
        assert_eq!(m["hole"]["ref"], "p/h/p1", "{m}");
        let m = call(&mut s, "measure", json!({"entities": ["p/h/p1"]})).unwrap();
        assert_eq!(m["hole"]["spec"], "M2x0.4-6H THRU", "{m}");
        // Selecting or highlighting a hole takes its faces.
        let refs = crate::entity::parse_all(&mut s, &["p/h/p1".to_owned()]).unwrap();
        let faces: usize = holes.rows[0].faces.values().map(Vec::len).sum();
        assert_eq!(refs.len(), faces);
        let e = crate::entity::parse_all(&mut s, &["p/h/p9".to_owned()]).unwrap_err();
        assert_eq!(e.code, crate::error::Code::NotFound);
    }

    #[test]
    fn a_through_hole_measures_its_depth_and_a_mirror_copies_its_holes() {
        let (_dir, mut s) = drilled();
        put(
            &mut s,
            "h",
            json!({"format": 23, "points": ["p1"], "form": "simple",
                   "thread": {"standard": "iso_metric", "size": "M3", "hand": "left"},
                   "depth": "through_all"}),
        );
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "mirror", "id": "m", "solid": "b", "plane": "yz",
                   "operation": "new"}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let refs: Vec<&str> = holes.rows.iter().map(|r| r.reference.as_str()).collect();
        assert_eq!(refs, ["p/h/p1", "p/m/h/p1"], "{:?}", holes.gone);
        let (a, b) = (&holes.rows[0], &holes.rows[1]);
        // Through the 5 mm box: its depth is measured from its wall.
        assert!((a.depth.0 - 0.005).abs() < 1e-12, "{:?}", a.depth);
        assert_eq!(a.depth.2, Some(a.depth.0));
        assert_eq!(b.mirror.as_ref().map(Id::as_str), Some("m"));
        assert_eq!(b.solid.as_str(), "m");
        assert!((b.position - Point3::new(-0.010, 0.005, 0.005)).length() < 1e-12);
        assert!(
            (b.axis - a.axis).length() < 1e-15,
            "yz keeps a vertical axis"
        );
        assert!(b.left, "a mirror's copy keeps its hand");
        assert_eq!(b.faces.keys().collect::<Vec<_>>(), ["wall"]);
    }
    #[test]
    fn a_mirror_copies_its_sources_holes_as_they_were_when_it_copied() {
        let (_dir, mut s) = drilled();
        put(
            &mut s,
            "h",
            json!({"format": 23, "points": ["p1"], "form": "simple",
                   "thread": {"standard": "iso_metric", "size": "M3"},
                   "depth": "through_all"}),
        );
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "mirror", "id": "m", "solid": "b", "plane": "yz",
                   "operation": "new"}),
        )
        .unwrap();
        let of_m = |h: &Holes| -> (Vec<String>, Vec<String>) {
            (
                h.rows
                    .iter()
                    .filter(|r| r.solid.as_str() == "m")
                    .map(|r| r.reference.clone())
                    .collect(),
                h.gone
                    .iter()
                    .filter(|g| g.solid.as_str() == "m")
                    .map(|g| g.reference.clone())
                    .collect(),
            )
        };
        let before = of_m(&list(&mut s, &id("p"), None).unwrap());
        assert_eq!(before, (vec!["p/m/h/p1".to_owned()], vec![]));
        // A hole drilled into the source after the mirror isn't the
        // mirror's, nor gone from it.
        put(
            &mut s,
            "h2",
            json!({"points": ["p2"], "form": "simple", "diameter": 2,
                   "depth": "through_all"}),
        );
        let holes = list(&mut s, &id("p"), None).unwrap();
        assert!(holes.rows.iter().any(|r| r.reference == "p/h2/p2"));
        assert_eq!(of_m(&holes), before, "{:?}", holes.gone);
        // A cut taking the source's hole after the mirror leaves the copy.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "c", "operation": "cut", "targets": ["b"],
                   "params": {"x": 4, "y": 4, "z": 5}, "placement": {"origin": [8, 3, 0]}}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let g = holes.gone.iter().find(|g| g.reference == "p/h/p1").unwrap();
        assert_eq!(g.removed_by.as_ref().map(Id::as_str), Some("c"));
        assert_eq!(of_m(&holes), before);
        // A cut in the mirror's own solid takes the copy, and is named.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "mc", "operation": "cut", "targets": ["m"],
                   "params": {"x": 4, "y": 4, "z": 5}, "placement": {"origin": [-12, 3, 0]}}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        assert_eq!(
            of_m(&holes),
            (vec![], vec!["p/m/h/p1".to_owned()]),
            "{:?}",
            holes.rows
        );
        let g = holes
            .gone
            .iter()
            .find(|g| g.reference == "p/m/h/p1")
            .unwrap();
        assert_eq!(g.removed_by.as_ref().map(Id::as_str), Some("mc"));
    }

    #[test]
    fn a_mirror_joined_into_its_own_solid_lists_its_holes() {
        // #808: box b (x 0 to 20 mm) with h at p1 (10, 5) and p2 (4, 5),
        // mirrored in the yz plane and joined into b (a mirror's default).
        let (_dir, mut s) = drilled();
        tapped(&mut s);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "mirror", "id": "m", "solid": "b", "plane": "yz"}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let refs: Vec<&str> = holes.rows.iter().map(|r| r.reference.as_str()).collect();
        assert_eq!(refs, ["p/h/p1", "p/h/p2", "p/m/h/p1", "p/m/h/p2"]);
        let r = &holes.rows[2];
        assert!((r.position - Point3::new(-0.010, 0.005, 0.005)).length() < 1e-12);
        assert_eq!(r.mirror.as_ref().map(Id::as_str), Some("m"));
        assert_eq!(r.solid.as_str(), "b");
        assert_eq!(
            r.faces.keys().collect::<Vec<_>>(),
            ["drill_wall", "tip", "wall"]
        );
        assert!(holes.gone.is_empty(), "{:?}", holes.gone);
        // A mirror of the mirrored solid: its rows follow both mirrors.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "mirror", "id": "m2", "solid": "b", "plane": "zx"}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        assert_eq!(holes.rows.len(), 8);
        let deep = holes
            .by_ref("p/m2/m/h/p1")
            .expect("a mirror of a mirror's hole");
        assert!((deep.position - Point3::new(-0.010, -0.005, 0.005)).length() < 1e-12);
        assert!(!deep.faces.is_empty());
        // A cut through a mirrored hole: listed as gone, with its cut.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "cut", "operation": "cut",
                   "targets": ["b"], "params": {"x": 4, "y": 4, "z": 10},
                   "placement": {"origin": [-12, 3, 0]}}),
        )
        .unwrap();
        let holes = list(&mut s, &id("p"), None).unwrap();
        let gone = holes
            .gone
            .iter()
            .find(|g| g.reference == "p/m/h/p1")
            .unwrap();
        assert_eq!(gone.removed_by.as_ref().map(Id::as_str), Some("cut"));
    }

    #[test]
    fn rows_of_the_new_geometry() {
        let (_dir, mut s) = drilled();
        put(
            &mut s,
            "h",
            json!({"format": 25, "points": ["p1"], "form": "simple",
            "diameter": "2 mm", "depth": {"tip": "3 mm"}, "bottom": {"drill": "90 deg"}}),
        );
        let holes = list(&mut s, &id("p"), None).unwrap();
        let r = &holes.rows[0];
        // To the tip 3 mm; the shoulder 1 mm above it (a 90 deg point of radius 1 mm).
        assert!(
            (r.depth.0 - 0.002).abs() < 1e-12 && (r.depth.1 - 0.003).abs() < 1e-12,
            "{:?}",
            r.depth
        );
        put(
            &mut s,
            "h",
            json!({"format": 25, "points": ["p1"], "form": "simple",
            "diameter": "2 mm", "depth": {"blind": "2 mm"}, "bottom": "ball"}),
        );
        let r = &list(&mut s, &id("p"), None).unwrap().rows[0];
        assert!(
            (r.depth.1 - 0.003).abs() < 1e-12,
            "a ball's tip is a radius past its shoulder"
        );
        assert!(r.faces.contains_key("ball"));
        // A tapped hole under a near chamfer: its thread starts below it.
        put(
            &mut s,
            "h",
            json!({"format": 25, "points": ["p1"], "form": "simple",
            "thread": {"standard": "iso_metric", "size": "M3"}, "depth": "through_all",
            "near": {"diameter": "3.5 mm"}}),
        );
        let holes = list(&mut s, &id("p"), None).unwrap();
        let t = crate::thread::of_row(&holes.rows[0]).unwrap();
        // M3's 2.5 mm drill: the chamfer ends 0.5 mm down at 90 deg.
        assert!((t.mouth.z - 0.0045).abs() < 1e-12, "{:?}", t.mouth);
        assert_eq!(holes.rows[0].kind(), "tapped");
    }

    #[test]
    fn a_components_threads_are_listed_with_the_holes() {
        let (_dir, mut s) = crate::testing::fresh();
        call(&mut s, "part.create", json!({"part": "m"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "m", "type": "component", "id": "mount",
                   "family": "rubber_mount", "ends": ["stud", "bore"],
                   "dimensions": {"diameter": "20 mm", "height": "15 mm",
                                  "stud_length": "18 mm", "bore_depth": "6 mm"},
                   "thread": "iso_metric:M6"}),
        )
        .unwrap();
        let v = request(&mut s, "m", None, false, false, None, None).unwrap();
        let t = v["threads"].as_array().unwrap();
        assert_eq!(t.len(), 2, "{v}");
        // The bottom stud first (its end's order), then the top bore.
        assert_eq!(t[0]["feature"], "m/mount");
        assert_eq!(t[0]["internal"], false);
        assert_eq!(t[0]["designation"], "M6x1.0-6g");
        assert_eq!(t[1]["internal"], true);
        assert_eq!(t[1]["designation"], "M6x1.0-6H");
        // The stud's thread runs down from the bottom face: mouth at z 0.
        assert!(t[0]["mouth"][2].as_f64().unwrap().abs() < 1e-12);
        assert!((t[0]["end"][2].as_f64().unwrap() + 0.018).abs() < 1e-12);
    }

    #[test]
    fn cosmetic_threads_are_listed_with_the_holes() {
        let (_dir, mut s) = drilled();
        let (side, _) = crate::thread::tests::shaft(&mut s);
        let name = side["name"].as_str().unwrap().to_owned();
        let side = format!("p/shaft/{name}");
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cosmetic_thread", "id": "t",
                   "faces": [side], "thread": "iso_metric:M10"}),
        )
        .unwrap();
        let v = request(&mut s, "p", Some("shaft"), false, false, None, None).unwrap();
        assert_eq!(v["holes"], json!([]));
        assert_eq!(v["threads"][0]["feature"], "p/t");
        assert_eq!(v["threads"][0]["internal"], false);
        let holes = list(&mut s, &id("p"), None).unwrap();
        assert_eq!(crate::thread::of(&holes).len(), 1);
        // inspect of the shaft's face adds the thread.
        let note = face_note(&mut s, &id("p"), "shaft", &name).unwrap();
        assert_eq!(note["thread"]["designation"], "M10x1.5-6g");
        // A part with no cosmetic thread answers as before: no `threads`.
        let v = request(&mut s, "p", Some("b"), false, false, None, None).unwrap();
        assert!(v.get("threads").is_none(), "{v}");
    }
}
