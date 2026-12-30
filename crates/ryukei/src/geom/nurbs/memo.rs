//! The enclosures one operation has worked out: NURBS jets over boxes
//! (plan 15.C), by surface id and the box's bits, and what an extrusion's
//! offset and a pipe have in common along one parameter (ryukei 38.E). A
//! value is what the surface itself gives, so a hit and a miss give the
//! same bits, and clearing a full shard changes nothing but the time. And
//! which traces failed, with the units they spent
//! ([`crate::intersect::general::trace`] says when it may use that).
//!
//! An operation's table holds at most 16 × 16,384 boxes (some 90 MB) and
//! 16 × 1,024 strips of each kind (some 25 MB), before its maps' spare
//! room.

use super::NurbsSurface;
use crate::geom::jet::JVec;
use crate::interval::Interval;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;

type V3 = [Interval; 3];
/// A surface's id and a box of its parameters.
type BoxKey = (u64, [u64; 4]);
/// A surface's id and a range of the one parameter.
type StripKey = (u64, [u64; 2]);

/// What an extrusion's offset takes from its curve over a range of `u`,
/// whatever its `v`: the curve's point and first three derivatives, and
/// the unit normal's jets, `None` where the normal isn't certified.
pub(crate) type Wall = ([V3; 4], Option<JVec<Interval>>);

/// A pipe's spine point and frame `(c, e₁, e₂)` over a range of its
/// spine, whatever the angle; `None` where the frame isn't certified.
pub(crate) type SpineFrame = Option<[JVec<Interval>; 3]>;

/// The traces an operation has seen fail, by the two surfaces' ids in
/// order and the region's bounds, and the units each spent.
pub(crate) type TraceKey = ([u64; 2], [u64; 6]);

/// The most failed traces held before they are forgotten.
pub(crate) const FAILED_LIMIT: usize = 1 << 10;

/// How many locks a table is split under.
pub(crate) const SHARDS: usize = 16;

/// The most boxes a shard holds before it is emptied.
pub(crate) const SHARD_LIMIT: usize = 1 << 14;

/// The most strips a shard holds before it is emptied: each is up to
/// 900 bytes.
pub(crate) const STRIP_LIMIT: usize = 1 << 10;

/// The table of callers with no operation: it remembers nothing.
pub(crate) static NONE: Enclosures = Enclosures::none();

/// Values by key under [`SHARDS`] locks, `LIMIT` a shard at most.
struct Shards<K, V, const LIMIT: usize>([Mutex<HashMap<K, V>>; SHARDS]);

impl<const N: usize, V: Copy, const LIMIT: usize> Shards<(u64, [u64; N]), V, LIMIT>
where
    (u64, [u64; N]): Hash + Eq,
{
    fn new() -> Self {
        Self(core::array::from_fn(|_| Mutex::new(HashMap::new())))
    }

    /// The value at `key`, worked out by `f` where it isn't held.
    fn get(&self, key: (u64, [u64; N]), f: impl FnOnce() -> V) -> V {
        let h = key
            .1
            .iter()
            .fold(key.0.wrapping_mul(0x9e37_79b9_7f4a_7c15), |a, &x| {
                (a.rotate_left(13) ^ x).wrapping_mul(0x0100_0000_01b3)
            });
        let shard = &self.0[(h >> 32) as usize % SHARDS];
        if let Some(v) = lock(shard).get(&key) {
            return *v;
        }
        // Worked out outside the lock: another task may work out the same
        // value meanwhile, and both store the same bits.
        let v = f();
        let mut g = lock(shard);
        if g.len() >= LIMIT {
            g.clear();
        }
        g.insert(key, v);
        v
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.iter().map(|m| lock(m).len()).sum()
    }
}

/// What an operation remembers.
struct Tables {
    boxes: Shards<BoxKey, [V3; 6], SHARD_LIMIT>,
    walls: Shards<StripKey, Wall, STRIP_LIMIT>,
    frames: Shards<StripKey, SpineFrame, STRIP_LIMIT>,
    failed: Mutex<HashMap<TraceKey, u64>>,
}

/// One operation's tables of enclosures, shared by every meter of the
/// call ([`crate::work::Meter::enclosures`]).
pub(crate) struct Enclosures {
    tables: Option<Box<Tables>>,
}

impl core::fmt::Debug for Enclosures {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(if self.tables.is_some() {
            "Enclosures"
        } else {
            "Enclosures(none)"
        })
    }
}

impl Enclosures {
    pub(crate) fn new() -> Self {
        Self {
            tables: Some(Box::new(Tables {
                boxes: Shards::new(),
                walls: Shards::new(),
                frames: Shards::new(),
                failed: Mutex::new(HashMap::new()),
            })),
        }
    }

    /// A table that remembers nothing, for meters with no operation.
    pub(crate) const fn none() -> Self {
        Self { tables: None }
    }

