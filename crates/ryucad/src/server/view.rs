//! Requests that look at the model: meshes, inspect, framing a camera, flat patterns.

use super::{noted, versioned};
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::Id;
use crate::entity::{self, EntityRef};
use crate::error::{Code, Error, Result};
use crate::geometry::normal_to_face;
use crate::live;
use crate::live::CadLive;
use crate::live::Live;
use crate::live::SelectMode;
use crate::live::Style;
use crate::mesh;
use crate::part::{feature, feature_id, part_id, part_kind};
use crate::proto::{Answer, Raw};
use crate::scene::{flat_meshed, meshes_of, model_points, occurrence_meshes};
use crate::session::Session;
use crate::solid::Solids;
use crate::view::CameraArg;
use crate::view::{Camera, DEFAULT_PROJECTION, StandardView};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The meshes [`mesh_binary`] and [`mesh_get`] would make; `None` when the
/// cache has them all, or the request fails (`handle` says how).
pub(crate) fn mesh_pending(
    session: &mut Session,
    part: &str,
    only: Option<&BTreeSet<String>>,
    quality: Option<&str>,
) -> Option<mesh::Pending> {
    let (quality, items): (_, Vec<(Feature, crate::rebuild::Built)>) = if is_assembly(session, part)
    {
        let (pid, _, quality) = mesh_args(part, None, quality).ok()?;
        let model = session
            .model(&pid, &crate::doc::assembly::Rev::Working)
            .ok()?;
        // Each body once, before anything is copied: a root places
        // 100,000 occurrences of 10,000 bodies.
        let mut seen = BTreeSet::new();
        // A path that places nothing is the request's to refuse.
        let chosen = match only {
            Some(w) => model.at_paths(w).ok()?,
            None => model.occurrences.iter().collect(),
        };
        let items = chosen
            .into_iter()
            .flat_map(|o| &o.solids)
            .filter(|s| seen.insert(s.built.hash.clone()))
            .filter(|s| !session.caches().meshes().has(&s.built.hash, quality))
            .map(|s| (s.feature.as_ref().clone(), s.built.as_ref().clone()))
            .collect();
        (quality, items)
    } else {
        let (pid, _, quality) = mesh_args(part, None, quality).ok()?;
        let only = solid_ids(only).ok()?;
        let p = session.project().part(&pid).ok()?;
        let solids = Solids::of(p);
        let features: BTreeMap<Id, Feature> = p
            .features
            .iter()
            .filter_map(|(id, f)| Some((id.clone(), f.as_ref().ok()?.clone())))
            .collect();
        let result = session.rebuilt(&pid).ok()?;
        let items = result
            .shown(&solids)
            .into_iter()
            .filter(|s| only.as_ref().is_none_or(|o| o.contains(s.solid)))
            .filter_map(|s| {
                let (f, b) = s.state?;
                Some((features.get(f)?.clone(), b.as_ref().clone()))
            })
            .collect();
        (quality, items)
    };
    let refs: Vec<(&Feature, &crate::rebuild::Built)> = items.iter().map(|(f, b)| (f, b)).collect();
    session.caches().meshes().pending(&refs, quality)
}

/// How a camera is to look: a view's name (standard, else a named view of
/// `part`, else of `focus`, else of the project's model when it is one
/// part), or normal to a face.
pub(crate) struct Look<'a> {
    pub(crate) view: Option<&'a str>,
    pub(crate) normal_to: Option<&'a str>,
    pub(crate) part: Option<&'a str>,
    pub(crate) focus: Option<&'a Id>,
}

/// A camera from a standard view, a named view or one normal to a face,
/// and/or framing entities. With none of those, it keeps `current`'s
/// direction (iso when there is none). A named view is restored as saved
/// unless there are entities to frame, which it frames keeping its
/// direction.
pub(crate) fn framed(
    session: &mut Session,
    current: Option<&Camera>,
    look: Look<'_>,
    fit: &[String],
) -> Result<Camera> {
    let named = match look.view {
        Some(v) if StandardView::named(v).is_none() => {
            let part = crate::views::part_for(session, look.part, look.focus)?;
            Some(crate::views::named(session, part.as_ref(), v)?)
        }
        _ => None,
    };
    if let Some(saved) = &named
        && fit.is_empty()
    {
        return Ok(saved.clone());
    }
    let view = look.view.and_then(StandardView::named);
    let along = look
        .normal_to
        .map(|face| normal_to_face(session, face))
        .transpose()?;
    let refs = entity::parse_all(session, fit)?;
    let points = model_points(session, &refs)?;
    if points.is_empty() {
        return Err(Error::new(Code::InvalidParam, "there is nothing to frame"));
    }
    let projection = current.map_or(DEFAULT_PROJECTION, |c| c.projection);
    Ok(match (named, along, view, current) {
        (Some(saved), ..) => crate::view::refit_points(&saved, &points, 1.0),
        (None, Some((back, up)), ..) => {
            crate::view::frame_points_along(&points, back, up, projection, 1.0)
        }
        // Square: windows that follow the camera may be any shape.
        (None, None, None, Some(c)) => crate::view::refit_points(c, &points, 1.0),
        (None, None, v, _) => {
            crate::view::frame_points(&points, v.unwrap_or(StandardView::Iso), projection, 1.0)
        }
    })
}

/// What a pick pass for `me`'s marks leaves out: their participant's
/// hidden set, when the request came from one.
pub(crate) fn pick_from(live: Option<&Live>, me: Option<&str>) -> crate::annotation::PickFrom {
    crate::annotation::PickFrom {
        hidden: live
            .zip(me)
            .and_then(|(l, m)| l.get(m).ok())
            .map(|p| p.view.hidden.clone())
            .unwrap_or_default(),
    }
}

/// The flat `mesh.get` answers of: `solid` (`""`: the part's one sheet
/// metal solid) laid flat as `flat.get` lays it, the commit read.
fn mesh_flat(
    session: &mut Session,
    part: &str,
    solid: &str,
    rev: Option<&str>,
) -> Result<(Value, mesh::Meshed)> {
    let named = (!solid.is_empty()).then_some(solid);
    let (commit, f) = crate::sheet_metal::flat::of(session, part, named, rev, &Default::default())?;
    let mut v = json!({
        "part": f.part, "quality": crate::mesh::Quality::Normal.as_str(), "flat": f.solid,
        "from": match &f.from { crate::sheet_metal::flat::From::Whole => "whole", crate::sheet_metal::flat::From::Unfold(_) => "unfold" },
    });
    if let Some(c) = commit {
        v["commit"] = json!(c);
    }
    let m = flat_meshed(&f);
    Ok((v, m))
}

/// `mesh.get --flat` with `transfer`: the flat's one body as bytes,
/// labelled by its solid.
pub(crate) fn mesh_flat_binary(
    session: &mut Session,
    part: &str,
    solid: &str,
    rev: Option<&str>,
    compact: bool,
) -> Result<Answer> {
    let (v, m) = mesh_flat(session, part, solid, rev)?;
    let label = v["flat"].as_str().unwrap_or_default().to_owned();
    let bodies = [(label, Ok(m))];
    Ok(match compact {
        true => Answer::bytes(v, mesh::COMPACT, mesh::encode_compact(&bodies)),
        false => Answer::bytes(v, mesh::ENCODING, mesh::encode(&bodies)),
    })
}

