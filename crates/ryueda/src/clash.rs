//! Semantic clashes in a merge (design 518, phase 7): what the merged
//! project holds that neither side did, though every file merged. Two
//! branches that each took the smallest free designator, named a new net
//! alike, or connected to a net the other removed leave a project neither
//! side had; each such clash is a `merge.status` item with its repairs
//! planned (the changes each would write), and `merge.resolve` applies
//! one. What else the merge broke is `merge_faults`, blamed on a side;
//! what a side broke already is `already_failing`, which doesn't block.
//!
//! Nothing here reads a side unless the merged project holds an error or
//! an ERC finding: a clean merge costs one judgement of the merged project.

use crate::conn::{self, Node};
use crate::design::{Part, part_path};
use crate::erc::Finding;
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::project::Project;
use crate::validate::{Sides, concerns, item, json_of};
use ryu_git::MergeState;
use ryu_git::value::Kind;
use ryu_session::fresh::Files;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A project judged as `check` judges it: its error faults (but its
/// layouts', which `merge status` lists by block), and each design's ERC
/// findings, severities and waivers applied, waived ones left out, with
/// the netlist they were found in.
pub(crate) struct Judged {
    pub faults: Vec<Fault>,
    pub erc: Vec<Finding>,
    pub nets: BTreeMap<Id, crate::netlist::Netlist>,
}

/// Whether `f` is a layout's: those are the layout items' business.
fn layout_fault(f: &Fault) -> bool {
    f.error.code == Code::MergeConflict || detail(f, "path").ends_with("/layout.json")
}

pub(crate) fn judge(p: &Project) -> Judged {
    let faults = p
        .faults()
        .into_iter()
        .filter(|f| f.is_error() && !layout_fault(f))
        .collect();
    let mut erc = Vec::new();
    let mut nets = BTreeMap::new();
    for d in p.conn.designs.keys() {
        // A design a file fault keeps from flattening (a pin on a net the
        // merge lost, two nets of one name) still shows its designators:
        // flattened regardless, only those findings are kept, so every
        // clash is listed at once.
        let (n, whole) = match crate::netlist::flatten(p, d) {
            Ok(n) => (n, true),
            Err(_) => match crate::netlist::flatten_ungated(p, d) {
                Ok(n) => (n, false),
                Err(_) => continue,
            },
        };
        let found = crate::erc::config(p).apply(crate::erc::check_netlist(p, &n));
        erc.extend(
            found
                .into_iter()
                .filter(|f| f.waived.is_none() && (whole || f.code == Code::RefdesDuplicate)),
        );
        nets.insert(d.clone(), n);
    }
    Judged { faults, erc, nets }
}

/// A fault's detail as text (`path`, `pointer`), empty when it has none.
pub(crate) fn detail(f: &Fault, k: &str) -> String {
    f.error
        .details
        .get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// What makes a fault the same on every side: its code, file and place,
/// as `write::added_errors` compares them.
pub(crate) fn key(f: &Fault) -> String {
    format!(
        "{}\u{0}{}\u{0}{}",
        json!(f.error.code),
        detail(f, "path"),
        detail(f, "pointer")
    )
}

/// Whether `side` holds finding `f`: one of its code in its design that
/// shares a reference with it. A finding's ID hashes its references, so
/// one that grows in a merge (a net's pins) gets a new ID but is still
/// the side's.
pub(crate) fn erc_on(side: &[Finding], f: &Finding) -> bool {
    side.iter().any(|s| {
        s.code == f.code && s.design == f.design && s.refs.iter().any(|r| f.refs.contains(r))
    })
}

/// A side of the merge as a project, read from Git's objects with its
/// aliases as that commit has them.
fn side(root: &Path, commit: &str) -> Result<Project> {
    let r = crate::git::revision(root, commit)?;
    Project::load_from(root, &r.files, &r.aliases, &crate::pin::Pins::default())
}

/// The merge's sides, loaded.
pub(crate) struct Three<'a> {
    pub ours: &'a Project,
    pub theirs: &'a Project,
    pub base: Option<&'a Project>,
}

/// What `merge.status` adds for the merged project.
#[derive(Default)]
pub(crate) struct Found {
    /// Clashes: they block the commit and hold the layout merge back.
    pub clashes: Vec<Value>,
    /// `merge_faults`: they block the commit, not the layout merge.
    pub faults: Vec<Value>,
    /// Errors the merged project shares with a side: listed, not blocking.
    pub already: Vec<Value>,
    /// ERC warnings new in the merge: listed, not blocking.
    pub warnings: Vec<Value>,
}

/// A component of `p` by block and ID, if it reads.
pub(crate) fn component<'a>(p: &'a Project, b: &Id, c: &Id) -> Option<&'a conn::Component> {
    p.conn.blocks.get(b)?.components.get(c)?.item.as_ref().ok()
}

/// The sides that brought component `(b, c)`'s designator into the
/// merge: each whose designator for it differs from the base's (or the
/// base has none) and is the merge's.
fn brought(three: &Three, p: &Project, b: &Id, c: &Id) -> Vec<&'static str> {
    let refdes = |q: &Project| component(q, b, c).and_then(|x| x.refdes.clone());
    let now = refdes(p);
    let was = three.base.and_then(refdes);
    let mut out = Vec::new();
    for (name, q) in [("ours", three.ours), ("theirs", three.theirs)] {
        let it = refdes(q);
        if it.is_some() && it != was && it == now {
            out.push(name);
        }
    }
    out
}

/// Which side caused an item, from whether each brought part of it.
pub(crate) fn cause(ours: bool, theirs: bool) -> &'static str {
    match (ours, theirs) {
        (true, false) => "ours",
        (false, true) => "theirs",
        _ => "both",
    }
}

/// What `annotate --reset unannotated` gives a clash's unlocked
/// components once they are placeholders (`<prefix>?`): their new
/// designators; `None` when annotate can't (two components locked alike
/// anywhere in the project, a component with no prefix).
fn annotated(
    root: &Path,
    full: &Files,
    p: &Project,
    design: &Id,
    comps: &BTreeSet<(Id, Id)>,
) -> Result<Option<Vec<Value>>> {
    let mut files = full.clone();
    let mut mine = BTreeSet::new();
    for (b, c) in comps {
        let Some(x) = component(p, b, c).filter(|x| !x.refdes_locked) else {
            continue;
        };
        let Some(prefix) = crate::annotate::prefix_of(p, x) else {
            return Ok(None);
        };
        edit(
            &mut files,
            &part_path(b, Part::Component, c),
            "/refdes",
            Some(json!(format!("{prefix}?"))),
        )?;
        mine.insert(format!("{b}/{c}"));
    }
    let q = crate::validate::project_over(root, &files)?;
    let Ok(plan) = crate::annotate::plan(
        &q,
        Some(design.as_str()),
        crate::annotate::Order::Down,
        crate::annotate::Reset::Unannotated,
    ) else {
        return Ok(None);
    };
    Ok(Some(
        plan.changes
            .iter()
            .filter(|c| mine.contains(&c.component))
            .map(|c| json!({"component": c.component, "refdes": c.to}))
            .collect(),
    ))
}

/// Sets `pointer` of the JSON file `path` in `files` to `x` (`None`
/// removes it), the file canonical at the lowest format that holds it
/// (`merge::settle`'s rule).
pub(crate) fn edit(files: &mut Files, path: &str, pointer: &str, x: Option<Value>) -> Result<()> {
    let v = files.get(path).and_then(|b| json_of(b)).ok_or_else(|| {
        Error::new(Code::ConflictNotFound, format!("{path} isn't readable now")).with("path", path)
    })?;
    let out = crate::merge::settle(&v, pointer, Kind::Value, x);
    files.insert(
        path.to_owned(),
        crate::canonical::to_string(&out).into_bytes().into(),
    );
    Ok(())
}

/// The `refdes_clash` (or `annotate_conflict`) items: each designator
/// `refdes_duplicate` finds in the merge and on neither side.
fn refdes(
    root: &Path,
    full: &Files,
    p: &Project,
    merged: &Judged,
    new_erc: &[&Finding],
    three: &Three,
) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    // Every designator taken: the components' and the occurrences'.
    let mut taken: BTreeSet<String> = p
        .conn
        .blocks
        .values()
        .flat_map(|b| b.components.values())
        .filter_map(|c| c.item.as_ref().ok()?.refdes.clone())
        .collect();
    for n in merged.nets.values() {
        taken.extend(n.occurrences.iter().filter_map(|o| o.refdes.clone()));
    }
    // Each prefix and rest counts from 1, past what is taken, as annotate.
    let mut next: BTreeMap<(String, String), u64> = BTreeMap::new();
    for f in new_erc.iter().filter(|f| f.code == Code::RefdesDuplicate) {
        let r = f.details["refdes"].as_str().unwrap_or_default().to_owned();
        let Some(n) = merged.nets.get(&f.design) else {
            continue;
        };
        // The clashing components, each once (one placed twice is one).
        let comps: BTreeSet<(Id, Id)> = n
            .occurrences
            .iter()
            .filter(|o| f.refs.contains(&o.reference))
            .map(|o| (o.block.clone(), o.component.clone()))
            .collect();
        let refs: Vec<String> = comps.iter().map(|(b, c)| format!("{b}/{c}")).collect();
        let files: Vec<String> = comps
            .iter()
            .map(|(b, c)| part_path(b, Part::Component, c))
            .collect();
        let (mut by_ours, mut by_theirs) = (false, false);
        let (mut locked, mut theirs, mut listed) = (Vec::new(), Vec::new(), Vec::new());
        for (b, c) in &comps {
            let x = component(p, b, c);
            let lock = x.is_some_and(|x| x.refdes_locked);
            let sides = brought(three, p, b, c);
            by_ours |= sides.contains(&"ours");
            by_theirs |= sides.contains(&"theirs");
            if lock {
                locked.push(format!("{b}/{c}"));
            } else if sides.contains(&"theirs") {
                theirs.push((b.clone(), c.clone()));
            }
            listed.push(
                json!({"component": format!("{b}/{c}"), "locked": lock, "brought_by": sides}),
            );
        }
        let id = format!("refdes:{}/{r}", f.design);
        let what = json!({"design": f.design, "refs": refs});
        if locked.len() > 1 {
            let mut x = item(
                id,
                "annotate_conflict",
                files,
                what,
                cause(by_ours, by_theirs),
                format!(
                    "{} are all locked as {r}: unlock all but one (`ryueda component edit <component> --unlock`), then run merge status again",
                    locked.join(", ")
                ),
            );
            x["refdes"] = json!(r);
            x["components"] = json!(listed);
            out.push(x);
            continue;
        }
        let mut repairs = Vec::new();
        let mut changes = Vec::new();
        for (b, c) in &theirs {
            let Some(cur) = component(p, b, c).and_then(|x| x.refdes.clone()) else {
                continue;
            };
            let Some((prefix, _, rest)) = conn::numbered(&cur) else {
                continue;
            };
            let n = next
                .entry((prefix.to_owned(), rest.to_owned()))
                .or_insert(1);
            let Some(to) = crate::annotate::next_free(prefix, rest, n, &taken) else {
                continue;
            };
            taken.insert(to.clone());
            changes.push(json!({"component": format!("{b}/{c}"), "refdes": to}));
        }
        if !changes.is_empty() {
            repairs.push(json!({"id": "renumber", "changes": changes, "summary":
                "give the components whose designator came from theirs the next free designators; ours' stand"}));
        }
        if let Some(changes) = annotated(root, full, p, &f.design, &comps)? {
            repairs.push(json!({"id": "annotate", "changes": changes, "summary":
                "make the clashing components placeholders and annotate them in canvas order"}));
        }
        let mut x = item(
            id,
            "refdes_clash",
            files,
            what,
            cause(by_ours, by_theirs),
            format!(
                "{} occurrences share {r} in the merge, and neither side had them share it",
                f.refs.len()
            ),
        );
        x["refdes"] = json!(r);
        x["components"] = json!(listed);
        x["repairs"] = json!(repairs);
        out.push(x);
    }
    Ok(out)
}

/// One object a name clash names.
struct Named {
    /// Its file, and the pointer of its name in it.
    path: String,
    pointer: String,
    /// `net`, `port` or `rail`.
    what: &'static str,
    block: Option<Id>,
    id: Id,
}

impl Named {
    /// Its reference path: `<block>/<net>`, `<block>/port:<port>`,
    /// `rail:<rail>`.
    fn reference(&self) -> String {
        match (self.what, &self.block) {
            ("net", Some(b)) => format!("{b}/{}", self.id),
            ("port", Some(b)) => format!("{b}/port:{}", self.id),
            _ => format!("rail:{}", self.id),
        }
    }

