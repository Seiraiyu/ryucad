//! A board as `ryu-ipc2581`'s input (ryueda 9.A, design 1037): the kept
//! shapes' layers as the Gerber package draws them (copper with nets and
//! pins, masks, paste, silk), the effective outline as the profile, the
//! stackup, a package per footprint placed, a component per placed and
//! populated occurrence, the BOM's lines, and the drill files' holes by
//! span.

use super::load::BoardFiles;
use super::occ::Occ;
use super::shapes::{BoardShapes, HoleOf};
use crate::error::Result;
use crate::footprint::Footprint;
use ryu_board::geom::{Place, Point, Rect, Region};
use ryu_board::model::Polarity;
use ryu_board::shape::{Piece, Shape};
use ryu_copper::layout::HoleShape;
use ryu_ipc2581 as ipc;
use ryupdm::lines::Line;
use std::collections::{BTreeMap, BTreeSet};

/// The board `id` (its file `file`, its kept shapes `s`, its design's
/// occurrences and BOM lines) as one IPC-2581 step named `name`.
#[allow(clippy::too_many_arguments)]
pub fn board(
    id: &str,
    name: &str,
    file: &super::file::Board,
    presets: &super::preset::Presets,
    b: &BoardFiles,
    s: &BoardShapes,
    occs: &[Occ],
    lines: &[Line],
    time: &str,
    capped: &BTreeSet<String>,
) -> Result<ipc::Board> {
    let n = s.n();
    // Copper layers by the names ryueda's commands give them: `top`,
    // `in1`, …, `bottom`.
    let names: Vec<String> = super::stackup::names(n)
        .into_iter()
        .map(|l| l.trim_start_matches("copper.").to_owned())
        .collect();
    let mut layers = Vec::new();
    for (l, layer) in names.iter().enumerate() {
        let side = if l == 0 {
            ipc::Side::Top
        } else if l + 1 == n {
            ipc::Side::Bottom
        } else {
            ipc::Side::Internal
        };
        let items = super::fab::copper(id, s, l)
            .into_iter()
            .map(|it| ipc::Item {
                usage: match it.function.as_deref() {
                    Some("ViaPad") => ipc::Usage::Via,
                    Some("ComponentPad" | "SMDPad,CuDef") => ipc::Usage::Termination,
                    _ => ipc::Usage::None,
                },
                net: it.net,
                pin: it.pad,
                shape: it.shape,
            })
            .collect();
        layers.push(ipc::Layer {
            name: layer.clone(),
            function: ipc::Function::Signal,
            side,
            items,
        });
    }
    for (layer, function, side) in [
        ("mask.top", ipc::Function::SolderMask, ipc::Side::Top),
        ("mask.bottom", ipc::Function::SolderMask, ipc::Side::Bottom),
        ("paste.top", ipc::Function::SolderPaste, ipc::Side::Top),
        (
            "paste.bottom",
            ipc::Function::SolderPaste,
            ipc::Side::Bottom,
        ),
        ("silk.top", ipc::Function::Silkscreen, ipc::Side::Top),
        ("silk.bottom", ipc::Function::Silkscreen, ipc::Side::Bottom),
    ] {
        let items = super::fab::plain(s, layer)
            .into_iter()
            .map(|it| ipc::Item {
                shape: it.shape,
                ..ipc::Item::default()
            })
            .collect();
        layers.push(ipc::Layer {
            name: layer.into(),
            function,
            side,
            items,
        });
    }
    let profile = s
        .outline
        .parts
        .iter()
        .find_map(|p| match (&p.piece, p.polarity) {
            (Piece::Region(r), Polarity::Positive) => Some(r.clone()),
            _ => None,
        });
    let placed = placed(occs, b);
    let mpn = mpns(lines);
    Ok(ipc::Board {
        name: name.to_owned(),
        time: time.to_owned(),
        profile,
        layers,
        stackup: stackup(&super::stackup::of(presets, file), &names),
        packages: packages(&placed),
        components: components(&placed, &mpn),
        bom: bom(lines),
        drills: drills(s, &names, capped),
    })
}

/// A placed occurrence with its footprint and placement.
struct Placed<'a> {
    occ: &'a Occ<'a>,
    footprint: &'a Footprint,
    at: [i64; 2],
    rotation_mdeg: i64,
    bottom: bool,
}

