//! Netlists run from text (ryueda 12.B): `run_netlist` runs every
//! analysis a text holds, `Simulator::from_circuit` reads its
//! `.options`, and a DC sweep of a `.param` flattens the circuit again
//! at each point. Each check states its tolerance and why.

use ryu_spice::Error;
use ryu_spice::analysis::Waveforms;
use ryu_spice::core::{Limits, Method, Work};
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
            message: "no analysis".into()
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
