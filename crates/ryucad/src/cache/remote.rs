//! The remote tier: a shared cache server (`ryucad.cache.1`, see
//! [`super::wire`]) behind the disk cache. A local miss asks it, and what
//! it answers is checked (header, identity, payload hash) before the disk
//! cache stores and uses it; what is built locally is sent behind
//! requests, never in their way.
//!
//! A remote never makes a request fail and never makes it slow: one that
//! doesn't answer within `cache.remote_timeout_ms`, answers with a server
//! error or refuses the token is skipped for a while (doubling up to five
//! minutes), with one warning per process, and an entry that fails its
//! checks is dropped and counted, never used. One slow answer from a remote
//! that has been answering is no reason to skip it: that read is asked once
//! more first (#2548). Only `cache push` reports
//! the remote's errors as its own.

use super::{Kind, check, wire};
use crate::error::{Code, Error, Result};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// The longest a failing remote is skipped.
const MAX_BACKOFF: Duration = Duration::from_secs(300);

/// The longest skip a warm waits out ([`Remote::patiently`]): a remote
/// skipped for longer has failed again and again, and is down.
const MAX_WAIT: Duration = Duration::from_secs(10);

/// The most a `get` batch's answer may hold.
const MAX_BATCH_BYTES: u64 = 1 << 30;

/// The most bytes of entries waiting to be sent; past it the oldest go.
pub const MAX_QUEUED: u64 = 64 << 20;

/// Entries waiting to be sent, oldest first.
#[derive(Debug, Default)]
struct Queue {
    items: VecDeque<(Kind, String, Vec<u8>)>,
    bytes: u64,
    dropped: u64,
    /// Whether the writer thread is running.
    writer: bool,
    /// Whether the writer is sending one now.
    busy: bool,
}

/// How a remote is reached.
#[derive(Clone, Debug)]
pub struct Options {
    /// The server, `https://…` (or `http://` on loopback).
    pub url: String,
    pub token: Option<String>,
    /// Whether to send what is built (`cache.remote_write`).
    pub write: bool,
    /// `cache.remote_timeout_ms`.
    pub timeout: Duration,
    /// How long a remote is first skipped after a failure (then doubling).
    pub backoff: Duration,
    /// The identity entries must have been written by: the disk cache's.
    pub identity: [u8; 32],
}

/// What a remote has done, since the process started.
#[derive(Debug, Default)]
struct Counters {
    hits: AtomicU64,
    misses: AtomicU64,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    puts: AtomicU64,
    bad: AtomicU64,
}

#[derive(Debug, Default)]
struct Health {
    /// Skipped until then, after a failure.
    skip_until: Option<Instant>,
    /// How long the next failure skips it.
    backoff: Duration,
    /// The last failure, while it lasts.
    problem: Option<Error>,
    /// The codes already warned about.
    warned: Vec<Code>,
    /// Whether it has answered since it was last skipped.
    answered: bool,
    /// Whether the last failure may pass by itself soon.
    passing: bool,
    patience: Patience,
}

/// Whether reads wait out a skip ([`Remote::patiently`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Patience {
    /// They don't: a skipped remote isn't asked.
    #[default]
    Off,
    /// The next skip is waited out.
    Ready,
    /// The skip ending then is, and no other.
    Waiting(Instant),
}

/// Why a request failed, and what may be done about it.
#[derive(Debug)]
struct Fault {
    error: Error,
    /// Nothing was answered in time: worth asking once more.
    slow: bool,
    /// It may pass by itself soon (a timeout, a 5xx): worth waiting for.
    passing: bool,
}

impl From<Error> for Fault {
    fn from(error: Error) -> Fault {
        Fault {
            error,
            slow: false,
            passing: false,
        }
    }
}

/// What a remote says of one entry.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// It holds a sound one.
    Held(Vec<u8>),
    /// It holds none, or none that is sound.
    Lacks,
    /// It wasn't asked, or didn't answer: it is skipped.
    Skipped,
}

/// What [`Remote::fetch`] got.
#[derive(Debug, Default)]
pub struct Fetched {
    pub entries: Vec<(Kind, String, Vec<u8>)>,
    /// The names (`<kind>/<key>`) it couldn't be asked for: skipped.
    pub unasked: Vec<String>,
}

/// While it lives, the remote is patient ([`Remote::patiently`]).
#[derive(Debug)]
pub struct Patient(Arc<Remote>);

impl Drop for Patient {
    fn drop(&mut self) {
        self.0.health().patience = Patience::Off;
    }
}

