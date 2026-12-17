//! Bit-exact waveforms on every platform and CPU level (ryueda 12.B):
//! `tests/golden/ryu-spice.txt` holds, per circuit, a hash of every bit
//! `run_netlist` answers: each analysis's scale and every vector's name
//! and values. Each circuit is run on a rayon pool of one thread and of
//! eight, which must agree before it is hashed. After a deliberate
//! change, regenerate with `UPDATE_GOLDEN=1 cargo test -p ryu-spice
//! --test determinism` and review the diff like any other change.

use ryu_spice::analysis::Waveforms;
use ryu_spice::core::Work;
use ryu_spice::sim::run_netlist;
use std::collections::BTreeMap;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Sections of FNV-1a hashes, checked against a file or written to it
/// (`ryu-board`'s `testing::Golden`, kept here: `ryu-spice` depends on
/// no board crate).
struct Golden {
    path: &'static str,
    sections: BTreeMap<String, u64>,
}

impl Golden {
    /// A section's hash of `bytes`, appended.
    fn bytes(&mut self, section: &str, bytes: &[u8]) {
        let h = self
            .sections
            .entry(section.to_owned())
            .or_insert(FNV_OFFSET);
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(FNV_PRIME);
        }
    }

    /// Checks every section against the file, or rewrites it when
    /// `UPDATE_GOLDEN=1`. Panics naming the sections that differ.
    fn finish(self) {
        let actual: String = self
            .sections
            .iter()
            .map(|(n, h)| format!("{n} {h:016x}\n"))
            .collect();
        if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
            std::fs::write(self.path, &actual).expect("write golden file");
            return;
        }
        let expected = std::fs::read_to_string(self.path)
            .unwrap_or_else(|_| panic!("missing {}; run with UPDATE_GOLDEN=1", self.path));
        if expected != actual {
            let exp: BTreeMap<_, _> = expected.lines().filter_map(|l| l.split_once(' ')).collect();
            let act: BTreeMap<_, _> = actual.lines().filter_map(|l| l.split_once(' ')).collect();
            let bad: Vec<_> = exp
                .keys()
                .chain(act.keys())
                .filter(|k| exp.get(*k) != act.get(*k))
                .collect();
            panic!("golden mismatch in {bad:?}\nexpected:\n{expected}actual:\n{actual}");
        }
    }
}

/// Every bit of a run's waveforms: each analysis's name and scale, the
/// scale's values, and each vector's name and values (complex ones real
/// part then imaginary), as bytes. Bits, not `==`, so a `NaN` (an
/// unknown a sweep's point hasn't) compares equal to itself.
fn bits(runs: &[Waveforms]) -> Vec<u8> {
    let mut out = Vec::new();
    for w in runs {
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
    }
    out
}

/// A MOSFET pair's model cards at a level: the same threshold and
/// transconductance, and each level's own parameters.
fn mos_models(level: u32) -> String {
    let extra = match level {
        1 => "lambda=0.02",
        2 => "tox=20n nsub=1e16 uexp=0.1 ucrit=1e4 xj=0.3u ld=0.1u",
        _ => "tox=20n nsub=1e16 theta=0.05 eta=0.1 kappa=0.3 xj=0.2u ld=0.1u",
    };
    format!(
        ".model nm nmos level={level} vto=0.7 kp=100u cgso=0.2n cgdo=0.2n {extra}\n\
         .model pm pmos level={level} vto=-0.8 kp=40u cgso=0.2n cgdo=0.2n {extra}\n"
    )
}

