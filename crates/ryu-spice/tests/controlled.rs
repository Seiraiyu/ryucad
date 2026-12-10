//! Controlled and behavioural sources, coupled inductors, switches and
//! the lossless line (ryueda 12.B), run from netlist text against their
//! closed forms. Each check states its tolerance and why.

use ryu_spice::Error;
use ryu_spice::analysis::{Analysis, Waveforms};
use ryu_spice::core::{C64, Options, Work};
use ryu_spice::flatten::{Overrides, flatten};
use ryu_spice::netlist::{ParseOptions, parse};
use ryu_spice::sim::Simulator;
use std::f64::consts::PI;

/// Every analysis of `text`, run in order with the default options.
fn run(text: &str) -> Result<Vec<Waveforms>, Error> {
    let c = parse(
        text.as_bytes(),
        &ParseOptions {
            title: true,
            include: &|_, _| None,
        },
    )?;
    let flat = flatten(&c, &Overrides::default())?;
    let sim = Simulator::new(flat, Options::default());
    let analyses: Vec<Analysis> = c.analyses.iter().map(|(a, _)| a.clone()).collect();
    analyses
        .iter()
        .map(|a| sim.run(a, &Work::default()))
        .collect()
}

/// The one analysis of `text`.
fn one(text: &str) -> Waveforms {
    let mut w = run(text).unwrap();
    assert_eq!(w.len(), 1);
    w.remove(0)
}

fn real<'a>(w: &'a Waveforms, name: &str) -> &'a [f64] {
    w.real(name).unwrap_or_else(|| panic!("no {name}"))
}

fn complex<'a>(w: &'a Waveforms, name: &str) -> &'a [C64] {
    w.complex(name).unwrap_or_else(|| panic!("no {name}"))
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-300)
}

fn cclose(a: C64, b: C64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs())
}

/// An inverting amplifier on an `E` of gain A: `vout/vin =
/// −(R2/R1)/(1 + (1 + R2/R1)/A)`. The linear solve is exact to
/// rounding (1e-12); the ideal −R2/R1 is within the loop gain's
/// `(1 + R2/R1)/A` = 1.1e-4.
#[test]
fn an_inverting_amplifier_on_a_vcvs_has_gain_minus_r2_over_r1() {
    let w = one("amp\nV1 in 0 1\nR1 in inv 1k\nR2 inv out 10k\nE1 out 0 0 inv 1e5\n.op\n");
    let (a, ratio) = (1e5, 10.0);
    let want = -ratio / (1.0 + (1.0 + ratio) / a);
    let got = real(&w, "v(out)")[0];
    assert!(close(got, want, 1e-12), "{got} {want}");
    assert!(close(got, -ratio, 1.2e-4), "{got}");
}

/// A transconductance `gm` into a capacitor (with a 1 TΩ leak, so the
/// operating point has a path): `vout/vin = −gm/(1/R + jωC)`, which is
/// `−1/(jω·C/gm)`, an integrator with `RC = C/gm`, within 2e-7 above
/// 1 Hz. Exact to rounding against the full form (1e-12).
#[test]
fn a_transconductance_into_a_capacitor_integrates() {
    let w = one(
        "integrator\nV1 in 0 DC 0 AC 1\nG1 out 0 in 0 1m\nC1 out 0 1u\nRleak out 0 1e12\n\
         .ac dec 2 1 1k\n",
    );
    let (gm, c, r) = (1e-3, 1e-6, 1e12);
    let out = complex(&w, "v(out)");
    for (k, &f) in w.x.iter().enumerate() {
        let omega = 2.0 * PI * f;
        let full = C64::real(-gm) / C64::new(1.0 / r, omega * c);
        assert!(cclose(out[k], full, 1e-12), "{f}: {:?} {full:?}", out[k]);
        let ideal = C64::real(-1.0) / C64::imag(omega * c / gm);
        assert!(cclose(out[k], ideal, 2e-7), "{f}");
    }
}

/// `F1 0 out vsense 2` puts twice the sensed current out of node 0,
/// through itself, into `out`; `H1 hout 0 vsense 1k` makes 1 kΩ times
/// it. The sensed current is 1 mA, into `vsense`'s positive node. Exact
/// to rounding (1e-12).
#[test]
fn current_controlled_sources_mirror_and_transresist() {
    let w = one(
        "mirror\nV1 1 0 1\nR1 1 2 1k\nVsense 2 0 0\nF1 0 out vsense 2\nRL out 0 1k\n\
         H1 hout 0 vsense 1k\nRH hout 0 1meg\n.op\n",
    );
    assert!(close(real(&w, "i(vsense)")[0], 1e-3, 1e-12));
    assert!(close(real(&w, "v(out)")[0], 2.0, 1e-12));
    assert!(close(real(&w, "v(hout)")[0], 1.0, 1e-12));
    assert!(close(real(&w, "i(h1)")[0], -1e-6, 1e-9));
}

