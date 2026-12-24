//! Requests on what holds connectivity: blocks (their names, ports and
//! buses), rails, net classes and designs. Each write is one logged,
//! undoable change: a block's guarded by its revision, the rest by the
//! project's.

use crate::conn::{
    self, BLOCKS, Block, Bus, CLASSES, Class, DESIGNS, Design, Direction, Node, Port, PortKind,
    RAILS, Rail,
};
use crate::design::{BlockFiles, Part, block_path, part_path, top_path};
use crate::error::{Code, Error, Result};
use crate::fault;
use crate::id::Id;
use crate::library::Loaded;
use crate::project::Project;
use crate::server::check_revision;
use crate::session::Session;
use crate::write::{self, Writes, commit, has_dependents, new_id, set_opt, users};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A net's or a rail's intent, as a request gives it: quantities as
/// text, a class by ID or name. An empty text clears a field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IntentArgs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance: Option<String>,
}

/// The class a request names, by ID or name; empty for none.
pub fn class_ref(p: &Project, text: &str) -> Result<Option<Id>> {
    if text.is_empty() {
        return Ok(None);
    }
    p.conn.class(text).cloned().map(Some).ok_or_else(|| {
        Error::new(Code::NotFound, format!("there is no class {text}")).with("class", text)
    })
}

/// Writes `args` over a net's or rail's intent fields.
pub fn fill_intent(
    p: &Project,
    args: &IntentArgs,
    class: &mut Option<Id>,
    fields: [&mut Option<String>; 3],
) -> Result<()> {
    if let Some(c) = &args.class {
        *class = class_ref(p, c).map_err(|e| e.with("param", "class"))?;
    }
    let [v, c, z] = fields;
    set_opt(v, &args.voltage);
    set_opt(c, &args.current);
    set_opt(z, &args.impedance);
    Ok(())
}

fn loaded_json<T: Serialize>(l: &Loaded<T>, key: &str) -> Value {
    let mut v = json!({"faults": fault::list(&l.faults)});
    match &l.item {
        Ok(t) => v[key] = json!(t),
        Err(e) => v["error"] = json!(e),
    }
    v
}

/// A project-level object's answer: its reference, file, contents,
/// faults and the project's revision.
fn top_json<T: Serialize>(
    p: &Project,
    folder: &str,
    key: &str,
    map: &BTreeMap<Id, Loaded<T>>,
    id: &Id,
) -> Value {
    let mut v = map
        .get(id)
        .map_or_else(|| json!({}), |l| loaded_json(l, key));
    v["reference"] = json!(format!("{key}/{id}"));
    v["path"] = json!(top_path(folder, id));
    v["revision"] = json!(p.revision);
    v
}

fn top_list<T>(
    p: &Project,
    key: &str,
    plural: &str,
    map: &BTreeMap<Id, Loaded<T>>,
    name: impl Fn(&T) -> &str,
) -> Value {
    let list: Vec<Value> = map
        .iter()
        .map(|(id, l)| {
            let mut v =
                json!({"id": id, "reference": format!("{key}/{id}"), "faults": l.faults.len()});
            match &l.item {
                Ok(t) => v["name"] = json!(name(t)),
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    json!({plural: list, "revision": p.revision})
}

/// The object a request names among `map`, by ID or name, as read.
fn top_get<'a, T: Clone>(
    map: &'a BTreeMap<Id, Loaded<T>>,
    found: Option<&'a Id>,
    what: &str,
    text: &str,
) -> Result<(Id, T)> {
    let id = found.ok_or_else(|| {
        Error::new(Code::NotFound, format!("there is no {what} {text}")).with(what, text)
    })?;
    let item = map[id].item.clone().map_err(|e| e.with(what, text))?;
    Ok((id.clone(), item))
}

fn named<'a, T>(
    map: &'a BTreeMap<Id, Loaded<T>>,
    text: &str,
    name: impl Fn(&T) -> &str,
) -> Option<&'a Id> {
    map.keys().find(|id| id.as_str() == text).or_else(|| {
        let mut hits = map
            .iter()
            .filter(|(_, l)| l.item.as_ref().is_ok_and(|t| name(t) == text));
        hits.next()
            .map(|(id, _)| id)
            .filter(|_| hits.next().is_none())
    })
}

