//! The semiconductor devices against their closed forms (ryueda 12.B):
//! diodes, Gummel-Poon BJTs and MOSFETs of levels 1, 2 and 3, each
//! circuit written as SPICE text, read, flattened and simulated. Each
//! check states its tolerance and why.

use ryu_spice::Error;
use ryu_spice::analysis::{AcScale, AcSweep, Analysis, DcSweep, TranSpec, Waveforms};
use ryu_spice::core::{Options, Work};
use ryu_spice::flatten::{Overrides, flatten};
use ryu_spice::netlist::{ParseOptions, parse};
use ryu_spice::sim::Simulator;

/// SPICE3's `kT/q` at 27 °C.
const VT: f64 = 1.3806226e-23 / 1.6021918e-19 * 300.15;

/// The simulator for a netlist (a title line first).
fn sim(text: &str) -> Result<Simulator, Error> {
    let no_files = |_: &str, _: Option<&str>| None;
    let c = parse(
        text.as_bytes(),
        &ParseOptions {
            title: true,
            include: &no_files,
        },
    )?;
    let f = flatten(&c, &Overrides::default())?;
    Ok(Simulator::new(f, Options::default()))
}

fn run(text: &str, a: &Analysis) -> Result<Waveforms, Error> {
    sim(text)?.run(a, &Work::default())
}

fn op(text: &str) -> Waveforms {
    run(text, &Analysis::Op).unwrap()
}

