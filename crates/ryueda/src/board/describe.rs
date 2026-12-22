//! `board describe` (ryueda 17.A, design 1358): the board in words, for
//! an agent that can't look at a render: each part's neighbours by side,
//! crowding, other nets' routes over it, its designator and its open
//! connections; each net's copper; the board's counts, copper density and
//! free squares. Pure functions over a board's kept check.

use super::connect::Connectivity;
use super::shapes::BoardShapes;
use ryu_board::geom::{Point, Rect};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Neighbours within this of a part's courtyard are named.
pub const NEIGHBOUR_NM: i64 = 5_000_000;
/// At most this many neighbours a side.
pub const NEIGHBOURS_PER_SIDE: usize = 4;

fn centre(r: &Rect) -> Point {
    Point::new(r.min.x / 2 + r.max.x / 2, r.min.y / 2 + r.max.y / 2)
}

/// `n`, `e`, `s` or `w`: where `q` lies from `p` (y grows upward), by the
/// larger of the two offsets, east or west on a tie.
fn side(p: Point, q: Point) -> &'static str {
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    if dx.abs() >= dy.abs() {
        if dx >= 0 { "e" } else { "w" }
    } else if dy > 0 {
        "n"
    } else {
        "s"
    }
}

/// A part's outline: its index in `outlines`, body and box.
type Court = (usize, Body, Rect);

/// A part as `describe` sees it: its courtyard, or, for a part with
/// none, its pads' copper together (#1681).
struct Outline {
    owner: String,
    occurrence: String,
    bottom: bool,
    courtyard: bool,
    shape: ryu_board::shape::Shape,
}

/// Every placed part's outline: courtyards first, then parts with pads
/// and no courtyard, by occurrence.
fn outlines(s: &BoardShapes) -> Vec<Outline> {
    let mut out: Vec<Outline> = s
        .courtyards
        .iter()
        .map(|c| Outline {
            owner: c.owner.clone(),
            occurrence: c.occurrence.clone(),
            bottom: c.bottom,
            courtyard: true,
            shape: c.shape.clone(),
        })
        .collect();
    let has: BTreeSet<&str> = s.courtyards.iter().map(|c| c.occurrence.as_str()).collect();
    let mut by: BTreeMap<&str, Vec<&super::shapes::PadInfo>> = BTreeMap::new();
    for p in &s.pads {
        if !has.contains(p.occurrence.as_str()) {
            by.entry(p.occurrence.as_str()).or_default().push(p);
        }
    }
    for (occ, pads) in by {
        let first = pads[0];
        let owner = first
            .reference
            .strip_suffix(&format!("/{}", first.pad))
            .unwrap_or(&first.reference)
            .to_owned();
        let bottom = s.designators.iter().find(|d| d.owner == owner).map_or_else(
            || pads.iter().all(|p| p.bottom && !p.top),
            |d| d.layer.ends_with("bottom"),
        );
        let mut shape = (*first.copper).clone();
        shape.parts = pads
            .iter()
            .flat_map(|p| p.copper.parts.iter().cloned())
            .collect();
        out.push(Outline {
            owner,
            occurrence: occ.to_owned(),
            bottom,
            courtyard: false,
            shape,
        });
    }
    out
}

