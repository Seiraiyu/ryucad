//! What a render or a mesh answer is made of: each solid's display
//! mesh (cached by content), an assembly's placed occurrences, the
//! points a camera frames, and a render's scene (geometry, camera,
//! highlights, ghosts, sections, explodes, annotations). Moved out of
//! `server` (ryucad 27.B): annotations and release packages render
//! through it too.

use crate::budget::{mesh_budget, render_budget};
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::Id;
use crate::entity::{self, EntityRef};
use crate::error::{Code, Error, Result};
use crate::live::{self, Live};
use crate::mesh;
use crate::part::{feature, part_id, part_kind};
use crate::proto::Answer;
use crate::rebuild;
use crate::session::Session;
use crate::solid::Solids;
use crate::view::{DEFAULT_PROJECTION, StandardView};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// [`meshes_of`] for one solid, or (`None`) all.
pub fn meshes(
    session: &mut Session,
    part: &Id,
    only: Option<&Id>,
    quality: mesh::Quality,
) -> Result<Vec<(Id, Result<mesh::Meshed>)>> {
    let one = only.map(|f| BTreeSet::from([f.clone()]));
    meshes_of(session, part, one.as_ref(), quality)
}

/// The display meshes of a part's solids as the model shows them,
/// `(solid, body, mesh)` by founder, made side by side; a solid that
/// never built has its error instead. `only` keeps those solids (#801:
/// the window asks for a part's by the batch); a sketch has none.
pub fn meshes_of(
    session: &mut Session,
    part: &Id,
    only: Option<&BTreeSet<Id>>,
    quality: mesh::Quality,
) -> Result<Vec<(Id, Result<mesh::Meshed>)>> {
    let p = session.project().part(part)?;
    let solids = Solids::of(p);
    // Field bodies are meshed beside the solids (ryufield 1.B).
    let founders = crate::field::founders(p);
    for f in only.into_iter().flatten() {
        // An inserted solid's key names no feature of its own: its
        // insert's family holds it (design 521).
        let sketch = !f.is_path() && feature(p, f)?.sketch().is_some();
        if !sketch && !solids.is_solid(f) && !founders.contains(f) {
            return Err(rebuild::not_a_solid(p, &solids, f, "feature", f));
        }
    }
    let features: BTreeMap<Id, Feature> = p
        .features
        .iter()
        .filter_map(|(id, f)| Some((id.clone(), f.as_ref().ok()?.clone())))
        .collect();
    let budget = mesh_budget();
    let result = session.rebuilt(part)?;
    // The feature each shown state is from sizes its mesh.
    let built: Vec<(Id, Result<(Id, crate::rebuild::Built)>)> = result
        .shown(&solids)
        .into_iter()
        .filter(|s| only.is_none_or(|o| o.contains(s.solid)))
        .map(|s| {
            let r = match (s.state, s.error) {
                (Some((f, b)), _) => Ok((f.clone(), b.as_ref().clone())),
                (None, Some(e)) => Err(e.clone()),
                (None, None) => unreachable!("a solid that never built failed"),
            };
            (s.solid.clone(), r)
        })
        .collect();
    let fields: Vec<(Id, Result<std::sync::Arc<crate::field::FieldBuilt>>)> =
        crate::field::bodies(&founders, result)
            .into_iter()
            .filter(|(id, _)| only.is_none_or(|o| o.contains(*id)))
            .map(|(id, b)| (id.clone(), b.cloned().map_err(Clone::clone)))
            .collect();
    let ok: Vec<(&Feature, &crate::rebuild::Built)> = built
        .iter()
        .filter_map(|(_, b)| {
            let (f, b) = b.as_ref().ok()?;
            Some((&features[f], b))
        })
        .collect();
    let job = session.job().clone();
    let mut made = session
        .caches_mut()
        .meshes_mut()
        .get_all_for(&ok, quality, budget, &job)?
        .into_iter();
    let fields: Vec<(Id, Result<mesh::Meshed>)> = fields
        .into_iter()
        .map(|(id, b)| {
            let m = b.and_then(|b| crate::field::meshed(part, &id, &b, &job));
            (id, m)
        })
        .collect();
    Ok(built
        .into_iter()
        .map(|(id, b)| {
            let r = b.map(|(_, b)| {
                let mesh = made.next().expect("one mesh per built body");
                let warning = mesh::unmeshed_warning(part, &id, &b, &mesh);
                let shape = mesh::shape_of(&b);
                mesh::Meshed {
                    field: None,
                    body: b.body,
                    hash: b.hash,
                    mesh,
                    warning,
                    shape,
                }
            });
            (id, r)
        })
        .chain(fields)
        .collect())
}

/// Solid `solid` of `part` as feature `reader` read it, meshed: the last
/// state its chain built before `reader`, shown or not (a deleted solid's
/// ghost, ryucad 25.B).
pub fn mesh_before(
    session: &mut Session,
    part: &Id,
    solid: &Id,
    reader: &Id,
    quality: mesh::Quality,
) -> Result<mesh::Meshed> {
    let p = session.project().part(part)?;
    feature(p, reader)?;
    let solids = Solids::of(p);
    if !solids.is_solid(solid) {
        return Err(rebuild::not_a_solid(p, &solids, solid, "feature", solid));
    }
    let features: BTreeMap<Id, Feature> = p
        .features
        .iter()
        .filter_map(|(id, f)| Some((id.clone(), f.as_ref().ok()?.clone())))
        .collect();
    let result = session.rebuilt(part)?;
    let Some((f, b)) = result.read_by(&solids, solid, reader) else {
        return Err(Error::new(
            Code::NotFound,
            format!("{reader} reads no {solid} of {part}: nothing of it built before {reader}"),
        )
        .with("part", part)
        .with("feature", solid)
        .with("before", reader));
    };
    let b = b.as_ref().clone();
    let job = session.job().clone();
    let mesh = session
        .caches_mut()
        .meshes_mut()
        .get_all_for(&[(&features[&f], &b)], quality, mesh_budget(), &job)?
        .pop()
        .expect("one mesh for one body");
    let warning = mesh::unmeshed_warning(part, solid, &b, &mesh);
    let shape = mesh::shape_of(&b);
    Ok(mesh::Meshed {
        field: None,
        body: b.body,
        hash: b.hash,
        mesh,
        warning,
        shape,
    })
}

/// The points of the given entities, or of the whole model when there
/// are none, from coarse display meshes: what a camera frames.
pub fn model_points(session: &mut Session, refs: &[EntityRef]) -> Result<Vec<[f64; 3]>> {
    let mut points = Vec::new();
    let mut grow = |p: &ryukei::geom::Point3| points.push([p.x, p.y, p.z]);
    let coarse = mesh::Quality::Coarse;
    // The whole model: each part shown, an assembly as all its
    // occurrences (an occurrence reference with no path).
    let mut asked = refs.to_vec();
    if refs.is_empty() {
        for part in crate::assembly::shown_parts(session.project()) {
            if part_kind(session.project().part(&part)?) == PartKind::Assembly {
                asked.push(EntityRef {
                    feature: part.clone(),
                    part,
                    path: Vec::new(),
                    name: String::new(),
                });
                continue;
            }
            for (_, m) in meshes(session, &part, None, coarse)? {
                if let Ok(Ok(mesh)) = m.as_ref().map(|m| m.mesh.mesh.as_ref()) {
                    mesh.positions.iter().for_each(&mut grow);
                }
            }
        }
    }
    for r in &asked {
        let p = session.project().part(&r.part)?;
        if part_kind(p) == PartKind::Assembly {
            let r = r.in_assembly();
            let model = session.model(&r.part, &crate::doc::assembly::Rev::Working)?;
            let chosen: Vec<&crate::assembly::Occurrence> = model
                .occurrences
                .iter()
                .filter(|o| match r.is_occurrence() {
                    true => o.path.starts_with(&r.path),
                    false => o.path == r.path,
                })
                .collect();
            for o in chosen {
                let solids: Vec<&crate::assembly::Solid> = o
                    .solids
                    .iter()
                    .filter(|s| r.is_occurrence() || s.founder == r.feature)
                    .collect();
                for (s, m) in solids
                    .iter()
                    .zip(occurrence_meshes(session, &solids, coarse)?)
                {
                    let Ok(mesh) = &m.mesh else { continue };
                    let mut placed = |q: &ryukei::geom::Point3| grow(&o.pose.apply_point(*q));
                    match r.is_occurrence() {
                        true => mesh.positions.iter().for_each(&mut placed),
                        false => named_points(&s.built.body, mesh, &r.name, &mut placed),
                    }
                }
            }
            continue;
        }
        // A sketch entity shows by its points.
        if let Some(sk) = session
            .rebuilt(&r.part)?
            .output(&r.feature)
            .and_then(|o| o.sketch())
        {
            let id = Id::parse(&r.name, "entity")?;
            for [x, y, z] in crate::sketch::entity_points(sk, &id) {
                grow(&ryukei::geom::Point3::new(x, y, z));
            }
            continue;
        }
        for (_, m) in meshes(session, &r.part, Some(&r.feature), coarse)? {
            let Ok(m) = m else { continue };
            let Ok(mesh) = &m.mesh.mesh else { continue };
            // A field body's one name is all of it (ryufield 1.B).
            if m.field.is_some_and(|n| n.to_string() == r.name) {
                mesh.positions.iter().for_each(&mut grow);
                continue;
            }
            named_points(&m.body, mesh, &r.name, &mut grow);
        }
    }
    Ok(points)
}

