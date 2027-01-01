//! Bit-exact results on every platform and CPU level: `tests/golden/ryueda.txt`
//! holds hashes of the sensor breakout's netlist and ERC (entered by its
//! script through the CLI), of a generated design's, and of the library
//! our KiCad-format test files import to, each the same on one thread and
//! eight. After a deliberate change, regenerate with
//! `UPDATE_GOLDEN=1 cargo test -p ryueda --test determinism` and review
//! the diff like any other change.

#[path = "support/altium_gen.rs"]
mod altium_gen;
#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_board.rs"]
mod breakout_board;
#[path = "support/breakout_sim.rs"]
mod breakout_sim;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_bodies.rs"]
mod buck_bodies;
#[path = "support/buck_models.rs"]
mod buck_models;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/dogfood.rs"]
mod dogfood;
#[path = "support/dogfood_board.rs"]
mod dogfood_board;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/enclosure_board.rs"]
mod enclosure_board;
#[path = "support/ethernet.rs"]
mod ethernet;
#[path = "support/footprints.rs"]
mod footprints;
#[path = "support/frontend.rs"]
mod frontend;
#[path = "support/generated.rs"]
mod generated;
#[path = "support/notch_board.rs"]
mod notch_board;
#[path = "support/parts.rs"]
mod parts;
#[path = "support/projects.rs"]
mod projects;
#[path = "support/review_round.rs"]
mod review_round;
#[path = "support/rp2040.rs"]
mod rp2040;
#[path = "support/rp2040_board.rs"]
mod rp2040_board;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;
#[path = "support/rp2040_searched.rs"]
mod rp2040_searched;
#[path = "support/rules.rs"]
mod rules;
#[path = "support/sallen_key.rs"]
mod sallen_key;
#[path = "support/usb_si.rs"]
mod usb_si;

use assert_cmd::Command;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The golden file: a hash per name, compared or (with `UPDATE_GOLDEN=1`)
/// written.
struct Golden {
    path: &'static str,
    got: BTreeMap<String, String>,
}

impl Golden {
    fn new(path: &'static str) -> Golden {
        Golden {
            path,
            got: BTreeMap::new(),
        }
    }

    /// Hashes `v`'s canonical text under `name`.
    fn json(&mut self, name: &str, v: &Value) {
        let text = ryueda::canonical::to_string(v);
        self.got.insert(
            name.to_owned(),
            blake3::hash(text.as_bytes()).to_hex()[..32].to_owned(),
        );
    }

    fn finish(self) {
        let text: String = std::iter::once(
            "# ryueda's golden hashes: UPDATE_GOLDEN=1 cargo test -p ryueda --test determinism\n"
                .to_owned(),
        )
        .chain(self.got.iter().map(|(k, v)| format!("{k} {v}\n")))
        .collect();
        if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
            std::fs::write(self.path, text).unwrap();
            return;
        }
        let want = std::fs::read_to_string(self.path).unwrap_or_default();
        let want: BTreeMap<&str, &str> = want
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(' '))
            .collect();
        let differ: Vec<&String> = self
            .got
            .iter()
            .filter(|(k, v)| want.get(k.as_str()) != Some(&v.as_str()))
            .map(|(k, _)| k)
            .collect();
        assert!(
            differ.is_empty() && want.len() == self.got.len(),
            "golden hashes differ: {differ:?}; regenerate with UPDATE_GOLDEN=1 if that was meant"
        );
    }
}

/// `ryueda` in `dir`, in process, its IDs the golden seed's.
fn ryueda(dir: &Path, threads: usize, args: &[&str]) -> Value {
    ryueda_env(dir, threads, args, &[])
}

/// [`ryueda`] with `env` set too.
fn ryueda_env(dir: &Path, threads: usize, args: &[&str], env: &[(&str, &str)]) -> Value {
    let v = ryueda_out(dir, threads, args, env);
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// The envelope `ryueda` prints, whether it succeeded or not.
fn ryueda_out(dir: &Path, threads: usize, args: &[&str], env: &[(&str, &str)]) -> Value {
    let mut cmd = Command::cargo_bin("ryueda").unwrap();
    // No repository above the test's folder is found (#1004).
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    cmd.current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "golden")
        .env("RAYON_NUM_THREADS", threads.to_string())
        .env("RYUEDA_CONFIG_DIR", dir.join("..").join("config"))
        // No catalogue this machine holds ever shows in a golden.
        .env("RYUEDA_CACHE_DIR", dir.join("..").join("cache"));
    // No person's distributor keys or API ever reach a golden.
    for v in ryueda_parts::distributor::env_vars() {
        cmd.env_remove(v);
    }
    // No KiCad of this machine's: a scenario sets its own.
    for v in ryueda_parts::kicad::env_vars() {
        cmd.env_remove(v);
    }
    cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.args(args).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

/// An exported text as the unstamped workspace writes it (#1669): a
/// release stamps its version into Gerber's `GenerationSoftware`
/// (`ryueda,<version>`), so the files a probe holds byte for byte, which
/// JLC's viewer opens as they are, keep the 0.0.0 an unstamped build
/// writes, as `ryueda.json`'s hashes below do.
fn unstamped(text: String) -> String {
    let v = env!("CARGO_PKG_VERSION");
    text.replace(&format!("ryueda,{v}"), "ryueda,0.0.0")
}

/// An exported file's hash with ryueda's version (which releases stamp
/// in) written as `VERSION`; the manifest's without its revisions and
/// version, nor each file's `blake3` and `bytes`: they hash the files as
/// written, version and all, so a release's stamped version moved them
/// (ryueda-release.yml's golden step, 5.D). Each file's own hash is a
/// key of its own.
fn export_hash(name: &str, bytes: &[u8]) -> String {
    let v = env!("CARGO_PKG_VERSION");
    let text = String::from_utf8_lossy(bytes).replace(&format!("ryueda,{v}"), "ryueda,VERSION");
    // IPC-2581's SoftwarePackage names the version as its revision.
    let text = if name.ends_with(".xml") {
        text.replace(&format!("revision=\"{v}\""), "revision=\"VERSION\"")
    } else {
        text
    };
    let text = if name == "manifest.json" {
        let mut m: Value = serde_json::from_str(&text).unwrap();
        for k in ["board_revision", "project_revision", "ryueda"] {
            m.as_object_mut().unwrap().remove(k);
        }
        for f in m["files"].as_array_mut().into_iter().flatten() {
            if let Some(f) = f.as_object_mut() {
                f.remove("blake3");
                f.remove("bytes");
            }
        }
        ryueda::canonical::to_string(&m)
    } else {
        text
    };
    blake3::hash(text.as_bytes()).to_hex()[..32].to_owned()
}

/// ryueda's PDM over the breakout (design 629), in a folder of its own
/// so no other key's files change: the design's content hash (which
/// covers the `self` components placed) and defaults through ryupdm's
/// trait, and `release propose --dry-run` in a repository, this
/// machine's supply findings left out. Neither reads the random project
/// ID `init` draws.
fn pdm(golden: &mut Golden, board: &Path) {
    use ryupdm::product::Product;
    std::fs::create_dir_all(board).unwrap();
    ryueda(board, 1, &["init", "--no-agents-md"]);
    breakout_at(board);
    let files = ryueda::session::current(board).unwrap();
    let id = ryueda::id::Id::parse("board", "part").unwrap();
    let content = <ryueda::Eda as Product>::content(&files, &id).unwrap();
    golden.json("pdm.breakout.content", &Value::String(content));
    pins(golden, &files, &id);
    let defaults = <ryueda::Eda as Product>::defaults(&files, &id).unwrap();
    golden.json(
        "pdm.breakout.defaults",
        &serde_json::to_value(defaults).unwrap(),
    );
    git(board, &["init", "-q"]);
    let dry = |threads: usize| {
        let mut v = ryueda(
            board,
            threads,
            &["release", "propose", "board", "--dry-run"],
        );
        v.as_object_mut().unwrap().remove("supply");
        v
    };
    let one = dry(1);
    assert_eq!(dry(8), one, "one thread and eight");
    golden.json("pdm.breakout.dry_run", &one);
    // The BOM, its CSV and a diff after one value changes (design 629),
    // at one thread and at eight.
    let bom = |threads: usize, args: &[&str]| ryueda(board, threads, args);
    let one = bom(1, &["bom"]);
    assert_eq!(bom(8, &["bom"]), one, "one thread and eight");
    golden.json("pdm.breakout.bom", &one);
    let csv = bom(1, &["bom", "--format", "csv"]);
    golden.json("pdm.breakout.bom.csv", &csv["csv"]);
    golden.json("pdm.breakout.bom.by_block", &bom(1, &["bom", "--by-block"]));
    git(board, &["add", "-A"]);
    git(
        board,
        &[
            "-c",
            "user.name=g",
            "-c",
            "user.email=g@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "golden",
        ],
    );
    let first = std::fs::read_dir(board.join("blocks"))
        .unwrap()
        .flat_map(|b| {
            std::fs::read_dir(b.unwrap().path().join("components"))
                .into_iter()
                .flatten()
        })
        .map(|f| f.unwrap().path())
        .min()
        .unwrap();
    let mut v: Value = serde_json::from_slice(&std::fs::read(&first).unwrap()).unwrap();
    v["value"] = Value::from("47k");
    std::fs::write(&first, ryueda::canonical::to_string(&v)).unwrap();
    let mut diff = bom(1, &["bom", "diff"]);
    diff.as_object_mut().unwrap().remove("from_commit");
    assert_eq!(diff["summary"]["added"], 1, "{diff}");
    golden.json("pdm.breakout.bom.diff", &diff);
}

/// Library labels (design 629): the breakout's content hash with one
/// component placed from `passives` pinned at B (project 2…2 in this
/// repository, so its piece is the project, component and label), at one
/// thread and at eight; and a `ryueda.lock` of one label as written.
fn pins(golden: &mut Golden, files: &ryu_session::fresh::Files, id: &ryueda::id::Id) {
    use ryueda::id::{Id, ProjectId};
    use ryueda::project::{Alias, MANIFEST, Manifest};
    use ryupdm::product::Product;
    let mut f = files.clone();
    let (path, comp) = f
        .iter()
        .filter(|(p, _)| p.starts_with("blocks/") && p.contains("/components/"))
        .find_map(|(p, b)| {
            let v: Value = serde_json::from_slice(b).ok()?;
            v["of"]
                .get("library")
                .is_none()
                .then(|| (p.clone(), v["of"]["id"].as_str().unwrap().to_owned()))
        })
        .expect("a component placed from the board's own library");
    let mut v: Value = serde_json::from_slice(&f[&path]).unwrap();
    v["of"]["library"] = Value::from("passives");
    f.insert(path, ryueda::canonical::to_string(&v).into_bytes().into());
    let mut m = Manifest::read(&f[MANIFEST]).unwrap();
    let mut a = Alias::local("../passives");
    a.project = Some(ProjectId::parse(&"2".repeat(32)).unwrap());
    a.labels.insert(Id::parse(&comp, "c").unwrap(), "B".into());
    m.libraries.insert(Id::parse("passives", "a").unwrap(), a);
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes().into());
    let hash = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| <ryueda::Eda as Product>::content(&f, id).unwrap())
    };
    let one = hash(1);
    assert_eq!(hash(8), one, "one thread and eight");
    golden.json("pdm.pins", &Value::String(one));
    let mut lock = ryu_doc::lock::Lock::default();
    let mut locked = ryu_doc::lock::Locked {
        url: "file:///libs".into(),
        path: "lib".into(),
        release_branch: "main".into(),
        ..Default::default()
    };
    locked.labels.insert(
        (Id::parse(&comp, "c").unwrap(), "B".into()),
        ryu_doc::lock::LockedLabel {
            commit: "1".repeat(40),
            content: "2".repeat(64),
        },
    );
    lock.projects
        .insert(ProjectId::parse(&"2".repeat(32)).unwrap(), locked);
    golden.json(
        "pdm.pins.lock",
        &Value::String(ryueda::libdeps::lock_text(&lock).unwrap()),
    );
}

/// The sensor breakout entered by its script in `board` (made by `init`).
fn breakout_at(board: &Path) {
    for (path, text) in breakout::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(board, 1, &args);
    }
}

/// Every project file under `root` and its bytes.
fn ryueda_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, std::fs::read(&p).unwrap());
        }
    }
    out
}

/// ryueda 15.B: the breakout built by one batch holds the same files as
/// built request by request, on one thread and eight; the batch's files
/// are a golden key.
fn batch(golden: &mut Golden, at: &Path) {
    let script = breakout::script();
    let scratch = at.join("scratch").join("board");
    std::fs::create_dir_all(&scratch).unwrap();
    ryueda(&scratch, 1, &["init", "--no-agents-md"]);
    // Each CLI line as its request, without running it.
    let ops: Vec<Value> = script
        .iter()
        .map(|args| {
            let mut a: Vec<&str> = args.iter().map(String::as_str).collect();
            a.push("--print-request");
            let v = ryueda(&scratch, 1, &a);
            serde_json::json!({"method": v["method"], "params": v["params"]})
        })
        .collect();
    for threads in [1, 8] {
        let one = at.join(format!("one-{threads}")).join("board");
        let all = at.join(format!("all-{threads}")).join("board");
        std::fs::create_dir_all(&one).unwrap();
        ryueda(&one, threads, &["init", "--no-agents-md"]);
        for (path, text) in breakout::footprints() {
            let p = one.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        // One project ID, which `init` draws at random.
        copy_dir(&one, &all);
        for args in &script {
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&one, threads, &a);
        }
        let file = at.join(format!("ops-{threads}.json"));
        std::fs::write(
            &file,
            serde_json::to_vec(&serde_json::json!({"ops": ops})).unwrap(),
        )
        .unwrap();
        ryueda(&all, threads, &["batch", file.to_str().unwrap()]);
        // The activity logs differ (one entry against many): the project's
        // files are what must match.
        let files = |d: &Path| {
            let mut f = ryueda_files(d);
            f.retain(|k, _| !k.starts_with(".ryueda"));
            f
        };
        let (a, b) = (files(&one), files(&all));
        assert_eq!(
            a.keys().collect::<Vec<_>>(),
            b.keys().collect::<Vec<_>>(),
            "{threads} threads"
        );
        let differ: Vec<&String> = a.keys().filter(|k| a[*k] != b[*k]).collect();
        assert!(
            differ.is_empty(),
            "the batch built other bytes ({threads} threads): {differ:?}"
        );
        let mut h = blake3::Hasher::new();
        // The manifest holds the random project ID.
        for (p, bytes) in b.iter().filter(|(p, _)| *p != "ryueda.json") {
            h.update(p.as_bytes());
            h.update(bytes);
        }
        golden.json(
            &format!("batch.breakout.{threads}"),
            &Value::String(h.finalize().to_hex()[..32].to_owned()),
        );
    }
}

/// A DRC answer's findings other than `drc_connect_off_centre`, and that
/// warning's `(track, to)` pairs (ryueda 22.B, question 1962): ryueda's own
/// boards run tracks through pads and vias off their centres, which
/// Allegro would leave dangling.
fn off_centre(drc: &Value) -> (Value, Vec<(String, String)>) {
    let all = drc["findings"].as_array().cloned().unwrap_or_default();
    let (warned, rest): (Vec<Value>, Vec<Value>) = all
        .into_iter()
        .partition(|f| f["code"] == "drc_connect_off_centre");
    let pairs = warned
        .iter()
        .map(|f| {
            (
                f["refs"][0].as_str().unwrap_or("").to_owned(),
                f["details"]["to"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    (Value::Array(rest), pairs)
}

/// Asserts `drc`'s off-centre warnings are `want` (pairs of local
/// references, the board's id taken off), printing them when not.
fn assert_off_centre(drc: &Value, id: &str, want: &[(&str, &str)]) -> Value {
    let (rest, pairs) = off_centre(drc);
    let local = |r: &str| r.strip_prefix(&format!("{id}:")).unwrap_or(r).to_owned();
    let got: Vec<(String, String)> = pairs.iter().map(|(t, o)| (local(t), local(o))).collect();
    let want: Vec<(String, String)> = want
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert_eq!(got, want, "{id}'s drc_connect_off_centre");
    rest
}

/// What each committed board may still hold under the default rules, by
/// code (ryueda 16.K): none an error, and nothing that isn't here. Off
/// centre is Allegro's alone (question 1962); the RP2040's tracks under
/// parts had no way round that added nothing else. Waived findings aren't
/// counted.
const HOLDS: &[(&str, &[(&str, usize)])] = &[
    // `notch`, `rules`, `place` and `pour` are built on the breakout.
    ("breakout", &[("drc_connect_off_centre", 1)]),
    ("four", &[("drc_connect_off_centre", 3)]),
    ("notch", &[("drc_connect_off_centre", 1)]),
    // Its clearances and widths are waived, which is what it is for.
    ("rules", &[("drc_connect_off_centre", 1)]),
    // The text put on the back lies over a via, so the golden holds one.
    (
        "place",
        &[("drc_connect_off_centre", 1), ("silk_over_via", 1)],
    ),
    // A small pour round U1: pads with too few spokes, and one beside it.
    (
        "pour",
        &[
            ("drc_connect_off_centre", 1),
            ("pour_thermal_starved", 4),
            ("smd_to_plane", 1),
        ],
    ),
    ("buck", &[]),
    ("enclosure", &[]),
    // Tracks under parts that had no way round, as agreed for this board,
    // and four that meet a pad off its middle (question 1962).
    (
        "rp2040",
        &[("drc_connect_off_centre", 4), ("drc_under_part", 18)],
    ),
    ("dogfood", &[]),
];

/// Asserts a board's DRC, an answer or a refusal, against [`HOLDS`].
fn assert_holds(board: &str, drc: &Value) {
    let report = [drc, &drc["result"], &drc["error"]["details"]["report"]]
        .into_iter()
        .find(|v| v["findings"].is_array())
        .unwrap();
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for f in report["findings"].as_array().unwrap() {
        if !f["waived"].is_object() {
            assert_ne!(f["severity"], "error", "{board}: {f}");
            *by.entry(f["code"].as_str().unwrap()).or_default() += 1;
        }
    }
    let got: Vec<(&str, usize)> = by.into_iter().collect();
    let (_, want) = HOLDS.iter().find(|(b, _)| *b == board).unwrap();
    assert_eq!(got, *want, "{board}");
}

/// The breakout's DRC as agent round 5.D left it: no error and, since
/// 16.B moved C1's designator inside the outline and hid J1's, nothing
/// beyond its off-centre connections (#1280's two `silk_off_board`s
/// gone; the fixture is the round's, repaired by command).
fn assert_breakout_silk_only(drc: &Value, off: &[(&str, &str)]) {
    let id = breakout_board::BOARD;
    assert_eq!(drc["errors"], 0, "{drc}");
    let rest = assert_off_centre(drc, id, off);
    assert_eq!(rest, serde_json::json!([]), "{drc}");
}

/// Boards (5.A to 5.D): the breakout as agent round 5.D laid it out
/// (`support/breakout_board.rs`): its pads, renders, DRC (clean but for
/// its off-centre connections since 16.B), copper
/// and fabrication package, alike on one thread and eight.
fn boards(golden: &mut Golden, at: &Path) {
    type Got = (
        Value,
        String,
        String,
        Value,
        Value,
        Value,
        BTreeMap<String, String>,
    );
    let id = breakout_board::BOARD;
    let mut first: Option<Got> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let mut show = ryueda(&board, threads, &["board", "show", id, "--pads"]);
        assert_eq!(show["unplaced"], 0, "{show}");
        assert_eq!(show["notices"], serde_json::json!([]), "{show}");
        // The golden is of what is drawn: revisions hash file bytes.
        if let Some(o) = show.as_object_mut() {
            o.remove("revision");
            o.remove("schema");
        }
        ryueda(
            &board,
            threads,
            &["board", "render", id, "--out", "top.png"],
        );
        ryueda(
            &board,
            threads,
            &[
                "board",
                "render",
                id,
                "--out",
                "bottom.svg",
                "--side",
                "bottom",
            ],
        );
        let hash = |name: &str| {
            blake3::hash(&std::fs::read(board.join(name)).unwrap()).to_hex()[..32].to_owned()
        };
        // No error, so `board drc` answers rather than refusing.
        let mut drc = ryueda(&board, threads, &["board", "drc", id]);
        assert_holds("breakout", &drc);
        assert_breakout_silk_only(&drc, BREAKOUT_OFF_CENTRE);
        if let Some(o) = drc.as_object_mut() {
            o.remove("revision");
        }
        ryueda(&board, threads, &["board", "export", id, "--out", "fab"]);
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        assert!(exported.len() >= 14, "{exported:?}");
        let p = ryueda::project::Project::load(&board).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let c = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| ryueda::board::drc::check(&p, &p.boards[&bid]).unwrap());
        let layout = serde_json::json!({
            "items": c.conn.built.layout.items.iter().map(|(k, it)| serde_json::json!([c.conn.built.reference(k), it.layer, it.net])).collect::<Vec<_>>(),
            "holes": c.conn.built.layout.holes.iter().map(|(k, h)| serde_json::json!([c.conn.built.reference(k), h.plated])).collect::<Vec<_>>(),
            "points": c.conn.built.layout.points.iter().map(|pt| serde_json::json!([c.conn.built.reference(&pt.key), pt.net, [pt.at.x, pt.at.y]])).collect::<Vec<_>>(),
        });
        let islands: Vec<Vec<String>> = c
            .conn
            .copper
            .islands()
            .iter()
            .map(|i| i.items.iter().map(|k| c.conn.built.reference(k)).collect())
            .collect();
        let got = (
            show,
            hash("top.png"),
            hash("bottom.svg"),
            drc,
            layout,
            serde_json::json!(islands),
            exported,
        );
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, png, svg, drc, layout, islands, exported) = first.unwrap();
    golden.json("board.breakout.show", &show);
    golden.got.insert("board.breakout.top.png".into(), png);
    golden.got.insert("board.breakout.bottom.svg".into(), svg);
    golden.json("board.breakout.drc", &drc);
    board_lint(
        golden,
        "breakout",
        &at.join("t1/board"),
        breakout_board::BOARD,
    );
    golden.json("board.breakout.layout", &layout);
    golden.json("board.breakout.islands", &islands);
    for (name, hash) in exported {
        golden
            .got
            .insert(format!("board.breakout.export.{name}"), hash);
    }
}

/// The breakout's board on four copper layers (ryueda 7.A): the same
/// round replayed, its stackup made four layers, a track on `in1`
/// between two of its through vias; its pads, DRC, copper, an `in1`
/// render and package, alike on one thread and eight.
fn four_layers(golden: &mut Golden, at: &Path) {
    type Got = (
        Value,
        String,
        Value,
        Value,
        Value,
        BTreeMap<String, String>,
        (String, String),
    );
    let id = breakout_board::BOARD;
    let mut first: Option<Got> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        for args in FOUR {
            ryueda(&board, threads, args);
        }
        let stack_files = (
            std::fs::read_to_string(board.join(format!("boards/{id}/vias/g_stack.json"))).unwrap(),
            std::fs::read_to_string(board.join("library/footprints/pinheader_1x04.json")).unwrap(),
        );
        let mut show = ryueda(&board, threads, &["board", "show", id, "--pads"]);
        if let Some(o) = show.as_object_mut() {
            o.remove("revision");
            o.remove("schema");
        }
        ryueda(
            &board,
            threads,
            &[
                "board",
                "render",
                id,
                "--out",
                "in1.svg",
                "--layer",
                "copper.in1",
                "--layer",
                "drill",
                "--layer",
                "outline",
            ],
        );
        let hash = |name: &str| {
            blake3::hash(&std::fs::read(board.join(name)).unwrap()).to_hex()[..32].to_owned()
        };
        let mut drc = ryueda(&board, threads, &["board", "drc", id]);
        assert_holds("four", &drc);
        assert_breakout_silk_only(&drc, FOUR_OFF_CENTRE);
        if let Some(o) = drc.as_object_mut() {
            o.remove("revision");
        }
        ryueda(&board, threads, &["board", "export", id, "--out", "fab"]);
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        assert!(
            exported.keys().any(|k| k.ends_with("-copper-in1.g2")),
            "{exported:?}"
        );
        assert!(
            exported.keys().any(|k| k.ends_with("-copper-in2.g3")),
            "{exported:?}"
        );
        let p = ryueda::project::Project::load(&board).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let c = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| ryueda::board::drc::check(&p, &p.boards[&bid]).unwrap());
        let layout = serde_json::json!({
            "items": c.conn.built.layout.items.iter().map(|(k, it)| serde_json::json!([c.conn.built.reference(k), it.layer, it.net])).collect::<Vec<_>>(),
            "holes": c.conn.built.layout.holes.iter().map(|(k, h)| serde_json::json!([c.conn.built.reference(k), h.plated, [h.span.0, h.span.1]])).collect::<Vec<_>>(),
        });
        let islands: Vec<Vec<String>> = c
            .conn
            .copper
            .islands()
            .iter()
            .map(|i| i.items.iter().map(|k| c.conn.built.reference(k)).collect())
            .collect();
        let got = (
            show,
            hash("in1.svg"),
            drc,
            layout,
            serde_json::json!(islands),
            exported,
            stack_files,
        );
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, svg, drc, layout, islands, exported, (via, footprint)) = first.unwrap();
    let h = |t: &str| blake3::hash(t.as_bytes()).to_hex()[..32].to_owned();
    golden.got.insert("board.four.padstack.via".into(), h(&via));
    golden
        .got
        .insert("board.four.padstack.footprint".into(), h(&footprint));
    golden.json("board.four.show", &show);
    golden.got.insert("board.four.in1.svg".into(), svg);
    golden.json("board.four.drc", &drc);
    golden.json("board.four.layout", &layout);
    golden.json("board.four.islands", &islands);
    for (name, hash) in exported {
        golden.got.insert(format!("board.four.export.{name}"), hash);
    }
}

/// The buck laid out in `board` (a new folder): `init`, its footprints,
/// and the supply's, parts' and board's scripts replayed on `threads`.
fn make_buck(board: &Path, threads: usize) {
    // `init` on one thread, as it always was; the scripts on `threads`.
    projects::make_buck(board, &|d, a| {
        ryueda(d, if a[0] == "init" { 1 } else { threads }, a);
    });
}

/// `from`'s files copied into `to`, folders and all.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// `to`: a copy of the buck as `make_buck` builds it on one thread, built
/// once under `at` and copied for each run after (#1733). Its bytes are
/// one thread's and eight's alike (`buck_board`'s goldens hold that), so
/// the sections that read it built need not build it again: each build
/// is some 150 commands, each a process, with a DRC behind every board
/// write and waiver.
fn buck_copy(at: &Path, to: &Path) {
    let built = at.join("built");
    if !built.exists() {
        make_buck(&built, 1);
    }
    copy_dir(&built, to);
}

