//! A KiCad board in the import model. Each footprint joins the component
//! of the symbol its path names and is placed where KiCad placed it; its
//! body, in library form, joins the library (one per distinct body, its
//! designator's and value's places apart, kept on the placement). A
//! footprint with no symbol is a part of the root block, a box symbol
//! generated for it (`board_only` ones are drawings and holes). Tracks,
//! arcs, vias and pours name their nets by a pad the net reaches, or a
//! rail; rule areas are keepouts; graphics on drawing layers are
//! drawings. Fills are never taken: ryueda fills.

use super::embedded::library_form;
use super::footprint::{self as kfp, field, one_layer, shape};
use super::hier::{Built, Files};
use super::libgroup::item_key;
use super::pcb::{Pcb, Point, Zone};
use super::project::ProjectFile;
use super::{Notes, dru, names, rules};
use crate::board::file::{
    Contour, CopperLayer, FieldPlace, Hole, Op, PartFields, Placement, PlacementSide, Track, Via,
};
use crate::board::keepout::Keepout;
use crate::board::pour::{Connect, Islands, Pour, ThermalRule};
use crate::board::rules::ViaRule;
use crate::conn::{refdes_ok, refdes_placeholder};
use crate::error::{Code, Error, Result};
use crate::footprint::{Footprint, Keep, Shape};
use crate::import::model::{
    self, Key, LibCompSpec, LibFootprint, Library, NetRef, Note, To, ViaInPadFrom,
};
use crate::symbol::{Fill, Graphic as SymGraphic, Pin, PinShape, PinType, Side, Symbol};
use ryu_board::geom::{Mdeg, Place};
use std::collections::{BTreeMap, BTreeSet};

/// What the mapping reads besides the board.
pub struct Ctx<'a> {
    pub source: &'a str,
    pub files: &'a Files,
    pub built: &'a Built,
    pub pf: Option<&'a ProjectFile>,
    pub dru: Option<&'a dru::Dru>,
}

/// A copper layer by KiCad's name.
pub fn copper(name: &str, n: usize) -> Option<CopperLayer> {
    match name {
        "F.Cu" => Some(CopperLayer::Top),
        "B.Cu" => Some(CopperLayer::Bottom),
        _ => {
            let k: u8 = name.strip_prefix("In")?.strip_suffix(".Cu")?.parse().ok()?;
            (usize::from(k) + 1 < n).then_some(CopperLayer::Inner(k))
        }
    }
}

pub(super) fn pts_contour(points: &[(Point, Option<Point>)]) -> Option<Contour> {
    let mut pts: Vec<(Point, Option<Point>)> = points.to_vec();
    if pts.len() < 3 {
        return None;
    }
    if pts.last().map(|x| x.0) == Some(pts[0].0) && pts.last().is_some_and(|x| x.1.is_none()) {
        pts.pop();
    }
    let start = pts[0].0;
    let n = pts.len();
    let edges = (1..=n)
        .map(|i| {
            let (to, mid) = (pts[i % n].0, if i < n { pts[i].1 } else { None });
            match mid {
                Some(mid) => Op::Arc { mid, to },
                None => Op::Line { to },
            }
        })
        .collect();
    Some(Contour { start, edges })
}

/// A box symbol with a pin per pad number, on its left a grid step apart.
pub(crate) fn generated_symbol(name: &str, numbers: &[String]) -> Symbol {
    let step = 2_540_000;
    let h = step * (numbers.len() as i64 + 1);
    let pins = numbers
        .iter()
        .enumerate()
        .map(|(i, n)| {
            (
                n.clone(),
                Pin {
                    name: n.clone(),
                    ty: PinType::Passive,
                    unit: None,
                    at: [-2 * step, h / 2 - step * (i as i64 + 1)],
                    side: Side::Left,
                    length_nm: step,
                    shape: PinShape::default(),
                    alternates: Vec::new(),
                },
            )
        })
        .collect();
    Symbol {
        name: name.to_owned(),
        units: 1,
        class: None,
        pins,
        graphics: [(
            crate::id::Id::parse("g1", "graphic").expect("an ID"),
            SymGraphic::Rect {
                start: [-step, h / 2],
                end: [step, -h / 2],
                fill: Fill::Body,
                unit: None,
            },
        )]
        .into(),
    }
}

/// The occurrence a footprint's path names: its instances' keys from the
/// root, then its component's; `None` when it names no symbol.
fn occurrence(
    path: &str,
    ctx: &Ctx,
    by_symbol: &BTreeMap<(String, String), Key>,
) -> Option<Vec<Key>> {
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let (last, sheets) = segs.split_last()?;
    let mut file = ctx.files.root.clone();
    let mut out = Vec::new();
    for seg in sheets {
        let sh = ctx
            .files
            .sheets
            .get(&file)?
            .sheets
            .iter()
            .find(|s| s.uuid == *seg)?;
        out.push(Key::new("instance", format!("{file}:{seg}")));
        file = sh.file.clone();
    }
    let ck = by_symbol.get(&(file.clone(), (*last).to_owned()))?.clone();
    // A part whose units are on several sheets lives in its home's file
    // (its lowest unit's); the footprint may name another unit's symbol,
    // under another sheet. Such files are placed once (11.A refuses
    // otherwise), so the home's one path is the occurrence.
    let home = ck.key.rsplit_once(':').map(|(f, _)| f.to_owned())?;
    if home != file {
        out = path_to(ctx, &home)?;
    }
    out.push(ck);
    Some(out)
}

