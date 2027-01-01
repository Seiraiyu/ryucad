//! The dogfood board's design (ryueda 16.K): a microcontroller driving two
//! 5 V outputs through a buffer, an LDO, a Tag-Connect, and a connector.
//! Made up for this test. The board is `support/dogfood_board.rs`.

#![allow(dead_code)]

use super::draw;
use serde_json::json;

/// A pad: number, centre and size in nanometres.
type Pad = (&'static str, i64, i64, i64, i64);

const N: [&str; 20] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
    "18", "19", "20",
];

/// A TSSOP's pads, KiCad's sizes: 0.65 mm apart, pin 1 at the top left.
fn tssop(pins: usize) -> Vec<Pad> {
    let half = pins / 2;
    let top = (half as i64 - 1) * 325_000;
    (0..pins)
        .map(|i| match i < half {
            true => (N[i], -2_862_500, top - i as i64 * 650_000),
            false => (N[i], 2_862_500, (i - half) as i64 * 650_000 - top),
        })
        .map(|(n, x, y)| (n, x, y, 1_475_000, 400_000))
        .collect()
}

fn two(x: i64, w: i64, h: i64) -> Vec<Pad> {
    vec![("1", -x, 0, w, h), ("2", x, 0, w, h)]
}

/// The silk bar by pin 1: from (x, y) to (x2, y).
fn mark(f: &mut serde_json::Value, (x, y, x2): (i64, i64, i64)) {
    f["graphics"]["g9"] = json!({"layer": "silk.top", "type": "line",
        "start": [x, y], "end": [x2, y], "width_nm": 150_000});
}

fn footprint(
    name: &str,
    pads: &[Pad],
    drill: Option<i64>,
    pin1: Option<(i64, i64, i64)>,
) -> String {
    let list: serde_json::Map<_, _> = (pads.iter().enumerate())
        .map(|(i, (n, x, y, w, h))| {
            let mut pad = json!({"number": n, "kind": "smd",
                "shape": {"type": "roundrect", "ratio_ppm": 250_000},
                "at": [x, y], "size": [w, h],
                "layers": ["copper.top", "mask.top", "paste.top"]});
            if let Some(d) = drill {
                pad["kind"] = json!("through");
                pad["shape"] = json!({"type": "circle"});
                pad["drill"] = json!({"shape": "round", "diameter_nm": d});
                pad["layers"] = json!(["copper.all", "mask.top", "mask.bottom"]);
            }
            (format!("p{}", i + 1), pad)
        })
        .collect();
    // The courtyard, 0.25 mm out from the pads.
    let x1 = pads.iter().map(|p| p.1 + p.3 / 2).max().unwrap() + 250_000;
    let y1 = pads.iter().map(|p| p.2 + p.4 / 2).max().unwrap() + 250_000;
    let x0 = pads.iter().map(|p| p.1 - p.3 / 2).min().unwrap() - 250_000;
    let y0 = pads.iter().map(|p| p.2 - p.4 / 2).min().unwrap() - 250_000;
    let mut v = json!({
        "kind": "ryueda.footprint", "format": 1, "name": name,
        "mount": if drill.is_some() { "through" } else { "smd" },
        "pads": list,
        "graphics": {"g1": {"layer": "courtyard.top", "type": "rect",
            "start": [x0, y1], "end": [x1, y0], "width_nm": 50_000}},
        "fields": {"reference": {"layer": "silk.top", "at": [(x0 + x1) / 2, y1 + 700_000],
            "size_nm": [1_000_000, 1_000_000], "thickness_nm": 150_000}},
    });
    if let Some(at) = pin1 {
        mark(&mut v, at);
    }
    ryueda::canonical::to_string(&v)
}

