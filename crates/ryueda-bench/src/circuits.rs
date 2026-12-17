//! The circuits compared with ngspice beside the corpus's testbenches:
//! each of ryu-spice's device families and analyses that ngspice reads
//! the same way, most of them `tests/golden/ryu-spice.txt`'s own, one
//! analysis each (so each ngspice run is one plot), with the vectors
//! compared.
//!
//! Every device and analysis compares within `compare`'s tolerances
//! except one, which is run and printed but not held (`Expect::Differs`):
//! MOSFET level 3 under ngspice's own `mos3`. ryu-spice follows SPICE3f5
//! there, which ngspice keeps as `.options badmos3`, so level 3 is held
//! against ngspice with that option (ryu-spice reads the line too, and
//! warns of an option it doesn't know). Not compared: `.dc param` (ngspice
//! sweeps a parameter only from a `.control` block's `alterparam`), and
//! the lossless line's incident corner beyond one printing step
//! (ryu-spice smooths a port's corner over one step and adds no delayed
//! breakpoints, as `docs/claude/ryueda-sim.md` says), which its window
//! allows.

use crate::compare::{self, Worst};
use crate::raw::Plot;
use ryu_spice::analysis::Waveforms;
use ryu_spice::core::Work;

/// Whether a circuit's comparison is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// Every vector within the analysis's tolerance.
    Same,
    /// Run and printed only, for the reason given.
    Differs(&'static str),
}

/// A circuit: its text (one analysis), the vectors compared, and, for a
/// transient, the window an edge may move in (seconds).
#[derive(Clone, Debug)]
pub struct Circuit {
    pub name: &'static str,
    pub text: String,
    pub vectors: &'static [&'static str],
    pub window: f64,
    pub expect: Expect,
}

