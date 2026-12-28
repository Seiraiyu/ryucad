//! `board.model3d` (ryueda 19.F, design 1361): what the 3D board draws,
//! for the window and for agents. The stackup's heights, each placed
//! part's models where `ryu_mcad::model_pose` puts them (the one meaning
//! `board mcad` and ryucad share), and a placeholder, with its reason,
//! for a part no model draws: its courtyard's box raised to its height.
//! Built on `board mcad`'s document, so both say the same of a part.
//!
//! The bare board is `board mcad`'s: its outline and cutouts as
//! contours of lines and three-point arcs, and every hole, the vias'
//! too, with whether it is plated.
//!
//! Heights are nanometres with the board's top face at 0, and its bottom
//! at minus its thickness; poses are metres, as `model_pose` gives them.

use super::load::BoardFiles;
use super::occ::Occ;
use super::shapes::BoardShapes;
use super::stackup::{StackLayer, Stackup};
use crate::error::Result;
use crate::project::Project;
use ryu_mcad as mcad;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A placeholder's height when its footprint states none: 1 mm.
pub const DEFAULT_HEIGHT_NM: i64 = 1_000_000;

/// Where a model's mesh stands.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshState {
    /// Meshed and kept: `board.model_mesh` answers it now.
    Cached,
    /// Being meshed: `model3d.meshed` says when it is done.
    Pending,
    /// ryucad couldn't mesh it: its refusal.
    Failed(Value),
    /// No ryucad to mesh it with.
    NoMesher,
    /// The ryucad found is too old to mesh any model: why, once for all.
    MesherTooOld(Value),
}

impl MeshState {
    fn word(&self) -> &'static str {
        match self {
            MeshState::Cached => "cached",
            MeshState::Pending => "pending",
            MeshState::Failed(_) => "failed",
            MeshState::NoMesher => "no_mesher",
            MeshState::MesherTooOld(_) => "mesher_too_old",
        }
    }
}

/// A model to mesh: its key (a STEP file's BLAKE3, or
/// [`crate::mesher::ryucad_key`]) and where it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub key: String,
    pub source: crate::mesher::Source,
}

/// The key a model's mesh is kept under, and where it is meshed from;
/// `root` is the ryueda project's folder.
pub fn wanted(
    root: &std::path::Path,
    files: &[super::mcad::ModelFile],
    m: &mcad::ModelRef,
) -> Wanted {
    match m {
        mcad::ModelRef::Step { blake3, .. } => Wanted {
            key: blake3.clone(),
            source: crate::mesher::Source::Step {
                path: files
                    .iter()
                    .find(|f| &f.blake3 == blake3)
                    .map(|f| root.join(&f.path))
                    .unwrap_or_default(),
                blake3: blake3.clone(),
            },
        },
        mcad::ModelRef::Ryucad { project, part, rev } => Wanted {
            key: crate::mesher::ryucad_key(&format!("{project}\0{rev}"), part),
            source: crate::mesher::Source::Ryucad {
                project: root.join(project),
                part: part.clone(),
                rev: (!rev.is_empty()).then(|| rev.clone()),
            },
        },
    }
}

/// The stackup's layers from the top, each with its top and bottom
/// heights: copper named as the shapes name it.
pub fn heights(s: &Stackup) -> Vec<Value> {
    let names = super::stackup::names(s.copper());
    let mut z = 0;
    let mut k = 0;
    s.layers
        .iter()
        .map(|l| {
            let top = z;
            z -= l.thickness_nm();
            match l {
                StackLayer::Copper { role, .. } => {
                    k += 1;
                    json!({"kind": "copper", "name": names[k - 1], "role": role.word(),
                           "z_top_nm": top, "z_bottom_nm": z})
                }
                StackLayer::Dielectric { form, .. } => {
                    json!({"kind": "dielectric", "form": form, "z_top_nm": top, "z_bottom_nm": z})
                }
            }
        })
        .collect()
}