/// The buck's board on two branches (plan 14.C, `buck_board::sides`),
/// merged: the status (commits stripped) and the files after every item
/// is settled by its first repair, alike on one thread and eight. The buck
/// is built once and copied into each run's repository (its bytes are
/// one thread's and eight's alike: `buck_board`'s goldens hold that).
fn buck_merged(golden: &mut Golden, at: &Path) {
    let built = at.join("built");
    make_buck(&built, 1);
    let run = |threads: usize| {
        let repo = at.join(format!("m{threads}"));
        let board = repo.join("board");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        copy_dir(&built, &board);
        // ryueda's merge driver, as `init` inside the repository installs it.
        ryueda(&board, threads, &["git", "install"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "buck"]);
        let (ours, theirs) = buck_board::sides();
        let side = |cmds: &[Vec<String>]| {
            for args in cmds {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&board, threads, &args);
            }
        };
        git(&repo, &["checkout", "-q", "-b", "theirs"]);
        side(&theirs);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "theirs"]);
        git(&repo, &["checkout", "-q", "main"]);
        side(&ours);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "ours"]);
        let _ = git_try(&repo, &["merge", "--no-commit", "-q", "theirs"]);
        let mut status = ryueda(&board, threads, &["merge", "status"]);
        for side in ["ours", "theirs", "base"] {
            status[side]["commit"] = Value::Null;
        }
        for _ in 0..8 {
            let now = ryueda(&board, threads, &["merge", "status"]);
            let Some(c) = now["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["repairs"].as_array().is_some_and(|r| !r.is_empty()))
                .cloned()
            else {
                break;
            };
            let repair = c["repairs"][0]["id"].as_str().unwrap().to_owned();
            ryueda(
                &board,
                threads,
                &[
                    "merge",
                    "resolve",
                    c["id"].as_str().unwrap(),
                    "--repair",
                    &repair,
                ],
            );
        }
        let mut h = blake3::Hasher::new();
        for (path, bytes) in files_of(&board) {
            h.update(path.as_bytes());
            h.update(&bytes);
        }
        git(&repo, &["reset", "-q", "--hard"]);
        (status, h.finalize().to_hex()[..32].to_owned())
    };
    let one = run(1);
    if std::env::var_os("SHOW_14C").is_some() {
        for k in ["conflicts", "already_failing", "warnings"] {
            let list = match k {
                "already_failing" => &one.0[k]["by_code"],
                _ => &one.0[k],
            };
            for c in list.as_array().unwrap() {
                println!(
                    "14C {k}: {} {} {} {} {} {}",
                    c["kind"], c["id"], c["code"], c["refs"], c["finding"], c["touched"]
                );
            }
        }
    }
    assert_eq!(run(8), one, "one thread and eight");
    assert!(
        one.0["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "board_clash")
            .count()
            >= 2,
        "the tracks and TP3 over the via: {}",
        one.0["conflicts"]
    );
    golden.json("merge.buck.boards", &one.0);
    golden
        .got
        .insert("merge.buck.boards.files".to_owned(), one.1);
}

/// The buck's board committed, edited (`buck_board::edits` and the pour
/// whose net changed), diffed (counts, by object, and with DRC) and
/// compared (its scene, whole and on copper.top, and its renders), as
/// plan 14.B makes them; one thread and eight alike.
fn buck_diffed(golden: &mut Golden, at: &Path) {
    let strip = |mut v: Value| {
        v["from"]["commit"] = Value::Null;
        v
    };
    let mut first: Option<Vec<(String, String)>> = None;
    for threads in [1, 8] {
        let board = at.join(format!("d{threads}")).join("board");
        make_buck(&board, threads);
        git(&board, &["init", "-q"]);
        git(&board, &["add", "-A"]);
        git(&board, &["commit", "-q", "-m", "buck"]);
        for args in buck_board::edits() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        buck_board::pour_net_edit(&board);
        let mut got = Vec::new();
        for (name, args) in [
            ("diff.buck.boards", vec!["diff"]),
            ("diff.buck.boards.list", vec!["diff", "--boards"]),
            ("diff.buck.boards.drc", vec!["diff", "--boards", "--drc"]),
        ] {
            let v = strip(ryueda(&board, threads, &args));
            if std::env::var_os("SHOW_14B").is_some() {
                println!(
                    "{name}: {}",
                    serde_json::to_string_pretty(&v["boards"]).unwrap()
                );
            }
            got.push((name.to_owned(), ryueda::canonical::to_string(&v)));
        }
        // The compare (plan 14.B): the scene, whole and on copper.top (where
        // the changed pour's old fill is a ghost), and the renders.
        let scene_strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                for k in ["revision", "schema", "commit", "token"] {
                    o.remove(k);
                }
            }
            v["against"]["commit"] = Value::Null;
            v
        };
        let id = buck_board::BOARD;
        for (name, extra) in [
            ("board.buck.compare.scene", &[][..]),
            (
                "board.buck.compare.scene.copper",
                &["--layer", "copper.top"][..],
            ),
        ] {
            let mut args = vec!["board", "scene", id, "--compare", "HEAD"];
            args.extend_from_slice(extra);
            let v = scene_strip(ryueda(&board, threads, &args));
            if std::env::var_os("SHOW_14B").is_some() {
                let ghosts: Vec<&Value> = v["ghosts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|g| &g["ref"])
                    .collect();
                println!(
                    "{name}: marks {} ghosts {ghosts:?} leaders {} counts {}",
                    v["marks"], v["leaders"], v["counts"]
                );
            }
            got.push((name.to_owned(), ryueda::canonical::to_string(&v)));
        }
        for (name, out) in [
            ("board.buck.compare.top.svg", "compare.svg"),
            ("board.buck.compare.top.png", "compare.png"),
        ] {
            ryueda(
                &board,
                threads,
                &["board", "render", id, "--compare", "HEAD", "--out", out],
            );
            let hash =
                blake3::hash(&std::fs::read(board.join(out)).unwrap()).to_hex()[..32].to_owned();
            got.push((name.to_owned(), format!("bytes:{hash}")));
        }
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    for (name, text) in first.unwrap() {
        match text.strip_prefix("bytes:") {
            Some(hash) => {
                golden.got.insert(name, hash.to_owned());
            }
            None => golden.json(&name, &serde_json::from_str(&text).unwrap()),
        }
    }
}

/// The buck on four layers (ryueda 7.G), as agent round 7.G laid it out
/// (`support/buck_board.rs`): its pads, pours as filled, rules as
/// resolved, renders (top, bottom, the `in1` plane), its scene (whole and
/// two copper layers) and the scene's token, DRC (clean), copper and every exported file, alike
/// on one thread and eight.
fn buck_board(golden: &mut Golden, at: &Path) {
    type Got = (
        Value,
        Value,
        Value,
        BTreeMap<String, String>,
        Value,
        Value,
        Value,
        BTreeMap<String, String>,
        Value,
        Value,
        Value,
    );
    let id = buck_board::BOARD;
    let mut first: Option<Got> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        make_buck(&board, threads);
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
                o.remove("schema");
            }
            v
        };
        let show = strip(ryueda(&board, threads, &["board", "show", id, "--pads"]));
        assert_eq!(show["unplaced"], 0, "{show}");
        let pours =
            strip(ryueda(&board, threads, &["board", "show", id, "--pours"]))["pours"].clone();
        let rules = strip(ryueda(&board, threads, &["board", "rules", "show", id]));
        let mut renders = BTreeMap::new();
        for (name, extra) in [
            ("top.png", &[][..]),
            ("bottom.svg", &["--side", "bottom"][..]),
            (
                "in1.svg",
                &["--layer", "copper.in1", "--layer", "outline"][..],
            ),
        ] {
            let mut args = vec!["board", "render", id, "--out", name];
            args.extend_from_slice(extra);
            ryueda(&board, threads, &args);
            renders.insert(
                name.to_owned(),
                blake3::hash(&std::fs::read(board.join(name)).unwrap()).to_hex()[..32].to_owned(),
            );
        }
        let mut scene = strip(ryueda(&board, threads, &["board", "scene", id]));
        // The token is its own key (the owner's choice (a)), so the
        // scene's hash didn't move with it.
        let token = scene.as_object_mut().unwrap().remove("token").unwrap();
        let mut scene_copper = strip(ryueda(
            &board,
            threads,
            &[
                "board",
                "scene",
                id,
                "--layer",
                "copper.top",
                "--layer",
                "copper.in1",
            ],
        ));
        scene_copper.as_object_mut().unwrap().remove("token");
        let drc = strip(ryueda(&board, threads, &["board", "drc", id]));
        assert_holds("buck", &drc);
        assert_eq!(
            unwaived(&assert_off_centre(&drc, id, BUCK_OFF_CENTRE)),
            serde_json::json!([]),
            "{drc}"
        );
        renders.insert("ipc2581".to_owned(), ipc2581_hash(&board, threads, id));
        ryueda(&board, threads, &["board", "export", id, "--out", "fab"]);
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        let p = ryueda::project::Project::load(&board).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let c = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| ryueda::board::drc::check(&p, &p.boards[&bid]).unwrap());
        let layout = serde_json::json!({
            "items": c.conn.built.layout.items.iter().map(|(k, it)| serde_json::json!([c.conn.built.reference(k), it.layer, it.net])).collect::<Vec<_>>(),
            "holes": c.conn.built.layout.holes.iter().map(|(k, h)| serde_json::json!([c.conn.built.reference(k), h.plated])).collect::<Vec<_>>(),
        });
        let islands: Vec<Vec<String>> = c
            .conn
            .copper
            .islands()
            .iter()
            .map(|i| i.items.iter().map(|k| c.conn.built.reference(k)).collect())
            .collect();
        let got = (
            show,
            pours,
            rules,
            renders,
            drc,
            layout,
            serde_json::json!(islands),
            exported,
            scene,
            scene_copper,
            token,
        );
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, pours, rules, renders, drc, layout, islands, exported, scene, scene_copper, token) =
        first.unwrap();
    golden.json("board.buck.show", &show);
    golden.json("board.buck.pours", &pours);
    golden.json("board.buck.rules", &rules);
    for (name, hash) in renders {
        golden.got.insert(format!("board.buck.{name}"), hash);
    }
    golden.json("board.buck.drc", &drc);
    board_lint(golden, "buck", &at.join("t1/board"), buck_board::BOARD);
    golden.json("board.buck.layout", &layout);
    golden.json("board.buck.islands", &islands);
    for (name, hash) in exported {
        golden.got.insert(format!("board.buck.export.{name}"), hash);
    }
    golden.json("board.buck.scene", &scene);
    golden.json("board.buck.scene.copper", &scene_copper);
    golden.json("board.buck.scene.token", &token);
    // ryueda 19.D: the stackup as a table, a proposal with a plane, and
    // jlc-4l's builds. Read from the one-thread board.
    let board = at.join("t1").join("board");
    let t = ryueda(&board, 1, &["board", "stackup", id]);
    golden.json("stackup.buck.table", &t);
    let mut plane = serde_json::json!({"layers": t["layers"]});
    for l in plane["layers"].as_array_mut().unwrap() {
        l.as_object_mut()
            .unwrap()
            .retain(|k, _| !["layer", "weight_oz", "role", "nets"].contains(&k.as_str()));
    }
    plane["layers"][2]["role"] = serde_json::json!("plane");
    plane["layers"][2]["nets"] = serde_json::json!(["rail:gnd"]);
    let proposed = ryueda(
        &board,
        1,
        &["board", "stackup", id, "--stackup", &plane.to_string()],
    );
    golden.json("stackup.buck.proposed", &proposed);
    let presets = ryueda(&board, 1, &["preset", "stackups", "jlc-4l"]);
    golden.json("stackup.jlc-4l.templates", &presets);
}

/// The plate's envelope (`tests/data/envelope/plate.envelope.json`,
/// which ryucad's `envelope` golden writes) applied to the buck (ryueda
/// 9.C): the board as shown with its pads, and its DRC, alike on one
/// thread and eight, as `board.buck.envelope`.
fn buck_envelope(golden: &mut Golden, at: &Path) {
    let id = buck_board::BOARD;
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/envelope/plate.envelope.json");
    let file = file.to_string_lossy().into_owned();
    let mut first: Option<Value> = None;
    for threads in [1, 8] {
        let board = at.join(format!("envelope{threads}")).join("board");
        buck_copy(at, &board);
        ryueda(&board, threads, &["board", "envelope", "apply", id, &file]);
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
                o.remove("schema");
            }
            v
        };
        let show = strip(ryueda(&board, threads, &["board", "show", id, "--pads"]));
        let drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        let drc = strip(if drc["ok"] == true {
            drc["result"].clone()
        } else {
            drc["error"]["details"]["report"].clone()
        });
        let got = serde_json::json!({"show": show, "drc": drc});
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    golden.json("board.buck.envelope", &first.unwrap());
}

/// ryueda 17.A on the buck: `board near` round C4/2, every overlap kind,
/// `board describe`, `board unroute C4` (dry) and `board swap C4 --of
/// c_4_7uf`, each the same on one thread and eight.
fn buck_queries(golden: &mut Golden, at: &Path) {
    let id = buck_board::BOARD;
    let mut first: Option<Value> = None;
    for threads in [1, 8] {
        let board = at.join(format!("queries{threads}")).join("board");
        buck_copy(at, &board);
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
            }
            v
        };
        let near = strip(ryueda(
            &board,
            threads,
            &["board", "near", id, "C4/2", "--within", "1mm"],
        ));
        let mut overlaps = serde_json::Map::new();
        for k in ["silk-mask", "track-courtyard", "via-pad", "track-split"] {
            overlaps.insert(
                k.into(),
                strip(ryueda(
                    &board,
                    threads,
                    &["board", "overlaps", id, "--kind", k],
                )),
            );
        }
        let describe = strip(ryueda(&board, threads, &["board", "describe", id]));
        let unroute = strip(ryueda(
            &board,
            threads,
            &["--dry-run", "board", "unroute", id, "C4"],
        ));
        let swap = strip(ryueda(
            &board,
            threads,
            // 15.A: swapped to a footprint whose courtyard touches R22's (drc_courtyard_overlap)
            &[
                "board",
                "swap",
                id,
                "C4",
                "--of",
                "c_4_7uf",
                "--allow-errors",
            ],
        ));
        let query = serde_json::json!({
            "vias_gnd_in1": strip(ryueda(&board, threads, &["query", "kind=via net=rail:gnd layer=in1", "--board", id])),
            "within_u1": strip(ryueda(&board, threads, &["query", "within=0.25mm:(kind=pad part=U1) !part=U1", "--board", id])),
            "parts_c": strip(ryueda(&board, threads, &["query", "kind=part part=C#", "--board", id])),
            "sheet_parts": strip(ryueda(&board, threads, &["query", "kind=part", "--block", "buck"])),
            "parsed": strip(ryueda(&board, threads, &["query", "kind=track (net=rail:gnd | class=power) !tag=dnp", "--json"])),
        });
        let got = serde_json::json!({"near": near, "overlaps": overlaps, "describe": describe,
                                     "unroute": unroute, "swap": swap, "query": query});
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let v = first.unwrap();
    golden.json("board.near", &v["near"]);
    golden.json("board.overlaps", &v["overlaps"]);
    golden.json("board.describe.buck", &v["describe"]);
    golden.json("board.unroute", &v["unroute"]);
    golden.json("board.swap", &v["swap"]);
    golden.json("query.buck.vias_gnd_in1", &v["query"]["vias_gnd_in1"]);
    golden.json("query.buck.within_u1", &v["query"]["within_u1"]);
    golden.json("query.buck.parts_c", &v["query"]["parts_c"]);
    golden.json("query.buck.sheet_parts", &v["query"]["sheet_parts"]);
    golden.json("query.parsed", &v["query"]["parsed"]);
}

/// ryueda 17.B on the buck: buck_en's connection, opened, searched (a dry
/// run), its three candidates, and find-site's via, designator and part
/// sites, each the same on one thread and eight.
fn buck_search(golden: &mut Golden, at: &Path) {
    let id = buck_board::BOARD;
    let mut first: Option<Value> = None;
    for threads in [1, 8] {
        let board = at.join(format!("search{threads}")).join("board");
        buck_copy(at, &board);
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
            }
            v
        };
        ryueda(&board, 1, &["board", "unroute", id, "--net", "buck_en"]);
        let conn = "ratsnest:buck_en:0";
        let search = strip(ryueda(
            &board,
            threads,
            &[
                "--dry-run",
                "board",
                "route",
                id,
                "--net",
                "buck_en",
                "--connection",
                conn,
                "--mode",
                "walkaround",
            ],
        ));
        let cands = strip(ryueda(
            &board,
            threads,
            &[
                "board",
                "route",
                id,
                "--net",
                "buck_en",
                "--connection",
                conn,
                "--candidates",
                "3",
            ],
        ));
        let via = strip(ryueda(
            &board,
            threads,
            &[
                "board",
                "find-site",
                id,
                "--via",
                "--net",
                "rail:gnd",
                "--for",
                "C4/1",
            ],
        ));
        let des = strip(ryueda(
            &board,
            threads,
            &["board", "find-site", id, "--designator", "C4"],
        ));
        let part = strip(ryueda(
            &board,
            threads,
            &["board", "find-site", id, "--part", "C4", "--near", "U1"],
        ));
        let got = serde_json::json!({"search": search, "candidates": cands, "via": via,
                                     "designator": des, "part": part});
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let v = first.unwrap();
    golden.json("board.route.search", &v["search"]);
    golden.json("board.route.candidates", &v["candidates"]);
    golden.json("board.find-site.via", &v["via"]);
    golden.json("board.find-site.designator", &v["designator"]);
    golden.json("board.find-site.part", &v["part"]);
}

/// ryueda 16.I on the buck: its lint under preferences by scope, under the
/// project's and its organisation's, with a rule of the project's own and
/// with one made mandatory (as DRC says it), and a part placed by what
/// lints better: each the same on one thread and eight.
fn buck_custom_lint(golden: &mut Golden, at: &Path) {
    let id = buck_board::BOARD;
    let mut first: Option<Value> = None;
    for threads in [1, 8] {
        let board = at.join(format!("custom{threads}")).join("board");
        buck_copy(at, &board);
        let run = |args: &[&str]| {
            let mut v = ryueda(&board, threads, args);
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
            }
            v
        };
        let configure = |more: &[&str]| {
            run(&[&["board", "lint", "configure"], more].concat());
        };
        let lint = || run(&["board", "lint", id]);
        configure(&[
            id,
            "--id",
            "caps",
            "--scope",
            r#"{"part": "C*"}"#,
            "--param",
            "pcb_decap_far.loop_max=2mm",
            "--weight",
            "pcb_decap_far=7",
        ]);
        let scoped = lint();
        configure(&["--project", "--weight", "pcb_jog=9"]);
        configure(&["--project", "--param", "pcb_designator_far.reach=0.5mm"]);
        let layers = lint();
        run(&[
            "board",
            "lint",
            "rule",
            "add",
            "--json",
            r#"{"id": "caps_level", "what": "Capacitors lie level",
                "select": {"all": [{"kind": "part"}, {"part": "C*"}]}, "require": {"rotation": [0, 180]},
                "weight": 3}"#,
        ]);
        let rules = lint();
        let place = run(&[
            "--dry-run",
            "--allow-errors",
            "board",
            "place",
            id,
            "C8",
            "--near",
            "U1",
            "--within",
            "20mm",
            "--prefer",
            "lint",
        ]);
        configure(&["--project", "--mandatory", "pcb_designator_far"]);
        // A failing check's report is in its error.
        let mandatory = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        let mandatory = mandatory["error"]["details"]["report"]["findings"].clone();
        let got = serde_json::json!({"scoped": scoped, "layers": layers, "rules": rules,
                                     "mandatory": mandatory, "place": place});
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let v = first.unwrap();
    let found = |k: &str, what: &str| {
        assert!(
            v[k].to_string().contains(what),
            "{k} has no {what}: {}",
            v[k]
        );
    };
    found("scoped", "scoped:caps");
    found("layers", "\"project\"");
    found("rules", "project:caps_level");
    found("mandatory", "lint_mandatory");
    for k in ["scoped", "layers", "rules", "mandatory"] {
        golden.json(&format!("board.lint.{k}"), &v[k]);
    }
    golden.json("board.place.prefer", &v["place"]);
}

/// ryueda 20.D: the buck's default fabrication document, its show and its
/// PDF, SVG, DXF and PNG, alike on one thread and eight, as
/// `board.buck.documents.*`.
fn buck_documents(golden: &mut Golden, at: &Path) {
    let id = buck_board::BOARD;
    let hash = |b: &[u8]| blake3::hash(b).to_hex()[..32].to_owned();
    let mut first: Option<BTreeMap<String, String>> = None;
    for threads in [1, 8] {
        let board = at.join(format!("documents{threads}")).join("board");
        make_buck(&board, 1);
        let mut got = BTreeMap::new();
        let mut show = ryueda(
            &board,
            threads,
            &["board", "document", "create", id, "--type", "fabrication"],
        );
        // The document alone: neither the board's revision nor the write's
        // post-write check (its `checks`, the board's revision inside), so
        // a fixture change elsewhere on the board doesn't move it.
        let o = show.as_object_mut().unwrap();
        o.remove("revision");
        o.remove("checks");
        got.insert(
            "fab.show".to_owned(),
            hash(ryueda::canonical::to_string(&show).as_bytes()),
        );
        for (name, out) in [("pdf", "fab.pdf"), ("svg", "fab.svg"), ("dxf", "fab.dxf")] {
            ryueda(
                &board,
                threads,
                &["board", "document", "export", id, "fab", "--out", out],
            );
            got.insert(
                format!("fab.{name}"),
                hash(&std::fs::read(board.join(out)).unwrap()),
            );
        }
        ryueda(
            &board,
            threads,
            &["board", "document", "render", id, "fab", "--out", "fab.png"],
        );
        got.insert(
            "fab.png".to_owned(),
            hash(&std::fs::read(board.join("fab.png")).unwrap()),
        );
        // ryueda 20.E: the assembly document, the lint of both and the
        // package that holds their PDFs.
        let mut asm = ryueda(
            &board,
            threads,
            &["board", "document", "create", id, "--type", "assembly"],
        );
        let o = asm.as_object_mut().unwrap();
        o.remove("revision");
        o.remove("checks");
        got.insert(
            "asm.show".to_owned(),
            hash(ryueda::canonical::to_string(&asm).as_bytes()),
        );
        for (name, out) in [("pdf", "asm.pdf"), ("svg", "asm.svg"), ("dxf", "asm.dxf")] {
            ryueda(
                &board,
                threads,
                &["board", "document", "export", id, "asm", "--out", out],
            );
            got.insert(
                format!("asm.{name}"),
                hash(&std::fs::read(board.join(out)).unwrap()),
            );
        }
        ryueda(
            &board,
            threads,
            &["board", "document", "render", id, "asm", "--out", "asm.png"],
        );
        got.insert(
            "asm.png".to_owned(),
            hash(&std::fs::read(board.join("asm.png")).unwrap()),
        );
        let lint = ryueda(&board, threads, &["board", "document", "lint", id]);
        got.insert(
            "lint".to_owned(),
            hash(ryueda::canonical::to_string(&lint).as_bytes()),
        );
        ryueda(&board, threads, &["board", "export", id, "--out", "pkg"]);
        got.insert(
            "export.manifest".to_owned(),
            export_hash(
                "manifest.json",
                &std::fs::read(board.join("pkg/manifest.json")).unwrap(),
            ),
        );
        match &first {
            None => first = Some(got),
            Some(f) => assert_eq!(f, &got, "one thread and eight differ"),
        }
    }
    for (name, h) in first.unwrap() {
        golden.got.insert(format!("board.buck.documents.{name}"), h);
    }
}

/// The buck's library alone (ryueda 19.E): `symbol scene` of the
/// TPS54331 in both themes and `footprint scene` of its HSOP-8 and of
/// the 0603, each its canonical answer's hash, alike on one thread and
/// eight; and `symbol render`'s SVG.
fn buck_library(golden: &mut Golden, at: &Path) {
    let hash = |b: &[u8]| blake3::hash(b).to_hex()[..32].to_owned();
    let mut first: Option<BTreeMap<String, String>> = None;
    for threads in [1, 8] {
        let board = at.join(format!("library{threads}")).join("board");
        make_buck(&board, 1);
        let mut got = BTreeMap::new();
        for theme in ["light", "dark"] {
            let v = ryueda(
                &board,
                threads,
                &["symbol", "scene", "tps54331", "--theme", theme],
            );
            got.insert(
                format!("symbol.scene.tps54331.{theme}"),
                hash(ryueda::canonical::to_string(&v).as_bytes()),
            );
        }
        for fp in ["hsop8_ep", "r_0603"] {
            let v = ryueda(&board, threads, &["footprint", "scene", fp]);
            got.insert(
                format!("footprint.scene.{fp}"),
                hash(ryueda::canonical::to_string(&v).as_bytes()),
            );
        }
        ryueda(
            &board,
            threads,
            &["symbol", "render", "tps54331", "--out", "u.svg"],
        );
        got.insert(
            "symbol.render.tps54331.svg".to_owned(),
            hash(&std::fs::read(board.join("u.svg")).unwrap()),
        );
        match &first {
            None => first = Some(got),
            Some(f) => assert_eq!(f, &got, "one thread and eight differ"),
        }
    }
    for (name, h) in first.unwrap() {
        golden.got.insert(format!("library.buck.{name}"), h);
    }
}

/// ryucad's PCBA fixture, `crates/ryucad/tests/data/pcba/buck.pcba.json`:
/// the buck's document as `board mcad` writes it, its version written as
/// 0.0.0 and its project ID and revisions fixed. Written with `UPDATE_GOLDEN=1`, otherwise held to `text`, so
/// ryucad's tests read what ryueda writes now (ryucad can't run ryueda's
/// CLI in its own tests).
fn fixture(text: &[u8]) {
    let mut d = ryu_mcad::read(text).unwrap();
    // What differs between projects made alike: the version, the random
    // project ID and the revisions its files hash to.
    d.source.ryueda = "0.0.0".into();
    d.source.project = "0".repeat(32);
    d.source.board_revision = "fixture".into();
    d.source.project_revision = "fixture".into();
    let want = ryu_mcad::to_text(&d);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryucad/tests/data/pcba/buck.pcba.json");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &want).unwrap();
    } else {
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        let first = have
            .lines()
            .zip(want.lines())
            .find(|(a, b)| a != b)
            .map(|(a, b)| format!("committed {a:?}, written {b:?}"))
            .unwrap_or_else(|| "a line added or removed".to_owned());
        assert!(
            have == want,
            "{} is stale ({first}): regenerate with UPDATE_GOLDEN=1",
            path.display()
        );
    }
}