/// `rail.add`.
pub fn rail_add(
    session: &mut Session,
    name: &str,
    id: Option<&str>,
    intent: &IntentArgs,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let id = crate::write::new_named_id(id, Some(name), "rail", |s| p.conn.has_rail(s))?;
    let mut r = Rail {
        name: name.to_owned(),
        class: None,
        voltage: None,
        current: None,
        impedance: None,
        tags: Default::default(),
    };
    fill_intent(
        p,
        intent,
        &mut r.class,
        [&mut r.voltage, &mut r.current, &mut r.impedance],
    )?;
    let mut w = Writes::default();
    w.put(top_path(RAILS, &id), &r, conn::RAIL_KIND);
    commit(session, &format!("rail {name}"), w)?;
    let p = session.project();
    Ok(top_json(p, RAILS, "rail", &p.conn.rails, &id))
}

/// `rail.edit`: a new name, class or intent.
pub fn rail_edit(
    session: &mut Session,
    rail: &str,
    name: Option<&str>,
    intent: &IntentArgs,
    rekey_to: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let (id, mut r) = rail_named(p, rail)?;
    let was = r.clone();
    if let Some(n) = name {
        r.name = n.to_owned();
    }
    fill_intent(
        p,
        intent,
        &mut r.class,
        [&mut r.voltage, &mut r.current, &mut r.impedance],
    )?;
    // `--id` alone writes nothing at the old path.
    if rekey_to.is_none() || r != was {
        let mut w = Writes::default();
        w.put(rail_path(&id), &r, conn::RAIL_KIND);
        commit(session, &format!("rail {id}"), w)?;
    }
    // A new ID (ryueda 15.B): renamed everywhere, in the same staged run.
    let mut touched = Vec::new();
    let mut id = id;
    if let Some(t) = rekey_to {
        let p = session.project();
        let to = new_id(Some(t), "rail", |s| p.conn.has_rail(s))?;
        touched = crate::rekey::commit(
            session,
            &format!("rail {id} --id {to}"),
            &crate::clash::Renamed::Rail {
                old: id.to_string(),
                to: to.to_string(),
            },
        )?;
        id = to;
    }
    let p = session.project();
    let mut v = top_json(p, RAILS, "rail", &p.conn.rails, &id);
    if !touched.is_empty() {
        v["touched"] = serde_json::json!(touched);
    }
    Ok(v)
}

/// The rail `text` names (an ID or a name), as read.
pub fn rail_named(p: &Project, text: &str) -> Result<(Id, Rail)> {
    top_get(&p.conn.rails, crate::refs::rail_id(p, text), "rail", text)
}

/// A rail's file.
pub fn rail_path(id: &Id) -> String {
    top_path(RAILS, id)
}

/// `rail.delete`: refused while anything names the rail, unless
/// `reassign` names where it all goes (ryueda 15.B, #1592): a rail
/// (renamed onto it everywhere) or a net of the one block that uses it.
pub fn rail_delete(
    session: &mut Session,
    rail: &str,
    reassign: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let (id, _) = top_get(&p.conn.rails, crate::refs::rail_id(p, rail), "rail", rail)?;
    let mut touched = Vec::new();
    let mut dropped = Vec::new();
    match reassign {
        None => {
            let using = users(p, &Node::Rail(id.clone()), None);
            if !using.is_empty() {
                let mut e = has_dependents(&format!("rail {id}"), &using);
                e.message
                    .push_str("; move them with --reassign <net|rail>, or one by one");
                return Err(e);
            }
            let mut w = Writes::default();
            w.delete(top_path(RAILS, &id));
            commit(session, &format!("rail {id}"), w)?;
        }
        Some(t) if t.starts_with("rail:") || !t.contains('/') => {
            let (to, _) = rail_named(p, t.strip_prefix("rail:").unwrap_or(t))?;
            if to == id {
                return Err(Error::new(
                    Code::InvalidParam,
                    "a rail can't be reassigned onto itself",
                )
                .with("param", "reassign"));
            }
            let what = crate::clash::Renamed::Rail {
                old: id.to_string(),
                to: to.to_string(),
            };
            let f = crate::rekey::files(session);
            let mut w = crate::rekey::writes_over(&f, &what);
            crate::rekey::erc_waivers(session, &what, &f, &mut w)?;
            // Onto a rail that is: its file stays, the old one goes.
            w.0.retain(|(path, _)| *path != rail_path(&to));
            touched = w.paths().iter().map(|p| (*p).to_owned()).collect();
            commit(session, &format!("rail {id} --reassign rail:{to}"), w)?;
        }
        Some(t) => {
            let (w, d) = crate::rekey::onto_net(session, &id, t)?;
            touched = w.paths().iter().map(|p| (*p).to_owned()).collect();
            dropped = d;
            commit(session, &format!("rail {id} --reassign {t}"), w)?;
        }
    }
    let mut a = json!({"deleted": format!("rail/{id}"), "revision": session.project().revision});
    if !touched.is_empty() {
        a["touched"] = json!(touched);
    }
    if !dropped.is_empty() {
        a["dropped"] = json!(dropped);
    }
    Ok(a)
}