/// `mesh.get --flat` meshes one flat body at normal quality, so it takes
/// no feature, occurrences or quality: refused, naming the field, rather
/// than answered as if they were honoured.
pub(crate) fn flat_alone(
    feature: Option<&str>,
    features: &[String],
    quality: Option<&str>,
) -> Result<()> {
    let given = [
        ("feature", feature.is_some()),
        ("features", !features.is_empty()),
        ("quality", quality.is_some()),
    ];
    match given.iter().find(|(_, g)| *g) {
        Some((field, _)) => Err(Error::new(
            Code::InvalidParam,
            format!(
                "a flat body is the solid's one flat, at normal quality: give flat without {field}"
            ),
        )
        .with("param", *field)),
        None => Ok(()),
    }
}

/// `before` meshes one solid as a feature read it, so it takes neither
/// `flat` nor `features`: given beside either, it is refused by name,
/// never ignored.
pub(crate) fn before_alone(before: Option<&str>, flat: bool, features: &[String]) -> Result<()> {
    if before.is_none() {
        return Ok(());
    }
    let given = [("flat", flat), ("features", !features.is_empty())];
    match given.iter().find(|(_, g)| *g) {
        Some((field, _)) => Err(Error::new(
            Code::InvalidParam,
            format!("before meshes one solid as a feature read it: give before without {field}"),
        )
        .with("param", "before")),
        None => Ok(()),
    }
}

/// `mesh.get --flat` as JSON: the flat's one body, as `mesh_get` gives a
/// part's.
pub(crate) fn mesh_flat_json(
    session: &mut Session,
    part: &str,
    solid: &str,
    rev: Option<&str>,
) -> Result<Value> {
    let (mut v, m) = mesh_flat(session, part, solid, rev)?;
    let mut b = m.json();
    b["feature"] = v["flat"].clone();
    b["hash"] = json!(m.hash);
    v["bodies"] = json!([b]);
    Ok(v)
}

/// The part, feature and quality a mesh request names.
fn mesh_args(
    part: &str,
    only: Option<&str>,
    quality: Option<&str>,
) -> Result<(Id, Option<Id>, mesh::Quality)> {
    let quality = match quality {
        Some(q) => mesh::Quality::parse(q)?,
        None => mesh::Quality::preferred(),
    };
    Ok((
        part_id(part)?,
        only.map(|s| Id::solid_key(s, "feature")).transpose()?,
        quality,
    ))
}

/// What a `mesh.get` asks for: a solid or occurrence (`feature`), several
/// solids or occurrences (`features`), or (`None`) everything.
pub(crate) fn wanted(feature: Option<&str>, features: &[String]) -> Option<BTreeSet<String>> {
    let all: BTreeSet<String> = feature
        .map(str::to_owned)
        .into_iter()
        .chain(features.iter().cloned())
        .collect();
    (!all.is_empty()).then_some(all)
}

/// The solids a part's `mesh.get` names: one (`feature`), several
/// (`features`, #801), or (`None`) all.
fn solid_ids(only: Option<&BTreeSet<String>>) -> Result<Option<BTreeSet<Id>>> {
    only.map(|w| w.iter().map(|f| Id::solid_key(f, "feature")).collect())
        .transpose()
}

/// Display meshes, each with its label.
type Labelled = Vec<(String, Result<mesh::Meshed>)>;

