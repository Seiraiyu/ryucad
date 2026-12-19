//! A board view on a sheet (design 1357): board nanometres mapped to
//! sheet millimetres about the outline's middle, mirrored for a view from
//! the bottom; the fabrication content (outline, cutouts, slots, and each
//! drilled hole by its drill table row's mark) and its caption.

use super::View;
use crate::board::shapes::{BoardShapes, HoleInfo};
use ryu_board::geom::Edge;
use ryu_copper::layout::HoleShape;
use ryu_draw::geom::{Path, Segment};
use ryu_draw::symbol::{CAP, Symbol};
use ryu_draw::{Anchor, Colour, Item, LineKind, P, Standard};
use std::f64::consts::PI;

/// A drill mark's em on the sheet, millimetres.
pub const MARK: f64 = 2.0;
/// Below a view's box to its caption's first line.
pub const CAPTION: f64 = 8.0;

/// Board to sheet: about the outline's middle to the view's `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Map {
    pub at: P,
    pub centre: [f64; 2],
    /// Sheet millimetres per board nanometre.
    pub k: f64,
    pub mirror: bool,
    /// The outline's box, board nanometres.
    pub board: [[i64; 2]; 2],
}

impl Map {
    /// `view`'s map over `file`'s outline; `None` when the outline doesn't
    /// read or the view has no place or scale yet.
    pub fn of(view: &View, file: &crate::board::file::Board) -> Option<Map> {
        let c = crate::board::outline::contour(&file.outline).ok()?;
        let r = c.bounds();
        let at = view.at?;
        Some(Map {
            at: [at[0] as f64 / 1e6, at[1] as f64 / 1e6],
            centre: [
                (r.min.x + r.max.x) as f64 / 2.0,
                (r.min.y + r.max.y) as f64 / 2.0,
            ],
            k: view.scale?.k() / 1e6,
            mirror: view.side == super::Side::Bottom,
            board: [[r.min.x, r.min.y], [r.max.x, r.max.y]],
        })
    }

    pub fn p(&self, q: [i64; 2]) -> P {
        self.pf([q[0] as f64, q[1] as f64])
    }

    pub fn pf(&self, q: [f64; 2]) -> P {
        let x = (q[0] - self.centre[0]) * self.k;
        let y = (q[1] - self.centre[1]) * self.k;
        [
            self.at[0] + if self.mirror { -x } else { x },
            self.at[1] + y,
        ]
    }

    /// The outline's box on the sheet.
    pub fn bounds(&self) -> [P; 2] {
        let a = self.p(self.board[0]);
        let b = self.p(self.board[1]);
        [
            [a[0].min(b[0]), a[1].min(b[1])],
            [a[0].max(b[0]), a[1].max(b[1])],
        ]
    }

    /// A board-space path (nanometres, as f64) on the sheet: points
    /// mapped, arcs scaled and, mirrored, turned the other way.
    pub fn path(&self, p: &Path) -> Path {
        Path {
            start: self.pf(p.start),
            segments: p
                .segments
                .iter()
                .map(|s| match s {
                    Segment::Line(q) => Segment::Line(self.pf(*q)),
                    Segment::Arc {
                        centre,
                        radius,
                        from,
                        sweep,
                    } => Segment::Arc {
                        centre: self.pf(*centre),
                        radius: radius * self.k,
                        from: if self.mirror { PI - from } else { *from },
                        sweep: if self.mirror { -sweep } else { *sweep },
                    },
                    other => other.clone(),
                })
                .collect(),
            closed: p.closed,
        }
    }

    /// A ryu-draw place view: its centre and the outline's sheet box.
    pub fn place(&self) -> ryu_draw::place::View {
        ryu_draw::place::View {
            at: self.at,
            bounds: self.bounds(),
        }
    }
}

