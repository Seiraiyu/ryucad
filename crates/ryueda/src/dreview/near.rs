//! Distances on the board for review's `near` requirement (ryueda 22.F,
//! #1559): a board's pads by part, each pad's body for `edge`, and each
//! net's ways through its copper for `loop`, built once and measured
//! many times.

use crate::board::pi::{self, tap};
use crate::board::shapes::BoardShapes;
use crate::board::stackup::Stackup;
use crate::rulelang::require::NearBy;
use ryu_copper::measure::{self, Body, BodyOptions};
use ryu_copper::pi::{Paths, Tap};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

/// A board as review measures it.
pub struct BoardView {
    /// The board's ID, as its references start.
    pub board: String,
    pub shapes: Arc<BoardShapes>,
    pub stackup: Stackup,
    /// Each pad's index by its name on the board (`U1/3`).
    pads: BTreeMap<String, usize>,
    /// Each placed part's pads by its designator.
    parts: BTreeMap<String, Vec<usize>>,
    bodies: Vec<OnceLock<Body>>,
    /// Each net's ways through its copper, by its key on the board.
    graphs: Mutex<BTreeMap<String, Arc<Option<Paths>>>>,
    /// Each pad's way back to the nearest via on its net, nm, once
    /// measured: a part's return is the same for every pin it serves.
    backs: Mutex<BTreeMap<usize, Option<f64>>>,
}

/// A pad's name on its board: its reference past `<board>:`.
fn local(reference: &str) -> &str {
    reference.split_once(':').map_or(reference, |x| x.1)
}

/// Board `bid` as review measures it, from the session's board caches.
pub fn view(
    session: &mut crate::session::Session,
    bid: &crate::id::Id,
) -> crate::error::Result<BoardView> {
    let check = session.board_check(bid)?;
    let p = session.project();
    let file = crate::board::cmd::board_of(&p.boards[bid])?;
    Ok(BoardView::new(
        bid.as_str(),
        check.shapes.clone(),
        crate::board::stackup::of(&p.presets, file),
    ))
}

/// The checklists' `near` findings of board `bid`'s design, measured on
/// the board `check` built (`drc::section`): none when its design doesn't
/// flatten (`check` reports that elsewhere).
pub fn on_board(
    p: &crate::project::Project,
    bid: &crate::id::Id,
    check: &crate::board::drc::BoardCheck,
) -> Vec<crate::erc::Finding> {
    let Some(file) = p
        .boards
        .get(bid)
        .and_then(|b| crate::board::cmd::board_of(b).ok())
    else {
        return Vec::new();
    };
    let Ok(nl) = crate::netlist::flatten(p, &file.design) else {
        return Vec::new();
    };
    let view = BoardView::new(
        bid.as_str(),
        check.shapes.clone(),
        crate::board::stackup::of(&p.presets, file),
    );
    super::near_findings(p, &file.design, &nl, &view)
}

impl BoardView {
    pub fn new(board: &str, shapes: Arc<BoardShapes>, stackup: Stackup) -> BoardView {
        let mut pads = BTreeMap::new();
        let mut parts: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (k, p) in shapes.pads.iter().enumerate() {
            let name = local(&p.reference);
            pads.entry(name.to_owned()).or_insert(k);
            if let Some((part, _)) = name.rsplit_once('/') {
                parts.entry(part.to_owned()).or_default().push(k);
            }
        }
        let bodies = (0..shapes.pads.len()).map(|_| OnceLock::new()).collect();
        BoardView {
            board: board.to_owned(),
            shapes,
            stackup,
            pads,
            parts,
            bodies,
            graphs: Mutex::new(BTreeMap::new()),
            backs: Mutex::new(BTreeMap::new()),
        }
    }

    /// Whether the part is on the board.
    pub fn placed(&self, refdes: &str) -> bool {
        self.parts.contains_key(refdes)
    }

    /// A part's pads.
    pub fn part(&self, refdes: &str) -> &[usize] {
        self.parts.get(refdes).map_or(&[], Vec::as_slice)
    }

    /// A part's pad by its name (`3`, `3@p2`).
    pub fn pad(&self, refdes: &str, pad: &str) -> Option<usize> {
        self.pads.get(&format!("{refdes}/{pad}")).copied()
    }

    fn body(&self, k: usize) -> &Body {
        self.bodies[k]
            .get_or_init(|| Body::of_shape(&self.shapes.pads[k].copper, &BodyOptions::default()))
    }

    fn paths(&self, net: &str) -> Arc<Option<Paths>> {
        let mut g = self.graphs.lock().unwrap_or_else(|e| e.into_inner());
        g.entry(net.to_owned())
            .or_insert_with(|| {
                // Distances don't depend on the copper's conductance.
                let c = pi::copper(&self.shapes, &self.stackup, net, 20_000, pi::CELL_NM);
                Arc::new(Paths::new(&c.problem, &c.spans))
            })
            .clone()
    }

    /// The edge distance between two sets of pads, nm: the least
    /// between any two.
    fn edge(&self, from: &[usize], to: &[usize]) -> Option<f64> {
        let mut best: Option<i64> = None;
        for a in from {
            for b in to {
                if let Some(d) = measure::distance(self.body(*a), self.body(*b)) {
                    best = Some(best.map_or(d.nm, |x| x.min(d.nm)));
                }
            }
        }
        best.map(|x| x as f64)
    }