/// The enclosure round's board (ryueda 9.D): `buck_bodies` and 7.G's
/// board, then `enclosure_board::script()` on the round's envelope. Its
/// show and DRC (clean), its IPC-2581's bytes and its PCBA document
/// (versions, project ID and revisions taken out), alike on one thread
/// and eight. On one thread it writes ryucad's fixture folder,
/// `crates/ryucad/tests/data/pcba/enclosure/`, under `UPDATE_GOLDEN=1`,
/// and holds it otherwise (`pcba_folder`).
fn enclosure_board(golden: &mut Golden, at: &Path) {
    let id = enclosure_board::BOARD;
    let envelope = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/envelope/enclosure.envelope.json")
        .to_string_lossy()
        .into_owned();
    let strip = |mut v: Value| {
        if let Some(o) = v.as_object_mut() {
            o.remove("revision");
            o.remove("schema");
        }
        v
    };
    let mut first: Option<(Value, Value, String, String)> = None;
    for threads in [1, 8] {
        let board = at.join(format!("enc{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        for (path, text) in buck_bodies::footprints() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for (path, bytes) in buck_bodies::models() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        for args in buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
            .chain(enclosure_board::script())
        {
            let args: Vec<String> = args
                .into_iter()
                .map(|a| a.replace("{envelope}", &envelope))
                .collect();
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let show = strip(ryueda(&board, threads, &["board", "show", id, "--pads"]));
        let drc = strip(ryueda(&board, threads, &["board", "drc", id]));
        assert_holds("enclosure", &drc);
        // Hashed as every exported file is: a release stamps its version in.
        let ipc = ipc2581_hash(&board, threads, id);
        ryueda(&board, threads, &["board", "mcad", id, "--out", "mcad"]);
        let doc = std::fs::read_dir(board.join("mcad"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().ends_with(".pcba.json"))
            .unwrap();
        let text = std::fs::read(&doc).unwrap();
        if threads == 1 {
            pcba_folder(&doc, &text);
        }
        let mut v: Value = serde_json::from_slice(&text).unwrap();
        let source = v["source"].as_object_mut().unwrap();
        for k in ["ryueda", "project", "board_revision", "project_revision"] {
            source.remove(k);
        }
        let mcad =
            blake3::hash(ryueda::canonical::to_string(&v).as_bytes()).to_hex()[..32].to_owned();
        let got = (show, drc, ipc, mcad);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, drc, ipc, mcad) = first.unwrap();
    assert_eq!(
        unwaived(&assert_off_centre(&drc, id, BUCK_OFF_CENTRE)),
        serde_json::json!([]),
        "{drc}"
    );
    golden.json("board.enclosure.show", &show);
    golden.json("board.enclosure.drc", &drc);
    golden.got.insert("board.enclosure.ipc2581".to_owned(), ipc);
    golden.got.insert("board.enclosure.mcad".to_owned(), mcad);
}

/// ryucad's enclosure PCBA folder, `crates/ryucad/tests/data/pcba/
/// enclosure/`: `<stem>.pcba.json` with its version, project ID and
/// revisions fixed (as `fixture` fixes the buck's), and the models
/// `board mcad` wrote beside it. Written with `UPDATE_GOLDEN=1`,
/// otherwise held file for file.
fn pcba_folder(doc: &Path, text: &[u8]) {
    let mut d = ryu_mcad::read(text).unwrap();
    d.source.ryueda = "0.0.0".into();
    d.source.project = "0".repeat(32);
    d.source.board_revision = "fixture".into();
    d.source.project_revision = "fixture".into();
    let mut want: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    want.insert(
        doc.file_name().unwrap().to_string_lossy().into_owned(),
        ryu_mcad::to_text(&d).into_bytes(),
    );
    for e in std::fs::read_dir(doc.parent().unwrap().join("models")).unwrap() {
        let p = e.unwrap().path();
        want.insert(
            format!("models/{}", p.file_name().unwrap().to_string_lossy()),
            std::fs::read(&p).unwrap(),
        );
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryucad/tests/data/pcba/enclosure");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        let _ = std::fs::remove_dir_all(&dir);
        for (name, bytes) in &want {
            let at = dir.join(name);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        return;
    }
    let mut have: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for top in [dir.clone(), dir.join("models")] {
        for e in std::fs::read_dir(&top).into_iter().flatten().flatten() {
            if e.file_type().unwrap().is_file() {
                let rel = e
                    .path()
                    .strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                have.insert(rel, std::fs::read(e.path()).unwrap());
            }
        }
    }
    assert!(
        have == want,
        "{} is stale: regenerate with UPDATE_GOLDEN=1 (written {:?}, committed {:?})",
        dir.display(),
        want.keys().collect::<Vec<_>>(),
        have.keys().collect::<Vec<_>>()
    );
}

/// The buck with models on its inductor, regulator and capacitors
/// (`support/buck_models.rs`, ryueda 9.B): `board mcad`'s PCBA document,
/// alike on one thread and eight, hashed without the versions and
/// revisions it names (as `export_hash` takes them out) or the project's
/// random ID. The buck's own sections keep `buck_parts::footprints()`.
fn buck_mcad(golden: &mut Golden, at: &Path) {
    let id = buck_board::BOARD;
    let mut first: Option<String> = None;
    // The buck with its models, built once on one thread and copied for
    // each run (as `buck_copy`).
    let built = at.join("mcad-built");
    {
        let board = &built;
        std::fs::create_dir_all(board).unwrap();
        ryueda(board, 1, &["init", "--no-agents-md"]);
        for (path, text) in buck_models::footprints() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for (path, bytes) in buck_models::models() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        for args in buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(board, 1, &args);
        }
    }
    for threads in [1, 8] {
        let board = at.join(format!("mcad{threads}")).join("board");
        copy_dir(&built, &board);
        let a = ryueda(&board, threads, &["board", "mcad", id, "--out", "mcad"]);
        assert!(a["counts"]["models"].as_u64().unwrap() >= 3, "{a}");
        let doc = std::fs::read_dir(board.join("mcad"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().ends_with(".pcba.json"))
            .expect("the PCBA document");
        let text = std::fs::read(doc).unwrap();
        if threads == 1 {
            fixture(&text);
        }
        let mut v: Value = serde_json::from_slice(&text).unwrap();
        let source = v["source"].as_object_mut().unwrap();
        for k in ["ryueda", "project", "board_revision", "project_revision"] {
            source.remove(k);
        }
        let hash =
            blake3::hash(ryueda::canonical::to_string(&v).as_bytes()).to_hex()[..32].to_owned();
        match &first {
            None => first = Some(hash),
            Some(one) => assert_eq!(&hash, one, "one thread and eight"),
        }
    }
    golden
        .got
        .insert("board.buck.mcad".to_owned(), first.unwrap());
    // ryueda 19.F: what the 3D board draws of it, with no ryucad (so no
    // mesh, whose bytes are ryucad's), alike on one thread and eight:
    // the stackup's heights, every model's key and pose, placeholders.
    let mut first: Option<String> = None;
    for threads in [1, 8] {
        let board = at.join(format!("mcad{threads}")).join("board");
        let mut a = ryueda_env(
            &board,
            threads,
            &["board", "model3d", id],
            &[("RYUCAD_EXE", "/no/such/ryucad")],
        );
        a.as_object_mut().unwrap().remove("token");
        assert!(
            a["parts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["models"][0]["pose"].is_object()),
            "{a}"
        );
        let hash =
            blake3::hash(ryueda::canonical::to_string(&a).as_bytes()).to_hex()[..32].to_owned();
        match &first {
            None => first = Some(hash),
            Some(one) => assert_eq!(&hash, one, "one thread and eight"),
        }
    }
    golden
        .got
        .insert("board.buck.model3d".to_owned(), first.unwrap());
}

/// The RP2040 on four layers (ryueda 8.D), as agent round 8.D routed it.
fn rp2040_board(golden: &mut Golden, at: &Path) {
    rp2040_routed(golden, at, "board.rp2040", false);
}

/// The RP2040 on four layers as an agent round routed it, under `key`:
/// 8.D's (`support/rp2040_board.rs`), or with `searched` 17.D's with its
/// Tag-Connect (`support/rp2040_searched.rs`): its pads, pours as filled,
/// rules as resolved, renders, DRC (clean), copper, `board length --class
/// qspi`, `board impedance` for both USB pairs, and every exported file,
/// alike on one thread and eight.
fn rp2040_routed(golden: &mut Golden, at: &Path, key: &str, searched: bool) {
    type Got = (
        Value,
        Value,
        Value,
        BTreeMap<String, String>,
        Value,
        Value,
        Value,
        BTreeMap<String, String>,
        Value,
    );
    let id = if searched {
        rp2040_searched::BOARD
    } else {
        rp2040_board::BOARD
    };
    let mut first: Option<Got> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        for (path, text) in rp2040_parts::footprints() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        if searched {
            let (path, text) = rp2040_parts::tag_connect_footprint();
            std::fs::write(board.join(path), text).unwrap();
        }
        let script: Vec<Vec<String>> = if searched {
            rp2040::script()
                .into_iter()
                .chain(rp2040_parts::script())
                .chain(rp2040_parts::tag_connect())
                .chain(rp2040_board::placed())
                .chain(rp2040_parts::tag_connect_placed())
                .chain(rp2040_searched::script())
                .collect()
        } else {
            rp2040::script()
                .into_iter()
                .chain(rp2040_parts::script())
                .chain(rp2040_board::script())
                .collect()
        };
        for args in script {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
                o.remove("schema");
            }
            v
        };
        let show = strip(ryueda(&board, threads, &["board", "show", id, "--pads"]));
        assert_eq!(show["unplaced"], 0, "{show}");
        let pours =
            strip(ryueda(&board, threads, &["board", "show", id, "--pours"]))["pours"].clone();
        let rules = strip(ryueda(&board, threads, &["board", "rules", "show", id]));
        let mut renders = BTreeMap::new();
        for (name, extra) in [
            ("top.png", &[][..]),
            ("bottom.svg", &["--side", "bottom"][..]),
            (
                "in1.svg",
                &["--layer", "copper.in1", "--layer", "outline"][..],
            ),
        ] {
            let mut args = vec!["board", "render", id, "--out", name];
            args.extend_from_slice(extra);
            ryueda(&board, threads, &args);
            renders.insert(
                name.to_owned(),
                blake3::hash(&std::fs::read(board.join(name)).unwrap()).to_hex()[..32].to_owned(),
            );
        }
        let drc = strip(ryueda(&board, threads, &["board", "drc", id]));
        if !searched {
            assert_holds("rp2040", &drc);
        }
        // Besides its off-centre entries, the RP2040 holds 16.E's
        // under-part warnings (cli's RP2040_UNDER_PART counts them). They
        // stay in its DRC, hashed below: no waiver.
        let rest: Vec<serde_json::Value> = unwaived(&assert_off_centre(
            &drc,
            id,
            if searched { &[] } else { RP2040_OFF_CENTRE },
        ))
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| !(f["code"] == "drc_under_part" && f["severity"] == "warning"))
        .cloned()
        .collect();
        assert_eq!(rest, Vec::<serde_json::Value>::new(), "{drc}");
        let extra = serde_json::json!({
            "length": strip(ryueda(&board, threads, &["board", "length", id, "--class", "qspi"])),
            "pairs": {
                "usb": strip(ryueda(&board, threads, &["board", "impedance", id, "--net", "usb_dp"])),
                "rp": strip(ryueda(&board, threads, &["board", "impedance", id, "--net", "n_r5_2"])),
            },
        });
        ryueda(&board, threads, &["board", "export", id, "--out", "fab"]);
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        let p = ryueda::project::Project::load(&board).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let c = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| ryueda::board::drc::check(&p, &p.boards[&bid]).unwrap());
        let layout = serde_json::json!({
            "items": c.conn.built.layout.items.iter().map(|(k, it)| serde_json::json!([c.conn.built.reference(k), it.layer, it.net])).collect::<Vec<_>>(),
            "holes": c.conn.built.layout.holes.iter().map(|(k, h)| serde_json::json!([c.conn.built.reference(k), h.plated])).collect::<Vec<_>>(),
        });
        let islands: Vec<Vec<String>> = c
            .conn
            .copper
            .islands()
            .iter()
            .map(|i| i.items.iter().map(|k| c.conn.built.reference(k)).collect())
            .collect();
        let got = (
            show,
            pours,
            rules,
            renders,
            drc,
            layout,
            serde_json::json!(islands),
            exported,
            extra,
        );
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, pours, rules, renders, drc, layout, islands, exported, extra) = first.unwrap();
    golden.json(&format!("{key}.show"), &show);
    golden.json(&format!("{key}.pours"), &pours);
    golden.json(&format!("{key}.rules"), &rules);
    for (name, hash) in renders {
        golden.got.insert(format!("{key}.{name}"), hash);
    }
    golden.json(&format!("{key}.drc"), &drc);
    if !searched {
        board_lint(golden, "rp2040", &at.join("t1/board"), id);
    }
    golden.json(&format!("{key}.layout"), &layout);
    golden.json(&format!("{key}.islands"), &islands);
    golden.json(&format!("{key}.length"), &extra["length"]);
    golden.json(&format!("{key}.pairs"), &extra["pairs"]);
    for (name, hash) in exported {
        golden.got.insert(format!("{key}.export.{name}"), hash);
    }
}

/// The board's lint (ryueda 16.H) as `board.lint.<key>`, one thread and
/// eight alike: every finding, priced, and its score.
fn board_lint(golden: &mut Golden, key: &str, board: &Path, id: &str) {
    let [one, eight] = [1, 8].map(|t| ryueda(board, t, &["board", "lint", id]));
    assert_eq!(one, eight, "one thread and eight");
    let mut one = one;
    if let Some(o) = one.as_object_mut() {
        o.remove("revision");
        o.remove("schema");
    }
    golden.json(&format!("board.lint.{key}"), &one);
    if key == "buck" {
        let why = ryueda(
            board,
            1,
            &["board", "lint", id, "--explain", "pcb_decap_far"],
        );
        golden.json("board.lint.explain.pcb_decap_far", &why);
    }
}

/// The board's IPC-2581 file (ryueda 9.A) at a fixed time, hashed as an
/// exported file is.
fn ipc2581_hash(board: &Path, threads: usize, id: &str) -> String {
    ipc2581_hash_with(board, threads, id, &[])
}

/// [`ipc2581_hash`] of a board DRC finds errors on.
fn ipc2581_hash_allowing(board: &Path, threads: usize, id: &str) -> String {
    ipc2581_hash_with(board, threads, id, &["--allow-errors"])
}

fn ipc2581_hash_with(board: &Path, threads: usize, id: &str, extra: &[&str]) -> String {
    let mut args = vec![
        "board",
        "export",
        id,
        "--out",
        "ipc",
        "--format",
        "ipc2581",
        "--time-stamp",
        "2026-01-01T00:00:00Z",
    ];
    args.extend_from_slice(extra);
    ryueda(board, threads, &args);
    let f = std::fs::read_dir(board.join("ipc"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".ipc2581.xml"))
        .unwrap();
    export_hash(
        &f.file_name().to_string_lossy(),
        &std::fs::read(f.path()).unwrap(),
    )
}

/// The notch board (ryueda 9.A): the breakout's round with a pin header
/// whose edge rectangle notches the board. Its pads, DRC, a render and
/// every exported file, alike on one thread and eight.
fn notch_board(golden: &mut Golden, at: &Path) {
    type Got = (Value, Value, String, BTreeMap<String, String>);
    let id = notch_board::BOARD;
    let mut first: Option<Got> = None;
    let mut exported_ipc: Vec<String> = Vec::new();
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        for (path, text) in notch_board::footprints() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for args in breakout::script()
            .into_iter()
            .chain(breakout_board::script())
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
                o.remove("schema");
            }
            v
        };
        let show = strip(ryueda(&board, threads, &["board", "show", id, "--pads"]));
        let drc = strip(ryueda(&board, threads, &["board", "drc", id]));
        assert_holds("notch", &drc);
        assert_eq!(drc["errors"], 0, "{drc}");
        ryueda(
            &board,
            threads,
            &["board", "render", id, "--out", "top.png"],
        );
        let render =
            blake3::hash(&std::fs::read(board.join("top.png")).unwrap()).to_hex()[..32].to_owned();
        exported_ipc.push(ipc2581_hash(&board, threads, id));
        ryueda(&board, threads, &["board", "export", id, "--out", "fab"]);
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        let got = (show, drc, render, exported);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, drc, render, exported) = first.unwrap();
    golden.json("board.notch.show", &show);
    golden.json("board.notch.drc", &drc);
    golden.got.insert("board.notch.top.png".into(), render);
    assert_eq!(exported_ipc[0], exported_ipc[1], "one thread and eight");
    golden
        .got
        .insert("board.notch.ipc2581".into(), exported_ipc[0].clone());
    for (name, hash) in exported {
        golden
            .got
            .insert(format!("board.notch.export.{name}"), hash);
    }
}

/// Board rules (ryueda 7.B): the round's board with a power class, a
/// board-wide clearance of 0.3 mm (which some of its gaps don't meet) and
/// a wider track for the class, each error then waived with a fixed
/// reason: the rules shown, DRC, a measure and the export's manifest,
/// alike on one thread and eight. Every ID is pinned.
fn rules(golden: &mut Golden, at: &Path) {
    let id = breakout_board::BOARD;
    let mut first: Option<(Value, Value, Value, String)> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        for args in [
            &["class", "add", "Power", "--id", "power"][..],
            &["rail", "edit", "v3v3", "--class", "power"],
            &["board", "rules", "set", id, "clearance=0.3mm"],
            &[
                "board",
                "rules",
                "set",
                id,
                "--class",
                "power",
                "track_width=0.3mm",
            ],
        ] {
            ryueda(&board, threads, args);
        }
        let report = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        let errors: Vec<String> = report["error"]["details"]["report"]["findings"]
            .as_array()
            .unwrap_or_else(|| panic!("errors under the rules: {report}"))
            .iter()
            .filter(|f| f["severity"] == "error")
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect();
        assert!(!errors.is_empty());
        for f in &errors {
            ryueda(
                &board,
                threads,
                &["board", "waive", id, f, "--reason", "checked by hand"],
            );
        }
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
            }
            v
        };
        let show = strip(ryueda(&board, threads, &["board", "rules", "show", id]));
        let drc = strip(ryueda(&board, threads, &["board", "drc", id]));
        assert_holds("rules", &drc);
        assert_eq!(drc["errors"], 0, "{drc}");
        let measure = strip(ryueda(
            &board,
            threads,
            &["board", "measure", id, "R1/1", "R1/2"],
        ));
        ryueda(&board, threads, &["board", "export", id, "--out", "fab"]);
        let manifest = export_hash(
            "manifest.json",
            &std::fs::read(board.join("fab").join("manifest.json")).unwrap(),
        );
        let got = (show, drc, measure, manifest);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, drc, measure, manifest) = first.unwrap();
    golden.json("board.rules.show", &show);
    golden.json("board.rules.drc", &drc);
    golden.json("board.rules.measure", &measure);
    golden
        .got
        .insert("board.rules.export.manifest.json".into(), manifest);
}

/// ryueda 16.K: the dogfood board's faults as `board drc` gives them, 30 of
/// its 39 (lint says the rest), and the board mended, each asked on one thread and eight.
fn dogfood_faults(golden: &mut Golden, at: &Path) {
    let id = dogfood_board::BOARD;
    let board = at.join("board");
    std::fs::create_dir_all(&board).unwrap();
    // The project's ID is drawn at random, and is in every revision.
    let ask = |what: &str| {
        let [one, eight] = [1, 8].map(|threads| {
            let v = ryueda_out(&board, threads, &["board", what, id], &[]);
            let mut v = match v["ok"] == true {
                true => v["result"].clone(),
                false => v["error"]["details"]["report"].clone(),
            };
            v.as_object_mut().unwrap().remove("revision");
            v
        });
        assert_eq!(one, eight, "{what}");
        one
    };
    ryueda(&board, 8, &["init", "--no-agents-md"]);
    dogfood::made(&board, |args| ryueda(&board, 8, args));
    let faults = ask("drc");
    assert_eq!(faults["findings"].as_array().unwrap().len(), 30, "{faults}");
    golden.json("board.dogfood.drc", &faults);
    dogfood::batch(&board, &dogfood_board::repairs(), &[], |args| {
        ryueda(&board, 8, args)
    });
    let mended = ask("drc");
    assert_holds("dogfood", &mended);
    golden.json("board.dogfood.mended.drc", &mended);
    golden.json("board.dogfood.mended.show", &ask("show"));
    golden.json("board.dogfood.mended.lint", &ask("lint"));
}

/// ryueda 16.B: the breakout under opening, via and silk rules, one
/// designator put on its own pad so its finding carries fixes: the DRC
/// answer and the export's manifest (its plugged vias listed), alike on
/// one thread and eight.
fn silk(golden: &mut Golden, at: &Path) {
    let id = breakout_board::BOARD;
    let mut first: Option<(Value, String)> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        ryueda(
            &board,
            threads,
            &[
                "board",
                "rules",
                "set",
                id,
                "mask.expansion=0.02mm",
                "via_mask=plugged",
                "silk_to_silk=0.1mm",
                "designator_orientation=two",
            ],
        );
        ryueda(
            &board,
            threads,
            &[
                "board",
                "place",
                id,
                "R1",
                "--ref-at",
                "-0.5,0",
                "--allow-errors",
            ],
        );
        let out = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        let mut drc = match out["ok"].as_bool() {
            Some(true) => out["result"].clone(),
            _ => out["error"]["details"]["report"].clone(),
        };
        if let Some(o) = drc.as_object_mut() {
            o.remove("revision");
        }
        assert!(
            drc["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["details"]["fixes"]
                    .as_array()
                    .is_some_and(|x| !x.is_empty())),
            "a finding with fixes: {drc}"
        );
        ryueda(
            &board,
            threads,
            &["board", "export", id, "--out", "fab", "--allow-errors"],
        );
        let manifest = export_hash(
            "manifest.json",
            &std::fs::read(board.join("fab").join("manifest.json")).unwrap(),
        );
        let got = (drc, manifest);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (drc, manifest) = first.unwrap();
    golden.json("board.silk.drc", &drc);
    golden.got.insert("board.mask.manifest".into(), manifest);
}

/// Placement, keepouts and drawings (ryueda 7.C): the round's board with
/// R2 placed by the legaliser near R1/2 (grouped, its designator moved),
/// a keepout in a corner, text on the bottom silk and a fab line: the
/// place answer, DRC, the pads, a render of the bottom silk and every
/// exported file, alike on one thread and eight. Every ID is pinned.
fn placed(golden: &mut Golden, at: &Path) {
    type Got = (Value, Value, Value, String, BTreeMap<String, String>);
    let id = breakout_board::BOARD;
    let mut first: Option<Got> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
                o.remove("schema");
            }
            v
        };
        // 16.B: at 0,1.2 R2's designator lay on its own pad
        // (silk_over_pad); DRC's first fix is 0,1.9225 turned 90.
        let legalised = strip(ryueda(
            &board,
            threads,
            &[
                "board",
                "place",
                id,
                "R2",
                "--near",
                "R1/2",
                "--within",
                "3mm",
                "--group",
                "pull",
                "--ref-at",
                "0,1.9225",
                "--ref-rotation",
                "90",
            ],
        ));
        ryueda(
            &board,
            threads,
            &[
                "board",
                "keepout",
                "add",
                id,
                "--rect",
                "15.5,0.2,16.3,1",
                "--keep",
                "vias",
                "--id",
                "k1",
            ],
        );
        ryueda(
            &board,
            threads,
            &[
                "board",
                "text",
                "add",
                id,
                "--layer",
                "silk.bottom",
                "--at",
                "8,1",
                "--text",
                "BACK",
                "--id",
                "back",
            ],
        );
        let line = serde_json::json!([{"layer": "fab.top", "type": "line", "start": ["1", "10"],
            "end": ["3", "10"], "width_nm": 100_000, "id": "f1"}])
        .to_string();
        ryueda(
            &board,
            threads,
            &["board", "drawing", "add", id, "--ops", &line],
        );
        let mut drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        assert_holds("place", &drc);
        if let Some(o) = drc["result"].as_object_mut() {
            o.remove("revision");
        }
        if let Some(o) = drc["error"]["details"]["report"].as_object_mut() {
            o.remove("revision");
        }
        let show = strip(ryueda(&board, threads, &["board", "show", id, "--pads"]));
        ryueda(
            &board,
            threads,
            &[
                "board",
                "render",
                id,
                "--out",
                "back.svg",
                "--layer",
                "silk.bottom",
                "--layer",
                "outline",
                "--side",
                "bottom",
            ],
        );
        let svg =
            blake3::hash(&std::fs::read(board.join("back.svg")).unwrap()).to_hex()[..32].to_owned();
        ryueda(
            &board,
            threads,
            &["board", "export", id, "--out", "fab", "--allow-errors"],
        );
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        let got = (legalised, drc, show, svg, exported);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (legalised, drc, show, svg, exported) = first.unwrap();
    golden.json("board.place.legalised", &legalised);
    golden.json("board.place.drc", &drc);
    golden.json("board.place.show", &show);
    golden.got.insert("board.place.silk.bottom.svg".into(), svg);
    for (name, hash) in exported {
        golden
            .got
            .insert(format!("board.place.export.{name}"), hash);
    }
}

/// Pours (ryueda 7.D): the round's board with a whole `bottom` ground
/// plane and a `top` pour of `rail:v3v3` round U1 over it in priority:
/// `board show --pours`, DRC, a render of the bottom copper and every
/// exported file, alike on one thread and eight. Every ID is pinned.
fn pours(golden: &mut Golden, at: &Path) {
    type Got = (Value, Value, String, BTreeMap<String, String>, Value);
    let id = breakout_board::BOARD;
    let mut first: Option<Got> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
                o.remove("schema");
            }
            v
        };
        ryueda(
            &board,
            threads,
            &[
                "board", "pour", "add", id, "--net", "rail:gnd", "--layer", "bottom", "--whole",
                "--id", "gnd",
            ],
        );
        ryueda(
            &board,
            threads,
            &[
                "board",
                "pour",
                "add",
                id,
                "--net",
                "rail:v3v3",
                "--layer",
                "top",
                "--rect",
                "10,5.5,14,9.5",
                "--priority",
                "1",
                "--id",
                "v33",
            ],
        );
        let show = strip(ryueda(&board, threads, &["board", "show", id, "--pours"]));
        let mut drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        assert_holds("pour", &drc);
        if let Some(o) = drc["result"].as_object_mut() {
            o.remove("revision");
        }
        if let Some(o) = drc["error"]["details"]["report"].as_object_mut() {
            o.remove("revision");
        }
        ryueda(
            &board,
            threads,
            &[
                "board",
                "render",
                id,
                "--out",
                "bottom.svg",
                "--layer",
                "copper.bottom",
                "--layer",
                "outline",
                "--side",
                "bottom",
            ],
        );
        let svg = blake3::hash(&std::fs::read(board.join("bottom.svg")).unwrap()).to_hex()[..32]
            .to_owned();
        ryueda(
            &board,
            threads,
            &["board", "export", id, "--out", "fab", "--allow-errors"],
        );
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        // The ground net opened (ryueda 7.E): its next connections.
        ryueda(&board, threads, &["board", "track", "delete", id, "gnd_c1"]);
        let ratsnest = strip(ryueda(&board, threads, &["board", "ratsnest", id]));
        let got = (show, drc, svg, exported, ratsnest);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (show, drc, svg, exported, ratsnest) = first.unwrap();
    golden.json("board.pour.ratsnest", &ratsnest);
    golden.json("board.pour.show", &show);
    golden.json("board.pour.drc", &drc);
    golden.got.insert("board.pour.bottom.svg".into(), svg);
    for (name, hash) in exported {
        golden.got.insert(format!("board.pour.export.{name}"), hash);
    }
}

