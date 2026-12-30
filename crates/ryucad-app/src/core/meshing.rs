//! The window's requests for display meshes while the daemon answers them
//! (#2268). The daemon answers a batch when all of it is meshed, so one
//! slow body held back every other body of its batch. A batch that stalls
//! is cancelled and asked for again in smaller requests: the daemon keeps
//! what it had meshed, so those answer at once, and the bodies that are
//! slow are left to be asked for last, together and never cancelled
//! again. Pure: the workspace sends, cancels and asks as this says.

use crate::core::model::BodyKey;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How long a request goes without starting another body, at least,
/// before it is stalled: every thread of the daemon is then on a body
/// that slow, or there is none left to start.
pub const STALLED: Duration = Duration::from_secs(5);
/// It is stalled no sooner than this many times the longest it has gone
/// before: a slow or busy machine takes longer over ordinary bodies.
const PACE: u32 = 4;
/// The least for what is asked for again, while others wait behind it. A
/// body wrongly taken for slow comes a little later, and little is lost:
/// slow ones are meshed together.
pub const PROBED: Duration = Duration::from_millis(300);
/// How many bodies a stalled batch is asked for again by.
pub const CHUNK: usize = 32;
/// A request that lacked at most this many meshes is held up by a few;
/// one that lacked more, having been asked for again already, is heavy
/// throughout, and is quickest left to run.
const FEW: u64 = 8;
/// How long such a request waits on its last bodies, all started, before
/// they are taken for slow beside the rest.
pub const STRAGGLES: Duration = Duration::from_secs(30);

/// How many slow bodies are asked for at once, for each thread of the
/// daemon. An answer comes when its last body is meshed, so fewer come
/// sooner; but threads idle at the end of each request, less the more it
/// holds.
const TOGETHER: usize = 8;
/// The most, as a first batch.
const MOST: usize = 256;

/// Bodies of one request, each with the hash it was asked for at.
pub type Bodies = Vec<(BodyKey, String)>;

/// Why a request was sent, which says what a stall does to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Try {
    /// As the window first asks.
    First,
    /// A piece of a batch that stalled, and whether it has stalled itself.
    /// `known`: what the daemon still lacks of it is slow, since the batch
    /// stalled with every body started.
    Chunk { again: bool, known: bool },
    /// One body of a request a few were holding up, `known` as a chunk's.
    Probe { known: bool },
    /// Slow bodies, together, once nothing else is asked for: never
    /// cancelled, or they might never come.
    Slow,
}

#[derive(Clone, Debug)]
struct Sent {
    bodies: Bodies,
    why: Try,
    /// What `request.cancel` names it by.
    token: String,
    /// When it last started a body, once it is meshing.
    at: Option<Instant>,
    /// How many meshes the daemon lacked for it, and of those how many it
    /// had not finished starting then, at most (lines are thinned out).
    total: u64,
    left: u64,
    /// The longest it has gone between two of its lines.
    gap: Duration,
    cancelled: bool,
}

/// The window's mesh requests on their way, by ticket.
#[derive(Clone, Debug, Default)]
pub struct Meshing {
    sent: BTreeMap<u64, Sent>,
    /// The bodies found slow, to be asked for last.
    slow: Bodies,
}

impl Meshing {
    /// Request `ticket` was sent for `bodies`.
    pub fn started(&mut self, ticket: u64, token: &str, bodies: Bodies, why: Try) {
        self.sent.insert(
            ticket,
            Sent {
                bodies,
                why,
                token: token.to_owned(),
                at: None,
                total: 0,
                left: 0,
                gap: Duration::ZERO,
                cancelled: false,
            },
        );
    }

    /// A progress line of `ticket`'s: the daemon sends one as it starts a
    /// body, never while it only waits.
    pub fn line(&mut self, ticket: u64, p: &Value, now: Instant) {
        if let Some(s) = self.sent.get_mut(&ticket)
            && p["phase"] == "mesh"
        {
            let n = |k: &str| p[k].as_u64().unwrap_or(0);
            s.total = n("total");
            s.left = s.total.saturating_sub(n("done"));
            if let Some(at) = s.at {
                s.gap = s.gap.max(now.saturating_duration_since(at));
            }
            // All meshed: what it waits for now isn't a body. A field's
            // body is meshed uncounted, in a step of none.
            let done = p["end"] == true || (s.total > 0 && s.left == 0);
            s.at = (!done).then_some(now);
        }
    }

