//! `diff` (design 518, plan 4.B): what changed between two revisions of a
//! project, as values. Files are compared as JSON, as written, so a file
//! that doesn't read shows as `invalid` and broken values show as they
//! are (ryucad's rule); each side's loaded project resolves names (a
//! pin's net, a component's designator). Every entry of a block carries
//! its file and its reference path ([`crate::schem::ref_path`]):
//! `<block>/<component>`, `<block>/<net>`, `<block>/port:<id>`,
//! `<block>/instance:<id>`, the paths stage 3's scene keys its items by.

use crate::conn::{BLOCKS, Node};
use crate::design::Part;
use crate::error::Result;
use crate::id::Id;
use crate::netlist::{Netlist, flatten};
use crate::project::{ERC, LINT, MANIFEST, PARTS, Project, STYLE};
use ryu_session::fresh::Files;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// One side of a diff: the revision as asked (`working` for the files on
/// disk), the commit it named (none for the working files), its files as
/// written and the project read from them.
pub struct Side<'a> {
    pub rev: &'a str,
    pub commit: Option<&'a str>,
    pub files: &'a Files,
    pub project: &'a Project,
}

impl Side<'_> {
    /// `{rev, commit}`, as an answer names a side.
    pub fn to_json(&self) -> Value {
        json!({"rev": self.rev, "commit": self.commit})
    }
}

/// What `diff` lists besides the structure.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Only this design's netlist.
    pub design: Option<String>,
    /// Only this block (by ID).
    pub block: Option<String>,
    /// Each design flattened and compared (`--netlist`).
    pub netlist: bool,
    /// Each block's layout by key (`--layout`), not only its counts.
    pub layout: bool,
    /// Each library object by member (`--library`), not only counts.
    pub library: bool,
    /// What is the same too.
    pub all: bool,
    /// Each design's sheets that changed (`--netlist` from the CLI and
    /// the protocol; `check --against` leaves it off).
    pub sheets: bool,
    /// Each board's objects by key (`--boards`), not only their counts
    /// (plan 14.B).
    pub boards: bool,
    /// Only this board (by ID or name), its objects listed.
    pub board: Option<String>,
    /// Each board's DRC on both sides (`--drc`).
    pub drc: bool,
    /// With `drc`, the layers each board's change shows on (`layers`:
    /// from the CLI and the protocol; `check --against` leaves it off).
    pub layers: bool,
}

/// A file's JSON, or `None` when it is missing or doesn't parse.
pub(crate) fn json_at(files: &Files, path: &str) -> Option<Value> {
    let text = std::str::from_utf8(files.get(path)?).ok()?;
    crate::canonical::parse(text).ok()
}

/// `added`, `removed`, `changed` or `same`, for something on either side.
pub(crate) fn status(from: bool, to: bool, changed: bool) -> &'static str {
    match (from, to) {
        (false, true) => "added",
        (true, false) => "removed",
        _ if changed => "changed",
        _ => "same",
    }
}

/// A key as a JSON pointer's segment.
fn escape(k: &str) -> String {
    k.replace('~', "~0").replace('/', "~1")
}

/// Every leaf that differs between `a` and `b`, by JSON pointer: objects
/// by key, anything else (arrays included) as one value. A side the leaf
/// is missing from is left out.
pub(crate) fn changes(at: &str, a: Option<&Value>, b: Option<&Value>, out: &mut Vec<Value>) {
    match (a, b) {
        (Some(Value::Object(x)), Some(Value::Object(y))) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                changes(&format!("{at}/{}", escape(k)), x.get(k), y.get(k), out);
            }
        }
        (a, b) if a == b => {}
        (a, b) => {
            let mut c = json!({ "at": at });
            if let Some(a) = a {
                c["from"] = a.clone();
            }
            if let Some(b) = b {
                c["to"] = b.clone();
            }
            if let (Some(a), Some(b)) = (a, b)
                && let Some(note) = ryu_doc::address::credential_changed(at, a, b)
            {
                c["note"] = json!(note);
            }
            out.push(c);
        }
    }
}

/// One file on both sides: `added`, `removed`, `changed` with its
/// `changes`, `same` (with `rewritten` when only its bytes differ), or
/// `invalid` when it is there but doesn't parse (`invalid` names the
/// sides).
pub(crate) fn file(from: &Files, to: &Files, path: &str) -> Value {
    let (ba, bb) = (from.get(path), to.get(path));
    let (ja, jb) = (json_at(from, path), json_at(to, path));
    let mut v = json!({"file": path, "status": status(ba.is_some(), bb.is_some(), ba != bb)});
    let bad: Vec<&str> = [
        ("from", ba.is_some() && ja.is_none()),
        ("to", bb.is_some() && jb.is_none()),
    ]
    .into_iter()
    .filter_map(|(s, b)| b.then_some(s))
    .collect();
    if !bad.is_empty() {
        v["status"] = json!("invalid");
        v["invalid"] = json!(bad);
        return v;
    }
    if ba.is_some() && bb.is_some() && ba != bb {
        let mut c = Vec::new();
        changes("", ja.as_ref(), jb.as_ref(), &mut c);
        if c.is_empty() {
            v["status"] = json!("same");
            v["rewritten"] = json!(true);
        } else {
            v["changes"] = json!(c);
        }
    }
    v
}

/// The IDs (file stems) of the `.json` files directly in `dir` on either
/// side, sorted.
pub(crate) fn ids_in(from: &Files, to: &Files, dir: &str) -> BTreeSet<String> {
    let prefix = format!("{dir}/");
    from.keys()
        .chain(to.keys())
        .filter_map(|p| p.strip_prefix(&prefix))
        .filter(|rest| !rest.contains('/'))
        .filter_map(|rest| rest.strip_suffix(".json"))
        .map(str::to_owned)
        .collect()
}

/// A file's `name`, from the newer side where it reads.
fn name_of(from: &Files, to: &Files, path: &str) -> Option<String> {
    [json_at(to, path), json_at(from, path)]
        .into_iter()
        .flatten()
        .find_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned))
}

/// Each file of `dir` (`designs`, `rails`, `classes`) by ID, with its
/// name; the same left out unless `all`.
pub(crate) fn folder(from: &Files, to: &Files, dir: &str, all: bool) -> Vec<Value> {
    ids_in(from, to, dir)
        .into_iter()
        .filter_map(|id| {
            let path = format!("{dir}/{id}.json");
            let mut e = file(from, to, &path);
            if e["status"] == "same" && !all {
                return None;
            }
            e["id"] = json!(id);
            if let Some(n) = name_of(from, to, &path) {
                e["name"] = json!(n);
            }
            Some(e)
        })
        .collect()
}

