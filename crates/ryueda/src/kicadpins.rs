//! Pins from KiCad's symbol libraries, found by a part number (#1593): a
//! symbol named the part number (`Exact`), or a family name KiCad uses
//! for it (`Family`: a lowercase `x` stands for any one character, and up
//! to five letters and digits of packaging may follow). Its pins are taken
//! (numbers, names, types, units, alternates) and redrawn to the
//! project's standards; KiCad's drawing is never kept.

use crate::error::{Code, Error, Result};
use crate::kicad::symbol::Item;
use crate::template::PinSpec;
use std::path::PathBuf;

/// How a KiCad name matched a part number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Exact,
    Family,
    /// The caller named it (`--symbol kicad:<lib>:<name>`, #1901).
    Named,
}

/// The most letters and digits of packaging and reel codes a family match
/// leaves after KiCad's name (`TR`, `DR`, `IDR`, `TRG1`).
const SUFFIX: usize = 5;

/// How KiCad's symbol name `kicad` matches part number `mpn`, letters and
/// digits only, case aside but for KiCad's wildcard `x`.
pub fn matches(kicad: &str, mpn: &str) -> Option<How> {
    let squash = |s: &str| {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    let (k, m) = (squash(kicad), squash(mpn).to_ascii_uppercase());
    if k.len() < 4 || m.len() < k.len() {
        return None;
    }
    // `x` is a wildcard only in a name with capitals elsewhere (`xtal`
    // stays literal).
    let wild = k.chars().any(|c| c.is_ascii_uppercase()) && k.contains('x');
    let same = k
        .chars()
        .zip(m.chars())
        .all(|(kc, mc)| (wild && kc == 'x') || kc.to_ascii_uppercase() == mc);
    if !same {
        return None;
    }
    match m.len() - k.len() {
        0 if !wild => Some(How::Exact),
        n if n <= SUFFIX => Some(How::Family),
        _ => None,
    }
}

/// A symbol found for a part number.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// KiCad's name for it.
    pub name: String,
    /// Its library's file stem.
    pub library: String,
    pub how: How,
    /// The footprint KiCad's symbol names, `<lib>:<name>`.
    pub footprint: Option<String>,
    pub pins: Vec<PinSpec>,
}

/// The top-level symbol names of each library file, kept per process by
/// the file's length and modification time: KiCad 9.0.9's 213 MB of
/// libraries are read once a session, not once a call (#1593's bar).
type Names = std::sync::Arc<Vec<String>>;
/// A file's length and modification time, and its names.
type Kept = (u64, Option<std::time::SystemTime>, Names);
static NAMES: std::sync::Mutex<std::collections::BTreeMap<PathBuf, Kept>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// A name that matched: its rank (exact, length), library, name, how and
/// file.
type Candidate = ((bool, usize), String, String, How, PathBuf);

/// `text`'s top-level symbol names: KiCad writes each at the start of a
/// line as `\t(symbol "NAME"`, so a line scan finds them without a parse;
/// a file written otherwise is parsed (its unreadable symbols left out).
fn names_in(text: &str) -> Vec<String> {
    let scanned: Vec<String> = text
        .lines()
        .filter_map(|l| l.strip_prefix("\t(symbol \""))
        .filter_map(|rest| rest.split_once('"').map(|(n, _)| n.to_owned()))
        .collect();
    if !scanned.is_empty() || !text.contains("(symbol") {
        return scanned;
    }
    crate::kicad::symbol::read(text)
        .map(|l| {
            l.items
                .into_iter()
                .filter(|(_, it)| it.is_ok())
                .map(|(n, _)| n)
                .collect()
        })
        .unwrap_or_default()
}

