//! A seeded Capture-style EDIF 2 0 0 design (ryueda 11.E): pages of
//! chained resistors, each page's chain continuing on the next through a
//! net of one name (Capture's rule across pages), the last resistor on a
//! GND supply port, and, with `split`, an op-amp's two sections on the
//! first two pages with their power pins hidden.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub struct Spec {
    pub pages: usize,
    pub resistors: usize,
    pub split: bool,
}

const HEAD: &str = r#"(edif GEN
  (edifVersion 2 0 0)
  (edifLevel 0)
  (keywordMap (keywordLevel 0))
  (status (written (timeStamp 2026 12 7 12 0 0) (program "cap2edif" (version "ryueda tests' generator")) (dataOrigin "OrCAD Capture" (version "SPB 16.60"))))
  (library CAPSYM (edifLevel 0)
    (technology (numberDefinition (scale 1 (e 254 -6) (unit DISTANCE))))
    (cell GND (cellType GENERIC) (property CELLTYPE (string "pagePort"))
      (view GND (viewType GRAPHIC) (interface (symbol (figure POWEROBJECT (path (pointList (pt 0 0) (pt 20 0)))))))))
  (library MYLIB (edifLevel 0)
    (technology (numberDefinition (scale 1 (e 254 -6) (unit DISTANCE))))
    (cell RES (cellType GENERIC)
      (view RES_NORMAL (viewType SCHEMATIC)
        (interface
          (port &1 (designator "1") (property (rename TYPE "Type") (string "PAS")))
          (port &2 (designator "2") (property (rename TYPE "Type") (string "PAS")))
          (designator "R?")
          (symbol
            (portImplementation (name &1) (figure PIN (path (pointList (pt -10 0) (pt 0 0)))) (connectLocation (figure PARTBODY (dot (pt -10 0)))))
            (portImplementation (name &2) (figure PIN (path (pointList (pt 30 0) (pt 20 0)))) (connectLocation (figure PARTBODY (dot (pt 30 0)))))
            (figure PARTBODY (rectangle (pt 0 5) (pt 20 -5)))))))
    (cell OPAMP (cellType GENERIC)
      (property (rename NUMBER_DEVICES_IN_PACKAGE "Number devices in Package") (string "2"))
      (view OPAMP_NORMAL (viewType SCHEMATIC)
        (interface
          (port INP (designator "3") (property (rename TYPE "Type") (string "IN")))
          (port OUT (designator "1") (property (rename TYPE "Type") (string "OUT")))
          (port VP (designator "8") (property (rename NAME "Name") (string "VCC")) (property (rename TYPE "Type") (string "POWER")))
          (port VN (designator "4") (property (rename NAME "Name") (string "GND")) (property (rename TYPE "Type") (string "POWER")))
          (designator "U?")
          (symbol
            (portImplementation (name INP) (figure PIN (path (pointList (pt -20 0) (pt 0 0)))) (connectLocation (figure PARTBODY (dot (pt -20 0)))))
            (portImplementation (name OUT) (figure PIN (path (pointList (pt 60 0) (pt 40 0)))) (connectLocation (figure PARTBODY (dot (pt 60 0)))))
            (portImplementation (name VP) (figure PIN (path (pointList (pt 20 30) (pt 20 10)))) (connectLocation (figure PARTBODY (dot (pt 20 30)))))
            (portImplementation (name VN) (figure PIN (path (pointList (pt 20 -30) (pt 20 -10)))) (connectLocation (figure PARTBODY (dot (pt 20 -30))))))))))
"#;

