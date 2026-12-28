//! `board envelope` (ryueda 9.C, design 1037): a board's shape as MCAD
//! wants it, from the envelope `ryucad envelope` writes. Applying one sets
//! `board.json`'s outline, cutouts and `mcad`, and writes its circles as
//! NPTH holes (up to the preset's largest drill; larger ones are routed
//! as cutouts) and its keepouts, each marked with the item it came from.
//! Applying again replaces exactly what an earlier envelope wrote and
//! nothing ryueda's own commands made. What an envelope wrote is MCAD's
//! until `board envelope detach`.

use super::cmd::board_of;
use super::file::*;
use super::keepout::{Keep, Keepout, Side};
use super::route::{answer, start};
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::project::Project;
use crate::session::Session;
use crate::write::{Writes, commit, new_id};
use ryu_mcad::envelope::{self as env, Envelope, Sides};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// A document's fault as ryueda's error.
fn fault(f: &ryu_mcad::Fault, path: &str) -> Error {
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
            format!("{path} isn't an envelope ryueda reads: {why}"),
        )
        .with("pointer", pointer)
        .with("reason", why),
    }
}

/// The envelope at `path`, its file name and its BLAKE3.
pub fn read(path: &str) -> Result<(Envelope, String, String)> {
    let p = std::path::Path::new(path);
    let bytes = std::fs::read(p).map_err(|e| Error::io(p, &e))?;
    let d = env::read(&bytes).map_err(|e| fault(&e, path))?;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned());
    Ok((d, name, blake3::hash(&bytes).to_hex().to_string()))
}

fn contour(c: &ryu_mcad::Contour) -> Contour {
    Contour {
        start: c.start,
        edges: c
            .edges
            .iter()
            .map(|e| match e {
                ryu_mcad::Edge::Line { to } => Op::Line { to: *to },
                ryu_mcad::Edge::Arc { mid, to } => Op::Arc { mid: *mid, to: *to },
            })
            .collect(),
    }
}

/// A circle routed as a cutout: two half arcs from its rightmost point.
fn ring(at: [i64; 2], d: i64) -> Contour {
    let r = d / 2;
    let (x, y) = (at[0], at[1]);
    Contour {
        start: [x + r, y],
        edges: vec![
            Op::Arc {
                mid: [x, y + r],
                to: [x - r, y],
            },
            Op::Arc {
                mid: [x, y - r],
                to: [x + r, y],
            },
        ],
    }
}

fn keepout(k: &env::Keepout) -> Keepout {
    let (layers, side) = match k.side {
        Sides::Top => (vec!["top".to_owned()], Some(Side::Top)),
        Sides::Bottom => (vec!["bottom".to_owned()], Some(Side::Bottom)),
        Sides::Both => (vec!["top".to_owned(), "bottom".to_owned()], None),
    };
    Keepout {
        contour: contour(&k.contour),
        layers,
        // No height keeps out placements; a height, taller parts.
        keeps: if k.max_height_nm.is_none() {
            vec![Keep::Placements]
        } else {
            vec![]
        },
        max_height_nm: k.max_height_nm,
        side,
        mcad: Some(McadItem { item: k.id.clone() }),
    }
}