/// Each part (its courtyard, or its pads where it has none, #1681)
/// described, sorted by reference;
/// `only` keeps the parts whose label, reference or occurrence is listed
/// (all when empty).
pub fn parts(c: &Connectivity, s: &BoardShapes, only: &[String]) -> Vec<Value> {
    let opts = BodyOptions::default();
    let board = &c.built.board;
    let outs = outlines(s);
    let courts: Vec<Court> = outs
        .iter()
        .enumerate()
        .filter_map(|(i, ct)| {
            let b = Body::of_shape(&ct.shape, &opts);
            let r = b.bounds()?;
            Some((i, b, r))
        })
        .collect();
    let mut nets_of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for p in &s.pads {
        if let Some(n) = &p.net {
            nets_of
                .entry(p.occurrence.as_str())
                .or_default()
                .insert(n.as_str());
        }
    }
    let n = s.n();
    let mut out = Vec::new();
    for (i, body, rect) in &courts {
        let ct = &outs[*i];
        let label = ct
            .owner
            .strip_prefix(&format!("{board}:"))
            .unwrap_or(&ct.owner);
        if !only.is_empty()
            && !only
                .iter()
                .any(|o| o == label || o == &ct.owner || o == &ct.occurrence)
        {
            continue;
        }
        let me = centre(rect);
        // Neighbours on the same side, by courtyard gap.
        let mut by_side: BTreeMap<&str, Vec<(i64, String)>> = BTreeMap::new();
        for (j, other, orect) in &courts {
            let oc = &outs[*j];
            if j == i || oc.bottom != ct.bottom {
                continue;
            }
            if measure::within(body, other, NEIGHBOUR_NM) == Verdict::No {
                continue;
            }
            let Some(d) = measure::distance(body, other) else {
                continue;
            };
            by_side
                .entry(side(me, centre(orect)))
                .or_default()
                .push((d.nm, oc.owner.clone()));
        }
        let mut neighbours = json!({});
        for (k, mut v) in by_side {
            v.sort();
            v.truncate(NEIGHBOURS_PER_SIDE);
            neighbours[k] = json!(
                v.into_iter()
                    .map(|(g, r)| json!({"reference": r, "gap_nm": g}))
                    .collect::<Vec<_>>()
            );
        }
        // Tracks on its side over it, of nets it has no pad on.
        let outer = if ct.bottom { n.saturating_sub(1) } else { 0 };
        let own = nets_of.get(ct.occurrence.as_str());
        let mut foreign: Vec<Value> = s
            .tracks
            .iter()
            .filter(|t| {
                t.layer.index(n) == Some(outer) && own.is_none_or(|o| !o.contains(t.net.as_str()))
            })
            .filter(|t| measure::touches(&Body::of_shape(&t.shape, &opts), body) != Verdict::No)
            .map(|t| json!({"track": format!("{board}:track/{}", t.id), "net": t.net}))
            .collect();
        foreign.sort_by(|a, b| a["track"].as_str().cmp(&b["track"].as_str()));
        // Its designator: where it lies from the part, how it reads, and
        // whether it lies over a pad's mask opening.
        let designator = s
            .designators
            .iter()
            .find(|d| d.owner == ct.owner)
            .and_then(|d| {
                let r = d.shape.bounds()?;
                let at = centre(&r);
                let inside = rect.min.x <= at.x
                    && at.x <= rect.max.x
                    && rect.min.y <= at.y
                    && at.y <= rect.max.y;
                let orientation = if r.max.x - r.min.x >= r.max.y - r.min.y {
                    "horizontal"
                } else {
                    "vertical"
                };
                let db = Body::of_shape(&d.shape, &opts);
                let si = usize::from(d.layer.ends_with("bottom"));
                let over_pads = s.pads.iter().any(|p| {
                    p.mask[si].as_ref().is_some_and(|m| {
                        measure::touches(&db, &Body::of_shape(m, &opts)) != Verdict::No
                    })
                });
                Some(json!({
                    "layer": d.layer,
                    "at": [at.x, at.y],
                    "side": if inside { "over" } else { side(me, at) },
                    "orientation": orientation,
                    "over_pads": over_pads,
                }))
            });
        let crowding_ppm = crowding(c, s, *i, rect, &courts, &outs, own);
        let mut v = json!({
            "reference": ct.owner,
            "occurrence": ct.occurrence,
            "side": if ct.bottom { "bottom" } else { "top" },
            "courtyard": ct.courtyard,
            "box": [[rect.min.x, rect.min.y], [rect.max.x, rect.max.y]],
            "neighbours": neighbours,
            "foreign_tracks": foreign,
            "crowding_ppm": crowding_ppm,
        });
        if let Some(d) = designator {
            v["designator"] = d;
        }
        out.push(v);
    }
    out.sort_by(|a, b| a["reference"].as_str().cmp(&b["reference"].as_str()));
    out
}

/// The ring round a courtyard that crowding judges.
pub const CROWD_RING_NM: i64 = 1_000_000;
/// The step of crowding's samples.
pub const CROWD_STEP_NM: i64 = 250_000;

