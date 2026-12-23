//! Feature files from bytes. Any text must either load to a feature that
//! writes back canonically and reads back equal, or give a structured
//! error. Loaded, it is built as feature `f` of a part after boxes `b`
//! and `c`, a rectangle sketch `s`, a sketch `t` on `b`'s top with a lone
//! point, a sketch `x` on `b`'s top holding a text (ryucad 55.B), an open
//! L sketch `u`, a pocket `k` cut from `b`'s top and an
//! import `m` (a reference for inputs of odd length, on which nothing may
//! act; placed 10 mm along x for lengths a multiple of three) of a seeded body ryustep wrote (`imports/seeded.step`,
//! products `s0` to `s7`, which an import `f` may select too; assemblies
//! place the part without it), so its references resolve
//! against real faces, edges and vertices, its operations act on real
//! solids, its fillets and chamfers (seeded with `b`'s edges) round real
//! edges, its holes drill at `t`'s point, its patterns repeat `k`, and
//! its shells and offsets (seeded with `b`'s faces) hollow and grow `b`,
//! its face tweaks (seeded with `b`'s faces) move, offset and replace
//! `b`'s faces, its drafts (seeded with `b`'s walls) draft them about xy
//! and from a parting line, its direct edits delete `b`'s faces, by face
//! and by seed, and let a tweak change its topology, its blend edits
//! delete `b`'s blends by size (none) and by face, and resize them (`b`
//! has none, so both are the kernel's `not_a_blend`), and
//! its mirrors and splits copy and divide `b`, its base flanges make
//! plates of `s` and bent sections of `u` (an open L, so its radius
//! bends a corner), and its flanges bend and flange `b`'s
//! edges, and its unfolds and refolds lay flat and fold back `w`, a bent
//! section of `u` (its unfolds of the box `b`, which no base flange
//! founded, give their allowance or are refused), its forms press
//! dimples, bridges, louvres and extruded holes into `w` at `t`'s point
//! (ryucad 42.B and 42.C), and seeds fill `s`'s
//! loop of lines, extract `b`'s faces, sew sheets, and thicken a sheet (as
//! new) and `b`'s face (joined to `b`):
//! building must succeed or give a structured error, every body it leaves
//! must pass the checks, cross or overlap itself nowhere and mesh with no
//! faults, and a sketch that solves must solve to finite
//! positions that are current: solving them again, in the same context,
//! changes nothing. An instance is built instead as feature `f` of an
//! assembly `asm` in a project holding that part as `fz` and an assembly
//! `sub` placing `asm`: it must place its part or give a structured error,
//! never an internal one, and every occurrence must be finite and sound.
//! A mate may carry limits: what settles is within them unless driven.
//! Features read the project's parameters `wall` (3 mm) and `gap`
//! (`wall / 2`), as a part reads its project's. A datum built must be
//! finite; seeds build datums on `s`, `t` and `b`'s edges, coordinate
//! systems by each construction on `t`'s point, `s`'s lines and `b`, and a sketch
//! on `s`'s plane projecting a point of `t`. A path or helix built must be
//! finite and pass ryukei's path checks as it was built (closed or not
//! alike); seeds build helices about z and `b`'s edge, and paths of
//! `s`'s lines and `b`'s edges. A sweep's bodies pass the same checks as
//! any; seeds sweep `s` along `b`'s edge (twisted and scaled, binormal),
//! along a line of its own plane (a typed refusal), and joined to `b`.
//! A loft's bodies pass them too; seeds loft `s` to `c`'s front face
//! (turned over to face along the loft), joined to `b` with a weighted
//! start tangent, cut through `b` to its back face, and closed round
//! both (a typed refusal). Surface sweeps (ryucad 18) found sheets that
//! pass them too: seeds sweep `s` as surfaces (an extrude, a revolve about
//! its first line, a sweep along `b`'s edge, a loft of `s` to `t`, a
//! typed refusal), a planar face of `s`, and a surface joined to `b` (a
//! typed refusal). Seeds split `b` by `m` and by `c`, `m` by `b`, `c` by a
//! face of `b`, and cut, offset and mirror `m` (ryucad 18.C's trims).
//! A mate or an instance pattern is built the same way, after instances
//! `i1` (free) and `i2` (fixed) of `fz`: what it solves and places must be
//! finite and sound too. Each assembly's interference and clearances are
//! found, and found again with nothing cached: the same reports, every
//! volume, box and distance finite, and a pair sharing a volume 0 apart.
//! Each assembly is swept too, `i1` a quarter turn, from what it cached
//! and from nothing: the same report, or a typed refusal.
//! An insert, a delete of bodies, or a feature naming an inserted solid
//! (`i/…`) is built as feature `f` of a part `fz` after an insert `i` of
//! a part `src` holding the base (design 521): it must build or give a
//! structured error, never an internal one, and every body it leaves
//! must pass the checks as any does.
//! Each case runs under `ryukei_testkit::fuzz_case` (plan 30.D, #769): its
//! rebuilds, interference and sweeps carry a job on the case's cancel
//! flag, so they stop at its deadline, and its own checks and meshes share
//! the case's budget too. A case stopped so ends there, as a typed stop
//! (`cancelled`, `Cancelled` or `BudgetExceeded`), never a find.
//! Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryucad::doc::canonical;
use ryucad::doc::files::{Feature, Manifest, PartFile};
use ryucad::doc::id::Id;
use ryucad::doc::project::Part;
use ryucad::doc::sketch::Geometry;
use ryucad::expr::Env;
use ryucad::motion::Job;
use ryucad::rebuild::{Output, Run, rebuild_part_in};
use ryucad::units::Unit;
use ryukei::check::{Fault, check, check_intersections_with};
use ryukei::mesh::{MeshParams, check_mesh, tessellate_with};
use ryukei_testkit::FuzzCase;
use std::collections::BTreeMap;
use std::sync::OnceLock;

