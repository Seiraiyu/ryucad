//! Unrouting (ryueda 17.A, design 1358, #1546): copper removed back to
//! its junctions, its connections left as ratsnest. The walk runs over
//! the copper's contact graph, item by item: from a part's pads (or a
//! named track or via) it takes each track and via it meets and goes on
//! through it, unless the item is locked, touches a pour, a copper graphic
//! or a hole, or meets three items or more (a junction): those stay. A
//! pad of another part ends the walk. An uncertain contact counts as a
//! contact, so the walk removes less, never more. It adds nothing: no
//! track or via is ever routed here. The answer lists what the walk met
//! and kept, and why (#1682).

use super::cmd::board_of;
use super::connect::Connectivity;
use super::file::{TRACKS, VIAS, route_path};
use super::layout::{Built, Key};
use super::route::{answer, start};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, commit};
use ryu_copper::connect::Node;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// An item of the board's copper, whatever its layers or pieces.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Thing {
    Pad {
        occ: String,
        pad: String,
    },
    Track(String),
    Via(String),
    /// A pour's piece, a graphic, a hole: by its board reference.
    Other(String),
}

impl Thing {
    pub fn of(b: &Built, k: &Key) -> Thing {
        match k {
            Key::Pad { occ, pad, .. } | Key::PadDrill { occ, pad } => Thing::Pad {
                occ: occ.clone(),
                pad: pad.clone(),
            },
            Key::Track(t) => Thing::Track(t.clone()),
            Key::Via(v, _) | Key::ViaDrill(v) => Thing::Via(v.clone()),
            other => Thing::Other(b.reference(other)),
        }
    }

    /// Its board reference, for answers.
    pub fn reference(&self, b: &Built) -> String {
        match self {
            Thing::Pad { occ, pad } => b
                .pads
                .get(&(occ.clone(), pad.clone()))
                .map(|p| p.reference.clone())
                .unwrap_or_else(|| format!("{}:{occ}/{pad}", b.board)),
            Thing::Track(t) => format!("{}:track/{t}", b.board),
            Thing::Via(v) => format!("{}:via/{v}", b.board),
            Thing::Other(r) => r.clone(),
        }
    }

    pub fn routed(&self) -> bool {
        matches!(self, Thing::Track(_) | Thing::Via(_))
    }
}

/// The board's items and what each touches.
pub struct Graph {
    pub touches: BTreeMap<Thing, BTreeSet<Thing>>,
    /// Each item's claimed net.
    pub net: BTreeMap<Thing, Option<String>>,
}

impl Graph {
    pub fn of(c: &Connectivity) -> Graph {
        let b = &c.built;
        let cu = &c.copper;
        let mut owner: BTreeMap<Node<Key>, Thing> = BTreeMap::new();
        let mut net: BTreeMap<Thing, Option<String>> = BTreeMap::new();
        for (k, it) in &b.layout.items {
            let t = Thing::of(b, k);
            net.entry(t.clone()).or_insert_with(|| it.net.clone());
            for i in 0..cu.pieces(k) {
                owner.insert(Node::Piece(k.clone(), i), t.clone());
            }
        }
        for k in b.layout.holes.keys() {
            let t = Thing::of(b, k);
            net.entry(t.clone()).or_insert(None);
            owner.insert(Node::Hole(k.clone()), t);
        }
        let mut touches: BTreeMap<Thing, BTreeSet<Thing>> = BTreeMap::new();
        let mut join = |a: &Thing, z: &Thing| {
            if a != z {
                touches.entry(a.clone()).or_default().insert(z.clone());
                touches.entry(z.clone()).or_default().insert(a.clone());
            }
        };
        for (node, t) in &owner {
            for m in cu.contacts(node) {
                if let Some(u) = owner.get(&m) {
                    join(t, u);
                }
            }
        }
        for u in cu.uncertain() {
            if let (Some(a), Some(z)) = (owner.get(&u.a), owner.get(&u.b)) {
                join(a, z);
            }
        }
        Graph { touches, net }
    }

    fn around(&self, t: &Thing) -> impl Iterator<Item = &Thing> {
        self.touches.get(t).into_iter().flatten()
    }

