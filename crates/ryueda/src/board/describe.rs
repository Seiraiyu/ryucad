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

/// A part's courtyard: its index in the shapes, body and box.
type Court = (usize, Body, Rect);

/// Each part (a courtyard on the board) described, sorted by reference;
/// `only` keeps the parts whose label, reference or occurrence is listed
/// (all when empty).
pub fn parts(c: &Connectivity, s: &BoardShapes, only: &[String]) -> Vec<Value> {
    let opts = BodyOptions::default();
    let board = &c.built.board;
    let courts: Vec<Court> = s
        .courtyards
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
        let ct = &s.courtyards[*i];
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
            let oc = &s.courtyards[*j];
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
        let mut v = json!({
            "reference": ct.owner,
            "occurrence": ct.occurrence,
            "side": if ct.bottom { "bottom" } else { "top" },
            "box": [[rect.min.x, rect.min.y], [rect.max.x, rect.max.y]],
            "neighbours": neighbours,
            "foreign_tracks": foreign,
        });
        if let Some(d) = designator {
            v["designator"] = d;
        }
        out.push(v);
    }
    out.sort_by(|a, b| a["reference"].as_str().cmp(&b["reference"].as_str()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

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
}