/// Parts per million of the samples in the ring `CROWD_RING_NM` round a
/// part's courtyard box (outside the box) that lie in another same-side
/// courtyard or on another net's copper on the part's outer layer.
fn crowding(
    c: &Connectivity,
    s: &BoardShapes,
    i: usize,
    rect: &Rect,
    courts: &[Court],
    outs: &[Outline],
    own: Option<&BTreeSet<&str>>,
) -> i64 {
    let ct = &outs[i];
    let outer = if ct.bottom {
        s.n().saturating_sub(1)
    } else {
        0
    };
    let index = c.copper.bodies();
    let (x0, y0) = (rect.min.x - CROWD_RING_NM, rect.min.y - CROWD_RING_NM);
    let (x1, y1) = (rect.max.x + CROWD_RING_NM, rect.max.y + CROWD_RING_NM);
    let (mut total, mut taken) = (0i64, 0i64);
    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            let p = Point::new(x, y);
            let inside = rect.min.x <= x && x <= rect.max.x && rect.min.y <= y && y <= rect.max.y;
            if !inside {
                total += 1;
                let court = courts.iter().any(|(j, b, _)| {
                    *j != i
                        && outs[*j].bottom == ct.bottom
                        && measure::contains(b, p) != Verdict::No
                });
                let copper = || {
                    index
                        .in_box(outer, &Rect { min: p, max: p })
                        .into_iter()
                        .any(|k| {
                            let net = c
                                .built
                                .layout
                                .items
                                .get(&k)
                                .and_then(|it| it.net.as_deref());
                            let other = match (own, net) {
                                (Some(o), Some(nm)) => !o.contains(nm),
                                _ => true,
                            };
                            other
                                && index
                                    .body(&k)
                                    .is_some_and(|b| measure::contains(b, p) != Verdict::No)
                        })
                };
                if court || copper() {
                    taken += 1;
                }
            }
            x += CROWD_STEP_NM;
        }
        y += CROWD_STEP_NM;
    }
    if total == 0 {
        0
    } else {
        taken * 1_000_000 / total
    }
}

/// Each net's copper: tracks, vias, the copper layers it lies on (stack
/// order), its pours and whether it is routed; `only` keeps the nets
/// listed.
pub fn nets(c: &Connectivity, s: &BoardShapes, only: &[String]) -> Vec<Value> {
    let n = s.n();
    type Tally = (usize, usize, BTreeSet<usize>, BTreeSet<String>);
    let mut by: BTreeMap<&str, Tally> = BTreeMap::new();
    for t in &s.tracks {
        let e = by.entry(t.net.as_str()).or_default();
        e.0 += 1;
        if let Some(l) = t.layer.index(n) {
            e.2.insert(l);
        }
    }
    for v in &s.vias {
        let e = by.entry(v.net.as_str()).or_default();
        e.1 += 1;
        e.2.extend(v.from..=v.to);
    }
    for p in &s.pours {
        let e = by.entry(p.net.as_str()).or_default();
        e.2.insert(p.layer);
        e.3.insert(format!("{}:pour/{}", c.built.board, p.id));
    }
    let open: BTreeSet<&str> = c.report.opens.iter().map(|o| o.net.as_str()).collect();
    by.into_iter()
        .filter(|(net, _)| only.is_empty() || only.iter().any(|o| o == net))
        .map(|(net, (tracks, vias, layers, pours))| {
            json!({
                "net": net,
                "routed": !open.contains(net),
                "tracks": tracks,
                "vias": vias,
                "layers": layers.into_iter().map(|l| c.built.layer_name(l).to_owned()).collect::<Vec<_>>(),
                "pours": pours,
            })
        })
        .collect()
}

/// Density's cells.
pub const CELL_NM: i64 = 5_000_000;
/// Density's samples within a cell.
pub const DENSITY_STEP_NM: i64 = 500_000;
/// A free square is named when at least this big.
pub const FREE_MIN_NM: i64 = 2_000_000;

