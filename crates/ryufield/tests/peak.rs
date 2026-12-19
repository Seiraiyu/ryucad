//! The peak heap of a field's export path (ryufield 1.C, Task 11):
//! classify, mesh and simplify the gate's miniature at a fine resolution,
//! and hold the simplifier's peak above its input to a small multiple of
//! the raw mesh.

use ryufield::{Field, FieldMesh};
use ryukei::work::Work;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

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

fn bytes(m: &FieldMesh) -> usize {
    m.positions.len() * 24 + m.triangles.len() * 12
}

#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release, many minutes in debug")]
fn simplifys_peak_is_a_small_multiple_of_its_mesh() {
    let node = ryufield::testing::infill_bracket_miniature();
    let f = Field::new(&node, 2e-5).unwrap();
    let c = f.classify(&Work::unlimited()).unwrap();
    let m = f.mesh(&c, &Work::unlimited()).unwrap();
    let before = NOW.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let s = m.simplify(&f, &c, 2e-6, &Work::unlimited()).unwrap();
    let extra = PEAK.load(Ordering::Relaxed) - before;
    // The copy it works on (positions, triangles), one absorbed point a
    // vertex with its list's header, the pass's block lists, and the result.
    let bound = 5 * bytes(&m) + 48 * m.positions.len();
    eprintln!(
        "simplify: {} vertices, {} triangles, peak {extra} B above its input, bound {bound} B",
        m.positions.len(),
        m.triangles.len()
    );
    assert!(
        extra <= bound,
        "simplify's peak above its input {extra} > {bound}"
    );
    drop(s);
}
