//! IPC-2581 written from arbitrary boards (ryueda 9.A, design 1037):
//! seeded symbols placed anywhere, turned and mirrored, on any layer;
//! components with any designator (control characters included) and any
//! rotation; pins naming components or not. `write` answers or refuses
//! with `Unsupported`, never panics, and what it writes reads back with
//! every layer.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_board::geom::{Mdeg, Place, Point};
use ryu_board::model::Polarity;
use ryu_board::shape::symbol_shape;
use ryu_board::testing::{Lcg, seeded_symbol};
use ryu_ipc2581::doc::testing::{sw, two_layer};
use ryu_ipc2581::{Item, Usage, read, write};

fuzz_target!(|data: &[u8]| {
    let mut bytes = data.iter().copied();
    let mut next = || u64::from(bytes.next().unwrap_or(0));
    let mut b = two_layer();
    let mut g = Lcg::new(next() << 8 | next());
    for i in 0..(next() % 24) {
        let Ok(s) = symbol_shape(&seeded_symbol(&mut g)) else {
            continue;
        };
        let place = Place {
            at: Point::new(g.range(-1 << 40, 1 << 40), g.range(-1 << 40, 1 << 40)),
            rot: Mdeg::new(g.range(-720_000, 720_000)),
            mirror: g.coin(),
            scale: None,
        };
        let layer = (next() as usize) % b.layers.len();
        let refdes: String = (0..next() % 6)
            .map(|_| char::from((next() % 128) as u8))
            .collect();
        b.layers[layer].items.push(Item {
            shape: s.placed(&place, Polarity::Positive),
            usage: [Usage::Termination, Usage::Via, Usage::None][(next() % 3) as usize],
            net: (next() % 2 == 0).then(|| format!("n{i}")),
            pin: (next() % 2 == 0).then(|| (refdes.clone(), "1".to_owned())),
        });
        if next() % 3 == 0 {
            let mut c = b.components[0].clone();
            c.refdes = refdes;
            c.rotation_mdeg = g.range(i64::from(i32::MIN), i64::from(i32::MAX));
            c.bottom = g.coin();
            c.populate = g.coin();
            b.components.push(c);
        }
    }
    if let Ok(text) = write(&b, &sw()) {
        let got = read::read(&text).expect("what the writer writes reads back");
        assert_eq!(got.layers.len(), b.layers.len() + 1, "and the dielectric");
    }
});
