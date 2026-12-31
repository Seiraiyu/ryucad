//! A product's `session --stdio` (ryucad's design 603, lifted here for
//! ryueda in its 15.B, design 1366 phase 5): a script's one connection. It reads one JSON-RPC 2.0 request a line on stdin and
//! writes each answer on stdout in order, the daemon's own response line
//! and the bytes it announces. One process and one `session.hello`
//! serve the whole run, relative paths mean the script's folder, and
//! with no daemon one session in this process answers instead, in the
//! same framing. One loop for every product, so their sessions can't
//! drift; what differs is the product's [`Script`]. See
//! `docs/claude/ryucad-scripting.md`.

use crate::Serve;
use crate::interrupt as cancel;
use crate::job::{Ask, Job};
use crate::rpc::{Answer, Raw, parse_request_line, rpc_response, write_raw_response};
use interprocess::local_socket::{RecvHalf, SendHalf};
use ryu_doc::error::{Code, Error, Result};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What a product's `session --stdio` needs beside its daemon's `Serve`
/// (ryueda 15.B, design 1366 phase 5): one loop for ryucad and ryueda,
/// so the two sessions can't drift.
pub trait Script: Serve {
    /// `params` of `method` with its relative paths made absolute against
    /// `here`, as the daemon takes them (ryucad's and ryueda's
    /// `client::absolute_params`).
    fn absolute(method: &str, params: &mut Value, here: &Path);
    /// The project `here` is in (`find_root`), or the refusal the CLI
    /// gives outside one.
    fn find_root(here: &Path) -> Result<PathBuf>;
    /// Answers one request in this process, as the CLI's in-process path
    /// does: parsed (its preview too), authored by `me`, answered against
    /// the session in `slot`.
    fn local(
        slot: &mut Option<Self::Session>,
        me: Option<&str>,
        root: &Path,
        method: &str,
        params: Option<Value>,
        job: &Job,
    ) -> Result<Answer>;
    /// Before the process ends with a session of its own (ryucad's shared
    /// cache flush). Nothing by default.
    fn finish(slot: &Option<Self::Session>) {
        let _ = slot;
    }
}

/// Where answers go (stdout), shared by the loop and the thread copying
/// what the daemon sends, written a whole answer at a time.
pub type Out<W> = Arc<Mutex<W>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One of the script's request lines, read.
#[derive(Debug, PartialEq)]
pub struct Line {
    /// Its `id`, given back with its answer (null when it has none).
    pub id: Value,
    pub method: String,
    pub params: Option<Value>,
}

impl Line {
    /// Reads `text` (one line, without its break) as the daemon reads a
    /// line, with its paths made absolute against `here`
    /// ([`Script::absolute`]). `Err` holds the id to answer (null when
    /// the line isn't JSON) and why it isn't a request.
    pub fn read<S: Script>(text: &str, here: &Path) -> std::result::Result<Line, (Value, Error)> {
        let (id, parsed) = parse_request_line(text);
        let (method, mut params) = match parsed {
            Ok(p) => p,
            Err(e) => return Err((id, e)),
        };
        if let Some(p) = params.as_mut() {
            S::absolute(&method, p, here);
        }
        Ok(Line { id, method, params })
    }

    /// Whether it is one of the long requests, which take a token.
    pub fn long<S: Script>(&self) -> bool {
        S::LONG.contains(&self.method.as_str())
    }

    /// A long request's token: the script's own, else one given it here,
    /// so that Ctrl+C can cancel it. `None` for other requests, and for
    /// params that aren't an object (the request's checks refuse them).
    pub fn token<S: Script>(&mut self) -> Option<String> {
        if !self.long::<S>() {
            return None;
        }
        let map = self
            .params
            .get_or_insert_with(|| json!({}))
            .as_object_mut()?;
        match map.get("token") {
            Some(Value::String(t)) => Some(t.clone()),
            Some(_) => None,
            None => {
                let t = next_token();
                map.insert("token".into(), json!(t));
                Some(t)
            }
        }
    }