fn circuit(name: &'static str, text: &str, vectors: &'static [&'static str]) -> Circuit {
    Circuit {
        name,
        text: format!("{text}.end\n"),
        vectors,
        window: 0.0,
        expect: Expect::Same,
    }
}

/// A transient, its window `window` seconds.
fn tran(name: &'static str, text: &str, vectors: &'static [&'static str], window: f64) -> Circuit {
    Circuit {
        window,
        ..circuit(name, text, vectors)
    }
}

/// `tests/golden/ryu-spice.txt`'s MOSFET models at `level`.
fn mos_models(level: u32) -> String {
    let extra = match level {
        1 => "",
        2 => "tox=20n nsub=1e16 uo=600 ucrit=1e4 uexp=0.1",
        _ => "tox=20n nsub=1e16 uo=600 theta=0.05 eta=0.1 kappa=0.3 vmax=1e5",
    };
    format!(
        ".model nm nmos level={level} vto=0.7 kp=100u cgso=0.2n cgdo=0.2n {extra}\n\
         .model pm pmos level={level} vto=-0.8 kp=40u cgso=0.2n cgdo=0.2n {extra}\n"
    )
}

/// The CMOS inverter at `level`, with `options` before its analysis.
fn inverter(level: u32, options: &str) -> String {
    format!(
        "inverter\nVDD vdd 0 5\nVIN in 0 PULSE(0 5 1n 1n 1n 10n 20n)\n\
         MN out in 0 0 nm l=1u w=2u\nMP out in vdd vdd pm l=1u w=4u\nCL out 0 50f\n{}{options}\
         .tran 0.1n 40n 0 0.01n\n",
        mos_models(level)
    )
}

/// Every circuit, in the order the report prints them.
pub fn all() -> Vec<Circuit> {
    let rc = "rc\nV1 in 0 PULSE(0 1 0 1u 1u 1 2)\nR1 in out 1k\nC1 out 0 1u\n";
    let ce = "ce\nVCC vcc 0 10\nVB b 0 DC 0.62 AC 1\nRC vcc c 2k\nQ1 c b 0 qm\n\
              .model qm npn is=1e-15 bf=100 vaf=50 rb=50 cje=1p cjc=0.5p tf=0.1n\n";
    vec![
        // Linear and controlled sources at an operating point.
        circuit(
            "controlled_op",
            "controlled\nV1 in 0 10\nR1 in a 1k\nR2 a 0 2k\nI1 0 a 1m\n\
             E1 b 0 a 0 2\nR3 b c 500\nG1 c 0 a 0 1m\nR4 c 0 1k\n\
             F1 0 d V1 0.5\nR5 d 0 1k\nH1 e 0 V1 100\nR6 e 0 1k\n.op\n",
            &["v(a)", "v(b)", "v(c)", "v(d)", "v(e)", "i(v1)"],
        ),
        // A diode's curve through its series resistance.
        circuit(
            "diode_dc",
            "diode\nV1 in 0 0\nR1 in k 100\nD1 k 0 dm\n\
             .model dm d is=1e-14 n=1.05 rs=0.5 cjo=2p\n.dc V1 -1 2 0.05\n",
            &["v(k)", "i(v1)"],
        ),
        tran(
            "rc_trap",
            &format!("{rc}.tran 10u 5m\n"),
            &["v(out)", "i(v1)"],
            5e-6,
        ),
        tran(
            "rc_gear",
            &format!("{rc}.options method=gear\n.tran 10u 5m\n"),
            &["v(out)", "i(v1)"],
            5e-6,
        ),
        tran(
            "rlc_ring",
            "rlc\nV1 in 0 PULSE(0 1 0 1n 1n 1 2)\nR1 in a 10\nL1 a b 1m\nC1 b 0 1u\n.tran 5u 2m\n",
            &["v(b)", "i(v1)"],
            2e-6,
        ),
        circuit(
            "rlc_ac",
            "rlc ac\nV1 in 0 DC 0 AC 1\nR1 in a 10\nL1 a b 1m\nC1 b 0 1u\n.ac dec 50 100 100k\n",
            &["v(b)", "i(v1)"],
        ),
        tran(
            "rectifier",
            "rectifier\nV1 in 0 SIN(0 5 1k)\nD1 in out dm\nR1 out 0 1k\nC1 out 0 1u\n\
             .model dm d is=1e-14 n=1.05 rs=0.5 cjo=2p tt=5n\n.tran 10u 3m 0 1u\n",
            &["v(out)", "i(v1)"],
            3e-6,
        ),
        circuit("ce_op", &format!("{ce}.op\n"), &["v(c)", "i(vcc)", "i(vb)"]),
        circuit("ce_ac", &format!("{ce}.ac dec 10 1k 1g\n"), &["v(c)"]),
        tran(
            "inverter_level1",
            &inverter(1, ""),
            &["v(out)", "i(vdd)"],
            4e-11,
        ),
        tran(
            "inverter_level2",
            &inverter(2, ""),
            &["v(out)", "i(vdd)"],
            4e-11,
        ),
        tran(
            "inverter_level3",
            &inverter(3, ".options badmos3\n"),
            &["v(out)", "i(vdd)"],
            4e-11,
        ),
        Circuit {
            expect: Expect::Differs(
                "ngspice's mos3 removes SPICE3f5's kappa discontinuity; ryu-spice keeps SPICE3f5's (badmos3)",
            ),
            ..tran(
                "inverter_level3_mos3",
                &inverter(3, ""),
                &["v(out)", "i(vdd)"],
                4e-11,
            )
        },
        tran(
            "transformer",
            "transformer\nV1 in 0 SIN(0 1 1k)\nRs in p 1\nL1 p 0 1m\nL2 s 0 4m\n\
             K1 L1 L2 0.999\nRL s 0 10k\n.tran 10u 2m\n",
            &["v(s)", "i(v1)"],
            2e-6,
        ),
        // One printing step: ryu-spice smooths a port's corner over one.
        tran(
            "line",
            "line\nV1 in 0 PULSE(0 1 1n 0.1n 0.1n 5n 100n)\nRs in a 50\n\
             T1 a 0 b 0 z0=50 td=2n\nRL b 0 150\n.tran 0.1n 20n\n",
            &["v(a)", "v(b)"],
            1e-10,
        ),
        tran(
            "behavioural",
            "behavioural\nV1 a 0 SIN(0 2 1k)\nB1 out 0 v=V(a)^2+0.5*abs(V(a))\nR1 out 0 1k\n\
             B2 0 o2 i=1e-3*tanh(V(a))\nR2 o2 0 1k\nC2 o2 0 100n\n.tran 10u 2m\n",
            &["v(out)", "v(o2)"],
            2e-6,
        ),
        tran(
            "switch",
            "switch\nVc ctl 0 PWL(0 0 1m 2 2m 0)\nVdd vdd 0 1\nR1 vdd out 1k\n\
             S1 out 0 ctl 0 sm\n.model sm sw vt=1 vh=0.5 ron=10 roff=1meg\n.tran 10u 2m\n",
            &["v(out)"],
            2e-6,
        ),
    ]
}

/// The one analysis of `text`, run by ryu-spice with no includes.
pub fn ours(text: &str) -> Result<Waveforms, ryu_spice::Error> {
    let mut runs = ryu_spice::sim::run_netlist(text.as_bytes(), &|_, _| None, &Work::default())?;
    assert_eq!(runs.len(), 1, "one analysis a circuit");
    Ok(runs.remove(0))
}

/// Each of `vectors` of our run `w` against ngspice's `plot`, by the
/// analysis's rule (`compare`), `window` seconds for a transient.
pub fn against(
    vectors: &[&str],
    w: &Waveforms,
    plot: &Plot,
    window: f64,
) -> Result<Vec<Worst>, String> {
    let mut out = Vec::new();
    for v in vectors {
        match w.analysis {
            "ac" => {
                let c = w.complex(v).ok_or(format!("ours has no {v}"))?;
                let c: Vec<[f64; 2]> = c.iter().map(|z| [z.re, z.im]).collect();
                out.extend(compare::ac(v, &w.x, &c, plot)?);
            }
            kind => {
                let r = w.real(v).ok_or(format!("ours has no {v}"))?;
                out.push(match kind {
                    "tran" => compare::tran(v, &w.x, r, plot, window)?,
                    "op" => compare::points(v, &[], r, plot)?,
                    _ => compare::points(v, &w.x, r, plot)?,
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every circuit runs in ryu-spice, and has every vector it is
    /// compared by: so ngspice's side is all a devcontainer can fail.
    #[test]
    fn every_circuit_runs_here_with_its_vectors() {
        let all = all();
        assert_eq!(all.len(), 17);
        for c in &all {
            let w = ours(&c.text).unwrap_or_else(|e| panic!("{}: {e}", c.name));
            for v in c.vectors {
                let n = if w.analysis == "ac" {
                    w.complex(v).map(<[_]>::len)
                } else {
                    w.real(v).map(<[_]>::len)
                };
                assert!(n.is_some_and(|n| n > 0), "{}: no {v}", c.name);
            }
            assert_eq!(c.window > 0.0, w.analysis == "tran", "{}", c.name);
        }
    }

    /// A run compared with itself, as ngspice's plot, passes with
    /// nothing to spare.
    #[test]
    fn a_run_against_itself_is_exact() {
        for c in all() {
            let w = ours(&c.text).unwrap();
            let mut vectors = vec![(w.scale.clone(), String::new())];
            let mut values = vec![w.x.iter().map(|x| [*x, 0.0]).collect::<Vec<_>>()];
            for (n, v) in &w.real {
                vectors.push((n.clone(), String::new()));
                values.push(v.iter().map(|x| [*x, 0.0]).collect());
            }
            for (n, v) in &w.complex {
                vectors.push((n.clone(), String::new()));
                values.push(v.iter().map(|z| [z.re, z.im]).collect());
            }
            if w.analysis == "op" {
                vectors.remove(0);
                values.remove(0);
            }
            let plot = Plot {
                name: c.name.into(),
                complex: !w.complex.is_empty(),
                vectors,
                values,
            };
            for worst in against(c.vectors, &w, &plot, c.window).unwrap() {
                assert_eq!(worst.ratio, 0.0, "{}: {worst}", c.name);
            }
        }
    }
}