/// `v = V(a)^2` over a swept source: the value is linear in the
/// output once `V(a)` is fixed, so Newton lands on it to rounding
/// (1e-12).
#[test]
fn a_behavioural_voltage_squares_a_swept_source() {
    let w = one("square\nV1 a 0 0\nB1 out 0 v=V(a)^2\nR1 out 0 1k\n.dc V1 -2 2 0.25\n");
    let out = real(&w, "v(out)");
    assert_eq!(out.len(), 17);
    for (k, &va) in w.x.iter().enumerate() {
        assert!((out[k] - va * va).abs() <= 1e-12 * va * va + 1e-15, "{va}");
    }
}

fn tanh(x: f64) -> f64 {
    let e = ryu_math::exp(2.0 * x);
    (e - 1.0) / (e + 1.0)
}

/// `i = 1m·tanh(V(a))` from 0 into `out` through 1 kΩ: `v(out) =
/// tanh(V(a))` (1e-12, rounding), and its AC gain is the slope at the
/// operating point, `1 − tanh²(0.5)` (1e-12).
#[test]
fn a_behavioural_current_follows_its_expression_and_its_slope() {
    let w = one("tanh\nV1 a 0 0\nB1 0 out i=1e-3*tanh(V(a))\nR1 out 0 1k\n.dc V1 -3 3 0.5\n");
    let out = real(&w, "v(out)");
    for (k, &va) in w.x.iter().enumerate() {
        assert!(
            close(out[k], tanh(va), 1e-12) || out[k].abs() < 1e-15,
            "{va}"
        );
    }
    let w = one(
        "tanh ac\nV1 a 0 DC 0.5 AC 1\nB1 0 out i=1e-3*tanh(V(a))\nR1 out 0 1k\n.ac lin 1 1k 1k\n",
    );
    let t = tanh(0.5);
    assert!(cclose(
        complex(&w, "v(out)")[0],
        C64::real(1.0 - t * t),
        1e-12
    ));
}

/// `v = time*1e3` is 1 V/ms at every accepted point (1e-12: the value
/// is linear in the output).
#[test]
fn a_behavioural_voltage_ramps_with_time() {
    let w = one("ramp\nB1 out 0 v=time*1e3\nR1 out 0 1k\n.tran 10u 1m\n");
    let out = real(&w, "v(out)");
    assert!(w.x.len() > 10);
    for (k, &t) in w.x.iter().enumerate() {
        assert!((out[k] - t * 1e3).abs() <= 1e-12 * (t * 1e3) + 1e-15, "{t}");
    }
    assert!(close(*w.x.last().unwrap(), 1e-3, 1e-12));
}

/// `I(v1)` reads the source's branch current in SPICE's sign (a source
/// delivering 2 mA has −2 mA), and a second `B` reads the first's.
#[test]
fn a_behavioural_source_reads_a_sources_current() {
    let w = one(
        "current\nV1 a 0 2\nR1 a 0 1k\nB1 out 0 v=I(v1)*1000\nR2 out 0 1k\n\
         B2 out2 0 v=-I(b1)\nR3 out2 0 1k\n.op\n",
    );
    assert!(close(real(&w, "v(out)")[0], -2.0, 1e-12));
    // B1 drives 1 kΩ at −2 V: its branch current is +2 mA (into its
    // positive node), so out2 is −2 mV.
    assert!(close(real(&w, "v(out2)")[0], -2e-3, 1e-9));
}

/// A behavioural value that isn't finite at the solution is refused,
/// naming the source; a partial that isn't finite only keeps Newton
/// going.
#[test]
fn a_behavioural_value_that_isnt_finite_is_invalid() {
    let e = run("nan\nV1 a 0 -1\nB1 out 0 v=ln(V(a))\nR1 out 0 1k\n.op\n").unwrap_err();
    assert!(
        matches!(&e, Error::Invalid { element, .. } if element == "b1"),
        "{e:?}"
    );
    // sqrt at 0 has an infinite slope; at 4 it is 2.
    let w = one("sqrt\nV1 a 0 4\nB1 out 0 v=sqrt(V(a))\nR1 out 0 1k\n.op\n");
    assert!(close(real(&w, "v(out)")[0], 2.0, 1e-12));
}
