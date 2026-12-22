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
use std::collections::{BTreeMap, BTreeSet};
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
    f.sort_by(|a, b| {
        (json!(a.code).as_str().unwrap_or_default(), &a.refs)
            .cmp(&(json!(b.code).as_str().unwrap_or_default(), &b.refs))
    });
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
    copper_in(c, incomplete, &connect::Measured::default())
}

/// [`copper`], its opens' trees and padless copper's sharing `measured`
/// (#1451): padless copper's trees span its net's pad islands again.
fn copper_in(c: &Connectivity, incomplete: bool, measured: &connect::Measured) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let mut out = Vec::new();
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
    out.extend(netless(c, incomplete));
    out.extend(pad_free_shorts(c, incomplete));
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
fn pointed(c: &Connectivity) -> BTreeSet<IslandId<Key>> {
    c.placed
        .iter()
        .filter_map(|p| match p {
            Placement::On(id) => Some(id.clone()),
            _ => None,
        })
        .collect()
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
    let nets = island_nets(c);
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
            let on: Vec<&String> = nets[&id].iter().collect();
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
fn pad_free_shorts(c: &Connectivity, incomplete: bool) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let pointed = pointed(c);
    let net_of = |k: &Key| c.copper.item(k).and_then(|it| it.net.clone());
    let mut out = Vec::new();
    for island in c.copper.islands() {
        let claims: BTreeSet<&String> = island.claims.iter().collect();
        if pointed.contains(&island.id) || claims.len() < 2 {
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
    let pointed = pointed(c);
    // Each net's islands its points landed on, with those points.
    let mut homes: BTreeMap<&str, BTreeMap<IslandId<Key>, Vec<Key>>> = BTreeMap::new();
    for (p, at) in c.built.layout.points.iter().zip(&c.placed) {
        if let Placement::On(id) = at {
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
    let islands = c.copper.islands();
    // Pours with a piece on copper a point landed on: tied. Another piece
    // of such a pour holding nothing else is an island its fill kept
    // (`islands: keep`), isolated copper as KiCad calls it, not an open.
    let tied: BTreeSet<&str> = islands
        .iter()
        .filter(|i| pointed.contains(&i.id))
        .flat_map(|i| &i.items)
        .filter_map(|k| match k {
            Key::Pour { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for island in &islands {
        let [net] = island.claims.as_slice() else {
            continue;
        };
        let Some(home) = homes.get(net.as_str()) else {
            continue;
        };
        if pointed.contains(&island.id)
            || doubtful.contains(&island.id)
            || island.items.iter().any(|k| matches!(k, Key::Pad { .. }))
        {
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

/// Each island's nets: its pads' and what its items claim.
fn island_nets(c: &Connectivity) -> BTreeMap<IslandId<Key>, BTreeSet<String>> {
    let mut out: BTreeMap<IslandId<Key>, BTreeSet<String>> = BTreeMap::new();
    for (p, at) in c.built.layout.points.iter().zip(&c.placed) {
        if let Placement::On(id) = at {
            out.entry(id.clone()).or_default().insert(p.net.clone());
        }
    }
    for i in c.copper.islands() {
        out.entry(i.id.clone())
            .or_default()
            .extend(i.claims.iter().cloned());
    }
    out
}

/// The closest gap between two items on a layer, and their references.
type Closest = (
    ryu_copper::connect::Gap<Key>,
    String,
    String,
    super::rules::Resolved,
    Verdict,
);

/// What a rule's query knows of a layout item on layer `l` (ryueda 16.A).
pub(crate) fn subject_of<'a>(
    c: &'a Connectivity,
    rules: &'a Rules,
    k: &'a Key,
    l: usize,
) -> crate::query::Subject<'a> {
    use crate::query::Kind;
    let net = c.copper.item(k).and_then(|it| it.net.as_deref());
    let mut s = rules.subject_net(net);
    s.layer = c.built.layer_name(l).strip_prefix("copper.");
    s.kind = Some(match k {
        Key::Track(_) => Kind::Track,
        Key::Via(..) => Kind::Via,
        Key::Pad { occ, pad, .. } => {
            let drill = Key::PadDrill {
                occ: occ.clone(),
                pad: pad.clone(),
            };
            if c.copper.hole(&drill).is_some() {
                Kind::ThPad
            } else {
                Kind::SmdPad
            }
        }
        Key::Pour { .. } => Kind::Pour,
        Key::Graphic { .. } => Kind::Graphic,
        Key::PadDrill { .. } | Key::ViaDrill(_) | Key::Hole(_) => Kind::Hole,
    });
    if let Key::Pad { occ, .. } | Key::Graphic { occ, .. } = k
        && let Some(p) = rules.parts.get(occ)
    {
        s.part = p.refdes.as_deref();
        s.footprint = p.footprint.as_deref();
    }
    s
}

/// Copper of two islands closer than the rule on a layer, once per pair
/// of items (their closest pieces); not two islands of one net alone.
pub fn clearance(c: &Connectivity, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let board = c.built.board.as_str();
    let nets = island_nets(c);
    let one_net = |a: &IslandId<Key>, b: &IslandId<Key>| match (nets.get(a), nets.get(b)) {
        (Some(x), Some(y)) => x.len() == 1 && x == y,
        _ => false,
    };
    // One finding per pair of references (a pad or via is one reference
    // on both layers): the closest gap, with every layer it is under on.
    let mut best: BTreeMap<(String, String), Closest> = BTreeMap::new();
    let mut layers: BTreeMap<(String, String), BTreeSet<usize>> = BTreeMap::new();
    let widest = rules.widest_clearance();
    let nets_of = |id: &IslandId<Key>| -> Vec<&str> {
        nets.get(id)
            .map(|s| s.iter().map(String::as_str).collect())
            .unwrap_or_default()
    };
    for layer in 0..c.built.layout.layers.len() {
        let gaps = match scope {
            Scope::All => c.copper.clearance(layer, widest),
            Scope::Dirty(d) => c.copper.clearance_of(layer, widest, &d.keys),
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
            // ryueda 16.A: two items of one net each are judged by what
            // they are; islands carrying several nets (a short) as before.
            let (na, nb) = (nets_of(&g.islands.0), nets_of(&g.islands.1));
            let need = if rules.by_subject() && na.len() == 1 && nb.len() == 1 {
                rules.pair_need(
                    &subject_of(c, rules, &g.a.0, layer),
                    &subject_of(c, rules, &g.b.0, layer),
                )
            } else {
                rules.pair_clearance(&na, &nb)
            };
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
            if rules.has_clearance_rules() || rules.by_subject() {
                details["rule"] = json!(need.source);
                details["rule_kind"] = json!("clearance");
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
            let mut v: Vec<(Key, Key)> = c
                .copper
                .items()
                .filter(|(k, it)| {
                    matches!(k, Key::Via(..)) && it.layer == layer && it.net.is_some()
                })
                .flat_map(|(k, _)| {
                    let near = bodies.near(k, reach);
                    let keep = match scope {
                        Scope::All => true,
                        Scope::Dirty(d) => {
                            d.keys.contains(k) || near.iter().any(|n| d.keys.contains(&n.key))
                        }
                    };
                    near.into_iter()
                        .filter(move |_| keep)
                        .map(move |n| (k.clone(), n.key))
                })
                .collect();
            v.sort();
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
                || matches!(a, Key::Pour { .. } | Key::Graphic { .. })
                || matches!(b, Key::Pour { .. } | Key::Graphic { .. })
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
            let f = finding(
                Code::DrcSameNetSpacing,
                Severity::Error,
                board,
                vec![ra.clone(), rb.clone()],
                format!(
                    "{ra} and {rb}, both on {na}, are {} nm apart on {}, under the {} nm {kinds} spacing ({})",
                    d.nm,
                    c.built.layer_name(layer),
                    need.value,
                    need.source
                ),
                json!({
                    "layer": c.built.layer_name(layer),
                    "distance_nm": d.nm,
                    "rule_nm": need.value,
                    "kinds": kinds,
                    "rule": need.source,
                    "rule_kind": "same_net",
                    "uncertain": verdict == Verdict::Uncertain,
                }),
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
                shape: p.mask[side].clone()?,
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
        .map(|(o, sh)| (o.as_str(), sh))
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
    s: &'a BoardShapes,
    o: &'a Opening,
    layer: &'a str,
) -> crate::query::Subject<'a> {
    match o.pad {
        Some(i) => {
            let pd = &s.pads[i];
            let mut x = pad_subject(rules, pd, layer);
            if pd.inner || (pd.top && pd.bottom) {
                x.kind = Some(crate::query::Kind::ThPad);
            }
            x
        }
        None => {
            let mut x = rules.subject_net(o.net.as_deref());
            x.kind = Some(crate::query::Kind::Via);
            x.layer = layer.strip_prefix("copper.");
            x
        }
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
        let copper = ["copper.top", "copper.bottom"][side];
        let mask = ["mask.top", "mask.bottom"][side];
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
                if measure::touches(&bodies[p.a], &bodies[p.b]) != Verdict::No {
                    return None;
                }
                let (x, y) = (
                    rules.mask_sliver_of(&owner_subject(rules, s, a, copper)),
                    rules.mask_sliver_of(&owner_subject(rules, s, b, copper)),
                );
                let need = if y.value > x.value { y } else { x };
                if need.value <= 0 {
                    return None;
                }
                let d = measure::distance(&bodies[p.a], &bodies[p.b])?;
                let v = under(&d, need.value);
                if v == Verdict::No {
                    return None;
                }
                let (a, b) = if a.reference <= b.reference { (a, b) } else { (b, a) };
                Some(finding(
                    Code::DrcMaskSliver,
                    Severity::Error,
                    board,
                    vec![a.reference.clone(), b.reference.clone()],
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
/// more covers a pad's copper on every pad shape.
pub fn pad_openings(s: &BoardShapes, board: &str, scope: Scope) -> Vec<Finding> {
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

/// Copper under the mask closer than the preset's mask rule to an
/// opening on its side (ryueda 16.B, #1567): tracks, tented vias, pours,
/// copper graphics and pads without an opening there, against pads' and
/// untented vias' openings, of either net. An item touching the
/// opening's owner's copper is its own connection and isn't judged.
pub fn mask_clearance(
    c: &Connectivity,
    s: &BoardShapes,
    preset: &Preset,
    scope: Scope,
) -> Vec<Finding> {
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
            .filter(|(k, it)| {
                it.layer == layer
                    && !opened.contains(k)
                    && matches!(
                        k,
                        Key::Track(_)
                            | Key::Via(..)
                            | Key::Pour { .. }
                            | Key::Graphic { .. }
                            | Key::Pad { .. }
                    )
            })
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
                    // A pour keeps the clearance from other nets' copper: an
                    // opening that grows less than the clearance less the rule
                    // can't come within it.
                    if matches!(k, Key::Pour { .. })
                        && o.net.as_ref() != net.as_ref()
                        && o.change_nm + rule <= preset.clearance_nm
                    {
                        continue;
                    }
                    // A pour's tiles are one copper: a tile piece of the
                    // opening's own island is its pour's (its thermal gap is
                    // the pour rules'), not copper beside it.
                    if matches!(k, Key::Pour { .. })
                        && o.net.as_ref() == net.as_ref()
                        && !islands_of(c, k).is_disjoint(&islands_of(c, &o.key))
                    {
                        continue;
                    }
                    // Its own connection: it touches the opening's copper.
                    if bodies
                        .body(&o.key)
                        .is_some_and(|ob| measure::touches(body, ob) != Verdict::No)
                    {
                        continue;
                    }
                    let v = measure::closer(body, &obodies[hit.key], rule);
                    if v == Verdict::No {
                        continue;
                    }
                    let d = measure::distance(body, &obodies[hit.key]);
                    let what = match k {
                        Key::Track(id) => format!("track {id}"),
                        Key::Via(id, _) => format!("via {id}"),
                        _ => kref.clone(),
                    };
                    f.push(finding(
                        Code::DrcMaskClearance,
                        Severity::Error,
                        board,
                        vec![kref.clone(), o.reference.clone()],
                        format!(
                            "{what} is under {rule} nm from {}'s mask opening",
                            o.reference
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
    let mut out = Vec::new();
    for (top, layer) in [(true, 0usize), (false, n - 1)] {
        let pads: Vec<(usize, Body)> = s
            .pads
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.inner && p.top != p.bottom && p.top == top)
            .map(|(i, p)| (i, Body::of_shape(&p.copper, &opts)))
            .collect();
        if pads.is_empty() {
            continue;
        }
        let index = ryu_copper::index::Index::from_bodies(
            1,
            pads.iter().map(|(i, b)| (*i, 0, b.clone())).collect(),
            opts,
        );
        for v in s.vias.iter().filter(|v| (v.from..=v.to).contains(&layer)) {
            let vref = format!("{board}:via/{}", v.id);
            let body = Body::of_shape(&v.shape, &opts);
            for hit in index.near_body(0, &body, 0) {
                let pd = &s.pads[hit.key];
                if pd.net.as_deref() != Some(v.net.as_str()) {
                    continue;
                }
                if !scope.reference(&vref) && !scope.reference(&pd.reference) {
                    continue;
                }
                scope.judging();
                let pb = &pads.iter().find(|(i, _)| *i == hit.key).unwrap().1;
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

/// Whether a via's disc lies wholly in a pad's copper (ryueda 16.A).
fn disc_in_pad(disc: &Shape, pad: &Shape) -> bool {
    let opts = FlattenOptions::new(FLAT);
    let flat = |s: &Shape| poly::merge_layer(&poly::flatten_shape(s, &opts), &[]);
    poly::covers(&flat(pad), &flat(disc)) == Verdict::Yes
}

/// A surface pad as a rule's query sees it, on the copper layer `layer`
/// (`copper.top`, `copper.bottom`).
fn pad_subject<'a>(
    rules: &'a Rules,
    pd: &'a super::shapes::PadInfo,
    layer: &'a str,
) -> crate::query::Subject<'a> {
    let mut s = rules.subject_net(pd.net.as_deref());
    s.kind = Some(crate::query::Kind::SmdPad);
    s.layer = layer.strip_prefix("copper.");
    if let Some(p) = rules.parts.get(&pd.occurrence) {
        s.part = p.refdes.as_deref();
        s.footprint = p.footprint.as_deref();
    }
    s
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
    s.tracks
        .iter()
        .filter(|t| scope.reference(&format!("{board}:track/{}", t.id)))
        .filter_map(|t| {
            scope.judging();
            let n = s.n();
            let lname = t
                .layer
                .index(n)
                .map(|l| super::file::CopperLayer::at(l, n).short());
            let mut sub = rules.subject_net(Some(&t.net));
            sub.kind = Some(crate::query::Kind::Track);
            sub.layer = lname.as_deref();
            let rule = rules.track_width_min_for(&sub);
            if t.width_nm >= rule.value {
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

fn drill_of(h: &HoleShape) -> Nm {
    match *h {
        HoleShape::Round { d, .. } | HoleShape::Slot { d, .. } => d,
    }
}

/// Drills outside the range, and vias under the least diameter.
pub fn drills(s: &BoardShapes, board: &str, preset: &Preset, scope: Scope) -> Vec<Finding> {
    let mut out = Vec::new();
    for h in &s.holes {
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
    for v in s
        .vias
        .iter()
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
    let mut out = Vec::new();
    for v in s
        .vias
        .iter()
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
    let pads: BTreeMap<(&str, &str), &super::shapes::PadInfo> = s
        .pads
        .iter()
        .map(|p| ((p.occurrence.as_str(), p.pad.as_str()), p))
        .collect();
    let found: Vec<Finding> = s
        .holes
        .par_iter()
        .filter(|h| h.plated)
        .filter_map(|h| {
            let super::shapes::HoleOf::Pad { occ, pad } = &h.of else {
                return None;
            };
            let pd = pads.get(&(occ.as_str(), pad.as_str()))?;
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
pub fn hole_spacing(s: &BoardShapes, board: &str, preset: &Preset, scope: Scope) -> Vec<Finding> {
    let wide = preset.hole_spacing_nm.max(preset.via_hole_spacing_nm);
    let is_via = |h: &super::shapes::HoleInfo| matches!(h.of, super::shapes::HoleOf::Via(_));
    let opts = BodyOptions::default();
    let index = ryu_copper::index::Index::from_bodies(
        1,
        s.holes
            .iter()
            .enumerate()
            .map(|(i, h)| (i, 0, h.shape.body()))
            .collect(),
        opts,
    );
    index
        .pairs(0, wide)
        .into_par_iter()
        .filter_map(|p| {
            let (a, b) = (&s.holes[p.a], &s.holes[p.b]);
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
    let mut things: BTreeMap<String, (Body, super::rules::Resolved)> = BTreeMap::new();
    let by_subject = rules.by_subject();
    // `details.rule` and `rule_kind` where a rule of this kind exists, as
    // on clearance findings (plan 1368 Task 8).
    let has_rules = by_subject || rules.has_edge_rules();
    for (k, it) in c.copper.items() {
        if let Some(b) = c.copper.bodies().body(k) {
            let rule = if by_subject {
                rules.edge_clearance_for(&subject_of(c, rules, k, it.layer))
            } else {
                rules.edge_clearance(it.net.as_deref())
            };
            things
                .entry(c.built.reference(k))
                .or_insert_with(|| (b.clone(), rule));
        }
    }
    let hole_rule = rules.edge_clearance(None);
    for h in &s.holes {
        // A through pad's drill shares its pad's reference: `#hole` keeps
        // the two findings' IDs apart.
        things
            .entry(format!("{}#hole", h.owner))
            .or_insert_with(|| (h.shape.body(), hole_rule.clone()));
    }
    things
        .par_iter()
        .filter(|(r, _)| scope.reference(r))
        .filter_map(|(r, (b, rule))| {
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
                {
                    let mut x = json!({"distance_nm": d, "outside": outside, "hole": r.ends_with("#hole"), "uncertain": v == Verdict::Uncertain, "rule_nm": rule});
                    if has_rules {
                        x["rule"] = json!(source);
                        x["rule_kind"] = json!("edge_clearance");
                    }
                    x
                },
            ))
        })
        .collect()
}

/// Courtyards touching, and courtyards judged by their box.
pub fn courtyards(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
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
    let bodies: Vec<Body> = s
        .courtyards
        .iter()
        .map(|c| Body::of_shape(&c.shape, &opts))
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
        .pairs(0, gap)
        .into_par_iter()
        .filter_map(|p| {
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
            let v = if gap == 0 {
                measure::touches(&bodies[p.a], &bodies[p.b])
            } else {
                measure::closer(&bodies[p.a], &bodies[p.b], gap)
            };
            if v == Verdict::No {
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
    pub keys: std::collections::BTreeSet<Key>,
    pub objs: std::collections::BTreeSet<super::shapes::Obj>,
    pub refs: std::collections::BTreeSet<String>,
    /// How many objects or pairs the scoped rules judged in it.
    pub judged: std::sync::atomic::AtomicUsize,
}

impl Clone for Dirty {
    fn clone(&self) -> Dirty {
        Dirty {
            keys: self.keys.clone(),
            objs: self.objs.clone(),
            refs: self.refs.clone(),
            judged: std::sync::atomic::AtomicUsize::new(
                self.judged.load(std::sync::atomic::Ordering::Relaxed),
            ),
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
            let designator = des.get(owner.as_str()).is_some_and(|v| v.contains(&sh));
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
        let mut targets: Vec<(Code, String, Body)> = ops
            .iter()
            .map(|o| {
                (
                    Code::SilkOverPad,
                    o.reference.clone(),
                    Body::of_shape(&o.shape, &opts),
                )
            })
            .collect();
        targets.extend(vias.iter().map(|v| {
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
        let mine: Vec<&SilkItem> = items.iter().filter(|i| i.side == side).collect();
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
                    let d = measure::distance(&body, tb).map_or(0, |d| d.nm);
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
                                "{}'s silk on {silk_layer} is {d} nm from {what} {target}, under the {} nm rule ({}); the fabricator {}",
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

/// Silk of two owners on one layer touching, or nearer than the larger of
/// their `silk_to_silk_nm` (ryueda 16.B; #1095's `silk_ref_overlap`
/// widened from designators to all silk). An owner's own art and fields
/// are never judged against each other. A warning naming both, nearest
/// piece's distance.
pub fn silk_overlap(s: &BoardShapes, board: &str, rules: &Rules, scope: Scope) -> Vec<Finding> {
    let items = silk_items(s);
    if items.len() < 2 {
        return Vec::new();
    }
    let opts = BodyOptions::default();
    let bodies: Vec<Body> = items
        .par_iter()
        .map(|i| Body::of_shape(i.shape, &opts))
        .collect();
    let index = ryu_copper::index::Index::from_bodies(
        2,
        bodies
            .iter()
            .enumerate()
            .map(|(i, b)| (i, items[i].side, b.clone()))
            .collect(),
        opts,
    );
    let reach = rules.widest_silk();
    let labels = rules.labels();
    let mut best: BTreeMap<SilkKey, (i64, Finding)> = BTreeMap::new();
    for side in 0..2 {
        let got: Vec<(SilkKey, (i64, Finding))> = index
            .pairs(side, reach)
            .into_par_iter()
            .filter_map(|p| {
                let (a, b) = (&items[p.a], &items[p.b]);
                if a.owner == b.owner {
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
                let v = near_rule(&bodies[p.a], &bodies[p.b], need.value);
                if v == Verdict::No {
                    return None;
                }
                let d = measure::distance(&bodies[p.a], &bodies[p.b]).map_or(0, |d| d.nm);
                let (a, b) = if a.owner <= b.owner { (a, b) } else { (b, a) };
                let label = |o: &str| o.split_once(':').map_or(o, |x| x.1).to_owned();
                let fix = if b.designator {
                    format!(
                        "; move one with `ryueda board place {board} {} --ref-at X,Y`",
                        label(b.owner)
                    )
                } else {
                    String::new()
                };
                Some((
                    (a.owner.to_owned(), b.owner.to_owned(), layer),
                    (
                        d,
                        finding(
                            Code::SilkOverlap,
                            Severity::Warning,
                            board,
                            vec![a.owner.to_owned(), b.owner.to_owned()],
                            format!(
                                "{} and {}'s silk {} on {layer} of {}{fix}",
                                label(a.owner),
                                label(b.owner),
                                if d == 0 {
                                    "overlap".to_owned()
                                } else {
                                    format!(
                                        "are {d} nm apart, under {} nm ({})",
                                        need.value, need.source
                                    )
                                },
                                s.name
                            ),
                            json!({
                                "layer": layer,
                                "distance_nm": d,
                                "rule_nm": need.value,
                                "rule": need.source,
                                "rule_kind": "silk_to_silk",
                                "designators": [a.designator, b.designator],
                                "uncertain": v == Verdict::Uncertain,
                            }),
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
            let mine = scope.reference(&d.owner);
            let me = rules.subject_part(&d.owner, crate::query::Kind::Silk, &d.layer, &labels);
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
                        "{}'s designator is {} nm high with a {} nm stroke, under {}; set its size with `ryueda board place {board} {} --ops '[{{\"ref\":\"{}\",\"fields\":{{\"reference\":{{\"size\":[1,1]}}}}}}]'`",
                        d.refdes,
                        d.height_nm,
                        d.stroke_nm,
                        [low.map(|h| format!("{} nm high ({})", h.value, h.source)), thin.map(|w| format!("a {} nm stroke ({})", w.value, w.source))]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>()
                            .join(" and "),
                        d.refdes,
                        d.refdes,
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
            let body = Body::of_shape(&d.shape, &opts);
            let near = d
                .shape
                .bounds()
                .map(|b| index.in_box(usize::from(d.bottom), &b))
                .unwrap_or_default();
            for (c, cb) in near.into_iter().map(|i| &courts[i]) {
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
        })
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
                json!({"layer": layer, "outside": wholly,
                       "uncertain": uncertain,
                       "rule_nm": need.value, "rule": need.source,
                       "rule_kind": "silk_to_edge"}),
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
    pub(crate) raw: Vec<Finding>,
    /// Codes the board's severities turned off (ryueda 16.A).
    pub off: Vec<String>,
    /// Notes on the rules: an old code's name read as its new one
    /// (ryueda 16.B).
    pub notes: Vec<String>,
}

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
    Code::DrcMaskSliver,
    Code::DrcMaskOnPad,
    Code::DrcPasteForbidden,
    Code::DrcPasteOffPad,
    Code::SilkOverPad,
    Code::SilkOverVia,
    Code::DrcSameNetSpacing,
    Code::DrcViaInPad,
    Code::DrcHoleSpacing,
    Code::DrcHoleClearance,
    Code::DrcCourtyardOpen,
    Code::DrcCourtyardOverlap,
    Code::DrcKeepout,
    Code::SilkOverlap,
    Code::SilkTextSmall,
    Code::DesignatorUnreadable,
    Code::DesignatorUnderPart,
    Code::SilkOffBoard,
];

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
    let board = c.built.board.as_str();
    let preset: &Preset = &rules.preset;
    let plated_pad = |occ: &str, pad: &str| {
        s.holes.iter().any(|h| {
            h.plated
                && matches!(&h.of, super::shapes::HoleOf::Pad { occ: o, pad: p } if o == occ && p == pad)
        })
    };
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
    let nets = island_nets(c);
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
            let gaps = match scope {
                Scope::All => c.copper.hole_clearance(layer, r),
                Scope::Dirty(d) => c.copper.hole_clearance_of(layer, r, &d.keys),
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
    let vias: BTreeMap<String, &super::shapes::ViaInfo> =
        s.vias.iter().map(|v| (v.id.to_string(), v)).collect();
    let pads: BTreeMap<(&str, &str), &super::shapes::PadInfo> = s
        .pads
        .iter()
        .map(|p| ((p.occurrence.as_str(), p.pad.as_str()), p))
        .collect();
    let mut out = Vec::new();
    for t in &s.tracks {
        let track = format!("{board}:track/{}", t.id);
        if !scope.reference(&track) {
            continue;
        }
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
                        let Some(v) = vias.get(v.as_str()) else {
                            continue;
                        };
                        if v.net != t.net {
                            continue;
                        }
                        (format!("{board}:via/{}", v.id), usize::from(*l), v.at)
                    }
                    Key::Pad { occ, pad, layer } => {
                        let Some(p) = pads.get(&(occ.as_str(), pad.as_str())) else {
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
    if spans.is_none() && preset.blind_vias {
        return Vec::new();
    }
    let n = s.n();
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
    s.vias
        .iter()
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
}

type Rule = fn(&Ctx) -> Vec<Finding>;

const RULES: [Rule; 31] = [
    |c| placements(c.board, c.files, c.occs, c.shapes),
    |c| copper(c.conn, c.incomplete),
    |c| clearance(c.conn, c.rules, c.scope),
    |c| mask_clearance(c.conn, c.shapes, c.preset, c.scope),
    |c| mask_slivers(c.shapes, c.board, c.rules, c.scope),
    |c| pad_openings(c.shapes, c.board, c.scope),
    |c| silk_over(c.shapes, c.board, c.rules, c.scope),
    |c| same_net(c.conn, c.rules, c.scope),
    |c| via_in_pad(c.conn, c.shapes, c.rules, c.scope),
    |c| widths(c.shapes, c.board, c.rules, c.scope),
    |c| drills(c.shapes, c.board, c.preset, c.scope),
    |c| {
        via_spans(
            c.shapes,
            c.board,
            c.preset,
            c.stackup.spans.as_deref(),
            c.scope,
        )
    },
    |c| planes(c.shapes, c.board, &c.stackup),
    |c| unoffered(c.board, c.preset, &c.stackup),
    |c| rings(c.conn, c.shapes, c.preset, c.scope),
    |c| hole_spacing(c.shapes, c.board, c.preset, c.scope),
    |c| hole_clearance(c.conn, c.shapes, c.rules, c.scope),
    |c| edges(c.conn, c.shapes, c.rules, c.scope),
    |c| courtyards(c.shapes, c.board, c.rules, c.scope),
    |c| silk_overlap(c.shapes, c.board, c.rules, c.scope),
    |c| designator_faults(c.shapes, c.board, c.rules, c.scope),
    |c| silk_edges(c.shapes, c.board, c.rules, c.scope),
    |c| super::place::constraints(c.board, c.files, c.occs, c.shapes),
    |c| super::keepout::check(c.shapes, c.board, c.scope),
    |c| super::keepout::check_heights(c.shapes, c.occs, c.board),
    |c| super::pour::findings(c.shapes, c.board),
    |c| empty_layers(c.conn, c.board, c.incomplete),
    |c| named(super::pairs::judge(c.shapes, c.board, c.rules), c.shapes),
    |c| {
        named(
            super::controlled::judge(c.shapes, &c.conn.built.layout, c.board, c.rules),
            c.shapes,
        )
    },
    |c| {
        named(
            super::length::judge(c.shapes, &c.stackup, c.board, c.rules),
            c.shapes,
        )
    },
    // Every track each time: a finding turns on the via or pad a track
    // touches as much as on the track, so no dirty set scopes it.
    |c| connect_off_centre(c.conn, c.shapes, c.board, Scope::All),
];

/// Every code DRC's rules give (ryueda 23.A, #1746): the codes a board's
/// `severity` can set. A rule giving a new code adds it here: the
/// seeded faults of `tests/board_props.rs` and the rule catalogue's codes
/// are held to this list. `silk_ref_overlap` is `silk_overlap`'s old name,
/// which severities still take (16.B).
pub const RAISES: &[Code] = &[
    Code::BoardEdgeCutOutside,
    Code::BoardFootprintUnsupported,
    Code::BoardLayerEmpty,
    Code::BoardOutlineInvalid,
    Code::BoardPlacementOrphan,
    Code::BoardTextMissingGlyph,
    Code::BoardUnplaced,
    Code::CopperContactUncertain,
    Code::CopperDangling,
    Code::DesignatorUnderPart,
    Code::DesignatorUnreadable,
    Code::DrcAnnularRing,
    Code::DrcClearance,
    Code::DrcConnectOffCentre,
    Code::DrcCourtyardOpen,
    Code::DrcCourtyardOverlap,
    Code::DrcDrill,
    Code::DrcEdgeClearance,
    Code::DrcHoleClearance,
    Code::DrcHoleSpacing,
    Code::DrcImpedance,
    Code::DrcKeepout,
    Code::DrcKeepoutHeight,
    Code::DrcLength,
    Code::DrcMaskClearance,
    Code::DrcMaskOnPad,
    Code::DrcMaskSliver,
    Code::DrcPairGap,
    Code::DrcPairSkew,
    Code::DrcPairUncoupled,
    Code::DrcPasteForbidden,
    Code::DrcPasteOffPad,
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
    Code::PourThermalStarved,
    Code::SilkOffBoard,
    Code::SilkOverPad,
    Code::SilkOverVia,
    Code::SilkOverlap,
    Code::SilkRefOverlap,
    Code::SilkTextSmall,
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
    let mut used = vec![false; n];
    for item in layout.items.values() {
        if item.layer < n && !item.shape.parts.is_empty() {
            used[item.layer] = true;
        }
    }
    (0..n)
        .filter(|l| !used[*l])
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
    check_with(p, b, shapes, conn, None)
}

/// A board checked from its shapes and its connectivity, both built
/// already (ryueda 7.E: [`super::live::Live`] edits the connectivity in
/// place).
pub fn check_with(
    p: &Project,
    b: &BoardFiles,
    shapes: Arc<BoardShapes>,
    conn: Arc<Connectivity>,
    prev: Option<(&[Finding], &Dirty)>,
) -> Result<BoardCheck> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let preset =
        preset::resolve(p, &file.preset).unwrap_or_else(|| Arc::new(preset::DEFAULT.clone()));
    let (netlist, occs) = occ::occurrences(p, &file.design)?;
    let stackup = super::stackup::of(file);
    let rules = Rules::new(
        preset.clone(),
        b.rules.as_ref().and_then(|l| l.item.as_ref().ok()),
        &netlist,
    )
    .with_stackup(&stackup)
    .with_parts(&occs);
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
        scope: prev.map_or(Scope::All, |(_, d)| Scope::Dirty(d)),
        stackup,
    };
    let mut raw: Vec<Finding> = RULES.par_iter().flat_map_iter(|r| r(&ctx)).collect();
    if let Some((old, d)) = prev {
        // The scoped rules' findings that name nothing dirty stand.
        let scope = Scope::Dirty(d);
        raw.extend(
            old.iter()
                .filter(|f| SCOPED.contains(&f.code) && !scope.any(&f.refs))
                .cloned(),
        );
    }
    sort(&mut raw);
    let mut findings = unique(raw.clone());
    let off = super::rules::apply_severity(&mut findings, &rules.file.severity);
    let unused = super::rules::apply_waivers(&mut findings, &rules.file.waivers, &board);
    findings.extend(unused);
    sort(&mut findings);
    let mut notes = Vec::new();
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
        off,
        notes,
    })
}

/// A board checked from its files.
pub fn check(p: &Project, b: &BoardFiles) -> Result<BoardCheck> {
    check_shapes(p, b, Arc::new(super::shapes::build(p, b)?))
}

/// The board's findings now, if it checks (its design flattens).
pub fn now(session: &mut crate::session::Session, id: &crate::id::Id) -> Option<Vec<Finding>> {
    session.board_check(id).ok().map(|c| c.findings.clone())
}

/// The findings a write's answer is a delta from: [`now`], or nothing in
/// a batch's op, whose delta is nothing too (ryueda 15.B: the board's
/// check brought up to date after every op was most of a batch's time).
pub fn before(session: &mut crate::session::Session, id: &crate::id::Id) -> Option<Vec<Finding>> {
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
    before: Option<Vec<Finding>>,
) -> Value {
    // A batch's op: the end state is checked once (ryueda 15.B).
    if session.batching {
        return Value::Null;
    }
    let after = match session.board_check(id) {
        Ok(c) => c,
        Err(e) => return json!({"error": e}),
    };
    let was: BTreeSet<String> = before.iter().flatten().map(|f| f.id.clone()).collect();
    let is: BTreeSet<&str> = after.findings.iter().map(|f| f.id.as_str()).collect();
    let mut added: Vec<Finding> = after
        .findings
        .iter()
        .filter(|f| !was.contains(&f.id))
        .cloned()
        .collect();
    if !session.brief {
        with_fixes(&after, id.as_str(), &mut added);
    }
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
            },
        );
        rules.parts.insert(
            "r1".into(),
            super::super::rules::PartFacts {
                refdes: Some("R1".into()),
                footprint: None,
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
                crate::board::shapes::disc(ryu_board::geom::Point::new(12 * MM, 5 * MM), 600 * UM),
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
            ),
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
            ("courtyards", Box::new(|sc| courtyards(&s, "b", &rules, sc))),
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
            // A part's own art and designator never meet.
            .silk("b:R1", (5 * MM, 5 * MM), (MM, 100 * UM), "silk.top");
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
            crate::board::text::centred("EDGE", [19 * MM, 9 * MM], 0, [MM, MM], 150 * UM).unwrap();
        let silk = s.layers.entry("silk.top".into()).or_default();
        silk.push(("b:drawing/t1".into(), text.clone()));
        // A part's own art across the edge: an edge connector's, on purpose.
        silk.push(("b:J1".into(), text));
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
            courtyards(&s, "b", &Rules::plain(P), crate::board::drc::Scope::All).len(),
            1
        );
        s.courtyards[1].bottom = true;
        assert!(courtyards(&s, "b", &Rules::plain(P), crate::board::drc::Scope::All).is_empty());
        s.courtyards[0].bottom = true;
        assert_eq!(
            courtyards(&s, "b", &Rules::plain(P), crate::board::drc::Scope::All).len(),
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
            s.vias[0].shape =
                crate::board::shapes::disc(ryu_board::geom::Point::new(10 * MM, 5 * MM), 320 * UM);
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
        let c = courtyards(&s, "b", &r, crate::board::drc::Scope::All);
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
            id: crate::id::Id::parse("p1", "pour").unwrap(),
            net: "gnd".into(),
            layer: 1,
            rules: Rules::plain(P).pour(&Pour::whole("gnd", CopperLayer::Inner(1))),
            polygons: Default::default(),
            regions: vec![crate::board::testing::rect(
                ryu_board::geom::Point::new(15 * MM, 5 * MM),
                4 * MM,
                4 * MM,
            )],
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
        s.pours[0].regions.push(crate::board::testing::rect(
            ryu_board::geom::Point::new(18 * MM, 8 * MM),
            MM,
            MM,
        ));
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
            s.pads[0].mask[0] = Some(crate::board::testing::rect(
                ryu_board::geom::Point::new(5 * MM, 5 * MM),
                600 * UM + 2 * margin,
                600 * UM + 2 * margin,
            ));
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
            courtyards(&s, "b", &Rules::plain(P), crate::board::drc::Scope::All)
        };
        assert!(two(1).is_empty());
        let f = two(0);
        assert_eq!(codes(&f), [Code::DrcCourtyardOverlap]);
        assert_eq!(f[0].refs, ["b:r1", "b:r2"]);
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("r1", (5 * MM, 5 * MM), (2 * MM, MM), true);
        let f = courtyards(&s, "b", &Rules::plain(P), crate::board::drc::Scope::All);
        assert_eq!(codes(&f), [Code::DrcCourtyardOpen]);
        assert_eq!(f[0].severity, Severity::Warning);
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
        let f = courtyards(&s, "b", &Rules::plain(P), crate::board::drc::Scope::All);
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
            s.vias[0].layers[1] = Some(crate::board::shapes::disc(p, thin));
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