fn id(s: &str) -> Id {
    Id::parse(s, "feature").unwrap()
}

/// A kernel call stopped by the fuzz case: its deadline or budget.
fn stopped(e: &ryukei::Error) -> bool {
    matches!(
        e,
        ryukei::Error::Cancelled | ryukei::Error::BudgetExceeded { .. }
    )
}

/// A ryucad request stopped by the fuzz case's deadline.
fn cancelled(e: &ryucad::error::Error) -> bool {
    e.code == ryucad::error::Code::Cancelled
}

/// The project's parameters every fuzzed feature may read.
fn project() -> &'static Env {
    static PROJECT: OnceLock<Env> = OnceLock::new();
    PROJECT.get_or_init(|| {
        Env::new(&BTreeMap::from([
            (
                "wall".to_owned(),
                ryucad::expr::Expr::parse("3 mm").unwrap(),
            ),
            (
                "gap".to_owned(),
                ryucad::expr::Expr::parse("wall / 2").unwrap(),
            ),
        ]))
    })
}

/// The boxes `b` and `c`, the sketches `s` and `t` and the pocket `k`
/// every fuzzed feature follows.
fn base() -> &'static [(Id, Feature)] {
    static BASE: OnceLock<Vec<(Id, Feature)>> = OnceLock::new();
    BASE.get_or_init(|| {
        let b = r#"{"format": 1, "kind": "ryucad.feature", "type": "box",
                    "params": {"x": "20 mm", "y": "10 mm", "z": "5 mm"},
                    "placement": {"origin": ["0 mm", "0 mm", "0 mm"],
                                  "x": [1, 0, 0], "z": [0, 0, 1]}}"#;
        let s = r#"{"format": 2, "kind": "ryucad.feature", "type": "sketch", "plane": "zx",
                    "constraints": {},
                    "entities": {
                        "p1": {"type": "point", "m": [0.002, 0.002]},
                        "p2": {"type": "point", "m": [0.008, 0.002]},
                        "p3": {"type": "point", "m": [0.008, 0.006]},
                        "p4": {"type": "point", "m": [0.002, 0.006]},
                        "l1": {"type": "line", "start": "p1", "end": "p2"},
                        "l2": {"type": "line", "start": "p2", "end": "p3"},
                        "l3": {"type": "line", "start": "p3", "end": "p4"},
                        "l4": {"type": "line", "start": "p4", "end": "p1"}}}"#;
        let u = r#"{"format": 2, "kind": "ryucad.feature", "type": "sketch", "plane": "xy",
                    "constraints": {},
                    "entities": {
                        "p1": {"type": "point", "m": [0.04, 0.0]},
                        "p2": {"type": "point", "m": [0.03, 0.0]},
                        "p3": {"type": "point", "m": [0.03, 0.01]},
                        "l1": {"type": "line", "start": "p1", "end": "p2"},
                        "l2": {"type": "line", "start": "p2", "end": "p3"}}}"#;
        // A bent section of `u`, so unfolds and refolds act on sheet metal.
        let w = r#"{"format": 11, "kind": "ryucad.feature", "type": "base_flange",
                    "sketch": "u", "thickness": "1.5 mm", "radius": "1 mm",
                    "depth": "20 mm", "allowance": {"k_factor": "0.44"}}"#;
        let c = r#"{"format": 1, "kind": "ryucad.feature", "type": "box",
                    "params": {"x": "8 mm", "y": "8 mm", "z": "8 mm"},
                    "placement": {"origin": ["16 mm", "4 mm", "2 mm"],
                                  "x": [1, 0, 0], "z": [0, 0, 1]}}"#;
        let t = r#"{"format": 2, "kind": "ryucad.feature", "type": "sketch",
                    "placement": {"origin": ["0 mm", "0 mm", "5 mm"],
                                  "x": [1, 0, 0], "z": [0, 0, 1]},
                    "constraints": {},
                    "entities": {"p1": {"type": "point", "m": [0.005, 0.005]}}}"#;
        // A text on `b`'s top (ryucad 55.B), so a fuzzed extrude of `x`
        // embosses or engraves lettering.
        let x = r#"{"format": 39, "kind": "ryucad.feature", "type": "sketch",
                    "placement": {"origin": ["0 mm", "0 mm", "5 mm"],
                                  "x": [1, 0, 0], "z": [0, 0, 1]},
                    "constraints": {},
                    "entities": {"p1": {"type": "point", "m": [0.002, 0.003]},
                                 "t1": {"type": "text", "text": "Rg8", "height": "3 mm",
                                        "at": "p1"}}}"#;
        let k = r#"{"format": 3, "kind": "ryucad.feature", "type": "box",
                    "params": {"x": "2 mm", "y": "2 mm", "z": "2 mm"},
                    "placement": {"origin": ["9 mm", "4 mm", "4 mm"],
                                  "x": [1, 0, 0], "z": [0, 0, 1]},
                    "operation": "cut", "targets": ["b"]}"#;
        let read = |t: &str| {
            Feature::from_json(&canonical::parse(t).unwrap(), Unit::Mm, &Env::empty()).unwrap()
        };
        vec![
            (id("b"), read(b)),
            (id("c"), read(c)),
            (id("s"), read(s)),
            (id("t"), read(t)),
            (id("x"), read(x)),
            (id("u"), read(u)),
            (id("k"), read(k)),
            (id("w"), read(w)),
        ]
    })
}