/// An assembly's display meshes: each body its occurrences place, once,
/// labelled by the first occurrence that places it (`<path>/<solid>`), or
/// only the occurrence at path `only`; and the occurrences chosen, which
/// say where each body goes.
fn assembly_meshes(
    session: &mut Session,
    pid: &Id,
    only: Option<&BTreeSet<String>>,
    quality: mesh::Quality,
) -> Result<(Labelled, Vec<Value>)> {
    let model = session.model(pid, &crate::doc::assembly::Rev::Working)?;
    let chosen: Vec<&crate::assembly::Occurrence> = match only {
        Some(w) => model.at_paths(w).map_err(|p| {
            Error::new(
                Code::NotFound,
                format!("no occurrence {p} in assembly {pid}"),
            )
            .with("part", pid)
            .with("occurrence", p)
        })?,
        None => model.occurrences.iter().collect(),
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut solids: Vec<(String, &Id, &crate::assembly::Solid)> = Vec::new();
    for o in &chosen {
        for s in &o.solids {
            if seen.insert(s.built.hash.clone()) {
                let path = crate::assembly::path_text(&o.path);
                solids.push((format!("{path}/{}", s.founder), &o.part, s));
            }
        }
    }
    let refs: Vec<&crate::assembly::Solid> = solids.iter().map(|(_, _, s)| *s).collect();
    let made = occurrence_meshes(session, &refs, quality)?;
    let bodies = solids
        .into_iter()
        .zip(made)
        .map(|((label, part, s), mesh)| {
            // Its holes are warned of, as a part's are (#676, #2360).
            let warning = mesh::unmeshed_warning(part, &s.founder, &s.built, &mesh);
            let m = mesh::Meshed {
                field: None,
                body: s.built.body.clone(),
                hash: s.built.hash.clone(),
                mesh,
                warning,
                shape: mesh::shape_of(&s.built),
            };
            (label, Ok(m))
        })
        .collect();
    let occurrences = chosen.iter().map(|o| o.to_json()).collect();
    Ok((bodies, occurrences))
}

/// Whether `part` is an assembly.
fn is_assembly(session: &Session, part: &str) -> bool {
    part_id(part)
        .ok()
        .and_then(|id| session.project().parts.get(&id).map(part_kind))
        == Some(PartKind::Assembly)
}

/// The warnings bodies' meshes carry (their unmeshed faces), in body
/// order.
fn mesh_warnings<K>(bodies: &[(K, Result<mesh::Meshed>)]) -> Vec<Value> {
    bodies
        .iter()
        .filter_map(|(_, m)| m.as_ref().ok()?.warning.clone())
        .collect()
}

/// Puts `warnings` into `result` when there are any.
fn with_warnings(result: &mut Value, warnings: Vec<Value>) {
    if !warnings.is_empty() {
        result["warnings"] = json!(warnings);
    }
}

/// Meshes as bytes: `ryucad.mesh.1`, or `ryucad.mesh.2` when `compact`.
pub(crate) fn mesh_binary(
    session: &mut Session,
    part: &str,
    only: Option<&BTreeSet<String>>,
    quality: Option<&str>,
    compact: bool,
) -> Result<Answer> {
    fn bytes<K: AsRef<str>>(
        bodies: &[(K, Result<mesh::Meshed>)],
        compact: bool,
    ) -> (&'static str, Vec<u8>) {
        match compact {
            true => (mesh::COMPACT, mesh::encode_compact(bodies)),
            false => (mesh::ENCODING, mesh::encode(bodies)),
        }
    }
    if is_assembly(session, part) {
        let (pid, _, quality) = mesh_args(part, None, quality)?;
        let (bodies, occurrences) = assembly_meshes(session, &pid, only, quality)?;
        let mut result =
            json!({"part": pid, "quality": quality.as_str(), "occurrences": occurrences});
        with_warnings(&mut result, mesh_warnings(&bodies));
        let (encoding, b) = bytes(&bodies, compact);
        return Ok(Answer::bytes(result, encoding, b));
    }
    let (pid, _, quality) = mesh_args(part, None, quality)?;
    let only = solid_ids(only)?;
    let bodies = meshes_of(session, &pid, only.as_ref(), quality)?;
    let mut result = json!({"part": pid, "quality": quality.as_str()});
    with_warnings(&mut result, mesh_warnings(&bodies));
    let (encoding, b) = bytes(&bodies, compact);
    Ok(Answer::bytes(result, encoding, b))
}

/// `mesh.get` with `before`: solid `feature` as feature `before` of the
/// part read it, shown or not (a delete's ghost, ryucad 25.B), with the
/// part's ID and the quality it was meshed at.
fn mesh_before(
    session: &mut Session,
    part: &str,
    solid: Option<&str>,
    reader: &str,
    quality: Option<&str>,
) -> Result<(Id, Id, mesh::Quality, mesh::Meshed)> {
    let Some(solid) = solid else {
        return Err(Error::new(
            Code::InvalidParam,
            "before names the feature that read the solid named by feature",
        )
        .with("param", "feature"));
    };
    if is_assembly(session, part) {
        return Err(Error::new(
            Code::InvalidParam,
            "before is a part's: an assembly's features don't read solids",
        )
        .with("param", "before"));
    }
    let (pid, solid, quality) = mesh_args(part, Some(solid), quality)?;
    let solid = solid.expect("given");
    let reader = feature_id(reader).map_err(|e| e.with("param", "before"))?;
    let m = crate::scene::mesh_before(session, &pid, &solid, &reader, quality)?;
    Ok((pid, solid, quality, m))
}

/// `mesh_before` answered as JSON.
fn mesh_before_json(
    session: &mut Session,
    part: &str,
    solid: Option<&str>,
    reader: &str,
    quality: Option<&str>,
) -> Result<Value> {
    let (pid, solid, quality, m) = mesh_before(session, part, solid, reader, quality)?;
    let mut body = m.json();
    body["feature"] = json!(solid);
    body["hash"] = json!(m.hash);
    m.shape_into(&mut body);
    let mut v = json!({"part": pid, "quality": quality.as_str(), "bodies": [body]});
    with_warnings(&mut v, m.warning.into_iter().collect());
    Ok(v)
}

/// `mesh_before` answered as bytes: `ryucad.mesh.1`, or `.2` compact.
pub(crate) fn mesh_before_binary(
    session: &mut Session,
    part: &str,
    solid: Option<&str>,
    reader: &str,
    quality: Option<&str>,
    compact: bool,
) -> Result<Answer> {
    let (pid, solid, quality, m) = mesh_before(session, part, solid, reader, quality)?;
    let bodies = [(solid, Ok(m))];
    let mut result = json!({"part": pid, "quality": quality.as_str()});
    with_warnings(&mut result, mesh_warnings(&bodies));
    let (encoding, b) = match compact {
        true => (mesh::COMPACT, mesh::encode_compact(&bodies)),
        false => (mesh::ENCODING, mesh::encode(&bodies)),
    };
    Ok(Answer::bytes(result, encoding, b))
}

pub(crate) fn mesh_get(
    session: &mut Session,
    part: &str,
    only: Option<&BTreeSet<String>>,
    quality: Option<&str>,
) -> Result<Value> {
    if is_assembly(session, part) {
        let (pid, _, quality) = mesh_args(part, None, quality)?;
        let (bodies, occurrences) = assembly_meshes(session, &pid, only, quality)?;
        let warnings = mesh_warnings(&bodies);
        let bodies: Vec<Value> = bodies
            .into_iter()
            .filter_map(|(label, m)| {
                let m = m.ok()?;
                let mut v = m.json();
                v["feature"] = json!(label);
                v["hash"] = json!(m.hash);
                m.shape_into(&mut v);
                Some(v)
            })
            .collect();
        let mut v = json!({"part": pid, "quality": quality.as_str(), "bodies": bodies,
                           "occurrences": occurrences});
        with_warnings(&mut v, warnings);
        return Ok(v);
    }
    let (pid, _, quality) = mesh_args(part, None, quality)?;
    let only = solid_ids(only)?;
    let mut warnings = Vec::new();
    let bodies: Vec<Value> = meshes_of(session, &pid, only.as_ref(), quality)?
        .into_iter()
        .map(|(id, r)| match r {
            Ok(m) => {
                warnings.extend(m.warning.clone());
                let mut v = m.json();
                v["feature"] = json!(id);
                v["hash"] = json!(m.hash);
                m.shape_into(&mut v);
                v
            }
            Err(e) => json!({"feature": id, "ok": false, "error": e}),
        })
        .collect();
    // Each body is a solid, by its founder (`feature`, as entity
    // references name it); its holes are warned of.
    let mut v = json!({"part": pid, "quality": quality.as_str(), "bodies": bodies});
    with_warnings(&mut v, warnings);
    Ok(v)
}

/// `inspect` of an assembly: each occurrence with its part, revision and
/// pose; each part it places, once, with a summary of each solid's body
/// (#2420: listing the entities of every place filled a machine's memory
/// at 10,000 parts); and `detail`, how to ask for the rest. `only` is one part's place, whose bodies come
/// with every face, edge and vertex by stable name, or a subassembly's,
/// which lists the places under it as the whole assembly's are. With
/// `entity`, a full reference, just that entity.
fn inspect_assembly(
    session: &mut Session,
    pid: &Id,
    only: Option<&str>,
    entity: Option<&str>,
) -> Result<Value> {
    let model = session.model(pid, &crate::doc::assembly::Rev::Working)?;
    let chosen: Vec<&crate::assembly::Occurrence> = model
        .occurrences
        .iter()
        .filter(|o| {
            only.is_none_or(|p| {
                crate::assembly::path_text(&o.path)
                    .strip_prefix(p)
                    .is_some_and(|under| under.is_empty() || under.starts_with('/'))
            })
        })
        .collect();
    let whole = matches!((only, chosen.as_slice()),
        (Some(p), [o]) if crate::assembly::path_text(&o.path) == p);
    if let Some(p) = only
        && chosen.is_empty()
    {
        return Err(Error::new(
            Code::NotFound,
            format!("no occurrence {p} in assembly {pid}"),
        )
        .with("part", pid)
        .with("occurrence", p));
    }
    if let Some(given) = entity {
        let r = EntityRef::parse(given)?.in_assembly();
        if r.part != *pid || r.is_occurrence() {
            return Err(Error::new(
                Code::NotFound,
                format!("{given} isn't an entity of an occurrence of {pid}"),
            )
            .with("entity", given));
        }
        for o in &chosen {
            if o.path != r.path {
                continue;
            }
            for sd in o.solids.iter().filter(|sd| sd.founder == r.feature) {
                let b = crate::inspect::body(&sd.feature, &sd.built);
                for (list, kind) in [("faces", "face"), ("edges", "edge"), ("vertices", "vertex")] {
                    if let Some(e) = b[list]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|e| e["name"] == r.name.as_str())
                    {
                        return Ok(json!({"occurrence": crate::assembly::path_text(&o.path),
                                         "part": o.part, "solid": sd.founder,
                                         "kind": kind, "entity": e}));
                    }
                }
            }
        }
        return Err(Error::new(
            Code::NotFound,
            format!("no entity {given} in assembly {pid}"),
        )
        .with("entity", given));
    }
    if whole {
        let o = chosen[0];
        let bodies: Vec<Value> = o
            .solids
            .iter()
            .map(|sd| {
                let mut v = crate::inspect::body(&sd.feature, &sd.built);
                v["solid"] = json!(sd.founder);
                v
            })
            .collect();
        let mut v = o.to_json();
        v["bodies"] = json!(bodies);
        return Ok(json!({"part": pid, "occurrences": [v]}));
    }
    Ok(summed_up(pid, &chosen))
}