    /// Its name in `q`, if `q` has it.
    fn name_in(&self, q: &Project) -> Option<String> {
        match (self.what, &self.block) {
            ("net", Some(b)) => q
                .conn
                .blocks
                .get(b)?
                .nets
                .get(&self.id)?
                .item
                .as_ref()
                .ok()
                .map(|n| n.name.clone()),
            ("port", Some(b)) => q
                .conn
                .blocks
                .get(b)?
                .block
                .item
                .as_ref()
                .ok()?
                .ports
                .get(&self.id)
                .map(|p| p.name.clone()),
            _ => q
                .conn
                .rails
                .get(&self.id)?
                .item
                .as_ref()
                .ok()
                .map(|r| r.name.clone()),
        }
    }
}

/// What a `net_name_duplicate` fault names, from its file and pointer.
fn named(f: &Fault) -> Option<Named> {
    let path = detail(f, "path");
    let pointer = detail(f, "pointer");
    let seg: Vec<&str> = path.trim_end_matches(".json").split('/').collect();
    let (what, block, id) = match seg.as_slice() {
        ["blocks", b, "nets", n] => ("net", Some(*b), (*n).to_owned()),
        ["blocks", b, "block"] => {
            let p = pointer.strip_prefix("/ports/")?.strip_suffix("/name")?;
            ("port", Some(*b), ryu_git::value::unescape(p))
        }
        ["rails", r] => ("rail", None, (*r).to_owned()),
        _ => return None,
    };
    Some(Named {
        what,
        block: block.and_then(|b| Id::parse(b, "block").ok()),
        id: Id::parse(&id, "object").ok()?,
        path,
        pointer,
    })
}

/// Every name a scope holds in `p`: a block's nets and ports and the
/// rails (the block `None`: the rails).
fn names_in(p: &Project, block: Option<&Id>) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = p
        .conn
        .rails
        .values()
        .filter_map(|r| Some(r.item.as_ref().ok()?.name.clone()))
        .collect();
    if let Some(b) = block.and_then(|b| p.conn.blocks.get(b)) {
        out.extend(
            b.nets
                .values()
                .filter_map(|n| Some(n.item.as_ref().ok()?.name.clone())),
        );
        if let Ok(x) = &b.block.item {
            out.extend(x.ports.values().map(|p| p.name.clone()));
        }
    }
    out
}

/// The `name_clash` items: names `net_name_duplicate` finds in the merge
/// and on neither side, by scope.
fn names(p: &Project, new: &[&Fault], three: &Three, covered: &mut BTreeSet<String>) -> Vec<Value> {
    let mut groups: BTreeMap<(String, String), Vec<Named>> = BTreeMap::new();
    for f in new
        .iter()
        .filter(|f| f.error.code == Code::NetNameDuplicate)
    {
        let Some(n) = named(f) else { continue };
        let Some(name) = n.name_in(p) else { continue };
        covered.insert(key(f));
        let scope = n.block.as_ref().map(Id::to_string).unwrap_or_default();
        groups.entry((scope, name)).or_default().push(n);
    }
    let mut out = Vec::new();
    for ((scope, name), mut objs) in groups {
        objs.sort_by_key(Named::reference);
        let block = objs[0].block.clone();
        let came = |n: &Named, q: &Project| {
            let it = n.name_in(q);
            it.is_some()
                && it != three.base.and_then(|b| n.name_in(b))
                && it.as_deref() == Some(name.as_str())
        };
        let (mut by_ours, mut by_theirs) = (false, false);
        let mut theirs: Vec<&Named> = Vec::new();
        let mut ours: Vec<&Named> = Vec::new();
        for n in &objs {
            let t = came(n, three.theirs);
            by_ours |= came(n, three.ours);
            by_theirs |= t;
            if t { theirs.push(n) } else { ours.push(n) }
        }
        if theirs.is_empty() {
            // Neither side's alone: every object but the first.
            theirs = objs.iter().skip(1).collect();
            ours = objs.iter().take(1).collect();
        }
        let mut repairs = Vec::new();
        // join: theirs' one net into ours' one net, or into the rail of
        // that name, when net join can.
        if let [t] = theirs.as_slice()
            && t.what == "net"
            && block.is_some()
        {
            let into = match ours.as_slice() {
                // `into` as `net join` reads it: a net of the block by ID.
                [o] if o.what == "net" => Some(o.id.to_string()),
                [o] if o.what == "rail" => Some(format!("rail:{name}")),
                [] if names_in(p, None).contains(&name) => Some(format!("rail:{name}")),
                _ => None,
            };
            if let Some(into) = into {
                let net = t.reference();
                if crate::partcmd::join_writes(p, &net, &into).is_ok() {
                    repairs.push(json!({"id": "join", "net": net, "into": into, "summary": format!(
                        "theirs' net {net} joins ours' (both meant the same signal): its pins and bus memberships move, as net join moves them"
                    )}));
                }
            }
        }
        // rename: each of theirs' takes the next free `<name>_<k>`.
        let mut taken = names_in(p, block.as_ref());
        let mut renames = Vec::new();
        for t in &theirs {
            let to = (2u64..)
                .map(|k| format!("{name}_{k}"))
                .find(|s| !taken.contains(s))
                .expect("some k is free");
            taken.insert(to.clone());
            renames.push(json!({"path": t.path, "pointer": t.pointer, "to": to}));
        }
        repairs.push(json!({"id": "rename", "renames": renames, "summary": "theirs' take the next free name"}));
        let refs: Vec<String> = objs
            .iter()
            .filter(|n| n.what != "rail")
            .map(Named::reference)
            .collect();
        let mut what = json!({ "refs": refs });
        if !scope.is_empty() {
            what["block"] = json!(scope);
        }
        let id = format!("name:{scope}/{name}");
        let mut x = item(
            id,
            "name_clash",
            objs.iter().map(|n| n.path.clone()).collect(),
            what,
            cause(by_ours, by_theirs),
            format!(
                "{} take the name {name} in the merge, which neither side had them share",
                objs.iter()
                    .map(Named::reference)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        x["name"] = json!(name);
        x["repairs"] = json!(repairs);
        out.push(x);
    }
    out
}

/// `w`'s files put in `files` (deleted where `w` deletes them).
fn apply(files: &mut Files, w: crate::write::Writes) {
    for (path, text) in w.0 {
        match text {
            Some(t) => {
                files.insert(path, t.into_bytes().into());
            }
            None => {
                files.remove(&path);
            }
        }
    }
}

/// The node a user (`<block>/<object>/<pin>`, as `write::users` names
/// them) has in `q`: a component's pin or an instance's port.
fn node_at(q: &Project, user: &str) -> Option<Node> {
    let mut it = user.splitn(3, '/');
    let (b, x, pin) = (it.next()?, it.next()?, it.next()?);
    let b = q.conn.blocks.get(&Id::parse(b, "block").ok()?)?;
    let x = Id::parse(x, "object").ok()?;
    if let Some(c) = b.components.get(&x) {
        return c.item.as_ref().ok()?.pins.get(pin).cloned();
    }
    let port = Id::parse(pin, "port").ok()?;
    b.instances
        .get(&x)?
        .item
        .as_ref()
        .ok()?
        .ports
        .get(&port)
        .cloned()
}

/// Whether node `n` of block `b` is there in `p`.
fn has_node(p: &Project, b: &Id, n: &Node) -> bool {
    let Some(block) = p.conn.blocks.get(b) else {
        return false;
    };
    match n {
        Node::Net(id) => block.nets.contains_key(id),
        Node::Rail(id) => p.conn.rails.contains_key(id),
        Node::Port(id) => block
            .block
            .item
            .as_ref()
            .is_ok_and(|x| x.ports.contains_key(id)),
        Node::Bus(id) => block
            .block
            .item
            .as_ref()
            .is_ok_and(|x| x.buses.contains_key(id)),
        Node::Harness(id) => block
            .block
            .item
            .as_ref()
            .is_ok_and(|x| x.harnesses.contains_key(id)),
        Node::Nc => true,
    }
}

/// The `delete_edit` items: a pin, port, bus or pair naming a net the
/// base had and one side removed (`net_not_found` in the merge, on
/// neither side), and a component or library component naming a local
/// library object the base had and the merge lacks (`not_found`).
fn deleted(
    p: &Project,
    new: &[&Fault],
    three: &Three,
    full: &Files,
    sides: &Sides,
    covered: &mut BTreeSet<String>,
) -> Vec<Value> {
    let mut out = Vec::new();
    for f in new {
        let path = detail(f, "path");
        let pointer = detail(f, "pointer");
        let x = match f.error.code {
            Code::NetNotFound => net_gone(p, three, full, &path, &pointer),
            Code::NotFound => library_gone(full, sides, &path, &pointer),
            Code::BoardNetNotFound => board_net_gone(three, full, &path),
            _ => None,
        };
        if let Some(mut x) = x {
            covered.insert(key(f));
            x["pointer"] = json!(pointer);
            out.push(x);
        }
    }
    out
}

fn net_gone(p: &Project, three: &Three, full: &Files, path: &str, pointer: &str) -> Option<Value> {
    let b = Id::parse(path.strip_prefix("blocks/")?.split('/').next()?, "block").ok()?;
    let v = json_of(full.get(path)?)?;
    let n = Id::parse(
        v.pointer(pointer)?.as_str().filter(|s| *s != conn::NC)?,
        "net",
    )
    .ok()?;
    let base = three.base?;
    let had = |q: &Project| {
        q.conn
            .blocks
            .get(&b)
            .is_some_and(|x| x.nets.contains_key(&n))
    };
    if !had(base) {
        return None;
    }
    let (removed_by, remover, edited_by) = if !had(three.ours) {
        ("ours", three.ours, "theirs")
    } else if !had(three.theirs) {
        ("theirs", three.theirs, "ours")
    } else {
        return None;
    };
    // Where the remover put the base's pins and ports on the net.
    let now: BTreeSet<Node> = crate::write::users(base, &Node::Net(n.clone()), Some(&b))
        .iter()
        .filter_map(|u| node_at(remover, u))
        .collect();
    let net_only = pointer.starts_with("/buses/") || pointer == "/pair/with";
    let follow = match now.into_iter().collect::<Vec<_>>().as_slice() {
        [m] if *m != Node::Net(n.clone())
            && has_node(p, &b, m)
            && (!net_only || matches!(m, Node::Net(_))) =>
        {
            Some(m.clone())
        }
        _ => None,
    };
    let mut repairs = Vec::new();
    if let Some(m) = follow {
        repairs.push(json!({"id": "follow", "node": m, "summary": format!(
            "connect it where {removed_by} moved net {b}/{n}'s pins: {}", crate::write::node_text(&b, &m)
        )}));
    }
    repairs.push(
        json!({"id": "restore", "files": [part_path(&b, Part::Net, &n)],
        "summary": format!("bring net {b}/{n} back from the base")}),
    );
    repairs.push(json!({"id": "disconnect", "summary": "leave it unconnected"}));
    let mut x = item(
        format!("{path}#{pointer}"),
        "delete_edit",
        vec![path.to_owned()],
        concerns(path, pointer),
        "both",
        format!(
            "{edited_by} connected {path} at {pointer} to net {b}/{n}, which {removed_by} removed"
        ),
    );
    x["net"] = json!(format!("{b}/{n}"));
    x["removed_by"] = json!(removed_by);
    x["edited_by"] = json!(edited_by);
    x["repairs"] = json!(repairs);
    Some(x)
}

/// A board object naming a net the base's design had and one side's
/// design lost (`board_net_not_found` new in the merge, plan 14.C):
/// `delete_edit` with `restore` (the base's net or rail file) and
/// `remove` (the object's file).
fn board_net_gone(three: &Three, full: &Files, path: &str) -> Option<Value> {
    let mut seg = path.strip_prefix("boards/")?.split('/');
    let (b, folder, file) = (seg.next()?, seg.next()?, seg.next()?);
    let board = Id::parse(b, "board").ok()?;
    let obj = file.strip_suffix(".json")?;
    let word = crate::board::diff::KINDS
        .iter()
        .find(|(_, f, _)| *f == folder)
        .map(|(_, _, w)| *w)?;
    let net = json_of(full.get(path)?)?["net"].as_str()?.to_owned();
    let base = three.base?;
    let design = base
        .boards
        .get(&board)?
        .board
        .item
        .as_ref()
        .ok()?
        .design
        .clone();
    let flat = |q: &Project| {
        crate::netlist::flatten(q, &design).ok().and_then(|n| {
            n.nets
                .into_iter()
                .find(|x| crate::board::occ::local(&design, &x.id) == net)
        })
    };
    let was = flat(base)?;
    let (removed_by, edited_by) = if flat(three.ours).is_none() {
        ("ours", "theirs")
    } else if flat(three.theirs).is_none() {
        ("theirs", "ours")
    } else {
        return None;
    };
    let source = match (&was.net, &was.rail) {
        (Some((blk, n)), _) => Some(part_path(blk, Part::Net, n)),
        (_, Some(r)) => Some(crate::topcmd::rail_path(r)),
        _ => None,
    };
    let mut repairs = Vec::new();
    if let Some(s) = source {
        repairs.push(json!({"id": "restore", "files": [s],
            "summary": format!("bring net {net} back from the base")}));
    }
    repairs.push(json!({"id": "remove", "files": [path],
        "summary": format!("remove {word} {obj}, which names it")}));
    let mut x = item(
        format!("{path}#/net"),
        "delete_edit",
        vec![path.to_owned()],
        json!({"board": b, "refs": [format!("{b}:{word}/{obj}")]}),
        "both",
        format!("{edited_by} put {word} {obj} on net {net}, which {removed_by} removed"),
    );
    x["net"] = json!(net);
    x["removed_by"] = json!(removed_by);
    x["edited_by"] = json!(edited_by);
    x["repairs"] = json!(repairs);
    Some(x)
}

/// The local library object a reference at `pointer` of `path` names:
/// `library/<folder>/<id>.json`; `None` for another library's.
fn library_target(full: &Files, path: &str, pointer: &str) -> Option<String> {
    let folder = match pointer {
        "/of" => "components",
        "/symbol" => "symbols",
        "/footprint" => "footprints",
        p if p.starts_with("/footprints/") && p.ends_with("/footprint") => "footprints",
        _ => return None,
    };
    let v = json_of(full.get(path)?)?;
    let r = v.pointer(pointer)?;
    if r.get("library").is_some_and(|l| !l.is_null()) {
        return None;
    }
    Some(format!("library/{folder}/{}.json", r.get("id")?.as_str()?))
}

fn library_gone(full: &Files, sides: &Sides, path: &str, pointer: &str) -> Option<Value> {
    let target = library_target(full, path, pointer)?;
    if !sides.base.contains_key(&target) || full.contains_key(&target) {
        return None;
    }
    let removed_by = if !sides.ours.contains_key(&target) {
        "ours"
    } else {
        "theirs"
    };
    let edited_by = if removed_by == "ours" {
        "theirs"
    } else {
        "ours"
    };
    let mut x = item(
        format!("{path}#{pointer}"),
        "delete_edit",
        vec![path.to_owned(), target.clone()],
        concerns(path, pointer),
        "both",
        format!("{edited_by} named {target} in {path}, which {removed_by} deleted"),
    );
    x["removed_by"] = json!(removed_by);
    x["edited_by"] = json!(edited_by);
    x["repairs"] = json!([{"id": "restore", "files": [target],
        "summary": "bring it back from the base"}]);
    Some(x)
}

/// Puts `node` (`None`: nothing) where `delete_edit` item `x` names the
/// removed net: a pin or a port takes it or is left unconnected, a bus's
/// member is replaced or dropped, a pair's other half replaced or the
/// pair dropped.
fn place(files: &mut Files, x: &Value, node: Option<Value>) -> Result<()> {
    let path = x["files"][0].as_str().unwrap_or_default().to_owned();
    let pointer = x["pointer"].as_str().unwrap_or_default().to_owned();
    if pointer.starts_with("/buses/") {
        let (list, i) = pointer.rsplit_once('/').unwrap_or_default();
        let i: usize = i.parse().unwrap_or(usize::MAX);
        let v = files
            .get(&path)
            .and_then(|b| json_of(b))
            .unwrap_or(Value::Null);
        let mut nets = v
            .pointer(list)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if i < nets.len() {
            match node {
                Some(n) if !nets.contains(&n) => nets[i] = n,
                _ => {
                    nets.remove(i);
                }
            }
        }
        edit(files, &path, list, Some(Value::Array(nets)))
    } else if pointer == "/pair/with" && node.is_none() {
        edit(files, &path, "/pair", None)
    } else {
        edit(files, &path, &pointer, node)
    }
}

/// A library object's folder and ID from its path
/// (`library/symbols/ldo.json`: `symbols`, `ldo`); `None` for any other.
pub(crate) fn library_object(path: &str) -> Option<(&str, &str)> {
    let (folder, file) = path.strip_prefix("library/")?.split_once('/')?;
    let id = file.strip_suffix(".json").filter(|f| !f.contains('/'))?;
    matches!(folder, "symbols" | "footprints" | "components").then_some((folder, id))
}

/// A whole-file ID collision `keep_both` can settle (#860): a block's
/// component or net, a rail, or (as its component's partner) a
/// placement, by its occurrence path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Collided {
    Component { block: String, id: String },
    Net { block: String, id: String },
    Rail { id: String },
    Placement { board: String, occurrence: String },
}

/// What file `path` holds, if `keep_both` can settle a collision of it.
pub(crate) fn collided(path: &str) -> Option<Collided> {
    let stem = |rest: &str| {
        rest.strip_suffix(".json")
            .filter(|s| !s.contains('/'))
            .map(str::to_owned)
    };
    if let Some(rest) = path.strip_prefix("rails/") {
        return Some(Collided::Rail { id: stem(rest)? });
    }
    if let Some(rest) = path.strip_prefix("blocks/") {
        let (block, rest) = rest.split_once('/')?;
        let block = block.to_owned();
        if let Some(r) = rest.strip_prefix("components/") {
            return Some(Collided::Component {
                block,
                id: stem(r)?,
            });
        }
        return Some(Collided::Net {
            block,
            id: stem(rest.strip_prefix("nets/")?)?,
        });
    }
    let (board, rest) = path.strip_prefix("boards/")?.split_once('/')?;
    let occurrence = crate::board::file::occurrence_of(&stem(rest.strip_prefix("placements/")?)?)?;
    Some(Collided::Placement {
        board: board.to_owned(),
        occurrence,
    })
}

/// The blocks occurrence (or net) path `path`'s last segment is in: from
/// each design's root, down the instances its other segments name
/// (`ch_a/u1`: the block instance `ch_a` places). A path whose instances
/// don't resolve from a root leads nowhere.
pub(crate) fn occurrence_blocks(files: &Files, path: &str) -> BTreeSet<String> {
    let segs: Vec<&str> = path.split('/').collect();
    let inst = &segs[..segs.len().saturating_sub(1)];
    let mut out = BTreeSet::new();
    for (p, b) in files {
        if !(p.starts_with("designs/") && p.ends_with(".json")) {
            continue;
        }
        let Some(mut at) = json_of(b).and_then(|v| v["root"].as_str().map(str::to_owned)) else {
            continue;
        };
        let reached = inst.iter().all(|s| {
            match files
                .get(&format!("blocks/{at}/instances/{s}.json"))
                .and_then(|b| json_of(b))
                .and_then(|v| v["of"].as_str().map(str::to_owned))
            {
                Some(of) => {
                    at = of;
                    true
                }
                None => false,
            }
        });
        if reached {
            out.insert(at);
        }
    }
    out
}

/// Points `v`'s local references to library object `old` of `folder` at
/// `to`: a component's `of` (a library component) and `footprint`, a
/// library component's `symbol` and each footprint's `footprint`.
/// Whether it changed anything.
pub(crate) fn rename_refs(v: &mut Value, folder: &str, old: &str, to: &str) -> bool {
    fn swap(r: &mut Value, old: &str, to: &str) -> bool {
        let local = r.get("library").is_none_or(Value::is_null);
        if local && r.get("id").and_then(Value::as_str) == Some(old) {
            r["id"] = json!(to);
            return true;
        }
        false
    }
    let kind = v["kind"].as_str().unwrap_or_default().to_owned();
    match (kind.as_str(), folder) {
        (conn::COMPONENT_KIND, "components") => swap(&mut v["of"], old, to),
        (conn::COMPONENT_KIND, "footprints") if v.get("footprint").is_some() => {
            swap(&mut v["footprint"], old, to)
        }
        (crate::libcomp::KIND, "symbols") => swap(&mut v["symbol"], old, to),
        (crate::libcomp::KIND, "footprints") => {
            let mut hit = false;
            for u in v["footprints"].as_array_mut().into_iter().flatten() {
                hit |= swap(&mut u["footprint"], old, to);
            }
            hit
        }
        _ => false,
    }
}

/// An ID `keep_both` gave theirs' object (#860), and the old one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Renamed {
    Component {
        block: String,
        old: String,
        to: String,
    },
    Net {
        block: String,
        old: String,
        to: String,
    },
    Rail {
        old: String,
        to: String,
    },
}