/// Routes (ryueda 8.A) on a board drawn by hand: the breakout's R1 and
/// R2 side by side, R2/1 between R1/2 and R2/2. A walkaround at 45°
/// through a waypoint, one with arc corners, and one by two vias to the
/// bottom and back: each answer's tracks, vias and lengths, and the
/// copper-top Gerber of the last, alike on one thread and eight. Then
/// (ryueda 8.B) a route that shoves two tracks in a cascade, a drag of
/// the first, and a via moved with its tracks: their answers.
fn routes(golden: &mut Golden, at: &Path) {
    use serde_json::json;
    type Got = (Vec<Value>, String);
    let mut first: Option<Got> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        let run = |args: &[&str]| ryueda(&board, threads, args);
        run(&[
            "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
        ]);
        run(&["board", "place", "main", "R1", "--at", "10,10"]);
        run(&["board", "place", "main", "R2", "--at", "14,10"]);
        let pads = run(&["board", "show", "main", "--pads"])["pads"].clone();
        let net = pads
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == "main:R1/2")
            .unwrap()["net"]
            .as_str()
            .unwrap()
            .to_owned();
        let kept = |v: Value| json!({"tracks": v["tracks"], "vias": v["vias"], "length_nm": v["length_nm"]});
        let mut answers = Vec::new();
        let walk = run(&[
            "board",
            "route",
            "main",
            "--net",
            &net,
            "--from",
            "R1/2",
            "--to",
            "R2/2",
            "--layer",
            "top",
            "--through",
            "13.5,9",
            "--mode",
            "walkaround",
            "--id",
            "w",
        ]);
        answers.push(kept(walk));
        run(&["board", "track", "delete", "main", "w-0"]);
        let arc = run(&[
            "board",
            "route",
            "main",
            "--net",
            &net,
            "--from",
            "R1/2",
            "--to",
            "R2/2",
            "--layer",
            "top",
            "--through",
            "13.5,9",
            "--corners",
            "arc",
            "--radius",
            "0.3",
            "--mode",
            "walkaround",
            "--id",
            "a",
        ]);
        answers.push(kept(arc));
        run(&["board", "track", "delete", "main", "a-0"]);
        let ops = format!(
            r#"{{"net":"{net}","from":"R1/2","to":"R2/2","layer":"top","mode":"walkaround","id":"v","steps":[{{"via":["12","13"],"to_layer":"bottom"}},{{"via":["15.5","13"],"to_layer":"top"}}]}}"#
        );
        let via = run(&["board", "route", "main", "--ops", &ops]);
        assert_eq!(via["vias"].as_array().map(Vec::len), Some(2), "{via}");
        answers.push(kept(via));
        run(&["board", "export", "main", "--out", "fab", "--allow-errors"]);
        let top = std::fs::read_dir(board.join("fab"))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().contains("copper-top"))
            .unwrap();
        let name = top.file_name().to_string_lossy().into_owned();
        let gerber = export_hash(&name, &std::fs::read(top.path()).unwrap());
        // Shoves (ryueda 8.B): two other nets' tracks below the board's
        // middle, 0.32 mm apart; a route 0.25 mm above the first pushes
        // it into the second, which is pushed in turn. Then the first
        // dragged down again, and the first via moved with its tracks.
        let net_at = |r: &str| {
            pads.as_array()
                .unwrap()
                .iter()
                .find(|x| x["reference"] == r)
                .unwrap()["net"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let (n1, n2) = (net_at("main:R2/1"), net_at("main:R1/1"));
        assert!(n1 != net && n2 != net && n1 != n2, "three nets");
        run(&[
            "board", "track", "add", "main", "--net", &n1, "--layer", "top", "--path", "2,5",
            "28,5", "--id", "s1",
        ]);
        run(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            &n2,
            "--layer",
            "top",
            "--path",
            "1,4.68",
            "29,4.68",
            "--id",
            "s2",
            "--allow-errors",
        ]);
        let shoved = |v: &Value| json!({"tracks": v["tracks"], "track": v["track"], "via": v["via"], "shoved": v["shoved"], "length_nm": v["length_nm"]});
        let shove = run(&[
            "board",
            "route",
            "main",
            "--net",
            &net,
            "--from",
            "R1/2",
            "--to",
            "R2/2",
            "--layer",
            "top",
            "--through",
            "8,5.25",
            "--through",
            "16,5.25",
            "--id",
            "s",
        ]);
        assert_eq!(shove["shoved"].as_array().map(Vec::len), Some(2), "{shove}");
        answers.push(shoved(&shove));
        let drag = run(&["board", "track", "drag", "main", "s1", "--by", "0,-0.1"]);
        answers.push(shoved(&drag));
        let moved = run(&["board", "via", "move", "main", "v-v0", "--to", "12.3,13"]);
        answers.push(shoved(&moved));
        let got = (answers, gerber);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (answers, gerber) = first.unwrap();
    for (name, v) in ["walkaround", "arcs", "vias", "shove", "drag", "via-move"]
        .iter()
        .zip(&answers)
    {
        golden.json(&format!("board.route.{name}"), v);
    }
    golden
        .got
        .insert("board.route.copper-top.gbr".into(), gerber);
}

/// Design 1036's pairs, lengths and impedance on the buck (ryueda 8.C):
/// BOOT and PH paired at 90 Ω, a pair routed with arc corners, its DRC
/// under pair rules, a net tuned and the pair's skew tuned, `board
/// length` and `board impedance` answers, and the top copper exported;
/// one thread and eight alike.
fn pairs_and_lengths(golden: &mut Golden, at: &Path) {
    let id = buck_board::BOARD;
    let mut first: Option<(Vec<Value>, String)> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        let run = |args: &[&str]| ryueda(&board, threads, args);
        run(&["init", "--no-agents-md"]);
        for (path, text) in buck_parts::footprints() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for args in buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            run(&args);
        }
        run(&[
            "net",
            "edit",
            "buck/boot",
            "--pair-with",
            "ph",
            "--polarity",
            "p",
            "--impedance",
            "90 Ohm",
        ]);
        run(&[
            "net",
            "edit",
            "buck/ph",
            "--impedance",
            "90 Ohm",
            "--class",
            "",
        ]);
        run(&["board", "track", "delete", id, "bjp6knfuuh"]);
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
            }
            v
        };
        let mut answers = Vec::new();
        answers.push(strip(run(&[
            "board",
            "pair",
            id,
            "boot",
            "--from",
            "C7",
            "--to",
            "U1",
            "--through",
            "14,11.7",
            "--through",
            "14,11.1",
            "--corners",
            "arc",
            "--radius",
            "0.6mm",
            "--id",
            "dp",
        ])));
        run(&[
            "board",
            "rules",
            "set",
            id,
            "pair.gap=0.09mm",
            "pair.skew_max=0.05mm",
            "pair.uncoupled_max=2mm",
        ]);
        let drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        answers.push(drc);
        run(&["board", "track", "delete", id, "m4nmut3ikf"]);
        run(&[
            "board",
            "route",
            id,
            "--net",
            "n_r7_1",
            "--connection",
            "ratsnest:n_r7_1:0",
            "--mode",
            "walkaround",
            "--id",
            "rt",
        ]);
        let before = run(&["board", "length", id, "--net", "n_r7_1"])["nets"][0]["length_nm"]
            .as_i64()
            .unwrap();
        answers.push(strip(run(&[
            "board",
            "tune",
            id,
            "n_r7_1",
            "--track",
            "rt-0",
            "--target",
            &format!("{}nm", before + 400_000),
        ])));
        let boot = run(&["board", "length", id, "--net", "boot"]);
        let b0 = boot["nets"][0]["pair"]["reached_nm"].as_i64().unwrap();
        run(&[
            "board",
            "tune",
            id,
            "boot",
            "--track",
            "dp-p0",
            "--target",
            &format!("{}nm", b0 + 300_000),
            "--side",
            "right",
        ]);
        answers.push(strip(run(&[
            "board", "tune", id, "boot", "--pair", "--skew",
        ])));
        answers.push(run(&["board", "length", id]));
        answers.push(run(&["board", "impedance", id, "--net", "boot"]));
        answers.push(run(&[
            "board",
            "impedance",
            id,
            "--calc",
            "--layer",
            "in1",
            "--width",
            "0.15mm",
            "--gap",
            "0.15mm",
        ]));
        run(&["board", "export", id, "--out", "fab", "--allow-errors"]);
        let gbr = std::fs::read_dir(board.join("fab"))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with("-copper-top.gtl"))
            .map(|e| std::fs::read(e.path()).unwrap())
            .unwrap();
        let gerber = export_hash("copper-top.gtl", &gbr);
        let got = (answers, gerber);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (answers, gerber) = first.unwrap();
    for (name, v) in [
        "pair",
        "pair.drc",
        "tune",
        "tune.skew",
        "length",
        "impedance",
        "impedance.calc",
    ]
    .iter()
    .zip(&answers)
    {
        golden.json(&format!("board.route.{name}"), v);
    }
    golden
        .got
        .insert("board.route.pair.copper-top.gbr".into(), gerber);
}

/// ryueda 16.F's routing and electrical rules on the four-layer
/// breakout (plan 1664 Task 25): every 16.F rule set and a fault of each
/// it can hold, on one thread and eight. It records DRC, `rules show`,
/// `rules explain` on a back-drilled via and on a parallel pair, sda's
/// scheduled ratsnest, the creepage finding's path, and the back-drill's
/// Excellon and IPC-2581 bytes.
fn route_rules(golden: &mut Golden, at: &Path) {
    let id = breakout_board::BOARD;
    let mut first: Option<(BTreeMap<String, Value>, BTreeMap<String, String>)> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        for args in FOUR {
            ryueda(&board, threads, args);
        }
        let run = |args: &[&str]| ryueda(&board, threads, args);
        // A via of sda's carried on to in1 (its barrel below in1 a stub),
        // and one of scl's carried to in1 and back-drilled from below.
        for (net, at, to, via) in [
            ("sda", "7.7,9.31", "6.2,9.31", "sda_in1"),
            ("scl", "4.0,6.525", "4.0,8.2", "scl_in1"),
        ] {
            run(&[
                "board",
                "via",
                "add",
                id,
                "--net",
                net,
                "--at",
                at,
                "--id",
                via,
                "--allow-errors",
            ]);
            run(&[
                "board",
                "track",
                "add",
                id,
                "--net",
                net,
                "--layer",
                "in1",
                "--path",
                at,
                to,
                "--id",
                &format!("{via}_t"),
                "--allow-errors",
            ]);
        }
        run(&[
            "board",
            "via",
            "edit",
            id,
            "scl_in1",
            "--backdrill",
            "in1",
            "--allow-errors",
        ]);
        // A class of sda's with a delay it overruns.
        run(&["class", "add", "Fast", "--id", "fast"]);
        run(&["net", "edit", "breakout/sda", "--class", "fast"]);
        run(&[
            "board",
            "rules",
            "set",
            id,
            "--class",
            "fast",
            "length.delay_max=1",
        ]);
        // Every 16.F key: the board's defaults, and each net's own.
        run(&[
            "board",
            "rules",
            "set",
            id,
            "corners=45",
            "parallel=0.6mm,1mm",
            "via_stub_max=0.1mm",
            "routing_priority=3",
            "match_groups.bus={\"nets\":[\"sda\",\"scl\"],\"tolerance_nm\":100000}",
        ]);
        let scoped: &[(&str, &str, &str)] = &[
            (
                "scl_layers",
                r#"{"net":"scl"}"#,
                "layers_allowed=bottom,in1",
            ),
            (
                "gnd_vias",
                r#"{"net":"rail:gnd"}"#,
                "via_styles=small,0.2,0.45",
            ),
            ("gnd_count", r#"{"net":"rail:gnd"}"#, "vias_max=2"),
            (
                "sda_topology",
                r#"{"net":"sda"}"#,
                "topology=daisy_chain;J1/4,R1/1,U1/3",
            ),
            ("sda_stub", r#"{"net":"sda"}"#, "stub_max=0.1mm"),
            ("v33_exposed", r#"{"net":"rail:v3v3"}"#, "exposed_max=1mm"),
            // A fly-by with no terminator to end it.
            (
                "scl_fly_by",
                r#"{"net":"scl"}"#,
                "topology=fly_by;U1/4,R2/1,J1/3",
            ),
        ];
        for (k, (name, scope, set)) in scoped.iter().enumerate() {
            let priority = (k + 1).to_string();
            run(&[
                "board",
                "rules",
                "add",
                id,
                name,
                "--scope",
                scope,
                "--priority",
                &priority,
                set,
            ]);
        }
        run(&[
            "board",
            "rules",
            "add",
            id,
            "hv",
            "--scope",
            r#"{"net":"rail:vin"}"#,
            "--scope2",
            r#"{"net":"rail:gnd"}"#,
            "--priority",
            "10",
            "creepage=3mm",
        ]);
        let mut got = BTreeMap::new();
        // Errors among them: the envelope, as `check_failed` gives it.
        let drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        let said: BTreeSet<&str> = drc["error"]["details"]["report"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["code"].as_str())
            .collect();
        // Every 16.F code but the pairs' and pin_unconnected (the breakout
        // has no pair, and every pin a net): those have their seeded faults
        // in board_props.
        for code in [
            "route_layer",
            "drc_via_style",
            "route_via_count",
            "route_corner",
            "route_topology",
            "route_stub",
            "route_exposed",
            "route_parallel",
            "via_stub",
            "drc_delay",
            "drc_length",
            "drc_creepage",
        ] {
            assert!(said.contains(code), "no {code}: {said:?}");
        }
        got.insert("drc".to_owned(), drc);
        let mut show = run(&["board", "rules", "show", id]);
        if let Some(o) = show.as_object_mut() {
            o.remove("revision");
        }
        got.insert("rules.show".to_owned(), show);
        got.insert(
            "explain.backdrill".to_owned(),
            run(&["board", "rules", "explain", id, "via/scl_in1"]),
        );
        got.insert(
            "explain.parallel".to_owned(),
            run(&["board", "rules", "explain", id, "track/sda", "track/scl"]),
        );
        // R1's branch taken away: sda's ratsnest follows its schedule.
        run(&["board", "track", "delete", id, "sda_r1", "--allow-errors"]);
        let mut rats = run(&["board", "ratsnest", id, "--net", "sda"]);
        if let Some(o) = rats.as_object_mut() {
            o.remove("revision");
        }
        got.insert("ratsnest.sda".to_owned(), rats);
        run(&["board", "export", id, "--out", "fab", "--allow-errors"]);
        let mut exported = BTreeMap::new();
        for e in std::fs::read_dir(board.join("fab")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            exported.insert(
                name.clone(),
                export_hash(&name, &std::fs::read(e.path()).unwrap()),
            );
        }
        exported.insert(
            "ipc2581.xml".to_owned(),
            ipc2581_hash_allowing(&board, threads, id),
        );
        match &first {
            None => first = Some((got, exported)),
            Some(one) => assert_eq!(&(got, exported), one, "one thread and eight"),
        }
    }
    let (got, exported) = first.unwrap();
    for (k, v) in &got {
        golden.json(&format!("board.route_rules.{k}"), v);
    }
    for (name, hash) in exported {
        golden
            .got
            .insert(format!("board.route_rules.export.{name}"), hash);
    }
}

/// ryueda 16.G's test points and SI limits on the breakout: J1's
/// footprint flagged a test point (its four pads), a via on scl a test
/// point by `testpoint_pads`, a style its pads and the via break (size,
/// spacing, to the edge), every rail needing one at each end and a net
/// holding at most one (scl holds two); and sda driven, with every SI
/// limit set past its measure. Records the DRC envelope, `rules show`,
/// `rules explain` on the via, and `board si run`'s answer (with `far`)
/// and findings, the same on one thread and eight.
fn testpoints(golden: &mut Golden, at: &Path) {
    let id = breakout_board::BOARD;
    let mut first: Option<BTreeMap<String, Value>> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let run = |args: &[&str]| ryueda(&board, threads, args);
        let st = r#"{"layers": [{"kind": "copper", "thickness_nm": 35000},
            {"kind": "dielectric", "thickness_nm": 1530000, "er_ppm": 4300000, "loss_ppm": 20000,
             "er_at_hz": 1000000000},
            {"kind": "copper", "thickness_nm": 35000}], "roughness_nm": 500}"#;
        run(&["board", "edit", id, "--stackup", st]);
        run(&["footprint", "edit", "pinheader_1x04", "--flag", "testpoint"]);
        run(&[
            "board",
            "via",
            "add",
            id,
            "--net",
            "scl",
            "--at",
            "4.0,6.525",
            "--id",
            "tp_scl",
            "--allow-errors",
        ]);
        run(&[
            "board",
            "rules",
            "set",
            id,
            r#"testpoint_pads={"all":[{"kind":"via"},{"net":"scl"}]}"#,
            "testpoint=size_min=2mm,spacing_min=3mm,to_edge_min=2mm",
            "testpoint_max=1",
        ]);
        run(&[
            "board",
            "rules",
            "add",
            id,
            "rails",
            "--scope",
            r#"{"any":[{"net":"rail:vin"},{"net":"rail:v3v3"},{"net":"rail:gnd"}]}"#,
            "--priority",
            "1",
            "testpoint_required=each_end",
        ]);
        run(&[
            "board",
            "si",
            "channel",
            "add",
            id,
            "--net",
            "sda",
            "--from",
            "U1/3",
            "--to",
            "J1/4",
            "--id",
            "sda",
            "--drive",
            r#"{"impedance": "25 ohm", "rise": "500 ps", "swing": "3.3 V", "low": "0.3 V"}"#,
            "--limits",
            r#"{"overshoot_max_ppm": 0, "undershoot_max_ppm": 0, "top_min_ppm": 1000000,
                "base_max_ppm": 0, "flight_max": "1 ps", "slope_min_v_per_ns": "1000"}"#,
        ]);
        let mut got = BTreeMap::new();
        let drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        let said: BTreeSet<&str> = drc["error"]["details"]["report"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["code"].as_str())
            .collect();
        for code in ["testpoint_style", "testpoint_missing", "testpoint_extra"] {
            assert!(said.contains(code), "no {code}: {said:?}");
        }
        got.insert("drc".to_owned(), drc);
        let mut show = run(&["board", "rules", "show", id]);
        if let Some(o) = show.as_object_mut() {
            o.remove("revision");
        }
        got.insert("rules.show".to_owned(), show);
        got.insert(
            "explain.via".to_owned(),
            run(&["board", "rules", "explain", id, "via/tp_scl"]),
        );
        let si = run(&["board", "si", "run", id]);
        let found: BTreeSet<&str> = si["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["code"].as_str())
            .collect();
        for code in [
            "si_signal_top",
            "si_signal_base",
            "si_flight_time",
            "si_slope",
        ] {
            assert!(found.contains(code), "no {code}: {found:?}");
        }
        assert!(si["channels"][0]["far"].is_object(), "{si}");
        got.insert("si".to_owned(), si);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    for (k, v) in &first.unwrap() {
        golden.json(&format!("board.testpoint.{k}"), v);
    }
}

/// `ryu_board::impedance` on a fixed grid of inputs, bit for bit (design
/// 1036, ryueda 8.C).
fn impedance_grid(golden: &mut Golden) {
    use ryu_board::impedance::*;
    let ms = Geometry::Microstrip {
        h: 210_400.0,
        t: 35_000.0,
        er: 4.4,
    };
    // An outer layer under jlc-4l's solder mask (ryueda 8.D, #1246).
    let cms = Geometry::CoatedMicrostrip {
        h: 210_400.0,
        t: 35_000.0,
        er: 4.4,
        mask: Mask {
            c: 25_400.0,
            er: 3.8,
        },
    };
    let mut rows = Vec::new();
    for w in [50_000.0, 100_000.0, 200_000.0, 400_000.0, 800_000.0] {
        for (name, g) in [
            ("ms", ms),
            (
                "sl",
                Geometry::Stripline {
                    h1: 210_400.0,
                    h2: 210_400.0,
                    t: 15_200.0,
                    er: 4.4,
                },
            ),
            (
                "osl",
                Geometry::Stripline {
                    h1: 210_400.0,
                    h2: 1_065_000.0,
                    t: 15_200.0,
                    er: 4.517,
                },
            ),
            ("cms", cms),
        ] {
            let (m, z) = g.single(w);
            let (dm, dz) = g.diff(w, 150_000.0);
            rows.push(serde_json::json!({
                "g": name, "w": w, "model": m.name(), "z": format!("{:016x}", z.to_bits()),
                "diff_model": dm.name(), "diff": format!("{:016x}", dz.to_bits()),
            }));
        }
    }
    let solved = serde_json::json!({
        "w50": format!("{:?}", solve_width(&ms, 50_000, 90_000)),
        "pair90": format!("{:?}", solve_pair_width(&ms, 90_000, 150_000, 90_000)),
        "gap90": format!("{:?}", solve_pair_gap(&ms, 90_000, 200_000, 90_000)),
        "w50c": format!("{:?}", solve_width(&cms, 50_000, 90_000)),
        "pair90c": format!("{:?}", solve_pair_width(&cms, 90_000, 150_000, 90_000)),
    });
    golden.json(
        "impedance.grid",
        &serde_json::json!({"rows": rows, "solved": solved}),
    );
}

/// What makes the breakout's board four layers: the stackup, and a track
/// on `in1` between two of its ground vias.
const FOUR: &[&[&str]] = &[
    &["board", "edit", breakout_board::BOARD, "--layers", "4"],
    &[
        "board",
        "track",
        "add",
        breakout_board::BOARD,
        "--net",
        "rail:gnd",
        "--layer",
        "in1",
        "--path",
        "via/g_u2",
        "via/g_c3",
        "--id",
        "gnd_in1",
    ],
    // A padstack (ryueda 22.B, #1402): a via on gnd_in1's middle, 400 µm
    // on in1 and its unused copper left out, and J1's pin 1 with a
    // smaller inner pad, keeping only its span's ends where unused.
    &[
        "board",
        "via",
        "add",
        breakout_board::BOARD,
        "--net",
        "rail:gnd",
        "--at",
        "7.275,1.575",
        "--id",
        "g_stack",
        "--diameter-on",
        "in1=0.4",
        "--unused",
        "remove",
    ],
    &[
        "footprint",
        "edit",
        "pinheader_1x04",
        "--ops",
        r#"[{"op":"set","pad":"p1","stack":{"inner":{"shape":"circle","size":["1.2","1.2"]}},"unused":"remove_keep_ends"}]"#,
    ],
];

/// The impedance judge's cached gathering (each reference layer flattened
/// once, cut to each region's box) finds exactly what the uncached one
/// does (ryueda 8.D: its cost, not its verdicts, changed), on the buck,
/// on the RP2040 as round 8.D routed it, and on the RP2040 with a via
/// dropped on a USB D+ track's end (the own-via holes compared too).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_impedance_judges_cache_changes_no_verdict() {
    let judge_both = |board: &Path, id: &str| {
        let p = ryueda::project::Project::load(board).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let c = ryueda::board::drc::check(&p, &p.boards[&bid]).unwrap();
        let layout = &c.conn.built.layout;
        let new = ryueda::board::controlled::judge(&c.shapes, layout, id, &c.rules);
        let old = ryueda::board::controlled::judge_uncached(&c.shapes, layout, id, &c.rules);
        assert_eq!(format!("{new:?}"), format!("{old:?}"), "{id}");
        new.len()
    };
    let dir = tempfile::tempdir().unwrap();
    // The buck: no targets, nothing judged either way.
    let buck_at = dir.path().join("buck");
    std::fs::create_dir_all(&buck_at).unwrap();
    ryueda(&buck_at, 1, &["init", "--no-agents-md"]);
    for (path, text) in buck_parts::footprints() {
        let at = buck_at.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&buck_at, 1, &args);
    }
    judge_both(&buck_at, buck_board::BOARD);
    // The RP2040, clean.
    let rp = dir.path().join("rp2040");
    std::fs::create_dir_all(&rp).unwrap();
    ryueda(&rp, 1, &["init", "--no-agents-md"]);
    for (path, text) in rp2040_parts::footprints() {
        let at = rp.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(rp2040_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&rp, 1, &args);
    }
    let id = rp2040_board::BOARD;
    assert_eq!(judge_both(&rp, id), 0, "the routed RP2040 is clean");
    // A via of D+ on the end of one of its tracks.
    let p = ryueda::project::Project::load(&rp).unwrap();
    let bid = ryueda::id::Id::parse(id, "board").unwrap();
    let end = p.boards[&bid]
        .tracks
        .values()
        .filter_map(|t| t.item.as_ref().ok())
        .filter(|t| t.net == "usb_dp")
        .find_map(|t| t.edges().ok().and_then(|e| e.last().map(|x| x.end())))
        .expect("a D+ track");
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    ryueda_out(
        &rp,
        1,
        &[
            "board",
            "via",
            "add",
            id,
            "--net",
            "usb_dp",
            "--at",
            &format!("{},{}", mm(end.x), mm(end.y)),
            // Wherever it lands DRC may judge it too (#1565); the
            // impedance verdict is what's compared.
            "--allow-errors",
        ],
        &[],
    );
    assert!(
        judge_both(&rp, id) > 0,
        "the D+ via is judged, so the two gatherings are compared on a verdict"
    );
}

/// The RP2040's board (ryueda 8.D), in a golden file of its own and in
/// release builds only: its 450 replayed writes at one thread and eight
/// took 949 s under CI's `ci` profile (cox-worker-2), against about 3 min
/// for the rest of this file. full.yml's release determinism steps run it
/// on every CPU level.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_rp2040_board_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/rp2040.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    rp2040_board(&mut golden, &dir.path().join("rp2040"));
    golden.finish();
}