pub fn rail_list(p: &Project) -> Value {
    top_list(p, "rail", "rails", &p.conn.rails, |r| &r.name)
}

/// `class.add`.
pub fn class_add(
    session: &mut Session,
    name: &str,
    id: Option<&str>,
    description: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    if p.conn.class(name).is_some() {
        return Err(Error::new(
            Code::DuplicateId,
            format!("there is already a class {name}"),
        )
        .with("class", name));
    }
    let id = new_id(id, "class", |s| {
        p.conn.classes.keys().any(|k| k.as_str() == s)
    })?;
    let c = Class {
        name: name.to_owned(),
        description: description.unwrap_or_default().to_owned(),
    };
    let mut w = Writes::default();
    w.put(top_path(CLASSES, &id), &c, conn::CLASS_KIND);
    commit(session, &format!("class {name}"), w)?;
    let p = session.project();
    Ok(top_json(p, CLASSES, "class", &p.conn.classes, &id))
}

/// `class.edit`.
pub fn class_edit(
    session: &mut Session,
    class: &str,
    name: Option<&str>,
    description: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let (id, mut c) = top_get(&p.conn.classes, p.conn.class(class), "class", class)?;
    if let Some(n) = name {
        c.name = n.to_owned();
    }
    if let Some(d) = description {
        c.description = d.to_owned();
    }
    let mut w = Writes::default();
    w.put(top_path(CLASSES, &id), &c, conn::CLASS_KIND);
    commit(session, &format!("class {id}"), w)?;
    let p = session.project();
    Ok(top_json(p, CLASSES, "class", &p.conn.classes, &id))
}

/// `class.delete`: refused while a net or rail names it.
pub fn class_delete(session: &mut Session, class: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let (id, _) = top_get(&p.conn.classes, p.conn.class(class), "class", class)?;
    let using = class_members(p, &id);
    if !using.is_empty() {
        return Err(has_dependents(&format!("class {id}"), &using));
    }
    let mut w = Writes::default();
    w.delete(top_path(CLASSES, &id));
    commit(session, &format!("class {id}"), w)?;
    Ok(json!({"deleted": format!("class/{id}"), "revision": session.project().revision}))
}

/// The nets (`<block>/<net>`) and rails (`rail/<id>`) a class holds,
/// each by its own `class` (ryueda 19.D's Rules tile lists them).
pub fn class_members(p: &Project, id: &Id) -> Vec<String> {
    let mut using: Vec<String> = Vec::new();
    for (bid, b) in &p.conn.blocks {
        for (nid, n) in &b.nets {
            if n.item.as_ref().is_ok_and(|n| n.class.as_ref() == Some(id)) {
                using.push(format!("{bid}/{nid}"));
            }
        }
    }
    for (rid, r) in &p.conn.rails {
        if r.item.as_ref().is_ok_and(|r| r.class.as_ref() == Some(id)) {
            using.push(format!("rail/{rid}"));
        }
    }
    using
}

/// `class.list`; with `members`, each class's nets and rails.
pub fn class_list(p: &Project, members: bool) -> Value {
    let mut v = top_list(p, "class", "classes", &p.conn.classes, |c| &c.name);
    if members && let Some(list) = v["classes"].as_array_mut() {
        for (c, id) in list.iter_mut().zip(p.conn.classes.keys()) {
            c["members"] = json!(class_members(p, id));
        }
    }
    v
}

/// `design.create`: a design of a root block.
pub fn design_create(
    session: &mut Session,
    name: &str,
    root: &str,
    id: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let root = write::block(p, root)?.id.clone();
    let id = new_id(id, "design", |s| {
        p.conn.designs.keys().any(|k| k.as_str() == s)
    })?;
    let d = Design {
        name: name.to_owned(),
        root,
    };
    let mut w = Writes::default();
    w.put(top_path(DESIGNS, &id), &d, conn::DESIGN_KIND);
    commit(session, &format!("design {name}"), w)?;
    let p = session.project();
    Ok(top_json(p, DESIGNS, "design", &p.conn.designs, &id))
}

/// `design.edit`: a new name or root.
pub fn design_edit(
    session: &mut Session,
    design: &str,
    name: Option<&str>,
    root: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let found = named(&p.conn.designs, design, |d: &Design| &d.name);
    let (id, mut d) = top_get(&p.conn.designs, found, "design", design)?;
    if let Some(n) = name {
        d.name = n.to_owned();
    }
    if let Some(r) = root {
        d.root = write::block(p, r)?.id.clone();
    }
    let mut w = Writes::default();
    w.put(top_path(DESIGNS, &id), &d, conn::DESIGN_KIND);
    commit(session, &format!("design {id}"), w)?;
    let p = session.project();
    Ok(top_json(p, DESIGNS, "design", &p.conn.designs, &id))
}