    /// The line the daemon is sent, with its break.
    pub fn text(&self) -> String {
        let mut v = json!({"jsonrpc": "2.0", "id": self.id, "method": self.method});
        if let Some(p) = &self.params {
            v["params"] = p.clone();
        }
        let mut t = v.to_string();
        t.push('\n');
        t
    }

    /// The agent a `session.hello` line names, when it is one
    /// (`Some(None)`: the default agent).
    pub fn hello_name(&self) -> Option<Option<String>> {
        (self.method == "session.hello").then(|| {
            self.params
                .as_ref()
                .and_then(|p| p["name"].as_str())
                .map(str::to_owned)
        })
    }
}

/// A token for one of this session's long requests: its process and a
/// count, unique among its participant's requests.
fn next_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    format!("stdio-{}-{n}", std::process::id())
}

/// Writes `answer` to the request `id` as the daemon writes it: the
/// response line, then the bytes it announces. `Ok(true)` when it is a
/// result, not a refusal.
pub fn write_answer<W: Write>(
    out: &Out<W>,
    id: &Value,
    answer: Result<Answer>,
) -> std::io::Result<bool> {
    let mut w = lock(out);
    let (ok, bytes) = match answer {
        Ok(Answer {
            raw: Some(raw),
            binary,
            ..
        }) => {
            write_raw_response(&mut *w, id, &raw)?;
            (!matches!(raw, Raw::Error { .. }), binary)
        }
        Ok(a) => {
            w.write_all(rpc_response(id.clone(), &Ok(a.result)).as_bytes())?;
            (true, a.binary)
        }
        Err(e) => {
            w.write_all(rpc_response(id.clone(), &Err(e)).as_bytes())?;
            (false, None)
        }
    };
    w.write_all(b"\n")?;
    if let Some(b) = bytes {
        w.write_all(&b)?;
    }
    w.flush()?;
    Ok(ok)
}

/// What the session needs to know of a line the daemon sent, read
/// without building its result (a rebuild's report may be most of a
/// gigabyte, #533).
#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    /// An answer, not a notification (which has a method).
    pub answer: bool,
    /// An answer that is a result, not a refusal.
    pub ok: bool,
    /// How many bytes follow the line.
    pub binary: Option<usize>,
}

impl Frame {
    pub fn of(line: &str) -> Frame {
        #[derive(serde::Deserialize)]
        struct Peek<'a> {
            #[serde(default)]
            method: Option<serde::de::IgnoredAny>,
            #[serde(default, borrow)]
            result: Option<&'a serde_json::value::RawValue>,
            #[serde(default)]
            error: Option<serde::de::IgnoredAny>,
        }
        #[derive(serde::Deserialize)]
        struct Announced {
            #[serde(default)]
            binary: Option<Length>,
        }
        #[derive(serde::Deserialize)]
        struct Length {
            length: usize,
        }
        let Ok(p) = serde_json::from_str::<Peek>(line) else {
            // Not ours to judge: an answer that failed.
            return Frame {
                answer: true,
                ok: false,
                binary: None,
            };
        };
        let binary = p
            .result
            .filter(|r| r.get().starts_with('{'))
            .and_then(|r| serde_json::from_str::<Announced>(r.get()).ok())
            .and_then(|a| a.binary)
            .map(|l| l.length);
        Frame {
            answer: p.method.is_none(),
            ok: p.error.is_none(),
            binary,
        }
    }
}

/// What the session's Ctrl+C does. The first cancels the running
/// request if it is long (another finishes), and the session ends once
/// that request has its answer. With nothing running, or the second
/// time, the process exits at once.
#[derive(Default)]
pub struct Stop {
    fired: AtomicU8,
    running: Mutex<Option<Running>>,
    /// How many requests have had their answers.
    ended: Arc<AtomicU64>,
}

/// How long a Ctrl+C waits before it asks the daemon again to cancel a
/// request that hadn't reached it.
const ASK_AGAIN: Duration = Duration::from_millis(50);

