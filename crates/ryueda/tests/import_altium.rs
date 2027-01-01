//! Altium projects (ryueda 11.D): the generator's projects read back,
//! the fixture project written (ignored, by hand), and the import model's
//! netlist against the source's.

#[path = "support/altium_project.rs"]
mod altium_project;
#[path = "support/netlist.rs"]
mod netlist;

use altium_project::Spec;
use netlist::netlist;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn the_altium_generator_writes_what_the_reader_reads() {
    let dir = tempfile::tempdir().unwrap();
    let spec = Spec {
        channels: 2,
        parts: 3,
        scope: 2,
        board: true,
        value: "1k",
        track_mil: 10,
    };
    let (p, want) = altium_project::write(dir.path(), &spec);
    let (m, files) = ryueda::altium::project::read(&p, &ryu_session::job::Job::default()).unwrap();
    assert_eq!(files.len(), 4);
    assert_eq!(netlist(&m), want);
    let b = m.boards.values().next().unwrap();
    assert_eq!(b.placements.len(), 6, "every part placed");
    assert_eq!(b.vias.len(), 1);
    assert!(b.pours.values().any(|p| p.1.whole), "the plane");
    assert!(b.pours.values().any(|p| !p.1.whole), "the pour");
    assert_eq!(b.rules.clearance_nm, Some(152_400));
    let lf = m.library.footprints.values().next().unwrap();
    assert_eq!(lf.models.len(), 1, "the embedded model");
    let codes: BTreeSet<String> = m
        .notes
        .iter()
        .map(|n| format!("{:?}", n.0.error.code))
        .collect();
    for bad in ["ImportDropped", "ImportRuleDropped", "ImportSymbolDiffers"] {
        assert!(!codes.contains(bad), "{bad}: {:?}", m.notes);
    }
    // The same spec gives the same bytes.
    let dir2 = tempfile::tempdir().unwrap();
    altium_project::write(dir2.path(), &spec);
    for f in ["gen.PrjPcb", "top.SchDoc", "chan.SchDoc", "gen.PcbDoc"] {
        assert_eq!(
            std::fs::read(dir.path().join(f)).unwrap(),
            std::fs::read(dir2.path().join(f)).unwrap(),
            "{f}"
        );
    }
}

/// The fixture project's spec: two channels of three resistors, the
/// board (`tests/data/altium/project`, written by `write_the_fixture`).
pub const FIXTURE: Spec = Spec {
    channels: 2,
    parts: 3,
    scope: 2,
    board: true,
    value: "1k",
    track_mil: 10,
};

/// Writes `tests/data/altium/project` from the generator (run by hand
/// after a deliberate change to the generator, then review the diff):
/// `cargo test -p ryueda --test import_altium write_the_fixture -- --ignored`.
#[test]
#[ignore]
fn write_the_fixture() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/altium/project");
    altium_project::write(&dir, &FIXTURE);
}

#[test]
fn the_fixture_is_the_generators() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/altium/project");
    let tmp = tempfile::tempdir().unwrap();
    altium_project::write(tmp.path(), &FIXTURE);
    for f in ["gen.PrjPcb", "top.SchDoc", "chan.SchDoc", "gen.PcbDoc"] {
        assert_eq!(
            std::fs::read(dir.join(f)).unwrap(),
            std::fs::read(tmp.path().join(f)).unwrap(),
            "{f}: run write_the_fixture and review the diff"
        );
    }
}

/// The owner's Altium files (`tests/data/altium/owner`, question 1575):
/// made in Altium Designer for these tests, ours under the repository's
/// licence (their README says what each is).
fn owner() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/altium/owner")
}

/// `ryueda` in `dir` in this process (no daemon), its envelope.
fn ryueda(dir: &std::path::Path, args: &[&str]) -> serde_json::Value {
    let out = assert_cmd::Command::cargo_bin("ryueda")
        .unwrap()
        .current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(args)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A new project's folder.
fn project() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    assert_eq!(ryueda(&root, &["init"])["ok"], true);
    (dir, root)
}

/// Each scope kind through the CLI: what `import design` resolved and
/// recorded, and the nets it made (ryueda 22.B, #1396).
#[test]
fn each_scope_kind_imports_with_its_scope_recorded() {
    use altium_project::Shape;
    // (HierarchyMode, shape, resolved, because, IN of S1 joined to IN of S2)
    for (mode, shape, resolved, because, joined) in [
        (
            0,
            Shape::Entries,
            "hierarchical",
            "sheet entries under the top sheet",
            false,
        ),
        (0, Shape::PortsOnly, "flat", "ports, no sheet entries", true),
        (
            0,
            Shape::Neither,
            "global",
            "no ports or sheet entries",
            false,
        ),
        (
            1,
            Shape::PortsOnly,
            "flat",
            "the project file says so",
            true,
        ),
    ] {
        let (_dir, root) = project();
        let src = tempfile::tempdir().unwrap();
        let spec = Spec {
            scope: mode,
            board: false,
            ..FIXTURE
        };
        let (p, _) = altium_project::write_shaped(src.path(), &spec, shape);
        let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
        assert_eq!(v["ok"], true, "{mode} {shape:?}: {v}");
        let design = v["result"]["design"].as_str().unwrap().to_owned();
        let rec: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("imports/gen.json")).unwrap()).unwrap();
        assert_eq!(rec["format"], 2);
        assert_eq!(
            rec["options"]["scope"]["resolved"], resolved,
            "{mode} {shape:?}"
        );
        assert_eq!(rec["options"]["scope"]["because"], because);
        let show = ryueda(&root, &["import", "show"]);
        assert_eq!(show["result"]["options"]["scope"]["resolved"], resolved);
        let nl = ryueda(&root, &["netlist", &design]);
        let together = nl["result"]["nets"].as_array().unwrap().iter().any(|n| {
            let m: Vec<String> = n["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| {
                    format!(
                        "{}.{}",
                        x["refdes"].as_str().unwrap_or("?"),
                        x["number"].as_str().unwrap_or("?")
                    )
                })
                .collect();
            m.iter().any(|x| x == "R1_S1.1") && m.iter().any(|x| x == "R1_S2.1")
        });
        assert_eq!(together, joined, "{mode} {shape:?}: {nl}");
    }
}

#[test]
fn the_owners_altium_libraries_import() {
    // (file, symbols, footprints, components, models)
    for (file, s, f, c, m) in [
        ("minimal-clean/minimal-clean.SchLib", 4, 0, 4, 0),
        ("minimal-clean/minimal-clean.PcbLib", 0, 4, 0, 4),
        ("minimal-clean/minimal-clean.IntLib", 4, 4, 4, 4),
        ("varied/varied.SchLib", 3, 0, 3, 0),
        ("varied/varied.PcbLib", 0, 3, 0, 3),
        ("varied/varied.IntLib", 3, 3, 3, 3),
    ] {
        let (_dir, root) = project();
        let path = owner().join(file);
        let v = ryueda(&root, &["import", "altium", path.to_str().unwrap()]);
        assert_eq!(v["ok"], true, "{file}: {v}");
        let r = &v["result"];
        assert_eq!(r["refused"], serde_json::json!([]), "{file}");
        let added = |k: &str| r[k]["added"].as_array().map_or(0, Vec::len);
        assert_eq!(
            (
                added("symbols"),
                added("footprints"),
                added("components"),
                added("models")
            ),
            (s, f, c, m),
            "{file}: {r}"
        );
    }
}

