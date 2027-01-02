//! DRC (design 732): a board's findings, ERC's shape, from its shapes,
//! its copper's connectivity against the design's netlist, and its
//! preset's rules. Every topology decision is `ryu-copper`'s exact
//! predicate; a rule a bound can't decide is reported, never dropped.

use super::connect::{self, Connectivity};
use super::layout::Key;
use super::load::BoardFiles;
use super::occ::{self, Occ};
use super::preset::{self, HoleKind, Preset};
use super::rules::{Apart, On, Rules};
use super::shapes::BoardShapes;
use crate::error::{Code, Result};
use crate::fault::Severity;
use crate::project::Project;
use rayon::prelude::*;
use ryu_board::geom::{Edge, Nm, Pen, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::connect::{IslandId, Node, Placement};
use ryu_copper::layout::HoleShape;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_copper::poly::{self, FlattenOptions};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// One finding on a board.
#[derive(Debug, PartialEq, Serialize)]
pub struct Finding {
    pub id: String,
    pub code: Code,
    pub severity: Severity,
    pub board: String,
    pub refs: Vec<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub details: Value,
    /// The waiver that waives it (`rules.json`'s), when it holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waived: Option<Value>,
    /// Whether an import's source carried it (ryueda 22.C, #1552): `true`
    /// when a record holds it no worse, `false` when it got worse. Marked
    /// on read (`import::carried::mark`), never cached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_source: Option<bool>,
    /// The recorded measurement of a carried finding that got worse.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<i64>,
}

#[cfg(test)]
thread_local! {
    /// How many findings this thread cloned (a test's count, ryueda 21.D).
    pub(crate) static CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many board checks this thread built from nothing (ryueda
    /// 23.E): every whole check, a kept one's first build included, goes
    /// through [`check_shapes`].
    pub(crate) static FRESH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Clone for Finding {
    fn clone(&self) -> Finding {
        #[cfg(test)]
        CLONES.with(|c| c.set(c.get() + 1));
        Finding {
            id: self.id.clone(),
            code: self.code,
            severity: self.severity,
            board: self.board.clone(),
            refs: self.refs.clone(),
            message: self.message.clone(),
            details: self.details.clone(),
            waived: self.waived.clone(),
            from_source: self.from_source,
            was: self.was,
        }
    }
}

impl Finding {
    /// An error not waived.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error && self.waived.is_none()
    }
}

/// The ID of a footprint's own art's `silk_over_pad` warning (ryueda
/// 16.B): its refs and a mark, so it is never its designator's error's.
pub fn own_art_id(code: Code, board: &str, refs: &[String]) -> String {
    let mut r = refs.to_vec();
    r.push("#own_art".to_owned());
    finding_id(code, board, &r)
}

/// Whether `id` is the ID a finding of `code` and `refs` on `board` has:
/// its plain one, or its own art's (16.B).
pub fn is_finding_id(id: &str, code: Code, board: &str, refs: &[String]) -> bool {
    finding_id(code, board, refs) == id
        || (code == Code::SilkOverPad && own_art_id(code, board, refs) == id)
        || (code == Code::TestpointStyle
            && super::testpoint::FACTS
                .iter()
                .any(|f| super::testpoint::fact_id(board, refs, f) == id))
}

/// A finding's stable ID: 16 hex digits of BLAKE3 over its code, board
/// and sorted references.
pub fn finding_id(code: Code, board: &str, refs: &[String]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.board-finding.1\0");
    h.update(json!(code).as_str().unwrap_or_default().as_bytes());
    h.update(b"\0");
    h.update(board.as_bytes());
    let mut sorted: Vec<&String> = refs.iter().collect();
    sorted.sort();
    for r in sorted {
        h.update(b"\0");
        h.update(r.as_bytes());
    }
    h.finalize().to_hex()[..16].to_owned()
}

/// A finding; its references sorted.
pub fn finding(
    code: Code,
    severity: Severity,
    board: &str,
    mut refs: Vec<String>,
    message: String,
    details: Value,
) -> Finding {
    refs.sort();
    refs.dedup();
    Finding {
        id: finding_id(code, board, &refs),
        code,
        severity,
        board: board.to_owned(),
        refs,
        message,
        details,
        waived: None,
        from_source: None,
        was: None,
    }
}

/// One finding per ID, the IDs' order kept: a later finding with an ID
/// already seen is folded into the first as `details.also` (its message
/// and details), so an answer's IDs are unique and nothing is dropped.
/// [`unique`] by pointer (ryueda 21.C): a finding no other shares its ID
/// with is the very one given; only a folded one is made again.
///
/// `f` is sorted by [`order`], and an ID hashes a finding's code, board
/// and references, so the findings of one ID lie together: a check's are
/// of one board, and those of one code and references sort as neighbours.
/// Folding is then one pass over neighbours, with no map of every ID
/// (ryueda 21.C, plan 1478 addendum 5).
fn unique_arcs(f: &[Arc<Finding>]) -> Vec<Arc<Finding>> {
    let mut out: Vec<Arc<Finding>> = Vec::with_capacity(f.len());
    let mut i = 0;
    while i < f.len() {
        let mut j = i + 1;
        while j < f.len() && f[j].id == f[i].id {
            j += 1;
        }
        if j == i + 1 {
            out.push(f[i].clone());
        } else {
            let group: Vec<Finding> = f[i..j].iter().map(|x| (**x).clone()).collect();
            out.push(Arc::new(unique(group).pop().expect("one ID, one finding")));
        }
        i = j;
    }
    debug_assert!(
        {
            let mut seen = std::collections::HashSet::new();
            out.iter().all(|x| seen.insert(x.id.as_str()))
        },
        "findings of one ID apart in the sorted order"
    );
    out
}

pub fn unique(f: Vec<Finding>) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::with_capacity(f.len());
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    for x in f {
        match at.get(&x.id) {
            Some(&i) => {
                let first = &mut out[i];
                if !first.details.is_object() {
                    first.details = json!({});
                }
                let also = first.details["also"].take();
                let mut list = match also {
                    Value::Array(l) => l,
                    _ => Vec::new(),
                };
                list.push(json!({"message": x.message, "details": x.details}));
                first.details["also"] = json!(list);
            }
            None => {
                at.insert(x.id.clone(), out.len());
                out.push(x);
            }
        }
    }
    out
}

/// By code, then references.
pub fn sort(f: &mut [Finding]) {
    f.sort_by(order);
}

/// The findings' order: by code's name, then references. A code's name is
/// printed only when two codes differ (ryueda 21.C: printing it every
/// comparison was most of the merge). Regional findings of the same
/// references go by place, then layer (ryueda 16.H): an edit keeps one of
/// a track's slivers and judges the next again, so the order they were
/// made in isn't a rebuild's. User rules' of one thing go by rule, for the
/// same reason (ryueda 16.I).
fn order(a: &Finding, b: &Finding) -> std::cmp::Ordering {
    if a.code == b.code {
        return a.refs.cmp(&b.refs).then_with(|| {
            if a.code == Code::LintRule {
                let of = |f: &Finding| f.details["limit"].as_i64();
                return (a.details["rule"].as_str(), of(a))
                    .cmp(&(b.details["rule"].as_str(), of(b)));
            }
            if keep_of(a.code) != Some(Keep::Regional) {
                return std::cmp::Ordering::Equal;
            }
            let place = |f: &Finding| {
                let at = |k: usize| f.details["at"][k].as_i64();
                (at(0), at(1))
            };
            place(a).cmp(&place(b)).then_with(|| {
                a.details["layer"]
                    .as_str()
                    .cmp(&b.details["layer"].as_str())
            })
        });
    }
    (json!(a.code).as_str().unwrap_or_default(), &a.refs)
        .cmp(&(json!(b.code).as_str().unwrap_or_default(), &b.refs))
}

/// Two sorted runs as one, as a stable sort of `a` then `b` orders them:
/// on a tie, `a`'s first. The shorter run's entries find their places in
/// the longer by binary search, and the longer's lie between them moved
/// in runs (ryueda 21.C: an edit's few findings among a board's many).
fn merge_sorted<T: std::borrow::Borrow<Finding>>(a: Vec<T>, b: Vec<T>) -> Vec<T> {
    use std::cmp::Ordering::{Greater, Less};
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    // Where each of the shorter run's entries goes among the longer's:
    // before the first of `b` it doesn't follow (ties go to `a`), or
    // after the last of `a` it doesn't precede.
    let a_short = a.len() <= b.len();
    let (short, long) = if a_short { (&a, &b) } else { (&b, &a) };
    let mut at = Vec::with_capacity(short.len());
    let mut from = 0;
    for x in short {
        let x = x.borrow();
        let k = long[from..].partition_point(|y| {
            let o = order(y.borrow(), x);
            if a_short { o == Less } else { o != Greater }
        });
        from += k;
        at.push(from);
    }
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (short, long) = if a_short { (a, b) } else { (b, a) };
    let mut long = long.into_iter();
    let mut taken = 0;
    for (x, p) in short.into_iter().zip(at) {
        out.extend(long.by_ref().take(p - taken));
        taken = p;
        out.push(x);
    }
    out.extend(long);
    out
}

/// The board's notices (5.A) as findings, and the placements: every
/// occurrence with a footprint and no placement, every placement whose
/// occurrence is gone.
pub fn placements(board: &str, b: &BoardFiles, occs: &[Occ], s: &BoardShapes) -> Vec<Finding> {
    let mut out = Vec::new();
    for n in &s.notices {
        let occurrence = n.error.details["occurrence"].as_str().unwrap_or_default();
        out.push(finding(
            n.error.code,
            n.severity,
            board,
            vec![format!("{board}:{occurrence}")],
            n.error.message.clone(),
            n.error.details.clone(),
        ));
    }
    for o in occs {
        if o.footprint_ref.is_some() && !b.placements.contains_key(&o.reference) {
            out.push(finding(
                Code::BoardUnplaced,
                Severity::Error,
                board,
                vec![format!("{board}:{}", o.label())],
                format!(
                    "{} on {} isn't placed; `ryueda board place {board} {} --at X,Y`",
                    o.label(),
                    s.name,
                    o.reference
                ),
                json!({"occurrence": o.reference, "footprint": o.footprint_ref}),
            ));
        }
    }
    let known: BTreeSet<&str> = occs.iter().map(|o| o.reference.as_str()).collect();
    for occurrence in b.placements.keys() {
        if !known.contains(occurrence.as_str()) {
            out.push(finding(
                Code::BoardPlacementOrphan,
                Severity::Error,
                board,
                vec![format!("{board}:{occurrence}")],
                format!("the design has no occurrence {occurrence} any more; `ryueda board unplace {board} {occurrence}`"),
                json!({"occurrence": occurrence}),
            ));
        }
    }
    out
}

/// A point's reference.
fn point_refs(c: &Connectivity, keys: &[Key]) -> Vec<String> {
    keys.iter().map(|k| c.built.reference(k)).collect()
}

fn node_ref(c: &Connectivity, n: &ryu_copper::connect::Node<Key>) -> String {
    match n {
        ryu_copper::connect::Node::Piece(k, _) | ryu_copper::connect::Node::Hole(k) => {
            c.built.reference(k)
        }
    }
}

/// The compare's findings: opens (with the connections that would close
/// them), shorts, items claiming another net than their island's pads,
/// pads on no copper, and contacts the bounds leave open. `incomplete`
/// when a placement's pads were left out.
pub fn copper(c: &Connectivity, incomplete: bool) -> Vec<Finding> {
    copper_in(c, incomplete, &c.measured)
}

/// [`copper`], its opens' trees and padless copper's sharing `measured`
/// (#1451): padless copper's trees span its net's pad islands again.
fn copper_in(c: &Connectivity, incomplete: bool, measured: &connect::Measured) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let mut out = Vec::new();
    let stage = crate::profile::stage("copper.opens");
    for o in &c.report.opens {
        let refs: Vec<String> = o
            .islands
            .iter()
            .flat_map(|(_, ks)| point_refs(c, ks))
            .collect();
        let next: Vec<Value> = connect::connections_in(c, o, measured)
            .iter()
            .map(|x| connect::connection_json(c, x))
            .collect();
        out.push(finding(
            Code::NetOpen,
            Severity::Error,
            board,
            refs,
            format!(
                "net {} is open: its pads lie on {} islands",
                c.built.net_name(&o.net),
                o.islands.len()
            ),
            json!({
                "net": o.net,
                "net_name": c.built.net_name(&o.net),
                "islands": o.islands.iter().map(|(_, ks)| json!({"pads": point_refs(c, ks)})).collect::<Vec<_>>(),
                "connections": next,
                "incomplete": incomplete,
            }),
        ));
    }
    let mut mismatched: BTreeSet<usize> = BTreeSet::new();
    for s in &c.report.shorts {
        // ryueda 16.E: a jumper's or net tie's own copper between its
        // pads is the tie, not a short; an open jumper's is a mismatch.
        let nets: BTreeSet<&String> = s.nets.iter().map(|(n, _)| n).collect();
        if let Some(ts) = own_ties(c, &nets, &s.island) {
            for t in ts {
                tie_mismatch(c, t, &mut mismatched, &mut out);
            }
            continue;
        }
        let refs: Vec<String> = s
            .nets
            .iter()
            .flat_map(|(_, ks)| point_refs(c, ks))
            .chain(drawings_on(c, &s.island))
            .collect();
        let contacts: Vec<[String; 2]> = s
            .contacts
            .iter()
            .map(|(a, b)| {
                let mut p = [c.built.reference(a), c.built.reference(b)];
                p.sort();
                p
            })
            .collect();
        out.push(finding(
            Code::NetShort,
            Severity::Error,
            board,
            refs,
            format!(
                "nets {} are joined",
                s.nets
                    .iter()
                    .map(|(n, _)| c.built.net_name(n))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            json!({
                "nets": s.nets.iter().map(|(n, ks)| json!({"net": n, "net_name": c.built.net_name(n), "pads": point_refs(c, ks)})).collect::<Vec<_>>(),
                "contacts": contacts,
                "holes": point_refs(c, &s.holes),
                "incomplete": incomplete,
            }),
        ));
    }
    for m in &c.report.mismatches {
        let refs: Vec<String> = m.items.iter().map(|(k, _)| c.built.reference(k)).collect();
        out.push(finding(
            Code::NetClaimMismatch,
            Severity::Error,
            board,
            refs,
            format!(
                "copper on net {}'s pads claims another net; change its --net",
                c.built.net_name(&m.net)
            ),
            json!({
                "net": m.net,
                "net_name": c.built.net_name(&m.net),
                "items": m.items.iter().map(|(k, n)| json!({"item": c.built.reference(k), "claims": n})).collect::<Vec<_>>(),
            }),
        ));
    }
    for o in &c.report.off_copper {
        out.push(finding(
            Code::NetlistPointOffCopper,
            Severity::Warning,
            board,
            vec![c.built.reference(&o.key)],
            format!(
                "a pad of net {} lies on {}",
                c.built.net_name(&o.net),
                if o.uncertain {
                    "copper the bounds can't place"
                } else {
                    "no copper"
                }
            ),
            json!({"net": o.net, "net_name": c.built.net_name(&o.net), "at": [o.at.x, o.at.y], "uncertain": o.uncertain}),
        ));
    }
    drop(stage);
    let stage = crate::profile::stage("copper.uncertain");
    // Uncertain contacts, with whether their copper is one island anyway.
    let contacts = c
        .copper
        .uncertain()
        .into_iter()
        .map(|u| {
            let same = matches!(
                (c.copper.island_of(&u.a), c.copper.island_of(&u.b)),
                (Some(p), Some(q)) if p == q
            );
            (node_ref(c, &u.a), node_ref(c, &u.b), u.layer, u.bound, same)
        })
        .collect();
    out.extend(uncertain_said(board, contacts, |l| c.built.layer_name(l)));
    drop(stage);
    let stage = crate::profile::stage("copper.netless");
    out.extend(netless(c, incomplete));
    drop(stage);
    let stage = crate::profile::stage("copper.pad_free");
    out.extend(pad_free_shorts(c, incomplete));
    drop(stage);
    let _stage = crate::profile::stage("copper.padless");
    out.extend(padless(c, incomplete, measured));
    out
}

/// Uncertain contacts `(a, b, layer, bound, same island)` as findings:
/// once per pair of references (a pad or via is one reference on both
/// layers), with the layers it is on and the largest bound. A contact
/// between copper already one island decides nothing, and isn't said
/// (ryueda 11.F, round gate-kicad-1).
fn uncertain_said<'a>(
    board: &str,
    contacts: Vec<(String, String, usize, i64, bool)>,
    layer_name: impl Fn(usize) -> &'a str,
) -> Vec<Finding> {
    let mut uncertain: BTreeMap<(String, String), (BTreeSet<usize>, i64)> = BTreeMap::new();
    for (a, b, layer, bound, same) in contacts {
        if same {
            continue;
        }
        let key = if a <= b { (a, b) } else { (b, a) };
        let e = uncertain.entry(key).or_insert((BTreeSet::new(), bound));
        e.0.insert(layer);
        e.1 = e.1.max(bound);
    }
    uncertain
        .into_iter()
        .map(|((a, b), (layers, bound))| {
            let names: Vec<&str> = layers.iter().map(|l| layer_name(*l)).collect();
            finding(
                Code::CopperContactUncertain,
                Severity::Warning,
                board,
                vec![a.clone(), b.clone()],
                format!("{a} and {b} lie within {bound} nm of touching: kept apart"),
                json!({"layer": names[0], "layers": names, "bound_nm": bound}),
            )
        })
        .collect()
}

/// The islands the netlist's points landed on.
fn pointed(c: &Connectivity, id: &IslandId<Key>) -> bool {
    // The compare keeps an island exactly when a point landed on it.
    c.compare.nets(id).is_some()
}

/// The references of the points on an island, and of the items on it
/// that claim a net.
fn carriers(c: &Connectivity, id: &IslandId<Key>) -> Vec<String> {
    let mut out: BTreeSet<String> = c
        .built
        .layout
        .points
        .iter()
        .zip(&c.placed)
        .filter(|(_, at)| matches!(at, Placement::On(i) if i == id))
        .map(|(p, _)| c.built.reference(&p.key))
        .collect();
    if let Some(island) = c.copper.island(&Node::Piece(id.0.clone(), id.1)) {
        for k in &island.items {
            if c.copper.item(k).is_some_and(|it| it.net.is_some()) {
                out.insert(c.built.reference(k));
            }
        }
    }
    out.into_iter().collect()
}

/// The board drawings on an island (ryueda 25.B): a short names them,
/// since they claim no net and may be what joins it.
fn drawings_on(c: &Connectivity, id: &IslandId<Key>) -> BTreeSet<String> {
    let island = c.copper.island(&Node::Piece(id.0.clone(), id.1));
    island.map_or_else(BTreeSet::new, |i| {
        i.items
            .iter()
            .filter(|k| matches!(k, Key::Drawing { .. }))
            .map(|k| c.built.reference(k))
            .collect()
    })
}

/// Copper of a pad with no net joined to a net. Such a pad has no netlist
/// point, so the compare never sees it: every island holding one and
/// carrying a net (from points or claims) is a short, once per island.
fn netless(c: &Connectivity, incomplete: bool) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let nets = IslandNets::new(c);
    let mut found: BTreeMap<IslandId<Key>, BTreeSet<String>> = BTreeMap::new();
    for (k, it) in &c.built.layout.items {
        if !matches!(k, Key::Pad { .. }) || it.net.is_some() {
            continue;
        }
        for i in 0..c.copper.pieces(k) {
            if let Some(id) = c.copper.island_of(&Node::Piece(k.clone(), i))
                && nets.get(&id).is_some_and(|n| !n.is_empty())
            {
                found.entry(id).or_default().insert(c.built.reference(k));
            }
        }
    }
    found
        .into_iter()
        .map(|(id, pads)| {
            let on_nets = nets.get(&id).unwrap_or_default();
            let on: Vec<&String> = on_nets.iter().collect();
            let mut refs: Vec<String> = pads.iter().cloned().collect();
            refs.extend(carriers(c, &id));
            refs.extend(drawings_on(c, &id));
            let pads: Vec<String> = pads.into_iter().collect();
            finding(
                Code::NetShort,
                Severity::Error,
                board,
                refs,
                format!(
                    "{} {} no net, but copper joins {} to net {}",
                    pads.join(", "),
                    if pads.len() == 1 { "has" } else { "have" },
                    if pads.len() == 1 { "it" } else { "them" },
                    on.iter()
                        .map(|n| c.built.net_name(n))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                json!({
                    "nets": on,
                    "net_names": on.iter().map(|n| c.built.net_name(n)).collect::<Vec<_>>(),
                    "netless": pads,
                    "incomplete": incomplete,
                }),
            )
        })
        .collect()
}

/// Islands no netlist point landed on whose items claim two nets or more:
/// the compare has no pad to judge them by, and clearance sees one
/// island, so they are shorts here, with the touching pairs of items.
/// The ties whose own copper alone makes a short (ryueda 16.E), by
/// their indices in the board's ties, or `None` when other copper makes
/// it. They are the ties whose pads' nets, two or more, are all the
/// short's and whose part has copper graphics on the island, and their
/// nets together are exactly the short's. Taking
/// those graphics out of the island, no piece left joins items of two
/// nets: the bridges alone join them. Tracks on a jumper's pads keep
/// their nets apart; any other copper between the nets (a track, another
/// part's) is a short as ever.
fn own_ties(
    c: &Connectivity,
    nets: &BTreeSet<&String>,
    island: &IslandId<Key>,
) -> Option<Vec<usize>> {
    if nets.len() < 2 || c.built.ties.is_empty() {
        return None;
    }
    let isl = c.copper.island(&Node::Piece(island.0.clone(), island.1))?;
    let mut parts: BTreeSet<&str> = BTreeSet::new();
    let ties: Vec<usize> = c
        .built
        .ties
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            let tied: BTreeSet<&String> = t.pads.iter().filter_map(|p| p.2.as_ref()).collect();
            tied.len() >= 2
                && tied.is_subset(nets)
                && isl
                    .items
                    .iter()
                    .any(|k| matches!(k, Key::Graphic { occ, .. } if *occ == t.occurrence))
        })
        .map(|(i, t)| {
            parts.insert(t.occurrence.as_str());
            i
        })
        .collect();
    if ties.is_empty() {
        return None;
    }
    // The ties' nets together must be exactly the short's: a third net
    // touching a bridge is a short the ties don't excuse (jumpers in
    // series still cover theirs).
    let covered: BTreeSet<&String> = ties
        .iter()
        .flat_map(|&i| c.built.ties[i].pads.iter().filter_map(|p| p.2.as_ref()))
        .collect();
    if &covered != nets {
        return None;
    }
    let bridge = |k: &Key| matches!(k, Key::Graphic { occ, .. } if parts.contains(occ.as_str()));
    // The island's pieces less the bridges, grouped by touch: no group
    // may claim two nets.
    let mut seen: BTreeSet<Node<Key>> = BTreeSet::new();
    for (k, i) in &isl.pieces {
        let n = Node::Piece(k.clone(), *i);
        if bridge(k) || seen.contains(&n) {
            continue;
        }
        let mut claims: BTreeSet<String> = BTreeSet::new();
        let mut todo = vec![n.clone()];
        seen.insert(n);
        while let Some(x) = todo.pop() {
            if let Node::Piece(k, _) = &x
                && let Some(net) = c.copper.item(k).and_then(|it| it.net.clone())
            {
                claims.insert(net);
                if claims.len() > 1 {
                    return None;
                }
            }
            for y in c.copper.contacts(&x) {
                if matches!(&y, Node::Piece(k, _) if bridge(k)) || seen.contains(&y) {
                    continue;
                }
                seen.insert(y.clone());
                todo.push(y);
            }
        }
    }
    Some(ties)
}

/// An open jumper's copper joining its pads (ryueda 16.E): one
/// `jumper_state_mismatch` a tie, however many shorts its copper makes.
/// The tie's pads' nets are always all the short's (see [`own_ties`]).
/// A bridged one's is its tie, and nothing is said.
fn tie_mismatch(c: &Connectivity, t: usize, done: &mut BTreeSet<usize>, out: &mut Vec<Finding>) {
    let tie = &c.built.ties[t];
    if tie.state != crate::libcomp::JumperState::Open || !done.insert(t) {
        return;
    }
    let pads = tie.numbers();
    out.push(finding(
        Code::JumperStateMismatch,
        Severity::Error,
        c.built.board.as_str(),
        vec![tie.owner.clone()],
        format!(
            "{} is open, but its copper joins pads {}",
            tie.owner,
            pads.join(", ")
        ),
        json!({"part": tie.owner, "state": "open", "pads": pads}),
    ));
}

fn pad_free_shorts(c: &Connectivity, incomplete: bool) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let net_of = |k: &Key| c.copper.item(k).and_then(|it| it.net.clone());
    let mut out = Vec::new();
    let mut mismatched: BTreeSet<usize> = BTreeSet::new();
    for island in c.view.iter() {
        let claims: BTreeSet<&String> = island.claims.iter().collect();
        if claims.len() < 2 || pointed(c, &island.id) {
            continue;
        }
        // ryueda 16.E: an island of a jumper's own copper alone.
        if let Some(ts) = own_ties(c, &claims, &island.id) {
            for t in ts {
                tie_mismatch(c, t, &mut mismatched, &mut out);
            }
            continue;
        }
        let mut contacts: BTreeSet<[String; 2]> = BTreeSet::new();
        for (k, i) in &island.pieces {
            let Some(net) = net_of(k) else { continue };
            for n in c.copper.contacts(&Node::Piece(k.clone(), *i)) {
                if let Node::Piece(other, _) = &n
                    && net_of(other).is_some_and(|m| m != net)
                {
                    let mut pair = [c.built.reference(k), c.built.reference(other)];
                    pair.sort();
                    contacts.insert(pair);
                }
            }
        }
        let mut refs = carriers(c, &island.id);
        refs.extend(drawings_on(c, &island.id));
        let nets: Vec<&String> = claims.into_iter().collect();
        out.push(finding(
            Code::NetShort,
            Severity::Error,
            board,
            refs,
            format!(
                "nets {} are joined by copper on no pad",
                nets.iter()
                    .map(|n| c.built.net_name(n))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            json!({
                "nets": nets,
                "net_names": nets.iter().map(|n| c.built.net_name(n)).collect::<Vec<_>>(),
                "contacts": contacts,
                "holes": island.holes.iter().map(|k| c.built.reference(k)).collect::<Vec<_>>(),
                "incomplete": incomplete,
            }),
        ));
    }
    out
}

/// Copper of a net that reaches none of its pads (#1388): an island no
/// netlist point landed on, holding no pad, whose items all claim one net
/// whose points landed elsewhere. The compare, judging pads, never sees
/// it; KiCad's DRC counts it unconnected. With a pour's fill it is the
/// net's open (`net_open`: an untied pour, its `islands` the net's pads'
/// and this one's); tracks and vias alone are `copper_dangling`. Each
/// names its items, where it lies (`at`), its layers and the connections
/// that would join it. Not judged: an island the bounds leave in doubt
/// (its `copper_contact_uncertain` says so), pour copper alone of a pour
/// tied elsewhere (an island its fill kept: isolated, not open), a net with no
/// point on copper, and a board missing a placement's pads, whose tracks
/// would all read as dangling.
fn padless(c: &Connectivity, incomplete: bool, measured: &connect::Measured) -> Vec<Finding> {
    if incomplete {
        return Vec::new();
    }
    let board = c.built.board.as_str();
    // Islands that may be padless copper: one net claimed, no point on
    // them, no pad in them. Most boards have none, so the maps below are
    // made only for these (ryueda 21.C).
    let maybe: Vec<&Arc<ryu_copper::connect::Island<Key>>> = c
        .view
        .iter()
        .filter(|i| {
            i.claims.len() == 1
                && !i.items.iter().any(|k| matches!(k, Key::Pad { .. }))
                && !pointed(c, &i.id)
        })
        .collect();
    if maybe.is_empty() {
        return Vec::new();
    }
    let wanted: BTreeSet<&str> = maybe.iter().map(|i| i.claims[0].as_str()).collect();
    // Each such net's islands its points landed on, with those points.
    let mut homes: BTreeMap<&str, BTreeMap<IslandId<Key>, Vec<Key>>> = BTreeMap::new();
    for (p, at) in c.built.layout.points.iter().zip(&c.placed) {
        if let Placement::On(id) = at
            && wanted.contains(p.net.as_str())
        {
            homes
                .entry(p.net.as_str())
                .or_default()
                .entry(id.clone())
                .or_default()
                .push(p.key.clone());
        }
    }
    let doubtful: BTreeSet<IslandId<Key>> = c
        .copper
        .uncertain()
        .iter()
        .flat_map(|u| [c.copper.island_of(&u.a), c.copper.island_of(&u.b)])
        .flatten()
        .collect();
    // Pours with a piece on copper a point landed on: tied. Another piece
    // of such a pour holding nothing else is an island its fill kept
    // (`islands: keep`), isolated copper as KiCad calls it, not an open.
    let tied: BTreeSet<&str> = c
        .view
        .iter()
        .filter(|i| i.items.iter().any(|k| matches!(k, Key::Pour { .. })) && pointed(c, &i.id))
        .flat_map(|i| &i.items)
        .filter_map(|k| match k {
            Key::Pour { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for island in maybe {
        let [net] = island.claims.as_slice() else {
            continue;
        };
        let Some(home) = homes.get(net.as_str()) else {
            continue;
        };
        if doubtful.contains(&island.id) {
            continue;
        }
        let poured = island.items.iter().any(|k| matches!(k, Key::Pour { .. }));
        // Pour copper alone, of a pour tied elsewhere: an island its fill
        // kept, isolated. With a via or track in it, it is an open.
        if island
            .items
            .iter()
            .all(|k| matches!(k, Key::Pour { id, .. } if tied.contains(id.as_str())))
        {
            continue;
        }
        let refs = carriers(c, &island.id);
        let at = copper_at(c, &island.items, poured).map(|p| json!([p.x, p.y]));
        let layers: Vec<&str> = island
            .layers
            .iter()
            .map(|l| c.built.layer_name(*l))
            .collect();
        // This island first: Prim's grows from it, so the first
        // connection is its own.
        let mut on: Vec<(IslandId<Key>, Vec<Key>)> = vec![(island.id.clone(), Vec::new())];
        on.extend(home.iter().map(|(id, ks)| (id.clone(), ks.clone())));
        let open = ryu_copper::netlist::Open {
            net: net.clone(),
            islands: on,
        };
        let next: Vec<Value> = connect::connections_in(c, &open, measured)
            .iter()
            .map(|x| connect::connection_json(c, x))
            .collect();
        let verb = if refs.len() == 1 { "reaches" } else { "reach" };
        if poured {
            let mut parts: Vec<Value> = home
                .values()
                .map(|ks| json!({"pads": point_refs(c, ks)}))
                .collect();
            parts.push(json!({"pads": [], "copper": refs, "at": at}));
            out.push(finding(
                Code::NetOpen,
                Severity::Error,
                board,
                refs.clone(),
                format!(
                    "net {} is open: {} {verb} none of its pads (an untied pour)",
                    c.built.net_name(net),
                    refs.join(", ")
                ),
                json!({
                    "net": net,
                    "net_name": c.built.net_name(net),
                    "islands": parts,
                    "connections": next,
                    "at": at,
                    "layers": layers,
                    "incomplete": false,
                }),
            ));
        } else {
            out.push(finding(
                Code::CopperDangling,
                Severity::Error,
                board,
                refs.clone(),
                format!(
                    "{} of net {} {verb} none of its pads: route it to the net or delete it",
                    refs.join(", "),
                    c.built.net_name(net)
                ),
                json!({"net": net, "net_name": c.built.net_name(net), "at": at, "layers": layers, "connections": next}),
            ));
        }
    }
    out
}

/// Where copper with no pad lies: with `pour_first` a pour's first
/// vertex; else a via's centre, else a track's first point; else any
/// item's first point.
fn copper_at(c: &Connectivity, items: &[Key], pour_first: bool) -> Option<ryu_board::geom::Point> {
    let first = |k: &Key| -> Option<ryu_board::geom::Point> {
        let part = c.copper.item(k)?.shape.parts.first()?;
        match &part.piece {
            Piece::Region(r) => r.outer.edges().first().map(Edge::start),
            Piece::Stroke(s) => s.path.first().map(Edge::start),
            Piece::Swept { path, .. } => Some(path.start()),
        }
    };
    let pour = || {
        items
            .iter()
            .filter(|k| matches!(k, Key::Pour { .. }))
            .find_map(first)
    };
    let via = || {
        items.iter().find_map(|k| match k {
            Key::Via(id, _) => match c.built.layout.holes.get(&Key::ViaDrill(id.clone()))?.shape {
                HoleShape::Round { at, .. } => Some(at),
                HoleShape::Slot { a, .. } => Some(a),
            },
            _ => None,
        })
    };
    let track = || {
        items
            .iter()
            .filter(|k| matches!(k, Key::Track(_)))
            .find_map(first)
    };
    if pour_first {
        pour().or_else(via).or_else(track)
    } else {
        via().or_else(track).or_else(pour)
    }
    .or_else(|| items.iter().find_map(first))
}

/// Each island's nets, its pads' and what its items claim, looked up as
/// a rule asks (ryueda 21.C, #1127): the compare's points by net and the
/// view's claims, never a map of every island.
type IslandMemo = HashMap<IslandId<Key>, Option<std::rc::Rc<BTreeSet<String>>>>;

pub(crate) struct IslandNets<'a> {
    c: &'a Connectivity,
    memo: std::cell::RefCell<IslandMemo>,
}

impl<'a> IslandNets<'a> {
    pub(crate) fn new(c: &'a Connectivity) -> IslandNets<'a> {
        IslandNets {
            c,
            memo: Default::default(),
        }
    }

    /// The island's nets; `None` for an island neither the view nor the
    /// compare holds.
    fn get(&self, id: &IslandId<Key>) -> Option<std::rc::Rc<BTreeSet<String>>> {
        if let Some(n) = self.memo.borrow().get(id) {
            return n.clone();
        }
        let points = self.c.compare.nets(id);
        let island = self.c.view.get(id);
        let n = (points.is_some() || island.is_some()).then(|| {
            std::rc::Rc::new(
                points
                    .into_iter()
                    .flatten()
                    .chain(island.into_iter().flat_map(|i| i.claims.iter()))
                    .cloned()
                    .collect(),
            )
        });
        self.memo.borrow_mut().insert(id.clone(), n.clone());
        n
    }

    /// The nets of the islands an item's pieces are on.
    pub(crate) fn on(&self, k: &Key) -> BTreeSet<String> {
        (0..self.c.copper.pieces(k))
            .filter_map(|i| self.c.copper.island_of(&Node::Piece(k.clone(), i)))
            .filter_map(|id| self.get(&id))
            .flat_map(|n| n.iter().cloned().collect::<Vec<_>>())
            .collect()
    }
}

/// The closest gap between two items on a layer, and their references.
type Closest = (
    ryu_copper::connect::Gap<Key>,
    String,
    String,
    (super::rules::Resolved, &'static str),
    Verdict,
);

/// What kind of thing a layout item is to a rule's query.
fn kind_of(c: &Connectivity, k: &Key) -> crate::query::Kind {
    use crate::query::Kind;
    match k {
        Key::Track(_) => Kind::Track,
        Key::Via(..) => Kind::Via,
        Key::Pad { occ, pad, .. } => {
            let name = c.built.pads.get(&(occ.clone(), pad.clone()));
            name.map_or(Kind::SmdPad, |p| p.kind)
        }
        Key::Pour { id, .. } if c.built.planes.contains(id) => Kind::Plane,
        Key::Pour { .. } => Kind::Pour,
        Key::Graphic { .. } | Key::Drawing { .. } => Kind::Graphic,
        Key::PadDrill { .. } | Key::ViaDrill(_) | Key::Hole(_) => Kind::Hole,
    }
}

/// What a rule's query knows of a layout item on layer `l` (ryueda 16.A).
pub(crate) fn subject_of<'a>(
    c: &'a Connectivity,
    rules: &'a Rules,
    k: &'a Key,
    l: usize,
) -> crate::query::Subject<'a> {
    // A drill is its pad's or via's: it has that one's net.
    let copper = match k {
        Key::ViaDrill(id) => Some(Key::Via(id.clone(), l as u8)),
        Key::PadDrill { occ, pad } => Some(Key::Pad {
            occ: occ.clone(),
            pad: pad.clone(),
            layer: l as u8,
        }),
        _ => None,
    };
    let net = c
        .copper
        .item(copper.as_ref().unwrap_or(k))
        .and_then(|it| it.net.as_deref());
    let kind = kind_of(c, k);
    let occ = match k {
        Key::Pad { occ, .. } | Key::PadDrill { occ, .. } | Key::Graphic { occ, .. } => {
            Some(occ.as_str())
        }
        _ => None,
    };
    // Its own reference, for its rooms (ryueda 16.E) and facts: only a
    // board with either asks.
    let reference = if rules.rooms.is_empty() && rules.facts.is_empty() {
        None
    } else {
        let board = c.built.board.as_str();
        match k {
            Key::Pad { occ, pad, .. } | Key::PadDrill { occ, pad } => {
                let name = c.built.pads.get(&(occ.clone(), pad.clone()));
                name.map(|p| p.reference.clone())
            }
            Key::Track(id) => Some(format!("{board}:track/{id}")),
            Key::Via(id, _) | Key::ViaDrill(id) => Some(format!("{board}:via/{id}")),
            Key::Graphic { label, .. } => Some(format!("{board}:{label}")),
            Key::Drawing { id, .. } => Some(format!("{board}:drawing/{id}")),
            // Every piece of a fill is its pour (ryueda 27.A).
            Key::Pour { id, .. } => Some(format!("{board}:pour/{id}")),
            Key::Hole(id) => Some(format!("{board}:hole/{id}")),
        }
    };
    let name = c.built.layer_name(l);
    rules.subject_object(
        net,
        kind,
        On::One(name.strip_prefix("copper.").unwrap_or(name)),
        occ,
        reference.as_deref().unwrap_or(""),
    )
}

/// Copper of two islands closer than the rule on a layer, once per pair
/// of items (their closest pieces); not two islands of one net alone.
pub fn clearance(c: &Connectivity, rules: &Rules, scope: Scope) -> Vec<Finding> {
    clearance_by(c, rules, scope, None)
}

/// [`clearance`], its pour gaps read and made through `pours` (plan 1478
/// addendum 7).
fn clearance_by(
    c: &Connectivity,
    rules: &Rules,
    scope: Scope,
    pours: Option<&PourCache>,
) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let nets = IslandNets::new(c);
    let one_net = |a: &IslandId<Key>, b: &IslandId<Key>| match (nets.get(a), nets.get(b)) {
        (Some(x), Some(y)) => x.len() == 1 && x == y,
        _ => false,
    };
    // One finding per pair of references (a pad or via is one reference
    // on both layers): the closest gap, with every layer it is under on.
    let mut best: BTreeMap<(String, String), Closest> = BTreeMap::new();
    let mut layers: BTreeMap<(String, String), BTreeSet<usize>> = BTreeMap::new();
    let widest = rules.widest_clearance();
    // ryueda 16.C: plane clearance is judged by subject too.
    let by_subject = rules.by_subject() || rules.has_planes();
    for layer in 0..c.built.layout.layers.len() {
        let gaps = match (pours, scope) {
            (Some(p), _) => p.clear(c, layer, widest, scope),
            (None, Scope::All) => c.copper.clearance(layer, widest),
            (None, Scope::Dirty(d)) => c.copper.clearance_of(layer, widest, &d.keys),
        };
        for mut g in gaps {
            scope.judging();
            if one_net(&g.islands.0, &g.islands.1) {
                continue;
            }
            // Two pieces of one part's copper graphics (a logo's letters):
            // the footprint's own drawing, not a board's gap (#1381).
            if let (Key::Graphic { occ: a, .. }, Key::Graphic { occ: b, .. }) = (&g.a.0, &g.b.0)
                && a == b
            {
                continue;
            }
            // Two board drawings, or two pieces of one: a logo is often
            // several (ryueda 25.B), and a gap to copper of no net is no
            // hazard between them. Islands that each carry a net are held
            // apart.
            if let (Key::Drawing { .. }, Key::Drawing { .. }) = (&g.a.0, &g.b.0)
                && [&g.islands.0, &g.islands.1]
                    .iter()
                    .any(|i| nets.get(i).is_none_or(|n| n.is_empty()))
            {
                continue;
            }
            // The pair's own clearance: the engine was asked the widest.
            // ryueda 16.A: two items of one net each are judged by what
            // they are, and so is copper with no net (#2707); islands
            // carrying several nets (a short) as before.
            let (sa, sb) = (
                nets.get(&g.islands.0).unwrap_or_default(),
                nets.get(&g.islands.1).unwrap_or_default(),
            );
            let na: Vec<&str> = sa.iter().map(String::as_str).collect();
            let nb: Vec<&str> = sb.iter().map(String::as_str).collect();
            let (need, kind) = if by_subject && na.len() <= 1 && nb.len() <= 1 {
                rules.pair_need_kind(
                    &subject_of(c, rules, &g.a.0, layer),
                    &subject_of(c, rules, &g.b.0, layer),
                )
            } else {
                (rules.pair_clearance(&na, &nb), "clearance")
            };
            let verdict = if g.least >= need.value {
                // No less than the rule, whatever the bound (a drilled track).
                Verdict::No
            } else if need.value == widest {
                g.verdict
            } else {
                under(&g.distance, need.value)
            };
            if verdict == Verdict::No {
                continue;
            }
            let (ra, rb) = (c.built.reference(&g.a.0), c.built.reference(&g.b.0));
            // In the references' order, the points with them (#2164).
            let (ra, rb) = if ra <= rb {
                (ra, rb)
            } else {
                g.distance = g.distance.turned();
                (rb, ra)
            };
            let key = (ra.clone(), rb.clone());
            layers.entry(key.clone()).or_default().insert(layer);
            if best
                .get(&key)
                .is_none_or(|(x, ..)| g.distance.nm < x.distance.nm)
            {
                best.insert(key, (g, ra, rb, (need, kind), verdict));
            }
        }
    }
    best.into_iter()
        .map(|(key, (g, ra, rb, (need, kind), verdict))| {
            let on: Vec<&str> = layers[&key]
                .iter()
                .map(|l| c.built.layer_name(*l))
                .collect();
            let mut details = json!({
                "layer": c.built.layer_name(g.layer),
                "layers": on,
                "distance_nm": g.distance.nm,
                "exact": g.distance.exact,
                "bound_nm": g.distance.bound,
                "uncertain": verdict == Verdict::Uncertain,
                "a_at": [g.distance.a.x, g.distance.a.y],
                "b_at": [g.distance.b.x, g.distance.b.y],
                "rule_nm": need.value,
            });
            finer(&mut details, &g.distance, need.value);
            if rules.has_clearance_rules() || by_subject {
                details["rule"] = json!(need.source);
                details["rule_kind"] = json!(kind);
            }
            finding(
                Code::DrcClearance,
                Severity::Error,
                board,
                vec![ra.clone(), rb.clone()],
                format!(
                    "{ra} and {rb} are {} nm apart on {}, under the {} nm clearance",
                    figure(&g.distance, need.value),
                    c.built.layer_name(g.layer),
                    need.value
                ),
                details,
            )
        })
        .collect()
}

/// Items of one net closer than their kinds' same-net spacing (ryueda
/// 16.A), not touching: touching copper of one net is joined, and a via
/// touching an SMD pad is the via-in-pad rule's. One finding per pair,
/// the closest layer's. By default only a via and an SMD pad have a
/// spacing, so the query goes from each via; other keys set anywhere make
/// it ask every pair.
pub fn same_net(c: &Connectivity, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let reach = rules.widest_same_net();
    if reach <= 0 {
        return Vec::new();
    }
    let bodies = c.copper.bodies();
    let only_vias = !rules.same_net_beyond_vias();
    let mut best: BTreeMap<(String, String), (Finding, Nm)> = BTreeMap::new();
    for layer in 0..c.built.layout.layers.len() {
        let pairs: Vec<(Key, Key)> = if only_vias {
            let via_on = |k: &Key| {
                matches!(k, Key::Via(..))
                    && c.copper
                        .item(k)
                        .is_some_and(|it| it.layer == layer && it.net.is_some())
            };
            let mut v: Vec<(Key, Key)> = match scope {
                Scope::All => c
                    .copper
                    .items()
                    .filter(|(k, _)| via_on(k))
                    .flat_map(|(k, _)| {
                        bodies
                            .near(k, reach)
                            .into_iter()
                            .map(move |n| (k.clone(), n.key))
                    })
                    .collect(),
                // Only the pairs with a dirty end, found from the dirty
                // keys (plan 1478 addendum 8, S1): each dirty via's
                // neighbours, and the vias near each dirty key (`near` is
                // symmetric), not a near query for every via on the board.
                Scope::Dirty(d) => {
                    let mut v = Vec::new();
                    for k in &d.keys {
                        if c.copper.item(k).is_none_or(|it| it.layer != layer) {
                            continue;
                        }
                        let near = bodies.near(k, reach);
                        if via_on(k) {
                            v.extend(near.iter().map(|n| (k.clone(), n.key.clone())));
                        }
                        v.extend(
                            near.into_iter()
                                .filter(|n| via_on(&n.key))
                                .map(|n| (n.key, k.clone())),
                        );
                    }
                    v
                }
            };
            v.sort();
            v.dedup();
            v
        } else {
            let ps = match scope {
                Scope::All => bodies.pairs(layer, reach),
                Scope::Dirty(d) => bodies.pairs_with(layer, reach, &d.keys),
            };
            ps.into_iter().map(|p| (p.a, p.b)).collect()
        };
        for (a, b) in pairs {
            if a == b
                || matches!(
                    a,
                    Key::Pour { .. } | Key::Graphic { .. } | Key::Drawing { .. }
                )
                || matches!(
                    b,
                    Key::Pour { .. } | Key::Graphic { .. } | Key::Drawing { .. }
                )
            {
                continue;
            }
            let net = |k: &Key| c.copper.item(k).and_then(|i| i.net.clone());
            let (Some(na), Some(nb)) = (net(&a), net(&b)) else {
                continue;
            };
            if na != nb {
                continue;
            }
            // One part's own pads are its footprint's, never judged here.
            if let (Key::Pad { occ: x, .. }, Key::Pad { occ: y, .. }) = (&a, &b)
                && x == y
            {
                continue;
            }
            let (ra, rb) = (c.built.reference(&a), c.built.reference(&b));
            if !scope.reference(&ra) && !scope.reference(&rb) && !scope.key(&a) && !scope.key(&b) {
                continue;
            }
            scope.judging();
            let (sa, sb) = (
                subject_of(c, rules, &a, layer),
                subject_of(c, rules, &b, layer),
            );
            let Some(need) = rules.same_net_need(&sa, &sb) else {
                continue;
            };
            let (Some(ba), Some(bb)) = (bodies.body(&a), bodies.body(&b)) else {
                continue;
            };
            if measure::touches(ba, bb) == Verdict::Yes {
                continue;
            }
            let Some(d) = measure::distance(ba, bb) else {
                continue;
            };
            let verdict = under(&d, need.value);
            if verdict == Verdict::No {
                continue;
            }
            let (ra, rb) = if ra <= rb { (ra, rb) } else { (rb, ra) };
            let kinds = super::rules::kinds_key(sa.kind, sb.kind).unwrap_or_default();
            let mut details = json!({
                "layer": c.built.layer_name(layer),
                "distance_nm": d.nm,
                "rule_nm": need.value,
                "kinds": kinds,
                "rule": need.source,
                "rule_kind": "same_net",
                "uncertain": verdict == Verdict::Uncertain,
            });
            finer(&mut details, &d, need.value);
            let f = finding(
                Code::DrcSameNetSpacing,
                Severity::Error,
                board,
                vec![ra.clone(), rb.clone()],
                format!(
                    "{ra} and {rb}, both on {na}, are {} nm apart on {}, under the {} nm {kinds} spacing ({})",
                    figure(&d, need.value),
                    c.built.layer_name(layer),
                    need.value,
                    need.source
                ),
                details,
            );
            let key = (ra, rb);
            if best.get(&key).is_none_or(|(_, x)| d.nm < *x) {
                best.insert(key, (f, d.nm));
            }
        }
    }
    best.into_values().map(|(f, _)| f).collect()
}

/// Whether a measured distance is under `rule`: exact distances compare
/// directly, bounded ones by their bound either way, else uncertain.
fn under(d: &ryu_copper::measure::Distance, rule: Nm) -> Verdict {
    if d.exact {
        if d.nm < rule {
            Verdict::Yes
        } else {
            Verdict::No
        }
    } else if d.nm + d.bound < rule {
        Verdict::Yes
    } else if d.nm - d.bound >= rule {
        Verdict::No
    } else {
        Verdict::Uncertain
    }
}

/// The islands an item's pieces are on.
pub fn islands_of(c: &Connectivity, k: &Key) -> BTreeSet<IslandId<Key>> {
    (0..c.copper.pieces(k).max(1))
        .filter_map(|i| c.copper.island_of(&Node::Piece(k.clone(), i)))
        .collect()
}

/// Whether an item's copper lies wholly inside other items' (#1475: a
/// stub from a via to its pad's centre, inside both): the copper boolean
/// leaves it no piece of its own, so it has no island and adds no copper
/// to judge; what covers it is judged.
fn covered(c: &Connectivity, k: &Key) -> bool {
    c.copper.is_resolved(k) && c.copper.pieces(k) == 0
}

/// A solder mask opening on one side (ryueda 16.B): a pad's or an
/// untented via's, its owner's reference, its owner's copper key there,
/// its net and its change from the copper.
pub(crate) struct Opening {
    pub reference: String,
    pub key: Key,
    pub shape: Shape,
    pub net: Option<String>,
    pub change_nm: i64,
    pub pad: Option<usize>,
}

/// Every opening on board side `side` (0 top, 1 bottom), whose copper
/// layer is `layer`: pads' first, then untented vias', each in its
/// shapes' order.
pub(crate) fn openings_on(s: &BoardShapes, board: &str, side: usize, layer: usize) -> Vec<Opening> {
    let mut v: Vec<Opening> = s
        .pads
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            Some(Opening {
                reference: p.reference.clone(),
                key: Key::Pad {
                    occ: p.occurrence.clone(),
                    pad: p.pad.clone(),
                    layer: layer as u8,
                },
                shape: (*p.mask[side].clone()?).clone(),
                net: p.net.clone(),
                change_nm: p.openings.mask[side].as_ref().map_or(0, |c| c.change_nm),
                pad: Some(i),
            })
        })
        .collect();
    let mask = ["mask.top", "mask.bottom"][side];
    let by: BTreeMap<&str, &Shape> = s
        .layers
        .get(mask)
        .into_iter()
        .flatten()
        .filter(|(o, _)| o.contains(":via/"))
        .map(|(o, sh)| (o.as_str(), &**sh))
        .collect();
    if by.is_empty() {
        return v;
    }
    for via in &s.vias {
        let r = format!("{board}:via/{}", via.id);
        if let Some(sh) = by.get(r.as_str()) {
            let d = via.diameter_on_board(layer);
            let b = sh.bounds().map_or(d, |b| b.max.x - b.min.x);
            v.push(Opening {
                key: Key::Via(via.id.to_string(), layer as u8),
                reference: r,
                shape: (*sh).clone(),
                net: Some(via.net.clone()),
                change_nm: (b - d) / 2,
                pad: None,
            });
        }
    }
    v
}

/// What an opening's owner is to a rule's query, on copper `layer`.
fn owner_subject<'a>(
    rules: &'a Rules,
    pad: Option<&'a super::shapes::PadInfo>,
    net: Option<&'a str>,
    layer: &'a str,
    reference: &str,
) -> crate::query::Subject<'a> {
    match pad {
        Some(pd) => pad_subject(rules, pd, layer),
        None => rules.subject_object(
            net,
            crate::query::Kind::Via,
            On::One(layer.strip_prefix("copper.").unwrap_or(layer)),
            None,
            reference,
        ),
    }
}

/// Solder mask between two openings narrower than the larger of their
/// owners' `mask_sliver_min_nm`, and not nothing (ryueda 16.B): openings
/// that touch are one opening. One finding per pair, per side.
pub fn mask_slivers(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let widest = rules.widest_mask_sliver();
    if widest <= 0 {
        return Vec::new();
    }
    let opts = BodyOptions::default();
    let n = s.n();
    let mut out = Vec::new();
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let ops = openings_on(s, board, side, layer);
        if ops.len() < 2 {
            continue;
        }
        let bodies: Vec<Body> = ops
            .par_iter()
            .map(|o| Body::of_shape(&o.shape, &opts))
            .collect();
        let index = ryu_copper::index::Index::from_bodies(
            1,
            bodies
                .iter()
                .enumerate()
                .map(|(i, b)| (i, 0, b.clone()))
                .collect(),
            opts,
        );
        let found: Vec<Finding> = index
            .pairs(0, widest)
            .into_par_iter()
            .filter_map(|p| {
                let (a, b) = (&ops[p.a], &ops[p.b]);
                if a.reference == b.reference {
                    return None;
                }
                if !scope.reference(&a.reference) && !scope.reference(&b.reference) {
                    return None;
                }
                scope.judging();
                sliver_hit(
                    rules,
                    board,
                    side,
                    &sliver_end(s, a, &bodies[p.a]),
                    &sliver_end(s, b, &bodies[p.b]),
                )
            })
            .collect();
        out.extend(found);
    }
    out
}

/// An opening as [`sliver_hit`] reads it: its owner's reference, its pad
/// (none for a via's), its net and its body.
struct SliverEnd<'a> {
    reference: &'a str,
    pad: Option<&'a super::shapes::PadInfo>,
    net: Option<&'a str>,
    body: &'a Body,
}

/// A whole check's opening as [`sliver_hit`] reads it.
fn sliver_end<'x>(s: &'x BoardShapes, o: &'x Opening, body: &'x Body) -> SliverEnd<'x> {
    SliverEnd {
        reference: &o.reference,
        pad: o.pad.map(|i| &s.pads[i]),
        net: o.net.as_deref(),
        body,
    }
}

/// The mask between two openings on board side `side`, `a` first in
/// [`openings_on`]'s order, judged for [`mask_slivers`].
fn sliver_hit(
    rules: &Rules,
    board: &str,
    side: usize,
    a: &SliverEnd,
    b: &SliverEnd,
) -> Option<Finding> {
    let copper = ["copper.top", "copper.bottom"][side];
    let mask = ["mask.top", "mask.bottom"][side];
    if measure::touches(a.body, b.body) != Verdict::No {
        return None;
    }
    let (x, y) = (
        rules.mask_sliver_of(&owner_subject(rules, a.pad, a.net, copper, a.reference)),
        rules.mask_sliver_of(&owner_subject(rules, b.pad, b.net, copper, b.reference)),
    );
    let need = if y.value > x.value { y } else { x };
    if need.value <= 0 {
        return None;
    }
    let d = measure::distance(a.body, b.body)?;
    let v = under(&d, need.value);
    if v == Verdict::No {
        return None;
    }
    // In the references' order, the points with them (#2164).
    let (a, b, d) = if a.reference <= b.reference {
        (a, b, d)
    } else {
        (b, a, d.turned())
    };
    Some(finding(
        Code::DrcMaskSliver,
        Severity::Error,
        board,
        vec![a.reference.to_owned(), b.reference.to_owned()],
        format!(
            "the mask between {} and {}'s openings on {mask} is {} nm, under the {} nm sliver ({})",
            a.reference, b.reference, d.nm, need.value, need.source
        ),
        json!({
            "layer": mask,
            "width_nm": d.nm,
            "rule_nm": need.value,
            "rule": need.source,
            "rule_kind": "mask_sliver_min",
            "at": [[d.a.x, d.a.y], [d.b.x, d.b.y]],
            "uncertain": v == Verdict::Uncertain,
        }),
    ))
}

/// Where an opening stands in [`openings_on`]'s order, which a pair's
/// judgement reads (its witness points, first then second): pads' in the
/// shapes' order, then vias'. The shapes are their pieces concatenated
/// in the pieces' order when a [`Find`] reads pieces, so there an
/// object's place is its piece's and its place within it; otherwise it
/// is its place in the shapes' list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place<'a> {
    Pad(Option<&'a str>, usize),
    Via(Option<&'a crate::id::Id>, usize),
}

/// `x`'s place in `v`, which holds it.
fn place_in<T>(v: &[T], x: &T) -> usize {
    (std::ptr::from_ref(x) as usize - v.as_ptr() as usize) / std::mem::size_of::<T>().max(1)
}

/// `mask_slivers` as [`RULES`] runs it (plan 1478 addendum 8, S3): in a
/// dirty scope, the pairs with a dirty end only, found from the dirty
/// openings through the kept pad openings ([`super::kept::PadBodies`])
/// and the untented vias', not by making every opening's body. Each is
/// judged as a whole check judges it, its ends in the same order.
fn mask_slivers_in(
    c: &Connectivity,
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    let Scope::Dirty(d) = scope else {
        return mask_slivers(s, board, rules, scope);
    };
    let widest = rules.widest_mask_sliver();
    if widest <= 0 {
        return Vec::new();
    }
    let find = Find::new(&c.built, s, scope);
    let n = s.n();
    let mut out = Vec::new();
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let masks = &c.pads.masks[side];
        let (vias, vindex) = via_openings(s, &find, board, side, layer);
        // The dirty openings: pads' whose reference is dirty (their keys
        // are among the dirty keys) and vias'.
        let mut ends: BTreeSet<OpenAt> = dirty_pads(&find, s, d)
            .into_iter()
            .filter(|pk| masks.body(pk).is_some())
            .map(OpenAt::Pad)
            .collect();
        for (i, (o, _, _)) in vias.iter().enumerate() {
            if scope.reference(&o.reference) {
                ends.insert(OpenAt::Via(i));
            }
        }
        let body = |at: &OpenAt| match at {
            OpenAt::Pad(pk) => masks.body(pk),
            OpenAt::Via(i) => vias.get(*i).map(|(_, b, _)| b),
        };
        let mut pairs: BTreeSet<(OpenAt, OpenAt)> = BTreeSet::new();
        for e in &ends {
            let Some(b) = body(e) else { continue };
            let near = masks
                .near_body(0, b, widest)
                .into_iter()
                .map(|h| OpenAt::Pad(h.key))
                .chain(
                    vindex
                        .near_body(0, b, widest)
                        .into_iter()
                        .map(|h| OpenAt::Via(h.key)),
                );
            for o in near {
                if &o != e {
                    let pair = if *e < o {
                        (e.clone(), o)
                    } else {
                        (o, e.clone())
                    };
                    pairs.insert(pair);
                }
            }
        }
        let pairs: Vec<(OpenAt, OpenAt)> = pairs.into_iter().collect();
        let end = |at: &OpenAt| match at {
            OpenAt::Pad(pk) => {
                let p = find.pad(&pk.0, &pk.1)?;
                let place = match &find.pieces {
                    Some(_) => Place::Pad(
                        Some(p.occurrence.as_str()),
                        find.piece(super::shapes::Obj::Placement(p.occurrence.clone()))
                            .flatten()
                            .map_or(0, |x| place_in(&x.pads, p)),
                    ),
                    None => Place::Pad(None, place_in(&s.pads, p)),
                };
                Some((
                    place,
                    SliverEnd {
                        reference: &p.reference,
                        pad: Some(p),
                        net: p.net.as_deref(),
                        body: masks.body(pk)?,
                    },
                ))
            }
            OpenAt::Via(i) => {
                let (o, b, via) = vias.get(*i)?;
                let place = match &find.pieces {
                    Some(_) => Place::Via(
                        Some(&via.id),
                        find.piece(super::shapes::Obj::Via(via.id.clone()))
                            .flatten()
                            .map_or(0, |x| place_in(&x.vias, via)),
                    ),
                    None => Place::Via(None, place_in(&s.vias, via)),
                };
                Some((
                    place,
                    SliverEnd {
                        reference: &o.reference,
                        pad: None,
                        net: o.net.as_deref(),
                        body: b,
                    },
                ))
            }
        };
        let found: Vec<Finding> = pairs
            .par_iter()
            .filter_map(|(x, y)| {
                let (px, a) = end(x)?;
                let (py, b) = end(y)?;
                let (a, b) = if px <= py { (a, b) } else { (b, a) };
                if a.reference == b.reference {
                    return None;
                }
                if !scope.reference(a.reference) && !scope.reference(b.reference) {
                    return None;
                }
                scope.judging();
                sliver_hit(rules, board, side, &a, &b)
            })
            .collect();
        out.extend(found);
    }
    out
}

/// Each pad's openings judged alone (ryueda 16.B): a mask opening smaller
/// than the pad (`drc_mask_on_pad`, a warning), paste on a pad its
/// footprint forbids (`drc_paste_forbidden`, an error), or paste past
/// the pad (`drc_paste_off_pad`, a warning). Exact: a change of 0 or
/// more covers a pad's copper on every pad shape. And paste of an open
/// jumper's own joining two or more of its group's pads (ryueda 16.E):
/// `drc_paste_forbidden`, since it would solder the jumper shut.
pub fn pad_openings(s: &BoardShapes, board: &str, scope: Scope) -> Vec<Finding> {
    let mut out = open_jumper_paste(s, board, &scope);
    out.extend(pad_openings_alone(s, board, &scope));
    out
}

/// An open jumper's paste across its gap (ryueda 16.E): each of its
/// part's paste shapes on a side touching two or more of a group's pads
/// there, one finding apiece.
fn open_jumper_paste(s: &BoardShapes, board: &str, scope: &Scope) -> Vec<Finding> {
    let opts = BodyOptions::default();
    let mut out = Vec::new();
    for t in &s.ties {
        if t.state != crate::libcomp::JumperState::Open {
            continue;
        }
        let pads: Vec<&super::shapes::PadInfo> = s
            .pads
            .iter()
            .filter(|p| p.occurrence == t.occurrence && t.pads.iter().any(|q| q.0 == p.pad))
            .collect();
        if !scope.reference(&t.owner) && !pads.iter().any(|p| scope.reference(&p.reference)) {
            continue;
        }
        scope.judging();
        for (side, paste) in ["paste.top", "paste.bottom"].into_iter().enumerate() {
            let on: Vec<(&super::shapes::PadInfo, Body)> = pads
                .iter()
                .filter(|p| if side == 0 { p.top } else { p.bottom })
                .map(|p| (*p, Body::of_shape(&p.copper, &opts)))
                .collect();
            if on.len() < 2 {
                continue;
            }
            for (owner, shape) in s.layers.get(paste).into_iter().flatten() {
                if *owner != t.owner {
                    continue;
                }
                let body = Body::of_shape(shape, &opts);
                let mut hit: Vec<String> = on
                    .iter()
                    .filter(|(_, b)| measure::touches(&body, b) != Verdict::No)
                    .filter_map(|(p, _)| p.number.clone())
                    .collect();
                hit.sort();
                hit.dedup();
                if hit.len() < 2 {
                    continue;
                }
                out.push(finding(
                    Code::DrcPasteForbidden,
                    Severity::Error,
                    board,
                    vec![t.owner.clone()],
                    format!(
                        "{} is open, but its paste on {paste} joins pads {}: it would be soldered shut",
                        t.owner,
                        hit.join(", ")
                    ),
                    json!({
                        "layer": paste,
                        "jumper": t.owner,
                        "pads": hit,
                        "fix": "take the paste bridge out of the footprint, or set the jumper bridged: `component edit <ref> --jumper-state bridged`",
                    }),
                ));
            }
        }
    }
    out
}

fn pad_openings_alone(s: &BoardShapes, board: &str, scope: &Scope) -> Vec<Finding> {
    s.pads
        .par_iter()
        .filter(|pd| scope.reference(&pd.reference))
        .flat_map_iter(|pd| {
            scope.judging();
            let mut f = Vec::new();
            let label = pd.reference.split(':').nth(1).and_then(|x| x.split('/').next()).unwrap_or("…");
            for side in 0..2 {
                let (mask, paste) = (["mask.top", "mask.bottom"][side], ["paste.top", "paste.bottom"][side]);
                if let Some(c) = &pd.openings.mask[side]
                    && c.change_nm < 0
                {
                    f.push(finding(
                        Code::DrcMaskOnPad,
                        Severity::Warning,
                        board,
                        vec![pd.reference.clone()],
                        format!(
                            "{}'s mask opening on {mask} is {} nm a side smaller than the pad ({}): mask lies on its copper",
                            pd.reference, -c.change_nm, c.source
                        ),
                        json!({"layer": mask, "change_nm": c.change_nm, "rule": c.source, "rule_kind": "mask.expansion"}),
                    ));
                }
                let Some(c) = &pd.openings.paste[side] else { continue };
                if pd.openings.paste_forbidden {
                    f.push(finding(
                        Code::DrcPasteForbidden,
                        Severity::Error,
                        board,
                        vec![pd.reference.clone()],
                        format!("{} has paste on {paste}, but its footprint says it must never take paste", pd.reference),
                        json!({
                            "layer": paste,
                            "fix": format!(
                                "take the paste away: `board rules add {board} <id> --scope '{{\"part\":\"{label}\"}}' --priority N paste.none=true`, or leave paste.* out of the footprint pad's layers"
                            ),
                        }),
                    ));
                } else if c.change_nm > 0 {
                    f.push(finding(
                        Code::DrcPasteOffPad,
                        Severity::Warning,
                        board,
                        vec![pd.reference.clone()],
                        format!(
                            "{}'s paste on {paste} is {} nm a side past the pad ({}): paste off the copper",
                            pd.reference, c.change_nm, c.source
                        ),
                        json!({"layer": paste, "change_nm": c.change_nm, "rule": c.source, "rule_kind": "paste.margin"}),
                    ));
                }
            }
            f
        })
        .collect()
}

/// An opening as [`mask_hit`] reads it.
struct Opened<'a> {
    reference: &'a str,
    key: &'a Key,
    net: Option<&'a String>,
    change_nm: i64,
}

/// One copper item, `(key, net, body, reference)`, judged against one
/// opening on copper `layer`, for [`mask_clearance`]: its finding, or
/// `None` where it is clear or exempt.
fn mask_hit(
    c: &Connectivity,
    preset: &Preset,
    layer: usize,
    (k, net, body, kref): (&Key, Option<&String>, &Body, &str),
    o: &Opened,
    obody: &Body,
) -> Option<Finding> {
    let board = c.built.board.as_str();
    let rule = preset.mask_trace_clearance_nm;
    let bodies = c.copper.bodies();
    // A pour keeps the clearance from other nets' copper: an
    // opening that grows less than the clearance less the rule
    // can't come within it.
    if matches!(k, Key::Pour { .. }) && o.net != net && o.change_nm + rule <= preset.clearance_nm {
        return None;
    }
    // A pour's tiles are one copper: a tile piece of the
    // opening's own island is its pour's (its thermal gap is
    // the pour rules'), not copper beside it.
    if matches!(k, Key::Pour { .. })
        && o.net == net
        && !islands_of(c, k).is_disjoint(&islands_of(c, o.key))
    {
        return None;
    }
    // Its own connection: it touches the opening's copper.
    if bodies
        .body(o.key)
        .is_some_and(|ob| measure::touches(body, ob) != Verdict::No)
    {
        return None;
    }
    let mut v = measure::closer(body, obody, rule);
    if v == Verdict::No {
        return None;
    }
    let mut d = measure::distance(body, obody);
    // Copper joined to the opening's own is one conductor with it: solder
    // across the gap joins nothing new (#2339). Another island of the net
    // is judged, by its own pieces where an item is on both; so is another
    // net shorted to the opening's. A via, or a plated hole's pad under
    // mask, is judged on its own island too: solder reaching it wicks into
    // its hole, off the joint.
    let drilled = match k {
        Key::Via(..) => true,
        Key::Pad { occ, pad, .. } => c.built.layout.holes.contains_key(&Key::PadDrill {
            occ: occ.clone(),
            pad: pad.clone(),
        }),
        _ => false,
    };
    let hole = drilled || matches!(o.key, Key::Via(..));
    if !hole && (o.net.is_none() || net.is_none() || o.net == net) {
        let own = islands_of(c, o.key);
        let on_own = |i: u32| {
            c.copper
                .island_of(&Node::Piece(k.clone(), i))
                .is_some_and(|id| own.contains(&id))
        };
        let n = c.copper.pieces(k);
        let shared = (0..n).filter(|&i| on_own(i)).count() as u32;
        if n > 0 && shared == n {
            return None;
        }
        if shared > 0 {
            let near = c
                .copper
                .piece_bodies(k)
                .into_iter()
                .filter(|(i, _)| !on_own(*i))
                .map(|(_, b)| (measure::closer(&b, obody, rule), b))
                .filter(|(v, _)| *v != Verdict::No)
                .min_by_key(|(_, b)| measure::distance(b, obody).map(|d| d.nm))?;
            v = near.0;
            d = measure::distance(&near.1, obody);
        }
    }
    let what = match k {
        Key::Track(id) => format!("track {id}"),
        Key::Via(id, _) => format!("via {id}"),
        _ => kref.to_owned(),
    };
    let mut details = json!({
        "layer": c.built.layer_name(layer),
        "distance_nm": d.map(|d| d.nm),
        "uncertain": v == Verdict::Uncertain,
        "rule_nm": rule,
    });
    if let Some(d) = &d {
        finer(&mut details, d, rule);
    }
    Some(finding(
        Code::DrcMaskClearance,
        Severity::Error,
        board,
        vec![kref.to_owned(), o.reference.to_owned()],
        format!(
            "{what} is under {rule} nm from {}'s mask opening",
            o.reference
        ),
        details,
    ))
}

/// Whether `mask_clearance` judges copper `k` on `layer`: a track, via,
/// pour, graphic or pad there, with no opening of its own on that side.
fn mask_judges(
    k: &Key,
    layer: usize,
    it: &ryu_copper::layout::Item,
    opened: impl FnOnce(&Key) -> bool,
) -> bool {
    it.layer == layer
        && matches!(
            k,
            Key::Track(_)
                | Key::Via(..)
                | Key::Pour { .. }
                | Key::Graphic { .. }
                | Key::Drawing { .. }
                | Key::Pad { .. }
        )
        && !opened(k)
}

/// An opening a dirty `mask_clearance` reads: a pad's, its body kept on
/// the connectivity ([`super::kept::PadBodies::masks`]), or an untented
/// via's, by its place among those made for the side.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum OpenAt {
    Pad(super::kept::PadKey),
    Via(usize),
}

/// The untented vias' openings on board side `side`, whose copper layer
/// is `layer`, as [`openings_on`] makes them (few), with their bodies,
/// their vias and an index of the bodies by place, for a dirty scope's
/// rules (plan 1478 addendum 8). Their shapes are left empty: the bodies
/// are what is read.
type ViaOpenings<'a> = (
    Vec<(Opening, Body, &'a super::shapes::ViaInfo)>,
    ryu_copper::index::Index<usize>,
);

fn via_openings<'a>(
    s: &'a BoardShapes,
    find: &Find<'a>,
    board: &str,
    side: usize,
    layer: usize,
) -> ViaOpenings<'a> {
    let opts = BodyOptions::default();
    let prefix = format!("{board}:via/");
    let by: BTreeMap<&str, &Shape> = s
        .layers
        .get(["mask.top", "mask.bottom"][side])
        .into_iter()
        .flatten()
        .filter(|(o, _)| o.starts_with(prefix.as_str()))
        .map(|(o, sh)| (o.as_str(), &**sh))
        .collect();
    let vias: Vec<(Opening, Body, &super::shapes::ViaInfo)> = by
        .into_iter()
        .filter_map(|(r, sh)| {
            let via = find.via(&r[prefix.len()..])?;
            let dia = via.diameter_on_board(layer);
            let b = sh.bounds().map_or(dia, |b| b.max.x - b.min.x);
            Some((
                Opening {
                    key: Key::Via(via.id.to_string(), layer as u8),
                    reference: r.to_owned(),
                    shape: Shape::default(),
                    net: Some(via.net.clone()),
                    change_nm: (b - dia) / 2,
                    pad: None,
                },
                Body::of_shape(sh, &opts),
                via,
            ))
        })
        .collect();
    let index = ryu_copper::index::Index::from_bodies(
        1,
        vias.iter()
            .enumerate()
            .map(|(i, (_, b, _))| (i, 0, b.clone()))
            .collect(),
        opts,
    );
    (vias, index)
}

/// The pads a dirty scope names, for the rules that read their openings
/// (plan 1478 addendum 8): those whose keys are dirty, those flash moved,
/// and every pad of a dirty placement. A pad with no copper, a mask
/// opening alone (a Tag-Connect's), has no layout key, so its placement
/// names it.
fn dirty_pads(find: &Find, s: &BoardShapes, d: &Dirty) -> BTreeSet<super::kept::PadKey> {
    let mut v: BTreeSet<super::kept::PadKey> = d
        .keys
        .iter()
        .filter_map(|k| match k {
            // Its drill's key too: all a pad has whose copper flash left out of
            // every layer (#2144's review).
            Key::Pad { occ, pad, .. } | Key::PadDrill { occ, pad } => {
                Some((occ.clone(), pad.clone()))
            }
            _ => None,
        })
        .chain(d.pads.iter().cloned())
        .collect();
    for o in &d.objs {
        let super::shapes::Obj::Placement(occ) = o else {
            continue;
        };
        let pads: &[super::shapes::PadInfo] = match find.piece(o.clone()) {
            Some(Some(x)) => &x.pads,
            Some(None) => continue,
            None => &s.pads,
        };
        v.extend(
            pads.iter()
                .filter(|p| &p.occurrence == occ)
                .map(|p| (p.occurrence.clone(), p.pad.clone())),
        );
    }
    v
}

/// `mask_clearance` in a dirty scope (plan 1478 addendum 8, S2): the
/// pairs a whole check judges with a dirty end, found from the dirty keys
/// (which hold every key of a dirty reference) through the kept pad
/// openings and the copper's index, not by making every opening's body
/// and walking every item. Each pair is judged as a whole check judges
/// it, in item order, so the findings are the same.
fn mask_clearance_dirty(
    c: &Connectivity,
    s: &BoardShapes,
    preset: &Preset,
    d: &Dirty,
    scope: Scope,
) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let rule = preset.mask_trace_clearance_nm;
    let bodies = c.copper.bodies();
    let find = Find::new(&c.built, s, scope);
    let n = s.n();
    let mut out = Vec::new();
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let masks = &c.pads.masks[side];
        let (vias, vindex) = via_openings(s, &find, board, side, layer);
        let via_opened: BTreeSet<&Key> = vias.iter().map(|(o, _, _)| &o.key).collect();
        let opened = |k: &Key| match k {
            Key::Pad { occ, pad, .. } => masks.body(&(occ.clone(), pad.clone())).is_some(),
            Key::Via(..) => via_opened.contains(k),
            _ => false,
        };
        let mut pairs: BTreeSet<(Key, OpenAt)> = BTreeSet::new();
        // Dirty copper against the openings near it.
        for k in &d.keys {
            let Some(it) = c.copper.item(k) else { continue };
            if !mask_judges(k, layer, it, opened) {
                continue;
            }
            let Some(body) = bodies.body(k) else { continue };
            for h in masks.near_body(0, body, rule) {
                pairs.insert((k.clone(), OpenAt::Pad(h.key)));
            }
            for h in vindex.near_body(0, body, rule) {
                pairs.insert((k.clone(), OpenAt::Via(h.key)));
            }
        }
        // Dirty openings against the copper near them (`within` is
        // symmetric, so these are the pairs a whole check's walk finds).
        for pk in dirty_pads(&find, s, d) {
            let Some(ob) = masks.body(&pk) else { continue };
            for h in bodies.near_body(layer, ob, rule) {
                pairs.insert((h.key, OpenAt::Pad(pk.clone())));
            }
        }
        for (i, (o, ob, _)) in vias.iter().enumerate() {
            if scope.reference(&o.reference) {
                for h in bodies.near_body(layer, ob, rule) {
                    pairs.insert((h.key, OpenAt::Via(i)));
                }
            }
        }
        let pairs: Vec<(Key, OpenAt)> = pairs.into_iter().collect();
        let found: Vec<Finding> = pairs
            .par_iter()
            .filter_map(|(k, at)| {
                let it = c.copper.item(k)?;
                if !mask_judges(k, layer, it, opened) || covered(c, k) {
                    return None;
                }
                let body = bodies.body(k)?;
                let kref = c.built.reference(k);
                let pad_key;
                let (op, obody) = match at {
                    OpenAt::Pad(pk) => {
                        let p = find.pad(&pk.0, &pk.1)?;
                        pad_key = Key::Pad {
                            occ: p.occurrence.clone(),
                            pad: p.pad.clone(),
                            layer: layer as u8,
                        };
                        (
                            Opened {
                                reference: &p.reference,
                                key: &pad_key,
                                net: p.net.as_ref(),
                                change_nm: p.openings.mask[side]
                                    .as_ref()
                                    .map_or(0, |c| c.change_nm),
                            },
                            masks.body(pk)?,
                        )
                    }
                    OpenAt::Via(i) => {
                        let (o, ob, _) = &vias[*i];
                        (
                            Opened {
                                reference: &o.reference,
                                key: &o.key,
                                net: o.net.as_ref(),
                                change_nm: o.change_nm,
                            },
                            ob,
                        )
                    }
                };
                if !scope.reference(&kref) && !scope.reference(op.reference) && !scope.key(k) {
                    return None;
                }
                scope.judging();
                mask_hit(
                    c,
                    preset,
                    layer,
                    (k, it.net.as_ref(), body, &kref),
                    &op,
                    obody,
                )
            })
            .collect();
        out.extend(found);
    }
    out
}

/// Copper under the mask closer than the preset's mask rule to an
/// opening on its side (ryueda 16.B, #1567): tracks, tented vias, pours,
/// copper graphics and pads without an opening there, against pads' and
/// untented vias' openings, of another net or of another island of the
/// same one. Copper on the opening's own island isn't judged, whether it
/// touches the pad or comes back past it (#2339, a departure from design
/// 1360's "both nets"): solder across that gap joins one conductor to
/// itself. A via, or a plated hole's pad with no opening of its own (a
/// thermal hole), is, unless it touches the pad: solder wicks into its
/// hole, and [`same_net`] may ask no more than the opening's own margin
/// (a preset with no mask bridge).
pub fn mask_clearance(
    c: &Connectivity,
    s: &BoardShapes,
    preset: &Preset,
    scope: Scope,
) -> Vec<Finding> {
    if let Scope::Dirty(d) = scope {
        return mask_clearance_dirty(c, s, preset, d, scope);
    }
    let board = c.built.board.as_str();
    let rule = preset.mask_trace_clearance_nm;
    let opts = BodyOptions::default();
    let bodies = c.copper.bodies();
    let n = s.n();
    let mut out = Vec::new();
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let ops = openings_on(s, board, side, layer);
        if ops.is_empty() {
            continue;
        }
        let obodies: Vec<Body> = ops
            .iter()
            .map(|o| Body::of_shape(&o.shape, &opts))
            .collect();
        let index = ryu_copper::index::Index::from_bodies(
            1,
            obodies
                .iter()
                .enumerate()
                .map(|(i, b)| (i, 0, b.clone()))
                .collect(),
            opts,
        );
        let opened: BTreeSet<&Key> = ops.iter().map(|o| &o.key).collect();
        let items: Vec<(Key, Option<String>)> = c
            .copper
            .items()
            .filter(|(k, it)| mask_judges(k, layer, it, |k| opened.contains(k)))
            .map(|(k, it)| (k.clone(), it.net.clone()))
            .collect();
        let found: Vec<Finding> = items
            .par_iter()
            .flat_map_iter(|(k, net)| {
                let mut f = Vec::new();
                if covered(c, k) {
                    return f;
                }
                let Some(body) = bodies.body(k) else { return f };
                let kref = c.built.reference(k);
                for hit in index.near_body(0, body, rule) {
                    let o = &ops[hit.key];
                    if !scope.reference(&kref) && !scope.reference(&o.reference) && !scope.key(k) {
                        continue;
                    }
                    scope.judging();
                    let op = Opened {
                        reference: &o.reference,
                        key: &o.key,
                        net: o.net.as_ref(),
                        change_nm: o.change_nm,
                    };
                    f.extend(mask_hit(
                        c,
                        preset,
                        layer,
                        (k, net.as_ref(), body, &kref),
                        &op,
                        &obodies[hit.key],
                    ));
                }
                f
            })
            .collect();
        out.extend(found);
    }
    out
}

/// A track or via judged against pads: `("track" | "via", its ID, its
/// reference, its shape)`, by its layout key on one layer.
type Judged<'a> = BTreeMap<Key, (&'static str, String, String, &'a ryu_board::shape::Shape)>;

/// The tracks and vias on `layer` a pad rule judges: every one, or in a
/// dirty scope those the dirty keys name and those `near_pads` finds near
/// dirty pads (it is given the copper's near query on the layer).
fn copper_by<'a>(
    c: &Connectivity,
    find: &Find<'a>,
    n: usize,
    layer: usize,
    scope: Scope,
    near_pads: impl Fn(&dyn Fn(&Body, Nm) -> Vec<Key>) -> Vec<Key>,
) -> Judged<'a> {
    let board = c.built.board.as_str();
    let track = |t: &'a super::shapes::TrackInfo| {
        (
            Key::Track(t.id.to_string()),
            (
                "track",
                t.id.to_string(),
                format!("{board}:track/{}", t.id),
                &*t.shape,
            ),
        )
    };
    let via = |v: &'a super::shapes::ViaInfo| {
        (
            Key::Via(v.id.to_string(), layer as u8),
            (
                "via",
                v.id.to_string(),
                format!("{board}:via/{}", v.id),
                &*v.shape,
            ),
        )
    };
    let on_track = |t: &&super::shapes::TrackInfo| t.layer.index(n) == Some(layer);
    let on_via = |v: &&super::shapes::ViaInfo| (v.from..=v.to).contains(&layer);
    match scope {
        Scope::All => find
            .tracks()
            .into_iter()
            .filter(on_track)
            .map(track)
            .chain(find.vias().into_iter().filter(on_via).map(via))
            .collect(),
        Scope::Dirty(d) => {
            // The vias whose copper flash left out here (#2144's review):
            // a whole check judges them by their span, but the copper has
            // no key of theirs on this layer to be found by.
            let bare: std::cell::OnceCell<Vec<(&str, Body)>> = Default::default();
            let bare_here = || -> &[(&str, Body)] {
                bare.get_or_init(|| {
                    find.s
                        .vias
                        .iter()
                        .filter(|v| v.unused != crate::footprint::Unused::Keep)
                        .filter(|v| on_via(v) && v.copper_on(layer, n).is_none())
                        .map(|v| {
                            let b = Body::of_shape(&v.shape, &BodyOptions::default());
                            (v.id.as_str(), b)
                        })
                        .collect()
                })
            };
            let near = |b: &Body, r: Nm| -> Vec<Key> {
                let copper = c.copper.bodies().near_body(layer, b, r);
                let bare = bare_here()
                    .iter()
                    .filter(|(_, v)| measure::closer(v, b, r + 1) != Verdict::No)
                    .map(|(id, _)| Key::Via((*id).to_owned(), layer as u8));
                copper.into_iter().map(|x| x.key).chain(bare).collect()
            };
            // A via by its drill too: all it has where its copper is left
            // out of every layer.
            let mut ks: BTreeSet<Key> = d
                .keys
                .iter()
                .filter_map(|k| match k {
                    Key::Track(_) | Key::Via(..) => Some(k.clone()),
                    Key::ViaDrill(id) => Some(Key::Via(id.clone(), layer as u8)),
                    _ => None,
                })
                .collect();
            ks.extend(near_pads(&near));
            ks.into_iter()
                .filter_map(|k| match &k {
                    Key::Track(id) => find.track(id).filter(on_track).map(track),
                    Key::Via(id, _) => find.via(id).filter(on_via).map(via),
                    _ => None,
                })
                .collect()
        }
    }
}

/// Vias touching a surface pad of their own net that the pad's
/// `via_in_pad` rule doesn't let in (#1475, ryueda 16.A): solder wicks
/// down an open via at reflow, and a fabricator charges for filling. A
/// via wholly `in` the pad passes where the rule is `filled` or
/// `allowed`; one `across` its edge only where it is `allowed`. Another
/// net's pad is `clearance`'s.
pub fn via_in_pad(c: &Connectivity, s: &BoardShapes, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let opts = BodyOptions::default();
    let n = s.n();
    let find = Find::new(&c.built, s, scope);
    let mut out = Vec::new();
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let index = &c.pads.surface[side];
        if index.is_empty() {
            continue;
        }
        let things = copper_by(c, &find, n, layer, scope, |near| {
            let mut ks = Vec::new();
            for p in find
                .pads()
                .into_iter()
                .filter(|p| scope.reference(&p.reference))
            {
                if let Some(b) = index.body(&(p.occurrence.clone(), p.pad.clone())) {
                    ks.extend(near(b, 0));
                }
            }
            ks
        });
        for (_, (what, id, vref, shape)) in things {
            if what != "via" {
                continue;
            }
            let Some(v) = find.via(&id) else {
                continue;
            };
            let body = Body::of_shape(shape, &opts);
            for hit in index.near_body(0, &body, 0) {
                let Some(pd) = find.pad(&hit.key.0, &hit.key.1) else {
                    continue;
                };
                if pd.net.as_deref() != Some(v.net.as_str()) {
                    continue;
                }
                if !scope.reference(&vref) && !scope.reference(&pd.reference) {
                    continue;
                }
                scope.judging();
                let Some(pb) = index.body(&hit.key) else {
                    continue;
                };
                let verdict = measure::closer(&body, pb, 1);
                if verdict == Verdict::No {
                    continue;
                }
                let inside = disc_in_pad(&v.shape, &pd.copper);
                let lname = c.built.layer_name(layer);
                let (allowed, source) = rules.via_in_pad_of(&pad_subject(rules, pd, lname));
                use super::rules::ViaInPad as V;
                if matches!((allowed, inside), (V::Allowed, _) | (V::Filled, true)) {
                    continue;
                }
                let placement = if inside { "in" } else { "across" };
                let allowed_s = json!(allowed).as_str().unwrap_or_default().to_owned();
                let fix = if inside {
                    format!(
                        "move the via off {} by the same-net spacing, or let vias in with a scoped rule: `board rules add {board} <id> --scope '{{\"part\":\"…\"}}' --priority N via_in_pad=filled` on a preset that fills them",
                        pd.reference
                    )
                } else {
                    format!(
                        "move the via wholly off {} (or wholly into it, where vias in pads are filled)",
                        pd.reference
                    )
                };
                out.push(finding(
                    Code::DrcViaInPad,
                    Severity::Error,
                    board,
                    vec![vref.clone(), pd.reference.clone()],
                    format!(
                        "via {} is {placement} {}, a surface pad of its net, where vias are {allowed_s} ({source})",
                        v.id, pd.reference
                    ),
                    json!({
                        "layer": lname,
                        "uncertain": verdict == Verdict::Uncertain,
                        "placement": placement,
                        "allowed": allowed_s,
                        "rule": source,
                        "rule_kind": "via_in_pad",
                        "fix": fix,
                    }),
                ));
            }
        }
    }
    out
}

/// `pcb_via_near_pad` (board lint, ryueda 16.K, #1564): a via off a
/// surface pad of its net by less than lint's `gap_min_nm`, where DRC's
/// rules let it be: one touching its pad is `drc_via_in_pad`'s, and one
/// under the same-net spacing `drc_same_net_spacing`'s.
fn via_near_pad(ctx: &Ctx) -> Vec<Finding> {
    let (c, s, rules, scope) = (ctx.conn, ctx.shapes, ctx.rules, ctx.scope);
    let gaps = (ctx.lint).param(&super::lint::name(Code::PcbViaNearPad), "gap_min_nm");
    let reach = gaps.most();
    if reach <= 0 {
        return Vec::new();
    }
    let opts = BodyOptions::default();
    let n = s.n();
    let find = Find::new(&c.built, s, scope);
    let mut out = Vec::new();
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let index = &c.pads.surface[side];
        if index.is_empty() {
            continue;
        }
        let things = copper_by(c, &find, n, layer, scope, |near| {
            (find.pads().into_iter())
                .filter(|p| scope.reference(&p.reference))
                .filter_map(|p| index.body(&(p.occurrence.clone(), p.pad.clone())))
                .flat_map(|b| near(b, reach))
                .collect()
        });
        for (_, (what, id, vref, shape)) in things {
            if what != "via" {
                continue;
            }
            let Some(v) = find.via(&id) else {
                continue;
            };
            let body = Body::of_shape(shape, &opts);
            for hit in index.near_body(0, &body, reach) {
                let (Some(pd), Some(pb)) = (find.pad(&hit.key.0, &hit.key.1), index.body(&hit.key))
                else {
                    continue;
                };
                if pd.net.as_deref() != Some(v.net.as_str())
                    || !scope.reference(&vref) && !scope.reference(&pd.reference)
                {
                    continue;
                }
                scope.judging();
                let lname = c.built.layer_name(layer);
                let subject = pad_subject(rules, pd, lname);
                let most = gaps.value(|| rules.subject_pad(pd));
                let Some(d) = measure::distance(&body, pb).filter(|d| d.nm < most) else {
                    continue;
                };
                if rules.via_in_pad_of(&subject).0 == super::rules::ViaInPad::Allowed
                    || measure::closer(&body, pb, 1) != Verdict::No
                {
                    continue;
                }
                let key = Key::Via(id.clone(), layer as u8);
                let via = subject_of(c, rules, &key, layer);
                if (rules.same_net_need(&via, &subject))
                    .is_some_and(|need| under(&d, need.value) != Verdict::No)
                {
                    continue;
                }
                out.push(super::lint::found(
                    ctx,
                    Code::PcbViaNearPad,
                    vec![vref.clone(), pd.reference.clone()],
                    format!(
                        "a via of {} is {:.3} mm from {}, a surface pad of its net, under lint's {:.3} mm",
                        v.net,
                        d.nm as f64 / 1e6,
                        pd.reference,
                        most as f64 / 1e6
                    ),
                    1,
                    d.nm,
                    most,
                    "nm",
                    json!({
                        "net": v.net,
                        "pad": pd.reference,
                        "via": v.id,
                        "distance_nm": d.nm,
                    }),
                ));
            }
        }
    }
    out
}

/// Whether a via's disc lies wholly in a pad's copper (ryueda 16.A).
fn disc_in_pad(disc: &Shape, pad: &Shape) -> bool {
    let opts = FlattenOptions::new(FLAT);
    let (pad_parts, disc_parts) = (
        poly::flatten_shape(pad, &opts),
        poly::flatten_shape(disc, &opts),
    );
    if strictly_in_convex(&disc_parts, &pad_parts) {
        return true;
    }
    let pad = poly::merge_layer(&pad_parts, &[]);
    poly::covers(&pad, &poly::merge_layer(&disc_parts, &[])) == Verdict::Yes
}

/// Whether every point of `inner`'s rings lies strictly inside `outer`,
/// where `outer` is one positive, strictly convex ring (ryueda 16.D): then
/// so does all of `inner`, which lies in its own points' hull, and the
/// difference `covers` takes is empty, so its answer is `Yes` without the
/// boolean. Anything else (a negative part, several rings, a bend the
/// wrong way, a point on or outside the ring) says `false`, and the
/// boolean decides as before. The orientations are exact integers.
fn strictly_in_convex(
    inner: &[(Polarity, poly::Rings)],
    outer: &[(Polarity, poly::Rings)],
) -> bool {
    use ryu_board::geom::{Point, orient};
    let [(Polarity::Positive, o)] = outer else {
        return false;
    };
    let [ring] = o.rings.as_slice() else {
        return false;
    };
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let edge = |k: usize| (ring[k], ring[(k + 1) % n]);
    // The ring's turn, from its first bend that isn't straight.
    let Some(sign) = (0..n)
        .map(|k| orient(ring[k], ring[(k + 1) % n], ring[(k + 2) % n]).signum())
        .find(|&t| t != 0)
    else {
        return false;
    };
    if (0..n).any(|k| orient(ring[k], ring[(k + 1) % n], ring[(k + 2) % n]).signum() == -sign) {
        return false;
    }
    // A convex ring winds once only if its edges turn through one turn:
    // a star of bends all the same way would pass the test above.
    let turns = (0..n)
        .filter(|&k| {
            let (a, b) = edge(k);
            let (c, d) = edge((k + 1) % n);
            (b.y - a.y).signum() >= 0 && (d.y - c.y).signum() < 0
                || (b.y - a.y).signum() < 0 && (d.y - c.y).signum() >= 0
        })
        .count();
    if turns > 2 {
        return false;
    }
    // The corners alone, a straight run's middle points dropped, so the
    // fan from the first corner splits the ring into wedges a point is
    // found in by halving.
    // A straight bend that turns back on itself (a spike, a slit or a
    // repeated point) isn't a straight run: dropping it would hand the
    // halving a ring the edges don't bound, so the boolean decides.
    let back = |k: usize| {
        let (p, q, r) = (ring[(k + n - 1) % n], ring[k], ring[(k + 1) % n]);
        let dot =
            (q.x - p.x) as i128 * (r.x - q.x) as i128 + (q.y - p.y) as i128 * (r.y - q.y) as i128;
        orient(p, q, r) == 0 && dot <= 0
    };
    if (0..n).any(back) {
        return false;
    }
    let hull: Vec<Point> = (0..n)
        .filter(|&k| orient(ring[(k + n - 1) % n], ring[k], ring[(k + 1) % n]) != 0)
        .map(|k| ring[k])
        .collect();
    let m = hull.len();
    if m < 3 {
        return false;
    }
    let s = |v: i128| v.signum() * sign;
    let (o, first, last) = (hull[0], hull[1], hull[m - 1]);
    let strictly_inside = |q: Point| {
        // Strictly left of the ring's first and last edges, then of the
        // edge closing the wedge q lies in. The fan's diagonals are
        // inside the ring, so a point on one is inside its wedges.
        if s(orient(o, first, q)) <= 0 || s(orient(last, o, q)) <= 0 {
            return false;
        }
        let (mut lo, mut hi) = (1, m - 1);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if s(orient(o, hull[mid], q)) >= 0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        s(orient(hull[lo], hull[hi], q)) > 0
    };
    !inner.is_empty()
        && inner.iter().all(|(pol, r)| {
            *pol == Polarity::Positive
                && r.rings
                    .iter()
                    .all(|pts| pts.iter().all(|&q| strictly_inside(q)))
        })
}

/// A pad as a rule's query sees it, on the copper layer `layer`
/// (`copper.top`, `copper.bottom`).
pub(crate) fn pad_subject<'a>(
    rules: &'a Rules,
    pd: &'a super::shapes::PadInfo,
    layer: &'a str,
) -> crate::query::Subject<'a> {
    rules.subject_object(
        pd.net.as_deref(),
        pd.kind(),
        On::One(layer.strip_prefix("copper.").unwrap_or(layer)),
        Some(&pd.occurrence),
        &pd.reference,
    )
}

/// The vias the rules let wholly into surface pads, for the export's
/// manifest: (via, pad, fill), sorted.
pub fn via_in_pad_recorded(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &Rules,
) -> Vec<(String, String, &'static str)> {
    use super::rules::ViaInPad as V;
    let board = c.built.board.as_str();
    let opts = BodyOptions::default();
    let n = s.n();
    let mut out = Vec::new();
    for (top, layer) in [(true, 0usize), (false, n - 1)] {
        let lname = c.built.layer_name(layer);
        for pd in s
            .pads
            .iter()
            .filter(|p| !p.inner && p.top != p.bottom && p.top == top)
        {
            let pb = Body::of_shape(&pd.copper, &opts);
            for v in s.vias.iter().filter(|v| {
                (v.from..=v.to).contains(&layer) && Some(v.net.as_str()) == pd.net.as_deref()
            }) {
                if measure::closer(&Body::of_shape(&v.shape, &opts), &pb, 1) == Verdict::No
                    || !disc_in_pad(&v.shape, &pd.copper)
                {
                    continue;
                }
                let fill = match rules.via_in_pad_of(&pad_subject(rules, pd, lname)).0 {
                    V::Filled => "filled_capped",
                    V::Allowed => "none",
                    V::Forbidden => continue,
                };
                out.push((format!("{board}:via/{}", v.id), pd.reference.clone(), fill));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The bound a pad's outline is flattened at when it isn't all regions.
const FLAT: Nm = 10;

/// Tracks narrower than the rule.
pub fn widths(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    widths_in(&Find::whole(s), board, rules, scope)
}

/// [`widths`] of the tracks `find` gives (ryueda 21.C).
fn widths_in(find: &Find, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let n = find.s.n();
    find.tracks()
        .into_iter()
        .filter(|t| scope.reference(&format!("{board}:track/{}", t.id)))
        .filter_map(|t| {
            scope.judging();
            let lname = t
                .layer
                .index(n)
                .map(|l| super::file::CopperLayer::at(l, n).short());
            let r = format!("{board}:track/{}", t.id);
            let subject = rules.subject_track(t, lname.as_deref().unwrap_or(""), &r);
            let rule = rules.track_width_min_for(&subject);
            if t.width_nm >= rule.value {
                return None;
            }
            // Where its level sets `neck`, that judges it ([`track_necks`]),
            // down to what the fab can make.
            if t.width_nm >= rules.preset.track_width_min_nm && rules.neck_of(&subject).is_some() {
                return None;
            }
            let mut details = json!({"width_nm": t.width_nm, "rule_nm": rule.value});
            if rules.has_width_rules() {
                details["rule"] = json!(rule.source);
                details["rule_kind"] = json!("track_width");
            }
            Some(finding(
                Code::DrcTrackWidth,
                Severity::Error,
                board,
                vec![format!("{board}:track/{}", t.id)],
                format!(
                    "track {} is {} nm wide, under the {} nm minimum",
                    t.id, t.width_nm, rule.value
                ),
                details,
            ))
        })
        .collect()
}

/// Tracks necked down, a run at a time (ryueda 16.K, #2382): the tracks of
/// a net on one layer that join end to end, each narrower than its least
/// width and of a level that sets `neck`. Within the rule a run is no
/// finding; past its least width or its longest length it is one. A via
/// or a pad of the net at a joint ends a run there, as it is wide copper;
/// what of a track lies in its net's pads isn't in the length.
fn track_necks(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    use super::file::CopperLayer;
    use ryu_board::geom::Point;
    if !rules.sets(|x| x.neck.is_some()) {
        return Vec::new();
    }
    let n = s.n();
    struct Thin<'a> {
        t: &'a super::shapes::TrackInfo,
        rule: super::rules::NeckRule,
        source: String,
    }
    let mut thin: BTreeMap<(&str, usize), Vec<Thin>> = BTreeMap::new();
    for t in s.tracks.iter().filter(|t| scope.net(&t.net)) {
        let Some(l) = t.layer.index(n) else {
            continue;
        };
        scope.judging();
        let (name, r) = (
            CopperLayer::at(l, n).short(),
            format!("{board}:track/{}", t.id),
        );
        let subject = rules.subject_track(t, &name, &r);
        if t.width_nm < rules.preset.track_width_min_nm
            || t.width_nm >= rules.track_width_min_for(&subject).value
        {
            continue;
        }
        if let Some((rule, source)) = rules.neck_of(&subject) {
            thin.entry((t.net.as_str(), l))
                .or_default()
                .push(Thin { t, rule, source });
        }
    }
    let mut out = Vec::new();
    for ((net, l), of) in thin {
        let pads: Vec<_> = (s.pads.iter())
            .filter(|p| p.net.as_deref() == Some(net))
            .filter(|p| match CopperLayer::at(l, n) {
                CopperLayer::Top => p.top,
                CopperLayer::Bottom => p.bottom,
                _ => p.inner,
            })
            .map(|p| (super::pad_frame::frame(p), p))
            .collect();
        let vias: Vec<_> = (s.vias.iter())
            .filter(|v| v.net == net && v.from <= l && l <= v.to)
            .collect();
        let wide = |at: Point| {
            pads.iter().any(|(f, _)| super::pad_frame::holds(f, at))
                || vias.iter().any(|v| {
                    let (dx, dy) = (i128::from(v.at.x - at.x), i128::from(v.at.y - at.y));
                    4 * (dx * dx + dy * dy) <= i128::from(v.diameter_nm).pow(2)
                })
        };
        // Each track's run, by the first track of it.
        let mut run: Vec<usize> = (0..of.len()).collect();
        fn root(run: &[usize], mut i: usize) -> usize {
            while run[i] != i {
                i = run[i];
            }
            i
        }
        let mut ends: BTreeMap<Point, usize> = BTreeMap::new();
        let mut lengths = Vec::with_capacity(of.len());
        for (i, x) in of.iter().enumerate() {
            let path = super::pairs::edges(x.t);
            let (Some(a), Some(b)) = (path.first(), path.last()) else {
                lengths.push(0);
                continue;
            };
            let (a, b) = (a.start(), b.end());
            let mut length = ryu_route::length::edges(&path);
            for (f, p) in &pads {
                match super::pad_frame::entry(p, x.t) {
                    // In the pad to its crossing.
                    Some(e) => {
                        let edge = &path[e.edge];
                        let from = if e.from_end { edge.end() } else { edge.start() };
                        let (dx, dy) = (
                            (from.x - e.crossing.x) as f64,
                            (from.y - e.crossing.y) as f64,
                        );
                        let whole = if e.from_end {
                            &path[e.edge + 1..]
                        } else {
                            &path[..e.edge]
                        };
                        length -= ryu_math::sqrt(dx * dx + dy * dy).round() as i64
                            + ryu_route::length::edges(whole);
                    }
                    None if super::pad_frame::holds(f, a) && super::pad_frame::holds(f, b) => {
                        length = 0;
                    }
                    None => {}
                }
            }
            lengths.push(length.max(0));
            for at in [a, b] {
                if wide(at) {
                    continue;
                }
                match ends.entry(at) {
                    std::collections::btree_map::Entry::Vacant(e) => {
                        e.insert(i);
                    }
                    std::collections::btree_map::Entry::Occupied(e) => {
                        let (x, y) = (root(&run, i), root(&run, *e.get()));
                        let (lo, hi) = (x.min(y), x.max(y));
                        run[hi] = lo;
                    }
                }
            }
        }
        let mut runs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..of.len() {
            runs.entry(root(&run, i)).or_default().push(i);
        }
        let layer = CopperLayer::at(l, n).short();
        for of_run in runs.into_values() {
            let length: i64 = of_run.iter().map(|&i| lengths[i]).sum();
            // The track furthest under its own least neck, and the
            // shortest any of them allows.
            let slim = (of_run.iter())
                .min_by_key(|&&i| (of[i].t.width_nm - of[i].rule.width_min_nm, &of[i].t.id))
                .expect("a run holds a track");
            let short = (of_run.iter())
                .min_by_key(|&&i| (of[i].rule.length_max_nm, &of[i].t.id))
                .expect("a run holds a track");
            let (slim, short) = (&of[*slim], &of[*short]);
            let mut broke = Vec::new();
            if slim.t.width_nm < slim.rule.width_min_nm {
                broke.push("width");
            }
            if length > short.rule.length_max_nm {
                broke.push("length");
            }
            let Some(first) = broke.first() else {
                continue;
            };
            let source = if *first == "width" { slim } else { short }.source.clone();
            let mut refs: Vec<String> = (of_run.iter())
                .map(|&i| format!("{board}:track/{}", of[i].t.id))
                .collect();
            refs.sort();
            let limit = |k: &str| match k {
                "width" => format!(
                    "is {} nm wide at its narrowest, under the {} nm",
                    slim.t.width_nm, slim.rule.width_min_nm
                ),
                _ => format!(
                    "runs {length} nm outside pads, over the {} nm",
                    short.rule.length_max_nm
                ),
            };
            let said: Vec<String> = broke.iter().map(|k| limit(k)).collect();
            out.push(finding(
                Code::DrcNeck,
                Severity::Error,
                board,
                refs,
                format!(
                    "{net}'s neck on {layer} {} its neck rule allows",
                    said.join(" and ")
                ),
                json!({
                    "net": net,
                    "layer": layer,
                    "width_nm": slim.t.width_nm,
                    "width_min_nm": slim.rule.width_min_nm,
                    "length_nm": length,
                    "length_max_nm": short.rule.length_max_nm,
                    "broke": broke,
                    "rule": source,
                    "rule_kind": "neck",
                }),
            ));
        }
    }
    out
}

fn drill_of(h: &HoleShape) -> Nm {
    match *h {
        HoleShape::Round { d, .. } | HoleShape::Slot { d, .. } => d,
    }
}

/// Drills outside the range, and vias under the least diameter.
pub fn drills(s: &BoardShapes, board: &str, preset: &Preset, scope: Scope) -> Vec<Finding> {
    drills_in(&Find::whole(s), board, preset, scope)
}

/// [`drills`] of the holes and vias `find` gives (ryueda 21.C).
fn drills_in(find: &Find, board: &str, preset: &Preset, scope: Scope) -> Vec<Finding> {
    let mut out = Vec::new();
    for h in find.holes() {
        if matches!(h.of, super::shapes::HoleOf::Via(_)) || !scope.reference(&h.owner) {
            continue;
        }
        scope.judging();
        let d = drill_of(&h.shape);
        // Plated holes (vias' and through pads') and unplated ones have
        // their own least drills.
        let min = if h.plated {
            preset.drill_min_nm
        } else {
            preset.npth_drill_min_nm
        };
        if d < min || d > preset.drill_max_nm {
            out.push(finding(
                Code::DrcDrill,
                Severity::Error,
                board,
                vec![h.owner.clone()],
                format!("{}'s drill is {d} nm, outside {min}-{} nm", h.owner, preset.drill_max_nm),
                json!({"drill_nm": d, "plated": h.plated, "min_nm": min, "max_nm": preset.drill_max_nm}),
            ));
        }
    }
    // A via's drill and diameter: one finding saying what is wrong.
    for v in find
        .vias()
        .into_iter()
        .filter(|v| scope.reference(&format!("{board}:via/{}", v.id)))
    {
        scope.judging();
        let (min, max) = (preset.drill_min_nm, preset.drill_max_nm);
        let mut wrong = Vec::new();
        if v.drill_nm < min || v.drill_nm > max {
            wrong.push(format!(
                "its drill is {} nm, outside {min}-{max} nm",
                v.drill_nm
            ));
        }
        // Its smallest copper (ryueda 22.B): a stack judged where it is
        // thinnest.
        let d = v.smallest_flashed().unwrap_or(v.diameter_nm);
        if d < preset.via_diameter_min_nm {
            wrong.push(format!(
                "its diameter is {d} nm, under the {} nm minimum",
                preset.via_diameter_min_nm
            ));
        }
        if wrong.is_empty() {
            continue;
        }
        out.push(finding(
            Code::DrcDrill,
            Severity::Error,
            board,
            vec![format!("{board}:via/{}", v.id)],
            format!("via {}: {}", v.id, wrong.join("; ")),
            json!({
                "drill_nm": v.drill_nm,
                "plated": true,
                "min_nm": min,
                "max_nm": max,
                "diameter_nm": d,
                "diameter_min_nm": preset.via_diameter_min_nm,
            }),
        ));
    }
    out
}

/// A shape's outline as zero-width strokes, and the bound it carries:
/// exact when every part is a positive region, else its copper merged and
/// flattened at [`FLAT`].
fn outline_of(s: &Shape) -> (Shape, Nm) {
    let zero = |path: Vec<Edge>| Part {
        polarity: Polarity::Positive,
        piece: Piece::Stroke(Stroke {
            path,
            pen: Pen::Round(0),
        }),
    };
    let mut out = Shape::default();
    if s.parts
        .iter()
        .all(|p| p.polarity == Polarity::Positive && matches!(p.piece, Piece::Region(_)))
    {
        for p in &s.parts {
            if let Piece::Region(r) = &p.piece {
                for c in std::iter::once(&r.outer).chain(&r.holes) {
                    out.parts.push(zero(c.edges().to_vec()));
                }
            }
        }
        return (out, 0);
    }
    let merged = poly::merge_layer(&poly::flatten_shape(s, &FlattenOptions::new(FLAT)), &[]);
    for ring in &merged.rings().rings {
        let n = ring.len();
        let edges: Vec<Edge> = (0..n)
            .map(|i| Edge::line(ring[i], ring[(i + 1) % n]))
            .filter(|e| e.start() != e.end())
            .collect();
        if !edges.is_empty() {
            out.parts.push(zero(edges));
        }
    }
    (out, FLAT)
}

fn ring_finding(
    board: &str,
    owner: String,
    ring: Option<Nm>,
    inside: bool,
    uncertain: bool,
    min: Nm,
) -> Finding {
    finding(
        Code::DrcAnnularRing,
        Severity::Error,
        board,
        vec![owner.clone()],
        if inside {
            format!("{owner}'s ring is under the {min} nm minimum")
        } else {
            format!("{owner}'s hole isn't inside its copper")
        },
        json!({"ring_nm": ring, "inside": inside, "uncertain": uncertain, "rule_nm": min}),
    )
}

/// Vias' rings, exactly from their numbers, against the via rule;
/// through pads' and plated holes' (#1383) from the hole to the pad's
/// outline, against the PTH rule.
pub fn rings(c: &Connectivity, s: &BoardShapes, preset: &Preset, scope: Scope) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let min = preset.annular_ring_min_nm;
    let via_min = preset.via_annular_ring_min_nm;
    let opts = BodyOptions::default();
    let find = Find::new(&c.built, s, scope);
    let mut out = Vec::new();
    for v in find
        .vias()
        .into_iter()
        .filter(|v| scope.reference(&format!("{board}:via/{}", v.id)))
    {
        scope.judging();
        // Its smallest copper (ryueda 22.B); (diameter - drill) / 2 <
        // min, without halving.
        let d = v.smallest_flashed().unwrap_or(v.diameter_nm);
        if d - v.drill_nm < 2 * via_min {
            out.push(ring_finding(
                board,
                format!("{board}:via/{}", v.id),
                Some((d - v.drill_nm).div_euclid(2)),
                d > v.drill_nm,
                false,
                via_min,
            ));
        }
    }
    let found: Vec<Finding> = find
        .holes()
        .into_par_iter()
        .filter(|h| h.plated)
        .filter_map(|h| {
            // A plated hole of no part is its ring's pad (#1383).
            let (occ, pad) = match &h.of {
                super::shapes::HoleOf::Pad { occ, pad } => (occ.as_str(), pad.as_str()),
                super::shapes::HoleOf::Hole(_) => (h.owner.as_str(), ""),
                super::shapes::HoleOf::Via(_) => return None,
            };
            let pd = find.pad(occ, pad)?;
            if !scope.reference(&pd.reference) {
                return None;
            }
            scope.judging();
            let hole = h.shape.body();
            let probe = match h.shape {
                HoleShape::Round { at, .. } => at,
                HoleShape::Slot { a, .. } => a,
            };
            // Every layer with its copper (ryueda 22.B), each shape once,
            // the worst kept: not inside first, then the smallest ring,
            // then an uncertain one.
            let n = s.n();
            let mut worst: Option<(bool, Option<Nm>, bool)> = None;
            let mut last: Option<&Shape> = None;
            for pc in (0..n).filter_map(|l| pd.copper_on(l, n)) {
                if last == Some(pc) {
                    continue;
                }
                last = Some(pc);
                let copper = Body::of_shape(pc, &opts);
                let (outline, flat) = outline_of(pc);
                let edge = Body::of_shape(&outline, &opts);
                let inside = measure::contains(&copper, probe).is_yes()
                    && measure::closer(&hole, &edge, 1) == Verdict::No;
                let v = measure::closer(&hole, &edge, min + flat);
                if inside && v == Verdict::No {
                    continue;
                }
                let ring = inside
                    .then(|| measure::distance(&hole, &edge).map(|d| d.nm))
                    .flatten();
                let this = (inside, ring, v == Verdict::Uncertain || flat > 0);
                let worse = |a: &(bool, Option<Nm>, bool), b: &(bool, Option<Nm>, bool)| {
                    (a.0, a.1.unwrap_or(Nm::MAX), !a.2) < (b.0, b.1.unwrap_or(Nm::MAX), !b.2)
                };
                if worst.as_ref().is_none_or(|w| worse(&this, w)) {
                    worst = Some(this);
                }
            }
            let (inside, ring, uncertain) = worst?;
            Some(ring_finding(
                board,
                pd.reference.clone(),
                ring,
                inside,
                uncertain,
                min,
            ))
        })
        .collect();
    out.extend(found);
    out
}

/// Holes joined by overlap, as sets (#1358): a union-find over hole
/// indices, path-halving, the lesser index the root, so the same holes
/// make the same sets whatever order their overlaps are found in.
#[derive(Clone)]
struct Clusters(Vec<u32>);

impl Clusters {
    fn new(n: usize) -> Clusters {
        Clusters((0..n as u32).collect())
    }

    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] as usize != i {
            let up = self.0[self.0[i] as usize];
            self.0[i] = up;
            i = up as usize;
        }
        i
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            let (lo, hi) = (a.min(b), a.max(b));
            self.0[hi] = lo as u32;
        }
    }

    /// `other`'s sets joined into these.
    fn merge(mut self, mut other: Clusters) -> Clusters {
        for i in 0..self.0.len() {
            let r = other.find(i);
            if r != i {
                self.union(i, r);
            }
        }
        self
    }
}

/// Two holes' walls closer than the rule: the via rule when both are
/// vias', the general one otherwise, one finding a pair. Holes that
/// overlap (walls under a nanometre apart) are joined into clusters
/// first (#1358), a union-find over each hole's neighbours in the index:
/// a cluster of three or more is one finding naming every hole in it,
/// and holes of one cluster aren't judged again as pairs, so thousands of
/// overlapping holes make one finding, never a list of their million
/// pairs. Two that overlap alone are the pair's finding, as before.
/// Only holes whose spans share a copper layer are judged together
/// (#2392): one blind via's drill never reaches another's stacked on it
/// from the far side.
pub fn hole_spacing(s: &BoardShapes, board: &str, preset: &Preset, scope: Scope) -> Vec<Finding> {
    let wide = preset.hole_spacing_nm.max(preset.via_hole_spacing_nm);
    let is_via = |h: &super::shapes::HoleInfo| matches!(h.of, super::shapes::HoleOf::Via(_));
    let opts = BodyOptions::default();
    let n = s.holes.len();
    let index = ryu_copper::index::Index::from_bodies(
        1,
        s.holes
            .iter()
            .enumerate()
            .map(|(i, h)| (i, 0, h.shape.body()))
            .collect(),
        opts,
    );
    let meet = |i: usize, j: usize| {
        let (a, b) = (s.holes[i].span, s.holes[j].span);
        a.0 <= b.1 && b.0 <= a.1
    };
    let ends = |d: &measure::Distance| json!([[d.a.x, d.a.y], [d.b.x, d.b.y]]);
    let pair = |a: &super::shapes::HoleInfo,
                b: &super::shapes::HoleInfo,
                rule: Nm,
                d: Option<measure::Distance>,
                uncertain: bool| {
        let mut details =
            json!({"distance_nm": d.map(|d| d.nm), "uncertain": uncertain, "rule_nm": rule});
        if let Some(d) = d {
            finer(&mut details, &d, rule);
            // In the references' order, as the finding's are (#2679).
            let d = if a.owner <= b.owner { d } else { d.turned() };
            details["at"] = ends(&d);
        }
        finding(
            Code::DrcHoleSpacing,
            Severity::Error,
            board,
            vec![a.owner.clone(), b.owner.clone()],
            format!(
                "{} and {}'s holes are under {rule} nm apart",
                a.owner, b.owner
            ),
            details,
        )
    };
    // First the overlaps, joined: each hole against its neighbours of
    // greater index.
    let mut sets = (0..n)
        .into_par_iter()
        .fold(
            || Clusters::new(n),
            |mut sets, i| {
                let ba = s.holes[i].shape.body();
                for near in index.near(&i, 1) {
                    let j = near.key;
                    if j > i
                        && meet(i, j)
                        && measure::closer(&ba, &s.holes[j].shape.body(), 1) == Verdict::Yes
                    {
                        sets.union(i, j);
                    }
                }
                sets
            },
        )
        .reduce(|| Clusters::new(n), Clusters::merge);
    let root: Vec<usize> = (0..n).map(|i| sets.find(i)).collect();
    // Then the rule, between holes of different clusters only: a cluster's
    // own holes are its finding.
    let mut out: Vec<Finding> = (0..n)
        .into_par_iter()
        .flat_map_iter(|i| {
            let a = &s.holes[i];
            let ba = a.shape.body();
            index
                .near(&i, wide)
                .into_iter()
                .filter(|near| near.key > i && root[near.key] != root[i] && meet(i, near.key))
                .filter_map(|near| {
                    let b = &s.holes[near.key];
                    if !scope.reference(&a.owner) && !scope.reference(&b.owner) {
                        return None;
                    }
                    scope.judging();
                    let rule = if is_via(a) && is_via(b) {
                        preset.via_hole_spacing_nm
                    } else {
                        preset.hole_spacing_nm
                    };
                    let bb = b.shape.body();
                    let v = measure::closer(&ba, &bb, rule);
                    if v == Verdict::No {
                        return None;
                    }
                    let d = measure::distance(&ba, &bb);
                    Some(pair(a, b, rule, d, v == Verdict::Uncertain))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, r) in root.iter().enumerate() {
        members.entry(*r).or_default().push(i);
    }
    for list in members.into_values().filter(|l| l.len() > 1) {
        let holes: Vec<&super::shapes::HoleInfo> = list.iter().map(|&i| &s.holes[i]).collect();
        if !holes.iter().any(|h| scope.reference(&h.owner)) {
            continue;
        }
        scope.judging();
        if let [a, b] = holes[..] {
            let rule = if is_via(a) && is_via(b) {
                preset.via_hole_spacing_nm
            } else {
                preset.hole_spacing_nm
            };
            let d = measure::distance(&a.shape.body(), &b.shape.body());
            out.push(pair(a, b, rule, d, false));
            continue;
        }
        let mut refs: Vec<String> = holes.iter().map(|h| h.owner.clone()).collect();
        refs.sort();
        // Where the first of them overlaps another (#2679): each of a
        // cluster overlaps one at least.
        let mut details =
            json!({"overlapping": refs.len(), "distance_nm": 0, "rule_nm": preset.hole_spacing_nm});
        let first = holes[0].shape.body();
        if let Some(d) = list[1..].iter().find_map(|&j| {
            let b = s.holes[j].shape.body();
            (meet(list[0], j) && measure::closer(&first, &b, 1) == Verdict::Yes)
                .then(|| measure::distance(&first, &b))
                .flatten()
        }) {
            details["at"] = ends(&d);
        }
        let shown: Vec<&str> = refs.iter().take(3).map(String::as_str).collect();
        out.push(finding(
            Code::DrcHoleSpacing,
            Severity::Error,
            board,
            refs.clone(),
            if refs.len() > shown.len() {
                format!(
                    "{} holes overlap: {} and {} more",
                    refs.len(),
                    shown.join(", "),
                    refs.len() - shown.len()
                )
            } else {
                format!("{} holes overlap: {}", refs.len(), shown.join(", "))
            },
            details,
        ));
    }
    out
}

/// Copper and holes closer to the outline or a cutout than the rule, or
/// outside the board: once per item (pads and vias on both layers once).
pub fn edges(c: &Connectivity, s: &BoardShapes, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let opts = BodyOptions::default();
    let edge = Body::of_shape(&s.edges, &opts);
    let inside = Body::of_shape(&s.outline, &opts);
    if edge.is_empty() {
        return Vec::new();
    }
    // Each thing with its rule: its net's edge clearance.
    // In a dirty scope only the dirty keys, which hold every key of a
    // dirty reference (`live::dirty_of` widens them), so each reference's
    // least key is among them, as in a whole check (ryueda 21.C).
    let keys: Box<dyn Iterator<Item = &Key>> = match scope {
        Scope::All => Box::new(c.copper.items().map(|(k, _)| k)),
        Scope::Dirty(d) => Box::new(d.keys.iter()),
    };
    let mut things: BTreeMap<String, (std::borrow::Cow<Body>, super::rules::Resolved)> =
        BTreeMap::new();
    // Each item by its kind where a level sets `edge_clearance_by`
    // (ryueda 16.D).
    let by_subject = rules.by_subject() || rules.has_edge_by();
    // `details.rule` and `rule_kind` where a rule of this kind exists, as
    // on clearance findings (plan 1368 Task 8).
    let has_rules = by_subject || rules.has_edge_rules();
    for k in keys {
        if let Some(it) = c.copper.item(k)
            && let Some(b) = c.copper.bodies().body(k)
        {
            let rule = if by_subject {
                rules.edge_clearance_for(&subject_of(c, rules, k, it.layer))
            } else {
                rules.edge_clearance(it.net.as_deref())
            };
            things
                .entry(c.built.reference(k))
                .or_insert_with(|| (std::borrow::Cow::Borrowed(b), rule));
        }
    }
    // A hole is judged as the pad or via it is in (ryueda 27.A).
    let find = Find::new(&c.built, s, scope);
    for h in &s.holes {
        // A through pad's drill shares its pad's reference: `#hole` keeps
        // the two findings' IDs apart.
        if !scope.reference(&h.owner)
            && !matches!(scope, Scope::Dirty(d) if d.refs.contains(&format!("{}#hole", h.owner)))
        {
            continue;
        }
        things
            .entry(format!("{}#hole", h.owner))
            .or_insert_with(|| {
                use super::shapes::HoleOf;
                let net = match &h.of {
                    HoleOf::Pad { occ, pad } => find.pad(occ, pad).and_then(|p| p.net.as_deref()),
                    HoleOf::Via(id) => find.via(id.as_str()).map(|v| v.net.as_str()),
                    HoleOf::Hole(_) => None,
                };
                let rule = if by_subject {
                    rules.edge_clearance_for(&rules.subject_hole(h, net))
                } else {
                    rules.edge_clearance(net)
                };
                (std::borrow::Cow::Owned(h.shape.body()), rule)
            });
    }
    things
        .par_iter()
        .filter(|(r, _)| scope.reference(r))
        .filter_map(|(r, (b, rule))| {
            let b: &Body = b;
            scope.judging();
            let source = &rule.source;
            let rule = rule.value;
            let v = measure::closer(b, &edge, rule);
            let outside = v == Verdict::No
                && !b.solids.first().is_some_and(|x| measure::contains(&inside, x.probe()).is_yes());
            if v == Verdict::No && !outside {
                return None;
            }
            let reference = r.clone();
            let d = measure::distance(b, &edge);
            Some(finding(
                Code::DrcEdgeClearance,
                Severity::Error,
                board,
                vec![reference.clone()],
                if outside {
                    format!("{reference} is outside the board")
                } else {
                    format!("{reference} is under {rule} nm from the board's edge")
                },
                {
                    let mut x = json!({"distance_nm": d.map(|d| d.nm), "outside": outside, "hole": r.ends_with("#hole"), "uncertain": v == Verdict::Uncertain, "rule_nm": rule});
                    if let Some(d) = d.filter(|_| !outside) {
                        finer(&mut x, &d, rule);
                    }
                    if has_rules {
                        // `<level> edge_clearance_by.<kind>` where the entry
                        // decided (ryueda 16.D).
                        let (level, kind) = edge_rule_kind(source);
                        x["rule"] = json!(level);
                        x["rule_kind"] = json!(kind);
                    }
                    x
                },
            ))
        })
        .collect()
}

/// A resolved edge rule's level and kind: `rule:x edge_clearance_by.via`
/// is `rule:x` by `edge_clearance_by.via`; anything else is the plain
/// `edge_clearance`.
fn edge_rule_kind(source: &str) -> (&str, &str) {
    match source.split_once(" edge_clearance_by.") {
        Some((level, _)) => (level, &source[level.len() + 1..]),
        None => (source, "edge_clearance"),
    }
}

/// Courtyards touching, courtyards judged by their box, and parts nearer
/// than their component spacing (ryueda 16.E).
pub fn courtyards(
    c: &Connectivity,
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    let gap = rules.courtyard_clearance().value;
    // Pairs are sought as far as the widest component spacing (16.E).
    let reach = gap.max(rules.spacing_reach());
    let labels = rules.labels();
    let pads: HashMap<&str, Vec<ryu_board::geom::Point>> = if reach > gap {
        let mut m: HashMap<&str, Vec<_>> = HashMap::new();
        for p in &s.pads {
            m.entry(p.occurrence.as_str()).or_default().push(p.at);
        }
        m
    } else {
        HashMap::new()
    };
    let frame = |c: &super::shapes::CourtyardInfo| {
        let at = pads
            .get(c.occurrence.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        super::dfa::frame_of(&c.frame, at, super::dfa::turn_of(&c.frame))
    };
    let opts = BodyOptions::default();
    let mut out: Vec<Finding> = s
        .courtyards
        .iter()
        .filter(|c| c.open && scope.reference(&c.owner))
        .map(|c| {
            finding(
                Code::DrcCourtyardOpen,
                Severity::Warning,
                board,
                vec![c.owner.clone()],
                format!("{}'s courtyard doesn't close; judged by its box", c.owner),
                Value::Null,
            )
        })
        .collect();
    // The pairs judged, each lesser index first, with their bodies: every
    // pair near enough, or in a dirty scope each dirty courtyard's, found
    // in the kept index (ryueda 21.C), which holds each side on a layer.
    let keys = super::kept::Courtyards::keys(&s.courtyards);
    let index = &c.courtyards.index;
    let body = |i: usize| {
        index
            .body(&keys[i])
            .cloned()
            .unwrap_or_else(|| Body::of_shape(&s.courtyards[i].shape, &opts))
    };
    let pairs: Vec<(usize, usize)> = match scope {
        Scope::All => {
            let bodies: Vec<Body> = s
                .courtyards
                .iter()
                .map(|c| Body::of_shape(&c.shape, &opts))
                .collect();
            ryu_copper::index::Index::from_bodies(
                1,
                bodies
                    .into_iter()
                    .enumerate()
                    .map(|(i, b)| (i, 0, b))
                    .collect(),
                opts,
            )
            .pairs(0, reach)
            .into_iter()
            .map(|p| (p.a, p.b))
            .collect()
        }
        Scope::Dirty(_) => {
            let at: HashMap<&super::kept::CourtyardKey, usize> =
                keys.iter().enumerate().map(|(i, k)| (k, i)).collect();
            let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
            for (i, x) in s.courtyards.iter().enumerate() {
                if !scope.reference(&x.owner) {
                    continue;
                }
                let Some(b) = index.body(&keys[i]) else {
                    continue;
                };
                for n in index.near_body(usize::from(x.bottom), b, reach) {
                    if let Some(&j) = at.get(&n.key)
                        && j != i
                    {
                        pairs.insert((i.min(j), i.max(j)));
                    }
                }
            }
            pairs.into_iter().collect()
        }
    };
    // Two parts' bodies nearer than the spacing they need facing as they
    // do, unless a height gap clears them (ryueda 16.E).
    let spacing = |na: &str,
                   nb: &str,
                   a: &super::shapes::CourtyardInfo,
                   b: &super::shapes::CourtyardInfo,
                   ba: &Body,
                   bb: &Body| {
        let (sa, sb) = (
            rules.subject_placed(&a.owner, &labels, a.bottom),
            rules.subject_placed(&b.owner, &labels, b.bottom),
        );
        let facing = super::dfa::facing(&frame(a), &frame(b));
        let need = rules.spacing_need(&sa, &sb, facing)?;
        if need.value <= gap {
            return None;
        }
        let vertical = rules.spacing_vertical(&sa, &sb);
        if let Some(v) = vertical
            && super::dfa::height_gap(a.span, b.span).is_some_and(|g| g >= v)
        {
            return None;
        }
        let d = measure::distance(ba, bb)?;
        let verdict = under(&d, need.value);
        if verdict == Verdict::No {
            return None;
        }
        let mut details = json!({
            "parts": [na, nb],
            "facing": facing,
            "distance_nm": d.nm,
            "rule_nm": need.value,
            "rule": need.source,
            "rule_kind": "component_spacing",
            "uncertain": verdict == Verdict::Uncertain,
        });
        finer(&mut details, &d, need.value);
        if let Some(v) = vertical {
            details["vertical_nm"] = json!(v);
        }
        Some(finding(
            Code::DrcComponentSpacing,
            Severity::Error,
            board,
            vec![na.to_owned(), nb.to_owned()],
            format!(
                "{na} and {nb} are {} nm apart facing {}, under the {} nm spacing ({})",
                figure(&d, need.value),
                facing.as_str(),
                need.value,
                need.source
            ),
            details,
        ))
    };
    let found: Vec<Finding> = pairs
        .into_par_iter()
        .filter_map(|(pa, pb)| {
            struct Pair {
                a: usize,
                b: usize,
            }
            let p = Pair { a: pa, b: pb };
            // Courtyards only meet on one side.
            if s.courtyards[p.a].bottom != s.courtyards[p.b].bottom {
                return None;
            }
            let (a, b) = (&s.courtyards[p.a], &s.courtyards[p.b]);
            // #1615: two parts a merge gave one label are told apart by
            // their occurrences.
            let (na, nb) = if a.owner == b.owner {
                (
                    format!("{board}:{}", a.occurrence),
                    format!("{board}:{}", b.occurrence),
                )
            } else {
                (a.owner.clone(), b.owner.clone())
            };
            // Judged when a name its finding gives is dirty, as the merge
            // keeps the last check's by those names (21.C's review): a
            // label's dirt never judges again a clean pair it shares.
            if !scope.reference(&na) && !scope.reference(&nb) {
                return None;
            }
            scope.judging();
            let (ba, bb) = (body(p.a), body(p.b));
            let v = if gap == 0 {
                measure::touches(&ba, &bb)
            } else {
                measure::closer(&ba, &bb, gap)
            };
            if v == Verdict::No {
                if reach <= gap {
                    return None;
                }
                return spacing(&na, &nb, a, b, &ba, &bb);
            }
            Some(finding(
                Code::DrcCourtyardOverlap,
                Severity::Error,
                board,
                vec![na.clone(), nb.clone()],
                if gap == 0 {
                    format!("{na} and {nb}'s courtyards touch")
                } else {
                    format!("{na} and {nb}'s courtyards are closer than {gap} nm")
                },
                if gap == 0 {
                    json!({"uncertain": v == Verdict::Uncertain})
                } else {
                    json!({"uncertain": v == Verdict::Uncertain, "rule_nm": gap})
                },
            ))
        })
        .collect();
    out.extend(found);
    out
}

/// What changed since a board's last check (ryueda 7.E): layout keys
/// whose item or hole changed or whose island did (its ID or its
/// claims), board objects whose piece changed, and every reference
/// either names, before and after.
#[derive(Debug, Default)]
pub struct Dirty {
    /// The pads, by occurrence and name, whose flashed copper the edit
    /// moved (#2144's review): one that lost its last copper has no layout
    /// key left to name it, yet its openings are judged as before.
    pub pads: BTreeSet<(String, String)>,
    pub keys: std::collections::BTreeSet<Key>,
    pub objs: std::collections::BTreeSet<super::shapes::Obj>,
    pub refs: std::collections::BTreeSet<String>,
    /// The boxes the copper edit marked (ryueda 21.C).
    pub marks: Vec<ryu_board::geom::Rect>,
    /// How many objects or pairs the scoped rules judged in it.
    pub judged: std::sync::atomic::AtomicUsize,
    /// The board's pieces, when its shapes are theirs concatenated (no
    /// unused copper left out): the scoped rules find the dirty objects
    /// in them, not by testing every object (ryueda 21.C, #1127).
    pub(crate) pieces: Option<super::shapes::Pieces>,
    /// The keys the edit changed, before the set was widened by
    /// reference: its items and holes, those whose island or claims
    /// moved, and those the copper re-resolved (plan 1478 addendum 7).
    /// `None` where unknown.
    pub(crate) moved: Option<BTreeSet<Key>>,
    /// The nets whose tracks, vias or pads changed, those of a deleted
    /// one too (ryueda 16.H): the net rules' ([`Keep::Netwise`]) judge them.
    pub(crate) nets: BTreeSet<String>,
    /// Every corner and end of a track the edit changed, where it was and
    /// where it is, by layer (ryueda 27.A): where who is whose neighbour
    /// may have changed.
    pub(crate) corners: BTreeSet<(super::file::CopperLayer, ryu_board::geom::Point)>,
    /// Whether some layer's pours aren't the last check's by net and
    /// clearance (#2323): how wide a hole a via cuts there is by all of
    /// them, wherever they are.
    pub(crate) planes: bool,
}

impl Dirty {
    /// Takes in what the edit changed for a rule without changing it
    /// (ryueda 27.A): each input of [`Reads`] an edit can move from beyond
    /// the objects it wrote. `rooms` and `poured` name those whose
    /// rooms and whose `in_pour` answer changed.
    pub(crate) fn widen(
        &mut self,
        conn: &Connectivity,
        s: &BoardShapes,
        board: &str,
        rules: &Rules,
        rooms: &[String],
        poured: &BTreeSet<String>,
    ) {
        let mut more = BTreeSet::new();
        let mut seen: Vec<Reads> = Vec::new();
        for &input in KEPT.iter().flat_map(|r| r.reads) {
            if seen.contains(&input) {
                continue;
            }
            seen.push(input);
            match input {
                // The edit's own objects, keys and islands, and what they
                // name before and after (`live::dirty_of`); the copper near
                // them, by those keys and `marks`; their `nets`.
                Reads::OwnCopper
                | Reads::OwnArt
                | Reads::Nearby
                | Reads::Pours
                | Reads::Islands
                | Reads::NetCopper => {}
                // A change builds the state anew (`live::rules_key`).
                Reads::Rules => {}
                // Compared with the last check's (`lint::read`).
                Reads::Served => {}
                Reads::Joints => more.extend(self.joined(conn, s, board)),
                Reads::Chain => more.extend(self.chained(s, rules)),
                Reads::Rooms => more.extend(rooms.iter().cloned()),
                Reads::InPour => more.extend(poured.iter().cloned()),
            }
        }
        more.retain(|r| !self.refs.contains(r));
        if more.is_empty() {
            return;
        }
        // A net rule that asks a room or a pour ([`track_necks`]) judges
        // the whole net of a track whose answer changed.
        if rules.sets(|x| x.neck.is_some()) {
            self.nets.extend(
                (s.tracks.iter())
                    .filter(|t| more.contains(&format!("{board}:track/{}", t.id)))
                    .map(|t| t.net.clone()),
            );
        }
        // What a rule reads of a place it judges is judged there again too.
        // By ID: no reference is made of each of the board's objects.
        let ids = |kind: &str| -> BTreeSet<&str> {
            (more.iter())
                .filter_map(|r| r.strip_prefix(board)?.strip_prefix(':')?.strip_prefix(kind))
                .collect()
        };
        let (tracks, vias, pours) = (ids("track/"), ids("via/"), ids("pour/"));
        // Bounds only of what is named: an arc's take working out.
        let named = |on: bool, b: &dyn Fn() -> Option<ryu_board::geom::Rect>| {
            if on { b() } else { None }
        };
        self.marks.extend(
            (s.tracks.iter())
                .filter_map(|t| named(tracks.contains(t.id.as_str()), &|| t.shape.bounds()))
                .chain(
                    (s.vias.iter())
                        .filter_map(|v| named(vias.contains(v.id.as_str()), &|| v.shape.bounds())),
                )
                .chain(
                    (s.pads.iter())
                        .filter_map(|p| named(more.contains(&p.reference), &|| p.copper.bounds())),
                )
                .chain(
                    (s.pours.iter())
                        .filter(|p| pours.contains(p.id.as_str()))
                        .flat_map(|p| {
                            p.regions
                                .iter()
                                .filter_map(|r| r.bounds())
                                .collect::<Vec<_>>()
                        }),
                ),
        );
        self.keys
            .extend(more.iter().flat_map(|r| conn.built.keys_named(r)).cloned());
        self.refs.extend(more);
    }

    /// The SMD pads whose tracks' first bends a change may have moved,
    /// covered or bared: those of a net the edit touched with a mark within
    /// the longest `smd_to_corner`, which is as far as a bend is looked for.
    fn chained(&self, s: &BoardShapes, rules: &Rules) -> Vec<String> {
        // What stands where no level says (`Rules::smd_to_corner_of`).
        let reach = (rules.widest_of(|x| x.smd_to_corner_nm))
            .unwrap_or(0)
            .max(super::rules::SMD_TO_CORNER_NM);
        s.pads
            .iter()
            .filter(|p| !(p.top && p.bottom || p.inner))
            .filter(|p| p.net.as_ref().is_some_and(|n| self.nets.contains(n)))
            .filter(|p| {
                // From where a track leaves its pad: within its half sides.
                self.near(p.at, reach + p.size[0] / 2 + p.size[1] / 2 + 2)
            })
            .map(|p| p.reference.clone())
            .collect()
    }

    /// The tracks with a corner or an end where a changed track has or had
    /// one: whoever is between two of them, or no longer is, decides
    /// whether they are neighbours (#2183). Found by the copper's index:
    /// asking every track is most of what a small edit's rules cost.
    fn joined(&self, conn: &Connectivity, s: &BoardShapes, board: &str) -> BTreeSet<String> {
        use ryu_board::geom::{Point, Rect};
        let n = s.n();
        let met = |layer: super::file::CopperLayer, shape: &ryu_board::shape::Shape| {
            shape.parts.iter().any(|p| match &p.piece {
                ryu_board::shape::Piece::Stroke(k) => (k.path.iter())
                    .flat_map(|e| [e.start(), e.end()])
                    .any(|at| self.corners.contains(&(layer, at))),
                _ => false,
            })
        };
        let scan = || -> BTreeSet<String> {
            (s.tracks.iter())
                .filter(|t| met(t.layer, &t.shape))
                .map(|t| format!("{board}:track/{}", t.id))
                .collect()
        };
        let mut out = BTreeSet::new();
        for (layer, at) in &self.corners {
            // Copper of a layer the board hasn't is in no index.
            let Some(l) = layer.index(n) else {
                return scan();
            };
            // A little past the corner: a body may stand off its shape.
            let by = 1_000;
            let around = Rect::new(
                Point::new(at.x - by, at.y - by),
                Point::new(at.x + by, at.y + by),
            );
            for k in conn.copper.bodies().in_box(l, &around) {
                if let Key::Track(id) = &k
                    && (conn.copper.item(&k)).is_some_and(|it| met(*layer, &it.shape))
                {
                    out.insert(format!("{board}:track/{id}"));
                }
            }
        }
        debug_assert_eq!(out, scan(), "the index isn't the board's tracks");
        out
    }

    /// Whether `at` lies within `reach` of a box the edit marked (ryueda
    /// 16.D's regional rules): every item whose copper changed is marked,
    /// before and after, so a place beyond them all sees the same copper.
    pub fn near(&self, at: ryu_board::geom::Point, reach: i64) -> bool {
        let r = reach.max(0).saturating_add(1);
        self.marks.iter().any(|m| {
            at.x >= m.min.x.saturating_sub(r)
                && at.x <= m.max.x.saturating_add(r)
                && at.y >= m.min.y.saturating_sub(r)
                && at.y <= m.max.y.saturating_add(r)
        })
    }
}

impl Clone for Dirty {
    fn clone(&self) -> Dirty {
        Dirty {
            keys: self.keys.clone(),
            objs: self.objs.clone(),
            refs: self.refs.clone(),
            marks: self.marks.clone(),
            judged: std::sync::atomic::AtomicUsize::new(
                self.judged.load(std::sync::atomic::Ordering::Relaxed),
            ),
            pads: self.pads.clone(),
            pieces: self.pieces.clone(),
            moved: self.moved.clone(),
            nets: self.nets.clone(),
            corners: self.corners.clone(),
            planes: self.planes,
        }
    }
}

/// Where a scoped rule finds the tracks, vias, pads and holes it judges
/// and looks up (ryueda 21.C, #1127). In a dirty scope with the board's
/// pieces, those of the pieces the dirty references name, in the shapes'
/// order, and each looked up in its own piece: no rule tests or maps
/// every object of the board. Else every object, by maps made once.
/// A rule keeps its own `Scope` test, so either way it judges the same
/// objects in the same order.
pub(crate) struct Find<'a> {
    s: &'a BoardShapes,
    pieces: Option<(&'a super::shapes::Pieces, Vec<&'a super::shapes::ObjShapes>)>,
    pads: std::sync::OnceLock<HashMap<(&'a str, &'a str), &'a super::shapes::PadInfo>>,
    tracks: std::sync::OnceLock<HashMap<&'a str, &'a super::shapes::TrackInfo>>,
    vias: std::sync::OnceLock<HashMap<&'a str, &'a super::shapes::ViaInfo>>,
}

impl<'a> Find<'a> {
    /// Every object of the board, by maps.
    pub(crate) fn whole(s: &'a BoardShapes) -> Find<'a> {
        Find {
            s,
            pieces: None,
            pads: Default::default(),
            tracks: Default::default(),
            vias: Default::default(),
        }
    }

    pub(crate) fn new(c: &super::layout::Built, s: &'a BoardShapes, scope: Scope<'a>) -> Find<'a> {
        let pieces = match scope {
            Scope::Dirty(d) => d
                .pieces
                .as_ref()
                .and_then(|ps| Some((ps, Self::named(c, d, ps)?))),
            Scope::All => None,
        };
        Find {
            s,
            pieces,
            pads: Default::default(),
            tracks: Default::default(),
            vias: Default::default(),
        }
    }

    /// The pieces holding every object a dirty reference names, in the
    /// pieces' order (the shapes'): the dirty objects', each board
    /// object's its reference names, and each placement's whose layout
    /// keys a reference names. `None` when a reference names neither a
    /// board object nor a layout key: then every object is tested.
    fn named(
        c: &super::layout::Built,
        d: &Dirty,
        ps: &'a super::shapes::Pieces,
    ) -> Option<Vec<&'a super::shapes::ObjShapes>> {
        use super::shapes::Obj;
        let board = c.board.as_str();
        let mut objs: BTreeSet<Obj> = d.objs.clone();
        for r in &d.refs {
            let mut found = false;
            if let Some(rest) = r.strip_prefix(board).and_then(|x| x.strip_prefix(':')) {
                let parse = |what: &str| crate::id::Id::parse(rest.split_once('/')?.1, what).ok();
                let obj = match rest.split_once('/').map(|(k, _)| k) {
                    Some("track") => parse("track").map(Obj::Track),
                    Some("via") => parse("via").map(Obj::Via),
                    Some("hole") => parse("hole").map(Obj::Hole),
                    Some("keepout") => parse("keepout").map(Obj::Keepout),
                    Some("drawing") => parse("drawing").map(Obj::Drawing),
                    Some("room") => parse("room").map(Obj::Room),
                    _ => None,
                };
                if let Some(o) = obj {
                    objs.insert(o);
                    found = true;
                }
            }
            for k in c.keys_named(r) {
                found = true;
                let occ = match k {
                    Key::Pad { occ, .. } | Key::PadDrill { occ, .. } | Key::Graphic { occ, .. } => {
                        occ
                    }
                    _ => continue,
                };
                objs.insert(Obj::Placement(occ.clone()));
            }
            if !found {
                return None;
            }
        }
        Some(
            objs.iter()
                .filter_map(|o| ps.by.get(o).map(|(_, x)| &**x))
                .collect(),
        )
    }

    /// Whether it reads the pieces, not every object.
    #[cfg(test)]
    pub(crate) fn in_pieces(&self) -> bool {
        self.pieces.is_some()
    }

    /// Every object of one kind a rule may judge: the named pieces', or
    /// the board's.
    fn all<T>(
        &self,
        whole: &'a [T],
        of: impl Fn(&'a super::shapes::ObjShapes) -> &'a [T],
    ) -> Vec<&'a T> {
        match &self.pieces {
            Some((_, named)) => named.iter().flat_map(|x| of(x).iter()).collect(),
            None => whole.iter().collect(),
        }
    }

    pub(crate) fn tracks(&self) -> Vec<&'a super::shapes::TrackInfo> {
        self.all(&self.s.tracks, |x| &x.tracks)
    }

    pub(crate) fn vias(&self) -> Vec<&'a super::shapes::ViaInfo> {
        self.all(&self.s.vias, |x| &x.vias)
    }

    pub(crate) fn pads(&self) -> Vec<&'a super::shapes::PadInfo> {
        self.all(&self.s.pads, |x| &x.pads)
    }

    pub(crate) fn holes(&self) -> Vec<&'a super::shapes::HoleInfo> {
        self.all(&self.s.holes, |x| &x.holes)
    }

    /// The piece of one object, when the pieces are read.
    fn piece(&self, o: super::shapes::Obj) -> Option<Option<&'a super::shapes::ObjShapes>> {
        let (ps, _) = self.pieces.as_ref()?;
        Some(ps.by.get(&o).map(|(_, x)| &**x))
    }

    /// The pad `occ`'s `pad`, as a map of every pad finds it (the last).
    /// A plated hole's ring (`<board>:hole/<id>`, no pad name) is in its
    /// hole's piece (#1383).
    pub(crate) fn pad(&self, occ: &str, pad: &str) -> Option<&'a super::shapes::PadInfo> {
        let hole = occ
            .split_once(":hole/")
            .filter(|_| pad.is_empty())
            .and_then(|(_, id)| crate::id::Id::parse(id, "hole").ok());
        let obj = match hole {
            Some(hid) => super::shapes::Obj::Hole(hid),
            None => super::shapes::Obj::Placement(occ.to_owned()),
        };
        match self.piece(obj) {
            Some(x) => x?
                .pads
                .iter()
                .rev()
                .find(|p| p.occurrence == occ && p.pad == pad),
            None => self
                .pads
                .get_or_init(|| {
                    self.s
                        .pads
                        .iter()
                        .map(|p| ((p.occurrence.as_str(), p.pad.as_str()), p))
                        .collect()
                })
                .get(&(occ, pad))
                .copied(),
        }
    }

    pub(crate) fn track(&self, id: &str) -> Option<&'a super::shapes::TrackInfo> {
        match crate::id::Id::parse(id, "track")
            .ok()
            .and_then(|i| self.piece(super::shapes::Obj::Track(i)))
        {
            Some(x) => x?.tracks.iter().rev().find(|t| t.id.as_str() == id),
            None => self
                .tracks
                .get_or_init(|| self.s.tracks.iter().map(|t| (t.id.as_str(), t)).collect())
                .get(id)
                .copied(),
        }
    }

    pub(crate) fn via(&self, id: &str) -> Option<&'a super::shapes::ViaInfo> {
        match crate::id::Id::parse(id, "via")
            .ok()
            .and_then(|i| self.piece(super::shapes::Obj::Via(i)))
        {
            Some(x) => x?.vias.iter().rev().find(|v| v.id.as_str() == id),
            None => self
                .vias
                .get_or_init(|| self.s.vias.iter().map(|v| (v.id.as_str(), v)).collect())
                .get(id)
                .copied(),
        }
    }
}

/// Which objects a rule judges.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    All,
    Dirty(&'a Dirty),
}

impl Scope<'_> {
    /// Whether a regional rule judges a place (ryueda 16.D): everywhere
    /// in a whole check; in an edit's, within `reach` of a mark.
    pub fn near(&self, at: ryu_board::geom::Point, reach: i64) -> bool {
        match self {
            Scope::All => true,
            Scope::Dirty(d) => d.near(at, reach),
        }
    }

    /// Whether a regional rule emits a finding of `refs` at `at` looking
    /// `reach` around: everywhere in a whole check; in an edit's, where one
    /// of its references is dirty or it lies within `reach` of a mark. The
    /// complement of [`kept_regional`], so a live check neither keeps a
    /// finding it judges again nor loses one it doesn't.
    pub fn judges(&self, refs: &[String], at: ryu_board::geom::Point, reach: i64) -> bool {
        match self {
            Scope::All => true,
            Scope::Dirty(d) => {
                d.near(at, reach)
                    || refs.iter().any(|r| {
                        d.refs.contains(r)
                            || r.split_once('#').is_some_and(|(a, _)| d.refs.contains(a))
                    })
            }
        }
    }

    pub fn key(&self, k: &Key) -> bool {
        match self {
            Scope::All => true,
            Scope::Dirty(d) => d.keys.contains(k),
        }
    }

    /// Whether the scope holds a reference: itself, or the object it is a
    /// part of (`<owner>#hole`, `<pour>#<k>`).
    pub fn reference(&self, r: &str) -> bool {
        match self {
            Scope::All => true,
            Scope::Dirty(d) => {
                d.refs.contains(r) || r.split_once('#').is_some_and(|(a, _)| d.refs.contains(a))
            }
        }
    }

    pub fn any(&self, refs: &[String]) -> bool {
        refs.iter().any(|r| self.reference(r))
    }

    /// Whether a net rule judges `net` ([`Keep::Netwise`]).
    pub(crate) fn net(&self, net: &str) -> bool {
        match self {
            Scope::All => true,
            Scope::Dirty(d) => d.nets.contains(net),
        }
    }

    /// Counts one object or pair judged in a dirty scope.
    pub fn judging(&self) {
        if let Scope::Dirty(d) = self {
            d.judged.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// The findings about a designator (ryueda 16.B): those that carry fixes.
/// A silk pair's finding's key: its two owners and its code.
type SilkKey = (String, String, &'static str);

pub const DESIGNATOR_CODES: [Code; 7] = [
    Code::SilkOverPad,
    Code::SilkOverVia,
    Code::SilkOverlap,
    Code::SilkOffBoard,
    Code::SilkTextSmall,
    Code::DesignatorUnreadable,
    Code::DesignatorUnderPart,
];

/// One shape of an owner's silk on a side (ryueda 16.B): a part's
/// (`<board>:<label>`: its footprint's art and its fields) or a board
/// drawing's (`<board>:drawing/<id>`).
pub(crate) struct SilkItem<'a> {
    pub owner: &'a str,
    pub layer: &'static str,
    pub side: usize,
    pub shape: &'a Shape,
    /// A designator's strokes (the same shape `designators` holds).
    pub designator: bool,
}

/// Every silk item, top then bottom, in the layers' order.
pub(crate) fn silk_items(s: &BoardShapes) -> Vec<SilkItem<'_>> {
    let mut v = Vec::new();
    for (side, layer) in [(0usize, "silk.top"), (1, "silk.bottom")] {
        let des: BTreeMap<&str, Vec<&Shape>> = s
            .designators
            .iter()
            .filter(|d| d.layer == layer)
            .fold(BTreeMap::new(), |mut m, d| {
                m.entry(d.owner.as_str())
                    .or_insert_with(Vec::new)
                    .push(&d.shape);
                m
            });
        for (owner, sh) in s.layers.get(layer).into_iter().flatten() {
            let designator = des.get(owner.as_str()).is_some_and(|v| v.contains(&&**sh));
            v.push(SilkItem {
                owner,
                layer,
                side,
                shape: sh,
                designator,
            });
        }
    }
    v
}

/// A silk finding's details with the designator it advises moving, as its
/// part places it (#1488).
trait WithMoved {
    fn with_moved(self, d: Option<&super::shapes::DesignatorInfo>) -> Value;
}

impl WithMoved for Value {
    fn with_moved(mut self, d: Option<&super::shapes::DesignatorInfo>) -> Value {
        if let (Some(d), Some(m)) = (d, self.as_object_mut()) {
            m.insert("moved".into(), json!(d.refdes));
            m.insert("ref_at_nm".into(), json!(d.field_at));
            m.insert("part_at_nm".into(), json!(d.part_at));
            m.insert("part_rotation_mdeg".into(), json!(d.part_mdeg));
            m.insert("bottom".into(), json!(d.bottom));
        }
        self
    }
}

/// Whether two bodies are within `need` of each other, touching
/// included (ryueda 16.B's silk rules; a need of 0 is touching alone).
pub(crate) fn near_rule(a: &Body, b: &Body, need: i64) -> Verdict {
    match measure::touches(a, b) {
        Verdict::Yes => Verdict::Yes,
        t => match (t, measure::closer(a, b, need)) {
            (_, Verdict::Yes) => Verdict::Yes,
            (Verdict::No, Verdict::No) => Verdict::No,
            _ => Verdict::Uncertain,
        },
    }
}

/// Silk over, or nearer than `silk_to_mask_nm` to, a mask opening on its
/// side (`silk_over_pad`, an error), and over or nearer than
/// `silk_to_via_nm` to a tented via's disc (`silk_over_via`, a warning)
/// (ryueda 16.B). One finding per silk owner and opening or via, the
/// nearest piece's. Its own pads count: a part's designator on its own
/// pad is clipped as surely as on another's.
pub fn silk_over(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let items = silk_items(s);
    if items.is_empty() {
        return Vec::new();
    }
    let labels = rules.labels();
    let opts = BodyOptions::default();
    let n = s.n();
    let reach = rules.widest_silk().max(1);
    // Keyed by (over a pad, owner, target, its own art).
    let mut out: BTreeMap<(bool, String, String, bool), Finding> = BTreeMap::new();
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let silk_layer = ["silk.top", "silk.bottom"][side];
        // Targets: openings, then tented vias reaching this side.
        let ops = openings_on(s, board, side, layer);
        let vias: Vec<&super::shapes::ViaInfo> = s
            .vias
            .iter()
            .filter(|v| v.mask == super::rules::ViaMask::Tented)
            .filter(|v| {
                if side == 0 {
                    v.from == 0
                } else {
                    v.to == n - 1
                }
            })
            .collect();
        if ops.is_empty() && vias.is_empty() {
            continue;
        }
        // An edit's check judges a silk item against a target only where
        // it names one of them (ryueda 23.E): an item it doesn't name is
        // sought only when some target is named.
        // And then only near a named target: within the reach of its
        // bounds, and a millimetre over for the bodies' arcs.
        let whole = matches!(scope, Scope::All);
        let named: Vec<ryu_board::geom::Rect> = if whole {
            Vec::new()
        } else {
            ops.iter()
                .filter(|o| scope.reference(&o.reference))
                .filter_map(|o| o.shape.bounds())
                .chain(
                    vias.iter()
                        .filter(|v| scope.reference(&format!("{board}:via/{}", v.id)))
                        .filter_map(|v| v.shape.bounds()),
                )
                .map(|r| grown_by(r, reach.saturating_add(SOUGHT_SLACK_NM)))
                .collect()
        };
        let mine: Vec<&SilkItem> = items
            .iter()
            .filter(|i| i.side == side)
            .filter(|i| {
                whole
                    || scope.reference(i.owner)
                    || i.shape
                        .bounds()
                        .is_none_or(|b| named.iter().any(|n| meets(n, &b)))
            })
            .collect();
        if mine.is_empty() {
            continue;
        }
        // The targets any of those could meet: in an edit's check, within
        // the reach of one's bounds, and a millimetre over.
        let near_mine: Vec<ryu_board::geom::Rect> = if whole {
            Vec::new()
        } else {
            mine.iter()
                .filter_map(|i| i.shape.bounds())
                .map(|r| grown_by(r, reach.saturating_add(SOUGHT_SLACK_NM)))
                .collect()
        };
        let wanted = |sh: &ryu_board::shape::Shape| {
            whole
                || sh
                    .bounds()
                    .is_none_or(|b| near_mine.iter().any(|n| meets(n, &b)))
        };
        let mut targets: Vec<(Code, String, Body)> = ops
            .iter()
            .filter(|o| wanted(&o.shape))
            .map(|o| {
                (
                    Code::SilkOverPad,
                    o.reference.clone(),
                    Body::of_shape(&o.shape, &opts),
                )
            })
            .collect();
        targets.extend(vias.iter().filter(|v| wanted(&v.shape)).map(|v| {
            (
                Code::SilkOverVia,
                format!("{board}:via/{}", v.id),
                Body::of_shape(&v.shape, &opts),
            )
        }));
        let index = ryu_copper::index::Index::from_bodies(
            1,
            targets
                .iter()
                .enumerate()
                .map(|(i, t)| (i, 0, t.2.clone()))
                .collect(),
            opts,
        );
        let found: Vec<(Code, String, String, bool, Finding)> = mine
            .into_par_iter()
            .flat_map_iter(|it| {
                let body = Body::of_shape(it.shape, &opts);
                let me = rules.subject_part(it.owner, crate::query::Kind::Silk, silk_layer, &labels);
                let mut got = Vec::new();
                for near in index.near_body(0, &body, reach) {
                    let (code, target, tb) = &targets[near.key];
                    if !scope.reference(it.owner) && !scope.reference(target) {
                        continue;
                    }
                    scope.judging();
                    let need = match code {
                        Code::SilkOverPad => rules.silk_to_mask_of(&me),
                        _ => rules.silk_to_via_of(&me),
                    };
                    let v = near_rule(&body, tb, need.value);
                    if v == Verdict::No {
                        continue;
                    }
                    let far = measure::distance(&body, tb);
                    let d = far.map_or(0, |d| d.nm);
                    let said = far.map_or_else(|| "0".to_owned(), |d| figure(&d, need.value));
                    // A footprint's own art by its own openings (ryueda
                    // 16.B, the coxswain's ruling): the fabricator clips
                    // it, harmlessly, so a warning; KiCad's stock 0402 draws
                    // its silk 0.1 mm off its pads.
                    let own_art = *code == Code::SilkOverPad
                        && !it.designator
                        && target.starts_with(&format!("{}/", it.owner));
                    let (sev, what) = match code {
                        Code::SilkOverPad if own_art => (Severity::Warning, "its own mask opening"),
                        Code::SilkOverPad => (Severity::Error, "the mask opening of"),
                        _ => (Severity::Warning, "the tented via"),
                    };
                    let mut details = json!({
                        "layer": silk_layer,
                        "distance_nm": d,
                        "rule_nm": need.value,
                        "rule": need.source,
                        "rule_kind": if *code == Code::SilkOverPad { "silk_to_mask" } else { "silk_to_via" },
                        "designator": it.designator,
                        "uncertain": v == Verdict::Uncertain,
                    });
                    if let Some(d) = &far {
                        finer(&mut details, d, need.value);
                    }
                    if own_art {
                        details["own_art"] = json!(true);
                    }
                    let refs = vec![it.owner.to_owned(), target.clone()];
                    let mut f = finding(
                            *code,
                            sev,
                            board,
                            refs.clone(),
                            format!(
                                "{}'s silk on {silk_layer} is {said} nm from {what} {target}, under the {} nm rule ({}); the fabricator {}",
                                it.owner,
                                need.value,
                                need.source,
                                if *code == Code::SilkOverPad { "clips it" } else { "prints it unevenly" },
                            ),
                            details,
                        );
                    // Its own art's warning is not its designator's error
                    // there: an id of its own, so either is new alone.
                    if own_art {
                        f.id = own_art_id(*code, board, &refs);
                    }
                    got.push((*code, it.owner.to_owned(), target.clone(), own_art, f));
                }
                got
            })
            .collect();
        // One per owner and target, and its own art apart: the nearest
        // piece's.
        for (code, owner, target, own_art, f) in found {
            let key = (code == Code::SilkOverPad, owner, target, own_art);
            let keep = match out.get(&key) {
                Some(old) => {
                    f.details["distance_nm"].as_i64() < old.details["distance_nm"].as_i64()
                }
                None => true,
            };
            if keep {
                out.insert(key, f);
            }
        }
    }
    out.into_values().collect()
}

/// How far past a rule's reach an edit's check seeks silk near what it
/// names (ryueda 23.E): far more than a body's arcs stray from its shape.
const SOUGHT_SLACK_NM: i64 = 1_000_000;

/// `r` grown by `by` every way.
fn grown_by(r: ryu_board::geom::Rect, by: i64) -> ryu_board::geom::Rect {
    ryu_board::geom::Rect {
        min: ryu_board::geom::Point::new(r.min.x.saturating_sub(by), r.min.y.saturating_sub(by)),
        max: ryu_board::geom::Point::new(r.max.x.saturating_add(by), r.max.y.saturating_add(by)),
    }
}

/// Whether two boxes share a point.
fn meets(a: &ryu_board::geom::Rect, b: &ryu_board::geom::Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// How a part's frame lies on the board, for `--ref-at`'s advice: turned
/// `mdeg`, mirrored on the bottom; nothing where it does neither (#1946).
fn frame_words(mdeg: i64, bottom: bool) -> String {
    let turned = (mdeg != 0).then(|| format!("turned {}°", crate::coord::degrees(mdeg)));
    let words: Vec<String> = turned
        .into_iter()
        .chain(bottom.then(|| "mirrored".to_owned()))
        .collect();
    if words.is_empty() {
        String::new()
    } else {
        format!(": {} with it", words.join(" and "))
    }
}

/// Silk of two owners on one layer touching, or nearer than the larger of
/// their `silk_to_silk_nm` (ryueda 16.B; #1095's `silk_ref_overlap`
/// widened from designators to all silk). A part's designator is held to
/// the rest of its own part's silk by the same rule (#2753), a warning
/// naming the part once; that silk's own pieces are never judged against
/// each other, being one footprint's drawing. A warning naming both,
/// nearest piece's distance.
pub fn silk_overlap(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let items = silk_items(s);
    if items.len() < 2 {
        return Vec::new();
    }
    // An edit's check judges only pairs with an end it names (ryueda
    // 23.E): with none, nothing; else only those ends' pairs are sought,
    // the same pairs a whole search keeps after its filter.
    let hot: Option<BTreeSet<usize>> = match scope {
        Scope::All => None,
        Scope::Dirty(_) => {
            let h: BTreeSet<usize> = (0..items.len())
                .filter(|&i| scope.reference(items[i].owner))
                .collect();
            if h.is_empty() {
                return Vec::new();
            }
            Some(h)
        }
    };
    let reach = rules.widest_silk();
    // And of the rest, only those that could pair with a named one: within
    // its reach of one's bounds, and a millimetre over for the bodies'
    // arcs, so every pair a whole search finds with a named end is found.
    let sought: Vec<bool> = match &hot {
        None => vec![true; items.len()],
        Some(h) => {
            let near: Vec<ryu_board::geom::Rect> = h
                .iter()
                .filter_map(|&i| items[i].shape.bounds())
                .map(|r| grown_by(r, reach.saturating_add(SOUGHT_SLACK_NM)))
                .collect();
            items
                .par_iter()
                .enumerate()
                .map(|(i, it)| {
                    h.contains(&i)
                        || it
                            .shape
                            .bounds()
                            .is_none_or(|b| near.iter().any(|n| meets(n, &b)))
                })
                .collect()
        }
    };
    let opts = BodyOptions::default();
    let bodies: Vec<Option<Body>> = items
        .par_iter()
        .zip(sought.par_iter())
        .map(|(i, &w)| w.then(|| Body::of_shape(i.shape, &opts)))
        .collect();
    let index = ryu_copper::index::Index::from_bodies(
        2,
        bodies
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((i, items[i].side, b.clone()?)))
            .collect(),
        opts,
    );
    let body = |i: usize| bodies[i].as_ref().expect("a paired item was sought");
    let labels = rules.labels();
    let mut best: BTreeMap<SilkKey, (i64, Finding)> = BTreeMap::new();
    for side in 0..2 {
        let pairs = match &hot {
            None => index.pairs(side, reach),
            Some(h) => index.pairs_with(side, reach, h),
        };
        let got: Vec<(SilkKey, (i64, Finding))> = pairs
            .into_par_iter()
            .filter_map(|p| {
                let (a, b) = (&items[p.a], &items[p.b]);
                // Its own part's silk is one drawing, but for its designator.
                let own = a.owner == b.owner;
                if own && a.designator == b.designator {
                    return None;
                }
                if !scope.reference(a.owner) && !scope.reference(b.owner) {
                    return None;
                }
                scope.judging();
                let layer = a.layer;
                let (x, y) = (
                    rules.silk_to_silk_of(&rules.subject_part(
                        a.owner,
                        crate::query::Kind::Silk,
                        layer,
                        &labels,
                    )),
                    rules.silk_to_silk_of(&rules.subject_part(
                        b.owner,
                        crate::query::Kind::Silk,
                        layer,
                        &labels,
                    )),
                );
                let need = if y.value > x.value { y } else { x };
                let v = near_rule(body(p.a), body(p.b), need.value);
                if v == Verdict::No {
                    return None;
                }
                let far = measure::distance(body(p.a), body(p.b));
                let d = far.map_or(0, |d| d.nm);
                let said =
                    far.map_or_else(|| crate::textconv::mm(0), |d| figure_mm(&d, need.value));
                // By owner; of one part's, its designator second.
                let first = if own {
                    b.designator
                } else {
                    a.owner <= b.owner
                };
                let (a, b) = if first { (a, b) } else { (b, a) };
                let label = |o: &str| o.split_once(':').map_or(o, |x| x.1).to_owned();
                // The designator moved, as its part places it: `--ref-at` is
                // in the part's frame, so the advice names the turn and the
                // mirror, and offers the board's frame too (#1488).
                let moved = b
                    .designator
                    .then(|| {
                        s.designators
                            .iter()
                            .find(|d| d.owner == b.owner && d.layer == layer)
                    })
                    .flatten();
                let fix = match moved {
                    Some(d) => format!(
                        "; move one with `ryueda board place {board} {} --ref-at DX,DY` \
                         (from the part, in its frame{}), or give the board position with \
                         `--ref-at-board X,Y`",
                        label(b.owner),
                        frame_words(d.part_mdeg, d.bottom),
                    ),
                    None => String::new(),
                };
                let refs = match own {
                    true => vec![b.owner.to_owned()],
                    false => vec![a.owner.to_owned(), b.owner.to_owned()],
                };
                let mut details = json!({
                    "layer": layer,
                    "distance_nm": d,
                    "rule_nm": need.value,
                    "rule": need.source,
                    "rule_kind": "silk_to_silk",
                    "designators": [a.designator, b.designator],
                    "uncertain": v == Verdict::Uncertain,
                });
                if let Some(far) = &far {
                    finer(&mut details, far, need.value);
                }
                if own {
                    details["own_part"] = json!(true);
                }
                Some((
                    (a.owner.to_owned(), b.owner.to_owned(), layer),
                    (
                        d,
                        finding(
                            Code::SilkOverlap,
                            Severity::Warning,
                            board,
                            refs,
                            format!(
                                "{} {} on {layer} of {}{fix}",
                                match own {
                                    true => format!(
                                        "{}'s designator and the rest of its part's silk",
                                        label(b.owner)
                                    ),
                                    false =>
                                        format!("{} and {}'s silk", label(a.owner), label(b.owner)),
                                },
                                if d == 0 {
                                    "overlap".to_owned()
                                } else {
                                    // Near, not touching, and by whose rule
                                    // (#2753).
                                    format!(
                                        "don't touch but are {said} apart, nearer than the {} \
                                         that silk_to_silk asks (set by {})",
                                        crate::textconv::mm(need.value),
                                        match need.source.as_str() {
                                            "board" => "the board's rules",
                                            other => other,
                                        }
                                    )
                                },
                                s.name
                            ),
                            details.with_moved(moved),
                        ),
                    ),
                ))
            })
            .collect();
        for (k, (d, f)) in got {
            if best.get(&k).is_none_or(|(old, _)| d < *old) {
                best.insert(k, (d, f));
            }
        }
    }
    best.into_values().map(|(_, f)| f).collect()
}

/// Each designator judged alone (ryueda 16.B): lower or thinner than
/// `silk_text` (`silk_text_small`), reading outside the board's
/// `designator_orientation` from its own side (`designator_unreadable`),
/// and touching another part's courtyard on its side
/// (`designator_under_part`).
pub fn designator_faults(
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    let opts = BodyOptions::default();
    let courts: Vec<(&super::shapes::CourtyardInfo, Body)> = s
        .courtyards
        .iter()
        .map(|c| (c, Body::of_shape(&c.shape, &opts)))
        .collect();
    // Courtyards by side, so a designator meets only those near it.
    let index = ryu_copper::index::Index::from_bodies(
        2,
        courts
            .iter()
            .enumerate()
            .map(|(i, (c, b))| (i, usize::from(c.bottom), b.clone()))
            .collect(),
        opts,
    );
    let labels = rules.labels();
    s.designators
        .par_iter()
        .flat_map_iter(|d| {
            designator_judged(d, board, rules, &labels, scope, &|side, b| {
                index
                    .in_box(side, b)
                    .into_iter()
                    .map(|i| (courts[i].0, &courts[i].1))
                    .collect()
            })
        })
        .collect()
}

/// The courtyards on a side whose kept bodies meet a box: `(courtyard, body)`.
type CourtsNear<'c> = dyn Fn(usize, &ryu_board::geom::Rect) -> Vec<(&'c super::shapes::CourtyardInfo, &'c Body)>
    + Sync
    + 'c;

/// What clears a `silk_text_small`, as commands that run as printed
/// (#2142): a low height by the placement's own size, a thin stroke by the
/// footprint, which alone holds it.
fn small_text_fix(
    board: &str,
    refdes: &str,
    footprint: Option<&str>,
    height_nm: Option<i64>,
    stroke_nm: Option<i64>,
) -> String {
    let mm = crate::textconv::mm;
    let height = height_nm.map(|h| {
        let ops = json!([{"ref": refdes, "fields": {"reference": {"size": [mm(h), mm(h)]}}}]);
        format!("set its size with `ryueda board place {board} --ops '{ops}'`")
    });
    let stroke = stroke_nm.map(|w| {
        let ops = json!([{"op": "set", "field": "reference", "thickness": mm(w)}]);
        let edit = |id: &str| format!("`ryueda footprint edit {id} --ops '{ops}'`");
        // As a command takes it: `lib/<alias>/footprint/<id>`. Only a
        // library's own project edits its footprints.
        let at = footprint.map(|f| {
            (
                f,
                crate::libcmd::target(f, crate::library::ObjKind::Footprint),
            )
        });
        match at {
            Some((_, Ok((alias, id)))) if alias != crate::project::SELF => format!(
                "set its footprint's stroke in the library `{alias}`'s own project with {}",
                edit(id.as_str())
            ),
            Some((f, _)) => format!("set its footprint's stroke with {}", edit(f)),
            None => format!("set its footprint's reference thickness to {}", mm(w)),
        }
    });
    [height, stroke]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", and ")
}

/// One designator judged as [`designator_faults`] judges it, against the
/// courtyards `near` finds on its side about its box.
fn designator_judged<'c>(
    d: &super::shapes::DesignatorInfo,
    board: &str,
    rules: &Rules,
    labels: &BTreeMap<&str, &super::rules::PartFacts>,
    scope: Scope,
    near: &CourtsNear<'c>,
) -> Vec<Finding> {
    let mine = scope.reference(&d.owner);
    let me = rules.subject_part(&d.owner, crate::query::Kind::Silk, &d.layer, labels);
    let mut out = Vec::new();
    if mine {
        scope.judging();
    }
    let (h, w) = rules.silk_text_of(&me);
    let low = h.as_ref().filter(|h| d.height_nm < h.value);
    let thin = w.as_ref().filter(|w| d.stroke_nm < w.value);
    if mine && (low.is_some() || thin.is_some()) {
        out.push(finding(
            Code::SilkTextSmall,
            Severity::Error,
            board,
            vec![d.owner.clone()],
            format!(
                "{}'s designator is {} nm high with a {} nm stroke, under {}; {}",
                d.refdes,
                d.height_nm,
                d.stroke_nm,
                [
                    low.map(|h| format!("{} nm high ({})", h.value, h.source)),
                    thin.map(|w| format!("a {} nm stroke ({})", w.value, w.source)),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" and "),
                small_text_fix(
                    board,
                    &d.refdes,
                    me.footprint,
                    low.map(|h| h.value),
                    thin.map(|w| w.value),
                ),
            ),
            json!({
                "layer": d.layer,
                "height_nm": d.height_nm,
                "stroke_nm": d.stroke_nm,
                "height_min_nm": h.as_ref().map(|h| h.value),
                "stroke_min_nm": w.as_ref().map(|w| w.value),
                "rule": low.or(thin).map(|r| r.source.clone()),
                "rule_kind": "silk_text",
            }),
        ));
    }
    let (o, src) = rules.orientation_of(&me);
    if mine && !o.reads(d.reading_mdeg) {
        out.push(finding(
            Code::DesignatorUnreadable,
            Severity::Warning,
            board,
            vec![d.owner.clone()],
            format!(
                "{}'s designator reads at {}° from the {}, which `{}` ({src}) doesn't read",
                d.refdes,
                d.reading_mdeg / 1000,
                if d.bottom { "bottom" } else { "top" },
                o.name()
            ),
            json!({
                "layer": d.layer,
                "reading_mdeg": d.reading_mdeg,
                "field_mdeg": d.field_mdeg,
                "orientation": o.name(),
                "rule": src,
                "rule_kind": "designator_orientation",
            }),
        ));
    }
    let body = Body::of_shape(&d.shape, &BodyOptions::default());
    let near = d
        .shape
        .bounds()
        .map(|b| near(usize::from(d.bottom), &b))
        .unwrap_or_default();
    for (c, cb) in near {
        if c.owner == d.owner || c.bottom != d.bottom {
            continue;
        }
        // A part moved over a still designator is dirty by the
        // courtyard's owner.
        if !mine && !scope.reference(&c.owner) {
            continue;
        }
        let v = measure::touches(&body, cb);
        if v == Verdict::No {
            continue;
        }
        out.push(finding(
            Code::DesignatorUnderPart,
            Severity::Warning,
            board,
            vec![d.owner.clone(), c.owner.clone()],
            format!(
                "{}'s designator lies under {}'s courtyard on the {}: hidden once it is fitted",
                d.refdes,
                c.owner.split_once(':').map_or(c.owner.as_str(), |x| x.1),
                if d.bottom { "bottom" } else { "top" }
            ),
            json!({"layer": d.layer, "under": c.owner, "uncertain": v == Verdict::Uncertain}),
        ));
    }
    out
}

/// `designator_faults` as [`RULES`] runs it (plan 1478 addendum 8, S4):
/// in a dirty scope only the designators a whole check would find
/// something of, those of a dirty owner and those meeting a dirty owner's
/// courtyard, judged against the kept courtyards
/// ([`super::kept::Courtyards`]) instead of every courtyard's body made
/// again. In the designators' order, as a whole check gives them.
fn designator_faults_in(
    c: &Connectivity,
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    if matches!(scope, Scope::All) {
        return designator_faults(s, board, rules, scope);
    }
    let opts = BodyOptions::default();
    // The dirty owners' courtyards, indexed by side: a designator meeting
    // none of them, of a clean owner, has nothing a whole check finds.
    let hot = ryu_copper::index::Index::from_bodies(
        2,
        s.courtyards
            .iter()
            .enumerate()
            .filter(|(_, x)| scope.reference(&x.owner))
            .map(|(i, x)| (i, usize::from(x.bottom), Body::of_shape(&x.shape, &opts)))
            .collect(),
        opts,
    );
    // Each occurrence's courtyards, in the shapes' order: the kept keys'
    // numbering.
    let mut by: HashMap<&str, Vec<&super::shapes::CourtyardInfo>> = HashMap::new();
    for x in &s.courtyards {
        by.entry(x.occurrence.as_str()).or_default().push(x);
    }
    let kept = &c.courtyards.index;
    let near = |side: usize, b: &ryu_board::geom::Rect| {
        kept.in_box(side, b)
            .into_iter()
            .filter_map(|k| {
                let x = *by.get(k.0.as_str())?.get(k.1)?;
                Some((x, kept.body(&k)?))
            })
            .collect()
    };
    let labels = rules.labels();
    s.designators
        .par_iter()
        .filter(|d| {
            scope.reference(&d.owner)
                || d.shape
                    .bounds()
                    .is_some_and(|b| !hot.in_box(usize::from(d.bottom), &b).is_empty())
        })
        .flat_map_iter(|d| designator_judged(d, board, rules, &labels, scope, &near))
        .collect()
}

/// Board text and drawings, and designators, that cross the outline or
/// lie outside it (#1280, a warning): a fabricator crops them, or refuses
/// the file. A footprint's own silk art is left alone: an edge part's
/// overhangs the edge on purpose. Silk nearer the outline than its
/// `silk_to_edge_nm` is the same finding (ryueda 16.B).
pub fn silk_edges(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let opts = BodyOptions::default();
    let edge = Body::of_shape(&s.edges, &opts);
    let inside = Body::of_shape(&s.outline, &opts);
    if edge.is_empty() {
        return Vec::new();
    }
    // Each owner's silk on each layer.
    let mut items: BTreeMap<(String, String), Vec<&Shape>> = BTreeMap::new();
    for layer in ["silk.top", "silk.bottom"] {
        for (owner, sh) in s.layers.get(layer).into_iter().flatten() {
            if owner.contains(":drawing/") {
                items
                    .entry((owner.clone(), layer.to_owned()))
                    .or_default()
                    .push(sh);
            }
        }
    }
    for d in &s.designators {
        items
            .entry((d.owner.clone(), d.layer.clone()))
            .or_default()
            .push(&d.shape);
    }
    let items: Vec<_> = items.into_iter().collect();
    let labels = rules.labels();
    items
        .into_par_iter()
        .filter(|((owner, _), _)| scope.reference(owner))
        .filter_map(|((owner, layer), shapes)| {
            scope.judging();
            let need = rules.silk_to_edge_of(&rules.subject_part(
                &owner,
                crate::query::Kind::Silk,
                &layer,
                &labels,
            ));
            let (mut across, mut outside, mut near) = (Verdict::No, false, Verdict::No);
            for sh in shapes {
                let b = Body::of_shape(sh, &opts);
                match measure::touches(&b, &edge) {
                    Verdict::Yes => across = Verdict::Yes,
                    Verdict::Uncertain if across == Verdict::No => across = Verdict::Uncertain,
                    Verdict::Uncertain => {}
                    Verdict::No => {
                        if !b
                            .solids
                            .first()
                            .is_some_and(|x| measure::contains(&inside, x.probe()).is_yes())
                        {
                            outside = true;
                        } else if need.value > 0 {
                            // Inside, but nearer the outline than its rule.
                            match measure::closer(&b, &edge, need.value) {
                                Verdict::Yes => near = Verdict::Yes,
                                Verdict::Uncertain if near == Verdict::No => {
                                    near = Verdict::Uncertain
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            if across == Verdict::No && !outside && near == Verdict::No {
                return None;
            }
            let wholly = across == Verdict::No && outside;
            let what = if across != Verdict::No {
                "crosses the outline of".to_owned()
            } else if outside {
                "lies outside the outline of".to_owned()
            } else {
                format!("is within {} nm of the outline of", need.value)
            };
            let uncertain = across == Verdict::Uncertain
                || (across == Verdict::No && !outside && near == Verdict::Uncertain);
            Some(finding(
                Code::SilkOffBoard,
                Severity::Warning,
                board,
                vec![owner.clone()],
                format!("{owner}'s silk on {layer} {what} {}", s.name),
                {
                    // An `edge_clearance_by.silk` entry names itself (ryueda
                    // 16.D); otherwise the silk rule's own kind.
                    let (rule, kind) = match edge_rule_kind(&need.source) {
                        (level, "edge_clearance") => (level, "silk_to_edge"),
                        x => x,
                    };
                    json!({"layer": layer, "outside": wholly,
                           "uncertain": uncertain,
                           "rule_nm": need.value, "rule": rule,
                           "rule_kind": kind})
                },
            ))
        })
        .collect()
}

/// Whether a finding is about a designator (ryueda 16.B): where it
/// stands, or its size. A part's site is judged without these.
pub(crate) fn about_a_designator(f: &Finding) -> bool {
    f.code == Code::SilkTextSmall || fix_about(f).is_some()
}

/// Which designator a finding is about, for its fixes (ryueda 16.B).
fn fix_about(f: &Finding) -> Option<&str> {
    // A small designator is fixed by its size, not its place.
    if !DESIGNATOR_CODES.contains(&f.code) || f.code == Code::SilkTextSmall {
        return None;
    }
    // Refs are sorted, so the designator is found by what it is, not by
    // where it sorts: an opening's or a via's ref names a pad (`R1/1`)
    // or a via (`via/v1`); a courtyard's owner is `under`.
    match f.code {
        Code::SilkOverPad | Code::SilkOverVia if f.details["designator"] != true => None,
        Code::SilkOverPad | Code::SilkOverVia => f
            .refs
            .iter()
            .find(|r| !r.split_once(':').map_or(r.as_str(), |x| x.1).contains('/'))
            .map(String::as_str),
        Code::DesignatorUnderPart => f
            .refs
            .iter()
            .find(|r| f.details["under"] != r.as_str())
            .map(String::as_str),
        Code::SilkOverlap if f.refs.len() == 1 => f.refs.first().map(String::as_str),
        Code::SilkOverlap => {
            let ds = &f.details["designators"];
            [1, 0]
                .into_iter()
                .find(|&i| ds[i] == true)
                .and_then(|i| f.refs.get(i))
                .map(String::as_str)
        }
        _ => f.refs.first().map(String::as_str),
    }
}

/// Each of `findings` about a designator gains `fixes`: up to three sites
/// from `refsite`, as commands in the part's frame (ryueda 16.B, #1488),
/// or `fixes_none: "no_room"`. Found when an answer shows the findings
/// (`board drc`, a write's delta, the guard's refusal), never in the
/// check itself: on a dense board most designators have no room, and
/// searching every one on every check made an import's checks seconds
/// slower for advice no answer showed.
pub fn with_fixes(c: &BoardCheck, board: &str, findings: &mut [Finding]) {
    attach_fixes(findings, &c.shapes, board, &c.rules);
}

fn attach_fixes(findings: &mut [Finding], s: &BoardShapes, board: &str, rules: &Rules) {
    let by: BTreeMap<&str, &super::shapes::DesignatorInfo> = s
        .designators
        .iter()
        .map(|d| (d.owner.as_str(), d))
        .collect();
    if !findings
        .iter()
        .any(|f| DESIGNATOR_CODES.contains(&f.code) && f.code != Code::SilkTextSmall)
    {
        return;
    }
    // Built once: every finding's sites are judged in it.
    let world = super::refsite::World::new(s, board, rules);
    // Which designator each finding is about: the second of an overlap's
    // designators moves, as #1095's message said.
    let owners: BTreeSet<String> = findings
        .iter()
        .filter_map(fix_about)
        .map(str::to_owned)
        .collect();
    let mm = |nm: i64| crate::textconv::mm(nm).trim_end_matches(" mm").to_owned();
    // Degrees, exact: `12.5` for 12,500 millidegrees.
    let deg = |m: i64| {
        if m % 1000 == 0 {
            (m / 1000).to_string()
        } else {
            format!("{}.{:03}", m / 1000, m % 1000)
                .trim_end_matches('0')
                .to_owned()
        }
    };
    // Each designator's sites once, however many findings name it.
    let fixes: BTreeMap<String, Value> = owners
        .into_par_iter()
        .filter_map(|o| {
            let d = by.get(o.as_str())?;
            let label = d.owner.split_once(':').map_or(d.owner.as_str(), |x| x.1);
            let v: Vec<Value> = super::refsite::sites_in(&world, s, rules, d, 3)
                .into_iter()
                .map(|x| {
                    json!({
                        "command": format!(
                            "ryueda board place {board} {label} --ref-at {},{} --ref-rotation {}",
                            mm(x.ref_at[0]),
                            mm(x.ref_at[1]),
                            deg(x.rotation_mdeg)
                        ),
                        "ref_at": x.ref_at,
                        "ref_rotation_mdeg": x.rotation_mdeg,
                        "board_at": x.board_at,
                    })
                })
                .collect();
            Some((o, json!(v)))
        })
        .collect();
    for f in findings.iter_mut() {
        let Some(v) = fix_about(f).and_then(|o| fixes.get(o)).cloned() else {
            continue;
        };
        if v.as_array().is_some_and(Vec::is_empty) {
            f.details["fixes_none"] = json!("no_room");
        }
        f.details["fixes"] = v;
    }
}

/// A board checked: its shapes, its copper connected and compared, its
/// findings sorted, and whether a placement's pads were left out.
pub struct BoardCheck {
    pub shapes: Arc<BoardShapes>,
    pub conn: Arc<Connectivity>,
    pub preset: Arc<Preset>,
    /// The board's rules, resolved (design 924).
    pub rules: Rules,
    pub findings: Vec<Finding>,
    pub incomplete: bool,
    /// The rules' findings before duplicates fold and waivers apply,
    /// sorted: what an edit keeps of them (ryueda 7.E).
    /// Held by pointer, so an edit keeps them without copying (21.C).
    pub(crate) raw: Vec<Arc<Finding>>,
    /// What the kept filter reads of each of `raw`, beside it (plan 1478
    /// addendum 6).
    pub(crate) index: Vec<Kept>,
    /// Its pour gaps, for the next edit's check (plan 1478 addendum 7).
    pub(crate) gaps: PourGaps,
    /// What its kept lint rules read beyond an edit's scope, for the next
    /// edit's check to compare (ryueda 16.H).
    pub(crate) read: Arc<super::lint::read::Read>,
    /// `findings` by pointer, in their order: an edit's check gives the
    /// last check's finding back, moved, where it holds the same one
    /// (ryueda 21.C).
    pub(crate) out: Vec<Arc<Finding>>,
    /// Board lint's findings (ryueda 16.H), sorted, unpriced: never
    /// counted, severed or waived as DRC's; `board::lint::lint` prices
    /// them.
    pub lint: Vec<Arc<Finding>>,
    /// The fills' necks lint finds, once it is asked: too slow for every
    /// write (`lint::planes::necks`).
    pub(crate) necks: std::sync::OnceLock<super::lint::planes::Necks>,
    /// Codes the board's severities turned off (ryueda 16.A).
    pub off: Vec<String>,
    /// The findings past [`CAP`] of a code, left out of `findings` and
    /// counted here by code (#1358).
    pub truncated: BTreeMap<String, Truncated>,
    /// The gaps left out of `findings` because only an import's rounding
    /// made them short (#2501), sorted: every answer that gives DRC's
    /// verdict says them ([`BoardCheck::import_rounding`]).
    pub rounded: Vec<Arc<Finding>>,
    /// Notes on the rules: an old code's name read as its new one
    /// (ryueda 16.B).
    pub notes: Vec<String>,
    /// [`BoardCheck::uncapped`], once asked for.
    pub(crate) uncapped: std::sync::OnceLock<Found>,
    /// Its lint summed, once asked for (`board::lint::Sums`), or the last
    /// check's and what the edit to this one changed.
    pub(crate) sums: super::lint::Kept,
}

/// A check's findings, those past the cap too, shared (ryueda 25.A).
pub type Found = Arc<[Arc<Finding>]>;

/// The most findings of one code a check lists (#1358): no input makes a
/// report, or a write's delta, unbounded.
pub const CAP: usize = 1_000;

/// A code's findings past [`CAP`]: how many, and how many of them are
/// errors (not waived), warnings (waived or not, as the listed ones are
/// counted) and waived, which the check's totals still count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Truncated {
    pub count: usize,
    pub errors: usize,
    pub warnings: usize,
    pub waived: usize,
}

/// `findings`, sorted, cut to [`CAP`] of each code; what was cut, by code.
/// A code's unwaived findings are kept before its waived ones, each in
/// sorted order, so no waived finding hides one still to fix: a board
/// with thousands of waived gaps still lists its new error. What is kept
/// stays in sorted order.
pub fn cap<F: std::borrow::Borrow<Finding>>(findings: &mut Vec<F>) -> BTreeMap<String, Truncated> {
    let codes: Vec<String> = findings
        .iter()
        .map(|f| {
            json!(f.borrow().code)
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let mut by_code: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, c) in codes.iter().enumerate() {
        by_code.entry(c.as_str()).or_default().push(i);
    }
    let mut keep = vec![true; findings.len()];
    let mut out: BTreeMap<String, Truncated> = BTreeMap::new();
    for (code, mut at) in by_code {
        if at.len() <= CAP {
            continue;
        }
        // Stable: unwaived first, each part in its sorted order.
        at.sort_by_key(|&i| findings[i].borrow().waived.is_some());
        for &i in &at[CAP..] {
            keep[i] = false;
            let f: &Finding = findings[i].borrow();
            let t = out.entry(code.to_owned()).or_default();
            t.count += 1;
            // As the listed ones are counted: an error unless waived,
            // a warning waived or not, and the waived of either.
            if f.is_error() {
                t.errors += 1;
            }
            if f.severity == Severity::Warning {
                t.warnings += 1;
            }
            if f.waived.is_some() {
                t.waived += 1;
            }
        }
    }
    let mut i = 0;
    findings.retain(|_| {
        i += 1;
        keep[i - 1]
    });
    out
}

/// The last check's findings, given up to the next (ryueda 21.C): its
/// `out` and `findings`, which that check moves from where it holds the
/// same finding.
pub(crate) type Given = (Vec<Arc<Finding>>, Vec<Finding>);

/// How an edit keeps a rule's last findings (ryueda 27.A). A code with no
/// row in [`KEPT`] is judged whole by every check, its last findings
/// dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    /// Those that name nothing dirty stand (ryueda 7.E), and the rule judges
    /// what is ([`Scope::reference`], [`Scope::key`]).
    Scoped,
    /// The verdict turns on any copper near a place, not only on what the
    /// finding names (ryueda 16.D). It stands while nothing it names is
    /// dirty and its `details.at` lies beyond every mark grown by its
    /// `details.reach_nm`; the rule judges again exactly those places
    /// ([`Scope::near`]).
    Regional,
    /// The verdict turns on `details.net`'s own tracks, vias and pads alone
    /// (ryueda 16.H): it stands for every net the edit left alone
    /// ([`Dirty::nets`], [`Scope::net`]).
    Netwise,
    /// Reference splits, by the tracks judged again (ryueda 25.A,
    /// [`super::controlled::split_dirty`]).
    Split,
    /// Controlled impedance, by the nets judged again (ryueda 21.C,
    /// [`super::controlled::dirty_nets`]).
    Impedance,
    /// A user's own rule, by what it selects and measures to (ryueda 16.I,
    /// [`super::lint::UserKept`]).
    User,
}

/// What a kept rule reads (ryueda 27.A), each of which an edit accounts
/// for: a rule that comes to read something else adds it to its row, and
/// what isn't here yet is added here and to [`Dirty::widen`], which doesn't
/// build until it says where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reads {
    /// The copper and drills of what the finding names.
    OwnCopper,
    /// The silk, openings, courtyard and text of what it names.
    OwnArt,
    /// The other tracks at its joints: who is whose neighbour there.
    Joints,
    /// The tracks its track goes on into, and the vias and other pads that
    /// hold their bends, as far along as `smd_to_corner` asks.
    Chain,
    /// Copper near it, the finding naming both or marking the place.
    Nearby,
    /// The fills of pours.
    Pours,
    /// The islands and nets the copper joins.
    Islands,
    /// Every track, via and pad of its net.
    NetCopper,
    /// Which room it is in or touches.
    Rooms,
    /// Whether it is in a pour of its net.
    InPour,
    /// The rules, thresholds, classes, stackup and part data.
    Rules,
    /// Which part the schematic says it serves.
    Served,
}

/// A rule whose findings an edit keeps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct KeptRule {
    pub(crate) code: Code,
    pub(crate) keep: Keep,
    pub(crate) reads: &'static [Reads],
}

const fn kept_rule(code: Code, keep: Keep, reads: &'static [Reads]) -> KeptRule {
    KeptRule { code, keep, reads }
}

/// Every rule whose findings an edit keeps, how, and what it reads (ryueda
/// 27.A): the one place that says so.
pub(crate) const KEPT: &[KeptRule] = {
    use Keep::*;
    use Reads::*;
    &[
        // One object against its own rule.
        kept_rule(Code::RouteLayer, Scoped, &[OwnCopper, Rooms, InPour, Rules]),
        kept_rule(
            Code::RouteCorner,
            Scoped,
            &[OwnCopper, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcViaStyle,
            Scoped,
            &[OwnCopper, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcTrackWidth,
            Scoped,
            &[OwnCopper, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcLayerPair,
            Scoped,
            &[OwnCopper, Rooms, InPour, Rules],
        ),
        kept_rule(Code::DrcDrill, Scoped, &[OwnCopper, Rules]),
        kept_rule(Code::DrcViaSpan, Scoped, &[OwnCopper, Rules]),
        kept_rule(Code::DrcAnnularRing, Scoped, &[OwnCopper, Rules]),
        kept_rule(
            Code::DrcEdgeClearance,
            Scoped,
            &[OwnCopper, Pours, Rooms, InPour, Rules],
        ),
        kept_rule(Code::SilkOffBoard, Scoped, &[OwnArt, Rooms, Rules]),
        kept_rule(Code::SilkTextSmall, Scoped, &[OwnArt, Rooms, Rules]),
        kept_rule(Code::DesignatorUnreadable, Scoped, &[OwnArt, Rooms, Rules]),
        kept_rule(Code::DrcCourtyardOpen, Scoped, &[OwnArt]),
        kept_rule(Code::PcbDesignatorFar, Scoped, &[OwnArt, Rooms, Rules]),
        // One object against what is near it, both named.
        kept_rule(
            Code::CopperAcuteAngle,
            Scoped,
            &[OwnCopper, Joints, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcClearance,
            Scoped,
            &[OwnCopper, Nearby, Pours, Islands, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcSameNetSpacing,
            Scoped,
            &[OwnCopper, Nearby, Islands, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcHoleClearance,
            Scoped,
            &[OwnCopper, Nearby, Pours, Islands, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcViaInPad,
            Scoped,
            &[OwnCopper, Nearby, Islands, Rooms, InPour, Rules],
        ),
        kept_rule(Code::DrcConnectOffCentre, Scoped, &[OwnCopper, Nearby]),
        kept_rule(
            Code::SmdToCorner,
            Scoped,
            &[OwnCopper, Chain, Nearby, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::SmdNeck,
            Scoped,
            &[OwnCopper, Nearby, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::SmdEntry,
            Scoped,
            &[OwnCopper, Nearby, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::PcbOffaxisEntry,
            Scoped,
            &[OwnCopper, Nearby, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::PcbViaNearPad,
            Scoped,
            &[OwnCopper, Nearby, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::DrcMaskClearance,
            Scoped,
            &[OwnCopper, OwnArt, Nearby, Pours, Islands, Rules],
        ),
        kept_rule(
            Code::DrcMaskSliver,
            Scoped,
            &[OwnArt, Nearby, Rooms, InPour, Rules],
        ),
        kept_rule(Code::DrcMaskOnPad, Scoped, &[OwnCopper, OwnArt, Rules]),
        kept_rule(Code::DrcPasteForbidden, Scoped, &[OwnCopper, OwnArt, Rules]),
        kept_rule(Code::DrcPasteOffPad, Scoped, &[OwnCopper, OwnArt, Rules]),
        kept_rule(Code::SilkOverPad, Scoped, &[OwnArt, Nearby, Rooms, Rules]),
        kept_rule(Code::SilkOverVia, Scoped, &[OwnArt, Nearby, Rooms, Rules]),
        kept_rule(Code::SilkOverlap, Scoped, &[OwnArt, Nearby, Rooms, Rules]),
        kept_rule(Code::DesignatorUnderPart, Scoped, &[OwnArt, Nearby]),
        kept_rule(Code::DrcCourtyardOverlap, Scoped, &[OwnArt, Nearby, Rules]),
        kept_rule(
            Code::DrcComponentSpacing,
            Scoped,
            &[OwnArt, Nearby, Rooms, Rules],
        ),
        kept_rule(
            Code::DrcKeepout,
            Scoped,
            &[OwnCopper, OwnArt, Nearby, Pours],
        ),
        kept_rule(Code::RoomOutside, Scoped, &[OwnArt, Rooms, Rules]),
        kept_rule(Code::RoomIntruder, Scoped, &[OwnArt, Rooms, Rules]),
        kept_rule(
            Code::DrcUnderPart,
            Scoped,
            &[OwnCopper, OwnArt, Nearby, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::PcbIdiomApart,
            Scoped,
            &[OwnCopper, Nearby, Rooms, Rules, Served],
        ),
        // A place.
        kept_rule(Code::CopperAntenna, Regional, &[OwnCopper, Nearby, Pours]),
        kept_rule(
            Code::CopperSliver,
            Regional,
            &[OwnCopper, Nearby, Pours, Rooms, InPour, Rules],
        ),
        kept_rule(
            Code::PcbDecapFar,
            Regional,
            &[OwnCopper, Nearby, Pours, Islands, Rooms, Rules, Served],
        ),
        // A net.
        // A run of necked tracks, along its net's joints (ryueda 16.K).
        kept_rule(Code::DrcNeck, Netwise, &[NetCopper, Rooms, InPour, Rules]),
        kept_rule(Code::PcbDetour, Netwise, &[NetCopper, Rules]),
        kept_rule(Code::PcbBends, Netwise, &[NetCopper, Rules]),
        kept_rule(Code::PcbJog, Netwise, &[NetCopper, Rules]),
        kept_rule(Code::PcbRightAngle, Netwise, &[NetCopper, Rules]),
        kept_rule(
            Code::DrcReferenceSplit,
            Split,
            &[OwnCopper, Nearby, Pours, Rooms, InPour, Rules],
        ),
        kept_rule(Code::ImpedanceNoData, Impedance, &[NetCopper, Pours, Rules]),
        kept_rule(
            Code::ImpedanceUnreachable,
            Impedance,
            &[NetCopper, Pours, Rules],
        ),
        kept_rule(
            Code::ImpedanceOutOfRange,
            Impedance,
            &[NetCopper, Pours, Rules],
        ),
        kept_rule(Code::DrcImpedance, Impedance, &[NetCopper, Pours, Rules]),
        kept_rule(
            Code::DrcReferenceVoid,
            Impedance,
            &[NetCopper, Pours, Rules],
        ),
        // What a user writes a rule of: any thing against any other.
        kept_rule(
            Code::LintRule,
            User,
            &[
                OwnCopper, OwnArt, Nearby, Pours, NetCopper, Rooms, InPour, Rules,
            ],
        ),
    ]
};

/// [`KEPT`]'s codes, for the property that reaches each of them.
#[doc(hidden)]
pub fn kept_codes() -> Vec<Code> {
    KEPT.iter().map(|k| k.code).collect()
}

/// What [`KEPT`]'s rules read, by name, for the property that changes each.
#[doc(hidden)]
pub fn kept_reads() -> BTreeSet<String> {
    KEPT.iter()
        .flat_map(|k| k.reads)
        .map(|r| format!("{r:?}"))
        .collect()
}

/// Every other code a board's rules give: judged whole by every check.
#[cfg(test)]
const WHOLE: &[Code] = &[
    Code::PinUnconnected,
    Code::NetOpen,
    Code::NetShort,
    Code::NetlistPointOffCopper,
    Code::NetClaimMismatch,
    Code::CopperContactUncertain,
    Code::PcbRotationMixed,
    Code::PcbPin1Inconsistent,
    Code::PcbOffGrid,
    Code::PcbOutOfLine,
    Code::PcbConnectorInward,
    Code::PcbCrowded,
    Code::PcbAccessBlocked,
    Code::PcbUnderPart,
    Code::PcbViasPerNet,
    Code::PcbSplitCrossing,
    Code::PcbUnreferenced,
    Code::PcbWidthForCurrent,
    Code::PcbPlaneFragmented,
    Code::PcbSwissCheese,
    Code::PcbCopperImbalance,
    Code::PcbStitchingSparse,
    Code::PcbDesignatorStyle,
    Code::PcbPolarityMarkMissing,
    Code::PcbBoardTextMissing,
    Code::BoardOutlineInvalid,
    Code::BoardFootprintUnsupported,
    Code::BoardEdgeCutOutside,
    Code::DrcKeepoutHeight,
    Code::KeepoutHeightUnknown,
    Code::BoardTextMissingGlyph,
    Code::BoardUnplaced,
    Code::BoardPlacementOrphan,
    Code::DrcHoleSpacing,
    Code::PlacementOrientation,
    Code::PlacementSide,
    Code::JumperStateMismatch,
    Code::SilkRefOverlap,
    Code::RuleScopeUnreliable,
    Code::RuleScopeEmpty,
    Code::PlacementConstraintUnmet,
    Code::PlacementNoRoom,
    Code::PourEmpty,
    Code::PourThermalStarved,
    Code::PourNeck,
    Code::RouteViaCount,
    Code::RouteViaMatch,
    Code::RouteTopology,
    Code::RouteStub,
    Code::RouteExposed,
    Code::RouteParallel,
    Code::ViaStub,
    Code::DrcDelay,
    Code::DrcPairPhase,
    Code::DrcCreepage,
    Code::DrcLayerClearance,
    Code::TestpointStyle,
    Code::TestpointMissing,
    Code::TestpointExtra,
    Code::SmdToPlane,
    Code::BoardLayerEmpty,
    Code::DrcPairGap,
    Code::DrcPairUncoupled,
    Code::DrcPairSkew,
    Code::DrcLength,
    Code::CopperDangling,
];

/// How an edit keeps findings of `code`; `None` when every check judges it
/// whole.
pub(crate) fn keep_of(code: Code) -> Option<Keep> {
    KEPT.iter().find(|r| r.code == code).map(|r| r.keep)
}

/// Whether a net rule's finding stands after an edit: see [`Keep::Netwise`].
fn kept_net(f: &Finding, d: &Dirty) -> bool {
    f.details["net"]
        .as_str()
        .is_some_and(|n| !d.nets.contains(n))
}

/// Whether a regional finding stands after an edit: see
/// [`Keep::Regional`]. A
/// finding with no place never does.
fn kept_regional(f: &Finding, dirty: &DirtyRefs, d: &Dirty) -> bool {
    let at = match f.details["at"].as_array().map(|a| a.as_slice()) {
        Some([x, y]) => match (x.as_i64(), y.as_i64()) {
            (Some(x), Some(y)) => ryu_board::geom::Point::new(x, y),
            _ => return false,
        },
        _ => return false,
    };
    let reach = f.details["reach_nm"].as_i64().unwrap_or(0);
    !dirty.any(&f.refs) && !d.near(at, reach)
}

/// Whether a split finding stands after an edit (ryueda 25.A): its track
/// wasn't judged again ([`super::controlled::split_dirty`]) and nothing
/// it names is dirty (a deleted track's is).
fn kept_split(f: &Finding, dirty: &DirtyRefs, judged: Option<&BTreeSet<String>>) -> bool {
    keep_of(f.code) == Some(Keep::Split)
        && !dirty.any(&f.refs)
        && judged.is_some_and(|j| !f.details["track"].as_str().is_some_and(|t| j.contains(t)))
}

/// The tracks touching a dirty via or pad, by ID: [`connect_off_centre`]
/// judges each again at every via and pad it touches, and the merge drops
/// their last findings (21.C's review).
fn off_centre_touched(c: &Connectivity, d: &Dirty) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for k in &d.keys {
        if matches!(k, Key::Via(..) | Key::Pad { .. }) {
            for i in 0..c.copper.pieces(k) {
                for node in c.copper.contacts(&Node::Piece(k.clone(), i)) {
                    if let Node::Piece(Key::Track(id), _) = node {
                        ids.insert(id);
                    }
                }
            }
        }
    }
    ids
}

/// Whether an off-centre finding outside the dirty refs stands: not when
/// the via or pad it names is dirty, whose tracks
/// [`connect_off_centre`] judges again (ryueda 21.C). Every other code
/// stands.
fn kept_off_centre(f: &Finding, dirty: &DirtyRefs) -> bool {
    f.code != Code::DrcConnectOffCentre
        || !f.details["to"].as_str().is_some_and(|t| dirty.reference(t))
}

/// Whether an edit's check keeps a last check's raw finding: a scoped
/// rule's naming nothing dirty, or controlled impedance's of a net not
/// judged again naming nothing dirty (a deleted track's net has no track
/// left to make it dirty) (ryueda 21.C).
fn kept_exact(f: &Finding, dirty: &DirtyRefs, impedance: Option<&BTreeSet<String>>) -> bool {
    match keep_of(f.code) {
        Some(Keep::Scoped) => !dirty.any(&f.refs) && kept_off_centre(f, dirty),
        Some(Keep::Impedance) => {
            !dirty.any(&f.refs)
                && impedance
                    .is_some_and(|n| !f.details["net"].as_str().is_some_and(|x| n.contains(x)))
        }
        _ => false,
    }
}

/// The last check's raw findings and their entries, and its pour gaps,
/// given up to the next.
pub(crate) type Raw = (Vec<Arc<Finding>>, Vec<Kept>, PourGaps);

/// Whether a layout key is a pour's piece.
fn is_pour(k: &Key) -> bool {
    matches!(k, Key::Pour { .. })
}

/// A gap a pour piece's entry holds: its two ends' keys, and the order
/// the copper gives such gaps in.
pub(crate) trait PourGap: Clone {
    /// Its ends: clearance's two pieces' keys, hole clearance's hole and
    /// piece.
    fn ends(&self) -> [&Key; 2];
    /// Whether it has a pour piece at an end it is held for.
    fn of_pour(&self) -> bool;
    /// The copper's order: closest first, then by ends.
    fn order(&self, other: &Self) -> std::cmp::Ordering;
}

impl PourGap for ryu_copper::connect::Gap<Key> {
    fn ends(&self) -> [&Key; 2] {
        [&self.a.0, &self.b.0]
    }
    fn of_pour(&self) -> bool {
        is_pour(&self.a.0) || is_pour(&self.b.0)
    }
    fn order(&self, y: &Self) -> std::cmp::Ordering {
        (self.distance.nm, &self.a, &self.b).cmp(&(y.distance.nm, &y.a, &y.b))
    }
}

impl PourGap for ryu_copper::connect::HoleGap<Key> {
    fn ends(&self) -> [&Key; 2] {
        [&self.hole, &self.piece.0]
    }
    fn of_pour(&self) -> bool {
        is_pour(&self.piece.0)
    }
    fn order(&self, y: &Self) -> std::cmp::Ordering {
        (self.distance.nm, &self.hole, &self.piece).cmp(&(y.distance.nm, &y.hole, &y.piece))
    }
}

/// One layer's and distance's pour gaps, indexed by each end's key, so an
/// edit drops the gaps of the keys it measured and finds those of the
/// pieces it didn't, without walking the rest (plan 1478 addendum 7).
#[derive(Clone, Debug)]
pub(crate) struct Held<G> {
    gaps: BTreeMap<u64, G>,
    by_key: BTreeMap<Key, BTreeSet<u64>>,
    next: u64,
}

impl<G: PourGap> Held<G> {
    fn of(gaps: impl IntoIterator<Item = G>) -> Held<G> {
        let mut h = Held {
            gaps: BTreeMap::new(),
            by_key: BTreeMap::new(),
            next: 0,
        };
        for g in gaps {
            h.insert(g);
        }
        h
    }

    fn insert(&mut self, g: G) {
        let id = self.next;
        self.next += 1;
        for k in g.ends() {
            self.by_key.entry(k.clone()).or_default().insert(id);
        }
        self.gaps.insert(id, g);
    }

    /// Drops every gap with an end at `k`.
    fn drop_key(&mut self, k: &Key) {
        let Some(ids) = self.by_key.remove(k) else {
            return;
        };
        for id in ids {
            let Some(g) = self.gaps.remove(&id) else {
                continue;
            };
            for o in g.ends() {
                if o != k
                    && let Some(set) = self.by_key.get_mut(o)
                {
                    set.remove(&id);
                    if set.is_empty() {
                        self.by_key.remove(o);
                    }
                }
            }
        }
    }

    /// The gaps with an end at `k`.
    fn of_key<'a>(&'a self, k: &Key) -> impl Iterator<Item = (u64, &'a G)> + 'a {
        self.by_key
            .get(k)
            .into_iter()
            .flatten()
            .filter_map(|id| self.gaps.get(id).map(|g| (*id, g)))
    }

    /// Every gap, in the copper's order.
    #[cfg(test)]
    fn sorted(&self) -> Vec<G> {
        let mut v: Vec<G> = self.gaps.values().cloned().collect();
        v.sort_by(|x, y| x.order(y));
        v
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.gaps.len()
    }
}

/// The gaps with an end in a pour's piece, as a check measured them, by
/// layer and asked distance (plan 1478 addendum 7): clearance's with a
/// pour piece at either end, hole clearance's whose piece is a pour's.
/// An entry is held only when it is every such gap, so the next edit can
/// take the gaps of the pieces it didn't change from it. Entries are
/// shared until an edit changes them.
#[derive(Clone, Debug, Default)]
pub(crate) struct PourGaps {
    clear: BTreeMap<(usize, Nm), Arc<Held<ryu_copper::connect::Gap<Key>>>>,
    holes: BTreeMap<(usize, Nm), Arc<Held<ryu_copper::connect::HoleGap<Key>>>>,
    /// How many gaps this check took from the last (its tests read it).
    pub(crate) reused: usize,
}

impl PourGaps {
    /// Where an entry held here differs from `whole`'s (a check built
    /// whole, holding every entry): the held state against a rebuild.
    #[cfg(test)]
    pub(crate) fn differs_from(&self, whole: &PourGaps) -> Option<String> {
        for (k, v) in &self.clear {
            if whole.clear.get(k).map(|w| w.sorted()) != Some(v.sorted()) {
                return Some(format!("clearance's gaps at {k:?}"));
            }
        }
        for (k, v) in &self.holes {
            if whole.holes.get(k).map(|w| w.sorted()) != Some(v.sorted()) {
                return Some(format!("hole clearance's gaps at {k:?}"));
            }
        }
        None
    }

    /// How many entries are held.
    #[cfg(test)]
    pub(crate) fn entries(&self) -> usize {
        self.clear.len() + self.holes.len()
    }

    /// How many gaps are held, in every entry.
    #[cfg(test)]
    pub(crate) fn gaps(&self) -> usize {
        self.clear.values().map(|h| h.len()).sum::<usize>()
            + self.holes.values().map(|h| h.len()).sum::<usize>()
    }

    /// Every entry's layer, distance and gap count.
    #[cfg(test)]
    pub(crate) fn summary(&self) -> String {
        let c = self
            .clear
            .iter()
            .map(|(k, h)| format!("clear {k:?} {}", h.len()));
        let h = self
            .holes
            .iter()
            .map(|(k, h)| format!("holes {k:?} {}", h.len()));
        c.chain(h).collect::<Vec<_>>().join(", ")
    }

    /// How many gaps hole clearance's entries for `below` hold.
    #[cfg(test)]
    pub(crate) fn of_holes(&self, below: Nm) -> usize {
        let of = self.holes.iter().filter(|(k, _)| k.1 == below);
        of.map(|(_, h)| h.len()).sum()
    }

    /// How many entries hold no gap.
    #[cfg(test)]
    pub(crate) fn empty(&self) -> usize {
        self.clear.values().filter(|h| h.len() == 0).count()
            + self.holes.values().filter(|h| h.len() == 0).count()
    }

    /// How many of this check's entries are `last`'s, shared untouched:
    /// what an edit didn't walk.
    #[cfg(test)]
    pub(crate) fn shared_with(&self, last: &PourGaps) -> usize {
        self.clear
            .iter()
            .filter(|(k, v)| last.clear.get(*k).is_some_and(|l| Arc::ptr_eq(l, v)))
            .count()
            + self
                .holes
                .iter()
                .filter(|(k, v)| last.holes.get(*k).is_some_and(|l| Arc::ptr_eq(l, v)))
                .count()
    }
}

/// The pour gaps a check reads and makes: the last check's, moved in, the
/// keys a dirty scope measures, and this check's, filled as the rules
/// run.
struct PourCache {
    last: std::sync::Mutex<PourGaps>,
    measured: Option<BTreeSet<Key>>,
    made: std::sync::Mutex<PourGaps>,
}

impl PourCache {
    /// The keys a dirty scope measures (plan 1478 addendum 7): every
    /// dirty key but a pour's piece the edit didn't change (dirty only
    /// because its pour's reference is, Task 18's widening), and every
    /// key the edit changed that isn't dirty (re-resolved by a
    /// neighbour), whose gaps to a dirty key are measured anew. `None`
    /// where the dirty set doesn't say what the edit changed.
    fn measured(d: &Dirty) -> Option<BTreeSet<Key>> {
        let moved = d.moved.as_ref()?;
        Some(
            d.keys
                .iter()
                .filter(|k| !is_pour(k) || moved.contains(*k))
                .chain(moved.iter().filter(|k| !d.keys.contains(*k)))
                .cloned()
                .collect(),
        )
    }

    /// A dirty scope's gaps from `fresh` (measured on `m`) and the last
    /// check's entry `old`, which becomes this check's: the gaps of the
    /// dirty pour pieces left unmeasured are taken from it, the measured
    /// keys' dropped from it and the fresh ones put in. Gives the gaps
    /// with an end in the dirty keys, in the copper's order, and how many
    /// were taken.
    fn edit<G: PourGap>(
        d: &Dirty,
        m: &BTreeSet<Key>,
        fresh: Vec<G>,
        old: &mut Arc<Held<G>>,
    ) -> (Vec<G>, usize) {
        let dirty = |g: &G| g.ends().iter().any(|k| d.keys.contains(*k));
        let unmeasured = |g: &G| g.ends().iter().all(|k| !m.contains(*k));
        let mut taken: BTreeMap<u64, G> = BTreeMap::new();
        for p in d.keys.iter().filter(|k| !m.contains(*k)) {
            for (id, g) in old.of_key(p) {
                if unmeasured(g) {
                    taken.entry(id).or_insert_with(|| g.clone());
                }
            }
        }
        let touched = m.iter().any(|k| old.by_key.contains_key(k));
        let mine: Vec<&G> = fresh.iter().filter(|g| g.of_pour()).collect();
        if touched || !mine.is_empty() {
            let h = Arc::make_mut(old);
            for k in m {
                h.drop_key(k);
            }
            for g in mine {
                h.insert(g.clone());
            }
        }
        let n = taken.len();
        let mut gaps: Vec<G> = fresh.into_iter().filter(|g| dirty(g)).collect();
        gaps.extend(taken.into_values());
        gaps.sort_by(|x, y| x.order(y));
        (gaps, n)
    }

    /// Clearance's gaps on a layer below a distance, as the copper gives
    /// them for the scope: the last check's pour gaps taken where neither
    /// end was measured.
    fn clear(
        &self,
        c: &Connectivity,
        layer: usize,
        below: Nm,
        scope: Scope,
    ) -> Vec<ryu_copper::connect::Gap<Key>> {
        let key = (layer, below);
        match scope {
            Scope::All => {
                let g = c.copper.clearance(layer, below);
                let held = Held::of(g.iter().filter(|x| x.of_pour()).cloned());
                self.made
                    .lock()
                    .expect("pour gaps")
                    .clear
                    .insert(key, Arc::new(held));
                g
            }
            Scope::Dirty(d) => {
                let old = self.last.lock().expect("pour gaps").clear.remove(&key);
                let (Some(m), Some(mut old)) = (self.measured.as_ref(), old) else {
                    return c.copper.clearance_of(layer, below, &d.keys);
                };
                let fresh = c.copper.clearance_of(layer, below, m);
                let (gaps, n) = PourCache::edit(d, m, fresh, &mut old);
                // Not held across the copper's own queries: a rayon worker
                // waiting in one may run another rule that takes it.
                {
                    let mut made = self.made.lock().expect("pour gaps");
                    made.reused += n;
                    made.clear.insert(key, old);
                }
                // The lib's tests hold every edit to the copper's own
                // answer for the scope.
                #[cfg(test)]
                assert_eq!(
                    gaps,
                    c.copper.clearance_of(layer, below, &d.keys),
                    "clear at {key:?}"
                );
                gaps
            }
        }
    }

    /// Hole clearance's gaps on a layer below a distance, as [`Self::clear`]
    /// gives clearance's, of the holes `asked` holds. A distance is asked of
    /// the same kinds of hole every time, and an edit that changes a hole's
    /// kind measures the hole, so an entry never holds a hole's gaps from
    /// before.
    fn holes(
        &self,
        c: &Connectivity,
        layer: usize,
        below: Nm,
        scope: Scope,
        asked: &dyn Fn(&Key) -> bool,
    ) -> Vec<ryu_copper::connect::HoleGap<Key>> {
        let key = (layer, below);
        match scope {
            Scope::All => {
                let g = c.copper.hole_clearance_among(layer, below, asked);
                let held = Held::of(g.iter().filter(|x| x.of_pour()).cloned());
                self.made
                    .lock()
                    .expect("pour gaps")
                    .holes
                    .insert(key, Arc::new(held));
                g
            }
            Scope::Dirty(d) => {
                let old = self.last.lock().expect("pour gaps").holes.remove(&key);
                let (Some(m), Some(mut old)) = (self.measured.as_ref(), old) else {
                    return c
                        .copper
                        .hole_clearance_of_among(layer, below, &d.keys, asked);
                };
                let fresh = c.copper.hole_clearance_of_among(layer, below, m, asked);
                let (gaps, n) = PourCache::edit(d, m, fresh, &mut old);
                // Not held across the copper's own queries: a rayon worker
                // waiting in one may run another rule that takes it.
                {
                    let mut made = self.made.lock().expect("pour gaps");
                    made.reused += n;
                    made.holes.insert(key, old);
                }
                // The lib's tests hold every edit to the copper's own
                // answer for the scope.
                #[cfg(test)]
                assert_eq!(
                    gaps,
                    c.copper
                        .hole_clearance_of_among(layer, below, &d.keys, asked),
                    "holes at {key:?}"
                );
                gaps
            }
        }
    }
}

/// What the kept filter reads of a raw finding, held beside it (plan
/// 1478 addendum 6): whether its code is a scoped rule's, and the hashes
/// of every reference it can be dirty by (its references, their `#`
/// owners, and an off-centre finding's `to` and its owner). A scoped
/// finding none of whose hashes is a dirty reference's is kept without
/// reading the finding; any other is judged by [`kept_exact`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kept {
    keep: Option<Keep>,
    /// How many of `h` hold; [`Kept::OVER`] when the finding has more.
    n: u8,
    h: [u64; 3],
}

impl Kept {
    const OVER: u8 = u8::MAX;

    fn of(f: &Finding) -> Kept {
        // A pour's acute corners are judged whole, as its necks are; only
        // track joins are scoped (ryueda 16.D).
        let whole = f.code == Code::CopperAcuteAngle && f.details["with"] == "pour";
        let mut k = Kept {
            keep: keep_of(f.code).filter(|_| !whole),
            n: 0,
            h: [0; 3],
        };
        if k.keep != Some(Keep::Scoped) {
            return k;
        }
        let to = if f.code == Code::DrcConnectOffCentre {
            f.details["to"].as_str()
        } else {
            None
        };
        for r in f.refs.iter().map(String::as_str).chain(to) {
            k.push(ref_hash(r));
            if let Some((a, _)) = r.split_once('#') {
                k.push(ref_hash(a));
            }
        }
        k
    }

    fn push(&mut self, h: u64) {
        match self.n {
            Kept::OVER => {}
            n if (n as usize) < self.h.len() => {
                self.h[n as usize] = h;
                self.n += 1;
            }
            _ => self.n = Kept::OVER,
        }
    }

    /// [`kept_exact`], reading the finding only when it must.
    fn keeps(
        &self,
        f: &Finding,
        dirty: &DirtyRefs,
        impedance: Option<&BTreeSet<String>>,
        d: &Dirty,
    ) -> bool {
        match self.keep {
            Some(Keep::Regional) => kept_regional(f, dirty, d),
            Some(Keep::Netwise) => kept_net(f, d),
            Some(Keep::Scoped) => {
                (self.n != Kept::OVER
                    && self.h[..self.n as usize].iter().all(|h| !dirty.hashed(*h)))
                    || kept_exact(f, dirty, impedance)
            }
            Some(Keep::Impedance) => kept_exact(f, dirty, impedance),
            // [`kept_split`]'s and the user rules' own to say.
            Some(Keep::Split | Keep::User) | None => false,
        }
    }
}

/// A raw finding with its entry, merged as the finding.
struct RawOne((Arc<Finding>, Kept));

impl std::borrow::Borrow<Finding> for RawOne {
    fn borrow(&self) -> &Finding {
        &self.0.0
    }
}

/// [`Scope::reference`] over a dirty set, for testing every finding a
/// check kept (ryueda 21.C, plan 1478 addendum 5): the dirty references'
/// hashes, sorted, turn away a reference that names nothing dirty with no
/// string compared. A hash among them is confirmed by the references
/// themselves, so the answer is the scope's, whatever the hash.
pub(crate) struct DirtyRefs<'a> {
    refs: &'a std::collections::BTreeSet<String>,
    hashes: Vec<u64>,
}

impl<'a> DirtyRefs<'a> {
    pub(crate) fn new(d: &'a Dirty) -> DirtyRefs<'a> {
        let mut hashes: Vec<u64> = d.refs.iter().map(|r| ref_hash(r)).collect();
        hashes.sort_unstable();
        DirtyRefs {
            refs: &d.refs,
            hashes,
        }
    }

    fn hashed(&self, h: u64) -> bool {
        self.hashes.binary_search(&h).is_ok()
    }

    fn holds(&self, r: &str) -> bool {
        self.hashed(ref_hash(r)) && self.refs.contains(r)
    }

    pub(crate) fn reference(&self, r: &str) -> bool {
        self.holds(r) || r.split_once('#').is_some_and(|(a, _)| self.holds(a))
    }

    pub(crate) fn any(&self, refs: &[String]) -> bool {
        refs.iter().any(|r| self.reference(r))
    }
}

/// A reference's hash for [`DirtyRefs`]: eight bytes a step. Only a
/// filter, so it needn't be strong, only the same for the same text.
fn ref_hash(s: &str) -> u64 {
    const K: u64 = 0x51_7c_c1_b7_27_22_0a_95;
    let b = s.as_bytes();
    let mut h = b.len() as u64;
    let (words, rest) = b.as_chunks::<8>();
    for w in words {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(*w)).wrapping_mul(K);
    }
    let mut tail = [0u8; 8];
    tail[..rest.len()].copy_from_slice(rest);
    (h.rotate_left(5) ^ u64::from_le_bytes(tail)).wrapping_mul(K)
}

impl BoardCheck {
    /// Its findings, listed and past the cap (#1358): `out`, then each
    /// finding of a truncated code that `out` leaves out, from `raw`, made
    /// as `out`'s are (folded, severities, waivers). What a write's delta
    /// is judged against, so a finding the cap cut before and lists now
    /// isn't one the write added (v0.13.0-pre.3: deleting limesdr-usb's
    /// pours listed 420 such errors, and the guard refused it). Without
    /// a truncated code it is `out`.
    /// Made once a check and shared (ryueda 25.A): a write reads it before
    /// and after, for its guard and its answer. A finding no severity or
    /// waiver changes is `raw`'s own, so two checks' lists hold the same
    /// pointer for each finding the edit kept.
    pub(crate) fn uncapped(&self) -> Found {
        self.uncapped
            .get_or_init(|| self.uncapped_now().into())
            .clone()
    }

    fn uncapped_now(&self) -> Vec<Arc<Finding>> {
        let mut all = self.out.clone();
        if self.truncated.is_empty() {
            return all;
        }
        // The truncated codes as codes, so each raw finding costs a
        // compare, not its code's name.
        let cut: Vec<Code> = self
            .truncated
            .keys()
            .filter_map(|c| serde_json::from_value(json!(c)).ok())
            .collect();
        let listed: std::collections::HashSet<&str> = self
            .out
            .iter()
            .filter(|f| cut.contains(&f.code))
            .map(|f| f.id.as_str())
            .collect();
        let extra: Vec<Arc<Finding>> = self
            .raw
            .iter()
            .filter(|f| cut.contains(&f.code) && !listed.contains(f.id.as_str()))
            .filter(|f| !crate::import::rounded::is_held(&self.rules.rounded, f))
            .cloned()
            .collect();
        // As the listed ones were made: duplicates folded, then the
        // board's severities and waivers (review of #2059: a waived
        // finding past the cap is waived here too, so no caller counts
        // it an error).
        let file = &self.rules.file;
        let extra = unique_arcs(&extra);
        if file.severity.is_empty() && !extra.iter().any(|f| file.waivers.contains_key(&f.id)) {
            all.extend(extra);
            return all;
        }
        let mut extra: Vec<Finding> = extra.iter().map(|f| (**f).clone()).collect();
        super::rules::apply_severity(&mut extra, &file.severity);
        let _unused =
            super::rules::apply_waivers(&mut extra, &file.waivers, self.conn.built.board.as_str());
        all.extend(extra.into_iter().map(Arc::new));
        all
    }

    /// What changed from the findings `before` (an [`uncapped`] list) to
    /// this check's: the listed ones added, and the IDs removed, in order.
    /// Both sides go past the cap (#1358): a finding the cap cut before
    /// and lists now wasn't added, and one it cuts now wasn't removed.
    /// Each list names an ID once, so a finding both hold by pointer
    /// settles its ID on both sides, and only the others' IDs are compared
    /// (ryueda 25.A).
    ///
    /// [`uncapped`]: BoardCheck::uncapped
    pub(crate) fn changed_from(&self, before: &[Arc<Finding>]) -> (Vec<Finding>, Vec<String>) {
        use std::collections::HashSet;
        let all = self.uncapped();
        let had: HashSet<*const Finding> = before.iter().map(Arc::as_ptr).collect();
        let has: HashSet<*const Finding> = all.iter().map(Arc::as_ptr).collect();
        let was: HashSet<&str> = before
            .iter()
            .filter(|f| !has.contains(&Arc::as_ptr(f)))
            .map(|f| f.id.as_str())
            .collect();
        let is: HashSet<&str> = all
            .iter()
            .filter(|f| !had.contains(&Arc::as_ptr(f)))
            .map(|f| f.id.as_str())
            .collect();
        debug_assert_eq!(self.out.len(), self.findings.len());
        let added: Vec<Finding> = self
            .out
            .iter()
            .zip(&self.findings)
            .filter(|(o, f)| !had.contains(&Arc::as_ptr(o)) && !was.contains(f.id.as_str()))
            .map(|(_, f)| f.clone())
            .collect();
        let mut removed: Vec<String> = was.difference(&is).map(|i| (*i).to_owned()).collect();
        removed.sort_unstable();
        // What the whole lists' IDs say, which the pointers only shorten.
        debug_assert!({
            let ids = |l: &[Arc<Finding>]| -> BTreeSet<String> {
                l.iter().map(|f| f.id.clone()).collect()
            };
            let (b, a) = (ids(before), ids(&all));
            let added: Vec<&str> = added.iter().map(|f: &Finding| f.id.as_str()).collect();
            let want: Vec<&str> = (self.findings.iter())
                .map(|f| f.id.as_str())
                .filter(|i| !b.contains(*i))
                .collect();
            added == want && b.difference(&a).eq(removed.iter())
        });
        (added, removed)
    }

    /// Its errors, those past the cap too (#1358).
    pub fn errors(&self) -> usize {
        self.findings.iter().filter(|f| f.is_error()).count()
            + self.truncated.values().map(|t| t.errors).sum::<usize>()
    }

    /// Its findings counted by code, those past the cap too (#2769).
    pub fn by_code(&self) -> BTreeMap<String, usize> {
        let mut out = self.cut();
        for f in &self.findings {
            let code = json!(f.code).as_str().unwrap_or_default().to_owned();
            *out.entry(code).or_default() += 1;
        }
        out
    }

    /// How many findings of each code are past the cap, and so not listed:
    /// an answer's `truncated`.
    pub fn cut(&self) -> BTreeMap<String, usize> {
        self.truncated
            .iter()
            .map(|(code, t)| (code.clone(), t.count))
            .collect()
    }

    /// Its warnings, those past the cap too (#1358).
    pub fn warnings(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Warning)
            .count()
            + self.truncated.values().map(|t| t.warnings).sum::<usize>()
    }

    /// Its waived findings, those past the cap too (#1358).
    pub fn waived(&self) -> usize {
        self.findings.iter().filter(|f| f.waived.is_some()).count()
            + self.truncated.values().map(|t| t.waived).sum::<usize>()
    }

    /// What DRC leaves out for an import's rounding (#2501), said: how
    /// many gaps (of `codes`, when given), a sentence, and up to `most` of
    /// them with their gap and rule; `truncated` counts those not listed.
    /// `None` without any, so every other board answers as before. `most`
    /// 0 gives the total and the sentence alone.
    pub fn import_rounding(&self, codes: &[Code], most: usize) -> Option<Value> {
        let of: Vec<&Arc<Finding>> = self
            .rounded
            .iter()
            .filter(|f| codes.is_empty() || codes.contains(&f.code))
            .collect();
        let n = of.len();
        if n == 0 {
            return None;
        }
        let (gaps, each) = if n == 1 {
            ("gap is", "it meets its rule")
        } else {
            ("gaps are", "each meets its rule")
        };
        let mut v = json!({
            "count": n,
            "message": format!(
                "{n} {gaps} under the rule here only because the import rounded to whole \
                 nanometres: {each} in the source file's own units, so DRC counts no error \
                 for it. Change either item, its footprint or the rule and it is judged as \
                 any other gap."
            ),
        });
        if most > 0 {
            v["gaps"] = of
                .iter()
                .take(most)
                .map(|f| {
                    json!({
                        "id": f.id,
                        "code": f.code,
                        "refs": f.refs,
                        "distance_nm": f.details["distance_nm"],
                        "rule_nm": f.details["rule_nm"],
                    })
                })
                .collect();
            if n > most {
                v["truncated"] = json!(n - most);
            }
        }
        Some(v)
    }
}

/// Whether `d`, under `rule` nm, reads as the rule or more once rounded to
/// whole nanometres (#2791).
fn reads_as_kept(d: &measure::Distance, rule: Nm) -> bool {
    d.bound == 0 && d.nm >= rule && d.pm < rule * 1000
}

/// A gap under `rule` in nanometres, for a message: whole ones, with
/// decimals where whole ones would read as the rule (#2791: "149999.915
/// nm apart, under the 150000 nm clearance"), and with how far off it may
/// be where that is what puts it under.
fn figure(d: &measure::Distance, rule: Nm) -> String {
    if reads_as_kept(d, rule) {
        format!("{}.{:03}", d.pm / 1000, d.pm % 1000)
    } else if d.bound > 0 && d.nm >= rule {
        format!("{} (give or take {})", d.nm, d.bound)
    } else {
        d.nm.to_string()
    }
}

/// [`figure`] in millimetres, with its unit: "0.098994949 mm".
pub(crate) fn figure_mm(d: &measure::Distance, rule: Nm) -> String {
    let whole = crate::textconv::mm(d.nm);
    if reads_as_kept(d, rule) {
        let under = format!("{}.{:09}", d.pm / 1_000_000_000, d.pm % 1_000_000_000);
        format!("{} mm", under.trim_end_matches('0'))
    } else if d.bound > 0 && d.nm >= rule {
        format!("{whole} (give or take {} nm)", d.bound)
    } else {
        whole
    }
}

/// A finding's `distance_pm`, in picometres, where its `distance_nm` reads
/// as its rule or more (#2791); nowhere else.
pub(crate) fn finer(details: &mut Value, d: &measure::Distance, rule: Nm) {
    if reads_as_kept(d, rule) {
        details["distance_pm"] = json!(d.pm);
    }
}

/// Copper closer to a hole's wall than the preset's rule for that kind of
/// hole (a via's, a plated pad's, an unplated hole's), on a layer where
/// the hole doesn't join it: once per hole and item, the closest layer
/// named and every layer listed. A hole's own pad or via is never a
/// finding; nor, for a plated hole, is copper of the hole's own single
/// net (two islands of one net: its `net_open`).
pub fn hole_clearance(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    hole_clearance_by(c, s, rules, scope, None)
}

/// [`hole_clearance`], its pour gaps read and made through `pours` (plan
/// 1478 addendum 7).
/// The clearance a hole asks of copper (ryueda 23.D, #1705): its kind's
/// preset floor, outer or inner, raised by the widest hole rule of the
/// hole and the copper near it (`of`, the last of equal ones) when that
/// is wider, as [`hole_clearance_by`] judges each on its island's nets.
pub(crate) fn hole_need(
    rules: &Rules,
    kind: HoleKind,
    inner: bool,
    of: &[crate::query::Subject],
) -> super::rules::Resolved {
    let mut need = super::rules::Resolved {
        value: rules.preset.hole_clearance(kind, inner),
        source: format!("preset:{}", rules.preset.name),
    };
    if rules.has_hole_rules()
        && let Some(r) = of
            .iter()
            .filter_map(|s| rules.hole_clearance_for(s))
            .max_by_key(|r| r.value)
        && r.value > need.value
    {
        need = r;
    }
    need
}

/// A resolved clearance as the reads give it (ryueda 23.D): `{value_nm,
/// source, id?}`, `source` one of preset, rule, class, board, ryueda.
pub(crate) fn clearance_json(r: &super::rules::Resolved) -> Value {
    let (source, id) = match r.source.split_once(':') {
        Some((s, id)) => (s, Some(id)),
        None => (r.source.as_str(), None),
    };
    let mut v = json!({"value_nm": r.value, "source": source});
    if let Some(id) = id {
        v["id"] = json!(id);
    }
    v
}

fn hole_clearance_by(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &Rules,
    scope: Scope,
    pours: Option<&PourCache>,
) -> Vec<Finding> {
    hole_clearance_from(c, s, rules, scope, |layer, r, asked| match (pours, scope) {
        (Some(p), _) => p.holes(c, layer, r, scope, asked),
        (None, Scope::All) => c.copper.hole_clearance_among(layer, r, asked),
        (None, Scope::Dirty(d)) => c.copper.hole_clearance_of_among(layer, r, &d.keys, asked),
    })
}

/// [`hole_clearance`] over what `gaps` gives for a layer and a distance, of
/// the holes asked for (gaps of others are passed over).
fn hole_clearance_from(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &Rules,
    scope: Scope,
    mut gaps: impl FnMut(usize, Nm, &dyn Fn(&Key) -> bool) -> Vec<ryu_copper::connect::HoleGap<Key>>,
) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let preset: &Preset = &rules.preset;
    // Pads with a plated hole, looked up once a gap, not by a scan of
    // every hole (ryueda 21.C).
    let plated: std::collections::HashSet<(&str, &str)> = s
        .holes
        .iter()
        .filter(|h| h.plated)
        .filter_map(|h| match &h.of {
            super::shapes::HoleOf::Pad { occ, pad } => Some((occ.as_str(), pad.as_str())),
            _ => None,
        })
        .collect();
    let plated_pad = |occ: &str, pad: &str| plated.contains(&(occ, pad));
    let n = c.built.layout.layers.len();
    // The rule of a hole on a layer: its kind's, inner or outer.
    let kind_of = |k: &Key| match k {
        Key::ViaDrill(_) => HoleKind::Via,
        Key::PadDrill { occ, pad } if plated_pad(occ, pad) => HoleKind::Pth,
        _ => HoleKind::Npth,
    };
    let rule_of = |k: &Key, layer: usize| {
        let inner = layer != 0 && layer + 1 != n;
        preset.hole_clearance(kind_of(k), inner)
    };
    let own = |hole: &Key, item: &Key| match (hole, item) {
        (Key::ViaDrill(a), Key::Via(b, _)) => a == b,
        (Key::PadDrill { occ: a, pad: b }, Key::Pad { occ: x, pad: y, .. }) => a == x && b == y,
        _ => false,
    };
    let nets = IslandNets::new(c);
    type Best = (
        ryu_copper::connect::HoleGap<Key>,
        super::rules::Resolved,
        Verdict,
    );
    let mut best: BTreeMap<(String, String), Best> = BTreeMap::new();
    let mut layers: BTreeMap<(String, String), BTreeSet<usize>> = BTreeMap::new();
    for layer in 0..n {
        let inner = layer != 0 && layer + 1 != n;
        let mut floors: Vec<Nm> = [HoleKind::Via, HoleKind::Pth, HoleKind::Npth]
            .into_iter()
            .map(|k| preset.hole_clearance(k, inner))
            .collect();
        floors.sort_unstable();
        floors.dedup();
        // With hole rules of the board's, the engine is asked the widest
        // and each gap judged at its own need; without, each kind's rule at
        // its own distance, as 7.A, and of that kind's holes alone.
        let ruled = rules.has_hole_rules();
        let widest = if ruled {
            vec![
                floors
                    .iter()
                    .copied()
                    .max()
                    .unwrap_or(0)
                    .max(rules.widest_hole_clearance()),
            ]
        } else {
            floors.clone()
        };
        for &r in &widest {
            let asked = |k: &Key| ruled || rule_of(k, layer) == r;
            for g in gaps(layer, r, &asked) {
                scope.judging();
                if own(&g.hole, &g.piece.0) {
                    continue;
                }
                let floor = rule_of(&g.hole, layer);
                if !ruled && floor != r {
                    continue;
                }
                let mut need = hole_need(rules, kind_of(&g.hole), inner, &[]);
                debug_assert_eq!(need.value, floor);
                if ruled {
                    // The copper and the hole, each on its island's nets
                    // (a hole in none on its own).
                    for (k, x) in [(&g.piece.0, Some(&g.island)), (&g.hole, g.joined.as_ref())] {
                        let own = subject_of(c, rules, k, layer);
                        let set = x.and_then(|x| nets.get(x));
                        let names: Vec<&str> = set
                            .iter()
                            .flat_map(|n| n.iter())
                            .map(String::as_str)
                            .collect();
                        let on: Vec<crate::query::Subject> = if names.is_empty() {
                            vec![crate::query::Subject {
                                net: None,
                                class: None,
                                diff_pair: None,
                                ..own
                            }]
                        } else {
                            names
                                .iter()
                                .map(|n| {
                                    let by = rules.subject_net(Some(n));
                                    crate::query::Subject {
                                        net: by.net,
                                        class: by.class,
                                        diff_pair: by.diff_pair,
                                        ..own
                                    }
                                })
                                .collect()
                        };
                        let n = hole_need(rules, kind_of(&g.hole), inner, &on);
                        if n.value > need.value {
                            need = n;
                        }
                    }
                }
                let verdict = if g.least >= need.value {
                    // No less than the rule, whatever the bound (a drilled track).
                    Verdict::No
                } else if need.value == r {
                    g.verdict
                } else {
                    under(&g.distance, need.value)
                };
                if verdict == Verdict::No {
                    continue;
                }
                if let Some(j) = &g.joined
                    && let (Some(x), Some(y)) = (nets.get(j), nets.get(&g.island))
                    && x.len() == 1
                    && x == y
                {
                    continue;
                }
                let key = (
                    format!("{}#hole", c.built.reference(&g.hole)),
                    c.built.reference(&g.piece.0),
                );
                layers.entry(key.clone()).or_default().insert(layer);
                if best
                    .get(&key)
                    .is_none_or(|(x, _, _)| g.distance.nm < x.distance.nm)
                {
                    best.insert(key, (g, need, verdict));
                }
            }
        }
    }
    best.into_iter()
        .map(|((hole, item), (g, need, verdict))| {
            let rule = need.value;
            let on: Vec<&str> = layers[&(hole.clone(), item.clone())]
                .iter()
                .map(|l| c.built.layer_name(*l))
                .collect();
            let owner = hole.trim_end_matches("#hole");
            let plated = s
                .holes
                .iter()
                .find(|h| h.owner == owner)
                .is_some_and(|h| h.plated);
            finding(
                Code::DrcHoleClearance,
                Severity::Error,
                board,
                vec![hole.clone(), item.clone()],
                format!(
                    "{item} is {} nm from {owner}'s hole wall on {}, under the {rule} nm hole clearance",
                    figure(&g.distance, rule),
                    c.built.layer_name(g.layer)
                ),
                {
                    let mut d = json!({
                        "layer": c.built.layer_name(g.layer),
                        "layers": on,
                        "distance_nm": g.distance.nm,
                        "exact": g.distance.exact,
                        "bound_nm": g.distance.bound,
                        "uncertain": verdict == Verdict::Uncertain,
                        "plated": plated,
                        "rule_nm": rule,
                    });
                    finer(&mut d, &g.distance, rule);
                    if rules.has_hole_rules() {
                        d["rule"] = json!(need.source);
                    }
                    d
                },
            )
        })
        .collect()
}

/// A track's centre-line vertices: its stroke's start and each edge's end.
fn vertices(s: &Shape) -> Vec<ryu_board::geom::Point> {
    let mut out = Vec::new();
    for p in &s.parts {
        if let Piece::Stroke(st) = &p.piece {
            if let Some(first) = st.path.first() {
                out.push(first.start());
            }
            out.extend(st.path.iter().map(|e| e.end()));
        }
    }
    out
}

/// How close a vertex must be to count as at the centre: a micrometre,
/// which forgives mil and 0.1 µin rounding from imports.
const CENTRE_NM: i64 = 1_000;

/// `drc_connect_off_centre` (a warning, ryueda 22.B, question 1962): each
/// track whose copper touches a via or pad of its net on a layer, by the
/// connectivity's own contacts, with no vertex within `CENTRE_NM` of that
/// via's or pad's centre. One finding per track and via or pad. ryueda,
/// like Altium, counts the touch connected; Allegro connects only at the
/// origin, so this is what a hand-off to it would leave dangling. An
/// uncertain contact isn't a contact here (`copper_contact_uncertain`
/// says it), so doubt never warns.
pub fn connect_off_centre(
    c: &Connectivity,
    s: &BoardShapes,
    board: &str,
    scope: Scope,
) -> Vec<Finding> {
    let n = s.n();
    let find = Find::new(&c.built, s, scope);
    // The tracks judged (ryueda 21.C): in a dirty scope, the dirty ones
    // and those touching a dirty via or pad, each at every via and pad it
    // touches. A track's findings share an ID, so all of them are made
    // again together, and the merge drops the last check's of each track
    // judged (`kept_off_centre`, `off_centre_touched`): one kept beside
    // one made again would fold in another order than a rebuild's (21.C's
    // review).
    let judged: Vec<&super::shapes::TrackInfo> = match scope {
        Scope::All => find.tracks(),
        Scope::Dirty(d) => {
            let mut ids: BTreeSet<String> = off_centre_touched(c, d);
            for k in &d.keys {
                if let Key::Track(id) = k {
                    ids.insert(id.clone());
                }
            }
            ids.iter().filter_map(|id| find.track(id)).collect()
        }
    };
    let mut out = Vec::new();
    for t in judged {
        let track = format!("{board}:track/{}", t.id);
        scope.judging();
        let key = Key::Track(t.id.to_string());
        let ends = vertices(&t.shape);
        // (target's reference, layer, centre), each once.
        let mut met: BTreeSet<(String, usize, (i64, i64))> = BTreeSet::new();
        for i in 0..c.copper.pieces(&key) {
            for node in c.copper.contacts(&Node::Piece(key.clone(), i)) {
                let Node::Piece(k, _) = node else {
                    continue;
                };
                let (to, layer, at) = match &k {
                    Key::Via(v, l) => {
                        let Some(v) = find.via(v) else {
                            continue;
                        };
                        if v.net != t.net {
                            continue;
                        }
                        (format!("{board}:via/{}", v.id), usize::from(*l), v.at)
                    }
                    Key::Pad { occ, pad, layer } => {
                        let Some(p) = find.pad(occ, pad) else {
                            continue;
                        };
                        if p.net.as_deref() != Some(t.net.as_str()) {
                            continue;
                        }
                        (p.reference.clone(), usize::from(*layer), p.at)
                    }
                    _ => continue,
                };
                met.insert((to, layer, (at.x, at.y)));
            }
        }
        for (to, layer, (x, y)) in met {
            // Squared, exactly: no float decides it.
            let Some(off2) = ends
                .iter()
                .map(|e| {
                    let (dx, dy) = (i128::from(e.x - x), i128::from(e.y - y));
                    dx * dx + dy * dy
                })
                .min()
            else {
                continue;
            };
            if off2 <= i128::from(CENTRE_NM) * i128::from(CENTRE_NM) {
                continue;
            }
            let off_nm = (off2 as u128).isqrt() as i64;
            let name = super::file::CopperLayer::at(layer, n).short();
            out.push(finding(
                Code::DrcConnectOffCentre,
                Severity::Warning,
                board,
                vec![track.clone()],
                format!(
                    "track {} touches {to} on {name}, its nearest end or bend {} µm from the centre: connected here and in Altium and KiCad; only a board handed to Allegro needs it at the centre",
                    t.id,
                    off_nm / 1_000
                ),
                // `off_nm` is that point's distance, never the track's own
                // (#2489): Allegro joins a track at a point of it.
                json!({"to": to, "layer": name, "at": [x, y], "off_nm": off_nm}),
            ));
        }
    }
    out
}

/// Vias whose span the board may not make: with the stackup's spans
/// (ryueda 19.D), any span but those; without them, any but through
/// where the preset makes only through vias.
pub fn via_spans(
    s: &BoardShapes,
    board: &str,
    preset: &Preset,
    spans: Option<&[super::stackup::Span]>,
    scope: Scope,
) -> Vec<Finding> {
    via_spans_in(&Find::whole(s), s.n(), board, preset, spans, scope)
}

/// [`via_spans`] of the vias `find` gives (ryueda 21.C).
fn via_spans_in(
    find: &Find,
    n: usize,
    board: &str,
    preset: &Preset,
    spans: Option<&[super::stackup::Span]>,
    scope: Scope,
) -> Vec<Finding> {
    if spans.is_none() && preset.blind_vias {
        return Vec::new();
    }
    let name = |l: usize| super::file::CopperLayer::at(l, n).short();
    let declared: Option<Vec<(usize, usize)>> = spans.map(|sp| {
        sp.iter()
            .filter_map(|x| Some((x.from.index(n)?, x.to.index(n)?)))
            .collect()
    });
    let allowed = |v: &super::shapes::ViaInfo| match &declared {
        Some(d) => d.contains(&(v.from, v.to)),
        None => (v.from, v.to) == (0, n - 1),
    };
    let why = match spans {
        Some([]) => "the stackup declares no spans".to_owned(),
        Some(sp) => format!(
            "the stackup's spans are {}",
            sp.iter()
                .map(|x| format!("{} ({}–{})", x.id, x.from.short(), x.to.short()))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => format!("preset {} makes only through vias", preset.name),
    };
    find.vias()
        .into_iter()
        .filter(|v| scope.reference(&format!("{board}:via/{}", v.id)))
        .filter(|v| {
            scope.judging();
            !allowed(v)
        })
        .map(|v| {
            finding(
                Code::DrcViaSpan,
                Severity::Error,
                board,
                vec![format!("{board}:via/{}", v.id)],
                format!(
                    "via {} runs from {} to {}; {why}",
                    v.id,
                    name(v.from),
                    name(v.to)
                ),
                json!({"from": name(v.from), "to": name(v.to)}),
            )
        })
        .collect()
}

/// A stackup that is none of the builds its preset offers (ryueda 19.D):
/// a warning, never an error; a preset that offers none says nothing.
pub fn unoffered(board: &str, preset: &Preset, stackup: &super::stackup::Stackup) -> Vec<Finding> {
    let t = preset.templates();
    if t.is_empty() || t.iter().any(|x| x.offers(stackup)) {
        return Vec::new();
    }
    let offered: Vec<&str> = t.iter().map(|x| x.id.as_str()).collect();
    vec![finding(
        Code::BoardStackupUnoffered,
        Severity::Warning,
        board,
        Vec::new(),
        format!(
            "{board}'s stackup is none of the builds preset {} offers ({}): the fab may not build it",
            preset.name,
            offered.join(", ")
        ),
        json!({"preset": preset.name, "offered": offered}),
    )]
}

/// The scoped rules that name a room or a pour for a setting that may not
/// honour one yet (#2214, [`super::rules::ROOM_POUR`]): one warning per
/// rule, whole-board. No rule's behaviour depends on it.
pub fn unreliable_scopes(board: &str, file: &super::rules::RulesFile) -> Vec<Finding> {
    super::rules::unreliable(file)
        .into_iter()
        .map(|u| {
            finding(
                Code::RuleScopeUnreliable,
                Severity::Warning,
                board,
                vec![format!("{board}:rule/{}", u.rule)],
                u.message(),
                json!({
                    "rule": u.rule,
                    "settings": u.names(),
                    "scopes": u.scopes,
                }),
            )
        })
        .collect()
}

/// Plane layers against their roles (ryueda 19.D): a `plane` layer's
/// tracks of a net not among its nets (`stackup_role`, one finding per
/// net), and a plane or mixed layer's net with no pour of it on that
/// layer (`stackup_plane_empty`). Both warnings, whole-board.
pub fn planes(s: &BoardShapes, board: &str, stackup: &super::stackup::Stackup) -> Vec<Finding> {
    use super::stackup::{Role, StackLayer};
    let n = s.n();
    let mut out = Vec::new();
    let copper = stackup.layers.iter().filter_map(|l| match l {
        StackLayer::Copper { role, nets, .. } => Some((*role, nets)),
        StackLayer::Dielectric { .. } => None,
    });
    for (l, (role, nets)) in copper.enumerate().take(n) {
        if role.is_signal() {
            continue;
        }
        let layer = super::file::CopperLayer::at(l, n);
        let name = layer.short();
        if role == Role::Plane {
            let mut foreign: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
            for t in s.tracks.iter().filter(|t| t.layer == layer) {
                if !nets.contains(&t.net) {
                    foreign
                        .entry(t.net.as_str())
                        .or_default()
                        .push(format!("{board}:track/{}", t.id));
                }
            }
            for (net, refs) in foreign {
                let tracks = refs.len();
                out.push(finding(
                    Code::StackupRole,
                    Severity::Warning,
                    board,
                    refs,
                    format!(
                        "plane layer {name} carries {tracks} track{} of {net}, which isn't its plane's ({})",
                        if tracks == 1 { "" } else { "s" },
                        nets.join(", ")
                    ),
                    json!({"layer": name, "nets": nets, "net": net, "tracks": tracks}),
                ));
            }
        }
        for net in nets {
            if !s.pours.iter().any(|p| p.layer == l && p.net == *net) {
                out.push(finding(
                    Code::StackupPlaneEmpty,
                    Severity::Warning,
                    board,
                    vec![format!("{board}:layer/{name}")],
                    format!("plane net {net} has no pour on layer {name}"),
                    json!({"layer": name, "net": net}),
                ));
            }
        }
    }
    out
}

/// Vias whose span the layer pairs that hold them don't name (ryueda
/// 16.D): an error, as the board can't be made so. A via
/// [`via_spans_in`] already refuses (through vias only) is left to it.
fn layer_pairs_in(
    find: &Find,
    n: usize,
    board: &str,
    preset: &Preset,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    let name = |l: usize| super::file::CopperLayer::at(l, n).short();
    let mut out = Vec::new();
    for v in find.vias() {
        let r = format!("{board}:via/{}", v.id);
        if !scope.reference(&r) {
            continue;
        }
        scope.judging();
        if !preset.blind_vias && (v.from, v.to) != (0, n - 1) {
            continue;
        }
        let subject = rules.subject_via(v, &r);
        let Some((pairs, source)) = rules.layer_pairs_of(&subject) else {
            continue;
        };
        let (a, b) = (name(v.from), name(v.to));
        let named = pairs
            .iter()
            .any(|[x, y]| (x == &a && y == &b) || (x == &b && y == &a));
        if named {
            continue;
        }
        out.push(finding(
            Code::DrcLayerPair,
            Severity::Error,
            board,
            vec![r],
            format!(
                "via {} runs from {a} to {b}; {source}'s layer pairs don't name that span",
                v.id
            ),
            json!({
                "from": a,
                "to": b,
                "allowed": pairs,
                "rule": source,
                "rule_kind": "layer_pairs",
            }),
        ));
    }
    out
}

/// Tracks on a layer their net's routing layers don't allow (ryueda
/// 16.F): an error, one per track. Vias aren't judged: a via passes
/// through layers it isn't routed on.
/// Tracks turning other than their `corners` rule allows (ryueda 16.F),
/// each turn classified exactly ([`super::angle::turn`]): one warning a
/// corner, a short chamfer, an off-axis segment or a small arc.
fn corners_in(find: &Find, n: usize, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    use super::angle::{Turn, travel_in, travel_out, turn};
    use super::rules::CornerStyle;
    if !rules.sets(|s| s.corners.is_some()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for t in find.tracks() {
        let r = format!("{board}:track/{}", t.id);
        if !scope.reference(&r) {
            continue;
        }
        scope.judging();
        let Some(l) = t.layer.index(n) else { continue };
        let name = super::file::CopperLayer::at(l, n).short();
        let subject = rules.subject_track(t, &name, &r);
        let Some((rule, source)) = rules.corners_of(&subject) else {
            continue;
        };
        if rule.style == CornerStyle::Any {
            continue;
        }
        let path = super::pairs::edges(t);
        let mut push = |at: ryu_board::geom::Point,
                        angle: i64,
                        why: &str,
                        extra: serde_json::Value,
                        msg: String| {
            let mut d = json!({
                "net": t.net, "layer": name, "at": [at.x, at.y], "angle_mdeg": angle,
                "style": rule.style.name(), "why": why, "rule": source, "rule_kind": "corners",
            });
            if let (Some(m), serde_json::Value::Object(x)) = (d.as_object_mut(), extra) {
                m.extend(x);
            }
            out.push(finding(
                Code::RouteCorner,
                Severity::Warning,
                board,
                vec![r.clone()],
                format!(
                    "track {} {msg}; {source}'s corners are {}",
                    t.id,
                    rule.style.name()
                ),
                d,
            ));
        };
        let mm = crate::textconv::mm;
        // Each joint of two edges.
        let turns: Vec<Turn> = path
            .windows(2)
            .map(|w| turn(travel_in(&w[0]), travel_out(&w[1])))
            .collect();
        for (k, w) in path.windows(2).enumerate() {
            let at = w[0].end();
            let arcs = matches!(w[0], Edge::Arc(_)) || matches!(w[1], Edge::Arc(_));
            let ok = match (rule.style, turns[k]) {
                (_, Turn::Straight) => true,
                (CornerStyle::Deg45, Turn::Deg45) => !arcs,
                (CornerStyle::Deg90, Turn::Right) => !arcs,
                _ => false,
            };
            if !ok {
                let angle = super::angle::mdeg(travel_in(&w[0]), travel_out(&w[1]));
                push(
                    at,
                    angle,
                    "turn",
                    json!({}),
                    format!(
                        "turns {}° at ({}, {})",
                        super::angle::deg(angle),
                        mm(at.x),
                        mm(at.y)
                    ),
                );
            }
        }
        for (k, e) in path.iter().enumerate() {
            match (rule.style, e) {
                (CornerStyle::Deg90, Edge::Segment(g)) if g.a.x != g.b.x && g.a.y != g.b.y => push(
                    g.a,
                    0,
                    "off_axis",
                    json!({}),
                    format!("runs off the axes from ({}, {})", mm(g.a.x), mm(g.a.y)),
                ),
                // A chamfer: a segment between two 45° turns.
                (CornerStyle::Deg45, Edge::Segment(g)) => {
                    let Some(least) = rule.setback_min_nm.filter(|&v| v > 0) else {
                        continue;
                    };
                    let chamfer = k > 0
                        && k + 1 < path.len()
                        && turns[k - 1] == Turn::Deg45
                        && turns[k] == Turn::Deg45;
                    let len2 = g.b.minus(g.a).len2();
                    if chamfer && len2 < (least as i128) * (least as i128) {
                        let len = ryu_math::sqrt(len2 as f64).round() as i64;
                        push(
                            g.a,
                            0,
                            "setback",
                            json!({"setback_nm": len, "setback_min_nm": least}),
                            format!(
                                "chamfers {} at ({}, {}), under {}",
                                mm(len),
                                mm(g.a.x),
                                mm(g.a.y),
                                mm(least)
                            ),
                        );
                    }
                }
                (CornerStyle::Arc, Edge::Arc(a)) => {
                    let Some(least) = rule.radius_min_nm.filter(|&v| v > 0) else {
                        continue;
                    };
                    let r2 = a.radius2();
                    if r2 < (least as i128) * (least as i128) {
                        let radius = ryu_math::sqrt(r2 as f64).round() as i64;
                        push(
                            a.start,
                            0,
                            "radius",
                            json!({"radius_nm": radius, "radius_min_nm": least}),
                            format!(
                                "bends at {} radius from ({}, {}), under {}",
                                mm(radius),
                                mm(a.start.x),
                                mm(a.start.y),
                                mm(least)
                            ),
                        );
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Nets holding more vias than their `vias_max` (ryueda 16.F): one
/// warning a net, at its vias. A whole-board rule: counting a net's vias
/// is cheaper than knowing which nets an edit's deleted vias left.
fn via_counts(find: &Find, board: &str, rules: &Rules) -> Vec<Finding> {
    if !rules.sets(|s| s.vias_max.is_some()) {
        return Vec::new();
    }
    let mut by_net: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for v in find.vias() {
        by_net
            .entry(v.net.as_str())
            .or_default()
            .push(format!("{board}:via/{}", v.id));
    }
    let mut out = Vec::new();
    for (net, mut refs) in by_net {
        let Some((max, source)) = rules.vias_max_of(&rules.subject_net(Some(net))) else {
            continue;
        };
        let count = refs.len();
        if count <= max as usize {
            continue;
        }
        refs.sort();
        out.push(finding(
            Code::RouteViaCount,
            Severity::Warning,
            board,
            refs,
            format!("{net} holds {count} vias; {source} allows {max}"),
            json!({
                "net": net,
                "count": count,
                "max": max,
                "rule": source,
                "rule_kind": "vias_max",
            }),
        ));
    }
    out
}

/// Vias leaving a plated barrel past the last layer their net meets
/// them on, toward either surface, longer than their `via_stub_max_nm`
/// (ryueda 16.F): one warning a via and side. The stub runs from the
/// outermost layer the net meets it on to the farthest layer its barrel
/// still plates that way (a back-drill strips its span), centre to
/// centre of the copper as `length::graph_of` counts barrels. A via its
/// net meets on no layer isn't judged. Whole-board: a stub moves with
/// any track or pour that meets the via, not only the via's own edits.
/// `drc_creepage` (ryueda 16.F): on each outer layer, every two nets a
/// creepage rule holds whose copper lies within it of each other, the
/// shortest path over the surface between them round the board's
/// cut-outs (`ryu_copper::measure::creepage`); shorter than the rule is a
/// finding with the path. Inner layers are under dielectric: not judged.
/// Layers run under rayon; findings in layer order.
/// ryueda 16.F (Q2382): a placed part's pad whose schematic pin is on no
/// net and not marked not connected, on a part some of whose pins are
/// netted: ERC's `pin_unconnected`, located on the board, at the severity
/// `erc.json` sets and gone where it waives ERC's. Its references hold
/// the pin's ERC reference, by which `check` keeps this one.
pub(crate) fn pins_unconnected(
    board: &str,
    design: &crate::id::Id,
    occs: &[Occ],
    s: &BoardShapes,
    erc: &crate::erc::Config,
) -> Vec<Finding> {
    let severity = match erc.severity.get("pin_unconnected") {
        Some(crate::erc::Level::Off) => return Vec::new(),
        Some(crate::erc::Level::Error) => Severity::Error,
        _ => Severity::Warning,
    };
    let by: BTreeMap<&str, &Occ> = occs
        .iter()
        .filter(|o| !o.nets.is_empty() && !o.unconnected.is_empty())
        .map(|o| (o.reference.as_str(), o))
        .collect();
    let mut out = Vec::new();
    if by.is_empty() {
        return out;
    }
    for p in &s.pads {
        let Some(o) = by.get(p.occurrence.as_str()) else {
            continue;
        };
        let Some((pin, erc_ref)) = p.number.as_deref().and_then(|n| o.unconnected.get(n)) else {
            continue;
        };
        let id =
            crate::erc::finding_id(Code::PinUnconnected, design, std::slice::from_ref(erc_ref));
        if erc.waivers.contains_key(&id) {
            continue;
        }
        out.push(finding(
            Code::PinUnconnected,
            severity,
            board,
            vec![p.reference.clone(), erc_ref.clone()],
            format!(
                "pad {} of {} is pin {pin}, on no net and not marked not connected",
                p.pad,
                o.label()
            ),
            json!({"pin": pin, "pad": p.pad, "part": o.label(), "board": board}),
        ));
    }
    out
}

pub(crate) fn creepage(
    conn: &Connectivity,
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
) -> Vec<Finding> {
    use ryu_board::geom::{Point, Rect};
    let Some(widest) = rules.widest_apart(Apart::Surface) else {
        return Vec::new();
    };
    let _stage = crate::profile::stage("drc.creepage");
    let n = s.n();
    let layout = &conn.built.layout;
    // The nets some creepage can bind (ryueda 16.F): a pair of nets
    // neither of which is one has no creepage, so none at all is clean
    // without merging any copper.
    // Where a rule asks more than the net (ryueda 27.A), copper of one
    // net is judged by each group its scopes answer alike for.
    let by_object = rules.apart_by_object(Apart::Surface);
    if !by_object {
        let mut named: BTreeSet<&str> = BTreeSet::new();
        for it in layout.items.values() {
            if let Some(net) = it.net.as_deref() {
                named.insert(net);
            }
        }
        if !named
            .into_iter()
            .any(|net| rules.apart_reaches(Apart::Surface, &rules.subject_net(Some(net))))
        {
            return Vec::new();
        }
    }
    let opts = ryu_copper::poly::FlattenOptions::default();
    let obstacles: Vec<Vec<Point>> = super::pour::flat(&s.outline)
        .polygons
        .iter()
        .flat_map(|p| p.holes.iter().cloned())
        .collect();
    let mut outer = vec![0];
    if n > 1 {
        outer.push(n - 1);
    }
    // Room for flattening's chords, which may stand a little off the
    // shapes' exact boxes: the raw boxes only choose which pairs to merge.
    let slack = widest + 10_000;
    let apart = |a: &Rect, b: &Rect, by: i64| {
        b.min.x > a.max.x + by
            || a.min.x > b.max.x + by
            || b.min.y > a.max.y + by
            || a.min.y > b.max.y + by
    };
    let per: Vec<Vec<Finding>> = outer
        .par_iter()
        .map(|&l| {
            let lname = super::file::CopperLayer::at(l, n).short();
            let Some(li) = layout
                .layers
                .iter()
                .position(|x| x.name == format!("copper.{lname}"))
            else {
                return Vec::new();
            };
            // A rule by kind (vias against pads) says nothing where the
            // layer has none: known before any object is asked about.
            if by_object {
                let kinds: BTreeSet<_> = (layout.items.iter())
                    .filter(|(_, it)| it.layer == li && it.net.is_some())
                    .map(|(k, _)| kind_of(conn, k))
                    .collect();
                if !rules.apart_possible(Apart::Surface, &kinds, &lname) {
                    return Vec::new();
                }
            }
            // Each group's items on the layer, with their exact box.
            type Group<'a> = (
                crate::query::Subject<'a>,
                Vec<&'a ryu_board::shape::Shape>,
                Option<Rect>,
            );
            let mut raw: BTreeMap<(&str, Vec<bool>), Group> = BTreeMap::new();
            for (k, it) in layout.items.iter().filter(|(_, it)| it.layer == li) {
                if let Some(net) = it.net.as_deref() {
                    let (s, answers) = if by_object {
                        let s = subject_of(conn, rules, k, li);
                        let a = rules.apart_answers(Apart::Surface, &s);
                        (s, a)
                    } else {
                        (rules.subject_net(Some(net)), Vec::new())
                    };
                    let e = raw
                        .entry((net, answers))
                        .or_insert_with(|| (s, Vec::new(), None));
                    e.1.push(&it.shape);
                    if let Some(b) = it.shape.bounds() {
                        e.2 = Some(e.2.map_or(b, |x| x.union(b)));
                    }
                }
            }
            let raw: Vec<(
                &str,
                crate::query::Subject,
                Vec<&ryu_board::shape::Shape>,
                Rect,
            )> = raw
                .into_iter()
                .filter_map(|((net, _), (s, shapes, b))| Some((net, s, shapes, b?)))
                .collect();
            let sides: Vec<_> = raw
                .iter()
                .map(|(_, s, ..)| rules.apart_sides(Apart::Surface, s))
                .collect();
            // Nothing here on both sides of any rule (vias against pads on
            // a board with no via): no pair to look for.
            let mut all = super::rules::ApartSides::default();
            sides.iter().for_each(|x| all.join(x));
            if !all.binds(&all) {
                return Vec::new();
            }
            // The pairs to judge, in the nets' order: those some creepage
            // binds, their boxes within the widest of each other.
            let mut pairs: Vec<(usize, usize)> = Vec::new();
            for (i, (a, _, _, ba)) in raw.iter().enumerate() {
                for (j, (b, _, _, bb)) in raw.iter().enumerate().skip(i + 1) {
                    if a != b && !apart(ba, bb, slack) && sides[i].binds(&sides[j]) {
                        pairs.push((i, j));
                    }
                }
            }
            if pairs.is_empty() {
                return Vec::new();
            }
            // Each net a pair names, merged, with its box.
            let mut needed: Vec<usize> = pairs.iter().flat_map(|&(i, j)| [i, j]).collect();
            needed.sort_unstable();
            needed.dedup();
            let merged: BTreeMap<usize, (Vec<Vec<Point>>, Rect)> = needed
                .par_iter()
                .filter_map(|&i| {
                    let p: Vec<_> = raw[i]
                        .2
                        .iter()
                        .flat_map(|sh| ryu_copper::poly::flatten_shape(sh, &opts))
                        .collect();
                    let m = ryu_copper::poly::merge_layer(&p, &[]);
                    let rings: Vec<Vec<Point>> = m
                        .polygons
                        .iter()
                        .flat_map(|x| x.rings().cloned())
                        .collect();
                    let b = m.bounds()?;
                    Some((i, (rings, b)))
                })
                .collect();
            // Two nets' closest groups under their creepage.
            let mut out: BTreeMap<(&str, &str), Finding> = BTreeMap::new();
            for (i, j) in pairs {
                let (Some((ra, ba)), Some((rb, bb))) = (merged.get(&i), merged.get(&j)) else {
                    continue;
                };
                if apart(ba, bb, widest) {
                    continue;
                }
                let (a, b) = (raw[i].0, raw[j].0);
                let Some((min, source)) = rules.apart_of(Apart::Surface, &raw[i].1, &raw[j].1) else {
                    continue;
                };
                let Some(path) = ryu_copper::measure::creepage::creepage(ra, rb, &obstacles, min)
                else {
                    continue;
                };
                if out.get(&(a, b)).is_some_and(|f| {
                    f.details["distance_nm"]
                        .as_i64()
                        .is_some_and(|d| d <= path.length_nm)
                }) {
                    continue;
                }
                out.insert((a, b), finding(
                    Code::DrcCreepage,
                    Severity::Error,
                    board,
                    vec![format!("{board}:net:{a}"), format!("{board}:net:{b}")],
                    format!(
                        "nets {a} and {b} are {:.3} mm apart over {lname}'s surface, under their {:.3} mm creepage",
                        path.length_nm as f64 / 1e6,
                        min as f64 / 1e6
                    ),
                    json!({"nets": [a, b], "layer": lname, "distance_nm": path.length_nm,
                           "min_nm": min,
                           "points": path.points.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>(),
                           "rule": source}),
                ));
            }
            out.into_values().collect()
        })
        .collect();
    per.into_iter().flatten().collect()
}

fn via_stubs(
    s: &BoardShapes,
    stackup: &super::stackup::Stackup,
    pours: &[(usize, String, ryu_copper::poly::Polygons)],
    board: &str,
    rules: &Rules,
) -> Vec<Finding> {
    if !rules.sets(|x| x.via_stub_max_nm.is_some()) {
        return Vec::new();
    }
    let n = s.n();
    let z = super::length::depths_of(stackup);
    if z.len() != n {
        return Vec::new();
    }
    let names = super::stackup::names(n);
    let drilled: BTreeMap<&str, (usize, usize)> = s
        .holes
        .iter()
        .filter_map(|h| match (&h.of, h.backdrilled) {
            (super::shapes::HoleOf::Via(id), Some((span, _))) => Some((id.as_str(), span)),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for v in &s.vias {
        let r = format!("{board}:via/{}", v.id);
        let Some((max, source)) = rules.via_stub_max_of(&rules.subject_via(v, &r)) else {
            continue;
        };
        let back = drilled.get(v.id.as_str()).copied();
        let plated = |l: usize| !back.is_some_and(|(a, b)| (a..=b).contains(&l));
        let used: Vec<usize> = (v.from..=v.to)
            .filter(|&l| plated(l))
            .filter(|&l| {
                super::shapes::net_meets(s, pours, &v.net, v.at, v.diameter_on_board(l), l)
            })
            .collect();
        let (Some(&first), Some(&last)) = (used.first(), used.last()) else {
            continue;
        };
        // Toward the top, then the bottom: the farthest layer still
        // plated beyond the used ones, contiguous with them.
        let up = (v.from..first).rev().take_while(|&l| plated(l)).last();
        let down = ((last + 1)..=v.to).take_while(|&l| plated(l)).last();
        for (end, from) in [(up, first), (down, last)] {
            let Some(end) = end else { continue };
            let length = ryu_route::length::barrel(&z, from, end).round() as i64;
            if length <= max {
                continue;
            }
            out.push(finding(
                Code::ViaStub,
                Severity::Warning,
                board,
                vec![format!("{board}:via/{}", v.id)],
                format!(
                    "via {} leaves a {:.3} mm stub from {} to {}; {source} allows {:.3} mm",
                    v.id,
                    length as f64 / 1e6,
                    names[from],
                    names[end],
                    max as f64 / 1e6
                ),
                json!({
                    "via": format!("{board}:via/{}", v.id),
                    "layer": names[end],
                    "length_nm": length,
                    "max_nm": max,
                    "rule": source,
                    "rule_kind": "via_stub_max_nm",
                }),
            ));
        }
    }
    out
}

/// Nets routed longer on the outer layers than their `exposed_max_nm`
/// (ryueda 16.F): one warning a net, at its outer tracks. Each layer's
/// tracks summed as `length::of_net`'s `per_layer` sums them; inner
/// layers aren't counted. A whole-board rule, like the via count.
fn exposed(s: &BoardShapes, board: &str, rules: &Rules) -> Vec<Finding> {
    if !rules.sets(|x| x.exposed_max_nm.is_some()) {
        return Vec::new();
    }
    let mut by_net: BTreeMap<&str, (i64, Vec<String>)> = BTreeMap::new();
    for t in &s.tracks {
        if !matches!(
            t.layer,
            super::file::CopperLayer::Top | super::file::CopperLayer::Bottom
        ) {
            continue;
        }
        let e = by_net.entry(t.net.as_str()).or_default();
        e.0 += ryu_route::length::edges(&super::pairs::edges(t));
        e.1.push(format!("{board}:track/{}", t.id));
    }
    let mut out = Vec::new();
    for (net, (length, mut refs)) in by_net {
        let Some((max, source)) = rules.exposed_max_of(&rules.subject_net(Some(net))) else {
            continue;
        };
        if length <= max {
            continue;
        }
        refs.sort();
        out.push(finding(
            Code::RouteExposed,
            Severity::Warning,
            board,
            refs,
            format!(
                "{net} runs {:.3} mm on the outer layers; {source} allows {:.3} mm",
                length as f64 / 1e6,
                max as f64 / 1e6
            ),
            json!({
                "net": net,
                "length_nm": length,
                "max_nm": max,
                "rule": source,
                "rule_kind": "exposed_max_nm",
            }),
        ));
    }
    out
}

/// Vias of no style their net may use (ryueda 16.F): one finding a via,
/// judged only where some level sets `via_styles`.
fn via_styles_in(find: &Find, n: usize, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    if !rules.sets(|s| s.via_styles.is_some()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for v in find.vias() {
        let r = format!("{board}:via/{}", v.id);
        if !scope.reference(&r) {
            continue;
        }
        scope.judging();
        let subject = rules.subject_via(v, &r);
        let Some((styles, source)) = rules.via_styles_of(&subject) else {
            continue;
        };
        if styles
            .iter()
            .any(|st| st.holds(v.drill_nm, v.diameter_nm, v.from, v.to, n))
        {
            continue;
        }
        let ids: Vec<&str> = styles.iter().map(|st| st.id.as_str()).collect();
        let (a, b) = (
            super::file::CopperLayer::at(v.from, n).short(),
            super::file::CopperLayer::at(v.to, n).short(),
        );
        out.push(finding(
            Code::DrcViaStyle,
            Severity::Error,
            board,
            vec![r],
            format!(
                "via {} of {} ({} nm drill, {} nm across, {a} to {b}) is none of {source}'s styles: {}",
                v.id,
                v.net,
                v.drill_nm,
                v.diameter_nm,
                ids.join(", ")
            ),
            json!({
                "drill_nm": v.drill_nm,
                "diameter_nm": v.diameter_nm,
                "span": [a, b],
                "styles": ids,
                "rule": source,
                "rule_kind": "via_styles",
            }),
        ));
    }
    out
}

fn route_layers_in(
    find: &Find,
    n: usize,
    board: &str,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    if !rules.sets(|s| s.layers_allowed.is_some()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for t in find.tracks() {
        let r = format!("{board}:track/{}", t.id);
        if !scope.reference(&r) {
            continue;
        }
        scope.judging();
        let Some(l) = t.layer.index(n) else { continue };
        let name = super::file::CopperLayer::at(l, n).short();
        let subject = rules.subject_track(t, &name, &r);
        let Some((mask, allowed, source)) = rules.layer_mask_of(&subject, n) else {
            continue;
        };
        if mask[l] {
            continue;
        }
        out.push(finding(
            Code::RouteLayer,
            Severity::Error,
            board,
            vec![r],
            format!(
                "track {} of {} is on {name}; {source} routes it on {} only",
                t.id,
                t.net,
                allowed.join(", ")
            ),
            json!({
                "layer": name,
                "allowed": allowed,
                "rule": source,
                "rule_kind": "layers_allowed",
            }),
        ));
    }
    out
}

/// What every rule reads.
pub(crate) struct Ctx<'a> {
    pub(crate) board: &'a str,
    pub(crate) files: &'a BoardFiles,
    pub(crate) occs: &'a [Occ<'a>],
    pub(crate) shapes: &'a BoardShapes,
    pub(crate) conn: &'a Connectivity,
    pub(crate) preset: &'a Preset,
    pub(crate) rules: &'a Rules,
    pub(crate) incomplete: bool,
    /// Which objects the scoped rules judge (ryueda 7.E).
    pub(crate) scope: Scope<'a>,
    /// The board's stackup (ryueda 8.C's lengths read its barrels).
    pub(crate) stackup: super::stackup::Stackup,
    /// In a dirty scope, the controlled nets judged again (ryueda 21.C).
    pub(crate) impedance: Option<BTreeSet<String>>,
    /// In a dirty scope, the tracks judged for splits again (ryueda 25.A).
    split_tracks: Option<BTreeSet<String>>,
    /// In a dirty scope, what stands of the user rules' last findings, once
    /// they are judged (ryueda 16.I).
    pub(crate) user: std::sync::OnceLock<super::lint::UserKept<'a>>,
    /// The pour gaps clearance and hole clearance read and make (plan
    /// 1478 addendum 7).
    pours: PourCache,
    /// The board's design, and `erc.json`: `pin_unconnected` on the board
    /// keeps ERC's severity and waivers (ryueda 16.F).
    pub(crate) design: &'a crate::id::Id,
    pub(crate) erc: crate::erc::Config,
    /// The board's lint preferences (ryueda 16.H): its rules' thresholds.
    pub(crate) lint: super::lint::Lints,
    /// What its scopes are matched against (ryueda 16.I).
    pub(crate) subjects: super::lint::scoped::Subjects<'a>,
    /// What the kept lint rules read beyond the scope, compared with the
    /// last check's (ryueda 16.H).
    pub(crate) read: super::lint::read::Compared,
    /// The design's idiom parts and the pins they serve (ryueda 16.H's
    /// placement lint), from the project's memo.
    pub(crate) served: Arc<Vec<super::picmd::Served>>,
    /// The design's parts' marked pads (likewise).
    pub(crate) marks: Arc<super::document::marks::OfDesign>,
    /// The rails PI has a source, a voltage and currents for.
    pub(crate) rails: Vec<super::pi::Rail>,
    /// The ground nets (likewise).
    pub(crate) grounds: BTreeSet<String>,
    /// The parts whose placements an import wrote, by occurrence.
    pub(crate) imported: BTreeSet<String>,
}

type Rule = fn(&Ctx) -> Vec<Finding>;

#[cfg(test)]
thread_local! {
    /// How many of [`RULES`] the last check on this thread ran: every one,
    /// whole or in an edit (plan 1478 addendum 8; a names list shorter
    /// than the rules once left five unrun).
    pub(crate) static RULES_RAN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many rules a check runs.
#[cfg(test)]
pub(crate) const RULES_LEN: usize = RULES.len();

const RULES: [Rule; 63] = [
    |c| placements(c.board, c.files, c.occs, c.shapes),
    |c| copper(c.conn, c.incomplete),
    |c| clearance_by(c.conn, c.rules, c.scope, Some(&c.pours)),
    |c| mask_clearance(c.conn, c.shapes, c.preset, c.scope),
    |c| mask_slivers_in(c.conn, c.shapes, c.board, c.rules, c.scope),
    |c| pad_openings(c.shapes, c.board, c.scope),
    |c| silk_over(c.shapes, c.board, c.rules, c.scope),
    |c| same_net(c.conn, c.rules, c.scope),
    |c| via_in_pad(c.conn, c.shapes, c.rules, c.scope),
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        widths_in(&f, c.board, c.rules, c.scope)
    },
    |c| track_necks(c.shapes, c.board, c.rules, c.scope),
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        drills_in(&f, c.board, c.preset, c.scope)
    },
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        via_spans_in(
            &f,
            c.shapes.n(),
            c.board,
            c.preset,
            c.stackup.spans.as_deref(),
            c.scope,
        )
    },
    |c| planes(c.shapes, c.board, &c.stackup),
    |c| unoffered(c.board, c.preset, &c.stackup),
    |c| unreliable_scopes(c.board, &c.rules.file),
    |c| super::scopes::findings(c.board, c.occs, c.shapes, c.rules),
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        layer_pairs_in(&f, c.shapes.n(), c.board, c.preset, c.rules, c.scope)
    },
    |c| rings(c.conn, c.shapes, c.preset, c.scope),
    // Judged whole (#1358): a cluster of overlapping holes is one finding,
    // so a hole bridging, leaving or joining one changes findings that
    // name only holes an edit never touched.
    |c| hole_spacing(c.shapes, c.board, c.preset, Scope::All),
    |c| hole_clearance_by(c.conn, c.shapes, c.rules, c.scope, Some(&c.pours)),
    |c| edges(c.conn, c.shapes, c.rules, c.scope),
    |c| courtyards(c.conn, c.shapes, c.board, c.rules, c.scope),
    |c| silk_overlap(c.shapes, c.board, c.rules, c.scope),
    |c| designator_faults_in(c.conn, c.shapes, c.board, c.rules, c.scope),
    |c| silk_edges(c.shapes, c.board, c.rules, c.scope),
    |c| super::place::constraints(c.board, c.files, c.occs, c.shapes, c.rules),
    |c| super::keepout::check(c.shapes, c.board, c.scope),
    |c| super::keepout::check_heights(c.shapes, c.occs, c.board),
    |c| super::pour::findings(c.shapes, c.board, c.rules),
    |c| empty_layers(c.conn, c.board, c.incomplete),
    |c| named(super::pairs::judge(c.shapes, c.board, c.rules), c.shapes),
    |c| match &c.impedance {
        None => named(
            super::controlled::judge(c.shapes, &c.conn.built.layout, c.board, c.rules),
            c.shapes,
        ),
        Some(only) => named(
            super::controlled::judge_nets(
                c.shapes,
                &c.conn.built.layout,
                &c.conn.copper,
                c.board,
                c.rules,
                only,
            ),
            c.shapes,
        ),
    },
    |c| {
        named(
            super::controlled::splits(c.shapes, c.board, c.rules, c.split_tracks.as_ref()),
            c.shapes,
        )
    },
    |c| {
        named(
            super::ends::antennae(c.shapes, &c.conn.copper, c.board, &c.scope),
            c.shapes,
        )
    },
    |c| {
        named(
            super::angle::acute_joins(c.shapes, c.board, c.rules, &c.scope),
            c.shapes,
        )
    },
    |c| {
        named(
            super::sliver::slivers(c.shapes, c.board, c.rules, &c.scope),
            c.shapes,
        )
    },
    |c| {
        named(
            super::smd::judge(c.shapes, c.board, c.rules, &c.scope),
            c.shapes,
        )
    },
    |c| {
        named(
            super::smd::to_plane(c.shapes, &c.stackup, c.board, c.rules),
            c.shapes,
        )
    },
    |c| {
        named(
            super::length::judge(c.shapes, &c.stackup, c.board, c.rules),
            c.shapes,
        )
    },
    |c| connect_off_centre(c.conn, c.shapes, c.board, c.scope),
    |c| super::room::findings(c.shapes, c.rules, c.board, c.scope),
    |c| super::under::findings(c.shapes, c.rules, c.board, c.scope),
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        route_layers_in(&f, c.shapes.n(), c.board, c.rules, c.scope)
    },
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        via_styles_in(&f, c.shapes.n(), c.board, c.rules, c.scope)
    },
    // Whole-board: its findings aren't kept across an edit (not in
    // `KEPT`), so it counts every via, not the dirty ones.
    |c| via_counts(&Find::whole(c.shapes), c.board, c.rules),
    // Whole-board too (ryueda 16.K): a net's opens are the report's.
    |c| {
        let open = c.conn.report.opens.iter().map(|o| o.net.as_str());
        super::length::via_match(c.shapes, &open.collect(), c.board, c.rules)
    },
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        corners_in(&f, c.shapes.n(), c.board, c.rules, c.scope)
    },
    |c| super::topology::findings(c.shapes, &c.stackup, c.board, c.rules),
    |c| exposed(c.shapes, c.board, c.rules),
    |c| super::pairs::parallel(c.shapes, c.board, c.rules),
    |c| {
        let pours = if c.rules.sets(|x| x.via_stub_max_nm.is_some()) {
            super::shapes::pour_outlines(c.shapes, c.files)
        } else {
            Vec::new()
        };
        via_stubs(c.shapes, &c.stackup, &pours, c.board, c.rules)
    },
    |c| creepage(c.conn, c.shapes, c.board, c.rules),
    super::zclear::findings,
    |c| pins_unconnected(c.board, c.design, c.occs, c.shapes, &c.erc),
    // ryueda 16.G: whole-board, as via_counts (spacing is pairwise).
    |c| super::testpoint::style_findings(c.shapes, c.board, c.rules),
    // Whole-board: per net, counted over the board.
    |c| super::testpoint::usage_findings(c.shapes, &c.stackup, c.board, c.rules),
    // Board lint's rules (ryueda 16.H): set apart from DRC's in `merged`.
    super::lint::placement::run,
    super::lint::routing::run,
    super::lint::planes::run,
    super::lint::silk::run,
    via_near_pad,
    // The user's own board rules (ryueda 16.I).
    super::lint::user,
];

/// Every code DRC's rules give (ryueda 23.A, #1746): the codes a board's
/// `severity` can set. A rule giving a new code adds it here: the
/// seeded faults of `tests/board_props.rs` and the rule catalogue's codes
/// are held to this list. `silk_ref_overlap` is `silk_overlap`'s old name,
/// which severities still take (16.B).
pub const RAISES: &[Code] = &[
    Code::RuleScopeUnreliable,
    Code::RuleScopeEmpty,
    Code::TestpointStyle,
    Code::TestpointMissing,
    Code::TestpointExtra,
    Code::RouteLayer,
    Code::RouteTopology,
    Code::RouteStub,
    Code::RouteExposed,
    Code::RouteParallel,
    Code::ViaStub,
    Code::RouteCorner,
    Code::RouteViaCount,
    Code::RouteViaMatch,
    Code::DrcViaStyle,
    Code::BoardEdgeCutOutside,
    Code::BoardFootprintUnsupported,
    Code::BoardLayerEmpty,
    Code::BoardOutlineInvalid,
    Code::BoardPlacementOrphan,
    Code::BoardTextMissingGlyph,
    Code::BoardUnplaced,
    Code::CopperAcuteAngle,
    Code::CopperAntenna,
    Code::CopperContactUncertain,
    Code::CopperDangling,
    Code::CopperSliver,
    Code::DesignatorUnderPart,
    Code::DesignatorUnreadable,
    Code::DrcAnnularRing,
    Code::DrcClearance,
    Code::DrcConnectOffCentre,
    Code::DrcCourtyardOpen,
    Code::DrcCourtyardOverlap,
    Code::DrcComponentSpacing,
    Code::PlacementOrientation,
    Code::PlacementSide,
    Code::RoomOutside,
    Code::RoomIntruder,
    Code::DrcUnderPart,
    Code::JumperStateMismatch,
    Code::DrcDrill,
    Code::DrcEdgeClearance,
    Code::DrcHoleClearance,
    Code::DrcHoleSpacing,
    Code::DrcImpedance,
    Code::DrcKeepout,
    Code::DrcKeepoutHeight,
    Code::DrcLayerPair,
    Code::DrcNeck,
    Code::DrcLength,
    Code::DrcDelay,
    Code::DrcPairPhase,
    Code::DrcCreepage,
    Code::DrcLayerClearance,
    Code::PinUnconnected,
    Code::DrcMaskClearance,
    Code::DrcMaskOnPad,
    Code::DrcMaskSliver,
    Code::DrcPairGap,
    Code::DrcPairSkew,
    Code::DrcPairUncoupled,
    Code::DrcPasteForbidden,
    Code::DrcPasteOffPad,
    Code::DrcReferenceSplit,
    Code::DrcReferenceVoid,
    Code::DrcSameNetSpacing,
    Code::DrcTrackWidth,
    Code::DrcViaInPad,
    Code::DrcViaSpan,
    Code::KeepoutHeightUnknown,
    Code::NetClaimMismatch,
    Code::NetOpen,
    Code::NetShort,
    Code::NetlistPointOffCopper,
    Code::PlacementConstraintUnmet,
    Code::PlacementNoRoom,
    Code::PourEmpty,
    Code::PourNeck,
    Code::PourThermalStarved,
    Code::SilkOffBoard,
    Code::SilkOverPad,
    Code::SilkOverVia,
    Code::SilkOverlap,
    Code::SilkRefOverlap,
    Code::SilkTextSmall,
    Code::SmdEntry,
    Code::SmdNeck,
    Code::SmdToCorner,
    Code::SmdToPlane,
];

/// Findings that name nets by their local IDs, named by their flattened
/// names (ryueda 18.B): `details.net` keeps the ID and gains `net_name`,
/// a `nets` list of IDs gains `net_names`, and the message's `net <id>`
/// reads `net <name>`. Refs, and so finding IDs, are untouched.
pub(crate) fn named(mut found: Vec<Finding>, s: &super::shapes::BoardShapes) -> Vec<Finding> {
    if s.net_names.is_empty() {
        return found;
    }
    let name = |id: &str| s.net_names.get(id).cloned();
    for f in &mut found {
        let mut ids: Vec<String> = Vec::new();
        if let Some(id) = f
            .details
            .get("net")
            .and_then(Value::as_str)
            .map(str::to_owned)
            && let Some(n) = name(&id)
        {
            f.details["net_name"] = json!(n);
            ids.push(id);
        }
        if let Some(list) = f.details.get("nets").and_then(Value::as_array).cloned() {
            let strs: Option<Vec<String>> =
                list.iter().map(|v| v.as_str().map(str::to_owned)).collect();
            if let Some(strs) = strs {
                f.details["net_names"] = json!(
                    strs.iter()
                        .map(|i| name(i).unwrap_or_else(|| i.clone()))
                        .collect::<Vec<_>>()
                );
                ids.extend(strs);
            }
        }
        for id in ids {
            if let Some(n) = name(&id) {
                f.message = renamed(&f.message, &id, &n);
            }
        }
    }
    found
}

/// `message` with each whole `net <id>` read `net <name>`.
/// A refusal naming nets by their local IDs (`net <id>`) named by their
/// flattened names, as [`named`] names findings (#1757): its message reads
/// `net <name>`, and a `net` detail gains `net_name`.
pub(crate) fn error_named(
    mut e: crate::error::Error,
    names: &BTreeMap<String, String>,
) -> crate::error::Error {
    let ids: Vec<String> = {
        let mut out = Vec::new();
        let mut rest = e.message.as_str();
        while let Some(i) = rest.find("net ") {
            let after = &rest[i + 4..];
            let len = after
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | ':' | '.')))
                .unwrap_or(after.len());
            let id = after[..len].trim_end_matches(['.', ':']);
            if names.contains_key(id) {
                out.push(id.to_owned());
            }
            rest = after;
        }
        out.sort();
        out.dedup();
        out
    };
    for id in &ids {
        e.message = renamed(&e.message, id, &names[id]);
    }
    if let Some(n) = e
        .details
        .get("net")
        .and_then(Value::as_str)
        .and_then(|id| names.get(id))
        .cloned()
    {
        e.details["net_name"] = json!(n);
    }
    e
}

/// [`error_named`] with board `board`'s net names, when its check can be
/// had; else `e` as it is.
pub(crate) fn error_named_on(
    session: &mut crate::session::Session,
    board: &str,
    e: crate::error::Error,
) -> crate::error::Error {
    let Ok(id) = super::cmd::find(session.project(), board).map(|b| b.id.clone()) else {
        return e;
    };
    match session.board_check(&id) {
        Ok(c) => error_named(e, &c.shapes.net_names),
        Err(_) => e,
    }
}

fn renamed(message: &str, id: &str, name: &str) -> String {
    let want = format!("net {id}");
    let mut out = String::new();
    let mut rest = message;
    while let Some(i) = rest.find(&want) {
        let after = &rest[i + want.len()..];
        let whole = !after
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | ':'));
        out.push_str(&rest[..i]);
        if whole {
            out.push_str("net ");
            out.push_str(name);
        } else {
            out.push_str(&want);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// `board_layer_empty` (ryueda 8.A, a warning): each copper layer with
/// no item of the layout on it: no pad copper, track, via disc or pour
/// region. Not judged on a board missing footprints' copper.
pub fn empty_layers(conn: &Connectivity, board: &str, incomplete: bool) -> Vec<Finding> {
    if incomplete {
        return Vec::new();
    }
    let layout = &conn.built.layout;
    let n = layout.layers.len();
    // The counts kept with the items (ryueda 21.C), counted again only
    // for a layout that doesn't hold them.
    let counted;
    let used = if conn.built.used.len() == n {
        &conn.built.used
    } else {
        counted = super::layout::used_of(layout);
        &counted
    };
    (0..n)
        .filter(|l| used[*l] == 0)
        .map(|l| {
            let name = super::file::CopperLayer::at(l, n).short();
            let me = format!("{board}:layer/{name}");
            finding(
                Code::BoardLayerEmpty,
                Severity::Warning,
                board,
                vec![me.clone()],
                format!(
                    "copper layer {name} of {board} has nothing on it: no pad, track, via or pour"
                ),
                json!({"layer": name}),
            )
        })
        .collect()
}

/// A board checked from shapes already built. A design that doesn't
/// flatten refuses with its faults.
pub fn check_shapes(p: &Project, b: &BoardFiles, shapes: Arc<BoardShapes>) -> Result<BoardCheck> {
    #[cfg(test)]
    FRESH.with(|c| c.set(c.get() + 1));
    let board = b.id.to_string();
    let conn = Arc::new(connect::connect(&board, &shapes));
    check_with(p, b, shapes, conn, None, None, None)
}

/// What a check hands the next while [`super::live`]'s `rules_key` holds:
/// its preset, its rules, and what its kept lint rules read.
pub(crate) type LastRules = (Arc<Preset>, Rules, Arc<super::lint::read::Read>);

/// A board checked from its shapes and its connectivity, both built
/// already (ryueda 7.E: [`super::live::Live`] edits the connectivity in
/// place).
pub(crate) fn check_with(
    p: &Project,
    b: &BoardFiles,
    shapes: Arc<BoardShapes>,
    conn: Arc<Connectivity>,
    prev: Option<(&[Arc<Finding>], &mut Dirty)>,
    held: Option<LastRules>,
    given: Option<Given>,
) -> Result<BoardCheck> {
    let prev = prev.map(|(r, d)| {
        let index = r.iter().map(|f| Kept::of(f)).collect();
        ((r.to_vec(), index, PourGaps::default()), d)
    });
    check_edit(p, b, shapes, conn, prev, held, given)
}

/// [`check_with`] given the last check's raw findings with their entries,
/// moved (plan 1478 addendum 6): what [`super::live::Live`] calls.
pub(crate) fn check_edit(
    p: &Project,
    b: &BoardFiles,
    shapes: Arc<BoardShapes>,
    conn: Arc<Connectivity>,
    prev: Option<(Raw, &mut Dirty)>,
    held: Option<LastRules>,
    given: Option<Given>,
) -> Result<BoardCheck> {
    check_by(p, b, shapes, conn, prev, held, given, |_| true)
}

/// A board checked by its lint rules alone, from its shapes and its
/// connectivity: what a property that lints one board thousands of ways
/// asks (`tests/scoped_rules.rs`).
#[doc(hidden)]
pub fn check_lint(
    p: &Project,
    b: &BoardFiles,
    shapes: Arc<BoardShapes>,
    conn: Arc<Connectivity>,
) -> Result<BoardCheck> {
    let lint = |rule: &str| rule.starts_with("lint.");
    check_by(p, b, shapes, conn, None, None, None, lint)
}

/// [`check_edit`] by the rules `runs` takes, by their profile stages.
#[allow(clippy::too_many_arguments)]
fn check_by(
    p: &Project,
    b: &BoardFiles,
    shapes: Arc<BoardShapes>,
    conn: Arc<Connectivity>,
    prev: Option<(Raw, &mut Dirty)>,
    held: Option<LastRules>,
    given: Option<Given>,
    runs: impl Fn(&str) -> bool + Sync,
) -> Result<BoardCheck> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let (prev, last_gaps, mut dirty_set) = match prev {
        Some(((r, i, g), d)) => (Some((r, i)), Some(g), Some(d)),
        None => (None, None, None),
    };
    let ctxs = crate::profile::stage("check.ctx");
    let (netlist, occs) = occ::occurrences(p, &file.design)?;
    let stackup = super::stackup::on(&p.presets, b, file);
    // The preset and rules of the last check while `live::rules_key`
    // held, which hashes all they are made of (ryueda 21.C).
    let (preset, mut rules, read) = match held {
        Some((p, r, read)) => (p, r, Some(read)),
        None => {
            let (p, r) = rules_of(p, b, &netlist, &occs, &stackup)?;
            (p, r, None)
        }
    };
    // Never held between edits: an edit may be to one of their items.
    rules.rounded = Arc::new(crate::import::rounded::held(&p.imports, b, &occs));
    let lint = super::lint::prefs(p, b);
    rules.lint_asks = lint.asks();
    rules.lint_mandatory = lint.mandatories();
    rules.lint_must = (lint.rules().iter())
        .filter(|r| r.mandatory())
        .map(|r| r.full.clone())
        .collect();
    // The rooms each item lies in, from this check's shapes (ryueda
    // 16.E): the held rules hold the last check's, which an edit carries.
    let asking = crate::profile::stage("check.rooms");
    let last = std::mem::take(&mut rules.rooms);
    let (rooms, moved_rooms) = super::room::after(&shapes, last, dirty_set.as_deref());
    rules.rooms = Arc::new(rooms);
    drop(asking);
    debug_assert_eq!(
        *rules.rooms,
        super::room::membership(&shapes),
        "what an edit carried of who is in a room isn't what the board says"
    );
    let board = b.id.to_string();
    // What 16.F's `in_pour` and `via_style` ask, likewise from this
    // check's shapes, and only when some scope asks.
    // Held rules hold the last check's, which an edit carries.
    let last = dirty_set
        .as_deref()
        .map(|d| (std::mem::take(&mut rules.facts), d));
    let asking = crate::profile::stage("check.facts");
    let (facts, poured) = super::facts::after(&rules, &shapes, &board, last);
    drop(asking);
    rules.facts = Arc::new(facts);
    debug_assert_eq!(
        *rules.facts,
        super::facts::of(&rules, &shapes, &board),
        "what an edit carried of who is in a pour isn't what the board says"
    );
    if let Some(d) = dirty_set.as_deref_mut() {
        let _s = crate::profile::stage("check.widen");
        d.widen(&conn, &shapes, &board, &rules, &moved_rooms, &poured);
    }
    let dirty_set = dirty_set.map(|d| &*d);
    // Topology's drivers and terminators (ryueda 16.F), from the netlist.
    if rules.sets(|s| s.topology.is_some()) {
        rules.roles = Arc::new(super::topology::roles(p, &netlist, &board));
    }
    let incomplete = shapes
        .notices
        .iter()
        .any(|n| n.error.code == Code::BoardFootprintUnsupported);
    let ctx = Ctx {
        board: &board,
        files: b,
        occs: &occs,
        shapes: &shapes,
        conn: &conn,
        preset: &preset,
        rules: &rules,
        incomplete,
        scope: dirty_set.map_or(Scope::All, Scope::Dirty),
        stackup,
        impedance: dirty_set.map(|d| super::controlled::dirty_nets(&shapes, &rules, &board, d)),
        split_tracks: dirty_set
            .and_then(|d| super::controlled::split_dirty(&shapes, &rules, &board, d)),
        user: Default::default(),
        pours: PourCache {
            last: std::sync::Mutex::new(last_gaps.unwrap_or_default()),
            measured: dirty_set.and_then(PourCache::measured),
            made: Default::default(),
        },
        design: &file.design,
        erc: crate::erc::config(p),
        subjects: super::lint::scoped::Subjects::new(&rules, &shapes, &board),
        lint,
        // An edit given no last reading is judged against an empty one.
        read: super::lint::read::Compared::with(dirty_set.map(|_| read.unwrap_or_default())),
        served: super::picmd::served(p, &netlist, &shapes),
        rails: super::picmd::resolved(p, &shapes, &netlist, &file.design, &rules),
        grounds: super::lint::planes::grounds(p, &file.design, &netlist),
        marks: super::document::marks::of_design(p, &netlist, &occs),
        imported: super::lint::placement::imported(p, b),
    };
    drop(ctxs);
    // Each rule's profile stage, in `RULES`' order.
    // Sized by `RULES`, so a rule added without its name doesn't build
    // (a shorter list would leave the rules past it unrun).
    const NAMES: [&str; RULES.len()] = [
        "rule.placements",
        "rule.copper",
        "rule.clearance",
        "rule.mask_clearance",
        "rule.mask_slivers",
        "rule.pad_openings",
        "rule.silk_over",
        "rule.same_net",
        "rule.via_in_pad",
        "rule.widths",
        "rule.track_necks",
        "rule.drills",
        "rule.via_spans",
        "rule.planes",
        "rule.unoffered",
        "rule.unreliable_scopes",
        "rule.empty_scopes",
        "rule.layer_pairs",
        "rule.rings",
        "rule.hole_spacing",
        "rule.hole_clearance",
        "rule.edges",
        "rule.courtyards",
        "rule.silk_overlap",
        "rule.designator_faults",
        "rule.silk_edges",
        "rule.constraints",
        "rule.keepouts",
        "rule.heights",
        "rule.pours",
        "rule.empty_layers",
        "rule.pairs",
        "rule.controlled",
        "rule.splits",
        "rule.antennae",
        "rule.acute",
        "rule.slivers",
        "rule.smd",
        "rule.smd_to_plane",
        "rule.length",
        "rule.off_centre",
        "rule.rooms",
        "rule.under",
        "rule.route_layers",
        "rule.via_styles",
        "rule.via_counts",
        "rule.via_match",
        "rule.corners",
        "rule.topology",
        "rule.exposed",
        "rule.parallel",
        "rule.via_stubs",
        "rule.creepage",
        "rule.layer_clearance",
        "rule.pins_unconnected",
        "rule.testpoint_style",
        "rule.testpoint_usage",
        "lint.placement",
        "lint.routing",
        "lint.planes",
        "lint.silk",
        "lint.via_near_pad",
        "lint.user",
    ];
    let ran = std::sync::atomic::AtomicUsize::new(0);
    let mut raw: Vec<Finding> = RULES
        .par_iter()
        .zip(NAMES.par_iter())
        .filter(|(_, n)| runs(n))
        .flat_map_iter(|(r, n)| {
            let _s = crate::profile::stage(n);
            ran.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            r(&ctx)
        })
        .collect();
    let ran = ran.into_inner();
    #[cfg(test)]
    RULES_RAN.set(ran);
    debug_assert_eq!(
        ran,
        NAMES.iter().filter(|n| runs(n)).count(),
        "a rule left unrun"
    );
    let merge = crate::profile::stage("check.merge");
    let sorting = crate::profile::stage("check.sort");
    sort(&mut raw);
    drop(sorting);
    let raw: Vec<Arc<Finding>> = raw.into_iter().map(Arc::new).collect();
    let index: Vec<Kept> = raw.iter().map(|f| Kept::of(f)).collect();
    let (raw, index): (Vec<Arc<Finding>>, Vec<Kept>) = match (prev, dirty_set) {
        (Some((old, old_index)), Some(d)) => {
            // The scoped rules' findings that name nothing dirty stand,
            // moved from the last check with what the filter reads of
            // them (plan 1478 addendum 6). The old ones are sorted
            // already, so the two runs merge (ryueda 21.C), as sorting
            // them together would order them.
            debug_assert_eq!(
                old.len(),
                old_index.len(),
                "a raw finding without its entry"
            );
            let dirty = DirtyRefs::new(d);
            let impedance = ctx.impedance.as_ref();
            // A split finding stands when its track wasn't judged again
            // and names nothing dirty (ryueda 25.A).
            let split_judged = ctx.split_tracks.as_ref();
            // The tracks off-centre judges again whole: none of their last
            // findings stands.
            let touched: BTreeSet<String> = off_centre_touched(ctx.conn, d)
                .into_iter()
                .map(|id| format!("{board}:track/{id}"))
                .collect();
            let kept: Vec<RawOne> = old
                .into_iter()
                .zip(old_index)
                .filter(|(f, k)| {
                    (k.keeps(f, &dirty, impedance, d)
                        || kept_split(f, &dirty, split_judged)
                        || (f.code == Code::LintRule
                            && ctx.user.get().is_some_and(|u| u.keeps(&board, f))))
                        && !ctx.read.drops(f)
                        && (touched.is_empty()
                            || f.code != Code::DrcConnectOffCentre
                            || !f.refs.first().is_some_and(|r| touched.contains(r)))
                })
                .map(RawOne)
                .collect();
            let new: Vec<RawOne> = raw.into_iter().zip(index).map(RawOne).collect();
            merge_sorted(new, kept)
                .into_iter()
                .map(|RawOne(x)| x)
                .unzip()
        }
        _ => (raw, index),
    };
    #[cfg(debug_assertions)]
    if dirty_set.is_some() && !ctx.lint.rules().is_empty() {
        let mut whole = super::lint::user_whole(&ctx);
        sort(&mut whole);
        let user = raw.iter().filter(|f| f.code == Code::LintRule);
        debug_assert!(
            user.clone().map(|f| &**f).eq(whole.iter()),
            "what an edit kept of the user rules' findings isn't what the board says:\n{:#?}\nwhole:\n{whole:#?}",
            user.collect::<Vec<_>>(),
        );
    }
    let Merged {
        out,
        lint,
        off,
        truncated,
        findings,
        rounded,
    } = merged(&raw, &rules, &rules.file, &board, given);
    drop(merge);
    let gaps = ctx.pours.made.into_inner().expect("pour gaps");
    let read = Arc::new(super::lint::read::Read {
        served: ctx.served,
        origins: ctx.read.origins.into_inner().unwrap_or_default(),
    });
    let mut notes = super::topology::notes(&shapes, &rules);
    let old = rules.file.severity.contains_key("silk_ref_overlap")
        || rules
            .file
            .waivers
            .values()
            .any(|w| w.code == Code::SilkRefOverlap);
    if old {
        notes.push(
            "silk_ref_overlap is silk_overlap now (ryueda 16.B); the old name is read as it through ryueda 0.4"
                .to_owned(),
        );
    }
    Ok(BoardCheck {
        shapes: shapes.clone(),
        conn,
        preset,
        rules,
        findings,
        incomplete,
        raw,
        index,
        gaps,
        read,
        out,
        lint,
        necks: Default::default(),
        off,
        truncated,
        rounded,
        notes,
        uncapped: Default::default(),
        sums: Default::default(),
    })
}

/// A check's findings from its raw ones, as one rules file judges them.
struct Merged {
    out: Vec<Arc<Finding>>,
    /// Board lint's findings (ryueda 16.H), set apart before severities
    /// and waivers: never DRC's.
    lint: Vec<Arc<Finding>>,
    off: Vec<String>,
    truncated: BTreeMap<String, Truncated>,
    findings: Vec<Finding>,
    rounded: Vec<Arc<Finding>>,
}

/// The raw findings (sorted) folded, given `file`'s severities and
/// waivers, and capped: the tail of every check, and of
/// [`findings_with`].
fn merged(
    raw: &[Arc<Finding>],
    rules: &Rules,
    file: &super::rules::RulesFile,
    board: &str,
    given: Option<Given>,
) -> Merged {
    let uniq = crate::profile::stage("check.unique");
    let (lint, mut out): (Vec<Arc<Finding>>, Vec<Arc<Finding>>) = unique_arcs(raw)
        .into_iter()
        .partition(|f| super::lint::is_lint(f.code));
    // Gaps only an import's rounding made short (#2501): kept in `raw`, so
    // one is back as soon as it no longer holds.
    // Kept apart, never dropped without a word.
    let mut rounded = Vec::new();
    if !rules.rounded.is_empty() {
        (rounded, out) = out
            .into_iter()
            .partition(|f| crate::import::rounded::is_held(&rules.rounded, f));
        // One whose code is off is no finding either way.
        rounded.retain(|f| {
            let code = json!(f.code);
            let set = code.as_str().and_then(|c| file.severity.get(c));
            set != Some(&super::rules::Level::Off)
        });
    }
    drop(uniq);
    let severing = crate::profile::stage("check.severity");
    // The board's severities (ryueda 16.A), before the waivers. A code's
    // order doesn't turn on its severity, so `out` stays sorted; without
    // severities every finding stays the same one.
    let off = if file.severity.is_empty() {
        Vec::new()
    } else {
        let mut v: Vec<Finding> = out.iter().map(|f| (**f).clone()).collect();
        let off = super::rules::apply_severity(&mut v, &file.severity);
        out = v.into_iter().map(Arc::new).collect();
        off
    };
    // Board lint's mandatory rules (ryueda 16.I): after the severities,
    // which can't turn them down, and before the waivers, which can hold
    // them.
    if !rules.lint_mandatory.is_empty() || !rules.lint_must.is_empty() {
        let mut must = super::lint::mandatory(raw, &rules.lint_mandatory, &rules.lint_must, board);
        sort(&mut must);
        out = merge_sorted(out, must.into_iter().map(Arc::new).collect());
    }
    drop(severing);
    let waiving = crate::profile::stage("check.waivers");
    // Waivers judge only the findings they name: those are made again,
    // every other one stays the same finding.
    let named: Vec<usize> = (0..out.len())
        .filter(|&i| file.waivers.contains_key(&out[i].id))
        .collect();
    let mut waived: Vec<Finding> = named.iter().map(|&i| (*out[i]).clone()).collect();
    let mut unused = super::rules::apply_waivers(&mut waived, &file.waivers, board);
    for (i, f) in named.into_iter().zip(waived) {
        out[i] = Arc::new(f);
    }
    sort(&mut unused);
    let mut out = merge_sorted(out, unused.into_iter().map(Arc::new).collect());
    drop(waiving);
    let publishing = crate::profile::stage("check.public");
    // Capped last (#1358): `findings` and `out` stay one list.
    let truncated = cap(&mut out);
    let findings = public(&out, given);
    drop(publishing);
    Merged {
        out,
        lint,
        off,
        truncated,
        findings,
        rounded,
    }
}

/// `c`'s findings as rules `file` judges them on board `board`: `c`'s raw
/// findings with `file`'s severities and waivers (ryueda 23.E: an import update's
/// fork is carried to the plan with the project's waivers, which no rule
/// reads, and the record wants the plan's). The same findings as a check
/// under `file` when `c`'s rules differ from it only in their waivers.
pub fn findings_with(c: &BoardCheck, file: &super::rules::RulesFile, board: &str) -> Vec<Finding> {
    merged(&c.raw, &c.rules, file, board, None).findings
}

/// The findings `out` points at, by value: the last check's, moved, for
/// each it held the same one of (`given`), else copied (ryueda 21.C).
/// Both lists are sorted by [`order`] and the kept findings keep their
/// order, so one walk in step finds them: a last finding before the next
/// one wanted is one the edit dropped (plan 1478 addendum 5).
fn public(out: &[Arc<Finding>], given: Option<Given>) -> Vec<Finding> {
    let Some((was, old)) = given.filter(|(w, o)| w.len() == o.len()) else {
        return out.iter().map(|f| (**f).clone()).collect();
    };
    let mut old = old.into_iter();
    // `old`'s next is `was[next]`.
    let (mut j, mut next) = (0, 0);
    out.iter()
        .map(|f| {
            while j < was.len()
                && !Arc::ptr_eq(&was[j], f)
                && order(&was[j], f) == std::cmp::Ordering::Less
            {
                j += 1;
            }
            if j < was.len() && Arc::ptr_eq(&was[j], f) {
                let mine = old.nth(j - next).expect("as many given as held");
                j += 1;
                next = j;
                debug_assert!(mine == **f, "a given finding isn't the one held");
                mine
            } else {
                (**f).clone()
            }
        })
        .collect()
}

/// The preset and rules a board is checked by: [`check_edit`]'s, and
/// [`via_in_pad_of`]'s, which must judge by the same ones.
fn rules_of(
    p: &Project,
    b: &BoardFiles,
    netlist: &crate::netlist::Netlist,
    occs: &[Occ],
    stackup: &super::stackup::Stackup,
) -> Result<(Arc<Preset>, Rules)> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let preset =
        preset::resolve(p, &file.preset).unwrap_or_else(|| Arc::new(preset::DEFAULT.clone()));
    let rules = Rules::new(
        preset.clone(),
        b.rules.as_ref().and_then(|l| l.item.as_ref().ok()),
        netlist,
    )
    .with_stackup(stackup)
    .with_parts(
        occs,
        &super::rules::part_categories(p, &file.design, netlist),
    );
    Ok((preset, rules))
}

/// A board checked from its files.
pub fn check(p: &Project, b: &BoardFiles) -> Result<BoardCheck> {
    check_shapes(p, b, Arc::new(super::shapes::build(p, b)?))
}

/// The board's `drc_via_in_pad` findings alone, as [`check_shapes`] gives
/// them over the same `shapes` (the same IDs, severities and waivers),
/// without running every other rule (ryueda 23.C: an import's waivers for
/// vias its source never judged; the whole check took 123 s of
/// limesdr-usb's import on cox-worker-1, this rule 2 s).
pub fn via_in_pad_of(p: &Project, b: &BoardFiles, shapes: &BoardShapes) -> Result<Vec<Finding>> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let conn = connect::connect(b.id.as_str(), shapes);
    let (netlist, occs) = occ::occurrences(p, &file.design)?;
    let stackup = super::stackup::on(&p.presets, b, file);
    let (_, rules) = rules_of(p, b, &netlist, &occs, &stackup)?;
    let mut out = via_in_pad(&conn, shapes, &rules, Scope::All);
    sort(&mut out);
    let mut out = unique(out);
    super::rules::apply_severity(&mut out, &rules.file.severity);
    let _unused = super::rules::apply_waivers(&mut out, &rules.file.waivers, b.id.as_str());
    out.retain(|f| f.code == Code::DrcViaInPad);
    Ok(out)
}

/// Which of `drawings`, on copper, would touch another object's copper
/// here or break a clearance, a mask opening's or the edge's (ryueda 27.C:
/// an import's texts drawn otherwise than the source's), without running
/// any other rule. A pour keeps its own clearance from a drawing.
pub(crate) fn crowding(
    p: &Project,
    b: &BoardFiles,
    s: &BoardShapes,
    c: &Connectivity,
    drawings: &BTreeSet<&crate::id::Id>,
) -> Result<BTreeSet<crate::id::Id>> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let (netlist, occs) = occ::occurrences(p, &file.design)?;
    let stackup = super::stackup::on(&p.presets, b, file);
    let (preset, rules) = rules_of(p, b, &netlist, &occs, &stackup)?;
    let mut d = Dirty::default();
    let mut of: BTreeMap<String, &crate::id::Id> = BTreeMap::new();
    let mut out = BTreeSet::new();
    let nets = IslandNets::new(c);
    let bodies = c.copper.bodies();
    for (k, it) in c.copper.items() {
        let Key::Drawing { id, .. } = k else { continue };
        let Some(id) = drawings.iter().copied().find(|x| x.as_str() == id) else {
            continue;
        };
        let touching = bodies.body(k).is_some_and(|body| {
            bodies.near_body(it.layer, body, 1).into_iter().any(|h| {
                !matches!(h.key, Key::Pour { .. } | Key::Drawing { .. })
                    && bodies
                        .body(&h.key)
                        .is_some_and(|x| measure::touches(x, body) != Verdict::No)
            })
        });
        if touching || !nets.on(k).is_empty() {
            out.insert(id.clone());
        }
        let r = c.built.reference(k);
        d.keys.insert(k.clone());
        d.objs.insert(super::shapes::Obj::Drawing(id.clone()));
        d.refs.insert(r.clone());
        of.insert(r, id);
    }
    let scope = Scope::Dirty(&d);
    for f in clearance(c, &rules, scope)
        .into_iter()
        .chain(edges(c, s, &rules, scope))
        .chain(mask_clearance(c, s, &preset, scope))
    {
        out.extend(
            f.refs
                .iter()
                .filter_map(|r| of.get(r).map(|x| (*x).clone())),
        );
    }
    Ok(out)
}

/// [`via_in_pad_of`] from a check of the same shapes, which holds their
/// connectivity and rules already (ryueda 23.E: an import update's
/// carried check), with `file`'s severities and waivers: the check's
/// rules may hold other waivers, which no shape reads.
pub fn via_in_pad_in(c: &BoardCheck, file: &super::rules::RulesFile, board: &str) -> Vec<Finding> {
    let mut out = via_in_pad(&c.conn, &c.shapes, &c.rules, Scope::All);
    sort(&mut out);
    let mut out = unique(out);
    super::rules::apply_severity(&mut out, &file.severity);
    let _unused = super::rules::apply_waivers(&mut out, &file.waivers, board);
    out.retain(|f| f.code == Code::DrcViaInPad);
    out
}

/// The board's findings now, if it checks (its design flattens): those
/// past the cap too ([`BoardCheck::uncapped`]), since every caller holds
/// them as the findings before a write, which its delta is judged from.
pub fn now(session: &mut crate::session::Session, id: &crate::id::Id) -> Option<Found> {
    session.board_check(id).ok().map(|c| c.uncapped())
}

/// The findings a write's answer is a delta from: [`now`], or nothing in
/// a batch's op, whose delta is nothing too (ryueda 15.B: the board's
/// check brought up to date after every op was most of a batch's time).
pub fn before(session: &mut crate::session::Session, id: &crate::id::Id) -> Option<Found> {
    if session.batching {
        return None;
    }
    now(session, id)
}

/// What a write did to the board's findings: those it added, the IDs it
/// removed, and the counts left; `{error}` when the board doesn't check.
pub fn delta(
    session: &mut crate::session::Session,
    id: &crate::id::Id,
    before: Option<Found>,
) -> Value {
    // A batch's op: the end state is checked once (ryueda 15.B).
    if session.batching {
        return Value::Null;
    }
    let after = match session.board_check(id) {
        Ok(c) => c,
        Err(e) => return json!({"error": e}),
    };
    let (mut added, removed) = after.changed_from(before.as_deref().unwrap_or(&[]));
    if !session.brief {
        with_fixes(&after, id.as_str(), &mut added);
    }
    let removed: Vec<&str> = removed.iter().map(String::as_str).collect();
    let whole = super::cmd::readable(session.project(), id);
    delta_json(&after, whole, &added, &removed, session.brief)
}

/// [`delta`]'s answer from the findings a write added and the IDs it
/// removed, `cut` to counts and the first five when the answer is brief
/// (ryueda 21.D: factored out so the guard's deltas build it the same
/// way, without the findings cloned). `whole`: every file of the board can
/// be read, without which an export refuses (#2746).
pub fn delta_json(
    after: &BoardCheck,
    whole: bool,
    added: &[Finding],
    removed: &[&str],
    cut: bool,
) -> Value {
    let mut v = json!({
        "added": added,
        "removed": removed,
        "errors": after.errors(),
        "warnings": after.warnings(),
        "added_errors": added_errors(added),
        "export": if after.errors() > 0 || !whole { "refused" } else { "ok" },
    });
    if let Some(r) = after.import_rounding(&[], 0) {
        v["import_rounding"] = r;
    }
    // ryueda 8.A (#1170): counts and the first five, when asked. By code,
    // every finding the totals count, not only those this write added: a
    // part still unplaced is an error the write didn't add (#1363).
    if cut {
        let mut b = brief(&v);
        b["by_code"] = json!(after.by_code());
        b
    } else {
        v
    }
}

/// The errors among the findings a write added, by code (#2000): a waived
/// one stops nothing, so it isn't counted, as [`BoardCheck::errors`]
/// doesn't.
fn added_errors(added: &[Finding]) -> Value {
    let mut codes = std::collections::BTreeMap::<String, usize>::new();
    for f in added.iter().filter(|f| f.is_error()) {
        *codes
            .entry(json!(f.code).as_str().unwrap_or_default().to_owned())
            .or_default() += 1;
    }
    json!({"count": codes.values().sum::<usize>(), "codes": codes})
}

/// A delta or report cut to counts by code and its first five findings
/// added and removed (ryueda 8.A, #1170); `delta` replaces a delta's
/// `by_code` with the board's counts after the write (#1363). A delta's
/// `error` passes as it is. A report keeps its board and revision, and
/// names `board rules show` for its rules (#1683).
pub fn brief(full: &Value) -> Value {
    if full.get("error").is_some() {
        return full.clone();
    }
    let pick = |l: &Value| -> Value {
        json!(
            l.as_array()
                .map(|a| a
                    .iter()
                    .take(5)
                    .map(|f| {
                        let mut x = json!({
                            "id": f["id"], "code": f["code"], "refs": f["refs"], "message": f["message"],
                        });
                        // ryueda 22.C: what the source carried, said.
                        if !f["from_source"].is_null() {
                            x["from_source"] = f["from_source"].clone();
                        }
                        x
                    })
                    .collect::<Vec<_>>())
                .unwrap_or_default()
        )
    };
    let listed = if full.get("added").is_some() {
        "added"
    } else {
        "findings"
    };
    let mut by_code = std::collections::BTreeMap::<String, u64>::new();
    for f in full[listed].as_array().into_iter().flatten() {
        *by_code
            .entry(f["code"].as_str().unwrap_or("").to_owned())
            .or_default() += 1;
    }
    let mut out =
        json!({"by_code": by_code, "errors": full["errors"], "warnings": full["warnings"]});
    // #2769: a report's list is cut at [`CAP`] of a code, and its own
    // counts aren't.
    if listed == "findings" {
        for k in ["by_code", "truncated"] {
            if let Some(x) = full.get(k) {
                out[k] = x.clone();
            }
        }
    }
    if let Some(w) = full.get("waived") {
        out["waived"] = w.clone();
    }
    // #2501: the total always, and the first five with the findings'.
    if let Some(r) = full.get("import_rounding") {
        let mut r = r.clone();
        if let Some(l) = r["gaps"].as_array_mut()
            && l.len() > 5
        {
            l.truncate(5);
            r["truncated"] = json!(r["count"].as_u64().unwrap_or(0).saturating_sub(5));
        }
        out["import_rounding"] = r;
    }
    let count = |k: &str| json!(full[k].as_array().map_or(0, Vec::len));
    if listed == "added" {
        out["added"] = pick(&full["added"]);
        out["added_count"] = count("added");
        out["removed"] = json!(
            full["removed"]
                .as_array()
                .map(|a| a.iter().take(5).cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        );
        out["removed_count"] = count("removed");
        // #2000: what an export would say, which counts alone don't.
        for k in ["added_errors", "export"] {
            if let Some(x) = full.get(k) {
                out[k] = x.clone();
            }
        }
    } else {
        out["findings"] = pick(&full["findings"]);
        out["findings_count"] = count("findings");
        for k in ["board", "revision"] {
            if let Some(x) = full.get(k) {
                out[k] = x.clone();
            }
        }
        // #1683: a brief report holds counts and first findings, not the
        // rules (`rules`, `board_rules`, `layer_rules`); it says where they
        // are.
        if let Some(b) = full["board"].as_str() {
            let id = b.strip_prefix("board/").unwrap_or(b);
            out["rules_at"] = json!(format!("ryueda board rules show {id}"));
        }
    }
    out
}

/// `check`'s `boards` section: each board's findings and counts, or why
/// it doesn't check (its design's faults are counted where they are).
pub fn section(p: &Project) -> Vec<Value> {
    let near = crate::dreview::has_near(p);
    p.boards
        .iter()
        .map(|(id, b)| match check(p, b) {
            Ok(c) => {
                // ryueda 22.C: what each import's source carried, marked.
                let mut findings = c.findings.clone();
                crate::import::carried::mark(p, id, &mut findings);
                // ryueda 22.F: the checklists' `near` findings measured on
                // this board, the only ones that need a board.
                let near = if near {
                    crate::dreview::near::on_board(p, id, &c)
                } else {
                    Vec::new()
                };
                let near_errors = near
                    .iter()
                    .filter(|f| f.severity == crate::fault::Severity::Error)
                    .count();
                let near_warnings = near.len() - near_errors;
                let mut findings = json!(findings);
                if let Some(list) = findings.as_array_mut() {
                    list.extend(near.iter().map(|f| json!(f)));
                }
                let mut v = json!({
                    "board": format!("board/{id}"),
                    "revision": b.revision,
                    "findings": findings,
                    "errors": c.errors() + near_errors,
                    "warnings": c.warnings() + near_warnings,
                });
                if c.waived() > 0 {
                    v["waived"] = json!(c.waived());
                }
                if let Some(r) = c.import_rounding(&[], CAP) {
                    v["import_rounding"] = r;
                }
                // #2769: what the cap left out of `findings`.
                if !c.truncated.is_empty() {
                    v["truncated"] = json!(c.cut());
                }
                // ryueda 16.H: its lint, counted at the severities
                // `lint.json` gives.
                let l =
                    super::lint::lint(&c, &super::lint::prefs(p, b), &super::lint::Regions::of(&c));
                let (errors, warnings) = l.counts();
                v["lint"] = json!({"score": l.score.value, "errors": errors,
                    "warnings": warnings, "findings": l.findings, "notes": l.notes});
                v
            }
            Err(e) => json!({"board": format!("board/{id}"), "error": e}),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_holes_need_is_its_kinds_floor_raised_by_a_hole_rule() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let check = super::check(&p, &p.boards[&id]).unwrap();
        let rules = &check.rules;
        let floor = rules.preset.hole_clearance(super::HoleKind::Pth, false);
        let n = super::hole_need(rules, super::HoleKind::Pth, false, &[]);
        assert_eq!(n.value, floor);
        let j = super::clearance_json(&n);
        assert_eq!(j["source"], "preset", "{j}");
        assert_eq!(j["id"], serde_json::json!(rules.preset.name), "{j}");
        assert_eq!(j["value_nm"], floor, "{j}");
    }

    /// A ring that turns back on itself along a line passes the bends'
    /// test, but dropping its straight bends would leave a ring its edges
    /// don't bound: the shortcut leaves such rings to the boolean
    /// (ryueda 16.D's review: the first ring's point is outside, at
    /// winding 0, and the halving alone said it was in).
    #[test]
    fn a_ring_that_turns_back_on_itself_is_left_to_the_boolean() {
        use ryu_board::geom::Point;
        let ring = |pts: &[(i64, i64)]| {
            vec![(
                Polarity::Positive,
                poly::Rings {
                    rings: vec![pts.iter().map(|&(x, y)| Point::new(x, y)).collect()],
                    bound: 0,
                },
            )]
        };
        let spike = ring(&[(4, 5), (-5, 5), (-5, -5), (-2, 1), (-5, 1), (2, 1)]);
        assert!(!strictly_in_convex(&ring(&[(-3, -2)]), &spike));
        // A slit into a square, and a repeated corner.
        let slit = ring(&[(0, 0), (10, 0), (10, 10), (5, 10), (5, 4), (5, 10), (0, 10)]);
        assert!(!strictly_in_convex(&ring(&[(2, 2)]), &slit));
        let twice = ring(&[(0, 0), (10, 0), (10, 0), (10, 10), (0, 10)]);
        assert!(!strictly_in_convex(&ring(&[(2, 2)]), &twice));
        // A straight run's middle point still takes the shortcut.
        let run = ring(&[(0, 0), (5, 0), (10, 0), (10, 10), (0, 10)]);
        assert!(strictly_in_convex(&ring(&[(2, 2)]), &run));
    }

    /// The convex shortcut says `true` only where the boolean does, over
    /// discs swept across sharp, rounded and L-shaped pads: inside, on an
    /// edge, across it and outside (ryueda 16.D).
    #[test]
    fn a_disc_is_in_its_pad_by_the_shortcut_only_where_the_boolean_says_so() {
        use ryu_board::geom::{Point, Region};
        use ryu_board::shape::{circle, polygon, rect};
        use ryu_board::symbol::{CornerSet, Corners};
        let shape = |c| Shape::regions(Polarity::Positive, [Region::solid(c)]);
        let rounded = Corners {
            round: 100 * UM,
            rounded: CornerSet::ALL,
            ..Corners::SHARP
        };
        let pads = [
            shape(rect(0, 0, 600 * UM, 400 * UM, &Corners::SHARP).unwrap()),
            shape(rect(0, 0, 600 * UM, 400 * UM, &rounded).unwrap()),
            shape(circle(Point::new(300 * UM, 200 * UM), 250 * UM).unwrap()),
            shape(
                polygon(&[
                    Point::new(0, 0),
                    Point::new(600 * UM, 0),
                    Point::new(600 * UM, 200 * UM),
                    Point::new(200 * UM, 200 * UM),
                    Point::new(200 * UM, 400 * UM),
                    Point::new(0, 400 * UM),
                ])
                .unwrap(),
            ),
        ];
        let opts = FlattenOptions::new(FLAT);
        let flat = |s: &Shape| poly::merge_layer(&poly::flatten_shape(s, &opts), &[]);
        let (mut fast, mut cases) = (0, 0);
        for pad in &pads {
            for x in (-100..=700).step_by(25) {
                for y in (-100..=500).step_by(25) {
                    for r in [50 * UM, 100 * UM] {
                        let disc = shape(circle(Point::new(x * UM, y * UM), r).unwrap());
                        let boolean = poly::covers(&flat(pad), &flat(&disc)) == Verdict::Yes;
                        let short = strictly_in_convex(
                            &poly::flatten_shape(&disc, &opts),
                            &poly::flatten_shape(pad, &opts),
                        );
                        assert!(!short || boolean, "({x}, {y}) r {r}: the shortcut says in");
                        assert_eq!(disc_in_pad(&disc, pad), boolean, "({x}, {y}) r {r}");
                        fast += short as usize;
                        cases += boolean as usize;
                    }
                }
            }
        }
        // The shortcut takes most of the discs that are in: all but those
        // touching an edge, and those in the L, which isn't convex.
        assert!(fast > cases / 2, "{fast} of {cases}");
    }

    #[test]
    fn a_part_scoped_clearance_judges_that_parts_pairs_alone() {
        use serde_json::json;
        // Two SMD pads of U1 and of R1, each with a track of another net
        // 120 µm away: over the preset's 100 µm, under a U1 rule of 150 µm.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "r1",
                "1",
                (15 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .track(
                "tu",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[(4 * MM, 5 * MM + 520 * UM), (6 * MM, 5 * MM + 520 * UM)],
            )
            .track(
                "tr",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[(14 * MM, 5 * MM + 520 * UM), (16 * MM, 5 * MM + 520 * UM)],
            );
        let conn = connect::connect("b", &s);
        let f: super::super::rules::RulesFile = serde_json::from_value(json!({
            "scoped": {"u1": {"priority": 1, "scope": {"part": "U1"}, "set": {"clearance_nm": 150000}}}
        }))
        .unwrap();
        let mut rules = rules_with(f, &[]);
        rules.parts.insert(
            "u1".into(),
            super::super::rules::PartFacts {
                refdes: Some("U1".into()),
                footprint: None,
                category: None,
                classes: vec![],
                pitch_nm: None,
            },
        );
        rules.parts.insert(
            "r1".into(),
            super::super::rules::PartFacts {
                refdes: Some("R1".into()),
                footprint: None,
                category: None,
                classes: vec![],
                pitch_nm: None,
            },
        );
        let found = clearance(&conn, &rules, Scope::All);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].refs.iter().any(|r| r.contains("u1")), "{found:#?}");
        assert_eq!(found[0].details["rule"], "rule:u1");
        assert_eq!(found[0].details["rule_kind"], "clearance");
    }

    /// `details.rule_kind` goes wherever `details.rule` does (plan 1368
    /// Task 8): a board default sets both on width and edge findings, as
    /// on clearance ones, though no rule is scoped; with no rule of that
    /// kind neither is set.
    #[test]
    fn rule_kind_goes_wherever_rule_does() {
        use serde_json::json;
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            150 * UM,
            &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
        );
        s.smd(
            "r1",
            "1",
            (300 * UM + 100 * UM, 5 * MM),
            (600 * UM, 600 * UM),
            None,
        );
        let c = connect::connect("b", &s);
        let f: super::super::rules::RulesFile = serde_json::from_value(json!({
            "defaults": {"track_width_nm": 200000, "edge_clearance_nm": 300000}
        }))
        .unwrap();
        let rules = rules_with(f, &[]);
        assert!(!rules.by_subject());
        let w = widths(&s, "b", &rules, Scope::All);
        assert_eq!(codes(&w), [Code::DrcTrackWidth], "{w:?}");
        assert_eq!(w[0].details["rule"], "board");
        assert_eq!(w[0].details["rule_kind"], "track_width");
        let e = edges(&c, &s, &rules, Scope::All);
        assert!(!e.is_empty(), "{e:?}");
        for x in &e {
            assert_eq!(x.details["rule"], "board", "{x:?}");
            assert_eq!(x.details["rule_kind"], "edge_clearance", "{x:?}");
        }
        // No width or edge rule: the preset's limits, neither key.
        let plain = Rules::plain(&preset::JLC_2L);
        let mut thin = board(20 * MM, 10 * MM);
        thin.track(
            "t1",
            "a",
            CopperLayer::Top,
            50 * UM,
            &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
        );
        let w = widths(&thin, "b", &plain, Scope::All);
        assert_eq!(codes(&w), [Code::DrcTrackWidth], "{w:?}");
        assert!(w[0].details.get("rule").is_none() && w[0].details.get("rule_kind").is_none());
        let e = edges(&c, &s, &plain, Scope::All);
        assert!(!e.is_empty(), "{e:?}");
        assert!(
            e.iter()
                .all(|x| x.details.get("rule").is_none() && x.details.get("rule_kind").is_none())
        );
    }

    #[test]
    fn a_layer_scoped_width_judges_that_layers_tracks_alone() {
        use serde_json::json;
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            150 * UM,
            &[(2 * MM, 2 * MM), (8 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "a",
            CopperLayer::Bottom,
            150 * UM,
            &[(2 * MM, 6 * MM), (8 * MM, 6 * MM)],
        );
        let f: super::super::rules::RulesFile = serde_json::from_value(json!({
            "scoped": {"top": {"priority": 1, "scope": {"layer": ["top"]}, "set": {"track_width_nm": 200000}}}
        }))
        .unwrap();
        let rules = rules_with(f, &[]);
        let found = widths(&s, "b", &rules, Scope::All);
        assert_eq!(
            found.iter().map(|f| f.refs[0].as_str()).collect::<Vec<_>>(),
            ["b:track/t1"]
        );
        assert_eq!(found[0].details["rule"], "rule:top");
    }

    #[test]
    fn a_severity_turns_a_code_down_or_off() {
        use serde_json::json;
        let mut f = vec![
            finding(
                Code::DrcKeepout,
                Severity::Error,
                "b",
                vec!["b:a".into()],
                "k".into(),
                json!({}),
            ),
            finding(
                Code::SilkRefOverlap,
                Severity::Warning,
                "b",
                vec!["b:x".into(), "b:y".into()],
                "s".into(),
                json!({}),
            ),
            finding(
                Code::DrcClearance,
                Severity::Error,
                "b",
                vec!["b:p".into(), "b:q".into()],
                "c".into(),
                json!({}),
            ),
        ];
        let sev: std::collections::BTreeMap<String, super::super::rules::Level> = [
            (
                "drc_keepout".to_owned(),
                super::super::rules::Level::Warning,
            ),
            (
                "silk_ref_overlap".to_owned(),
                super::super::rules::Level::Off,
            ),
        ]
        .into();
        let off = super::super::rules::apply_severity(&mut f, &sev);
        assert_eq!(off, ["silk_ref_overlap"]);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].severity, Severity::Warning);
        assert!(!f[0].is_error());
        assert_eq!(f[1].code, Code::DrcClearance);
    }

    use super::*;
    /// ryueda 16.B (#1567's note): a same-net via near, not on, its pad's
    /// opening is judged; a track into its own pad isn't; an untented via's
    /// opening is judged against another net's track; a pad with no opening
    /// of its own is copper under the mask.
    #[test]
    fn mask_clearance_judges_every_item_against_every_opening_of_either_net() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd(
            "c1",
            "1",
            (3 * MM, 5 * MM),
            (600 * UM, 600 * UM),
            Some("gnd"),
        )
        // 50 µm off c1/1's opening, same net, not touching it.
        .via(
            "near",
            "gnd",
            (3 * MM + 300 * UM + 50 * UM + 300 * UM, 5 * MM),
            300 * UM,
            600 * UM,
        )
        // Into c1/1: its own connection.
        .track(
            "into",
            "gnd",
            CopperLayer::Top,
            200 * UM,
            &[(3 * MM, 5 * MM), (3 * MM, 8 * MM)],
        )
        .via("open", "sig", (12 * MM, 5 * MM), 300 * UM, 600 * UM)
        // 50 µm off the untented via's opening.
        .track(
            "by",
            "other",
            CopperLayer::Top,
            200 * UM,
            &[
                (12 * MM + 300 * UM + 150 * UM, 3 * MM),
                (12 * MM + 300 * UM + 150 * UM, 7 * MM),
            ],
        );
        // The via `open` untented: its opening on both sides, as shapes draws it.
        let v = s.vias.iter().position(|v| v.id.as_str() == "open").unwrap();
        s.vias[v].mask = crate::board::rules::ViaMask::Untented;
        for layer in ["mask.top", "mask.bottom"] {
            s.layers.entry(layer.into()).or_default().push((
                "b:via/open".into(),
                crate::board::shapes::disc(ryu_board::geom::Point::new(12 * MM, 5 * MM), 600 * UM)
                    .into(),
            ));
        }
        let c = connect::connect("b", &s);
        let f = mask_clearance(&c, &s, &preset::JLC_2L, Scope::All);
        let mut refs: Vec<Vec<String>> = f.iter().map(|x| x.refs.clone()).collect();
        refs.sort();
        assert_eq!(
            refs,
            [
                vec!["b:c1/1".to_owned(), "b:via/near".to_owned()],
                vec!["b:track/by".to_owned(), "b:via/open".to_owned()],
            ],
            "{f:#?}"
        );
    }

    /// #2339: copper on the opening's own island is one conductor with its
    /// pad, so solder across the gap joins nothing new: a track leaving the
    /// pad and coming back 50 µm past its opening isn't judged. The same
    /// copper cut off the pad is another island of the net, and is.
    #[test]
    fn mask_clearance_judges_another_island_of_the_net_and_not_the_openings_own() {
        let x = 3 * MM + 300 * UM + 50 * UM + 100 * UM;
        let found = |joined: bool| {
            let mut s = board(20 * MM, 10 * MM);
            s.smd(
                "c1",
                "1",
                (3 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("gnd"),
            )
            .track(
                "back",
                "gnd",
                CopperLayer::Top,
                200 * UM,
                &[(x, 8 * MM), (x, 3 * MM)],
            );
            if joined {
                s.track(
                    "out",
                    "gnd",
                    CopperLayer::Top,
                    200 * UM,
                    &[(3 * MM, 5 * MM), (3 * MM, 8 * MM), (x, 8 * MM)],
                );
            }
            let c = connect::connect("b", &s);
            // An edit of the pad says what the whole check does.
            let d = dirty_named(&c, &["b:c1/1"]);
            let whole = mask_clearance(&c, &s, &preset::JLC_2L, Scope::All);
            let edit = mask_clearance(&c, &s, &preset::JLC_2L, Scope::Dirty(&d));
            assert_eq!(whole, edit);
            whole
        };
        assert!(found(true).is_empty(), "{:#?}", found(true));
        let f = found(false);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].refs, ["b:c1/1", "b:track/back"]);
        assert_eq!(f[0].details["distance_nm"], 50_000);
    }

    /// #2339: a via joined to its SMD pad and not touching it is judged,
    /// since solder wicks into its hole: 60 µm off, where the same-net rule
    /// says so too, and at 0 µm from the opening on a preset with no mask
    /// bridge (an Altium import's may have none), where nothing else does.
    #[test]
    fn a_via_joined_to_its_pad_and_by_its_opening_is_always_an_error() {
        let found = |margin: i64, gap: i64, preset: &preset::Preset| {
            let at = (3 * MM + 300 * UM + gap + 300 * UM, 5 * MM);
            let mut s = board(20 * MM, 10 * MM);
            s.smd(
                "c1",
                "1",
                (3 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("gnd"),
            )
            .via("near", "gnd", at, 300 * UM, 600 * UM)
            .track(
                "leg",
                "gnd",
                CopperLayer::Top,
                200 * UM,
                &[(3 * MM, 5 * MM), at],
            );
            s.pads[0].mask[0] = Some(std::sync::Arc::new(crate::board::testing::rect(
                ryu_board::geom::Point::new(3 * MM, 5 * MM),
                600 * UM + 2 * margin,
                600 * UM + 2 * margin,
            )));
            let c = connect::connect("b", &s);
            let mask = mask_clearance(&c, &s, preset, Scope::All);
            let near = same_net(&c, &Rules::plain(preset), Scope::All);
            (mask, near)
        };
        let (mask, near) = found(0, 60 * UM, &preset::JLC_2L);
        assert_eq!(codes(&mask), [Code::DrcMaskClearance], "{mask:#?}");
        assert_eq!(codes(&near), [Code::DrcSameNetSpacing], "{near:#?}");
        assert!(mask[0].is_error() && near[0].is_error());
        assert_eq!(near[0].details["distance_nm"], 60_000);

        let bare = preset::Preset {
            mask_bridge_nm: 0,
            ..preset::JLC_2L
        };
        let (mask, near) = found(50 * UM, 50 * UM, &bare);
        assert!(near.is_empty(), "{near:#?}");
        assert_eq!(codes(&mask), [Code::DrcMaskClearance], "{mask:#?}");
        assert!(mask[0].is_error());
        assert_eq!(mask[0].refs, ["b:c1/1", "b:via/near"]);
        assert_eq!(mask[0].details["distance_nm"], 0);
    }

    /// #2339: a plated hole's pad under mask (a thermal hole a footprint
    /// draws as a pad) is judged as a via is, beside the opening of a pad
    /// it is joined to: 57 of them on two pinned Altium boards.
    #[test]
    fn a_covered_plated_hole_by_the_opening_it_is_joined_to_is_an_error() {
        let found = |tented: bool| {
            let mut s = board(20 * MM, 10 * MM);
            let at = (3 * MM + 300 * UM + 60 * UM + 400 * UM, 5 * MM);
            s.smd(
                "c1",
                "1",
                (3 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("gnd"),
            )
            .through("c1", "1@p2", at, 800 * UM, 400 * UM, Some("gnd"))
            .track(
                "leg",
                "gnd",
                CopperLayer::Top,
                200 * UM,
                &[(3 * MM, 5 * MM), at],
            );
            if tented {
                s.pads[1].mask = [None, None];
            }
            let c = connect::connect("b", &s);
            mask_clearance(&c, &s, &preset::JLC_2L, Scope::All)
        };
        let f = found(true);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].refs, ["b:c1/1", "b:c1/1@p2"]);
        assert_eq!(f[0].details["distance_nm"], 60_000);
        // With its own opening it is soldered itself: the sliver rule's.
        assert!(found(false).is_empty());
    }

    /// ryueda 25.B: a track 50 µm off a plated hole's opening is judged,
    /// and off a tented one's ring isn't: it has no opening.
    #[test]
    fn a_tented_holes_ring_has_no_opening_to_clear() {
        let found = |tented: bool| {
            let mut s = board(20 * MM, 10 * MM);
            let at = (12 * MM, 5 * MM);
            if tented {
                s.tented_hole("h", at, 300 * UM, 600 * UM);
            } else {
                s.plated_hole("h", at, 300 * UM, 600 * UM, None);
            }
            let x = 12 * MM + 300 * UM + 150 * UM;
            s.track(
                "by",
                "other",
                CopperLayer::Top,
                200 * UM,
                &[(x, 3 * MM), (x, 7 * MM)],
            );
            let c = connect::connect("b", &s);
            mask_clearance(&c, &s, &preset::JLC_2L, Scope::All)
        };
        let f = found(false);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].refs, ["b:hole/h", "b:track/by"]);
        assert!(found(true).is_empty());
    }

    /// ryueda 16.D: a regional finding (an antenna, a sliver) stands
    /// while nothing it names is dirty and its place lies beyond every
    /// mark of the edit, grown by its reach.
    #[test]
    fn a_regional_finding_stands_only_away_from_the_marks() {
        use ryu_board::geom::{Point, Rect};
        let f = finding(
            Code::CopperAntenna,
            Severity::Warning,
            "b",
            vec!["b:track/t1".into()],
            "x".into(),
            serde_json::json!({"at": [5_000_000, 5_000_000], "net": "a", "length_nm": 1, "reach_nm": 100_000}),
        );
        let k = Kept::of(&f);
        let mut d = Dirty::default();
        d.marks.push(Rect::new(
            Point::new(0, 0),
            Point::new(1_000_000, 1_000_000),
        ));
        assert!(
            k.keeps(&f, &DirtyRefs::new(&d), None, &d),
            "far from the mark"
        );
        // A mark 50 µm off, within its 100 µm reach: judged again.
        d.marks.push(Rect::new(
            Point::new(4_800_000, 4_800_000),
            Point::new(4_950_000, 4_950_000),
        ));
        assert!(
            !k.keeps(&f, &DirtyRefs::new(&d), None, &d),
            "within its reach"
        );
        // Its own track dirty, far from any mark: judged again.
        let mut d = Dirty::default();
        d.refs.insert("b:track/t1".into());
        assert!(
            !k.keeps(&f, &DirtyRefs::new(&d), None, &d),
            "its track dirty"
        );
        // A finding with no place is never kept.
        let g = finding(
            Code::CopperSliver,
            Severity::Warning,
            "b",
            vec!["b:track/t2".into()],
            "x".into(),
            serde_json::json!({}),
        );
        let d = Dirty::default();
        assert!(!Kept::of(&g).keeps(&g, &DirtyRefs::new(&d), None, &d));
    }

    /// ryueda 16.D: a pad's subject carries its part's category, from
    /// its library component (the fixture has no capacitor: R1's prefix).
    #[test]
    fn a_parts_category_is_its_subjects() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let c = check(&p, &p.boards[&id]).unwrap();
        let (occ, _) = c
            .rules
            .parts
            .iter()
            .find(|(_, f)| f.refdes.as_deref() == Some("R1"))
            .expect("R1");
        let pad = Key::Pad {
            occ: occ.clone(),
            pad: "1".into(),
            layer: 0,
        };
        let s = subject_of(&c.conn, &c.rules, &pad, 0);
        assert_eq!(s.category, Some("resistor"));
    }

    #[test]
    fn a_track_added_dirties_it_its_island_and_nothing_else() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let mut live = crate::board::live::Live::build(&p, &p.boards[&id]).unwrap();
        let net = crate::board::shapes::tests::a_net(&p);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[2000000,1000000]],"width_nm":250000}}"#
        );
        let (_d2, p2, _) =
            crate::board::shapes::tests::placed_with(&[("boards/b/tracks/t9.json".into(), track)]);
        live.update(&p2, &p2.boards[&id]).unwrap();
        let d = live.dirty.as_ref().unwrap();
        assert!(d.keys.contains(&Key::Track("t9".into())), "{d:?}");
        assert!(d.refs.contains("b:track/t9"), "{d:?}");
        assert!(d.objs.contains(&crate::board::shapes::Obj::Track(
            crate::id::Id::parse("t9", "track").unwrap()
        )));
        // A pad the new track doesn't reach isn't dirty.
        let far = live
            .check()
            .shapes
            .pads
            .iter()
            .max_by_key(|x| x.at.x)
            .unwrap();
        assert!(!d.refs.contains(&far.reference), "{d:?}");
    }
    use crate::board::file::CopperLayer;
    use crate::board::preset;
    use crate::board::testing::{MM, UM, board};
    /// ryueda 16.B: each pad's openings judged alone, from their changes.
    #[test]
    fn openings_smaller_than_the_pad_or_paste_past_it_or_forbidden_are_found() {
        use crate::board::opening::Change;
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (500 * UM, 500 * UM), Some("a"))
            .smd("r2", "1", (6 * MM, 5 * MM), (500 * UM, 500 * UM), Some("a"))
            .smd(
                "j9",
                "1",
                (10 * MM, 5 * MM),
                (500 * UM, 500 * UM),
                Some("a"),
            )
            .smd(
                "r3",
                "1",
                (14 * MM, 5 * MM),
                (500 * UM, 500 * UM),
                Some("a"),
            );
        let ch = |nm: i64, src: &str| {
            Some(Change {
                change_nm: nm,
                source: src.into(),
            })
        };
        s.pads[0].openings.mask[0] = ch(-10_000, "rule:tight");
        s.pads[1].openings.paste[0] = ch(30_000, "footprint");
        s.pads[2].openings.paste[0] = ch(0, "preset:jlc-2l");
        s.pads[2].openings.paste_forbidden = true;
        s.pads[3].openings.paste[0] = ch(-20_000, "preset:jlc-2l");
        let f = pad_openings(&s, "b", Scope::All);
        let got: Vec<(Code, &str)> = f.iter().map(|x| (x.code, x.refs[0].as_str())).collect();
        assert_eq!(
            got,
            [
                (Code::DrcMaskOnPad, "b:r1/1"),
                (Code::DrcPasteOffPad, "b:r2/1"),
                (Code::DrcPasteForbidden, "b:j9/1"),
            ],
            "{f:#?}"
        );
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].details["change_nm"], -10_000);
        assert_eq!(f[0].details["rule"], "rule:tight");
        assert_eq!(f[2].severity, Severity::Error);
        assert!(
            f[2].details["fix"]
                .as_str()
                .unwrap()
                .contains("paste.none=true")
        );
    }

    /// ryueda 16.B's departure (coxswain, Task 25): a footprint's own art
    /// too near its own openings is a warning, `own_art` said; the
    /// fabricator clips it, harmlessly (KiCad's stock 0402 draws its silk
    /// 0.1 mm off its pads). Its designator there, or its art over another
    /// part's opening, is still an error.
    /// An import's record finds its own-art warnings by ID like any
    /// other (16.B): `is_finding_id` knows both forms, and only
    /// `silk_over_pad` has the second.
    #[test]
    fn an_own_art_id_is_its_findings_id() {
        let refs = vec!["b:TP1".to_owned(), "b:TP1/1".to_owned()];
        let own = own_art_id(Code::SilkOverPad, "b", &refs);
        assert_ne!(own, finding_id(Code::SilkOverPad, "b", &refs));
        assert!(is_finding_id(&own, Code::SilkOverPad, "b", &refs));
        let plain = finding_id(Code::SilkOverPad, "b", &refs);
        assert!(is_finding_id(&plain, Code::SilkOverPad, "b", &refs));
        let via = own_art_id(Code::SilkOverVia, "b", &refs);
        assert!(!is_finding_id(&via, Code::SilkOverVia, "b", &refs));
        assert!(!is_finding_id(&own, Code::SilkOverPad, "c", &refs));
    }

    #[test]
    fn a_footprints_own_art_by_its_own_pad_is_a_warning() {
        let mut s = board(30 * MM, 10 * MM);
        // R1's art 0.1 mm off its own pad; R2's art over R3's pad; R4's
        // designator 0.1 mm off its own pad.
        s.smd("R1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .silk(
                "b:R1",
                (5 * MM, 5 * MM + 300 * UM + 100 * UM + 50 * UM),
                (MM, 100 * UM),
                "silk.top",
            )
            .smd(
                "R3",
                "1",
                (12 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .silk("b:R2", (12 * MM, 5 * MM), (MM, 100 * UM), "silk.top")
            .smd(
                "R4",
                "1",
                (20 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .designator(
                "R4",
                (20 * MM, 5 * MM + 300 * UM + 100 * UM + 500 * UM),
                "silk.top",
            );
        let rules = Rules::plain(&preset::JLC_2L);
        let f = silk_over(&s, "b", &rules, Scope::All);
        let by = |o: &str| {
            f.iter()
                .find(|x| x.code == Code::SilkOverPad && x.refs.contains(&o.to_owned()))
                .unwrap_or_else(|| panic!("{o}: {f:#?}"))
        };
        let own = by("b:R1");
        assert_eq!(own.severity, Severity::Warning, "{own:#?}");
        assert_eq!(own.details["own_art"], true);
        assert_eq!(own.details["designator"], false);
        assert_eq!(own.details["rule_nm"], 150_000);
        let other = by("b:R2");
        assert_eq!(other.severity, Severity::Error, "{other:#?}");
        assert!(other.details.get("own_art").is_none());
        let des = by("b:R4");
        assert_eq!(des.severity, Severity::Error, "{des:#?}");
        assert!(des.details.get("own_art").is_none());
        // Its designator on its own pad too: both said, each its own id,
        // so the guard sees the designator's error as new.
        s.designator(
            "R1",
            (5 * MM, 5 * MM + 300 * UM + 100 * UM + 500 * UM),
            "silk.top",
        );
        let f = silk_over(&s, "b", &rules, Scope::All);
        let r1: Vec<&Finding> = f
            .iter()
            .filter(|x| x.code == Code::SilkOverPad && x.refs.contains(&"b:R1".to_owned()))
            .collect();
        assert_eq!(r1.len(), 2, "{r1:#?}");
        assert_ne!(r1[0].id, r1[1].id);
        let sev: BTreeSet<bool> = r1.iter().map(|x| x.is_error()).collect();
        assert_eq!(sev.len(), 2, "an error and a warning: {r1:#?}");
    }

    /// ryueda 16.B: silk on or near an opening is clipped; over a tented via
    /// it prints unevenly.
    #[test]
    fn silk_over_openings_is_an_error_and_over_tented_vias_a_warning() {
        use crate::board::rules::ViaMask;
        let mut s = board(30 * MM, 10 * MM);
        // R1's designator 0.1 mm from its own pad's opening: under JLC's
        // 0.15 mm. R2's 1 mm away: clear. R3's art over a tented via.
        s.smd("R1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .designator(
                "R1",
                (5 * MM, 5 * MM + 300 * UM + 100 * UM + 500 * UM),
                "silk.top",
            )
            .smd(
                "R2",
                "1",
                (12 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .designator(
                "R2",
                (12 * MM, 5 * MM + 300 * UM + MM + 500 * UM),
                "silk.top",
            )
            .via("v1", "a", (20 * MM, 5 * MM), 300 * UM, 600 * UM)
            .silk("b:R3", (20 * MM, 5 * MM), (200 * UM, 2 * MM), "silk.top");
        let rules = Rules::plain(&preset::JLC_2L);
        let f = silk_over(&s, "b", &rules, Scope::All);
        let got: Vec<(Code, Vec<String>)> = f.iter().map(|x| (x.code, x.refs.clone())).collect();
        assert_eq!(got.len(), 2, "{f:#?}");
        assert!(
            got.contains(&(Code::SilkOverPad, vec!["b:R1".into(), "b:R1/1".into()])),
            "{f:#?}"
        );
        assert!(
            got.contains(&(Code::SilkOverVia, vec!["b:R3".into(), "b:via/v1".into()])),
            "{f:#?}"
        );
        let pad = f.iter().find(|x| x.code == Code::SilkOverPad).unwrap();
        assert_eq!(pad.severity, Severity::Error);
        assert_eq!(pad.details["rule_nm"], 150_000);
        assert_eq!(pad.details["rule"], "preset:jlc-2l");
        assert_eq!(pad.details["designator"], true);
        assert_eq!(pad.details["layer"], "silk.top");
        let via = f.iter().find(|x| x.code == Code::SilkOverVia).unwrap();
        assert_eq!(via.severity, Severity::Warning);
        // Untented, the via is an opening: silk_over_pad's, not this one.
        s.vias.last_mut().unwrap().mask = ViaMask::Untented;
        let mut s2 = s.clone();
        s2.layers.entry("mask.top".into()).or_default().push((
            "b:via/v1".into(),
            crate::board::testing::rect(
                ryu_board::geom::Point::new(20 * MM, 5 * MM),
                600 * UM,
                600 * UM,
            )
            .into(),
        ));
        let f = silk_over(&s2, "b", &rules, Scope::All);
        assert!(
            f.iter()
                .any(|x| x.code == Code::SilkOverPad && x.refs.contains(&"b:via/v1".to_owned())),
            "{f:#?}"
        );
        assert!(!f.iter().any(|x| x.code == Code::SilkOverVia), "{f:#?}");
    }

    /// ryueda 16.B: mask between two openings narrower than the sliver,
    /// and wider than nothing, is an error; touching openings are one.
    #[test]
    fn mask_between_openings_narrower_than_the_sliver_is_an_error() {
        let mut s = board(20 * MM, 10 * MM);
        // u1's pads 80 µm apart edge to edge; u2's 150 µm; u3's touching.
        s.smd("u1", "1", (2 * MM, 5 * MM), (500 * UM, 800 * UM), Some("a"))
            .smd(
                "u1",
                "2",
                (2 * MM + 580 * UM, 5 * MM),
                (500 * UM, 800 * UM),
                Some("b"),
            )
            .smd("u2", "1", (8 * MM, 5 * MM), (500 * UM, 800 * UM), Some("a"))
            .smd(
                "u2",
                "2",
                (8 * MM + 650 * UM, 5 * MM),
                (500 * UM, 800 * UM),
                Some("b"),
            )
            .smd(
                "u3",
                "1",
                (14 * MM, 5 * MM),
                (500 * UM, 800 * UM),
                Some("a"),
            )
            .smd(
                "u3",
                "2",
                (14 * MM + 500 * UM, 5 * MM),
                (500 * UM, 800 * UM),
                Some("a"),
            );
        let rules = Rules::plain(&preset::JLC_2L);
        let f = mask_slivers(&s, "b", &rules, Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::DrcMaskSliver);
        assert_eq!(f[0].severity, Severity::Error);
        assert_eq!(f[0].refs, ["b:u1/1", "b:u1/2"]);
        assert_eq!(f[0].details["width_nm"], 80_000);
        assert_eq!(f[0].details["rule_nm"], 100_000);
        assert_eq!(f[0].details["rule"], "preset:jlc-2l");
        assert_eq!(f[0].details["layer"], "mask.top");
        // A scoped rule asks 0.2 mm of u2: now it is one too.
        let file: crate::board::rules::RulesFile = serde_json::from_str(
            r#"{"scoped":{"u2":{"priority":1,"scope":{"part":"u2"},"set":{"mask_sliver_min_nm":200000}}}}"#,
        )
        .unwrap();
        let mut rules = rules_with(file, &[]);
        rules.parts.insert(
            "u2".into(),
            crate::board::rules::PartFacts {
                refdes: Some("u2".into()),
                footprint: None,
                category: None,
                classes: vec![],
                pitch_nm: None,
            },
        );
        let f = mask_slivers(&s, "b", &rules, Scope::All);
        assert_eq!(f.len(), 2, "{f:#?}");
        // Waived with a limit, a narrower web exceeds it.
        let u1 = f.iter().find(|x| x.refs[0] == "b:u1/1").unwrap();
        assert_eq!(
            crate::board::rules::measurement(Code::DrcMaskSliver, &u1.details),
            Some((80_000, false))
        );
    }

    /// #1475: a via and its stub lying inside their own pad touch it,
    /// proved, never "within 77 nm of touching".
    #[test]
    fn a_via_and_its_stub_inside_their_pad_join_it() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (560 * UM, 620 * UM), Some("a"))
            .via("v1", "a", (5 * MM, 5 * MM - 20 * UM), 300 * UM, 600 * UM)
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                250 * UM,
                &[(5 * MM, 5 * MM - 20 * UM), (5 * MM, 5 * MM)],
            );
        let c = connect::connect("b", &s);
        let found = copper(&c, false);
        assert!(
            found.iter().all(|f| f.code != Code::CopperContactUncertain),
            "{found:?}"
        );
        // The stub shares the pad's island, so the pad's own mask opening
        // isn't another island's (the route refused by it, #1475).
        let mask = mask_clearance(&c, &s, &preset::JLC_2L, Scope::All);
        assert!(mask.is_empty(), "{mask:?}");
    }

    /// #1475: a via in a surface pad of its own net is an error unless the
    /// preset fills vias; another net's pad is clearance's.
    #[test]
    fn a_via_in_a_surface_pad_of_its_net_is_an_error_without_via_in_pad() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (800 * UM, 950 * UM), Some("a"))
            .via("v1", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .via("v2", "a", (12 * MM, 5 * MM), 300 * UM, 600 * UM);
        let c = connect::connect("b", &s);
        let f = via_in_pad(&c, &s, &Rules::plain(&preset::JLC_2L), Scope::All);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcViaInPad);
        assert_eq!(
            f[0].refs,
            vec!["b:r1/1".to_string(), "b:via/v1".to_string()]
        );
        assert!(matches!(f[0].severity, Severity::Error));
        let mut fills = preset::JLC_2L.clone();
        fills.via_in_pad = preset::ViaInPadOffer::FilledCapped;
        assert!(via_in_pad(&c, &s, &Rules::plain(&fills), Scope::All).is_empty());
        // Judged from the kept pad bodies in a dirty scope (ryueda 21.C):
        // found when the pad or the via is dirty, never otherwise.
        for dirty in [&["b:r1/1"][..], &["b:via/v1"]] {
            let d = dirty_named(&c, dirty);
            let g = via_in_pad(&c, &s, &Rules::plain(&preset::JLC_2L), Scope::Dirty(&d));
            assert_eq!(g, f, "{dirty:?}");
        }
        for dirty in [&[][..], &["b:via/v2"]] {
            let d = dirty_named(&c, dirty);
            let g = via_in_pad(&c, &s, &Rules::plain(&preset::JLC_2L), Scope::Dirty(&d));
            assert!(g.is_empty(), "{dirty:?}: {g:?}");
        }
    }

    /// ryueda 16.A: a via wholly in a pad and one across a pad's edge,
    /// judged by the pad's `via_in_pad` rule; what passes is recorded.
    #[test]
    fn vias_in_and_across_pads_by_their_rule() {
        let mut s = board(20 * MM, 10 * MM);
        // A 2 mm exposed pad with a via wholly in it, and a 0603 pad with a
        // via across its edge; both on gnd.
        s.smd("u1", "9", (5 * MM, 5 * MM), (2 * MM, 2 * MM), Some("gnd"))
            .via("ep", "gnd", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .smd(
                "c1",
                "1",
                (15 * MM, 5 * MM),
                (800 * UM, 900 * UM),
                Some("gnd"),
            )
            .via(
                "edge",
                "gnd",
                (15 * MM + 400 * UM, 5 * MM),
                300 * UM,
                600 * UM,
            );
        let c = connect::connect("b", &s);
        // jlc-2l forbids both.
        let found = via_in_pad(&c, &s, &Rules::plain(&preset::JLC_2L), Scope::All);
        let mut placed: Vec<(&str, &str)> = found
            .iter()
            .map(|f| (f.refs[1].as_str(), f.details["placement"].as_str().unwrap()))
            .collect();
        placed.sort();
        assert_eq!(
            placed,
            [("b:via/edge", "across"), ("b:via/ep", "in")],
            "{found:#?}"
        );
        assert!(found.iter().all(|f| matches!(f.severity, Severity::Error)
            && f.details["allowed"] == "forbidden"
            && f.details["layer"] == "copper.top"));
        // jlc-4l fills: only the straddling via.
        let found = via_in_pad(&c, &s, &Rules::plain(&preset::JLC_4L), Scope::All);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].details["placement"], "across");
        // A via in the pad is recorded, not found.
        let rec = via_in_pad_recorded(&c, &s, &Rules::plain(&preset::JLC_4L));
        assert_eq!(
            rec,
            [("b:via/ep".to_owned(), "b:u1/9".to_owned(), "filled_capped")]
        );
    }

    /// #1475: a via near another island's mask opening is judged as a
    /// track is.
    #[test]
    fn a_via_by_another_islands_mask_opening_is_a_mask_clearance_error() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (800 * UM, 950 * UM), Some("a"))
            .via("v1", "b", (5 * MM + 750 * UM, 5 * MM), 300 * UM, 600 * UM);
        let c = connect::connect("b", &s);
        let f = mask_clearance(&c, &s, &preset::JLC_2L, Scope::All);
        assert!(
            f.iter()
                .any(|x| x.code == Code::DrcMaskClearance
                    && x.refs.contains(&"b:via/v1".to_string())),
            "{f:?}"
        );
    }

    /// ryueda 8.A: an empty copper layer is a warning; a used one isn't.
    #[test]
    fn an_empty_copper_layer_is_a_warning_and_a_used_one_isnt() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "r2",
                "1",
                (10 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .layers(4)
            .track(
                "t1",
                "a",
                CopperLayer::Inner(1),
                150 * UM,
                &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "a",
                CopperLayer::Bottom,
                150 * UM,
                &[(2 * MM, 2 * MM), (10 * MM, 2 * MM)],
            )
            .via("v1", "a", (5 * MM, 8 * MM), 300 * UM, 600 * UM)
            .layers(4);
        let c = connect::connect("b", &s);
        let empty = empty_layers(&c, "b", false);
        // The via's disc is on every layer, so only a board without it
        // has an empty in2.
        assert!(empty.is_empty(), "{empty:?}");
        s.vias.clear();
        s.holes.clear();
        let c = connect::connect("b", &s);
        let empty = empty_layers(&c, "b", false);
        assert_eq!(empty.len(), 1, "{empty:?}");
        assert_eq!(empty[0].code, Code::BoardLayerEmpty);
        assert_eq!(empty[0].details["layer"], json!("in2"));
        assert_eq!(empty[0].refs, vec!["b:layer/in2".to_string()]);
        assert!(!matches!(empty[0].severity, Severity::Error));
        assert!(empty_layers(&c, "b", true).is_empty(), "incomplete");
    }

    /// A contact the bounds can't decide between copper already on one
    /// island changes nothing and isn't said; one between two islands
    /// (whether the net joins there) is, once per pair with its layers
    /// (ryueda 11.F, round gate-kicad-1: six such warnings on
    /// GB-CART256K-A's +5V, where `board measure` found the copper one
    /// island).
    #[test]
    fn an_uncertain_contact_within_one_island_is_not_said() {
        let names = ["copper.top", "copper.bottom"];
        let said = uncertain_said(
            "b",
            vec![
                ("b:TP1/1".into(), "b:track/t1".into(), 0, 78, true),
                ("b:track/t2".into(), "b:track/t1".into(), 0, 54, true),
                ("b:track/t3".into(), "b:track/t4".into(), 0, 40, false),
                ("b:track/t4".into(), "b:track/t3".into(), 1, 60, false),
            ],
            |l| names[l],
        );
        assert_eq!(said.len(), 1, "{said:?}");
        let f = &said[0];
        assert_eq!(f.code, Code::CopperContactUncertain);
        assert_eq!(
            f.refs,
            vec!["b:track/t3".to_string(), "b:track/t4".to_string()]
        );
        assert_eq!(f.details["layers"], json!(["copper.top", "copper.bottom"]));
        assert_eq!(f.details["bound_nm"], json!(60));
        assert!(f.message.contains("kept apart"), "{}", f.message);
    }

    fn two_and_one() -> BoardShapes {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "r2",
                "1",
                (10 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .smd("r3", "1", (6 * MM, 8 * MM), (600 * UM, 600 * UM), Some("b"));
        s
    }

    /// Per-object rules (ryueda 7.E) scoped to nothing find nothing, and
    /// scoped to every reference of their whole findings find them all.
    #[test]
    fn per_object_rules_scoped_see_only_the_dirty() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            super::super::file::CopperLayer::Top,
            50 * UM,
            &[(2 * MM, 2 * MM), (6 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "b",
            super::super::file::CopperLayer::Top,
            150 * UM,
            &[(25 * MM, 2 * MM), (26 * MM, 2 * MM)],
        )
        .via("v1", "a", (10 * MM, 5 * MM), 50 * UM, 600 * UM)
        .via("v2", "b", (14 * MM, 5 * MM), 250 * UM, 300 * UM);
        let rules = Rules::plain(&preset::JLC_2L);
        let c = connect::connect("b", &s);
        type Judge<'a> = Box<dyn Fn(Scope) -> Vec<Finding> + 'a>;
        let judged: Vec<(&str, Judge)> = vec![
            ("widths", Box::new(|sc| widths(&s, "b", &rules, sc))),
            (
                "drills",
                Box::new(|sc| drills(&s, "b", &preset::JLC_2L, sc)),
            ),
            ("rings", Box::new(|sc| rings(&c, &s, &preset::JLC_2L, sc))),
            ("edges", Box::new(|sc| edges(&c, &s, &rules, sc))),
        ];
        for (name, rule) in &judged {
            let all = rule(Scope::All);
            assert!(!all.is_empty(), "{name} finds something here");
            assert!(rule(Scope::Dirty(&Dirty::default())).is_empty(), "{name}");
            let mut d = Dirty::default();
            for f in &all {
                d.refs.extend(f.refs.iter().cloned());
            }
            // The keys those references name, as an update widens them
            // (edges judges the dirty keys, ryueda 21.C).
            let refs: Vec<&str> = d.refs.iter().map(String::as_str).collect();
            let d = dirty_named(&c, &refs);
            assert_eq!(rule(Scope::Dirty(&d)), all, "{name}");
        }
    }

    /// Pairwise rules (ryueda 7.E) scoped to nothing find nothing, and
    /// scoped to every reference of their whole findings find them all.
    #[test]
    fn pairwise_rules_scoped_see_only_pairs_with_a_dirty_end() {
        let mut s = board(30 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "r2",
                "1",
                (5 * MM + 650 * UM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("b"),
            )
            .track(
                "t1",
                "c",
                super::super::file::CopperLayer::Top,
                150 * UM,
                &[(4 * MM, 5 * MM + 400 * UM), (7 * MM, 5 * MM + 400 * UM)],
            )
            .via("v1", "a", (15 * MM, 5 * MM), 300 * UM, 600 * UM)
            .via("v2", "b", (15 * MM + 450 * UM, 5 * MM), 300 * UM, 600 * UM)
            .hole("h1", (25 * MM, 5 * MM), 1_000 * UM)
            .track(
                "t2",
                "c",
                super::super::file::CopperLayer::Top,
                150 * UM,
                &[(24 * MM, 5 * MM + 600 * UM), (26 * MM, 5 * MM + 600 * UM)],
            )
            .courtyard("r1", (5 * MM, 5 * MM), (2 * MM, 2 * MM), false)
            .courtyard("r2", (6 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        s.designator("r1", (5 * MM, 8 * MM), "silk.top").designator(
            "r2",
            (5 * MM + 500 * UM, 8 * MM),
            "silk.top",
        );
        let rules = Rules::plain(&preset::JLC_2L);
        let c = connect::connect("b", &s);
        type Judge<'a> = Box<dyn Fn(Scope) -> Vec<Finding> + 'a>;
        let judged: Vec<(&str, Judge)> = vec![
            ("clearance", Box::new(|sc| clearance(&c, &rules, sc))),
            (
                "mask_clearance",
                Box::new(|sc| mask_clearance(&c, &s, &preset::JLC_2L, sc)),
            ),
            (
                "hole_spacing",
                Box::new(|sc| hole_spacing(&s, "b", &preset::JLC_2L, sc)),
            ),
            (
                "hole_clearance",
                Box::new(|sc| hole_clearance(&c, &s, &rules, sc)),
            ),
            (
                "courtyards",
                Box::new(|sc| courtyards(&c, &s, "b", &rules, sc)),
            ),
            (
                "silk_overlap",
                Box::new(|sc| silk_overlap(&s, "b", &rules, sc)),
            ),
        ];
        for (name, rule) in &judged {
            let all = rule(Scope::All);
            assert!(!all.is_empty(), "{name} finds something here");
            assert!(rule(Scope::Dirty(&Dirty::default())).is_empty(), "{name}");
            let mut d = Dirty::default();
            for f in &all {
                d.refs.extend(f.refs.iter().cloned());
            }
            // The keys those references name, as an update widens them.
            for k in c
                .built
                .layout
                .items
                .keys()
                .chain(c.built.layout.holes.keys())
            {
                if Scope::Dirty(&d).reference(&c.built.reference(k)) {
                    d.keys.insert(k.clone());
                }
            }
            assert_eq!(rule(Scope::Dirty(&d)), all, "{name}");
        }
    }

    /// A seeded board for the 16.A and 16.B rules' scopes (plan 1478
    /// addendum 8): surface pads of two nets, vias of either net about
    /// their edges (some touching, some within the same-net spacing, some
    /// untented), tracks between them and designators over and beside
    /// them.
    fn seeded_pads_and_vias(seed: u64) -> BoardShapes {
        use crate::board::rules::ViaMask;
        let mut g = ryu_board::testing::Lcg::new(seed);
        let mut s = board(40 * MM, 30 * MM);
        for i in 0..24i64 {
            let (x, y) = (3 * MM + (i % 6) * 6 * MM, 4 * MM + (i / 6) * 6 * MM);
            let net = ["a", "b"][(i % 2) as usize];
            let occ = format!("U{i}");
            s.smd(&occ, "1", (x, y), (800 * UM, 900 * UM), Some(net));
            // Now and then a pad with no copper, a mask opening alone (a
            // Tag-Connect's): no layout key names it, only its placement.
            if i % 3 == 0 {
                s.smd(&occ, "@p1", (x - 900 * UM, y), (500 * UM, 500 * UM), None);
                s.pads.last_mut().unwrap().top = false;
                s.relayer();
            }
            // The via's centre off the pad's: a gap of -0.1 to 0.3 mm.
            let dx = 700 * UM + g.range(-100, 300) * UM;
            let vnet = if g.range(0, 3) == 0 {
                ["b", "a"][(i % 2) as usize]
            } else {
                net
            };
            let vid = format!("v{i}");
            s.via(&vid, vnet, (x + dx, y), 300 * UM, 600 * UM);
            if g.coin() && g.coin() {
                s.vias.last_mut().unwrap().mask = ViaMask::Untented;
                s.layers.entry("mask.top".into()).or_default().push((
                    format!("b:via/{vid}"),
                    crate::board::testing::rect(
                        ryu_board::geom::Point::new(x + dx, y),
                        700 * UM,
                        700 * UM,
                    )
                    .into(),
                ));
                // Now and then a second untented via beside it, whose ID
                // sorts before its neighbour's though it comes after it in
                // the shapes: a sliver pair's ends in the shapes' order.
                if g.coin() {
                    let aid = format!("a{i}");
                    let at = (x + dx, y + 750 * UM);
                    s.via(&aid, vnet, at, 300 * UM, 600 * UM);
                    s.vias.last_mut().unwrap().mask = ViaMask::Untented;
                    s.layers.entry("mask.top".into()).or_default().push((
                        format!("b:via/{aid}"),
                        crate::board::testing::rect(
                            ryu_board::geom::Point::new(at.0, at.1),
                            700 * UM,
                            700 * UM,
                        )
                        .into(),
                    ));
                }
            }
            if g.coin() {
                let ty = y + g.range(-900, 900) * UM;
                s.track(
                    &format!("t{i}"),
                    ["a", "b"][g.range(0, 1) as usize],
                    CopperLayer::Top,
                    150 * UM,
                    &[(x - 2 * MM, ty), (x + 2 * MM, ty)],
                );
            }
            // Now and then between the rows, under the next row's
            // courtyard and not its own.
            let ox = g.range(-1500, 1500) * UM;
            let oy = if g.range(0, 3) == 0 {
                3200 * UM
            } else {
                g.range(-1500, 1500) * UM
            };
            s.designator(&occ, (x + ox, y + oy), "silk.top");
            // A courtyard about the part, now and then two, wide enough
            // that a neighbour's designator may lie under it.
            for _ in 0..1 + g.range(0, 3) / 2 {
                let (w, h) = (g.range(2000, 7000) * UM, g.range(2000, 6000) * UM);
                s.courtyard(&occ, (x + g.range(-500, 500) * UM, y), (w, h), false);
            }
        }
        s
    }

    /// The 16.A and 16.B rules in a dirty scope find exactly what they find
    /// whole of the dirty (plan 1478 addendum 8): the findings naming a
    /// dirty reference, for seeded boards and seeded dirty sets, as the
    /// edit's merge keeps the rest from the last check.
    #[test]
    fn scoped_rules_find_of_the_dirty_what_they_find_whole() {
        type Judge<'a> = Box<dyn Fn(Scope) -> Vec<Finding> + 'a>;
        let mut found: BTreeMap<&str, usize> = BTreeMap::new();
        for seed in 0..6u64 {
            let s = seeded_pads_and_vias(0x5eed_0000 + seed);
            let c = connect::connect("b", &s);
            let rules = Rules::plain(&preset::JLC_2L);
            let wide = rules_with(
                serde_json::from_str(r#"{"defaults":{"silk_to_silk_nm":2000000}}"#).unwrap(),
                &[],
            );
            let judged: Vec<(&str, Judge)> = vec![
                ("same_net", Box::new(|sc| same_net(&c, &rules, sc))),
                (
                    "mask_clearance",
                    Box::new(|sc| mask_clearance(&c, &s, &preset::JLC_2L, sc)),
                ),
                (
                    "mask_slivers",
                    Box::new(|sc| mask_slivers_in(&c, &s, "b", &rules, sc)),
                ),
                (
                    "designator_faults",
                    Box::new(|sc| designator_faults_in(&c, &s, "b", &rules, sc)),
                ),
                // Main's 16.B rule as main wrote it: a placement moved onto
                // another part's designator is judged by its pads' dirty
                // references.
                ("silk_over", Box::new(|sc| silk_over(&s, "b", &rules, sc))),
                // ryueda 23.E: sought only from the dirty ends; a 2 mm
                // silk_to_silk so the seeds' silk meets often.
                (
                    "silk_overlap",
                    Box::new(|sc| silk_overlap(&s, "b", &wide, sc)),
                ),
            ];
            // A pad with no copper is named only by its placement, as
            // `dirty_of` names it: never picked alone.
            let refs: Vec<String> = s
                .pads
                .iter()
                .filter(|p| p.top || p.bottom || p.inner)
                .map(|p| p.reference.clone())
                .chain(s.vias.iter().map(|v| format!("b:via/{}", v.id)))
                .chain(s.tracks.iter().map(|t| format!("b:track/{}", t.id)))
                .chain(s.designators.iter().map(|d| d.owner.clone()))
                .collect();
            let mut g = ryu_board::testing::Lcg::new(seed);
            for (name, rule) in &judged {
                let mut all = rule(Scope::All);
                sort(&mut all);
                *found.entry(name).or_default() += all.len();
                // A designator over another part's opening: what a
                // placement moved onto a clean part's designator makes.
                *found.entry("silk_over, another's opening").or_default() += all
                    .iter()
                    .filter(|f| f.code == Code::SilkOverPad && f.details["designator"] == true)
                    .filter(|f| match f.refs.as_slice() {
                        [a, b] => {
                            let (a, b) = if a.contains('/') { (b, a) } else { (a, b) };
                            !b.starts_with(&format!("{a}/"))
                        }
                        _ => false,
                    })
                    .count();
                for _ in 0..12 {
                    let pick: Vec<&str> = refs
                        .iter()
                        .filter(|_| g.range(0, 5) == 0)
                        .map(String::as_str)
                        .collect();
                    // A placement picked (by its designator's owner) is a
                    // dirty object naming all its pads, as `dirty_of` makes it.
                    let placed: Vec<&str> = pick
                        .iter()
                        .filter_map(|r| r.strip_prefix("b:").filter(|o| !o.contains('/')))
                        .collect();
                    let mut named: Vec<&str> = pick.clone();
                    named.extend(
                        s.pads
                            .iter()
                            .filter(|p| placed.contains(&p.occurrence.as_str()))
                            .map(|p| p.reference.as_str()),
                    );
                    let mut d = dirty_named(&c, &named);
                    d.objs.extend(
                        placed
                            .iter()
                            .map(|o| super::super::shapes::Obj::Placement((*o).to_owned())),
                    );
                    let dirty = DirtyRefs::new(&d);
                    let want: Vec<Finding> =
                        all.iter().filter(|f| dirty.any(&f.refs)).cloned().collect();
                    let mut got = rule(Scope::Dirty(&d));
                    sort(&mut got);
                    assert_eq!(got, want, "seed {seed}, {name}, dirty {pick:?}");
                }
            }
        }
        for (name, n) in &found {
            assert!(*n >= 6, "{name}: {n} findings over the seeds");
        }
    }

    /// The merge of two sorted runs (ryueda 21.C) is the stable sort of
    /// the first then the second: the order `sort` gave every check.
    #[test]
    fn two_sorted_runs_merge_as_a_stable_sort_orders_them() {
        let codes = [
            Code::DrcClearance,
            Code::DrcMaskClearance,
            Code::DrcHoleSpacing,
            Code::DrcConnectOffCentre,
        ];
        let mut g = ryu_board::testing::Lcg::new(0x6d65_7267);
        let mut run = |n: usize, tag: &str| -> Vec<Finding> {
            let mut v: Vec<Finding> = (0..n)
                .map(|i| {
                    let code = codes[g.range(0, 3) as usize];
                    let r = format!("b:track/t{}", g.range(0, 5));
                    let mut f = finding(
                        code,
                        Severity::Error,
                        "b",
                        vec![r],
                        String::new(),
                        json!({}),
                    );
                    f.message = format!("{tag}{i}");
                    f
                })
                .collect();
            sort(&mut v);
            v
        };
        // Even runs, and a few among many either way (ryueda 21.C: the
        // shorter run is placed by binary search).
        for (na, nb) in [
            (20, 15),
            (0, 9),
            (9, 0),
            (1, 200),
            (3, 200),
            (200, 2),
            (200, 7),
        ] {
            for _ in 0..50 {
                let (a, b) = (run(na, "a"), run(nb, "b"));
                let mut both = a.clone();
                both.extend(b.iter().cloned());
                sort(&mut both);
                assert_eq!(merge_sorted(a, b), both, "{na} and {nb}");
            }
        }
    }

    /// Seeded sorted findings, some sharing an ID with a neighbour: what
    /// an edit's check folds.
    fn seeded_findings(g: &mut ryu_board::testing::Lcg, n: usize) -> Vec<Arc<Finding>> {
        let codes = [
            Code::DrcClearance,
            Code::DrcHoleSpacing,
            Code::DrcConnectOffCentre,
        ];
        let mut v: Vec<Finding> = (0..n)
            .map(|i| {
                let code = codes[g.range(0, 2) as usize];
                let refs = (0..g.range(1, 2))
                    .map(|_| format!("b:track/t{}", g.range(0, 30)))
                    .collect();
                finding(
                    code,
                    Severity::Error,
                    "b",
                    refs,
                    format!("m{i}"),
                    json!({"i": i}),
                )
            })
            .collect();
        sort(&mut v);
        v.into_iter().map(Arc::new).collect()
    }

    /// The fold by neighbours (ryueda 21.C, plan 1478 addendum 5) is the
    /// fold by a map of every ID it replaced: the same findings, the same
    /// order, and an unfolded finding the very one given.
    #[test]
    fn findings_fold_by_neighbours_as_by_a_map_of_ids() {
        fn by_map(f: &[Arc<Finding>]) -> Vec<Arc<Finding>> {
            let mut out: Vec<Arc<Finding>> = Vec::new();
            let mut at: BTreeMap<&str, usize> = BTreeMap::new();
            let mut folded: BTreeMap<usize, Vec<Finding>> = BTreeMap::new();
            for x in f {
                match at.get(x.id.as_str()) {
                    Some(&i) => folded.entry(i).or_default().push((**x).clone()),
                    None => {
                        at.insert(x.id.as_str(), out.len());
                        out.push(x.clone());
                    }
                }
            }
            for (i, rest) in folded {
                let mut group = vec![(*out[i]).clone()];
                group.extend(rest);
                out[i] = Arc::new(unique(group).pop().unwrap());
            }
            out
        }
        let mut g = ryu_board::testing::Lcg::new(0x666f_6c64);
        let mut folds = 0;
        for round in 0..200 {
            let f = seeded_findings(&mut g, round % 60);
            let (mine, theirs) = (unique_arcs(&f), by_map(&f));
            assert_eq!(mine, theirs, "round {round}");
            for x in &mine {
                let given = f.iter().filter(|y| y.id == x.id).count();
                if given == 1 {
                    assert!(
                        f.iter().any(|y| Arc::ptr_eq(x, y)),
                        "an unfolded finding copied"
                    );
                } else {
                    folds += 1;
                }
            }
        }
        assert!(folds > 100, "the seeds fold too little: {folds}");
    }

    /// The public findings walked in step with the last check's (ryueda
    /// 21.C, plan 1478 addendum 5): equal to copies of `out`, with every
    /// finding the last check held moved, not copied.
    #[test]
    fn public_findings_are_moved_by_a_walk_in_step() {
        let mut g = ryu_board::testing::Lcg::new(0x7075_626c);
        for round in 0..200 {
            let was = unique_arcs(&seeded_findings(&mut g, 40));
            let old: Vec<Finding> = was.iter().map(|f| (**f).clone()).collect();
            let bufs: Vec<*const u8> = old.iter().map(|f| f.message.as_ptr()).collect();
            // Keep most of the last ones, drop some, add new ones.
            let mut kept = Vec::new();
            for f in &was {
                if g.range(0, 5) > 0 {
                    kept.push(f.clone());
                }
            }
            let new: Vec<Arc<Finding>> = unique_arcs(&seeded_findings(&mut g, 4))
                .into_iter()
                .filter(|n| !kept.iter().any(|k| k.id == n.id))
                .collect();
            let out = merge_sorted(new, kept.clone());
            let moved_from: Vec<usize> = kept
                .iter()
                .map(|k| was.iter().position(|w| Arc::ptr_eq(w, k)).unwrap())
                .collect();
            let got = public(&out, Some((was.clone(), old)));
            let want: Vec<Finding> = out.iter().map(|f| (**f).clone()).collect();
            assert_eq!(got, want, "round {round}");
            let got_bufs: Vec<*const u8> = got.iter().map(|f| f.message.as_ptr()).collect();
            for i in moved_from {
                assert!(
                    got_bufs.contains(&bufs[i]),
                    "round {round}: a kept finding was copied"
                );
            }
        }
    }

    fn codes(f: &[Finding]) -> Vec<Code> {
        f.iter().map(|x| x.code).collect()
    }

    #[test]
    fn a_blind_via_is_a_span_finding_where_the_preset_makes_none() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("v0", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .blind("v1", "a", (10 * MM, 5 * MM), 300 * UM, 600 * UM, (0, 1))
            .blind("v2", "a", (15 * MM, 5 * MM), 300 * UM, 600 * UM, (1, 2));
        s.layers(4); // v0 through all four; the blind ones set their spans after
        s.vias[1].from = 0;
        s.vias[1].to = 1;
        s.holes[1].span = (0, 1);
        s.vias[2].from = 1;
        s.vias[2].to = 2;
        s.holes[2].span = (1, 2);
        let f = via_spans(&s, "b", &preset::JLC_2L, None, super::Scope::All);
        let refs: Vec<&str> = f.iter().map(|x| x.refs[0].as_str()).collect();
        assert_eq!(refs, ["b:via/v1", "b:via/v2"]);
        assert!(f.iter().all(|x| x.code == Code::DrcViaSpan && x.is_error()));
        assert_eq!(f[0].details["from"], "top");
        assert_eq!(f[0].details["to"], "in1");
        let open = Preset {
            blind_vias: true,
            ..preset::JLC_2L
        };
        assert!(via_spans(&s, "b", &open, None, super::Scope::All).is_empty());
        // Declared spans (ryueda 19.D) replace the preset's rule, either way.
        use crate::board::file::CopperLayer::{Bottom, Inner, Top};
        use crate::board::stackup::{Span, SpanKind};
        let span = |id: &str, from, to, kind| Span {
            id: id.into(),
            from,
            to,
            kind,
            drill_nm: None,
            diameter_nm: None,
        };
        let spans = [
            span("th", Top, Bottom, SpanKind::Through),
            span("b1", Top, Inner(1), SpanKind::Micro),
        ];
        for p in [&preset::JLC_2L, &open] {
            let f = via_spans(&s, "b", p, Some(&spans), super::Scope::All);
            let refs: Vec<&str> = f.iter().map(|x| x.refs[0].as_str()).collect();
            assert_eq!(refs, ["b:via/v2"], "only in1–in2 isn't declared");
            assert!(
                f[0].message
                    .ends_with("the stackup's spans are th (top–bottom), b1 (top–in1)")
            );
        }
    }

    #[test]
    fn a_plane_layer_warns_of_foreign_tracks_and_of_nets_with_no_pour() {
        use crate::board::file::CopperLayer::Inner;
        use crate::board::stackup::{Role, StackLayer};
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .track("t1", "sig", Inner(1), 200 * UM, &[(MM, MM), (5 * MM, MM)])
            .track(
                "t2",
                "sig",
                Inner(1),
                200 * UM,
                &[(MM, 2 * MM), (5 * MM, 2 * MM)],
            )
            .track(
                "t3",
                "gnd",
                Inner(1),
                200 * UM,
                &[(MM, 3 * MM), (5 * MM, 3 * MM)],
            )
            .track(
                "t4",
                "sig",
                Inner(2),
                200 * UM,
                &[(MM, 4 * MM), (5 * MM, 4 * MM)],
            );
        let mut st = preset::JLC_4L.stackup();
        let mut copper = st
            .layers
            .iter_mut()
            .filter(|l| matches!(l, StackLayer::Copper { .. }))
            .skip(1);
        for (role_of, nets_of) in [(Role::Plane, "gnd"), (Role::Mixed, "vcc")] {
            if let Some(StackLayer::Copper { role, nets, .. }) = copper.next() {
                *role = role_of;
                *nets = vec![nets_of.into()];
            }
        }
        let f = planes(&s, "b", &st);
        let got: Vec<(Code, &[String])> = f.iter().map(|x| (x.code, x.refs.as_slice())).collect();
        assert_eq!(
            got,
            [
                (
                    Code::StackupRole,
                    &["b:track/t1".to_owned(), "b:track/t2".to_owned()][..]
                ),
                (Code::StackupPlaneEmpty, &["b:layer/in1".to_owned()][..]),
                (Code::StackupPlaneEmpty, &["b:layer/in2".to_owned()][..]),
            ]
        );
        assert!(f.iter().all(|x| x.severity == Severity::Warning));
        assert_eq!(f[0].details["tracks"], 2);
        assert_eq!(f[0].details["net"], "sig");
        assert_eq!(f[2].details["net"], "vcc");
        // A signal stackup says nothing.
        assert!(planes(&s, "b", &preset::JLC_4L.stackup()).is_empty());
    }

    #[test]
    fn a_stackup_jlc_doesnt_offer_is_a_warning() {
        let four = preset::JLC_4L.stackup();
        assert!(unoffered("b", &preset::JLC_4L, &four).is_empty());
        assert!(
            unoffered(
                "b",
                &preset::JLC_2L,
                &crate::board::stackup::even(&preset::JLC_2L, 4).unwrap()
            )
            .is_empty()
        );
        let even = crate::board::stackup::even(&preset::JLC_4L, 4).unwrap();
        let f = unoffered("b", &preset::JLC_4L, &even);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].code, Code::BoardStackupUnoffered);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(
            f[0].details,
            json!({"preset": "jlc-4l", "offered": ["jlc04161h-7628", "jlc04161h-2116"]})
        );
    }

    #[test]
    fn mask_clearance_is_judged_on_the_outer_layers_of_four() {
        // A bottom track beside a through pad's bottom mask opening, on four
        // layers: the bottom is layer 3, not 1.
        let mut s = board(20 * MM, 10 * MM);
        s.through(
            "j1",
            "1",
            (10 * MM, 5 * MM),
            1700 * UM,
            1000 * UM,
            Some("a"),
        )
        .layers(4)
        .track(
            "t1",
            "b",
            CopperLayer::Bottom,
            250 * UM,
            &[
                (2 * MM, 5 * MM + 850 * UM + 125 * UM + 50 * UM),
                (18 * MM, 5 * MM + 850 * UM + 125 * UM + 50 * UM),
            ],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Inner(1),
            250 * UM,
            &[(2 * MM, MM), (18 * MM, MM)],
        );
        let conn = connect::connect("b", &s);
        let f = mask_clearance(&conn, &s, &preset::JLC_2L, crate::board::drc::Scope::All);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["layer"], "copper.bottom");
    }

    #[test]
    fn silk_of_two_owners_touching_is_one_overlap() {
        let mut s = board(30 * MM, 10 * MM);
        // R1's designator over R2's art; R3's art 50 µm from R4's.
        s.designator("R1", (5 * MM, 5 * MM), "silk.top")
            .silk("b:R2", (5 * MM, 5 * MM), (2 * MM, 100 * UM), "silk.top")
            .silk("b:R3", (15 * MM, 5 * MM), (MM, MM), "silk.top")
            .silk("b:R4", (16 * MM + 50 * UM, 5 * MM), (MM, MM), "silk.top")
            // Two pieces of one part's art are one drawing.
            .silk("b:R5", (25 * MM, 5 * MM), (MM, 100 * UM), "silk.top")
            .silk("b:R5", (25 * MM, 5 * MM), (100 * UM, MM), "silk.top");
        let rules = Rules::plain(&preset::JLC_2L);
        let f = silk_overlap(&s, "b", &rules, Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::SilkOverlap);
        assert_eq!(f[0].refs, ["b:R1", "b:R2"]);
        assert_eq!(f[0].severity, Severity::Warning);
        // A 0.1 mm silk_to_silk finds R3 and R4 too.
        let file: crate::board::rules::RulesFile =
            serde_json::from_str(r#"{"defaults":{"silk_to_silk_nm":100000}}"#).unwrap();
        let f = silk_overlap(&s, "b", &rules_with(file, &[]), Scope::All);
        assert_eq!(f.len(), 2, "{f:#?}");
    }

    /// #2791: two silks corner to corner, 70 µm each way, are 98,994.949 nm
    /// apart: under a 98,995 nm rule, in the message and the details.
    #[test]
    fn a_silk_gap_that_rounds_to_its_rule_says_its_decimals() {
        let mut s = board(30 * MM, 10 * MM);
        let to = MM + 70 * UM;
        s.silk("b:R3", (15 * MM, 5 * MM), (MM, MM), "silk.top")
            .silk("b:R4", (15 * MM + to, 5 * MM + to), (MM, MM), "silk.top");
        let at = |rule: i64| {
            let file: crate::board::rules::RulesFile =
                serde_json::from_value(json!({"defaults": {"silk_to_silk_nm": rule}})).unwrap();
            silk_overlap(&s, "b", &rules_with(file, &[]), Scope::All)
        };
        assert!(at(98_994).is_empty());
        let f = at(98_995);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert!(
            f[0].message
                .contains("are 0.098994949 mm apart, nearer than the 0.098995 mm"),
            "{}",
            f[0].message
        );
        assert_eq!(f[0].details["distance_nm"], json!(98_995));
        assert_eq!(f[0].details["distance_pm"], json!(98_994_949));
        let f = at(98_996);
        assert!(f[0].message.contains("are 0.098995 mm apart"), "{f:#?}");
        assert!(f[0].details["distance_pm"].is_null(), "{f:#?}");
    }

    /// #2753: a designator is held to its own part's silk by
    /// `silk_to_silk`, touching alone unless it is set, to the nanometre.
    #[test]
    fn a_designator_on_its_own_parts_silk_is_one_overlap() {
        let found = |gap: i64, rule: Option<i64>, scope: Scope| {
            let mut s = board(30 * MM, 20 * MM);
            // A level top edge, exact: a millimetre square for strokes.
            s.designator("T1", (5 * MM, 5 * MM), "silk.top");
            let top = 5 * MM + MM / 2;
            let square =
                crate::board::testing::rect(ryu_board::geom::Point::new(5 * MM, 5 * MM), MM, MM);
            s.designators[0].shape = square.clone();
            s.layers.get_mut("silk.top").unwrap()[0].1 = square.into();
            let bar = 100 * UM;
            s.silk(
                "b:T1",
                (5 * MM, top + gap + bar / 2),
                (4 * MM, bar),
                "silk.top",
            )
            // Its art's own pieces cross, and one is on the other side.
            .silk(
                "b:T1",
                (5 * MM, top + MM),
                (bar, 2 * MM - 2 * gap),
                "silk.top",
            )
            .silk("b:T1", (5 * MM, 5 * MM), (4 * MM, bar), "silk.bottom");
            let rules = match rule {
                None => Rules::plain(&preset::JLC_2L),
                Some(nm) => {
                    let file = json!({"defaults": {"silk_to_silk_nm": nm}});
                    rules_with(serde_json::from_value(file).unwrap(), &[])
                }
            };
            silk_overlap(&s, "b", &rules, scope)
        };
        let f = found(0, None, Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(
            (f[0].code, f[0].severity),
            (Code::SilkOverlap, Severity::Warning)
        );
        assert_eq!(f[0].refs, ["b:T1"]);
        assert_eq!(f[0].details["own_part"], true);
        assert_eq!(f[0].details["designators"], json!([false, true]));
        assert_eq!(f[0].details["distance_nm"], 0);
        assert!(
            f[0].message
                .starts_with("T1's designator and the rest of its part's silk overlap on silk.top"),
            "{}",
            f[0].message
        );
        assert_eq!(fix_about(&f[0]), Some("b:T1"));
        assert_eq!(found(-1, None, Scope::All).len(), 1);
        assert_eq!(found(1, None, Scope::All).len(), 0);
        // The rule set: nearer than it, not at it.
        let set = Some(50 * UM);
        let near = found(50 * UM - 1, set, Scope::All);
        assert_eq!(near.len(), 1);
        assert!(
            near[0].message.starts_with(
                "T1's designator and the rest of its part's silk don't touch but are \
                 0.049999 mm apart, nearer than the 0.05 mm that silk_to_silk asks (set by the board's rules)"
            ),
            "{}",
            near[0].message
        );
        assert_eq!(found(50 * UM, set, Scope::All).len(), 0);
    }

    #[test]
    fn silk_ref_overlap_still_names_silk_overlap() {
        use crate::board::rules::{Level, Waiver, apply_severity, apply_waivers};
        let mut s = board(20 * MM, 10 * MM);
        s.designator("R1", (5 * MM, 5 * MM), "silk.top").designator(
            "R2",
            (5 * MM + 300 * UM, 5 * MM),
            "silk.top",
        );
        let rules = Rules::plain(&preset::JLC_2L);
        // Severity by the old name.
        let sev: BTreeMap<String, Level> = [("silk_ref_overlap".to_owned(), Level::Error)].into();
        let mut f = silk_overlap(&s, "b", &rules, Scope::All);
        apply_severity(&mut f, &sev);
        assert_eq!(f[0].severity, Severity::Error);
        // A waiver written for the old finding's ID still holds, and isn't
        // reported unused.
        let refs = vec!["b:R1".to_owned(), "b:R2".to_owned()];
        let old = finding_id(Code::SilkRefOverlap, "b", &refs);
        let waivers: BTreeMap<String, Waiver> = [(
            old,
            Waiver {
                code: Code::SilkRefOverlap,
                refs,
                reason: "kept from 0.3".into(),
                by: "test".into(),
                limit: None,
            },
        )]
        .into();
        let mut f = silk_overlap(&s, "b", &rules, Scope::All);
        let unused = apply_waivers(&mut f, &waivers, "b");
        assert!(f[0].waived.is_some(), "{f:#?}");
        assert!(unused.is_empty(), "{unused:#?}");
    }

    #[test]
    fn designators_small_upside_down_or_under_a_part_are_findings() {
        let mut s = board(40 * MM, 10 * MM);
        s.designator("R1", (5 * MM, 5 * MM), "silk.top")
            .designator_turned("R2", (12 * MM, 5 * MM), "silk.top", 180_000)
            .designator_turned("R3", (19 * MM, 5 * MM), "silk.top", 270_000)
            .designator("R4", (26 * MM, 5 * MM), "silk.top")
            .courtyard("U9", (26 * MM, 5 * MM), (4 * MM, 4 * MM), false);
        s.designators[0].height_nm = 800 * UM;
        let rules = Rules::plain(&preset::JLC_2L);
        let f = designator_faults(&s, "b", &rules, Scope::All);
        let got: Vec<(Code, &str)> = f.iter().map(|x| (x.code, x.refs[0].as_str())).collect();
        assert!(got.contains(&(Code::SilkTextSmall, "b:R1")), "{f:#?}");
        assert!(
            got.contains(&(Code::DesignatorUnreadable, "b:R2")),
            "{f:#?}"
        );
        assert!(
            got.contains(&(Code::DesignatorUnreadable, "b:R3")),
            "{f:#?}"
        );
        assert!(got.contains(&(Code::DesignatorUnderPart, "b:R4")), "{f:#?}");
        assert_eq!(f.len(), 4, "{f:#?}");
        let small = f.iter().find(|x| x.code == Code::SilkTextSmall).unwrap();
        assert_eq!(small.severity, Severity::Error);
        assert_eq!(small.details["height_nm"], 800_000);
        assert_eq!(small.details["height_min_nm"], 1_000_000);
        assert!(
            small.message.ends_with(
                r#"set its size with `ryueda board place b --ops '[{"fields":{"reference":{"size":["1 mm","1 mm"]}},"ref":"R1"}]'`"#
            ),
            "{}",
            small.message
        );
        let r2 = f
            .iter()
            .find(|x| x.code == Code::DesignatorUnreadable)
            .unwrap();
        assert_eq!(r2.details["reading_mdeg"], 180_000);
        assert_eq!(r2.details["orientation"], "two");
        // Under `four`, 180° and 270° read.
        let file: crate::board::rules::RulesFile =
            serde_json::from_str(r#"{"defaults":{"designator_orientation":"four"}}"#).unwrap();
        let f = designator_faults(&s, "b", &rules_with(file, &[]), Scope::All);
        assert!(
            !f.iter().any(|x| x.code == Code::DesignatorUnreadable),
            "{f:#?}"
        );
    }

    #[test]
    fn a_thin_strokes_fix_names_the_footprints_own_project() {
        let fix = |f| small_text_fix("b", "R1", f, None, Some(150 * UM));
        let edit = r#"`ryueda footprint edit r_0402 --ops '[{"field":"reference","op":"set","thickness":"0.15 mm"}]'`"#;
        assert_eq!(
            fix(Some("lib/self/footprint/r_0402")),
            format!(
                "set its footprint's stroke with {}",
                edit.replace("r_0402", "lib/self/footprint/r_0402")
            )
        );
        assert_eq!(
            fix(Some("lib/parts/footprint/r_0402")),
            format!("set its footprint's stroke in the library `parts`'s own project with {edit}")
        );
        assert_eq!(
            fix(None),
            "set its footprint's reference thickness to 0.15 mm"
        );
    }

    #[test]
    fn a_fix_moves_the_designator_the_finding_is_about_however_its_refs_sort() {
        // `finding` sorts refs, so the designator can be either.
        let under = finding(
            Code::DesignatorUnderPart,
            Severity::Warning,
            "b",
            vec!["b:R2".into(), "b:C2".into()],
            "R2's designator lies under C2's courtyard".into(),
            json!({"under": "b:C2"}),
        );
        assert_eq!(under.refs[0], "b:C2");
        assert_eq!(fix_about(&under), Some("b:R2"));
        let pad = finding(
            Code::SilkOverPad,
            Severity::Error,
            "b",
            vec!["b:R2".into(), "b:C2/1".into()],
            "R2's silk".into(),
            json!({"designator": true}),
        );
        assert_eq!(pad.refs[0], "b:C2/1");
        assert_eq!(fix_about(&pad), Some("b:R2"));
        let via = finding(
            Code::SilkOverVia,
            Severity::Warning,
            "b",
            vec!["b:R1".into(), "b:via/v1".into()],
            "R1's silk".into(),
            json!({"designator": true}),
        );
        assert_eq!(fix_about(&via), Some("b:R1"));
    }

    #[test]
    fn designator_findings_carry_fixes_that_land_clean() {
        let (_d, mut p, id) = crate::board::shapes::tests::placed();
        // The first part's designator moved onto its first pad. The fixture
        // places it unturned at (5, 10) mm, so the pad's centre less that is
        // its place in the part's frame.
        let c0 = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let first = c0.shapes.designators.first().map(|d| d.occurrence.clone());
        let pad = c0
            .shapes
            .pads
            .iter()
            .find(|x| Some(&x.occurrence) == first.as_ref() || first.is_none())
            .and_then(|x| x.copper.bounds())
            .unwrap();
        let centre = [
            (pad.min.x + pad.max.x) / 2 - 5_000_000,
            (pad.min.y + pad.max.y) / 2 - 10_000_000,
        ];
        crate::board::shapes::tests::with_ref_at(&mut p, 0, centre);
        let c = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        // The check alone carries none: an answer asks for them.
        assert!(c.findings.iter().all(|x| x.details.get("fixes").is_none()));
        let mut shown = c.findings.clone();
        with_fixes(&c, id.as_str(), &mut shown);
        let f = shown
            .iter()
            .find(|x| x.code == Code::SilkOverPad)
            .expect("on its pad");
        let fixes = f.details["fixes"].as_array().unwrap();
        assert!(!fixes.is_empty() && fixes.len() <= 3, "{f:#?}");
        let owner = f.refs[0].clone();
        let first = &fixes[0];
        assert!(
            first["command"].as_str().unwrap().contains("--ref-at"),
            "{first}"
        );
        // Applied, the first fix leaves no finding about the designator.
        let at = [
            first["ref_at"][0].as_i64().unwrap(),
            first["ref_at"][1].as_i64().unwrap(),
        ];
        crate::board::shapes::tests::with_ref_at(&mut p, 0, at);
        crate::board::shapes::tests::with_ref_rotation(
            &mut p,
            0,
            first["ref_rotation_mdeg"].as_i64().unwrap(),
        );
        let c = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        // The fixture's other parts stand at 90° steps: only this one's
        // designator is judged here.
        assert!(
            !c.findings
                .iter()
                .any(|x| DESIGNATOR_CODES.contains(&x.code) && x.refs.contains(&owner)),
            "{owner}: {:#?}",
            c.findings
        );
    }

    /// #1946: a turn and a mirror are said where there is one.
    #[test]
    fn the_parts_frame_is_said_by_what_it_turns_and_mirrors() {
        assert_eq!(frame_words(0, false), "");
        assert_eq!(frame_words(90_000, false), ": turned 90° with it");
        assert_eq!(frame_words(0, true), ": mirrored with it");
        assert_eq!(
            frame_words(37_500, true),
            ": turned 37.5° and mirrored with it"
        );
    }

    #[test]
    fn designators_overlapping_on_one_layer_are_one_warning() {
        let mut s = board(20 * MM, 10 * MM);
        s.designator("R2", (5 * MM, 5 * MM), "silk.top").designator(
            "R1",
            (5 * MM + 300 * UM, 5 * MM),
            "silk.top",
        );
        let f = silk_overlap(&s, "b", &Rules::plain(&preset::JLC_2L), Scope::All);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::SilkOverlap);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].refs, ["b:R1", "b:R2"]);
        assert!(f[0].message.contains("board place b R2 --ref-at"), "{f:?}");
        // #1488: the advice says which frame, and offers the board's.
        assert!(
            f[0].message.contains("(from the part, in its frame)"),
            "{f:?}"
        );
        assert!(f[0].message.contains("--ref-at-board X,Y"), "{f:?}");
        assert_eq!(f[0].details["moved"], "R2");
        assert_eq!(f[0].details["part_rotation_mdeg"], 0);
        assert_eq!(
            f[0].details["ref_at_nm"],
            serde_json::json!([5 * MM, 5 * MM])
        );
    }

    #[test]
    fn designators_a_millimetre_apart_dont_overlap() {
        // One above the other, 1 mm high each, 1 mm of clear silk between.
        let mut s = board(20 * MM, 10 * MM);
        s.designator("R1", (5 * MM, 4 * MM), "silk.top").designator(
            "R2",
            (5 * MM, 6 * MM),
            "silk.top",
        );
        assert!(silk_overlap(&s, "b", &Rules::plain(&preset::JLC_2L), Scope::All).is_empty());
    }

    #[test]
    fn silk_near_the_edge_is_off_board_by_its_rule() {
        let mut s = board(20 * MM, 10 * MM);
        // A drawing 0.2 mm inside the right edge.
        s.silk(
            "b:drawing/d1",
            (20 * MM - 200 * UM - 500 * UM, 5 * MM),
            (MM, MM),
            "silk.top",
        );
        let plain = Rules::plain(&preset::JLC_2L);
        assert!(silk_edges(&s, "b", &plain, Scope::All).is_empty());
        let file: crate::board::rules::RulesFile =
            serde_json::from_str(r#"{"defaults":{"silk_to_edge_nm":300000}}"#).unwrap();
        let f = silk_edges(&s, "b", &rules_with(file, &[]), Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::SilkOffBoard);
        assert_eq!(f[0].details["rule_nm"], 300_000);
        assert_eq!(f[0].details["outside"], false);
        // ryueda 16.D: an `edge_clearance_by.silk` entry holds silk too.
        let file: crate::board::rules::RulesFile =
            serde_json::from_str(r#"{"defaults":{"edge_clearance_by":{"silk":300000}}}"#).unwrap();
        let f = silk_edges(&s, "b", &rules_with(file, &[]), Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["rule_nm"], 300_000);
        assert_eq!(f[0].details["rule_kind"], "edge_clearance_by.silk");
        assert_eq!(f[0].details["rule"], "board");
    }

    #[test]
    fn silk_across_or_past_the_outline_is_a_warning() {
        // #1280: a 20 by 10 mm board; R1 inside, R2 across the right edge,
        // R3 wholly outside it.
        let mut s = board(20 * MM, 10 * MM);
        s.designator("R1", (5 * MM, 5 * MM), "silk.top")
            .designator("R2", (19 * MM + 500 * UM, 5 * MM), "silk.top")
            .designator("R3", (25 * MM, 5 * MM), "silk.bottom");
        let f = silk_edges(&s, "b", &Rules::plain(&preset::JLC_2L), Scope::All);
        let got: Vec<(&str, bool)> = f
            .iter()
            .map(|x| (x.refs[0].as_str(), x.details["outside"].as_bool().unwrap()))
            .collect();
        assert_eq!(got, [("b:R2", false), ("b:R3", true)], "{f:?}");
        assert!(
            f.iter()
                .all(|x| x.code == Code::SilkOffBoard && x.severity == Severity::Warning)
        );
        assert_eq!(f[1].details["layer"], "silk.bottom");
    }

    #[test]
    fn a_drawing_past_the_outline_is_a_warning_and_footprint_art_is_not() {
        let mut s = board(20 * MM, 10 * MM);
        let text =
            crate::board::text::centred("EDGE", [19 * MM, 9 * MM], 0, [MM, MM], 150 * UM, false)
                .unwrap();
        let silk = s.layers.entry("silk.top".into()).or_default();
        silk.push(("b:drawing/t1".into(), std::sync::Arc::new(text.clone())));
        // A part's own art across the edge: an edge connector's, on purpose.
        silk.push(("b:J1".into(), std::sync::Arc::new(text)));
        let f = silk_edges(&s, "b", &Rules::plain(&preset::JLC_2L), Scope::All);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].refs, ["b:drawing/t1"]);
    }

    #[test]
    fn designators_on_opposite_sides_dont_overlap() {
        let mut s = board(20 * MM, 10 * MM);
        s.designator("R1", (5 * MM, 5 * MM), "silk.top").designator(
            "R2",
            (5 * MM, 5 * MM),
            "silk.bottom",
        );
        assert!(silk_overlap(&s, "b", &Rules::plain(&preset::JLC_2L), Scope::All).is_empty());
    }

    #[test]
    fn courtyards_on_opposite_sides_dont_overlap() {
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("u1", (5 * MM, 5 * MM), (4 * MM, 4 * MM), false)
            .courtyard("u2", (6 * MM, 5 * MM), (4 * MM, 4 * MM), false);
        assert_eq!(
            courtyards(
                &connect::connect("b", &s),
                &s,
                "b",
                &Rules::plain(P),
                crate::board::drc::Scope::All
            )
            .len(),
            1
        );
        s.courtyards[1].bottom = true;
        assert!(
            courtyards(
                &connect::connect("b", &s),
                &s,
                "b",
                &Rules::plain(P),
                crate::board::drc::Scope::All
            )
            .is_empty()
        );
        s.courtyards[0].bottom = true;
        assert_eq!(
            courtyards(
                &connect::connect("b", &s),
                &s,
                "b",
                &Rules::plain(P),
                crate::board::drc::Scope::All
            )
            .len(),
            1
        );
    }

    #[test]
    fn copper_near_a_hole_it_isnt_joined_to() {
        let p = preset::JLC_2L;
        let run = |s: &BoardShapes| {
            hole_clearance(
                &connect::connect("b", s),
                s,
                &Rules::plain(&p),
                crate::board::drc::Scope::All,
            )
        };
        // A track of another net passing a via's barrel on an inner layer,
        // a nanometre inside the rule and exactly at it.
        for (gap, found) in [
            (p.via_hole_clearance_nm - 1, 1),
            (p.via_hole_clearance_nm, 0),
        ] {
            let mut s = board(20 * MM, 10 * MM);
            s.layers(4);
            s.blind("v1", "a", (10 * MM, 5 * MM), 300 * UM, 600 * UM, (0, 1));
            // Layer in2 is outside the via's span: nothing there. Layer in1 is inside
            // it, but the via has its own disc there: keep the track clear of the disc
            // by using a via whose ring is narrower than the rule.
            let y = 5 * MM + 150 * UM + gap + 125 * UM;
            s.track(
                "t1",
                "b",
                CopperLayer::Inner(1),
                250 * UM,
                &[(2 * MM, y), (18 * MM, y)],
            );
            s.vias[0].diameter_nm = 320 * UM;
            s.vias[0].shape = std::sync::Arc::new(crate::board::shapes::disc(
                ryu_board::geom::Point::new(10 * MM, 5 * MM),
                320 * UM,
            ));
            let f = run(&s);
            assert_eq!(f.len(), found, "gap {gap}: {f:?}");
            if found == 1 {
                assert_eq!(f[0].code, Code::DrcHoleClearance);
                assert_eq!(f[0].refs, ["b:track/t1", "b:via/v1#hole"]);
                assert_eq!(f[0].details["layer"], "copper.in1");
                assert_eq!(f[0].details["distance_nm"], gap);
                assert_eq!(f[0].details["rule_nm"], p.via_hole_clearance_nm);
            }
        }
        // An unplated hole beside a top track: the NPTH rule.
        let mut s = board(20 * MM, 10 * MM);
        let y = 5 * MM + 500 * UM + p.npth_hole_clearance_nm - 1 + 125 * UM;
        s.hole("h1", (10 * MM, 5 * MM), 1000 * UM).track(
            "t1",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, y), (18 * MM, y)],
        );
        let f = run(&s);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["rule_nm"], p.npth_hole_clearance_nm);
        // A through pad's own copper, and a track of its own net touching it, are not findings.
        let mut s = board(20 * MM, 10 * MM);
        s.through(
            "j1",
            "1",
            (10 * MM, 5 * MM),
            1700 * UM,
            1000 * UM,
            Some("a"),
        )
        .track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        );
        assert!(run(&s).is_empty(), "{:?}", run(&s));
    }

    #[test]
    fn inner_layers_take_the_inner_pth_hole_clearance() {
        // A through pad (1.1 mm, 1.0 mm drill) on four layers, and tracks of
        // another net 290 µm from its wall on in1 and on top.
        let at = (10 * MM, 5 * MM);
        let y = at.1 + 500 * UM + 290 * UM + 125 * UM;
        let mut s = board(20 * MM, 10 * MM);
        s.through("j1", "1", at, 1100 * UM, 1000 * UM, Some("a"))
            .layers(4);
        s.track(
            "ti",
            "b",
            CopperLayer::Inner(1),
            250 * UM,
            &[(2 * MM, y), (18 * MM, y)],
        )
        .track(
            "tt",
            "c",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, y), (18 * MM, y)],
        );
        let conn = connect::connect("b", &s);
        let f = hole_clearance(
            &conn,
            &s,
            &Rules::plain(&preset::JLC_4L),
            crate::board::drc::Scope::All,
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].refs, ["b:j1/1#hole", "b:track/ti"]);
        assert_eq!(f[0].details["rule_nm"], 300 * UM);
        assert!(
            hole_clearance(
                &conn,
                &s,
                &Rules::plain(&preset::JLC_2L),
                crate::board::drc::Scope::All
            )
            .is_empty()
        );
    }

    #[test]
    fn a_matrix_entry_raises_only_its_kinds() {
        use serde_json::json;
        // A via and a track of net b, each 150 µm from an SMD pad of net a.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("c1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .via(
                "v1",
                "b",
                (5 * MM + 300 * UM + 150 * UM + 300 * UM, 5 * MM),
                300 * UM,
                600 * UM,
            )
            .smd(
                "c2",
                "1",
                (15 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .track(
                "t1",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[
                    (14 * MM, 5 * MM + 300 * UM + 150 * UM + 100 * UM),
                    (16 * MM, 5 * MM + 550 * UM),
                ],
            );
        let conn = connect::connect("b", &s);
        let f: super::super::rules::RulesFile =
            serde_json::from_value(json!({"defaults": {"clearance_by": {"smd_pad/via": 200000}}}))
                .unwrap();
        let rules = rules_with(f, &[]);
        let found = clearance(&conn, &rules, Scope::All);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].refs.contains(&"b:via/v1".to_owned()));
        assert_eq!(
            (
                found[0].details["rule_nm"].as_i64(),
                found[0].details["rule"].as_str()
            ),
            (Some(200_000), Some("board"))
        );
        // In the dirty scope, the same.
        let mut d = Dirty::default();
        d.keys.insert(Key::Via("v1".into(), 0));
        assert_eq!(clearance(&conn, &rules, Scope::Dirty(&d)).len(), 1);
    }

    #[test]
    fn a_via_near_its_own_pad_is_a_same_net_finding_and_touching_isnt() {
        // jlc-2l: the default smd_pad/via need is 0.10 mm.
        let mut s = board(20 * MM, 10 * MM);
        s.smd(
            "c1",
            "1",
            (5 * MM, 5 * MM),
            (600 * UM, 600 * UM),
            Some("gnd"),
        )
        // 60 µm from the pad: under 0.10 mm.
        .via(
            "near",
            "gnd",
            (5 * MM + 300 * UM + 60 * UM + 300 * UM, 5 * MM),
            300 * UM,
            600 * UM,
        )
        .smd(
            "c2",
            "1",
            (15 * MM, 5 * MM),
            (600 * UM, 600 * UM),
            Some("gnd"),
        )
        // 150 µm from it: clear.
        .via(
            "far",
            "gnd",
            (15 * MM + 300 * UM + 150 * UM + 300 * UM, 5 * MM),
            300 * UM,
            600 * UM,
        )
        // Touching c2's other side: joined, never judged.
        .via(
            "on",
            "gnd",
            (15 * MM - 300 * UM - 300 * UM, 5 * MM),
            300 * UM,
            600 * UM,
        )
        // Another part's pad 60 µm from c1's (same net): no default.
        .smd(
            "c3",
            "1",
            (5 * MM, 5 * MM + 300 * UM + 60 * UM + 300 * UM),
            (600 * UM, 600 * UM),
            Some("gnd"),
        );
        let conn = connect::connect("b", &s);
        let rules = Rules::plain(&preset::JLC_2L);
        let found = same_net(&conn, &rules, Scope::All);
        let refs: Vec<&Vec<String>> = found.iter().map(|f| &f.refs).collect();
        assert_eq!(
            refs,
            [&vec!["b:c1/1".to_owned(), "b:via/near".to_owned()]],
            "{found:#?}"
        );
        let f = &found[0];
        assert_eq!(f.code, Code::DrcSameNetSpacing);
        assert_eq!(f.severity, Severity::Error);
        assert_eq!(f.details["distance_nm"], 60_000);
        assert_eq!(f.details["rule_nm"], 100_000);
        assert_eq!(f.details["kinds"], "smd_pad/via");
        assert_eq!(f.details["rule"], "preset:jlc-2l");
        assert_eq!(f.details["rule_kind"], "same_net");
        // In a dirty scope: only the pairs with a dirty end.
        let mut d = Dirty::default();
        d.keys.insert(Key::Via("far".into(), 0));
        assert!(same_net(&conn, &rules, Scope::Dirty(&d)).is_empty());
        let mut d = Dirty::default();
        d.keys.insert(Key::Via("near".into(), 0));
        assert_eq!(same_net(&conn, &rules, Scope::Dirty(&d)).len(), 1);
        // A board rule of smd_pad/smd_pad judges c1 and c3 too.
        let f: super::super::rules::RulesFile =
            serde_json::from_value(json!({"defaults": {"same_net": {"smd_pad/smd_pad": 100000}}}))
                .unwrap();
        let found = same_net(&conn, &rules_with(f, &[]), Scope::All);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(
            found
                .iter()
                .any(|f| f.details["kinds"] == "smd_pad/smd_pad")
        );
    }

    fn rules_with(f: super::super::rules::RulesFile, class_of: &[(&str, &str)]) -> Rules {
        Rules::from_parts(
            Arc::new(preset::JLC_2L),
            Some(f),
            class_of
                .iter()
                .map(|(n, c)| ((*n).to_owned(), crate::id::Id::parse(c, "class").unwrap()))
                .collect(),
        )
    }

    /// #2382: a run at both limits and a nanometre past each, across two
    /// tracks, split by a via, and with no rule.
    #[test]
    fn a_neck_is_judged_by_its_width_and_its_length() {
        let rules = |neck: Value| {
            let f: super::super::rules::RulesFile = serde_json::from_value(json!({
                "defaults": {"track_width_nm": 300_000, "neck": neck}
            }))
            .unwrap();
            rules_with(f, &[])
        };
        let within = || json!({"width_min_nm": 200_000, "length_max_nm": 3 * MM});
        // Wide, two necked tracks of 3 mm together, wide.
        let shapes = |w: i64, via: bool, extra: i64| {
            let mut s = board(20 * MM, 10 * MM);
            let y = 5 * MM;
            s.track(
                "t1",
                "a",
                CopperLayer::Top,
                300 * UM,
                &[(2 * MM, y), (5 * MM, y)],
            );
            s.track("n1", "a", CopperLayer::Top, w, &[(5 * MM, y), (6 * MM, y)]);
            s.track(
                "n2",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(6 * MM, y), (8 * MM + extra, y)],
            );
            s.track(
                "t2",
                "a",
                CopperLayer::Top,
                300 * UM,
                &[(8 * MM + extra, y), (12 * MM, y)],
            );
            if via {
                s.via("v", "a", (6 * MM, y), 600 * UM, 300 * UM);
            }
            s
        };
        let found = |s: &BoardShapes, r: &Rules| {
            let mut f = widths(s, "b", r, Scope::All);
            f.extend(track_necks(s, "b", r, Scope::All));
            f
        };
        let r = rules(within());
        assert!(found(&shapes(200 * UM, false, 0), &r).is_empty());
        for (w, extra, broke) in [
            (200 * UM - 1, 0, json!(["width"])),
            (200 * UM, 1, json!(["length"])),
            (200 * UM - 1, 1, json!(["width", "length"])),
        ] {
            let f = found(&shapes(w, false, extra), &r);
            assert_eq!(codes(&f), [Code::DrcNeck], "{f:?}");
            assert_eq!(f[0].refs, ["b:track/n1", "b:track/n2"]);
            assert_eq!(f[0].details["broke"], broke);
            assert_eq!(f[0].details["width_nm"], w);
            assert_eq!(f[0].details["length_nm"], 3 * MM + extra);
            assert_eq!(f[0].details["rule"], "board");
        }
        // A via between them: two runs, each short enough.
        assert!(found(&shapes(200 * UM, true, MM / 2), &r).is_empty());
        let f = found(&shapes(200 * UM, true, MM + 1), &r);
        assert_eq!(codes(&f), [Code::DrcNeck], "{f:?}");
        assert_eq!(f[0].refs, ["b:track/n2"]);
        // No rule: each track is under its least width.
        let f = found(&shapes(200 * UM, false, 0), &rules(Value::Null));
        assert_eq!(codes(&f), [Code::DrcTrackWidth, Code::DrcTrackWidth]);
        // Under what the fab makes, whatever the neck rule says.
        let thin = preset::JLC_2L.track_width_min_nm - 1;
        let f = found(
            &shapes(thin, false, 0),
            &rules(json!({"width_min_nm": 1, "length_max_nm": 9 * MM})),
        );
        assert_eq!(codes(&f), [Code::DrcTrackWidth], "{f:?}");
        assert_eq!(f[0].refs, ["b:track/n1"]);
        // What lies in the net's own pad isn't in the length.
        let mut s = shapes(200 * UM, false, 1);
        s.smd("r1", "1", (8 * MM, 5 * MM), (400 * UM, 400 * UM), Some("a"));
        assert!(found(&s, &r).is_empty());
    }

    /// #2385: a nanometre either side of a layer's width and a pair's,
    /// and the finding names the setting.
    #[test]
    fn a_layers_width_and_a_pairs_width_are_judged() {
        let f: super::super::rules::RulesFile = serde_json::from_value(json!({"classes": {
            "sig": {"layers": {"top": {"track_width_nm": 200_000}}},
            "usb": {"pair": {"width_nm": 180_000},
                    "layers": {"bottom": {"pair": {"width_nm": 220_000}}}}
        }}))
        .unwrap();
        let mut rules = rules_with(f, &[("a", "sig"), ("dp", "usb"), ("dn", "usb")]);
        for (a, b, p) in [
            ("dp", "dn", crate::conn::Polarity::P),
            ("dn", "dp", crate::conn::Polarity::N),
        ] {
            rules.pair_of.insert(a.into(), (b.into(), p));
        }
        let (top, bottom) = (CopperLayer::Top, CopperLayer::Bottom);
        for (net, layer, least, rule) in [
            ("a", top, 200_000, "class:sig layers.top.track_width"),
            ("dp", top, 180_000, "class:usb pair.width"),
            ("dn", bottom, 220_000, "class:usb layers.bottom.pair.width"),
        ] {
            for (w, found) in [(least - 1, true), (least, false), (least + 1, false)] {
                let mut s = board(20 * MM, 10 * MM);
                s.track("t1", net, layer, w, &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)]);
                let got = widths(&s, "b", &rules, Scope::All);
                assert_eq!(got.len(), usize::from(found), "{net} {w}: {got:?}");
                if found {
                    assert_eq!(got[0].details["rule"], rule);
                    assert_eq!(got[0].details["rule_nm"], least);
                }
            }
        }
        // The class's layer width is that layer's only.
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            bottom,
            199_999,
            &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
        );
        assert!(widths(&s, "b", &rules, Scope::All).is_empty());
    }

    #[test]
    fn a_class_clearance_judges_its_pairs_and_no_others() {
        // Two pairs of tracks, each 150 µm apart edge to edge: a-b (b of
        // class power, 200 µm) and c-d (no class: the preset's 100 µm).
        let mut s = board(20 * MM, 10 * MM);
        let y = |k: i64| 2 * MM + k * (250 * UM + 150 * UM);
        s.track(
            "ta",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, y(0)), (18 * MM, y(0))],
        )
        .track(
            "tb",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, y(1)), (18 * MM, y(1))],
        )
        .track(
            "tc",
            "c",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, y(4)), (18 * MM, y(4))],
        )
        .track(
            "td",
            "d",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, y(5)), (18 * MM, y(5))],
        );
        let conn = connect::connect("b", &s);
        let mut f = super::super::rules::RulesFile::default();
        f.classes.insert(
            crate::id::Id::parse("power", "class").unwrap(),
            super::super::rules::RuleSet {
                clearance_nm: Some(200 * UM),
                ..Default::default()
            },
        );
        let r = rules_with(f, &[("b", "power")]);
        let got = clearance(&conn, &r, crate::board::drc::Scope::All);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].refs, ["b:track/ta", "b:track/tb"]);
        assert_eq!(got[0].details["rule_nm"], 200 * UM);
        assert_eq!(got[0].details["rule"], "class:power");
        // Without rules: nothing (150 µm clears 100 µm), as stage 5.
        let plain = rules_with(super::super::rules::RulesFile::default(), &[]);
        assert!(clearance(&conn, &plain, crate::board::drc::Scope::All).is_empty());
    }

    #[test]
    fn a_board_width_rule_and_a_courtyard_clearance() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            150 * UM,
            &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)],
        )
        .courtyard("u1", (5 * MM, 7 * MM), (2 * MM, 2 * MM), false)
        .courtyard("u2", (7 * MM + 100 * UM, 7 * MM), (2 * MM, 2 * MM), false);
        let mut f = super::super::rules::RulesFile::default();
        f.defaults.track_width_nm = Some(200 * UM);
        f.defaults.courtyard_clearance_nm = Some(150 * UM);
        let r = rules_with(f, &[]);
        let w = widths(&s, "b", &r, super::Scope::All);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].details["rule_nm"], 200 * UM);
        let c = courtyards(
            &connect::connect("b", &s),
            &s,
            "b",
            &r,
            crate::board::drc::Scope::All,
        );
        assert_eq!(
            c.iter()
                .filter(|x| x.code == Code::DrcCourtyardOverlap)
                .count(),
            1,
            "{c:?}"
        );
        // 100 µm apart and no rule: no overlap, as today.
        assert!(
            courtyards(
                &connect::connect("b", &s),
                &s,
                "b",
                &rules_with(super::super::rules::RulesFile::default(), &[]),
                Scope::All
            )
            .is_empty()
        );
    }

    /// ryueda 27.A: a scoped rule's hole clearance is sought as far as it
    /// asks, not only as far as the preset's or the board's, and follows
    /// what the hole and the copper are.
    #[test]
    fn a_scoped_hole_clearance_reaches_past_the_floor() {
        let mut s = board(20 * MM, 10 * MM);
        s.via("v1", "a", (10 * MM, 5 * MM), 300 * UM, 320 * UM);
        // Its edge a millimetre from the hole's wall.
        let y = 5 * MM + 150 * UM + MM + 125 * UM;
        s.track(
            "t1",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(5 * MM, y), (15 * MM, y)],
        );
        let conn = connect::connect("b", &s);
        let found = |scope: serde_json::Value| {
            let f = serde_json::from_value(json!({"scoped": {"x": {"priority": 1,
                "scope": scope, "set": {"hole_clearance_nm": 1_200_000}}}}))
            .unwrap();
            hole_clearance(&conn, &s, &rules_with(f, &[]), Scope::All)
        };
        for scope in [
            json!({"everything": true}),
            json!({"net": "a"}),
            json!({"net": "b"}),
            json!({"kind": "hole"}),
            json!({"kind": "track"}),
        ] {
            let got = found(scope.clone());
            assert_eq!(got.len(), 1, "{scope}: {got:?}");
            assert_eq!(got[0].details["rule"], "rule:x", "{scope}");
        }
        for scope in [json!({"net": "c"}), json!({"kind": "smd_pad"})] {
            assert!(found(scope.clone()).is_empty(), "{scope}");
        }
    }

    /// ryueda 27.A: every code a board's rules give is judged whole or has
    /// one row saying how an edit keeps it, and every row reads something
    /// an edit accounts for.
    #[test]
    fn each_kept_code_has_one_row() {
        let given = |c: &Code| {
            RAISES.contains(c)
                || crate::board::lint::is_lint(*c)
                || super::super::controlled::CODES.contains(c)
        };
        for (i, r) in KEPT.iter().enumerate() {
            assert!(
                !KEPT[..i].iter().any(|x| x.code == r.code),
                "{:?} twice",
                r.code
            );
            assert!(given(&r.code), "{:?} is no board code", r.code);
            assert!(!r.reads.is_empty(), "{:?} reads nothing", r.code);
        }
        // Impedance's rows are the codes its rule gives.
        let impedance: Vec<Code> = (KEPT.iter())
            .filter(|r| r.keep == Keep::Impedance)
            .map(|r| r.code)
            .collect();
        assert_eq!(impedance, super::super::controlled::CODES);
        // The rest are judged whole: a code that joins them, or leaves them
        // for the table, is a decision made here.
        let whole: Vec<Code> = (Code::ALL.iter().copied())
            .filter(|c| given(c) && keep_of(*c).is_none())
            .collect();
        assert_eq!(whole, WHOLE, "judged whole");
    }

    #[test]
    fn a_board_hole_clearance_raises_the_floor() {
        // A via of a and a track of b 250 µm from its wall on in1.
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4);
        s.via("v1", "a", (10 * MM, 5 * MM), 300 * UM, 320 * UM);
        let y = 5 * MM + 150 * UM + 250 * UM + 125 * UM;
        s.track(
            "t1",
            "b",
            CopperLayer::Inner(1),
            250 * UM,
            &[(2 * MM, y), (18 * MM, y)],
        );
        let conn = connect::connect("b", &s);
        let mut f = super::super::rules::RulesFile::default();
        f.defaults.hole_clearance_nm = Some(300 * UM);
        let got = hole_clearance(
            &conn,
            &s,
            &rules_with(f, &[]),
            crate::board::drc::Scope::All,
        );
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].details["rule_nm"], 300 * UM);
        assert_eq!(got[0].details["rule"], "board");
        assert!(
            hole_clearance(
                &conn,
                &s,
                &Rules::plain(&preset::JLC_2L),
                crate::board::drc::Scope::All
            )
            .is_empty()
        );
    }

    /// Measuring at each distance only the holes it is the rule of finds
    /// what measuring every hole at every distance did, in its order: vias,
    /// plated and unplated pads and board holes with tracks about them, by
    /// the presets and by rules of the board's, whole and in a dirty scope.
    #[test]
    fn each_kind_of_hole_is_asked_its_own_distance_alone() {
        let rules: Vec<Rules> = [
            json!({}),
            json!({"defaults": {"hole_clearance_nm": 250 * UM}}),
            json!({"scoped": {"wide": {
                "priority": 1, "scope": {"net": "a"}, "set": {"hole_clearance_nm": 350 * UM},
            }}}),
        ]
        .into_iter()
        .flat_map(|f| {
            [preset::JLC_2L, preset::JLC_4L].map(|p| {
                let f = serde_json::from_value(f.clone()).unwrap();
                Rules::from_parts(Arc::new(p), Some(f), Default::default())
            })
        })
        .collect();
        let (mut found, mut passed) = ([0usize; 4], 0usize);
        for seed in 0..1500u64 {
            let mut g = ryu_board::testing::Lcg::new(0x401e_0000 + seed);
            let mut s = board(40 * MM, 40 * MM);
            s.layers(4);
            for i in 0..16i64 {
                let at = ((5 + 10 * (i % 4)) * MM, (5 + 10 * (i / 4)) * MM);
                let net = ["a", "b"][g.range(0, 1) as usize];
                let d = [300, 800, 1_000][g.range(0, 2) as usize] * UM;
                match g.range(0, 3) {
                    0 => s.via(&format!("v{i}"), net, at, d, d + 100 * UM),
                    1 => s.hole(&format!("h{i}"), at, d),
                    kind => {
                        let side = d + 100 * UM;
                        s.through(&format!("U{i}"), "1", at, side, d, Some(net));
                        s.holes.last_mut().unwrap().plated = kind == 2;
                        &mut s
                    }
                };
                // Tracks past it, most nearer than some kind's distance.
                for k in 0..3i64 {
                    let off = d / 2 + 50 * UM + g.range(50, 400) * UM + g.range(-1, 1);
                    let layer = [CopperLayer::Top, CopperLayer::Inner(1), CopperLayer::Bottom]
                        [g.range(0, 2) as usize];
                    let y = at.1 + if g.coin() { off } else { -off };
                    s.track(
                        &format!("t{i}x{k}"),
                        ["a", "b"][g.range(0, 1) as usize],
                        layer,
                        100 * UM,
                        &[(at.0 - 2 * MM, y), (at.0 + 2 * MM, y)],
                    );
                }
            }
            let c = connect::connect("b", &s);
            let mut d = Dirty::default();
            let l = &c.built.layout;
            for k in l.items.keys().chain(l.holes.keys()) {
                if g.range(0, 3) == 0 {
                    d.refs.insert(c.built.reference(k));
                    d.keys.insert(k.clone());
                }
            }
            for (n, rules) in rules.iter().enumerate() {
                for scope in [Scope::All, Scope::Dirty(&d)] {
                    let got = hole_clearance(&c, &s, rules, scope);
                    let want = hole_clearance_from(&c, &s, rules, scope, |layer, r, asked| {
                        let all = match scope {
                            Scope::All => c.copper.hole_clearance(layer, r),
                            Scope::Dirty(d) => c.copper.hole_clearance_of(layer, r, &d.keys),
                        };
                        passed += all.iter().filter(|x| !asked(&x.hole)).count();
                        all
                    });
                    assert_eq!(got, want, "seed {seed}, rules {n}");
                    for f in &got {
                        let pad = f
                            .refs
                            .iter()
                            .any(|r| r.starts_with("b:U") && r.ends_with("#hole"));
                        let via = f
                            .refs
                            .iter()
                            .any(|r| r.starts_with("b:via/") && r.ends_with("#hole"));
                        let plated = f.details["plated"] == true;
                        found[match (via, pad, plated) {
                            (true, ..) => 0,
                            (_, true, true) => 1,
                            (_, true, false) => 2,
                            _ => 3,
                        }] += 1;
                    }
                }
            }
        }
        assert!(
            found.iter().all(|n| *n > 100) && passed > 1_000,
            "{found:?} found of vias, plated pads, unplated ones and holes; {passed} passed over"
        );
    }

    /// The kept pour gaps of hole clearance through edits that plate a
    /// pad's hole or stop plating it, so that another distance asks for
    /// it: both distances' entries are a whole check's after every edit,
    /// and the findings what measuring every hole finds of the dirty.
    #[test]
    fn a_hole_plated_or_not_keeps_the_gaps_of_both_distances() {
        use crate::board::pour::{Pour, PourInfo};
        let mut q: Preset = P.clone();
        if std::env::var("RV_NPTH").is_ok() {
            q.npth_hole_clearance_nm = 320_000;
        }
        let rules = Rules::plain(&q);
        let mut g = ryu_board::testing::Lcg::new(0x401e_5eed + std::env::var("RV_SEED").map_or(0u64, |s| s.parse().unwrap()));
        // Every hole beside a place of each layer's pour, 150 to 350 µm
        // off its wall; the odd ones vias', the even ones pads'.
        let offs: Vec<i64> = (0..32).map(|_| g.range(150, 350) * UM).collect();
        let board_of = |plated: u32, moved: i64| {
            let mut s = board(40 * MM, 40 * MM);
            s.layers(4);
            let mut regions = [Vec::new(), Vec::new()];
            for i in 0..16i64 {
                let at = ((5 + 10 * (i % 4)) * MM, (5 + 10 * (i / 4)) * MM);
                let net = ["a", "b"][(i / 2 % 2) as usize];
                if i % 2 == 1 {
                    s.via(&format!("v{i}"), net, at, 300 * UM, 400 * UM);
                } else {
                    s.through(&format!("U{i}"), "1", at, 400 * UM, 300 * UM, Some(net));
                    s.holes.last_mut().unwrap().plated = plated >> i & 1 == 1;
                }
                for (l, regions) in regions.iter_mut().enumerate() {
                    let off = offs[(2 * i) as usize + l] + if i == moved { 20 * UM } else { 0 };
                    regions.push(Arc::new(crate::board::testing::rect(
                        ryu_board::geom::Point::new(at.0 + 150 * UM + off + MM, at.1),
                        2 * MM,
                        2 * MM,
                    )));
                }
            }
            for (l, regions) in regions.into_iter().enumerate() {
                s.pours.push(PourInfo {
                    drawn: Default::default(),
                    id: crate::id::Id::parse(&format!("p{l}"), "pour").unwrap(),
                    net: "p".into(),
                    whole: false,
                    layer: l,
                    rules: rules.pour(&Pour::whole("p", CopperLayer::Top)),
                    polygons: Default::default(),
                    places: (0..regions.len() as u32).map(|n| (0, 0, n)).collect(),
                    regions,
                    islands_removed: 0,
                    uncertain: vec![],
                    thermals: vec![],
                    tiled: Default::default(),
                    grown: Default::default(),
                    summed: Default::default(),
                    source: [0; 32],
                    area: None,
                    after: Vec::new(),
                });
            }
            s
        };
        let cache = |last: PourGaps, measured: Option<BTreeSet<Key>>| PourCache {
            last: std::sync::Mutex::new(last),
            measured,
            made: Default::default(),
        };
        let mut plated = 0x5555u32;
        let mut c = connect::connect("b", &board_of(plated, -1));
        let whole = |c: &Connectivity, s: &BoardShapes| {
            let p = cache(PourGaps::default(), None);
            let f = hole_clearance_by(c, s, &rules, Scope::All, Some(&p));
            (f, p.made.into_inner().unwrap())
        };
        let (_, mut held) = whole(&c, &board_of(plated, -1));
        let (mut went, mut came, mut found, mut reused) = (0, 0, 0, 0);
        for step in 0..120 {
            // A pad or two plated or not, and now and then a place of the
            // pours moved too.
            for _ in 0..1 + g.range(0, 1) {
                plated ^= 1 << (2 * g.range(0, 7));
            }
            let s = board_of(plated, if g.coin() { g.range(0, 15) } else { -1 });
            let ch = c.apply("b", &s).unwrap();
            let mut moved = ch.keys.clone();
            moved.extend(ch.resolved);
            let mut d = Dirty {
                keys: ch.keys,
                refs: ch.refs,
                moved: Some(moved),
                ..Dirty::default()
            };
            // Widened by reference, as an edit's check widens it.
            let l = &c.built.layout;
            for k in l.items.keys().chain(l.holes.keys()) {
                if d.refs.contains(&c.built.reference(k)) {
                    d.keys.insert(k.clone());
                }
            }
            let was = (held.of_holes(200_000), held.of_holes(280_000));
            let p = cache(held, PourCache::measured(&d));
            let scope = Scope::Dirty(&d);
            let got = hole_clearance_by(&c, &s, &rules, scope, Some(&p));
            let want = hole_clearance_from(&c, &s, &rules, scope, |layer, r, _| {
                c.copper.hole_clearance_of(layer, r, &d.keys)
            });
            assert_eq!(got, want, "step {step}");
            found += got.len();
            held = p.made.into_inner().unwrap();
            let (_, fresh) = whole(&c, &s);
            if let Some(what) = held.differs_from(&fresh) {
                panic!("step {step}: {what} aren't a whole check's");
            }
            assert_eq!(held.entries(), fresh.entries(), "step {step}");
            reused += held.reused;
            let now = (held.of_holes(200_000), held.of_holes(280_000));
            assert!(now.0 > 0, "step {step}: no gaps at the vias' distance");
            came += usize::from(now.1 > was.1);
            went += usize::from(now.1 < was.1);
        }
        assert!(
            went > 5 && came > 5 && found > 40 && reused > 40,
            "{went} went, {came} came, {found} found, {reused} reused"
        );
    }

    /// A scoped rule's hole clearance is looked for as far as it asks, as
    /// the board's own is: past the preset's, the board's and the classes'
    /// it was silently not found.
    #[test]
    fn a_scoped_hole_clearance_is_looked_for_past_the_boards() {
        // A via of gnd and a track of b 700 µm from its wall on in1.
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4);
        s.via("v1", "gnd", (10 * MM, 5 * MM), 300 * UM, 320 * UM);
        let y = 5 * MM + 150 * UM + 700 * UM + 125 * UM;
        s.track(
            "t1",
            "b",
            CopperLayer::Inner(1),
            250 * UM,
            &[(2 * MM, y), (18 * MM, y)],
        );
        let conn = connect::connect("b", &s);
        let found = |f: super::super::rules::RulesFile| {
            let got = hole_clearance(
                &conn,
                &s,
                &rules_with(f, &[]),
                crate::board::drc::Scope::All,
            );
            got.iter()
                .map(|x| {
                    (
                        x.details["rule_nm"].clone(),
                        x.details["rule"].as_str().unwrap().to_owned(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let scoped = |scope: Value, nm: i64| -> super::super::rules::RulesFile {
            serde_json::from_value(json!({
                "defaults": {"hole_clearance_nm": 300 * UM},
                "scoped": {"wide": {
                    "priority": 1,
                    "scope": scope,
                    "set": {"hole_clearance_nm": nm},
                }},
            }))
            .unwrap()
        };
        let want = vec![(json!(800 * UM), "rule:wide".to_owned())];
        // Everything, the hole's net and the copper's.
        for scope in [
            json!({"everything": true}),
            json!({"net": "*gnd*"}),
            json!({"net": "b"}),
        ] {
            assert_eq!(found(scoped(scope.clone(), 800 * UM)), want, "{scope}");
            assert!(found(scoped(scope, 700 * UM)).is_empty());
        }
        assert!(found(scoped(json!({"net": "other"}), 800 * UM)).is_empty());
    }

    #[test]
    fn ids_ignore_reference_order_but_not_code_or_board() {
        let a = finding_id(Code::DrcClearance, "b", &["x".into(), "y".into()]);
        assert_eq!(
            a,
            finding_id(Code::DrcClearance, "b", &["y".into(), "x".into()])
        );
        assert_ne!(
            a,
            finding_id(Code::DrcHoleSpacing, "b", &["x".into(), "y".into()])
        );
        assert_ne!(
            a,
            finding_id(Code::DrcClearance, "c", &["x".into(), "y".into()])
        );
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn unplaced_orphaned_and_unsupported_placements_are_found() {
        let orphan =
            r#"{"at":[1000000,1000000],"format":1,"kind":"ryueda.placement","rotation_mdeg":0}"#;
        let (_d, mut p, id) = crate::board::shapes::tests::placed_with(&[(
            "boards/b/placements/zz9.json".into(),
            orphan.into(),
        )]);
        let first = p.boards[&id]
            .placements
            .keys()
            .find(|k| *k != "zz9")
            .cloned()
            .unwrap();
        p.boards.get_mut(&id).unwrap().placements.remove(&first);
        let design = p.boards[&id].board.item.as_ref().unwrap().design.clone();
        let (_, occs) = crate::board::occ::occurrences(&p, &design).unwrap();
        let s = crate::board::shapes::build(&p, &p.boards[&id]).unwrap();
        let f = placements("b", &p.boards[&id], &occs, &s);
        let codes: Vec<Code> = f.iter().map(|x| x.code).collect();
        assert_eq!(
            codes,
            [Code::BoardUnplaced, Code::BoardPlacementOrphan],
            "{f:?}"
        );
        assert_eq!(f[1].refs, ["b:zz9"]);
        assert!(f.iter().all(|x| x.severity == Severity::Error));
    }

    /// Findings name nets by their flattened names, keep the ID in
    /// `details.net` and add `net_name`; finding IDs don't move (ryueda
    /// 18.B, question 1979).
    #[test]
    fn findings_name_nets_by_name_and_keep_their_ids() {
        let names = |n: &str| -> String {
            match n {
                "a" => "SDA",
                "b" => "SCL",
                other => other,
            }
            .to_owned()
        };
        let mut s = two_and_one();
        s.net_names = Arc::new(
            [("a", "SDA"), ("b", "SCL")]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .into(),
        );
        let f = copper(&connect::connect("b", &s), false);
        let open = f.iter().find(|x| x.code == Code::NetOpen).unwrap();
        let id = open.details["net"].as_str().unwrap();
        assert_eq!(open.details["net_name"], names(id));
        assert!(
            open.message
                .starts_with(&format!("net {} is open", names(id))),
            "{}",
            open.message
        );
        assert_eq!(open.id, finding_id(Code::NetOpen, &open.board, &open.refs));
        // A short's nets by name too.
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        )
        .track(
            "t2",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(6 * MM, 5 * MM), (6 * MM, 8 * MM)],
        );
        let f = copper(&connect::connect("b", &s), true);
        let short = f.iter().find(|x| x.code == Code::NetShort).unwrap();
        for n in short.details["nets"].as_array().unwrap() {
            assert_eq!(n["net_name"], names(n["net"].as_str().unwrap()), "{n}");
        }
        assert!(
            short.message.contains("SDA") && short.message.contains("SCL"),
            "{}",
            short.message
        );
    }

    #[test]
    fn a_messages_nets_are_renamed_whole() {
        assert_eq!(
            renamed("net a is 5 nm long", "a", "SDA"),
            "net SDA is 5 nm long"
        );
        assert_eq!(renamed("net a's track", "a", "SDA"), "net SDA's track");
        assert_eq!(renamed("net ab is long", "a", "SDA"), "net ab is long");
        assert_eq!(renamed("net a/b", "a", "SDA"), "net a/b");
    }

    #[test]
    fn opens_shorts_and_mismatches_are_findings() {
        let s = two_and_one();
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetOpen]);
        assert_eq!(f[0].refs, ["b:r1/1", "b:r2/1"]);
        let next = &f[0].details["connections"][0];
        assert_eq!(next["distance_nm"], json!(8 * MM - 600 * UM));
        assert_eq!(next["a"], "b:r1/1");
        assert_eq!(next["a_layer"], "copper.top");

        let mut s = two_and_one();
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        )
        .track(
            "t2",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(6 * MM, 5 * MM), (6 * MM, 8 * MM)],
        );
        let f = copper(&connect::connect("b", &s), true);
        assert_eq!(codes(&f), [Code::NetShort]);
        assert_eq!(f[0].details["incomplete"], true);
        assert!(
            f[0].details["contacts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c == &json!(["b:r3/1", "b:track/t2"])),
            "{f:?}"
        );

        let mut s = two_and_one();
        s.track(
            "t1",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetClaimMismatch]);
        assert_eq!(f[0].severity, Severity::Error);
        assert_eq!(f[0].refs, ["b:track/t1"]);
    }

    /// #1451: dangling copper's trees span its net's pad islands, which
    /// the net's open spans too. One check keeps every island it measures
    /// (each dangling one's tree through the same store) and measures a
    /// pair once, only when it could be a tree's next link. Fresh and
    /// whole, each of limesdr-usb's dangling vias on GND without its pours
    /// (486 pad islands) measured the whole tree again, three minutes a
    /// via.
    #[test]
    fn dangling_copper_measures_its_nets_pad_islands_once() {
        let (h, d) = (10usize, 8usize);
        let mut s = board(60 * MM, 30 * MM);
        for i in 0..h as i64 {
            let (x, y) = (3 * MM + i * 5 * MM, 5 * MM + (i % 3) * 7 * MM);
            s.smd(
                &format!("r{i}"),
                "1",
                (x, y),
                (600 * UM, 600 * UM),
                Some("a"),
            );
        }
        for i in 0..d as i64 {
            s.via(
                &format!("v{i}"),
                "a",
                (5 * MM + i * 6 * MM, 26 * MM),
                300 * UM,
                600 * UM,
            );
        }
        let c = connect::connect("b", &s);
        let m = connect::Measured::default();
        let f = copper_in(&c, false, &m);
        let n = |code| f.iter().filter(|x| x.code == code).count();
        assert_eq!((n(Code::NetOpen), n(Code::CopperDangling)), (1, d), "{f:?}");
        assert_eq!(m.islands_kept(), h + d);
        // Each island measured against its few nearest: the whole table
        // would be h(h-1)/2 + d*h, a fresh tree per dangling island
        // d*h(h+1)/2 more (#1451).
        assert!(m.pairs_measured() <= 2 * (h + d), "{}", m.pairs_measured());
        // A second check, measuring afresh, finds the same.
        assert_eq!(f, copper(&c, false));
    }

    /// #1388: a via its track doesn't reach, and a track alone, of a net
    /// whose pads lie elsewhere, are copper_dangling where they lie; the
    /// via reached, a net with no pad, and a board missing pads, none.
    #[test]
    fn copper_reaching_none_of_its_nets_pads_is_dangling() {
        let base = || {
            let mut s = board(20 * MM, 10 * MM);
            s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
                .smd(
                    "r2",
                    "1",
                    (10 * MM, 5 * MM),
                    (600 * UM, 600 * UM),
                    Some("a"),
                )
                .track(
                    "t1",
                    "a",
                    CopperLayer::Top,
                    250 * UM,
                    &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
                )
                .via("v1", "a", (15 * MM, 5 * MM), 300 * UM, 600 * UM);
            s
        };
        let mut s = base();
        s.track(
            "t2",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(10 * MM, 5 * MM), (14 * MM, 5 * MM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::CopperDangling], "{f:?}");
        assert_eq!(f[0].severity, Severity::Error);
        assert_eq!(f[0].refs, ["b:via/v1"]);
        assert_eq!(f[0].details["net"], "a");
        assert_eq!(f[0].details["at"], json!([15 * MM, 5 * MM]));
        assert_eq!(
            f[0].details["layers"],
            json!(["copper.top", "copper.bottom"])
        );
        let next = &f[0].details["connections"][0];
        assert!(next["a"] == "b:via/v1" || next["b"] == "b:via/v1", "{next}");
        // Missing a placement's pads, nothing is judged.
        assert!(copper(&connect::connect("b", &s), true).is_empty());
        // The track reaching it: no finding.
        let mut s = base();
        s.track(
            "t2",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(10 * MM, 5 * MM), (15 * MM, 5 * MM)],
        );
        assert!(copper(&connect::connect("b", &s), false).is_empty());
        // A track off the via: one finding for both, at the via.
        let mut s = base();
        s.track(
            "t3",
            "a",
            CopperLayer::Bottom,
            250 * UM,
            &[(15 * MM, 5 * MM), (18 * MM, 5 * MM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::CopperDangling], "{f:?}");
        assert_eq!(f[0].refs, ["b:track/t3", "b:via/v1"]);
        assert_eq!(f[0].details["at"], json!([15 * MM, 5 * MM]));
        // A track alone: at its first point.
        let mut s = base();
        s.vias.clear();
        s.holes.clear();
        s.track(
            "t4",
            "a",
            CopperLayer::Bottom,
            250 * UM,
            &[(16 * MM, 2 * MM), (18 * MM, 2 * MM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::CopperDangling], "{f:?}");
        assert_eq!(f[0].refs, ["b:track/t4"]);
        assert_eq!(f[0].details["at"], json!([16 * MM, 2 * MM]));
        assert_eq!(f[0].details["layers"], json!(["copper.bottom"]));
        // A net with no pad on the board: no finding.
        let mut s = board(20 * MM, 10 * MM);
        s.via("v9", "z", (15 * MM, 5 * MM), 300 * UM, 600 * UM);
        assert!(copper(&connect::connect("b", &s), false).is_empty());
    }

    /// #1388: a GND pour on in1 touching no GND pad, alone or with a
    /// stitching via nothing else reaches, is GND's open (an untied pour)
    /// at the pour; the via routed to a pad ties it.
    #[test]
    fn an_untied_pour_is_its_nets_open() {
        use crate::board::pour::{Pour, PourInfo};
        let pour = || PourInfo {
            drawn: Default::default(),
            id: crate::id::Id::parse("p1", "pour").unwrap(),
            net: "gnd".into(),
            whole: true,
            layer: 1,
            rules: Rules::plain(P).pour(&Pour::whole("gnd", CopperLayer::Inner(1))),
            polygons: Default::default(),
            regions: vec![std::sync::Arc::new(crate::board::testing::rect(
                ryu_board::geom::Point::new(15 * MM, 5 * MM),
                4 * MM,
                4 * MM,
            ))],
            places: vec![(0, 0, 0)],
            islands_removed: 0,
            uncertain: vec![],
            thermals: vec![],
            tiled: Default::default(),
            grown: Default::default(),
            summed: Default::default(),
            source: [0; 32],
            area: None,
            after: Vec::new(),
        };
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .smd(
                "r1",
                "1",
                (2 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("gnd"),
            )
            .smd(
                "r2",
                "1",
                (10 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("gnd"),
            )
            .track(
                "t1",
                "gnd",
                CopperLayer::Top,
                250 * UM,
                &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
            );
        s.pours.push(pour());
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetOpen], "{f:?}");
        assert_eq!(f[0].refs, ["b:pour/p1"]);
        assert_eq!(f[0].details["net"], "gnd");
        // rect() starts at its bottom left corner.
        assert_eq!(f[0].details["at"], json!([13 * MM, 3 * MM]));
        assert_eq!(
            f[0].details["islands"][0]["pads"],
            json!(["b:r1/1", "b:r2/1"])
        );
        assert_eq!(f[0].details["islands"][1]["copper"], json!(["b:pour/p1"]));
        // A stitching via in it that nothing else reaches: still the open, both named.
        s.via("v1", "gnd", (15 * MM, 5 * MM), 300 * UM, 600 * UM);
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetOpen], "{f:?}");
        assert_eq!(f[0].refs, ["b:pour/p1", "b:via/v1"]);
        assert_eq!(f[0].details["at"], json!([13 * MM, 3 * MM]));
        // The via routed to r2: tied, no finding.
        s.track(
            "t2",
            "gnd",
            CopperLayer::Top,
            250 * UM,
            &[(10 * MM, 5 * MM), (15 * MM, 5 * MM)],
        );
        assert!(copper(&connect::connect("b", &s), false).is_empty());
        // A second piece of the now tied pour on its own: an island its fill
        // kept (`islands: keep`), isolated copper, not an open.
        s.pours[0]
            .regions
            .push(std::sync::Arc::new(crate::board::testing::rect(
                ryu_board::geom::Point::new(18 * MM, 8 * MM),
                MM,
                MM,
            )));
        s.pours[0].places.push((0, 0, 1));
        assert!(copper(&connect::connect("b", &s), false).is_empty());
        // A via in that piece, reaching nothing else: an open again (KiCad's
        // unconnected zone on lpddr4-test-board's In4).
        s.via("v2", "gnd", (18 * MM, 8 * MM), 300 * UM, 600 * UM);
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetOpen], "{f:?}");
        assert_eq!(f[0].refs, ["b:pour/p1", "b:via/v2"]);
    }

    const P: &Preset = &preset::JLC_2L;

    /// Pads of nets a and b `gap` apart, edge to edge.
    fn apart(gap: i64, b_net: &str) -> BoardShapes {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "r2",
                "1",
                (5 * MM + 600 * UM + gap, 5 * MM),
                (600 * UM, 600 * UM),
                Some(b_net),
            );
        s
    }

    #[test]
    fn clearance_fires_a_nanometre_under_the_rule() {
        let at = |gap, net: &str| {
            clearance(
                &connect::connect("b", &apart(gap, net)),
                &Rules::plain(P),
                crate::board::drc::Scope::All,
            )
        };
        assert!(at(P.clearance_nm, "b").is_empty());
        let f = at(P.clearance_nm - 1, "b");
        assert_eq!(codes(&f), [Code::DrcClearance]);
        assert_eq!(f[0].refs, ["b:r1/1", "b:r2/1"]);
        assert_eq!(f[0].details["distance_nm"], json!(P.clearance_nm - 1));
        assert_eq!(f[0].details["layer"], "copper.top");
        // Two islands of one net are its open, not a clearance finding.
        assert!(at(P.clearance_nm - 1, "a").is_empty());
    }

    /// #2791: a gap half a nanometre under its rule rounds to the rule, and
    /// its message and details still tell them apart; one a whole
    /// nanometre under reads as it did.
    #[test]
    fn a_gap_that_rounds_to_its_rule_says_its_decimals() {
        // An odd width reaches half a nanometre further.
        let at = |width: i64| {
            let mut s = board(20 * MM, 10 * MM);
            let y = 2 * MM + 125 * UM + P.clearance_nm + 125 * UM;
            s.track(
                "t1",
                "a",
                CopperLayer::Top,
                width,
                &[(2 * MM, 2 * MM), (8 * MM, 2 * MM)],
            )
            .track(
                "t2",
                "b",
                CopperLayer::Top,
                250 * UM,
                &[(2 * MM, y), (8 * MM, y)],
            );
            let c = connect::connect("b", &s);
            let rules = Rules::plain(P);
            let f = clearance(&c, &rules, Scope::All);
            let m = crate::board::measure::measure(&c, &s, &rules, "track/t1", "track/t2", None);
            (f, m.unwrap()["layers"][0].clone())
        };
        let (f, m) = at(250 * UM);
        assert!(f.is_empty() && m["distance_pm"].is_null(), "{m}");
        let rule = P.clearance_nm;
        let (f, m) = at(250 * UM + 1);
        let words = format!(
            "are {}.500 nm apart on copper.top, under the {rule} nm",
            rule - 1
        );
        assert!(f[0].message.contains(&words), "{}", f[0].message);
        for v in [&f[0].details, &m] {
            assert_eq!(v["distance_nm"], json!(rule), "{v}");
            assert_eq!(v["distance_pm"], json!(rule * 1000 - 500), "{v}");
        }
        assert_eq!(m["under"], true);
        let (f, m) = at(250 * UM + 2);
        let words = format!("are {} nm apart", rule - 1);
        assert!(f[0].message.contains(&words), "{}", f[0].message);
        assert!(f[0].details["distance_pm"].is_null() && m["distance_pm"].is_null());
    }

    #[test]
    fn a_copper_graphic_is_held_clear_of_another_nets_track() {
        // A netless 0.6 mm square; a 0.25 mm track of net b `gap` above it.
        let at = |gap: i64| {
            let mut s = board(20 * MM, 10 * MM);
            s.copper_graphic("u1", "g1", 0, (5 * MM, 5 * MM), (600 * UM, 600 * UM));
            let y = 5 * MM + 300 * UM + gap + 125 * UM;
            s.track(
                "t1",
                "b",
                CopperLayer::Top,
                250 * UM,
                &[(2 * MM, y), (8 * MM, y)],
            );
            clearance(&connect::connect("b", &s), &Rules::plain(P), Scope::All)
        };
        assert!(at(P.clearance_nm).is_empty());
        let f = at(P.clearance_nm - 1);
        assert_eq!(codes(&f), [Code::DrcClearance], "{f:?}");
        assert_eq!(f[0].refs, ["b:track/t1", "b:u1#graphic/g1"]);
        assert_eq!(f[0].details["layer"], "copper.top");
    }

    #[test]
    fn a_copper_graphic_touching_a_pad_takes_its_net() {
        // The graphic overlaps r1/1 (net a); a track 50 µm above it.
        let near = |net: &str| {
            let mut s = board(20 * MM, 10 * MM);
            s.smd("r1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
                .copper_graphic("u1", "g1", 0, (6 * MM, 5 * MM), (1600 * UM, 200 * UM));
            let y = 5 * MM + 100 * UM + 50 * UM + 125 * UM;
            // Net a's track starts on r1 (so it isn't copper on no pad,
            // #1388); net b's starts clear of it.
            let from = if net == "a" { 5 * MM } else { 6 * MM };
            s.track(
                "t1",
                net,
                CopperLayer::Top,
                250 * UM,
                &[(from, y), (9 * MM, y)],
            );
            let c = connect::connect("b", &s);
            (
                copper(&c, false),
                clearance(&c, &Rules::plain(P), Scope::All),
            )
        };
        let (cu, cl) = near("a");
        assert!(cu.is_empty() && cl.is_empty(), "{cu:?} {cl:?}");
        let (_, cl) = near("b");
        assert_eq!(codes(&cl), [Code::DrcClearance], "{cl:?}");
        assert_eq!(cl[0].refs, ["b:track/t1", "b:u1#graphic/g1"]);
    }

    /// A two-pad jumper `j1` on nets `a` and `b` (ryueda 16.E): pads 1 and
    /// 2 2 mm apart, joined by its own copper graphic when `bridge` is set.
    fn jumper(state: Option<crate::libcomp::JumperState>, bridge: bool) -> BoardShapes {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("j1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd("j1", "2", (4 * MM, 5 * MM), (600 * UM, 600 * UM), Some("b"));
        if bridge {
            s.copper_graphic("j1", "g1", 0, (3 * MM, 5 * MM), (1600 * UM, 200 * UM));
        }
        if let Some(state) = state {
            s.ties.push(super::super::shapes::TieInfo {
                occurrence: "j1".into(),
                owner: "b:j1".into(),
                state,
                pads: ["1", "2"]
                    .iter()
                    .zip(["a", "b"])
                    .map(|(n, net)| ((*n).into(), Some((*n).into()), Some(net.into())))
                    .collect(),
            });
        }
        s
    }

    /// ryueda 16.E (was "net ties aren't modelled", #1381): with no
    /// jumper, copper joining two nets' pads is a short, a graphic's as
    /// any other's; an open jumper's own bridge is a mismatch instead.
    #[test]
    fn an_open_jumpers_bridge_is_a_mismatch_and_a_plain_parts_is_a_short() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd("r2", "1", (4 * MM, 5 * MM), (600 * UM, 600 * UM), Some("b"))
            .copper_graphic("u1", "g1", 0, (3 * MM, 5 * MM), (1600 * UM, 200 * UM));
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
        let s = jumper(Some(crate::libcomp::JumperState::Open), true);
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::JumperStateMismatch], "{f:?}");
    }

    /// #1976 review: a third net's copper touching only a bridged
    /// jumper's bridge makes a short {a, b, c}. The tie names a and b
    /// only, so it excuses none of it; an open jumper's mismatch doesn't
    /// hide the short to c either.
    #[test]
    fn a_third_net_on_a_jumpers_bridge_is_a_short() {
        use crate::board::file::CopperLayer;
        for state in [
            crate::libcomp::JumperState::Bridged,
            crate::libcomp::JumperState::Open,
        ] {
            let mut s = jumper(Some(state), true);
            s.smd("r9", "1", (3 * MM, 8 * MM), (600 * UM, 600 * UM), Some("c"))
                .track(
                    "tc",
                    "c",
                    CopperLayer::Top,
                    200 * UM,
                    &[(3 * MM, 8 * MM), (3 * MM, 5 * MM)],
                );
            let f = copper(&connect::connect("b", &s), false);
            assert!(codes(&f).contains(&Code::NetShort), "{state:?}: {f:?}");
        }
    }

    #[test]
    fn a_bridged_jumpers_own_bridge_is_its_tie_not_a_short() {
        let s = jumper(Some(crate::libcomp::JumperState::Bridged), true);
        let f = copper(&connect::connect("b", &s), false);
        assert!(f.is_empty(), "{f:?}");
        // With a track on each pad, of its pad's net: still the tie.
        use crate::board::file::CopperLayer;
        let mut s = jumper(Some(crate::libcomp::JumperState::Bridged), true);
        s.track(
            "ta",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM), (2 * MM, 8 * MM)],
        )
        .track(
            "tb",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(4 * MM, 5 * MM), (4 * MM, 8 * MM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert!(f.is_empty(), "{f:?}");
        let mut s = jumper(Some(crate::libcomp::JumperState::Open), true);
        s.track(
            "ta",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM), (2 * MM, 8 * MM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::JumperStateMismatch], "{f:?}");
        // The same copper on a part with no tie is still a short.
        let s = jumper(None, true);
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
    }

    /// ryueda 16.E: two jumpers in series, j1 joining a to b and j2 b to
    /// c, with a track of b between them: one island of three nets, made
    /// by their bridges alone.
    #[test]
    fn jumpers_in_series_are_their_ties_not_a_short() {
        use crate::board::file::CopperLayer;
        use crate::libcomp::JumperState;
        let two = |s1: JumperState, s2: JumperState| {
            let mut s = jumper(Some(s1), true);
            s.smd("j2", "1", (8 * MM, 5 * MM), (600 * UM, 600 * UM), Some("b"))
                .smd(
                    "j2",
                    "2",
                    (10 * MM, 5 * MM),
                    (600 * UM, 600 * UM),
                    Some("c"),
                )
                .copper_graphic("j2", "g1", 0, (9 * MM, 5 * MM), (1600 * UM, 200 * UM))
                .track(
                    "tb",
                    "b",
                    CopperLayer::Top,
                    200 * UM,
                    &[(4 * MM, 5 * MM), (8 * MM, 5 * MM)],
                );
            s.ties.push(super::super::shapes::TieInfo {
                occurrence: "j2".into(),
                owner: "b:j2".into(),
                state: s2,
                pads: vec![
                    ("1".into(), Some("1".into()), Some("b".into())),
                    ("2".into(), Some("2".into()), Some("c".into())),
                ],
            });
            copper(&connect::connect("b", &s), false)
        };
        let f = two(JumperState::Bridged, JumperState::Bridged);
        assert!(f.is_empty(), "{f:?}");
        let f = two(JumperState::Bridged, JumperState::Open);
        assert_eq!(codes(&f), [Code::JumperStateMismatch], "{f:?}");
        assert_eq!(f[0].refs, ["b:j2"]);
    }

    #[test]
    fn other_copper_joining_tied_nets_is_still_a_short() {
        use crate::board::file::CopperLayer;
        // A track from pad 1 to pad 2 beside the bridge: the short is no
        // longer the jumper's own copper alone.
        let mut s = jumper(Some(crate::libcomp::JumperState::Bridged), true);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM + 250 * UM), (4 * MM, 5 * MM + 250 * UM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert!(f.iter().any(|x| x.code == Code::NetShort), "{f:?}");
        // And with no bridge, the track alone is a short as ever.
        let mut s = jumper(Some(crate::libcomp::JumperState::Bridged), false);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM + 250 * UM), (4 * MM, 5 * MM + 250 * UM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert!(f.iter().any(|x| x.code == Code::NetShort), "{f:?}");
    }

    #[test]
    fn an_open_jumper_with_its_copper_bridged_is_a_mismatch() {
        let s = jumper(Some(crate::libcomp::JumperState::Open), true);
        let f = copper(&connect::connect("b", &s), false);
        assert!(f.iter().all(|x| x.code != Code::NetShort), "{f:?}");
        let m: Vec<_> = f
            .iter()
            .filter(|x| x.code == Code::JumperStateMismatch)
            .collect();
        assert_eq!(m.len(), 1, "{f:?}");
        assert_eq!(m[0].refs, ["b:j1"]);
        assert_eq!(m[0].details["part"], "b:j1");
        assert_eq!(m[0].details["state"], "open");
        assert_eq!(m[0].details["pads"], json!(["1", "2"]));
        // Open with no bridge: nothing joins, so nothing is said.
        let s = jumper(Some(crate::libcomp::JumperState::Open), false);
        let f = copper(&connect::connect("b", &s), false);
        assert!(f.is_empty(), "{f:?}");
    }

    /// ryueda 16.E: a `paste.top` graphic of the jumper's spanning both
    /// pads, as KiCad's bridged solder jumpers draw their bridge.
    #[test]
    fn paste_across_an_open_jumpers_gap_is_forbidden() {
        use crate::libcomp::JumperState;
        let with = |state| {
            let mut s = jumper(Some(state), false);
            s.layers.entry("paste.top".into()).or_default().push((
                "b:j1".into(),
                std::sync::Arc::new(crate::board::testing::rect(
                    ryu_board::geom::Point::new(3 * MM, 5 * MM),
                    2400 * UM,
                    400 * UM,
                )),
            ));
            pad_openings(&s, "b", Scope::All)
        };
        let f: Vec<_> = with(JumperState::Open)
            .into_iter()
            .filter(|x| x.code == Code::DrcPasteForbidden)
            .collect();
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].refs, ["b:j1"]);
        assert_eq!(f[0].details["jumper"], "b:j1");
        assert_eq!(f[0].details["pads"], json!(["1", "2"]));
        assert_eq!(f[0].details["layer"], "paste.top");
        let f = with(JumperState::Bridged);
        assert!(
            f.iter().all(|x| x.code != Code::DrcPasteForbidden),
            "a bridged jumper keeps its paste bridge: {f:?}"
        );
        // Each pad's own paste, touching its pad alone, is no bridge.
        let mut s = jumper(Some(JumperState::Open), false);
        for x in [2 * MM, 4 * MM] {
            s.layers.entry("paste.top".into()).or_default().push((
                "b:j1".into(),
                std::sync::Arc::new(crate::board::testing::rect(
                    ryu_board::geom::Point::new(x, 5 * MM),
                    600 * UM,
                    600 * UM,
                )),
            ));
        }
        let f = pad_openings(&s, "b", Scope::All);
        assert!(f.iter().all(|x| x.code != Code::DrcPasteForbidden), "{f:?}");
    }

    #[test]
    fn a_copper_graphic_near_the_edge_is_an_edge_finding() {
        let mut s = board(20 * MM, 10 * MM);
        s.copper_graphic("u1", "g1", 0, (250 * UM, 5 * MM), (200 * UM, 200 * UM));
        let f = edges(&connect::connect("b", &s), &s, &Rules::plain(P), Scope::All);
        assert_eq!(codes(&f), [Code::DrcEdgeClearance], "{f:?}");
        assert_eq!(f[0].refs, ["b:u1#graphic/g1"]);
    }

    /// A logo's letters, one part's graphics a hair apart, are its own
    /// drawing; two parts' graphics as close are a clearance finding
    /// (#1381, lpddr4-test-board's OSHW logo).
    #[test]
    fn one_parts_copper_graphics_are_not_held_apart() {
        let pair = |other: &str| {
            let mut s = board(20 * MM, 10 * MM);
            s.copper_graphic("u1", "g1", 0, (5 * MM, 5 * MM), (200 * UM, 200 * UM))
                .copper_graphic(
                    other,
                    "g2",
                    0,
                    (5 * MM + 250 * UM, 5 * MM),
                    (200 * UM, 200 * UM),
                );
            clearance(&connect::connect("b", &s), &Rules::plain(P), Scope::All)
        };
        assert!(pair("u1").is_empty());
        assert_eq!(codes(&pair("u2")), [Code::DrcClearance]);
    }

    /// A board drawing's copper (ryueda 25.B, #2053): held clear of every
    /// other net's copper and of the edge; two side by side are not held
    /// apart, a drawing and a part's graphic are.
    #[test]
    fn a_copper_drawing_is_held_clear_of_nets_edges_and_parts() {
        let gap = |build: &dyn Fn(&mut BoardShapes)| {
            let mut s = board(20 * MM, 10 * MM);
            // Its right edge at 5.1 mm.
            s.copper_drawing("d1", 0, (5 * MM, 5 * MM), (200 * UM, 200 * UM));
            build(&mut s);
            clearance(&connect::connect("b", &s), &Rules::plain(P), Scope::All)
        };
        let f = gap(&|s| {
            // Its left edge at 5.15 mm: 50 um off.
            let x = 5 * MM + 250 * UM;
            s.track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(x, 2 * MM), (x, 8 * MM)],
            );
        });
        assert_eq!(codes(&f), [Code::DrcClearance]);
        assert_eq!(f[0].refs, ["b:drawing/d1", "b:track/t1"]);
        assert_eq!(f[0].details["distance_nm"], 50 * UM);
        let beside = (5 * MM + 250 * UM, 5 * MM);
        let size = (200 * UM, 200 * UM);
        assert!(
            gap(&|s| {
                s.copper_drawing("d2", 0, beside, size);
            })
            .is_empty()
        );
        let f = gap(&|s| {
            s.copper_graphic("u1", "g1", 0, beside, size);
        });
        assert_eq!(codes(&f), [Code::DrcClearance]);
        // Two drawings each on a net of its own are held apart.
        let f = gap(&|s| {
            s.copper_drawing("d2", 0, beside, size)
                .smd("r1", "1", (4 * MM, 5 * MM), (2 * MM, 100 * UM), Some("a"))
                .smd(
                    "r2",
                    "1",
                    (7 * MM, 5 * MM),
                    (3 * MM + 400 * UM, 100 * UM),
                    Some("b"),
                );
        });
        assert!(
            f.iter().any(|x| x.refs == ["b:drawing/d1", "b:drawing/d2"]),
            "{f:?}"
        );
        let mut s = board(20 * MM, 10 * MM);
        s.copper_drawing("d1", 0, (150 * UM, 5 * MM), size);
        let f = edges(&connect::connect("b", &s), &s, &Rules::plain(P), Scope::All);
        assert_eq!(codes(&f), [Code::DrcEdgeClearance], "{f:?}");
        assert_eq!(f[0].refs, ["b:drawing/d1"]);
    }

    /// ryueda 27.C (#2118): a drawing holds no net, but it is on the net
    /// it touches: beside a via of that net its hole says nothing, and
    /// beside another net's it does.
    #[test]
    fn a_copper_drawing_beside_a_via_of_its_own_net_is_clear_of_its_hole() {
        let run = |net: &str| {
            let mut s = board(20 * MM, 10 * MM);
            // A track from a pad round to the via, and a drawing on the
            // track 150 um from the via's hole.
            s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
                .smd(
                    "r2",
                    "1",
                    (12 * MM, 5 * MM),
                    (600 * UM, 600 * UM),
                    Some("b"),
                )
                .copper_drawing("d1", 0, (3 * MM, 5 * MM), (1600 * UM, 200 * UM));
            let end = if net == "a" { 2 * MM } else { 12 * MM };
            s.via("v1", net, (4_050 * UM, 5 * MM), 200 * UM, 300 * UM)
                .track(
                    "t1",
                    net,
                    CopperLayer::Top,
                    100 * UM,
                    &[
                        (4_050 * UM, 5 * MM),
                        (4_050 * UM, 8 * MM),
                        (end, 8 * MM),
                        (end, 5 * MM),
                    ],
                );
            let c = connect::connect("b", &s);
            hole_clearance(&c, &s, &Rules::plain(P), Scope::All)
                .into_iter()
                .filter(|f| f.refs.contains(&"b:drawing/d1".to_owned()))
                .count()
        };
        assert_eq!(run("a"), 0);
        assert_eq!(run("b"), 1);
    }

    /// Q2527: a drawing touching one net joins it with nothing said; one
    /// bridging two is a short that names it.
    #[test]
    fn a_copper_drawing_joins_one_net_and_shorts_two() {
        let run = |second: bool| {
            let mut s = board(20 * MM, 10 * MM);
            s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
                .copper_drawing("d1", 0, (3 * MM, 5 * MM), (1600 * UM, 200 * UM));
            if second {
                s.smd("r2", "1", (4 * MM, 5 * MM), (600 * UM, 600 * UM), Some("b"));
            }
            let c = connect::connect("b", &s);
            let mut f = copper(&c, false);
            f.extend(clearance(&c, &Rules::plain(P), Scope::All));
            f
        };
        assert!(run(false).is_empty(), "{:?}", run(false));
        let f = run(true);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
        assert_eq!(f[0].refs, ["b:drawing/d1", "b:r1/1", "b:r2/1"]);
        // Two nets' tracks on no pad, joined by a drawing.
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 2 * MM), (2 * MM, 4 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(4 * MM, 2 * MM), (4 * MM, 4 * MM)],
        )
        .copper_drawing("d1", 0, (3 * MM, 3 * MM), (2 * MM, 200 * UM));
        let f = pad_free_shorts(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
        assert!(f[0].refs.contains(&"b:drawing/d1".to_owned()), "{f:?}");
    }

    #[test]
    fn mask_clearance_fires_a_nanometre_under_its_rule() {
        let g = P.clearance_nm + MM;
        let y = 5 * MM + 300 * UM + g + 125 * UM;
        let with_mask = |margin: i64| {
            let mut s = board(20 * MM, 20 * MM);
            s.smd("r1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
                .track(
                    "t1",
                    "b",
                    CopperLayer::Top,
                    250 * UM,
                    &[(2 * MM, y), (8 * MM, y)],
                );
            s.pads[0].mask[0] = Some(std::sync::Arc::new(crate::board::testing::rect(
                ryu_board::geom::Point::new(5 * MM, 5 * MM),
                600 * UM + 2 * margin,
                600 * UM + 2 * margin,
            )));
            mask_clearance(
                &connect::connect("b", &s),
                &s,
                P,
                crate::board::drc::Scope::All,
            )
        };
        assert!(with_mask(g - P.mask_trace_clearance_nm).is_empty());
        let f = with_mask(g - P.mask_trace_clearance_nm + 1);
        assert_eq!(codes(&f), [Code::DrcMaskClearance]);
        assert_eq!(f[0].refs, ["b:r1/1", "b:track/t1"]);
        // A track on the pad's own island crosses its opening freely.
        let mut s = board(20 * MM, 20 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                250 * UM,
                &[(5 * MM, 5 * MM), (8 * MM, 5 * MM)],
            );
        assert!(
            mask_clearance(
                &connect::connect("b", &s),
                &s,
                P,
                crate::board::drc::Scope::All
            )
            .is_empty()
        );
    }

    #[test]
    fn widths_drills_rings_and_hole_spacing_fire_at_their_edges() {
        let w = |width| {
            let mut s = board(20 * MM, 10 * MM);
            s.track(
                "t1",
                "a",
                CopperLayer::Top,
                width,
                &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
            );
            widths(&s, "b", &Rules::plain(P), super::Scope::All)
        };
        assert!(w(P.track_width_min_nm).is_empty());
        assert_eq!(codes(&w(P.track_width_min_nm - 1)), [Code::DrcTrackWidth]);

        let via = |drill, dia| {
            let mut s = board(20 * MM, 10 * MM);
            s.via("v1", "a", (10 * MM, 5 * MM), drill, dia);
            let c = connect::connect("b", &s);
            let mut f = drills(&s, "b", P, super::Scope::All);
            f.extend(rings(&c, &s, P, super::Scope::All));
            f
        };
        // A via's ring is judged by the via rule; a drill one over keeps
        // the diameter a nanometre short of the ring at or above its own
        // minimum.
        let ring = P.via_annular_ring_min_nm;
        let d = P.drill_min_nm.max(P.via_diameter_min_nm - 2 * ring + 1);
        assert!(
            via(d, d + 2 * ring).is_empty(),
            "{:?}",
            via(d, d + 2 * ring)
        );
        assert_eq!(codes(&via(d, d + 2 * ring - 1)), [Code::DrcAnnularRing]);
        // ryueda's default via and the page's smallest one pass.
        assert!(via(P.default_via_drill_nm, P.default_via_diameter_nm).is_empty());
        assert!(via(P.drill_min_nm, P.via_diameter_min_nm).is_empty());
        assert_eq!(
            codes(&via(
                P.drill_min_nm - 1,
                P.drill_min_nm - 1 + 4 * ring + P.via_diameter_min_nm
            )),
            [Code::DrcDrill]
        );
        let small = via(d, P.via_diameter_min_nm - 1);
        assert!(
            small.iter().any(|f| f.code == Code::DrcDrill
                && f.details["diameter_nm"] == json!(P.via_diameter_min_nm - 1)),
            "{small:?}"
        );

        // A square through pad: the ring is half the side less half the drill, exactly.
        let pad = |side| {
            let mut s = board(20 * MM, 10 * MM);
            s.through("j1", "1", (10 * MM, 5 * MM), side, 1000 * UM, None);
            rings(&connect::connect("b", &s), &s, P, super::Scope::All)
        };
        assert!(pad(1000 * UM + 2 * P.annular_ring_min_nm).is_empty());
        let f = pad(1000 * UM + 2 * P.annular_ring_min_nm - 2);
        assert_eq!(codes(&f), [Code::DrcAnnularRing]);
        assert_eq!(f[0].refs, ["b:j1/1"]);

        // An unplated hole's least drill is its own.
        let npth = |drill| {
            let mut s = board(20 * MM, 10 * MM);
            s.hole("h1", (10 * MM, 5 * MM), drill);
            drills(&s, "b", P, super::Scope::All)
        };
        assert!(npth(P.npth_drill_min_nm).is_empty());
        assert_eq!(codes(&npth(P.npth_drill_min_nm - 1)), [Code::DrcDrill]);

        let holes = |sep| {
            let mut s = board(20 * MM, 10 * MM);
            s.hole("h1", (5 * MM, 5 * MM), 1000 * UM)
                .hole("h2", (5 * MM + sep, 5 * MM), 1000 * UM);
            hole_spacing(&s, "b", P, crate::board::drc::Scope::All)
        };
        assert!(holes(1000 * UM + P.hole_spacing_nm).is_empty());
        let f = holes(1000 * UM + P.hole_spacing_nm - 1);
        assert_eq!(codes(&f), [Code::DrcHoleSpacing]);
        assert_eq!(f[0].details["distance_nm"], json!(P.hole_spacing_nm - 1));
        // #2679: the gap's two ends, in the references' order.
        assert_eq!(
            f[0].details["at"],
            json!([
                [5500 * UM, 5 * MM],
                [5500 * UM + P.hole_spacing_nm - 1, 5 * MM]
            ])
        );
        let turned = {
            let mut s = board(20 * MM, 10 * MM);
            s.hole("h2", (5 * MM, 5 * MM), 1000 * UM)
                .hole("h1", (6200 * UM, 5 * MM), 1000 * UM);
            hole_spacing(&s, "b", P, crate::board::drc::Scope::All)
        };
        assert_eq!(turned[0].refs, ["b:hole/h1", "b:hole/h2"]);
        assert_eq!(
            turned[0].details["at"],
            json!([[5700 * UM, 5 * MM], [5500 * UM, 5 * MM]])
        );
        // Overlapping holes say where they do: two, and three in a row.
        for n in [2i64, 3] {
            let mut s = board(20 * MM, 10 * MM);
            for k in 0..n {
                s.hole(&format!("h{k}"), (5 * MM + 800 * UM * k, 5 * MM), 1000 * UM);
            }
            let f = hole_spacing(&s, "b", P, crate::board::drc::Scope::All);
            assert_eq!(codes(&f), [Code::DrcHoleSpacing], "{n}");
            for end in 0..2 {
                let at = |k: usize| f[0].details["at"][end][k].as_i64().unwrap();
                assert!(
                    (5300 * UM..=5500 * UM).contains(&at(0)) && (at(1) - 5 * MM).abs() < 350 * UM,
                    "{n}: {}",
                    f[0].details
                );
            }
        }
        // Two vias' holes take the via rule.
        let vias = |sep| {
            let mut s = board(20 * MM, 10 * MM);
            s.via("v1", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM).via(
                "v2",
                "a",
                (5 * MM + sep, 5 * MM),
                300 * UM,
                600 * UM,
            );
            hole_spacing(&s, "b", P, crate::board::drc::Scope::All)
        };
        assert!(vias(300 * UM + P.via_hole_spacing_nm).is_empty());
        let f = vias(300 * UM + P.via_hole_spacing_nm - 1);
        assert_eq!(codes(&f), [Code::DrcHoleSpacing]);
        assert_eq!(f[0].details["rule_nm"], json!(P.via_hole_spacing_nm));
    }

    /// #2392: holes are judged together only where their spans share a
    /// copper layer.
    #[test]
    fn hole_spacing_is_judged_where_spans_share_a_layer() {
        // Vias' drills `sep` apart in a row, each with its span.
        let of = |sep: i64, spans: &[(usize, usize)]| {
            let mut s = board(20 * MM, 10 * MM);
            for (k, _) in spans.iter().enumerate() {
                let x = 5 * MM + sep * k as i64;
                s.via(&format!("v{k}"), "a", (x, 5 * MM), 300 * UM, 600 * UM);
            }
            for (h, span) in s.holes.iter_mut().zip(spans) {
                h.span = *span;
            }
            hole_spacing(&s, "b", P, super::Scope::All)
        };
        let near = 300 * UM + P.via_hole_spacing_nm - 1;
        for sep in [0, near] {
            // Stacked from either side, no layer shared.
            assert!(of(sep, &[(0, 1), (2, 3)]).is_empty(), "{sep}");
            assert!(of(sep, &[(2, 3), (0, 1)]).is_empty(), "{sep}");
            // Meeting on one layer, one inside the other, and the same.
            for spans in [
                [(0, 1), (1, 3)],
                [(1, 2), (2, 3)],
                [(1, 2), (0, 3)],
                [(0, 3), (0, 3)],
            ] {
                let f = of(sep, &spans);
                assert_eq!(codes(&f), [Code::DrcHoleSpacing], "{sep} {spans:?}");
            }
        }
        // A through hole over two that share no layer joins all three.
        let f = of(0, &[(0, 1), (2, 3), (0, 3)]);
        assert_eq!(codes(&f), [Code::DrcHoleSpacing]);
        assert_eq!(f[0].details["overlapping"], json!(3));
    }

    #[test]
    fn edge_clearance_and_copper_outside_the_board_fire() {
        let at = |x| {
            let mut s = board(20 * MM, 10 * MM);
            s.smd("r1", "1", (x, 5 * MM), (600 * UM, 600 * UM), None);
            edges(
                &connect::connect("b", &s),
                &s,
                &Rules::plain(P),
                super::Scope::All,
            )
        };
        assert!(at(300 * UM + P.edge_clearance_nm).is_empty());
        let f = at(300 * UM + P.edge_clearance_nm - 1);
        assert_eq!(codes(&f), [Code::DrcEdgeClearance]);
        assert_eq!(f[0].details["distance_nm"], json!(P.edge_clearance_nm - 1));
        let out = at(-5 * MM);
        assert_eq!(codes(&out), [Code::DrcEdgeClearance]);
        assert_eq!(out[0].details["outside"], true);
        let mut s = board(20 * MM, 10 * MM);
        s.hole(
            "h1",
            (500 * UM + P.edge_clearance_nm - 1, 5 * MM),
            1000 * UM,
        );
        let f = edges(
            &connect::connect("b", &s),
            &s,
            &Rules::plain(P),
            super::Scope::All,
        );
        assert_eq!(codes(&f), [Code::DrcEdgeClearance]);
        assert_eq!(f[0].refs, ["b:hole/h1#hole"]);
    }

    /// ryueda 16.D: `edge_clearance_by` holds each kind of object to its
    /// own entry; a kind it doesn't name keeps `edge_clearance_nm`.
    #[test]
    fn edge_clearance_takes_its_objects_entry() {
        let mut s = board(20 * MM, 10 * MM);
        // A via ring, a track's side and a hole's side each 450 µm (the
        // hole 299 µm) inside the left edge.
        s.via("v1", "a", (750 * UM, 2 * MM), 300 * UM, 600 * UM);
        s.track(
            "t1",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(550 * UM, 4 * MM), (550 * UM, 6 * MM)],
        );
        s.hole("h1", (500 * UM + 299 * UM, 8 * MM), 1000 * UM);
        let judged = |json: &str| {
            let file: crate::board::rules::RulesFile = serde_json::from_str(json).unwrap();
            let mut f = edges(
                &connect::connect("b", &s),
                &s,
                &rules_with(file, &[]),
                super::Scope::All,
            );
            f.sort_by(|a, b| a.refs.cmp(&b.refs));
            f
        };
        let f = judged(
            r#"{"defaults":{"edge_clearance_nm":300000,
                "edge_clearance_by":{"via":600000,"pour":500000}}}"#,
        );
        let refs: Vec<&str> = f.iter().map(|x| x.refs[0].as_str()).collect();
        assert_eq!(refs, ["b:hole/h1#hole", "b:via/v1"], "{f:#?}");
        assert_eq!(f[1].details["rule_nm"], 600_000);
        assert_eq!(f[1].details["rule_kind"], "edge_clearance_by.via");
        assert_eq!(f[1].details["rule"], "board");
        assert_eq!(f[0].details["rule_nm"], 300_000);
        assert_eq!(f[0].details["rule_kind"], "edge_clearance");
        let f = judged(r#"{"defaults":{"edge_clearance_nm":300000}}"#);
        let refs: Vec<&str> = f.iter().map(|x| x.refs[0].as_str()).collect();
        assert_eq!(refs, ["b:hole/h1#hole"], "{f:#?}");
        // A hole entry holds the hole too.
        let f = judged(
            r#"{"defaults":{"edge_clearance_nm":300000,"edge_clearance_by":{"hole":200000}}}"#,
        );
        assert!(f.is_empty(), "{f:#?}");
    }

    #[test]
    fn copper_beside_a_parts_notch_is_too_close_to_the_edge() {
        // A notch 2 mm wide down to y = 9 mm from the top edge (ryueda 9.A).
        let at = |y| {
            let mut s = crate::board::testing::cut_board(
                20 * MM,
                10 * MM,
                &[(9 * MM, 9 * MM, 11 * MM, 11 * MM)],
            );
            s.smd("r1", "1", (10 * MM, y), (600 * UM, 600 * UM), None);
            edges(
                &connect::connect("b", &s),
                &s,
                &Rules::plain(P),
                super::Scope::All,
            )
        };
        assert!(at(9 * MM - 300 * UM - P.edge_clearance_nm).is_empty());
        let f = at(9 * MM - 300 * UM - P.edge_clearance_nm + 1);
        assert_eq!(codes(&f), [Code::DrcEdgeClearance]);
        assert_eq!(f[0].details["distance_nm"], json!(P.edge_clearance_nm - 1));
    }

    #[test]
    fn courtyards_touching_overlap_and_open_ones_warn() {
        let two = |gap| {
            let mut s = board(20 * MM, 10 * MM);
            s.courtyard("r1", (5 * MM, 5 * MM), (2 * MM, MM), false)
                .courtyard("r2", (7 * MM + gap, 5 * MM), (2 * MM, MM), false);
            courtyards(
                &connect::connect("b", &s),
                &s,
                "b",
                &Rules::plain(P),
                crate::board::drc::Scope::All,
            )
        };
        assert!(two(1).is_empty());
        let f = two(0);
        assert_eq!(codes(&f), [Code::DrcCourtyardOverlap]);
        assert_eq!(f[0].refs, ["b:r1", "b:r2"]);
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("r1", (5 * MM, 5 * MM), (2 * MM, MM), true);
        let f = courtyards(
            &connect::connect("b", &s),
            &s,
            "b",
            &Rules::plain(P),
            crate::board::drc::Scope::All,
        );
        assert_eq!(codes(&f), [Code::DrcCourtyardOpen]);
        assert_eq!(f[0].severity, Severity::Warning);
    }

    /// Two 1.6 × 0.8 mm bodies at `a` and `b`, under `rules`, their
    /// spacing findings (ryueda 16.E).
    fn spaced(
        rules: serde_json::Value,
        a: (i64, i64),
        b: (i64, i64),
        spans: Option<((i64, i64), (i64, i64))>,
    ) -> Vec<Finding> {
        let mut s = board(20 * MM, 20 * MM);
        s.courtyard("r1", a, (1600 * UM, 800 * UM), false);
        if let Some((x, _)) = spans {
            s.span(x.0, x.1);
        }
        s.courtyard("r2", b, (1600 * UM, 800 * UM), false);
        if let Some((_, y)) = spans {
            s.span(y.0, y.1);
        }
        let rules = rules_with(serde_json::from_value(rules).unwrap(), &[]);
        courtyards(&connect::connect("b", &s), &s, "b", &rules, Scope::All)
    }

    #[test]
    fn parts_nearer_than_their_spacing_are_found_by_facing() {
        let rules = json!({"defaults": {"component_spacing":
            {"side_nm": 300000, "end_nm": 500000, "side_end_nm": 400000}}});
        // End to end, 450 µm apart: under 500 µm.
        let f = spaced(rules.clone(), (5 * MM, 5 * MM), (7050 * UM, 5 * MM), None);
        assert_eq!(codes(&f), [Code::DrcComponentSpacing]);
        assert_eq!(f[0].refs, ["b:r1", "b:r2"]);
        assert_eq!(f[0].details["facing"], "end");
        assert_eq!(f[0].details["rule_nm"], 500000);
        assert_eq!(f[0].details["distance_nm"], 450000);
        assert_eq!(f[0].details["rule"], "board");
        assert_eq!(f[0].details["rule_kind"], "component_spacing");
        // Side by side 450 µm apart passes: side is 300 µm.
        let f = spaced(rules.clone(), (5 * MM, 5 * MM), (5 * MM, 6250 * UM), None);
        assert!(f.is_empty(), "{f:#?}");
        // Corner to corner, 250 µm apart both ways (354 µm): side to
        // end, 400 µm.
        let f = spaced(
            rules.clone(),
            (5 * MM, 5 * MM),
            (6850 * UM, 6050 * UM),
            None,
        );
        assert_eq!(codes(&f), [Code::DrcComponentSpacing]);
        assert_eq!(f[0].details["facing"], "side_end");
        // Off until set.
        let f = spaced(json!({}), (5 * MM, 5 * MM), (7050 * UM, 5 * MM), None);
        assert!(f.is_empty(), "{f:#?}");
    }

    #[test]
    fn touching_bodies_are_courtyard_overlap_alone() {
        let rules = json!({"defaults": {"component_spacing":
            {"side_nm": 300000, "end_nm": 300000, "side_end_nm": 300000}}});
        let f = spaced(rules, (5 * MM, 5 * MM), (6600 * UM, 5 * MM), None);
        assert_eq!(codes(&f), [Code::DrcCourtyardOverlap]);
    }

    #[test]
    fn a_vertical_gap_clears_an_overhang() {
        let rules = |v: Option<i64>| {
            let mut c = json!({"side_nm": 1000000, "end_nm": 1000000, "side_end_nm": 1000000});
            if let Some(v) = v {
                c["vertical_nm"] = json!(v);
            }
            json!({"defaults": {"component_spacing": c}})
        };
        // r1 stands 3 mm off the board, r2 is 0.5 mm tall, 500 µm apart.
        let spans = Some(((3 * MM, 5 * MM), (0, 500 * UM)));
        let (a, b) = ((5 * MM, 5 * MM), (7100 * UM, 5 * MM));
        assert!(spaced(rules(Some(MM)), a, b, spans).is_empty());
        // A gap under vertical_nm, no vertical_nm, or no heights: found.
        let f = spaced(rules(Some(3 * MM)), a, b, spans);
        assert_eq!(codes(&f), [Code::DrcComponentSpacing]);
        assert_eq!(f[0].details["vertical_nm"], 3 * MM);
        assert_eq!(
            codes(&spaced(rules(None), a, b, spans)),
            [Code::DrcComponentSpacing]
        );
        assert_eq!(
            codes(&spaced(rules(Some(MM)), a, b, None)),
            [Code::DrcComponentSpacing]
        );
    }

    /// #1615: two parts with one label (a merge's) are named by their
    /// occurrences.
    #[test]
    fn courtyards_of_one_label_are_named_by_occurrence() {
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("x/tp4", (5 * MM, 5 * MM), (2 * MM, MM), false)
            .courtyard("y/tp4", (7 * MM, 5 * MM), (2 * MM, MM), false);
        for c in &mut s.courtyards {
            c.owner = "b:TP4".into();
        }
        let c = connect::connect("b", &s);
        let f = courtyards(&c, &s, "b", &Rules::plain(P), crate::board::drc::Scope::All);
        assert_eq!(codes(&f), [Code::DrcCourtyardOverlap]);
        assert_eq!(f[0].refs, ["b:x/tp4", "b:y/tp4"]);
        assert_eq!(f[0].message, "b:x/tp4 and b:y/tp4's courtyards touch");
    }

    #[test]
    fn a_placed_board_checks_the_same_on_one_thread_and_eight() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| {
                    let c = check(&p, &p.boards[&id]).unwrap();
                    serde_json::to_string(&c.findings).unwrap()
                })
        };
        let one = run(1);
        assert_eq!(one, run(8));
        let c = check(&p, &p.boards[&id]).unwrap();
        // Nothing is routed: every net with two pads or more is open.
        assert!(c.findings.iter().any(|f| f.code == Code::NetOpen), "{one}");
        assert!(c.findings.iter().all(|f| f.code != Code::BoardUnplaced));
        let mut sorted = c.findings.clone();
        sort(&mut sorted);
        assert_eq!(sorted, c.findings);
    }

    #[test]
    fn copper_joining_a_net_to_a_pad_with_no_net_is_reported() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd("u1", "5", (10 * MM, 5 * MM), (600 * UM, 600 * UM), None)
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                250 * UM,
                &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
            );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
        assert!(f[0].refs.contains(&"b:u1/5".to_owned()), "{f:?}");
        assert_eq!(f[0].details["netless"], json!(["b:u1/5"]));
        assert_eq!(f[0].details["nets"], json!(["a"]));
        // A netless pad alone, or touching only netless copper, is no finding.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "5", (10 * MM, 5 * MM), (600 * UM, 600 * UM), None)
            .smd(
                "u1",
                "6",
                (10 * MM + 500 * UM, 5 * MM),
                (600 * UM, 600 * UM),
                None,
            );
        assert!(copper(&connect::connect("b", &s), false).is_empty());
    }

    #[test]
    fn tracks_of_two_nets_touching_with_no_pad_are_a_short() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(5 * MM, 2 * MM), (5 * MM, 8 * MM)],
        );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
        assert_eq!(f[0].refs, ["b:track/t1", "b:track/t2"]);
        assert_eq!(f[0].details["nets"], json!(["a", "b"]));
        assert_eq!(
            f[0].details["contacts"],
            json!([["b:track/t1", "b:track/t2"]])
        );
        // Apart on two layers, they are no finding here.
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Bottom,
            250 * UM,
            &[(5 * MM, 2 * MM), (5 * MM, 8 * MM)],
        );
        assert!(copper(&connect::connect("b", &s), false).is_empty());
    }

    /// #2164: the points a pair's finding gives are on the item each is
    /// named for, whichever order the engine measured the pair in: a pad
    /// whose reference sorts before the track's, and one's after.
    #[test]
    fn a_pairs_points_are_on_the_items_they_are_named_for() {
        let on = |at: &serde_json::Value, x: i64| {
            let got = at[0].as_i64().unwrap();
            assert!((got - x).abs() <= 1, "{at} isn't at x {x}");
        };
        let gap = P.clearance_nm - UM;
        // The pad's right edge at 5.3 mm, the track's left edge `gap` on.
        let (pad, track) = (5 * MM + 300 * UM, 5 * MM + 300 * UM + gap);
        for (occ, pad_first) in [("a1", true), ("z1", false)] {
            let mut s = board(20 * MM, 10 * MM);
            s.round(occ, "1", (5 * MM, 5 * MM), 600 * UM, Some("a"))
                .track(
                    "t",
                    "b",
                    CopperLayer::Top,
                    200 * UM,
                    &[(track + 100 * UM, 2 * MM), (track + 100 * UM, 8 * MM)],
                );
            let f = clearance(&connect::connect("b", &s), &Rules::plain(P), Scope::All);
            assert_eq!(codes(&f), [Code::DrcClearance], "{f:?}");
            assert_eq!(f[0].refs[0] == format!("b:{occ}/1"), pad_first, "{f:?}");
            let (a, b) = if pad_first {
                (pad, track)
            } else {
                (track, pad)
            };
            on(&f[0].details["a_at"], a);
            on(&f[0].details["b_at"], b);
        }
        // Two openings with a narrow web, listed in either order.
        let web = 80 * UM;
        let (left, right) = (5 * MM + 300 * UM, 5 * MM + 300 * UM + web);
        let at = [(5 * MM, 5 * MM), (right + 300 * UM, 5 * MM)];
        for names in [["a1", "z1"], ["z1", "a1"]] {
            let mut s = board(20 * MM, 10 * MM);
            for (n, p) in names.iter().zip(at) {
                s.round(n, "1", p, 600 * UM, Some("a"));
            }
            let f = mask_slivers(&s, "b", &Rules::plain(&preset::JLC_2L), Scope::All);
            assert_eq!(codes(&f), [Code::DrcMaskSliver], "{f:?}");
            assert_eq!(f[0].refs, ["b:a1/1", "b:z1/1"]);
            let (a, b) = if names[0] == "a1" {
                (left, right)
            } else {
                (right, left)
            };
            on(&f[0].details["at"][0], a);
            on(&f[0].details["at"][1], b);
        }
    }

    #[test]
    fn a_gap_on_both_layers_is_one_finding_with_its_layers() {
        // A via a micron under the clearance from a through pad: the same
        // gap on the top and the bottom.
        let mut s = board(20 * MM, 10 * MM);
        let x = 5 * MM + 850 * UM + 300 * UM + P.clearance_nm - UM;
        s.through("j1", "1", (5 * MM, 5 * MM), 1700 * UM, 1000 * UM, Some("a"))
            .via("v1", "b", (x, 5 * MM), 300 * UM, 600 * UM);
        let f = clearance(
            &connect::connect("b", &s),
            &Rules::plain(P),
            crate::board::drc::Scope::All,
        );
        assert_eq!(codes(&f), [Code::DrcClearance], "{f:?}");
        assert_eq!(
            f[0].details["layers"],
            json!(["copper.top", "copper.bottom"])
        );
        assert_eq!(f[0].details["distance_nm"], json!(P.clearance_nm - UM));
    }

    #[test]
    fn a_stacked_via_is_judged_on_its_smallest_flashed_layer_and_cleared_per_layer() {
        let at = (5 * MM, 5 * MM);
        let thin = 300 * UM + 2 * P.via_annular_ring_min_nm - 2;
        let stacked = |in2: bool| {
            let mut s = board(20 * MM, 10 * MM);
            s.layers(4).via("v0", "a", at, 300 * UM, 600 * UM);
            // in1 thinner: a ring a nanometre under the via rule.
            let p = s.vias[0].at;
            s.vias[0].diameters[1] = thin;
            s.vias[0].layers[1] = Some(std::sync::Arc::new(crate::board::shapes::disc(p, thin)));
            if !in2 {
                s.vias[0].layers[2] = None;
            }
            // A track of b on in2 50 µm from v0's disc there.
            s.track(
                "t",
                "b",
                CopperLayer::Inner(2),
                100 * UM,
                &[(at.0 + 400 * UM, 2 * MM), (at.0 + 400 * UM, 8 * MM)],
            );
            s
        };
        let s = stacked(false);
        let c = connect::connect("b", &s);
        let f = rings(&c, &s, P, super::Scope::All);
        assert_eq!(codes(&f), [Code::DrcAnnularRing], "{f:?}");
        assert_eq!(
            f[0].details["ring_nm"],
            json!(P.via_annular_ring_min_nm - 1)
        );
        let d = drills(&s, "b", P, super::Scope::All);
        assert!(
            d.iter()
                .all(|x| x.details["diameter_nm"] != json!(600 * UM)),
            "{d:?}"
        );
        let on_v0 = |s: &BoardShapes| {
            let c = connect::connect("b", s);
            clearance(&c, &Rules::plain(P), super::Scope::All)
                .iter()
                .any(|x| x.refs.iter().any(|r| r.contains("via/v0")))
        };
        assert!(!on_v0(&s), "in2 has no copper of v0");
        assert!(
            on_v0(&stacked(true)),
            "with its copper on in2, the track is too close"
        );
    }

    /// A dirty set naming `refs`, widened to the keys they name as an
    /// update widens them.
    fn dirty_named(c: &Connectivity, refs: &[&str]) -> Dirty {
        let mut d = Dirty::default();
        d.refs.extend(refs.iter().map(|r| r.to_string()));
        for k in c
            .built
            .layout
            .items
            .keys()
            .chain(c.built.layout.holes.keys())
        {
            if Scope::Dirty(&d).reference(&c.built.reference(k)) {
                d.keys.insert(k.clone());
            }
        }
        d
    }

    /// Off-centre judged in a dirty scope (ryueda 21.C): a pair is judged
    /// when its track or its via or pad is dirty, and never otherwise; and
    /// the merge drops an old finding whose via or pad is dirty
    /// (`kept_off_centre`), so each pair is judged once.
    #[test]
    fn off_centre_is_judged_when_its_track_or_its_via_is_dirty() {
        let mut s = board(20 * MM, 10 * MM);
        s.via("v1", "a", (10 * MM, 5 * MM), 300 * UM, 600 * UM).via(
            "v2",
            "b",
            (16 * MM, 8 * MM),
            300 * UM,
            600 * UM,
        );
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM), (10 * MM - 100 * UM, 5 * MM)],
        );
        let c = connect::connect("b", &s);
        let all = connect_off_centre(&c, &s, "b", Scope::All);
        assert_eq!(codes(&all), [Code::DrcConnectOffCentre], "{all:?}");
        for dirty in [
            &["b:track/t1"][..],
            &["b:via/v1"],
            &["b:track/t1", "b:via/v1"],
        ] {
            let d = dirty_named(&c, dirty);
            assert_eq!(
                connect_off_centre(&c, &s, "b", Scope::Dirty(&d)),
                all,
                "{dirty:?}"
            );
        }
        for dirty in [&[][..], &["b:via/v2"]] {
            let d = dirty_named(&c, dirty);
            assert!(
                connect_off_centre(&c, &s, "b", Scope::Dirty(&d)).is_empty(),
                "{dirty:?}"
            );
        }
        // The old finding stands unless its track (by its refs) or its
        // via (by `to`) is dirty.
        let d = dirty_named(&c, &["b:via/v1"]);
        assert!(!kept_off_centre(&all[0], &DirtyRefs::new(&d)));
        let d = dirty_named(&c, &["b:via/v2"]);
        assert!(kept_off_centre(&all[0], &DirtyRefs::new(&d)));
    }

    /// The kept filter by its entries (plan 1478 addendum 6) keeps what
    /// the exact test keeps: seeded findings of scoped, controlled and
    /// other codes, references with `#` owners, off-centre findings' `to`,
    /// more references than an entry holds, and seeded dirty sets.
    #[test]
    fn kept_entries_keep_as_the_exact_test() {
        let mut g = ryu_board::testing::Lcg::new(0x6b65_7074);
        let codes = [
            Code::DrcClearance,
            Code::DrcHoleClearance,
            Code::DrcConnectOffCentre,
            Code::DrcImpedance,
            Code::ImpedanceNoData,
            Code::NetOpen,
            Code::BoardUnplaced,
        ];
        let name = |g: &mut ryu_board::testing::Lcg| {
            let kinds = ["track", "via", "U1", "hole"];
            let mut r = format!("b:{}/{}", kinds[g.range(0, 3) as usize], g.range(0, 12));
            if g.range(0, 3) == 0 {
                r.push_str("#hole");
            }
            r
        };
        let (mut kept, mut gone, mut over) = (0, 0, 0);
        for _ in 0..300 {
            let mut d = Dirty::default();
            for _ in 0..g.range(0, 6) {
                let r = name(&mut g);
                // Some dirty by their owner alone.
                let r = match r.split_once('#') {
                    Some((a, _)) if g.range(0, 1) == 0 => a.to_owned(),
                    _ => r,
                };
                d.refs.insert(r);
            }
            let dirty = DirtyRefs::new(&d);
            let nets: BTreeSet<String> = (0..g.range(0, 2)).map(|i| format!("N{i}")).collect();
            let impedance = (g.range(0, 3) > 0).then_some(&nets);
            for _ in 0..40 {
                let code = codes[g.range(0, codes.len() as i64 - 1) as usize];
                let refs = (0..g.range(1, 4)).map(|_| name(&mut g)).collect();
                let details = json!({"to": name(&mut g), "net": format!("N{}", g.range(0, 3))});
                let f = finding(code, Severity::Error, "b", refs, String::new(), details);
                let k = Kept::of(&f);
                over += usize::from(k.n == Kept::OVER);
                let want = kept_exact(&f, &dirty, impedance);
                assert_eq!(
                    k.keeps(&f, &dirty, impedance, &d),
                    want,
                    "{f:?} in {:?}",
                    d.refs
                );
                if want { kept += 1 } else { gone += 1 }
            }
        }
        assert!(
            kept > 1000 && gone > 1000 && over > 100,
            "{kept} {gone} {over}"
        );
    }

    /// The dirty references by hash (ryueda 21.C, plan 1478 addendum 5)
    /// answer as the scope does: seeded dirty sets and references, with
    /// and without a `#` part, of every length around a hash's word.
    #[test]
    fn dirty_references_by_hash_answer_as_the_scope() {
        let mut g = ryu_board::testing::Lcg::new(0x6469_7274);
        let name = |g: &mut ryu_board::testing::Lcg| {
            let kinds = ["track", "via", "U", "R1/x", "hole"];
            let mut r = format!("b:{}/{}", kinds[g.range(0, 4) as usize], g.range(0, 40));
            r.push_str(&"z".repeat(g.range(0, 9) as usize));
            r
        };
        let (mut yes, mut no) = (0, 0);
        for _ in 0..300 {
            let mut d = Dirty::default();
            for _ in 0..g.range(0, 12) {
                d.refs.insert(name(&mut g));
            }
            let by_hash = DirtyRefs::new(&d);
            for _ in 0..40 {
                // Half of them dirty ones, or their prefixes' parts.
                let mut r = match d
                    .refs
                    .iter()
                    .nth(g.range(0, 2 * d.refs.len() as i64) as usize)
                {
                    Some(x) => x.clone(),
                    None => name(&mut g),
                };
                if g.range(0, 2) == 0 {
                    r = format!("{r}#{}", g.range(0, 3));
                }
                let want = Scope::Dirty(&d).reference(&r);
                assert_eq!(by_hash.reference(&r), want, "{r} in {:?}", d.refs);
                if want {
                    yes += 1
                } else {
                    no += 1
                }
                let refs = vec![r.clone(), name(&mut g)];
                assert_eq!(by_hash.any(&refs), Scope::Dirty(&d).any(&refs));
            }
        }
        assert!(
            yes > 500 && no > 500,
            "the seeds test too little: {yes} and {no}"
        );
    }

    #[test]
    fn a_track_touching_a_via_or_pad_off_its_centre_is_warned() {
        let warned = |s: &BoardShapes| {
            let c = connect::connect("b", s);
            connect_off_centre(&c, s, "b", super::Scope::All)
        };
        // Ends at the via's centre: nothing.
        let mut s = board(20 * MM, 10 * MM);
        s.via("v1", "a", (10 * MM, 5 * MM), 300 * UM, 600 * UM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        );
        assert!(warned(&s).is_empty());
        // Ends inside the via, 100 µm short of its centre: warned.
        let mut s = board(20 * MM, 10 * MM);
        s.via("v1", "a", (10 * MM, 5 * MM), 300 * UM, 600 * UM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM), (10 * MM - 100 * UM, 5 * MM)],
        );
        let f = warned(&s);
        assert_eq!(codes(&f), [Code::DrcConnectOffCentre], "{f:?}");
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].details["at"], json!([10 * MM, 5 * MM]));
        assert_eq!(f[0].details["to"], json!("b:via/v1"));
        assert_eq!(f[0].details["off_nm"], json!(100 * UM));
        // Passes over the via without a vertex at its centre: warned.
        let mut s = board(20 * MM, 10 * MM);
        s.via("v1", "a", (10 * MM, 5 * MM), 300 * UM, 600 * UM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM + 200 * UM), (18 * MM, 5 * MM + 200 * UM)],
        );
        assert_eq!(codes(&warned(&s)), [Code::DrcConnectOffCentre]);
        // A pad: ending at its centre passes, ending at its edge is warned.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "1", (10 * MM, 5 * MM), (MM, MM), Some("a"));
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        );
        s.track(
            "t2",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(10 * MM, 9 * MM), (10 * MM, 5 * MM + 450 * UM)],
        );
        let f = warned(&s);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].refs, ["b:track/t2"]);
        // Another net's via: a short, not this warning.
        let mut s = board(20 * MM, 10 * MM);
        s.via("v1", "b", (10 * MM, 5 * MM), 300 * UM, 600 * UM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 5 * MM), (10 * MM - 100 * UM, 5 * MM)],
        );
        assert!(warned(&s).is_empty());
    }

    #[test]
    fn a_via_with_a_bad_drill_and_diameter_is_one_finding() {
        let mut s = board(20 * MM, 10 * MM);
        s.via(
            "v1",
            "a",
            (10 * MM, 5 * MM),
            P.drill_min_nm - 1,
            P.via_diameter_min_nm - 1,
        );
        let f = drills(&s, "b", P, super::Scope::All);
        assert_eq!(codes(&f), [Code::DrcDrill], "{f:?}");
        assert_eq!(f[0].details["drill_nm"], json!(P.drill_min_nm - 1));
        assert_eq!(
            f[0].details["diameter_nm"],
            json!(P.via_diameter_min_nm - 1)
        );
    }

    /// Board lint's findings are set apart before severities and waivers
    /// (ryueda 16.H): never DRC's findings, counts or delta.
    #[test]
    fn lint_findings_are_set_apart_from_drcs() {
        let jog = finding(
            Code::PcbJog,
            Severity::Warning,
            "b",
            vec!["b:track/t1".into()],
            "a jog".into(),
            json!({"lint": true, "units": 1}),
        );
        let drill = finding(
            Code::DrcDrill,
            Severity::Error,
            "b",
            vec!["x".into()],
            "a drill".into(),
            Value::Null,
        );
        let mut raw = vec![jog, drill];
        sort(&mut raw);
        let raw: Vec<Arc<Finding>> = raw.into_iter().map(Arc::new).collect();
        let (file, mut rules) = (super::super::rules::RulesFile::default(), Rules::plain(P));
        let m = merged(&raw, &rules, &file, "b", None);
        assert_eq!(m.findings.len(), 1);
        assert_eq!(m.findings[0].code, Code::DrcDrill);
        assert_eq!(m.lint.len(), 1);
        assert_eq!(m.lint[0].code, Code::PcbJog);
        // Mandatory (ryueda 16.I): lint's still, and DRC's error too.
        rules.lint_mandatory = vec![(Code::PcbJog, crate::board::lint::Layer::Project)];
        let m = merged(&raw, &rules, &file, "b", None);
        assert_eq!(m.lint.len(), 1);
        assert_eq!(m.findings.len(), 2);
        let f = (m.findings.iter())
            .find(|f| f.code == Code::LintMandatory)
            .unwrap();
        assert!(f.is_error());
        assert_eq!(f.refs, ["b:track/t1"]);
        assert_eq!(f.details["code"], "pcb_jog");
        assert_eq!(f.details["rule"], "pcb_jog");
        assert_eq!(f.details["layer"], "project");
        assert_ne!(
            f.id,
            finding_id(Code::LintMandatory, "b", &f.refs),
            "of its rule"
        );
    }

    /// A track's slivers fold in the order of their places, whichever of
    /// them an edit kept (ryueda 16.H).
    #[test]
    fn a_kept_sliver_folds_where_a_rebuild_puts_it() {
        let at = |x: i64| {
            Arc::new(finding(
                Code::CopperSliver,
                Severity::Warning,
                "b",
                vec!["b:track/t".into()],
                format!("at {x}"),
                json!({"at": [x, 0], "layer": "top"}),
            ))
        };
        let fresh = unique_arcs(&[at(1), at(2), at(3)]);
        // The far two kept, the near one judged again.
        let live = unique_arcs(&merge_sorted(vec![at(2), at(3)], vec![at(1)]));
        assert_eq!(json!(*live[0]), json!(*fresh[0]));
        assert_eq!(live[0].message, "at 1");
    }

    #[test]
    fn findings_sharing_an_id_are_merged() {
        let a = finding(
            Code::DrcDrill,
            Severity::Error,
            "b",
            vec!["x".into()],
            "one".into(),
            json!({"n": 1}),
        );
        let b = finding(
            Code::DrcDrill,
            Severity::Error,
            "b",
            vec!["x".into()],
            "two".into(),
            json!({"n": 2}),
        );
        let c = finding(
            Code::DrcDrill,
            Severity::Error,
            "b",
            vec!["y".into()],
            "three".into(),
            Value::Null,
        );
        let f = unique(vec![a, b, c]);
        assert_eq!(f.len(), 2);
        assert_eq!(
            f[0].details["also"],
            json!([{"message": "two", "details": {"n": 2}}])
        );
        let ids: BTreeSet<&str> = f.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids.len(), f.len());
    }

    /// #1358: #1357's fuzz input made 2,028 holes of 3.5 mm on a 0.2 mm
    /// pitch, about a million overlapping pairs; they are one finding.
    #[test]
    fn thousands_of_overlapping_holes_are_one_finding() {
        let mut s = board(40 * MM, 30 * MM);
        for i in 0..2_028_i64 {
            s.hole(
                &format!("h{i}"),
                (5 * MM + (i % 52) * 200 * UM, 5 * MM + (i / 52) * 200 * UM),
                3_500 * UM,
            );
        }
        let f = hole_spacing(&s, "b", P, super::Scope::All);
        assert_eq!(codes(&f), [Code::DrcHoleSpacing]);
        assert_eq!(f[0].refs.len(), 2_028);
        assert_eq!(f[0].details["overlapping"], 2_028);
        assert!(
            f[0].message.starts_with("2028 holes overlap: b:hole/h0, "),
            "{}",
            f[0].message
        );
        assert!(f[0].message.ends_with(" and 2025 more"), "{}", f[0].message);
    }

    /// Two clusters and a pair under the rule: a finding each, the
    /// overlapping pair's as before (#1358).
    #[test]
    fn overlapping_holes_cluster_and_a_near_pair_stays_a_pair() {
        let mut s = board(40 * MM, 30 * MM);
        s.hole("a1", (5 * MM, 5 * MM), MM)
            .hole("a2", (5 * MM + 500 * UM, 5 * MM), MM)
            .hole("a3", (5 * MM + MM, 5 * MM), MM)
            .hole("b1", (20 * MM, 5 * MM), MM)
            .hole("b2", (20 * MM + 500 * UM, 5 * MM), MM)
            .hole("c1", (30 * MM, 5 * MM), MM)
            .hole("c2", (30 * MM + MM + P.hole_spacing_nm - 1, 5 * MM), MM);
        let mut f = hole_spacing(&s, "b", P, super::Scope::All);
        sort(&mut f);
        let refs: Vec<&[String]> = f.iter().map(|x| x.refs.as_slice()).collect();
        assert_eq!(
            refs,
            [
                &["b:hole/a1", "b:hole/a2", "b:hole/a3"][..],
                &["b:hole/b1", "b:hole/b2"][..],
                &["b:hole/c1", "b:hole/c2"][..],
            ]
        );
        assert_eq!(
            f[0].message,
            "3 holes overlap: b:hole/a1, b:hole/a2, b:hole/a3"
        );
        assert_eq!(f[1].details["distance_nm"], 0);
        assert_eq!(f[2].details["distance_nm"], json!(P.hole_spacing_nm - 1));
    }

    /// #1358's backstop: a code's findings past the cap are counted, not
    /// listed, and still count as errors.
    #[test]
    fn findings_past_the_cap_are_counted_by_code() {
        let one = |code, i: usize| {
            finding(
                code,
                Severity::Error,
                "b",
                vec![format!("b:x/{i:05}")],
                "x".into(),
                Value::Null,
            )
        };
        let mut f: Vec<Finding> = (0..CAP + 7).map(|i| one(Code::DrcHoleSpacing, i)).collect();
        f.extend((0..3).map(|i| one(Code::DrcDrill, i)));
        sort(&mut f);
        let cut = cap(&mut f);
        assert_eq!(f.len(), CAP + 3);
        assert_eq!(
            cut.get("drc_hole_spacing"),
            Some(&Truncated {
                count: 7,
                errors: 7,
                warnings: 0,
                waived: 0
            })
        );
        assert!(!cut.contains_key("drc_drill"));
        assert_eq!(f.last().unwrap().refs, ["b:x/00999"]);
    }

    /// A finding past the cap is made in [`BoardCheck::uncapped`] as a
    /// listed one is: a waiver naming it waives it there too (review of
    /// #2059), so no caller of `uncapped` counts it an error.
    #[test]
    fn a_waived_finding_past_the_cap_is_waived_in_uncapped() {
        use crate::board::file::{HOLE_KIND, Hole, RULES_KIND};
        use crate::board::rules::{RulesFile, Waiver};
        let (dir, _) = crate::board::shapes::tests::session_with_via_in_pour();
        let root = dir.path().join("board");
        let at = root.join("boards/b");
        std::fs::create_dir_all(at.join("holes")).unwrap();
        // Holes under the least drill, off the board: past the cap.
        for i in 0..(CAP as i64) + 20 {
            let h = Hole {
                at: [-5_000_000 - (i % 50) * 1_000_000, (i / 50) * 1_000_000],
                drill_nm: 300_000,
                plated: false,
                pad_nm: None,
                net: None,
                unused: Default::default(),
                tented: false,
                mcad: None,
            };
            std::fs::write(
                at.join(format!("holes/h{i:04}.json")),
                crate::doc::to_string(&h, HOLE_KIND, 1),
            )
            .unwrap();
        }
        let b = crate::id::Id::parse("b", "board").unwrap();
        let mut s = crate::session::Session::open(&root).unwrap();
        let c = s.board_check(&b).unwrap();
        assert!(c.truncated.contains_key("drc_drill"), "{:?}", c.truncated);
        let listed: BTreeSet<String> = c.findings.iter().map(|f| f.id.clone()).collect();
        let found = c.uncapped();
        let cut = found
            .iter()
            .find(|f| f.code == Code::DrcDrill && !listed.contains(&f.id))
            .expect("a drill finding past the cap");
        assert!(cut.waived.is_none() && cut.is_error());
        let mut rules = RulesFile::default();
        rules.waivers.insert(
            cut.id.clone(),
            Waiver {
                code: Code::DrcDrill,
                refs: cut.refs.clone(),
                reason: "seeded".into(),
                by: "test".into(),
                limit: None,
            },
        );
        std::fs::write(
            at.join("rules.json"),
            crate::doc::to_string(&rules, RULES_KIND, 3),
        )
        .unwrap();
        let mut s = crate::session::Session::open(&root).unwrap();
        let c = s.board_check(&b).unwrap();
        assert!(
            !c.findings.iter().any(|f| f.id == cut.id),
            "the waived finding is still past the cap"
        );
        let found = c.uncapped();
        let again = found
            .iter()
            .find(|f| f.id == cut.id)
            .expect("past the cap, in uncapped");
        assert!(again.waived.is_some(), "{:?}", again.waived);
        assert!(!again.is_error());
    }

    /// #1358: the cap never hides an error behind waived findings: a
    /// code's unwaived findings are listed first, the waived ones past the
    /// cap counted, and what is listed stays in sorted order.
    #[test]
    fn the_cap_lists_unwaived_findings_before_waived_ones() {
        let one = |i: usize| {
            let mut f = finding(
                Code::DrcClearance,
                Severity::Error,
                "b",
                vec![format!("b:x/{i:05}")],
                "x".into(),
                Value::Null,
            );
            // The first thousand and ten waived, the last five not.
            if i < CAP + 10 {
                f.waived = Some(json!({"reason": "seeded"}));
            }
            f
        };
        let mut f: Vec<Finding> = (0..CAP + 15).map(one).collect();
        sort(&mut f);
        let cut = cap(&mut f);
        assert_eq!(f.len(), CAP);
        assert_eq!(f.iter().filter(|f| f.is_error()).count(), 5);
        assert_eq!(
            cut.get("drc_clearance"),
            Some(&Truncated {
                count: 15,
                errors: 0,
                warnings: 0,
                waived: 15
            })
        );
        assert!(f.windows(2).all(|w| w[0].refs < w[1].refs));
        assert_eq!(f.last().unwrap().refs, [format!("b:x/{:05}", CAP + 14)]);

        // Waived warnings past the cap are warnings as listed ones are,
        // and waived.
        let mut w: Vec<Finding> = (0..CAP + 2)
            .map(|i| {
                let mut f = finding(
                    Code::DrcDrill,
                    Severity::Warning,
                    "b",
                    vec![format!("b:w/{i:05}")],
                    "w".into(),
                    Value::Null,
                );
                f.waived = Some(json!({"reason": "seeded"}));
                f
            })
            .collect();
        sort(&mut w);
        assert_eq!(
            cap(&mut w).get("drc_drill"),
            Some(&Truncated {
                count: 2,
                errors: 0,
                warnings: 2,
                waived: 2
            })
        );
    }

    /// #1383: a plated hole's ring is judged as a through pad's, its
    /// netless copper joined to a net is a short, and its drill is plated.
    #[test]
    fn a_plated_holes_ring_is_judged_as_a_pads() {
        // A 3.2 mm drill in a 3.3 mm ring: 50 µm, under the PTH rule.
        let mut s = board(20 * MM, 10 * MM);
        s.plated_hole("m1", (10 * MM, 5 * MM), 3_200 * UM, 3_300 * UM, None);
        let f = rings(&connect::connect("b", &s), &s, P, super::Scope::All);
        assert_eq!(codes(&f), [Code::DrcAnnularRing]);
        assert_eq!(f[0].refs, ["b:hole/m1"]);
        let mut s = board(20 * MM, 10 * MM);
        s.plated_hole("m1", (10 * MM, 5 * MM), 3_200 * UM, 6 * MM, None);
        assert!(rings(&connect::connect("b", &s), &s, P, super::Scope::All).is_empty());
        assert!(drills(&s, "b", P, super::Scope::All).is_empty());
        // Of no net, a track of a's across it: a short naming it.
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .track(
                "t",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
            );
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
        assert!(f[0].refs.contains(&"b:hole/m1".to_owned()), "{f:?}");
        // On a's net, the same copper is a's.
        let mut s = board(20 * MM, 10 * MM);
        s.plated_hole("m1", (10 * MM, 5 * MM), 3_200 * UM, 6 * MM, Some("a"))
            .smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .track(
                "t",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
            );
        assert!(copper(&connect::connect("b", &s), false).is_empty());
    }

    /// ryueda 16.F: two pads of nets a creepage rule holds, 2 mm apart,
    /// on a 20 x 10 mm board with `cuts`.
    fn occ_of(reference: &str, nets: &[&str], open: &[&str]) -> crate::board::occ::OccData {
        crate::board::occ::OccData {
            reference: reference.into(),
            refdes: Some(reference.to_uppercase()),
            value: None,
            footprint_ref: None,
            libraries: Vec::new(),
            footprint_error: None,
            nets: nets
                .iter()
                .map(|p| (p.to_string(), "a".to_owned()))
                .collect(),
            dnp: false,
            jumper: None,
            jumper_kind: None,
            assembly: Default::default(),
            unconnected: open
                .iter()
                .map(|p| (p.to_string(), (p.to_string(), format!("d:{reference}/{p}"))))
                .collect(),
        }
    }

    /// ryueda 16.F (Q2382): a pad whose pin is on no net is
    /// `pin_unconnected` on the board, naming its pad, pin and part; a pin
    /// marked not connected (never in `unconnected`) and a part with no
    /// netted pin are clean, and `erc.json` turns it off or waives it.
    #[test]
    fn a_pad_whose_pin_is_on_no_net_is_pin_unconnected() {
        let mut s = crate::board::testing::board(10 * MM, 10 * MM);
        s.smd("u1", "1", (2 * MM, 5 * MM), (MM, MM), Some("a"))
            .smd("u1", "2", (3 * MM, 5 * MM), (MM, MM), None)
            .smd("u2", "1", (5 * MM, 5 * MM), (MM, MM), None)
            .smd("u3", "1", (7 * MM, 5 * MM), (MM, MM), Some("a"))
            .smd("u3", "2", (8 * MM, 5 * MM), (MM, MM), None);
        let occs = [
            Occ::new(occ_of("u1", &["1"], &["2"]), None),
            Occ::new(occ_of("u2", &[], &["1"]), None),
            Occ::new(occ_of("u3", &["1"], &[]), None),
        ];
        let d = crate::id::Id::parse("d", "design").unwrap();
        let mut erc = crate::erc::Config::default();
        let f = pins_unconnected("b", &d, &occs, &s, &erc);
        assert_eq!(codes(&f), [Code::PinUnconnected], "{f:?}");
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].refs, ["b:u1/2", "d:u1/2"]);
        assert_eq!(
            f[0].details,
            json!({"pin": "2", "pad": "2", "part": "U1", "board": "b"})
        );
        let id = crate::erc::finding_id(Code::PinUnconnected, &d, &["d:u1/2".into()]);
        erc.waivers.insert(
            id,
            serde_json::from_value(json!({"reason": "spare", "by": "agent"})).unwrap(),
        );
        assert!(
            pins_unconnected("b", &d, &occs, &s, &erc).is_empty(),
            "waived"
        );
        erc.waivers.clear();
        erc.severity
            .insert("pin_unconnected".into(), crate::erc::Level::Off);
        assert!(pins_unconnected("b", &d, &occs, &s, &erc).is_empty(), "off");
    }

    fn hv(cuts: &[(i64, i64, i64, i64)], layers: usize) -> BoardShapes {
        let mut s = crate::board::testing::cut_board(20 * MM, 10 * MM, cuts);
        s.layers(layers);
        s.smd("j1", "1", (8 * MM, 5 * MM), (MM, MM), Some("hv"))
            .smd("j2", "1", (11 * MM, 5 * MM), (MM, MM), Some("lv"));
        s.relayer();
        s
    }

    fn creeping(s: &BoardShapes, mm: f64) -> Vec<Finding> {
        let r = rules_16f(json!({"classes": {}, "scoped": {"hv": {
            "priority": 1, "scope": {"net": "hv"}, "scope2": {"net": "lv"}, "set": {"creepage_nm": (mm * 1e6) as i64}}}}));
        creepage(&connect::connect("b", s), s, "b", &r)
    }

    /// ryueda 16.F: two nets nearer over the surface than their rule.
    #[test]
    fn two_hv_nets_too_close_over_the_surface_are_drc_creepage() {
        let s = hv(&[], 2);
        let f = creeping(&s, 2.5);
        assert_eq!(codes(&f), [Code::DrcCreepage], "{f:?}");
        assert_eq!(f[0].details["distance_nm"], json!(2 * MM));
        assert_eq!(f[0].details["min_nm"], json!(2_500_000));
        assert_eq!(f[0].details["layer"], "top");
        assert_eq!(f[0].details["points"].as_array().unwrap().len(), 2);
        assert!(creeping(&s, 2.0).is_empty(), "exactly the rule is clean");
    }

    /// ryueda 16.F: a slot between them lengthens the path past the rule.
    #[test]
    fn a_slot_lengthens_the_path_past_the_rule() {
        // A 1 mm slot across x = 9.5 mm from y = 2 mm to 8 mm: round its
        // end from (8.5, 5.5) to (9, 8) to (10, 8) to (10.5, 5.5).
        let s = hv(&[(9 * MM, 2 * MM, 10 * MM, 8 * MM)], 2);
        let leg = ryu_math::sqrt(0.5 * 0.5 + 2.5 * 2.5) * 1e6;
        let round = (2.0 * leg + 1e6).round() as i64;
        let f = creeping(&s, 7.0);
        assert_eq!(codes(&f), [Code::DrcCreepage], "{f:?}");
        assert_eq!(f[0].details["distance_nm"], json!(round));
        assert_eq!(f[0].details["points"].as_array().unwrap().len(), 4);
        assert!(creeping(&s, 2.5).is_empty(), "{round} nm is past 2.5 mm");
    }

    /// ryueda 16.F: creepage as it was first written, every net's copper
    /// merged and every pair tried: the reference the reaching nets and
    /// the raw boxes are held to.
    fn creepage_whole(
        conn: &Connectivity,
        s: &BoardShapes,
        board: &str,
        rules: &Rules,
    ) -> Vec<Finding> {
        use ryu_board::geom::{Point, Rect};
        let Some(widest) = rules.widest_apart(Apart::Surface) else {
            return Vec::new();
        };
        let _stage = crate::profile::stage("drc.creepage");
        let n = s.n();
        let layout = &conn.built.layout;
        let opts = ryu_copper::poly::FlattenOptions::default();
        let obstacles: Vec<Vec<Point>> = crate::board::pour::flat(&s.outline)
            .polygons
            .iter()
            .flat_map(|p| p.holes.iter().cloned())
            .collect();
        let mut outer = vec![0];
        if n > 1 {
            outer.push(n - 1);
        }
        let per: Vec<Vec<Finding>> = outer
            .par_iter()
            .map(|&l| {
                let lname = crate::board::file::CopperLayer::at(l, n).short();
                let Some(li) = layout
                    .layers
                    .iter()
                    .position(|x| x.name == format!("copper.{lname}"))
                else {
                    return Vec::new();
                };
                // Each net's copper on the layer, merged, with its box.
                let mut parts: BTreeMap<&str, Vec<_>> = BTreeMap::new();
                for it in layout.items.values().filter(|it| it.layer == li) {
                    if let Some(net) = it.net.as_deref() {
                        parts
                            .entry(net)
                            .or_default()
                            .extend(ryu_copper::poly::flatten_shape(&it.shape, &opts));
                    }
                }
                let nets: Vec<(&str, Vec<Vec<Point>>, Rect)> = parts
                    .into_iter()
                    .filter_map(|(net, p)| {
                        let m = ryu_copper::poly::merge_layer(&p, &[]);
                        let rings: Vec<Vec<Point>> = m
                            .polygons
                            .iter()
                            .flat_map(|x| x.rings().cloned())
                            .collect();
                        let b = m.bounds()?;
                        Some((net, rings, b))
                    })
                    .collect();
                let mut out = Vec::new();
                for (i, (a, ra, ba)) in nets.iter().enumerate() {
                    for (b, rb, bb) in &nets[i + 1..] {
                        if bb.min.x > ba.max.x + widest
                            || ba.min.x > bb.max.x + widest
                            || bb.min.y > ba.max.y + widest
                            || ba.min.y > bb.max.y + widest
                        {
                            continue;
                        }
                        let (sa, sb) = (rules.subject_net(Some(a)), rules.subject_net(Some(b)));
                        let Some((min, source)) = rules.apart_of(Apart::Surface, &sa, &sb) else {
                            continue;
                        };
                        let Some(path) = ryu_copper::measure::creepage::creepage(ra, rb, &obstacles, min)
                        else {
                            continue;
                        };
                        out.push(finding(
                            Code::DrcCreepage,
                            Severity::Error,
                            board,
                            vec![format!("{board}:net:{a}"), format!("{board}:net:{b}")],
                            format!(
                                "nets {a} and {b} are {:.3} mm apart over {lname}'s surface, under their {:.3} mm creepage",
                                path.length_nm as f64 / 1e6,
                                min as f64 / 1e6
                            ),
                            json!({"nets": [a, b], "layer": lname, "distance_nm": path.length_nm,
                                   "min_nm": min,
                                   "points": path.points.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>(),
                                   "rule": source}),
                        ));
                    }
                }
                out
            })
            .collect();
        per.into_iter().flatten().collect()
    }

    /// ryueda 16.F: what creepage says, through the nets some rule can
    /// reach and the raw boxes, is exactly what merging every net says:
    /// where a creepage rule applies (by pair, by class, by default) and
    /// where none can (pair rules by kind, a class of no net).
    #[test]
    fn creepage_through_the_reached_nets_says_what_every_net_says() {
        let mut s = crate::board::testing::cut_board(
            30 * MM,
            10 * MM,
            &[(14 * MM, 2 * MM, 15 * MM, 8 * MM)],
        );
        s.layers(2);
        s.smd("j1", "1", (8 * MM, 5 * MM), (MM, MM), Some("hv"))
            .smd("j2", "1", (11 * MM, 5 * MM), (MM, MM), Some("lv"))
            .smd("j3", "1", (13 * MM, 3 * MM), (MM, MM), Some("x"))
            .smd("j4", "1", (17 * MM, 3 * MM), (MM, MM), Some("y"))
            .track(
                "t1",
                "x",
                CopperLayer::Bottom,
                200 * UM,
                &[(13 * MM, 7 * MM), (20 * MM, 7 * MM)],
            )
            .track(
                "t2",
                "hv",
                CopperLayer::Bottom,
                200 * UM,
                &[(2 * MM, 8 * MM), (25 * MM, 8 * MM)],
            );
        s.relayer();
        let c = connect::connect("b", &s);
        let applies = [
            json!({"classes": {}, "scoped": {"hv": {"priority": 1, "scope": {"net": "hv"},
                "scope2": {"net": "lv"}, "set": {"creepage_nm": 4 * MM}}}}),
            json!({"defaults": {"creepage_nm": 3 * MM}, "classes": {}}),
            json!({"classes": {}, "scoped": {"one": {"priority": 1, "scope": {"net": "x"},
                "set": {"creepage_nm": 5 * MM}}}}),
        ];
        let none = [
            json!({"classes": {}, "scoped": {"kinds": {"priority": 1, "scope": {"kind": "via"},
                "scope2": {"kind": "smd_pad"}, "set": {"creepage_nm": 4 * MM}}}}),
            json!({"classes": {"hvc": {"creepage_nm": 4 * MM}}}),
        ];
        for (k, file) in applies.iter().chain(&none).enumerate() {
            let r = rules_16f(file.clone());
            let new = creepage(&c, &s, "b", &r);
            let whole = creepage_whole(&c, &s, "b", &r);
            assert_eq!(format!("{new:?}"), format!("{whole:?}"), "rules {k}");
            let reaches = ["hv", "lv", "x", "y"]
                .iter()
                .any(|n| r.apart_reaches(Apart::Surface, &r.subject_net(Some(n))));
            if k < applies.len() {
                assert!(!new.is_empty(), "rules {k} found nothing");
                assert!(reaches, "rules {k}");
            } else {
                assert!(new.is_empty() && !reaches, "rules {k}: {new:?}");
            }
        }
    }

    /// ryueda 27.A: what skips a pair before its copper is merged skips
    /// only pairs with no creepage: by each side's scopes, and by the
    /// kinds a layer has.
    #[test]
    fn only_pairs_with_no_creepage_are_skipped() {
        use crate::query::Kind;
        let kinds = [Kind::Via, Kind::SmdPad, Kind::Track];
        let set = json!({"creepage_nm": MM});
        let pair = |a: serde_json::Value, b: serde_json::Value| {
            json!({"classes": {}, "scoped": {"r": {"priority": 1, "scope": a, "scope2": b,
                "set": set}}})
        };
        let one = |a: serde_json::Value| json!({"classes": {}, "scoped": {"r": {"priority": 1, "scope": a, "set": set}}});
        let files = [
            pair(json!({"kind": "via"}), json!({"kind": "smd_pad"})),
            pair(json!({"net": "hv"}), json!({"net": "lv"})),
            pair(
                json!({"all": [{"net": "hv"}, {"kind": "via"}]}),
                json!({"not": {"kind": "via"}}),
            ),
            pair(json!({"layer": ["bottom"]}), json!({"everything": true})),
            one(json!({"kind": "via"})),
            one(json!({"all": [{"net": "hv"}, {"layer": ["top"]}]})),
            json!({"classes": {}, "defaults": set}),
        ];
        let (mut bound, mut free, mut ruled_out) = (0, 0, 0);
        for file in files {
            let r = rules_16f(file);
            for layer in ["top", "bottom"] {
                let subject = |net, kind| {
                    let mut s = r.subject_net(Some(net));
                    s.kind = Some(kind);
                    s.layer = Some(layer);
                    s
                };
                for ka in kinds {
                    for kb in kinds {
                        let possible =
                            r.apart_possible(Apart::Surface, &BTreeSet::from([ka, kb]), layer);
                        ruled_out += usize::from(!possible);
                        for (na, nb) in [("hv", "lv"), ("lv", "hv"), ("hv", "x"), ("x", "y")] {
                            let (a, b) = (subject(na, ka), subject(nb, kb));
                            let has = r.apart_of(Apart::Surface, &a, &b).is_some();
                            assert_eq!(
                                r.apart_sides(Apart::Surface, &a)
                                    .binds(&r.apart_sides(Apart::Surface, &b)),
                                has,
                                "{na} {ka:?}, {nb} {kb:?} on {layer}"
                            );
                            assert!(possible || !has, "{ka:?}, {kb:?} on {layer}");
                            *(if has { &mut bound } else { &mut free }) += 1;
                        }
                    }
                }
            }
        }
        assert!(bound > 0 && free > 0 && ruled_out > 0);
    }

    /// ryueda 27.A: a creepage between vias and pads holds a via too near a
    /// pad, and says nothing of two pads or on a board with no via.
    #[test]
    fn a_creepage_by_kind_holds_only_those_kinds() {
        let board_of = |via: bool| {
            let mut s = board(30 * MM, 10 * MM);
            s.layers(2);
            s.smd("j1", "1", (8 * MM, 5 * MM), (MM, MM), Some("hv"))
                .smd("j2", "1", (11 * MM, 5 * MM), (MM, MM), Some("lv"));
            if via {
                s.via("v", "x", (14 * MM, 5 * MM), 300 * UM, 600 * UM);
            }
            s.relayer();
            s
        };
        let r = rules_16f(json!({"classes": {}, "scoped": {"k": {"priority": 1,
            "scope": {"kind": "via"}, "scope2": {"kind": "smd_pad"},
            "set": {"creepage_nm": 4 * MM}}}}));
        let nets = |s: &BoardShapes| -> Vec<serde_json::Value> {
            (creepage(&connect::connect("b", s), s, "b", &r).iter())
                .map(|f| f.details["nets"].clone())
                .collect()
        };
        assert_eq!(nets(&board_of(true)), [json!(["lv", "x"])]);
        assert!(nets(&board_of(false)).is_empty());
    }

    /// ryueda 16.F: copper under dielectric isn't judged for creepage.
    #[test]
    fn inner_layers_are_not_judged() {
        let mut s = crate::board::testing::cut_board(20 * MM, 10 * MM, &[]);
        s.layers(4)
            .track(
                "a",
                "hv",
                CopperLayer::Inner(1),
                200 * UM,
                &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
            )
            .track(
                "b",
                "lv",
                CopperLayer::Inner(1),
                200 * UM,
                &[(9 * MM, 5 * MM), (15 * MM, 5 * MM)],
            );
        s.relayer();
        assert!(creeping(&s, 5.0).is_empty());
    }

    /// ryueda 16.F: rules from JSON over JLC's two-layer preset.
    fn rules_16f(file: serde_json::Value) -> Rules {
        Rules::from_parts(
            Arc::new(preset::JLC_4L.clone()),
            Some(serde_json::from_value(file).unwrap()),
            Default::default(),
        )
    }

    /// ryueda 16.F: under a 45 rule a right angle is route_corner, a 45°
    /// turn is clean; under 90 a right angle is clean.
    #[test]
    fn a_right_angle_under_a_45_rule_is_route_corner() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(2)
            .track(
                "right",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(MM, MM), (5 * MM, MM), (5 * MM, 5 * MM)],
            )
            .track(
                "chamfer",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(MM, 7 * MM), (5 * MM, 7 * MM), (6 * MM, 8 * MM)],
            );
        let run = |r: &Rules| corners_in(&Find::whole(&s), 2, "b", r, Scope::All);
        assert!(run(&rules_16f(json!({}))).is_empty(), "off until set");
        let f = run(&rules_16f(
            json!({"defaults": {"corners": {"style": "45"}}}),
        ));
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::RouteCorner);
        assert_eq!(f[0].refs, ["b:track/right"]);
        assert_eq!(f[0].details["angle_mdeg"], 90_000);
        assert_eq!(f[0].details["at"], json!([5 * MM, MM]));
        assert_eq!(f[0].details["why"], "turn");
        let f = run(&rules_16f(
            json!({"defaults": {"corners": {"style": "90"}}}),
        ));
        let why: Vec<(&str, &str)> = f
            .iter()
            .map(|f| (f.refs[0].as_str(), f.details["why"].as_str().unwrap()))
            .collect();
        assert_eq!(
            why,
            [("b:track/chamfer", "turn"), ("b:track/chamfer", "off_axis")],
            "{f:#?}"
        );
        assert!(
            run(&rules_16f(
                json!({"defaults": {"corners": {"style": "any"}}})
            ))
            .is_empty()
        );
    }

    /// ryueda 16.F: a 45° chamfer shorter than setback_min_nm is
    /// route_corner; one as long is clean.
    #[test]
    fn a_short_chamfer_is_under_its_setback() {
        let mut s = board(20 * MM, 10 * MM);
        // A 0.3 mm chamfer (0.3/√2 each way is not whole: 3 by 4 is 5).
        s.layers(2).track(
            "t",
            "sig",
            CopperLayer::Top,
            200 * UM,
            &[
                (MM, MM),
                (4 * MM, MM),
                (4 * MM + 300 * UM, MM + 300 * UM),
                (4 * MM + 300 * UM, 5 * MM),
            ],
        );
        let run = |r: &Rules| corners_in(&Find::whole(&s), 2, "b", r, Scope::All);
        let rule = |least: i64| {
            rules_16f(json!({"defaults": {"corners": {"style": "45", "setback_min_nm": least}}}))
        };
        // The chamfer is 0.3·√2 ≈ 0.424 mm long.
        let f = run(&rule(500_000));
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["why"], "setback");
        assert_eq!(f[0].details["setback_nm"], 424_264);
        assert!(run(&rule(424_264)).is_empty());
    }

    /// ryueda 16.F: under an arc rule an arc under radius_min_nm is
    /// route_corner, and a sharp vertex is too.
    #[test]
    fn an_arc_under_its_radius() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(2)
            .arc_track(
                "arc",
                "sig",
                CopperLayer::Top,
                200 * UM,
                [(2 * MM, 5 * MM), (3 * MM, 6 * MM), (4 * MM, 5 * MM)],
            )
            .track(
                "sharp",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(MM, MM), (5 * MM, MM), (5 * MM, 3 * MM)],
            );
        let run = |r: &Rules| corners_in(&Find::whole(&s), 2, "b", r, Scope::All);
        let f = run(&rules_16f(
            json!({"defaults": {"corners": {"style": "arc", "radius_min_nm": 2_000_000}}}),
        ));
        let why: Vec<(&str, &str)> = f
            .iter()
            .map(|f| (f.refs[0].as_str(), f.details["why"].as_str().unwrap()))
            .collect();
        assert_eq!(
            why,
            [("b:track/arc", "radius"), ("b:track/sharp", "turn")],
            "{f:#?}"
        );
        assert_eq!(f[0].details["radius_nm"], 1_000_000);
        let f = run(&rules_16f(
            json!({"defaults": {"corners": {"style": "arc", "radius_min_nm": 1_000_000}}}),
        ));
        assert_eq!(f.len(), 1, "{f:#?}");
    }

    /// ryueda 16.F: a net with more vias than its vias_max is one
    /// route_via_count at its vias; at the limit it is clean.
    #[test]
    fn a_net_over_its_via_count_is_route_via_count() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("a", "sig", (2 * MM, 2 * MM), 300 * UM, 600 * UM)
            .via("b", "sig", (4 * MM, 2 * MM), 300 * UM, 600 * UM)
            .via("c", "sig", (6 * MM, 2 * MM), 300 * UM, 600 * UM)
            .via("d", "pwr", (8 * MM, 2 * MM), 300 * UM, 600 * UM);
        let run = |s: &BoardShapes, r: &Rules| via_counts(&Find::whole(s), "b", r);
        assert!(run(&s, &rules_16f(json!({}))).is_empty(), "off until set");
        let r = rules_16f(json!({"defaults": {"vias_max": 2}}));
        let f = run(&s, &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::RouteViaCount);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].refs, ["b:via/a", "b:via/b", "b:via/c"]);
        assert_eq!(f[0].details["count"], 3);
        assert_eq!(f[0].details["max"], 2);
        s.vias.pop();
        s.vias.pop();
        assert!(run(&s, &r).is_empty(), "two vias at a max of two");
    }

    /// A 4-layer board: a through via of net a, a track of a on in1
    /// leaving it, and `rules`' via_stub_max.
    fn stub_board(max: i64) -> (BoardShapes, Rules) {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("v", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .track(
                "t",
                "a",
                CopperLayer::Inner(1),
                200 * UM,
                &[(5 * MM, 5 * MM), (10 * MM, 5 * MM)],
            );
        (s, rules_16f(json!({"defaults": {"via_stub_max_nm": max}})))
    }

    fn stubs(s: &BoardShapes, r: &Rules) -> Vec<Finding> {
        via_stubs(s, &crate::board::preset::jlc_4l_stackup(), &[], "b", r)
    }

    /// ryueda 16.F: a through via used only on in1 leaves its barrel
    /// below to the bottom, a stub longer than 1 mm on JLC's 1.6 mm
    /// stack; above, a short one to the top.
    #[test]
    fn a_through_via_used_on_in1_has_a_stub_to_the_bottom() {
        let (s, r) = stub_board(MM);
        let f = stubs(&s, &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::ViaStub);
        assert_eq!(f[0].details["layer"], "copper.bottom");
        assert_eq!(f[0].refs, ["b:via/v"]);
        let len = f[0].details["length_nm"].as_i64().unwrap();
        assert!(len > MM && len < 2 * MM, "{len}");
        // Under the top's short stub too at a micron.
        let (s, r) = stub_board(UM);
        assert_eq!(stubs(&s, &r).len(), 2);
        // Off until set.
        assert!(stubs(&s, &rules_16f(json!({}))).is_empty());
    }

    /// ryueda 16.F: back-drilling in2 and the bottom clears the stub.
    #[test]
    fn backdrilling_it_clears_the_stub() {
        let (mut s, r) = stub_board(MM);
        s.holes[0].backdrilled = Some(((2, 3), 500 * UM));
        assert!(stubs(&s, &r).is_empty(), "{:#?}", stubs(&s, &r));
    }

    /// ryueda 16.F: a blind top-in1 via used on both has no stub; its
    /// barrel ends at in1.
    #[test]
    fn a_blind_via_has_no_stub_past_its_span() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("v", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .track(
                "t",
                "a",
                CopperLayer::Inner(1),
                200 * UM,
                &[(5 * MM, 5 * MM), (10 * MM, 5 * MM)],
            )
            .track(
                "u",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 5 * MM), (5 * MM, 8 * MM)],
            );
        s.vias[0].to = 1;
        s.holes[0].span = (0, 1);
        let r = rules_16f(json!({"defaults": {"via_stub_max_nm": UM}}));
        assert!(stubs(&s, &r).is_empty(), "{:#?}", stubs(&s, &r));
    }

    /// ryueda 16.F: a net longer on the outer layers than its
    /// exposed_max_nm is route_exposed; its inner-layer length isn't
    /// counted.
    #[test]
    fn a_net_routed_too_long_on_outer_layers_is_route_exposed() {
        let mut s = board(40 * MM, 10 * MM);
        s.layers(4)
            .track(
                "a",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(MM, MM), (6 * MM, MM)],
            )
            .track(
                "b",
                "sig",
                CopperLayer::Bottom,
                200 * UM,
                &[(MM, 2 * MM), (5 * MM, 2 * MM)],
            )
            .track(
                "c",
                "sig",
                CopperLayer::Inner(1),
                200 * UM,
                &[(MM, 3 * MM), (31 * MM, 3 * MM)],
            );
        assert!(
            exposed(&s, "b", &rules_16f(json!({}))).is_empty(),
            "off until set"
        );
        // 9 mm outside, 30 mm inside.
        let f = exposed(
            &s,
            "b",
            &rules_16f(json!({"defaults": {"exposed_max_nm": 9 * MM - 1}})),
        );
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::RouteExposed);
        assert_eq!(f[0].refs, ["b:track/a", "b:track/b"]);
        assert_eq!(f[0].details["length_nm"], 9 * MM);
        assert!(
            exposed(
                &s,
                "b",
                &rules_16f(json!({"defaults": {"exposed_max_nm": 9 * MM}}))
            )
            .is_empty()
        );
    }

    /// ryueda 16.F: a via a micron off a style's drill or diameter is
    /// drc_via_style; one matching is clean; nothing without a style.
    #[test]
    fn a_via_matching_no_style_is_drc_via_style() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("ok", "sig", (2 * MM, 2 * MM), 300 * UM, 600 * UM)
            .via("drill", "sig", (4 * MM, 2 * MM), 301 * UM, 600 * UM)
            .via("dia", "sig", (6 * MM, 2 * MM), 300 * UM, 599 * UM);
        let run = |r: &Rules| via_styles_in(&Find::whole(&s), 4, "b", r, Scope::All);
        assert!(run(&rules_16f(json!({}))).is_empty(), "off until set");
        let r = rules_16f(json!({"defaults": {"via_styles": [
            {"id": "std", "drill_nm": 300_000, "diameter_nm": 600_000}]}}));
        let f = run(&r);
        let refs: Vec<&str> = f.iter().map(|f| f.refs[0].as_str()).collect();
        assert_eq!(refs, ["b:via/drill", "b:via/dia"], "{f:#?}");
        assert_eq!(f[0].code, Code::DrcViaStyle);
        assert_eq!(f[0].details["styles"], json!(["std"]));
        assert_eq!(f[0].details["span"], json!(["top", "bottom"]));
        assert_eq!(f[0].details["rule"], "board");
    }

    /// ryueda 16.F: a blind via matches only a style with its span; a
    /// through via only a style without one.
    #[test]
    fn a_blind_via_matches_only_a_style_with_its_span() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("blind", "sig", (2 * MM, 2 * MM), 200 * UM, 450 * UM)
            .via("through", "sig", (6 * MM, 2 * MM), 200 * UM, 450 * UM);
        s.vias[0].to = 1;
        let run = |r: &Rules| via_styles_in(&Find::whole(&s), 4, "b", r, Scope::All);
        let blind = json!({"id": "blind", "drill_nm": 200_000, "diameter_nm": 450_000,
            "from": "top", "to": "in1"});
        let r = rules_16f(json!({"defaults": {"via_styles": [blind]}}));
        let refs: Vec<String> = run(&r).iter().map(|f| f.refs[0].clone()).collect();
        assert_eq!(refs, ["b:via/through"]);
        let through = json!({"id": "through", "drill_nm": 200_000, "diameter_nm": 450_000});
        let r = rules_16f(json!({"defaults": {"via_styles": [through]}}));
        let refs: Vec<String> = run(&r).iter().map(|f| f.refs[0].clone()).collect();
        assert_eq!(refs, ["b:via/blind"]);
    }

    /// ryueda 16.F: a track on a layer its net's routing layers don't
    /// allow is route_layer, per track; a scoped rule judges only its
    /// scope; with no rule, nothing is judged.
    #[test]
    fn a_track_off_its_allowed_layers_is_route_layer() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .track(
                "t1",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(MM, MM), (5 * MM, MM)],
            )
            .track(
                "t2",
                "sig",
                CopperLayer::Inner(1),
                200 * UM,
                &[(MM, 3 * MM), (5 * MM, 3 * MM)],
            )
            .track(
                "t3",
                "pwr",
                CopperLayer::Inner(1),
                200 * UM,
                &[(MM, 5 * MM), (5 * MM, 5 * MM)],
            );
        let run = |r: &Rules| route_layers_in(&Find::whole(&s), 4, "b", r, Scope::All);
        assert!(run(&rules_16f(json!({}))).is_empty(), "off until set");
        let r = rules_16f(json!({"defaults": {"layers_allowed": ["top", "bottom"]}}));
        let f = run(&r);
        let refs: Vec<&str> = f.iter().map(|f| f.refs[0].as_str()).collect();
        assert_eq!(refs, ["b:track/t2", "b:track/t3"], "{f:#?}");
        assert_eq!(f[0].code, Code::RouteLayer);
        assert_eq!(f[0].details["layer"], "in1");
        assert_eq!(f[0].details["allowed"], json!(["top", "bottom"]));
        assert_eq!(f[0].details["rule"], "board");
        // Scoped: only sig is held to it.
        let r = rules_16f(
            json!({"scoped": {"sig": {"priority": 1, "scope": {"net": "sig"},
            "set": {"layers_allowed": ["top", "in2"]}}}}),
        );
        let f = run(&r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].refs, ["b:track/t2"]);
        assert_eq!(f[0].details["rule"], "rule:sig");
    }
}
