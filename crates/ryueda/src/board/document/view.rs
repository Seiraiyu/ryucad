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

/// A designator's size on the sheet, millimetres: its least and most.
pub const DESIGNATOR: [f64; 2] = [1.0, 2.5];
/// Pin 1's dot, millimetres across.
pub const PIN1: f64 = 0.6;

/// The assembly content (ryueda 20.E): the outline and cutouts, and each
/// part on the view's side by `view`'s switches: its fab outline (its
/// courtyard where the footprint has no fab layer), designator, value,
/// pin-1 dot, cathode bar or `+`, and DNP parts crossed.
pub fn assembly(
    file: &crate::board::file::Board,
    shapes: &BoardShapes,
    parts: &[super::parts::Part],
    view: &View,
    m: &Map,
    standard: Standard,
) -> Drawn {
    use super::Class;
    use super::marks::Mark;
    let visible = standard.stroke(LineKind::Visible);
    let thin = standard.stroke(LineKind::Thin);
    let bottom = view.side == super::Side::Bottom;
    let side = if bottom { "bottom" } else { "top" };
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
    let fab = shapes.layers.get(&format!("fab.{side}"));
    let text = |items: &mut Vec<Item>, t: &str, at: P, size: f64, angle: f64| {
        items.push(Item::Text {
            text: t.to_owned(),
            at,
            size,
            angle,
            anchor: Anchor::Middle,
            colour: Colour::BLACK,
        });
    };
    // Each owner's fab shapes and courtyards, in the board's order, found
    // once rather than a scan of both a part (ryueda 20.E).
    let mut fab_of: std::collections::HashMap<&str, Vec<&ryu_board::shape::Shape>> =
        std::collections::HashMap::new();
    for (o, sh) in fab.into_iter().flatten() {
        fab_of.entry(o.as_str()).or_default().push(sh);
    }
    let mut court_of: std::collections::HashMap<&str, Vec<&ryu_board::shape::Shape>> =
        std::collections::HashMap::new();
    for c in &shapes.courtyards {
        court_of.entry(c.owner.as_str()).or_default().push(&c.shape);
    }
    for part in parts.iter().filter(|p| p.bottom == bottom) {
        let of =
            |by: &std::collections::HashMap<&str, Vec<&ryu_board::shape::Shape>>| -> Vec<Path> {
                by.get(part.owner.as_str())
                    .into_iter()
                    .flatten()
                    .flat_map(|s| shape_paths(s))
                    .collect()
            };
        let mut paths = of(&fab_of);
        if paths.is_empty() {
            paths = of(&court_of);
        }
        let sheet: Vec<Path> = paths.iter().map(|p| m.path(p)).collect();
        let at = m.p(part.at);
        let bx = sheet
            .iter()
            .map(Path::bounds)
            .reduce(|a, b| {
                [
                    [a[0][0].min(b[0][0]), a[0][1].min(b[0][1])],
                    [a[1][0].max(b[1][0]), a[1][1].max(b[1][1])],
                ]
            })
            .unwrap_or([[at[0] - 1.0, at[1] - 1.0], [at[0] + 1.0, at[1] + 1.0]]);
        if view.shows(Class::Outlines) {
            items.extend(sheet.into_iter().map(|path| Item::Path {
                path,
                stroke: Some(thin.clone()),
                fill: None,
            }));
        }
        let (w, h) = (bx[1][0] - bx[0][0], bx[1][1] - bx[0][1]);
        let mid = [(bx[0][0] + bx[1][0]) / 2.0, (bx[0][1] + bx[1][1]) / 2.0];
        let size = (w.min(h) * 0.4).clamp(DESIGNATOR[0], DESIGNATOR[1]);
        let angle = if h > w { PI / 2.0 } else { 0.0 };
        let base = [mid[0], mid[1] - size / 2.0 * 0.7];
        if view.shows(Class::Designators) {
            text(&mut items, &part.label, base, size, angle);
        }
        let mut under = 1.0;
        if view.shows(Class::Values)
            && let Some(v) = &part.value
        {
            text(
                &mut items,
                v,
                [base[0], base[1] - 1.3 * size * under],
                size * 0.7,
                angle,
            );
            under += 1.0;
        }
        if part.dnp && view.shows(Class::Dnp) {
            let line = |a: P, b: P| Item::Path {
                path: Path::polyline(&[a, b], false),
                stroke: Some(thin.clone()),
                fill: None,
            };
            items.push(line(bx[0], bx[1]));
            items.push(line([bx[0][0], bx[1][1]], [bx[1][0], bx[0][1]]));
            text(
                &mut items,
                "DNP",
                [base[0], base[1] - 1.3 * size * under],
                size * 0.7,
                0.0,
            );
        }
        let Some(pad) = part.marks.pad.map(|q| m.p(q)) else {
            continue;
        };
        // Away from the part's middle, past the pad.
        let away = ryu_draw::place::unit([pad[0] - mid[0], pad[1] - mid[1]]);
        let out = |d: f64| [pad[0] + away[0] * d, pad[1] + away[1] * d];
        match &part.marks.mark {
            Mark::Pin1(_) if view.shows(Class::Pin1) => {
                items.push(Item::Path {
                    path: Path::circle(out(PIN1 * 1.5), PIN1 / 2.0),
                    stroke: None,
                    fill: Some(Colour::BLACK),
                });
            }
            Mark::Cathode(_) if view.shows(Class::Polarity) => {
                let c = out(PIN1);
                let n = [-away[1], away[0]];
                let mut bar = visible.clone();
                bar.width = 0.3;
                items.push(Item::Path {
                    path: Path::polyline(
                        &[[c[0] - n[0], c[1] - n[1]], [c[0] + n[0], c[1] + n[1]]],
                        false,
                    ),
                    stroke: Some(bar),
                    fill: None,
                });
            }
            Mark::Plus(_) if view.shows(Class::Polarity) => {
                let c = out(PIN1 * 2.0);
                text(&mut items, "+", [c[0], c[1] - 0.5], 1.5, 0.0);
            }
            _ => {}
        }
    }
    Drawn {
        items,
        bounds: m.bounds(),
    }
}