/// The request being answered, as a Ctrl+C cancels it.
pub enum Running {
    /// A long request through the daemon: the `request.cancel` of its
    /// token as the session's agent, sent on a connection of its own, as
    /// the CLI's. It says whether the daemon had the request: one still
    /// on its way there isn't cancelled (#2591).
    Daemon(Box<dyn FnMut() -> bool + Send>),
    /// A long request in this process: its job's flag.
    Local(Arc<AtomicBool>),
    /// Any other request: it finishes.
    Plain,
}

/// What a Ctrl+C leaves to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Fired {
    /// Exit now.
    Exit,
    /// End the session once the running request has its answer.
    AfterAnswer,
}

impl Stop {
    /// A request starts being answered. After a Ctrl+C (the daemon never
    /// got the request, so it is answered in this process), one that can
    /// be cancelled starts cancelled.
    pub fn begin(&self, r: Running) {
        let mut running = lock(&self.running);
        if let Running::Local(flag) = &r
            && self.stopping()
        {
            flag.store(true, Ordering::SeqCst);
        }
        *running = Some(r);
    }

    /// The request has its answer.
    pub fn end(&self) {
        let mut running = lock(&self.running);
        running.take();
        self.ended.fetch_add(1, Ordering::SeqCst);
    }

    /// Whether a Ctrl+C came: the session ends after the answer it is
    /// writing.
    pub fn stopping(&self) -> bool {
        self.fired.load(Ordering::SeqCst) > 0
    }

    /// A Ctrl+C.
    pub fn fire(&self) -> Fired {
        let mut held = lock(&self.running);
        if self.fired.fetch_add(1, Ordering::SeqCst) > 0 {
            return Fired::Exit;
        }
        let Some(running) = held.take() else {
            return Fired::Exit;
        };
        match running {
            // Asked until the daemon has the request, or it has its
            // answer. On a thread of its own, so that a second Ctrl+C is
            // heard meanwhile.
            Running::Daemon(mut cancel) => {
                let (ended, before) = (Arc::clone(&self.ended), self.ended.load(Ordering::SeqCst));
                std::thread::spawn(move || {
                    while !cancel() && ended.load(Ordering::SeqCst) == before {
                        std::thread::sleep(ASK_AGAIN);
                    }
                });
            }
            Running::Local(flag) => flag.store(true, Ordering::SeqCst),
            Running::Plain => {}
        }
        Fired::AfterAnswer
    }
}

/// What a session needs to know.
pub struct Options {
    /// The project's root.
    pub root: PathBuf,
    /// The script's folder, which relative paths mean.
    pub here: PathBuf,
    /// The agent to act as (`--as`, the product's participant variable);
    /// `agent` when `None`.
    pub name: Option<String>,
    /// Answer in this process (`--no-daemon`, the product's variable).
    pub no_daemon: bool,
}

/// How a session ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// Stdin ended, and every request has its answer.
    Eof,
    /// A Ctrl+C, after the running request's answer.
    Interrupted,
}

/// What answers the session's requests.
// One per session, on the stack of `serve`: a `Session`'s size is no cost.
#[allow(clippy::large_enum_variant)]
enum Via<S: Script> {
    /// The project's daemon. `None` once it closed the connection, until
    /// the next request opens another.
    Daemon(Option<Link>),
    /// A session in this process.
    Local(Option<S::Session>),
}

/// A request's fate through the daemon.
enum Sent {
    /// Its answer is out, a result or not.
    Answered(bool),
    /// It never reached a daemon: the line, and why.
    Undelivered(Line, Error),
}

/// The session's connection to the daemon: what it writes requests to,
/// and the answers its reader thread has copied to stdout.
struct Link {
    writer: SendHalf,
    answers: mpsc::Receiver<Event>,
}

/// What the reader thread tells the loop.
enum Event {
    /// An answer is out, a result or not.
    Answered(bool),
    /// The daemon closed the connection (stopped, idle, replaced).
    Closed,
}