    /// When `s` is stalled, if a stall would do anything to it.
    fn stalls(&self, s: &Sent) -> Option<Instant> {
        let at = s.at?;
        if s.cancelled {
            return None;
        }
        // Alone, it holds back only what waits behind it.
        let others = self.sent.len() > 1 || !self.slow.is_empty();
        match s.why {
            Try::Slow => None,
            _ if s.bodies.len() == 1 && !others => None,
            Try::Chunk { known: true, .. } | Try::Probe { known: true } => Some(at),
            Try::Chunk { again: true, .. } if s.total > FEW => {
                (s.left <= 1).then(|| at + STRAGGLES)
            }
            Try::Chunk { .. } => Some(at + PROBED.max(s.gap * PACE)),
            Try::Probe { .. } => Some(at + PROBED),
            _ => Some(at + STALLED.max(s.gap * PACE)),
        }
    }

    /// The tokens of the requests stalled at `now`, to cancel: each once.
    pub fn stalled(&mut self, now: Instant) -> Vec<String> {
        let due: Vec<u64> = (self.sent.iter())
            .filter(|(_, s)| self.stalls(s).is_some_and(|at| at <= now))
            .map(|(t, _)| *t)
            .collect();
        due.iter()
            .filter_map(|t| {
                let s = self.sent.get_mut(t)?;
                s.cancelled = true;
                Some(s.token.clone())
            })
            .collect()
    }

    /// When a request will next be stalled, for the window to wake then.
    pub fn due(&self) -> Option<Instant> {
        self.sent.values().filter_map(|s| self.stalls(s)).min()
    }

    /// Request `ticket` was answered, `cancelled` or not. The requests to
    /// send in its place when it was cancelled for stalling; `None` when
    /// its answer is the window's to take.
    pub fn answered(&mut self, ticket: u64, cancelled: bool) -> Option<Vec<(Bodies, Try)>> {
        let s = self.sent.remove(&ticket)?;
        if !(s.cancelled && cancelled) {
            return None;
        }
        if s.bodies.len() == 1 {
            self.slow.extend(s.bodies);
            return Some(Vec::new());
        }
        // Every body started and those left out longer than a stall: they
        // are the slow ones, and whatever the daemon lacks now is one.
        let known = match s.why {
            Try::Chunk { known: true, .. } => true,
            _ => s.total > 0 && s.left <= 1,
        };
        let (size, why) = match s.why {
            // In pieces first, whatever is left: at most eight requests,
            // not one a body, should the wait have been for something else.
            Try::First if s.bodies.len() > CHUNK => (
                CHUNK,
                Try::Chunk {
                    again: false,
                    known,
                },
            ),
            Try::Chunk { again: true, .. } => (1, Try::Probe { known }),
            _ if known || s.total <= FEW => (1, Try::Probe { known }),
            _ => (CHUNK, Try::Chunk { again: true, known }),
        };
        Some(s.bodies.chunks(size).map(|c| (c.to_vec(), why)).collect())
    }

    /// The next slow bodies to ask for, of one part, in one request, once
    /// nothing else is on its way: together, since the daemon meshes a
    /// request's bodies side by side, enough of them to keep its `threads`
    /// busy.
    pub fn take_slow(&mut self, threads: usize) -> Bodies {
        let Some(part) = self.slow.first().map(|((p, _), _)| p.clone()) else {
            return Vec::new();
        };
        if !self.sent.is_empty() {
            return Vec::new();
        }
        let most = (threads.max(1) * TOGETHER).min(MOST);
        let (mut take, mut keep) = (Vec::new(), Vec::new());
        for b in std::mem::take(&mut self.slow) {
            match b.0.0 == part && take.len() < most {
                true => take.push(b),
                false => keep.push(b),
            }
        }
        self.slow = keep;
        take
    }

    /// The daemon was lost, and with it every request.
    pub fn lost(&mut self) {
        *self = Meshing::default();
    }

    /// What the status line says while request `ticket` runs: the body it
    /// meshes, or how many, and how many more are still to come.
    pub fn label(&self, ticket: u64) -> Option<String> {
        let bodies = &self.sent.get(&ticket)?.bodies;
        let what = match bodies.as_slice() {
            [((part, body), _)] => format!("{part}/{body}"),
            [((part, _), _), ..] => format!("{} bodies of {part}", bodies.len()),
            [] => return None,
        };
        Some(match self.waiting().count() - bodies.len() {
            0 => format!("Meshing {what}"),
            more => format!("Meshing {what}, {more} more to come"),
        })
    }

