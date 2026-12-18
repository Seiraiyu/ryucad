//! DRC (design 732): a board's findings, ERC's shape, from its shapes,
//! its copper's connectivity against the design's netlist, and its
//! preset's rules. Every topology decision is `ryu-copper`'s exact
//! predicate; a rule a bound can't decide is reported, never dropped.

use super::connect::{self, Connectivity};
use super::layout::Key;
use super::load::BoardFiles;
use super::occ::{self, Occ};
use super::preset::{self, HoleKind, Preset};
use super::rules::Rules;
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
#[derive(Clone, Debug, PartialEq, Serialize)]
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

impl Finding {
    /// An error not waived.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error && self.waived.is_none()
    }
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
/// comparison was most of the merge).
fn order(a: &Finding, b: &Finding) -> std::cmp::Ordering {
    if a.code == b.code {
        return a.refs.cmp(&b.refs);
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
            format!("net {} is open: its pads lie on {} islands", o.net, o.islands.len()),
            json!({
                "net": o.net,
                "islands": o.islands.iter().map(|(_, ks)| json!({"pads": point_refs(c, ks)})).collect::<Vec<_>>(),
                "connections": next,
                "incomplete": incomplete,
            }),
        ));
    }
    for s in &c.report.shorts {
        let refs: Vec<String> = s
            .nets
            .iter()
            .flat_map(|(_, ks)| point_refs(c, ks))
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
                s.nets.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
            ),
            json!({
                "nets": s.nets.iter().map(|(n, ks)| json!({"net": n, "pads": point_refs(c, ks)})).collect::<Vec<_>>(),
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
            format!("copper on net {}'s pads claims another net; change its --net", m.net),
            json!({
                "net": m.net,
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
                o.net,
                if o.uncertain {
                    "copper the bounds can't place"
                } else {
                    "no copper"
                }
            ),
            json!({"net": o.net, "at": [o.at.x, o.at.y], "uncertain": o.uncertain}),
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
                    on.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ")
                ),
                json!({"nets": on, "netless": pads, "incomplete": incomplete}),
            )
        })
        .collect()
}