fn placed<'a>(occs: &'a [Occ<'a>], b: &BoardFiles) -> Vec<Placed<'a>> {
    // Do-not-populate parts are placed too: their footprints are on the
    // board, and their RefDes says they aren't fitted.
    let mut out: Vec<Placed> = occs
        .iter()
        .filter_map(|o| {
            let f = o.footprint?;
            let p = b
                .placements
                .get(&o.reference)
                .and_then(|p| p.item.as_ref().ok())?;
            Some(Placed {
                occ: o,
                footprint: f,
                at: p.at,
                rotation_mdeg: i64::from(ryu_board::geom::Mdeg::new(p.rotation_mdeg).get()),
                bottom: !p.side.is_top(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.occ.label().cmp(b.occ.label()));
    out
}

/// A package's name: its footprint's reference (`lib/<alias>/footprint/<id>`).
fn package_name(o: &Occ) -> String {
    o.footprint_ref
        .clone()
        .unwrap_or_else(|| o.reference.clone())
}

fn rect_region(r: Rect) -> Option<Region> {
    let p = [
        r.min,
        Point::new(r.max.x, r.min.y),
        r.max,
        Point::new(r.min.x, r.max.y),
    ];
    ryu_board::geom::Contour::new(
        (0..4)
            .map(|i| ryu_board::geom::Edge::line(p[i], p[(i + 1) % 4]))
            .collect(),
    )
    .ok()
    .map(Region::solid)
}

/// Each footprint placed, once: its courtyard (else its pads' box) and
/// its numbered pads in its own frame, each pad's copper about its place.
fn packages(placed: &[Placed]) -> Vec<ipc::Package> {
    let mut by: BTreeMap<String, &Footprint> = BTreeMap::new();
    for p in placed {
        by.entry(package_name(p.occ)).or_insert(p.footprint);
    }
    by.into_iter()
        .filter_map(|(name, f)| {
            let mut pins = Vec::new();
            for pad in f.pads.values() {
                // A package's pin is its footprint's land, its top's
                // shape; a stack's copper per layer is in the layers'
                // features (ryueda 22.B: no PadStackDef, question 1961).
                let (Some(number), Ok(copper)) = (&pad.number, super::pad::copper(pad)) else {
                    continue;
                };
                let at = Point::new(pad.at[0], pad.at[1]);
                let back = Place {
                    at: Point::new(-at.x, -at.y),
                    ..Place::default()
                };
                let (top, bottom, _) = super::pad::copper_sides(pad);
                pins.push(ipc::Pin {
                    number: number.clone(),
                    through: top && bottom,
                    at,
                    shape: copper.placed(&back, Polarity::Positive),
                });
            }
            pins.sort_by(|a, b| a.number.cmp(&b.number));
            let court: Vec<_> = f
                .graphics
                .values()
                .filter(|g| g.layer == "courtyard.top")
                .collect();
            let outline = super::courtyard::of_graphics(&court)
                .and_then(|(s, _)| first_region(&s))
                .or_else(|| {
                    pins.iter()
                        .filter_map(|p| {
                            p.shape.bounds().map(|b| {
                                Rect::new(
                                    Point::new(b.min.x + p.at.x, b.min.y + p.at.y),
                                    Point::new(b.max.x + p.at.x, b.max.y + p.at.y),
                                )
                            })
                        })
                        .reduce(Rect::union)
                        .and_then(rect_region)
                })?;
            Some(ipc::Package {
                name,
                outline,
                pins,
            })
        })
        .collect()
}

fn first_region(s: &Shape) -> Option<Region> {
    s.parts.iter().find_map(|p| match &p.piece {
        Piece::Region(r) => Some(r.clone()),
        _ => None,
    })
}

/// Each designator's MPN, from the BOM's lines.
fn mpns(lines: &[Line]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for l in lines {
        let Some(mpn) = l.columns.get("mpn").filter(|m| !m.is_empty()) else {
            continue;
        };
        for r in refdes(l) {
            out.insert(r, mpn.clone());
        }
    }
    out
}

fn refdes(l: &Line) -> Vec<String> {
    l.columns
        .get("refdes")
        .map(|r| {
            r.split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn components(placed: &[Placed], mpn: &BTreeMap<String, String>) -> Vec<ipc::Component> {
    placed
        .iter()
        .map(|p| {
            let refdes = p.occ.label().to_owned();
            let part = mpn
                .get(&refdes)
                .cloned()
                .or_else(|| p.occ.value.clone().filter(|v| !v.is_empty()))
                .unwrap_or_else(|| package_name(p.occ));
            ipc::Component {
                package: package_name(p.occ),
                part,
                at: Point::new(p.at[0], p.at[1]),
                rotation_mdeg: p.rotation_mdeg,
                bottom: p.bottom,
                through: p
                    .footprint
                    .pads
                    .values()
                    .any(|pad| matches!(pad.kind, crate::footprint::PadKind::Through)),
                populate: !p.occ.dnp,
                nets: p
                    .occ
                    .nets
                    .iter()
                    .map(|(pin, net)| (pin.clone(), net.clone()))
                    .collect(),
                refdes,
            }
        })
        .collect()
}

fn bom(lines: &[Line]) -> Vec<ipc::BomLine> {
    lines
        .iter()
        .map(|l| ipc::BomLine {
            key: l.key.clone(),
            refdes: refdes(l),
            value: l.columns.get("value").cloned().unwrap_or_default(),
            mpn: l.columns.get("mpn").cloned().unwrap_or_default(),
        })
        .collect()
}

fn stackup(st: &super::stackup::Stackup, names: &[String]) -> Vec<ipc::StackLayer> {
    let mut copper = names.iter();
    let mut k = 0;
    st.layers
        .iter()
        .map(|l| match l {
            super::stackup::StackLayer::Copper { thickness_nm, .. } => ipc::StackLayer::Copper {
                layer: copper.next().cloned().unwrap_or_default(),
                thickness: *thickness_nm,
            },
            super::stackup::StackLayer::Dielectric {
                thickness_nm,
                material,
                er_ppm,
                loss_ppm,
                ..
            } => {
                k += 1;
                ipc::StackLayer::Dielectric {
                    name: format!("dielectric.{k}"),
                    thickness: *thickness_nm,
                    material: material.clone(),
                    er_ppm: *er_ppm,
                    loss_ppm: *loss_ppm,
                }
            }
        })
        .collect()
}

/// The holes by drill file, named as the Excellon files are: plated
/// through the board (`drill.pth`), each other via span
/// (`drill.pth-l<a>-l<b>`), and unplated (`drill.npth`).
fn drills(s: &BoardShapes, names: &[String], capped: &BTreeSet<String>) -> Vec<ipc::DrillLayer> {
    let n = s.n();
    let whole = (0, n - 1);
    let mut by: BTreeMap<(u8, usize, usize), Vec<ipc::Hole>> = BTreeMap::new();
    for h in &s.holes {
        // ryueda 16.F: a back-drill, non-plated, over the span it strips.
        if let (Some(((a, b), d)), HoleShape::Round { at, .. }) = (h.backdrilled, &h.shape) {
            by.entry((3, a, b)).or_default().push(ipc::Hole {
                at: *at,
                to: None,
                diameter: d,
                plated: false,
                via: false,
                capped: false,
            });
        }
        let (at, to, diameter) = match &h.shape {
            HoleShape::Round { at, d } => (*at, None, *d),
            HoleShape::Slot { a, b, d } => (*a, Some(*b), *d),
        };
        let key = match (h.plated, h.span == whole) {
            (true, true) => (0, whole.0, whole.1),
            (true, false) => (1, h.span.0, h.span.1),
            (false, _) => (2, whole.0, whole.1),
        };
        let capped_via = match &h.of {
            HoleOf::Via(id) => capped.contains(id.as_str()),
            _ => false,
        };
        by.entry(key).or_default().push(ipc::Hole {
            at,
            to,
            diameter,
            plated: h.plated,
            via: matches!(h.of, HoleOf::Via(_)),
            capped: capped_via,
        });
    }
    by.into_iter()
        .map(|((kind, a, b), holes)| {
            // A back-drill's span runs from the surface it is drilled
            // from to its deepest layer.
            let (from, to) = if kind == 3 && b == n - 1 {
                (b, a)
            } else {
                (a, b)
            };
            ipc::DrillLayer {
                name: match kind {
                    0 => "drill.pth".to_owned(),
                    1 => format!("drill.pth-l{}-l{}", a + 1, b + 1),
                    3 => format!("drill.backdrill-l{}-l{}", a + 1, b + 1),
                    _ => "drill.npth".to_owned(),
                },
                from: names[from].clone(),
                to: names[to].clone(),
                holes,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_board_becomes_a_step_with_every_part_net_and_layer() {
        let (_dir, p, id) = crate::board::shapes::tests::placed();
        let b = &p.boards[&id];
        let file = crate::board::cmd::board_of(b).unwrap();
        let s = crate::board::shapes::build(&p, b).unwrap();
        let (_, occs) = crate::board::occ::occurrences(&p, &file.design).unwrap();
        let ipc = board(
            id.as_str(),
            &file.name,
            file,
            &p.presets,
            b,
            &s,
            &occs,
            &[],
            "2026-11-30T00:00:00Z",
            &BTreeSet::new(),
        )
        .unwrap();
        let placed: std::collections::BTreeSet<&str> =
            s.pads.iter().map(|p| p.occurrence.as_str()).collect();
        assert_eq!(ipc.components.len(), placed.len());
        assert_eq!(
            ipc.layers
                .iter()
                .filter(|l| l.function == ipc::Function::Signal)
                .count(),
            2
        );
        assert!(ipc.profile.is_some());
        assert!(!ipc.packages.is_empty());
        assert!(ipc.packages.iter().all(|p| !p.pins.is_empty()));
        let sw = crate::board::export::ipc_software("t");
        let text = ryu_ipc2581::write(&ipc, &sw).unwrap();
        if let Ok(path) = std::env::var("RYUEDA_IPC2581_DUMP") {
            std::fs::write(path, &text).unwrap();
        }
        let back = ryu_ipc2581::read::read(&text).unwrap();
        let pads = s.pads.iter().filter(|p| p.top).count();
        let sets = back.features["top"].len();
        assert!(sets >= pads, "{sets} sets for {pads} pads");
        // Every pin of every net names a component the file places.
        let refs: std::collections::BTreeSet<&str> =
            ipc.components.iter().map(|c| c.refdes.as_str()).collect();
        for pins in back.nets.values() {
            assert!(pins.iter().all(|(r, _)| refs.contains(r.as_str())));
        }
    }

    #[test]
    fn a_footprints_copper_graphic_is_a_netless_set_on_its_layer() {
        // A board drawing's copper is written the same (ryueda 25.B).
        let line = r#"{"end":[3000000,1000000],"format":1,"kind":"ryueda.board-drawing","layer":"copper.top","start":[1000000,1000000],"type":"line","width_nm":200000}"#;
        let (_dir, mut p, id) = crate::board::shapes::tests::placed_with(&[(
            "boards/b/drawings/d1.json".into(),
            line.into(),
        )]);
        crate::board::shapes::tests::with_graphic(
            &mut p,
            "copper.top",
            serde_json::json!({"type": "rect", "start": [-100_000, -100_000], "end": [100_000, 100_000], "width_nm": 0, "fill": true}),
        );
        let b = &p.boards[&id];
        let file = crate::board::cmd::board_of(b).unwrap();
        let s = crate::board::shapes::build(&p, b).unwrap();
        assert!(s.copper_graphics.iter().any(|g| g.occurrence().is_none()));
        assert!(s.copper_graphics.iter().any(|g| g.occurrence().is_some()));
        let (_, occs) = crate::board::occ::occurrences(&p, &file.design).unwrap();
        let ipc = board(
            id.as_str(),
            &file.name,
            file,
            &p.presets,
            b,
            &s,
            &occs,
            &[],
            "2026-11-30T00:00:00Z",
            &BTreeSet::new(),
        )
        .unwrap();
        let text = ryu_ipc2581::write(&ipc, &crate::board::export::ipc_software("t")).unwrap();
        let back = ryu_ipc2581::read::read(&text).unwrap();
        for g in &s.copper_graphics {
            let r = g.shape.bounds().unwrap();
            let inside = |p: &[i64; 2]| {
                r.min.x <= p[0] && p[0] <= r.max.x && r.min.y <= p[1] && p[1] <= r.max.y
            };
            assert!(
                back.features["top"].iter().any(|(net, polys)| net.is_none()
                    && !polys.is_empty()
                    && polys
                        .iter()
                        .all(|pts| !pts.is_empty() && pts.iter().all(inside))),
                "{} isn't a netless set on top",
                g.reference
            );
        }
    }
}
