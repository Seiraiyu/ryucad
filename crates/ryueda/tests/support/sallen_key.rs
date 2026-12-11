//! A unity-gain Sallen-Key low-pass (ryueda 12.C, design 1144): a small
//! design of its own for testbenches, out of the schematic corpus (it
//! follows no published reference schematic, which the corpus's manifest
//! asks of every circuit there).
//!
//! IN feeds R1 to N1, R2 to N2 and the op-amp's + input; C1 from N1 to
//! OUT (the feedback), C2 from N2 to ground; the op-amp a follower (its −
//! input on OUT), its supplies the rails V+ and V−. Ideally
//!
//! `H(s) = 1 / (1 + s C2 (R1 + R2) + s² R1 R2 C1 C2)`,
//!
//! so `f0 = 1 / (2π √(R1 R2 C1 C2))` and `Q = √(R1 R2 C1 C2) / (C2 (R1 + R2))`:
//! with 10 kΩ, 10 kΩ, 22 nF and 10 nF, 1.073 kHz and 0.742.
//!
//! The op-amp is a macromodel written for this repo (question 9 of
//! 12.C's plan): a single pole, its gain-bandwidth 10 MHz. A
//! transconductance of 0.1 S into 1 MΩ beside 1.5915 nF gives an
//! open-loop gain of 10⁵ (100 dB) with its pole at 100 Hz, buffered to the
//! output by a unity-gain VCVS. It has no supplies, no swing and no
//! noise: its supply pins aren't bound.

#![allow(dead_code)]

use super::draw;
use serde_json::json;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// The resistors and capacitors, in ohms and farads.
pub const R1: f64 = 10e3;
pub const R2: f64 = 10e3;
pub const C1: f64 = 22e-9;
pub const C2: f64 = 10e-9;

/// The macromodel's open-loop gain and gain-bandwidth (Hz).
pub const A0: f64 = 1e5;
pub const GBW: f64 = 10e6;

/// The op-amp's macromodel, written for this repo: no vendor's data.
pub const RYU_SK_OPAMP: &str = "\
* RYU_SK_OPAMP: a single-pole op-amp macromodel written for ryueda's
* tests (12.C): no vendor data. Open-loop gain 1e5 (gm 0.1 S into 1 Meg),
* its pole at 100 Hz (1.5915 nF across the 1 Meg), so a gain-bandwidth of
* 10 MHz; the output a unity-gain buffer of the pole's node. No supplies,
* swing or noise.
.subckt RYU_SK_OPAMP inp inn out
g1 0 p inp inn 0.1
r1 p 0 1e6
c1 p 0 1.5915494e-9
e1 out 0 p 0 1
.ends RYU_SK_OPAMP
";

/// The op-amp's pins: the template's, one amplifier and its supplies.
const OPAMP_PINS: &str = r#"[
    {"number": "1", "name": "~", "type": "output"},
    {"number": "2", "name": "-", "type": "input"},
    {"number": "3", "name": "+", "type": "input"},
    {"number": "8", "name": "V+", "type": "power_in"},
    {"number": "4", "name": "V-", "type": "power_in"}]"#;

/// The design's files, by path within the project: the macromodel.
pub fn files() -> Vec<(String, String)> {
    vec![(
        "library/spice/ryu_sk_opamp.lib".to_owned(),
        RYU_SK_OPAMP.to_owned(),
    )]
}

