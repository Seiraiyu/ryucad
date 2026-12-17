//! A pad array from bytes (ryueda 17.C): up to 64 pads on a 0.05 mm
//! grid, of sizes from bytes, through `ryu_route::escape`'s recognition
//! and each direction's sites. Never a panic; one site per pad; the same
//! answer twice; a large pad never patterned; and a via site never on its
//! own pad's centre.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_board::geom::Point;
use ryu_route::escape::{Direction, Pad, Site, Sizes, classify, large, sites};

fuzz_target!(|data: &[u8]| {
    let mut b = data.iter().copied();
    let mut next = || i64::from(b.next().unwrap_or(0));
    let n = (next() % 64) as usize;
    let s = Sizes {
        via: 200_000 + next() * 5_000,
        gap: 50_000 + next() * 2_000,
        grid: 50_000,
    };
    let pads: Vec<Pad> = (0..n)
        .map(|_| Pad {
            at: Point::new((next() - 128) * 50_000, (next() - 128) * 50_000),
            half: [50_000 + next() * 10_000, 50_000 + next() * 10_000],
        })
        .collect();
    let big = large(&pads);
    let array = classify(&pads);
    assert_eq!(classify(&pads), array);
    for dir in [Direction::Pattern, Direction::Out, Direction::In] {
        let (a, got) = sites(&pads, dir, &s);
        assert_eq!(got.len(), pads.len());
        assert_eq!(sites(&pads, dir, &s), (a, got.clone()));
        if dir == Direction::Pattern {
            assert_eq!(a, array);
        }
        for ((p, site), b) in pads.iter().zip(&got).zip(&big) {
            if *b {
                assert_eq!(*site, Site::Find);
            }
            if let Site::Via(q) | Site::Surface(q) = site {
                assert_ne!(*q, p.at, "a site on its own pad's centre: {p:?}");
            }
        }
    }
});