/// The root files and the project's folders: `manifest`, `erc`, `lint`,
/// `parts`, `style` (each its file's entry, left out when the same unless
/// `all`), `designs`, `rails` and `classes`.
pub(crate) fn root(from: &Files, to: &Files, all: bool, out: &mut Map<String, Value>) {
    for (key, path) in [
        ("manifest", MANIFEST),
        ("erc", ERC),
        ("lint", LINT),
        ("parts", PARTS),
        ("style", STYLE),
    ] {
        let e = file(from, to, path);
        if e["status"] != "same" || all {
            out.insert(key.into(), e);
        }
    }
    for dir in [
        crate::conn::DESIGNS,
        crate::conn::RAILS,
        crate::conn::CLASSES,
    ] {
        out.insert(dir.into(), json!(folder(from, to, dir, all)));
    }
}

/// `diff` of `from` and `to`: the root files and folders, each block
/// (Task 2), its layout (Task 3), the library (Task 5) and with
/// `opts.netlist` each design's netlist (Task 4).
pub fn diff(from: &Side, to: &Side, opts: &Options) -> Result<Value> {
    diff_with(from, to, opts, &Default::default())
}

/// [`diff`], each board's DRC on each side as `checks` hold it (plan
/// 14.B: [`between`] checks them through the session).
pub fn diff_with(
    from: &Side,
    to: &Side,
    opts: &Options,
    checks: &crate::board::diff::Checks,
) -> Result<Value> {
    let mut out = Map::new();
    out.insert("from".into(), from.to_json());
    out.insert("to".into(), to.to_json());
    root(from.files, to.files, opts.all, &mut out);
    out.insert("blocks".into(), json!(blocks(from, to, opts)));
    out.insert(
        "library".into(),
        library(
            from.files,
            to.files,
            &libraries(from, to),
            opts.library,
            opts.all,
        ),
    );
    if let Some(b) = crate::board::diff::section(from, to, opts, checks) {
        out.insert("boards".into(), b);
    }
    if let Some(p) = crate::board::diff::presets(from.files, to.files, opts.all) {
        out.insert("presets".into(), p);
    }
    // Testbenches (design 1144): listed as presets are, when any differ.
    let sims = folder(from.files, to.files, crate::sim::bench::SIMS, opts.all);
    if !sims.is_empty() {
        out.insert("sims".into(), json!(sims));
    }
    // Design review's files (12.F): reviews and checklists, likewise.
    let reviews = folder(
        from.files,
        to.files,
        crate::dreview::record::REVIEW,
        opts.all,
    );
    if !reviews.is_empty() {
        out.insert("reviews".into(), json!(reviews));
    }
    let checklists = folder(
        from.files,
        to.files,
        &crate::dreview::checklist::folder(),
        opts.all,
    );
    if !checklists.is_empty() {
        out.insert("checklists".into(), json!(checklists));
    }
    // Comments (ryueda 19.A), likewise.
    let comments = folder(from.files, to.files, crate::comment::COMMENTS, opts.all);
    if !comments.is_empty() {
        out.insert("comments".into(), json!(comments));
    }
    if opts.netlist {
        out.insert("netlist".into(), json!(netlist(from, to, opts)?));
    }
    if opts.sheets {
        out.insert("sheets".into(), json!(sheets(from, to, opts)?));
    }
    Ok(Value::Object(out))
}
/// What a pin or an instance's port connects to, named on one side:
/// `SDA` (a net of the block), `rail GND`, `port SDA`, `nc`, `—` when
/// left unconnected; the raw value when it doesn't read.
fn node_text(p: &Project, block: &Id, v: Option<&Value>) -> String {
    let Some(v) = v else {
        return "—".into();
    };
    match serde_json::from_value::<Node>(v.clone()) {
        Ok(n) => crate::write::node_name(p, block, &n),
        Err(_) => v.to_string(),
    }
}

