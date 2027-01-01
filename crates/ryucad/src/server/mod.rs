//! The request handlers. The daemon and the in-process CLI both call
//! [`handle`], so they give the same answers.

use crate::activity::{self, EntryKind};
use crate::config;
use crate::doc::files::Manifest;
use crate::doc::id::Id;
use crate::doc::project::{MANIFEST, write_json};
use crate::error::{Code, Error, Result};
use crate::live::{self, Live};
use crate::notify::Topic;
use crate::proto::{Answer, Request, Transfer};
use crate::session::Session;
use crate::units::Unit;
use crate::view::StandardView;
use ryu_session::job::Job;
use ryu_session::stopped::{self, Stopped};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

use crate::budget::mesh_budget;
use crate::part::part_report;
use crate::scene::{DrawExplode, DrawMotion, RenderAsk, WindowXray, render_noting};

mod annotation;
mod assembly;
mod cache;
mod components;
mod ensure;
mod feature;
mod git;
mod part;
mod pdm;
mod rerun;
mod route;
mod session;
mod view;

use part::rebuild;
pub(crate) use route::dispatch;
use view::{flat_alone, mesh_binary, mesh_flat_binary, mesh_pending, wanted};

/// Creates a project in `root`. Not a session request: there is no
/// project to open until this has run.
pub fn init(root: &Path, default_unit: Option<Unit>) -> Result<Value> {
    let manifest = root.join(MANIFEST);
    if manifest.exists() {
        return Err(Error::new(
            Code::ProjectExists,
            format!("{} already holds a project", root.display()),
        )
        .with("path", root));
    }
    let m = Manifest::new(default_unit.unwrap_or(Unit::Mm));
    // no session: there is no project to open until init has run
    write_json(&manifest, &m.to_json())?;
    crate::drivers::write_attributes(root)?;
    Ok(json!({"root": root, "default_unit": m.default_unit}))
}

/// Answers one request against `session`, after bringing it up to date
/// with the files, as a run with no daemon does.
pub fn handle(session: &mut Session, req: Request) -> Result<Value> {
    handle_live(session, None, None, req)
}

/// Answers one request. `live` is the daemon's live session (`None` in
/// process) and `me` the participant asking, if its connection said hello.
pub fn handle_live(
    session: &mut Session,
    live: Option<&mut Live>,
    me: Option<&str>,
    req: Request,
) -> Result<Value> {
    answer_live(session, live, me, req)
        .and_then(Answer::into_json)
        .map(|a| a.result)
}

/// Why `me`, a human in a mode that doesn't allow it, may not send `req`
/// (design 374, question 198); `None` for agents, connections that said
/// no hello, and requests any mode may send.
pub fn mode_refusal(live: Option<&Live>, me: Option<&str>, req: &Request) -> Option<Error> {
    let method = req.method();
    match (live, me, req.needs()) {
        (Some(l), Some(me), Some(needs)) => match l.get(me) {
            Ok(p) if p.kind == live::Kind::Human && !needs.contains(&p.view.mode) => Some(
                Error::new(
                    Code::ParticipantMode,
                    format!(
                        "{} is in {} mode: {method} needs {}",
                        p.name,
                        p.view.mode.as_str(),
                        needs
                            .iter()
                            .map(|m| m.as_str())
                            .collect::<Vec<_>>()
                            .join(" or ")
                    ),
                )
                .with("participant", &p.id)
                .with("mode", p.view.mode)
                .with("needs", needs),
            ),
            _ => None,
        },
        _ => None,
    }
}

