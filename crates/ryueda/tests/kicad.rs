//! KiCad import of the files in `tests/data/kicad`, which we wrote in
//! KiCad 9's formats (no KiCad library file is committed): what each
//! becomes, that importing again changes nothing, that a dry run writes
//! nothing, and that a changed file is written again in place.

#[path = "support/footprints.rs"]
mod footprints;

use ryueda::error::Code;
use ryueda::footprint::{Drill, Footprint, Model, PadKind, PadShape, Shape};
use ryueda::id::Id;
use ryueda::kicad::import::{Options, import};
use ryueda::libcomp::LibComp;
use ryueda::session::Session;
use ryueda::symbol::{PinType, Side, Symbol};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad")
}

/// Everything committed: both symbol files, every footprint folder, with
/// the folders a symbol's footprints and the models are found in.
fn everything() -> Options {
    let d = data();
    Options {
        paths: vec![
            d.join("symbols/Ryu_Test.kicad_sym"),
            d.join("footprints/Ryu_Test.pretty"),
        ],
        models: vec![d.join("3dmodels")],
        ..Options::default()
    }
}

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

fn read<T: serde::de::DeserializeOwned>(root: &Path, rel: &str) -> T {
    let v: Value = serde_json::from_slice(&std::fs::read(root.join(rel)).unwrap()).unwrap();
    let mut o = v.as_object().unwrap().clone();
    o.remove("kind");
    o.remove("format");
    serde_json::from_value(Value::Object(o)).unwrap()
}

