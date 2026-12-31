//! A record's package mapped onto KiCad's footprint names (#1593): exact
//! names for chip sizes and the common SOT, SOD, SOIC, TSSOP, MSOP and
//! LQFP packages, and patterns (family, pin count, exposed pad, body) for
//! the rest, judged against the footprints this machine's KiCad holds.
//! KiCad's names are data: the pinned 9.0.9 libraries hold every exact
//! one (ryueda's `kicad_corpus.rs`,
//! `the_package_table_names_footprints_kicad_has`).

use crate::category::Category;

/// A package as LCSC and JLC write it, read.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    /// `0402`, `SOT-23`, `SOIC`, `QFN`, …
    pub family: String,
    pub pins: Option<u32>,
    /// An exposed pad (`-EP`).
    pub ep: bool,
    /// The body in mm as written: `("3", "3")` from `(3x3)`.
    pub body: Option<(String, String)>,
}

/// Families whose own name holds digits, longest first among those
/// sharing a start (so `SOT-223` isn't `SOT` with 223 pins).
const FAMILIES: &[&str] = &[
    "SOD-123F", "SOD-323F", "SOD-123", "SOD-323", "SOD-523", "SOT-223", "SOT-323", "SOT-353",
    "SOT-363", "SOT-523", "SOT-563", "SOT-89", "SOT-23", "SC-70", "TO-252", "TO-263", "TO-220",
    "TO-92", "MINIMELF", "SMA", "SMB", "SMC",
];
/// Spellings that are another family's.
const ALIASES: &[(&str, &str)] = &[("SOP", "SOIC"), ("DPAK", "TO-252"), ("D2PAK", "TO-263")];
/// Chip sizes, imperial and metric.
const CHIPS: &[(&str, &str)] = &[
    ("0201", "0603"),
    ("0402", "1005"),
    ("0603", "1608"),
    ("0805", "2012"),
    ("1206", "3216"),
    ("1210", "3225"),
    ("2010", "5025"),
    ("2512", "6332"),
];

