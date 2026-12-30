//! IPC-2581 boards imported (ryueda 11.E, design 1145): Allegro's, OrCAD
//! X's, Zuken's, or any writer's, read through `ryu_ipc2581::parse` into
//! the import model as a board-only design: every component a part of
//! the root with a generated symbol, its pins on the board's nets.

pub mod board;
pub mod copper;
pub mod footprint;

use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::import::board_only::{Part, add, empty_design};
use crate::import::model::{Board, Import, Key, Note, SourceKind, ViaInPadFrom};
use ryu_session::job::Job;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The file's own notes: lengths rounded, arcs whose ends miss their
/// circle, elements passed over.
pub(crate) fn file_notes(doc: &ryu_ipc2581::parse::Doc, source: &str) -> Vec<Note> {
    let mut out = Vec::new();
    if doc.rounded.0 > 0 {
        out.push(Note(
            Fault::warning(
                Code::ImportRounded,
                format!(
                    "{source}: {} lengths rounded to a whole nanometre, the largest by {} pm",
                    doc.rounded.0, doc.rounded.1
                ),
            )
            .with("source", source)
            .with("item", "lengths")
            .with("count", doc.rounded.0)
            .with("largest_pm", doc.rounded.1),
        ));
    }
    if doc.arcs.0 > 0 {
        out.push(
            Note::warning(
                Code::ImportRounded,
                source,
                "arcs",
                &format!(
                    "{} arcs end off their circle by more than a micrometre (the largest by {} nm): each runs on the circle through its start",
                    doc.arcs.0, doc.arcs.1
                ),
            )
            .with("count", doc.arcs.0),
        );
    }
    if !doc.unknown.is_empty() {
        let list: Vec<String> = doc
            .unknown
            .iter()
            .map(|(k, n)| format!("{k} ({n})"))
            .collect();
        out.push(Note(
            Fault::warning(
                Code::ImportIgnored,
                format!("{source}: ryueda has no place for {}", list.join(", ")),
            )
            .with("source", source)
            .with("item", "elements")
            .with("fields", &list),
        ));
    }
    out
}

/// A name with the step's prefix taken off (Zuken writes
/// `<design>:<name>` everywhere).
fn bare<'a>(s: &'a str, step: &str) -> &'a str {
    s.strip_prefix(step)
        .and_then(|r| r.strip_prefix(':'))
        .filter(|r| !r.is_empty())
        .unwrap_or(s)
}

/// An IPC-2581 file read and parsed: the document, the file's name (the
/// notes' source) and its stem.
pub fn load(path: &Path, job: &Job) -> Result<(ryu_ipc2581::parse::Doc, String, String)> {
    let source = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let meta = std::fs::metadata(path).map_err(|e| Error::io(path, &e))?;
    if meta.len() > ryu_ipc2581::parse::MAX_BYTES as u64 {
        return Err(Error::new(
            Code::ImportUnreadable,
            format!(
                "{source}: more than {} bytes",
                ryu_ipc2581::parse::MAX_BYTES
            ),
        )
        .with("stream", "")
        .with("reason", "too_large"));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, &e))?;
    let text = String::from_utf8_lossy(&bytes);
    let doc = ryu_ipc2581::parse::parse(&text).map_err(|e| {
        Error::new(Code::ImportUnreadable, format!("{source}: {e}"))
            .with("stream", "")
            .with("reason", e.reason)
    })?;
    job.check()?;
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok((doc, source, stem))
}

/// A plane layer that carries tracks is mixed, not a plane alone (#2393).
fn mixed_planes(b: &mut Board) {
    use crate::board::stackup::{Role, StackLayer};
    let Some(s) = &mut b.stackup else {
        return;
    };
    let n = s.copper();
    let tracked: BTreeSet<usize> = (b.tracks.values())
        .filter_map(|(_, t)| t.layer.index(n))
        .collect();
    let roles = s.layers.iter_mut().filter_map(|l| match l {
        StackLayer::Copper { role, .. } => Some(role),
        StackLayer::Dielectric { .. } => None,
    });
    for (l, role) in roles.enumerate() {
        if *role == Role::Plane && tracked.contains(&l) {
            *role = Role::Mixed;
        }
    }
}

