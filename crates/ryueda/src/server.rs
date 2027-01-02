//! The request handlers. The daemon and the in-process CLI both call
//! [`handle_safely`], so they give the same answers.

use crate::error::{Code, Error, Result};
use crate::fault;
use crate::id::{Id, ProjectId};
use crate::library::ObjKind;
use crate::notify::{BoardTold, Topic};
use crate::project::{self, Alias, MANIFEST, Manifest, Project, ProjectKind, SELF};
use crate::proto::{Answer, Call, Request, VersionInfo};
use crate::session::Session;
use crate::source::write_atomic;
use crate::units::Unit;
use crate::{Eda, activity, libcmd, partcmd, topcmd};
use ryu_session::activity::EntryKind;
use ryu_session::live::{self, Live, SelectMode};
use ryu_session::stopped::{self, Stopped};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// Creates a project (or with `library`, a library project) in `root`.
/// Not a session request: there is no project to open until this has run.
pub fn init(root: &Path, unit: Option<Unit>, library: bool) -> Result<Value> {
    init_with(root, unit, library, false)
}

/// [`init`], and with `agents_md` an AGENTS.md for agents arriving at the
/// project (ryueda 15.F, as ryucad's init), and a CLAUDE.md naming it,
/// each only when absent: `agents_md` in the answer is `written`, `kept`
/// (one was there) or `skipped`.
pub fn init_with(root: &Path, unit: Option<Unit>, library: bool, agents_md: bool) -> Result<Value> {
    for (file, what) in [
        (MANIFEST, "a ryueda project"),
        ("ryucad.json", "a ryucad project"),
    ] {
        if root.join(file).exists() {
            return Err(Error::new(
                Code::ProjectExists,
                format!("{} already holds {what}", root.display()),
            )
            .with("path", root));
        }
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::new(Code::Internal, format!("no random source: {e}")))?;
    let kind = if library {
        ProjectKind::Library
    } else {
        ProjectKind::Design
    };
    let m = Manifest::new(ProjectId::from_bytes(bytes), unit.unwrap_or(Unit::Mm), kind);
    write_atomic(&root.join(MANIFEST), m.to_text())?;
    crate::drivers::write_attributes(root)?;
    let mut out = json!({
        "root": root,
        "project": m.project,
        "project_kind": m.project_kind,
        "default_unit": m.default_unit,
    });
    // A project made inside a repository sets the clone up as it starts.
    if ryu_git::drivers::discover(root, false).is_some() {
        out["git"] = crate::drivers::install(root, true)?;
    }
    let agents = root.join("AGENTS.md");
    out["agents_md"] = json!(if !agents_md {
        "skipped"
    } else if agents.exists() {
        "kept"
    } else {
        let text =
            ryu_doc::skills::topic(&crate::skills::shipped(), "agents-md")?.unwrap_or_default();
        write_atomic(&agents, text)?;
        let claude = root.join("CLAUDE.md");
        if !claude.exists() {
            write_atomic(&claude, "@AGENTS.md\n")?;
        }
        "written"
    });
    Ok(out)
}

/// [`answer`] behind a panic boundary. `slot` holds the session between
/// requests; it is opened on first use, and dropped after a panic so the
/// next request starts again from the files.
pub fn handle_safely(
    slot: &mut Option<Session>,
    live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    root: &Path,
    req: Request,
) -> Result<Answer> {
    handle_job(slot, live, me, root, req, &ryu_session::job::Job::default())
}

/// Whether `req`'s answer is one the hosted review service reads
/// (designs 667 and 1220): it says its schema, [`crate::OUTPUT_SCHEMA`].
/// `check`'s report and both scenes' heads say it where they are built;
/// `bom`, `bom diff`, `where-used`, `release check` and `release
/// package` give ryupdm's.
fn versioned(req: &Request) -> bool {
    matches!(
        req,
        Request::Diff { .. }
            | Request::MergeStatus { .. }
            | Request::ReleaseList { .. }
            | Request::LibUses { .. }
            | Request::LibUpdate { .. }
            | Request::Render { .. }
            | Request::Resolve { .. }
            | Request::BoardRender { .. }
            | Request::BoardList { .. }
    )
}

/// `a` saying [`crate::OUTPUT_SCHEMA`], when its result is an object.
fn with_schema(mut a: Answer) -> Answer {
    if a.raw.is_none()
        && let Some(o) = a.result.as_object_mut()
    {
        o.insert("schema".into(), json!(crate::OUTPUT_SCHEMA));
    }
    a
}

/// The dates a title block reads (plan 18.A): the last commit's, only
/// when something reads `{commit_date}`, and `output --date`'s.
fn title_dates(session: &mut Session, output: Option<&str>) -> Result<crate::title_block::Dates> {
    Ok(crate::title_block::Dates {
        commit: if crate::title_block::wants(session.project(), "commit_date") {
            let (root, files) = (session.root().to_path_buf(), session.files());
            crate::git::commit_date(&root, &files, &mut session.histories)
        } else {
            String::new()
        },
        output: match output {
            Some(t) => crate::title_block::output_date(t)?,
            None => String::new(),
        },
    })
}

/// [`title_dates`] at revision `commit` (plan 18.A): that commit's date,
/// and `output --date`'s as given.
fn title_dates_at(
    session: &Session,
    p: &Project,
    commit: &str,
    output: Option<&str>,
) -> Result<crate::title_block::Dates> {
    Ok(crate::title_block::Dates {
        commit: if crate::title_block::wants(p, "commit_date") {
            crate::git::commit_date_at(session.root(), commit)
        } else {
            String::new()
        },
        output: match output {
            Some(t) => crate::title_block::output_date(t)?,
            None => String::new(),
        },
    })
}

/// [`handle_safely`] with a long request's job.
pub fn handle_job(
    slot: &mut Option<Session>,
    live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    root: &Path,
    req: Request,
    job: &ryu_session::job::Job,
) -> Result<Answer> {
    handle_call(slot, live, me, root, Call::from(req), job)
}

/// [`handle_job`] with the request's preview (ryueda 15.A): its dry run,
/// brief answer and leave to write errors.
pub fn handle_call(
    slot: &mut Option<Session>,
    live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    root: &Path,
    call: Call,
    job: &ryu_session::job::Job,
) -> Result<Answer> {
    let Call { req, preview } = call;
    let schema = versioned(&req);
    // A merge that left a record in the manifest leaves no project to
    // open: its status and resolutions are read from the files alone.
    let merge = matches!(
        req,
        Request::MergeStatus { .. } | Request::MergeResolve { .. }
    )
    .then(|| req.clone());
    // A window opening over that record says hello and lists who is
    // there: both are the live session's, which needs no project (plan
    // 13.B).
    let sessionless = matches!(
        req,
        Request::SessionHello { .. } | Request::ParticipantList {}
    )
    .then(|| req.clone());
    let mut live = live;
    let watch = live.is_some();
    let asked = req.mutates().then(|| (req.method(), req.params()));
    let r = guarded(slot, root, watch, |s| {
        answer(s, live.as_deref_mut(), me, Call { req, preview }, job)
    })
    .unwrap_or_else(|s| Err(s.answer(live.as_deref_mut(), me, asked)));
    let r = match (r, merge, sessionless) {
        (Err(e), Some(req), _) if manifest_record(&e) => {
            crate::validate::unloaded(root, req, preview.dry_run).map(Answer::json)
        }
        (Err(e), _, Some(req)) if manifest_record(&e) && live.is_some() => {
            live_only(live, req).map(Answer::json)
        }
        (r, _, _) => r,
    };
    if schema { r.map(with_schema) } else { r }
}

/// Whether `e` is a session refused because `ryueda.json` holds a merge's
/// conflict record.
fn manifest_record(e: &Error) -> bool {
    e.code == Code::MergeConflict && e.details.get("path").and_then(Value::as_str) == Some(MANIFEST)
}

/// `session.hello` and `participant.list`, from the live session alone.
fn live_only(live: Option<&mut Live<Eda>>, req: Request) -> Result<Value> {
    match req {
        Request::SessionHello {
            kind,
            name,
            participant,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("session.hello"))?;
            let id = live.hello(kind, name.as_deref(), participant.as_deref())?;
            Ok(json!({"participant": id, "session": live.list()}))
        }
        // With no daemon, nobody is attached.
        Request::ParticipantList {} => {
            Ok(live.map_or_else(|| json!({"participants": []}), |l| l.list()))
        }
        other => Err(Error::new(
            Code::Internal,
            format!("{} needs the project", other.method()),
        )),
    }
}

/// A long request's work, run by the daemon with its lock released: what
/// it makes goes into the session, where its answer takes it. Only once
/// the session is open (a first request runs it under the lock).
pub fn prepare(
    slot: &mut Option<Session>,
    req: &Request,
    job: &ryu_session::job::Job,
) -> Option<ryu_session::Prepared<Session>> {
    let session = slot.as_mut()?;
    if let Some(fetch) = crate::libdeps::prepare(session, req, job) {
        return Some(Box::new(move || {
            let made = fetch();
            Box::new(move |s: &mut Session| s.fetched = Some(made))
        }));
    }
    let limit = match req {
        Request::HistoryLog { limit } => Some(Some(limit.unwrap_or(crate::git::HISTORY))),
        // What draws a title block at the files as they are (#2631).
        Request::Render { rev: None, .. }
        | Request::Output { rev: None, .. }
        | Request::Scene { rev: None, .. }
            if crate::title_block::wants(session.project(), "commit_date") =>
        {
            Some(None)
        }
        _ => None,
    };
    if let Some(limit) = limit {
        let (root, files) = (session.root().to_path_buf(), session.files());
        let known = session.histories.known();
        return Some(Box::new(move || {
            let made = crate::git::ahead(&root, files, known, limit);
            Box::new(move |s: &mut Session| {
                if let Some(made) = made {
                    s.histories.put(made);
                }
            })
        }));
    }
    let work = crate::parts::prepare(session, req, job)?;
    Some(Box::new(move || {
        let made = work();
        Box::new(move |s: &mut Session| s.prepared = Some(made))
    }))
}

/// The session in `slot`, opened when there is none; a daemon's (`watch`)
/// with its watch.
fn opened<'a>(slot: &'a mut Option<Session>, root: &Path, watch: bool) -> Result<&'a mut Session> {
    Ok(match slot {
        Some(s) => s,
        None => {
            let mut s = Session::open(root)?;
            // A daemon's session lives on: file events narrow its checks,
            // its markers beside its log (ryueda 7.E).
            if watch {
                let markers = ryu_session::endpoint::Endpoint::<crate::Eda>::for_project(root)?
                    .log
                    .with_extension("watch");
                s = s.with_watch(&markers);
            }
            slot.insert(s)
        }
    })
}