/// What applying `d` writes to board `id`: the writes, and the envelope
/// items added, changed and removed.
pub(crate) struct Plan {
    pub writes: Writes,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

/// The plan of applying `d` (named `name`, `blake3`) to board `id`, from
/// its board file `file`.
pub(crate) fn plan(
    p: &Project,
    id: &Id,
    file: &Board,
    d: &Envelope,
    name: &str,
    b3: &str,
) -> Result<Plan> {
    let preset = super::preset::resolve(p, &file.preset)
        .unwrap_or_else(|| std::sync::Arc::new(super::preset::DEFAULT.clone()));
    let b = p.boards.get(id);
    let mut w = Writes::default();
    let (mut added, mut changed, mut removed) = (Vec::new(), Vec::new(), Vec::new());
    // The board: outline, cutouts (the envelope's, then circles too big to
    // drill), and its marks.
    let mut cutouts: Vec<Contour> = d.cutouts.iter().map(|c| contour(&c.contour)).collect();
    let mut items: Vec<String> = d.cutouts.iter().map(|c| c.id.clone()).collect();
    let mut drilled = Vec::new();
    for c in &d.circles {
        if c.diameter_nm <= preset.drill_max_nm {
            drilled.push(c);
        } else {
            cutouts.push(ring(c.at, c.diameter_nm));
            items.push(c.id.clone());
        }
    }
    let was: BTreeSet<String> = file
        .mcad
        .as_ref()
        .map(|m| m.cutouts.iter().cloned().collect())
        .unwrap_or_default();
    let board = Board {
        outline: contour(&d.outline.contour),
        cutouts,
        mcad: Some(Mcad {
            envelope: name.to_owned(),
            blake3: b3.to_owned(),
            frame: d.frame.clone(),
            cutouts: items.clone(),
            thickness_nm: d.thickness_nm,
        }),
        ..file.clone()
    };
    if &board != file {
        w.put(board_path(id), &board, BOARD_KIND);
        if file.outline != board.outline || file.mcad.is_none() {
            changed.push("outline".to_owned());
        }
        // Each cutout by its item: one whose contour moved under the same
        // item (a resized cutout, a moved routed circle) is changed.
        let before: BTreeMap<&String, &Contour> = file
            .mcad
            .as_ref()
            .map(|m| m.cutouts.iter().zip(&file.cutouts).collect())
            .unwrap_or_default();
        for (i, c) in items.iter().zip(&board.cutouts) {
            match before.get(i) {
                None => added.push(i.clone()),
                Some(old) if *old != c => changed.push(i.clone()),
                Some(_) => {}
            }
        }
        for i in &was {
            if !items.contains(i) {
                removed.push(i.clone());
            }
        }
    }
    // Holes and keepouts the last envelope wrote, by item.
    let mut holes: BTreeMap<String, (Id, Hole)> = BTreeMap::new();
    let mut keeps: BTreeMap<String, (Id, Keepout)> = BTreeMap::new();
    let mut taken_holes = BTreeSet::new();
    let mut taken_keeps = BTreeSet::new();
    if let Some(b) = b {
        for (hid, h) in &b.holes {
            taken_holes.insert(hid.to_string());
            if let Ok(h) = &h.item
                && let Some(m) = &h.mcad
            {
                holes.insert(m.item.clone(), (hid.clone(), h.clone()));
            }
        }
        for (kid, k) in &b.keepouts {
            taken_keeps.insert(kid.to_string());
            if let Ok(k) = &k.item
                && let Some(m) = &k.mcad
            {
                keeps.insert(m.item.clone(), (kid.clone(), k.clone()));
            }
        }
    }
    for c in drilled {
        let h = Hole {
            at: c.at,
            drill_nm: c.diameter_nm,
            plated: false,
            pad_nm: None,
            net: None,
            unused: Default::default(),
            tented: false,
            mcad: Some(McadItem { item: c.id.clone() }),
        };
        match holes.remove(&c.id) {
            Some((hid, old)) => {
                if old != h {
                    w.put(route_path(id, HOLES, &hid), &h, HOLE_KIND);
                    changed.push(c.id.clone());
                }
            }
            None => {
                // The circle's own ID's tail (ryucad's edge name), so the
                // same envelope gives the same hole IDs on every board;
                // a generated one when that is no ID or taken.
                let tail = c.id.rsplit('/').next().unwrap_or_default();
                let asked = (Id::parse(tail, "hole").is_ok() && !taken_holes.contains(tail))
                    .then_some(tail);
                let hid = new_id(asked, "hole", |s| taken_holes.contains(s))?;
                taken_holes.insert(hid.to_string());
                w.put(route_path(id, HOLES, &hid), &h, HOLE_KIND);
                added.push(c.id.clone());
            }
        }
    }
    for k in &d.keepouts {
        let new = keepout(k);
        match keeps.remove(&k.id) {
            Some((kid, old)) => {
                if old != new {
                    w.put(route_path(id, KEEPOUTS, &kid), &new, KEEPOUT_KIND);
                    changed.push(k.id.clone());
                }
            }
            None => {
                let kid = new_id(None, "keepout", |s| taken_keeps.contains(s))?;
                taken_keeps.insert(kid.to_string());
                w.put(route_path(id, KEEPOUTS, &kid), &new, KEEPOUT_KIND);
                added.push(k.id.clone());
            }
        }
    }
    for (item, (hid, _)) in holes {
        w.delete(route_path(id, HOLES, &hid));
        removed.push(item);
    }
    for (item, (kid, _)) in keeps {
        w.delete(route_path(id, KEEPOUTS, &kid));
        removed.push(item);
    }
    Ok(Plan {
        writes: w,
        added,
        changed,
        removed,
    })
}

/// Below this a thickness difference is the quantity text's rounding, not
/// a board that differs (the explicit tolerance rule; #1380's was 13.8 µm).
pub const THICKNESS_FLOOR_NM: i64 = 1_000;

/// `envelope_thickness_differs` when board `id`'s stackup is more than
/// [`THICKNESS_FLOOR_NM`] off the plate's `envelope_nm`, with the
/// `board edit` that fits it (ryueda 20.A, #1380).
pub fn thickness_warning(
    presets: &super::preset::Presets,
    id: &Id,
    file: &Board,
    envelope_nm: i64,
) -> Option<Fault> {
    let stack = super::stackup::of(presets, file);
    let board_nm = stack.thickness();
    let difference = board_nm - envelope_nm;
    if difference.abs() <= THICKNESS_FLOOR_NM {
        return None;
    }
    let how = if difference < 0 { "floats" } else { "presses" };
    let mut w = Fault::warning(
        Code::EnvelopeThicknessDiffers,
        format!(
            "board {id}'s stackup is {} mm and the envelope's plate {} mm: in MCAD the PCBA {how} {} µm off where the plate sat",
            board_nm as f64 / 1e6,
            envelope_nm as f64 / 1e6,
            difference.abs() as f64 / 1e3
        ),
    )
    .with("board", id.to_string())
    .with("envelope_nm", envelope_nm)
    .with("board_nm", board_nm)
    .with("difference_nm", difference);
    if let Some(f) = super::stackup::fitted(&stack, envelope_nm) {
        let json = serde_json::to_string(&f).expect("a stackup serialises");
        w = w.with("fix", format!("ryueda board edit {id} --stackup '{json}'"));
    }
    Some(w)
}

/// `board envelope apply`: the envelope at `path` applied to `board` as
/// one change, or with `check` whether it already is
/// (`envelope_unapplied` with the items that would change).
pub fn apply(
    session: &mut Session,
    board: &str,
    path: &str,
    check: bool,
    expected: Option<&str>,
) -> Result<Value> {
    let (d, name, b3) = read(path)?;
    let (id, before) = start(session, board, expected)?;
    let p = session.project();
    let file = board_of(&p.boards[&id])?.clone();
    let plan = plan(p, &id, &file, &d, &name, &b3)?;
    let warnings: Vec<Value> = d
        .thickness_nm
        .and_then(|t| thickness_warning(&p.presets, &id, &file, t))
        .map(|w| vec![w.to_json()])
        .unwrap_or_default();
    if check {
        let mut differs: Vec<String> = plan
            .added
            .iter()
            .chain(&plan.changed)
            .chain(&plan.removed)
            .cloned()
            .collect();
        if file.mcad.as_ref().is_none_or(|m| m.blake3 != b3) && differs.is_empty() {
            differs.push("mcad".to_owned());
        }
        if differs.is_empty() {
            let mut ok = json!({"board": format!("board/{id}"), "applied": true});
            if !warnings.is_empty() {
                ok["warnings"] = json!(warnings);
            }
            return Ok(ok);
        }
        differs.truncate(16);
        let mut e = Error::new(
            Code::EnvelopeUnapplied,
            format!("board {id} isn't {name} applied: {}", differs.join(", ")),
        )
        .with("differs", differs);
        if !warnings.is_empty() {
            e = e.with("warnings", &warnings);
        }
        return Err(e);
    }
    let written = json!({"added": plan.added, "changed": plan.changed, "removed": plan.removed});
    if !plan.writes.0.is_empty() {
        commit(session, &format!("board {id} envelope"), plan.writes)?;
    }
    let mut v = answer(
        session,
        &id,
        json!({"envelope": name, "written": written}),
        before,
    );
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    Ok(v)
}

/// `board envelope detach`: the marks taken off, the shapes kept, so
/// ryueda's commands edit them again.
pub fn detach(session: &mut Session, board: &str, expected: Option<&str>) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    let p = session.project();
    let b = &p.boards[&id];
    let file = board_of(b)?.clone();
    let Some(m) = &file.mcad else {
        return Err(Error::new(
            Code::InvalidParam,
            format!("board {id} has no envelope to detach"),
        )
        .with("board", id.to_string()));
    };
    let envelope = m.envelope.clone();
    let mut w = Writes::default();
    w.put(
        board_path(&id),
        &Board {
            mcad: None,
            ..file.clone()
        },
        BOARD_KIND,
    );
    let mut n = 0;
    for (hid, h) in &b.holes {
        if let Ok(h) = &h.item
            && h.mcad.is_some()
        {
            w.put(
                route_path(&id, HOLES, hid),
                &Hole {
                    mcad: None,
                    ..h.clone()
                },
                HOLE_KIND,
            );
            n += 1;
        }
    }
    for (kid, k) in &b.keepouts {
        if let Ok(k) = &k.item
            && k.mcad.is_some()
        {
            w.put(
                route_path(&id, KEEPOUTS, kid),
                &Keepout {
                    mcad: None,
                    ..k.clone()
                },
                KEEPOUT_KIND,
            );
            n += 1;
        }
    }
    commit(session, &format!("board {id} envelope detach"), w)?;
    Ok(answer(
        session,
        &id,
        json!({"detached": envelope, "items": n}),
        before,
    ))
}

/// `mcad_owned`: `item` of board `id` is the envelope's.
pub fn owned(id: &Id, file: &Board, item: &str) -> Error {
    let envelope = file
        .mcad
        .as_ref()
        .map(|m| m.envelope.clone())
        .unwrap_or_default();
    Error::new(
        Code::McadOwned,
        format!(
            "board {id}'s {item} came from {envelope}: apply a new envelope, or `ryueda board envelope detach {id}` to edit it here"
        ),
    )
    .with("board", id.to_string())
    .with("envelope", envelope)
    .with("item", item)
}

#[cfg(test)]
mod tests;
