//! The pinned KiCad corpus, release only (its own job in full.yml):
//! KiCad 9.0.9's and 10.0.9's symbol, footprint and 3D model libraries,
//! fetched by
//! `scripts/fetch-kicad.sh` into `target/kicad` (or
//! `$RYUEDA_KICAD_CORPUS`) and never committed. Every item imports or is
//! a typed refusal, and no fewer import than `tests/kicad/pinned.txt`
//! records: raise a count when a change imports more, never lower one.
//! Without the corpus the test says so and passes, unless
//! `RYUEDA_REQUIRE_KICAD=1` (full.yml sets it). Run with `--nocapture`
//! for the counts and times.

use ryueda::error::Code;
use ryueda::kicad::import::{Options, import};
use ryueda::session::Session;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The pinned versions, each `kicad-{symbols,footprints,packages3D}-<v>`.
const VERSIONS: &[&str] = &["9.0.9", "10.0.9"];

/// Fields the pinned libraries use that ryueda reads nothing from, each
/// with why. An `import_ignored` field not here fails the test: map it,
/// or add it here with its reason.
const IGNORED: &[(&str, &str)] = &[
    (
        "dimension",
        "a dimension drawn on a footprint: a drawing, no copper or connection",
    ),
    (
        "fp_text_box",
        "a footprint's text box: drawn text, which footprints don't hold",
    ),
    (
        "text_box",
        "a symbol's text box: drawn text, which symbols don't hold",
    ),
    ("group", "KiCad's editor grouping of a footprint's items"),
    (
        "model.hide",
        "a model KiCad's 3D view hides; ryueda places it as given",
    ),
    (
        "net_tie_pad_groups",
        "a net tie's bridged pads: stage 16.E's solder jumpers read it (design 1380); \
         whichever of 16.E and 22.C lands second takes this line out",
    ),
    ("pad.drill", "a drill on a surface pad, which has no hole"),
    (
        "point",
        "KiCad 10's reference point on a fab or user layer: a drawing aid",
    ),
    ("private_layers", "layers private to the footprint editor"),
    (
        "property.Datasheet",
        "a footprint's datasheet link: the library component holds one",
    ),
    ("property.Field4", "a free footprint property: metadata"),
    (
        "property.KLC_7.3_PAD1",
        "a KiCad library convention note: metadata",
    ),
    (
        "property.KiLib_Generator",
        "the name of the script that made the footprint: metadata",
    ),
    (
        "symbol.body_styles",
        "KiCad 10's named body styles: ryueda keeps the first, as De Morgan's",
    ),
    (
        "symbol.in_bom",
        "a library symbol kept out of the BOM: a design's component says that",
    ),
    (
        "symbol.in_pos_files",
        "a library symbol kept out of position files: a placement says that",
    ),
    (
        "symbol.on_board",
        "a library symbol kept off the board: a design's component says that",
    ),
    (
        "unit_name",
        "KiCad 10's names for a symbol's units: ryueda numbers units",
    ),
    (
        "zone",
        "a copper zone drawn in a footprint: left out, as stage 0 decided",
    ),
    (
        "zone.keepout.footprints",
        "a keepout's rule against footprints: ryueda's keepouts rule copper",
    ),
];

/// The corpus folder, or `None` when it hasn't been fetched.
fn corpus() -> Option<PathBuf> {
    let dir = std::env::var_os("RYUEDA_KICAD_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/kicad"));
    if VERSIONS
        .iter()
        .all(|v| dir.join(format!("kicad-symbols-{v}")).is_dir())
    {
        return Some(dir);
    }
    assert!(
        !std::env::var("RYUEDA_REQUIRE_KICAD").is_ok_and(|v| v == "1"),
        "no KiCad corpus (every version of pinned.txt) in {}: run scripts/fetch-kicad.sh",
        dir.display()
    );
    println!(
        "no KiCad corpus in {}; run scripts/fetch-kicad.sh",
        dir.display()
    );
    None
}

/// `imports <version> <what> <at least>` from pinned.txt, for `version`.
fn floors(version: &str) -> BTreeMap<String, usize> {
    include_str!("kicad/pinned.txt")
        .lines()
        .filter_map(|l| l.strip_prefix("imports "))
        .filter_map(|l| l.strip_prefix(version)?.strip_prefix(' '))
        .filter_map(|l| l.split_once(' '))
        .map(|(k, n)| (k.to_owned(), n.trim().parse().unwrap()))
        .collect()
}

/// A new project in a folder of its own.
fn project() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    // Its own repository, so the install lands there and never in one
    // above the temp folder (#1004).
    assert!(
        ryu_git::git_env::isolated()
            .args(["init", "-q"])
            .arg(dir.path())
            .status()
            .unwrap()
            .success()
    );
    ryueda::server::init(dir.path(), None, false).unwrap();
    let s = Session::open(dir.path()).unwrap();
    (dir, s)
}

/// The codes a refused item may carry: a KiCad file or item ryueda
/// can't read, or what ryueda's checks refuse.
fn typed(code: &str) -> bool {
    code == "kicad_unreadable" || code == "not_found" || code.starts_with("library_")
}

