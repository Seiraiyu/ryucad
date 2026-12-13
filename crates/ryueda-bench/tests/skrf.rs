//! ryu-si against scikit-rf 1.6.2 (ryueda 12.D): the same Touchstone files
//! read, cascaded, connected, renormalized and seen in mixed mode by both,
//! every S-parameter within 1e-12 (the operations are exact algebra, so
//! only rounding differs); largest singular values within 1e-12; and a
//! TDR's plateaus within 0.5 Ω (the two use different windows, so only
//! the settled values compare). Devcontainer only:
//! `RYUEDA_REQUIRE_SKRF=1 cargo test -p ryueda-bench --features skrf
//! --release --test skrf -- --nocapture`.

#[path = "../../ryueda/tests/support/usb_si.rs"]
mod usb_si;

use ryu_si::channel::{Element, build};
use ryu_si::connect::{cascade, connect};
use ryu_si::elements::Abcd;
use ryu_si::mixed::mixed_mode;
use ryu_si::time::{tdr, uniform};
use ryu_si::touchstone::{Version, read, write};
use ryu_si::{C64, Mat, Network};
use ryueda_bench::skrf;
use serde_json::{Value, json};
use std::path::Path;

fn seeded(ports: usize, points: usize, seed: u64, z0: Vec<f64>) -> Network {
    let mut x = seed;
    let mut next = || {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((x >> 11) as f64 / (1u64 << 53) as f64) - 0.5
    };
    let freqs: Vec<f64> = (1..=points).map(|k| k as f64 * 1e8).collect();
    let s = (0..points)
        .map(|_| {
            let mut m = Mat::zeros(ports);
            for i in 0..ports {
                for j in 0..ports {
                    m[(i, j)] = C64::new(next(), next());
                }
            }
            m
        })
        .collect();
    Network::new(freqs, z0, s).unwrap()
}

fn line(freqs: &[f64], zc: f64, delay: f64, loss: f64) -> Network {
    Network::from_fn(freqs, &[50.0, 50.0], |f| {
        let a = loss * ryu_math::sqrt(f / 1e9);
        Abcd::line(
            C64::real(zc),
            C64::new(a, 2.0 * std::f64::consts::PI * f * delay),
        )
        .to_s(50.0)
    })
    .unwrap()
}

fn put(dir: &Path, name: &str, n: &Network, v: Version) {
    std::fs::write(dir.join(name), write(n, v, &[]).unwrap()).unwrap();
}

fn theirs(c: &Value) -> Vec<Vec<C64>> {
    c["s"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            m.as_array()
                .unwrap()
                .iter()
                .map(|z| C64::new(z[0].as_f64().unwrap(), z[1].as_f64().unwrap()))
                .collect()
        })
        .collect()
}

fn worst(ours: &Network, c: &Value) -> f64 {
    let t = theirs(c);
    assert_eq!(t.len(), ours.freqs().len(), "{}: points", c["name"]);
    let n = ours.ports();
    let mut w: f64 = 0.0;
    for (m, row) in ours.s().iter().zip(&t) {
        assert_eq!(row.len(), n * n, "{}: ports", c["name"]);
        for i in 0..n {
            for j in 0..n {
                w = w.max((m[(i, j)] - row[i * n + j]).abs());
            }
        }
    }
    w
}

