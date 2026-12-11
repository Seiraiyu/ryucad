//! Netlists run from text (ryueda 12.B): `run_netlist` runs every
//! analysis a text holds, `Simulator::from_circuit` reads its
//! `.options`, and a DC sweep of a `.param` flattens the circuit again
//! at each point. Each check states its tolerance and why.

use ryu_spice::Error;
use ryu_spice::analysis::{Analysis, DcSweep, Waveforms};
use ryu_spice::core::{Limits, Method, Options, Work};
use ryu_spice::flatten::{Overrides, flatten};
use ryu_spice::netlist::{Circuit, ParseOptions, parse};
use ryu_spice::sim::{Simulator, run_netlist};

fn circuit(text: &str) -> Circuit {
    parse(
        text.as_bytes(),
        &ParseOptions {
            title: true,
            include: &|_, _| None,
        },
    )
    .unwrap()
}

/// An option the engine doesn't know is a warning; one it knows with a
/// value it can't take is a refusal naming it. The simulator keeps the
/// circuit it was made from.
#[test]
fn options_are_read_or_warned_of() {
    let c = circuit("o\nR1 a 0 1k\nV1 a 0 1\n.options noacct itl1=20 gmin=1e-10 maxord=1\n.op\n");
    let sim = Simulator::from_circuit(&c).unwrap();
    assert_eq!(
        (sim.options().itl1, sim.options().gmin, sim.options().maxord),
        (20, 1e-10, 1)
    );
    assert!(
        sim.flat()
            .warnings
            .iter()
            .any(|w| w.to_string() == "line 0: .options noacct isn't supported")
    );
    assert_eq!(sim.circuit(), Some(&c));
    for bad in [
        "reltol=2",
        "itl4=0.5",
        "itl1=1001",
        "maxord=3",
        "method=euler",
        "abstol=-1",
    ] {
        let c = circuit(&format!("o\nR1 a 0 1k\nV1 a 0 1\n.options {bad}\n.op\n"));
        let e = Simulator::from_circuit(&c).unwrap_err();
        assert_eq!(e.code(), "sim_value_invalid", "{bad}");
    }
}

/// Every analysis of `text`, with no files to include.
fn run(text: &str) -> Result<Vec<Waveforms>, Error> {
    run_netlist(text.as_bytes(), &|_, _| None, &Work::default())
}

fn real<'a>(w: &'a Waveforms, name: &str) -> &'a [f64] {
    w.real(name).unwrap_or_else(|| panic!("no {name}"))
}

/// Every analysis runs, in the order written.
#[test]
fn every_analysis_of_a_netlist_runs_in_order() {
    let w =
        run("two\nV1 in 0 DC 1 AC 1\nR1 in out 1k\nC1 out 0 1u\n.ac dec 2 10 1k\n.op\n").unwrap();
    let kinds: Vec<&str> = w.iter().map(|w| w.analysis).collect();
    assert_eq!(kinds, ["ac", "op"]);
    assert_eq!(real(&w[1], "v(out)"), [1.0]);
}

#[test]
fn a_netlist_without_an_analysis_is_refused_at_its_first_line() {
    assert_eq!(
        run("none\nR1 a 0 1k\n").unwrap_err(),
        Error::Parse {
            line: 1,
            message: "no analysis".into(),
            file: None
        }
    );
}

/// `run_netlist` flattens within its work's element cap, before any
/// device is built.
#[test]
fn a_netlist_is_flattened_within_its_element_cap() {
    let work = Work {
        limits: Limits {
            elements: 2,
            ..Limits::default()
        },
        cancel: None,
    };
    let text = b"three\nV1 a 0 1\nR1 a 0 1\nR2 a 0 1\n.op\n";
    assert_eq!(
        run_netlist(text, &|_, _| None, &work).unwrap_err(),
        Error::CapExceeded {
            cap: "elements",
            limit: 2
        }
    );
}

/// An RC charging through a pulse, its step bounded only by the
/// truncation error (a maximum step of the whole run): a tighter
/// `reltol` makes the error's bound tighter, so the transient takes more
/// than twice the steps.
#[test]
fn a_tighter_reltol_takes_more_steps() {
    let net = |opts: &str| {
        format!(
            "rc\nV1 in 0 PULSE(0 1 0 1u 1u 1 2)\nR1 in out 1k\nC1 out 0 1u\n{opts}.tran 1m 5m 0 1m\n"
        )
    };
    let loose = run(&net("")).unwrap();
    let tight = run(&net(".options reltol=1e-6\n")).unwrap();
    let (a, b) = (loose[0].log.accepted, tight[0].log.accepted);
    assert!(b > 2 * a, "{a} {b}");
}

/// `method=gear` selects Gear's formulas, and the RC's step still
/// follows `1 − e^{−t/τ}` within 1e-2 (the default reltol's error, on
/// a few hundred steps).
#[test]
fn method_gear_integrates_by_gears_formulas() {
    let text = "rc\nV1 in 0 PULSE(0 1 0 1n 1n 1 2)\nR1 in out 1k\nC1 out 0 1u\n\
                .options method=gear\n.tran 10u 5m\n";
    let c = circuit(text);
    let sim = Simulator::from_circuit(&c).unwrap();
    assert_eq!(sim.options().method, Method::Gear);
    let w = &run(text).unwrap()[0];
    let gear = real(w, "v(out)");
    for (t, v) in w.x.iter().zip(gear) {
        let want = 1.0 - ryu_math::exp(-t / 1e-3);
        assert!((v - want).abs() < 1e-2, "{t}: {v} {want}");
    }
    let trap = run(&text.replace(".options method=gear\n", "")).unwrap();
    assert_ne!(real(&trap[0], "v(out)"), gear);
}

