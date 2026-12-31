//! Scratch (#2612): what the kept file colours of V0.2 take in memory.
use ryucad::proto::Request;
use ryucad::session::Session;
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

struct Count;
static LIVE: AtomicI64 = AtomicI64::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as i64, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as i64, Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Count = Count;

#[test]
#[ignore]
fn zz_size() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    ryucad::server::init(&root, None).unwrap();
    let mut s = Session::open(&root).unwrap();
    let call = |s: &mut Session, m: &str, p| {
        ryucad::server::handle(s, Request::from_rpc(m, Some(p)).unwrap()).unwrap()
    };
    call(&mut s, "import", json!({"solid": true, "path": std::env::var("ZZ_FILE").unwrap()}));
    for k in 0..3 {
        call(&mut s, "appearance.get", json!({}));
        let before = LIVE.load(Relaxed);
        let (parts, coloured, entries, solids) = ryucad::file_styles::zz_clear(&mut s);
        let took = before - LIVE.load(Relaxed);
        println!("SIZE {k}: {took} bytes for {parts} parts, {coloured} with colours, {entries} entries, {solids} bodies named: {:.0} an entry; all live {before}", took as f64 / entries.max(1) as f64);
    }
}