/// The mesh points of the face, edge or vertex of `body` named `name`.
fn named_points(
    body: &ryukei::topo::Body,
    mesh: &ryukei::mesh::BodyMesh,
    name: &str,
    grow: &mut impl FnMut(&ryukei::geom::Point3),
) {
    let named = |n: String| n == name;
    for f in &mesh.faces {
        if named(body.face(f.face).expect("live").name.to_string()) {
            for c in &mesh.corners[f.corners.start as usize..f.corners.end as usize] {
                grow(&mesh.positions[c.position as usize]);
            }
        }
    }
    for e in &mesh.edges {
        if named(body.edge(e.edge).expect("live").name.to_string()) {
            e.positions
                .iter()
                .for_each(|p| grow(&mesh.positions[*p as usize]));
        }
    }
    for (i, v) in body.vertices().enumerate() {
        if named(body.vertex(v).expect("live").name.to_string()) {
            grow(&mesh.positions[i]);
        }
    }
}

/// The display meshes of occurrences' solids, in order, each body meshed
/// once however many occurrences place it.
pub fn occurrence_meshes(
    session: &mut Session,
    solids: &[&crate::assembly::Solid],
    quality: mesh::Quality,
) -> Result<Vec<std::sync::Arc<mesh::DisplayMesh>>> {
    let budget = mesh_budget();
    let items: Vec<(&Feature, &crate::rebuild::Built)> = solids
        .iter()
        .map(|s| (s.feature.as_ref(), s.built.as_ref()))
        .collect();
    let job = session.job().clone();
    session
        .caches_mut()
        .meshes_mut()
        .get_all_for(&items, quality, budget, &job)
}

/// A render request, unpacked.
pub(crate) struct RenderAsk {
    pub(crate) part: Option<String>,
    pub(crate) camera: Option<crate::view::CameraArg>,
    pub(crate) view: Option<String>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) highlight: Vec<String>,
    pub(crate) edges: bool,
    pub(crate) labels: bool,
    pub(crate) sketches: Sketches,
    /// Draw the shown parts' datums.
    pub(crate) datums: bool,
    /// Draw tapped holes' cosmetic threads, a ring at each end.
    pub(crate) threads: bool,
    pub(crate) rev: Option<String>,
    pub(crate) frame: Vec<String>,
    pub(crate) compare: Option<String>,
    /// What to leave out: occurrences and solids, at the leaves.
    pub(crate) hidden: std::collections::BTreeSet<String>,
    /// The participant whose window `hidden` came from (id, name), when
    /// the request gave none: a render says what that left out (#1457).
    pub(crate) hidden_from: Option<(String, String)>,
    /// Draw everything see-through but what a highlight points at.
    pub(crate) xray: bool,
    /// Drawn see-through whatever `xray` and the highlights say:
    /// occurrences and solids, at the leaves as `hidden`.
    pub(crate) see_through: std::collections::BTreeSet<String>,
    /// The window this render would follow, when it asks for neither: a
    /// render never takes its X-ray, and says so (design 1838).
    pub(crate) xray_from: Option<WindowXray>,
    /// Draw the origin's axes and planes.
    pub(crate) origin: bool,
    /// Draw each face in its appearance, else the fixed theme.
    pub(crate) appearance: bool,
    /// Cut away what lies beyond these planes.
    pub(crate) sections: Vec<crate::section::Plane>,
    /// An explode to draw.
    pub(crate) explode: Option<DrawExplode>,
    /// A motion to draw (never with an explode).
    pub(crate) motion: Option<DrawMotion>,
    /// Draw open annotations' pins, numbered.
    pub(crate) annotations: bool,
    /// A sheet metal solid whose flat pattern to draw instead (`""`: the
    /// part's one).
    pub(crate) flat: Option<String>,
    /// A camera in metres that wins over `camera`, a participant's and
    /// `view` (a pick pass, `render --annotation`).
    pub(crate) camera_m: Option<crate::view::Camera>,
    /// Tag every entity drawn, for a pick pass.
    pub(crate) pick: bool,
    /// An annotation to draw, its pins and marks.
    pub(crate) annotation: Option<crate::annotation::Annotation>,
}

impl RenderAsk {
    /// What a pick pass draws of `part` seen through `camera`: the
    /// working model (or the session's draft), every edge and the
    /// sketches a render draws (those no feature consumes),
    /// no datums, labels, appearance, compare or explode, cut by
    /// `sections` and leaving out `hidden`.
    pub(crate) fn pick(
        part: &str,
        camera: crate::view::Camera,
        sections: Vec<crate::section::Plane>,
        hidden: std::collections::BTreeSet<String>,
    ) -> RenderAsk {
        RenderAsk {
            part: Some(part.to_owned()),
            camera: None,
            view: None,
            width: 800,
            height: 600,
            highlight: Vec::new(),
            edges: true,
            labels: false,
            sketches: Sketches::Free,
            datums: false,
            threads: false,
            rev: None,
            frame: Vec::new(),
            compare: None,
            hidden,
            hidden_from: None,
            xray: false,
            see_through: Default::default(),
            xray_from: None,
            origin: false,
            appearance: false,
            sections,
            explode: None,
            motion: None,
            annotations: false,
            flat: None,
            camera_m: Some(camera),
            pick: true,
            annotation: None,
        }
    }
}

/// What a render draws and from where: its geometry, camera, each
/// assembly's occurrences' poses by instance path, the
/// commit read, the compare's revision and commit, and its warnings.
pub(crate) struct Scene {
    pub(crate) g: crate::render::Geometry,
    pub(crate) camera: crate::view::Camera,
    pub(crate) poses: BTreeMap<String, BTreeMap<String, ryukei::geom::Rigid>>,
    pub(crate) commit: Option<String>,
    pub(crate) compare: Option<Value>,
    pub(crate) warnings: Vec<Value>,
}

/// An explode a render draws.
pub(crate) struct DrawExplode {
    /// The assembly of the explode a participant's window shows, which the
    /// render draws only if it draws that assembly; `None` for one the
    /// request (or a named view) names, of the one part rendered.
    pub(crate) shown: Option<Id>,
    pub(crate) id: String,
    /// How far through it.
    pub(crate) fraction: f64,
}

/// A motion a render draws.
pub(crate) struct DrawMotion {
    /// The assembly of the motion a participant's window shows, which the
    /// render draws only if it draws that assembly; `None` for one the
    /// request names, of the one part rendered.
    pub(crate) shown: Option<Id>,
    pub(crate) id: String,
    pub(crate) fraction: f64,
    /// Paint what collides there and doesn't at rest.
    pub(crate) interference: bool,
}

/// The explode a render draws: its assembly, where it moves each
/// occurrence, its resolved steps and how far through them.
type Exploded = (
    Id,
    BTreeMap<String, crate::explode::Offset>,
    Vec<crate::explode::Step>,
    f64,
);

/// How a compare paints one rendered solid: wholly new when the other
/// side doesn't have it, else its faces new or changed by name.
fn compare_paint(
    theirs: Option<&mesh::Meshed>,
    ours: &mesh::Meshed,
) -> (
    Option<crate::render::Rgb>,
    BTreeMap<String, crate::render::Rgb>,
) {
    use crate::render as r;
    let Some(theirs) = theirs else {
        return (Some(r::COMPARE_NEW), BTreeMap::new());
    };
    let mut faces = BTreeMap::new();
    if theirs.hash != ours.hash {
        let d = crate::diff::bodies(&theirs.body, &ours.body);
        for (kind, color) in [("new", r::COMPARE_NEW), ("changed", r::COMPARE_CHANGED)] {
            for n in d["faces"][kind].as_array().into_iter().flatten() {
                if let Some(n) = n.as_str() {
                    faces.insert(n.to_owned(), color);
                }
            }
        }
    }
    (None, faces)
}

