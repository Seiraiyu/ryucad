//! What joins on one schematic sheet, by KiCad's rules and exactly (the
//! points are integers): a point joins a wire it lies on, at an end or
//! in the middle; two wires join at a shared end, at an end on the
//! other's middle, or at a junction on both, never at crossing middles
//! alone; points at one place join (a power symbol's pin on a part's);
//! local and hierarchical labels of one name join. A no-connect marks
//! the pins at its place without joining anything. Buses carry nothing
//! here: their members join by their labels.

use super::sch::{Point, Sheet};
use std::collections::BTreeMap;

/// A pin's end on the sheet: its symbol (by index in `Sheet::symbols`),
/// its number and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinEnd {
    pub symbol: usize,
    pub number: String,
    pub at: Point,
}

/// What a point is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// A pin, by its index in the pins given.
    Pin(usize),
    /// A label, by its index in `Sheet::labels`.
    Label(usize),
    /// A sheet symbol's pin: the sheet's and the pin's indices.
    SheetPin(usize, usize),
    Junction,
}

/// The sheet's groups of joined items.
pub struct Connect {
    parent: Vec<usize>,
    /// Nodes `0..wires` are the wires; the rest are points.
    wires: usize,
    points: Vec<(Kind, Point)>,
    /// Pins at a no-connect's place.
    nc: Vec<bool>,
}

fn on_segment(p: Point, a: Point, b: Point) -> bool {
    let cross = i128::from(b[0] - a[0]) * i128::from(p[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(p[0] - a[0]);
    cross == 0
        && p[0] >= a[0].min(b[0])
        && p[0] <= a[0].max(b[0])
        && p[1] >= a[1].min(b[1])
        && p[1] <= a[1].max(b[1])
}

impl Connect {
    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            // The smaller root wins, so groups are the same whatever order
            // they were joined in.
            let (lo, hi) = (a.min(b), a.max(b));
            self.parent[hi] = lo;
        }
    }

    /// The group a pin (by its index in the pins given) is in.
    pub fn pin_group(&mut self, pin: usize) -> usize {
        let node = self.wires + self.point_index(Kind::Pin(pin));
        self.find(node)
    }

    /// The group a label is in.
    pub fn label_group(&mut self, label: usize) -> usize {
        let node = self.wires + self.point_index(Kind::Label(label));
        self.find(node)
    }

    /// The group a sheet symbol's pin is in.
    pub fn sheet_pin_group(&mut self, sheet: usize, pin: usize) -> usize {
        let node = self.wires + self.point_index(Kind::SheetPin(sheet, pin));
        self.find(node)
    }

    fn point_index(&self, k: Kind) -> usize {
        // Pins first, then labels, in their own orders.
        let pins = self.nc.len();
        match k {
            Kind::Pin(i) => i,
            Kind::Label(i) => pins + i,
            _ => self
                .points
                .iter()
                .position(|(x, _)| *x == k)
                .expect("every item given has a point"),
        }
    }

    /// Whether a pin is marked not connected.
    pub fn nc(&self, pin: usize) -> bool {
        self.nc[pin]
    }

    /// Every pin's group, in the order the pins were given.
    pub fn pin_groups(&mut self) -> Vec<usize> {
        (0..self.nc.len()).map(|i| self.pin_group(i)).collect()
    }
}

