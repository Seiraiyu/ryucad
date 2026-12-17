//! The engine on circuits of a size boards have (ryueda 12.B): a
//! 1,000-element RC ladder's transient (the design's bar, timed in
//! `tests/bar.rs`), a chain of 100 CMOS inverters (200 MOSFETs)
//! switching, and a 10,000-point AC sweep of a 200-element ladder.
//! Each runs from text, so reading and flattening are counted too.

use ryu_spice::core::Work;
use ryu_spice::sim::run_netlist;

fn main() {
    divan::main();
}

/// An RC ladder of `stages` resistors and as many capacitors, driven
/// by a step, then `tail` (its analysis).
fn ladder(stages: usize, tail: &str) -> String {
    let mut t = String::from("ladder\nV1 n0 0 DC 0 AC 1 PULSE(0 1 0 1n 1n 1 2)\n");
    for k in 1..=stages {
        t.push_str(&format!("R{k} n{} n{k} 1k\nC{k} n{k} 0 1p\n", k - 1));
    }
    t.push_str(tail);
    t
}

/// A chain of `n` CMOS inverters (level 1, a 10 fF load each) driven by
/// a pulse, run for 50 ns.
fn inverters(n: usize) -> String {
    let mut t = String::from("chain\nVDD vdd 0 5\nVIN n0 0 PULSE(0 5 1n 0.5n 0.5n 10n 20n)\n");
    for k in 1..=n {
        let (i, o) = (k - 1, k);
        t.push_str(&format!(
            "MN{k} n{o} n{i} 0 0 nm l=1u w=2u\nMP{k} n{o} n{i} vdd vdd pm l=1u w=4u\nC{k} n{o} 0 10f\n"
        ));
    }
    t.push_str(
        ".model nm nmos vto=0.7 kp=100u lambda=0.02 cgso=0.2n cgdo=0.2n\n\
         .model pm pmos vto=-0.8 kp=40u lambda=0.02 cgso=0.2n cgdo=0.2n\n.tran 0.1n 50n\n",
    );
    t
}

fn run(text: &str) -> usize {
    let w = run_netlist(text.as_bytes(), &|_, _| None, &Work::default()).unwrap();
    w[0].x.len()
}

#[divan::bench(sample_count = 5, sample_size = 1)]
fn rc_ladder_1000_transient(bencher: divan::Bencher) {
    let text = ladder(500, ".tran 1u 100u\n");
    bencher.bench(|| run(&text));
}

#[divan::bench(sample_count = 5, sample_size = 1)]
fn inverter_chain_200_mosfets_transient(bencher: divan::Bencher) {
    let text = inverters(100);
    bencher.bench(|| run(&text));
}

#[divan::bench(sample_count = 5, sample_size = 1)]
fn ladder_ac_10000_points(bencher: divan::Bencher) {
    let text = ladder(100, ".ac lin 10000 1k 1g\n");
    bencher.bench(|| run(&text));
}
