//! Sheet metal (design 346, plan 16.A): base flanges, which found a sheet
//! metal solid from a sketch, a plate or a bent section ([`section`]);
//! edge flanges on straight edges of one; the kernel's refusals in the
//! agent's terms; and the sheet metal report ([`report`]).

pub mod allowance;
pub mod flat;
pub mod report;
pub mod section;
pub mod unfold;

use crate::doc::id::Id;
use crate::error::{Code, Error};
use crate::feature::{BodyUse, Check, FeatureKind, Given, Write};
use crate::rebuild::Built;
use ryukei::name::Derive;
use ryukei::name::Name;
use ryukei::{FlangeSize, SheetMetalError as S};
use serde_json::{Value, json};

/// A sheet metal refusal's reason (the kernel's variant in snake case),
/// what it says, and each entity it names with its role in the refusal.
pub fn reason(e: &S) -> (&'static str, &'static str, Vec<(&'static str, Name)>) {
    match e {
        S::BadTolerance => ("bad_tolerance", "a tolerance that isn't finite", vec![]),
        S::NotSheet { face } => (
            "not_sheet",
            "the solid isn't sheet metal: a face makes no flange or bend",
            vec![("face", *face)],
        ),
        S::MixedThickness { faces: [a, b] } => (
            "mixed_thickness",
            "two faces disagree about the sheet's thickness",
            vec![("a", *a), ("b", *b)],
        ),
        S::OutOfSlab { face } => (
            "out_of_slab",
            "a face stands out of the sheet between a flange's two sides",
            vec![("face", *face)],
        ),
        S::NotRadial { face } => (
            "not_radial",
            "a face meeting a bend doesn't run across it along radii",
            vec![("face", *face)],
        ),
        S::SharpBend { edge } => (
            "sharp_bend",
            "two flanges meet at a corner with no radius",
            vec![("edge", *edge)],
        ),
        S::ConicalBend { face } => (
            "conical_bend",
            "a bend between cones: only cylindrical bends are sheet metal",
            vec![("face", *face)],
        ),
        S::BendBlocked { bend, face } => (
            "bend_blocked",
            "material beside a bend with no relief",
            vec![("bend", *bend), ("face", *face)],
        ),
        S::Disconnected => (
            "disconnected",
            "the flanges and bends don't all join up",
            vec![],
        ),
        S::BendLoop { bends, faces } => (
            "bend_loop",
            "the bends close a loop",
            bends
                .iter()
                .map(|b| ("bend", *b))
                .chain(faces.iter().map(|f| ("face", *f)))
                .collect(),
        ),
        S::NoSuchBend { name } => (
            "no_such_bend",
            "no bend of the solid has this face",
            vec![("bend", *name)],
        ),
        S::NoSuchFace { name } => (
            "no_such_face",
            "no flange side of the solid has this face",
            vec![("face", *name)],
        ),
        S::BadAllowance { bend } => (
            "bad_allowance",
            "an allowance out of range for the bend",
            vec![("bend", *bend)],
        ),
        S::FlatOverlaps { faces: [a, b] } => (
            "flat_overlaps",
            "the flat would overlap itself",
            vec![("a", *a), ("b", *b)],
        ),
        S::FoldCollides { faces: [a, b] } => (
            "fold_collides",
            "flanges would fold into each other",
            vec![("a", *a), ("b", *b)],
        ),
        S::Uncertain { at } => (
            "uncertain",
            "a decision rounding left uncertain",
            vec![("at", *at)],
        ),
        S::NoSuchEdge { name } => (
            "no_such_edge",
            "no edge of the solid has this name",
            vec![("edge", *name)],
        ),
        S::NotAFlangeEdge { edge } => (
            "not_a_flange_edge",
            "no flange can be made on this edge",
            vec![("edge", *edge)],
        ),
        S::DuplicateFlange { edge } => (
            "duplicate_flange",
            "two flanges on one edge",
            vec![("edge", *edge)],
        ),
        S::FlangesMeet { vertex } => (
            "flanges_meet",
            "two flanges' bends, flanges, cuts or reliefs would overlap",
            vec![("vertex", *vertex)],
        ),
        S::BadSize { edge, .. } => (
            "bad_size",
            "a size out of range for the flange",
            vec![("edge", *edge)],
        ),
        S::ReliefNeeded { edge, vertex } => (
            "relief_needed",
            "a flange set back from an end cuts into the base there, with no relief",
            vec![("edge", *edge), ("vertex", *vertex)],
        ),
        S::ReliefOnBend {
            edge, vertex, bend, ..
        } => (
            "relief_on_bend",
            "a flange's end lies on a bend, and its relief would cut into that bend",
            vec![("edge", *edge), ("vertex", *vertex), ("bend", *bend)],
        ),
        S::FormOnBend { form, face } => (
            "form_on_bend",
            "a form borders a bend, a wall or two flanges: it must lie inside one flange",
            vec![("form", *form), ("face", *face)],
        ),
        S::FormOffFlange { form, face } => (
            "form_off_flange",
            "a form's footprint reaches past its flange's side",
            vec![("form", *form), ("face", *face)],
        ),
        S::FormsMeet { forms: [a, b] } => (
            "forms_meet",
            "two forms' footprints overlap",
            vec![("a", *a), ("b", *b)],
        ),
        S::BadFormSize { form, .. } => (
            "bad_form_size",
            "a size out of range for the form",
            vec![("form", *form)],
        ),
        S::NotSheetAfter { .. } => (
            "not_sheet_after",
            "the flanged solid isn't sheet metal",
            vec![],
        ),
    }
}

/// A setback in nanometres as millimetres rounded up to the hundredth:
/// what a hint suggests.
fn mm_up(nm: u64) -> f64 {
    (nm as f64 / 1e4).ceil() / 100.0
}

fn size_name(w: FlangeSize) -> &'static str {
    match w {
        FlangeSize::Angle => "angle",
        FlangeSize::Length => "length",
        FlangeSize::Radius => "radius",
        FlangeSize::Setback => "setback",
        FlangeSize::Relief => "relief",
    }
}

