//! `ryucad session --stdio` (design 603, plan 31.A) on the loop it shares
//! with ryueda (`ryu_session::stdio`, ryueda 15.B): ryucad's paths, its
//! requests answered in process, its cache flushed at the end. See
//! `docs/claude/ryucad-scripting.md`.

use crate::Cad;
use crate::error::Result;
use ryu_session::job::Job;
use ryu_session::rpc::Answer;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub use ryu_session::stdio::{Ended, Frame, Line, Options, Out, Stop, serve, write_answer};

impl ryu_session::stdio::Script for Cad {
    fn absolute(method: &str, params: &mut Value, here: &Path) {
        crate::client::absolute_params(method, params, here);
    }

    fn find_root(here: &Path) -> Result<PathBuf> {
        crate::doc::project::find_root(here)
    }

    fn writes(method: &str, params: Option<&Value>) -> bool {
        crate::proto::Request::from_rpc(method, params.cloned()).is_ok_and(|r| r.writes())
    }

    fn local(
        slot: &mut Option<crate::session::Session>,
        me: Option<&str>,
        root: &Path,
        method: &str,
        params: Option<Value>,
        job: &Job,
    ) -> Result<Answer> {
        let req = crate::proto::Request::from_rpc(method, params)?;
        let req = crate::client::with_author(req, me);
        crate::server::handle_job_raw(slot, None, me, root, req, job)
    }

    /// What a session in this process built goes to the shared cache
    /// before the process exits, as the CLI's in-process requests do.
    fn finish(slot: &Option<crate::session::Session>) {
        if let Some(r) = slot.as_ref().and_then(|s| s.disk()?.remote()) {
            r.flush(crate::cli::REMOTE_FLUSH);
        }
    }
}