/// `design.delete`: its blocks stay.
pub fn design_delete(session: &mut Session, design: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let found = named(&p.conn.designs, design, |d: &Design| &d.name);
    let (id, _) = top_get(&p.conn.designs, found, "design", design)?;
    let mut w = Writes::default();
    w.delete(top_path(DESIGNS, &id));
    commit(session, &format!("design {id}"), w)?;
    Ok(json!({"deleted": format!("design/{id}"), "revision": session.project().revision}))
}

pub fn design_list(p: &Project) -> Value {
    let mut v = top_list(p, "design", "designs", &p.conn.designs, |d| &d.name);
    // Each readable design's root block: the window's navigator learns
    // its tree from it when the netlist is refused (#1103).
    for d in v["designs"].as_array_mut().into_iter().flatten() {
        let root = d["id"]
            .as_str()
            .and_then(|i| Id::parse(i, "design").ok())
            .and_then(|i| p.conn.designs.get(&i))
            .and_then(|l| l.item.as_ref().ok())
            .map(|x| x.root.to_string());
        if let Some(r) = root {
            d["root"] = json!(r);
        }
    }
    v
}

/// A port op of `block.edit`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortOp {
    /// A port; `kind: bus` makes a bus port, its name in bus notation
    /// (`D[0..7]`) making the bus and its member nets (plan 18.C);
    /// `kind: harness` a harness port of `harness`, a harness of the
    /// block.
    Add {
        name: String,
        direction: Direction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voltage: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "PortKind::is_net")]
        kind: PortKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        harness: Option<String>,
    },
    /// An empty voltage clears it.
    Set {
        port: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<Direction>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voltage: Option<String>,
    },
    Remove {
        port: String,
    },
}

/// A bus op of `block.edit`: nets by ID or name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum BusOp {
    /// A bus of `nets`; with `expand`, `name` is bus notation
    /// (`D[0..7]`, `I2C{SDA SCL}`) and the bus is its members, nets the
    /// block has used and the others made (plan 18.C).
    Add {
        name: String,
        #[serde(default)]
        nets: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        expand: bool,
    },
    Set {
        bus: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nets: Option<Vec<String>>,
    },
    Remove {
        bus: String,
    },
}

/// An op on a block's harnesses (plan 18.C).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum HarnessOp {
    /// A harness of type `ty` (`<id>` or `<alias>/<id>`): each leaf in
    /// `bind` the block's net named (by name or ID), every other a net
    /// made, named `<name>.<leaf>`.
    Add {
        name: String,
        #[serde(rename = "type")]
        ty: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        bind: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// A harness no port carries, its nets kept.
    Remove { harness: String },
}

/// A block's answer: its file, what it holds, its faults and revision.
pub fn block_json(b: &BlockFiles) -> Value {
    let mut v = loaded_json(&b.block, "block");
    v["reference"] = json!(b.id);
    v["path"] = json!(block_path(&b.id));
    v["revision"] = json!(b.revision);
    v["faults"] = fault::list(&b.faults());
    let names = |m: &dyn Fn() -> Vec<Value>| Value::Array(m());
    v["components"] = names(&|| {
        b.components
            .iter()
            .map(|(id, c)| {
                let mut v = json!({"id": id});
                if let Ok(c) = &c.item {
                    v["refdes"] = json!(c.refdes);
                }
                v
            })
            .collect()
    });
    v["nets"] = names(&|| {
        b.nets
            .iter()
            .map(|(id, n)| {
                let mut v = json!({"id": id});
                if let Ok(n) = &n.item {
                    v["name"] = json!(n.name);
                }
                v
            })
            .collect()
    });
    v["instances"] = names(&|| {
        b.instances
            .iter()
            .map(|(id, i)| {
                let mut v = json!({"id": id});
                if let Ok(i) = &i.item {
                    v["of"] = json!(i.of);
                }
                v
            })
            .collect()
    });
    v
}

/// `block.create`.
pub fn block_create(
    session: &mut Session,
    name: &str,
    id: Option<&str>,
    description: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let id = new_id(id, "block", |s| {
        p.conn.blocks.keys().any(|k| k.as_str() == s)
    })?;
    let b = Block {
        name: name.to_owned(),
        description: description.unwrap_or_default().to_owned(),
        ports: BTreeMap::new(),
        buses: BTreeMap::new(),
        properties: BTreeMap::new(),
        harnesses: BTreeMap::new(),
    };
    let mut w = Writes::default();
    w.put(block_path(&id), &b, conn::BLOCK_KIND);
    commit(session, &format!("block {name}"), w)?;
    Ok(block_json(session.project().conn.block(&id)?))
}