/// The kernel's refusal of a sheet metal feature (`ty`, feature `id` of
/// part `part`) on `solid`, as the feature read it (`built`):
/// `sheet_metal_failed` with its `reason`, what it says, the kernel's own
/// text (`kernel`), each entity it names (`entities`, each with its `role`:
/// a reference into the solid with its kind and origin, else its name)
/// and a `hint` where an agent can fix it. A boolean's refusal is
/// `boolean_failed`, as a cut's.
pub fn refusal(
    part: &Id,
    id: &Id,
    ty: &str,
    (solid, built): (&Id, &Built),
    e: ryukei::Error,
) -> Error {
    let entity = |role: &str, n: &Name| -> Value {
        let mut v = json!({"role": role});
        match built.body.by_name(*n) {
            Some(x) => {
                v["reference"] = json!(format!("{part}/{solid}/{n}"));
                v["kind"] = json!(crate::reference::kind(x));
                if let Some(o) = built.origins.get(&n.to_string()) {
                    v["origin"] = o.clone();
                }
            }
            None => v["name"] = json!(n.to_string()),
        }
        v
    };
    let x = match &e {
        ryukei::Error::InvalidSheetMetal(x) => x,
        ryukei::Error::InvalidBoolean(b) => return boolean(part, id, ty, solid, &entity, b, &e),
        // A form's path or loop with a sharp corner (ryucad 42.D).
        ryukei::Error::InvalidSweep(ryukei::SweepError::PathNotG1 { .. }) => {
            return Error::new(
                Code::SheetMetalFailed,
                format!("{ty} {id}: its path turns a sharp corner ({e})"),
            )
            .with("feature", id)
            .with("solid", solid)
            .with("reason", "path_not_g1")
            .with(
                "hint",
                "round the path's corners with arcs tangent to both sides",
            );
        }
        _ => {
            return Error::new(
                Code::SheetMetalFailed,
                format!("{ty} {id}: the kernel refused it ({e})"),
            )
            .with("feature", id)
            .with("solid", solid)
            .with("reason", "kernel")
            .with("kernel", format!("{e:?}"));
        }
    };
    let (why, msg, named) = reason(x);
    let mut entities: Vec<Value> = named.iter().map(|(r, n)| entity(r, n)).collect();
    let mut err = Error::new(Code::SheetMetalFailed, format!("{ty} {id}: {msg} ({e})"))
        .with("feature", id)
        .with("solid", solid)
        .with("reason", why)
        .with("kernel", format!("{e:?}"));
    match x {
        S::BadSize { what, .. } => err = err.with("what", size_name(*what)),
        S::BadFormSize { what, .. } => err = err.with("what", what.as_str()),
        S::ReliefOnBend { setback_nm, .. } => {
            err = err.with("setback", format!("{} mm", mm_up(*setback_nm)));
        }
        S::NotSheetAfter { fault } => {
            let (inner, _, named) = reason(fault);
            err = err.with("fault", inner);
            // The flanged body never came back: its entities by name.
            entities.extend(
                named
                    .iter()
                    .map(|(r, n)| json!({"role": format!("fault.{r}"), "name": n.to_string()})),
            );
        }
        _ => {}
    }
    let at = |n: &Name| format!("{part}/{solid}/{n}");
    let hint = match x {
        S::BendLoop { .. } => Some("the bends close a loop, which can't unfold: cut a rip (a thin cut through one corner's bend) and unfold again".to_owned()),
        S::ReliefNeeded { vertex, .. } => Some(format!(
            "give that end a relief: --end-relief {}=rectangular,1mm,0.5mm (or obround, tear), or the flange a --relief",
            at(vertex)
        )),
        S::ReliefOnBend { vertex, setback_nm, .. } => Some(format!(
            "that end lies on a bend: set it back past its relief (--end-setback {}={}mm), or leave its setback at 0 for the automatic notch into the bend",
            at(vertex),
            mm_up(*setback_nm)
        )),
        S::BendBlocked { .. } => Some("the solid keeps material beside the bend's end, where the face named faces it: cut that material back to the bend line, or give the flange that made the bend a setback and a relief at that end".to_owned()),
        S::FlangesMeet { vertex } => Some(format!(
            "set back the flanges' ends at that vertex past their bends' radius and thickness plus their reliefs' width and depth (--end-setback {}=…), or flange one of the edges alone; every corner set back the same way meets alike",
            at(vertex)
        )),
        S::NotAFlangeEdge { .. } => Some("a flange's edge is a straight edge between a side of the sheet and a planar wall square to it: name an edge of the rim on the side the flange folds towards".to_owned()),
        S::NotSheet { .. } | S::OutOfSlab { .. } | S::NotRadial { .. } | S::SharpBend { .. }
        | S::ConicalBend { .. } | S::MixedThickness { .. } | S::Disconnected => {
            Some("the solid isn't sheet metal: the face named breaks it. Found sheet metal with a base_flange, or remove what stands out of the sheet".to_owned())
        }
        _ => None,
    };
    if let Some(h) = hint {
        err = err.with("hint", h);
    }
    if !entities.is_empty() {
        err = err.with("entities", entities);
    }
    err
}

/// A flange's `not_sheet_after` where its edges end on bends (`ends`,
/// vertices of solid `solid`): the hint names those ends and what makes
/// them build. With none, the error as it was.
fn with_bend_ends(err: Error, part: &Id, solid: &Id, ends: &[Name]) -> Error {
    let Some(first) = ends.first() else {
        return err;
    };
    let list: Vec<String> = ends.iter().map(|v| format!("{part}/{solid}/{v}")).collect();
    let v = format!("{part}/{solid}/{first}");
    err.with(
        "hint",
        format!(
            "the flange's edge ends on a bend at {}: leave that end's setback at 0 for the automatic notch into the bend, or set it back past a relief (--end-setback {v}=2mm --end-relief {v}=rectangular,1mm,0.5mm)",
            list.join(", ")
        ),
    )
}

/// An unfold's `bend_blocked` (`e`, of `solid` as `built`) with what
/// clears it, where a flange feature of `part` made the bend: every end of
/// that feature's edges with material beside it, and how deep a corner
/// would have to be cut back there, unless a flange runs another way and
/// may share it (#2243). An edit replaces all of a flange's end settings,
/// so it lists the ends already set too. It gives no setback or relief
/// to use: one that suits every sheet, corner and neighbouring flange
/// isn't known without building the part. Any other refusal, and a bend
/// no flange made, as [`refusal`] leaves it.
pub(crate) fn unfold_refusal(
    part: &Part,
    solids: &Solids,
    (id, ty): (&Id, &str),
    (solid, built): (&Id, &Built),
    model: &ryukei::sheet_metal::SheetModel,
    before: &dyn Results,
    e: ryukei::Error,
) -> Error {
    let hint = match &e {
        ryukei::Error::InvalidSheetMetal(S::BendBlocked { bend, .. }) => {
            blocked_hint(part, solids, built, model, before, *bend)
        }
        _ => None,
    };
    let err = refusal(&part.id, id, ty, (solid, built), e);
    match hint {
        Some(h) => err.with("hint", h),
        None => err,
    }
}