impl Link {
    /// Connects (starting the daemon if none runs), says hello as `name`,
    /// and starts the thread that copies what the daemon sends to `out`.
    /// `Err`: no daemon to be had, and nothing was sent. `Ok(Err(..))`:
    /// the hello was refused.
    fn open<S: Script, W: Write + Send + 'static>(
        root: &Path,
        name: Option<&str>,
        out: &Out<W>,
    ) -> Result<Result<Link>> {
        let conn = match crate::client::hello_connection::<S>(root, name)? {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let (reader, writer) = conn.into_halves();
        let (tx, answers) = mpsc::channel();
        let out = Arc::clone(out);
        std::thread::spawn(move || copy(reader, &out, &tx));
        Ok(Ok(Link { writer, answers }))
    }

    /// Whether the daemon closed the connection since the last answer.
    fn closed(&self) -> bool {
        !matches!(self.answers.try_recv(), Err(mpsc::TryRecvError::Empty))
    }

    /// Sends `line` and waits until its answer is out. `Err`: it was
    /// never sent. `Ok(None)`: the connection closed before its answer,
    /// and it may have been applied.
    fn ask(&mut self, line: &Line) -> std::io::Result<Option<bool>> {
        self.writer.write_all(line.text().as_bytes())?;
        self.writer.flush()?;
        Ok(match self.answers.recv() {
            Ok(Event::Answered(ok)) => Some(ok),
            Ok(Event::Closed) | Err(_) => None,
        })
    }
}

/// Copies what the daemon sends to `out`, each line with the bytes it
/// announces, until it closes, and tells the loop of each answer. If
/// stdout is gone, nothing more can be said, so the process exits.
fn copy<W: Write>(mut reader: BufReader<RecvHalf>, out: &Out<W>, tx: &mpsc::Sender<Event>) {
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let frame = Frame::of(line.trim_end());
        let mut bytes = vec![0; frame.binary.unwrap_or(0)];
        if std::io::Read::read_exact(&mut reader, &mut bytes).is_err() {
            break;
        }
        if put(&mut *lock(out), line.as_bytes(), &bytes).is_err() {
            std::process::exit(i32::from(Code::Io.exit_code()));
        }
        if frame.answer && tx.send(Event::Answered(frame.ok)).is_err() {
            return;
        }
    }
    let _ = tx.send(Event::Closed);
}

/// A line as the daemon wrote it (its break included), then its bytes.
fn put(w: &mut impl Write, line: &[u8], bytes: &[u8]) -> std::io::Result<()> {
    w.write_all(line)?;
    w.write_all(bytes)?;
    w.flush()
}

/// Answers each request line of `input` in order, writing each answer to
/// `out`, until `input` ends or a Ctrl+C (`stop`) has had its answer.
/// `Err`: stdin or stdout failed, or the daemon refused the session's
/// hello.
pub fn serve<S: Script, R: BufRead, W: Write + Send + 'static>(
    mut input: R,
    out: &Out<W>,
    opts: &Options,
    stop: &Stop,
) -> Result<Ended> {
    let mut me = opts.name.clone();
    let mut via: Via<S> = match opts.no_daemon {
        true => Via::Local(None),
        false => match Link::open::<S, W>(&opts.root, me.as_deref(), out) {
            Ok(Ok(link)) => Via::Daemon(Some(link)),
            // A refused hello is the script's to fix (its --as).
            Ok(Err(e)) => return Err(e),
            // The first request asks again, or is answered here.
            Err(e) if starting(&e) => Via::Daemon(None),
            Err(e) => {
                warn::<S>(&format!("{}; running in process", e.message));
                Via::Local(None)
            }
        },
    };
    let mut text = String::new();
    let ended = loop {
        text.clear();
        if input
            .read_line(&mut text)
            .map_err(|e| Error::io(Path::new("<stdin>"), &e))?
            == 0
        {
            break Ended::Eof;
        }
        if text.trim().is_empty() {
            continue;
        }
        let line = match Line::read::<S>(text.trim_end(), &opts.here) {
            Ok(l) => l,
            Err((id, e)) => {
                stdout(write_answer(out, &id, Err(e)))?;
                continue;
            }
        };
        let hello = line.hello_name();
        let sent = match &mut via {
            Via::Local(slot) => Sent::Answered(stdout(answer_local::<S, W>(
                slot,
                opts,
                me.as_deref(),
                line,
                out,
                stop,
            ))?),
            Via::Daemon(link) => answer_daemon::<S, W>(link, opts, me.as_deref(), line, out, stop)?,
        };
        let ok = match sent {
            Sent::Answered(ok) => ok,
            // The daemon is still starting: this request is answered here,
            // and the next one asks for it again.
            Sent::Undelivered(line, e) if starting(&e) => {
                warn::<S>(&crate::client::ran_here(&e));
                let here = &mut None;
                stdout(answer_local::<S, W>(
                    here,
                    opts,
                    me.as_deref(),
                    line,
                    out,
                    stop,
                ))?
            }
            // Never delivered: this request, and the rest of the run, in
            // this process (decision 3).
            Sent::Undelivered(line, e) => {
                warn::<S>(&format!("{}; running in process", e.message));
                let mut slot = None;
                let ok = stdout(answer_local::<S, W>(
                    &mut slot,
                    opts,
                    me.as_deref(),
                    line,
                    out,
                    stop,
                ))?;
                via = Via::Local(slot);
                ok
            }
        };
        // A hello the daemon took renames the session's agent: its
        // cancels and reconnections say the new name.
        if ok && let Some(name) = hello {
            me = name;
        }
        if stop.stopping() {
            break Ended::Interrupted;
        }
    };
    if let Via::Local(slot) = &via {
        S::finish(slot);
    }
    Ok(ended)
}

