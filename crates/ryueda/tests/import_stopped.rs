//! An import stopped while it writes (#2933): killed at any moment, each
//! file is whole, its record is there only with all it speaks of, and
//! importing again finishes it with nothing left over (#2954), unless a
//! file it wrote was edited since.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// The committed KiCad project with `lines` of silk more (600 and its
/// import writes files enough to be put down together), and a via in R1's
/// pad, which the import waives in the board's rules.
fn source(dir: &Path, lines: usize) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad/project");
    for f in std::fs::read_dir(from).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
    }
    let board = dir.join("ryu_demo.kicad_pcb");
    let text = std::fs::read_to_string(&board).unwrap();
    let lines: String = (0..lines)
        .map(|i| {
            let (x, y) = (105 + i % 50, 101 + i / 50);
            format!(
                "\t(gr_line (start {x} {y}.1) (end {x}.5 {y}.1) (stroke (width 0.1) (type default)) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-{i:012}\"))\n"
            )
        })
        .collect();
    let end = text.trim_end().strip_suffix(')').unwrap();
    let via = "\t(via (at 125.25 118) (size 0.45) (drill 0.2) (layers \"F.Cu\" \"B.Cu\") (net 1) (uuid \"00000000-0000-4000-9000-000000000000\"))\n";
    std::fs::write(&board, format!("{end}{via}{lines})\n")).unwrap();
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

