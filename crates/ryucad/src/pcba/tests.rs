//! PCBA imports (ryueda 9.B): planning, refusals, heights and updates,
//! against `ryu_mcad::testing::two_parts()` and the committed test
//! models.

use crate::testing::{call, fresh};
use ryu_mcad as mcad;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(crate) fn model_bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ryueda/tests/data/models")
            .join(format!("{name}.step")),
    )
    .unwrap()
}

/// `two_parts()` with U1's model the real box, its bytes beside it.
pub(crate) fn two_parts() -> (mcad::Pcba, Vec<u8>) {
    let bytes = model_bytes("box_1x2x3");
    let b3 = blake3::hash(&bytes).to_hex().to_string();
    let mut d = mcad::testing::two_parts();
    let u1 = d.parts.get_mut("s1/u1").unwrap();
    u1.models[0].model = mcad::ModelRef::Step {
        file: format!("models/{b3}.step"),
        blake3: b3,
    };
    (d, bytes)
}

/// The document and its model laid out in a folder outside the project;
/// the document's path.
pub(crate) fn laid_out(d: &mcad::Pcba, model: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("models")).unwrap();
    for p in d.parts.values() {
        for m in &p.models {
            if let mcad::ModelRef::Step { file, .. } = &m.model {
                std::fs::write(dir.path().join(file), model).unwrap();
            }
        }
    }
    let path = dir.path().join("two.pcba.json");
    std::fs::write(&path, mcad::to_text(d)).unwrap();
    (dir, path)
}

fn import(
    s: &mut crate::session::Session,
    path: &Path,
    extra: Value,
) -> crate::error::Result<Value> {
    let mut p = json!({"path": path.to_string_lossy(), "solid": true});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    call(s, "import", p)
}

#[test]
fn a_pcba_is_an_assembly_of_its_board_and_its_parts() {
    let (d, model) = two_parts();
    let (_out, path) = laid_out(&d, &model);
    let (dir, mut s) = fresh();
    let a = import(&mut s, &path, json!({})).unwrap();
    assert_eq!(a["pcba"]["assembly"], "two", "{a}");
    assert_eq!(a["pcba"]["board"], "two-board");
    assert!(dir.path().join("imports/two.pcba.json").is_file());
    let models = a["pcba"]["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    assert!(
        dir.path()
            .join(models[0]["file"].as_str().unwrap())
            .is_file()
    );
    let p = s.project();
    let asm = p
        .part(&crate::doc::id::Id::parse("two", "part").unwrap())
        .unwrap();
    let instances: Vec<_> = asm
        .features
        .values()
        .flatten()
        .filter_map(|f| f.instance())
        .collect();
    // The board, and U1's model; R1 has none.
    assert_eq!(instances.len(), 2);
    let u1 = instances.iter().find(|i| i.pcba.is_some()).unwrap();
    assert_eq!(u1.pcba.as_ref().unwrap().occurrence, "s1/u1");
    assert!(u1.fixed);
    // At (5, 5) mm, turned a quarter (KiCad's 90 about z is clockwise),
    // raised 0.1 mm.
    assert_eq!(u1.pose.origin_m, [0.005, 0.005, 0.0001]);
    assert_eq!(u1.pose.x, [0.0, -1.0, 0.0]);
    // Every feature built.
    for part in a["parts"].as_array().unwrap() {
        for f in part["features"].as_array().unwrap() {
            assert_ne!(f["ok"], false, "{f}");
        }
    }
}

#[test]
fn a_dry_run_writes_nothing_and_answers_the_same() {
    let (d, model) = two_parts();
    let (_out, path) = laid_out(&d, &model);
    let (dir, mut s) = fresh();
    let dry = import(&mut s, &path, json!({"dry_run": true})).unwrap();
    assert_eq!(dry["dry_run"], true);
    assert!(!dir.path().join("imports").exists());
    let real = import(&mut s, &path, json!({})).unwrap();
    assert_eq!(dry["pcba"]["assembly"], real["pcba"]["assembly"]);
    assert_eq!(
        dry["parts"].as_array().unwrap().len(),
        real["parts"].as_array().unwrap().len()
    );
}