fn blocked_hint(
    part: &Part,
    solids: &Solids,
    built: &Built,
    model: &ryukei::sheet_metal::SheetModel,
    before: &dyn Results,
    bend: Name,
) -> Option<String> {
    let o = built.origins.get(&bend.to_string())?;
    let id = Id::parse(o["feature"].as_str()?, "feature").ok()?;
    let f = part.features.get(&id)?.as_ref().ok()?.flange()?;
    let r = resolve(part, solids, &id, f, before).ok()?;
    // The flange of the feature that made a bend.
    let of = |bend: Name| {
        let o = built.origins.get(&bend.to_string())?;
        r.flanges
            .iter()
            .find(|x| o["feature"] == id.as_str() && o["flange_of"] == x.edge.to_string())
    };
    let x = of(bend)?;
    // The end of a flanged edge nearer a blocking face, a plane square to
    // the edge at the bend's end.
    let vertex = |bend: Name, face: Name| {
        let EntityId::Face(blocking) = built.body.by_name(face)? else {
            return None;
        };
        let plane = built.body.surface(built.body.face(blocking)?.surface)?;
        let EntityId::Edge(edge) = r.built.body.by_name(of(bend)?.edge)? else {
            return None;
        };
        let edge = r.built.body.edge(edge)?;
        let ends = [
            r.built.body.vertex(edge.start)?,
            r.built.body.vertex(edge.end)?,
        ];
        let [d0, d1] = ends.map(|v| plane.project(v.point).point.distance(v.point));
        Some(ends[usize::from(d1 < d0)].name)
    };
    let mut blocked: Vec<Name> = ryukei::sheet_metal::blocked_ends(&built.body, model)
        .ok()?
        .into_iter()
        .filter_map(|(bend, face)| vertex(bend, face))
        .collect();
    blocked.sort();
    blocked.dedup();
    let t = ryukei::sheet_metal::recognize_with(
        &r.built.body,
        &SheetOptions::default(),
        &crate::form::sites(r.built),
    )
    .ok()?
    .thickness;
    let deep = match x.position {
        FlangePosition::MaterialInside => x.radius + t,
        FlangePosition::MaterialOutside => x.radius,
        FlangePosition::BendOutside => return None,
    };
    // Cut to one flange's depth alone, a corner another flange shares can
    // keep a post as wide as the sheet is thick, which breaks that flange.
    let axis = |n: Name| {
        let EntityId::Face(f) = built.body.by_name(n)? else {
            return None;
        };
        match built.body.surface(built.body.face(f)?.surface)? {
            s @ ryukei::geom::Surface::Cylinder(_) => Some(s.frame()?.z()),
            _ => None,
        }
    };
    let own = axis(bend)?;
    let shared = built.origins.iter().any(|(n, o)| {
        o["part"] == "bend"
            && Name::parse_hex(n)
                .and_then(axis)
                .is_some_and(|z| z.dot(own).abs() < 0.999)
    });
    let deep = if shared {
        " (to both flanges' bend lines in one cut, where the next edge is flanged too)".to_owned()
    } else {
        format!(
            ", {}mm in from the flanged edge",
            mm_up((deep * 1e9).round() as u64)
        )
    };
    let list = |names: &[Name]| {
        names
            .iter()
            .map(|v| format!("{}/{}/{v}", part.id, r.target))
            .collect::<Vec<_>>()
            .join(" and ")
    };
    let mut set: Vec<Name> = f.ends.iter().map(|e| e.vertex.name).collect();
    set.retain(|v| !blocked.contains(v));
    let set = if set.is_empty() {
        String::new()
    } else {
        format!(" with the ends it sets already, {}", list(&set))
    };
    let (ends, those, corners) = match blocked.len() {
        0 => return None,
        1 => ("end", "that end with a relief", "that corner"),
        _ => ("ends", "those ends with reliefs", "those corners"),
    };
    Some(format!(
        "the plate keeps material beside the {ends} of flange {id}'s bend, at {}, where it faces the bend: set the flange back at {those} (--end-setback, --end-relief), all in one edit{set}, since an edit replaces every end setting of the flange, or cut {corners} back to the bend line{deep}",
        list(&blocked),
    ))
}

/// A flange's boolean refused, as `boolean_failed`.
fn boolean(
    part: &Id,
    id: &Id,
    ty: &str,
    solid: &Id,
    entity: &dyn Fn(&str, &Name) -> Value,
    b: &ryukei::BooleanError,
    e: &ryukei::Error,
) -> Error {
    use ryukei::BooleanError as B;
    let _ = part;
    let (msg, faces): (&str, Vec<Value>) = match b {
        B::Unsupported { a, b } => (
            "the flange's faces meet on surfaces the kernel can't intersect yet",
            vec![entity("a", a), entity("b", b)],
        ),
        B::Uncertain { a, b } => (
            "where the flange's faces meet the solid stays uncertain",
            vec![entity("a", a), entity("b", b)],
        ),
        B::NonManifold { faces, .. } => (
            "the flange would touch the solid along an edge or at a point",
            faces.iter().map(|f| entity("face", f)).collect(),
        ),
        _ => ("the flange's boolean refused it", Vec::new()),
    };
    let mut err = Error::new(Code::BooleanFailed, format!("{ty} {id}: {msg}"))
        .with("feature", id)
        .with("target", solid)
        .with("kernel", format!("{e:?}"));
    if !faces.is_empty() {
        err = err.with("faces", faces);
    }
    err
}

use crate::doc::project::Part;
use crate::doc::sheet_metal::BaseFlange;
use crate::rebuild::{Results, Run};
use ryukei::sheet_metal::SheetOptions;

