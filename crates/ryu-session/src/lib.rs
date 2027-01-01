//! What every ryu product's session daemon shares. A product (ryucad,
//! ryueda) is a marker type implementing [`Product`]; the modules here are
//! generic over it, and the product names their types for itself
//! (`ryucad::endpoint::Endpoint` is `Endpoint<ryucad::Cad>`), so its own
//! callers never see the parameter.
//!
//! Nothing here reads a product's files or knows its requests: those stay
//! the product's, behind the trait.

pub mod activity;
pub mod browse;
pub mod chords;
pub mod client;
pub mod colours;
pub mod daemon;
pub mod endpoint;
pub mod fresh;
pub mod interrupt;
pub mod job;
pub mod live;
pub mod lock;
pub mod notify;
pub mod prefs;
pub mod publish;
pub mod rerun;
pub mod rpc;
pub mod stdio;
pub mod stopped;
pub mod timings;

use serde::Serialize;
use serde_json::{Map, Value};

/// A product built on these sessions: its name, the variables that move
/// its folders, and what its live sessions hold.
pub trait Product: Sized + Send + Sync + 'static {
    /// The product's name: its binary, and the folder and socket names its
    /// daemons use (`ryucad`). Two products never share a daemon.
    const NAME: &'static str;
    /// The variable that overrides the runtime folder (tests keep their
    /// daemons apart with it): `RYUCAD_RUNTIME_DIR`.
    const RUNTIME_DIR_VAR: &'static str;
    /// What participants select, highlight and work on: an entity
    /// reference, written as a string.
    type Target: Clone + PartialEq + Serialize + std::fmt::Debug + Send + Sync;
    /// What else a participant's window shows (ryucad's camera, compare,
    /// focus and hidden set), from its `Default`.
    type View: Default + Clone + std::fmt::Debug + Send + Sync;
    /// What subscribers were last told about the project, from its
    /// `Default`.
    type Seen: Default + std::fmt::Debug + Send + Sync;
    /// What a subscription can ask for.
    type Topic: notify::Topics + std::fmt::Debug;
    /// The folders (relative, ending in `/`) whose files the activity log
    /// counts against its bulky budget, not the project's: ryucad's
    /// `imports/`, STEP files of a hundred megabytes.
    const BULKY: &'static [&'static str] = &[];
    /// Adds a participant's view to its JSON, beside `id`, `kind`, `name`,
    /// `status`, `selection` and `highlights`.
    fn view_json(view: &Self::View, into: &mut Map<String, Value>);

    /// Participant `gone` left the session: a view that names it lets it
    /// go (ryucad's `following`, #812). Nothing by default.
    fn left(_view: &mut Self::View, _gone: &str) {}
}

/// Work [`Serve::prepare`] found: run without the daemon's lock, it gives
/// back what goes into the session under it.
pub type Prepared<S> = Box<dyn FnOnce() -> Box<dyn FnOnce(&mut S) + Send> + Send>;

/// The session, reached under the daemon's lock for one short look: what
/// [`Serve::aside`]'s work is given. The lock is let go between looks, so
/// other requests are answered in between, and may have changed the
/// session, or dropped it (`None`), since the last one. With `true` the
/// session is brought up to date with the files first
/// ([`Serve::settle`]). A panic in a look drops the session, as one in
/// [`Serve::handle`] does, and goes on.
pub type Reach<'a, S> = dyn Fn(bool, &mut dyn FnMut(&mut Option<S>)) + 'a;

/// Work [`Serve::aside`] found: run without the daemon's lock, taking it
/// only through what it is given, it gives back what goes into the session
/// under it.
pub type Aside<S> = Box<dyn FnOnce(&Reach<S>) -> Box<dyn FnOnce(&mut S) + Send> + Send>;

/// A product whose daemon these modules run: its requests, its session
/// and how it answers them.
pub trait Serve: Product + prefs::Schema {
    /// The project's manifest (`ryucad.json`): a daemon whose project has
    /// lost it stops.
    const MANIFEST: &'static str;
    /// Seconds of idle time for daemons the CLI starts (tests shorten it):
    /// `RYUCAD_IDLE_TIMEOUT`.
    const IDLE_VAR: &'static str;
    /// What a daemon keeps of the project between requests, opened on its
    /// first.
    type Session: Send;
    /// Every request the daemon answers.
    type Request: client::Call + Send;
    /// What `version` reports: a CLI and a daemon talk only when it says
    /// they are the same build. Its JSON holds a key named after the
    /// product (ryucad's `ryucad`), which is how a client tells another
    /// product's daemon, which it never replaces.
    type Version: Clone + PartialEq + std::fmt::Debug + Serialize + serde::de::DeserializeOwned;

