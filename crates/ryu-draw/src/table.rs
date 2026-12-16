//! Tables drawn on a sheet (design 1357, ryucad's BOM and hole tables
//! generalised): a header row and rows of cells in columns as wide as
//! their widest cell, a thick frame and thin rules, continued in blocks
//! beside the first where the sheet has no room for every row.
//!
//! Every length is in sheet millimetres.

use crate::dim::Drawn;
use crate::geom::P;
use crate::item::{Anchor, Item};
use crate::style::{Colour, LineKind, Standard};
use crate::symbol::{self, Run};

/// One cell: plain text, or runs of text and symbols.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Text(String),
    Runs(Vec<Run>),
}

impl Cell {
    fn width(&self, size: f64) -> f64 {
        match self {
            Cell::Text(t) => crate::font::width(t, size),
            Cell::Runs(r) => symbol::width(r, size),
        }
    }
}

/// Which way a table grows from its corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grow {
    /// From its lower right corner up, its header at the bottom, its
    /// blocks continuing to the left (ASME Y14.34's parts list).
    Up,
    /// From its upper left corner down, its header at the top, its
    /// blocks continuing to the right.
    Down,
}

/// A table's cells and sizes.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub header: Vec<Cell>,
    pub rows: Vec<Vec<Cell>>,
    /// Its text's size, a cell's padding each side, and a row's height.
    pub size: f64,
    pub pad: f64,
    pub row: f64,
}

impl Table {
    /// A table of `header` and `rows`, its text 2.5 mm high in rows 6 mm
    /// apart, its cells padded 1.5 mm.
    pub fn new(header: Vec<Cell>, rows: Vec<Vec<Cell>>) -> Table {
        Table {
            header,
            rows,
            size: 2.5,
            pad: 1.5,
            row: 6.0,
        }
    }

    /// Each column's width: its widest cell, padded.
    pub fn widths(&self) -> Vec<f64> {
        (0..self.header.len())
            .map(|c| {
                std::iter::once(&self.header[c])
                    .chain(self.rows.iter().filter_map(|r| r.get(c)))
                    .map(|cell| cell.width(self.size) + 2.0 * self.pad)
                    .fold(0.0, f64::max)
            })
            .collect()
    }
}

/// A table as drawn: its items, each block's box, and how many blocks.
#[derive(Clone, Debug, Default)]
pub struct Laid {
    pub drawn: Drawn,
    pub blocks: usize,
}