/// The port a request names in `b`, by ID or name.
fn port_of(b: &Block, block: &Id, text: &str) -> Result<Id> {
    b.port(text).cloned().ok_or_else(|| {
        Error::new(
            Code::PortNotFound,
            format!("block {block} has no port {text}"),
        )
        .with("port", text)
    })
}

/// What names port `port` of block `b`: its own pins and instance ports,
/// and every instance of `b` that maps it.
fn port_users(p: &Project, b: &Id, port: &Id) -> Vec<String> {
    let mut out = users(p, &Node::Port(port.clone()), Some(b));
    for (bid, x) in &p.conn.blocks {
        for (iid, i) in &x.instances {
            if i.item
                .as_ref()
                .is_ok_and(|i| &i.of == b && i.ports.contains_key(port))
            {
                out.push(format!("{bid}/{iid}/{port}"));
            }
        }
    }
    out
}

/// What `block.edit` changes; what it leaves out stays.
pub struct BlockChanges<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub ports: &'a [PortOp],
    pub buses: &'a [BusOp],
    pub harnesses: &'a [HarnessOp],
    /// Text sets, `null` removes.
    pub properties: &'a serde_json::Map<String, Value>,
}

/// `block.edit`: a new name or description, ops on ports and buses, and
/// the block's properties.
pub fn block_edit(
    session: &mut Session,
    block: &str,
    changes: BlockChanges,
    expected: Option<&str>,
) -> Result<Value> {
    let BlockChanges {
        name,
        description,
        ports,
        buses,
        harnesses,
        properties,
    } = changes;
    let p = session.project();
    let files = write::block(p, block)?;
    check_revision(&format!("block {}", files.id), &files.revision, expected)?;
    let bid = files.id.clone();
    let mut b = files
        .block
        .item
        .clone()
        .map_err(|e| e.with("block", block))?;
    if let Some(n) = name {
        b.name = n.to_owned();
    }
    if let Some(d) = description {
        b.description = d.to_owned();
    }
    // Nets a bus in notation or a harness made (plan 18.C), written with
    // the block.
    let mut made: Vec<(Id, conn::Net)> = Vec::new();
    // Harnesses before ports: a harness port may carry one added here.
    for (i, op) in harnesses.iter().enumerate() {
        let at = |e: Error| e.with("pointer", format!("/harnesses/{i}"));
        match op {
            HarnessOp::Add { name, ty, bind, id } => {
                add_harness(p, files, &mut b, &mut made, name, ty, bind, id.as_deref())
                    .map_err(at)?;
            }
            HarnessOp::Remove { harness } => {
                let hid = harness_of(&b, &bid, harness).map_err(at)?;
                let carried: Vec<String> = b
                    .ports
                    .iter()
                    .filter(|(_, x)| x.harness.as_ref() == Some(&hid))
                    .map(|(id, _)| format!("{bid}/port:{id}"))
                    .collect();
                if !carried.is_empty() {
                    return Err(at(has_dependents(&format!("harness {hid}"), &carried)));
                }
                b.harnesses.remove(&hid);
            }
        }
    }
    for (i, op) in ports.iter().enumerate() {
        let at = |e: Error| e.with("pointer", format!("/ports/{i}"));
        match op {
            PortOp::Add {
                name,
                direction,
                voltage,
                id,
                kind,
                harness,
            } => {
                let id = crate::write::new_named_id(id.as_deref(), Some(name), "port", |s| {
                    b.ports.keys().any(|k| k.as_str() == s)
                })
                .map_err(at)?;
                let mut port = Port::net(
                    name.clone(),
                    *direction,
                    voltage.clone().filter(|v| !v.is_empty()),
                );
                port.kind = *kind;
                match kind {
                    PortKind::Net => {}
                    PortKind::Bus => {
                        port.bus =
                            Some(expand_bus(files, &mut b, &mut made, name, None).map_err(at)?);
                    }
                    PortKind::Harness => {
                        let h = harness.as_deref().unwrap_or(name);
                        port.harness = Some(harness_of(&b, &bid, h).map_err(at)?);
                    }
                }
                b.ports.insert(id, port);
            }
            PortOp::Set {
                port,
                name,
                direction,
                voltage,
            } => {
                let id = port_of(&b, &bid, port).map_err(at)?;
                let x = b.ports.get_mut(&id).expect("found");
                if let Some(n) = name {
                    x.name = n.clone();
                }
                if let Some(d) = direction {
                    x.direction = *d;
                }
                set_opt(&mut x.voltage, voltage);
            }
            PortOp::Remove { port } => {
                let id = port_of(&b, &bid, port).map_err(at)?;
                let using = port_users(p, &bid, &id);
                if !using.is_empty() {
                    return Err(at(has_dependents(&format!("port {id}"), &using)));
                }
                b.ports.remove(&id);
            }
        }
    }
    let net = |text: &str| {
        files.net(text)?.cloned().ok_or_else(|| {
            Error::new(Code::NetNotFound, format!("block {bid} has no net {text}"))
                .with("net", text)
        })
    };
    for (i, op) in buses.iter().enumerate() {
        let at = |e: Error| e.with("pointer", format!("/buses/{i}"));
        let bus_of = |b: &Block, text: &str| {
            b.buses
                .keys()
                .find(|id| id.as_str() == text)
                .or_else(|| {
                    b.buses
                        .iter()
                        .find(|(_, x)| x.name == text)
                        .map(|(id, _)| id)
                })
                .cloned()
        };
        match op {
            BusOp::Add {
                name,
                id,
                expand: true,
                ..
            } => {
                expand_bus(files, &mut b, &mut made, name, id.as_deref()).map_err(at)?;
            }
            BusOp::Add { name, nets, id, .. } => {
                let id = crate::write::new_named_id(id.as_deref(), Some(name), "bus", |s| {
                    b.buses.keys().any(|k| k.as_str() == s)
                })
                .map_err(at)?;
                let nets: Vec<Node> = nets
                    .iter()
                    .map(|n| net(n).map(Node::Net))
                    .collect::<Result<_>>()
                    .map_err(at)?;
                duplicate_refused(&bid, name, &nets).map_err(at)?;
                b.buses.insert(
                    id,
                    Bus {
                        name: name.clone(),
                        nets,
                    },
                );
            }
            BusOp::Set { bus, name, nets } => {
                let id = bus_of(&b, bus).ok_or_else(|| {
                    at(Error::new(
                        Code::NotFound,
                        format!("block {bid} has no bus {bus}"),
                    ))
                })?;
                let nets: Option<Vec<Node>> = nets
                    .as_ref()
                    .map(|n| {
                        n.iter()
                            .map(|x| net(x).map(Node::Net))
                            .collect::<Result<_>>()
                    })
                    .transpose()
                    .map_err(at)?;
                if let Some(n) = &nets {
                    let shown = name.as_deref().unwrap_or(&b.buses[&id].name).to_owned();
                    duplicate_refused(&bid, &shown, n).map_err(at)?;
                }
                let x = b.buses.get_mut(&id).expect("found");
                if let Some(n) = name {
                    x.name = n.clone();
                }
                if let Some(n) = nets {
                    x.nets = n;
                }
            }
            BusOp::Remove { bus } => {
                let id = bus_of(&b, bus).ok_or_else(|| {
                    at(Error::new(
                        Code::NotFound,
                        format!("block {bid} has no bus {bus}"),
                    ))
                })?;
                b.buses.remove(&id);
            }
        }
    }
    crate::props::apply(&mut b.properties, properties)?;
    let mut w = Writes::default();
    for (id, n) in &made {
        w.put(part_path(&bid, Part::Net, id), n, conn::NET_KIND);
    }
    w.put(block_path(&bid), &b, conn::BLOCK_KIND);
    commit(session, &format!("block {bid}"), w)?;
    Ok(block_json(session.project().conn.block(&bid)?))
}

