//! A board's outline from its `Edge.Cuts` graphics: lines and arcs
//! chained end to end into loops (in any order and direction), rects,
//! circles and polygons each a loop of their own. The loop whose box
//! holds the others' is the outline; the rest are cutouts.

use super::Notes;
use super::pcb::{Pcb, Point, point_of};
use super::sexpr::Sexpr;
use crate::board::file::{Contour, Op};
use crate::error::{Code, Error, Result};

/// Ends this close join, at the first one's point: KiCad closes outlines
/// drawn a fraction of a micrometre apart; more is a gap. The explicit
/// tolerance rule of the outline's chaining.
pub const JOIN_NM: i64 = 1_000;

/// One edge: a line, or an arc through `mid`; `from` names a
/// footprint's piece by its [`Extra::owner`] (None: the board's own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub a: Point,
    pub b: Point,
    pub mid: Option<Point>,
    from: Option<usize>,
}

impl Piece {
    pub fn new(a: Point, b: Point, mid: Option<Point>) -> Piece {
        Piece {
            a,
            b,
            mid,
            from: None,
        }
    }

    fn reversed(self) -> Piece {
        Piece {
            a: self.b,
            b: self.a,
            mid: self.mid,
            from: self.from,
        }
    }
}

/// A footprint's edge piece placed on the board: `owner` is the caller's
/// index for it (its footprint and graphic).
#[derive(Clone, Copy, Debug)]
pub struct Extra {
    pub owner: usize,
    pub piece: Piece,
}

fn near(p: Point, q: Point) -> bool {
    let (dx, dy) = (i128::from(p[0] - q[0]), i128::from(p[1] - q[1]));
    dx * dx + dy * dy <= i128::from(JOIN_NM) * i128::from(JOIN_NM)
}

fn invalid(msg: String) -> Error {
    Error::new(Code::BoardOutlineInvalid, msg)
}

/// A loop of pieces as a contour.
fn contour(loop_: &[Piece]) -> Contour {
    let start = loop_[0].a;
    let edges = loop_
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // The last edge ends exactly where the loop starts.
            let to = if i + 1 == loop_.len() { start } else { p.b };
            match p.mid {
                Some(mid) => Op::Arc { mid, to },
                None => Op::Line { to },
            }
        })
        .collect();
    Contour { start, edges }
}

/// The one closed loop `pieces` make, in any order and either way round;
/// `None` where they leave a gap or make several.
pub(super) fn closed(mut pieces: Vec<Piece>) -> Option<Contour> {
    let mut chain = vec![pieces.pop()?];
    while !pieces.is_empty() {
        let end = chain.last()?.b;
        let j = pieces
            .iter()
            .position(|p| near(p.a, end) || near(p.b, end))?;
        let p = pieces.swap_remove(j);
        let mut p = if near(p.a, end) { p } else { p.reversed() };
        p.a = end;
        chain.push(p);
    }
    (chain.len() > 1 && near(chain.last()?.b, chain[0].a)).then(|| contour(&chain))
}

fn mm2(n: &Sexpr, name: &str, notes: &mut Notes) -> Result<Point> {
    point_of(n, name, notes)
}

/// The outline and cutouts `Edge.Cuts` draws.
pub fn outline(b: &Pcb, notes: &mut Notes) -> Result<(Contour, Vec<Contour>)> {
    outline_with(b, &[], notes).map(|(o, c, _)| (o, c))
}

