//! A product's session daemon: one long-running process per project that
//! keeps the loaded project in memory. It serves newline-delimited
//! JSON-RPC 2.0 on the project's [`Endpoint`], one request at a time, in
//! the order they reached the lock (`fifo`) (but for slow work a request
//! prepares without the lock, [`Serve::prepare`]). The
//! requests and the session are the product's ([`Serve`]); the loop, the
//! subscriptions, idling out and shutting down are the same for every
//! product.

use crate::Serve;
use crate::endpoint::Endpoint;
use crate::job::{Ask, Job};
use crate::live::{Kind, Live};
use crate::notify::{self, Subscriber, Topics};
use crate::rpc::{Answer, Raw, parse_request_line, result_line, rpc_response, write_raw_response};
use interprocess::local_socket::{ListenerOptions, Stream, prelude::*};
use ryu_doc::error::{Code, Error, Result};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

mod fifo;
use fifo::{Fifo, FifoGuard};

/// How long a daemon waits for a request before it exits.
pub const DEFAULT_IDLE: Duration = Duration::from_secs(30 * 60);

/// The identity of the folder at `path` (#1288): its device and inode on
/// Unix, so a folder deleted and made again at the same path reads as
/// another. `None` where the platform gives none (Windows won't delete a
/// folder a daemon works in), or when no folder is there.
pub fn folder_id(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path)
            .ok()
            .map(|m| format!("{}:{}", m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// How long a daemon asked to shut down waits for the session's lock
/// before it goes anyway (#1028): under the client's 30 s stop wait, so a
/// stop that was answered sees the daemon gone.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(25);

/// Set (to anything) in a daemon's environment, it takes `daemon.hold`
/// `{ms}`: the session's lock held for `ms`, deaf to cancels, as a request
/// stuck in work that never reaches a boundary would be (#1028). For
/// tests of the shutdown; read once, at the first request.
pub const TEST_HOLD_VAR: &str = "RYU_SESSION_TEST_HOLD";

/// Milliseconds a daemon waits before it takes connections, as on a machine
/// too busy to start it (#1875). For tests.
pub const TEST_START_VAR: &str = "RYU_SESSION_TEST_START";

fn test_hold() -> bool {
    static HOLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HOLD.get_or_init(|| std::env::var_os(TEST_HOLD_VAR).is_some())
}

/// What the loop does with a request before the product sees it.
pub enum Control {
    /// `daemon.status`: answered by the loop. With `timings`, what the
    /// daemon spent by method too (#849).
    Status { timings: bool },
    /// `daemon.shutdown`: answered, then the daemon stops.
    Shutdown,
    /// `subscribe` to these topics (all when empty).
    Subscribe(Vec<String>),
    /// `session.hello`: the product answers it with `participant`, which
    /// the connection then is. `window` when it is a new app window (a
    /// human, not joining a participant it already has).
    Hello { window: bool },
    /// `request.cancel`: answered by the loop without the session's lock.
    /// Cancels the caller's running request `token`: the connection's
    /// participant's, or with no hello, the agent `name`'s (`agent` when
    /// `None`), as the CLI's Ctrl+C asks on a connection of its own.
    Cancel { token: String, name: Option<String> },
    /// Anything else: the product's.
    Request,
}

/// The identity of the socket file at `address` (#2818): its device, inode
/// and when it was made, so that another daemon's at the same address
/// reads as another, one that got a deleted one's inode too. `None` when
/// no file is there, and for a pipe, which goes with its daemon.
pub(crate) fn socket_id(address: &str) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(address)
            .ok()
            .map(|m| format!("{}:{}:{}.{}", m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
    }
    #[cfg(not(unix))]
    {
        let _ = address;
        None
    }
}

/// Deletes the socket file at `address` if it is still the one `id` names:
/// by address alone, a daemon whose file had gone deleted that of the one
/// started in its place, which nothing could then reach (#2818).
fn remove_socket(address: &str, id: Option<&str>) {
    if id.is_some() && socket_id(address).as_deref() == id {
        let _ = std::fs::remove_file(address);
    }
}

/// How long a socket file nobody answers on is given before it is taken for
/// a crashed daemon's: one just starting has its file a moment before it
/// listens.
const LISTENS_WITHIN: Duration = Duration::from_millis(50);

/// Deletes the socket file `id` at `endpoint`, which nobody answered on,
/// unless a daemon answers there after all.
pub(crate) fn remove_deserted<P>(endpoint: &Endpoint<P>, id: Option<&str>) {
    if id.is_none() {
        return;
    }
    std::thread::sleep(LISTENS_WITHIN);
    if endpoint.name().and_then(Stream::connect).is_err() {
        remove_socket(&endpoint.address, id);
    }
}

struct State<P: Serve> {
    root: PathBuf,
    /// Its folder's identity when it started ([`folder_id`]).
    folder: Option<String>,
    endpoint: Endpoint<P>,
    /// Its own socket file ([`socket_id`]), noted once bound.
    socket: Option<String>,
    idle: Duration,
    started: Instant,
    last: Mutex<Instant>,
    /// Requests read and not yet answered (#1803): while any is, the
    /// daemon isn't idle, however long ago it started. Changed and read
    /// under `last`'s lock, so the watcher's idle stop and a request's
    /// start never cross.
    inflight: AtomicUsize,
    /// When a request last started or finished: how long the daemon has
    /// been quiet, for coalesced publishes (#849). Unlike `last`, the
    /// watcher never sets it.
    asked: Mutex<Instant>,
    core: Fifo<Core<P>>,
    /// Long requests running now, by participant and token: what
    /// `request.cancel` sets.
    running: Mutex<BTreeMap<(String, String), Running>>,
    /// Subscriptions to the `progress` topic.
    progress: Mutex<Vec<Arc<Subscriber<P::Topic>>>>,
    /// Numbers tokens for long requests sent without one.
    tokens: AtomicU64,
}

impl<P: Serve> State<P> {
    /// For a daemon that has bound `endpoint`.
    fn new(root: &Path, endpoint: Endpoint<P>, idle: Duration) -> Arc<State<P>> {
        let mut live = Live::with_poll(P::poll_ms());
        let (quiet, max) = P::publish_ms();
        live.coalesce = crate::publish::Coalesce::new(quiet, max);
        Arc::new(State {
            root: root.to_path_buf(),
            folder: folder_id(root),
            socket: socket_id(&endpoint.address),
            endpoint,
            idle,
            started: Instant::now(),
            last: Mutex::new(Instant::now()),
            inflight: AtomicUsize::new(0),
            asked: Mutex::new(Instant::now()),
            core: Fifo::new(Core {
                session: None,
                live,
            }),
            running: Mutex::new(BTreeMap::new()),
            progress: Mutex::new(Vec::new()),
            tokens: AtomicU64::new(0),
        })
    }
}

/// A long request running now.
struct Running {
    /// Its agent's name: what a cancel without a hello names it by.
    agent: Option<String>,
    /// Its method, for the log of a shutdown waiting on it (#1023).
    method: String,
    cancel: Arc<AtomicBool>,
    /// Set once it begins writing: a cancel no longer stops it.
    writing: Arc<AtomicBool>,
}

/// What requests work on, under one lock: the project's session (opened on
/// first use) and the live session of who is attached.
struct Core<P: Serve> {
    session: Option<P::Session>,
    live: Live<P>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Handlers run behind a panic boundary, so a poisoned lock holds no
    // broken state.
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn log(msg: &str) {
    eprintln!(
        "{} {msg}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    );
}

/// Runs the daemon for the project at `root` until it is idle for `idle`,
/// asked to shut down, or the project disappears. Never returns on success.
pub fn run<P: Serve>(root: &Path, idle: Duration) -> Result<()> {
    // Writes answer once renamed into place, synced behind (issue #270).
    ryu_doc::source::defer_syncs();
    let endpoint = Endpoint::<P>::for_project(root)?;
    if let Some(ms) = std::env::var(TEST_START_VAR)
        .ok()
        .and_then(|v| v.parse().ok())
    {
        std::thread::sleep(Duration::from_millis(ms));
    }
    let listener = bind(&endpoint)?;
    log(&format!(
        "serving {} on {}",
        root.display(),
        endpoint.address
    ));
    let state = State::<P>::new(root, endpoint, idle);
    let w = Arc::clone(&state);
    std::thread::spawn(move || watcher(&w));
    accept(&listener, &state);
    Ok(())
}

/// The daemon's watcher: expires participants, and while anyone is
/// subscribed publishes what requests changed once the daemon is quiet or
/// a change is `publish_max_ms` old (#849), and looks for changes made
/// behind its back every `poll_ms`. Stops the daemon when its project goes
/// or it has been idle too long.
fn watcher<P: Serve>(watcher: &Arc<State<P>>) {
    let mut settled = Instant::now();
    loop {
        let (tick, wake) = {
            let c = watcher.core.lock();
            let coalesce = &c.live.coalesce;
            (
                coalesce.tick(Duration::from_millis(c.live.poll_ms)),
                coalesce.wake(),
            )
        };
        // A lone change wakes it at once (#960).
        wake.sleep(tick.min(watcher.idle));
        if !watcher.root.join(P::MANIFEST).is_file() {
            stop(watcher, "the project is gone");
        }
        // The folder deleted and made again at its path (#1288): its files
        // are new, but this daemon's Git and caches are the old folder's.
        if watcher.folder.is_some() && folder_id(&watcher.root) != watcher.folder {
            stop(watcher, "the project's folder was replaced");
        }
        // Hold the lock so no request is mid-flight.
        let mut core = watcher.core.lock();
        let before = core.live.snapshot();
        core.live.expire(Instant::now());
        core.live.announce(&before);
        // Someone watching keeps the daemon alive, and sees changes
        // made behind its back.
        if core.live.hub.is_watched() {
            let now = Instant::now();
            *lock(&watcher.last) = now;
            let asked = *lock(&watcher.asked);
            let poll = Duration::from_millis(core.live.poll_ms);
            if let Some(due) = core.live.coalesce.due(now, asked, settled, poll) {
                let Core { session, live } = &mut *core;
                P::settle(session, live, &watcher.root);
                live.coalesce.clear();
                let what = match due {
                    crate::publish::Due::Publish => "daemon.publish",
                    crate::publish::Due::Poll => "daemon.poll",
                };
                live.timings.publish(what, now.elapsed());
                settled = Instant::now();
            }
        } else {
            // Nobody to tell: a request notes the state itself then.
            core.live.coalesce.clear();
        }
        drop(core);
        // Idle only with no request in flight (#1803): one that held the
        // lock past the timeout was answered after the watcher got the
        // lock back, and exiting then dropped its answer. `last`'s lock
        // is held through the stop, so a request read meanwhile waits for
        // it and is never half served.
        let last = lock(&watcher.last);
        if watcher.inflight.load(Ordering::SeqCst) == 0 && last.elapsed() >= watcher.idle {
            stop(watcher, "idle");
        }
        drop(last);
    }
}

/// Serves every connection `listener` accepts, each on a thread of its
/// own.
fn accept<P: Serve>(listener: &interprocess::local_socket::Listener, state: &Arc<State<P>>) {
    for conn in listener.incoming() {
        match conn {
            Ok(stream) => {
                let state = Arc::clone(state);
                let conn = Arc::new(Conn {
                    stream,
                    write: Mutex::new(()),
                });
                std::thread::spawn(move || {
                    let (mut me, mut sub) = (None, None);
                    serve(&conn, &state, &mut me, &mut sub);
                    if let Some(s) = sub {
                        s.close();
                    }
                    if let Some(id) = me {
                        let mut core = state.core.lock();
                        let before = core.live.snapshot();
                        core.live.goodbye(&id);
                        core.live.announce(&before);
                    }
                });
            }
            Err(e) => log(&format!("accept failed: {e}")),
        }
    }
}

/// Binds the endpoint. Binding is the lock: a second daemon for the same
/// project fails here. A socket file left by a crashed daemon is removed.
fn bind<P>(endpoint: &Endpoint<P>) -> Result<interprocess::local_socket::Listener> {
    let daemon_err = |e: std::io::Error| {
        Error::new(
            Code::Daemon,
            format!("can't listen on {}: {e}", endpoint.address),
        )
    };
    let create = || {
        let opts = ListenerOptions::new().name(endpoint.name()?);
        #[cfg(windows)]
        let opts = {
            use interprocess::os::windows::local_socket::ListenerOptionsExt;
            opts.security_descriptor(owner_only()?)
        };
        opts.create_sync()
    };
    match create() {
        Ok(l) => Ok(l),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            let there = socket_id(&endpoint.address);
            if Stream::connect(endpoint.name().map_err(daemon_err)?).is_ok() {
                return Err(Error::new(
                    Code::Daemon,
                    "a daemon is already running for this project",
                ));
            }
            // Nobody answers: a crashed daemon's socket file (Unix only;
            // a dead daemon's pipe vanishes with it on Windows).
            if cfg!(unix) {
                log("removing a stale socket");
                remove_deserted(endpoint, there.as_deref());
                return create().map_err(daemon_err);
            }
            Err(daemon_err(e))
        }
        Err(e) => Err(daemon_err(e)),
    }
}

/// A descriptor that lets only the pipe's owner (and the system) open it.
#[cfg(windows)]
fn owner_only()
-> std::io::Result<interprocess::os::windows::security_descriptor::SecurityDescriptor> {
    let sddl = widestring::U16CString::from_str("D:P(A;;GA;;;OW)(A;;GA;;;SY)")
        .map_err(std::io::Error::other)?;
    interprocess::os::windows::security_descriptor::SecurityDescriptor::deserialize(&sddl)
}

/// A request between being read and its answer sent (#1803): counted in
/// [`State::inflight`], and the daemon's last activity when it starts and
/// when it ends.
struct Inflight<'a, P: Serve>(&'a State<P>);

impl<'a, P: Serve> Inflight<'a, P> {
    fn start(state: &'a State<P>) -> Inflight<'a, P> {
        let mut last = lock(&state.last);
        *last = Instant::now();
        state.inflight.fetch_add(1, Ordering::SeqCst);
        Inflight(state)
    }
}

impl<P: Serve> Drop for Inflight<'_, P> {
    fn drop(&mut self) {
        let mut last = lock(&self.0.last);
        *last = Instant::now();
        self.0.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

fn stop<P: Serve>(state: &State<P>, why: &str) -> ! {
    log(&format!("stopping: {why}"));
    // Every write synced before the socket goes, so a daemon started next
    // never reads ahead of what this one left on disk.
    ryu_doc::source::flush_syncs();
    remove_socket(&state.endpoint.address, state.socket.as_deref());
    std::process::exit(0)
}

fn status<P: Serve>(state: &State<P>, timings: bool) -> Value {
    let mut v = json!({
        "pid": std::process::id(),
        "root": state.root,
        "uptime_s": state.started.elapsed().as_secs(),
        "idle_timeout_s": state.idle.as_secs(),
        "version": P::version(),
        "unsynced": ryu_doc::source::pending_syncs(),
    });
    if let Some(f) = &state.folder {
        v["folder"] = json!(f);
    }
    // What the session says of itself, unless a request holds it: status
    // never waits.
    let core = state.core.try_lock();
    if let Some(c) = &core {
        v["participants"] = participants(&c.live);
        v["last_activity"] = last_activity(&c.live);
        if timings {
            v["timings"] = c.live.timings.to_json();
            // The deferred syncer's work (#1050): whether a slow write
            // waited behind its flushes.
            let s = ryu_doc::source::sync_stats();
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            v["timings"]["syncer"] = json!({
                "batches": s.batches,
                "files": s.files,
                "total_ms": ms(s.total),
                "longest_batch_ms": ms(s.longest_batch),
                "longest_file_ms": ms(s.longest_file),
            });
        }
    }
    match core.as_ref().map(|c| c.session.as_ref()) {
        Some(Some(s)) => {
            let extra = P::status(s);
            if !extra.is_null() {
                v["session"] = extra;
            }
        }
        Some(None) => {}
        None => v["busy"] = json!(true),
    }
    v
}

/// Who is attached, for `daemon.status`: each participant's ID, kind,
/// name and status (what another worktree's Branches tab shows).
fn participants<P: Serve>(live: &Live<P>) -> Value {
    live.participants()
        .map(|p| {
            json!({"id": p.id, "kind": p.kind, "name": p.name, "status": p.status,
                   "watching": live.hub.topics_of(&p.id)})
        })
        .collect()
}

/// The activity log's newest entry, for `daemon.status`: when, who and
/// what, without its parameters or files.
fn last_activity<P: Serve>(live: &Live<P>) -> Value {
    match live.log.entries().next_back() {
        Some(e) => json!({"seq": e.seq, "time_ms": e.time_ms, "kind": e.kind,
                          "participant": e.participant, "method": e.method}),
        None => Value::Null,
    }
}

/// A client connection. Answers and notifications are written whole under
/// `write`, so lines from the two never interleave.
struct Conn {
    stream: Stream,
    write: Mutex<()>,
}

impl Conn {
    fn send(&self, line: &str) -> std::io::Result<()> {
        self.send_with(line, None)
    }

    /// A line, then the bytes it announces.
    fn send_with(&self, line: &str, bytes: Option<&[u8]>) -> std::io::Result<()> {
        let _g = lock(&self.write);
        let mut w = &self.stream;
        w.write_all(line.as_bytes())?;
        w.write_all(b"\n")?;
        if let Some(b) = bytes {
            w.write_all(b)?;
        }
        w.flush()
    }

    /// Writes a raw answer's response line, then its bytes, under the
    /// write lock, the text never copied (#533).
    fn send_raw(&self, id: &Value, raw: &Raw, bytes: Option<&[u8]>) -> std::io::Result<()> {
        let _g = lock(&self.write);
        let mut w = std::io::BufWriter::with_capacity(1 << 16, &self.stream);
        write_raw_response(&mut w, id, raw)?;
        w.write_all(b"\n")?;
        if let Some(b) = bytes {
            w.write_all(b)?;
        }
        w.flush()
    }
}

/// Answers requests on one connection until the client hangs up. `me` is
/// the participant the connection said hello as, and `sub` its
/// subscription.
fn serve<P: Serve>(
    conn: &Arc<Conn>,
    state: &Arc<State<P>>,
    me: &mut Option<String>,
    sub: &mut Option<Arc<Subscriber<P::Topic>>>,
) {
    // Lines are read on a thread of their own, so the daemon hears the
    // client hang up while it is still answering: a long request whose
    // client is gone (killed, or its Ctrl+C missed) is cancelled as
    // `request.cancel` would cancel it, rather than holding the session
    // for nobody (#437).
    let watch = Arc::new(Mutex::new(Watch::default()));
    let (lines, read) = std::sync::mpsc::channel::<String>();
    {
        let (conn, state, watch) = (Arc::clone(conn), Arc::clone(state), Arc::clone(&watch));
        std::thread::spawn(move || {
            let mut reader = BufReader::new(&conn.stream);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if lines.send(line).is_err() => return,
                    Ok(_) => {}
                }
            }
            let mut w = lock(&watch);
            w.gone = true;
            if let Some(key) = &w.running {
                cancel_key(&state, key);
            }
        });
    }
    // The connection's agent's name, from its hello: what a cancel with
    // no hello names its requests by.
    let mut agent = None;
    loop {
        let Ok(line) = read.recv() else {
            return;
        };
        // In flight until its answer is sent (#1803).
        let _inflight = Inflight::start(state);
        *lock(&state.asked) = Instant::now();
        let (id, req) = parse_request_line(line.trim_end());
        if let Ok((m, params)) = &req
            && m == "daemon.hold"
            && test_hold()
        {
            let ms = params.as_ref().and_then(|p| p["ms"].as_u64()).unwrap_or(0);
            let _core = state.core.lock();
            std::thread::sleep(Duration::from_millis(ms));
        }
        // A long method's `progress` and `token` are the loop's.
        let req = req.and_then(|(method, mut params)| {
            let ask = match P::LONG.contains(&method.as_str()) {
                true => Some(Ask::take(&mut params)?),
                false => None,
            };
            Ok((method.clone(), ask, P::parse(&method, params)?))
        });
        let mut shutdown = false;
        let mut subscribed = None;
        let answer = || match req.map(|(m, ask, r)| (P::control(&r), m, ask, r)) {
            Ok((Control::Status { timings }, ..)) => Ok(Answer::json(status(state, timings))),
            Ok((Control::Shutdown, ..)) => {
                shutdown = true;
                Ok(Answer::json(
                    json!({"stopping": true, "pid": std::process::id()}),
                ))
            }
            Ok((Control::Subscribe(topics), ..)) => {
                subscribe(state, me.as_deref(), sub.is_some(), &topics).map(|(s, v)| {
                    subscribed = Some(s);
                    Answer::json(v)
                })
            }
            Ok((Control::Cancel { token, name }, ..)) => Ok(Answer::json(cancel(
                state,
                me.as_deref(),
                &token,
                name.as_deref(),
            ))),
            Ok((control, method, ask, req)) => {
                let hello = matches!(control, Control::Hello { .. });
                // A new app window, rather than its second connection.
                let window = matches!(control, Control::Hello { window: true });
                let me_now = me.as_deref();
                match ask.map(|a| start(conn, state, me_now, agent.clone(), &method, a)) {
                    Some(Err(e)) => Err(e),
                    started => {
                        let (job, key) = started.and_then(Result::ok).unwrap_or_default();
                        {
                            // Hung up already: cancelled before it starts.
                            let mut w = lock(&watch);
                            if w.gone
                                && let Some(k) = &key
                            {
                                cancel_key(state, k);
                            }
                            w.running.clone_from(&key);
                        }
                        let asked = Instant::now();
                        let gone = || {
                            asked.elapsed() >= LEFT_AFTER
                                && lock(&watch).gone
                                && hung_up(&conn.stream)
                        };
                        let (core, waited) =
                            lock_prepared(&state.core, &state.root, me.as_deref(), &req, &job);
                        let (mut core, writing) =
                            lock_writing(state, core, &method, &req, &job, &gone);
                        let holding = Instant::now();
                        let Core { session, live } = &mut *core;
                        let r = match &writing {
                            Err(e) => Err(e.clone()),
                            Ok(_) => {
                                P::handle(session, live, me.as_deref(), &state.root, req, &job)
                            }
                        };
                        if window && r.is_ok() {
                            P::window_opened(&state.root);
                        }
                        if hello && let Ok(a) = &r {
                            let id = a.result["participant"].as_str().map(str::to_owned);
                            agent = id
                                .as_deref()
                                .and_then(|i| live.get(i).ok())
                                .filter(|p| p.kind == Kind::Agent)
                                .map(|p| p.name.clone());
                            // Saying hello again moves the connection.
                            if let Some(old) = std::mem::replace(me, id) {
                                let before = live.snapshot();
                                live.goodbye(&old);
                                live.announce(&before);
                            }
                        }
                        live.timings.request(&method, waited, holding.elapsed());
                        // Before the session, so that the next write here finds it
                        // free.
                        drop(writing);
                        drop(core);
                        // A failure written as text is a failure: a cancel
                        // leaves it as it leaves an `Err`.
                        let r = match r {
                            Ok(a) if a.fails() => Ok(a),
                            r => job.settle(r),
                        };
                        lock(&watch).running = None;
                        finished(state, &job, key);
                        *lock(&state.last) = Instant::now();
                        *lock(&state.asked) = Instant::now();
                        r.map(|mut a| {
                            if job.ignored() && a.result.is_object() {
                                a.result["cancel_ignored"] = json!(true);
                            }
                            a
                        })
                    }
                }
            }
            Err(e) => Err(e),
        };
        // A panic is answered like any other failure (#1958): the thread
        // that died of one left its client waiting for ever, the thread
        // reading the connection keeping it open.
        let result = caught(answer).unwrap_or_else(|e| {
            let key = lock(&watch).running.take();
            if let Some(k) = key {
                lock(&state.running).remove(&k);
            }
            // As a product's own guard does: whatever the panic left half
            // done, the next request opens the session anew.
            state.core.lock().session = None;
            Err(e)
        });
        let (line, answer) = caught(|| line_of(&id, &result)).map_or_else(
            |e| (Some(rpc_response(id.clone(), &Err(e))), None),
            |line| (line, result.ok()),
        );
        let binary = answer.as_ref().and_then(|a| a.binary.as_deref());
        let sent = match (&line, answer.as_ref().and_then(|a| a.raw.as_ref())) {
            (Some(line), _) => conn.send_with(line, binary),
            (None, Some(raw)) => conn.send_raw(&id, raw, binary),
            (None, None) => unreachable!("an answer is a line or raw text"),
        };
        if sent.is_err() {
            if let Some(s) = subscribed {
                s.close();
            }
            return;
        }
        // Notifications start only after the answer is out.
        if let Some(s) = subscribed {
            let (c, pump) = (Arc::clone(conn), Arc::clone(&s));
            std::thread::spawn(move || {
                while let Some(line) = pump.next() {
                    if c.send(&line).is_err() {
                        pump.close();
                    }
                }
            });
            *sub = Some(s);
        }
        if shutdown {
            // Stop what is running at its next boundary (a request that
            // has begun writing finishes), then wait for it and go: a long
            // request a client left behind (an app killed mid-render) kept
            // the daemon past `daemon stop`'s wait (#391).
            // What it waits on is logged first: a daemon that never
            // gets the lock says why it hasn't gone (#1023).
            log(&format!(
                "stopping: asked to shut down; {}",
                waiting_for(state)
            ));
            cancel_all(state);
            // A request that never reaches a cancel boundary would hold
            // the lock, and this daemon with its socket, forever (#1028):
            // after the stop wait it goes anyway. `stop` flushes what was
            // written first; whichever of the two gets there exits.
            let late = Arc::clone(state);
            std::thread::spawn(move || {
                std::thread::sleep(SHUTDOWN_WAIT);
                stop(
                    &late,
                    &format!(
                        "asked to shut down; the lock wasn't free after {} s, going anyway",
                        SHUTDOWN_WAIT.as_secs()
                    ),
                );
            });
            let _busy = state.core.lock();
            stop(state, "asked to shut down, nothing left running");
        }
    }
}

/// What `f` gives, or the `internal` error its panic is.
fn caught<T>(f: impl FnOnce() -> T) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .map_err(|panic| crate::stopped::internal(&*panic))
}

/// The response line of `result`, or `None` for a raw answer, which is
/// written piece by piece once it is checked here. In a debug build an
/// error whose details aren't declared panics here.
fn line_of(id: &Value, result: &Result<Answer>) -> Option<String> {
    match result {
        Ok(Answer { raw: Some(raw), .. }) => {
            crate::rpc::check_raw(raw);
            None
        }
        Ok(a) => Some(result_line(id, &a.result)),
        Err(e) => Some(rpc_response(id.clone(), &Err(e.clone()))),
    }
}

/// Starts a long request's job: its token (the client's, else one of the
/// daemon's), registered so `request.cancel` finds it; progress lines on
/// `conn` when asked for; and the `progress` topic's subscribers. A token
/// the participant is already running is refused.
fn start<P: Serve>(
    conn: &Arc<Conn>,
    state: &Arc<State<P>>,
    me: Option<&str>,
    agent: Option<String>,
    method: &str,
    ask: Ask,
) -> Result<(Job, Option<(String, String)>)> {
    crate::job::pause("start", || false);
    let who = me.unwrap_or_default().to_owned();
    let token = ask
        .token
        .unwrap_or_else(|| format!("daemon-{}", state.tokens.fetch_add(1, Ordering::SeqCst) + 1));
    let key = (who.clone(), token.clone());
    let flag = Arc::new(AtomicBool::new(false));
    let writing = Arc::new(AtomicBool::new(false));
    {
        let mut running = lock(&state.running);
        if running.contains_key(&key) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("token {token} already names a request of yours that is running"),
            )
            .with("token", &token));
        }
        let cancel = Arc::clone(&flag);
        let w = Arc::clone(&writing);
        running.insert(
            key.clone(),
            Running {
                agent,
                method: method.to_owned(),
                cancel,
                writing: w,
            },
        );
    }
    let mut job = Job::new(&token, &who, method, flag).with_writing(writing);
    if ask.progress {
        let c = Arc::clone(conn);
        job = job.with_line(Box::new(move |p| {
            let _ = c.send(&notify::line("progress", p));
        }));
    }
    if P::Topic::PROGRESS.is_some() {
        let watching = Arc::clone(state);
        job = job.with_topic(Box::new(move |p| {
            let mut subs = lock(&watching.progress);
            subs.retain(|s| !s.is_closed());
            let line = notify::line("progress", p);
            for s in subs.iter() {
                s.send(line.clone());
            }
        }));
    }
    Ok((job, Some(key)))
}

