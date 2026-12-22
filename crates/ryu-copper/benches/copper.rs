//! Exact comparisons and distances between seeded pieces and shapes, and
//! the index over 1,000 seeded features: built, every pair within
//! 100 µm, an edit with its queries; booleans, offsets and merged layers;
//! connectivity of a two-layer board, and an edit with its query.

use ryu_board::geom::{Arc, Dir, Point};
use ryu_board::model::{Library, Side};
use ryu_board::shape::feature_shape;
use ryu_board::testing::{Lcg, seeded_features};
use ryu_copper::index::Index;
use ryu_copper::layout::{Item, Layer, Layout};
use ryu_copper::measure::core::{ArcP, Core, SegP};
use ryu_copper::measure::{self, Body, BodyOptions, Solid};

fn main() {
    divan::main();
}

fn thick(core: Core, w: i64) -> Body {
    Body::new(vec![Solid::Thick { core, w }], 0)
}

fn traces(n: usize) -> Vec<Body> {
    let mut g = Lcg::new(1);
    (0..n)
        .map(|_| {
            let a = Point::new(g.range(0, 1_000_000), g.range(0, 1_000_000));
            let b = a.offset(g.range(-200_000, 200_000), g.range(-200_000, 200_000));
            thick(Core::Seg(SegP::new(a, b)), 100_000)
        })
        .collect()
}

#[divan::bench]
fn trace_pairs_within_1000(bencher: divan::Bencher) {
    let t = traces(1000);
    bencher.bench(|| {
        t.windows(2)
            .filter(|w| measure::within(&w[0], &w[1], 150_000).is_yes())
            .count()
    });
}

#[divan::bench]
fn arc_pairs_distance_1000(bencher: divan::Bencher) {
    let mut g = Lcg::new(2);
    let arcs: Vec<Body> = (0..1000)
        .map(|_| {
            let c = Point::new(g.range(0, 1_000_000), g.range(0, 1_000_000));
            // A written end 1 nm off its circle: an irrational true end.
            let arc = Arc {
                start: c.offset(300_000, 0),
                end: c.offset(0, 300_001),
                centre: c,
                dir: Dir::Ccw,
            };
            thick(Core::Arc(ArcP::new(arc)), 100_000)
        })
        .collect();
    bencher.bench(|| {
        arcs.windows(2)
            .filter_map(|w| measure::distance(&w[0], &w[1]))
            .map(|d| d.nm)
            .sum::<i64>()
    });
}

fn layout(count: usize) -> Layout<u32> {
    let mut g = Lcg::new(3);
    // Round and square pens and pads, and one other symbol: a board's
    // mix, without the giant sweeps the properties exercise.
    let f = seeded_features(&mut g, 3, count, 50_000_000);
    let lib = Library::default();
    let mut l = Layout {
        layers: vec![Layer {
            name: "top".into(),
            side: Side::Top,
            copper: true,
        }],
        ..Layout::default()
    };
    for k in 0..f.features().len() {
        if let Ok(shape) = feature_shape(&f, k, &lib) {
            l.items.insert(
                k as u32,
                Item {
                    layer: 0,
                    shape: std::sync::Arc::new(shape.clone()),
                    net: None,
                },
            );
        }
    }
    l
}

#[divan::bench]
fn index_build_1000(bencher: divan::Bencher) {
    let l = layout(1000);
    bencher.bench(|| Index::of_layout(&l, BodyOptions::default()).len());
}

#[divan::bench]
fn index_pairs_1000(bencher: divan::Bencher) {
    let ix = Index::of_layout(&layout(1000), BodyOptions::default());
    bencher.bench(|| ix.pairs(0, 100_000).len());
}

#[divan::bench]
fn index_edit_and_query(bencher: divan::Bencher) {
    let mut ix = Index::of_layout(&layout(1000), BodyOptions::default());
    let trace = Body::stroke(Point::new(0, 0), Point::new(2_000_000, 0), 150_000);
    bencher.bench_local(|| {
        ix.insert(u32::MAX, 0, trace.clone());
        let near = ix.near(&u32::MAX, 100_000).len();
        ix.remove(&u32::MAX);
        near
    });
}

/// 2,000 overlapping pads (60 to 120-gons) on 20 mm.
fn pads() -> ryu_copper::poly::Rings {
    let mut g = Lcg::new(3);
    let rings = (0..2_000)
        .map(|_| {
            let c = Point::new(g.range(0, 20_000_000), g.range(0, 20_000_000));
            let (pen, _) = ryu_copper::poly::disc(g.range(100_000, 600_000), 48.0);
            pen.iter().map(|p| p.offset(c.x, c.y)).collect()
        })
        .collect();
    ryu_copper::poly::Rings::new(rings, 0)
}

#[divan::bench(sample_count = 5, sample_size = 1)]
fn union_of_2000_pads(bencher: divan::Bencher) {
    use ryu_copper::poly::{self, FillRule};
    let r = pads();
    bencher.bench(|| poly::simplify(&r, FillRule::NonZero).polygons.len());
}

#[divan::bench(sample_count = 5, sample_size = 1)]
fn pads_grown_by_50_um(bencher: divan::Bencher) {
    use ryu_copper::poly::{self, FillRule, FlattenOptions};
    let p = poly::simplify(&pads(), FillRule::NonZero);
    bencher.bench(|| {
        poly::grow(&p, 50_000, &FlattenOptions::default())
            .polygons
            .len()
    });
}