#[test]
fn a_dnp_part_gets_no_instance_and_is_named() {
    let (mut d, model) = two_parts();
    d.parts.get_mut("s1/u1").unwrap().dnp = true;
    let (_out, path) = laid_out(&d, &model);
    let (_dir, mut s) = fresh();
    let a = import(&mut s, &path, json!({})).unwrap();
    assert_eq!(a["pcba"]["dnp"], json!(["s1/u1"]));
}

mod heights {
    use super::*;

    /// The box's model part's heights when U1 sits on `side`, unturned.
    fn of(side: mcad::Side) -> Value {
        let (mut d, model) = two_parts();
        let u1 = d.parts.get_mut("s1/u1").unwrap();
        u1.side = side;
        u1.rotation_mdeg = 0;
        u1.models[0].offset_nm = [0; 3];
        u1.models[0].rotation_mdeg = [0; 3];
        let (_out, path) = laid_out(&d, &model);
        let (_dir, mut s) = fresh();
        let a = import(&mut s, &path, json!({})).unwrap();
        let part = a["pcba"]["models"][0]["part"].as_str().unwrap().to_owned();
        a["heights"][part.as_str()].clone()
    }

    #[test]
    fn a_top_part_stands_its_height_above_the_board() {
        assert_eq!(
            of(mcad::Side::Top),
            json!({"above_nm": 3_000_000, "below_nm": 0})
        );
    }

    #[test]
    fn a_bottom_part_hangs_its_height_below_the_board() {
        assert_eq!(
            of(mcad::Side::Bottom),
            json!({"above_nm": 0, "below_nm": 3_000_000})
        );
    }
}

mod refusals {
    use super::*;
    use crate::error::Code;

