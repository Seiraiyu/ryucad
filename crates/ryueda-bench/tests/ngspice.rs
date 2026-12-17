//! ryu-spice and `ryueda sim run` against ngspice (design 1144, question
//! 1570; ryueda 12.C). ngspice is a reference installed in the
//! devcontainer only, run as a process on the same netlists, with no
//! `.control` block (`ryueda_bench::ngspice`):
//!
//! - every circuit of `ryueda_bench::circuits` (each device family and
//!   analysis ngspice reads the same way), run by ryu-spice in process;
//! - the corpus's testbenches, the breakout's I²C bus and the
//!   Sallen-Key's AC sweep: `sim netlist`'s text as ngspice's input, and
//!   `sim run --out`'s CSV as ours, through the ryueda binary
//!   `RYUEDA_EXE` names; and the I²C lines' rise times, each computed
//!   alike from both, within 0.5 %.
//!
//! Each vector is held to `ryueda_bench::compare`'s tolerance for its
//! analysis, and every margin is printed. Without ngspice (or without
//! `RYUEDA_EXE`, for the corpus) a test prints why and skips, unless
//! `RYUEDA_REQUIRE_NGSPICE=1` (full.yml sets it):
//!
//! ```sh
//! cargo build -p ryueda --release
//! RYUEDA_EXE=target/release/ryueda RYUEDA_REQUIRE_NGSPICE=1 \
//!     cargo test -p ryueda-bench --features ngspice --release --test ngspice -- --nocapture
//! ```

#[path = "../../ryueda/tests/support/breakout.rs"]
mod breakout;
#[path = "../../ryueda/tests/support/breakout_sim.rs"]
mod breakout_sim;
#[path = "../../ryueda/tests/support/draw.rs"]
mod draw;
#[path = "../../ryueda/tests/support/sallen_key.rs"]
mod sallen_key;

use ryueda_bench::circuits::{self, Expect};
use ryueda_bench::compare::{self, Worst};
use ryueda_bench::ngspice;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// ngspice and its version, or `None` (printed) when it isn't installed
/// and isn't required.
fn reference() -> Option<(PathBuf, String)> {
    let found = ngspice::find();
    if found.is_none() {
        assert!(
            !ngspice::required(),
            "ngspice isn't installed ({}=1)",
            ngspice::REQUIRE
        );
        eprintln!(
            "skipped: ngspice isn't installed ({}=1 fails instead)",
            ngspice::REQUIRE
        );
    }
    found
}

