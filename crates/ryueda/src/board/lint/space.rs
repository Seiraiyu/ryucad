//! Board lint's placement rules on the room round parts (ryueda 16.H):
//! connectors at the edge, crowded cells and access keepouts. Whole-board
//! rules: a box test leaves only the few places worth an exact measure.

use super::super::dfa;
use super::super::drc::{Ctx, Finding};
use super::super::shapes::{BoardShapes, CourtyardInfo};
use super::rows;
use crate::error::Code;
use crate::footprint::Keep;
use rayon::prelude::*;
use ryu_board::geom::{Point, Rect};
use ryu_copper::measure::{self, Body, BodyOptions};
use ryu_copper::poly;
use serde_json::json;
use std::collections::HashMap;

pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let mut out = super::timed("pcb.connectors", || connectors(c));
    out.extend(super::timed("pcb.crowded", || crowded(c)));
    out.extend(super::timed("pcb.access", || access(c)));
    out
}

fn label(owner: &str) -> &str {
    owner.split_once(':').map_or(owner, |x| x.1)
}

/// Whether a part is a connector: by its library component's category when
/// it has a telling one, else by its designator (J, P, CN, CON).
fn connector(c: &Ctx, x: &CourtyardInfo) -> bool {
    let cat = c
        .rules
        .parts
        .get(&x.occurrence)
        .and_then(|p| p.category.as_deref())
        .filter(|k| *k != "other");
    match cat {
        Some(k) => k == "connector",
        None => {
            crate::standards::Class::infer(rows::prefix(label(&x.owner)))
                == Some(crate::standards::Class::Connector)
        }
    }
}

/// The middles of a body's mating side and of the side opposite, on the
/// board: the mating side is the one away from the pads' middle, when that
/// lies off the body's by more than an eighth of its length that way;
/// `None` when the pads are centred.
fn mating(body: &[Point], pads: &[Point], rotation_mdeg: i64) -> Option<(Point, Point)> {
    if pads.is_empty() || body.is_empty() {
        return None;
    }
    // The body's corners on the board, in its own frame's order.
    let f = dfa::frame_of(body, pads, rotation_mdeg);
    let [a, b, c, d] = f.corners[..] else {
        return None;
    };
    let mid = |p: Point, q: Point| Point::new((p.x + q.x) / 2, (p.y + q.y) / 2);
    let n = pads.len() as i64;
    let centre = mid(a, c);
    let off = [
        (pads.iter().map(|p| p.x - centre.x).sum::<i64>() / n) as f64,
        (pads.iter().map(|p| p.y - centre.y).sum::<i64>() / n) as f64,
    ];
    // Each axis's two sides, and how far along it the pads' middle lies as
    // a share of the body's length.
    let share = |lo: Point, hi: Point| {
        let v = [(hi.x - lo.x) as f64, (hi.y - lo.y) as f64];
        let l2 = v[0] * v[0] + v[1] * v[1];
        if l2 == 0.0 {
            0.0
        } else {
            (off[0] * v[0] + off[1] * v[1]) / l2
        }
    };
    let (x, y) = ((mid(d, a), mid(b, c)), (mid(a, b), mid(c, d)));
    let (sx, sy) = (share(x.0, x.1), share(y.0, y.1));
    let ((lo, hi), s) = if sx.abs() >= sy.abs() {
        (x, sx)
    } else {
        (y, sy)
    };
    (s.abs() > 0.125).then_some(if s > 0.0 { (lo, hi) } else { (hi, lo) })
}