/// How long a write must have waited before its client's going drops it:
/// sooner than anyone presses Ctrl+C, and long enough that a client which
/// sends a write and leaves without its answer nearly always has it done.
const LEFT_AFTER: Duration = Duration::from_millis(100);

/// Whether a client whose lines have ended has gone altogether. On Unix it
/// may have closed only its sending side and still wait for its answers
/// (`nc -N`): sending it nothing fails only once nobody can read it. A
/// Windows pipe has no such half.
fn hung_up(stream: &Stream) -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::{AsFd, AsRawFd};
        #[cfg(target_os = "macos")]
        let flags = libc::MSG_DONTWAIT;
        #[cfg(not(target_os = "macos"))]
        let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
        let Stream::UdSocket(s) = stream;
        let fd = s.as_fd().as_raw_fd();
        // SAFETY: `fd` is open while `stream` is borrowed, and no byte of
        // the buffer is read.
        let sent = unsafe { libc::send(fd, [0u8; 1].as_ptr().cast(), 0, flags) };
        sent < 0
            && matches!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EPIPE | libc::ECONNRESET | libc::ENOTCONN)
            )
    }
    #[cfg(not(unix))]
    {
        let _ = stream;
        true
    }
}

/// What a connection's reader tells its serve loop: whether the client
/// has hung up, and the key of the long request the loop is answering.
#[derive(Default)]
struct Watch {
    gone: bool,
    running: Option<(String, String)>,
}

