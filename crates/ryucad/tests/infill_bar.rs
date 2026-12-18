//! Design 1480's gate bars over the committed infill bracket (ryufield
//! 1.C): the field's own rebuild (the part's recorded beside it),
//! classify, the 3MF cold and warm, and the cold export's peak heap, on
//! four threads. Ten times looser without RYUFIELD_BARS;
//! peak memory always at its bar.
//!
//! RYUFIELD_BARS=1 cargo test -p ryucad --release --test infill_bar -- --nocapture

use serde_json::{Value, json};
use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Counting;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = NOW.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static A: Counting = Counting;

const GIB: usize = 1 << 30;

fn call(s: &mut ryucad::session::Session, m: &str, p: Value) -> Value {
    ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
        .unwrap_or_else(|e| panic!("{m}: {e}"))
}

fn copy(from: &Path, to: &Path) {
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            std::fs::create_dir_all(&t).unwrap();
            copy(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the gate's bars run in a release build")]
fn the_infill_brackets_bars() {
    let loose = if std::env::var_os("RYUFIELD_BARS").is_some() {
        1.0
    } else {
        10.0
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/infill-bracket"),
        dir.path(),
    );
    let project = ryucad::doc::project::Project::load(dir.path()).unwrap();
    let part = project
        .part(&ryucad::doc::id::Id::parse("bracket", "part").unwrap())
        .unwrap()
        .clone();

    // The part's rebuild: the first meshes the distance sources, the
    // rest find them. Recorded as the part's (its B-rep features with
    // the field), not judged: the bar is the field's own.
    let rebuild = || {
        let t = Instant::now();
        let r = ryucad::rebuild::rebuild_part(&part);
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        (t.elapsed().as_secs_f64(), r)
    };
    let (first, r) = pool.install(rebuild);
    let mut times: Vec<f64> = (0..5).map(|_| pool.install(rebuild).0).collect();
    times.sort_by(f64::total_cmp);
    eprintln!(
        "part rebuild: first {:.1} ms, median {:.1} ms",
        first * 1e3,
        times[2] * 1e3
    );

    // The field's rebuild, sources cached (design 1480's bar): the
    // infill feature's own step (its tree compiled against the solids
    // before it, and bounded), as the rebuild runs it, timed alone.
    let infill = ryucad::doc::id::Id::parse("infill", "feature").unwrap();
    let Some(Ok(ryucad::doc::files::Feature::Field(feature))) = part.features.get(&infill) else {
        panic!("infill is a field feature")
    };
    let solids = ryucad::solid::Solids::of(&part);
    let field = || {
        let t = Instant::now();
        ryucad::field::build(&part, &solids, &infill, feature, &r).unwrap();
        t.elapsed().as_secs_f64()
    };
    let mut own: Vec<f64> = (0..9).map(|_| pool.install(field)).collect();
    own.sort_by(f64::total_cmp);
    eprintln!("field rebuild: median {:.1} µs", own[4] * 1e6);
    // Every bar is measured before any is judged, so one missed bar
    // doesn't hide the others' numbers.
    let mut missed = Vec::new();
    if own[4] >= 0.050 * loose {
        missed.push(format!("field rebuild median {:.1} µs", own[4] * 1e6));
    }

    // Classify at 0.2 mm.
    let Some(Ok(ryucad::rebuild::Output::Field(built))) = r
        .features
        .iter()
        .find(|(id, _)| *id == infill)
        .map(|(_, o)| o)
    else {
        panic!("infill is a field body")
    };
    let body = built.body.as_ref().unwrap();
    let t = Instant::now();
    let c = pool
        .install(|| body.field.classify(&ryukei::work::Work::unlimited()))
        .unwrap();
    let classify = t.elapsed().as_secs_f64();
    eprintln!("classify: {classify:.2} s, {} leaves", c.leaves.len());
    if classify >= 2.0 * loose {
        missed.push(format!("classify {classify:.2} s"));
    }
    let raw = pool
        .install(|| body.field.mesh(&c, &ryukei::work::Work::unlimited()))
        .unwrap();
    raw.check().unwrap();
    let v = body.field.volume(&c);
    assert!(
        (raw.volume() - v.value).abs() <= v.bound,
        "{} outside {v:?}",
        raw.volume()
    );
    drop((c, raw));

    // The 3MF cold, then warm, through a session; the peak of the cold.
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let out = dir.path().join("bracket.3mf");
    let export = |s: &mut ryucad::session::Session| {
        let t = Instant::now();
        let a = call(
            s,
            "export",
            json!({"part": "bracket", "out": out.to_str().unwrap(), "chord": "0.02 mm", "time_stamp": "2026-12-18T00:00:00"}),
        );
        (t.elapsed().as_secs_f64(), a)
    };
    let before = NOW.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let (cold, a) = pool.install(|| export(&mut s));
    let peak = PEAK.load(Ordering::Relaxed);
    let (warm, _) = pool.install(|| export(&mut s));
    eprintln!(
        "3mf: cold {cold:.1} s, warm {warm:.2} s, peak {:.2} GiB, {}",
        peak as f64 / GIB as f64,
        a["fields"]
    );
    if cold >= 20.0 * loose {
        missed.push(format!("3MF cold {cold:.1} s"));
    }
    if warm >= 2.0 * loose {
        missed.push(format!("3MF warm {warm:.2} s"));
    }
    if peak >= 2 * GIB {
        missed.push(format!("peak {:.2} GiB", peak as f64 / GIB as f64));
    }
    assert_eq!(a["fields"][0]["unresolved"], json!(0));

    // The same bytes on one thread.
    let four = std::fs::read(&out).unwrap();
    let mut s1 = ryucad::session::Session::open(dir.path()).unwrap();
    let one = dir.path().join("bracket-1.3mf");
    rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap().install(|| {
        call(&mut s1, "export", json!({"part": "bracket", "out": one.to_str().unwrap(), "chord": "0.02 mm", "time_stamp": "2026-12-18T00:00:00"}))
    });
    assert!(
        std::fs::read(&one).unwrap() == four,
        "the 3MF on one thread and four"
    );
    assert!(missed.is_empty(), "bars missed: {missed:?}");
}