/// Reads `text` (`QFN-20-EP(3x3)`, `SOIC-8_150mil`, `SMA(DO-214AC)`);
/// `None` for an empty one.
pub fn read(text: &str) -> Option<Package> {
    let t = text.trim().to_ascii_uppercase();
    let (head, inner) = match t.split_once('(') {
        Some((h, rest)) => (h.trim().to_owned(), rest.trim_end_matches(')').to_owned()),
        None => (t.clone(), String::new()),
    };
    // `_150MIL`, `_L6.5-W4.4…`: a hint after an underscore, dropped.
    let head = head
        .split('_')
        .next()
        .unwrap_or("")
        .trim_end_matches('-')
        .to_owned();
    if head.is_empty() {
        return None;
    }
    let body = inner.split_once('X').and_then(|(a, b)| {
        let num = |s: &str| {
            let s = s.trim().trim_end_matches("MM");
            (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.'))
                .then(|| s.to_owned())
        };
        Some((num(a)?, num(b)?))
    });
    if CHIPS.iter().any(|(c, _)| *c == head) {
        return Some(Package {
            family: head,
            pins: None,
            ep: false,
            body: None,
        });
    }
    let (family, rest) = match FAMILIES.iter().find(|f| head.starts_with(**f)) {
        Some(f) => ((*f).to_owned(), head[f.len()..].to_owned()),
        None => {
            let (f, r) = head.split_once('-').unwrap_or((head.as_str(), ""));
            (f.to_owned(), format!("-{r}"))
        }
    };
    let family = ALIASES
        .iter()
        .find(|(a, _)| *a == family)
        .map_or(family, |(_, b)| (*b).to_owned());
    let (mut pins, mut ep) = (None, false);
    for tok in rest.split('-').filter(|s| !s.is_empty()) {
        if let Ok(n) = tok.parse::<u32>() {
            pins = Some(n);
        } else if tok.ends_with("EP") {
            ep = true;
        }
    }
    Some(Package {
        family,
        pins,
        ep,
        body,
    })
}

/// What a package maps to.
#[derive(Clone, Debug, PartialEq)]
pub enum Match {
    One(String),
    /// Sorted.
    Several(Vec<String>),
    None,
}

/// The exact name a package and category give, if the table has one.
pub fn exact(p: &Package, category: Option<Category>) -> Option<String> {
    if let Some((_, metric)) = CHIPS.iter().find(|(c, _)| *c == p.family) {
        let (lib, pre) = match category? {
            Category::Resistor => ("Resistor_SMD", "R"),
            Category::Capacitor => ("Capacitor_SMD", "C"),
            Category::Inductor | Category::FerriteBead => ("Inductor_SMD", "L"),
            Category::Led => ("LED_SMD", "LED"),
            Category::Diode => ("Diode_SMD", "D"),
            Category::Fuse => ("Fuse", "Fuse"),
            _ => return None,
        };
        // Sizes KiCad 9.0.9 doesn't draw for that kind.
        if matches!(
            (pre, p.family.as_str()),
            ("Fuse", "0201") | ("C", "2010") | ("C", "2512")
        ) {
            return None;
        }
        return Some(format!("{lib}:{pre}_{}_{metric}Metric", p.family));
    }
    let plain_body = p.body.is_none();
    let name = match (p.family.as_str(), p.pins, p.ep) {
        ("SOT-23", None | Some(3), false) => "Package_TO_SOT_SMD:SOT-23",
        ("SOT-23", Some(5), false) => "Package_TO_SOT_SMD:SOT-23-5",
        ("SOT-23", Some(6), false) => "Package_TO_SOT_SMD:SOT-23-6",
        ("SOT-23", Some(8), false) => "Package_TO_SOT_SMD:SOT-23-8",
        ("SOT-223", _, false) => "Package_TO_SOT_SMD:SOT-223-3_TabPin2",
        ("SOT-89", _, false) => "Package_TO_SOT_SMD:SOT-89-3",
        ("SOT-323" | "SC-70", None | Some(3), false) => "Package_TO_SOT_SMD:SOT-323_SC-70",
        ("SOT-353", _, false) | ("SC-70", Some(5), false) => "Package_TO_SOT_SMD:SOT-353_SC-70-5",
        ("SOT-363", _, false) | ("SC-70", Some(6), false) => "Package_TO_SOT_SMD:SOT-363_SC-70-6",
        ("SOT-523", _, false) => "Package_TO_SOT_SMD:SOT-523",
        ("SOT-563", _, false) => "Package_TO_SOT_SMD:SOT-563",
        ("TO-252", _, false) => "Package_TO_SOT_SMD:TO-252-2",
        ("TO-263", _, false) => "Package_TO_SOT_SMD:TO-263-2",
        ("SOD-123", _, _) => "Diode_SMD:D_SOD-123",
        ("SOD-123F", _, _) => "Diode_SMD:D_SOD-123F",
        ("SOD-323", _, _) => "Diode_SMD:D_SOD-323",
        ("SOD-323F", _, _) => "Diode_SMD:D_SOD-323F",
        ("SOD-523", _, _) => "Diode_SMD:D_SOD-523",
        ("SMA", _, _) => "Diode_SMD:D_SMA",
        ("SMB", _, _) => "Diode_SMD:D_SMB",
        ("SMC", _, _) => "Diode_SMD:D_SMC",
        ("MINIMELF", _, _) => "Diode_SMD:D_MiniMELF",
        ("SOIC", Some(8), false) if plain_body => "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
        ("SOIC", Some(14), false) if plain_body => "Package_SO:SOIC-14_3.9x8.7mm_P1.27mm",
        ("SOIC", Some(16), false) if plain_body => "Package_SO:SOIC-16_3.9x9.9mm_P1.27mm",
        ("TSSOP", Some(8), false) if plain_body => "Package_SO:TSSOP-8_4.4x3mm_P0.65mm",
        ("TSSOP", Some(14), false) if plain_body => "Package_SO:TSSOP-14_4.4x5mm_P0.65mm",
        ("TSSOP", Some(16), false) if plain_body => "Package_SO:TSSOP-16_4.4x5mm_P0.65mm",
        ("TSSOP", Some(20), false) if plain_body => "Package_SO:TSSOP-20_4.4x6.5mm_P0.65mm",
        ("TSSOP", Some(24), false) if plain_body => "Package_SO:TSSOP-24_4.4x7.8mm_P0.65mm",
        ("TSSOP", Some(28), false) if plain_body => "Package_SO:TSSOP-28_4.4x9.7mm_P0.65mm",
        ("MSOP", Some(8), false) if plain_body => "Package_SO:MSOP-8_3x3mm_P0.65mm",
        ("MSOP", Some(10), false) if plain_body => "Package_SO:MSOP-10_3x3mm_P0.5mm",
        ("LQFP", Some(32), false) if plain_body => "Package_QFP:LQFP-32_7x7mm_P0.8mm",
        ("LQFP", Some(48), false) if plain_body => "Package_QFP:LQFP-48_7x7mm_P0.5mm",
        ("LQFP", Some(64), false) if plain_body => "Package_QFP:LQFP-64_10x10mm_P0.5mm",
        ("LQFP", Some(100), false) if plain_body => "Package_QFP:LQFP-100_14x14mm_P0.5mm",
        ("LQFP", Some(144), false) if plain_body => "Package_QFP:LQFP-144_20x20mm_P0.5mm",
        _ => return None,
    };
    Some(name.to_owned())
}

/// Every exact name the table can give, sorted, for the corpus test.
pub fn every_exact() -> Vec<String> {
    let mut out = Vec::new();
    for (c, _) in CHIPS {
        for cat in [
            Category::Resistor,
            Category::Capacitor,
            Category::Inductor,
            Category::Led,
            Category::Diode,
            Category::Fuse,
        ] {
            out.extend(exact(&read(c).expect("a chip"), Some(cat)));
        }
    }
    for t in [
        "SOT-23", "SOT-23-5", "SOT-23-6", "SOT-23-8", "SOT-223", "SOT-89", "SC-70", "SOT-353",
        "SOT-363", "SOT-523", "SOT-563", "TO-252", "TO-263", "SOD-123", "SOD-123F", "SOD-323",
        "SOD-323F", "SOD-523", "SMA", "SMB", "SMC", "MINIMELF", "SOIC-8", "SOIC-14", "SOIC-16",
        "TSSOP-8", "TSSOP-14", "TSSOP-16", "TSSOP-20", "TSSOP-24", "TSSOP-28", "MSOP-8", "MSOP-10",
        "LQFP-32", "LQFP-48", "LQFP-64", "LQFP-100", "LQFP-144",
    ] {
        out.extend(exact(&read(t).expect("a package"), Some(Category::Ic)));
    }
    out.sort();
    out.dedup();
    out
}

/// A name's variants that are never a default: thermal vias, hand
/// soldering, wide pads, masks.
fn plain(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    ![
        "_thermalvias",
        "_handsoldering",
        "_pad",
        "_mask",
        "_topep",
        "_wide",
    ]
    .iter()
    .any(|v| l.contains(v))
}

/// The library holding a pattern family's footprints.
fn library_of(family: &str) -> Option<&'static str> {
    Some(match family {
        "QFN" | "DFN" | "VQFN" | "WQFN" | "UQFN" | "TQFN" => "Package_DFN_QFN",
        "LQFP" | "TQFP" | "QFP" => "Package_QFP",
        "SOIC" | "TSSOP" | "MSOP" | "SSOP" | "QSOP" | "HTSSOP" => "Package_SO",
        _ => return None,
    })
}

