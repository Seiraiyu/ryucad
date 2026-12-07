//! Capture designs imported through EDIF 2 0 0 (ryueda 11.E, design
//! 1145): written from the EDIF 2 0 0 grammar as publicly described and
//! the files Capture's cap2edif writes; no other reader was read.

pub mod design;
pub mod symbol;
pub mod tree;

use crate::error::{Code, Error, Result};
use crate::import::model::{Import, Key, Note, SourceKind};
use crate::kicad::sexpr::{Dialect, parse_with};
use ryu_session::job::Job;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The most bytes an EDIF file may hold.
pub const MAX_BYTES: u64 = 512 << 20;

/// An EDIF design into the import model, and the files read (the one).
/// A part's `PCB Footprint` that the import doesn't hold is kept as its
/// parameter and said (`import_footprint_missing`).
pub fn read(path: &Path, job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    let (mut m, footprints) = read_design(path, job)?;
    let source = file_name(path);
    missing_footprints(&mut m, &footprints, &source, &BTreeSet::new());
    Ok((m, vec![path.to_path_buf()]))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Each part's `PCB Footprint` name, by (block, component).
type FootprintNames = BTreeMap<(Key, Key), String>;

/// The design read: the model without footprints, and each part's
/// `PCB Footprint` name.
fn read_design(path: &Path, job: &Job) -> Result<(Import, FootprintNames)> {
    let source = file_name(path);
    let meta = std::fs::metadata(path).map_err(|e| Error::io(path, &e))?;
    if meta.len() > MAX_BYTES {
        return Err(Error::new(
            Code::ImportUnreadable,
            format!("{source}: more than {MAX_BYTES} bytes"),
        )
        .with("stream", "")
        .with("reason", "too_large"));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, &e))?;
    let text = String::from_utf8_lossy(&bytes);
    let edif = parse_with(&text, Dialect::Edif).map_err(|e| {
        let message = format!("{source}: {}", e.message);
        Error { message, ..e }
    })?;
    job.check()?;
    let cells = symbol::cells(&edif)?;
    let mut notes: Vec<Note> = Vec::new();
    let built = design::build(&edif, &cells, &source, &mut notes)?;
    let mut m = Import::new(SourceKind::Edif);
    m.library.symbols = built.symbols;
    m.library.components = built.components;
    m.design = built.design;
    m.notes = notes;
    Ok((m, built.footprints))
}

/// Parts whose footprint the import doesn't hold (none in `placed`, by
/// component key): their `PCB Footprint` kept as a parameter, said.
fn missing_footprints(
    m: &mut Import,
    names: &FootprintNames,
    source: &str,
    placed: &BTreeSet<Key>,
) {
    let Some(d) = m.design.as_mut() else { return };
    for ((block, comp), name) in names {
        if placed.contains(comp) {
            continue;
        }
        let Some(c) = d
            .blocks
            .get_mut(block)
            .and_then(|b| b.components.get_mut(comp))
        else {
            continue;
        };
        c.parameters.insert("PCB Footprint".into(), name.clone());
        m.notes.push(
            Note::warning(
                Code::ImportFootprintMissing,
                source,
                &c.refdes,
                &format!("its PCB Footprint {name:?} isn't in the import: give its board with --pcb, or place one"),
            )
            .with("footprint", name),
        );
    }
}

/// Every component of the design with its occurrence (the instance keys
/// from the root, then its own) and block, depth first.
fn occurrences(d: &crate::import::model::Design) -> Vec<(String, Vec<Key>, Key, Key)> {
    let mut out = Vec::new();
    let mut stack = vec![(d.root.clone(), Vec::new())];
    while let Some((bk, path)) = stack.pop() {
        let Some(b) = d.blocks.get(&bk) else { continue };
        if path.len() > 32 {
            continue;
        }
        for (ck, c) in &b.components {
            let mut p: Vec<Key> = path.clone();
            p.push(ck.clone());
            out.push((c.refdes.clone(), p, bk.clone(), ck.clone()));
        }
        for (ik, i) in b.instances.iter().rev() {
            let mut p: Vec<Key> = path.clone();
            p.push(ik.clone());
            stack.push((i.of.clone(), p));
        }
    }
    out
}