/// A layer of 1,000 traces (round pens 100 to 300 µm wide, up to 3 mm
/// long) and 1,000 round pads on 20 mm, merged with 100 holes cut.
#[divan::bench(sample_count = 5, sample_size = 1)]
fn merge_a_layer_of_2000_traces_and_pads(bencher: divan::Bencher) {
    use ryu_board::geom::{Pen, Region};
    use ryu_board::model::Polarity;
    use ryu_board::shape::{Shape, circle, line_outline};
    use ryu_copper::layout::{Hole, HoleShape};
    use ryu_copper::poly::{self, FlattenOptions};
    let mut g = Lcg::new(4);
    let mut l: Layout<u32> = Layout::default();
    l.layers.push(Layer {
        name: "top".into(),
        side: Side::Top,
        copper: true,
    });
    for k in 0..2_000u32 {
        let a = Point::new(g.range(0, 20_000_000), g.range(0, 20_000_000));
        let region = if k % 2 == 0 {
            let b = a.offset(
                g.range(-3_000_000, 3_000_000),
                g.range(-3_000_000, 3_000_000),
            );
            line_outline(a, b, Pen::Round(g.range(100_000, 300_000)))
        } else {
            circle(a, g.range(150_000, 600_000)).ok().map(Region::solid)
        };
        if let Some(r) = region {
            l.items.insert(
                k,
                Item {
                    layer: 0,
                    shape: std::sync::Arc::new(Shape::regions(Polarity::Positive, [r])),
                    net: None,
                },
            );
        }
    }
    for k in 0..100u32 {
        l.holes.insert(
            k,
            Hole {
                shape: HoleShape::Round {
                    at: Point::new(g.range(0, 20_000_000), g.range(0, 20_000_000)),
                    d: 300_000,
                },
                span: (0, 0),
                plated: true,
                backdrilled: vec![],
            },
        );
    }
    let opts = FlattenOptions::default();
    bencher.bench(|| poly::merge_layers(&l, &opts).len());
}

/// Two layers of 1,000 traces (round pens 100 to 300 µm wide, up to 3 mm
/// long) and 1,000 round pads each on 20 mm, and 300 plated vias through
/// both at pad centres: what connectivity meets on a board, most vias
/// held by their pads.
fn connected_board() -> Layout<u32> {
    use ryu_board::geom::{Edge, Pen, Region, Stroke};
    use ryu_board::model::Polarity;
    use ryu_board::shape::{Part, Piece, Shape, circle};
    use ryu_copper::layout::{Hole, HoleShape};
    let mut g = Lcg::new(5);
    let mut l: Layout<u32> = Layout::default();
    for (name, side) in [("top", Side::Top), ("bottom", Side::Bottom)] {
        l.layers.push(Layer {
            name: name.into(),
            side,
            copper: true,
        });
    }
    let mut centres = Vec::new();
    for k in 0..4_000u32 {
        let a = Point::new(g.range(0, 20_000_000), g.range(0, 20_000_000));
        let shape = if k % 4 < 2 {
            let b = a.offset(
                g.range(-3_000_000, 3_000_000),
                g.range(-3_000_000, 3_000_000),
            );
            Shape {
                parts: vec![Part {
                    polarity: Polarity::Positive,
                    piece: Piece::Stroke(Stroke {
                        path: vec![Edge::line(a, b)],
                        pen: Pen::Round(g.range(100_000, 300_000)),
                    }),
                }],
                ..Shape::default()
            }
        } else {
            centres.push(a);
            let pad = circle(a, g.range(250_000, 600_000)).unwrap();
            Shape::regions(Polarity::Positive, [Region::solid(pad)])
        };
        l.items.insert(
            k,
            Item {
                layer: (k % 2) as usize,
                shape: std::sync::Arc::new(shape),
                net: None,
            },
        );
    }
    for (k, at) in centres.iter().take(300).enumerate() {
        l.holes.insert(
            k as u32,
            Hole {
                shape: HoleShape::Round {
                    at: *at,
                    d: 200_000,
                },
                span: (0, 1),
                plated: true,
                backdrilled: vec![],
            },
        );
    }
    l
}

#[divan::bench(sample_count = 5, sample_size = 1)]
fn connect_a_board_of_4000(bencher: divan::Bencher) {
    use ryu_copper::connect::Copper;
    let l = connected_board();
    bencher.bench(|| Copper::new(&l, BodyOptions::default()).islands().len());
}

#[divan::bench]
fn connect_edit_and_query(bencher: divan::Bencher) {
    use ryu_board::geom::{Edge, Pen, Stroke};
    use ryu_board::model::Polarity;
    use ryu_board::shape::{Part, Piece, Shape};
    use ryu_copper::connect::{Copper, Node};
    let mut c = Copper::new(&connected_board(), BodyOptions::default());
    let trace = Item {
        layer: 0,
        shape: std::sync::Arc::new(Shape {
            parts: vec![Part {
                polarity: Polarity::Positive,
                piece: Piece::Stroke(Stroke {
                    path: vec![Edge::line(
                        Point::new(10_000_000, 10_000_000),
                        Point::new(12_000_000, 10_000_000),
                    )],
                    pen: Pen::Round(150_000),
                }),
            }],
            ..Shape::default()
        }),
        net: None,
    };
    bencher.bench_local(|| {
        c.insert_item(u32::MAX, trace.clone());
        let at = c.island_of(&Node::Piece(u32::MAX, 0));
        c.remove_item(&u32::MAX);
        at
    });
}
