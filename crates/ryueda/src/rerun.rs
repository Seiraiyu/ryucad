//! A write that meets a file somebody saved since it was read (#2747):
//! the person's file is kept, what the try wrote is taken back, and the
//! request runs again on top ([`ryu_session::rerun`]).

use crate::error::Result;
use crate::project::MANIFEST;
use crate::proto::Answer;
use crate::session::Session;
use ryu_doc::source;
use ryu_session::activity::{self, Files};
use ryu_session::rerun::{self, Did, Twice};
pub(crate) use ryu_session::rerun::{TRIES, conflict};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;

/// Runs every write twice, the first time taken back, and panics unless
/// both do the same: what makes running one again safe (#2747). A dry run
/// is run twice too, what it would write compared.
const CHECK_TWICE: &str = "RYUEDA_CHECK_TWICE";

thread_local! {
    /// The random IDs the try made, in order, while a write is run twice.
    static MADE: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    /// The time both tries are told, while a write is run twice.
    static NOW: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Notes a random `id` for two tries to be compared.
pub(crate) fn made(id: &str) {
    MADE.with_borrow_mut(|m| {
        if let Some(m) = m {
            m.push(id.to_owned());
        }
    });
}

/// The time a write run twice is told, if this is one.
pub(crate) fn now() -> Option<u64> {
    NOW.get()
}

/// What a dry run would have written, by path; `None` deletes.
pub(crate) type Staged = Vec<(String, Option<Arc<[u8]>>)>;

/// One request's writes, run twice where that is asked for.
pub(crate) struct Check {
    twice: Twice,
    /// A dry run's writes, as the try staged them.
    pub(crate) staged: Staged,
}

impl Drop for Check {
    fn drop(&mut self) {
        MADE.set(None);
        NOW.set(None);
    }
}

pub(crate) fn check(method: &str, mutates: bool) -> Check {
    let on = mutates && twice();
    if on {
        NOW.set(Some(crate::parts::now()));
        MADE.set(Some(Vec::new()));
    }
    Check {
        twice: Twice::new(method, on),
        staged: Vec::new(),
    }
}

fn twice() -> bool {
    #[cfg(test)]
    if tests::TWICE.get() {
        return true;
    }
    rerun::asked(CHECK_TWICE)
}

/// Judges each file the request goes on to write by what the session read.
pub(crate) fn expect(session: &Session) {
    let files = session.files();
    let known = files.clone();
    // A library read from a folder (`../lib`): of its files the session
    // lists those an import writes, its `library/`.
    let libraries: Vec<String> = session
        .project()
        .libraries
        .values()
        .flatten()
        .filter(|l| !l.base.is_empty())
        .map(|l| format!("{}/", l.base))
        .collect();
    source::expect_under(session.root(), files, move |rel| {
        known.contains_key(rel)
            || crate::session::tracks(rel)
            || libraries.iter().any(|base| {
                rel.strip_prefix(base.as_str()).is_some_and(|own| {
                    own.starts_with(crate::library::DIR) && crate::session::tracks(own)
                })
            })
    });
}

/// A file as two tries must agree on it: its path and its bytes, or that
/// it is deleted, with the random IDs of the try by their order and its
/// lines sorted, as they may lie in those IDs' order. The project's own
/// new ID is left out.
fn shown(path: &str, after: Option<&[u8]>, made: &[String]) -> (String, String) {
    let plain = |text: &str| {
        made.iter().enumerate().fold(text.to_owned(), |t, (i, id)| {
            t.replace(id, &format!("#{i}"))
        })
    };
    let Some(after) = after else {
        return (plain(path), "deleted".to_owned());
    };
    let text = plain(&String::from_utf8_lossy(after));
    let mut lines: Vec<&str> = text
        .lines()
        .filter(|l| path != MANIFEST || !l.trim_start().starts_with("\"project\":"))
        .map(|l| l.trim_end_matches(','))
        .collect();
    lines.sort_unstable();
    (plain(path), lines.join("\n"))
}

impl Check {
    pub(crate) fn on(&self) -> bool {
        self.twice.on()
    }

    /// Whether the try is to be taken back: `Some` with the file it met
    /// changed, or with none for the first of two.
    pub(crate) fn met(
        &mut self,
        session: &Session,
        before: &Files,
        result: &Result<Answer>,
    ) -> Option<Option<PathBuf>> {
        let staged = std::mem::take(&mut self.staged);
        let met = self.twice.met(session.root(), || {
            let made = MADE.replace(Some(Vec::new())).unwrap_or_default();
            let changed = activity::diff(before, &session.files());
            let mut files: Vec<(String, String)> = changed
                .iter()
                .map(|f| (&f.path, &f.after))
                .chain(staged.iter().map(|(p, b)| (p, b)))
                .map(|(p, b)| shown(p, b.as_deref(), &made))
                .collect();
            files.sort();
            Did {
                code: result.as_ref().err().map(|e| e.code),
                files,
            }
        });
        #[cfg(test)]
        if met == Some(None) {
            let files = activity::diff(before, &session.files());
            tests::ABANDONED.with_borrow_mut(|a| a.extend(files));
        }
        met
    }
}

/// Takes back what the try wrote, reads the files again, and gives what
/// others changed since `before`.
pub(crate) fn take_back(
    session: &mut Session,
    before: &Files,
    met: bool,
) -> Result<Vec<(String, &'static str)>> {
    let back = source::put_back(session.root());
    ryu_session::rerun::read_again(met, || session.reread())?;
    // What the try had to say of its answer goes with it.
    session.differed.clear();
    back?;
    Ok(activity::diff(before, &session.files())
        .iter()
        .map(|f| (f.path.clone(), f.change()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Eda;
    use crate::error::Code;
    use crate::notify::Topic;
    use crate::proto::Call;
    use ryu_doc::testing::{save_anew_before_writing, save_before_writing};
    use ryu_session::activity::{EntryKind, FileChange};
    use ryu_session::live::Live;
    use ryu_session::notify::Topics;
    use serde_json::{Value, json};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    thread_local! {
        /// Whether this thread runs every write twice.
        pub(super) static TWICE: Cell<bool> = const { Cell::new(false) };
        /// What the tries taken back on this thread had written.
        pub(super) static ABANDONED: RefCell<Vec<FileChange>> = const { RefCell::new(Vec::new()) };
    }

    const VIN: &str = "rails/vin.json";

    fn call(
        s: &mut Session,
        live: Option<&mut Live<Eda>>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let c = Call::from_rpc(method, Some(params))?;
        crate::server::answer(s, live, None, c, &Default::default()).map(|a| a.result)
    }

    /// A project with block `b`, rail `vin`.
    fn project() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        std::fs::create_dir(&root).unwrap();
        crate::server::init(&root, Some(crate::units::Unit::Mm), false).unwrap();
        let mut s = Session::open(&root).unwrap();
        for (m, p) in [
            ("block.create", json!({"name": "B", "id": "b"})),
            ("rail.add", json!({"name": "VIN", "id": "vin"})),
        ] {
            call(&mut s, None, m, p).unwrap();
        }
        (dir, s)
    }

    fn at(s: &Session, rel: &str) -> PathBuf {
        crate::session::path_of(s.root(), rel)
    }

    fn json_at(s: &Session, rel: &str) -> Value {
        serde_json::from_slice(&std::fs::read(at(s, rel)).unwrap()).unwrap()
    }

    /// Every project file and its bytes.
    fn on_disk(root: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.insert(source::relative(root, &p), std::fs::read(&p).unwrap());
                }
            }
        }
        out
    }

    /// Has an editor save vin.json `n` times, each as a request is about to
    /// write it, its name VIN0, then VIN1, …. Gives the last.
    fn saves(s: &Session, n: u32) -> Vec<u8> {
        let mut last = Vec::new();
        for k in 0..n {
            let mut v = json_at(s, VIN);
            v["name"] = json!(format!("VIN{k}"));
            last = crate::canonical::to_string(&v).into_bytes();
            save_before_writing(&at(s, VIN), last.clone());
        }
        last
    }

    fn kinds(live: &Live<Eda>) -> Vec<EntryKind> {
        live.log.entries().map(|e| e.kind).collect()
    }

    fn volts() -> Value {
        json!({"rail": "vin", "voltage": "5V"})
    }

    /// #2747: a file saved after the request read it was replaced, and the
    /// person's edit lost. Now both are there, and `undo` takes back the
    /// request's alone.
    #[test]
    fn an_edit_saved_meanwhile_is_kept_and_the_request_runs_on_top() {
        let (_dir, mut s) = project();
        let mut live = Live::<Eda>::default();
        let theirs = saves(&s, 1);
        call(&mut s, Some(&mut live), "rail.edit", volts()).unwrap();
        let v = json_at(&s, VIN);
        assert_eq!(v["name"], "VIN0", "{v}");
        assert!(v.to_string().contains("voltage"), "{v}");
        assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
        call(&mut s, Some(&mut live), "undo", json!({})).unwrap();
        assert_eq!(std::fs::read(at(&s, VIN)).unwrap(), theirs);
    }

    /// Some tools save a file by deleting it and writing it again: gone
    /// just as the request comes to write it, it is waited for, and the
    /// request runs on top of it (#2779, #2747).
    #[test]
    fn a_file_deleted_and_written_again_meanwhile_is_waited_for() {
        let (_dir, mut s) = project();
        let mut live = Live::<Eda>::default();
        let mut v = json_at(&s, VIN);
        v["name"] = json!("THEIRS");
        save_anew_before_writing(&at(&s, VIN), crate::canonical::to_string(&v));
        call(&mut s, Some(&mut live), "rail.edit", volts()).unwrap();
        let v = json_at(&s, VIN);
        assert_eq!(v["name"], "THEIRS", "{v}");
        assert!(v.to_string().contains("voltage"), "{v}");
        assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
    }

    /// The same with no daemon.
    #[test]
    fn a_request_in_process_keeps_the_edit_too() {
        let (_dir, mut s) = project();
        saves(&s, 2);
        call(&mut s, None, "rail.edit", volts()).unwrap();
        let v = json_at(&s, VIN);
        assert_eq!(v["name"], "VIN1", "{v}");
        assert!(v.to_string().contains("voltage"), "{v}");
    }

    /// A cancel that comes while the request writes doesn't stop it, but
    /// once a save it met has it start over, it does: nothing of the
    /// request is kept, and the save is.
    #[test]
    fn a_cancel_stops_a_request_before_it_runs_again() {
        let op = json!({"method": "rail.edit", "params": volts()});
        // Cancels itself at its `n`th boundary, or while it writes.
        let run = |n: u64, saved: bool| {
            let (dir, mut s) = project();
            let mut live = Live::<Eda>::default();
            let root = s.root().to_path_buf();
            let was = on_disk(&root);
            let theirs = saved.then(|| saves(&s, 1));
            let c = Call::from_rpc("batch", Some(json!({"ops": [op.clone()]}))).unwrap();
            let job = ryu_session::job::Job::cancelled_at(n);
            let out = crate::server::answer(&mut s, Some(&mut live), None, c, &job);
            (
                dir,
                out.map(|a| a.result),
                was,
                on_disk(&root),
                theirs,
                kinds(&live),
            )
        };
        // The first boundary it only reaches once it writes.
        let n = (1..100).find(|n| run(*n, false).1.is_ok()).unwrap();
        let (_dir, out, mut was, now, theirs, kinds) = run(n, true);
        assert_eq!(out.unwrap_err().code, Code::Cancelled);
        was.insert(VIN.into(), theirs.unwrap());
        assert!(was == now, "only the save is there");
        assert_eq!(kinds, [EntryKind::External]);
    }

    /// Three tries that each meet a change: `conflict`, the last edit kept,
    /// every other file as it was, nothing to undo, and the session holding
    /// what the files do.
    #[test]
    fn the_third_change_met_is_a_conflict_that_keeps_nothing_of_the_request() {
        let (_dir, mut s) = project();
        let mut live = Live::<Eda>::default();
        let mut want = on_disk(s.root());
        want.insert(VIN.to_owned(), saves(&s, 3));
        // Written in path order: the block's net is in place when the
        // rail's file is met.
        let ops = json!({"ops": [
            {"method": "net.add", "params": {"block": "b", "name": "SDA", "id": "sda"}},
            {"method": "rail.edit", "params": volts()}]});
        let e = call(&mut s, Some(&mut live), "batch", ops).unwrap_err();
        assert_eq!(e.code, Code::Conflict, "{e:?}");
        assert_eq!(
            (&e.details["path"], &e.details["tries"]),
            (&json!(VIN), &json!(3))
        );
        assert!(e.message.starts_with("Changed since you read it"), "{e:?}");
        assert_eq!(on_disk(s.root()), want);
        assert!(!kinds(&live).contains(&EntryKind::Change));
        let e = call(&mut s, Some(&mut live), "undo", json!({})).unwrap_err();
        assert_eq!(e.code, Code::NothingToUndo);
        let rails = call(&mut s, None, "rail.list", json!({})).unwrap();
        assert!(rails.to_string().contains("VIN2"), "{rails}");
        assert!(!rails.to_string().contains("voltage"), "{rails}");
        call(&mut s, Some(&mut live), "rail.edit", volts()).unwrap();
        assert_eq!(json_at(&s, VIN)["name"], "VIN2");
    }

    /// A file somebody makes under the name the request is about to use is
    /// theirs: run again, the request finds it.
    #[test]
    fn a_file_made_meanwhile_is_not_replaced() {
        let (_dir, mut s) = project();
        let mut v = json_at(&s, VIN);
        v["name"] = json!("GND");
        let theirs = crate::canonical::to_string(&v).into_bytes();
        let gnd = at(&s, "rails/gnd.json");
        save_before_writing(&gnd, theirs.clone());
        let ask = json!({"name": "GROUND", "id": "gnd"});
        let e = call(&mut s, None, "rail.add", ask).unwrap_err();
        assert_eq!(e.code, Code::DuplicateId, "{e:?}");
        assert_eq!(std::fs::read(&gnd).unwrap(), theirs);
    }

    /// A write of many files, put down together (#2933), looks at each
    /// again before it replaces it all the same.
    #[test]
    fn an_edit_saved_as_many_files_are_written_is_kept() {
        let (_dir, mut s) = project();
        let mut ops: Vec<Value> = (0..300)
            .map(
                |k| json!({"method": "net.add", "params": {"block": "b", "name": format!("N{k}")}}),
            )
            .collect();
        ops.push(json!({"method": "rail.edit", "params": volts()}));
        saves(&s, 1);
        call(&mut s, None, "batch", json!({"ops": ops})).unwrap();
        let v = json_at(&s, VIN);
        assert_eq!(v["name"], "VIN0", "{v}");
        assert!(v.to_string().contains("voltage"), "{v}");
        let nets = std::fs::read_dir(at(&s, "blocks/b/nets")).unwrap();
        assert_eq!(nets.count(), 300);
    }

    /// An undo or a redo that meets a change leaves it, and says so as it
    /// does for one saved before it was asked.
    #[test]
    fn an_undo_or_redo_leaves_what_was_saved_meanwhile() {
        for method in ["undo", "redo"] {
            let (_dir, mut s) = project();
            let mut live = Live::<Eda>::default();
            call(&mut s, Some(&mut live), "rail.edit", volts()).unwrap();
            if method == "redo" {
                call(&mut s, Some(&mut live), "undo", json!({})).unwrap();
            }
            let theirs = saves(&s, 1);
            let e = call(&mut s, Some(&mut live), method, json!({})).unwrap_err();
            assert_eq!(e.code, Code::UndoConflict, "{method}: {e:?}");
            assert_eq!(std::fs::read(at(&s, VIN)).unwrap(), theirs, "{method}");
        }
    }

    /// A library read from a folder beside the project is judged too, where
    /// an import writes it; what the session never lists there isn't.
    #[test]
    fn a_library_beside_the_project_is_judged() {
        let (_dir, mut s) = project();
        let lib = s.root().join("../lib");
        std::fs::create_dir(&lib).unwrap();
        crate::server::init(&lib, None, true).unwrap();
        let add = json!({"alias": "lib", "path": "../lib"});
        call(&mut s, None, "lib.add", add).unwrap();
        expect(&s);
        let symbol = at(&s, "../lib/library/symbols/r.json");
        std::fs::create_dir_all(symbol.parent().unwrap()).unwrap();
        std::fs::write(&symbol, "theirs").unwrap();
        let notes = at(&s, "../lib/NOTES.md");
        std::fs::write(&notes, "theirs").unwrap();
        source::write_atomic(&notes, "ours").unwrap();
        let e = source::write_atomic(&symbol, "ours").unwrap_err();
        assert_eq!(e.code, Code::Conflict, "{e:?}");
        source::put_back(s.root()).unwrap();
        assert_eq!(std::fs::read(&symbol).unwrap(), b"theirs");
    }

    /// The IDs a try made that is taken back are nobody's: neither an
    /// answer, a notification, the activity log nor a file holds one.
    #[test]
    fn an_id_from_a_try_taken_back_is_never_seen() {
        let (_dir, mut s) = project();
        let mut live = Live::<Eda>::default();
        let sub = live.hub.subscribe("p-x", Topic::ALL);
        call(&mut s, Some(&mut live), "project.info", json!({})).unwrap();
        ABANDONED.with_borrow_mut(Vec::clear);
        let mut seen = Vec::new();
        for (method, params) in [
            // No letter to name its ID by, so a random one.
            ("rail.add", json!({"name": "+"})),
            ("comment.add", json!({"text": "here"})),
            (
                "batch",
                json!({"ops": [{"method": "net.add", "params": {"block": "b", "name": "~"}}]}),
            ),
        ] {
            TWICE.set(true);
            let answer = call(&mut s, Some(&mut live), method, params);
            TWICE.set(false);
            let answer = answer.unwrap_or_else(|e| panic!("{method}: {e:?}"));
            seen.push(answer.to_string());
        }
        let told = sub.drain();
        assert!(
            told.iter().any(|t| t.contains("comment.changed")),
            "{told:?}"
        );
        seen.extend(told.iter().map(|t| t.to_string()));
        for e in live.log.entries() {
            seen.push(e.to_json().to_string());
            seen.extend(e.files.iter().map(|f| f.path.clone()));
        }
        seen.extend(on_disk(s.root()).into_keys());
        let ids: BTreeSet<String> = ABANDONED
            .take()
            .iter()
            .filter(|f| f.before.is_none())
            .filter_map(|f| Path::new(&f.path).file_stem()?.to_str().map(str::to_owned))
            .collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
        for id in ids {
            let met: Vec<&String> = seen.iter().filter(|t| t.contains(&id)).collect();
            assert!(met.is_empty(), "{id} in {met:?}");
        }
    }
}
