//! A write that meets a file somebody saved since it was read (#2747):
//! the person's file is kept, what the try wrote is taken back, and the
//! request runs again on top, at most [`TRIES`] times. The files are
//! judged as each is written, by `ryu_doc::source::expect_under`.

use super::Answer;
use crate::activity::{self, FileChange, Files};
use crate::doc::annotation::ANNOTATIONS;
use crate::doc::measure::MEASURES;
use crate::doc::project::{MANIFEST, RELEASES};
use crate::error::{Code, Error, Result};
use crate::session::Session;
use ryu_doc::source;
use std::path::{Path, PathBuf};

/// How many times a request is tried before it gives up.
pub(super) const TRIES: u32 = 3;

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

/// What the first of two tries did, where every write is run twice.
pub(super) struct Check {
    method: String,
    twice: bool,
    first: Option<Did>,
}

/// What a try answered, and the files it changed.
struct Did {
    code: Option<Code>,
    files: Vec<FileChange>,
}

impl Did {
    fn shown(&self) -> (Option<Code>, Vec<(String, String)>) {
        (self.code, self.files.iter().map(shown).collect())
    }
}

impl Check {
    pub(super) fn new(method: &str, writes: bool) -> Check {
        Check {
            method: method.to_owned(),
            twice: writes && twice(),
            first: None,
        }
    }
}

fn twice() -> bool {
    #[cfg(test)]
    if tests::TWICE.get() {
        return true;
    }
    std::env::var_os(CHECK_TWICE).is_some_and(|v| v == "1")
}

/// Whether the try is to be taken back: `Some` with the file it met
/// changed, or with none for the first of two.
pub(super) fn changed(
    session: &mut Session,
    check: &mut Check,
    before: &Files,
    result: &Result<Answer>,
) -> Option<Option<PathBuf>> {
    if let Some(path) = source::changed_under(session.root()) {
        // The next try starts from other files.
        check.first = None;
        return Some(Some(path));
    }
    if !check.twice {
        return None;
    }
    let did = Did {
        code: result.as_ref().err().map(|e| e.code),
        files: activity::diff(before, &session.files()),
    };
    if check.method == TAGS_ONLY {
        assert!(did.files.is_empty(), "{TAGS_ONLY} writes project files");
        return None;
    }
    let Some(first) = &check.first else {
        #[cfg(test)]
        tests::ABANDONED.with_borrow_mut(|a| a.extend(did.files.iter().cloned()));
        check.first = Some(did);
        return Some(None);
    };
    assert_eq!(
        first.shown(),
        did.shown(),
        "{} run again doesn't do what it did (#2747)",
        check.method
    );
    None
}

/// Takes back what the try wrote, reads the files again, and gives what
/// others changed since `before`.
pub(super) fn take_back(
    session: &mut Session,
    before: &Files,
) -> Result<Vec<(String, &'static str)>> {
    let back = source::put_back(session.root());
    session.rescan()?;
    // What the try had to say of its answer goes with it.
    let _ = session.caches_mut().take_rev_warnings();
    back?;
    let theirs = activity::diff(before, &session.files());
    Ok(theirs
        .iter()
        .map(|f| (f.path.clone(), f.change()))
        .collect())
}

