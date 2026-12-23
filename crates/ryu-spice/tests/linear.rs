//! The engine on linear circuits against their closed forms (ryueda
//! 12.B): operating points, DC sweeps, AC and transients, the refusals
//! and the caps. Each check states its tolerance and why.

use ryu_spice::Error;
use ryu_spice::analysis::{AcScale, AcSweep, Analysis, DcSweep, TranSpec, Waveforms};
use ryu_spice::circuit::{Flat, FlatElement, FlatKind, Node, SourceValues, Wave};
use ryu_spice::core::{C64, Limits, Method, Options, Work};
use ryu_spice::sim::Simulator;
use std::f64::consts::PI;
use std::sync::atomic::AtomicBool;

/// A flat circuit written by hand: nodes by name, elements in order,
/// each element's line its position from 1.
#[derive(Default)]
struct Net {
    nodes: Vec<String>,
    elements: Vec<FlatElement>,
}

impl Net {
    fn new() -> Net {
        Net {
            nodes: vec!["0".into()],
            elements: Vec::new(),
        }
    }

    fn node(&mut self, name: &str) -> Node {
        if let Some(i) = self.nodes.iter().position(|n| n == name) {
            return i;
        }
        self.nodes.push(name.into());
        self.nodes.len() - 1
    }

    fn add(mut self, name: &str, kind: FlatKind) -> Net {
        let line = self.elements.len() + 1;
        self.elements.push(FlatElement {
            name: name.into(),
            line,
            kind,
        });
        self
    }

    fn r(mut self, name: &str, a: &str, b: &str, r: f64) -> Net {
        let (a, b) = (self.node(a), self.node(b));
        self.add(name, FlatKind::R { a, b, r })
    }

    fn c(mut self, name: &str, a: &str, b: &str, c: f64, ic: Option<f64>) -> Net {
        let (a, b) = (self.node(a), self.node(b));
        self.add(name, FlatKind::C { a, b, c, ic })
    }

    fn l(mut self, name: &str, a: &str, b: &str, l: f64, ic: Option<f64>) -> Net {
        let (a, b) = (self.node(a), self.node(b));
        self.add(name, FlatKind::L { a, b, l, ic })
    }

    fn v(mut self, name: &str, p: &str, n: &str, src: SourceValues) -> Net {
        let (p, n) = (self.node(p), self.node(n));
        self.add(name, FlatKind::V { p, n, src })
    }

    fn i(mut self, name: &str, p: &str, n: &str, src: SourceValues) -> Net {
        let (p, n) = (self.node(p), self.node(n));
        self.add(name, FlatKind::I { p, n, src })
    }

    fn flat(self) -> Flat {
        Flat {
            nodes: self.nodes,
            elements: self.elements,
            warnings: Vec::new(),
            temp: 27.0,
            tnom: 27.0,
        }
    }
}

fn dc(v: f64) -> SourceValues {
    SourceValues {
        dc: v,
        ..SourceValues::default()
    }
}

fn run(flat: Flat, analysis: &Analysis) -> Result<Waveforms, Error> {
    Simulator::new(flat, Options::default()).run(analysis, &Work::default())
}

fn at(w: &Waveforms, name: &str) -> f64 {
    w.real(name).unwrap()[0]
}

/// Linear operating points are one LU solve from Newton's view: within
/// 1e-12 relative, a few roundings of the elimination.
fn close(got: f64, want: f64) {
    assert!(
        (got - want).abs() <= 1e-12 * want.abs().max(1e-12),
        "{got} != {want}"
    );
}

#[test]
fn a_divider_divides() {
    let w = run(
        Net::new()
            .v("v1", "in", "0", dc(10.0))
            .r("r1", "in", "mid", 1e3)
            .r("r2", "mid", "0", 3e3)
            .flat(),
        &Analysis::Op,
    )
    .unwrap();
    assert_eq!(w.analysis, "op");
    close(at(&w, "v(in)"), 10.0);
    close(at(&w, "v(mid)"), 7.5);
    let names: Vec<&str> = w.real.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["v(in)", "v(mid)", "i(v1)"]);
}