fn codes(r: &Value) -> Vec<String> {
    r["notices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["code"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn kicads_files_import_exactly() {
    let (dir, mut s) = project();
    let root = dir.path();
    let r = import(&mut s, &everything(), None).unwrap();
    assert_eq!(r["refused"], json!([]), "{r}");
    assert_eq!(
        r["symbols"]["added"],
        json!([
            "lib/self/symbol/ryu_test_nand2",
            "lib/self/symbol/ryu_test_r",
            "lib/self/symbol/ryu_test_sensor"
        ])
    );
    assert_eq!(
        r["components"]["added"],
        json!([
            "lib/self/libcomp/ryu_test_nand2",
            "lib/self/libcomp/ryu_test_r",
            "lib/self/libcomp/ryu_test_r_10k",
            "lib/self/libcomp/ryu_test_sensor"
        ])
    );
    assert_eq!(
        r["footprints"]["added"],
        json!([
            "lib/self/footprint/ryu_test_every_pad",
            "lib/self/footprint/ryu_test_r_0402"
        ])
    );
    assert_eq!(
        (&r["models"]["added"], &r["models"]["reused"]),
        (&json!(["every_pad.step", "r_0402.step"]), &json!(0))
    );
    // Each found in the folder given, through the variable its path names.
    let found: Vec<(&str, &str)> = r["models"]["found"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["from"].as_str().unwrap(), f["variable"].as_str().unwrap()))
        .collect();
    assert_eq!(
        found,
        [
            ("given", "KICAD9_3DMODEL_DIR"),
            ("given", "KICAD9_3DMODEL_DIR")
        ]
    );
    let mut notices = codes(&r);
    notices.sort();
    assert_eq!(
        notices,
        [
            // No import_ignored: Every_Pad's net_tie_pad_groups was the
            // one field ignored, and ryueda 16.E reads it.
            "import_demorgan_dropped",
            "import_layer_unmapped",
            "import_power_skipped",
            "import_rounded",
            // The footprint the gates name, and a model the footprint does.
            "import_unresolved",
            "import_unresolved"
        ]
    );
    // The sensor's footprint has pads its symbol doesn't map: warnings.
    let faults = r["faults"].as_array().unwrap();
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0]["reference"], "lib/self/libcomp/ryu_test_sensor");

    // Two gates with a supply unit; their De Morgan style dropped.
    let nand: Symbol = read(root, "library/symbols/ryu_test_nand2.json");
    assert_eq!(
        (nand.units, nand.pins.len(), nand.graphics.len()),
        (3, 8, 3)
    );
    let vdd = &nand.pins["8"];
    assert_eq!(
        (vdd.name.as_str(), vdd.ty, vdd.unit, vdd.side, vdd.at),
        ("VDD", PinType::PowerIn, Some(3), Side::Up, [0, 12_700_000])
    );
    assert_eq!(nand.pins["1"].shape, ryueda::symbol::PinShape::Line);
    // Each imported symbol carries its class, from its prefix and words.
    let class = |id: &str| -> Value {
        let s: Value = serde_json::from_slice(
            &std::fs::read(root.join(format!("library/symbols/{id}.json"))).unwrap(),
        )
        .unwrap();
        s["class"].clone()
    };
    assert_eq!(class("ryu_test_r"), json!("resistor"));
    assert_eq!(class("ryu_test_nand2"), json!("ic"));
    let sensor: Symbol = read(root, "library/symbols/ryu_test_sensor.json");
    let alts: Vec<&str> = sensor.pins["1"]
        .alternates
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(alts, ["GPIO", "TX"]);
    assert_eq!(sensor.pins["4"].ty, PinType::NoConnect);
    assert!(sensor.graphics.values().any(|g| matches!(
        g,
        ryueda::symbol::Graphic::Text {
            rotation_mdeg: 90_000,
            ..
        }
    )));

    // A derived symbol: a component drawn by its parent, with the
    // parent's properties under its own.
    let r10k: LibComp = read(root, "library/components/ryu_test_r_10k.json");
    assert_eq!(r10k.symbol.id.as_str(), "ryu_test_r");
    assert_eq!((r10k.value.as_str(), r10k.prefix.as_str()), ("10k", "R"));
    assert_eq!(
        (r10k.manufacturer.as_str(), r10k.mpn.as_str()),
        ("Yageo", "RC0402FR-0710KL")
    );
    assert_eq!(r10k.offers[0].sku, "C25744");
    assert_eq!(r10k.footprints[0].footprint.id.as_str(), "ryu_test_r_0402");
    let r_comp: LibComp = read(root, "library/components/ryu_test_r.json");
    assert_eq!(
        (r_comp.datasheet.as_str(), r_comp.description.as_str()),
        ("", "Resistor")
    );
    assert_eq!(r_comp.parameters["ki_keywords"], "R res resistor");
    assert!(!root.join("library/components/ryu_test_gnd.json").exists());
    let nand_comp: LibComp = read(root, "library/components/ryu_test_nand2.json");
    assert!(nand_comp.footprints.is_empty());

    // Footprints, y up: every pad form, a keepout, models by their bytes.
    let fp = |id: &str| -> Footprint { read(root, &format!("library/footprints/{id}.json")) };
    let pad = |f: &Footprint, id: &str| f.pads[&Id::parse(id, "pad").unwrap()].clone();
    let r0402 = fp("ryu_test_r_0402");
    assert_eq!(pad(&r0402, "p1").at, [-510_000, 0]);
    assert_eq!(
        pad(&r0402, "p1").shape,
        PadShape::Roundrect { ratio_ppm: 250_000 }
    );
    assert_eq!(r0402.fields.reference.as_ref().unwrap().at, [0, 1_170_000]);
    let every = fp("ryu_test_every_pad");
    // Its `(net_tie_pad_groups "1,2")` (ryueda 16.E).
    assert_eq!(every.net_ties, [["1", "2"]]);
    assert_eq!(pad(&every, "p1").at, [-1_500_000, -500_000]);
    assert_eq!(pad(&every, "p2").kind, PadKind::Through);
    assert_eq!(
        pad(&every, "p2").drill,
        Some(Drill::Slot {
            size: [600_000, 1_200_000],
            offset: [0, -100_000]
        })
    );
    assert_eq!(pad(&every, "p3").number, None);
    assert_eq!(
        pad(&every, "p4").shape,
        PadShape::Trapezoid {
            delta: [200_000, -100_000]
        }
    );
    assert!(matches!(
        pad(&every, "p5").shape,
        PadShape::Chamfered {
            ratio_ppm: 200_000,
            ..
        }
    ));
    assert!(
        matches!(&pad(&every, "p6").shape, PadShape::Custom { primitives, .. } if primitives.len() == 1)
    );
    assert_eq!(
        every.keepouts.values().next().unwrap().polygon[0],
        [-1_000_000, 1_000_000]
    );
    assert!(every.graphics.values().any(|g| g.layer == "edge"));
    assert!(
        every
            .graphics
            .values()
            .all(|g| !matches!(g.shape, Shape::Line { .. }))
    );
    // The .wrl it names is found as the STEP file beside it.
    assert_eq!(every.models.len(), 1);
    assert_eq!(every.models[0].rotation_mdeg, [0, 0, -90_000]);
    for (f, step) in [(&r0402, "R_0402.step"), (&every, "Every_Pad.step")] {
        let Model::Step(m) = &f.models[0].model else {
            unreachable!()
        };
        let bytes = std::fs::read(root.join(&m.path)).unwrap();
        assert_eq!(
            bytes,
            std::fs::read(data().join("3dmodels/Ryu_Test.3dshapes").join(step)).unwrap()
        );
        assert_eq!(m.blake3, blake3::hash(&bytes).to_hex().to_string());
    }
    let attrs = std::fs::read_to_string(root.join(".gitattributes")).unwrap();
    assert_eq!(attrs, ryueda::drivers::with_lines(""));

    // The library holds no error: nothing an import writes is one.
    let p = s.project();
    assert!(p.faults().iter().all(|f| !f.is_error()), "{:?}", p.faults());

    // Again: nothing to write.
    let again = import(&mut s, &everything(), None).unwrap();
    assert_eq!(again["files"], json!([]));
    assert_eq!(again["symbols"]["unchanged"], 3);
    assert_eq!(
        (&again["models"]["added"], &again["models"]["reused"]),
        (&json!([]), &json!(2))
    );
    assert_eq!(again["revision"], r["revision"]);
}