/// Whether file `path` is theirs' alone: theirs changed it from the base,
/// ours didn't, and `files` holds theirs' bytes (as 4.D's renumber
/// decides what the merge took from theirs).
pub(crate) fn theirs_alone(sides: &Sides, files: &Files, path: &str) -> bool {
    let t = sides.theirs.get(path);
    t.is_some()
        && t != sides.base.get(path)
        && sides.ours.get(path) == sides.base.get(path)
        && files.get(path) == t
}

/// Renames the keys of `map` that `rename` maps, in place.
fn rename_map(
    map: &mut serde_json::Map<String, Value>,
    rename: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let moved: Vec<(String, String)> = map
        .keys()
        .filter_map(|key| rename(key).map(|to| (key.clone(), to)))
        .collect();
    for (from, to) in &moved {
        if let Some(x) = map.remove(from) {
            map.insert(to.clone(), x);
        }
    }
    !moved.is_empty()
}

/// [`rename_map`] on the object `v[k]`, if it is one.
fn rename_keys(v: &mut Value, k: &str, rename: &dyn Fn(&str) -> Option<String>) -> bool {
    v.get_mut(k)
        .and_then(Value::as_object_mut)
        .is_some_and(|m| rename_map(m, rename))
}

/// `x` set to `to` when it is the string `old`.
fn swap_str(x: &mut Value, old: &str, to: &str) -> bool {
    if x.as_str() == Some(old) {
        *x = json!(to);
        true
    } else {
        false
    }
}

/// `x`'s `rail` set to `to` when it names rail `old`.
fn swap_rail(x: &mut Value, old: &str, to: &str) -> bool {
    if x.get("rail").and_then(Value::as_str) == Some(old) {
        x["rail"] = json!(to);
        true
    } else {
        false
    }
}

/// Each value of the object `v[k]`.
fn values_of<'a>(v: &'a mut Value, k: &str) -> impl Iterator<Item = &'a mut Value> {
    v.get_mut(k)
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(|m| m.values_mut())
}

/// A review's finding references `old` and `old/<…>` as `to`.
fn follow_review(v: &mut Value, old: &str, to: &str) -> bool {
    let mut hit = false;
    for f in values_of(v, "findings") {
        for r in f
            .get_mut("refs")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(s) = r.as_str() else { continue };
            let moved = if s == old {
                Some(to.to_owned())
            } else {
                s.strip_prefix(&format!("{old}/"))
                    .map(|rest| format!("{to}/{rest}"))
            };
            if let Some(m) = moved {
                *r = json!(m);
                hit = true;
            }
        }
    }
    hit
}

/// `head/to`, or `to` when `head` is empty.
fn under(head: &str, to: &str) -> String {
    if head.is_empty() {
        to.to_owned()
    } else {
        format!("{head}/{to}")
    }
}