    /// Whether the walk may take `t`: a track or via, not locked, touching
    /// nothing but pads, tracks and vias, and meeting at most two items.
    pub(crate) fn takes(&self, t: &Thing, locked: &BTreeSet<Thing>) -> bool {
        t.routed()
            && !locked.contains(t)
            && !self.around(t).any(|u| matches!(u, Thing::Other(_)))
            && self.around(t).count() <= 2
    }

    /// Every track and via the walk takes: `seeds` whatever they are, then
    /// what it meets from them and from `starts` (pads, never taken).
    pub fn walk(
        &self,
        starts: &BTreeSet<Thing>,
        seeds: &BTreeSet<Thing>,
        locked: &BTreeSet<Thing>,
    ) -> BTreeSet<Thing> {
        let mut gone: BTreeSet<Thing> = seeds.clone();
        let mut todo: Vec<Thing> = seeds.iter().cloned().collect();
        for s in starts {
            for u in self.around(s) {
                if !starts.contains(u) && !gone.contains(u) && self.takes(u, locked) {
                    gone.insert(u.clone());
                    todo.push(u.clone());
                }
            }
        }
        while let Some(t) = todo.pop() {
            let next: Vec<Thing> = self
                .around(&t)
                .filter(|u| !gone.contains(*u) && !starts.contains(*u) && self.takes(u, locked))
                .cloned()
                .collect();
            for u in next {
                gone.insert(u.clone());
                todo.push(u);
            }
        }
        gone
    }

    /// Why the walk won't take `t` (#1682): `{why, by?}`, `why` one of
    /// `locked`, `pour`, `hole`, `graphic` (what it touches, in `by`) or
    /// `junction` (it meets three items or more, in `by`); `None` when it
    /// would take it, or when it isn't a track or via.
    pub(crate) fn why_kept(&self, t: &Thing, locked: &BTreeSet<Thing>, b: &Built) -> Option<Value> {
        if !t.routed() {
            return None;
        }
        if locked.contains(t) {
            return Some(json!({"why": "locked"}));
        }
        let others: Vec<String> = self
            .around(t)
            .filter(|u| matches!(u, Thing::Other(_)))
            .map(|u| u.reference(b))
            .collect();
        if let Some(first) = others.first() {
            let why = if first.contains(":pour/") {
                "pour"
            } else if first.contains(":hole/") {
                "hole"
            } else {
                "graphic"
            };
            return Some(json!({"why": why, "by": others}));
        }
        let met: Vec<String> = self.around(t).map(|u| u.reference(b)).collect();
        (met.len() > 2).then(|| json!({"why": "junction", "by": met}))
    }

    /// [`Graph::why_kept`] as an answer lists it: `{ref, why, by?, run}`,
    /// `run` the commands that take `t` off the board, in order (#1916). A
    /// locked item is unlocked first; what else `t` touches (`by`) stays.
    pub(crate) fn kept(&self, t: &Thing, locked: &BTreeSet<Thing>, b: &Built) -> Option<Value> {
        let mut w = self.why_kept(t, locked, b)?;
        let (kind, id) = match t {
            Thing::Track(x) => ("track", x),
            Thing::Via(x) => ("via", x),
            Thing::Pad { .. } | Thing::Other(_) => return None,
        };
        let cmd = |op: &str| format!("ryueda board {kind} {op} {} {id}", b.board);
        let mut run = Vec::new();
        if locked.contains(t) {
            run.push(cmd("edit") + " --unlock");
        }
        run.push(cmd("delete"));
        w["ref"] = json!(t.reference(b));
        w["run"] = json!(run);
        Some(w)
    }

    /// The tracks and vias the walk met (next to `starts` or to what it
    /// took, `gone`) and kept, each as [`Graph::kept`] says it (#1682).
    pub fn kept_by(
        &self,
        starts: &BTreeSet<Thing>,
        gone: &BTreeSet<Thing>,
        locked: &BTreeSet<Thing>,
        b: &Built,
    ) -> Vec<Value> {
        let met: BTreeSet<&Thing> = starts
            .iter()
            .chain(gone)
            .flat_map(|s| self.around(s))
            .filter(|u| u.routed() && !gone.contains(*u))
            .collect();
        met.into_iter()
            .filter_map(|t| self.kept(t, locked, b))
            .collect()
    }