#[test]
fn a_dry_run_writes_nothing_and_a_change_is_written_in_place() {
    let (dir, mut s) = project();
    let root = dir.path();
    let before = s.project().library("self").unwrap().revision.clone();
    let dry = import(
        &mut s,
        &Options {
            dry_run: true,
            ..everything()
        },
        None,
    )
    .unwrap();
    assert_eq!(dry["revision"], json!(before));
    assert!(!dry["files"].as_array().unwrap().is_empty());
    assert!(!root.join("library").exists());
    assert_eq!(
        std::fs::read_to_string(root.join(".gitattributes")).unwrap(),
        ryueda::drivers::with_lines("")
    );

    // A guarded import refuses a stale revision.
    let e = import(&mut s, &everything(), Some("stale")).unwrap_err();
    assert_eq!(e.code, Code::Conflict);
    import(&mut s, &everything(), Some(&before)).unwrap();

    // The library's resistor changes its description in KiCad: imported
    // again, its component is written again, and nothing else.
    let tmp = tempfile::tempdir().unwrap();
    let edited = tmp.path().join("Ryu_Test.kicad_sym");
    let text = std::fs::read_to_string(data().join("symbols/Ryu_Test.kicad_sym")).unwrap();
    std::fs::write(&edited, text.replacen("\"Resistor\"", "\"A resistor\"", 1)).unwrap();
    let r = import(
        &mut s,
        &Options {
            paths: vec![edited],
            ..Options::default()
        },
        None,
    )
    .unwrap();
    // The derived 10k takes its description from the resistor, so it
    // changes too.
    assert_eq!(
        r["components"]["updated"],
        json!([
            "lib/self/libcomp/ryu_test_r",
            "lib/self/libcomp/ryu_test_r_10k"
        ])
    );
    assert_eq!(
        r["files"],
        json!([
            "library/components/ryu_test_r.json",
            "library/components/ryu_test_r_10k.json"
        ])
    );
    let c: LibComp = read(root, "library/components/ryu_test_r.json");
    assert_eq!(c.description, "A resistor");
}

