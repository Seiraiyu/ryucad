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
        let mut s = self.shared.state();
        s.queue.push_back((ticket, req, ask));
        if s.idle < s.queue.len() && s.open < most.max(1) {
            s.open += 1;
            let shared = Arc::clone(&self.shared);
            let (root, me) = (self.root.clone(), self.participant.clone());
            let (tx, wake) = (self.tx.clone(), self.wake.clone());
            std::thread::spawn(move || work::<A>(&shared, &root, me, &tx, &wake));
        }
        drop(s);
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
fn connect<A: Client>(root: &Path, participant: String) -> Option<Connection> {
    let endpoint = Endpoint::<A::Product>::for_project(root).ok()?;
    let mut conn = Connection::connect(&endpoint).ok()?;
    conn.call(&A::hello(Kind::Human, None, Some(participant)))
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

fn work<A: Client>(
    shared: &Shared<Req<A>>,
    root: &Path,
    me: String,
    tx: &Sender<Event>,
    wake: &Wake,
) where
    Req<A>: Call,
{
    let say = |e: Event| {
        if tx.send(e).is_ok() {
            wake();
        }
    };
    let Some(mut conn) = connect::<A>(root, me) else {
        // The others, if any, send what is queued.
        let mut s = shared.state();
        s.open -= 1;
        let stuck = s.open == 0 && !s.queue.is_empty() && !s.closed;
        drop(s);
        if stuck {
            say(Event::Lost);
        }
        return;
    };
    while let Some((ticket, req, ask)) = next(shared) {
        let mut note = |p: &serde_json::Value| {
            let params = p.clone();
            say(Event::Progress { ticket, params });
        };
        let answer = conn.call_noting(&req, &ask, &mut note);
        shared.state().running.remove(&ticket);
        match answer {
            Ok(answer) => say(Event::Answer { ticket, answer }),
            Err(_) => {
                say(Event::Lost);
                break;
            }
        }
    }
    // Closed before it is counted closed.
    drop(conn);
    shared.state().open -= 1;
}