/// The rule language (ryueda 18.D): the RP2040 under 200 seeded mixed
/// rules and `dec_left` (decoupling left of U3, which steers the
/// layout), on one thread and eight: `layout --dry-run`'s blocks (their
/// layouts with the derived instructions applied) and `describe`'s
/// findings and scores, in a golden file of their own, release builds
/// only.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_rules_are_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/rules.txt"
    ));
    let board = rules::project("rp2040");
    rules::write_mixed(&board, 200);
    rules::write(
        &board,
        "rules/dec_left.json",
        &rules::rule(
            "dec_left",
            serde_json::json!({"what": "Decoupling left of its IC",
                "select": {"all": [{"kind": "component"}, {"idiom": "decoupling"}]},
                "require": {"position": {"of": {"name": "U3"}, "side": "left"}}}),
        ),
    );
    let laid = ryueda(&board, 1, &["layout", "--dry-run", "--relayout", "mitayi"]);
    assert_eq!(
        ryueda(&board, 8, &["layout", "--dry-run", "--relayout", "mitayi"]),
        laid
    );
    golden.json("rules.rp2040.layout", &laid);
    ryueda(&board, 1, &["layout", "--relayout", "mitayi"]);
    let mut d = ryueda(&board, 1, &["describe", "--block", "mitayi"]);
    assert_eq!(ryueda(&board, 8, &["describe", "--block", "mitayi"]), d);
    let o = d.as_object_mut().unwrap();
    o.remove("revision");
    o.remove("revisions");
    let found = d.to_string();
    assert!(found.contains("user_m"), "the mixed rules find: {found}");
    golden.json("rules.rp2040.describe", &d);
    // ryueda 18.E: the built-in correctness rules' findings, and the nets'
    // levels describe gives with them, alike on one thread and eight, pin
    // data and test points too.
    let mut seen: Option<serde_json::Value> = None;
    for threads in [1, 8] {
        let dir = rules::project("rp2040");
        ryueda(
            &dir,
            threads,
            &[
                "lint",
                "configure",
                "--severity",
                "sch_testpoint_missing=warning",
            ],
        );
        ryueda(
            &dir,
            threads,
            &[
                "libcomp",
                "edit",
                "rp2040_rp2040",
                "--pin-data",
                "GPIO8=domain:IOVDD,vih:2.31V",
            ],
        );
        ryueda(&dir, threads, &["layout"]);
        let mut d = ryueda(&dir, threads, &["describe"]);
        let o = d.as_object_mut().unwrap();
        o.remove("revision");
        o.remove("revisions");
        if let Some(s) = &seen {
            assert_eq!(s, &d, "one thread and eight");
        }
        seen = Some(d);
    }
    let d = seen.unwrap();
    assert!(d.to_string().contains("sch_decoupling_missing"), "{d}");
    golden.json("rules.rp2040.correctness", &d);
    golden.finish();
}

/// The RP2040 with its Tag-Connect (ryueda 17.D), as agent round 17.D
/// routed it from the board placed (`support/rp2040_searched.rs`): the
/// same reads as 8.D's board, in a golden file of its own and in release
/// builds only, as 8.D's are.
#[test]
// Recorded on 23.D's binary, before 16.E's under_parts: under main's
// rules the round's r14 under J2 is refused. Ignored on purpose until
// round 4 is recorded after 16.F (#2005, #1997).
#[ignore = "recorded before 16.E's under_parts (fine-pitch J2 forbid); re-record after 16.F per #2005; golden/rp2040-searched.txt is round 3's"]
fn the_rp2040_searched_board_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/rp2040-searched.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    rp2040_routed(
        &mut golden,
        &dir.path().join("searched"),
        "board.rp2040-searched",
        true,
    );
    golden.finish();
}

/// A board-crossing search (ryueda 24.A): round 3's N_JP6_2, JP6/2 to
/// SW2/1 on the open round-3 board (the committed `rp2040-searched-open`
/// CLI fixture), searched over top, bottom and in2 as a dry run: its
/// whole answer (`searched`, the route's tracks and vias), alike on one
/// thread and eight, in a golden file of its own, release builds only.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_board_crossing_search_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/search-wide.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/rp2040-searched-open");
    let mut first: Option<Value> = None;
    for threads in [1, 8] {
        let at = dir.path().join(format!("t{threads}"));
        copy_dir(&fixture, &at);
        let v = ryueda(
            &at.join("board"),
            threads,
            &[
                "--dry-run",
                "board",
                "route",
                rp2040_board::BOARD,
                "--from",
                "JP6/2",
                "--to",
                "SW2/1@p1",
                "--search-layers",
                "top,bottom,in2",
            ],
        );
        assert!(v["searched"].is_object(), "{v}");
        match &first {
            None => first = Some(v),
            Some(f) => assert_eq!(f, &v, "one thread against eight"),
        }
    }
    golden.json("board.route.search-wide", &first.unwrap());
    golden.finish();
}

/// Bands of lanes on the RP2040 (ryueda 24.B): round 2's seven nets under
/// the QFN with free ends, and VBUS with N_JP6_2 across the board with
/// their entries and exits, each a dry run's whole answer alike on one
/// thread and eight, in a golden file of its own, release builds only.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_lanes_are_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/lanes.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/rp2040-round");
    let id = rp2040_board::BOARD;
    // 0.22 mm above 24.B's: the pair's two lanes are 0.3 mm wide by the
    // board's `pair.width` (ryueda 16.K), and the band clears C8 and C9.
    let free = [
        "--dry-run",
        "board",
        "lanes",
        id,
        "--net",
        "usb_dp",
        "--net",
        "usb_dm",
        "--net",
        "rail:vbus",
        "--net",
        "n_jp6_2",
        "--net",
        "run",
        "--net",
        "swdio",
        "--net",
        "swclk",
        "--through",
        "19.6,16.3",
        "--through",
        "29.3,16.3",
        "--layer",
        "bottom",
        "--ends",
        "free",
        "--id",
        "b",
    ];
    let ends = [
        "--dry-run",
        "board",
        "lanes",
        id,
        "--net",
        "rail:vbus",
        "--from",
        "J2/A4",
        "--to",
        "J6/1",
        "--net",
        "n_jp6_2",
        "--from",
        "JP6/2",
        "--to",
        "SW2/1@p2",
        "--order",
        "given",
        "--through",
        "10.75,13.0",
        "--through",
        "10.75,15.63",
        "--through",
        "29.3,15.63",
        "--layer",
        "bottom",
        "--id",
        "b",
    ];
    for (key, args) in [("board.lanes.free", &free[..]), ("board.lanes.ends", &ends)] {
        let mut first: Option<Value> = None;
        for threads in [1, 8] {
            let at = dir.path().join(format!("{key}-t{threads}"));
            copy_dir(&fixture, &at);
            let v = ryueda(&at.join("board"), threads, args);
            match &first {
                None => first = Some(v),
                Some(f) => assert_eq!(f, &v, "{key}: one thread against eight"),
            }
        }
        golden.json(key, &first.unwrap());
    }
    golden.finish();
}

/// `board fanout` on the RP2040 (ryueda 17.C), in a golden file of its
/// own and in release builds only: the board placed (76 writes) at one
/// thread and eight, without the 450 of its routed replay.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_rp2040_fanout_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/rp2040-fanout.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    rp2040_fanout(&mut golden, &dir.path().join("fanout"));
    golden.finish();
}

/// ryueda 17.C on the RP2040 placed with its planes and no copper
/// (`rp2040_board::placed`): `board fanout` of U3's QFN-56 to in1 and in2
/// and of U1's SOIC-8, each a dry run, alike on one thread and eight.
fn rp2040_fanout(golden: &mut Golden, at: &Path) {
    let id = rp2040_board::BOARD;
    let mut first: Option<Value> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        for (path, text) in rp2040_parts::footprints() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for args in rp2040::script()
            .into_iter()
            .chain(rp2040_parts::script())
            .chain(rp2040_board::placed())
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, 1, &args);
        }
        let strip = |mut v: Value| {
            if let Some(o) = v.as_object_mut() {
                o.remove("revision");
            }
            v
        };
        let qfn = strip(ryueda(
            &board,
            threads,
            &["--dry-run", "board", "fanout", id, "U3"],
        ));
        let soic = strip(ryueda(
            &board,
            threads,
            &["--dry-run", "board", "fanout", id, "U1"],
        ));
        let got = serde_json::json!({"qfn": qfn, "soic": soic});
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let v = first.unwrap();
    golden.json("board.fanout.qfn", &v["qfn"]);
    golden.json("board.fanout.soic", &v["soic"]);
}

/// The buck's board as a part (plan 14.D): its content, its design's
/// content, the design's readiness problems (a dry run, PDM initialised),
/// the BOM and the board's and the design's results, alike on one thread
/// and eight. In a test of its own, as the board merge's.
#[test]
fn the_bucks_board_pdm_is_bit_exact() {
    use ryupdm::product::Product;
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/buck-pdm.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    let built = dir.path().join("built");
    make_buck(&built, 1);
    let mut first: Option<Vec<(String, Value)>> = None;
    for threads in [1, 8] {
        let at = dir.path().join(format!("p{threads}")).join("board");
        copy_dir(&built, &at);
        git(&at, &["init", "-q"]);
        ryueda(&at, threads, &["pdm", "init"]);
        let files = ryueda::session::current(&at).unwrap();
        let b = ryueda::id::Id::parse(buck_board::BOARD, "part").unwrap();
        let d = ryueda::id::Id::parse("supply", "part").unwrap();
        let pins = ryueda::pin::Pins::default();
        let mut dry = ryueda(&at, threads, &["release", "propose", "supply", "--dry-run"]);
        if let Some(o) = dry.as_object_mut() {
            o.remove("supply");
        }
        let got = vec![
            (
                "pdm.buck.board.content".to_owned(),
                Value::String(<ryueda::Eda as Product>::content(&files, &b).unwrap()),
            ),
            (
                "pdm.buck.board.design_content".to_owned(),
                Value::String(<ryueda::Eda as Product>::content(&files, &d).unwrap()),
            ),
            (
                "pdm.buck.board.readiness".to_owned(),
                dry["parts"][0]["problems"].clone(),
            ),
            (
                "pdm.buck.board.bom".to_owned(),
                ryueda(&at, threads, &["bom"]),
            ),
            (
                "pdm.buck.board.results".to_owned(),
                serde_json::json!({
                    "board": ryueda::pdm::release::results(&at, &files, &b, &pins).unwrap(),
                    "design": ryueda::pdm::release::results(&at, &files, &d, &pins).unwrap(),
                }),
            ),
        ];
        match &first {
            None => first = Some(got),
            Some(f) => assert_eq!(&got, f, "one thread and eight"),
        }
    }
    for (name, v) in first.unwrap() {
        golden.json(&name, &v);
    }
    golden.finish();
}

/// A package file's bytes with what names this build or a commit taken
/// out: ryueda's commit as `COMMIT`, every 40-hex commit as `-`, and the
/// version as `export_hash` takes it (a record names the build that made
/// it, so official commits differ between builds).
fn package_hash(path: &str, bytes: &[u8]) -> String {
    if path.ends_with(".png") || path.ends_with(".pdf") {
        return blake3::hash(bytes).to_hex()[..32].to_owned();
    }
    let text = String::from_utf8_lossy(bytes).replace(env!("RYUEDA_COMMIT"), "COMMIT");
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_hexdigit() && c.is_ascii_lowercase() || c.is_ascii_digit() {
            run.push(c);
            continue;
        }
        out.push_str(if run.len() == 40 { "-" } else { &run });
        run.clear();
        out.push(c);
    }
    out.pop();
    let name = path.rsplit('/').next().unwrap_or(path);
    export_hash(name, out.as_bytes())
}

/// The buck's board and design packages (plan 14.E), released in a
/// repository and packaged on one thread and eight: every file but the
/// record hashed by [`package_hash`], and the manifest without its
/// commits, record, build and the hashes of files that name them.
#[test]
fn the_bucks_packages_are_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/buck-package.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    let built = dir.path().join("built");
    make_buck(&built, 1);
    let b = buck_board::BOARD;
    let mut first: Option<Vec<(String, Value)>> = None;
    for threads in [1, 8] {
        let at = dir.path().join(format!("p{threads}")).join("board");
        copy_dir(&built, &at);
        git(&at, &["init", "-q"]);
        ryueda(&at, threads, &["pdm", "init"]);
        ryueda(&at, threads, &["props", "set", b, "number=PCB-0001"]);
        ryueda(&at, threads, &["release", "propose", b]);
        git(&at, &["add", "-A"]);
        git(&at, &["commit", "-q", "-m", "board A"]);
        ryueda(
            &at,
            threads,
            &["props", "set", "supply", "number=PCBA-0001"],
        );
        let list = ryueda(&at, threads, &["libcomp", "list"]);
        for c in list["libcomps"].as_array().unwrap() {
            if c["mpn"].as_str().unwrap_or_default().is_empty() {
                let id = c["id"].as_str().unwrap();
                let mpn = format!("TEST-{id}");
                ryueda(
                    &at,
                    threads,
                    &[
                        "libcomp",
                        "edit",
                        id,
                        "--manufacturer",
                        "Yageo",
                        "--mpn",
                        &mpn,
                    ],
                );
            }
        }
        ryueda(&at, threads, &["release", "propose", "supply"]);
        git(&at, &["add", "-A"]);
        git(&at, &["commit", "-q", "-m", "supply A"]);
        let mut got = Vec::new();
        for (key, part) in [("board", b), ("design", "supply")] {
            let out = at.join("..").join(format!("{key}.zip"));
            ryueda(
                &at,
                threads,
                &["release", "package", part, "--out", out.to_str().unwrap()],
            );
            let zip = std::fs::read(&out).unwrap();
            let (m, files) = ryupdm::package::verify::files(&zip).unwrap();
            let hashes: BTreeMap<String, String> = files
                .iter()
                .filter(|(p, _)| p != ryupdm::package::RECORD)
                .map(|(p, d)| (p.clone(), package_hash(p, d)))
                .collect();
            let mut v = m.to_json();
            for k in ["commit", "content", "record", "project", "built_with"] {
                v[k] = Value::from("-");
            }
            for c in v["children"].as_array_mut().into_iter().flatten() {
                c["project"] = Value::from("-");
            }
            for f in v["files"].as_array_mut().unwrap() {
                f["blake3"] = Value::from("-");
                f["size"] = Value::from("-");
            }
            got.push((
                format!("pdm.buck.package.{key}"),
                serde_json::json!({"manifest": v, "files": hashes}),
            ));
        }
        match &first {
            None => first = Some(got),
            Some(f) => assert_eq!(&got, f, "one thread and eight"),
        }
    }
    for (name, v) in first.unwrap() {
        golden.json(&name, &v);
    }
    golden.finish();
}

/// The buck's board merge (plan 14.C) in a test of its own, so it has a
/// process and nextest's time of its own: in `netlists_and_erc_are_bit_exact`
/// it took that test past its 300 s.
#[test]
fn the_bucks_board_merge_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/buck-merge.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    buck_merged(&mut golden, &dir.path().join("buck-merged"));
    golden.finish();
}

#[test]
fn netlists_and_erc_are_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/ryueda.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, 1, &["init", "--no-agents-md"]);
    breakout_at(&board);
    for what in ["netlist", "erc"] {
        let one = ryueda(&board, 1, &[what]);
        assert_eq!(ryueda(&board, 8, &[what]), one, "{what}");
        golden.json(&format!("breakout.{what}"), &one);
    }
    pdm(&mut golden, &dir.path().join("pdm").join("board"));
    let made = dir.path().join("generated");
    generated::write(&made, 8, 16);
    let p = ryueda::project::Project::load(&made).unwrap();
    let design = ryueda::id::Id::parse("d", "design").unwrap();
    let run = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| {
                (
                    ryueda::netlist::flatten(&p, &design).unwrap().to_json(),
                    ryueda::erc::erc(&p, None).unwrap(),
                )
            })
    };
    let (netlist, erc) = run(1);
    assert_eq!(run(8), (netlist.clone(), erc.clone()));
    golden.json("generated.netlist", &netlist);
    golden.json("generated.erc", &erc);
    // Schematics: the breakout laid out, then the RP2040 board and the
    // rest of the corpus, each one thread and eight; their layout files,
    // SVG, descriptions, stacked layers and PDFs.
    schematic(&mut golden, &board, "breakout");
    styled(&mut golden, &board);
    compared(&mut golden, &board);
    let repo = dir.path().join("merge");
    std::fs::create_dir_all(&repo).unwrap();
    merged(&mut golden, &repo);
    let repo = dir.path().join("clashes").join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    clashes(&mut golden, &repo);
    let pico = dir.path().join("pico");
    std::fs::create_dir_all(&pico).unwrap();
    ryueda(&pico, 1, &["init", "--no-agents-md"]);
    for args in rp2040::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&pico, 1, &args);
    }
    schematic(&mut golden, &pico, "rp2040");
    // The buck supply, the front end (two stacks) and the Ethernet PHY
    // (a stack of status LEDs).
    for (name, script) in [
        ("buck", buck::script()),
        ("frontend", frontend::script()),
        ("ethernet", ethernet::script()),
    ] {
        let at = dir.path().join(name);
        std::fs::create_dir_all(&at).unwrap();
        ryueda(&at, 1, &["init", "--no-agents-md"]);
        for args in script {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&at, 1, &args);
        }
        schematic(&mut golden, &at, name);
        if name == "buck" {
            golden.json("pdm.buck.bom", &ryueda(&at, 1, &["bom"]));
        }
    }
    // Part data (design 347): library searches over a seeded library, and
    // the identification findings of a design placing some of it, one
    // thread and eight.
    let lib = dir.path().join("parts");
    parts::write(&lib, 200, true);
    for (name, args) in [
        (
            "parts.search.capacitor",
            vec![
                "parts",
                "search",
                "capacitor",
                "capacitance=100nF",
                "voltage_rating>=16V",
                "package=0402",
            ],
        ),
        (
            "parts.search.resistor",
            vec![
                "parts",
                "search",
                "resistor",
                "resistance<=10 kOhm",
                "tolerance<=5%",
                "--limit",
                "50",
            ],
        ),
        (
            "parts.search.like",
            vec!["parts", "search", "--like", "p00001"],
        ),
    ] {
        let one = ryueda(&lib, 1, &args);
        assert_eq!(ryueda(&lib, 8, &args), one, "{name}");
        assert!(
            !one["results"].as_array().unwrap().is_empty(),
            "{name}: {one}"
        );
        golden.json(name, &one);
    }
    let one = ryueda(&lib, 1, &["erc"]);
    assert_eq!(ryueda(&lib, 8, &["erc"]), one);
    let codes: Vec<&str> = one["designs"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["code"].as_str())
        .filter(|c| c.starts_with("part_"))
        .collect();
    assert!(
        codes.contains(&"part_unidentified") && codes.contains(&"part_unsourced"),
        "{one}"
    );
    golden.json("parts.erc", &one);
    // The catalogue (design 347): a catalogue of the seeded library's
    // offers, written by us as a synced index, searched, shown and judged
    // for supply, one thread and eight.
    let cache = dir.path().join("catalogue");
    let parts_list = parts::lcsc_parts(200);
    let refs: Vec<(&str, &str, u64, bool)> = parts_list
        .iter()
        .map(|(k, m, s, b)| (k.as_str(), m.as_str(), *s, *b))
        .collect();
    ryueda_parts::jlc::testing::catalogue_of(
        &cache.join("parts").join("jlc"),
        &refs,
        1_793_964_810,
    );
    let cache_text = cache.to_str().unwrap().to_owned();
    let env = [
        ("RYUEDA_CACHE_DIR", cache_text.as_str()),
        ("RYUEDA_NOW", "1793964810"),
    ];
    for (name, args) in [
        (
            "parts.jlc.search",
            vec![
                "parts", "search", "resistor", "--in", "jlc", "--stock", "100", "--limit", "30",
            ],
        ),
        ("parts.jlc.show", vec!["parts", "show", "lcsc:C10007"]),
        ("parts.jlc.sources", vec!["parts", "sources"]),
    ] {
        let mut one = ryueda_env(&lib, 1, &args, &env);
        assert_eq!(ryueda_env(&lib, 8, &args, &env), one, "{name}");
        if one.get("cache").is_some() {
            one["cache"] = Value::from("<cache>");
        }
        golden.json(name, &one);
    }
    // #1593: a part made in one call (a dry run) from the jlc fixture
    // catalogue and the fixture KiCad as an install, one thread and eight;
    // nothing is fetched.
    let made_cache = dir.path().join("made-cache");
    ryueda_parts::jlc::sync::sync(
        &ryueda_parts::jlc::testing::fake("2026-11-06T11:33:30+00:00"),
        ryueda_parts::jlc::testing::BASE,
        &made_cache.join("parts").join("jlc"),
        1_793_964_810,
        &Default::default(),
        &mut |_, _, _| Ok(()),
    )
    .unwrap();
    let kicad_lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib");
    let made_env = [
        ("RYUEDA_CACHE_DIR", made_cache.to_str().unwrap()),
        ("RYUEDA_NOW", "1793964810"),
        (
            ryueda_parts::kicad::INSTALLS_VAR,
            kicad_lib.to_str().unwrap(),
        ),
    ];
    let args = [
        "libcomp",
        "create",
        "ldo",
        "--from",
        "lcsc:C5446",
        "--dry-run",
    ];
    let one = ryueda_env(&lib, 1, &args, &made_env);
    assert_eq!(
        ryueda_env(&lib, 8, &args, &made_env),
        one,
        "parts.libcomp.from_lcsc"
    );
    assert_eq!(one["made"]["symbol"]["from"], "kicad", "{one}");
    assert_eq!(one["dry_run"], true);
    // No path of this machine's is in it.
    assert!(
        !one.to_string().contains(kicad_lib.to_str().unwrap()),
        "{one}"
    );
    golden.json("parts.libcomp.from_lcsc", &one);
    // DigiKey (6.C): our fixtures' products as records, at a fixed time.
    let records: Vec<Value> = [
        ryueda_parts::digikey::testing::CAP,
        ryueda_parts::digikey::testing::LDO,
    ]
    .into_iter()
    .map(|f| {
        let p = ryueda_parts::digikey::testing::product(f);
        serde_json::to_value(ryueda_parts::digikey::record::record(
            &p,
            None,
            1_793_964_810,
        ))
        .unwrap()
    })
    .collect();
    golden.json("parts.digikey.records", &Value::from(records));
    std::fs::write(
        lib.join("parts.json"),
        "{\"assembly\": \"jlcpcb\", \"build_quantity\": 3, \"format\": 1, \"kind\": \"ryueda.parts\"}\n",
    )
    .unwrap();
    let report = |threads| {
        let v = ryueda_out(&lib, threads, &["check"], &env);
        v["result"]["supply"].clone()
    };
    let supply = report(1);
    assert_eq!(report(8), supply);
    let codes: Vec<&str> = supply
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["code"].as_str())
        .collect();
    for c in ["part_out_of_stock", "part_extended", "parts_mismatch"] {
        assert!(codes.contains(&c), "{c}: {supply}");
    }
    golden.json("parts.supply", &supply);
    let one = kicad_library(1);
    assert_eq!(kicad_library(8), one);
    golden.json("kicad.library", &one);
    // KiCad's Sim.* fields imported with their SPICE files (ryueda 12.A):
    // every file written and `sim model check`'s answer.
    let one = kicad_sim(1);
    assert_eq!(kicad_sim(8), one);
    golden.json("kicad.sim", &one);
    // A KiCad project imported (design 1145): the answer, every file it
    // wrote and the design's netlist, the same on one thread and eight.
    let one = kicad_project(1);
    assert_eq!(kicad_project(8), one);
    for (k, v) in one.as_object().unwrap() {
        golden.json(&format!("import.kicad.project.{k}"), v);
    }
    // Every template's file under the built-in standards, both shapes (plan
    // 2.D): the standards' own drawings, byte for byte.
    let mut templates = serde_json::Map::new();
    for shapes in ["ansi", "iec"] {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t");
        std::fs::create_dir_all(&p).unwrap();
        ryueda(&p, 1, &["init", "--no-agents-md"]);
        ryueda(
            &p,
            1,
            &["standards", "set", &format!("{{\"shapes\": \"{shapes}\"}}")],
        );
        for class in ["resistor", "capacitor", "inductor", "diode", "led"] {
            ryueda(&p, 1, &["symbol", "create", class, "--template", class]);
        }
        ryueda(
            &p,
            1,
            &[
                "symbol",
                "create",
                "mcu",
                "--template",
                "ic",
                "--pins",
                MCU_PINS,
            ],
        );
        ryueda(
            &p,
            1,
            &[
                "symbol",
                "create",
                "opamp",
                "--template",
                "opamp",
                "--units",
                "2",
                "--pins",
                OPAMP_PINS,
            ],
        );
        let mut files: Vec<_> = std::fs::read_dir(p.join("library/symbols"))
            .unwrap()
            .map(|f| f.unwrap().path())
            .collect();
        files.sort();
        for f in files {
            templates.insert(
                format!("{shapes}/{}", f.file_name().unwrap().to_string_lossy()),
                std::fs::read_to_string(&f).unwrap().into(),
            );
        }
    }
    golden.json("symbols.templates", &Value::Object(templates));
    // The committed KiCad test library, imported and judged.
    let one = kicad_lint(1);
    assert_eq!(kicad_lint(8), one);
    golden.json("symbols.lint", &one);
    golden.finish();
}

/// ryueda 16.D: the breakout with its copper and SMT pad rules set, and a
/// stub with a sharp join and a corner entry put on it by command. Its
/// DRC holds `copper_acute_angle`, `copper_antenna` and `smd_entry`.
fn copper(golden: &mut Golden, at: &Path) {
    let id = breakout_board::BOARD;
    let mut first: Option<Value> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        for args in [
            &[
                "board",
                "rules",
                "set",
                id,
                "acute_angle_min=75",
                "layer_pairs=top:bottom",
                "smd_entry.corners=forbid",
                "smd_to_plane_max=1.5mm",
            ][..],
            &[
                "board", "track", "add", id, "--net", "sda", "--layer", "top", "--path", "7.7,8.5",
                "5.8,8.5", "6.5,9.0", "--id", "cu_stub",
            ][..],
            &[
                "board",
                "track",
                "add",
                id,
                "--net",
                "rail:v3v3",
                "--layer",
                "top",
                "--path",
                "6.3,4.17",
                "R2/2",
                "--id",
                "cu_corner",
            ][..],
        ] {
            ryueda(&board, threads, args);
        }
        let mut drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        if let Some(o) = drc["result"].as_object_mut() {
            o.remove("revision");
        }
        if let Some(o) = drc["error"]["details"]["report"].as_object_mut() {
            o.remove("revision");
        }
        match &first {
            None => first = Some(drc),
            Some(one) => assert_eq!(&drc, one, "one thread and eight"),
        }
    }
    let drc = first.unwrap();
    let mut codes: Vec<&str> = drc["result"]["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{drc}"))
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    codes.sort_unstable();
    assert_eq!(
        codes,
        [
            "copper_acute_angle",
            "copper_antenna",
            "copper_antenna",
            "drc_connect_off_centre",
            "smd_entry"
        ],
        "{drc}"
    );
    golden.json("board.copper.drc", &drc);
}