#[test]
fn what_isnt_a_kicad_library_is_refused_before_anything_is_written() {
    let (dir, mut s) = project();
    let tmp = tempfile::tempdir().unwrap();
    let legacy = tmp.path().join("old.lib");
    std::fs::write(&legacy, "EESchema-LIBRARY Version 2.4\n").unwrap();
    let broken = tmp.path().join("Broken.kicad_sym");
    std::fs::write(
        &broken,
        "(kicad_symbol_lib (version 20241209)\n  (symbol \"X\"",
    )
    .unwrap();
    let other = tmp.path().join("notes.txt");
    std::fs::write(&other, "hi").unwrap();
    for (path, code) in [
        (legacy, Code::KicadLegacyUnsupported),
        (broken.clone(), Code::KicadUnreadable),
        (other, Code::InvalidParam),
        (tmp.path().join("missing.kicad_sym"), Code::NotFound),
    ] {
        let mut opts = everything();
        opts.paths.push(path.clone());
        let e = import(&mut s, &opts, None).unwrap_err();
        assert_eq!(e.code, code, "{}: {e}", path.display());
    }
    let e = import(
        &mut s,
        &Options {
            paths: vec![broken],
            ..Options::default()
        },
        None,
    )
    .unwrap_err();
    assert_eq!(
        (e.details["line"].as_u64(), e.details["column"].as_u64()),
        (Some(2), Some(3))
    );
    assert!(!dir.path().join("library").exists());
}

/// A footprint drawn by ops equals, as the shapes a board draws, the same
/// footprint imported from a KiCad file we wrote (design 924).
#[test]
fn an_authored_footprint_is_the_imported_one_as_shapes() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/kicad/footprints/Ryu_Test.pretty/R_0402.kicad_mod"),
    )
    .unwrap();
    let mut notes = ryueda::kicad::Notes::default();
    let imported = ryueda::kicad::footprint::read(&text, &mut notes)
        .unwrap()
        .footprint;
    let mut authored: ryueda::footprint::Footprint =
        serde_json::from_value(serde_json::json!({"name": "R_0402", "mount": "smd"})).unwrap();
    let ops: serde_json::Value = serde_json::from_str(footprints::R_0402).unwrap();
    let none = |_: &str| -> ryueda::error::Result<String> { unreachable!("no models") };
    ryueda::fpedit::apply(
        &mut authored,
        ops.as_array().unwrap(),
        ryueda::units::Unit::Mm,
        &none,
    )
    .unwrap();
    // KiCad's character width counts the gap after each character (#2190):
    // the same number is 8/11 of it here.
    let narrower = |w: &mut i64| *w = (*w * 8 + 5) / 11;
    for f in [&mut authored.fields.reference, &mut authored.fields.value]
        .into_iter()
        .flatten()
    {
        narrower(&mut f.size_nm[0]);
    }
    for g in authored.graphics.values_mut() {
        if let ryueda::footprint::Shape::Text { size_nm, .. } = &mut g.shape {
            narrower(&mut size_nm[0]);
        }
    }
    let (a, b) = (
        ryueda::board::shapes::footprint_alone(&authored),
        ryueda::board::shapes::footprint_alone(&imported),
    );
    assert_eq!(a.layers, b.layers);
    assert_eq!(format!("{:?}", a.pads), format!("{:?}", b.pads));
    assert_eq!(format!("{:?}", a.courtyards), format!("{:?}", b.courtyards));
    assert_eq!(format!("{:?}", a.holes), format!("{:?}", b.holes));
    assert!(ryueda::fplint::lint(&authored).is_empty());
}

