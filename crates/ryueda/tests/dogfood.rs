//! The dogfood board (ryueda 16.K, #1577): the 37 faults a script outside
//! ryueda once found on a board `board drc` called clean. DRC now finds 28 of
//! them and lint the other nine, vias near a pad (`pcb_via_near_pad`). And the
//! board mended by command.

#[path = "support/dogfood.rs"]
mod dogfood;
#[path = "support/dogfood_board.rs"]
mod dogfood_board;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

/// `ryueda args` in `dir`, on `threads` threads, through the project's
/// daemon or without one: its envelope.
fn envelope(dir: &Path, args: &[String], threads: usize, daemon: bool) -> Value {
    let mut cmd = Command::cargo_bin("ryueda").unwrap();
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(dir)
        .env("RAYON_NUM_THREADS", threads.to_string())
        .env("RYUEDA_ID_SEED", "dogfood")
        .env("RYUEDA_CONFIG_DIR", dir.join("../config"))
        .env("RYUEDA_CACHE_DIR", dir.join("../cache"))
        .env(ryueda_parts::kicad::INSTALLS_VAR, "");
    if !daemon {
        cmd.env("RYUEDA_NO_DAEMON", "1");
    }
    let out = cmd.args(args).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{args:?}: {out:?}"))
}

/// `ryueda args` through the daemon, which must succeed: its result.
fn ok(dir: &Path, args: &[&str]) -> Value {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let v = envelope(dir, &args, 8, true);
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// A project's folder, its daemon stopped when it goes.
struct Project(tempfile::TempDir);

impl Project {
    fn dir(&self) -> std::path::PathBuf {
        self.0.path().join("board")
    }

    /// A copy, its daemon its own.
    fn copied(&self) -> Project {
        let top = tempfile::tempdir().unwrap();
        copy(&self.dir(), &top.path().join("board"));
        Project(top)
    }

    fn stop(&self) {
        envelope(&self.dir(), &args("daemon stop"), 1, true);
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.stop()));
    }
}

/// The board with its faults, made once and copied.
fn faulted() -> Project {
    static MADE: OnceLock<Project> = OnceLock::new();
    let made = MADE.get_or_init(|| {
        let made = Project(tempfile::tempdir().unwrap());
        let dir = made.dir();
        std::fs::create_dir_all(&dir).unwrap();
        ok(&dir, &["init", "--no-agents-md"]);
        dogfood::made(&dir, |args| ok(&dir, args));
        // A static is never dropped.
        made.stop();
        made
    });
    made.copied()
}

/// The board mended by command, made once and copied. No command is
/// forced, and each designator goes where DRC's own first fix puts it.
fn repaired() -> Project {
    static MADE: OnceLock<Project> = OnceLock::new();
    let made = MADE.get_or_init(|| {
        let made = faulted();
        let dir = made.dir();
        let all = dogfood_board::repairs();
        let turn = |c: &Vec<String>| c[1] == "place";
        let from = all.iter().position(turn).unwrap();
        let to = all.iter().rposition(turn).unwrap() + 1;
        let batch = |script: &[Vec<String>]| {
            dogfood::batch(&dir, script, &[], |args| ok(&dir, args));
        };
        batch(&all[..from]);
        let d = drc(&dir, 8, true);
        for c in &all[from..to] {
            let fixes: Vec<&Value> = (d["findings"].as_array().unwrap().iter())
                .filter(|f| f["refs"][0] == json!(format!("lights:{}", c[3])))
                .filter_map(|f| f["details"]["fixes"][0].get("command"))
                .collect();
            let ours = json!(format!("ryueda {}", c.join(" ")));
            assert!(fixes.contains(&&ours), "{ours}: {fixes:?}");
        }
        batch(&all[from..]);
        made.stop();
        made
    });
    made.copied()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let (from, name) = (e.as_ref().unwrap().path(), e.unwrap().file_name());
        if from.is_dir() {
            copy(&from, &to.join(name));
        } else {
            std::fs::copy(from, to.join(name)).unwrap();
        }
    }
}

fn args(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_owned).collect()
}

/// `board drc`'s report, whether it holds errors or not.
fn drc(dir: &Path, threads: usize, daemon: bool) -> Value {
    let v = envelope(dir, &args("board drc lights"), threads, daemon);
    match v["ok"] == true {
        true => v["result"].clone(),
        false => v["error"]["details"]["report"].clone(),
    }
}

