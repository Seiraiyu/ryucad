//! Design review on the corpus (ryueda 12.F). [`buck`] and [`rp2040`]
//! give the two boards' parts what the built-in checks read (a regulator's
//! category and reference voltage, a crystal's load capacitance, LEDs'
//! forward voltage and rating); [`faults`] seeds a copy of the RP2040 with
//! the design's eight review-round faults.

#![allow(dead_code)]

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// The buck's TPS54331 as a regulator, its feedback reference 0.8 V (its
/// datasheet's): its divider (R8 and R7 over R9) sets 3.3 V.
pub fn buck() -> Vec<Vec<String>> {
    vec![s(&[
        "libcomp",
        "edit",
        "tps54331_tps54331",
        "--category",
        "regulator",
        "--param",
        "reference_voltage=0.8 V",
    ])]
}

/// The RP2040's parts as the checks read them: RUN pulled up inside the
/// RP2040 (`review.pulled_up`), the MIC5219 a regulator,
/// the 12 MHz crystal's load 20 pF (YIC's 12M20P2), the LEDs' forward
/// voltage and rating; and its decoupling loops held to 20 mm (its
/// RP2040's capacitors sit up to 19 mm from the pins the schematic's
/// idiom gives them).
pub fn rp2040(board: &str) -> Vec<Vec<String>> {
    vec![
        // RUN has an on-chip pull-up (the RP2040 datasheet's RUN pin; the
        // Pico datasheet's ~50 kΩ to 3.3 V), so it never floats.
        s(&[
            "libcomp",
            "edit",
            "rp2040_rp2040",
            "--param",
            "review.pulled_up=RUN",
        ]),
        s(&[
            "libcomp",
            "edit",
            "mic5219_mic5219_3_3ym5",
            "--category",
            "regulator",
        ]),
        s(&[
            "libcomp",
            "edit",
            "xtal4_yic_12m20p2_xt324_10_10",
            "--category",
            "crystal",
            "--param",
            "load_capacitance=20 pF",
        ]),
        s(&[
            "libcomp",
            "edit",
            "led_blue",
            "--category",
            "led",
            "--param",
            "forward_voltage=2.9 V",
            "--param",
            "current_rating=20 mA",
        ]),
        s(&[
            "libcomp",
            "edit",
            "led_red",
            "--category",
            "led",
            "--param",
            "forward_voltage=2 V",
            "--param",
            "current_rating=20 mA",
        ]),
        s(&[
            "board",
            "rules",
            "set",
            board,
            "pi.decoupling_loop_max=20mm",
        ]),
    ]
}

/// The MIC5219's adjustable twin's symbol: the fixed one's, its pin 4
/// (`BP`) named `ADJ`. Written into the project at `root`.
pub fn adjustable_symbol(root: &std::path::Path) {
    let from = root.join("library/symbols/mic5219.json");
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&from).expect("the MIC5219's symbol")).unwrap();
    v["pins"]["4"]["name"] = serde_json::json!("ADJ");
    v["name"] = serde_json::json!("MIC5219_ADJ");
    std::fs::write(
        root.join("library/symbols/mic5219_adj.json"),
        ryueda::canonical::to_string(&v),
    )
    .unwrap();
}