/// [`handle_live`], with any bytes the answer carries.
pub fn answer_live(
    session: &mut Session,
    mut live: Option<&mut Live>,
    me: Option<&str>,
    mut req: Request,
) -> Result<Answer> {
    // A write starts from the disk as it is, events late or not (#1373).
    if live.is_some() && req.mutates() {
        ryu_session::fresh::next_check_writes();
    }
    let external = ryu_session::fresh::before_request(|| session.refresh_changes())?;
    let mut changed = !external.is_empty();
    let epoch = session.epoch();
    let before = live.as_deref().map(Live::snapshot);
    if let Some(l) = live.as_deref_mut() {
        if changed {
            activity::record_external(l, external);
        }
        if let Some(me) = me {
            l.touch(me);
        }
    }
    let mutates = req.mutates();
    // A branch switch changes files the way an outside change does: the
    // selections are pruned after it.
    let switches = matches!(req, Request::BranchSwitch { .. });
    // A daemon keeps what its writes change, for the log and for undo;
    // undo and redo log themselves.
    let (method, params) = (req.method(), req.params());
    // A human's window writes only in the mode that allows it (design
    // 374, question 198); agents, and connections that said no hello,
    // write as they always have.
    let refused = mode_refusal(live.as_deref(), me, &req);
    let logs_itself = matches!(req, Request::Undo { .. } | Request::Redo { .. });
    let writes = mutates && refused.is_none();
    let reads = activity::ReadsOnly::begin(session.root(), mutates || switches);
    let mut first = rerun::check(&method, writes && !logs_itself);
    let mut tries = 1;
    let (result, files_before, found) = loop {
        if !writes {
            let result = match &refused {
                Some(e) => Err(e.clone()),
                None => answer_once(session, live.as_deref_mut(), me, req),
            };
            break (result, None, Default::default());
        }
        // Each file is replaced only while it holds what is read here
        // (#2747), and what it held is kept (#1373).
        let files_before = session.files();
        rerun::expect(session);
        let ask = (req.clone(), session.prefetched_mut().clone());
        let result = answer_once(session, live.as_deref_mut(), me, req);
        let Some(met) = rerun::changed(session, &mut first, &method, &files_before, &result) else {
            let found = activity::take_found(session.root());
            break (result, Some(files_before), found);
        };
        // Somebody saved a file since it was read: theirs is kept, what
        // this try wrote is taken back, and the request runs again on top.
        let external = rerun::take_back(session, &files_before, met.is_some())?;
        if !external.is_empty() {
            changed = true;
            if let Some(l) = live.as_deref_mut() {
                activity::record_external(l, external);
            }
        }
        if let Some(path) = met {
            if tries == rerun::TRIES {
                break (
                    Err(rerun::conflict(session.root(), &path)),
                    None,
                    Default::default(),
                );
            }
            tries += 1;
            // It has written nothing now, so a cancel stops it.
            session.job().starts_again();
            if let Err(e) = session.job().check() {
                break (Err(e), None, Default::default());
            }
        }
        req = ask.0;
        *session.prefetched_mut() = ask.1;
    };
    let result = noted_and_measured(session, &method, result);
    reads.end::<crate::Cad>(&method);
    // A batch whose write pass failed part way has written what it wrote:
    // that is logged too, so `undo` takes it back (design 603). A refused
    // batch wrote nothing, so logs nothing.
    // So is an ensure, which is one batch.
    let logged = (result.is_ok() || method == "batch" || method == "part.ensure") && !logs_itself;
    let mut result = result;
    if let (Some(l), Some(was)) = (live.as_deref_mut(), &files_before) {
        assembly::hide_deleted(l, session, was);
    }
    if let (Some(l), Some(files_before), true) = (live.as_deref_mut(), files_before, logged) {
        let after = session.files();
        let before = activity::as_found(files_before, &after, session.root(), found);
        let files = activity::diff(&before, &after);
        let who = l.caller(me);
        if !files.is_empty() {
            activity::record(l, EntryKind::Change, &who, &method, params, None, files);
        } else if method == "release.sync" {
            activity::record(l, EntryKind::Refs, &who, &method, params, None, files);
        }
    }
    if let (Some(l), Some(before)) = (live, before) {
        // Entities that no longer exist drop out of every selection.
        if changed || mutates || switches {
            l.prune(|r| r.resolve(session).is_ok());
            orbit_follow(l, session);
        }
        l.announce(&before);
        // Which announcement a window's answer about a participant is as
        // of: notifications reach it on another connection, and an older
        // one may come after the answer (#2666).
        if me.is_some_and(|m| l.get(m).is_ok_and(|p| p.kind == live::Kind::Human))
            && let Ok(a) = &mut result
            && let Some(seq) = a.result["participant"].as_str().and_then(|id| l.seq(id))
        {
            a.result["seq"] = json!(seq);
        }
        // A window's own write is told before it is answered, as it was
        // before #849: the window's next write names the revision this
        // one made, so it must not wait on the watcher's quiet. A window
        // is a human participant that is subscribed; agents share a name
        // (`ryucad watch` and a script are both `agent` by default), so
        // an agent's write is never told on its path.
        let own = (mutates || switches)
            && me.is_some_and(|m| {
                l.get(m).is_ok_and(|p| p.kind == live::Kind::Human) && l.hub.watches(m)
            });
        if l.hub.is_watched() && !own {
            // Subscribers hear of it from the daemon's watcher once the
            // daemon is quiet, or within `daemon.publish_max_ms` (#849,
            // design 698): a script's write never waits on what a window
            // wants told, and a burst is told in a few notifications.
            // Activity and participants (above) are still sent on the
            // request.
            if changed || mutates || switches || session.epoch() != epoch {
                l.coalesce.mark(std::time::Instant::now());
            }
            // A compare with another worktree that just started is read
            // from here: its files as they are now are what the window's
            // diff reads next, so a change after it is news (#849: the
            // watcher's next publish may come after that change).
            if compared_new(l) {
                compared(l, session, true);
            }
        } else {
            // Nobody to tell: only noted, so a subscriber hears of what
            // changes from then on. Or a window's own write, told now,
            // with whatever the watcher had yet to publish.
            let t = std::time::Instant::now();
            publish(l, session);
            l.coalesce.clear();
            l.timings.publish(&method, t.elapsed());
        }
        // What the request used may go now that it has answered.
        session.trim();
    }
    result
}