/// ryueda 16.E's placement and assembly checks on the breakout: a part
/// class, a scoped orientation, a side, spacing, two rooms and a via under
/// a part, one of each new finding, its rules file, rooms and DRC the same
/// on one thread and eight; then its resistors made bridged solder jumpers,
/// and the netlist that ties their nets.
fn dfa(golden: &mut Golden, at: &Path) {
    use serde_json::json;
    let id = breakout_board::BOARD;
    let mut first: Option<(Value, Value, Value, Value)> = None;
    for threads in [1, 8] {
        let board = at.join(format!("t{threads}")).join("board");
        std::fs::create_dir_all(&board).unwrap();
        ryueda(&board, 1, &["init", "--no-agents-md"]);
        breakout_at(&board);
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        // A part class (no command writes one yet: the rules file holds it).
        let rules_path = board.join(format!("boards/{id}/rules.json"));
        let mut rules: Value = std::fs::read_to_string(&rules_path)
            .ok()
            .map(|t| serde_json::from_str(&t).unwrap())
            .unwrap_or_else(|| json!({"format": 1, "kind": "ryueda.board-rules", "defaults": {}}));
        rules["part_classes"] = json!({"passives": {"footprint": "r_0402"}});
        rules["format"] = json!(ryueda::conn::format_of("ryueda.board-rules", &rules).max(3));
        std::fs::write(&rules_path, ryueda::canonical::to_string(&rules)).unwrap();
        for args in [
            &["board", "rules", "set", id, "component_spacing=0.6mm"][..],
            &[
                "board",
                "rules",
                "add",
                id,
                "upright",
                "--scope",
                r#"{"part_class":"passives"}"#,
                "--priority",
                "10",
                "orientations=0,180",
            ][..],
            &[
                "board",
                "rules",
                "add",
                id,
                "u1-bottom",
                "--scope",
                r#"{"part":"U1"}"#,
                "--priority",
                "11",
                "sides=bottom",
            ][..],
            // R2 belongs in a room it isn't in; a strict room round R1 lets
            // in only U*.
            &[
                "board",
                "room",
                "add",
                id,
                "--rect",
                "0.5,0.5,1.5,1.5",
                "--parts",
                r#"{"part":"R2"}"#,
                "--id",
                "away",
            ][..],
            &[
                "board",
                "room",
                "add",
                id,
                "--rect",
                "8,7,10,8.6",
                "--parts",
                r#"{"part":"U*"}"#,
                "--strict",
                "--id",
                "strict",
            ][..],
            // An SDA via in the middle of U2, which has no SDA pad.
            &[
                "board",
                "via",
                "add",
                id,
                "--net",
                "sda",
                "--at",
                "7,2",
                "--id",
                "dfa_under",
            ][..],
        ] {
            ryueda(&board, threads, args);
        }
        let rules = ryueda(&board, threads, &["board", "rules", "show", id]);
        let rooms: Value = ["away", "strict"]
            .iter()
            .map(|r| {
                let t = std::fs::read_to_string(board.join(format!("boards/{id}/rooms/{r}.json")))
                    .unwrap();
                serde_json::from_str::<Value>(&t).unwrap()
            })
            .collect();
        let mut drc = ryueda_out(&board, threads, &["board", "drc", id], &[]);
        if let Some(o) = drc["result"].as_object_mut() {
            o.remove("revision");
        }
        if let Some(o) = drc["error"]["details"]["report"].as_object_mut() {
            o.remove("revision");
        }
        // Its resistors made bridged solder jumpers: the netlist ties their
        // nets.
        ryueda(
            &board,
            threads,
            &[
                "libcomp",
                "edit",
                "r_4k7",
                "--category",
                "jumper",
                "--jumper",
                r#"{"kind":"solder","default":"bridged"}"#,
            ],
        );
        let netlist = ryueda(&board, threads, &["netlist", "board"]);
        let got = (rules, rooms, drc, netlist);
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (rules, rooms, drc, netlist) = first.unwrap();
    let report = if drc["ok"] == true {
        &drc["result"]
    } else {
        &drc["error"]["details"]["report"]
    };
    let mut codes: Vec<&str> = report["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{drc}"))
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    codes.sort_unstable();
    codes.dedup();
    for code in [
        "drc_component_spacing",
        "drc_under_part",
        "placement_orientation",
        "placement_side",
        "room_intruder",
        "room_outside",
    ] {
        assert!(codes.contains(&code), "{code}: {drc}");
    }
    assert!(netlist.to_string().contains("ties"), "{netlist}");
    golden.json("board.dfa.rules", &rules);
    golden.json("board.dfa.rooms", &rooms);
    golden.json("board.dfa.drc", &drc);
    golden.json("board.dfa.netlist", &netlist);
}

/// The boards' goldens (ryueda 5 to 8): the breakout's and the four-layer
/// board's, rules, placement, pours, routes, impedance, pairs and lengths,
/// footprints and the notch. In a test of their own (#1301): in
/// `netlists_and_erc_are_bit_exact` they took that test to 264-281 s,
/// past nextest's 300 s on macOS and Windows' 45-minute shard.
#[test]
fn the_dogfood_board_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/dogfood.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    dogfood_faults(&mut golden, dir.path());
    golden.finish();
}

#[test]
fn the_boards_are_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/boards.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    boards(&mut golden, &dir.path().join("boards"));
    four_layers(&mut golden, &dir.path().join("four"));
    notch_board(&mut golden, &dir.path().join("notch"));
    rules(&mut golden, &dir.path().join("rules"));
    silk(&mut golden, &dir.path().join("silk"));
    batch(&mut golden, &dir.path().join("batch"));
    placed(&mut golden, &dir.path().join("place"));
    pours(&mut golden, &dir.path().join("pours"));
    copper(&mut golden, &dir.path().join("copper"));
    dfa(&mut golden, &dir.path().join("dfa"));
    routes(&mut golden, &dir.path().join("routes"));
    impedance_grid(&mut golden);
    pairs_and_lengths(&mut golden, &dir.path().join("pairs"));
    route_rules(&mut golden, &dir.path().join("route_rules"));
    testpoints(&mut golden, &dir.path().join("testpoints"));
    footprint_section(&mut golden, &dir.path().join("footprints"));
    golden.finish();
}

/// The enclosure round's board (ryueda 9.D), in a test of its own
/// (#1301's split): it writes ryucad's `tests/data/pcba/enclosure/`.
#[test]
fn the_enclosure_board_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/enclosure.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    enclosure_board(&mut golden, &dir.path().join("enclosure"));
    golden.finish();
}

/// ryueda 20.A's probe for #999: eight AP2112K-3.3 regulators in
/// SOT-23-5 (LCSC C51118), four on top and four on the bottom at 0, 90,
/// 180 and 270 degrees, each labelled on its side's silk with its
/// designator and angle and a dot beside pin 1, exported in JLC's form.
/// Its Gerbers, drills and JLC BOM and CPL are written to
/// `tests/data/jlc/bottom-probe/` under UPDATE_GOLDEN (what is uploaded to
/// JLC's placement viewer, never ordered) and held to it otherwise; its
/// CPL is the golden line `board.probe.cpl`.
fn bottom_probe(golden: &mut Golden, at: &Path) {
    use serde_json::json;
    let board = at.join("probe");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, 1, &["init", "--no-agents-md"]);
    // The breakout's library alone: its design would take U1 and U2.
    for (path, text) in breakout::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::library() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&board, 1, &args);
    }
    ryueda(&board, 1, &["block", "create", "Probe", "--id", "probe"]);
    for i in 1..=8 {
        let id = format!("u{i}");
        ryueda(
            &board,
            1,
            &["component", "add", "probe", "--of", "ap2112k", "--id", &id],
        );
    }
    ryueda(
        &board,
        1,
        &[
            "design", "create", "Probe", "--root", "probe", "--id", "probe",
        ],
    );
    ryueda(&board, 1, &["annotate", "probe"]);
    ryueda(
        &board,
        1,
        &[
            "board", "create", "--design", "probe", "--rect", "40,30", "probe", "--id", "probe",
        ],
    );
    // Pin 1's pad is at (-1.14, 0.95) mm in the footprint; its dot 1.1 mm
    // further out (16.B: at 0.9 mm it was 70 µm from the pad's opening,
    // under the 150 µm silk rule). A bottom part is mirrored about its own
    // y axis first.
    let turn = |(x, y): (f64, f64), deg: i64| match deg {
        0 => (x, y),
        90 => (-y, x),
        180 => (-x, -y),
        _ => (y, -x),
    };
    let mut places = Vec::new();
    let mut drawings = Vec::new();
    for (k, angle) in [0i64, 90, 180, 270].into_iter().enumerate() {
        let x = 8.0 + 8.0 * k as f64;
        for (n, y, side, layer, mirror) in [
            (k + 1, 20.0, "top", "silk.top", 1.0),
            (k + 5, 8.0, "bottom", "silk.bottom", -1.0),
        ] {
            let mut op = json!({"ref": format!("U{n}"), "at": [format!("{x}"), format!("{y}")],
                                "rotation": angle.to_string()});
            if side == "bottom" {
                op["side"] = json!("bottom");
            }
            places.push(op);
            let (dx, dy) = turn((-2.24 * mirror, 0.95), angle);
            drawings.push(json!({"layer": layer, "type": "circle",
                "center": [format!("{}mm", x + dx), format!("{}mm", y + dy)],
                "radius_nm": 250_000, "width_nm": 100_000, "fill": true}));
            let label = format!("U{n} {angle}");
            let at = format!("{x},{}", if side == "top" { y + 5.0 } else { y - 5.0 });
            ryueda(
                &board,
                1,
                &[
                    "board", "text", "add", "probe", "--layer", layer, "--at", &at, "--text",
                    &label,
                ],
            );
        }
    }
    ryueda(
        &board,
        1,
        &[
            "board",
            "place",
            "probe",
            "--ops",
            &serde_json::to_string(&places).unwrap(),
        ],
    );
    ryueda(
        &board,
        1,
        &[
            "board",
            "drawing",
            "add",
            "probe",
            "--ops",
            &serde_json::to_string(&drawings).unwrap(),
        ],
    );
    let out = board.join("out");
    ryueda(&board, 1, &["board", "export", "probe", "--out", "out"]);
    let keep = |n: &str| {
        !n.ends_with("manifest.json") && !n.ends_with("-bom.csv") && !n.ends_with("-pos.csv")
    };
    let mut files: Vec<(String, String)> = std::fs::read_dir(&out)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| keep(n))
        .map(|n| {
            let t = unstamped(std::fs::read_to_string(out.join(&n)).unwrap());
            (n, t)
        })
        .collect();
    files.sort();
    let cpl = &files
        .iter()
        .find(|(n, _)| n.ends_with("-pos-jlc.csv"))
        .expect("JLC's CPL")
        .1;
    golden.json("board.probe.cpl", &Value::String(cpl.clone()));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/jlc/bottom-probe");
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    if update {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
    }
    for (n, t) in &files {
        let p = dir.join(n);
        if update {
            std::fs::write(&p, t).unwrap();
        } else {
            assert_eq!(
                &std::fs::read_to_string(&p).unwrap_or_default(),
                t,
                "{} is stale: UPDATE_GOLDEN=1 cargo test -p ryueda --test determinism the_bottom_probe",
                p.display()
            );
        }
    }
    let held = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    assert_eq!(held, files.len(), "{} holds other files", dir.display());
}

/// [`bottom_probe`] in a test of its own (ryueda 20.A, #999).
#[test]
fn the_bottom_probe_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/probe.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    bottom_probe(&mut golden, dir.path());
    golden.finish();
}

/// ryueda 20.A's second probe for #999, after the first showed that JLC's
/// SOT-23-5 model needs a turn of its own on both sides: eight red LEDs in
/// 0603 (LCSC C2286, KT-0603R; pad 1 the cathode on the left, as KiCad's
/// `LED_0603_1608Metric`) and eight NE555DR in SOIC-8 (LCSC C7593; pin 1
/// top left, as KiCad's `SOIC-8_3.9x4.9mm_P1.27mm`), four of each on top
/// and four on the bottom at 0, 90, 180 and 270 degrees, labelled and
/// dotted like the first. Its files are written to
/// `tests/data/jlc/polar-probe/` under UPDATE_GOLDEN and held otherwise;
/// its CPL is the golden line `board.polar.cpl`.
fn polar_probe(golden: &mut Golden, at: &Path) {
    use serde_json::json;
    let board = at.join("polar");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, 1, &["init", "--no-agents-md"]);
    let footprints = [
        (
            "led_0603",
            breakout::footprint(
                "LED_0603_1608Metric",
                &[("1", -788, 0, 875, 950), ("2", 788, 0, 875, 950)],
                None,
            ),
        ),
        (
            "soic8",
            breakout::footprint(
                "SOIC-8_3.9x4.9mm_P1.27mm",
                &[
                    ("1", -2_475, 1_905, 1_950, 600),
                    ("2", -2_475, 635, 1_950, 600),
                    ("3", -2_475, -635, 1_950, 600),
                    ("4", -2_475, -1_905, 1_950, 600),
                    ("5", 2_475, -1_905, 1_950, 600),
                    ("6", 2_475, -635, 1_950, 600),
                    ("7", 2_475, 635, 1_950, 600),
                    ("8", 2_475, 1_905, 1_950, 600),
                ],
                None,
            ),
        ),
    ];
    for (id, text) in &footprints {
        let at = board.join(format!("library/footprints/{id}.json"));
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let led = draw::ops(vec![
        draw::pin(&("1", "K", "passive", 0.0, -3.81, "down", 1.27)),
        draw::pin(&("2", "A", "passive", 0.0, 3.81, "up", 1.27)),
        draw::rect(-1.27, 2.54, 1.27, -2.54, "none"),
    ]);
    let (pins, h, wide) = draw::sides(
        &[
            ("2", "TRIG", "input"),
            ("6", "THR", "input"),
            ("4", "R", "input"),
            ("5", "CV", "input"),
        ],
        &[("3", "Q", "output"), ("7", "DIS", "output")],
        &[("8", "VCC", "power_in")],
        &[("1", "GND", "power_in")],
        10.16,
    );
    let timer = draw::ic(wide, h, &pins);
    for args in [
        vec!["symbol", "create", "LED", "--id", "led", "--ops", &led],
        vec![
            "symbol", "create", "NE555", "--id", "ne555", "--ops", &timer,
        ],
        vec![
            "libcomp",
            "create",
            "LED red",
            "--id",
            "led_red",
            "--symbol",
            "led",
            "--prefix",
            "D",
            "--value",
            "red",
            "--footprint",
            "led_0603",
            "--mpn",
            "KT-0603R",
            "--offer",
            "LCSC=C2286",
        ],
        vec![
            "libcomp",
            "create",
            "NE555DR",
            "--id",
            "ne555dr",
            "--symbol",
            "ne555",
            "--prefix",
            "U",
            "--value",
            "NE555",
            "--footprint",
            "soic8",
            "--mpn",
            "NE555DR",
            "--offer",
            "LCSC=C7593",
        ],
        vec!["block", "create", "Polar", "--id", "polar"],
    ] {
        ryueda(&board, 1, &args);
    }
    for (prefix, of) in [("d", "led_red"), ("u", "ne555dr")] {
        for i in 1..=8 {
            let id = format!("{prefix}{i}");
            ryueda(
                &board,
                1,
                &["component", "add", "polar", "--of", of, "--id", &id],
            );
        }
    }
    ryueda(
        &board,
        1,
        &[
            "design", "create", "Polar", "--root", "polar", "--id", "polar",
        ],
    );
    ryueda(&board, 1, &["annotate", "polar"]);
    ryueda(
        &board,
        1,
        &[
            "board", "create", "--design", "polar", "--rect", "40,56", "polar", "--id", "polar",
        ],
    );
    // Each package's pin-1 dot, 0.5 mm beyond its pad, in the footprint;
    // a bottom part is mirrored about its own y axis first.
    let turn = |(x, y): (f64, f64), deg: i64| match deg {
        0 => (x, y),
        90 => (-y, x),
        180 => (-x, -y),
        _ => (y, -x),
    };
    let mut places = Vec::new();
    let mut drawings = Vec::new();
    for (k, angle) in [0i64, 90, 180, 270].into_iter().enumerate() {
        let x = 8.0 + 8.0 * k as f64;
        // (designator, y, side, silk, mirror, pin-1 dot, label offset)
        for (r, y, side, layer, mirror, dot, label) in [
            (
                format!("D{}", k + 1),
                46.0,
                "top",
                "silk.top",
                1.0,
                (-1.75, 0.0),
                5.0,
            ),
            (
                format!("U{}", k + 1),
                33.0,
                "top",
                "silk.top",
                1.0,
                (-3.95, 1.905),
                6.0,
            ),
            (
                format!("U{}", k + 5),
                21.0,
                "bottom",
                "silk.bottom",
                -1.0,
                (-3.95, 1.905),
                -6.0,
            ),
            (
                format!("D{}", k + 5),
                8.0,
                "bottom",
                "silk.bottom",
                -1.0,
                (-1.75, 0.0),
                -5.0,
            ),
        ] {
            let mut op = json!({"ref": r, "at": [format!("{x}"), format!("{y}")],
                                "rotation": angle.to_string()});
            if side == "bottom" {
                op["side"] = json!("bottom");
            }
            places.push(op);
            let (dx, dy) = turn((dot.0 * mirror, dot.1), angle);
            drawings.push(json!({"layer": layer, "type": "circle",
                "center": [format!("{}mm", x + dx), format!("{}mm", y + dy)],
                "radius_nm": 250_000, "width_nm": 100_000, "fill": true}));
            let text = format!("{r} {angle}");
            let at = format!("{x},{}", y + label);
            ryueda(
                &board,
                1,
                &[
                    "board", "text", "add", "polar", "--layer", layer, "--at", &at, "--text", &text,
                ],
            );
        }
    }
    ryueda(
        &board,
        1,
        &[
            "board",
            "place",
            "polar",
            "--ops",
            &serde_json::to_string(&places).unwrap(),
        ],
    );
    ryueda(
        &board,
        1,
        &[
            "board",
            "drawing",
            "add",
            "polar",
            "--ops",
            &serde_json::to_string(&drawings).unwrap(),
        ],
    );
    let out = board.join("out");
    ryueda(&board, 1, &["board", "export", "polar", "--out", "out"]);
    let keep = |n: &str| {
        !n.ends_with("manifest.json") && !n.ends_with("-bom.csv") && !n.ends_with("-pos.csv")
    };
    let mut files: Vec<(String, String)> = std::fs::read_dir(&out)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| keep(n))
        .map(|n| {
            let t = unstamped(std::fs::read_to_string(out.join(&n)).unwrap());
            (n, t)
        })
        .collect();
    files.sort();
    let cpl = &files
        .iter()
        .find(|(n, _)| n.ends_with("-pos-jlc.csv"))
        .expect("JLC's CPL")
        .1;
    golden.json("board.polar.cpl", &Value::String(cpl.clone()));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/jlc/polar-probe");
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    if update {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
    }
    for (n, t) in &files {
        let p = dir.join(n);
        if update {
            std::fs::write(&p, t).unwrap();
        } else {
            assert_eq!(
                &std::fs::read_to_string(&p).unwrap_or_default(),
                t,
                "{} is stale: UPDATE_GOLDEN=1 cargo test -p ryueda --test determinism the_polar_probe",
                p.display()
            );
        }
    }
    let held = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    assert_eq!(held, files.len(), "{} holds other files", dir.display());
}

/// [`polar_probe`] in a test of its own (ryueda 20.A, #999).
#[test]
fn the_polar_probe_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/polar.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    polar_probe(&mut golden, dir.path());
    golden.finish();
}

/// The buck's board (ryueda 7.G), its PCBA (9.B) and its envelope (9.C),
/// in a test of their own (#1301): `buck_mcad` and `buck_envelope` read
/// the board `buck_board` built.
#[test]
fn the_buck_board_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/buck.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    buck_board(&mut golden, &dir.path().join("buck"));
    buck_mcad(&mut golden, &dir.path().join("buck"));
    buck_envelope(&mut golden, &dir.path().join("buck"));
    buck_queries(&mut golden, &dir.path().join("buck"));
    buck_search(&mut golden, &dir.path().join("buck"));
    buck_custom_lint(&mut golden, &dir.path().join("buck"));
    buck_documents(&mut golden, &dir.path().join("buck"));
    buck_library(&mut golden, &dir.path().join("buck"));
    golden.finish();
}

/// The buck's board diffed and compared (ryueda 14.B), in a test of its
/// own (#1301).
#[test]
fn the_bucks_board_diff_is_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/buck-diff.txt"
    ));
    let dir = tempfile::tempdir().unwrap();
    buck_diffed(&mut golden, &dir.path().join("buck-diffed"));
    golden.finish();
}

/// The Altium fixtures (ryueda 11.C, written by our own writer) imported
/// on `threads` threads: the answer (its revision out, the source folder
/// as `<src>`) and every library file written, by path, each its BLAKE3.
fn altium_library(threads: usize) -> (Value, Value) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    let (sch, pcb, _) = altium_gen::write(&src);
    let root = dir.path().join("a");
    std::fs::create_dir_all(&root).unwrap();
    ryueda(&root, threads, &["init", "--no-agents-md"]);
    let mut a = ryueda(
        &root,
        threads,
        &[
            "import",
            "altium",
            sch.to_str().unwrap(),
            pcb.to_str().unwrap(),
        ],
    );
    a.as_object_mut().unwrap().remove("revision");
    let mut froms = vec![src.to_string_lossy().into_owned()];
    // Windows' canonical form is verbatim (`\\?\C:\Users\runneradmin\…`)
    // and the import may print it without the prefix, while `tempfile`
    // gives the 8.3 form (`C:\Users\RUNNER~1\…`): every spelling goes.
    if let Ok(c) = src.canonicalize() {
        let c = c.to_string_lossy().into_owned();
        if let Some(plain) = c.strip_prefix(r"\\?\UNC\") {
            froms.push(format!(r"\\{plain}"));
        } else if let Some(plain) = c.strip_prefix(r"\\?\") {
            froms.push(plain.to_owned());
        }
        froms.push(c);
    }
    // The longest first, so a canonical form holding the other goes whole.
    froms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    redact(&mut a, &froms);
    let tmp = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(!a.to_string().contains(&tmp), "{a}");
    let mut files = BTreeMap::new();
    let mut stack = vec![root.join("library")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = ryueda::source::relative(&root, &path);
                let hash = blake3::hash(&std::fs::read(&path).unwrap())
                    .to_hex()
                    .to_string();
                files.insert(rel, Value::from(hash));
            }
        }
    }
    (a, serde_json::to_value(files).unwrap())
}

/// `v` with every string's mention of the source folder (any of `froms`)
/// as `<src>`, and the path after it in `/`s, so the answer is the same
/// on every platform and in every temporary folder.
fn redact(v: &mut Value, froms: &[String]) {
    match v {
        Value::String(s) => {
            let mut t = s.clone();
            for f in froms {
                t = t.replace(f.as_str(), "<src>");
            }
            if t != *s {
                *s = t.replace('\\', "/");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| redact(v, froms)),
        Value::Object(o) => o.values_mut().for_each(|v| redact(v, froms)),
        _ => {}
    }
}

#[test]
fn altium_libraries_are_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/altium.txt"
    ));
    let one = altium_library(1);
    assert_eq!(altium_library(8), one, "8 threads as one");
    assert_eq!(one.1.as_object().unwrap().len(), 12, "{}", one.1);
    assert_eq!(one.0["refused"], serde_json::json!([]), "{}", one.0);
    golden.json("altium.answer", &one.0);
    golden.json("altium.library", &one.1);
    // The fixture project (ryueda 11.D), one thread and eight alike.
    let one = altium_project(1);
    assert_eq!(altium_project(8), one, "8 threads as one");
    for (k, v) in one.as_object().unwrap() {
        golden.json(&format!("altium.project.{k}"), v);
    }
    golden.finish();
}

