//! The project's daemon: `ryu-session`'s loop, answering ryueda's
//! requests through [`crate::server`].

use crate::Eda;
use crate::error::Result;
use crate::proto::{Answer, Call, Request, VersionInfo};
use crate::session::Session;
use ryu_session::daemon::Control;
use ryu_session::live::{Kind, Live};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

pub use ryu_session::daemon::DEFAULT_IDLE;

/// Runs the daemon for the project at `root` until it is idle for `idle`,
/// asked to shut down, or the project disappears.
pub fn run(root: &Path, idle: Duration) -> Result<()> {
    ryu_session::daemon::run::<Eda>(root, idle)
}

/// `ryueda session --stdio` on the loop ryucad's runs on (ryueda 15.B).
impl ryu_session::stdio::Script for Eda {
    fn absolute(method: &str, params: &mut Value, here: &Path) {
        crate::client::absolute_params(method, params, here);
    }

    fn find_root(here: &Path) -> Result<std::path::PathBuf> {
        crate::project::find_root(here)
    }

    fn writes(method: &str, params: Option<&Value>) -> bool {
        Call::from_rpc(method, params.cloned()).is_ok_and(|c| c.writes())
    }

    fn local(
        slot: &mut Option<Session>,
        me: Option<&str>,
        root: &Path,
        method: &str,
        params: Option<Value>,
        job: &ryu_session::job::Job,
    ) -> Result<Answer> {
        let call = Call::from_rpc(method, params)?;
        crate::server::handle_call(slot, None, me, root, call, job)
    }
}

impl ryu_session::Serve for Eda {
    const MANIFEST: &'static str = crate::project::MANIFEST;
    const IDLE_VAR: &'static str = "RYUEDA_IDLE_TIMEOUT";
    type Session = Session;
    type Request = Call;
    type Version = VersionInfo;
    /// Part catalogues' downloads and distributors' calls, release
    /// packages (phase `package`), and fetches of
    /// libraries in other repositories: progress in phase `fetch`,
    /// cancelled between files, calls and repositories, their work done
    /// with the lock released. Testbench runs (phase `simulate`),
    /// cancelled between analyses and within one.
    const LONG: &'static [&'static str] = &[
        "parts.sync",
        "parts.refresh",
        "parts.search",
        "parts.show",
        "libcomp.create",
        "lib.add",
        "lib.fetch",
        "lib.update",
        "import.design",
        "import.update",
        "import.check",
        "release.package",
        "release.package.verify",
        "sim.run",
        // ryueda 15.B: cancelled between its ops.
        "batch",
    ];

    fn version() -> VersionInfo {
        VersionInfo::current()
    }

    fn same_build(me: &VersionInfo, other: &Value) -> bool {
        me.same_build(other)
    }

    fn parse(method: &str, params: Option<Value>) -> Result<Call> {
        Call::from_rpc(method, params)
    }

    fn control(call: &Call) -> Control {
        match &call.req {
            Request::DaemonStatus { timings } => Control::Status { timings: *timings },
            Request::DaemonShutdown {} => Control::Shutdown,
            Request::RequestCancel { token, name } => Control::Cancel {
                token: token.clone(),
                name: name.clone(),
            },
            Request::Subscribe { topics } => Control::Subscribe(topics.clone()),
            Request::SessionHello {
                kind, participant, ..
            } => Control::Hello {
                window: *kind == Kind::Human && participant.is_none(),
            },
            _ => Control::Request,
        }
    }

    /// The session's file watch (ryucad 34.B), and what its compare
    /// caches read afresh (ryucad 51.D, #1679).
    fn status(session: &Session) -> Value {
        serde_json::json!({
            "watch": session.watch_status(),
            "reads": {
                "revisions": session.reads.revisions,
                "lay_outs": session.reads.lay_outs,
            },
        })
    }

    fn handle(
        session: &mut Option<Session>,
        live: &mut Live<Eda>,
        me: Option<&str>,
        root: &Path,
        call: Call,
        job: &ryu_session::job::Job,
    ) -> Result<Answer> {
        crate::server::handle_call(session, Some(live), me, root, call, job)
    }

    fn prepare(
        session: &mut Option<Session>,
        _: &Live<Eda>,
        _: Option<&str>,
        call: &Call,
        job: &ryu_session::job::Job,
    ) -> Option<ryu_session::Prepared<Session>> {
        crate::server::prepare(session, &call.req, job)
    }

    fn settle(session: &mut Option<Session>, live: &mut Live<Eda>, root: &Path) {
        crate::server::settle(session, live, root)
    }

    fn poll_ms() -> u64 {
        ryu_session::prefs::Preferences::<Eda>::load()
            .ok()
            .and_then(|p| p.values.get("daemon.poll_ms")?.as_u64())
            .unwrap_or(250)
    }

    /// There is no app yet, and no list of recent projects.
    fn window_opened(_: &Path) {}
}