/// Points the references in `v` (the JSON of file `path`) that name
/// `what`'s old ID at its new one (#860). A component: its keys in its
/// block's layout (`placed`, `text`, `before`; a unit's `:<n>` kept), its
/// occurrence paths in instances' `overrides`, review references. A net:
/// its block's components' pins and instances' ports, its block's buses,
/// nets' `pair.with`, its layout keys (`labels`, `routes`), boards'
/// tracks', vias' and pours' `net` (`<n>`, or an instance path leading
/// to its block), review references. A rail: pins and ports in every
/// block, boards' `rail:<id>`. Board waivers and rule scopes name
/// designators and net names, which don't change. `files` are the merged
/// files, for the blocks occurrence paths lead to. Whether it changed
/// anything.
pub(crate) fn follow(v: &mut Value, path: &str, what: &Renamed, files: &Files) -> bool {
    let seg: Vec<&str> = path.trim_end_matches(".json").split('/').collect();
    let mut hit = false;
    match what {
        Renamed::Component { block, old, to } => {
            let part = |key: &str| -> Option<String> {
                let rest = key.strip_prefix(old.as_str())?;
                let unit = rest
                    .strip_prefix(':')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
                (rest.is_empty() || unit).then(|| format!("{to}{rest}"))
            };
            match seg.as_slice() {
                ["blocks", b, "layout"] if b == block => {
                    hit |= rename_keys(v, "placed", &part);
                    hit |= rename_keys(v, "text", &part);
                    for m in values_of(v, "before") {
                        if let Some(m) = m.as_object_mut() {
                            hit |= rename_map(m, &part);
                        }
                    }
                }
                ["blocks", _, "instances", _] => {
                    let of = v["of"].as_str().unwrap_or_default().to_owned();
                    let below = |key: &str| -> Option<String> {
                        let (head, last) = key.rsplit_once('/').unwrap_or(("", key));
                        if last != old {
                            return None;
                        }
                        // The override's path from the instance's block.
                        let mut at = of.clone();
                        for s in head.split('/').filter(|s| !s.is_empty()) {
                            at = files
                                .get(&format!("blocks/{at}/instances/{s}.json"))
                                .and_then(|b| json_of(b))
                                .and_then(|v| v["of"].as_str().map(str::to_owned))?;
                        }
                        (at == *block).then(|| under(head, to))
                    };
                    hit |= rename_keys(v, "overrides", &below);
                }
                ["review", _] => {
                    hit |= follow_review(v, &format!("{block}/{old}"), &format!("{block}/{to}"))
                }
                _ => {}
            }
        }
        Renamed::Net { block, old, to } => match seg.as_slice() {
            ["blocks", b, "components", _] if b == block => {
                for p in values_of(v, "pins") {
                    hit |= swap_str(p, old, to);
                }
            }
            ["blocks", b, "instances", _] if b == block => {
                for p in values_of(v, "ports") {
                    hit |= swap_str(p, old, to);
                }
            }
            ["blocks", b, "block"] if b == block => {
                for bus in values_of(v, "buses") {
                    for n in bus
                        .get_mut("nets")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        hit |= swap_str(n, old, to);
                    }
                }
            }
            ["blocks", b, "nets", _] if b == block => {
                if let Some(w) = v.get_mut("pair").and_then(|p| p.get_mut("with")) {
                    hit |= swap_str(w, old, to);
                }
            }
            ["blocks", b, "layout"] if b == block => {
                let key = |k: &str| (k == old).then(|| to.clone());
                hit |= rename_keys(v, "labels", &key);
                hit |= rename_keys(v, "routes", &key);
            }
            ["boards", _, "tracks" | "vias" | "pours", _] => {
                if let Some(net) = v["net"].as_str().map(str::to_owned) {
                    let (head, last) = net.rsplit_once('/').unwrap_or(("", net.as_str()));
                    if last == old && occurrence_blocks(files, &net).contains(block) {
                        v["net"] = json!(under(head, to));
                        hit = true;
                    }
                }
            }
            ["review", _] => {
                hit |= follow_review(v, &format!("{block}/{old}"), &format!("{block}/{to}"))
            }
            _ => {}
        },
        Renamed::Rail { old, to } => match seg.as_slice() {
            ["blocks", _, "components", _] => {
                for p in values_of(v, "pins") {
                    hit |= swap_rail(p, old, to);
                }
            }
            ["blocks", _, "instances", _] => {
                for p in values_of(v, "ports") {
                    hit |= swap_rail(p, old, to);
                }
            }
            ["boards", _, "tracks" | "vias" | "pours", _] => {
                hit |= swap_str(&mut v["net"], &format!("rail:{old}"), &format!("rail:{to}"));
            }
            _ => {}
        },
    }
    hit
}

/// Whether file `path` is in no side: a copy an earlier `keep_both`
/// wrote of theirs' object, in this batch or an earlier one (#860).
fn kept_copy(sides: &Sides, path: &str) -> bool {
    !sides.base.contains_key(path)
        && !sides.ours.contains_key(path)
        && !sides.theirs.contains_key(path)
}

/// Theirs' side of file `v`'s whole-file `id_collision` record, if it
/// holds one: what `keep_both` writes as theirs' copy.
fn recorded_theirs(v: &mut Value) -> Option<&mut Value> {
    let x = v
        .get_mut(ryu_git::value::CONFLICTS)?
        .get_mut("")
        .filter(|x| x["kind"] == "id_collision")?;
    x.get_mut("theirs")
}

/// Every file theirs alone wrote follows `what` ([`follow`]), written
/// canonical; a component's placement files theirs alone wrote are
/// renamed with it. So do the copies earlier `keep_both`s wrote
/// ([`kept_copy`]), and theirs' side of every whole-file `id_collision`
/// record still open, which a later `keep_both` writes as its copy: so
/// theirs' objects follow theirs' renames whatever order they are kept
/// in.
pub(crate) fn follow_all(files: &mut Files, what: &Renamed, sides: &Sides) -> Result<()> {
    let snapshot = files.clone();
    let mut writes: Vec<(String, Option<String>, Value)> = Vec::new();
    let mut records: Vec<(String, Value)> = Vec::new();
    for (p, b) in &snapshot {
        let Some(mut v) = json_of(b) else { continue };
        if let Some(t) = recorded_theirs(&mut v) {
            if follow(t, p, what, &snapshot) {
                records.push((p.clone(), v));
            }
            continue;
        }
        if !theirs_alone(sides, &snapshot, p) && !kept_copy(sides, p) {
            continue;
        }
        let mut moved_to = None;
        if let (
            Renamed::Component { block, old, to },
            Some(Collided::Placement { board, occurrence }),
        ) = (what, collided(p))
        {
            let (head, last) = occurrence
                .rsplit_once('/')
                .unwrap_or(("", occurrence.as_str()));
            if last == old && occurrence_blocks(&snapshot, &occurrence).contains(block) {
                let id = Id::parse(&board, "board")?;
                moved_to = Some(crate::board::file::placement_path(&id, &under(head, to)));
            }
        }
        if follow(&mut v, p, what, &snapshot) || moved_to.is_some() {
            writes.push((p.clone(), moved_to, v));
        }
    }
    for (p, v) in records {
        files.insert(p, crate::canonical::to_string(&v).into_bytes().into());
    }
    for (p, moved_to, v) in writes {
        let out = crate::merge::settle(&v, "", Kind::Value, Some(v.clone()));
        let bytes = crate::canonical::to_string(&out).into_bytes().into();
        match moved_to {
            Some(q) => {
                files.remove(&p);
                files.insert(q, bytes);
            }
            None => {
                files.insert(p, bytes);
            }
        }
    }
    Ok(())
}

/// A kept component's designator (#860): the next free one of its prefix
/// over every component file's in `files`, unless it is locked or none
/// is free; then it stays, and the next status lists the clash.
fn renumbered_kept(files: &Files, copy: &mut Value) {
    if copy["refdes_locked"] == true {
        return;
    }
    let Some(cur) = copy["refdes"].as_str().map(str::to_owned) else {
        return;
    };
    let Some((prefix, _, rest)) = conn::numbered(&cur) else {
        return;
    };
    let taken: BTreeSet<String> = files
        .iter()
        .filter(|(p, _)| p.starts_with("blocks/") && p.contains("/components/"))
        .filter_map(|(_, b)| json_of(b)?["refdes"].as_str().map(str::to_owned))
        .collect();
    if !taken.contains(&cur) {
        return;
    }
    let mut n = 1;
    if let Some(to) = crate::annotate::next_free(prefix, rest, &mut n, &taken) {
        copy["refdes"] = json!(to);
    }
}

/// `keep_both` (#860): ours' file stays (its record settled), theirs' is
/// written under the planned ID, a component's with the next free
/// designator when ours holds its own, and what theirs alone wrote
/// follows the new ID ([`follow_all`]). A placement partner is written
/// under its new occurrence and follows nothing.
fn keep_both(files: &mut Files, x: &Value, planned: &Value, sides: &Sides) -> Result<()> {
    let path = x["files"][0].as_str().unwrap_or_default().to_owned();
    let to = planned["to"].as_str().unwrap_or_default().to_owned();
    let what = collided(&path).ok_or_else(|| {
        Error::new(
            Code::RepairConflict,
            format!("{path} can't be kept both ways"),
        )
        .with("path", &path)
    })?;
    let new_path = match &what {
        Collided::Component { block, .. } => format!("blocks/{block}/components/{to}.json"),
        Collided::Net { block, .. } => format!("blocks/{block}/nets/{to}.json"),
        Collided::Rail { .. } => format!("rails/{to}.json"),
        Collided::Placement { board, .. } => crate::board::file::placement_path(
            &Id::parse(board, "board")?,
            planned["occurrence"].as_str().unwrap_or_default(),
        ),
    };
    if files.contains_key(&new_path) {
        return Err(Error::new(
            Code::RepairConflict,
            format!("{new_path} is taken now: run merge status again"),
        )
        .with("path", &new_path));
    }
    // Theirs' side as the record holds it now: an earlier keep_both's
    // rename has followed it there.
    let mut copy = files
        .get(&path)
        .and_then(|b| json_of(b))
        .and_then(|mut v| recorded_theirs(&mut v).map(Value::take))
        .unwrap_or_else(|| x["theirs"].clone());
    crate::validate::settle_record(files, &path, "", Kind::IdCollision, x.get("ours").cloned())?;
    if matches!(what, Collided::Component { .. }) {
        renumbered_kept(files, &mut copy);
    }
    files.insert(
        new_path,
        crate::canonical::to_string(&copy).into_bytes().into(),
    );
    let renamed = match what {
        Collided::Component { block, id } => Some(Renamed::Component { block, old: id, to }),
        Collided::Net { block, id } => Some(Renamed::Net { block, old: id, to }),
        Collided::Rail { id } => Some(Renamed::Rail { old: id, to }),
        Collided::Placement { .. } => None,
    };
    match renamed {
        Some(r) => follow_all(files, &r, sides),
        None => Ok(()),
    }
}

/// Theirs' library object of a whole-file `id_collision` takes ID `to`:
/// the file keeps ours' (its record settled), theirs' is written under
/// the new ID, and every file the merge took whole from theirs that
/// names a renumbered ID locally names the new one. Renumbers this
/// repair didn't make count too, in this batch or an earlier one: each
/// is a library object in neither side whose bytes are theirs' object
/// under another ID that ours made differently ([`renumbered`]). So
/// theirs' copies follow each other: a library component renumbered
/// with its symbol names theirs' symbol, in either order.
fn renumber_library(files: &mut Files, x: &Value, planned: &Value, sides: &Sides) -> Result<()> {
    let path = x["files"][0].as_str().unwrap_or_default().to_owned();
    let (folder, old) = library_object(&path)
        .map(|(f, i)| (f.to_owned(), i.to_owned()))
        .ok_or_else(|| {
            Error::new(
                Code::RepairConflict,
                format!("{path} isn't a library object"),
            )
        })?;
    let to = planned["to"].as_str().unwrap_or_default().to_owned();
    let new_path = format!("library/{folder}/{to}.json");
    if files.contains_key(&new_path) {
        return Err(Error::new(
            Code::RepairConflict,
            format!("{new_path} is taken now: run merge status again"),
        )
        .with("path", &new_path));
    }
    crate::validate::settle_record(files, &path, "", Kind::IdCollision, x.get("ours").cloned())?;
    let mut renames = renumbered(files, sides);
    renames.push((folder, old, to));
    let follow = |v: &mut Value| {
        let mut hit = false;
        for (f, o, t) in &renames {
            hit |= rename_refs(v, f, o, t);
        }
        hit
    };
    let mut copy = x["theirs"].clone();
    follow(&mut copy);
    files.insert(
        new_path,
        crate::canonical::to_string(&copy).into_bytes().into(),
    );
    // Taken from theirs: a file ours has otherwise whose JSON is theirs'
    // once both follow every renumber (an earlier one may have rewritten
    // it), and every renumbered copy.
    let copies: BTreeSet<&String> = renames
        .iter()
        .map(|(f, _, t)| format!("library/{f}/{t}.json"))
        .filter_map(|p| files.get_key_value(&p).map(|(k, _)| k))
        .collect();
    let mut taken = Vec::new();
    for (p, b) in files.iter() {
        let Some(mut v) = json_of(b) else { continue };
        let theirs = copies.contains(p)
            || sides.theirs.get(p).is_some_and(|t| {
                sides.ours.get(p) != Some(t)
                    && json_of(t).is_some_and(|mut t| {
                        follow(&mut t);
                        let mut now = v.clone();
                        follow(&mut now);
                        t == now
                    })
            });
        if theirs && follow(&mut v) {
            taken.push((p.clone(), v));
        }
    }
    for (p, v) in taken {
        let out = crate::merge::settle(&v, "", Kind::Value, Some(v.clone()));
        files.insert(p, crate::canonical::to_string(&out).into_bytes().into());
    }
    Ok(())
}

/// The renumbers repairs already made in `files`, as `(folder, old,
/// new)`: each library object in neither side whose JSON is theirs'
/// object of the same folder under another ID, one ours has otherwise.
/// Symbols and footprints first, since a library component's copy names
/// them and matches theirs' only once it follows them.
fn renumbered(files: &Files, sides: &Sides) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for want in ["symbols", "footprints", "components"] {
        let mut found = Vec::new();
        for (p, b) in files {
            let Some((folder, new)) = library_object(p).filter(|(f, _)| *f == want) else {
                continue;
            };
            if sides.ours.contains_key(p) || sides.theirs.contains_key(p) {
                continue;
            }
            let Some(now) = json_of(b) else { continue };
            for (q, t) in &sides.theirs {
                let Some((_, old)) = library_object(q).filter(|(f, i)| *f == folder && i != &new)
                else {
                    continue;
                };
                if sides.ours.get(q).is_none_or(|o| o == t) {
                    continue;
                }
                let Some(mut t) = json_of(t) else { continue };
                for (f, o, n) in &out {
                    rename_refs(&mut t, f, o, n);
                }
                if t == now {
                    found.push((folder.to_owned(), old.to_owned(), new.to_owned()));
                    break;
                }
            }
        }
        out.extend(found);
    }
    out
}