/// Board edges as a board-space path, `closed` or not.
pub fn edges_path(e: &[Edge], closed: bool) -> Option<Path> {
    let f = |p: ryu_board::geom::Point| [p.x as f64, p.y as f64];
    let segments = e
        .iter()
        .map(|e| match e {
            Edge::Segment(s) => Segment::Line(f(s.b)),
            Edge::Arc(a) => {
                let s = a.start.minus(a.centre);
                let sweep = a.sweep();
                Segment::Arc {
                    centre: f(a.centre),
                    radius: a.radius(),
                    from: ryu_math::atan2(s.1 as f64, s.0 as f64),
                    sweep: if a.dir == ryu_board::geom::Dir::Cw {
                        -sweep
                    } else {
                        sweep
                    },
                }
            }
        })
        .collect();
    Some(Path {
        start: f(e.first()?.start()),
        segments,
        closed,
    })
}

/// A board contour as a closed board-space path.
pub fn contour_path(c: &crate::board::file::Contour) -> Option<Path> {
    let c = crate::board::outline::contour(c).ok()?;
    edges_path(c.edges(), true)
}

/// A shape in line form (design 1357's `layers` content and the assembly
/// view's outlines): each stroke's centreline, open, and each region's
/// outer and hole contours, closed. Negative pieces and swept ones (a
/// pen that is a shape) are left out: a drawing shows what is there.
pub fn shape_paths(s: &ryu_board::shape::Shape) -> Vec<Path> {
    use ryu_board::model::Polarity;
    use ryu_board::shape::Piece;
    let mut out = Vec::new();
    for part in s.parts.iter().filter(|p| p.polarity == Polarity::Positive) {
        match &part.piece {
            Piece::Stroke(st) => out.extend(edges_path(&st.path, false)),
            Piece::Region(r) => {
                out.extend(edges_path(r.outer.edges(), true));
                for h in &r.holes {
                    out.extend(edges_path(h.edges(), true));
                }
            }
            Piece::Swept { .. } => {}
        }
    }
    out
}

/// A slot's outline: its two half circles and the lines between.
fn slot_path(a: [f64; 2], b: [f64; 2], d: f64) -> Path {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = ryu_math::hypot(dx, dy).max(f64::MIN_POSITIVE);
    let u = [dx / len, dy / len];
    let n = [-u[1], u[0]];
    let r = d / 2.0;
    let at = |c: [f64; 2], s: f64| [c[0] + s * n[0] * r, c[1] + s * n[1] * r];
    let from_n = ryu_math::atan2(n[1], n[0]);
    Path {
        start: at(a, 1.0),
        segments: vec![
            Segment::Line(at(b, 1.0)),
            Segment::Arc {
                centre: b,
                radius: r,
                from: from_n,
                sweep: -PI,
            },
            Segment::Line(at(a, -1.0)),
            Segment::Arc {
                centre: a,
                radius: r,
                from: from_n + PI,
                sweep: -PI,
            },
        ],
        closed: true,
    }
}

/// What a view drew and its outline's box on the sheet.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    pub items: Vec<Item>,
    pub bounds: [P; 2],
}