/// Draws `table` from `corner`, growing `grow`, with `room` millimetres
/// of height for each block (its header included): as many rows as fit
/// in a block, one at least, then the next block 4 mm beside it.
pub fn draw(style: Standard, table: &Table, corner: P, grow: Grow, room: f64) -> Laid {
    let (tsz, pad, rh) = (table.size, table.pad, table.row);
    let widths = table.widths();
    let width: f64 = widths.iter().sum();
    let per = ((room / rh).floor() as usize).saturating_sub(1).max(1);
    let text_stroke = style.stroke(LineKind::Dimension);
    let line = |kind: LineKind, pts: &[P]| crate::dim::stroke(style, kind, pts, Colour::BLACK);
    let mut items = Vec::new();
    let mut boxes = Vec::new();
    let chunks: Vec<&[Vec<Cell>]> = if table.rows.is_empty() {
        vec![&[][..]]
    } else {
        table.rows.chunks(per).collect()
    };
    for (b, chunk) in chunks.iter().enumerate() {
        let n = chunk.len() + 1;
        let (left, right, lo, hi) = match grow {
            Grow::Up => {
                let right = corner[0] - b as f64 * (width + 4.0);
                let left = right - width;
                (
                    left,
                    right,
                    [left, corner[1]],
                    [right, corner[1] + rh * n as f64],
                )
            }
            Grow::Down => {
                let left = corner[0] + b as f64 * (width + 4.0);
                let right = left + width;
                (
                    left,
                    right,
                    [left, corner[1] - rh * n as f64],
                    [right, corner[1]],
                )
            }
        };
        items.push(line(
            LineKind::Visible,
            &[lo, [hi[0], lo[1]], hi, [lo[0], hi[1]], lo],
        ));
        boxes.push([lo, hi]);
        for j in 1..n {
            let y = match grow {
                Grow::Up => corner[1] + rh * j as f64,
                Grow::Down => corner[1] - rh * j as f64,
            };
            items.push(line(LineKind::Thin, &[[left, y], [right, y]]));
        }
        let mut x = left;
        for (c, w) in widths.iter().enumerate() {
            if c > 0 {
                items.push(line(LineKind::Thin, &[[x, lo[1]], [x, hi[1]]]));
            }
            let cells =
                std::iter::once(&table.header[c]).chain(chunk.iter().filter_map(|r| r.get(c)));
            for (j, cell) in cells.enumerate() {
                let y = match grow {
                    Grow::Up => corner[1] + rh * j as f64 + (rh - tsz * symbol::CAP) / 2.0,
                    Grow::Down => corner[1] - rh * (j + 1) as f64 + (rh - tsz * symbol::CAP) / 2.0,
                };
                match cell {
                    Cell::Text(t) => items.push(Item::Text {
                        text: t.clone(),
                        at: [x + pad, y],
                        size: tsz,
                        angle: 0.0,
                        anchor: Anchor::Start,
                        colour: Colour::BLACK,
                    }),
                    Cell::Runs(r) => items.extend(symbol::draw(
                        r,
                        [x + pad, y],
                        tsz,
                        0.0,
                        Anchor::Start,
                        Colour::BLACK,
                        &text_stroke,
                    )),
                }
            }
            x += w;
        }
    }
    Laid {
        drawn: Drawn {
            items,
            lines: Vec::new(),
            boxes,
        },
        blocks: chunks.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Cell {
        Cell::Text(t.into())
    }

    fn table(rows: usize) -> Table {
        Table::new(
            vec![text("ITEM"), text("PART")],
            (1..=rows)
                .map(|i| vec![text(&i.to_string()), text("bracket")])
                .collect(),
        )
    }

    #[test]
    fn columns_take_their_widest_cell_and_rows_continue_in_blocks() {
        let t = table(5);
        let w = t.widths();
        assert_eq!(w[0], crate::font::width("ITEM", 2.5) + 3.0);
        assert_eq!(w[1], crate::font::width("bracket", 2.5) + 3.0);
        // Room for a header and three rows: two blocks, the second left.
        let up = draw(Standard::Asme, &t, [400.0, 50.0], Grow::Up, 24.0);
        assert_eq!(up.blocks, 2);
        let [a, b] = [up.drawn.boxes[0], up.drawn.boxes[1]];
        assert_eq!(a[1], [400.0, 50.0 + 6.0 * 4.0]);
        assert!(b[1][0] < a[0][0]);
        let down = draw(Standard::Iso, &t, [10.0, 200.0], Grow::Down, 1000.0);
        assert_eq!(down.blocks, 1);
        assert_eq!(down.drawn.boxes[0][0][1], 200.0 - 6.0 * 6.0);
        // An empty table is its header.
        let none = draw(Standard::Asme, &table(0), [100.0, 100.0], Grow::Up, 50.0);
        assert_eq!((none.blocks, none.drawn.boxes[0][1][1]), (1, 106.0));
    }

    #[test]
    fn a_plain_cell_is_one_text_even_empty_and_runs_drop_empty_text() {
        let t = Table::new(
            vec![text("")],
            vec![vec![Cell::Runs(vec![Run::Text(String::new())])]],
        );
        let l = draw(Standard::Asme, &t, [0.0, 0.0], Grow::Down, 100.0);
        let texts = l
            .drawn
            .items
            .iter()
            .filter(|i| matches!(i, Item::Text { .. }))
            .count();
        assert_eq!(texts, 1);
    }
}
