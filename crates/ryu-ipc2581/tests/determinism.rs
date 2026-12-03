//! Bit-exact output on every platform and CPU level (design 1037):
//! `tests/golden/ryu-ipc2581.txt` holds hashes of the test board and of
//! a seeded layer of every standard symbol, turned and mirrored. After a
//! deliberate change: `UPDATE_GOLDEN=1 cargo test -p ryu-ipc2581 --test
//! determinism`, and review the diff.

use ryu_board::geom::{Mdeg, Pen, Place, Point};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape, symbol_shape};
use ryu_board::testing::{Golden, Lcg, seeded_symbol};
use ryu_ipc2581::doc::testing::{sw, two_layer};
use ryu_ipc2581::{Item, Usage, write};

/// What the writer draws: no swept pens, no square pen along an arc, no
/// pen of no width.
fn writable(p: &Part) -> bool {
    match &p.piece {
        Piece::Region(_) => true,
        Piece::Stroke(s) => match s.pen {
            Pen::Round(w) => w > 0,
            Pen::Square(w) => {
                w > 0
                    && s.path
                        .iter()
                        .all(|e| matches!(e, ryu_board::geom::Edge::Segment(_)))
            }
        },
        Piece::Swept { .. } => false,
    }
}

/// The test board with `n` seeded symbols on its top layer.
pub fn seeded(seed: u64, n: i64) -> ryu_ipc2581::Board {
    let mut g = Lcg::new(seed);
    let mut b = two_layer();
    for i in 0..n {
        let Ok(s) = symbol_shape(&seeded_symbol(&mut g)) else {
            continue;
        };
        let place = Place {
            at: Point::new(
                g.range(-50_000_000, 50_000_000),
                g.range(-50_000_000, 50_000_000),
            ),
            rot: Mdeg::new(g.range(0, 359_999)),
            mirror: g.coin(),
            scale: None,
        };
        let mut shape = s.placed(&place, Polarity::Positive);
        shape.parts.retain(writable);
        if shape.parts.is_empty() {
            continue;
        }
        b.layers[0].items.push(Item {
            shape: Shape {
                parts: shape.parts,
                ..Shape::default()
            },
            usage: if g.coin() {
                Usage::Termination
            } else {
                Usage::None
            },
            net: Some(format!("n{}", i % 7)),
            pin: g.coin().then(|| (format!("U{i}"), "1".to_owned())),
        });
    }
    b
}

#[test]
fn ipc2581_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/ryu-ipc2581.txt"
    ));
    golden
        .section("ipc2581.two_layer")
        .bytes(write(&two_layer(), &sw()).unwrap().as_bytes());
    let b = seeded(0x2581_0001, 300);
    assert!(b.layers[0].items.len() > 150, "{}", b.layers[0].items.len());
    let text = write(&b, &sw()).unwrap();
    if let Ok(path) = std::env::var("RYU_IPC2581_DUMP") {
        std::fs::write(path, &text).unwrap();
    }
    golden.section("ipc2581.seeded").bytes(text.as_bytes());
    golden.finish();
}