/// The findings as `code: what`, sorted.
fn said(report: &Value) -> Vec<String> {
    let mut out: Vec<String> = (report["findings"].as_array().unwrap().iter())
        .map(|f| {
            let refs: Vec<&str> = (f["refs"].as_array().unwrap().iter())
                .map(|r| r.as_str().unwrap().rsplit(':').next().unwrap())
                .collect();
            format!("{}: {}", f["code"].as_str().unwrap(), refs.join(" "))
        })
        .collect();
    out.sort();
    out
}

/// The rest of the 37, lint's: vias 0.1 mm from a surface pad of their net,
/// under the 0.25 mm of `pcb_via_near_pad.gap_min` (#1564). DRC holds them to
/// the preset's mask bridge, 0.1 mm, all JLC publishes for tented vias, and
/// says none.
const LINT: [&str; 9] = [
    "pcb_via_near_pad: C5/1 via/v_c5",
    "pcb_via_near_pad: C5/2 via/g_c5",
    "pcb_via_near_pad: R1/1 via/g_r1",
    "pcb_via_near_pad: U1/15 via/g_u1",
    "pcb_via_near_pad: U2/1 via/g_u2_1",
    "pcb_via_near_pad: U2/14 via/v_u2_14",
    "pcb_via_near_pad: U2/4 via/g_u2_4",
    "pcb_via_near_pad: U2/7 via/g_u2_7",
    "pcb_via_near_pad: U3/1 via/g_u3",
];

/// The faults of #1577's kinds DRC finds, and the finding that says each.
/// The issues give the total, with [`LINT`]'s, and the kinds,
/// not a list: these are this board's.
const FAULTS: [&str; 28] = [
    // Vias touching a surface pad (#1564).
    "drc_via_in_pad: C1/1 via/v_c1",
    "drc_via_in_pad: C1/2 via/g_c1",
    "drc_via_in_pad: C2/2 via/g_c2",
    "drc_via_in_pad: C3/1 via/g_c3",
    "drc_via_in_pad: C3/2 via/v_c3",
    "drc_via_in_pad: C6/1 via/v_c6",
    "drc_via_in_pad: C6/2 via/g_c6",
    "drc_via_in_pad: C7/1 via/g_c7",
    // Designators on pads and vias, and upside down (#1175).
    "silk_over_pad: C3 C3/1",
    "silk_over_pad: R1 R1/1",
    "silk_over_via: R2 via/v_led15b",
    "silk_over_via: R3 via/v_led25b",
    "designator_unreadable: C6",
    "designator_unreadable: C7",
    "designator_unreadable: U1",
    // NRST between the LDO's pins (#1566).
    "drc_under_part: U3 track/nrstc",
    // LED1_5V over the 5 V and 3.3 V planes' split (#1570).
    "drc_reference_split: track/led15b",
    // A 45° stub from a pad's corner (#1569).
    "smd_entry: R2/2 track/out1",
    // What ten deleted vias left (#1568).
    "copper_antenna: track/a1#end",
    "copper_antenna: track/a2#end",
    "copper_antenna: track/a3#end",
    "copper_antenna: track/a4#end",
    "copper_antenna: track/a5#end",
    "copper_antenna: track/a6#end",
    "copper_antenna: track/a7#end",
    "copper_antenna: track/a8#end",
    "copper_antenna: track/a9#end",
    "copper_antenna: track/a10#end",
];

/// Two more the first script had no word for (#2753): designators on their
/// own footprints' pin 1 bars, where the footprints put them. DRC and lint
/// don't say them, so [`FAULTS`] and [`LINT`] don't hold them.
const MARKS: [&str; 2] = ["text-mark: J2", "text-mark: U3"];

/// `board drc` gives 28 of the 37 faults and nothing else, and lint's
/// `pcb_via_near_pad` the other nine, each the same bytes on one thread and
/// eight, in the process and through a daemon. Its distance is lint's
/// setting, and what DRC is asked to say lint doesn't say again.
#[test]
fn drc_finds_28_of_the_dogfood_boards_37_faults_and_lint_the_other_9() {
    let board = faulted();
    let dir = board.dir();
    let one = drc(&dir, 1, false);
    let mut want: Vec<&str> = FAULTS.to_vec();
    want.sort();
    assert_eq!(said(&one), want, "{one}");
    assert_eq!(drc(&dir, 8, false), one, "eight threads");
    assert_eq!(drc(&dir, 8, true), one, "a daemon");
    let lint = |threads: usize, daemon: bool| {
        let line = "board lint lights --code pcb_via_near_pad";
        envelope(&dir, &args(line), threads, daemon)["result"].clone()
    };
    let near = lint(1, false);
    assert_eq!(said(&near), LINT, "{near}");
    assert_eq!(lint(8, false), near, "eight threads");
    assert_eq!(lint(8, true), near, "a daemon");
    let set = |line: &str| {
        ok(&dir, &line.split(' ').collect::<Vec<_>>());
    };
    set("board lint configure lights --param pcb_via_near_pad.gap_min=0.1mm");
    assert_eq!(said(&lint(8, true)), Vec::<String>::new());
    set("board lint configure lights --param pcb_via_near_pad.gap_min=default");
    set("board rules set lights same_net.smd_pad/via=0.25mm");
    assert_eq!(drc(&dir, 8, true)["findings"].as_array().unwrap().len(), 37);
    assert_eq!(said(&lint(8, true)), Vec::<String>::new());
}