/// `project.edit`: the manifest's properties and schematic settings, one
/// logged change guarded by the project's revision.
#[allow(clippy::too_many_arguments)]
pub fn project_edit(
    session: &mut Session,
    properties: &serde_json::Map<String, Value>,
    size: Option<crate::project::PaperSize>,
    orientation: Option<crate::project::Orientation>,
    fit: Option<bool>,
    sizes: Option<Vec<crate::project::PaperSize>>,
    style_from: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let mut m = p.manifest.clone();
    match style_from {
        None => {}
        Some("") => m.schematic.style_from = None,
        Some(a) => {
            if !m.libraries.keys().any(|k| k.as_str() == a) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("{a} isn't one of this project's library aliases"),
                )
                .with("param", "style_from"));
            }
            m.schematic.style_from = Some(Id::parse(a, "alias")?);
        }
    }
    crate::props::apply(&mut m.properties, properties)?;
    if let Some(s) = size {
        m.schematic.sheet.size = s;
    }
    if let Some(o) = orientation {
        m.schematic.sheet.orientation = o;
    }
    if let Some(f) = fit {
        m.schematic.sheet.fit = f;
    }
    if let Some(list) = sizes {
        m.schematic.sheet.sizes = list;
    }
    let mut w = Writes::default();
    w.0.push((crate::project::MANIFEST.to_owned(), Some(m.to_text())));
    // An organisation style from another repository is pinned in the
    // lock when it isn't yet, and let go when nothing takes it (#1472).
    if m.schematic.style_from != p.manifest.schematic.style_from {
        w.0.extend(crate::libdeps::relock_writes(session, &m)?);
    }
    commit(session, "the project", w)?;
    let p = session.project();
    let (width, height) = p.manifest.schematic.sheet.size_nm();
    Ok(json!({
        "properties": p.manifest.properties,
        "schematic": p.manifest.schematic,
        "sheet_nm": [width, height],
        "revision": p.revision,
    }))
}