/// A board's own netlist: each net's pads as `designator.pad`, by
/// Altium's compiled pad nets.
fn board_netlist(pcbdoc: &std::path::Path) -> BTreeSet<BTreeSet<String>> {
    let d = ryueda::altium::pcb::read(&std::fs::read(pcbdoc).unwrap()).unwrap();
    let des = ryueda::altium::board::designators(&d);
    let mut by: BTreeMap<u16, BTreeSet<String>> = BTreeMap::new();
    for (_, _, pre, p) in &d.prims {
        if let (ryueda::altium::pcblib::Prim::Pad(pd), Some(n), Some(c)) =
            (p, pre.net, pre.component)
            && let Some(r) = des.get(&usize::from(c))
            && !pd.name.is_empty()
        {
            by.entry(n).or_default().insert(format!("{r}.{}", pd.name));
        }
    }
    by.into_values().collect()
}

#[test]
fn the_owners_altium_projects_import() {
    let dir = owner().join("minimal-clean");
    // The schematic's netlist is the board's own.
    let (m, files) = ryueda::altium::project::read(
        &dir.join("minimal-clean.PrjPcb"),
        &ryu_session::job::Job::default(),
    )
    .unwrap();
    assert!(files.len() >= 3, "{files:?}");
    let ours: BTreeSet<BTreeSet<String>> =
        netlist(&m).into_iter().filter(|n| n.len() > 1).collect();
    let board: BTreeSet<BTreeSet<String>> = board_netlist(&dir.join("minimal-clean.PcbDoc"))
        .into_iter()
        .filter(|n| n.len() > 1)
        .collect();
    assert_eq!(ours, board);
    // Through the CLI: imported, checked clean against its source, and
    // `ryueda check` without an error (every bottom part's pads where
    // Altium put them).
    let (_tmp, root) = project();
    let a = ryueda(
        &root,
        &[
            "import",
            "design",
            dir.join("minimal-clean.PrjPcb").to_str().unwrap(),
        ],
    );
    assert_eq!(a["ok"], true, "{a}");
    let r = &a["result"];
    let count = |part: &str| {
        r["written"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x.as_str())
            .filter(|x| x.starts_with("blocks/") || x.starts_with("boards/"))
            .filter(|x| x.contains(part))
            .count()
    };
    assert_eq!(
        (
            count("/components/"),
            count("/placements/"),
            count("/tracks/"),
            count("/vias/"),
            count("/holes/")
        ),
        (11, 11, 27, 2, 2),
        "{r}"
    );
    // The two vias of no net (mounting holes in the original) are board
    // holes, and what they lose is said (ryueda 25.B).
    assert!(
        r["notes"]["list"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| { n["code"] == "import_ignored" && n["details"]["fields"][0] == "via.mask" }),
        "{r}"
    );
    let name = r["name"].as_str().unwrap();
    let c = ryueda(&root, &["import", "check", name]);
    assert_eq!(c["result"]["ok"], true, "{c}");
    // ryueda 16.B (the coxswain's ruling, Task 25): the board's own silk
    // fault, which the source carried, is `check`'s only error: one
    // designator sits on a pad (FD4's on its fiducial, as Altium's own
    // ODB++ export of the board draws it). A track 82 µm from R1/2's
    // opening is on that pad's own island, no fault since #2339. Named by
    // code and count, so
    // a new finding breaks this. (Until ryueda 23.B, #1685, every
    // designator was centred on its box's corner, and twelve sat on pads.)
    let k = ryueda(&root, &["check"]);
    assert_eq!(k["result"]["passed"], false, "{k}");
    let boards = k["result"]["boards"].as_array().unwrap();
    let mut errors = std::collections::BTreeMap::<String, usize>::new();
    for f in boards
        .iter()
        .flat_map(|b| b["findings"].as_array().unwrap())
        .filter(|f| f["severity"] == "error")
    {
        assert_eq!(f["from_source"], true, "{f}");
        *errors
            .entry(f["code"].as_str().unwrap().to_owned())
            .or_default() += 1;
    }
    assert_eq!(errors, [("silk_over_pad".to_owned(), 1)].into(), "{k}");
    let over: Vec<&serde_json::Value> = boards
        .iter()
        .flat_map(|b| b["findings"].as_array().unwrap())
        .filter(|f| f["code"] == "silk_over_pad" && f["severity"] == "error")
        .collect();
    assert!(
        over[0].to_string().contains("FD4"),
        "FD4's designator on its fiducial: {}",
        over[0]
    );
}

/// The owner's minimal-clean states 10 mil silk-to-silk, silk-to-mask
/// (`IsPad`, `All`) and mask sliver rules (#1763, ryueda 23.C): its
/// board's rules are those, and the import no longer says it dropped them.
#[test]
fn minimal_clean_carries_its_silk_and_sliver_rules() {
    let dir = owner().join("minimal-clean");
    let (_tmp, root) = project();
    let a = ryueda(
        &root,
        &[
            "import",
            "design",
            dir.join("minimal-clean.PrjPcb").to_str().unwrap(),
        ],
    );
    assert_eq!(a["ok"], true, "{a}");
    let board = a["result"]["boards"][0].as_str().unwrap().to_owned();
    let rules: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("boards").join(&board).join("rules.json")).unwrap(),
    )
    .unwrap();
    for key in ["silk_to_silk_nm", "silk_to_mask_nm", "mask_sliver_min_nm"] {
        assert_eq!(rules["defaults"][key], 254_000, "{key}: {rules}");
    }
    let dropped: Vec<&str> = a["result"]["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == "import_rule_dropped")
        .filter_map(|n| n["details"]["item"].as_str())
        .collect();
    for name in [
        "SilkToSilkClearance",
        "SilkToSolderMaskClearance",
        "MinimumSolderMaskSliver",
    ] {
        assert!(!dropped.contains(&name), "{name}: {dropped:?}");
    }
}

