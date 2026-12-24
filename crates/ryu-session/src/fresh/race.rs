//! #1389: a write by another process just before a check, named by it.
//! The writer is this test binary again (`writer`), so the race runs the
//! same way on every platform: the parent asks it over a loopback socket
//! to write (the test harness captures a test's stdout, so not a pipe),
//! waits until the write is done and its file closed, and asks the watch
//! at once.

use super::{Changes, Marker, Watch};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

/// The variable naming the port the writer connects to.
const WRITER: &str = "RYU_SESSION_RACE_WRITER";

/// The writer's side: lines `in <path>\t<text>` (written in place, as a
/// shell's `>` or `cp` over a file does), `mv <path>\t<text>` (written
/// beside and renamed over), `gi <path>\t<text>` (removed and made anew,
/// as Git checks a file out) or `gt <path>\t-` (`git checkout --` it), each
/// answered `done` once the file is closed. Passes at once unless the race
/// started it.
#[test]
fn writer() {
    let Some(port) = env::var_os(WRITER) else {
        return;
    };
    let port = port.to_str().unwrap();
    let mut out = TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
    out.set_nodelay(true).unwrap();
    let from = BufReader::new(out.try_clone().unwrap());
    for line in from.lines() {
        let line = line.unwrap();
        let (how, rest) = line.split_once(' ').unwrap();
        let (path, text) = rest.split_once('\t').unwrap();
        let path = Path::new(path);
        match how {
            "in" => fs::write(path, text).unwrap(),
            "gi" => {
                // As Git checks a file out: removed, made anew, written.
                let _ = fs::remove_file(path);
                let mut f = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .unwrap();
                f.write_all(text.as_bytes()).unwrap();
            }
            "gt" => {
                // Git itself puts the committed file back.
                let ok = Command::new("git")
                    .current_dir(path.parent().unwrap())
                    .args([
                        "checkout",
                        "--",
                        path.file_name().unwrap().to_str().unwrap(),
                    ])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .unwrap();
                assert!(ok.success(), "git checkout -- {}", path.display());
            }
            "mv" => {
                let tmp = path.with_extension("race-tmp");
                fs::write(&tmp, text).unwrap();
                fs::rename(&tmp, path).unwrap();
            }
            _ => panic!("{line}"),
        }
        out.write_all(b"done\n").unwrap();
    }
}

/// The writer, running: this binary running `writer` alone, connected.
struct Writer {
    child: Child,
    to: Option<TcpStream>,
    from: BufReader<TcpStream>,
}