/// Sets the cancel flag of the running request `key`, if it still runs.
fn cancel_key<P: Serve>(state: &State<P>, key: &(String, String)) {
    if let Some(r) = lock(&state.running).get(key) {
        r.cancel.store(true, Ordering::SeqCst);
    }
}

/// A long request has its answer: the last progress goes out, and it is
/// no longer cancellable.
fn finished<P: Serve>(state: &State<P>, job: &Job, key: Option<(String, String)>) {
    job.finish();
    if let Some(k) = key {
        lock(&state.running).remove(&k);
    }
}

/// `request.cancel`: sets the flag of the caller's running request
/// `token`, without the session's lock. Only the participant that made a
/// request can cancel it: the connection's, or with no hello the agent
/// `name` (`agent` when `None`).
fn cancel<P: Serve>(state: &State<P>, me: Option<&str>, token: &str, name: Option<&str>) -> Value {
    let running = lock(&state.running);
    let hit = match me {
        Some(id) => running.get(&(id.to_owned(), token.to_owned())),
        None => {
            let name = name.unwrap_or(crate::live::DEFAULT_AGENT);
            running
                .iter()
                .find(|((_, t), r)| t == token && r.agent.as_deref() == Some(name))
                .map(|(_, r)| r)
        }
    };
    if let Some(r) = hit {
        r.cancel.store(true, Ordering::SeqCst);
    }
    let mut v = json!({"cancelled": hit.is_some(), "token": token});
    // A request that has begun writing finishes: the caller waits for its
    // answer (#268).
    if hit.is_some_and(|r| r.writing.load(Ordering::SeqCst)) {
        v["writing"] = json!(true);
    }
    v
}