/// Mended by command, none forced: no finding, no waiver, and lint's score
/// at least 80 (design 1360, question 1895).
#[test]
fn the_dogfood_board_repaired_is_clean() {
    let board = repaired();
    let d = drc(&board.dir(), 8, false);
    assert_eq!(said(&d), Vec::<String>::new());
    assert_eq!(d.get("waived"), None, "{d}");
    let v = envelope(&board.dir(), &args("board lint lights"), 8, false);
    let score = v["result"]["score"]["value"].as_i64().unwrap();
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for f in v["result"]["findings"].as_array().unwrap() {
        *by.entry(f["code"].as_str().unwrap()).or_default() += 1;
    }
    assert!(score >= 80, "{score}: {by:?}");
}

/// What `scripts/board-round/outside-check.py` says of `board scene`'s
/// shapes, as [`FAULTS`] is written.
fn outside(python: &str, dir: &Path) -> Vec<String> {
    let scene = envelope(dir, &args("board scene lights"), 8, false);
    let at = dir.join("../scene.json");
    // Its findings are left out, so nothing can be read from them.
    let mut shapes = scene["result"].clone();
    shapes["findings"] = json!([]);
    std::fs::write(&at, shapes.to_string()).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/board-round/outside-check.py");
    let out = std::process::Command::new(python)
        .arg("-I")
        .args([&script, &at])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        out.status.code(),
        Some(i32::from(!text.is_empty())),
        "{text}"
    );
    let mut said: Vec<String> = (text.lines())
        .map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            match w[0] {
                // Told from a near one by its finding alone.
                "via-pad" => format!("drc_via: {} {}", w[2], w[1]),
                "text-pad" => format!("silk_over_pad: {} {}", w[1], w[2]),
                "text-via" => format!("silk_over_via: {} {}", w[1], w[2]),
                "text-mark" => format!("text-mark: {}", w[1]),
                "text-angle" => format!("designator_unreadable: {}", w[1]),
                "between-pins" => format!("drc_under_part: {} {}", w[2], w[1]),
                "over-split" => format!("drc_reference_split: {}", w[1]),
                "open-end" => format!("copper_antenna: {}#end", w[1]),
                "corner-entry" => format!("smd_entry: {} {}", w[2], w[1]),
                _ => panic!("{l}"),
            }
        })
        .collect();
    said.sort();
    said
}