fn dc(what: &str, start: f64, stop: f64, step: f64) -> Analysis {
    Analysis::Dc(DcSweep {
        what: what.into(),
        param: false,
        start,
        stop,
        step,
        outer: None,
    })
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

fn ac(start: f64, stop: f64, points: u64) -> Analysis {
    Analysis::Ac(AcSweep {
        scale: AcScale::Dec,
        points,
        start,
        stop,
    })
}

fn get<'a>(w: &'a Waveforms, name: &str) -> &'a [f64] {
    w.real(name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", w.real))
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

// --- Diodes ---

/// The current through a source driving a diode directly is
/// `is·(e^{v/(n·vt)} − 1) + gmin·v`: SPICE3's equation, gmin included
/// (1e-12 S across every junction). Within 1e-9 relative: Newton stops
/// within `reltol` of the voltage, but the source fixes the voltage
/// exactly, so only rounding is left.
#[test]
fn a_diode_conducts_forward_as_its_exponential() {
    let w = run(
        "fwd\nV1 a 0 0\nD1 a 0 dm\n.model dm d is=1e-14 n=1.5\n",
        &dc("v1", 0.0, 0.8, 0.05),
    )
    .unwrap();
    let i = get(&w, "i(v1)");
    for (k, &v) in w.x.iter().enumerate() {
        let want = 1e-14 * (ryu_math::exp(v / (1.5 * VT)) - 1.0) + 1e-12 * v;
        // The source's current flows into its + terminal: −i(diode).
        assert!(
            rel(-i[k], want) < 1e-9 || (-i[k] - want).abs() < 1e-24,
            "{v}: {} {want}",
            -i[k]
        );
    }
}

/// With `rs`, the internal node sits `i·rs` below the anode, and the
/// junction across it follows the exponential; within 1e-6 relative,
/// Newton's `reltol` (1e-3) on a well-converged solution being far
/// tighter in practice, and the residual the solve leaves.
#[test]
fn a_series_resistance_drops_its_current() {
    let w = op("rs\nI1 0 a 10m\nD1 a 0 dm\n.model dm d is=1e-14 rs=5\n");
    let (va, vi) = (get(&w, "v(a)")[0], get(&w, "v(d1#internal)")[0]);
    assert!(rel(va - vi, 10e-3 * 5.0) < 1e-6, "{}", va - vi);
    let want = VT * ryu_math::ln(10e-3 / 1e-14 + 1.0);
    assert!((vi - want).abs() < 1e-6, "{vi} {want}");
}

/// In reverse breakdown, at `−bv`, the diode carries `ibv`: within 2e-3
/// relative, the fit's own tolerance (SPICE3's `reltol`, 1e-3) and the
/// `−1 + xbv/vt` and gmin terms the exponential leaves out.
#[test]
fn a_diode_breaks_down_at_its_breakdown_voltage() {
    let w = op("bv\nV1 a 0 -5\nD1 a 0 dz\n.model dz d bv=5 ibv=1m\n");
    let i = get(&w, "i(v1)")[0];
    assert!(rel(i, 1e-3) < 2e-3, "{i}");
    // Below breakdown the reverse current is about −is.
    let w = op("rev\nV1 a 0 -3\nD1 a 0 dz\n.model dz d bv=5 ibv=1m\n");
    let i = get(&w, "i(v1)")[0];
    assert!(i > 0.0 && i < 1e-11, "{i}");
}

/// The half-wave rectifier: on the positive half the output follows
/// the input less the junction's drop for its own current,
/// `n·vt·ln(i/is + 1)`, within 2 mV (the depletion charge of 1 pF
/// carries at most 2π·1kHz·5 V·1 pF ≈ 3e-8 A, nothing at 4 mA, but
/// little currents near the knee move the drop by a millivolt); on the
/// negative half it holds 0 within 50 µV (the reverse junction's 1 pF
/// passes at most `C·dv/dt = 1 pF·2π·1 kHz·5 V ≈ 31 nA`, 31 µV across
/// 1 kΩ; `is` and gmin add picovolts).
#[test]
fn a_half_wave_rectifier_passes_the_positive_half() {
    let w = run(
        "rect\nV1 in 0 sin(0 5 1k)\nD1 in out dm\nR1 out 0 1k\n.model dm d is=1e-14 cjo=1p\n",
        &tran(10e-6, 2e-3),
    )
    .unwrap();
    let (vin, vout) = (get(&w, "v(in)"), get(&w, "v(out)"));
    let mut peak = 0.0f64;
    for k in 0..w.x.len() {
        if vin[k] > 1.0 {
            let i = vout[k] / 1e3;
            let drop = VT * ryu_math::ln(i / 1e-14 + 1.0);
            assert!((vin[k] - vout[k] - drop).abs() < 2e-3, "t {}", w.x[k]);
        }
        if vin[k] < -0.1 {
            assert!(vout[k].abs() < 5e-5, "t {}: {}", w.x[k], vout[k]);
        }
        peak = peak.max(vout[k]);
    }
    // At the peak the drop is about 0.6 V or a little more.
    assert!(peak > 4.2 && peak < 4.4, "{peak}");
}

/// Reverse biased at 2 V, a diode's admittance is its depletion
/// capacitance `cj0/(1 + 2/vj)^m`: from the imaginary part of the
/// current a 1 V AC source drives, divided by ω. Within 1e-9 relative:
/// the AC solve is linear and exact but for rounding, and `tt·gd` adds
/// nothing with `tt = 0`.
#[test]
fn a_reverse_biased_diode_shows_its_depletion_capacitance() {
    let w = run(
        "cj\nV1 a 0 dc -2 ac 1\nD1 a 0 dm\n.model dm d cjo=2p vj=0.7 m=0.4\n",
        &ac(1e3, 1e6, 1),
    )
    .unwrap();
    let i = w.complex("i(v1)").unwrap();
    let want = 2e-12 / ryu_math::pow(1.0 + 2.0 / 0.7, 0.4);
    for (k, f) in w.x.iter().enumerate() {
        let c = -i[k].im / (2.0 * std::f64::consts::PI * f);
        assert!(rel(c, want) < 1e-9, "{f}: {c} {want}");
    }
}

/// At 37 °C a diode's forward current follows `is(T)` and `vt(T)`:
/// within 1e-9 relative, as at room temperature.
#[test]
fn a_hot_diode_follows_its_scaled_saturation_current() {
    let w = run(
        "hot\n.temp 37\nV1 a 0 0.6\nD1 a 0 dm\n.model dm d is=1e-14\n",
        &Analysis::Op,
    )
    .unwrap();
    let t = 310.15;
    let vt = 1.3806226e-23 / 1.6021918e-19 * t;
    let is = 1e-14 * ryu_math::exp((t / 300.15 - 1.0) * 1.11 / vt + 3.0 * ryu_math::ln(t / 300.15));
    let want = is * (ryu_math::exp(0.6 / vt) - 1.0) + 1e-12 * 0.6;
    let i = -get(&w, "i(v1)")[0];
    assert!(rel(i, want) < 1e-9, "{i} {want}");
}

#[test]
fn a_diode_with_no_saturation_current_is_invalid() {
    let e = run(
        "bad\nV1 a 0 1\nD1 a 0 dm\n.model dm d is=0\n",
        &Analysis::Op,
    )
    .unwrap_err();
    assert!(
        matches!(e, Error::Invalid { ref element, .. } if element == "d1"),
        "{e:?}"
    );
}
