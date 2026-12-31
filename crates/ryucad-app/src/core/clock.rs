//! The frame clock (#1507, design 1384): where each frame of the window
//! goes, by named phases, so that a slow frame can say where it went
//! (`ui::exits` writes the line) and a stuck one which phase it is in
//! (the heartbeat). Pure: std only, no egui, so `core` can time itself.
//!
//! Time is exclusive: a phase entered inside another stops the outer
//! one's clock until it leaves, so `View::picker` rebuilt lazily inside
//! the hover's pick is charged to `picker`, not twice. Reports group a
//! phase under its parent in [`PHASES`].

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Every phase a frame is timed in, and the phase it is reported under.
/// Tiles are phases by their id (`core::layout::TILES`); the viewport's
/// own steps are under it.
pub const PHASES: &[(&str, Option<&str>)] = &[
    ("pump", None),
    ("decode", Some("pump")),
    ("tick", None),
    ("bars", None),
    ("viewport", None),
    ("picker", Some("viewport")),
    ("framing", Some("viewport")),
    ("hover", Some("viewport")),
    ("levels", Some("viewport")),
    ("uploads", Some("viewport")),
    ("trails", Some("viewport")),
    ("render", Some("viewport")),
    ("tree", None),
    ("properties", None),
    ("parameters", None),
    ("part", None),
    ("conflicts", None),
    ("changes", None),
    ("activity", None),
    ("history", None),
    ("releases", None),
    ("branches", None),
    ("bom", None),
    ("deps", None),
    ("shortcuts", None),
    ("section", None),
    ("explode", None),
    ("motion", None),
    ("equations", None),
    ("annotations", None),
    ("drawings", None),
    ("measures", None),
    ("assumptions", None),
    ("dialogs", None),
];

/// A phase's place in [`PHASES`].
pub fn index(name: &str) -> Option<usize> {
    PHASES.iter().position(|(n, _)| *n == name)
}

/// One frame's times: its whole length (`App::ui`'s) and each phase's
/// own, by its place in [`PHASES`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub total: Duration,
    pub own: Vec<Duration>,
}

impl Frame {
    /// A phase's own time: not counting the phases entered inside it.
    pub fn own(&self, name: &str) -> Duration {
        index(name)
            .and_then(|i| self.own.get(i).copied())
            .unwrap_or_default()
    }

    /// A phase's time with the phases [`PHASES`] puts under it.
    pub fn inclusive(&self, name: &str) -> Duration {
        let children: Duration = PHASES
            .iter()
            .filter(|(_, p)| *p == Some(name))
            .map(|(n, _)| self.own(n))
            .sum();
        self.own(name) + children
    }
    /// The frame in a line: `104 ms: viewport 89 (framing 81, uploads 5),
    /// pump 6 (decode 5), tree 1, other 2`. Top-level phases largest
    /// first, each with the phases under it in brackets, largest first;
    /// whole milliseconds, anything under one left out. `other` is what no
    /// phase covered.
    pub fn line(&self) -> String {
        use std::fmt::Write as _;
        let ms = |d: Duration| d.as_millis();
        let largest_first = |v: &mut Vec<(&str, Duration)>| {
            v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        };
        let mut tops: Vec<(&str, Duration)> = PHASES
            .iter()
            .filter(|(_, p)| p.is_none())
            .map(|(n, _)| (*n, self.inclusive(n)))
            .filter(|(_, d)| ms(*d) >= 1)
            .collect();
        largest_first(&mut tops);
        let mut out = format!("{} ms", ms(self.total));
        let mut sep = ": ";
        for (name, d) in &tops {
            let _ = write!(out, "{sep}{name} {}", ms(*d));
            sep = ", ";
            let mut kids: Vec<(&str, Duration)> = PHASES
                .iter()
                .filter(|(_, p)| *p == Some(*name))
                .map(|(n, _)| (*n, self.own(n)))
                .filter(|(_, d)| ms(*d) >= 1)
                .collect();
            largest_first(&mut kids);
            if !kids.is_empty() {
                let kids: Vec<String> = kids
                    .iter()
                    .map(|(n, d)| format!("{n} {}", ms(*d)))
                    .collect();
                let _ = write!(out, " ({})", kids.join(", "));
            }
        }
        let covered: Duration = self.own.iter().sum();
        let other = self.total.saturating_sub(covered);
        if ms(other) >= 1 {
            let _ = write!(out, "{sep}other {}", ms(other));
        }
        out
    }
}