/// Answers `line` with the session in `slot` (opened at the first
/// request), as a daemon would: its progress, when it asks, as
/// `progress` lines before its answer. `Ok(ok)`: written, and whether a
/// result.
fn answer_local<S: Script, W: Write + Send + 'static>(
    slot: &mut Option<S::Session>,
    opts: &Options,
    me: Option<&str>,
    mut line: Line,
    out: &Out<W>,
    stop: &Stop,
) -> std::io::Result<bool> {
    let token = line.token::<S>();
    let mut params = line.params.take();
    let ask = match line.long::<S>() {
        true => Ask::take(&mut params),
        false => Ok(Ask::default()),
    };
    let ask = match ask {
        Ok(a) => a,
        Err(e) => return write_answer(out, &line.id, Err(e)),
    };
    let job = match token {
        None => {
            stop.begin(Running::Plain);
            Job::default()
        }
        Some(token) => {
            let flag = cancel::local_flag();
            stop.begin(Running::Local(Arc::clone(&flag)));
            let job = Job::new(&token, me.unwrap_or("agent"), &line.method, flag);
            match ask.progress {
                false => job,
                true => {
                    let out = Arc::clone(out);
                    job.with_line(Box::new(move |p| {
                        let mut w = lock(&out);
                        let _ = writeln!(w, "{}", crate::notify::line("progress", p));
                        let _ = w.flush();
                    }))
                }
            }
        }
    };
    let writes = S::parse(&line.method, params.clone()).is_ok_and(|r| <S as Serve>::writes(&r));
    let held = match writes {
        true => crate::lock::take::<S>(&opts.root, &line.method, &job).map(Some),
        false => Ok(None),
    };
    let answer = held.and_then(|_held| S::local(slot, me, &opts.root, &line.method, params, &job));
    // Its last progress line, as a daemon sends it.
    job.finish();
    stop.end();
    write_answer(out, &line.id, answer)
}

