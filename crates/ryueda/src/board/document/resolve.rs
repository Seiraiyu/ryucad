//! A board document's references resolved against the board (design
//! 1357): what a dimension measures and where a leader points, in board
//! nanometres. An unresolved reference answers the candidates of its kind.

use super::Key;
use super::refs::Ref;
use crate::board::shapes::{BoardShapes, HoleOf};
use ryu_board::geom::Edge;
use ryu_copper::layout::HoleShape;
use std::collections::BTreeMap;

/// What a reference is on the board.
#[derive(Clone, Debug, PartialEq)]
pub enum Feature {
    Point([i64; 2]),
    /// An edge: its ends.
    Line([i64; 2], [i64; 2]),
    /// An arc edge: its centre and radius.
    Arc {
        centre: [i64; 2],
        r: f64,
    },
    /// A drill: its centre and diameter.
    Circle {
        centre: [i64; 2],
        d: i64,
    },
    /// An extent: its lower left and upper right.
    Rect([i64; 2], [i64; 2]),
}

impl Feature {
    /// The point a dimension measures it from: a point, an edge's middle,
    /// a centre.
    pub fn point(&self) -> [i64; 2] {
        match self {
            Feature::Point(p) => *p,
            Feature::Line(a, b) => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2],
            Feature::Arc { centre, .. } | Feature::Circle { centre, .. } => *centre,
            Feature::Rect(a, b) => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2],
        }
    }
}

/// What references resolve against.
pub struct Board<'a> {
    /// The board's ID, as pads' references start (`<id>:R1/1`).
    pub id: &'a str,
    pub file: &'a crate::board::file::Board,
    pub shapes: &'a BoardShapes,
    /// Placed parts' origins by occurrence.
    pub placements: &'a BTreeMap<String, [i64; 2]>,
    /// The document's datums, board nanometres.
    pub datums: BTreeMap<Key, [i64; 2]>,
}

fn xy(p: ryu_board::geom::Point) -> [i64; 2] {
    [p.x, p.y]
}

fn edges(c: &crate::board::file::Contour) -> Vec<Edge> {
    crate::board::outline::contour(c)
        .map(|c| c.edges().to_vec())
        .unwrap_or_default()
}

fn edge(e: &Edge) -> Feature {
    match e {
        Edge::Segment(s) => Feature::Line(xy(s.a), xy(s.b)),
        Edge::Arc(a) => Feature::Arc {
            centre: xy(a.centre),
            r: a.radius(),
        },
    }
}

fn extent(c: &crate::board::file::Contour) -> Option<Feature> {
    let c = crate::board::outline::contour(c).ok()?;
    let r = c.bounds();
    Some(Feature::Rect(xy(r.min), xy(r.max)))
}

/// The cutout `name` names: `c<k>` from 1, or its envelope item.
fn cutout_index(b: &Board, name: &str) -> Option<usize> {
    if let Some(k) = name.strip_prefix('c').and_then(|k| k.parse::<usize>().ok())
        && (1..=b.file.cutouts.len()).contains(&k)
    {
        return Some(k - 1);
    }
    b.file.mcad.as_ref()?.cutouts.iter().position(|i| i == name)
}

fn cutout_names(b: &Board) -> Vec<String> {
    let mut v: Vec<String> = (1..=b.file.cutouts.len())
        .map(|k| format!("cutout/c{k}"))
        .collect();
    if let Some(m) = &b.file.mcad {
        v.extend(m.cutouts.iter().map(|i| format!("cutout/{i}")));
    }
    v
}

/// At most ten candidates, sorted.
fn ten(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v.truncate(10);
    v
}

