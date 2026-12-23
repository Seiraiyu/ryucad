//! Reference paths (designs 518 and 519): what a selection, a highlight,
//! a status or `view.show` names, resolved against the project's blocks.
//! `<block>/<component>`, `<block>/<component>/<pin>`, `<block>/<net>`,
//! `<block>/rail:<id>`, `<block>/port:<id>`, `<block>/instance:<id>`,
//! `<block>/bus:<id>`, `<block>/region:<id>`, `<block>/note:<id>`,
//! `<block>/harness:<id>` and `<block>/harness:<id>/<leaf>` (plan 18.C)
//! and `<block>/label:<net>@<component>/<pin>`: what `schem::ref_path`
//! writes from a layout key, and a pin besides.

use crate::design::BlockFiles;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::Project;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What a reference names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Component,
    Pin,
    Net,
    Rail,
    Port,
    Instance,
    Bus,
    Region,
    Note,
    Label,
    /// A harness, or one leaf of it (plan 18.C).
    Harness,
}

/// A reference that names something: its block, what it names, and the
/// reference path of what draws it (a pin's component; else itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub block: String,
    pub kind: Kind,
    pub owner: String,
}

fn has<T>(map: &BTreeMap<Id, T>, id: &str) -> bool {
    map.keys().any(|k| k.as_str() == id)
}

/// Whether `key` (a net's layout key: `<net>`, `rail:<id>`, `port:<id>`)
/// names a net, rail or port of block `b`.
fn net_in(p: &Project, b: &BlockFiles, key: &str) -> bool {
    if let Some(id) = key.strip_prefix("rail:") {
        return has(&p.conn.rails, id);
    }
    if let Some(id) = key.strip_prefix("port:") {
        return b.block.item.as_ref().is_ok_and(|x| has(&x.ports, id));
    }
    has(&b.nets, key)
}

/// What `rest` (a reference path after its block) names in block `b`.
fn kind_in(p: &Project, b: &BlockFiles, rest: &str) -> Option<Kind> {
    let block = b.block.item.as_ref().ok();
    let layout = b.layout.as_ref().and_then(|l| l.as_ref().ok());
    if let Some(l) = rest.strip_prefix("label:") {
        // The net up to the first `@`: an anchor on a wire,
        // `wire:<sheet>@<x>,<y>`, holds one of its own (plan 18.B).
        let (net, on) = l.split_once('@')?;
        if on.starts_with(ryusch::layout::WIRE) {
            return net_in(p, b, net).then_some(Kind::Label);
        }
        let (component, _) = on.rsplit_once('/')?;
        return (net_in(p, b, net) && has(&b.components, component)).then_some(Kind::Label);
    }
    // A harness, a leaf of it (`harness:io/SPI.SCK`), by ID, or its
    // connector (`harness:io#1`, plan 18.C).
    if let Some(h) = rest.strip_prefix("harness:") {
        let h = h.strip_suffix("#1").unwrap_or(h);
        let (id, leaf) = match h.split_once('/') {
            Some((id, leaf)) => (id, Some(leaf)),
            None => (h, None),
        };
        let (_, x) = block?.harnesses.iter().find(|(k, _)| k.as_str() == id)?;
        return leaf
            .is_none_or(|l| x.bind.contains_key(l))
            .then_some(Kind::Harness);
    }
    if let Some((component, pin)) = rest.split_once('/') {
        let (_, c) = b.components.iter().find(|(k, _)| k.as_str() == component)?;
        let c = c.item.as_ref().ok()?;
        let drawn = c.pins.contains_key(pin)
            || crate::partcmd::placed(p, &c.of).is_ok_and(|(_, s)| s.pins.contains_key(pin));
        return drawn.then_some(Kind::Pin);
    }
    match rest.split_once(':') {
        Some(("rail", id)) => has(&p.conn.rails, id).then_some(Kind::Rail),
        Some(("port", id)) => block
            .is_some_and(|x| has(&x.ports, id))
            .then_some(Kind::Port),
        Some(("instance", id)) => has(&b.instances, id).then_some(Kind::Instance),
        Some(("bus", id)) => block
            .is_some_and(|x| has(&x.buses, id))
            .then_some(Kind::Bus),
        Some(("region", id)) => layout
            .is_some_and(|l| l.regions.contains_key(id))
            .then_some(Kind::Region),
        Some(("note", id)) => layout
            .is_some_and(|l| l.notes.contains_key(id))
            .then_some(Kind::Note),
        Some(_) => None,
        None if has(&b.components, rest) => Some(Kind::Component),
        None if has(&b.nets, rest) => Some(Kind::Net),
        None => None,
    }
}