pub fn block_show(p: &Project, block: &str) -> Result<Value> {
    Ok(block_json(write::block(p, block)?))
}

pub fn block_list(p: &Project) -> Value {
    let list: Vec<Value> = p
        .conn
        .blocks
        .iter()
        .map(|(id, b)| {
            let mut v = json!({
                "id": id,
                "revision": b.revision,
                "components": b.components.len(),
                "nets": b.nets.len(),
                "instances": b.instances.len(),
                "faults": b.faults().len(),
            });
            match &b.block.item {
                Ok(x) => v["name"] = json!(x.name),
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    json!({"blocks": list})
}

/// `block.delete`: the block's folder, refused while an instance places
/// it or a design is rooted on it.
pub fn block_delete(session: &mut Session, block: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    let files = write::block(p, block)?;
    check_revision(&format!("block {}", files.id), &files.revision, expected)?;
    let bid = files.id.clone();
    let mut using = Vec::new();
    for (oid, o) in &p.conn.blocks {
        for (iid, i) in &o.instances {
            if i.item.as_ref().is_ok_and(|i| i.of == bid) {
                using.push(format!("{oid}/{iid}"));
            }
        }
    }
    for (did, d) in &p.conn.designs {
        if d.item.as_ref().is_ok_and(|d| d.root == bid) {
            using.push(format!("design/{did}"));
        }
    }
    if !using.is_empty() {
        return Err(has_dependents(&format!("block {bid}"), &using));
    }
    let mut w = Writes::default();
    for (part, ids) in [
        (Part::Component, files.components.keys().collect::<Vec<_>>()),
        (Part::Net, files.nets.keys().collect()),
        (Part::Instance, files.instances.keys().collect()),
    ] {
        for id in ids {
            w.delete(part_path(&bid, part, id));
        }
    }
    w.delete(block_path(&bid));
    commit(session, &format!("block {bid}"), w)?;
    Ok(json!({"deleted": bid, "path": format!("{BLOCKS}/{bid}")}))
}

/// `bus_member_duplicate` when bus `name` of block `bid` would list a
/// member twice (plan 18.C).
fn duplicate_refused(bid: &Id, name: &str, nets: &[Node]) -> Result<()> {
    match conn::duplicate_member(nets) {
        None => Ok(()),
        Some(m) => {
            let m = conn::node_text(m);
            Err(Error::new(
                Code::BusMemberDuplicate,
                format!("block {bid}: bus {name} lists {m} twice; a member is in a bus once"),
            )
            .with("block", bid.as_str())
            .with("bus", name)
            .with("member", m))
        }
    }
}

/// The bus bus notation `text` names in block `b`, made (plan 18.C): its
/// members are the block's nets of those names, and nets made with
/// readable IDs (pushed on `made`) for names it lacks. Its ID.
fn expand_bus(
    files: &BlockFiles,
    b: &mut Block,
    made: &mut Vec<(Id, conn::Net)>,
    text: &str,
    id: Option<&str>,
) -> Result<Id> {
    let members = crate::busname::members(text, &BTreeMap::new()).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!(
                "{text} isn't a bus in notation: D[0..7], {{SDA SCL}} or I2C{{SDA SCL}}, a range of at most {} members",
                crate::busname::MAX
            ),
        )
        .with("param", "bus")
    })?;
    let mut nets = Vec::with_capacity(members.len());
    for m in &members {
        let have = files
            .nets
            .iter()
            .find(|(_, n)| n.item.as_ref().is_ok_and(|n| &n.name == m))
            .map(|(id, _)| id.clone())
            .or_else(|| {
                made.iter()
                    .find(|(_, n)| &n.name == m)
                    .map(|(id, _)| id.clone())
            });
        let nid = match have {
            Some(id) => id,
            None => {
                let nid = write::new_named_id(None, Some(m), "net", |s| {
                    files.has(s) || made.iter().any(|(k, _)| k.as_str() == s)
                })?;
                made.push((
                    nid.clone(),
                    conn::Net {
                        name: m.clone(),
                        class: None,
                        voltage: None,
                        current: None,
                        impedance: None,
                        pair: None,
                        tags: Default::default(),
                    },
                ));
                nid
            }
        };
        nets.push(Node::Net(nid));
    }
    let name = crate::busname::base(text);
    let name = if name.is_empty() { text } else { name };
    duplicate_refused(&files.id, name, &nets)?;
    let bus = write::new_named_id(id, Some(name), "bus", |s| {
        b.buses.keys().any(|k| k.as_str() == s)
    })?;
    b.buses.insert(
        bus.clone(),
        Bus {
            name: name.to_owned(),
            nets,
        },
    );
    Ok(bus)
}