/// A circuit's schematic under `name`: laid out on one thread and eight
/// alike, then each block's layout file, its SVG and its description.
fn schematic(golden: &mut Golden, dir: &Path, name: &str) {
    let one = ryueda(dir, 1, &["layout", "--dry-run"]);
    assert_eq!(ryueda(dir, 8, &["layout", "--dry-run"]), one, "{name}");
    ryueda(dir, 1, &["layout"]);
    let blocks: Vec<String> = one["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["block"].as_str().unwrap().to_owned())
        .collect();
    for b in blocks {
        let file = std::fs::read(dir.join(format!("blocks/{b}/layout.json"))).unwrap();
        golden.got.insert(
            format!("schematic.{name}.{b}.layout"),
            blake3::hash(&file).to_hex()[..32].to_owned(),
        );
        ryueda(dir, 1, &["render", "--block", &b, "--out", "x.svg"]);
        let svg = std::fs::read(dir.join("x.svg")).unwrap();
        golden.got.insert(
            format!("schematic.{name}.{b}.svg"),
            blake3::hash(&svg).to_hex()[..32].to_owned(),
        );
        // The dark theme (plan 2.E).
        ryueda(
            dir,
            1,
            &["render", "--block", &b, "--theme", "dark", "--out", "x.svg"],
        );
        let svg = std::fs::read(dir.join("x.svg")).unwrap();
        golden.got.insert(
            format!("schematic.{name}.{b}.dark.svg"),
            blake3::hash(&svg).to_hex()[..32].to_owned(),
        );
        let d = ryueda(dir, 1, &["describe", "--block", &b]);
        golden.json(&format!("schematic.{name}.{b}.describe"), &d);
        // Each sheet as a window draws it (plan 3.B), light and dark,
        // alike on one thread and eight. Its revisions hash the manifest,
        // whose project ID `init` draws at random, so they are left out.
        let first = ryueda(dir, 1, &["scene", "--block", &b]);
        let sheets: Vec<String> = first["sheets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["sheet"].as_str().unwrap().to_owned())
            .collect();
        for s in &sheets {
            for theme in ["light", "dark"] {
                let args = [
                    "scene",
                    "--block",
                    b.as_str(),
                    "--sheet",
                    s.as_str(),
                    "--theme",
                    theme,
                ];
                let mut one = ryueda(dir, 1, &args);
                assert_eq!(ryueda(dir, 8, &args), one, "{name} {b} {s} {theme}");
                let o = one.as_object_mut().unwrap();
                o.remove("revision");
                o.remove("revisions");
                golden.json(&format!("schematic.{name}.{b}.{s}.scene.{theme}"), &one);
            }
        }
        // A stacked block: each layer drawn with its own designators.
        let layers = d["blocks"][0]["layers"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for l in layers {
            let path = l["path"].as_str().unwrap();
            ryueda(
                dir,
                1,
                &["render", "--block", &b, "--layer", path, "--out", "x.svg"],
            );
            let svg = std::fs::read(dir.join("x.svg")).unwrap();
            golden.got.insert(
                format!("schematic.{name}.{b}.{}.svg", path.replace('/', ".")),
                blake3::hash(&svg).to_hex()[..32].to_owned(),
            );
        }
    }
    // The output job's PDF, alike on one thread and eight.
    ryueda(dir, 1, &["output", "--out", "x.pdf"]);
    let pdf = std::fs::read(dir.join("x.pdf")).unwrap();
    ryueda(dir, 8, &["output", "--out", "x.pdf"]);
    assert_eq!(std::fs::read(dir.join("x.pdf")).unwrap(), pdf, "{name}");
    golden.got.insert(
        format!("schematic.{name}.pdf"),
        blake3::hash(&pdf).to_hex()[..32].to_owned(),
    );
    // Each block's first component as the style draws it (plan 2.E).
    for b in &blocks_of(dir) {
        let shown = ryueda(dir, 1, &["block", "show", b]);
        let first = shown["components"]
            .as_array()
            .and_then(|c| c.iter().find_map(|c| c["refdes"].as_str()))
            .map(str::to_owned);
        if let Some(r) = first {
            let e = ryueda(dir, 1, &["style", "explain", &r, "--block", b]);
            golden.json(&format!("schematic.{name}.{b}.explain"), &e);
        }
    }
    // What annotate would number, each order, alike on one thread and
    // eight (plan 2.F); a dry run, so nothing above moves.
    for order in ["down", "across"] {
        let args = ["annotate", "--reset", "all", "--order", order, "--dry-run"];
        let mut a = ryueda(dir, 1, &args);
        assert_eq!(ryueda(dir, 8, &args), a, "{name} {order}");
        // Annotate's revision hashes the project's, which hashes the
        // manifest, whose project ID `init` draws at random (the golden
        // seed is only for objects' IDs): every run has its own.
        a.as_object_mut().unwrap().remove("revision");
        golden.json(&format!("schematic.{name}.annotate.{order}"), &a);
    }
}

/// The blocks a project lays out, by ID.
fn blocks_of(dir: &Path) -> Vec<String> {
    ryueda(dir, 1, &["layout", "--dry-run"])["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["block"].as_str().unwrap().to_owned())
        .collect()
}

/// The breakout styled (plan 2.E): a palette entry, a rule by tag, an
/// override and a tagged part, its layout file, SVG light and dark and
/// PDF under `schematic.breakout.styled.*`.
fn styled(golden: &mut Golden, dir: &Path) {
    let b = blocks_of(dir)[0].clone();
    let shown = ryueda(dir, 1, &["block", "show", &b]);
    let refs: Vec<String> = shown["components"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["refdes"].as_str().map(str::to_owned))
        .collect();
    ryueda(
        dir,
        1,
        &["style", "palette", "set", "brand", "#0055aa/#66aaff"],
    );
    ryueda(
        dir,
        1,
        &[
            "style",
            "rule",
            "add",
            "tag=critical",
            "colour=brand",
            "emphasis=true",
        ],
    );
    ryueda(
        dir,
        1,
        &["tag", &refs[0], "--block", &b, "--add", "critical"],
    );
    ryueda(
        dir,
        1,
        &[
            "style",
            "set",
            &refs[1],
            "line_weight=heavy",
            "dash=true",
            "--block",
            &b,
        ],
    );
    ryueda(dir, 1, &["layout"]);
    let file = std::fs::read(dir.join(format!("blocks/{b}/layout.json"))).unwrap();
    golden.got.insert(
        format!("schematic.breakout.styled.{b}.layout"),
        blake3::hash(&file).to_hex()[..32].to_owned(),
    );
    for theme in ["light", "dark"] {
        ryueda(
            dir,
            1,
            &["render", "--block", &b, "--theme", theme, "--out", "x.svg"],
        );
        let svg = std::fs::read(dir.join("x.svg")).unwrap();
        golden.got.insert(
            format!("schematic.breakout.styled.{b}.{theme}.svg"),
            blake3::hash(&svg).to_hex()[..32].to_owned(),
        );
    }
    ryueda(dir, 1, &["output", "--out", "x.pdf"]);
    let pdf = std::fs::read(dir.join("x.pdf")).unwrap();
    golden.got.insert(
        "schematic.breakout.styled.pdf".to_owned(),
        blake3::hash(&pdf).to_hex()[..32].to_owned(),
    );
}

/// A project our KiCad-format test files are imported into, on `threads`
/// threads: the temporary folder that holds it, and its root.
fn kicad_imported(threads: usize) -> (tempfile::TempDir, std::path::PathBuf) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad");
    let paths = vec![
        data.join("symbols/Ryu_Test.kicad_sym"),
        data.join("footprints/Ryu_Test.pretty"),
    ];
    let opts = ryueda::kicad::import::Options {
        paths,
        models: vec![data.join("3dmodels")],
        ..Default::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("k");
    std::fs::create_dir_all(&root).unwrap();
    // Its own repository, so the install lands there and never in one
    // above the temp folder (#1004).
    assert!(
        ryu_git::git_env::isolated()
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    ryueda::server::init(&root, None, false).unwrap();
    let mut s = ryueda::session::Session::open(&root).unwrap();
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(|| ryueda::kicad::import::import(&mut s, &opts, None))
        .unwrap();
    (dir, root)
}

/// Every file our KiCad-format test files import to, by path, each its
/// BLAKE3, imported on `threads` threads.
fn kicad_library(threads: usize) -> Value {
    let (_dir, root) = kicad_imported(threads);
    let mut files = BTreeMap::new();
    let mut stack = vec![root.join("library")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = ryueda::source::relative(&root, &path);
                let hash = blake3::hash(&std::fs::read(&path).unwrap())
                    .to_hex()
                    .to_string();
                files.insert(rel, Value::from(hash));
            }
        }
    }
    serde_json::to_value(files).unwrap()
}

/// Our Sim test files imported, on `threads` threads: every file written,
/// by path, with its BLAKE3, and `sim model check`'s answer.
fn kicad_sim(threads: usize) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    ryueda(&root, threads, &["init", "--no-agents-md"]);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad");
    ryueda(
        &root,
        threads,
        &[
            "import",
            "kicad",
            data.join("symbols/Ryu_Sim.kicad_sym").to_str().unwrap(),
            "--spice",
            data.join("spice").to_str().unwrap(),
        ],
    );
    let checked = ryueda(&root, threads, &["sim", "model", "check"]);
    let mut files = BTreeMap::new();
    let mut stack = vec![root.join("library")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = ryueda::source::relative(&root, &path);
            let hash = blake3::hash(&std::fs::read(&path).unwrap())
                .to_hex()
                .to_string();
            files.insert(rel, Value::from(hash));
        }
    }
    serde_json::json!({"files": files, "check": checked})
}

/// The demo KiCad project (`tests/data/kicad/project`, ours) imported
/// on `threads` threads: `answer` (its revision out), `files` (every
/// project file it wrote, by path, each its BLAKE3) and `netlist`.
fn kicad_project(threads: usize) -> Value {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad/project");
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    for e in std::fs::read_dir(&data).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), src.join(e.file_name())).unwrap();
    }
    let root = dir.path().join("k");
    std::fs::create_dir_all(&root).unwrap();
    assert!(
        ryu_git::git_env::isolated()
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    ryueda(&root, threads, &["init", "--no-agents-md"]);
    let mut answer = ryueda(
        &root,
        threads,
        &["import", "design", "../src/ryu_demo.kicad_pro"],
    );
    answer.as_object_mut().unwrap().remove("revision");
    let design = answer["design"].as_str().unwrap().to_owned();
    let netlist = ryueda(&root, threads, &["netlist", &design]);
    let board = answer["boards"][0].as_str().unwrap().to_owned();
    // The fixture routes one net: its DRC is its open nets.
    let drc = ryueda_out(&root, threads, &["board", "drc", &board], &[]);
    // The root block's sheet as the formatter drew it over KiCad's
    // places, and the board's top side.
    let rb = ryueda::import::ident::derived("ryu_demo", "block", "/").to_string();
    ryueda(
        &root,
        threads,
        &["render", "--block", &rb, "--out", "../root.png"],
    );
    ryueda(
        &root,
        threads,
        &["board", "render", &board, "--out", "../top.png"],
    );
    let png = |name: &str| {
        blake3::hash(&std::fs::read(dir.path().join(name)).unwrap())
            .to_hex()
            .to_string()
    };
    let mut files = BTreeMap::new();
    let mut stack = vec![root.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let path = e.unwrap().path();
            let rel = ryueda::source::relative(&root, &path);
            // The manifest holds the project's random ID.
            if rel.starts_with(".git") || rel == "ryueda.json" {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else {
                // An import's record names the ryueda that wrote it, which a
                // release stamps (dry run 47574087842): hashed as this
                // workspace's unstamped 0.0.0 wrote it.
                let mut bytes = std::fs::read(&path).unwrap();
                if rel.starts_with("imports/") {
                    let v = env!("CARGO_PKG_VERSION");
                    bytes = String::from_utf8(bytes)
                        .unwrap()
                        .replace(&format!("\"ryueda\": \"{v}\""), "\"ryueda\": \"0.0.0\"")
                        .into_bytes();
                }
                let hash = blake3::hash(&bytes).to_hex().to_string();
                files.insert(rel, Value::from(hash));
            }
        }
    }
    serde_json::json!({
        "answer": answer,
        "files": files,
        "netlist": netlist,
        "board.drc": drc,
        "root.png": png("root.png"),
        "board.top.png": png("top.png"),
    })
}

/// The Altium fixture project (ryueda 11.D, written by our own writer)
/// imported on `threads` threads: the answer, every file written, the
/// netlist, the board's DRC, and the root sheet's and board's renders.
fn altium_project(threads: usize) -> Value {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/altium/project");
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    for e in std::fs::read_dir(&data).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), src.join(e.file_name())).unwrap();
    }
    let root = dir.path().join("a");
    std::fs::create_dir_all(&root).unwrap();
    assert!(
        ryu_git::git_env::isolated()
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    ryueda(&root, threads, &["init", "--no-agents-md"]);
    let mut answer = ryueda(&root, threads, &["import", "design", "../src/gen.PrjPcb"]);
    answer.as_object_mut().unwrap().remove("revision");
    let design = answer["design"].as_str().unwrap().to_owned();
    let netlist = ryueda(&root, threads, &["netlist", &design]);
    let board = answer["boards"][0].as_str().unwrap().to_owned();
    let drc = ryueda_out(&root, threads, &["board", "drc", &board], &[]);
    let rb = ryueda::import::ident::derived("gen", "block", "/").to_string();
    ryueda(
        &root,
        threads,
        &["render", "--block", &rb, "--out", "../root.png"],
    );
    ryueda(
        &root,
        threads,
        &["board", "render", &board, "--out", "../top.png"],
    );
    let png = |name: &str| {
        blake3::hash(&std::fs::read(dir.path().join(name)).unwrap())
            .to_hex()
            .to_string()
    };
    let mut files = BTreeMap::new();
    let mut stack = vec![root.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let path = e.unwrap().path();
            let rel = ryueda::source::relative(&root, &path);
            if rel.starts_with(".git") || rel == "ryueda.json" {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else {
                // The import's record names the ryueda that wrote it, which
                // a release stamps: hashed as the unstamped 0.0.0 wrote it
                // (as `kicad_project`'s, #1395).
                let mut bytes = std::fs::read(&path).unwrap();
                if rel.starts_with("imports/") {
                    let v = env!("CARGO_PKG_VERSION");
                    bytes = String::from_utf8(bytes)
                        .unwrap()
                        .replace(&format!("\"ryueda\": \"{v}\""), "\"ryueda\": \"0.0.0\"")
                        .into_bytes();
                }
                let hash = blake3::hash(&bytes).to_hex().to_string();
                files.insert(rel, Value::from(hash));
            }
        }
    }
    serde_json::json!({
        "answer": answer,
        "files": files,
        "netlist": netlist,
        "board.drc": drc,
        "root.png": png("root.png"),
        "board.top.png": png("top.png"),
    })
}

/// A Cadence fixture (ryueda 11.E: our own, `tests/data/{ipc2581,edif}`)
/// imported on `threads` threads with `args` after `import design`: the
/// answer, every file written, the netlist, and the board's DRC and
/// render when there is one, and the root sheet's render when it is a
/// schematic.
fn cadence_import(threads: usize, files: &[&str], args: &[&str], schematic: bool) -> Value {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    for f in files {
        let from = data.join(f);
        std::fs::copy(&from, src.join(from.file_name().unwrap())).unwrap();
    }
    let root = dir.path().join("a");
    std::fs::create_dir_all(&root).unwrap();
    assert!(
        ryu_git::git_env::isolated()
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    ryueda(&root, threads, &["init", "--no-agents-md"]);
    let mut all = vec!["import", "design"];
    all.extend_from_slice(args);
    let mut answer = ryueda(&root, threads, &all);
    answer.as_object_mut().unwrap().remove("revision");
    let name = answer["name"].as_str().unwrap().to_owned();
    let design = answer["design"].as_str().unwrap().to_owned();
    let netlist = ryueda(&root, threads, &["netlist", &design]);
    let mut out = serde_json::json!({"answer": answer, "netlist": netlist});
    if let Some(board) = answer["boards"][0].as_str() {
        out["board.drc"] = ryueda_out(&root, threads, &["board", "drc", board], &[]);
        ryueda(
            &root,
            threads,
            &["board", "render", board, "--out", "../top.png"],
        );
        out["board.top.png"] = Value::from(
            blake3::hash(&std::fs::read(dir.path().join("top.png")).unwrap())
                .to_hex()
                .to_string(),
        );
    }
    if schematic {
        let rb = ryueda::import::ident::derived(&name, "block", "/").to_string();
        ryueda(
            &root,
            threads,
            &["render", "--block", &rb, "--out", "../root.png"],
        );
        out["root.png"] = Value::from(
            blake3::hash(&std::fs::read(dir.path().join("root.png")).unwrap())
                .to_hex()
                .to_string(),
        );
    }
    let mut hashes = BTreeMap::new();
    let mut stack = vec![root.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let path = e.unwrap().path();
            let rel = ryueda::source::relative(&root, &path);
            if rel.starts_with(".git") || rel == "ryueda.json" {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else {
                // The record's ryueda version, as the unstamped 0.0.0
                // wrote it (#1395).
                let mut bytes = std::fs::read(&path).unwrap();
                if rel.starts_with("imports/") {
                    let v = env!("CARGO_PKG_VERSION");
                    bytes = String::from_utf8(bytes)
                        .unwrap()
                        .replace(&format!("\"ryueda\": \"{v}\""), "\"ryueda\": \"0.0.0\"")
                        .into_bytes();
                }
                hashes.insert(rel, Value::from(blake3::hash(&bytes).to_hex().to_string()));
            }
        }
    }
    out["files"] = serde_json::to_value(hashes).unwrap();
    out
}

#[test]
fn cadence_imports_are_bit_exact() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/cadence.txt"
    ));
    let runs: [(&str, &[&str], &[&str], bool); 2] = [
        (
            "ipc2581",
            &["ipc2581/allegro-small.xml"],
            &["../src/allegro-small.xml"],
            false,
        ),
        (
            "edif",
            &["edif/capture-small.edf", "ipc2581/capture-small.xml"],
            &[
                "../src/capture-small.edf",
                "--pcb",
                "../src/capture-small.xml",
            ],
            true,
        ),
    ];
    for (name, files, args, schematic) in runs {
        let one = cadence_import(1, files, args, schematic);
        assert_eq!(
            cadence_import(8, files, args, schematic),
            one,
            "{name}: 8 threads as one"
        );
        for (k, v) in one.as_object().unwrap() {
            golden.json(&format!("cadence.{name}.{k}"), v);
        }
    }
    golden.finish();
}

/// The KiCad test library imported, then judged by `lib check` on
/// `threads` threads (plan 2.D).
fn kicad_lint(threads: usize) -> Value {
    let (_dir, root) = kicad_imported(threads);
    ryueda(&root, threads, &["lib", "check"])
}

/// A dual op-amp, for the `opamp` template's golden (#758).
const OPAMP_PINS: &str = r#"[
    {"number": "2", "name": "-", "type": "input", "unit": 1},
    {"number": "3", "name": "+", "type": "input", "unit": 1},
    {"number": "1", "name": "~", "type": "output", "unit": 1},
    {"number": "6", "name": "-", "type": "input", "unit": 2},
    {"number": "5", "name": "+", "type": "input", "unit": 2},
    {"number": "7", "name": "~", "type": "output", "unit": 2},
    {"number": "8", "name": "V+", "type": "power_in"},
    {"number": "4", "name": "V-", "type": "power_in"}]"#;

/// Task 20's MCU's fourteen named pins, for the `ic` template's golden.
const MCU_PINS: &str = r#"[
    {"number": "1", "name": "VDD", "type": "power_in"},
    {"number": "2", "name": "IOVDD", "type": "power_in"},
    {"number": "3", "name": "GND", "type": "power_in"},
    {"number": "4", "name": "AGND", "type": "power_in"},
    {"number": "5", "name": "RUN", "type": "input"},
    {"number": "6", "name": "TX", "type": "output"},
    {"number": "7", "name": "SDA", "type": "bidirectional"},
    {"number": "8", "name": "SCL", "type": "bidirectional"},
    {"number": "9", "name": "MOSI", "type": "bidirectional"},
    {"number": "10", "name": "MISO", "type": "bidirectional"},
    {"number": "11", "name": "SCK", "type": "bidirectional"},
    {"number": "12", "name": "CS", "type": "bidirectional"},
    {"number": "13", "name": "USB_D+", "type": "bidirectional"},
    {"number": "14", "name": "USB_D-", "type": "bidirectional"}
]"#;

/// Git in `dir`, reading no user's config, with a fixed identity and
/// dates: whether it succeeded, and what it said on stderr.
fn git_try(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", dir.join("..").join("no-gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// [`git_try`], which must succeed.
fn git(dir: &Path, args: &[&str]) {
    let (ok, said) = git_try(dir, args);
    assert!(ok, "git {args:?}: {said}");
}

/// The styled breakout committed, then edited as `tests/git.rs`'s
/// `edited_breakout` edits it (plan 4.B): its `diff`, `diff --netlist` and
/// `diff --layout` (the commit, which the manifest's random project ID
/// moves, left out), each block's compare SVG and the compare PDF, alike
/// on one thread and eight.
fn compared(golden: &mut Golden, dir: &Path) {
    git(dir, &["init", "-q"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "styled"]);
    for args in [
        vec!["component", "edit", "breakout/r1", "--value", "10k"],
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "r_4k7",
            "--id",
            "r3",
        ],
        vec!["connect", "breakout/r3/1", "SDA"],
        vec!["connect", "breakout/r3/2", "rail:3V3"],
        vec!["component", "delete", "breakout/c3"],
        vec!["net", "rename", "breakout/scl", "I2C_SCL"],
        vec!["place", "breakout", "--move", "shift J1 right 4"],
    ] {
        ryueda(dir, 1, &args);
    }
    let strip = |mut v: Value| {
        v["from"]["commit"] = Value::Null;
        v
    };
    for (name, args) in [
        ("diff.breakout", vec!["diff"]),
        ("diff.breakout.netlist", vec!["diff", "--netlist"]),
        ("diff.breakout.layout", vec!["diff", "--layout"]),
    ] {
        let one = strip(ryueda(dir, 1, &args));
        assert_eq!(strip(ryueda(dir, 8, &args)), one, "{name}");
        golden.json(name, &one);
    }
    for b in blocks_of(dir) {
        let args = [
            "render",
            "--block",
            &b,
            "--compare",
            "HEAD",
            "--out",
            "c.svg",
        ];
        ryueda(dir, 1, &args);
        let svg = std::fs::read(dir.join("c.svg")).unwrap();
        ryueda(dir, 8, &args);
        assert_eq!(std::fs::read(dir.join("c.svg")).unwrap(), svg, "{b}");
        golden.got.insert(
            format!("schematic.breakout.compare.{b}.svg"),
            blake3::hash(&svg).to_hex()[..32].to_owned(),
        );
    }
    // Each block's sheets as a window draws them against HEAD (plan
    // 13.A), and as HEAD draws them, light and dark, alike on one thread
    // and eight. The commit (the manifest's random project ID moves it)
    // and the revisions are left out.
    for b in blocks_of(dir) {
        let first = ryueda(dir, 1, &["scene", "--block", &b, "--compare", "HEAD"]);
        let sheets: Vec<(String, bool)> = first["sheets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["sheet"].as_str().unwrap().to_owned(),
                    s["removed"] == true,
                )
            })
            .collect();
        for (s, removed) in &sheets {
            for theme in ["light", "dark"] {
                for (what, flag) in [("compare", "--compare"), ("rev", "--rev")] {
                    if *removed && what == "compare" {
                        continue;
                    }
                    let args = [
                        "scene",
                        "--block",
                        b.as_str(),
                        "--sheet",
                        s.as_str(),
                        "--theme",
                        theme,
                        flag,
                        "HEAD",
                    ];
                    let mut one = ryueda(dir, 1, &args);
                    assert_eq!(ryueda(dir, 8, &args), one, "{b} {s} {theme} {what}");
                    let o = one.as_object_mut().unwrap();
                    o.remove("revision");
                    o.remove("revisions");
                    o.remove("commit");
                    if let Some(a) = o.get_mut("against") {
                        a["commit"] = Value::Null;
                    }
                    golden.json(
                        &format!("schematic.breakout.{what}.{b}.{s}.scene.{theme}"),
                        &one,
                    );
                }
            }
        }
    }
    ryueda(dir, 1, &["output", "--compare", "HEAD", "--out", "c.pdf"]);
    let pdf = std::fs::read(dir.join("c.pdf")).unwrap();
    golden.got.insert(
        "schematic.breakout.compare.pdf".to_owned(),
        blake3::hash(&pdf).to_hex()[..32].to_owned(),
    );
}

/// Every file under `dir` but its manifest (whose project ID is random),
/// by its path from there, in path order.
fn files_of(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            if e.file_name() == ".git" {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                let rel = e
                    .path()
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel != "ryueda.json" {
                    out.insert(rel, std::fs::read(e.path()).unwrap());
                }
            }
        }
    }
    out
}

/// Semantic clashes on the breakout (plan 4.D): each side adds a
/// resistor as R5 and a net AUX, ours joins SDA into SCL and theirs hangs
/// its resistor on SDA. The status (commits left out) and the merged
/// files after every item is settled by its first repair, alike on one
/// thread and eight.
fn clashes(golden: &mut Golden, repo: &Path) {
    git(repo, &["init", "-q"]);
    let board = repo.join("board");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, 1, &["init", "--no-agents-md"]);
    breakout_at(&board);
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "base"]);
    git(repo, &["checkout", "-q", "-b", "theirs"]);
    for args in [
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "r_4k7",
            "--id",
            "r9",
            "--refdes",
            "R5",
        ],
        vec!["net", "add", "breakout", "AUX", "--id", "aux_t"],
        vec!["connect", "breakout/r9/1", "AUX"],
        vec!["connect", "breakout/r9/2", "SDA"],
    ] {
        ryueda(&board, 1, &args);
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "theirs"]);
    git(repo, &["checkout", "-q", "main"]);
    for args in [
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "r_4k7",
            "--id",
            "r8",
            "--refdes",
            "R5",
        ],
        vec!["net", "add", "breakout", "AUX", "--id", "aux_o"],
        vec!["net", "join", "breakout/SDA", "SCL"],
    ] {
        ryueda(&board, 1, &args);
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "ours"]);
    let run = |threads: usize| {
        let _ = git_try(repo, &["merge", "--no-commit", "-q", "theirs"]);
        let mut status = ryueda(&board, threads, &["merge", "status"]);
        for side in ["ours", "theirs", "base"] {
            status[side]["commit"] = Value::Null;
        }
        let mut settled = false;
        for _ in 0..8 {
            let now = ryueda(&board, threads, &["merge", "status"]);
            let Some(c) = now["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["repairs"].as_array().is_some_and(|r| !r.is_empty()))
                .cloned()
            else {
                settled = true;
                break;
            };
            let repair = c["repairs"][0]["id"].as_str().unwrap().to_owned();
            ryueda(
                &board,
                threads,
                &[
                    "merge",
                    "resolve",
                    c["id"].as_str().unwrap(),
                    "--repair",
                    &repair,
                ],
            );
        }
        assert!(
            settled,
            "not settled in eight rounds: {}",
            ryueda(&board, threads, &["merge", "status"])["conflicts"]
        );
        let mut h = blake3::Hasher::new();
        for (path, bytes) in files_of(&board) {
            h.update(path.as_bytes());
            h.update(&bytes);
        }
        // The repairs changed files the merge staged, which `merge
        // --abort` refuses to reset: a hard reset ends the merge as well.
        git(repo, &["reset", "-q", "--hard"]);
        (status, h.finalize().to_hex()[..32].to_owned())
    };
    let one = run(1);
    assert_eq!(run(8), one, "one thread and eight");
    golden.json("merge.breakout.clashes", &one.0);
    golden
        .got
        .insert("merge.breakout.clashes.files".to_owned(), one.1);
}

/// The breakout laid out on two branches that add a capacitor each in
/// the same free space (as `tests/merge.rs`'s `laid_out_branches`),
/// merged: `merge status` (the commits, which the manifest's random
/// project ID moves, left out) and the layout `relayout` writes, alike on
/// one thread and eight.
fn merged(golden: &mut Golden, repo: &Path) {
    git(repo, &["init", "-q"]);
    let board = repo.join("board");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, 1, &["init", "--no-agents-md"]);
    breakout_at(&board);
    ryueda(&board, 1, &["layout"]);
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "laid out"]);
    git(repo, &["checkout", "-q", "-b", "theirs"]);
    for args in [
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "c_100n",
            "--id",
            "c97",
            "--refdes",
            "C97",
        ],
        vec!["connect", "breakout/c97/1", "SCL"],
        vec!["component", "edit", "breakout/r1", "--value", "47k"],
    ] {
        ryueda(&board, 1, &args);
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "theirs"]);
    git(repo, &["checkout", "-q", "main"]);
    for args in [
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "c_100n",
            "--id",
            "c98",
            "--refdes",
            "C98",
        ],
        vec!["connect", "breakout/c98/1", "SCL"],
    ] {
        ryueda(&board, 1, &args);
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "ours"]);
    let run = |threads: usize| {
        let (merged, _) = git_try(repo, &["merge", "-q", "theirs"]);
        assert!(!merged, "both sides changed the layout");
        let mut status = ryueda(&board, threads, &["merge", "status"]);
        for side in ["ours", "theirs", "base"] {
            status[side]["commit"] = Value::Null;
        }
        let areas: Vec<String> = status["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "layout_conflict")
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect();
        let mut args = vec!["merge", "resolve"];
        args.extend(areas.iter().map(String::as_str));
        args.extend(["--repair", "relayout"]);
        ryueda(&board, threads, &args);
        let layout = std::fs::read(board.join("blocks/breakout/layout.json")).unwrap();
        git(repo, &["merge", "--abort"]);
        (status, layout)
    };
    let one = run(1);
    assert_eq!(run(8), one, "one thread and eight");
    golden.json("merge.breakout.status", &one.0);
    golden.got.insert(
        "merge.breakout.layout".to_owned(),
        blake3::hash(&one.1).to_hex()[..32].to_owned(),
    );
}