/// What reference path `r` names, or `ref_unresolved` with the closest
/// names.
pub fn resolve(p: &Project, r: &str) -> Result<Resolved> {
    let unresolved = |why: String| {
        Error::new(Code::RefUnresolved, why)
            .with("ref", r)
            .with("closest", closest(p, r))
    };
    let Some((block, rest)) = r.split_once('/') else {
        return Err(unresolved(format!(
            "{r} isn't a reference path: <block>/<object>"
        )));
    };
    let Some((_, b)) = p.conn.blocks.iter().find(|(id, _)| id.as_str() == block) else {
        return Err(unresolved(format!("{r}: there is no block {block}")));
    };
    let Some(kind) = kind_in(p, b, rest) else {
        // A net by its name (ryueda 18.B): its ID's owner.
        if !rest.contains(['/', ':'])
            && let Some(id) = b.net(rest)?
        {
            return Ok(Resolved {
                block: block.to_owned(),
                kind: Kind::Net,
                owner: format!("{block}/{id}"),
            });
        }
        return Err(unresolved(format!("{r}: block {block} has no {rest}")));
    };
    let owner = match kind {
        Kind::Pin => format!("{block}/{}", rest.split_once('/').map_or(rest, |(c, _)| c)),
        // A harness's leaf is drawn by its harness (plan 18.C).
        Kind::Harness => format!("{block}/{}", rest.split_once('/').map_or(rest, |(h, _)| h)),
        _ => r.to_owned(),
    };
    Ok(Resolved {
        block: block.to_owned(),
        kind,
        owner,
    })
}

/// `r` as a reference path when it is one already, or when [`any`]
/// reads it as one (`R1`, `pico:c17`, `mitayi/R1`); else `r` itself, for
/// its command's own refusal.
pub fn canonical(p: &Project, r: &str) -> String {
    if resolve(p, r).is_ok() {
        return r.to_owned();
    }
    match read(p, r, Want::Any) {
        Ok((c, w)) if resolve(p, &c).is_ok() => {
            note(r, &c, w);
            c
        }
        _ => r.to_owned(),
    }
}

/// Every reference in `refs` resolved, or the first refusal.
pub fn resolve_all(p: &Project, refs: &[String]) -> Result<Vec<Resolved>> {
    refs.iter().map(|r| resolve(p, r)).collect()
}

/// What each of `refs` names, `{ref, kind, block}`, leaving out those
/// that name nothing (a selection pruned at the next write).
pub fn objects(p: &Project, refs: &[String]) -> Vec<Value> {
    refs.iter()
        .filter_map(|r| {
            let got = resolve(p, r).ok()?;
            Some(json!({"ref": r, "kind": got.kind, "block": got.block}))
        })
        .collect()
}

/// Every reference path block `b` has but pins and labels: what
/// [`closest`] chooses from.
fn names(p: &Project, b: &BlockFiles) -> Vec<String> {
    let id = &b.id;
    let mut out: Vec<String> = b.components.keys().map(|c| format!("{id}/{c}")).collect();
    out.extend(b.nets.keys().map(|n| format!("{id}/{n}")));
    out.extend(p.conn.rails.keys().map(|r| format!("{id}/rail:{r}")));
    out.extend(b.instances.keys().map(|i| format!("{id}/instance:{i}")));
    if let Ok(x) = &b.block.item {
        out.extend(x.ports.keys().map(|k| format!("{id}/port:{k}")));
        out.extend(x.buses.keys().map(|k| format!("{id}/bus:{k}")));
        out.extend(x.harnesses.keys().map(|k| format!("{id}/harness:{k}")));
    }
    if let Some(Ok(l)) = &b.layout {
        out.extend(l.regions.keys().map(|k| format!("{id}/region:{k}")));
        out.extend(l.notes.keys().map(|k| format!("{id}/note:{k}")));
    }
    out
}

/// Up to five reference paths nearest `r` by edit distance, within a
/// third of its length (at least 2), nearest first: from its block, or
/// from every block when its block is unknown.
pub fn closest(p: &Project, r: &str) -> Vec<String> {
    let block = r.split_once('/').map_or(r, |(b, _)| b);
    let pool: Vec<String> = match p.conn.blocks.iter().find(|(id, _)| id.as_str() == block) {
        Some((_, b)) => names(p, b),
        None => p.conn.blocks.values().flat_map(|b| names(p, b)).collect(),
    };
    let limit = (r.chars().count() / 3).max(2);
    let mut scored: Vec<(usize, String)> = pool
        .into_iter()
        .map(|n| (distance(r, &n), n))
        .filter(|(d, _)| *d <= limit)
        .collect();
    scored.sort();
    scored.into_iter().take(5).map(|(_, n)| n).collect()
}

/// Levenshtein's distance over characters.
pub(crate) fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(ca != *cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

/// What a command wants a reference to name (ryueda 15.D, design 1366):
/// [`any`] reads every form ryueda prints and turns it into the one this
/// kind's resolvers read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// A component: `<block>/<component>`.
    Component,
    /// A component's pin: `<block>/<component>/<pin>`.
    Pin,
    /// A block's net: `<block>/<net>`.
    Net,
    /// A rail: `rail:<id>`, or `<block>/rail:<id>`.
    Rail,
    /// What a pin connects to: a net, a rail or a port of a block.
    Node,
    /// Anything a reference path, a board reference or a library
    /// reference names.
    Any,
}