    /// A model file with nothing to import: the smoke library's KiCad stub
    /// (ryueda 9.D), a lone point.
    const LONE_POINT: &[u8] = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('empty'),'2;1');\nFILE_NAME('empty','',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";

    /// `import` of `text` as `two.pcba.json`, laid out with the box model:
    /// its error, after checking nothing was written.
    fn refused(
        d: &mcad::Pcba,
        text: Option<String>,
        change: impl FnOnce(&Path),
    ) -> crate::error::Error {
        let (_, model) = two_parts();
        let (out, path) = laid_out(d, &model);
        if let Some(t) = text {
            std::fs::write(&path, t).unwrap();
        }
        change(out.path());
        let (dir, mut s) = fresh();
        let e = import(&mut s, &path, json!({})).unwrap_err();
        assert!(!dir.path().join("imports").exists(), "{e:?}");
        e
    }

    #[test]
    fn a_broken_document_is_unreadable_where_it_breaks() {
        let (d, _) = two_parts();
        let text = r#"{"kind": "ryu.pcba", "format": 1, "board": 5}"#.to_owned();
        let e = refused(&d, Some(text), |_| {});
        assert_eq!(e.code, Code::PcbaUnreadable, "{e:?}");
        assert!(e.details["pointer"].is_string(), "{e:?}");
    }

    #[test]
    fn a_newer_format_is_refused() {
        let (d, _) = two_parts();
        let text = mcad::to_text(&d).replacen("\"format\": 1", "\"format\": 2", 1);
        let e = refused(&d, Some(text), |_| {});
        assert_eq!(e.code, Code::PcbaFormatTooNew, "{e:?}");
    }

    #[test]
    fn a_missing_model_is_named_by_occurrence_and_file() {
        let (d, _) = two_parts();
        let e = refused(&d, None, |out| {
            std::fs::remove_dir_all(out.join("models")).unwrap();
        });
        assert_eq!(e.code, Code::PcbaModelMissing, "{e:?}");
        assert_eq!(e.details["occurrence"], "s1/u1");
        assert!(e.details["file"].as_str().unwrap().starts_with("models/"));
    }

    #[test]
    fn a_changed_model_says_what_was_expected_and_found() {
        let (d, _) = two_parts();
        let e = refused(&d, None, |out| {
            for f in std::fs::read_dir(out.join("models")).unwrap() {
                std::fs::write(f.unwrap().path(), b"other").unwrap();
            }
        });
        assert_eq!(e.code, Code::PcbaModelChanged, "{e:?}");
        assert_eq!(
            e.details["found"],
            blake3::hash(b"other").to_hex().to_string()
        );
        assert!(e.details["expected"].is_string());
    }

    #[test]
    fn a_ryucad_model_of_an_unknown_part_is_refused() {
        let (mut d, _) = two_parts();
        d.parts.get_mut("s1/u1").unwrap().models[0].model = mcad::ModelRef::Ryucad {
            project: "../mech".into(),
            part: "nope".into(),
            rev: "working".into(),
        };
        let e = refused(&d, None, |_| {});
        assert_eq!(e.code, Code::PcbaPartNotFound, "{e:?}");
        assert_eq!(e.details["part"], "nope");
    }

    #[test]
    fn a_scaled_model_warns_and_is_left_out() {
        let (mut d, model) = two_parts();
        d.parts.get_mut("s1/u1").unwrap().models[0].scale_ppm = [2_000_000, 1_000_000, 1_000_000];
        let (_out, path) = laid_out(&d, &model);
        let (_dir, mut s) = fresh();
        let a = import(&mut s, &path, json!({})).unwrap();
        assert_eq!(
            a["warnings"],
            json!([{"code": "pcba_model_scaled", "occurrence": "s1/u1", "footprint": "lib/self/footprint/soic8"}])
        );
        let asm = s
            .project()
            .part(&crate::doc::id::Id::parse("two", "part").unwrap())
            .unwrap()
            .clone();
        let n = asm
            .features
            .values()
            .flatten()
            .filter_map(|f| f.instance())
            .count();
        assert_eq!(n, 1, "the board alone");
    }

    /// A model file with nothing to import (the smoke library's KiCad
    /// stub, a lone point; ryueda 9.D): no part is made of it, its
    /// placements get no instance, and the board and the rest still
    /// import.
    #[test]
    fn a_model_with_no_body_warns_and_is_left_out() {
        let bytes = LONE_POINT.to_vec();
        let b3 = blake3::hash(&bytes).to_hex().to_string();
        let mut d = mcad::testing::two_parts();
        d.parts.get_mut("s1/u1").unwrap().models[0].model = mcad::ModelRef::Step {
            file: format!("models/{b3}.step"),
            blake3: b3.clone(),
        };
        let (_out, path) = laid_out(&d, &bytes);
        let (_dir, mut s) = fresh();
        let a = import(&mut s, &path, json!({})).unwrap();
        assert_eq!(
            a["warnings"],
            json!([{"code": "pcba_model_empty", "blake3": b3, "occurrences": ["s1/u1"]}]),
            "{a}"
        );
        assert_eq!(a["pcba"]["models"], json!([]), "{a}");
        let asm = s
            .project()
            .part(&crate::doc::id::Id::parse("two", "part").unwrap())
            .unwrap()
            .clone();
        let n = asm
            .features
            .values()
            .flatten()
            .filter_map(|f| f.instance())
            .count();
        assert_eq!(n, 1, "the board alone");
    }

    /// #1400's case as committed files, for release 12.B's e2e to import
    /// without ryueda: `two_parts()` with U1 the committed box and R1 the
    /// lone point. `UPDATE_FIXTURES=1` writes them.
    #[test]
    fn the_committed_empty_model_fixture() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/pcba/empty-model");
        let (mut d, model) = two_parts();
        let b3 = blake3::hash(LONE_POINT).to_hex().to_string();
        d.parts.get_mut("r1").unwrap().models = vec![mcad::Model {
            model: mcad::ModelRef::Step {
                file: format!("models/{b3}.step"),
                blake3: b3.clone(),
            },
            offset_nm: [0, 0, 0],
            rotation_mdeg: [0, 0, 0],
            scale_ppm: [1_000_000; 3],
        }];
        let mcad::ModelRef::Step { file: box_file, .. } = &d.parts["s1/u1"].models[0].model else {
            unreachable!("two_parts() gives U1 a STEP model")
        };
        let files = [
            ("two.pcba.json".to_owned(), mcad::to_text(&d).into_bytes()),
            (box_file.clone(), model),
            (format!("models/{b3}.step"), LONE_POINT.to_vec()),
        ];
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            for (f, bytes) in &files {
                std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
                std::fs::write(dir.join(f), bytes).unwrap();
            }
        }
        for (f, bytes) in &files {
            let on_disk = std::fs::read(dir.join(f)).unwrap_or_default();
            assert!(
                &on_disk == bytes,
                "{f} differs: UPDATE_FIXTURES=1 writes it"
            );
        }
        let (_dir, mut s) = fresh();
        let a = import(&mut s, &dir.join("two.pcba.json"), json!({})).unwrap();
        assert_eq!(
            a["warnings"],
            json!([{"code": "pcba_model_empty", "blake3": b3, "occurrences": ["r1"]}]),
            "{a}"
        );
        assert_eq!(a["pcba"]["models"].as_array().map(Vec::len), Some(1), "{a}");
    }

    #[test]
    fn a_model_that_cant_be_healed_fails_its_part_alone() {
        // OCCT's sheet offset from a spline: ryustep refuses it.
        let bytes = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../ryustep/tests/data/occt/offset_sheet.stp"),
        )
        .unwrap();
        let b3 = blake3::hash(&bytes).to_hex().to_string();
        let mut d = mcad::testing::two_parts();
        d.parts.get_mut("s1/u1").unwrap().models[0].model = mcad::ModelRef::Step {
            file: format!("models/{b3}.step"),
            blake3: b3,
        };
        let (_out, path) = laid_out(&d, &bytes);
        let (_dir, mut s) = fresh();
        let a = import(&mut s, &path, json!({})).unwrap();
        let model = a["pcba"]["models"][0]["part"].as_str().unwrap();
        for part in a["parts"].as_array().unwrap() {
            for f in part["features"].as_array().unwrap() {
                if part["part"] == model {
                    assert_eq!(f["error"]["code"], "import_failed", "{f}");
                } else {
                    assert_ne!(f["ok"], false, "{f}");
                }
            }
        }
    }
}

