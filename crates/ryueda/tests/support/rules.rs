//! The projects ryueda 18.D's rule tests judge: the committed CLI
//! fixtures (`tests/data/cli-fixtures`) copied into a folder of their
//! own, with rules in each of the four layers where a test needs them.

#![allow(dead_code)]

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let (p, at) = (e.path(), to.join(e.file_name()));
        if p.is_dir() {
            copy(&p, &at);
        } else {
            fs::copy(&p, &at).unwrap();
        }
    }
}

/// The committed fixture `name` in a new folder that outlives the test,
/// a repository's root; its `board` project's folder.
pub fn project(name: &str) -> PathBuf {
    let dir = tempfile::tempdir().unwrap().keep();
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/cli-fixtures")
        .join(name);
    copy(&from, &dir);
    fs::create_dir_all(dir.join(".git")).unwrap();
    dir.join("board").canonicalize().unwrap()
}

/// `v` written canonically at `dir/rel`.
pub fn write(dir: &Path, rel: &str, v: &Value) {
    let at = dir.join(rel);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, ryueda::canonical::to_string(v)).unwrap();
}

/// A rule file's JSON: `fields` with its kind, format and `id`.
pub fn rule(id: &str, mut fields: Value) -> Value {
    let o = fields.as_object_mut().unwrap();
    o.insert("kind".into(), json!("ryueda.rule"));
    o.insert("format".into(), json!(1));
    o.insert("id".into(), json!(id));
    fields
}