/// One try of a request, its files up to date.
fn answer_once(
    session: &mut Session,
    mut live: Option<&mut Live>,
    me: Option<&str>,
    req: Request,
) -> Result<Answer> {
    match req {
        Request::MeshGet {
            part,
            feature,
            features,
            quality,
            transfer: Some(t @ (Transfer::Binary | Transfer::Compact)),
            rev,
            flat: Some(solid),
            before,
        } => view::before_alone(before.as_deref(), true, &features)
            .and_then(|()| flat_alone(feature.as_deref(), &features, quality.as_deref()))
            .and_then(|()| {
                mesh_flat_binary(
                    session,
                    &part,
                    &solid,
                    rev.as_deref(),
                    t == Transfer::Compact,
                )
            })
            .and_then(|mut a| {
                a.result = versioned(Ok(a.result))?;
                Ok(a)
            }),
        Request::MeshGet {
            part,
            feature,
            features,
            quality,
            transfer: Some(t @ (Transfer::Binary | Transfer::Compact)),
            rev,
            flat: None,
            before: Some(reader),
        } => view::before_alone(Some(&reader), false, &features)
            .and_then(|()| session.at(rev.as_deref()))
            .and_then(|(commit, s)| {
                let compact = t == Transfer::Compact;
                let mut a = view::mesh_before_binary(
                    s,
                    &part,
                    feature.as_deref(),
                    &reader,
                    quality.as_deref(),
                    compact,
                )?;
                a.result = versioned(noted(Ok(a.result), commit))?;
                Ok(a)
            }),
        Request::MeshGet {
            part,
            feature,
            features,
            quality,
            transfer: Some(t @ (Transfer::Binary | Transfer::Compact)),
            rev,
            flat: None,
            before: None,
        } => session.at(rev.as_deref()).and_then(|(commit, s)| {
            let only = wanted(feature.as_deref(), &features);
            let compact = t == Transfer::Compact;
            let mut a = mesh_binary(s, &part, only.as_ref(), quality.as_deref(), compact)?;
            a.result = versioned(noted(Ok(a.result), commit))?;
            Ok(a)
        }),
        Request::Render {
            part,
            camera,
            participant,
            view,
            width,
            height,
            highlight,
            edges,
            labels,
            sketches,
            datums,
            threads,
            rev,
            frame,
            compare,
            hidden,
            xray,
            see_through,
            origin,
            appearance,
            section,
            explode,
            fraction,
            motion,
            interference,
            annotations,
            annotation,
            flat,
        } => {
            let annotation = match annotation {
                None => None,
                Some(_) if camera.is_some() || view.is_some() => {
                    return Err(Error::new(
                        Code::Usage,
                        "--annotation renders its own view: give no camera or view",
                    ));
                }
                Some(id) => {
                    let a = crate::annotation::one(session, &id, None)?;
                    if a.view.is_none() {
                        return Err(Error::new(
                            Code::InvalidParam,
                            format!("annotation {id} keeps no view to render"),
                        )
                        .with("annotation", &id));
                    }
                    Some(a)
                }
            };
            // A flat pattern's render draws one solid flat: no section or
            // explode applies, the request's own refused and the window's
            // left out.
            if flat.is_some() {
                for (param, given) in [
                    ("section", section.is_some()),
                    ("explode", explode.is_some() || fraction.is_some()),
                    ("motion", motion.is_some() || interference),
                ] {
                    if given {
                        return Err(Error::new(
                            Code::InvalidParam,
                            format!("{param} doesn't apply to a flat pattern's render"),
                        )
                        .with("param", param));
                    }
                }
            }
            let (section, explode, motion, interference) = if flat.is_some() {
                (
                    Some(Vec::new()),
                    Some(String::new()),
                    Some(String::new()),
                    false,
                )
            } else {
                (section, explode, motion, interference)
            };
            // A named view brings the planes and the explode it saved,
            // unless the request names its own.
            let named = match (&camera, view.as_deref()) {
                (None, Some(v)) if StandardView::named(v).is_none() => {
                    let focus = live
                        .as_deref()
                        .and_then(|l| l.get(participant.as_deref()?).ok()?.view.focus.clone());
                    let at = crate::views::part_for(session, part.as_deref(), focus.as_ref())?;
                    Some(crate::views::named_saved(session, at.as_ref(), v)?)
                }
                _ => None,
            };
            let saved_sections: Option<Vec<crate::section::Plane>> = match &annotation {
                Some(a) => Some(
                    a.view
                        .as_ref()
                        .expect("checked")
                        .sections
                        .iter()
                        .map(|s| crate::section::Plane {
                            origin_m: s.origin_m,
                            normal: s.normal,
                        })
                        .collect(),
                ),
                None => named.as_ref().map(|s| s.sections.clone()),
            };
            let explode = match &named {
                Some(saved) => explode.or_else(|| {
                    Some(
                        saved
                            .explode
                            .as_ref()
                            .map_or_else(String::new, |s| s.explode.to_string()),
                    )
                }),
                None => explode,
            };
            let fraction = fraction.or(named
                .as_ref()
                .and_then(|s| s.explode.as_ref())
                .map(|s| s.fraction));
            // An explode and a motion are never drawn together.
            if explode.as_deref().is_some_and(|e| !e.is_empty())
                && motion.as_deref().is_some_and(|m| !m.is_empty())
            {
                return Err(Error::new(
                    Code::InvalidParam,
                    "draw an explode or a motion, not both",
                )
                .with("param", "motion"));
            }
            // The participant's shown motion, unless the request (or a
            // named view) names an explode or a motion.
            let shown_motion = match live.as_deref_mut() {
                Some(l) if motion.is_none() && explode.is_none() => {
                    let who = l.view_target(participant.as_deref(), me)?;
                    l.get(&who)?.view.motion.clone()
                }
                _ => None,
            };
            // The participant's shown explode, unless one (or a motion) is
            // named.
            let shown = match live.as_deref_mut() {
                Some(l) if explode.is_none() && motion.is_none() => {
                    let who = l.view_target(participant.as_deref(), me)?;
                    l.get(&who)?.view.explode.clone()
                }
                _ => None,
            };
            if let Some(f) = fraction
                && !(0.0..=1.0).contains(&f)
            {
                return Err(
                    if motion.as_deref().is_some_and(|m| !m.is_empty()) || shown_motion.is_some() {
                        crate::playback::bad_fraction(f)
                    } else {
                        Error::new(
                            Code::InvalidParam,
                            "an explode's fraction is from 0 (assembled) to 1 (exploded)",
                        )
                        .with("fraction", f)
                    },
                );
            }
            let explode = match (explode, shown) {
                (Some(e), _) if e.is_empty() => None,
                (Some(e), _) => Some(DrawExplode {
                    shown: None,
                    id: e,
                    fraction: fraction.unwrap_or(1.0),
                }),
                (None, Some(s)) => Some(DrawExplode {
                    shown: Some(s.part),
                    id: s.explode.to_string(),
                    fraction: fraction.unwrap_or(s.fraction),
                }),
                (None, None) => None,
            };
            let motion = match (motion, shown_motion) {
                (Some(m), _) if m.is_empty() => None,
                (Some(m), _) => Some(DrawMotion {
                    shown: None,
                    id: m,
                    fraction: fraction.unwrap_or(0.0),
                    interference,
                }),
                (None, Some(s)) => Some(DrawMotion {
                    shown: Some(s.part),
                    id: s.motion.to_string(),
                    fraction: fraction.unwrap_or(s.fraction),
                    interference,
                }),
                (None, None) => None,
            };
            if interference && motion.is_none() {
                return Err(Error::new(
                    Code::InvalidParam,
                    "interference paints a motion's collisions: name a motion, or show one",
                )
                .with("param", "interference"));
            }
            // What the participant's window cuts away, as it hides.
            let sections = match (section, saved_sections) {
                (Some(args), _) => crate::section::resolve_all(session, &args, "/section")?,
                (None, Some(saved)) => saved,
                (None, None) => match live.as_deref_mut() {
                    Some(l) => {
                        let who = l.view_target(participant.as_deref(), me)?;
                        l.get(&who)?.view.sections.clone()
                    }
                    None => Vec::new(),
                },
            };
            // What the participant's window hides, else the one human's
            // (where an agent's `hide` went), else the caller's; whose, so
            // the render can say what that left out (#1457).
            let (hidden, hidden_from) = match hidden {
                Some(refs) => (crate::visibility::reach_all(session, &refs)?, None),
                None => match live.as_deref_mut() {
                    Some(l) => {
                        let who = l.view_target(participant.as_deref(), me)?;
                        let p = l.get(&who)?;
                        (p.view.hidden.clone(), Some((who.clone(), p.name.clone())))
                    }
                    None => (Default::default(), None),
                },
            };
            // A window's X-ray never changes a render: it says so.
            let xray_from = match live.as_deref_mut() {
                Some(l) if !xray && see_through.is_empty() => {
                    let who = l.view_target(participant.as_deref(), me)?;
                    Some(WindowXray::of(l.get(&who)?, &who))
                }
                _ => None,
            };
            let see_through = crate::visibility::through_all(session, &see_through)?;
            let target = participant.as_deref().map(|p| (p, live.as_deref()));
            // An annotation's render shows the model its marks name, else
            // its first pin's part.
            let part = part.or_else(|| {
                let a = annotation.as_ref()?;
                let p = match &a.marks {
                    Some(m) => m.part.to_string(),
                    None => a.pins.first()?.part().to_owned(),
                };
                (!p.is_empty()).then_some(p)
            });
            // A participant's render shows what their window shows.
            let part = part.or_else(|| {
                let l = live.as_deref()?;
                Some(
                    l.get(participant.as_deref()?)
                        .ok()?
                        .view
                        .focus
                        .as_ref()?
                        .to_string(),
                )
            });
            let shown = match live.as_deref() {
                Some(l) => l
                    .participants()
                    .flat_map(|p| p.highlights.clone())
                    .collect(),
                None => Vec::new(),
            };
            let ask = RenderAsk {
                part,
                camera,
                view,
                width: width.unwrap_or(800),
                height: height.unwrap_or(600),
                highlight,
                edges: edges.unwrap_or(true),
                labels: labels.unwrap_or(false),
                sketches: sketches.into(),
                datums: datums.unwrap_or(true),
                threads: threads.unwrap_or(true),
                rev,
                frame,
                compare,
                hidden,
                hidden_from,
                xray,
                see_through,
                xray_from,
                origin,
                appearance: appearance.unwrap_or(true),
                sections,
                explode,
                motion,
                annotations,
                flat,
                camera_m: annotation
                    .as_ref()
                    .and_then(|a| a.view.as_ref())
                    .map(crate::view::Camera::from),
                annotation,
                pick: false,
            };
            render_noting(session, target, shown, ask)
        }
        Request::Export {
            part,
            rev,
            format,
            out,
            schema,
            unit,
            time_stamp,
            file_name,
            chord,
            angle,
            max_edge,
            ascii,
            brep,
            mesh,
            pipe_tolerance,
            skip_failing,
            appearance,
            properties,
            solid,
            notes,
            fixed,
            bends,
        } => crate::export::export(
            session,
            crate::export::Ask {
                part,
                rev,
                format,
                out,
                schema,
                unit,
                time_stamp,
                file_name,
                chord,
                angle,
                max_edge,
                ascii,
                brep,
                mesh,
                pipe_tolerance,
                skip_failing,
                appearance,
                properties,
                solid,
                notes,
                fixed,
                bends,
            },
        ),
        Request::DrawingRender {
            part,
            drawing,
            rev,
            sheet,
            format,
            scale,
        } => session.at(rev.as_deref()).and_then(|(commit, s)| {
            let mut a = crate::drawing::request::render(
                s,
                &part,
                &drawing,
                sheet.as_deref(),
                format.as_deref(),
                scale,
            )?;
            a.result = noted(Ok(a.result), commit)?;
            Ok(a)
        }),
        Request::DrawingExport {
            part,
            drawing,
            rev,
            sheet,
            format,
            out,
            unit,
        } => session.at(rev.as_deref()).and_then(|(commit, s)| {
            let mut a = crate::drawing::request::export(
                s,
                &part,
                &drawing,
                sheet.as_deref(),
                format.as_deref(),
                out.as_deref(),
                unit.as_deref(),
            )?;
            a.result = noted(Ok(a.result), commit)?;
            Ok(a)
        }),
        Request::ReleasePackage {
            part,
            label,
            out,
            into,
            formats,
        } => crate::package::package(
            session,
            crate::package::Ask {
                part,
                label,
                out,
                into,
                formats,
            },
        ),
        Request::ManufacturePackage {
            part,
            service,
            process,
            quantity,
            rev,
            within,
            out,
            into,
        } => crate::manufacture::package(
            session,
            crate::manufacture::Ask {
                part,
                service,
                process,
                quantity,
                rev,
                within,
                out,
                into,
            },
        ),
        Request::BomGet {
            part,
            rev,
            flat,
            depth,
            format: Some(format),
            prices,
            out,
        } if format == "xlsx" => crate::bom::workbook_answer(
            session,
            &crate::bom::Ask {
                part: part.as_deref(),
                rev: rev.as_deref(),
                flat,
                depth,
                format: Some(&format),
                prices,
            },
            out.as_deref(),
        ),
        Request::Rebuild { part, rev } => session.at(rev.as_deref()).and_then(|(commit, s)| {
            rebuild(s, part.as_deref(), commit.as_deref())
                .map_err(|e| noted(Err(e), commit).expect_err("an error"))
        }),
        Request::AppearanceGet {
            part,
            participant,
            rev,
        } => view::appearance_get(session, live, part, participant, rev),
        req => dispatch(session, live, me, req).map(Answer::json),
    }
}

