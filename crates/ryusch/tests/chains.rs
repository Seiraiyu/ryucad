//! The engine and its rules agree (ryueda 21.A, #802): a chain of
//! resistors drawn the right way up, laid out from nothing, keeps every
//! hard rule at every length. ryueda 3.B's 500-part bars block broke
//! `through` at every length because its resistor pointed its pins into
//! its body (now `sym_pin_inward`); this holds the engine to the rules on
//! parts that don't.

use ryusch::input::{Block, NetKind};
use ryusch::testing::{net, resistor};

/// `n` resistors in a chain: `r{i}` from net `n{i}` to `n{i+1}`.
fn chain(n: usize) -> Block {
    let mut b = Block {
        sheet: [400_000_000, 277_000_000],
        ..Default::default()
    };
    for i in 0..=n {
        b.nets
            .push(net(&format!("n{i}"), &format!("N{i}"), NetKind::Signal));
    }
    for i in 0..n {
        b.parts.push(resistor(
            &format!("r{i}"),
            &format!("R{}", i + 1),
            "1k",
            [Some(i), Some(i + 1)],
        ));
    }
    b
}

#[test]
fn chains_laid_out_keep_every_hard_rule() {
    // Debug builds stop at 40 parts: the longer ones take minutes there.
    let longest = if cfg!(debug_assertions) { 40 } else { 160 };
    for n in [2, 3, 5, 8, 13, 21, 40, 80, 160] {
        if n > longest {
            continue;
        }
        let b = chain(n);
        let out = ryusch::engine::lay_out(&b).unwrap();
        let broken = ryusch::rules::check(&b, &out.layout);
        assert!(broken.is_empty(), "{n} parts: {broken:#?}");
    }
}