/// A base flange's solid: its sketch's closed loops extruded by its
/// thickness (a plate, named as the same extrude's faces are), or its
/// one open chain offset into a bent section and extruded by its depth;
/// then recognized as sheet metal of its thickness.
pub fn base_flange(
    part: &Part,
    id: &Id,
    b: &BaseFlange,
    before: &dyn Results,
    run: &Run,
) -> crate::error::Result<Built> {
    run.job.check()?;
    let solved = crate::rebuild::sketch_input(part, id, &b.sketch, before)?;
    let key = crate::rebuild::op_key(&part.id, id);
    let t = b.thickness.meters();
    let kernel = |e: ryukei::Error| {
        Error::new(Code::RebuildFailed, format!("base_flange {id}: {e}"))
            .with("feature", id)
            .with("kernel", format!("{e:?}"))
    };
    let (made, origins) = match &b.section {
        None => {
            let (valid, keys) = crate::profile::profile(&part.id, &b.sketch, solved, &b.loops)
                .map_err(|e| e.with("feature", id).with("sketch", &b.sketch))?;
            let n = valid.frame().z().get();
            let dir = if b.reverse { -n } else { n };
            let made = ryukei::sweep::extrude(key, &valid, dir, 0.0, t).map_err(kernel)?;
            let mut origins = crate::profile::origins(key, &b.sketch, &valid, &keys);
            for o in origins.values_mut() {
                o["feature"] = json!(id);
            }
            (made, origins)
        }
        Some(sec) => {
            let w = section::walk(&b.sketch, solved)
                .map_err(|e| e.with("feature", id).with("sketch", &b.sketch))?;
            let s = section::profile(
                &part.id,
                &b.sketch,
                solved,
                &w,
                t,
                b.radius.meters(),
                !b.reverse,
            )
            .map_err(|e| e.with("feature", id).with("sketch", &b.sketch))?;
            let n = s.valid.frame().z().get();
            let d = sec.depth.meters();
            let (lo, hi) = if sec.symmetric {
                (-d / 2.0, d / 2.0)
            } else {
                (0.0, d)
            };
            let made = ryukei::sweep::extrude(key, &s.valid, n, lo, hi).map_err(kernel)?;
            (made, section::origins(key, id, &b.sketch, &s))
        }
    };
    let built = crate::rebuild::finish(id, "base_flange", made, origins)?;
    let model = ryukei::sheet_metal::recognize(&built.body, &SheetOptions::default())
        .map_err(|e| refusal(&part.id, id, "base_flange", (id, &built), e))?;
    if (model.thickness - t).abs() > model.tolerance {
        return Err(Error::new(
            Code::SheetMetalFailed,
            format!("base_flange {id}: it reads as sheet {} m thick, not its thickness {t} m: the sketch is narrower somewhere than the sheet is thick", model.thickness),
        )
        .with("feature", id)
        .with("solid", id)
        .with("reason", "thickness_mismatch")
        .with("thickness_m", t)
        .with("read_m", model.thickness));
    }
    run.job.check()?;
    Ok(built)
}

use crate::doc::files::Feature;
use crate::doc::reference::Reference;
use crate::doc::sheet_metal::{Flange, Measured, Position, Relief};
use crate::solid::Solids;
use ryukei::sheet_metal::{EdgeFlange, FlangePosition, Measure};
use ryukei::topo::EntityId;

/// What an edge flange acts on as its view of it holds it, and what it
/// asks the kernel for: an [`EdgeFlange`] per edge in the order it lists
/// them, every size in meters and radians, each end's setback and relief
/// at the end of the edge its vertex is.
pub(crate) struct Resolved<'a> {
    pub target: &'a Id,
    pub built: &'a Built,
    pub flanges: Vec<EdgeFlange>,
}

/// The kernel's relief for a file's.
pub(crate) fn kernel_relief(r: &Relief) -> ryukei::sheet_metal::Relief {
    use ryukei::sheet_metal::Relief as K;
    match r {
        Relief::None => K::None,
        Relief::Rectangular { width, depth } => K::Rectangular {
            width: width.meters(),
            depth: depth.meters(),
        },
        Relief::Obround { width, depth } => K::Obround {
            width: width.meters(),
            depth: depth.meters(),
        },
        Relief::Tear { width } => K::Tear {
            width: width.meters(),
        },
    }
}

/// The base flange that founded `target`, if one did: its settings are
/// what the solid's features inherit.
pub fn founder<'a>(part: &'a Part, target: &Id) -> Option<&'a crate::doc::sheet_metal::BaseFlange> {
    part.features.get(target)?.as_ref().ok()?.base_flange()
}

/// Resolves an edge flange (feature `id`) against `before`: every
/// reference a face, edge or vertex of its target as it sees it
/// (`targets_mixed` for another solid's, `reference_wrong_kind` for the
/// wrong kind), every end vertex an end of an edge it lists
/// (`invalid_param`), and a radius, its own or its founder's
/// (`invalid_param` at `/radius` when its target has no base flange).
pub(crate) fn resolve<'a>(
    part: &Part,
    solids: &Solids,
    id: &Id,
    f: &'a Flange,
    before: &'a dyn Results,
) -> crate::error::Result<Resolved<'a>> {
    let target = &f.target;
    for (role, r) in f.references() {
        if r.feature != *target {
            return Err(Error::new(
                Code::TargetsMixed,
                format!(
                    "flange {id}: its {role} {} is of {}, not of its target {target}; a flange acts on one solid",
                    r.text(&part.id),
                    r.feature
                ),
            )
            .with("feature", id)
            .with("role", &role)
            .with("solids", [target.as_str(), r.feature.as_str()]));
        }
    }
    let built = crate::rebuild::target(part, solids, id, target, before)?;
    let kind = |role: &str, r: &Reference, want: &str| -> crate::error::Result<EntityId> {
        let (_, e) = crate::reference::resolve(
            part,
            part.order(),
            id,
            role,
            crate::reference::Follow::One,
            r,
            before,
        )?;
        let ok = matches!(
            (want, e),
            ("an edge", EntityId::Edge(_))
                | ("a face", EntityId::Face(_))
                | ("a vertex", EntityId::Vertex(_))
        );
        if ok {
            Ok(e)
        } else {
            Err(crate::reference::wrong_kind(
                part,
                id,
                role,
                r,
                crate::reference::kind(e),
                want,
            ))
        }
    };
    let founder = founder(part, target);
    let radius = match (&f.radius, founder) {
        (Some(q), _) => q.meters(),
        (None, Some(b)) => b.radius.meters(),
        (None, None) => {
            return Err(Error::new(
                Code::InvalidParam,
                format!("flange {id}: its target {target} wasn't founded by a base flange, so it has no inner bend radius to take: give the flange its radius"),
            )
            .with("feature", id)
            .with("pointer", "/radius"));
        }
    };
    let relief = f
        .relief
        .as_ref()
        .or(founder.map(|b| &b.relief))
        .map_or(ryukei::sheet_metal::Relief::None, kernel_relief);
    let setback = f.setback.as_ref().map_or(0.0, |q| q.meters());
    // Each end's vertex by name.
    let mut ends = Vec::with_capacity(f.ends.len());
    for (i, e) in f.ends.iter().enumerate() {
        kind(&format!("ends.{i}.vertex"), &e.vertex, "a vertex")?;
        ends.push((i, e.vertex.name, e));
    }
    let mut used = vec![false; ends.len()];
    let mut flanges = Vec::with_capacity(f.edges.len());
    for (i, x) in f.edges.iter().enumerate() {
        let role = if x.side.is_some() {
            format!("edges.{i}.edge")
        } else {
            format!("edges.{i}")
        };
        let EntityId::Edge(eid) = kind(&role, &x.edge, "an edge")? else {
            unreachable!("asked for an edge")
        };
        let side = match &x.side {
            Some(s) => {
                kind(&format!("edges.{i}.side"), s, "a face")?;
                Some(s.name)
            }
            None => None,
        };
        let edge = built.body.edge(eid).expect("a live edge");
        let at = |v| built.body.vertex(v).expect("a live vertex").name;
        let mut setbacks = [setback; 2];
        let mut reliefs = [relief; 2];
        for (k, v) in [at(edge.start), at(edge.end)].into_iter().enumerate() {
            for (j, (_, name, e)) in ends.iter().enumerate() {
                if *name == v {
                    used[j] = true;
                    if let Some(q) = &e.setback {
                        setbacks[k] = q.meters();
                    }
                    if let Some(r) = &e.relief {
                        reliefs[k] = kernel_relief(r);
                    }
                }
            }
        }
        flanges.push(EdgeFlange {
            edge: x.edge.name,
            side,
            angle: f.angle.radians(),
            length: f.length.meters(),
            measured: match f.measured {
                Measured::OuterMould => Measure::OuterMould,
                Measured::InnerMould => Measure::InnerMould,
                Measured::Tangent => Measure::Tangent,
            },
            radius,
            position: match f.position {
                Position::MaterialInside => FlangePosition::MaterialInside,
                Position::MaterialOutside => FlangePosition::MaterialOutside,
                Position::BendOutside => FlangePosition::BendOutside,
            },
            setbacks,
            reliefs,
        });
    }
    if let Some(j) = used.iter().position(|u| !u) {
        let (i, _, e) = &ends[j];
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "flange {id}: its end {} isn't an end of any edge it flanges",
                e.vertex.text(&part.id)
            ),
        )
        .with("feature", id)
        .with("pointer", format!("/ends/{i}/vertex")));
    }
    Ok(Resolved {
        target,
        built,
        flanges,
    })
}

