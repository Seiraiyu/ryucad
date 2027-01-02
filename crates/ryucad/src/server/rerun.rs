//! A write that meets a file somebody saved since it was read (#2747):
//! the person's file is kept, what the try wrote is taken back, and the
//! request runs again on top, at most [`TRIES`] times. The files are
//! judged as each is written, by `ryu_doc::source::expect_under`.

use super::Answer;
use crate::activity::{self, FileChange, Files};
use crate::doc::annotation::ANNOTATIONS;
use crate::doc::measure::MEASURES;
use crate::doc::project::{MANIFEST, RELEASES};
use crate::error::Result;
use crate::session::Session;
use ryu_doc::source;
use ryu_session::rerun::{self, Did, Twice};
pub(super) use ryu_session::rerun::{TRIES, conflict};
use std::path::PathBuf;

/// Runs every write twice, the first time taken back,
/// and panics unless both do the same: what makes running one again safe
/// (#2747).
const CHECK_TWICE: &str = "RYUCAD_CHECK_TWICE";

/// A changed file as two tries must agree on it: its path, and its bytes
/// or that it is deleted. A new ID and the time differ each try: an
/// annotation's or a measurement's file is known by its folder, a release
/// record by its path, and the project's own ID is left out.
fn shown(f: &FileChange) -> (String, String) {
    let folder = f.path.split('/').next().unwrap_or_default();
    match folder {
        ANNOTATIONS | MEASURES => return (folder.to_owned(), f.change().to_owned()),
        RELEASES => return (f.path.clone(), f.change().to_owned()),
        _ => {}
    }
    let Some(after) = &f.after else {
        return (f.path.clone(), "deleted".to_owned());
    };
    let text = String::from_utf8_lossy(after);
    let kept = |l: &&str| f.path != MANIFEST || !l.trim_start().starts_with("\"project\":");
    let lines: Vec<&str> = text.lines().filter(kept).collect();
    (f.path.clone(), lines.join("\n"))
}

/// The one write that touches no project file, only Git's tags: it never
/// meets somebody's save, so it is never run again.
const TAGS_ONLY: &str = "release.sync";

/// Judges the session's writes by its files as it last read them.
pub(super) fn expect(session: &Session) {
    source::expect_under(session.root(), session.files(), crate::session::tracks);
}

/// Runs `method` twice where that is asked for.
pub(super) fn check(method: &str, writes: bool) -> Twice {
    Twice::new(method, writes && twice())
}

fn twice() -> bool {
    #[cfg(test)]
    if tests::TWICE.get() {
        return true;
    }
    rerun::asked(CHECK_TWICE)
}

/// Whether the try is to be taken back: `Some` with the file it met
/// changed, or with none for the first of two.
pub(super) fn changed(
    session: &mut Session,
    check: &mut Twice,
    method: &str,
    before: &Files,
    result: &Result<Answer>,
) -> Option<Option<PathBuf>> {
    if check.on() && method == TAGS_ONLY {
        let files = activity::diff(before, &session.files());
        assert!(files.is_empty(), "{TAGS_ONLY} writes project files");
        return None;
    }
    let met = check.met(session.root(), || Did {
        code: result.as_ref().err().map(|e| e.code),
        files: activity::diff(before, &session.files())
            .iter()
            .map(shown)
            .collect(),
    });
    #[cfg(test)]
    if met == Some(None) {
        let files = activity::diff(before, &session.files());
        tests::ABANDONED.with_borrow_mut(|a| a.extend(files));
    }
    met
}