    /// The bodies on their way or left for last, in the order they come.
    pub fn waiting(&self) -> impl Iterator<Item = &BodyKey> {
        let sent = self.sent.values().flat_map(|s| &s.bodies);
        sent.chain(&self.slow).map(|(k, _)| k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;

    /// A daemon as the window sees one: requests answered in the order
    /// sent, bodies meshed on four threads and kept through a cancel.
    /// `cost` is how long each body takes. Returns when each body came and
    /// how many requests were sent.
    fn run(cost: &[Duration], lines: Duration) -> (Vec<Duration>, usize) {
        run_on(4, true, cost, lines)
    }

    /// The same on `threads`, or as before #2268, no request ever cancelled
    /// (`stalls` false).
    fn run_on(
        threads: usize,
        stalls: bool,
        cost: &[Duration],
        lines: Duration,
    ) -> (Vec<Duration>, usize) {
        let t0 = Instant::now();
        let mut now = t0;
        let mut m = Meshing::default();
        let body = |i: usize| (("p".to_owned(), format!("b{i:03}")), format!("h{i}"));
        let index = |k: &BodyKey| k.1[1..].parse::<usize>().unwrap();
        let mut queue: std::collections::VecDeque<(u64, Bodies)> = Default::default();
        let mut sent = 0;
        let mut send = |m: &mut Meshing,
                        q: &mut std::collections::VecDeque<(u64, Bodies)>,
                        b: Bodies,
                        why: Try| {
            sent += 1;
            m.started(sent, &format!("w{sent}"), b.clone(), why);
            q.push_back((sent, b));
        };
        let all: Bodies = (0..cost.len()).map(body).collect();
        for b in all.chunks(256) {
            send(&mut m, &mut queue, b.to_vec(), Try::First);
        }
        let mut made: BTreeSet<usize> = BTreeSet::new();
        let mut came = vec![None; cost.len()];
        while let Some((ticket, bodies)) = queue.pop_front() {
            let mut todo: Vec<usize> = (bodies.iter().map(|(k, _)| index(k)))
                .filter(|i| !made.contains(i))
                .rev()
                .collect();
            let total = todo.len();
            // Each thread's body and when it is done.
            let mut on: Vec<(Instant, usize)> = Vec::new();
            let (mut started, mut line_at) = (0u64, None::<Instant>);
            let mut cancelled = false;
            loop {
                while on.len() < threads
                    && let Some(i) = todo.pop()
                {
                    on.push((now + cost[i], i));
                    started += 1;
                    // At most a line every `lines`, as the daemon's.
                    if line_at.is_none_or(|t| now - t >= lines) {
                        line_at = Some(now);
                        let p = json!({"phase": "mesh", "done": started - 1, "total": total});
                        m.line(ticket, &p, now);
                    }
                }
                let Some(next) = on.iter().map(|(t, _)| *t).min() else {
                    break;
                };
                if let Some(due) = m.due().filter(|d| stalls && *d < next) {
                    now = now.max(due);
                    assert_eq!(m.stalled(now), [format!("w{ticket}")]);
                    assert!(m.stalled(now).is_empty(), "cancelled once");
                    cancelled = true;
                    break;
                }
                now = next;
                on.retain(|(t, i)| {
                    let done = *t <= now;
                    if done {
                        made.insert(*i);
                    }
                    !done
                });
            }
            match m.answered(ticket, cancelled) {
                Some(again) => {
                    assert!(cancelled);
                    for (b, why) in again {
                        send(&mut m, &mut queue, b, why);
                    }
                }
                None => {
                    for (k, _) in &bodies {
                        came[index(k)] = Some(now - t0);
                    }
                }
            }
            let slow = m.take_slow(threads);
            if !slow.is_empty() {
                send(&mut m, &mut queue, slow, Try::Slow);
            }
        }
        assert!(m.waiting().next().is_none());
        let came = came.into_iter().map(|c| c.expect("every body comes"));
        (came.collect(), sent as usize)
    }

    const LINES: Duration = Duration::from_millis(100);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn one_slow_body_holds_back_no_other() {
        // #2268: a body of 300 s among 256, wherever it stands.
        for (at, quick) in [(0, 20), (100, 20), (255, 20), (7, 0), (7, 300)] {
            let mut cost = vec![ms(quick); 256];
            cost[at] = ms(300_000);
            let (came, sent) = run(&cost, LINES);
            let last = (came.iter().enumerate())
                .filter(|(i, _)| *i != at)
                .map(|(_, t)| *t)
                .max()
                .unwrap();
            // The quick ones' own time, and the stalls that found it.
            let own = ms(quick) * 256 / 3;
            assert!(last <= own + ms(8_000), "{at} {quick}: {last:?}");
            assert!(came[at] <= last + ms(300_000), "{at}: {:?}", came[at]);
            assert!(sent <= 1 + 8 + 1 + 32 + 1, "{sent}");
        }
    }

    #[test]
    fn many_slow_bodies_are_meshed_side_by_side() {
        // 40 slow bodies among 500: the quick ones come early, and the
        // last no later than in the two batches main leaves to run.
        for threads in [4, 8, 16] {
            for secs in [
                |_| 30,
                |_| 60,
                |_| 300,
                |k| 10 + 37 * k % 111,
                |k| 10 + 97 * k % 591,
            ] as [fn(u64) -> u64; 5]
            {
                let mut cost = vec![ms(20); 500];
                for k in 0..40 {
                    cost[k * 12 + k % 7] = ms(1000 * secs(k as u64));
                }
                let (came, sent) = run_on(threads, true, &cost, LINES);
                let (whole, _) = run_on(threads, false, &cost, LINES);
                let quick = (came.iter().zip(&cost)).filter(|(_, c)| **c == ms(20));
                let quick = *quick.map(|(t, _)| t).max().unwrap();
                assert!(quick < ms(45_000), "{threads}: {quick:?}");
                let (last, was) = (came.iter().max().unwrap(), whole.iter().max().unwrap());
                assert!(*last < *was * 11 / 10, "{threads}: {last:?}, was {was:?}");
                assert!(sent < 530, "{sent}");
            }
        }
    }

    #[test]
    fn a_batch_that_moves_is_never_split() {
        // Slow machine: a second a body, 40 batches.
        assert_eq!(run(&vec![ms(1_000); 256 * 40], LINES).1, 40);
        // Whatever the bodies take, in turn, short of a stall.
        let mixed: Vec<Duration> = (0..256).map(|i| ms([1, 40, 3_500][i % 3])).collect();
        assert_eq!(run(&mixed, LINES).1, 1);
    }

    #[test]
    fn a_busy_machines_batch_is_judged_by_its_own_pace() {
        // Ordinary bodies, a few of which take 7.5 s of a busy machine.
        let mut cost = vec![ms(2_000); 256];
        cost[200..204].fill(ms(7_500));
        assert_eq!(run(&cost, LINES).1, 1);
    }

    #[test]
    fn bodies_heavy_throughout_come_in_pieces_and_little_is_lost() {
        let cost = vec![ms(10_000); 256];
        let whole = ms(10_000) * 256 / 4;
        let (came, sent) = run(&cost, LINES);
        let last = *came.iter().max().unwrap();
        assert!(last < whole * 5 / 4, "{last:?} of {whole:?}");
        assert!(came.iter().min().unwrap() < &(whole / 4), "{came:?}");
        assert!(sent < 200, "{sent}");
    }

    #[test]
    fn a_step_that_counts_no_bodies_stalls_until_it_ends() {
        // As a field's body is meshed; and as a cached batch ends.
        let mut m = Meshing::default();
        let b = |s: &str| (("p".to_owned(), s.to_owned()), s.to_owned());
        let now = Instant::now();
        m.started(1, "w1", vec![b("a"), b("c")], Try::First);
        let mut line = json!({"phase": "mesh", "done": 0, "total": 0});
        m.line(1, &line, now);
        assert_eq!(m.due(), Some(now + STALLED));
        line["end"] = json!(true);
        m.line(1, &line, now);
        assert_eq!(m.due(), None);
        // A rebuild before the meshes is no stall.
        m.line(1, &json!({"phase": "rebuild", "done": 0, "total": 9}), now);
        assert_eq!(m.due(), None);
    }

    #[test]
    fn a_slow_body_is_cancelled_no_more_once_it_is_last() {
        let mut m = Meshing::default();
        let b = |s: &str| (("p".to_owned(), s.to_owned()), s.to_owned());
        let now = Instant::now();
        let line = json!({"phase": "mesh", "done": 0, "total": 1});
        // Alone, with nothing behind it, it is left to finish.
        m.started(1, "w1", vec![b("a")], Try::First);
        m.line(1, &line, now);
        assert_eq!(m.due(), None);
        // Another waits behind it: it gives way, and comes last.
        m.started(2, "w2", vec![b("c")], Try::First);
        assert_eq!(m.due(), Some(now + STALLED));
        assert_eq!(m.stalled(now + STALLED), ["w1"]);
        assert_eq!(m.answered(1, true), Some(Vec::new()));
        assert!(m.take_slow(4).is_empty());
        assert_eq!(m.waiting().count(), 2);
        assert_eq!(m.label(2).unwrap(), "Meshing p/c, 1 more to come");
        assert_eq!(m.answered(2, false), None);
        assert_eq!(m.take_slow(4), [b("a")]);
        m.started(3, "w3", vec![b("a")], Try::Slow);
        m.started(4, "w4", vec![b("d")], Try::First);
        m.line(3, &line, now);
        assert_eq!(m.due(), None);
        // A cancel someone else asked for is the window's to take.
        assert_eq!(m.answered(3, true), None);
    }
}
