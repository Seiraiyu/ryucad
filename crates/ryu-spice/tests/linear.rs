//! The engine on linear circuits against their closed forms (ryueda
//! 12.B): operating points, DC sweeps, AC and transients, the refusals
//! and the caps. Each check states its tolerance and why.

use ryu_spice::Error;
use ryu_spice::analysis::{Analysis, Waveforms};
use ryu_spice::circuit::{Flat, FlatElement, FlatKind, Node, SourceValues};
use ryu_spice::core::{Options, Work};
use ryu_spice::sim::Simulator;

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