    /// The pads of `occs`.
    pub(crate) fn pads_of(&self, occs: &[String]) -> BTreeSet<Thing> {
        self.net
            .keys()
            .filter(|t| matches!(t, Thing::Pad { occ, .. } if occs.contains(occ)))
            .cloned()
            .collect()
    }

    /// The tracks and vias touching a pad of `occs`.
    pub fn first_hop(&self, occs: &[String]) -> BTreeSet<Thing> {
        self.pads_of(occs)
            .iter()
            .flat_map(|p| self.around(p).filter(|u| u.routed()).cloned())
            .collect()
    }

    /// Whether `t` touches a pad of `occs` that claims `t`'s net.
    pub fn reaches(&self, t: &Thing, occs: &[String]) -> bool {
        let Some(net) = self.net.get(t).cloned().flatten() else {
            return false;
        };
        self.around(t).any(|u| {
            matches!(u, Thing::Pad { occ, .. } if occs.contains(occ))
                && self.net.get(u).and_then(Option::as_deref) == Some(net.as_str())
        })
    }

    /// Every track and via the walk takes from the pads of `occs`.
    pub fn from_parts(&self, occs: &[String], locked: &BTreeSet<Thing>) -> BTreeSet<Thing> {
        self.walk(&self.pads_of(occs), &BTreeSet::new(), locked)
    }
}

/// The board's locked tracks and vias.
pub(crate) fn locked(b: &super::load::BoardFiles) -> BTreeSet<Thing> {
    let mut out = BTreeSet::new();
    for (id, t) in &b.tracks {
        if t.item.as_ref().is_ok_and(|t| t.locked) {
            out.insert(Thing::Track(id.to_string()));
        }
    }
    for (id, v) in &b.vias {
        if v.item.as_ref().is_ok_and(|v| v.locked) {
            out.insert(Thing::Via(id.to_string()));
        }
    }
    out
}

/// The writes deleting `gone`'s tracks and vias.
pub(crate) fn deletes(id: &Id, gone: &BTreeSet<Thing>) -> Result<Writes> {
    let mut w = Writes::default();
    for t in gone {
        match t {
            Thing::Track(x) => w.delete(route_path(id, TRACKS, &Id::parse(x, "track")?)),
            Thing::Via(x) => w.delete(route_path(id, VIAS, &Id::parse(x, "via")?)),
            _ => {}
        }
    }
    Ok(w)
}

/// `{tracks, vias}` by reference.
pub(crate) fn listed(b: &Built, set: &BTreeSet<Thing>) -> Value {
    let pick = |f: fn(&Thing) -> bool| -> Vec<String> {
        set.iter()
            .filter(|t| f(t))
            .map(|t| t.reference(b))
            .collect()
    };
    json!({
        "tracks": pick(|t| matches!(t, Thing::Track(_))),
        "vias": pick(|t| matches!(t, Thing::Via(_))),
    })
}

/// The open connections of `nets`, each with its `ratsnest:<net>:<n>`
/// name, as `board route --connection` takes it.
pub(crate) fn open_of(c: &super::drc::BoardCheck, nets: &BTreeSet<String>) -> Vec<Value> {
    let mut out = Vec::new();
    for o in c.conn.report.opens.iter().filter(|o| nets.contains(&o.net)) {
        for (k, x) in super::connect::connections(&c.conn, o).iter().enumerate() {
            let mut v = super::connect::connection_json(&c.conn, x);
            v["net"] = json!(o.net);
            v["connection"] = json!(format!("ratsnest:{}:{k}", o.net));
            out.push(v);
        }
    }
    out
}

fn not_found(id: &Id, what: &str) -> Error {
    Error::new(Code::NotFound, format!("board {id} has no {what}")).with("ref", what)
}

