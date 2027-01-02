//! `ryucad check`: the project rebuilt from its files alone, with nothing
//! reused, and everything verified that can be without a stored result:
//! `doctor`'s issues (stale sketches, conflict records and Git's setup
//! among them), that no file is left unmerged in Git's index, that every
//! feature builds, that every body passes ryukei's intersection check and
//! meshes without faults, that faces that don't touch lie no closer than
//! `check.thin_wall` (`faces_too_close`, #1293), that the session's cached results are what a
//! rebuild from nothing gives, that every saved motion of an assembly
//! sweeps (solve-only; with interference under `--interference`), and
//! ryupdm's release checks, under `--holes`, the hole checks
//! (`hole::check`), and under `--fasteners`, the fastener checks on each
//! assembly (`fasteners::check`). Interference, the hole and the fastener
//! checks run only when asked (`interference`, design 525; `holes`, design
//! 533; `fasteners`, design 1500): without the first,
//! each assembly checked gets an `interference_not_checked` note. CI and hosted
//! review run it.
//!
//! The report is versioned (`schema`, [`ryupdm::check::SCHEMA`]): each
//! finding is `{code, severity, source, part?, feature?, label?, message,
//! details?}` plus what its code adds (`severity` is `error`, `warning` or
//! `info`, a note: `interference_not_checked`), `source` being `doctor`, `release`,
//! `bom`, `deps`, `drawing`, `holes`, `fasteners` or absent for ryucad's own. Adding a field or a code is not a new
//! schema; changing or removing one is. A hosted job can run `ryucad check
//! --against <base>` and gate on the exit code and the findings.

use crate::assembly::{Rebuild, Store};
use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::rebuild::{Built, Output};
use crate::session::Session;
use rayon::prelude::*;
use ryu_session::job::Phase;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Every finding's code and severity: `doctor`'s issues keep their own.
pub const CODES: [(&str, &str); 45] = [
    ("feature_failed", "error"),
    ("assembly_unsolved", "error"),
    ("mate_out_of_limits", "error"),
    ("faces_intersect", "error"),
    ("edges_self_intersect", "error"),
    ("outlines_self_intersect", "error"),
    ("face_without_area", "warning"),
    ("faces_too_close", "warning"),
    ("cannot_check", "warning"),
    ("mesh_faults", "error"),
    ("cache_mismatch", "error"),
    ("unmerged_path", "error"),
    ("files_left_behind", "warning"),
    ("instance_obsolete", "warning"),
    ("insert_behind", "warning"),
    ("insert_obsolete", "warning"),
    ("insert_source_failed", "warning"),
    ("feature_no_effect", "warning"),
    ("text_islands", "warning"),
    ("component_unsourced", "warning"),
    ("fastener_part_changed", "warning"),
    ("instances_interfere", "warning"),
    ("reference_faces_unmeshed", "warning"),
    ("reference_faces_dropped", "warning"),
    ("reference_faces_split", "warning"),
    ("reference_unoriented", "warning"),
    ("interference_not_checked", "info"),
    ("motion_unresolved", "warning"),
    ("motion_past_limit", "warning"),
    ("motion_blocked", "warning"),
    ("motion_interferes", "warning"),
    // The hole checks' (`hole::check::CODES`), under `--holes` only.
    ("hole_breakout", "error"),
    ("hole_breaks_through", "error"),
    ("hole_thread_past_material", "error"),
    ("hole_edge_distance", "warning"),
    ("hole_thread_engagement", "warning"),
    ("hole_cannot_check", "warning"),
    ("hole_tap_drill_nonstandard", "info"),
    // The fastener checks' (`fasteners::check::CODES`), under `--fasteners` only.
    ("hole_unfastened", "warning"),
    ("fastener_unholed", "warning"),
    ("fastener_size_mismatch", "warning"),
    ("fastener_misaligned", "warning"),
    ("fastener_short", "warning"),
    ("fastener_long", "warning"),
    ("fastener_cannot_check", "warning"),
];

fn severity(code: &str) -> &'static str {
    CODES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("error", |(_, s)| s)
}

/// A finding about one feature.
fn finding(code: &str, part: &Id, feature: &Id, message: String) -> Value {
    json!({"code": code, "severity": severity(code), "part": part, "feature": feature,
           "message": message})
}

/// The note plain `check` leaves for each assembly it checks (design
/// 525): interference runs only when asked, and this says how to ask.
fn interference_not_checked(asm: &Id) -> Value {
    json!({
        "code": "interference_not_checked",
        "severity": severity("interference_not_checked"),
        "part": asm,
        "details": {"command": format!("ryucad interference {asm}")},
        "message": format!(
            "{asm}: interference isn't checked unless asked: run `ryucad interference {asm}`, or `ryucad check --interference`"
        ),
    })
}

/// `files_left_behind` for each folder the project was in before it moved
/// where Git holds project files it doesn't have (#2903), with `ids` only
/// theirs and the project's own.
fn left_behind(session: &Session, ids: Option<&[Id]>) -> Result<Vec<Value>> {
    let Some(repo) = crate::git::Repo::open(session.root())? else {
        return Ok(Vec::new());
    };
    let working = crate::activity::snapshot(session.root())?;
    let mut out = Vec::new();
    for mut left in crate::git::left_where_it_was(&repo, &working)? {
        if let Some(ids) = ids {
            left.files.retain(|f| {
                let part = f.strip_prefix("parts/").and_then(|f| f.split_once('/'));
                part.is_none_or(|(p, _)| ids.iter().any(|id| id.as_str() == p))
            });
        }
        if left.files.is_empty() {
            continue;
        }
        let files: Vec<String> = (left.files.iter())
            .map(|f| format!("{}{f}", left.folder))
            .collect();
        let was = if left.known { "was" } else { "may have been" };
        out.push(json!({
            "code": "files_left_behind", "severity": severity("files_left_behind"),
            "files": files,
            "message": format!(
                "{} project file(s) are in a folder this project {was} in before it moved, so it doesn't have them: {} (move what it needs into the project with `git mv`, or `git rm` them)",
                files.len(), crate::validate::named(&files)
            ),
        }));
    }
    Ok(out)
}

/// `mate_out_of_limits` for each mate of assembly `p` whose driven value
/// lies outside its own limits: a parameter moved it there after the
/// write. A mate resting on a stop is normal and says nothing.
fn limit_findings(id: &Id, p: &crate::doc::project::Part) -> Vec<Value> {
    p.order()
        .iter()
        .filter_map(|fid| {
            let m = p.features.get(fid)?.as_ref().ok()?.mate()?;
            let e = crate::mate::out_of_limits(fid, m)?;
            let mut f = finding("mate_out_of_limits", id, fid, e.message.clone());
            f["error"] = json!(e);
            Some(f)
        })
        .collect()
}

/// `fastener_part_changed` for each hole of `p` whose fastener part's
/// head, as the hole pinned it, isn't the part's head now, or whose part
/// is gone or no longer a component (ryucad 46.D). A hole never follows
/// its part (question 2035): this is how the drift shows.
fn fastener_part_findings(
    project: &crate::doc::project::Project,
    id: &Id,
    p: &crate::doc::project::Part,
) -> Vec<Value> {
    use crate::doc::hole::Head;
    use ryukei::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION};
    let mut out = Vec::new();
    for fid in p.order() {
        let Some(Ok(f)) = p.features.get(fid) else {
            continue;
        };
        let Some(fp) = f
            .hole()
            .and_then(|h| h.fastener.as_ref())
            .and_then(|f| f.part.as_ref())
        else {
            continue;
        };
        let now = crate::part::part_id(&fp.part)
            .ok()
            .and_then(|cid| project.parts.get(&cid))
            .and_then(|q| crate::components::component_of(q))
            .map(|(_, c)| c);
        let same = |name: &str, q: &crate::units::Quantity, angle: bool| {
            now.and_then(|c| c.si(name)).is_some_and(|v| {
                let (pinned, res) = match angle {
                    true => (q.radians(), ANGULAR_RESOLUTION),
                    false => (q.meters(), LINEAR_RESOLUTION),
                };
                (v - pinned).abs() <= res
            })
        };
        let (changed, head_now) = match &fp.head {
            Head::Height(h) => (
                !same("head_height", h, false),
                now.map(|c| json!({"height": c.fields()["dimensions"]["head_height"]})),
            ),
            Head::Sink { diameter, angle } => (
                !same("head_diameter", diameter, false) || !same("head_angle", angle, true),
                now.map(|c| {
                    let d = &c.fields()["dimensions"];
                    json!({"sink": {"diameter": d["head_diameter"], "angle": d["head_angle"]}})
                }),
            ),
        };
        if changed {
            let mut f = finding(
                "fastener_part_changed",
                id,
                fid,
                format!(
                    "hole {fid} pinned {}'s head, which has changed since (or is gone): the hole doesn't follow the part; give --fastener-part again to take its head now",
                    fp.part
                ),
            );
            f["details"] = json!({"part": id, "feature": fid, "fastener_part": fp.part,
                                  "pinned": fp.head.to_json(), "now": head_now});
            out.push(f);
        }
    }
    out
}

/// One check's thin-wall reports by shape hash and threshold (#1496): a
/// body identical but for its names, in any part, is measured once.
type ThinMemo =
    std::sync::Mutex<std::collections::HashMap<(String, u64), ryukei::measure::ThinReport>>;

/// `b`'s thin-wall report at `thin` and whether `memo` already held it.
/// Keyed by the body's shape hash (its geometry and topology bit for bit,
/// entity ids included, names not): a report holds faces by id and points,
/// so a body this check already measured gets its report again whatever
/// names it carries (#1496: nineteen copies of one insert, one pass).
fn thin_report(
    b: &Built,
    thin: f64,
    memo: &ThinMemo,
    work: &ryukei::work::Work,
    job: &ryu_session::job::Job,
) -> Result<(ryukei::measure::ThinReport, bool)> {
    let key = (crate::import::shape_hash(&b.body), thin.to_bits());
    if let Some(r) = memo.lock().expect("thin memo").get(&key).cloned() {
        return Ok((r, true));
    }
    let opts = ryukei::measure::ThinOptions { threshold: thin };
    let r = ryukei::measure::thin_with(&b.body, &opts, work).map_err(|e| {
        crate::work::stopped(&e, job)
            .unwrap_or_else(|| Error::new(Code::Internal, format!("check: {e}")))
    })?;
    memo.lock().expect("thin memo").insert(key, r.clone());
    Ok((r, false))
}

/// The `cannot_check` of a check of one body (`intersections` or `thin`)
/// that stopped on an internal error, `panic` its message (#2972): the
/// other checks still run. A warning, as every `cannot_check` is.
fn check_stopped(part: &Id, feature: &Id, check: &str, panic: &str) -> Value {
    let what = match check {
        "thin" => "this body was not checked for thin walls",
        _ => "this body's faces were not checked for crossing each other",
    };
    let mut f = finding(
        "cannot_check",
        part,
        feature,
        format!(
            "{part}/{feature}: {what}, as the check stopped on an internal error ({panic}); {}",
            crate::work::REPORT
        ),
    );
    f["check"] = json!(check);
    f["reason"] = json!("internal");
    f["panic"] = json!(panic);
    f
}

