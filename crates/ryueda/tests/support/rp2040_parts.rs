//! The RP2040 (`rp2040.rs`) made ready for a board (ryueda 8.D):
//! footprints for its parts, its USB lines paired at 90 Ω and its QSPI
//! nets in a class, applied after `rp2040::script()` so the schematic
//! corpus doesn't move. The pads are KiCad 9.0.9's footprint library's
//! (`scripts/fetch-kicad.sh`, CC-BY-SA 4.0 with KiCad's library
//! exception, named in NOTICE; no KiCad file is committed), transcribed
//! in micrometres with y up (KiCad's y points down, so its y's are
//! negated). Each footprint names its library and file. Paste-only
//! windows and graphics are left out. One departure: the USB-C
//! receptacle's four outer GND pads are 20 µm shorter on its pegs' side,
//! to keep jlc-4l's hole clearance (see `usb_c_4105`).

#![allow(dead_code)]

use serde_json::json;

/// A pad's kind as transcribed.
#[derive(Clone, Copy)]
pub enum K {
    /// SMD, roundrect at KiCad's ratio (ppm), or 0 for a rect.
    Smd(i64),
    /// SMD circle.
    SmdRound,
    /// SMD on copper and mask only (no paste): exposed pads, jumpers.
    SmdNoPaste,
    /// Plated through, round drill (µm); the pad round, or rect for pin 1.
    Th { drill: i64, rect: bool },
    /// Plated through, oval pad, slot (µm).
    Slot { w: i64, h: i64 },
    /// Unplated hole (µm); no number.
    Npth { drill: i64 },
}