/// The forms each kind of reference takes, for every argument's help and
/// every `not_found` (#1562).
pub const FORMS_COMPONENT: &str = "A component: its block reference (mitayi/c17), its design occurrence (pico:c17), a board reference (<board>:C17) or its designator alone (C17) when the project has one";
pub const FORMS_PIN: &str = "A pin: mitayi/c17/2, pico:c17/2, <board>:C17/2 (a pad) or C17/2";
pub const FORMS_NET: &str = "A net: its block reference by ID or name (mitayi/v_en, mitayi/V_EN), rail:<id or name>, or <block>/rail:<id or name>";
pub const FORMS_RAIL: &str =
    "A rail: rail:<id or name>, <block>/rail:<id or name>, or its ID or name alone";
pub const FORMS_NODE: &str = "What a pin connects to: a net of its block by ID or name (SDA, mitayi/sda), rail:<id or name> or a rail's name alone (3V3), port:<name>, bus:<name>, harness:<name>, or nc";
pub const FORMS_BOARD_ITEM: &str = "A board item: a part by designator (C17), a pad (C17/2), <board>:C17, a design occurrence (pico:c17) or block reference (mitayi/c17/2), a net (net:<id or name>, SDA, rail:3V3), or an item by ID (track/<id>, via/<id>, hole/<id>, pour/<id>, keepout/<id>)";
pub const FORMS_ANY: &str = "A reference: a block reference (mitayi/c17, mitayi/c17/2, mitayi/v_en, mitayi/rail:v3v3), a design occurrence (pico:c17), a board reference (<board>:C17, <board>:C17/2, <board>:via/<id>, <board>:outline), a designator alone (C17), or a library object (lib/<alias>/libcomp/<id>)";

/// The forms `want` takes, as help and `not_found` give them.
pub fn forms(want: Want) -> &'static str {
    match want {
        Want::Component => FORMS_COMPONENT,
        Want::Pin => FORMS_PIN,
        Want::Net => FORMS_NET,
        Want::Node => FORMS_NODE,
        Want::Rail => FORMS_RAIL,
        Want::Any => FORMS_ANY,
    }
}

thread_local! {
    /// What [`any`] read in the request under way: each form given that
    /// wasn't the one its command reads, to that one, and the warnings it
    /// gave (a net matched in another case). [`answered`] drains it into
    /// the answer.
    static SEEN: std::cell::RefCell<(BTreeMap<String, String>, Vec<Error>)> =
        std::cell::RefCell::default();
}

/// Starts a request: nothing resolved yet.
pub fn begin() {
    SEEN.with(|s| *s.borrow_mut() = Default::default());
}

/// Records that `given` was read as `canonical`, with its warning.
pub(crate) fn note(given: &str, canonical: &str, warning: Option<Error>) {
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        if given != canonical {
            s.0.insert(given.to_owned(), canonical.to_owned());
        }
        if let Some(w) = warning {
            s.1.push(w);
        }
    });
}

/// `result` with what the request resolved: `resolved: {given:
/// canonical}` and its warnings added to the answer's `warnings`.
pub fn answered(result: Result<ryu_session::rpc::Answer>) -> Result<ryu_session::rpc::Answer> {
    let (resolved, warnings) = SEEN.with(|s| std::mem::take(&mut *s.borrow_mut()));
    let mut a = result?;
    if let Some(o) = a.result.as_object_mut() {
        if !resolved.is_empty() {
            o.insert("resolved".into(), json!(resolved));
        }
        if !warnings.is_empty() {
            let w: Vec<Value> = warnings
                .iter()
                .map(|w| serde_json::to_value(w).unwrap_or(Value::Null))
                .collect();
            match o.get_mut("warnings").and_then(Value::as_array_mut) {
                Some(have) => have.extend(w),
                None => {
                    o.insert("warnings".into(), json!(w));
                }
            }
        }
    }
    Ok(a)
}

/// `text`, any form ryueda prints, as the reference `want`'s commands
/// read (ryueda 15.D, #1555): a block reference for a component, pin or
/// net (`mitayi/c17`, `mitayi/c17/2`, `mitayi/v_en`), `rail:<id>` or
/// `<block>/rail:<id>` for a rail; a board or library reference is kept
/// as it is for [`Want::Any`]. A form already canonical is itself. Two
/// objects named alike are `ambiguous_ref`; none is `not_found` with the
/// closest and the forms. What was turned into what is answered as
/// `resolved` ([`answered`]).
pub fn any(p: &Project, text: &str, want: Want) -> Result<String> {
    let (found, warning) = read(p, text, want)?;
    note(text, &found, warning);
    Ok(found)
}