/// What ryukei finds wrong with one built body: faces that meet where they
/// shouldn't (or can't be checked), and its mesh at normal quality.
fn body_findings(
    part: &Id,
    feature: &Id,
    b: &Built,
    mesh: &crate::mesh::DisplayMesh,
    thin: f64,
    memo: &ThinMemo,
    job: &ryu_session::job::Job,
) -> Result<Vec<Value>> {
    if b.reference {
        return Ok(reference_findings(part, feature, b, mesh));
    }
    use ryukei::check::Fault;
    let name = |f| b.body.face(f).expect("live").name.to_string();
    let edge_name = |e| b.body.edge(e).expect("live").name.to_string();
    let (mut crossing, mut unchecked) = (Vec::new(), Vec::new());
    let (mut folded, mut outlines, mut flat) = (Vec::new(), Vec::new(), Vec::new());
    // A cancel stops the check inside the kernel: the request answers
    // `cancelled` (plan 15.A).
    let found = crate::work::caught("check", feature.as_str(), || {
        ryukei::check::check_intersections_with(&b.body, &crate::work::work(job))
    });
    let mut out = Vec::new();
    let found = match found {
        Ok(r) => r.map_err(|e| {
            crate::work::stopped(&e, job)
                .unwrap_or_else(|| Error::new(Code::Internal, format!("check: {e}")))
        })?,
        Err(panic) => {
            out.push(check_stopped(part, feature, "intersections", &panic));
            Vec::new()
        }
    };
    for fault in found {
        match fault {
            Fault::FacesCross { a, b } => {
                crossing.push(json!({"kind": "cross", "faces": [name(a), name(b)]}));
            }
            Fault::FacesOverlap { a, b } => {
                crossing.push(json!({"kind": "overlap", "faces": [name(a), name(b)]}));
            }
            Fault::CannotCheck { a, b } => unchecked.push(json!([name(a), name(b)])),
            Fault::EdgeMeetsItself { edge, .. } => {
                folded.push(json!(edge_name(edge)));
            }
            Fault::OutlineCrossesItself { face, edges } => {
                outlines.push(json!({"face": name(face), "edges": edges.map(edge_name)}));
            }
            Fault::NoArea { face } => flat.push(json!(name(face))),
            other => crossing.push(json!({"kind": format!("{other:?}")})),
        }
    }
    if !crossing.is_empty() {
        let mut f = finding(
            "faces_intersect",
            part,
            feature,
            format!(
                "{part}/{feature}: {} pair(s) of faces meet away from their edges",
                crossing.len()
            ),
        );
        f["faults"] = json!(crossing);
        out.push(f);
    }
    if !folded.is_empty() {
        let mut f = finding(
            "edges_self_intersect",
            part,
            feature,
            format!(
                "{part}/{feature}: {} edge(s) cross or run back along themselves",
                folded.len()
            ),
        );
        f["edges"] = json!(folded);
        out.push(f);
    }
    if !outlines.is_empty() {
        let mut f = finding(
            "outlines_self_intersect",
            part,
            feature,
            format!(
                "{part}/{feature}: the outline(s) of {} flat face(s) cross themselves",
                outlines.len()
            ),
        );
        f["outlines"] = json!(outlines);
        out.push(f);
    }
    if !flat.is_empty() {
        let mut f = finding(
            "face_without_area",
            part,
            feature,
            format!(
                "{part}/{feature}: {} face(s) enclose no area: no wider than rounding",
                flat.len()
            ),
        );
        f["faces"] = json!(flat);
        out.push(f);
    }
    if !unchecked.is_empty() {
        let mut f = finding(
            "cannot_check",
            part,
            feature,
            format!(
                "{part}/{feature}: {} pair(s) of faces could not be checked",
                unchecked.len()
            ),
        );
        f["pairs"] = json!(unchecked);
        out.push(f);
    }
    let faults: Vec<Value> = match &mesh.mesh {
        Ok(m) => m
            .faults
            .iter()
            .map(|f| {
                json!({"face": b.body.face(f.face).expect("live").name.to_string(),
                       "kind": format!("{:?}", f.kind)})
            })
            .collect(),
        Err(e) => vec![json!({"error": e})],
    };
    if !faults.is_empty() {
        let mut f = finding(
            "mesh_faults",
            part,
            feature,
            format!("{part}/{feature}: the body doesn't mesh cleanly at normal quality"),
        );
        f["faults"] = json!(faults);
        out.push(f);
    }
    // Faces closer than check.thin_wall (#1293): a solid's only, a sheet
    // having no material between its faces.
    if thin > 0.0 && b.body.kind() != ryukei::topo::BodyKind::Sheet {
        let work = crate::work::work(job);
        let started = std::time::Instant::now();
        let r = crate::work::caught("thin", feature.as_str(), || {
            thin_report(b, thin, memo, &work, job)
        });
        let (r, reused) = match r {
            Ok(r) => r?,
            Err(panic) => {
                out.push(check_stopped(part, feature, "thin", &panic));
                return Ok(out);
            }
        };
        // The census the thin pass's cap comes from (#1496): each solid's
        // units and time, on stderr.
        if std::env::var_os("RYUCAD_THIN_UNITS").is_some() {
            eprintln!(
                "thin-units {part}/{feature} faces={} units={} secs={:.3} {}",
                b.body.faces().count(),
                work.spent(),
                started.elapsed().as_secs_f64(),
                match (reused, r.capped) {
                    (true, _) => "reused",
                    (false, true) => "capped",
                    (false, false) => "done",
                }
            );
        }
        out.extend(thin_findings(part, feature, b, thin, &r));
    }
    Ok(out)
}