#[test]
fn doctor_finds_a_pcba_imports_files_used() {
    let (d, model) = two_parts();
    let (_out, path) = laid_out(&d, &model);
    let (dir, mut s) = fresh();
    import(&mut s, &path, json!({})).unwrap();
    let issues: Vec<_> = crate::doctor::diagnose(dir.path())
        .into_iter()
        .filter(|i| i.code.starts_with("import_") || i.code.starts_with("unknown"))
        .collect();
    assert!(issues.is_empty(), "{issues:?}");
    // The document replaced by hand is its board blank's changed file.
    std::fs::write(dir.path().join("imports/two.pcba.json"), b"{}").unwrap();
    let codes: Vec<_> = crate::doctor::diagnose(dir.path())
        .into_iter()
        .map(|i| i.code)
        .collect();
    assert!(codes.contains(&"import_file_changed"), "{codes:?}");
}

mod update {
    use super::*;
    use crate::doc::files::Feature;
    use crate::doc::id::Id;

    /// `two_parts()` with R1 given U1's model too.
    fn both_placed() -> (mcad::Pcba, Vec<u8>) {
        let (mut d, model) = two_parts();
        let m = d.parts["s1/u1"].models[0].clone();
        d.parts.get_mut("r1").unwrap().models = vec![m];
        (d, model)
    }

    /// Assembly `two`'s instances: ID, the part placed, and the pose's
    /// origin.
    fn placed(s: &mut crate::session::Session) -> BTreeMap<String, (String, [f64; 3])> {
        let asm = s
            .project()
            .part(&Id::parse("two", "part").unwrap())
            .unwrap()
            .clone();
        asm.order()
            .iter()
            .filter_map(|fid| match asm.features.get(fid) {
                Some(Ok(Feature::Instance(i))) => {
                    Some((fid.to_string(), (i.part.to_string(), i.pose.origin_m)))
                }
                _ => None,
            })
            .collect()
    }