/// The library's footprints, by path within the project.
pub fn footprints() -> Vec<(String, String)> {
    let sot23 = [
        ("1", -937_500, 950_000, 1_475_000, 600_000),
        ("2", -937_500, -950_000, 1_475_000, 600_000),
        ("3", 937_500, 0, 1_475_000, 600_000),
    ];
    let header: Vec<Pad> = (0..4)
        .map(|i| {
            (
                N[i],
                0,
                3_810_000 - 2_540_000 * i as i64,
                1_700_000,
                1_700_000,
            )
        })
        .collect();
    let (tc, text) = super::rp2040_parts::tag_connect_footprint();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    mark(&mut v, (-1_050_000, -1_280_000, -900_000));
    let u1 = Some((-3_400_000, 3_500_000, -2_500_000));
    let u2 = Some((-3_400_000, 2_525_000, -2_500_000));
    let u3 = Some((-1_500_000, 1_600_000, -500_000));
    let j2 = Some((-800_000, 5_050_000, 800_000));
    let mut out: Vec<(String, String)> = [
        (
            "tssop20",
            footprint("TSSOP-20_4.4x6.5mm_P0.65mm", &tssop(20), None, u1),
        ),
        (
            "tssop14",
            footprint("TSSOP-14_4.4x5mm_P0.65mm", &tssop(14), None, u2),
        ),
        ("sot23", footprint("SOT-23", &sot23, None, u3)),
        (
            "c_0603",
            footprint(
                "C_0603_1608Metric",
                &two(775_000, 900_000, 950_000),
                None,
                None,
            ),
        ),
        (
            "r_0603",
            footprint(
                "R_0603_1608Metric",
                &two(825_000, 800_000, 950_000),
                None,
                None,
            ),
        ),
        (
            "c_0805",
            footprint(
                "C_0805_2012Metric",
                &two(950_000, 1_000_000, 1_450_000),
                None,
                None,
            ),
        ),
        (
            "header4",
            footprint(
                "PinHeader_1x04_P2.54mm_Vertical",
                &header,
                Some(1_000_000),
                j2,
            ),
        ),
    ]
    .into_iter()
    .map(|(id, text)| (format!("library/footprints/{id}.json"), text))
    .collect();
    out.push((tc, ryueda::canonical::to_string(&v)));
    out
}

/// The parts: symbol, designator prefix, value, footprint, designators.
type Part = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);
const PARTS: &[(&str, Part)] = &[
    ("mcu", ("mcu", "U", "MCU", "tssop20", &["U1"])),
    ("buffer", ("buffer", "U", "Quad buffer", "tssop14", &["U2"])),
    ("ldo", ("ldo", "U", "3.3 V LDO", "sot23", &["U3"])),
    ("tc2030", ("conn6", "J", "TC2030", "tc2030_idc_fp", &["J1"])),
    ("conn4", ("conn4", "J", "Outputs", "header4", &["J2"])),
    ("c10u", ("c", "C", "10uF", "c_0805", &["C1", "C2", "C6"])),
    (
        "c100n",
        ("c", "C", "100nF", "c_0603", &["C3", "C4", "C5", "C7"]),
    ),
    ("r10k", ("r", "R", "10k", "r_0603", &["R1"])),
    ("r330", ("r", "R", "330", "r_0603", &["R2", "R3"])),
];

/// Each net's pins.
pub const NETS: &[(&str, &str)] = &[
    ("nrst", "u1/4 j1/3 c7/2"),
    ("swdio", "u1/19 j1/2"),
    ("swclk", "u1/20 j1/4"),
    ("boot0", "u1/1 r1/2"),
    ("led1", "u1/18 u2/2"),
    ("led2", "u1/17 u2/5"),
    ("led1_5v", "u2/3 r2/1"),
    ("led2_5v", "u2/6 r3/1"),
    ("out1", "r2/2 j2/3"),
    ("out2", "r3/2 j2/4"),
    ("rail:v5v", "u2/10 u2/13 u2/14 u3/3 c1/1 c5/1 j2/1"),
    ("rail:v3v3", "u1/5 u1/16 u3/2 c2/1 c3/2 c4/2 c6/1 j1/1"),
    (
        "rail:gnd",
        "u1/15 u2/1 u2/4 u2/7 u2/9 u2/12 u3/1 c1/2 c2/2 c3/1 c4/1 c5/2 c6/2 c7/1 r1/1 j1/5 j2/2",
    ),
];
const UNUSED: &str = "u1/2 u1/3 u1/6 u1/7 u1/8 u1/9 u1/10 u1/11 u1/12 u1/13 u1/14 u2/8 u2/11 j1/6";