/// The instances from the root to the one placement of `target` (the
/// first found, depth first by the sheets' order).
fn path_to(ctx: &Ctx, target: &str) -> Option<Vec<Key>> {
    fn walk(ctx: &Ctx, file: &str, target: &str, path: &mut Vec<Key>, depth: usize) -> bool {
        if file == target {
            return true;
        }
        if depth > 64 {
            return false;
        }
        let Some(s) = ctx.files.sheets.get(file) else {
            return false;
        };
        for sh in &s.sheets {
            path.push(Key::new("instance", format!("{file}:{}", sh.uuid)));
            if walk(ctx, &sh.file, target, path, depth + 1) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    walk(ctx, &ctx.files.root, target, &mut path, 0).then_some(path)
}

/// The edge a board text's lines align to (#2191): only one of several
/// lines has any to align. KiCad's `left` is where a line starts, a
/// `mirror`ed one too.
/// The outline KiCad keeps beside a text in a font of its own
/// (`render_cache`): its words, the angle it was drawn at, and its polygons
/// where they lie on the board.
struct Cached {
    text: String,
    mdeg: i64,
    polygons: Vec<Vec<[i64; 2]>>,
}

fn cached_outline(g: &super::sexpr::Sexpr, notes: &mut Notes) -> Result<Option<Cached>> {
    let Some(c) = g.child("render_cache") else {
        return Ok(None);
    };
    let Some(turned) = c.items().get(1) else {
        return Ok(None);
    };
    let turned = notes.deg(turned)?;
    let mut polygons = Vec::new();
    for p in c.children("polygon") {
        for pts in p.children("pts") {
            let ring = pts
                .children("xy")
                .map(|xy| super::pcb::point(xy, notes))
                .collect::<Result<Vec<_>>>()?;
            // An arc in one isn't read: the text is drawn as before.
            if ring.len() != pts.items().iter().filter(|x| x.head().is_some()).count() {
                return Ok(None);
            }
            polygons.push(ring);
        }
    }
    Ok(Some(Cached {
        text: super::footprint::drawn_text(c.arg(0, "the words")?).to_owned(),
        mdeg: turned,
        polygons,
    }))
}

/// `text` with the outline its file kept, brought into the text's own frame
/// (#2331): as it is, where the outline is of other words or can't be drawn.
fn with_outline(mut shape: Shape, layer: &str, cached: Option<Cached>) -> Shape {
    let (
        Some(c),
        Shape::Text {
            text,
            at,
            size_nm,
            thickness_nm,
            mirrored,
            justify,
            outline,
            ..
        },
    ) = (cached, &mut shape)
    else {
        return shape;
    };
    if c.text != *text {
        return shape;
    }
    let mirror = mirrored.unwrap_or(layer.ends_with(".bottom"));
    // A drawing's text is mirrored, then turned (`drawing::shape`): undone
    // in the other order.
    let back = Place {
        rot: Mdeg::new(if mirror { c.mdeg } else { -c.mdeg }),
        ..Place::IDENTITY
    };
    let own = |p: &[i64; 2]| {
        let q = back.point(ryu_board::geom::Point::new(p[0] - at[0], p[1] - at[1]));
        [if mirror { -q.x } else { q.x }, q.y]
    };
    let made = crate::footprint::Outline {
        text: text.clone(),
        size_nm: *size_nm,
        thickness_nm: *thickness_nm,
        justify: *justify,
        polygons: (c.polygons.iter())
            .map(|p| crate::board::outlined::unbridged(p))
            // One of fewer than three points fills nothing (a space's).
            .filter(|rings| rings[0].len() > 2)
            .map(|rings| (rings.iter().map(|r| r.iter().map(own).collect())).collect())
            .collect(),
    };
    if crate::board::outlined::fault(&made).is_none() {
        *outline = Some(Box::new(made));
    }
    shape
}

fn lines_justified(g: &super::sexpr::Sexpr) -> Option<crate::footprint::Justify> {
    use crate::footprint::Justify;
    if !super::footprint::drawn_text(g.arg(0, "the text").unwrap_or("")).contains('\n') {
        return None;
    }
    g.child("effects")
        .and_then(|e| e.child("justify"))?
        .items()
        .iter()
        .find_map(|w| match w.text()? {
            "left" => Some(Justify::Left),
            "right" => Some(Justify::Right),
            _ => None,
        })
}

fn field_place(f: &Option<crate::footprint::Field>) -> Option<FieldPlace> {
    f.as_ref().map(|f| FieldPlace {
        at: Some(f.at),
        rotation_mdeg: Some(f.rotation_mdeg),
        hidden: Some(f.hidden),
        size_nm: Some(f.size_nm),
        mirrored: f.mirrored,
    })
}

/// The board, mapped; the library and the design gain its footprints and
/// its parts with no symbol.
pub fn map(
    b: &Pcb,
    ctx: &Ctx,
    library: &mut Library,
    design: &mut model::Design,
    notes: &mut Vec<Note>,
) -> Result<model::Board> {
    let src = ctx.source;
    let mut kn = Notes::default();
    let stackup = rules::stackup(b, notes, src);
    let n = stackup.as_ref().map_or(
        b.copper.len().max(2),
        crate::board::stackup::Stackup::copper,
    );
    // Footprints' edge lines and arcs, placed: KiCad chains them with the
    // board's own, and those the outline takes leave the footprint.
    let mut edge_owners: Vec<(String, crate::id::Id)> = Vec::new();
    let mut extras: Vec<super::outline::Extra> = Vec::new();
    // The parts as the custom rules name them.
    let mut parts: Vec<super::onboard::Part> = Vec::new();
    for node in &b.footprints {
        let r = kfp::read_node(node, &mut Notes::default(), true)?;
        let (f, ob, rotation) = library_form(&r);
        let place = ryu_board::geom::Place {
            at: ryu_board::geom::Point::new(ob.at[0], ob.at[1]),
            rot: ryu_board::geom::Mdeg::new(rotation),
            mirror: ob.bottom,
            scale: None,
        };
        let pt = |p: Point| {
            let q = place.point(ryu_board::geom::Point::new(p[0], p[1]));
            [q.x, q.y]
        };
        if ctx.dru.is_some() {
            parts.push(super::onboard::Part::new(
                node,
                &ob.uuid,
                &ob.reference,
                &f,
                &pt,
            ));
        }
        for (gid, g) in &f.graphics {
            if g.layer != "edge" {
                continue;
            }
            let piece = match &g.shape {
                Shape::Line { start, end, .. } => {
                    super::outline::Piece::new(pt(*start), pt(*end), None)
                }
                Shape::Arc {
                    start, mid, end, ..
                } => super::outline::Piece::new(pt(*start), pt(*end), Some(pt(*mid))),
                _ => continue,
            };
            extras.push(super::outline::Extra {
                owner: edge_owners.len(),
                piece,
            });
            edge_owners.push((ob.uuid.clone(), gid.clone()));
        }
    }
    let (outline, cutouts, taken) = super::outline::outline_with(b, &extras, &mut kn)?;
    let mut in_outline: BTreeMap<String, BTreeSet<crate::id::Id>> = BTreeMap::new();
    for k in taken {
        let (uuid, gid) = &edge_owners[k];
        in_outline
            .entry(uuid.clone())
            .or_default()
            .insert(gid.clone());
    }
    // Symbols by their file and UUID.
    let mut by_symbol: BTreeMap<(String, String), Key> = BTreeMap::new();
    for (file, list) in &ctx.built.placed {
        for (ck, _, i) in list {
            let s = &ctx.files.sheets[file].symbols[*i];
            by_symbol.insert((file.clone(), s.uuid.clone()), ck.clone());
        }
    }
    let rail_names: BTreeSet<String> = design.rails.clone();
    let mut board = model::Board {
        name: src.trim_end_matches(".kicad_pcb").to_owned(),
        outline,
        cutouts,
        stackup: stackup.clone(),
        preset: crate::board::preset::base_for(2),
        rules: Default::default(),
        class_rules: BTreeMap::new(),
        scoped: BTreeMap::new(),
        severity: BTreeMap::new(),
        checks_off: Vec::new(),
        part_classes: BTreeMap::new(),
        match_groups: BTreeMap::new(),
        rooms: BTreeMap::new(),
        placements: BTreeMap::new(),
        tracks: BTreeMap::new(),
        vias: BTreeMap::new(),
        holes: BTreeMap::new(),
        pours: BTreeMap::new(),
        keepouts: BTreeMap::new(),
        drawings: BTreeMap::new(),
        in_pours: BTreeMap::new(),
        approximate: BTreeMap::new(),
        in_file: Default::default(),
        via_in_pad_from: None,
    };
    // Footprints: bodies by key, distinct ones apart.
    let mut bodies: BTreeMap<String, Vec<Footprint>> = BTreeMap::new();
    let mut net_pads: BTreeMap<String, BTreeSet<(Vec<Key>, String)>> = BTreeMap::new();
    // A plated mounting hole's KiCad net, by its hole's key (#1383).
    let mut hole_nets: BTreeMap<Key, String> = BTreeMap::new();
    let mut chosen: BTreeMap<Key, String> = BTreeMap::new();
    let mut generated: Vec<(String, Vec<Key>, kfp::OnBoard, Footprint)> = Vec::new();
    for node in &b.footprints {
        let r = kfp::read_node(node, &mut kn, true)?;
        let (mut f, ob, rotation) = library_form(&r);
        // Texts of no characters (KiCad keeps `fp_text user ""`): nothing
        // drawn, and no text ryueda holds.
        let empty: Vec<crate::id::Id> = f
            .graphics
            .iter()
            .filter(|(_, g)| matches!(&g.shape, Shape::Text { text, .. } if text.trim().is_empty()))
            .map(|(id, _)| id.clone())
            .collect();
        if !empty.is_empty() {
            f.graphics.retain(|id, _| !empty.contains(id));
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &ob.uuid,
                    &format!("{} text(s) of no characters", empty.len()),
                )
                .with("reason", "empty_text"),
            );
        }
        for pad in f.pads.values_mut() {
            if let crate::footprint::PadShape::Custom { primitives, .. } = &mut pad.shape {
                for pr in primitives {
                    if let Shape::Polygon { points, .. } = pr {
                        *points = tidy(points);
                    }
                }
            }
        }
        if let Some(gone) = in_outline.get(&ob.uuid) {
            f.graphics.retain(|id, _| !gone.contains(id));
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &ob.uuid,
                    "its edge cuts are part of the board's outline",
                )
                .with("reason", "edge_in_outline"),
            );
        }
        let attrs = &ob.attributes;
        if attrs.iter().any(|a| a == "board_only") {
            // Mounting holes and logos: holes for their pads' round
            // drills, nothing else (no part, no library footprint). A
            // plated pad whose copper is a centred ring on every layer
            // (lpddr4-test-board's mounting holes) is a plated hole with
            // that ring and its pad's net (#1383); any other pad copper of
            // it, and anything else, is noted.
            let place = ryu_board::geom::Place {
                at: ryu_board::geom::Point::new(ob.at[0], ob.at[1]),
                rot: ryu_board::geom::Mdeg::new(rotation),
                mirror: ob.bottom,
                scale: None,
            };
            for (id, p) in &f.pads {
                let (round, centred) = match &p.drill {
                    Some(crate::footprint::Drill::Round {
                        diameter_nm,
                        offset,
                    }) => (Some(*diameter_nm), *offset == [0, 0]),
                    _ => (None, false),
                };
                let copper = !crate::board::pad::drilled_away(p)
                    && crate::board::pad::copper_sides(p) != (false, false, false);
                let ring = (p.kind == crate::footprint::PadKind::Through
                    && centred
                    && matches!(p.shape, crate::footprint::PadShape::Circle)
                    && p.size[0] == p.size[1]
                    && round.is_some_and(|d| p.size[0] > d))
                .then_some(p.size[0]);
                if let Some(d) = round {
                    let at = place.point(ryu_board::geom::Point::new(p.at[0], p.at[1]));
                    let key = Key::new("hole", format!("{}:{id}", ob.uuid));
                    if ring.is_some()
                        && let Some((_, net)) =
                            ob.pad_nets.iter().find(|(pid, _)| *pid == id.to_string())
                        && let Some(name) = b.net_name(net)
                    {
                        hole_nets.insert(key.clone(), name);
                    }
                    board.holes.insert(
                        key,
                        (
                            None,
                            Hole {
                                mcad: None,
                                at: [at.x, at.y],
                                drill_nm: d,
                                plated: ring.is_some(),
                                tented: false,
                                pad_nm: ring,
                                net: None,
                                // KiCad's remove_unused_layers on the pad
                                // (#1382), its ring's like a via's.
                                unused: if ring.is_some() {
                                    p.unused
                                } else {
                                    Default::default()
                                },
                            },
                        ),
                    );
                }
                if round.is_none() || copper && ring.is_none() {
                    let what = if round.is_none() {
                        "a pad of a board-only footprint with no round hole: left out"
                    } else {
                        "a board-only footprint's pad copper, not a round ring on every layer: its hole is kept, its copper left out"
                    };
                    notes.push(
                        Note::warning(
                            Code::ImportDropped,
                            src,
                            &format!("{}:{}", ob.uuid, p.number.as_deref().unwrap_or("")),
                            what,
                        )
                        .with("reason", "board_only_pad"),
                    );
                }
            }
            continue;
        }
        let fp_name = node.arg(0, "the footprint's name").unwrap_or("").to_owned();
        let base = item_key(&fp_name);
        // The footprint's own fields, and what this part shows: KiCad
        // draws footprint text readable (the designer's Gerbers show
        // GB-CART256K-A's C4 upright, ryueda 11.F) and by its anchor
        // (#2398), so a part says where its designator goes when that
        // isn't where the footprint has it.
        let fields = std::mem::take(&mut f.fields);
        let list = bodies.entry(base.clone()).or_default();
        let idx = match list.iter().position(|x| {
            let mut y = x.clone();
            y.fields = Default::default();
            y == f
        }) {
            Some(i) => i,
            None => {
                let mut g = f.clone();
                g.fields = fields.clone();
                list.push(g);
                list.len() - 1
            }
        };
        let key = if idx == 0 {
            base.clone()
        } else {
            format!("{base} {}", idx + 1)
        };
        let held = &list[idx].fields;
        let mut pf = PartFields::default();
        if held.reference != ob.shown.reference {
            pf.reference = field_place(&ob.shown.reference);
        }
        if held.value != ob.shown.value {
            pf.value = field_place(&ob.shown.value);
        }
        let occ = ob
            .path
            .as_deref()
            .and_then(|p| occurrence(p, ctx, &by_symbol));
        let occ = match occ {
            Some(o) => o,
            None => {
                generated.push((key.clone(), Vec::new(), ob.clone(), f.clone()));
                let ck = Key::new("component", format!("board:{}", ob.uuid));
                vec![ck]
            }
        };
        for (id, net) in &ob.pad_nets {
            if let (Some(name), Some(num)) = (
                b.net_name(net),
                f.pads
                    .get(&crate::id::Id::parse(id, "pad").expect("pad IDs"))
                    .and_then(|p| p.number.clone()),
            ) {
                net_pads.entry(name).or_default().insert((occ.clone(), num));
            }
        }
        let ck = occ.last().expect("a component").clone();
        match chosen.get(&ck) {
            Some(k) if *k != key => notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &ob.reference,
                    &format!("placed twice with different footprints ({k}, {key}): the first is its library component's"),
                )
                .with("reason", "footprint_per_occurrence"),
            ),
            _ => {
                chosen.insert(ck, key.clone());
            }
        }
        board.placements.insert(
            occ,
            Placement {
                at: ob.at,
                rotation_mdeg: rotation,
                side: if ob.bottom {
                    PlacementSide::Bottom
                } else {
                    PlacementSide::Top
                },
                fields: pf,
                ..Placement::default()
            },
        );
    }
    for (base, list) in &bodies {
        for (i, f) in list.iter().enumerate() {
            let key = if i == 0 {
                base.clone()
            } else {
                format!("{base} {}", i + 1)
            };
            if i > 0 {
                notes.push(
                    Note::warning(
                        Code::ImportSymbolDiffers,
                        src,
                        base,
                        "placed with different bodies: each is a footprint of its own",
                    )
                    .with("id", &key),
                );
            }
            library.footprints.insert(
                key,
                LibFootprint {
                    footprint: f.clone(),
                    models: Vec::new(),
                },
            );
        }
    }
    // Each placed component's library component lists its footprint.
    for block in design.blocks.values_mut() {
        for (ck, c) in block.components.iter_mut() {
            let Some(fk) = chosen.get(ck) else { continue };
            if let Some(spec) = library.components.get_mut(&c.of) {
                spec.footprints
                    .retain(|f| library.footprints.contains_key(f));
                if !spec.footprints.contains(fk) {
                    spec.footprints.push(fk.clone());
                }
                if spec.footprints.first() != Some(fk) {
                    c.footprint = Some(fk.clone());
                }
            }
        }
    }
    // Parts with no symbol: a generated symbol and component each, in the
    // root block, their pins on the board's nets.
    let root = design.root.clone();
    for (fk, _, ob, f) in &generated {
        let mut numbers: Vec<String> = f.pads.values().filter_map(|p| p.number.clone()).collect();
        numbers.sort_by(|a, b| {
            names::by_designator(&(String::new(), a.clone()), &(String::new(), b.clone()))
        });
        numbers.dedup();
        let sk = format!("{fk} generated");
        library
            .symbols
            .entry(sk.clone())
            .or_insert_with(|| generated_symbol(&sk, &numbers));
        let mut fields = super::import::component(
            &[
                ("Reference".into(), ob.reference.clone()),
                ("Value".into(), ob.value.clone()),
            ],
            crate::libcomp::LibRef::local(crate::id::Id::parse("x", "x").expect("an ID")),
            Vec::new(),
        );
        fields
            .parameters
            .insert("generated".into(), "kicad-board".into());
        library.components.entry(sk.clone()).or_insert(LibCompSpec {
            symbol: sk.clone(),
            footprints: vec![fk.clone()],
            fields,
        });
        let block = design.blocks.get_mut(&root).expect("the root");
        let mut pins = BTreeMap::new();
        for (id, net) in &ob.pad_nets {
            let Some(name) = b.net_name(net) else {
                continue;
            };
            let Some(num) = f
                .pads
                .get(&crate::id::Id::parse(id, "pad").expect("pad IDs"))
                .and_then(|p| p.number.clone())
            else {
                continue;
            };
            let to = if rail_names.contains(&name) {
                To::Rail(name)
            } else if let Some((k, _)) = block.nets.iter().find(|(_, n)| n.name == name) {
                To::Net(k.clone())
            } else {
                let k = Key::new("net", format!("/:board:{name}"));
                block.nets.entry(k.clone()).or_insert(model::Net {
                    name: names::sanitize(&name),
                    ..Default::default()
                });
                To::Net(k)
            };
            pins.insert(num, to);
        }
        let refdes = if refdes_ok(&ob.reference) || refdes_placeholder(&ob.reference) {
            ob.reference.clone()
        } else {
            "U?".into()
        };
        block.components.insert(
            Key::new("component", format!("board:{}", ob.uuid)),
            model::Component {
                of: sk.clone(),
                refdes,
                footprint: None,
                value: None,
                parameters: BTreeMap::new(),
                tags: BTreeSet::new(),
                pins,
            },
        );
        notes.push(
            Note::warning(
                Code::ImportDropped,
                src,
                &ob.reference,
                "a footprint with no symbol: a part of the root block with a generated symbol",
            )
            .with("reason", "generated_symbol"),
        );
    }
    let mut names_in = Vec::new();
    if let Some(block) = design.blocks.get_mut(&root) {
        names::unique(src, block, &mut names_in);
    }
    notes.extend(names_in);
    // Nets by a pad they reach, or a rail.
    let net_ref = |name: &str| -> Option<NetRef> {
        if let Some((occ, pad)) = net_pads.get(name).and_then(|s| s.iter().next()) {
            return Some(NetRef::Pad(occ.clone(), pad.clone()));
        }
        rail_names
            .contains(name)
            .then(|| NetRef::Rail(name.to_owned()))
    };
    // Plated mounting holes on a net a pad or rail is on (#1383); one on
    // any other net keeps its ring, of no net, and says so.
    for (k, name) in &hole_nets {
        let r = net_ref(name);
        if r.is_none() {
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &k.key,
                    &format!(
                        "a plated hole on {name}, which no pad or rail is on: its net left out"
                    ),
                )
                .with("reason", "no_net"),
            );
        }
        if let Some(h) = board.holes.get_mut(k) {
            h.0 = r;
        }
    }
    // Each kept track's net, width and UUID, for the rule sets' widths.
    let mut drawn: Vec<Drawn> = Vec::new();
    for s in &b.segments {
        let Some(layer) = copper(&s.layer, n) else {
            return Err(Error::new(
                Code::KicadUnreadable,
                format!(
                    "{src}: a track on {}, which the board's stackup lacks",
                    s.layer
                ),
            ));
        };
        let Some(name) = b.net_name(&s.net) else {
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &s.uuid,
                    "copper of no net: a track names one",
                )
                .with("reason", "no_net"),
            );
            continue;
        };
        let Some(r) = net_ref(&name) else {
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &s.uuid,
                    &format!("a track on {name}, which no pad or rail is on"),
                )
                .with("reason", "no_net"),
            );
            continue;
        };
        let t = match s.mid {
            Some(mid) => Track {
                net: String::new(),
                layer,
                width_nm: s.width,
                points: Vec::new(),
                path: Some(Contour {
                    start: s.start,
                    edges: vec![Op::Arc { mid, to: s.end }],
                }),
                locked: false,
            },
            None => Track::straight(String::new(), layer, s.width, vec![s.start, s.end]),
        };
        drawn.push(Drawn {
            net: name.clone(),
            layer: layer.short(),
            width: s.width,
            uuid: s.uuid.clone(),
            track: t.clone(),
        });
        board
            .tracks
            .insert(Key::new("track", s.uuid.clone()), (r, t));
    }
    for v in &b.vias {
        // KiCad's net 0 (#2052): a uniform through via is a plated hole of
        // no net, its ring under the mask where the via's was.
        if b.net_name(&v.net).is_none()
            && v.kind.is_none()
            && v.layers.0 == "F.Cu"
            && v.layers.1 == "B.Cu"
            && v.stack.iter().all(|(_, d)| *d == v.size)
            && let tented = [0, 1].map(|i| v.tented[i].or(b.via_tented[i]).unwrap_or(true))
            && let Some((h, lost)) =
                crate::import::model::netless_via(v.at, v.drill, v.size, v.unused, tented)
        {
            if let Some((field, why)) = lost {
                notes.push(
                    Note::warning(Code::ImportIgnored, src, &v.uuid, why).with("fields", [field]),
                );
            }
            board
                .holes
                .insert(Key::new("hole", v.uuid.clone()), (None, h));
            continue;
        }
        let Some(r) = b.net_name(&v.net).and_then(|nm| net_ref(&nm)) else {
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &v.uuid,
                    "a via on no net a pad or rail is on",
                )
                .with("reason", "no_net"),
            );
            continue;
        };
        let from = copper(&v.layers.0, n).filter(|l| *l != CopperLayer::Top);
        let to = copper(&v.layers.1, n).filter(|l| *l != CopperLayer::Bottom);
        if from.is_none() && v.layers.0 != "F.Cu" || to.is_none() && v.layers.1 != "B.Cu" {
            return Err(Error::new(
                Code::KicadUnreadable,
                format!(
                    "{src}: a via spanning {}-{}, which the board's stackup lacks",
                    v.layers.0, v.layers.1
                ),
            ));
        }
        let mut via = Via {
            backdrill: None,
            layers: Default::default(),
            unused: v.unused,
            net: String::new(),
            at: v.at,
            drill_nm: v.drill,
            diameter_nm: v.size,
            from,
            to,
            locked: false,
        };
        // Its padstack (ryueda 22.B): `Inner` is every inner layer of its
        // span; a diameter only where it differs from its own.
        if let Some((lo, hi)) = via.span(n) {
            for (name, d) in &v.stack {
                let ls: Vec<CopperLayer> = match name.as_str() {
                    "Inner" => (1..n - 1).map(|k| CopperLayer::at(k, n)).collect(),
                    other => match copper(other, n) {
                        Some(l) => vec![l],
                        None => {
                            notes.push(
                                Note::warning(
                                    Code::ImportIgnored,
                                    src,
                                    &v.uuid,
                                    &format!("a via's padstack names {other}, which the board's stackup lacks"),
                                )
                                .with("fields", ["via.padstack.layer"]),
                            );
                            continue;
                        }
                    },
                };
                for l in ls {
                    let i = l.index(n).unwrap_or(usize::MAX);
                    if lo <= i && i <= hi && *d != via.diameter_nm {
                        via.layers.insert(l, *d);
                    }
                }
            }
        }
        board.vias.insert(Key::new("via", v.uuid.clone()), (r, via));
    }
    let mut written = rules::Written::default();
    for z in &b.zones {
        zone(z, n, src, &net_ref, b, &mut board, &mut written, notes);
    }
    // Drawings: graphics on drawing layers and on copper, where one is
    // copper of no net (ryueda 25.B).
    for (layer, g) in &b.graphics {
        if layer == "Edge.Cuts" {
            continue;
        }
        let head = g.head().unwrap_or("");
        let on_copper = layer.ends_with(".Cu");
        let item = g
            .child("uuid")
            .and_then(|u| u.arg(0, "").ok())
            .filter(|u| !u.is_empty())
            .unwrap_or(head);
        // Copper left out is always said.
        let left = |why: &str| {
            Note::warning(Code::ImportDropped, src, item, why).with("reason", "copper_graphic")
        };
        let knocked_out = g
            .child("layer")
            .is_some_and(|l| l.items().iter().any(|x| x.text() == Some("knockout")));
        if on_copper && knocked_out {
            notes.push(left(
                "a knocked-out copper text, whose copper is what lies around its characters",
            ));
            continue;
        }
        let on = copper(layer, n).filter(|l| l.index(n).is_some());
        if on_copper && on.is_none() {
            notes.push(left(&format!(
                "copper drawn on {layer}, which isn't one of the board's copper layers"
            )));
            continue;
        }
        let empty = head == "gr_text" && g.arg(0, "the text").unwrap_or("").trim().is_empty();
        if empty {
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    g.child("uuid")
                        .and_then(|u| u.arg(0, "").ok())
                        .unwrap_or("gr_text"),
                    "a text of no characters",
                )
                .with("reason", "empty_text"),
            );
            continue;
        }
        let cached = cached_outline(g, &mut kn)?;
        let drawn = if head == "gr_text" {
            field(g, &mut kn)?.map(|fl| crate::footprint::Graphic {
                layer: fl.layer.clone(),
                shape: Shape::Text {
                    text: super::footprint::drawn_text(g.arg(0, "the text").unwrap_or(""))
                        .to_owned(),
                    at: super::anchor::Hang::read(g).centre(
                        g.arg(0, "the text").unwrap_or(""),
                        fl.at,
                        fl.rotation_mdeg,
                        fl.size_nm,
                        fl.thickness_nm,
                    ),
                    rotation_mdeg: fl.rotation_mdeg,
                    size_nm: fl.size_nm,
                    thickness_nm: fl.thickness_nm,
                    hidden: fl.hidden,
                    // Written only where it isn't its layer's way: back
                    // silk reads mirrored, the rest doesn't (#1814).
                    mirrored: {
                        let m = super::footprint::mirror_word(g);
                        (m != fl.layer.ends_with(".bottom")).then_some(m)
                    },
                    justify: lines_justified(g),
                    outline: None,
                },
            })
        } else {
            match (shape(g, &head[3..], &mut kn)?, one_layer(g, &mut kn)?) {
                (Some(s), Some(l)) => Some(crate::footprint::Graphic {
                    layer: l.to_owned(),
                    shape: s,
                }),
                _ => None,
            }
        };
        // Drawn in a font of its own: as its file drew it (#2331).
        let drawn = drawn.map(|mut d| {
            d.shape = with_outline(d.shape, &d.layer, cached);
            d
        });
        let drawn = match (drawn, on) {
            // `In2.Cu` alone reads as a footprint's `copper.inner`.
            (Some(d), Some(l)) => Some(crate::footprint::Graphic {
                layer: l.name(),
                ..d
            }),
            (d, _) => d,
        };
        if on_copper {
            let why = match &drawn {
                None => Some("a shape ryueda doesn't draw"),
                Some(d) => crate::footprint::undrawable(&d.shape),
            };
            if let Some(why) = why {
                notes.push(left(&format!("copper drawn as {head}: {why}")));
                continue;
            }
            if let Some(net) = b.net_name(&super::pcb::net_of(g)) {
                notes.push(
                    Note::warning(
                        Code::ImportIgnored,
                        src,
                        item,
                        &format!("copper drawn as {head} on net {net} is of no net in ryueda: it joins that net where it touches it"),
                    )
                    .with("fields", ["graphic.net"])
                    .with("net", net),
                );
            }
        }
        match drawn {
            Some(d) if crate::board::drawing::layer_ok(&d.layer) => {
                let k = Key::new(
                    "drawing",
                    format!(
                        "{}:{}",
                        head,
                        g.child("uuid")
                            .and_then(|u| u.arg(0, "").ok())
                            .unwrap_or("")
                    ),
                );
                let k = if board.drawings.contains_key(&k) {
                    Key::new("drawing", format!("{}:{}", k.key, board.drawings.len()))
                } else {
                    k
                };
                board.drawings.insert(k, d);
            }
            _ => {}
        }
    }
    for (what, count) in &b.dropped {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                src,
                what,
                &format!("{count} left out: ryueda's boards don't hold them"),
            )
            .with("reason", "not_held"),
        );
    }
    // Rules and the preset.
    let (mut defaults, mut classes) = rules::rules(ctx.pf);
    let mut custom = dru::Applied::default();
    if let Some(d) = ctx.dru {
        let on = super::onboard::OnBoard {
            pcb: b,
            n,
            classes: classes
                .keys()
                .chain(design.classes.keys())
                .cloned()
                .collect(),
            nets: b
                .nets
                .values()
                .chain(net_pads.keys())
                .filter_map(|name| Some((name.clone(), net_ref(name)?)))
                .collect(),
            parts,
            least: rules::least_hole(ctx.pf),
        };
        custom = dru::apply(d, &on, notes);
        defaults = dru::over(&defaults, &custom.defaults);
        for r in classes.values_mut() {
            under_rules(r, &custom);
        }
        for (c, r) in &custom.classes {
            let merged = dru::over(classes.get(c).unwrap_or(&Default::default()), r);
            classes.insert(c.clone(), merged);
            design.classes.entry(c.clone()).or_default();
        }
        let (rooms, over) = on.rooms(&custom.scoped);
        if !over.is_empty() {
            notes.push(
                Note::warning(
                    Code::ImportRuleDropped,
                    &d.source,
                    "rooms",
                    &format!(
                        "rules inside the courtyards of {} apply to rooms drawn where those stand: a room doesn't move with its part",
                        over.join(", ")
                    ),
                )
                .with("parts", over)
                .with("constraint", "room")
                .with("reason", "courtyard_room"),
            );
        }
        board.rooms = rooms;
        by_query(&custom, d, &on, design, &drawn, ctx.pf, &mut board, notes);
    }
    // The project's own least sizes, where no custom rule stands over them
    // (#2506).
    let base = rules::base(b, stackup.as_ref());
    rules::own_leasts(ctx.pf, &base, &mut custom);
    own_widths(
        ctx.pf,
        &base,
        &custom,
        &mut defaults,
        &mut classes,
        src,
        notes,
    );
    // Via protection (ryueda 23.C, #1709, plan 1561 Decision 4, Q2219):
    // the setup's, or every via's own, filling and capping lets filled
    // vias into pads; a `.kicad_dru` rule about vias in pads wins.
    let every = !b.vias.is_empty()
        && b.vias
            .iter()
            .all(|v| v.protected.unwrap_or(b.via_protected));
    if defaults.via_in_pad.is_none() && (b.via_protected || every) {
        defaults.via_in_pad = Some(crate::board::rules::ViaInPad::Filled);
    }
    grown_vias(&custom, &mut defaults, &mut classes, src, notes);
    own_vias(
        &custom,
        ctx.dru,
        &mut classes,
        &mut board.scoped,
        src,
        notes,
    );
    // A custom rule's least is what KiCad's DRC asks, over the project's.
    let floor = |class: Option<&str>| {
        class
            .and_then(|c| custom.class_track_min.get(c).copied())
            .or(custom.track_min)
            .or_else(|| rules::min_track_width(ctx.pf))
            .unwrap_or(0)
    };
    pair_widths(
        design,
        &drawn,
        floor,
        &mut defaults,
        &mut classes,
        src,
        notes,
    );
    narrower_tracks(
        design,
        &drawn,
        floor,
        &mut defaults,
        &mut classes,
        src,
        notes,
    );
    drawn_gaps(
        design,
        &drawn,
        &custom.wished_gaps,
        &mut classes,
        ctx.dru.map_or(src, |d| &d.source),
        notes,
    );
    // The preset's largest drill holds every drill written: holes, and
    // every footprint pad's.
    written
        .drills
        .extend(board.holes.values().map(|(_, h)| h.drill_nm));
    for lf in library.footprints.values() {
        for p in lf.footprint.pads.values() {
            match &p.drill {
                Some(crate::footprint::Drill::Round { diameter_nm, .. }) => {
                    written.drills.push(*diameter_nm);
                }
                Some(crate::footprint::Drill::Slot { size, .. }) => {
                    written.drills.push(size[0].max(size[1]));
                }
                None => {}
            }
        }
    }
    written.of_rules(&defaults);
    for r in classes.values() {
        written.of_rules(r);
    }
    let spacing = !ctx.dru.is_some_and(|d| d.asks("hole_to_hole"));
    let mut preset = rules::preset(b, ctx.pf, stackup.as_ref(), &written, spacing);
    // KiCad's custom rules for the whole board stand over its project's
    // least sizes, looser or stricter.
    if let Some(h) = &custom.hole_min {
        preset.drill_min_nm = h.nm;
        preset.npth_drill_min_nm = preset.npth_drill_min_nm.max(h.nm);
    }
    if let Some(v) = &custom.via_min {
        preset.via_diameter_min_nm = v.nm;
    }
    if let Some(r) = &custom.ring_min {
        preset.annular_ring_min_nm = r.nm;
        preset.via_annular_ring_min_nm = r.nm;
    }
    // Microvias have a least drill of their own and no least diameter,
    // where ryueda's preset has one of each for every via.
    let micro = b.vias.iter().filter(|v| v.kind.as_deref() == Some("micro"));
    if let Some(size) = micro.map(|v| v.size).min() {
        if custom.hole_min.as_ref().is_some_and(|h| h.project) {
            let own = rules::min_microvia_drill(ctx.pf).unwrap_or(0);
            preset.drill_min_nm = preset.drill_min_nm.min(own.max(base.drill_min_nm));
        }
        if custom.via_min.as_ref().is_some_and(|v| v.project) {
            preset.via_diameter_min_nm = preset
                .via_diameter_min_nm
                .min(size.max(base.via_diameter_min_nm));
        }
        if custom.hole_min.as_ref().is_none_or(|h| h.project)
            && let Some(nm) = rules::min_microvia_drill(ctx.pf).filter(|m| *m > preset.drill_min_nm)
        {
            custom.microvia_min = Some(dru::Least {
                nm,
                rule: "min_microvia_drill".into(),
                project: true,
            });
        }
    }
    // Filled and capped vias (ryueda 23.C): the board's fabricator fills
    // them, so its preset offers it, as `filled` needs.
    if defaults.via_in_pad == Some(crate::board::rules::ViaInPad::Filled) {
        preset.via_in_pad = crate::board::preset::ViaInPadOffer::FilledCapped;
    }
    // Where the via-in-pad rule came from (ryueda 23.C, #1709); none
    // said is KiCad's own default, which never judges a via in a pad of
    // its net (Q2217, option 0, the coxswain).
    board.via_in_pad_from = Some(
        match (custom.via_in_pad_rule.clone(), defaults.via_in_pad) {
            (Some(rule), _) => ViaInPadFrom::Rule {
                source: src.to_owned(),
                said: format!(".kicad_dru rule {rule}"),
            },
            (None, Some(_)) => ViaInPadFrom::Rule {
                source: src.to_owned(),
                said: "the vias' filling and capping".to_owned(),
            },
            (None, None) => ViaInPadFrom::Unchecked {
                source: src.to_owned(),
                why: "KiCad doesn't check via-in-pad without a custom rule".to_owned(),
            },
        },
    );
    board.preset = preset;
    board.rules = defaults;
    board.class_rules = classes;
    crate::import::floors::fit(&mut board);
    kept_under(&custom, &board.preset, ctx.dru, src, notes);
    notes.extend(kn.faults(src).into_iter().map(Note));
    Ok(board)
}