#[test]
fn a_current_source_drives_its_negative_node() {
    let w = run(
        Net::new()
            .i("i1", "0", "a", dc(1e-3))
            .r("r1", "a", "0", 1e3)
            .flat(),
        &Analysis::Op,
    )
    .unwrap();
    close(at(&w, "v(a)"), 1.0);
}

/// The bridge's nodal equations: 5·v2 − 2·v3 = 20, 5·v3 − 2·v2 = 10.
#[test]
fn an_unbalanced_bridge_solves() {
    let w = run(
        Net::new()
            .v("v1", "1", "0", dc(10.0))
            .r("r1", "1", "2", 1e3)
            .r("r2", "2", "0", 2e3)
            .r("r3", "1", "3", 2e3)
            .r("r4", "3", "0", 1e3)
            .r("r5", "2", "3", 1e3)
            .flat(),
        &Analysis::Op,
    )
    .unwrap();
    close(at(&w, "v(2)"), 40.0 / 7.0);
    close(at(&w, "v(3)"), 30.0 / 7.0);
}

#[test]
fn a_source_delivering_power_has_a_negative_current() {
    let w = run(
        Net::new()
            .v("v1", "in", "0", dc(10.0))
            .r("r1", "in", "0", 4e3)
            .flat(),
        &Analysis::Op,
    )
    .unwrap();
    close(at(&w, "i(v1)"), -2.5e-3);
}

#[test]
fn a_loop_of_voltage_sources_is_singular() {
    let e = run(
        Net::new()
            .v("v1", "a", "0", dc(1.0))
            .v("v2", "a", "0", dc(2.0))
            .flat(),
        &Analysis::Op,
    )
    .unwrap_err();
    assert!(matches!(e, Error::Singular { .. }), "{e:?}");
}

/// A node reached only through a capacitor has an empty row and
/// column in DC, so any LU names it.
#[test]
fn a_floating_node_is_singular() {
    let e = run(
        Net::new()
            .v("v1", "a", "0", dc(1.0))
            .r("r1", "a", "0", 1e3)
            .c("c1", "f", "0", 1e-6, None)
            .flat(),
        &Analysis::Op,
    )
    .unwrap_err();
    assert_eq!(
        e,
        Error::Singular {
            unknown: "v(f)".into()
        }
    );
}

fn dc_sweep(what: &str, start: f64, stop: f64, step: f64) -> DcSweep {
    DcSweep {
        what: what.into(),
        param: false,
        start,
        stop,
        step,
        outer: None,
    }
}

#[test]
fn a_swept_divider_is_a_line() {
    let w = run(
        Net::new()
            .v("v1", "in", "0", dc(0.0))
            .r("r1", "in", "mid", 1e3)
            .r("r2", "mid", "0", 1e3)
            .flat(),
        &Analysis::Dc(dc_sweep("v1", 0.0, 5.0, 0.5)),
    )
    .unwrap();
    assert_eq!((w.analysis, w.scale.as_str()), ("dc", "v1"));
    assert_eq!(w.x.len(), 11);
    let mid = w.real("v(mid)").unwrap();
    for (k, (&x, &v)) in w.x.iter().zip(mid).enumerate() {
        assert_eq!(x, k as f64 * 0.5);
        // Within 1e-12 absolute: one solve's roundings on volts.
        assert!((v - x / 2.0).abs() < 1e-12, "{x}: {v}");
    }
}

#[test]
fn a_nested_sweep_runs_the_inner_once_per_outer_point() {
    let w = run(
        Net::new()
            .v("v1", "a", "0", dc(0.0))
            .v("v2", "b", "0", dc(0.0))
            .r("r1", "a", "m", 1e3)
            .r("r2", "b", "m", 1e3)
            .flat(),
        &Analysis::Dc(DcSweep {
            outer: Some(Box::new(dc_sweep("v2", 0.0, 2.0, 1.0))),
            ..dc_sweep("v1", 0.0, 1.0, 0.5)
        }),
    )
    .unwrap();
    assert_eq!(w.x, [0.0, 0.5, 1.0, 0.0, 0.5, 1.0, 0.0, 0.5, 1.0]);
    let m = w.real("v(m)").unwrap();
    for (k, (&x, &v)) in w.x.iter().zip(m).enumerate() {
        let want = (x + (k / 3) as f64) / 2.0;
        assert!((v - want).abs() < 1e-12, "{k}: {v}");
    }
}