/// What `r` is on the board, or the candidates of its kind.
pub fn resolve(b: &Board, r: &Ref) -> Result<Feature, Vec<String>> {
    let id = b.id;
    match r {
        Ref::Outline => extent(&b.file.outline).ok_or_else(Vec::new),
        Ref::Edge(k) => {
            let e = edges(&b.file.outline);
            e.get(k - 1)
                .map(edge)
                .ok_or_else(|| (1..=e.len()).map(|i| format!("outline/e{i}")).collect())
        }
        Ref::Cutout(name) => cutout_index(b, name)
            .and_then(|i| extent(&b.file.cutouts[i]))
            .ok_or_else(|| ten(cutout_names(b))),
        Ref::CutoutEdge(name, k) => {
            let Some(i) = cutout_index(b, name) else {
                return Err(ten(cutout_names(b)));
            };
            let e = edges(&b.file.cutouts[i]);
            e.get(k - 1).map(edge).ok_or_else(|| {
                (1..=e.len())
                    .map(|j| format!("cutout/{name}/e{j}"))
                    .collect()
            })
        }
        Ref::Hole(h) | Ref::Via(h) => {
            let via = matches!(r, Ref::Via(_));
            let mut names = Vec::new();
            for info in &b.shapes.holes {
                let named = match &info.of {
                    HoleOf::Hole(x) if !via => x.as_str(),
                    HoleOf::Via(x) if via => x.as_str(),
                    _ => continue,
                };
                if named == h {
                    let (centre, d) = match info.shape {
                        HoleShape::Round { at, d } => (xy(at), d),
                        HoleShape::Slot { a, b, d } => ([(a.x + b.x) / 2, (a.y + b.y) / 2], d),
                    };
                    return Ok(Feature::Circle { centre, d });
                }
                names.push(format!("{}/{named}", if via { "via" } else { "hole" }));
            }
            Err(ten(names))
        }
        Ref::Pad(part, n) => {
            let want = format!("{id}:{part}/{n}");
            b.shapes
                .pads
                .iter()
                .find(|p| p.reference == want)
                .map(|p| Feature::Point(xy(p.at)))
                .ok_or_else(|| {
                    let prefix = format!("{id}:{part}/");
                    let mine: Vec<String> = b
                        .shapes
                        .pads
                        .iter()
                        .filter_map(|p| {
                            p.reference
                                .strip_prefix(&prefix)
                                .map(|n| format!("pad/{part}/{n}"))
                        })
                        .collect();
                    ten(if mine.is_empty() {
                        b.shapes
                            .pads
                            .iter()
                            .filter_map(|p| {
                                p.reference
                                    .strip_prefix(&format!("{id}:"))
                                    .map(|r| format!("pad/{r}"))
                            })
                            .collect()
                    } else {
                        mine
                    })
                })
        }
        Ref::Part(part) => {
            let prefix = format!("{id}:{part}/");
            b.shapes
                .pads
                .iter()
                .find(|p| p.reference.starts_with(&prefix))
                .and_then(|p| b.placements.get(&p.occurrence))
                .map(|at| Feature::Point(*at))
                .ok_or_else(|| {
                    ten(b
                        .shapes
                        .pads
                        .iter()
                        .filter_map(|p| p.reference.strip_prefix(&format!("{id}:")))
                        .filter_map(|r| r.split('/').next())
                        .map(|r| format!("part/{r}"))
                        .collect())
                })
        }
        Ref::Datum(g) => b
            .datums
            .get(g)
            .map(|p| Feature::Point(*p))
            .ok_or_else(|| ten(b.datums.keys().map(|k| format!("datum/{k}")).collect())),
    }
}