/// The owner's minimal-clean against ryudfm's reading of Altium's own
/// ODB++ export of it (`minimal-clean.odb.txt`, written by ryudfm's
/// `minimal_clean_reference_for_ryueda`; neither crate depends on the
/// other): the same nets by their pins (names not counted), and on each
/// copper layer as many pads (footprints' and vias') and track segments.
/// The two vias of no net the import leaves out, and says, are counted
/// back from its note. Pours are refilled by design: the export has none.
#[test]
fn minimal_clean_matches_its_odb() {
    let dir = owner().join("minimal-clean");
    let odb = std::fs::read_to_string(dir.join("minimal-clean.odb.txt")).unwrap();
    let mut odb_nets: BTreeSet<BTreeSet<String>> = BTreeSet::new();
    let mut odb_layers: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for l in odb.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        match f.first() {
            Some(&"net") => {
                odb_nets.insert(f[2..].iter().map(|s| (*s).to_owned()).collect());
            }
            Some(&"layer") => {
                let n = |k: &str| {
                    let i = f.iter().position(|x| *x == k).unwrap();
                    f[i + 1].parse::<usize>().unwrap()
                };
                assert_eq!(n("surfaces"), 0, "{l}");
                odb_layers.insert(f[1].to_owned(), (n("pads"), n("tracks"), n("arcs")));
            }
            _ => {}
        }
    }
    // The nets.
    let (m, _) = ryueda::altium::project::read(
        &dir.join("minimal-clean.PrjPcb"),
        &ryu_session::job::Job::default(),
    )
    .unwrap();
    assert_eq!(netlist(&m), odb_nets);
    // The copper, through the CLI.
    let (_tmp, root) = project();
    let a = ryueda(
        &root,
        &[
            "import",
            "design",
            dir.join("minimal-clean.PrjPcb").to_str().unwrap(),
        ],
    );
    assert_eq!(a["ok"], true, "{a}");
    // The two vias of no net are as wide as their drills (43.3071 mil):
    // Altium draws copper there that the drill takes whole, so they are
    // plated holes with no ring, as its own drill layer lists them, and
    // their mask openings are said (ryueda 25.B).
    let of_vias = |code: &str| -> Vec<&serde_json::Value> {
        a["result"]["notes"]["list"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["code"] == code && n["details"]["item"] == "vias")
            .collect()
    };
    assert!(of_vias("import_dropped").is_empty(), "{a}");
    let said = of_vias("import_ignored");
    assert_eq!(said.len(), 1, "{a}");
    assert_eq!(said[0]["details"]["count"], 2);
    let board = a["result"]["boards"][0].as_str().unwrap();
    let s = ryueda(
        &root,
        &["board", "show", board, "--pads", "--tracks", "--vias"],
    );
    let s = &s["result"];
    // Where the ODB's drills are (0.2499999, 0.4377952 and 0.7055118 in).
    let mut holes: Vec<serde_json::Value> =
        std::fs::read_dir(root.join("boards").join(board).join("holes"))
            .unwrap()
            .map(|f| serde_json::from_slice(&std::fs::read(f.unwrap().path()).unwrap()).unwrap())
            .collect();
    holes.sort_by_key(|h: &serde_json::Value| h["at"][1].as_i64());
    assert_eq!(holes.len(), 2);
    for h in &holes {
        assert_eq!(h["drill_nm"], 1_100_000);
        assert_eq!(
            (&h["plated"], h.get("pad_nm")),
            (&serde_json::json!(true), None),
            "{h}"
        );
    }
    let mut ours: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for side in ["top", "bottom"] {
        let layer = format!("copper.{side}");
        let pads = s["pads"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["layers"].as_array().unwrap().iter().any(|l| *l == *layer))
            .count();
        let vias = s["vias"].as_array().unwrap().len();
        let tracks: usize = s["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["layer"] == *layer)
            .map(|t| t["point_count"].as_u64().unwrap() as usize - 1)
            .sum();
        ours.insert(side.to_owned(), (pads + vias + holes.len(), tracks, 0));
    }
    assert_eq!(ours, odb_layers);
}

/// ryueda 16.C (#1549): Altium rules with compound scopes are imported as
/// scoped rules, by query, in Altium's priority order, their nets by the
/// project's IDs.
#[test]
fn compound_scopes_are_scoped_rules() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    let (p, _) = altium_project::write(src.path(), &FIXTURE);
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let board = v["result"]["boards"][0]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let ls = std::fs::read_dir(root.join("boards")).unwrap();
            ls.map(|e| e.unwrap().file_name().into_string().unwrap())
                .next()
                .unwrap()
        });
    let rules: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("boards").join(&board).join("rules.json")).unwrap(),
    )
    .unwrap();
    let scoped = rules["scoped"].as_object().expect("scoped rules");
    let via = &scoped["altium-gndviaclear"];
    let gnd = via["scope"]["all"][0]["net"].as_str().unwrap();
    assert!(gnd.starts_with("rail:"), "{rules}");
    assert_eq!(
        via["scope"],
        serde_json::json!({"all": [{"net": gnd}, {"kind": "via"}]})
    );
    assert_eq!(via["set"]["clearance_nm"], 304_800);
    let pad = &scoped["altium-gndpadssolid"];
    assert_eq!(pad["set"]["connect"]["style"], "solid", "{rules}");
    // Altium's priority 1 above its 2.
    assert!(
        via["priority"].as_i64() > pad["priority"].as_i64(),
        "{rules}"
    );
    // The import's record no longer says they were dropped.
    let rec = std::fs::read_to_string(root.join("imports/gen.json")).unwrap();
    assert!(
        !rec.contains("GndViaClear") && !rec.contains("GndPadsSolid"),
        "{rec}"
    );
    // And the board's rules hold: the scoped clearance is the via's.
    let shown = ryueda(&root, &["board", "rules", "show", &board]);
    assert_eq!(shown["ok"], true, "{shown}");
}

/// Altium (ryueda 23.C, #1709): the generator's fixture states no
/// ViasUnderSMD rule, so the note says Altium never judged vias in pads,
/// and how many already in pads were waived.
#[test]
fn altium_imports_say_how_vias_in_pads_are_judged() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    let (p, _) = altium_project::write(src.path(), &FIXTURE);
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let notes: Vec<&serde_json::Value> = v["result"]["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == "import_via_in_pad")
        .collect();
    assert_eq!(notes.len(), 1, "{v}");
    let n = &notes[0]["details"];
    assert_eq!(
        n["why"], "Altium Designer doesn't check via-in-pad without a ViasUnderSMD rule",
        "{n}"
    );
    assert!(n["waived"].is_u64(), "{n}");
}

