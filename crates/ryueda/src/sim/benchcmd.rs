//! `sim list | show | create | edit | delete` (design 1144, 12.C): a
//! design project's testbenches, as documents in `sims/<id>.json`.
//! Writes are judged before they are written: a testbench that doesn't
//! read, or whose shape or references are wrong, is refused with its
//! first fault, so no command writes one a run would refuse for its
//! file alone.

use super::bench::{self, Bench, KIND, path_of};
use super::edit;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::project::Project;
use crate::server::check_revision;
use crate::session::Session;
use crate::write::{Writes, commit, new_id};
use serde_json::{Value, json};

/// The testbench `text` names, by ID or by its name (when one has it).
pub(crate) fn find(p: &Project, text: &str) -> Result<Id> {
    if let Some(id) = p.sims.keys().find(|k| k.as_str() == text) {
        return Ok(id.clone());
    }
    let mut hits = p
        .sims
        .iter()
        .filter(|(_, l)| l.item.as_ref().is_ok_and(|b| b.name == text));
    match (hits.next(), hits.next()) {
        (Some((id, _)), None) => Ok(id.clone()),
        _ => Err(Error::new(
            Code::NotFound,
            format!("there is no testbench {text}; `ryueda sim list` lists them"),
        )
        .with("reference", format!("sim/{text}"))),
    }
}

/// A testbench as read, or its error naming it.
pub(crate) fn read<'a>(p: &'a Project, id: &Id) -> Result<&'a Bench> {
    p.sims[id].item.as_ref().map_err(Clone::clone)
}

/// Every fault of a testbench: its file's ([`bench::judge`], found as it
/// loaded) and the project's ([`bench::judge_in`]).
fn faults(p: &Project, id: &Id, b: &Bench) -> Vec<Fault> {
    let path = path_of(id);
    let mut out = p.sims[id].faults.clone();
    out.extend(
        bench::judge_in(p, b)
            .into_iter()
            .map(|f| f.with("path", &path)),
    );
    out
}

/// A testbench's summary line in `sim list`.
fn summary(p: &Project, id: &Id) -> Value {
    let mut v = json!({"id": id, "path": path_of(id)});
    match &p.sims[id].item {
        Ok(b) => {
            let f = faults(p, id, b);
            v["name"] = json!(b.name);
            v["design"] = json!(b.design);
            v["analyses"] = json!(b.analyses.iter().map(|a| &a.id).collect::<Vec<_>>());
            v["measures"] = json!(b.measures.len());
            v["faults"] = json!(f.iter().map(|f| &f.error).collect::<Vec<_>>());
        }
        Err(e) => v["error"] = json!(e),
    }
    v
}

/// `sim.list`: every testbench, with its design, analyses, how many
/// measures it has, and its faults.
pub fn list(p: &Project) -> Value {
    let sims: Vec<Value> = p.sims.keys().map(|id| summary(p, id)).collect();
    json!({"sims": sims, "revision": p.revision})
}

/// `sim.show`: a testbench's document and its faults.
pub fn show(p: &Project, text: &str) -> Result<Value> {
    let id = find(p, text)?;
    let b = read(p, &id)?;
    let f = faults(p, &id, b);
    Ok(json!({
        "sim": id, "name": b.name, "path": path_of(&id), "bench": b,
        "faults": f.iter().map(|f| &f.error).collect::<Vec<_>>(),
        "revision": p.revision,
    }))
}

/// Refuses `b` with its first error, as [`bench::judge`] and
/// [`bench::judge_in`] find them.
pub(crate) fn judged(p: &Project, id: &Id, b: &Bench) -> Result<()> {
    let path = path_of(id);
    let first = bench::judge(b)
        .into_iter()
        .chain(bench::judge_in(p, b))
        .find(Fault::is_error);
    match first {
        Some(f) => Err(f.error.with("path", &path)),
        None => Ok(()),
    }
}

/// Writes `b` as testbench `id`, and answers with it.
fn write(session: &mut Session, id: &Id, b: &Bench, what: &str) -> Result<Value> {
    judged(session.project(), id, b)?;
    let mut w = Writes::default();
    w.put(path_of(id), b, KIND);
    commit(session, &format!("sim {} {what}", b.name), w)?;
    Ok(json!({
        "sim": id, "name": b.name, "path": path_of(id), "bench": b,
        "revision": session.project().revision,
    }))
}

/// What `sim.create` makes.
pub struct Create<'a> {
    pub name: &'a str,
    /// By ID or name; the project's only design when absent.
    pub design: Option<&'a str>,
    pub ground: &'a str,
    pub scope: Option<&'a str>,
    pub id: Option<&'a str>,
    /// Applied to the new testbench before it is judged ([`edit`]).
    pub ops: &'a [Value],
}

/// `sim.create`: a testbench of a design, its ground given, filled by
/// ops.
pub fn create(session: &mut Session, c: &Create, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let design = crate::netlist::one_design(p, c.design)?;
    let id = new_id(c.id, "sim", |s| p.sims.keys().any(|k| k.as_str() == s))?;
    let empty = Bench {
        name: c.name.to_owned(),
        design,
        ground: c.ground.to_owned(),
        scope: c.scope.map(str::to_owned),
        nodes: Vec::new(),
        sources: Vec::new(),
        loads: Vec::new(),
        models: Vec::new(),
        analyses: Vec::new(),
        probes: Vec::new(),
        measures: Vec::new(),
        limits: None,
    };
    let b = edit::apply(&empty, c.ops)?;
    write(session, &id, &b, "created")
}

/// `sim.edit`: a new name, and ops applied in order.
pub fn edit(
    session: &mut Session,
    sim: &str,
    name: Option<&str>,
    ops: &[Value],
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let id = find(p, sim)?;
    let before = read(p, &id)?;
    if name.is_none() && ops.is_empty() {
        return Err(Error::new(Code::InvalidParam, "give --name or --ops").with("param", "ops"));
    }
    let mut b = edit::apply(before, ops)?;
    if let Some(n) = name {
        b.name = n.to_owned();
    }
    write(session, &id, &b, "edited")
}

/// `sim.delete`: a testbench's file.
pub fn delete(session: &mut Session, sim: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let id = find(p, sim)?;
    let mut w = Writes::default();
    w.delete(path_of(&id));
    commit(session, &format!("sim {id} deleted"), w)?;
    Ok(json!({"sim": id, "deleted": true, "revision": session.project().revision}))
}
