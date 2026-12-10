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

/// Two inductors `L1`, `L2` with `M = k·√(L1·L2)`, the primary driven
/// through `Rs` (an ideal source straight across an inductor is a loop
/// of voltage sources in DC), the secondary loaded by `RL`. With the
/// branch currents `i1`, `i2` into the dotted nodes,
/// `v1 = Rs·i1 + jωL1·i1 + jωM·i2` and `0 = jωM·i1 + (RL + jωL2)·i2`,
/// so with `Z1 = Rs + jωL1`, `Z2 = RL + jωL2` and `v2 = −RL·i2`:
/// `v2/v1 = jωM·RL / (Z1·Z2 + ω²M²)`.
/// The linear solve is exact to rounding (1e-9).
#[test]
fn coupled_inductors_transfer_as_the_closed_form() {
    let w = one(
        "coupled\nV1 in 0 DC 0 AC 1\nRs in p 1\nL1 p 0 1m\nL2 s 0 4m\nK1 L1 L2 0.9\n\
         RL s 0 100\n.ac dec 3 10 100k\n",
    );
    let (rs, l1, l2, rl) = (1.0, 1e-3, 4e-3, 100.0);
    let m = 0.9 * ryu_math::sqrt(l1 * l2);
    let s = complex(&w, "v(s)");
    for (k, &f) in w.x.iter().enumerate() {
        let om = 2.0 * PI * f;
        let num = C64::imag(om * m * rl);
        let den = C64::new(rs, om * l1) * C64::new(rl, om * l2) + C64::real(om * om * m * m);
        assert!(
            cclose(s[k], num / den, 1e-9),
            "{f}: {:?} {:?}",
            s[k],
            num / den
        );
    }
}

/// A transformer of `k` = 0.999, `L2/L1` = 4, its secondary lightly
/// loaded, driven through 1 Ω by a 1 kHz sine: the secondary follows
/// `k·√(L2/L1)` = 1.998 times the primary winding's voltage (the
/// load's effect, `ωL2(1 − k²)/RL`, is 5e-9). The trapezoid's error at
/// about 50 steps a period bounds the tolerance: 1e-4 V pointwise
/// (5e-5 of the 2 V amplitude; 1e-5 is seen), and the peaks' ratio
/// within 1e-5. The coupled flux runs through every step's history, so
/// a `K` that left the flux or its derivative uncoupled would miss by
/// the whole coupling.
#[test]
fn a_transformer_steps_up_by_its_turns_ratio() {
    let w = one(
        "transformer\nV1 in 0 SIN(0 1 1k)\nRs in p 1\nL1 p 0 1m\nL2 s 0 4m\nK1 L1 L2 0.999\nRL s 0 10k\n\
         .tran 20u 2m\n",
    );
    let (p, s) = (real(&w, "v(p)"), real(&w, "v(s)"));
    let ratio = 0.999 * 2.0;
    let (mut ps, mut pp, mut worst) = (0.0f64, 0.0f64, 0.0f64);
    for k in 0..w.x.len() {
        worst = worst.max((s[k] - ratio * p[k]).abs());
        ps = ps.max(s[k].abs());
        pp = pp.max(p[k].abs());
    }
    assert!(worst < 1e-4, "{worst}");
    assert!(close(ps / pp, ratio, 1e-5), "{}", ps / pp);
}

/// In DC inductors are shorts, so a coupling changes nothing: the
/// solutions with and without it are the same bits.
#[test]
fn coupled_inductors_are_shorts_in_dc() {
    let base = "dc\nV1 in 0 1\nR1 in p 1k\nL1 p 0 1m\nL2 s 0 4m\nR2 s 0 1k\n";
    let plain = one(&format!("{base}.op\n"));
    let coupled = one(&format!("{base}K1 L1 L2 0.5\n.op\n"));
    assert_eq!(plain.real, coupled.real);
    assert!(close(real(&plain, "i(l1)")[0], 1e-3, 1e-12));
    assert_eq!(real(&plain, "v(p)")[0], 0.0);
}

const SWITCH: &str = "switch\nVc ctl 0 PWL(0 0 1m 2 2m 0)\nVdd vdd 0 1\nR1 vdd out 1k\n\
     S1 out 0 ctl 0 sm\n.model sm sw vt=1 vh=0.5 ron=10 roff=1meg\n.tran 10u 2m\n";