/// Answers `line` through the daemon. If the daemon closed the
/// connection (an idle daemon exits; `daemon stop`), a new one is opened
/// first. A daemon that can't be had, or a line that can't be sent, is
/// `Undelivered`.
fn answer_daemon<S: Script, W: Write + Send + 'static>(
    link: &mut Option<Link>,
    opts: &Options,
    me: Option<&str>,
    mut line: Line,
    out: &Out<W>,
    stop: &Stop,
) -> Result<Sent> {
    if link.as_ref().is_none_or(Link::closed) {
        *link = None;
        match Link::open::<S, W>(&opts.root, me, out) {
            Ok(Ok(l)) => *link = Some(l),
            Ok(Err(e)) => {
                return Ok(Sent::Answered(stdout(write_answer(out, &line.id, Err(e)))?));
            }
            Err(e) => return Ok(Sent::Undelivered(line, e)),
        }
    }
    let l = link.as_mut().expect("opened above");
    stop.begin(match line.token::<S>() {
        Some(token) => {
            let (root, name) = (opts.root.clone(), me.map(str::to_owned));
            Running::Daemon(Box::new(move || {
                // Nothing to cancel if it finished meanwhile; the answer says.
                crate::client::cancel::<S>(&root, name.as_deref(), &token)
                    .is_ok_and(|v| v["cancelled"] == true)
            }))
        }
        None => Running::Plain,
    });
    let asked = l.ask(&line);
    stop.end();
    match asked {
        Ok(Some(ok)) => Ok(Sent::Answered(ok)),
        Ok(None) => {
            *link = None;
            let e = Error::new(
                Code::Daemon,
                "the daemon stopped answering; the request may have been applied",
            );
            Ok(Sent::Answered(stdout(write_answer(out, &line.id, Err(e)))?))
        }
        Err(e) => {
            *link = None;
            let why = format!("the daemon couldn't be sent the request ({e})");
            Ok(Sent::Undelivered(line, Error::new(Code::Daemon, why)))
        }
    }
}

/// An answer's write, as the session's error: stdout is gone.
fn stdout(r: std::io::Result<bool>) -> Result<bool> {
    r.map_err(|e| Error::io(Path::new("<stdout>"), &e))
}

/// Whether `e` is the client giving up on a daemon that is still alive.
fn starting(e: &Error) -> bool {
    e.details.get("starting") == Some(&json!(true))
}

fn warn<S: Script>(message: &str) {
    eprintln!("{}: warning: {message}", S::NAME);
}