/// `result` with the session's notes about it as warnings, and every
/// length in the project's unit too.
fn noted_and_measured(
    session: &mut Session,
    method: &str,
    result: Result<Answer>,
) -> Result<Answer> {
    // A stale annotation's revision says so in the answer.
    let notes = session.caches_mut().take_rev_warnings();
    let result = match result {
        Ok(mut a) if !notes.is_empty() && a.raw.is_none() => {
            let mut list = a
                .result
                .get("warnings")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for n in notes {
                if !list.contains(&n) {
                    list.push(n);
                }
            }
            a.result["warnings"] = json!(list);
            Ok(a)
        }
        r => r,
    };
    // Every length in the project's unit too, in every answer (#1637,
    // Q2213): a batch's ops' and rebuild's reports included. Debug builds
    // check it, so every test's request is a walk.
    result.map(|mut a| {
        let unit = session.project().manifest.default_unit;
        crate::measure::with_units(&mut a.result, unit, &[]);
        // A raw answer (rebuild's, appearance's) is judged as its text reads.
        #[cfg(debug_assertions)]
        {
            let text = match &a.raw {
                Some(crate::proto::Raw::Result(t)) => Some(t),
                Some(crate::proto::Raw::Error { details, .. }) => Some(details),
                None => None,
            };
            let raw = text.and_then(|t| serde_json::from_str::<Value>(t).ok());
            if let Err(k) = crate::measure::check_units(raw.as_ref().unwrap_or(&a.result)) {
                panic!("{method} answers {k} in metres alone (#1637)");
            }
        }
        a
    })
}