/// The answer once every try met a change.
pub(super) fn conflict(root: &Path, path: &Path) -> Error {
    let file = source::relative(root, path);
    Error::new(
        Code::Conflict,
        format!(
            "Changed since you read it: {file}. Each of {TRIES} tries found it, or another file, saved meanwhile, so what was saved is kept and nothing of this request is. Ask again once nobody is saving the project's files"
        ),
    )
    .with("path", file)
    .with("tries", TRIES)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::activity::EntryKind;
    use crate::annotation::propose::tests::{on_disk, proposable_requests, twin};
    use crate::live::Live;
    use crate::notify::Topic;
    use crate::testing::{call, call_live};
    use ryu_doc::testing::save_before_writing;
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

    /// Review probe: one save met at every file each write changes must
    /// leave what the save and then the write would have left, answer the
    /// same code, and undo to the save alone.
    #[test]
    fn review_met_is_as_if_saved_first() {
        fn saved(old: Option<&Vec<u8>>, new: Option<&Vec<u8>>, how: u32) -> Option<Vec<u8>> {
            let base = old.or(new)?;
            let mut v: Value = serde_json::from_slice(base).ok()?;
            if how == 0 {
                let mut b = serde_json::to_vec(&v).unwrap();
                b.extend(b"\n\n");
                return Some(b);
            }
            let ps = v.get_mut("params")?.as_object_mut()?;
            for x in ps.values_mut() {
                let n = x.as_str().and_then(|t| t.strip_suffix(" mm")?.parse::<f64>().ok());
                if let Some(n) = n {
                    *x = json!(format!("{} mm", n + 1.0));
                    return Some(crate::doc::canonical::to_string(&v).into_bytes());
                }
            }
            None
        }
        let named = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
            let own = |p: &&String| *p != MANIFEST && !p.starts_with(ANNOTATIONS) && !p.starts_with(MEASURES);
            f.iter().filter(|(p, _)| own(p)).map(|(p, b)| (p.clone(), b.clone())).collect::<std::collections::BTreeMap<_, _>>()
        };
        let mut asks = asked_here();
        let ops: Vec<Value> = asks.iter().filter(|(m, _)| m.starts_with("feature.") || m.starts_with("param."))
            .map(|(m, p)| json!({"method": m, "params": p})).collect();
        for w in ops.windows(3) {
            asks.push(("batch", json!({"ops": w})));
        }
        let (mut cases, mut bad, mut oks) = (0, 0, 0);
        for (method, params) in asks {
            let (d, mut s) = twin();
            let was = on_disk(d.path());
            let _ = call(&mut s, method, params.clone());
            let now = on_disk(d.path());
            let paths: BTreeSet<&String> = was.keys().chain(now.keys())
                .filter(|p| was.get(*p) != now.get(*p)).collect();
            for p in paths {
                for how in 0..2 {
                    let Some(bytes) = saved(was.get(p), now.get(p), how) else { continue };
                    if p.starts_with(ANNOTATIONS) { continue }
                    cases += 1;
                    let ((a, mut first), (b, mut met)) = (twin(), twin());
                    let (mut la, mut lb) = (Live::new(), Live::new());
                    std::fs::create_dir_all(at(&first, p).parent().unwrap()).unwrap();
                    std::fs::write(at(&first, p), &bytes).unwrap();
                    let base = on_disk(a.path());
                    let ra = call_live(&mut first, &mut la, None, method, params.clone());
                    save_before_writing(&at(&met, p), bytes.clone());
                    let rb = call_live(&mut met, &mut lb, None, method, params.clone());
                    let (da, db) = (named(&on_disk(a.path())), named(&on_disk(b.path())));
                    let codes = (ra.as_ref().err().map(|e| e.code), rb.as_ref().err().map(|e| e.code));
                    let mut why = Vec::new();
                    if codes.0 != codes.1 { why.push(format!("codes {codes:?}")); }
                    if da != db {
                        let diff: Vec<_> = da.keys().chain(db.keys()).filter(|k| da.get(*k) != db.get(*k)).collect();
                        why.push(format!("files {diff:?}"));
                    }
                    if rb.is_ok() {
                        oks += 1;
                        match call_live(&mut met, &mut lb, None, "undo", json!({})) {
                            Ok(_) => if named(&on_disk(b.path())) != named(&base) { why.push("undo leaves other files".into()) },
                            Err(e) if e.code == Code::NothingToUndo && da == named(&base) => {}
                            Err(e) => why.push(format!("undo {:?}", e.code)),
                        }
                    }
                    if !why.is_empty() {
                        bad += 1;
                        println!("RV BAD {method} {p} how {how}: {}", why.join("; "));
                    }
                }
            }
        }
        println!("RV met {cases} cases, {oks} answered ok, {bad} differ");
        assert!(cases > 50);
    }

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