#[test]
fn a_sweep_of_an_unknown_source_is_undefined() {
    let e = run(
        Net::new()
            .v("v1", "a", "0", dc(1.0))
            .r("r1", "a", "0", 1.0)
            .flat(),
        &Analysis::Dc(dc_sweep("v9", 0.0, 1.0, 0.5)),
    )
    .unwrap_err();
    assert!(
        matches!(e, Error::Undefined { what: "source", .. }),
        "{e:?}"
    );
}

fn ac(mag: f64) -> SourceValues {
    SourceValues {
        ac_mag: mag,
        ..SourceValues::default()
    }
}

fn rc_lowpass() -> Flat {
    Net::new()
        .v("v1", "in", "0", ac(1.0))
        .r("r1", "in", "out", 1e3)
        .c("c1", "out", "0", 1e-6, None)
        .flat()
}

/// AC is one complex solve a point: within 1e-9 relative of
/// `1/(1 + jωRC)`, far above the solve's roundings.
#[test]
fn an_rc_low_pass_is_3db_down_at_its_corner() {
    let (r, c) = (1e3, 1e-6);
    let fc = 1.0 / (2.0 * PI * r * c);
    let w = run(
        rc_lowpass(),
        &Analysis::Ac(AcSweep {
            scale: AcScale::Dec,
            points: 1,
            start: fc / 100.0,
            stop: fc * 100.0,
        }),
    )
    .unwrap();
    assert_eq!((w.analysis, w.scale.as_str()), ("ac", "frequency"));
    assert_eq!(w.x.len(), 5);
    let out = w.complex("v(out)").unwrap();
    for (&f, &h) in w.x.iter().zip(out) {
        let want = C64::real(1.0) / C64::new(1.0, 2.0 * PI * f * r * c);
        assert!((h - want).abs() <= 1e-9 * want.abs(), "{f}: {h:?}");
    }
    let corner = run(
        rc_lowpass(),
        &Analysis::Ac(AcSweep {
            scale: AcScale::Lin,
            points: 1,
            start: fc,
            stop: fc,
        }),
    )
    .unwrap();
    let h = corner.complex("v(out)").unwrap()[0];
    let db = 20.0 * ryu_math::ln(h.abs()) / ryu_math::ln(10.0);
    assert!((db - -3.0103).abs() < 1e-4, "{db}");
    assert!((h.phase_deg() - -45.0).abs() < 1e-9, "{}", h.phase_deg());
}

/// A parallel RLC driven by a current: at `1/(2π√(LC))` the L and C
/// cancel and the node sees R alone; everywhere its impedance.
#[test]
fn a_tank_resonates_at_its_frequency() {
    let (r, l, c) = (1e3, 1e-3, 1e-6);
    let f0 = 1.0 / (2.0 * PI * ryu_math::sqrt(l * c));
    let tank = || {
        Net::new()
            .i("i1", "0", "t", ac(1.0))
            .r("r1", "t", "0", r)
            .l("l1", "t", "0", l, None)
            .c("c1", "t", "0", c, None)
            .flat()
    };
    let w = run(
        tank(),
        &Analysis::Ac(AcSweep {
            scale: AcScale::Lin,
            points: 1,
            start: f0,
            stop: f0,
        }),
    )
    .unwrap();
    let v = w.complex("v(t)").unwrap()[0];
    assert!((v - C64::real(r)).abs() <= 1e-9 * r, "{v:?}");
    let sweep = run(
        tank(),
        &Analysis::Ac(AcSweep {
            scale: AcScale::Oct,
            points: 4,
            start: f0 / 4.0,
            stop: f0 * 4.0,
        }),
    )
    .unwrap();
    let vt = sweep.complex("v(t)").unwrap();
    for (&f, &v) in sweep.x.iter().zip(vt) {
        let om = 2.0 * PI * f;
        let y = C64::new(1.0 / r, om * c - 1.0 / (om * l));
        let z = C64::real(1.0) / y;
        assert!((v - z).abs() <= 1e-9 * z.abs(), "{f}: {v:?}");
        assert!(v.abs() <= r * (1.0 + 1e-12));
    }
}