impl Writer {
    fn start() -> Writer {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let child = Command::new(env::current_exe().unwrap())
            .args([
                "fresh::race::writer",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(WRITER, port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let (to, _) = listener.accept().unwrap();
        to.set_nodelay(true).unwrap();
        let from = BufReader::new(to.try_clone().unwrap());
        Writer {
            child,
            to: Some(to),
            from,
        }
    }

    /// Has the writer write `text` to `path` (`how`: `in` or `mv`), and
    /// waits until it has.
    fn write(&mut self, how: &str, path: &Path, text: &str) {
        let to = self.to.as_mut().unwrap();
        to.write_all(format!("{how} {}\t{text}\n", path.display()).as_bytes())
            .unwrap();
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "done");
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Its connection closed, `writer` returns and the binary exits.
        if let Some(to) = self.to.take() {
            let _ = to.shutdown(std::net::Shutdown::Both);
        }
        let _ = self.child.wait();
    }
}

/// What a race came to.
#[derive(Debug, Default)]
struct Outcome {
    n: usize,
    /// The shapes run, as digits.
    shapes: String,
    /// The marker's kind ([`Marker::name`]).
    marker: &'static str,
    misses: usize,
    /// Misses whose event came later with an ID at or below its
    /// barrier's marker (held in fseventsd: a flush hands these over).
    held: usize,
    /// Misses whose event came later with an ID above its barrier's
    /// marker (made after the marker: no flush can see them).
    after: usize,
    /// Misses never named by the three checks after them.
    lost: usize,
    /// Rounds that checked every file (events overflowed or came late).
    full: usize,
    took: Vec<Duration>,
}

impl Outcome {
    /// One line: the counts, and what a check took at the median and p99.
    fn line(&mut self, flush: bool) -> String {
        self.took.sort();
        let at = |q: f64| {
            let k = ((self.took.len().max(1) - 1) as f64 * q) as usize;
            self.took
                .get(k)
                .map_or(0.0, |d| d.as_micros() as f64 / 1000.0)
        };
        format!(
            "race: n={} shapes={} marker={} flush={flush} misses={} held={} after={} lost={} full={} p50={:.3}ms p99={:.3}ms",
            self.n,
            self.shapes,
            self.marker,
            self.misses,
            self.held,
            self.after,
            self.lost,
            self.full,
            at(0.5),
            at(0.99)
        )
    }
}

/// `name` as a number from the environment, or `default`.
fn knob(name: &str, default: usize) -> usize {
    env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The shapes a race runs unless told (`RYU_SESSION_RACE_SHAPES`): 39's
/// four.
const SHAPES: &str = "0123";

/// A race's knobs, from the environment.
struct Knobs {
    /// The shapes run in turn, by round.
    shapes: Vec<u8>,
    marker: Marker,
    /// The pause between a Git restore and the request
    /// (`RYU_SESSION_RACE_GAP_MS`).
    gap: Duration,
    /// Whether the watch traces (`RYU_SESSION_RACE_TRACE`, on unless `0`).
    trace: bool,
}

impl Knobs {
    /// `RYU_SESSION_RACE_SHAPES` (digits, [`SHAPES`] by default; 8 and 9
    /// dropped without git), `RYU_SESSION_RACE_MARK` (`create`, `rename`
    /// or `both`, [`Marker::DEFAULT`] otherwise), `RYU_SESSION_RACE_GAP_MS`
    /// and `RYU_SESSION_RACE_TRACE`.
    fn read() -> Knobs {
        let mut shapes: Vec<u8> = env::var("RYU_SESSION_RACE_SHAPES")
            .unwrap_or_else(|_| SHAPES.to_owned())
            .bytes()
            .filter(u8::is_ascii_digit)
            .map(|b| b - b'0')
            .collect();
        if shapes.iter().any(|s| *s >= 8) && !has_git() {
            eprintln!("race: no git on PATH: shapes 8 and 9 left out");
            shapes.retain(|s| *s < 8);
        }
        assert!(!shapes.is_empty(), "race: no shapes to run");
        let marker = env::var("RYU_SESSION_RACE_MARK")
            .ok()
            .and_then(|v| Marker::parse(&v))
            .unwrap_or(Marker::DEFAULT);
        Knobs {
            shapes,
            marker,
            gap: Duration::from_millis(knob("RYU_SESSION_RACE_GAP_MS", 0) as u64),
            trace: env::var_os("RYU_SESSION_RACE_TRACE").is_none_or(|v| v != "0"),
        }
    }
}

/// Whether `git` runs.
fn has_git() -> bool {
    Command::new("git")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `root` made a Git repository with `parts/a/r0.json`–`r2.json`
/// committed: what shapes 8 and 9 put back.
fn committed(root: &Path) {
    for i in 0..3 {
        fs::write(root.join(format!("parts/a/r{i}.json")), "committed").unwrap();
    }
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(root)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(ok.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "parts"]);
    git(&[
        "-c",
        "user.name=race",
        "-c",
        "user.email=race@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "race",
    ]);
}

/// This process writes `rel` and the watch takes it, as a daemon writes a
/// file someone then overwrites.
fn ours(root: &Path, w: &mut Watch, rel: String) -> String {
    ryu_doc::source::write_atomic(&root.join(&rel), b"ours").unwrap();
    w.changes();
    rel
}

/// Round `k`'s outside write in shape `s`: what the writer does and to
/// which file. Shapes 2, 4 and 8 first have this process write the file,
/// and shape 9 first has the writer tamper it, each change taken.
/// - 0: in place, over files only shapes 0 and 1 write;
/// - 1: beside and renamed over those;
/// - 2: in place, over this process's write;
/// - 3: in place, in a nested folder;
/// - 4: removed and made anew (as Git does), over this process's write;
/// - 5: in place, a new file each round;
/// - 6: in place, the same file every round;
/// - 7: beside and renamed to a new name each round;
/// - 8: `git checkout --`, over this process's write;
/// - 9: #1435's sequence: tampered in place, taken, then `git checkout --`.
fn round(
    s: u8,
    k: usize,
    root: &Path,
    w: &mut Watch,
    writer: &mut Writer,
) -> (&'static str, String) {
    match s {
        0 => ("in", format!("parts/a/f{}.json", k % 7)),
        1 => ("mv", format!("parts/a/f{}.json", k % 7)),
        2 => ("in", ours(root, w, format!("parts/a/g{}.json", k % 3))),
        3 => ("in", format!("parts/a/b/h{}.json", k % 5)),
        4 => ("gi", ours(root, w, format!("parts/a/s{}.json", k % 3))),
        5 => ("in", format!("parts/a/u{k}.json")),
        6 => ("in", "parts/a/same.json".to_owned()),
        7 => ("mv", format!("parts/a/v{k}.json")),
        8 => ("gt", ours(root, w, format!("parts/a/r{}.json", k % 3))),
        9 => {
            let rel = format!("parts/a/r{}.json", k % 3);
            writer.write("in", &root.join(&rel), &format!("tampered {k}"));
            w.changes();
            ("gt", rel)
        }
        _ => panic!("race: no shape {s}"),
    }
}

/// `n` rounds of an outside write followed at once by [`Watch::changes`],
/// in the shapes `RYU_SESSION_RACE_SHAPES` names ([`round`]), while this
/// process rewrites other files every `RYU_SESSION_RACE_LOAD_US`
/// microseconds (500 by default) so the event service is busy, as a
/// daemon's is in the middle of a script. `flush` sets [`Watch::flush`].
/// On macOS only `RYU_SESSION_RACE_LOAD_US=0` has missed (about 1 round in
/// 10,000 at 39's four shapes; ryucad 39): the default doesn't reproduce
/// #1389.
fn race(n: usize, flush: bool) -> Outcome {
    race_with(&Knobs::read(), n, flush)
}

/// [`race`] with its knobs given.
fn race_with(knobs: &Knobs, n: usize, flush: bool) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    fs::create_dir_all(root.join("parts/a/b")).unwrap();
    fs::create_dir_all(root.join("noise")).unwrap();
    let root = root.canonicalize().unwrap();
    if knobs.shapes.iter().any(|s| *s >= 8) {
        committed(&root);
    }
    let mut w = Watch::start(&root, &dir.path().join("marks"), |_| true).unwrap();
    w.marker(knobs.marker);
    let trace = dir.path().join("trace.txt");
    if knobs.trace {
        w.trace_to(&trace);
    }
    w.flush(flush);
    assert_eq!(w.changes(), Changes::All("the watch started"));
    let mut writer = Writer::start();
    let stop = Arc::new(AtomicBool::new(false));
    let pause = Duration::from_micros(knob("RYU_SESSION_RACE_LOAD_US", 500) as u64);
    let load = thread::spawn({
        let (stop, noise) = (Arc::clone(&stop), root.join("noise"));
        move || {
            let mut k = 0u64;
            while !stop.load(Ordering::Relaxed) {
                fs::write(noise.join(format!("n{}", k % 64)), k.to_string()).unwrap();
                k += 1;
                thread::sleep(pause);
            }
        }
    });
    let mut out = Outcome {
        n,
        shapes: knobs.shapes.iter().map(|s| s.to_string()).collect(),
        marker: knobs.marker.name(),
        ..Outcome::default()
    };
    for k in 0..n {
        let s = knobs.shapes[k % knobs.shapes.len()];
        let (how, rel) = round(s, k, &root, &mut w, &mut writer);
        // Only this write's events speak for it (#1436's review). In the
        // shapes that overwrite this process's own write (2, 4, 8), or the
        // writer's tamper (9), a late event of that write could still be
        // taken for it: events don't say whose they are.
        w.seen.0.lock().unwrap().ids.remove(&rel);
        // The trace is written out at each barrier: what comes after this
        // is the round's.
        let from = fs::metadata(&trace).map_or(0, |m| m.len());
        writer.write(how, &root.join(&rel), &k.to_string());
        if how == "gt" {
            thread::sleep(knobs.gap);
        }
        let started = Instant::now();
        let got = w.changes();
        out.took.push(started.elapsed());
        match got {
            Changes::All(_) => out.full += 1,
            Changes::Paths(p) if names(&p, &rel) => {}
            Changes::Paths(p) => {
                out.misses += 1;
                // The miss's own barrier, before any retry moves it.
                let barrier = w.seen.0.lock().unwrap().barrier_id;
                let mut named = false;
                for _ in 0..3 {
                    thread::sleep(Duration::from_millis(50));
                    named = match w.changes() {
                        Changes::All(_) => true,
                        Changes::Paths(p) => names(&p, &rel),
                    };
                    if named {
                        break;
                    }
                }
                let id = first_since(&w, &rel);
                let shape = class_of(named, id, barrier);
                match shape {
                    "lost" => out.lost += 1,
                    "held" => out.held += 1,
                    _ => out.after += 1,
                }
                let first: Vec<_> = p.iter().take(4).collect();
                for line in rounds_trace(&trace, from, &rel) {
                    eprintln!("race:   {line}");
                }
                eprintln!(
                    "race: round {k} ({how} {rel}) missed: {shape}, its write's first event {id} against its barrier's marker {barrier}, the check named {} path(s) {first:?}",
                    p.len()
                );
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    load.join().unwrap();
    out
}

/// The trace's lines since byte `from` that name `rel`, a marker or a
/// barrier: a missed round's evidence (ryucad 40).
fn rounds_trace(trace: &Path, from: u64, rel: &str) -> Vec<String> {
    let Ok(bytes) = fs::read(trace) else {
        return Vec::new();
    };
    let at = usize::try_from(from).unwrap_or(usize::MAX).min(bytes.len());
    String::from_utf8_lossy(&bytes[at..])
        .lines()
        .filter(|l| {
            l.ends_with(rel)
                || l.contains(" barrier ")
                || l.contains("/marks/")
                || l.contains("\\marks\\")
        })
        .map(str::to_owned)
        .collect()
}

/// Whether `named` covers `rel`: the file itself, or a folder it is in,
/// which a narrowed check walks (`Tracked::listed_at`).
fn names(named: &std::collections::BTreeSet<String>, rel: &str) -> bool {
    named.iter().any(|n| {
        rel == n
            || rel
                .strip_prefix(n.as_str())
                .is_some_and(|r| r.starts_with('/'))
    })
}

/// The lowest event ID `rel` has had since the race cleared it before its
/// write: that write's first event, or 0 if none came.
fn first_since(w: &Watch, rel: &str) -> u64 {
    w.seen.0.lock().unwrap().ids.get(rel).copied().unwrap_or(0)
}

/// What a miss was, from what followed it, against its own barrier's
/// marker (`barrier`, not a retry's):
/// - `lost` if no later check named it;
/// - `held` if its write's first event (`id`) is at or below the marker:
///   numbered before the request took its paths, so a flush would hand it
///   over;
/// - `after` otherwise (numbered after the marker, which no flush can
///   see), or when only a full check named it and none of its events came.
fn class_of(named: bool, id: u64, barrier: u64) -> &'static str {
    if !named {
        "lost"
    } else if id != 0 && id <= barrier {
        "held"
    } else {
        "after"
    }
}

#[test]
fn a_miss_is_classed_by_its_writes_first_event() {
    assert_eq!(class_of(false, 0, 10), "lost");
    assert_eq!(class_of(true, 9, 10), "held");
    assert_eq!(class_of(true, 12, 10), "after");
    // Named by a full check, no event of its own: not held.
    assert_eq!(class_of(true, 0, 10), "after");
}

/// #1436's review: a path's events from before its write are cleared, so
/// a miss named only by a full check can't read `held` from an older ID;
/// and a write's first event is judged against its own barrier, whatever
/// a retry's barrier says when it arrives.
#[test]
fn a_miss_is_judged_by_its_own_writes_events_and_barrier() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    fs::create_dir_all(&root).unwrap();
    let w = Watch::start(&root, &dir.path().join("marks"), |_| true).unwrap();
    let root = root.canonicalize().unwrap();
    let (roots, marks) = ([root.clone()], [dir.path().join("marks")]);
    let event = |id: u64| {
        let mut s = w.seen.0.lock().unwrap();
        super::note(
            &mut s,
            &root.join("a.json"),
            super::Origin { id, flags: 0 },
            &roots,
            &marks,
            |_| true,
        );
    };
    // An older round's event, then the race clears it before the write.
    event(5);
    w.seen.0.lock().unwrap().ids.remove("a.json");
    // Missed at barrier 10, then named only by a full check: no event.
    assert_eq!(class_of(true, first_since(&w, "a.json"), 10), "after");
    // A retry moves the barrier to 20; the write's events come at 15 and
    // 25. Counted late against the retry's barrier, but its first event is
    // above the miss's own: after.
    w.seen.0.lock().unwrap().barrier_id = 20;
    event(15);
    event(25);
    assert_eq!(first_since(&w, "a.json"), 15);
    assert_eq!(class_of(true, first_since(&w, "a.json"), 10), "after");
    // Its first event at or below the miss's own barrier: held.
    w.seen.0.lock().unwrap().ids.remove("a.json");
    event(9);
    event(30);
    assert_eq!(class_of(true, first_since(&w, "a.json"), 10), "held");
}

/// ryucad 40: every shape runs a round, and each round's write is named.
/// Git's shapes need git on PATH, and are left out without it.
#[test]
fn every_shape_runs() {
    let knobs = Knobs {
        shapes: (0..10).filter(|s| *s < 8 || has_git()).collect(),
        marker: Marker::DEFAULT,
        gap: Duration::ZERO,
        trace: true,
    };
    let mut out = race_with(&knobs, knobs.shapes.len() * 2, false);
    let line = out.line(false);
    eprintln!("{line}");
    if super::EVENTS_IN_ORDER {
        assert_eq!(out.misses, 0, "{line}");
    }
    assert_eq!(out.n, knobs.shapes.len() * 2);
}

/// ryucad 40: a miss's evidence is the trace's lines since its round
/// began that name its file, a marker or a barrier.
#[test]
fn a_rounds_trace_is_its_lines_since_it_began() {
    let dir = tempfile::tempdir().unwrap();
    let t = dir.path().join("trace.txt");
    fs::write(&t, "w1 5 event id=1 flags=0x0 /p/parts/a/f1.json\n").unwrap();
    let from = fs::metadata(&t).unwrap().len();
    let more = "w1 9 event id=2 flags=0x0 /p/noise/n1\n\
                w1 10 event id=3 flags=0x0 /d/marks/4\n\
                w1 11 event id=4 flags=0x0 /p/parts/a/f1.json\n\
                w1 12 barrier marker=4 id=3 us=7 paths={}\n";
    fs::OpenOptions::new()
        .append(true)
        .open(&t)
        .unwrap()
        .write_all(more.as_bytes())
        .unwrap();
    assert_eq!(
        rounds_trace(&t, from, "parts/a/f1.json"),
        [
            "w1 10 event id=3 flags=0x0 /d/marks/4",
            "w1 11 event id=4 flags=0x0 /p/parts/a/f1.json",
            "w1 12 barrier marker=4 id=3 us=7 paths={}",
        ]
    );
}

/// A race of `n` rounds, flushed when `RYU_SESSION_RACE_FLUSH=1`, its line
/// printed. Where events come in order (Linux, Windows) a miss fails it;
/// on macOS it only reports: FSEvents can number an outside write after a
/// later marker, which no barrier fixes (ryucad 39.B).
fn check(n: usize) {
    let flush = env::var_os("RYU_SESSION_RACE_FLUSH").is_some_and(|v| v == "1");
    let mut out = race(n, flush);
    let line = out.line(flush);
    eprintln!("{line}");
    // Strict where events come in order and the marker is the platform's;
    // another marker's run is a comparison.
    if super::EVENTS_IN_ORDER && out.marker == Marker::DEFAULT.name() {
        assert_eq!(out.misses, 0, "{line}");
    }
}

/// #1389: an outside write just before a check is named by it, every
/// round (`RYU_SESSION_RACE_N`, 200 by default).
#[test]
fn an_outside_processs_write_just_before_a_check_is_named() {
    check(knob("RYU_SESSION_RACE_N", 200));
}

/// The race at length: `RYU_SESSION_RACE_N` rounds (30,000 by default).
/// full.yml runs it on macOS, bars.yml on demand, mac-m4 by hand.
#[test]
#[ignore = "minutes: the race at length (RYU_SESSION_RACE_N rounds)"]
fn the_race_at_length() {
    check(knob("RYU_SESSION_RACE_N", 30_000));
}

/// The race's project as a product tracks it (ryucad 52.G): every file
/// under `parts/`, `noise/` not at all.
struct Parts;

impl super::Tracked for Parts {
    const NAME: &'static str = "race";
    fn listed(root: &Path) -> ryu_doc::error::Result<Vec<(std::path::PathBuf, fs::Metadata)>> {
        fn walk(
            dir: &Path,
            out: &mut Vec<(std::path::PathBuf, fs::Metadata)>,
        ) -> ryu_doc::error::Result<()> {
            for (p, m) in super::read_dir(dir)? {
                if m.is_dir() {
                    walk(&p, out)?;
                } else if m.is_file() {
                    out.push((p, m));
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        walk(&root.join("parts"), &mut out)?;
        Ok(out)
    }
    fn tracks(rel: &str) -> bool {
        rel.starts_with("parts/")
    }
    fn keep(rel: &str) -> bool {
        rel == "parts" || rel.starts_with("parts/")
    }
}

/// The shapes of [`round`] that need no watch of their own: an outside
/// write in place (0, 3, 5, 6) or renamed over (1, 7).
const WRITING_SHAPES: [u8; 6] = [0, 1, 3, 5, 6, 7];

/// ryucad 52.G (#1750): `n` rounds of an outside write followed at once by
/// a writing request's [`super::Fresh::check`] where events can come late
/// (`trust_events(false)`, macOS's way, on every platform), under the
/// race's noise (`RYU_SESSION_RACE_LOAD_US`). That check waits for no
/// marker and rests on the stamps alone, so each round's file must be
/// named whatever the platform's events do. Returns the misses.
fn writing_race(n: usize) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    fs::create_dir_all(root.join("parts/a/b")).unwrap();
    fs::create_dir_all(root.join("noise")).unwrap();
    let root = root.canonicalize().unwrap();
    let mut f = super::Fresh::open::<Parts>(&root).unwrap();
    f.watch::<Parts>(&dir.path().join("marks"), super::RESCAN);
    f.trust_events(false);
    f.check::<Parts>(false).unwrap();
    let mut writer = Writer::start();
    let stop = Arc::new(AtomicBool::new(false));
    let pause = Duration::from_micros(knob("RYU_SESSION_RACE_LOAD_US", 500) as u64);
    let load = thread::spawn({
        let (stop, noise) = (Arc::clone(&stop), root.join("noise"));
        move || {
            let mut k = 0u64;
            while !stop.load(Ordering::Relaxed) {
                fs::write(noise.join(format!("n{}", k % 64)), k.to_string()).unwrap();
                k += 1;
                thread::sleep(pause);
            }
        }
    });
    let mut misses = Vec::new();
    for k in 0..n {
        let rel = match WRITING_SHAPES[k % WRITING_SHAPES.len()] {
            0 => format!("parts/a/f{}.json", k % 7),
            1 => format!("parts/a/m{}.json", k % 7),
            3 => format!("parts/a/b/h{}.json", k % 5),
            5 => format!("parts/a/u{k}.json"),
            6 => "parts/a/same.json".to_owned(),
            _ => format!("parts/a/v{k}.json"),
        };
        let how = if matches!(WRITING_SHAPES[k % WRITING_SHAPES.len()], 1 | 7) {
            "mv"
        } else {
            "in"
        };
        writer.write(how, &root.join(&rel), &k.to_string());
        super::next_check_writes();
        let got = f.check::<Parts>(false).unwrap();
        if !got.iter().any(|(p, _)| *p == rel) {
            misses.push(format!("round {k} ({how} {rel}): the check named {got:?}"));
        }
    }
    stop.store(true, Ordering::Relaxed);
    load.join().unwrap();
    let s = f.status().unwrap();
    assert_eq!(s["write_checks"], serde_json::json!(n), "{s}");
    eprintln!("writing race: {n} rounds, {} missed; {s}", misses.len());
    misses
}

/// ryucad 52.G (#1750): a writing check where events can come late names
/// every outside write made just before it (`RYU_SESSION_RACE_N` rounds,
/// 200 by default), on every platform: it rests on the stamps, not on
/// events.
#[test]
fn a_writing_check_names_every_outside_write() {
    let misses = writing_race(knob("RYU_SESSION_RACE_N", 200));
    assert!(misses.is_empty(), "{misses:#?}");
}

/// [`a_writing_check_names_every_outside_write`] at length:
/// `RYU_SESSION_RACE_N` rounds, 30,000 by default. full.yml runs it on
/// macOS.
#[test]
#[ignore = "minutes: the writing race at length (RYU_SESSION_RACE_N rounds)"]
fn the_writing_race_at_length() {
    let misses = writing_race(knob("RYU_SESSION_RACE_N", 30_000));
    assert!(
        misses.is_empty(),
        "{} missed, first {misses:#?}",
        misses.len()
    );
}