/// What `f` gives, or how it panicked: `slot` is then empty, so the next
/// request starts again from the files.
fn guarded<T>(
    slot: &mut Option<Session>,
    root: &Path,
    watch: bool,
    f: impl FnOnce(&mut Session) -> Result<T>,
) -> std::result::Result<Result<T>, Box<Stopped>> {
    let session = match opened(slot, root, watch) {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    let at = session.root().to_path_buf();
    stopped::caught(&at, || f(session)).inspect_err(|_| *slot = None)
}

/// Writes a real request makes directly, not staged dry first (ryueda
/// 15.A): their answer reads the disk after the write (doctor's report
/// is of the files on disk). Their files still go through
/// `write::commit`, judged as every write's; a dry run of them is still
/// one.
const DIRECT: [&str; 1] = ["doctor.repair"];

/// Answers one request against `session`, after bringing it up to date
/// with the files. `live` is the daemon's live session (`None` in
/// process) and `me` the participant asking.
pub fn answer(
    session: &mut Session,
    mut live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    call: Call,
    job: &ryu_session::job::Job,
) -> Result<Answer> {
    let Call { req, preview } = call;
    // The whole request, printed last (ryueda 26.A's stage timings).
    let _request = crate::profile::stage("request");
    // What the request's references were read as (ryueda 15.D).
    crate::refs::begin();
    // A write starts from the disk as it is, events late or not (#1373).
    if live.is_some() && req.mutates() {
        ryu_session::fresh::next_check_writes();
    }
    let refreshing = std::time::Instant::now();
    let external = {
        let _s = crate::profile::stage("refresh");
        ryu_session::fresh::before_request(|| session.refresh_changes())?
    };
    // The freshness scan apart from the request's own work, in the
    // daemon's timings (#981: `daemon status --timings`).
    if let Some(l) = live.as_deref_mut() {
        l.timings.request(
            "session.refresh",
            std::time::Duration::ZERO,
            refreshing.elapsed(),
        );
    }
    // A board request's board, the only board when it names none
    // (ryueda 15.D).
    let mut req = req;
    crate::board::cmd::fill(&mut req, session.project())?;
    let before = live.as_deref().map(Live::snapshot);
    // Comments' first look, before the request (ryueda 19.A).
    if let Some(l) = live.as_deref_mut()
        && l.seen.comments.is_none()
        && l.hub.watches_topic(Topic::Comments)
    {
        l.seen.comments = Some(crate::comment::hashes(session.project()));
    }
    if let Some(l) = live.as_deref_mut() {
        changed_outside(l, session, external);
        if let Some(me) = me {
            l.touch(me);
        }
    }
    // A daemon keeps what its writes change, for the log and for undo;
    // undo and redo log themselves.
    let (method, mut params) = (req.method(), req.params());
    // A dry run (ryueda 8.A) writes nothing, so it logs nothing and is
    // never undone: it is judged and answered like the write, then the
    // session is put back as it was before the answer is published.
    let dry = preview.dry_run;
    let writes = req.mutates() && !dry;
    let mutating = req.mutates_ignoring_dry();
    let logs_itself = matches!(req, Request::Undo { .. } | Request::Redo { .. });
    let ask = Ask {
        method: method.clone(),
        dry,
        brief: preview.brief,
        allow_errors: preview.allow_errors,
        listed: method != "batch" && params["ops"].is_array(),
        staged: dry || (mutating && !logs_itself && !DIRECT.contains(&method.as_str())),
        logs_itself,
        allowed: false.into(),
    };
    // An import into a library project writes that project's library:
    // its entry keeps exactly the files under it, so undo reverts them.
    let into = match &req {
        Request::ImportKicad { into: Some(a), .. }
        | Request::ImportAltium { into: Some(a), .. } => session
            .project()
            .library(a)
            .ok()
            .filter(|l| !l.base.is_empty())
            .map(|l| format!("{}/", l.base)),
        _ => None,
    };
    let reads = ryu_session::activity::ReadsOnly::begin(session.root(), writes);
    let mut check = crate::rerun::check(&method, mutating && !logs_itself);
    let mut tries = 1;
    let (result, files_before, found) = loop {
        if !writes && !check.on() {
            let result = answer_once(session, live.as_deref_mut(), me, req, &ask, job, &mut check);
            break (result, None, Default::default());
        }
        let files_before = {
            let _s = crate::profile::stage("files_before");
            if writes {
                // Each file is replaced only while it holds what is read
                // here (#2747), and what it held is kept (#1373).
                crate::rerun::expect(session);
            }
            session.files()
        };
        // What the try takes, for the next.
        let given = (
            req.clone(),
            session.fetched.clone(),
            session.prepared.clone(),
        );
        let result = answer_once(session, live.as_deref_mut(), me, req, &ask, job, &mut check);
        let Some(met) = check.met(session, &files_before, &result) else {
            let found = match writes {
                true => ryu_session::activity::take_found(session.root()),
                false => Default::default(),
            };
            break (result, Some(files_before), found);
        };
        // Somebody saved a file since it was read: theirs is kept, what
        // this try wrote is taken back, and the request runs again on top.
        match crate::rerun::take_back(session, &files_before, met.is_some()) {
            Ok(external) => {
                if let Some(l) = live.as_deref_mut() {
                    changed_outside(l, session, external);
                }
            }
            Err(e) => break (Err(e), None, Default::default()),
        }
        if let Some(path) = met {
            if tries == crate::rerun::TRIES {
                let e = crate::rerun::conflict(session.root(), &path);
                break (Err(e), None, Default::default());
            }
            tries += 1;
            // It has written nothing now, so a cancel stops it.
            job.starts_again();
            if let Err(e) = job.check() {
                break (Err(e), None, Default::default());
            }
        }
        (req, session.fetched, session.prepared) = given;
        crate::refs::begin();
    };
    // An export's check from scratch that said otherwise than the kept one
    // (ryueda 27.A): said beside whatever else its answer warns of.
    let differed = std::mem::take(&mut session.differed);
    let result = result.map(|mut a| {
        if !differed.is_empty()
            && let Some(o) = a.result.as_object_mut()
            && let Some(list) = (o.entry("warnings").or_insert_with(|| json!([]))).as_array_mut()
        {
            list.extend(differed);
        }
        a
    });
    reads.end::<Eda>(&method);
    // A write's phases (#1050), in the daemon's timings beside the method.
    let phases = session.take_phases();
    if let Some(l) = live.as_deref_mut() {
        for (name, took) in phases {
            l.timings.request(name, std::time::Duration::ZERO, took);
        }
    }
    // A refused write wrote nothing, so its diff is empty; a write that
    // failed part way (ryueda 15.B) is logged, so undo takes it back.
    if let (Some(l), Some(files_before), true) =
        (live.as_deref_mut(), files_before, writes && !logs_itself)
    {
        let _s = crate::profile::stage("record");
        let after = session.files();
        let files_before =
            ryu_session::activity::as_found(files_before, &after, session.root(), found);
        // Only this project's own files: an alias's library project comes
        // into view when it is named, and undoing that must never delete
        // it. Only an import into a library project writes another
        // project's files, and its entry keeps those.
        let files: Vec<_> = ryu_session::activity::diff(&files_before, &after)
            .into_iter()
            .filter(|f| {
                !f.path.starts_with("../") || into.as_deref().is_some_and(|i| f.path.starts_with(i))
            })
            .collect();
        if !files.is_empty() {
            let who = l.caller(me);
            if ask.allowed.get()
                && let Some(o) = params.as_object_mut()
            {
                o.insert("allow_errors".into(), json!(true));
            }
            ryu_session::activity::record(l, EntryKind::Change, &who, &method, params, None, files);
        }
    }
    if let (Some(l), Some(before)) = (live, before) {
        // References a write took away drop out of every selection,
        // highlight and status (plan 3.B).
        if writes {
            {
                let mut kept = Kept::default();
                l.prune(|r| kept.names(session, r));
            }
        }
        let _s = crate::profile::stage("publish");
        l.announce(&before);
        publish(l, session);
        publish_merge(l, session);
        {
            let _s = crate::profile::stage("publish.pdm");
            publish_pdm(l, session);
        }
        {
            let _s = crate::profile::stage("publish.boards");
            publish_boards(l, session);
        }
        publish_comments(l, session);
        publish_models(l, session);
    }
    crate::refs::answered(result)
}

/// How a request was asked, for each of its tries.
struct Ask {
    method: String,
    dry: bool,
    brief: bool,
    allow_errors: bool,
    /// A list of things to add, whose entries a refusal names (#2679).
    listed: bool,
    /// Whether it is judged as a dry run first.
    staged: bool,
    logs_itself: bool,
    /// Whether --allow-errors let an error through (ryueda 15.A): the
    /// activity entry's params then say so.
    allowed: std::cell::Cell<bool>,
}

/// Logs what changed `external`ly. What it took away leaves every
/// selection, highlight and status before the request reads them (plan
/// 3.B).
fn changed_outside(
    l: &mut Live<Eda>,
    session: &mut Session,
    external: Vec<(String, &'static str)>,
) {
    if external.is_empty() {
        return;
    }
    ryu_session::activity::record_external(l, external);
    let mut kept = Kept::default();
    l.prune(|r| kept.names(session, r));
}

/// One try of a request, its files up to date.
fn answer_once(
    session: &mut Session,
    live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    req: Request,
    ask: &Ask,
    job: &ryu_session::job::Job,
    check: &mut crate::rerun::Check,
) -> Result<Answer> {
    let (dry, brief, staged, logs_itself) = (ask.dry, ask.brief, ask.staged, ask.logs_itself);
    let method = ask.method.as_str();
    ask.allowed.set(false);
    match req.rev().map(str::to_owned) {
        Some(rev) => match session.at(&rev) {
            Ok((commit, p)) => read_at(session, &p, &commit, req)
                .map(|a| with_commit(a, &commit))
                .map_err(|e| e.with("commit", &commit)),
            Err(e) => Err(e),
        },
        None => {
            let _s = crate::profile::stage("dispatch");
            // Every write is judged as a dry run first (ryueda 15.A), then
            // kept (`write::keep`, 8.A's certificate: nothing is judged
            // twice) or, for --dry-run, put back. Undo and redo put files
            // back themselves.
            if staged {
                session.begin_dry();
            }
            session.brief = brief;
            session.allow_errors = ask.allow_errors;
            let r = working(session, live, me, req, job);
            let mut boards = Vec::new();
            let r = r.map(|mut a| {
                // A dry undo previews its files as a write does (Task 9).
                if staged && (dry || !logs_itself) {
                    boards = crate::checks::boards(session);
                    let mut checks =
                        json!({"boards": boards.iter().map(|b| &b.json).collect::<Vec<_>>()});
                    // ERC on a dry run and a batch (design 1366): a real
                    // single write keeps its bar.
                    if dry || method == "batch" {
                        let erc = crate::checks::erc(session);
                        checks["erc"] = json!(if brief {
                            crate::checks::erc_brief(erc)
                        } else {
                            erc
                        });
                    }
                    if let Some(o) = a.result.as_object_mut() {
                        // One board's answer says what its lint did beside
                        // its `drc` (ryueda 16.H).
                        if o.contains_key("drc")
                            && !o.contains_key("lint")
                            && let Some(b) = boards
                                .iter()
                                .find(|b| Some(&b.json["board"]) == o.get("board"))
                        {
                            o.insert("lint".into(), b.json["lint"].clone());
                        }
                        o.insert("checks".into(), checks);
                    }
                }
                a
            });
            session.brief = false;
            session.allow_errors = false;
            if dry {
                let r = r.map(|a| batch_revision(session, method, a));
                if check.on() {
                    check.staged = session.dry_writes().to_vec();
                }
                session.end_dry();
                r.map(|mut a| {
                    if let Some(o) = a.result.as_object_mut() {
                        o.insert("dry_run".into(), json!(true));
                    }
                    a
                })
            } else if staged {
                // The request guard (ryueda 15.A): a write that adds a DRC
                // error is refused, nothing kept, unless --allow-errors;
                // with it, the answer lists what was let through.
                let found = if crate::guard::judges(method) {
                    crate::guard::violations(&boards)
                } else {
                    Vec::new()
                };
                let r = r.and_then(|mut a| {
                    if found.is_empty() {
                        Ok(a)
                    } else if ask.allow_errors {
                        let let_through: Vec<&crate::board::drc::Finding> =
                            found.iter().map(|(_, f)| *f).collect();
                        if let Some(o) = a.result.as_object_mut() {
                            o.insert("allowed".into(), json!(let_through));
                        }
                        ask.allowed.set(true);
                        Ok(a)
                    } else {
                        let e = crate::guard::refusal(method, &found);
                        // Which of `--ops` it was (#2679).
                        let e = if ask.listed {
                            let refs: Vec<String> = (found.iter())
                                .flat_map(|(_, f)| f.refs.iter().cloned())
                                .collect();
                            crate::guard::with_entries(e, &crate::guard::entries(&a.result, &refs))
                        } else {
                            e
                        };
                        // A batch is judged on its end state: no one op.
                        Err(if method == "batch" {
                            e.with("op", Value::Null)
                        } else {
                            e
                        })
                    }
                });
                match r {
                    Ok(a) => {
                        // Every previewed write's files: a batch's too.
                        job.writing();
                        crate::write::keep(session).map(|()| batch_revision(session, method, a))
                    }
                    Err(e) => {
                        session.end_dry();
                        Err(e)
                    }
                }
            } else {
                r
            }
        }
    }
}

/// A batch's answer with the project's revision after it (ryueda 15.B),
/// for the next batch's `expect`; any other answer as it is.
fn batch_revision(session: &Session, method: &str, mut a: Answer) -> Answer {
    if method == "batch"
        && let Some(o) = a.result.as_object_mut()
    {
        o.insert(
            "revision".into(),
            json!(crate::batch::revision(session.project())),
        );
    }
    a
}

/// `comment.changed` for each comment made, changed or deleted since
/// `comments` watchers were last told (ryueda 19.A). The first look is
/// taken before the request (`answer`), so the request that makes the
/// first comment still tells it.
pub fn publish_comments(live: &mut Live<Eda>, session: &Session) {
    if !live.hub.watches_topic(Topic::Comments) {
        live.seen.comments = None;
        return;
    }
    let p = session.project();
    if let Some(before) = &live.seen.comments {
        for params in crate::comment::changes(before, p) {
            live.hub.send(Topic::Comments, "comment.changed", &params);
        }
    }
    live.seen.comments = Some(crate::comment::hashes(p));
}

/// The projects `render --frame` names: each revision's (`working`, the
/// working files', is `None` here and taken from the session by the
/// caller).
fn frame_projects(
    session: &mut Session,
    revs: &[String],
) -> Result<Vec<Option<std::sync::Arc<Project>>>> {
    revs.iter()
        .map(|r| match r.as_str() {
            "working" => Ok(None),
            r => session.at(r).map(|(_, p)| Some(p)),
        })
        .collect()
}

/// `board render --frame`'s window: board `id` at each revision named
/// (ryupdm 9.A); `invalid_param` with `window`, which names the view.
fn board_frame(
    session: &mut Session,
    id: &crate::id::Id,
    revs: &[String],
    window: bool,
) -> Result<Option<ryu_board::geom::Rect>> {
    if revs.is_empty() {
        return Ok(None);
    }
    if window {
        return Err(Error::new(
            Code::InvalidParam,
            "--frame fits the board at several revisions and --window names the view itself: ask one or the other",
        )
        .with("param", "frame"));
    }
    let at = frame_projects(session, revs)?;
    let projects: Vec<&Project> = at
        .iter()
        .map(|p| p.as_deref().unwrap_or(session.project()))
        .collect();
    Ok(crate::board::cmd::frame_window(&projects, id))
}

/// A request answered from the working files.
pub(crate) fn working(
    session: &mut Session,
    mut live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    req: Request,
    job: &ryu_session::job::Job,
) -> Result<Answer> {
    match req {
        Request::SymbolRender {
            symbol,
            theme,
            scale,
            format,
        } => libcmd::symbol_render(
            session.project(),
            &symbol,
            theme.unwrap_or_default(),
            format,
            scale,
        ),
        Request::FootprintRender {
            footprint,
            layers,
            side,
            size,
            format,
        } => libcmd::footprint_render(
            session.project(),
            &footprint,
            &layers,
            side.as_deref(),
            size,
            &format,
        ),
        Request::BoardDocumentRender {
            board,
            document,
            sheet,
            format,
            scale,
        } => crate::board::document::cmd::render(
            session,
            &board,
            &document,
            sheet.as_deref(),
            format.as_deref(),
            scale,
        ),
        // ryueda 20.E: a package with drawings answers their bytes.
        Request::BoardExport {
            board,
            formats,
            time_stamp,
            no_documents,
        } => {
            let export_allows = session.allow_errors;
            let (v, blob) = crate::board::export::package(
                session,
                &board,
                &crate::board::export::Ask {
                    allow_errors: export_allows,
                    formats: &formats,
                    time_stamp: time_stamp.as_deref(),
                    no_documents,
                },
                env!("CARGO_PKG_VERSION"),
            )?;
            Ok(if blob.is_empty() {
                Answer::json(v)
            } else {
                Answer::bytes(v, "application/octet-stream", blob)
            })
        }
        Request::BoardDocumentExport {
            board,
            document,
            format,
            sheet,
        } => crate::board::document::cmd::export(
            session,
            &board,
            &document,
            &format,
            sheet.as_deref(),
        ),
        Request::BoardModelMesh { key } => crate::board::model3d::mesh_answer(session, &key),
        Request::BoardScene {
            board,
            layers,
            have,
            since,
            planes,
            compare: Some(rev),
            ..
        } => {
            let id = crate::board::cmd::find(session.project(), &board)?
                .id
                .clone();
            crate::board::scene::reply_compare(
                session,
                &id,
                &crate::board::scene::Ask {
                    layers,
                    have,
                    since,
                    planes,
                },
                &rev,
            )
        }
        Request::BoardScene {
            board,
            layers,
            have,
            since,
            planes,
            ..
        } => {
            let id = crate::board::cmd::find(session.project(), &board)?
                .id
                .clone();
            crate::board::scene::reply(
                session,
                &id,
                &crate::board::scene::Ask {
                    layers,
                    have,
                    since,
                    planes,
                },
            )
        }
        Request::BoardRender {
            board,
            layers,
            side,
            net,
            window,
            size,
            format,
            ratsnest,
            findings,
            comments,
            compare,
            frame,
            ..
        } => {
            let id = crate::board::cmd::find(session.project(), &board)?
                .id
                .clone();
            let frame = board_frame(session, &id, &frame, window.is_some())?;
            crate::board::cmd::render(
                session,
                &board,
                &crate::board::cmd::RenderAsk {
                    layers: &layers,
                    side: side.as_deref(),
                    net: net.as_deref(),
                    window: window.as_ref(),
                    size,
                    format: &format,
                    marks: crate::board::cmd::Marks {
                        ratsnest,
                        findings,
                        comments,
                    },
                    compare: compare.as_deref(),
                    frame,
                },
            )
        }
        Request::Render {
            design,
            block,
            sheet,
            layer,
            format,
            scale,
            fit,
            theme,
            compare: Some(rev),
            frame,
            paper,
            ..
        } => {
            if paper == Some(true) {
                return Err(Error::new(
                    Code::InvalidParam,
                    "--compare draws the sheets without paper",
                )
                .with("param", "paper"));
            }
            let (commit, then) = session.at(&rev)?;
            let at = frame_projects(session, &frame)?;
            let frames: Vec<&Project> = at
                .iter()
                .map(|p| p.as_deref().unwrap_or(session.project()))
                .collect();
            crate::compare::render(
                session.project(),
                &then,
                &rev,
                &commit,
                design.as_deref(),
                block.as_deref(),
                sheet.as_deref(),
                layer.as_deref(),
                format.unwrap_or(crate::schemcmd::Format::Svg),
                scale,
                fit,
                theme.unwrap_or_default(),
                &frames,
            )
        }
        Request::Render {
            design,
            block,
            sheet,
            layer,
            format,
            scale,
            fit,
            theme,
            frame,
            comments,
            paper,
            ..
        } => {
            let dates = title_dates(session, None)?;
            let at = frame_projects(session, &frame)?;
            let frames: Vec<&Project> = at
                .iter()
                .map(|p| p.as_deref().unwrap_or(session.project()))
                .collect();
            crate::schemcmd::render(
                session.project(),
                design.as_deref(),
                block.as_deref(),
                sheet.as_deref(),
                layer.as_deref(),
                format.unwrap_or(crate::schemcmd::Format::Svg),
                scale,
                fit,
                theme.unwrap_or_default(),
                &frames,
                comments,
                paper,
                &dates,
            )
        }
        Request::LayoutPlace {
            block,
            instructions,
            moves,
            dry_run,
            skip_fix_trials,
            expected_revision,
            render,
        } => crate::schemcmd::place(
            session,
            &block,
            &instructions,
            &moves,
            dry_run,
            if skip_fix_trials {
                crate::schem::Fixes::Untried
            } else {
                crate::schem::Fixes::Tried
            },
            expected_revision.as_deref(),
            render,
        ),
        Request::Layout {
            design,
            block,
            relayout,
            dry_run,
            expected_revision,
            render,
        } => crate::schemcmd::layout(
            session,
            design.as_deref(),
            block.as_deref(),
            relayout.as_deref(),
            dry_run,
            expected_revision.as_deref(),
            render,
        ),
        Request::LibCheck {
            library,
            symbol,
            footprint,
            summary,
            codes,
            ..
        } => crate::symlint::library_check(
            session.project(),
            library.as_deref(),
            symbol.as_deref(),
            footprint.as_deref(),
            &crate::symlint::Listing { summary, codes },
        ),
        Request::Output {
            design,
            layers,
            compare: Some(rev),
            ..
        } => {
            let (commit, then) = session.at(&rev)?;
            let (mut v, bytes) = crate::output::compare(
                session.project(),
                &then,
                &rev,
                design.as_deref(),
                layers.unwrap_or_default(),
            )?;
            v["compare"] = json!({"rev": rev, "commit": commit});
            Ok(match bytes {
                Some(b) => Answer::bytes(v, "application/pdf", b),
                None => Answer::json(v),
            })
        }
        Request::Output {
            design,
            layers,
            date,
            ..
        } => {
            let dates = title_dates(session, date.as_deref())?;
            crate::output::output(
                session.project(),
                design.as_deref(),
                layers.unwrap_or_default(),
                &dates,
            )
            .map(|(v, bytes)| Answer::bytes(v, "application/pdf", bytes))
        }
        Request::Scene {
            design,
            block,
            sheet,
            layer,
            theme,
            compare: Some(rev),
            ..
        } => {
            let dates = title_dates(session, None)?;
            crate::scene::answer_compare(
                session,
                &crate::scene::Ask {
                    design,
                    block,
                    sheet,
                    layer,
                    theme: theme.unwrap_or_default(),
                    dates,
                },
                &rev,
            )
        }
        Request::Scene {
            design,
            block,
            sheet,
            layer,
            theme,
            ..
        } => {
            let dates = title_dates(session, None)?;
            crate::scene::answer(
                session,
                &crate::scene::Ask {
                    design,
                    block,
                    sheet,
                    layer,
                    theme: theme.unwrap_or_default(),
                    dates,
                },
            )
        }
        Request::ReleasePackage {
            part,
            label,
            formats,
            with_children,
        } => crate::pdm::package::package(
            session,
            &part,
            label.as_deref(),
            formats.as_deref(),
            with_children,
            job,
        ),
        Request::CommentAdd {
            kind,
            text,
            confirm,
            pins,
            view,
            suggest,
            id,
        } => {
            let by = caller_by(live.as_deref_mut(), me);
            let suggest = match suggest {
                Some(s) => {
                    let v = serde_json::to_value(&s).expect("a suggestion serializes");
                    Some(suggestion(session, live, me, &v, job)?)
                }
                None => None,
            };
            crate::comment::add(
                session,
                by,
                crate::comment::New {
                    kind: kind.unwrap_or(crate::comment::Type::Comment),
                    text: &text,
                    confirm: confirm.as_deref(),
                    pins: &pins,
                    view,
                    suggest,
                    id: id.as_deref(),
                },
            )
            .map(Answer::json)
        }
        Request::CommentApply { comment } => {
            let by = caller_by(live.as_deref_mut(), me);
            let (cid, c) = {
                let p = session.project();
                let (cid, l) = p
                    .comments
                    .iter()
                    .find(|(k, _)| k.as_str() == comment)
                    .ok_or_else(|| {
                        Error::new(
                            Code::CommentNotFound,
                            format!("no comment {comment}: `ryueda comments` lists them"),
                        )
                        .with("comment", &comment)
                    })?;
                (cid.clone(), l.item.as_ref().map_err(Clone::clone)?.clone())
            };
            let Some(s) = c.suggest.clone() else {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("comment {cid} suggests no write"),
                )
                .with("comment", cid.as_str()));
            };
            if !c.state.status.is_open() {
                return Err(Error::new(
                    Code::CommentNotOpen,
                    format!(
                        "comment {cid} is {}: reopen it to apply its suggestion",
                        c.state.status.word()
                    ),
                )
                .with("comment", cid.as_str())
                .with("status", c.state.status.word()));
            }
            let moved = crate::comment::moved_revisions(session.project(), &s.revisions);
            if !moved.is_empty() {
                return Err(Error::new(
                    Code::CommentStale,
                    format!(
                        "comment {cid}'s suggestion was made at revisions that have moved: {}",
                        moved.keys().cloned().collect::<Vec<_>>().join(", ")
                    ),
                )
                .with("comment", cid.as_str())
                .with("revisions", json!(moved)));
            }
            let mut inner = Call::from_rpc(&s.method, Some(s.params.clone()))?.req;
            crate::board::cmd::fill(&mut inner, session.project())?;
            let note = format!("applied its suggestion ({})", s.method);
            let settle = || crate::comment::Settle {
                note: Some(&note),
                ..Default::default()
            };
            // The write and the resolve are one change or none (19.A's
            // review): both run as a dry run first, so what would refuse
            // (someone else's claim) refuses before a byte is written.
            if !session.is_dry() {
                session.begin_dry();
                let probe =
                    working(session, live.as_deref_mut(), me, inner.clone(), job).and_then(|_| {
                        crate::comment::close(
                            session,
                            by.clone(),
                            cid.as_str(),
                            crate::comment::Status::Resolved,
                            settle(),
                        )
                    });
                session.end_dry();
                probe?;
            }
            let mut a = working(session, live, me, inner, job)?;
            let settled = crate::comment::close(
                session,
                by,
                cid.as_str(),
                crate::comment::Status::Resolved,
                settle(),
            )?;
            a.result = json!({"comment": settled, "applied": a.result});
            Ok(a)
        }
        Request::Assuming { assume, request } => {
            let by = caller_by(live.as_deref_mut(), me);
            let marks = assume
                .iter()
                .map(|v| serde_json::from_value::<Assume>(v.clone()))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| {
                    Error::new(Code::InvalidParam, format!("an assumption: {e}"))
                        .with("param", "assume")
                })?;
            let inner = inner_request(&request)?;
            if !inner.mutates() {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("--assume marks a write; {} writes nothing", inner.method()),
                )
                .with("param", "assume"));
            }
            let mark = |session: &mut Session, m: &Assume| {
                crate::comment::add(
                    session,
                    by.clone(),
                    crate::comment::New {
                        kind: crate::comment::Type::Assumption,
                        text: &m.text,
                        confirm: Some(&m.confirm),
                        pins: &m.pins,
                        view: None,
                        suggest: None,
                        id: None,
                    },
                )
            };
            // The write and its marks are one change or none (19.A's
            // review): all run as a dry run first, so a mark that can't be
            // made (a pin that doesn't resolve) refuses the write too.
            if !session.is_dry() {
                session.begin_dry();
                let mut probe =
                    working(session, live.as_deref_mut(), me, inner.clone(), job).map(|_| ());
                for m in &marks {
                    probe = probe.and_then(|()| mark(session, m).map(|_| ()));
                }
                session.end_dry();
                probe?;
            }
            let mut a = working(session, live, me, inner, job)?;
            let mut made = Vec::new();
            for m in &marks {
                made.push(mark(session, m)?);
            }
            if let Some(o) = a.result.as_object_mut() {
                o.insert("assumptions".into(), json!(made));
            }
            Ok(a)
        }
        req => dispatch(session, live, me, req, job).map(Answer::json),
    }
}

/// An assumption marked on a write (`assuming`'s `assume`).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Assume {
    text: String,
    confirm: String,
    #[serde(default)]
    pins: Vec<crate::comment::Asked>,
}

/// A wrapped request (`{method, params}`), never itself a comment's write
/// or another wrapper.
fn inner_request(v: &Value) -> Result<Request> {
    let method = v["method"].as_str().ok_or_else(|| {
        Error::new(Code::InvalidParam, "a wrapped request names its method").with("param", "method")
    })?;
    if method.starts_with("comment.") || method == "assuming" {
        return Err(
            Error::new(Code::InvalidParam, format!("{method} can't be wrapped"))
                .with("param", "method"),
        );
    }
    Ok(Call::from_rpc(method, Some(v["params"].clone()))?.req)
}

