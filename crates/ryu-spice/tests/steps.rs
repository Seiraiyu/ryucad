//! ryu-spice's transient steps against ngspice 44.2's (ryueda 22.D,
//! #1527): time points ngspice prints for the same netlists, which
//! ryu-spice's port of ngspice's `DCtran` lands on.

use ryu_spice::Error;
use ryu_spice::analysis::{Analysis, TranSpec, Waveforms};
use ryu_spice::core::{Options, Work};
use ryu_spice::flatten::{Overrides, flatten};
use ryu_spice::netlist::{ParseOptions, parse};
use ryu_spice::sim::Simulator;

/// A netlist (a title line first) run as `a`.
fn run(text: &str, a: &Analysis) -> Result<Waveforms, Error> {
    let no_files = |_: &str, _: Option<&str>| None;
    let c = parse(
        text.as_bytes(),
        &ParseOptions {
            title: true,
            include: &no_files,
        },
    )?;
    let f = flatten(&c, &Overrides::default())?;
    Simulator::new(f, Options::default()).run(a, &Work::default())
}

fn tran(step: f64, stop: f64) -> Analysis {
    Analysis::Tran(TranSpec {
        step,
        stop,
        start: 0.0,
        max_step: None,
        uic: false,
    })
}

fn get<'a>(w: &'a Waveforms, name: &str) -> &'a [f64] {
    w.real(name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", w.real))
}

/// ngspice 44.2's first time points on an RC step (`.tran 10u 5m`,
/// `PULSE(0 1 0 1u 1u 1 2)`, 1 kΩ, 1 µF), as `print v(out)` lists
/// them (seven figures). The first step is `min(10 µs, 50 µs)/10`, cut
/// to a tenth of the 1 µs to the pulse's first corner and a tenth again
/// for the first point, 1e-8; truncation then rejects the second try at
/// 1e-8 for 8.4e-10, and the step doubles from there. Ours land on them.
#[test]
fn an_rc_steps_first_points_are_ngspices() {
    let w = run(
        "rc\nV1 in 0 PULSE(0 1 0 1u 1u 1 2)\nR1 in out 1k\nC1 out 0 1u\n",
        &tran(10e-6, 5e-3),
    )
    .unwrap();
    let ngspice = [
        0.0,
        1.000000e-08,
        1.084001e-08,
        1.252002e-08,
        1.588004e-08,
        2.260008e-08,
        3.604017e-08,
        6.292035e-08,
        1.166807e-07,
    ];
    for (k, t) in ngspice.iter().enumerate() {
        assert!(
            (w.x[k] - t).abs() <= 5e-7 * t,
            "point {k}: {} against {t}",
            w.x[k]
        );
    }
}

/// The switch's flip, where ngspice places it: points at 7.428e-4 and
/// 7.528e-4 s with the switch off, then on (`v(out)` 0.999001 V, then
/// 0.00990099 V), as ngspice 44.2 prints them.
#[test]
fn a_switchs_flip_falls_where_ngspices_does() {
    let w = run(
        "sw\nVc ctl 0 PWL(0 0 1m 2 2m 0)\nVdd vdd 0 1\nR1 vdd out 1k\n\
         S1 out 0 ctl 0 sm\n.model sm sw vt=1 vh=0.5 ron=10 roff=1meg\n",
        &tran(10e-6, 2e-3),
    )
    .unwrap();
    let out = get(&w, "v(out)");
    let at = |t: f64| {
        w.x.iter()
            .position(|x| (x - t).abs() <= 1e-12)
            .unwrap_or_else(|| panic!("no point at {t}"))
    };
    assert!((out[at(7.428e-4)] - 0.999001).abs() < 1e-6);
    assert!((out[at(7.528e-4)] - 0.00990099).abs() < 1e-8);
}