/// `pcb_connector_inward`: a connector whose courtyard is farther than
/// `edge_max_nm` from the board's edge, or whose mating side is the
/// farther from it.
fn connectors(c: &Ctx) -> Vec<Finding> {
    let all: Vec<&CourtyardInfo> = c
        .shapes
        .courtyards
        .iter()
        .filter(|x| connector(c, x))
        .collect();
    if all.is_empty() {
        return Vec::new();
    }
    let opts = BodyOptions::default();
    let edge = Body::of_shape(&c.shapes.edges, &opts);
    let inside = Body::of_shape(&c.shapes.outline, &opts);
    if edge.is_empty() {
        return Vec::new();
    }
    let far = c
        .lint
        .param(&super::name(Code::PcbConnectorInward), "edge_max_nm");
    // How far inside the board a point is; negative outside it.
    let depth = |p: Point| {
        let b = Body::point(p);
        let d = measure::distance(&b, &edge).map_or(0, |d| d.nm);
        match measure::touches(&b, &inside) {
            measure::Verdict::No => -d,
            _ => d,
        }
    };
    let mut out = Vec::new();
    for x in all {
        let Some(d) = measure::distance(&Body::of_shape(&x.shape, &opts), &edge) else {
            continue;
        };
        let pads: Vec<Point> = c
            .shapes
            .pads
            .iter()
            .filter(|p| p.occurrence == x.occurrence && p.hole.is_none())
            .map(|p| p.at)
            .collect();
        let turn = c
            .files
            .placements
            .get(&x.occurrence)
            .and_then(|p| p.item.as_ref().ok())
            .map_or(0, |p| p.rotation_mdeg);
        let facing = match mating(&x.frame, &pads, turn) {
            None => "none",
            Some((mate, back)) if depth(mate) > depth(back) => "in",
            Some(_) => "out",
        };
        let max = far.value(|| c.subjects.part(&x.owner));
        if d.nm <= max && facing != "in" {
            continue;
        }
        let name = label(&x.owner);
        let mm = |v: i64| v as f64 / 1e6;
        let why = match (d.nm > max, facing) {
            (true, "in") => format!(
                "stands {:.2} mm from the board's edge, past lint's {:.2} mm, its mating side facing in",
                mm(d.nm),
                mm(max)
            ),
            (true, _) => format!(
                "stands {:.2} mm from the board's edge, past lint's {:.2} mm",
                mm(d.nm),
                mm(max)
            ),
            _ => "has its mating side facing in from the board's edge".to_owned(),
        };
        out.push(super::found(
            c,
            Code::PcbConnectorInward,
            vec![x.owner.clone()],
            format!("connector {name} {why}"),
            1,
            d.nm,
            max,
            "nm",
            json!({"edge_nm": d.nm, "facing": facing}),
        ));
    }
    out
}

/// A cell past the share: its box, side, courtyards' share of it (per
/// mille) and the courtyards in it.
type Cell<'a> = (Rect, bool, i64, Vec<&'a CourtyardInfo>);

/// The cells of `cell` nanometres, from the board's origin, whose
/// courtyards on one side cover more than `share` per mille of them. The
/// courtyards' boxes bound the cover from above, so only cells they could
/// fill are cut and merged.
fn full_cells(s: &BoardShapes, cell: i64, share: i64) -> Vec<Cell<'_>> {
    let cell = cell.max(1);
    let whole = i128::from(cell) * i128::from(cell);
    let mut by: HashMap<(bool, i64, i64), (i128, Vec<&CourtyardInfo>)> = HashMap::new();
    for x in &s.courtyards {
        let Some(b) = x.shape.bounds() else { continue };
        for i in b.min.x.div_euclid(cell)..=b.max.x.div_euclid(cell) {
            for j in b.min.y.div_euclid(cell)..=b.max.y.div_euclid(cell) {
                let w = b.max.x.min((i + 1) * cell) - b.min.x.max(i * cell);
                let h = b.max.y.min((j + 1) * cell) - b.min.y.max(j * cell);
                if w > 0 && h > 0 {
                    let e = by.entry((x.bottom, i, j)).or_default();
                    e.0 += i128::from(w) * i128::from(h);
                    e.1.push(x);
                }
            }
        }
    }
    let past = |area: i128| area * 1000 > whole * i128::from(share);
    let mut maybe: Vec<_> = by.into_iter().filter(|(_, (a, _))| past(*a)).collect();
    maybe.sort_unstable_by_key(|(k, _)| *k);
    let opts = ryu_copper::fill::opts();
    maybe
        .into_par_iter()
        .filter_map(|((bottom, i, j), (_, of))| {
            let r = Rect {
                min: Point::new(i * cell, j * cell),
                max: Point::new((i + 1) * cell, (j + 1) * cell),
            };
            let parts: Vec<_> = of
                .iter()
                .flat_map(|x| poly::flatten_shape(&x.shape, &opts))
                .map(|(p, rings)| (p, poly::clip(&rings, r)))
                .filter(|(_, rings)| !rings.rings.is_empty())
                .collect();
            let area2 = poly::merge_layer(&parts, &[]).area2();
            (area2 * 1000 > 2 * whole * i128::from(share)).then(|| {
                let per = area2 * 1000 / (2 * whole);
                (r, bottom, i64::try_from(per).unwrap_or(1000), of)
            })
        })
        .collect()
}

