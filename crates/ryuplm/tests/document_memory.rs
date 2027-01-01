//! Service-stored documents' bytes cost bounded memory (ryuplm 9,
//! #1059): a 64 MiB document added, uploaded, fetched into an empty cache
//! and written out, and written out again from a warm cache, outside the
//! catalogue and inside it, each step's heap peak under 8 MiB above the
//! live bytes it began with. Its own binary with one test, so nothing else allocates beside it; the
//! session answers in process, as `--no-daemon` does, against
//! `ryu_review::testing::Spool`, which streams.

use ryu_review::testing::Spool;
use ryuplm::docstore::{DocStore, around};
use ryuplm::documents::New;
use ryuplm::proto::Request;
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    let now = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: every call is passed to `System` unchanged; the counters only
// watch.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            grew(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        // SAFETY: as `alloc`.
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            grew(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` came from `System` with `l`.
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        // SAFETY: `p` came from `System` with `l`.
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            if new >= l.size() {
                grew(new - l.size());
            } else {
                LIVE.fetch_sub(l.size() - new, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const SIZE: u64 = 64 << 20;
const BOUND: usize = 8 << 20;

/// `f`'s answer, and its heap peak above the live bytes it began with.
fn peak<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let start = LIVE.load(Relaxed);
    PEAK.store(start, Relaxed);
    let t = f();
    (t, PEAK.load(Relaxed).saturating_sub(start))
}

fn bounded(step: &str, over: usize) {
    eprintln!("{step}: heap peak {over} bytes over its start");
    assert!(
        over < BOUND,
        "{step}: the heap peaked {over} bytes over where it began, past the {BOUND}-byte bound \
         for a {SIZE}-byte document"
    );
}

/// `SIZE` seeded bytes written to `path` a MiB at a time: their BLAKE3.
fn seeded(path: &Path) -> String {
    let mut f = std::fs::File::create(path).unwrap();
    let mut h = blake3::Hasher::new();
    let mut piece = vec![0u8; 1 << 20];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..SIZE >> 20 {
        for b in piece.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = x as u8;
        }
        h.update(&piece);
        f.write_all(&piece).unwrap();
    }
    h.finalize().to_hex().to_string()
}

/// The BLAKE3 of the file at `path`, read a MiB at a time.
fn hashed(path: &Path) -> String {
    let mut f = std::fs::File::open(path).unwrap();
    let mut h = blake3::Hasher::new();
    let mut piece = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut piece).unwrap();
        if n == 0 {
            break;
        }
        h.update(&piece[..n]);
    }
    h.finalize().to_hex().to_string()
}

fn cache_at(dir: &Path) {
    // SAFETY: this binary's one test sets it, between steps.
    unsafe { std::env::set_var(ryuplm::store::DIR_VAR, dir) };
}

#[test]
fn a_large_service_stored_document_goes_up_and_down_in_bounded_memory() {
    let top = tempfile::tempdir().unwrap();
    let root = top.path().join("cat");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    ryuplm::server::init(&root, None).unwrap();
    let spool_dir = top.path().join("service");
    std::fs::create_dir_all(&spool_dir).unwrap();
    let spool = Spool::start("acme/widgets", &spool_dir);
    let src = top.path().join("Big.pdf");
    let h = seeded(&src);

    let mut slot = None;
    let mut send = |r: Request| {
        ryuplm::server::handle_safely(&mut slot, None, None, &root, r).map(|a| a.result)
    };
    let open = || Ok(DocStore::at(&spool.url, "t", "acme/widgets"));
    let mut warnings = Vec::new();

    // Added with service storage: into this machine's cache, then up.
    cache_at(&top.path().join("cache-a"));
    let add = Request::DocumentAdd {
        file: Some(src.display().to_string()),
        number: Some("D-1".into()),
        next: None,
        fields: New {
            title: Some("Big".into()),
            ..Default::default()
        },
        storage: Some("service".into()),
        drive: None,
        expected_revision: None,
    };
    let (v, over) = peak(|| around(&mut send, &open, add, &mut warnings).unwrap());
    assert_eq!(v["uploaded"], json!([h]), "{v}");
    assert_eq!(hashed(&spool_dir.join(&h)), h);
    bounded("add and upload", over);

    // Another machine: an empty cache, so get fetches, then writes out.
    cache_at(&top.path().join("cache-b"));
    let out = top.path().join("got.pdf");
    let get = |out: &Path| Request::DocumentGet {
        document: "D-1".into(),
        rev: None,
        out: out.display().to_string(),
    };
    let ((), over) = peak(|| {
        around(&mut send, &open, get(&out), &mut warnings).unwrap();
    });
    assert_eq!(hashed(&out), h);
    assert_eq!(hashed(&top.path().join("cache-b/documents").join(&h)), h);
    bounded("get, fetched into an empty cache", over);

    // The same machine again: the warm cache, copied out only.
    std::fs::remove_file(&out).unwrap();
    let ((), over) = peak(|| {
        around(&mut send, &open, get(&out), &mut warnings).unwrap();
    });
    assert_eq!(hashed(&out), h);
    bounded("get from a warm cache", over);

    // Into the catalogue's own folder, where what a request writes is
    // followed (#2662).
    let inside = root.join("got.pdf");
    let ((), over) = peak(|| {
        around(&mut send, &open, get(&inside), &mut warnings).unwrap();
    });
    assert_eq!(hashed(&inside), h);
    bounded("get into the catalogue", over);
    assert!(warnings.is_empty(), "{warnings:?}");
}