/// #2501: a gap that keeps its rule in Altium's own units and comes in
/// short only by our rounding is no error, while its items and its rule
/// are as imported; one a single Altium step under the rule stays one.
#[test]
fn a_gap_only_the_imports_rounding_made_short_is_no_error() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    // 7.9921 mil comes in as 203,000 nm, a track 6 mil wide as 152,400.
    const RULE: i32 = 79_921;
    const W: i32 = 60_000;
    let pair = |y: i32, gap: i32| {
        let at = |pin, y| (3u8, pin, [1_000_000, y], [1_900_000, y], W);
        [at("R1_S1.2", y), at("R2_S1.2", y + W + gap)]
    };
    let mut drawn = Vec::new();
    // Exactly at the rule in the file: 1 nm short here.
    drawn.extend(pair(3_000_000, RULE));
    // One step under it in the file: 3 nm short here.
    drawn.extend(pair(5_000_000, RULE - 1));
    // Half the rule, far from rounding: 101,399 nm.
    drawn.extend(pair(4_000_000, 39_921));
    // A track exactly at the rule over R1_S1's pad 2 (its top edge at
    // 212 mil), an odd width of its own.
    let y = 2_120_000 + RULE + 30_001;
    drawn.push((1, "R2_S1.2", [2_150_000, y], [2_250_000, y], 60_002));
    let p = altium_project::ruled_drawn(
        src.path(),
        &FIXTURE,
        &[
            "|RULEKIND=Clearance|NAME=Tight|PRIORITY=2|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=7.9921mil",
        ],
        &drawn,
    );
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let board = v["result"]["boards"][0].as_str().unwrap().to_owned();
    let dir = root.join("boards").join(&board);
    let json = |p: &std::path::Path| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    };
    // Each clearance finding a few nm short: its gap, its rule.
    let short = || -> Vec<(i64, i64)> {
        let v = ryueda(&root, &["board", "drc", &board]);
        let mut out: Vec<(i64, i64)> = v["result"]["findings"]
            .as_array()
            .or_else(|| v["error"]["details"]["report"]["findings"].as_array())
            .unwrap_or_else(|| panic!("{v}"))
            .iter()
            .filter(|f| f["code"] == "drc_clearance")
            .map(|f| {
                let n = |k: &str| f["details"][k].as_i64().unwrap();
                (n("distance_nm"), n("rule_nm"))
            })
            .filter(|(d, r)| r - d <= 10)
            .collect();
        out.sort_unstable();
        out
    };
    let rec = json(&root.join("imports/gen.json"));
    let rounded = rec["rounded"].as_array().unwrap_or_else(|| panic!("{rec}"));
    let mut gaps: Vec<i64> = (rounded.iter())
        .map(|g| g["distance_nm"].as_i64().unwrap())
        .collect();
    gaps.sort_unstable();
    assert_eq!((rec["format"].as_u64(), gaps.len()), (Some(5), 2), "{rec}");
    assert_eq!(gaps[1], 202_999, "{rec}");
    // The source's own is the only one said, and it is the source's.
    let own = vec![(202_997, 203_000)];
    assert_eq!(short(), own);
    // And ours are said wherever DRC's verdict is, never left out without
    // a word: `board drc` in full and brief, `check`, `board status`, an
    // export.
    let whole = |args: &[&str]| -> serde_json::Value {
        let v = ryueda(&root, args);
        let d = &v["error"]["details"]["report"];
        if d.is_null() {
            v["result"].clone()
        } else {
            d.clone()
        }
    };
    let full = whole(&["board", "drc", &board])["import_rounding"].clone();
    assert_eq!(full["count"], 2, "{full}");
    assert!(full["truncated"].is_null(), "{full}");
    let words = full["message"].as_str().unwrap();
    assert!(words.starts_with("2 gaps are under the rule here only because the import rounded"));
    let mut said: Vec<(i64, i64)> = (full["gaps"].as_array().unwrap().iter())
        .map(|g| {
            assert_eq!(g["refs"].as_array().unwrap().len(), 2, "{g}");
            (
                g["distance_nm"].as_i64().unwrap(),
                g["rule_nm"].as_i64().unwrap(),
            )
        })
        .collect();
    said.sort_unstable();
    assert_eq!(said, gaps.iter().map(|g| (*g, 203_000)).collect::<Vec<_>>());
    assert_eq!(
        whole(&["board", "drc", &board, "--brief"])["import_rounding"],
        full
    );
    let of =
        |code: &str| whole(&["board", "drc", &board, "--code", code])["import_rounding"].clone();
    assert_eq!(of("drc_clearance"), full);
    assert_eq!(of("drc_hole_clearance"), serde_json::Value::Null);
    let check = whole(&["check"]);
    let on = check["boards"]
        .as_array()
        .unwrap_or_else(|| panic!("{check}"));
    assert_eq!(on[0]["import_rounding"], full, "{check}");
    let counted = |v: &serde_json::Value| {
        assert_eq!(v["count"], 2, "{v}");
        assert_eq!(v["message"], full["message"]);
        assert!(v["gaps"].is_null(), "{v}");
    };
    counted(&whole(&["board", "status", &board])["import_rounding"]);
    let out = tempfile::tempdir().unwrap();
    let to = out.path().join("fab");
    let export = whole(&["board", "export", &board, "--out", to.to_str().unwrap()]);
    counted(&export["drc"]["import_rounding"]);

    // Our two are back once an item, the part or the rule isn't as it came
    // in, and gone again when it is.
    let changed = |path: &std::path::Path, edit: &dyn Fn(&mut serde_json::Value), want: usize| {
        let was = std::fs::read(path).unwrap();
        let mut v = json(path);
        edit(&mut v);
        std::fs::write(path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        assert_eq!(short().len(), want, "{}", path.display());
        // Said no more once it is an error again.
        let left = whole(&["board", "drc", &board])["import_rounding"]["count"].as_u64();
        assert_eq!(left.unwrap_or(0) as usize, 3 - want);
        std::fs::write(path, was).unwrap();
        assert_eq!(short(), own);
    };
    let file = |kind: &str| -> std::path::PathBuf {
        let of = (rounded.iter())
            .flat_map(|g| g["files"].as_array().unwrap())
            .filter_map(|f| f.as_str())
            .find(|f| f.contains(kind))
            .unwrap_or_else(|| panic!("{rec}"));
        root.join(of)
    };
    // The lower track of the pair 1 nm wider: 0.5 nm nearer, still a few
    // nm short, and no longer as the file has it.
    let lower = (rounded.iter())
        .find(|g| g["distance_nm"] == 202_999)
        .and_then(|g| g["files"][0].as_str())
        .unwrap();
    changed(
        &root.join(lower),
        &|t| t["width_nm"] = serde_json::json!(t["width_nm"].as_i64().unwrap() + 2),
        2,
    );
    changed(
        &file("/placements/"),
        &|p| p["at"][1] = serde_json::json!(p["at"][1].as_i64().unwrap() + 1),
        2,
    );
    changed(
        &file("library/footprints/"),
        &|f| {
            let h = f["pads"]["p2"]["size"][1]
                .as_i64()
                .unwrap_or_else(|| panic!("{f}"));
            f["pads"]["p2"]["size"][1] = serde_json::json!(h + 2);
        },
        2,
    );
    // Every gap is judged by the rule as it is now.
    changed(
        &dir.join("rules.json"),
        &|r| {
            assert_eq!(r["defaults"]["clearance_nm"], 203_000, "{r}");
            r["defaults"]["clearance_nm"] = serde_json::json!(203_001);
        },
        3,
    );
    // Nor is it the file's rule any more where another asks the same.
    changed(
        &dir.join("rules.json"),
        &|r| {
            r["scoped"]["ours"] = serde_json::json!({"priority": 99,
                "scope": {"everything": true}, "set": {"clearance_nm": 203_000}});
        },
        3,
    );

    // A record edited by hand hides no more than rounding can do, and
    // nothing at all where it names no file it holds by.
    let all = whole(&["board", "drc", &board]);
    let found = |v: &serde_json::Value, gap: i64| -> Option<String> {
        let of = v["findings"].as_array().unwrap();
        of.iter()
            .find(|f| f["code"] == "drc_clearance" && f["details"]["distance_nm"] == gap)
            .map(|f| f["id"].as_str().unwrap().to_owned())
    };
    let files = &rounded[0]["files"];
    for (gap, files) in [(101_399, files.clone()), (202_997, serde_json::json!([]))] {
        let id = found(&all, gap).unwrap_or_else(|| panic!("{gap}: {all}"));
        let mut forged = rec.clone();
        let entry = serde_json::json!({"id": id, "rule_nm": 203_000, "distance_nm": gap,
            "rule": "board", "files": files});
        forged["rounded"].as_array_mut().unwrap().push(entry);
        let path = root.join("imports/gen.json");
        std::fs::write(&path, serde_json::to_vec_pretty(&forged).unwrap()).unwrap();
        let v = whole(&["board", "drc", &board]);
        assert_eq!(found(&v, gap), Some(id), "{gap}");
        assert_eq!(v["import_rounding"]["count"], 2, "the record is still read");
        std::fs::write(&path, serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
    }
}

/// #2501: a rule of the preset's is no rule of the file's, even where one
/// of the file's comes to the same nanometres. 7.874 mil is 199,999.6 nm
/// and comes in as 200,000, the preset's least from a via's drill: a track
/// 199,999.6 nm from the drill breaks the preset's.
#[test]
fn a_gap_under_the_presets_own_rule_stays_an_error() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    const OFF: i32 = 60_000 + 30_009 + 78_740;
    let y = 2_000_000 - OFF;
    let p = altium_project::ruled_drawn(
        src.path(),
        &FIXTURE,
        &[
            "|RULEKIND=Clearance|NAME=Other|PRIORITY=4|ENABLED=TRUE|SCOPE1EXPRESSION=InNet('GND') AND IsPad|SCOPE2EXPRESSION=All|GAP=7.874mil",
        ],
        &[(1, "R2_S1.2", [2_950_000, y], [3_050_000, y], 60_018)],
    );
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let board = v["result"]["boards"][0].as_str().unwrap();
    let v = ryueda(&root, &["board", "drc", board]);
    let report = &v["error"]["details"]["report"];
    let gaps: Vec<(i64, i64)> = (report["findings"].as_array())
        .unwrap_or_else(|| panic!("{v}"))
        .iter()
        .filter(|f| f["code"] == "drc_hole_clearance")
        .map(|f| {
            let n = |k: &str| f["details"][k].as_i64().unwrap();
            (n("distance_nm"), n("rule_nm"))
        })
        .collect();
    assert_eq!(gaps, [(199_999, 200_000)], "{v}");
    assert!(report["import_rounding"].is_null(), "{v}");
}