/// `faces_too_close` for each pair of a solid's faces closer than `thin`
/// (`check.thin_wall`, #1293), naming the faces, the features that made
/// them and what lies between; a capped pass's one `cannot_check` with
/// `reason: "budget"`, counting the pairs it left unmeasured (#1496,
/// #1498); and `cannot_check` naming the pairs measured and left
/// undecided.
fn thin_findings(
    part: &Id,
    solid: &Id,
    b: &Built,
    thin: f64,
    r: &ryukei::measure::ThinReport,
) -> Vec<Value> {
    use ryukei::measure::ThinKind;
    let name = |f| b.body.face(f).expect("live").name.to_string();
    let um = |x: f64| crate::measure::number(x * 1e6);
    let mut out = Vec::new();
    for t in &r.thin {
        let faces = t.faces.map(name);
        let features: Vec<Value> = faces
            .iter()
            .map(|n| {
                b.origins
                    .get(n)
                    .and_then(|o| o.get("feature"))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect();
        let (kind, what) = match t.kind {
            ThinKind::Wall => ("wall", "a wall"),
            ThinKind::Gap => ("gap", "a gap"),
            ThinKind::Narrow => ("narrow", "a narrow step"),
        };
        let mut f = finding(
            "faces_too_close",
            part,
            solid,
            format!(
                "{part}/{solid}: faces {} and {} are {} µm apart ({what}), closer than check.thin_wall ({} µm)",
                faces[0],
                faces[1],
                um(t.distance.value()),
                um(thin)
            ),
        );
        f["faces"] = json!(faces);
        f["features"] = json!(features);
        f["kind"] = json!(kind);
        f["distance_m"] = json!(t.distance.value());
        f["bound_m"] = json!(t.distance.bound());
        f["at"] = json!(t.points.map(|p| p.to_array()));
        f["threshold_m"] = json!(thin);
        out.push(f);
    }
    if r.capped {
        // Past its cap (#1496): one cannot_check counting the pairs the
        // cap left unmeasured, and only those (#1498); pairs measured and
        // refused are named below, as an uncapped body's are.
        let mut f = finding(
            "cannot_check",
            part,
            solid,
            format!(
                "{part}/{solid}: the thin-wall check stopped at its work cap; {} pair(s) of \
                 faces weren't measured",
                r.skipped.len()
            ),
        );
        f["check"] = json!("thin");
        f["reason"] = json!("budget");
        f["unmeasured"] = json!(r.skipped.len());
        f["cap"] = json!(ryukei::measure::THIN_CAP);
        out.push(f);
    }
    if !r.unchecked.is_empty() {
        let mut f = finding(
            "cannot_check",
            part,
            solid,
            format!(
                "{part}/{solid}: {} pair(s) of faces could not be measured for thin walls",
                r.unchecked.len()
            ),
        );
        f["check"] = json!("thin");
        f["pairs"] = json!(
            r.unchecked
                .iter()
                .map(|p| json!([name(p[0]), name(p[1])]))
                .collect::<Vec<_>>()
        );
        out.push(f);
    }
    out
}

/// A reference's findings: its faces the mesher left out, as a warning
/// ([`crate::mesh::unmeshed_warning`]). A reference is never checked for
/// intersections (design 364): it is the file's topology, and nothing
/// models on it.
fn reference_findings(
    part: &Id,
    feature: &Id,
    b: &Built,
    mesh: &crate::mesh::DisplayMesh,
) -> Vec<Value> {
    let Some(w) = crate::mesh::unmeshed_warning(part, feature, b, mesh) else {
        return Vec::new();
    };
    let message = w["message"].as_str().unwrap_or_default().to_owned();
    let mut f = finding("reference_faces_unmeshed", part, feature, message);
    f["faces"] = w["faces"].clone();
    vec![f]
}

/// `feature_failed` for feature `fid` of part `id`, if `r`, its result,
/// is a failure: a conflict record is doctor's to report, and mates that
/// can't hold are the assembly's finding ([`unsolved`]), once. A body is
/// checked as its solid shows, and a stale sketch is doctor's to report,
/// with its repair.
fn failed(session: &Session, id: &Id, fid: &Id, e: Error) -> Option<Value> {
    if e.code == Code::MergeConflict || e.code == Code::AssemblyUnsolved {
        return None;
    }
    Some(feature_failed(session, id, fid, e))
}

/// `feature_failed` for feature `fid` of part `id`, which fails with `e`.
fn feature_failed(session: &Session, id: &Id, fid: &Id, e: Error) -> Value {
    let mut f = finding("feature_failed", id, fid, e.message.clone());
    f["error"] = json!(session.explain(id, e));
    f
}

/// `assembly_unsolved` for assembly `id`, rebuilt as `fresh`, if its
/// mates can't all hold, with the mates that conflict.
fn unsolved(id: &Id, fresh: &crate::rebuild::PartResult) -> Option<Value> {
    let solve = fresh.solve.as_ref().filter(|s| !s.report.converged)?;
    let mates: Vec<&Id> = fresh
        .features
        .iter()
        .filter(|(_, r)| matches!(r, Err(e) if e.code == Code::AssemblyUnsolved))
        .map(|(f, _)| f)
        .collect();
    Some(json!({
        "code": "assembly_unsolved", "severity": severity("assembly_unsolved"),
        "part": id, "mates": mates,
        "conflicting": solve.to_json()["conflicting"],
        "message": format!("{id}: its mates can't all hold ({})",
            mates.iter().map(|m| m.as_str()).collect::<Vec<_>>().join(", ")),
    }))
}

/// A feature's result as the check reports it.
fn result(r: &Result<Output>) -> Value {
    match r {
        Ok(o) => json!({"ok": true, "hash": o.hash()}),
        Err(e) => json!({"ok": false, "error": e.code}),
    }
}

/// What `check` made of a part rebuilt from nothing, its bodies let go:
/// what is left to do is compare it with the session's own rebuild, and
/// explain its failures with what the session knows.
struct Judged {
    hash: String,
    /// Each feature's result as the check reports it, and why it fails.
    features: Vec<(Id, Value, Option<Error>)>,
    /// The part's own findings but its features': those before what the
    /// session's checks find (holes, fasteners), and those after.
    before: Vec<Value>,
    after: Vec<Value>,
    /// What fails in each part it places, and that part's findings.
    below: Vec<Below>,
    solids: Vec<Value>,
}

/// What fails in a part an assembly places: its features, and the part's
/// other findings.
struct Below {
    part: Id,
    failed: Vec<(Id, Error)>,
    found: Vec<Value>,
}

/// How many parts are rebuilt side by side before their rebuilds may go.
const ABREAST: usize = 64;

/// Every part of `ids` rebuilt from nothing (no cache, so the files alone
/// decide) and judged. A project is held here once, and only what its
/// assemblies place of it: a part that places nothing goes first, and its
/// rebuild goes once judged, its model kept where something places it. All
/// of it is let go before the session rebuilds the same parts (#2401: the
/// two were held together, about 11 GiB at 10,000 parts).
fn from_nothing(
    session: &mut Session,
    part: Option<&str>,
    ids: &[Id],
    interference: bool,
) -> Result<BTreeMap<Id, Judged>> {
    let job = session.job().clone();
    let project = session.project().clone();
    let pins = session.pins()?;
    let unit = project.manifest.default_unit;
    let mut from_nothing = Rebuild::new(&project, &pins, Store::default());
    from_nothing.job = job.clone();
    from_nothing.heal_budget = session.heal_budget();
    from_nothing.edit_budget = session.edit_budget();
    let stage = job.begin(Phase::Check, "parts", ids.len());
    let memo = ThinMemo::default();
    let placed = crate::assembly::placed_anywhere(&project);
    let mut out = BTreeMap::new();
    let (leaves, others): (Vec<Id>, Vec<Id>) = ids
        .iter()
        .cloned()
        .partition(|id| crate::assembly::is_leaf(&project, id));
    for at_once in leaves.chunks(ABREAST).chain(others.chunks(1)) {
        from_nothing.build_parts(at_once)?;
        for id in at_once {
            stage.step(|| id.to_string())?;
            let p = project.part(id)?.clone();
            let fresh = from_nothing.result(id)?.clone();
            let features = fresh
                .features
                .iter()
                .map(|(fid, r)| (fid.clone(), result(r), r.as_ref().err().cloned()))
                .collect();
            let mut findings: Vec<Value> = unsolved(id, &fresh).into_iter().collect();
            findings.extend(limit_findings(id, &p));
            findings.extend(fastener_part_findings(&project, id, &p));
            if let Some((fid, c)) = crate::components::component_of(&p)
                && c.supplier.is_none()
            {
                findings.push(finding(
                    "component_unsourced",
                    id,
                    fid,
                    format!(
                        "{id} is a {} with no supplier part number: its BOM row says nothing to buy by; place it by its part number, or give its feature a supplier",
                        c.family
                    ),
                ));
            }
            let before = std::mem::take(&mut findings);
            // A part's check takes in what fails in every part and assembly it
            // places, at any depth, once each: it holds nothing of what they
            // would make (#2294), and its occurrences aren't where the
            // assemblies' mates say (#158). The whole project's has them
            // already.
            let mut below = Vec::new();
            if part.is_some() {
                for a in crate::assembly::placed_parts(&project, id) {
                    let ap = project.part(&a)?;
                    let failed: Vec<(Id, Error)> = from_nothing
                        .model(&a, &crate::doc::assembly::Rev::Working)
                        .ok()
                        .and_then(|m| m.failing.clone())
                        .into_iter()
                        .flatten()
                        // Mates that can't hold are one finding, below. A
                        // conflict is said here: doctor's issue is of the part's
                        // own check.
                        .filter(|(_, e)| e.code != Code::AssemblyUnsolved)
                        .collect();
                    let mut found = Vec::new();
                    if crate::part::part_kind(ap) == crate::doc::files::PartKind::Assembly
                        && let Ok(placed) = from_nothing.result(&a)
                    {
                        let placed = placed.clone();
                        found.extend(unsolved(&a, &placed));
                        found.extend(limit_findings(&a, ap));
                        if !ap.motions.is_empty()
                            && let Ok(model) =
                                from_nothing.model(&a, &crate::doc::assembly::Rev::Working)
                        {
                            let input = crate::motion::Input {
                                asm: &a,
                                part: ap,
                                result: &placed,
                                model: &model,
                                unit,
                            };
                            let (mut i, mut c) = (Default::default(), Default::default());
                            let caches = crate::motion::Caches {
                                interference: &mut i,
                                clearance: &mut c,
                            };
                            for mut f in
                                crate::motion::check_findings(&input, interference, caches, &job)?
                            {
                                f["severity"] =
                                    json!(severity(f["code"].as_str().unwrap_or_default()));
                                found.push(f);
                            }
                        }
                    }
                    below.push(Below {
                        part: a,
                        failed,
                        found,
                    });
                }
            }
            let mut bodies = Vec::new();
            // An instance of an obsolete release still builds; it is worth a
            // look.
            for w in fresh.warnings(id) {
                if w["code"] == "instance_obsolete"
                    && let Some(fid) = w["feature"]
                        .as_str()
                        .and_then(|f| Id::parse(f, "feature").ok())
                {
                    let mut f = finding(
                        "instance_obsolete",
                        id,
                        &fid,
                        w["message"].as_str().unwrap_or_default().to_owned(),
                    );
                    f["rev"] = w["rev"].clone();
                    findings.push(f);
                }
                // An insert's warnings (design 521): its source failed, or its
                // label is obsolete.
                if let Some(code @ ("insert_obsolete" | "insert_source_failed")) =
                    w["code"].as_str()
                    && let Some(fid) = w["feature"]
                        .as_str()
                        .and_then(|f| Id::parse(f, "feature").ok())
                {
                    let message = w["message"].as_str().unwrap_or_default().to_owned();
                    let mut f = finding(code, id, &fid, message);
                    for k in ["of", "rev", "failing"] {
                        if let Some(x) = w.get(k) {
                            f[k] = x.clone();
                        }
                    }
                    findings.push(f);
                }
                // A tool that changed nothing, skipped (#816).
                if w["code"] == "feature_no_effect"
                    && let Some(fid) = w["feature"]
                        .as_str()
                        .and_then(|f| Id::parse(f, "feature").ok())
                {
                    let message = w["message"].as_str().unwrap_or_default().to_owned();
                    let mut f = finding("feature_no_effect", id, &fid, message);
                    for k in ["target", "operation", "tool", "point", "seed", "instance"] {
                        if let Some(x) = w.get(k) {
                            f[k] = x.clone();
                        }
                    }
                    findings.push(f);
                }
                // A cut's text counters left as islands (ryucad 55.B).
                if w["code"] == "text_islands"
                    && let Some(fid) = w["feature"]
                        .as_str()
                        .and_then(|f| Id::parse(f, "feature").ok())
                {
                    let message = w["message"].as_str().unwrap_or_default().to_owned();
                    let mut f = finding("text_islands", id, &fid, message);
                    for k in ["target", "entities", "lumps_before", "lumps_after"] {
                        if let Some(x) = w.get(k) {
                            f[k] = x.clone();
                        }
                    }
                    findings.push(f);
                }
                // What a reference's import couldn't lay out or orient.
                if let Some(code) = w["code"].as_str()
                    && code.starts_with("reference_")
                    && let Some(fid) = w["feature"]
                        .as_str()
                        .and_then(|f| Id::parse(f, "feature").ok())
                {
                    let message = w["message"].as_str().unwrap_or_default().to_owned();
                    let mut f = finding(code, id, &fid, message);
                    f["faces"] = w["faces"].clone();
                    findings.push(f);
                }
            }
            // Instances that share a volume, only when asked (design 525): a
            // warning, since a press fit is meant; pairs ryukei can't
            // intersect can't be checked.
            let assembly = crate::part::part_kind(&p) == crate::doc::files::PartKind::Assembly;
            if assembly && !interference {
                let mut f = interference_not_checked(id);
                let n = p.motions.len();
                if n > 0 {
                    let m = f["message"].as_str().unwrap_or_default().to_owned();
                    f["message"] = json!(format!(
                        "{m} (and sweeps its {n} saved motion(s) with interference)"
                    ));
                    f["motions"] = json!(n);
                }
                findings.push(f);
            }
            if assembly
                && interference
                && let Ok(model) = from_nothing.model(id, &crate::doc::assembly::Rev::Working)
            {
                let mut cache = crate::interference::Cache::default();
                let found = crate::interference::find_for(id, &model, &[], &mut cache, &job)?;
                for i in found["interferences"].as_array().into_iter().flatten() {
                    let (a, b) = (
                        i["a"].as_str().unwrap_or_default(),
                        i["b"].as_str().unwrap_or_default(),
                    );
                    let message = match i["volume_m3"].as_f64() {
                        Some(v) => format!("{a} and {b} share about {v:.3e} m³"),
                        None => format!(
                            "{a} and {b} share a volume, judged on their meshes (a reference import)"
                        ),
                    };
                    let mut f = json!({
                        "code": "instances_interfere", "severity": severity("instances_interfere"),
                        "part": id, "a": i["a"], "b": i["b"], "volume_m3": i["volume_m3"],
                        "box": i["box"], "message": message,
                    });
                    if i["approximate"] == true {
                        f["approximate"] = json!(true);
                    }
                    findings.push(f);
                }
                let unchecked = found["unchecked"].as_array().cloned().unwrap_or_default();
                if !unchecked.is_empty() {
                    findings.push(json!({
                        "code": "cannot_check", "severity": severity("cannot_check"), "part": id,
                        "pairs": unchecked,
                        "message": format!("{id}: {} pair(s) of instances could not be checked for interference", unchecked.len()),
                    }));
                }
            }
            // Each saved motion swept from nothing (plan 26.B): solve-only,
            // and with interference only under --interference.
            if crate::part::part_kind(&p) == crate::doc::files::PartKind::Assembly
                && !p.motions.is_empty()
                && let Ok(model) = from_nothing.model(id, &crate::doc::assembly::Rev::Working)
            {
                let input = crate::motion::Input {
                    asm: id,
                    part: &p,
                    result: &fresh,
                    model: &model,
                    unit,
                };
                let (mut i, mut c) = (Default::default(), Default::default());
                let caches = crate::motion::Caches {
                    interference: &mut i,
                    clearance: &mut c,
                };
                for mut f in crate::motion::check_findings(&input, interference, caches, &job)? {
                    f["severity"] = json!(severity(f["code"].as_str().unwrap_or_default()));
                    findings.push(f);
                }
            }
            // Each solid as the model shows it, by founder, and the feature
            // that left it so (which sizes its mesh).
            let solids = crate::solid::Solids::of(&p);
            for shown in fresh.shown(&solids) {
                if let Some((f, b)) = shown.state {
                    // An inserted solid nothing here acted on is its source's,
                    // checked in the source: a board of hundreds of bodies
                    // isn't checked again in every part inserting it.
                    if shown.solid.is_path() && f.as_str() == shown.solid.founder_str() {
                        continue;
                    }
                    bodies.push((shown.solid.clone(), f.clone(), b.clone()));
                }
            }
            let loaded: Vec<crate::doc::files::Feature> = bodies
                .iter()
                .map(|(_, f, _)| p.features[f].as_ref().expect("built, so loaded").clone())
                .collect();
            let items: Vec<(&crate::doc::files::Feature, &Built)> = bodies
                .iter()
                .zip(&loaded)
                .map(|((_, _, b), f)| (f, b.as_ref()))
                .collect();
            let meshes = crate::mesh::Cache::default().get_all_for(
                &items,
                crate::mesh::Quality::Normal,
                usize::MAX,
                &job,
            )?;
            let thin = project.manifest.thin_wall();
            let found: Vec<Result<Vec<Value>>> = bodies
                .par_iter()
                .zip(&meshes)
                .map(|((solid, _, b), m)| body_findings(id, solid, b, m, thin, &memo, &job))
                .collect();
            for f in found {
                findings.extend(f?);
            }
            let checked: Vec<Value> = bodies
                .iter()
                .map(|(solid, f, _)| json!({"solid": solid, "shown": f}))
                .collect();
            out.insert(
                id.clone(),
                Judged {
                    hash: fresh.hash.clone(),
                    features,
                    before,
                    after: findings,
                    below,
                    solids: checked,
                },
            );
        }
        from_nothing.let_go(&placed)?;
    }
    Ok(out)
}

/// Each part of `judged` compared with the session's own rebuild of it,
/// which a cache may have answered, and its findings, by part.
fn against_session(
    session: &mut Session,
    ids: &[Id],
    mut judged: BTreeMap<Id, Judged>,
    holes: Option<crate::hole::check::Options>,
    fasteners: Option<crate::fasteners::Options>,
) -> Result<BTreeMap<Id, (Vec<Value>, Value)>> {
    let job = session.job().clone();
    let stage = job.begin(Phase::Check, "parts", ids.len());
    // What the session already holds goes first, before a budget may let
    // go of it unseen: a rebuild that is wrong is found here or nowhere.
    let (held, others): (Vec<Id>, Vec<Id>) = ids
        .iter()
        .cloned()
        .partition(|id| session.cached(id).is_some());
    let (leaves, others): (Vec<Id>, Vec<Id>) = others
        .into_iter()
        .partition(|id| crate::assembly::is_leaf(session.project(), id));
    let mut held = held;
    held.sort_by_key(|id| !crate::assembly::is_leaf(session.project(), id));
    let mut out = BTreeMap::new();
    for (at_once, seen) in std::iter::once((&held[..], true))
        .chain(leaves.chunks(ABREAST).map(|c| (c, false)))
        .chain(others.chunks(1).map(|c| (c, false)))
    {
        if !seen {
            session.rebuild_parts(at_once)?;
        }
        for id in at_once {
            stage.step(|| id.to_string())?;
            let fresh = judged.remove(id).expect("every part was judged");
            let p = session.project().part(id)?.clone();
            let cached: BTreeMap<Id, Value> = session
                .rebuilt(id)?
                .features
                .iter()
                .map(|(f, r)| (f.clone(), result(r)))
                .collect();
            let mut findings = Vec::new();
            let mut features = Vec::new();
            for (fid, r, failed) in fresh.features {
                let mut v = r.clone();
                v["id"] = json!(fid);
                features.push(v);
                let was = cached.get(&fid);
                if was != Some(&r) {
                    let mut f = finding(
                        "cache_mismatch",
                        id,
                        &fid,
                        format!(
                            "{id}/{fid}: the session's result differs from a rebuild from nothing (a ryucad bug)"
                        ),
                    );
                    f["fresh"] = r;
                    f["cached"] = was.cloned().unwrap_or(Value::Null);
                    findings.push(f);
                }
                findings.extend(failed.and_then(|e| self::failed(session, id, &fid, e)));
            }
            findings.extend(fresh.before);
            // The hole checks, only when asked (`--holes`), as interference.
            if let Some(opts) = holes {
                let (found, _) = crate::hole::check::check(session, id, None, opts, None)?;
                for f in found {
                    let mut v = f.to_json();
                    v["part"] = json!(id);
                    v["source"] = json!("holes");
                    findings.push(v);
                }
            }
            // The fastener checks, only when asked (`--fasteners`), on
            // assemblies.
            if let Some(opts) = fasteners
                && crate::part::part_kind(&p) == crate::doc::files::PartKind::Assembly
            {
                for f in crate::fasteners::check::run(session, id, None, opts)? {
                    let mut v = f.to_json();
                    v["part"] = json!(id);
                    v["source"] = json!("fasteners");
                    findings.push(v);
                }
            }
            for b in fresh.below {
                let failed = b
                    .failed
                    .into_iter()
                    .map(|(fid, e)| feature_failed(session, &b.part, &fid, e));
                for mut f in failed.chain(b.found) {
                    f["in"] = json!(id);
                    findings.push(f);
                }
            }
            findings.extend(fresh.after);
            let part = json!({"part": id, "hash": fresh.hash, "features": features,
                              "solids": fresh.solids});
            out.insert(id.clone(), (findings, part));
        }
        session.trim();
    }
    Ok(out)
}

/// How much of parts' rebuilds a session with no budget of its own (no
/// daemon) holds while it is checked: hosted review checks 10,000 parts in
/// 6 GiB (#2401).
const HOLDS: u64 = 1 << 30;

/// `check`: the whole project, or one part (with the project's own
/// issues). With `against`, the report adds what changed from that
/// revision to the working files, the model included (a pull request's
/// check reads as what the branch did); with `results`, official releases
/// are rebuilt and compared with their records. With `interference`, each
/// assembly's instances are intersected (`instances_interfere`,
/// `cannot_check`). Fails with
/// `check_failed`, the report in its details, when any finding is an
/// error.
/// The check's lengths in plain metres, without `_m`: a thin wall's
/// two points (#1637).
pub(crate) const CHECK_LENGTHS: &[&str] = &["at"];

pub fn run(
    session: &mut Session,
    part: Option<&str>,
    against: Option<&str>,
    results: bool,
    interference: bool,
    holes: Option<crate::hole::check::Options>,
    fasteners: Option<crate::fasteners::Options>,
) -> Result<Value> {
    let ours = session.hold_within(HOLDS);
    let report = report(
        session,
        part,
        against,
        results,
        interference,
        holes,
        fasteners,
    );
    if ours {
        session.hold_everything();
    }
    report
}

fn report(
    session: &mut Session,
    part: Option<&str>,
    against: Option<&str>,
    results: bool,
    interference: bool,
    holes: Option<crate::hole::check::Options>,
    fasteners: Option<crate::fasteners::Options>,
) -> Result<Value> {
    // A revision that isn't there fails before anything is built.
    let changes = match against {
        Some(rev) => {
            let opts = crate::diff::Options {
                part: part.map(str::to_owned),
                ..Default::default()
            };
            Some(crate::diff::diff(session, rev, "working", true, &opts)?)
        }
        None => None,
    };
    let ids: Vec<Id> = match part {
        Some(p) => {
            let id = crate::part::part_id(p)?;
            session.project().part(&id)?;
            vec![id]
        }
        None => session.project().parts.keys().cloned().collect(),
    };
    // One assembly's check takes in the parts it places, at any depth,
    // whose own file can't be read: it shows nothing of them (#2278).
    let unread: Vec<String> = match part {
        Some(_) => crate::assembly::placed_unread(session.project(), &ids[0]),
        None => Vec::new(),
    }
    .iter()
    .map(|id| format!("parts/{id}/part.json"))
    .collect();
    // The project is rebuilt twice, from nothing and by the session, never
    // held twice; everything after reads the session's rebuilds.
    let judged = from_nothing(session, part, &ids, interference)?;
    let judged = against_session(session, &ids, judged, holes, fasteners)?;
    let mut findings: Vec<Value> = crate::doctor::diagnose_with(session, part.map(|_| &ids[..]))
        .into_iter()
        // Item numbers are the BOM's findings below, with their parts, and
        // the dependencies and lock are `deps`'s.
        .filter(|i| !i.code.starts_with("bom_item_"))
        .filter(|i| !crate::doctor::DEPS_CODES.contains(&i.code))
        .filter(|i| {
            // A part's issues belong to it; the project's to everyone.
            i.files.is_empty()
                || i.files.iter().any(|f| unread.contains(f))
                || i.files.iter().any(|f| {
                    let mut seg = f.split('/');
                    seg.next() != Some("parts")
                        || seg
                            .next()
                            .is_some_and(|p| ids.iter().any(|id| id.as_str() == p))
                })
        })
        .map(|i| {
            let mut v = i.to_json();
            v["source"] = json!("doctor");
            v
        })
        .collect();
    // What Git left unmerged: a merge to finish before anything is checked
    // in.
    if let Some(repo) = crate::git::Repo::open(session.root())? {
        for path in repo.unmerged()?.keys() {
            let mine = match path.split('/').collect::<Vec<_>>().as_slice() {
                ["parts", p, ..] => ids.iter().any(|id| id.as_str() == *p),
                _ => true,
            };
            if mine {
                findings.push(json!({
                    "code": "unmerged_path", "severity": severity("unmerged_path"),
                    "files": [path],
                    "message": format!("{path} is unmerged in Git's index: settle the merge (`ryucad merge status`), then `git add` it"),
                }));
            }
        }
    }
    findings.extend(left_behind(session, part.map(|_| &ids[..]))?);
    // A modify/delete kept and added while the merged list still leaves it
    // out (issue #90): unmerged for ryucad, though not for Git's index.
    for c in crate::validate::kept_unlisted_now(session)? {
        let mine = ids.iter().any(|id| c["concerns"]["part"] == id.as_str());
        if mine {
            findings.push(json!({
                "code": "unmerged_path", "severity": severity("unmerged_path"),
                "files": c["files"], "part": c["concerns"]["part"],
                "feature": c["concerns"]["feature"],
                "message": format!("{}: settle it with `ryucad merge resolve {} --ours|--theirs`", c["message"].as_str().unwrap_or_default(), c["id"].as_str().unwrap_or_default()),
            }));
        }
    }
    // A part's release findings belong to it, whether or not the part is
    // still there.
    let one = part.map(crate::part::part_id).transpose()?;
    findings.extend(
        crate::release::findings(session, results)?
            .into_iter()
            .filter(|f| one.as_ref().is_none_or(|p| f["part"] == p.as_str())),
    );
    // Dependencies, the lock and outdated instances, offline: the
    // project's, and each assembly's own outdated instances.
    findings.extend(crate::deps::findings(session)?.into_iter().filter(|f| {
        one.as_ref()
            .is_none_or(|p| f["feature"].is_null() || f["part"] == p.as_str())
    }));
    // What makes a BOM unsound, read from the files: each assembly's own.
    findings.extend(
        crate::bom::findings(session)?
            .into_iter()
            .filter(|f| one.as_ref().is_none_or(|p| f["part"] == p.as_str())),
    );
    // Each drawing of the parts checked (design 417): views that fail and
    // pieces drawn uncertain. A drawing whose file doesn't read is
    // doctor's `invalid_document`, above.
    for id in &ids {
        findings.extend(crate::drawing::request::findings(session, id));
    }
    let mut parts = Vec::new();
    for (found, part) in judged.into_values() {
        findings.extend(found);
        parts.push(part);
    }
    let count = |s: &str| findings.iter().filter(|f| f["severity"] == s).count();
    let (errors, warnings) = (count("error"), count("warning"));
    let mut report = json!({
        "schema": ryupdm::check::SCHEMA,
        "passed": errors == 0,
        "errors": errors,
        "warnings": warnings,
        "findings": findings,
        "parts": parts,
    });
    if let Some(c) = changes {
        report["against"] = c;
    }
    // Lengths in the unit too (#1637), a failed check's report as well:
    // `answer_live` gives only answers theirs.
    crate::measure::with_units(
        &mut report,
        session.project().manifest.default_unit,
        CHECK_LENGTHS,
    );
    if errors > 0 {
        return Err(Error {
            code: Code::CheckFailed,
            message: format!("{errors} check(s) failed"),
            details: report,
        });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, fresh};

    fn id(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    /// #2972: a feature whose build, or whose check, panics says so itself,
    /// and the request answers for every other.
    #[test]
    fn a_step_that_panics_is_its_features_own_finding() {
        let boxed = |id: &str| json!({"id": id, "type": "box", "params": {"x": "20 mm", "y": "20 mm", "z": "6 mm"}});
        let (_d, mut s) = fresh();
        for (part, feature) in [
            ("a", "panics-in-build"),
            ("b", "panics-in-check"),
            ("c", "panics-in-thin"),
            ("d", "sound"),
        ] {
            call(&mut s, "part.create", json!({"part": part})).unwrap();
            let made = call(
                &mut s,
                "part.ensure",
                json!({"part": part, "features": [boxed(feature)]}),
            );
            assert!(made.is_ok(), "{made:?}");
        }
        let v = call(&mut s, "check", json!({})).unwrap_err().details;
        let of = |part: &str| -> Vec<&Value> {
            v["findings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["part"] == part)
                .collect()
        };
        let [f] = of("a")[..] else { panic!("{v}") };
        assert_eq!(f["code"], "feature_failed", "{f}");
        assert_eq!(f["feature"], "panics-in-build");
        let why = f.to_string();
        assert!(
            why.contains("internal error while it was built: a panic for the tests"),
            "{why}"
        );
        for (part, check) in [("b", "intersections"), ("c", "thin")] {
            let [f] = of(part)[..] else { panic!("{v}") };
            assert_eq!(
                [&f["code"], &f["check"], &f["reason"]],
                ["cannot_check", check, "internal"],
                "{f}"
            );
            assert_eq!(f["panic"], "a panic for the tests");
        }
        assert!(of("d").is_empty(), "{v}");
        for (part, said) in [
            ("a", "internal error while it was built"),
            (
                "b",
                "this body's faces were not checked for crossing each other",
            ),
            ("c", "this body was not checked for thin walls"),
        ] {
            let m = of(part)[0]["message"].as_str().unwrap();
            assert!(m.contains(said) && m.contains("please report it"), "{m}");
        }
        // And the others' requests still answer.
        call(&mut s, "inspect", json!({"part": "a"})).unwrap();
    }

    /// A check that panicked counts as any other `cannot_check`: a warning
    /// that fails neither `check` nor `release.check`, and stops neither a
    /// release nor an export.
    #[test]
    fn a_check_that_panics_stops_no_more_than_any_cannot_check() {
        let git = |root: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        let (dir, mut s) = fresh();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        for (part, feature) in [("b", "panics-in-check"), ("c", "panics-in-thin")] {
            call(&mut s, "part.create", json!({"part": part})).unwrap();
            call(
                &mut s,
                "part.ensure",
                json!({"part": part, "features": [
                    {"id": feature, "type": "box",
                     "params": {"x": "20 mm", "y": "20 mm", "z": "6 mm"}}]}),
            )
            .unwrap();
        }
        let v = call(&mut s, "check", json!({})).unwrap();
        assert_eq!(
            [&v["passed"], &v["errors"]],
            [&json!(true), &json!(0)],
            "{v}"
        );
        let found: Vec<&Value> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "cannot_check")
            .collect();
        assert_eq!(found.len(), 2, "{v}");
        for f in found {
            assert_eq!(f["reason"], "internal");
            assert_eq!(f["severity"], severity("cannot_check"));
        }
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "start"]);
        for (part, number) in [("b", "100-0001"), ("c", "100-0002")] {
            call(
                &mut s,
                "props.set",
                json!({"part": part, "properties": {"number": number}}),
            )
            .unwrap();
            call(&mut s, "release.propose", json!({"part": part})).unwrap();
            for ty in ["step", "stl"] {
                let out = dir.path().join(format!("{part}.{ty}"));
                call(&mut s, "export", json!({"part": part, "out": out})).unwrap();
                assert!(out.exists());
            }
        }
        let v = call(&mut s, "release.check", json!({"results": true})).unwrap();
        assert_eq!(v["errors"], 0, "{v}");
    }

    /// #1293's plate: a cut started at `z` (3 µm under the top: a skin).
    fn skinned(s: &mut Session, z: &str) {
        skinned_part(s, "p", z);
    }

    /// [`skinned`] as part `part`.
    fn skinned_part(s: &mut Session, part: &str, z: &str) {
        call(s, "part.create", json!({"part": part})).unwrap();
        call(
            s,
            "part.ensure",
            json!({"part": part, "features": [
                {"id": "base", "type": "box", "params": {"x": "20 mm", "y": "20 mm", "z": "6 mm"}},
                {"id": "sk", "type": "sketch",
                 "placement": {"origin": ["0 mm", "0 mm", z], "x": [1, 0, 0], "z": [0, 0, 1]},
                 "ops": [{"op": "add", "type": "point", "id": "c", "at": ["10 mm", "10 mm"]},
                         {"op": "add", "type": "circle", "id": "ci", "center": "c", "r": "3 mm"}]},
                {"id": "cut", "type": "extrude", "sketch": "sk",
                 "extent": {"type": "blind", "length": "7 mm"}, "reverse": true, "operation": "cut"}
            ]}),
        )
        .unwrap();
    }

    /// #1496: two parts built from the same features have bodies identical
    /// but for their names. One check measures their thin walls once, and
    /// reports the skin in each.
    #[test]
    fn an_identical_body_is_measured_once_in_a_check() {
        let (_dir, mut s) = fresh();
        skinned_part(&mut s, "p", "5.997 mm");
        skinned_part(&mut s, "q", "5.997 mm");
        let built = |s: &mut Session, part: &str| -> std::sync::Arc<Built> {
            let r = s.rebuilt(&Id::parse(part, "part").unwrap()).unwrap();
            match r.output(&id("cut")).expect("the cut") {
                Output::Solids(m) => m.solids[0].1.clone(),
                _ => panic!("the cut makes a solid"),
            }
        };
        let (a, b) = (built(&mut s, "p"), built(&mut s, "q"));
        assert_ne!(a.hash, b.hash, "named apart");
        assert_eq!(
            crate::import::shape_hash(&a.body),
            crate::import::shape_hash(&b.body)
        );
        let (memo, job) = (ThinMemo::default(), ryu_session::job::Job::default());
        let work = ryukei::work::Work::unlimited();
        let (first, reused) = thin_report(&a, 1e-5, &memo, &work, &job).unwrap();
        assert!(!reused);
        let spent = work.spent();
        assert!(spent > 0);
        let (second, reused) = thin_report(&b, 1e-5, &memo, &work, &job).unwrap();
        assert!(reused);
        assert_eq!(work.spent(), spent, "the second body measured nothing");
        assert_eq!(first, second);
        assert_eq!(first.thin.len(), 1, "{first:?}");
        // Another threshold is another pass.
        let (_, reused) = thin_report(&b, 2e-6, &memo, &work, &job).unwrap();
        assert!(!reused);
        // And the check reports the skin in each part.
        let v = call(&mut s, "check", json!({})).unwrap();
        let mut parts: Vec<&str> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "faces_too_close")
            .map(|f| f["part"].as_str().unwrap())
            .collect();
        parts.sort();
        assert_eq!(parts, ["p", "q"], "{v}");
    }

    /// ryucad 46.D: a hole pinning a component part's head is warned
    /// when the part's head moves.
    #[test]
    fn a_hole_whose_component_head_moved_is_warned() {
        let (_dir, mut s) = crate::testing::fresh();
        call(&mut s, "part.create", json!({"part": "screw"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "screw", "type": "component", "id": "component",
            "family": "socket_head_screw", "thread": {"standard": "iso_metric", "size": "M3"},
            "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
                           "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}),
        )
        .unwrap();
        call(&mut s, "part.create", json!({"part": "plate"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "box", "id": "b",
            "params": {"x": 20, "y": 20, "z": 10}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "sketch", "id": "t",
            "placement": {"origin": [0, 0, 10]}}),
        )
        .unwrap();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "plate", "sketch": "t", "ops": [
            {"op": "add", "type": "point", "at": [10, 10]},
            {"op": "add", "type": "fix", "a": "p1"}]}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "hole", "id": "h",
            "sketch": "t", "form": "counterbore", "counterbore": {}, "fastener_part": "screw",
            "depth": "through_all", "targets": ["b"]}),
        )
        .unwrap();
        let v = run(&mut s, Some("plate"), None, false, false, None, None).unwrap();
        assert!(!v.to_string().contains("fastener_part_changed"), "{v}");
        call(
            &mut s,
            "components.update",
            json!({"part": "screw",
            "dimensions": {"head_height": "3.2 mm"}}),
        )
        .unwrap();
        let v = run(&mut s, Some("plate"), None, false, false, None, None).unwrap();
        let f = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["code"] == "fastener_part_changed")
            .unwrap()
            .clone();
        assert_eq!(f["severity"], "warning");
        assert_eq!(f["feature"], "h");
        assert_eq!(f["details"]["pinned"]["height"], "3 mm");
        assert_eq!(f["details"]["now"]["height"], "3.2 mm");
    }

    #[test]
    fn a_component_with_no_part_number_is_unsourced() {
        let (_dir, mut s) = crate::testing::fresh();
        call(&mut s, "part.create", json!({"part": "foot"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "foot", "type": "component", "id": "component",
            "family": "rubber_mount", "ends": ["none", "none"],
            "dimensions": {"diameter": "20 mm", "height": "10 mm"}}),
        )
        .unwrap();
        let v = run(&mut s, Some("foot"), None, false, false, None, None).unwrap();
        let f = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["code"] == "component_unsourced")
            .unwrap()
            .clone();
        assert_eq!(f["severity"], "warning");
        assert_eq!(f["feature"], "component");
    }

    /// #2459: an edge that crosses itself is reported, though every pair
    /// of faces passes: race body 482, whose chamfer's rail runs back
    /// along itself for half a micrometre.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
    fn an_edge_that_crosses_itself_is_reported() {
        let (_dir, mut s) = fresh();
        skinned(&mut s, "5 mm");
        let r = s.rebuilt(&Id::parse("p", "part").unwrap()).unwrap();
        let built = match r.output(&id("cut")).expect("the cut") {
            Output::Solids(m) => m.solids[0].1.clone(),
            _ => panic!("the cut makes a solid"),
        };
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ryukei/tests/data/race-482.body");
        let body = ryukei::codec::decode_body(&std::fs::read(file).unwrap()).unwrap();
        let folded = Built {
            body,
            ..(*built).clone()
        };
        let params = ryukei::mesh::MeshParams::new(1e-3, 15f64.to_radians());
        let mesh = crate::mesh::DisplayMesh {
            params,
            mesh: Ok(std::sync::Arc::new(
                ryukei::mesh::tessellate(&folded.body, &params).unwrap(),
            )),
        };
        let (memo, job) = (ThinMemo::default(), ryu_session::job::Job::default());
        let part = Id::parse("p", "part").unwrap();
        let found = body_findings(&part, &id("cut"), &folded, &mesh, 0.0, &memo, &job).unwrap();
        let f: Vec<_> = found
            .iter()
            .filter(|f| f["code"] == "edges_self_intersect")
            .collect();
        assert_eq!(f.len(), 1, "{found:?}");
        assert_eq!(f[0]["severity"], "error");
        assert_eq!(f[0]["edges"].as_array().unwrap().len(), 1);
        assert!(found.iter().all(|f| f["code"] != "faces_intersect"));
    }

    /// #2353: a flat face whose outline crosses itself is reported, though
    /// every pair of faces passes.
    #[test]
    fn an_outline_that_crosses_itself_is_reported() {
        let (_dir, mut s) = fresh();
        skinned(&mut s, "5 mm");
        let r = s.rebuilt(&Id::parse("p", "part").unwrap()).unwrap();
        let built = match r.output(&id("cut")).expect("the cut") {
            Output::Solids(m) => m.solids[0].1.clone(),
            _ => panic!("the cut makes a solid"),
        };
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ryukei/tests/data/crossed-lid.body");
        let body = ryukei::codec::decode_body(&std::fs::read(file).unwrap()).unwrap();
        let crossed = Built {
            body,
            ..(*built).clone()
        };
        let params = ryukei::mesh::MeshParams::new(1e-3, 15f64.to_radians());
        let mesh = crate::mesh::DisplayMesh {
            params,
            mesh: Ok(std::sync::Arc::new(
                ryukei::mesh::tessellate(&crossed.body, &params).unwrap(),
            )),
        };
        let (memo, job) = (ThinMemo::default(), ryu_session::job::Job::default());
        let part = Id::parse("p", "part").unwrap();
        let found = body_findings(&part, &id("cut"), &crossed, &mesh, 0.0, &memo, &job).unwrap();
        let f: Vec<_> = found
            .iter()
            .filter(|f| f["code"] == "outlines_self_intersect")
            .collect();
        assert_eq!(f.len(), 1, "{found:?}");
        assert_eq!(f[0]["severity"], "error");
        let outlines = f[0]["outlines"].as_array().unwrap();
        assert_eq!(outlines.len(), 1);
        assert!(outlines[0]["face"].is_string());
        assert_eq!(outlines[0]["edges"].as_array().unwrap().len(), 2);
        assert!(found.iter().all(|f| f["code"] != "faces_intersect"));
    }

    /// #2425: faces that run out along a line and back enclose no area, and
    /// are named so, both sides of the body they make.
    #[test]
    fn a_face_without_area_is_reported() {
        use ryukei::euler::{Corner, mef, mev, mvfs};
        use ryukei::geom::{Curve, Frame, Line, Plane, Point3, Surface};
        let (_dir, mut s) = fresh();
        skinned(&mut s, "5 mm");
        let r = s.rebuilt(&Id::parse("p", "part").unwrap()).unwrap();
        let built = match r.output(&id("cut")).expect("the cut") {
            Output::Solids(m) => m.solids[0].1.clone(),
            _ => panic!("the cut makes a solid"),
        };
        let key = ryukei::name::OpKey(0x2425);
        let p = [0.0, 0.02, 0.007].map(|x| Point3::new(x, 0.0, 0.0));
        let mut body = ryukei::topo::Body::new();
        let plane = body.add_surface(Surface::Plane(Plane::new(Frame::WORLD)));
        let line = |body: &mut ryukei::topo::Body, a: Point3, b: Point3| {
            let c = body.add_curve(Curve::Line(Line::through(a, b).unwrap()));
            (c, [0.0, a.distance(b)])
        };
        let (m, _) = mvfs(&mut body, key, p[0], plane).unwrap();
        let (c, t) = line(&mut body, p[0], p[1]);
        let (e, _) = mev(&mut body, key, Corner::Lone(m.loop_), p[1], c, t).unwrap();
        let out = e.fins[0];
        let (c, t) = line(&mut body, p[1], p[2]);
        let (e, _) = mev(&mut body, key, Corner::Before(e.fins[1]), p[2], c, t).unwrap();
        let (c, t) = line(&mut body, p[2], p[0]);
        let last = Corner::Before(e.fins[1]);
        mef(&mut body, key, last, Corner::Before(out), c, t).unwrap();
        ryukei::pcurve::fill(&mut body).unwrap();
        let flat = Built {
            body,
            ..(*built).clone()
        };
        let params = ryukei::mesh::MeshParams::new(1e-3, 15f64.to_radians());
        let mesh = crate::mesh::DisplayMesh {
            params,
            mesh: Ok(std::sync::Arc::new(
                ryukei::mesh::tessellate(&built.body, &params).unwrap(),
            )),
        };
        let (memo, job) = (ThinMemo::default(), ryu_session::job::Job::default());
        let part = Id::parse("p", "part").unwrap();
        let found = body_findings(&part, &id("cut"), &flat, &mesh, 0.0, &memo, &job).unwrap();
        let f: Vec<_> = found
            .iter()
            .filter(|f| f["code"] == "face_without_area")
            .collect();
        assert_eq!(f.len(), 1, "{found:?}");
        assert_eq!(f[0]["severity"], "warning");
        assert_eq!(f[0]["faces"].as_array().unwrap().len(), 2);
    }

    /// #1498: a capped pass's `cannot_check {reason: "budget"}` counts the
    /// pairs the cap left unmeasured, and only those; pairs measured and
    /// refused get the `cannot_check` an uncapped body gives them.
    #[test]
    fn a_capped_pass_counts_skipped_pairs_apart_from_refused_ones() {
        let (_dir, mut s) = fresh();
        skinned(&mut s, "5.997 mm");
        let r = s.rebuilt(&Id::parse("p", "part").unwrap()).unwrap();
        let built = match r.output(&id("cut")).expect("the cut") {
            Output::Solids(m) => m.solids[0].1.clone(),
            _ => panic!("the cut makes a solid"),
        };
        let f: Vec<ryukei::topo::FaceId> = built.body.faces().collect();
        let report = ryukei::measure::ThinReport {
            thin: Vec::new(),
            unchecked: vec![[f[0], f[1]], [f[0], f[2]]],
            skipped: vec![[f[1], f[2]], [f[1], f[3]], [f[2], f[3]]],
            capped: true,
        };
        let (part, solid) = (Id::parse("p", "part").unwrap(), id("cut"));
        let out = thin_findings(&part, &solid, &built, 1e-5, &report);
        let budget: Vec<&Value> = out
            .iter()
            .filter(|f| f["code"] == "cannot_check" && f["reason"] == "budget")
            .collect();
        assert_eq!(budget.len(), 1, "{out:?}");
        assert_eq!(budget[0]["unmeasured"], 3, "{out:?}");
        assert!(
            budget[0]["message"]
                .as_str()
                .unwrap()
                .contains("3 pair(s) of faces weren't measured"),
            "{out:?}"
        );
        let refused: Vec<&Value> = out
            .iter()
            .filter(|f| f["code"] == "cannot_check" && f["reason"].is_null())
            .collect();
        assert_eq!(refused.len(), 1, "{out:?}");
        assert_eq!(refused[0]["pairs"].as_array().unwrap().len(), 2, "{out:?}");
        // Uncapped, the same refused pairs and no budget finding.
        let free = ryukei::measure::ThinReport {
            skipped: Vec::new(),
            capped: false,
            ..report
        };
        let out = thin_findings(&part, &solid, &built, 1e-5, &free);
        assert!(out.iter().all(|f| f["reason"] != "budget"), "{out:?}");
        assert_eq!(
            out.iter().filter(|f| f["code"] == "cannot_check").count(),
            1,
            "{out:?}"
        );
    }

    #[test]
    fn a_skin_microns_thick_is_a_warning_naming_its_faces_and_features() {
        let (_dir, mut s) = fresh();
        skinned(&mut s, "5.997 mm");
        let v = call(&mut s, "check", json!({})).unwrap();
        assert_eq!(v["passed"], true, "{v}");
        let close: Vec<&Value> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "faces_too_close")
            .collect();
        assert_eq!(close.len(), 1, "{v}");
        let f = close[0];
        assert_eq!(
            (&f["severity"], &f["kind"]),
            (&json!("warning"), &json!("wall")),
            "{f}"
        );
        let d = f["distance_m"].as_f64().unwrap();
        assert!((d - 3e-6).abs() < 1e-9, "{d}");
        let mut features: Vec<&str> = f["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        features.sort();
        assert_eq!(features, ["base", "cut"], "{f}");
        assert_eq!(f["faces"].as_array().unwrap().len(), 2);
        // Off, nothing.
        call(
            &mut s,
            "config.set",
            json!({"key": "check.thin_wall", "value": 0}),
        )
        .unwrap();
        let v = call(&mut s, "check", json!({})).unwrap();
        assert!(!v.to_string().contains("faces_too_close"), "{v}");
    }

    #[test]
    fn a_cut_from_the_top_face_leaves_nothing_thin() {
        let (_dir, mut s) = fresh();
        skinned(&mut s, "6 mm");
        let v = call(&mut s, "check", json!({})).unwrap();
        assert!(!v.to_string().contains("faces_too_close"), "{v}");
    }

    #[test]
    fn a_tool_that_changes_nothing_is_a_warning_and_check_passes() {
        let (_dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "demo"})).unwrap();
        for f in [
            json!({"type": "box", "id": "base", "params": {"x": 20, "y": 20, "z": 6}}),
            json!({"type": "box", "id": "miss", "operation": "cut", "targets": ["base"],
                   "params": {"x": 1, "y": 1, "z": 1}, "placement": {"origin": [100, 100, 100]},
                   "allow_no_effect": true}),
        ] {
            let mut f = f;
            f["part"] = json!("demo");
            call(&mut s, "feature.add", f).unwrap();
        }
        let v = call(&mut s, "check", json!({})).unwrap();
        assert_eq!(v["passed"], true, "{v}");
        let f = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["code"] == "feature_no_effect")
            .unwrap_or_else(|| panic!("{v}"))
            .clone();
        assert_eq!(
            (
                &f["severity"],
                &f["part"],
                &f["feature"],
                &f["target"],
                &f["tool"]
            ),
            (
                &json!("warning"),
                &json!("demo"),
                &json!("miss"),
                &json!("base"),
                &json!("miss")
            )
        );
    }

    /// A part `p` with a box, a sketch, an extrude from it and a sphere,
    /// and a part `q` with a sphere.
    fn project() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = fresh();
        for part in ["p", "q"] {
            call(&mut s, "part.create", json!({"part": part})).unwrap();
        }
        for (part, f) in [
            (
                "p",
                json!({"type": "box", "id": "b", "params": {"x": 10, "y": 20, "z": 5}}),
            ),
            ("p", json!({"type": "sketch", "id": "s"})),
            (
                "q",
                json!({"type": "sphere", "id": "c", "params": {"radius": 1}}),
            ),
        ] {
            let mut f = f;
            f["part"] = json!(part);
            call(&mut s, "feature.add", f).unwrap();
        }
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": crate::sketch::tests::rectangle_ops()}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "extrude", "id": "e", "sketch": "s",
                   "extent": {"length": 4}}),
        )
        .unwrap();
        (dir, s)
    }

    fn codes(v: &Value) -> Vec<String> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let at = f["feature"]
                    .as_str()
                    .map_or(String::new(), |x| format!(" {x}"));
                format!("{}{at}", f["code"].as_str().unwrap())
            })
            .collect()
    }

    #[test]
    fn a_sound_project_passes() {
        let (_dir, mut s) = project();
        let v = call(&mut s, "check", json!({})).unwrap();
        assert_eq!(v["passed"], true, "{v}");
        assert_eq!(
            (v["errors"].as_u64(), v["warnings"].as_u64()),
            (Some(0), Some(0))
        );
        let rebuilt = call(&mut s, "rebuild", json!({})).unwrap();
        for (c, r) in v["parts"]
            .as_array()
            .unwrap()
            .iter()
            .zip(rebuilt["parts"].as_array().unwrap())
        {
            assert_eq!(c["hash"], r["hash"]);
        }
        let p = &v["parts"][0];
        assert_eq!(
            p["features"][2],
            json!({"id": "e", "ok": true, "hash": rebuilt["parts"][0]["features"][2]["hash"]})
        );
    }

    #[test]
    fn solids_are_checked_as_they_show() {
        let (_dir, mut s) = project();
        for f in [
            json!({"type": "box", "id": "a", "params": {"x": 10, "y": 10, "z": 10}}),
            json!({"type": "cylinder", "id": "hole", "operation": "cut", "targets": ["a"],
                   "params": {"radius": 2, "height": 20}, "placement": {"origin": [5, 5, -5]}}),
            json!({"type": "box", "id": "lug", "params": {"x": 4, "y": 4, "z": 4},
                   "placement": {"origin": [10, 3, 0]}}),
            json!({"type": "boolean", "id": "u", "op": "unite", "target": "a", "tools": ["lug"]}),
        ] {
            let mut f = f;
            f["part"] = json!("q");
            call(&mut s, "feature.add", f).unwrap();
        }
        let v = call(&mut s, "check", json!({"part": "q"})).unwrap();
        assert_eq!(v["passed"], true, "{v}");
        let q = v["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["part"] == "q")
            .unwrap();
        // The sphere already there, and a as the boolean left it; the lug
        // is a's now.
        assert_eq!(
            q["solids"],
            json!([{"solid": "c", "shown": "c"}, {"solid": "a", "shown": "u"}])
        );
    }

    #[test]
    fn what_fails_is_found() {
        let (dir, mut s) = project();
        let root = dir.path();
        // A torus that can't be built, and a feature file that doesn't read.
        call(
            &mut s,
            "feature.add",
            json!({"part": "q", "type": "torus", "id": "t",
                   "params": {"major_radius": 1, "minor_radius": 1}}),
        )
        .unwrap();
        std::fs::write(root.join("parts/q/features/c.json"), "{ nope").unwrap();
        let e = call(&mut s, "check", json!({})).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        assert_eq!(e.message, "3 check(s) failed");
        let v = &e.details;
        assert_eq!(v["passed"], false);
        assert_eq!(
            codes(v),
            ["invalid_json", "feature_failed c", "feature_failed t"]
        );
        assert_eq!(v["findings"][0]["source"], "doctor");
        assert_eq!(v["findings"][2]["error"]["code"], "rebuild_failed");
        assert_eq!(v["findings"][2]["part"], "q");
        // One part: its own findings, and none of the others'.
        let p = call(&mut s, "check", json!({"part": "p"})).unwrap();
        assert_eq!(p["passed"], true);
        assert_eq!(p["parts"].as_array().unwrap().len(), 1);
        let e = call(&mut s, "check", json!({"part": "nope"})).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
    }

    /// #2278: an assembly's own check and rebuild name a part it places, at
    /// any depth, whose file can't be read, as the whole project's do; a
    /// part that doesn't place it is still clean.
    #[test]
    fn an_assembly_placing_a_part_that_cant_be_read_fails() {
        use crate::assembly::tests::{place_in, project};
        let (dir, mut s) = project();
        let root = dir.path();
        call(
            &mut s,
            "part.create",
            json!({"part": "top", "kind": "assembly"}),
        )
        .unwrap();
        for (asm, at, part) in [
            ("frame", "one", "plate"),
            ("frame", "two", "plate"),
            ("frame", "pin", "bolt"),
            ("top", "sub", "frame"),
        ] {
            place_in(root, asm, at, part, json!("working"), [0.0, 0.0, 0.0]);
        }
        s.reload().unwrap();
        for part in ["frame", "top"] {
            call(&mut s, "check", json!({"part": part})).unwrap();
            call(&mut s, "rebuild", json!({"part": part})).unwrap();
        }
        let file = root.join("parts/plate/part.json");
        for bad in [Some("{"), Some("{}"), None] {
            match bad {
                Some(text) => std::fs::write(&file, text).unwrap(),
                None => std::fs::remove_file(&file).unwrap(),
            }
            s.reload().unwrap();
            let whole = call(&mut s, "check", json!({})).unwrap_err();
            let rebuilt = call(&mut s, "rebuild", json!({})).unwrap_err();
            let said = |e: &crate::error::Error| -> Vec<Value> {
                let all = e.details["findings"].as_array().unwrap().iter();
                all.filter(|f| f["severity"] == "error").cloned().collect()
            };
            assert_eq!(said(&whole).len(), 1, "{bad:?}: {whole:?}");
            for part in ["frame", "top"] {
                let e = call(&mut s, "check", json!({"part": part})).unwrap_err();
                assert_eq!(e.code, Code::CheckFailed);
                assert_eq!(said(&e), said(&whole), "{bad:?} {part}");
                let e = call(&mut s, "rebuild", json!({"part": part})).unwrap_err();
                assert_eq!(json!(e), json!(rebuilt), "{bad:?} {part}");
            }
            call(&mut s, "check", json!({"part": "bolt"})).unwrap();
            call(&mut s, "rebuild", json!({"part": "bolt"})).unwrap();
        }
    }

    /// #2294: an assembly's own check and rebuild fail with the failing
    /// features of every part it places at `working`, at any depth, once
    /// however often it is placed, whatever makes them fail; a part that
    /// doesn't place it is still clean.
    #[test]
    fn an_assembly_placing_a_part_with_a_failing_feature_fails() {
        use crate::assembly::tests::{place_in, project};
        let (dir, mut s) = project();
        let root = dir.path();
        for (part, kind) in [("top", "assembly"), ("lug", "part"), ("rig", "assembly")] {
            call(&mut s, "part.create", json!({"part": part, "kind": kind})).unwrap();
        }
        for (part, ty, f, params) in [
            ("plate", "box", "c", json!({"x": 5, "y": 5, "z": 9})),
            ("lug", "insert", "in", json!({"of": "bolt"})),
        ] {
            let mut add = json!({"part": part, "type": ty, "id": f});
            match ty {
                "insert" => add["of"] = params["of"].clone(),
                _ => add["params"] = params,
            }
            call(&mut s, "feature.add", add).unwrap();
        }
        for (asm, at, part) in [
            ("frame", "one", "plate"),
            ("frame", "two", "plate"),
            ("frame", "pin", "bolt"),
            ("top", "sub", "frame"),
            ("top", "sub2", "frame"),
            ("top", "own", "plate"),
            ("rig", "l", "lug"),
        ] {
            place_in(root, asm, at, part, json!("working"), [0.0, 0.0, 0.0]);
        }
        s.reload().unwrap();
        // What `call` of `part` fails with, as (part, feature, error code):
        // `check`'s findings that fail it, all of them placed parts', and
        // `rebuild`'s `placed`.
        let fails = |s: &mut Session, part: &str| -> Vec<Value> {
            let e = call(s, "check", json!({"part": part})).unwrap_err();
            assert_eq!(e.code, Code::CheckFailed, "{e:?}");
            let all = e.details["findings"].as_array().unwrap().iter();
            let checked: Vec<Value> = all
                .filter(|f| f["severity"] == "error")
                .map(|f| {
                    assert_eq!(f["code"], "feature_failed", "{f}");
                    assert_eq!(f["in"], part, "{f}");
                    json!([f["part"], f["feature"], f["error"]["code"]])
                })
                .collect();
            let e = call(s, "rebuild", json!({"part": part})).unwrap_err();
            assert_eq!(e.code, Code::RebuildFailed, "{e:?}");
            assert_eq!(e.details["parts"][0]["failed"], 0, "{e:?}");
            // The message names the first, and counts the rest.
            let n = checked.len();
            let text = |v: &Value| v.as_str().unwrap().to_owned();
            let (p, f) = (text(&checked[0][0]), text(&checked[0][1]));
            let more = match n {
                1 => String::new(),
                _ => format!(", and {} more", n - 1),
            };
            assert_eq!(
                e.message,
                format!("{n} feature(s) failed to rebuild: {p}/{f} in a part it places{more}")
            );
            let mut rebuilt = Vec::new();
            for p in e.details["placed"].as_array().unwrap() {
                let features = p["features"].as_array().unwrap();
                assert_eq!(p["failed"], features.len(), "{p}");
                rebuilt.extend(
                    features
                        .iter()
                        .map(|f| json!([p["part"], f["id"], f["error"]["code"]])),
                );
            }
            assert_eq!(checked, rebuilt);
            checked
        };
        let clean = |s: &mut Session, part: &str| {
            call(s, "check", json!({"part": part})).unwrap();
            call(s, "rebuild", json!({"part": part})).unwrap();
        };
        for part in ["frame", "top", "rig"] {
            clean(&mut s, part);
        }
        // The file doesn't read, holds a merge conflict, or reads and
        // doesn't build.
        let file = root.join("parts/plate/features/c.json");
        let good = std::fs::read_to_string(&file).unwrap();
        let mut conflicted: Value = serde_json::from_str(&good).unwrap();
        conflicted["conflicts"] =
            json!({"/params/x": {"base": 0.005, "ours": 0.006, "theirs": 0.007}});
        let mut unbuilt: Value = serde_json::from_str(&good).unwrap();
        unbuilt["params"]["x"] = json!(-1);
        for (bad, code) in [
            ("{".to_owned(), "invalid_json"),
            (conflicted.to_string(), "merge_conflict"),
            (unbuilt.to_string(), "invalid_param"),
        ] {
            std::fs::write(&file, bad).unwrap();
            s.reload().unwrap();
            for part in ["frame", "top"] {
                let got = fails(&mut s, part);
                assert_eq!(got.len(), 1, "{part}: {got:?}");
                assert_eq!(got[0][0], "plate");
                assert_eq!(got[0][1], "c");
                assert_eq!(got[0][2], code);
            }
            clean(&mut s, "bolt");
            clean(&mut s, "rig");
            // Mended, both are clean again.
            std::fs::write(&file, &good).unwrap();
            s.reload().unwrap();
            for part in ["frame", "top"] {
                clean(&mut s, part);
            }
        }
        // Two parts fail: the first is named, the other counted.
        std::fs::write(&file, "{").unwrap();
        let bolt = root.join("parts/bolt/features");
        let shank = std::fs::read_dir(&bolt).unwrap().next().unwrap().unwrap();
        let kept = std::fs::read(shank.path()).unwrap();
        std::fs::write(shank.path(), "{").unwrap();
        s.reload().unwrap();
        assert_eq!(fails(&mut s, "frame").len(), 2);
        std::fs::write(&file, &good).unwrap();
        std::fs::write(shank.path(), kept).unwrap();
        // A placed part fails because a part it inserts can't be read.
        std::fs::write(root.join("parts/bolt/part.json"), "{").unwrap();
        s.reload().unwrap();
        let got = fails(&mut s, "rig");
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((&got[0][0], &got[0][1]), (&json!("lug"), &json!("in")));
    }

    #[test]
    fn parts_numbered_alike_fail() {
        let (dir, mut s) = project();
        call(
            &mut s,
            "props.set",
            json!({"part": "p", "properties": {"number": "7"}}),
        )
        .unwrap();
        // By hand, as a merge of two branches might leave it.
        let q = crate::doc::canonical::to_string(
            &json!({"format": 1, "kind": "ryupdm.properties", "number": "7"}),
        );
        std::fs::write(dir.path().join("parts/q/properties.json"), q).unwrap();
        let e = call(&mut s, "check", json!({})).unwrap_err();
        assert_eq!(
            codes(&e.details),
            ["part_number_duplicate", "part_number_duplicate"]
        );
        assert_eq!(e.details["findings"][0]["source"], "doctor");
        // Each involves both parts, so checking either keeps both.
        let e = call(&mut s, "check", json!({"part": "q"})).unwrap_err();
        assert_eq!(e.details["errors"], 2);
    }

    #[test]
    fn release_findings_are_part_of_the_check() {
        use crate::git::tests::git;
        let (dir, mut s) = project();
        let root = dir.path();
        git(root, &["init", "-q", "-b", "main"]);
        call(
            &mut s,
            "props.set",
            json!({"part": "q", "properties": {"number": "1"}}),
        )
        .unwrap();
        call(&mut s, "release.propose", json!({"part": "q"})).unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "release q A"]);
        let v = call(&mut s, "check", json!({})).unwrap();
        assert_eq!((&v["schema"], &v["passed"]), (&json!(1), &json!(true)));
        let f = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["source"] == "release")
            .unwrap();
        assert_eq!(
            (&f["code"], &f["part"], &f["label"]),
            (&json!("release_tag_missing"), &json!("q"), &json!("A"))
        );
        // Only the part asked about.
        let p = call(&mut s, "check", json!({"part": "p"})).unwrap();
        assert!(
            p["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["source"] != "release")
        );
        // Released content rebuilds to what its record says.
        let v = call(&mut s, "check", json!({"results": true})).unwrap();
        let release: Vec<&Value> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["source"] == "release")
            .collect();
        assert_eq!(release.len(), 1, "{v}");
        // An official record edited is an error.
        let path = root.join("releases/q/A.json");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("\"agent\"", "\"someone\"")).unwrap();
        let e = call(&mut s, "check", json!({"part": "q"})).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        assert!(
            e.details["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "release_modified")
        );
    }

    #[test]
    fn interfering_instances_are_a_warning() {
        use crate::assembly::tests::place_in;
        let (dir, mut s) = crate::assembly::tests::project();
        place_in(
            dir.path(),
            "frame",
            "p1",
            "plate",
            json!("working"),
            [0.0; 3],
        );
        place_in(
            dir.path(),
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.01, 0.01, 0.0],
        );
        place_in(
            dir.path(),
            "frame",
            "b2",
            "bolt",
            json!("working"),
            [0.03, 0.01, 0.005],
        );
        s.refresh().unwrap();
        // Unasked, check runs no interference (design 525), and says so
        // once for the assembly, as a note that counts as no warning.
        let v = run(&mut s, None, None, false, false, None, None).unwrap();
        let findings = v["findings"].as_array().unwrap();
        assert!(
            !findings.iter().any(|f| f["code"] == "instances_interfere"),
            "{v}"
        );
        let notes: Vec<&Value> = findings
            .iter()
            .filter(|f| f["code"] == "interference_not_checked")
            .collect();
        assert_eq!(notes.len(), 1, "{v}");
        assert_eq!(
            (
                &notes[0]["part"],
                &notes[0]["severity"],
                &notes[0]["details"]["command"]
            ),
            (
                &json!("frame"),
                &json!("info"),
                &json!("ryucad interference frame")
            )
        );
        let warned = findings
            .iter()
            .filter(|f| f["severity"] == "warning")
            .count();
        assert_eq!(v["warnings"], json!(warned), "{v}");
        assert!(v["passed"].as_bool().unwrap(), "{v}");
        // Asked, it reports each pair that shares a volume.
        let v = run(&mut s, None, None, false, true, None, None).unwrap();
        let found: Vec<&Value> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "instances_interfere")
            .collect();
        assert_eq!(found.len(), 1, "{v}");
        assert_eq!(
            (&found[0]["a"], &found[0]["b"], &found[0]["severity"]),
            (
                &json!("frame/p1/slab"),
                &json!("frame/b1/shank"),
                &json!("warning")
            )
        );
        assert!(v["passed"].as_bool().unwrap(), "{v}");
        // Asked, there is nothing to note.
        assert!(
            !v["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "interference_not_checked"),
            "{v}"
        );
        // One part checked alone isn't an assembly's.
        let v = run(&mut s, Some("bolt"), None, false, true, None, None).unwrap();
        assert!(
            !v["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "instances_interfere")
        );
        // A part checked alone gets no note: it places nothing.
        let v = run(&mut s, Some("bolt"), None, false, false, None, None).unwrap();
        assert!(
            !v["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "interference_not_checked"),
            "{v}"
        );
    }

    #[test]
    fn an_assembly_reports_what_the_assemblies_it_places_fail() {
        // Issue #158: `top` places `frame`, one of whose mates fails.
        let (dir, mut s) = crate::mate::tests::hinged_with_failing_mate();
        call(
            &mut s,
            "part.create",
            json!({"part": "top", "kind": "assembly"}),
        )
        .unwrap();
        crate::assembly::tests::place_in(
            dir.path(),
            "top",
            "f",
            "frame",
            json!("working"),
            [0.0; 3],
        );
        s.refresh().unwrap();
        let e = call(&mut s, "check", json!({"part": "top"})).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed, "{e:?}");
        let failed: Vec<Value> = e.details["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "feature_failed")
            .map(|f| json!([f["part"], f["feature"], f["in"], f["error"]["code"]]))
            .collect();
        assert_eq!(
            failed,
            [json!(["frame", "m2", "top", "reference_unresolved"])],
            "{e:?}"
        );
        // The rebuild fails too: its own report first, then what fails in
        // the assemblies it places.
        let e = call(&mut s, "rebuild", json!({"part": "top"})).unwrap_err();
        assert_eq!(e.code, Code::RebuildFailed, "{e:?}");
        let parts = e.details["parts"].as_array().unwrap();
        assert_eq!(
            (&parts[0]["part"], &parts[0]["failed"]),
            (&json!("top"), &json!(0))
        );
        let placed = &e.details["placed"];
        assert_eq!(placed[0]["part"], "frame", "{e:?}");
        assert_eq!(placed[0]["features"][0]["id"], "m2", "{e:?}");
        assert_eq!(
            placed[0]["features"][0]["error"]["code"],
            "reference_unresolved"
        );
        // Checking the whole project reports it once, as frame's own.
        let e = call(&mut s, "check", json!({})).unwrap_err();
        let failed: Vec<&Value> = e.details["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "feature_failed")
            .collect();
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(failed[0].get("in").is_none(), "{failed:?}");
        // With the mate gone, both pass.
        call(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "m2"}),
        )
        .unwrap();
        call(&mut s, "check", json!({"part": "top"})).unwrap();
        call(&mut s, "rebuild", json!({"part": "top"})).unwrap();
    }

    #[test]
    fn a_stale_sketch_is_a_warning() {
        let (dir, mut s) = project();
        let path = dir.path().join("parts/p/features/s.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v["entities"]["p3"]["m"] = json!([0.5, 0.5]);
        crate::doc::project::write_json(&path, &v).unwrap();
        let v = call(&mut s, "check", json!({})).unwrap();
        assert_eq!(v["passed"], true);
        assert_eq!(codes(&v), ["sketch_stale"]);
        assert_eq!(v["findings"][0]["severity"], "warning");
        assert_eq!(v["findings"][0]["source"], "doctor");
    }

    /// Issues #2451 and #2452: doctor's look at one part rebuilds that part
    /// in the session, where the rest of the check finds it, and no other,
    /// though both are coloured, one names an edge and an assembly places it.
    #[test]
    fn a_parts_check_rebuilds_no_other_part() {
        use crate::doctor::diagnose_with;
        let (dir, mut s) = project();
        // An assembly, whose mates doctor judges, and a part that names an
        // edge a later feature might split.
        let v = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
        let edge = v["bodies"][0]["edges"][0]["name"].as_str().unwrap();
        let round = json!({"part": "p", "type": "fillet", "id": "f", "radius": 0.5, "edges": [format!("p/b/{edge}")]});
        call(&mut s, "feature.add", round).unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "a", "kind": "assembly"}),
        )
        .unwrap();
        let placed = json!({"part": "a", "type": "instance", "id": "i", "of": "p"});
        call(&mut s, "feature.add", placed).unwrap();
        for part in ["p", "q"] {
            let colours = json!({"format": 1, "kind": "ryucad.appearance", "solids": {"gone": {"colour": "#ff0000"}}});
            let path = dir.path().join(format!("parts/{part}/appearance.json"));
            crate::doc::project::write_json(&path, &colours).unwrap();
        }
        s.reload().unwrap();
        let mut s = s.with_budget(1);
        let ids = ["p", "q"].map(|p| Id::parse(p, "part").unwrap());
        for (only, held) in [(Some(&ids[..1]), 1), (Some(&ids[1..]), 1), (None, 2)] {
            let found = crate::field::tests::brings_back(&mut s, held, |s| {
                diagnose_with(s, only)
                    .iter()
                    .filter(|i| i.code == "appearance_unresolved")
                    .map(|i| i.files[0].clone())
                    .collect::<Vec<_>>()
            });
            let asked = only.unwrap_or(&ids);
            let files: Vec<_> = asked
                .iter()
                .map(|p| format!("parts/{p}/appearance.json"))
                .collect();
            assert_eq!(found, files);
        }
    }

    /// A stale sketch is its own part's, though the project's parameters,
    /// everyone's file, are part of why: another part's check doesn't say it.
    #[test]
    fn a_stale_sketch_is_its_own_parts() {
        let (dir, mut s) = project();
        let path = dir.path().join("parts/p/features/s.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v["entities"]["p3"]["m"] = json!([0.5, 0.5]);
        crate::doc::project::write_json(&path, &v).unwrap();
        call(
            &mut s,
            "param.set",
            json!({"scope": "project", "parameters": {"wall": "3 mm"}}),
        )
        .unwrap();
        for (part, stale) in [(json!("p"), true), (json!("q"), false), (json!(null), true)] {
            let v = call(&mut s, "check", json!({"part": part})).unwrap();
            assert_eq!(codes(&v).contains(&"sketch_stale".into()), stale, "{v}");
        }
    }

    #[test]
    fn against_a_revision_it_says_what_changed() {
        use crate::git::tests::git;
        let (dir, mut s) = project();
        let root = dir.path();
        git(root, &["init", "-q", "-b", "main"]);
        git(
            root,
            &["config", crate::drivers::TEXTCONV, "ryucad git textconv"],
        );
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "start"]);
        call(
            &mut s,
            "feature.edit",
            json!({"part": "q", "id": "c", "params": {"radius": 2}}),
        )
        .unwrap();
        let v = call(&mut s, "check", json!({"against": "HEAD"})).unwrap();
        assert_eq!(v["passed"], true, "{v}");
        let c = &v["against"]["parts"]["q"]["features"]["c"];
        assert_eq!(c["changes"][0]["to"], "2 mm");
        assert_ne!(c["model"]["from"]["hash"], c["model"]["to"]["hash"]);
        assert_eq!(v["against"]["from"]["rev"], "HEAD");
        // Only the part asked about.
        let p = call(&mut s, "check", json!({"part": "p", "against": "HEAD"})).unwrap();
        assert_eq!(p["against"]["parts"], json!({}));
        // A failing check keeps what changed in its report.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "q", "id": "c", "params": {"radius": 1000000}}),
        )
        .unwrap();
        let e = call(&mut s, "check", json!({"against": "HEAD"})).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        assert_eq!(
            e.details["against"]["parts"]["q"]["features"]["c"]["model"]["to"]["ok"],
            false
        );
        let e = call(&mut s, "check", json!({"against": "nowhere"})).unwrap_err();
        assert_eq!(e.code, Code::RevNotFound);
    }

    #[test]
    fn an_unfinished_merge_fails() {
        use crate::validate::tests::{both_edit, boxed};
        let mut m = boxed();
        both_edit(&mut m, json!({"x": 15}), json!({"x": 12}));
        m.merge("theirs");
        let e = m.call("check", json!({})).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        let found: Vec<(&str, &str)> = e.details["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                (
                    f["code"].as_str().unwrap(),
                    f["files"][0].as_str().unwrap_or(""),
                )
            })
            .filter(|(c, _)| !c.starts_with("git_"))
            .collect();
        assert_eq!(
            found,
            [
                ("merge_conflict", "parts/p/features/b.json"),
                ("unmerged_path", "parts/p/features/b.json")
            ]
        );
        // Settled but not added: still unmerged.
        m.call(
            "merge.resolve",
            json!({"resolutions": [{"conflict": "parts/p/features/b.json#/params/x",
                                    "choice": "theirs"}]}),
        )
        .unwrap();
        let e = m.call("check", json!({})).unwrap_err();
        assert_eq!(e.details["errors"], 1);
        m.git(&["add", "-A"]);
        let v = m.call("check", json!({})).unwrap();
        assert_eq!(v["passed"], true, "{v}");
    }

    #[test]
    fn a_cache_that_disagrees_with_the_files_fails() {
        let (_dir, mut s) = project();
        s.rebuilt(&id("q")).unwrap();
        let wrong = Error::new(Code::Internal, "not what the files say");
        s.cached_mut(&id("q")).unwrap().features[0].1 = Err(wrong);
        let e = call(&mut s, "check", json!({})).unwrap_err();
        assert_eq!(codes(&e.details), ["cache_mismatch c"]);
        assert_eq!(e.details["findings"][0]["cached"]["error"], "internal");
    }

    /// #2401: `check` never holds the project's two rebuilds together, and
    /// lets go of what it has compared; every difference a cache's wrong
    /// entry makes, in a part and in the assemblies over it, shows as it
    /// did, whatever the session may hold.
    #[test]
    fn a_wrong_entry_in_the_disk_cache_is_found_whatever_is_held() {
        let (dir, _s) = crate::field::tests::beside_plain_parts();
        let cache = tempfile::tempdir().unwrap();
        let opened = || {
            let disk = crate::cache::Disk::open(cache.path(), [7; 32]);
            Session::open(dir.path())
                .unwrap()
                .with_disk(Some(std::sync::Arc::new(disk)))
        };
        let report = |v: Result<Value>| v.unwrap_or_else(|e| e.details);
        let sound = report(call(&mut opened(), "check", json!({"interference": true})));
        assert!(!sound.to_string().contains("cache_mismatch"), "{sound}");
        // Each body's entry given another's bytes: sound, but wrong.
        let mut entries = Vec::new();
        let mut dirs = vec![cache.path().to_owned()];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let path = e.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.components().any(|c| c.as_os_str() == "features") {
                    entries.push(path);
                }
            }
        }
        entries.sort();
        assert!(entries.len() >= 6, "{entries:?}");
        let mut bytes: Vec<Vec<u8>> = entries.iter().map(|p| std::fs::read(p).unwrap()).collect();
        bytes.rotate_left(1);
        let plant = || {
            for (path, bytes) in entries.iter().zip(&bytes) {
                std::fs::write(path, bytes).unwrap();
            }
        };
        let mut found = Vec::new();
        for budget in [0, 1, 1 << 40] {
            plant();
            let mut s = opened().with_budget(budget);
            // Asked twice: the second time of a session that holds what
            // its budget lets it.
            for _ in 0..2 {
                let e = call(&mut s, "check", json!({"interference": true})).unwrap_err();
                assert_eq!(e.code, Code::CheckFailed);
                found.push(e.details);
            }
        }
        for f in &found[1..] {
            assert_eq!(f, &found[0]);
        }
        let differ: Vec<String> = found[0]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "cache_mismatch")
            .map(|f| {
                format!(
                    "{}/{}",
                    f["part"].as_str().unwrap(),
                    f["feature"].as_str().unwrap()
                )
            })
            .collect();
        for k in 0..6 {
            assert!(differ.contains(&format!("q{k}/b")), "{differ:?}");
        }
        // What was built from nothing is right all the same.
        assert_eq!(found[0]["parts"], sound["parts"]);
        let rest = |v: &Value| -> Vec<Value> {
            let all = v["findings"].as_array().unwrap().iter();
            all.filter(|f| f["code"] != "cache_mismatch")
                .cloned()
                .collect()
        };
        assert_eq!(rest(&found[0]), rest(&sound));
    }

    /// A rebuild the session holds and has wrong is compared before the
    /// budget may let go of it.
    #[test]
    fn a_wrong_rebuild_is_found_before_a_budget_lets_it_go() {
        let (_dir, mut s) = crate::field::tests::beside_plain_parts();
        for k in 0..6 {
            s.rebuilt(&id(&format!("q{k}"))).unwrap();
        }
        for k in 0..6 {
            let wrong = Error::new(Code::Internal, "not what the files say");
            s.cached_mut(&id(&format!("q{k}"))).unwrap().features[0].1 = Err(wrong);
        }
        let e = call(&mut s, "check", json!({})).unwrap_err();
        let n = codes(&e.details)
            .iter()
            .filter(|c| *c == "cache_mismatch b")
            .count();
        assert_eq!(n, 6, "{}", e.details);
    }

    #[test]
    fn a_parameter_nothing_reads_is_a_warning_check_passes() {
        let (_dir, mut s) = project();
        call(
            &mut s,
            "param.set",
            json!({"part": "q", "parameters": {"spare": "1 mm"}}),
        )
        .unwrap();
        let v = call(&mut s, "check", json!({})).unwrap();
        assert_eq!(v["passed"], true, "{v}");
        assert_eq!(codes(&v), ["parameter_unused"]);
        let f = &v["findings"][0];
        assert_eq!(
            (&f["severity"], &f["source"], &f["part"]),
            (&json!("warning"), &json!("doctor"), &json!("q"))
        );
        assert_eq!(f["parameters"], json!([{"name": "spare", "read_by": []}]));
        // A part's issue is its own: checking `p` alone doesn't report it.
        let p = call(&mut s, "check", json!({"part": "p"})).unwrap();
        assert!(codes(&p).is_empty(), "{p}");
    }

    #[test]
    fn check_reports_an_inserts_warnings_and_its_failures() {
        let (dir, mut s) = crate::insert::tests::boarded();
        // The source fails: a warning on the inserting part.
        let f = dir.path().join("parts/pcb/features/u1.json");
        let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        v["params"]["x"] = json!("-1 mm");
        std::fs::write(&f, crate::doc::canonical::to_string(&v)).unwrap();
        s.reload().unwrap();
        let r = call(&mut s, "check", json!({"part": "enclosure"})).unwrap();
        let codes = codes(&r);
        assert!(
            codes.iter().any(|c| c == "insert_source_failed pcb"),
            "{codes:?}"
        );
        // The inserted solids aren't checked again in the inserting part.
        let checked = &r["parts"][0];
        assert!(
            checked["solids"]
                .as_array()
                .is_none_or(|a| a.iter().all(|x| x["solid"] != "pcb/board")),
            "{r}"
        );
    }

    #[test]
    fn check_holes_runs_the_hole_checks_and_only_then() {
        let (_dir, mut s) = crate::hole::tests::drilled();
        crate::hole::tests::put(
            &mut s,
            "h",
            json!({"format": 23, "points": ["p1"], "form": "simple",
            "thread": {"standard": "iso_metric", "size": "M3", "depth": "2 mm"},
            "diameter": "2.53 mm", "depth": {"blind": "4 mm"}}),
        );
        let runs = crate::hole::check::runs;
        let before = runs();
        let v = run(&mut s, None, None, false, false, None, None).unwrap();
        assert!(
            !v["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"].as_str().is_some_and(|c| c.starts_with("hole_")))
        );
        assert_eq!(runs(), before, "a plain check runs no hole check");
        let v = run(
            &mut s,
            None,
            None,
            false,
            false,
            Some(crate::hole::check::Options::default()),
            None,
        )
        .unwrap();
        let f = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["code"] == "hole_tap_drill_nonstandard")
            .unwrap();
        assert_eq!(
            (
                f["part"].as_str(),
                f["source"].as_str(),
                f["severity"].as_str()
            ),
            (Some("p"), Some("holes"), Some("info"))
        );
        assert_eq!(runs(), before + 1);
    }

    #[test]
    fn check_fasteners_runs_the_fastener_checks_and_only_then() {
        let (_dir, mut s) = crate::fasteners::tests::stacked();
        let plain = run(&mut s, None, None, false, false, None, None).unwrap();
        assert!(!plain.to_string().contains("hole_unfastened"));
        let v = call(&mut s, "check", json!({"fasteners": true})).unwrap();
        let f: Vec<_> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["source"] == "fasteners")
            .collect();
        assert_eq!(f.len(), 1, "{v}");
        assert_eq!(f[0]["code"], "hole_unfastened");
        assert_eq!(f[0]["part"], "frame");
        assert_eq!(f[0]["severity"], "warning");
    }
}