/// A request's suggested write as a comment keeps it: checked as a dry
/// run (refused as the write would be), its answer kept as `delta`, and
/// the revisions it was made at (the project's, and the board's it
/// names).
fn suggestion(
    session: &mut Session,
    live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    v: &Value,
    job: &ryu_session::job::Job,
) -> Result<crate::comment::Suggest> {
    let mut inner = inner_request(v)?;
    crate::board::cmd::fill(&mut inner, session.project())?;
    if !inner.mutates() {
        return Err(Error::new(
            Code::InvalidParam,
            format!("a suggestion is a write; {} writes nothing", inner.method()),
        )
        .with("param", "suggest"));
    }
    let p = session.project();
    let mut revisions = BTreeMap::from([("project".to_owned(), p.revision.clone())]);
    if let Some(b) = v["params"]["board"].as_str()
        && let Ok(f) = crate::board::cmd::find(p, b)
    {
        revisions.insert(format!("board:{}", f.id), f.revision.clone());
    }
    let (method, params) = (inner.method(), inner.params());
    // Judged as the write would be, without writing it. The request's own
    // staging (ryueda 15.A) has written nothing yet, so it is set aside
    // for this dry run; inside a dry run that has, it isn't judged twice.
    let suspended = session.suspend_empty_dry();
    let delta = if session.is_dry() {
        None
    } else {
        session.begin_dry();
        let r = working(session, live, me, inner, job);
        session.end_dry();
        session.resume_dry(suspended);
        Some(r?.result)
    };
    Ok(crate::comment::Suggest {
        method,
        params,
        revisions,
        delta,
    })
}

/// The caller as a comment's author: its participant name and whether it
/// is a person or an agent (an agent in process).
fn caller_by(live: Option<&mut Live<Eda>>, me: Option<&str>) -> crate::comment::By {
    use ryu_session::live::Kind;
    match live {
        Some(l) => {
            let id = l.caller(me);
            let list = l.list();
            let found = list["participants"]
                .as_array()
                .and_then(|list| list.iter().find(|x| x["id"] == id.as_str()));
            crate::comment::By {
                participant: found
                    .and_then(|x| x["name"].as_str())
                    .unwrap_or("agent")
                    .to_owned(),
                kind: match found.and_then(|x| x["kind"].as_str()) {
                    Some("human") => Kind::Human,
                    _ => Kind::Agent,
                },
            }
        }
        None => crate::comment::By {
            participant: me.unwrap_or("agent").to_owned(),
            kind: Kind::Agent,
        },
    }
}

/// A read request answered from `p`, a revision's project at `commit`.
fn read_at(session: &mut Session, p: &Project, commit: &str, req: Request) -> Result<Answer> {
    match req {
        Request::Resolve { refs, any, .. } => {
            crate::anchor::stand_all(p, &refs, any).map(Answer::json)
        }
        Request::Query {
            query,
            parse_only: true,
            ..
        } => {
            let q = crate::select::read(&query)?;
            Ok(Answer::json(
                json!({"query": q, "text": crate::querytext::to_text(&q)}),
            ))
        }
        Request::Query {
            query,
            board,
            block,
            ..
        } => {
            let scope = crate::select::scope(board.as_deref(), block.as_deref())?;
            crate::select::run(
                p,
                &query,
                scope,
                &mut |id| {
                    let b = &p.boards[id];
                    let c = crate::board::drc::check(p, b)?;
                    let owners = crate::board::scene::owners(&c.shapes, &mut Default::default());
                    Ok((std::sync::Arc::new(c), std::sync::Arc::new(owners)))
                },
                crate::select::QUERY_MAX,
            )
            .map(Answer::json)
        }
        Request::Netlist { design, .. } => {
            crate::netlist::netlist(p, design.as_deref()).map(Answer::json)
        }
        Request::Erc { design, .. } => crate::erc::erc(p, design.as_deref()).map(Answer::json),
        Request::Check {
            against: Some(_), ..
        } => Err(Error::new(
            Code::InvalidParam,
            "--against compares the working files with a revision; leave out --rev",
        )
        .with("param", "against")),
        Request::Check { sims, brief, .. } => {
            let cats = session.catalogues()?;
            let sims = (sims || crate::erc::config(p).check.is_some_and(|c| c.sims))
                .then(|| crate::sim::run::all_in(p, &ryu_session::job::Job::default()))
                .transpose()?;
            crate::erc::check_project(
                p,
                &cats,
                &[],
                &[],
                &[],
                &[],
                None,
                sims.as_deref(),
                &Default::default(),
            )
            .map(|r| if brief { crate::erc::brief(&r) } else { r })
            .map(Answer::json)
        }
        Request::Describe {
            design,
            block,
            sheet,
            ..
        } => crate::schemcmd::describe(p, design.as_deref(), block.as_deref(), sheet.as_deref())
            .map(Answer::json),
        Request::Render {
            compare: Some(_), ..
        }
        | Request::Output {
            compare: Some(_), ..
        }
        | Request::Scene {
            compare: Some(_), ..
        }
        | Request::BoardScene {
            compare: Some(_), ..
        }
        | Request::BoardRender {
            compare: Some(_), ..
        } => Err(Error::new(
            Code::InvalidParam,
            "--compare draws the working files against a revision; leave out --rev",
        )
        .with("param", "compare")),
        Request::Render {
            design,
            block,
            sheet,
            layer,
            format,
            scale,
            fit,
            theme,
            frame,
            comments,
            paper,
            ..
        } => {
            let at = frame_projects(session, &frame)?;
            let frames: Vec<&Project> = at
                .iter()
                .map(|x| x.as_deref().unwrap_or(session.project()))
                .collect();
            crate::schemcmd::render(
                p,
                design.as_deref(),
                block.as_deref(),
                sheet.as_deref(),
                layer.as_deref(),
                format.unwrap_or(crate::schemcmd::Format::Svg),
                scale,
                fit,
                theme.unwrap_or_default(),
                &frames,
                comments,
                paper,
                &title_dates_at(session, p, commit, None)?,
            )
        }
        Request::Output {
            design,
            layers,
            date,
            ..
        } => crate::output::output(
            p,
            design.as_deref(),
            layers.unwrap_or_default(),
            &title_dates_at(session, p, commit, date.as_deref())?,
        )
        .map(|(v, bytes)| Answer::bytes(v, "application/pdf", bytes)),
        Request::BlockShow { block, .. } => topcmd::block_show(p, &block).map(Answer::json),
        Request::ComponentShow { component, .. } => {
            partcmd::component_show(p, &component).map(Answer::json)
        }
        Request::NetShow { net, .. } => partcmd::net_show(p, &net).map(Answer::json),
        Request::BoardList { .. } => Ok(Answer::json(crate::board::cmd::list(p))),
        Request::BoardShow {
            board,
            pads,
            pours,
            tracks,
            vias,
            at,
            net,
            near,
            ..
        } => crate::board::cmd::show(
            p,
            &board,
            pads,
            pours,
            tracks,
            vias,
            &crate::board::cmd::TrackFilter {
                at: at.as_deref(),
                net: net.as_deref(),
                near: near.as_deref(),
            },
        )
        .map(Answer::json),
        Request::BoardScene {
            board,
            layers,
            have,
            since,
            planes,
            ..
        } => {
            let ask = crate::board::scene::Ask {
                layers,
                have,
                since,
                planes,
            };
            crate::board::scene::check(&ask)?;
            let b = crate::board::cmd::find(p, &board)?;
            let c = crate::board::drc::check(p, b)?;
            crate::board::render::known_layers(
                &ask.layers,
                &crate::board::render::known(&c.shapes),
            )?;
            let owners = std::sync::Arc::new(crate::board::scene::owners(
                &c.shapes,
                &mut Default::default(),
            ));
            let a = crate::board::scene::assemble(
                &b.id,
                &c,
                &owners,
                &ask,
                b.revision.clone(),
                session.board_scene_tokens(&b.id),
            );
            let prefs = crate::board::lint::prefs(p, b);
            Ok(crate::board::scene::with_lint(a, &c, &prefs))
        }
        Request::BoardDrc {
            board,
            codes,
            brief,
            si,
            ..
        } => {
            if si {
                return Err(Error::new(
                    Code::InvalidParam,
                    "--si runs the working files' channels: give no --rev",
                )
                .with("param", "si"));
            }
            let b = crate::board::cmd::find(p, &board)?;
            let c = crate::board::drc::check(p, b)?;
            crate::board::cmd::drc_of(p, b, &c, &codes, brief, &[]).map(Answer::json)
        }
        Request::BoardRender {
            board,
            layers,
            side,
            net,
            window,
            size,
            format,
            ratsnest,
            findings,
            comments,
            frame,
            ..
        } => {
            let b = crate::board::cmd::find(p, &board)?;
            let frame = board_frame(session, &b.id, &frame, window.is_some())?;
            let c = crate::board::drc::check(p, b)?;
            crate::board::cmd::render_of(
                p,
                b,
                &c.shapes,
                Some(&c),
                &crate::board::cmd::RenderAsk {
                    layers: &layers,
                    side: side.as_deref(),
                    net: net.as_deref(),
                    window: window.as_ref(),
                    size,
                    format: &format,
                    marks: crate::board::cmd::Marks {
                        ratsnest,
                        findings,
                        comments,
                    },
                    compare: None,
                    frame,
                },
                None,
            )
        }
        Request::SymbolShow { symbol, .. } => libcmd::symbol_show(p, &symbol).map(Answer::json),
        Request::LibcompShow { libcomp, .. } => libcmd::libcomp_show(p, &libcomp).map(Answer::json),
        Request::LibcompSimShow { libcomp, .. } => {
            libcmd::libcomp_sim_show(p, &libcomp).map(Answer::json)
        }
        Request::SimModelCheck { file, library, .. } => {
            libcmd::sim_model_check(p, file.as_deref(), library.as_deref()).map(Answer::json)
        }
        Request::BoardSiChannelList { board, .. } => {
            crate::si::cmd::list(p, &board).map(Answer::json)
        }
        Request::BoardSiChannelShow { board, channel, .. } => {
            crate::si::cmd::show(p, &board, &channel).map(Answer::json)
        }
        Request::BoardSiTouchstoneCheck { file, .. } => {
            crate::si::cmd::touchstone_check(p, &file).map(Answer::json)
        }
        Request::SimList { .. } => Ok(Answer::json(crate::sim::benchcmd::list(p))),
        Request::SimShow { sim, .. } => crate::sim::benchcmd::show(p, &sim).map(Answer::json),
        Request::SimNets { design, scope, .. } => {
            crate::sim::nets::nets(p, design.as_deref(), scope.as_deref()).map(Answer::json)
        }
        Request::SimNetlist { sim, .. } => {
            crate::sim::run::netlist(p, session.root(), &sim).map(Answer::json)
        }
        Request::LibCheck {
            library,
            symbol,
            footprint,
            summary,
            codes,
            ..
        } => crate::symlint::library_check(
            p,
            library.as_deref(),
            symbol.as_deref(),
            footprint.as_deref(),
            &crate::symlint::Listing { summary, codes },
        ),
        Request::Scene {
            design,
            block,
            sheet,
            layer,
            theme,
            ..
        } => crate::scene::answer_at(
            session,
            p,
            commit,
            &crate::scene::Ask {
                design,
                block,
                sheet,
                layer,
                theme: theme.unwrap_or_default(),
                dates: title_dates_at(session, p, commit, None)?,
            },
        ),
        other => Err(Error::new(
            Code::InvalidParam,
            format!("{} doesn't read a revision", other.method()),
        )
        .with("param", "rev")),
    }
}

/// `a` naming the commit it was read at: a `commit` member in its result
/// (a raw result's text gains it as its first member).
fn with_commit(mut a: Answer, commit: &str) -> Answer {
    if let Some(o) = a.result.as_object_mut() {
        o.insert("commit".into(), json!(commit));
    }
    if let Some(ryu_session::rpc::Raw::Result(text)) = &mut a.raw
        && let Some(rest) = text.strip_prefix('{')
    {
        let sep = if rest.trim_start().starts_with('}') {
            ""
        } else {
            ","
        };
        *text = format!("{{\"commit\":{}{sep}{rest}", json!(commit));
    }
    a
}

/// Applies doctor's repairs as one change: every project file written or
/// deleted, then the session reloaded, so the daemon logs them as one
/// entry undo reverts; `git_install` sets the clone up (not a file).
fn doctor_repair(session: &mut Session, ids: &[String]) -> Result<Value> {
    let root = session.root().to_path_buf();
    let plan = crate::doctor::planned_with(&root, session.project(), ids, &*session.pins)?;
    let mut changes = Vec::new();
    // The files go through the one write path, as one change (ryueda
    // 15.A), so a repair can be dry; Git's config isn't a project file.
    let mut gone = crate::write::Writes::default();
    let mut blobs: Vec<(String, std::sync::Arc<[u8]>)> = Vec::new();
    for r in &plan {
        for c in &r.changes {
            if c.path == crate::doctor::GIT_INSTALL {
                if session.is_dry() {
                    changes.push(json!({"change": "git_install", "dry_run": true}));
                    continue;
                }
                let g = crate::drivers::install(&root, true)?;
                let mut change = json!({"change": "git_install"});
                // #920: a binary inside a checkout of the clone installs nothing.
                if let Some(why) = g.get("skipped") {
                    change["skipped"] = why.clone();
                    change["warning"] = g["warning"].clone();
                }
                changes.push(change);
                continue;
            }
            match &c.content {
                Some(bytes) => {
                    blobs.push((c.path.clone(), std::sync::Arc::from(&bytes[..])));
                    changes.push(json!({"path": c.path, "change": "written"}));
                }
                None => {
                    gone.delete(c.path.clone());
                    changes.push(json!({"path": c.path, "change": "deleted"}));
                }
            }
        }
    }
    crate::write::commit_with(session, "doctor repair", gone, blobs)?;
    Ok(json!({
        "applied": ids,
        "changes": changes,
        "report": crate::doctor::report_with(&root, session.project(), &*session.pins),
    }))
}

