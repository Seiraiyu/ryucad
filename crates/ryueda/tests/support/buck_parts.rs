//! The buck (`buck.rs`) made ready for a board (ryueda 7.G): footprints
//! for its parts and the `power` net class, applied after `buck::script()`
//! so the schematic corpus doesn't move. The pads are KiCad 9.0.9's
//! (`scripts/fetch-kicad.sh`; no KiCad file is committed), transcribed in
//! micrometres with y up (KiCad's y points down, so its y's are negated),
//! all roundrect as `breakout::footprint` draws them. U1 is TI's DDA
//! package, its exposed pad pin 9.

#![allow(dead_code)]

use super::breakout::footprint;

/// `(id, KiCad name, pads as (number, x, y, w, h) µm, drill µm)`.
type Fp = (
    &'static str,
    &'static str,
    &'static [(&'static str, i64, i64, i64, i64)],
    Option<i64>,
);

const FOOTPRINTS: &[Fp] = &[
    // Resistor_SMD: R_0603_1608Metric.
    (
        "r_0603",
        "R_0603_1608Metric",
        &[("1", -825, 0, 800, 950), ("2", 825, 0, 800, 950)],
        None,
    ),
    // Capacitor_SMD: C_0603_1608Metric, C_0805_2012Metric, C_1206_3216Metric.
    (
        "c_0603",
        "C_0603_1608Metric",
        &[("1", -775, 0, 900, 950), ("2", 775, 0, 900, 950)],
        None,
    ),
    (
        "c_0805",
        "C_0805_2012Metric",
        &[("1", -950, 0, 1_000, 1_450), ("2", 950, 0, 1_000, 1_450)],
        None,
    ),
    (
        "c_1206",
        "C_1206_3216Metric",
        &[
            ("1", -1_475, 0, 1_150, 1_800),
            ("2", 1_475, 0, 1_150, 1_800),
        ],
        None,
    ),
    // Inductor_SMD: L_Bourns_SRN6045TA (3.3 µH, 3 A).
    (
        "l_srn6045",
        "L_Bourns_SRN6045TA",
        &[
            ("1", -2_075, 0, 2_350, 5_100),
            ("2", 2_075, 0, 2_350, 5_100),
        ],
        None,
    ),
    // Diode_SMD: D_SMA (SS34; pad 1 the cathode).
    (
        "d_sma",
        "D_SMA",
        &[
            ("1", -2_000, 0, 2_500, 1_800),
            ("2", 2_000, 0, 2_500, 1_800),
        ],
        None,
    ),
    // TestPoint: TestPoint_Pad_D1.5mm (KiCad's is a circle).
    (
        "tp_d1_5",
        "TestPoint_Pad_D1.5mm",
        &[("1", 0, 0, 1_500, 1_500)],
        None,
    ),
    // Connector_PinHeader_2.54mm: PinHeader_1x02_P2.54mm_Vertical, 1.0 mm drills.
    (
        "pinheader_1x02",
        "PinHeader_1x02_P2.54mm_Vertical",
        &[("1", 0, 0, 1_700, 1_700), ("2", 0, -2_540, 1_700, 1_700)],
        Some(1_000),
    ),
    // Package_SO: HSOP-8-1EP_3.9x4.9mm_P1.27mm_EP2.41x3.1mm; its four
    // paste-only windows over the exposed pad are left out.
    (
        "hsop8_ep",
        "HSOP-8-1EP_3.9x4.9mm_P1.27mm_EP2.41x3.1mm",
        &[
            ("1", -2_650, 1_905, 1_600, 600),
            ("2", -2_650, 635, 1_600, 600),
            ("3", -2_650, -635, 1_600, 600),
            ("4", -2_650, -1_905, 1_600, 600),
            ("5", 2_650, -1_905, 1_600, 600),
            ("6", 2_650, -635, 1_600, 600),
            ("7", 2_650, 635, 1_600, 600),
            ("8", 2_650, 1_905, 1_600, 600),
            ("9", 0, 0, 2_410, 3_100),
        ],
        None,
    ),
];

/// Each library component's footprint: `(libcomp, footprint)`.
const ASSIGNED: &[(&str, &str)] = &[
    ("c_0_1uf", "c_0603"),
    ("c_1_5nf", "c_0603"),
    ("c_27pf", "c_0603"),
    ("c_4_7uf", "c_0805"),
    ("c_47uf", "c_1206"),
    ("conn2_3_3v", "pinheader_1x02"),
    ("conn2_5v", "pinheader_1x02"),
    ("l_3_3uh", "l_srn6045"),
    ("r_10k", "r_0603"),
    ("r_3_3k", "r_0603"),
    ("r_330", "r_0603"),
    ("r_47k", "r_0603"),
    ("schottky_ss34", "d_sma"),
    ("tp_gnd", "tp_d1_5"),
    ("tps54331_tps54331", "hsop8_ep"),
];

/// The footprints' files, by path within the project.
pub fn footprints() -> Vec<(String, String)> {
    FOOTPRINTS
        .iter()
        .map(|(id, name, pads, drill)| {
            (
                format!("library/footprints/{id}.json"),
                footprint(name, pads, *drill),
            )
        })
        .collect()
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// After `buck::script()`: each library component given its footprint,
/// and the `power` class over +5V, +3V3, GND and the switch node.
pub fn script() -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for (libcomp, fp) in ASSIGNED {
        out.push(args(&["libcomp", "edit", libcomp, "--footprint", fp]));
    }
    out.push(args(&[
        "class",
        "add",
        "Power",
        "--id",
        "power",
        "--description",
        "The converter's input, output, ground and switch node: 3 A",
    ]));
    for rail in ["v5v", "v3v3", "gnd"] {
        out.push(args(&["rail", "edit", rail, "--class", "power"]));
    }
    out.push(args(&["net", "edit", "buck/ph", "--class", "power"]));
    // The converter's SS and COMP are analog pins its symbol calls inputs:
    // the soft-start capacitor and the compensation network hold them
    // (ryueda 18.E, sch_input_floating).
    out.push(args(&[
        "libcomp",
        "edit",
        "tps54331_tps54331",
        "--pin-data",
        "SS=role:analog",
        "--pin-data",
        "COMP=role:analog",
    ]));
    out
}