#[test]
fn ac_is_the_same_on_one_thread_or_four() {
    let spec = Analysis::Ac(AcSweep {
        scale: AcScale::Dec,
        points: 20,
        start: 1.0,
        stop: 1e6,
    });
    let on = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| run(rc_lowpass(), &spec).unwrap())
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.x.len(), 121);
    assert_eq!(one, four);
}

fn wave(w: Wave) -> SourceValues {
    SourceValues {
        wave: Some(w),
        ..SourceValues::default()
    }
}

/// A one-volt step at time 0 with a nanosecond's edge, held past any stop.
fn step() -> SourceValues {
    wave(Wave::Pulse([
        Some(0.0),
        Some(1.0),
        Some(0.0),
        Some(1e-9),
        Some(1e-9),
        Some(1.0),
        Some(2.0),
    ]))
}

fn tran(step: f64, stop: f64, max_step: Option<f64>, uic: bool) -> Analysis {
    Analysis::Tran(TranSpec {
        step,
        stop,
        start: 0.0,
        max_step,
        uic,
    })
}

fn rc_step(method: Method) -> Waveforms {
    let options = Options {
        method,
        ..Options::default()
    };
    Simulator::new(
        Net::new()
            .v("v1", "in", "0", step())
            .r("r1", "in", "out", 1e3)
            .c("c1", "out", "0", 1e-6, None)
            .flat(),
        options,
    )
    .run(&tran(1e-5, 5e-3, None, false), &Work::default())
    .unwrap()
}

/// After the edge, `v = 1 − e^{−(t − tr/2)/RC}` within 1e-3 of the
/// step: SPICE's own accuracy with `reltol` 1e-3 and `trtol` 7.
#[test]
fn an_rc_charges_exponentially() {
    for method in [Method::Trapezoidal, Method::Gear] {
        let w = rc_step(method);
        assert_eq!((w.analysis, w.scale.as_str()), ("tran", "time"));
        assert_eq!(*w.x.last().unwrap(), 5e-3);
        let out = w.real("v(out)").unwrap();
        for (&t, &v) in w.x.iter().zip(out) {
            if t < 1e-6 {
                continue;
            }
            let want = 1.0 - ryu_math::exp(-(t - 0.5e-9) / 1e-3);
            assert!((v - want).abs() < 1e-3, "{method:?} {t}: {v} vs {want}");
        }
        assert!(w.log.accepted > 10, "{:?}", w.log);
    }
}

#[test]
fn an_rl_current_rises_exponentially() {
    let w = run(
        Net::new()
            .v("v1", "in", "0", step())
            .r("r1", "in", "a", 10.0)
            .l("l1", "a", "0", 10e-3, None)
            .flat(),
        &tran(1e-5, 5e-3, None, false),
    )
    .unwrap();
    let i = w.real("i(l1)").unwrap();
    for (&t, &i) in w.x.iter().zip(i) {
        if t < 1e-6 {
            continue;
        }
        // Within 1e-3 of the final 0.1 A, as for the RC.
        let want = 0.1 * (1.0 - ryu_math::exp(-(t - 0.5e-9) / 1e-3));
        assert!((i - want).abs() < 1e-4, "{t}: {i} vs {want}");
    }
}

/// A source across a resistor: the node is the source's value at every
/// point, within an ulp or two (the LU's elimination order rounds the
/// solve; the source's value itself is exact).
#[test]
fn a_sine_across_a_resistor_is_the_sine() {
    let sin = Wave::Sin([Some(0.0), Some(1.0), Some(1e3), None, None, None]);
    let w = run(
        Net::new()
            .v("v1", "a", "0", wave(sin.clone()))
            .r("r1", "a", "0", 1e3)
            .flat(),
        &tran(1e-5, 2e-3, None, false),
    )
    .unwrap();
    let (va, iv) = (w.real("v(a)").unwrap(), w.real("i(v1)").unwrap());
    for ((&t, &v), &i) in w.x.iter().zip(va).zip(iv) {
        let want = sin.value(t, 1e-5, 2e-3);
        assert!(
            (v - want).abs() <= 4.0 * f64::EPSILON * want.abs().max(1e-300),
            "{t}: {v} vs {want}"
        );
        assert!((i + v / 1e3).abs() < 1e-15);
    }
}