/// The file the imports read: eight race bodies (the five primitives,
/// then seeded sweeps, booleans and blends) ryustep wrote, each its own
/// product `s<i>`, at a fixed time stamp so its BLAKE3 never changes.
fn seeded() -> &'static ryucad::doc::project::ImportFile {
    static FILE: OnceLock<ryucad::doc::project::ImportFile> = OnceLock::new();
    FILE.get_or_init(|| {
        let products = ryukei_testkit::race::writable(8)
            .into_iter()
            .enumerate()
            .map(|(i, b)| ryustep::Product {
                id: format!("s{i}"),
                name: format!("s{i}"),
                bodies: vec![b],
                ..Default::default()
            })
            .collect();
        let opts = ryustep::WriteOptions {
            time_stamp: "2026-10-27T00:00:00".into(),
            ..Default::default()
        };
        let model = ryustep::WriteModel { products };
        // Each body a colour, every third face its own (plan 24.B): the
        // file layer is read wherever an import is.
        let paints = ryustep::Paints {
            bodies: model
                .products
                .iter()
                .enumerate()
                .map(|(k, p)| ryustep::BodyPaint {
                    product: k,
                    body: 0,
                    base: Some(ryustep::Paint {
                        colour: [(k * 40) as u8, 128, 255 - (k * 30) as u8],
                        opacity: if k % 2 == 0 { 1.0 } else { 0.5 },
                    }),
                    faces: p.bodies[0]
                        .faces()
                        .step_by(3)
                        .map(|f| {
                            (
                                p.bodies[0].face(f).unwrap().name,
                                ryustep::Paint {
                                    colour: [255, 0, (k * 20) as u8],
                                    opacity: 1.0,
                                },
                            )
                        })
                        .collect(),
                })
                .collect(),
            occurrences: Vec::new(),
        };
        // Product s0 a material with its density and two attributes
        // (plan 24.C): the importer reads properties wherever it reads a
        // file. The fuzz target builds no project, so no `ryupdm.json`
        // maps them onto properties; that runs in ryucad's tests.
        let data = ryustep::PartData {
            aspects: Vec::new(),
            products: vec![ryustep::ProductData {
                product: 0,
                material: Some(ryustep::MaterialData {
                    name: "Steel".into(),
                    density: Some(7850.0),
                }),
                attributes: vec![
                    ryustep::AttributeData {
                        name: "Finish".into(),
                        value: ryustep::DataValue::Text("red".into()),
                    },
                    ryustep::AttributeData {
                        name: "Count".into(),
                        value: ryustep::DataValue::Integer(4),
                    },
                ],
            }],
        };
        let bytes = ryustep::write_with_data(&model, &[], &paints, &data, &opts)
            .unwrap()
            .bytes;
        ryucad::doc::project::ImportFile::new(bytes)
    })
}