    fn update(s: &mut crate::session::Session, d: &mcad::Pcba, model: &[u8]) -> Value {
        let (_out, path) = laid_out(d, model);
        import(s, &path, json!({"update": "imports/two.pcba.json"})).unwrap()
    }

    use std::collections::BTreeMap;

    fn mated(s: &mut crate::session::Session, instance: &str) {
        call(
            s,
            "feature.edit",
            json!({"part": "two", "id": instance, "fixed": false}),
        )
        .unwrap();
        call(
            s,
            "feature.add",
            json!({"part": "two", "type": "mate", "id": "m", "form": "fastened",
                   "a": "two/board", "b": format!("two/{instance}")}),
        )
        .unwrap();
    }

    #[test]
    fn an_update_follows_the_document_by_occurrence() {
        let (d, model) = both_placed();
        let (_out, path) = laid_out(&d, &model);
        let (dir, mut s) = fresh();
        import(&mut s, &path, json!({})).unwrap();
        // The same bytes change nothing.
        let files = crate::session::files(dir.path()).unwrap();
        let same = update(&mut s, &d, &model);
        assert_eq!(same["update"], true, "{same}");
        assert_eq!(crate::session::files(dir.path()).unwrap(), files);
        mated(&mut s, "s1-u1");
        let before = placed(&mut s);
        assert!(before.contains_key("r1"), "{before:?}");
        // U1 moved 1 mm, R1 gone, C1 new, the via moved.
        let mut d2 = d.clone();
        d2.parts.get_mut("s1/u1").unwrap().at[0] += 1_000_000;
        let r1 = d2.parts.remove("r1").unwrap();
        d2.parts.insert(
            "c1".into(),
            mcad::Part {
                designator: "C1".into(),
                at: [12_000_000, 3_000_000],
                side: mcad::Side::Top,
                ..r1
            },
        );
        d2.board.holes[0].at[0] += 1_000_000;
        let v = update(&mut s, &d2, &model);
        assert_eq!(v["vanished"], json!(["r1"]), "{v}");
        assert!(v.get("kept").is_none(), "{v}");
        let after = placed(&mut s);
        assert!(!after.contains_key("r1"), "{after:?}");
        assert!(after.contains_key("c1"), "{after:?}");
        let (part, origin) = &after["s1-u1"];
        assert_eq!(part, &before["s1-u1"].0, "the same model part");
        // Where the document puts it now, 1 mm along.
        assert_eq!(*origin, [0.006, 0.005, 0.0001]);
        // The mate holds, and every feature builds.
        for p in v["parts"].as_array().unwrap() {
            for f in p["features"].as_array().unwrap() {
                assert_ne!(f["ok"], false, "{f}");
            }
        }
        let r = call(&mut s, "rebuild", json!({"part": "two"})).unwrap();
        assert_eq!(r["parts"][0]["failed"], 0, "{r}");
        // The blank reads the new bytes.
        let board = s
            .project()
            .part(&Id::parse("two-board", "part").unwrap())
            .unwrap()
            .clone();
        let Some(Ok(Feature::BoardBlank(b))) =
            board.features.get(&Id::parse("blank", "feature").unwrap())
        else {
            panic!("no blank")
        };
        assert_eq!(
            b.file.blake3,
            blake3::hash(mcad::to_text(&d2).as_bytes())
                .to_hex()
                .to_string()
        );
    }

