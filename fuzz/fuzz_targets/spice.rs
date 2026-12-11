//! SPICE text from bytes (ryueda 12.A and 12.B): the deck reader never
//! panics, reads the same bytes the same way twice, and every line it
//! reports is one of the input's. And the engine: the bytes read as a
//! netlist with no includes, flattened, then an operating point and the
//! text's own analyses run under small caps, never panic, and give the
//! same answers twice and on rayon pools of one thread and eight.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_spice::analysis::{Analysis, Waveforms};
use ryu_spice::core::{Limits, Work};
use ryu_spice::netlist::{ParseOptions, parse};
use ryu_spice::sim::Simulator;
use std::sync::OnceLock;

/// Small enough that every input runs in milliseconds.
const LIMITS: Limits = Limits {
    time_points: 2_000,
    freq_points: 200,
    sweep_points: 200,
    elements: 200,
};

/// Pools of one thread and of eight, built once.
fn pools() -> &'static (rayon::ThreadPool, rayon::ThreadPool) {
    static POOLS: OnceLock<(rayon::ThreadPool, rayon::ThreadPool)> = OnceLock::new();
    POOLS.get_or_init(|| {
        let pool = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
        };
        (pool(1), pool(8))
    })
}

/// Every bit of a run, or its refusal as text (a refusal may hold a
/// `NaN`, which `==` wouldn't match with itself).
fn answer(r: Result<Waveforms, ryu_spice::Error>) -> Result<Vec<u8>, String> {
    let w = r.map_err(|e| format!("{e:?}"))?;
    let mut out = Vec::new();
    out.extend(w.analysis.as_bytes());
    out.extend(w.scale.as_bytes());
    out.extend(w.x.iter().flat_map(|v| v.to_bits().to_le_bytes()));
    for (name, v) in &w.real {
        out.extend(name.as_bytes());
        out.extend(v.iter().flat_map(|v| v.to_bits().to_le_bytes()));
    }
    for (name, v) in &w.complex {
        out.extend(name.as_bytes());
        for c in v {
            out.extend(c.re.to_bits().to_le_bytes());
            out.extend(c.im.to_bits().to_le_bytes());
        }
    }
    out.extend(format!("{:?}", w.log).as_bytes());
    Ok(out)
}

/// The bytes read and flattened, then an operating point and every
/// analysis they hold: each answer, or the refusal that stopped them.
fn engine(data: &[u8]) -> Result<Vec<Result<Vec<u8>, String>>, String> {
    let c = parse(
        data,
        &ParseOptions {
            title: true,
            include: &|_, _| None,
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    let sim = Simulator::from_circuit_capped(&c, &LIMITS).map_err(|e| format!("{e:?}"))?;
    let work = Work {
        limits: LIMITS,
        cancel: None,
    };
    let mut out = vec![answer(sim.run(&Analysis::Op, &work))];
    for (a, _) in &c.analyses {
        out.push(answer(sim.run(a, &work)));
    }
    Ok(out)
}

fuzz_target!(|data: &[u8]| {
    let a = ryu_spice::deck::read(data);
    assert_eq!(a, ryu_spice::deck::read(data));
    let physical = data.split(|b| *b == b'\n').count();
    for l in ryu_spice::deck::lines(data) {
        assert!(l.number >= 1 && l.number <= physical);
    }
    for p in &a.problems {
        assert!(p.line >= 1 && p.line <= physical);
    }
    for s in &a.subckts {
        assert!(s.line >= 1 && s.line <= physical);
    }
    for m in &a.models {
        assert!(m.line >= 1 && m.line <= physical);
    }
    for i in &a.includes {
        assert!(i.line >= 1 && i.line <= physical);
    }
    if let Some(e) = a.encrypted {
        assert!(e >= 1 && e <= physical);
    }

    let (one, eight) = pools();
    let first = one.install(|| engine(data));
    assert_eq!(first, one.install(|| engine(data)));
    assert_eq!(first, eight.install(|| engine(data)));
});