    /// [`NurbsSurface::jet_box`] over `b`, remembered.
    pub(crate) fn jet_box(&self, s: &NurbsSurface, b: [[f64; 2]; 2]) -> [V3; 6] {
        let Some(t) = &self.tables else {
            return s.jet_box(b);
        };
        let bits = [b[0][0], b[0][1], b[1][0], b[1][1]].map(f64::to_bits);
        t.boxes.get((s.id(), bits), || s.jet_box(b))
    }

    /// The extrusion `id`'s [`Wall`] over `[u0, u1]`, `f`'s, remembered.
    pub(crate) fn wall(&self, id: u64, u: [f64; 2], f: impl FnOnce() -> Wall) -> Wall {
        match &self.tables {
            Some(t) => t.walls.get((id, u.map(f64::to_bits)), f),
            None => f(),
        }
    }

    /// The pipe `id`'s [`SpineFrame`] over `[s0, s1]`, `f`'s, remembered.
    pub(crate) fn frame(&self, id: u64, s: [f64; 2], f: impl FnOnce() -> SpineFrame) -> SpineFrame {
        match &self.tables {
            Some(t) => t.frames.get((id, s.map(f64::to_bits)), f),
            None => f(),
        }
    }

    /// The units the trace at `key` spent before it failed, if it did.
    pub(crate) fn failed(&self, key: &TraceKey) -> Option<u64> {
        lock(&self.tables.as_ref()?.failed).get(key).copied()
    }

    /// Notes that the trace at `key` failed, having spent `units`.
    pub(crate) fn note_failed(&self, key: TraceKey, units: u64) {
        let Some(t) = &self.tables else { return };
        let mut g = lock(&t.failed);
        if g.len() >= FAILED_LIMIT {
            g.clear();
        }
        g.insert(key, units);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.tables.as_ref().map_or(0, |t| t.boxes.len())
    }

    /// How many walls and frames it holds.
    #[cfg(test)]
    pub(crate) fn strips(&self) -> [usize; 2] {
        self.tables
            .as_ref()
            .map_or([0; 2], |t| [t.walls.len(), t.frames.len()])
    }
}