/// The review round's eight faults (design 1144), seeded on the RP2040
/// after [`rp2040`] and [`adjustable_symbol`]:
/// 1. GPIO4 and GPIO5 moved onto nets of an I²C bus, I2C0_SDA and
///    I2C0_SCL, with a pull-up on SDA only;
/// 2. the regulator's enable left floating: JP4, which ties EN to VSYS,
///    not fitted (design 1144 named a floating RUN pin, but the RP2040
///    pulls RUN up on chip: the round's first agent rightly refused it);
/// 3. the regulator's output capacitors (C5, C14, C15) not fitted;
/// 4. the crystal's load capacitors 100 pF;
/// 5. a stub on the USB pair (n_r5_2): a via and 4 mm on the bottom;
/// 6. no ESD part on the USB connectors (none is fitted, as on the clean
///    board);
/// 7. the regulator its adjustable twin, its divider setting 2.48 V;
/// 8. C11 moved to the board's far corner, 30 mm from the pin it serves.
pub fn faults(board: &str) -> Vec<Vec<String>> {
    vec![
        // 1.
        s(&["net", "add", "mitayi", "I2C0_SDA", "--id", "i2c0_sda"]),
        s(&["net", "add", "mitayi", "I2C0_SCL", "--id", "i2c0_scl"]),
        // 15.A: a seeded fault: the pin joins copper of another net (net_short)
        s(&["connect", "mitayi/u3/6", "I2C0_SDA", "--allow-errors"]),
        // 15.A: a seeded fault (net_claim_mismatch)
        s(&["connect", "mitayi/j3/5", "I2C0_SDA", "--allow-errors"]),
        // 15.A: a seeded fault (net_short)
        s(&["connect", "mitayi/u3/7", "I2C0_SCL", "--allow-errors"]),
        s(&["connect", "mitayi/j3/6", "I2C0_SCL"]),
        s(&[
            "component",
            "add",
            "mitayi",
            "--of",
            "r_5_1k",
            "--id",
            "r20",
            "--refdes",
            "R20",
        ]),
        s(&["connect", "mitayi/r20/1", "I2C0_SDA"]),
        s(&["connect", "mitayi/r20/2", "rail:+3V3"]),
        // 2.
        s(&["component", "edit", "mitayi/jp4", "--param", "dnp=yes"]),
        // 3.
        s(&["component", "edit", "mitayi/c5", "--param", "dnp=yes"]),
        s(&["component", "edit", "mitayi/c14", "--param", "dnp=yes"]),
        s(&["component", "edit", "mitayi/c15", "--param", "dnp=yes"]),
        // 4.
        s(&["component", "edit", "mitayi/c17", "--value", "100 pF"]),
        s(&["component", "edit", "mitayi/c18", "--value", "100 pF"]),
        // 5.
        s(&[
            "board",
            "via",
            "add",
            board,
            "--net",
            "n_r5_2",
            "--at",
            "13,11.470996",
            "--id",
            "stubv",
            // A seeded fault: the via sits by the pair's other half and
            // JP6, errors #1565's guard refuses without this.
            "--allow-errors",
        ]),
        s(&[
            "board",
            "track",
            "add",
            board,
            "--net",
            "n_r5_2",
            "--layer",
            "bottom",
            "--path",
            "13,11.470996",
            "13,15.5",
            "--id",
            "stub",
            "--allow-errors",
        ]),
        // 7.
        s(&[
            "libcomp",
            "create",
            "MIC5219 adjustable",
            "--id",
            "mic5219_adj",
            "--symbol",
            "mic5219_adj",
            "--prefix",
            "U",
            "--value",
            "MIC5219YM5",
            "--footprint",
            "sot23_5",
            "--category",
            "regulator",
            "--param",
            "reference_voltage=1.242 V",
        ]),
        s(&["component", "edit", "mitayi/u2", "--of", "mic5219_adj"]),
        s(&[
            "component",
            "add",
            "mitayi",
            "--of",
            "r_10k",
            "--id",
            "r21",
            "--refdes",
            "R21",
        ]),
        s(&["connect", "mitayi/r21/1", "N_C16_1"]),
        s(&["connect", "mitayi/r21/2", "rail:+3V3"]),
        s(&[
            "component",
            "add",
            "mitayi",
            "--of",
            "r_10k",
            "--id",
            "r22",
            "--refdes",
            "R22",
        ]),
        s(&["connect", "mitayi/r22/1", "N_C16_1"]),
        s(&["connect", "mitayi/r22/2", "rail:GND"]),
        // 8.
        // 15.A: a seeded fault: C11 on J4 (drc_courtyard_overlap)
        s(&[
            "board",
            "place",
            board,
            "C11",
            "--at",
            "50,20",
            "--allow-errors",
        ]),
    ]
}
