//! Connections of a link's own for requests the daemon works on side by
//! side (#2492): a connection's requests are answered one after another,
//! so one slow answer would hold back every request behind it. Opened as
//! requests come, no more than asked for, and each closed once there has
//! been nothing for it to send for [`LINGER`], or when the link goes.

use crate::link::{Client, Event, Req, Wake};
use ryu_session::client::{Call, Connection};
use ryu_session::endpoint::Endpoint;
use ryu_session::job::Ask;
use ryu_session::live::Kind;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long a connection waits for another request before it is closed.
pub(crate) const LINGER: Duration = Duration::from_secs(1);

struct State<R> {
    queue: VecDeque<(u64, R, Ask)>,
    /// The tokens of the requests being answered, by ticket.
    running: BTreeMap<u64, String>,
    open: usize,
    idle: usize,
    closed: bool,
}

struct Shared<R> {
    state: Mutex<State<R>>,
    more: Condvar,
}

impl<R> Shared<R> {
    fn state(&self) -> MutexGuard<'_, State<R>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues a request; whether a connection is to be opened for it, which
    /// is counted open already.
    fn queue(&self, job: (u64, R, Ask), most: usize) -> bool {
        let mut s = self.state();
        s.queue.push_back(job);
        let opens = s.idle < s.queue.len() && s.open < most.max(1);
        s.open += usize::from(opens);
        opens
    }
}

pub(crate) struct Pool<A: Client> {
    shared: Arc<Shared<Req<A>>>,
    root: PathBuf,
    participant: String,
    tx: Sender<Event>,
    wake: Wake,
}

impl<A: Client> Pool<A> {
    pub fn new(root: &Path, participant: &str, tx: Sender<Event>, wake: Wake) -> Self {
        Pool {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    queue: VecDeque::new(),
                    running: BTreeMap::new(),
                    open: 0,
                    idle: 0,
                    closed: false,
                }),
                more: Condvar::new(),
            }),
            root: root.to_owned(),
            participant: participant.to_owned(),
            tx,
            wake,
        }
    }

    /// Queues a request, and opens a connection for it if none waits and
    /// fewer than `most` are open.
    pub fn send(&self, ticket: u64, req: Req<A>, ask: Ask, most: usize) {
        if self.shared.queue((ticket, req, ask), most) {
            let shared = Arc::clone(&self.shared);
            let (root, me) = (self.root.clone(), self.participant.clone());
            let (tx, wake) = (self.tx.clone(), self.wake.clone());
            std::thread::spawn(move || work::<A>(&shared, &root, &me, &tx, &wake));
        }
        self.shared.more.notify_one();
    }

    /// Drops what isn't sent yet: its tickets, which nothing will answer,
    /// and the tokens of what is being answered.
    pub fn clear(&self) -> (Vec<u64>, Vec<String>) {
        let mut s = self.shared.state();
        let queued = s.queue.drain(..).map(|(t, ..)| t).collect();
        (queued, s.running.values().cloned().collect())
    }

    /// The connections open now.
    pub fn open(&self) -> usize {
        self.shared.state().open
    }
}

impl<A: Client> Drop for Pool<A> {
    fn drop(&mut self) {
        let mut s = self.shared.state();
        s.closed = true;
        s.queue.clear();
        drop(s);
        self.shared.more.notify_all();
    }
}

/// A connection to the daemon that is running, as `participant`: never one
/// started, as the link notices a daemon gone by itself.
fn connect<A: Client>(root: &Path, participant: &str) -> Option<Connection> {
    let endpoint = Endpoint::<A::Product>::for_project(root).ok()?;
    let mut conn = Connection::connect(&endpoint).ok()?;
    conn.call(&A::hello(Kind::Human, None, Some(participant.to_owned())))
        .ok()?
        .ok()?;
    Some(conn)
}

/// The next request for a connection to send; none once it is to close.
fn next<R>(shared: &Shared<R>) -> Option<(u64, R, Ask)> {
    let mut s = shared.state();
    loop {
        if s.closed {
            return None;
        }
        if let Some(job) = s.queue.pop_front() {
            s.running
                .insert(job.0, job.2.token.clone().unwrap_or_default());
            return Some(job);
        }
        s.idle += 1;
        let (back, late) = shared
            .more
            .wait_timeout(s, LINGER)
            .unwrap_or_else(PoisonError::into_inner);
        s = back;
        s.idle -= 1;
        if late.timed_out() && s.queue.is_empty() {
            return None;
        }
    }
}

/// Answers what is queued over a connection, until there has been nothing
/// for [`LINGER`], the pool goes, or `answer` says the connection broke.
/// Whether requests are left that no connection can be made for.
fn serve<R, C>(
    shared: &Shared<R>,
    connect: impl Fn() -> Option<C>,
    mut answer: impl FnMut(&mut C, (u64, R, Ask)) -> bool,
) -> bool {
    loop {
        let Some(mut conn) = connect() else {
            // The others, if any, send what is queued.
            let mut s = shared.state();
            s.open -= 1;
            return s.open == 0 && !s.queue.is_empty() && !s.closed;
        };
        let mut whole = true;
        while whole && let Some(job) = next(shared) {
            whole = answer(&mut conn, job);
        }
        // Closed before it is counted closed. A request queued in between
        // found this one still open, so it may have opened no other: this
        // one connects again for it.
        drop(conn);
        let mut s = shared.state();
        if !whole || s.closed || s.queue.is_empty() {
            s.open -= 1;
            return false;
        }
    }
}

fn work<A: Client>(shared: &Shared<Req<A>>, root: &Path, me: &str, tx: &Sender<Event>, wake: &Wake)
where
    Req<A>: Call,
{
    let say = |e: Event| {
        if tx.send(e).is_ok() {
            wake();
        }
    };
    let answer = |conn: &mut Connection, (ticket, req, ask): (u64, Req<A>, Ask)| {
        let mut note = |p: &serde_json::Value| {
            let params = p.clone();
            say(Event::Progress { ticket, params });
        };
        let answer = conn.call_noting(&req, &ask, &mut note);
        shared.state().running.remove(&ticket);
        let whole = answer.is_ok();
        say(match answer {
            Ok(answer) => Event::Answer { ticket, answer },
            Err(_) => Event::Lost,
        });
        whole
    };
    if serve(shared, || connect::<A>(root, me), answer) {
        say(Event::Lost);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A connection whose closing takes as long as another request takes to
    /// be queued.
    struct Slow<'a> {
        shared: &'a Shared<()>,
        late: &'a Cell<bool>,
    }

    impl Drop for Slow<'_> {
        fn drop(&mut self) {
            if self.late.take() {
                let opens = self.shared.queue((2, (), Ask::default()), 1);
                assert!(!opens, "the one closing is still counted");
            }
        }
    }

    #[test]
    fn a_request_queued_as_the_last_connection_closes_is_sent() {
        let shared = Shared {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                running: BTreeMap::new(),
                open: 0,
                idle: 0,
                closed: false,
            }),
            more: Condvar::new(),
        };
        assert!(shared.queue((1, (), Ask::default()), 1));
        let (late, sent) = (Cell::new(true), RefCell::new(Vec::new()));
        let connect = || {
            Some(Slow {
                shared: &shared,
                late: &late,
            })
        };
        let stuck = serve(&shared, connect, |_, (ticket, ..)| {
            sent.borrow_mut().push(ticket);
            true
        });
        assert!(!stuck);
        assert_eq!(*sent.borrow(), [1, 2]);
        let s = shared.state();
        assert_eq!((s.open, s.idle, s.queue.len()), (0, 0, 0));
    }
}
