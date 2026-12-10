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

// --- Bipolar transistors ---

/// A Gummel-Poon junction's current as `BJTload` computes it, gmin
/// included: the exponential above `−5·vt`, linear below.
fn gp_junction(v: f64, is: f64) -> f64 {
    if v > -5.0 * VT {
        is * (ryu_math::exp(v / VT) - 1.0) + 1e-12 * v
    } else {
        -is + 1e-12 * v
    }
}

/// With `vaf = var = ikf = ikr = ∞` and no leakage, Gummel-Poon is
/// Ebers-Moll's transport model: `ic = ibe − ibc − ibc/br`,
/// `ib = ibe/bf + ibc/br` with `ibe = is·(e^{vbe/vt} − 1)` (and gmin),
/// forward active and saturated alike. Within 1e-9 relative: the
/// sources fix both junctions, so only rounding is left.
#[test]
fn gummel_poon_reduces_to_ebers_moll() {
    let net = "em\nVB b 0 0.6\nVC c 0 2\nQ1 c b 0 qm\n.model qm npn is=1e-15 bf=50 br=2\n";
    for vc in [2.0, 0.3, 0.05] {
        let s = sim(net).unwrap();
        let mut f = s.flat().clone();
        for e in &mut f.elements {
            if let ryu_spice::circuit::FlatKind::V { src, .. } = &mut e.kind
                && e.name == "vc"
            {
                src.dc = vc;
            }
        }
        let w = Simulator::new(f, Options::default())
            .run(&dc("vb", 0.5, 0.75, 0.05), &Work::default())
            .unwrap();
        let (ic, ib) = (get(&w, "i(vc)"), get(&w, "i(vb)"));
        for (k, &vb) in w.x.iter().enumerate() {
            let ibe = gp_junction(vb, 1e-15);
            let ibc = gp_junction(vb - vc, 1e-15);
            let (want_c, want_b) = (ibe - ibc - ibc / 2.0, ibe / 50.0 + ibc / 2.0);
            assert!(
                rel(-ic[k], want_c) < 1e-9,
                "vc {vc} vb {vb}: {} {want_c}",
                -ic[k]
            );
            assert!(
                rel(-ib[k], want_b) < 1e-9,
                "vc {vc} vb {vb}: {} {want_b}",
                -ib[k]
            );
        }
    }
}

/// With `vaf` alone, `qb = 1/(1 − vbc/vaf)`, so `ic = (ibe − ibc)·(1 −
/// vbc/vaf) − ibc/br`: the output characteristic's slope in the active
/// region is `ibe/vaf`. Within 1e-9 relative, as above.
#[test]
fn the_early_voltage_tilts_the_output_characteristic() {
    let w = run(
        "early\nVB b 0 0.65\nVC c 0 1\nQ1 c b 0 qm\n.model qm npn is=1e-15 bf=80 vaf=40\n",
        &dc("vc", 0.5, 5.0, 0.5),
    )
    .unwrap();
    let ic = get(&w, "i(vc)");
    let ibe = gp_junction(0.65, 1e-15);
    for (k, &vc) in w.x.iter().enumerate() {
        let vbc = 0.65 - vc;
        let ibc = gp_junction(vbc, 1e-15);
        let want = (ibe - ibc) * (1.0 - vbc / 40.0) - ibc;
        assert!(rel(-ic[k], want) < 1e-9, "{vc}: {} {want}", -ic[k]);
    }
}

/// A common-emitter stage's small-signal gain is `−gm·Rc` with
/// `gm = ic/vt`: within 1 %, as the brief's hand analysis is (gm is
/// `(ic + is)/vt + gmin`, and the collector's own conductance with
/// `vaf = ∞` is gmin-sized).
#[test]
fn a_common_emitter_stage_has_gain_gm_times_rc() {
    let net = "ce\nVCC vcc 0 10\nVB b 0 dc 0.62 ac 1\nRC vcc c 2k\nQ1 c b 0 qm\n\
               .model qm npn is=1e-15 bf=100\n";
    let w = op(net);
    let ic = -get(&w, "i(vcc)")[0];
    let gm = ic / VT;
    let w = run(net, &ac(1e3, 1e3, 1)).unwrap();
    let g = w.complex("v(c)").unwrap()[0];
    assert!(
        rel(g.re, -gm * 2e3) < 1e-2 && g.im.abs() < 1e-9,
        "{g:?} {}",
        -gm * 2e3
    );
}

/// A pnp with every source reversed carries the npn's currents
/// reversed: within 1e-12 relative (polarity is a sign, so the two
/// runs differ only where rounding meets a sign).
#[test]
fn a_pnp_mirrors_an_npn() {
    let n = op(
        "n\nVB b 0 0.7\nVC c 0 3\nRB b bb 1k\nQ1 c bb 0 qm\n.model qm npn is=1e-15 bf=60 vaf=30 ikf=10m\n",
    );
    let p = op(
        "p\nVB b 0 -0.7\nVC c 0 -3\nRB b bb 1k\nQ1 c bb 0 qm\n.model qm pnp is=1e-15 bf=60 vaf=30 ikf=10m\n",
    );
    for name in ["i(vb)", "i(vc)", "v(bb)"] {
        let (a, b) = (get(&n, name)[0], get(&p, name)[0]);
        assert!(rel(-b, a) < 1e-12, "{name}: {a} {b}");
    }
}

/// `rb`, `re` and `rc` add the internal nodes `v(q1#base)`,
/// `v(q1#emitter)`, `v(q1#collector)`, each dropping its current times
/// its resistance (`rb` unmodulated: `rbm` defaults to `rb`). Within
/// 1e-9 relative: the resistors are linear rows of the last solve.
#[test]
fn the_terminal_resistances_are_internal_nodes() {
    let w = op(
        "rx\nVB b 0 0.8\nVC c 0 3\nQ1 c b 0 qm\n.model qm npn is=1e-15 bf=50 rb=200 re=2 rc=20\n",
    );
    let v = |n: &str| get(&w, n)[0];
    let (ib, ic) = (-v("i(vb)"), -v("i(vc)"));
    assert!(rel(v("v(b)") - v("v(q1#base)"), ib * 200.0) < 1e-9);
    assert!(rel(v("v(c)") - v("v(q1#collector)"), ic * 20.0) < 1e-9);
    assert!(rel(v("v(q1#emitter)"), (ib + ic) * 2.0) < 1e-9);
}

/// A switching stage with charges (`tf`, `tr`, `cje`, `cjc`, `cjs`)
/// settles after its input steps to the operating point of the final
/// input: within 1e-3 relative, Newton's `reltol`.
#[test]
fn a_switching_transistor_settles() {
    let net = |vin: &str| {
        format!(
            "sw\nVCC vcc 0 5\nVIN in 0 {vin}\nRB in b 10k\nRC vcc c 1k\nQ1 c b 0 0 qm\n\
             .model qm npn is=1e-15 bf=100 tf=0.3n tr=10n cje=1p cjc=0.5p cjs=0.2p vaf=50 rb=50\n"
        )
    };
    let w = run(&net("pulse(0 2 10n 5n 5n 1)"), &tran(5e-9, 2e-6)).unwrap();
    let c = get(&w, "v(c)");
    let done = op(&net("2"));
    let want = get(&done, "v(c)")[0];
    assert!(c[0] > 4.9, "{}", c[0]);
    let last = *c.last().unwrap();
    assert!(rel(last, want) < 1e-3, "{last} {want}");
}