/// `(number, kind, x, y, w, h)` in µm, y up.
pub type P = (&'static str, K, i64, i64, i64, i64);

fn pad(p: &P) -> serde_json::Value {
    let (number, kind, x, y, w, h) = *p;
    let um = 1_000;
    let smd = |layers: &[&str]| json!({"kind": "smd", "layers": layers});
    let mut v = match kind {
        K::Smd(0) => {
            let mut v = smd(&["copper.top", "mask.top", "paste.top"]);
            v["shape"] = json!({"type": "rect"});
            v
        }
        K::Smd(r) => {
            let mut v = smd(&["copper.top", "mask.top", "paste.top"]);
            v["shape"] = json!({"type": "roundrect", "ratio_ppm": r});
            v
        }
        K::SmdRound => {
            let mut v = smd(&["copper.top", "mask.top"]);
            v["shape"] = json!({"type": "circle"});
            v
        }
        K::SmdNoPaste => {
            let mut v = smd(&["copper.top", "mask.top"]);
            v["shape"] = json!({"type": "rect"});
            v
        }
        K::Th { drill, rect } => json!({
            "kind": "through",
            "shape": {"type": if rect { "rect" } else { "circle" }},
            "drill": {"shape": "round", "diameter_nm": drill * um},
            "layers": ["copper.all", "mask.top", "mask.bottom"],
        }),
        K::Slot { w: sw, h: sh } => json!({
            "kind": "through",
            "shape": {"type": "oval"},
            "drill": {"shape": "slot", "size": [sw * um, sh * um]},
            "layers": ["copper.all", "mask.top", "mask.bottom"],
        }),
        K::Npth { drill } => json!({
            "kind": "npth",
            "shape": {"type": "circle"},
            "drill": {"shape": "round", "diameter_nm": drill * um},
            "layers": ["mask.top", "mask.bottom"],
        }),
    };
    if !matches!(kind, K::Npth { .. }) {
        v["number"] = json!(number);
    }
    v["at"] = json!([x * um, y * um]);
    v["size"] = json!([w * um, h * um]);
    v
}

/// A footprint's file: its pads, a courtyard 250 µm round them, and the
/// reference on the silk above, as `breakout::footprint` draws them.
fn footprint(name: &str, pads: &[P]) -> String {
    let um = 1_000;
    let mut list = serde_json::Map::new();
    for (i, p) in pads.iter().enumerate() {
        list.insert(format!("p{}", i + 1), pad(p));
    }
    let x0 = pads.iter().map(|p| p.2 - p.4 / 2).min().unwrap() - 250;
    let x1 = pads.iter().map(|p| p.2 + p.4 / 2).max().unwrap() + 250;
    let y0 = pads.iter().map(|p| p.3 - p.5 / 2).min().unwrap() - 250;
    let y1 = pads.iter().map(|p| p.3 + p.5 / 2).max().unwrap() + 250;
    let through = pads.iter().any(|p| matches!(p.1, K::Th { .. }))
        && pads.iter().all(|p| matches!(p.1, K::Th { .. }));
    let v = json!({
        "kind": "ryueda.footprint", "format": 1, "name": name,
        "mount": if through { "through" } else { "smd" },
        "pads": list,
        "graphics": {"g1": {"layer": "courtyard.top", "type": "rect",
            "start": [x0 * um, y1 * um], "end": [x1 * um, y0 * um], "width_nm": 50_000}},
        "fields": {"reference": {"layer": "silk.top", "at": [(x0 + x1) / 2 * um, (y1 + 700) * um],
            "size_nm": [1_000_000, 1_000_000], "thickness_nm": 150_000}},
    });
    ryueda::canonical::to_string(&v)
}

const RR: K = K::Smd(250_000);

/// Package_DFN_QFN: QFN-56-1EP_7x7mm_P0.4mm_EP3.2x3.2mm. Pins 1-14 down
/// the left from (-3438, 2600), 15-28 along the bottom from (-2600,
/// -3438), 29-42 up the right from (3438, -2600), 43-56 along the top
/// from (2600, 3438), 400 µm apart, 875 × 200 (200 × 875 on the top and
/// bottom), roundrect 0.25; the exposed pad 57, 3200 square, copper and
/// mask only (KiCad pastes it through four windows, left out).
fn qfn56() -> Vec<P> {
    const N: [&str; 57] = [
        "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
        "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31",
        "32", "33", "34", "35", "36", "37", "38", "39", "40", "41", "42", "43", "44", "45", "46",
        "47", "48", "49", "50", "51", "52", "53", "54", "55", "56", "57",
    ];
    let mut out = Vec::new();
    for i in 0..14 {
        let d = 2_600 - 400 * i as i64;
        out.push((N[i], RR, -3_438, d, 875, 200));
        out.push((N[14 + i], RR, -d, -3_438, 200, 875));
        out.push((N[28 + i], RR, 3_438, -d, 875, 200));
        out.push((N[42 + i], RR, d, 3_438, 200, 875));
    }
    out.sort_by_key(|p| p.0.parse::<u32>().unwrap());
    out.push((N[56], K::SmdNoPaste, 0, 0, 3_200, 3_200));
    out
}

fn header(n: usize, cols: usize) -> Vec<P> {
    // Connector_PinHeader_2.54mm: PinHeader_1x<n>/2x<n/2>_P2.54mm_Vertical:
    // pin 1 rect at the origin, the rest round, 1700 pads on 1.0 mm drills,
    // numbered across then down.
    const N: [&str; 20] = [
        "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
        "17", "18", "19", "20",
    ];
    (0..n)
        .map(|i| {
            let (c, r) = ((i % cols) as i64, (i / cols) as i64);
            (
                N[i],
                K::Th {
                    drill: 1_000,
                    rect: i == 0,
                },
                c * 2_540,
                -r * 2_540,
                1_700,
                1_700,
            )
        })
        .collect()
}

/// `(id, KiCad library:file, pads)`.
pub fn tables() -> Vec<(&'static str, &'static str, Vec<P>)> {
    let two = |a: i64, w: i64, h: i64, k: K| vec![("1", k, -a, 0, w, h), ("2", k, a, 0, w, h)];
    vec![
        (
            "r_0402",
            "Resistor_SMD:R_0402_1005Metric",
            two(510, 540, 640, RR),
        ),
        (
            "c_0402",
            "Capacitor_SMD:C_0402_1005Metric",
            two(480, 560, 620, RR),
        ),
        (
            "c_0603",
            "Capacitor_SMD:C_0603_1608Metric",
            two(775, 900, 950, RR),
        ),
        (
            "led_0603",
            "LED_SMD:LED_0603_1608Metric",
            two(788, 875, 950, RR),
        ),
        ("d_sod323", "Diode_SMD:D_SOD-323", two(1_050, 600, 450, RR)),
        (
            "sj2",
            "Jumper:SolderJumper-2_P1.3mm_Open_Pad1.0x1.5mm",
            two(650, 1_000, 1_500, K::SmdNoPaste),
        ),
        (
            "sj3",
            "Jumper:SolderJumper-3_P1.3mm_Open_Pad1.0x1.5mm",
            vec![
                ("1", K::SmdNoPaste, -1_300, 0, 1_000, 1_500),
                ("2", K::SmdNoPaste, 0, 0, 1_000, 1_500),
                ("3", K::SmdNoPaste, 1_300, 0, 1_000, 1_500),
            ],
        ),
        (
            "tp_d1",
            "TestPoint:TestPoint_Pad_D1.0mm",
            vec![("1", K::SmdRound, 0, 0, 1_000, 1_000)],
        ),
        (
            "sw_tl3342",
            "Button_Switch_SMD:SW_SPST_TL3342",
            vec![
                ("1", K::Smd(0), -3_150, 1_900, 1_700, 1_000),
                ("1", K::Smd(0), 3_150, 1_900, 1_700, 1_000),
                ("2", K::Smd(0), -3_150, -1_900, 1_700, 1_000),
                ("2", K::Smd(0), 3_150, -1_900, 1_700, 1_000),
            ],
        ),
        (
            "sot23_5",
            "Package_TO_SOT_SMD:SOT-23-5",
            vec![
                ("1", RR, -1_138, 950, 1_325, 600),
                ("2", RR, -1_138, 0, 1_325, 600),
                ("3", RR, -1_138, -950, 1_325, 600),
                ("4", RR, 1_138, -950, 1_325, 600),
                ("5", RR, 1_138, 950, 1_325, 600),
            ],
        ),
        (
            "soic8_5_3",
            "Package_SO:SOIC-8_5.3x5.3mm_P1.27mm",
            vec![
                ("1", RR, -3_588, 1_905, 1_625, 650),
                ("2", RR, -3_588, 635, 1_625, 650),
                ("3", RR, -3_588, -635, 1_625, 650),
                ("4", RR, -3_588, -1_905, 1_625, 650),
                ("5", RR, 3_588, -1_905, 1_625, 650),
                ("6", RR, 3_588, -635, 1_625, 650),
                ("7", RR, 3_588, 635, 1_625, 650),
                ("8", RR, 3_588, 1_905, 1_625, 650),
            ],
        ),
        (
            "xtal_3225",
            "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm",
            vec![
                ("1", K::Smd(208_333), -1_100, -850, 1_400, 1_200),
                ("2", K::Smd(208_333), 1_100, -850, 1_400, 1_200),
                ("3", K::Smd(208_333), 1_100, 850, 1_400, 1_200),
                ("4", K::Smd(208_333), -1_100, 850, 1_400, 1_200),
            ],
        ),
        (
            "qfn56",
            "Package_DFN_QFN:QFN-56-1EP_7x7mm_P0.4mm_EP3.2x3.2mm",
            qfn56(),
        ),
        (
            "usb_c_4105",
            "Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal",
            vec![
                ("", K::Npth { drill: 650 }, -2_890, 2_605, 650, 650),
                ("", K::Npth { drill: 650 }, 2_890, 2_605, 650, 650),
                // Departs from KiCad's: A1, A12, B1 and B12 are 20 µm shorter
                // on the pegs' side (1150 → 1130 µm, centre 3680 → 3690,
                // the outer edge kept), so their rounded corners keep
                // jlc-4l's 200 µm from the pegs' holes: 213.8 µm against
                // KiCad's 194.4 µm (ryueda 8.D; the owner: "a drc is a
                // drc", so the footprint passes and DRC isn't relaxed).
                ("A1", RR, -3_200, 3_690, 600, 1_130),
                ("A4", RR, -2_400, 3_680, 600, 1_150),
                ("A5", RR, -1_250, 3_680, 300, 1_150),
                ("A6", RR, -250, 3_680, 300, 1_150),
                ("A7", RR, 250, 3_680, 300, 1_150),
                ("A8", RR, 1_250, 3_680, 300, 1_150),
                ("A9", RR, 2_400, 3_680, 600, 1_150),
                ("A12", RR, 3_200, 3_690, 600, 1_130),
                ("B1", RR, 3_200, 3_690, 600, 1_130),
                ("B4", RR, 2_400, 3_680, 600, 1_150),
                ("B5", RR, 1_750, 3_680, 300, 1_150),
                ("B6", RR, 750, 3_680, 300, 1_150),
                ("B7", RR, -750, 3_680, 300, 1_150),
                ("B8", RR, -1_750, 3_680, 300, 1_150),
                ("B9", RR, -2_400, 3_680, 600, 1_150),
                ("B12", RR, -3_200, 3_690, 600, 1_130),
                (
                    "S1",
                    K::Slot { w: 600, h: 1_700 },
                    -4_320,
                    3_105,
                    1_000,
                    2_100,
                ),
                (
                    "S1",
                    K::Slot { w: 600, h: 1_400 },
                    -4_320,
                    -1_075,
                    1_000,
                    1_800,
                ),
                (
                    "S1",
                    K::Slot { w: 600, h: 1_700 },
                    4_320,
                    3_105,
                    1_000,
                    2_100,
                ),
                (
                    "S1",
                    K::Slot { w: 600, h: 1_400 },
                    4_320,
                    -1_075,
                    1_000,
                    1_800,
                ),
            ],
        ),
        (
            "usb_micro_105017",
            "Connector_USB:USB_Micro-B_Molex-105017-0001",
            vec![
                ("1", K::Smd(0), -1_300, 1_462, 400, 1_350),
                ("2", K::Smd(0), -650, 1_462, 400, 1_350),
                ("3", K::Smd(0), 0, 1_462, 400, 1_350),
                ("4", K::Smd(0), 650, 1_462, 400, 1_350),
                ("5", K::Smd(0), 1_300, 1_462, 400, 1_350),
                (
                    "6",
                    K::Slot { w: 600, h: 1_300 },
                    -3_500,
                    -1_238,
                    1_200,
                    1_900,
                ),
                ("6", K::SmdNoPaste, -2_900, -1_238, 1_200, 1_900),
                (
                    "6",
                    K::Th {
                        drill: 850,
                        rect: false,
                    },
                    -2_500,
                    1_462,
                    1_450,
                    1_450,
                ),
                ("6", K::Smd(0), -1_000, -1_238, 1_500, 1_900),
                ("6", K::Smd(0), 1_000, -1_238, 1_500, 1_900),
                (
                    "6",
                    K::Th {
                        drill: 850,
                        rect: false,
                    },
                    2_500,
                    1_462,
                    1_450,
                    1_450,
                ),
                ("6", K::SmdNoPaste, 2_900, -1_238, 1_200, 1_900),
                (
                    "6",
                    K::Slot { w: 600, h: 1_300 },
                    3_500,
                    -1_238,
                    1_200,
                    1_900,
                ),
            ],
        ),
        (
            "header_1x20",
            "Connector_PinHeader_2.54mm:PinHeader_1x20_P2.54mm_Vertical",
            header(20, 1),
        ),
        (
            "header_2x04",
            "Connector_PinHeader_2.54mm:PinHeader_2x04_P2.54mm_Vertical",
            header(8, 2),
        ),
        (
            "header_1x03",
            "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical",
            header(3, 1),
        ),
    ]
}

/// `text` with the correction measured for KiCad footprint `kicad` in
/// JLC's viewer, if one was (ryueda 23.F; as `breakout::corrected`).
fn corrected(text: String, kicad: &str) -> String {
    match ryueda::board::assembly::measured("jlc", kicad) {
        Some(mdeg) => {
            let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
            v["assembly"] = json!({"rotation_mdeg": {"jlc": mdeg}});
            v["format"] = json!(6);
            ryueda::canonical::to_string(&v)
        }
        None => text,
    }
}

/// The footprints' files, by path within the project.
pub fn footprints() -> Vec<(String, String)> {
    tables()
        .into_iter()
        .map(|(id, kicad, pads)| {
            let name = kicad.rsplit(':').next().unwrap();
            (
                format!("library/footprints/{id}.json"),
                corrected(footprint(name, &pads), kicad),
            )
        })
        .collect()
}

/// Connector:Tag-Connect_TC2030-IDC-FP_2x03_P1.27mm_Vertical, the legged
/// TC2030 (ryueda 17.D's round, design 1358): contact pads 1-6, 787 µm
/// circles on the top copper and mask (KiCad's `connect` pads: no paste),
/// 1270 µm apart in two rows 1270 µm apart; four 2375 µm leg holes and
/// three 991 µm alignment holes, unplated. KiCad's sizes are 0.7874,
/// 2.3749 and 0.9906 mm, rounded to the micrometre as every pad here is.
/// In KiCad's order, y negated.
pub fn tc2030() -> Vec<P> {
    let leg = K::Npth { drill: 2_375 };
    let pin = K::Npth { drill: 991 };
    let c = K::SmdRound;
    vec![
        ("", leg, -2_540, 2_540, 2_375, 2_375),
        ("", pin, -2_540, 0, 991, 991),
        ("", leg, -2_540, -2_540, 2_375, 2_375),
        ("", leg, 635, 2_540, 2_375, 2_375),
        ("", leg, 635, -2_540, 2_375, 2_375),
        ("", pin, 2_540, 1_016, 991, 991),
        ("", pin, 2_540, -1_016, 991, 991),
        ("1", c, -1_270, -635, 787, 787),
        ("2", c, -1_270, 635, 787, 787),
        ("3", c, 0, -635, 787, 787),
        ("4", c, 0, 635, 787, 787),
        ("5", c, 1_270, -635, 787, 787),
        ("6", c, 1_270, 635, 787, 787),
    ]
}

/// The TC2030's file, by path within the project: [`tc2030`]'s pads, the
/// courtyard and reference as every footprint here has them, and KiCad's
/// keepout over the contact pads' centres (no vias, no pours, on the top
/// copper). Not in [`footprints`], so the RP2040 of 8.D keeps its files.
pub fn tag_connect_footprint() -> (String, String) {
    let um = 1_000;
    let name = "Tag-Connect_TC2030-IDC-FP_2x03_P1.27mm_Vertical";
    let mut v: serde_json::Value = serde_json::from_str(&footprint(name, &tc2030())).unwrap();
    v["keepouts"] = json!({"k1": {
        "polygon": [[1_270 * um, 635 * um], [-1_270 * um, 635 * um],
                    [-1_270 * um, -635 * um], [1_270 * um, -635 * um]],
        "keeps": ["vias", "pours"],
        "layers": ["copper.top"],
    }});
    (
        "library/footprints/tc2030_idc_fp.json".to_owned(),
        ryueda::canonical::to_string(&v),
    )
}

/// J11, the TC2030 Tag-Connect (ryueda 17.D's round), after
/// `rp2040::script()` and [`script`]: a six-pin connector symbol, its
/// library component on [`tag_connect_footprint`], and J11 in block
/// `mitayi`, wired as Tag-Connect's Cortex pinout (TC2030-CTX: VCC,
/// SWDIO, nRESET, SWCLK, GND, SWO), the RP2040's reset being RUN and SWO
/// having no pin, so pin 6 is not connected.
pub fn tag_connect() -> Vec<Vec<String>> {
    let symbol = super::draw::connector(6);
    let mut out = vec![
        args(&[
            "symbol",
            "create",
            "Conn_01x06",
            "--id",
            "conn6",
            "--units",
            "1",
            "--ops",
            &symbol,
        ]),
        args(&[
            "libcomp",
            "create",
            "conn6 TC2030",
            "--id",
            "conn6_tc2030",
            "--symbol",
            "conn6",
            "--prefix",
            "J",
            "--value",
            "TC2030",
        ]),
        args(&[
            "libcomp",
            "edit",
            "conn6_tc2030",
            "--footprint",
            "tc2030_idc_fp",
        ]),
        args(&[
            "component",
            "add",
            "mitayi",
            "--of",
            "conn6_tc2030",
            "--id",
            "j11",
            "--refdes",
            "J11",
        ]),
    ];
    for (pin, net) in [
        ("1", "rail:+3V3"),
        ("2", "SWDIO"),
        ("3", "RUN"),
        ("4", "SWCLK"),
        ("5", "rail:GND"),
    ] {
        out.push(args(&["connect", &format!("mitayi/j11/{pin}"), net]));
    }
    out.push(args(&["nc", "mitayi/j11/6"]));
    out
}

/// Where J11 sits for 17.D's round, after `rp2040_board::placed()`, and
/// the parts moved to make room for it (plan 17.D, Task 3, the
/// coxswain's option 1): J11 on the bottom at (16, 8.5) mm, 180°, its
/// legs and alignment holes, through every layer, 0.6 to 1.3 mm from U3's
/// QSPI pins 51-56 and U1's pins 5-7. 8.D's board has no legal place for
/// it: U1's right-hand pads and U3's left-hand ones are about 2 mm apart,
/// and J11's holes span 7.5 mm; scans of 612 places round the QSPI path
/// and 990 over the board's middle found none. So U1 (the flash) goes to
/// the bottom at (7, 5), 180°, the nearest legal place a whole-board scan
/// found for it, C1 and R2 (held `near U1/8` and `near U1/1`) over those
/// pins on the top, and six small parts round J11 move to the nearest
/// legal place to where they stood. Every move checked by DRC: the board then
/// has nothing but open nets. 16.B: the designators these moves leave on
/// pads, under parts or reading the wrong way go to the first of DRC's
/// fixes, one at a time, each checked again.
pub fn tag_connect_placed() -> Vec<Vec<String>> {
    let designator = |r: &str, at: &str, rot: &str| {
        args(&[
            "board",
            "place",
            "pico",
            r,
            "--ref-at",
            at,
            "--ref-rotation",
            rot,
        ])
    };
    let place = |r: &str, side: &str, at: &str, rot: &str| {
        args(&[
            "board",
            "place",
            "pico",
            r,
            "--side",
            side,
            "--at",
            at,
            "--rotation",
            rot,
            // 15.A: a move between two legal boards (U1 away from C1 and
            // R2 until they follow it) adds errors the later moves settle.
            "--allow-errors",
        ])
    };
    vec![
        place("U1", "bottom", "7,5", "180"),
        place("R1", "bottom", "19.9,5.6", "270"),
        place("R2", "top", "3.41,3.3", "0"),
        place("C1", "top", "10.59,3.3", "0"),
        place("C5", "bottom", "22.2,8.2", "180"),
        place("C4", "bottom", "21.6,10", "90"),
        place("C11", "bottom", "19.1,13.5", "270"),
        place("JP6", "bottom", "9.9,10.2", "0"),
        place("R4", "bottom", "8.6,8.5", "180"),
        place("J11", "bottom", "16,8.5", "180"),
        designator("C1", "0,1.235001", "0"),
        designator("C5", "0,1.235001", "180"),
        designator("C6", "0,1.235001", "0"),
        designator("J8", "2.112501,1.425001", "0"),
        designator("JP6", "4.100001,0", "0"),
        designator("R3", "1.705001,0", "270"),
        designator("R4", "-4.1425,-2.995", "180"),
        designator("U1", "-5.8875,0", "180"),
        designator("J11", "-0.346,4.652001", "180"),
        designator("R5", "0,-1.245001", "0"),
        designator("U3", "0,-5.487501", "270"),
    ]
}

/// Each library component's footprint: `(libcomp, footprint)`.
const ASSIGNED: &[(&str, &str)] = &[
    ("c_0_1uf", "c_0402"),
    ("c_10uf", "c_0603"),
    ("c_1uf", "c_0402"),
    ("c_30pf", "c_0402"),
    ("c_470pf", "c_0402"),
    ("conn1_dm", "tp_d1"),
    ("conn1_dp", "tp_d1"),
    ("conn1_gnd", "tp_d1"),
    ("conn1_vbus", "tp_d1"),
    ("conn20_header_1", "header_1x20"),
    ("conn20_header_2", "header_1x20"),
    ("conn3_swd", "header_1x03"),
    ("conn8_exp8", "header_2x04"),
    ("cp_2_2uf", "c_0603"),
    ("jumper2_0r", "sj2"),
    ("jumper3_btn_sel", "sj3"),
    ("led_blue", "led_0603"),
    ("led_red", "led_0603"),
    ("mic5219_mic5219_3_3ym5", "sot23_5"),
    ("r_10k", "r_0402"),
    ("r_1k", "r_0402"),
    ("r_27r", "r_0402"),
    ("r_470r", "r_0402"),
    ("r_5_1k", "r_0402"),
    ("r_dnp", "r_0402"),
    ("rp2040_rp2040", "qfn56"),
    ("schottky_bs5817ws", "d_sod323"),
    ("sw_push_uk_b0273_sp25y", "sw_tl3342"),
    ("usb_c_usb_c_2_0", "usb_c_4105"),
    ("usb_micro_usb_b_micro", "usb_micro_105017"),
    ("w25q_w25q32jvssiq", "soic8_5_3"),
    ("xtal4_yic_12m20p2_xt324_10_10", "xtal_3225"),
];

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// After `rp2040::script()`: each library component given its footprint;
/// USB D+ and D- paired at 90 Ω on both sides of the series resistors R5
/// and R6 (D+ the `p` half); the QSPI flash's six nets in `qspi`, whose
/// numbers (its length match) are the board's rules, set by the round.
pub fn script() -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for (libcomp, fp) in ASSIGNED {
        out.push(args(&["libcomp", "edit", libcomp, "--footprint", fp]));
    }
    // The regulator's BP is a bypass pin its symbol calls an input: its
    // capacitor holds it (ryueda 18.E, sch_input_floating).
    out.push(args(&[
        "libcomp",
        "edit",
        "mic5219_mic5219_3_3ym5",
        "--pin-data",
        "BP=role:bypass",
    ]));
    for (p, n) in [("usb_dp", "usb_dm"), ("n_r5_2", "n_r6_2")] {
        out.push(args(&[
            "net",
            "edit",
            &format!("mitayi/{p}"),
            "--pair-with",
            n,
            "--polarity",
            "p",
            "--impedance",
            "90 Ohm",
        ]));
        out.push(args(&[
            "net",
            "edit",
            &format!("mitayi/{n}"),
            "--impedance",
            "90 Ohm",
        ]));
    }
    out.push(args(&[
        "class",
        "add",
        "QSPI",
        "--id",
        "qspi",
        "--description",
        "The flash's bus: matched in length",
    ]));
    for net in [
        "qspi_ss",
        "qspi_sclk",
        "qspi_sd0",
        "qspi_sd1",
        "qspi_sd2",
        "qspi_sd3",
    ] {
        out.push(args(&[
            "net",
            "edit",
            &format!("mitayi/{net}"),
            "--class",
            "qspi",
        ]));
    }
    out
}