/// Adds `m`'s faces to `g` as ghosts, where `pose` puts them: those
/// `gone` says in the removed colour, the rest in the ghost colour.
pub(crate) fn ghost(
    g: &mut crate::render::Geometry,
    m: &mesh::Meshed,
    pose: &ryukei::geom::Rigid,
    gone: impl Fn(&str) -> bool,
) {
    use crate::render as r;
    let Ok(mesh) = &m.mesh.mesh else { return };
    let moved = *pose != ryukei::geom::Rigid::IDENTITY;
    let base = g.positions.len() as u32;
    g.positions.extend(mesh.positions.iter().map(|p| {
        let p = if moved { pose.apply_point(*p) } else { *p };
        [p.x, p.y, p.z]
    }));
    for f in &mesh.faces {
        let name = m.body.face(f.face).expect("live").name.to_string();
        let color = if gone(&name) {
            r::COMPARE_REMOVED
        } else {
            r::COMPARE_GHOST
        };
        for t in &mesh.triangles[f.triangles.start as usize..f.triangles.end as usize] {
            let c = t.map(|i| mesh.corners[i as usize]);
            g.ghosts.push(r::Triangle {
                p: c.map(|c| base + c.position),
                n: c.map(|c| {
                    let n = c.normal.get();
                    let n = if moved { pose.apply_vector(n) } else { n };
                    [n.x as f32, n.y as f32, n.z as f32]
                }),
                color,
            });
        }
    }
}

/// The names of the faces `theirs` has and `ours` doesn't.
fn gone_faces(theirs: &mesh::Meshed, ours: &mesh::Meshed) -> std::collections::BTreeSet<String> {
    let d = crate::diff::bodies(&theirs.body, &ours.body);
    d["faces"]["gone"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_owned))
        .collect()
}

/// Solids' meshes by part and founder.
type SolidMeshes = BTreeMap<(Id, Id), mesh::Meshed>;

/// Each solid's mesh at a revision, by part and founder, for the parts
/// given (those the revision has), and the commit it names.
fn solids_at(
    session: &mut Session,
    rev: &str,
    parts: &[Id],
) -> Result<(Option<String>, SolidMeshes)> {
    let (commit, s) = session.at(Some(rev))?;
    let mut out = BTreeMap::new();
    for part in parts {
        if s.project().part(part).is_err() {
            continue;
        }
        let Ok(list) = meshes(s, part, None, mesh::Quality::Normal) else {
            continue;
        };
        for (fid, m) in list {
            if let Ok(m) = m
                && m.mesh.mesh.is_ok()
            {
                out.insert((part.clone(), fid), m);
            }
        }
    }
    Ok((commit, out))
}

/// An assembly's occurrences' solids at a revision, by occurrence path
/// and founder: where each is and its mesh.
type OccurrenceMeshes = BTreeMap<(String, Id), (ryukei::geom::Rigid, mesh::Meshed)>;

/// [`OccurrenceMeshes`] of `part` at `rev`: empty where the revision has
/// no such assembly or it doesn't build.
fn occurrences_at(session: &mut Session, rev: &str, part: &Id) -> Result<OccurrenceMeshes> {
    let (_, s) = session.at(Some(rev))?;
    let mut out = BTreeMap::new();
    let assembly = s
        .project()
        .part(part)
        .is_ok_and(|p| part_kind(p) == PartKind::Assembly);
    if !assembly {
        return Ok(out);
    }
    let Ok(model) = s.model(part, &crate::doc::assembly::Rev::Working) else {
        return Ok(out);
    };
    for o in &model.occurrences {
        let path = crate::assembly::path_text(&o.path);
        let solids: Vec<&crate::assembly::Solid> = o.solids.iter().collect();
        let made = occurrence_meshes(s, &solids, mesh::Quality::Normal)?;
        for (sol, m) in solids.iter().zip(made) {
            if m.mesh.is_err() {
                continue;
            }
            let m = mesh::Meshed {
                field: None,
                body: sol.built.body.clone(),
                hash: sol.built.hash.clone(),
                mesh: m,
                warning: None,
                shape: mesh::shape_of(&sol.built),
            };
            out.insert((path.clone(), sol.founder.clone()), (o.pose, m));
        }
    }
    Ok(out)
}

/// The parts a render draws: the one asked for, or the project's model
/// ([`crate::assembly::shown_parts`]).
fn render_parts(session: &Session, part: Option<&str>) -> Result<Vec<Id>> {
    Ok(match part {
        Some(p) => {
            let id = part_id(p)?;
            session.project().part(&id)?;
            vec![id]
        }
        None => crate::assembly::shown_parts(session.project()),
    })
}

/// The most references `render_window_hides` and `render_window_xray`
/// name.
const HIDES_NAMED: usize = 20;

/// What of a set of leaves lies in `parts`: the first [`HIDES_NAMED`],
/// how many more, and all of it as a message says it. `None` for nothing.
fn named_in<'a>(
    leaves: &'a std::collections::BTreeSet<String>,
    parts: &[Id],
) -> Option<(Vec<&'a str>, usize, String)> {
    let prefixes: Vec<String> = parts.iter().map(|p| format!("{p}/")).collect();
    let mut refs: Vec<&str> = leaves
        .iter()
        .filter(|r| prefixes.iter().any(|p| r.starts_with(p.as_str())))
        .map(String::as_str)
        .collect();
    if refs.is_empty() {
        return None;
    }
    let more = refs.len().saturating_sub(HIDES_NAMED);
    refs.truncate(HIDES_NAMED);
    let mut list = refs.join(", ");
    if more > 0 {
        list.push_str(&format!(" and {more} more"));
    }
    Some((refs, more, list))
}

/// A window's X-ray: whose, whether it is on, and what is see-through by
/// hand.
pub(crate) struct WindowXray {
    id: String,
    name: String,
    on: bool,
    see_through: std::collections::BTreeSet<String>,
}

impl WindowXray {
    /// Participant `p`'s, by its ID.
    pub(crate) fn of(p: &live::Participant, id: &str) -> WindowXray {
        WindowXray {
            id: id.to_owned(),
            name: p.name.clone(),
            on: p.view.xray,
            see_through: p.view.see_through.clone(),
        }
    }
}

/// `render_window_xray` (design 1838): that `w` shows `parts` see-through
/// and this render doesn't. `None` where it shows them solid.
pub(crate) fn window_xray(w: &WindowXray, parts: &[Id]) -> Option<Value> {
    let through = named_in(&w.see_through, parts);
    let name = &w.name;
    let message = match &through {
        _ if w.on => format!(
            "{name}'s window is in X-ray and this picture isn't; render with --xray to draw it \
             that way"
        ),
        Some((_, _, list)) => format!(
            "{name}'s window shows these see-through and this picture doesn't: {list}; name \
             them with --see-through to draw them that way"
        ),
        None => return None,
    };
    let mut v = json!({
        "code": "render_window_xray",
        "participant": w.id,
        "xray": w.on,
        "message": message,
    });
    if let Some((refs, more, _)) = through {
        v["refs"] = json!(refs);
        if more > 0 {
            v["more"] = json!(more);
        }
    }
    Some(v)
}

/// `render_window_hides` (#1457): what of `parts` the window of
/// participant `id` (`name`) hides, when a render took its hidden set
/// from that window rather than the request. `None` when it hides
/// nothing these parts draw.
pub(crate) fn window_hides(
    hidden: &std::collections::BTreeSet<String>,
    parts: &[Id],
    id: &str,
    name: &str,
) -> Option<Value> {
    let (named, more, list) = named_in(hidden, parts)?;
    let mut w = json!({
        "code": "render_window_hides",
        "participant": id,
        "refs": named,
        "message": format!(
            "left out what {name}'s window hides: {list}; render with --hidden '' to draw everything"
        ),
    });
    if more > 0 {
        w["more"] = json!(more);
    }
    Some(w)
}

/// `render_too_large` for a render of `part` whose geometry passed
/// `budget` after `drawn` of its `total` occurrences (#400).
fn render_past_budget(part: &Id, drawn: usize, total: usize, bytes: usize, budget: usize) -> Error {
    Error::new(
        Code::RenderTooLarge,
        format!(
            "{part}'s render would hold more than {} MiB (a quarter of session.max_memory) \
             after {drawn} of its {total} occurrences: hide some (`--hidden`), render a \
             subassembly, or cut it with a section",
            budget >> 20,
        ),
    )
    .with("part", part)
    .with("occurrences", total)
    .with("drawn", drawn)
    .with("bytes", bytes)
    .with("budget", budget)
}

/// A release package's render (design 436): `render <part> --rev <commit>
/// --view iso --size 1600x1200` with the CLI's other defaults, no
/// participant's view, highlights, hidden set, sections or explode.
pub(crate) fn render_for_package(session: &mut Session, part: &Id, commit: &str) -> Result<Answer> {
    let ask = RenderAsk {
        part: Some(part.to_string()),
        camera: None,
        view: Some("iso".into()),
        width: 1600,
        height: 1200,
        highlight: Vec::new(),
        edges: true,
        labels: false,
        sketches: Sketches::Free,
        datums: true,
        threads: true,
        rev: Some(commit.to_owned()),
        frame: Vec::new(),
        compare: None,
        hidden: Default::default(),
        hidden_from: None,
        xray: false,
        see_through: Default::default(),
        xray_from: None,
        origin: false,
        appearance: true,
        sections: Vec::new(),
        explode: None,
        motion: None,
        annotations: false,
        flat: None,
        camera_m: None,
        pick: false,
        annotation: None,
    };
    render_noting(session, None, Vec::new(), ask)
}