/// `field`'s members (`pins`, `ports`) whose node differs, by key, as
/// `<what> <key>: <from> → <to>` in each side's names.
fn nodes(
    from: &Side,
    to: &Side,
    block: &Id,
    a: &Option<Value>,
    b: &Option<Value>,
    field: &str,
    what: &str,
) -> Vec<Value> {
    let get = |v: &Option<Value>| {
        v.as_ref()
            .and_then(|v| v.get(field))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let (x, y) = (get(a), get(b));
    let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    keys.into_iter()
        .filter(|k| x.get(*k) != y.get(*k))
        .map(|k| {
            json!(format!(
                "{what} {k}: {} → {}",
                node_text(from.project, block, x.get(k)),
                node_text(to.project, block, y.get(k))
            ))
        })
        .collect()
}

/// One object of block `block` (a component, net or instance) on both
/// sides, with its reference path and name; `None` when the same unless
/// `all`.
fn object(from: &Side, to: &Side, block: &Id, part: Part, id: &str, all: bool) -> Option<Value> {
    let path = format!("{BLOCKS}/{block}/{}/{id}.json", part.folder());
    let mut e = file(from.files, to.files, &path);
    if e["status"] == "same" && !all {
        return None;
    }
    let key = match part {
        Part::Instance => format!("instance:{id}"),
        _ => id.to_owned(),
    };
    e["id"] = json!(id);
    e["ref"] = json!(crate::schem::ref_path(block, &key));
    let (a, b) = (json_at(from.files, &path), json_at(to.files, &path));
    let field = |f: &str| {
        [&b, &a]
            .into_iter()
            .find_map(|v| v.as_ref()?.get(f)?.as_str().map(str::to_owned))
    };
    match part {
        Part::Component => {
            if let Some(r) = field("refdes") {
                e["name"] = json!(r);
            }
            let pins = nodes(from, to, block, &a, &b, "pins", "pin");
            if !pins.is_empty() {
                e["pins"] = json!(pins);
            }
        }
        Part::Net => {
            if let Some(n) = field("name") {
                e["name"] = json!(n);
            }
        }
        Part::Instance => {
            let ports = nodes(from, to, block, &a, &b, "ports", "port");
            if !ports.is_empty() {
                e["ports"] = json!(ports);
            }
        }
    }
    Some(e)
}

/// `block.json`'s `ports` or `buses` by ID, each `<block>/<kind>:<id>`.
fn members(
    block: &Id,
    a: &Option<Value>,
    b: &Option<Value>,
    field: &str,
    kind: &str,
    all: bool,
) -> Vec<Value> {
    let get = |v: &Option<Value>| {
        v.as_ref()
            .and_then(|v| v.get(field))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let (x, y) = (get(a), get(b));
    let ids: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    ids.into_iter()
        .filter_map(|id| {
            let (p, q) = (x.get(id), y.get(id));
            let st = status(p.is_some(), q.is_some(), p != q);
            if st == "same" && !all {
                return None;
            }
            let mut e = json!({"id": id, "ref": format!("{block}/{kind}:{id}"), "status": st});
            if let Some(n) = q.or(p).and_then(|v| v.get("name")).and_then(Value::as_str) {
                e["name"] = json!(n);
            }
            if st == "changed" {
                let mut c = Vec::new();
                changes("", p, q, &mut c);
                e["changes"] = json!(c);
            }
            Some(e)
        })
        .collect()
}

/// A block's layout, as its file reads on each side: `status`, the
/// counts by change and the instructions added and dropped, and with
/// `opts.layout` each key that differs (`<section>/<key>`, its reference
/// path and sheet) and the instructions as text.
fn layout(from: &Side, to: &Side, block: &Id, opts: &Options) -> Value {
    use ryusch::diff::Change;
    fn get<'a>(s: &Side<'a>, block: &Id) -> Option<&'a Result<ryusch::layout::Layout>> {
        s.project.conn.blocks.get(block)?.layout.as_ref()
    }
    let (a, b) = (get(from, block), get(to, block));
    let empty = ryusch::layout::Layout::default();
    let (la, lb) = match (a, b) {
        (None, None) => return json!({"status": "same"}),
        (Some(Err(_)), _) | (_, Some(Err(_))) => {
            let bad: Vec<&str> = [
                ("from", matches!(a, Some(Err(_)))),
                ("to", matches!(b, Some(Err(_)))),
            ]
            .into_iter()
            .filter_map(|(s, x)| x.then_some(s))
            .collect();
            return json!({"status": "invalid", "invalid": bad});
        }
        (a, b) => (
            a.and_then(|x| x.as_ref().ok()).unwrap_or(&empty),
            b.and_then(|x| x.as_ref().ok()).unwrap_or(&empty),
        ),
    };
    let entries = ryusch::diff::layouts(la, lb);
    let (added, dropped) = ryusch::diff::instructions(la, lb);
    let count = |c: Change| entries.iter().filter(|e| e.change == c).count();
    let st = status(
        a.is_some(),
        b.is_some(),
        !entries.is_empty() || !added.is_empty() || !dropped.is_empty(),
    );
    let mut v = json!({
        "status": st,
        "counts": {
            "added": count(Change::Added),
            "removed": count(Change::Removed),
            "changed": count(Change::Changed),
            "moved": count(Change::Moved),
            "instructions": {"added": added.len(), "dropped": dropped.len()},
        },
    });
    if opts.layout {
        v["changes"] = entries
            .iter()
            .map(|e| {
                let mut x = json!(e);
                x["key"] = json!(e.key.to_string());
                if let Some(r) = crate::schem::key_ref(block, &e.key.to_string()) {
                    x["ref"] = json!(r);
                }
                x
            })
            .collect();
        let text = |s: &Side, list: &[(String, ryusch::layout::Instruction)]| -> Vec<Value> {
            let bf = s.project.conn.blocks.get(block);
            let built = bf.and_then(|b| crate::schem::build(s.project, b).ok());
            list.iter()
                .map(|(id, i)| match (bf, &built) {
                    (Some(b), Some(built)) => {
                        let names = crate::vocab::Names {
                            p: s.project,
                            b,
                            built,
                        };
                        json!({"id": id, "text": names.text(i)})
                    }
                    _ => json!({"id": id, "instruction": i}),
                })
                .collect()
        };
        v["instructions"] = json!({"added": text(to, &added), "dropped": text(from, &dropped)});
    }
    v
}

/// The blocks on either side, by ID: every folder under `blocks/`.
fn block_ids(from: &Files, to: &Files) -> BTreeSet<String> {
    let prefix = format!("{BLOCKS}/");
    from.keys()
        .chain(to.keys())
        .filter_map(|p| {
            p.strip_prefix(&prefix)?
                .split_once('/')
                .map(|(b, _)| b.to_owned())
        })
        .collect()
}

/// Each block: `block.json` by pointer (`ports` and `buses` apart, by
/// member), its components, nets and instances by object, and its layout
/// (Task 3). A block that is the same is left out unless `all`.
fn blocks(from: &Side, to: &Side, opts: &Options) -> Vec<Value> {
    let mut out = Vec::new();
    for b in block_ids(from.files, to.files) {
        if opts.block.as_ref().is_some_and(|x| *x != b) {
            continue;
        }
        let Ok(id) = Id::parse(&b, "block") else {
            continue;
        };
        let path = crate::design::block_path(&id);
        let mut e = file(from.files, to.files, &path);
        let (a, z) = (json_at(from.files, &path), json_at(to.files, &path));
        let prefix = format!("{BLOCKS}/{b}/");
        let here = |f: &Files| f.keys().any(|p| p.starts_with(&prefix));
        let (was, is) = (here(from.files), here(to.files));
        e["block"] = json!(b);
        e["ref"] = json!(b);
        if let Some(n) = name_of(from.files, to.files, &path) {
            e["name"] = json!(n);
        }
        let mut any = e["status"] != "same";
        for (key, part) in [
            ("components", Part::Component),
            ("nets", Part::Net),
            ("instances", Part::Instance),
        ] {
            let dir = format!("{BLOCKS}/{b}/{}", part.folder());
            let list: Vec<Value> = ids_in(from.files, to.files, &dir)
                .iter()
                .filter_map(|o| object(from, to, &id, part, o, opts.all))
                .collect();
            any |= list.iter().any(|x| x["status"] != "same");
            e[key] = json!(list);
        }
        for (key, kind) in [("ports", "port"), ("buses", "bus")] {
            let list = members(&id, &a, &z, key, kind, opts.all);
            any |= list.iter().any(|x| x["status"] != "same");
            e[key] = json!(list);
        }
        let l = layout(from, to, &id, opts);
        any |= l["status"] != "same";
        e["layout"] = l;
        // The block's file's own changes, less the members listed above.
        if let Some(Value::Array(c)) = e.get_mut("changes") {
            c.retain(|x| {
                let at = x["at"].as_str().unwrap_or_default();
                !at.starts_with("/ports") && !at.starts_with("/buses")
            });
        }
        if e["status"] != "invalid" {
            e["status"] = json!(status(was, is, any));
        }
        if e["status"] == "same" && !opts.all {
            continue;
        }
        out.push(e);
    }
    out
}

