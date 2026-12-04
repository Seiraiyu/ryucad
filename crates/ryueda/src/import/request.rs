//! The design import's requests: `import.design` (Task 10), `import.list`,
//! `import.show` and `import.forget`.

use super::record::{self, Record};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::Project;
use crate::server::check_revision;
use crate::session::Session;
use crate::write::{Writes, commit};
use serde_json::{Value, json};
use std::path::Path;

/// A source file's BLAKE3 now, if it reads.
fn now_hash(root: &Path, rel: &str) -> Option<String> {
    let path = root.join(rel);
    let bytes = std::fs::read(path).ok()?;
    Some(blake3::hash(&bytes).to_hex().to_string())
}

/// Each source file with its recorded and present hashes, and whether
/// any moved.
fn files_of(root: &Path, r: &Record) -> (Vec<Value>, bool) {
    let mut moved = false;
    let files = r
        .files
        .iter()
        .map(|(path, blake3)| {
            let now = now_hash(root, path);
            moved |= now.as_deref() != Some(blake3.as_str());
            json!({"path": path, "blake3": blake3, "now": now})
        })
        .collect();
    (files, moved)
}

fn known(p: &Project) -> Vec<String> {
    p.imports.keys().map(|k| k.to_string()).collect()
}

fn find<'a>(p: &'a Project, name: &str) -> Result<(Id, &'a Record)> {
    let not_found = || {
        Error::new(Code::ImportNotFound, format!("there is no import {name}"))
            .with("name", name)
            .with("known", known(p))
    };
    let id = Id::parse(name, "import").map_err(|_| not_found())?;
    let l = p.imports.get(&id).ok_or_else(not_found)?;
    let r = l.item.as_ref().map_err(|e| e.clone())?;
    Ok((id, r))
}

/// `import.list`: every import, whether its source moved.
pub fn list(session: &Session) -> Value {
    let p = session.project();
    let imports: Vec<Value> = p
        .imports
        .iter()
        .map(|(name, l)| match &l.item {
            Ok(r) => {
                let (_, moved) = files_of(session.root(), r);
                json!({"name": name, "source": r.source, "files": r.files.len(),
                       "written": r.written.len(), "moved": moved})
            }
            Err(e) => json!({"name": name, "error": e.code}),
        })
        .collect();
    json!({"imports": imports})
}

/// `import.show`: one import's record, each source file now; with
/// `check`, `check_failed` when the source moved.
pub fn show(session: &Session, name: &str, check: bool) -> Result<Value> {
    let p = session.project();
    let (id, r) = find(p, name)?;
    let (files, moved) = files_of(session.root(), r);
    let answer = json!({
        "name": id,
        "path": record::path_of(&id),
        "source": r.source,
        "options": r.options,
        "ryueda": r.ryueda,
        "files": files,
        "written": r.written.len(),
        "moved": moved,
    });
    if check && moved {
        return Err(Error::new(
            Code::CheckFailed,
            format!("import {id}'s source has moved since it was imported"),
        )
        .with("report", answer));
    }
    Ok(answer)
}

/// `import.forget`: the record deleted, the files it wrote kept.
pub fn forget(session: &mut Session, name: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let id = match find(p, name) {
        Ok((id, _)) => id,
        // A record that doesn't read can still be forgotten.
        Err(e) if e.code != Code::ImportNotFound => Id::parse(name, "import")?,
        Err(e) => return Err(e),
    };
    let mut w = Writes::default();
    let path = record::path_of(&id);
    w.delete(path.clone());
    commit(session, &format!("import forget {id}"), w)?;
    Ok(json!({"name": id, "deleted": path, "revision": session.project().revision}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::record::{KIND, Layout, Options, SourceKind};

    fn project_with_record() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/demo.kicad_pro"), "{}").unwrap();
        let r = Record {
            source: SourceKind::Kicad,
            files: [(
                "../src/demo.kicad_pro".to_owned(),
                blake3::hash(b"{}").to_hex().to_string(),
            )]
            .into(),
            options: Options {
                layout: Layout::Keep,
                design: None,
                board: None,
            },
            ryueda: "0.0.0".into(),
            written: Default::default(),
        };
        std::fs::create_dir_all(root.join("imports")).unwrap();
        std::fs::write(
            root.join("imports/demo.json"),
            crate::doc::to_string(&r, KIND, record::FORMAT),
        )
        .unwrap();
        let s = Session::open(&root).unwrap();
        (dir, s)
    }

    #[test]
    fn imports_are_listed_shown_checked_and_forgotten() {
        let (dir, mut s) = project_with_record();
        let l = list(&s);
        assert_eq!(l["imports"][0]["name"], "demo");
        assert_eq!(l["imports"][0]["moved"], false);
        assert_eq!(show(&s, "demo", true).unwrap()["moved"], false);
        std::fs::write(dir.path().join("src/demo.kicad_pro"), "{\"x\": 1}").unwrap();
        assert_eq!(list(&s)["imports"][0]["moved"], true);
        let e = show(&s, "demo", true).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        assert_eq!(
            e.details["report"]["files"][0]["path"],
            "../src/demo.kicad_pro"
        );
        assert_eq!(
            show(&s, "nope", false).unwrap_err().code,
            Code::ImportNotFound
        );
        forget(&mut s, "demo", None).unwrap();
        assert!(!s.root().join("imports/demo.json").exists());
        assert_eq!(list(&s)["imports"], json!([]));
        assert_eq!(
            forget(&mut s, "demo", None).unwrap_err().code,
            Code::ImportNotFound
        );
    }
}