struct Clock {
    began: Option<Instant>,
    own: Vec<Duration>,
    stack: Vec<usize>,
    since: Instant,
    last: Frame,
}

thread_local! {
    static CLOCK: RefCell<Clock> = RefCell::new(Clock {
        began: None,
        own: vec![Duration::ZERO; PHASES.len()],
        stack: Vec::new(),
        since: Instant::now(),
        last: Frame::default(),
    });
}

/// The innermost phase running on the frame thread (its index plus 1; 0
/// for none) and since when ([`started`]'s milliseconds): what the
/// heartbeat says of a frame still drawing.
static RUNNING: AtomicUsize = AtomicUsize::new(0);
static RUNNING_SINCE: AtomicU64 = AtomicU64::new(0);

fn started() -> Instant {
    static AT: OnceLock<Instant> = OnceLock::new();
    *AT.get_or_init(Instant::now)
}

fn note_running(top: Option<usize>, now: Instant) {
    RUNNING.store(top.map_or(0, |i| i + 1), Ordering::Relaxed);
    let ms = now.saturating_duration_since(started()).as_millis() as u64;
    RUNNING_SINCE.store(ms, Ordering::Relaxed);
}

/// Writes the phase the frame thread is in and for how long (`in
/// viewport › hover for 98 s`), allocating nothing: the heartbeat's and
/// the failure lines' words. False when no phase is running.
pub fn write_running(out: &mut impl std::fmt::Write) -> bool {
    let Some(i) = RUNNING.load(Ordering::Relaxed).checked_sub(1) else {
        return false;
    };
    let Some((name, parent)) = PHASES.get(i) else {
        return false;
    };
    let now = Instant::now()
        .saturating_duration_since(started())
        .as_millis() as u64;
    let secs = now.saturating_sub(RUNNING_SINCE.load(Ordering::Relaxed)) / 1000;
    let _ = match parent {
        Some(p) => write!(out, "in {p} › {name} for {secs} s"),
        None => write!(out, "in {name} for {secs} s"),
    };
    true
}

/// A frame begins: every phase's time is cleared.
pub fn begin() {
    let now = Instant::now();
    CLOCK.with_borrow_mut(|c| {
        c.began = Some(now);
        c.own.iter_mut().for_each(|d| *d = Duration::ZERO);
        c.stack.clear();
        c.since = now;
    });
    note_running(None, now);
}

/// Times `name` until the guard is dropped; a name that is no phase, or
/// a phase outside a frame, times nothing.
pub fn enter(name: &str) -> Guard {
    let Some(i) = index(name) else {
        return Guard { on: false };
    };
    let now = Instant::now();
    let on = CLOCK.with_borrow_mut(|c| {
        if c.began.is_none() {
            return false;
        }
        if let Some(&top) = c.stack.last() {
            c.own[top] += now - c.since;
        }
        c.stack.push(i);
        c.since = now;
        true
    });
    if on {
        note_running(Some(i), now);
        // After `since` moved to `now`: the sleep is the phase's own.
        delay(i);
    }
    Guard { on }
}

/// A phase being timed; dropping it ends the phase.
#[must_use = "a phase lasts as long as its guard"]
pub struct Guard {
    on: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.on {
            return;
        }
        let now = Instant::now();
        let top = CLOCK.with_borrow_mut(|c| {
            if let Some(i) = c.stack.pop() {
                c.own[i] += now - c.since;
            }
            c.since = now;
            c.stack.last().copied()
        });
        note_running(top, now);
    }
}

/// The phase a test has made slow (its place in [`PHASES`] plus 1; 0 for
/// none) and by how much, in microseconds ([`delay_for_tests`]).
#[cfg(any(test, feature = "testing"))]
static DELAY_PHASE: AtomicUsize = AtomicUsize::new(0);
#[cfg(any(test, feature = "testing"))]
static DELAY_US: AtomicU64 = AtomicU64::new(0);

