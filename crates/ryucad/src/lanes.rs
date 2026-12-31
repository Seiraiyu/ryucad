//! Lanes: thread pools of a few threads each, one body meshed in each at a
//! time (#2492).
//!
//! In one pool shared by every body, a thread that waits inside one body
//! picks up another body's work meanwhile, so a quick body is held until a
//! slow one is done and a request's answer with it. In a lane nothing but
//! its own body's work is there to pick up. As many lanes as the machine
//! has threads, over every request: a few slow bodies then don't leave the
//! rest waiting, and each still meshes on up to [`WIDTH`] threads.

use rayon::ThreadPool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

/// The most threads one body is meshed on: more made a model of many slow
/// bodies slower, and one slow body no sooner (#2492).
const WIDTH: usize = 4;

struct Lanes {
    most: usize,
    state: Mutex<State>,
    back: Condvar,
}

#[derive(Default)]
struct State {
    free: Vec<ThreadPool>,
    /// How many are in use, their pools built or not.
    taken: usize,
    /// Scratch (`ZZ_WIDTH=0`): threads in use, and bodies waiting for one.
    used: usize,
    waiting: usize,
}

/// Scratch: `ZZ_WIDTH`, how many threads a body has; 0 shares out no more
/// than the machine's threads, one each while many wait and up to
/// [`WIDTH`] once few do.
fn zz_width() -> usize {
    static W: OnceLock<usize> = OnceLock::new();
    *W.get_or_init(|| {
        let w = std::env::var("ZZ_WIDTH").ok().and_then(|v| v.parse().ok());
        w.unwrap_or(WIDTH)
    })
}

fn lanes() -> &'static Lanes {
    static LANES: OnceLock<Lanes> = OnceLock::new();
    LANES.get_or_init(|| Lanes::new(rayon::current_num_threads()))
}

/// A lane taken, given back when dropped.
struct Lane<'a> {
    of: &'a Lanes,
    /// None where the system gives no more threads: the work runs in
    /// rayon's own pool then.
    pool: Option<ThreadPool>,
    share: usize,
}

impl Lanes {
    fn new(most: usize) -> Lanes {
        Lanes {
            most,
            state: Mutex::default(),
            back: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self) -> Lane<'_> {
        let shared = zz_width() == 0;
        let mut s = self.state();
        s.waiting += 1;
        while if shared {
            s.used >= self.most
        } else {
            s.taken >= self.most
        } {
            s = self.back.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        s.waiting -= 1;
        s.taken += 1;
        let share = match shared {
            true => ((self.most - s.used) / (s.waiting + 1)).clamp(1, WIDTH),
            false => self.most.min(zz_width()),
        };
        s.used += share;
        let had = s.free.iter().position(|p| p.current_num_threads() == share);
        let pool = had.map(|i| s.free.swap_remove(i));
        drop(s);
        let build = || rayon::ThreadPoolBuilder::new().num_threads(share).build();
        Lane {
            of: self,
            pool: pool.or_else(|| build().ok()),
            share,
        }
    }

    /// `f` of each index below `n`, each in a lane of its own, as many at
    /// once as there are lanes; what each made, in order.
    fn each<T: Send>(&self, n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
        let one = |i: usize| {
            let lane = self.take();
            match &lane.pool {
                Some(p) => p.install(|| f(i)),
                None => f(i),
            }
        };
        let threads = self.most.min(n);
        if threads <= 1 {
            return (0..n).map(one).collect();
        }
        let next = AtomicUsize::new(0);
        let work = || {
            let mut made = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    return made;
                }
                made.push((i, one(i)));
            }
        };
        let mut made: Vec<(usize, T)> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
            let join = |t: std::thread::ScopedJoinHandle<'_, _>| {
                t.join().unwrap_or_else(|p| std::panic::resume_unwind(p))
            };
            threads.into_iter().flat_map(join).collect()
        });
        made.sort_unstable_by_key(|(i, _)| *i);
        made.into_iter().map(|(_, t)| t).collect()
    }
}

impl Drop for Lane<'_> {
    fn drop(&mut self) {
        let mut s = self.of.state();
        s.taken -= 1;
        s.used -= self.share;
        s.free.extend(self.pool.take());
        drop(s);
        self.of.back.notify_all();
    }
}

/// `f` of each index below `n`, each in a lane; what each made, in order.
pub(crate) fn each<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    lanes().each(n, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rayon::prelude::*;
    use std::time::Duration;

    #[test]
    fn each_body_has_a_lane_and_no_more_run_at_once_than_there_are() {
        let l = Lanes::new(3);
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let run = || {
            l.each(20, |i| {
                let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(n, Ordering::SeqCst);
                assert_eq!(rayon::current_num_threads(), 3);
                std::thread::sleep(Duration::from_millis(2));
                now.fetch_sub(1, Ordering::SeqCst);
                i * i
            })
        };
        // Two requests share them.
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(run);
            (run(), a.join().unwrap())
        });
        let squares: Vec<usize> = (0..20).map(|i| i * i).collect();
        assert_eq!((&a, &b), (&squares, &squares));
        assert_eq!(most.load(Ordering::SeqCst), 3);
        let s = l.state();
        assert_eq!((s.taken, s.free.len()), (0, 3));
    }

    /// What the lanes are for: a body whose threads wait on each other
    /// never takes up another body's work.
    #[test]
    fn a_wait_inside_one_body_picks_up_nothing_of_anothers() {
        let l = Lanes::new(4);
        l.each(8, |i| {
            let own = std::thread::current().id();
            thread_local!(static BODY: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) });
            BODY.set(Some(i));
            (0..64).into_par_iter().for_each(|_| {
                if std::thread::current().id() == own {
                    assert_eq!(BODY.get(), Some(i));
                }
                std::thread::sleep(Duration::from_micros(50));
            });
            assert_eq!(BODY.get(), Some(i));
        });
    }

    #[test]
    fn a_panic_gives_its_lane_back_and_is_the_callers() {
        let l = Lanes::new(2);
        for _ in 0..3 {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                l.each(4, |i| assert!(i != 2, "body {i}"))
            }));
            let said = r.unwrap_err();
            assert_eq!(said.downcast_ref::<String>().unwrap(), "body 2");
        }
        assert_eq!(l.state().taken, 0);
        assert!(l.each(0, |i| i).is_empty());
    }
}