/// `ambiguous_ref` for a command line's first value that names a board
/// and an item of the list after it (ryueda 15.D, question 2374).
pub fn ambiguous_board(text: &str) -> Error {
    ambiguous(text, vec![format!("board {text}"), format!("item {text}")]).with("param", "board")
}

/// Whether [`any`] reads `text` as something (ryueda 15.D): a
/// designator, an occurrence, a block reference in another spelling.
pub fn reads(p: &Project, text: &str) -> bool {
    read(p, text, Want::Any).is_ok()
}

/// [`any`], or `text` itself when it reads as nothing: for a command
/// whose own resolver then refuses it in its own words.
pub fn any_or_same(p: &Project, text: &str, want: Want) -> String {
    any(p, text, want).unwrap_or_else(|_| text.to_owned())
}

fn not_found(p: &Project, text: &str, want: Want) -> Error {
    Error::new(
        Code::NotFound,
        format!("{text} names nothing. {}", forms(want)),
    )
    .with("reference", text)
    .with("closest", closest(p, text))
    .with("forms", forms(want))
}

fn ambiguous(text: &str, mut candidates: Vec<String>) -> Error {
    candidates.sort();
    candidates.dedup();
    Error::new(
        Code::AmbiguousRef,
        format!(
            "{text} names {} objects ({}): give one of them",
            candidates.len(),
            candidates.join(", ")
        ),
    )
    .with("given", text)
    .with("candidates", candidates)
}

/// Whether a resolved kind is what `want` takes.
fn fits(kind: Kind, want: Want) -> bool {
    match want {
        Want::Component => kind == Kind::Component,
        Want::Pin => kind == Kind::Pin,
        Want::Net => kind == Kind::Net,
        Want::Rail => kind == Kind::Rail,
        Want::Node => matches!(kind, Kind::Net | Kind::Rail | Kind::Port),
        Want::Any => true,
    }
}

/// The one candidate, or the refusal for none or several.
fn one(p: &Project, text: &str, want: Want, mut c: Vec<String>) -> Result<String> {
    c.sort();
    c.dedup();
    match c.len() {
        0 => Err(not_found(p, text, want)),
        1 => Ok(c.remove(0)),
        _ => Err(ambiguous(text, c)),
    }
}

/// A component (and pin) of a flattened occurrence as its block
/// reference: `<block>/<component>[/<pin>]`.
fn occurrence_ref(o: &crate::netlist::Occurrence, pin: Option<&str>) -> Option<String> {
    let base = format!("{}/{}", o.block, o.component);
    match pin {
        None => Some(base),
        Some(pin) => o
            .pins
            .iter()
            .find(|x| x.number == pin || x.pads.iter().any(|d| d == pin))
            .map(|x| format!("{base}/{}", x.number)),
    }
}

/// Every occurrence a designator (or a design's local reference) names in
/// `design`, as block references, with `pin` when given.
fn by_label(p: &Project, design: &Id, label: &str, pin: Option<&str>) -> Vec<String> {
    let Ok(nl) = crate::netlist::flattened(p, design) else {
        return Vec::new();
    };
    let prefix = format!("{design}:");
    nl.occurrences
        .iter()
        .filter(|o| {
            o.refdes.as_deref() == Some(label)
                || o.reference.strip_prefix(&prefix) == Some(label)
                || o.reference == label
        })
        .filter_map(|o| occurrence_ref(o, pin))
        .collect()
}

/// A component or pin named by its designator alone (`C17`, `C17/2`)
/// across the project's designs.
fn by_refdes(p: &Project, text: &str) -> Vec<String> {
    let (label, pin) = match text.split_once('/') {
        Some((l, pin)) => (l, Some(pin)),
        None => (text, None),
    };
    p.conn
        .designs
        .keys()
        .flat_map(|d| by_label(p, d, label, pin))
        .collect()
}

/// The rail `text` names: its ID or name, or any form ryueda prints
/// (`rail:<name>`, `<block>/rail:<name>`) through [`any`].
pub fn rail_id<'a>(p: &'a Project, text: &str) -> Option<&'a Id> {
    if let Some(id) = p.conn.rail(text) {
        return Some(id);
    }
    let c = any(p, text, Want::Rail).ok()?;
    let r = c.rsplit_once("rail:")?.1;
    p.conn.rail(r)
}