/// A shared cache server, as one process uses it.
#[derive(Debug)]
pub struct Remote {
    url: String,
    token: Option<String>,
    identity: [u8; 32],
    base_backoff: Duration,
    agent: ureq::Agent,
    /// Whether this machine sends what it builds: `cache.remote_write`,
    /// until the server says the token may not.
    write: AtomicBool,
    health: Mutex<Health>,
    counters: Counters,
    /// Whether the note about a bad entry has been given.
    noted: AtomicBool,
    queue: Mutex<Queue>,
    /// Wakes the writer, and whoever waits for it to finish.
    queued: Condvar,
    /// Whether the note about dropped entries has been given.
    dropped_noted: AtomicBool,
}

impl Remote {
    pub fn new(o: Options) -> Remote {
        let body = o.timeout.max(Duration::from_secs(60));
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // A host name's lookup too: unbounded, a resolver that can't
            // answer took 4.7 s a request (#971).
            .timeout_resolve(Some(o.timeout))
            .timeout_connect(Some(o.timeout))
            .timeout_recv_response(Some(o.timeout))
            .timeout_send_body(Some(body))
            .timeout_recv_body(Some(body))
            .user_agent(concat!("ryucad/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Remote {
            url: o.url.trim_end_matches('/').to_owned(),
            token: o.token,
            identity: o.identity,
            base_backoff: o.backoff,
            agent,
            write: AtomicBool::new(o.write),
            health: Mutex::new(Health {
                backoff: o.backoff,
                ..Health::default()
            }),
            counters: Counters::default(),
            noted: AtomicBool::new(false),
            queue: Mutex::new(Queue::default()),
            queued: Condvar::new(),
            dropped_noted: AtomicBool::new(false),
        }
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues an entry to be sent on the writer thread, never blocking: at
    /// most [`MAX_QUEUED`] bytes wait, the oldest dropped past it (with one
    /// note). Nothing is queued while this machine doesn't write.
    pub fn send_later(self: &Arc<Self>, kind: Kind, key: String, bytes: Vec<u8>) {
        if !self.writes() {
            return;
        }
        let mut q = self.queue();
        q.bytes += bytes.len() as u64;
        q.items.push_back((kind, key, bytes));
        self.trim(&mut q);
        if !q.writer {
            q.writer = true;
            let me = Arc::downgrade(self);
            std::thread::spawn(move || write_behind(me));
        }
        drop(q);
        self.queued.notify_all();
    }

    /// Drops the oldest entries while more than [`MAX_QUEUED`] bytes wait
    /// (keeping the newest), with one note the first time.
    fn trim(&self, q: &mut Queue) {
        while q.bytes > MAX_QUEUED && q.items.len() > 1 {
            let (_, _, old) = q.items.pop_front().expect("more than one");
            q.bytes -= old.len() as u64;
            q.dropped += 1;
            if !self.dropped_noted.swap(true, Ordering::Relaxed) {
                eprintln!(
                    "ryucad: more than {} MiB waits for the shared cache at {}; the oldest entries \
                     aren't sent (`ryucad cache push` sends them)",
                    MAX_QUEUED >> 20,
                    self.url
                );
            }
        }
    }

    /// Waits up to `timeout` for every queued entry to be sent (or
    /// dropped); whether the queue emptied. It stops waiting as soon as the
    /// remote is skipped after a failure: nothing would be sent before the
    /// deadline, and a remote never makes a request slow.
    pub fn flush(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut q = self.queue();
        while !q.items.is_empty() || q.busy {
            let now = Instant::now();
            if now >= deadline || (!q.busy && !self.available()) {
                return false;
            }
            // Woken when the writer sends, fails or drops an entry; a
            // skip that began apart from it is noticed within the step.
            let step = (deadline - now).min(Duration::from_millis(100));
            q = self
                .queued
                .wait_timeout(q, step)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Whether what is built is sent.
    pub fn writes(&self) -> bool {
        self.write.load(Ordering::Relaxed)
    }

    fn health(&self) -> std::sync::MutexGuard<'_, Health> {
        self.health.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the remote is being asked (not skipped after a failure).
    pub fn available(&self) -> bool {
        self.health().skip_until.is_none_or(|t| Instant::now() >= t)
    }

    /// Has reads wait out the next skip that may pass soon (a timeout or a
    /// 5xx, at most [`MAX_WAIT`]) and ask again, once: for `cache warm`,
    /// whose whole purpose is to fetch. Every read that meets that skip
    /// waits for it; a skip after it is a skip.
    pub fn patiently(self: &Arc<Self>) -> Patient {
        self.health().patience = Patience::Ready;
        Patient(Arc::clone(self))
    }

    /// Waits out the skip in force, if reads are to; whether it did.
    fn waited(&self) -> bool {
        let mut waited = None;
        loop {
            let mut h = self.health();
            let now = Instant::now();
            let Some(until) = h.skip_until.filter(|t| *t > now) else {
                return waited.is_some();
            };
            // One that began while this waited isn't waited for.
            if waited.is_some_and(|w| w != until) || !h.passing {
                return false;
            }
            match h.patience {
                Patience::Ready if until - now <= MAX_WAIT => {
                    h.patience = Patience::Waiting(until);
                }
                Patience::Waiting(t) if t == until => {}
                _ => return false,
            }
            drop(h);
            waited = Some(until);
            // In steps: an answer to someone else ends the skip early.
            std::thread::sleep((until - now).min(Duration::from_millis(50)));
        }
    }

    /// Whether reads are asked now, once a skip they wait out is over.
    pub fn may_ask(&self) -> bool {
        self.available() || self.waited()
    }

    /// Skips the remote for a while after `fault`, warning once per code.
    fn failed(&self, fault: impl Into<Fault>) {
        let Fault {
            error: e, passing, ..
        } = fault.into();
        let mut h = self.health();
        h.answered = false;
        h.passing = passing;
        let wait = match e.code {
            // A token won't start working by itself.
            Code::CacheRemoteRefused => MAX_BACKOFF,
            _ => h.backoff,
        };
        h.skip_until = Some(Instant::now() + wait);
        h.backoff = (h.backoff * 2).min(MAX_BACKOFF);
        Remote::warn(&mut h, &e, "the shared cache is skipped for now");
        h.problem = Some(e);
    }

    /// Warns of `e` on stderr (the daemon's log), once per code.
    fn warn(h: &mut Health, e: &Error, what: &str) {
        if !h.warned.contains(&e.code) {
            h.warned.push(e.code);
            eprintln!(
                "ryucad: {what} ({}): {}",
                serde_json::to_value(e.code).unwrap_or_default(),
                e.message
            );
        }
    }

    fn succeeded(&self) {
        let mut h = self.health();
        h.skip_until = None;
        h.backoff = self.base_backoff;
        h.problem = None;
        h.answered = true;
    }

    /// The last failure, while the remote is skipped for it.
    pub fn problem(&self) -> Option<Error> {
        self.health().problem.clone()
    }

    /// Counts an entry that failed its checks, noting it once.
    pub fn bad(&self, what: &str) {
        self.counters.bad.fetch_add(1, Ordering::Relaxed);
        if !self.noted.swap(true, Ordering::Relaxed) {
            eprintln!(
                "ryucad: dropped an entry from the shared cache at {} ({what}); it is never used",
                self.url
            );
        }
    }

    fn unreachable(&self, e: &dyn std::fmt::Display) -> Error {
        Error::new(
            Code::CacheRemoteUnreachable,
            format!("can't reach the shared cache at {}: {e}", self.url),
        )
        .with("url", &self.url)
    }

    /// The error for an answer's status, if it is one.
    fn refusal(&self, status: u16) -> Option<Error> {
        match status {
            401 => Some(
                Error::new(
                    Code::CacheRemoteRefused,
                    format!("the shared cache at {} refused the token", self.url),
                )
                .with("url", &self.url)
                .with("status", status),
            ),
            403 => Some(
                Error::new(
                    Code::CacheRemoteRefused,
                    format!(
                        "the token may not write to the shared cache at {}",
                        self.url
                    ),
                )
                .with("url", &self.url)
                .with("status", status),
            ),
            500.. => Some(
                self.unreachable(&format!("it answered {status}"))
                    .with("status", status),
            ),
            _ => None,
        }
    }

    fn request(&self, method: &str, path: &str) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        let mut r = match method {
            "PUT" => self.agent.put(format!("{}{path}", self.url)),
            _ => self.agent.post(format!("{}{path}", self.url)),
        };
        if let Some(t) = &self.token {
            r = r.header("Authorization", format!("Bearer {t}"));
        }
        r
    }

    /// Sends a request, giving the status and body (read up to `limit`).
    fn send(
        &self,
        r: core::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        limit: u64,
    ) -> core::result::Result<(u16, Vec<u8>), Fault> {
        // Asked again only where nothing was answered: a body may take a
        // minute to stall, and a remote never makes a request slow.
        let mut resp = r.map_err(|e| {
            let slow = matches!(e, ureq::Error::Timeout(_));
            Fault {
                error: self.unreachable(&e),
                slow,
                passing: slow,
            }
        })?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| Fault {
                passing: matches!(e, ureq::Error::Timeout(_)),
                slow: false,
                error: self.unreachable(&e),
            })?;
        self.counters
            .bytes_in
            .fetch_add(body.len() as u64, Ordering::Relaxed);
        match self.refusal(status) {
            Some(error) => Err(Fault {
                error,
                slow: false,
                passing: status >= 500,
            }),
            None => Ok((status, body)),
        }
    }

    /// Runs the read `f` unless the remote is skipped; a failure skips it.
    /// One it was too slow for is asked once more first, if the remote has
    /// answered since it was last skipped.
    fn guarded<T>(&self, f: impl Fn() -> core::result::Result<T, Fault>) -> Option<T> {
        if !self.may_ask() {
            return None;
        }
        loop {
            let mut got = f();
            if got.as_ref().is_err_and(|e| e.slow) && self.answering() {
                got = f();
            }
            match got {
                Ok(v) => {
                    self.succeeded();
                    return Some(v);
                }
                Err(e) => self.failed(e),
            }
            if !self.waited() {
                return None;
            }
        }
    }

    /// Whether it isn't skipped and has answered since it last was.
    fn answering(&self) -> bool {
        self.available() && self.health().answered
    }

    /// The entry of `kind` under `key`, checked, if the remote holds a
    /// sound one and answers.
    pub fn get(&self, kind: Kind, key: &str) -> Answer {
        let Some(got) = self.guarded(|| {
            let mut r = self
                .agent
                .get(format!("{}{}", self.url, wire::path(kind, key)));
            if let Some(t) = &self.token {
                r = r.header("Authorization", format!("Bearer {t}"));
            }
            self.send(r.call(), wire::MAX_ENTRY)
        }) else {
            return Answer::Skipped;
        };
        match got {
            (200, bytes) => self.checked(bytes).map_or(Answer::Lacks, Answer::Held),
            _ => {
                self.counters.misses.fetch_add(1, Ordering::Relaxed);
                Answer::Lacks
            }
        }
    }

    /// `bytes` if they are a sound entry this build's identity wrote.
    fn checked(&self, bytes: Vec<u8>) -> Option<Vec<u8>> {
        if check(&bytes) == Some(self.identity) {
            self.counters.hits.fetch_add(1, Ordering::Relaxed);
            Some(bytes)
        } else {
            self.bad("its header, identity or hash is wrong");
            None
        }
    }

    /// Which of `names` the remote holds (`has`, in batches); `None` when
    /// it can't be asked.
    pub fn has(&self, names: &[String]) -> Option<Vec<String>> {
        let mut held = Vec::new();
        for chunk in names.chunks(wire::MAX_HAS) {
            // Each name asked for, once: a server answering one twice, or
            // one not asked for, can't make it held twice.
            let mut asked: std::collections::HashSet<&str> =
                chunk.iter().map(String::as_str).collect();
            let answer = self.guarded(|| {
                let body = serde_json::to_vec(chunk).expect("names serialize");
                self.send(
                    self.request("POST", "/v1/has")
                        .header("Content-Type", "application/json")
                        .send(&body[..]),
                    64 << 20,
                )
            })?;
            match answer {
                (200, bytes) => match serde_json::from_slice::<Vec<String>>(&bytes) {
                    Ok(v) => held.extend(v.into_iter().filter(|n| asked.remove(n.as_str()))),
                    Err(_) => {
                        self.failed(self.unreachable(&"its answer to has isn't a list of names"));
                        return None;
                    }
                },
                (s, _) => {
                    self.failed(self.unreachable(&format!("it answered has with {s}")));
                    return None;
                }
            }
        }
        Some(held)
    }

    /// The entries of `wanted` the remote holds, checked: `has` first, then
    /// `get` for what it holds, in batches. What it doesn't hold is left
    /// out; what it can't be asked for is said.
    pub fn fetch(&self, wanted: &[(Kind, String)]) -> Fetched {
        let names: Vec<String> = wanted.iter().map(|(k, key)| wire::name(*k, key)).collect();
        let Some(held) = self.has(&names) else {
            return Fetched {
                entries: Vec::new(),
                unasked: names,
            };
        };
        let misses = names.len().saturating_sub(held.len()) as u64;
        self.counters.misses.fetch_add(misses, Ordering::Relaxed);
        let mut out = Vec::new();
        let mut asked = 0;
        for chunk in held.chunks(wire::MAX_GET) {
            let Some(answer) = self.guarded(|| {
                let body = serde_json::to_vec(chunk).expect("names serialize");
                self.send(
                    self.request("POST", "/v1/get")
                        .header("Content-Type", "application/json")
                        .send(&body[..]),
                    MAX_BATCH_BYTES,
                )
            }) else {
                break;
            };
            let entries = match answer {
                (200, bytes) => wire::decode_batch(&bytes, chunk.len()),
                _ => None,
            };
            let Some(entries) = entries else {
                self.failed(self.unreachable(&"its answer to get isn't the entries asked for"));
                break;
            };
            asked += chunk.len();
            for (name, e) in chunk.iter().zip(entries) {
                let (kind, key) = wire::parse_name(name).expect("names it was given");
                match e.and_then(|b| self.checked(b)) {
                    Some(b) => out.push((kind, key.to_owned(), b)),
                    None => {
                        self.counters.misses.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
        Fetched {
            entries: out,
            unasked: held[asked..].to_vec(),
        }
    }

    /// Sends one entry; whether the remote stored it (`false`: it held it
    /// already). Errors are the remote's, as `cache push` reports them; a
    /// 403 stops this process writing.
    pub fn put(&self, kind: Kind, key: &str, bytes: &[u8]) -> Result<bool> {
        self.write(kind, key, bytes).map_err(|f| f.error)
    }

    fn write(&self, kind: Kind, key: &str, bytes: &[u8]) -> core::result::Result<bool, Fault> {
        let r = self.send(
            self.request("PUT", &wire::path(kind, key))
                .header("Content-Type", "application/octet-stream")
                .send(bytes),
            1 << 20,
        );
        match r {
            Ok((201, _)) | Ok((200, _)) => {
                self.counters.puts.fetch_add(1, Ordering::Relaxed);
                self.counters
                    .bytes_out
                    .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                Ok(matches!(r, Ok((201, _))))
            }
            Ok((status, _)) => Err(Error::new(
                Code::CacheRemoteUnreachable,
                format!(
                    "the shared cache at {} refused an entry ({status})",
                    self.url
                ),
            )
            .with("url", &self.url)
            .with("status", status)
            .with("key", key)
            .into()),
            Err(e) => {
                // A read token: reading goes on, writing stops.
                if e.error.details["status"] == 403 {
                    self.write.store(false, Ordering::Relaxed);
                    Remote::warn(&mut self.health(), &e.error, "nothing more is sent");
                }
                Err(e)
            }
        }
    }

    /// `GET /v1/info`: the protocol, what the server holds, and whether the
    /// token may write.
    pub fn info(&self) -> Result<Value> {
        let mut r = self.agent.get(format!("{}/v1/info", self.url));
        if let Some(t) = &self.token {
            r = r.header("Authorization", format!("Bearer {t}"));
        }
        let (status, body) = self.send(r.call(), 1 << 20).map_err(|f| f.error)?;
        let info: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        if status != 200 || info["protocol"] != wire::PROTOCOL {
            return Err(self.unreachable(&format!(
                "it doesn't speak {} (it answered {status})",
                wire::PROTOCOL
            )));
        }
        Ok(info)
    }

    /// What `cache.stats` says of the remote.
    pub fn stats(&self) -> Value {
        let c = &self.counters;
        let n = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let q = self.queue();
        let h = self.health();
        json!({
            "url": self.url,
            "token": self.token.is_some(),
            "reachable": h.problem.is_none(),
            "write": self.writes(),
            "hits": n(&c.hits),
            "misses": n(&c.misses),
            "bytes_in": n(&c.bytes_in),
            "bytes_out": n(&c.bytes_out),
            "puts": n(&c.puts),
            "bad": n(&c.bad),
            "problem": h.problem,
            "queued": q.items.len(),
            "queued_bytes": q.bytes,
            "dropped": q.dropped,
        })
    }
}

/// The writer thread: sends queued entries one at a time while the remote
/// is reachable, waiting while it is skipped. An entry the remote refuses
/// as unsound is dropped; one it couldn't take for now waits again, at the
/// front. It ends when the queue's remote is gone, or this machine stops
/// writing.
fn write_behind(remote: Weak<Remote>) {
    loop {
        let Some(r) = remote.upgrade() else {
            return;
        };
        let mut q = r.queue();
        if !r.writes() {
            q.items.clear();
            q.bytes = 0;
            q.writer = false;
            drop(q);
            r.queued.notify_all();
            return;
        }
        let Some(item) = q.items.pop_front() else {
            // Wake now and then to notice the remote is gone.
            let _ = r.queued.wait_timeout(q, Duration::from_secs(1));
            continue;
        };
        if !r.available() {
            q.items.push_front(item);
            drop(q);
            drop(r);
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        q.bytes -= item.2.len() as u64;
        q.busy = true;
        drop(q);
        let sent = r.write(item.0, &item.1, &item.2);
        let mut q = r.queue();
        q.busy = false;
        match sent {
            Ok(_) => r.succeeded(),
            // Unsound, or refused for good: never sent again.
            Err(e) if e.error.details["status"].as_u64().is_some_and(|s| s < 500) => {
                // A token refused: nothing is asked for a while either.
                if e.error.details["status"] == 401 {
                    r.failed(e);
                }
            }
            Err(e) => {
                // Back at the front; what was queued while it was out may
                // have filled the bound, which it must keep.
                q.bytes += item.2.len() as u64;
                q.items.push_front(item);
                r.trim(&mut q);
                r.failed(e);
            }
        }
        drop(q);
        r.queued.notify_all();
    }
}

#[cfg(test)]
#[path = "../../tests/fake_cache/mod.rs"]
pub(crate) mod fake;

#[cfg(test)]
pub(crate) mod tests {
    use super::fake::{Fake, READ, WRITE};
    use super::*;
    use crate::cache::entry;

    pub const ME: [u8; 32] = [3; 32];

    pub fn options(fake: &Fake, token: Option<&str>) -> Options {
        Options {
            url: format!("{}/", fake.url),
            token: token.map(str::to_owned),
            write: true,
            timeout: Duration::from_millis(500),
            backoff: Duration::from_millis(100),
            identity: ME,
        }
    }

    fn key(i: u32) -> String {
        format!("{:064x}", i)
    }

    #[test]
    fn entries_go_up_and_come_back_checked() {
        let fake = Fake::start();
        let r = Remote::new(options(&fake, Some(WRITE)));
        assert_eq!(r.info().unwrap()["write"], true);
        let e = entry(&ME, b"payload");
        assert!(r.put(Kind::Feature, &key(1), &e).unwrap(), "stored");
        assert!(!r.put(Kind::Feature, &key(1), &e).unwrap(), "held already");
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Held(e));
        assert_eq!(r.get(Kind::Tool, &key(1)), Answer::Lacks, "kinds are apart");
        assert_eq!(r.get(Kind::Feature, &key(2)), Answer::Lacks);
        // Another identity's entry under this key is never used.
        let theirs = entry(&[4; 32], b"payload");
        r.put(Kind::Mesh, &key(5), &theirs).unwrap();
        assert_eq!(r.get(Kind::Mesh, &key(5)), Answer::Lacks);
        // Nor one the server garbles.
        fake.with(|s| s.garble = true);
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Lacks);
        let s = r.stats();
        assert_eq!(
            (s["hits"].as_u64(), s["misses"].as_u64()),
            (Some(1), Some(2))
        );
        assert_eq!(s["bad"], 2);
        assert_eq!(s["puts"], 3);
        assert_eq!(s["reachable"], true);
        assert!(r.available(), "a bad entry doesn't skip the remote");
    }

    #[test]
    fn a_read_token_reads_and_may_not_write() {
        let fake = Fake::start();
        let w = Remote::new(options(&fake, Some(WRITE)));
        w.put(Kind::Tool, &key(7), &entry(&ME, b"t")).unwrap();
        let r = Remote::new(options(&fake, Some(READ)));
        assert_eq!(r.info().unwrap()["write"], false);
        assert!(matches!(r.get(Kind::Tool, &key(7)), Answer::Held(_)));
        let e = r.put(Kind::Tool, &key(8), &entry(&ME, b"t")).unwrap_err();
        assert_eq!(e.code, Code::CacheRemoteRefused);
        assert_eq!(e.details["status"], 403);
        assert!(!r.writes(), "it stops writing");
        assert!(r.available(), "and goes on reading");
        assert!(matches!(r.get(Kind::Tool, &key(7)), Answer::Held(_)));
        // An entry the server finds unsound is refused as such.
        let mut broken = entry(&ME, b"t");
        broken[super::super::HEADER_LEN] ^= 1;
        let e = w.put(Kind::Tool, &key(9), &broken).unwrap_err();
        assert_eq!(e.details["status"], 400);
    }

    #[test]
    fn a_refused_token_skips_the_remote() {
        let fake = Fake::start();
        let r = Remote::new(options(&fake, Some("not-a-token")));
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Skipped);
        assert!(!r.available());
        assert_eq!(r.stats()["problem"]["code"], "cache_remote_refused");
        let asked = fake.count("GET", "/v1/");
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Skipped);
        assert_eq!(fake.count("GET", "/v1/"), asked, "not asked while skipped");
        let none = Remote::new(options(&fake, None));
        assert_eq!(none.get(Kind::Feature, &key(1)), Answer::Skipped);
        assert_eq!(none.stats()["problem"]["code"], "cache_remote_refused");
        fake.with(|s| s.anonymous_read = true);
        let anyone = Remote::new(options(&fake, None));
        assert_eq!(anyone.get(Kind::Feature, &key(1)), Answer::Lacks);
        assert!(anyone.available(), "a miss, read anonymously");
    }

    #[test]
    fn a_failing_remote_is_skipped_for_longer_each_time() {
        let fake = Fake::start();
        fake.with(|s| s.fail = Some(503));
        let r = Remote::new(options(&fake, Some(READ)));
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Skipped);
        assert_eq!(r.stats()["problem"]["code"], "cache_remote_unreachable");
        assert_eq!(r.stats()["reachable"], false);
        assert_eq!(r.health().backoff, Duration::from_millis(200), "doubled");
        let asked = fake.count("GET", "/v1/");
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Skipped);
        assert_eq!(fake.count("GET", "/v1/"), asked);
        std::thread::sleep(Duration::from_millis(150));
        fake.with(|s| s.fail = None);
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Lacks, "a miss now");
        assert!(r.available());
        assert_eq!(r.stats()["reachable"], true);
        assert_eq!(r.health().backoff, Duration::from_millis(100), "reset");
    }