/// A switch driven by a triangle from 0 to 2 V and back: off until the
/// control passes `vt + vh` = 1.5 V (at 0.75 ms), on until it falls
/// below `vt − vh` = 0.5 V (at 1.75 ms), so it is on at 1 V on the way
/// down and off at 1 V on the way up. The divider is exact to rounding
/// (1e-9).
#[test]
fn a_switch_turns_on_and_off_across_its_hysteresis_band() {
    let w = one(SWITCH);
    let (on, off) = (10.0 / 1010.0, 1e6 / (1e6 + 1e3));
    let out = real(&w, "v(out)");
    let ctl = real(&w, "v(ctl)");
    let mut seen = [false; 4];
    for (k, &t) in w.x.iter().enumerate() {
        let rising = t <= 1e-3;
        let c = ctl[k];
        let want = if rising {
            if c > 1.5 + 1e-9 {
                Some(on)
            } else if c < 1.5 - 1e-9 {
                Some(off)
            } else {
                None
            }
        } else if c > 0.5 + 1e-9 {
            Some(on)
        } else if c < 0.5 - 1e-9 {
            Some(off)
        } else {
            None
        };
        if let Some(v) = want {
            assert!(close(out[k], v, 1e-9), "{t}: {} {}", out[k], v);
        }
        // The band, both ways.
        if (0.9..1.1).contains(&c) {
            seen[usize::from(!rising)] = true;
            assert!(close(out[k], if rising { off } else { on }, 1e-9), "{t}");
        }
        if c > 1.9 {
            seen[2] = true;
        }
        if t > 1.9e-3 {
            seen[3] = true;
        }
    }
    assert_eq!(seen, [true; 4]);
}

/// A current-controlled switch at its operating point: on above
/// `it + ih`, off below `it − ih`, and inside the band its `on` or
/// `off` keyword decides; AC sees the operating point's conductance.
#[test]
fn a_current_switch_starts_where_its_keyword_says_inside_the_band() {
    let deck = |ma: f64, word: &str| {
        format!(
            "w\nIc 0 c {ma}m\nVs c 0 0\nVdd vdd 0 DC 1 AC 1\nR1 vdd out 1k\n\
             W1 out 0 vs cm {word}\n.model cm csw it=1m ih=0.2m ron=1 roff=1e6\n.op\n.ac lin 1 1k 1k\n"
        )
    };
    let (on, off) = (1.0 / 1001.0, 1e6 / (1e6 + 1e3));
    for (ma, word, want) in [
        (2.0, "", on),
        (0.5, "on", off),
        (1.0, "on", on),
        (1.0, "off", off),
        (1.0, "", off),
    ] {
        let w = run(&deck(ma, word)).unwrap();
        let v = real(&w[0], "v(out)")[0];
        assert!(close(v, want, 1e-9), "{ma} {word}: {v}");
        let ac = complex(&w[1], "v(out)")[0];
        assert!(cclose(ac, C64::real(want), 1e-9), "{ma} {word}: {ac:?}");
    }
}

/// The input impedance of a line shorted at its far end is
/// `j·z0·tan(ω·td)`: open at a quarter wave (the source's full 1 V
/// appears, within 1e-12 of `tan`'s pole at the float nearest π/2), a
/// short at a half wave, and the closed form between (1e-9).
#[test]
fn a_shorted_line_is_open_at_a_quarter_wave_and_shorted_at_a_half() {
    let td = 1e-9;
    let at = |f: f64| {
        let w = one(&format!(
            "stub\nV1 in 0 DC 0 AC 1\nRs in a 50\nT1 a 0 0 0 z0=50 td={td}\n.ac lin 1 {f} {f}\n"
        ));
        complex(&w, "v(a)")[0]
    };
    let quarter = at(1.0 / (4.0 * td));
    assert!(cclose(quarter, C64::real(1.0), 1e-12), "{quarter:?}");
    let half = at(1.0 / (2.0 * td));
    assert!(half.abs() < 1e-12, "{half:?}");
    let f = 1e8;
    let zin = C64::imag(50.0 * ryu_math::tan(2.0 * PI * f * td));
    let want = zin / (C64::real(50.0) + zin);
    assert!(cclose(at(f), want, 1e-9));
}

/// In DC a line is a pair of wires: both ports at the same voltage, the
/// current through (exact to rounding, 1e-12).
#[test]
fn a_line_carries_dc_through() {
    let w = one("dc\nV1 in 0 1\nR1 in a 1k\nT1 a 0 b 0 z0=50 td=1n\nR2 b 0 1k\n.op\n");
    assert!(close(real(&w, "v(a)")[0], 0.5, 1e-12));
    assert!(close(real(&w, "v(b)")[0], 0.5, 1e-12));
    assert!(close(real(&w, "i(t1)")[0], 0.5e-3, 1e-12));
    assert!(close(real(&w, "i(t1#2)")[0], -0.5e-3, 1e-12));
}

/// Every value these devices can't take is refused, naming the element.
#[test]
fn values_the_devices_cannot_take_are_invalid() {
    let invalid = |text: &str, name: &str| {
        let e = run(&format!("bad\n{text}.op\n")).unwrap_err();
        assert!(
            matches!(&e, Error::Invalid { element, .. } if element == name),
            "{text}: {e:?}"
        );
    };
    let ls = "V1 1 0 1\nR1 1 2 1\nL1 2 0 1m\nL2 3 0 1m\nR2 3 0 1\n";
    invalid(&format!("{ls}K1 L1 L2 1\n"), "k1");
    invalid(&format!("{ls}K1 L1 L2 -1.5\n"), "k1");
    invalid(&format!("{ls}K1 L1 L2 0\n"), "k1");
    let line = "V1 1 0 1\nR1 1 0 1\nR2 2 0 1\n";
    invalid(&format!("{line}T1 1 0 2 0 z0=0 td=1n\n"), "t1");
    invalid(&format!("{line}T1 1 0 2 0 z0=50 td=0\n"), "t1");
    let sw = "V1 1 0 1\nR1 1 0 1\nR2 2 0 1\n";
    invalid(&format!("{sw}S1 2 0 1 0 m\n.model m sw ron=0\n"), "s1");
    invalid(&format!("{sw}S1 2 0 1 0 m\n.model m sw roff=-1\n"), "s1");
    invalid(&format!("{sw}S1 2 0 1 0 m\n.model m sw vh=-0.1\n"), "s1");
    invalid(&format!("{sw}W1 2 0 v1 m\n.model m csw ron=0\n"), "w1");
}