/// An assembly's places, each part's bodies given once, however many
/// places it has (#2420). No instance reshapes its part today; one that
/// did would keep its own bodies, and `detail` would say so.
pub(super) fn summed_up(pid: &Id, chosen: &[&crate::assembly::Occurrence]) -> Value {
    let hashes = |o: &crate::assembly::Occurrence| -> Vec<(Id, String)> {
        let solids = o.solids.iter();
        solids
            .map(|sd| (sd.founder.clone(), sd.built.hash.clone()))
            .collect()
    };
    let summed = |o: &crate::assembly::Occurrence| -> Vec<Value> {
        let solids = o.solids.iter();
        solids
            .map(|sd| {
                let mut v = crate::inspect::summary(&sd.feature, &sd.built);
                v["solid"] = json!(sd.founder);
                v
            })
            .collect()
    };
    let mut parts: BTreeMap<_, (&crate::assembly::Occurrence, _, usize)> = BTreeMap::new();
    let mut occurrences = Vec::with_capacity(chosen.len());
    let mut differ = 0;
    for o in chosen {
        let first = parts
            .entry((&o.part, &o.rev))
            .or_insert_with(|| (o, hashes(o), 0));
        first.2 += 1;
        let mut v = o.to_json();
        // Its solids are its part's, unless they aren't: then its own.
        if first.1 == hashes(o) {
            v.as_object_mut().expect("an object").remove("solids");
        } else {
            v["bodies"] = json!(summed(o));
            differ += 1;
        }
        occurrences.push(v);
    }
    let parts: Vec<Value> = parts
        .into_iter()
        .map(|((part, rev), (o, _, places))| {
            json!({"part": part, "rev": rev.to_json(), "places": places, "bodies": summed(o)})
        })
        .collect();
    let mut v = json!({"part": pid, "occurrences": occurrences, "parts": parts});
    if let Some(o) = chosen.first() {
        let mut detail = format!(
            "`parts` has each occurrence's bodies, by its part and rev; their faces, edges and \
             vertices are given for one place at a time, by its path: `ryucad inspect {pid} {}`",
            crate::assembly::path_text(&o.path),
        );
        // A release's part isn't what its files hold now.
        if o.rev == crate::doc::assembly::Rev::Working {
            detail += &format!("; or of the part itself: `ryucad inspect {}`", o.part);
        }
        if differ > 0 {
            detail += &format!(
                "; {differ} of the occurrences have bodies unlike their part's, given in their \
                 own `bodies`"
            );
        }
        v["detail"] = json!(detail);
    }
    v
}

/// The keys of `inspect` that hold metres under a plain name (#1637):
/// surfaces' and curves' radii, frames' and lines' origins, vertices'
/// points, bounds.
pub(crate) const INSPECT_LENGTHS: &[&str] = &[
    "radius",
    "major_radius",
    "minor_radius",
    "major",
    "minor",
    "origin",
    "point",
    "min",
    "max",
    "centre",
];

/// `inspect`, every length in the project's unit too (#1637).
pub(crate) fn inspect(
    session: &mut Session,
    part: &str,
    only: Option<&str>,
    entity: Option<&str>,
) -> Result<Value> {
    let unit = session.project().manifest.default_unit;
    let mut v = inspect_raw(session, part, only, entity)?;
    crate::measure::with_units(&mut v, unit, INSPECT_LENGTHS);
    let failed = inspect_missing(session, part, only, &v)?;
    crate::missing::warn(&mut v, crate::missing::unseen(failed));
    Ok(v)
}

/// What `v`, the `inspect` of `part`, is missing (#2255): the failing
/// features of the solid an entity asked for is on, of the occurrence or
/// feature `only` (and of the part it inserts), else of all it shows.
fn inspect_missing(
    session: &mut Session,
    part: &str,
    only: Option<&str>,
    v: &Value,
) -> Result<Vec<crate::missing::Failure>> {
    use crate::missing::of_reference;
    let named = |keys: [&str; 2]| {
        let steps = keys.iter().filter_map(|k| v[*k].as_str());
        [part]
            .into_iter()
            .chain(steps)
            .collect::<Vec<_>>()
            .join("/")
    };
    let Some(only) = only else {
        return of_reference(session, &named(["occurrence", "solid"]));
    };
    if is_assembly(session, part) {
        return of_reference(session, &format!("{part}/{only}"));
    }
    let (pid, f) = (part_id(part)?, feature_id(only)?);
    let result = session.rebuilt(&pid)?;
    if let Some((_, Err(e))) = result.features.iter().find(|(x, _)| *x == f) {
        let at = (pid, crate::doc::assembly::Rev::Working, Some(f));
        return Ok(vec![(at, e.clone())]);
    }
    match session.project().part(&pid)?.features.get(&f) {
        Some(Ok(Feature::Insert(i))) => {
            let (id, rev) = (i.part.clone(), i.rev.clone());
            crate::missing::of_part(session, &id, &rev)
        }
        _ => Ok(Vec::new()),
    }
}