/// [`render`], counting the meshes it makes against its budget, and
/// taking them back out of the mesh cache when its budget refuses it, so
/// a refused render leaves nothing behind (#407).
pub(crate) fn render_noting(
    session: &mut Session,
    target: Option<(&str, Option<&Live>)>,
    shown: Vec<live::Highlight>,
    ask: RenderAsk,
) -> Result<Answer> {
    session.caches_mut().meshes_mut().note();
    let r = render(session, target, shown, ask);
    let refused = matches!(&r, Err(e) if e.code == Code::RenderTooLarge);
    session.caches_mut().meshes_mut().end_note(refused);
    r
}

/// Renders the model. `target` names a participant whose camera to use
/// (with the live session to find it in, if any); `shown` are the
/// participants' highlights, drawn in their styles.
pub(crate) fn render(
    session: &mut Session,
    target: Option<(&str, Option<&Live>)>,
    shown: Vec<live::Highlight>,
    ask: RenderAsk,
) -> Result<Answer> {
    crate::render::check_size(ask.width, ask.height)?;
    if let Some(solid) = ask.flat.clone() {
        return render_flat(session, ask, solid);
    }
    let (width, height, edges, part) = (ask.width, ask.height, ask.edges, ask.part.clone());
    let scene = render_scene(session, target, shown, ask)?;
    let options = crate::render::Options {
        silhouettes: edges,
        triad: true,
    };
    let img = crate::render::render(&scene.g, &scene.camera, width, height, options)?;
    let mut result =
        json!({"part": part, "width": width, "height": height, "camera": scene.camera});
    if let Some(c) = scene.commit {
        result["commit"] = json!(c);
    }
    if let Some(c) = scene.compare {
        result["compare"] = c;
    }
    if !scene.warnings.is_empty() {
        result["warnings"] = json!(scene.warnings);
    }
    Ok(Answer::bytes(result, "image/png", img.png()))
}