/// A custom pad's primitive polygon as KiCad writes them, tidied: a last
/// point repeating the first, points repeated in a row, and points where
/// the outline turns straight back on its own line (a spike of no area)
/// are left out. KiCad draws them the same; ryueda's pads judge such
/// touching edges a crossing (osm-l-bmc-som's QFN pads).
pub(crate) fn tidy(points: &[Point]) -> Vec<Point> {
    let mut p: Vec<Point> = points.to_vec();
    loop {
        let n = p.len();
        if n < 3 {
            return p;
        }
        // A point equal to the next (cyclically).
        if let Some(i) = (0..n).find(|&i| p[i] == p[(i + 1) % n]) {
            p.remove(i);
            continue;
        }
        // A point between two neighbours on its line, the outline turning
        // back there (not running on through it).
        let spike = (0..n).find(|&i| {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let cross = i128::from(b[0] - a[0]) * i128::from(c[1] - a[1])
                - i128::from(b[1] - a[1]) * i128::from(c[0] - a[0]);
            let dot = i128::from(b[0] - a[0]) * i128::from(c[0] - b[0])
                + i128::from(b[1] - a[1]) * i128::from(c[1] - b[1]);
            cross == 0 && dot < 0
        });
        match spike {
            Some(i) => {
                p.remove(i);
            }
            None => return p,
        }
    }
}

/// A class of the project under KiCad's custom rules for the whole board:
/// each stands over the class's own value. A least width leaves a wider
/// class its own, which only its router takes.
fn under_rules(class: &mut crate::board::rules::RuleSet, custom: &dru::Applied) {
    let all = &custom.defaults;
    if all.clearance_nm.is_some() {
        class.clearance_nm = None;
    }
    let gives = |kind: &str, own: Option<i64>, rule: Option<i64>| {
        rule.is_some_and(|r| custom.wished.contains(kind) || own.is_some_and(|o| o < r))
    };
    if gives("track_width", class.track_width_nm, all.track_width_nm) {
        class.track_width_nm = None;
    }
    let gap = |p: Option<crate::board::rules::PairRule>| p.and_then(|p| p.gap_nm);
    if gives("diff_pair_gap", gap(class.pair), gap(all.pair))
        && let Some(p) = &mut class.pair
    {
        p.gap_nm = None;
    }
    if custom.wished.contains("via_diameter") {
        class.via = None;
    }
}

/// The project's own least track width, a pair's too, and its least
/// clearance between a pair's two tracks, under every rule set that asks less: where a custom
/// rule asks its own, KiCad's DRC doesn't take the project's (#2506).
fn own_widths(
    pf: Option<&super::project::ProjectFile>,
    base: &crate::board::preset::Preset,
    custom: &dru::Applied,
    defaults: &mut crate::board::rules::RuleSet,
    classes: &mut BTreeMap<String, crate::board::rules::RuleSet>,
    src: &str,
    notes: &mut Vec<Note>,
) {
    let mut say = |of: &str, constraint: &str, key: &str, was: i64, nm: i64| {
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                src,
                of,
                &format!(
                    "its {constraint} of {was} nm is under the project's own {key}: it is {nm} nm"
                ),
            )
            .with("constraint", constraint)
            .with("reason", "under_rule")
            .with("by", [key])
            .with("kicad_nm", was)
            .with("taken_nm", nm),
        );
    };
    if let Some(nm) = rules::min_track_width(pf).filter(|_| custom.track_min.is_none()) {
        // A pair's own width is its tracks' too.
        let every = std::iter::once(("Default", &mut *defaults))
            .chain(classes.iter_mut().map(|(c, r)| (c.as_str(), r)));
        for (c, r) in every.filter(|(c, _)| !custom.class_track_min.contains_key(*c)) {
            if let Some(p) = &mut r.pair
                && let Some(was) = p.width_nm.filter(|w| *w < nm)
            {
                say(c, "diff_pair_width", "min_track_width", was, nm);
                p.width_nm = Some(nm);
            }
        }
        match defaults.track_width_nm {
            Some(was) if was < nm => {
                say("Default", "track_width", "min_track_width", was, nm);
                defaults.track_width_nm = Some(nm);
            }
            None if nm > base.track_width_min_nm => defaults.track_width_nm = Some(nm),
            _ => {}
        }
        for (c, r) in classes.iter_mut() {
            if custom.class_track_min.contains_key(c) {
                continue;
            }
            if let Some(was) = r.track_width_nm.filter(|w| *w < nm) {
                say(c, "track_width", "min_track_width", was, nm);
                r.track_width_nm = Some(nm);
            }
        }
    }
    let gap = |r: &crate::board::rules::RuleSet| r.pair.and_then(|p| p.gap_nm);
    if let Some(nm) = rules::min_clearance(pf).filter(|_| gap(&custom.defaults).is_none()) {
        let every = std::iter::once(("Default", defaults))
            .chain(classes.iter_mut().map(|(c, r)| (c.as_str(), r)));
        for (c, r) in every {
            if custom.classes.get(c).is_some_and(|r| gap(r).is_some()) {
                continue;
            }
            if let Some(p) = &mut r.pair
                && let Some(was) = p.gap_nm.filter(|g| *g < nm)
            {
                say(c, "diff_pair_gap", "min_clearance", was, nm);
                p.gap_nm = Some(nm);
            }
        }
    }
}

/// The vias new tracks take, no smaller than KiCad's custom rules for the
/// whole board ask, which would else judge every one of them a fault: the
/// project's grow, and a class's own rule keeps the size it says.
fn grown_vias(
    custom: &dru::Applied,
    defaults: &mut crate::board::rules::RuleSet,
    classes: &mut BTreeMap<String, crate::board::rules::RuleSet>,
    src: &str,
    notes: &mut Vec<Note>,
) {
    let of = |l: &Option<dru::Least>| l.as_ref().map_or(0, |l| l.nm);
    let (hole, size, ring) = (
        of(&custom.hole_min),
        of(&custom.via_min),
        of(&custom.ring_min),
    );
    let by: Vec<&str> = [&custom.hole_min, &custom.via_min, &custom.ring_min]
        .into_iter()
        .flatten()
        .map(|l| l.rule.as_str())
        .collect();
    if by.is_empty() {
        return;
    }
    let asked = match [&custom.hole_min, &custom.via_min, &custom.ring_min]
        .into_iter()
        .flatten()
        .any(|l| !l.project)
    {
        true => "the custom rules",
        false => "the project's own minimums",
    };
    let grown = |v: ViaRule| grown_to(v, hole, size, ring);
    let mut say = |of: &str, was: ViaRule, v: ViaRule| {
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                src,
                of,
                &format!(
                    "its via of {} nm with a {} nm drill is under {asked}: new vias are {} nm with a {} nm drill",
                    was.diameter_nm, was.drill_nm, v.diameter_nm, v.drill_nm
                ),
            )
            .with("constraint", "via")
            .with("reason", "under_rule")
            .with("by", &by),
        );
    };
    // Its own, or the size ryueda's presets give a new one.
    let was = defaults.via.unwrap_or_else(|| {
        let p = crate::board::preset::base_for(2);
        ViaRule {
            drill_nm: p.default_via_drill_nm,
            diameter_nm: p.default_via_diameter_nm,
        }
    });
    let v = grown(was);
    if v != was {
        if custom.defaults.via.is_none() {
            say("Default", was, v);
        }
        defaults.via = Some(v);
    }
    for (c, r) in classes {
        if custom.classes.get(c).is_some_and(|c| c.via.is_some()) {
            continue;
        }
        if let Some(was) = r.via {
            let v = grown(was);
            if v != was {
                say(c, was, v);
                r.via = Some(v);
            }
        }
    }
}