/// #2501: the same for copper beside a hole: a track exactly at the file's
/// rule from the fixture's via's drill, and one a single step under it.
#[test]
fn a_hole_gap_only_the_imports_rounding_made_short_is_no_error() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    // 15.0053 mil comes in as 381,135 nm. The via is at 300, 200 mil, its
    // drill 12 mil.
    const RULE: i32 = 150_053;
    const OFF: i32 = 60_000 + 30_009 + RULE;
    let across = |y| (1u8, "R2_S1.2", [2_950_000, y], [3_050_000, y], 60_018);
    let p = altium_project::ruled_drawn(
        src.path(),
        &FIXTURE,
        &[
            "|RULEKIND=Clearance|NAME=Tight|PRIORITY=2|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=5mil|OBJECTCLEARANCES=ClearanceObj_Track-ClearanceObj_Hole:150053",
        ],
        // At the rule below the via, 1 nm short here; a step under it
        // above, 3 nm short here.
        &[across(2_000_000 - OFF), across(2_000_000 + OFF - 1)],
    );
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let board = v["result"]["boards"][0].as_str().unwrap();
    let rec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("imports/gen.json")).unwrap()).unwrap();
    let rounded = rec["rounded"].as_array().unwrap_or_else(|| panic!("{rec}"));
    assert_eq!(rounded.len(), 1, "{rounded:?}");
    assert_eq!(rounded[0]["distance_nm"], 381_134);
    assert_eq!(rounded[0]["rule_nm"], 381_135);
    let v = ryueda(&root, &["board", "drc", board]);
    let gaps: Vec<i64> = v["result"]["findings"]
        .as_array()
        .or_else(|| v["error"]["details"]["report"]["findings"].as_array())
        .unwrap_or_else(|| panic!("{v}"))
        .iter()
        .filter(|f| f["code"] == "drc_hole_clearance")
        .map(|f| f["details"]["distance_nm"].as_i64().unwrap())
        .collect();
    assert_eq!(gaps, [381_132], "{v}");
}

/// gbpp's polygon rules (#1549): `InPolygon`, `OnTop` and `OnBottom` are
/// queries, and a connect rule's second scope is the polygon's.
#[test]
fn polygon_layer_scopes_are_scoped_rules() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    let (p, _) = altium_project::write(src.path(), &FIXTURE);
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let board = v["result"]["boards"][0].as_str().unwrap().to_owned();
    let rules: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("boards").join(&board).join("rules.json")).unwrap(),
    )
    .unwrap();
    let scoped = rules["scoped"].as_object().expect("scoped rules");
    let outer = serde_json::json!({"any": [{"layer": ["bottom"]}, {"layer": ["top"]}]});
    let clear = &scoped["altium-polyclearouter"];
    assert_eq!(
        clear["scope"],
        serde_json::json!({"all": [{"kind": "pour"}, outer]}),
        "{rules}"
    );
    assert_eq!(clear["set"]["clearance_nm"], 254_000);
    let vias = &scoped["altium-viastoouter"];
    assert_eq!(vias["scope"], serde_json::json!({"kind": "via"}), "{rules}");
    assert_eq!(vias["scope2"], outer, "{rules}");
    assert_eq!(vias["set"]["connect"]["style"], "solid");
    let rec = std::fs::read_to_string(root.join("imports/gen.json")).unwrap();
    assert!(
        !rec.contains("PolyClearOuter") && !rec.contains("ViasToOuter"),
        "{rec}"
    );
}

/// ryueda 16.C: Altium's relief entries and angle become the spokes and
/// angle the rules state, and a plane's connect rule a scoped rule on
/// planes alone.
#[test]
fn relief_entries_and_angle_are_imported() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    let (p, _) = altium_project::write(src.path(), &FIXTURE);
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let board = std::fs::read_dir(root.join("boards"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .next()
        .unwrap();
    let rules: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("boards").join(&board).join("rules.json")).unwrap(),
    )
    .unwrap();
    let c = &rules["defaults"]["connect"];
    assert_eq!(
        (&c["spokes"], &c["angle"]),
        (&serde_json::json!(4), &serde_json::json!(45)),
        "{rules}"
    );
    let plane = rules["scoped"]
        .as_object()
        .unwrap()
        .values()
        .find(|s| s["scope"] == serde_json::json!({"kind": "plane"}))
        .expect("the plane connect rule");
    assert_eq!(plane["set"]["connect"]["spokes"], 2, "{rules}");
    assert_eq!(plane["set"]["connect"]["style"], "thermal", "{rules}");
    assert_eq!(plane["set"]["connect"]["gap_nm"], 254_000, "{rules}");
}

