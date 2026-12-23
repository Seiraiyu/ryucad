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

/// What an early stop's tests ask (ryueda 22.E): stop once `v(out)`
/// passes `level`, recording every point asked about and its `since`.
struct Past {
    level: f64,
    asked: Vec<(f64, f64)>,
    /// Each asked point's `ahead`.
    ahead: Vec<Option<f64>>,
}

impl ryu_spice::analysis::Until for Past {
    fn stop(&mut self, at: &ryu_spice::analysis::Partial) -> bool {
        self.asked.push((at.time, at.since));
        self.ahead.push(at.ahead);
        let v = at.column("V(OUT)").expect("v(out) so far");
        assert_eq!(v.len(), at.x.len());
        assert_eq!(at.x.last(), Some(&at.time));
        v.last().is_some_and(|v| *v > self.level)
    }
}

fn simulator(text: &str) -> Simulator {
    let no_files = |_: &str, _: Option<&str>| None;
    let c = parse(
        text.as_bytes(),
        &ParseOptions {
            title: true,
            include: &no_files,
        },
    )
    .unwrap();
    Simulator::new(
        flatten(&c, &Overrides::default()).unwrap(),
        Options::default(),
    )
}

const RC_STEP: &str = "rc\nV1 in 0 PULSE(0 1 1u 1n 1n 1 2)\nR1 in out 1k\nC1 out 0 1n\n";

fn spec(step: f64, stop: f64) -> TranSpec {
    TranSpec {
        step,
        stop,
        start: 0.0,
        max_step: None,
        uic: false,
    }
}

/// A transient asked at each print point stops at the first one whose
/// answer says so: its waveforms end there, and it is the same points
/// as the whole run's up to there. `since` is the pulse's last corner, its rise's end at 1.001 µs.
#[test]
fn a_transient_stops_where_its_rule_says() {
    let s = simulator(RC_STEP);
    let mut past = Past {
        level: 0.99,
        asked: Vec::new(),
        ahead: Vec::new(),
    };
    let (w, stopped) = s
        .tran_until(&spec(0.5e-6, 100e-6), &Work::default(), &mut past)
        .unwrap();
    let at = stopped.expect("it stops");
    // 0.99 of the step is 4.6 time constants after the corner at 1 µs.
    assert!(at > 5.6e-6 && at < 7e-6, "{at:e}");
    assert_eq!(w.x.last(), Some(&at));
    let whole = s.run(&tran(0.5e-6, 100e-6), &Work::default()).unwrap();
    assert_eq!(&whole.x[..w.x.len()], &w.x[..]);
    assert_eq!(&get(&whole, "v(out)")[..w.x.len()], get(&w, "v(out)"));
    // Asked once a print point, at the first point past it, in order.
    for pair in past.asked.windows(2) {
        assert!(pair[0].0 < pair[1].0);
        assert!((pair[1].0 / 0.5e-6).floor() > (pair[0].0 / 0.5e-6).floor());
    }
    let (last, since) = *past.asked.last().unwrap();
    assert_eq!(last, at);
    assert!((since - 1.001e-6).abs() < 1e-15, "{since:e}");
    // Before the pulse its delay is ahead; past its corners nothing is
    // (its fall is at 1 s, past the stop).
    assert!(past.asked[0].0 < 1e-6);
    assert_eq!(past.ahead[0], Some(1e-6));
    assert_eq!(past.ahead.last(), Some(&None));
}

/// A rule that never says stop runs to the stop, and answers what
/// `run` answers.
#[test]
fn a_rule_that_never_stops_runs_it_all() {
    let s = simulator(RC_STEP);
    let mut never = Past {
        level: f64::INFINITY,
        asked: Vec::new(),
        ahead: Vec::new(),
    };
    let (w, stopped) = s
        .tran_until(&spec(0.5e-6, 20e-6), &Work::default(), &mut never)
        .unwrap();
    assert_eq!(stopped, None);
    assert_eq!(w, s.run(&tran(0.5e-6, 20e-6), &Work::default()).unwrap());
    assert_eq!(never.asked.len(), 39, "every print point but the stop's");
}