/// A library project at `../<name>` beside `board`, named `name` in its
/// manifest; its folder.
pub fn library(board: &Path, name: &str, project: &str) -> PathBuf {
    let dir = board.parent().unwrap().join(name);
    write(
        &dir,
        "ryueda.json",
        &json!({"kind": "ryueda.project", "format": 1, "default_unit": "mm",
            "project": project, "project_kind": "library"}),
    );
    let m = board.join("ryueda.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&m).unwrap()).unwrap();
    v["libraries"][name] = json!({"path": format!("../{name}")});
    fs::write(&m, ryueda::canonical::to_string(&v)).unwrap();
    dir
}

/// The breakout with a rule in each layer but the person's: the
/// organisation's `active_low_n` (the library project `org`, named by
/// `schematic.style_from`), the library `parts`' `vdd_decoupling`, and
/// the project's `led_left`.
pub fn with_layers() -> PathBuf {
    let board = project("breakout");
    let org = library(&board, "org", "0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f");
    write(
        &org,
        "style.json",
        &json!({"kind": "ryueda.style", "format": 1}),
    );
    write(
        &org,
        "library/rules/active_low_n.json",
        &rule(
            "active_low_n",
            json!({"what": "Active-low nets end in _N",
                "select": {"all": [{"kind": "net"}, {"name": "~{*}"}]},
                "require": {"name": "*_N"}}),
        ),
    );
    let parts = library(&board, "parts", "1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e");
    write(
        &parts,
        "library/rules/vdd_decoupling.json",
        &rule(
            "vdd_decoupling",
            json!({"what": "Every VDD pin has a capacitor to ground",
                "select": {"all": [{"kind": "pin"}, {"pin_name": "VDD*"}]},
                "require": {"part_on_net": {"category": "capacitor", "to": "ground"}}}),
        ),
    );
    write(
        &board,
        "rules/led_left.json",
        &rule(
            "led_left",
            json!({"what": "R1 left of U2",
                "select": {"all": [{"kind": "component"}, {"name": "R1"}]},
                "require": {"position": {"of": {"name": "U2"}, "side": "left"}}}),
        ),
    );
    let m = board.join("ryueda.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&m).unwrap()).unwrap();
    v["schematic"] = json!({"style_from": "org"});
    fs::write(&m, ryueda::canonical::to_string(&v)).unwrap();
    board
}

/// The organisation's `style.json` with `locks`.
pub fn lock_org(board: &Path, locks: &[&str]) {
    let org = board.parent().unwrap().join("org");
    write(
        &org,
        "style.json",
        &json!({"kind": "ryueda.style", "format": 1, "locks": locks}),
    );
}

/// A project's block laid out as its files have it, and the flattened
/// netlist of the design whose root it is (or holds it).
pub type Laid = (
    ryueda::project::Project,
    ryueda::design::BlockFiles,
    ryueda::schem::Laid,
    ryueda::netlist::Netlist,
);

/// The block `block` of the project at `dir`, laid out.
pub fn laid_in(dir: &Path, block: &str) -> Laid {
    let p = ryueda::project::Project::load(dir).unwrap();
    let id = ryueda::id::Id::parse(block, "block").unwrap();
    let b = p.conn.blocks[&id].clone();
    let laid = ryueda::schem::lay(&p, &b, None, &[], ryusch::input::Relayout::None).unwrap();
    let design = p.conn.designs.keys().next().unwrap().clone();
    let nl = ryueda::netlist::flatten(&p, &design).unwrap();
    (p, b, laid, nl)
}

/// The RP2040's block `block`, laid out (the committed `rp2040` fixture).
pub fn rp2040_laid(block: &str) -> Laid {
    laid_in(&project("rp2040"), block)
}

/// [`rp2040_laid`] with the component designated `refdes` deleted, in a
/// folder of its own.
pub fn rp2040_laid_without(block: &str, refdes: &str) -> Laid {
    let dir = project("rp2040");
    let comps = dir.join("blocks").join(block).join("components");
    for e in fs::read_dir(&comps).unwrap().flatten() {
        let v: Value = serde_json::from_slice(&fs::read(e.path()).unwrap()).unwrap();
        if v["refdes"] == refdes {
            fs::remove_file(e.path()).unwrap();
        }
    }
    laid_in(&dir, block)
}

/// `n` project rules at `dir/rules`, a quarter each naming, electrical,
/// placement and text (`m0`, `m1`, … in that order, round and round),
/// their patterns and sizes drawn from a fixed seed (ryueda 18.D's bars
/// and determinism): what an organisation's mixed style judges.
pub fn write_mixed(dir: &Path, n: usize) {
    let mut seed: u64 = 0x18d0_5eed;
    let mut next = |m: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % m
    };
    const LETTERS: [&str; 8] = ["Q", "G", "S", "U", "R", "I", "C", "V"];
    const SIDES: [&str; 4] = ["left", "right", "above", "below"];
    for i in 0..n {
        let k = next(4) as usize;
        let (what, select, require) = match i % 4 {
            0 => match k {
                0 => (
                    "Active-low nets in the standard's form",
                    json!({"kind": "net"}),
                    json!({"naming": "active_low"}),
                ),
                1 => (
                    "Nets named in capitals",
                    json!({"all": [{"kind": "net"}, {"name": format!("{}*", LETTERS[next(8) as usize])}]}),
                    json!({"name": "/^[A-Z0-9_]+$/"}),
                ),
                _ => (
                    "Nets named",
                    json!({"all": [{"kind": "net"}, {"name": format!("*{}*", LETTERS[next(8) as usize])}]}),
                    json!({"name": "*"}),
                ),
            },
            1 => match k {
                0 | 1 => (
                    "Power pins decoupled",
                    json!({"all": [{"kind": "pin"}, {"pin_name": format!("{}*", ["IOVDD", "DVDD", "VREG", "USB_VDD"][k + next(2) as usize])}]}),
                    json!({"part_on_net": {"category": "capacitor", "to": "ground",
                        "min": format!("{}nF", [10, 47, 100, 220][next(4) as usize])}}),
                ),
                2 => (
                    "RUN pulled up",
                    json!({"all": [{"kind": "pin"}, {"pin_name": "RUN"}]}),
                    json!({"pulled_to": {"rail": "3V3"}}),
                ),
                _ => (
                    "Capacitors within range",
                    json!({"all": [{"kind": "component"}, {"category": "capacitor"}]}),
                    json!({"value": {"param": "value", "max": format!("{}uF", 1 + next(22))}}),
                ),
            },
            2 => match k {
                0 | 1 => (
                    "Decoupling beside its IC",
                    json!({"all": [{"kind": "component"}, {"idiom": "decoupling"}]}),
                    json!({"position": {"of": {"name": "U3"}, "side": SIDES[next(4) as usize]}}),
                ),
                _ => (
                    "Parts upright",
                    json!({"all": [{"kind": "component"}, {"name": format!("{}*", ["R", "C", "U", "J"][next(4) as usize])}]}),
                    json!({"orient": {"rotation": ([0, 90, 180, 270][next(4) as usize])}}),
                ),
            },
            _ => match k {
                0 | 1 => (
                    "Values in RKM",
                    json!({"all": [{"kind": "component"}, {"category": (["capacitor", "resistor"][next(2) as usize])}]}),
                    json!({"value_format": "rkm"}),
                ),
                _ => (
                    "Text large enough",
                    json!({"kind": "component"}),
                    json!({"text_size": {"min": format!("{}mm", 1 + next(5))}}),
                ),
            },
        };
        write(
            dir,
            &format!("rules/m{i}.json"),
            &rule(
                &format!("m{i}"),
                json!({"what": what, "select": select, "require": require}),
            ),
        );
    }
}