/// Each circuit of the golden, by section name: every device the engine
/// has, through every analysis.
fn circuits() -> Vec<(String, String)> {
    let rc = "rc\nV1 in 0 PULSE(0 1 0 1u 1u 1 2)\nR1 in out 1k\nC1 out 0 1u\n.tran 10u 5m\n";
    let mut out = vec![
        ("rc_trap".into(), rc.into()),
        ("rc_gear".into(), format!("{rc}.options method=gear\n")),
        (
            "rlc".into(),
            "rlc\nV1 in 0 PULSE(0 1 0 1n 1n 1 2)\nR1 in a 10\nL1 a b 1m\nC1 b 0 1u\n\
             .tran 5u 2m\n"
                .into(),
        ),
        (
            "rectifier".into(),
            "rectifier\nV1 in 0 SIN(0 5 1k)\nD1 in out dm\nR1 out 0 1k\nC1 out 0 1u\n\
             .model dm d is=1e-14 n=1.05 rs=0.5 cjo=2p tt=5n\n.tran 10u 3m\n"
                .into(),
        ),
        (
            "bjt_ac".into(),
            "ce\nVCC vcc 0 10\nVB b 0 DC 0.62 AC 1\nRC vcc c 2k\nQ1 c b 0 qm\n\
             .model qm npn is=1e-15 bf=100 vaf=50 rb=50 cje=1p cjc=0.5p tf=0.1n\n\
             .op\n.ac dec 10 1k 1g\n"
                .into(),
        ),
    ];
    for level in 1..=3 {
        out.push((
            format!("inverter_level{level}"),
            format!(
                "inverter\nVDD vdd 0 5\nVIN in 0 PULSE(0 5 1n 1n 1n 10n 20n)\n\
                 MN out in 0 0 nm l=1u w=2u\nMP out in vdd vdd pm l=1u w=4u\nCL out 0 50f\n{}\
                 .tran 0.1n 40n\n",
                mos_models(level)
            ),
        ));
    }
    out.extend([
        (
            "transformer".into(),
            "transformer\nV1 in 0 SIN(0 1 1k)\nRs in p 1\nL1 p 0 1m\nL2 s 0 4m\n\
             K1 L1 L2 0.999\nRL s 0 10k\n.tran 10u 2m\n"
                .into(),
        ),
        (
            "line".into(),
            "line\nV1 in 0 PULSE(0 1 1n 0.1n 0.1n 5n 100n)\nRs in a 50\n\
             T1 a 0 b 0 z0=50 td=2n\nRL b 0 150\n.tran 0.1n 20n\n"
                .into(),
        ),
        (
            "bsource".into(),
            "behavioural\nV1 a 0 SIN(0 2 1k)\nB1 out 0 v=V(a)^2+0.5*abs(V(a))\nR1 out 0 1k\n\
             B2 0 o2 i=1e-3*tanh(V(a))\nR2 o2 0 1k\nC2 o2 0 100n\n.tran 10u 2m\n"
                .into(),
        ),
        (
            "switch".into(),
            "switch\nVc ctl 0 PWL(0 0 1m 2 2m 0)\nVdd vdd 0 1\nR1 vdd out 1k\n\
             S1 out 0 ctl 0 sm\n.model sm sw vt=1 vh=0.5 ron=10 roff=1meg\n.tran 10u 2m\n"
                .into(),
        ),
        (
            "param_sweep".into(),
            "sweep\n.param rv=1k rs=0\nV1 in 0 1\nR1 in out 1k\nR2 out 0 {rv}\n\
             V2 a 0 1\nR3 a k 1k\nD1 k 0 dm\n.model dm d is=1e-14 rs={rs}\n\
             .dc param rv 1k 3k 100\n.dc V2 0 2 0.5 param rs 0 20 10\n"
                .into(),
        ),
    ]);
    out
}

#[test]
fn waveforms_are_bit_exact() {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let (one, eight) = (pool(1), pool(8));
    let mut golden = Golden {
        path: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/ryu-spice.txt"),
        sections: BTreeMap::new(),
    };
    for (name, text) in circuits() {
        let run = || {
            run_netlist(text.as_bytes(), &|_, _| None, &Work::default())
                .unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        let a = bits(&one.install(run));
        let b = bits(&eight.install(run));
        assert!(a == b, "{name} differs on one thread and eight");
        golden.bytes(&name, &a);
    }
    golden.finish();
}
