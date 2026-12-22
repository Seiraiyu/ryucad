//! A box index by square cell: each item in every cell its box meets, so
//! a query asks only the items whose cells its box meets (16.C's split
//! check, 16.D's track ends).

use ryu_board::geom::{Point, Rect};
use std::collections::BTreeMap;

pub(crate) struct Grid {
    cell: i64,
    cells: BTreeMap<(i64, i64), Vec<usize>>,
}

impl Grid {
    /// 2 mm cells.
    pub(crate) const CELL: i64 = 2_000_000;

    fn span(&self, lo: i64, hi: i64) -> std::ops::RangeInclusive<i64> {
        lo.div_euclid(self.cell)..=hi.div_euclid(self.cell)
    }

    /// The items' boxes, by index in order.
    pub(crate) fn of(boxes: impl IntoIterator<Item = Rect>) -> Grid {
        let mut g = Grid {
            cell: Grid::CELL,
            cells: BTreeMap::new(),
        };
        for (i, b) in boxes.into_iter().enumerate() {
            for x in g.span(b.min.x, b.max.x) {
                for y in g.span(b.min.y, b.max.y) {
                    g.cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        g
    }

    /// The items whose cells `b` meets, in order, once each.
    pub(crate) fn near(&self, b: &Rect) -> Vec<usize> {
        let mut out = Vec::new();
        for x in self.span(b.min.x, b.max.x) {
            for y in self.span(b.min.y, b.max.y) {
                if let Some(v) = self.cells.get(&(x, y)) {
                    out.extend_from_slice(v);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// `b` grown by `d` on every side.
pub(crate) fn grown(b: &Rect, d: i64) -> Rect {
    Rect::new(
        Point::new(b.min.x - d, b.min.y - d),
        Point::new(b.max.x + d, b.max.y + d),
    )
}