/// The outside check finds the 37 from the copper and silk alone, DRC's 28
/// and lint's nine, and [`MARKS`]. The mended board holds only those, and
/// nothing once their designators stand clear. Skipped without a Python to
/// run it.
#[test]
fn the_outside_check_agrees() {
    let Some(python) = ["python3", "python"].into_iter().find(|p| {
        (std::process::Command::new(p).arg("--version").output()).is_ok_and(|o| o.status.success())
    }) else {
        eprintln!("skipped: no python3");
        return;
    };
    let mut want: Vec<String> = (FAULTS.iter().chain(&LINT))
        .map(|f| {
            f.replace("drc_via_in_pad", "drc_via")
                .replace("pcb_via_near_pad", "drc_via")
        })
        .chain(MARKS.map(str::to_owned))
        .collect();
    want.sort();
    assert_eq!(outside(python, &faulted().dir()), want);
    let mended = repaired();
    let dir = mended.dir();
    assert_eq!(outside(python, &dir), MARKS);
    ok(
        &dir,
        &args("board place lights J2 --ref-at 0,6")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(outside(python, &dir), ["text-mark: U3"]);
    ok(
        &dir,
        &args("board place lights U3 --ref-at 0,2.5")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(outside(python, &dir), Vec::<String>::new());
}

/// `board fanout` keeps its vias lint's `pcb_via_near_pad.gap_min` from every
/// surface pad of their net where there is room (#1564), and takes DRC's own
/// figure where there isn't, here for want of stub, naming each such pad
/// under `nearer`. No pad is left either way.
#[test]
fn a_fanouts_vias_keep_room_from_their_nets_pads() {
    let made = Project(tempfile::tempdir().unwrap());
    let dir = made.dir();
    std::fs::create_dir_all(&dir).unwrap();
    ok(&dir, &["init", "--no-agents-md"]);
    dogfood::footprint_files(&dir);
    dogfood::batch(&dir, &dogfood::script(), &[], |args| ok(&dir, args));
    dogfood::batch(
        &dir,
        &dogfood_board::placed(),
        &["--allow-errors"],
        |args| ok(&dir, args),
    );
    // The vias nearer than `gap` to a pad of their net.
    let near = |gap: &str| {
        let v = ok(&dir, &["--dry-run", "board", "rules", "set", "lights", gap]);
        let added = v["checks"]["boards"][0]["drc"]["added"].as_array().unwrap();
        (added.iter())
            .filter(|f| f["code"] == "drc_same_net_spacing")
            .map(|f| f["refs"].to_string())
            .collect::<Vec<_>>()
    };
    let fan = |parts: &[&str]| {
        let nets = ["--net", "rail:gnd", "--net", "rail:v5v"];
        let v = ok(
            &dir,
            &[&["board", "fanout", "lights"][..], parts, &nets].concat(),
        );
        assert_eq!(v["left"], json!([]), "{v}");
        // None goes under a part, at its room's cost or not.
        let added = v["drc"]["added"].as_array().unwrap();
        assert!(added.iter().all(|f| f["code"] != "drc_under_part"), "{v}");
        v
    };
    let nearer = |v: &Value| -> Vec<String> {
        (v["nearer"].as_array().into_iter().flatten())
            .map(|x| x["pad"].as_str().unwrap().to_owned())
            .collect()
    };
    let v = fan(&[]);
    assert_eq!(nearer(&v), ["J1/5"], "{v}");
    let j1 = &v["nearer"][0];
    assert_eq!(j1["near"], "J1/5", "{v}");
    assert_eq!(
        (&j1["room_nm"], &j1["drc_nm"], &j1["source"]),
        (
            &json!(250_000),
            &json!(100_000),
            &json!("pcb_via_near_pad.gap_min (default)")
        ),
        "{v}"
    );
    // J1's keepout of vias and its holes, 0.45 mm from any via, leave J1/5
    // no such site within its 2 mm of stub.
    let short = near("same_net.smd_pad/via=0.25mm");
    assert_eq!(short.len(), 1, "{short:?}");
    assert!(short[0].contains("lights:J1/5"), "{short:?}");
    ok(&dir, &["undo"]);
    ok(
        &dir,
        &["board", "rules", "set", "lights", "fanout.stub_max=0.9mm"],
    );
    // The passives, whose vias 0.25 mm off stand 0.95 mm out or more.
    let passives = ["C1", "C2", "C3", "C4", "C5", "C6", "C7", "R1"];
    let v = fan(&passives);
    let pads = v["fanned"].as_array().unwrap().len();
    assert_eq!(nearer(&v).len(), pads, "{v}");
    assert_eq!(near("same_net.smd_pad/via=0.25mm").len(), pads);
    assert_eq!(near("same_net.smd_pad/via=0.1mm"), Vec::<String>::new());
    // The figure is lint's: changed there, or the rule off, fanout follows.
    ok(&dir, &["undo"]);
    for set in [
        &["--param", "pcb_via_near_pad.gap_min=0.1mm"][..],
        &["--severity", "pcb_via_near_pad=off"],
    ] {
        let lint = ["board", "lint", "configure", "lights"];
        ok(&dir, &[&lint[..], set].concat());
        let v = fan(&passives);
        assert_eq!(nearer(&v), Vec::<String>::new(), "{v}");
        ok(&dir, &["undo"]);
        ok(&dir, &["undo"]);
    }
}

/// The dogfood round's project (`scripts/board-round/brief-dogfood.md`):
/// the design with no board, written into `RYUEDA_ROUND_OUT/dogfood`. Run
/// by hand: `RYUEDA_ROUND_OUT=<dir> cargo test -p ryueda --test dogfood --
/// --ignored round_project`.
#[test]
#[ignore]
fn round_project() {
    let out = std::env::var("RYUEDA_ROUND_OUT").expect("RYUEDA_ROUND_OUT names the folder");
    let made = Project(tempfile::tempdir().unwrap());
    let dir = made.dir();
    std::fs::create_dir_all(&dir).unwrap();
    ok(&dir, &["init"]);
    dogfood::footprint_files(&dir);
    dogfood::batch(&dir, &dogfood::script(), &[], |args| ok(&dir, args));
    made.stop();
    let to = Path::new(&out).join("dogfood");
    assert!(!to.exists(), "{} exists", to.display());
    copy(&dir, &to);
}