use crate::rebuild::{Made, Origins};
use ryukei::name::{Event, OpKey, Role, SheetMetalRole, ToolKey};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The `EdgeFlange`s flange feature `f` of `part` resolves to, against
/// `session`'s current rebuild: what the kernel is asked, for the bar
/// (`tests/sheet_metal_flat_bar.rs`).
#[doc(hidden)]
pub fn resolve_for_bar(
    session: &mut crate::session::Session,
    part: &Id,
    f: &str,
) -> Vec<ryukei::sheet_metal::EdgeFlange> {
    let p = session.project().part(part).expect("the part").clone();
    let id = Id::parse(f, "feature").expect("a feature ID");
    let flange = p.features[&id]
        .as_ref()
        .ok()
        .and_then(Feature::flange)
        .expect("a flange")
        .clone();
    let results = session.rebuilt(part).expect("rebuilt").clone();
    resolve(&p, &Solids::of(&p), &id, &flange, &results)
        .expect("the flange resolves")
        .flanges
}

/// An edge flange: its target as it sees it, through one kernel call
/// under the feature's key. The request's cancel is checked before and
/// after it: the kernel's sheet metal calls take none.
pub fn flange(
    part: &Part,
    solids: &Solids,
    id: &Id,
    f: &Flange,
    before: &dyn Results,
    run: &Run,
) -> crate::error::Result<Made> {
    let r = resolve(part, solids, id, f, before)?;
    let key = crate::rebuild::op_key(&part.id, id);
    run.job.check()?;
    let forms = crate::form::sites(r.built);
    let made = ryukei::sheet_metal::flange_with(
        key,
        &r.built.body,
        &r.flanges,
        &SheetOptions::default(),
        &forms,
    )
    .map_err(|e| {
        let after = matches!(e, ryukei::Error::InvalidSheetMetal(S::NotSheetAfter { .. }));
        let err = refusal(&part.id, id, "flange", (r.target, r.built), e);
        if !after {
            return err;
        }
        let ends =
            ryukei::sheet_metal::bend_ends(&r.built.body, &r.flanges, &SheetOptions::default())
                .unwrap_or_default();
        with_bend_ends(err, &part.id, r.target, &ends)
    })?;
    run.job.check()?;
    let origins = flange_origins(id, key, r.built, &r.flanges, &made);
    let built = crate::rebuild::finish(id, "flange", made, origins)?;
    Ok(Made::new(vec![(r.target.clone(), Arc::new(built))]))
}

