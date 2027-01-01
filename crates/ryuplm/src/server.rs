//! The request handlers. The daemon and the in-process CLI both call
//! [`handle_safely`], so they give the same answers.

use crate::catalogue::{MANIFEST, Manifest};
use crate::error::{Code, Error, Result};
use crate::id::ProjectId;
use crate::notify::Topic;
use crate::proto::{Answer, Request, VersionInfo};
use crate::session::Session;
use crate::source::write_atomic;
use crate::units::Unit;
use crate::{Plm, activity};
use ryu_session::activity::EntryKind;
use ryu_session::live::{self, Live, SelectMode};
use ryu_session::stopped::{self, Stopped};
use serde_json::{Value, json};
use std::path::Path;

/// The manifests of the projects a catalogue never shares a folder with.
const PROJECTS: [(&str, &str); 4] = [
    (MANIFEST, "a ryuplm catalogue"),
    ("ryucad.json", "a ryucad project"),
    ("ryueda.json", "a ryueda project"),
    ("ryudfm.json", "a ryudfm project"),
];

/// Creates a catalogue in `root`: the manifest with a fresh project ID,
/// and `.gitattributes` with ryuplm's lines (kept beside any it has).
pub fn init(root: &Path, unit: Option<Unit>) -> Result<Value> {
    for (file, what) in PROJECTS {
        if root.join(file).exists() {
            return Err(Error::new(
                Code::ProjectExists,
                format!("{} already holds {what}", root.display()),
            )
            .with("path", root.join(file)));
        }
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::new(Code::Internal, format!("no random source: {e}")))?;
    let m = Manifest::new(ProjectId::from_bytes(bytes), unit.unwrap_or(Unit::Mm));
    let missing = crate::drivers::write_attributes(root)?;
    write_atomic(&root.join(MANIFEST), m.to_text())?;
    // The release branch is the branch the catalogue is made on, when it
    // isn't ryupdm's default (#1167): plain `git init` makes `master`
    // where `init.defaultBranch` isn't set.
    let branch = ryu_git::Repo::<crate::Plm>::open(root)?
        .and_then(|r| r.branch().ok().flatten())
        .filter(|b| ryupdm::config::branch_name(b));
    let mut config = ryupdm::config::Config::default();
    if let Some(b) = branch.as_ref().filter(|b| **b != config.release_branch) {
        config.release_branch = b.clone();
        write_atomic(
            &root.join(ryupdm::PDM_CONFIG),
            crate::canonical::to_string(&config.to_json()),
        )?;
    }
    Ok(
        json!({"root": root, "project": m.project, "default_unit": m.default_unit,
               "gitattributes": missing, "release_branch": config.release_branch}),
    )
}

fn info(session: &Session) -> Value {
    let c = session.catalogue();
    json!({
        "schema": crate::OUTPUT_SCHEMA,
        "root": session.root(),
        "project": c.manifest.project,
        "default_unit": c.manifest.default_unit,
        // The catalogue's currency (design 1028), or null: the window shows
        // its Cost column for one.
        "currency": c.manifest.cost.currency,
        "classes": c.manifest.classes.keys().collect::<Vec<_>>(),
        "items": c.items.len(),
        "documents": c.documents.len(),
        "revision": session.revision(),
        "version": VersionInfo::current(),
    })
}

/// [`answer`] behind a panic boundary. `slot` holds the session between
/// requests; it is opened on first use, and dropped after a panic so the
/// next request starts again from the files.
pub fn handle_safely(
    slot: &mut Option<Session>,
    live: Option<&mut Live<Plm>>,
    me: Option<&str>,
    root: &Path,
    req: Request,
) -> Result<Answer> {
    // A daemon's session lives on: file events narrow its checks.
    let watch = live.is_some();
    let mut live = live;
    let asked = req.mutates().then(|| (req.method(), req.params()));
    guarded(slot, root, watch, |s| {
        answer(s, live.as_deref_mut(), me, req)
    })
    .unwrap_or_else(|s| Err(s.answer(live, me, asked)))
}