fn inspect_raw(
    session: &mut Session,
    part: &str,
    only: Option<&str>,
    entity: Option<&str>,
) -> Result<Value> {
    if is_assembly(session, part) {
        return inspect_assembly(session, &part_id(part)?, only, entity);
    }
    let pid = part_id(part)?;
    let unit = session.project().manifest.default_unit;
    let only = only.map(feature_id).transpose()?;
    if let Some(f) = &only {
        feature(session.project().part(&pid)?, f)?;
    }
    let features: Vec<(Id, Feature)> = session
        .project()
        .part(&pid)?
        .features
        .iter()
        .filter_map(|(id, f)| Some((id.clone(), f.as_ref().ok()?.clone())))
        .collect();
    let solids = Solids::of(session.project().part(&pid)?);
    // A sweep, loft, mirror, split or tweak asked for says what it built from:
    // its part, held apart from the session while it rebuilds.
    let held = match &only {
        Some(f)
            if features.iter().any(|(i, x)| {
                i == f
                    && (x.sweep().is_some()
                        || x.loft().is_some()
                        || matches!(
                            x,
                            Feature::Mirror(_)
                                | Feature::Split(_)
                                | Feature::MoveFace(_)
                                | Feature::ReplaceFace(_)
                                | Feature::Draft(_)
                                | Feature::DeleteFace(_)
                                | Feature::DeleteBlend(_)
                                | Feature::ResizeBlend(_)
                        ))
            }) =>
        {
            Some(session.project().part(&pid)?.clone())
        }
        _ => None,
    };
    let result = session.rebuilt(&pid)?;
    let of = |id: &Id| {
        &features
            .iter()
            .find(|(i, _)| i == id)
            .expect("built features loaded")
            .1
    };
    // A datum's geometry, or why it didn't build; the model lists every
    // datum (only when it has any).
    let datum_line = |id: &Id| -> Option<Value> {
        let (_, r) = result.features.iter().find(|(f, _)| f == id)?;
        let (_, f) = features.iter().find(|(i, _)| i == id)?;
        let ty = f.type_name();
        if !matches!(f, Feature::Datum(_)) {
            return None;
        }
        Some(match r {
            Ok(o) => json!({"feature": id, "type": ty, "datum": o.datum()?.report()}),
            Err(e) => json!({"feature": id, "type": ty, "error": e}),
        })
    };
    if let Some(f) = &only
        && let Some(d) = datum_line(f)
    {
        return Ok(json!({"part": pid, "datum": d, "bodies": []}));
    }
    // A path's or helix's geometry, or why it didn't build; the model
    // lists every one (only when it has any).
    let path_line = |id: &Id| -> Option<Value> {
        let (_, r) = result.features.iter().find(|(f, _)| f == id)?;
        let (_, f) = features.iter().find(|(i, _)| i == id)?;
        let ty = f.type_name();
        if !matches!(f, Feature::Path(_)) {
            return None;
        }
        Some(match r {
            Ok(o) => json!({"feature": id, "type": ty, ty: o.path()?.report(&pid)}),
            Err(e) => json!({"feature": id, "type": ty, "error": e}),
        })
    };
    if let Some(f) = &only
        && let Some(d) = path_line(f)
    {
        let ty = d["type"].as_str().unwrap_or("path").to_owned();
        return Ok(json!({"part": pid, ty: d, "bodies": []}));
    }
    let (datums, paths): (Vec<Value>, Vec<Value>) = if only.is_none() {
        (
            result
                .features
                .iter()
                .filter_map(|(id, _)| datum_line(id))
                .collect(),
            result
                .features
                .iter()
                .filter_map(|(id, _)| path_line(id))
                .collect(),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let mut bodies = Vec::new();
    let mut put = |id: &Id, solid: &Id, b: &crate::rebuild::Built, brief: bool| {
        let mut v = match brief {
            true => crate::inspect::brief(of(id), b),
            false => crate::inspect::body(of(id), b),
        };
        v["feature"] = json!(id);
        v["solid"] = json!(solid);
        bodies.push(v);
    };
    match &only {
        // The solids a feature leaves, as it leaves them.
        Some(f) => {
            if let Some(out) = result.output(f) {
                for (solid, b) in out.solids() {
                    put(f, solid, b, false);
                }
            }
        }
        // The model: each solid as it shows. An inserted solid nothing
        // acted on is listed briefly by its key (#1700, Q2215), and
        // counted under its insert (`inserts`), so a board of hundreds
        // stays small; asked for an entity, every solid counts whole.
        None => {
            for shown in result.shown(&solids) {
                let untouched =
                    shown.solid.is_path() && shown.tip.as_str() == shown.solid.founder_str();
                if let Some((f, b)) = shown.state {
                    put(f, shown.solid, b, untouched && entity.is_none());
                }
            }
        }
    }
    if let Some(given) = entity {
        // A bare name, or a full reference as `selection` and Copy
        // reference give it: then only its own part and feature count.
        let (name, in_feature) = if given.contains('/') {
            // An inserted solid's key reads as its solid (#1700).
            let r = crate::entity::EntityRef::parse(given)?.in_part();
            if r.part != pid {
                return Err(Error::new(
                    Code::NotFound,
                    format!("{given} is in part {}, not {pid}", r.part),
                )
                .with("entity", given));
            }
            (r.name, Some(r.feature))
        } else {
            (given.to_owned(), None)
        };
        // Just the one entity, wherever it is. A reference names its
        // solid. A hole's face says which hole.
        let mut found = None;
        'bodies: for b in &bodies {
            if in_feature
                .as_ref()
                .is_some_and(|f| b["solid"] != f.as_str())
            {
                continue;
            }
            for (list, kind) in [("faces", "face"), ("edges", "edge"), ("vertices", "vertex")] {
                if let Some(e) = b[list]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["name"] == name.as_str())
                {
                    found = Some(json!({"feature": b["feature"], "solid": b["solid"],
                                        "kind": kind, "entity": e}));
                    break 'bodies;
                }
            }
        }
        if let Some(mut v) = found {
            if v["kind"] == "face"
                && let (Some(solid), Some(name)) =
                    (v["solid"].as_str(), v["entity"]["name"].as_str())
                && let Some(note) = crate::holes::face_note(session, &pid, solid, name)
            {
                for k in ["hole", "holes", "thread"] {
                    if let Some(x) = note.get(k) {
                        v["entity"][k] = x.clone();
                    }
                }
            }
            return Ok(v);
        }
        return Err(
            Error::new(Code::NotFound, format!("no entity {given} in part {pid}"))
                .with("entity", given),
        );
    }
    let mut v = json!({"part": pid, "bodies": bodies});
    // Each insert: what it inserted, by count for the model, whole for
    // the insert asked for (design 521).
    let inserts: Vec<Value> = features
        .iter()
        .filter_map(|(id, f)| Some((id, f.insert()?)))
        .filter(|(id, _)| only.as_ref().is_none_or(|o| o == *id))
        .map(|(id, i)| {
            let made = match result.output(id) {
                Some(crate::rebuild::Output::Solids(m)) => Some(&**m),
                _ => None,
            };
            if only.is_some() {
                return crate::insert::report(i, made);
            }
            let r = crate::insert::report(i, None);
            json!({"feature": id, "of": r["of"], "rev": r["rev"],
                   "solids": made.map_or(0, |m| m.solids.len())})
        })
        .collect();
    match (&only, inserts.as_slice()) {
        (Some(_), [one]) => v["insert"] = one.clone(),
        (None, [_, ..]) => v["inserts"] = json!(inserts),
        _ => {}
    }
    if let (Some(p), Some(f)) = (&held, &only)
        && let Some(Ok(Feature::Sweep(w))) = p.features.get(f)
        && let Some(d) = crate::along::described(p, f, w, result)
    {
        v["sweep"] = d;
    }
    if let (Some(p), Some(f)) = (&held, &only)
        && let Some(Ok(Feature::Loft(l))) = p.features.get(f)
        && let Some(d) = crate::loft::described(p, f, l, result)
    {
        v["loft"] = d;
    }
    if !datums.is_empty() {
        v["datums"] = json!(datums);
    }
    if !paths.is_empty() {
        v["paths"] = json!(paths);
    }
    // A shell, offset, mirror or split says what it was given, as
    // `feature.show` does; a mirror or split that built, its plane as
    // resolved too.
    if let Some(f) = &only
        && let Some((
            _,
            x @ (Feature::Shell(_)
            | Feature::Offset(_)
            | Feature::Mirror(_)
            | Feature::Split(_)
            | Feature::MoveFace(_)
            | Feature::ReplaceFace(_)
            | Feature::Draft(_)
            | Feature::DeleteFace(_)
            | Feature::DeleteBlend(_)
            | Feature::ResizeBlend(_)),
        )) = features.iter().find(|(i, _)| i == f)
    {
        let k = x.type_name();
        let tweak = crate::tweak::takes_sheets(x);
        v[k] = if tweak {
            crate::tweak::report(&pid, x)
        } else {
            crate::body::report(&pid, x)
        };
        let built = matches!(crate::rebuild::Results::result(result, f), Some(Ok(_)));
        if let Some(Value::Object(extra)) = held.as_ref().filter(|_| built).and_then(|q| {
            if tweak {
                crate::tweak::resolved(q, result, f, x, true, unit)
            } else {
                crate::body::resolved(q, result, f, x)
            }
        }) {
            for (key, e) in extra {
                v[k][key] = e;
            }
        }
    }
    if let Some(f) = &only
        && let Some((_, x @ (Feature::Fill(_) | Feature::Extract(_)))) =
            features.iter().find(|(i, _)| i == f)
    {
        v[x.type_name()] = crate::surface::report(&pid, x);
    }
    Ok(v)
}

