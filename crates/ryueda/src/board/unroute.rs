//! Unrouting (ryueda 17.A, design 1358, #1546): copper removed back to
//! its junctions, its connections left as ratsnest. The walk runs over
//! the copper's contact graph, item by item: from a part's pads (or a
//! named track or via) it takes each track and via it meets and goes on
//! through it, unless the item is locked, touches a pour, a copper graphic
//! or a hole, or meets three items or more (a junction): those stay. A
//! pad of another part ends the walk. An uncertain contact counts as a
//! contact, so the walk removes less, never more. It adds nothing: no
//! track or via is ever routed here.

use super::connect::Connectivity;
use super::layout::{Built, Key};
use ryu_copper::connect::Node;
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
                .cloned()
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
    fn takes(&self, t: &Thing, locked: &BTreeSet<Thing>) -> bool {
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

    /// The pads of `occs`.
    fn pads_of(&self, occs: &[String]) -> BTreeSet<Thing> {
        self.net
            .keys()
            .filter(|t| matches!(t, Thing::Pad { occ, .. } if occs.contains(occ)))
            .cloned()
            .collect()
    }

    /// Every track and via the walk takes from the pads of `occs`.
    pub fn from_parts(&self, occs: &[String], locked: &BTreeSet<Thing>) -> BTreeSet<Thing> {
        self.walk(&self.pads_of(occs), &BTreeSet::new(), locked)
    }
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
        assert_eq!(
            ids(&g.from_parts(&["u1".to_owned()], &BTreeSet::new())),
            vec!["Track(\"t1\")", "Track(\"t2\")"]
        );
    }
}