/// The answer for board `b`: its stackup's heights and colours, its
/// parts, and the meshes they want with `state`'s word for each. A part
/// carries its models' keys and poses; one no model draws, a placeholder
/// as well, with its reason (`no_model`, `scaled`, `no_mesher`,
/// `mesher_too_old`, `mesh_failed`); a ryucad too old is said once, as
/// `mesher_error`. DNP parts are flagged, never left out: the window
/// shows them as ghosts or hides them.
pub fn answer(
    p: &Project,
    b: &BoardFiles,
    shapes: &BoardShapes,
    occs: &[Occ],
    state: &dyn Fn(&Wanted) -> MeshState,
) -> Result<(Value, Vec<Wanted>)> {
    let file = super::cmd::board_of(b)?;
    let stackup = super::stackup::of(&p.presets, file);
    // With the vias' holes: the 3D board draws every hole's wall.
    let (doc, files) = super::mcad::document(p, b, shapes, occs, true, "")?;
    let thickness = doc.board.thickness_nm;
    let courtyards: BTreeMap<&str, &super::shapes::CourtyardInfo> = shapes
        .courtyards
        .iter()
        .map(|c| (c.occurrence.as_str(), c))
        .collect();
    let mut meshes: BTreeMap<String, (Wanted, MeshState)> = BTreeMap::new();
    let mut parts = Vec::new();
    let mut mesher_error = None;
    for (occ, part) in &doc.parts {
        let mut models = Vec::new();
        let mut drawn = false;
        let mut reason = None;
        let mut error = None;
        for m in &part.models {
            let Some(pose) = mcad::model_pose(part, m, thickness) else {
                reason.get_or_insert("scaled");
                continue;
            };
            let w = wanted(&p.root, &files, &m.model);
            let s = meshes
                .entry(w.key.clone())
                .or_insert_with(|| (w.clone(), state(&w)))
                .1
                .clone();
            // A model that can't be drawn is still listed, with its pose,
            // beside the placeholder: what an agent needs to know of it.
            match s {
                MeshState::NoMesher => {
                    reason = Some("no_mesher");
                }
                MeshState::MesherTooOld(e) => {
                    reason = Some("mesher_too_old");
                    mesher_error = Some(e);
                }
                MeshState::Failed(e) => {
                    reason = Some("mesh_failed");
                    error = Some(e);
                }
                MeshState::Cached | MeshState::Pending => drawn = true,
            }
            models.push(json!({"key": w.key, "pose": {"r": pose.r, "t": pose.t}}));
        }
        let mut v = json!({
            "ref": format!("{}:{}", b.id, part.designator),
            "occurrence": occ,
            "designator": part.designator,
            "side": part.side,
            "at": part.at,
            "rotation_mdeg": part.rotation_mdeg,
            "models": models,
        });
        if part.dnp {
            v["dnp"] = json!(true);
        }
        if !drawn {
            let c = courtyards.get(occ.as_str());
            let height = c.and_then(|c| c.span).map_or(DEFAULT_HEIGHT_NM, |(_, h)| h);
            let outline: Vec<[i64; 2]> = c
                .map(|c| c.frame.iter().map(|q| [q.x, q.y]).collect())
                .unwrap_or_default();
            let mut ph = json!({
                "reason": reason.unwrap_or("no_model"),
                "outline": outline,
                "height_nm": height,
            });
            if let Some(e) = error {
                ph["error"] = e;
            }
            v["placeholder"] = ph;
        }
        parts.push(v);
    }
    let mut out = json!({
        "board": format!("board/{}", b.id),
        "token": b.revision,
        "thickness_nm": thickness,
        "outline": doc.board.outline,
        "cutouts": doc.board.cutouts,
        "holes": doc.board.holes,
        "stackup": heights(&stackup),
        "parts": parts,
        "meshes": meshes.iter().map(|(k, (_, s))| json!({"key": k, "state": s.word()})).collect::<Vec<_>>(),
    });
    for (k, x) in [
        ("mesher_error", json!(mesher_error)),
        ("finish", json!(stackup.finish)),
        ("mask_colour", json!(stackup.mask_colour)),
        ("silk_colour", json!(stackup.silk_colour)),
    ] {
        if !x.is_null() {
            out[k] = x;
        }
    }
    Ok((out, meshes.into_values().map(|(w, _)| w).collect()))
}