/// `pcb_crowded`: each cell of the board, a side at a time, whose
/// courtyards cover more than `share_max` of it.
fn crowded(c: &Ctx) -> Vec<Finding> {
    let code = super::name(Code::PcbCrowded);
    let cell = c.lint.param(&code, "cell_nm").whole().value;
    let share = c.lint.param(&code, "share_max").whole().value;
    full_cells(c.shapes, cell, share)
        .into_iter()
        .map(|(r, bottom, per, of)| {
            let side = if bottom { "bottom" } else { "top" };
            let mut names: Vec<&str> = of.iter().map(|x| label(&x.owner)).collect();
            names.sort_unstable();
            names.dedup();
            // The cell is a reference too: two cells may hold one part.
            let mut refs = vec![format!(
                "{}:cell/{side}/{},{}",
                c.board, r.min.x, r.min.y
            )];
            refs.extend(of.iter().map(|x| x.owner.clone()));
            super::found(
                c,
                Code::PcbCrowded,
                refs,
                format!(
                    "courtyards cover {:.0} % of the {side} cell at ({:.2}, {:.2}) mm, past lint's {:.0} %: {}",
                    per as f64 / 10.0,
                    r.min.x as f64 / 1e6,
                    r.min.y as f64 / 1e6,
                    share as f64 / 10.0,
                    names.join(", ")
                ),
                1,
                per,
                share,
                "per_mille",
                json!({
                    "cell": [[r.min.x, r.min.y], [r.max.x, r.max.y]],
                    "side": side,
                    "per_mille": per,
                    "parts": names,
                }),
            )
        })
        .collect()
}