/// The `layers` content (ryueda 20.E): each named layer's shapes as
/// `board render` selects them, in line form (thin); `outline` the
/// outline and cutouts (visible), `drill` each hole's outline. A layer the
/// board doesn't have draws nothing.
pub fn layers(
    file: &crate::board::file::Board,
    shapes: &BoardShapes,
    names: &[String],
    m: &Map,
    standard: Standard,
) -> Drawn {
    let visible = standard.stroke(LineKind::Visible);
    let thin = standard.stroke(LineKind::Thin);
    let mut items = Vec::new();
    let put = |items: &mut Vec<Item>, p: &Path, s: &ryu_draw::Stroke| {
        items.push(Item::Path {
            path: m.path(p),
            stroke: Some(s.clone()),
            fill: None,
        });
    };
    for name in names {
        match name.as_str() {
            "outline" => {
                for c in std::iter::once(&file.outline).chain(&file.cutouts) {
                    if let Some(p) = contour_path(c) {
                        put(&mut items, &p, &visible);
                    }
                }
            }
            "drill" => {
                for h in &shapes.holes {
                    for p in shape_paths(&crate::board::render::hole_shape(&h.shape)) {
                        put(&mut items, &p, &thin);
                    }
                }
            }
            other => {
                for (_, s) in shapes.layers.get(other).into_iter().flatten() {
                    for p in shape_paths(s) {
                        put(&mut items, &p, &thin);
                    }
                }
            }
        }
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
    let what = match &view.content {
        super::Content::Fabrication => "FABRICATION VIEW".to_owned(),
        super::Content::Assembly => "ASSEMBLY VIEW".to_owned(),
        super::Content::Layers(l) => l.join(", ").to_uppercase(),
    };
    let mut lines = vec![what];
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

    fn texts_of(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_assembly_view_draws_each_part_on_its_side_with_its_marks() {
        use crate::board::document::marks::{Mark, Marks};
        use crate::board::document::parts::Part;
        let (file, shapes) = crate::board::document::resolve::tests::fixture();
        let part = |label: &str, at: [i64; 2], bottom: bool, dnp: bool, mark: Mark| Part {
            occurrence: format!("s1/{}", label.to_lowercase()),
            label: label.into(),
            value: Some("10k".into()),
            bottom,
            at,
            rotation_mdeg: 0,
            dnp,
            owner: format!("b:{label}"),
            marks: Marks {
                pad: Some([at[0] - 1_000_000, at[1]]),
                mark,
            },
        };
        let parts = vec![
            part(
                "U1",
                [10_000_000, 10_000_000],
                false,
                false,
                Mark::Pin1("1".into()),
            ),
            part(
                "D1",
                [30_000_000, 10_000_000],
                false,
                false,
                Mark::Cathode("1".into()),
            ),
            part("R1", [20_000_000, 20_000_000], false, true, Mark::None),
            part(
                "C1",
                [20_000_000, 5_000_000],
                true,
                false,
                Mark::Plus("1".into()),
            ),
        ];
        let v = view(Side::Top);
        let m = Map::of(&v, &file).unwrap();
        let d = assembly(&file, &shapes, &parts, &v, &m, Standard::Asme);
        let texts = texts_of(&d.items);
        // The top's three, not the bottom's C1; R1 is DNP; values hidden.
        for t in ["U1", "D1", "R1", "DNP"] {
            assert!(texts.contains(&t.to_owned()), "{t}: {texts:?}");
        }
        assert!(!texts.contains(&"C1".to_owned()));
        assert!(!texts.contains(&"10k".to_owned()));
        // Pin 1's dot is filled.
        assert!(
            d.items
                .iter()
                .any(|i| matches!(i, Item::Path { fill: Some(_), .. }))
        );
        // Values shown when asked; designators hidden when asked.
        let mut v2 = v.clone();
        v2.values = Some(true);
        v2.designators = Some(false);
        let t2 = texts_of(&assembly(&file, &shapes, &parts, &v2, &m, Standard::Asme).items);
        assert!(t2.contains(&"10k".to_owned()));
        assert!(!t2.contains(&"U1".to_owned()));
        // From the bottom: C1 alone, and its plus.
        let vb = view(Side::Bottom);
        let mb = Map::of(&vb, &file).unwrap();
        let db = assembly(&file, &shapes, &parts, &vb, &mb, Standard::Asme);
        assert_eq!(texts_of(&db.items), ["C1", "+"]);
        assert_eq!(db.bounds, d.bounds);
    }

    #[test]
    fn a_layers_view_draws_each_named_layers_shapes_in_line_form() {
        let (file, shapes) = crate::board::document::resolve::tests::fixture();
        let v = view(Side::Top);
        let m = Map::of(&v, &file).unwrap();
        // Drill: one outline a hole (a slot's is its stadium).
        let d = layers(&file, &shapes, &["drill".into()], &m, Standard::Asme);
        assert!(d.items.len() >= shapes.holes.len(), "{}", d.items.len());
        for (name, l) in &shapes.layers {
            let n: usize = l.iter().map(|(_, s)| shape_paths(s).len()).sum();
            let got = layers(
                &file,
                &shapes,
                std::slice::from_ref(name),
                &m,
                Standard::Asme,
            );
            assert_eq!(got.items.len(), n, "{name}");
        }
        // `outline` draws the outline and cutouts; a layer the board lacks, nothing.
        let o = layers(
            &file,
            &shapes,
            &["outline".into(), "silk.nope".into()],
            &m,
            Standard::Asme,
        );
        assert_eq!(o.items.len(), 1 + file.cutouts.len());
        assert_eq!(o.bounds, d.bounds);
    }

    #[test]
    fn a_caption_says_what_its_view_draws() {
        let words =
            |v: &View| texts_of(&caption(v, [[0.0, 0.0], [10.0, 10.0]], 0.0, Standard::Asme));
        let mut v = view(Side::Bottom);
        v.content = Content::Assembly;
        assert_eq!(
            words(&v),
            ["ASSEMBLY VIEW", "VIEW FROM BOTTOM", "SCALE 2:1"]
        );
        v.content = Content::Layers(vec!["silk.top".into(), "fab.top".into()]);
        assert_eq!(words(&v)[0], "SILK.TOP, FAB.TOP");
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
