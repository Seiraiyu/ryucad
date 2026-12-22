//! Manufacturing (ryucad 50.C, design 1500 phases 5 and 6): how a part is
//! made (`manufacture.json`, `manufacture.set`) and the package a shop's
//! upload page takes (`manufacture.package`), built through the methods
//! agents call, as release packages are.

use crate::doc::id::Id;
use crate::doc::manufacture::{MANUFACTURE, ManufactureFile};
use crate::doc::project::part_dir;
use crate::error::{Code, Error, Result};
use crate::part::{check_revision, part_id};
use crate::session::Session;
use serde_json::{Value, json};

/// The part's file as it stands: none is the empty file; refused while
/// it doesn't read.
pub(crate) fn current(session: &Session, part: &Id) -> Result<ManufactureFile> {
    match &session.project().part(part)?.manufacture {
        None => Ok(ManufactureFile::default()),
        Some(Ok(f)) => Ok(f.clone()),
        Some(Err(e)) => Err(e.clone()),
    }
}

/// The file's fields alone, as an answer gives them.
fn fields(f: &ManufactureFile) -> Value {
    let mut v = f.to_json();
    let m = v.as_object_mut().expect("an object");
    m.remove("format");
    m.remove("kind");
    v
}

/// `manufacture.set`: each given field set (`""` clears it), the file
/// written, or removed when no field is left.
pub fn set(
    session: &mut Session,
    part: &str,
    given: [(&str, Option<String>); 5],
    expected: Option<&str>,
) -> Result<Value> {
    let id = part_id(part)?;
    check_revision(session.project().part(&id)?, expected)?;
    if given.iter().all(|(_, v)| v.is_none()) {
        return Err(Error::new(
            Code::Usage,
            "give at least one of --process, --material, --finish, --colour, --note (\"\" clears one)",
        ));
    }
    let mut file = current(session, &id)?;
    for (field, v) in given {
        if let Some(v) = v {
            file.set(field, Some(v))?;
        }
    }
    let at = part_dir(session.root(), &id).join(MANUFACTURE);
    if file.is_empty() {
        if at.exists() {
            session.remove_file(&at)?;
        }
    } else {
        session.write_json(&at, &file.to_json())?;
    }
    session.reload()?;
    let p = session.project().part(&id)?;
    Ok(json!({"part": id, "manufacture": fields(&file), "revision": p.revision}))
}