    #[test]
    fn a_vanished_part_a_mate_reads_is_kept_and_warned() {
        let (d, model) = both_placed();
        let (_out, path) = laid_out(&d, &model);
        let (_dir, mut s) = fresh();
        import(&mut s, &path, json!({})).unwrap();
        mated(&mut s, "r1");
        let mut d2 = d.clone();
        d2.parts.remove("r1");
        let v = update(&mut s, &d2, &model);
        assert_eq!(v["kept"], json!([{"part": "two", "instance": "r1"}]), "{v}");
        assert!(
            v["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["code"] == "import_usage_missing"),
            "{v}"
        );
        assert!(placed(&mut s).contains_key("r1"));
    }

    #[test]
    fn a_part_made_dnp_goes_as_a_vanished_one_and_comes_back_with_its_id() {
        let (d, model) = both_placed();
        let (_out, path) = laid_out(&d, &model);
        let (_dir, mut s) = fresh();
        import(&mut s, &path, json!({})).unwrap();
        let mut dnp = d.clone();
        dnp.parts.get_mut("s1/u1").unwrap().dnp = true;
        // No mate: deleted.
        update(&mut s, &dnp, &model);
        assert!(!placed(&mut s).contains_key("s1-u1"));
        // Fitted again: back under the same ID.
        update(&mut s, &d, &model);
        assert!(placed(&mut s).contains_key("s1-u1"));
        // With a mate: kept and warned.
        mated(&mut s, "s1-u1");
        let v = update(&mut s, &dnp, &model);
        assert_eq!(
            v["kept"],
            json!([{"part": "two", "instance": "s1-u1"}]),
            "{v}"
        );
        assert!(placed(&mut s).contains_key("s1-u1"));
    }
}

#[test]
fn doctors_repair_of_a_replaced_pcba_document_updates_by_occurrence() {
    let (d, model) = two_parts();
    let (_out, path) = laid_out(&d, &model);
    let (dir, mut s) = fresh();
    import(&mut s, &path, json!({})).unwrap();
    drop(s);
    let mut moved = d.clone();
    moved.parts.get_mut("s1/u1").unwrap().at[0] += 1_000_000;
    std::fs::write(
        dir.path().join("imports/two.pcba.json"),
        mcad::to_text(&moved),
    )
    .unwrap();
    let v = crate::doctor::report(dir.path()).unwrap();
    let ids: Vec<String> = v["issues"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|i| i["repairs"].as_array().unwrap().iter())
        .filter_map(|r| {
            r["id"]
                .as_str()
                .filter(|id| id.contains("import_update"))
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(ids.len(), 1, "{v}");
    crate::doctor::repair(dir.path(), &ids, &Default::default()).unwrap();
    let p = crate::doc::project::Project::load(dir.path()).unwrap();
    let asm = p
        .part(&crate::doc::id::Id::parse("two", "part").unwrap())
        .unwrap();
    let u1 = asm
        .features
        .values()
        .flatten()
        .filter_map(|f| f.instance())
        .find(|i| i.pcba.is_some())
        .unwrap();
    assert_eq!(u1.pose.origin_m, [0.006, 0.005, 0.0001]);
    assert!(
        crate::doctor::diagnose(dir.path())
            .iter()
            .all(|i| i.code != "import_file_changed")
    );
}

mod review {
    use super::*;
    use crate::doc::files::Feature;
    use crate::doc::id::Id;

    fn instances(s: &mut crate::session::Session) -> Vec<(String, crate::doc::assembly::Instance)> {
        let asm = s
            .project()
            .part(&Id::parse("two", "part").unwrap())
            .unwrap()
            .clone();
        asm.order()
            .iter()
            .filter_map(|fid| match asm.features.get(fid) {
                Some(Ok(Feature::Instance(i))) => Some((fid.to_string(), i.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn occurrences_whose_ids_collide_each_keep_an_instance() {
        let (mut d, model) = two_parts();
        let u1 = d.parts["s1/u1"].clone();
        // `s1-u1` names as `s1/u1` does, and `board` as the board's own.
        d.parts.insert("s1-u1".into(), u1.clone());
        d.parts.insert("board".into(), u1.clone());
        let mut two = u1;
        two.models.push(two.models[0].clone());
        d.parts.insert("u1".into(), two.clone());
        // `u1`'s second model is `u1-2`, as this occurrence is.
        d.parts.insert("u1-2".into(), two);
        let (_out, path) = laid_out(&d, &model);
        let (_dir, mut s) = fresh();
        import(&mut s, &path, json!({})).unwrap();
        let got = instances(&mut s);
        // The board, then 2 + 2 + 1 + 1 + 1 models.
        assert_eq!(
            got.len(),
            8,
            "{:?}",
            got.iter().map(|(f, _)| f).collect::<Vec<_>>()
        );
        let board = got.iter().find(|(f, _)| f == "board").unwrap();
        assert!(board.1.pcba.is_none(), "the board's own instance");
        assert_eq!(board.1.part.as_str(), "two-board");
        let mut occurrences: Vec<&str> = got
            .iter()
            .filter_map(|(_, i)| i.pcba.as_ref().map(|u| u.occurrence.as_str()))
            .collect();
        occurrences.sort_unstable();
        assert_eq!(
            occurrences,
            ["board", "s1-u1", "s1/u1", "u1", "u1", "u1-2", "u1-2"]
        );
    }

    #[test]
    fn a_ryucad_model_at_a_git_revision_is_refused_where_it_is() {
        let (mut d, model) = two_parts();
        d.parts.get_mut("s1/u1").unwrap().models[0].model = mcad::ModelRef::Ryucad {
            project: "../mech".into(),
            part: "nope".into(),
            rev: "v1".into(),
        };
        let (_out, path) = laid_out(&d, &model);
        let (dir, mut s) = fresh();
        let e = import(&mut s, &path, json!({})).unwrap_err();
        assert_eq!(e.code, crate::error::Code::PcbaUnreadable, "{e:?}");
        assert_eq!(
            e.details["pointer"],
            "/parts/s1~1u1/models/0/model/ryucad/rev"
        );
        assert!(!dir.path().join("imports").exists());
    }

    #[test]
    fn an_import_of_a_pcba_is_one_change_undone_whole() {
        use crate::live::Live;
        use crate::testing::call_live;
        let (d, model) = two_parts();
        let (_out, path) = laid_out(&d, &model);
        let (dir, mut s) = fresh();
        let before = crate::session::files(dir.path()).unwrap();
        let mut live = Live::new();
        call_live(
            &mut s,
            &mut live,
            None,
            "import",
            json!({"path": path.to_string_lossy(), "solid": true}),
        )
        .unwrap();
        assert!(dir.path().join("imports/two.pcba.json").is_file());
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        let mut after = crate::session::files(dir.path()).unwrap();
        after.retain(|p| before.contains(p));
        assert_eq!(after, before);
        let left: Vec<_> = crate::session::files(dir.path())
            .unwrap()
            .into_iter()
            .filter(|p| !before.contains(p))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_frame_places_the_board_and_every_model_after_it() {
        let (mut d, model) = two_parts();
        // A quarter turn about z, and 1 m along x.
        d.frame = Some(mcad::Frame {
            origin_nm: [1_000_000_000, 0, 0],
            rotation_q30: [759_250_125, 0, 0, 759_250_125],
        });
        let (_out, path) = laid_out(&d, &model);
        let (_dir, mut s) = fresh();
        import(&mut s, &path, json!({})).unwrap();
        let got = instances(&mut s);
        let board = &got.iter().find(|(f, _)| f == "board").unwrap().1;
        let b = board.pose.origin_m;
        assert!(
            (b[0] - 1.0).abs() < 1e-12 && b[1] == 0.0 && b[2] == 0.0,
            "{b:?}"
        );
        assert_eq!(board.pose.x, [0.0, 1.0, 0.0]);
        // U1 at (5, 5) mm, raised 0.1 mm, its x turned to -y by KiCad's
        // 90° and then to +x by the frame's quarter turn.
        let u1 = &got.iter().find(|(f, _)| f == "s1-u1").unwrap().1;
        let o = u1.pose.origin_m;
        assert!(
            (o[0] - 0.995).abs() < 1e-12 && (o[1] - 0.005).abs() < 1e-12,
            "{o:?}"
        );
        assert!((o[2] - 0.0001).abs() < 1e-12, "{o:?}");
        assert_eq!(u1.pose.x, [1.0, 0.0, 0.0]);
    }
}