/// The library: symbols, library components and the op-amp's binding.
pub fn library() -> Vec<Vec<String>> {
    let mut out = vec![
        args(&[
            "symbol",
            "create",
            "R",
            "--id",
            "r",
            "--ops",
            &draw::resistor(),
        ]),
        args(&[
            "symbol",
            "create",
            "C",
            "--id",
            "c",
            "--ops",
            &draw::capacitor(),
        ]),
        args(&[
            "symbol",
            "create",
            "Op-amp",
            "--id",
            "opamp",
            "--template",
            "opamp",
            "--pins",
            OPAMP_PINS,
        ]),
    ];
    for (id, name, symbol, prefix, value) in [
        ("r_10k", "R 10k", "r", "R", "10k"),
        ("c_22n", "C 22n", "c", "C", "22nF"),
        ("c_10n", "C 10n", "c", "C", "10nF"),
        ("opamp", "Op-amp", "opamp", "U", "RYU_SK_OPAMP"),
    ] {
        out.push(args(&[
            "libcomp", "create", name, "--id", id, "--symbol", symbol, "--prefix", prefix,
            "--value", value,
        ]));
    }
    out.push(args(&[
        "libcomp",
        "sim",
        "set",
        "opamp",
        "--model",
        "ryu_sk_opamp.lib:RYU_SK_OPAMP",
        "--pins",
        "3,2,1",
    ]));
    out
}

/// The design: rails, the filter's block and the design `sk`.
pub fn design() -> Vec<Vec<String>> {
    let mut out = vec![
        args(&["rail", "add", "V+", "--id", "vp", "--voltage", "5 V"]),
        args(&["rail", "add", "V-", "--id", "vm", "--voltage=-5 V"]),
        args(&["rail", "add", "GND", "--id", "gnd"]),
        args(&["block", "create", "Sallen-Key", "--id", "sk"]),
    ];
    for (name, id) in [("IN", "in"), ("N1", "n1"), ("N2", "n2"), ("OUT", "out")] {
        out.push(args(&["net", "add", "sk", name, "--id", id]));
    }
    for (id, of) in [
        ("r1", "r_10k"),
        ("r2", "r_10k"),
        ("c1", "c_22n"),
        ("c2", "c_10n"),
        ("u1", "opamp"),
    ] {
        out.push(args(&["component", "add", "sk", "--of", of, "--id", id]));
    }
    for (pin, net) in [
        ("sk/r1/1", "IN"),
        ("sk/r1/2", "N1"),
        ("sk/r2/1", "N1"),
        ("sk/r2/2", "N2"),
        ("sk/c1/1", "N1"),
        ("sk/c1/2", "OUT"),
        ("sk/c2/1", "N2"),
        ("sk/c2/2", "rail:GND"),
        ("sk/u1/3", "N2"),
        ("sk/u1/2", "OUT"),
        ("sk/u1/1", "OUT"),
        ("sk/u1/8", "rail:V+"),
        ("sk/u1/4", "rail:V-"),
    ] {
        out.push(args(&["connect", pin, net]));
    }
    out.push(args(&[
        "design",
        "create",
        "Sallen-Key",
        "--root",
        "sk",
        "--id",
        "sk",
    ]));
    out
}

/// The AC testbench's ops: 1 V of AC into IN, swept from 10 Hz to
/// 100 kHz at 100 points a decade, OUT over IN at three frequencies and
/// its −3 dB bandwidth, against the filter's own limits.
pub fn ops() -> String {
    let gain = |id: &str, at: &str, limits: serde_json::Value| {
        json!({"op": "add", "measure": id, "of": "out", "reference": "in", "what": "gain_at",
               "analysis": "ac", "unit": "dB", "at": at, "limits": limits})
    };
    json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["in", "rail:gnd"], "ac": "1 V"},
        {"op": "add", "analysis": "ac", "kind": "ac", "from": "10 Hz", "to": "100 kHz",
         "points_per_decade": 100},
        {"op": "add", "probe": "in", "net": "in"},
        {"op": "add", "probe": "out", "net": "out"},
        gain("g100", "100 Hz", json!({"min": -0.1, "max": 0.1})),
        gain("g1k", "1 kHz", json!({"min": -3, "max": 0})),
        gain("g10k", "10 kHz", json!({"max": -35})),
        {"op": "add", "measure": "bw", "of": "out", "reference": "in", "what": "bandwidth_3db",
         "analysis": "ac", "unit": "Hz", "limits": {"min": 1000, "max": 1300}}
    ])
    .to_string()
}