/// The session in `slot`, opened when there is none; a daemon's (`watch`)
/// with its watch.
fn opened<'a>(slot: &'a mut Option<Session>, root: &Path, watch: bool) -> Result<&'a mut Session> {
    Ok(match slot {
        Some(s) => s,
        None => {
            let mut s = Session::open(root)?;
            // Its markers beside the daemon's log, as ryueda's (ryucad 34.A).
            if watch {
                let markers = ryu_session::endpoint::Endpoint::<Plm>::for_project(root)?
                    .log
                    .with_extension("watch");
                s = s.with_watch(&markers);
            }
            let s = slot.insert(s);
            s.opened_now();
            s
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

/// Answers one request against `session`, after bringing it up to date
/// with the files. `live` is the daemon's live session (`None` in
/// process) and `me` the participant asking.
pub fn answer(
    session: &mut Session,
    mut live: Option<&mut Live<Plm>>,
    me: Option<&str>,
    mut req: Request,
) -> Result<Answer> {
    // A write starts from the disk as it is, events late or not (#1373).
    if live.is_some() && req.mutates() {
        ryu_session::fresh::next_check_writes();
    }
    let external = ryu_session::fresh::before_request(|| session.refresh_changes())?;
    let before = live.as_deref().map(Live::snapshot);
    if let Some(l) = live.as_deref_mut() {
        if !external.is_empty() {
            changed_outside(l, session, external);
        }
        if let Some(me) = me {
            l.touch(me);
        }
    }
    // A daemon keeps what its writes change, for the log and for undo;
    // undo and redo log themselves.
    let (method, params) = (req.method(), req.params());
    let writes = req.mutates();
    let logs_itself = matches!(req, Request::Undo { .. } | Request::Redo { .. });
    // What the disk holds as each file the request writes is first
    // touched, kept (#1373): the record's before. No snapshot is held
    // across the request, so a write taken in copies no file map (#1310).
    let logged = live.is_some() && writes && !logs_itself;
    let reads = ryu_session::activity::ReadsOnly::begin(session.root(), writes);
    let mut check = crate::rerun::check(&method, writes && !logs_itself);
    let mut tries = 1;
    let (result, found) = loop {
        if !writes {
            break (dispatch(session, live.as_deref_mut(), me, req), None);
        }
        // Each file is replaced only while it holds what the session read
        // (#2747).
        check.begin(session, logs_itself);
        let given = req.clone();
        let result = dispatch(session, live.as_deref_mut(), me, req);
        let Some(met) = check.met(session, &result) else {
            let found = ryu_session::activity::take_found(session.root());
            break (result, logged.then_some(found));
        };
        // Somebody saved a file since it was read: theirs is kept, what
        // this try wrote is taken back, and the request runs again on top.
        match crate::rerun::take_back(session, met.is_some()) {
            Ok(external) => {
                if let (Some(l), false) = (live.as_deref_mut(), external.is_empty()) {
                    changed_outside(l, session, external);
                }
            }
            Err(e) => break (Err(e), None),
        }
        if let Some(path) = met {
            if tries == crate::rerun::TRIES {
                let e = crate::rerun::conflict(session.root(), &path);
                break (Err(e), None);
            }
            tries += 1;
        }
        req = given;
    };
    reads.end::<Plm>(&method);
    // What the write's own check found that it didn't make is a change
    // from outside, as a check before the request would have said.
    let outside = session.take_outside();
    if let (Some(l), false) = (live.as_deref_mut(), outside.is_empty()) {
        ryu_session::activity::record_external(l, outside);
    }
    if let (Some(l), Some(found), true) = (live.as_deref_mut(), found, result.is_ok()) {
        let files = found_changes(session.root(), found, &session.files());
        if !files.is_empty() {
            let who = l.caller(me);
            ryu_session::activity::record(l, EntryKind::Change, &who, &method, params, None, files);
        }
    }
    if let (Some(l), Some(before)) = (live, before) {
        // References a write took away drop out of every selection,
        // highlight and status.
        if writes && result.is_ok() {
            l.prune(|t| crate::refs::stands(session, t));
        }
        l.announce(&before);
        publish(l, session);
    }
    result
}

/// Records what others changed. What that took away leaves every
/// selection, highlight and status before the request reads them (design
/// 938).
fn changed_outside(l: &mut Live<Plm>, session: &Session, external: Vec<(String, &'static str)>) {
    ryu_session::activity::record_external(l, external);
    l.prune(|t| crate::refs::stands(session, t));
}

fn dispatch(
    session: &mut Session,
    live: Option<&mut Live<Plm>>,
    me: Option<&str>,
    req: Request,
) -> Result<Answer> {
    use crate::{check, diff, items, release, settings};
    let v = match req {
        Request::ProjectInfo {} => info(session),
        Request::ItemCreate {
            fields,
            number,
            next,
            expected_revision,
        } => items::create(session, fields, number, next, expected_revision.as_deref())?,
        Request::ItemShow { item } => items::show(session, &item)?,
        Request::ItemList {
            number,
            class,
            text,
            state,
            make_buy,
            faults,
            source,
            compliance,
            counts,
            sort,
            offset,
            limit,
        } => items::list(
            session,
            &items::ListAsk {
                number,
                class,
                text,
                state,
                make_buy,
                faults,
                source,
                compliance,
                counts,
                sort,
                offset,
                limit,
            },
        )?,
        Request::ItemEdit {
            item,
            fields,
            unset,
            expected_revision,
        } => items::edit(session, &item, fields, unset, expected_revision.as_deref())?,
        Request::ItemRenumber {
            item,
            number,
            next,
            expected_revision,
        } => items::renumber(session, &item, number, next, expected_revision.as_deref())?,
        Request::ItemDelete {
            item,
            expected_revision,
        } => items::delete(session, &item, expected_revision.as_deref())?,
        Request::ItemLink {
            item,
            product,
            project,
            part,
            expected_revision,
        } => crate::links::link(
            session,
            &item,
            &product,
            &project,
            &part,
            expected_revision.as_deref(),
        )?,
        Request::ItemUnlink {
            item,
            product,
            expected_revision,
        } => crate::links::unlink(session, &item, &product, expected_revision.as_deref())?,
        Request::DocumentAdd {
            file,
            number,
            next,
            fields,
            storage,
            drive,
            expected_revision,
        } => crate::documents::add(
            session,
            file.as_deref().map(Path::new),
            number,
            next,
            fields,
            storage.as_deref(),
            drive,
            expected_revision.as_deref(),
        )?,
        Request::DocumentMove {
            document,
            storage,
            expected_revision,
        } => crate::documents::move_to(session, &document, &storage, expected_revision.as_deref())?,
        Request::DocumentSync {
            document,
            pin,
            dry_run,
            expected_revision,
        } => crate::documents::sync(
            session,
            &document,
            pin,
            dry_run,
            expected_revision.as_deref(),
        )?,
        Request::DocumentLocate {
            documents,
            rev,
            storage,
            pinned,
        } => crate::documents::locate(
            session,
            &documents,
            rev.as_deref(),
            storage.as_deref(),
            pinned,
        )?,
        Request::EcoCreate {
            fields,
            number,
            next,
            request,
            expected_revision,
        } => crate::ecos::create_from(
            session,
            fields,
            number,
            next,
            request.as_ref(),
            expected_revision.as_deref(),
        )?,
        Request::EcoEdit {
            eco,
            fields,
            unset,
            expected_revision,
        } => crate::ecos::edit(session, &eco, fields, unset, expected_revision.as_deref())?,
        Request::EcoAffect {
            eco,
            parts,
            uncovered,
            against,
            dispositions,
            expected_revision,
        } => {
            if uncovered {
                crate::ecos::affect_uncovered(
                    session,
                    &eco,
                    against.as_deref(),
                    &dispositions,
                    expected_revision.as_deref(),
                )?
            } else {
                crate::ecos::affect(
                    session,
                    &eco,
                    &parts,
                    &dispositions,
                    expected_revision.as_deref(),
                )?
            }
        }
        Request::EcoRow {
            eco,
            item,
            row,
            remove,
            dispositions,
            expected_revision,
        } => crate::ecos::row(
            session,
            &eco,
            &item,
            &row,
            &dispositions,
            remove,
            expected_revision.as_deref(),
        )?,
        Request::EcoUnaffect {
            eco,
            parts,
            expected_revision,
        } => crate::ecos::unaffect(session, &eco, &parts, expected_revision.as_deref())?,
        Request::EcoDocuments {
            eco,
            documents,
            detach,
            expected_revision,
        } => crate::ecos::documents(
            session,
            &eco,
            &documents,
            detach,
            expected_revision.as_deref(),
        )?,
        Request::EcoCloses {
            eco,
            issues,
            remove,
            expected_revision,
        } => crate::ecos::closes(session, &eco, &issues, remove, expected_revision.as_deref())?,
        Request::EcoResolve {
            eco,
            status,
            text,
            expected_revision,
        } => crate::ecos::resolve(
            session,
            &eco,
            status.as_deref(),
            text.as_deref(),
            expected_revision.as_deref(),
        )?,
        Request::EcoRemove {
            eco,
            expected_revision,
        } => crate::ecos::remove(session, &eco, expected_revision.as_deref())?,
        Request::EcoList {
            state,
            priority,
            item,
        } => crate::ecos::list(
            session,
            &crate::ecos::ListAsk {
                state,
                priority,
                item,
            },
        )?,
        Request::EcoShow { eco } => crate::ecos::show(session, &eco)?,
        Request::EcoCheck { against, within } => {
            crate::coverage::answer(session, against.as_deref(), &within)?
        }
        Request::EcoImpact {
            eco,
            within,
            no_dependents,
        } => crate::ecos::impact(session, &eco, &within, no_dependents)?,
        Request::ItemHistory { item } => crate::items::history(session, &item)?,
        Request::ChangeRequestRead {
            input,
            bare,
            within,
        } => crate::request::answer(session, &input, bare, &within)?,
        Request::ChangeRequestWrite {
            parts,
            reason,
            priority,
            description,
        } => crate::request::write(
            session.catalogue(),
            &parts,
            reason.as_deref(),
            priority.as_deref(),
            description.as_deref(),
        )?,
        Request::DocumentShow { document } => crate::documents::show(session, &document)?,
        Request::DocumentList {
            doc_type,
            number,
            text,
            limit,
            rev,
        } => crate::documents::list(session, doc_type, number, text, limit, rev.as_deref())?,
        Request::DocumentEdit {
            document,
            fields,
            unset,
            expected_revision,
        } => crate::documents::edit(
            session,
            &document,
            fields,
            unset,
            expected_revision.as_deref(),
        )?,
        Request::DocumentRenumber {
            document,
            number,
            next,
            expected_revision,
        } => crate::documents::renumber(
            session,
            &document,
            number,
            next,
            expected_revision.as_deref(),
        )?,
        Request::DocumentReplace {
            document,
            file,
            media_type,
            expected_revision,
        } => crate::documents::replace(
            session,
            &document,
            Path::new(&file),
            media_type,
            expected_revision.as_deref(),
        )?,
        Request::DocumentRemove {
            document,
            detach,
            expected_revision,
        } => crate::documents::remove(session, &document, detach, expected_revision.as_deref())?,
        Request::DocumentGet { document, rev, out } => {
            crate::documents::get(session, &document, rev.as_deref(), Path::new(&out))?
        }
        Request::DocumentAttach {
            document,
            items,
            expected_revision,
        } => crate::documents::attach(
            session,
            &document,
            &items,
            true,
            expected_revision.as_deref(),
        )?,
        Request::DocumentDetach {
            document,
            items,
            expected_revision,
        } => crate::documents::attach(
            session,
            &document,
            &items,
            false,
            expected_revision.as_deref(),
        )?,
        Request::DocumentWhereUsed {
            document,
            within,
            no_dependents,
            working,
        } => crate::documents::where_used(
            session,
            &crate::documents::Ask {
                document: &document,
                within: &within,
                no_dependents,
                working,
            },
        )?,
        Request::BomAdd {
            item,
            fields,
            expected_revision,
        } => crate::bom::add(session, &item, fields, expected_revision.as_deref())?,
        Request::BomEdit {
            item,
            line,
            fields,
            unset,
            expected_revision,
        } => crate::bom::edit(
            session,
            &item,
            &line,
            fields,
            unset,
            expected_revision.as_deref(),
        )?,
        Request::BomRemove {
            item,
            line,
            expected_revision,
        } => crate::bom::remove(session, &item, &line, expected_revision.as_deref())?,
        Request::BomGet {
            item,
            rev,
            depth,
            within,
            cost,
            rolled,
        } => crate::bom::show(
            session,
            &item,
            rev.as_deref(),
            depth,
            &within,
            cost || rolled,
            rolled,
        )?,
        Request::BomDiff {
            item,
            from,
            to,
            within,
            cost,
        } => crate::bom_diff::diff(
            session,
            item.as_deref(),
            from.as_deref(),
            to.as_deref(),
            &within,
            cost,
        )?,
        Request::BomWhereUsed {
            item,
            within,
            no_dependents,
            working,
        } => crate::where_used::answer(
            session,
            &crate::where_used::Ask {
                item: &item,
                within: &within,
                no_dependents,
                working,
            },
        )?,
        Request::RepsList { rev, within } => crate::reach::list(session, rev.as_deref(), &within)?,
        Request::Index { out, rev, within } => {
            crate::index::write(session, &out, rev.as_deref(), &within)?
        }
        Request::ImportGuess {
            file,
            sheet,
            delimiter,
            encoding,
            records,
            header_row,
            save,
        } => crate::import::guess::answer(
            session,
            std::path::Path::new(&file),
            sheet,
            delimiter,
            encoding,
            records,
            header_row,
            save,
        )?,
        Request::ImportList {} => crate::import::list(session)?,
        Request::NumberLocal {
            next,
            class,
            item,
            kind,
        } => crate::numbers::local(
            session,
            next.as_deref(),
            class.as_deref(),
            item.as_deref(),
            kind.as_deref(),
        )?,
        Request::ImportCheck { name, file, limit } => {
            crate::import::preview::check(session, &name, std::path::Path::new(&file), limit)?
        }
        Request::ImportRun {
            name,
            file,
            dry_run,
            prefer,
            limit,
            numbers,
            expected_revision,
        } => {
            let prefer = prefer
                .as_deref()
                .map(crate::import::run::Prefer::parse)
                .transpose()?;
            crate::import::run::run(
                session,
                &name,
                std::path::Path::new(&file),
                dry_run,
                prefer,
                limit,
                &numbers,
                expected_revision.as_deref(),
            )?
        }
        Request::SettingsShow {} => settings::show(session)?,
        Request::SettingsEdit {
            change,
            expected_revision,
        } => settings::edit(session, change, expected_revision.as_deref())?,
        Request::ComplianceDeclare {
            items,
            regulation,
            declaration,
            aml,
            expected_revision,
        } => crate::complying::declare(
            session,
            &items,
            &regulation,
            &declaration,
            aml.as_deref(),
            expected_revision.as_deref(),
        )?,
        Request::ComplianceShow {
            item,
            regulation,
            rev,
            as_of,
            within,
        } => {
            let day = crate::day::as_of(as_of.as_deref())?;
            crate::complying::show(
                session,
                &item,
                regulation.as_deref(),
                rev.as_deref(),
                &day,
                &within,
            )?
        }
        Request::ComplianceList {
            regulation,
            status,
            declared,
            expiring,
            fresh,
            as_of,
            limit,
            within,
        } => {
            let day = crate::day::as_of(as_of.as_deref())?;
            let ask = crate::complying::ListAsk {
                regulation,
                status,
                declared,
                expiring,
                fresh,
                limit,
                within,
            };
            crate::complying::list(session, &ask, &day)?
        }
        Request::ComplianceDiff {
            from,
            to,
            regulation,
            within,
        } => crate::complying::diff(
            session,
            from.as_deref(),
            to.as_deref(),
            regulation.as_deref(),
            &within,
        )?,
        Request::ComplianceClear {
            items,
            regulation,
            aml,
            expected_revision,
        } => crate::complying::clear(
            session,
            &items,
            &regulation,
            aml.as_deref(),
            expected_revision.as_deref(),
        )?,
        Request::CostSet {
            items,
            amount,
            currency,
            per,
            as_of,
            source,
            expected_revision,
        } => crate::costing::set(
            session,
            &items,
            &crate::costing::SetCost {
                amount,
                currency,
                per,
                as_of,
                source,
            },
            expected_revision.as_deref(),
        )?,
        Request::CostClear {
            items,
            expected_revision,
        } => crate::costing::clear(session, &items, expected_revision.as_deref())?,
        Request::Check {
            within,
            against,
            as_of,
        } => {
            let day = crate::day::as_of(as_of.as_deref())?;
            check::check(session, &within, against.as_deref(), &day)?
        }
        Request::ReleasePropose {
            items,
            all,
            dry_run,
            note,
            expected_revision,
        } => release::propose(
            session,
            &items,
            all,
            dry_run,
            note,
            me,
            expected_revision.as_deref(),
        )?,
        Request::ReleaseObsolete {
            item,
            label,
            note,
            expected_revision,
        } => release::obsolete(
            session,
            &item,
            &label,
            note,
            me,
            expected_revision.as_deref(),
        )?,
        Request::ReleaseList { item } => release::list(session, item.as_deref())?,
        Request::ReleaseCheck {} => release::check(session)?,
        Request::ReleaseSync {} => release::sync(session)?,
        Request::Diff { from, to } => diff::diff(session, from.as_deref(), to.as_deref())?,
        Request::Resolve { refs, rev } => crate::refs::resolve(session, &refs, rev.as_deref())?,
        Request::ActivityLog { limit, before } => {
            let entries = live.map_or_else(Vec::new, |l| l.log.page(limit.unwrap_or(50), before));
            json!({ "entries": entries })
        }
        Request::Undo { entry } => {
            let live = live.ok_or_else(|| live::no_live_session("undo"))?;
            let who = live.caller(me);
            activity::undo(live, session, &who, entry, false)?
        }
        Request::Redo { entry } => {
            let live = live.ok_or_else(|| live::no_live_session("redo"))?;
            let who = live.caller(me);
            activity::undo(live, session, &who, entry, true)?
        }
        Request::SelectionGet { participant } => {
            let live = live.ok_or_else(|| live::no_live_session("selection.get"))?;
            match live.target(participant.as_deref())? {
                Some(p) => json!({
                    "participant": p.id,
                    "selection": p.selection,
                    "objects": crate::refs::objects(session, &p.selection),
                }),
                None => json!({"participant": null, "selection": [], "objects": []}),
            }
        }
        Request::SelectionSet { refs, mode } => {
            let live = live.ok_or_else(|| live::no_live_session("selection.set"))?;
            // What is taken out may be gone already: kept as given when it
            // no longer reads.
            let refs = if mode == SelectMode::Remove {
                refs.iter()
                    .map(|r| crate::refs::target(session, r).unwrap_or_else(|_| r.clone()))
                    .collect()
            } else {
                crate::refs::targets(session, &refs)?
            };
            let id = live.caller(me);
            let selection = live.select(&id, refs, mode)?.to_vec();
            json!({"participant": id, "selection": selection})
        }
        Request::HighlightSet { refs, style, label } => {
            let live = live.ok_or_else(|| live::no_live_session("highlight.set"))?;
            let refs = crate::refs::targets(session, &refs)?;
            let id = live.caller(me);
            let highlights = live.highlight(&id, style, label, refs)?.to_vec();
            json!({"participant": id, "highlights": highlights})
        }
        Request::HighlightClear { style } => {
            let live = live.ok_or_else(|| live::no_live_session("highlight.clear"))?;
            let id = live.caller(me);
            let highlights = live.clear_highlights(&id, style)?.to_vec();
            json!({"participant": id, "highlights": highlights})
        }
        Request::ActivitySet { status, refs } => {
            let live = live.ok_or_else(|| live::no_live_session("activity.set"))?;
            let refs = crate::refs::targets(session, &refs)?;
            let id = live.caller(me);
            live.set_status(&id, &status, refs)?;
            json!({"participant": id, "status": live.get(&id)?.status})
        }
        Request::ViewGet { participant } => {
            let live = live.ok_or_else(|| live::no_live_session("view.get"))?;
            match live.target(participant.as_deref())? {
                Some(p) => json!({"participant": p.id, "view": crate::view::to_json(&p.view)}),
                None => json!({"participant": null, "view": null}),
            }
        }
        Request::ViewSet {
            item,
            eco,
            tab,
            list,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("view.set"))?;
            let item = item.map(|i| session.catalogue().find(&i)).transpose()?;
            let eco = eco.map(|e| session.catalogue().find_eco(&e)).transpose()?;
            if let Some(t) = &tab {
                crate::view::check_tab(t)?;
            }
            let list = list.unwrap_or_default();
            list.check()?;
            let id = live.caller(me);
            let v = &mut live.get_mut(&id)?.view;
            v.item = item.map(|i| i.to_string());
            v.eco = eco.map(|e| e.to_string());
            v.tab = tab;
            v.list = list;
            v.shown_by = Some(id.clone());
            json!({"participant": id, "view": crate::view::to_json(v)})
        }
        Request::ViewShow {
            reference,
            participant,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("view.show"))?;
            let r = crate::refs::target(session, &reference)?;
            let by = live.caller(me);
            let who: Vec<String> = match &participant {
                Some(p) => vec![live.get(p)?.id.clone()],
                None => live.humans().map(|h| h.id.clone()).collect(),
            };
            let shown = crate::view::shown_at(&r);
            for id in &who {
                live.select(id, vec![r.clone()], SelectMode::Replace)?;
                let v = &mut live.get_mut(id)?.view;
                if shown.item.is_some() {
                    v.item = shown.item.clone();
                }
                if shown.eco.is_some() {
                    v.eco = shown.eco.clone();
                }
                if let Some(t) = shown.tab {
                    v.tab = Some(t.to_owned());
                }
                v.shown_by = Some(by.clone());
            }
            let object = crate::refs::objects(session, std::slice::from_ref(&r)).remove(0);
            json!({"ref": r, "shown": who, "item": shown.item, "eco": shown.eco, "tab": shown.tab, "object": object})
        }
        // In process there is nothing running to cancel; the daemon's
        // loop answers it there.
        Request::RequestCancel { .. } => return Err(live::no_live_session("request.cancel")),
        Request::SessionHello {
            kind,
            name,
            participant,
        } => {
            let live = live.ok_or_else(|| live::no_live_session("session.hello"))?;
            let id = live.hello(kind, name.as_deref(), participant.as_deref())?;
            json!({"participant": id, "session": live.list()})
        }
        // With no daemon, nobody is attached.
        Request::ParticipantList {} => {
            live.map_or_else(|| json!({"participants": []}), |l| l.list())
        }
        Request::Subscribe { .. } => {
            return match live {
                None => Err(live::no_live_session("subscribe")),
                Some(_) => Err(Error::new(Code::Usage, "subscribe needs a connection")),
            };
        }
        Request::DaemonStatus {} | Request::DaemonShutdown {} => {
            return Err(Error::new(
                Code::Usage,
                "only a running daemon answers daemon requests",
            ));
        }
    };
    Ok(Answer::json(v))
}

/// What a request changed: each catalogue file it wrote or removed, as
/// the disk held it when first touched and as the session holds it now,
/// where those differ, in path order.
fn found_changes(
    root: &Path,
    found: ryu_doc::source::Found,
    after: &ryu_session::fresh::Files,
) -> Vec<ryu_session::activity::FileChange> {
    let mut out: Vec<ryu_session::activity::FileChange> = found
        .into_iter()
        .filter_map(|(path, before)| {
            let rel = ryu_doc::source::relative(root, &path);
            if !crate::session::tracks(&rel) {
                return None;
            }
            let now = after.get(&rel).cloned();
            (before != now).then_some(ryu_session::activity::FileChange {
                path: rel,
                before,
                after: now,
            })
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Tells subscribers what moved since they were last told: the catalogue's
/// revision and its items'. With nobody subscribed nothing is kept, so a
/// write's revisions are neither computed nor copied for nobody (#1310);
/// [`settle`] keeps them before a subscription.
pub fn publish(live: &mut Live<Plm>, session: &Session) {
    told(live, session, false)
}

fn told(live: &mut Live<Plm>, session: &Session, keep: bool) {
    if !keep && !live.hub.is_watched() {
        live.seen.revisions = None;
        return;
    }
    let now = session.revisions();
    if live.hub.is_watched()
        && let Some(seen) = &live.seen.revisions
        // The same generation's map is the same allocation: nothing moved.
        && !std::sync::Arc::ptr_eq(seen, &now)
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
            &json!({"revisions": *now, "changed": changed}),
        );
    }
    live.seen.revisions = Some(now);
}

/// Brings the session and what subscribers know up to date with the
/// files: before a subscription, and while anyone watches.
pub fn settle(slot: &mut Option<Session>, live: &mut Live<Plm>, root: &Path) {
    let _ = guarded(slot, root, true, |s| {
        let before = live.snapshot();
        let external = ryu_session::fresh::before_request(|| s.refresh_changes())?;
        if !external.is_empty() {
            ryu_session::activity::record_external(live, external);
            live.prune(|t| crate::refs::stands(s, t));
        }
        live.announce(&before);
        told(live, s, true);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fresh catalogue in a temporary folder, IDs seeded.
    pub(crate) fn catalogue() -> (tempfile::TempDir, std::path::PathBuf) {
        // SAFETY: tests that read the seed set the same value.
        unsafe { std::env::set_var(crate::ids::SEED_VAR, "test") };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        init(&root, None).unwrap();
        (dir, root)
    }

    pub(crate) fn ask(root: &Path, req: Request) -> Result<Value> {
        handle_safely(&mut None, None, None, root, req).map(|a| a.result)
    }

    /// Item `number`, made through `item.create`.
    pub(crate) fn create(root: &Path, number: &str) -> Value {
        ask(
            root,
            Request::ItemCreate {
                fields: Default::default(),
                number: Some(number.into()),
                next: None,
                expected_revision: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn init_writes_the_manifest_and_attributes_once() {
        let (_d, root) = catalogue();
        let m = Manifest::read(&std::fs::read(root.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(m.default_unit, Unit::Mm);
        let attrs = std::fs::read_to_string(root.join(".gitattributes")).unwrap();
        assert!(
            attrs.contains("items/*/*.json merge=ryuplm diff=ryuplm text eol=lf"),
            "{attrs}"
        );
        assert!(
            attrs.contains("documents/*/*.json merge=ryuplm diff=ryuplm text eol=lf"),
            "{attrs}"
        );
        assert!(
            attrs.contains("documents/*/*/** -text -diff -merge"),
            "{attrs}"
        );
        assert_eq!(init(&root, None).unwrap_err().code, Code::ProjectExists);
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("ryucad.json"), "{}").unwrap();
        assert_eq!(
            init(other.path(), None).unwrap_err().code,
            Code::ProjectExists
        );
    }

    #[test]
    fn info_names_the_catalogue() {
        let (_d, root) = catalogue();
        let v = ask(&root, Request::ProjectInfo {}).unwrap();
        assert_eq!(v["items"], 0);
        assert_eq!(v["revision"].as_str().unwrap().len(), 32);
        assert_eq!(v["default_unit"], "mm");
        assert_eq!(v["currency"], serde_json::Value::Null, "no currency set");
        assert_eq!(v["schema"], 1);
    }

    #[test]
    fn people_point_and_agents_show() {
        use ryu_session::live::{Kind, SelectMode, Style};
        let (_d, root) = catalogue();
        for n in ["A-1", "B-1"] {
            ask(
                &root,
                Request::ItemCreate {
                    fields: Default::default(),
                    number: Some(n.into()),
                    next: None,
                    expected_revision: None,
                },
            )
            .unwrap();
        }
        let line = ask(
            &root,
            Request::BomAdd {
                item: "A-1".into(),
                fields: serde_json::from_value(json!({"child": "B-1", "quantity": "2"})).unwrap(),
                expected_revision: None,
            },
        )
        .unwrap()["line"]
            .as_str()
            .unwrap()
            .to_owned();
        let a = ask(&root, Request::ItemShow { item: "A-1".into() }).unwrap()["item"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut slot = None;
        let mut live = Live::<Plm>::new();
        let dana = live.hello(Kind::Human, Some("Dana"), None).unwrap();
        let mut at = |live: &mut Live<Plm>, me: Option<&str>, r: Request| {
            handle_safely(&mut slot, Some(live), me, &root, r).map(|a| a.result)
        };
        // The person picks by number; the session keeps the ID.
        let s = at(
            &mut live,
            Some(&dana),
            Request::SelectionSet {
                refs: vec!["item/A-1".into()],
                mode: SelectMode::Replace,
            },
        )
        .unwrap();
        assert_eq!(s["selection"], json!([format!("item/{a}")]));
        // An agent reads what the one person points at.
        let g = at(&mut live, None, Request::SelectionGet { participant: None }).unwrap();
        assert_eq!(g["participant"], json!(dana));
        assert_eq!(g["objects"][0]["number"], "A-1");
        // An agent shows a line: the person's item opens at its BOM.
        let v = at(
            &mut live,
            None,
            Request::ViewShow {
                reference: format!("item/A-1/line/{line}"),
                participant: None,
            },
        )
        .unwrap();
        assert_eq!(v["shown"], json!([dana]));
        assert_eq!(v["tab"], "bom");
        let view = at(&mut live, None, Request::ViewGet { participant: None }).unwrap();
        assert_eq!(view["view"]["item"], json!(a));
        assert_eq!(view["view"]["tab"], "bom");
        assert_ne!(view["view"]["shown_by"], json!(dana));
        assert_eq!(
            live.get(&dana).unwrap().selection,
            [format!("item/{a}/line/{line}")]
        );
        // The person's own view, its filter checked.
        let e = at(
            &mut live,
            Some(&dana),
            Request::ViewSet {
                item: None,
                eco: None,
                tab: Some("scene".into()),
                list: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let mine = at(
            &mut live,
            Some(&dana),
            Request::ViewSet {
                item: Some("B-1".into()),
                eco: None,
                tab: Some("findings".into()),
                list: Some(crate::view::List {
                    sort: Some("number".into()),
                    ..Default::default()
                }),
            },
        )
        .unwrap();
        assert_eq!(mine["view"]["shown_by"], json!(dana));
        // Highlights and status take references the same way.
        let h = at(
            &mut live,
            None,
            Request::HighlightSet {
                refs: vec!["item/A-1".into()],
                style: Style::Pending,
                label: None,
            },
        )
        .unwrap();
        assert_eq!(h["highlights"][0]["entities"], json!([format!("item/{a}")]));
        let st = at(
            &mut live,
            None,
            Request::ActivitySet {
                status: "renumbering".into(),
                refs: vec!["item/A-1".into()],
            },
        )
        .unwrap();
        assert_eq!(st["status"]["text"], "renumbering");
        assert!(
            at(&mut live, None, Request::HighlightClear { style: None }).unwrap()["highlights"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        // An ECO shown opens it at the ECOs tab; a person's view names it.
        let e = at(
            &mut live,
            None,
            Request::EcoCreate {
                fields: crate::ecos::New {
                    title: Some("Thicker".into()),
                    ..Default::default()
                },
                number: Some("ECO-00001".into()),
                next: None,
                request: None,
                expected_revision: None,
            },
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let v = at(
            &mut live,
            None,
            Request::ViewShow {
                reference: "eco/ECO-00001".into(),
                participant: None,
            },
        )
        .unwrap();
        assert_eq!(
            (v["eco"].clone(), v["tab"].clone()),
            (json!(e), json!("ecos"))
        );
        let view = at(&mut live, None, Request::ViewGet { participant: None }).unwrap();
        assert_eq!(view["view"]["eco"], json!(e));
        assert_eq!(live.get(&dana).unwrap().selection, [format!("eco/{e}")]);
        let mine = at(
            &mut live,
            Some(&dana),
            Request::ViewSet {
                item: None,
                eco: Some("ECO-00001".into()),
                tab: Some("ecos".into()),
                list: None,
            },
        )
        .unwrap();
        assert_eq!(mine["view"]["eco"], json!(e), "kept by ID");
        // Nothing of it in process.
        for r in [
            Request::SelectionGet { participant: None },
            Request::ViewShow {
                reference: "item/A-1".into(),
                participant: None,
            },
            Request::RequestCancel {
                token: "t".into(),
                name: None,
            },
        ] {
            assert_eq!(ask(&root, r).unwrap_err().code, Code::NoLiveSession);
        }
    }

    /// #1310: a daemon's write is logged from what it wrote alone: each
    /// catalogue file as the disk held it when first touched and as the
    /// session holds it now, untracked files and a file made and removed
    /// left out; and nothing is kept for a subscriber nobody is.
    #[test]
    fn a_daemons_write_is_logged_from_the_files_it_wrote() {
        use ryu_doc::source::{keep_found_under, remove_file, take_found, write_atomic};
        let (_d, root) = catalogue();
        let first = create(&root, "100-0001");
        let id = first["item"]["id"].as_str().unwrap().to_owned();
        let path = crate::ids::item_path(&crate::id::Id::parse(&id, "item").unwrap());
        let disk_before = std::fs::read(root.join(&path)).unwrap();
        keep_found_under(&root);
        write_atomic(&root.join(&path), "{\"mine\": 1}").unwrap();
        write_atomic(&root.join(&path), "{\"mine\": 2}").unwrap();
        write_atomic(&root.join("cache.bin"), "untracked").unwrap();
        write_atomic(&root.join("items/zz/brief.json"), "made").unwrap();
        remove_file(&root.join("items/zz/brief.json")).unwrap();
        let after: ryu_session::fresh::Files = [(
            path.clone(),
            std::sync::Arc::<[u8]>::from(&b"{\"mine\": 2}"[..]),
        )]
        .into_iter()
        .collect();
        let got = found_changes(&root, take_found(&root), &after);
        assert_eq!(
            got.len(),
            1,
            "{:?}",
            got.iter().map(|c| &c.path).collect::<Vec<_>>()
        );
        assert_eq!(got[0].path, path);
        assert_eq!(got[0].before.as_deref(), Some(&disk_before[..]));
        assert_eq!(got[0].after.as_deref(), Some(&b"{\"mine\": 2}"[..]));
        // Through the daemon's path: the edit's entry holds its one file.
        std::fs::write(root.join(&path), &disk_before).unwrap();
        let mut slot = Some(Session::open(&root).unwrap());
        let mut live = Live::<Plm>::new();
        let edit =
            Request::from_rpc("item.edit", Some(json!({"item": id, "name": "Edited"}))).unwrap();
        handle_safely(&mut slot, Some(&mut live), None, &root, edit).unwrap();
        let e = live.log.entries().last().expect("the edit is logged");
        assert_eq!(e.method, "item.edit");
        let paths: Vec<&str> = e.files.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, [path.as_str()]);
        assert_eq!(e.files[0].before.as_deref(), Some(&disk_before[..]));
        assert!(
            live.seen.revisions.is_none(),
            "nobody watches: nothing kept"
        );
    }

    /// #2662: a write that panics between two files says which it wrote,
    /// one after another and on threads alike.
    #[test]
    fn a_write_stopped_partway_names_its_files() {
        for n in [3, 70] {
            let (_d, root) = catalogue();
            for i in 0..n {
                create(&root, &format!("A-{i}"));
            }
            let mut slot = Some(Session::open(&root).unwrap());
            let files = slot.as_ref().unwrap().files();
            let items = files.iter().filter(|(p, _)| p.starts_with("items/"));
            let mut writes = crate::write::Writes(Vec::new());
            for (p, b) in items {
                let mut v: Value = serde_json::from_slice(b).unwrap();
                v["name"] = json!("Renamed");
                let text = crate::canonical::to_string(&v);
                writes.0.push((p.clone(), Some(text)));
            }
            assert_eq!(writes.0.len(), n);
            let first = writes.0[0].0.clone();
            let at = first.split('/').fold(root.clone(), |p, s| p.join(s));
            ryu_doc::testing::panic_after_writing(&at);
            let stopped = guarded(&mut slot, &root, false, |s| {
                crate::write::commit(s, "a test", writes)
            });
            let e = stopped.expect_err("it stops partway");
            let e = e.answer(None::<&mut Live<Plm>>, None, None);
            let names = |k: &str| e.details[k].as_array().unwrap().clone();
            let (written, unwritten) = (names("written"), names("unwritten"));
            assert!(written.contains(&json!(first)), "{written:?}");
            assert!(!unwritten.is_empty() && !unwritten.contains(&json!(first)));
            assert_eq!(written.len() + unwritten.len(), n);
            assert!(e.message.contains("stopped after writing"), "{}", e.message);
            assert!(e.message.contains("`git restore <file>`"), "{}", e.message);
            assert!(slot.is_none());
        }
    }

    #[test]
    fn revisions_are_computed_once_per_generation() {
        let (_d, root) = catalogue();
        let mut slot = None;
        handle_safely(&mut slot, None, None, &root, Request::ProjectInfo {}).unwrap();
        let s = slot.as_ref().unwrap();
        let a = s.revisions();
        assert!(
            std::sync::Arc::ptr_eq(&a, &s.revisions()),
            "kept while nothing moves"
        );
        handle_safely(
            &mut slot,
            None,
            None,
            &root,
            Request::ItemCreate {
                fields: Default::default(),
                number: Some("A-1".into()),
                next: None,
                expected_revision: None,
            },
        )
        .unwrap();
        handle_safely(&mut slot, None, None, &root, Request::ProjectInfo {}).unwrap();
        let b = slot.as_ref().unwrap().revisions();
        assert!(!std::sync::Arc::ptr_eq(&a, &b));
        assert_eq!(b.len(), a.len() + 1, "the new item is in it");
    }
}