#[test]
fn a_transient_gives_the_same_bits_twice() {
    assert_eq!(rc_step(Method::Trapezoidal), rc_step(Method::Trapezoidal));
}

#[test]
fn a_tighter_tolerance_takes_more_steps_and_lands_closer() {
    // Steps as long as RC itself, so only the truncation error holds
    // them back.
    let worst = |reltol: f64| {
        let w = Simulator::new(
            Net::new()
                .v("v1", "in", "0", step())
                .r("r1", "in", "out", 1e3)
                .c("c1", "out", "0", 1e-6, None)
                .flat(),
            Options {
                reltol,
                ..Options::default()
            },
        )
        .run(&tran(1e-3, 5e-3, Some(1e-3), false), &Work::default())
        .unwrap();
        let out = w.real("v(out)").unwrap();
        let err =
            w.x.iter()
                .zip(out)
                .filter(|(t, _)| **t >= 1e-6)
                .map(|(&t, &v)| (v - (1.0 - ryu_math::exp(-(t - 0.5e-9) / 1e-3))).abs())
                .fold(0.0, f64::max);
        (w.log.accepted, err)
    };
    let (loose, tight) = (worst(1e-3), worst(1e-5));
    assert!(tight.0 > loose.0, "{loose:?} {tight:?}");
    assert!(tight.1 < loose.1 / 5.0, "{loose:?} {tight:?}");
    // SPICE's defaults (trtol 7) allow a few per cent here.
    assert!(loose.1 < 3e-2, "{loose:?}");
}

#[test]
fn time_points_land_on_a_piecewise_lines_corners() {
    let pwl = Wave::Pwl(vec![(0.0, 0.0), (1e-3, 1.0), (1.5e-3, 1.0), (3e-3, -1.0)]);
    let w = run(
        Net::new()
            .v("v1", "a", "0", wave(pwl.clone()))
            .r("r1", "a", "0", 1e3)
            .flat(),
        &tran(1e-4, 4e-3, None, false),
    )
    .unwrap();
    let va = w.real("v(a)").unwrap();
    for corner in [1e-3, 1.5e-3, 3e-3, 4e-3] {
        let k = w.x.iter().position(|&t| t == corner);
        assert!(k.is_some(), "{corner} not in {:?}", w.x);
        assert_eq!(va[k.unwrap()], pwl.value(corner, 1e-4, 4e-3));
    }
}

/// A series RLC discharging its capacitor (`uic`, 1 V): `v(a) =
/// e^{−αt}(cos ωd·t + α/ωd·sin ωd·t)`. With a step of at most 1 µs
/// (ωd·h ≈ 0.03) the trapezoid's phase error over five periods is
/// below 1e-3 of a period, so the waveform is within 1e-3 and each
/// rising zero crossing within 1e-3 of a period of the closed form's.
#[test]
fn an_rlc_rings_at_its_damped_frequency() {
    let (r, l, c) = (10.0, 1e-3, 1e-6);
    let w = run(
        Net::new()
            .c("c1", "a", "0", c, Some(1.0))
            .l("l1", "a", "b", l, None)
            .r("r1", "b", "0", r)
            .flat(),
        &tran(1e-6, 1e-3, Some(1e-6), true),
    )
    .unwrap();
    let alpha = r / (2.0 * l);
    let wd = ryu_math::sqrt(1.0 / (l * c) - alpha * alpha);
    let exact = |t: f64| {
        ryu_math::exp(-alpha * t) * (ryu_math::cos(wd * t) + alpha / wd * ryu_math::sin(wd * t))
    };
    let va = w.real("v(a)").unwrap();
    for (&t, &v) in w.x.iter().zip(va).skip(1) {
        assert!((v - exact(t)).abs() < 1e-3, "{t}: {v} vs {}", exact(t));
    }
    // Rising crossings, linearly interpolated.
    let mut ups = Vec::new();
    for k in 2..w.x.len() {
        if va[k - 1] < 0.0 && va[k] >= 0.0 {
            let f = va[k - 1] / (va[k - 1] - va[k]);
            ups.push(w.x[k - 1] + f * (w.x[k] - w.x[k - 1]));
        }
    }
    let period = 2.0 * PI / wd;
    assert!(ups.len() >= 4, "{ups:?}");
    for p in ups.windows(2) {
        assert!(((p[1] - p[0]) - period).abs() < 1e-3 * period, "{ups:?}");
    }
}