/// Makes `name` take at least `d` each time the frame thread enters it,
/// charged to it, until the guard is dropped (#1652). A window test's
/// way to make one phase the slow one on purpose instead of relying on
/// how fast its adapter is. The window itself never sets one.
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub fn delay_for_tests(name: &str, d: Duration) -> Delay {
    let i = index(name).unwrap_or_else(|| panic!("{name} is no phase"));
    DELAY_US.store(
        u64::try_from(d.as_micros()).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
    DELAY_PHASE.store(i + 1, Ordering::Relaxed);
    Delay(())
}

/// A test's delay on a phase; dropping it ends the delay.
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
#[must_use = "the delay lasts as long as its guard"]
pub struct Delay(());

#[cfg(any(test, feature = "testing"))]
impl Drop for Delay {
    fn drop(&mut self) {
        DELAY_PHASE.store(0, Ordering::Relaxed);
        DELAY_US.store(0, Ordering::Relaxed);
    }
}

/// Sleeps the delay a test put on phase `i`, if any.
#[cfg(any(test, feature = "testing"))]
fn delay(i: usize) {
    if DELAY_PHASE.load(Ordering::Relaxed) == i + 1 {
        std::thread::sleep(Duration::from_micros(DELAY_US.load(Ordering::Relaxed)));
    }
}

/// No test can make a phase slow in a build that ships.
#[cfg(not(any(test, feature = "testing")))]
#[inline(always)]
fn delay(_: usize) {}

/// The frame ends: its times, kept as [`last`]; `None` outside a frame.
pub fn end() -> Option<Frame> {
    let now = Instant::now();
    let f = CLOCK.with_borrow_mut(|c| {
        let began = c.began.take()?;
        let f = Frame {
            total: now - began,
            own: c.own.clone(),
        };
        c.last = f.clone();
        Some(f)
    });
    note_running(None, now);
    f
}

/// The last frame this thread ended.
pub fn last() -> Frame {
    CLOCK.with_borrow(|c| c.last.clone())
}

/// How long a frame may take before the trace says so.
pub const SLOW_FRAME: Duration = Duration::from_millis(50);
/// At most one slow-frame line this often, so that a window slow on every
/// frame doesn't fill the trace.
pub const SLOW_EVERY: Duration = Duration::from_secs(10);

/// Which slow frames get a line: those over `bound`, at most one every
/// `every`, the next line counting those left out.
#[derive(Clone, Debug)]
pub struct SlowLog {
    pub bound: Duration,
    pub every: Duration,
    last: Option<Instant>,
    skipped: u32,
}

impl SlowLog {
    pub fn new(bound: Duration, every: Duration) -> SlowLog {
        SlowLog {
            bound,
            every,
            last: None,
            skipped: 0,
        }
    }

    /// The line to write for frame `f`, ended at `now`, if any.
    pub fn note(&mut self, now: Instant, f: &Frame) -> Option<String> {
        if f.total < self.bound {
            return None;
        }
        if self
            .last
            .is_some_and(|l| now.saturating_duration_since(l) < self.every)
        {
            self.skipped += 1;
            return None;
        }
        self.last = Some(now);
        let mut line = format!("slow frame: {}", f.line());
        if self.skipped > 0 {
            line.push_str(&format!(" (+{} slow frames since)", self.skipped));
            self.skipped = 0;
        }
        Some(line)
    }
}

/// The phase running is process-wide: unit tests that start frames (here
/// and in `ui::exits`) take turns.
#[cfg(test)]
pub(crate) fn test_serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tile_is_a_phase_and_every_parent_is_one() {
        for (tile, _) in crate::core::layout::TILES {
            assert!(index(tile).is_some(), "{tile} is no phase");
        }
        for (name, parent) in PHASES {
            if let Some(p) = parent {
                assert!(index(p).is_some(), "{name}'s parent {p} is no phase");
                assert!(
                    PHASES[index(p).unwrap()].1.is_none(),
                    "{p} is nested itself"
                );
            }
        }
        let mut names: Vec<&str> = PHASES.iter().map(|(n, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PHASES.len(), "a phase is named twice");
    }

    fn spin(d: Duration) {
        let t = Instant::now();
        while t.elapsed() < d {}
    }

    #[test]
    fn a_nested_phase_stops_its_outer_ones_clock() {
        let _one = test_serial();
        begin();
        {
            let _v = enter("viewport");
            spin(Duration::from_millis(4));
            {
                let _p = enter("picker");
                spin(Duration::from_millis(6));
            }
            spin(Duration::from_millis(2));
        }
        {
            let _t = enter("tree");
            spin(Duration::from_millis(3));
        }
        // Not a phase: times nothing, and isn't an error.
        drop(enter("nothing"));
        let f = end().unwrap();
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        // Lower bounds only: a busy runner can preempt a spin, so a phase
        // may run long but never short. Exclusive accounting shows in the
        // sum: counting the picker in the viewport's own time too would
        // make the phases' own times add up to more than the frame.
        assert!(ms(f.own("viewport")) >= 6.0, "{f:?}");
        assert!(ms(f.own("picker")) >= 6.0, "{f:?}");
        assert!(ms(f.inclusive("viewport")) >= 12.0, "{f:?}");
        assert!(ms(f.own("tree")) >= 3.0, "{f:?}");
        assert!(f.own.iter().sum::<Duration>() <= f.total, "{f:?}");
        assert!(f.total >= f.inclusive("viewport") + f.own("tree"));
        assert_eq!(last(), f);
        // A phase outside a frame times nothing.
        drop(enter("tree"));
        assert!(end().is_none());
    }

    fn frame(total: u64, own: &[(&str, u64)]) -> Frame {
        let mut f = Frame {
            total: Duration::from_millis(total),
            own: vec![Duration::ZERO; PHASES.len()],
        };
        for (n, ms) in own {
            f.own[index(n).unwrap()] = Duration::from_millis(*ms);
        }
        f
    }

    #[test]
    fn a_frames_line_puts_the_largest_first_and_nests_by_the_table() {
        let f = frame(
            104,
            &[
                ("viewport", 1),
                ("framing", 81),
                ("uploads", 5),
                ("picker", 2),
                ("hover", 0),
                ("pump", 1),
                ("decode", 5),
                ("activity", 7),
                ("tree", 1),
            ],
        );
        assert_eq!(
            f.line(),
            "104 ms: viewport 89 (framing 81, uploads 5, picker 2), activity 7, \
             pump 6 (decode 5), tree 1, other 1"
        );
        // Under a millisecond is left out, and "other" too.
        assert_eq!(frame(60, &[("tree", 60)]).line(), "60 ms: tree 60");
    }

    #[test]
    fn slow_frames_write_a_line_at_most_every_ten_seconds() {
        let mut log = SlowLog::new(Duration::from_millis(50), Duration::from_secs(10));
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(log.note(at(0), &frame(49, &[("tree", 49)])), None);
        assert_eq!(
            log.note(at(1), &frame(60, &[("tree", 60)])).as_deref(),
            Some("slow frame: 60 ms: tree 60")
        );
        assert_eq!(log.note(at(2), &frame(70, &[("tree", 70)])), None);
        assert_eq!(log.note(at(9), &frame(80, &[("tree", 80)])), None);
        assert_eq!(
            log.note(at(11), &frame(90, &[("tree", 90)])).as_deref(),
            Some("slow frame: 90 ms: tree 90 (+2 slow frames since)")
        );
        assert_eq!(
            log.note(at(22), &frame(55, &[("tree", 55)])).as_deref(),
            Some("slow frame: 55 ms: tree 55")
        );
    }

    #[test]
    fn the_phase_running_is_written_with_its_parent() {
        let _one = test_serial();
        let mut s = String::new();
        begin();
        assert!(!write_running(&mut s));
        let v = enter("viewport");
        let h = enter("hover");
        assert!(write_running(&mut s));
        assert!(s.starts_with("in viewport › hover for "), "{s}");
        assert!(s.ends_with(" s"), "{s}");
        drop(h);
        s.clear();
        assert!(write_running(&mut s));
        assert!(s.starts_with("in viewport for "), "{s}");
        drop(v);
        end();
        assert!(!write_running(&mut String::new()));
    }

    #[test]
    fn decoding_is_timed_as_decode_under_pump() {
        let _one = test_serial();
        begin();
        {
            let _p = enter("pump");
            let _d = enter("decode");
            spin(Duration::from_millis(2));
        }
        let f = end().unwrap();
        assert!(f.inclusive("pump") >= f.own("decode"));
        assert!(f.own("decode") >= Duration::from_millis(2));
        assert!(f.line().contains("(decode "), "{}", f.line());
    }

    /// A test's delay is charged to its phase, and only while its guard
    /// lives (#1652).
    #[test]
    fn a_tests_delay_is_charged_to_its_phase_until_dropped() {
        let _one = test_serial();
        let slow = delay_for_tests("tree", Duration::from_millis(3));
        begin();
        drop(enter("tree"));
        drop(enter("viewport"));
        let f = end().unwrap();
        // A sleep is never short: bounded below only.
        assert!(f.own("tree") >= Duration::from_millis(3), "{f:?}");
        assert_eq!(
            DELAY_PHASE.load(Ordering::Relaxed),
            index("tree").unwrap() + 1
        );
        drop(slow);
        assert_eq!(DELAY_PHASE.load(Ordering::Relaxed), 0);
        assert_eq!(DELAY_US.load(Ordering::Relaxed), 0);
    }
}