/// What `text` maps to, for a part of `category`, among `index` (every
/// footprint this machine holds, `<lib>:<name>`): the table's exact name
/// where the index holds it, else the plain names of the package's
/// family, pin count, exposed pad and body (`<FAM>-<n>[-1EP]_<w>x<l>mm…`).
pub fn footprints(text: &str, category: Option<Category>, index: &[String]) -> Match {
    let Some(p) = read(text) else {
        return Match::None;
    };
    if let Some(name) = exact(&p, category) {
        return if index.contains(&name) {
            Match::One(name)
        } else {
            Match::None
        };
    }
    let (Some(lib), Some(n)) = (library_of(&p.family), p.pins) else {
        return Match::None;
    };
    let stem = format!("{lib}:{}-{n}{}_", p.family, if p.ep { "-1EP" } else { "" });
    let mut found: Vec<String> = index
        .iter()
        .filter(|f| f.starts_with(&stem) && plain(f))
        .filter(|f| match &p.body {
            Some((w, l)) => {
                let rest = &f[stem.len()..];
                rest.starts_with(&format!("{w}x{l}mm")) || rest.starts_with(&format!("{l}x{w}mm"))
            }
            None => true,
        })
        .cloned()
        .collect();
    found.sort();
    match found.len() {
        0 => Match::None,
        1 => Match::One(found.remove(0)),
        _ => Match::Several(found),
    }
}