    /// The methods that may take long: each takes `progress` and `token`
    /// in its params (taken out before [`Serve::parse`] reads them), gets
    /// a [`job::Job`] and may be cancelled with `request.cancel`.
    const LONG: &'static [&'static str] = &[];

    /// This binary's version.
    fn version() -> Self::Version;
    /// Whether `other` (a `version` object as JSON) is `me`'s build. A
    /// version of another product never is.
    fn same_build(me: &Self::Version, other: &Value) -> bool;
    /// Reads a request from its JSON-RPC method and params.
    fn parse(method: &str, params: Option<Value>) -> ryu_doc::error::Result<Self::Request>;
    /// What the loop does with `req` before handing it on.
    fn control(req: &Self::Request) -> daemon::Control;
    /// Answers a request, opening the session in `session` if it isn't
    /// yet. A panic inside is the product's to catch. `job` is the
    /// request's progress and cancel: no job (`Job::default()`) unless
    /// its method is [`Serve::LONG`].
    fn handle(
        session: &mut Option<Self::Session>,
        live: &mut live::Live<Self>,
        me: Option<&str>,
        root: &std::path::Path,
        req: Self::Request,
        job: &job::Job,
    ) -> ryu_doc::error::Result<rpc::Answer>;
    /// Whether `req` writes the project's files: it is answered holding the
    /// project's write lock ([`lock`]). Every one, unless the product knows
    /// better.
    fn writes(req: &Self::Request) -> bool {
        let _ = req;
        true
    }
    /// Slow work `req` can do without the lock every other request waits
    /// on, found under it (ryucad's display meshes the cache doesn't hold
    /// yet). The loop runs it with the lock released, hands what it made
    /// back to the session under the lock, then calls `handle`, which finds
    /// it done. `None` (the default) answers the request under the lock
    /// alone. `live` and `me` (the connection's participant) let a product
    /// prepare nothing for a request `handle` will refuse (ryucad's modes).
    fn prepare(
        session: &mut Option<Self::Session>,
        live: &live::Live<Self>,
        me: Option<&str>,
        req: &Self::Request,
        job: &job::Job,
    ) -> Option<Prepared<Self::Session>> {
        let _ = (session, live, me, req, job);
        None
    }
    /// As [`Serve::prepare`], for a long request that reads the session now
    /// and then as it goes (ryucad's `doctor`, #2824): its work takes the
    /// lock for each look and lets it go between them. It must see for
    /// itself that what it saw in several looks was one state of the
    /// project. Asked first; `None` (the default) for every other request.
    fn aside(
        session: &mut Option<Self::Session>,
        req: &Self::Request,
        job: &job::Job,
    ) -> Option<Aside<Self::Session>> {
        let _ = (session, req, job);
        None
    }
    /// What `daemon status` adds about the session, once it is open
    /// (ryucad's file watch and memory budget): `Null` for nothing.
    fn status(session: &Self::Session) -> Value {
        let _ = session;
        Value::Null
    }
    /// Brings the session and what subscribers know up to date with the
    /// files: before a subscription, and while anyone watches.
    fn settle(
        session: &mut Option<Self::Session>,
        live: &mut live::Live<Self>,
        root: &std::path::Path,
    );
    /// How often a watched daemon checks the files, in milliseconds.
    fn poll_ms() -> u64;
    /// `(quiet, max)` in milliseconds: a watched daemon publishes what
    /// requests changed once no request has started or finished for
    /// `quiet`, or `max` after the first unpublished change
    /// ([`publish::Coalesce`], #849).
    fn publish_ms() -> (u64, u64) {
        (publish::QUIET_MS, publish::MAX_MS)
    }
    /// A new app window said hello: ryucad puts the project first among
    /// the recent ones.
    fn window_opened(root: &std::path::Path);
}

/// A product for this crate's tests.
#[cfg(test)]
pub(crate) mod testing {
    use serde::{Deserialize, Serialize};
    use serde_json::{Map, Value, json};