/// `file`'s top-level symbol names, from [`NAMES`] while the file is
/// unchanged.
fn names_of(file: &PathBuf) -> Result<Names> {
    let meta = std::fs::metadata(file).map_err(|e| Error::io(file, &e))?;
    let stamp = (meta.len(), meta.modified().ok());
    let mut kept = NAMES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((len, at, names)) = kept.get(file)
        && (*len, *at) == stamp
    {
        return Ok(names.clone());
    }
    drop(kept);
    // A KiCad 10 `.kicad_symdir` is its files' names together.
    let mut all = Vec::new();
    for f in crate::kicad::symbol::files_of(file)? {
        let text = std::fs::read_to_string(&f).map_err(|e| Error::io(&f, &e))?;
        all.extend(names_in(&text));
    }
    let names: Names = std::sync::Arc::new(all);
    kept = NAMES.lock().unwrap_or_else(|p| p.into_inner());
    kept.insert(file.clone(), (stamp.0, stamp.1, names.clone()));
    Ok(names)
}

/// The symbol of `libs` best matching `mpn`: an exact name first, else
/// the longest family name, ties by library then name; `None` where none
/// matches. Names are matched from each library's names alone; only a
/// matching library is parsed, and a candidate that is a power symbol,
/// doesn't read or draws nothing gives way to the next.
pub fn find(libs: &crate::kicadlib::Libraries, mpn: &str) -> Result<Option<Found>> {
    let mut candidates: Vec<Candidate> = Vec::new();
    for file in libs.symbol_files() {
        let lib = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned();
        for name in names_of(&file)?.iter() {
            if let Some(how) = matches(name, mpn) {
                candidates.push((
                    (how == How::Exact, name.len()),
                    lib.clone(),
                    name.clone(),
                    how,
                    file.clone(),
                ));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then((&a.1, &a.2).cmp(&(&b.1, &b.2))));
    let mut parsed: std::collections::BTreeMap<PathBuf, crate::kicad::symbol::Library> =
        Default::default();
    for (_, library, name, how, file) in candidates {
        if !parsed.contains_key(&file) {
            // A library that doesn't read gives no pins (its import says why).
            let Ok(l) = crate::kicad::symbol::read_path(&file) else {
                continue;
            };
            parsed.insert(file.clone(), l);
        }
        let Some((footprint, pins)) = drawn(&parsed[&file], &name) else {
            continue;
        };
        return Ok(Some(Found {
            name,
            library,
            how,
            footprint,
            pins,
        }));
    }
    Ok(None)
}

/// Symbol `name` of `l`: the footprint it names and its pins, a derived
/// symbol drawing its parent; `None` for a power symbol, or one that isn't
/// there or doesn't read.
fn drawn(l: &crate::kicad::symbol::Library, name: &str) -> Option<(Option<String>, Vec<PinSpec>)> {
    let item = |n: &str| -> Option<&Item> {
        l.items
            .iter()
            .find(|(x, _)| x == n)
            .and_then(|(_, it)| it.as_ref().ok())
    };
    let it = item(name).filter(|i| !i.power)?;
    let s = match (&it.symbol, &it.extends) {
        (Some(s), _) => s.clone(),
        (None, Some(parent)) => item(parent)?.symbol.clone()?,
        _ => return None,
    };
    let footprint = it
        .properties
        .iter()
        .find(|(k, _)| k == "Footprint")
        .map(|(_, v)| v.clone())
        .filter(|v| v.contains(':'));
    Some((footprint, pins_of(&s)))
}

/// The symbol `<lib>:<name>` of `libs` (#1901). One it lacks is
/// `not_found`, with the library's nearest names (or the nearest
/// libraries) in `near`.
pub fn named(libs: &crate::kicadlib::Libraries, text: &str) -> Result<Found> {
    let refuse = |code, message: String| Error::new(code, message).with("param", "symbol");
    let (lib, name) = text
        .split_once(':')
        .ok_or_else(|| refuse(Code::InvalidParam, format!("{text} isn't <lib>:<name>")))?;
    let files = libs.symbol_files();
    let stem = |f: &PathBuf| f.file_stem().and_then(|s| s.to_str()).map(str::to_owned);
    let Some(file) = files.iter().find(|f| stem(f).as_deref() == Some(lib)) else {
        let all: Vec<String> = files.iter().filter_map(stem).collect();
        return Err(refuse(
            Code::NotFound,
            format!("KiCad's libraries here have no symbol library {lib}"),
        )
        .with("near", near(lib, &all)));
    };
    let found = crate::kicad::symbol::read_path(file)
        .ok()
        .and_then(|l| drawn(&l, name));
    match found {
        Some((footprint, pins)) => Ok(Found {
            name: name.to_owned(),
            library: lib.to_owned(),
            how: How::Named,
            footprint,
            pins,
        }),
        None => Err(refuse(
            Code::NotFound,
            format!("KiCad's library {lib} has no symbol {name} to draw"),
        )
        .with("near", near(name, &names_of(file)?))),
    }
}

/// Up to five of `all` nearest `name`: those starting most like it, case
/// aside, ties in order; none that shares no start.
fn near(name: &str, all: &[String]) -> Vec<String> {
    let shared = |o: &String| {
        name.chars()
            .zip(o.chars())
            .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
            .count()
    };
    let mut l: Vec<(std::cmp::Reverse<usize>, &String)> = all
        .iter()
        .map(|o| (std::cmp::Reverse(shared(o)), o))
        .filter(|(n, _)| n.0 > 0)
        .collect();
    l.sort();
    l.into_iter().take(5).map(|(_, o)| o.clone()).collect()
}

/// A symbol's pins as a table, in natural number order: a symbol of
/// several units keeps them, and its pins every unit has (KiCad's unit 0)
/// go into one more unit of their own.
pub fn pins_of(s: &crate::symbol::Symbol) -> Vec<PinSpec> {
    let common = s.units + 1;
    let mut out: Vec<PinSpec> = s
        .pins
        .iter()
        .map(|(n, p)| PinSpec {
            number: n.clone(),
            name: p.name.clone(),
            ty: p.ty,
            unit: (s.units > 1).then(|| p.unit.unwrap_or(common)),
            side: None,
            group: None,
            alternates: p.alternates.clone(),
        })
        .collect();
    out.sort_by(|a, b| crate::libcmd::natural(&a.number, &b.number));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn libs() -> crate::kicadlib::Libraries {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib");
        crate::kicadlib::Libraries::find(&|_: &str| None, &[root], None).unwrap()
    }

    #[test]
    fn names_are_scanned_as_kicad_writes_them_and_parsed_otherwise() {
        let text = include_str!("../tests/data/kicad-lib/symbols/Ryu_Parts.kicad_sym");
        assert_eq!(names_in(text), ["TPS7A20xxPDBV", "LMV358"]);
        // One line, as another writer may: parsed.
        let flat: String = text.lines().map(str::trim).collect::<Vec<_>>().join(" ");
        assert_eq!(names_in(&flat), ["TPS7A20xxPDBV", "LMV358"]);
    }

    #[test]
    fn a_kicad_10_symbol_folder_is_searched_as_one_library() {
        // KiCad 10 installs `<lib>.kicad_symdir` folders, one file a symbol.
        let d = tempfile::tempdir().unwrap();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad");
        let symbols = d.path().join("symbols");
        std::fs::create_dir_all(symbols.join("Ryu_Dir.kicad_symdir")).unwrap();
        for f in ["R.kicad_sym", "R_10k.kicad_sym"] {
            std::fs::copy(
                src.join("symbols/Ryu_Dir.kicad_symdir").join(f),
                symbols.join("Ryu_Dir.kicad_symdir").join(f),
            )
            .unwrap();
        }
        std::fs::create_dir_all(d.path().join("footprints")).unwrap();
        let l = crate::kicadlib::Libraries::find(&|_: &str| None, &[d.path().to_path_buf()], None)
            .unwrap();
        assert_eq!(l.symbol_files(), [symbols.join("Ryu_Dir.kicad_symdir")]);
        let found = find(&l, "R_10k").unwrap().unwrap();
        assert_eq!(
            (found.name.as_str(), found.library.as_str(), found.how),
            ("R_10k", "Ryu_Dir", How::Exact)
        );
        assert_eq!(found.pins.len(), 2);
    }

    /// #1901: a symbol is taken by its library and name, a derived one
    /// drawing its parent; one that isn't there names its nearest.
    #[test]
    fn a_named_symbol_is_read() {
        let f = named(&libs(), "Ryu_Parts:LMV358").unwrap();
        assert_eq!((f.name.as_str(), f.how), ("LMV358", How::Named));
        assert_eq!(f.pins.len(), 8);
        let e = named(&libs(), "Ryu_Parts:LMV35").unwrap_err();
        assert_eq!(
            (e.code, e.details["near"].clone()),
            (Code::NotFound, serde_json::json!(["LMV358"]))
        );
        let e = named(&libs(), "Ryu_Part:LMV358").unwrap_err();
        assert_eq!(e.details["near"], serde_json::json!(["Ryu_Parts"]));
        assert_eq!(
            named(&libs(), "LMV358").unwrap_err().code,
            Code::InvalidParam
        );
        // A derived symbol.
        let d = tempfile::tempdir().unwrap();
        let symbols = d.path().join("symbols");
        std::fs::create_dir_all(&symbols).unwrap();
        std::fs::create_dir_all(d.path().join("footprints")).unwrap();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/kicad/symbols/Ryu_Dir.kicad_symdir");
        std::fs::create_dir_all(symbols.join("Ryu_Dir.kicad_symdir")).unwrap();
        for f in ["R.kicad_sym", "R_10k.kicad_sym"] {
            std::fs::copy(src.join(f), symbols.join("Ryu_Dir.kicad_symdir").join(f)).unwrap();
        }
        let l = crate::kicadlib::Libraries::find(&|_: &str| None, &[d.path().to_path_buf()], None)
            .unwrap();
        assert_eq!(named(&l, "Ryu_Dir:R_10k").unwrap().pins.len(), 2);
    }

    #[test]
    fn names_match_exactly_by_family_or_not_at_all() {
        assert_eq!(
            matches("TPS7A20xxPDBV", "TPS7A2033PDBVR"),
            Some(How::Family)
        );
        assert_eq!(matches("LMV358", "lmv358"), Some(How::Exact));
        assert_eq!(matches("LMV358", "LMV358IDR"), Some(How::Family));
        assert_eq!(matches("LMV358", "LMV3"), None);
        assert_eq!(
            matches("STM32G030F6Px", "STM32G030F6P6TR"),
            Some(How::Family)
        );
        assert_eq!(matches("STM32G030F6Px", "STM32G031F6P6"), None);
        assert_eq!(matches("AMS1117-3.3", "AMS1117-3.3"), Some(How::Exact));
        // A suffix longer than KiCad's packaging codes isn't a family.
        assert_eq!(matches("LM358", "LM358ABCDEFGH"), None);
    }

    #[test]
    fn a_kicad_symbol_gives_its_pins_with_common_pins_a_unit_of_their_own() {
        let l = libs();
        let found = find(&l, "TPS7A2033PDBVR").unwrap().unwrap();
        assert_eq!(
            (found.name.as_str(), found.library.as_str(), found.how),
            ("TPS7A20xxPDBV", "Ryu_Parts", How::Family)
        );
        assert_eq!(
            found.footprint.as_deref(),
            Some("Package_TO_SOT_SMD:SOT-23-5")
        );
        let n: Vec<_> = found
            .pins
            .iter()
            .map(|p| (p.number.as_str(), p.name.as_str(), p.unit))
            .collect();
        assert_eq!(
            n,
            [
                ("1", "IN", None),
                ("2", "GND", None),
                ("3", "EN", None),
                ("4", "NC", None),
                ("5", "OUT", None)
            ]
        );
        let lmv = find(&l, "LMV358").unwrap().unwrap();
        assert_eq!(lmv.how, How::Exact);
        let units: Vec<_> = lmv
            .pins
            .iter()
            .map(|p| (p.number.as_str(), p.unit))
            .collect();
        assert_eq!(
            units,
            [
                ("1", Some(1)),
                ("2", Some(1)),
                ("3", Some(1)),
                ("4", Some(3)),
                ("5", Some(2)),
                ("6", Some(2)),
                ("7", Some(2)),
                ("8", Some(3))
            ]
        );
        // Drawn to the standards, the units are boxes.
        let st = crate::standards::Standards::default();
        let s = crate::template::from_pins("LMV358", crate::standards::Class::Ic, &lmv.pins, &st)
            .unwrap();
        assert_eq!(s.units, 3);
        assert!(find(&l, "NOPE123").unwrap().is_none());
    }
}