/// Per copper layer, per 5 mm cell of the outline's box (rows bottom to
/// top, each left to right): the share of samples inside the outline on
/// copper, and the side of the largest square of samples inside the
/// outline and off copper, named when at least `FREE_MIN_NM`.
pub fn density(c: &Connectivity, s: &BoardShapes) -> Vec<Value> {
    let opts = BodyOptions::default();
    let outline = Body::of_shape(&s.outline, &opts);
    let Some(bx) = outline.bounds() else {
        return Vec::new();
    };
    let index = c.copper.bodies();
    let k = (CELL_NM / DENSITY_STEP_NM) as usize;
    (0..s.n())
        .map(|l| {
            let mut cells = Vec::new();
            let mut y0 = bx.min.y;
            while y0 < bx.max.y {
                let mut x0 = bx.min.x;
                while x0 < bx.max.x {
                    // free[r][q]: inside the outline and off copper.
                    let mut free = vec![vec![false; k]; k];
                    let (mut on, mut total) = (0i64, 0i64);
                    for (r, row) in free.iter_mut().enumerate() {
                        for (q, cell) in row.iter_mut().enumerate() {
                            let p = Point::new(
                                x0 + q as i64 * DENSITY_STEP_NM + DENSITY_STEP_NM / 2,
                                y0 + r as i64 * DENSITY_STEP_NM + DENSITY_STEP_NM / 2,
                            );
                            if measure::contains(&outline, p) == Verdict::No {
                                continue;
                            }
                            total += 1;
                            let hit =
                                index
                                    .in_box(l, &Rect { min: p, max: p })
                                    .into_iter()
                                    .any(|key| {
                                        index
                                            .body(&key)
                                            .is_some_and(|b| measure::contains(b, p) != Verdict::No)
                                    });
                            if hit {
                                on += 1;
                            } else {
                                *cell = true;
                            }
                        }
                    }
                    // The largest all-free square, by the usual table.
                    let mut best = 0usize;
                    let mut t = vec![vec![0usize; k]; k];
                    for r in 0..k {
                        for q in 0..k {
                            if free[r][q] {
                                t[r][q] = if r == 0 || q == 0 {
                                    1
                                } else {
                                    1 + t[r - 1][q].min(t[r][q - 1]).min(t[r - 1][q - 1])
                                };
                                best = best.max(t[r][q]);
                            }
                        }
                    }
                    let side = best as i64 * DENSITY_STEP_NM;
                    let mut cell = json!({
                        "at": [x0, y0],
                        "copper_ppm": if total == 0 { 0 } else { on * 1_000_000 / total },
                    });
                    if side >= FREE_MIN_NM {
                        cell["free_square_nm"] = json!(side);
                    }
                    cells.push(cell);
                    x0 += CELL_NM;
                }
                y0 += CELL_NM;
            }
            json!({"layer": c.built.layer_name(l), "cells": cells})
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    /// #1681: a part with no courtyard is described by its pads' copper.
    #[test]
    fn a_part_without_a_courtyard_is_described_by_its_pads() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("u1", "1", (10 * MM, 10 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 10 * MM), (2 * MM, 2 * MM), false)
            .smd("c8", "1", (13 * MM, 10 * MM), (MM, MM), Some("a"))
            .smd("c8", "2", (15 * MM, 10 * MM), (MM, MM), Some("b"));
        let c = crate::board::connect::connect("b", &s);
        let all = parts(&c, &s, &[]);
        let c8 = all
            .iter()
            .find(|p| p["reference"] == "b:c8")
            .expect("c8 is listed");
        assert_eq!(c8["courtyard"], false, "{c8}");
        assert_eq!(
            c8["box"],
            json!([[12_500_000, 9_500_000], [15_500_000, 10_500_000]]),
            "{c8}"
        );
        assert_eq!(c8["neighbours"]["w"][0]["reference"], "b:u1", "{c8}");
        assert_eq!(c8["neighbours"]["w"][0]["gap_nm"], 1_500_000, "{c8}");
        let u1 = all.iter().find(|p| p["reference"] == "b:u1").unwrap();
        assert_eq!(u1["courtyard"], true, "{u1}");
        assert_eq!(u1["neighbours"]["e"][0]["reference"], "b:c8", "{u1}");
        assert_eq!(parts(&c, &s, &["c8".into()]).len(), 1);
    }

    #[test]
    fn a_part_names_its_neighbours_by_side_and_foreign_tracks() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("u1", "1", (10 * MM, 10 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 10 * MM), (2 * MM, 2 * MM), false)
            .smd("r1", "1", (14 * MM, 10 * MM), (MM, MM), Some("a"))
            .courtyard("r1", (14 * MM, 10 * MM), (2 * MM, 2 * MM), false)
            .smd("c1", "1", (10 * MM, 13 * MM), (MM, MM), Some("b"))
            .courtyard("c1", (10 * MM, 13 * MM), (2 * MM, 2 * MM), false)
            .designator("u1", (10 * MM, 8 * MM), "silk.top")
            .track(
                "t1",
                "z",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 10 * MM + 500 * UM), (12 * MM, 10 * MM + 500 * UM)],
            );
        let c = crate::board::connect::connect("b", &s);
        let parts = parts(&c, &s, &[]);
        let u1 = parts.iter().find(|p| p["reference"] == "b:u1").unwrap();
        assert_eq!(u1["neighbours"]["e"][0]["reference"], "b:r1", "{u1}");
        assert_eq!(u1["neighbours"]["e"][0]["gap_nm"], 2 * MM);
        assert_eq!(u1["neighbours"]["n"][0]["reference"], "b:c1");
        assert_eq!(u1["neighbours"]["n"][0]["gap_nm"], MM);
        assert_eq!(u1["foreign_tracks"][0]["track"], "b:track/t1");
        assert_eq!(u1["designator"]["side"], "s");
        assert_eq!(u1["designator"]["orientation"], "horizontal");
        // One part asked.
        assert_eq!(super::parts(&c, &s, &["r1".into()]).len(), 1);
    }

    #[test]
    fn crowding_rises_with_neighbours_and_nets_count_their_copper() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("u1", "1", (10 * MM, 10 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 10 * MM), (2 * MM, 2 * MM), false);
        let c = crate::board::connect::connect("b", &s);
        let alone = parts(&c, &s, &[])[0]["crowding_ppm"].as_i64().unwrap();
        s.smd(
            "r1",
            "1",
            (11 * MM + 600 * UM, 10 * MM),
            (MM, MM),
            Some("b"),
        )
        .courtyard("r1", (11 * MM + 600 * UM, 10 * MM), (MM, 2 * MM), false)
        .track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(10 * MM, 10 * MM), (10 * MM, 15 * MM)],
        )
        .via("v1", "a", (10 * MM, 15 * MM), 300 * UM, 600 * UM);
        let c = crate::board::connect::connect("b", &s);
        let crowded = parts(&c, &s, &["u1".into()])[0]["crowding_ppm"]
            .as_i64()
            .unwrap();
        assert!(crowded > alone, "{alone} {crowded}");
        let nets = nets(&c, &s, &[]);
        let a = nets.iter().find(|n| n["net"] == "a").unwrap();
        assert_eq!(
            (a["tracks"].as_i64(), a["vias"].as_i64()),
            (Some(1), Some(1))
        );
        assert_eq!(a["layers"], json!(["copper.top", "copper.bottom"]));
        assert_eq!(super::nets(&c, &s, &["a".into()]).len(), 1);
    }

    #[test]
    fn density_counts_copper_by_cell_and_free_squares_are_found() {
        let mut s = board(10 * MM, 10 * MM);
        // A wide track across the lower cells.
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            2 * MM,
            &[(MM, 2 * MM), (9 * MM, 2 * MM)],
        );
        let c = crate::board::connect::connect("b", &s);
        let d = density(&c, &s);
        let top = d.iter().find(|l| l["layer"] == "copper.top").unwrap();
        let cells = top["cells"].as_array().unwrap();
        // Two 5 mm cells across, two up.
        assert_eq!(cells.len(), 4, "{top}");
        assert!(cells[0]["copper_ppm"].as_i64().unwrap() > 0, "{top}");
        assert_eq!(cells[2]["copper_ppm"], 0, "{top}");
        assert!(
            cells[2]["free_square_nm"].as_i64().unwrap() >= 2 * MM,
            "{top}"
        );
        let bottom = d.iter().find(|l| l["layer"] == "copper.bottom").unwrap();
        assert!(
            bottom["cells"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x["copper_ppm"] == 0)
        );
    }
}