/// What a shutdown waits on before it goes: the long requests running
/// now, by method, token and participant, and whether each has begun
/// writing (which a cancel no longer stops); else only the lock.
fn waiting_for<P: Serve>(state: &State<P>) -> String {
    let running = lock(&state.running);
    if running.is_empty() {
        return "waiting for the lock".to_owned();
    }
    let each: Vec<String> = running
        .iter()
        .map(|((who, token), r)| {
            let by = r.agent.as_deref().unwrap_or(who);
            let writing = if r.writing.load(Ordering::SeqCst) {
                ", writing"
            } else {
                ""
            };
            format!("{} (token {token}, {by}{writing})", r.method)
        })
        .collect();
    format!("cancelling and waiting for {}", each.join(", "))
}

/// Cancels every long request running now, whoever's: what a shutdown
/// does before it waits for the lock. Returns how many it cancelled.
fn cancel_all<P: Serve>(state: &State<P>) -> usize {
    let running = lock(&state.running);
    for r in running.values() {
        r.cancel.store(true, Ordering::SeqCst);
    }
    running.len()
}

/// The lock, for answering `req`, once the slow work it prepares
/// ([`Serve::prepare`]) is done without it, so other connections' requests
/// don't wait on that work (#91); and how long it waited for the lock. A
/// request with nothing to prepare keeps the lock it took, so it keeps
/// its place in the queue (#849).
fn lock_prepared<'a, P: Serve>(
    core: &'a Fifo<Core<P>>,
    root: &Path,
    me: Option<&str>,
    req: &P::Request,
    job: &Job,
) -> (FifoGuard<'a, Core<P>>, Duration) {
    type Put<P> = Box<dyn FnOnce(&mut <P as Serve>::Session) + Send>;
    type Work<'w, P> = Box<dyn FnOnce() -> Put<P> + 'w>;
    let asked = Instant::now();
    let mut c = core.lock();
    let mut waited = asked.elapsed();
    let reach = |settled: bool, look: &mut dyn FnMut(&mut Option<P::Session>)| {
        let mut c = core.lock();
        let Core { session, live } = &mut *c;
        if settled {
            P::settle(session, live, root);
            live.coalesce.clear();
        }
        let looked = std::panic::AssertUnwindSafe(|| look(session));
        if std::panic::catch_unwind(looked).is_err() {
            *session = None;
        }
    };
    let Core { session, live } = &mut *c;
    let work: Work<P> = if let Some(aside) = P::aside(session, req, job) {
        Box::new(|| aside(&reach))
    } else if let Some(prepared) = P::prepare(session, live, me, req, job) {
        prepared
    } else {
        return (c, waited);
    };
    drop(c);
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok();
    let asked = Instant::now();
    let mut c = core.lock();
    waited += asked.elapsed();
    if let (Some(put), Some(s)) = (made, c.session.as_mut()) {
        put(s);
    }
    (c, waited)
}