/// [`outline`] with footprints' placed edge pieces `extra` (KiCad chains a
/// footprint's `Edge.Cuts` lines and arcs with the board's): a chain starts
/// only from the board's own pieces and takes the board's before a
/// footprint's at a joint. Also which of `extra` the outline and cutouts
/// took (their owners, sorted); the rest are the footprints' own (ryueda
/// 9.A's edge cuts, judged there).
pub fn outline_with(
    b: &Pcb,
    extra: &[Extra],
    notes: &mut Notes,
) -> Result<(Contour, Vec<Contour>, Vec<usize>)> {
    let mut open: Vec<Piece> = Vec::new();
    let mut loops: Vec<Vec<Piece>> = Vec::new();
    for (layer, g) in &b.graphics {
        if layer != "Edge.Cuts" {
            continue;
        }
        match g.head().unwrap_or("") {
            "gr_line" => open.push(Piece::new(
                mm2(g, "start", notes)?,
                mm2(g, "end", notes)?,
                None,
            )),
            "gr_arc" => open.push(Piece::new(
                mm2(g, "start", notes)?,
                mm2(g, "end", notes)?,
                Some(mm2(g, "mid", notes)?),
            )),
            "gr_rect" => {
                let (s, e) = (mm2(g, "start", notes)?, mm2(g, "end", notes)?);
                let c = [s, [e[0], s[1]], e, [s[0], e[1]]];
                loops.push(
                    (0..4)
                        .map(|i| Piece::new(c[i], c[(i + 1) % 4], None))
                        .collect(),
                );
            }
            "gr_circle" => {
                let (c, p) = (mm2(g, "center", notes)?, mm2(g, "end", notes)?);
                let v = [p[0] - c[0], p[1] - c[1]];
                let q = [c[0] - v[0], c[1] - v[1]];
                let m1 = [c[0] - v[1], c[1] + v[0]];
                let m2 = [c[0] + v[1], c[1] - v[0]];
                loops.push(vec![Piece::new(p, q, Some(m1)), Piece::new(q, p, Some(m2))]);
            }
            "gr_poly" => {
                let mut pts: Vec<(Point, Option<Point>)> = Vec::new();
                if let Some(p) = g.child("pts") {
                    for item in p.items() {
                        match item.head() {
                            Some("xy") => pts.push((super::pcb::point(item, notes)?, None)),
                            Some("arc") => {
                                let s = mm2(item, "start", notes)?;
                                if pts.last().map(|x| x.0) != Some(s) {
                                    pts.push((s, None));
                                }
                                pts.push((
                                    mm2(item, "end", notes)?,
                                    Some(mm2(item, "mid", notes)?),
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                if pts.len() < 2 {
                    continue;
                }
                let n = pts.len();
                loops.push(
                    (0..n)
                        .map(|i| Piece::new(pts[i].0, pts[(i + 1) % n].0, pts[(i + 1) % n].1))
                        .filter(|p| p.a != p.b)
                        .collect(),
                );
            }
            h => {
                return Err(invalid(format!(
                    "an outline drawn with {h} (a Bézier or the like): ryueda's outlines are lines and arcs"
                )));
            }
        }
    }
    // Chain the open pieces, from the least start, in a fixed order: the
    // board's own first, so a chain starts from one and takes one before
    // a footprint's at a joint.
    open.extend(extra.iter().map(|e| Piece {
        from: Some(e.owner),
        ..e.piece
    }));
    open.sort_by_key(|p| (p.from.is_some(), p.a, p.b));
    let mut used = vec![false; open.len()];
    for i in 0..open.len() {
        if used[i] || open[i].from.is_some() {
            continue;
        }
        used[i] = true;
        let mut chain = vec![open[i]];
        loop {
            let end = chain.last().expect("one").b;
            if near(end, chain[0].a) {
                break;
            }
            let next = (0..open.len())
                .find(|&j| !used[j] && (near(open[j].a, end) || near(open[j].b, end)));
            let Some(j) = next else {
                return Err(invalid(format!(
                    "the board's outline is open at ({}, {}) mm: no edge cut starts within {} nm of where one ends",
                    end[0] as f64 / 1e6,
                    -end[1] as f64 / 1e6,
                    JOIN_NM
                ))
                .with("at", end));
            };
            used[j] = true;
            let mut p = if near(open[j].a, end) {
                open[j]
            } else {
                open[j].reversed()
            };
            p.a = end;
            chain.push(p);
        }
        loops.push(chain);
    }
    if loops.is_empty() {
        return Err(invalid(
            "the board has no outline: nothing on Edge.Cuts".into(),
        ));
    }
    // The outline: the loop whose box is largest; every other's box
    // inside it.
    let bbox = |l: &[Piece]| {
        let mut pts: Vec<Point> = l.iter().flat_map(|p| [p.a, p.b]).collect();
        pts.extend(l.iter().filter_map(|p| p.mid));
        let xs = pts.iter().map(|p| p[0]);
        let ys = pts.iter().map(|p| p[1]);
        [
            xs.clone().min().unwrap_or(0),
            ys.clone().min().unwrap_or(0),
            xs.max().unwrap_or(0),
            ys.max().unwrap_or(0),
        ]
    };
    let area = |b: [i64; 4]| i128::from(b[2] - b[0]) * i128::from(b[3] - b[1]);
    let outer = (0..loops.len())
        .max_by_key(|&i| (area(bbox(&loops[i])), std::cmp::Reverse(i)))
        .expect("one loop");
    let ob = bbox(&loops[outer]);
    let mut cutouts = Vec::new();
    for (i, l) in loops.iter().enumerate() {
        if i == outer {
            continue;
        }
        let b = bbox(l);
        if b[0] < ob[0] || b[1] < ob[1] || b[2] > ob[2] || b[3] > ob[3] {
            return Err(invalid(
                "Edge.Cuts draws two boards: a loop lies outside the outline".into(),
            ));
        }
        cutouts.push(contour(l));
    }
    let outline = contour(&loops[outer]);
    // The box only chose the outline: whether each cutout lies inside it
    // and apart from the others, and whether every loop is simple, is
    // the board's own judge's, exactly.
    let judged = crate::board::file::Board {
        outlined_texts: false,
        mcad: None,
        name: String::new(),
        design: crate::id::Id::parse("judged", "design").expect("an ID"),
        preset: String::new(),
        outline: outline.clone(),
        cutouts: cutouts.clone(),
        stackup: None,
    };
    if let Some(f) = crate::board::outline::judge(&judged)
        .into_iter()
        .find(crate::fault::Fault::is_error)
    {
        return Err(f.error);
    }
    let mut taken: Vec<usize> = loops.iter().flatten().filter_map(|p| p.from).collect();
    taken.sort_unstable();
    taken.dedup();
    Ok((outline, cutouts, taken))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(items: &str) -> Pcb {
        let text = format!("(kicad_pcb (version 20241229) {items})");
        super::super::pcb::read(&text).unwrap().0
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> String {
        format!(
            "(gr_line (start {} {}) (end {} {}) (layer \"Edge.Cuts\"))",
            a.0, a.1, b.0, b.1
        )
    }

    #[test]
    fn lines_in_any_order_and_direction_chain() {
        let items = [
            line((30.0, 0.0), (30.0, 20.0)),
            line((0.0, 0.0), (30.0, 0.0)),
            line((0.0, 20.0), (0.0, 0.0)),
            line((0.0, 20.0), (30.0, 20.0)),
        ]
        .join(" ");
        let (o, c) = outline(&board(&items), &mut Notes::default()).unwrap();
        assert_eq!(o.edges.len(), 4);
        assert!(c.is_empty());
        let mut b = crate::board::file::Board {
            outlined_texts: false,
            mcad: None,
            name: "b".into(),
            design: crate::id::Id::parse("d", "d").unwrap(),
            preset: "jlc-2l".into(),
            outline: o,
            cutouts: c,
            stackup: None,
        };
        assert!(crate::board::outline::judge(&b).is_empty());
        // A circle inside is a cutout; a rect is four lines.
        let items = format!(
            "{items} (gr_circle (center 10 10) (end 12 10) (layer \"Edge.Cuts\")) (gr_rect (start 20 5) (end 25 8) (layer \"Edge.Cuts\"))"
        );
        let (o, c) = outline(&board(&items), &mut Notes::default()).unwrap();
        assert_eq!(c.len(), 2);
        b.outline = o;
        b.cutouts = c;
        assert!(
            crate::board::outline::judge(&b).is_empty(),
            "{:?}",
            crate::board::outline::judge(&b)
        );
    }

    #[test]
    fn ends_close_join_and_gaps_dont() {
        let close = [
            line((0.0, 0.0), (30.0, 0.0)),
            line((30.0005, 0.0), (30.0, 20.0)),
            line((30.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
        ]
        .join(" ");
        assert!(outline(&board(&close), &mut Notes::default()).is_ok());
        let gap = close.replace("30.0005", "30.002");
        let e = outline(&board(&gap), &mut Notes::default()).unwrap_err();
        assert_eq!(e.code, Code::BoardOutlineInvalid);
    }

    #[test]
    fn a_cutout_crossing_the_outline_is_refused_exactly() {
        // Its box lies inside the outline's, but the triangle's corner
        // pokes out of the notched outline: the box test alone passes it.
        let items = [
            line((0.0, 0.0), (30.0, 0.0)),
            line((30.0, 0.0), (30.0, 20.0)),
            line((30.0, 20.0), (15.0, 10.0)),
            line((15.0, 10.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
            "(gr_poly (pts (xy 13 12) (xy 17 12) (xy 15 16)) (layer \"Edge.Cuts\"))".into(),
        ]
        .join(" ");
        let e = outline(&board(&items), &mut Notes::default()).unwrap_err();
        assert_eq!(e.code, Code::BoardOutlineInvalid);
    }

    #[test]
    fn an_arc_and_two_boards() {
        let items = [
            line((0.0, 0.0), (20.0, 0.0)),
            "(gr_arc (start 20 0) (mid 25 5) (end 20 10) (layer \"Edge.Cuts\"))".into(),
            line((20.0, 10.0), (0.0, 10.0)),
            line((0.0, 10.0), (0.0, 0.0)),
        ]
        .join(" ");
        let (o, _) = outline(&board(&items), &mut Notes::default()).unwrap();
        assert!(o.edges.iter().any(|e| matches!(e, Op::Arc { .. })));
        let two = format!("{items} (gr_rect (start 100 100) (end 110 110) (layer \"Edge.Cuts\"))");
        assert_eq!(
            outline(&board(&two), &mut Notes::default())
                .unwrap_err()
                .code,
            Code::BoardOutlineInvalid
        );
        let bez = format!(
            "{items} (gr_curve (pts (xy 0 0) (xy 1 1) (xy 2 1) (xy 3 0)) (layer \"Edge.Cuts\"))"
        );
        assert_eq!(
            outline(&board(&bez), &mut Notes::default())
                .unwrap_err()
                .code,
            Code::BoardOutlineInvalid
        );
    }

    #[test]
    fn a_footprints_edge_closes_a_gap_in_the_boards_outline() {
        // A 10 x 10 mm board whose left side has a 2 mm gap at y 4..6,
        // closed by a footprint's line (KiCad's edge-launch connectors).
        let items = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
          (gr_line (start 0 0) (end 10 0) (layer "Edge.Cuts"))
          (gr_line (start 10 0) (end 10 10) (layer "Edge.Cuts"))
          (gr_line (start 10 10) (end 0 10) (layer "Edge.Cuts"))
          (gr_line (start 0 10) (end 0 6) (layer "Edge.Cuts"))
          (gr_line (start 0 4) (end 0 0) (layer "Edge.Cuts"))"#;
        let b = board(items);
        assert_eq!(
            outline(&b, &mut Notes::default()).unwrap_err().code,
            Code::BoardOutlineInvalid
        );
        let line = |a: Point, b: Point| Piece::new(a, b, None);
        let extra = [
            // Another footprint's own closed loop, far inside: not the
            // outline's, left to the footprint.
            Extra {
                owner: 7,
                piece: line([5_000_000, -5_000_000], [6_000_000, -5_000_000]),
            },
            Extra {
                owner: 8,
                piece: line([6_000_000, -5_000_000], [5_000_000, -5_000_000]),
            },
            Extra {
                owner: 3,
                piece: line([0, -6_000_000], [0, -4_000_000]),
            },
        ];
        let (o, cuts, used) = outline_with(&b, &extra, &mut Notes::default()).unwrap();
        assert_eq!(o.edges.len(), 6);
        assert!(cuts.is_empty());
        assert_eq!(used, [3]);
    }
}