/// `.temp 50` warms a diode: at the same forward voltage its current is
/// larger than at 27 °C (the saturation current grows faster than
/// `n·vt`).
#[test]
fn temp_warms_a_diode() {
    let net = |t: &str| format!("d\nV1 a 0 0.6\nD1 a 0 dm\n.model dm d is=1e-14\n{t}.op\n");
    let cold = run(&net("")).unwrap();
    let warm = run(&net(".temp 50\n")).unwrap();
    let (ic, iw) = (-real(&cold[0], "i(v1)")[0], -real(&warm[0], "i(v1)")[0]);
    assert!(iw > 2.0 * ic && ic > 0.0, "{ic} {iw}");
}

/// A divider's lower resistor swept as a parameter: `v(out) =
/// rv/(1k + rv)` at every point, to rounding (1e-12 relative; each point
/// is one linear solve).
#[test]
fn a_parameter_sweep_flattens_the_circuit_at_each_point() {
    let w = run(
        "divider\n.param rv=1k\nV1 in 0 1\nR1 in out 1k\nR2 out 0 {rv}\n\
         .dc param rv 1k 3k 500\n",
    )
    .unwrap();
    assert_eq!(w.len(), 1);
    let w = &w[0];
    assert_eq!((w.analysis, w.scale.as_str()), ("dc", "rv"));
    assert_eq!(w.x, [1e3, 1.5e3, 2e3, 2.5e3, 3e3]);
    for (rv, v) in w.x.iter().zip(real(w, "v(out)")) {
        let want = rv / (1e3 + rv);
        assert!((v - want).abs() <= 1e-12 * want, "{rv}: {v} {want}");
    }
}

/// A parameter inside a sweep of a source, and the other way round:
/// `v(out) = v1·rv/(1k + rv)` at every pair, to rounding (1e-12).
#[test]
fn a_parameter_and_a_source_sweep_nest_either_way() {
    let net = |dc: &str| {
        format!("nest\n.param rv=1k\nV1 in 0 1\nR1 in out 1k\nR2 out 0 {{rv}}\n.dc {dc}\n")
    };
    let inner_source = run(&net("V1 1 2 1 param rv 1k 2k 1k")).unwrap();
    let inner_param = run(&net("param rv 1k 2k 1k V1 1 2 1")).unwrap();
    let (a, b) = (&inner_source[0], &inner_param[0]);
    assert_eq!((a.scale.as_str(), b.scale.as_str()), ("v1", "rv"));
    assert_eq!(a.x, [1.0, 2.0, 1.0, 2.0]);
    assert_eq!(b.x, [1e3, 2e3, 1e3, 2e3]);
    let pairs_a = [(1.0, 1e3), (2.0, 1e3), (1.0, 2e3), (2.0, 2e3)];
    let pairs_b = [(1.0, 1e3), (1.0, 2e3), (2.0, 1e3), (2.0, 2e3)];
    for (w, pairs) in [(a, pairs_a), (b, pairs_b)] {
        for (&(v1, rv), v) in pairs.iter().zip(real(w, "v(out)")) {
            let want = v1 * rv / (1e3 + rv);
            assert!((v - want).abs() <= 1e-12 * want, "{v1} {rv}: {v}");
        }
    }
}

/// A diode's series resistance swept from 0, where the diode has no
/// internal node, to 100 Ω, where it has: every point solves, and the
/// internal node's vector is `NaN` where the point hasn't it.
#[test]
fn a_parameter_that_adds_an_unknown_reads_nan_where_it_is_absent() {
    let w = run(
        "rs\n.param r=0\nV1 a 0 1\nR1 a k 1k\nD1 k 0 dm\n.model dm d is=1e-14 rs={r}\n\
         .dc param r 0 100 100\n",
    )
    .unwrap();
    let w = &w[0];
    let internal = w
        .real
        .iter()
        .find(|(n, _)| n.starts_with("v(d1"))
        .map(|(_, v)| v.clone())
        .expect("an internal node");
    assert!(internal[0].is_nan() && internal[1].is_finite());
    let k = real(w, "v(k)");
    // The series resistance carries the current, so the terminal rises.
    assert!(k[1] > k[0] && k[0] > 0.5, "{k:?}");
}

/// A simulator made from a flat circuit has no text to flatten again.
#[test]
fn a_parameter_sweep_needs_the_circuits_text() {
    let c = circuit("divider\n.param rv=1k\nV1 in 0 1\nR1 in out 1k\nR2 out 0 {rv}\n");
    let sim = Simulator::new(
        flatten(&c, &Overrides::default()).unwrap(),
        Options::default(),
    );
    let sweep = Analysis::Dc(DcSweep {
        what: "rv".into(),
        param: true,
        start: 1e3,
        stop: 2e3,
        step: 1e3,
        outer: None,
    });
    let e = sim.run(&sweep, &Work::default()).unwrap_err();
    assert_eq!(e.code(), "sim_model_unsupported");
    assert!(
        Simulator::from_circuit(&c)
            .unwrap()
            .run(&sweep, &Work::default())
            .is_ok()
    );
}

/// A parameter the text doesn't define is refused as `flatten` refuses
/// an override of one.
#[test]
fn a_sweep_of_an_undefined_parameter_is_undefined() {
    let e = run("x\nV1 in 0 1\nR1 in 0 1k\n.dc param nope 1 2 1\n").unwrap_err();
    assert_eq!(
        e,
        Error::Undefined {
            line: 0,
            what: "param",
            name: "nope".into(),
            file: None
        }
    );
}