/// Occurrences by reference: `added`, `removed`, and `changed` with their
/// `refdes`, `value` and `footprint` changes.
fn occurrences(a: Option<&Netlist>, b: Option<&Netlist>) -> Vec<Value> {
    fn by(n: Option<&Netlist>) -> BTreeMap<String, &crate::netlist::Occurrence> {
        n.map(|n| {
            n.occurrences
                .iter()
                .map(|o| (o.reference.clone(), o))
                .collect()
        })
        .unwrap_or_default()
    }
    let (x, y) = (by(a), by(b));
    let refs: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    let mut out = Vec::new();
    for r in refs {
        match (x.get(r), y.get(r)) {
            (None, Some(o)) => out.push(
                json!({"occurrence": r, "status": "added", "refdes": o.refdes, "value": o.value}),
            ),
            (Some(o), None) => out.push(
                json!({"occurrence": r, "status": "removed", "refdes": o.refdes, "value": o.value}),
            ),
            (Some(p), Some(q)) => {
                let mut c = Map::new();
                for (k, f, t) in [
                    ("refdes", &p.refdes, &q.refdes),
                    ("value", &p.value, &q.value),
                    ("footprint", &p.footprint, &q.footprint),
                ] {
                    if f != t {
                        c.insert(k.into(), json!({"from": f, "to": t}));
                    }
                }
                if !c.is_empty() {
                    out.push(json!({"occurrence": r, "status": "changed", "refdes": q.refdes, "changes": c}));
                }
            }
            (None, None) => {}
        }
    }
    out
}

/// Nets by their highest node: `added`, `removed`, and `changed` when
/// renamed or when pins `joined` or `left` them.
fn nets(a: Option<&Netlist>, b: Option<&Netlist>) -> Vec<Value> {
    let by = |n: Option<&Netlist>| -> BTreeMap<String, (String, BTreeSet<String>)> {
        let Some(n) = n else {
            return BTreeMap::new();
        };
        n.nets
            .iter()
            .map(|f| {
                let pins = f.members.iter().map(|&(c, i)| n.pin_ref(c, i)).collect();
                (f.id.clone(), (f.name.clone(), pins))
            })
            .collect()
    };
    let (x, y) = (by(a), by(b));
    let ids: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    let mut out = Vec::new();
    for id in ids {
        match (x.get(id), y.get(id)) {
            (None, Some((name, pins))) => {
                out.push(json!({"net": id, "status": "added", "name": name, "pins": pins}))
            }
            (Some((name, pins)), None) => {
                out.push(json!({"net": id, "status": "removed", "name": name, "pins": pins}))
            }
            (Some((na, pa)), Some((nb, pb))) => {
                let joined: Vec<&String> = pb.difference(pa).collect();
                let left: Vec<&String> = pa.difference(pb).collect();
                if na == nb && joined.is_empty() && left.is_empty() {
                    continue;
                }
                let mut e = json!({"net": id, "status": "changed", "name": nb});
                if na != nb {
                    e["renamed"] = json!({"from": na, "to": nb});
                }
                if !joined.is_empty() {
                    e["joined"] = json!(joined);
                }
                if !left.is_empty() {
                    e["left"] = json!(left);
                }
                out.push(e);
            }
            (None, None) => {}
        }
    }
    out
}

/// ERC findings that came and went, by finding ID.
fn erc(from: &Side, to: &Side, design: &Id) -> Value {
    let found = |s: &Side| -> BTreeMap<String, crate::erc::Finding> {
        crate::erc::check_design(s.project, design)
            .map(|f| f.into_iter().map(|x| (x.id.clone(), x)).collect())
            .unwrap_or_default()
    };
    let (a, b) = (found(from), found(to));
    let brief = |f: &crate::erc::Finding| json!({"id": f.id, "code": f.code, "severity": f.severity, "message": f.message});
    json!({
        "appeared": b.iter().filter(|(k, _)| !a.contains_key(*k)).map(|(_, f)| brief(f)).collect::<Vec<_>>(),
        "gone": a.iter().filter(|(k, _)| !b.contains_key(*k)).map(|(_, f)| brief(f)).collect::<Vec<_>>(),
    })
}

/// The designs a diff compares: `opts.design` (on either side), else
/// every design of either side.
fn designs(from: &Side, to: &Side, opts: &Options) -> Result<BTreeSet<Id>> {
    Ok(match &opts.design {
        Some(d) => BTreeSet::from([crate::netlist::one_design(to.project, Some(d))
            .or_else(|_| crate::netlist::one_design(from.project, Some(d)))?]),
        None => from
            .project
            .conn
            .designs
            .keys()
            .chain(to.project.conn.designs.keys())
            .cloned()
            .collect(),
    })
}

/// Each design's sheets that changed between the sides (design 667), in
/// design, block and sheet order: what `render --compare` marks on the
/// `to` side's sheet against the `from` side, counted
/// ([`crate::compare::counts`]); a sheet only `to` has is `added`, one
/// only `from` has `removed` (counted nothing). A block that doesn't lay
/// out on a side counts as absent there.
fn sheets(from: &Side, to: &Side, opts: &Options) -> Result<Vec<Value>> {
    use crate::compare::{Counts, counts};
    let mut out = Vec::new();
    for d in designs(from, to, opts)? {
        let ids = |p: &Project| -> BTreeSet<Id> {
            crate::schemcmd::blocks(p, Some(d.as_str()), None)
                .map(|bs| bs.iter().map(|b| b.id.clone()).collect())
                .unwrap_or_default()
        };
        let (was, now) = (ids(from.project), ids(to.project));
        for b in was.union(&now) {
            let entry = |sheet: &str, name: &str, status: &str, c: Counts| {
                json!({"design": d, "block": b, "sheet": sheet, "name": name, "status": status,
                       "added": c.added, "changed": c.changed, "moved": c.moved, "removed": c.removed})
            };
            let laid_then = was
                .contains(b)
                .then(|| crate::compare::laid_then(from.project, b, None))
                .flatten();
            let laid_now = now
                .contains(b)
                .then(|| to.project.conn.blocks.get(b))
                .flatten()
                .and_then(|bf| {
                    crate::schem::lay(to.project, bf, None, &[], ryusch::input::Relayout::None).ok()
                });
            let then_sheets = laid_then.as_ref().map(|t| &t.outcome.layout.sheets);
            if let Some(n) = &laid_now {
                let marks = crate::compare::marks(
                    to.project,
                    n,
                    from.project,
                    laid_then.as_ref(),
                    b,
                    from.rev,
                );
                let empty = ryusch::paint::Marks::default();
                for (sid, s) in &n.outcome.layout.sheets {
                    let fresh = then_sheets.is_none_or(|t| !t.contains_key(sid));
                    let m = marks.get(sid).unwrap_or(&empty);
                    if fresh || !m.is_empty() {
                        let status = if fresh { "added" } else { "changed" };
                        out.push(entry(sid, &s.name, status, counts(m)));
                    }
                }
            }
            for (sid, s) in then_sheets.into_iter().flatten() {
                let kept = laid_now
                    .as_ref()
                    .is_some_and(|n| n.outcome.layout.sheets.contains_key(sid));
                if !kept {
                    out.push(entry(sid, &s.name, "removed", Counts::default()));
                }
            }
        }
    }
    Ok(out)
}