fn unlocked(t: Thing, lock: &BTreeSet<Thing>, what: &str) -> Result<Thing> {
    if lock.contains(&t) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{what} is locked; unlock it first (`board track edit` or `board via edit` --unlock)"),
        )
        .with("ref", what));
    }
    Ok(t)
}

/// `board.unroute` (ryueda 17.A): copper back to its junctions. `what`
/// holds parts (`C4`), pads (`C4/2`), `track/<id>` and `via/<id>`;
/// `nets` removes every unlocked track and via of each net. One change.
pub fn unroute(
    session: &mut Session,
    board: &str,
    what: &[String],
    nets: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    if what.is_empty() && nets.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            "name parts (C4), pads (C4/2), track/<id> or via/<id>, or give --net",
        )
        .with("param", "what"));
    }
    let p = session.project();
    let b = &p.boards[&id];
    let file = board_of(b)?;
    let lock = locked(b);
    let (_, occs) = super::occ::occurrences(p, &file.design)?;
    let all_nets = super::route::nets(p, &file.design)?;
    let mut net_names = BTreeSet::new();
    net_names.extend(super::route::net_list(&all_nets, &file.design, nets)?);
    let mut parts = Vec::new();
    let mut named: Vec<(Option<Thing>, String)> = Vec::new();
    for w in what {
        if let Some(t) = w.strip_prefix("track/") {
            if !b.tracks.contains_key(&Id::parse(t, "track")?) {
                return Err(not_found(&id, w));
            }
            named.push((
                Some(unlocked(Thing::Track(t.to_owned()), &lock, w)?),
                w.clone(),
            ));
        } else if let Some(v) = w.strip_prefix("via/") {
            if !b.vias.contains_key(&Id::parse(v, "via")?) {
                return Err(not_found(&id, w));
            }
            named.push((
                Some(unlocked(Thing::Via(v.to_owned()), &lock, w)?),
                w.clone(),
            ));
        } else if let Ok(o) = super::occ::resolve(&occs, &file.design, w) {
            // A part, by designator or occurrence reference (`s1/u1`).
            parts.push(o.reference.clone());
        } else if w.contains('/') {
            // Else a pad, in the board's own form (`U1/5`).
            named.push((None, w.clone()));
        } else {
            return Err(super::occ::resolve(&occs, &file.design, w).unwrap_err());
        }
    }
    let c = session.board_check(&id)?;
    let built = &c.conn.built;
    let g = Graph::of(&c.conn);
    let mut starts = g.pads_of(&parts);
    let mut gone = g.from_parts(&parts, &lock);
    for (t, w) in named {
        match t {
            Some(t) => gone.extend(g.walk(&BTreeSet::new(), &[t].into(), &lock)),
            None => {
                // A pad, by its board reference.
                let full = format!("{id}:{w}");
                let pad = g
                    .net
                    .keys()
                    .find(|t| matches!(t, Thing::Pad { .. }) && t.reference(built) == full)
                    .cloned()
                    .ok_or_else(|| not_found(&id, &w))?;
                starts.insert(pad.clone());
                gone.extend(g.walk(&[pad].into(), &BTreeSet::new(), &lock));
            }
        }
    }
    for (t, n) in &g.net {
        if t.routed() && !lock.contains(t) && n.as_ref().is_some_and(|n| net_names.contains(n)) {
            gone.insert(t.clone());
        }
    }
    let kept = g.kept_by(&starts, &gone, &lock, built);
    let affected: BTreeSet<String> = gone
        .iter()
        .filter_map(|t| g.net.get(t).cloned().flatten())
        .collect();
    let removed = listed(built, &gone);
    drop(c);
    if !gone.is_empty() {
        commit(
            session,
            &format!("board {id} unroute"),
            deletes(&id, &gone)?,
        )?;
    }
    let after = session.board_check(&id)?;
    let open = open_of(&after, &affected);
    drop(after);
    Ok(answer(
        session,
        &id,
        json!({"removed": removed, "kept": kept, "open": open}),
        before,
    ))
}