fn sorted(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    v.sort();
    v
}

/// Counts what an answer added (or found unchanged) and refused.
fn count(r: &Value, into: &mut BTreeMap<String, usize>) {
    for kind in ["symbols", "footprints", "components"] {
        let t = &r[kind];
        *into.entry(kind.to_owned()).or_default() +=
            t["added"].as_array().unwrap().len() + t["unchanged"].as_u64().unwrap() as usize;
    }
    *into.entry("models".to_owned()).or_default() += r["models"]["added"].as_array().unwrap().len();
    for x in r["refused"].as_array().unwrap() {
        let code = x["error"]["code"].as_str().unwrap();
        assert!(typed(code), "{x}");
        *into
            .entry(format!("refused {} {code}", x["kind"].as_str().unwrap()))
            .or_default() += 1;
    }
}

/// Every field an answer's `import_ignored` notices name, and every
/// `import_version_newer` file.
fn unread(r: &Value, ignored: &mut BTreeMap<String, usize>, newer: &mut Vec<String>) {
    for n in r["notices"].as_array().unwrap() {
        if n["code"] == serde_json::json!(Code::ImportIgnored) {
            for f in n["details"]["fields"].as_array().unwrap() {
                *ignored.entry(f.as_str().unwrap().to_owned()).or_default() += 1;
            }
        }
        if n["code"] == serde_json::json!(Code::ImportVersionNewer) {
            newer.push(n["message"].as_str().unwrap().to_owned());
        }
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test kicad_corpus"
)]
fn the_pinned_kicad_libraries_import_or_are_refused_by_type() {
    let Some(dir) = corpus() else { return };
    let mut unlisted = Vec::new();
    for v in VERSIONS {
        unlisted.extend(one_version(&dir, v));
    }
    assert!(
        unlisted.is_empty(),
        "import_ignored fields with no IGNORED line (map them or list them with a reason): {unlisted:?}"
    );
}