/// `appearance.get`: its text ([`crate::appearance::get`]) as the answer,
/// but read back for a revision's, whose commit and warnings are added.
pub(crate) fn appearance_get(
    session: &mut Session,
    live: Option<&mut Live>,
    part: Option<String>,
    participant: Option<String>,
    rev: Option<String>,
) -> Result<Answer> {
    // A participant's appearance is of what its window shows.
    let part = part.or_else(|| {
        let l = live.as_deref()?;
        Some(
            l.get(participant.as_deref()?)
                .ok()?
                .view
                .focus
                .as_ref()?
                .to_string(),
        )
    });
    let (commit, s) = session.at(rev.as_deref())?;
    match crate::appearance::get(s, part.as_deref()) {
        Ok(text) if rev.is_none() => Ok(Answer::raw(Raw::Result(text))),
        Ok(text) => {
            let a = Answer::raw(Raw::Result(text)).into_json()?;
            noted(Ok(a.result), commit).map(Answer::json)
        }
        Err(e) => noted(Err(e), commit).map(Answer::json),
    }
}

/// `appearance.set`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn appearance_set(
    session: &mut Session,
    entities: Vec<String>,
    colour: Option<String>,
    material: bool,
    opacity: Option<f64>,
    unset: Vec<String>,
    file_styles: Option<bool>,
    expected_revision: Option<String>,
) -> Result<Value> {
    let change = crate::appearance::Change {
        colour,
        material,
        opacity,
        unset,
        file_styles,
    };
    crate::appearance::set(session, &entities, &change, expected_revision.as_deref())
}

/// `inspect`.
pub(crate) fn inspect_request(
    session: &mut Session,
    part: String,
    feature: Option<String>,
    entity: Option<String>,
    edges: Option<String>,
    faces: Option<String>,
    rev: Option<String>,
) -> Result<Value> {
    let (commit, s) = session.at(rev.as_deref())?;
    let asked = match (edges, faces) {
        (Some(_), Some(_)) => {
            return Err(Error::new(
                Code::Usage,
                "inspect takes --edges or --faces, not both: a query is of one kind",
            ));
        }
        (Some(q), None) => Some((crate::query::Kind::Edge, q)),
        (None, Some(q)) => Some((crate::query::Kind::Face, q)),
        (None, None) => None,
    };
    let answer = match asked {
        Some(_) if feature.is_some() || entity.is_some() => Err(Error::new(
            Code::Usage,
            "a query looks at the whole part: leave out the feature and --entity (say solid=<founder> to narrow it)",
        )),
        Some((kind, q)) => inspect_query(s, &part, kind, &q),
        None => inspect(s, &part, feature.as_deref(), entity.as_deref()).map(|mut v| {
            // The commands it names look where this one did.
            if let (Some(rev), Some(d)) = (rev.filter(|r| r != "working"), v["detail"].as_str()) {
                v["detail"] = json!(format!("{d}; add `--rev {rev}`, as this answer was asked"));
            }
            v
        }),
    };
    versioned(noted(answer, commit))
}

/// `inspect --edges/--faces <query>` (#1636): what the query matches in
/// the part as it stands, sorted by reference, each entity as `inspect`
/// lists it with its `centre` and its `reference`, in the project's unit
/// too.
fn inspect_query(
    session: &mut Session,
    part: &str,
    kind: crate::query::Kind,
    text: &str,
) -> Result<Value> {
    if is_assembly(session, part) {
        return Err(Error::new(
            Code::Usage,
            format!("{part} is an assembly: a query picks a part's faces and edges"),
        )
        .with("part", part));
    }
    let pid = part_id(part)?;
    let unit = session.project().manifest.default_unit;
    let p = session.project().part(&pid)?.clone();
    let q = crate::query::Query::parse(text, Some(kind), unit, &p.env)?;
    let list = crate::part::order(&p)?;
    let results = session.rebuilt(&pid)?;
    let found = crate::query::find(&q, &p, &list, results);
    let matches: Vec<Value> = found
        .into_iter()
        .map(|m| {
            let mut e = m.entity;
            e["reference"] = json!(m.reference);
            e["solid"] = json!(m.solid);
            e
        })
        .collect();
    let mut v = json!({"part": pid, "kind": kind.as_str(), "query": text,
                       "count": matches.len(), "matches": matches});
    crate::measure::with_units(&mut v, unit, INSPECT_LENGTHS);
    let failed = crate::missing::of_reference(session, part)?;
    crate::missing::warn(&mut v, crate::missing::unseen(failed));
    Ok(v)
}

/// `selection.get`.
pub(crate) fn selection_get(live: Option<&mut Live>, participant: Option<String>) -> Result<Value> {
    let target = match &live {
        Some(l) => l.target(participant.as_deref())?,
        None => None,
    };
    Ok(match target {
        Some(p) => json!({"participant": p.id, "selection": p.selection}),
        None => json!({"participant": null, "selection": []}),
    })
}