/// The command writing the testbench `ac`.
pub fn bench() -> Vec<String> {
    args(&[
        "sim",
        "create",
        "Sallen-Key AC",
        "--design",
        "sk",
        "--ground",
        "rail:gnd",
        "--id",
        "ac",
        "--ops",
        &ops(),
    ])
}

/// Every command, the library first, the testbench last.
pub fn script() -> Vec<Vec<String>> {
    let mut out = library();
    out.extend(design());
    out.push(bench());
    out
}

/// The ideal filter's denominator at `f` Hz, its real and imaginary
/// parts: `H(jω) = 1 / (1 − ω² R1 R2 C1 C2 + j ω C2 (R1 + R2))`.
fn ideal(f: f64) -> (f64, f64) {
    let w = 2.0 * std::f64::consts::PI * f;
    (1.0 - w * w * R1 * R2 * C1 * C2, w * C2 * (R1 + R2))
}

/// The ideal filter's gain at `f` Hz, in dB.
pub fn gain_db(f: f64) -> f64 {
    let (re, im) = ideal(f);
    -10.0 * std::f64::consts::LOG10_E * ryu_math::ln(re * re + im * im)
}

/// The ideal filter's natural frequency `f0` (Hz) and `Q`.
pub fn f0_q() -> (f64, f64) {
    let root = ryu_math::sqrt(R1 * R2 * C1 * C2);
    (
        1.0 / (2.0 * std::f64::consts::PI * root),
        root / (C2 * (R1 + R2)),
    )
}

/// The ideal filter's −3 dB frequency (Hz), below its gain at `first`
/// Hz (the sweep's first point) by half its power: `|H|² = 1 / (1 + (Q⁻² − 2) u + u²)`
/// with `u = (f/f0)²`, so the root of `u² + (Q⁻² − 2) u + 1 − 2/|H(first)|²`.
pub fn bandwidth(first: f64) -> f64 {
    let (f0, q) = f0_q();
    let (re, im) = ideal(first);
    let at_first = 1.0 / (re * re + im * im);
    let b = 1.0 / (q * q) - 2.0;
    let c = 1.0 - 2.0 / at_first;
    let u = (-b + ryu_math::sqrt(b * b - 4.0 * c)) / 2.0;
    f0 * ryu_math::sqrt(u)
}

/// How far the macromodel's response may stray from the ideal one at
/// `f` Hz, in dB. The follower's gain is `k = A/(1 + A)` with
/// `A = A0/(1 + j f A0/GBW)`, so `|1 − k| ≤ 1/A0 + f/GBW`; the filter
/// with gain `k` is `k/(1 + s(C2(R1 + R2) + R1 C1 (1 − k)) + s² R1 R2 C1 C2)`,
/// so its relative error is at most `|1 − k| (1 + ω R1 C1 |H|)`, and
/// under three times `|1 − k|` wherever `ω R1 C1 |H| ≤ 2` (everywhere for
/// these values: its greatest, near f0, is 1.1). In dB, `20 log10(e)`
/// times that, plus half the measure's 0.01 dB grid.
pub fn gain_tolerance(f: f64) -> f64 {
    let rel = 3.0 * (1.0 / A0 + f / GBW);
    20.0 * std::f64::consts::LOG10_E * rel + 0.005
}

/// How far the macromodel's −3 dB frequency may stray from the ideal
/// one, as a fraction of it: the response's error at f0
/// ([`gain_tolerance`] less its rounding, in dB) over the gain's slope
/// in dB per unit of `ln f` at the −3 dB point (9.5 for these values; 6
/// taken), plus the sweep's interpolation (linear in `ln f` at 100
/// points a decade: `h²/8` of the dB curve's curvature, `h = ln 10 / 100`,
/// over that slope, under 0.0005) and the 1 mHz grid.
pub fn bandwidth_tolerance() -> f64 {
    let (f0, _) = f0_q();
    (gain_tolerance(f0) - 0.005) / 6.0 + 0.0005 + 0.001 / f0
}