/// The import `m` of `s1`'s body (a cylinder) a part's `f` follows: a
/// healed solid, or with `reference` a reference (design 364); with
/// `placed`, placed 10 mm along x as a flattened import places a body.
fn import_m(reference: bool, placed: bool) -> Feature {
    let mode = if reference {
        r#", "mode": "reference""#
    } else {
        ""
    };
    let place = if placed {
        r#", "place": {"pose": {"origin_m": [0.01, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]},
                       "via": [{"product": {"id": "s1", "name": "s1"}, "usage": "1"}]}"#
    } else {
        ""
    };
    let m = format!(
        r#"{{"format": {}, "kind": "ryucad.feature", "type": "import", "body": 0,
             "file": {{"path": "imports/seeded.step", "blake3": "{}"}},
             "product": {{"id": "s1", "name": "s1"}}{mode}{place}}}"#,
        if placed {
            17
        } else if reference {
            13
        } else {
            5
        },
        seeded().blake3
    );
    Feature::from_json(&canonical::parse(&m).unwrap(), Unit::Mm, &Env::empty()).unwrap()
}

/// Part `fz`: the base, the import `m` (a reference when asked, placed
/// when asked), then `f`.
fn part(f: Feature, reference: bool, placed: bool) -> Part {
    let mut features: BTreeMap<Id, ryucad::error::Result<Feature>> = base()
        .iter()
        .map(|(i, x)| (i.clone(), Ok(x.clone())))
        .collect();
    features.insert(id("m"), Ok(import_m(reference, placed)));
    features.insert(id("f"), Ok(f));
    Part {
        id: Id::parse("fz", "part").unwrap(),
        file: Ok(PartFile::new(vec![
            id("b"),
            id("c"),
            id("s"),
            id("t"),
            id("x"),
            id("u"),
            id("k"),
            id("m"),
            id("f"),
        ])),
        parameters: None,
        manufacture: None,
        env: project().clone(),
        project_reads: Default::default(),
        // No project table: a hole's derived sizes are the built-ins'.
        hole_standards: None,
        features,
        uses: BTreeMap::new(),
        explode_uses: Default::default(),
        motions: Default::default(),
        motion_uses: Default::default(),
        acts: BTreeMap::new(),
        imports: BTreeMap::from([("imports/seeded.step".to_owned(), seeded().clone())]),
        // No project fonts: a text sets in a bundled face.
        fonts: BTreeMap::new(),
        views: BTreeMap::new(),
        appearance: None,
        explodes: BTreeMap::new(),
        drawings: BTreeMap::new(),
        revision: String::new(),
    }
}