/// `board.swap` (ryueda 17.A, #1546): a placed part's library component
/// or footprint replaced. Copper at its old pads stays where it still
/// touches the new pad of its net with no new DRC error naming it; the
/// rest goes back to its junctions. Every connection left open is
/// answered as ratsnest. One change, across the component's file and the
/// board. Judged on the project as it would be, not in the session's dry
/// mode, so the global `--dry-run` wraps it.
pub fn swap(
    session: &mut Session,
    board: &str,
    reference: &str,
    of: Option<&str>,
    footprint: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    if of.is_none() && footprint.is_none() {
        return Err(Error::new(
            Code::InvalidParam,
            "give --of (a library component) or --footprint (one of its footprints)",
        )
        .with("param", "of"));
    }
    let p = session.project();
    let b = &p.boards[&id];
    let design = board_of(b)?.design.clone();
    let (n, occs) = super::occ::occurrences(p, &design)?;
    let o = super::occ::resolve(&occs, &design, reference)?;
    if !b.placements.contains_key(&o.reference) {
        return Err(Error::new(
            Code::SwapNotPlaced,
            format!(
                "board {id} doesn't place {reference}; place it first, or change its component with `component edit`"
            ),
        )
        .with("board", id.as_str())
        .with("ref", reference));
    }
    let flat = n
        .occurrences
        .iter()
        .find(|x| super::occ::local(&design, &x.reference) == o.reference)
        .ok_or_else(|| Error::new(Code::NotFound, format!("no occurrence {reference}")))?;
    let (block, cid) = (flat.block.clone(), flat.component.clone());
    // Every occurrence of the component this board places swaps with it.
    let mine: Vec<String> = n
        .occurrences
        .iter()
        .filter(|x| x.block == block && x.component == cid)
        .map(|x| super::occ::local(&design, &x.reference))
        .filter(|r| b.placements.contains_key(r))
        .collect();
    let was: BTreeMap<String, BTreeMap<String, String>> = occs
        .iter()
        .filter(|x| mine.contains(&x.reference))
        .map(|x| (x.reference.clone(), x.nets.clone()))
        .collect();
    let lock = locked(b);
    // The component as it will be.
    let target = format!("{block}/{cid}");
    let (bf, _, mut comp) = crate::partcmd::component(p, &target)?;
    let fields = crate::partcmd::ComponentFields {
        of: of.map(str::to_owned),
        footprint: footprint.map(str::to_owned),
        ..Default::default()
    };
    crate::partcmd::fill(p, &mut comp, &fields)?;
    let mut w = Writes::default();
    w.put(
        crate::design::part_path(&bf.id, crate::design::Part::Component, &cid),
        &comp,
        crate::conn::COMPONENT_KIND,
    );
    let c = session.board_check(&id)?;
    let touched = Graph::of(&c.conn).first_hop(&mine);
    drop(c);
    // Judged on the project as it would be.
    let q = crate::write::proposed(session, &w)?;
    let after = super::drc::check(&q, &q.boards[&id])?;
    let g = Graph::of(&after.conn);
    let old: BTreeSet<&str> = before
        .iter()
        .flat_map(|b| b.iter())
        .map(|f| f.id.as_str())
        .collect();
    let built = &after.conn.built;
    let (kept, lost): (BTreeSet<Thing>, BTreeSet<Thing>) = touched.into_iter().partition(|t| {
        let r = t.reference(built);
        g.reaches(t, &mine)
            && !after
                .findings
                .iter()
                .any(|f| f.is_error() && !old.contains(f.id.as_str()) && f.refs.contains(&r))
    });
    // Lost copper the walk wouldn't take (locked, a junction, touching a
    // pour or a graphic) stays and is named as stranded: the swap removes
    // less, never more (review of 17.A).
    let (seeds, held): (BTreeSet<Thing>, BTreeSet<Thing>) =
        lost.into_iter().partition(|t| g.takes(t, &lock));
    let gone = g.walk(&BTreeSet::new(), &seeds, &lock);
    let mut affected: BTreeSet<String> = gone
        .iter()
        .chain(kept.iter())
        .filter_map(|t| g.net.get(t).cloned().flatten())
        .collect();
    for nets in was.values() {
        affected.extend(nets.values().cloned());
    }
    let kept_json = listed(built, &kept);
    let held_json = (!held.is_empty()).then(|| listed(built, &held));
    let held_why: Vec<Value> = held
        .iter()
        .filter_map(|t| g.kept(t, &lock, built))
        .collect();
    let removed = listed(built, &gone);
    // Pads whose net changed.
    let (_, now) = super::occ::occurrences(&q, &design)?;
    let mut pads = Vec::new();
    for x in now.iter().filter(|x| mine.contains(&x.reference)) {
        let before_nets = &was[&x.reference];
        let keys: BTreeSet<&String> = before_nets.keys().chain(x.nets.keys()).collect();
        for k in keys {
            let (a, z) = (before_nets.get(k), x.nets.get(k));
            if a != z {
                pads.push(json!({"occurrence": x.reference, "pad": k, "was": a, "now": z}));
            }
        }
    }
    let swapped = json!({
        "occurrences": mine,
        "component": target,
        "of": comp.of,
        "footprint": comp.footprint,
    });
    drop(after);
    drop(q);
    w.0.extend(deletes(&id, &gone)?.0);
    // #1917: the files it writes, those whose bytes change. The part is the
    // design's, so a swap that takes no copper leaves every file of the
    // board, and so its revision, as they were.
    let own = format!("boards/{id}/");
    let wrote: BTreeSet<String> = {
        let files = session.files();
        w.0.iter()
            .filter(|(path, text)| {
                files.get(path).map(|f| &f[..]) != text.as_ref().map(String::as_bytes)
            })
            .map(|(path, _)| path.clone())
            .collect()
    };
    let board_changed = wrote.iter().any(|p| p.starts_with(&own));
    commit(session, &format!("board {id} swap {reference}"), w)?;
    let checked = session.board_check(&id)?;
    let open = open_of(&checked, &affected);
    drop(checked);
    let mut made = json!({
        "swapped": swapped,
        "kept": kept_json,
        "removed": removed,
        "pads": pads,
        "open": open,
        "wrote": wrote,
        "board_changed": board_changed,
    });
    if let Some(h) = held_json {
        made["stranded"] = h;
        made["stranded_why"] = json!(held_why);
    }
    Ok(answer(session, &id, made, before))
}

