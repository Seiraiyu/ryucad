//! A channel's path on the routed board (ryueda 12.D): the shortest way
//! through a net's copper from one pad to another, as 8.C's lengths
//! measure it (`board::length::graph_of`, with a via standing on a track's
//! segment joined there too, as DRC's connectivity joins it), in order: each track's piece
//! (consecutive pieces of one track on one layer merged), each via the
//! path passes from layer to layer with the barrel it leaves unused below
//! or above (its stub, the longer end), and every branch off the path as
//! a stub where it leaves: the longest way into the copper beyond, which
//! never comes back to the path. A branch that is a via's barrel the path
//! doesn't use is that via's stub.

use crate::board::length::{Link, NetGraph, graph_of};
use crate::board::shapes::BoardShapes;
use crate::board::stackup::Stackup;
use crate::id::Id;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// A track's piece: nanometres along its centreline.
    Track {
        id: Id,
        layer: usize,
        width_nm: i64,
        len: f64,
    },
    /// A via from layer to layer: the barrel used and its stub.
    Via {
        id: Id,
        from: usize,
        to: usize,
        len: f64,
        stub: f64,
    },
    /// A branch off the path: from a track (its first piece's track,
    /// layer and width), or a via's barrel the path doesn't pass through.
    Stub { from: StubFrom, len: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum StubFrom {
    Track { id: Id, layer: usize, width_nm: i64 },
    Via { id: Id },
}

impl Step {
    /// The board reference word and ID of what it is (`track/t1`).
    pub fn segment(&self) -> String {
        match self {
            Step::Track { id, .. }
            | Step::Stub {
                from: StubFrom::Track { id, .. },
                ..
            } => format!("track/{id}"),
            Step::Via { id, .. }
            | Step::Stub {
                from: StubFrom::Via { id },
                ..
            } => format!("via/{id}"),
        }
    }
}

/// Why a path isn't there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoPath {
    /// The pad isn't on the net (or isn't on the board).
    Pad(String),
    /// The net's copper doesn't join the two pads.
    Open,
}

/// The path of `net` from pad `from` to pad `to` (board references,
/// `pico:J2/B6`).
pub fn route(
    s: &BoardShapes,
    stackup: &Stackup,
    net: &str,
    from: &str,
    to: &str,
) -> Result<Vec<Step>, NoPath> {
    let ng = graph_of(s, stackup, net, true);
    let node = |r: &str| {
        ng.pads
            .iter()
            .find(|(_, pi)| s.pads[*pi].reference == r)
            .map(|x| x.0)
            .ok_or_else(|| NoPath::Pad(r.to_owned()))
    };
    let (a, b) = (node(from)?, node(to)?);
    let nodes = ng.g.path(a, b).ok_or(NoPath::Open)?;
    Ok(walk(s, stackup, &ng, &nodes))
}

fn link(ng: &NetGraph, a: usize, b: usize) -> &(Link, f64) {
    &ng.links[&(a.min(b), a.max(b))]
}

