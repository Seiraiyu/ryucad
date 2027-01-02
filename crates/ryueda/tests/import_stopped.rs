//! An import stopped while it writes (#2933): killed at any moment, each
//! file is whole, its record is there only with all it speaks of, and
//! importing again finishes it with nothing left over, unless the kill
//! came in the last moments, its design or a board already in place.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// The committed KiCad project with 600 lines of silk more, so its import
/// writes files enough to be put down together.
fn source(dir: &Path) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad/project");
    for f in std::fs::read_dir(from).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
    }
    let board = dir.join("ryu_demo.kicad_pcb");
    let text = std::fs::read_to_string(&board).unwrap();
    let lines: String = (0..600)
        .map(|i| {
            let (x, y) = (105 + i % 50, 101 + i / 50);
            format!(
                "\t(gr_line (start {x} {y}.1) (end {x}.5 {y}.1) (stroke (width 0.1) (type default)) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-{i:012}\"))\n"
            )
        })
        .collect();
    let end = text.trim_end().strip_suffix(')').unwrap();
    std::fs::write(&board, format!("{end}{lines})\n")).unwrap();
    dir.join("ryu_demo.kicad_pro")
}

fn ryueda(dir: &Path, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_ryueda"))
        .current_dir(dir)
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "stopped")
        .args(args)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Every file under `dir`, by path.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else {
                let bytes = std::fs::read(&p).unwrap();
                out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), bytes);
            }
        }
    }
    out
}

fn is_temporary(p: &Path) -> bool {
    ryueda::source::is_temporary(&p.file_name().unwrap().to_string_lossy())
}

/// Whether anything of the import is on disk yet.
fn begun(root: &Path) -> bool {
    std::fs::read_dir(root.join("boards")).is_ok_and(|mut d| d.next().is_some())
}

#[test]
fn an_import_killed_as_it_writes_never_looks_whole_and_runs_again() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("kicad");
    std::fs::create_dir(&src).unwrap();
    let pro = source(&src).to_string_lossy().into_owned();
    // One empty project, so its ID is every round's.
    let root = dir.path().join("empty");
    std::fs::create_dir(&root).unwrap();
    assert!(ryueda(&root, &["init"]).wait().unwrap().success());
    let empty = files(&root);
    let project = |name: &str| {
        let root = dir.path().join(name);
        for (p, bytes) in &empty {
            let at = root.join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        root
    };
    let import = ["import", "design", &pro];
    let root = project("whole");
    assert!(ryueda(&root, &import).wait().unwrap().success());
    let whole = files(&root);
    assert!(whole.len() > 600, "{}", whole.len());
    let record = Path::new("imports/ryu_demo.json");
    assert!(whole.contains_key(record));
    assert!(!whole.keys().any(|p| is_temporary(p)));

    // Killed as its first files come, then a little later each time.
    let mut stopped = 0;
    for (round, wait) in [0, 0, 0, 3, 6, 10, 20, 40].into_iter().enumerate() {
        let root = project(&format!("p{round}"));
        let mut child = ryueda(&root, &import);
        while !begun(&root) && child.try_wait().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(wait));
        let _ = child.kill();
        child.wait().unwrap();
        let left = files(&root);
        let left: BTreeMap<_, _> = (left.into_iter())
            .filter(|(p, _)| !is_temporary(p))
            .collect();
        for (p, bytes) in &left {
            let of = [whole.get(p), empty.get(p)];
            assert!(of.contains(&Some(bytes)), "round {round}: {p:?} is torn");
        }
        if left.contains_key(record) {
            // All it speaks of but the few files written beside it.
            let missing: Vec<_> = whole.keys().filter(|p| !left.contains_key(*p)).collect();
            let root_file = |p: &Path| p.components().count() == 1 || p.starts_with("imports");
            assert!(missing.iter().all(|p| root_file(p)), "{missing:?}");
        }
        if left.len() < whole.len() {
            stopped += 1;
            let again = ryueda(&root, &import).wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&again.stdout);
            // Stopped in the last moments, its design or boards are there:
            // refused, as any import whose IDs are taken.
            let taken = |p: &PathBuf| {
                !empty.contains_key(p)
                    && (["designs", "presets", "imports"].iter()).any(|d| p.starts_with(d))
                    || p.ends_with("board.json")
                    || p.ends_with("block.json")
            };
            if left.keys().any(taken) {
                let codes = ["import_id_taken", "import_exists"];
                let refused = codes.iter().any(|c| said.contains(c));
                assert!(again.status.success() || refused, "round {round}: {said}");
                continue;
            }
            assert!(again.status.success(), "round {round}: {said}");
            let now = files(&root);
            let paths: BTreeSet<&PathBuf> = now.keys().chain(whole.keys()).collect();
            // The record leaves out the library items it found there and
            // reused.
            let other: Vec<_> = (paths.into_iter())
                .filter(|p| now.get(*p) != whole.get(*p) && p.as_path() != record)
                .collect();
            assert!(other.is_empty(), "round {round}: {other:?}");
        }
    }
    assert!(stopped > 0, "no import was stopped as it wrote");
}