/// A component or pin of design `design` in a form a board doesn't read
/// (ryueda 15.D, #1555), as board `board` names it:
/// `<board>:<refdes>[/<pad>]`. Read: an occurrence (`pico:c17`,
/// `pico:ch_a/u1/3`) or a block reference (`mitayi/c17/2`, by ID or
/// designator, when the block is placed once). `None` for any other
/// text, which the board reads as it is; `ambiguous_ref` for a block
/// reference to a block placed more than once.
pub fn board_part(p: &Project, design: &Id, board: &str, text: &str) -> Result<Option<String>> {
    if text.starts_with(&format!("{board}:")) {
        return Ok(None);
    }
    let Ok(nl) = crate::netlist::flattened(p, design) else {
        return Ok(None);
    };
    let mut hits: Vec<(&crate::netlist::Occurrence, Option<String>)> = Vec::new();
    if let Some(rest) = text.strip_prefix(&format!("{design}:")) {
        let parts: Vec<&str> = rest.split('/').collect();
        for n in (1..=parts.len()).rev() {
            let at = format!("{design}:{}", parts[..n].join("/"));
            if let Some(o) = nl.occurrences.iter().find(|o| o.reference == at) {
                let pin = (n < parts.len()).then(|| parts[n..].join("/"));
                hits.push((o, pin));
                break;
            }
        }
    } else if let Some((blk, rest)) = text.split_once('/')
        && let Some((_, b)) = p.conn.blocks.iter().find(|(id, _)| id.as_str() == blk)
    {
        let (c, pin) = match rest.split_once('/') {
            Some((c, pin)) => (c, Some(pin.to_owned())),
            None => (rest, None),
        };
        if let Ok(id) = crate::write::component_in(b, c)
            && b.components.contains_key(&id)
        {
            hits.extend(
                nl.occurrences
                    .iter()
                    .filter(|o| o.block == b.id && o.component == id)
                    .map(|o| (o, pin.clone())),
            );
        }
    }
    let mut out: Vec<String> = hits
        .iter()
        .filter_map(|(o, pin)| {
            let label = o.refdes.as_deref()?;
            Some(match pin {
                None => format!("{board}:{label}"),
                Some(pin) => {
                    let pad = o
                        .pins
                        .iter()
                        .find(|x| &x.number == pin || x.pads.iter().any(|d| d == pin))
                        .and_then(|x| x.pads.first().cloned())
                        .unwrap_or_else(|| pin.clone());
                    format!("{board}:{label}/{pad}")
                }
            })
        })
        .collect();
    out.sort();
    out.dedup();
    match out.len() {
        0 => Ok(None),
        1 => {
            note(text, &out[0], None);
            Ok(out.pop())
        }
        _ => Err(ambiguous(text, out)),
    }
}