/// Each participant's `orbit_about` that was taken from an entity,
/// resolved again after a change (#1275): it moves with its entity, and
/// goes when its entity does, as a selection's entries do.
fn orbit_follow(l: &mut Live, session: &mut Session) {
    let held: Vec<(String, String)> = l
        .participants()
        .filter_map(|p| {
            Some((
                p.id.clone(),
                p.view.orbit_about.as_ref()?.reference.clone()?,
            ))
        })
        .collect();
    for (id, r) in held {
        let now = crate::geometry::orbit_about(session, &r)
            .ok()
            .map(|(point_m, axis)| crate::live::OrbitAbout {
                reference: Some(r.clone()),
                point_m,
                axis,
            });
        if let Ok(p) = l.get_mut(&id) {
            p.view.orbit_about = now;
        }
    }
}

/// [`handle_live`] behind a panic boundary. `slot` holds the session
/// between requests; it is opened on first use, and dropped after a panic
/// so the next request starts again from the files. The live session is
/// kept: who is attached doesn't depend on the files.
pub fn handle_safely(
    slot: &mut Option<Session>,
    live: Option<&mut Live>,
    me: Option<&str>,
    root: &Path,
    req: Request,
) -> Result<Answer> {
    handle_job(slot, live, me, root, req, &Job::default())
}

/// [`handle_safely`] for a request with a job: its progress goes where
/// the job sends it, and it stops at its next boundary once cancelled
/// (`cancelled`). The session holds the job while it answers, and no job
/// after.
pub fn handle_job(
    slot: &mut Option<Session>,
    live: Option<&mut Live>,
    me: Option<&str>,
    root: &Path,
    req: Request,
    job: &Job,
) -> Result<Answer> {
    handle_job_raw(slot, live, me, root, req, job).and_then(Answer::into_json)
}

/// [`handle_job`] for the daemon: an answer written as text (a
/// rebuild's report, #533) stays text, for the response line to carry.
pub fn handle_job_raw(
    slot: &mut Option<Session>,
    live: Option<&mut Live>,
    me: Option<&str>,
    root: &Path,
    req: Request,
    job: &Job,
) -> Result<Answer> {
    let watch = live.is_some();
    let mut live = live;
    let asked = req.mutates().then(|| (req.method(), req.params()));
    let writes = req.mutates() || req.writes();
    guarded(slot, root, watch, |s| {
        if writes {
            s.note_write();
        }
        s.set_job(job.clone());
        // A `config set heal.budget` or `edit.budget` in another process
        // reaches this session at its next request.
        s.set_heal_budget(crate::session::heal_budget());
        s.set_edit_budget(crate::session::edit_budget());
        let a = answer_live(s, live.as_deref_mut(), me, req);
        s.set_job(Job::default());
        // A write a cancel came too late for says so, as a daemon's does.
        // A failure written as text is a failure, which settling leaves.
        let a = match a {
            Ok(a) if a.fails() => return Ok(a),
            a => a,
        };
        job.settle(a).map(|mut a| {
            if job.ignored() && a.result.is_object() {
                a.result["cancel_ignored"] = json!(true);
            }
            a
        })
    })
    .unwrap_or_else(|s| Err(s.answer(live, me, asked)))
}