/// `pcb_access_blocked`: another part's courtyard nearer than `clear_nm`
/// to a footprint's own keepout on parts, short of touching it, which DRC
/// reports.
fn access(c: &Ctx) -> Vec<Finding> {
    let room = c
        .lint
        .param(&super::name(Code::PcbAccessBlocked), "clear_nm");
    let s = c.shapes;
    let last = s.n().saturating_sub(1);
    let opts = BodyOptions::default();
    let mut out = Vec::new();
    for k in &s.keepouts {
        let Some(part) = &k.part else { continue };
        let (true, Some(b)) = (k.keeps.contains(&Keep::Placements), k.shape.bounds()) else {
            continue;
        };
        let owner = (s.courtyards.iter())
            .find(|y| &y.occurrence == part)
            .map_or_else(|| format!("{}:{part}", c.board), |y| y.owner.clone());
        let clear = room.value(|| c.subjects.part(&owner));
        let mut area = None;
        for x in &s.courtyards {
            let layer = if x.bottom { last } else { 0 };
            let near = x.shape.bounds().is_some_and(|q| {
                q.min.x - clear <= b.max.x
                    && b.min.x <= q.max.x + clear
                    && q.min.y - clear <= b.max.y
                    && b.min.y <= q.max.y + clear
            });
            if &x.occurrence == part || !k.layers.contains(&layer) || !near {
                continue;
            }
            let area = area.get_or_insert_with(|| Body::of_shape(&k.shape, &opts));
            let Some(d) = measure::distance(area, &Body::of_shape(&x.shape, &opts)) else {
                continue;
            };
            if d.nm <= 0 || d.nm >= clear {
                continue;
            }
            let own = label(&owner);
            let by = label(&x.owner);
            out.push(super::found(
                c,
                Code::PcbAccessBlocked,
                vec![k.reference.clone(), x.owner.clone()],
                format!(
                    "{by} stands {:.2} mm from {own}'s access keepout, under lint's {:.2} mm",
                    d.nm as f64 / 1e6,
                    clear as f64 / 1e6
                ),
                1,
                d.nm,
                clear,
                "nm",
                json!({"part": own, "keepout": k.reference, "by": by, "gap_nm": d.nm}),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::shapes::tests::placed;
    use ryu_board::geom::Contour;
    use ryu_board::shape::Shape;

    const MM: i64 = 1_000_000;

    fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> (Shape, Vec<Point>) {
        let p = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point::new(x, y));
        let e = (0..4)
            .map(|i| ryu_board::geom::Edge::line(p[i], p[(i + 1) % 4]))
            .collect();
        (
            Shape::regions(
                ryu_board::model::Polarity::Positive,
                [ryu_board::geom::Region::solid(Contour::new(e).unwrap())],
            ),
            p.to_vec(),
        )
    }

    #[test]
    fn a_mating_side_is_away_from_the_pads() {
        let (_, b) = rect(0, 0, 8 * MM, 4 * MM);
        let at = |x: i64, y: i64| vec![Point::new(x, y)];
        // Pads at the left: it mates at the right.
        assert_eq!(
            mating(&b, &at(MM, 2 * MM), 0),
            Some((Point::new(8 * MM, 2 * MM), Point::new(0, 2 * MM)))
        );
        assert_eq!(
            mating(&b, &at(4 * MM, 3 * MM), 90_000).unwrap().0,
            Point::new(4 * MM, 0)
        );
        assert_eq!(mating(&b, &at(4 * MM, 2 * MM), 0), None, "centred");
        assert_eq!(mating(&b, &at(3 * MM, 2 * MM), 0), None, "an eighth off");
        assert!(mating(&b, &at(3 * MM - 1, 2 * MM), 0).is_some());
        assert_eq!(mating(&b, &[], 0), None);
    }

    fn yard(owner: &str, r: (i64, i64, i64, i64)) -> CourtyardInfo {
        let (shape, frame) = rect(r.0, r.1, r.2, r.3);
        CourtyardInfo {
            owner: format!("b:{owner}"),
            occurrence: owner.to_lowercase(),
            shape,
            open: false,
            bottom: false,
            frame,
            span: None,
        }
    }

    #[test]
    fn a_cell_past_its_share() {
        let (_d, p, id) = placed();
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let mut s = (*check.shapes).clone();
        let mut full = |of: Vec<CourtyardInfo>| {
            s.courtyards = of;
            full_cells(&s, 5 * MM, 600)
                .iter()
                .map(|c| (c.0.min, c.2))
                .collect::<Vec<_>>()
        };
        // 3 mm of 5 is 60 %: at the share, not past it.
        assert!(full(vec![yard("R1", (0, 0, 3 * MM, 5 * MM))]).is_empty());
        assert_eq!(
            full(vec![yard("R1", (0, 0, 3 * MM + 50_000, 5 * MM))]),
            [(Point::ORIGIN, 610)]
        );
        // Overlapping courtyards cover once: their boxes sum to 80 %.
        let half = (0, 0, 2 * MM, 5 * MM);
        assert!(full(vec![yard("R1", half), yard("R2", half)]).is_empty());
        // A part over two cells is judged in each.
        assert_eq!(
            full(vec![yard("U1", (-5 * MM, 0, 5 * MM, 5 * MM))]).len(),
            2
        );
    }

    /// The placed board (50 mm square) checked with its courtyards and
    /// keepouts replaced and `J1`'s pads at `pads`: `code`'s findings.
    fn found(
        code: Code,
        yards: Vec<CourtyardInfo>,
        keepouts: Vec<crate::board::shapes::KeepoutInfo>,
        pads: &[(i64, i64)],
    ) -> Vec<Finding> {
        let (_d, p, id) = placed();
        let b = &p.boards[&id];
        let c = crate::board::drc::check(&p, b).unwrap();
        let mut s = (*c.shapes).clone();
        s.courtyards = yards;
        s.keepouts = keepouts;
        let mut like = s.pads[0].clone();
        s.pads.clear();
        for (x, y) in pads {
            like.occurrence = "j1".into();
            like.at = Point::new(*x, *y);
            s.pads.push(like.clone());
        }
        let conn = std::sync::Arc::new(crate::board::connect::connect("b", &s));
        crate::board::drc::check_with(&p, b, s.into(), conn, None, None, None)
            .unwrap()
            .lint
            .iter()
            .filter(|f| f.code == code)
            .map(|f| (**f).clone())
            .collect()
    }

    #[test]
    fn a_connector_belongs_at_the_edge_facing_out() {
        let judge = |x: i64, pad: i64| {
            let y = yard("J1", (x, 20 * MM, x + 8 * MM, 24 * MM));
            let f = found(
                Code::PcbConnectorInward,
                vec![y, yard("R1", (30 * MM, 30 * MM, 31 * MM, 31 * MM))],
                vec![],
                &[(x + pad, 22 * MM)],
            );
            f.first().map(|f| {
                (
                    f.details["edge_nm"].as_i64().unwrap(),
                    f.details["facing"].as_str().unwrap().to_owned(),
                )
            })
        };
        // Its pads at its right: it mates to the left, out of the board.
        assert_eq!(judge(1_900_000, 7 * MM), None);
        assert_eq!(judge(2 * MM, 7 * MM), None, "at the limit");
        assert_eq!(judge(2 * MM + 1, 7 * MM), Some((2 * MM + 1, "out".into())));
        assert_eq!(judge(MM, MM), Some((MM, "in".into())), "turned about");
        assert_eq!(judge(3 * MM, 4 * MM), Some((3 * MM, "none".into())));
        assert_eq!(judge(MM, 4 * MM), None, "a header at the edge");
        // Hanging over the edge, facing out.
        assert_eq!(judge(-6 * MM, 7 * MM), None);
    }

    #[test]
    fn an_access_keepout_wants_clear_room() {
        let judge = |gap: i64, bottom: bool| {
            let mut r = yard("R1", (10 * MM + gap, 0, 12 * MM + gap, 2 * MM));
            r.bottom = bottom;
            let k = crate::board::shapes::KeepoutInfo {
                reference: "b:U1#keepout/k".into(),
                part: Some("u1".into()),
                layers: vec![0],
                keeps: vec![Keep::Placements],
                shape: rect(6 * MM, 0, 10 * MM, 2 * MM).0,
                max_height_nm: None,
                side: None,
            };
            let u = yard("U1", (2 * MM, 0, 6 * MM, 2 * MM));
            let f = found(Code::PcbAccessBlocked, vec![u, r], vec![k], &[]);
            f.first().map(|f| {
                assert_eq!(f.details["part"], "U1");
                assert_eq!(f.details["by"], "R1");
                f.details["gap_nm"].as_i64().unwrap()
            })
        };
        assert_eq!(judge(MM / 2, false), Some(MM / 2));
        assert_eq!(judge(MM - 1, false), Some(MM - 1));
        assert_eq!(judge(MM, false), None, "at the limit");
        assert_eq!(judge(MM / 2, true), None, "the other side");
        assert_eq!(judge(-MM, false), None, "an overlap is DRC's");
    }
}