/// The project an import stopped after `keep`'s files leaves, by their
/// paths, over `empty`'s.
fn stopped_with(
    root: &Path,
    empty: &BTreeMap<PathBuf, Vec<u8>>,
    whole: &BTreeMap<PathBuf, Vec<u8>>,
    keep: impl Fn(&Path) -> bool,
) -> usize {
    let mut kept = 0;
    for (p, bytes) in empty.iter().chain(whole) {
        if empty.contains_key(p) && empty[p] != *bytes || !empty.contains_key(p) && !keep(p) {
            continue;
        }
        kept += usize::from(!empty.contains_key(p));
        let at = root.join(p);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
    kept
}

/// #2954: stopped with its blocks, its design or all but its record there,
/// no command finished an import or cleared it.
#[test]
fn a_stopped_import_is_picked_up_and_an_edited_file_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("kicad");
    std::fs::create_dir(&src).unwrap();
    let pro = source(&src, 20).to_string_lossy().into_owned();
    let root = dir.path().join("whole");
    std::fs::create_dir(&root).unwrap();
    assert!(ryueda(&root, &["init"]).wait().unwrap().success());
    let empty = files(&root);
    let import = |root: &Path, more: &[&str]| -> (bool, serde_json::Value) {
        let args = [&["import", "design", pro.as_str()], more].concat();
        let out = ryueda(root, &args).wait_with_output().unwrap();
        let mut said: serde_json::Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)));
        if out.status.success() {
            said = said["result"].take();
        }
        (out.status.success(), said)
    };
    let (ok, said) = import(&root, &[]);
    assert!(ok, "{said}");
    assert!(said.get("resumed").is_none(), "{said}");
    let whole = files(&root);
    let record = Path::new("imports/ryu_demo.json");
    let recorded = |f: &BTreeMap<PathBuf, Vec<u8>>| -> serde_json::Value {
        serde_json::from_slice(&f[record]).unwrap()
    };
    let in_library = |p: &Path| p.starts_with("library");

    // The step it was stopped after: some of its blocks' files, its first
    // step's, its second's, and its library left out.
    type Keep<'a> = (&'a str, Box<dyn Fn(&Path) -> bool + 'a>);
    let half: BTreeSet<&PathBuf> = whole.keys().step_by(2).collect();
    let last = |p: &Path| p.starts_with("imports") || p.components().count() == 1;
    let lists = |p: &Path| p.starts_with("designs") || p.starts_with("presets");
    let stops: [Keep; 4] = [
        (
            "half",
            Box::new(|p| half.contains(&p.to_path_buf()) && !last(p)),
        ),
        ("content", Box::new(|p| !last(p) && !lists(p))),
        ("design", Box::new(|p| !last(p))),
        ("no-library", Box::new(|p| !last(p) && !in_library(p))),
    ];
    for (name, keep) in &stops {
        let root = dir.path().join(name);
        stopped_with(&root, &empty, &whole, keep);
        let before = files(&root);
        // Asked first: nothing is written.
        let (ok, said) = import(&root, &["--dry-run"]);
        assert!(ok, "{name}: {said}");
        assert_eq!(files(&root), before, "{name}");
        let (ok, said) = import(&root, &[]);
        assert!(ok, "{name}: {said}");
        // Library items there are reused, and said so beside.
        let there = (before.keys()).filter(|p| !empty.contains_key(*p) && !in_library(p));
        assert_eq!(said["resumed"]["already_there"], there.count(), "{name}");
        let now = files(&root);
        for p in now.keys().chain(whole.keys()) {
            if p != record {
                assert!(now.get(p) == whole.get(p), "{name}: {p:?}");
            }
        }
        // The record is the whole import's, but for the library items.
        let strip = |mut r: serde_json::Value| {
            let written = r["written"].as_object_mut().unwrap();
            written.retain(|p, _| !in_library(Path::new(p)));
            r
        };
        assert_eq!(strip(recorded(&now)), strip(recorded(&whole)), "{name}");
    }

    // Edited since the stop: refused, each such file named, and nothing
    // written, whether it is the design, a block's part or a drawing. The
    // last was written over before.
    let one = |folder: &str, inside: &str| -> PathBuf {
        let mut found = whole
            .keys()
            .filter(|p| p.starts_with(folder) && p.components().any(|c| c.as_os_str() == inside));
        found.next().expect("one").clone()
    };
    let design = (whole.keys())
        .find(|p| p.starts_with("designs"))
        .unwrap()
        .clone();
    let part = one("blocks", "components");
    let drawing = one("boards", "drawings");
    let block = (whole.keys())
        .find(|p| p.ends_with("block.json"))
        .unwrap()
        .clone();
    let rules = (whole.keys())
        .find(|p| p.ends_with("rules.json"))
        .unwrap()
        .clone();
    let waived = String::from_utf8(whole[&rules].clone()).unwrap();
    assert!(waived.contains("imported from"), "no waiver: {waived}");
    let cases: [(&str, Vec<&PathBuf>); 6] = [
        ("e-rules", vec![&rules]),
        ("e-design", vec![&design]),
        ("e-part", vec![&part]),
        ("e-drawing", vec![&drawing]),
        ("e-block", vec![&block]),
        ("e-two", vec![&drawing, &part]),
    ];
    for (name, edited) in &cases {
        let root = dir.path().join(name);
        stopped_with(&root, &empty, &whole, |p| !last(p));
        for p in edited {
            let text = std::fs::read_to_string(root.join(p)).unwrap();
            std::fs::write(root.join(p), format!("{text}\n")).unwrap();
        }
        let before = files(&root);
        let (ok, said) = import(&root, &[]);
        assert!(!ok, "{name}: {said}");
        assert_eq!(said["error"]["code"], "import_id_taken", "{name}: {said}");
        let mut want: Vec<String> = (edited.iter())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        want.sort();
        assert_eq!(
            said["error"]["details"]["files"],
            serde_json::json!(want),
            "{name}"
        );
        assert_eq!(files(&root), before, "{name}");
    }

    // A file of its board the source no longer has, or that somebody added:
    // it isn't the import's, and would stay on the board unsaid.
    let root = dir.path().join("e-more");
    stopped_with(&root, &empty, &whole, |p| !last(p));
    let more = drawing.with_file_name("m0re.json");
    std::fs::copy(root.join(&drawing), root.join(&more)).unwrap();
    let before = files(&root);
    let (ok, said) = import(&root, &[]);
    assert!(!ok, "{said}");
    let more = more.to_string_lossy().replace('\\', "/");
    assert_eq!(said["error"]["details"]["files"], serde_json::json!([more]));
    assert_eq!(files(&root), before);

    // A library item edited since: kept, and named alone, though what names
    // it would be written differently too.
    let root = dir.path().join("e-library");
    stopped_with(&root, &empty, &whole, |p| !last(p));
    let symbol = (whole.keys())
        .find(|p| p.starts_with("library/symbols"))
        .unwrap();
    let mut v: serde_json::Value = serde_json::from_slice(&whole[symbol]).unwrap();
    v["description"] = "edited".into();
    std::fs::write(root.join(symbol), v.to_string()).unwrap();
    let before = files(&root);
    let (ok, said) = import(&root, &[]);
    assert!(!ok, "{said}");
    let symbol = symbol.to_string_lossy().replace('\\', "/");
    let e = &said["error"];
    assert_eq!(e["code"], "import_id_taken", "{said}");
    assert_eq!(e["details"]["files"], serde_json::json!([symbol]), "{said}");
    assert_eq!(e["details"]["path"], symbol.as_str(), "{said}");
    assert_eq!(files(&root), before);
}

#[test]
fn an_import_killed_as_it_writes_never_looks_whole_and_runs_again() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("kicad");
    std::fs::create_dir(&src).unwrap();
    let pro = source(&src, 600).to_string_lossy().into_owned();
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
            // Only a record there already refuses it: what the record
            // speaks of is then all there.
            if left.contains_key(record) {
                assert!(said.contains("import_exists"), "round {round}: {said}");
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