/// A board's reference, `<board>:<rest>`, with its board's ID; `None`
/// for text whose prefix names no board (comments, `view.show` and
/// selections read board references through it).
pub fn board_reference(p: &Project, reference: &str) -> Result<Option<(Id, String)>> {
    let Some((prefix, rest)) = reference.split_once(':') else {
        return Ok(None);
    };
    match crate::board::cmd::find(p, prefix) {
        Ok(b) => Ok(Some((b.id.clone(), format!("{}:{rest}", b.id)))),
        Err(e) if e.code == Code::BoardNotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// A rail by ID or name, as `rail:<id>`.
fn rail(p: &Project, text: &str) -> Option<String> {
    p.conn.rail(text).map(|id| format!("rail:{id}"))
}

/// [`any`]'s reading, and the warning it gives.
fn read(p: &Project, text: &str, want: Want) -> Result<(String, Option<Error>)> {
    // Already a reference path of the wanted kind.
    match resolve(p, text) {
        Ok(r) if fits(r.kind, want) => {
            // A net by its name resolves to its ID's path.
            return Ok(match r.kind {
                Kind::Net => (r.owner, None),
                _ => (text.to_owned(), None),
            });
        }
        // Two nets' names alike: named, not lost as `not_found`.
        Err(e) if e.code == Code::NetAmbiguous => return Err(e),
        _ => {}
    }
    if want == Want::Any
        && (crate::dreview::record::on_board(p, text)
            || crate::erc::placed_libcomp(p, text).is_some())
    {
        return Ok((text.to_owned(), None));
    }
    // `rail/<id>`, as output writes a pin's rail (`write::node_text`).
    if let Some(r) = text.strip_prefix("rail/")
        && matches!(want, Want::Rail | Want::Node | Want::Net | Want::Any)
        && let Some(c) = rail(p, r)
    {
        return Ok((c, None));
    }
    // `rail:<id or name>`.
    if let Some(r) = text.strip_prefix("rail:")
        && matches!(want, Want::Rail | Want::Node | Want::Net | Want::Any)
    {
        return rail(p, r)
            .map(|c| (c, None))
            .ok_or_else(|| not_found(p, text, want));
    }
    // `<prefix>:<rest>`: a board's reference or a design's occurrence.
    if let Some((prefix, rest)) = text.split_once(':')
        && !prefix.contains('/')
    {
        if let Some(b) = p.boards.keys().find(|k| k.as_str() == prefix) {
            let design = p
                .boards
                .get(b)
                .and_then(|f| f.board.item.as_ref().ok())
                .map(|x| x.design.clone());
            let (label, pin) = match rest.split_once('/') {
                Some((l, pin)) => (l, Some(pin)),
                None => (rest, None),
            };
            if matches!(want, Want::Component | Want::Pin)
                && let Some(d) = design
            {
                let pin = if want == Want::Component { None } else { pin };
                return one(p, text, want, by_label(p, &d, label, pin)).map(|c| (c, None));
            }
            return Err(not_found(p, text, want));
        }
        if let Some(d) = p.conn.designs.keys().find(|k| k.as_str() == prefix) {
            // A flattened net's ID, as the netlist and ERC name it: kept.
            if want == Want::Any
                && crate::netlist::flattened(p, d)
                    .is_ok_and(|nl| nl.nets.iter().any(|n| n.id == text))
            {
                return Ok((text.to_owned(), None));
            }
            if matches!(want, Want::Component | Want::Pin | Want::Any) {
                let hits = by_path(p, d, rest, want);
                if !hits.is_empty() {
                    return one(p, text, want, hits).map(|c| (c, None));
                }
            }
            return Err(not_found(p, text, want));
        }
    }
    // `<block>/<rest>`: a rail by name, a net in another case, a
    // component by designator.
    if let Some((block, rest)) = text.split_once('/')
        && let Some((bid, b)) = p.conn.blocks.iter().find(|(id, _)| id.as_str() == block)
    {
        if let Some(r) = rest.strip_prefix("rail:") {
            return rail(p, r)
                .map(|c| (format!("{bid}/{c}"), None))
                .ok_or_else(|| not_found(p, text, want));
        }
        if matches!(want, Want::Net | Want::Node | Want::Rail | Want::Any) && !rest.contains('/') {
            // A net's ID in another case, with a warning naming it (a
            // name in any case is `Block::net`'s, through `resolve`).
            let folded: Vec<&Id> = b
                .nets
                .keys()
                .filter(|k| k.as_str().eq_ignore_ascii_case(rest))
                .collect();
            match folded.as_slice() {
                [one] if want != Want::Rail => {
                    let c = format!("{bid}/{one}");
                    let w = Error::new(
                        Code::RefSpelling,
                        format!("{text} is read as {c}: net IDs are matched in any case, the exact spelling is {c}"),
                    )
                    .with("given", text)
                    .with("canonical", &c);
                    return Ok((c, Some(w)));
                }
                [] => {}
                many if want != Want::Rail => {
                    return Err(ambiguous(
                        text,
                        many.iter().map(|k| format!("{bid}/{k}")).collect(),
                    ));
                }
                _ => {}
            }
            // A rail by its name or ID, under the block (`mitayi/+3V3`).
            if matches!(want, Want::Node | Want::Rail | Want::Any)
                && let Some(c) = rail(p, rest)
            {
                return Ok((format!("{bid}/{c}"), None));
            }
        }
        if matches!(want, Want::Component | Want::Pin | Want::Any) {
            let (c, pin) = match rest.split_once('/') {
                Some((c, pin)) => (c, Some(pin)),
                None => (rest, None),
            };
            if let Ok(id) = crate::write::component_in(b, c)
                && b.components.contains_key(&id)
            {
                let base = format!("{bid}/{id}");
                return Ok((
                    match (want, pin) {
                        (Want::Component, _) | (_, None) => base,
                        (_, Some(pin)) => format!("{base}/{pin}"),
                    },
                    None,
                ));
            }
        }
        return Err(not_found(p, text, want));
    }
    // A designator alone (`C17`, `C17/2`), or a rail by ID or name.
    if matches!(want, Want::Rail | Want::Node | Want::Any)
        && !text.contains('/')
        && let Some(c) = rail(p, text)
    {
        if want == Want::Rail {
            return Ok((c, None));
        }
        let parts = by_refdes(p, text);
        if parts.is_empty() {
            return Ok((c, None));
        }
    }
    if matches!(want, Want::Component | Want::Pin | Want::Any) {
        let mut hits = match want {
            Want::Component => by_refdes(p, text.split('/').next().unwrap_or(text)),
            _ => by_refdes(p, text),
        };
        // An occurrence's path in its design (`s1/c1`, `s1/c1/2`), as a
        // board's occurrences print it.
        if hits.is_empty() {
            for d in p.conn.designs.keys() {
                hits.extend(by_path(p, d, text, want));
            }
        }
        return one(p, text, want, hits).map(|c| (c, None));
    }
    Err(not_found(p, text, want))
}

/// The occurrence of design `d` the longest leading part of `rest` names
/// (a designator or a path in the design), as block references, what
/// follows being its pin unless `want` is a component.
fn by_path(p: &Project, d: &Id, rest: &str, want: Want) -> Vec<String> {
    let parts: Vec<&str> = rest.split('/').collect();
    for n in (1..=parts.len()).rev() {
        let label = parts[..n].join("/");
        let pin = (n < parts.len()).then(|| parts[n..].join("/"));
        let pin = match want {
            Want::Component => None,
            _ => pin,
        };
        let hits = by_label(p, d, &label, pin.as_deref());
        if !hits.is_empty() {
            return hits;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::ProjectKind;
    use crate::project::tests::{design_in, library_in, manifest};

    /// The breakout of `design::tests::files`: design `d`, root `top` with
    /// r1 (R1, pin 1 on net sda named SDA, pin 2 on rail v3v3 named 3V3),
    /// block `s` with u1 placed twice (U1_A, U1_B); `extra` files beside.
    fn breakout(extra: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("board");
        manifest(&root, ProjectKind::Design, &[]);
        library_in(&root);
        design_in(&root);
        for (path, text) in extra {
            crate::source::write_atomic(&root.join(path), text.as_bytes()).unwrap();
        }
        let p = Project::load(&root).unwrap();
        (dir, p)
    }

    #[test]
    fn any_reads_every_printed_form() {
        let (_d, p) = breakout(&[]);
        for (given, want, canonical) in [
            ("top/r1", Want::Component, "top/r1"),
            ("top/R1", Want::Component, "top/r1"),
            ("d:r1", Want::Component, "top/r1"),
            ("R1", Want::Component, "top/r1"),
            ("U1_B", Want::Component, "s/u1"),
            ("d:ch_b/u1", Want::Component, "s/u1"),
            ("top/r1/2", Want::Pin, "top/r1/2"),
            ("d:r1/2", Want::Pin, "top/r1/2"),
            ("R1/2", Want::Pin, "top/r1/2"),
            ("top/R1/2", Want::Pin, "top/r1/2"),
            ("top/sda", Want::Net, "top/sda"),
            ("top/SDA", Want::Net, "top/sda"),
            ("rail:v3v3", Want::Rail, "rail:v3v3"),
            ("rail:3V3", Want::Rail, "rail:v3v3"),
            ("3V3", Want::Rail, "rail:v3v3"),
            ("top/rail:3V3", Want::Node, "top/rail:v3v3"),
            ("top/3V3", Want::Node, "top/rail:v3v3"),
            (
                "lib/self/libcomp/r_100k",
                Want::Any,
                "lib/self/libcomp/r_100k",
            ),
        ] {
            let got = any(&p, given, want);
            assert_eq!(got.as_deref().ok(), Some(canonical), "{given}: {got:?}");
        }
    }

    #[test]
    fn any_refuses_a_form_of_another_kind() {
        let (_d, p) = breakout(&[]);
        let e = any(&p, "top/sda", Want::Component).unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
        let e = any(&p, "rail:v3v3", Want::Pin).unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
    }

    #[test]
    fn any_names_every_candidate_when_ambiguous() {
        let r2 = r#"{"format":1,"kind":"ryueda.component","of":{"id":"r_100k"},"pins":{"1":"sda"},"refdes":"R1"}"#;
        let (_d, p) = breakout(&[("blocks/top/components/r2.json", r2)]);
        let e = any(&p, "d:r2", Want::Component);
        assert_eq!(e.as_deref().ok(), Some("top/r2"), "{e:?}");
        // R1 is both r1's and r2's designator: in the design and in the block.
        let e = any(&p, "R1", Want::Component).unwrap_err();
        assert_eq!(e.code, Code::AmbiguousRef, "{e:?}");
        assert_eq!(e.details["candidates"], json!(["top/r1", "top/r2"]));
        assert_eq!(e.details["given"], "R1");
    }

    #[test]
    fn any_not_found_gives_the_closest_and_the_forms() {
        let (_d, p) = breakout(&[]);
        let e = any(&p, "top/r9", Want::Component).unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
        assert_eq!(e.details["forms"], FORMS_COMPONENT);
        assert!(
            e.details["closest"]
                .as_array()
                .unwrap()
                .contains(&json!("top/r1")),
            "{e:?}"
        );
        assert!(FORMS_ANY.contains("lib/<alias>/libcomp/<id>"));
    }

    #[test]
    fn a_net_id_in_another_case_resolves_with_a_warning() {
        let net = r#"{"format":1,"kind":"ryueda.net","name":"Enable"}"#;
        let (_d, p) = breakout(&[("blocks/top/nets/v_en.json", net)]);
        begin();
        assert_eq!(any(&p, "top/V_EN", Want::Net).unwrap(), "top/v_en");
        let a = answered(Ok(ryu_session::rpc::Answer::json(json!({}))))
            .unwrap()
            .result;
        assert_eq!(a["resolved"], json!({"top/V_EN": "top/v_en"}));
        assert_eq!(a["warnings"][0]["code"], "ref_spelling", "{a}");
    }

    #[test]
    fn a_net_name_in_another_case_resolves() {
        let net = r#"{"format":1,"kind":"ryueda.net","name":"Enable"}"#;
        let (_d, p) = breakout(&[("blocks/top/nets/v_en.json", net)]);
        begin();
        assert_eq!(any(&p, "top/ENABLE", Want::Net).unwrap(), "top/v_en");
        let a = answered(Ok(ryu_session::rpc::Answer::json(json!({}))))
            .unwrap()
            .result;
        // A name is matched in any case by `Block::net` (ryueda 18.B),
        // so it is no spelling to warn of.
        assert_eq!(a["resolved"], json!({"top/ENABLE": "top/v_en"}));
        assert!(a.get("warnings").is_none(), "{a}");
        // Two nets whose names fold alike are named, not guessed.
        let other = r#"{"format":1,"kind":"ryueda.net","name":"ENABLE"}"#;
        let (_d, p) = breakout(&[
            ("blocks/top/nets/v_en.json", net),
            ("blocks/top/nets/en2.json", other),
        ]);
        let e = any(&p, "top/enable", Want::Net).unwrap_err();
        assert_eq!(e.code, Code::NetAmbiguous, "{e:?}");
    }

    #[test]
    fn the_collector_is_per_request() {
        let (_d, p) = breakout(&[]);
        begin();
        any(&p, "R1", Want::Component).unwrap();
        begin();
        any(&p, "top/r1", Want::Component).unwrap();
        let a = answered(Ok(ryu_session::rpc::Answer::json(json!({}))))
            .unwrap()
            .result;
        assert!(a.get("resolved").is_none(), "{a}");
    }

    #[test]
    fn references_resolve_or_name_the_closest() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let p = Project::load(&board).unwrap();
        // design_in: block `top` with component r1 (pin 1 on net sda, pin
        // 2 on rail v3v3), net sda, instance ch_a; rails gnd and v3v3.
        for (r, kind, owner) in [
            ("top/r1", Kind::Component, "top/r1"),
            ("top/r1/1", Kind::Pin, "top/r1"),
            ("top/sda", Kind::Net, "top/sda"),
            ("top/rail:gnd", Kind::Rail, "top/rail:gnd"),
            ("top/instance:ch_a", Kind::Instance, "top/instance:ch_a"),
            ("top/label:sda@r1/1", Kind::Label, "top/label:sda@r1/1"),
            // A label on a wire, by its anchor (plan 18.B).
            (
                "top/label:sda@wire:s1@1270000,2540000",
                Kind::Label,
                "top/label:sda@wire:s1@1270000,2540000",
            ),
        ] {
            let got = resolve(&p, r).unwrap_or_else(|e| panic!("{r}: {e:?}"));
            assert_eq!(
                (got.block.as_str(), got.kind, got.owner.as_str()),
                ("top", kind, owner),
                "{r}"
            );
        }
        for (r, near) in [
            ("top/r2", "top/r1"),
            ("tpo/r1", "top/r1"),
            ("top/sdaa", "top/sda"),
            ("top/r1/99", "top/r1"),
        ] {
            let e = resolve(&p, r).unwrap_err();
            assert_eq!(e.code, Code::RefUnresolved, "{r}");
            assert_eq!(e.details["ref"], r);
            let closest = e.details["closest"].as_array().unwrap();
            assert!(closest.iter().any(|c| c == near), "{r}: {closest:?}");
        }
        assert_eq!(
            resolve(&p, "nothing").unwrap_err().code,
            Code::RefUnresolved
        );
        assert_eq!(
            resolve(&p, "top/rail:nope").unwrap_err().code,
            Code::RefUnresolved
        );
        // Every reference given, or the first that names nothing.
        assert_eq!(
            resolve_all(&p, &["top/r1".into(), "top/sda".into()])
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            resolve_all(&p, &["top/r1".into(), "top/r7".into()])
                .unwrap_err()
                .details["ref"],
            "top/r7"
        );
        // What a selection's references name, the unresolved left out.
        assert_eq!(
            objects(&p, &["top/r1/1".into(), "top/gone".into()]),
            vec![serde_json::json!({"ref": "top/r1/1", "kind": "pin", "block": "top"})]
        );
    }

    /// A net is referenced by its name too (ryueda 18.B), resolving to
    /// its ID's owner.
    #[test]
    fn a_net_is_referenced_by_its_name_too() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let p = Project::load(&board).unwrap();
        let name = p
            .conn
            .blocks
            .values()
            .find(|b| b.id.as_str() == "top")
            .unwrap()
            .nets[&Id::parse("sda", "net").unwrap()]
            .item
            .as_ref()
            .unwrap()
            .name
            .clone();
        let got = resolve(&p, &format!("top/{name}")).unwrap();
        assert_eq!((got.kind, got.owner.as_str()), (Kind::Net, "top/sda"));
    }

    #[test]
    fn distances_count_edits() {
        assert_eq!(distance("top/r1", "top/r1"), 0);
        assert_eq!(distance("top/r2", "top/r1"), 1);
        assert_eq!(distance("tpo/r1", "top/r1"), 2);
        assert_eq!(distance("", "abc"), 3);
    }
}