/// `ryucad session --stdio`: serves stdin and stdout until stdin ends
/// (exit 0) or a Ctrl+C (130, a shell's for an interrupt). A session that
/// can't start (no project, a refused hello) or whose stdin or stdout
/// fails writes one refusal with a null id and exits with its code, as
/// the CLI would.
pub fn main(here: PathBuf, name: Option<String>, no_daemon: bool) -> std::process::ExitCode {
    ryu_session::stdio::main::<Cad>(here, name, no_daemon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use serde_json::{Value, json};
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_line_is_read_as_the_daemon_reads_it_with_its_paths_absolute() {
        let here = std::env::temp_dir().join("script");
        let l = Line::read::<Cad>(
            r#"{"jsonrpc":"2.0","id":7,"method":"export","params":{"part":"p","out":"o/p.stl"}}"#,
            &here,
        )
        .unwrap();
        assert_eq!((&l.id, l.method.as_str()), (&json!(7), "export"));
        let want = std::path::absolute(here.join("o/p.stl")).unwrap();
        assert_eq!(
            l.params.as_ref().unwrap()["out"],
            json!(want.to_string_lossy())
        );
        let (id, e) = Line::read::<Cad>("{nope", &here).unwrap_err();
        assert_eq!((id, e.code), (Value::Null, Code::InvalidJson));
        let (id, e) = Line::read::<Cad>(r#"{"id":3,"method":"part.list"}"#, &here).unwrap_err();
        assert_eq!((id, e.code), (json!(3), Code::Usage));
    }

    #[test]
    fn the_daemon_is_sent_the_scripts_id_and_params() {
        let l = Line::read::<Cad>(
            r#"{"jsonrpc":"2.0","id":"a","method":"part.list"}"#,
            Path::new("/"),
        )
        .unwrap();
        let text = l.text();
        assert!(text.ends_with('\n'));
        let back: Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(
            back,
            json!({"jsonrpc": "2.0", "id": "a", "method": "part.list"})
        );
        let hello = Line::read::<Cad>(
            r#"{"jsonrpc":"2.0","id":1,"method":"session.hello","params":{"kind":"agent","name":"b"}}"#,
            Path::new("/"),
        )
        .unwrap();
        assert_eq!(hello.hello_name(), Some(Some("b".to_owned())));
        assert_eq!(l.hello_name(), None);
    }

    /// A project in a temporary folder, and a session's options on it in
    /// this process.
    fn local() -> (tempfile::TempDir, Options) {
        let dir = tempfile::tempdir().unwrap();
        crate::server::init(dir.path(), Some(crate::units::Unit::Mm)).unwrap();
        let root = crate::doc::project::find_root(dir.path()).unwrap();
        let opts = Options {
            root: root.clone(),
            here: root,
            name: None,
            no_daemon: true,
        };
        (dir, opts)
    }

    /// Splits what a session wrote into its lines, each with the bytes
    /// it announces.
    fn frames(mut b: &[u8]) -> Vec<(Value, Vec<u8>)> {
        let mut v = Vec::new();
        while !b.is_empty() {
            let end = b.iter().position(|&c| c == b'\n').expect("a line break");
            let line = std::str::from_utf8(&b[..end]).unwrap();
            let n = Frame::of(line).binary.unwrap_or(0);
            v.push((
                serde_json::from_str(line).unwrap(),
                b[end + 1..end + 1 + n].to_vec(),
            ));
            b = &b[end + 1 + n..];
        }
        v
    }

    /// `lines` through a session: how it ended, and what it wrote.
    fn script(opts: &Options, lines: &[&str]) -> (Ended, Vec<(Value, Vec<u8>)>) {
        let out: Out<Vec<u8>> = Arc::new(Mutex::new(Vec::new()));
        let input = lines.join("\n") + "\n";
        let ended =
            serve::<Cad, _, _>(std::io::Cursor::new(input), &out, opts, &Stop::default()).unwrap();
        let bytes = std::mem::take(&mut *out.lock().unwrap());
        (ended, frames(&bytes))
    }

    #[test]
    fn a_script_runs_in_process_answer_by_answer() {
        let (_dir, opts) = local();
        let (ended, got) = script(
            &opts,
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"part.create","params":{"part":"p"}}"#,
                "",
                "{nope",
                r#"{"jsonrpc":"2.0","id":2,"method":"feature.add","params":{"part":"p","type":"box","id":"plate","params":{"x":"10","y":"20","z":"5"}}}"#,
                r#"{"jsonrpc":"2.0","id":"m","method":"mesh.get","params":{"part":"p","transfer":"binary"}}"#,
                r#"{"jsonrpc":"2.0","id":3,"method":"no.such"}"#,
                r#"{"jsonrpc":"2.0","id":4,"method":"session.hello","params":{"kind":"agent"}}"#,
                r#"{"jsonrpc":"2.0","id":5,"method":"rebuild","params":{"progress":true}}"#,
                r#"{"jsonrpc":"2.0","id":6,"method":"part.list"}"#,
            ],
        );
        assert_eq!(ended, Ended::Eof);
        // Progress lines come only for the request that asked, before its answer.
        let answers: Vec<&(Value, Vec<u8>)> = got
            .iter()
            .filter(|(v, _)| v.get("method").is_none())
            .collect();
        assert!(
            got.iter()
                .all(|(v, _)| v.get("method").is_none() || v["method"] == "progress")
        );
        let ids: Vec<&Value> = answers.iter().map(|(v, _)| &v["id"]).collect();
        assert_eq!(
            ids,
            [
                &json!(1),
                &Value::Null,
                &json!(2),
                &json!("m"),
                &json!(3),
                &json!(4),
                &json!(5),
                &json!(6)
            ]
        );
        assert_eq!(answers[1].0["error"]["data"]["code"], "invalid_json");
        assert!(
            answers[2].0["result"]["revision"].is_string(),
            "{}",
            answers[2].0
        );
        let n = answers[3].0["result"]["binary"]["length"].as_u64().unwrap();
        assert!(n > 0);
        assert_eq!(answers[3].1.len() as u64, n);
        assert_eq!(answers[4].0["error"]["data"]["code"], "usage");
        // No daemon, no participants, as with the CLI's --no-daemon.
        assert_eq!(answers[5].0["error"]["data"]["code"], "no_live_session");
        assert_eq!(
            answers[6].0["result"]["parts"][0]["failed"], 0,
            "{}",
            answers[6].0
        );
        assert_eq!(answers[7].0["result"]["parts"][0]["part"], "p");
    }

    #[test]
    fn relative_paths_mean_the_scripts_folder_in_process_too() {
        let (dir, mut opts) = local();
        let out = dir.path().join("out");
        std::fs::create_dir(&out).unwrap();
        opts.here = out.clone();
        let (_, got) = script(
            &opts,
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"part.create","params":{"part":"p"}}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"feature.add","params":{"part":"p","type":"box","id":"plate","params":{"x":"10","y":"20","z":"5"}}}"#,
                r#"{"jsonrpc":"2.0","id":3,"method":"export","params":{"part":"p","out":"p.stl"}}"#,
            ],
        );
        assert!(got[2].0.get("result").is_some(), "{}", got[2].0);
        assert!(out.join("p.stl").is_file());
    }
}