/// The board of a parsed file whose placed components (`placed`) have
/// taken the occurrences `occ` (one each, in `placed`'s order; `None` for
/// one that took none): placements, copper on the nets those
/// occurrences' pads give, holes, pours, drawings, the preset's rules
/// said. The file names a pad's component by designator only, so where
/// two placed components share one its pads are the first's (`by_refdes`).
#[allow(clippy::too_many_arguments)]
pub fn build_board(
    doc: &ryu_ipc2581::parse::Doc,
    source: &str,
    stem: &str,
    layers: &board::Layers,
    (outline, cutouts): (
        crate::board::file::Contour,
        Vec<crate::board::file::Contour>,
    ),
    footprints: &BTreeMap<String, crate::import::model::LibFootprint>,
    placed: &[(
        &ryu_ipc2581::parse::step::Component,
        crate::board::file::Placement,
    )],
    occ: &[Option<Vec<Key>>],
    rails: &BTreeSet<String>,
    notes: &mut Vec<Note>,
) -> Board {
    let refs = copper::net_refs(doc, &by_refdes(placed, occ), rails);
    let copper_count = layers
        .stackup
        .as_ref()
        .map_or(layers.order.len(), crate::board::stackup::Stackup::copper);
    let mut b = Board {
        name: stem.to_owned(),
        outline,
        cutouts,
        stackup: layers.stackup.clone(),
        preset: crate::board::preset::base_for(copper_count),
        rules: Default::default(),
        class_rules: BTreeMap::new(),
        scoped: BTreeMap::new(),
        placements: BTreeMap::new(),
        tracks: BTreeMap::new(),
        vias: BTreeMap::new(),
        holes: BTreeMap::new(),
        pours: BTreeMap::new(),
        keepouts: BTreeMap::new(),
        drawings: BTreeMap::new(),
        in_pours: BTreeMap::new(),
        approximate: BTreeMap::new(),
        via_in_pad_from: None,
    };
    // The holes placed pins took.
    let mut pin_places = Vec::new();
    for ((c, pl), o) in placed.iter().zip(occ) {
        let Some(o) = o else {
            continue;
        };
        let fp = &footprints[&c.package].footprint;
        let place = ryu_board::geom::Place {
            at: ryu_board::geom::Point::new(pl.at[0], pl.at[1]),
            rot: ryu_board::geom::Mdeg::new(pl.rotation_mdeg),
            mirror: !pl.side.is_top(),
            scale: None,
        };
        for p in fp.pads.values().filter(|p| p.drill.is_some()) {
            let q = place.point(ryu_board::geom::Point::new(p.at[0], p.at[1]));
            pin_places.push(([q.x, q.y], c.refdes.clone()));
        }
        b.placements.insert(o.clone(), pl.clone());
    }
    let pin_holes = copper::pin_holes(doc, &pin_places);
    copper::tracks(doc, layers, &refs, &mut b, source, notes);
    copper::vias(doc, layers, &refs, &pin_holes, &mut b, source, notes);
    crate::import::model::offer_blind_vias(&mut b, source, notes);
    copper::shapes(doc, layers, &refs, &mut b, source, notes);
    mixed_planes(&mut b);
    // IPC-4761's filled and capped vias (ryueda 23.C, #1709, plan 1561
    // Decision 5): a board that caps any via is made with filled vias in
    // pads.
    let capped = doc.step.features.iter().any(|f| {
        f.sets
            .iter()
            .any(|s| s.holes.iter().any(|h| h.plating == "VIA_CAPPED"))
    });
    // Its fabricator fills and caps them, so its preset offers it.
    b.via_in_pad_from = Some(if capped {
        b.rules.via_in_pad = Some(crate::board::rules::ViaInPad::Filled);
        b.preset.via_in_pad = crate::board::preset::ViaInPadOffer::FilledCapped;
        ViaInPadFrom::Rule {
            source: source.to_owned(),
            said: "VIA_CAPPED vias".to_owned(),
        }
    } else {
        // Q2218 (option 0, the coxswain): waived, Allegro's files too.
        ViaInPadFrom::Unchecked {
            source: source.to_owned(),
            why: "an IPC-2581 file carries no via-in-pad rule".to_owned(),
        }
    });
    // Rules: IPC-2581 carries none ryueda reads; the preset's.
    notes.push(Note::warning(
        Code::ImportRuleDropped,
        source,
        "rules",
        &format!(
            "an IPC-2581 board carries no design rules ryueda reads: the {copper_count}-layer preset's"
        ),
    ));
    for s in doc.stackup.iter().filter(|s| s.impedance) {
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                source,
                &format!("impedance {}", s.layer),
                "an impedance spec on a stackup layer: ryueda's controlled impedance is set on its nets' classes",
            )
            .with("constraint", "impedance"),
        );
    }
    b
}