/// `drawing_reference_unresolved` for `reference` in `role`.
pub fn unresolved(role: &str, reference: &str, candidates: Vec<String>) -> crate::error::Error {
    crate::error::Error::new(
        crate::error::Code::DrawingReferenceUnresolved,
        format!("{reference} isn't on the board"),
    )
    .with("role", role)
    .with("reference", reference)
    .with("candidates", candidates)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::shapes::{BoardShapes, HoleInfo, HoleOf};
    use ryu_board::geom::Point;
    use ryu_copper::layout::HoleShape;

    /// A 40 × 30 mm board with a 10 × 5 mm cutout at (5, 5), four 3.2 mm
    /// mounting holes, two 0.3 mm vias' drills, three 1 mm plated pad
    /// holes and one 0.8 × 2 mm slot.
    pub(crate) fn fixture() -> (crate::board::file::Board, BoardShapes) {
        let mm = 1_000_000;
        use crate::board::file::{Contour, Op};
        let cut = Contour {
            start: [5 * mm, 5 * mm],
            edges: vec![
                Op::Line {
                    to: [15 * mm, 5 * mm],
                },
                Op::Line {
                    to: [15 * mm, 10 * mm],
                },
                Op::Line {
                    to: [5 * mm, 10 * mm],
                },
                Op::Line {
                    to: [5 * mm, 5 * mm],
                },
            ],
        };
        let file = crate::board::file::Board {
            outlined_texts: false,
            name: "Fixture".into(),
            design: crate::id::Id::parse("d", "design").unwrap(),
            preset: "jlc-2l".into(),
            outline: Contour::rect(40 * mm, 30 * mm),
            cutouts: vec![cut],
            stackup: None,
            mcad: None,
        };
        let hole = |x: i64, y: i64, d: i64, plated: bool, of: HoleOf| HoleInfo {
            backdrilled: None,
            owner: String::new(),
            shape: HoleShape::Round {
                at: Point::new(x, y),
                d,
            },
            plated,
            of,
            span: (0, 1),
        };
        let h = |s: &str| crate::id::Id::parse(s, "hole").unwrap();
        let mut s = BoardShapes {
            copper_layers: 2,
            id: "b".into(),
            ..BoardShapes::default()
        };
        for (i, (x, y)) in [(3, 3), (37, 3), (3, 27), (37, 27)].into_iter().enumerate() {
            s.holes.push(hole(
                x * mm,
                y * mm,
                3_200_000,
                false,
                HoleOf::Hole(h(&format!("m{}", i + 1))),
            ));
        }
        for (i, x) in [20, 22].into_iter().enumerate() {
            s.holes.push(hole(
                x * mm,
                20 * mm,
                300_000,
                true,
                HoleOf::Via(h(&format!("v{}", i + 1))),
            ));
        }
        for x in [25, 27, 29] {
            s.holes.push(hole(
                x * mm,
                10 * mm,
                mm,
                true,
                HoleOf::Pad {
                    occ: "s1/j1".into(),
                    pad: x.to_string(),
                },
            ));
        }
        s.holes.push(HoleInfo {
            backdrilled: None,
            owner: String::new(),
            shape: HoleShape::Slot {
                a: Point::new(30 * mm, 25 * mm),
                b: Point::new(31_200_000, 25 * mm),
                d: 800_000,
            },
            plated: true,
            of: HoleOf::Pad {
                occ: "s1/j2".into(),
                pad: "1".into(),
            },
            span: (0, 1),
        });
        (file, s)
    }

    #[test]
    fn outline_edges_cutouts_and_holes_resolve() {
        let (file, shapes) = fixture();
        let b = Board {
            id: "b",
            file: &file,
            shapes: &shapes,
            placements: &BTreeMap::new(),
            datums: BTreeMap::new(),
        };
        let mm = 1_000_000;
        assert_eq!(
            resolve(&b, &Ref::Outline),
            Ok(Feature::Rect([0, 0], [40 * mm, 30 * mm]))
        );
        assert_eq!(
            resolve(&b, &Ref::Edge(1)),
            Ok(Feature::Line([0, 0], [40 * mm, 0]))
        );
        assert_eq!(
            resolve(&b, &Ref::Cutout("c1".into())),
            Ok(Feature::Rect([5 * mm, 5 * mm], [15 * mm, 10 * mm]))
        );
        assert_eq!(
            resolve(&b, &Ref::Hole("m2".into())),
            Ok(Feature::Circle {
                centre: [37 * mm, 3 * mm],
                d: 3_200_000
            })
        );
        let Err(c) = resolve(&b, &Ref::Hole("m9".into())) else {
            panic!()
        };
        assert_eq!(c, ["hole/m1", "hole/m2", "hole/m3", "hole/m4"]);
        let Err(c) = resolve(&b, &Ref::Edge(5)) else {
            panic!()
        };
        assert_eq!(c.len(), 4);
        assert_eq!(Feature::Line([0, 0], [4, 2]).point(), [2, 1]);
    }
}
