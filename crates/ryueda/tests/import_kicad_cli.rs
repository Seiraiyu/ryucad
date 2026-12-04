//! KiCad's own reading of the design-import fixture (design 1145): the
//! nets `kicad-cli` (in the devcontainer only, at the pinned version)
//! exports for `tests/data/kicad/project` are the nets ryueda imports and
//! the fixture's `ryu_demo.nets` says it is drawn to have. This holds the
//! import's reading of KiCad (where pins land, what joins, the hierarchy)
//! to KiCad's. Skipped without `kicad-cli` unless
//! `RYUEDA_REQUIRE_KICAD_CLI=1`:
//!
//! RYUEDA_REQUIRE_KICAD_CLI=1 cargo test -p ryueda --release --test import_kicad_cli -- --ignored --nocapture

use std::path::Path;
use std::process::Command;

fn kicad_cli() -> Option<Command> {
    let ok = Command::new("kicad-cli")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        assert!(
            std::env::var("RYUEDA_REQUIRE_KICAD_CLI").as_deref() != Ok("1"),
            "kicad-cli isn't installed (RYUEDA_REQUIRE_KICAD_CLI=1)"
        );
        return None;
    }
    Some(Command::new("kicad-cli"))
}

/// The nets of two pins or more in a KiCad s-expression netlist, each
/// `REF.PIN …` sorted.
fn nets(text: &str) -> Vec<String> {
    let top = ryueda::kicad::sexpr::parse(text).unwrap();
    let mut out = Vec::new();
    for n in top.child("nets").unwrap().children("net") {
        let mut pins: Vec<String> = n
            .children("node")
            .map(|node| {
                let get = |k: &str| node.child(k).unwrap().arg(0, k).unwrap().to_owned();
                format!("{}.{}", get("ref"), get("pin"))
            })
            .filter(|p| !p.starts_with('#'))
            .collect();
        pins.sort();
        if pins.len() >= 2 {
            out.push(pins.join(" "));
        }
    }
    out.sort();
    out
}

#[test]
#[ignore = "needs kicad-cli: the devcontainer's"]
fn kicad_reads_the_fixture_as_ryueda_does() {
    let Some(mut cli) = kicad_cli() else {
        eprintln!("kicad-cli isn't installed: skipped");
        return;
    };
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad/project");
    let dir = tempfile::tempdir().unwrap();
    for e in std::fs::read_dir(&data).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), dir.path().join(e.file_name())).unwrap();
    }
    let out = dir.path().join("k.net");
    let status = cli
        .env("HOME", dir.path())
        .args(["sch", "export", "netlist", "--format", "kicadsexpr", "-o"])
        .arg(&out)
        .arg(dir.path().join("ryu_demo.kicad_sch"))
        .status()
        .unwrap();
    assert!(status.success());
    let kicad = nets(&std::fs::read_to_string(&out).unwrap());
    let want: Vec<String> = include_str!("data/kicad/project/ryu_demo.nets")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(kicad, want, "KiCad's nets against the fixture's");
}

/// Each pad's (designator, number), place and net in a KiCad IPC-D-356
/// netlist: its `317`/`327` records, X and Y in nanometres (y up, as
/// IPC-D-356 has it), the net as columns 4 to 17 give it (`N/C` for
/// none; KiCad shortens long names to aliases, so only the grouping is
/// comparable). KiCad writes `UNITS CUST 0`: tenths of a mil, 2,540 nm
/// each.
fn d356_pads(text: &str) -> std::collections::BTreeMap<String, ((i64, i64), String)> {
    let mut out = std::collections::BTreeMap::new();
    for l in text.lines() {
        if !(l.starts_with("317") || l.starts_with("327")) || l.len() < 60 {
            continue;
        }
        let net = l.get(3..17).unwrap_or("").trim().to_owned();
        let reference = l.get(20..26).unwrap_or("").trim().to_owned();
        let pin = l.get(27..31).unwrap_or("").trim().to_owned();
        let coord = |axis: char| -> Option<i64> {
            let i = l[40..].find(axis)? + 41;
            let digits: String = l[i..]
                .chars()
                .take_while(|c| *c == '+' || *c == '-' || c.is_ascii_digit())
                .collect();
            digits.parse().ok()
        };
        if let (Some(x), Some(y)) = (coord('X'), coord('Y')) {
            out.insert(format!("{reference}.{pin}"), ((x * 2_540, y * 2_540), net));
        }
    }
    out
}