/// `diff --netlist`: each design (or `opts.design`) flattened on both
/// sides and compared. A design that doesn't flatten on a side is
/// `invalid`, with that side's error.
fn netlist(from: &Side, to: &Side, opts: &Options) -> Result<Vec<Value>> {
    let designs = designs(from, to, opts)?;
    let mut out = Vec::new();
    for d in designs {
        let flat = |s: &Side| {
            s.project
                .conn
                .designs
                .contains_key(&d)
                .then(|| flatten(s.project, &d))
        };
        let (a, b) = (flat(from), flat(to));
        let mut v = json!({"design": d, "status": status(a.is_some(), b.is_some(), true)});
        let mut errors = Map::new();
        let mut ok = |side: &str, r: Option<Result<Netlist>>| match r {
            Some(Ok(n)) => Some(n),
            Some(Err(e)) => {
                errors.insert(side.into(), json!(e));
                None
            }
            None => None,
        };
        let (na, nb) = (ok("from", a), ok("to", b));
        if !errors.is_empty() {
            v["status"] = json!("invalid");
            v["errors"] = Value::Object(errors);
            out.push(v);
            continue;
        }
        v["occurrences"] = json!(occurrences(na.as_ref(), nb.as_ref()));
        v["nets"] = json!(nets(na.as_ref(), nb.as_ref()));
        v["erc"] = erc(from, to, &d);
        let quiet = v["occurrences"] == json!([])
            && v["nets"] == json!([])
            && v["erc"]["appeared"] == json!([])
            && v["erc"]["gone"] == json!([]);
        if v["status"] == "changed" && quiet {
            v["status"] = json!("same");
        }
        if v["status"] != "same" || opts.all {
            out.push(v);
        }
    }
    Ok(out)
}

/// A library file's object-valued members (`pins`, `graphics`, `pads`,
/// `keepouts`, a library component's `footprints` when an object), each
/// member by key; the rest by pointer.
fn by_member(a: Option<&Value>, b: Option<&Value>) -> (Map<String, Value>, Vec<Value>) {
    let empty = Map::new();
    let (x, y) = (
        a.and_then(Value::as_object).unwrap_or(&empty),
        b.and_then(Value::as_object).unwrap_or(&empty),
    );
    let mut members = Map::new();
    let mut rest = Vec::new();
    let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    for k in keys {
        let (p, q) = (x.get(k), y.get(k));
        let objects = |v: Option<&Value>| {
            v.is_none_or(|v| {
                v.as_object()
                    .is_some_and(|o| o.values().all(Value::is_object))
            })
        };
        if ["pins", "graphics", "pads", "keepouts"].contains(&k.as_str())
            && objects(p)
            && objects(q)
        {
            let (mp, mq) = (
                p.and_then(Value::as_object).cloned().unwrap_or_default(),
                q.and_then(Value::as_object).cloned().unwrap_or_default(),
            );
            let ids: BTreeSet<&String> = mp.keys().chain(mq.keys()).collect();
            let list: Vec<Value> = ids
                .into_iter()
                .filter_map(|id| {
                    let (u, v) = (mp.get(id), mq.get(id));
                    let st = status(u.is_some(), v.is_some(), u != v);
                    if st == "same" {
                        return None;
                    }
                    let mut e = json!({"id": id, "status": st});
                    if st == "changed" {
                        let mut c = Vec::new();
                        changes("", u, v, &mut c);
                        e["changes"] = json!(c);
                    }
                    Some(e)
                })
                .collect();
            if !list.is_empty() {
                members.insert(k.clone(), json!(list));
            }
        } else {
            changes(&format!("/{}", escape(k)), p, q, &mut rest);
        }
    }
    (members, rest)
}

/// The libraries on either side, `(alias, base)`: `self` (base `""`) and
/// each alias that reads on either side (base `../<path>`).
fn libraries(from: &Side, to: &Side) -> Vec<(String, String)> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for s in [from, to] {
        for (alias, l) in s.project.libraries.iter() {
            if let Ok(l) = l {
                out.entry(alias.clone()).or_insert_with(|| l.base.clone());
            }
        }
    }
    out.into_iter().collect()
}

/// `library` for each of `libs`: by kind (`symbols`, `footprints`,
/// `components`, `standards`, `models`) the counts of added, removed and
/// changed, or with `members` each object (`lib/<alias>/<kind>/<id>`) by
/// member and models by BLAKE3.
fn library(from: &Files, to: &Files, libs: &[(String, String)], members: bool, all: bool) -> Value {
    let mut out = Map::new();
    for (alias, base) in libs {
        let dir = |sub: &str| {
            let lib = if base.is_empty() {
                crate::library::DIR.to_owned()
            } else {
                format!("{base}/{}", crate::library::DIR)
            };
            if sub.is_empty() {
                lib
            } else {
                format!("{lib}/{sub}")
            }
        };
        let mut one = Map::new();
        for (key, folder, kind) in [
            ("symbols", crate::library::SYMBOLS, "symbol"),
            ("footprints", crate::library::FOOTPRINTS, "footprint"),
            ("components", crate::library::COMPONENTS, "libcomp"),
        ] {
            let d = dir(folder);
            let list: Vec<Value> = ids_in(from, to, &d)
                .into_iter()
                .filter_map(|id| {
                    let path = format!("{d}/{id}.json");
                    let mut e = file(from, to, &path);
                    if e["status"] == "same" && !all {
                        return None;
                    }
                    e["id"] = json!(id);
                    e["ref"] = json!(format!("lib/{alias}/{kind}/{id}"));
                    if e["status"] == "changed" {
                        let (m, rest) =
                            by_member(json_at(from, &path).as_ref(), json_at(to, &path).as_ref());
                        e["members"] = Value::Object(m);
                        e["changes"] = json!(rest);
                    }
                    Some(e)
                })
                .collect();
            one.insert(
                key.into(),
                if members { json!(list) } else { counts(&list) },
            );
        }
        let std = file(from, to, &dir(crate::standards::FILE));
        one.insert("standards".into(), std);
        let md = dir(crate::library::MODELS);
        let prefix = format!("{md}/");
        let names: BTreeSet<&str> = from
            .keys()
            .chain(to.keys())
            .filter_map(|p| p.strip_prefix(&prefix))
            .collect();
        let hash = |f: &Files, n: &str| {
            f.get(&format!("{md}/{n}"))
                .map(|b| blake3::hash(b).to_hex().to_string())
        };
        let models: Vec<Value> = names
            .into_iter()
            .filter_map(|n| {
                let (a, b) = (hash(from, n), hash(to, n));
                let st = status(a.is_some(), b.is_some(), a != b);
                (st != "same" || all).then(|| json!({"file": n, "status": st, "from": a, "to": b}))
            })
            .collect();
        one.insert(
            "models".into(),
            if members {
                json!(models)
            } else {
                counts(&models)
            },
        );
        out.insert(alias.clone(), Value::Object(one));
    }
    Value::Object(out)
}