/// Takes back what the try wrote, reads the files again, and gives what
/// others changed since `before`.
pub(super) fn take_back(
    session: &mut Session,
    before: &Files,
    met: bool,
) -> Result<Vec<(String, &'static str)>> {
    let back = source::put_back(session.root());
    ryu_session::rerun::read_again(met, || session.rescan())?;
    // What the try had to say of its answer goes with it.
    let _ = session.caches_mut().take_rev_warnings();
    back?;
    let theirs = activity::diff(before, &session.files());
    Ok(theirs
        .iter()
        .map(|f| (f.path.clone(), f.change()))
        .collect())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::activity::EntryKind;
    use crate::annotation::propose::tests::{on_disk, proposable_requests, twin};
    use crate::error::Code;
    use crate::live::Live;
    use crate::notify::Topic;
    use crate::testing::{call, call_live};
    use ryu_doc::testing::{save_anew_before_writing, save_before_writing};
    use ryu_session::job::Job;
    use serde_json::{Value, json};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeSet;

    thread_local! {
        /// Whether this thread runs every write twice.
        pub(in crate::server) static TWICE: Cell<bool> = const { Cell::new(false) };
        /// What the tries taken back on this thread had written.
        pub(in crate::server) static ABANDONED: RefCell<Vec<FileChange>> =
            const { RefCell::new(Vec::new()) };
    }

    const SLAB: &str = "parts/plate/features/slab.json";

    fn at(s: &Session, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(s.root().to_path_buf(), |p, x| p.join(x))
    }

    fn json_at(s: &Session, rel: &str) -> Value {
        serde_json::from_slice(&std::fs::read(at(s, rel)).unwrap()).unwrap()
    }

    /// `rel` as an editor would save it with `change` made.
    fn edited(s: &Session, rel: &str, change: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut v = json_at(s, rel);
        change(&mut v);
        crate::doc::canonical::to_string(&v).into_bytes()
    }

    /// Has an editor save slab.json `n` times, each as a request is about
    /// to write it: `z` 6, then 7, …. Gives the last.
    fn saves(s: &Session, n: u32) -> Vec<u8> {
        let mut last = Vec::new();
        for k in 0..n {
            last = edited(s, SLAB, |v| {
                v["params"]["z"] = json!(format!("{} mm", 6 + k))
            });
            save_before_writing(&at(s, SLAB), last.clone());
        }
        last
    }

    fn kinds(live: &Live) -> Vec<EntryKind> {
        live.log.entries().map(|e| e.kind).collect()
    }

    /// #2747: a file saved after the request read it was replaced, and the
    /// person's edit lost. Now both are there, and `undo` takes back the
    /// request's alone.
    #[test]
    fn an_edit_saved_meanwhile_is_kept_and_the_request_runs_on_top() {
        let (_dir, mut s) = twin();
        let mut live = Live::new();
        let theirs = saves(&s, 1);
        call_live(
            &mut s,
            &mut live,
            None,
            "feature.edit",
            json!({"part": "plate", "id": "slab", "params": {"y": 25}}),
        )
        .unwrap();
        let p = json_at(&s, SLAB)["params"].clone();
        assert_eq!((&p["y"], &p["z"]), (&json!("25 mm"), &json!("6 mm")), "{p}");
        assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        assert_eq!(std::fs::read(at(&s, SLAB)).unwrap(), theirs);
    }

    /// Some tools save a file by deleting it and writing it again: gone
    /// just as the request comes to write it, it is waited for, and the
    /// request runs on top of it (#2779, #2747).
    #[test]
    fn a_file_deleted_and_written_again_meanwhile_is_waited_for() {
        let (_dir, mut s) = twin();
        let mut live = Live::new();
        let theirs = edited(&s, SLAB, |v| v["params"]["z"] = json!("6 mm"));
        save_anew_before_writing(&at(&s, SLAB), theirs);
        let ask = json!({"part": "plate", "id": "slab", "params": {"y": 25}});
        call_live(&mut s, &mut live, None, "feature.edit", ask).unwrap();
        let p = json_at(&s, SLAB)["params"].clone();
        assert_eq!((&p["y"], &p["z"]), (&json!("25 mm"), &json!("6 mm")), "{p}");
        assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
    }

    /// The same with no daemon.
    #[test]
    fn a_request_in_process_keeps_the_edit_too() {
        let (_dir, mut s) = twin();
        saves(&s, 2);
        let ask = json!({"part": "plate", "id": "slab", "params": {"y": 25}});
        call(&mut s, "feature.edit", ask).unwrap();
        let p = json_at(&s, SLAB)["params"].clone();
        assert_eq!((&p["y"], &p["z"]), (&json!("25 mm"), &json!("7 mm")), "{p}");
    }

    /// A cancel that comes while the request writes doesn't stop it, but
    /// once a save it met has it start over, it does: nothing of the
    /// request is kept, and the save is.
    #[test]
    fn a_cancel_stops_a_request_before_it_runs_again() {
        let ask = json!({"part": "plate", "id": "slab", "params": {"y": 25}});
        // Cancels itself at its `n`th boundary, or while it writes.
        let run = |n: u64, saved: bool| {
            let (dir, mut s) = twin();
            let mut live = Live::new();
            let root = s.root().to_path_buf();
            let was = on_disk(&root);
            let theirs = saved.then(|| saves(&s, 1));
            s.set_job(Job::cancelled_at(n));
            let out = call_live(&mut s, &mut live, None, "feature.edit", ask.clone());
            (dir, out, was, on_disk(&root), theirs, kinds(&live))
        };
        // The first boundary it only reaches once it writes.
        let n = (1..100).find(|n| run(*n, false).1.is_ok()).unwrap();
        let (_dir, out, mut was, now, theirs, kinds) = run(n, true);
        assert_eq!(out.unwrap_err().code, Code::Cancelled);
        was.insert(SLAB.into(), theirs.unwrap());
        assert!(was == now, "only the save is there");
        assert_eq!(kinds, [EntryKind::External]);
    }

    /// Three tries that each meet a change: `conflict`, the last edit
    /// kept, every other file as it was, and nothing to undo.
    #[test]
    fn the_third_change_met_is_a_conflict_that_keeps_nothing_of_the_request() {
        let (dir, mut s) = twin();
        let mut live = Live::new();
        let mut want = on_disk(dir.path());
        let last = saves(&s, 3);
        want.insert(SLAB.to_owned(), last);
        // Written in this order: pin's shank is in place when slab's is met.
        let e = call_live(
            &mut s,
            &mut live,
            None,
            "batch",
            json!({"ops": [
                {"method": "feature.add", "params": {"part": "pin", "type": "sphere",
                    "id": "ball", "params": {"radius": 1}}},
                {"method": "feature.edit", "params": {"part": "pin", "id": "shank",
                    "params": {"height": 12}}},
                {"method": "feature.edit", "params": {"part": "plate", "id": "slab",
                    "params": {"y": 25}}}]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        assert_eq!(
            (&e.details["path"], &e.details["tries"]),
            (&json!(SLAB), &json!(3))
        );
        assert!(e.message.starts_with("Changed since you read it"), "{e:?}");
        assert_eq!(on_disk(dir.path()), want);
        assert!(
            !kinds(&live).contains(&EntryKind::Change),
            "{:?}",
            kinds(&live)
        );
        let e = call_live(&mut s, &mut live, None, "undo", json!({})).unwrap_err();
        assert_eq!(e.code, Code::NothingToUndo);
        // And the session goes on from the files as they are.
        let ask = json!({"part": "plate", "id": "slab", "params": {"y": 25}});
        call_live(&mut s, &mut live, None, "feature.edit", ask).unwrap();
        assert_eq!(json_at(&s, SLAB)["params"]["z"], json!("8 mm"));
    }

    /// A file somebody makes under the name the request is about to use is
    /// theirs: run again, the request finds it.
    #[test]
    fn a_file_made_meanwhile_is_not_replaced() {
        let (_dir, mut s) = twin();
        let theirs = std::fs::read(at(&s, "parts/plate/features/extra.json")).unwrap();
        let boss = at(&s, "parts/plate/features/boss.json");
        save_before_writing(&boss, theirs.clone());
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "cylinder", "id": "boss",
                   "params": {"radius": 2, "height": 3}}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::DuplicateId, "{e:?}");
        assert_eq!(std::fs::read(&boss).unwrap(), theirs);
    }

    /// An undo that meets a change leaves it, and says so as it does for
    /// one saved before it was asked.
    #[test]
    fn an_undo_leaves_what_was_saved_meanwhile() {
        let (_dir, mut s) = twin();
        let mut live = Live::new();
        let ask = json!({"part": "plate", "id": "slab", "params": {"y": 25}});
        call_live(&mut s, &mut live, None, "feature.edit", ask).unwrap();
        let theirs = saves(&s, 1);
        let e = call_live(&mut s, &mut live, None, "undo", json!({})).unwrap_err();
        assert_eq!(e.code, Code::UndoConflict, "{e:?}");
        assert_eq!(std::fs::read(at(&s, SLAB)).unwrap(), theirs);
    }

    /// So does a redo.
    #[test]
    fn a_redo_leaves_what_was_saved_meanwhile() {
        let (_dir, mut s) = twin();
        let mut live = Live::new();
        let ask = json!({"part": "plate", "id": "slab", "params": {"y": 25}});
        call_live(&mut s, &mut live, None, "feature.edit", ask).unwrap();
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        let theirs = saves(&s, 1);
        let e = call_live(&mut s, &mut live, None, "redo", json!({})).unwrap_err();
        assert_eq!(e.code, Code::UndoConflict, "{e:?}");
        assert_eq!(std::fs::read(at(&s, SLAB)).unwrap(), theirs);
    }

    /// A deleted part's folder goes with what somebody put in it
    /// meanwhile, and `undo` gives that back too.
    #[test]
    fn a_deleted_part_takes_what_was_saved_in_it_and_undo_gives_it_back() {
        let (dir, mut s) = twin();
        let mut live = Live::new();
        let mut want = on_disk(dir.path());
        let rel = "parts/rig/features/base.json";
        let theirs = edited(&s, rel, |v| v["fixed"] = json!(false));
        save_before_writing(&at(&s, rel), theirs.clone());
        want.insert(rel.to_owned(), theirs);
        call_live(
            &mut s,
            &mut live,
            None,
            "part.delete",
            json!({"part": "rig"}),
        )
        .unwrap();
        assert!(!at(&s, "parts/rig").exists());
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        assert_eq!(on_disk(dir.path()), want);
    }

    /// The IDs a try made that is taken back are nobody's: neither an
    /// answer, a notification, the activity log nor a file holds one.
    #[test]
    fn an_id_from_a_try_taken_back_is_never_seen() {
        let (dir, mut s) = crate::testing::fresh();
        let mut live = Live::new();
        let topics = [
            Topic::Model,
            Topic::Project,
            Topic::Participants,
            Topic::Activity,
            Topic::Merge,
            Topic::Pdm,
            Topic::Progress,
            Topic::Annotations,
            Topic::Measures,
        ];
        let sub = live.hub.subscribe("p-x", &topics);
        crate::server::publish(&mut live, &mut s);
        let boxed = json!({"part": "p", "type": "box", "id": "b",
                           "params": {"x": 1, "y": 2, "z": 3}});
        let guess = json!([{"comment": "a guess", "confirm": "the drawing"}]);
        let asks = [
            // The project's own first ID.
            ("pdm.init", json!({})),
            ("part.create", json!({"part": "p"})),
            ("feature.add", boxed),
            (
                "feature.edit",
                json!({"part": "p", "id": "b", "params": {"x": 2}, "assume": guess}),
            ),
            ("annotation.create", json!({"comment": "here"})),
            (
                "annotation.propose",
                json!({"request": {"method": "feature.edit",
                                   "params": {"part": "p", "id": "b", "params": {"y": 9}}},
                       "comment": "wider"}),
            ),
        ];
        ABANDONED.with_borrow_mut(Vec::clear);
        let mut seen = Vec::new();
        for (method, params) in asks {
            TWICE.set(true);
            let answer = call_live(&mut s, &mut live, None, method, params);
            TWICE.set(false);
            seen.push(
                answer
                    .unwrap_or_else(|e| panic!("{method}: {e:?}"))
                    .to_string(),
            );
            crate::server::flush(&mut live, &mut s);
        }
        let told = sub.drain();
        assert!(
            told.iter().any(|t| t.contains("annotation.changed")),
            "{told:?}"
        );
        seen.extend(told.iter().map(|t| t.to_string()));
        for e in live.log.entries() {
            seen.push(e.to_json().to_string());
            let files = e.files.iter().flat_map(|f| [&f.before, &f.after]);
            seen.extend(
                files
                    .flatten()
                    .map(|b| String::from_utf8_lossy(b).into_owned()),
            );
        }
        for (path, bytes) in on_disk(dir.path()) {
            seen.extend([path, String::from_utf8_lossy(&bytes).into_owned()]);
        }
        let mut ids = BTreeSet::new();
        for f in ABANDONED.take() {
            let text: Value = serde_json::from_slice(f.after.as_deref().unwrap()).unwrap();
            if f.path == MANIFEST && f.before.is_some() {
                ids.extend(text["project"].as_str().map(str::to_owned));
            } else if f.path.starts_with(ANNOTATIONS) {
                ids.extend(text["id"].as_str().map(str::to_owned));
            }
        }
        assert_eq!(ids.len(), 4, "{ids:?}");
        for id in ids {
            let met: Vec<&String> = seen.iter().filter(|t| t.contains(&id)).collect();
            assert!(met.is_empty(), "{id} in {met:?}");
        }
    }

    /// #2763: a window goes on showing an explode or a motion until its
    /// file is gone: a refused batch, a dry run, a proposal and a
    /// `conflict` delete nothing.
    #[test]
    fn a_window_shows_an_explode_until_it_is_deleted() {
        let (_dir, mut s) = twin();
        let mut live = Live::new();
        let hello = json!({"kind": "agent"});
        let me = call_live(&mut s, &mut live, None, "session.hello", hello).unwrap();
        let me = me["participant"].as_str().unwrap().to_owned();
        let show = json!({"part": "rig", "explode": "apart", "participant": me});
        call_live(&mut s, &mut live, Some(&me), "explode.show", show).unwrap();
        let delete = json!({"method": "explode.delete",
                            "params": {"part": "rig", "explode": "apart"}});
        let edit = |id: &str| {
            json!({"method": "feature.edit",
                   "params": {"part": "plate", "id": id, "params": {"y": 25}}})
        };
        let refused = json!({"ops": [delete, edit("nowhere")]});
        let dry = json!({"ops": [delete], "dry_run": true});
        let proposed = json!({"request": delete, "comment": "it is in the way"});
        let ops = json!({"ops": [delete, edit("slab")]});
        saves(&s, 3);
        for (method, params, code) in [
            ("batch", refused, Some(Code::NotFound)),
            ("batch", dry, None),
            ("annotation.propose", proposed, None),
            ("batch", ops.clone(), Some(Code::Conflict)),
        ] {
            let r = call_live(&mut s, &mut live, Some(&me), method, params);
            assert_eq!(r.as_ref().err().map(|e| e.code), code, "{method}: {r:?}");
            let shown = &live.get(&me).unwrap().view.explode;
            assert!(shown.is_some(), "{method} {code:?}");
        }
        call_live(&mut s, &mut live, Some(&me), "batch", ops).unwrap();
        assert!(live.get(&me).unwrap().view.explode.is_none());
    }

    /// Writes run twice by the tests of this module's `twin`.
    fn asked_here() -> Vec<(&'static str, Value)> {
        let mut asks = proposable_requests();
        let camera = json!({"eye": [100, -100, 100], "target": [0, 0, 0], "up": [0, 0, 1],
                            "projection": {"perspective": {"fov_deg": 40}}});
        asks.extend([
            ("part.create", json!({"part": "bolt", "kind": "assembly"})),
            ("part.delete", json!({"part": "rig"})),
            (
                "part.ensure",
                json!({"part": "pin", "features": [
                    {"id": "shank", "type": "cylinder", "params": {"radius": 3, "height": 10}}]}),
            ),
            (
                "batch",
                json!({"ops": [
                    {"method": "part.delete", "params": {"part": "rig"}},
                    {"method": "feature.delete", "params": {"part": "plate", "id": "extra"}}]}),
            ),
            (
                "pdm.configure",
                json!({"properties": {"finish": {"type": "string", "required": true}}}),
            ),
            (
                "annotation.create",
                json!({"comment": "here", "camera": camera}),
            ),
        ]);
        asks
    }

    /// The other writes: each needs a repository, a remote or files of its
    /// own, which its own tests make. `RYUCAD_CHECK_TWICE=1` runs every
    /// write of theirs twice (full.yml does before a release).
    const ELSEWHERE: &[&str] = &[
        "annotation.apply",
        "annotation.claim",
        "annotation.delete",
        "annotation.edit",
        "annotation.propose",
        "annotation.reject",
        "annotation.reopen",
        "annotation.reply",
        "annotation.resolve",
        "components.place",
        "components.update",
        "config.set",
        "deps.add",
        "deps.remove",
        "deps.update",
        "doctor.repair",
        "drawing.lint.configure",
        "fasteners.place",
        "import",
        "import.convert",
        "insert.update",
        "manufacture.set",
        "measure.delete",
        "measure.edit",
        "measure.save",
        "merge.resolve",
        "pdm.init",
        "pdm.new_id",
        "project.init",
        "release.obsolete",
        "release.propose",
        "release.sync",
        "view.delete",
        "view.rename",
    ];

    /// Every write does the second time, its first taken back, what it did
    /// the first: so running one again after somebody's save is safe.
    #[test]
    fn every_write_run_twice_does_the_same() {
        struct Off;
        impl Drop for Off {
            fn drop(&mut self) {
                TWICE.set(false);
            }
        }
        for (method, params) in asked_here() {
            let ((a, mut once), (b, mut again)) = (twin(), twin());
            let was = on_disk(b.path());
            call(&mut once, method, params.clone()).unwrap_or_else(|e| panic!("{method}: {e:?}"));
            TWICE.set(true);
            let off = Off;
            call(&mut again, method, params).unwrap_or_else(|e| panic!("{method}: {e:?}"));
            drop(off);
            let left = on_disk(b.path());
            assert_ne!(left, was, "{method}");
            // The two projects' own IDs, and a new annotation's.
            let named = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
                let own = |p: &&String| *p != MANIFEST && !p.starts_with(ANNOTATIONS);
                let paths: Vec<String> = f.keys().filter(own).cloned().collect();
                paths
                    .into_iter()
                    .map(|p| (f[&p].clone(), p))
                    .collect::<Vec<_>>()
            };
            assert!(named(&on_disk(a.path())) == named(&left), "{method}");
            assert_eq!(on_disk(a.path()).len(), left.len(), "{method}");
        }
    }

    /// A new write is run twice here, or named with those that are run
    /// twice where they are tested.
    #[test]
    fn every_write_is_run_twice_somewhere() {
        let src = include_str!("../proto.rs");
        let list = &src[src.find("pub fn mutates(&self)").unwrap()..];
        let list = &list[..list.find("Request::BranchSwitch").unwrap()];
        let named: BTreeSet<&str> = list
            .split("Request::")
            .skip(1)
            .map(|t| &t[..t.find(' ').unwrap()])
            .collect();
        let variants = &src[src.find("pub enum Request {").unwrap()..];
        let mut writes: BTreeSet<&str> = variants
            .split("#[serde(rename = \"")
            .skip(1)
            .filter_map(|t| {
                let (method, rest) = t.split_once('"')?;
                let line = rest.lines().skip(1).find(|l| {
                    l.starts_with("    ") && l.trim_start().starts_with(char::is_uppercase)
                })?;
                let name = line.trim().split(|c: char| !c.is_alphanumeric()).next()?;
                named.contains(name).then_some(method)
            })
            .collect();
        // They move the log, which a try that is taken back never reaches:
        // run again, each asks the log afresh.
        // `an_undo_leaves_what_was_saved_meanwhile` and the redo's test
        // stand for them.
        for m in ["undo", "redo"] {
            assert!(writes.remove(m));
        }
        let mut here: BTreeSet<&str> = asked_here().iter().map(|(m, _)| *m).collect();
        for m in ELSEWHERE {
            assert!(here.insert(m), "{m} is run twice here");
        }
        assert_eq!(here, writes);
    }
}