/// The design written into `dir` as `gen.edf`, and its nets (each net's
/// pins as `designator.pin`; a rail as its pins too).
pub fn write(dir: &Path, spec: &Spec) -> (PathBuf, BTreeSet<BTreeSet<String>>) {
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut pages = String::new();
    let r = |page: usize, i: usize| page * spec.resistors + i + 1;
    for page in 0..spec.pages {
        let mut p = format!("        (page PAGE{}\n", page + 1);
        for i in 0..spec.resistors {
            let n = r(page, i);
            let orient = ["R0", "R90", "MX", "MXR90"][n % 4];
            p.push_str(&format!(
                "          (instance INS{n} (viewRef RES_NORMAL (cellRef RES (libraryRef MYLIB))) (designator (stringDisplay \"R{n}\")) (property (rename VALUE \"Value\") (string \"{n}K\")) (transform (orientation {orient}) (origin (pt {} {}))))\n",
                100 + 60 * (i % 10) as i64,
                -100 - 60 * (i / 10) as i64
            ));
        }
        // The chain within the page.
        for i in 0..spec.resistors.saturating_sub(1) {
            let name = format!("N{}_{i}", page + 1);
            p.push_str(&format!(
                "          (net {name} (joined (portRef &2 (instanceRef INS{})) (portRef &1 (instanceRef INS{}))))\n",
                r(page, i),
                r(page, i + 1)
            ));
            nets.entry(name).or_default().extend([
                format!("R{}.2", r(page, i)),
                format!("R{}.1", r(page, i + 1)),
            ]);
        }
        // Into the next page through a net of one name.
        if page > 0 {
            let name = format!("LINK{page}");
            p.push_str(&format!(
                "          (net {name} (joined (portRef &1 (instanceRef INS{}))))\n",
                r(page, 0)
            ));
            nets.entry(name)
                .or_default()
                .insert(format!("R{}.1", r(page, 0)));
        }
        if page + 1 < spec.pages {
            let name = format!("LINK{}", page + 1);
            p.push_str(&format!(
                "          (net {name} (joined (portRef &2 (instanceRef INS{}))))\n",
                r(page, spec.resistors - 1)
            ));
            nets.entry(name)
                .or_default()
                .insert(format!("R{}.2", r(page, spec.resistors - 1)));
        } else {
            p.push_str(&format!(
                "          (net GND (joined (portRef GND) (portRef &2 (instanceRef INS{}))))\n          (portImplementation GND (instance GND (viewRef GND (cellRef GND (libraryRef CAPSYM)))) (connectLocation (figure PARTBODY (dot (pt 0 0)))))\n",
                r(page, spec.resistors - 1)
            ));
            nets.entry("GND".into())
                .or_default()
                .insert(format!("R{}.2", r(page, spec.resistors - 1)));
        }
        if spec.split && page < 2 {
            let pos = page;
            let over = if pos == 1 {
                "(portInstance (name INP) (designator (stringDisplay \"5\"))) (portInstance (name OUT) (designator (stringDisplay \"7\")))"
            } else {
                ""
            };
            let letter = ['A', 'B'][pos];
            p.push_str(&format!(
                "          (instance U{letter} (viewRef OPAMP_NORMAL (cellRef OPAMP (libraryRef MYLIB))) (designator (stringDisplay \"U1{letter}\")) (property (rename SOURCE_PACKAGE \"Source Package\") (string \"OPAMP\")) (property (rename POSITIONINPACKAGE \"PositionInPackage\") (string \"{pos}\")) {over} (transform (origin (pt 700 -700))))\n"
            ));
            let (inp, out) = if pos == 1 { ("5", "7") } else { ("3", "1") };
            let name = format!("AMP{pos}");
            p.push_str(&format!(
                "          (net {name} (joined (portRef INP (instanceRef U{letter})) (portRef OUT (instanceRef U{letter}))))\n"
            ));
            nets.entry(name)
                .or_default()
                .extend([format!("U1.{inp}"), format!("U1.{out}")]);
        }
        p.push_str("          (pageSize (rectangle (pt 0 -1100) (pt 1700 0))))\n");
        pages.push_str(&p);
    }
    if spec.split {
        nets.entry("VCC".into()).or_default().insert("U1.8".into());
        nets.entry("GND".into()).or_default().insert("U1.4".into());
    }
    let text = format!(
        "{HEAD}  (library GEN (edifLevel 0)\n    (technology (numberDefinition (scale 1 (e 254 -6) (unit DISTANCE))))\n    (cell TOP (cellType GENERIC)\n      (view TOP_SCH (viewType SCHEMATIC)\n        (interface (port GND (property PORTTYPE (string \"supply\"))))\n        (contents\n{pages}        ))))\n  (design TOP (cellRef TOP (libraryRef GEN))))\n"
    );
    let path = dir.join("gen.edf");
    std::fs::write(&path, text).unwrap();
    // LINKk names one net across pages k and k+1.
    (path, nets.into_values().collect())
}