/// The harness `text` names in block `b`, by ID or name.
/// Adds harness `name` of type `ty` to block `b` (plan 18.C): its leaves
/// from the type, those in `bind` the block's nets named, the others nets
/// made into `made`. Refuses a binding of no leaf (`harness_member_extra`)
/// and a type that isn't there or doesn't read.
#[allow(clippy::too_many_arguments)]
fn add_harness(
    p: &Project,
    files: &BlockFiles,
    b: &mut Block,
    made: &mut Vec<(Id, conn::Net)>,
    name: &str,
    ty: &str,
    bind: &BTreeMap<String, String>,
    id: Option<&str>,
) -> Result<Id> {
    let bid = &files.id;
    let types = crate::harness::types_of(p);
    let key = crate::harness::type_key(p, bid, ty);
    if !types.contains_key(&key) {
        return Err(Error::new(
            Code::NotFound,
            format!("no harness type {ty}; harness create makes one"),
        )
        .with("harness", ty));
    }
    let leaves = crate::harness::leaves(&types, &key)?;
    for m in bind.keys() {
        if !leaves.contains(m) {
            return Err(Error::new(
                Code::HarnessMemberExtra,
                format!(
                    "{m} isn't a member of {ty}: its members are {}",
                    leaves.join(", ")
                ),
            )
            .with("block", bid)
            .with("harness", name)
            .with("binding", m));
        }
    }
    if b.harnesses.values().any(|h| h.name == name) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("block {bid} has a harness {name} already"),
        )
        .with("param", "name")
        .with("harness", name));
    }
    let hid = write::new_named_id(id, Some(name), "harness", |s| {
        b.harnesses.keys().any(|k| k.as_str() == s)
    })?;
    let mut out = BTreeMap::new();
    for leaf in &leaves {
        let nid = match bind.get(leaf) {
            Some(text) => files.net(text)?.cloned().ok_or_else(|| {
                Error::new(Code::NetNotFound, format!("block {bid} has no net {text}"))
                    .with("net", text)
            })?,
            // A net of the leaf's name already (a harness of that name
            // removed and added again, its nets kept): that net.
            None if files
                .net(&format!("{name}.{leaf}"))
                .ok()
                .flatten()
                .is_some() =>
            {
                files
                    .net(&format!("{name}.{leaf}"))?
                    .cloned()
                    .expect("found above")
            }
            None => {
                let shown = format!("{name}.{leaf}");
                let nid = write::new_named_id(None, Some(&shown), "net", |s| {
                    files.has(s) || made.iter().any(|(k, _)| k.as_str() == s)
                })?;
                made.push((
                    nid.clone(),
                    conn::Net {
                        name: shown,
                        class: None,
                        voltage: None,
                        current: None,
                        impedance: None,
                        pair: None,
                        tags: Default::default(),
                    },
                ));
                nid
            }
        };
        out.insert(leaf.clone(), nid);
    }
    b.harnesses.insert(
        hid.clone(),
        conn::HarnessUse {
            name: name.to_owned(),
            ty: ty.to_owned(),
            bind: out,
        },
    );
    Ok(hid)
}

fn harness_of(b: &Block, bid: &Id, text: &str) -> Result<Id> {
    b.harnesses
        .keys()
        .find(|k| k.as_str() == text)
        .or_else(|| {
            b.harnesses
                .iter()
                .find(|(_, h)| h.name == text)
                .map(|(k, _)| k)
        })
        .cloned()
        .ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("block {bid} has no harness {text}; block edit --add-harness adds one"),
            )
            .with("harness", text)
        })
}