#[test]
fn ryu_si_agrees_with_scikit_rf() {
    let Some((exe, version)) = skrf::find() else {
        assert!(
            !skrf::required(),
            "scikit-rf is required but python3 can't import it"
        );
        eprintln!("skipped: no scikit-rf");
        return;
    };
    eprintln!("scikit-rf {version}");
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let mut cases = Vec::new();
    let mut ours: Vec<(String, Network)> = Vec::new();
    // Reads: v1 and v2, per-port references, two to four ports.
    for (k, ports) in [2usize, 3, 4].into_iter().enumerate() {
        let n1 = seeded(ports, 40, 10 + k as u64, vec![50.0; ports]);
        let name = format!("r{ports}.s{ports}p");
        put(d, &name, &n1, Version::V1);
        cases.push(json!({"name": format!("read_v1_{ports}"), "op": "read", "file": name}));
        ours.push((format!("read_v1_{ports}"), n1));
        let z0: Vec<f64> = (0..ports).map(|p| 25.0 + 20.0 * p as f64).collect();
        let n2 = seeded(ports, 40, 20 + k as u64, z0);
        let name = format!("q{ports}.s{ports}p");
        put(d, &name, &n2, Version::V2);
        cases.push(json!({"name": format!("read_v2_{ports}"), "op": "read", "file": name}));
        ours.push((format!("read_v2_{ports}"), n2));
    }
    // The receptacle's file, as the corpus commits it.
    std::fs::write(d.join(usb_si::FILE), usb_si::s4p()).unwrap();
    cases.push(json!({"name": "read_usb", "op": "read", "file": usb_si::FILE}));
    ours.push((
        "read_usb".into(),
        read(&usb_si::s4p(), Some(4)).unwrap().network,
    ));
    // A cascade of three lossy lines, and a connection.
    let f: Vec<f64> = (1..=200).map(|k| k as f64 * 5e7).collect();
    let ls = [
        line(&f, 60.0, 1.1e-10, 0.05),
        line(&f, 42.0, 0.7e-10, 0.02),
        line(&f, 75.0, 2.3e-10, 0.1),
    ];
    for (i, l) in ls.iter().enumerate() {
        put(d, &format!("l{i}.s2p"), l, Version::V2);
    }
    cases
        .push(json!({"name": "cascade", "op": "cascade", "files": ["l0.s2p", "l1.s2p", "l2.s2p"]}));
    ours.push(("cascade".into(), cascade(&ls).unwrap()));
    let four = build(
        &[Element::Coupled {
            geometry: ryu_board::impedance::Geometry::Microstrip {
                h: 0.2e-3,
                t: 35e-6,
                er: 4.4,
            },
            w: 0.2e-3,
            s: 0.15e-3,
            len: 0.03,
            loss: ryu_board::impedance::Loss::NONE,
        }],
        &f,
        50.0,
    )
    .unwrap();
    put(d, "c4.s4p", &four, Version::V2);
    cases.push(
        json!({"name": "connect", "op": "connect", "a": "c4.s4p", "k": 2, "b": "l0.s2p", "l": 0}),
    );
    // scikit-rf keeps a two-port's other port where the joined one was
    // (port 2), where ours appends it: the same network, reordered.
    ours.push((
        "connect".into(),
        connect(&four, 2, &ls[0], 0)
            .unwrap()
            .reorder(&[0, 1, 3, 2])
            .unwrap(),
    ));
    // Renormalized, and in mixed mode: scikit-rf pairs a four-port's ports
    // (0, 1) and (2, 3), differential ports first, as ours with those pairs.
    let q3 = seeded(3, 40, 7, vec![50.0; 3]);
    put(d, "n3.s3p", &q3, Version::V2);
    cases.push(json!({"name": "renormalize", "op": "renormalize", "file": "n3.s3p", "z0": [30.0, 75.0, 90.0]}));
    ours.push((
        "renormalize".into(),
        q3.renormalize(&[30.0, 75.0, 90.0]).unwrap(),
    ));
    cases.push(json!({"name": "se2gmm", "op": "se2gmm", "file": "c4.s4p", "p": 2}));
    ours.push((
        "se2gmm".into(),
        mixed_mode(&four, &[(0, 1), (2, 3)]).unwrap(),
    ));
    cases.push(json!({"name": "svd", "op": "svd", "file": "r4.s4p"}));
    // A TDR: 60 Ω for 500 ps into 50 Ω, from DC.
    let g = uniform(20e9, 2001).unwrap();
    let one = ryu_si::channel::terminate(&line(&g, 60.0, 5e-10, 0.0), 1, C64::real(50.0)).unwrap();
    put(d, "t1.s1p", &one, Version::V2);
    cases.push(json!({"name": "tdr", "op": "tdr", "file": "t1.s1p"}));
    std::fs::write(d.join("cases.json"), serde_json::to_string(&cases).unwrap()).unwrap();

    let text = skrf::run(&exe, d).unwrap_or_else(|e| panic!("{e}"));
    let v: Value = serde_json::from_str(&text).unwrap();
    let by: std::collections::BTreeMap<String, &Value> = v["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap().to_owned(), c))
        .collect();
    for (name, n) in &ours {
        let w = worst(n, by[name]);
        eprintln!("{name}: worst |dS| {w:e}");
        assert!(w <= 1e-12, "{name}: {w:e}");
    }
    // Largest singular values.
    let r4 = &ours.iter().find(|x| x.0 == "read_v1_4").unwrap().1;
    for (m, sv) in r4.s().iter().zip(by["svd"]["max_sv"].as_array().unwrap()) {
        let d = (m.max_singular_value() - sv.as_f64().unwrap()).abs();
        assert!(d <= 1e-12, "svd {d:e}");
    }
    // The TDR's plateaus: 60 Ω over the line, 50 Ω after its round trip.
    let z = tdr(&one, 0).unwrap();
    let ts: Vec<f64> = by["tdr"]["t"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect();
    let zs: Vec<f64> = by["tdr"]["z"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect();
    for (t, want) in [(5e-10, 60.0), (2e-9, 50.0)] {
        let k = ts
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs()))
            .unwrap()
            .0;
        let ours = z.values[(t / z.dt) as usize];
        eprintln!("tdr at {t:e} s: ours {ours:.4}, scikit-rf {:.4}", zs[k]);
        assert!(
            (ours - zs[k]).abs() < 0.5 && (ours - want).abs() < 0.5,
            "{ours} {}",
            zs[k]
        );
    }
}