/// Each net's members as `designator.pin`, of `ryueda netlist`'s result.
fn nets_of(nl: &serde_json::Value) -> BTreeSet<BTreeSet<String>> {
    nl["result"]["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            n["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| {
                    format!(
                        "{}.{}",
                        x["refdes"].as_str().unwrap_or("?"),
                        x["number"].as_str().unwrap_or("?")
                    )
                })
                .collect()
        })
        .collect()
}

/// Altium's harnesses import as harnesses (plan 18.C, #1396): a type in
/// the project's own library, a harness in each block, no stand-in bus,
/// and the nets the harness joins joined; with a `.Harness` file, a
/// child with no connector of its own takes its port's members from it.
#[test]
fn altium_harnesses_import_as_harnesses() {
    for file in [false, true] {
        let (_dir, root) = project();
        let src = tempfile::tempdir().unwrap();
        let p = altium_project::harnessed(src.path(), file);
        let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
        assert_eq!(v["ok"], true, "{file}: {v}");
        let design = v["result"]["design"].as_str().unwrap().to_owned();
        let types = ryueda(&root, &["harness", "list"]);
        let names: Vec<&str> = types["result"]["harnesses"]
            .as_array()
            .unwrap_or_else(|| panic!("{types}"))
            .iter()
            .filter_map(|h| h["name"].as_str())
            .collect();
        assert_eq!(names, ["SPI"], "{file}: {types}");
        // The record holds the types: an update with nothing moved keeps
        // them, writing nothing.
        let u = ryueda(&root, &["import", "update", "harness"]);
        for k in ["added", "changed", "deleted", "kept", "conflicts"] {
            assert_eq!(u["result"][k], serde_json::json!([]), "{file} {k}: {u}");
        }
        // Every block's file: a harness, and no bus named SPI.
        let mut harnessed = 0;
        for e in std::fs::read_dir(root.join("blocks")).unwrap() {
            let f = e.unwrap().path().join("block.json");
            let Ok(bytes) = std::fs::read(&f) else {
                continue;
            };
            let b: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            if b["harnesses"].as_object().is_some_and(|h| !h.is_empty()) {
                harnessed += 1;
            }
            assert!(
                b["buses"]
                    .as_object()
                    .is_none_or(|x| x.values().all(|x| x["name"] != "SPI")),
                "{file}: a stand-in bus in {}: {b}",
                f.display()
            );
        }
        assert_eq!(harnessed, 2, "{file}: the child's and the top's");
        let nets = nets_of(&ryueda(&root, &["netlist", &design]));
        if !file {
            for (a, b) in [("R1.1", "R5.1"), ("R2.1", "R6.1")] {
                assert!(
                    nets.iter().any(|n| n.contains(a) && n.contains(b)),
                    "{a} with {b}: {nets:?}"
                );
            }
        }
        // The harnesses read clean: no faults, and no error but the
        // fixture's own (its resistors have no footprint).
        let check = ryueda(&root, &["check"]);
        let report = &check["result"];
        assert_eq!(report["faults"], serde_json::json!([]), "{file}: {check}");
        let errors: BTreeSet<&str> = report["erc"]["designs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|d| d["findings"].as_array().unwrap())
            .filter(|f| f["severity"] == "error")
            .filter_map(|f| f["code"].as_str())
            .collect();
        assert_eq!(
            errors,
            BTreeSet::from(["footprint_missing"]),
            "{file}: {check}"
        );
    }
}

/// A harness connector's bus entry joins the bus it sits on by position
/// in the range (ryueda 25.C, #1396): first to first, whatever the two
/// are called and wherever they count from. The two sheets' labels
/// differ, so no other order gives this netlist. That Altium pairs them
/// so is our reading: no pinned project shows it, titan's two sheets
/// labelling their buses alike.
#[test]
fn a_harness_bus_joins_by_position() {
    // (the entry, the child's label, the top's, and the unmatched).
    type Case = (
        &'static str,
        (&'static str, i64, i64),
        (&'static str, i64, i64),
        &'static [&'static str],
    );
    let cases: [Case; 6] = [
        ("DB[0..3]", ("X", 4, 7), ("Y", 0, 3), &[]),
        ("DB[3..0]", ("X", 7, 4), ("Y", 3, 0), &[]),
        // One member counts neither way.
        ("DB[2..2]", ("X", 5, 5), ("Y", 0, 0), &[]),
        // The other way, and another length: said, never guessed.
        ("DB[0..3]", ("X", 7, 4), ("Y", 0, 3), &["X[7..4]"]),
        ("DB[0..3]", ("X", 4, 6), ("Y", 0, 3), &["X[4..6]"]),
        (
            "DB[0..3]",
            ("X", 4, 6),
            ("Y", 3, 0),
            &["X[4..6]", "Y[3..0]"],
        ),
    ];
    for (entry, child, top, unmatched) in cases {
        let what = format!("{entry} on {child:?} and {top:?}");
        let (_dir, root) = project();
        let src = tempfile::tempdir().unwrap();
        let p = altium_project::bused(src.path(), entry, child, top);
        let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
        assert_eq!(v["ok"], true, "{what}: {v}");
        let mut said: Vec<(String, String)> = v["result"]["notes"]["list"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["details"]["reason"] == "bus_range")
            .map(|w| {
                assert_eq!(w["code"], "import_dropped", "{what}: {w}");
                let d = |k: &str| w["details"][k].as_str().unwrap().to_owned();
                (d("entry"), d("label"))
            })
            .collect();
        said.sort();
        let want: Vec<(String, String)> = unmatched
            .iter()
            .map(|l| (format!("SPI.{entry}"), (*l).to_owned()))
            .collect();
        assert_eq!(said, want, "{what}: {v}");
        let design = v["result"]["design"].as_str().unwrap().to_owned();
        let nets = nets_of(&ryueda(&root, &["netlist", &design]));
        // Each of the child's resistors' first pins, with the pins it is
        // one net with.
        for k in 0..altium_project::members(child).len() {
            let r = format!("R{}.1", 1 + k);
            let mut with = BTreeSet::from([r.clone()]);
            if unmatched.is_empty() {
                with.insert(format!("R{}.1", 11 + k));
            }
            assert!(nets.contains(&with), "{what}: {r}: {nets:?}");
        }
    }
}

/// A board may name a split part by any of its units' IDs, under a sheet
/// that holds another unit (ryueda 25.C, #1396: titan's U1, its unit 10's
/// ID under the main sheet's symbol). It is that part, not one of the
/// board's own beside it; an ID no sheet holds, or one whose path leads
/// where the part isn't drawn, still makes the board's own.
#[test]
fn a_split_parts_board_id_may_name_another_sheets_unit() {
    let read = |uid: &str| {
        let src = tempfile::tempdir().unwrap();
        let p = altium_project::split(src.path(), uid, 500);
        ryueda::altium::project::read(&p, &ryu_session::job::Job::default())
            .unwrap()
            .0
    };
    let set = |n: &[&str]| n.iter().map(|p| (*p).to_owned()).collect::<BTreeSet<_>>();
    for uid in [
        "\\SMAIN\\UMAIN",
        "\\SPWR\\UPWR",
        "\\SMAIN\\UPWR",
        "\\SPWR\\UMAIN",
    ] {
        let m = read(uid);
        let d = m.design.as_ref().unwrap();
        let parts: usize = d.blocks.values().map(|b| b.components.len()).sum();
        assert_eq!(parts, 3, "{uid}: U1 once");
        let b = m.boards.values().next().unwrap();
        assert_eq!(b.placements.len(), 3, "{uid}: every part placed");
        let nets = netlist(&m);
        for joined in [set(&["U1.2", "R1.1"]), set(&["U1.4", "R2.1"])] {
            assert!(nets.contains(&joined), "{uid}: {joined:?} in {nets:?}");
        }
    }
    for uid in ["\\SMAIN\\GONE", "\\SMAIN\\R2U"] {
        let m = read(uid);
        let d = m.design.as_ref().unwrap();
        let parts: usize = d.blocks.values().map(|b| b.components.len()).sum();
        assert_eq!(parts, 4, "{uid}: the board's own U1 beside the schematic's");
    }
}

/// A file of project `root` that is JSON, edited and written back.
fn edited(root: &std::path::Path, file: &str, f: impl FnOnce(&mut serde_json::Value)) {
    let p = root.join(file);
    let mut v = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    f(&mut v);
    std::fs::write(&p, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
}

/// A board imported before a split part's ID was found on any of its
/// sheets holds the part twice; an update drops the board's own (ryueda
/// 25.C, #1396). The import that made the two is written here by a board
/// naming U1 by an ID no sheet holds. Untouched, the extra part goes and
/// its placement is the schematic's part's; a placement moved since is
/// kept as an orphan and not carried over (question 2557); the extra
/// part itself edited is refused, with the command past it.
#[test]
fn updates_drop_the_extra_part() {
    for case in ["untouched", "moved", "edited"] {
        let (_dir, root) = project();
        let src = tempfile::tempdir().unwrap();
        let p = altium_project::split(src.path(), "\\SMAIN\\GONE", 500);
        let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
        assert_eq!(v["ok"], true, "{case}: {v}");
        // U1's two components, and the board's placement of the extra.
        let u1s = || -> Vec<String> {
            let mut out = Vec::new();
            for b in std::fs::read_dir(root.join("blocks")).unwrap() {
                let dir = b.unwrap().path().join("components");
                for f in std::fs::read_dir(&dir).into_iter().flatten() {
                    let f = f.unwrap().path();
                    let c: serde_json::Value =
                        serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
                    if c["refdes"].as_str().unwrap().starts_with('U') {
                        out.push(
                            f.strip_prefix(&root)
                                .unwrap()
                                .to_str()
                                .unwrap()
                                .replace('\\', "/"),
                        );
                    }
                }
            }
            out.sort();
            out
        };
        let placements = || -> BTreeSet<String> {
            let board = std::fs::read_dir(root.join("boards")).unwrap();
            board
                .flat_map(|b| std::fs::read_dir(b.unwrap().path().join("placements")).unwrap())
                .map(|f| {
                    let f = f.unwrap().path();
                    f.strip_prefix(&root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .replace('\\', "/")
                })
                .collect()
        };
        let before = u1s();
        assert_eq!(before.len(), 2, "{case}: U1 twice: {before:?}");
        // The extra part's placement: the component in the design's root,
        // so its file is the component's own ID.
        let own = |c: &String| {
            let id = c.rsplit('/').next().unwrap().to_owned();
            placements()
                .into_iter()
                .find(|p| p.ends_with(&format!("/{id}")))
        };
        let (extra, place) = before
            .iter()
            .find_map(|c| Some((c.clone(), own(c)?)))
            .unwrap_or_else(|| panic!("{case}: {before:?} {:?}", placements()));
        let old =
            serde_json::from_slice::<serde_json::Value>(&std::fs::read(root.join(&place)).unwrap())
                .unwrap();
        match case {
            "moved" => edited(&root, &place, |v| {
                v["at"][0] = serde_json::json!("9mm");
            }),
            "edited" => edited(&root, &extra, |v| v["refdes"] = serde_json::json!("U99")),
            _ => {}
        }
        altium_project::split(src.path(), "\\SMAIN\\UPWR", 500);
        let mut u = ryueda(&root, &["import", "update", "split"]);
        if case == "edited" {
            assert_eq!(u["error"]["code"], "net_not_found", "{case}: {u}");
            assert_eq!(u["error"]["details"]["kept"], serde_json::json!([extra]));
            let way = format!("ryueda import update split --take source {extra}");
            for said in [&u["error"]["message"], &u["error"]["details"]["hint"]] {
                assert!(said.as_str().unwrap().contains(&way), "{case}: {u}");
            }
            assert_eq!(u1s(), before, "{case}: nothing written");
            // The dry run refuses alike.
            let dry = ryueda(&root, &["--dry-run", "import", "update", "split"]);
            assert_eq!(
                dry["error"]["details"]["kept"],
                u["error"]["details"]["kept"]
            );
            // The command given completes it.
            u = ryueda(&root, &way.split(' ').skip(1).collect::<Vec<_>>());
        }
        assert_eq!(u["ok"], true, "{case}: {u}");
        assert_eq!(u1s().len(), 1, "{case}: U1 once: {u}");
        assert!(
            !root.join(&extra).exists(),
            "{case}: the board's own is gone"
        );
        let conflicts: Vec<&str> = u["result"]["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["details"]["path"].as_str().unwrap())
            .collect();
        let want: &[&str] = match case {
            "moved" => &[&place],
            "edited" => &[&extra],
            _ => &[],
        };
        assert_eq!(conflicts, want, "{case}: {u}");
        // The schematic's U1 is placed where the source places it.
        let id = u1s()[0].rsplit('/').next().unwrap().to_owned();
        let now = placements();
        let of_u1 = now
            .iter()
            .find(|p| p.ends_with(&format!(".{id}")))
            .unwrap_or_else(|| panic!("{case}: {now:?}"));
        let new: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(of_u1)).unwrap()).unwrap();
        assert_eq!(new["at"], old["at"], "{case}: {new}");
        // What is left of the old placement: nothing, or the moved one,
        // an orphan.
        assert_eq!(now.contains(&place), case == "moved", "{case}: {now:?}");
        let drc = ryueda(&root, &["check"]);
        assert_eq!(
            drc.to_string().contains("board_placement_orphan"),
            case == "moved",
            "{case}: {drc}"
        );
    }
}

/// A refused update whose fault is in a file only this project edited
/// (25.C's review): there is no newer version of it to take, so the hint
/// says to edit it, and the text claims no cause.
#[test]
fn a_refused_update_says_to_edit_a_file_only_we_changed() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    let p = altium_project::split(src.path(), "\\SMAIN\\GONE", 500);
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    // R1, the same in every version of the source, made the extra U1's
    // component, which the next version drops.
    let r1 = std::fs::read_dir(root.join("blocks"))
        .unwrap()
        .flat_map(|b| {
            std::fs::read_dir(b.unwrap().path().join("components"))
                .into_iter()
                .flatten()
        })
        .map(|f| f.unwrap().path())
        .find(|f| std::fs::read_to_string(f).unwrap().contains("\"R1\""))
        .unwrap();
    let r1 = r1
        .strip_prefix(&root)
        .unwrap()
        .to_str()
        .unwrap()
        .replace('\\', "/");
    edited(&root, &r1, |v| {
        v["of"]["id"] = serde_json::json!("split_qfn4")
    });
    altium_project::split(src.path(), "\\SMAIN\\UPWR", 500);
    let u = ryueda(&root, &["import", "update", "split"]);
    println!("{u}");
    assert_eq!(u["ok"], false, "{u}");
    let e = &u["error"];
    assert_eq!(e["details"]["kept"], serde_json::json!([r1]), "{u}");
    assert_eq!(
        e["details"]["hint"],
        format!("edit {r1} to use what the source still has"),
        "{u}"
    );
    let said = e["message"].as_str().unwrap();
    assert!(
        said.contains(&format!(
            "at fault are files edited here and kept ({r1}): edit {r1}"
        )),
        "{u}"
    );
    assert!(
        !said.contains("--take source") && !said.contains("dropped"),
        "{u}"
    );
}

/// The rules of the one board of `root`.
fn rules_of(root: &std::path::Path) -> (String, serde_json::Value) {
    let board = std::fs::read_dir(root.join("boards"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .next()
        .unwrap();
    let text = std::fs::read(root.join("boards").join(&board).join("rules.json")).unwrap();
    (board, serde_json::from_slice(&text).unwrap())
}

/// #1549: a rule for polygons on an inner layer, by the layer's own name,
/// is a scoped rule on that layer (ryueda 16.J).
#[test]
fn inner_layer_scopes_are_scoped_rules() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    let p = altium_project::ruled(
        src.path(),
        &FIXTURE,
        &[
            "|RULEKIND=Clearance|NAME=InnerPoly|PRIORITY=0|ENABLED=TRUE|SCOPE1EXPRESSION=InPolygon And OnLayer('Inner 3')|SCOPE2EXPRESSION=All|GAP=20mil",
            "|RULEKIND=Width|NAME=InnerWidth|PRIORITY=0|ENABLED=TRUE|SCOPE1EXPRESSION=OnLayer('Inner 1') Or OnLayer('Inner 2')|MINLIMIT=5mil|PREFEREDWIDTH=5mil|MAXLIMIT=40mil",
            "|RULEKIND=Width|NAME=NoLayer|PRIORITY=0|ENABLED=TRUE|SCOPE1EXPRESSION=OnLayer('Inner 9')|MINLIMIT=5mil|PREFEREDWIDTH=5mil|MAXLIMIT=40mil",
        ],
    );
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let (_, rules) = rules_of(&root);
    let of = |id: &str| &rules["scoped"][id];
    assert_eq!(
        of("altium-innerpoly")["scope"],
        serde_json::json!({"all": [{"kind": "pour"}, {"layer": ["in3"]}]}),
        "{rules}"
    );
    assert_eq!(of("altium-innerpoly")["set"]["clearance_nm"], 508_000);
    assert_eq!(
        of("altium-innerwidth")["scope"],
        serde_json::json!({"any": [{"layer": ["in1"]}, {"layer": ["in2"]}]}),
        "{rules}"
    );
    assert_eq!(of("altium-innerwidth")["set"]["track_width_nm"], 127_000);
    // A layer the board lacks: said, not guessed.
    let notes = v["result"]["notes"]["list"].as_array().unwrap();
    let lost = notes
        .iter()
        .find(|n| n["details"]["name"] == "NoLayer")
        .expect("a note");
    assert_eq!(lost["code"], "import_rule_dropped");
    assert_eq!(lost["details"]["condition"], "OnLayer('Inner 9')");
}

/// What the import writes is what the board's own check judges (ryueda
/// 16.J): a layer Altium's rule keeps tracks off is `route_layer` at each
/// track on it, by the rule's name.
#[test]
fn the_import_reads_what_board_drc_judges() {
    let (_dir, root) = project();
    let src = tempfile::tempdir().unwrap();
    let p = altium_project::ruled(
        src.path(),
        &FIXTURE,
        &[
            "|RULEKIND=RoutingLayers|NAME=OffTheTop|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=IsTrack And OnTop|TOP LAYER_V5=FALSE|MID LAYER 1_V5=TRUE|MID LAYER 2_V5=TRUE|MID LAYER 3_V5=TRUE|MID LAYER 4_V5=TRUE|BOTTOM LAYER_V5=TRUE",
        ],
    );
    let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let (board, rules) = rules_of(&root);
    let rule = &rules["scoped"]["altium-offthetop"];
    assert_eq!(
        rule["set"]["layers_allowed"],
        serde_json::json!(["in1", "in2", "in3", "in4", "bottom"]),
        "{rules}"
    );
    let drc = ryueda(&root, &["board", "drc", &board, "--code", "route_layer"]);
    let found = drc.to_string();
    assert!(found.contains("route_layer"), "{drc}");
    assert!(found.contains("altium-offthetop"), "{drc}");
}

/// One rule at a time (the review of #2386): none stops the import, and a
/// least the preset doesn't hold the board to is said with the value it
/// does (`preset_floor`).
#[test]
fn a_rule_under_or_over_the_preset_stops_no_import() {
    use serde_json::json;
    for (rule, said) in [
        (
            "|RULEKIND=Clearance|NAME=One|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=8mil|OBJECTCLEARANCES=ClearanceObj_Track-ClearanceObj_Hole:20000",
            None,
        ),
        (
            "|RULEKIND=RoutingVias|NAME=One|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=InNet('GND')|HOLEWIDTH=4mil|WIDTH=6mil",
            None,
        ),
        (
            "|RULEKIND=HoleSize|NAME=One|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|MINLIMIT=30mil|MAXLIMIT=300mil|ABSOLUTEVALUES=TRUE",
            Some((762_000, 150_000)),
        ),
        (
            "|RULEKIND=MinimumAnnularRing|NAME=One|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|MINIMUMRING=30mil",
            Some((762_000, 50_000)),
        ),
        (
            "|RULEKIND=HoleToHoleClearance|NAME=One|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=60mil",
            Some((1_524_000, 200_000)),
        ),
    ] {
        let (_dir, root) = project();
        let src = tempfile::tempdir().unwrap();
        let p = altium_project::ruled(src.path(), &FIXTURE, &[rule]);
        let v = ryueda(&root, &["import", "design", p.to_str().unwrap()]);
        assert_eq!(v["ok"], true, "{rule}: {v}");
        let floors: Vec<_> = v["result"]["notes"]["list"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| &n["details"])
            .filter(|d| d["name"] == "One" && d["reason"] == "preset_floor")
            .map(|d| (d["altium_nm"].clone(), d["taken_nm"].clone()))
            .collect();
        let want: Vec<_> = said.iter().map(|(a, t)| (json!(a), json!(t))).collect();
        assert_eq!(floors, want, "{rule}");
        // Nor is anything taken out for want of a floor.
        assert!(!v.to_string().contains("not_held"), "{rule}: {v}");
    }
}