/// KiCad's Sim.* fields (ryueda 12.A): bindings written, SPICE files
/// stored byte for byte with what they include, what can't map dropped
/// with its field, and the library judging them clean.
#[test]
fn kicads_simulation_fields_become_bindings() {
    let (dir, mut s) = project();
    let root = dir.path();
    let d = data();
    let opts = Options {
        paths: vec![d.join("symbols/Ryu_Sim.kicad_sym")],
        spice: vec![d.join("spice")],
        ..Options::default()
    };
    let r = import(&mut s, &opts, None).unwrap();
    assert_eq!(r["refused"], json!([]), "{r}");
    assert_eq!(
        r["spice"]["added"],
        json!(["ryu_opamp_parts.lib", "ryu_opamp.lib"]),
        "{r}"
    );
    let c = |id: &str| -> LibComp { read(root, &format!("library/components/{id}.json")) };
    let sim = |id: &str| serde_json::to_value(c(id).sim).unwrap();
    assert_eq!(
        sim("ryu_sim_r_sim"),
        json!({"builtin": "r", "pins": ["1", "2"]})
    );
    assert_eq!(
        sim("ryu_sim_d_sim"),
        json!({"model": {"file": "ryu_opamp_parts.lib", "name": "RYU_DIODE"}, "pins": ["2", "1"]})
    );
    assert_eq!(
        sim("ryu_sim_opamp_sim"),
        json!({"model": {"file": "ryu_opamp.lib", "name": "RYU_OPAMP"}, "pins": ["3", "2", "5", "4", "1"]})
    );
    assert_eq!(sim("ryu_sim_mh_sim"), json!({"exclude": true}));
    assert_eq!(sim("ryu_sim_vsin_sim"), Value::Null);
    assert!(
        !c("ryu_sim_vsin_sim")
            .parameters
            .keys()
            .any(|k| k.starts_with("Sim."))
    );
    let dropped: Vec<&Value> = r["notices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == "import_sim_model_dropped")
        .collect();
    assert_eq!(dropped.len(), 1, "{r}");
    assert_eq!(dropped[0]["details"]["item"], "VSIN_SIM");
    assert_eq!(dropped[0]["details"]["field"], "Sim.Type");
    // A word agents branch on, the sentence in the message (#1484).
    assert_eq!(dropped[0]["details"]["reason"], "waveform");
    assert!(
        dropped[0]["message"]
            .as_str()
            .unwrap()
            .contains("testbench"),
        "{r}"
    );
    // Byte for byte, and Git told so.
    assert_eq!(
        std::fs::read(root.join("library/spice/ryu_opamp.lib")).unwrap(),
        std::fs::read(d.join("spice/ryu_opamp.lib")).unwrap()
    );
    assert!(
        std::fs::read_to_string(root.join(".gitattributes"))
            .unwrap()
            .lines()
            .any(|l| l == "library/spice/** -text")
    );
    assert_eq!(r["faults"], json!([]), "{r}");
    // Importing again changes nothing.
    let again = import(&mut s, &opts, None).unwrap();
    assert_eq!(again["spice"], json!({"added": [], "reused": 2}));
    assert_eq!(again["components"]["added"], json!([]));
    assert_eq!(again["components"]["updated"], json!([]));
}

/// KiCad 10's symbol libraries are folders, one `.kicad_sym` per symbol
/// (`Device.kicad_symdir/R.kicad_sym`): one is read as one library, its
/// name the folder's, a derived symbol finding its parent in another
/// file of it (ryueda 22.C, #1575).
#[test]
fn a_kicad_10_symbol_folder_imports_as_one_library() {
    let (_dir, mut s) = project();
    let opts = Options {
        paths: vec![data().join("symbols/Ryu_Dir.kicad_symdir")],
        ..Options::default()
    };
    let r = import(&mut s, &opts, None).unwrap();
    assert_eq!(r["refused"], json!([]), "{r}");
    assert_eq!(
        r["symbols"]["added"],
        json!(["lib/self/symbol/ryu_dir_r"]),
        "{r}"
    );
    assert_eq!(
        r["components"]["added"],
        json!([
            "lib/self/libcomp/ryu_dir_r",
            "lib/self/libcomp/ryu_dir_r_10k"
        ]),
        "{r}"
    );
    let codes: Vec<&str> = r["notices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["code"].as_str().unwrap())
        .collect();
    assert!(!codes.contains(&"import_version_newer"), "{r}");
}

/// KiCad's `TestPoint` library's footprints import as test points; the
/// same footprint from another library doesn't (ryueda 16.G).
#[test]
fn testpoint_library_footprints_carry_the_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let fp = r#"(footprint "TestPoint_Pad_D1.0mm" (version 20240108) (generator "pcbnew")
  (layer "F.Cu")
  (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask")))"#;
    for lib in ["TestPoint", "Other"] {
        let pretty = tmp.path().join(format!("{lib}.pretty"));
        std::fs::create_dir_all(&pretty).unwrap();
        std::fs::write(pretty.join("TestPoint_Pad_D1.0mm.kicad_mod"), fp).unwrap();
    }
    let (dir, mut s) = project();
    let opts = Options {
        paths: vec![
            tmp.path().join("TestPoint.pretty"),
            tmp.path().join("Other.pretty"),
        ],
        ..Options::default()
    };
    ryueda::kicad::import::import(&mut s, &opts, None).unwrap();
    let root = dir.path();
    let tp: Footprint = read(
        root,
        "library/footprints/testpoint_testpoint_pad_d1_0mm.json",
    );
    let other: Footprint = read(root, "library/footprints/other_testpoint_pad_d1_0mm.json");
    assert_eq!(tp.flags, [ryueda::footprint::Flag::Testpoint]);
    assert!(other.flags.is_empty());
}

/// #2213: `--models` takes the library's own `.3dshapes` folder, or the
/// folder that holds it; another library's has none of its models.
#[test]
fn a_models_folder_may_be_the_library_itself() {
    use ryueda::kicad::vars::Vars;
    let tmp = tempfile::tempdir().unwrap();
    let pretty = tmp.path().join("Ryu.pretty");
    std::fs::create_dir_all(&pretty).unwrap();
    std::fs::write(
        pretty.join("R.kicad_mod"),
        r#"(footprint "R" (version 20241229) (generator "pcbnew")
  (layer "F.Cu")
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu"))
  (model "${KICAD9_3DMODEL_DIR}/Ryu.3dshapes/R.step"))"#,
    )
    .unwrap();
    let models = tmp.path().join("models");
    for lib in ["Ryu.3dshapes", "Other.3dshapes"] {
        std::fs::create_dir_all(models.join(lib)).unwrap();
        std::fs::copy(
            data().join("3dmodels/Ryu_Test.3dshapes/R_0402.step"),
            models.join(lib).join("R.step"),
        )
        .unwrap();
    }
    let opts = Options {
        paths: vec![pretty],
        ..Options::default()
    };
    let added = |given: &std::path::Path| {
        let (_dir, mut s) = project();
        let vars = Vars {
            given: vec![given.to_owned()],
            ..Default::default()
        };
        let r = ryueda::kicad::import::import_with(&mut s, &opts, &vars, None).unwrap();
        r["models"]["added"].clone()
    };
    assert_eq!(added(&models.join("Ryu.3dshapes")), json!(["r.step"]));
    assert_eq!(added(&models), json!(["r.step"]));
    assert_eq!(added(&models.join("Other.3dshapes")), json!([]));
}

/// A KiCad 10 footprint's `${KICAD10_3DMODEL_DIR}` model is found where
/// the variable points, and the answer says where; one found nowhere
/// names the variable and every place tried (ryueda 22.C, #1575).
#[test]
fn a_kicad_10_model_is_found_through_its_variable_and_says_where() {
    use ryueda::kicad::vars::Vars;
    let tmp = tempfile::tempdir().unwrap();
    let pretty = tmp.path().join("Ryu.pretty");
    std::fs::create_dir_all(&pretty).unwrap();
    std::fs::write(
        pretty.join("R.kicad_mod"),
        r#"(footprint "R" (version 20260206) (generator "pcbnew")
  (layer "F.Cu")
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu"))
  (model "${KICAD10_3DMODEL_DIR}/Ryu.3dshapes/R.step"))"#,
    )
    .unwrap();
    let models = tmp.path().join("models");
    std::fs::create_dir_all(models.join("Ryu.3dshapes")).unwrap();
    std::fs::copy(
        data().join("3dmodels/Ryu_Test.3dshapes/R_0402.step"),
        models.join("Ryu.3dshapes/R.step"),
    )
    .unwrap();
    let opts = Options {
        paths: vec![pretty.clone()],
        ..Options::default()
    };
    let codes = |r: &Value| -> Vec<String> {
        r["notices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["code"].as_str().unwrap().to_owned())
            .collect()
    };

    // Not given: found by the variable alone.
    let (_dir, mut s) = project();
    let vars = Vars {
        env: [(
            "KICAD10_3DMODEL_DIR".to_owned(),
            models.display().to_string(),
        )]
        .into(),
        ..Default::default()
    };
    let r = ryueda::kicad::import::import_with(&mut s, &opts, &vars, None).unwrap();
    assert_eq!(r["models"]["added"], json!(["r.step"]), "{r}");
    assert_eq!(r["models"]["found"][0]["from"], "environment", "{r}");
    assert_eq!(
        r["models"]["found"][0]["variable"], "KICAD10_3DMODEL_DIR",
        "{r}"
    );
    assert!(
        !codes(&r).contains(&"import_version_newer".to_owned()),
        "{r}"
    );
    assert!(!codes(&r).contains(&"import_unresolved".to_owned()), "{r}");

    // Nowhere: the warning names the variable and every place tried.
    let (_dir2, mut s2) = project();
    let none = Vars {
        given: vec![tmp.path().join("nowhere")],
        installs: vec![tmp.path().join("no-kicad")],
        ..Default::default()
    };
    let r = ryueda::kicad::import::import_with(&mut s2, &opts, &none, None).unwrap();
    let n = r["notices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["code"] == "import_unresolved")
        .unwrap();
    assert_eq!(
        n["details"]["variables"],
        json!(["KICAD10_3DMODEL_DIR"]),
        "{n}"
    );
    let tried: Vec<&str> = n["details"]["tried"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["from"].as_str().unwrap())
        .collect();
    assert_eq!(tried, ["given", "default"], "{n}");
    assert!(r["models"].get("found").is_none(), "{r}");
}

/// A KiCad symbol whose footprint has no pad for one of its pins (KiCad
/// 9.0.9's IR4302 on PQFN-44 has no pads 15, 18, 25 or 28) imports as it
/// did in 0.12: the library's own checks report the pin, and the import
/// isn't refused for the errors it brings (#1807; ryueda 15.A had sent
/// library imports through the judging write path).
#[test]
fn a_symbol_with_a_pin_its_footprint_lacks_imports_and_is_reported() {
    let (_dir, mut s) = project();
    let src = tempfile::tempdir().unwrap();
    let sym = src.path().join("Ryu_Gap.kicad_sym");
    std::fs::write(
        &sym,
        r#"(kicad_symbol_lib
	(version 20241209)
	(generator "ryueda_tests")
	(generator_version "9.0")
	(symbol "AMP"
		(exclude_from_sim no)
		(in_bom yes)
		(on_board yes)
		(property "Reference" "U"
			(at 0 0 0)
		)
		(property "Value" "AMP"
			(at 0 0 0)
		)
		(property "Footprint" "Ryu_Gap:Gap"
			(at 0 0 0)
			(hide yes)
		)
		(symbol "AMP_1_1"
			(pin power_in line
				(at 0 3.81 270)
				(length 1.27)
				(name "VCC")
				(number "1")
			)
			(pin power_in line
				(at 0 -3.81 90)
				(length 1.27)
				(name "COM")
				(number "2")
			)
			(pin power_in line
				(at 2.54 -3.81 90)
				(length 1.27)
				(name "COM")
				(number "3")
			)
		)
		(embedded_fonts no)
	)
)
"#,
    )
    .unwrap();
    let pretty = src.path().join("Ryu_Gap.pretty");
    std::fs::create_dir(&pretty).unwrap();
    std::fs::write(
        pretty.join("Gap.kicad_mod"),
        r#"(footprint "Gap"
	(version 20241229)
	(generator "ryueda_tests")
	(layer "F.Cu")
	(attr smd)
	(pad "1" smd rect
		(at -0.51 0)
		(size 0.54 0.64)
		(layers "F.Cu" "F.Mask" "F.Paste")
	)
	(pad "2" smd rect
		(at 0.51 0)
		(size 0.54 0.64)
		(layers "F.Cu" "F.Mask" "F.Paste")
	)
	(embedded_fonts no)
)
"#,
    )
    .unwrap();
    let opts = Options {
        paths: vec![sym, pretty],
        ..Options::default()
    };
    let r = import(&mut s, &opts, None).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert_eq!(
        r["components"]["added"],
        json!(["lib/self/libcomp/ryu_gap_amp"]),
        "{r}"
    );
    // The library's own check still names the pin with no pad.
    let found: Vec<Code> = s.project().faults().iter().map(|f| f.error.code).collect();
    assert!(found.contains(&Code::PinWithoutPad), "{found:?}");
}