/// The fabrication content of `view`: `mark` gives each hole its drill
/// table row (Task 14's `tables::mark_of`).
pub fn fabrication(
    file: &crate::board::file::Board,
    shapes: &BoardShapes,
    m: &Map,
    standard: Standard,
    mark: &dyn Fn(&HoleInfo) -> usize,
) -> Drawn {
    let visible = standard.stroke(LineKind::Visible);
    let thin = standard.stroke(LineKind::Thin);
    let mut items = Vec::new();
    for c in std::iter::once(&file.outline).chain(&file.cutouts) {
        if let Some(p) = contour_path(c) {
            items.push(Item::Path {
                path: m.path(&p),
                stroke: Some(visible.clone()),
                fill: None,
            });
        }
    }
    for h in &shapes.holes {
        let centre = match h.shape {
            HoleShape::Round { at, .. } => [at.x as f64, at.y as f64],
            HoleShape::Slot { a, b, d } => {
                let (a, b) = ([a.x as f64, a.y as f64], [b.x as f64, b.y as f64]);
                items.push(Item::Path {
                    path: m.path(&slot_path(a, b, d as f64)),
                    stroke: Some(thin.clone()),
                    fill: None,
                });
                [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
            }
        };
        let c = m.pf(centre);
        let n = u8::try_from(mark(h)).unwrap_or(u8::MAX);
        let at = [c[0] - 0.45 * MARK, c[1] - CAP / 2.0 * MARK];
        items.extend(Symbol::Drill(n).items(at, MARK, 0.0, &thin));
    }
    Drawn {
        items,
        bounds: m.bounds(),
    }
}

/// A view's caption, centred under its outline's box `bounds`, its first
/// line [`CAPTION`] below `low` (the lowest of the box and what its
/// dimensions drew under it): what it shows, the side when from below,
/// and the scale.
pub fn caption(view: &View, bounds: [P; 2], low: f64, standard: Standard) -> Vec<Item> {
    let sz = ryu_draw::dim::text_size(standard);
    let mid = (bounds[0][0] + bounds[1][0]) / 2.0;
    let mut lines = vec!["FABRICATION VIEW".to_owned()];
    if view.side == super::Side::Bottom {
        lines.push("VIEW FROM BOTTOM".into());
    }
    if let Some(s) = view.scale {
        lines.push(format!("SCALE {s}"));
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(i, t)| Item::Text {
            text: t,
            at: [mid, low.min(bounds[0][1]) - CAPTION - 1.6 * sz * i as f64],
            size: sz,
            angle: 0.0,
            anchor: Anchor::Middle,
            colour: Colour::BLACK,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::document::{Content, Key, Scale, Side, View};

    fn view(side: Side) -> View {
        View {
            sheet: Key {
                kind: 's',
                number: 1,
            },
            at: Some([200_000_000, 150_000_000]),
            scale: Some(Scale { sheet: 2, board: 1 }),
            side,
            content: Content::Fabrication,
            outlines: None,
            designators: None,
            values: None,
            pin1: None,
            polarity: None,
            dnp: None,
        }
    }

    #[test]
    fn a_shapes_strokes_are_their_centrelines_and_its_regions_their_contours() {
        use ryu_board::geom::{Contour, Edge, Pen, Point, Region, Stroke};
        use ryu_board::model::Polarity;
        use ryu_board::shape::{Part, Piece, Shape};
        let p = |x, y| Point { x, y };
        let square = Contour::new(vec![
            Edge::line(p(0, 0), p(1_000_000, 0)),
            Edge::line(p(1_000_000, 0), p(1_000_000, 1_000_000)),
            Edge::line(p(1_000_000, 1_000_000), p(0, 1_000_000)),
            Edge::line(p(0, 1_000_000), p(0, 0)),
        ])
        .unwrap();
        let tri = Contour::new(vec![
            Edge::line(p(0, 0), p(10, 0)),
            Edge::line(p(10, 0), p(10, 10)),
            Edge::line(p(10, 10), p(0, 0)),
        ])
        .unwrap();
        let s = Shape {
            parts: vec![
                Part {
                    polarity: Polarity::Positive,
                    piece: Piece::Stroke(Stroke {
                        path: vec![Edge::line(p(0, 0), p(2_000_000, 0))],
                        pen: Pen::Round(100_000),
                    }),
                },
                Part {
                    polarity: Polarity::Positive,
                    piece: Piece::Region(Region::solid(square)),
                },
                Part {
                    polarity: Polarity::Negative,
                    piece: Piece::Region(Region::solid(tri)),
                },
            ],
            ..Default::default()
        };
        let paths = shape_paths(&s);
        // The stroke open along its centreline, the region closed; the
        // negative piece left out.
        assert_eq!(paths.len(), 2);
        assert!(!paths[0].closed);
        assert_eq!(paths[0].start, [0.0, 0.0]);
        assert!(paths[1].closed);
        assert_eq!(paths[1].segments.len(), 4);
    }

    #[test]
    fn a_view_draws_its_outline_cutouts_and_a_mark_per_hole() {
        let (file, shapes) = crate::board::document::resolve::tests::fixture();
        let v = view(Side::Top);
        let m = Map::of(&v, &file).unwrap();
        // The board's middle at the view's centre, 2:1.
        assert_eq!(m.p([20_000_000, 15_000_000]), [200.0, 150.0]);
        assert_eq!(m.p([40_000_000, 15_000_000]), [240.0, 150.0]);
        let d = fabrication(&file, &shapes, &m, Standard::Asme, &|_| 0);
        assert_eq!(d.bounds, [[160.0, 120.0], [240.0, 180.0]]);
        // Outline, cutout, slot outline, 10 marks of two plus strokes.
        let paths = d
            .items
            .iter()
            .filter(|i| matches!(i, Item::Path { .. }))
            .count();
        assert_eq!(paths, 1 + 1 + 1 + 10 * 2);
        assert!(!d.items.iter().any(|i| matches!(i, Item::Text { .. })));
        let texts = |items: &[Item]| -> Vec<(String, f64)> {
            items
                .iter()
                .filter_map(|i| match i {
                    Item::Text { text, at, .. } => Some((text.clone(), at[1])),
                    _ => None,
                })
                .collect()
        };
        let c = texts(&caption(&v, d.bounds, 100.0, Standard::Asme));
        let words: Vec<&str> = c.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(words, ["FABRICATION VIEW", "SCALE 2:1"]);
        // Below what stands under the view, else below the view.
        assert_eq!(c[0].1, 100.0 - CAPTION);
        assert_eq!(
            texts(&caption(&v, d.bounds, 500.0, Standard::Asme))[0].1,
            120.0 - CAPTION
        );
        // From the bottom: mirrored, and it says so.
        let v = view(Side::Bottom);
        let m = Map::of(&v, &file).unwrap();
        assert_eq!(m.p([40_000_000, 15_000_000]), [160.0, 150.0]);
        let d = fabrication(&file, &shapes, &m, Standard::Asme, &|_| 0);
        assert!(
            caption(&v, d.bounds, d.bounds[0][1], Standard::Asme)
                .iter()
                .any(|i| matches!(i, Item::Text { text, .. } if text == "VIEW FROM BOTTOM"))
        );
    }

    #[test]
    fn an_arc_edge_ends_where_the_file_says_either_way() {
        use crate::board::file::{Contour, Op};
        let mm = 1_000_000;
        // A half disc: a line along the bottom, then an arc over the top,
        // counterclockwise and then clockwise (the same edges reversed).
        let ccw = Contour {
            start: [0, 0],
            edges: vec![
                Op::Line { to: [20 * mm, 0] },
                Op::Arc {
                    mid: [10 * mm, 10 * mm],
                    to: [0, 0],
                },
            ],
        };
        let cw = Contour {
            start: [0, 0],
            edges: vec![
                Op::Arc {
                    mid: [10 * mm, 10 * mm],
                    to: [20 * mm, 0],
                },
                Op::Line { to: [0, 0] },
            ],
        };
        for c in [ccw, cw] {
            let p = contour_path(&c).unwrap();
            for (seg, op) in p.segments.iter().zip(&c.edges) {
                let to = match op {
                    Op::Line { to } | Op::Arc { to, .. } => *to,
                };
                let end = seg.end();
                assert!((end[0] - to[0] as f64).abs() < 1.0 && (end[1] - to[1] as f64).abs() < 1.0);
                if let Op::Arc { mid, .. } = op {
                    // Its middle passes the file's mid point.
                    let ryu_draw::geom::Segment::Arc {
                        centre,
                        radius,
                        from,
                        sweep,
                    } = seg
                    else {
                        panic!()
                    };
                    let (s, co) = ryu_math::sin_cos(from + sweep / 2.0);
                    let m = [centre[0] + radius * co, centre[1] + radius * s];
                    assert!(
                        (m[0] - mid[0] as f64).abs() < 1.0 && (m[1] - mid[1] as f64).abs() < 1.0
                    );
                }
            }
        }
    }
}