/// Footprints by command (ryueda 7.F): R_0402 drawn by ops, its file, its
/// SVG and its lint, on one thread and eight.
fn footprint_section(golden: &mut Golden, at: &Path) {
    let mut first: Option<(Value, String, Value)> = None;
    for threads in [1, 8] {
        let dir = at.join(format!("t{threads}")).join("p");
        std::fs::create_dir_all(&dir).unwrap();
        ryueda(&dir, 1, &["init", "--no-agents-md"]);
        let made = ryueda(
            &dir,
            threads,
            &[
                "footprint",
                "create",
                "R_0402",
                "--mount",
                "smd",
                "--ops",
                footprints::R_0402,
            ],
        );
        ryueda(
            &dir,
            threads,
            &["footprint", "render", "r_0402", "--out", "fp.svg"],
        );
        let svg =
            blake3::hash(&std::fs::read(dir.join("fp.svg")).unwrap()).to_hex()[..32].to_owned();
        let check = ryueda(&dir, threads, &["lib", "check", "--footprint", "r_0402"]);
        let got = (made["footprint"].clone(), svg, check["footprints"].clone());
        match &first {
            None => first = Some(got),
            Some(one) => assert_eq!(&got, one, "one thread and eight"),
        }
    }
    let (file, svg, lint) = first.unwrap();
    golden.json("footprint.authored", &file);
    golden.got.insert("footprint.authored.svg".into(), svg);
    golden.json("footprint.authored.lint", &lint);
}

/// Testbenches (ryueda 12.C, design 1144) in `tests/golden/sim.txt`: the
/// breakout's I²C bus (`support/breakout_sim.rs`), with its pull-ups and
/// then too weak, and the Sallen-Key's AC sweep (`support/sallen_key.rs`),
/// run in process on one thread and on eight (each in a folder and cache
/// of its own, so both run the engine). For each run: its answer (every
/// waveform, measure and finding; its `key` left out, since it names the
/// build's commit, and its `revision`, which hashes the project's random
/// ID), each file `--out` writes (the CSV's numbers are
/// Rust's shortest round-trip text, so it holds every waveform bit for
/// bit; the JSON, the plot's SVG, and the PNG the CLI rasterises from
/// it), and `sim netlist`'s text and includes, the project's folder as
/// `<root>` and its separators as `/`.
#[test]
fn testbenches_are_bit_exact() {
    let one = testbenches(1);
    assert_eq!(testbenches(8), one, "one thread and eight differ");
    let mut golden = Golden::new("tests/golden/sim.txt");
    golden.got = one;
    golden.finish();
}

/// Every string of `v` naming a path below one of `roots`: the root as
/// `<root>`, and the path's separators as `/`.
fn rooted(v: &mut Value, roots: &[String]) {
    match v {
        Value::String(s) => {
            for r in roots {
                if s.contains(r.as_str()) {
                    *s = s.replace(r.as_str(), "<root>").replace('\\', "/");
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|x| rooted(x, roots)),
        Value::Object(map) => map.values_mut().for_each(|x| rooted(x, roots)),
        _ => {}
    }
}

/// The folder `dir` as a path may name it: as given, canonical, and
/// canonical without Windows's `\\?\`.
fn roots_of(dir: &Path) -> Vec<String> {
    let canonical = dir.canonicalize().unwrap().to_str().unwrap().to_owned();
    let plain = canonical
        .strip_prefix(r"\\?\")
        .unwrap_or(&canonical)
        .to_owned();
    // The longest first, so a root inside another is never half replaced.
    let mut out = vec![dir.to_str().unwrap().to_owned(), canonical, plain];
    out.sort_by_key(|r| std::cmp::Reverse(r.len()));
    out.dedup();
    out
}

/// Testbench `sim` of the project in `dir` run on `threads` threads with
/// `--out`, and its netlist: hashes under `name`.
fn bench_hashes(dir: &Path, threads: usize, sim: &str, name: &str) -> BTreeMap<String, String> {
    let hash = |v: &Value| {
        blake3::hash(ryueda::canonical::to_string(v).as_bytes()).to_hex()[..32].to_owned()
    };
    let top = dir.parent().unwrap();
    let roots = roots_of(top);
    let files = top.join(format!("{name}.out"));
    let mut out = BTreeMap::new();
    let mut ran = ryueda(
        dir,
        threads,
        &["sim", "run", sim, "--out", files.to_str().unwrap()],
    );
    assert!(ran["key"].is_string(), "{ran}");
    // The key names the build's commit; the revision, the project's own
    // random ID, as other sections leave it out.
    for k in ["key", "revision"] {
        ran.as_object_mut().unwrap().remove(k);
    }
    rooted(&mut ran, &roots);
    out.insert(name.to_owned(), hash(&ran));
    let mut written: Vec<_> = std::fs::read_dir(&files)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    written.sort();
    assert_eq!(written.len(), 4, "{written:?}");
    for f in written {
        let bytes = std::fs::read(files.join(&f)).unwrap();
        out.insert(
            format!("{name}.files.{f}"),
            blake3::hash(&bytes).to_hex()[..32].to_owned(),
        );
    }
    let mut net = ryueda(dir, threads, &["sim", "netlist", sim]);
    net.as_object_mut().unwrap().remove("revision");
    rooted(&mut net, &roots);
    out.insert(format!("{name}.netlist"), hash(&net));
    out
}

/// The testbenches' hashes on `threads` threads, in a folder of their own.
fn testbenches(threads: usize) -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let mut out = BTreeMap::new();
    let run = |at: &Path, script: Vec<Vec<String>>| {
        for args in script {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(at, threads, &args);
        }
    };
    let write = |at: &Path, files: Vec<(String, String)>| {
        for (path, text) in files {
            let to = at.join(path);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, text).unwrap();
        }
    };

    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, threads, &["init", "--no-agents-md"]);
    breakout_at(&board);
    write(&board, breakout_sim::files());
    run(&board, breakout_sim::script());
    out.extend(bench_hashes(&board, threads, "i2c", "sim.breakout.i2c"));
    run(&board, breakout_sim::weak());
    out.extend(bench_hashes(
        &board,
        threads,
        "i2c",
        "sim.breakout.i2c_weak",
    ));
    // 22.E: a driver of the bench's own behind 100 Ω into SDA, stopped
    // automatically; and VIN beside the excluded LDO, tied by 1 GΩ.
    let drv = serde_json::json!([
        {"op": "add", "node": "drv"},
        {"op": "add", "source": "vdrv", "kind": "v", "at": ["node:drv", "rail:gnd"],
         "wave": {"pulse": ["0", "3.3 V", "0", "1 ns", "1 ns", "1 s", "2 s"]}},
        {"op": "add", "load": "rdrv", "kind": "r", "at": ["node:drv", "sda"], "value": "100 ohm"},
        {"op": "add", "source": "vdd", "kind": "v", "at": ["rail:v3v3", "rail:gnd"], "dc": "3.3 V"},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "auto", "max": "20 us", "max_step": "10 ns"},
        {"op": "add", "probe": "sda", "net": "sda"},
        {"op": "add", "measure": "rise", "of": "sda", "what": "rise_time", "analysis": "tran", "unit": "ns"}
    ])
    .to_string();
    let tie = serde_json::json!([
        {"op": "add", "source": "vdd", "kind": "v", "at": ["rail:v3v3", "rail:gnd"], "dc": "3.3 V"},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "1 us"},
        {"op": "add", "probe": "sda", "net": "sda"}
    ])
    .to_string();
    for (id, ops) in [("drv", &drv), ("tie", &tie)] {
        ryueda(
            &board,
            threads,
            &[
                "sim", "create", id, "--design", "board", "--ground", "rail:gnd", "--id", id,
                "--ops", ops,
            ],
        );
    }
    let drv_ran = ryueda(&board, threads, &["sim", "run", "drv"]);
    assert_eq!(drv_ran["analyses"][0]["stopped"], "settled", "{drv_ran}");
    let tie_ran = ryueda(&board, threads, &["sim", "run", "tie"]);
    assert_eq!(tie_ran["ties"][0]["net"], "rail:vin", "{tie_ran}");
    out.extend(bench_hashes(&board, threads, "drv", "sim.breakout.drv"));
    out.extend(bench_hashes(&board, threads, "tie", "sim.breakout.tie"));

    let sk = dir.path().join("sk");
    std::fs::create_dir_all(&sk).unwrap();
    ryueda(&sk, threads, &["init", "--no-agents-md"]);
    write(&sk, sallen_key::files());
    run(&sk, sallen_key::script());
    out.extend(bench_hashes(&sk, threads, "ac", "sim.sallen_key.ac"));
    out
}

/// The RP2040's channels (ryueda 12.D): `board si run`'s answer and every
/// file `--out` writes (Touchstone, CSV, SVG and PNG), hashed in
/// `tests/golden/si.txt`, on one thread and eight. Release only, as the
/// board's replay is.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_rp2040s_channels_are_bit_exact() {
    let one = channels(1);
    assert_eq!(channels(8), one, "one thread and eight differ");
    let mut golden = Golden::new("tests/golden/si.txt");
    golden.got = one;
    golden.finish();
}

/// The RP2040's channels run on `threads` threads, in a folder of their
/// own: the answer's and each file's hash.
fn channels(threads: usize) -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let rp = dir.path().join("rp2040");
    std::fs::create_dir_all(&rp).unwrap();
    ryueda(&rp, threads, &["init", "--no-agents-md"]);
    for (path, text) in rp2040_parts::footprints()
        .into_iter()
        .chain(usb_si::files())
    {
        let at = rp.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let id = rp2040_board::BOARD;
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(rp2040_board::script())
        .chain(usb_si::script(id))
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&rp, threads, &args);
    }
    let files = dir.path().join("si");
    let ran = ryueda(
        &rp,
        threads,
        &["board", "si", "run", id, "--out", files.to_str().unwrap()],
    );
    let mut out = BTreeMap::new();
    let mut ran = ran;
    ran.as_object_mut().unwrap().remove("out");
    out.insert(
        "si.rp2040.run".to_owned(),
        blake3::hash(ryueda::canonical::to_string(&ran).as_bytes()).to_hex()[..32].to_owned(),
    );
    let mut written: Vec<_> = std::fs::read_dir(&files)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    written.sort();
    assert_eq!(written.len(), 14, "{written:?}");
    for f in written {
        let bytes = std::fs::read(files.join(&f)).unwrap();
        out.insert(
            format!("si.rp2040.files.{f}"),
            blake3::hash(&bytes).to_hex()[..32].to_owned(),
        );
    }
    out
}

/// The buck's rails (ryueda 12.E): `board pi run`'s answer and every file
/// `--out` writes (CSV, SVG and PNG), clean and with its faults seeded,
/// hashed in `tests/golden/pi.txt`, on one thread and eight. Release
/// only, as the board's replay is.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_bucks_rails_are_bit_exact() {
    let one = rails(1);
    assert_eq!(rails(8), one, "one thread and eight differ");
    let mut golden = Golden::new("tests/golden/pi.txt");
    golden.got = one;
    golden.finish();
}

/// The buck's rails run on `threads` threads, clean and then with its
/// faults: each answer's and each file's hash.
fn rails(threads: usize) -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    make_buck(&board, threads);
    let id = buck_board::BOARD;
    let mut out = BTreeMap::new();
    for (name, script) in [
        ("clean", buck_board::pi()),
        ("faults", buck_board::pi_faults()),
    ] {
        for args in script {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, threads, &args);
        }
        let files = dir.path().join(format!("pi-{name}"));
        let mut ran = ryueda(
            &board,
            threads,
            &["board", "pi", "run", id, "--out", files.to_str().unwrap()],
        );
        ran.as_object_mut().unwrap().remove("out");
        out.insert(
            format!("pi.buck.{name}.run"),
            blake3::hash(ryueda::canonical::to_string(&ran).as_bytes()).to_hex()[..32].to_owned(),
        );
        let mut written: Vec<_> = std::fs::read_dir(&files)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        written.sort();
        assert_eq!(written.len(), 12, "{written:?}");
        for f in written {
            let bytes = std::fs::read(files.join(&f)).unwrap();
            out.insert(
                format!("pi.buck.{name}.files.{f}"),
                blake3::hash(&bytes).to_hex()[..32].to_owned(),
            );
        }
    }
    out
}

/// The RP2040's design review (ryueda 12.F): its review data and the
/// review round's faults seeded, `review checklist run`'s answer and
/// `review brief`'s with its board, and every file `--out` writes, hashed
/// in `tests/golden/review.txt`, on one thread and eight. Release only,
/// as the board's replay is.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn the_rp2040s_review_is_bit_exact() {
    let one = review(1);
    assert_eq!(review(8), one, "one thread and eight differ");
    let mut golden = Golden::new("tests/golden/review.txt");
    golden.got = one;
    golden.finish();
}

/// The RP2040 seeded for review on `threads` threads: its checklists'
/// and brief's hashes and each brief file's.
fn review(threads: usize) -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let rp = dir.path().join("rp2040");
    std::fs::create_dir_all(&rp).unwrap();
    ryueda(&rp, threads, &["init", "--no-agents-md"]);
    for (path, text) in rp2040_parts::footprints()
        .into_iter()
        .chain(usb_si::files())
    {
        let at = rp.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let id = rp2040_board::BOARD;
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(rp2040_board::script())
        .chain(usb_si::script(id))
        .chain(review_round::rp2040(id))
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&rp, threads, &args);
    }
    review_round::adjustable_symbol(&rp);
    for args in review_round::faults(id) {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&rp, threads, &args);
    }
    let hash = |v: &Value| {
        blake3::hash(ryueda::canonical::to_string(v).as_bytes()).to_hex()[..32].to_owned()
    };
    let mut out = BTreeMap::new();
    out.insert(
        "review.rp2040.checklists".to_owned(),
        hash(&ryueda(&rp, threads, &["review", "checklist", "run"])),
    );
    let files = dir.path().join("brief");
    let mut brief = ryueda(
        &rp,
        threads,
        &[
            "review",
            "brief",
            "--board",
            id,
            "--out",
            files.to_str().unwrap(),
        ],
    );
    // The golden is of what the brief says: revisions hash file bytes.
    for k in ["out", "revision"] {
        brief.as_object_mut().unwrap().remove(k);
    }
    out.insert("review.rp2040.brief".to_owned(), hash(&brief));
    let mut written: Vec<_> = std::fs::read_dir(&files)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    written.sort();
    assert_eq!(written.len(), 4, "{written:?}");
    for f in written {
        let bytes = std::fs::read(files.join(&f)).unwrap();
        out.insert(
            format!("review.rp2040.files.{f}"),
            blake3::hash(&bytes).to_hex()[..32].to_owned(),
        );
    }
    out
}

/// The DRC findings no waiver covers. The reference boards waive only
/// their exposed pads' thermal vias (#1475), and those must be all.
fn unwaived(findings: &serde_json::Value) -> serde_json::Value {
    let all = findings.as_array().expect("findings");
    for f in all.iter().filter(|f| !f["waived"].is_null()) {
        assert_eq!(f["code"], "drc_via_in_pad", "{f}");
        assert_eq!(f["waived"]["reason"], "thermal vias in EP, intended", "{f}");
    }
    serde_json::Value::Array(
        all.iter()
            .filter(|f| f["waived"].is_null())
            .cloned()
            .collect(),
    )
}

/// The off-centre tracks (ryueda 22.B's `drc_connect_off_centre`) of
/// ryueda's own boards, as their rounds routed them: (track, via or pad).
const BREAKOUT_OFF_CENTRE: &[(&str, &str)] = &[("track/v33_main", "C1/1")];
/// The four-layer breakout: g_stack sits on gnd_in1's middle and over
/// gnd_bus, a vertex of neither.
const FOUR_OFF_CENTRE: &[(&str, &str)] = &[
    ("track/gnd_bus", "via/g_stack"),
    ("track/gnd_in1", "via/g_stack"),
    ("track/v33_main", "C1/1"),
];
/// None since 16.D deleted the buck's 1 mm GND track from U1/7, which
/// the top pour joins already (its smd_neck).
const BUCK_OFF_CENTRE: &[(&str, &str)] = &[];
const RP2040_OFF_CENTRE: &[(&str, &str)] = &[
    ("track/r112-0", "J7/1"),
    ("track/r218-0", "J6/6@p6"),
    ("track/r219-0", "J6/6@p13"),
    ("track/v11b0-0", "C2/1"),
];

/// ryueda 15.F: the shipped skills are the same bytes on every platform
/// (the tree is embedded with `eol=lf`): one line for each of their files.
/// An empty line lies between each two, so Git merges two branches that
/// changed different files, even neighbours here. A hash is `sha256sum`'s.
#[test]
fn the_skills_hash_the_same_everywhere() {
    use sha2::{Digest, Sha256};
    let hex = |h: Sha256| -> String { h.finalize().iter().map(|b| format!("{b:02x}")).collect() };
    let path = "tests/golden/skills.txt";
    let shipped = ryueda::skills::shipped();
    // What `skills install` marks a copy with is these files' own hash.
    let mut whole = Sha256::new();
    for (file, text) in shipped.files {
        for part in [file.as_bytes(), &[0], text.as_bytes(), &[0]] {
            whole.update(part);
        }
    }
    assert_eq!(shipped.hash, &hex(whole)[..12]);
    let got: BTreeMap<&str, String> = shipped
        .files
        .iter()
        .map(|(file, text)| {
            let mut h = Sha256::new();
            h.update(text.as_bytes());
            (*file, hex(h))
        })
        .collect();
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        let head = "# A hash for each of ryueda's skill files: UPDATE_GOLDEN=1 cargo test -p ryueda --test determinism the_skills\n";
        let lines = got.iter().map(|(file, hash)| format!("\n{file} {hash}\n"));
        let text: String = std::iter::once(head.to_owned()).chain(lines).collect();
        std::fs::write(path, text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(path).unwrap();
    let want: BTreeMap<&str, String> = want
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once(' '))
        .map(|(file, hash)| (file, hash.to_owned()))
        .collect();
    // Added, removed or changed.
    let files: BTreeSet<&str> = got.keys().chain(want.keys()).copied().collect();
    let differ: Vec<&str> = files
        .into_iter()
        .filter(|f| got.get(f) != want.get(f))
        .collect();
    assert!(
        differ.is_empty(),
        "skill files added, removed or changed: {differ:?}; write {path} again with UPDATE_GOLDEN=1 if that was meant"
    );
}

/// What `board fanout` of every rail's pads did on each committed board,
/// its copper but its pours taken off, before its vias kept room from
/// pads (ryueda 16.K, main's at 2026-12-31): the pads left without a via,
/// and those whose via was under another part's courtyard.
const FANS: &[(&str, usize, &[&str])] = &[
    ("breakout", 0, &["C2/1"]),
    ("rules", 0, &["C2/1", "U2/1"]),
    ("place", 0, &["C2/1"]),
    ("pour", 0, &["C2/1"]),
    ("four", 0, &["C2/1"]),
    ("notch", 0, &["C2/1"]),
    ("buck", 0, &["L1/2"]),
    ("enclosure", 0, &["L1/2"]),
    (
        "rp2040",
        8,
        &[
            "C10/2", "C11/1", "C18/2", "C5/2", "C9/1", "C9/2", "D1/2", "D3/2", "JP1/2", "JP4/1",
            "R4/2", "R7/1", "SW1/2@p3", "U2/1", "U3/22", "U3/23", "Y1/4",
        ],
    ),
    (
        "rp2040-round",
        8,
        &[
            "C1/2", "C11/1", "C11/2", "C12/1", "C12/2", "C18/2", "C4/1", "C4/2", "C9/1", "C9/2",
            "D1/2", "D3/2", "JP1/2", "JP4/1", "R7/1", "SW1/2@p3", "U2/1", "U3/22", "U3/44",
            "U3/45", "U3/48", "U3/49", "Y1/4",
        ],
    ),
    (
        "rp2040-tc",
        8,
        &[
            "C10/2", "C11/1", "C18/2", "C5/2", "C9/1", "C9/2", "D1/2", "D3/2", "JP1/2", "JP4/1",
            "R4/2", "R7/1", "SW1/2@p3", "U2/1", "U3/22", "U3/23", "Y1/4",
        ],
    ),
    (
        "rp2040-searched",
        13,
        &[
            "C1/2", "C11/1", "C11/2", "C12/1", "C12/2", "C18/2", "C2/1", "C2/2", "C4/1", "C4/2",
            "C5/2", "C9/1", "C9/2", "D1/2", "D3/2", "J6/5", "JP1/2", "JP4/1", "R7/1", "R9/1",
            "U2/1", "U3/22", "U3/23", "U3/42", "U3/44",
        ],
    ),
    ("dogfood", 0, &[]),
];

/// Fanouts' vias keep room from pads at no cost elsewhere (ryueda 16.K):
/// on each committed board none is left that [`FANS`] doesn't count, and
/// no via is under another part's pads or body, its courtyard, but
/// where one was. Release only, as the boards are built.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test determinism"
)]
fn fanouts_on_the_committed_boards_leave_no_more_and_cross_no_part() {
    let tmp = tempfile::tempdir().unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let start = |name: &str, fixture: &str| {
        let dir = tmp.path().join(name);
        copy_dir(&data.join("cli-fixtures").join(fixture), &dir);
        dir.join("board")
    };
    let run = |dir: &Path, cmds: Vec<Vec<String>>| {
        for args in cmds {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(dir, 8, &args);
        }
    };
    let words = |l: &str| l.split(' ').map(str::to_owned).collect::<Vec<_>>();
    let mut boards: Vec<(&str, &str, std::path::PathBuf)> = Vec::new();
    let id = breakout_board::BOARD;
    for (name, more) in [
        ("breakout", vec![]),
        ("rules", vec!["board rules set ID clearance=0.3mm"]),
        (
            "place",
            vec![
                "board place ID R2 --near R1/2 --within 3mm --ref-at 0,1.9225 --ref-rotation 90",
                "board keepout add ID --rect 15.5,0.2,16.3,1 --keep vias --id k1",
            ],
        ),
        (
            "pour",
            vec!["board pour add ID --net rail:gnd --layer bottom --whole --id gnd"],
        ),
    ] {
        let dir = start(name, "breakout");
        run(&dir, breakout_board::script());
        run(
            &dir,
            more.iter().map(|l| words(&l.replace("ID", id))).collect(),
        );
        boards.push((name, id, dir));
    }
    let four = start("four", "breakout");
    run(&four, breakout_board::script());
    for args in FOUR {
        ryueda(&four, 8, args);
    }
    boards.push(("four", id, four));
    let notch = start("notch", "breakout");
    for (path, text) in notch_board::footprints() {
        std::fs::write(notch.join(path), text).unwrap();
    }
    run(&notch, breakout_board::script());
    boards.push(("notch", notch_board::BOARD, notch));
    boards.push(("buck", buck_board::BOARD, start("buck", "buck-board")));
    let enclosure = start("enclosure", "buck-board");
    let envelope = data.join("envelope/enclosure.envelope.json");
    let envelope = envelope.to_string_lossy();
    run(
        &enclosure,
        enclosure_board::script()
            .into_iter()
            .map(|c| {
                c.iter()
                    .map(|a| a.replace("{envelope}", &envelope))
                    .collect()
            })
            .collect(),
    );
    boards.push(("enclosure", enclosure_board::BOARD, enclosure));
    for (name, fixture) in [
        ("rp2040", "rp2040-placed"),
        ("rp2040-round", "rp2040-round"),
        ("rp2040-tc", "rp2040-tc-placed"),
        ("rp2040-searched", "rp2040-searched-open"),
    ] {
        boards.push((name, rp2040_board::BOARD, start(name, fixture)));
    }
    let lights = tmp.path().join("dogfood").join("board");
    std::fs::create_dir_all(&lights).unwrap();
    ryueda(&lights, 1, &["init", "--no-agents-md"]);
    dogfood::made(&lights, |args| ryueda(&lights, 8, args));
    boards.push(("dogfood", dogfood_board::BOARD, lights));

    let mut got = Vec::new();
    for (name, id, dir) in &boards {
        for kind in ["tracks", "vias"] {
            let at = dir.join("boards").join(id).join(kind);
            if at.exists() {
                std::fs::remove_dir_all(at).unwrap();
            }
        }
        let show = ryueda(dir, 8, &["board", "show", id]);
        let mut args = vec!["--dry-run", "board", "fanout", id];
        for net in show["nets"].as_object().unwrap().keys() {
            if net.starts_with("rail:") {
                args.extend(["--net", net]);
            }
        }
        let v = ryueda(dir, 8, &args);
        let scene = ryueda(dir, 8, &["board", "scene", id]);
        let under = (v["fanned"].as_array().unwrap().iter())
            .filter(|f| under_another(&scene, id, f))
            .map(|f| f["pad"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let left = v["left"].as_array().unwrap().len();
        eprintln!(
            "    (\"{name}\", {left}, &{under:?}), // {} fanned",
            v["fanned"].as_array().unwrap().len()
        );
        got.push((*name, left, under));
    }
    for ((name, left, under), (board, was_left, was_under)) in got.iter().zip(FANS) {
        assert_eq!(name, board);
        assert!(left <= was_left, "{name}: {left} left, {was_left} before");
        for pad in under {
            assert!(was_under.contains(&pad.as_str()), "{name}: {pad}");
        }
    }
    assert_eq!(got.len(), FANS.len());
}

/// Whether a fanned pad's via touches the courtyard of a part not its own
/// (a through via: on either side).
fn under_another(scene: &Value, board: &str, fanned: &Value) -> bool {
    let xy = |p: &Value| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
    let (x, y) = xy(&fanned["via"]["at"]);
    // The presets' via, 0.6 mm across, less a micrometre: the scene draws a
    // courtyard's line with its corners as chords, up to 0.12 um wide of it,
    // and a via may stand right at the line.
    let r = 299_000.0;
    let pad = fanned["pad"].as_str().unwrap();
    let own = format!("{board}:{}", pad.split('/').next().unwrap());
    (scene["owners"].as_array().unwrap().iter())
        .filter(|o| o["kind"] == "part" && o["ref"] != own.as_str())
        .flat_map(|o| ["courtyard.top", "courtyard.bottom"].map(|l| &o["layers"][l]))
        .flat_map(|polygons| polygons.as_array().into_iter().flatten())
        .any(|polygon| {
            let mut odd = false;
            for ring in polygon.as_array().unwrap() {
                let pts: Vec<_> = ring.as_array().unwrap().iter().map(xy).collect();
                for (i, &(ax, ay)) in pts.iter().enumerate() {
                    let (bx, by) = pts[(i + 1) % pts.len()];
                    let (dx, dy) = (bx - ax, by - ay);
                    let len = dx * dx + dy * dy;
                    let t = match len > 0.0 {
                        true => (((x - ax) * dx + (y - ay) * dy) / len).clamp(0.0, 1.0),
                        false => 0.0,
                    };
                    let (px, py) = (ax + t * dx - x, ay + t * dy - y);
                    if px * px + py * py < r * r {
                        return true;
                    }
                    if (ay > y) != (by > y) && x < ax + (y - ay) * dx / dy {
                        odd = !odd;
                    }
                }
            }
            odd
        })
}