/// What a board watches of a component's change: the board, the
/// occurrences of the component it places, and the tracks and vias at
/// their pads.
pub(crate) type Watched = (Id, Vec<String>, BTreeSet<Thing>);

/// Before a component's change: per board, the occurrences of
/// `block`/`cid` it places and the tracks and vias at their pads.
pub(crate) fn watch(session: &mut Session, block: &Id, cid: &Id) -> Vec<Watched> {
    let ids: Vec<Id> = session.project().boards.keys().cloned().collect();
    let mut out = Vec::new();
    for id in ids {
        let p = session.project();
        let b = &p.boards[&id];
        let Ok(file) = board_of(b) else {
            continue;
        };
        let design = file.design.clone();
        let Ok(n) = crate::netlist::flatten(p, &design) else {
            continue;
        };
        let mine: Vec<String> = n
            .occurrences
            .iter()
            .filter(|x| &x.block == block && &x.component == cid)
            .map(|x| super::occ::local(&design, &x.reference))
            .filter(|r| b.placements.contains_key(r))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let Ok(c) = session.board_check(&id) else {
            continue;
        };
        let first = Graph::of(&c.conn).first_hop(&mine);
        if !first.is_empty() {
            out.push((id, mine, first));
        }
    }
    out
}

/// After it: each board's watched copper that no longer reaches a pad of
/// its net, with the commands that would tidy it.
pub(crate) fn stranded(session: &mut Session, watched: &[Watched], label: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for (id, mine, first) in watched {
        let Ok(c) = session.board_check(id) else {
            continue;
        };
        let g = Graph::of(&c.conn);
        let lost: BTreeSet<Thing> = first
            .iter()
            .filter(|t| !g.reaches(t, mine))
            .cloned()
            .collect();
        if lost.is_empty() {
            continue;
        }
        let mut v = listed(&c.conn.built, &lost);
        v["board"] = json!(id.as_str());
        v["hint"] = json!(format!(
            "this copper no longer reaches {label}'s pads: `ryueda board unroute {id} {label}` removes it to its junctions; `ryueda board swap {id} {label} --of …` makes such a change and tidies it in one step"
        ));
        out.push(v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    fn ids(set: &BTreeSet<Thing>) -> Vec<String> {
        set.iter().map(|t| format!("{t:?}")).collect()
    }

    #[test]
    fn a_pad_unroutes_to_the_next_junction() {
        let mut s = board(40 * MM, 20 * MM);
        // u1/1 -> t1 -> v1 -> t2 -> r1/1: a chain, all of it goes.
        // u1/2 -> t3, which tees into t4 between c1/1 and c2/1: t3 goes,
        // t4 (a junction: three items) stays.
        s.smd("u1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a"))
            .smd("r1", "1", (25 * MM, 5 * MM), (MM, MM), Some("a"))
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 5 * MM), (15 * MM, 5 * MM)],
            )
            .via("v1", "a", (15 * MM, 5 * MM), 300 * UM, 600 * UM)
            .track(
                "t2",
                "a",
                CopperLayer::Bottom,
                200 * UM,
                &[(15 * MM, 5 * MM), (25 * MM, 5 * MM)],
            )
            .smd("u1", "2", (5 * MM, 12 * MM), (MM, MM), Some("b"))
            .smd("c1", "1", (20 * MM, 15 * MM), (MM, MM), Some("b"))
            .smd("c2", "1", (30 * MM, 15 * MM), (MM, MM), Some("b"))
            .track(
                "t3",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 12 * MM), (25 * MM, 12 * MM), (25 * MM, 15 * MM)],
            )
            .track(
                "t4",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[(20 * MM, 15 * MM), (30 * MM, 15 * MM)],
            );
        let c = crate::board::connect::connect("b", &s);
        let g = Graph::of(&c);
        let gone = g.from_parts(&["u1".to_owned()], &BTreeSet::new());
        assert_eq!(
            ids(&gone),
            vec![
                "Track(\"t1\")",
                "Track(\"t2\")",
                "Track(\"t3\")",
                "Via(\"v1\")"
            ]
        );
        // #1682: what the walk met and kept, and why.
        let starts = g.pads_of(&["u1".to_owned()]);
        let kept = g.kept_by(&starts, &gone, &BTreeSet::new(), &c.built);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["ref"], "b:track/t4", "{kept:?}");
        assert_eq!(kept[0]["why"], "junction", "{kept:?}");
        assert_eq!(
            kept[0]["run"],
            json!(["ryueda board track delete b t4"]),
            "{kept:?}"
        );
        assert_eq!(kept[0]["by"].as_array().unwrap().len(), 3, "{kept:?}");
    }

    /// A plated hole the walk meets keeps the track, as `hole` (review
    /// of 23.A: an unplated one touches no copper).
    #[test]
    fn a_plated_hole_keeps_its_track() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("u1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a"))
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 5 * MM), (15 * MM, 5 * MM)],
            )
            .hole("h1", (15 * MM, 5 * MM), MM);
        for h in &mut s.holes {
            h.plated = true;
        }
        let c = crate::board::connect::connect("b", &s);
        let g = Graph::of(&c);
        let gone = g.from_parts(&["u1".to_owned()], &BTreeSet::new());
        let kept = g.kept_by(
            &g.pads_of(&["u1".to_owned()]),
            &gone,
            &BTreeSet::new(),
            &c.built,
        );
        assert!(gone.is_empty(), "{:?} {kept:?}", ids(&gone));
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["why"], "hole", "{kept:?}");
        assert_eq!(
            kept[0]["run"],
            json!(["ryueda board track delete b t1"]),
            "{kept:?}"
        );
    }

    #[test]
    fn kept_copper_says_what_it_touches() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("u1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a"))
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 5 * MM), (15 * MM, 5 * MM)],
            )
            // A footprint's copper graphic: the same `Thing::Other` path
            // a pour takes (an unplated hole touches no copper here).
            .copper_graphic("x1", "g1", 0, (15 * MM, 5 * MM), (MM, MM));
        let c = crate::board::connect::connect("b", &s);
        let g = Graph::of(&c);
        let gone = g.from_parts(&["u1".to_owned()], &BTreeSet::new());
        assert!(gone.is_empty(), "{:?}", ids(&gone));
        let kept = g.kept_by(
            &g.pads_of(&["u1".to_owned()]),
            &gone,
            &BTreeSet::new(),
            &c.built,
        );
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["ref"], "b:track/t1", "{kept:?}");
        assert_eq!(kept[0]["why"], "graphic", "{kept:?}");
        assert_eq!(
            kept[0]["run"],
            json!(["ryueda board track delete b t1"]),
            "{kept:?}"
        );
        let by = kept[0]["by"].as_array().unwrap();
        assert!(
            by.len() == 1 && by[0].as_str().is_some_and(|r| r.contains("graphic")),
            "{kept:?}"
        );
    }

    #[test]
    fn locked_copper_stops_the_walk() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("u1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a"))
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 5 * MM), (15 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(15 * MM, 5 * MM), (25 * MM, 5 * MM)],
            );
        let c = crate::board::connect::connect("b", &s);
        let g = Graph::of(&c);
        let locked: BTreeSet<Thing> = [Thing::Track("t2".into())].into();
        assert_eq!(
            ids(&g.from_parts(&["u1".to_owned()], &locked)),
            vec!["Track(\"t1\")"]
        );
        let gone = g.from_parts(&["u1".to_owned()], &locked);
        let kept = g.kept_by(&g.pads_of(&["u1".to_owned()]), &gone, &locked, &c.built);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(
            (&kept[0]["ref"], &kept[0]["why"]),
            (&json!("b:track/t2"), &json!("locked"))
        );
        assert_eq!(
            ids(&g.from_parts(&["u1".to_owned()], &BTreeSet::new())),
            vec!["Track(\"t1\")", "Track(\"t2\")"]
        );
    }

    #[test]
    fn first_hop_copper_and_whether_it_still_reaches_a_pad_of_its_net() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd(
            "c4",
            "2",
            (10 * MM, 10 * MM),
            (900 * UM, 950 * UM),
            Some("ss"),
        )
        .track(
            "t1",
            "ss",
            CopperLayer::Top,
            250 * UM,
            &[(10 * MM, 10 * MM), (20 * MM, 10 * MM)],
        )
        .track(
            "t2",
            "ss",
            CopperLayer::Top,
            250 * UM,
            &[(20 * MM, 10 * MM), (20 * MM, 15 * MM)],
        );
        let g = Graph::of(&crate::board::connect::connect("b", &s));
        let first = g.first_hop(&["c4".to_owned()]);
        assert_eq!(first, [Thing::Track("t1".into())].into());
        assert!(g.reaches(&Thing::Track("t1".into()), &["c4".to_owned()]));
        // The pad moved 2 mm away, as a new footprint might put it.
        let mut s2 = board(40 * MM, 20 * MM);
        s2.smd(
            "c4",
            "2",
            (8 * MM, 10 * MM),
            (900 * UM, 950 * UM),
            Some("ss"),
        )
        .track(
            "t1",
            "ss",
            CopperLayer::Top,
            250 * UM,
            &[(10 * MM, 10 * MM), (20 * MM, 10 * MM)],
        );
        let g2 = Graph::of(&crate::board::connect::connect("b", &s2));
        assert!(!g2.reaches(&Thing::Track("t1".into()), &["c4".to_owned()]));
        // Another net's pad there isn't a reach.
        let mut s3 = board(40 * MM, 20 * MM);
        s3.smd(
            "c4",
            "2",
            (10 * MM, 10 * MM),
            (900 * UM, 950 * UM),
            Some("gnd"),
        )
        .track(
            "t1",
            "ss",
            CopperLayer::Top,
            250 * UM,
            &[(10 * MM, 10 * MM), (20 * MM, 10 * MM)],
        );
        let g3 = Graph::of(&crate::board::connect::connect("b", &s3));
        assert!(!g3.reaches(&Thing::Track("t1".into()), &["c4".to_owned()]));
    }
}