    /// The loop from the subject's pads to a part's, nm: for each
    /// subject pad on a net, along that net to the part's pad on it,
    /// then from the part's other pad to the nearest via on its net;
    /// the least of them.
    fn loop_nm(&self, from: &[usize], to: &[usize], bound: Option<f64>) -> Option<f64> {
        let s = &self.shapes;
        let n = s.n();
        let mut best: Option<f64> = None;
        for a in from {
            let Some(net) = s.pads[*a].net.as_deref() else {
                continue;
            };
            // A way through copper is no shorter than the straight line:
            // a part farther than the nearest found isn't measured.
            let at = s.pads[*a].at;
            let line = to
                .iter()
                .filter(|b| s.pads[**b].net.as_deref() == Some(net))
                .map(|b| {
                    let p = s.pads[*b].at;
                    let (dx, dy) = ((p.x - at.x) as f64, (p.y - at.y) as f64);
                    ryu_math::sqrt(dx * dx + dy * dy)
                })
                .fold(f64::INFINITY, f64::min);
            let limit = match (best, bound) {
                (Some(x), Some(y)) => Some(x.min(y)),
                (x, y) => x.or(y),
            };
            if limit.is_some_and(|b| line >= b) {
                continue;
            }
            let on: Vec<Tap> = to
                .iter()
                .filter(|b| s.pads[**b].net.as_deref() == Some(net))
                .map(|b| tap(&s.pads[*b], n))
                .collect();
            if on.is_empty() {
                continue;
            }
            let supply = self.paths(net);
            let Some(there) = supply
                .as_ref()
                .as_ref()
                .and_then(|g| g.distance(tap(&s.pads[*a], n), &on))
            else {
                continue;
            };
            // The way back: the part's nearest other pad to a via.
            let mut back: Option<f64> = None;
            for b in to {
                let Some(other) = s.pads[*b].net.as_deref().filter(|x| *x != net) else {
                    continue;
                };
                if let Some(d) = self.back(*b, other) {
                    back = Some(back.map_or(d, |x: f64| x.min(d)));
                }
            }
            if let Some(back) = back {
                let d = there + back;
                best = Some(best.map_or(d, |x| x.min(d)));
            }
        }
        best
    }

    /// The distance from the subject's pads to a part's, nm, measured
    /// so; `None` where it can't be measured, or (by loop) where it is
    /// sure to be no nearer than `bound`.
    pub fn distance(
        &self,
        by: NearBy,
        from: &[usize],
        to: &[usize],
        bound: Option<f64>,
    ) -> Option<f64> {
        match by {
            NearBy::Edge => self.edge(from, to),
            NearBy::Loop => self.loop_nm(from, to, bound),
        }
    }

    /// Pad `b`'s way back along `net` to the nearest via on it, nm.
    fn back(&self, b: usize, net: &str) -> Option<f64> {
        if let Some(d) = self.backs.lock().unwrap_or_else(|e| e.into_inner()).get(&b) {
            return *d;
        }
        let s = &self.shapes;
        let from = tap(&s.pads[b], s.n());
        let vias: Vec<Tap> = s
            .vias
            .iter()
            .filter(|v| v.net == net)
            .map(|v| Tap {
                at: v.at,
                layer: from.layer,
            })
            .collect();
        let d = self
            .paths(net)
            .as_ref()
            .as_ref()
            .and_then(|g| g.distance(from, &vias));
        self.backs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(b, d);
        d
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::length::tests::{pad_on, shapes, st, via};

    /// U1's pad 1 on `v3v3` at the origin; C1 with pad 1 on `v3v3` and pad
    /// 2 on `gnd`, `x` nm away along x; a via on `gnd` 1 mm past C1, and
    /// the two `v3v3` pads joined by a top track.
    pub(crate) fn u1_c1(x: i64) -> BoardView {
        let pads = vec![
            pad_on("b:U1/1", "v3v3", [0, 0], true, false),
            pad_on("b:C1/1", "v3v3", [x, 0], true, false),
            pad_on("b:C1/2", "gnd", [x + 1_000_000, 0], true, false),
        ];
        let tracks = vec![
            crate::board::pairs::tests::track("t1", "v3v3", 0, &[[0, 0], [x, 0]], 200_000),
            crate::board::pairs::tests::track(
                "t2",
                "gnd",
                0,
                &[[x + 1_000_000, 0], [x + 2_000_000, 0]],
                200_000,
            ),
        ];
        let vias = vec![via("v1", "gnd", [x + 2_000_000, 0], 0, 3)];
        BoardView::new("b", Arc::new(shapes(pads, tracks, vias)), st())
    }

    #[test]
    fn a_boards_parts_and_pads_are_found_by_name() {
        let v = u1_c1(2_000_000);
        assert!(v.placed("U1") && v.placed("C1") && !v.placed("R1"));
        assert_eq!(v.part("C1").len(), 2);
        assert_eq!(v.pad("U1", "1"), Some(0));
        assert_eq!(v.pad("U1", "2"), None);
    }

    #[test]
    fn edge_and_loop_measure_from_pad_to_pad() {
        let v = u1_c1(2_000_000);
        let (u, c) = (v.part("U1").to_vec(), v.part("C1").to_vec());
        // Pads are 0.6 mm squares 2 mm apart: 1.4 mm between edges.
        let e = v.distance(NearBy::Edge, &u, &c, None).unwrap();
        assert!((e - 1_400_000.0).abs() <= 1.0, "{e}");
        // The loop: 2 mm along v3v3, then 1 mm from C1/2 to the via.
        let l = v.distance(NearBy::Loop, &u, &c, None).unwrap();
        assert!(l > 2_500_000.0 && l < 3_500_000.0, "{l}");
    }
}
