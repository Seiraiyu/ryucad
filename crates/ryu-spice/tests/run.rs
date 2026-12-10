//! Netlists run from text (ryueda 12.B): `run_netlist` runs every
//! analysis a text holds, `Simulator::from_circuit` reads its
//! `.options`, and a DC sweep of a `.param` flattens the circuit again
//! at each point. Each check states its tolerance and why.

use ryu_spice::netlist::{Circuit, ParseOptions, parse};
use ryu_spice::sim::Simulator;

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