/// Builds instance, mate or instance pattern `f` (as written) in assembly
/// `asm` of a project with part `fz` (the base) and an assembly `sub`
/// placing `asm`; a mate or a pattern follows instances `i1` (free, 20 mm
/// up) and `i2` (fixed) of `fz`.
fn assemble(written: &str, after_instances: bool, job: &Job) {
    use ryucad::assembly::{Rebuild, Store};
    use ryucad::error::{Code, Error};
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut put = |path: &str, v: serde_json::Value| {
        files.insert(path.to_owned(), canonical::to_string(&v).into_bytes());
    };
    put(
        "ryucad.json",
        serde_json::json!({"default_unit": "mm", "format": 1, "kind": "ryucad.project"}),
    );
    put(
        "parameters.json",
        serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                           "parameters": {"wall": "3 mm", "gap": "wall / 2"}}),
    );
    put(
        "parts/fz/part.json",
        PartFile::new(base().iter().map(|(i, _)| i.clone()).collect()).to_json(),
    );
    for (i, f) in base() {
        put(&format!("parts/fz/features/{i}.json"), f.to_json());
    }
    let assembly = |list: &[&str]| {
        serde_json::json!({"features": list, "format": 2, "kind": "ryucad.part",
                           "part_kind": "assembly"})
    };
    if after_instances {
        put("parts/asm/part.json", assembly(&["i1", "i2", "f"]));
        for (i, z, fixed) in [("i1", 0.02, false), ("i2", 0.0, true)] {
            put(
                &format!("parts/asm/features/{i}.json"),
                serde_json::json!({"format": 4, "kind": "ryucad.feature", "type": "instance",
                                   "part": "fz", "rev": "working", "fixed": fixed,
                                   "pose": {"origin_m": [0, 0, z], "z": [0, 0, 1], "x": [1, 0, 0]}}),
            );
        }
    } else {
        put("parts/asm/part.json", assembly(&["f"]));
    }
    put(
        "parts/asm/features/f.json",
        canonical::parse(written).unwrap(),
    );
    put("parts/sub/part.json", assembly(&["a"]));
    put(
        "parts/sub/features/a.json",
        serde_json::json!({"format": 4, "kind": "ryucad.feature", "type": "instance",
                           "part": "asm", "rev": "working",
                           "pose": {"origin_m": [0, 0, 0.01], "z": [0, 0, 1], "x": [1, 0, 0]}}),
    );
    let project = ryucad::doc::project::Project::load_from(std::path::Path::new("/fz"), &files)
        .expect("the project loads");
    let pins = ryucad::assembly::pins(&project, |part, rev, _within| {
        Err(Error::new(
            Code::LabelNotFound,
            format!("{part} has no {}", rev.text()),
        ))
    });
    let mut r = Rebuild::new(&project, &pins, Store::default());
    r.job = job.clone();
    for asm in ["asm", "sub"] {
        let result = match r.result(&Id::parse(asm, "part").unwrap()) {
            Ok(result) => result.clone(),
            Err(e) if cancelled(&e) => return,
            Err(e) => panic!("assemblies rebuild: {e:?}"),
        };
        let sound = |p: &ryucad::assembly::Placed| {
            for o in &p.model.occurrences {
                let pose = ryucad::assembly::rigid_pose(&o.pose);
                assert!(
                    pose.origin_m
                        .iter()
                        .chain(&pose.z)
                        .chain(&pose.x)
                        .all(|x| x.is_finite())
                );
                for sd in &o.solids {
                    assert!(ryukei::check::check(&sd.built.body).is_empty());
                }
            }
        };
        for (_, out) in &result.features {
            match out {
                Ok(Output::Instance(p)) => sound(p),
                Ok(Output::Copies(c)) => c.copies.iter().for_each(|c| sound(&c.placed)),
                Ok(Output::Mate(m)) => {
                    for f in [&m.a, &m.b] {
                        assert!(
                            f.rotation
                                .iter()
                                .flatten()
                                .chain(&f.origin)
                                .all(|x| x.is_finite())
                        );
                    }
                    if let Some(v) = &m.values {
                        for x in v.angle.iter().chain(&v.distance) {
                            assert!(x.value.is_finite(), "{v:?}");
                        }
                    }
                }
                Ok(_) => panic!("an assembly makes only instances, mates and copies"),
                Err(e) => assert_ne!(e.code, Code::Internal, "{e:?}"),
            }
        }
        if result.solve.as_ref().is_some_and(|s| s.report.converged) {
            let asm_part = project.part(&Id::parse(asm, "part").unwrap()).unwrap();
            for (fid, out) in &result.features {
                let (Ok(Output::Mate(m)), Some(Ok(ryucad::doc::files::Feature::Mate(doc)))) =
                    (out, asm_part.features.get(fid))
                else {
                    continue;
                };
                let (Some(v), Some(l)) = (m.values, &doc.limits) else { continue };
                let lim = ryucad::mate::limits(doc);
                if let (Some(r), Some(a), None) = (lim.angle, v.angle, &doc.angle) {
                    assert!(r.past(a.value, 1e-8).is_none(), "{fid}: {a:?} {l:?}");
                }
                if let (Some(r), Some(d), None) = (lim.distance, v.distance, &doc.distance) {
                    assert!(r.past(d.value, 1e-8).is_none(), "{fid}: {d:?} {l:?}");
                }
            }
        }
        let part = Id::parse(asm, "part").unwrap();
        let model = match r.model(&part, &ryucad::doc::assembly::Rev::Working) {
            Ok(model) => model,
            Err(e) if cancelled(&e) => return,
            Err(e) => panic!("its model: {e:?}"),
        };
        let found = |cache: &mut ryucad::interference::Cache| {
            ryucad::interference::find_for(&part, &model, &[], cache, job)
        };
        let mut cache = ryucad::interference::Cache::default();
        let v = match found(&mut cache) {
            Ok(v) => v,
            Err(e) if cancelled(&e) => return,
            Err(e) => panic!("interference: {e:?}"),
        };
        for (again, how) in [
            (found(&mut cache), "from what it cached"),
            (found(&mut Default::default()), "from nothing"),
        ] {
            match again {
                Ok(w) => assert_eq!(w, v, "{how}"),
                Err(e) if cancelled(&e) => return,
                Err(e) => panic!("interference {how}: {e:?}"),
            }
        }
        // Clearances likewise, each a finite distance with its bound, and
        // a pair interference finds sharing a volume at 0 when measured.
        let unit = ryucad::units::Unit::Mm;
        let near = |cache: &mut ryucad::clearance::Cache| {
            ryucad::clearance::find(&part, &model, &[], &[], None, unit, cache).expect("clearance")
        };
        let mut cache = ryucad::clearance::Cache::default();
        let c = near(&mut cache);
        assert_eq!(near(&mut cache), c, "from what it cached");
        assert_eq!(near(&mut Default::default()), c, "from nothing");
        for x in c["clearances"].as_array().unwrap() {
            let d = &x["distance"];
            assert!(
                d["m"].as_f64().is_some_and(|m| m.is_finite() && m >= 0.0),
                "{x}"
            );
            let shared = v["interferences"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["a"] == x["a"] && i["b"] == x["b"]);
            assert!(!shared || d["m"] == 0.0, "an interference {x} apart");
        }
        for i in v["interferences"].as_array().unwrap() {
            assert!(i["volume_m3"].as_f64().is_some_and(f64::is_finite), "{i}");
            for k in ["min_m", "max_m"] {
                assert!(
                    i["box"][k]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|x| x.as_f64().is_some_and(f64::is_finite)),
                    "{i}"
                );
            }
        }
        // A sweep (ryucad 26.B): `i1` turned a quarter turn about z in five
        // steps with interference, clearance and refining, from what it
        // cached and from nothing alike, or a typed refusal. Never an
        // internal error.
        let asm_part = project.part(&part).unwrap();
        if let Ok(file) = ryucad::doc::motion::MotionFile::from_json(
            &serde_json::json!({"format": 1, "kind": "ryucad.motion", "steps": 5,
                "drives": [{"instances": ["i1"], "rotate": {"axis":
                    {"origin": ["0 mm", "0 mm", "0 mm"], "direction": "z"},
                    "from": "0 deg", "to": "90 deg"}}]}),
            unit,
            &asm_part.env,
        ) {
            let rest = ryucad::motion::Rest::of(&result);
            if let Ok(resolved) = ryucad::motion::resolve(&part, asm_part, &rest, "fz", &file) {
                let input = ryucad::motion::Input {
                    asm: &part,
                    part: asm_part,
                    result: &result,
                    model: &model,
                    unit,
                };
                let opts = ryucad::motion::Options {
                    interference: true,
                    clearance: true,
                    refine: 4,
                    ..Default::default()
                };
                let run = |i: &mut ryucad::interference::Cache,
                           c: &mut ryucad::clearance::Cache| {
                    ryucad::motion::sweep(
                        &input,
                        None,
                        &resolved,
                        &opts,
                        ryucad::motion::Caches {
                            interference: i,
                            clearance: c,
                        },
                        job,
                    )
                };
                let (mut i, mut c) = (Default::default(), Default::default());
                match run(&mut i, &mut c) {
                    Ok(v) => {
                        for (again, how) in [
                            (run(&mut i, &mut c), "from what it cached"),
                            (
                                run(&mut Default::default(), &mut Default::default()),
                                "from nothing",
                            ),
                        ] {
                            match again {
                                Ok(w) => assert_eq!(w, v, "{how}"),
                                Err(e) if cancelled(&e) => return,
                                Err(e) => panic!("the sweep {how}: {e:?}"),
                            }
                        }
                    }
                    Err(e) => assert_ne!(e.code, Code::Internal, "{e:?}"),
                }
            }
        }
    }
}