/// The body a footprint's name gives after its pin count: `3.9x4.9mm`.
fn body_of(name: &str) -> Option<&str> {
    name.split('_').find(|t| {
        t.strip_suffix("mm")
            .and_then(|t| t.split_once('x'))
            .is_some_and(|(w, l)| w.parse::<f64>().is_ok() && l.parse::<f64>().is_ok())
    })
}

/// The footprints of `text`'s package under other names, beside `found`
/// ([`footprints`]' candidates): an exposed-pad package goes by each
/// maker's own name (`TI_SO-PowerPAD-8`, `Texas_HSOP-8-1EP_…` for a
/// `SOIC-8-EP`). The same library, pin count and exposed pad, and one of
/// `found`'s bodies where the name gives one. Sorted; none for a package
/// with no exposed pad.
pub fn others(text: &str, found: &[String], index: &[String]) -> Vec<String> {
    let Some(p) = read(text).filter(|p| p.ep) else {
        return Vec::new();
    };
    let (Some(lib), Some(n)) = (library_of(&p.family), p.pins) else {
        return Vec::new();
    };
    let bodies: Vec<&str> = found.iter().filter_map(|f| body_of(f)).collect();
    let (ep, pad) = (format!("-{n}-1EP"), format!("PowerPAD-{n}"));
    let mut out: Vec<String> = index
        .iter()
        .filter(|f| {
            let Some((l, name)) = f.split_once(':') else {
                return false;
            };
            l == lib
                && name
                    .split('_')
                    .any(|t| t.ends_with(&ep) || t.ends_with(&pad))
                && plain(name)
                && !found.contains(f)
                && body_of(name).is_none_or(|b| bodies.contains(&b))
        })
        .cloned()
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::category::Category as C;

    fn index() -> Vec<String> {
        [
            "Capacitor_SMD:C_0402_1005Metric",
            "Resistor_SMD:R_0402_1005Metric",
            "Package_TO_SOT_SMD:SOT-23",
            "Package_TO_SOT_SMD:SOT-23-5",
            "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
            "Package_SO:SOIC-8_5.3x5.3mm_P1.27mm",
            "Package_DFN_QFN:QFN-20-1EP_3x3mm_P0.4mm_EP1.65x1.65mm",
            "Package_DFN_QFN:QFN-20-1EP_3x3mm_P0.45mm_EP1.6x1.6mm",
            "Package_DFN_QFN:QFN-20-1EP_3x3mm_P0.4mm_EP1.65x1.65mm_ThermalVias",
            "Package_QFP:LQFP-48_7x7mm_P0.5mm",
            "Diode_SMD:D_SMA",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
    }

    #[test]
    fn packages_read_as_lcsc_writes_them() {
        let p = read("SOT-23-5").unwrap();
        assert_eq!((p.family.as_str(), p.pins), ("SOT-23", Some(5)));
        let p = read("QFN-20-EP(3x3)").unwrap();
        assert_eq!(
            (p.family.as_str(), p.pins, p.ep, p.body.clone()),
            ("QFN", Some(20), true, Some(("3".into(), "3".into())))
        );
        assert_eq!(read("SOP-8").unwrap().family, "SOIC");
        assert_eq!(read("SOIC-8_150mil").unwrap().pins, Some(8));
        assert_eq!(read("SMA(DO-214AC)").unwrap().family, "SMA");
        assert_eq!(read("0402").unwrap().family, "0402");
        assert_eq!(read("SOT-223").unwrap().family, "SOT-223");
        assert_eq!(
            read("LQFP-48(7x7)").unwrap().body,
            Some(("7".into(), "7".into()))
        );
        assert!(read("").is_none());
    }

    #[test]
    fn packages_map_to_one_or_several_or_none() {
        let ix = index();
        let one = |pkg: &str, c| footprints(pkg, Some(c), &ix);
        let m = |s: &str| Match::One(s.into());
        assert_eq!(
            one("0402", C::Capacitor),
            m("Capacitor_SMD:C_0402_1005Metric")
        );
        assert_eq!(
            one("0402", C::Resistor),
            m("Resistor_SMD:R_0402_1005Metric")
        );
        assert_eq!(
            one("SOT-23-5", C::Regulator),
            m("Package_TO_SOT_SMD:SOT-23-5")
        );
        assert_eq!(
            one("SOT-23-3", C::Transistor),
            m("Package_TO_SOT_SMD:SOT-23")
        );
        assert_eq!(
            one("SOIC-8", C::Ic),
            m("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm")
        );
        assert_eq!(one("LQFP-48", C::Ic), m("Package_QFP:LQFP-48_7x7mm_P0.5mm"));
        assert_eq!(
            one("LQFP-48(7x7)", C::Ic),
            m("Package_QFP:LQFP-48_7x7mm_P0.5mm")
        );
        assert_eq!(one("SMA(DO-214AC)", C::Diode), m("Diode_SMD:D_SMA"));
        assert_eq!(
            one("QFN-20-EP(3x3)", C::Ic),
            Match::Several(vec![
                "Package_DFN_QFN:QFN-20-1EP_3x3mm_P0.45mm_EP1.6x1.6mm".into(),
                "Package_DFN_QFN:QFN-20-1EP_3x3mm_P0.4mm_EP1.65x1.65mm".into(),
            ])
        );
        assert_eq!(
            one("SOIC-8(5.3x5.3)", C::Ic),
            m("Package_SO:SOIC-8_5.3x5.3mm_P1.27mm")
        );
        assert_eq!(one("TO-92", C::Transistor), Match::None);
        assert_eq!(one("0402", C::Ic), Match::None);
        // An exact name this machine's KiCad lacks maps to nothing.
        assert_eq!(one("0603", C::Resistor), Match::None);
    }

    #[test]
    fn other_exposed_pad_names_are_listed_apart() {
        let ix: Vec<String> = [
            "Package_SO:SOIC-8-1EP_3.9x4.9mm_P1.27mm_EP2.29x3mm",
            "Package_SO:SOIC-8-1EP_3.9x4.9mm_P1.27mm_EP2.62x3.51mm",
            "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
            "Package_SO:MSOP-8-1EP_3x3mm_P0.65mm_EP1.5x1.8mm",
            "Package_SO:TSSOP-28-1EP_4.4x9.7mm_P0.65mm_EP2.74x4.75mm",
            "Package_SO:HTSSOP-38-1EP_3.9x4.9mm_P0.5mm",
            "Package_SO:Texas_HSOP-8-1EP_3.9x4.9mm_P1.27mm",
            "Package_SO:Texas_HSOP-8-1EP_3.9x4.9mm_P1.27mm_ThermalVias",
            "Package_SO:TI_SO-PowerPAD-8",
            "Package_DFN_QFN:DFN-8-1EP_3.9x4.9mm_P1.27mm",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let Match::Several(found) = footprints("SOIC-8-EP", Some(C::Regulator), &ix) else {
            panic!("two candidates");
        };
        assert_eq!(found.len(), 2);
        assert_eq!(
            others("SOIC-8-EP", &found, &ix),
            [
                "Package_SO:TI_SO-PowerPAD-8",
                "Package_SO:Texas_HSOP-8-1EP_3.9x4.9mm_P1.27mm"
            ]
        );
        assert!(others("SOIC-8", &found, &ix).is_empty(), "no exposed pad");
    }

    #[test]
    fn every_exact_name_is_one_of_kicads_shapes() {
        let all = every_exact();
        assert!(all.len() > 70, "{}", all.len());
        assert!(all.iter().all(|n| n.split_once(':').is_some()));
        assert!(!all.iter().any(|n| n.contains("Fuse_0201")));
    }
}