/// `doctor`'s work, which the daemon does without its lock, taking it for
/// each look at the session ([`crate::doctor::aside`], #2824): a check of
/// 10,000 parts holds up no other request. `handle` then finds its answer.
pub fn aside_job(
    slot: &mut Option<Session>,
    req: &Request,
    job: &Job,
) -> Option<ryu_session::Aside<Session>> {
    let Request::Doctor {} = req else {
        return None;
    };
    if let Some(s) = slot.as_mut() {
        // Nothing an earlier request left is taken for this one's.
        *s.diagnosed_mut() = None;
    }
    let job = job.clone();
    Some(Box::new(move |reach| {
        let made = crate::doctor::aside(reach, &job);
        Box::new(move |s: &mut Session| *s.diagnosed_mut() = made)
    }))
}

/// The display meshes a `mesh.get` of the working files needs that the
/// cache doesn't hold yet, which the daemon makes without its lock, so a
/// window fetching a fine mesh of a large part doesn't hold up every other
/// request (#91). `handle` then finds them cached. The same for the
/// fetches of `deps.add`, `deps.fetch` and `deps.update`
/// ([`crate::deps::prepare`]), so a slow remote holds up no one else.
pub fn prepare(
    slot: &mut Option<Session>,
    req: &Request,
) -> Option<ryu_session::Prepared<Session>> {
    prepare_job(slot, req, &Job::default())
}

/// [`prepare`] for a request with a job: the meshes it makes without the
/// lock stop, body by body, when it is cancelled, and those it made are
/// kept.
pub fn prepare_job(
    slot: &mut Option<Session>,
    req: &Request,
    job: &Job,
) -> Option<ryu_session::Prepared<Session>> {
    if let Some(session) = slot.as_mut()
        && let Some(fetch) = crate::deps::prepare(session, req, job)
    {
        return Some(Box::new(move || {
            let got = fetch();
            Box::new(move |s: &mut Session| *s.prefetched_mut() = got)
        }));
    }
    if let Request::ComponentsSync { series, from } = req
        && let Some(session) = slot.as_mut()
    {
        *session.synced_mut() = None;
        let root = session.components_root();
        let (series, from, job) = (series.clone(), from.clone(), job.clone());
        return Some(Box::new(move || {
            let got = root
                .and_then(|r| crate::components::sync::sync(&r, &series, from.as_deref(), &job));
            Box::new(move |s: &mut Session| *s.synced_mut() = Some(got))
        }));
    }
    if let Request::BranchList {} = req {
        let session = slot.as_ref()?;
        let root = session.root().to_path_buf();
        let known = session.caches().apart().clone();
        return Some(Box::new(move || {
            let got = crate::branch::count_ahead(&root, known);
            Box::new(move |s: &mut Session| s.caches_mut().apart_mut().join(got))
        }));
    }
    if let Request::HistoryLog { part, limit } = req {
        let session = slot.as_mut()?;
        let known = session.caches_mut().walks_mut().known();
        let root = session.root().to_path_buf();
        let part = part.as_deref().map(crate::part::part_id);
        let part = part.transpose().ok()?;
        let limit = limit.unwrap_or(crate::git::HISTORY);
        return Some(Box::new(move || {
            let part = part.as_ref().map(Id::as_str);
            let got = crate::git::walk_ahead(&root, &known, part, limit);
            Box::new(move |s: &mut Session| {
                if let Some(walk) = got {
                    s.caches_mut().walks_mut().put(walk);
                }
            })
        }));
    }
    let Request::MeshGet {
        part,
        feature,
        features,
        quality,
        rev,
        flat: None,
        before: None,
        ..
    } = req
    else {
        return None;
    };
    let only = wanted(feature.as_deref(), features);
    if rev.as_deref().is_some_and(|r| r != "working") {
        return None;
    }
    let session = slot.as_mut()?;
    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mesh_pending(session, part, only.as_ref(), quality.as_deref())
    }));
    let pending = match found {
        Ok(p) => p?,
        // As `guarded`: the request opens a new session and says why.
        Err(_) => {
            *slot = None;
            return None;
        }
    };
    let (budget, job) = (mesh_budget(), job.clone());
    Some(Box::new(move || {
        let made = pending.make_for(&job);
        Box::new(move |s: &mut Session| s.caches_mut().meshes_mut().put(made, budget))
    }))
}