/// A list's counts by status.
fn counts(list: &[Value]) -> Value {
    let n = |s: &str| list.iter().filter(|e| e["status"] == s).count();
    json!({"added": n("added"), "removed": n("removed"), "changed": n("changed")})
}

/// One side as read: the working files, or a revision's (with the key
/// the session keeps it by).
enum Read {
    Working,
    At {
        commit: String,
        key: String,
        project: std::sync::Arc<Project>,
        files: std::sync::Arc<Files>,
    },
}

impl Read {
    fn of(session: &mut crate::session::Session, rev: &str) -> Result<Read> {
        if rev == "working" {
            return Ok(Read::Working);
        }
        let (commit, key, project, files) = session.at_files(rev)?;
        Ok(Read::At {
            commit,
            key,
            project,
            files,
        })
    }

    fn side<'a>(&'a self, rev: &'a str, files: &'a Files, project: &'a Project) -> Side<'a> {
        match self {
            Read::Working => Side {
                rev,
                commit: None,
                files,
                project,
            },
            Read::At {
                commit,
                project,
                files,
                ..
            } => Side {
                rev,
                commit: Some(commit.as_str()),
                files,
                project,
            },
        }
    }

    /// Each of `ids`' boards as this side checks it (plan 14.B): the
    /// working board's kept check, a revision's from
    /// [`crate::session::Session::board_at`].
    fn checks(
        &self,
        session: &mut crate::session::Session,
        ids: &BTreeSet<String>,
    ) -> BTreeMap<String, crate::board::diff::Checked> {
        let mut out = BTreeMap::new();
        for b in ids {
            let Ok(id) = Id::parse(b, "board") else {
                out.insert(b.clone(), None);
                continue;
            };
            let c = match self {
                Read::Working => session
                    .project()
                    .boards
                    .contains_key(&id)
                    .then(|| session.board_check(&id)),
                Read::At { key, project, .. } => match session.board_at(key, project, &id) {
                    Ok(None) => None,
                    Ok(Some(at)) => Some(Ok(at.check.clone())),
                    Err(e) => Some(Err(e)),
                },
            };
            out.insert(b.clone(), c);
        }
        out
    }

    /// Each of `ids`' boards' scene owners on this side (ryupdm 9.A): a
    /// board the side hasn't, or that doesn't build there, has none.
    fn owners(
        &self,
        session: &mut crate::session::Session,
        ids: &BTreeSet<String>,
    ) -> BTreeMap<String, std::sync::Arc<Vec<crate::board::scene::Owner>>> {
        let mut out = BTreeMap::new();
        for b in ids {
            let Ok(id) = Id::parse(b, "board") else {
                continue;
            };
            let owners = match self {
                Read::Working => {
                    if !session.project().boards.contains_key(&id) {
                        continue;
                    }
                    session
                        .board_scene_owners(&id)
                        .ok()
                        .map(std::sync::Arc::new)
                }
                Read::At { key, project, .. } => session
                    .board_at(key, project, &id)
                    .ok()
                    .flatten()
                    .map(|at| at.owners.clone()),
            };
            if let Some(o) = owners {
                out.insert(b.clone(), o);
            }
        }
        out
    }
}

