//! A write that meets a file somebody saved since it was read (#2747):
//! the person's file is kept, what the try wrote is taken back, and the
//! request runs again on top ([`ryu_session::rerun`]).

use crate::error::Result;
use crate::proto::Answer;
use crate::session::{Session, tracks};
use ryu_doc::source;
use ryu_session::activity::{self, Files};
use ryu_session::rerun::{self, Did, Twice};
pub(crate) use ryu_session::rerun::{TRIES, conflict};
use std::path::PathBuf;

/// Runs every write twice, the first time taken back, and panics unless
/// both do the same: what makes running one again safe (#2747).
const CHECK_TWICE: &str = "RYUDFM_CHECK_TWICE";

pub(crate) fn check(method: &str, writes: bool) -> Twice {
    Twice::new(method, writes && twice())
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
    source::expect_under(session.root(), session.files(), tracks);
}

/// Whether the try is to be taken back: `Some` with the file it met
/// changed, or with none for the first of two.
pub(crate) fn met(
    check: &mut Twice,
    session: &Session,
    before: &Files,
    result: &Result<Answer>,
) -> Option<Option<PathBuf>> {
    check.met(session.root(), || Did {
        code: result.as_ref().err().map(|e| e.code),
        files: activity::diff(before, &session.files())
            .into_iter()
            .map(|f| {
                // No write makes a random ID or tells the time: the bytes
                // are the same each time.
                let after = f.after.as_deref().map(|b| blake3::hash(b).to_hex());
                let after = after.map_or_else(|| "deleted".to_owned(), |h| h.to_string());
                (f.path, after)
            })
            .collect(),
    })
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
    back?;
    Ok(activity::diff(before, &session.files())
        .iter()
        .map(|f| (f.path.clone(), f.change()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dfm;
    use crate::error::Code;
    use crate::import::tests::{corpus, project};
    use crate::proto::Request;
    use ryu_doc::testing::{save_anew_before_writing, save_before_writing};
    use ryu_session::activity::EntryKind;
    use ryu_session::live::Live;
    use serde_json::{Value, json};
    use std::cell::Cell;
    use std::collections::BTreeSet;

    thread_local! {
        /// Whether this thread runs every write twice.
        pub(super) static TWICE: Cell<bool> = const { Cell::new(false) };
    }

    const BOARD: &str = "boards/mc/board.json";

    fn call(
        s: &mut Session,
        live: Option<&mut Live<Dfm>>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let r = Request::from_rpc(method, Some(params))?;
        crate::server::answer(s, live, None, r).map(|a| a.result)
    }

    /// An import of the corpus's `job` as board `mc`, or its update.
    fn job(job: &str, update: bool) -> Value {
        let key = if update { "update" } else { "board" };
        json!({"path": corpus(job), key: "mc"})
    }

    /// A project with the board `mc`, its input an archive.
    fn with_board() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = project();
        call(&mut s, None, "import", job("minimal-clean.tgz", false)).unwrap();
        (dir, s)
    }

    fn at(s: &Session, rel: &str) -> PathBuf {
        crate::session::path_of(s.root(), rel)
    }

    fn name(s: &Session) -> Value {
        let b = std::fs::read(at(s, BOARD)).unwrap();
        serde_json::from_slice::<Value>(&b).unwrap()["name"].clone()
    }

    /// Has an editor save board.json `n` times, each as a request is about
    /// to write it, its name 0, then 1, …. Gives the last.
    fn saves(s: &Session, n: u32) -> Vec<u8> {
        let mut last = Vec::new();
        for k in 0..n {
            let b = std::fs::read(at(s, BOARD)).unwrap();
            let mut v: Value = serde_json::from_slice(&b).unwrap();
            v["name"] = json!(format!("{k}"));
            last = crate::canonical::to_string(&v).into_bytes();
            save_before_writing(&at(s, BOARD), last.clone());
        }
        last
    }

    fn kinds(live: &Live<Dfm>) -> Vec<EntryKind> {
        live.log.entries().map(|e| e.kind).collect()
    }

    /// #2747: a file saved after the request read it was replaced, and the
    /// person's edit lost. An update keeps the board's name, so now the
    /// name saved meanwhile is there beside the new input, and `undo`
    /// takes back the request's alone.
    #[test]
    fn an_edit_saved_meanwhile_is_kept_and_the_request_runs_on_top() {
        for daemon in [true, false] {
            let (_dir, mut s) = with_board();
            let mut live = Live::<Dfm>::default();
            let theirs = saves(&s, 1);
            let l = daemon.then_some(&mut live);
            call(&mut s, l, "import", job("minimal-clean", true)).unwrap();
            assert_eq!(name(&s), "0");
            assert!(at(&s, "boards/mc/input").is_dir());
            assert!(!at(&s, "boards/mc/input.tgz").exists());
            if daemon {
                assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
                call(&mut s, Some(&mut live), "undo", json!({})).unwrap();
                assert_eq!(std::fs::read(at(&s, BOARD)).unwrap(), theirs);
                assert!(!at(&s, "boards/mc/input").exists());
            }
        }
    }

    /// Some tools save a file by deleting it and writing it again: gone
    /// just as the request comes to write it, it is waited for, and the
    /// request runs on top of it (#2779, #2747).
    #[test]
    fn a_file_deleted_and_written_again_meanwhile_is_waited_for() {
        let (_dir, mut s) = with_board();
        let mut live = Live::<Dfm>::default();
        let mut v: Value = serde_json::from_slice(&std::fs::read(at(&s, BOARD)).unwrap()).unwrap();
        v["name"] = json!("theirs");
        let theirs = crate::canonical::to_string(&v).into_bytes();
        save_anew_before_writing(&at(&s, BOARD), theirs);
        call(
            &mut s,
            Some(&mut live),
            "import",
            job("minimal-clean", true),
        )
        .unwrap();
        assert_eq!(name(&s), "theirs");
        assert!(at(&s, "boards/mc/input").is_dir());
        assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
    }

    /// Three tries that each meet a change: `conflict`, the last edit kept,
    /// the input it had written taken back, nothing to undo, and the
    /// session holding what the files do.
    #[test]
    fn the_third_change_met_is_a_conflict_that_keeps_nothing_of_the_request() {
        let (_dir, mut s) = with_board();
        let mut live = Live::<Dfm>::default();
        let mut want = crate::session::current(s.root()).unwrap();
        want.insert(BOARD.to_owned(), saves(&s, 3).into());
        let update = job("minimal-clean", true);
        let e = call(&mut s, Some(&mut live), "import", update.clone()).unwrap_err();
        assert_eq!(e.code, Code::Conflict, "{e:?}");
        assert_eq!(
            (&e.details["path"], &e.details["tries"]),
            (&json!(BOARD), &json!(3))
        );
        assert_eq!(crate::session::current(s.root()).unwrap(), want);
        assert!(!at(&s, "boards/mc/input").exists());
        assert_eq!(kinds(&live), [EntryKind::External; 3]);
        let e = call(&mut s, Some(&mut live), "undo", json!({})).unwrap_err();
        assert_eq!(e.code, Code::NothingToUndo);
        let shown = call(&mut s, None, "board.show", json!({"board": "mc"})).unwrap();
        assert_eq!(shown["name"], "2", "{shown}");
        call(&mut s, Some(&mut live), "import", update).unwrap();
        assert_eq!(name(&s), "2");
    }

    /// An undo or a redo that meets a change leaves it, and says so as it
    /// does for one saved before it was asked.
    #[test]
    fn an_undo_or_redo_leaves_what_was_saved_meanwhile() {
        for method in ["undo", "redo"] {
            let (_dir, mut s) = with_board();
            let mut live = Live::<Dfm>::default();
            let named = json!({"board": "mc", "name": "Main"});
            call(&mut s, Some(&mut live), "board.edit", named).unwrap();
            if method == "redo" {
                call(&mut s, Some(&mut live), "undo", json!({})).unwrap();
            }
            let theirs = saves(&s, 1);
            let e = call(&mut s, Some(&mut live), method, json!({})).unwrap_err();
            assert_eq!(e.code, Code::UndoConflict, "{method}: {e:?}");
            assert_eq!(std::fs::read(at(&s, BOARD)).unwrap(), theirs, "{method}");
        }
    }

    /// Every write does the same run again: [`Twice`] panics on one that
    /// doesn't. The list is held to the methods `Request::mutates` names;
    /// undo and redo, which move the log, have the test above.
    #[test]
    fn every_write_can_be_run_again() {
        let (_dir, mut s) = project();
        let mut done = BTreeSet::new();
        for (method, params) in [
            ("import", job("minimal-clean.tgz", false)),
            ("import", job("minimal-clean", true)),
            ("board.edit", json!({"board": "mc", "name": "Main"})),
            ("board.delete", json!({"board": "mc"})),
        ] {
            TWICE.set(true);
            let r = call(&mut s, None, method, params);
            TWICE.set(false);
            r.unwrap_or_else(|e| panic!("{method}: {e:?}"));
            done.insert(method);
        }
        done.extend(["undo", "redo"]);
        let src = include_str!("proto.rs");
        let body = src.split("pub fn mutates").nth(1).unwrap();
        let body = body.split("=> true").next().unwrap();
        let named = body.matches("Request::").count();
        assert_eq!(done.len(), named, "run the new write here too: {body}");
    }
}