/// Which sides' changes reached `paths`: each side with a file that
/// differs from the base's and can move what a path names (for a block's
/// file, what `validate::affects` says moves the block; for any other,
/// everything outside `blocks/`), and those files. `both` when both did,
/// or neither.
pub(crate) fn blame(paths: &[String], sides: &Sides) -> (&'static str, Vec<String>) {
    let reach = |q: &str| {
        paths.iter().any(
            |p| match p.strip_prefix("blocks/").and_then(|r| r.split('/').next()) {
                Some(b) => crate::validate::affects(q, b),
                None => !q.starts_with("blocks/"),
            },
        )
    };
    let changed = |side: &Files| -> BTreeSet<String> {
        side.keys()
            .chain(sides.base.keys())
            .filter(|q| reach(q) && side.get(*q) != sides.base.get(*q))
            .cloned()
            .collect()
    };
    let (o, t) = (changed(&sides.ours), changed(&sides.theirs));
    let who = cause(!o.is_empty(), !t.is_empty());
    let touched: BTreeSet<String> = o.into_iter().chain(t).collect();
    (who, touched.into_iter().collect())
}

/// The `merge_faults` items: error faults new in the merge that no item
/// explains, and ERC errors new in the merge but designators (those are
/// `refdes_clash`'s).
fn broke(
    merged: &Judged,
    new: &[&Fault],
    new_erc: &[&Finding],
    sides: &Sides,
    covered: &BTreeSet<String>,
) -> Vec<Value> {
    let mut out = Vec::new();
    for f in new.iter().filter(|f| !covered.contains(&key(f))) {
        let (path, pointer) = (detail(f, "path"), detail(f, "pointer"));
        let (who, touched) = blame(std::slice::from_ref(&path), sides);
        let mut x = item(
            format!("faults:{path}#{pointer}"),
            "merge_faults",
            vec![path.clone()],
            concerns(&path, &pointer),
            who,
            format!(
                "the merge leaves a fault neither side had: {}",
                f.error.message
            ),
        );
        x["fault"] = f.to_json();
        x["touched"] = json!(touched);
        out.push(x);
    }
    for f in new_erc
        .iter()
        .filter(|f| f.severity == Severity::Error && f.code != Code::RefdesDuplicate)
    {
        let occ: Vec<&crate::netlist::Occurrence> = merged
            .nets
            .get(&f.design)
            .map(|n| {
                n.occurrences
                    .iter()
                    .filter(|o| f.refs.contains(&o.reference))
                    .collect()
            })
            .unwrap_or_default();
        let paths: Vec<String> = occ
            .iter()
            .map(|o| part_path(&o.block, Part::Component, &o.component))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let refs: Vec<String> = occ
            .iter()
            .map(|o| format!("{}/{}", o.block, o.component))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let (who, touched) = blame(&paths, sides);
        let mut x = item(
            format!("faults:erc:{}", f.id),
            "merge_faults",
            paths,
            json!({"design": f.design, "refs": refs}),
            who,
            format!("ERC finds what neither side had: {}", f.message),
        );
        x["finding"] = json!(f);
        x["touched"] = json!(touched);
        out.push(x);
    }
    out
}

/// The semantic items of the merge `state` for the merged project `p`
/// over the session's files `full`.
pub(crate) fn find(
    root: &Path,
    state: &MergeState,
    p: &Project,
    full: &Files,
    boards: &crate::board::clash::Checks,
) -> Result<Found> {
    let merged = judge(p);
    if merged.faults.is_empty() && merged.erc.is_empty() && !crate::board::clash::anything(boards) {
        return Ok(Found::default());
    }
    let (ours, theirs) = rayon::join(|| side(root, &state.ours), || side(root, &state.theirs));
    let (ours, theirs) = (ours?, theirs?);
    let base = state.base.as_deref().map(|c| side(root, c)).transpose()?;
    let (jo, jt) = rayon::join(|| judge(&ours), || judge(&theirs));
    let files = crate::validate::sides(root, state)?;
    let three = Three {
        ours: &ours,
        theirs: &theirs,
        base: base.as_ref(),
    };
    let on_a_side = |f: &Fault| jo.faults.iter().chain(&jt.faults).any(|g| key(g) == key(f));
    let new: Vec<&Fault> = merged.faults.iter().filter(|f| !on_a_side(f)).collect();
    let new_erc: Vec<&Finding> = merged
        .erc
        .iter()
        .filter(|f| !erc_on(&jo.erc, f) && !erc_on(&jt.erc, f))
        .collect();
    let mut found = Found::default();
    // Faults an item explains, which `merge_faults` doesn't list again.
    let mut covered: BTreeSet<String> = BTreeSet::new();
    found
        .clashes
        .extend(refdes(root, full, p, &merged, &new_erc, &three)?);
    found.clashes.extend(names(p, &new, &three, &mut covered));
    found
        .clashes
        .extend(deleted(p, &new, &three, full, &files, &mut covered));
    found.faults = broke(&merged, &new, &new_erc, &files, &covered);
    found.already = merged
        .faults
        .iter()
        .filter(|f| on_a_side(f))
        .map(Fault::to_json)
        .chain(
            merged
                .erc
                .iter()
                .filter(|f| f.severity == Severity::Error)
                .filter(|f| erc_on(&jo.erc, f) || erc_on(&jt.erc, f))
                .map(|f| json!(f)),
        )
        .collect();
    found.warnings = new_erc
        .iter()
        .filter(|f| f.severity == Severity::Warning)
        .map(|f| json!(f))
        .collect();
    // Each merged board against its sides (plan 14.C).
    let b = crate::board::clash::judge(root, p, boards, &three, &files, full);
    found.clashes.extend(b.clashes);
    found.faults.extend(b.faults);
    found.already.extend(b.already);
    found.warnings.extend(b.warnings);
    Ok(found)
}