/// Islands no netlist point landed on whose items claim two nets or more:
/// the compare has no pad to judge them by, and clearance sees one
/// island, so they are shorts here, with the touching pairs of items.
fn pad_free_shorts(c: &Connectivity, incomplete: bool) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let net_of = |k: &Key| c.copper.item(k).and_then(|it| it.net.clone());
    let mut out = Vec::new();
    for island in c.view.iter() {
        let claims: BTreeSet<&String> = island.claims.iter().collect();
        if claims.len() < 2 || pointed(c, &island.id) {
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
        let refs = carriers(c, &island.id);
        let nets: Vec<&String> = claims.into_iter().collect();
        out.push(finding(
            Code::NetShort,
            Severity::Error,
            board,
            refs,
            format!(
                "nets {} are joined by copper on no pad",
                nets.iter()
                    .map(|n| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            json!({
                "nets": nets,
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
                    "net {net} is open: {} {verb} none of its pads (an untied pour)",
                    refs.join(", ")
                ),
                json!({
                    "net": net,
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
                    "{} of net {net} {verb} none of its pads: route it to the net or delete it",
                    refs.join(", ")
                ),
                json!({"net": net, "at": at, "layers": layers, "connections": next}),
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

struct IslandNets<'a> {
    c: &'a Connectivity,
    memo: std::cell::RefCell<IslandMemo>,
}

impl<'a> IslandNets<'a> {
    fn new(c: &'a Connectivity) -> IslandNets<'a> {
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
}

/// The closest gap between two items on a layer, and their references.
type Closest = (
    ryu_copper::connect::Gap<Key>,
    String,
    String,
    super::rules::Resolved,
    Verdict,
);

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
    for layer in 0..c.built.layout.layers.len() {
        let gaps = match (pours, scope) {
            (Some(p), _) => p.clear(c, layer, widest, scope),
            (None, Scope::All) => c.copper.clearance(layer, widest),
            (None, Scope::Dirty(d)) => c.copper.clearance_of(layer, widest, &d.keys),
        };
        for g in gaps {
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
            // The pair's own clearance: the engine was asked the widest.
            let (na, nb) = (
                nets.get(&g.islands.0).unwrap_or_default(),
                nets.get(&g.islands.1).unwrap_or_default(),
            );
            let need = rules.pair_clearance(
                &na.iter().map(String::as_str).collect::<Vec<_>>(),
                &nb.iter().map(String::as_str).collect::<Vec<_>>(),
            );
            let verdict = if need.value == widest {
                g.verdict
            } else {
                under(&g.distance, need.value)
            };
            if verdict == Verdict::No {
                continue;
            }
            let (ra, rb) = (c.built.reference(&g.a.0), c.built.reference(&g.b.0));
            let (ra, rb) = if ra <= rb { (ra, rb) } else { (rb, ra) };
            let key = (ra.clone(), rb.clone());
            layers.entry(key.clone()).or_default().insert(layer);
            if best
                .get(&key)
                .is_none_or(|(x, ..)| g.distance.nm < x.distance.nm)
            {
                best.insert(key, (g, ra, rb, need, verdict));
            }
        }
    }
    best.into_iter()
        .map(|(key, (g, ra, rb, need, verdict))| {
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
            if rules.has_clearance_rules() {
                details["rule"] = json!(need.source);
            }
            finding(
                Code::DrcClearance,
                Severity::Error,
                board,
                vec![ra.clone(), rb.clone()],
                format!(
                    "{ra} and {rb} are {} nm apart on {}, under the {} nm clearance",
                    g.distance.nm,
                    c.built.layer_name(g.layer),
                    need.value
                ),
                details,
            )
        })
        .collect()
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

/// Whether a track's copper and a pad's copper share an island.
fn same_island(c: &Connectivity, a: &Key, b: &Key) -> bool {
    !islands_of(c, a).is_disjoint(&islands_of(c, b))
}

/// Whether an item's copper lies wholly inside other items' (#1475: a
/// stub from a via to its pad's centre, inside both): the copper boolean
/// leaves it no piece of its own, so it has no island and adds no copper
/// to judge; what covers it is judged.
fn covered(c: &Connectivity, k: &Key) -> bool {
    c.copper.is_resolved(k) && c.copper.pieces(k) == 0
}

/// Tracks and vias closer than the preset's mask rule to a mask opening
/// on their side whose pad is on another island.
pub fn mask_clearance(
    c: &Connectivity,
    s: &BoardShapes,
    preset: &Preset,
    scope: Scope,
) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let rule = preset.mask_trace_clearance_nm;
    let opts = BodyOptions::default();
    let n = s.n();
    let find = Find::new(&c.built, s, scope);
    let mut out = Vec::new();
    // The mask's two sides over the outer copper layers.
    for (side, layer) in [(0usize, 0usize), (1, n - 1)] {
        let index = &c.pads.masks[side];
        if index.is_empty() {
            continue;
        }
        // The tracks and vias judged, by key: every one on the layer, or
        // in a dirty scope the dirty ones and those near a dirty pad's
        // opening (ryueda 21.C), found by the copper's own bodies.
        let things = copper_by(c, &find, n, layer, scope, |near| {
            let mut ks = Vec::new();
            for p in find
                .pads()
                .into_iter()
                .filter(|p| p.mask[side].is_some() && scope.reference(&p.reference))
            {
                if let Some(m) = index.body(&(p.occurrence.clone(), p.pad.clone())) {
                    ks.extend(near(m, rule));
                }
            }
            ks
        });
        let found: Vec<Finding> = things
            .par_iter()
            .flat_map_iter(|(k, (what, id, me, shape))| {
                let mut f = Vec::new();
                if covered(c, k) {
                    return f;
                }
                let body = Body::of_shape(shape, &opts);
                for hit in index.near_body(0, &body, rule) {
                    let Some(pd) = find.pad(&hit.key.0, &hit.key.1) else {
                        continue;
                    };
                    if !scope.reference(me) && !scope.reference(&pd.reference) {
                        continue;
                    }
                    scope.judging();
                    let pk = Key::Pad {
                        occ: pd.occurrence.clone(),
                        pad: pd.pad.clone(),
                        layer: layer as u8,
                    };
                    if same_island(c, k, &pk) {
                        continue;
                    }
                    let Some(mbody) = index.body(&hit.key) else {
                        continue;
                    };
                    let v = measure::closer(&body, mbody, rule);
                    if v == Verdict::No {
                        continue;
                    }
                    let d = measure::distance(&body, mbody);
                    f.push(finding(
                        Code::DrcMaskClearance,
                        Severity::Error,
                        board,
                        vec![me.clone(), pd.reference.clone()],
                        format!(
                            "{what} {id} is under {rule} nm from {}'s mask opening",
                            pd.reference
                        ),
                        json!({
                            "layer": c.built.layer_name(layer),
                            "distance_nm": d.map(|d| d.nm),
                            "uncertain": v == Verdict::Uncertain,
                            "rule_nm": rule,
                        }),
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
            let near = |b: &Body, r: Nm| -> Vec<Key> {
                c.copper
                    .bodies()
                    .near_body(layer, b, r)
                    .into_iter()
                    .map(|x| x.key)
                    .collect()
            };
            let mut ks: BTreeSet<Key> = d
                .keys
                .iter()
                .filter(|k| matches!(k, Key::Track(_) | Key::Via(..)))
                .cloned()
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

/// Vias in a surface pad of their own net, on a preset that doesn't fill
/// and cap them (#1475): solder wicks down an open via at reflow, and a
/// fabricator charges for filling. Another net's pad is `clearance`'s.
pub fn via_in_pad(
    c: &Connectivity,
    s: &BoardShapes,
    preset: &Preset,
    scope: Scope,
) -> Vec<Finding> {
    if preset.via_in_pad {
        return Vec::new();
    }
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
                out.push(finding(
                    Code::DrcViaInPad,
                    Severity::Error,
                    board,
                    vec![vref.clone(), pd.reference.clone()],
                    format!(
                        "via {} lies in {}, a surface pad of its net; preset {} doesn't fill vias in pads",
                        v.id, pd.reference, preset.name
                    ),
                    json!({
                        "layer": c.built.layer_name(layer),
                        "uncertain": verdict == Verdict::Uncertain,
                    }),
                ));
            }
        }
    }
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
    find.tracks()
        .into_iter()
        .filter(|t| scope.reference(&format!("{board}:track/{}", t.id)))
        .filter_map(|t| {
            scope.judging();
            let rule = rules.track_width_min(Some(&t.net));
            if t.width_nm >= rule.value {
                return None;
            }
            let mut details = json!({"width_nm": t.width_nm, "rule_nm": rule.value});
            if rules.has_width_rules() {
                details["rule"] = json!(rule.source);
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
/// through pads' from the hole to the pad's outline, against the PTH rule.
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
            let super::shapes::HoleOf::Pad { occ, pad } = &h.of else {
                return None;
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

/// Two holes' walls closer than the rule: the via rule when both are
/// vias', the general one otherwise.
pub fn hole_spacing(
    c: &Connectivity,
    s: &BoardShapes,
    board: &str,
    preset: &Preset,
    scope: Scope,
) -> Vec<Finding> {
    let wide = preset.hole_spacing_nm.max(preset.via_hole_spacing_nm);
    let is_via = |h: &super::shapes::HoleInfo| matches!(h.of, super::shapes::HoleOf::Via(_));
    let opts = BodyOptions::default();
    // The pairs judged, each lesser index first: every pair near enough,
    // or in a dirty scope each dirty hole's, found by the copper's drills
    // (ryueda 21.C), which are these holes' bodies by layout key.
    let pairs: Vec<(usize, usize)> = match scope {
        Scope::All => ryu_copper::index::Index::from_bodies(
            1,
            s.holes
                .iter()
                .enumerate()
                .map(|(i, h)| (i, 0, h.shape.body()))
                .collect(),
            opts,
        )
        .pairs(0, wide)
        .into_iter()
        .map(|p| (p.a, p.b))
        .collect(),
        Scope::Dirty(_) => {
            let at: HashMap<Key, usize> = s
                .holes
                .iter()
                .enumerate()
                .map(|(i, h)| (super::layout::hole_key(h), i))
                .collect();
            let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
            for (i, h) in s.holes.iter().enumerate() {
                if !scope.reference(&h.owner) {
                    continue;
                }
                for n in c.copper.drills().near_body(0, &h.shape.body(), wide) {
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
    pairs
        .into_par_iter()
        .filter_map(|(pa, pb)| {
            let (a, b) = (&s.holes[pa], &s.holes[pb]);
            if !scope.reference(&a.owner) && !scope.reference(&b.owner) {
                return None;
            }
            scope.judging();
            let rule = if is_via(a) && is_via(b) {
                preset.via_hole_spacing_nm
            } else {
                preset.hole_spacing_nm
            };
            let (ba, bb) = (a.shape.body(), b.shape.body());
            let v = measure::closer(&ba, &bb, rule);
            if v == Verdict::No {
                return None;
            }
            let d = measure::distance(&ba, &bb).map(|d| d.nm);
            Some(finding(
                Code::DrcHoleSpacing,
                Severity::Error,
                board,
                vec![a.owner.clone(), b.owner.clone()],
                format!(
                    "{} and {}'s holes are under {rule} nm apart",
                    a.owner, b.owner
                ),
                json!({"distance_nm": d, "uncertain": v == Verdict::Uncertain, "rule_nm": rule}),
            ))
        })
        .collect()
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
    // Each thing with its rule: its net's edge clearance (a hole's is the
    // board's).
    // In a dirty scope only the dirty keys, which hold every key of a
    // dirty reference (`live::dirty_of` widens them), so each reference's
    // least key is among them, as in a whole check (ryueda 21.C).
    let keys: Box<dyn Iterator<Item = &Key>> = match scope {
        Scope::All => Box::new(c.copper.items().map(|(k, _)| k)),
        Scope::Dirty(d) => Box::new(d.keys.iter()),
    };
    let mut things: BTreeMap<String, (std::borrow::Cow<Body>, Nm)> = BTreeMap::new();
    for k in keys {
        if let Some(it) = c.copper.item(k)
            && let Some(b) = c.copper.bodies().body(k)
        {
            let rule = rules.edge_clearance(it.net.as_deref()).value;
            things
                .entry(c.built.reference(k))
                .or_insert_with(|| (std::borrow::Cow::Borrowed(b), rule));
        }
    }
    let hole_rule = rules.edge_clearance(None).value;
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
            .or_insert_with(|| (std::borrow::Cow::Owned(h.shape.body()), hole_rule));
    }
    things
        .par_iter()
        .filter(|(r, _)| scope.reference(r))
        .filter_map(|(r, (b, rule))| {
            let b: &Body = b;
            scope.judging();
            let rule = *rule;
            let v = measure::closer(b, &edge, rule);
            let outside = v == Verdict::No
                && !b.solids.first().is_some_and(|x| measure::contains(&inside, x.probe()).is_yes());
            if v == Verdict::No && !outside {
                return None;
            }
            let reference = r.clone();
            let d = measure::distance(b, &edge).map(|d| d.nm);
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
                json!({"distance_nm": d, "outside": outside, "hole": r.ends_with("#hole"), "uncertain": v == Verdict::Uncertain, "rule_nm": rule}),
            ))
        })
        .collect()
}

/// Courtyards touching, and courtyards judged by their box.
pub fn courtyards(
    c: &Connectivity,
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    scope: Scope,
) -> Vec<Finding> {
    let gap = rules.courtyard_clearance().value;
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
            .pairs(0, gap)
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
                for n in index.near_body(usize::from(x.bottom), b, gap) {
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
            if !scope.reference(&s.courtyards[p.a].owner)
                && !scope.reference(&s.courtyards[p.b].owner)
            {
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
                return None;
            }
            let (a, b) = (&s.courtyards[p.a], &s.courtyards[p.b]);
            Some(finding(
                Code::DrcCourtyardOverlap,
                Severity::Error,
                board,
                vec![a.owner.clone(), b.owner.clone()],
                if gap == 0 {
                    format!("{} and {}'s courtyards touch", a.owner, b.owner)
                } else {
                    format!(
                        "{} and {}'s courtyards are closer than {gap} nm",
                        a.owner, b.owner
                    )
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
            pieces: self.pieces.clone(),
            moved: self.moved.clone(),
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
    pub(crate) fn pad(&self, occ: &str, pad: &str) -> Option<&'a super::shapes::PadInfo> {
        match self.piece(super::shapes::Obj::Placement(occ.to_owned())) {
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

    /// Counts one object or pair judged in a dirty scope.
    pub fn judging(&self) {
        if let Scope::Dirty(d) = self {
            d.judged.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Two parts' designators on one silk layer whose strokes touch (#1095,
/// question 1349): a warning naming both, the second's `--ref-at` its fix.
/// Judged through ryu-copper's bodies as courtyards are, never by boxes.
pub fn designators(s: &BoardShapes, board: &str, scope: Scope) -> Vec<Finding> {
    let opts = BodyOptions::default();
    let bodies: Vec<Body> = s
        .designators
        .iter()
        .map(|d| Body::of_shape(&d.shape, &opts))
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
    index
        .pairs(0, 0)
        .into_par_iter()
        .filter_map(|p| {
            let (a, b) = (&s.designators[p.a], &s.designators[p.b]);
            if a.layer != b.layer || a.owner == b.owner {
                return None;
            }
            if !scope.reference(&a.owner) && !scope.reference(&b.owner) {
                return None;
            }
            scope.judging();
            let v = measure::touches(&bodies[p.a], &bodies[p.b]);
            if v == Verdict::No {
                return None;
            }
            let (a, b) = if a.refdes <= b.refdes { (a, b) } else { (b, a) };
            Some(finding(
                Code::SilkRefOverlap,
                Severity::Warning,
                board,
                vec![a.owner.clone(), b.owner.clone()],
                format!(
                    "{} and {}'s designators overlap on {} of {}; move one with \
                     `ryueda board place {board} {} --ref-at X,Y`",
                    a.refdes, b.refdes, a.layer, s.name, b.refdes
                ),
                json!({"layer": a.layer, "uncertain": v == Verdict::Uncertain}),
            ))
        })
        .collect()
}

/// Board text and drawings, and designators, that cross the outline or
/// lie outside it (#1280, a warning): a fabricator crops them, or refuses
/// the file. A footprint's own silk art is left alone: an edge part's
/// overhangs the edge on purpose.
pub fn silk_edges(s: &BoardShapes, board: &str, scope: Scope) -> Vec<Finding> {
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
    items
        .into_par_iter()
        .filter(|((owner, _), _)| scope.reference(owner))
        .filter_map(|((owner, layer), shapes)| {
            scope.judging();
            let (mut across, mut outside) = (Verdict::No, false);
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
                        }
                    }
                }
            }
            if across == Verdict::No && !outside {
                return None;
            }
            let wholly = across == Verdict::No;
            Some(finding(
                Code::SilkOffBoard,
                Severity::Warning,
                board,
                vec![owner.clone()],
                format!(
                    "{owner}'s silk on {layer} {} the outline of {}",
                    if wholly { "lies outside" } else { "crosses" },
                    s.name
                ),
                json!({"layer": layer, "outside": wholly,
                       "uncertain": across == Verdict::Uncertain}),
            ))
        })
        .collect()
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
    /// `findings` by pointer, in their order: an edit's check gives the
    /// last check's finding back, moved, where it holds the same one
    /// (ryueda 21.C).
    pub(crate) out: Vec<Arc<Finding>>,
}

/// The last check's findings, given up to the next (ryueda 21.C): its
/// `out` and `findings`, which that check moves from where it holds the
/// same finding.
pub(crate) type Given = (Vec<Arc<Finding>>, Vec<Finding>);

/// The codes the scoped rules make (ryueda 7.E): an edit keeps a check's
/// findings of these codes that name nothing dirty, and judges the rest
/// again. Every other code is the whole-board rules', made again whole.
const SCOPED: &[Code] = &[
    Code::DrcTrackWidth,
    Code::DrcDrill,
    Code::DrcViaSpan,
    Code::DrcAnnularRing,
    Code::DrcEdgeClearance,
    Code::DrcClearance,
    Code::DrcMaskClearance,
    Code::DrcViaInPad,
    Code::DrcHoleSpacing,
    Code::DrcHoleClearance,
    Code::DrcCourtyardOpen,
    Code::DrcCourtyardOverlap,
    Code::DrcKeepout,
    Code::SilkRefOverlap,
    Code::SilkOffBoard,
    Code::DrcConnectOffCentre,
];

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
    (SCOPED.contains(&f.code) && !dirty.any(&f.refs) && kept_off_centre(f, dirty))
        || (super::controlled::CODES.contains(&f.code)
            && !dirty.any(&f.refs)
            && impedance.is_some_and(|n| !f.details["net"].as_str().is_some_and(|x| n.contains(x))))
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
                let mut made = self.made.lock().expect("pour gaps");
                made.reused += n;
                made.clear.insert(key, old);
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
    /// gives clearance's.
    fn holes(
        &self,
        c: &Connectivity,
        layer: usize,
        below: Nm,
        scope: Scope,
    ) -> Vec<ryu_copper::connect::HoleGap<Key>> {
        let key = (layer, below);
        match scope {
            Scope::All => {
                let g = c.copper.hole_clearance(layer, below);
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
                    return c.copper.hole_clearance_of(layer, below, &d.keys);
                };
                let fresh = c.copper.hole_clearance_of(layer, below, m);
                let (gaps, n) = PourCache::edit(d, m, fresh, &mut old);
                let mut made = self.made.lock().expect("pour gaps");
                made.reused += n;
                made.holes.insert(key, old);
                // The lib's tests hold every edit to the copper's own
                // answer for the scope.
                #[cfg(test)]
                assert_eq!(
                    gaps,
                    c.copper.hole_clearance_of(layer, below, &d.keys),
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
    scoped: bool,
    /// How many of `h` hold; [`Kept::OVER`] when the finding has more.
    n: u8,
    h: [u64; 3],
}

impl Kept {
    const OVER: u8 = u8::MAX;

    fn of(f: &Finding) -> Kept {
        let mut k = Kept {
            scoped: SCOPED.contains(&f.code),
            n: 0,
            h: [0; 3],
        };
        if !k.scoped {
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
    fn keeps(&self, f: &Finding, dirty: &DirtyRefs, impedance: Option<&BTreeSet<String>>) -> bool {
        if self.scoped
            && self.n != Kept::OVER
            && self.h[..self.n as usize].iter().all(|h| !dirty.hashed(*h))
        {
            return true;
        }
        (self.scoped || super::controlled::CODES.contains(&f.code))
            && kept_exact(f, dirty, impedance)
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
    pub fn errors(&self) -> usize {
        self.findings.iter().filter(|f| f.is_error()).count()
    }

    pub fn warnings(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Warning)
            .count()
    }

    /// Errors a waiver holds.
    pub fn waived(&self) -> usize {
        self.findings.iter().filter(|f| f.waived.is_some()).count()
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
fn hole_clearance_by(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &Rules,
    scope: Scope,
    pours: Option<&PourCache>,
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
    let rule_of = |k: &Key, layer: usize| {
        let inner = layer != 0 && layer + 1 != n;
        let kind = match k {
            Key::ViaDrill(_) => HoleKind::Via,
            Key::PadDrill { occ, pad } if plated_pad(occ, pad) => HoleKind::Pth,
            _ => HoleKind::Npth,
        };
        preset.hole_clearance(kind, inner)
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
        // its own distance, as 7.A.
        let ruled = rules.has_hole_rules();
        let widest = if ruled {
            let board_max = std::iter::once(&rules.file.defaults)
                .chain(rules.file.classes.values())
                .filter_map(|x| x.hole_clearance_nm)
                .max()
                .unwrap_or(0);
            vec![floors.iter().copied().max().unwrap_or(0).max(board_max)]
        } else {
            floors.clone()
        };
        let net_rule = |id: &IslandId<Key>| -> Option<super::rules::Resolved> {
            nets.get(id)?
                .iter()
                .filter_map(|n| rules.hole_clearance(Some(n)))
                .max_by_key(|r| r.value)
        };
        for &r in &widest {
            let gaps = match (pours, scope) {
                (Some(p), _) => p.holes(c, layer, r, scope),
                (None, Scope::All) => c.copper.hole_clearance(layer, r),
                (None, Scope::Dirty(d)) => c.copper.hole_clearance_of(layer, r, &d.keys),
            };
            for g in gaps {
                scope.judging();
                if own(&g.hole, &g.piece.0) {
                    continue;
                }
                let floor = rule_of(&g.hole, layer);
                if !ruled && floor != r {
                    continue;
                }
                let mut need = super::rules::Resolved {
                    value: floor,
                    source: format!("preset:{}", preset.name),
                };
                if ruled {
                    for x in [Some(&g.island), g.joined.as_ref()].into_iter().flatten() {
                        if let Some(n) = net_rule(x)
                            && n.value > need.value
                        {
                            need = n;
                        }
                    }
                }
                let verdict = if need.value == r {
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
                    g.distance.nm,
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
    // and those touching a dirty via or pad, each pair judged when the
    // track or the via or pad is dirty. The merge keeps a finding only
    // when neither is (`kept_off_centre`), so each pair is judged once.
    let judged: Vec<&super::shapes::TrackInfo> = match scope {
        Scope::All => find.tracks(),
        Scope::Dirty(d) => {
            let mut ids: BTreeSet<&str> = BTreeSet::new();
            for k in &d.keys {
                match k {
                    Key::Track(id) => {
                        ids.insert(id.as_str());
                    }
                    Key::Via(..) | Key::Pad { .. } => {
                        for i in 0..c.copper.pieces(k) {
                            for node in c.copper.contacts(&Node::Piece(k.clone(), i)) {
                                if let Node::Piece(Key::Track(id), _) = node
                                    && let Some(t) = find.track(&id)
                                {
                                    ids.insert(t.id.as_str());
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            ids.into_iter().filter_map(|id| find.track(id)).collect()
        }
    };
    let mut out = Vec::new();
    for t in judged {
        let track = format!("{board}:track/{}", t.id);
        let whole = scope.reference(&track);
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
                if whole || scope.reference(&to) {
                    met.insert((to, layer, (at.x, at.y)));
                }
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
                    "track {} touches {to} on {name} {} µm from its centre: connected here and in Altium and KiCad; only a board handed to Allegro needs it at the centre",
                    t.id,
                    off_nm / 1_000
                ),
                json!({"to": to, "layer": name, "at": [x, y], "off_nm": off_nm}),
            ));
        }
    }
    out
}

/// Blind and buried vias where the preset makes only through vias.
pub fn via_spans(s: &BoardShapes, board: &str, preset: &Preset, scope: Scope) -> Vec<Finding> {
    via_spans_in(&Find::whole(s), s.n(), board, preset, scope)
}

/// [`via_spans`] of the vias `find` gives (ryueda 21.C).
fn via_spans_in(find: &Find, n: usize, board: &str, preset: &Preset, scope: Scope) -> Vec<Finding> {
    if preset.blind_vias {
        return Vec::new();
    }
    let name = |l: usize| super::file::CopperLayer::at(l, n).short();
    find.vias()
        .into_iter()
        .filter(|v| scope.reference(&format!("{board}:via/{}", v.id)))
        .filter(|v| {
            scope.judging();
            (v.from, v.to) != (0, n - 1)
        })
        .map(|v| {
            finding(
                Code::DrcViaSpan,
                Severity::Error,
                board,
                vec![format!("{board}:via/{}", v.id)],
                format!(
                    "via {} runs from {} to {}; preset {} makes only through vias",
                    v.id,
                    name(v.from),
                    name(v.to),
                    preset.name
                ),
                json!({"from": name(v.from), "to": name(v.to)}),
            )
        })
        .collect()
}

/// What every rule reads.
struct Ctx<'a> {
    board: &'a str,
    files: &'a BoardFiles,
    occs: &'a [Occ<'a>],
    shapes: &'a BoardShapes,
    conn: &'a Connectivity,
    preset: &'a Preset,
    rules: &'a Rules,
    incomplete: bool,
    /// Which objects the scoped rules judge (ryueda 7.E).
    scope: Scope<'a>,
    /// The board's stackup (ryueda 8.C's lengths read its barrels).
    stackup: super::stackup::Stackup,
    /// In a dirty scope, the controlled nets judged again (ryueda 21.C).
    impedance: Option<BTreeSet<String>>,
    /// The pour gaps clearance and hole clearance read and make (plan
    /// 1478 addendum 7).
    pours: PourCache,
}

type Rule = fn(&Ctx) -> Vec<Finding>;

const RULES: [Rule; 24] = [
    |c| placements(c.board, c.files, c.occs, c.shapes),
    |c| copper(c.conn, c.incomplete),
    |c| clearance_by(c.conn, c.rules, c.scope, Some(&c.pours)),
    |c| mask_clearance(c.conn, c.shapes, c.preset, c.scope),
    |c| via_in_pad(c.conn, c.shapes, c.preset, c.scope),
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        widths_in(&f, c.board, c.rules, c.scope)
    },
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        drills_in(&f, c.board, c.preset, c.scope)
    },
    |c| {
        let f = Find::new(&c.conn.built, c.shapes, c.scope);
        via_spans_in(&f, c.shapes.n(), c.board, c.preset, c.scope)
    },
    |c| rings(c.conn, c.shapes, c.preset, c.scope),
    |c| hole_spacing(c.conn, c.shapes, c.board, c.preset, c.scope),
    |c| hole_clearance_by(c.conn, c.shapes, c.rules, c.scope, Some(&c.pours)),
    |c| edges(c.conn, c.shapes, c.rules, c.scope),
    |c| courtyards(c.conn, c.shapes, c.board, c.rules, c.scope),
    |c| designators(c.shapes, c.board, c.scope),
    |c| silk_edges(c.shapes, c.board, c.scope),
    |c| super::place::constraints(c.board, c.files, c.occs, c.shapes),
    |c| super::keepout::check(c.shapes, c.board, c.scope),
    |c| super::keepout::check_heights(c.shapes, c.occs, c.board),
    |c| super::pour::findings(c.shapes, c.board),
    |c| empty_layers(c.conn, c.board, c.incomplete),
    |c| super::pairs::judge(c.shapes, c.board, c.rules),
    |c| match &c.impedance {
        None => super::controlled::judge(c.shapes, &c.conn.built.layout, c.board, c.rules),
        Some(only) => super::controlled::judge_nets(
            c.shapes,
            &c.conn.built.layout,
            &c.conn.copper,
            c.board,
            c.rules,
            only,
        ),
    },
    |c| super::length::judge(c.shapes, &c.stackup, c.board, c.rules),
    |c| connect_off_centre(c.conn, c.shapes, c.board, c.scope),
];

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
    let board = b.id.to_string();
    let conn = Arc::new(connect::connect(&board, &shapes));
    check_with(p, b, shapes, conn, None, None, None)
}

/// A board checked from its shapes and its connectivity, both built
/// already (ryueda 7.E: [`super::live::Live`] edits the connectivity in
/// place).
pub fn check_with(
    p: &Project,
    b: &BoardFiles,
    shapes: Arc<BoardShapes>,
    conn: Arc<Connectivity>,
    prev: Option<(&[Arc<Finding>], &Dirty)>,
    held: Option<(Arc<Preset>, Rules)>,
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
    prev: Option<(Raw, &Dirty)>,
    held: Option<(Arc<Preset>, Rules)>,
    given: Option<Given>,
) -> Result<BoardCheck> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let (prev, last_gaps, dirty_set) = match prev {
        Some(((r, i, g), d)) => (Some((r, i)), Some(g), Some(d)),
        None => (None, None, None),
    };
    let ctxs = crate::profile::stage("check.ctx");
    let (netlist, occs) = occ::occurrences(p, &file.design)?;
    let stackup = super::stackup::of(file);
    // The preset and rules of the last check while `live::rules_key`
    // held, which hashes all they are made of (ryueda 21.C).
    let (preset, rules) = match held {
        Some(h) => h,
        None => {
            let preset = preset::resolve(p, &file.preset)
                .unwrap_or_else(|| Arc::new(preset::DEFAULT.clone()));
            let rules = Rules::new(
                preset.clone(),
                b.rules.as_ref().and_then(|l| l.item.as_ref().ok()),
                &netlist,
            )
            .with_stackup(&stackup);
            (preset, rules)
        }
    };
    let board = b.id.to_string();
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
        pours: PourCache {
            last: std::sync::Mutex::new(last_gaps.unwrap_or_default()),
            measured: dirty_set.and_then(PourCache::measured),
            made: Default::default(),
        },
    };
    drop(ctxs);
    // Each rule's profile stage, in `RULES`' order.
    const NAMES: [&str; 24] = [
        "rule.placements",
        "rule.copper",
        "rule.clearance",
        "rule.mask_clearance",
        "rule.via_in_pad",
        "rule.widths",
        "rule.drills",
        "rule.via_spans",
        "rule.rings",
        "rule.hole_spacing",
        "rule.hole_clearance",
        "rule.edges",
        "rule.courtyards",
        "rule.designators",
        "rule.silk_edges",
        "rule.constraints",
        "rule.keepouts",
        "rule.heights",
        "rule.pours",
        "rule.empty_layers",
        "rule.pairs",
        "rule.controlled",
        "rule.length",
        "rule.off_centre",
    ];
    let mut raw: Vec<Finding> = RULES
        .par_iter()
        .zip(NAMES.par_iter())
        .flat_map_iter(|(r, n)| {
            let _s = crate::profile::stage(n);
            r(&ctx)
        })
        .collect();
    let merge = crate::profile::stage("check.merge");
    sort(&mut raw);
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
            let kept: Vec<RawOne> = old
                .into_iter()
                .zip(old_index)
                .filter(|(f, k)| k.keeps(f, &dirty, impedance))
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
    let mut out = unique_arcs(&raw);
    // Waivers judge only the findings they name: those are made again,
    // every other one stays the same finding.
    let named: Vec<usize> = (0..out.len())
        .filter(|&i| rules.file.waivers.contains_key(&out[i].id))
        .collect();
    let mut waived: Vec<Finding> = named.iter().map(|&i| (*out[i]).clone()).collect();
    let mut unused = super::rules::apply_waivers(&mut waived, &rules.file.waivers, &board);
    for (i, f) in named.into_iter().zip(waived) {
        out[i] = Arc::new(f);
    }
    sort(&mut unused);
    let out = merge_sorted(out, unused.into_iter().map(Arc::new).collect());
    let findings = public(&out, given);
    drop(merge);
    let gaps = ctx.pours.made.into_inner().expect("pour gaps");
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
        out,
    })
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

/// A board checked from its files.
pub fn check(p: &Project, b: &BoardFiles) -> Result<BoardCheck> {
    check_shapes(p, b, Arc::new(super::shapes::build(p, b)?))
}

/// The board's findings now, if it checks (its design flattens).
pub fn now(session: &mut crate::session::Session, id: &crate::id::Id) -> Option<Vec<Finding>> {
    session.board_check(id).ok().map(|c| c.findings.clone())
}

/// What a write did to the board's findings: those it added, the IDs it
/// removed, and the counts left; `{error}` when the board doesn't check.
pub fn delta(
    session: &mut crate::session::Session,
    id: &crate::id::Id,
    before: Option<Vec<Finding>>,
) -> Value {
    let after = match session.board_check(id) {
        Ok(c) => c,
        Err(e) => return json!({"error": e}),
    };
    let was: BTreeSet<String> = before.iter().flatten().map(|f| f.id.clone()).collect();
    let is: BTreeSet<&str> = after.findings.iter().map(|f| f.id.as_str()).collect();
    let added: Vec<&Finding> = after
        .findings
        .iter()
        .filter(|f| !was.contains(&f.id))
        .collect();
    let removed: Vec<&String> = was.iter().filter(|i| !is.contains(i.as_str())).collect();
    let v = json!({
        "added": added,
        "removed": removed,
        "errors": after.errors(),
        "warnings": after.warnings(),
    });
    // ryueda 8.A (#1170): counts and the first five, when asked. By code,
    // every finding the totals count, not only those this write added: a
    // part still unplaced is an error the write didn't add (#1363).
    if session.brief {
        let mut b = brief(&v);
        b["by_code"] = super::cmd::counts(&after.findings);
        b
    } else {
        v
    }
}

/// A delta or report cut to counts by code and its first five findings
/// added and removed (ryueda 8.A, #1170); `delta` replaces a delta's
/// `by_code` with the board's counts after the write (#1363). A delta's
/// `error` passes as it is.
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
    if let Some(w) = full.get("waived") {
        out["waived"] = w.clone();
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
    } else {
        out["findings"] = pick(&full["findings"]);
        out["findings_count"] = count("findings");
        for k in ["board", "revision", "rules", "board_rules", "layer_rules"] {
            if let Some(x) = full.get(k) {
                out[k] = x.clone();
            }
        }
    }
    out
}

/// `check`'s `boards` section: each board's findings and counts, or why
/// it doesn't check (its design's faults are counted where they are).
pub fn section(p: &Project) -> Vec<Value> {
    p.boards
        .iter()
        .map(|(id, b)| match check(p, b) {
            Ok(c) => {
                // ryueda 22.C: what each import's source carried, marked.
                let mut findings = c.findings.clone();
                crate::import::carried::mark(p, id, &mut findings);
                let mut v = json!({
                    "board": format!("board/{id}"),
                    "revision": b.revision,
                    "findings": findings,
                    "errors": c.errors(),
                    "warnings": c.warnings(),
                });
                if c.waived() > 0 {
                    v["waived"] = json!(c.waived());
                }
                v
            }
            Err(e) => json!({"board": format!("board/{id}"), "error": e}),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let f = via_in_pad(&c, &s, &preset::JLC_2L, Scope::All);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcViaInPad);
        assert_eq!(
            f[0].refs,
            vec!["b:r1/1".to_string(), "b:via/v1".to_string()]
        );
        assert!(matches!(f[0].severity, Severity::Error));
        let mut fills = preset::JLC_2L.clone();
        fills.via_in_pad = true;
        assert!(via_in_pad(&c, &s, &fills, Scope::All).is_empty());
        // Judged from the kept pad bodies in a dirty scope (ryueda 21.C):
        // found when the pad or the via is dirty, never otherwise.
        for dirty in [&["b:r1/1"][..], &["b:via/v1"]] {
            let d = dirty_named(&c, dirty);
            let g = via_in_pad(&c, &s, &preset::JLC_2L, Scope::Dirty(&d));
            assert_eq!(g, f, "{dirty:?}");
        }
        for dirty in [&[][..], &["b:via/v2"]] {
            let d = dirty_named(&c, dirty);
            let g = via_in_pad(&c, &s, &preset::JLC_2L, Scope::Dirty(&d));
            assert!(g.is_empty(), "{dirty:?}: {g:?}");
        }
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
                Box::new(|sc| hole_spacing(&c, &s, "b", &preset::JLC_2L, sc)),
            ),
            (
                "hole_clearance",
                Box::new(|sc| hole_clearance(&c, &s, &rules, sc)),
            ),
            (
                "courtyards",
                Box::new(|sc| courtyards(&c, &s, "b", &rules, sc)),
            ),
            ("designators", Box::new(|sc| designators(&s, "b", sc))),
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
        let f = via_spans(&s, "b", &preset::JLC_2L, super::Scope::All);
        let refs: Vec<&str> = f.iter().map(|x| x.refs[0].as_str()).collect();
        assert_eq!(refs, ["b:via/v1", "b:via/v2"]);
        assert!(f.iter().all(|x| x.code == Code::DrcViaSpan && x.is_error()));
        assert_eq!(f[0].details["from"], "top");
        assert_eq!(f[0].details["to"], "in1");
        let open = Preset {
            blind_vias: true,
            ..preset::JLC_2L
        };
        assert!(via_spans(&s, "b", &open, super::Scope::All).is_empty());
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
    fn designators_overlapping_on_one_layer_are_one_warning() {
        let mut s = board(20 * MM, 10 * MM);
        s.designator("R2", (5 * MM, 5 * MM), "silk.top").designator(
            "R1",
            (5 * MM + 300 * UM, 5 * MM),
            "silk.top",
        );
        let f = designators(&s, "b", crate::board::drc::Scope::All);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::SilkRefOverlap);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].refs, ["b:R1", "b:R2"]);
        assert!(f[0].message.contains("board place b R2 --ref-at"), "{f:?}");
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
        assert!(designators(&s, "b", crate::board::drc::Scope::All).is_empty());
    }

    #[test]
    fn silk_across_or_past_the_outline_is_a_warning() {
        // #1280: a 20 by 10 mm board; R1 inside, R2 across the right edge,
        // R3 wholly outside it.
        let mut s = board(20 * MM, 10 * MM);
        s.designator("R1", (5 * MM, 5 * MM), "silk.top")
            .designator("R2", (19 * MM + 500 * UM, 5 * MM), "silk.top")
            .designator("R3", (25 * MM, 5 * MM), "silk.bottom");
        let f = silk_edges(&s, "b", crate::board::drc::Scope::All);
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
            crate::board::text::centred("EDGE", [19 * MM, 9 * MM], 0, [MM, MM], 150 * UM).unwrap();
        let silk = s.layers.entry("silk.top".into()).or_default();
        silk.push(("b:drawing/t1".into(), std::sync::Arc::new(text.clone())));
        // A part's own art across the edge: an edge connector's, on purpose.
        silk.push(("b:J1".into(), std::sync::Arc::new(text)));
        let f = silk_edges(&s, "b", crate::board::drc::Scope::All);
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
        assert!(designators(&s, "b", crate::board::drc::Scope::All).is_empty());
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
            id: crate::id::Id::parse("p1", "pour").unwrap(),
            net: "gnd".into(),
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

    /// Net ties aren't modelled (#1381): copper joining two nets' pads is
    /// a short, a graphic's as any other's.
    #[test]
    fn a_copper_graphic_between_two_nets_pads_is_a_short() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd("r2", "1", (4 * MM, 5 * MM), (600 * UM, 600 * UM), Some("b"))
            .copper_graphic("u1", "g1", 0, (3 * MM, 5 * MM), (1600 * UM, 200 * UM));
        let f = copper(&connect::connect("b", &s), false);
        assert_eq!(codes(&f), [Code::NetShort], "{f:?}");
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
            hole_spacing(
                &connect::connect("b", &s),
                &s,
                "b",
                P,
                crate::board::drc::Scope::All,
            )
        };
        assert!(holes(1000 * UM + P.hole_spacing_nm).is_empty());
        let f = holes(1000 * UM + P.hole_spacing_nm - 1);
        assert_eq!(codes(&f), [Code::DrcHoleSpacing]);
        assert_eq!(f[0].details["distance_nm"], json!(P.hole_spacing_nm - 1));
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
            hole_spacing(
                &connect::connect("b", &s),
                &s,
                "b",
                P,
                crate::board::drc::Scope::All,
            )
        };
        assert!(vias(300 * UM + P.via_hole_spacing_nm).is_empty());
        let f = vias(300 * UM + P.via_hole_spacing_nm - 1);
        assert_eq!(codes(&f), [Code::DrcHoleSpacing]);
        assert_eq!(f[0].details["rule_nm"], json!(P.via_hole_spacing_nm));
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
                    k.keeps(&f, &dirty, impedance),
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
}