/// Joins what sheet `s` joins, its pins' ends as given.
pub fn connect(s: &Sheet, pins: &[PinEnd]) -> Connect {
    let mut points: Vec<(Kind, Point)> = Vec::new();
    for (i, p) in pins.iter().enumerate() {
        points.push((Kind::Pin(i), p.at));
    }
    for (i, l) in s.labels.iter().enumerate() {
        points.push((Kind::Label(i), l.at));
    }
    for (i, sh) in s.sheets.iter().enumerate() {
        for (j, p) in sh.pins.iter().enumerate() {
            points.push((Kind::SheetPin(i, j), p.at));
        }
    }
    for j in &s.junctions {
        points.push((Kind::Junction, *j));
    }
    let wires = s.wires.len();
    let mut c = Connect {
        parent: (0..wires + points.len()).collect(),
        wires,
        points: points.clone(),
        nc: vec![false; pins.len()],
    };
    // Points at one place.
    let mut at: BTreeMap<Point, Vec<usize>> = BTreeMap::new();
    for (i, (_, p)) in points.iter().enumerate() {
        at.entry(*p).or_default().push(wires + i);
    }
    for nodes in at.values() {
        for w in nodes.windows(2) {
            c.union(w[0], w[1]);
        }
    }
    // Points on wires, and wires' ends on wires: each wire tests only what
    // lies within its span in x, found in lists sorted by x, so a sheet of
    // thousands of wires isn't quadratic.
    let mut by_x: Vec<(i64, usize)> = points
        .iter()
        .enumerate()
        .map(|(i, (_, p))| (p[0], wires + i))
        .collect();
    by_x.sort_unstable();
    let mut ends_by_x: Vec<(i64, usize, Point)> = s
        .wires
        .iter()
        .enumerate()
        .flat_map(|(vi, v)| v.pts.iter().map(move |e| (e[0], vi, *e)))
        .collect();
    ends_by_x.sort_unstable();
    for (wi, w) in s.wires.iter().enumerate() {
        let [a, b] = w.pts;
        let (lo, hi) = (a[0].min(b[0]), a[0].max(b[0]));
        let from = by_x.partition_point(|&(x, _)| x < lo);
        for &(x, node) in &by_x[from..] {
            if x > hi {
                break;
            }
            if on_segment(points[node - wires].1, a, b) {
                c.union(wi, node);
            }
        }
        let from = ends_by_x.partition_point(|&(x, _, _)| x < lo);
        for &(x, vi, e) in &ends_by_x[from..] {
            if x > hi {
                break;
            }
            if vi != wi && on_segment(e, a, b) {
                c.union(wi, vi);
            }
        }
    }
    // Labels of one name, of any kind: KiCad joins a local label to a
    // global one of its name on the same sheet (lpddr4-test-board's
    // supply sheet: a local VDD1V1 and a global VDD1V1, one net in
    // KiCad's netlist).
    let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, l) in s.labels.iter().enumerate() {
        let node = wires + i + pins.len();
        match by_name.get(l.text.as_str()) {
            Some(&first) => c.union(first, node),
            None => {
                by_name.insert(&l.text, node);
            }
        }
    }
    // No-connects mark the pins at their places.
    for n in &s.no_connects {
        for (i, p) in pins.iter().enumerate() {
            if p.at == *n {
                c.nc[i] = true;
            }
        }
    }
    c
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::kicad::sch::{Label, LabelKind, Line};

    fn wire(a: Point, b: Point) -> Line {
        Line { pts: [a, b] }
    }

    fn pin(symbol: usize, number: &str, at: Point) -> PinEnd {
        PinEnd {
            symbol,
            number: number.into(),
            at,
        }
    }

    fn label(kind: LabelKind, text: &str, at: Point) -> Label {
        Label {
            kind,
            text: text.into(),
            at,
            shape: None,
            uuid: String::new(),
        }
    }

    #[test]
    fn a_t_joins_and_a_crossing_doesnt_without_a_junction() {
        let mut s = Sheet::default();
        // A horizontal wire; a vertical one crossing its middle; a third
        // ending on its middle.
        s.wires = vec![
            wire([0, 0], [10, 0]),
            wire([5, -5], [5, 5]),
            wire([3, 0], [3, -8]),
        ];
        let pins = [
            pin(0, "1", [0, 0]),
            pin(1, "1", [5, 5]),
            pin(2, "1", [3, -8]),
        ];
        let mut c = connect(&s, &pins);
        let g = c.pin_groups();
        assert_eq!(g[0], g[2], "the T at (3, 0) joins");
        assert_ne!(g[0], g[1], "a crossing alone doesn't");
        s.junctions.push([5, 0]);
        let mut c = connect(&s, &pins);
        let g = c.pin_groups();
        assert_eq!(g[0], g[1], "a junction on the crossing joins");
    }

    #[test]
    fn pins_join_on_wires_on_pins_and_by_labels() {
        let mut s = Sheet::default();
        s.wires = vec![
            wire([0, 0], [10, 0]),
            wire([20, 0], [30, 0]),
            wire([0, 10], [6, 16]),
        ];
        s.labels = vec![
            label(LabelKind::Local, "MID", [4, 0]),
            label(LabelKind::Local, "MID", [25, 0]),
            label(LabelKind::Global, "MID", [100, 100]),
        ];
        let pins = [
            pin(0, "1", [7, 0]),   // a pin on a wire's middle
            pin(1, "1", [30, 0]),  // on the other wire's end
            pin(2, "1", [50, 50]), // alone…
            pin(3, "1", [50, 50]), // …but on another pin
            pin(4, "1", [3, 13]),  // on a diagonal's exact point
            pin(5, "1", [3, 14]),  // beside it
        ];
        let mut c = connect(&s, &pins);
        let g = c.pin_groups();
        assert_eq!(g[0], g[1], "two wires named MID by local labels join");
        assert_eq!(g[2], g[3]);
        assert_ne!(g[0], g[2]);
        assert_eq!(
            c.label_group(2),
            g[0],
            "a global label joins the local labels of its name on its sheet"
        );
        assert_ne!(g[4], g[5]);
        let w = c.find(2);
        assert_eq!(g[4], w);
    }

    #[test]
    fn a_no_connect_marks_its_pin_and_joins_nothing() {
        let mut s = Sheet::default();
        s.no_connects = vec![[0, 0]];
        let pins = [pin(0, "1", [0, 0]), pin(1, "1", [5, 0])];
        let mut c = connect(&s, &pins);
        assert!(c.nc(0) && !c.nc(1));
        let g = c.pin_groups();
        assert_ne!(g[0], g[1]);
    }

    #[test]
    fn a_ladder_of_thousands_of_wires_joins_by_its_rungs() {
        // 2,000 vertical wires, each with a rung's end on its middle from
        // the one before: every pin joins, and quickly.
        let mut s = Sheet::default();
        let n = 2000;
        for i in 0..n {
            s.wires.push(wire([i * 10, 0], [i * 10, 100]));
            if i > 0 {
                s.wires.push(wire([(i - 1) * 10, 50], [i * 10, 50]));
            }
        }
        let pins: Vec<PinEnd> = (0..n)
            .map(|i| pin(usize::try_from(i).unwrap(), "1", [i * 10, 100]))
            .collect();
        let mut c = connect(&s, &pins);
        let g = c.pin_groups();
        assert!(g.iter().all(|x| *x == g[0]));
        s.wires
            .retain(|w| !(w.pts[0][1] == 50 && w.pts[0][0] == (n - 2) * 10));
        let mut c = connect(&s, &pins);
        let g = c.pin_groups();
        assert_ne!(
            g[0], g[1999],
            "the last rung gone, the last wire stands apart"
        );
        assert_eq!(g[0], g[1998]);
    }

    #[test]
    fn buses_join_nothing() {
        let mut s = Sheet::default();
        s.buses = vec![wire([0, 0], [10, 0])];
        let pins = [pin(0, "1", [0, 0]), pin(1, "1", [10, 0])];
        let mut c = connect(&s, &pins);
        let g = c.pin_groups();
        assert_ne!(g[0], g[1]);
    }
}