/// `v` no smaller than a least hole, size and ring: a drill that grows
/// takes its ring with it.
fn grown_to(v: ViaRule, hole: i64, size: i64, ring: i64) -> ViaRule {
    let drill = v.drill_nm.max(hole);
    let own = if drill > v.drill_nm {
        (v.diameter_nm - v.drill_nm) / 2
    } else {
        0
    };
    ViaRule {
        drill_nm: drill,
        diameter_nm: v.diameter_nm.max(size).max(drill + 2 * ring.max(own)),
    }
}

/// The vias that a custom rule for some of the board makes smaller than the
/// project's own minimums, grown to them. The preset has one least of each
/// for every via, so the smaller ones would lower it for the whole board,
/// where KiCad holds the rest to the project's (#2601's review).
fn own_vias(
    custom: &dru::Applied,
    d: Option<&dru::Dru>,
    classes: &mut BTreeMap<String, crate::board::rules::RuleSet>,
    scoped: &mut BTreeMap<String, model::ScopedRule>,
    src: &str,
    notes: &mut Vec<Note>,
) {
    let own = [&custom.hole_min, &custom.via_min, &custom.ring_min]
        .map(|l| l.as_ref().filter(|l| l.project));
    let [hole, size, ring] = own.map(|l| l.map_or(0, |l| l.nm));
    let by: Vec<&str> = own.iter().flatten().map(|l| l.rule.as_str()).collect();
    let mut grow = |of: &str, src: &str, set: &mut crate::board::rules::RuleSet| {
        let Some(was) = set.via else { return };
        let v = grown_to(was, hole, size, ring);
        if v == was {
            return;
        }
        set.via = Some(v);
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                src,
                of,
                &format!(
                    "a rule's via of {} nm with a {} nm drill is under the project's own minimums, which ryueda's preset holds for every via: it is {} nm with a {} nm drill, stricter than in KiCad",
                    was.diameter_nm, was.drill_nm, v.diameter_nm, v.drill_nm
                ),
            )
            .with("constraint", "via_diameter")
            .with("reason", "under_rule")
            .with("by", &by),
        );
    };
    for (c, r) in classes {
        if custom.classes.get(c).is_some_and(|c| c.via.is_some()) {
            grow(c, src, r);
        }
    }
    for r in scoped.values_mut() {
        let name = r.rule.label.clone().unwrap_or_default();
        let from = d.map_or(src, |d| d.source.as_str());
        grow(name.trim_start_matches("KiCad "), from, &mut r.rule.set);
    }
}

/// Says which of the custom rules' least sizes the board's preset holds
/// only in part: another rule of the board's makes smaller vias.
fn kept_under(
    custom: &dru::Applied,
    p: &crate::board::preset::Preset,
    d: Option<&dru::Dru>,
    src: &str,
    notes: &mut Vec<Note>,
) {
    let of_rules = d.map_or("", |d| d.source.as_str());
    for (kind, asked, kept) in [
        ("hole_size", &custom.hole_min, p.drill_min_nm),
        ("via_diameter", &custom.via_min, p.via_diameter_min_nm),
        ("annular_width", &custom.ring_min, p.via_annular_ring_min_nm),
        ("microvia_drill", &custom.microvia_min, p.drill_min_nm),
    ] {
        if let Some(l) = asked.as_ref().filter(|l| kept < l.nm) {
            notes.push(
                Note::warning(
                    Code::ImportRuleDropped,
                    if l.project { src } else { of_rules },
                    &l.rule,
                    &format!(
                        "its {kind} of {} nm at least: DRC holds the board's vias to {kept} nm, which {}",
                        l.nm,
                        if l.project {
                            "its microvias or another rule's vias need"
                        } else {
                            "another rule's vias need"
                        }
                    ),
                )
                .with("name", &l.rule)
                .with("constraint", kind)
                .with("reason", "lowered")
                .with("kicad_nm", l.nm)
                .with("taken_nm", kept),
            );
        }
    }
}

/// A track as drawn, for the rule sets' widths.
struct Drawn {
    net: String,
    layer: String,
    width: i64,
    uuid: String,
    track: Track,
}

/// The rules by query, the last highest. A width that is only KiCad's
/// router's (`opt`) is taken as narrow as the narrowest track it may be
/// for, as a class's is ([`narrower_tracks`]), and no narrower than what
/// KiCad's DRC asks of any track.
#[allow(clippy::too_many_arguments)]
fn by_query(
    custom: &dru::Applied,
    d: &dru::Dru,
    on: &super::onboard::OnBoard,
    design: &model::Design,
    drawn: &[Drawn],
    pf: Option<&super::project::ProjectFile>,
    board: &mut model::Board,
    notes: &mut Vec<Note>,
) {
    let class_of = class_of(design);
    let floor = custom
        .track_min
        .or_else(|| rules::min_track_width(pf))
        .unwrap_or(0);
    let n = i64::try_from(custom.scoped.len()).unwrap_or(i64::MAX);
    let top = n.max(1_000);
    for (k, r) in (0..n).zip(&custom.scoped) {
        let mut set = r.set.clone();
        if r.wished
            && let Some(kicad) = set.track_width_nm
        {
            let least = drawn
                .iter()
                .filter(|t| may_match(&r.scope, t, &class_of))
                .min_by_key(|t| (t.width, &t.uuid));
            let least = least.filter(|t| t.width < kicad);
            // KiCad's DRC still asks the least of the project or of a rule
            // for every track: a rule that only wishes doesn't lift it.
            let taken = least.map_or(kicad, |t| t.width).max(floor);
            if taken != kicad {
                let (why, reason) = match least {
                    Some(t) => (
                        format!("the router's: track {} is {} nm", t.uuid, t.width),
                        "narrower_tracks",
                    ),
                    None => (
                        format!("under the {floor} nm asked of any track"),
                        "under_rule",
                    ),
                };
                set.track_width_nm = Some(taken);
                let mut n = Note::warning(
                    Code::ImportRuleDropped,
                    &d.source,
                    &r.name,
                    &format!(
                        "rule {}'s track width of {kicad} nm is {why}, so its rule is {taken} nm",
                        r.name
                    ),
                )
                .with("name", &r.name)
                .with("constraint", "track_width")
                .with("reason", reason)
                .with("kicad_nm", kicad)
                .with("taken_nm", taken);
                if let Some(t) = least {
                    n = n.with("track", &t.uuid);
                }
                notes.push(n);
            }
        }
        let mut id = String::from("kicad");
        for w in r
            .name
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
        {
            id.push('-');
            id.push_str(w);
        }
        let id = (1..)
            .map(|k| {
                if k == 1 {
                    id.clone()
                } else {
                    format!("{id}-{k}")
                }
            })
            .find(|id| !board.scoped.contains_key(id))
            .expect("some number is free");
        board.scoped.insert(
            id,
            model::ScopedRule {
                rule: crate::board::rules::Scoped {
                    priority: top - (n - 1 - k),
                    scope: r.scope.clone(),
                    scope2: r.scope2.clone(),
                    set,
                    label: Some(format!("KiCad {}", r.name)),
                },
                nets: on.nets_of(r),
            },
        );
    }
}

/// Whether a track may be what `q` asks for: what isn't known of one here
/// (its pair, its room) may be.
fn may_match(q: &crate::query::Query, t: &Drawn, class_of: &BTreeMap<&str, &str>) -> bool {
    use crate::query::{Kind, Query};
    // `None`: it isn't known.
    fn is(q: &Query, t: &Drawn, class_of: &BTreeMap<&str, &str>) -> Option<bool> {
        match q {
            Query::Net(n) => Some(*n == t.net),
            Query::Class(c) => Some(class_of.get(t.net.as_str()) == Some(&c.as_str())),
            Query::Layer(l) => Some(l.contains(&t.layer)),
            Query::Kind(k) => match k {
                Kind::Track | Kind::Arc => None,
                _ => Some(false),
            },
            Query::Everything(e) => Some(*e),
            Query::Not(q) => is(q, t, class_of).map(|v| !v),
            Query::All(v) => {
                let v: Vec<_> = v.iter().map(|q| is(q, t, class_of)).collect();
                if v.contains(&Some(false)) {
                    Some(false)
                } else {
                    v.into_iter().collect::<Option<Vec<_>>>().map(|_| true)
                }
            }
            Query::Any(v) => {
                let v: Vec<_> = v.iter().map(|q| is(q, t, class_of)).collect();
                if v.contains(&Some(true)) {
                    Some(true)
                } else {
                    v.into_iter().collect::<Option<Vec<_>>>().map(|_| false)
                }
            }
            _ => None,
        }
    }
    is(q, t, class_of) != Some(false)
}

/// Each net's class, by the net's name.
fn class_of(design: &model::Design) -> BTreeMap<&str, &str> {
    design
        .blocks
        .values()
        .flat_map(|b| b.nets.values())
        .filter_map(|n| Some((n.name.as_str(), n.class.as_deref()?)))
        .collect()
}

/// The nets of a pair, by name, with their class.
fn paired(design: &model::Design) -> BTreeMap<&str, Option<&str>> {
    design
        .blocks
        .values()
        .flat_map(|b| b.nets.values())
        .filter(|n| n.pair.is_some())
        .map(|n| (n.name.as_str(), n.class.as_deref()))
        .collect()
}

/// A rule set's pair width, KiCad's router's, as [`narrower_tracks`] takes
/// its plain one: DRC holds a pair's tracks to it (ryueda 16.K, #2385), so
/// it is no more than the narrowest of its pairs' tracks, and no less than
/// what KiCad's DRC asks of any track (`floor`).
fn pair_widths(
    design: &model::Design,
    drawn: &[Drawn],
    floor: impl Fn(Option<&str>) -> i64,
    defaults: &mut crate::board::rules::RuleSet,
    classes: &mut BTreeMap<String, crate::board::rules::RuleSet>,
    src: &str,
    notes: &mut Vec<Note>,
) {
    let pairs = paired(design);
    // The narrowest track of each rule set's pairs: a class that sets
    // neither width leaves its pairs to the defaults'.
    let mut least: BTreeMap<Option<&str>, (i64, &str)> = BTreeMap::new();
    for d in drawn {
        let Some(class) = pairs.get(d.net.as_str()) else {
            continue;
        };
        let set = class.filter(|c| {
            classes.get(*c).is_some_and(|r| {
                r.track_width_nm.is_some() || r.pair.is_some_and(|p| p.width_nm.is_some())
            })
        });
        let this = (d.width, d.uuid.as_str());
        let e = least.entry(set).or_insert(this);
        *e = this.min(*e);
    }
    let every = std::iter::once((None, &mut *defaults))
        .chain(classes.iter_mut().map(|(c, r)| (Some(c.as_str()), r)));
    for (set, r) in every {
        let Some(pair) = r.pair.as_mut() else {
            continue;
        };
        let Some(kicad) = pair.width_nm else {
            continue;
        };
        let narrowest = least.get(&set).filter(|(w, _)| *w < kicad);
        let floor = floor(set);
        let taken = narrowest.map_or(kicad, |(w, _)| *w).max(floor);
        if taken == kicad {
            continue;
        }
        pair.width_nm = Some(taken);
        let class = set.unwrap_or("Default");
        let (why, reason) = match narrowest {
            Some((w, uuid)) => (
                format!("the router's: track {uuid} of a pair is {w} nm"),
                "narrower_tracks",
            ),
            None => (
                format!("under the {floor} nm a rule asks of any track"),
                "under_rule",
            ),
        };
        let mut n = Note::warning(
            Code::ImportRuleDropped,
            src,
            class,
            &format!(
                "class {class}'s pair width of {kicad} nm is {why}, so its rule is {taken} nm"
            ),
        )
        .with("constraint", "diff_pair_width")
        .with("reason", reason)
        .with("class", class)
        .with("kicad_nm", kicad)
        .with("taken_nm", taken);
        if let Some((_, uuid)) = narrowest {
            n = n.with("track", *uuid);
        }
        notes.push(n);
    }
}

/// The pair gaps of a class on a layer that only KiCad's router takes
/// (`opt`; #2517): KiCad's DRC judges none, so one a pair of the class is
/// drawn apart from there is left out and said.
fn drawn_gaps(
    design: &model::Design,
    drawn: &[Drawn],
    wished: &[dru::WishedGap],
    classes: &mut BTreeMap<String, crate::board::rules::RuleSet>,
    src: &str,
    notes: &mut Vec<Note>,
) {
    use crate::board::pairs::stretches;
    use crate::board::shapes::{TrackInfo, track_shape};
    if wished.is_empty() {
        return;
    }
    let grid = crate::board::routecmd::ROUTING_GRID_NM;
    let info = |d: &Drawn| {
        let shape = track_shape(&d.track)?;
        Some(TrackInfo::new(
            crate::id::Id::parse("t", "track").expect("an ID"),
            d.net.clone(),
            d.track.layer,
            d.width,
            std::sync::Arc::new(shape),
            false,
        ))
    };
    // Each pair's tracks by class and layer: its two halves'.
    type Halves = [Vec<TrackInfo>; 2];
    let mut by: BTreeMap<(&str, &str), BTreeMap<&str, Halves>> = BTreeMap::new();
    let mut half: BTreeMap<&str, (&str, &str, usize)> = BTreeMap::new();
    for b in design.blocks.values() {
        for n in b.nets.values() {
            let (Some(class), Some((other, pol))) = (n.class.as_deref(), &n.pair) else {
                continue;
            };
            let Some(other) = b.nets.get(other) else {
                continue;
            };
            let (p, i) = match pol {
                crate::conn::Polarity::P => (n.name.as_str(), 0),
                crate::conn::Polarity::N => (other.name.as_str(), 1),
            };
            half.insert(n.name.as_str(), (class, p, i));
        }
    }
    for d in drawn {
        if let Some((class, p, i)) = half.get(d.net.as_str())
            && wished
                .iter()
                .any(|g| g.class == *class && g.layer == d.layer)
            && let Some(t) = info(d)
        {
            by.entry((class, d.layer.as_str()))
                .or_default()
                .entry(p)
                .or_default()[*i]
                .push(t);
        }
    }
    for g in wished {
        let off = by
            .get(&(g.class.as_str(), g.layer.as_str()))
            .into_iter()
            .flatten()
            .find_map(|(p, [a, b])| {
                a.iter()
                    .flat_map(|x| b.iter().flat_map(|y| stretches(x, y, 2.0 * g.nm as f64)))
                    .map(|(gap, _)| (gap + 0.5) as i64)
                    .find(|gap| (gap - g.nm).abs() > grid)
                    .map(|gap| (*p, gap))
            });
        let Some((net, gap)) = off else {
            continue;
        };
        if let Some(r) = classes.get_mut(&g.class) {
            r.layers.remove(&g.layer);
        }
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                src,
                &g.rule,
                &format!(
                    "its gap for class {}'s pairs on {} is only what KiCad prefers, and {net}'s pair is drawn {gap} nm apart there: left out",
                    g.class, g.layer
                ),
            )
            .with("name", &g.rule)
            .with("constraint", "diff_pair_gap")
            .with("reason", "drawn_gap")
            .with("class", &g.class)
            .with("layer", &g.layer)
            .with("kicad_nm", g.nm)
            .with("drawn_nm", gap),
        );
    }
}