fn walk(s: &BoardShapes, stackup: &Stackup, ng: &NetGraph, nodes: &[usize]) -> Vec<Step> {
    let on: BTreeSet<usize> = nodes.iter().copied().collect();
    let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in ng.links.keys() {
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    let z = depths(stackup);
    // Vias the path passes through: their unused barrels are their stubs,
    // never branches of their own.
    let through: BTreeSet<Id> = nodes
        .windows(2)
        .filter_map(|w| match &link(ng, w[0], w[1]).0 {
            Link::Barrel { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    let mut steps: Vec<Step> = Vec::new();
    let mut seen_branch: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (k, &u) in nodes.iter().enumerate() {
        if k > 0 {
            let (l, len) = link(ng, nodes[k - 1], u).clone();
            push(&mut steps, l, len);
        }
        // Branches leaving the path at `u`, in the order of their first
        // nodes.
        for &v in adj.get(&u).into_iter().flatten() {
            if on.contains(&v) || !seen_branch.insert((u.min(v), u.max(v))) {
                continue;
            }
            let len = branch(ng, &adj, &on, u, v);
            let first = link(ng, u, v).0.clone();
            match first {
                Link::Track {
                    id,
                    layer,
                    width_nm,
                } => steps.push(Step::Stub {
                    from: StubFrom::Track {
                        id,
                        layer,
                        width_nm,
                    },
                    len,
                }),
                Link::Barrel { id, .. } if through.contains(&id) => {}
                Link::Barrel { id, .. } => steps.push(Step::Stub {
                    from: StubFrom::Via { id },
                    len,
                }),
                Link::Joint => {
                    // A joint's branch is a pad or a tee into more copper:
                    // its stub is the track it reaches first, if any.
                    if let Some(from) = first_track(ng, &adj, &on, u, v) {
                        steps.push(Step::Stub { from, len });
                    }
                }
            }
        }
    }
    // Each via's stub: the barrel beyond the layers the path used, the
    // longer end.
    for st in &mut steps {
        if let Step::Via {
            id, from, to, stub, ..
        } = st
            && let Some(v) = s.vias.iter().find(|v| v.id == *id)
        {
            let below = barrel(&z, *to, v.to);
            let above = barrel(&z, v.from, *from);
            *stub = below.max(above);
        }
    }
    steps
}

fn push(steps: &mut Vec<Step>, l: Link, len: f64) {
    match (l, steps.last_mut()) {
        (Link::Joint, _) => {}
        (
            Link::Track { id, layer, .. },
            Some(Step::Track {
                id: i,
                layer: y,
                len: total,
                ..
            }),
        ) if *i == id && *y == layer => *total += len,
        (
            Link::Track {
                id,
                layer,
                width_nm,
            },
            _,
        ) => steps.push(Step::Track {
            id,
            layer,
            width_nm,
            len,
        }),
        (
            Link::Barrel { id, from, to },
            Some(Step::Via {
                id: i,
                from: f,
                to: t,
                len: total,
                ..
            }),
        ) if *i == id => {
            *f = (*f).min(from);
            *t = (*t).max(to);
            *total += len;
        }
        (Link::Barrel { id, from, to }, _) => steps.push(Step::Via {
            id,
            from,
            to,
            len,
            stub: 0.0,
        }),
    }
}

/// The longest shortest way from `u` into the branch `v` starts, never
/// through the path.
fn branch(
    ng: &NetGraph,
    adj: &BTreeMap<usize, Vec<usize>>,
    on: &BTreeSet<usize>,
    u: usize,
    v: usize,
) -> f64 {
    let mut dist: BTreeMap<usize, f64> = BTreeMap::new();
    dist.insert(v, link(ng, u, v).1);
    let mut done: BTreeSet<usize> = BTreeSet::new();
    loop {
        let next = dist
            .iter()
            .filter(|(n, _)| !done.contains(*n))
            .min_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)))
            .map(|(n, d)| (*n, *d));
        let Some((n, d)) = next else { break };
        done.insert(n);
        for &w in adj.get(&n).into_iter().flatten() {
            if on.contains(&w) {
                continue;
            }
            let nd = d + link(ng, n, w).1;
            if dist.get(&w).is_none_or(|x| nd < *x) {
                dist.insert(w, nd);
            }
        }
    }
    dist.values().fold(0.0, |a, b| a.max(*b))
}

/// The first track a branch reaches through joints, breadth first.
fn first_track(
    ng: &NetGraph,
    adj: &BTreeMap<usize, Vec<usize>>,
    on: &BTreeSet<usize>,
    u: usize,
    v: usize,
) -> Option<StubFrom> {
    let mut queue = std::collections::VecDeque::from([(u, v)]);
    let mut seen = BTreeSet::from([u]);
    while let Some((a, b)) = queue.pop_front() {
        match &link(ng, a, b).0 {
            Link::Track {
                id,
                layer,
                width_nm,
            } => {
                return Some(StubFrom::Track {
                    id: id.clone(),
                    layer: *layer,
                    width_nm: *width_nm,
                });
            }
            Link::Barrel { id, .. } => return Some(StubFrom::Via { id: id.clone() }),
            Link::Joint => {}
        }
        if !seen.insert(b) {
            continue;
        }
        for &w in adj.get(&b).into_iter().flatten() {
            if !on.contains(&w) && !seen.contains(&w) {
                queue.push_back((b, w));
            }
        }
    }
    None
}

fn depths(s: &Stackup) -> Vec<f64> {
    let (mut c, mut d) = (Vec::new(), Vec::new());
    for l in &s.layers {
        match l {
            crate::board::stackup::StackLayer::Copper { thickness_nm, .. } => c.push(*thickness_nm),
            crate::board::stackup::StackLayer::Dielectric { thickness_nm, .. } => {
                d.push(*thickness_nm)
            }
        }
    }
    ryu_route::length::depths(&c, &d)
}

fn barrel(z: &[f64], a: usize, b: usize) -> f64 {
    if b <= a {
        0.0
    } else {
        ryu_route::length::barrel(z, a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::length::tests::{pad_on, shapes, st, via};
    use crate::board::pairs::tests::track;

    const MM: i64 = 1_000_000;

    fn id(s: &str) -> Id {
        Id::parse(s, "x").unwrap()
    }

    #[test]
    fn a_path_through_a_via_and_a_tee_in_order() {
        let s = shapes(
            vec![
                pad_on("b:a/1", "n", [0, 0], true, false),
                pad_on("b:b/1", "n", [10 * MM, 0], false, true),
            ],
            vec![
                track("t1", "n", 0, &[[0, 0], [5 * MM, 0]], 200_000),
                track("t2", "n", 3, &[[5 * MM, 0], [10 * MM, 0]], 200_000),
                track("t3", "n", 0, &[[2 * MM, 0], [2 * MM, 3 * MM]], 150_000),
            ],
            vec![via("v1", "n", [5 * MM, 0], 0, 3)],
        );
        let p = route(&s, &st(), "n", "b:a/1", "b:b/1").unwrap();
        let z = |x: f64, want: f64| (x - want).abs() < 1.0;
        match p.as_slice() {
            [
                Step::Track { id: a, len: l1, .. },
                Step::Stub {
                    from:
                        StubFrom::Track {
                            id: c,
                            width_nm: 150_000,
                            ..
                        },
                    len: ls,
                },
                Step::Track {
                    id: a2, len: l2, ..
                },
                Step::Via {
                    id: v,
                    from: 0,
                    to: 3,
                    stub,
                    ..
                },
                Step::Track {
                    id: b,
                    layer: 3,
                    len: l3,
                    ..
                },
            ] => {
                assert_eq!(
                    (a, a2, c, v, b),
                    (&id("t1"), &id("t1"), &id("t3"), &id("v1"), &id("t2"))
                );
                assert!(z(*l1, 2e6) && z(*ls, 3e6) && z(*l2, 3e6) && z(*l3, 5e6));
                assert_eq!(*stub, 0.0);
            }
            other => panic!("{other:#?}"),
        }
        assert_eq!(p[1].segment(), "track/t3");
    }

    #[test]
    fn a_via_used_to_an_inner_layer_leaves_its_stub() {
        let s = shapes(
            vec![
                pad_on("b:a/1", "n", [0, 0], true, false),
                pad_on("b:b/1", "n", [10 * MM, 0], true, false),
            ],
            vec![
                track("t1", "n", 0, &[[0, 0], [5 * MM, 0]], 200_000),
                track("t2", "n", 1, &[[5 * MM, 0], [9 * MM, 0]], 200_000),
                track("t3", "n", 0, &[[9 * MM, 0], [10 * MM, 0]], 200_000),
            ],
            vec![
                via("v1", "n", [5 * MM, 0], 0, 3),
                via("v2", "n", [9 * MM, 0], 0, 3),
            ],
        );
        let p = route(&s, &st(), "n", "b:a/1", "b:b/1").unwrap();
        // jlc-4l's centres: 17.5 µm, 253 µm, 1333.2 µm, 1568.7 µm.
        let stubs: Vec<f64> = p
            .iter()
            .filter_map(|x| match x {
                Step::Via {
                    stub,
                    from: 0,
                    to: 1,
                    ..
                } => Some(*stub),
                _ => None,
            })
            .collect();
        assert_eq!(stubs, [1_315_700.0, 1_315_700.0]);
    }

    #[test]
    fn an_open_net_and_a_pad_off_it_have_no_path() {
        let s = shapes(
            vec![
                pad_on("b:a/1", "n", [0, 0], true, false),
                pad_on("b:b/1", "n", [10 * MM, 0], true, false),
            ],
            vec![track("t1", "n", 0, &[[0, 0], [5 * MM, 0]], 200_000)],
            vec![],
        );
        assert_eq!(route(&s, &st(), "n", "b:a/1", "b:b/1"), Err(NoPath::Open));
        assert_eq!(
            route(&s, &st(), "n", "b:a/1", "b:c/1"),
            Err(NoPath::Pad("b:c/1".into()))
        );
    }
}
