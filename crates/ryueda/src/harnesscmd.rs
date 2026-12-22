//! The harness commands (plan 18.C): harness types written into this
//! project's own library (`library/harnesses/<id>.json`), shown, listed
//! and removed. Every write is checked as the library would load it, and
//! how the types nest across every library with the change applied.

use crate::error::{Code, Error, Result};
use crate::harness::{self, Member, Type, Types};
use crate::id::Id;
use crate::project::{Project, SELF};
use crate::source::join;
use serde_json::{Value, json};

fn folder() -> String {
    join(crate::library::DIR, harness::FOLDER)
}

fn path_of(id: &Id) -> String {
    join(&folder(), &format!("{id}.json"))
}

/// This project's own type `id`, if it has one.
fn own(p: &Project, id: &Id) -> Result<Option<Type>> {
    let lib = p.library(SELF)?;
    Ok(lib
        .harnesses
        .get(id)
        .and_then(|l| l.item.as_ref().ok())
        .cloned())
}

/// Type `t` written as this project's `id`: refused with the first fault
/// of its own or of how the types nest with it (a cycle through it, a
/// type it names that isn't there).
fn write(session: &mut crate::session::Session, id: &Id, t: Type) -> Result<Value> {
    let p = session.project();
    let path = path_of(id);
    let errors: Vec<_> = t
        .check()
        .into_iter()
        .filter(|f| f.is_error())
        .map(|f| f.with("path", &path))
        .collect();
    if !errors.is_empty() {
        return Err(crate::write::refused(&path, &errors));
    }
    let mut types = harness::types_of(p);
    let key = format!("{SELF}/{id}");
    types.insert(key.clone(), t.clone());
    let nest: Vec<_> = harness::check_all(&types)
        .into_iter()
        .map(|(_, f)| f.with("path", &path))
        .collect();
    if !nest.is_empty() {
        return Err(crate::write::refused(&path, &nest));
    }
    let leaves = harness::leaves(&types, &key)?;
    let mut w = crate::write::Writes::default();
    w.0.push((
        path,
        Some(crate::doc::to_string(&t, harness::KIND, harness::FORMAT)),
    ));
    crate::write::commit(session, &format!("harness {id}"), w)?;
    Ok(json!({"id": id, "harness": t, "leaves": leaves}))
}

/// `harness.create`: type `id` of `members`, new in this project's
/// library.
pub fn create(
    session: &mut crate::session::Session,
    id: &str,
    name: &str,
    members: Vec<Member>,
    expected: Option<&str>,
) -> Result<Value> {
    let id = Id::parse(id, "harness")?;
    let p = session.project();
    crate::server::check_revision("the library", &p.library(SELF)?.revision, expected)?;
    if p.library(SELF)?.harnesses.contains_key(&id) {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "this project's library has a harness type {id} already; harness edit changes it"
            ),
        )
        .with("param", "id"));
    }
    write(
        session,
        &id,
        Type {
            name: name.to_owned(),
            members,
        },
    )
}

/// `harness.edit`: a new name, members removed by name, members added
/// at the end.
pub fn edit(
    session: &mut crate::session::Session,
    id: &str,
    name: Option<&str>,
    add: Vec<Member>,
    remove: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let id = Id::parse(id, "harness")?;
    let p = session.project();
    crate::server::check_revision("the library", &p.library(SELF)?.revision, expected)?;
    let mut t = own(p, &id)?.ok_or_else(|| not_here(&id))?;
    if let Some(n) = name {
        t.name = n.to_owned();
    }
    for r in remove {
        let before = t.members.len();
        t.members.retain(|m| &m.name != r);
        if t.members.len() == before {
            return Err(Error::new(
                Code::NotFound,
                format!("harness type {id} has no member {r}"),
            )
            .with("member", r));
        }
    }
    t.members.extend(add);
    write(session, &id, t)
}

fn not_here(id: &Id) -> Error {
    Error::new(
        Code::NotFound,
        format!("this project's library has no harness type {id}"),
    )
    .with("harness", id.as_str())
}