/// `selection.set`.
pub(crate) fn selection_set(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    entities: Vec<String>,
    mode: SelectMode,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("selection.set"))?;
    // What is being removed may no longer exist.
    let refs = match mode {
        SelectMode::Remove => entities
            .iter()
            .map(|s| EntityRef::parse(s))
            .collect::<Result<Vec<_>>>()?,
        _ => entity::parse_all(session, &entities)?,
    };
    let id = live.caller(me);
    let selection = live.select(&id, refs, mode)?;
    Ok(json!({"participant": id, "selection": selection}))
}

/// `camera.get`.
pub(crate) fn camera_get(live: Option<&mut Live>, participant: Option<String>) -> Result<Value> {
    let target = match &live {
        Some(l) => l.target(participant.as_deref())?,
        None => None,
    };
    Ok(match target {
        Some(p) => json!({"participant": p.id, "camera": p.view.camera,
                          "orbit_about": p.view.orbit_about}),
        None => json!({"participant": null, "camera": null, "orbit_about": null}),
    })
}

/// `camera.set`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn camera_set(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    camera: Option<CameraArg>,
    view: Option<String>,
    fit: Vec<String>,
    normal_to: Option<String>,
    part: Option<String>,
    orbit_about: Option<Option<crate::proto::OrbitArg>>,
) -> Result<Value> {
    // A rotation centre or axis (#1275), resolved before anything
    // changes: a refusal changes nothing.
    let unit = session.project().manifest.default_unit;
    let about = match orbit_about {
        None => None,
        Some(None) => Some(None),
        Some(Some(crate::proto::OrbitArg::Entity(r))) => {
            let (point_m, axis) = crate::geometry::orbit_about(session, &r)?;
            Some(Some(live::OrbitAbout {
                reference: Some(r),
                point_m,
                axis,
            }))
        }
        Some(Some(crate::proto::OrbitArg::Free { at, axis })) => {
            let mut point_m = [0.0; 3];
            for (i, q) in at.iter().enumerate() {
                point_m[i] = crate::units::Quantity::from_json(q, unit)
                    .map_err(|e| e.with("pointer", format!("/orbit_about/at/{i}")))?
                    .meters();
            }
            let axis = match axis {
                None => None,
                Some(d) => {
                    let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    if !(n.is_finite() && n > 0.0) {
                        return Err(Error::new(
                            Code::InvalidParam,
                            "orbit_about's axis must be a direction, not zero",
                        )
                        .with("axis", d));
                    }
                    Some(d.map(|x| x / n))
                }
            };
            Some(Some(live::OrbitAbout {
                reference: None,
                point_m,
                axis,
            }))
        }
    };
    // Alone, it leaves the camera where it is.
    let alone = about.is_some()
        && camera.is_none()
        && view.is_none()
        && fit.is_empty()
        && normal_to.is_none();
    let live = live.ok_or_else(|| live::no_live_session("camera.set"))?;
    let id = live.caller(me);
    // A named view restores the planes and the explode it saved,
    // as well as its camera.
    if !alone {
        let mut restore = None;
        let camera: Camera = match camera {
            Some(_) if view.is_some() || !fit.is_empty() || normal_to.is_some() => {
                return Err(Error::new(
                    Code::Usage,
                    "give a camera, or a view and/or entities to fit, not both",
                ));
            }
            Some(c) => c.resolve(session.project().manifest.default_unit)?,
            None if view.is_some() && normal_to.is_some() => {
                return Err(Error::new(
                    Code::Usage,
                    "give a view or a face to look normal to, not both",
                ));
            }
            None => {
                let me = live.get(&id)?;
                let (current, focus) = (me.view.camera.clone(), me.view.focus.clone());
                if let Some(v) = view.as_deref().filter(|v| StandardView::named(v).is_none()) {
                    let at = crate::views::part_for(session, part.as_deref(), focus.as_ref())?;
                    restore = Some(crate::views::named_saved(session, at.as_ref(), v)?);
                }
                framed(
                    session,
                    current.as_ref(),
                    Look {
                        view: view.as_deref(),
                        normal_to: normal_to.as_deref(),
                        part: part.as_deref(),
                        focus: focus.as_ref(),
                    },
                    &fit,
                )?
            }
        };
        live.get_mut(&id)?.view.camera = Some(camera.clone());
        if let Some(saved) = restore {
            live.set_sections(&id, saved.sections)?;
            live.set_explode(&id, saved.explode)?;
        }
    }
    if let Some(a) = about {
        live.get_mut(&id)?.view.orbit_about = a;
    }
    let v = &live.get(&id)?.view;
    Ok(
        json!({"participant": id, "camera": v.camera, "sections": v.sections,
              "explode": v.explode, "orbit_about": v.orbit_about}),
    )
}

/// `view.save`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn view_save(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    part: String,
    view: String,
    camera: Option<CameraArg>,
    participant: Option<String>,
    expected_revision: Option<String>,
) -> Result<Value> {
    // A participant's camera comes with its planes and explode.
    let (camera, sections, explode) = match camera {
        Some(c) => (
            c.resolve(session.project().manifest.default_unit)?,
            Vec::new(),
            None,
        ),
        None => {
            let live = live.ok_or_else(|| live::no_live_session("view.save"))?;
            let who = live.compare_target(participant.as_deref(), me)?;
            let v = &live.get(&who)?.view;
            let camera = v.camera.clone().ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    format!("participant {who} has no camera to save"),
                )
                .with("participant", &who)
            })?;
            (camera, v.sections.clone(), v.explode.clone())
        }
    };
    crate::views::save(
        session,
        &part,
        &view,
        &camera,
        &sections,
        explode.as_ref(),
        expected_revision.as_deref(),
    )
}

/// `view.focus`.
pub(crate) fn view_focus(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    part: Option<String>,
    project: bool,
    participant: Option<String>,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("view.focus"))?;
    let part = match (part, project) {
        (Some(p), false) => {
            let id = part_id(&p)?;
            session.project().part(&id)?;
            Some(Some(id))
        }
        (None, true) => Some(None),
        (None, false) => None,
        (Some(_), true) => {
            return Err(Error::new(
                Code::Usage,
                "give a part to show, or project, not both",
            ));
        }
    };
    let id = live.compare_target(participant.as_deref(), me)?;
    if let Some(focus) = part {
        live.set_focus(&id, focus, me)?;
    }
    let focus = live.get(&id)?.view.focus.clone();
    let shows = match &focus {
        Some(p) => vec![p.clone()],
        None => crate::assembly::shown_parts(session.project()),
    };
    // The top assemblies by name, so that nobody takes a sub-assembly for
    // one (#2403).
    let tops = crate::assembly::top_assemblies(session.project());
    let top = matches!(shows.as_slice(), [one] if tops.contains(one));
    Ok(json!({"participant": id, "focus": focus, "shows": shows, "tops": tops, "top": top}))
}