/// Builds `written` (an insert, a delete of bodies, or a feature naming
/// `i/…`) as feature `f` of part `fz`, after an insert `i` of part `src`,
/// the base, at working.
fn inserted(written: &str, case: &FuzzCase, job: &Job) {
    use ryucad::assembly::{Rebuild, Store};
    use ryucad::error::{Code, Error};
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut put = |path: &str, v: serde_json::Value| {
        files.insert(path.to_owned(), canonical::to_string(&v).into_bytes());
    };
    put(
        "ryucad.json",
        serde_json::json!({"default_unit": "mm", "format": 1, "kind": "ryucad.project"}),
    );
    put(
        "parameters.json",
        serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                           "parameters": {"wall": "3 mm", "gap": "wall / 2"}}),
    );
    put(
        "parts/src/part.json",
        PartFile::new(base().iter().map(|(i, _)| i.clone()).collect()).to_json(),
    );
    for (i, f) in base() {
        put(&format!("parts/src/features/{i}.json"), f.to_json());
    }
    put(
        "parts/fz/part.json",
        PartFile::new(vec![id("i"), id("f")]).to_json(),
    );
    put(
        "parts/fz/features/i.json",
        serde_json::json!({"format": 21, "kind": "ryucad.feature", "type": "insert",
                           "part": "src", "rev": "working"}),
    );
    put("parts/fz/features/f.json", canonical::parse(written).unwrap());
    let project = ryucad::doc::project::Project::load_from(std::path::Path::new("/fz"), &files)
        .expect("the project loads");
    let pins = ryucad::assembly::pins(&project, |part, rev, _within| {
        Err(Error::new(
            Code::LabelNotFound,
            format!("{part} has no {}", rev.text()),
        ))
    });
    let mut r = Rebuild::new(&project, &pins, Store::default());
    r.job = job.clone();
    let Ok(result) = r.result(&Id::parse("fz", "part").unwrap()) else {
        return;
    };
    let params = MeshParams {
        max_triangles: 200_000,
        ..MeshParams::new(2e-4, 0.5)
    };
    for (fid, out) in &result.features {
        match out {
            Ok(Output::Solids(m)) => {
                for (_, b) in m.solids.iter().filter(|(_, b)| !b.reference) {
                    assert_eq!(check(&b.body), [], "{fid}");
                    // An inserted solid is the source's, checked there.
                    if *fid == id("i") {
                        continue;
                    }
                    let faults = match case.run(|w| check_intersections_with(&b.body, w)) {
                        Ok(faults) => faults,
                        Err(e) if stopped(&e) => return,
                        Err(e) => panic!("unexpected {e:?}"),
                    };
                    for fault in faults {
                        assert!(matches!(fault, Fault::CannotCheck { .. }), "{fault:?}");
                    }
                    match case.run(|w| tessellate_with(&b.body, &params, w)) {
                        Err(e) if stopped(&e) => return,
                        Ok(mesh) => assert_eq!(mesh.faults, []),
                        Err(ryukei::Error::MeshTooLarge { .. }) => {}
                        Err(e) => panic!("unexpected {e:?}"),
                    }
                }
            }
            Ok(_) => {}
            Err(e) => assert_ne!(e.code, Code::Internal, "{fid}: {e:?}"),
        }
    }
}