#[test]
#[ignore = "needs kicad-cli: the devcontainer's"]
fn kicad_puts_the_fixtures_pads_where_ryueda_does() {
    let Some(mut cli) = kicad_cli() else {
        eprintln!("kicad-cli isn't installed: skipped");
        return;
    };
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad/project");
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    for e in std::fs::read_dir(&data).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), src.join(e.file_name())).unwrap();
    }
    let out = dir.path().join("b.d356");
    let status = cli
        .env("HOME", dir.path())
        .args(["pcb", "export", "ipcd356", "-o"])
        .arg(&out)
        .arg(src.join("ryu_demo.kicad_pcb"))
        .status()
        .unwrap();
    assert!(status.success());
    let kicad = d356_pads(&std::fs::read_to_string(&out).unwrap());
    // The project imported, through the CLI.
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    let run = |args: &[&str]| -> serde_json::Value {
        let o = assert_cmd::Command::cargo_bin("ryueda")
            .unwrap()
            .current_dir(&root)
            .env("RYUEDA_NO_DAEMON", "1")
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice(&o.stdout).unwrap()
    };
    run(&["init"]);
    let a = run(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let board = a["result"]["boards"][0].as_str().unwrap().to_owned();
    let show = run(&["board", "show", &board, "--pads"]);
    let mut checked = 0;
    // Each KiCad net's pads, and the ryueda net each lands on.
    let mut groups: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        Default::default();
    let mut nets: Vec<(String, String, Option<String>)> = Vec::new();
    for pd in show["result"]["pads"].as_array().unwrap() {
        let r = pd["reference"].as_str().unwrap();
        let r = r.split_once(':').map_or(r, |(_, x)| x).replace('/', ".");
        let Some(((x, y), knet)) = kicad.get(&r).cloned() else {
            continue;
        };
        let (ox, oy) = (pd["at"][0].as_i64().unwrap(), pd["at"][1].as_i64().unwrap());
        // Within the file's resolution: a tenth of a mil.
        assert!(
            (ox - x).abs() <= 2_540 && (oy - y).abs() <= 2_540,
            "{r}: ryueda ({ox}, {oy}) nm, KiCad ({x}, {y}) nm"
        );
        checked += 1;
        let ours = pd["net"].as_str().map(str::to_owned);
        groups.entry(knet.clone()).or_default().insert(r.clone());
        nets.push((r, knet, ours));
    }
    assert_eq!(checked, 30, "pads compared");
    // The pads group into nets as KiCad groups them: every pad of a KiCad
    // net on one ryueda net, a different one for each KiCad net, and a
    // pad KiCad calls N/C on none.
    let mut ours_of: std::collections::BTreeMap<&str, Option<&str>> = Default::default();
    let mut kicad_of: std::collections::BTreeMap<&str, &str> = Default::default();
    for (r, knet, ours) in &nets {
        if knet == "N/C" {
            assert_eq!(ours.as_deref(), None, "{r}: KiCad's N/C on a ryueda net");
            continue;
        }
        let ours = ours.as_deref();
        assert!(
            ours.is_some(),
            "{r}: on KiCad's net {knet} but on no ryueda net"
        );
        if let Some(prev) = ours_of.insert(knet, ours) {
            assert_eq!(prev, ours, "{r}: KiCad's net {knet} splits in ryueda");
        }
        if let Some(prev) = kicad_of.insert(ours.unwrap(), knet) {
            assert_eq!(
                prev, knet,
                "{r}: ryueda's net {ours:?} joins KiCad's {prev} and {knet}"
            );
        }
    }
    assert!(groups.len() > 5, "KiCad's nets read: {groups:?}");
}