/// The geometry and camera a render draws, without its image: what
/// `render` rasterizes, and what a pick pass ([`crate::render::pick`])
/// reads with `ask.pick`.
pub(crate) fn render_scene(
    session: &mut Session,
    target: Option<(&str, Option<&Live>)>,
    shown: Vec<live::Highlight>,
    ask: RenderAsk,
) -> Result<Scene> {
    use crate::render::{self as r, Geometry};
    let parts = render_parts(session.at(ask.rev.as_deref())?.1, ask.part.as_deref())?;
    // Other revisions' models only widen the framing.
    let mut extra: Vec<[f64; 3]> = Vec::new();
    for rev in &ask.frame {
        for m in solids_at(session, rev, &parts)?.1.values() {
            if let Ok(mesh) = &m.mesh.mesh {
                extra.extend(mesh.positions.iter().map(|p| [p.x, p.y, p.z]));
            }
        }
    }
    let other = match &ask.compare {
        Some(rev) => Some((rev.clone(), solids_at(session, rev, &parts)?)),
        None => None,
    };
    // A compare's assemblies: the other side's occurrences, and this
    // side's as they are drawn, to paint and ghost them (issue #135).
    let mut theirs_occurrences: BTreeMap<Id, OccurrenceMeshes> = BTreeMap::new();
    if let Some(rev) = &ask.compare {
        for part in &parts {
            theirs_occurrences.insert(part.clone(), occurrences_at(session, rev, part)?);
        }
    }
    let mut seen_occurrences: BTreeMap<(Id, String, Id), (ryukei::geom::Rigid, mesh::Meshed)> =
        BTreeMap::new();
    // The rendered side's solids, for the ghosts.
    let mut seen = SolidMeshes::new();
    let (commit, session) = session.at(ask.rev.as_deref())?;
    // What to colour, and how: every participant's highlights in their
    // styles, then the request's own as notes.
    let mut marks: BTreeMap<String, (r::Rgb, Option<String>)> = BTreeMap::new();
    for h in &shown {
        let color = match h.style {
            live::Style::Pending => r::PENDING,
            live::Style::Changed => r::CHANGED,
            live::Style::Note => r::NOTE,
        };
        for e in &h.entities {
            marks.insert(e.to_string(), (color, h.label.clone()));
        }
    }
    for e in entity::parse_all(session, &ask.highlight)? {
        marks.insert(e.to_string(), (r::NOTE, None));
    }
    // Where the occurrences pointed at are labelled: the sum and count of
    // the points of every body under each.
    let mut called: BTreeMap<String, ([f64; 3], usize)> = BTreeMap::new();
    // What X-ray leaves solid: a body any of its entities is pointed at,
    // or that an occurrence pointed at places ([`occurrence_mark`]).
    let pointed: std::collections::BTreeSet<String> = match ask.xray {
        true => marks.keys().cloned().collect(),
        false => Default::default(),
    };
    // Whether the body whose names start with `body` is glass, `leaf` the
    // occurrence or solid it is drawn for.
    let glass = |leaf: &str, body: &str| {
        ask.see_through.contains(leaf)
            || ask.xray && {
                let under = format!("{body}/");
                !(pointed.range(under.clone()..).next()).is_some_and(|n| n.starts_with(&under))
            }
    };
    let mut g = Geometry::default();
    if ask.pick {
        g.tags = Some(Default::default());
    }
    // Each assembly's occurrences' poses, by instance path, for the pins
    // `annotations` draws on them.
    let mut poses: BTreeMap<String, BTreeMap<String, ryukei::geom::Rigid>> = BTreeMap::new();
    // What the geometry holds, judged against the render's budget (#400).
    let budget = render_budget();
    let mut tally = r::Tally::default();
    // How each part's solids look, by key, unless asked for the theme.
    let mut looks: BTreeMap<Id, BTreeMap<String, crate::appearance::SolidLook>> = BTreeMap::new();
    if ask.appearance {
        for part in &parts {
            looks.insert(part.clone(), crate::appearance::looks(session, part)?);
        }
    }
    // The explode drawn, by its assembly: where it moves each occurrence,
    // and the lines it leaves.
    let mut warnings: Vec<Value> = Vec::new();
    // What a window's hides left out, said: the request asked for none
    // of it (#1457).
    if let Some((id, name)) = &ask.hidden_from {
        warnings.extend(window_hides(&ask.hidden, &parts, id, name));
    }
    if let Some(w) = &ask.xray_from {
        warnings.extend(window_xray(w, &parts));
    }
    // A model is drawn as far as it built: what the image is missing is
    // said (#2255).
    let mut failed = Vec::new();
    for part in &parts {
        failed.extend(crate::missing::of_reference(session, part.as_str())?);
    }
    warnings.extend(crate::missing::unseen(failed));
    let exploded: Option<Exploded> = match &ask.explode {
        None => None,
        // A window's explode of an assembly not drawn draws nothing.
        Some(DrawExplode { shown: Some(p), .. }) if !parts.contains(p) => None,
        Some(DrawExplode {
            shown: Some(part),
            id,
            fraction,
        }) => {
            // A window's explode that is gone (deleted, undone, checked out
            // away) draws nothing, with a warning (issue #262).
            match crate::explode::resolve(session, part, id) {
                Ok(r) => {
                    let offsets = crate::explode::offsets(&r.steps, *fraction);
                    Some((part.clone(), offsets, r.steps, *fraction))
                }
                Err(e) => {
                    warnings.push(json!({
                        "code": e.code,
                        "message": format!("the window's exploded view isn't drawn: {}", e.message),
                        "part": part,
                        "explode": id,
                    }));
                    None
                }
            }
        }
        Some(DrawExplode {
            shown: None,
            id,
            fraction,
        }) => {
            let [part] = parts.as_slice() else {
                return Err(Error::new(
                    Code::InvalidParam,
                    "the render shows several parts: render the assembly whose explode it is",
                )
                .with("explode", id.as_str()));
            };
            let r = crate::explode::resolve(session, part, id)?;
            let offsets = crate::explode::offsets(&r.steps, *fraction);
            Some((part.clone(), offsets, r.steps, *fraction))
        }
    };
    // The motion drawn, by its assembly: where it moves each occurrence,
    // and with interference the faces it paints.
    let motioned: Option<(Id, BTreeMap<String, crate::explode::Offset>)> = match &ask.motion {
        None => None,
        // A window's motion of an assembly not drawn draws nothing.
        Some(DrawMotion { shown: Some(p), .. }) if !parts.contains(p) => None,
        Some(m) => {
            let part = match &m.shown {
                Some(p) => p.clone(),
                None => {
                    let [part] = parts.as_slice() else {
                        return Err(Error::new(
                            Code::InvalidParam,
                            "the render shows several parts: render the assembly whose motion it is",
                        )
                        .with("motion", m.id.as_str()));
                    };
                    part.clone()
                }
            };
            match crate::playback::drawn(session, &part, &m.id, m.fraction, m.interference) {
                Ok(d) => {
                    for f in d.faces {
                        marks
                            .entry(f)
                            .or_insert((crate::render::COMPARE_REMOVED, None));
                    }
                    Some((part, d.offsets))
                }
                // A window's motion that is gone (deleted, undone, checked
                // out away) draws nothing, with a warning, as an explode.
                Err(e) if m.shown.is_some() => {
                    warnings.push(json!({
                        "code": e.code,
                        "message": format!("the window's motion isn't drawn: {}", e.message),
                        "part": part,
                        "motion": m.id,
                    }));
                    None
                }
                Err(e) => return Err(e),
            }
        }
    };
    // Bodies whose missing faces are said already.
    let mut holed = std::collections::BTreeSet::new();
    // Renders don't follow anyone's display quality, so they compare
    // across machines.
    for part in &parts {
        let look = |key: &str| looks.get(part).and_then(|l| l.get(key));
        let moved = exploded.as_ref().filter(|(p, ..)| p == part);
        // An assembly draws its occurrences where its instances put them.
        if part_kind(session.project().part(part)?) == PartKind::Assembly {
            let model = session.model(part, &crate::doc::assembly::Rev::Working)?;
            if let Some((_, _, steps, fraction)) = moved {
                for (path, start) in crate::explode::middles(&model) {
                    let trail = crate::explode::trail(steps, &path, start, *fraction);
                    if trail.len() < 2 || ask.hidden.contains(&format!("{part}/{path}")) {
                        continue;
                    }
                    let base = g.positions.len() as u32;
                    g.positions.extend(trail.iter().copied());
                    g.lines.push(crate::render::Line {
                        points: (base..base + trail.len() as u32).collect(),
                        color: crate::render::TRAIL,
                        width: 1.0,
                        dash: true,
                    });
                }
            }
            let total = model.occurrences.len();
            for (drawn, o) in model.occurrences.iter().enumerate() {
                let bytes = g.bytes_with(&mut tally) + session.caches().meshes().noted_bytes();
                if bytes > budget {
                    return Err(render_past_budget(part, drawn, total, bytes, budget));
                }
                let path = crate::assembly::path_text(&o.path);
                if ask.hidden.contains(&format!("{part}/{path}")) {
                    continue;
                }
                let offset = moved
                    .and_then(|(_, offsets, ..)| offsets.get(&path))
                    .or_else(|| {
                        motioned
                            .as_ref()
                            .filter(|(p, _)| p == part)
                            .and_then(|(_, offsets)| offsets.get(&path))
                    });
                let pose = match offset {
                    Some(off) => off.0.then_after(&o.pose),
                    None => o.pose,
                };
                poses
                    .entry(part.to_string())
                    .or_default()
                    .insert(path.clone(), pose);
                let solids: Vec<&crate::assembly::Solid> = o.solids.iter().collect();
                let made = occurrence_meshes(session, &solids, mesh::Quality::Normal)?;
                for (s, m) in solids.iter().zip(made) {
                    // The faces the picture lacks are said (#2360), once
                    // for the occurrences that share a body.
                    if holed.insert(s.built.hash.clone()) {
                        warnings.extend(mesh::unmeshed_warning(&o.part, &s.founder, &s.built, &m));
                    }
                    let m = mesh::Meshed {
                        field: None,
                        body: s.built.body.clone(),
                        hash: s.built.hash.clone(),
                        mesh: m,
                        warning: None,
                        shape: mesh::shape_of(&s.built),
                    };
                    let key = (path.clone(), s.founder.clone());
                    let (whole, faces) = match theirs_occurrences.get(part) {
                        Some(theirs) => compare_paint(theirs.get(&key).map(|(_, t)| t), &m),
                        None => (None, BTreeMap::new()),
                    };
                    let body = format!("{part}/{path}/{}", s.founder);
                    let leaf = format!("{part}/{path}");
                    let marked = occurrence_mark(&marks, &leaf);
                    // Asked for by name it is see-through all the same.
                    let glass = match marked {
                        Some(_) => ask.see_through.contains(&leaf),
                        None => glass(&leaf, &body),
                    };
                    let first = g.positions.len();
                    draw_body(
                        &mut g,
                        &m,
                        &pose,
                        &body,
                        &marks,
                        marked.map(|(_, color)| color),
                        (
                            whole,
                            &faces,
                            look(&format!("{path}/{}", s.founder)),
                            o.part.as_str(),
                        ),
                        (ask.labels, ask.edges, glass),
                    );
                    if let Some((of, _)) = marked.filter(|_| ask.labels) {
                        let (sum, n) = called.entry(of.to_owned()).or_default();
                        for p in &g.positions[first..] {
                            (0..3).for_each(|k| sum[k] += p[k]);
                        }
                        *n += g.positions.len() - first;
                    }
                    seen_occurrences.insert((part.clone(), key.0, key.1), (o.pose, m));
                }
            }
            let bytes = g.bytes_with(&mut tally) + session.caches().meshes().noted_bytes();
            if bytes > budget {
                return Err(render_past_budget(part, total, total, bytes, budget));
            }
            continue;
        }
        let first = g.positions.len();
        // The see-through solids' boxes: their threads' rings are lines of
        // theirs.
        let mut boxes = BTreeMap::new();
        for (fid, m) in meshes(session, part, None, mesh::Quality::Normal)? {
            let Ok(m) = m else { continue };
            if ask.hidden.contains(&format!("{part}/{fid}")) {
                continue;
            }
            warnings.extend(m.warning.clone());
            if m.mesh.mesh.is_err() {
                continue;
            }
            seen.insert((part.clone(), fid.clone()), m.clone());
            let (whole, faces) = match &other {
                Some((_, (_, theirs))) => {
                    compare_paint(theirs.get(&(part.clone(), fid.clone())), &m)
                }
                None => (None, BTreeMap::new()),
            };
            let body = format!("{part}/{fid}");
            let lined = g.xray_bodies.len();
            draw_body(
                &mut g,
                &m,
                &ryukei::geom::Rigid::IDENTITY,
                &body,
                &marks,
                None,
                (whole, &faces, look(fid.as_str()), part.as_str()),
                (ask.labels, ask.edges, glass(&body, &body)),
            );
            if let Some(own) = g.xray_bodies.get(lined) {
                boxes.insert(fid.to_string(), own.corners);
            }
            let bytes = g.bytes_with(&mut tally) + session.caches().meshes().noted_bytes();
            if bytes > budget {
                return Err(render_past_budget(part, 1, 1, bytes, budget));
            }
        }
        if ask.sketches != Sketches::None {
            let skip = (ask.sketches == Sketches::Free)
                .then(|| consumed(session.project().part(part).expect("built")));
            sketches(session, part, &marks, ask.labels, skip.as_ref(), &mut g)?;
        }
        if ask.datums {
            let drawn = (
                bounds(&g.positions[first..]),
                session.rebuilt(part)?.features.clone(),
            );
            for (fid, r) in &drawn.1 {
                let Ok(crate::rebuild::Output::Datum(d)) = r else {
                    continue;
                };
                let key = format!("{part}/{fid}");
                if ask.hidden.contains(&key) {
                    continue;
                }
                g.add_datum(&key, d, drawn.0, marks.get(&key).map(|m| m.0));
            }
            // Paths and helices too, as polylines.
            let (lo, hi) = drawn.0;
            let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            let span = ryukei::math::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
            let span = if span.is_finite() { span } else { 0.0 };
            for (fid, r) in &drawn.1 {
                let Ok(crate::rebuild::Output::Path(m)) = r else {
                    continue;
                };
                let key = format!("{part}/{fid}");
                if ask.hidden.contains(&key) {
                    continue;
                }
                g.add_path(&key, &m.chain(), span, marks.get(&key).map(|m| m.0));
            }
        }
        if ask.threads
            && let Ok(holes) = crate::holes::list(session, part, None)
        {
            for t in crate::thread::of(&holes) {
                // A hidden solid's holes go with it.
                let solid = t.faces.first().and_then(|f| f.split('/').nth(1));
                if solid.is_some_and(|s| ask.hidden.contains(&format!("{part}/{s}"))) {
                    continue;
                }
                // A see-through one's rings are lines of its glass.
                let clear = solid.is_some_and(|s| {
                    let body = format!("{part}/{s}");
                    glass(&body, &body)
                });
                let before = g.lines.len();
                for centre in [t.mouth, t.end] {
                    g.add_ring(centre, t.axis, t.ring_diameter() / 2.0, None);
                }
                if clear {
                    let (rings, lined) = (g.lines.split_off(before), g.xray_lines.len());
                    g.xray_lines.extend(rings);
                    if let Some(corners) = solid.and_then(|s| boxes.get(s)) {
                        g.xray_bodies.push(crate::render::Lined {
                            lines: lined..g.xray_lines.len(),
                            corners: *corners,
                        });
                    }
                }
            }
        }
    }
    // An occurrence pointed at is labelled once, at the middle of all it
    // places: by its highlight's label, else its path.
    for (of, (sum, n)) in called {
        if n > 0 {
            let path = of.split_once('/').map_or(of.as_str(), |(_, path)| path);
            g.labels.push(r::Label {
                at: sum.map(|v| v / n as f64),
                text: marks[&of].1.clone().unwrap_or_else(|| path.to_owned()),
            });
        }
    }
    if let Some((_, (_, theirs))) = &other {
        for (key, t) in theirs {
            match seen.get(key) {
                Some(ours) if ours.hash == t.hash => {}
                Some(ours) => {
                    let gone = gone_faces(t, ours);
                    ghost(&mut g, t, &ryukei::geom::Rigid::IDENTITY, |n| {
                        gone.contains(n)
                    });
                }
                None => ghost(&mut g, t, &ryukei::geom::Rigid::IDENTITY, |_| true),
            }
        }
    }
    for (part, theirs) in &theirs_occurrences {
        for ((path, founder), (pose, t)) in theirs {
            // What this render leaves out leaves no ghost either.
            if ask.hidden.contains(&format!("{part}/{path}")) {
                continue;
            }
            match seen_occurrences.get(&(part.clone(), path.clone(), founder.clone())) {
                Some((p, ours)) if ours.hash == t.hash && p == pose => {}
                // Only moved: all of it where it was.
                Some((_, ours)) if ours.hash == t.hash => ghost(&mut g, t, pose, |_| false),
                Some((_, ours)) => {
                    let gone = gone_faces(t, ours);
                    ghost(&mut g, t, pose, |n| gone.contains(n));
                }
                None => ghost(&mut g, t, pose, |_| true),
            }
        }
    }
    if ask.origin {
        g.add_origin();
    }
    let files = session.snapshot();
    let none = BTreeMap::new();
    // The annotation `render --annotation` names is drawn once, by its
    // own block below; the others `--annotations` asks for keep their
    // numbers.
    let asked = ask.annotation.as_ref().map(|a| &a.id);
    let numbers = crate::annotation::numbers(&files);
    if ask.annotations {
        for part in &parts {
            let on = poses.get(part.as_str()).unwrap_or(&none);
            for (at, n) in crate::annotation::markers(&files, part.as_str(), on, asked) {
                g.add_marker(at, &n);
            }
        }
        let all = crate::annotation::readable(&crate::annotation::read_all(&files));
        for a in all
            .values()
            .filter(|a| a.status.is_open() && Some(&a.id) != asked)
        {
            if let (Some(m), Some(v)) = (&a.marks, &a.view)
                && parts.contains(&m.part)
            {
                let plane = crate::redline::Plane::of(&crate::view::Camera::from(v));
                crate::redline::draw(
                    &mut g,
                    &plane,
                    m,
                    &poses,
                    r::participant(&a.by.participant),
                    1.0,
                );
            }
        }
    }
    if let Some(a) = &ask.annotation {
        // Beside the other open annotations, an open one's pins carry its
        // number, as theirs do; alone, or closed, their place in it.
        let number = numbers.get(&a.id).filter(|_| ask.annotations);
        for (k, pin) in a.pins.iter().enumerate() {
            let label = number.map_or_else(|| (k + 1).to_string(), |n| n.to_string());
            for part in &parts {
                let on = poses.get(part.as_str()).unwrap_or(&none);
                if let Some(at) = crate::annotation::pin_on(pin, part.as_str(), on) {
                    g.add_marker(at, &label);
                }
            }
        }
        if let (Some(m), Some(v)) = (&a.marks, &a.view) {
            let plane = crate::redline::Plane::of(&crate::view::Camera::from(v));
            let alpha = if a.status.is_open() {
                1.0
            } else {
                crate::redline::CLOSED_ALPHA
            };
            crate::redline::draw(
                &mut g,
                &plane,
                m,
                &poses,
                r::participant(&a.by.participant),
                alpha,
            );
        }
    }

    g.sections = ask.sections.clone();
    let fixed = ask.camera_m.clone();
    let camera = match (ask.camera, target, ask.view.as_deref()) {
        _ if fixed.is_some() => fixed.expect("checked"),
        (Some(c), _, _) => c.resolve(session.project().manifest.default_unit)?,
        (None, Some((p, live)), _) => {
            let live =
                live.ok_or_else(|| live::no_live_session("render with a participant's camera"))?;
            live.get(p)?.view.camera.clone().ok_or_else(|| {
                Error::new(Code::InvalidParam, format!("participant {p} has no camera"))
                    .with("participant", p)
            })?
        }
        // A named view of the rendered part, as saved.
        (None, None, Some(v)) if StandardView::named(v).is_none() => {
            let part = match parts.as_slice() {
                [one] => Some(one),
                _ => None,
            };
            crate::views::named(session, part, v)?
        }
        (None, None, view) => {
            let view = view
                .map(StandardView::parse)
                .transpose()?
                .unwrap_or(StandardView::Iso);
            let points: Vec<[f64; 3]> = g.positions.iter().chain(&extra).copied().collect();
            if points.is_empty() {
                crate::view::frame([-0.5; 3], [0.5; 3], view, DEFAULT_PROJECTION)
            } else {
                let aspect = f64::from(ask.width) / f64::from(ask.height);
                crate::view::frame_points(&points, view, DEFAULT_PROJECTION, aspect)
            }
        }
    };
    Ok(Scene {
        g,
        camera,
        poses,
        commit,
        compare: other.map(|(rev, (commit, _))| json!({"rev": rev, "commit": commit})),
        warnings,
    })
}

