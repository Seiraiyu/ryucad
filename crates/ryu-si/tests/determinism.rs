//! Bit-exact networks on every platform and CPU level (ryueda 12.D):
//! `tests/golden/ryu-si.txt` holds, per case, a hash of every bit of its
//! answer: a channel's S-parameters, its TDR and TDT, a Touchstone file's
//! bytes, a check's numbers. Each case runs on a rayon pool of one thread
//! and of eight, which must agree before it is hashed. After a deliberate
//! change, regenerate with `UPDATE_GOLDEN=1 cargo test -p ryu-si --test
//! determinism` and review the diff like any other change.

use ryu_board::impedance::{COPPER_SIGMA, Geometry, Loss};
use ryu_si::channel::{Element, build};
use ryu_si::checks::{causality, passivity};
use ryu_si::mixed::mixed_mode;
use ryu_si::time::{tdr, tdt, uniform};
use ryu_si::touchstone::{Version, write};
use ryu_si::via::Via;
use ryu_si::{C64, Network};
use std::collections::BTreeMap;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Sections of FNV-1a hashes, checked against a file or written to it
/// (as `ryu-spice`'s).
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

fn net_bits(n: &Network) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(n.freqs().iter().flat_map(|v| v.to_bits().to_le_bytes()));
    out.extend(n.z0().iter().flat_map(|v| v.to_bits().to_le_bytes()));
    for m in n.s() {
        for i in 0..n.ports() {
            for j in 0..n.ports() {
                out.extend(m[(i, j)].re.to_bits().to_le_bytes());
                out.extend(m[(i, j)].im.to_bits().to_le_bytes());
            }
        }
    }
    out
}

fn vals(v: &[f64]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_bits().to_le_bytes()).collect()
}

fn micro() -> Geometry {
    Geometry::Microstrip {
        h: 0.2e-3,
        t: 35e-6,
        er: 4.4,
    }
}

fn fr4() -> Loss {
    Loss {
        sigma: COPPER_SIGMA,
        rough_rms: 0.5e-6,
        tan_d: 0.02,
        at_hz: Some(1e9),
    }
}

fn single() -> Vec<Element> {
    let seg = |w: f64, len: f64| Element::Line {
        geometry: micro(),
        w,
        len,
        loss: fr4(),
    };
    vec![
        seg(0.38e-3, 0.02),
        Element::Via(Via {
            drill: 0.3e-3,
            pad: 0.6e-3,
            antipad: 1.0e-3,
            length: 1.0e-3,
            stub: 0.5e-3,
            er: 4.4,
        }),
        seg(0.2e-3, 0.005),
        Element::Stub {
            geometry: micro(),
            w: 0.38e-3,
            len: 0.004,
            loss: fr4(),
        },
        seg(0.38e-3, 0.03),
    ]
}

fn pair() -> Vec<Element> {
    let leg = |len: f64| Element::Line {
        geometry: micro(),
        w: 0.2e-3,
        len,
        loss: fr4(),
    };
    let legs = |a: f64, b: f64| Element::Legs(vec![leg(a)], vec![leg(b)]);
    vec![
        legs(0.003, 0.004),
        Element::Coupled {
            geometry: micro(),
            w: 0.2e-3,
            s: 0.15e-3,
            len: 0.04,
            loss: fr4(),
        },
        legs(0.005, 0.0042),
    ]
}

/// Each case's bytes.
fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let f = uniform(20e9, 2001).unwrap();
    let one = build(&single(), &f, 50.0).unwrap();
    let two = build(&pair(), &f, 50.0).unwrap();
    let mm = mixed_mode(&two, &[(0, 1), (2, 3)]).unwrap();
    let p = passivity(&one);
    let c = causality(&one).unwrap();
    vec![
        ("channel_single", net_bits(&one)),
        ("channel_single_tdr", vals(&tdr(&one, 0).unwrap().values)),
        ("channel_single_tdt", vals(&tdt(&one, 1, 0).unwrap().values)),
        ("channel_pair", net_bits(&two)),
        ("channel_pair_mixed", net_bits(&mm)),
        ("channel_pair_tdr_diff", vals(&tdr(&mm, 0).unwrap().values)),
        (
            "checks_single",
            vals(&[
                p.worst,
                p.freq,
                c.worst,
                c.freq,
                c.entry.0 as f64,
                c.entry.1 as f64,
            ]),
        ),
        (
            "touchstone_pair",
            write(&two, Version::V2, &["ryu-si golden"])
                .unwrap()
                .into_bytes(),
        ),
        ("fft_2001", {
            let mut x: Vec<C64> = (0..2001)
                .map(|k| {
                    C64::new(
                        ryu_math::sin(k as f64 * 0.37),
                        ryu_math::cos(k as f64 * 0.11),
                    )
                })
                .collect();
            ryu_si::fft::fft(&mut x);
            x.iter()
                .flat_map(|v| [v.re.to_bits().to_le_bytes(), v.im.to_bits().to_le_bytes()])
                .flatten()
                .collect()
        }),
    ]
}

fn on(threads: usize) -> Vec<(&'static str, Vec<u8>)> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(cases)
}

#[test]
fn every_case_has_its_golden_bits_on_one_thread_and_eight() {
    let a = on(1);
    let b = on(8);
    let mut g = Golden {
        path: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/ryu-si.txt"),
        sections: BTreeMap::new(),
    };
    for ((name, x), (_, y)) in a.iter().zip(&b) {
        assert!(x == y, "{name} differs between one thread and eight");
        g.bytes(name, x);
    }
    g.finish();
}