/// Whether feature JSON `v` names an inserted solid (`i/…`) anywhere.
fn names_inserted(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::String(s) => s.starts_with("i/"),
        serde_json::Value::Array(a) => a.iter().any(names_inserted),
        serde_json::Value::Object(o) => {
            (o.get("feature").and_then(|f| f.as_str()) == Some("i") && o.contains_key("solid"))
                || o.values().any(names_inserted)
        }
        _ => false,
    }
}

fuzz_target!(|data: &[u8]| {
    // The import file is built once a process, before any case's deadline
    // starts: it takes no work, so a cancel can't stop it, and it is the
    // target's setup, not the case (plan 30.D).
    seeded();
    ryukei_testkit::fuzz_case(|case| {
        let job = Job::new("fuzz", "fuzz", "feature", case.cancel_flag());
        one(data, case, &job);
    });
});

/// One case: `data` read as a feature file and built.
fn one(data: &[u8], case: &FuzzCase, job: &Job) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(v) = canonical::parse(text) else {
        return;
    };
    let _ = Manifest::from_json(&v);
    let _ = PartFile::from_json(&v);
    let _ = ryucad::doc::components::from_json(&v);
    let Ok(f) = Feature::from_json(&v, Unit::Mm, project()) else {
        return;
    };
    let written = canonical::to_string(&f.to_json());
    let back =
        Feature::from_json(&canonical::parse(&written).unwrap(), Unit::In, project()).unwrap();
    assert_eq!(back, f);
    assert_eq!(canonical::to_string(&back.to_json()), written);
    if let Feature::Instance(_) = &f {
        assemble(&written, false, job);
        return;
    }
    if f.inserts() || !f.deletes().is_empty() || names_inserted(&f.to_json()) {
        inserted(&written, case, job);
        return;
    }
    if matches!(f, Feature::Mate(_) | Feature::InstancePattern(_)) {
        assemble(&written, true, job);
        return;
    }
    // Inputs of odd length make the import `m` a reference: nothing may
    // act on it, and its body checks only its topology.
    let reference = data.len() % 2 == 1;
    // Inputs whose length is a multiple of three place it 10 mm along x,
    // as a flattened import does.
    let placed = data.len() % 3 == 0;
    // A feature that changes `m`, as the table of what each feature wants
    // says: a split's tool is only read, which a reference allows.
    let acts_on_m = ryucad::kind::bodies_read(&f)
        .iter()
        .any(|r| r.changes && r.body.as_str() == "m");
    let part = part(f, reference, placed);
    let r = match rebuild_part_in(
        &part,
        &ryucad::rebuild::Cache::new(),
        &ryucad::assembly::Children::new(),
        None,
        &Run::with_job(job),
    ) {
        Ok((r, _)) => r,
        // Stopped at the case's deadline.
        Err(_) => return,
    };
    // The file layer reads wherever an import is (plan 24.B).
    let layer = ryucad::file_styles::of_part(&part, &r);
    for k in layer.faces.keys() {
        assert!(k.split_once('/').is_some_and(|(_, n)| n.len() == 32), "{k}");
    }
    let me = id("f");
    if reference {
        if let Some(Output::Solids(m)) = r.output(&id("m")) {
            for (_, b) in &m.solids {
                assert!(b.reference);
                assert_eq!(ryukei::check::check_topology(&b.body), []);
            }
        }
        // A feature acting on a reference never builds: it is refused
        // `reference_body`, or fails earlier on its own fields.
        if acts_on_m {
            if let Some(Ok(_)) = r.features.iter().find(|(i, _)| *i == me).map(|(_, o)| o) {
                panic!("a feature acting on a reference built");
            }
        }
    }
    match r.output(&me) {
        Some(Output::Solids(m)) => {
            let params = MeshParams {
                max_triangles: 200_000,
                ..MeshParams::new(2e-4, 0.5)
            };
            for (_, b) in m.solids.iter().filter(|(_, b)| !b.reference) {
                assert_eq!(check(&b.body), []);
                let faults = match case.run(|w| check_intersections_with(&b.body, w)) {
                    Ok(faults) => faults,
                    Err(e) if stopped(&e) => return,
                    Err(e) => panic!("unexpected {e:?}"),
                };
                for fault in faults {
                    assert!(matches!(fault, Fault::CannotCheck { .. }), "{fault:?}");
                }
                match case.run(|w| tessellate_with(&b.body, &params, w)) {
                    Err(e) if stopped(&e) => return,
                    Ok(mesh) => {
                        assert_eq!(mesh.faults, []);
                        assert_eq!(check_mesh(&b.body, &mesh), Ok(()));
                    }
                    Err(ryukei::Error::MeshTooLarge { .. }) => {}
                    Err(e) => panic!("unexpected {e:?}"),
                }
            }
        }
        Some(Output::Sketch(solved)) => {
            for e in solved.sketch.entities.values() {
                match e.geometry {
                    Geometry::Point { m } => assert!(m.iter().all(|x| x.is_finite())),
                    Geometry::Circle { r_m, .. } => assert!(r_m.is_finite() && r_m >= 0.0),
                    _ => {}
                }
            }
            // Every laid-out text is finite (ryucad 55.B).
            for p in solved.texts.values() {
                let l = &p.layout;
                assert!(l.scale.is_finite() && l.scale > 0.0 && l.height.is_finite());
                if let Some((lo, hi)) = l.ink_bounds() {
                    assert!(lo.iter().chain(&hi).all(|x| x.is_finite()), "{lo:?} {hi:?}");
                }
            }
            let ctx = ryucad::sketch::context(&part, part.order(), &me, &solved.sketch, &r)
                .expect("what resolved once resolves again");
            let again = ryucad::sketch::solve_in(&me, &solved.sketch, &ctx).unwrap();
            assert!(!again.stale);
        }
        // A datum is finite.
        Some(Output::Datum(d)) => {
            let r = d.report();
            for k in ["origin_m", "normal", "direction", "x", "y", "z"] {
                if let Some(a) = r[k].as_array() {
                    assert!(
                        a.iter().all(|x| x.as_f64().is_some_and(f64::is_finite)),
                        "{r}"
                    );
                }
            }
        }
        // A path or helix is finite, and its checked path checks again.
        Some(Output::Path(m)) => {
            let r = m.report(&part.id);
            assert!(
                m.length.value().is_finite() && m.length.value() > 0.0,
                "{r}"
            );
            for seg in r["segments"].as_array().unwrap() {
                for k in ["start_m", "end_m"] {
                    let a = seg[k].as_array().unwrap();
                    assert!(
                        a.iter().all(|x| x.as_f64().is_some_and(f64::is_finite)),
                        "{r}"
                    );
                }
            }
            assert_eq!(m.kernel().check(), Ok(m.closed), "{r}");
        }
        // An assembly's feature in a part fails before it builds.
        // A cosmetic thread is data: its ring sits on its faces' axis.
        Some(Output::Thread(t)) => {
            assert!(t.thread.ring_diameter().is_finite(), "{t:?}");
        }
        Some(Output::Instance(_) | Output::Mate(_) | Output::Copies(_)) => {
            panic!("an assembly's feature built in a part")
        }
        // A field (ryufield 1.B) is never a solid; its body, sampled under
        // the case's deadline, has a finite certified volume and mesh.
        Some(Output::Field(f)) => {
            assert!(r.output(&me).unwrap().solids().is_empty());
            assert_eq!(f.hash.len(), 32);
            if let Some(b) = &f.body
                && let Ok(s) = b.sampled(&me, job)
            {
                assert!(s.volume.value.is_finite() && s.volume.bound >= 0.0, "{:?}", s.volume);
                assert!(s.raw.positions.iter().all(|p| p.iter().all(|x| x.is_finite())));
            }
        }
        None => {}
    }
}