/// One version's libraries imported, its floors held; the fields it
/// ignores that `IGNORED` doesn't list, each `<version> <field>`.
fn one_version(dir: &Path, v: &str) -> Vec<String> {
    let (symbols, footprints, models) = (
        dir.join(format!("kicad-symbols-{v}")),
        dir.join(format!("kicad-footprints-{v}")),
        dir.join(format!("kicad-packages3D-{v}")),
    );
    let mut got = BTreeMap::new();
    let mut ignored: BTreeMap<String, usize> = BTreeMap::new();
    let mut newer: Vec<String> = Vec::new();

    // Each footprint library with its models, in a project of its own so
    // the disk holds one library's models at a time.
    let start = Instant::now();
    for pretty in sorted(&footprints, "pretty") {
        let (_dir, mut s) = project();
        let opts = Options {
            paths: vec![pretty.clone()],
            models: vec![models.clone()],
            ..Options::default()
        };
        let r = import(&mut s, &opts, None).unwrap_or_else(|e| panic!("{}: {e}", pretty.display()));
        count(&r, &mut got);
        unread(&r, &mut ignored, &mut newer);
    }
    let fp_time = start.elapsed();

    // Every symbol library at once, the footprints they name looked up.
    let start = Instant::now();
    let (_dir, mut s) = project();
    let opts = Options {
        // KiCad 10's libraries are `.kicad_symdir` folders.
        paths: [
            sorted(&symbols, "kicad_sym"),
            sorted(&symbols, "kicad_symdir"),
        ]
        .concat(),
        footprints: vec![footprints.clone()],
        // KiCad's ${KICAD<N>_SYMBOL_DIR}/Simulation_SPICE.sp (ryueda 12.A).
        spice: vec![symbols.clone()],
        ..Options::default()
    };
    let r = import(&mut s, &opts, None).unwrap();
    unread(&r, &mut ignored, &mut newer);
    let sym_time = start.elapsed();
    let mut sym = BTreeMap::new();
    count(&r, &mut sym);
    for k in ["symbols", "components"] {
        got.insert(k.to_owned(), sym[k]);
    }
    // Simulation bindings (ryueda 12.A): each component bound, excluded
    // or left alone; no Sim.* field kept as a parameter; no binding the
    // import wrote with an error (a placeholder value, KiCad's `Battery`,
    // is a warning).
    let lib = s.project().library("self").unwrap();
    for l in lib.components.values() {
        let Ok(c) = &l.item else { continue };
        assert!(
            !c.parameters
                .keys()
                .any(|k| k.starts_with("Sim.") || k.starts_with("Spice_")),
            "{:?}",
            c.parameters
        );
        let kind = match &c.sim {
            None => continue,
            Some(x) if x.exclude => "sim_exclude",
            Some(x) if x.model.is_some() => "sim_model",
            Some(_) => "sim_builtin",
        };
        *got.entry(kind.to_owned()).or_default() += 1;
        let sim_faults: Vec<String> = l
            .faults
            .iter()
            .filter(|f| f.is_error())
            .map(|f| serde_json::json!(f.error.code).as_str().unwrap().to_owned())
            .filter(|c| c.starts_with("sim_"))
            .collect();
        assert!(sim_faults.is_empty(), "{sim_faults:?}");
    }
    let mut dropped: BTreeMap<String, usize> = BTreeMap::new();
    for n in r["notices"].as_array().unwrap() {
        if n["code"] == serde_json::json!(Code::ImportSimModelDropped) {
            *dropped
                .entry(n["details"]["field"].as_str().unwrap().to_owned())
                .or_default() += 1;
        }
    }
    println!("Sim.* fields dropped, by field: {dropped:?}");
    for (k, v) in sym
        .iter()
        .filter(|(k, _)| k.starts_with("refused symbol") || k.starts_with("refused libcomp"))
    {
        got.insert(k.clone(), *v);
    }
    let power = r["notices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == serde_json::json!(Code::ImportPowerSkipped))
        .map(|n| n["details"]["symbols"].as_array().unwrap().len())
        .sum::<usize>();
    println!("KiCad {v}: {got:?}; {power} power symbols skipped");
    println!("footprint libraries with models in {fp_time:?}, symbol libraries in {sym_time:?}");
    for (k, floor) in floors(v) {
        let n = got.get(&k).copied().unwrap_or(0);
        assert!(
            n >= floor,
            "KiCad {v} {k}: {n} imported, pinned.txt records {floor}"
        );
    }
    println!("KiCad {v}: fields read nothing from: {ignored:?}");
    assert!(
        newer.is_empty(),
        "KiCad {v} files newer than ryueda reads: {newer:?}"
    );
    ignored
        .keys()
        .filter(|k| !IGNORED.iter().any(|(f, _)| f == k))
        .map(|k| format!("{v} {k}"))
        .collect()
}

/// KiCad's own USB-C receptacle (ryueda 7.F's review), from the pinned
/// corpus: it imports, and `lib check` passes with its stacked lands
/// (A4 on B9 and A9 on B4 for VBUS, A1 on B12 and A12 on B1 for GND) as
/// `footprint_pads_overlap` warnings, never errors. Read from the fetch,
/// not committed: no KiCad library file is (the owner's decision of
/// 2026-10-28, `docs/claude/ryueda.md`). The default build's
/// `a_usb_c_receptacles_stacked_lands_dont_fail_lib_check` holds the rule
/// on a file of our own.
#[test]
fn kicads_usb_c_receptacle_passes_lib_check_with_overlap_warnings() {
    let Some(dir) = corpus() else { return };
    let file = dir.join(
        "kicad-footprints-9.0.9/Connector_USB.pretty/USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal.kicad_mod",
    );
    let (_dir, mut s) = project();
    let opts = Options {
        paths: vec![file],
        ..Options::default()
    };
    let r = import(&mut s, &opts, None).unwrap();
    assert_eq!(r["refused"], serde_json::json!([]), "{r}");
    let list = ryueda::libcmd::footprint_list(s.project(), None).unwrap();
    let id = list["footprints"][0]["id"].as_str().unwrap().to_owned();
    let listing = ryueda::symlint::Listing {
        summary: false,
        codes: Vec::new(),
    };
    let a = ryueda::symlint::library_check(s.project(), None, None, Some(&id), &listing)
        .unwrap()
        .into_json()
        .expect("lib check passes: no errors");
    assert_eq!(a.result["errors"], 0, "{}", a.result);
    let found: Vec<&str> = a.result["footprints"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    let overlaps = found
        .iter()
        .filter(|c| **c == "footprint_pads_overlap")
        .count();
    assert_eq!(overlaps, 4, "the four stacked pairs: {found:?}");
}

/// #1593: every footprint the package table names exactly is in KiCad
/// 9.0.9, and its patterns find KiCad's plain variants.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test kicad_corpus"
)]
fn the_package_table_names_footprints_kicad_has() {
    let Some(dir) = corpus() else { return };
    let libs = ryueda::kicadlib::Libraries {
        from: ryueda::kicadlib::From::Install,
        symbols: dir.join("kicad-symbols-9.0.9"),
        footprints: dir.join("kicad-footprints-9.0.9"),
        models: Some(dir.join("kicad-packages3D-9.0.9")),
        cache: None,
    };
    let index = libs.footprint_names();
    let missing: Vec<String> = ryueda_parts::package::every_exact()
        .into_iter()
        .filter(|n| index.binary_search(n).is_err())
        .collect();
    assert!(
        missing.is_empty(),
        "the package table names footprints 9.0.9 doesn't hold: {missing:?}"
    );
    use ryueda_parts::category::Category as C;
    use ryueda_parts::package::{Match, footprints};
    for (pkg, cat) in [
        ("QFN-32-EP(5x5)", C::Ic),
        ("QFN-20-EP(3x3)", C::Ic),
        ("TQFP-44(10x10)", C::Ic),
        ("SSOP-20(5.3x7.2)", C::Ic),
    ] {
        let m = footprints(pkg, Some(cat), &index);
        println!("{pkg}: {m:?}");
        assert!(!matches!(m, Match::None), "{pkg} finds nothing");
    }
}