    const INTERNAL: ryu_doc::error::Code = ryu_doc::error::Code::Internal;

    pub struct Test;

    /// Where [`Test`]'s `slow` request is: 0 not started, 1 waiting
    /// without the lock, 2 let go.
    pub static GATE: (std::sync::Mutex<u8>, std::sync::Condvar) =
        (std::sync::Mutex::new(0), std::sync::Condvar::new());

    /// Where its `looks` request is, between its two looks: as [`GATE`].
    pub static LOOKS: (std::sync::Mutex<u8>, std::sync::Condvar) =
        (std::sync::Mutex::new(0), std::sync::Condvar::new());

    /// A product's topics, as ryucad's were when these tests were written.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Topic {
        Model,
        Project,
        Participants,
        Activity,
        Merge,
        Pdm,
        Progress,
    }

    impl crate::notify::Topics for Topic {
        const ALL: &'static [Topic] = &[
            Topic::Model,
            Topic::Project,
            Topic::Participants,
            Topic::Activity,
            Topic::Merge,
            Topic::Pdm,
            Topic::Progress,
        ];
        const PARTICIPANTS: Topic = Topic::Participants;
        const ACTIVITY: Topic = Topic::Activity;
        const PROGRESS: Option<Topic> = Some(Topic::Progress);
    }

    impl crate::Product for Test {
        const NAME: &'static str = "ryutest";
        const RUNTIME_DIR_VAR: &'static str = "RYUTEST_RUNTIME_DIR";
        type Target = String;
        type View = Option<String>;
        type Seen = ();
        type Topic = Topic;

        fn view_json(view: &Option<String>, into: &mut Map<String, Value>) {
            into.insert("camera".into(), json!(view));
        }

        fn left(view: &mut Option<String>, gone: &str) {
            if view.as_deref() == Some(gone) {
                *view = None;
            }
        }
    }

    impl crate::prefs::Schema for Test {
        const CONFIG_DIR_VAR: &'static str = "RYUTEST_CONFIG_DIR";

        fn accepts(name: &str, value: &Value) -> bool {
            name == "display.quality" && value.is_string()
        }

        fn default_of(name: &str) -> Option<Value> {
            (name == "display.quality").then(|| json!("normal"))
        }
    }

    /// A request of the test product: any method and params.
    pub struct Request(pub String, pub Value);

    impl crate::client::Call for Request {
        fn method(&self) -> String {
            self.0.clone()
        }

        fn params(&self) -> Value {
            self.1.clone()
        }
    }

    impl crate::Serve for Test {
        const MANIFEST: &'static str = "ryutest.json";
        const IDLE_VAR: &'static str = "RYUTEST_IDLE_TIMEOUT";
        type Session = Vec<String>;
        type Request = Request;
        type Version = Value;
        const LONG: &'static [&'static str] = &["long", "write"];

        fn version() -> Value {
            json!({"ryutest": "0.0.0", "protocol": 1})
        }

        fn same_build(me: &Value, other: &Value) -> bool {
            me == other
        }

        fn parse(method: &str, params: Option<Value>) -> ryu_doc::error::Result<Request> {
            Ok(Request(method.to_owned(), params.unwrap_or(Value::Null)))
        }

        fn control(req: &Request) -> crate::daemon::Control {
            use crate::daemon::Control;
            match req.0.as_str() {
                "daemon.status" => Control::Status {
                    timings: req.1["timings"] == true,
                },
                "daemon.shutdown" => Control::Shutdown,
                "subscribe" => Control::Subscribe(Vec::new()),
                "session.hello" => Control::Hello { window: false },
                "request.cancel" => Control::Cancel {
                    token: req.1["token"].as_str().unwrap_or_default().to_owned(),
                    name: req.1["as"].as_str().map(str::to_owned),
                },
                _ => Control::Request,
            }
        }

        fn writes(req: &Request) -> bool {
            matches!(req.0.as_str(), "write" | "mark")
        }

        /// `long` steps through 2,000 units 5 ms apart, stopping when
        /// cancelled; `write` writes after its first unit, so a cancel
        /// after that is ignored.
        fn handle(
            session: &mut Option<Vec<String>>,
            live: &mut crate::live::Live<Test>,
            _: Option<&str>,
            _: &std::path::Path,
            req: Request,
            job: &crate::job::Job,
        ) -> ryu_doc::error::Result<crate::rpc::Answer> {
            // A request with `order` notes it in the session as it is
            // answered: the order requests held the lock in (#849).
            if let Some(n) = req.1.get("order").and_then(Value::as_u64) {
                session.get_or_insert_with(Vec::new).push(n.to_string());
            }
            // Panics as it is answered, or refuses with a detail its code
            // doesn't declare, as a value or as text, which panics as the
            // answer is written in a debug build (#1958).
            match req.0.as_str() {
                "panic" => panic!("lost the thread"),
                "undeclared" => {
                    let e = ryu_doc::error::Error::new(INTERNAL, "refused");
                    return Err(e.with("no_such_detail", 1));
                }
                "undeclared_raw" => {
                    return Ok(crate::rpc::Answer {
                        raw: Some(crate::rpc::Raw::Error {
                            code: INTERNAL,
                            message: "refused".into(),
                            details: r#"{"no_such_detail":1}"#.into(),
                        }),
                        ..crate::rpc::Answer::json(Value::Null)
                    });
                }
                _ => {}
            }
            // Marks a change for the watcher to publish (#849).
            if req.0 == "mark" {
                live.coalesce.mark(std::time::Instant::now());
                return Ok(crate::rpc::Answer::json(json!({"method": "mark"})));
            }
            if req.0 == "long" || req.0 == "write" {
                let stage = job.begin(crate::job::Phase::Rebuild, "units", 2000);
                for n in 0..2000 {
                    // Writing is marked before its first progress line, which a
                    // test answers with a cancel: marked after it, a cancel could
                    // land between and find nothing writing yet.
                    if n == 0 && req.0 == "write" {
                        job.writing();
                    }
                    stage.step(|| format!("u{n}"))?;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    if req.0 == "write" && job.ignored() {
                        break;
                    }
                }
                return Ok(crate::rpc::Answer::json(json!({"method": req.0})));
            }
            let id = live.hello(crate::live::Kind::Agent, None, None)?;
            Ok(crate::rpc::Answer::json(
                json!({"method": req.0, "participant": id}),
            ))
        }

        /// `looks` notes itself in the session, waits at [`LOOKS`] without
        /// the lock until let go, and notes itself again; `looks badly`
        /// panics while it looks.
        fn aside(
            _: &mut Option<Vec<String>>,
            req: &Request,
            _: &crate::job::Job,
        ) -> Option<crate::Aside<Vec<String>>> {
            let badly = match req.0.as_str() {
                "looks" => false,
                "looks badly" => true,
                _ => return None,
            };
            Some(Box::new(move |reach| {
                let note = |what: &str| {
                    reach(false, &mut |s| {
                        assert!(!badly, "looks badly");
                        s.as_mut().unwrap().push(what.into());
                    });
                };
                note("first");
                if !badly {
                    let (gate, open) = &LOOKS;
                    let mut g = gate.lock().unwrap();
                    *g = 1;
                    open.notify_all();
                    while *g != 2 {
                        g = open.wait(g).unwrap();
                    }
                    drop(g);
                    note("second");
                }
                Box::new(|s: &mut Vec<String>| s.push("put".into()))
            }))
        }

        /// `slow` waits at [`GATE`] without the lock until let go, then
        /// notes itself in the session.
        fn prepare(
            _: &mut Option<Vec<String>>,
            _: &crate::live::Live<Self>,
            _: Option<&str>,
            req: &Request,
            _: &crate::job::Job,
        ) -> Option<crate::Prepared<Vec<String>>> {
            (req.0 == "slow").then(|| -> crate::Prepared<Vec<String>> {
                Box::new(|| {
                    let (gate, open) = &GATE;
                    let mut g = gate.lock().unwrap();
                    *g = 1;
                    open.notify_all();
                    while *g != 2 {
                        g = open.wait(g).unwrap();
                    }
                    Box::new(|s: &mut Vec<String>| s.push("slow".into()))
                })
            })
        }

        fn settle(
            _: &mut Option<Vec<String>>,
            _: &mut crate::live::Live<Test>,
            _: &std::path::Path,
        ) {
        }

        fn poll_ms() -> u64 {
            250
        }

        fn window_opened(_: &std::path::Path) {}
    }
}