/// The project's write lock (#2553) for a `req` that writes, as `core`
/// holds the session. While another process has it the session is let go,
/// so that reads go on. This daemon's other writes wait beside it. A write
/// that waited, for the lock or for the session, and whose client has
/// `gone` meanwhile is dropped before it begins (#2620): someone who
/// pressed Ctrl+C mustn't find it done later.
fn lock_writing<'a, P: Serve>(
    state: &'a State<P>,
    core: FifoGuard<'a, Core<P>>,
    method: &str,
    req: &P::Request,
    job: &Job,
    gone: &dyn Fn() -> bool,
) -> (FifoGuard<'a, Core<P>>, Result<Option<crate::lock::Held>>) {
    if !P::writes(req) {
        return (core, Ok(None));
    }
    if gone() {
        return (core, Err(crate::lock::dropped(method)));
    }
    match crate::lock::try_take::<P>(&state.root, method) {
        Ok(None) => {}
        r => return (core, r),
    }
    drop(core);
    let held = crate::lock::take_while::<P>(&state.root, method, job, gone);
    (state.core.lock(), held.map(Some))
}

/// Opens a subscription for the connection's participant.
fn subscribe<P: Serve>(
    state: &State<P>,
    me: Option<&str>,
    already: bool,
    names: &[String],
) -> Result<(Arc<Subscriber<P::Topic>>, Value)> {
    let Some(me) = me else {
        return Err(Error::new(
            Code::Usage,
            "say session.hello on this connection before subscribe",
        ));
    };
    if already {
        return Err(Error::new(
            Code::Usage,
            "this connection is already subscribed",
        ));
    }
    let topics = notify::topics::<P::Topic>(names)?;
    let mut core = state.core.lock();
    let Core { session, live } = &mut *core;
    // What happened before the subscription isn't news to it.
    P::settle(session, live, &state.root);
    live.coalesce.clear();
    let sub = live.hub.subscribe(me, &topics);
    // Long requests publish their progress outside the hub, while they
    // hold the lock.
    if let Some(t) = P::Topic::PROGRESS
        && sub.wants(t)
    {
        lock(&state.progress).push(Arc::clone(&sub));
    }
    // Now watched: what is news to it is measured from here.
    P::settle(session, live, &state.root);
    live.coalesce.clear();
    let shown = if topics.is_empty() {
        P::Topic::ALL.to_vec()
    } else {
        topics
    };
    Ok((
        sub,
        json!({"subscribed": shown, "session": core.live.list()}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Basic, Connection, cancel_on, hello};
    use crate::testing::{GATE, LOOKS, Request, Test};
    use std::sync::mpsc;

    #[cfg(unix)]
    #[test]
    fn a_folder_made_again_at_its_path_is_another_folder() {
        // #1288: a repository deleted and cloned again to the same place.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("proj");
        std::fs::create_dir(&p).unwrap();
        let first = folder_id(&p).expect("an identity on Unix");
        assert_eq!(folder_id(&p).as_deref(), Some(first.as_str()));
        // Made beside it first, so its inode can't be the freed one.
        let next = dir.path().join("next");
        std::fs::create_dir(&next).unwrap();
        std::fs::remove_dir(&p).unwrap();
        std::fs::rename(&next, &p).unwrap();
        assert_ne!(folder_id(&p).unwrap(), first, "another folder at the path");
        std::fs::remove_dir(&p).unwrap();
        assert_eq!(folder_id(&p), None, "no folder, no identity");
    }

    /// #2818: a socket file is deleted only by the daemon whose it is, and
    /// one nobody answers on only while nobody does.
    #[cfg(unix)]
    #[test]
    fn a_socket_file_is_deleted_only_while_it_is_the_one_meant() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let address = test_address(dir.path(), "own");
        let endpoint = Endpoint::<Test> {
            address: address.clone(),
            log: dir.path().join("own.log"),
            product: std::marker::PhantomData,
        };
        let first = UnixListener::bind(&address).unwrap();
        let own = socket_id(&address);
        assert!(own.is_some());
        // Its file goes, and another daemon's takes the address.
        std::fs::remove_file(&address).unwrap();
        let second = UnixListener::bind(&address).unwrap();
        let other = socket_id(&address);
        assert_ne!(own, other);
        remove_socket(&address, own.as_deref());
        remove_deserted(&endpoint, own.as_deref());
        assert_eq!(socket_id(&address), other, "the first takes its own only");
        // Nobody answered, but now somebody does.
        remove_deserted(&endpoint, other.as_deref());
        assert_eq!(socket_id(&address), other);
        // Crashed: its file stays, and is cleared.
        drop((first, second));
        remove_deserted(&endpoint, other.as_deref());
        assert_eq!(socket_id(&address), None);
        remove_socket(&address, None);
    }

    /// A daemon of the test product serving in `dir` (without the watch
    /// that stops a real one when its project goes).
    fn serving(dir: &Path) -> Endpoint<Test> {
        #[cfg(unix)]
        let address = dir.join("d.sock").to_string_lossy().into_owned();
        #[cfg(windows)]
        let address = format!(
            "ryutest-daemon-{}-{}",
            std::process::id(),
            dir.file_name().unwrap().to_string_lossy()
        );
        let endpoint = Endpoint {
            address,
            log: dir.join("d.log"),
            product: std::marker::PhantomData,
        };
        let listener = bind(&endpoint).unwrap();
        let state = State::<Test>::new(dir, endpoint.clone(), Duration::from_secs(60));
        std::thread::spawn(move || accept(&listener, &state));
        endpoint
    }

    /// A socket address for a test daemon in `dir`, `tag` keeping two in
    /// one folder apart.
    fn test_address(dir: &Path, tag: &str) -> String {
        #[cfg(unix)]
        let address = dir
            .join(format!("{tag}.sock"))
            .to_string_lossy()
            .into_owned();
        #[cfg(windows)]
        let address = format!(
            "ryutest-daemon-{tag}-{}-{}",
            std::process::id(),
            dir.file_name().unwrap().to_string_lossy()
        );
        address
    }

    /// As [`serving`], with the daemon's state.
    fn serving_state(dir: &Path) -> (Endpoint<Test>, Arc<State<Test>>) {
        #[cfg(unix)]
        let address = dir.join("s.sock").to_string_lossy().into_owned();
        #[cfg(windows)]
        let address = format!(
            "ryutest-daemon-s-{}-{}",
            std::process::id(),
            dir.file_name().unwrap().to_string_lossy()
        );
        let endpoint = Endpoint {
            address,
            log: dir.join("s.log"),
            product: std::marker::PhantomData,
        };
        let listener = bind(&endpoint).unwrap();
        let state = State::<Test>::new(dir, endpoint.clone(), Duration::from_secs(60));
        let serve = Arc::clone(&state);
        std::thread::spawn(move || accept(&listener, &serve));
        (endpoint, state)
    }

    /// A shutdown cancels what is running, so a long request someone left
    /// behind doesn't hold the daemon past `daemon stop` (#391). (The
    /// shutdown itself ends the process, so it's `cancel_all` tested here.)
    #[test]
    fn a_shutdown_cancels_every_running_request() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let (tx, rx) = mpsc::channel();
        let running = long(&endpoint, "long", "t", tx);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        // #1023: the log says what the shutdown waits on.
        let w = waiting_for(&state);
        assert!(w.starts_with("cancelling and waiting for "), "{w}");
        assert!(w.contains("(token t,"), "{w}");
        assert_eq!(cancel_all(&state), 1);
        let e = running.join().unwrap().unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        // Nothing left running: the lock is free for the shutdown.
        assert_eq!(cancel_all(&state), 0);
        assert_eq!(waiting_for(&state), "waiting for the lock");
        drop(state.core.lock());
    }

    /// Connects and says hello as the agent `agent`.
    fn agent(endpoint: &Endpoint<Test>) -> Connection {
        let mut c = Connection::connect(endpoint).unwrap();
        c.call(&hello(None)).unwrap().unwrap();
        c
    }

    /// A client that reads on a thread of its own (ryucad's stdio
    /// session) says hello, then writes request lines and reads their
    /// answers on the connection's two halves.
    #[test]
    fn a_connection_says_hello_and_splits_into_halves() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = serving(dir.path());
        let mut c = Connection::connect(&endpoint).unwrap();
        let hi = c.hello(Some("script")).unwrap().unwrap();
        assert!(hi["participant"].is_string(), "{hi}");
        let (mut reader, mut writer) = c.into_halves();
        writer
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\"x\",\"method\":\"daemon.status\"}\n")
            .unwrap();
        writer.flush().unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], "x");
        assert!(v["result"]["pid"].is_number(), "{v}");
    }

    /// `method`'s answer on an agent's connection, and then
    /// `daemon.status`'s on the same one. A daemon that never answers
    /// fails here, after a minute, rather than hanging the test.
    fn answered(endpoint: &Endpoint<Test>, method: &'static str) -> (Result<Value>, Result<Value>) {
        let mut c = agent(endpoint);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut ask = |method| {
                let params = json!({});
                c.call(&Basic { method, params }).unwrap()
            };
            let first = ask(method);
            let _ = tx.send((first, ask("daemon.status")));
        });
        rx.recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|e| panic!("`{method}` was never answered: {e}"))
    }

    /// #1958: a panic outside a product's own guard ended the connection's
    /// thread and left its client waiting for ever.
    #[test]
    fn a_panic_while_a_request_is_answered_is_its_answer() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = serving(dir.path());
        let (e, next) = answered(&endpoint, "panic");
        let e = e.unwrap_err();
        assert_eq!(e.code, Code::Internal);
        assert_eq!(e.details["panic"], "lost the thread");
        assert!(next.unwrap()["pid"].is_number());
        // The lock is free, for another connection too.
        assert!(answered(&endpoint, "any").0.is_ok());
    }

    /// The same for a panic as the answer is written: a detail its code
    /// doesn't declare, which only a debug build checks.
    #[test]
    fn a_panic_while_an_answer_is_written_is_its_answer() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = serving(dir.path());
        for method in ["undeclared", "undeclared_raw"] {
            let (e, next) = answered(&endpoint, method);
            let e = e.unwrap_err();
            assert_eq!(e.code, Code::Internal, "{method}");
            match cfg!(debug_assertions) {
                true => assert!(e.message.contains("no_such_detail"), "{}", e.message),
                false => assert_eq!(e.message, "refused"),
            }
            assert!(next.unwrap()["pid"].is_number());
        }
    }

    /// Starts `method` on its own connection with progress and `token`,
    /// sending each progress line down `notes`; the answer comes back
    /// from the thread.
    fn long(
        endpoint: &Endpoint<Test>,
        method: &'static str,
        token: &str,
        notes: mpsc::Sender<Value>,
    ) -> std::thread::JoinHandle<Result<Value>> {
        let mut c = agent(endpoint);
        let ask = Ask {
            progress: true,
            token: Some(token.to_owned()),
        };
        std::thread::spawn(move || {
            let req = Basic {
                method,
                params: json!({}),
            };
            let a = c.call_noting(&req, &ask, &mut |p| {
                let _ = notes.send(p.clone());
            });
            a.unwrap().map(|a| a.result)
        })
    }

    #[test]
    fn a_cancel_is_answered_while_a_long_request_holds_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = serving(dir.path());
        let (tx, rx) = mpsc::channel();
        let running = long(&endpoint, "long", "t1", tx);
        // Its first progress line: it holds the lock now.
        let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(first["token"], "t1");
        // Another agent's name cancels nothing.
        let c = Connection::connect(&endpoint).unwrap();
        let other = cancel_on(c, Some("someone"), "t1").unwrap();
        assert_eq!(other, json!({"cancelled": false, "token": "t1"}));
        // Its own does, with no hello, so without waiting for the lock.
        let c = Connection::connect(&endpoint).unwrap();
        let mine = cancel_on(c, None, "t1").unwrap();
        assert_eq!(mine, json!({"cancelled": true, "token": "t1"}));
        let e = running.join().unwrap().unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        let done = e.details["done"].as_u64().unwrap();
        assert!(done > 0 && done < 2000, "{e:?}");
        // Progress came before the answer, and ended.
        let lines: Vec<Value> = rx.try_iter().collect();
        assert_eq!(lines.last().unwrap()["end"], true);
        // Once it has answered, nothing is running under that token.
        let c = Connection::connect(&endpoint).unwrap();
        assert_eq!(cancel_on(c, None, "t1").unwrap()["cancelled"], false);
    }

    /// A client that hangs up while its long request runs cancels it
    /// (#437): the request ends long before its ten seconds.
    #[test]
    fn a_long_request_is_cancelled_when_its_client_hangs_up() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let mut stream = Stream::connect(endpoint.name().unwrap()).unwrap();
        stream
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"session.hello\",\"params\":{}}\n\
                  {\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"long\",\"params\":{\"progress\":true,\"token\":\"gone\"}}\n",
            )
            .unwrap();
        stream.flush().unwrap();
        // Its first progress line: it runs.
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        while !line.contains("progress") {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0, "hung up early");
        }
        assert_eq!(lock(&state.running).len(), 1);
        let t = Instant::now();
        drop(reader);
        drop(stream);
        while !lock(&state.running).is_empty() {
            assert!(t.elapsed() < Duration::from_secs(5), "still running");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_token_names_one_running_request() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = serving(dir.path());
        let mut second = agent(&endpoint);
        let (tx, rx) = mpsc::channel();
        let running = long(&endpoint, "long", "same", tx);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let req = Basic {
            method: "long",
            params: json!({"token": "same"}),
        };
        let e = second.call(&req).unwrap().unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let c = Connection::connect(&endpoint).unwrap();
        cancel_on(c, None, "same").unwrap();
        assert_eq!(running.join().unwrap().unwrap_err().code, Code::Cancelled);
    }

    #[test]
    fn a_cancel_after_the_first_write_is_ignored_and_said_so() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = serving(dir.path());
        let (tx, rx) = mpsc::channel();
        let running = long(&endpoint, "write", "w", tx);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let c = Connection::connect(&endpoint).unwrap();
        let v = cancel_on(c, None, "w").unwrap();
        assert_eq!(v["cancelled"], true);
        // It says the request is writing, so the caller waits (#268).
        assert_eq!(v["writing"], true, "{v}");
        let answer = running.join().unwrap().unwrap();
        assert_eq!(answer["cancel_ignored"], true);
    }

    #[test]
    fn progress_subscribers_hear_every_participants_long_requests() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = serving(dir.path());
        let watcher = agent(&endpoint);
        let (heard, hear) = mpsc::channel();
        let (_, _sub) = watcher
            .subscribe(&["progress".to_owned()], move |v| {
                if let Some(v) = v {
                    let _ = heard.send(v);
                }
            })
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let running = long(&endpoint, "long", "p1", tx);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let note = hear.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(note["method"], "progress");
        assert_eq!(note["params"]["method"], "long");
        assert_eq!(note["params"]["token"], "p1");
        assert!(note["params"]["participant"].is_string());
        let c = Connection::connect(&endpoint).unwrap();
        cancel_on(c, None, "p1").unwrap();
        running.join().unwrap().unwrap_err();
        // Its end reaches the subscriber too.
        let end = hear.iter().find(|n| n["params"]["end"] == true).unwrap();
        assert_eq!(end["params"]["token"], "p1");
    }

    #[test]
    fn status_says_who_is_attached_and_what_was_done_last() {
        let mut live = Live::<Test>::with_poll(250);
        assert_eq!(participants(&live), json!([]));
        assert_eq!(last_activity(&live), Value::Null);
        let id = live.agent("bot");
        assert_eq!(
            participants(&live),
            json!([{"id": id, "kind": "agent", "name": "bot", "status": null, "watching": []}])
        );
        // Subscribed, it says to what; closed, nothing again.
        let sub = live.hub.subscribe(&id, &[crate::testing::Topic::Activity]);
        assert_eq!(participants(&live)[0]["watching"], json!(["activity"]));
        sub.close();
        assert_eq!(participants(&live)[0]["watching"], json!([]));
    }

    /// Each request's wait for the lock and time holding it are summed
    /// by method (#849).
    #[test]
    fn requests_are_timed_by_method() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let mut c = agent(&endpoint);
        for _ in 0..3 {
            c.call(&Basic {
                method: "quick",
                params: json!({}),
            })
            .unwrap()
            .unwrap();
        }
        let core = state.core.lock();
        assert_eq!(core.live.timings.get("quick").count, 3);
        // The hello was answered by the product too.
        assert_eq!(core.live.timings.get("session.hello").count, 1);
    }

    /// Requests are answered in the order they reached the lock (#849):
    /// one queued behind a held lock is served before one that came
    /// after it.
    #[test]
    fn requests_take_the_lock_in_arrival_order() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let held = state.core.lock();
        let mut threads = Vec::new();
        for n in 0..4u64 {
            let endpoint = endpoint.clone();
            threads.push(std::thread::spawn(move || {
                let mut c = Connection::connect(&endpoint).unwrap();
                c.call(&Basic {
                    method: "quick",
                    params: json!({"order": n}),
                })
                .unwrap()
                .unwrap();
            }));
            while state.core.queued() < n + 2 {
                std::thread::yield_now();
            }
        }
        drop(held);
        for t in threads {
            t.join().unwrap();
        }
        let answered = state.core.lock().session.clone().unwrap();
        assert_eq!(answered, ["0", "1", "2", "3"]);
    }

    /// #2553: while another process writes to the project a write waits,
    /// and reads are answered as ever.
    #[test]
    fn a_read_is_answered_while_a_write_waits_for_another_process() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let ask = |method: &'static str, n: u64| {
            let endpoint = endpoint.clone();
            std::thread::spawn(move || {
                let params = json!({"order": n});
                let mut c = Connection::connect(&endpoint).unwrap();
                c.call(&Basic { method, params }).unwrap().unwrap();
            })
        };
        let other = crate::lock::try_take::<Test>(dir.path(), "other").unwrap();
        let writes = [ask("mark", 1), ask("mark", 1), ask("mark", 1)];
        while state.inflight.load(Ordering::SeqCst) < 3 {
            std::thread::yield_now();
        }
        ask("quick", 0).join().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(state.core.lock().session.clone().unwrap(), ["0"]);
        drop(other);
        for w in writes {
            w.join().unwrap();
        }
        let answered = state.core.lock().session.clone().unwrap();
        assert_eq!(answered, ["0", "1", "1", "1"]);
        // Nothing keeps it once they are answered.
        let free = crate::lock::try_take::<Test>(dir.path(), "other").unwrap();
        assert!(free.is_some());
    }

    /// What the test session has noted, once nothing is in flight.
    fn noted(state: &State<Test>) -> Vec<String> {
        for _ in 0..1000 {
            if state.inflight.load(Ordering::SeqCst) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(state.inflight.load(Ordering::SeqCst), 0, "still in flight");
        state.core.lock().session.clone().unwrap_or_default()
    }

    /// `n` requests in flight.
    fn in_flight(state: &State<Test>, n: usize) {
        while state.inflight.load(Ordering::SeqCst) != n {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn raw_mark(endpoint: &Endpoint<Test>, orders: &[u64]) -> Stream {
        let mut s = Stream::connect(endpoint.name().unwrap()).unwrap();
        for n in orders {
            let line = json!({"jsonrpc": "2.0", "id": n, "method": "mark",
                              "params": {"order": n}});
            s.write_all(format!("{line}\n").as_bytes()).unwrap();
        }
        s
    }

    const CLIENT: &str = "RYU_SESSION_TEST_CLIENT";

    /// Not a test of its own: the client that is killed below.
    #[test]
    fn the_client() {
        let Some(address) = std::env::var_os(CLIENT) else {
            return;
        };
        let endpoint = Endpoint {
            address: address.into_string().unwrap(),
            log: PathBuf::new(),
            product: std::marker::PhantomData,
        };
        let _open = raw_mark(&endpoint, &[1]);
        std::thread::sleep(Duration::from_secs(60));
    }

    /// #2620, by a client that is killed rather than one that closes.
    #[test]
    fn a_waiting_write_whose_client_was_killed_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let other = crate::lock::try_take::<Test>(dir.path(), "other").unwrap();
        let mut client = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "daemon::tests::the_client"])
            .env(CLIENT, &endpoint.address)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        in_flight(&state, 1);
        std::thread::sleep(LEFT_AFTER * 3);
        assert_eq!(state.inflight.load(Ordering::SeqCst), 1, "it waits");
        client.kill().unwrap();
        client.wait().unwrap();
        // It ends while the lock is still held.
        assert!(noted(&state).is_empty());
        drop(other);
        assert!(noted(&state).is_empty());
    }

    /// #2620: a write still waiting for another process when its client
    /// goes is dropped, while the lock is held; one whose client stays is
    /// made, both of them where it sent two.
    #[test]
    fn a_waiting_write_whose_client_went_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let other = crate::lock::try_take::<Test>(dir.path(), "other").unwrap();
        let went = raw_mark(&endpoint, &[1]);
        in_flight(&state, 1);
        drop(went);
        assert!(noted(&state).is_empty());
        let stays = raw_mark(&endpoint, &[2, 3]);
        in_flight(&state, 1);
        std::thread::sleep(LEFT_AFTER * 3);
        drop(other);
        let mut answers = BufReader::new(&stays).lines();
        for n in [2, 3] {
            let a: Value = serde_json::from_str(&answers.next().unwrap().unwrap()).unwrap();
            assert_eq!((&a["id"], &a["error"]), (&json!(n), &Value::Null), "{a}");
        }
        assert_eq!(noted(&state), ["2", "3"]);
    }

    /// The same where it waits for this daemon's own work.
    #[test]
    fn a_write_waiting_for_the_session_is_dropped_too() {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let busy = state.core.lock();
        let went = raw_mark(&endpoint, &[1]);
        in_flight(&state, 1);
        drop(went);
        std::thread::sleep(LEFT_AFTER * 3);
        drop(busy);
        assert!(noted(&state).is_empty());
    }

    /// A client that closed only its sending side still waits for its
    /// answer.
    #[cfg(unix)]
    #[test]
    fn a_client_that_only_stopped_sending_has_its_write() {
        use std::os::fd::{AsFd, AsRawFd};
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, state) = serving_state(dir.path());
        let other = crate::lock::try_take::<Test>(dir.path(), "other").unwrap();
        let s = raw_mark(&endpoint, &[1]);
        let Stream::UdSocket(u) = &s;
        // SAFETY: the socket is open.
        assert_eq!(
            unsafe { libc::shutdown(u.as_fd().as_raw_fd(), libc::SHUT_WR) },
            0
        );
        in_flight(&state, 1);
        std::thread::sleep(LEFT_AFTER * 5);
        assert_eq!(state.inflight.load(Ordering::SeqCst), 1, "still waiting");
        drop(other);
        let line = BufReader::new(&s).lines().next().unwrap().unwrap();
        let a: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(a["error"], Value::Null, "{a}");
        assert_eq!(noted(&state), ["1"]);
    }

    /// A lone change is published at the watcher's next look, not after
    /// the quiet window (#960): with `quiet` and `max` both an hour, only
    /// the leading edge can publish it.
    #[test]
    fn a_lone_change_is_published_at_once() {
        let dir = tempfile::tempdir().unwrap().keep();
        std::fs::write(dir.join(Test::MANIFEST), "{}").unwrap();
        let endpoint = Endpoint {
            address: test_address(&dir, "l"),
            log: dir.join("l.log"),
            product: std::marker::PhantomData,
        };
        let listener = bind(&endpoint).unwrap();
        let state = State::<Test>::new(&dir, endpoint.clone(), Duration::from_secs(3600));
        let serve = Arc::clone(&state);
        std::thread::spawn(move || accept(&listener, &serve));
        {
            let mut c = state.core.lock();
            c.live.poll_ms = 50;
            c.live.coalesce = crate::publish::Coalesce::new(3_600_000, 3_600_000);
        }
        let w = Arc::clone(&state);
        std::thread::spawn(move || watcher(&w));
        let mut sub = agent(&endpoint);
        sub.call(&Basic {
            method: "subscribe",
            params: json!({}),
        })
        .unwrap()
        .unwrap();
        let published =
            |s: &State<Test>| s.core.lock().live.timings.get("daemon.publish").publishes;
        agent(&endpoint)
            .call(&Basic {
                method: "mark",
                params: json!({}),
            })
            .unwrap()
            .unwrap();
        let t = Instant::now();
        while published(&state) == 0 {
            assert!(t.elapsed() < Duration::from_secs(60), "held for quiet");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(published(&state), 1);
        assert!(state.core.lock().live.coalesce.pending().is_none());
    }

    /// A burst of changes is published at most once per `max` after its
    /// first, lone, change, and the last once the daemon is quiet; nothing
    /// is left pending (#849, #960).
    ///
    /// Each half sets only the rule it tests, so a slow runner's stalls
    /// can't change the count (#950): with `quiet` an hour no stall in the
    /// burst is quiet enough to publish or to make a change lone, and every
    /// publish after the first then needs a change at least `max` old, so
    /// `n` publishes take at least `(n - 1) × max`.
    #[test]
    fn a_burst_is_published_coalesced() {
        // The watcher outlives the test and stops the process when its
        // project goes or it idles: the folder is kept, and the idle
        // timeout is an hour.
        let dir = tempfile::tempdir().unwrap().keep();
        std::fs::write(dir.join(Test::MANIFEST), "{}").unwrap();
        let endpoint = Endpoint {
            address: test_address(&dir, "c"),
            log: dir.join("c.log"),
            product: std::marker::PhantomData,
        };
        let listener = bind(&endpoint).unwrap();
        let state = State::<Test>::new(&dir, endpoint.clone(), Duration::from_secs(3600));
        let serve = Arc::clone(&state);
        std::thread::spawn(move || accept(&listener, &serve));
        let max = Duration::from_millis(200);
        {
            let mut c = state.core.lock();
            c.live.poll_ms = 50;
            c.live.coalesce = crate::publish::Coalesce::new(3_600_000, 200);
        }
        let w = Arc::clone(&state);
        std::thread::spawn(move || watcher(&w));
        let mut sub = agent(&endpoint);
        sub.call(&Basic {
            method: "subscribe",
            params: json!({}),
        })
        .unwrap()
        .unwrap();
        let mut c = agent(&endpoint);
        let published =
            |s: &State<Test>| s.core.lock().live.timings.get("daemon.publish").publishes;
        // The burst: a change every 20 ms for at least 1.2 s, and until
        // `max` has published at least once.
        let (t, mut marks) = (Instant::now(), 0u64);
        while t.elapsed() < Duration::from_millis(1200) || published(&state) == 0 {
            assert!(t.elapsed() < Duration::from_secs(60), "never published");
            c.call(&Basic {
                method: "mark",
                params: json!({}),
            })
            .unwrap()
            .unwrap();
            marks += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        let during = published(&state);
        let elapsed = t.elapsed();
        let bound = u64::try_from(elapsed.as_nanos() / max.as_nanos()).unwrap();
        assert!(
            (1..=bound + 1).contains(&during),
            "{during} publishes of {marks} changes in {elapsed:?}"
        );
        // The last: with `max` an hour, only quiet publishes, once.
        let before = {
            let mut c = state.core.lock();
            c.live.coalesce.quiet = Duration::from_millis(100);
            c.live.coalesce.max = Duration::from_secs(3600);
            c.live.coalesce.mark(Instant::now());
            c.live.timings.get("daemon.publish").publishes
        };
        let t = Instant::now();
        while published(&state) == before {
            assert!(t.elapsed() < Duration::from_secs(60), "never quiet");
            std::thread::sleep(Duration::from_millis(10));
        }
        let c = state.core.lock();
        assert_eq!(
            c.live.timings.get("daemon.publish").publishes,
            before + 1,
            "the last, once quiet"
        );
        assert!(c.live.coalesce.pending().is_none());
    }

    /// Work that looks at the session now and then lets others in between
    /// its looks (#2824).
    #[test]
    fn looks_at_the_session_let_others_in_between() {
        let core = Arc::new(Fifo::new(Core::<Test> {
            session: Some(Vec::new()),
            live: Live::with_poll(250),
        }));
        let ask = |name: &str| {
            let (core, req) = (Arc::clone(&core), Request(name.into(), Value::Null));
            std::thread::spawn(move || {
                let c = lock_prepared(&core, Path::new(""), None, &req, &Job::default()).0;
                c.session.clone()
            })
        };
        let looks = ask("looks");
        let (gate, open) = &LOOKS;
        let mut g = lock(gate);
        while *g != 1 {
            g = open.wait(g).unwrap();
        }
        // Between its looks, another request has the lock.
        core.lock().session.as_mut().unwrap().push("other".into());
        *g = 2;
        open.notify_all();
        drop(g);
        let all = ["first", "other", "second", "put"].map(str::to_owned);
        assert_eq!(looks.join().unwrap(), Some(all.to_vec()));
        // A look that panics drops the session, and the work goes on.
        assert_eq!(ask("looks badly").join().unwrap(), None);
    }

    #[test]
    fn prepared_work_runs_without_the_lock() {
        let core = Arc::new(Fifo::new(Core::<Test> {
            session: Some(Vec::new()),
            live: Live::with_poll(250),
        }));
        let slow = {
            let core = Arc::clone(&core);
            std::thread::spawn(move || {
                let core = lock_prepared(
                    &core,
                    Path::new(""),
                    None,
                    &Request("slow".into(), Value::Null),
                    &Job::default(),
                )
                .0;
                core.session.clone().unwrap()
            })
        };
        // Once the slow request's work waits at the gate, another request
        // takes the lock.
        let (gate, open) = &GATE;
        let mut g = lock(gate);
        while *g != 1 {
            g = open.wait(g).unwrap();
        }
        let other = lock_prepared(
            &core,
            Path::new(""),
            None,
            &Request("quick".into(), Value::Null),
            &Job::default(),
        )
        .0;
        assert!(other.session.as_ref().unwrap().is_empty());
        drop(other);
        *g = 2;
        open.notify_all();
        drop(g);
        assert_eq!(slow.join().unwrap(), vec!["slow".to_owned()]);
    }
}