/// A product's `session --stdio`: serves stdin and stdout until stdin ends
/// (exit 0) or a Ctrl+C (130, a shell's for an interrupt). A session that
/// can't start (no project, a refused hello) or whose stdin or stdout
/// fails writes one refusal with a null id and exits with its code, as
/// the CLI would.
pub fn main<S: Script>(
    here: PathBuf,
    name: Option<String>,
    no_daemon: bool,
) -> std::process::ExitCode {
    crate::client::say_waits();
    let out: Out<std::io::Stdout> = Arc::new(Mutex::new(std::io::stdout()));
    let failed = |e: Error| {
        let code = e.code.exit_code();
        let _ = write_answer(&out, &Value::Null, Err(e));
        std::process::ExitCode::from(code)
    };
    let root = match S::find_root(&here) {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    let stop = Arc::new(Stop::default());
    let fired = Arc::clone(&stop);
    // Once per process: this process runs only the session.
    let _ = ctrlc::set_handler(move || {
        if fired.fire() == Fired::Exit {
            std::process::exit(cancel::INTERRUPTED);
        }
    });
    let opts = Options {
        root,
        here,
        name,
        no_daemon,
    };
    match serve::<S, _, _>(std::io::stdin().lock(), &out, &opts, &stop) {
        Ok(Ended::Eof) => std::process::ExitCode::SUCCESS,
        Ok(Ended::Interrupted) => {
            std::process::ExitCode::from(u8::try_from(cancel::INTERRUPTED).unwrap_or(1))
        }
        Err(e) => failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Test;

    impl Script for Test {
        fn absolute(method: &str, params: &mut Value, here: &Path) {
            if method == "echo"
                && let Some(p) = params
                    .get("path")
                    .and_then(|v| v.as_str().map(str::to_owned))
            {
                params["path"] = json!(here.join(p).to_string_lossy());
            }
        }

        fn find_root(here: &Path) -> Result<PathBuf> {
            Ok(here.to_path_buf())
        }

        fn local(
            _: &mut Option<Vec<String>>,
            _: Option<&str>,
            _: &Path,
            method: &str,
            params: Option<Value>,
            _: &Job,
        ) -> Result<Answer> {
            match method {
                "echo" | "long" => Ok(Answer::json(params.unwrap_or(Value::Null))),
                m => Err(Error::new(Code::Usage, format!("unknown method {m}"))),
            }
        }
    }

    fn script(lines: &str) -> (Ended, Vec<Value>) {
        let out: Out<Vec<u8>> = Arc::new(Mutex::new(Vec::new()));
        let opts = Options {
            root: "/p".into(),
            here: "/p/sub".into(),
            name: None,
            no_daemon: true,
        };
        let ended = serve::<Test, _, _>(lines.as_bytes(), &out, &opts, &Stop::default()).unwrap();
        let text = String::from_utf8(lock(&out).clone()).unwrap();
        (
            ended,
            text.lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect(),
        )
    }

    #[test]
    fn a_script_runs_in_process_answer_by_answer_with_its_paths_absolute() {
        let (ended, answers) = script(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"echo","params":{"path":"a.json"}}"#,
            "\n",
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"nope"}"#,
            "\n",
            "not json\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"long","params":{"progress":true}}"#,
            "\n",
        ));
        assert_eq!(ended, Ended::Eof);
        assert_eq!(answers.len(), 4, "a blank line is skipped: {answers:?}");
        assert_eq!(answers[0]["id"], 1);
        assert_eq!(
            answers[0]["result"]["path"],
            json!(Path::new("/p/sub").join("a.json").to_string_lossy())
        );
        assert_eq!(answers[1]["error"]["data"]["code"], "usage");
        assert_eq!(answers[2]["id"], Value::Null);
        // A long request's ask is taken; its token is the session's.
        assert_eq!(answers[3]["id"], 3);
        let t = answers[3]["result"]["token"].as_str().unwrap_or_default();
        assert!(
            answers[3]["result"].get("progress").is_none(),
            "{}",
            answers[3]
        );
        assert!(t.is_empty() || t.starts_with("stdio-"), "{t}");
    }

    #[test]
    fn long_requests_get_a_token_and_keep_their_own() {
        let here = Path::new("/");
        let mut l =
            Line::read::<Test>(r#"{"jsonrpc":"2.0","id":1,"method":"long"}"#, here).unwrap();
        let t = l.token::<Test>().unwrap();
        assert!(t.starts_with("stdio-"), "{t}");
        assert_eq!(l.params.as_ref().unwrap()["token"], json!(t));
        let mut again =
            Line::read::<Test>(r#"{"jsonrpc":"2.0","id":2,"method":"write"}"#, here).unwrap();
        assert_ne!(again.token::<Test>(), Some(t));
        let mut mine = Line::read::<Test>(
            r#"{"jsonrpc":"2.0","id":3,"method":"long","params":{"token":"mine"}}"#,
            here,
        )
        .unwrap();
        assert_eq!(mine.token::<Test>().as_deref(), Some("mine"));
        let mut short =
            Line::read::<Test>(r#"{"jsonrpc":"2.0","id":4,"method":"echo"}"#, here).unwrap();
        assert_eq!(short.token::<Test>(), None);
        assert_eq!(short.params, None);
    }

    #[test]
    fn frames_say_answer_error_or_notification_and_their_bytes() {
        let ok = Frame {
            answer: true,
            ok: true,
            binary: None,
        };
        assert_eq!(
            Frame::of(r#"{"jsonrpc":"2.0","id":1,"result":{"parts":[]}}"#),
            ok
        );
        assert_eq!(Frame::of(r#"{"jsonrpc":"2.0","id":1,"result":null}"#), ok);
        assert_eq!(Frame::of(r#"{"jsonrpc":"2.0","id":1,"result":[1,2]}"#), ok);
        let png =
            r#"{"jsonrpc":"2.0","id":1,"result":{"binary":{"encoding":"image/png","length":12}}}"#;
        assert_eq!(Frame::of(png).binary, Some(12));
        let refused = r#"{"error":{"code":-32000,"data":{"code":"usage","message":"m"},"message":"m"},"id":null,"jsonrpc":"2.0"}"#;
        assert_eq!(
            Frame::of(refused),
            Frame {
                answer: true,
                ok: false,
                binary: None
            }
        );
        let note = r#"{"jsonrpc":"2.0","method":"progress","params":{"done":1}}"#;
        assert!(!Frame::of(note).answer);
    }

    #[test]
    fn answers_are_written_as_the_daemon_writes_them() {
        let out: Out<Vec<u8>> = Arc::new(Mutex::new(Vec::new()));
        let png = Answer::bytes(json!({}), "image/png", vec![0, 10, 255]);
        assert!(write_answer(&out, &json!(1), Ok(Answer::json(json!({"a": 1})))).unwrap());
        assert!(write_answer(&out, &json!(2), Ok(png)).unwrap());
        assert!(!write_answer(&out, &json!(3), Err(Error::new(Code::Usage, "no"))).unwrap());
        let mut want: Vec<u8> = Vec::new();
        want.extend(rpc_response(json!(1), &Ok(json!({"a": 1}))).as_bytes());
        want.push(b'\n');
        let announced = json!({"binary": {"encoding": "image/png", "length": 3}});
        want.extend(rpc_response(json!(2), &Ok(announced)).as_bytes());
        want.push(b'\n');
        want.extend([0, 10, 255]);
        want.extend(rpc_response(json!(3), &Err(Error::new(Code::Usage, "no"))).as_bytes());
        want.push(b'\n');
        assert_eq!(*lock(&out), want);
    }

    #[test]
    fn ctrl_c_exits_when_idle_and_the_second_time() {
        let s = Stop::default();
        assert_eq!(s.fire(), Fired::Exit);
        let s = Stop::default();
        s.begin(Running::Plain);
        assert_eq!(s.fire(), Fired::AfterAnswer);
        assert!(s.stopping());
        assert_eq!(s.fire(), Fired::Exit);
    }

    #[test]
    fn ctrl_c_sets_a_local_requests_flag() {
        let s = Stop::default();
        let flag = cancel::local_flag();
        s.begin(Running::Local(Arc::clone(&flag)));
        assert_eq!(s.fire(), Fired::AfterAnswer);
        assert!(flag.load(Ordering::SeqCst));
    }

    /// #2591: a request the daemon hasn't got yet is asked about again,
    /// until the daemon has it.
    #[test]
    fn ctrl_c_asks_the_daemon_until_it_has_the_request() {
        let s = Stop::default();
        let (asks, asked) = mpsc::channel();
        let mut n = 0;
        s.begin(Running::Daemon(Box::new(move || {
            n += 1;
            asks.send(n).unwrap();
            n == 3
        })));
        assert_eq!(s.fire(), Fired::AfterAnswer);
        // The channel closes as the asking ends.
        assert_eq!(asked.iter().collect::<Vec<i32>>(), [1, 2, 3]);
    }

    /// One the daemon never had is asked about no more once it has its
    /// answer.
    #[test]
    fn ctrl_c_stops_asking_once_the_request_has_its_answer() {
        let s = Stop::default();
        let (asks, asked) = mpsc::channel();
        s.begin(Running::Daemon(Box::new(move || {
            asks.send(()).unwrap();
            false
        })));
        assert_eq!(s.fire(), Fired::AfterAnswer);
        for _ in 0..2 {
            asked.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        s.end();
        assert!(s.stopping());
        // The channel closes as the asking ends.
        let ended = (0..100).any(|_| {
            asked.recv_timeout(Duration::from_secs(60)) == Err(mpsc::RecvTimeoutError::Disconnected)
        });
        assert!(ended);
    }

    /// One that never reached a daemon and is answered here instead starts
    /// cancelled.
    #[test]
    fn a_request_answered_here_after_ctrl_c_starts_cancelled() {
        let s = Stop::default();
        s.begin(Running::Daemon(Box::new(|| true)));
        assert_eq!(s.fire(), Fired::AfterAnswer);
        s.end();
        let flag = cancel::local_flag();
        s.begin(Running::Local(Arc::clone(&flag)));
        assert!(flag.load(Ordering::SeqCst));
    }

    #[test]
    fn ctrl_c_after_an_answer_finds_nothing_running() {
        let s = Stop::default();
        s.begin(Running::Plain);
        s.end();
        assert!(!s.stopping());
        assert_eq!(s.fire(), Fired::Exit);
    }
}