/// `view.follow` (#812): whom participant `participant` (else the one
/// human, else the caller) follows: `follow`, else the caller; `off`
/// stops it. A window can't follow itself.
pub(crate) fn view_follow(
    live: Option<&mut Live>,
    me: Option<&str>,
    follow: Option<String>,
    off: bool,
    participant: Option<String>,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("view.follow"))?;
    if off && follow.is_some() {
        return Err(Error::new(
            Code::Usage,
            "give a participant to follow, or off, not both",
        ));
    }
    let id = live.compare_target(participant.as_deref(), me)?;
    let whom = match (off, follow) {
        (true, _) => None,
        (false, Some(f)) => Some(live.get(&f)?.id.clone()),
        (false, None) => Some(live.caller(me)),
    };
    if whom.as_deref() == Some(id.as_str()) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("participant {id} can't follow itself"),
        )
        .with("participant", &id));
    }
    live.set_following(&id, whom)?;
    Ok(json!({"participant": id, "following": live.get(&id)?.view.following}))
}

/// `visibility.set`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn visibility_set(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    hide: Vec<String>,
    show: Vec<String>,
    isolate: Vec<String>,
    all: bool,
    participant: Option<String>,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("visibility.set"))?;
    let id = live.compare_target(participant.as_deref(), me)?;
    let change = crate::visibility::Change {
        all,
        isolate,
        show,
        hide,
        ..Default::default()
    };
    let hidden = crate::visibility::apply(session, &live.get(&id)?.view.hidden, &change)?;
    live.set_hidden(&id, hidden)?;
    Ok(json!({"participant": id, "hidden": live.get(&id)?.view.hidden}))
}

/// `xray.set`.
pub(crate) fn xray_set(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    on: Option<bool>,
    change: crate::visibility::Change,
    participant: Option<String>,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("xray.set"))?;
    let id = live.compare_target(participant.as_deref(), me)?;
    let view = &live.get(&id)?.view;
    let on = on.unwrap_or(view.xray);
    let through = crate::visibility::apply(session, &view.see_through, &change)?;
    live.set_xray(&id, on, through)?;
    let view = &live.get(&id)?.view;
    Ok(json!({"participant": id, "xray": view.xray, "see_through": view.see_through}))
}

/// `section.get`.
pub(crate) fn section_get(
    live: Option<&mut Live>,
    me: Option<&str>,
    participant: Option<String>,
) -> Result<Value> {
    match live {
        Some(l) => {
            let id = l.view_target(participant.as_deref(), me)?;
            Ok(json!({"participant": id, "sections": l.get(&id)?.view.sections}))
        }
        None => Ok(json!({"participant": null, "sections": []})),
    }
}

/// `section.set`.
pub(crate) fn section_set(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    planes: Vec<crate::section::PlaneArg>,
    add: bool,
    off: bool,
    participant: Option<String>,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("section.set"))?;
    if off && (add || !planes.is_empty()) {
        return Err(Error::new(
            Code::Usage,
            "give planes to cut with, or off, not both",
        ));
    }
    if !off && planes.is_empty() {
        return Err(Error::new(
            Code::Usage,
            "give a plane to cut with, or off to cut with none",
        ));
    }
    let id = live.compare_target(participant.as_deref(), me)?;
    let new = crate::section::resolve_all(session, &planes, "/planes")?;
    let sections = crate::section::apply(&live.get(&id)?.view.sections, new, add)?;
    live.set_sections(&id, sections)?;
    Ok(json!({"participant": id, "sections": live.get(&id)?.view.sections}))
}

/// `highlight.set`.
pub(crate) fn highlight_set(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    entities: Vec<String>,
    style: Style,
    label: Option<String>,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("highlight.set"))?;
    let refs = entity::parse_all(session, &entities)?;
    let id = live.caller(me);
    let highlights = live.highlight(&id, style, label, refs)?;
    Ok(json!({"participant": id, "highlights": highlights}))
}

/// `highlight.clear`.
pub(crate) fn highlight_clear(
    live: Option<&mut Live>,
    me: Option<&str>,
    style: Option<Style>,
) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("highlight.clear"))?;
    let id = live.caller(me);
    let highlights = live.clear_highlights(&id, style)?;
    Ok(json!({"participant": id, "highlights": highlights}))
}

/// `mesh.get` with `flat`: a sheet metal solid's flat pattern.
pub(crate) fn mesh_get_flat(
    session: &mut Session,
    part: String,
    feature: Option<String>,
    features: Vec<String>,
    quality: Option<String>,
    rev: Option<String>,
    solid: String,
) -> Result<Value> {
    flat_alone(feature.as_deref(), &features, quality.as_deref())?;
    versioned(mesh_flat_json(session, &part, &solid, rev.as_deref()))
}

/// `mesh.get`: a part's or an assembly's display meshes.
pub(crate) fn mesh_get_request(
    session: &mut Session,
    part: String,
    feature: Option<String>,
    features: Vec<String>,
    quality: Option<String>,
    rev: Option<String>,
    before: Option<String>,
) -> Result<Value> {
    before_alone(before.as_deref(), false, &features)?;
    let (commit, s) = session.at(rev.as_deref())?;
    if let Some(reader) = before {
        return versioned(noted(
            mesh_before_json(s, &part, feature.as_deref(), &reader, quality.as_deref()),
            commit,
        ));
    }
    let only = wanted(feature.as_deref(), &features);
    versioned(noted(
        mesh_get(s, &part, only.as_ref(), quality.as_deref()),
        commit,
    ))
}

/// `measure`: run with the caller's camera (for `onto: screen`), and with
/// `show` its spec put on the caller's participant.
pub(crate) fn measure(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    args: crate::proto::MeasureArgs,
) -> Result<Value> {
    let Some(live) = live else {
        if args.show {
            return Err(live::no_live_session("measure --show"));
        }
        return crate::measure::run(session, &args, None);
    };
    let id = live.caller(me);
    let camera = live.get(&id)?.view.camera.clone();
    let v = crate::measure::run(session, &args, camera.as_ref())?;
    if args.show {
        live.get_mut(&id)?.view.measure = Some(v["spec"].clone());
    }
    Ok(v)
}

/// `measure.hide`.
pub(crate) fn measure_hide(live: Option<&mut Live>, me: Option<&str>) -> Result<Value> {
    let live = live.ok_or_else(|| live::no_live_session("measure.hide"))?;
    let id = live.caller(me);
    live.get_mut(&id)?.view.measure = None;
    Ok(json!({"participant": id}))
}

/// `measure.save`: what the caller shows when no spec is given; the
/// author as an annotation's is found.
#[allow(clippy::too_many_arguments)]
pub(crate) fn measure_save(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    spec: Option<Value>,
    name: Option<String>,
    range: Option<Value>,
    quantity: Option<String>,
    author: Option<String>,
) -> Result<Value> {
    let live = live.map(|l| &*l);
    let by = crate::annotation::author(live, me, author.as_deref());
    let shown = live
        .zip(me)
        .and_then(|(l, me)| l.get(me).ok())
        .and_then(|p| p.view.measure.clone());
    crate::measures::save(session, shown, spec, name, range, quantity, by)
}