/// `render --flat`: `solid`'s flat pattern (`""`: the part's one sheet
/// metal solid) as `flat.get` gives it, its flat body drawn as any body
/// and seen along the pattern's `z` with its `y` up, its bend lines dashed
/// over it in [`crate::render::BEND_UP`] or `BEND_DOWN`, labelled with
/// their notes when `labels`.
pub(crate) fn render_flat(session: &mut Session, ask: RenderAsk, solid: String) -> Result<Answer> {
    use crate::render::{self as r, Geometry, Label, Line, Options};
    for (param, given) in [
        ("compare", ask.compare.is_some()),
        ("frame", !ask.frame.is_empty()),
        ("view", ask.view.is_some()),
        ("xray", ask.xray),
        ("see_through", !ask.see_through.is_empty()),
    ] {
        if given {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{param} doesn't apply to a flat pattern's render"),
            )
            .with("param", param));
        }
    }
    let part = match render_parts(session.at(ask.rev.as_deref())?.1, ask.part.as_deref())?
        .as_slice()
    {
        [one] => one.to_string(),
        _ => {
            return Err(
                Error::new(Code::InvalidParam, "a flat pattern is one part's: name it")
                    .with("param", "part"),
            );
        }
    };
    let named = (!solid.is_empty()).then_some(solid.as_str());
    let (commit, f) = crate::sheet_metal::flat::of(
        session,
        &part,
        named,
        ask.rev.as_deref(),
        &Default::default(),
    )?;
    let p = &f.pattern;
    let meshed = flat_meshed(&f);
    let mut g = Geometry::default();
    draw_body(
        &mut g,
        &meshed,
        &ryukei::geom::Rigid::IDENTITY,
        &format!("{}/{}", f.part, f.solid),
        &BTreeMap::new(),
        None,
        (None, &BTreeMap::new(), None, f.part.as_str()),
        (false, ask.edges, false),
    );
    let fr = &p.frame;
    let lift = |q: ryukei::geom::Point2| {
        let w = fr.origin() + fr.x().get() * q.x + fr.y().get() * q.y;
        [w.x, w.y, w.z]
    };
    for l in &p.bend_lines {
        let at = g.positions.len() as u32;
        g.positions.push(lift(l.start));
        g.positions.push(lift(l.end));
        let color = match l.direction {
            ryukei::sheet_metal::BendDirection::Up => r::BEND_UP,
            ryukei::sheet_metal::BendDirection::Down => r::BEND_DOWN,
        };
        g.lines.push(Line {
            points: vec![at, at + 1],
            color,
            width: 2.0,
            dash: true,
        });
        if ask.labels {
            let mid =
                ryukei::geom::Point2::new(0.5 * (l.start.x + l.end.x), 0.5 * (l.start.y + l.end.y));
            g.labels.push(Label {
                at: lift(mid),
                text: ryuformats::dxf::note(l, ryuformats::dxf::DxfUnit::Mm, "°"),
            });
        }
    }
    // Forms (ryucad 42.B): outlines dashed, lances solid, notes labelled.
    for m in &f.marks {
        let mut stroke = |pts: &[ryukei::geom::Point2], closed: bool, color, dash| {
            let at = g.positions.len() as u32;
            for q in pts {
                g.positions.push(lift(*q));
            }
            let mut points: Vec<u32> = (0..pts.len() as u32).map(|k| at + k).collect();
            if closed {
                points.push(at);
            }
            g.lines.push(Line {
                points,
                color,
                width: 2.0,
                dash,
            });
        };
        if m.mark.open.is_empty() {
            stroke(&m.mark.outline, true, r::FORM, true);
        } else {
            // Open on the blank's edge (ryucad 45.A): one stroke per run
            // of sides between the open ones.
            let n = m.mark.outline.len();
            let start = (m.mark.open[0] + 1) % n;
            let mut run = vec![m.mark.outline[start]];
            for i in 1..=n {
                let k = (start + i - 1) % n;
                if m.mark.open.contains(&k) {
                    if run.len() > 1 {
                        stroke(&run, false, r::FORM, true);
                    }
                    run = vec![m.mark.outline[(k + 1) % n]];
                } else {
                    run.push(m.mark.outline[(k + 1) % n]);
                }
            }
            if run.len() > 1 {
                stroke(&run, false, r::FORM, true);
            }
        }
        for l in &m.mark.lances {
            stroke(l, false, r::LANCE, false);
        }
        for c in &m.mark.cuts {
            stroke(c, true, r::LANCE, false);
        }
        if ask.labels {
            g.labels.push(Label {
                at: lift(m.mark.centre),
                text: m.mark.note.clone(),
            });
        }
    }
    let camera = match ask.camera {
        Some(c) => c.resolve(session.project().manifest.default_unit)?,
        None => {
            let z = fr.z().get();
            let y = fr.y().get();
            let aspect = f64::from(ask.width) / f64::from(ask.height);
            crate::view::frame_points_along(
                &g.positions,
                [z.x, z.y, z.z],
                [y.x, y.y, y.z],
                DEFAULT_PROJECTION,
                aspect,
            )
        }
    };
    let img = r::render(
        &g,
        &camera,
        ask.width,
        ask.height,
        Options {
            silhouettes: ask.edges,
            triad: true,
        },
    )?;
    let mut result = json!({
        "part": f.part, "flat": f.solid, "width": ask.width, "height": ask.height, "camera": camera,
        "from": match &f.from { crate::sheet_metal::flat::From::Whole => "whole", crate::sheet_metal::flat::From::Unfold(_) => "unfold" },
    });
    if let Some(c) = commit {
        result["commit"] = json!(c);
    }
    Ok(Answer::bytes(result, "image/png", img.png()))
}