/// A flange's origins: what its booleans `Placed` from one edge's bend,
/// flange, cut or bend-end notch is `{feature, flange_of: <edge>, part:
/// bend | flange | cut | bend_end}`, carried through splits and merges; a name the target had keeps
/// its origin; anything else is the feature's.
fn flange_origins(
    id: &Id,
    key: OpKey,
    target: &Built,
    flanges: &[EdgeFlange],
    made: &(ryukei::topo::Body, ryukei::name::Journal),
) -> Origins {
    let mut tools: BTreeMap<ToolKey, (Name, &'static str)> = BTreeMap::new();
    for x in flanges {
        for (role, word) in [
            (SheetMetalRole::Bend, "bend"),
            (SheetMetalRole::Flange, "flange"),
            (SheetMetalRole::Cut, "cut"),
        ] {
            let k = Name::derive(key, Role::SheetMetal(role), &[x.edge]).to_u128();
            tools.insert(ToolKey(k), (x.edge, word));
        }
        if let Some(ryukei::topo::EntityId::Edge(e)) = target.body.by_name(x.edge) {
            let ed = target.body.edge(e).expect("an edge of the target");
            for v in [ed.start, ed.end] {
                let vn = target.body.vertex(v).expect("a vertex of the target").name;
                let k = ryukei::sheet_metal::notch_key(key, x.edge, vn);
                tools.insert(ToolKey(k), (x.edge, "bend_end"));
            }
        }
    }
    let mut from: BTreeMap<Name, (Name, &'static str)> = BTreeMap::new();
    for e in made.1.events() {
        match e {
            Event::Placed { tool, to, .. } => {
                if let Some(t) = tools.get(tool) {
                    from.insert(*to, *t);
                }
            }
            Event::Split { parent, children } => {
                if let Some(t) = from.get(parent).copied() {
                    for c in children {
                        from.insert(*c, t);
                    }
                }
            }
            Event::Merged { parents, child } => {
                if let Some(t) = parents.iter().find_map(|p| from.get(p).copied()) {
                    from.insert(*child, t);
                }
            }
            _ => {}
        }
    }
    crate::rebuild::names(&made.0)
        .into_iter()
        .map(|n| {
            let k = n.to_string();
            let o = match (from.get(&n), target.origins.get(&k)) {
                (Some((edge, part)), _) => {
                    json!({"feature": id, "flange_of": edge.to_string(), "part": part})
                }
                (None, Some(o)) => o.clone(),
                (None, None) => json!({"feature": id}),
            };
            (k, o)
        })
        .collect()
}

/// An allowance by its value (the bits it evaluates to), never its text:
/// the same expression over a changed parameter is another allowance.
pub fn allowance_value(a: &crate::doc::sheet_metal::Allowance) -> Value {
    use crate::doc::sheet_metal::Allowance;
    match a {
        Allowance::KFactor(k) => json!({"k_factor": format!("{:?}", k.number())}),
        Allowance::Deduction(q) => json!({"deduction_m": format!("{:?}", q.meters())}),
        Allowance::Length(q) => json!({"allowance_m": format!("{:?}", q.meters())}),
    }
}

/// What a flange or unfold reads of its founder that shapes no body of
/// the founder's own, by value: a flange's radius and relief, an unfold's
/// allowance when it gives none (a parameter the founder's settings read
/// is the feature's input too, and its file names no such parameter).
/// Its input hash adds them. `None` for anything else.
pub fn founder_settings(part: &Part, f: &Feature) -> Option<Value> {
    if let Some(u) = f.unfold() {
        if u.allowance.is_some() {
            return None;
        }
        let b = founder(part, &u.target)?;
        return Some(allowance_value(&b.allowance));
    }
    let b = founder(part, &f.flange()?.target)?;
    Some(json!({
        "radius_m": format!("{:?}", b.radius.meters()),
        "relief": format!("{:?}", kernel_relief(&b.relief)),
    }))
}

use crate::doc::files::Obj;
use crate::proto::FeatureFields;

/// What the CLI sends for a sheet metal feature in other features'
/// fields, read as its own: an extent of only a length is a flange's
/// `length` (the CLI's `--length`), and a hole's blind depth a base
/// flange's `depth` (`--depth`). The fields are taken out of `f`, so
/// `only` sees them as the feature's.
pub fn take_given(ty: &str, f: &mut FeatureFields) {
    if ty == "flange"
        && f.length.is_none()
        && let Some(Value::Object(e)) = &f.extent
        && e.len() == 1
        && let Some(l) = e.get("length")
    {
        f.length = Some(l.clone());
        f.extent = None;
    }
    if ty == "base_flange"
        && let Some(Value::Object(d)) = &f.depth
        && let Some(b) = d.get("blind")
        && d.len() == 1
    {
        f.depth = Some(b.clone());
    }
}

/// A base flange or flange (`ty`) from `current`'s fields (none for a new
/// one) with what was given laid over them; references are given as
/// text (`<part>/<solid>/<name>`).
pub fn from_given(
    ty: &str,
    current: Option<&Feature>,
    f: &FeatureFields,
    part: &Id,
    unit: crate::units::Unit,
    env: &crate::expr::Env,
) -> crate::error::Result<Feature> {
    let mut v = match current {
        Some(Feature::BaseFlange(b)) => b.fields(),
        Some(Feature::Flange(x)) => x.fields(),
        Some(Feature::Unfold(u)) => u.fields(),
        Some(Feature::Refold(x)) => x.fields(),
        _ => json!({}),
    };
    let o = v.as_object_mut().expect("fields are an object");
    let reference = |t: &str, at: &str| -> crate::error::Result<Value> {
        Ok(Reference::parse(t, part)
            .map_err(|e| e.with("pointer", at))?
            .to_json())
    };
    let text = |x: &Value, what: &str| -> crate::error::Result<String> {
        x.as_str().map(str::to_owned).ok_or_else(|| {
            Error::new(Code::InvalidParam, format!("{what} is given as text")).with("param", what)
        })
    };
    // A field whose `""` drops it.
    let put = |o: &mut serde_json::Map<String, Value>, k: &str, x: &Option<Value>| match x {
        Some(Value::String(s)) if s.is_empty() => {
            o.remove(k);
        }
        Some(x) => {
            o.insert(k.into(), x.clone());
        }
        None => {}
    };
    if ty == "base_flange" {
        if let Some(s) = &f.sketch {
            o.insert("sketch".into(), json!(s));
        }
        if let Some(l) = &f.loops {
            if l.is_empty() {
                o.remove("loops");
            } else {
                o.insert("loops".into(), json!(l));
            }
        }
        for (k, x) in [
            ("thickness", &f.thickness),
            ("radius", &f.radius),
            ("allowance", &f.allowance),
            ("relief", &f.relief),
        ] {
            put(o, k, x);
        }
        put(o, "depth", &f.depth);
        if o.get("depth").is_none() {
            o.remove("symmetric");
        }
        for (k, x) in [("reverse", f.reverse), ("symmetric", f.symmetric)] {
            match x {
                Some(true) => {
                    o.insert(k.into(), json!(true));
                }
                Some(false) => {
                    o.remove(k);
                }
                None => {}
            }
        }
        let mut r = Obj::new(&v, "")?;
        let b = crate::doc::sheet_metal::BaseFlange::from_fields(&mut r, unit, env)?;
        r.finish()?;
        return Ok(Feature::BaseFlange(Box::new(b)));
    }
    match (&f.target, &f.targets) {
        (Some(_), Some(_)) => {
            return Err(Error::new(
                Code::Usage,
                format!("give a {ty}'s target once"),
            ));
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
                    format!("a {ty} acts on one target, not {}", ts.len()),
                )
                .with("param", "targets"));
            }
        },
        (None, None) => {}
    }
    if ty == "unfold" || ty == "refold" {
        if let Some(t) = &f.fixed_face {
            if t.is_empty() {
                o.remove("fixed");
            } else {
                o.insert("fixed".into(), reference(t, "/fixed")?);
            }
        }
        if let Some(only) = &f.only {
            if only.is_empty() {
                o.remove("only");
            } else {
                let refs = only
                    .iter()
                    .enumerate()
                    .map(|(i, t)| reference(t, &format!("/only/{i}")))
                    .collect::<crate::error::Result<Vec<_>>>()?;
                o.insert("only".into(), json!(refs));
            }
        }
        if ty == "refold" {
            if let Some(u) = &f.unfold {
                o.insert("unfold".into(), json!(u));
            }
            let mut r = Obj::new(&v, "")?;
            let x = crate::doc::sheet_metal::Refold::from_fields(&mut r)?;
            r.finish()?;
            return Ok(Feature::Refold(Box::new(x)));
        }
        put(o, "allowance", &f.allowance);
        if let Some(bs) = &f.bends {
            let Value::Array(bs) = bs else {
                return Err(Error::new(
                    Code::InvalidParam,
                    "an unfold's bends are a list of {bend, k_factor | deduction | allowance}",
                )
                .with("param", "bends"));
            };
            let mut out = Vec::with_capacity(bs.len());
            for (i, b) in bs.iter().enumerate() {
                let mut b = b.clone();
                let t = text(&b["bend"], "bends")?;
                b["bend"] = reference(&t, &format!("/bends/{i}/bend"))?;
                out.push(b);
            }
            if out.is_empty() {
                o.remove("bends");
            } else {
                o.insert("bends".into(), Value::Array(out));
            }
        }
        let mut r = Obj::new(&v, "")?;
        let x = crate::doc::sheet_metal::Unfold::from_fields(&mut r, unit, env)?;
        r.finish()?;
        return Ok(Feature::Unfold(Box::new(x)));
    }
    if let Some(es) = &f.edges {
        let refs = es
            .iter()
            .enumerate()
            .map(|(i, t)| reference(t, &format!("/edges/{i}")))
            .collect::<crate::error::Result<Vec<_>>>()?;
        o.insert("edges".into(), json!(refs));
    }
    if let Some(sides) = &f.sides {
        let Value::Array(sides) = sides else {
            return Err(Error::new(
                Code::InvalidParam,
                "a flange's sides are a list of {edge, side}",
            )
            .with("param", "sides"));
        };
        let edges = o.get_mut("edges").and_then(Value::as_array_mut);
        let Some(edges) = edges else {
            return Err(Error::new(
                Code::InvalidParam,
                "give a flange's edges before their sides",
            )
            .with("param", "sides"));
        };
        // Every edge back to its reference alone, then each side given.
        for e in edges.iter_mut() {
            if let Some(x) = e.get("edge").cloned() {
                *e = x;
            }
        }
        for (i, s) in sides.iter().enumerate() {
            let edge = reference(&text(&s["edge"], "sides")?, &format!("/sides/{i}/edge"))?;
            let side = reference(&text(&s["side"], "sides")?, &format!("/sides/{i}/side"))?;
            let Some(e) = edges.iter_mut().find(|e| **e == edge) else {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("side {i} names an edge the flange doesn't list"),
                )
                .with("param", "sides"));
            };
            *e = json!({"edge": edge, "side": side});
        }
    }
    for (k, x) in [
        ("angle", &f.angle),
        ("length", &f.length),
        ("radius", &f.radius),
        ("relief", &f.relief),
        ("setback", &f.setback),
    ] {
        put(o, k, x);
    }
    for (k, x, default) in [
        ("measured", &f.measured, "outer_mould"),
        ("position", &f.position, "material_inside"),
    ] {
        if let Some(w) = x {
            if w == default {
                o.remove(k);
            } else {
                o.insert(k.into(), json!(w));
            }
        }
    }
    if let Some(ends) = &f.ends {
        let Value::Array(ends) = ends else {
            return Err(Error::new(
                Code::InvalidParam,
                "a flange's ends are a list of {vertex, setback?, relief?}",
            )
            .with("param", "ends"));
        };
        let mut out = Vec::with_capacity(ends.len());
        for (i, e) in ends.iter().enumerate() {
            let mut e = e.clone();
            let t = text(&e["vertex"], "ends")?;
            e["vertex"] = reference(&t, &format!("/ends/{i}/vertex"))?;
            out.push(e);
        }
        if out.is_empty() {
            o.remove("ends");
        } else {
            o.insert("ends".into(), Value::Array(out));
        }
    }
    let mut r = Obj::new(&v, "")?;
    let x = Flange::from_fields(&mut r, unit, env)?;
    r.finish()?;
    Ok(Feature::Flange(Box::new(x)))
}