/// A rule set's track width as KiCad's DRC judges it (question 1661):
/// ryueda's `track_width_nm` is both the least width and the width a new
/// track takes, where KiCad's class width is only the router's. A rule set
/// keeps KiCad's width where no track on its nets is narrower; else it
/// takes the narrowest such track's width, never below the class's `floor`,
/// noted `import_rule_dropped` (`narrower_tracks`).
/// Nets of a class with no width of its own are the defaults'.
fn narrower_tracks(
    design: &model::Design,
    drawn: &[Drawn],
    floor: impl Fn(Option<&str>) -> i64,
    defaults: &mut crate::board::rules::RuleSet,
    classes: &mut BTreeMap<String, crate::board::rules::RuleSet>,
    src: &str,
    notes: &mut Vec<Note>,
) {
    let class_of = class_of(design);
    // The narrowest track per rule set: None is the defaults'.
    let mut least: BTreeMap<Option<&str>, (i64, &str)> = BTreeMap::new();
    for Drawn {
        net, width, uuid, ..
    } in drawn
    {
        let set = class_of
            .get(net.as_str())
            .copied()
            .filter(|c| classes.get(*c).is_some_and(|r| r.track_width_nm.is_some()));
        let e = least.entry(set).or_insert((*width, uuid.as_str()));
        if (*width, uuid.as_str()) < *e {
            *e = (*width, uuid.as_str());
        }
    }
    for (set, (width, uuid)) in least {
        let rs = match set {
            None => &mut *defaults,
            Some(c) => classes.get_mut(c).expect("filtered above"),
        };
        let Some(kicad) = rs.track_width_nm else {
            continue;
        };
        let taken = width.max(floor(set));
        if taken >= kicad {
            continue;
        }
        rs.track_width_nm = Some(taken);
        let class = set.unwrap_or("Default");
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                src,
                class,
                &format!(
                    "class {class}'s track width of {kicad} nm is the router's: track {uuid} is {width} nm, so its rule is {taken} nm"
                ),
            )
            .with("constraint", "track_width")
            .with("reason", "narrower_tracks")
            .with("class", class)
            .with("kicad_nm", kicad)
            .with("taken_nm", taken)
            .with("track", uuid),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn zone(
    z: &Zone,
    n: usize,
    src: &str,
    net_ref: &dyn Fn(&str) -> Option<NetRef>,
    b: &Pcb,
    board: &mut model::Board,
    written: &mut rules::Written,
    notes: &mut Vec<Note>,
) {
    if z.teardrop {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                src,
                &z.uuid,
                "a teardrop: ryueda's boards don't hold them",
            )
            .with("reason", "teardrop"),
        );
        return;
    }
    let Some(contour) = pts_contour(&z.polygon) else {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                src,
                &z.uuid,
                "a zone of fewer than three points",
            )
            .with("reason", "degenerate"),
        );
        return;
    };
    let mut layers: Vec<CopperLayer> = Vec::new();
    for l in &z.layers {
        match l.as_str() {
            "*.Cu" => layers.extend((0..n).map(|i| CopperLayer::at(i, n))),
            "F&B.Cu" => layers.extend([CopperLayer::Top, CopperLayer::Bottom]),
            _ => layers.extend(copper(l, n)),
        }
    }
    layers.sort();
    layers.dedup();
    if let Some(keeps) = &z.keepout {
        let all = layers.len() == n;
        let keeps: Vec<Keep> = keeps
            .iter()
            .filter_map(|k| match k.as_str() {
                "tracks" => Some(Keep::Tracks),
                "vias" => Some(Keep::Vias),
                "pads" => Some(Keep::Pads),
                "copperpour" => Some(Keep::Pours),
                "footprints" => Some(Keep::Placements),
                _ => None,
            })
            .collect();
        if keeps.is_empty() || layers.is_empty() {
            return;
        }
        board.keepouts.insert(
            Key::new("keepout", z.uuid.clone()),
            Keepout {
                max_height_nm: None,
                mcad: None,
                side: None,
                contour,
                layers: if all {
                    vec!["all".into()]
                } else {
                    layers.iter().map(|l| l.short()).collect()
                },
                keeps,
            },
        );
        return;
    }
    let Some(name) = b.net_name(&z.net) else {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                src,
                &z.uuid,
                "a zone of no net: ryueda's pours are a net's",
            )
            .with("reason", "no_net"),
        );
        return;
    };
    let Some(r) = net_ref(&name) else {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                src,
                &z.uuid,
                &format!("a zone of {name}, which no pad or rail is on"),
            )
            .with("reason", "no_net"),
        );
        return;
    };
    let connect = match z.connect.as_deref() {
        Some("yes") => Connect::Solid,
        Some(other @ ("no" | "thru_hole_only")) => {
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    src,
                    &z.uuid,
                    &format!("pads connect {other}: ryueda's pour connects every pad by spokes"),
                )
                .with("reason", "connect_pads"),
            );
            Connect::Thermal
        }
        _ => Connect::Thermal,
    };
    let thermal = match (connect, z.thermal_gap, z.thermal_bridge) {
        (Connect::Thermal, Some(gap_nm), Some(spoke_nm)) => Some(ThermalRule { gap_nm, spoke_nm }),
        _ => None,
    };
    written.clearances.extend(z.clearance);
    written.widths.extend(z.min_thickness);
    if let Some(t) = &thermal {
        written.clearances.push(t.gap_nm);
        written.widths.push(t.spoke_nm);
    }
    for l in layers {
        board.pours.insert(
            Key::new("pour", format!("{}:{}", z.uuid, l.short())),
            (
                r.clone(),
                Pour {
                    net: String::new(),
                    layer: l,
                    contour: Some(contour.clone()),
                    cutouts: Vec::new(),
                    whole: false,
                    priority: z.priority,
                    clearance_nm: z.clearance,
                    min_width_nm: z.min_thickness,
                    connect,
                    thermal,
                    spokes: None,
                    spoke_angle: None,
                    islands: if z.island_removal == Some(1) {
                        Islands::Keep
                    } else {
                        Islands::Remove
                    },
                },
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::hier::tests::{LIB, files, res};
    use crate::kicad::pcb;

    #[test]
    fn copper_layers_by_kicads_names() {
        assert_eq!(copper("F.Cu", 4), Some(CopperLayer::Top));
        assert_eq!(copper("B.Cu", 4), Some(CopperLayer::Bottom));
        assert_eq!(copper("In2.Cu", 4), Some(CopperLayer::Inner(2)));
        assert_eq!(
            copper("In3.Cu", 4),
            None,
            "a four-layer board has two inner layers"
        );
        assert_eq!(copper("F.SilkS", 4), None);
    }

    #[test]
    fn zone_points_close_into_a_contour_arcs_kept() {
        let c = pts_contour(&[
            ([0, 0], None),
            ([10, 0], None),
            ([10, 10], Some([12, 5])),
            ([0, 10], None),
            ([0, 0], None),
        ])
        .unwrap();
        assert_eq!(c.start, [0, 0]);
        assert_eq!(c.edges.len(), 4, "the repeated first point dropped");
        assert_eq!(
            c.edges[1],
            Op::Arc {
                mid: [12, 5],
                to: [10, 10]
            }
        );
        assert_eq!(c.edges[3], Op::Line { to: [0, 0] });
        assert!(pts_contour(&[([0, 0], None), ([1, 0], None)]).is_none());
    }

    #[test]
    fn a_generated_symbol_has_a_pin_per_number_and_checks_clean() {
        let s = generated_symbol("X", &["1".into(), "2".into(), "10".into()]);
        assert_eq!(s.pins.len(), 3);
        let errors: Vec<_> = s.check().into_iter().filter(|f| f.is_error()).collect();
        assert!(errors.is_empty(), "{errors:?}");
    }

    /// A one-sheet demo and a board placing R1 by its path, a footprint
    /// with no symbol, a track on R1's net, one on a net nothing is on,
    /// a pour and a rule area on every copper layer.
    fn mapped() -> (model::Board, model::Design, Library, Vec<Note>) {
        let sch = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB} {r1})"#,
            r1 = res("R1", "u1", 50.0, 50.0, &[("/r", "R1")])
        );
        let f = files(&[("demo.kicad_sch", sch)]);
        let built = crate::kicad::hier::build(&f).unwrap();
        let fp = |r: &str, path: &str, x: f64| {
            format!(
                r#"(footprint "Lib:R" (layer "F.Cu") (uuid "{r}") (at {x} 10 0)
                  (property "Reference" "{r}" (at 0 -1 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
                  (property "Value" "v" (at 0 1 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
                  {path} (attr smd)
                  (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "A"))
                  (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "B")))"#
            )
        };
        let text = format!(
            r#"(kicad_pcb (version 20241229)
              (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
              (net 0 "") (net 1 "A") (net 2 "B") (net 3 "LOST")
              {r1} {tp}
              (gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))
              (segment (start 1 1) (end 2 1) (width 0.25) (layer "F.Cu") (net 1) (uuid "t1"))
              (segment (start 1 2) (end 2 2) (width 0.25) (layer "F.Cu") (net 3) (uuid "t2"))
              (zone (net 2) (net_name "B") (layers "*.Cu") (uuid "z1") (priority 1)
                (connect_pads yes (clearance 0.3)) (min_thickness 0.2)
                (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.4) (island_removal_mode 1))
                (polygon (pts (xy 1 1) (xy 9 1) (xy 9 9) (xy 1 9))))
              (zone (net 0) (net_name "") (layers "F.Cu" "B.Cu") (uuid "k1")
                (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
                (polygon (pts (xy 20 2) (xy 25 2) (xy 25 6)))))"#,
            r1 = fp("R1", "(path \"/u1\")", 10.0),
            tp = fp("TP1", "", 30.0),
        );
        let (pcb, _) = pcb::read(&text).unwrap();
        let mut library = Library::default();
        let mut design = built.design.clone();
        let mut notes = Vec::new();
        let ctx = Ctx {
            source: "demo.kicad_pcb",
            files: &f,
            built: &built,
            pf: None,
            dru: None,
        };
        let b = map(&pcb, &ctx, &mut library, &mut design, &mut notes).unwrap();
        (b, design, library, notes)
    }

    #[test]
    fn footprints_join_their_symbols_or_become_parts_of_their_own() {
        let (b, design, library, notes) = mapped();
        assert_eq!(b.placements.len(), 2);
        let r1 = vec![Key::new("component", "demo.kicad_sch:u1")];
        assert!(b.placements.contains_key(&r1), "R1 joined by its path");
        let root = &design.blocks[&design.root];
        let tp = root
            .components
            .values()
            .find(|c| c.refdes == "TP1")
            .unwrap();
        assert_eq!(tp.pins.len(), 2);
        assert!(library.symbols.contains_key("Lib R generated"));
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "generated_symbol")
        );
        assert!(library.footprints.contains_key("Lib R"));
    }

    #[test]
    fn copper_names_its_net_by_a_pad_or_is_left_out() {
        let (b, _, _, notes) = mapped();
        let t = &b.tracks[&Key::new("track", "t1")];
        assert!(matches!(&t.0, NetRef::Pad(_, n) if n == "1"));
        assert!(!b.tracks.contains_key(&Key::new("track", "t2")));
        assert!(notes.iter().any(|n| n.0.error.details["item"] == "t2"));
    }

    #[test]
    fn zones_are_pours_per_layer_and_rule_areas_keepouts() {
        let (b, _, _, _) = mapped();
        assert_eq!(b.pours.len(), 2, "*.Cu on two layers");
        let (_, p) = b.pours.values().next().unwrap();
        assert_eq!(p.connect, Connect::Solid);
        assert_eq!(p.islands, Islands::Keep);
        assert_eq!(
            (p.clearance_nm, p.min_width_nm, p.priority),
            (Some(300_000), Some(200_000), 1)
        );
        let k = &b.keepouts[&Key::new("keepout", "k1")];
        assert_eq!(k.layers, ["all"]);
        assert_eq!(k.keeps, [Keep::Tracks, Keep::Pours]);
    }

    type Mapped = (model::Board, model::Design, Library, Vec<Note>);

    /// A footprint `r` of `Lib:R` at (`x`, 10) turned `angle`° on `side`
    /// (`F.Cu` or `B.Cu`), with `path` (empty for none), attributes
    /// `attrs` and pads `size` mm square on nets A and B.
    fn fp_on(
        r: &str,
        path: &str,
        x: f64,
        angle: f64,
        side: &str,
        attrs: &str,
        size: f64,
    ) -> String {
        format!(
            r#"(footprint "Lib:R" (layer "{side}") (uuid "{r}") (at {x} 10 {angle})
              (property "Reference" "{r}" (at 0 -1 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
              (property "Value" "v" (at 0 1 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
              {path} (attr smd {attrs})
              (pad "1" smd rect (at -0.5 0) (size {size} {size}) (layers "{side}") (net 1 "A"))
              (pad "2" smd rect (at 0.5 0) (size {size} {size}) (layers "{side}") (net 2 "B")))"#
        )
    }

    /// `items` on a two-layer 40 × 20 mm board over `f`'s design.
    fn map_items(f: &crate::kicad::hier::Files, items: &str) -> Result<Mapped> {
        map_edged(
            f,
            r#"(gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))"#,
            items,
        )
    }

    /// `items` on a two-layer board whose `Edge.Cuts` are `edges`.
    fn map_edged(f: &crate::kicad::hier::Files, edges: &str, items: &str) -> Result<Mapped> {
        map_with(f, edges, items, None)
    }

    /// [`map_edged`] with a project file.
    fn map_with(
        f: &crate::kicad::hier::Files,
        edges: &str,
        items: &str,
        pf: Option<&super::super::project::ProjectFile>,
    ) -> Result<Mapped> {
        map_on(
            f,
            r#"(0 "F.Cu" signal) (2 "B.Cu" signal)"#,
            edges,
            items,
            pf,
        )
    }

    /// [`map_with`] on the copper layers `copper` (KiCad's `layers`
    /// entries).
    fn map_on(
        f: &crate::kicad::hier::Files,
        copper: &str,
        edges: &str,
        items: &str,
        pf: Option<&super::super::project::ProjectFile>,
    ) -> Result<Mapped> {
        let built = crate::kicad::hier::build(f).unwrap();
        let text = format!(
            r#"(kicad_pcb (version 20241229)
              (layers {copper} (25 "Edge.Cuts" user) (35 "F.SilkS" user))
              (net 0 "") (net 1 "A") (net 2 "B")
              {edges}
              {items})"#
        );
        let (pcb, _) = pcb::read(&text)?;
        let mut library = Library::default();
        let mut design = built.design.clone();
        let mut notes = Vec::new();
        let ctx = Ctx {
            source: "demo.kicad_pcb",
            files: f,
            built: &built,
            pf,
            dru: None,
        };
        let b = map(&pcb, &ctx, &mut library, &mut design, &mut notes)?;
        Ok((b, design, library, notes))
    }

    /// The one-sheet design: R1 alone.
    fn one_sheet() -> crate::kicad::hier::Files {
        files(&[(
            "demo.kicad_sch",
            format!(
                r#"(kicad_sch (version 20250114) (uuid "r") {LIB} {r1})"#,
                r1 = res("R1", "u1", 50.0, 50.0, &[("/r", "R1")])
            ),
        )])
    }

    fn reasons<'a>(notes: &'a [Note], item: &str) -> Vec<&'a serde_json::Value> {
        notes
            .iter()
            .filter(|n| n.0.error.details["item"] == item)
            .map(|n| &n.0.error.details["reason"])
            .collect()
    }

    #[test]
    fn pads_connect_by_spokes_unless_solid_and_islands_go_but_in_mode_1() {
        let zone = |uuid: &str, connect: &str, mode: u8| {
            format!(
                r#"(zone (net 2) (net_name "B") (layer "F.Cu") (uuid "{uuid}")
                  {connect} (min_thickness 0.2) (fill yes (island_removal_mode {mode}))
                  (polygon (pts (xy 1 1) (xy 9 1) (xy 9 9) (xy 1 9))))"#
            )
        };
        let items = [
            fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5),
            zone("absent", "", 0),
            zone("thru", "(connect_pads thru_hole_only (clearance 0.3))", 2),
            zone("none", "(connect_pads no (clearance 0.3))", 1),
            zone("solid", "(connect_pads yes (clearance 0.3))", 0),
        ]
        .join("\n");
        let (b, _, _, notes) = map_items(&one_sheet(), &items).unwrap();
        let pour = |uuid: &str| {
            &b.pours
                .iter()
                .find(|(k, _)| k.key.starts_with(&format!("{uuid}:")))
                .unwrap_or_else(|| panic!("{uuid}: {:?}", b.pours.keys()))
                .1
                .1
        };
        assert_eq!(pour("absent").connect, Connect::Thermal, "KiCad's default");
        assert!(reasons(&notes, "absent").is_empty());
        for z in ["thru", "none"] {
            assert_eq!(pour(z).connect, Connect::Thermal, "{z}");
            assert_eq!(reasons(&notes, z), ["connect_pads"], "{z}: {notes:?}");
        }
        assert_eq!(pour("solid").connect, Connect::Solid);
        // Mode 0 removes islands, 1 keeps them, 2 removes those under an
        // area (ryueda removes them all).
        assert_eq!(pour("absent").islands, Islands::Remove);
        assert_eq!(pour("thru").islands, Islands::Remove);
        assert_eq!(pour("none").islands, Islands::Keep);
    }

    #[test]
    fn a_board_only_footprint_is_holes_for_its_unplated_pads_and_no_part() {
        let items = format!(
            r#"{r1}
            (footprint "Lib:Hole" (layer "F.Cu") (uuid "h1") (at 30 10 0)
              (property "Reference" "H1" (at 0 -3 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
              (attr board_only exclude_from_pos_files exclude_from_bom)
              (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask")))"#,
            r1 = fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5)
        );
        let (b, design, library, _) = map_items(&one_sheet(), &items).unwrap();
        assert_eq!(b.holes.len(), 1, "{:?}", b.holes);
        let (net, h) = b.holes.values().next().unwrap();
        assert_eq!(h.drill_nm, 3_200_000);
        assert_eq!(h.at, [30_000_000, -10_000_000]);
        assert!(net.is_none() && !h.plated && h.pad_nm.is_none());
        assert_eq!(b.placements.len(), 1, "R1 alone is placed");
        assert!(!library.footprints.contains_key("Lib Hole"));
        let root = &design.blocks[&design.root];
        assert!(root.components.values().all(|c| c.refdes != "H1"));
    }

    #[test]
    fn a_board_only_plated_pad_is_a_plated_hole_with_its_ring_and_net() {
        // lpddr4-test-board's mounting holes (#1383): plated, a 6 mm ring
        // round a 3.2 mm drill; one on R1/1's net A, one on no net.
        let items = format!(
            r#"{r1}
            (footprint "Lib:Hole" (layer "F.Cu") (uuid "h1") (at 30 10 0)
              (property "Reference" "H1" (at 0 -3 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
              (attr through_hole board_only exclude_from_bom)
              (pad "1" thru_hole circle (at 0 0) (size 6 6) (drill 3.2) (layers "*.Cu" "*.Mask") (net 1 "A")))
            (footprint "Lib:Hole" (layer "F.Cu") (uuid "h2") (at 22 10 0)
              (property "Reference" "H2" (at 0 -3 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
              (attr through_hole board_only exclude_from_bom)
              (pad "1" thru_hole circle (at 0 0) (size 6 6) (drill 3.2) (layers "*.Cu" "*.Mask")))
            (footprint "Lib:Hole" (layer "F.Cu") (uuid "h3") (at 36 10 0)
              (property "Reference" "H3" (at 0 -3 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
              (attr through_hole board_only exclude_from_bom)
              (pad "1" thru_hole rect (at 0 0) (size 6 6) (drill 3.2) (layers "*.Cu" "*.Mask")))"#,
            r1 = fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5)
        );
        let (b, _, _, notes) = map_items(&one_sheet(), &items).unwrap();
        assert_eq!(b.holes.len(), 3, "{:?}", b.holes);
        let hole = |uuid: &str| &b.holes[&Key::new("hole", format!("{uuid}:p1"))];
        let (net, h1) = hole("h1");
        assert!(h1.plated);
        assert_eq!((h1.drill_nm, h1.pad_nm), (3_200_000, Some(6_000_000)));
        assert!(
            matches!(net, Some(NetRef::Pad(_, n)) if n == "1"),
            "{net:?}"
        );
        let (net, h2) = hole("h2");
        assert!(h2.plated && net.is_none());
        // A square pad isn't a ring: its hole kept unplated, its copper
        // said.
        let (_, h3) = hole("h3");
        assert!(!h3.plated && h3.pad_nm.is_none());
        let said: Vec<&str> = notes
            .iter()
            .filter(|n| n.0.error.details["reason"] == "board_only_pad")
            .map(|n| n.0.error.details["item"].as_str().unwrap())
            .collect();
        assert_eq!(said, ["h3:1"]);
    }

    /// #2190: lpddr4-test-board's title block in its copper. KiCad draws
    /// the three 12.43, 6.52 and 5.75 mm long; at KiCad's own width they
    /// came in at 19.55, 11.37 and 7.86, the second over the third.
    #[test]
    fn board_text_is_about_as_long_as_kicads() {
        let text = |s: &str, at: &str| {
            format!(
                r#"(gr_text "{s}" (at {at} 0) (layer "F.Cu") (uuid "{s}") (effects (font (size 0.85 0.85) (thickness 0.18)) (justify left)))"#
            )
        };
        let want = [
            ("LPDDR4 Test Board", "195 54", 13_368_186),
            ("Rev. 1.1.5", "195 55.5", 5_872_729),
            ("02/2024", "203 55.5", 5_718_183),
        ];
        let items: Vec<String> = want
            .iter()
            .map(|(s, at, _)| text(s, at))
            .chain([fp_on("R1", "(path \"/u1\")", 30.0, 0.0, "F.Cu", "", 0.5)])
            .collect();
        let (b, _, _, _) = map_items(&one_sheet(), &items.join("\n")).unwrap();
        let ink = |s: &str| {
            let key = format!("gr_text:{s}");
            let (_, g) = b.drawings.iter().find(|(k, _)| k.key == key).unwrap();
            let Shape::Text { size_nm, .. } = &g.shape else {
                panic!("{g:?}");
            };
            assert_eq!(*size_nm, [618_182, 850_000]);
            let b = crate::board::drawing::shape(g).unwrap().0.bounds().unwrap();
            (b.min.x, b.max.x)
        };
        for (s, _, long) in want {
            let (a, z) = ink(s);
            // Its line's width more, half at either end.
            assert!((z - a - 180_000 - long).abs() <= 3, "{s}: {}", z - a);
        }
        assert!(ink("Rev. 1.1.5").1 + 1_000_000 < ink("02/2024").0);
    }

    #[test]
    fn a_justified_stroke_text_is_set_off_its_place_by_its_line() {
        // lpddr4-test-board's left-justified copper starts 0.18 mm / 1.52
        // past its place in KiCad's own Gerber (ryueda 25.B). The set-off
        // runs the way the text reads.
        let text = |name: &str, at: &str, font: &str, justify: &str| {
            format!(
                r#"(gr_text "ABCD" (at {at}) (layer "F.Cu") (uuid "{name}") (effects (font {font} (size 1 1) (thickness 0.18)) {justify}))"#
            )
        };
        let mut items = vec![fp_on("R1", "(path \"/u1\")", 30.0, 0.0, "F.Cu", "", 0.5)];
        for (n, turn) in [0, 90, 180, 270].into_iter().enumerate() {
            let at = format!("10 5 {turn}");
            for (k, j) in [
                "",
                "(justify left)",
                "(justify right)",
                "(justify left mirror)",
                "(justify right mirror)",
                "(justify mirror)",
            ]
            .into_iter()
            .enumerate()
            {
                items.push(text(&format!("t{n}{k}"), &at, "", j));
            }
        }
        items.push(text("face", "10 5", r#"(face "Arial")"#, "(justify left)"));
        items.push(text("lines", "10 5", "", "(justify left)").replace("ABCD", r"ABCD\nEF"));
        let (b, _, _, _) = map_items(&one_sheet(), &items.join("\n")).unwrap();
        let at = |uuid: &str| {
            let key = format!("gr_text:{uuid}");
            let (_, g) = b.drawings.iter().find(|(k, _)| k.key == key).unwrap();
            match &g.shape {
                Shape::Text { at, .. } => *at,
                other => panic!("{other:?}"),
            }
        };
        let place = [10_000_000, -5_000_000];
        let half = crate::board::text::drawn_size("ABCD", [727_273, 1_000_000])[0] / 2;
        // And KiCad's gap before a character, 4/21 of its 1 mm (#2398).
        let far = half + 118_421 + 190_476;
        for (n, way) in [[1, 0], [0, 1], [-1, 0], [0, -1]].into_iter().enumerate() {
            for (k, along) in [0, far, -far, -far, far, 0].into_iter().enumerate() {
                assert_eq!(
                    at(&format!("t{n}{k}")),
                    [place[0] + way[0] * along, place[1] + way[1] * along],
                    "turn {n}, justification {k}"
                );
            }
        }
        // An outline font has no line to set off by.
        assert_eq!(at("face"), [place[0] + half, place[1]]);
        // Every line of several is set off alike, so the block is.
        assert_eq!(at("lines"), [place[0] + far, place[1]]);
    }

    /// #2191: a text of several lines keeps which edge KiCad aligns them
    /// to; one of a single line has none to align and never says so.
    #[test]
    fn several_lines_keep_the_edge_they_align_to() {
        use crate::footprint::Justify;
        let text = |name: &str, string: &str, justify: &str| {
            format!(
                r#"(gr_text "{string}" (at 10 5) (layer "F.SilkS") (uuid "{name}") (effects (font (size 1 1) (thickness 0.15)) {justify}))"#
            )
        };
        let two = r"07/2025\nRev. 1.0.1";
        let items = [
            text("left", two, "(justify left)"),
            text("right", two, "(justify right bottom)"),
            text("back", two, "(justify left mirror)").replace("F.SilkS", "B.SilkS"),
            text("top", two, "(justify top)"),
            text("none", two, ""),
            text("one", "07/2025", "(justify left)"),
            text("end", r"07/2025\n", "(justify left)"),
            fp_on("R1", "(path \"/u1\")", 30.0, 0.0, "F.Cu", "", 0.5),
        ]
        .join("\n");
        let (b, _, _, _) = map_items(&one_sheet(), &items).unwrap();
        for (uuid, want) in [
            ("left", Some(Justify::Left)),
            ("right", Some(Justify::Right)),
            ("back", Some(Justify::Left)),
            ("top", None),
            ("none", None),
            ("one", None),
            ("end", None),
        ] {
            let key = format!("gr_text:{uuid}");
            let (_, g) = b.drawings.iter().find(|(k, _)| k.key == key).unwrap();
            let Shape::Text { justify, .. } = &g.shape else {
                panic!("{g:?}")
            };
            assert_eq!(*justify, want, "{uuid}");
        }
    }

    /// #2331: a text in a font of its own is drawn by the outline its file
    /// kept, where the file has it, turned and mirrored as it is; one of
    /// other words, or one that can't be drawn, by ryueda's font.
    #[test]
    fn a_text_in_its_own_font_is_drawn_by_its_outline() {
        // An `L` with a hole, joined to it by a bridge: no turn or mirror
        // brings it onto itself.
        let list: [(f64, f64); 13] = [
            (0.0, 0.0),
            (6.0, 0.0),
            (6.0, -2.0),
            (4.0, -2.0),
            (4.0, -1.5),
            (3.0, -1.5),
            (3.0, -0.5),
            (4.0, -0.5),
            (4.0, -1.5),
            (4.0, -2.0),
            (2.0, -2.0),
            (2.0, -9.0),
            (0.0, -9.0),
        ];
        let at = [(40.25, 30.5), (12.0, 21.0)];
        let text = |name: &str, layer: &str, mdeg: &str, words: &str, cut: usize, place: usize| {
            let (x, y) = at[place];
            let pts: String = list[..cut]
                .iter()
                .map(|(a, b)| format!("(xy {} {}) ", x + a, y + b))
                .collect();
            let mirror = if layer.starts_with('B') { "mirror" } else { "" };
            format!(
                r#"(gr_text "L" (at {x} {y} {mdeg}) (layer "{layer}") (uuid "{name}") (effects (font (face "Lato") (size 1 1) (thickness 0.15)) (justify left {mirror})) (render_cache "{words}" {mdeg} (polygon (pts {pts}))))"#
            )
        };
        let items = [
            text("plain", "F.SilkS", "0", "L", 13, 0),
            text("quarter", "F.SilkS", "90", "L", 13, 1),
            text("turned", "F.Cu", "37.5", "L", 13, 0),
            text("back", "B.SilkS", "0", "L", 13, 0),
            text("back-turned", "B.SilkS", "120", "L", 13, 1),
            text("other", "F.SilkS", "0", "M", 13, 0),
            text("short", "F.SilkS", "0", "L", 2, 0),
            fp_on("R1", "(path \"/u1\")", 30.0, 0.0, "F.Cu", "", 0.5),
        ]
        .join("\n");
        let (b, _, _, _) = map_items(&one_sheet(), &items).unwrap();
        let of = |uuid: &str| {
            let key = format!("gr_text:{uuid}");
            let (_, g) = b.drawings.iter().find(|(k, _)| k.key == key).unwrap();
            g
        };
        for (uuid, place) in [
            ("plain", 0),
            ("quarter", 1),
            ("turned", 0),
            ("back", 0),
            ("back-turned", 1),
        ] {
            let g = of(uuid);
            assert!(g.shape.outline().is_some(), "{uuid}");
            let (shape, missing) = crate::board::drawing::shape(g).unwrap();
            assert!(missing.is_empty());
            let [part] = &shape.parts[..] else {
                panic!("{uuid}: {shape:?}")
            };
            let ryu_board::shape::Piece::Region(r) = &part.piece else {
                panic!("{uuid}: {shape:?}")
            };
            assert_eq!(r.holes.len(), 1, "{uuid}");
            let mut got: Vec<_> = std::iter::once(&r.outer)
                .chain(&r.holes)
                .flat_map(|c| c.edges().iter().map(|e| e.start()))
                .collect();
            // The bridge's own point on the boundary stays.
            assert_eq!(got.len(), 11, "{uuid}");
            got.sort_unstable();
            for (a, c) in &list {
                let want = [
                    ((at[place].0 + a) * 1e6).round() as i64,
                    (-(at[place].1 + c) * 1e6).round() as i64,
                ];
                assert!(
                    got.iter()
                        .any(|p| (p.x - want[0]).abs() <= 1 && (p.y - want[1]).abs() <= 1),
                    "{uuid} {want:?} {got:?}"
                );
            }
        }
        for uuid in ["other", "short"] {
            assert!(of(uuid).shape.outline().is_none(), "{uuid}");
            assert!(crate::board::drawing::shape(of(uuid)).is_some());
        }
    }

    #[test]
    fn a_texts_last_line_break_starts_no_line() {
        // lpddr4-test-board's copper reads "LPDDR4 Test Board\n": KiCad
        // draws one line, centred on its place; an empty second line
        // lifted ours by half a line's pitch (ryueda 25.B).
        let text = |name: &str, string: &str| {
            format!(
                r#"(gr_text "{string}" (at 10 5) (layer "F.Cu") (uuid "{name}") (effects (font (size 1 1) (thickness 0.15)) (justify left)))"#
            )
        };
        let items = [
            text("one", "AB"),
            text("end", r"AB\n"),
            text("two", r"AB\nCD"),
            text("gap", r"AB\n\n"),
            fp_on("R1", "(path \"/u1\")", 30.0, 0.0, "F.Cu", "", 0.5),
        ]
        .join("\n");
        let (b, _, _, _) = map_items(&one_sheet(), &items).unwrap();
        let of = |uuid: &str| {
            let key = format!("gr_text:{uuid}");
            let (_, g) = b.drawings.iter().find(|(k, _)| k.key == key).unwrap();
            match &g.shape {
                Shape::Text { text, at, .. } => (text.clone(), *at),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(of("one").0, "AB");
        assert_eq!(of("end"), of("one"));
        assert_eq!(of("two").0, "AB\nCD");
        // Only the last break goes: the line before it is a line.
        assert_eq!(of("gap").0, "AB\n");
    }

    #[test]
    fn a_justified_board_text_is_centred_where_kicad_draws_it() {
        // GB-CART256K-A's "+3V3" is `(justify left)`: it starts at its
        // place, so its centre lies half its drawn width along its
        // direction (ryueda 11.F; the import centred it on its place).
        let text = |name: &str, at: &str, justify: &str| {
            format!(
                r#"(gr_text "ABCD" (at {at}) (layer "F.SilkS") (uuid "{name}") (effects (font (size 1 1) (thickness 0.15)) {justify}))"#
            )
        };
        let items = [
            text("c", "10 5", ""),
            text("l", "10 5", "(justify left)"),
            text("r", "10 5", "(justify right)"),
            text("u", "10 5 90", "(justify left)"),
            text("t", "10 5", "(justify top)"),
            // Back silk: KiCad writes it mirrored, and a mirrored text's
            // horizontal justification runs the other way (review of PR
            // #1598: vna-se-probe's and osm-l-bmc-som's back text).
            text("m", "10 5", "(justify left mirror)").replace("F.SilkS", "B.SilkS"),
            text("n", "10 5", "(justify right mirror)").replace("F.SilkS", "B.SilkS"),
            fp_on("R1", "(path \"/u1\")", 30.0, 0.0, "F.Cu", "", 0.5),
        ]
        .join("\n");
        let (b, _, _, _) = map_items(&one_sheet(), &items).unwrap();
        let at = |uuid: &str| {
            let (_, g) = b
                .drawings
                .iter()
                .find(|(k, _)| k.key == format!("gr_text:{uuid}"))
                .unwrap_or_else(|| panic!("{uuid}: {:?}", b.drawings.keys()));
            match &g.shape {
                Shape::Text { at, .. } => *at,
                other => panic!("{other:?}"),
            }
        };
        let [w, h] = crate::board::text::drawn_size("ABCD", [727_273, 1_000_000]);
        let c = at("c");
        assert_eq!(c, [10_000_000, -5_000_000]);
        // KiCad sets a justified stroke text off its place by its line's
        // width over 1.52: 0.15 mm / 1.52.
        // And its gap before a character, 4/21 of 1 mm (#2398).
        let off = 98_684 + 190_476;
        assert_eq!(at("l"), [c[0] + w / 2 + off, c[1]]);
        assert_eq!(at("r"), [c[0] - w / 2 - off, c[1]]);
        // Turned 90°: its direction is up the board.
        assert_eq!(at("u"), [c[0], c[1] + w / 2 + off]);
        // Top: its centre is 0.585 of a height below its place, as
        // kicad-cli draws it (#2398; 25.B had half a height).
        assert_eq!(at("t"), [c[0], c[1] - h / 2 - 85_000]);
        // Mirrored: left runs leftward from its place, right rightward.
        assert_eq!(at("m"), [c[0] - w / 2 - off, c[1]]);
        assert_eq!(at("n"), [c[0] + w / 2 + off, c[1]]);
        // #1814: a text's own mirror is written only where it isn't its
        // layer's way: back silk mirrored (as KiCad writes it) and front
        // plain carry none.
        let flag = |uuid: &str| {
            let (_, g) = b
                .drawings
                .iter()
                .find(|(k, _)| k.key == format!("gr_text:{uuid}"))
                .unwrap();
            match &g.shape {
                Shape::Text { mirrored, .. } => *mirrored,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(flag("m"), None);
        assert_eq!(flag("c"), None);
        let items = [
            text("bp", "10 5", "").replace("F.SilkS", "B.SilkS"),
            text("fm", "10 5", "(justify mirror)"),
            fp_on("R1", "(path \"/u1\")", 30.0, 0.0, "F.Cu", "", 0.5),
        ]
        .join("\n");
        let (b, _, _, _) = map_items(&one_sheet(), &items).unwrap();
        let flag = |uuid: &str| {
            let (_, g) = b
                .drawings
                .iter()
                .find(|(k, _)| k.key == format!("gr_text:{uuid}"))
                .unwrap();
            match &g.shape {
                Shape::Text { mirrored, .. } => *mirrored,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(flag("bp"), Some(false), "unmirrored back silk");
        assert_eq!(flag("fm"), Some(true), "mirrored front silk");
    }

    /// #2052: KiCad's net 0 is no net: a through via on it is copper KiCad
    /// draws and drills.
    #[test]
    fn a_net_0_through_via_is_a_plated_hole_of_no_net() {
        let items = r#"
            (via (at 5 6) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (net 0) (uuid "v0"))
            (via (at 6 6) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (remove_unused_layers yes) (keep_end_layers yes) (net "") (uuid "v1"))
            (via (at 7 6) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (tenting none) (net 0) (uuid "v2"))
            (via (at 8 6) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (tenting front) (net 0) (uuid "v3"))
            (via (at 9 6) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (tenting (front no) (back none)) (net 0) (uuid "v4"))"#;
        let (b, _, _, notes) = map_items(&one_sheet(), items).unwrap();
        assert!(b.vias.is_empty());
        let hole = |u: &str| {
            let (net, h) = &b.holes[&Key::new("hole", u.to_owned())];
            assert!(net.is_none() && h.net.is_none());
            h.clone()
        };
        let plain = Hole {
            at: [5_000_000, -6_000_000],
            drill_nm: 200_000,
            plated: true,
            pad_nm: Some(500_000),
            net: None,
            unused: Default::default(),
            tented: true,
            mcad: None,
        };
        assert_eq!(hole("v0"), plain);
        assert_eq!(hole("v1").unused, crate::footprint::Unused::RemoveKeepEnds);
        let tents = ["v2", "v3", "v4"].map(|u| hole(u).tented);
        assert_eq!(tents, [false, true, true]);
        assert!(
            !notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "no_net"),
            "{notes:?}"
        );
        // One side alone: said, for the two that are.
        let one_side = notes
            .iter()
            .filter(|n| n.0.error.details["fields"] == serde_json::json!(["via.tenting"]))
            .count();
        assert_eq!(one_side, 2, "{notes:?}");
        // As wide as its drill: no copper is left, and the hole is kept.
        let (b, _, _, notes) = map_items(
            &one_sheet(),
            r#"(via (at 5 6) (size 0.4) (drill 0.4) (layers "F.Cu" "B.Cu") (tenting none) (net 0) (uuid "w"))"#,
        )
        .unwrap();
        let (_, h) = &b.holes[&Key::new("hole", "w")];
        assert_eq!((h.plated, h.pad_nm, h.drill_nm), (true, None, 400_000));
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["fields"] == serde_json::json!(["via.mask"]))
        );
    }

    #[test]
    fn a_net_0_via_that_isnt_a_uniform_through_via_is_left_out_and_said() {
        let items = r#"
            (via blind (at 5 6) (size 0.5) (drill 0.2) (layers "F.Cu" "In1.Cu") (net 0) (uuid "a"))
            (via micro (at 6 6) (size 0.5) (drill 0.2) (layers "F.Cu" "In1.Cu") (net 0) (uuid "b"))
            (via (at 7 6) (size 0.5) (drill 0.2) (layers "F.Cu" "In1.Cu") (net 0) (uuid "c"))
            (via (at 8 6) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (padstack (mode front_inner_back) (layer "Inner" (size 0.4)) (layer "B.Cu" (size 0.5))) (net 0) (uuid "d"))
            (via (at 9 6) (size 0.5) (layers "F.Cu" "B.Cu") (net 0) (uuid "e"))
            (via (at 9 7) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (net "Lost") (uuid "f"))"#;
        let (b, _, _, notes) = map_on(
            &one_sheet(),
            r#"(0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)"#,
            r#"(gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))"#,
            items,
            None,
        )
        .unwrap();
        assert!(b.vias.is_empty() && b.holes.is_empty(), "{:?}", b.holes);
        let left: Vec<&str> = notes
            .iter()
            .filter(|n| n.0.error.details["reason"] == "no_net")
            .filter_map(|n| n.0.error.details["item"].as_str())
            .collect();
        assert_eq!(left, ["a", "b", "c", "d", "e", "f"], "{notes:?}");
    }

    /// ryueda 25.B (#2052): every kind of graphic on copper is a drawing
    /// on its layer; what can't be is said, as dimensions are.
    #[test]
    fn copper_graphics_import_as_drawings_and_dimensions_are_said() {
        let on = |layer: &str, k: usize| {
            let s = format!(r#"(stroke (width 0.2) (type solid)) (layer "{layer}")"#);
            format!(
                r#"
            (gr_text "HI" (at 5 5 0) (layer "{layer}") (uuid "text{k}") (effects (font (size 1 1) (thickness 0.15))))
            (gr_line (start 1 1) (end 3 3) {s} (uuid "line{k}"))
            (gr_arc (start 1 5) (mid 2 6) (end 3 5) {s} (uuid "arc{k}"))
            (gr_circle (center 9 9) (end 10 9) {s} (fill yes) (uuid "circle{k}"))
            (gr_rect (start 11 1) (end 13 3) {s} (fill yes) (uuid "rect{k}"))
            (gr_poly (pts (xy 15 1) (xy 17 1) (xy 16 3)) {s} (fill yes) (uuid "polygon{k}"))"#
            )
        };
        let dims = r#"
            (dimension (type aligned) (layer "F.SilkS"))
            (dimension (type aligned) (layer "F.SilkS"))"#;
        let items = ["F.Cu", "In1.Cu", "B.Cu"]
            .iter()
            .enumerate()
            .map(|(k, l)| on(l, k))
            .collect::<String>()
            + dims;
        let four = r#"(0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)"#;
        let edge = r#"(gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))"#;
        let (b, _, _, notes) = map_on(&one_sheet(), four, edge, &items, None).unwrap();
        assert_eq!(b.drawings.len(), 18, "{:?}", b.drawings.keys());
        for (k, layer) in ["copper.top", "copper.in1", "copper.bottom"]
            .iter()
            .enumerate()
        {
            for kind in ["text", "line", "arc", "circle", "rect", "polygon"] {
                let (_, d) = b
                    .drawings
                    .iter()
                    .find(|(key, _)| key.key.ends_with(&format!(":{kind}{k}")))
                    .unwrap_or_else(|| panic!("{kind} on {layer}"));
                assert_eq!(d.layer, *layer);
                assert_eq!(serde_json::to_value(d).unwrap()["type"], kind);
            }
        }
        let said = |notes: &[Note], reason: &str| -> Vec<String> {
            notes
                .iter()
                .filter(|n| n.0.error.details["reason"] == reason)
                .map(|n| n.0.error.details["item"].as_str().unwrap().to_owned())
                .collect()
        };
        assert!(said(&notes, "copper_graphic").is_empty(), "{notes:?}");
        // A dimension is still left out: one note for both.
        assert_eq!(said(&notes, "not_held"), ["dimension"], "{notes:?}");
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.message.contains("2 left out")),
            "{notes:?}"
        );
        // A knockout, a layer the board lacks, several layers at once and a
        // shape that can't be drawn are left out and said; one with a net
        // of its own is kept without it.
        let (b, _, _, notes) = map_items(
            &one_sheet(),
            r#"
            (gr_text "KO" (at 5 5 0) (layer "F.Cu" knockout) (uuid "ko") (effects (font (size 1 1) (thickness 0.15))))
            (gr_line (start 1 1) (end 3 3) (layer "In1.Cu") (stroke (width 0.2) (type solid)) (uuid "in"))
            (gr_line (start 1 1) (end 3 3) (layer "*.Cu") (stroke (width 0.2) (type solid)) (uuid "all"))
            (gr_text_box "B" (start 1 1) (end 3 3) (layer "F.Cu") (uuid "box"))
            (gr_circle (center 9 9) (end 9 9) (layer "F.Cu") (stroke (width 0.2) (type solid)) (uuid "dot"))
            (gr_line (start 1 1) (end 3 3) (layer "F.Cu") (stroke (width 0.2) (type solid)) (net 1) (uuid "net"))"#,
        )
        .unwrap();
        assert_eq!(b.drawings.len(), 1);
        assert_eq!(
            said(&notes, "copper_graphic"),
            ["ko", "in", "all", "box", "dot"]
        );
        let net: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.details["fields"][0] == "graphic.net")
            .collect();
        assert_eq!(net.len(), 1, "{notes:?}");
        assert_eq!(net[0].0.error.code, Code::ImportIgnored);
        assert_eq!(net[0].0.error.details["item"], "net");
        assert_eq!(net[0].0.error.details["net"], "A");
    }

    #[test]
    fn a_turned_parts_designator_stays_readable() {
        // GB-CART256K-A's C4: the footprint at 180°, its reference at 180°
        // as KiCad writes it (the board's frame). KiCad draws footprint
        // text readable, and the designer's Gerbers show C4 upright;
        // ryueda drew it upside down (ryueda 11.F, round gate-kicad-1).
        let turned = fp_on("R10", "(path \"/sa/u10\")", 10.0, 180.0, "F.Cu", "", 0.5)
            .replace("(at 0 -1 0)", "(at 0 -1 180)")
            .replace("(at 0 1 0)", "(at 0 1 180)");
        let upright = fp_on("R11", "(path \"/sb/u10\")", 20.0, 0.0, "F.Cu", "", 0.5);
        let items = [turned, upright].join("\n");
        let (b, _, library, _) = map_items(&crate::kicad::hier::tests::demo(), &items).unwrap();
        for (k, pl) in &b.placements {
            // One body: the fields aren't part of it.
            let fp = &library.footprints["Lib R"];
            for (over, held) in [
                (&pl.fields.reference, &fp.footprint.fields.reference),
                (&pl.fields.value, &fp.footprint.fields.value),
            ] {
                let rel = over
                    .as_ref()
                    .and_then(|o| o.rotation_mdeg)
                    .or(held.as_ref().map(|f| f.rotation_mdeg))
                    .unwrap();
                let abs = (pl.rotation_mdeg + rel).rem_euclid(360_000);
                assert!(
                    !(90_000 < abs && abs <= 270_000),
                    "{:?}: reads at {abs} mdeg",
                    k
                );
            }
        }
    }

    /// #2398: parts of one footprint keep one footprint however their
    /// designators are called and turned; each part says where its own
    /// goes. A user text on silkscreen that KiCad turns upright does make
    /// a footprint of its own, and one on the Fab layer doesn't: it stays
    /// as the footprint has it.
    #[test]
    fn justified_designators_split_no_footprint() {
        let part = |r: &str, path: &str, x: f64, turn: f64, layer: &str| {
            fp_on(r, &format!("(path \"{path}\")"), x, turn, "F.Cu", "", 0.5).replace(
                "(attr smd",
                &format!(
                    "(fp_text user \"T\" (at 0 2 {turn}) (layer \"{layer}\") (uuid \"x{r}\") (effects (font (size 1 1) (thickness 0.15)) (justify left))) (attr smd"
                ),
            )
            .replace("(at 0 -1 0)", &format!("(at 0 -1 {turn})"))
            .replace("0.5 0) (size", &format!("0.5 0 {turn}) (size"))
            .replacen(
                "(effects (font (size 1 1) (thickness 0.15)))",
                "(effects (font (size 1 1) (thickness 0.15)) (justify left bottom))",
                1,
            )
        };
        for (layer, footprints) in [("F.Fab", 1), ("F.SilkS", 2)] {
            let items = [
                part("R10", "/sa/u10", 10.0, 0.0, layer),
                part("R11111", "/sb/u10", 20.0, 180.0, layer),
            ]
            .join("\n");
            let (b, _, library, _) = map_items(&crate::kicad::hier::tests::demo(), &items).unwrap();
            let n = library
                .footprints
                .keys()
                .filter(|k| k.starts_with("Lib R"))
                .count();
            assert_eq!(n, footprints, "{layer}: {:?}", library.footprints.keys());
            let at: Vec<_> = b
                .placements
                .values()
                .map(|p| {
                    let r = p.fields.reference.as_ref().unwrap();
                    (p.rotation_mdeg, r.rotation_mdeg.unwrap(), r.at.unwrap())
                })
                .collect();
            let long = |t: &str| {
                crate::board::text::drawn_width(t, kfp::char_width(1_000_000)) / 2
                    + 98_684
                    + 190_476
            };
            // Both read rightward from their places on the board.
            assert!(at.contains(&(0, 0, [long("R10"), 1_585_000])), "{at:?}");
            assert!(
                at.contains(&(180_000, 180_000, [-long("R11111"), 1_000_000 - 585_000])),
                "{at:?}"
            );
        }
    }

    #[test]
    fn each_occurrence_is_placed_bottom_and_turned_ones_too_a_second_body_noted() {
        // R10 in `chan`, placed under sheet A on top and under B on the
        // bottom, turned and with larger pads: two placements, two
        // footprints, and the component's library footprint the first.
        let items = [
            fp_on("R10", "(path \"/sa/u10\")", 10.0, 0.0, "F.Cu", "", 0.5),
            fp_on("R11", "(path \"/sb/u10\")", 20.0, 90.0, "B.Cu", "", 0.6),
        ]
        .join("\n");
        let (b, _, library, notes) = map_items(&crate::kicad::hier::tests::demo(), &items).unwrap();
        assert_eq!(b.placements.len(), 2, "{:?}", b.placements.keys());
        let sb = b
            .placements
            .iter()
            .find(|(k, _)| k[0].key.ends_with(":sb"))
            .unwrap()
            .1;
        assert_eq!(sb.side, PlacementSide::Bottom);
        assert_eq!(sb.at, [20_000_000, -10_000_000]);
        // KiCad's angle on the bottom is seen from the top; ryueda's
        // placement turns the part as seen from its own side.
        assert_eq!(sb.rotation_mdeg, 270_000);
        let sa = b
            .placements
            .iter()
            .find(|(k, _)| k[0].key.ends_with(":sa"))
            .unwrap()
            .1;
        assert_eq!((sa.side, sa.rotation_mdeg), (PlacementSide::Top, 0));
        assert!(library.footprints.contains_key("Lib R"));
        assert!(library.footprints.contains_key("Lib R 2"));
        let why: Vec<_> = notes
            .iter()
            .map(|n| n.0.error.details["reason"].clone())
            .collect();
        assert!(
            why.contains(&serde_json::json!("footprint_per_occurrence")),
            "{notes:?}"
        );
    }

    /// KiCad 9's via padstack and unused layers on a four-layer board
    /// (ryueda 22.B, #1402): named layers keep their sizes, `Inner` is
    /// every inner layer of the via's span.
    #[test]
    fn a_vias_padstack_and_unused_layers_are_read() {
        let r1 = fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5);
        let vias = r#"(via (at 10 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu")
              (remove_unused_layers yes) (keep_end_layers yes) (zone_layer_connections "In1.Cu")
              (padstack (mode custom) (layer "In1.Cu" (size 0.45)) (layer "In2.Cu" (size 0.5)))
              (net 1) (uuid "v1"))
            (via (at 20 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu")
              (padstack (mode front_inner_back) (layer "Inner" (size 0.4)))
              (net 1) (uuid "v2"))"#;
        let (b, _, _, _) = map_on(
            &one_sheet(),
            r#"(0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)"#,
            r#"(gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))"#,
            &format!("{r1}{vias}"),
            None,
        )
        .unwrap();
        let via = |u: &str| &b.vias[&Key::new("via", u)].1;
        let v1 = via("v1");
        assert_eq!(v1.unused, crate::footprint::Unused::RemoveKeepEnds);
        assert_eq!(
            v1.layers,
            BTreeMap::from([
                (CopperLayer::Inner(1), 450_000),
                (CopperLayer::Inner(2), 500_000)
            ])
        );
        let v2 = via("v2");
        assert_eq!(v2.unused, crate::footprint::Unused::Keep);
        assert_eq!(
            v2.layers,
            BTreeMap::from([
                (CopperLayer::Inner(1), 400_000),
                (CopperLayer::Inner(2), 400_000)
            ])
        );
    }

    #[test]
    fn copper_on_a_layer_the_stackup_lacks_is_refused() {
        let track =
            r#"(segment (start 1 1) (end 2 1) (width 0.25) (layer "In1.Cu") (net 1) (uuid "t"))"#;
        let e = map_items(&one_sheet(), track).unwrap_err();
        assert_eq!(e.code, Code::KicadUnreadable, "{e:?}");
        let r1 = fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5);
        let via = r#"(via blind (at 5 5) (size 0.6) (drill 0.3) (layers "In1.Cu" "B.Cu") (net 1) (uuid "v"))"#;
        let e = map_items(&one_sheet(), &format!("{r1}{via}")).unwrap_err();
        assert_eq!(e.code, Code::KicadUnreadable, "{e:?}");
    }

    #[test]
    fn a_footprints_edge_cut_closing_the_outline_leaves_the_footprint() {
        // The board's left side has a gap at y 9..11 (KiCad's y down); R1,
        // at (10, 10), draws the line at local x -10 that closes it, as an
        // edge-launch connector does.
        let edges = r#"(gr_line (start 0 0) (end 40 0) (layer "Edge.Cuts"))
          (gr_line (start 40 0) (end 40 20) (layer "Edge.Cuts"))
          (gr_line (start 40 20) (end 0 20) (layer "Edge.Cuts"))
          (gr_line (start 0 20) (end 0 11) (layer "Edge.Cuts"))
          (gr_line (start 0 9) (end 0 0) (layer "Edge.Cuts"))"#;
        let r1 = fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5).replace(
            "(attr smd )",
            r#"(attr smd ) (fp_line (start -10 -1) (end -10 1) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts") (uuid "e1"))"#,
        );
        assert!(r1.contains("Edge.Cuts"), "{r1}");
        let (b, _, library, notes) = map_edged(&one_sheet(), edges, &r1).unwrap();
        assert_eq!(b.outline.edges.len(), 6, "{:?}", b.outline);
        let fp = &library.footprints["Lib R"].footprint;
        assert!(fp.graphics.values().all(|g| g.layer != "edge"), "{fp:?}");
        assert_eq!(reasons(&notes, "R1"), ["edge_in_outline"], "{notes:?}");
    }

    #[test]
    fn a_rule_sets_width_is_no_stricter_than_the_tracks_kicad_accepted() {
        // GB-CART256K-A: Default's router width 0.32 mm, KiCad's minimum
        // 0.2 mm, tracks of 0.2 mm on nets of no class.
        let pf = super::super::project::read(
            r#"{"board": {"design_settings": {"rules": {"min_track_width": 0.2}}},
                "net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.32}]}}"#,
        )
        .unwrap();
        let edges = r#"(gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))"#;
        let track = |w: &str| {
            format!(
                r#"{r1} (segment (start 9.5 10) (end 5 10) (width {w}) (layer "F.Cu") (net 1) (uuid "t1"))"#,
                r1 = fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5)
            )
        };
        let (b, _, _, notes) = map_with(&one_sheet(), edges, &track("0.2"), Some(&pf)).unwrap();
        assert_eq!(b.rules.track_width_nm, Some(200_000));
        let n: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.details["reason"] == "narrower_tracks")
            .collect();
        assert_eq!(n.len(), 1, "{notes:?}");
        assert_eq!(n[0].0.error.details["track"], "t1");
        assert_eq!(n[0].0.error.details["kicad_nm"], 320_000);
        let (b, _, _, notes) = map_with(&one_sheet(), edges, &track("0.32"), Some(&pf)).unwrap();
        assert_eq!(b.rules.track_width_nm, Some(320_000));
        assert!(
            notes
                .iter()
                .all(|n| n.0.error.details["reason"] != "narrower_tracks")
        );
        // A track under KiCad's own minimum doesn't take the rule below it.
        let (b, _, _, _) = map_with(&one_sheet(), edges, &track("0.15"), Some(&pf)).unwrap();
        assert_eq!(b.rules.track_width_nm, Some(200_000));
    }

    /// #2385: DRC holds a pair to its pair width, which KiCad's DRC never
    /// judges: it is lowered to the narrowest track of a pair, and never
    /// under what KiCad's DRC asks of any track.
    #[test]
    fn a_pairs_width_is_no_more_than_its_narrowest_track() {
        use crate::board::rules::{PairRule, RuleSet};
        use crate::conn::Polarity;
        let key = |n: &str| Key::new("net", n);
        let net = |n: &str, class: Option<&str>, pair: Option<(&str, Polarity)>| {
            let net = model::Net {
                name: n.to_owned(),
                class: class.map(str::to_owned),
                pair: pair.map(|(o, p)| (key(o), p)),
                impedance: None,
            };
            (key(n), net)
        };
        let block = model::Block {
            nets: BTreeMap::from([
                net("DP", Some("usb"), Some(("DN", Polarity::P))),
                net("DN", Some("usb"), Some(("DP", Polarity::N))),
                net("VBUS", Some("usb"), None),
                net("CP", None, Some(("CN", Polarity::P))),
                net("CN", None, Some(("CP", Polarity::N))),
            ]),
            ..Default::default()
        };
        let design = model::Design {
            name: "d".into(),
            root: Key::new("sheet", "r"),
            blocks: BTreeMap::from([(Key::new("sheet", "r"), block)]),
            rails: BTreeSet::new(),
            classes: BTreeMap::new(),
            harnesses: BTreeMap::new(),
        };
        let drawn = |net: &str, width: i64| Drawn {
            net: net.into(),
            layer: "top".into(),
            width,
            uuid: format!("{net}{width}"),
            track: Track::straight(String::new(), CopperLayer::Top, width, vec![[0, 0], [1, 0]]),
        };
        let set = |w: i64| RuleSet {
            pair: Some(PairRule {
                width_nm: Some(w),
                ..PairRule::default()
            }),
            ..RuleSet::default()
        };
        let run = |tracks: &[Drawn], floor: i64| {
            let (mut d, mut c) = (set(200), BTreeMap::from([("usb".to_owned(), set(300))]));
            let mut notes = Vec::new();
            pair_widths(&design, tracks, |_| floor, &mut d, &mut c, "b", &mut notes);
            let w = |r: &RuleSet| r.pair.unwrap().width_nm.unwrap();
            let why: Vec<_> = notes
                .iter()
                .map(|n| n.0.error.details["reason"].as_str().unwrap().to_owned())
                .collect();
            (w(&d), w(&c["usb"]), why)
        };
        // As wide as the rule, or a net of no pair narrower: kept.
        let kept = [drawn("DP", 300), drawn("VBUS", 100), drawn("CN", 250)];
        assert_eq!(run(&kept, 0), (200, 300, vec![]));
        // Each set by its own pairs' tracks.
        let narrow = [drawn("DP", 300), drawn("DN", 150), drawn("CN", 180)];
        let both = vec!["narrower_tracks".to_owned(); 2];
        assert_eq!(run(&narrow, 0), (180, 150, both.clone()));
        // Never under what KiCad asks of any track, drawn or not.
        assert_eq!(run(&narrow[1..2], 170), (200, 170, both[..1].to_vec()));
        assert_eq!(run(&[], 250), (250, 300, vec!["under_rule".to_owned()]));
    }

    #[test]
    fn teardrops_and_empty_texts_are_left_out_and_said() {
        let r1 = fp_on("R1", "(path \"/u1\")", 10.0, 0.0, "F.Cu", "", 0.5).replace(
            "(attr smd )",
            r#"(attr smd ) (fp_text user "" (at 0 2 0) (layer "F.Fab") (uuid "x1") (effects (font (size 1 1) (thickness 0.15))))"#,
        );
        let items = format!(
            r#"{r1}
            (zone (net 2) (net_name "B") (layer "F.Cu") (uuid "td") (attr (teardrop (type padvia)))
              (connect_pads yes (clearance 0)) (min_thickness 0.0254)
              (polygon (pts (xy 9 9) (xy 11 9) (xy 11 11))))
            (zone (net 2) (net_name "B") (layer "F.Cu") (uuid "z0")
              (connect_pads yes (clearance 0)) (min_thickness 0.2)
              (polygon (pts (xy 1 1) (xy 9 1) (xy 9 9) (xy 1 9))))"#
        );
        let (b, _, library, notes) = map_items(&one_sheet(), &items).unwrap();
        assert_eq!(reasons(&notes, "td"), ["teardrop"]);
        assert_eq!(b.pours.len(), 1, "the teardrop isn't a pour");
        let (_, p) = b.pours.values().next().unwrap();
        assert_eq!(p.clearance_nm, None, "a clearance of 0 is the net's");
        let fp = &library.footprints["Lib R"].footprint;
        assert!(
            fp.graphics
                .values()
                .all(|g| !matches!(&g.shape, Shape::Text { text, .. } if text.is_empty())),
            "{fp:?}"
        );
        assert_eq!(reasons(&notes, "R1"), ["empty_text"]);
    }

    #[test]
    fn a_footprint_naming_a_unit_away_from_its_parts_sheet_is_placed_at_the_part() {
        // U1's unit 1 (its home) on sheet A, unit 2 on sheet B; KiCad's
        // footprint path names unit 2's symbol, under B (osm-l-bmc-som's
        // U2, lpddr4-test-board's).
        use crate::kicad::hier::tests::{LIB2, unit};
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB2}
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "a.kicad_sch" (at 0 0 0)))
              (sheet (at 100 60) (size 20 10) (uuid "sb")
                (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "b.kicad_sch" (at 0 0 0))))"#
        );
        let a = format!(
            r#"(kicad_sch (version 20250114) (uuid "a") {LIB2} {u})"#,
            u = unit("U1", "q1", 1, 50.0, 50.0, &[("/r/sa", "U1")])
        );
        let b = format!(
            r#"(kicad_sch (version 20250114) (uuid "b") {LIB2} {u})"#,
            u = unit("U1", "q2", 2, 80.0, 50.0, &[("/r/sb", "U1")])
        );
        let f = files(&[
            ("demo.kicad_sch", root),
            ("a.kicad_sch", a),
            ("b.kicad_sch", b),
        ]);
        let fp = fp_on("U1", "(path \"/sb/q2\")", 10.0, 0.0, "F.Cu", "", 0.5);
        let (b, _, _, _) = map_items(&f, &fp).unwrap();
        let keys: Vec<&Vec<Key>> = b.placements.keys().collect();
        assert_eq!(
            keys,
            [&vec![
                Key::new("instance", "demo.kicad_sch:sa"),
                Key::new("component", "a.kicad_sch:q1"),
            ]],
            "U1 lives on A, its home"
        );
    }

    #[test]
    fn a_pads_polygon_is_tidied_of_kicads_repeats_and_spikes() {
        // p12: closed by repeating its first point.
        let p = tidy(&[[0, 0], [10, 0], [10, 5], [0, 5], [0, 0]]);
        assert_eq!(p, [[0, 0], [10, 0], [10, 5], [0, 5]]);
        assert!(crate::footprint::simple(&p));
        // p5: and running back over its first edge before closing.
        let p = tidy(&[
            [432_210, 0],
            [-436_000, 0],
            [-436_000, 270_000],
            [540_000, 108_000],
            [432_000, 0],
            [432_210, 0],
        ]);
        assert!(crate::footprint::simple(&p), "{p:?}");
        assert_eq!(p.len(), 4, "{p:?}");
        // A point on a straight run stays (the outline runs on through it).
        let p = tidy(&[[0, 0], [5, 0], [10, 0], [10, 5], [0, 5]]);
        assert_eq!(p.len(), 5);
    }

    #[test]
    fn a_boards_empty_text_is_left_out_and_said() {
        let items = r#"(gr_text "" (at 5 5 0) (layer "F.SilkS") (uuid "e0") (effects (font (size 1 1) (thickness 0.15))))"#;
        let (b, _, _, notes) = map_items(&one_sheet(), items).unwrap();
        assert!(b.drawings.is_empty());
        assert_eq!(reasons(&notes, "e0"), ["empty_text"]);
    }

    #[test]
    fn filled_and_capped_vias_let_filled_vias_into_pads() {
        // ryueda 23.C (#1709, plan 1561 Decision 4, Q2219): the setup's
        // filling and capping, or every via's own, is `filled`.
        use crate::board::rules::ViaInPad;
        let edges = r#"(gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))"#;
        let via = |extra: &str| {
            format!(
                r#"(via (at 5 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") {extra} (net 1) (uuid "v1"))"#
            )
        };
        let setup = r#"(setup (capping yes) (filling yes))"#;
        let (b, ..) = map_edged(&one_sheet(), edges, &format!("{setup} {}", via(""))).unwrap();
        assert_eq!(b.rules.via_in_pad, Some(ViaInPad::Filled));
        assert_eq!(
            b.preset.via_in_pad,
            crate::board::preset::ViaInPadOffer::FilledCapped
        );
        let (b, ..) = map_edged(&one_sheet(), edges, &via("(capping yes) (filling yes)")).unwrap();
        assert_eq!(b.rules.via_in_pad, Some(ViaInPad::Filled));
        let setup = r#"(setup (capping no) (filling yes))"#;
        let (b, ..) = map_edged(&one_sheet(), edges, &format!("{setup} {}", via(""))).unwrap();
        assert_eq!(b.rules.via_in_pad, None);
    }
}