/// A flat's display mesh, at normal quality for the pattern's own size,
/// made the first time anything asks and kept with the flat: every name
/// the shown body's, so a pick on it is a pick on the solid.
pub(crate) fn flat_meshed(f: &crate::sheet_metal::flat::FlatOf) -> mesh::Meshed {
    let p = &f.pattern;
    let size = (p.bounds.max() - p.bounds.min()).length().max(1e-3);
    let mesh = f
        .mesh
        .get_or_init(|| {
            let params = crate::mesh::Quality::Normal.params(size);
            std::sync::Arc::new(crate::mesh::DisplayMesh {
                mesh: ryukei::mesh::tessellate(&f.body.body, &params)
                    .map(std::sync::Arc::new)
                    .map_err(|e| Error::new(Code::Internal, format!("meshing the flat: {e:?}"))),
                params,
            })
        })
        .clone();
    mesh::Meshed {
        field: None,
        body: f.body.body.clone(),
        hash: f.body.hash.clone(),
        mesh,
        warning: None,
        shape: None,
    }
}

/// The highlight of a whole occurrence that covers the one at `leaf`
/// (`<asm>/<path>`): its own, else the nearest sub-assembly's, by its
/// reference, with its colour.
fn occurrence_mark<'a>(
    marks: &'a BTreeMap<String, (crate::render::Rgb, Option<String>)>,
    leaf: &str,
) -> Option<(&'a str, crate::render::Rgb)> {
    if marks.is_empty() {
        return None;
    }
    let ends = leaf.rmatch_indices('/').map(|(i, _)| i);
    std::iter::once(leaf.len())
        .chain(ends)
        .map(|end| &leaf[..end])
        .take_while(|r| r.contains('/'))
        .find_map(|r| marks.get_key_value(r))
        .map(|(r, (color, _))| (r.as_str(), *color))
}

/// Draws one body into a render's geometry where `pose` puts it: its
/// faces in their marks' or paint's colours, its edges, and its marked
/// vertices, labelled when asked. Marks are keyed by `prefix/<name>`. As
/// `glass` it is see-through, but for what is marked or painted. `body`
/// is the colour of a highlight of the whole body, under its own faces'
/// marks and over a compare's paint; `glass` with it is that colour.
/// `part` is the part it is of: what its cut faces are coloured by.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_body(
    g: &mut crate::render::Geometry,
    m: &mesh::Meshed,
    pose: &ryukei::geom::Rigid,
    prefix: &str,
    marks: &BTreeMap<String, (crate::render::Rgb, Option<String>)>,
    body: Option<crate::render::Rgb>,
    (whole, faces, look, part): (
        Option<crate::render::Rgb>,
        &BTreeMap<String, crate::render::Rgb>,
        Option<&crate::appearance::SolidLook>,
        &str,
    ),
    (labels, edges, glass): (bool, bool, bool),
) {
    use crate::render::{self as r, Glass, Label, Line, Triangle};
    let Ok(mesh) = &m.mesh.mesh else { return };
    let lined = g.xray_lines.len();
    // A part's own bodies stay exactly as meshed.
    let moved = *pose != ryukei::geom::Rigid::IDENTITY;
    let positions: Vec<ryukei::geom::Point3> = mesh
        .positions
        .iter()
        .map(|p| if moved { pose.apply_point(*p) } else { *p })
        .collect();
    let base = g.positions.len() as u32;
    g.positions
        .extend(positions.iter().map(|p| [p.x, p.y, p.z]));
    let key = |name: String| format!("{prefix}/{name}");
    let label =
        |g: &mut crate::render::Geometry, name: &str, text: &Option<String>, pts: &[u32]| {
            if !labels || pts.is_empty() {
                return;
            }
            let n = pts.len() as f64;
            let mut at = [0.0; 3];
            for p in pts {
                let q = positions[*p as usize];
                at = [at[0] + q.x / n, at[1] + q.y / n, at[2] + q.z / n];
            }
            let text = text.clone().unwrap_or_else(|| name[..8].to_owned());
            g.labels.push(Label { at, text });
        };
    // A field body (ryufield 1.B): one face, every triangle, by its name,
    // opaque, with no edges or vertices.
    if let Some(n) = m.field {
        let name = n.to_string();
        let mark = marks.get(&key(name.clone()));
        let painted = mark.map(|(c, _)| *c).or(body).or(whole);
        let color = painted.unwrap_or(r::SURFACE);
        let glass = glass && (painted.is_none() || mark.is_none() && body.is_some());
        let start = g.triangles.len();
        for t in &mesh.triangles {
            let c = t.map(|i| mesh.corners[i as usize]);
            let t = Triangle {
                p: c.map(|c| base + c.position),
                n: c.map(|c| {
                    let n = c.normal.get();
                    let n = if moved { pose.apply_vector(n) } else { n };
                    [n.x as f32, n.y as f32, n.z as f32]
                }),
                color,
            };
            if glass {
                g.xray.push(Glass {
                    triangle: t,
                    opacity: 1.0,
                    sheet: false,
                });
            } else {
                g.triangles.push(t);
            }
        }
        if let Some(t) = g.tags.as_mut() {
            let id = t.name(&key(name.clone()));
            t.triangles.push((start..g.triangles.len(), id));
        }
        if g.triangles.len() > start {
            g.solids.push(r::Solid {
                triangles: start..g.triangles.len(),
                closed: mesh.faults.is_empty(),
                cut: r::cut_colour(painted, None, r::cut_tint(part)),
            });
        }
        return;
    }
    let first = g.triangles.len();
    let mut paints = Vec::with_capacity(mesh.faces.len());
    // Translucent faces by ID, with their opacities: their edges fade
    // with them.
    let mut faint: BTreeMap<ryukei::topo::FaceId, f32> = BTreeMap::new();
    // A sheet's faces are drawn from both sides (ryucad 18).
    let sheet = m.body.kind() == ryukei::topo::BodyKind::Sheet;
    for f in &mesh.faces {
        let name = m.body.face(f.face).expect("live").name.to_string();
        let mark = marks.get(&key(name.clone()));
        // Highlights over the compare's paint, as in the app, and both
        // over the appearance, opaque.
        let painted = mark
            .map(|(c, _)| *c)
            .or(body)
            .or(whole)
            .or_else(|| faces.get(&name).copied());
        paints.push(painted);
        let seen = look.map(|l| l.face(&name));
        let color = painted.unwrap_or_else(|| seen.map_or(r::SURFACE, |e| e.rgb(r::SURFACE)));
        let alpha = match (painted, seen) {
            (None, Some(e)) if e.opacity < 1.0 => Some(e.opacity as f32),
            _ => None,
        };
        if let Some(a) = alpha {
            faint.insert(f.face, a);
        }
        let clear = glass && (painted.is_none() || mark.is_none() && body.is_some());
        let (start, sheet_start) = (g.triangles.len(), g.sheets.len());
        for t in &mesh.triangles[f.triangles.start as usize..f.triangles.end as usize] {
            let c = t.map(|i| mesh.corners[i as usize]);
            let t = Triangle {
                p: c.map(|c| base + c.position),
                n: c.map(|c| {
                    let n = c.normal.get();
                    let n = if moved { pose.apply_vector(n) } else { n };
                    [n.x as f32, n.y as f32, n.z as f32]
                }),
                color,
            };
            match alpha {
                _ if clear => g.xray.push(Glass {
                    triangle: t,
                    opacity: alpha.unwrap_or(1.0),
                    sheet,
                }),
                Some(a) => g.translucent.push((t, a)),
                None if sheet => g.sheets.push(t),
                None => g.triangles.push(t),
            }
        }
        if let Some(t) = g.tags.as_mut() {
            let id = t.name(&key(name.clone()));
            if g.triangles.len() > start {
                t.triangles.push((start..g.triangles.len(), id));
            }
            if g.sheets.len() > sheet_start {
                t.sheets.push((sheet_start..g.sheets.len(), id));
            }
        }
        if let Some((_, text)) = mark {
            let pts: Vec<u32> = mesh.corners[f.corners.start as usize..f.corners.end as usize]
                .iter()
                .map(|c| c.position)
                .collect();
            label(g, &name, text, &pts);
        }
    }
    if g.triangles.len() > first {
        let own = look.filter(|l| l.base.colour.is_some());
        g.solids.push(r::Solid {
            triangles: first..g.triangles.len(),
            // All of its faces, solid: a section plane finds its inside.
            closed: g.triangles.len() - first == mesh.triangles.len() && mesh.faults.is_empty(),
            cut: r::cut_colour(
                r::whole_paint(paints.into_iter()),
                own.map(|l| l.base.rgb(r::SURFACE)),
                r::cut_tint(part),
            ),
        });
    }
    for e in &mesh.edges {
        let name = m.body.edge(e.edge).expect("live").name.to_string();
        let points: Vec<u32> = e.positions.iter().map(|p| base + p).collect();
        match marks.get(&key(name.clone())) {
            Some((color, text)) => {
                label(g, &name, text, &e.positions);
                g.lines.push(Line {
                    points,
                    color: *color,
                    width: 3.0,
                    dash: false,
                });
                if let Some(t) = g.tags.as_mut() {
                    let id = t.name(&key(name.clone()));
                    t.lines.push((g.lines.len() - 1, id));
                }
            }
            None if edges => {
                let line = Line {
                    points,
                    color: r::EDGE,
                    width: 1.0,
                    dash: false,
                };
                if glass {
                    g.xray_lines.push(line);
                    continue;
                }
                // As opaque as the most opaque face it bounds.
                let alpha = m
                    .body
                    .edge_fins(e.edge)
                    .filter_map(|fin| m.body.loop_(m.body.fin(fin)?.loop_))
                    .map(|l| faint.get(&l.face).copied().unwrap_or(1.0))
                    .fold(0.0f32, f32::max);
                if alpha > 0.0 && alpha < 1.0 {
                    g.translucent_lines.push((line, alpha));
                } else {
                    g.lines.push(line);
                    if let Some(t) = g.tags.as_mut() {
                        let id = t.name(&key(name.clone()));
                        t.lines.push((g.lines.len() - 1, id));
                    }
                }
            }
            None => {}
        }
    }
    if g.xray_lines.len() > lined {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in &mesh.positions {
            for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
                (lo[k], hi[k]) = (lo[k].min(x), hi[k].max(x));
            }
        }
        g.xray_bodies.push(r::Lined {
            lines: lined..g.xray_lines.len(),
            corners: r::box_corners(lo, hi).map(|[x, y, z]| {
                let p = pose.apply_point(ryukei::geom::Point3::new(x, y, z));
                [p.x, p.y, p.z]
            }),
        });
    }
    for (i, v) in m.body.vertices().enumerate() {
        let name = m.body.vertex(v).expect("live").name.to_string();
        if let Some(t) = g.tags.as_mut() {
            let id = t.name(&key(name.clone()));
            t.points.push((base + i as u32, id));
        }
        if let Some((color, text)) = marks.get(&key(name.clone())) {
            label(g, &name, text, &[i as u32]);
            g.lines.push(Line {
                points: vec![base + i as u32],
                color: *color,
                width: 7.0,
                dash: false,
            });
        }
    }
}