/// `board.model3d`: [`answer`] for `board`, the meshes' states the
/// session's [`super::meshcache::Models`] says, every model it lacks
/// queued there. With `since` the board's token, the board hasn't
/// moved: the answer is `{board, token, since, meshes}` alone.
pub fn run(
    session: &mut crate::session::Session,
    board: &str,
    since: Option<&str>,
    wait: bool,
) -> Result<Value> {
    let id = super::cmd::find(session.project(), board)?.id.clone();
    let checked = session.board_check(&id)?;
    let p = session.project();
    let b = &p.boards[&id];
    let file = super::cmd::board_of(b)?;
    let (_, occs) = super::occ::occurrences(p, &file.design)?;
    let models = session.models();
    models.refresh();
    let (mut v, wanted) = answer(p, b, &checked.shapes, &occs, &|w| models.state(w))?;
    models.queue(&wanted);
    if wait && models.installed() {
        // Each mesher stops at its cap, so this ends; the answer is made
        // again with what they made.
        let n = u32::try_from(wanted.len()).unwrap_or(u32::MAX).max(1);
        models.wait(crate::mesher::CAP * n);
        v = answer(p, b, &checked.shapes, &occs, &|w| models.state(w))?.0;
    }
    if let Some(cached) = v["meshes"].as_array_mut() {
        for m in cached.iter_mut().filter(|m| m["state"] == "cached") {
            if let Some(path) = m["key"].as_str().map(|k| models.path(k)) {
                m["path"] = json!(path);
            }
        }
    }
    if since.is_some_and(|s| s == b.revision) {
        let mut a = json!({
            "board": v["board"],
            "token": v["token"],
            "since": since,
            "meshes": v["meshes"],
        });
        if let Some(e) = v.get("mesher_error") {
            a["mesher_error"] = e.clone();
        }
        return Ok(a);
    }
    if let Some(s) = since {
        v["since"] = json!(s);
    }
    Ok(v)
}