/// Refuses a base flange or flange (feature `id` of `part`, as a write
/// would leave it) that can't be read now: a base flange's sketch not a
/// sketch before it, its loops or chain not a profile; a flange's
/// references not resolving to the kinds it wants, its ends not its
/// edges' vertices, no radius where its founder gives none; an unfold's
/// references, bends, fixed face and allowances; a refold's unfold and
/// bends. What the kernel makes of them only rebuild can tell.
pub fn check(part: &Part, id: &Id, f: &Feature, results: &dyn Results) -> crate::error::Result<()> {
    match f {
        Feature::BaseFlange(b) => {
            let solved = crate::rebuild::sketch_input(part, id, &b.sketch, results)?;
            match &b.section {
                None => crate::profile::profile(&part.id, &b.sketch, solved, &b.loops).map(drop),
                Some(_) => {
                    let w = section::walk(&b.sketch, solved)?;
                    section::profile(
                        &part.id,
                        &b.sketch,
                        solved,
                        &w,
                        b.thickness.meters(),
                        b.radius.meters(),
                        !b.reverse,
                    )
                    .map(drop)
                }
            }
            .map_err(|e| e.with("feature", id).with("sketch", &b.sketch))
        }
        Feature::Flange(x) => resolve(part, &Solids::of(part), id, x, results).map(drop),
        Feature::Unfold(u) => unfold::resolve(part, &Solids::of(part), id, u, results).map(drop),
        Feature::Refold(x) => {
            unfold::refold_resolve(part, &Solids::of(part), id, x, results).map(drop)
        }
        _ => Ok(()),
    }
}

/// A bend allowance as reports give it: its form and its quantity.
fn allowance_report(a: &crate::doc::sheet_metal::Allowance) -> Value {
    use crate::doc::sheet_metal::Allowance;
    match a {
        Allowance::KFactor(k) => json!({"k_factor": k.report()}),
        Allowance::Deduction(q) => json!({"deduction": q.report()}),
        Allowance::Length(q) => json!({"allowance": q.report()}),
    }
}