/// Each designator's occurrence: that of the first placed component of
/// it that took one (the file's pads name their component by designator).
pub fn by_refdes(
    placed: &[(
        &ryu_ipc2581::parse::step::Component,
        crate::board::file::Placement,
    )],
    occ: &[Option<Vec<Key>>],
) -> BTreeMap<String, Vec<Key>> {
    let mut out = BTreeMap::new();
    for ((c, _), o) in placed.iter().zip(occ) {
        if let Some(o) = o {
            out.entry(c.refdes.clone()).or_insert_with(|| o.clone());
        }
    }
    out
}

/// An IPC-2581 file into the import model, and the files read (the one).
pub fn read(path: &Path, job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    let (doc, source, stem) = load(path, job)?;
    let mut notes = file_notes(&doc, &source);
    let step = doc.step.name.as_str();
    let layers = board::layers(&doc, &source, &mut notes)?;
    let shape = board::outline(&doc, &source, &mut notes)?;
    let footprints = footprint::footprints(&doc, &layers, &source, &mut notes);
    let placed = board::placements(&doc, &layers, &footprints, &source, &mut notes);
    // Library keys: `<file> <package>`, as 11.D keys a board's footprints.
    let fkey = |pkg: &str| format!("{stem} {pkg}");
    let mut design = empty_design(&stem);
    let mut library = crate::import::model::Library::default();
    // Each pin's net, by component.
    let mut nets_of: BTreeMap<&str, BTreeMap<String, String>> = BTreeMap::new();
    let pin_nets = copper::pin_nets(&doc);
    for (net, pins) in &pin_nets {
        for (c, pin) in pins {
            nets_of
                .entry(c.as_str())
                .or_default()
                .insert(pin.clone(), bare(net, step).to_owned());
        }
    }
    let parts: Vec<Part> = placed
        .iter()
        .map(|(c, _)| {
            let fp = &footprints[&c.package].footprint;
            let numbers: BTreeSet<String> =
                fp.pads.values().filter_map(|p| p.number.clone()).collect();
            Part {
                uid: c.refdes.clone(),
                refdes: bare(&c.refdes, step).to_owned(),
                value: c.part.clone(),
                footprint: fkey(&c.package),
                footprint_name: c.package.clone(),
                numbers: numbers.into_iter().collect(),
                nets: nets_of
                    .get(c.refdes.as_str())
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(pin, _)| fp.pads.values().any(|p| p.number.as_ref() == Some(pin)))
                    .collect(),
            }
        })
        .collect();
    let occ_list = add(&parts, &mut design, &mut library, &source, &mut notes);
    let occ: Vec<Option<Vec<Key>>> = occ_list.into_iter().map(Some).collect();
    let b = build_board(
        &doc,
        &source,
        &stem,
        &layers,
        shape,
        &footprints,
        &placed,
        &occ,
        &design.rails,
        &mut notes,
    );
    let mut m = Import::new(SourceKind::Ipc2581);
    m.library = library;
    for (k, f) in footprints {
        m.library.footprints.insert(fkey(&k), f);
    }
    m.design = Some(design);
    m.boards.insert(Key::new("board", &source), b);
    m.notes = notes;
    Ok((m, vec![path.to_path_buf()]))
}