/// `board.model_mesh`: the mesh kept under `key`, its bytes after the
/// answer; `pending` while it is meshed; refused when it failed, when
/// there's no ryucad, or when no board of this session asked for it.
pub fn mesh_answer(
    session: &mut crate::session::Session,
    key: &str,
) -> Result<ryu_session::rpc::Answer> {
    use crate::error::{Code, Error};
    match session.models().get(key) {
        Ok((bytes, looks)) => Ok(ryu_session::rpc::Answer::bytes(
            json!({"key": key, "looks": looks}),
            ryu_mcad::mesh::ENCODING,
            bytes,
        )),
        Err(Some(MeshState::Pending)) => Ok(ryu_session::rpc::Answer::json(
            json!({"key": key, "state": "pending"}),
        )),
        Err(Some(MeshState::Failed(e) | MeshState::MesherTooOld(e))) => Err(
            serde_json::from_value::<Error>(e.clone()).unwrap_or_else(|_| {
                Error::new(Code::MesherFailed, "ryucad couldn't mesh the model")
                    .with("model", key)
                    .with("error", e)
            }),
        ),
        Err(Some(MeshState::NoMesher)) => Err(crate::mesher::not_installed(key)),
        Err(Some(MeshState::Cached) | None) => Err(Error::new(
            Code::InvalidParam,
            format!("no mesh is kept under {key}: ask board model3d for its board first"),
        )
        .with("param", "key")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A placed board, its answer under `state`, every footprint given
    /// a STEP model when `models`.
    fn buck(state: &dyn Fn(&Wanted) -> MeshState, models: bool) -> (Value, Vec<Wanted>) {
        let (_dir, mut p, id) = crate::board::shapes::tests::placed();
        crate::board::mcad::tests::with_model(&mut p, "models/a.step", &"ab".repeat(32));
        if !models {
            for lib in std::sync::Arc::make_mut(&mut p.libraries)
                .values_mut()
                .flatten()
            {
                for f in lib.footprints.values_mut() {
                    if let Ok(f) = f.item.as_mut() {
                        f.models.clear();
                    }
                }
            }
        }
        let b = p.boards[&id].clone();
        let shapes = crate::board::shapes::build(&p, &b).unwrap();
        let file = crate::board::cmd::board_of(&b).unwrap();
        let (_, occs) = crate::board::occ::occurrences(&p, &file.design).unwrap();
        answer(&p, &b, &shapes, &occs, state).unwrap()
    }

    #[test]
    fn a_part_with_a_model_is_posed_and_one_without_is_a_placeholder() {
        let (v, wanted) = buck(&|_| MeshState::Cached, true);
        assert_eq!(wanted.len(), 1);
        let parts = v["parts"].as_array().unwrap();
        assert!(!parts.is_empty());
        for p in parts {
            assert!(p.get("placeholder").is_none(), "{p}");
            let m = &p["models"][0];
            assert_eq!(m["key"], "ab".repeat(32));
            assert_eq!(m["pose"]["r"].as_array().unwrap().len(), 3);
        }
        assert_eq!(
            v["meshes"],
            json!([{"key": "ab".repeat(32), "state": "cached"}])
        );
        let (v, wanted) = buck(&|_| MeshState::Cached, false);
        assert!(wanted.is_empty());
        for p in v["parts"].as_array().unwrap() {
            assert_eq!(p["placeholder"]["reason"], "no_model", "{p}");
            assert!(p["placeholder"]["height_nm"].as_i64().unwrap() > 0);
            assert_eq!(
                p["placeholder"]["outline"].as_array().unwrap().len(),
                4,
                "{p}"
            );
        }
    }

    #[test]
    fn no_mesher_and_a_failed_mesh_are_placeholders_with_their_reasons() {
        let (v, _) = buck(&|_| MeshState::NoMesher, true);
        assert!(
            v["parts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["placeholder"]["reason"] == "no_mesher")
        );
        let (v, _) = buck(
            &|_| MeshState::Failed(json!({"code": "mesher_failed"})),
            true,
        );
        let p = &v["parts"][0];
        assert_eq!(p["placeholder"]["reason"], "mesh_failed");
        assert_eq!(p["placeholder"]["error"]["code"], "mesher_failed");
        assert_eq!(v["meshes"][0]["state"], "failed");
    }

    #[test]
    fn a_scaled_model_is_a_placeholder_and_asks_for_no_mesh() {
        let (_dir, mut p, id) = crate::board::shapes::tests::placed();
        crate::board::mcad::tests::with_model(&mut p, "models/a.step", &"ab".repeat(32));
        for lib in std::sync::Arc::make_mut(&mut p.libraries)
            .values_mut()
            .flatten()
        {
            for f in lib.footprints.values_mut() {
                if let Ok(f) = f.item.as_mut() {
                    f.models[0].scale_ppm = [2_000_000; 3];
                }
            }
        }
        let b = &p.boards[&id];
        let shapes = crate::board::shapes::build(&p, b).unwrap();
        let file = crate::board::cmd::board_of(b).unwrap();
        let (_, occs) = crate::board::occ::occurrences(&p, &file.design).unwrap();
        let (v, wanted) = answer(&p, b, &shapes, &occs, &|_| MeshState::Cached).unwrap();
        assert!(wanted.is_empty());
        assert_eq!(v["parts"][0]["placeholder"]["reason"], "scaled");
    }

    #[test]
    fn the_stackups_heights_run_down_from_zero_through_its_thickness() {
        let (v, _) = buck(&|_| MeshState::Cached, false);
        let layers = v["stackup"].as_array().unwrap();
        assert_eq!(layers[0]["z_top_nm"], 0);
        assert_eq!(layers[0]["name"], "copper.top");
        assert_eq!(
            layers.last().unwrap()["z_bottom_nm"].as_i64().unwrap(),
            -v["thickness_nm"].as_i64().unwrap()
        );
        for w in layers.windows(2) {
            assert_eq!(w[0]["z_bottom_nm"], w[1]["z_top_nm"]);
        }
    }

    #[test]
    fn the_bare_board_has_its_outline_and_its_holes() {
        // The fixture's pads are surface ones: its holes are none. The
        // buck's plated vias are checked in tests/cli.rs.
        let (v, _) = buck(&|_| MeshState::Cached, false);
        assert!(!v["outline"]["edges"].as_array().unwrap().is_empty());
        assert_eq!(v["holes"], json!([]));
    }
}