/// Each of ryu-spice's circuits, run by both, every vector within its
/// analysis's tolerance, except where `Expect::Differs` says why not.
#[test]
fn ryu_spices_circuits_are_ngspices() {
    let Some((exe, version)) = reference() else {
        return;
    };
    println!("{version}");
    let dir = tempfile::tempdir().unwrap();
    let mut failed = Vec::new();
    for c in circuits::all() {
        let ours = circuits::ours(&c.text).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        let note = match c.expect {
            Expect::Same => String::new(),
            Expect::Differs(why) => format!(" (not held: {why})"),
        };
        let worst = ngspice::run(&exe, dir.path(), c.name, &c.text).and_then(|plots| {
            let [plot] = plots.as_slice() else {
                return Err(format!("ngspice answered {} plots", plots.len()));
            };
            circuits::against(c.vectors, &ours, plot, c.window)
        });
        match worst {
            Ok(list) => {
                for w in list {
                    println!("{}{note}: {w}", c.name);
                    if c.expect == Expect::Same && !w.passes() {
                        failed.push(format!("{}: {w}", c.name));
                    }
                }
            }
            Err(e) => {
                println!("{}{note}: {e}", c.name);
                if c.expect == Expect::Same {
                    failed.push(format!("{}: {e}", c.name));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// `args` run by the ryueda binary `exe` in `dir`, as the corpus's tests
/// run it: no daemon, IDs seeded, its config and cache beside the
/// project, and no person's distributor keys.
fn ryueda(exe: &Path, dir: &Path, args: &[&str]) -> Value {
    let mut cmd = Command::new(exe);
    cmd.current_dir(dir)
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "corpus")
        .env("RYUEDA_CONFIG_DIR", dir.join("..").join("config"))
        .env("RYUEDA_CACHE_DIR", dir.join("..").join("cache"));
    for v in ryueda_parts::distributor::env_vars() {
        cmd.env_remove(v);
    }
    let out = cmd.args(args).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&out.stdout)));
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// A project at `dir`: `init`, the files written, the script run.
fn project(exe: &Path, dir: &Path, files: Vec<(String, String)>, script: Vec<Vec<String>>) {
    std::fs::create_dir_all(dir).unwrap();
    ryueda(exe, dir, &["init"]);
    for (path, text) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in script {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(exe, dir, &args);
    }
}

/// A run's CSV (`sim run --out`): its header's names and its columns.
fn csv(text: &str) -> (Vec<String>, Vec<Vec<f64>>) {
    let mut lines = text.lines();
    let head: Vec<String> = lines
        .next()
        .unwrap()
        .split(',')
        .map(str::to_owned)
        .collect();
    let mut cols = vec![Vec::new(); head.len()];
    for l in lines {
        for (c, x) in cols.iter_mut().zip(l.split(',')) {
            c.push(x.parse::<f64>().unwrap());
        }
    }
    (head, cols)
}

/// The node `sim netlist`'s text gives the net `net` (its `* node <node>
/// = <net>` comments), lower case as ryu-spice names it.
fn node(text: &str, net: &str) -> String {
    text.lines()
        .filter_map(|l| l.strip_prefix("* node "))
        .find_map(|l| {
            let (node, n) = l.split_once(" = ")?;
            (n == net || n.rsplit_once(':').is_some_and(|(_, local)| local == net))
                .then(|| node.to_ascii_lowercase())
        })
        .unwrap_or_else(|| panic!("no node for {net} in:\n{text}"))
}

/// One testbench of the corpus: its probes (each a net), its analysis,
/// and our answer from `sim run --out` and the netlist `sim netlist`
/// writes.
struct Bench {
    name: &'static str,
    text: String,
    head: Vec<String>,
    cols: Vec<Vec<f64>>,
    probes: Vec<(&'static str, String)>,
}

/// Testbench `sim` of the project at `dir`, its analysis `analysis`,
/// probes `probes` (`(probe, net)`), run and written by ryueda.
fn bench(
    exe: &Path,
    dir: &Path,
    name: &'static str,
    sim: &str,
    analysis: &str,
    probes: &[(&'static str, &str)],
) -> Bench {
    let out = dir.join("..").join(format!("{name}.out"));
    let ran = ryueda(
        exe,
        dir,
        &["sim", "run", sim, "--out", out.to_str().unwrap()],
    );
    let text = ryueda(exe, dir, &["sim", "netlist", sim])["text"]
        .as_str()
        .unwrap()
        .to_owned();
    println!(
        "{name}: passed {} ({} findings)",
        ran["passed"], ran["findings"]
    );
    let (head, cols) = csv(&std::fs::read_to_string(out.join(format!("{analysis}.csv"))).unwrap());
    let probes = probes
        .iter()
        .map(|(p, net)| (*p, format!("v({})", node(&text, net))))
        .collect();
    Bench {
        name,
        text,
        head,
        cols,
        probes,
    }
}

impl Bench {
    /// A column of our CSV by its header.
    fn col(&self, name: &str) -> &[f64] {
        let i = self
            .head
            .iter()
            .position(|h| h == name)
            .unwrap_or_else(|| panic!("{}: no column {name} in {:?}", self.name, self.head));
        &self.cols[i]
    }
}

/// A vector's margin printed, and kept in `failed` when it fails.
fn see(failed: &mut Vec<String>, what: &str, w: Worst) {
    println!("{what}: {w}");
    if !w.passes() {
        failed.push(format!("{what}: {w}"));
    }
}

/// The breakout's I²C bus and the Sallen-Key (`ryueda/tests/support`),
/// each testbench's netlist run by ngspice against `sim run`'s
/// waveforms: the I²C transient on ngspice's time points (each line's
/// window 40 ns, a thousandth of the run), and its lines' rise times
/// from 0.99 V to 2.31 V (30 % and 70 % of VDD), computed alike from
/// both, within 0.5 %; the Sallen-Key's OUT and IN at each of ngspice's frequencies. Ours runs first, so a
/// machine without ngspice still checks that the netlists read and the
/// probes name their nodes.
#[test]
fn the_corpus_testbenches_are_ngspices() {
    let Some(exe) = std::env::var_os("RYUEDA_EXE") else {
        assert!(!ngspice::required(), "RYUEDA_EXE names no ryueda");
        eprintln!("skipped: RYUEDA_EXE names no ryueda");
        return;
    };
    // A relative path is the workspace's (full.yml's
    // `target/release/ryueda`): tests run in their crate's folder.
    let exe = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(exe);
    let exe = std::fs::canonicalize(&exe).unwrap_or_else(|e| panic!("{}: {e}", exe.display()));
    let dir = tempfile::tempdir().unwrap();

    let board = dir.path().join("board");
    let mut files = breakout::footprints();
    files.extend(breakout_sim::files());
    let mut script = breakout::script();
    script.extend(breakout_sim::script());
    project(&exe, &board, files, script);
    let i2c = bench(
        &exe,
        &board,
        "i2c",
        "i2c",
        "tran",
        &[("sda", "sda"), ("scl", "scl")],
    );

    let sk = dir.path().join("sk");
    project(&exe, &sk, sallen_key::files(), sallen_key::script());
    let ac = bench(
        &exe,
        &sk,
        "sallen_key",
        "ac",
        "ac",
        &[("in", "in"), ("out", "out")],
    );

    let Some((ng, version)) = reference() else {
        return;
    };
    println!("{version}");
    let mut failed: Vec<String> = Vec::new();

    let plots = ngspice::run(&ng, dir.path(), i2c.name, &i2c.text).unwrap();
    let [plot] = plots.as_slice() else {
        panic!("i2c: ngspice answered {} plots", plots.len());
    };
    let ts = i2c.col("time");
    for (probe, vector) in &i2c.probes {
        let ours = i2c.col(probe);
        see(
            &mut failed,
            "i2c",
            compare::tran(vector, ts, ours, plot, 40e-9).unwrap(),
        );
        let from = 1e-6;
        let (low, high) = breakout_sim::LEVELS;
        let mine = compare::rise_time(ts, ours, from, low, high).unwrap();
        let theirs =
            compare::rise_time(&plot.scale(), &plot.real(vector).unwrap(), from, low, high)
                .unwrap();
        let off = (mine - theirs).abs() / theirs;
        println!(
            "i2c: {probe}'s rise {:.3} ns, ngspice's {:.3} ns ({:.4} %)",
            mine * 1e9,
            theirs * 1e9,
            off * 100.0
        );
        if off > 5e-3 {
            failed.push(format!("i2c: {probe}'s rise {mine} s against {theirs} s"));
        }
    }

    let plots = ngspice::run(&ng, dir.path(), ac.name, &ac.text).unwrap();
    let [plot] = plots.as_slice() else {
        panic!("sallen_key: ngspice answered {} plots", plots.len());
    };
    let fs = ac.col("frequency");
    for (probe, vector) in &ac.probes {
        let ours: Vec<[f64; 2]> = ac
            .col(&format!("{probe}.re"))
            .iter()
            .zip(ac.col(&format!("{probe}.im")))
            .map(|(re, im)| [*re, *im])
            .collect();
        for w in compare::ac(vector, fs, &ours, plot).unwrap() {
            see(&mut failed, "sallen_key", w);
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
