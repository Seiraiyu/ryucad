//! What is being made now, so two requests that want the same thing at the
//! same time make it once (#2492): two windows of one project ask for the
//! same bodies' meshes side by side.

use ryu_session::job::Job;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How often a wait looks whether its request was cancelled.
const LOOK: Duration = Duration::from_millis(20);

/// The things being made, by key.
#[derive(Debug)]
pub struct Making<T>(Mutex<BTreeMap<Vec<u8>, Arc<Slot<T>>>>);

impl<T> Default for Making<T> {
    fn default() -> Self {
        Making(Mutex::default())
    }
}

/// One of them: nothing until its maker is done, then what it made, or
/// `None` if it stopped (cancelled, or a panic).
#[derive(Debug)]
pub struct Slot<T> {
    made: Mutex<Option<Option<T>>>,
    done: Condvar,
}

/// Who makes it: the caller, who then says what it made, or another
/// request, which it waits for.
pub enum Claim<'a, T> {
    Mine(Mine<'a, T>),
    Theirs(Arc<Slot<T>>),
}

/// The caller's own claim. Dropped without [`Mine::give`], those who wait
/// hear that nothing was made.
pub struct Mine<'a, T> {
    of: &'a Making<T>,
    key: Vec<u8>,
    slot: Arc<Slot<T>>,
    made: Option<T>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T> Making<T> {
    pub fn claim(&self, key: Vec<u8>) -> Claim<'_, T> {
        let mut all = held(&self.0);
        if let Some(s) = all.get(&key) {
            return Claim::Theirs(Arc::clone(s));
        }
        let slot = Arc::new(Slot {
            made: Mutex::new(None),
            done: Condvar::new(),
        });
        all.insert(key.clone(), Arc::clone(&slot));
        Claim::Mine(Mine {
            of: self,
            key,
            slot,
            made: None,
        })
    }
}

impl<T> Mine<'_, T> {
    /// What was made, for whoever waits.
    pub fn give(mut self, made: T) {
        self.made = Some(made);
    }

    /// Whether another request was told of this claim.
    #[cfg(test)]
    pub fn is_awaited(&self) -> bool {
        Arc::strong_count(&self.slot) > 2
    }
}

impl<T> Drop for Mine<'_, T> {
    fn drop(&mut self) {
        held(&self.of.0).remove(&self.key);
        *held(&self.slot.made) = Some(self.made.take());
        self.slot.done.notify_all();
    }
}

impl<T: Clone> Slot<T> {
    /// What its maker made; `None` if it made nothing, or `job` was
    /// cancelled first.
    pub fn wait(&self, job: &Job) -> Option<T> {
        let mut made = held(&self.made);
        loop {
            if let Some(m) = &*made {
                return m.clone();
            }
            if job.is_cancelled() {
                return None;
            }
            made = self
                .done
                .wait_timeout(made, LOOK)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn theirs(m: &Making<u32>) -> Arc<Slot<u32>> {
        match m.claim(b"k".to_vec()) {
            Claim::Theirs(s) => s,
            Claim::Mine(_) => panic!("it is being made"),
        }
    }

    #[test]
    fn whoever_waits_gets_what_was_made_or_hears_that_nothing_was() {
        let m = Making::default();
        for gives in [true, false] {
            let Claim::Mine(mine) = m.claim(b"k".to_vec()) else {
                panic!("nobody makes it")
            };
            assert!(matches!(m.claim(b"other".to_vec()), Claim::Mine(_)));
            let slot = theirs(&m);
            let got = std::thread::scope(|s| {
                let got = s.spawn(|| slot.wait(&Job::default()));
                if gives {
                    mine.give(7);
                } else {
                    drop(mine);
                }
                got.join().unwrap()
            });
            assert_eq!(got, gives.then_some(7));
            assert!(held(&m.0).is_empty());
        }
    }

    #[test]
    fn a_maker_that_panics_leaves_nobody_waiting() {
        let m = Making::default();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|s| {
            let mine = m.claim(b"k".to_vec());
            let slot = theirs(&m);
            let maker = s.spawn(move || {
                let _mine = mine;
                rx.recv().unwrap();
                panic!("while making it");
            });
            let got = s.spawn(move || slot.wait(&Job::default()));
            tx.send(()).unwrap();
            assert_eq!(got.join().unwrap(), None);
            assert!(maker.join().is_err());
        });
        assert!(matches!(m.claim(b"k".to_vec()), Claim::Mine(_)));
    }

    #[test]
    fn a_wait_ends_when_its_own_request_is_cancelled() {
        let m = Making::default();
        let _mine = m.claim(b"k".to_vec());
        let slot = theirs(&m);
        let flag = Arc::new(AtomicBool::new(false));
        let job = Job::new("t", "p", "mesh.get", Arc::clone(&flag));
        std::thread::scope(|s| {
            let got = s.spawn(|| slot.wait(&job));
            flag.store(true, Ordering::SeqCst);
            assert_eq!(got.join().unwrap(), None);
        });
    }
}