/// A charged capacitor (`ic` 5 V, `uic`) into 1 kΩ: `5·e^{−t/RC}` within
/// 1e-3 of its start.
#[test]
fn a_charged_capacitor_discharges_from_its_ic() {
    let w = run(
        Net::new()
            .c("c1", "a", "0", 1e-6, Some(5.0))
            .r("r1", "a", "0", 1e3)
            .flat(),
        &tran(1e-5, 5e-3, None, true),
    )
    .unwrap();
    let va = w.real("v(a)").unwrap();
    for (&t, &v) in w.x.iter().zip(va).skip(1) {
        let want = 5.0 * ryu_math::exp(-t / 1e-3);
        assert!((v - want).abs() < 5e-3, "{t}: {v} vs {want}");
    }
}

#[test]
fn a_transient_past_its_point_cap_stops() {
    let work = Work {
        limits: Limits {
            time_points: 5,
            ..Limits::default()
        },
        cancel: None,
    };
    let e = Simulator::new(rc_lowpass(), Options::default())
        .run(&tran(1e-5, 5e-3, None, false), &work)
        .unwrap_err();
    assert_eq!(
        e,
        Error::CapExceeded {
            cap: "time_points",
            limit: 5
        }
    );
}

#[test]
fn a_cancelled_run_stops() {
    let flag = AtomicBool::new(true);
    let work = Work {
        limits: Limits::default(),
        cancel: Some(&flag),
    };
    let sim = Simulator::new(rc_lowpass(), Options::default());
    for a in [Analysis::Op, tran(1e-5, 5e-3, None, false)] {
        assert_eq!(sim.run(&a, &work), Err(Error::Cancelled));
    }
}

#[test]
fn too_many_elements_pass_the_cap() {
    let work = Work {
        limits: Limits {
            elements: 2,
            ..Limits::default()
        },
        cancel: None,
    };
    let e = Simulator::new(rc_lowpass(), Options::default())
        .run(&Analysis::Op, &work)
        .unwrap_err();
    assert_eq!(
        e,
        Error::CapExceeded {
            cap: "elements",
            limit: 2
        }
    );
}

fn flat_of(text: &str) -> ryu_spice::circuit::Flat {
    let no_files = |_: &str, _: Option<&str>| None;
    let c = ryu_spice::netlist::parse(
        text.as_bytes(),
        &ryu_spice::netlist::ParseOptions {
            title: true,
            include: &no_files,
        },
    )
    .unwrap();
    ryu_spice::flatten::flatten(&c, &ryu_spice::flatten::Overrides::default()).unwrap()
}

/// Nodes with no DC path to ground (ryueda 22.E): a capacitor and a
/// current source don't conduct; resistors, inductors, voltage sources,
/// switches and junctions do; a subcircuit's inner node counts too.
#[test]
fn floating_nodes_are_those_no_dc_path_reaches() {
    let f = flat_of(
        "t\n\
         v1 a 0 1\n\
         r1 a b 1k\n\
         c1 b c 1n\n\
         i1 d 0 1m\n\
         c2 d 0 1n\n\
         l1 c e 1u\n\
         d1 f 0 dm\n\
         .model dm d\n\
         x1 g sub\n\
         .subckt sub p\n\
         c3 p q 1n\n\
         r3 q 0 1k\n\
         .ends\n",
    );
    let names: Vec<&str> = f.floating().iter().map(|n| f.nodes[*n].as_str()).collect();
    assert_eq!(names, ["c", "d", "e", "g"]);
}