/// A shard's lock; a task that panicked holding it left whole entries
/// only, so the table is still sound.
fn lock<K, V>(m: &Mutex<HashMap<K, V>>) -> std::sync::MutexGuard<'_, HashMap<K, V>> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{KnotVector, Point3};

    /// A bicubic patch over `[0, 1]²`.
    fn bump() -> NurbsSurface {
        let k = KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
        let mut pts = Vec::new();
        for i in 0..4 {
            for j in 0..4 {
                let z = crate::math::sin(i as f64) * crate::math::cos(j as f64) / 4.0;
                pts.push(Point3::new(i as f64 / 3.0, j as f64 / 3.0, z));
            }
        }
        NurbsSurface::new([k.clone(), k], pts, None).unwrap()
    }

    #[test]
    fn a_remembered_enclosure_is_the_same_bits() {
        let s = bump();
        let table = Enclosures::new();
        let boxes = [
            [[0.0, 0.5], [0.0, 0.5]],
            [[0.25, 0.75], [0.1, 0.9]],
            [[0.0, 1.0], [0.0, 1.0]],
        ];
        for b in boxes {
            let fresh = s.jet_box(b);
            let first = table.jet_box(&s, b);
            let again = table.jet_box(&s, b);
            assert_eq!(format!("{fresh:?}"), format!("{first:?}"));
            assert_eq!(format!("{fresh:?}"), format!("{again:?}"));
        }
        assert_eq!(table.len(), 3);
        // A table that remembers nothing gives the same too.
        let none = Enclosures::none();
        assert_eq!(
            format!("{:?}", none.jet_box(&s, boxes[1])),
            format!("{:?}", s.jet_box(boxes[1]))
        );
        assert_eq!(none.len(), 0);
    }

    #[test]
    fn copies_share_an_id_and_new_surfaces_dont() {
        let a = bump();
        let b = a.clone();
        let c = bump();
        assert_eq!(a.id(), b.id());
        assert_ne!(a.id(), c.id());
        assert_eq!(a, c); // equality still by content
        assert_eq!(format!("{a:?}"), format!("{c:?}")); // and the text
    }

    #[test]
    fn a_full_shard_is_cleared_not_wrong() {
        let s = bump();
        let table = Enclosures::new();
        let n = SHARD_LIMIT * SHARDS + 10;
        for k in 0..n {
            let x = k as f64 / n as f64 * 0.5;
            let b = [[x, x + 0.1], [0.0, 0.5]];
            if k % 997 == 0 {
                assert_eq!(
                    format!("{:?}", table.jet_box(&s, b)),
                    format!("{:?}", s.jet_box(b))
                );
            } else {
                table.jet_box(&s, b);
            }
        }
        assert!(table.len() <= SHARD_LIMIT * SHARDS);
    }

    /// Ryukei 38.E (#1963, #2073): an extrusion's offset and a pipe give
    /// the same jets through a table as without one, over seeded boxes
    /// that share their ranges along the wall and the spine, and the
    /// table holds each range once.
    #[test]
    fn a_remembered_strip_is_the_same_bits() {
        use crate::geom::offset::tests::long_wall_offset;
        use crate::geom::pipe::tests::on_plane;
        use crate::geom::sheet::Sheet;
        let mut rng = ryukei_testkit::Lcg::new(0x38e3);
        let pipe = crate::geom::Surface::Pipe(std::sync::Arc::new(on_plane()));
        let wall = long_wall_offset();
        for (n, s) in [&wall, &pipe].into_iter().enumerate() {
            let table = Enclosures::new();
            let sheet = Sheet::of(s);
            let strips: Vec<[f64; 2]> = (0..12)
                .map(|_| {
                    let a = rng.next_f64(0.0, 0.9);
                    [a, a + rng.next_f64(1e-6, 0.05)]
                })
                .collect();
            let mut certified = 0;
            for k in 0..120 {
                let v = rng.next_f64(0.0, 0.8);
                let b = [strips[k % 12], [v, v + rng.next_f64(0.0, 0.2)]];
                let (fresh, held) = (sheet.jet_box(b), sheet.jet_box_in(b, &table));
                assert_eq!(format!("{fresh:?}"), format!("{held:?}"));
                certified += usize::from(fresh.is_some());
            }
            assert!(certified > 60, "{certified}");
            // A range over two of the offset's cells is two strips.
            let held = table.strips();
            assert!((12..=24).contains(&held[n]), "{held:?}");
            assert_eq!(held[1 - n], 0);
        }
    }

    /// A copy of a wall or a pipe shares its strips, one made anew
    /// doesn't, and neither the id nor the table shows in the text or in
    /// equality.
    #[test]
    fn walls_and_pipes_are_told_apart_by_id() {
        use crate::geom::Surface;
        use crate::geom::offset::tests::long_wall_offset;
        use crate::geom::pipe::tests::on_plane;
        let pipe = || Surface::Pipe(std::sync::Arc::new(on_plane()));
        let base = |s: &Surface| match s {
            Surface::Offset(o) => match o.base() {
                Surface::Extrusion(e) => (e.id(), format!("{e:?}")),
                _ => panic!("an extrusion"),
            },
            Surface::Pipe(p) => (p.id(), format!("{p:?}")),
            _ => panic!("a wall or a pipe"),
        };
        for (a, again) in [(long_wall_offset(), long_wall_offset()), (pipe(), pipe())] {
            assert_eq!(base(&a), base(&a.clone()));
            assert_eq!(a, again);
            let ((ia, ta), (ib, tb)) = (base(&a), base(&again));
            assert_ne!(ia, ib);
            assert_eq!(ta, tb);
            assert!(!ta.contains("id:"), "{ta}");
        }
    }

    #[test]
    fn a_full_strip_shard_is_emptied() {
        let table = Enclosures::new();
        let n = STRIP_LIMIT * SHARDS * 3;
        for k in 0..n {
            let x = k as f64;
            let at = [[Interval::point(x); 3]; 4];
            let got = table.wall(7, [x, x + 1.0], || (at, None));
            assert_eq!(format!("{got:?}"), format!("{:?}", (at, None::<()>)));
            assert!(table.frame(7, [x, x + 1.0], || None).is_none());
        }
        let held = table.strips();
        assert!(
            held.iter().all(|&h| 0 < h && h <= STRIP_LIMIT * SHARDS),
            "{held:?}"
        );
    }

    /// The table's own speed (plan 15.C Task 18): one surface's `jet_box`
    /// over the same 256 boxes twice, through a table and without.
    #[test]
    #[ignore = "a timing, run with --ignored --nocapture"]
    fn jet_box_hits() {
        let s = bump();
        let boxes: Vec<[[f64; 2]; 2]> = (0..256)
            .map(|k| {
                let (i, j) = ((k % 16) as f64 / 16.0, (k / 16) as f64 / 16.0);
                [[i, i + 1.0 / 16.0], [j, j + 1.0 / 16.0]]
            })
            .collect();
        let t = std::time::Instant::now();
        for _ in 0..2 {
            for &b in &boxes {
                std::hint::black_box(s.jet_box(b));
            }
        }
        let bare = t.elapsed();
        let table = Enclosures::new();
        let t = std::time::Instant::now();
        for _ in 0..2 {
            for &b in &boxes {
                std::hint::black_box(table.jet_box(&s, b));
            }
        }
        println!(
            "512 jet_box: {bare:?} bare, {:?} through a table",
            t.elapsed()
        );
    }
}