    #[test]
    fn a_slow_remote_times_out() {
        let fake = Fake::start();
        fake.with(|s| s.delay = Duration::from_secs(3));
        let r = Remote::new(options(&fake, Some(READ)));
        let start = Instant::now();
        assert_eq!(r.get(Kind::Feature, &key(1)), Answer::Skipped);
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
        assert!(!r.available());
        // Nothing listens there at all.
        let gone = Remote::new(Options {
            url: "http://127.0.0.1:1".to_owned(),
            ..options(&fake, Some(READ))
        });
        assert_eq!(gone.get(Kind::Feature, &key(1)), Answer::Skipped);
        assert_eq!(gone.stats()["problem"]["code"], "cache_remote_unreachable");
    }

    #[test]
    fn writes_go_behind_on_a_thread() {
        let fake = Fake::start();
        // A skip that never ends by itself: the test ends it, so nothing
        // here depends on how fast the runner is (#225).
        let r = Arc::new(Remote::new(Options {
            backoff: Duration::from_secs(3600),
            ..options(&fake, Some(WRITE))
        }));
        for i in 0..20 {
            r.send_later(Kind::Feature, key(i), entry(&ME, &i.to_le_bytes()));
        }
        assert!(r.flush(Duration::from_secs(10)));
        assert_eq!(fake.held(), 20);
        assert_eq!(r.stats()["queued"], 0);
        // While the remote fails, entries wait, and go when it is back.
        fake.with(|s| s.fail = Some(500));
        r.send_later(Kind::Feature, key(100), entry(&ME, b"later"));
        // The writer puts the entry back before it skips the remote, both
        // under the queue's lock.
        let deadline = Instant::now() + Duration::from_secs(60);
        while r.available() {
            assert!(Instant::now() < deadline, "the failed send never skipped");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(r.stats()["queued"], 1);
        fake.with(|s| s.fail = None);
        // A flush doesn't wait out the skip; once it ends, the entry goes.
        assert!(!r.flush(Duration::from_secs(10)));
        assert_eq!(r.stats()["queued"], 1);
        r.health().skip_until = Some(Instant::now());
        assert!(r.flush(Duration::from_secs(10)));
        assert_eq!(fake.held(), 21);
        // An unsound entry is dropped, not retried.
        r.send_later(Kind::Feature, key(101), b"not an entry".to_vec());
        assert!(r.flush(Duration::from_secs(10)));
        assert_eq!(fake.held(), 21);
    }

    #[test]
    fn a_read_token_or_a_reader_queues_nothing() {
        let fake = Fake::start();
        let reader = Arc::new(Remote::new(Options {
            write: false,
            ..options(&fake, Some(WRITE))
        }));
        reader.send_later(Kind::Tool, key(1), entry(&ME, b"x"));
        assert_eq!(reader.stats()["queued"], 0);
        let r = Arc::new(Remote::new(options(&fake, Some(READ))));
        r.send_later(Kind::Tool, key(1), entry(&ME, b"x"));
        r.send_later(Kind::Tool, key(2), entry(&ME, b"y"));
        assert!(r.flush(Duration::from_secs(10)));
        assert!(!r.writes(), "403: it stops writing");
        assert!(r.available(), "and goes on reading");
        assert_eq!(fake.held(), 0);
        assert_eq!(fake.count("PUT", "/v1/"), 1, "the rest never sent");
        r.send_later(Kind::Tool, key(3), entry(&ME, b"z"));
        assert_eq!(r.stats()["queued"], 0);
    }

    #[test]
    fn past_the_bound_the_oldest_are_dropped() {
        let fake = Fake::start();
        // The first send stalls while the rest are queued, then fails: the
        // entry it puts back must not take the queue past the bound. A
        // long backoff keeps the writer from sending again before we look.
        fake.with(|s| {
            s.fail = Some(500);
            s.delay = Duration::from_millis(300);
        });
        let r = Arc::new(Remote::new(Options {
            backoff: Duration::from_secs(60),
            ..options(&fake, Some(WRITE))
        }));
        let big = vec![0u8; (MAX_QUEUED / 4) as usize];
        let entries: Vec<_> = (0..6).map(|_| entry(&ME, &big)).collect();
        let mut entries = entries.into_iter();
        r.send_later(Kind::Mesh, key(0), entries.next().unwrap());
        // The rest go while the first is out.
        let deadline = Instant::now() + Duration::from_secs(30);
        while !r.queue().busy {
            assert!(Instant::now() < deadline, "the writer never sent");
            std::thread::sleep(Duration::from_millis(1));
        }
        for (i, e) in (1..).zip(entries) {
            r.send_later(Kind::Mesh, key(i), e);
        }
        // Once the failure is recorded, the entry is back in the queue.
        while r.stats()["problem"].is_null() {
            assert!(Instant::now() < deadline, "the send never failed");
            std::thread::sleep(Duration::from_millis(10));
        }
        let s = r.stats();
        assert!(s["queued_bytes"].as_u64().unwrap() <= MAX_QUEUED);
        assert!(s["dropped"].as_u64().unwrap() >= 2, "{s}");
        // The newest stay.
        let q = r.queue();
        assert_eq!(q.items.back().unwrap().1, key(5));
    }

    #[test]
    fn a_name_answered_twice_is_held_once() {
        let fake = Fake::start();
        let w = Remote::new(options(&fake, Some(WRITE)));
        w.put(Kind::Mesh, &key(1), &entry(&ME, b"one")).unwrap();
        fake.with(|s| s.has_twice = true);
        let r = Remote::new(options(&fake, Some(READ)));
        let names = [
            wire::name(Kind::Mesh, &key(1)),
            wire::name(Kind::Mesh, &key(2)),
        ];
        assert_eq!(r.has(&names), Some(vec![names[0].clone()]));
        // One asked for, one held: one `get` of one, no miss counted wrong.
        let got = r.fetch(&[(Kind::Mesh, key(1))]).entries;
        assert_eq!(got.len(), 1);
        assert_eq!(fake.count("POST", "/v1/get"), 1);
        let s = r.stats();
        assert_eq!(
            (s["hits"].as_u64(), s["misses"].as_u64()),
            (Some(1), Some(0))
        );
    }

    #[test]
    fn a_flush_stops_waiting_when_the_remote_is_skipped() {
        let fake = Fake::start();
        // Nothing listens there: the first send fails and skips it.
        let gone = Arc::new(Remote::new(Options {
            url: "http://127.0.0.1:1".to_owned(),
            ..options(&fake, Some(WRITE))
        }));
        gone.send_later(Kind::Feature, key(1), entry(&ME, b"x"));
        let start = Instant::now();
        assert!(!gone.flush(Duration::from_secs(20)));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(gone.stats()["queued"], 1, "kept for when it is back");
        // A refused token: likewise.
        let refused = Arc::new(Remote::new(options(&fake, Some("not-a-token"))));
        for i in 0..3 {
            refused.send_later(Kind::Feature, key(i), entry(&ME, b"x"));
        }
        let start = Instant::now();
        assert!(!refused.flush(Duration::from_secs(20)));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn an_entry_too_large_is_dropped_not_retried() {
        let fake = Fake::start();
        fake.with(|s| s.max_entry = 1024);
        let r = Arc::new(Remote::new(options(&fake, Some(WRITE))));
        let e = r
            .put(Kind::Mesh, &key(1), &entry(&ME, &[0u8; 2048]))
            .unwrap_err();
        assert_eq!(e.details["status"], 413);
        assert!(r.available(), "the remote isn't skipped for it");
        r.send_later(Kind::Mesh, key(2), entry(&ME, &[0u8; 2048]));
        r.send_later(Kind::Mesh, key(3), entry(&ME, b"small"));
        assert!(r.flush(Duration::from_secs(10)));
        assert_eq!(fake.held(), 1);
        assert_eq!(fake.count("PUT", "/v1/meshes/"), 3, "each sent once");
    }

    #[test]
    fn batches_ask_what_is_held_then_get_it() {
        let fake = Fake::start();
        let w = Remote::new(options(&fake, Some(WRITE)));
        // 300 held of 600 asked: two `get`s of at most 256.
        let mut wanted = Vec::new();
        for i in 0..600 {
            if i % 2 == 0 {
                w.put(Kind::Mesh, &key(i), &entry(&ME, &i.to_le_bytes()))
                    .unwrap();
            }
            wanted.push((Kind::Mesh, key(i)));
        }
        let r = Remote::new(options(&fake, Some(READ)));
        let got = r.fetch(&wanted).entries;
        assert_eq!(got.len(), 300);
        assert_eq!(got[1].1, key(2));
        assert_eq!(&got[1].2[super::super::HEADER_LEN..], &2u32.to_le_bytes());
        assert_eq!(fake.count("POST", "/v1/has"), 1);
        assert_eq!(fake.count("POST", "/v1/get"), 2);
        let s = r.stats();
        assert_eq!(
            (s["hits"].as_u64(), s["misses"].as_u64()),
            (Some(300), Some(300))
        );
        // Garbled in a batch: dropped, counted.
        fake.with(|s| s.garble = true);
        assert!(r.fetch(&wanted[..4]).entries.is_empty());
        assert_eq!(r.stats()["bad"], 2);
        // Nothing asked for, nothing sent.
        assert!(r.fetch(&[]).entries.is_empty());
        assert_eq!(fake.count("POST", "/v1/has"), 2);
    }
}