fn dispatch(
    session: &mut Session,
    mut live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    req: Request,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    match req {
        Request::Resolve { refs, any, .. } => {
            crate::anchor::stand_all(session.project(), &refs, any)
        }
        Request::Query {
            query,
            parse_only: true,
            ..
        } => {
            let q = crate::select::read(&query)?;
            Ok(json!({"query": q, "text": crate::querytext::to_text(&q)}))
        }
        Request::Query {
            query,
            board,
            block,
            ..
        } => {
            let scope = crate::select::scope(board.as_deref(), block.as_deref())?;
            let stage = crate::profile::stage("query.board");
            let held = kept_board(session, &scope)?;
            drop(stage);
            crate::select::run(
                session.project(),
                &query,
                scope,
                &mut |_| Ok(held.clone().expect("a board scope's check")),
                crate::select::QUERY_MAX,
            )
        }
        Request::ProjectInfo {} => Ok(info(session.project())),
        Request::Doctor {} => Ok(crate::doctor::report_with(
            session.root(),
            session.project(),
            &*session.pins,
        )),
        Request::DoctorRepair { repairs } => doctor_repair(session, &repairs),
        Request::MergeStatus { full } => crate::validate::status_with(session, full),
        Request::MergeResolve {
            resolutions,
            expected_revisions,
        } => crate::validate::resolve(session, &resolutions, &expected_revisions),
        Request::LibAdd {
            alias,
            path,
            url: Some(url),
            expected_revision,
        } => crate::libdeps::add_url(session, &alias, &url, &path, expected_revision.as_deref()),
        Request::LibAdd {
            alias,
            path,
            url: None,
            expected_revision,
        } => {
            if path.is_empty() {
                return Err(Error::new(
                    Code::Usage,
                    "lib add takes a library project's folder, or --url",
                )
                .with("param", "path"));
            }
            lib_add(session, &alias, &path, expected_revision.as_deref())
        }
        Request::LibFetch { aliases } => crate::libdeps::fetch(session, &aliases, job),
        Request::LibUpdate {
            aliases,
            to,
            offline,
            dry_run,
            expected_revision,
        } => crate::libdeps::update(
            session,
            crate::libdeps::Update {
                aliases: &aliases,
                to: to.as_deref(),
                offline,
                dry_run,
            },
            expected_revision.as_deref(),
            job,
        ),
        Request::LibList {} => Ok(lib_list(session.project())),
        Request::LibOutdated {} => crate::libdeps::outdated(session),
        Request::LibUses { rev } => crate::libdeps::uses(session, rev.as_deref()),
        Request::LibParts { alias } => crate::libdeps::parts(session, &alias),
        Request::BomGet {
            design,
            rev,
            format,
            build,
            by_block,
        } => crate::pdm::bom::get(
            session,
            &crate::pdm::bom::Ask {
                design: design.as_deref(),
                rev: rev.as_deref(),
                format: format.as_deref(),
                build,
                by_block,
            },
        ),
        Request::BomWhereUsed {
            part,
            label,
            working,
            direct,
            within,
            no_dependents,
        } => {
            let filter = match (label, working) {
                (Some(l), _) => crate::pdm::where_used::Filter::Label(l),
                (None, true) => crate::pdm::where_used::Filter::Working,
                (None, false) => crate::pdm::where_used::Filter::Any,
            };
            crate::pdm::where_used::answer(
                session,
                &crate::pdm::where_used::Ask {
                    part: &part,
                    filter,
                    direct,
                    within: &within,
                    no_dependents,
                },
            )
        }
        Request::BomDiff { design, from, to } => {
            crate::pdm::bom::diff(session, design.as_deref(), from.as_deref(), to.as_deref())
        }
        Request::LibPin {
            components,
            label,
            latest,
            working,
            style: true,
            expected_revision,
        } => {
            let [alias] = components.as_slice() else {
                return Err(Error::new(
                    Code::Usage,
                    "lib pin --style takes one library alias",
                ));
            };
            if label.is_some() || latest || working {
                return Err(Error::new(
                    Code::Usage,
                    "lib pin --style takes none of --label, --latest or --working",
                ));
            }
            crate::libdeps::pin_style(session, alias, expected_revision.as_deref())
        }
        Request::LibPin {
            components,
            label,
            latest,
            working,
            style: false,
            expected_revision,
        } => {
            use crate::libdeps::Choice;
            let choice = match (label.as_deref(), latest, working) {
                (Some(l), false, false) => Choice::Label(l),
                (None, true, false) => Choice::Latest,
                (None, false, true) => Choice::Working,
                _ => {
                    return Err(Error::new(
                        Code::Usage,
                        "lib pin takes one of --label, --latest or --working",
                    ));
                }
            };
            crate::libdeps::pin(session, &components, choice, expected_revision.as_deref())
        }
        Request::ProjectEdit {
            properties,
            sheet_size,
            orientation,
            fit,
            sizes,
            style_from,
            expected_revision,
        } => topcmd::project_edit(
            session,
            &properties,
            sheet_size,
            orientation,
            fit,
            sizes,
            style_from.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::SymbolCreate {
            name,
            id,
            units,
            ops,
            class,
            template,
            pins,
            pin_table,
            expected_revision,
        } => libcmd::symbol_create(
            session,
            &name,
            id.as_deref(),
            units,
            class.as_deref(),
            template.as_deref(),
            &pins,
            &pin_table,
            &crate::input::values(&ops.0),
            expected_revision.as_deref(),
        ),
        Request::SymbolEdit {
            symbol,
            name,
            units,
            ops,
            class,
            expected_revision,
        } => libcmd::symbol_edit(
            session,
            &symbol,
            name.as_deref(),
            units,
            class.as_deref(),
            &crate::input::values(&ops.0),
            expected_revision.as_deref(),
        ),
        Request::SymbolShow { symbol, .. } => libcmd::symbol_show(session.project(), &symbol),
        Request::SymbolList { library } => {
            libcmd::symbol_list(session.project(), library.as_deref())
        }
        Request::ImportDesign {
            path,
            format,
            name,
            layout,
            design,
            board,
            pcb,
            dry_run,
            expected_revision,
        } => {
            let pcb = pcb.map(std::path::PathBuf::from);
            if let Some(p) = &pcb
                && !p.is_absolute()
            {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "{} isn't an absolute path; the daemon has no folder of yours",
                        p.display()
                    ),
                )
                .with("param", "pcb"));
            }
            let path = std::path::PathBuf::from(&path);
            if !path.is_absolute() {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "{} isn't an absolute path; the daemon has no folder of yours",
                        path.display()
                    ),
                )
                .with("path", path.to_string_lossy()));
            }
            crate::import::request::design(
                session,
                &crate::import::request::Ask {
                    path,
                    format,
                    name,
                    layout,
                    design,
                    board,
                    pcb,
                    dry_run,
                },
                expected_revision.as_deref(),
                job,
            )
        }
        Request::ImportUpdate {
            name,
            take_all,
            take_source,
            dry_run,
            expected_revision,
        } => crate::import::request::update(
            session,
            &crate::import::request::UpdateAsk {
                name,
                take: if take_all {
                    crate::import::update::Take::All
                } else if take_source.is_empty() {
                    crate::import::update::Take::None
                } else {
                    crate::import::update::Take::Paths(take_source.into_iter().collect())
                },
                dry_run,
            },
            expected_revision.as_deref(),
            job,
        ),
        Request::ImportCheck { name } => {
            crate::import::request::check(session, name.as_deref(), job)
        }
        Request::ImportList {} => Ok(crate::import::request::list(session)),
        Request::ImportShow { name, check } => {
            crate::import::request::show(session, name.as_deref(), check)
        }
        Request::ImportForget {
            name,
            expected_revision,
        } => crate::import::request::forget(session, &name, expected_revision.as_deref()),
        Request::ImportKicad {
            paths,
            footprints,
            models,
            spice,
            into,
            dry_run,
            expected_revision,
        } => {
            let abs = |list: Vec<String>| -> Result<Vec<std::path::PathBuf>> {
                list.into_iter()
                    .map(|p| {
                        let path = std::path::PathBuf::from(&p);
                        if path.is_absolute() {
                            Ok(path)
                        } else {
                            Err(Error::new(
                                Code::InvalidParam,
                                format!(
                                    "{p} isn't an absolute path; the daemon has no folder of yours"
                                ),
                            )
                            .with("path", p))
                        }
                    })
                    .collect()
            };
            let opts = crate::kicad::import::Options {
                paths: abs(paths)?,
                footprints: abs(footprints)?,
                models: abs(models)?,
                spice: abs(spice)?,
                into,
                dry_run,
            };
            crate::kicad::import::import(session, &opts, expected_revision.as_deref())
        }
        Request::ImportAltium {
            paths,
            continuation,
            id,
            ..
        } if paths.len() == 1 && paths[0].to_ascii_lowercase().ends_with(".schdot") => {
            let abs = |p: &str| -> Result<std::path::PathBuf> {
                let path = std::path::PathBuf::from(p);
                if path.is_absolute() {
                    Ok(path)
                } else {
                    Err(Error::new(
                        Code::InvalidParam,
                        format!("{p} isn't an absolute path; the daemon has no folder of yours"),
                    )
                    .with("path", p))
                }
            };
            let path = abs(&paths[0])?;
            let cont = continuation.as_deref().map(abs).transpose()?;
            crate::title_cmd::import_schdot(session, &path, cont.as_deref(), id.as_deref(), None)
        }
        Request::ImportAltium {
            paths,
            mechanical,
            into,
            dry_run,
            expected_revision,
            ..
        } => {
            let paths = paths
                .into_iter()
                .map(|p| {
                    let path = std::path::PathBuf::from(&p);
                    if path.is_absolute() {
                        Ok(path)
                    } else {
                        Err(Error::new(
                            Code::InvalidParam,
                            format!(
                                "{p} isn't an absolute path; the daemon has no folder of yours"
                            ),
                        )
                        .with("path", p))
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            let mut mech = crate::altium::pcblib::Mechanical::new();
            for (n, layer) in mechanical {
                let k = n.trim().parse::<u8>().ok().filter(|k| (1..=16).contains(k));
                let ok = matches!(layer.as_str(), "courtyard" | "fab" | "edge");
                match k {
                    Some(k) if ok => {
                        mech.insert(k, layer);
                    }
                    _ => {
                        return Err(Error::new(
                            Code::InvalidParam,
                            format!(
                                "mechanical {n}={layer}: a mechanical layer is 1 to 16, named courtyard, fab or edge"
                            ),
                        )
                        .with("param", "mechanical")
                        .with("value", format!("{n}={layer}")));
                    }
                }
            }
            let opts = crate::altium::import::Options {
                paths,
                into,
                mechanical: mech,
                dry_run,
            };
            crate::altium::import::import(session, &opts, expected_revision.as_deref())
        }
        Request::FootprintShow { footprint } => {
            libcmd::footprint_show(session.project(), &footprint)
        }
        Request::FootprintScene { footprint } => {
            libcmd::footprint_scene(session.project(), &footprint)
        }
        Request::SymbolScene { symbol, theme } => {
            libcmd::symbol_scene(session.project(), &symbol, theme.unwrap_or_default())
        }
        Request::LibcompDatasheet { libcomp } => {
            libcmd::libcomp_datasheet(session.project(), &libcomp)
        }
        Request::FootprintList { library } => {
            libcmd::footprint_list(session.project(), library.as_deref())
        }
        Request::FootprintCreate {
            name,
            id,
            from,
            mount,
            height,
            ops,
            expected_revision,
        } => libcmd::footprint_create(
            session,
            &name,
            id.as_deref(),
            from.as_deref(),
            mount.as_deref(),
            height.as_deref(),
            &crate::input::values(&ops.0),
            expected_revision.as_deref(),
        ),
        Request::FootprintEdit {
            footprint,
            name,
            description,
            tags,
            mount,
            flags,
            height,
            ops,
            expected_revision,
        } => libcmd::footprint_edit(
            session,
            &footprint,
            &libcmd::FootprintFields {
                name,
                description,
                tags,
                mount,
                flags,
                height,
            },
            &crate::input::values(&ops.0),
            expected_revision.as_deref(),
        ),
        Request::FootprintDelete {
            footprint,
            expected_revision,
        } => libcmd::footprint_delete(session, &footprint, expected_revision.as_deref()),
        Request::LibcompCreate {
            name,
            id,
            fields,
            make,
            dry_run,
            expected_revision,
        } => {
            let cats = session.catalogues()?;
            match make {
                // Without --from, a dry run is every write's (ryueda 15.A):
                // the request's staging writes nothing.
                None => libcmd::libcomp_create(
                    session,
                    &name,
                    id.as_deref(),
                    &fields,
                    expected_revision.as_deref(),
                    &cats,
                ),
                Some(mut m) => {
                    m.dry_run = m.dry_run || dry_run;
                    // A model fetched without the lock (or here, in
                    // process); a failure only leaves the model out.
                    let fetched = match session.prepared.take() {
                        Some(made) => Some(made),
                        None => crate::parts::fetch_model_for(
                            session.project(),
                            &fields,
                            &m,
                            &cats,
                            job,
                        ),
                    };
                    // A cancelled fetch is the request cancelled, not an
                    // unreachable model: nothing is written.
                    if let Some(Err(e)) = &fetched
                        && e.code == Code::Cancelled
                    {
                        return Err(e.clone());
                    }
                    job.check()?;
                    let libs = crate::kicadlib::Libraries::here(cats.root.as_deref())?;
                    if !m.dry_run {
                        job.writing();
                    }
                    let mut v = libcmd::libcomp_create_made(
                        session,
                        &name,
                        id.as_deref(),
                        &fields,
                        expected_revision.as_deref(),
                        &cats,
                        &m,
                        &libs,
                    )?;
                    if let Some(Err(e)) = fetched
                        && let Some(list) = v["needs_review"].as_array_mut()
                    {
                        list.push(json!({
                            "item": "model",
                            "reason": "model_unreachable",
                            "message": e.message,
                            "error": e,
                        }));
                    }
                    Ok(v)
                }
            }
        }
        Request::LibcompEdit {
            libcomp,
            fields,
            expected_revision,
        } => {
            let cats = session.catalogues()?;
            libcmd::libcomp_edit(
                session,
                &libcomp,
                &fields,
                expected_revision.as_deref(),
                &cats,
            )
        }
        Request::LibcompShow { libcomp, .. } => libcmd::libcomp_show(session.project(), &libcomp),
        Request::LibcompSimSet {
            libcomp,
            fields,
            expected_revision,
        } => libcmd::libcomp_sim_set(session, &libcomp, &fields, expected_revision.as_deref()),
        Request::LibcompSiSet {
            libcomp,
            file,
            ports,
            expected_revision,
        } => libcmd::libcomp_si_set(
            session,
            &libcomp,
            &file,
            &ports,
            expected_revision.as_deref(),
        ),
        Request::LibcompSiClear {
            libcomp,
            expected_revision,
        } => libcmd::libcomp_si_clear(session, &libcomp, expected_revision.as_deref()),
        Request::LibcompSimClear {
            libcomp,
            expected_revision,
        } => libcmd::libcomp_sim_clear(session, &libcomp, expected_revision.as_deref()),
        Request::LibcompSimShow { libcomp, .. } => {
            libcmd::libcomp_sim_show(session.project(), &libcomp)
        }
        Request::SimModelCheck { file, library, .. } => {
            libcmd::sim_model_check(session.project(), file.as_deref(), library.as_deref())
        }
        Request::BoardSiChannelList { board, .. } => {
            crate::si::cmd::list(session.project(), &board)
        }
        Request::BoardSiChannelShow { board, channel, .. } => {
            crate::si::cmd::show(session.project(), &board, &channel)
        }
        Request::BoardSiTouchstoneCheck { file, .. } => {
            crate::si::cmd::touchstone_check(session.project(), &file)
        }
        Request::ReviewChecklistRun { design, board } => {
            crate::dreview::checklist_run(session, design.as_deref(), board.as_deref())
        }
        Request::ReviewChecklistList {} => Ok(crate::dreview::checklist_list(session.project())),
        Request::ReviewBrief {
            design,
            board,
            files,
        } => crate::dreview::brief::brief(session, design.as_deref(), board.as_deref(), files),
        Request::ReviewRecordAdd {
            design,
            board,
            id,
            expected_revision,
        } => {
            let by = caller_name(live, me);
            check_revision(
                "the project",
                &session.project().revision,
                expected_revision.as_deref(),
            )?;
            crate::dreview::record::add(
                session,
                &by,
                design.as_deref(),
                board.as_deref(),
                id.as_deref(),
            )
        }
        Request::ReviewRecordFinding {
            review,
            code,
            severity,
            refs,
            message,
            id,
            from,
            board,
            expected_revision,
        } => {
            check_revision(
                "the project",
                &session.project().revision,
                expected_revision.as_deref(),
            )?;
            crate::dreview::record::finding(
                session,
                &review,
                &crate::dreview::record::New {
                    code: code.as_deref(),
                    severity: severity.as_deref(),
                    refs: &refs,
                    message: message.as_deref(),
                    id: id.as_deref(),
                    from: from.as_deref(),
                    board: board.as_deref(),
                },
            )
        }
        Request::ReviewRecordVerdict {
            review,
            verdict,
            summary,
            expected_revision,
        } => {
            check_revision(
                "the project",
                &session.project().revision,
                expected_revision.as_deref(),
            )?;
            crate::dreview::record::verdict(session, &review, &verdict, &summary)
        }
        Request::ReviewRecordEdit {
            review,
            finding,
            code,
            severity,
            message,
            refs,
            add_refs,
            remove_refs,
            expected_revision,
        } => {
            check_revision(
                "the project",
                &session.project().revision,
                expected_revision.as_deref(),
            )?;
            crate::dreview::record::edit(
                session,
                &review,
                &finding,
                &crate::dreview::record::Edit {
                    code: code.as_deref(),
                    severity: severity.as_deref(),
                    message: message.as_deref(),
                    refs: refs.as_deref(),
                    add_refs: &add_refs,
                    remove_refs: &remove_refs,
                },
            )
        }
        Request::ReviewRecordClose {
            review,
            finding,
            waive,
            reason,
            expected_revision,
        } => {
            check_revision(
                "the project",
                &session.project().revision,
                expected_revision.as_deref(),
            )?;
            let status = if waive {
                crate::dreview::record::Status::Waived
            } else {
                crate::dreview::record::Status::Resolved
            };
            crate::dreview::record::close(session, &review, &finding, status, reason.as_deref())
        }
        Request::ReviewRecordList {} => {
            let reads = crate::dreview::record::reads(session, None);
            Ok(crate::dreview::record::list(session.project(), &reads))
        }
        Request::CommentList {
            open,
            kind,
            by,
            reference,
        } => crate::comment::list(
            session,
            &crate::comment::Filter {
                open,
                kind,
                by: by.as_deref(),
                reference: reference.as_deref(),
            },
        ),
        Request::CommentShow { comment } => crate::comment::show(session, &comment),
        Request::CommentReply { comment, text, .. } => {
            let by = caller_by(live.as_deref_mut(), me);
            crate::comment::reply(session, by, &comment, &text)
        }
        Request::CommentClaim { comment, .. } => {
            let by = caller_by(live.as_deref_mut(), me);
            crate::comment::claim(session, by, &comment)
        }
        Request::CommentResolve {
            comment,
            note,
            activity,
            commit,
            verdict,
            evidence,
            ..
        } => {
            let by = caller_by(live.as_deref_mut(), me);
            crate::comment::close(
                session,
                by,
                &comment,
                crate::comment::Status::Resolved,
                crate::comment::Settle {
                    note: note.as_deref(),
                    activity,
                    commit: commit.as_deref(),
                    verdict,
                    evidence: evidence.as_deref(),
                },
            )
        }
        Request::CommentReject { comment, note, .. } => {
            let by = caller_by(live.as_deref_mut(), me);
            crate::comment::close(
                session,
                by,
                &comment,
                crate::comment::Status::Rejected,
                crate::comment::Settle {
                    note: Some(&note),
                    ..Default::default()
                },
            )
        }
        Request::CommentReopen { comment, .. } => crate::comment::reopen(session, &comment),
        Request::CommentEdit {
            comment,
            text,
            confirm,
            pins,
            ..
        } => {
            let by = caller_by(live.as_deref_mut(), me);
            crate::comment::edit(
                session,
                by,
                &comment,
                text.as_deref(),
                confirm.as_deref(),
                pins.as_deref(),
            )
        }
        Request::CommentDelete { comment, .. } => {
            let by = caller_by(live.as_deref_mut(), me);
            crate::comment::delete(session, by, &comment)
        }
        Request::ReviewRecordShow { review } => {
            let reads = crate::dreview::record::reads(session, None);
            crate::dreview::record::show(session.project(), &review, &reads)
        }
        Request::BoardPiRun { board, rail, files } => {
            crate::board::picmd::run(session, &board, rail.as_deref(), files)
        }
        Request::BoardSiRun {
            board,
            channel,
            files,
        } => crate::si::cmd::run(session, &board, channel.as_deref(), files),
        Request::BoardSiChannelAdd {
            board,
            net,
            pair,
            from,
            to,
            from_model,
            to_model,
            from_termination,
            to_termination,
            band,
            limits,
            drive,
            all_controlled,
            id,
            expected_revision,
        } => crate::si::cmd::add(
            session,
            &board,
            id.as_deref(),
            &crate::si::cmd::Fields {
                net,
                pair,
                from: (!from.is_empty()).then_some(from),
                to: (!to.is_empty()).then_some(to),
                from_model: Some(from_model),
                to_model: Some(to_model),
                from_termination,
                to_termination,
                band: band.map(|b| serde_json::to_value(b).expect("inputs serialize")),
                limits: limits.map(|l| serde_json::to_value(l).expect("inputs serialize")),
                drive: drive.map(|d| serde_json::to_value(d).expect("inputs serialize")),
            },
            all_controlled,
            expected_revision.as_deref(),
        ),
        Request::BoardSiChannelEdit {
            board,
            channel,
            net,
            pair,
            from,
            to,
            from_model,
            to_model,
            from_termination,
            to_termination,
            band,
            limits,
            drive,
            expected_revision,
        } => crate::si::cmd::edit(
            session,
            &board,
            &channel,
            &crate::si::cmd::Fields {
                net,
                pair,
                from: (!from.is_empty()).then_some(from),
                to: (!to.is_empty()).then_some(to),
                from_model,
                to_model,
                from_termination,
                to_termination,
                band: band.map(|b| serde_json::to_value(b).expect("inputs serialize")),
                limits: limits.map(|l| serde_json::to_value(l).expect("inputs serialize")),
                drive: drive.map(|d| serde_json::to_value(d).expect("inputs serialize")),
            },
            expected_revision.as_deref(),
        ),
        Request::BoardSiChannelDelete {
            board,
            channels,
            expected_revision,
        } => crate::si::cmd::delete(session, &board, &channels, expected_revision.as_deref()),
        Request::SimList { .. } => Ok(crate::sim::benchcmd::list(session.project())),
        Request::SimShow { sim, .. } => crate::sim::benchcmd::show(session.project(), &sim),
        Request::SimNets { design, scope, .. } => {
            crate::sim::nets::nets(session.project(), design.as_deref(), scope.as_deref())
        }
        Request::SimRun {
            sim,
            brief,
            files,
            suggest,
        } => {
            let ask = crate::sim::run::Ask {
                brief,
                files,
                suggest,
            };
            let (v, cached) = crate::sim::run::run(session, &sim, ask, job)?;
            if let Some(l) = live {
                publish_sim(l, me, &v, cached);
            }
            Ok(v)
        }
        Request::SimNetlist { sim, .. } => {
            crate::sim::run::netlist(session.project(), session.root(), &sim)
        }
        Request::SimCreate {
            name,
            design,
            ground,
            scope,
            id,
            ops,
            expected_revision,
        } => crate::sim::benchcmd::create(
            session,
            &crate::sim::benchcmd::Create {
                name: &name,
                design: design.as_deref(),
                ground: &ground,
                scope: scope.as_deref(),
                id: id.as_deref(),
                ops: &crate::input::values(&ops.0),
            },
            expected_revision.as_deref(),
        ),
        Request::SimEdit {
            sim,
            name,
            ops,
            expected_revision,
        } => crate::sim::benchcmd::edit(
            session,
            &sim,
            name.as_deref(),
            &crate::input::values(&ops.0),
            expected_revision.as_deref(),
        ),
        Request::SimDelete {
            sim,
            expected_revision,
        } => crate::sim::benchcmd::delete(session, &sim, expected_revision.as_deref()),
        Request::LibcompList { library } => {
            libcmd::libcomp_list(session.project(), library.as_deref())
        }
        Request::PartsSync { source } => match session.prepared.take() {
            Some(made) => made,
            None => crate::parts::sync(&source, job),
        },
        Request::PartsShow {
            key,
            refresh,
            offline,
        } => match session.prepared.take() {
            Some(made) => made,
            None => {
                let cats = session.catalogues()?;
                let pl = crate::parts::show_plan(session.project(), &key, refresh, offline, &cats)?;
                crate::parts::show_finish(pl, &cats, job)
            }
        },
        Request::ReleasePropose {
            parts,
            all,
            note,
            expected_revision,
            dry_run,
        } => {
            let who = caller_name(live, me);
            crate::pdm::release::propose(
                session,
                &who,
                &parts,
                all,
                note,
                expected_revision.as_deref(),
                dry_run,
            )
        }
        Request::ReleaseObsolete {
            part,
            label,
            note,
            expected_revision,
        } => {
            let who = caller_name(live, me);
            crate::pdm::release::obsolete(
                session,
                &who,
                &part,
                &label,
                note,
                expected_revision.as_deref(),
            )
        }
        Request::ReleaseList { part } => crate::pdm::release::list(session, part.as_deref()),
        Request::ReleaseCheck { results } => crate::pdm::release::check(session, results),
        Request::ReleasePackage { .. } => Err(Error::new(
            Code::Internal,
            "release.package answers with bytes",
        )),
        Request::ReleasePackageVerify { file, rebuild } => {
            crate::pdm::package::verify(session, &file, rebuild, job)
        }
        Request::ReleaseSync {} => crate::pdm::release::sync(session),
        Request::PdmInit {} => crate::pdm::cmd::init(session),
        Request::PdmNewId { expected_revision } => {
            crate::pdm::cmd::new_id(session, expected_revision.as_deref())
        }
        Request::PdmConfig {} => crate::pdm::cmd::config(session),
        Request::PdmConfigure {
            revisions,
            release_branch,
            pattern,
            properties,
            approvals,
            bump,
            force,
            expected_revision,
        } => crate::pdm::cmd::configure(
            session,
            crate::pdm::cmd::Change {
                revisions,
                release_branch,
                pattern,
                properties: properties
                    .into_iter()
                    .map(|(k, d)| {
                        (
                            k,
                            serde_json::to_value(d).expect("a declaration serializes"),
                        )
                    })
                    .collect(),
                approvals,
                bump,
                force,
            },
            expected_revision.as_deref(),
        ),
        Request::PropsGet { part } => crate::pdm::cmd::get(session, &part),
        Request::PropsSet {
            part,
            properties,
            expected_revision,
        } => crate::pdm::cmd::set(session, &part, properties, expected_revision.as_deref()),
        Request::PartsConfigure {
            assembly,
            build_quantity,
            sources,
            severity,
            expected_revision,
        } => crate::sourcing::configure(
            session,
            assembly.as_ref(),
            build_quantity.as_ref(),
            sources.as_deref(),
            &severity,
            expected_revision.as_deref(),
        ),
        Request::PartsRefresh { force } => match session.prepared.take() {
            Some(made) => made,
            None => {
                let cats = session.catalogues()?;
                let names = crate::parts::catalogues_placed(session.project());
                let wanted = crate::parts::offers_placed_live(session.project(), &cats, force);
                crate::parts::refresh_all(&names, &wanted, &cats, force, job)
            }
        },
        Request::PartsSources {} => {
            let cats = session.catalogues()?;
            crate::parts::sources(session.project(), &cats)
        }
        Request::PartsSearch { search } => match session.prepared.take() {
            Some(made) => made,
            None => {
                let cats = session.catalogues()?;
                let pl = crate::parts::plan(session.project(), &search, &cats)?;
                crate::parts::finish(pl, &cats, job)
            }
        },
        Request::LibcompDelete {
            libcomp,
            expected_revision,
        } => libcmd::libcomp_delete(session, &libcomp, expected_revision.as_deref()),
        Request::SymbolDelete {
            symbol,
            expected_revision,
        } => libcmd::symbol_delete(session, &symbol, expected_revision.as_deref()),
        Request::RailAdd {
            name,
            id,
            intent,
            expected_revision,
        } => topcmd::rail_add(
            session,
            &name,
            id.as_deref(),
            &intent,
            expected_revision.as_deref(),
        ),
        Request::RailEdit {
            rail,
            name,
            intent,
            id,
            expected_revision,
        } => topcmd::rail_edit(
            session,
            &rail,
            name.as_deref(),
            &intent,
            id.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::RailDelete {
            rail,
            reassign,
            expected_revision,
        } => topcmd::rail_delete(
            session,
            &rail,
            reassign.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::Annotate {
            design,
            order,
            reset,
            dry_run,
            expected_revision,
        } => crate::annotate::annotate(
            session,
            design.as_deref(),
            order.unwrap_or_default(),
            reset.unwrap_or_default(),
            dry_run,
            expected_revision.as_deref(),
        ),
        Request::AnnotateLock {
            design,
            refs,
            expected_revision,
        } => crate::annotate::lock(
            session,
            design.as_deref(),
            &refs,
            true,
            expected_revision.as_deref(),
        ),
        Request::AnnotateUnlock {
            design,
            refs,
            expected_revision,
        } => crate::annotate::lock(
            session,
            design.as_deref(),
            &refs,
            false,
            expected_revision.as_deref(),
        ),
        Request::Tag {
            target,
            block,
            add,
            remove,
            expected_revision,
        } => crate::partcmd::tag(
            session,
            &target,
            block.as_deref(),
            &add,
            &remove,
            expected_revision.as_deref(),
        ),
        Request::RailList {} => Ok(topcmd::rail_list(session.project())),
        Request::ClassAdd {
            name,
            id,
            description,
            expected_revision,
        } => topcmd::class_add(
            session,
            &name,
            id.as_deref(),
            description.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::ClassEdit {
            class,
            name,
            description,
            expected_revision,
        } => topcmd::class_edit(
            session,
            &class,
            name.as_deref(),
            description.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::ClassDelete {
            class,
            expected_revision,
        } => topcmd::class_delete(session, &class, expected_revision.as_deref()),
        Request::ClassList { members } => Ok(topcmd::class_list(session.project(), members)),
        Request::DesignCreate {
            name,
            root,
            id,
            expected_revision,
        } => topcmd::design_create(
            session,
            &name,
            &root,
            id.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::DesignEdit {
            design,
            name,
            root,
            expected_revision,
        } => topcmd::design_edit(
            session,
            &design,
            name.as_deref(),
            root.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::DesignDelete {
            design,
            expected_revision,
        } => topcmd::design_delete(session, &design, expected_revision.as_deref()),
        Request::DesignList {} => Ok(topcmd::design_list(session.project())),
        Request::PresetList {} => Ok(crate::board::presetcmd::list(session.project())),
        Request::PresetShow { name } => crate::board::presetcmd::show(session.project(), &name),
        Request::PresetStackups { name } => {
            crate::board::presetcmd::stackups(session.project(), &name)
        }
        Request::PresetCreate {
            name,
            from,
            expected_revision,
        } => crate::board::presetcmd::create(session, &name, &from, expected_revision.as_deref()),
        Request::PresetEdit {
            name,
            set,
            expected_revision,
        } => crate::board::presetcmd::edit(session, &name, &set, expected_revision.as_deref()),
        Request::PresetDelete {
            name,
            expected_revision,
        } => crate::board::presetcmd::delete(session, &name, expected_revision.as_deref()),
        Request::BoardCreate {
            name,
            design,
            rect,
            outline,
            envelope,
            layers,
            preset,
            id,
            expected_revision,
        } => crate::board::cmd::create(
            session,
            &name,
            &design,
            rect.as_ref(),
            outline
                .map(|o| serde_json::to_value(o).expect("inputs serialize"))
                .as_ref(),
            envelope.as_deref(),
            layers,
            preset.as_deref(),
            id.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::BoardEnvelopeApply {
            board,
            file,
            check,
            expected_revision,
            ..
        } => crate::board::envelope::apply(
            session,
            &board,
            &file,
            check,
            expected_revision.as_deref(),
        ),
        Request::BoardEnvelopeDetach {
            board,
            expected_revision,
            ..
        } => crate::board::envelope::detach(session, &board, expected_revision.as_deref()),
        Request::BoardEdit {
            board,
            name,
            outline,
            cutouts,
            layers,
            stackup,
            preset,
            expected_revision,
        } => crate::board::cmd::edit(
            session,
            &board,
            name.as_deref(),
            outline
                .map(|o| serde_json::to_value(o).expect("inputs serialize"))
                .as_ref(),
            cutouts
                .map(|c| serde_json::to_value(c).expect("inputs serialize"))
                .as_ref(),
            layers,
            stackup
                .map(|s| serde_json::to_value(s).expect("inputs serialize"))
                .as_ref(),
            preset.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::BoardDelete {
            board,
            expected_revision,
        } => crate::board::cmd::delete(session, &board, expected_revision.as_deref()),
        Request::BoardPlace {
            board,
            r#ref,
            at,
            rotation,
            side,
            near,
            edge,
            within,
            hold_side,
            unconstrain,
            group,
            ungroup,
            ref_at,
            ref_at_board,
            ref_rotation,
            ref_hide,
            ref_show,
            ref_mirror,
            ops,
            prefer,
            expected_revision,
        } => {
            let mut one = json!({
                "ref": r#ref, "at": at, "rotation": rotation, "side": side,
                "near": near, "edge": edge, "within": within, "hold_side": hold_side,
                "unconstrain": unconstrain, "group": group, "ungroup": ungroup,
                "ref_at": ref_at, "ref_at_board": ref_at_board, "ref_rotation": ref_rotation,
                "ref_hide": ref_hide, "ref_show": ref_show,
            });
            if let Some(m) = ref_mirror {
                one["ref_mirror"] = json!(m);
            }
            let asks = if ops.is_none() && r#ref.is_none() {
                Vec::new()
            } else {
                crate::board::route::asks(crate::board::asks::list(ops), one)?
            };
            crate::board::cmd::place(session, &board, asks, expected_revision.as_deref(), prefer)
        }
        Request::BoardUnplace {
            board,
            r#ref,
            expected_revision,
        } => crate::board::cmd::unplace(session, &board, &r#ref, expected_revision.as_deref()),
        Request::BoardRoute {
            board,
            ask,
            expected_revision,
            ..
        } => crate::board::routecmd::route(
            session,
            &board,
            &serde_json::to_value(&ask.0).expect("inputs serialize"),
            expected_revision.as_deref(),
        ),
        Request::BoardTune {
            board,
            ask,
            expected_revision,
            ..
        } => crate::board::tunecmd::tune(session, &board, &ask, expected_revision.as_deref()),
        Request::BoardLanes {
            board,
            ask,
            expected_revision,
            ..
        } => crate::board::lanecmd::lanes(
            session,
            &board,
            &serde_json::to_value(&ask.0).expect("inputs serialize"),
            expected_revision.as_deref(),
        ),
        Request::BoardPair {
            board,
            ask,
            expected_revision,
            ..
        } => crate::board::paircmd::pair(
            session,
            &board,
            &serde_json::to_value(&ask.0).expect("inputs serialize"),
            expected_revision.as_deref(),
        ),
        Request::BoardTrackDrag {
            board,
            ask,
            expected_revision,
            ..
        } => crate::board::routecmd::drag(session, &board, &ask, expected_revision.as_deref()),
        Request::BoardViaMove {
            board,
            ask,
            expected_revision,
            ..
        } => crate::board::routecmd::via_move(session, &board, &ask, expected_revision.as_deref()),
        Request::BoardTrackAdd {
            board,
            net,
            layer,
            width,
            path,
            id,
            ops,
            expected_revision,
        } => {
            let one = json!({"net": net, "layer": layer, "width": width, "path": path, "id": id});
            crate::board::route::track_add(
                session,
                &board,
                crate::board::route::asks(crate::board::asks::list(ops), one)?,
                expected_revision.as_deref(),
            )
        }
        Request::BoardTrackEdit {
            board,
            track,
            net,
            layer,
            width,
            path,
            lock,
            expected_revision,
        } => {
            let path = path.map(|p| serde_json::to_value(p).expect("inputs serialize"));
            crate::board::route::track_edit(
                session,
                &board,
                &track,
                net.as_deref(),
                layer.as_deref(),
                width.as_deref(),
                path.as_ref(),
                lock,
                expected_revision.as_deref(),
            )
        }
        Request::BoardSwap {
            board,
            reference,
            of,
            footprint,
            expected_revision,
        } => crate::board::unroute::swap(
            session,
            &board,
            &reference,
            of.as_deref(),
            footprint.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::BoardFanout {
            board,
            parts,
            nets,
            classes,
            layer,
            via_in_pad,
            id,
            expected_revision,
        } => crate::board::fanoutcmd::fanout(
            session,
            &board,
            &serde_json::json!({"parts": parts, "nets": nets, "classes": classes,
                                "layer": layer, "via_in_pad": via_in_pad, "id": id}),
            expected_revision.as_deref(),
        ),
        Request::BoardUnroute {
            board,
            what,
            nets,
            expected_revision,
        } => crate::board::unroute::unroute(
            session,
            &board,
            &what,
            &nets,
            expected_revision.as_deref(),
        ),
        Request::BoardTrackDelete {
            board,
            tracks,
            expected_revision,
        } => crate::board::route::track_delete(
            session,
            &board,
            &tracks,
            expected_revision.as_deref(),
        ),
        Request::BoardViaAdd {
            board,
            net,
            at,
            drill,
            diameter,
            from,
            to,
            id,
            diameter_on,
            unused,
            via_style,
            backdrill,
            backdrill_drill,
            ops,
            expected_revision,
        } => {
            let one = json!({"net": net, "at": at, "drill": drill, "diameter": diameter, "from": from, "to": to, "id": id, "diameter_on": (!diameter_on.is_empty()).then_some(diameter_on), "unused": unused, "via_style": via_style, "backdrill": backdrill, "backdrill_drill": backdrill_drill});
            crate::board::route::via_add(
                session,
                &board,
                crate::board::route::asks(crate::board::asks::list(ops), one)?,
                expected_revision.as_deref(),
            )
        }
        Request::BoardViaEdit {
            board,
            via,
            net,
            lock,
            diameter_on,
            unused,
            backdrill,
            backdrill_drill,
            no_backdrill,
            expected_revision,
        } => crate::board::route::via_edit(
            session,
            &board,
            &via,
            net.as_deref(),
            lock,
            &diameter_on,
            unused.as_deref(),
            crate::board::route::Backdrilling::of(
                backdrill.as_deref(),
                backdrill_drill.map(|d| json!(d)).as_ref(),
                no_backdrill,
            )?,
            expected_revision.as_deref(),
        ),
        Request::BoardViaDelete {
            board,
            vias,
            expected_revision,
        } => crate::board::route::via_delete(session, &board, &vias, expected_revision.as_deref()),
        Request::BoardHoleAdd {
            board,
            at,
            drill,
            plated,
            pad,
            net,
            unused,
            tented,
            id,
            ops,
            expected_revision,
        } => {
            let one = json!({"at": at, "drill": drill, "plated": plated, "pad": pad, "net": net, "unused": unused, "tented": tented, "id": id});
            crate::board::route::hole_add(
                session,
                &board,
                crate::board::route::asks(crate::board::asks::list(ops), one)?,
                expected_revision.as_deref(),
            )
        }
        Request::BoardHoleDelete {
            board,
            holes,
            expected_revision,
        } => {
            crate::board::route::hole_delete(session, &board, &holes, expected_revision.as_deref())
        }
        Request::BoardDrc {
            board, codes, si, ..
        } => crate::board::cmd::drc(session, &board, &codes, si),
        Request::BoardLint {
            board,
            region,
            codes,
            explain,
            reference,
            brief,
        } => crate::board::lint::cmd::lint(
            session,
            &board,
            region.as_deref(),
            &codes,
            explain.as_deref(),
            reference.as_deref(),
            brief,
        ),
        Request::BoardLintConfigure {
            board,
            weights,
            severity,
            params,
            normalise_per,
            layer,
            id,
            scope,
            priority,
            label,
            remove,
            mandatory,
            expected_revision,
        } => {
            use crate::board::lint::cmd::{Change, Scoped, configure};
            if id.is_none() && (scope.is_some() || priority.is_some() || label.is_some()) {
                return Err(Error::new(
                    Code::InvalidParam,
                    "a scoped preference needs an ID: give one with its scope",
                )
                .with("param", "id"));
            }
            configure(
                session,
                // None for the project's or the organisation's.
                board.0.as_deref().unwrap_or_default(),
                layer.layer(),
                Change {
                    weights: Some(&weights),
                    severity: Some(&severity),
                    params: Some(&params),
                    normalise_per: normalise_per.as_ref(),
                    mandatory: Some(&mandatory),
                    scoped: id.as_deref().map(|id| Scoped {
                        id,
                        scope: scope.as_ref(),
                        priority,
                        label: label.as_deref(),
                    }),
                    remove: &remove,
                },
                expected_revision.as_deref(),
            )
        }
        Request::BoardStatus { board } => crate::board::cmd::status(session, &board),
        Request::BoardRulesShow { board, builtin } => {
            crate::board::rulecmd::show(session.project(), &board, builtin)
        }
        Request::BoardRulesSet {
            board,
            class,
            set,
            expected_revision,
        } => crate::board::rulecmd::set(
            session,
            &board,
            class.as_deref(),
            &set,
            false,
            expected_revision.as_deref(),
        ),
        Request::BoardRulesUnset {
            board,
            class,
            keys,
            expected_revision,
        } => crate::board::rulecmd::set(
            session,
            &board,
            class.as_deref(),
            &keys,
            true,
            expected_revision.as_deref(),
        ),
        Request::BoardRulesAdd {
            board,
            id,
            scope,
            scope2,
            priority,
            label,
            set,
            expected_revision,
        } => crate::board::rulecmd::add(
            session,
            &board,
            &id,
            &serde_json::to_value(&scope).expect("inputs serialize"),
            scope2
                .map(|q| serde_json::to_value(q).expect("inputs serialize"))
                .as_ref(),
            priority,
            label.as_deref(),
            &set,
            expected_revision.as_deref(),
        ),
        Request::BoardRulesEdit {
            board,
            id,
            scope,
            scope2,
            no_scope2,
            priority,
            label,
            set,
            unset,
            expected_revision,
        } => crate::board::rulecmd::edit(
            session,
            &board,
            &id,
            scope
                .map(|q| serde_json::to_value(q).expect("inputs serialize"))
                .as_ref(),
            scope2
                .map(|q| serde_json::to_value(q).expect("inputs serialize"))
                .as_ref(),
            no_scope2,
            priority,
            label.as_deref(),
            &set,
            &unset,
            expected_revision.as_deref(),
        ),
        Request::BoardRulesRemove {
            board,
            ids,
            expected_revision,
        } => crate::board::rulecmd::remove(session, &board, &ids, expected_revision.as_deref()),
        Request::BoardRulesSeverity {
            board,
            set,
            expected_revision,
        } => crate::board::rulecmd::severity(session, &board, &set, expected_revision.as_deref()),
        Request::BoardRulesKinds { only } => Ok(crate::board::kinds::json(only.as_deref())),
        Request::BoardRulesExplain { board, refs } => {
            crate::board::rulecmd::explain(session, &board, &refs)
        }
        Request::BoardRatsnest {
            board,
            net,
            nets,
            reference,
        } => {
            let all: Vec<String> = net.into_iter().chain(nets).collect();
            crate::board::cmd::ratsnest(session, &board, &all, reference.as_deref())
        }
        Request::BoardLength { board, net, class } => {
            crate::board::lengthcmd::length(session, &board, net.as_deref(), class.as_deref())
        }
        Request::BoardStackup { board, stackup } => {
            crate::board::stackupcmd::show(session, &board, stackup.as_ref())
        }
        Request::BoardImpedance { board, ask } => {
            crate::board::zcmd::impedance(session, &board, &ask)
        }
        Request::BoardMeasure { board, a, b, layer } => {
            crate::board::cmd::measure(session, &board, &a, &b, layer.as_deref())
        }
        Request::BoardNear {
            board,
            at,
            within,
            kinds,
            layers,
            nets,
        } => crate::board::cmd::near(session, &board, &at, &within, &kinds, &layers, &nets),
        Request::BoardFindSite { board, ask } => {
            crate::board::sitecmd::find_site(session, &board, &ask)
        }
        Request::BoardDescribe { board, refs, nets } => {
            crate::board::cmd::describe(session, &board, &refs, &nets)
        }
        Request::BoardOverlaps { board, kind, layer } => {
            crate::board::cmd::overlaps(session, &board, &kind, layer.as_deref())
        }
        Request::BoardTextAdd {
            board,
            layer,
            at,
            text,
            size,
            thickness,
            rotation,
            mirror,
            justify,
            id,
            expected_revision,
        } => {
            let unit = session.project().manifest.default_unit;
            let s = crate::coord::nm(&json!(size.unwrap_or_else(|| "1mm".into())), unit)?;
            let t = match thickness {
                Some(t) => crate::coord::nm(&json!(t), unit)?,
                None => (s / 7).max(100_000),
            };
            let mut op = json!({
                "layer": layer, "type": "text", "text": text, "at": at,
                "rotation": rotation.unwrap_or_else(|| "0".into()),
                "size_nm": [s, s], "thickness_nm": t, "id": id,
            });
            if let Some(m) = mirror {
                op["mirrored"] = json!(m);
            }
            if let Some(j) = justify {
                op["justify"] = json!(j);
            }
            crate::board::drawcmd::add(session, &board, vec![op], expected_revision.as_deref())
        }
        Request::BoardDocumentCreate {
            board,
            kind,
            name,
            size,
            orientation,
            standard,
            id,
            expected_revision,
        } => crate::board::document::cmd::create(
            session,
            &board,
            &crate::board::document::cmd::CreateAsk {
                kind: &kind,
                name: name.as_deref(),
                size: size.as_deref(),
                orientation: orientation.as_deref(),
                standard: standard.as_deref(),
                id: id.as_deref(),
            },
            expected_revision.as_deref(),
        ),
        Request::BoardDocumentList { board } => crate::board::document::cmd::list(session, &board),
        Request::BoardDocumentShow {
            board,
            document,
            items,
        } => crate::board::document::cmd::show(session, &board, &document, items),
        Request::BoardDocumentDescribe { board, document } => {
            crate::board::document::cmd::describe(session, &board, &document)
        }
        Request::BoardDocumentLint {
            board,
            document,
            explain,
        } => match explain {
            Some(code) => crate::lint::get(session.project(), Some(&code)),
            None => crate::board::document::cmd::lint(session, &board, document.as_deref()),
        },
        Request::BoardDocumentEdit {
            board,
            document,
            ops,
            expected_revision,
        } => {
            let ops = crate::board::route::asks(Some(ops), Value::Null)?;
            crate::board::document::cmd::edit(
                session,
                &board,
                &document,
                &ops,
                expected_revision.as_deref(),
            )
        }
        Request::BoardDocumentLayout {
            board,
            document,
            expected_revision,
        } => crate::board::document::cmd::layout_cmd(
            session,
            &board,
            &document,
            false,
            expected_revision.as_deref(),
        ),
        Request::BoardDocumentDelete {
            board,
            documents,
            expected_revision,
        } => crate::board::document::cmd::delete(
            session,
            &board,
            &documents,
            expected_revision.as_deref(),
        ),
        Request::BoardDocumentRename {
            board,
            document,
            to,
            expected_revision,
        } => crate::board::document::cmd::rename(
            session,
            &board,
            &document,
            &to,
            expected_revision.as_deref(),
        ),
        Request::BoardDrawingAdd {
            board,
            ops,
            expected_revision,
        } => crate::board::drawcmd::add(
            session,
            &board,
            crate::board::route::asks(crate::board::asks::list(Some(ops)), Value::Null)?,
            expected_revision.as_deref(),
        ),
        Request::BoardDrawingEdit {
            board,
            drawing,
            ops,
            expected_revision,
        } => crate::board::drawcmd::edit(
            session,
            &board,
            &drawing,
            &serde_json::to_value(&ops.0).expect("inputs serialize"),
            expected_revision.as_deref(),
        ),
        Request::BoardDrawingDelete {
            board,
            drawings,
            expected_revision,
        } => {
            crate::board::drawcmd::delete(session, &board, &drawings, expected_revision.as_deref())
        }
        Request::BoardKeepoutAdd {
            board,
            contour,
            rect,
            layer,
            keep,
            max_height,
            side,
            id,
            ops,
            expected_revision,
        } => {
            let one = json!({"contour": contour, "rect": rect, "layer": layer, "keep": keep,
                             "max_height": max_height, "side": side, "id": id});
            crate::board::keepcmd::add(
                session,
                &board,
                crate::board::route::asks(crate::board::asks::list(ops), one)?,
                expected_revision.as_deref(),
            )
        }
        Request::BoardKeepoutEdit {
            board,
            keepout,
            contour,
            rect,
            layer,
            keep,
            max_height,
            side,
            expected_revision,
        } => {
            let a = json!({"contour": contour, "rect": rect, "layer": layer, "keep": keep,
                           "max_height": max_height, "side": side});
            crate::board::keepcmd::edit(session, &board, &keepout, &a, expected_revision.as_deref())
        }
        Request::BoardKeepoutDelete {
            board,
            keepouts,
            expected_revision,
        } => {
            crate::board::keepcmd::delete(session, &board, &keepouts, expected_revision.as_deref())
        }
        Request::BoardRoomAdd {
            board,
            contour,
            rect,
            parts,
            sides,
            strict,
            id,
            ops,
            expected_revision,
        } => {
            let sides = (!sides.is_empty()).then(|| json!(sides));
            let one = json!({"contour": contour, "rect": rect, "parts": parts,
                             "sides": sides, "strict": strict, "id": id});
            crate::board::roomcmd::add(
                session,
                &board,
                crate::board::route::asks(ops, one)?,
                expected_revision.as_deref(),
            )
        }
        Request::BoardRoomEdit {
            board,
            room,
            contour,
            rect,
            parts,
            sides,
            strict,
            expected_revision,
        } => {
            let sides = (!sides.is_empty()).then(|| json!(sides));
            let a = json!({"contour": contour, "rect": rect, "parts": parts,
                           "sides": sides, "strict": strict});
            crate::board::roomcmd::edit(session, &board, &room, &a, expected_revision.as_deref())
        }
        Request::BoardRoomDelete {
            board,
            rooms,
            expected_revision,
        } => crate::board::roomcmd::delete(session, &board, &rooms, expected_revision.as_deref()),
        Request::BoardPourAdd {
            board,
            net,
            layer,
            whole,
            rect,
            contour,
            priority,
            clearance,
            min_width,
            connect,
            thermal_gap,
            thermal_spoke,
            spokes,
            spoke_angle,
            islands,
            id,
            ops,
            expected_revision,
        } => {
            let one = json!({"net": net, "layer": layer, "whole": whole, "rect": rect, "contour": contour,
                "priority": priority, "clearance": clearance, "min_width": min_width, "connect": connect,
                "thermal_gap": thermal_gap, "thermal_spoke": thermal_spoke, "spokes": spokes, "spoke_angle": spoke_angle, "islands": islands, "id": id});
            crate::board::pourcmd::add(
                session,
                &board,
                crate::board::route::asks(crate::board::asks::list(ops), one)?,
                expected_revision.as_deref(),
            )
        }
        Request::BoardPourEdit {
            board,
            pour,
            net,
            layer,
            whole,
            rect,
            contour,
            cutouts,
            priority,
            clearance,
            min_width,
            connect,
            thermal_gap,
            thermal_spoke,
            spokes,
            spoke_angle,
            islands,
            expected_revision,
        } => {
            let a = json!({"net": net, "layer": layer, "whole": whole, "rect": rect, "contour": contour, "cutouts": cutouts,
                "priority": priority, "clearance": clearance, "min_width": min_width, "connect": connect,
                "thermal_gap": thermal_gap, "thermal_spoke": thermal_spoke, "spokes": spokes, "spoke_angle": spoke_angle, "islands": islands});
            crate::board::pourcmd::edit(session, &board, &pour, &a, expected_revision.as_deref())
        }
        Request::BoardPourDelete {
            board,
            pours,
            expected_revision,
        } => crate::board::pourcmd::delete(session, &board, &pours, expected_revision.as_deref()),
        Request::BoardGroupList { board } => crate::board::group::list(session.project(), &board),
        Request::BoardGroupMove {
            board,
            group,
            by,
            rotate,
            about,
            expected_revision,
        } => {
            let unit = session.project().manifest.default_unit;
            let m = match (by, rotate) {
                (Some(d), None) => {
                    crate::board::group::Move::By(crate::coord::point(&json!(d), unit)?)
                }
                (None, Some(a)) => {
                    crate::board::group::Move::Rotate(crate::coord::mdeg(&json!(a))?)
                }
                _ => {
                    return Err(crate::error::Error::new(
                        crate::error::Code::InvalidParam,
                        "give --by DX,DY or --rotate A",
                    )
                    .with("param", "by"));
                }
            };
            crate::board::group::apply(
                session,
                &board,
                &group,
                m,
                about.map(|a| json!(a)).as_ref(),
                expected_revision.as_deref(),
            )
        }
        Request::BoardGroupFlip {
            board,
            group,
            expected_revision,
        } => crate::board::group::apply(
            session,
            &board,
            &group,
            crate::board::group::Move::Flip,
            None,
            expected_revision.as_deref(),
        ),
        Request::BoardWaive {
            board,
            finding,
            reason,
            remove,
            expected_revision,
        } => {
            let by = caller_name(live, me);
            crate::board::rulecmd::waive(
                session,
                &board,
                &finding,
                reason.as_deref(),
                remove,
                &by,
                expected_revision.as_deref(),
            )
        }
        Request::BoardWaiveImport {
            board,
            import,
            codes,
            expected_revision,
        } => {
            let by = caller_name(live, me);
            crate::board::rulecmd::waive_import(
                session,
                &board,
                &import,
                &codes,
                &by,
                expected_revision.as_deref(),
            )
        }
        Request::BoardModel3d { board, since, wait } => {
            crate::board::model3d::run(session, &board, since.as_deref(), wait)
        }
        Request::BoardMcad { board, vias, check } => crate::board::mcad::run(
            session,
            &board,
            vias,
            check.as_deref(),
            env!("CARGO_PKG_VERSION"),
        ),
        Request::BoardList { .. } => Ok(crate::board::cmd::list(session.project())),
        Request::BoardShow {
            board,
            pads,
            pours,
            tracks,
            vias,
            at,
            net,
            near,
            ..
        } => crate::board::cmd::show(
            session.project(),
            &board,
            pads,
            pours,
            tracks,
            vias,
            &crate::board::cmd::TrackFilter {
                at: at.as_deref(),
                net: net.as_deref(),
                near: near.as_deref(),
            },
        ),
        Request::BlockCreate {
            name,
            id,
            description,
            expected_revision,
        } => topcmd::block_create(
            session,
            &name,
            id.as_deref(),
            description.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::BlockEdit {
            block,
            name,
            description,
            ports,
            buses,
            harnesses,
            properties,
            expected_revision,
        } => topcmd::block_edit(
            session,
            &block,
            topcmd::BlockChanges {
                name: name.as_deref(),
                description: description.as_deref(),
                ports: &ports,
                buses: &buses,
                harnesses: &harnesses,
                properties: &properties,
            },
            expected_revision.as_deref(),
        ),
        Request::BlockShow { block, .. } => topcmd::block_show(session.project(), &block),
        Request::BlockList {} => Ok(topcmd::block_list(session.project())),
        Request::BlockDelete {
            block,
            expected_revision,
        } => topcmd::block_delete(session, &block, expected_revision.as_deref()),
        Request::ComponentAdd {
            block,
            id,
            fields,
            expected_revision,
        } => partcmd::component_add(
            session,
            &block,
            id.as_deref(),
            &fields,
            expected_revision.as_deref(),
        ),
        Request::ComponentEdit {
            component,
            fields,
            expected_revision,
        } => partcmd::component_edit(session, &component, &fields, expected_revision.as_deref()),
        Request::ComponentDelete {
            component,
            expected_revision,
        } => partcmd::component_delete(session, &component, expected_revision.as_deref()),
        Request::ComponentShow { component, .. } => {
            partcmd::component_show(session.project(), &component)
        }
        Request::Connect {
            pin,
            net,
            new,
            expected_revision,
        } => partcmd::wire(
            session,
            &pin,
            partcmd::Wire::To { net: &net, new },
            expected_revision.as_deref(),
        ),
        Request::Disconnect {
            pin,
            expected_revision,
        } => partcmd::wire(
            session,
            &pin,
            partcmd::Wire::Off,
            expected_revision.as_deref(),
        ),
        Request::Nc {
            pin,
            expected_revision,
        } => partcmd::wire(
            session,
            &pin,
            partcmd::Wire::Nc,
            expected_revision.as_deref(),
        ),
        Request::NetAdd {
            block,
            name,
            id,
            intent,
            expected_revision,
        } => partcmd::net_add(
            session,
            &block,
            &name,
            id.as_deref(),
            &intent,
            expected_revision.as_deref(),
        ),
        Request::NetEdit {
            net,
            intent,
            pair_with,
            polarity,
            id,
            expected_revision,
        } => partcmd::net_edit(
            session,
            &net,
            &intent,
            pair_with.as_deref(),
            polarity,
            id.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::NetRename {
            net,
            name,
            expected_revision,
        } => partcmd::net_rename(session, &net, &name, expected_revision.as_deref()),
        Request::NetJoin {
            net,
            into,
            expected_revision,
        } => partcmd::net_join(session, &net, &into, expected_revision.as_deref()),
        Request::NetDelete {
            net,
            expected_revision,
        } => partcmd::net_delete(session, &net, expected_revision.as_deref()),
        Request::NetShow { net, .. } => partcmd::net_show(session.project(), &net),
        Request::InstanceAdd {
            block,
            of,
            id,
            ports,
            refdes,
            expected_revision,
        } => partcmd::instance_add(
            session,
            &block,
            &of,
            id.as_deref(),
            &ports,
            refdes.as_deref(),
            expected_revision.as_deref(),
        ),
        Request::InstanceEdit {
            instance,
            fields,
            expected_revision,
        } => partcmd::instance_edit(session, &instance, &fields, expected_revision.as_deref()),
        Request::InstanceDelete {
            instance,
            expected_revision,
        } => partcmd::instance_delete(session, &instance, expected_revision.as_deref()),
        Request::InstanceShow { instance } => partcmd::instance_show(session.project(), &instance),
        Request::Netlist { design, .. } => {
            crate::netlist::netlist(session.project(), design.as_deref())
        }
        Request::Erc { design, .. } => crate::erc::erc(session.project(), design.as_deref()),
        Request::ErcWaive {
            finding,
            reason,
            remove,
            expected_revision,
        } => {
            let by = caller_name(live, me);
            crate::erc::waive(
                session,
                &finding,
                reason.as_deref(),
                remove,
                &by,
                expected_revision.as_deref(),
            )
        }
        Request::ErcConfigure {
            severity,
            check_sims,
            expected_revision,
        } => crate::erc::configure(session, &severity, check_sims, expected_revision.as_deref()),
        Request::Diff {
            from,
            to,
            design,
            block,
            netlist,
            layout,
            library,
            all,
            boards,
            board,
            drc,
        } => crate::diff::between(
            session,
            from.as_deref().unwrap_or("HEAD"),
            to.as_deref().unwrap_or("working"),
            &crate::diff::Options {
                design,
                block,
                netlist,
                layout,
                library,
                all,
                sheets: netlist,
                boards,
                board,
                drc,
                layers: drc,
            },
        ),
        Request::Check {
            against,
            sims,
            brief,
            ..
        } => {
            let diff = match &against {
                Some(rev) => Some(crate::diff::between(
                    session,
                    rev,
                    "working",
                    &crate::diff::Options {
                        netlist: true,
                        drc: true,
                        ..crate::diff::Options::default()
                    },
                )?),
                None => None,
            };
            // Each board's DRC change alone (plan 14.B): a project without
            // boards has no `boards` and answers as before.
            let diff = diff.map(|mut d| {
                if let Some(b) = d.get("boards").cloned() {
                    d["boards"] = crate::board::diff::brief_section(&b);
                }
                d
            });
            let cats = session.catalogues()?;
            // A revision's release findings need its history: `release
            // check` is the command for them; the working files' are here.
            let release = crate::pdm::release::findings(session, false).unwrap_or_default();
            let deps = crate::libdeps::findings(session).unwrap_or_default();
            let bom = crate::pdm::bom::findings(session);
            // Every testbench, when asked or `erc.json` says so (12.C),
            // through the session's caches.
            let sims = (sims
                || crate::erc::config(session.project())
                    .check
                    .is_some_and(|c| c.sims))
            .then(|| crate::sim::run::all(session, job))
            .transpose()?;
            // Every board document's build and lint findings (20.E).
            let documents = crate::board::document::lint::faults(session);
            // Each adopted finding read against its check now (22.F),
            // after the testbenches ran, so their runs are cached.
            let reads = crate::dreview::record::reads(session, None);
            match (
                crate::erc::check(
                    session.root(),
                    &cats,
                    &release,
                    &deps,
                    &bom,
                    &documents,
                    sims.as_deref(),
                    &reads,
                ),
                diff,
            ) {
                (Ok(mut v), Some(d)) => {
                    v["against"] = d;
                    Ok(v)
                }
                (r, _) => r,
            }
            .map(|r| if brief { crate::erc::brief(&r) } else { r })
        }
        Request::LintGet { explain } => crate::lint::get(session.project(), explain.as_deref()),
        Request::LintConfigure {
            weights,
            severity,
            prefer,
            expected_revision,
            dry_run,
        } => crate::lint::configure(
            session,
            &weights,
            &severity,
            &prefer,
            expected_revision.as_deref(),
            dry_run,
        ),
        Request::LintRuleAdd {
            layer,
            rule,
            expected_revision,
            dry_run,
            from_comment,
        } => crate::rulecmd::add(
            session,
            &layer,
            &rule,
            expected_revision.as_deref(),
            dry_run,
            from_comment.as_deref(),
        ),
        Request::LintRuleEdit {
            full,
            set,
            expected_revision,
            dry_run,
        } => crate::rulecmd::edit(session, &full, &set, expected_revision.as_deref(), dry_run),
        Request::LintRuleTest { rule } => crate::rulecmd::test(session, &rule, None),
        Request::BoardLintRuleTest { rule, board } => {
            crate::rulecmd::test(session, &rule, Some(&board))
        }
        Request::BoardLintRuleList { board } => crate::board::lint::cmd::rules(session, &board),
        Request::LintTest { rules } => crate::rulecmd::lint_test(session.project(), &rules),
        Request::LintRuleRemove {
            full,
            expected_revision,
        } => crate::rulecmd::remove(session, &full, expected_revision.as_deref()),
        Request::LintRuleShow { full } => crate::rulecmd::show(session.project(), &full),
        Request::LintRuleList {} => crate::rulecmd::list(session),
        Request::TitleBlockPut {
            id,
            template,
            logos,
            expected_revision,
        } => crate::title_cmd::put(session, &id, template, &logos, expected_revision.as_deref()),
        Request::TitleBlockShow { id } => crate::title_cmd::show(session.project(), &id),
        Request::TitleBlockList {} => Ok(crate::title_cmd::list(session.project())),
        Request::TitleBlockRemove {
            id,
            expected_revision,
        } => crate::title_cmd::remove(session, &id, expected_revision.as_deref()),
        Request::HarnessCreate {
            id,
            name,
            members,
            expected_revision,
        } => crate::harnesscmd::create(session, &id, &name, members, expected_revision.as_deref()),
        Request::HarnessEdit {
            id,
            name,
            add,
            remove,
            expected_revision,
        } => crate::harnesscmd::edit(
            session,
            &id,
            name.as_deref(),
            add,
            &remove,
            expected_revision.as_deref(),
        ),
        Request::HarnessShow { id } => crate::harnesscmd::show(session.project(), &id),
        Request::HarnessList {} => Ok(crate::harnesscmd::list(session.project())),
        Request::HarnessRemove {
            id,
            expected_revision,
        } => crate::harnesscmd::remove(session, &id, expected_revision.as_deref()),
        Request::StyleGet {} => crate::style::get(session.project()),
        Request::StyleTitleBlock {} => crate::style::title_block(session.project()),
        Request::StyleTitleBlockSet {
            set,
            unset,
            expected_revision,
        } => {
            crate::style::write(
                session,
                crate::style::Edit::TitleBlock {
                    set: &set,
                    unset: &unset,
                },
                expected_revision.as_deref(),
            )?;
            crate::style::title_block(session.project())
        }
        Request::StyleLock {
            add,
            remove,
            expected_revision,
        } => crate::style::write(
            session,
            crate::style::Edit::Lock {
                add: &add,
                remove: &remove,
            },
            expected_revision.as_deref(),
        ),
        Request::StyleSet {
            target,
            block,
            set,
            expected_revision,
        } => crate::style::write(
            session,
            crate::style::Edit::Set {
                target: &target,
                block: block.as_deref(),
                props: &set,
            },
            expected_revision.as_deref(),
        ),
        Request::StyleUnset {
            target,
            block,
            names,
            expected_revision,
        } => crate::style::write(
            session,
            crate::style::Edit::Unset {
                target: &target,
                block: block.as_deref(),
                names: &names,
            },
            expected_revision.as_deref(),
        ),
        Request::StyleRule {
            op,
            select,
            set,
            index,
            expected_revision,
        } => {
            let edit = match (op.as_str(), select.as_deref(), index) {
                ("add", Some(select), _) => crate::style::Edit::RuleAdd {
                    select,
                    props: &set,
                },
                ("remove", _, Some(index)) => crate::style::Edit::RuleRemove { index },
                _ => {
                    return Err(Error::new(
                        Code::InvalidParam,
                        "op is add (with select and set) or remove (with index)",
                    )
                    .with("param", "op"));
                }
            };
            crate::style::write(session, edit, expected_revision.as_deref())
        }
        Request::StylePalette {
            name,
            value,
            expected_revision,
        } => crate::style::write(
            session,
            crate::style::Edit::Palette {
                name: &name,
                value: &value,
            },
            expected_revision.as_deref(),
        ),
        Request::StyleExplain {
            target,
            block,
            sheet,
        } => crate::style::explain(session.project(), &block, &target, sheet.as_deref()),
        Request::StandardsGet { library } => {
            crate::standards::get(session.project(), library.as_deref())
        }
        Request::StandardsSet {
            patch,
            expected_revision,
        } => crate::standards::set(
            session,
            &serde_json::to_value(&patch).expect("a patch serializes"),
            expected_revision.as_deref(),
        ),
        Request::LayoutInstructions { block } => {
            crate::schemcmd::instructions(session.project(), &block)
        }
        Request::Describe {
            design,
            block,
            sheet,
            ..
        } => crate::schemcmd::describe(
            session.project(),
            design.as_deref(),
            block.as_deref(),
            sheet.as_deref(),
        ),
        Request::Render { .. }
        | Request::BoardRender { .. }
        | Request::BoardDocumentRender { .. }
        | Request::BoardDocumentExport { .. }
        | Request::BoardExport { .. }
        | Request::BoardScene { .. }
        | Request::BoardModelMesh { .. }
        | Request::FootprintRender { .. }
        | Request::SymbolRender { .. }
        | Request::CommentAdd { .. }
        | Request::CommentApply { .. }
        | Request::Assuming { .. }
        | Request::Output { .. }
        | Request::Scene { .. }
        | Request::LibCheck { .. }
        | Request::LayoutPlace { .. }
        | Request::Layout { .. } => {
            unreachable!("answered before dispatch")
        }
        Request::ActivityLog { limit, before } => {
            let entries = live.map_or_else(Vec::new, |l| l.log.page(limit.unwrap_or(50), before));
            Ok(json!({ "entries": entries }))
        }
        Request::Batch { ops, expect } => crate::batch::run(
            session,
            live.as_deref_mut(),
            me,
            &ops,
            expect.as_deref(),
            job,
        ),
        Request::Undo { entry } => {
            let live = live.ok_or_else(|| live::no_live_session("undo"))?;
            let who = live.caller(me);
            if session.is_dry() {
                activity::undo_dry(live, session, &who, entry, false)
            } else {
                activity::undo(live, session, &who, entry, false)
            }
        }
        Request::Redo { entry } => {
            let live = live.ok_or_else(|| live::no_live_session("redo"))?;
            let who = live.caller(me);
            if session.is_dry() {
                activity::undo_dry(live, session, &who, entry, true)
            } else {
                activity::undo(live, session, &who, entry, true)
            }
        }
        req @ (Request::SessionHello { .. } | Request::ParticipantList {}) => live_only(live, req),
        Request::HistoryLog { limit } => {
            let (root, files) = (session.root().to_path_buf(), session.files());
            let limit = limit.unwrap_or(crate::git::HISTORY);
            crate::git::history(&root, &files, &mut session.histories, limit)
        }
        Request::CompareGet { participant } => {
            // Whose compare.set would change: `participant`, else the one
            // human, else the caller.
            let target = match live {
                Some(l) => {
                    let id = l.compare_target(participant.as_deref(), me)?;
                    let rev = l.get(&id)?.view.compare.clone();
                    Some((id, rev))
                }
                None => None,
            };
            let Some((id, rev)) = target else {
                return Ok(json!({"participant": null, "compare": null}));
            };
            // The commit the revision names now; none if it names none.
            let compare = rev.map(|rev| {
                let commit = crate::git::key(session.root(), &rev).ok().map(|(c, _)| c);
                json!({"rev": rev, "commit": commit})
            });
            Ok(json!({"participant": id, "compare": compare}))
        }
        Request::CompareSet {
            rev,
            off,
            participant,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("compare.set"))?;
            let rev = match (rev, off) {
                (Some(r), false) => Some(r),
                (None, true) => None,
                _ => {
                    return Err(Error::new(
                        Code::Usage,
                        "give a revision to compare with, or --off, not both",
                    ));
                }
            };
            if rev.as_deref() == Some("working") {
                return Err(Error::new(
                    Code::InvalidParam,
                    "a compare is against a Git revision: the working files are what it compares",
                )
                .with("rev", "working"));
            }
            let id = live.compare_target(participant.as_deref(), me)?;
            // Refused unless the revision holds the project; read now, it
            // is ready for the renders asked next.
            let commit = match &rev {
                Some(r) => Some(session.at(r)?.0),
                None => None,
            };
            live.get_mut(&id)?.view.compare = rev.clone();
            let compare = rev.map(|rev| json!({"rev": rev, "commit": commit}));
            Ok(json!({"participant": id, "compare": compare}))
        }
        Request::SelectionGet { participant } => {
            let live = live.ok_or_else(|| live::no_live_session("selection.get"))?;
            Ok(match live.target(participant.as_deref())? {
                Some(p) => json!({
                    "participant": p.id,
                    "selection": p.selection,
                    "objects": crate::refs::objects(session.project(), &p.selection),
                }),
                None => json!({"participant": null, "selection": [], "objects": []}),
            })
        }
        Request::SelectionSet {
            refs,
            mode,
            query,
            board,
            block,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("selection.set"))?;
            // A query's matches (ryueda 19.C): every one, not the answer's
            // listed ones; owners of the board just built, so selectable.
            let matched: Vec<String> = match query {
                None => Vec::new(),
                Some(q) => {
                    let scope = crate::select::scope(board.as_deref(), block.as_deref())?;
                    let held = kept_board(session, &scope)?;
                    let v = crate::select::run(
                        session.project(),
                        &q,
                        scope,
                        &mut |_| Ok(held.clone().expect("a board scope's check")),
                        usize::MAX,
                    )?;
                    v["refs"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|r| r.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default()
                }
            };
            // What is taken out may be gone already.
            let mut refs = if mode == SelectMode::Remove {
                refs
            } else {
                selectable(session, &refs)?
            };
            refs.extend(matched);
            let id = live.caller(me);
            let selection = live.select(&id, refs, mode)?.to_vec();
            Ok(json!({"participant": id, "selection": selection}))
        }
        Request::HighlightSet { refs, style, label } => {
            let live = live.ok_or_else(|| live::no_live_session("highlight.set"))?;
            let refs: Vec<String> = refs
                .iter()
                .map(|r| crate::refs::canonical(session.project(), r))
                .collect();
            crate::refs::resolve_all(session.project(), &refs)?;
            let id = live.caller(me);
            let highlights = live.highlight(&id, style, label, refs)?.to_vec();
            Ok(json!({"participant": id, "highlights": highlights}))
        }
        Request::HighlightClear { style } => {
            let live = live.ok_or_else(|| live::no_live_session("highlight.clear"))?;
            let id = live.caller(me);
            let highlights = live.clear_highlights(&id, style)?.to_vec();
            Ok(json!({"participant": id, "highlights": highlights}))
        }
        Request::ActivitySet { status, refs } => {
            let live = live.ok_or_else(|| live::no_live_session("activity.set"))?;
            crate::refs::resolve_all(session.project(), &refs)?;
            let id = live.caller(me);
            live.set_status(&id, &status, refs)?;
            Ok(json!({"participant": id, "status": live.get(&id)?.status}))
        }
        Request::ViewGet { participant } => {
            let live = live.ok_or_else(|| live::no_live_session("view.get"))?;
            Ok(match live.target(participant.as_deref())? {
                Some(p) => json!({"participant": p.id, "view": crate::view::to_json(&p.view)}),
                None => json!({"participant": null, "view": null}),
            })
        }
        Request::ViewSet {
            design,
            block,
            sheet,
            layer,
            camera,
            board,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("view.set"))?;
            if let Some(b) = board {
                if design.is_some()
                    || block.is_some()
                    || sheet.is_some()
                    || layer.is_some()
                    || camera.is_some()
                {
                    return Err(Error::new(
                        Code::InvalidParam,
                        "a board is shown with its own camera: give board alone, or the sheet's params",
                    )
                    .with("param", "board"));
                }
                b.check()?;
                let found = crate::board::cmd::find(session.project(), &b.id)?;
                let shown = crate::view::BoardView {
                    id: found.id.to_string(),
                    ..b
                };
                let id = live.caller(me);
                let v = &mut live.get_mut(&id)?.view;
                v.board = Some(shown);
                v.shown_by = Some(id.clone());
                return Ok(json!({"participant": id, "view": crate::view::to_json(v)}));
            }
            if let Some(c) = &camera {
                c.check()?;
            }
            let id = live.caller(me);
            let now = live.get(&id)?.view.clone();
            // A camera moving on the sheet shown is looked up no further.
            let same = block.is_some()
                && block == now.block
                && layer == now.layer
                && design
                    .as_ref()
                    .is_none_or(|d| now.design.as_ref() == Some(d))
                && sheet.as_ref().is_none_or(|s| now.sheet.as_ref() == Some(s));
            let shown = match (same, now.block, now.sheet) {
                (true, Some(block), Some(sheet)) => crate::scene::Shown {
                    design: now.design,
                    block,
                    sheet,
                    layer: now.layer,
                },
                _ => crate::scene::place(
                    session.project(),
                    design.as_deref(),
                    block.as_deref(),
                    sheet.as_deref(),
                    layer.as_deref(),
                )?,
            };
            let v = &mut live.get_mut(&id)?.view;
            v.design = shown.design;
            v.block = Some(shown.block);
            v.sheet = Some(shown.sheet);
            v.layer = shown.layer;
            v.camera = camera;
            v.board = None;
            v.shown_by = Some(id.clone());
            Ok(json!({"participant": id, "view": crate::view::to_json(v)}))
        }
        Request::ViewShow {
            reference,
            participant,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("view.show"))?;
            let by = live.caller(me);
            let who: Vec<String> = match &participant {
                Some(id) => vec![live.get(id)?.id.clone()],
                None => live.humans().map(|h| h.id.clone()).collect(),
            };
            if let Some((board, reference)) =
                crate::refs::board_reference(session.project(), &reference)?
            {
                let answer = show_on_board(session, live, &board, &reference, &who, &by)?;
                return with_view(answer, live, participant.as_deref());
            }
            let p = session.project();
            let reference = crate::refs::canonical(p, &reference);
            let r = crate::refs::resolve(p, &reference)?;
            // Where it is for no one in particular: the answer's, and a
            // refusal before anyone's view moves if it is drawn nowhere.
            let at = crate::scene::locate(p, &r, &reference, &crate::view::View::default())?;
            // Where it is for each, all worked out before anyone's view
            // moves. A viewer's own sheet or layer changes the answer only
            // on the ref's block; laying a block out is the costly part
            // (#802), so each (layer, sheet) is located once, and a
            // viewer whose layer or sheet no longer reads gets `at`.
            let mut located: BTreeMap<(Option<String>, Option<String>), crate::scene::Found> =
                BTreeMap::new();
            let mut found: Vec<(String, crate::scene::Found)> = Vec::new();
            for id in &who {
                let now = live.get(id)?.view.clone();
                let own = now.block.as_deref() == Some(r.block.as_str())
                    && (now.layer.is_some()
                        || now.sheet.as_ref().is_some_and(|s| *s != at.shown.sheet));
                let f = if own {
                    let key = (now.layer.clone(), now.sheet.clone());
                    match located.get(&key) {
                        Some(f) => f.clone(),
                        None => {
                            let f = crate::scene::locate(p, &r, &reference, &now)
                                .unwrap_or_else(|_| at.clone());
                            located.insert(key, f.clone());
                            f
                        }
                    }
                } else {
                    at.clone()
                };
                found.push((id.clone(), f));
            }
            for (id, f) in found {
                live.select(&id, vec![reference.clone()], SelectMode::Replace)?;
                let v = &mut live.get_mut(&id)?.view;
                v.design = f.shown.design;
                v.block = Some(f.shown.block);
                v.sheet = Some(f.shown.sheet);
                v.layer = f.shown.layer;
                v.camera = Some(f.camera);
                v.board = None;
                v.shown_by = Some(by.clone());
            }
            let answer = json!({
                "ref": reference,
                "shown": who,
                "block": at.shown.block,
                "sheet": at.shown.sheet,
                "box": [at.boxed.min, at.boxed.max],
                "camera": at.camera,
            });
            with_view(answer, live, participant.as_deref())
        }
        Request::Subscribe { .. } => match live {
            None => Err(live::no_live_session("subscribe")),
            Some(_) => Err(Error::new(Code::Usage, "subscribe needs a connection")),
        },
        // In process there is nothing running to cancel; the daemon
        // answers it before it reaches here.
        Request::RequestCancel { .. } => Err(live::no_live_session("request.cancel")),
        Request::DaemonStatus { .. } | Request::DaemonShutdown {} => Err(Error::new(
            Code::Usage,
            "only a running daemon answers daemon requests",
        )),
    }
}

/// A board scope's kept check and scene owners (ryueda 19.C's `query`),
/// taken before the project is borrowed; `None` for a block's.
fn kept_board(
    session: &mut Session,
    scope: &crate::select::Scope,
) -> Result<Option<crate::select::Held>> {
    let crate::select::Scope::Board(name) = scope else {
        return Ok(None);
    };
    let id = crate::board::cmd::find(session.project(), name)?.id.clone();
    let c = session.board_check(&id)?;
    let owners = session.board_scene_owners_kept(&id)?;
    Ok(Some((c, owners)))
}

/// `refs` as a selection holds them: a sheet's reference resolved, a
/// board's (design 1035) naming something the board draws, by its
/// board's ID.
fn selectable(session: &mut Session, refs: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(refs.len());
    for r in refs {
        match crate::refs::board_reference(session.project(), r)? {
            Some((board, r)) => {
                let owners = session.board_scene_owners(&board)?;
                if crate::board::scene::locate(&owners, &r).is_none() {
                    return Err(Error::new(
                        Code::BoardReferenceNotFound,
                        format!(
                            "nothing on the board answers to {r}; `ryueda board scene` lists its owners"
                        ),
                    )
                    .with("board", board.to_string())
                    .with("reference", r));
                }
                out.push(r);
            }
            None => {
                let r = crate::refs::canonical(session.project(), r);
                crate::refs::resolve(session.project(), &r)?;
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// Which references a write left naming something, for pruning
/// selections: a sheet's that resolve, and a board's whose board still
/// draws it, each board's owners asked once.
#[derive(Default)]
struct Kept {
    owners: BTreeMap<String, Option<Vec<crate::board::scene::Owner>>>,
}

impl Kept {
    fn names(&mut self, session: &mut Session, r: &str) -> bool {
        match crate::refs::board_reference(session.project(), r) {
            Ok(Some((board, r))) => self
                .owners
                .entry(board.to_string())
                .or_insert_with(|| session.board_scene_owners(&board).ok())
                .as_deref()
                .is_some_and(|o| crate::board::scene::locate(o, &r).is_some()),
            Ok(None) => crate::refs::resolve(session.project(), r).is_ok(),
            Err(_) => false,
        }
    }
}

/// `view.show` of a board reference: each of `who` shows the board on
/// the side the reference is on, framing it, and selects it.
fn show_on_board(
    session: &mut Session,
    live: &mut Live<Eda>,
    board: &Id,
    reference: &str,
    who: &[String],
    by: &str,
) -> Result<Value> {
    let owners = session.board_scene_owners(board)?;
    let Some(at) = crate::board::scene::locate(&owners, reference) else {
        return Err(Error::new(
            Code::BoardReferenceNotFound,
            format!(
                "nothing on the board answers to {reference}; `ryueda board scene` lists its owners"
            ),
        )
        .with("board", board.to_string())
        .with("reference", reference));
    };
    let [x0, y0, x1, y1] = at.bbox;
    let camera = crate::view::Camera::framing(ryusch::geom::Rect::new([x0, y0], [x1, y1]));
    let shown = crate::view::BoardView {
        id: board.to_string(),
        side: at.side.to_owned(),
        layers: Vec::new(),
        layer: None,
        camera: Some(camera),
    };
    for id in who {
        live.select(id, vec![reference.to_owned()], SelectMode::Replace)?;
        let v = &mut live.get_mut(id)?.view;
        v.board = Some(shown.clone());
        v.shown_by = Some(by.to_owned());
    }
    Ok(json!({
        "ref": reference,
        "shown": who,
        "board": board.to_string(),
        "side": at.side,
        "box": [[x0, y0], [x1, y1]],
        "camera": camera,
    }))
}

/// A `view.show`'s answer with `view`, where it left `participant`, when it
/// was for one: a window adopts its own Go to from it.
fn with_view(mut answer: Value, live: &mut Live<Eda>, participant: Option<&str>) -> Result<Value> {
    if let Some(id) = participant {
        answer["view"] = crate::view::to_json(&live.get(id)?.view);
    }
    Ok(answer)
}

/// The name of the participant asking: through the daemon, the attached
/// participant's; in process, the name given (`agent` by default).
fn caller_name(live: Option<&mut Live<Eda>>, me: Option<&str>) -> String {
    match live {
        Some(l) => {
            let id = l.caller(me);
            l.list()["participants"]
                .as_array()
                .and_then(|list| list.iter().find(|x| x["id"] == id.as_str()))
                .and_then(|x| x["name"].as_str())
                .unwrap_or("agent")
                .to_owned()
        }
        None => me.unwrap_or("agent").to_owned(),
    }
}

/// Refuses a write when the agent's view of `what` is out of date.
pub fn check_revision(what: &str, actual: &str, expected: Option<&str>) -> Result<()> {
    match expected {
        Some(e) if e != actual => Err(Error::new(
            Code::Conflict,
            format!("{what} changed since revision {e}; read it again and retry"),
        )
        .with("expected", e)
        .with("actual", actual)),
        _ => Ok(()),
    }
}

/// The project's revision and each usable library's, by alias (`project`
/// for the manifest's).
pub fn revisions(p: &Project) -> BTreeMap<String, Value> {
    let mut out: BTreeMap<String, Value> = p
        .libraries
        .iter()
        .map(|(alias, l)| {
            let rev = l.as_ref().map_or(Value::Null, |l| json!(l.revision));
            (format!("lib/{alias}"), rev)
        })
        .collect();
    out.insert("project".into(), json!(p.revision));
    for (id, b) in &p.conn.blocks {
        out.insert(format!("block/{id}"), json!(b.revision));
        // A viewer redraws only the blocks whose layout moved.
        if let Some(l) = &b.layout {
            let rev = l.as_ref().map_or(Value::Null, |l| {
                json!(blake3::hash(crate::schem::layout_text(l).as_bytes()).to_hex()[..32])
            });
            out.insert(format!("layout/{id}"), rev);
        }
    }
    // Boards (design 732): each its own revision.
    for (id, b) in &p.boards {
        out.insert(format!("board/{id}"), json!(b.revision));
    }
    // The standards that judge this project's own symbols: a viewer
    // redraws the lint when they change.
    let standards = p.standards_for(SELF).map_or(Value::Null, |(s, _)| {
        json!(
            blake3::hash(
                crate::doc::to_string(&s, crate::standards::KIND, crate::standards::FORMAT)
                    .as_bytes()
            )
            .to_hex()[..32]
        )
    });
    out.insert("standards".into(), standards);
    // The organisation's and the project's style files (plan 2.E): a
    // viewer redraws when the look changes.
    let text = |s: &crate::style::Style| {
        crate::doc::to_string(s, crate::style::KIND, crate::style::format_of(s))
    };
    let org = p
        .org_style
        .as_ref()
        .map(|o| o.style.item.as_ref().map(text));
    let style = match (org, p.style.item.as_ref().map(text)) {
        (Some(Err(_)), _) | (_, Err(_)) => Value::Null,
        (o, Ok(own)) => {
            let mut h = blake3::Hasher::new();
            h.update(b"ryueda.style.1");
            if let Some(Ok(o)) = o {
                h.update(o.as_bytes());
            }
            h.update(b"\0");
            h.update(own.as_bytes());
            // The organisation's rules (ryueda 18.D) are its style too,
            // where it has any.
            if let Some(lib) = p
                .org_style
                .as_ref()
                .and_then(|o| p.libraries.get(&o.alias))
                .and_then(|l| l.as_ref().ok())
                .filter(|l| !l.rules.is_empty())
            {
                h.update(b"\0rules\0");
                for (id, r) in &lib.rules {
                    h.update(id.as_str().as_bytes());
                    match &r.item {
                        Ok(r) => h.update(serde_json::to_string(r).unwrap_or_default().as_bytes()),
                        Err(e) => h.update(e.message.as_bytes()),
                    };
                    h.update(b"\0");
                }
            }
            json!(h.finalize().to_hex()[..32])
        }
    };
    out.insert("style".into(), style);
    out
}

fn library_json(p: &Project, alias: &str) -> Value {
    let path = match alias {
        SELF => String::new(),
        a => p
            .manifest
            .libraries
            .iter()
            .find(|(k, _)| k.as_str() == a)
            .map(|(_, v)| v.path.clone())
            .unwrap_or_default(),
    };
    match p.library(alias) {
        Ok(l) => json!({"alias": alias, "path": path, "revision": l.revision}),
        Err(e) => json!({"alias": alias, "path": path, "error": e}),
    }
}

fn info(p: &Project) -> Value {
    let libraries: Map<String, Value> = p
        .libraries
        .keys()
        .map(|a| (a.clone(), library_json(p, a)))
        .collect();
    json!({
        "root": p.root,
        "project": p.manifest.project,
        "project_kind": p.manifest.project_kind,
        "default_unit": p.manifest.default_unit,
        "properties": p.manifest.properties,
        "schematic": p.manifest.schematic,
        "revision": p.revision,
        "libraries": libraries,
        "designs": p.conn.designs.keys().collect::<Vec<_>>(),
        "blocks": p
            .conn
            .blocks
            .iter()
            .map(|(id, b)| (id.to_string(), json!(b.revision)))
            .collect::<Map<String, Value>>(),
        // Each board's revision, which guards its writes (plan 14.C).
        "boards": p
            .boards
            .iter()
            .map(|(id, b)| (id.to_string(), json!(b.revision)))
            .collect::<Map<String, Value>>(),
        "version": VersionInfo::current(),
    })
}

fn lib_list(p: &Project) -> Value {
    let faults = p.faults();
    let list: Vec<Value> = p
        .libraries
        .keys()
        .map(|alias| {
            let mut v = library_json(p, alias);
            if let Ok(l) = p.library(alias) {
                for kind in [ObjKind::Symbol, ObjKind::Footprint, ObjKind::Libcomp] {
                    v[format!("{}s", kind.as_str())] = json!(l.ids(kind).len());
                }
                v["models"] = json!(l.models.len());
                let prefix = crate::source::join(&l.base, crate::library::DIR);
                let mine: Vec<fault::Fault> = faults
                    .iter()
                    .filter(|f| {
                        f.error.details["path"]
                            .as_str()
                            .is_some_and(|p| p.starts_with(&format!("{prefix}/")))
                    })
                    .cloned()
                    .collect();
                v["faults"] = fault::list(&mine);
            }
            v
        })
        .collect();
    json!({ "libraries": list })
}

fn lib_add(
    session: &mut Session,
    alias: &str,
    path: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let id = Id::parse(alias, "library alias")?;
    if alias == SELF {
        return Err(Error::new(
            Code::InvalidParam,
            "self is the project's own library; name the library project otherwise",
        )
        .with("param", "alias"));
    }
    if p.manifest.project_kind == ProjectKind::Library {
        return Err(Error::new(
            Code::LibraryNested,
            "a library project can't name libraries of its own",
        ));
    }
    if p.manifest.libraries.contains_key(&id) {
        return Err(Error::new(
            Code::DuplicateId,
            format!("the project already names library {alias}"),
        )
        .with("alias", alias));
    }
    check_revision("the project", &p.revision, expected)?;
    let mut m = p.manifest.clone();
    m.libraries.insert(id.clone(), Alias::local(path));
    // Refused now, rather than written to fail on every load.
    project::resolve(session.root(), &m)
        .remove(&id)
        .expect("just added")?;
    let mut w = crate::write::Writes::default();
    w.0.push((MANIFEST.to_owned(), Some(m.to_text())));
    crate::write::commit(session, &format!("lib add {alias}"), w)?;
    let p = session.project();
    Ok(json!({
        "library": library_json(p, alias),
        "revision": p.revision,
    }))
}

/// Tells `sims` subscribers that a testbench run answered (`sim.ran`,
/// 12.C): the testbench, its design and key, where the run came from
/// (`cached`: `session`, `disk`, or `null` for the engine), whether it
/// passed, its unwaived errors and warnings and its waived findings, and
/// the participant who asked (`null` for none attached).
pub fn publish_sim(
    live: &mut Live<Eda>,
    me: Option<&str>,
    answer: &Value,
    cached: Option<crate::sim::cache::Cached>,
) {
    if !live.hub.watches_topic(Topic::Sims) {
        return;
    }
    let warnings = crate::sim::finding::warnings(&answer["findings"]);
    let params = json!({
        "sim": answer["sim"], "design": answer["design"], "key": answer["key"],
        "cached": cached, "passed": answer["passed"], "errors": answer["errors"],
        "warnings": warnings, "waived": answer["waived"],
        "participant": me,
    });
    live.hub.send(Topic::Sims, "sim.ran", &params);
}

/// Tells subscribers what moved since they were last told: the project's
/// revision and its libraries'.
pub fn publish(live: &mut Live<Eda>, session: &Session) {
    let now = revisions(session.project());
    if live.hub.is_watched()
        && let Some(seen) = &live.seen.revisions
        && seen != &now
    {
        let changed: Vec<&String> = now
            .keys()
            .chain(seen.keys())
            .filter(|k| now.get(*k) != seen.get(*k))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        live.hub.send(
            Topic::Project,
            "project.changed",
            &json!({"revisions": now, "changed": changed}),
        );
    }
    live.seen.revisions = Some(now);
}

/// Tells `merge` subscribers when a merge starts, ends, or what it leaves
/// to settle changes (`merge.changed`): `{merging: false}`, or `{merging:
/// true, status}`, or `{merging: true, error}` when the status fails,
/// said again once Git's waiting files move. Read only while someone
/// watches.
pub fn publish_merge(live: &mut Live<Eda>, session: &mut Session) {
    if !live.hub.is_watched() {
        live.seen.merge = None;
        live.seen.merge_failed = None;
        return;
    }
    let key = crate::validate::key(session);
    let retry = live
        .seen
        .merge_failed
        .is_some()
        .then(|| crate::validate::retry_stamp(session));
    let failed_moved = retry.is_some() && retry != live.seen.merge_failed;
    if live.seen.merge == key && !failed_moved {
        return;
    }
    let mut failed = None;
    let params = match &key {
        None => json!({"merging": false}),
        Some(_) => match crate::validate::status(session) {
            Ok(s) => json!({"merging": true, "status": s}),
            Err(e) => {
                failed = Some(retry.unwrap_or_else(|| crate::validate::retry_stamp(session)));
                json!({"merging": true, "error": e})
            }
        },
    };
    // A first look outside a merge tells nobody anything new.
    if key.is_some() || live.seen.merge.is_some() {
        live.hub.send(Topic::Merge, "merge.changed", &params);
    }
    live.seen.merge = key;
    live.seen.merge_failed = failed;
}

/// Tells `pdm` subscribers which parts' release states or tags moved
/// (`pdm.changed`, `{parts: [{part, state, tags}]}`). Worked out only
/// while someone watches and the PDM revision or the release branch's
/// refs moved; the first look tells nobody anything.
pub fn publish_pdm(live: &mut Live<Eda>, session: &mut Session) {
    if !live.hub.is_watched() {
        live.seen.pdm = None;
        return;
    }
    let key = crate::pdm::release::key(session);
    if live.seen.pdm.as_ref().is_some_and(|(was, _)| *was == key) {
        return;
    }
    let now = crate::pdm::release::summary(session);
    if let Some((_, seen)) = &live.seen.pdm {
        let changed: Vec<&Value> = now
            .iter()
            .filter(|(p, v)| seen.get(*p) != Some(*v))
            .map(|(_, v)| v)
            .collect();
        if !changed.is_empty() {
            live.hub
                .send(Topic::Pdm, "pdm.changed", &json!({"parts": changed}));
        }
    }
    live.seen.pdm = Some((key, now));
}

/// `board.checked` for each board whose findings moved since its watchers
/// were last told (ryueda 7.E): its revision, what the change added and
/// removed, its counts, and what it did to its lint. A board first seen while watched is told
/// whole. Nothing is checked while nobody watches `boards`.
/// `model3d.meshed` for each footprint model meshed (or failed) since
/// last told (ryueda 19.F): `{key, ok, error?}`, to the 3D board's
/// watchers, which then ask `board.model_mesh`.
pub fn publish_models(live: &mut Live<Eda>, session: &mut Session) {
    for told in session.models().take_told() {
        live.hub.send(Topic::Models, "model3d.meshed", &told);
    }
}

pub fn publish_boards(live: &mut Live<Eda>, session: &mut Session) {
    if !live.hub.watches_topic(Topic::Boards) {
        live.seen.boards.clear();
        return;
    }
    let ids: Vec<crate::id::Id> = session.project().boards.keys().cloned().collect();
    for id in ids {
        let revision = session.project().boards[&id].revision.clone();
        let board = format!("board/{id}");
        let seen = live.seen.boards.get(id.as_str());
        match session.board_check(&id) {
            Ok(c) => {
                let prefs =
                    crate::board::lint::prefs(session.project(), &session.project().boards[&id]);
                let from = session.board_check_state(&id).map(|s| (s, prefs.clone()));
                if from.is_some() && seen.is_some_and(|s| s.from == from) {
                    continue;
                }
                let lint = crate::board::lint::Sums::of(&c, &prefs);
                let same = |a: &crate::board::drc::Finding, b: &crate::board::drc::Finding| {
                    a.id == b.id && a.waived == b.waived
                };
                let moved = seen.is_none_or(|s| {
                    s.lint.as_ref().is_none_or(|w| !w.same(&lint))
                        || s.findings.len() != c.findings.len()
                        || s.rounded != c.rounded.len()
                        || (s.findings.iter().zip(&c.findings)).any(|(a, b)| !same(a, b))
                });
                if !moved {
                    if let Some(s) = live.seen.boards.get_mut(id.as_str()) {
                        s.from = from;
                    }
                    continue;
                }
                let before: &[crate::board::drc::Finding] = seen.map_or(&[], |s| &s.findings);
                let added: Vec<&crate::board::drc::Finding> = c
                    .findings
                    .iter()
                    .filter(|f| !before.iter().any(|b| same(b, f)))
                    .collect();
                let removed: Vec<&str> = before
                    .iter()
                    .filter(|b| !c.findings.iter().any(|f| same(b, f)))
                    .map(|b| b.id.as_str())
                    .collect();
                let mut params = json!({
                    "board": board,
                    "revision": revision,
                    "delta": {"added": added, "removed": removed},
                    "errors": c.errors(),
                    "warnings": c.warnings(),
                    "waived": c.waived(),
                    "lint": lint.since(seen.and_then(|s| s.lint.as_ref()), false),
                });
                if let Some(r) = c.import_rounding(&[], 0) {
                    params["import_rounding"] = r;
                }
                live.hub.send(Topic::Boards, "board.checked", &params);
                live.seen.boards.insert(
                    id.to_string(),
                    BoardTold {
                        revision,
                        findings: c.findings.clone(),
                        rounded: c.rounded.len(),
                        lint: Some(lint),
                        from,
                    },
                );
            }
            Err(e) => {
                if seen.is_some_and(|s| s.revision == revision) {
                    continue;
                }
                live.hub.send(
                    Topic::Boards,
                    "board.checked",
                    &json!({"board": board, "revision": revision, "error": e}),
                );
                live.seen.boards.insert(
                    id.to_string(),
                    BoardTold {
                        revision,
                        findings: Vec::new(),
                        rounded: 0,
                        lint: None,
                        from: None,
                    },
                );
            }
        }
    }
}

/// Brings the session and what subscribers know up to date with the
/// files: before a subscription, and while anyone watches.
pub fn settle(slot: &mut Option<Session>, live: &mut Live<Eda>, root: &Path) {
    let _ = guarded(slot, root, true, |s| {
        let before = live.snapshot();
        let external = ryu_session::fresh::before_request(|| s.refresh_changes())?;
        if !external.is_empty() {
            ryu_session::activity::record_external(live, external);
            let mut kept = Kept::default();
            live.prune(|r| kept.names(s, r));
        }
        live.announce(&before);
        publish(live, s);
        publish_merge(live, s);
        publish_pdm(live, s);
        publish_boards(live, s);
        publish_models(live, s);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merge_is_told_to_merge_subscribers() {
        use ryu_session::notify::Topics;
        assert!(crate::notify::Topic::ALL.contains(&crate::notify::Topic::Merge));
        let topics =
            ryu_session::notify::topics::<crate::notify::Topic>(&["merge".to_owned()]).unwrap();
        assert_eq!(topics, [crate::notify::Topic::Merge]);
        let dir = tempfile::tempdir().unwrap();
        crate::validate::tests::erc_conflict(dir.path());
        let mut s = Session::open(dir.path()).unwrap();
        let mut live = Live::<Eda>::default();
        // Nobody watches: nothing read, nothing told.
        publish_merge(&mut live, &mut s);
        assert_eq!(live.seen.merge, None);
    }

    /// #2618: a request that changes nothing works no board's lint out
    /// again for `boards` watchers, and a rules or lint file edited outside
    /// the session is still told, each edit once.
    #[test]
    fn a_boards_findings_are_worked_out_again_only_when_they_may_have_moved() {
        use crate::board::lint::RUNS;
        let (dir, s) = crate::board::shapes::tests::session_with_via_in_pour();
        let root = s.root().to_path_buf();
        let mut slot = Some(s);
        let mut live = Live::<Eda>::default();
        let watcher = live.hub.subscribe("p-1", &[Topic::Boards]);
        fn ask(
            slot: &mut Option<Session>,
            live: Option<&mut Live<Eda>>,
            method: &str,
            params: Value,
        ) -> Value {
            let call = Call::from_rpc(method, Some(params)).unwrap();
            let s = slot.as_mut().unwrap();
            answer(s, live, None, call, &Default::default())
                .unwrap()
                .result
        }
        // A read's `board.checked`, if it told one, and how many times it
        // priced a board's lint.
        let read = |slot: &mut Option<Session>, live: &mut Live<Eda>| {
            let was = RUNS.with(|n| n.get());
            ask(slot, Some(&mut *live), "project.info", json!({}));
            // Something always waits, so `next` never does.
            live.hub.send(Topic::Boards, "end", &json!({}));
            let mut told = Vec::new();
            loop {
                let line = watcher.next().unwrap();
                let v: Value = serde_json::from_str(&line).unwrap();
                if v["method"] == "end" {
                    break;
                }
                told.push(v["params"].clone());
            }
            (told, RUNS.with(|n| n.get()) - was)
        };
        let (told, priced) = read(&mut slot, &mut live);
        assert_eq!((told.len(), priced), (1, 1), "a board first seen is told");
        let added = told[0]["delta"]["added"].as_array().unwrap().clone();
        assert!(!added.is_empty(), "the fixture has findings");
        for _ in 0..3 {
            assert_eq!(read(&mut slot, &mut live), (vec![], 0));
        }

        // Another process writes the board's rules, then its lint's
        // preferences, then the project's.
        let outside = |method: &str, params: Value| {
            let mut s = Some(Session::open(&root).unwrap());
            ask(&mut s, None, method, params);
        };
        let severable = crate::board::rules::severable();
        let one = (added.iter())
            .find(|f| severable.iter().any(|c| f["code"] == c.as_str()))
            .expect("a finding whose severity can be set");
        let code = one["code"].as_str().unwrap();
        outside(
            "board.rules.severity",
            json!({"board": "b", "set": [format!("{code}=off")]}),
        );
        let (told, priced) = read(&mut slot, &mut live);
        assert_eq!((told.len(), priced), (1, 1));
        let gone = told[0]["delta"]["removed"].as_array().unwrap();
        assert!(gone.contains(&one["id"]), "{}", told[0]);
        assert_eq!(read(&mut slot, &mut live), (vec![], 0));
        for (n, layer) in [(77, "board"), (78, "project")] {
            // The board's own preference is the stronger: gone first.
            if layer == "project" {
                std::fs::remove_file(root.join("boards/b/lint.json")).unwrap();
                read(&mut slot, &mut live);
            }
            let mut params = json!({"normalise_per": n, "layer": layer});
            if layer == "board" {
                params["board"] = json!("b");
            }
            outside("board.lint.configure", params);
            let (told, priced) = read(&mut slot, &mut live);
            assert_eq!((told.len(), priced), (1, 1), "{layer}");
            assert_eq!(read(&mut slot, &mut live), (vec![], 0), "{layer}");
        }
        drop(dir);
    }

    /// A check worked out again for the same files (`board_check_whole`
    /// dropped a kept one that was wrong) is compared again.
    #[test]
    fn a_check_made_again_for_the_same_files_is_another_state() {
        let (_dir, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = Id::parse("b", "board").unwrap();
        s.board_check(&b).unwrap();
        let at = s.board_check_state(&b);
        assert!(at.is_some());
        s.board_check(&b).unwrap();
        assert_eq!(s.board_check_state(&b), at);
        s.lives[0].2.lose_findings();
        s.board_check_whole(&b).unwrap();
        assert_ne!(s.board_check_state(&b), at);
    }
}