/// A base flange or flange as output reports it: its file's fields, every
/// quantity as written and in meters (`{value, m}`, a K-factor
/// `{value, number}`), every reference as text, a base flange's `reverse`
/// and `symmetric` always; a flange's `measured` and `position` always,
/// and its `radius` and `relief` resolved, those its founder gave listed
/// in `inherited`.
pub fn report(project_part: &Part, f: &Feature) -> Value {
    let part = &project_part.id;
    let relief = |r: &Relief| {
        let mut v = r.to_json();
        match r {
            Relief::None => {}
            Relief::Rectangular { width, depth } | Relief::Obround { width, depth } => {
                v["width"] = width.report();
                v["depth"] = depth.report();
            }
            Relief::Tear { width } => v["width"] = width.report(),
        }
        v
    };
    match f {
        Feature::BaseFlange(b) => {
            let mut v = b.fields();
            v["thickness"] = b.thickness.report();
            v["radius"] = b.radius.report();
            v["reverse"] = json!(b.reverse);
            if let Some(s) = &b.section {
                v["depth"] = s.depth.report();
                v["symmetric"] = json!(s.symmetric);
            }
            v["allowance"] = allowance_report(&b.allowance);
            v["relief"] = relief(&b.relief);
            v
        }
        Feature::Flange(x) => {
            let mut v = x.fields();
            v["angle"] = x.angle.report();
            v["length"] = x.length.report();
            v["measured"] = json!(x.measured.as_str());
            v["position"] = json!(x.position.as_str());
            v["setback"] = x
                .setback
                .as_ref()
                .map_or(json!({"value": "0 mm", "m": 0.0}), |q| q.report());
            let founder = founder(project_part, &x.target);
            let mut inherited = Vec::new();
            match (&x.radius, founder) {
                (Some(q), _) => v["radius"] = q.report(),
                (None, Some(b)) => {
                    v["radius"] = b.radius.report();
                    inherited.push("radius");
                }
                (None, None) => v["radius"] = Value::Null,
            }
            match (&x.relief, founder) {
                (Some(r), _) => v["relief"] = relief(r),
                (None, Some(b)) => {
                    v["relief"] = relief(&b.relief);
                    inherited.push("relief");
                }
                (None, None) => v["relief"] = relief(&Relief::None),
            }
            v["inherited"] = json!(inherited);
            for (i, e) in x.ends.iter().enumerate() {
                if let Some(q) = &e.setback {
                    v["ends"][i]["setback"] = q.report();
                }
                if let Some(r) = &e.relief {
                    v["ends"][i]["relief"] = relief(r);
                }
            }
            for (role, r) in x.references() {
                let at = format!("/{}", role.replace('.', "/"));
                *v.pointer_mut(&at).expect("its own reference") = json!(r.text(part));
            }
            v
        }
        Feature::Unfold(u) => {
            let mut v = u.fields();
            let mut inherited = Vec::new();
            match (&u.allowance, founder(project_part, &u.target)) {
                (Some(a), _) => v["allowance"] = allowance_report(a),
                (None, Some(b)) => {
                    v["allowance"] = allowance_report(&b.allowance);
                    inherited.push("allowance");
                }
                (None, None) => v["allowance"] = Value::Null,
            }
            v["inherited"] = json!(inherited);
            for (i, b) in u.bends.iter().enumerate() {
                let mut x = allowance_report(&b.allowance);
                x["bend"] = b.bend.to_json();
                v["bends"][i] = x;
            }
            for (role, r) in u.references() {
                let at = format!("/{}", role.replace('.', "/"));
                *v.pointer_mut(&at).expect("its own reference") = json!(r.text(part));
            }
            v
        }
        Feature::Refold(x) => {
            let mut v = x.fields();
            for (role, r) in x.references() {
                let at = format!("/{}", role.replace('.', "/"));
                *v.pointer_mut(&at).expect("its own reference") = json!(r.text(part));
            }
            v
        }
        _ => unreachable!("a sheet metal feature"),
    }
}

#[cfg(test)]
pub(crate) mod tests;

/// Sheet metal: base flanges, flanges, unfolds and refolds (ryucad 16).
pub(crate) struct SheetMetal;

impl FeatureKind for SheetMetal {
    fn types(&self) -> &'static [&'static str] {
        &["base_flange", "flange", "unfold", "refold"]
    }

    fn fields(&self, ty: &str) -> &'static [&'static str] {
        crate::doc::sheet_metal::request_fields(ty)
    }

    fn body(&self, ty: &str) -> BodyUse {
        if ty == "base_flange" {
            BodyUse::FOUNDS
        } else {
            BodyUse::SOLID
        }
    }

    fn take_given(&self, ty: &str, given: &mut Given) -> crate::error::Result<()> {
        crate::sheet_metal::take_given(ty, &mut given.fields);
        Ok(())
    }

    fn default_target(&self, ty: &str, cx: &mut Write<'_>) -> crate::error::Result<()> {
        if !matches!(ty, "flange" | "unfold" | "refold" | "form")
            || cx.given.fields.target.is_some()
            || cx.given.fields.targets.is_some()
        {
            return Ok(());
        }
        let before = cx.solids_before()?;
        let p = cx.session.project().part(cx.part)?;
        let sheet: Vec<Id> = before
            .iter()
            .filter(|s| crate::sheet_metal::founder(p, s).is_some())
            .cloned()
            .collect();
        match (before.as_slice(), sheet.as_slice()) {
            ([one], _) | (_, [one]) => cx.given.fields.target = Some(one.to_string()),
            _ => {
                return Err(crate::error::Error::new(
                    crate::error::Code::InvalidParam,
                    format!("a {ty} names the solid it acts on (target): the part has {} solids before it, {} of them founded by a base flange", before.len(), sheet.len()),
                )
                .with("param", "target")
                .with("solids", before));
            }
        }
        Ok(())
    }

    fn from_given(
        &self,
        ty: &str,
        current: Option<&Feature>,
        cx: &mut Write<'_>,
    ) -> crate::error::Result<Feature> {
        crate::sheet_metal::from_given(ty, current, &cx.given.fields, cx.part, cx.unit, cx.env)
    }

    fn report(&self, part: &Part, _unit: crate::units::Unit, f: &Feature) -> Value {
        crate::sheet_metal::report(part, f)
    }

    fn rechecks(&self, old: &Feature, new: &Feature) -> bool {
        new != old
    }

    // An unfold's allowance and a refold's unfold are judged against the
    // rebuild whatever they reference.
    fn always_checked(&self, f: &Feature) -> bool {
        f.unfold().is_some() || f.refold().is_some()
    }

    fn check(&self, cx: &Check<'_>, f: &Feature) -> crate::error::Result<()> {
        crate::sheet_metal::check(&cx.proposed(f), cx.id, f, cx.results)
    }

    fn rebuild(
        &self,
        cx: &crate::feature::RebuildCx<'_>,
        f: &crate::doc::files::Feature,
    ) -> crate::feature::Outcome {
        use crate::doc::files::Feature as F;
        use crate::feature::{founded, made};
        match f {
            F::BaseFlange(b) => founded(cx.id, base_flange(cx.part, cx.id, b, cx.before, cx.run)),
            F::Flange(x) => made(flange(cx.part, cx.solids, cx.id, x, cx.before, cx.run)),
            F::Unfold(u) => made(unfold::unfold(
                cx.part, cx.solids, cx.id, u, cx.before, cx.run,
            )),
            F::Refold(x) => made(unfold::refold(
                cx.part, cx.solids, cx.id, x, cx.before, cx.run,
            )),
            _ => unreachable!("sheet metal"),
        }
    }

    fn alone(
        &self,
        _part: &Id,
        id: &Id,
        f: &crate::doc::files::Feature,
    ) -> crate::error::Result<Built> {
        let how = if matches!(f, crate::doc::files::Feature::BaseFlange(_)) {
            "is built from its sketch"
        } else {
            "makes no body of its own"
        };
        Err(crate::feature::built_elsewhere(id, f, how))
    }

    fn reads<'f>(&self, f: &'f crate::doc::files::Feature) -> Vec<crate::kind::Read<'f>> {
        use crate::kind as k;
        match f {
            crate::doc::files::Feature::BaseFlange(_) => k::combined_reads(f),
            _ => k::targets(f, "targets", Some(k::Want::Solid), Some(k::SHEET_METAL)),
        }
    }
}