/// `diff` between revisions `from` and `to` of the session's project
/// (`working` for the files on disk).
pub fn between(
    session: &mut crate::session::Session,
    from: &str,
    to: &str,
    opts: &Options,
) -> Result<Value> {
    let (a, b) = (Read::of(session, from)?, Read::of(session, to)?);
    let checks = if opts.drc {
        let snap = session.snapshot();
        let files = |r: &Read| match r {
            Read::Working => snap.clone(),
            Read::At { files, .. } => Files::clone(files),
        };
        let ids = crate::board::diff::board_ids(&files(&a), &files(&b));
        let (from_owners, to_owners) = if opts.layers {
            (a.owners(session, &ids), b.owners(session, &ids))
        } else {
            Default::default()
        };
        crate::board::diff::Checks {
            from: a.checks(session, &ids),
            to: b.checks(session, &ids),
            from_owners,
            to_owners,
        }
    } else {
        Default::default()
    };
    let files = session.snapshot();
    let releases = crate::pdm::releases_or_none(session);
    let p = session.project();
    let (sa, sb) = (a.side(from, &files, p), b.side(to, &files, p));
    let mut v = diff_with(&sa, &sb, opts, &checks)?;
    // ryupdm's files, only when something there moved: a project without
    // PDM diffs as it always has.
    if let Some(d) = crate::pdm::diff::pdm(session.root(), sa.files, sb.files, &releases) {
        v["pdm"] = d;
    }
    // Library labels (design 629): only when a pin or the lock moved.
    if let Some(d) = crate::pdm::diff::lock(sa.files, sb.files) {
        v["deps"] = d;
    }
    if let Some(d) = crate::pdm::diff::pins(sa.files, sb.files) {
        v["pins"] = d;
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter()
            .map(|(p, t)| ((*p).to_owned(), t.as_bytes().to_vec().into()))
            .collect()
    }

    #[test]
    fn changes_are_by_pointer_and_arrays_are_one_value() {
        let mut out = Vec::new();
        let a = json!({"a": 1, "b": {"c": [1, 2], "d/e": "x"}, "gone": true});
        let b = json!({"a": 1, "b": {"c": [1, 3], "d/e": "y"}, "new": 2});
        changes("", Some(&a), Some(&b), &mut out);
        assert_eq!(
            out,
            [
                json!({"at": "/b/c", "from": [1, 2], "to": [1, 3]}),
                json!({"at": "/b/d~1e", "from": "x", "to": "y"}),
                json!({"at": "/gone", "from": true}),
                json!({"at": "/new", "to": 2}),
            ]
        );
    }

    /// #2687: a change of the credential in an address alone is said, and
    /// neither side's is shown, though neither is this project's own.
    #[test]
    fn a_change_of_a_credential_alone_is_said_and_not_shown() {
        let side = |password: &str| {
            let url = format!("ssh://git:{password}@diff.example.invalid/a.git");
            let v =
                json!({"format": 1, "kind": "ryueda.project", "libraries": {"x": {"url": url}}});
            Files::from([(MANIFEST.to_owned(), v.to_string().into_bytes().into())])
        };
        let (a, b) = (side("s3cret-one"), side("s3cret-two"));
        let v = file(&a, &b, MANIFEST);
        let c = &v["changes"][0];
        assert_eq!(c["at"], "/libraries/x/url", "{v}");
        assert_eq!(
            c["note"],
            "the credential in the address changed; neither one is shown"
        );
        let said = ryu_session::rpc::rpc_response(json!(1), &Ok(v));
        assert!(!said.contains("s3cret"), "{said}");
        // `git diff` is given one side at a time: it says where to look.
        let text = |f: &Files| String::from_utf8(crate::textconv::textconv(&f[MANIFEST])).unwrap();
        assert_eq!(text(&a), text(&b));
        for t in [text(&a), text(&b)] {
            assert!(t.contains("ssh://git:***@") && !t.contains("s3cret"), "{t}");
            assert!(t.contains("credential hidden; `ryueda diff` says"), "{t}");
        }
    }

    #[test]
    fn a_file_is_added_removed_changed_same_or_invalid() {
        let a = files(&[
            (
                "erc.json",
                r#"{"format": 1, "kind": "ryueda.erc", "severity": {"pin_conflict": "warning"}}"#,
            ),
            ("lint.json", "{"),
            ("style.json", "{\"format\": 1, \"kind\": \"ryueda.style\"}"),
        ]);
        let b = files(&[
            (
                "erc.json",
                r#"{"format": 1, "kind": "ryueda.erc", "severity": {"pin_conflict": "error"}}"#,
            ),
            ("lint.json", r#"{"format": 1, "kind": "ryueda.lint"}"#),
            ("parts.json", r#"{"format": 1, "kind": "ryueda.parts"}"#),
            (
                "style.json",
                "{\n  \"format\": 1,\n  \"kind\": \"ryueda.style\"\n}\n",
            ),
        ]);
        let e = file(&a, &b, "erc.json");
        assert_eq!(e["status"], "changed");
        assert_eq!(e["changes"][0]["at"], "/severity/pin_conflict");
        assert_eq!(e["changes"][0]["to"], "error");
        assert_eq!(file(&a, &b, "lint.json")["invalid"], json!(["from"]));
        assert_eq!(file(&a, &b, "parts.json")["status"], "added");
        let s = file(&a, &b, "style.json");
        assert_eq!(
            (&s["status"], &s["rewritten"]),
            (&json!("same"), &json!(true))
        );
        assert_eq!(file(&a, &b, "nope.json")["status"], "same");
    }

    #[test]
    fn a_folder_lists_its_files_by_id_with_names() {
        let a = files(&[(
            "rails/gnd.json",
            r#"{"format": 1, "kind": "ryueda.rail", "name": "GND"}"#,
        )]);
        let b = files(&[
            (
                "rails/gnd.json",
                r#"{"format": 1, "kind": "ryueda.rail", "name": "0V"}"#,
            ),
            (
                "rails/v3v3.json",
                r#"{"format": 1, "kind": "ryueda.rail", "name": "3V3"}"#,
            ),
            ("rails/deep/x.json", "{}"),
        ]);
        let l = folder(&a, &b, "rails", false);
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!(
            (&l[0]["id"], &l[0]["name"], &l[0]["status"]),
            (&json!("gnd"), &json!("0V"), &json!("changed"))
        );
        assert_eq!(
            (&l[1]["id"], &l[1]["status"]),
            (&json!("v3v3"), &json!("added"))
        );
        assert!(folder(&b, &b, "rails", false).is_empty());
        assert_eq!(
            folder(&b, &b, "rails", true).len(),
            2,
            "--all lists the same too"
        );
    }

    /// A project with its files as a session holds them.
    fn loaded(root: &std::path::Path) -> (Files, Project) {
        let files = crate::session::current(root).unwrap();
        (files, Project::load(root).unwrap())
    }

    #[test]
    fn a_block_lists_its_objects_by_reference_path() {
        use crate::project::ProjectKind;
        use crate::project::tests::{design_in, library_in, manifest};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let (fa, pa) = loaded(&board);
        // r1's value and its pin 1 moved to GND; an R2 added; sda renamed.
        let r1 = board.join("blocks/top/components/r1.json");
        let mut c: Value = serde_json::from_slice(&std::fs::read(&r1).unwrap()).unwrap();
        c["value"] = json!("10k");
        c["pins"]["1"] = json!({"rail": "gnd"});
        std::fs::write(&r1, crate::canonical::to_string(&c)).unwrap();
        std::fs::write(
            board.join("blocks/top/components/r2.json"),
            r#"{"format": 1, "kind": "ryueda.component", "of": {"id": "r_100k"}, "refdes": "R2"}"#,
        )
        .unwrap();
        let sda = board.join("blocks/top/nets/sda.json");
        let mut n: Value = serde_json::from_slice(&std::fs::read(&sda).unwrap()).unwrap();
        n["name"] = json!("SDA_3V3");
        std::fs::write(&sda, crate::canonical::to_string(&n)).unwrap();
        let (fb, pb) = loaded(&board);
        let (from, to) = (
            Side {
                rev: "HEAD",
                commit: None,
                files: &fa,
                project: &pa,
            },
            Side {
                rev: "working",
                commit: None,
                files: &fb,
                project: &pb,
            },
        );
        let v = diff(&from, &to, &Options::default()).unwrap();
        let top = &v["blocks"][0];
        assert_eq!(
            (&top["block"], &top["status"]),
            (&json!("top"), &json!("changed"))
        );
        let comps = top["components"].as_array().unwrap();
        let r1 = comps.iter().find(|c| c["id"] == "r1").unwrap();
        assert_eq!(r1["ref"], "top/r1");
        assert_eq!(r1["file"], "blocks/top/components/r1.json");
        assert!(
            r1["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["at"] == "/value")
        );
        assert_eq!(
            r1["pins"],
            json!(["pin 1: SDA → rail GND"]),
            "names as each side had them"
        );
        let r2 = comps.iter().find(|c| c["id"] == "r2").unwrap();
        assert_eq!(
            (&r2["status"], &r2["name"]),
            (&json!("added"), &json!("R2"))
        );
        let nets = top["nets"].as_array().unwrap();
        assert_eq!(nets.len(), 1, "{nets:?}");
        assert_eq!(
            (&nets[0]["ref"], &nets[0]["name"]),
            (&json!("top/sda"), &json!("SDA_3V3"))
        );
        assert_eq!(nets[0]["changes"][0]["at"], "/name");
        assert_eq!(
            top["layout"]["status"], "same",
            "design_in lays nothing out"
        );
        // The same files: nothing, unless --all.
        let same = diff(&to, &to, &Options::default()).unwrap();
        assert_eq!(same["blocks"], json!([]));
        let all = diff(
            &to,
            &to,
            &Options {
                all: true,
                ..Options::default()
            },
        )
        .unwrap();
        assert_eq!(all["blocks"][0]["status"], "same");
    }

    #[test]
    fn the_netlist_diff_is_electrical() {
        use crate::project::ProjectKind;
        use crate::project::tests::{design_in, library_in, manifest};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let (fa, pa) = loaded(&board);
        // R1's pin 1 leaves SDA for GND.
        let r1 = board.join("blocks/top/components/r1.json");
        let mut c: Value = serde_json::from_slice(&std::fs::read(&r1).unwrap()).unwrap();
        c["pins"]["1"] = json!({"rail": "gnd"});
        std::fs::write(&r1, crate::canonical::to_string(&c)).unwrap();
        let (fb, pb) = loaded(&board);
        let from = Side {
            rev: "HEAD",
            commit: None,
            files: &fa,
            project: &pa,
        };
        let to = Side {
            rev: "working",
            commit: None,
            files: &fb,
            project: &pb,
        };
        let v = diff(
            &from,
            &to,
            &Options {
                netlist: true,
                ..Options::default()
            },
        )
        .unwrap();
        let d = &v["netlist"][0];
        let nets = d["nets"].as_array().unwrap();
        let gnd = nets
            .iter()
            .find(|n| n["net"] == "d:rail:gnd")
            .unwrap_or_else(|| panic!("{nets:?}"));
        assert_eq!(gnd["status"], "changed");
        assert!(
            gnd["joined"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p.as_str().unwrap().ends_with("r1/1"))
        );
        assert!(
            nets.iter()
                .any(|n| n["left"].as_array().is_some_and(|l| !l.is_empty())
                    || n["status"] == "removed"),
            "SDA lost R1.1 (or went, if R1.1 was its only pin)"
        );
        assert!(
            d["occurrences"].as_array().unwrap().is_empty(),
            "no part changed"
        );
        assert!(v.get("netlist").is_some());
        assert!(
            diff(&from, &to, &Options::default())
                .unwrap()
                .get("netlist")
                .is_none()
        );
    }

    #[test]
    fn the_library_diffs_by_member_and_models_by_hash() {
        let sym =
            |pins: &str| format!(r#"{{"format": 1, "kind": "ryueda.symbol", "pins": {pins}}}"#);
        let a = files(&[
            (
                "library/symbols/r.json",
                sym(r#"{"1": {"name": "A"}, "2": {"name": "B"}}"#).as_str(),
            ),
            ("library/models/r.step", "one"),
        ]);
        let b = files(&[
            (
                "library/symbols/r.json",
                sym(r#"{"1": {"name": "A"}, "2": {"name": "K"}, "3": {"name": "C"}}"#).as_str(),
            ),
            ("library/models/r.step", "two"),
            (
                "library/components/r_10k.json",
                r#"{"format": 2, "kind": "ryueda.libcomp", "prefix": "R"}"#,
            ),
        ]);
        let v = library(&a, &b, &[("self".into(), String::new())], true, false);
        let s = &v["self"]["symbols"][0];
        assert_eq!(
            (&s["id"], &s["ref"], &s["status"]),
            (&json!("r"), &json!("lib/self/symbol/r"), &json!("changed"))
        );
        assert_eq!(
            s["members"]["pins"],
            json!([
                {"id": "2", "status": "changed", "changes": [{"at": "/name", "from": "B", "to": "K"}]},
                {"id": "3", "status": "added"},
            ])
        );
        assert_eq!(v["self"]["components"][0]["status"], "added");
        let m = &v["self"]["models"][0];
        assert_eq!(
            (&m["file"], &m["status"]),
            (&json!("r.step"), &json!("changed"))
        );
        assert_eq!(m["from"], json!(blake3::hash(b"one").to_hex().to_string()));
        let counts = library(&a, &b, &[("self".into(), String::new())], false, false);
        assert_eq!(
            counts["self"]["symbols"],
            json!({"added": 0, "removed": 0, "changed": 1})
        );
        assert_eq!(
            counts["self"]["models"],
            json!({"added": 0, "removed": 0, "changed": 1})
        );
    }

    /// The board files of `p`'s board `b` as written, with `edit` applied
    /// to the first placement's JSON.
    fn board_files_of(p: &Project, b: &Id, edit: &dyn Fn(&mut Value)) -> Files {
        let bf = &p.boards[b];
        let mut out = Files::new();
        let board = bf.board.item.as_ref().unwrap();
        out.insert(
            crate::board::file::board_path(b),
            crate::doc::to_string(board, crate::board::file::BOARD_KIND, 1)
                .into_bytes()
                .into(),
        );
        for (i, (occ, l)) in bf.placements.iter().enumerate() {
            let mut v = crate::board::file::value(
                l.item.as_ref().unwrap(),
                crate::board::file::PLACEMENT_KIND,
            );
            if i == 0 {
                edit(&mut v);
            }
            out.insert(
                crate::board::file::placement_path(b, occ),
                crate::canonical::to_string(&v).into_bytes().into(),
            );
        }
        out
    }

    #[test]
    fn a_board_changed_is_counted_and_listed_by_object() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let fa = board_files_of(&p, &id, &|_| {});
        let fb = board_files_of(&p, &id, &|v| {
            v["at"][0] = json!(v["at"][0].as_i64().unwrap() + 1_000_000);
        });
        let side = |files| Side {
            rev: "x",
            commit: None,
            files,
            project: &p,
        };
        let (a, b) = (side(&fa), side(&fb));
        let plain = diff(&a, &b, &Options::default()).unwrap();
        assert_eq!(plain["boards"][0]["board"], json!(id.to_string()));
        assert_eq!(plain["boards"][0]["counts"]["placements"]["changed"], 1);
        assert!(plain["boards"][0].get("objects").is_none());
        let listed = diff(
            &a,
            &b,
            &Options {
                boards: true,
                ..Options::default()
            },
        )
        .unwrap();
        let o = &listed["boards"][0]["objects"][0];
        assert_eq!(o["kind"], "placement");
        assert_eq!(o["moved"]["by"], json!([1_000_000, 0]));
        assert!(o["ref"].as_str().unwrap().starts_with("b:"));
        // One board by name, and nothing changed: listed all the same.
        let one = diff(
            &a,
            &a,
            &Options {
                board: Some("B".into()),
                ..Options::default()
            },
        )
        .unwrap();
        assert_eq!(one["boards"][0]["status"], "same");
        assert_eq!(one["boards"][0]["objects"], json!([]));
        // Nothing changed and nothing asked: no boards key at all.
        let none = diff(&a, &a, &Options::default()).unwrap();
        assert!(none.get("boards").is_none());
    }
}