/// The session in `slot`, opened when there is none; a daemon's (`watch`)
/// with its watch.
fn opened<'a>(slot: &'a mut Option<Session>, root: &Path, watch: bool) -> Result<&'a mut Session> {
    Ok(match slot {
        Some(s) => s,
        None => {
            // A daemon's first request trims what earlier ones left.
            let disk = crate::cache::Disk::for_user().map(std::sync::Arc::new);
            if let Some(d) = &disk {
                d.trim_in_background();
            }
            let mut s = Session::open(root)?.with_disk(disk);
            // A daemon's session lives on, within its memory budget.
            if watch {
                let max = config::user("session.max_memory")
                    .as_u64()
                    .unwrap_or_else(crate::budget::default_max);
                s = s.with_budget(max);
            }
            // A daemon's session lives on: file events narrow its checks,
            // its markers beside its log.
            if watch {
                let markers = crate::endpoint::Endpoint::for_project(root)?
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

/// Tells subscribers what changed since they were last told: the project
/// (manifest, parts and, when it has any, its parameters as written) and
/// every part whose revision moved, rebuilt. While nobody watches, it
/// only notes the current state, so a new subscriber hears of changes
/// made after it subscribed.
pub fn publish(live: &mut Live, session: &mut Session) {
    let watched = live.hub.is_watched();
    let p = session.project();
    let mut project = json!({
        "default_unit": p.manifest.default_unit,
        "parts": p.parts.keys().collect::<Vec<_>>(),
    });
    match &p.parameters {
        Some(Ok(f)) => {
            project["parameters"] = json!(
                f.parameters
                    .iter()
                    .map(|(k, e)| (k.clone(), e.text().to_owned()))
                    .collect::<BTreeMap<_, _>>()
            );
        }
        Some(Err(e)) => project["parameters"] = json!({"error": e}),
        None => {}
    }
    if watched && live.seen.project != project {
        live.hub.send(Topic::Project, "project.changed", &project);
    }
    live.seen.project = project;
    // A merge: when it starts, ends, or what it leaves to settle changes.
    // A status that failed is said again once what it read moves, though
    // its key reads the same: else one read while Git was still writing
    // would stand until the merge's state next changed.
    // What Git last wrote, before the merge's key reads the files (#1804).
    // A rescan that fails leaves them as events had them, as before.
    let _ = crate::validate::catch_up(session);
    let merge = crate::validate::key(session);
    let retry = live
        .seen
        .merge_failed
        .is_some()
        .then(|| crate::validate::retry_stamp(session));
    let failed_moved = retry.is_some() && retry != live.seen.merge_failed;
    if watched && (live.seen.merge != merge || failed_moved) {
        let stamp = merge
            .is_some()
            .then(|| retry.unwrap_or_else(|| crate::validate::retry_stamp(session)));
        let mut failed = None;
        let params = match merge {
            None => json!({"merging": false}),
            Some(_) => match crate::validate::status(session) {
                Ok(s) => json!({"merging": true, "status": s}),
                Err(e) => {
                    failed = stamp;
                    json!({"merging": true, "error": e})
                }
            },
        };
        live.hub.send(Topic::Merge, "merge.changed", &params);
        live.seen.merge_failed = failed;
    } else if !watched {
        live.seen.merge_failed = None;
    }
    live.seen.merge = merge;
    compared(live, session, watched);
    if !watched {
        // Noted only: a subscriber hears of what changes from now on.
        live.seen.pdm = None;
        live.seen.annotations = None;
        live.seen.measures = None;
        live.seen.at = None;
        live.seen.parts = session
            .project()
            .parts
            .iter()
            .map(|(id, part)| (id.clone(), part.revision.clone()))
            .collect();
        return;
    }
    // Release states and parts move with the files and the release
    // branch's refs, and with nothing else: while neither has, a request
    // has nothing to tell (issue #25: this ran over every part and
    // assembly on every request a window was attached for).
    let at = (session.epoch(), crate::release::refs(session));
    if live.seen.at.as_ref() == Some(&at) {
        return;
    }
    live.seen.at = Some(at);
    // Release states: from records, parts and the release branch's refs.
    // The first reading after a subscription is what it starts from.
    let now = crate::release::summary(session);
    if let Some(seen) = &live.seen.pdm {
        let changed: Vec<&Value> = now
            .iter()
            .filter(|(id, v)| seen.get(*id) != Some(*v))
            .map(|(_, v)| v)
            .collect();
        if !changed.is_empty() {
            live.hub
                .send(Topic::Pdm, "pdm.changed", &json!({"parts": changed}));
        }
    }
    live.seen.pdm = Some(now);
    // Annotations: each added, changed or removed, and each whose derived
    // states moved with the model. Worked out only while anyone watches
    // and the files moved, and only over annotations there are.
    let all = crate::annotation::read_all(&session.snapshot());
    let mut now = BTreeMap::new();
    for (id, a) in &all {
        let v = match a {
            Ok(a) => crate::annotation::entry(session, &all, a),
            Err(e) => json!({"id": id, "error": e}),
        };
        now.insert(id.to_string(), v);
    }
    if let Some(seen) = &live.seen.annotations {
        let changed: Vec<&Value> = now
            .iter()
            .filter(|(k, v)| seen.get(*k) != Some(*v))
            .map(|(_, v)| v)
            .collect();
        let removed: Vec<&String> = seen.keys().filter(|k| !now.contains_key(*k)).collect();
        if !changed.is_empty() || !removed.is_empty() {
            live.hub.send(
                Topic::Annotations,
                "annotation.changed",
                &json!({"annotations": changed, "removed": removed}),
            );
        }
    }
    live.seen.annotations = Some(now);
    // Saved measurements (35.E): worked out only while someone watches
    // `measures`; each whose entry changed is sent.
    if live.hub.watches_topic(Topic::Measures) {
        let mut now: BTreeMap<String, Value> = BTreeMap::new();
        for (id, m) in crate::measures::read_all(&session.snapshot()) {
            if let Ok(m) = m {
                now.insert(id.to_string(), crate::measures::entry(session, &m, None));
            }
        }
        if let Some(before) = &live.seen.measures {
            let changed: Vec<&Value> = now
                .iter()
                .filter(|(id, v)| before.get(*id) != Some(*v))
                .map(|(_, v)| v)
                .collect();
            let removed: Vec<&String> = before.keys().filter(|id| !now.contains_key(*id)).collect();
            if !changed.is_empty() || !removed.is_empty() {
                live.hub.send(
                    Topic::Measures,
                    "measure.changed",
                    &json!({"measures": changed, "removed": removed}),
                );
            }
        }
        live.seen.measures = Some(now);
    } else {
        live.seen.measures = None;
    }
    let mut revisions: BTreeMap<Id, String> = session
        .project()
        .parts
        .iter()
        .map(|(id, part)| (id.clone(), part.revision.clone()))
        .collect();
    // An assembly changes when what it places does, its files or not: its
    // rebuild's hash says so, and its labels' pins, which move with the
    // release branch and not with any file (issue #105).
    revisions.extend(session.assembly_keys());
    let mut parts = Vec::new();
    for (id, rev) in &revisions {
        match live.seen.parts.get(id) {
            Some(was) if was == rev => continue,
            // Noted while nobody watched, from its files alone, which
            // haven't changed: what it places changing before the
            // subscription isn't news.
            Some(was) if !was.contains('+') && rev.split('+').next() == Some(was.as_str()) => {
                continue;
            }
            _ => {}
        }
        // An assembly's occurrences aren't sent: a window asks for those
        // of the assembly it shows.
        let mut report = part_report(session, id, false)
            .map_or_else(|e| json!({"part": id, "error": e}), |r| r.0);
        if let Ok(Err(e)) = session.project().part(id).map(|p| &p.file) {
            report["error"] = json!(e);
        }
        parts.push(report);
    }
    let removed: Vec<&Id> = live
        .seen
        .parts
        .keys()
        .filter(|id| !revisions.contains_key(*id))
        .collect();
    if !parts.is_empty() || !removed.is_empty() {
        let params = json!({"parts": parts, "removed": removed});
        live.hub.send(Topic::Model, "model.changed", &params);
    }
    live.seen.parts = revisions;
}

/// Whether a participant compares with another worktree whose files
/// [`compared`] hasn't read yet.
fn compared_new(live: &Live) -> bool {
    live.participants()
        .filter_map(|p| p.view.compare.as_ref())
        .any(|r| crate::session::worktree_path(r).is_some() && !live.seen.compared.contains_key(r))
}

/// Tells each participant comparing with another worktree when that
/// worktree's files change (`compare.changed`, to the participant's
/// connections): its window reads the diff again. Checked only while
/// anyone watches, as the project's own files are.
fn compared(live: &mut Live, session: &mut Session, watched: bool) {
    let revs: std::collections::BTreeSet<String> = live
        .participants()
        .filter_map(|p| p.view.compare.clone())
        .filter(|r| crate::session::worktree_path(r).is_some())
        .collect();
    let mut now = BTreeMap::new();
    if watched {
        for rev in &revs {
            if let Ok(Some((_, _, digest))) = session.worktree_files(rev) {
                now.insert(rev.clone(), digest);
            }
        }
        for (rev, digest) in &now {
            if live.seen.compared.get(rev).is_some_and(|d| d != digest) {
                let who: Vec<String> = live
                    .participants()
                    .filter(|p| p.view.compare.as_ref() == Some(rev))
                    .map(|p| p.id.clone())
                    .collect();
                for id in who {
                    live.hub.send_to(
                        &id,
                        "compare.changed",
                        &json!({"participant": id, "rev": rev, "state": &digest[..16]}),
                    );
                }
            }
        }
    }
    live.seen.compared = now;
}

/// The daemon's periodic check while anyone watches: picks up changes made
/// behind its back (another process, an editor, `git checkout`) and tells
/// subscribers. Errors wait for the next request to report them.
pub fn tick(slot: &mut Option<Session>, live: &mut Live, root: &Path) {
    if live.hub.is_watched() {
        settle(slot, live, root);
    }
}

/// Publishes now what requests marked for the watcher to publish (#849):
/// what the daemon's watcher does through `settle`, for tests and
/// callers without one.
pub fn flush(live: &mut Live, session: &mut Session) {
    if live.coalesce.pending().is_some() {
        publish(live, session);
        live.coalesce.clear();
    }
}

/// Brings the session and what subscribers know up to date with the
/// files.
pub fn settle(slot: &mut Option<Session>, live: &mut Live, root: &Path) {
    let _ = guarded(slot, root, true, |s| {
        let before = live.snapshot();
        let external = ryu_session::fresh::before_request(|| s.refresh_changes())?;
        if !external.is_empty() {
            activity::record_external(live, external);
            live.prune(|r| r.resolve(s).is_ok());
        }
        live.announce(&before);
        publish(live, s);
        s.trim();
        Ok(Value::Null)
    });
}

/// An answer whose shape is an interface: it says its schema.
fn versioned(r: Result<Value>) -> Result<Value> {
    r.map(|mut v| {
        v["schema"] = json!(crate::OUTPUT_SCHEMA);
        v
    })
}

/// A request's answer, with the commit it read when it named a revision:
/// in the result, or in a failure's details.
fn noted(r: Result<Value>, commit: Option<String>) -> Result<Value> {
    let Some(commit) = commit else {
        return r;
    };
    match r {
        Ok(mut v) => {
            v["commit"] = json!(commit);
            Ok(v)
        }
        Err(mut e) => {
            if e.details.is_null() {
                e.details = json!({});
            }
            if e.details.is_object() {
                e.details["commit"] = json!(commit);
            }
            Err(e)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod units;
