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