fn symbols() -> Vec<(&'static str, String)> {
    let io = "bidirectional";
    let ic = |left: &[(&str, &str, &str)],
              right: &[(&str, &str, &str)],
              top: &[(&str, &str, &str)],
              bottom: &[(&str, &str, &str)]| {
        let (pins, h, w) = draw::sides(left, right, top, bottom, 10.16);
        draw::ic(w, h, &pins)
    };
    let mcu = ic(
        &[
            ("1", "BOOT0", "input"),
            ("4", "NRST", "input"),
            ("2", "PF0", io),
            ("3", "PF1", io),
            ("6", "PA0", io),
            ("7", "PA1", io),
            ("8", "PA2", io),
            ("9", "PA3", io),
            ("10", "PA4", io),
        ],
        &[
            ("20", "SWCLK", io),
            ("19", "SWDIO", io),
            ("18", "PA10", io),
            ("17", "PA9", io),
            ("14", "PB1", io),
            ("13", "PA7", io),
            ("12", "PA6", io),
            ("11", "PA5", io),
        ],
        &[("5", "VDDA", "power_in"), ("16", "VDD", "power_in")],
        &[("15", "VSS", "power_in")],
    );
    let buffer = ic(
        &[
            ("1", "1OE", "input"),
            ("2", "1A", "input"),
            ("4", "2OE", "input"),
            ("5", "2A", "input"),
            ("10", "3OE", "input"),
            ("9", "3A", "input"),
            ("13", "4OE", "input"),
            ("12", "4A", "input"),
        ],
        &[
            ("3", "1Y", "output"),
            ("6", "2Y", "output"),
            ("8", "3Y", "output"),
            ("11", "4Y", "output"),
        ],
        &[("14", "VCC", "power_in")],
        &[("7", "GND", "power_in")],
    );
    let ldo = ic(
        &[("3", "VIN", "power_in")],
        &[("2", "VOUT", "power_out")],
        &[],
        &[("1", "GND", "power_in")],
    );
    vec![
        ("mcu", mcu),
        ("buffer", buffer),
        ("ldo", ldo),
        ("conn6", draw::connector(6)),
        ("conn4", draw::connector(4)),
        ("c", draw::capacitor_small()),
        ("r", draw::resistor()),
    ]
}

/// The design by command, once [`footprints`] are written.
pub fn script() -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut say = |list: &[&str]| out.push(list.iter().map(|s| (*s).to_owned()).collect());
    for (id, ops) in symbols() {
        say(&["symbol", "create", id, "--id", id, "--ops", &ops]);
    }
    for (id, (symbol, prefix, value, footprint, _)) in PARTS {
        say(&[
            "libcomp",
            "create",
            id,
            "--id",
            id,
            "--symbol",
            symbol,
            "--prefix",
            prefix,
            "--value",
            value,
            "--footprint",
            footprint,
        ]);
    }
    for (name, id, volts) in [
        ("5V", "v5v", "5 V"),
        ("3V3", "v3v3", "3.3 V"),
        ("GND", "gnd", "0 V"),
    ] {
        say(&["rail", "add", name, "--id", id, "--voltage", volts]);
    }
    say(&["block", "create", "Lights", "--id", "lights"]);
    for (id, _) in NETS.iter().filter(|(id, _)| !id.contains(':')) {
        say(&["net", "add", "lights", &id.to_uppercase(), "--id", id]);
    }
    for (of, (.., refs)) in PARTS {
        for r in *refs {
            say(&[
                "component",
                "add",
                "lights",
                "--of",
                of,
                "--id",
                &r.to_lowercase(),
                "--refdes",
                r,
            ]);
        }
    }
    for (net, pins) in NETS {
        for pin in pins.split(' ') {
            say(&["connect", &format!("lights/{pin}"), net]);
        }
    }
    for pin in UNUSED.split(' ') {
        say(&["nc", &format!("lights/{pin}")]);
    }
    say(&[
        "design", "create", "Lights", "--root", "lights", "--id", "lights",
    ]);
    out
}

/// [`footprints`] written into the project at `dir`.
pub fn footprint_files(dir: &std::path::Path) {
    for (path, text) in footprints() {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
}

/// The design and its faulted board made in `dir`, a new project. `run`
/// runs `ryueda` there and gives its result.
pub fn made(dir: &std::path::Path, run: impl Fn(&[&str]) -> serde_json::Value) {
    footprint_files(dir);
    let mut all = script();
    all.extend(super::dogfood_board::script());
    batch(dir, &all, &["--allow-errors"], run);
}

/// `script`'s requests in one batch, so DRC is judged once.
pub fn batch(
    dir: &std::path::Path,
    script: &[Vec<String>],
    flags: &[&str],
    run: impl Fn(&[&str]) -> serde_json::Value,
) {
    let ops: Vec<_> = (script.iter())
        .map(|args| {
            let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
            args.push("--print-request");
            let v = run(&args);
            json!({"method": v["method"], "params": v["params"]})
        })
        .collect();
    let file = dir.join("../dogfood-ops.json");
    std::fs::write(&file, json!({"ops": ops}).to_string()).unwrap();
    run(&[&["batch", file.to_str().unwrap()], flags].concat());
}