/// What names type `key`: other types' members and blocks' harnesses.
fn users(p: &Project, types: &Types, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (k, t) in types {
        let alias = k.split_once('/').map_or(SELF, |(a, _)| a);
        for m in &t.members {
            if m.kind == harness::MemberKind::Harness
                && m.of
                    .as_deref()
                    .map(|o| harness::resolve(alias, o))
                    .as_deref()
                    == Some(key)
            {
                out.push(format!("harness {k}"));
            }
        }
    }
    for (bid, b) in &p.conn.blocks {
        let Ok(block) = &b.block.item else { continue };
        for (hid, h) in &block.harnesses {
            if harness::type_key(p, bid, &h.ty) == key {
                out.push(format!("{bid}/harness:{hid}"));
            }
        }
    }
    out
}

/// `harness.remove`: a type nothing names.
pub fn remove(
    session: &mut crate::session::Session,
    id: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let id = Id::parse(id, "harness")?;
    let p = session.project();
    crate::server::check_revision("the library", &p.library(SELF)?.revision, expected)?;
    if own(p, &id)?.is_none() {
        return Err(not_here(&id));
    }
    let using = users(p, &harness::types_of(p), &format!("{SELF}/{id}"));
    if !using.is_empty() {
        return Err(crate::write::has_dependents(
            &format!("harness type {id}"),
            &using,
        ));
    }
    let mut w = crate::write::Writes::default();
    w.delete(path_of(&id));
    crate::write::commit(session, &format!("harness {id}"), w)?;
    Ok(json!({"removed": id}))
}

/// `harness.show`: one type (`<id>` or `<alias>/<id>`), its leaves and
/// faults.
pub fn show(p: &Project, name: &str) -> Result<Value> {
    let (alias, id) = name.split_once('/').unwrap_or((SELF, name));
    let lib = p.library(alias)?;
    let l = Id::parse(id, "harness")
        .ok()
        .and_then(|i| lib.harnesses.get(&i))
        .ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("library {alias} has no harness type {id}"),
            )
            .with("harness", name)
        })?;
    let t = l.item.as_ref().map_err(|e| e.clone())?;
    let types = harness::types_of(p);
    let key = format!("{alias}/{id}");
    let leaves = harness::leaves(&types, &key)?;
    Ok(json!({
        "library": alias,
        "id": id,
        "harness": t,
        "leaves": leaves,
        "used_by": users(p, &types, &key),
        "faults": crate::fault::list(&l.faults),
    }))
}

/// `harness.list`: every type of every library, a library's as
/// `<alias>/<id>`.
pub fn list(p: &Project) -> Value {
    let mut out = Vec::new();
    for (alias, lib) in p.libraries.iter() {
        let Ok(lib) = lib else { continue };
        for (id, l) in &lib.harnesses {
            let reference = if alias == SELF {
                id.to_string()
            } else {
                format!("{alias}/{id}")
            };
            out.push(json!({
                "library": alias,
                "id": id,
                "reference": reference,
                "name": l.item.as_ref().map(|t| t.name.clone()).unwrap_or_default(),
                "members": l.item.as_ref().map(|t| t.members.len()).unwrap_or_default(),
                "faults": crate::fault::list(&l.faults),
            }));
        }
    }
    json!({"harnesses": out})
}

/// A `--member` of the CLI: `NAME:net`, `NAME:bus` (its notation its
/// name), `NAME:bus=NOTATION` or `NAME:harness=REF`.
pub fn member(text: &str) -> Result<Member> {
    let bad = || {
        Error::new(
            Code::Usage,
            format!(
                "--member {text:?} isn't NAME:net, NAME:bus, NAME:bus=NOTATION or NAME:harness=REF"
            ),
        )
    };
    let (name, kind) = text.rsplit_once(':').ok_or_else(bad)?;
    let (kind, of) = match kind.split_once('=') {
        Some((k, of)) => (k, Some(of.to_owned())),
        None => (kind, None),
    };
    let kind = match (kind, &of) {
        ("net", None) => harness::MemberKind::Net,
        ("bus", _) => harness::MemberKind::Bus,
        ("harness", Some(_)) => harness::MemberKind::Harness,
        _ => return Err(bad()),
    };
    Ok(Member {
        name: name.to_owned(),
        kind,
        of,
    })
}