/// The box of `positions`; an empty one at the origin when there are none.
pub(crate) fn bounds(positions: &[[f64; 3]]) -> ([f64; 3], [f64; 3]) {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if positions.is_empty() {
        ([0.0; 3], [0.0; 3])
    } else {
        (lo, hi)
    }
}

/// Which sketches a render draws: by default the ones no feature
/// consumes (#1641), every one when asked, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sketches {
    Free,
    All,
    None,
}

impl From<Option<bool>> for Sketches {
    fn from(v: Option<bool>) -> Sketches {
        match v {
            None => Sketches::Free,
            Some(true) => Sketches::All,
            Some(false) => Sketches::None,
        }
    }
}

/// The sketches a part's features consume: extrudes', revolves', holes',
/// sweeps' (their profile and a sketch path), lofts', planars', flanges'
/// and forms'.
pub(crate) fn consumed(p: &crate::doc::project::Part) -> BTreeSet<Id> {
    use crate::doc::geometry::GeomRef;
    let mut out = BTreeSet::new();
    for f in p.features.values().filter_map(|f| f.as_ref().ok()) {
        out.extend(f.profiles().into_iter().cloned());
        if let Some(w) = f.sweep() {
            match &w.path {
                GeomRef::Feature(id) => {
                    out.insert(id.clone());
                }
                GeomRef::Sketch { feature, .. } => {
                    out.insert(feature.clone());
                }
                _ => {}
            }
        }
    }
    out
}

/// The sketch IDs [`sketches`] draws for `ask`, in the rebuild's order.
#[cfg(test)]
pub(crate) fn drawn_sketches(session: &mut Session, ask: &RenderAsk) -> Result<Vec<String>> {
    let part = part_id(ask.part.as_deref().expect("a part"))?;
    let used = consumed(session.project().part(&part)?);
    let built = session.rebuilt(&part)?;
    Ok(built
        .features
        .iter()
        .filter(|(_, o)| o.as_ref().ok().and_then(|o| o.sketch()).is_some())
        .map(|(id, _)| id)
        .filter(|id| match ask.sketches {
            Sketches::All => true,
            Sketches::Free => !used.contains(*id),
            Sketches::None => false,
        })
        .map(|id| id.to_string())
        .collect())
}

/// Draws `part`'s sketches into `g`, but those in `skip`: curves in their
/// solve states' colours (construction dashed), points as dots,
/// highlighted ones in their marks' colours, and with `labels` each
/// dimension's label.
pub(crate) fn sketches(
    session: &mut Session,
    part: &Id,
    marks: &BTreeMap<String, (crate::render::Rgb, Option<String>)>,
    labels: bool,
    skip: Option<&BTreeSet<Id>>,
    g: &mut crate::render::Geometry,
) -> Result<()> {
    use crate::render::{self as r, Label, Line};
    let unit = session.project().manifest.default_unit;
    let built = session.rebuilt(part)?;
    for (fid, out) in &built.features {
        if skip.is_some_and(|s| s.contains(fid)) {
            continue;
        }
        let Some(sk) = out.as_ref().ok().and_then(|o| o.sketch()) else {
            continue;
        };
        let d = crate::sketch_view::drawing(sk, mesh::Quality::Normal.angle(), unit);
        let mark = |e: &Id| marks.get(&format!("{part}/{fid}/{e}")).map(|m| m.0);
        for c in &d.curves {
            let base = g.positions.len() as u32;
            g.positions.extend(&c.points);
            let (color, width) = match mark(&c.entity) {
                Some(m) => (m, 3.0),
                None => (r::sketch_color(c.state), 1.5),
            };
            g.lines.push(Line {
                points: (base..g.positions.len() as u32).collect(),
                color,
                width,
                dash: c.construction,
            });
            if let Some(t) = g.tags.as_mut() {
                let id = t.name(&format!("{part}/{fid}/{}", c.entity));
                t.lines.push((g.lines.len() - 1, id));
            }
        }
        for p in &d.dots {
            g.positions.push(p.at);
            let (color, width) = match mark(&p.entity) {
                Some(m) => (m, 7.0),
                None => (r::sketch_color(p.state), 4.0),
            };
            g.lines.push(Line {
                points: vec![g.positions.len() as u32 - 1],
                color,
                width,
                dash: false,
            });
            if let Some(t) = g.tags.as_mut() {
                let id = t.name(&format!("{part}/{fid}/{}", p.entity));
                t.points.push((g.positions.len() as u32 - 1, id));
            }
        }
        if labels {
            g.labels.extend(d.labels.into_iter().map(|l| Label {
                at: l.at,
                text: l.text,
            }));
        }
    }
    Ok(())
}
