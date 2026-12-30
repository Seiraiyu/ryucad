//! A KiCad 9 project written for tests (ryueda 11.B's bars and fuzz
//! seeds): `sheets` placements of one sheet file, each a chain of `parts`
//! resistors (pin 2 of each on pin 1 of the next, ten to a column, columns
//! joined by a wire), its first pin on hierarchical label `IN` (global
//! `VIN` at the root) and its last on global `GND`; and a two-layer board
//! with a 0402 footprint per occurrence and a track for every link of every
//! chain. Our own files, in KiCad's format; the same bytes every time.
//! Its designators are hidden (16.B): at this pitch KiCad's 1 mm text lies
//! on its neighbours' pads, about 40k silk findings a bar would time
//! instead of an import.

#![allow(dead_code)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const LIB: &str = r#"(lib_symbols
    (symbol "Device:R" (pin_numbers (hide yes)) (pin_names (offset 0)) (exclude_from_sim no) (in_bom yes) (on_board yes)
      (property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
      (property "Value" "R" (at 0 0 90) (effects (font (size 1.27 1.27))))
      (property "Footprint" "" (at -1.778 0 90) (effects (font (size 1.27 1.27)) (hide yes)))
      (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
      (symbol "R_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))))"#;

/// Millimetres as KiCad writes them: four decimals at most, no float
/// residue (`33.02`, not `33.019999999999996`).
fn mm(v: f64) -> String {
    let t = format!("{:.4}", v);
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-" {
        "0".into()
    } else {
        t.to_owned()
    }
}

/// A UUID of `kind` and number `n`.
fn uuid(kind: u32, n: usize) -> String {
    format!("{kind:08x}-0000-4000-8000-{n:012x}")
}

/// Where chain part `i` stands on the sheet (mm, KiCad's y down).
fn at(i: usize) -> (f64, f64) {
    let (col, row) = (i / 10, i % 10);
    (25.4 + 12.7 * col as f64, 25.4 + 7.62 * row as f64)
}

/// A part's designator under sheet `k`.
fn refdes(k: usize, i: usize) -> String {
    format!("R{}", k * 1000 + i + 1)
}

/// The cell: the chain, its labels and the wires between columns.
fn cell(sheets: usize, parts: usize) -> String {
    let mut s = format!(
        "(kicad_sch (version 20250114) (generator \"eeschema\") (generator_version \"9.0\") (uuid \"{}\") (paper \"A3\")\n  {LIB}\n",
        uuid(2, 0)
    );
    for i in 0..parts {
        let (xf, yf) = at(i);
        let (x, y) = (mm(xf), mm(yf));
        let mut inst = String::new();
        for k in 0..sheets {
            let _ = write!(
                inst,
                "(path \"/{}/{}\" (reference \"{}\") (unit 1))",
                uuid(1, 0),
                uuid(3, k),
                refdes(k, i)
            );
        }
        let _ = writeln!(
            s,
            "  (symbol (lib_id \"Device:R\") (at {x} {y} 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid \"{u}\")\n    (property \"Reference\" \"R?\" (at {rx} {y} 90) (effects (font (size 1.27 1.27))))\n    (property \"Value\" \"10k\" (at {x} {y} 90) (effects (font (size 1.27 1.27))))\n    (property \"Footprint\" \"Resistor_SMD:R_0402_1005Metric\" (at {x} {y} 0) (effects (font (size 1.27 1.27)) (hide yes)))\n    (pin \"1\" (uuid \"{p1}\")) (pin \"2\" (uuid \"{p2}\"))\n    (instances (project \"gen\" {inst})))",
            u = uuid(4, i),
            rx = mm(xf + 2.032),
            p1 = uuid(5, 2 * i),
            p2 = uuid(5, 2 * i + 1),
        );
        // A column's last pin 2 wired to the next column's first pin 1.
        if i % 10 == 9 && i + 1 < parts {
            let (nx, ny) = at(i + 1);
            let _ = writeln!(
                s,
                "  (wire (pts (xy {x} {}) (xy {} {})) (stroke (width 0) (type default)) (uuid \"{}\"))",
                mm(yf + 3.81),
                mm(nx),
                mm(ny - 3.81),
                uuid(6, i)
            );
        }
    }
    let (x0, y0) = at(0);
    let (xl, yl) = at(parts - 1);
    let (x0, xl) = (mm(x0), mm(xl));
    let _ = writeln!(
        s,
        "  (hierarchical_label \"IN\" (shape input) (at {x0} {} 90) (effects (font (size 1.27 1.27))) (uuid \"{}\"))",
        mm(y0 - 3.81),
        uuid(7, 0)
    );
    let _ = writeln!(
        s,
        "  (global_label \"GND\" (shape passive) (at {xl} {} 270) (effects (font (size 1.27 1.27))) (uuid \"{}\"))",
        mm(yl + 3.81),
        uuid(7, 1)
    );
    s.push_str(")\n");
    s
}

/// The root: the cell placed `sheets` times, each IN on global VIN.
fn root(sheets: usize) -> String {
    let mut s = format!(
        "(kicad_sch (version 20250114) (generator \"eeschema\") (generator_version \"9.0\") (uuid \"{}\") (paper \"A3\")\n  {LIB}\n",
        uuid(1, 0)
    );
    for k in 0..sheets {
        let (xf, yf) = (25.4 + 30.48 * (k % 8) as f64, 25.4 + 25.4 * (k / 8) as f64);
        let (x, y, py) = (mm(xf), mm(yf), mm(yf + 5.08));
        let _ = writeln!(
            s,
            "  (sheet (at {x} {y}) (size 20.32 10.16) (uuid \"{u}\")\n    (property \"Sheetname\" \"S{k}\" (at {x} {} 0) (effects (font (size 1.27 1.27))))\n    (property \"Sheetfile\" \"cell.kicad_sch\" (at {x} {} 0) (effects (font (size 1.27 1.27))))\n    (pin \"IN\" input (at {x} {py} 180) (uuid \"{pu}\") (effects (font (size 1.27 1.27)))))\n  (global_label \"VIN\" (shape input) (at {x} {py} 180) (effects (font (size 1.27 1.27))) (uuid \"{gu}\"))",
            mm(yf - 0.7),
            mm(yf + 10.9),
            u = uuid(3, k),
            pu = uuid(8, k),
            gu = uuid(9, k),
        );
    }
    s.push_str(")\n");
    s
}

/// The board's net of chain node `n` of sheet `k` (node 0 is VIN, node
/// `parts` GND).
fn net_name(k: usize, n: usize, parts: usize) -> String {
    match n {
        0 => "VIN".into(),
        n if n == parts => "GND".into(),
        n => format!("/S{k}/N{n}"),
    }
}

/// The board: a footprint per occurrence, fifty to a row, 2 mm apart, and
/// a track for every link of every chain.
fn board(sheets: usize, parts: usize) -> String {
    let mut nets: Vec<String> = vec!["VIN".into(), "GND".into()];
    for k in 0..sheets {
        for n in 1..parts {
            nets.push(net_name(k, n, parts));
        }
    }
    let num = |name: &str| nets.iter().position(|x| x == name).unwrap() + 1;
    let place = |k: usize, i: usize| {
        let j = k * parts + i;
        (10.0 + 2.0 * (j % 50) as f64, 10.0 + 2.0 * (j / 50) as f64)
    };
    let rows = (sheets * parts).div_ceil(50);
    let (w, h) = (20.0 + 2.0 * 50.0, 20.0 + 2.0 * rows as f64);
    let mut s = String::from(
        "(kicad_pcb (version 20241229) (generator \"pcbnew\") (generator_version \"9.0\")\n  (general (thickness 1.6) (legacy_teardrops no))\n  (paper \"A3\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user) (5 \"F.SilkS\" user \"F.Silkscreen\") (49 \"F.Fab\" user) (31 \"F.CrtYd\" user \"F.Courtyard\"))\n  (setup (pad_to_mask_clearance 0))\n  (net 0 \"\")\n",
    );
    for (i, n) in nets.iter().enumerate() {
        let _ = writeln!(s, "  (net {} \"{n}\")", i + 1);
    }
    for k in 0..sheets {
        for i in 0..parts {
            let (xf, yf) = place(k, i);
            let (x, y) = (mm(xf), mm(yf));
            let (n1, n2) = (net_name(k, i, parts), net_name(k, i + 1, parts));
            let _ = writeln!(
                s,
                "  (footprint \"Resistor_SMD:R_0402_1005Metric\" (layer \"F.Cu\") (uuid \"{u}\") (at {x} {y})\n    (property \"Reference\" \"{r}\" (at 0 -1.17 0) (layer \"F.SilkS\") (hide yes) (uuid \"{ru}\") (effects (font (size 1 1) (thickness 0.15))))\n    (property \"Value\" \"10k\" (at 0 1.17 0) (layer \"F.Fab\") (uuid \"{vu}\") (effects (font (size 1 1) (thickness 0.15))))\n    (path \"/{sk}/{sym}\") (sheetname \"/S{k}/\") (sheetfile \"cell.kicad_sch\") (attr smd)\n    (fp_rect (start -0.93 -0.47) (end 0.93 0.47) (stroke (width 0.05) (type solid)) (layer \"F.CrtYd\") (uuid \"{cu}\"))\n    (pad \"1\" smd roundrect (at -0.48 0) (size 0.56 0.62) (layers \"F.Cu\" \"F.Mask\" \"F.Paste\") (roundrect_rratio 0.25) (net {a} \"{n1}\") (uuid \"{pa}\"))\n    (pad \"2\" smd roundrect (at 0.48 0) (size 0.56 0.62) (layers \"F.Cu\" \"F.Mask\" \"F.Paste\") (roundrect_rratio 0.25) (net {b} \"{n2}\") (uuid \"{pb}\")))",
                u = uuid(10, k * parts + i),
                r = refdes(k, i),
                ru = uuid(11, k * parts + i),
                vu = uuid(12, k * parts + i),
                cu = uuid(13, k * parts + i),
                sk = uuid(3, k),
                sym = uuid(4, i),
                a = num(&n1),
                b = num(&n2),
                pa = uuid(14, 2 * (k * parts + i)),
                pb = uuid(14, 2 * (k * parts + i) + 1),
            );
        }
    }
    for k in 0..sheets {
        for i in 0..parts - 1 {
            let (x, y) = place(k, i);
            let (nx, ny) = place(k, i + 1);
            let _ = writeln!(
                s,
                "  (segment (start {} {}) (end {} {}) (width 0.2) (layer \"F.Cu\") (net {}) (uuid \"{}\"))",
                mm(x + 0.48),
                mm(y),
                mm(nx - 0.48),
                mm(ny),
                num(&net_name(k, i + 1, parts)),
                uuid(15, k * parts + i)
            );
        }
    }
    let _ = writeln!(
        s,
        "  (gr_rect (start 0 0) (end {} {}) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"{}\"))\n)",
        mm(w),
        mm(h),
        uuid(16, 0)
    );
    s
}

/// The project in `dir`: `gen.kicad_pro`, `gen.kicad_sch`, `cell.kicad_sch`
/// and `gen.kicad_pcb`. Gives the `.kicad_pro`'s path.
pub fn write(dir: &Path, sheets: usize, parts: usize) -> PathBuf {
    write_with(dir, sheets, parts, Shown::Hidden)
}

/// What the board's silk shows of each footprint's `Reference`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// Hidden, as [`write`] leaves it: the board carries few findings.
    Hidden,
    /// Shown: each designator is silk, and the dense rows overlap one
    /// another and their pads, so the board carries tens of thousands of
    /// silk findings (ryueda 23.E's dense bar, #1769).
    Designators,
}

/// [`write`], with the designators' silk as `shown` says.
pub fn write_with(dir: &Path, sheets: usize, parts: usize, shown: Shown) -> PathBuf {
    assert!(sheets >= 1 && parts >= 2);
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("gen.kicad_pro"),
        r#"{"board": {"design_settings": {"rules": {"min_track_width": 0.15, "min_clearance": 0.15}}}, "net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "via_diameter": 0.6, "via_drill": 0.3}]}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("gen.kicad_sch"), root(sheets)).unwrap();
    std::fs::write(dir.join("cell.kicad_sch"), cell(sheets, parts)).unwrap();
    let mut pcb = board(sheets, parts);
    if shown == Shown::Designators {
        // Wide ones: at 1 mm ryueda's font no longer runs far enough into
        // the neighbours for as many findings (#2190).
        pcb = pcb
            .lines()
            .map(|l| {
                if l.contains("(property \"Reference\"") {
                    l.replace("(layer \"F.SilkS\") (hide yes)", "(layer \"F.SilkS\")")
                        .replacen("(size 1 1)", "(size 1 1.6)", 1)
                } else {
                    l.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    std::fs::write(dir.join("gen.kicad_pcb"), pcb).unwrap();
    dir.join("gen.kicad_pro")
}

/// The value in `cell.kicad_sch` the bars change: the first part's.
pub const FIRST_VALUE: &str = "(property \"Value\" \"10k\"";