/// Applies repair `id` of status item `x` to `files`: the changes the
/// status planned for it. `sides` are the merge's files.
pub(crate) fn repair(
    root: &Path,
    files: &mut Files,
    x: &Value,
    id: &str,
    sides: &Sides,
) -> Result<()> {
    let planned = x["repairs"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["id"] == id)
        .cloned()
        .ok_or_else(|| {
            Error::new(
                Code::RepairConflict,
                format!(
                    "no repair {id} for {} now: run merge status again",
                    x["id"].as_str().unwrap_or_default()
                ),
            )
            .with("repair", id)
        })?;
    match (x["kind"].as_str().unwrap_or_default(), id) {
        ("refdes_clash", "renumber" | "annotate") => {
            for c in planned["changes"].as_array().into_iter().flatten() {
                let (b, comp) = c["component"]
                    .as_str()
                    .unwrap_or_default()
                    .split_once('/')
                    .unwrap_or_default();
                let path = part_path(
                    &Id::parse(b, "block")?,
                    Part::Component,
                    &Id::parse(comp, "component")?,
                );
                edit(files, &path, "/refdes", Some(c["refdes"].clone()))?;
            }
        }
        ("name_clash", "join") => {
            let p = crate::validate::project_over(root, files)?;
            let j = crate::partcmd::join_writes(
                &p,
                planned["net"].as_str().unwrap_or_default(),
                planned["into"].as_str().unwrap_or_default(),
            )?;
            apply(files, j.writes);
        }
        ("name_clash", "rename") => {
            for n in planned["renames"].as_array().into_iter().flatten() {
                edit(
                    files,
                    n["path"].as_str().unwrap_or_default(),
                    n["pointer"].as_str().unwrap_or_default(),
                    Some(n["to"].clone()),
                )?;
            }
        }
        ("delete_edit", "follow") => place(files, x, Some(planned["node"].clone()))?,
        ("delete_edit", "disconnect") => place(files, x, None)?,
        ("delete_edit", "remove") => {
            for f in planned["files"].as_array().into_iter().flatten() {
                files.remove(f.as_str().unwrap_or_default());
            }
        }
        ("delete_edit", "restore") => {
            for f in planned["files"].as_array().into_iter().flatten() {
                let f = f.as_str().unwrap_or_default();
                let bytes = sides.base.get(f).cloned().ok_or_else(|| {
                    Error::new(Code::RepairConflict, format!("the base has no {f}")).with("path", f)
                })?;
                files.insert(f.to_owned(), bytes);
            }
        }
        ("id_collision", "renumber") => renumber_library(files, x, &planned, sides)?,
        // ryueda 23.F (#1616): one part both ways, the fuller side kept;
        // both sides' users already name its ID.
        ("id_collision", "same_part") => {
            let keep = planned["keep"].as_str().unwrap_or("ours");
            let path = x["files"][0].as_str().unwrap_or_default();
            crate::validate::settle_record(
                files,
                path,
                "",
                Kind::IdCollision,
                x.get(keep).cloned(),
            )?;
        }
        ("id_collision", "keep_both") => keep_both(files, x, &planned, sides)?,
        // ryueda 23.F (#1616): two new library components of one part;
        // the dropped one's users name the kept one.
        ("same_part", "keep_ours" | "keep_theirs") => {
            let keep = planned["keep"].as_str().unwrap_or_default();
            let drop = planned["drop"].as_str().unwrap_or_default();
            files.remove(&format!("library/components/{drop}.json"));
            let mut changed = Vec::new();
            for (p, b) in files.iter() {
                let Some(mut v) = json_of(b) else { continue };
                if rename_refs(&mut v, "components", drop, keep) {
                    changed.push((p.clone(), v));
                }
            }
            for (p, v) in changed {
                files.insert(p, crate::canonical::to_string(&v).into_bytes().into());
            }
        }
        // Board repairs (plan 14.C): each write the status planned.
        ("board_clash", "keep_ours" | "keep_theirs" | "unplace")
        | ("board_redundant" | "component_redundant", "drop_ours" | "drop_theirs") => {
            for w in planned["writes"].as_array().into_iter().flatten() {
                let path = w["path"].as_str().unwrap_or_default();
                if w["change"] == "restored" {
                    let bytes = sides.base.get(path).cloned().ok_or_else(|| {
                        Error::new(Code::RepairConflict, format!("the base has no {path}"))
                            .with("path", path)
                    })?;
                    files.insert(path.to_owned(), bytes);
                } else {
                    files.remove(path);
                }
            }
        }
        (kind, _) => {
            return Err(
                Error::new(Code::RepairConflict, format!("{kind} has no repair {id}"))
                    .with("repair", id),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::project::ProjectKind;
    use crate::project::tests::{design_in, library_in, manifest};
    use crate::session::Session;
    use std::collections::BTreeMap;

    /// Writes each `(path, Some(json))` and deletes each `(path, None)`.
    pub(crate) fn put(r: &Path, files: &[(&str, Option<Value>)]) {
        for (path, v) in files {
            let at = r.join(path);
            match v {
                Some(v) => {
                    crate::source::write_atomic(&at, crate::canonical::to_string(v)).unwrap()
                }
                None => std::fs::remove_file(&at).unwrap(),
            }
        }
    }

    /// The test design (block `top`: net `sda`, R1 on it, instances
    /// `ch_a` and `ch_b` of block `s`) committed in a repository, then
    /// `theirs` committed on branch `other`, `ours` on `main`, and the
    /// merge begun with `--no-commit`. With no driver installed Git
    /// merges as lines, so each test changes any file on one side only.
    pub(crate) fn merging(
        r: &Path,
        ours: &[(&str, Option<Value>)],
        theirs: &[(&str, Option<Value>)],
    ) {
        let git = |a: &[&str]| crate::git::tests::git(r, a);
        git(&["init", "-q"]);
        manifest(r, ProjectKind::Design, &[]);
        library_in(r);
        design_in(r);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        git(&["checkout", "-q", "-b", "other"]);
        put(r, theirs);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "theirs"]);
        git(&["checkout", "-q", "main"]);
        put(r, ours);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "ours"]);
        git(&["merge", "--no-commit", "-q", "other"]);
    }

    /// A component of the test library's `r_100k` with `extra` fields.
    pub(crate) fn part(extra: Value) -> Option<Value> {
        let mut v = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"}});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        let format = crate::conn::format_of(crate::conn::COMPONENT_KIND, &v);
        v["format"] = json!(format);
        Some(v)
    }

    /// The status's items of one kind.
    pub(crate) fn of_kind(v: &Value, kind: &str) -> Vec<Value> {
        v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == kind)
            .cloned()
            .collect()
    }

    #[test]
    fn a_merge_that_breaks_nothing_judges_no_side() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // Each side adds a part on SDA, with designators of their own (to
        // other rails: the same part on the same nets would be duplicate
        // work, a warning; ryueda 22.A).
        merging(
            r,
            &[(
                "blocks/top/components/r2.json",
                part(json!({"refdes": "R2", "pins": {"1": "sda", "2": {"rail": "gnd"}}})),
            )],
            &[(
                "blocks/top/components/r3.json",
                part(json!({"refdes": "R3", "pins": {"1": "sda", "2": {"rail": "v3v3"}}})),
            )],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        assert_eq!(v["clean"], true, "{v}");
        assert_eq!(
            (v["already_failing"].clone(), v["warnings"].clone()),
            (json!({"count": 0, "by_code": []}), json!([]))
        );
        assert_eq!(v["pending"], json!([]), "{v}");
        assert!(v.get("next").is_none(), "{v}");
        // The merged project alone: nothing to compare.
        let p = s.project();
        let j = judge(p);
        assert!(j.faults.is_empty(), "{:?}", j.faults);
    }

    #[test]
    fn findings_match_a_sides_by_a_shared_reference() {
        let f = |id: &str, refs: &[&str]| crate::erc::Finding {
            id: id.to_owned(),
            code: Code::NetSinglePin,
            severity: Severity::Warning,
            design: Id::parse("d", "design").unwrap(),
            refs: refs.iter().map(|s| s.to_string()).collect(),
            message: String::new(),
            details: Value::Null,
            waived: None,
        };
        let side = [f("a", &["d:r1/1", "d:sda"])];
        assert!(
            erc_on(&side, &f("b", &["d:sda", "d:r2/1"])),
            "grown, still the side's"
        );
        assert!(!erc_on(&side, &f("c", &["d:r3/1"])));
    }

    #[test]
    fn two_branches_taking_one_designator_clash_and_renumber_theirs() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let on_sda =
            |d: &str| part(json!({"refdes": d, "pins": {"1": "sda", "2": {"rail": "gnd"}}}));
        merging(
            r,
            &[("blocks/top/components/r2.json", on_sda("R5"))],
            &[("blocks/top/components/r3.json", on_sda("R5"))],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c = of_kind(&v, "refdes_clash");
        assert_eq!(c.len(), 1, "{v}");
        assert_eq!(c[0]["id"], "refdes:d/R5");
        assert_eq!(c[0]["cause"], "both");
        assert_eq!(c[0]["concerns"]["refs"], json!(["top/r2", "top/r3"]));
        // renumber first: theirs' R5 takes the first free R (R1 and R5
        // are taken, the channels' U1_A and U1_B are another prefix).
        assert_eq!(c[0]["repairs"][0]["id"], "renumber");
        assert_eq!(
            c[0]["repairs"][0]["changes"],
            json!([{"component": "top/r3", "refdes": "R2"}])
        );
        assert_eq!(c[0]["repairs"][1]["id"], "annotate");
        let none = BTreeMap::new();
        let mut fix = crate::proto::Resolution {
            conflict: "refdes:d/R5".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("renumber".to_owned()),
        };
        let out = crate::validate::resolve(&mut s, std::slice::from_ref(&fix), &none).unwrap();
        assert_eq!(out["status"]["clean"], true, "{out}");
        let r3: Value = serde_json::from_slice(
            &std::fs::read(r.join("blocks/top/components/r3.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(r3["refdes"], "R2");
        // Asked again, there is no such clash.
        fix.repair = Some("annotate".to_owned());
        let e = crate::validate::resolve(&mut s, &[fix], &none).unwrap_err();
        assert_eq!(e.code, Code::ConflictNotFound);
    }

    #[test]
    fn two_locked_alike_are_an_annotate_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let locked = |d: &str| {
            part(
                json!({"refdes": d, "refdes_locked": true, "pins": {"1": "sda", "2": {"rail": "gnd"}}}),
            )
        };
        merging(
            r,
            &[("blocks/top/components/r2.json", locked("R5"))],
            &[("blocks/top/components/r3.json", locked("R5"))],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c = of_kind(&v, "annotate_conflict");
        assert_eq!(c.len(), 1, "{v}");
        assert_eq!(
            (c[0]["id"].clone(), c[0]["repairs"].clone()),
            (json!("refdes:d/R5"), json!([]))
        );
    }

    #[test]
    fn a_designator_clash_shows_beside_a_net_the_merge_lost() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // Ours deletes SDA (R1 and the channels moved to GND) and adds R9;
        // theirs adds another R9 on SDA. The merged design won't flatten
        // (theirs' pin names SDA), yet both clashes are listed.
        let to_gnd = json!({"rail": "gnd"});
        let inst = |ch: &str| {
            Some(json!({"kind": "ryueda.instance", "format": 2, "of": "s",
            "ports": {"sda": to_gnd}, "refdes": {"rule": "suffix", "value": ch}}))
        };
        merging(
            r,
            &[
                ("blocks/top/nets/sda.json", None),
                (
                    "blocks/top/components/r1.json",
                    part(
                        json!({"refdes": "R1", "pins": {"1": {"rail": "gnd"}, "2": {"rail": "v3v3"}}}),
                    ),
                ),
                ("blocks/top/instances/ch_a.json", inst("_A")),
                ("blocks/top/instances/ch_b.json", inst("_B")),
                (
                    "blocks/top/components/r2.json",
                    part(
                        json!({"refdes": "R9", "pins": {"1": {"rail": "gnd"}, "2": {"rail": "gnd"}}}),
                    ),
                ),
            ],
            &[(
                "blocks/top/components/r3.json",
                part(json!({"refdes": "R9", "pins": {"1": "sda", "2": {"rail": "gnd"}}})),
            )],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        assert_eq!(of_kind(&v, "delete_edit").len(), 1, "{v}");
        let c = of_kind(&v, "refdes_clash");
        assert_eq!(c.len(), 1, "{v}");
        assert_eq!(c[0]["id"], "refdes:d/R9");
        assert_eq!(c[0]["repairs"][0]["id"], "renumber");
        assert!(of_kind(&v, "merge_faults").is_empty(), "{v}");
    }

    #[test]
    fn two_branches_naming_a_net_alike_clash_and_join() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let net = |name: &str| Some(json!({"kind": "ryueda.net", "format": 1, "name": name}));
        merging(
            r,
            &[
                ("blocks/top/nets/aux_o.json", net("AUX")),
                (
                    "blocks/top/components/r2.json",
                    part(json!({"refdes": "R2", "pins": {"1": "aux_o", "2": {"rail": "gnd"}}})),
                ),
            ],
            &[
                ("blocks/top/nets/aux_t.json", net("AUX")),
                (
                    "blocks/top/components/r3.json",
                    part(json!({"refdes": "R3", "pins": {"1": "aux_t", "2": {"rail": "gnd"}}})),
                ),
            ],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c = of_kind(&v, "name_clash");
        assert_eq!(c.len(), 1, "{v}");
        assert_eq!(c[0]["id"], "name:top/AUX");
        assert_eq!(c[0]["concerns"]["refs"], json!(["top/aux_o", "top/aux_t"]));
        assert_eq!(
            c[0]["repairs"][0],
            json!({"id": "join", "net": "top/aux_t", "into": "aux_o",
                   "summary": "theirs' net top/aux_t joins ours' (both meant the same signal): its pins and bus memberships move, as net join moves them"})
        );
        assert_eq!(
            c[0]["repairs"][1]["renames"],
            json!([{"path": "blocks/top/nets/aux_t.json", "pointer": "/name", "to": "AUX_2"}])
        );
        let fix = crate::proto::Resolution {
            conflict: "name:top/AUX".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("join".to_owned()),
        };
        let out = crate::validate::resolve(&mut s, &[fix], &BTreeMap::new()).unwrap();
        assert_eq!(out["status"]["clean"], true, "{out}");
        assert!(!r.join("blocks/top/nets/aux_t.json").exists());
        let r3: Value = serde_json::from_slice(
            &std::fs::read(r.join("blocks/top/components/r3.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(r3["pins"]["1"], "aux_o");
    }

    #[test]
    fn a_name_clash_renamed_takes_the_next_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let net = |name: &str| Some(json!({"kind": "ryueda.net", "format": 1, "name": name}));
        merging(
            r,
            &[
                ("blocks/top/nets/aux_o.json", net("AUX")),
                ("blocks/top/nets/aux2.json", net("AUX_2")),
            ],
            &[("blocks/top/nets/aux_t.json", net("AUX"))],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c = of_kind(&v, "name_clash");
        assert_eq!(c[0]["repairs"][1]["renames"][0]["to"], "AUX_3", "{v}");
        let fix = crate::proto::Resolution {
            conflict: "name:top/AUX".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("rename".to_owned()),
        };
        crate::validate::resolve(&mut s, &[fix], &BTreeMap::new()).unwrap();
        let t: Value =
            serde_json::from_slice(&std::fs::read(r.join("blocks/top/nets/aux_t.json")).unwrap())
                .unwrap();
        assert_eq!(t["name"], "AUX_3");
    }

    /// Ours joins SDA into a new net SDB by hand (R1's pin and both
    /// channels' ports moved, SDA deleted); theirs hangs R3 on SDA.
    pub(crate) fn sda_joined_away(r: &Path, channels_to: Value) {
        let mut top_r1 =
            part(json!({"refdes": "R1", "pins": {"1": "sdb", "2": {"rail": "v3v3"}}})).unwrap();
        top_r1["of"] = json!({"id": "r_100k"});
        let inst = |ch: &str| {
            Some(json!({"kind": "ryueda.instance", "format": 2, "of": "s",
            "ports": {"sda": channels_to}, "refdes": {"rule": "suffix", "value": ch}}))
        };
        merging(
            r,
            &[
                ("blocks/top/nets/sda.json", None),
                (
                    "blocks/top/nets/sdb.json",
                    Some(json!({"kind": "ryueda.net", "format": 1, "name": "SDB"})),
                ),
                ("blocks/top/components/r1.json", Some(top_r1)),
                ("blocks/top/instances/ch_a.json", inst("_A")),
                ("blocks/top/instances/ch_b.json", inst("_B")),
            ],
            &[(
                "blocks/top/components/r3.json",
                part(json!({"refdes": "R3", "pins": {"1": "sda", "2": {"rail": "gnd"}}})),
            )],
        );
    }

    #[test]
    fn a_pin_on_a_net_the_other_side_joined_away_follows_it() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        sda_joined_away(r, json!("sdb"));
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c = of_kind(&v, "delete_edit");
        assert_eq!(c.len(), 1, "{v}");
        assert_eq!(c[0]["id"], "blocks/top/components/r3.json#/pins/1");
        assert_eq!(
            (c[0]["removed_by"].clone(), c[0]["edited_by"].clone()),
            (json!("ours"), json!("theirs"))
        );
        let ids: Vec<&str> = c[0]["repairs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["id"].as_str())
            .collect();
        assert_eq!(ids, ["follow", "restore", "disconnect"]);
        assert_eq!(c[0]["repairs"][0]["node"], "sdb");
        let fix = crate::proto::Resolution {
            conflict: "blocks/top/components/r3.json#/pins/1".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("follow".to_owned()),
        };
        let out = crate::validate::resolve(&mut s, &[fix], &BTreeMap::new()).unwrap();
        assert_eq!(out["status"]["clean"], true, "{out}");
        let r3: Value = serde_json::from_slice(
            &std::fs::read(r.join("blocks/top/components/r3.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(r3["pins"]["1"], "sdb");
    }

    #[test]
    fn with_no_single_place_to_follow_restore_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // The channels' ports went to GND, R1's pin to SDB: two places.
        sda_joined_away(r, json!({"rail": "gnd"}));
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c = of_kind(&v, "delete_edit");
        assert_eq!(c[0]["repairs"][0]["id"], "restore", "{v}");
        let fix = crate::proto::Resolution {
            conflict: "blocks/top/components/r3.json#/pins/1".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("disconnect".to_owned()),
        };
        crate::validate::resolve(&mut s, &[fix], &BTreeMap::new()).unwrap();
        let r3: Value = serde_json::from_slice(
            &std::fs::read(r.join("blocks/top/components/r3.json")).unwrap(),
        )
        .unwrap();
        assert!(r3["pins"].get("1").is_none(), "{r3}");
    }

    #[test]
    fn a_library_object_both_sides_made_is_renumbered() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // Any merge, then a whole-file record as the driver writes one
        // for a symbol both sides drew as `x`.
        crate::validate::tests::erc_conflict(r);
        let sym = |name: &str| json!({"kind": "ryueda.symbol", "format": 1, "name": name, "units": 1, "pins": {}});
        let rec = {
            let mut v = sym("Ours");
            v["conflicts"] =
                json!({"": {"kind": "id_collision", "ours": sym("Ours"), "theirs": sym("Theirs")}});
            v
        };
        crate::source::write_atomic(
            &r.join("library/symbols/x.json"),
            crate::canonical::to_string(&rec),
        )
        .unwrap();
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c: Vec<Value> = v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["id"] == "library/symbols/x.json#")
            .cloned()
            .collect();
        assert_eq!(c[0]["repairs"][0]["id"], "renumber", "{v}");
        assert_eq!(c[0]["repairs"][0]["to"], "x-2");
        let fix = crate::proto::Resolution {
            conflict: "library/symbols/x.json#".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("renumber".to_owned()),
        };
        crate::validate::resolve(&mut s, &[fix], &BTreeMap::new()).unwrap();
        let read = |p: &str| -> Value {
            serde_json::from_slice(&std::fs::read(r.join(p)).unwrap()).unwrap()
        };
        assert_eq!(read("library/symbols/x.json"), sym("Ours"));
        assert_eq!(read("library/symbols/x-2.json"), sym("Theirs"));
    }

    /// ryueda 23.F (#1616): both sides made `r_100k`, theirs with a
    /// `category` (format 2, which it needs): the same part, so `same_part` comes
    /// first and keeps theirs. Two values of one member are two parts:
    /// no such offer.
    #[test]
    fn a_library_collision_of_one_part_offers_same_part() {
        let lc = |extra: Value| {
            let mut v = json!({"kind": "ryueda.libcomp", "format": 1, "symbol": {"id": "r"},
                "prefix": "R", "value": "100k", "footprints": [{"footprint": {"id": "r_0402_1005metric"}}]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let ours = lc(json!({}));
        let theirs = lc(json!({"format": 2, "category": "resistor"}));
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        crate::project::tests::design_in(r);
        collisions(
            r,
            &[
                (
                    "library/components/r_100k.json",
                    ours.clone(),
                    theirs.clone(),
                ),
                (
                    "library/components/r_10k.json",
                    lc(json!({"value": "10k"})),
                    lc(json!({"value": "10k0"})),
                ),
            ],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let item = |id: &str| -> Value {
            v["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id}: {v}"))
        };
        let c = item("library/components/r_100k.json#");
        assert_eq!(c["repairs"][0]["id"], "same_part", "{c}");
        assert_eq!(c["repairs"][0]["keep"], "theirs");
        assert!(
            c["repairs"][0]["summary"]
                .as_str()
                .unwrap()
                .contains("/category"),
            "{c}"
        );
        assert_eq!(c["repairs"][1]["id"], "renumber");
        let two = item("library/components/r_10k.json#");
        assert!(
            two["repairs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x["id"] != "same_part"),
            "{two}"
        );
        let fix = crate::proto::Resolution {
            conflict: "library/components/r_100k.json#".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("same_part".to_owned()),
        };
        crate::validate::resolve(&mut s, &[fix], &BTreeMap::new()).unwrap();
        let kept: Value = serde_json::from_slice(
            &std::fs::read(r.join("library/components/r_100k.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(kept, theirs);
        assert!(!r.join("library/components/r_100k-2.json").exists());
    }

    #[test]
    fn references_taken_from_theirs_follow_the_new_id() {
        let mut v = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "ldo"}, "footprint": {"id": "ldo"}});
        assert!(rename_refs(&mut v, "components", "ldo", "ldo-2"));
        assert_eq!(v["of"], json!({"id": "ldo-2"}));
        assert_eq!(
            v["footprint"],
            json!({"id": "ldo"}),
            "a footprint's ID is another folder's"
        );
        let mut lc = json!({"kind": "ryueda.libcomp", "format": 1, "symbol": {"id": "ldo"},
            "footprints": [{"footprint": {"id": "ldo"}}, {"footprint": {"library": "kicad", "id": "ldo"}}]});
        assert!(rename_refs(&mut lc, "footprints", "ldo", "ldo-2"));
        assert_eq!(lc["footprints"][0]["footprint"], json!({"id": "ldo-2"}));
        assert_eq!(
            lc["footprints"][1]["footprint"]["id"], "ldo",
            "another library's"
        );
        assert_eq!(lc["symbol"], json!({"id": "ldo"}));
    }

    #[test]
    fn a_fault_neither_side_had_is_blamed() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // Theirs deletes class Power, which nothing used; ours gives SDA it.
        merging(
            r,
            &[(
                "blocks/top/nets/sda.json",
                Some(json!({"kind": "ryueda.net", "format": 1, "name": "SDA", "class": "power"})),
            )],
            &[("classes/power.json", None)],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let c = of_kind(&v, "merge_faults");
        assert_eq!(c.len(), 1, "{v}");
        assert_eq!(c[0]["id"], "faults:blocks/top/nets/sda.json#/class");
        assert_eq!(
            c[0]["cause"], "both",
            "ours changed the net, theirs the class"
        );
        assert_eq!(
            c[0]["touched"],
            json!(["blocks/top/nets/sda.json", "classes/power.json"])
        );
        assert_eq!(
            (c[0]["choices"].clone(), c[0]["repairs"].clone()),
            (json!([]), json!([]))
        );
        assert_eq!(c[0]["fault"]["code"], "not_found");
        // It blocks the commit, not the layouts: nothing here is pending.
        assert_eq!(v["clean"], false);
    }

    #[test]
    fn what_a_side_broke_already_doesnt_block() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // Ours breaks R1 (a library component that isn't there); theirs
        // edits something else.
        merging(
            r,
            &[(
                "blocks/top/components/r1.json",
                Some(json!({"kind": "ryueda.component", "format": 1,
                "of": {"id": "nope"}, "refdes": "R1", "pins": {"1": "sda", "2": {"rail": "v3v3"}}})),
            )],
            &[(
                "rails/gnd.json",
                Some(json!({"kind": "ryueda.rail", "format": 1, "name": "GND", "voltage": "0 V"})),
            )],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        assert_eq!(v["clean"], true, "{v}");
        let codes: Vec<&str> = v["already_failing"]["by_code"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["code"].as_str())
            .collect();
        assert!(codes.contains(&"not_found"), "{v}");
    }

    #[test]
    fn blame_reaches_through_what_a_blocks_drawing_reads() {
        let f = |pairs: &[(&str, &str)]| -> Files {
            pairs
                .iter()
                .map(|(p, b)| (p.to_string(), std::sync::Arc::from(b.as_bytes())))
                .collect()
        };
        let sides = Sides {
            base: f(&[
                ("blocks/b/nets/n.json", "1"),
                ("rails/gnd.json", "1"),
                ("blocks/c/nets/m.json", "1"),
            ]),
            ours: f(&[
                ("blocks/b/nets/n.json", "2"),
                ("rails/gnd.json", "1"),
                ("blocks/c/nets/m.json", "1"),
            ]),
            theirs: f(&[
                ("blocks/b/nets/n.json", "1"),
                ("rails/gnd.json", "1"),
                ("blocks/c/nets/m.json", "2"),
            ]),
        };
        assert_eq!(
            blame(&["blocks/b/components/r1.json".to_owned()], &sides),
            ("ours", vec!["blocks/b/nets/n.json".to_owned()])
        );
        assert_eq!(
            blame(&["rails/gnd.json".to_owned()], &sides).0,
            "both",
            "neither reached it"
        );
    }

    #[test]
    fn a_repair_that_adds_an_error_is_refused_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        sda_joined_away(r, json!("sdb"));
        // Ours also named a new net SDA, so bringing the old SDA back
        // would make two.
        crate::source::write_atomic(
            &r.join("blocks/top/nets/sdx.json"),
            crate::canonical::to_string(&json!({"kind": "ryueda.net", "format": 1, "name": "SDA"})),
        )
        .unwrap();
        let mut s = Session::open(r).unwrap();
        let before = std::fs::read(r.join("blocks/top/components/r3.json")).unwrap();
        let fix = crate::proto::Resolution {
            conflict: "blocks/top/components/r3.json#/pins/1".to_owned(),
            choice: "repair".to_owned(),
            value: None,
            repair: Some("restore".to_owned()),
        };
        let e = crate::validate::resolve(&mut s, &[fix], &BTreeMap::new()).unwrap_err();
        assert_eq!(e.code, Code::NetNameDuplicate, "{}", e.message);
        assert!(
            !r.join("blocks/top/nets/sda.json").exists(),
            "nothing written"
        );
        assert_eq!(
            std::fs::read(r.join("blocks/top/components/r3.json")).unwrap(),
            before
        );
    }

    #[test]
    fn collided_objects_and_where_occurrences_lead() {
        assert_eq!(
            collided("blocks/top/components/tp4.json"),
            Some(Collided::Component {
                block: "top".into(),
                id: "tp4".into()
            })
        );
        assert_eq!(
            collided("blocks/top/nets/spare.json"),
            Some(Collided::Net {
                block: "top".into(),
                id: "spare".into()
            })
        );
        assert_eq!(
            collided("rails/gnd.json"),
            Some(Collided::Rail { id: "gnd".into() })
        );
        assert_eq!(
            collided("boards/main/placements/ch_a.u1.json"),
            Some(Collided::Placement {
                board: "main".into(),
                occurrence: "ch_a/u1".into()
            })
        );
        assert_eq!(collided("blocks/top/instances/ch_a.json"), None);
        assert_eq!(collided("library/symbols/x.json"), None);
        // The test design: root `top`, instances ch_a and ch_b of `s`.
        let files: Files = crate::design::tests::files()
            .into_iter()
            .map(|(p, b)| (p, b.into()))
            .collect();
        let at = |p: &str| occurrence_blocks(&files, p).into_iter().collect::<Vec<_>>();
        assert_eq!(at("r1"), ["top"]);
        assert_eq!(at("ch_a/u1"), ["s"]);
        assert_eq!(at("nope/u1"), Vec::<String>::new());
    }

    /// Any merge, then whole-file records as the driver writes them for
    /// what both sides added under one ID: `(path, ours, theirs)`.
    fn collisions(r: &Path, list: &[(&str, Value, Value)]) {
        crate::validate::tests::erc_conflict(r);
        library_in(r);
        for (path, ours, theirs) in list {
            let mut rec = ours.clone();
            rec["conflicts"] =
                json!({"": {"kind": "id_collision", "ours": ours, "theirs": theirs}});
            crate::source::write_atomic(&r.join(path), crate::canonical::to_string(&rec)).unwrap();
        }
    }

    fn tp(refdes: &str, net: &str) -> Value {
        json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"},
               "refdes": refdes, "pins": {"1": net}})
    }

    fn place(x: i64) -> Value {
        json!({"kind": "ryueda.placement", "format": 1, "at": [x, 10_000_000], "rotation_mdeg": 0})
    }

    #[test]
    fn a_component_both_sides_added_offers_keep_both_with_its_placement() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        crate::project::tests::design_in(r);
        collisions(
            r,
            &[
                (
                    "blocks/top/components/tp4.json",
                    tp("TP4", "sda"),
                    tp("TP5", "sda"),
                ),
                (
                    "boards/main/placements/tp4.json",
                    place(1_000_000),
                    place(2_000_000),
                ),
                (
                    "blocks/top/nets/spare.json",
                    json!({"kind": "ryueda.net", "format": 1, "name": "SPARE2"}),
                    json!({"kind": "ryueda.net", "format": 1, "name": "SPARE1"}),
                ),
            ],
        );
        let mut s = Session::open(r).unwrap();
        let v = crate::validate::status(&mut s).unwrap();
        let item = |id: &str| -> Value {
            v["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id}: {v}"))
        };
        let c = item("blocks/top/components/tp4.json#");
        assert_eq!(c["repairs"][0]["id"], "keep_both", "{c}");
        assert_eq!(c["repairs"][0]["to"], "tp4-2");
        let both = json!([
            "blocks/top/components/tp4.json#",
            "boards/main/placements/tp4.json#"
        ]);
        assert_eq!(c["with"], both);
        let p = item("boards/main/placements/tp4.json#");
        assert_eq!(p["repairs"][0]["id"], "keep_both");
        assert_eq!(p["repairs"][0]["to"], "tp4-2");
        assert_eq!(p["repairs"][0]["occurrence"], "tp4-2");
        assert_eq!(p["with"], both);
        assert_eq!(p["concerns"]["board"], "main");
        let n = item("blocks/top/nets/spare.json#");
        assert_eq!(n["repairs"][0]["to"], "spare-2");
        assert!(n.get("with").is_none(), "{n}");
    }

    #[test]
    fn each_kind_of_reference_follows_a_new_id() {
        let files: Files = crate::design::tests::files()
            .into_iter()
            .map(|(p, b)| (p, b.into()))
            .collect();
        let comp = Renamed::Component {
            block: "top".into(),
            old: "r1".into(),
            to: "r1-2".into(),
        };
        let net = Renamed::Net {
            block: "top".into(),
            old: "sda".into(),
            to: "sda-2".into(),
        };
        let rail = Renamed::Rail {
            old: "gnd".into(),
            to: "gnd-2".into(),
        };
        // A layout's keys, a unit's kept.
        let mut l = json!({"placed": {"r1": {}, "r1:2": {}, "c1": {}, "r10": {}}, "text": {"r1": {}},
                           "before": {"i1": {"r1": {}}},
                           "labels": {"sda": []}, "routes": {"sda": {}}});
        assert!(follow(&mut l, "blocks/top/layout.json", &comp, &files));
        assert_eq!(
            l["placed"],
            json!({"r1-2": {}, "r1-2:2": {}, "c1": {}, "r10": {}})
        );
        assert_eq!(l["text"], json!({"r1-2": {}}));
        assert_eq!(l["before"], json!({"i1": {"r1-2": {}}}));
        assert!(follow(&mut l, "blocks/top/layout.json", &net, &files));
        assert_eq!(
            (l["labels"].clone(), l["routes"].clone()),
            (json!({"sda-2": []}), json!({"sda-2": {}}))
        );
        // Pins and ports on a net or a rail.
        let mut c = json!({"pins": {"1": "sda", "2": {"rail": "gnd"}, "3": {"port": "sda"}}});
        assert!(follow(
            &mut c,
            "blocks/top/components/r9.json",
            &net,
            &files
        ));
        assert!(follow(
            &mut c,
            "blocks/top/components/r9.json",
            &rail,
            &files
        ));
        assert_eq!(
            c["pins"],
            json!({"1": "sda-2", "2": {"rail": "gnd-2"}, "3": {"port": "sda"}})
        );
        let mut other = json!({"pins": {"1": "sda"}});
        assert!(
            !follow(&mut other, "blocks/s/components/u9.json", &net, &files),
            "another block's net"
        );
        // Instance overrides by occurrence path; ports.
        let mut i = json!({"of": "s", "ports": {"sda": "sda"}, "overrides": {"u1": "U7"}});
        let u1 = Renamed::Component {
            block: "s".into(),
            old: "u1".into(),
            to: "u1-2".into(),
        };
        assert!(follow(
            &mut i,
            "blocks/top/instances/ch_a.json",
            &u1,
            &files
        ));
        assert_eq!(i["overrides"], json!({"u1-2": "U7"}));
        assert!(follow(
            &mut i,
            "blocks/top/instances/ch_a.json",
            &net,
            &files
        ));
        assert_eq!(i["ports"], json!({"sda": "sda-2"}));
        // Buses and pairs.
        let mut b = json!({"buses": {"i2c": {"name": "I2C", "nets": ["sda", "scl"]}}});
        assert!(follow(&mut b, "blocks/top/block.json", &net, &files));
        assert_eq!(b["buses"]["i2c"]["nets"], json!(["sda-2", "scl"]));
        let mut n = json!({"name": "SDA_N", "pair": {"with": "sda", "polarity": "negative"}});
        assert!(follow(&mut n, "blocks/top/nets/sdan.json", &net, &files));
        assert_eq!(n["pair"]["with"], "sda-2");
        // Board copper: a root net, an instance's net, a rail.
        let mut t = json!({"net": "sda"});
        assert!(follow(&mut t, "boards/main/tracks/t1.json", &net, &files));
        assert_eq!(t["net"], "sda-2");
        let mut t = json!({"net": "ch_a/sda"});
        assert!(
            !follow(&mut t, "boards/main/tracks/t2.json", &net, &files),
            "s's sda, not top's"
        );
        let mut v = json!({"net": "rail:gnd"});
        assert!(follow(&mut v, "boards/main/vias/v1.json", &rail, &files));
        assert_eq!(v["net"], "rail:gnd-2");
        // Review references.
        let mut rv = json!({"findings": {"f1": {"refs": ["top/r1", "top/r1/2", "top/r10"]}}});
        assert!(follow(&mut rv, "review/x.json", &comp, &files));
        assert_eq!(
            rv["findings"]["f1"]["refs"],
            json!(["top/r1-2", "top/r1-2/2", "top/r10"])
        );
    }

    #[test]
    fn only_what_theirs_alone_wrote_follows() {
        let f = |s: &str| -> Files {
            [("a.json".to_owned(), s.as_bytes().to_vec().into())]
                .into_iter()
                .collect()
        };
        let sides = Sides {
            base: f("0"),
            ours: f("0"),
            theirs: f("1"),
        };
        assert!(theirs_alone(&sides, &f("1"), "a.json"));
        assert!(
            !theirs_alone(&sides, &f("2"), "a.json"),
            "the merge changed it"
        );
        let both = Sides {
            base: f("0"),
            ours: f("2"),
            theirs: f("1"),
        };
        assert!(
            !theirs_alone(&both, &f("1"), "a.json"),
            "ours changed it too"
        );
    }

    fn keep(id: &str, choice: &str, repair: Option<&str>) -> crate::proto::Resolution {
        crate::proto::Resolution {
            conflict: id.to_owned(),
            choice: choice.to_owned(),
            value: None,
            repair: repair.map(str::to_owned),
        }
    }

    #[test]
    fn keep_both_writes_theirs_under_the_new_id() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        crate::project::tests::design_in(r);
        // Both sides took TP4; theirs' differs in its value.
        let mut theirs = tp("TP4", "sda");
        theirs["value"] = json!("1k");
        collisions(
            r,
            &[("blocks/top/components/tp4.json", tp("TP4", "sda"), theirs)],
        );
        let mut s = Session::open(r).unwrap();
        crate::validate::resolve(
            &mut s,
            &[keep(
                "blocks/top/components/tp4.json#",
                "repair",
                Some("keep_both"),
            )],
            &BTreeMap::new(),
        )
        .unwrap();
        let read = |p: &str| -> Value {
            serde_json::from_slice(&std::fs::read(r.join(p)).unwrap()).unwrap()
        };
        assert_eq!(read("blocks/top/components/tp4.json"), tp("TP4", "sda"));
        let kept = read("blocks/top/components/tp4-2.json");
        assert_eq!(kept["value"], "1k");
        assert_eq!(kept["refdes"], "TP1", "the next free designator");
    }

    /// The test design merged with each `(path, ours, theirs)` added on
    /// both sides, so the sides hold them, then whole-file records over
    /// them as the driver writes them.
    fn both_added(r: &Path, list: &[(&str, Value, Value)]) {
        let git = |a: &[&str]| crate::git::tests::git(r, a);
        git(&["init", "-q"]);
        manifest(r, ProjectKind::Design, &[]);
        library_in(r);
        design_in(r);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        let side = |theirs: bool| {
            let files: Vec<(&str, Option<Value>)> = list
                .iter()
                .map(|x| (x.0, Some(if theirs { &x.2 } else { &x.1 }.clone())))
                .collect();
            put(r, &files);
            git(&["add", "-A"]);
        };
        git(&["checkout", "-q", "-b", "other"]);
        side(true);
        git(&["commit", "-q", "-m", "theirs"]);
        git(&["checkout", "-q", "main"]);
        side(false);
        git(&["commit", "-q", "-m", "ours"]);
        let out = crate::git::tests::git_command()
            .current_dir(r)
            .args(["merge", "-q", "other"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        for (path, ours, theirs) in list {
            let mut rec = ours.clone();
            rec["conflicts"] =
                json!({"": {"kind": "id_collision", "ours": ours, "theirs": theirs}});
            crate::source::write_atomic(&r.join(path), crate::canonical::to_string(&rec)).unwrap();
        }
    }

    #[test]
    fn a_kept_component_follows_its_kept_net_in_either_order() {
        let comp = "blocks/top/components/tp4.json#";
        let net = "blocks/top/nets/spare.json#";
        // Both orders in one batch, and each in two batches.
        let batches: [&[&[&str]]; 4] = [
            &[&[comp, net]],
            &[&[net, comp]],
            &[&[comp], &[net]],
            &[&[net], &[comp]],
        ];
        for order in batches {
            let dir = tempfile::tempdir().unwrap();
            let r = dir.path();
            both_added(
                r,
                &[
                    (
                        "blocks/top/components/tp4.json",
                        tp("TP4", "spare"),
                        tp("TP5", "spare"),
                    ),
                    (
                        "blocks/top/nets/spare.json",
                        json!({"kind": "ryueda.net", "format": 1, "name": "SPARE2"}),
                        json!({"kind": "ryueda.net", "format": 1, "name": "SPARE1"}),
                    ),
                ],
            );
            for batch in order {
                let mut s = Session::open(r).unwrap();
                let keeps: Vec<_> = batch
                    .iter()
                    .map(|id| keep(id, "repair", Some("keep_both")))
                    .collect();
                crate::validate::resolve(&mut s, &keeps, &BTreeMap::new())
                    .unwrap_or_else(|e| panic!("{order:?}: {e}"));
            }
            let read = |p: &str| -> Value {
                serde_json::from_slice(&std::fs::read(r.join(p)).unwrap()).unwrap()
            };
            assert_eq!(
                read("blocks/top/components/tp4.json")["pins"],
                json!({"1": "spare"}),
                "ours' part stays on ours' net: {order:?}"
            );
            assert_eq!(
                read("blocks/top/components/tp4-2.json")["pins"],
                json!({"1": "spare-2"}),
                "theirs' part follows theirs' net: {order:?}"
            );
            assert_eq!(read("blocks/top/nets/spare-2.json")["name"], "SPARE1");
        }
    }

    #[test]
    fn keep_both_partners_take_one_choice() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        crate::project::tests::design_in(r);
        collisions(
            r,
            &[
                (
                    "blocks/top/components/tp4.json",
                    tp("TP4", "nc"),
                    tp("TP5", "nc"),
                ),
                (
                    "boards/main/placements/tp4.json",
                    place(10_000_000),
                    place(20_000_000),
                ),
            ],
        );
        put(
            r,
            &[(
                "boards/main/board.json",
                Some(
                    json!({"kind": "ryueda.board", "format": 1, "name": "Main", "design": "d",
                    "preset": "jlc-2l", "outline": {"start": [0, 0], "edges": [
                        {"type": "line", "to": [30_000_000, 0]},
                        {"type": "line", "to": [30_000_000, 20_000_000]},
                        {"type": "line", "to": [0, 20_000_000]},
                        {"type": "line", "to": [0, 0]}]}}),
                ),
            )],
        );
        let mut s = Session::open(r).unwrap();
        let e = crate::validate::resolve(
            &mut s,
            &[
                keep(
                    "blocks/top/components/tp4.json#",
                    "repair",
                    Some("keep_both"),
                ),
                keep("boards/main/placements/tp4.json#", "ours", None),
            ],
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{}", e.message);
        assert!(
            e.message.contains("boards/main/placements/tp4.json#"),
            "{}",
            e.message
        );
        // Asked for one, both are settled.
        let out = crate::validate::resolve(
            &mut s,
            &[keep(
                "blocks/top/components/tp4.json#",
                "repair",
                Some("keep_both"),
            )],
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(
            out["resolved"],
            json!([
                "blocks/top/components/tp4.json#",
                "boards/main/placements/tp4.json#"
            ])
        );
        assert!(r.join("boards/main/placements/tp4-2.json").exists());
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    fn node() -> impl Strategy<Value = Value> {
        prop_oneof![
            (0u8..4).prop_map(|n| json!(format!("n{n}"))),
            (0u8..3).prop_map(|n| json!({"rail": format!("r{n}")})),
            Just(json!("nc")),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn follow_moves_only_the_old_id(
            pins in proptest::collection::btree_map(1u8..6, node(), 0..5),
            old in 0u8..4,
        ) {
            let files = Files::new();
            let comp = json!({"kind": "ryueda.component", "format": 1,
                "pins": pins.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<serde_json::Map<_, _>>()});
            let old = format!("n{old}");
            let what = Renamed::Net { block: "top".into(), old: old.clone(), to: format!("{old}-2") };
            let mut v = comp.clone();
            let hit = follow(&mut v, "blocks/top/components/c.json", &what, &files);
            for (k, was) in comp["pins"].as_object().unwrap() {
                let now = &v["pins"][k];
                if was == &json!(old) {
                    prop_assert_eq!(now, &json!(format!("{old}-2")));
                } else {
                    prop_assert_eq!(now, was);
                }
            }
            prop_assert_eq!(hit, comp != v);
            // Renamed to itself, nothing changes.
            let same = Renamed::Net { block: "top".into(), old: old.clone(), to: old.clone() };
            let mut w = comp.clone();
            follow(&mut w, "blocks/top/components/c.json", &same, &files);
            prop_assert_eq!(w, comp.clone());
            // Another block's component never follows.
            let mut x = comp.clone();
            prop_assert!(!follow(&mut x, "blocks/other/components/c.json", &what, &files));
        }
    }
}