/// An EDIF design with its IPC-2581 board (`--pcb`): the board's
/// packages the parts' footprints, each board component the placement
/// of the part of its designator, the board's copper on the design's
/// nets through those parts' pads. A part with no board component, or a
/// component with no part, is `import_join_missing`; the latter becomes
/// a board-only part. The files read: both.
pub fn read_with_board(path: &Path, pcb: &Path, job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    use crate::ipc2581::{board, build_board, copper, file_notes, footprint, load};
    let (mut m, names) = read_design(path, job)?;
    let source = file_name(path);
    let (doc, bsource, bstem) = load(pcb, job)?;
    let mut notes = file_notes(&doc, &bsource);
    let layers = board::layers(&doc, &bsource, &mut notes)?;
    let shape = board::outline(&doc, &bsource, &mut notes)?;
    let fps = footprint::footprints(&doc, &layers, &bsource, &mut notes);
    let placed = board::placements(&doc, &layers, &fps, &bsource, &mut notes);
    let fkey = |pkg: &str| format!("{bstem} {pkg}");
    let mut design = m.design.take().expect("a design");
    let by_refdes: BTreeMap<String, (Vec<Key>, Key, Key)> = occurrences(&design)
        .into_iter()
        .map(|(r, p, b, c)| (r, (p, b, c)))
        .collect();
    let mut occ: BTreeMap<String, Vec<Key>> = BTreeMap::new();
    let mut joined: BTreeSet<Key> = BTreeSet::new();
    let mut board_only = Vec::new();
    let pin_nets = copper::pin_nets(&doc);
    for (c, _) in &placed {
        match by_refdes.get(&c.refdes) {
            Some((path, bk, ck)) => {
                occ.insert(c.refdes.clone(), path.clone());
                joined.insert(ck.clone());
                let key = fkey(&c.package);
                if let Some(comp) = design
                    .blocks
                    .get_mut(bk)
                    .and_then(|b| b.components.get_mut(ck))
                {
                    comp.footprint = Some(key.clone());
                    if let Some(spec) = m.library.components.get_mut(&comp.of)
                        && !spec.footprints.contains(&key)
                    {
                        spec.footprints.push(key);
                    }
                }
            }
            None => {
                notes.push(
                    Note::warning(
                        Code::ImportJoinMissing,
                        &bsource,
                        &c.refdes,
                        "a board component no part of the design is: a part of the board's own",
                    )
                    .with("side", "design"),
                );
                let fp = &fps[&c.package].footprint;
                board_only.push(crate::import::board_only::Part {
                    uid: c.refdes.clone(),
                    refdes: c.refdes.clone(),
                    value: c.part.clone(),
                    footprint: fkey(&c.package),
                    footprint_name: c.package.clone(),
                    numbers: fp
                        .pads
                        .values()
                        .filter_map(|p| p.number.clone())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect(),
                    nets: pin_nets
                        .iter()
                        .flat_map(|(n, pins)| {
                            pins.iter()
                                .filter(|(r, _)| *r == c.refdes)
                                .map(move |(_, p)| (p.clone(), n.clone()))
                        })
                        .filter(|(p, _)| fp.pads.values().any(|q| q.number.as_ref() == Some(p)))
                        .collect(),
                });
            }
        }
    }
    for (r, (_, _, ck)) in &by_refdes {
        if !joined.contains(ck) {
            notes.push(
                Note::warning(
                    Code::ImportJoinMissing,
                    &source,
                    r,
                    "a part of the design the board doesn't place",
                )
                .with("side", "board"),
            );
        }
    }
    let extra = crate::import::board_only::add(
        &board_only,
        &mut design,
        &mut m.library,
        &bsource,
        &mut notes,
    );
    for (p, o) in board_only.iter().zip(extra) {
        occ.insert(p.uid.clone(), o);
    }
    let b = build_board(
        &doc,
        &bsource,
        &bstem,
        &layers,
        shape,
        &fps,
        &placed,
        &occ,
        &design.rails,
        &mut notes,
    );
    for (k, f) in fps {
        m.library.footprints.insert(fkey(&k), f);
    }
    m.design = Some(design);
    m.boards.insert(Key::new("board", &bsource), b);
    missing_footprints(&mut m, &names, &source, &joined);
    m.notes.extend(notes);
    Ok((m, vec![path.to_path_buf(), pcb.to_path_buf()]))
}