/// A 50 Ω line of 2 ns into 50 Ω from a 50 Ω source: the far end is
/// the near end's half-height pulse 2 ns later, and nothing returns.
/// Away from the edges (whose incident wave is interpolated between
/// accepted points) the levels are exact to rounding (1e-9).
#[test]
fn a_matched_line_delays_a_pulse_without_reflection() {
    let w = one(
        "matched\nV1 in 0 PULSE(0 1 1n 0.1n 0.1n 5n 100n)\nRs in a 50\nT1 a 0 b 0 z0=50 td=2n\n\
         RL b 0 50\n.tran 0.05n 12n\n",
    );
    let (a, b) = (real(&w, "v(a)"), real(&w, "v(b)"));
    let pulse = |t: f64| {
        if t <= 1e-9 {
            0.0
        } else if t <= 1.1e-9 {
            (t - 1e-9) / 0.1e-9
        } else if t <= 6.1e-9 {
            1.0
        } else if t <= 6.2e-9 {
            1.0 - (t - 6.1e-9) / 0.1e-9
        } else {
            0.0
        }
    };
    let flat = |t: f64| {
        [1e-9, 1.1e-9, 6.1e-9, 6.2e-9]
            .iter()
            .all(|c| (t - c).abs() > 0.15e-9)
    };
    let mut checked = 0;
    for (k, &t) in w.x.iter().enumerate() {
        if flat(t) {
            assert!((a[k] - 0.5 * pulse(t)).abs() < 1e-9, "a {t}: {}", a[k]);
        }
        if flat(t - 2e-9) {
            assert!(
                (b[k] - 0.5 * pulse(t - 2e-9)).abs() < 1e-9,
                "b {t}: {}",
                b[k]
            );
            checked += 1;
        }
        assert!(b[k] <= 0.5 + 1e-9 && a[k] <= 0.5 + 1e-9);
    }
    assert!(checked > 20);
}

/// No step is longer than the line's delay, the first included (the
/// transient's own first step, a tenth of its printing step, is five
/// times the delay here), so the incident wave is always history: a
/// ramp, which linear interpolation follows exactly, arrives delayed by
/// `td` to rounding (1e-9) away from its corner.
#[test]
fn a_line_bounds_every_step_by_its_delay() {
    let td = 0.1e-9;
    let w = one(
        "short delay\nV1 in 0 PWL(0 0 0.5n 1)\nRs in a 50\nT1 a 0 b 0 z0=50 td=0.1n\n\
         RL b 0 50\n.tran 5n 500n\n",
    );
    for pair in w.x.windows(2) {
        assert!(pair[1] - pair[0] <= td * (1.0 + 1e-9), "{pair:?}");
    }
    let b = real(&w, "v(b)");
    let ramp = |t: f64| 0.5 * (t / 0.5e-9).clamp(0.0, 1.0);
    for (k, &t) in w.x.iter().enumerate() {
        if (t - 0.6e-9).abs() > 0.11e-9 {
            assert!((b[k] - ramp(t - td)).abs() < 1e-9, "{t}: {}", b[k]);
        }
    }
}

/// The same line into an open end doubles the step there, and the
/// reflection arrives back at the source after 2·td with the same
/// sign; into a short it cancels the step (opposite sign). Levels
/// away from the edges are exact to rounding (1e-9).
#[test]
fn an_open_line_reflects_in_phase_and_a_shorted_one_inverted() {
    for (load, far, back) in [("", 1.0, 1.0), ("Rs2 b 0 1e-6\n", 0.0, 0.0)] {
        let w = one(&format!(
            "reflect\nV1 in 0 PULSE(0 1 1n 0.1n 0.1n 50n 100n)\nRs in a 50\n\
             T1 a 0 b 0 z0=50 td=2n\n{load}.tran 0.05n 9n\n"
        ));
        let (a, b) = (real(&w, "v(a)"), real(&w, "v(b)"));
        for (k, &t) in w.x.iter().enumerate() {
            if (1.3e-9..4.9e-9).contains(&t) {
                assert!((a[k] - 0.5).abs() < 1e-9, "{load} a {t}: {}", a[k]);
            }
            if t > 5.4e-9 {
                assert!((a[k] - back * 1.0).abs() < 1e-5, "{load} a {t}: {}", a[k]);
            }
            if t > 3.4e-9 {
                assert!((b[k] - far).abs() < 1e-5, "{load} b {t}: {}", b[k]);
            }
        }
    }
}
